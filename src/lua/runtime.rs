use super::{Block, Phase, Script, compile, vm};
use crate::{
    Table,
    compat::identifier,
    record::{self, Packed, StringOptions},
    scan::{DisplayMode, Kind, MemoryImage, Offline, OfflineTarget},
};
use anyhow::Result;
use mlua::{Error, HookTriggers, Lua, VmState};
use serde::Serialize;
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    time::{Duration, Instant},
};

mod bindings;
mod capability;
mod cooperative;
pub use capability::Capability;
pub use cooperative::{Field, Tick};
mod clock;
mod lookup;
mod packed;
mod program;
mod selector;
pub use program::{AaBlocker, HotkeyCheck, HotkeyOwner, MixedCheck, MixedRecord, Preflight};
pub use selector::RecordSelector;
mod responses;
pub use responses::Responses;
mod search;
mod streams;
use crate::scan::offline::{Budget, Results};
pub use clock::TimerReport;

const MAX_LOG: usize = 32 * 1024;
const MAX_SYMBOLS: usize = 4096;

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct WriteReport {
    pub operations: usize,
    pub bytes: usize,
}

#[derive(Debug, Default, Serialize)]
pub struct VirtualReport {
    pub components: usize,
    pub dialogs: usize,
    pub clipboard_writes: usize,
    pub events: usize,
}

#[derive(Debug, Serialize)]
pub struct KeyboardReport {
    #[serde(skip_serializing_if = "is_zero")]
    pub record_actions: usize,
    pub created: usize,
    pub transitions: usize,
    pub callbacks: usize,
    pub suppressed: usize,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

/// Explicit per-run capabilities. Input files cannot grant permission to execute records.
#[derive(Default)]
pub struct Session<'a, T = u32> {
    pub id: Option<T>,
    pub image: Option<&'a MemoryImage>,
    pub allowed: &'a [T],
    pub hotkeys: &'a [T],
    pub advance_ms: u32,
    pub simulate: bool,
    pub responses: Option<&'a Responses>,
}

#[derive(Debug, Serialize)]
pub struct DependencyChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caller_entry: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record_entry: Option<usize>,
    pub caller_id: Option<u32>,
    pub record_id: u32,
    pub active: bool,
    pub cleanup: bool,
}

#[derive(Debug, Serialize)]
pub struct Run {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<DependencyChange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub virtual_ui: Option<VirtualReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyboard: Option<KeyboardReport>,
    pub chunks: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timers: Option<TimerReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub writes: Option<WriteReport>,
    pub output: Vec<String>,
    pub symbols: BTreeMap<String, u64>,
}

