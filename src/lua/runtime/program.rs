//! Prepare exactly the records requested by the caller before any user Lua runs.
use super::{
    Block, Error, Lua, Phase, Script, Table, compile, compile_named, join_lua_blocks,
    leading_blocks, should_merge_shared,
};
use super::{RecordSelector, Session, bindings};
mod inventory;
mod mixed;
use crate::compat::plan::{ConditionError, Conditions, Finding, LocalLayout, LocalModel};
use anyhow::{Context, Result, ensure};
pub use inventory::{HotkeyCheck, HotkeyOwner};
pub use mixed::{MixedCheck, MixedRecord, Preflight};
use std::collections::{BTreeMap, BTreeSet};

/// First AA rejection from the offline Lua runner, distinct from static AA support.
#[derive(Clone, Debug, serde::Serialize)]
pub struct AaBlocker {
    #[serde(flatten)]
    pub finding: Finding,
    pub lua_blocks: usize,
    pub selector: String,
}

impl std::fmt::Display for AaBlocker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Finding {
            phase,
            line,
            code,
            operation,
        } = &self.finding;
        write!(
            f,
            "Record #{}: Auto Assembler {phase:?} line {line}: {code} ({operation}). ",
            self.selector
        )?;
        if self.lua_blocks == 0 {
            write!(f, "This record has no Lua block. ")?;
        }
        if *code == "read_only" {
            write!(
                f,
                "Live session is read-only. Enable writes explicitly with --allow-write"
            )
        } else {
            write!(
                f,
                "Inspect with --check-aa. Image patterns need --memory and byte rows require --simulate-writes"
            )
        }
    }
}
impl std::error::Error for AaBlocker {}

struct Program<'a> {
    id: u32,
    blocks: Vec<Block<'a>>,
    conditions: Conditions,
    assembly: Option<&'a str>,
    direct: bool,
    children: Vec<usize>,
    options: crate::EntryOptions,
}

pub(super) struct Plan<'a> {
    root: Option<usize>,
    pub qualified: bool,
    target_phase: Option<bool>,
    init: Vec<Block<'a>>,
    hotkeys: BTreeSet<usize>,
    pub(super) locals: BTreeMap<usize, LocalLayout>,
    programs: BTreeMap<usize, Program<'a>>,
}

// Only accept models which the static inventory can fully validate. The
// runner consumes the layout and aliases, never the AA source as code.
fn local_layout(
    table: &Table,
    aa: &mut crate::compat::plan::Report,
    source: &str,
    index: usize,
    id: u32,
    local_bytes: &mut u64,
) -> Result<(LocalLayout, Conditions)> {
    let key = format!("Record #{id}@{index}");
    let Err(ConditionError::Rejected(finding)) = table.lua_conditions(source) else {
        anyhow::bail!("{key}: --local-data requires a mixed record with alloc");
    };
    ensure!(
        finding.operation == "alloc",
        "{key}: expected alloc, found {} at line {}",
        finding.operation,
        finding.line
    );
    let pos = aa
        .records
        .binary_search_by_key(&index, |r| r.entry)
        .ok()
        .with_context(|| format!("{key}: missing AA inventory"))?;
    let record = &mut aa.records[pos];
    let review = record.review_allocations(table, &aa.symbol_links, finding.line);
    let layout = match record.local_model(table, &review) {
        Some(LocalModel::Ready(layout)) => layout,
        Some(LocalModel::Rejected { code, line }) => {
            anyhow::bail!("{key}: {code} at line {line}")
        }
        None => {
            anyhow::bail!("{key}: unsupported local allocation ({:?})", review.class)
        }
    };
    *local_bytes += review.declared_bytes;
    ensure!(
        *local_bytes <= 8 * 1024 * 1024,
        "Local data exceeds 8 MiB per session"
    );
    Ok((
        layout,
        Conditions {
            definitions: std::mem::take(&mut record.definitions),
            steps: vec![],
        },
    ))
}

impl<'a> Plan<'a> {
    pub fn prepare<T: Copy + Into<RecordSelector>>(
        table: &'a Table,
        options: &Session<'_, T>,
    ) -> Result<Self> {
        Self::prepare_with_local_data(table, options, &[])
    }

    pub fn prepare_with_local_data<T: Copy + Into<RecordSelector>>(
        table: &'a Table,
        options: &Session<'_, T>,
        local_data: &[RecordSelector],
    ) -> Result<Self> {
        Self::prepare_using(table, options, local_data, None)
    }

    // Batch preflight can lend its existing AA inventory. Each root consumes
    // only its own definitions, exactly once, and gets a fresh session budget.
    pub(super) fn prepare_using<T: Copy + Into<RecordSelector>>(
        table: &'a Table,
        options: &Session<'_, T>,
        local_data: &[RecordSelector],
        inventory: Option<&mut crate::compat::plan::Report>,
    ) -> Result<Self> {
        let progress = std::rc::Rc::new(crate::scan::Progress::default());
        let offline_budget = std::rc::Rc::new(std::cell::RefCell::new(
            crate::scan::offline::Budget::cancellable(&progress),
        ));
        let live_budget =
            std::rc::Rc::new(std::cell::RefCell::new(crate::scan::LiveBudget::default()));
        Self::prepare_with_context(
            table,
            options,
            local_data,
            inventory,
            progress,
            offline_budget,
            live_budget,
        )
    }

    pub(super) fn prepare_with_context<T: Copy + Into<RecordSelector>>(
        table: &'a Table,
        options: &Session<'_, T>,
        local_data: &[RecordSelector],
        inventory: Option<&mut crate::compat::plan::Report>,
        progress: std::rc::Rc<crate::scan::Progress>,
        offline_budget: std::rc::Rc<std::cell::RefCell<crate::scan::offline::Budget>>,
        live_budget: std::rc::Rc<std::cell::RefCell<crate::scan::LiveBudget>>,
    ) -> Result<Self> {
        ensure!(
            options.image.is_none() || options.live.is_none(),
            "Cannot combine --memory with a live process"
        );
        ensure!(
            !(options.live.is_some() && options.simulate),
            "Cannot combine --simulate-writes with a live process"
        );
        ensure!(
            local_data.len() <= 32,
            "At most 32 local data records are allowed"
        );
        ensure!(
            local_data.is_empty()
                || (options.image.is_none() && options.live.is_none() && !options.simulate),
            "Local data cannot be combined with --memory, --simulate-writes, or a live process"
        );
        let (root, allowed, hotkeys) = (options.id, options.allowed, options.hotkeys);
        ensure!(hotkeys.len() <= 32, "At most 32 hotkey IDs are allowed");
        ensure!(
            allowed.is_empty() || root.is_some() || !hotkeys.is_empty(),
            "Dependency IDs require a root record or hotkey target"
        );
        ensure!(allowed.len() <= 32, "At most 32 dependency IDs are allowed");
        let mut qualified = false;
        let mut resolve = |value: T| {
            let selector = value.into();
            qualified |= selector.entry.is_some();
            selector.resolve(table)
        };
        let root = root.map(&mut resolve).transpose()?;
        let mut requested = BTreeSet::new();
        requested.extend(root);
        for &value in allowed {
            let record = resolve(value)?;
            ensure!(
                requested.insert(record),
                "Duplicate requested record ID {}",
                record.1
            );
        }
        let mut bindings = BTreeSet::new();
        for &value in hotkeys {
            let record = resolve(value)?;
            ensure!(bindings.insert(record), "Duplicate hotkey record ID");
            ensure!(
                Some(record) != root,
                "A root record cannot also be a hotkey target"
            );
        }
        let mut local = BTreeSet::new();
        for selector in local_data {
            qualified |= selector.entry.is_some();
            let key = selector.resolve(table)?;
            ensure!(
                requested.contains(&key),
                "--local-data requires a root or --allow-record for #{}@{}",
                key.1,
                key.0
            );
            ensure!(
                local.insert(key),
                "Duplicate --local-data for #{}@{}",
                key.1,
                key.0
            );
        }
        let mut fresh = (inventory.is_none() && !local.is_empty())
            .then(|| table.check_aa())
            .transpose()?;
        let mut inventory = inventory.or(fresh.as_mut());
        let mut local_bytes = 0u64;
        let writable = options.simulate || options.live.is_some_and(|s| s.is_writable());
        let mut image = if let Some(memory) = options.image {
            Some(crate::compat::plan::ImagePlan {
                source: crate::compat::plan::PlanSource::Image(memory),
                writable: options.simulate,
                offline_budget,
                live_budget,
                progress: progress.clone(),
                abort: None,
            })
        } else {
            options.live.map(|live| crate::compat::plan::ImagePlan {
                source: crate::compat::plan::PlanSource::Live(live),
                writable: live.is_writable(),
                offline_budget,
                live_budget,
                progress: progress.clone(),
                abort: None,
            })
        };
        let mut plan = Self {
            locals: BTreeMap::new(),
            root: root.map(|(i, _)| i),
            qualified,
            target_phase: options.phase,
            hotkeys: BTreeSet::new(),
            init: table.lua_initializers().collect(),
            programs: BTreeMap::new(),
        };
        let mut total = 0;
        let mut binding_count = 0usize;
        for &(index, id) in requested.union(&bindings) {
            let entry = &table.entries[index];
            if bindings.contains(&(index, id)) {
                let list = entry.hotkeys.as_deref().unwrap_or_default();
                binding_count += list.len();
                ensure!(binding_count <= 256, "Too many XML hotkeys");
                bindings::validate(list, entry.script.is_some(), writable, entry.layout)
                    .map_err(|e| anyhow::anyhow!("Record #{id}: {e:#}"))?;
                plan.hotkeys.insert(index);
                if entry.script.is_none() && !requested.contains(&(index, id)) {
                    continue;
                }
            }
            // The XML cannot grant execution privileges. Resolve the original
            // child slots up front, before an initializer can reorder the list.
            let flags = entry.options();
            let mut children = vec![];
            let single_phase_only = options.phase.is_some() && options.allowed.is_empty();
            if !single_phase_only && (flags.activate_children || flags.deactivate_children) {
                for (child, node) in table
                    .entries
                    .iter()
                    .enumerate()
                    .take(entry.end)
                    .skip(index + 1)
                {
                    if node.parent == Some(index) {
                        // Deactivation alone can only affect a child whose
                        // program was independently admitted into this VM.
                        let direct = requested.iter().any(|&(i, _)| i == child);
                        ensure!(
                            !flags.activate_children || direct,
                            "Record #{id}@{index}: child #{}@{child} requires --allow-record",
                            node.id
                        );
                        if direct
                            || bindings
                                .iter()
                                .any(|&(i, _)| i == child && node.script.is_some())
                        {
                            children.push(child);
                        }
                    }
                }
            }
            let group = entry.kind == "Group" && entry.script.is_none() && !children.is_empty();
            let source = if group {
                ""
            } else {
                entry
                    .script
                    .as_deref()
                    .with_context(|| format!("Record #{id} has no script"))?
            };
            let (blocks, mixed) = Script::lua_blocks(source)?;
            let mut assembly = None;
            let conditions = if local.contains(&(index, id)) {
                let (layout, conditions) = local_layout(
                    table,
                    inventory.as_deref_mut().expect("local inventory"),
                    source,
                    index,
                    id,
                    &mut local_bytes,
                )?;
                plan.locals.insert(index, layout);
                conditions
            } else if mixed {
                table
                    .image_conditions(source, image.as_mut())
                    .or_else(|error| {
                        let ConditionError::Rejected(finding) = &error else {
                            return Err(error);
                        };
                        // Writable live sessions delegate any mixed Lua+AA record
                        // that the static planner cannot model (alloc, code
                        // assembly, Lua-generated AA, etc.) to the live Auto
                        // Assembler engine, which enforces WritePolicy and shares
                        // the active Lua VM.
                        if options.live.is_some_and(crate::scan::Session::is_writable)
                            && finding.code != "read_only"
                        {
                            assembly = Some(source);
                            return Ok(Conditions::default());
                        }
                        if !matches!(finding.code, "unsupported" | "missing_data_origin") {
                            return Err(error);
                        }
                        // When the static record planner cannot represent the program,
                        // simulate its complete AA stream, including Lua-generated origins.
                        // Preserve all admission checks for live and local-data records.
                        let Some(memory) = options.image else {
                            return Err(error);
                        };
                        if !options.simulate {
                            return Err(error);
                        }
                        let eligible = if blocks.is_empty() {
                            let validation = crate::compat::engine::validate_image_record(
                                memory, source, &progress,
                            );
                            progress.check().map_err(ConditionError::Aborted)?;
                            validation.is_ok()
                        } else {
                            // A preceding Lua block may supply the missing origin.
                            // The VM checks its actual return value at execution.
                            blocks.iter().any(|b| {
                                b.first_line < finding.line
                                    && (b.phase == Phase::Shared || b.phase == finding.phase)
                            })
                        };
                        if eligible {
                            assembly = Some(source);
                            Ok(Conditions::default())
                        } else {
                            Err(error)
                        }
                    })
                    .map_err(|error| match error {
                        ConditionError::Rejected(finding) => {
                            let read_only = finding.code == "read_only";
                            let err = anyhow::Error::new(AaBlocker {
                                finding,
                                lua_blocks: blocks.len(),
                                selector: format!("{id}@{index}"),
                            });
                            if read_only {
                                err.context(crate::scan::AccessError::ReadOnly)
                            } else {
                                err
                            }
                        }
                        ConditionError::Incomplete => anyhow::anyhow!(
                            "Record #{id}@{index}: Incomplete Auto Assembler source. Inspect with --check-aa"
                        ),
                        ConditionError::Aborted(err) => err,
                    })?
            } else {
                Conditions::default()
            };
            total += conditions.steps.len();
            ensure!(
                group
                    || assembly.is_some()
                    || !blocks.is_empty()
                    || (image.is_some() && !conditions.steps.is_empty()),
                "Record #{id} has no Lua block"
            );
            total += blocks.len();
            ensure!(
                total <= 4096,
                "Too many Lua sections across selected records"
            );
            plan.programs.insert(
                index,
                Program {
                    id,
                    blocks,
                    conditions,
                    assembly,
                    children,
                    options: flags,
                    direct: requested.contains(&(index, id)),
                },
            );
        }
        ensure!(
            root.is_some() || !plan.init.is_empty() || !plan.hotkeys.is_empty(),
            "No table Lua script"
        );
        Ok(plan)
    }