fn records(lua: &Lua, table: &Table) -> mlua::Result<mlua::Table> {
    let rows = lua.create_table_with_capacity(table.entries.len(), 0)?;
    for (i, e) in table.entries.iter().enumerate() {
        let row = lua.create_table()?;
        row.set("ID", e.id.trim().parse::<u32>().ok())?;
        row.set("Color", e.color)?;
        row.set("NoCheckbox", e.no_checkbox)?;
        row.set(
            "Collapsed",
            e.options().hide_children || e.options().always_hide_children,
        )?;
        let options = e.options();
        row.set("RecursiveSetValue", options.recursive_set_value)?;
        row.set("AlwaysHideChildren", options.always_hide_children)?;
        row.set(
            "ManualFold",
            options.allow_manual_collapse_and_expand || options.manual_expand_collapse,
        )?;
        row.set("Description", e.description.value.as_str())?;
        row.set("Address", e.address.value.as_str())?;
        row.set("AddressString", e.address.value.as_str())?;
        row.set("VarType", e.kind.as_str())?;
        if e.kind == "String" {
            // Editable strings may have been resized or converted since loading.
            let options = e
                .layout
                .map(|l| StringOptions {
                    units: l.units,
                    unicode: l.kind == Kind::Utf16,
                    codepage: false,
                })
                .or(e.source_string);
            if let Some(o) = options {
                let props = lua.create_table()?;
                props.set("Size", o.units)?;
                props.set("Unicode", o.unicode)?;
                props.set("Codepage", o.codepage)?;
                row.set("String", props)?;
            }
        }
        if let Some(d) = &e.dropdown {
            let props = lua.create_table()?;
            props.set("text", d.text.as_str())?;
            props.set("DropDownLinked", d.link.is_some())?;
            props.set(
                "DropDownLinkedMemrec",
                d.link.as_deref().unwrap_or_default(),
            )?;
            props.set("DropDownReadOnly", d.read_only)?;
            props.set("DropDownDescriptionOnly", d.description_only)?;
            props.set("DisplayAsDropDownListItem", d.display)?;
            row.set("dropdown", props)?;
        }
        row.set("CustomTypeName", e.custom_type.as_deref())?;
        row.set("Script", e.script.as_deref())?;
        row.set("Parent", e.parent)?;
        row.set(
            "IsGroupHeader",
            e.kind == "Group" && e.address.value.is_empty(),
        )?;
        row.set(
            "IsAddressGroupHeader",
            e.kind == "Group" && !e.address.value.is_empty(),
        )?;
        if let Some(bindings) = &e.hotkeys {
            let list = lua.create_table_with_capacity(bindings.len(), 0)?;
            for (index, binding) in bindings.iter().enumerate() {
                let info = lua.create_table()?;
                info.set("ID", binding.id)?;
                info.set(
                    "Keys",
                    lua.create_sequence_from(binding.keys.iter().copied())?,
                )?;
                info.set("Action", binding.action)?;
                info.set("Value", binding.value.as_str())?;
                info.set("Description", binding.description.as_str())?;
                list.raw_set(index + 1, info)?;
            }
            row.set("bindings", list)?;
        }
        row.set("OffsetCount", e.offsets.len())?;
        row.set(
            "OffsetText",
            lua.create_sequence_from(e.offsets.iter().map(String::as_str))?,
        )?;
        row.set(
            "ShowAsSigned",
            e.layout
                .is_some_and(|l| matches!(l.kind, Kind::I8 | Kind::I16 | Kind::I32 | Kind::I64)),
        )?;
        row.set(
            "ShowAsHex",
            e.layout.is_some_and(|l| l.display == DisplayMode::Hex),
        )?;
        if let Some(packed) = e.packed {
            packed.install(lua, &row)?;
        }
        rows.raw_set(i + 1, row)?;
    }
    Ok(rows)
}

fn read_layout(row: &mlua::Table) -> mlua::Result<record::Layout> {
    let name: String = row.raw_get("VarType")?;
    let custom: Option<String> = row.raw_get("CustomTypeName")?;
    let string = if let Some(props) = row.raw_get::<Option<mlua::Table>>("String")? {
        let codepage = props.get("Codepage")?;
        if codepage {
            return Err(Error::runtime("System code page unavailable offline"));
        }
        Some(StringOptions {
            units: props.get("Size")?,
            unicode: props.get("Unicode")?,
            codepage,
        })
    } else {
        None
    };
    record::value_layout(
        &name,
        custom.as_deref(),
        row.raw_get("ShowAsSigned")?,
        row.raw_get("ShowAsHex")?,
        string,
    )
    .ok_or_else(|| Error::runtime("Unsupported value type"))
}

fn environment(
    lua: &Lua,
    host: mlua::Table,
    rows: mlua::Table,
    version: Option<u32>,
    clock: mlua::AnyUserData,
) -> mlua::Result<(mlua::Table, mlua::Function)> {
    host.set("streams", lua.create_userdata(streams::Streams::default())?)?;
    lua.load(include_str!("api.lua"))
        .set_name("=Cheat Star")
        .call((
            host,
            rows,
            version,
            lua.load(include_str!("lifecycle.lua"))
                .set_name("=Cheat Star record lifecycle")
                .into_function()?,
            lua.load(include_str!("timers.lua"))
                .set_name("=Cheat Star timers")
                .into_function()?,
            clock,
            lua.load(include_str!("addresses.lua"))
                .set_name("=Cheat Star addresses")
                .into_function()?,
            lua.load(include_str!("types.lua"))
                .set_name("=Cheat Star types")
                .into_function()?,
            lua.load(include_str!("list.lua"))
                .set_name("=Cheat Star address list")
                .into_function()?,
            lua.load(include_str!("dropdowns.lua"))
                .set_name("=Cheat Star lists")
                .into_function()?,
            lua.load(include_str!("virtual.lua"))
                .set_name("=Cheat Star virtual components")
                .into_function()?,
            lua.load(include_str!("search.lua"))
                .set_name("=Cheat Star offline scans")
                .into_function()?,
            lua.load(include_str!("custom.lua"))
                .set_name("=Cheat Star custom types")
                .into_function()?,
            lua.load(include_str!("hotkeys.lua"))
                .set_name("=Cheat Star hotkeys")
                .into_function()?,
            lua.load(include_str!("streams.lua"))
                .set_name("=Cheat Star streams")
                .into_function()?,
        ))
}

// Inspect the same adapter as the runner, with no records or user code.
// Sentinel functions describe the selected capabilities and are never called.
pub(super) fn globals(mode: super::Availability) -> mlua::Result<Vec<(String, bool)>> {
    use super::Availability::*;
    let lua = vm()?;
    let host = lua.create_table()?;
    let stub = lua.create_function(|_, ()| Ok(()))?;
    host.set("unregister", stub.clone())?;
    match mode {
        Offline => {}
        LocalData => {
            host.set("localBytes", stub.clone())?;
            host.set("localState", stub)?;
        }
        Memory | Simulation => {
            host.set("width", 8)?;
            host.set("value", stub.clone())?;
            if mode == Simulation {
                host.set("patch", stub.clone())?;
                host.set("writeRecord", stub)?;
            }
        }
        _ => return Err(Error::runtime("Invalid Lua catalog mode")),
    }
    let (env, _) = environment(
        &lua,
        host.clone(),
        lua.create_table()?,
        None,
        lua.create_userdata(clock::Clock::default())?,
    )?;
    let virtuals: mlua::Table = host.get("virtuals")?;
    let mut names = vec![];
    for pair in env.pairs::<String, mlua::Value>() {
        let (name, value) = pair?;
        if value.is_function() {
            names.push((name, virtuals.contains_key(value)?))
        }
    }
    Ok(names)
}

fn check_limit(expired: bool) -> mlua::Result<()> {
    if expired {
        Err(Error::runtime("Lua instruction or time limit exceeded"))
    } else {
        Ok(())
    }
}

// These names deliberately bypass numeric, module and pointer resolution.
fn local_address(value: &str) -> Option<(&str, usize)> {
    let (name, offset) = match value.trim().split_once('+') {
        Some((base, tail)) => {
            let tail = tail.trim();
            let (digits, radix) = tail.strip_prefix('#').map_or((tail, 16), |v| (v, 10));
            if !digits.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            (base.trim(), usize::from_str_radix(digits, radix).ok()?)
        }
        None => (value.trim(), 0),
    };
    identifier(name).then_some((name, offset))
}

impl Table {
    /// Run only the table initializer, or initialize and exercise a single
    /// Lua record with optional AA expression definitions in a fresh offline environment.
    pub fn run_lua(&self, id: Option<u32>) -> Result<Run> {
        self.run_lua_with_image(id, None)
    }

    /// The caller selects the image. Scripts cannot change it or open files.
    pub fn run_lua_with_image(&self, id: Option<u32>, image: Option<&MemoryImage>) -> Result<Run> {
        self.run_lua_with_dependencies(id, image, &[])
    }

    /// Dependencies may be activated explicitly via Active. Listing a record never runs it.
    pub fn run_lua_with_dependencies(
        &self,
        id: Option<u32>,
        image: Option<&MemoryImage>,
        allowed: &[u32],
    ) -> Result<Run> {
        self.run_lua_for(id, image, allowed, 0)
    }

    /// Advance virtual time after activation and before disabling the root.
    pub fn run_lua_for(
        &self,
        id: Option<u32>,
        image: Option<&MemoryImage>,
        allowed: &[u32],
        advance_ms: u32,
    ) -> Result<Run> {
        self.run_lua_session(id, image, allowed, advance_ms, false, None)
    }

    /// Simulate writes on a private copy. The input and XML always remain unchanged.
    pub fn run_lua_simulated(
        &self,
        id: Option<u32>,
        image: &MemoryImage,
        allowed: &[u32],
        advance_ms: u32,
    ) -> Result<Run> {
        self.run_lua_session(id, Some(image), allowed, advance_ms, true, None)
    }