    pub fn image_required_by(&self) -> Option<u32> {
        self.programs
            .values()
            .find(|p| p.assembly.is_some() || !p.conditions.steps.is_empty())
            .map(|p| p.id)
    }

    /// Compiled functions are kept on the private host table, never in _G.
    pub fn install(&self, lua: &Lua, host: &mlua::Table, env: &mlua::Table) -> Result<()> {
        let prepare = |b: Block<'_>| -> Result<mlua::Function> {
            let f = compile(lua, b).map_err(|e| {
                anyhow::anyhow!("{:?} block at line {}: {e}", b.phase, b.first_line)
            })?;
            ensure!(f.set_environment(env.clone())?, "Missing Lua environment");
            Ok(f)
        };
        if !self.init.is_empty() {
            let initializers = lua.create_table()?;
            for (i, &block) in self.init.iter().enumerate() {
                let tab = lua.create_table()?;
                tab.set("run", prepare(block)?)?;
                tab.set("line", block.first_line)?;
                initializers.set(i + 1, tab)?;
            }
            host.set("init", initializers)?;
        }
        host.set(
            "hotkeySlots",
            lua.create_sequence_from(self.hotkeys.iter().copied())?,
        )?;
        host.set("qualified", self.qualified)?;
        let all = lua.create_table()?;
        for (&index, program) in &self.programs {
            let actions = lua.create_table()?;
            actions.set("assembly", program.assembly)?;
            let enable = lua.create_table()?;
            let disable = lua.create_table()?;
            let shared_only: Vec<Block<'_>> = program
                .blocks
                .iter()
                .copied()
                .filter(|b| b.phase == Phase::Shared)
                .collect();
            let enable_only: Vec<Block<'_>> = program
                .blocks
                .iter()
                .copied()
                .filter(|b| b.phase == Phase::Enable)
                .collect();
            let disable_only: Vec<Block<'_>> = program
                .blocks
                .iter()
                .copied()
                .filter(|b| b.phase == Phase::Disable)
                .collect();
            let can_merge_shared = program.conditions.steps.is_empty()
                && program.conditions.definitions.is_empty()
                && should_merge_shared(lua, &shared_only, &enable_only, &disable_only);
            if can_merge_shared {
                let shared_blocks: Vec<(usize, Block<'_>)> = program
                    .blocks
                    .iter()
                    .copied()
                    .enumerate()
                    .filter(|(_, b)| b.phase == Phase::Shared)
                    .collect();
                let enable_blocks: Vec<(usize, Block<'_>)> = program
                    .blocks
                    .iter()
                    .copied()
                    .enumerate()
                    .filter(|(_, b)| b.phase == Phase::Enable)
                    .collect();
                let disable_blocks: Vec<(usize, Block<'_>)> = program
                    .blocks
                    .iter()
                    .copied()
                    .enumerate()
                    .filter(|(_, b)| b.phase == Phase::Disable)
                    .collect();
                let push_separate =
                    |seq: &mlua::Table, phase: Phase, later: &[(usize, Block<'_>)]| -> Result<()> {
                        for &(n, block) in later {
                            let f = compile(lua, block).map_err(|e| {
                                anyhow::anyhow!(
                                    "Record #{}@{index}: {phase:?} block at line {}: {e}",
                                    program.id,
                                    block.first_line
                                )
                            })?;
                            ensure!(f.set_environment(env.clone())?, "Missing Lua environment");
                            let part = lua.create_table()?;
                            part.set("index", n)?;
                            part.set("line", block.first_line)?;
                            part.set(
                                "label",
                                format!("{phase:?} block at line {}", block.first_line),
                            )?;
                            part.set("run", f)?;
                            seq.push(part)?;
                        }
                        Ok(())
                    };
                let push_combined = |seq: &mlua::Table,
                                     phase: Phase,
                                     phase_blocks: &[(usize, Block<'_>)],
                                     chunk_count: usize|
                 -> Result<()> {
                    let mut all_blocks: Vec<Block<'_>> =
                        shared_blocks.iter().map(|(_, b)| *b).collect();
                    all_blocks.extend(phase_blocks.iter().map(|(_, b)| *b));
                    let (first_idx, label_phase, label_line) = phase_blocks
                        .first()
                        .map(|(i, b)| (*i, phase, b.first_line))
                        .unwrap_or_else(|| {
                            (
                                shared_blocks[0].0,
                                Phase::Shared,
                                shared_blocks[0].1.first_line,
                            )
                        });
                    let (start_line, combined) = join_lua_blocks(&all_blocks);
                    let f = compile_named(lua, &combined, format!("={label_phase:?}")).map_err(
                        |e| anyhow::anyhow!("Record #{}@{index}: {label_phase:?} block at line {label_line}: {e}", program.id),
                    )?;
                    ensure!(f.set_environment(env.clone())?, "Missing Lua environment");
                    let part = lua.create_table()?;
                    part.set("index", first_idx)?;
                    part.set("line", start_line)?;
                    part.set("chunks", chunk_count)?;
                    part.set(
                        "label",
                        format!("{label_phase:?} block at line {label_line}"),
                    )?;
                    part.set("run", f)?;
                    seq.push(part)?;
                    Ok(())
                };
                let lead = leading_blocks(&enable_only);
                push_combined(
                    &enable,
                    Phase::Enable,
                    &enable_blocks[..lead],
                    shared_blocks.len() + lead,
                )?;
                push_separate(&enable, Phase::Enable, &enable_blocks[lead..])?;
                if !disable_blocks.is_empty() {
                    let lead = leading_blocks(&disable_only);
                    push_combined(&disable, Phase::Disable, &disable_blocks[..lead], lead)?;
                    push_separate(&disable, Phase::Disable, &disable_blocks[lead..])?;
                }
            } else {
                for phase in [Phase::Shared, Phase::Enable, Phase::Disable] {
                    let seq = if phase == Phase::Disable {
                        &disable
                    } else {
                        &enable
                    };
                    let mut entries = Vec::new();
                    for (n, check) in program
                        .conditions
                        .steps
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| c.phase == phase)
                    {
                        let part = lua.create_table()?;
                        part.set("assertion", n)?;
                        part.set(
                            "label",
                            format!(
                                "{phase:?} AA {} at line {}",
                                match &check.action {
                                    crate::compat::plan::ImageAction::Verify(_) => "assert",
                                    crate::compat::plan::ImageAction::Store(name, _) =>
                                        name.as_str(),
                                    crate::compat::plan::ImageAction::Symbol(true, _) =>
                                        "registersymbol",
                                    crate::compat::plan::ImageAction::Symbol(false, _) =>
                                        "unregistersymbol",
                                },
                                check.line
                            ),
                        )?;
                        entries.push((check.line, part));
                    }
                    for (n, &block) in program
                        .blocks
                        .iter()
                        .enumerate()
                        .filter(|(_, b)| b.phase == phase)
                    {
                        let part = lua.create_table()?;
                        part.set("index", n)?;
                        part.set("line", block.first_line)?;
                        part.set(
                            "label",
                            format!("{phase:?} block at line {}", block.first_line),
                        )?;
                        let f = prepare(block).map_err(|e| {
                            anyhow::anyhow!("Record #{}@{index}: {e:#}", program.id)
                        })?;
                        part.set("run", f)?;
                        entries.push((block.first_line, part));
                    }
                    entries.sort_by_key(|(line, _)| *line);
                    for (_, part) in entries {
                        seq.push(part)?;
                    }
                }
            }
            actions.set("direct", program.direct)?;
            actions.set(
                "hideInactive",
                program.options.hide_children && !program.options.always_hide_children,
            )?;
            actions.set(
                "children",
                lua.create_sequence_from(program.children.iter().copied())?,
            )?;
            actions.set("activate", program.options.activate_children)?;
            actions.set("deactivate", program.options.deactivate_children)?;
            actions.set("localData", self.locals.contains_key(&index))?;
            actions.set(true, enable)?;
            actions.set(false, disable)?;
            all.raw_set(index, actions)?;
        }
        host.set("programs", all)?;
        host.set("root", self.root)?;
        host.set("targetPhase", self.target_phase)?;
        Ok(())
    }

    pub fn binding<'b>(
        &self,
        table: &'b Table,
        slot: usize,
        index: usize,
    ) -> mlua::Result<&'b crate::record::Hotkey> {
        table
            .entries
            .get(slot)
            .filter(|_| self.hotkeys.contains(&slot))
            .and_then(|entry| entry.hotkeys.as_ref())
            .and_then(|list| list.get(index))
            .filter(|binding| matches!(binding.action, Some(5..=7)))
            .ok_or_else(|| Error::runtime("Unapproved value binding"))
    }

    pub fn assertion(
        &self,
        index: usize,
        number: usize,
        state: &mut crate::scan::Offline,
    ) -> mlua::Result<&crate::compat::plan::ImageStep> {
        let check = self
            .programs
            .get(&index)
            .and_then(|p| p.conditions.steps.get(number))
            .ok_or_else(|| Error::runtime("Unknown AA assertion"))?;
        self.bind_at(index, check.phase, check.line, state)?;
        Ok(check)
    }

    pub fn bind(
        &self,
        index: usize,
        part: usize,
        state: &mut crate::scan::Offline,
    ) -> mlua::Result<()> {
        let program = &self.programs[&index];
        let block = program.blocks[part];
        self.bind_at(index, block.phase, block.first_line, state)
    }

    fn bind_at(
        &self,
        index: usize,
        phase: Phase,
        line: usize,
        state: &mut crate::scan::Offline,
    ) -> mlua::Result<()> {
        state.aliases.clear();
        for def in &self.programs[&index].conditions.definitions {
            if def.visible(phase, line) {
                if state.symbols.contains_key(&def.name)
                    && state.exports.get(&def.name) != Some(&index)
                {
                    return Err(Error::runtime(format!(
                        "AA define at line {} conflicts with Lua symbol '{}'",
                        def.line, def.name
                    )));
                }
                def.bind(&mut state.aliases);
            }
        }
        Ok(())
    }
}

impl Plan<'_> {
    pub(super) fn check_compilation(&self) -> Result<()> {
        Self::check_blocks(
            self.init
                .iter()
                .chain(self.programs.values().flat_map(|p| &p.blocks))
                .copied(),
        )
    }

    pub(super) fn check_blocks<'a>(blocks: impl Iterator<Item = Block<'a>>) -> Result<()> {
        let lua = super::vm()?;
        for block in blocks {
            compile(&lua, block)
                .with_context(|| format!("{:?} block at line {}", block.phase, block.first_line))?;
        }
        Ok(())
    }
}