    /// Optional per-run responses are private to the virtual components.
    pub fn run_lua_session(
        &self,
        id: Option<u32>,
        image: Option<&MemoryImage>,
        allowed: &[u32],
        advance_ms: u32,
        simulate: bool,
        responses: Option<&Responses>,
    ) -> Result<Run> {
        self.run_lua_with_options(Session {
            id,
            image,
            allowed,
            advance_ms,
            simulate,
            responses,
            ..Session::default()
        })
    }

    pub fn run_lua_with_options(&self, options: Session<'_>) -> Result<Run> {
        self.run_session(options, &[])
    }

    /// Like run_lua_with_options, accepting ID@ENTRY selectors for duplicate IDs.
    pub fn run_lua_selected(&self, options: Session<'_, RecordSelector>) -> Result<Run> {
        self.run_session(options, &[])
    }

    /// Permit read-only local exports for an explicit subset of the root and dependencies.
    pub fn run_lua_with_local_data(
        &self,
        options: Session<'_, RecordSelector>,
        local_data: &[RecordSelector],
    ) -> Result<Run> {
        self.run_session(options, local_data)
    }

    fn run_session<T: Copy + Into<RecordSelector>>(
        &self,
        options: Session<'_, T>,
        local_data: &[RecordSelector],
    ) -> Result<Run> {
        self.execute_session(options, local_data, None)
    }

    /// Return the private final image only on success. A cooperative harness
    /// may inspect named fields without giving a Lua VM access to any process.
    pub fn simulate_image(
        &self,
        id: RecordSelector,
        original: &MemoryImage,
        advance_ms: u32,
    ) -> Result<(Run, MemoryImage)> {
        let mut final_image = None;
        let run = self.execute_session(
            Session {
                id: Some(id),
                image: Some(original),
                simulate: true,
                advance_ms,
                ..Default::default()
            },
            &[],
            Some(&mut final_image),
        )?;
        Ok((
            run,
            final_image.expect("simulation always supplies an image"),
        ))
    }

    fn execute_session<T: Copy + Into<RecordSelector>>(
        &self,
        options: Session<'_, T>,
        local_data: &[RecordSelector],
        result: Option<&mut Option<MemoryImage>>,
    ) -> Result<Run> {
        let Session {
            image,
            advance_ms,
            simulate,
            responses,
            ..
        } = options;
        anyhow::ensure!(
            !simulate || image.is_some(),
            "Simulated writes require an image"
        );
        let keys = responses.map_or(&[][..], |r| r.keys.as_slice());
        let clock = clock::Clock::new(advance_ms, keys)?;
        let mut keyboard = None;
        let plan = program::Plan::prepare_with_local_data(self, &options, local_data)?;
        let local_banks = RefCell::new(BTreeMap::new());
        if let Some(id) = plan.image_required_by() {
            anyhow::ensure!(image.is_some(), "Record #{id}: AA assert requires --memory");
        }
        let lua = vm()?;
        let clock = lua.create_userdata(clock)?;
        let mut chunks = 0;
        let mut virtual_ui = None;
        let mut dependencies = Vec::new();
        let stack = RefCell::new(Vec::new());
        let offline = RefCell::new(Offline::default());
        let names = RefCell::new(lookup::Names::default());
        let image = image.map(|m| RefCell::new(Cow::Borrowed(m)));
        let writes = Cell::new(WriteReport::default());
        let patch = |at: u64, data: &[u8]| -> mlua::Result<()> {
            let mut report = writes.get();
            if report.operations >= 4096 || report.bytes + data.len() > 1024 * 1024 {
                return Err(Error::runtime("Simulated write limit exceeded"));
            }
            let memory = image
                .as_ref()
                .ok_or_else(|| Error::runtime("Missing memory image"))?;
            memory
                .borrow_mut()
                .to_mut()
                .replace(at, data)
                .map_err(Error::external)?;
            report.operations += 1;
            report.bytes += data.len();
            names.borrow_mut().invalidate();
            writes.set(report);
            Ok(())
        };
        let resolve = |target: OfflineTarget<'_>| {
            let memory = image.as_ref().map(RefCell::borrow);
            self.offline_address(
                target,
                &offline.borrow(),
                memory.as_deref().map(AsRef::as_ref),
            )
            .map_err(Error::external)
        };
        let mut output = Vec::new();
        let mut bytes = 0;
        let expired = Rc::new(Cell::new(false));
        lua.scope(|scope| {
            let host = lua.create_table()?;
            if !plan.locals.is_empty() {
                host.set(
                    "localState",
                    scope.create_function(|_, (index, active): (usize, bool)| {
                        if active {
                            let layout = plan
                                .locals
                                .get(&index)
                                .ok_or_else(|| Error::runtime("Missing local layout"))?;
                            local_banks.borrow_mut().insert(index, layout.activate());
                        } else {
                            local_banks.borrow_mut().remove(&index);
                        }
                        Ok(())
                    })?,
                )?;
                host.set(
                    "localBytes",
                    scope.create_function(
                        |lua, (index, line, expr, count): (usize, usize, mlua::String, usize)| {
                            if !(1..=4096).contains(&count) {
                                return Err(Error::runtime("Local reads require 1 to 4096 bytes"));
                            }
                            if expr.as_bytes().len() > 300 {
                                return Ok(None);
                            }
                            let Ok(text) = expr.to_str() else {
                                return Ok(None);
                            };
                            let Some((name, offset)) = local_address(&text) else {
                                return Ok(None);
                            };
                            let banks = local_banks.borrow();
                            banks
                                .get(&index)
                                .and_then(|bank| {
                                    bank.read_at(name, offset, count, (line != 0).then_some(line))
                                })
                                .map(|data| lua.create_string(data))
                                .transpose()
                        },
                    )?,
                )?;
            }
            host.set(
                "dependency",
                scope.create_function_mut(
                    |_,
                     (caller_id, record_id, active, cleanup, caller, target): (
                        Option<u32>,
                        u32,
                        bool,
                        bool,
                        Option<usize>,
                        usize,
                    )| {
                        dependencies.push(DependencyChange {
                            caller_entry: caller.filter(|_| plan.qualified),
                            record_entry: plan.qualified.then_some(target),
                            caller_id,
                            record_id,
                            active,
                            cleanup,
                        });
                        Ok(())
                    },
                )?,
            )?;
            host.set(
                "check",
                scope.create_function(|_, ()| check_limit(expired.get()))?,
            )?;
            host.set(
                "print",
                scope.create_function_mut(|_, line: String| {
                    bytes += line.len() + 1;
                    if bytes > MAX_LOG || output.len() >= 256 {
                        return Err(Error::runtime("Lua output limit exceeded"));
                    }
                    output.push(line);
                    Ok(())
                })?,
            )?;
            host.set(
                "resolve",
                scope
                    .create_function(|_, expr: String| resolve(OfflineTarget::Expression(&expr)))?,
            )?;
            host.set(
                "describe",
                scope.create_function(|_, (at, modules, symbols): (u64, bool, bool)| {
                    let memory = image.as_ref().map(RefCell::borrow);
                    names.borrow_mut().describe(
                        self,
                        &offline.borrow(),
                        memory.as_deref().map(AsRef::as_ref),
                        at,
                        modules,
                        symbols,
                    )
                })?,
            )?;
            host.set(
                "current",
                scope.create_function(|_, (index, base): (usize, bool)| {
                    let target = if base {
                        OfflineTarget::PointerBase(index)
                    } else {
                        OfflineTarget::Record(index)
                    };
                    resolve(target)
                })?,
            )?;
            host.set(
                "setParent",
                scope.create_function(|_, (slot, parent): (usize, Option<usize>)| {
                    offline.borrow_mut().set_parent(slot, parent);
                    Ok(())
                })?,
            )?;
            host.set(
                "removeRecord",
                scope.create_function(|_, slot: usize| {
                    offline.borrow_mut().remove_record(slot);
                    Ok(())
                })?,
            )?;
            host.set(
                "setAddress",
                scope.create_function(
                    |_, (index, address, offsets): (usize, String, Vec<String>)| {
                        offline
                            .borrow_mut()
                            .replace_address(index, address, offsets)
                            .map_err(Error::external)
                    },
                )?,
            )?;
            host.set(
                "offset",
                scope
                    .create_function(|_, text: String| Ok(offline.borrow().offset(self, &text)))?,
            )?;
            host.set(
                "register",
                scope.create_function(|_, (original, value): (String, u64)| {
                    let name = original.to_ascii_lowercase();
                    if !identifier(&name)
                        || name.bytes().all(|c| c.is_ascii_hexdigit())
                        || self.symbols.contains_key(&name)
                        || offline.borrow().aliases.contains_key(&name)
                    {
                        return Err(Error::runtime("Invalid or reserved symbol name"));
                    }
                    let map = &mut offline.borrow_mut().symbols;
                    if map.len() >= MAX_SYMBOLS && !map.contains_key(&name) {
                        return Err(Error::runtime("Lua symbol limit exceeded"));
                    }
                    names.borrow_mut().register(&name, Some(original));
                    map.insert(name, value);
                    Ok(())
                })?,
            )?;
            host.set(
                "unregister",
                scope.create_function(|_, name: String| {
                    let key = name.to_ascii_lowercase();
                    if offline.borrow_mut().symbols.remove(&key).is_some() {
                        names.borrow_mut().register(&key, None);
                    }
                    Ok(())
                })?,
            )?;
            if let Some(memory) = &image {
                host.set("width", memory.borrow().width)?;
                let mut budget = Budget::default();
                host.set(
                    "scan",
                    scope.create_function_mut(
                        move |_, (params, old): (mlua::Table, Option<mlua::AnyUserData>)| {
                            let request = search::request(params)?;
                            let previous =
                                old.as_ref().map(|u| u.borrow::<Results>()).transpose()?;
                            memory
                                .borrow()
                                .search(request, previous.as_deref(), &mut budget)
                                .map_err(Error::external)
                        },
                    )?,
                )?;
                host.set(
                    "hitValue",
                    scope.create_function(|_, (hits, i): (mlua::AnyUserData, usize)| {
                        hits.borrow::<Results>()?
                            .value(&memory.borrow(), i)
                            .map_err(Error::external)
                    })?,
                )?;
                host.set(
                    "modules",
                    scope.create_function(|lua, (): ()| lookup::modules(lua, &memory.borrow()))?,
                )?;
                host.set(
                    "region",
                    scope.create_function(|lua, at: u64| {
                        lookup::region(lua, &memory.borrow(), at)
                    })?,
                )?;
                host.set(
                    "inModule",
                    scope.create_function(|_, at: u64| {
                        Ok(memory.borrow().module_at(at).is_some())
                    })?,
                )?;
                host.set(
                    "moduleSize",
                    scope.create_function(|_, name: String| {
                        Ok(memory.borrow().module_size(&name))
                    })?,
                )?;
                if simulate {
                    host.set(
                        "encodeString",
                        lua.create_function(|lua, (text, wide): (mlua::String, bool)| {
                            let raw = text.as_bytes();
                            let bytes = raw.split(|&v| v == 0).next().unwrap_or_default();
                            if bytes.is_empty() || bytes.len() > 4096 {
                                return Err(Error::runtime("Expected 1..4096 string bytes"));
                            }
                            if !wide {
                                return lua.create_string(bytes);
                            }
                            let encoded: Vec<_> = std::str::from_utf8(bytes)
                                .map_err(Error::external)?
                                .encode_utf16()
                                .flat_map(u16::to_le_bytes)
                                .collect();
                            if encoded.len() > 4096 {
                                return Err(Error::runtime("Wide string exceeds 4096 bytes"));
                            }
                            lua.create_string(encoded)
                        })?,
                    )?;
                    host.set(
                        "patch",
                        scope.create_function(|_, (at, data): (u64, mlua::String)| {
                            patch(at, &data.as_bytes())
                        })?,
                    )?;
                    host.set(
                        "hotkeyValue",
                        scope.create_function(
                            |_, (slot, index, row): (usize, usize, mlua::Table)| {
                                let binding = plan.binding(self, slot, index)?;
                                let at = resolve(OfflineTarget::Record(slot))?;
                                let data = bindings::encode(
                                    binding,
                                    read_layout(&row)?,
                                    &memory.borrow(),
                                    at,
                                )
                                .map_err(Error::external)?;
                                patch(at, &data)
                            },
                        )?,
                    )?;
                    // Validate every target against the same snapshot before any mutation.
                    host.set(
                        "writeRecord",
                        scope.create_function(
                            |_, (rows, input, numerical): (mlua::Table, String, bool)| {
                                let mut batch = Vec::new();
                                let mut total = 0;
                                let mut ranges = std::collections::BTreeMap::new();
                                for pair in rows.sequence_values::<mlua::Table>() {
                                    let pair = pair?;
                                    let slot = pair.raw_get::<usize>(1)?;
                                    let row = pair.raw_get::<mlua::Table>(2)?;
                                    let at = resolve(OfflineTarget::Record(slot))?;
                                    let data = if let Some(packed) = Packed::from_row(&row)? {
                                        packed
                                            .encode(&memory.borrow(), at, &input, numerical)
                                            .map_err(Error::external)?
                                    } else {
                                        let layout = read_layout(&row)?;
                                        if layout.kind.text() {
                                            return Err(Error::runtime(
                                                "Unsupported record write type",
                                            ));
                                        }
                                        let number =
                                            if !numerical && layout.display == DisplayMode::Hex {
                                                let hex = input.trim().trim_start_matches("0x");
                                                u64::from_str_radix(hex, 16)
                                                    .map_err(Error::external)?
                                                    .to_string()
                                            } else {
                                                input.clone()
                                            };
                                        layout.kind.encode(&number).map_err(Error::external)?
                                    };
                                    let end = at
                                        .checked_add(data.len() as u64)
                                        .ok_or_else(|| Error::runtime("Address overflow"))?;
                                    if ranges
                                        .range(..end)
                                        .next_back()
                                        .is_some_and(|(_, last)| *last > at)
                                        || memory.borrow().bytes(at, data.len()).is_none()
                                    {
                                        return Err(Error::runtime(
                                            "Missing or overlapping record data",
                                        ));
                                    }
                                    ranges.insert(at, end);
                                    total += data.len();
                                    batch.push((at, data));
                                    if batch.len() + writes.get().operations > 4096
                                        || total + writes.get().bytes > 1024 * 1024
                                    {
                                        return Err(Error::runtime(
                                            "Simulated write limit exceeded",
                                        ));
                                    }
                                }
                                for (at, data) in batch {
                                    patch(at, &data)?;
                                }
                                Ok(())
                            },
                        )?,
                    )?;
                }
                let mut copied = 0usize;
                host.set(
                    "copyBytes",
                    scope.create_function_mut(move |lua, (at, count): (u64, usize)| {
                        if !(1..=1024 * 1024).contains(&count) || copied + count > 64 * 1024 * 1024
                        {
                            return Err(Error::runtime("Offline copy limit exceeded"));
                        }
                        copied += count;
                        memory
                            .borrow()
                            .bytes(at, count)
                            .map(|data| lua.create_string(data))
                            .transpose()
                    })?,
                )?;
                host.set(
                    "bytes",
                    scope.create_function(|lua, (at, count): (u64, usize)| {
                        if !(1..=4096).contains(&count) {
                            return Err(Error::runtime("Expected 1..4096 bytes"));
                        }
                        memory
                            .borrow()
                            .bytes(at, count)
                            .map(|data| lua.create_string(data))
                            .transpose()
                    })?,
                )?;
                host.set(
                    "text",
                    scope.create_function(|lua, (at, limit, wide): (u64, usize, bool)| {
                        if !(1..=65536).contains(&limit) {
                            return Err(Error::runtime("Expected 1..65536 string bytes"));
                        }
                        let memory = memory.borrow();
                        let Some(data) = memory.available(at) else {
                            return Ok(None);
                        };
                        let data = &data[..limit.min(data.len())];
                        if wide {
                            let units = data
                                .as_chunks::<2>()
                                .0
                                .iter()
                                .copied()
                                .map(u16::from_le_bytes)
                                .take_while(|&n| n != 0);
                            let text: String = char::decode_utf16(units)
                                .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                                .collect();
                            Ok(Some(lua.create_string(text)?))
                        } else {
                            let bytes = data.split(|&v| v == 0).next().unwrap_or_default();
                            Ok(Some(lua.create_string(bytes)?))
                        }
                    })?,
                )?;
                host.set(
                    "value",
                    scope.create_function(|_, (index, row): (usize, mlua::Table)| {
                        if let Some(packed) = Packed::from_row(&row)? {
                            let at = resolve(OfflineTarget::Record(index))?;
                            return packed.value(&memory.borrow(), at).map_err(Error::external);
                        }
                        let layout = read_layout(&row)?;
                        let state = offline.borrow();
                        let (watch, _) = self
                            .compile_watch(index, Some(&state), layout)
                            .map_err(Error::external)?;
                        memory
                            .borrow()
                            .value(&watch, &state.symbols)
                            .map_err(Error::external)
                    })?,
                )?;
            }
            // No borrow of aliases survives a nested activation. Restore the caller's
            // exact bindings when the dependency returns, including on an error.
            host.set(
                "enter",
                scope.create_function(|_, ()| {
                    stack
                        .borrow_mut()
                        .push(std::mem::take(&mut offline.borrow_mut().aliases));
                    Ok(())
                })?,
            )?;
            host.set(
                "leave",
                scope.create_function(|_, ()| {
                    let old = stack
                        .borrow_mut()
                        .pop()
                        .ok_or_else(|| Error::runtime("Missing record context"))?;
                    offline.borrow_mut().aliases = old;
                    Ok(())
                })?,
            )?;
            host.set(
                "bind",
                scope.create_function(|_, (index, part): (usize, usize)| {
                    let state = &mut *offline.borrow_mut();
                    plan.bind(index, part, &mut state.aliases, &state.symbols)
                })?,
            )?;
            if let Some(memory) = &image {
                host.set(
                    "assertAA",
                    scope.create_function(|_, (index, check): (usize, usize)| {
                        let check = plan.assertion(index, check, &mut offline.borrow_mut())?;
                        let at = resolve(OfflineTarget::Expression(&check.expression))?;
                        use crate::compat::plan::ImageAction;
                        let expected = match &check.action {
                            ImageAction::Verify(bytes) => bytes,
                            ImageAction::Store(data) => return patch(at, data),
                        };
                        let snapshot = memory.borrow();
                        let bytes = snapshot
                            .bytes(at, expected.len())
                            .ok_or_else(|| Error::runtime(format!("Missing bytes at {at:X}")))?;
                        if let Some(offset) = expected
                            .iter()
                            .zip(bytes)
                            .position(|(&(value, mask), byte)| byte & mask != value)
                        {
                            return Err(Error::runtime(format!(
                                "Pattern mismatch at {at:X} + {offset}"
                            )));
                        }
                        Ok(())
                    })?,
                )?;
            }
            if let Some(responses) = responses {
                responses.install(&lua, &host)?;
            }
            let (env, run) = environment(
                &lua,
                host.clone(),
                records(&lua, self)?,
                self.version.parse().ok(),
                clock.clone(),
            )?;
            plan.install(&lua, &host, &env).map_err(Error::external)?;
            let flag = expired.clone();
            let start = Instant::now();
            let budget = Cell::new(2000_u32);
            lua.set_hook(
                HookTriggers::new().every_nth_instruction(1000),
                move |_, _| {
                    budget.set(budget.get().saturating_sub(1));
                    if budget.get() == 0 || start.elapsed() > Duration::from_secs(2) {
                        flag.set(true);
                    }
                    check_limit(flag.get())?;
                    Ok(VmState::Continue)
                },
            )?;
            chunks = run.call::<usize>(())?;
            let stats: mlua::Table = host.get("keyStats")?;
            if stats.get::<bool>("used")? {
                keyboard = Some(KeyboardReport {
                    record_actions: stats.get("actions")?,
                    created: stats.get("created")?,
                    transitions: stats.get("transitions")?,
                    callbacks: stats.get("callbacks")?,
                    suppressed: stats.get("suppressed")?,
                });
            }
            let stats: mlua::Table = host.get("virtualStats")?;
            if stats.get::<bool>("used")? {
                virtual_ui = Some(VirtualReport {
                    components: stats.get("components")?,
                    dialogs: stats.get("dialogs")?,
                    clipboard_writes: stats.get("clipboard_writes")?,
                    events: stats.get("events")?,
                });
            }
            check_limit(expired.get())?;
            Ok(())
        })?;
        let report = clock.take::<clock::Clock>()?.report;
        if let Some(result) = result {
            *result = image.map(|m| m.into_inner().into_owned());
        }
        Ok(Run {
            dependencies,
            virtual_ui,
            keyboard,
            chunks,
            timers: (report.elapsed_ms > 0).then_some(report),
            output,
            writes: simulate.then(|| writes.get()),
            symbols: offline.into_inner().symbols,
        })
    }
}
