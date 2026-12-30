//! One JSON command and one answer per line. A failed operation never commits
//! a replacement snapshot or changes the open document.
pub(crate) mod mcp;

use anyhow::{Context, Result, ensure};
use cheat_star::{
    Table,
    compat::{
        InjectionKind, InjectionTemplateOptions, check_aa_script_image, check_aa_script_session,
        generate_injection_template_image, generate_injection_template_session,
        run_aa_script_session,
    },
    scan::{
        AccessError, AccessMode, AccessWatcher, CommonalityOptions, Filter, Freezer,
        InstructionAddressWatcher, Kind, Launched, Matches, MemoryImage, PointerPath,
        PointerScanOptions, PointerScanResult, Process, Progress, RemoteProt, Request, Session,
        Snapshot, WatchAccess, WritePolicy, assemble_line,
    },
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    io::{self, BufRead, Read, Write},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

fn lua_timeout() -> Result<Duration> {
    let secs = match std::env::var_os("CHEAT_STAR_LUA_TIMEOUT") {
        None => 5,
        Some(v) => v
            .to_str()
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|n| (1..=3600).contains(n))
            .context("CHEAT_STAR_LUA_TIMEOUT must be 1..3600 seconds")?,
    };
    Ok(Duration::from_secs(secs))
}

pub enum Start {
    Image(PathBuf),
    Pid {
        pid: u32,
        allow_write: bool,
    },
    Launch {
        program: OsString,
        args: Vec<OsString>,
        allow_write: bool,
    },
}

enum OwnedChild {
    Launched(Launched),
    #[cfg(test)]
    FailStop(&'static str),
}

impl OwnedChild {
    fn pid(&self) -> Option<u32> {
        match self {
            Self::Launched(child) => Some(child.pid()),
            #[cfg(test)]
            Self::FailStop(_) => None,
        }
    }

    fn stop(&mut self) -> Result<()> {
        match self {
            Self::Launched(child) => child.stop(),
            #[cfg(test)]
            Self::FailStop(message) => anyhow::bail!("{message}"),
        }
    }
}

enum Target {
    Image(MemoryImage),
    Linux {
        session: Arc<Session>,
        launched: Option<OwnedChild>,
    },
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Connect {
        pid: Option<u32>,
        image: Option<PathBuf>,
    },
    Status,
    Chains {
        roots: Vec<u64>,
        target: u64,
        other: PathBuf,
        moved: u64,
        depth: usize,
    },
    Open {
        path: PathBuf,
    },
    First {
        kind: Kind,
        value: Option<String>,
        high: Option<String>,
    },
    Next {
        filter: String,
        value: Option<String>,
        high: Option<String>,
    },
    Query {
        request: Request,
        #[serde(default)]
        refine: bool,
    },
    Modules,
    Disassemble {
        address: u64,
        count: Option<usize>,
    },
    Assemble {
        address: u64,
        instruction: String,
    },
    AutoAssembleCheck {
        script: String,
        #[serde(default)]
        enable: Option<bool>,
        #[serde(default)]
        allow_code_patch: Option<bool>,
    },
    AutoAssemble {
        script: String,
        #[serde(default)]
        enable: Option<bool>,
        #[serde(default)]
        allow_code_patch: Option<bool>,
    },
    InjectionTemplate {
        address: u64,
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        symbol: Option<String>,
        #[serde(default)]
        alloc_size: Option<usize>,
    },
    Alloc {
        size: usize,
        #[serde(default)]
        near: Option<u64>,
        #[serde(default)]
        allow_code_patch: Option<bool>,
    },
    /// Read the speed of the game's clocks, or change it.
    Speed {
        speed: Option<f64>,
        allow_code_patch: Option<bool>,
    },
    Dealloc {
        address: u64,
        #[serde(default)]
        size: Option<usize>,
        #[serde(default)]
        allow_code_patch: Option<bool>,
    },
    WatchStart {
        address: u64,
        kind: String,
        size: u8,
    },
    WatchHits,
    WatchStop,
    WatchInstructionStart {
        address: u64,
    },
    WatchInstructionHits,
    WatchInstructionStop,
    CommonalityScan {
        group1: Vec<u64>,
        group2: Vec<u64>,
        #[serde(default)]
        source: Option<String>,
        #[serde(default)]
        start_offset: Option<i64>,
        #[serde(default)]
        size: Option<usize>,
        #[serde(default)]
        follow_pointers: Option<bool>,
        #[serde(default)]
        sub_size: Option<usize>,
        #[serde(default)]
        include_disjoint: Option<bool>,
        #[serde(default)]
        max_results: Option<usize>,
    },
    AobModule {
        module: String,
        pattern: String,
        #[serde(default)]
        protection: Option<String>,
    },
    PointerScan {
        target: u64,
        max_depth: Option<usize>,
        max_offset: Option<u64>,
        static_only: Option<bool>,
        max_results: Option<usize>,
        max_edges: Option<usize>,
        max_visits: Option<usize>,
        unaligned: Option<bool>,
    },
    PointerRescan {
        target: u64,
    },
    PointerAdd {
        index: usize,
        name: String,
        kind: Kind,
        #[serde(default)]
        bytes: Option<usize>,
    },
    Add {
        row: usize,
        name: String,
    },
    Watch {
        entry: usize,
    },
    Write {
        address: Option<u64>,
        kind: Option<Kind>,
        value: Option<String>,
        hex: Option<String>,
        entry: Option<usize>,
    },
    Freeze {
        entry: usize,
        value: String,
    },
    Unfreeze {
        entry: Option<usize>,
    },
    RunLua {
        record: Option<String>,
        #[serde(default)]
        allow_records: Vec<String>,
        #[serde(default)]
        advance_ms: Option<u32>,
    },
    Save {
        path: PathBuf,
    },
    Disconnect,
    Quit,
}

#[derive(Default)]
struct State {
    allow_write: bool,
    /// Memory that single values may be written to.
    policy: WritePolicy,
    target: Option<Target>,
    freezer: Option<Freezer>,
    watcher: Option<AccessWatcher>,
    insn_watcher: Option<InstructionAddressWatcher>,
    table: Option<Table>,
    snapshot: Option<Arc<Snapshot>>,
    matches: Option<Matches>,
    pointers: Option<PointerScanResult>,
    symbols: BTreeMap<String, u64>,
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some(mut watcher) = self.watcher.take() {
            let _ = watcher.stop();
        }
        if let Some(mut insn_watcher) = self.insn_watcher.take() {
            let _ = insn_watcher.stop();
        }
        if let Some(freezer) = self.freezer.take() {
            freezer.stop();
        }
        let _ = self.reset(None);
    }
}

fn pointer_path_json(path: &PointerPath) -> Value {
    json!({
        "module": path.module,
        "base_offset": path.base_offset,
        "root": path.root,
        "offsets": path.offsets,
        "base": path.base_expression(),
        "expression": path.expression(),
    })
}

fn parse_hex_bytes(input: &str) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    for word in input.split_ascii_whitespace() {
        ensure!(
            word.len().is_multiple_of(2) && word.bytes().all(|c| c.is_ascii_hexdigit()),
            "Expected hexadecimal byte pairs"
        );
        for i in (0..word.len()).step_by(2) {
            data.push(u8::from_str_radix(&word[i..i + 2], 16)?);
        }
    }
    ensure!(!data.is_empty(), "Expected at least one byte");
    Ok(data)
}

impl State {
    fn access_mode(&self) -> AccessMode {
        if self.allow_write {
            AccessMode::ReadWrite
        } else {
            AccessMode::ReadOnly
        }
    }

    fn reset(&mut self, target: Option<Target>) -> Result<()> {
        if let Some(mut watcher) = self.watcher.take() {
            let _ = watcher.stop();
        }
        if let Some(mut insn_watcher) = self.insn_watcher.take() {
            let _ = insn_watcher.stop();
        }
        if let Some(Target::Linux {
            launched: Some(child),
            ..
        }) = &mut self.target
        {
            child.stop()?;
        }
        if let Some(freezer) = self.freezer.take() {
            freezer.stop();
        }
        self.target = target;
        self.snapshot = None;
        self.matches = None;
        self.symbols.clear();
        if cheat_star::scan::is_subreaper().unwrap_or(false) {
            let exclude: Vec<u32> = match &self.target {
                Some(Target::Linux {
                    launched: Some(child),
                    ..
                }) => child.pid().into_iter().collect(),
                _ => Vec::new(),
            };
            cheat_star::scan::reap_adopted(&exclude);
        }
        Ok(())
    }

    /// Disconnect after an error if the process has exited or was replaced.
    fn drop_closed_target(&mut self) -> bool {
        let closed = matches!(&self.target, Some(Target::Linux { session, .. })
            if session.process().check().is_err());
        if closed {
            let _ = self.reset(None);
        }
        closed
    }

    fn run(&mut self, cmd: Command) -> Result<Value> {
        use Command::*;
        let progress = Progress::default();
        let data = self.target.as_ref();
        let target = || data.context("Disconnected");
        let context = match data {
            Some(Target::Linux { .. }) => "linux",
            Some(Target::Image(_)) => "image",
            None => "disconnected",
        };
        let scan = |before, filter| match target()? {
            Target::Linux { session, .. } => session.run(before, filter, &progress),
            Target::Image(m) => m.scan(before, filter, &progress, 512),
        };
        let document = || self.table.as_ref().context("No open table");
        let snapshot = match cmd {
            Connect { pid, image } => {
                let mode = self.access_mode();
                let fresh = match (pid, image) {
                    (Some(pid), None) => {
                        let session = Process::by_pid(pid)?.attach_mode(mode)?;
                        let session = Arc::new(session.with_write_policy(self.policy));
                        let preserved = match &mut self.target {
                            Some(Target::Linux { launched, .. })
                                if launched.as_ref().is_some_and(|l| l.pid() == Some(pid)) =>
                            {
                                launched.take()
                            }
                            _ => None,
                        };
                        Target::Linux {
                            session,
                            launched: preserved,
                        }
                    }
                    (None, Some(path)) => Target::Image(MemoryImage::open(&path)?),
                    _ => anyhow::bail!("Supply exactly one pid or image"),
                };
                self.reset(Some(fresh))?;
                return self.run(Status);
            }
            Status => {
                let (pid, writable) = if let Some(Target::Linux { session, .. }) = data {
                    session.process().check()?;
                    (Some(session.process().pid), session.is_writable())
                } else {
                    (None, false)
                };
                let freeze_status = self
                    .freezer
                    .as_ref()
                    .map(Freezer::status)
                    .unwrap_or_default();
                return Ok(json!({
                    "context": context,
                    "pid": pid,
                    "writable": writable,
                    "frozen": freeze_status.active,
                    "freeze_fatal": freeze_status.fatal,
                    "freeze_errors": freeze_status.errors,
                    "entries": self.table.as_ref().map(|t| t.entries.len()),
                    "changed": self.table.as_ref().is_some_and(Table::changed),
                    "snapshot": self.snapshot.is_some(),
                    "query": self.matches.is_some(),
                    "pointers": self.pointers.as_ref().map_or(0, |p| p.paths.len()),
                    "truncated_edges": self.pointers.as_ref().is_some_and(|p| p.truncated_edges),
                    "truncated_results": self.pointers.as_ref().is_some_and(|p| p.truncated_results),
                    "truncated_search": self.pointers.as_ref().is_some_and(|p| p.truncated_search),
                }));
            }
            Chains {
                roots,
                target: at,
                other,
                moved,
                depth,
            } => {
                let Target::Image(image) = target()? else {
                    anyhow::bail!("Chains require two offline images")
                };
                let chains =
                    image.verified_chains(&roots, at, &MemoryImage::open(&other)?, moved, depth)?;
                return Ok(json!({"context":context,"chains":chains}));
            }
            Open { path } => {
                ensure!(
                    !self.table.as_ref().is_some_and(Table::changed),
                    "Unsaved changes"
                );
                let t = Table::open(&path)?;
                let n = t.entries.len();
                if let Some(freezer) = &self.freezer {
                    freezer.clear();
                }
                self.table = Some(t);
                return Ok(json!({"entries":n}));
            }
            First { kind, value, high } => {
                let filter = match (value, high) {
                    (Some(lo), Some(hi)) => Filter::between(kind, &lo, &hi)?,
                    (Some(lo), None) => Filter::exact(kind, &lo)?,
                    (None, None) => Filter::Unknown(kind),
                    _ => anyhow::bail!("Missing lower bound"),
                };
                scan(None, filter)?
            }
            Next {
                filter,
                value,
                high,
            } => {
                let prior = self.snapshot.as_deref().context("Run first")?;
                let kind = prior.kind();
                let filter = match filter.as_str() {
                    "exact" => Filter::exact(kind, &value.context("Missing value")?)?,
                    "between" => Filter::between(
                        kind,
                        &value.context("Missing value")?,
                        &high.context("Missing upper bound")?,
                    )?,
                    "changed" => Filter::Changed,
                    "unchanged" => Filter::Unchanged,
                    "increased" => Filter::Increased,
                    "decreased" => Filter::Decreased,
                    _ => anyhow::bail!("Unknown filter"),
                };
                scan(Some(prior), filter)?
            }
            Query { request, refine } => {
                let before = if refine {
                    Some(self.matches.as_ref().context("Run query first")?)
                } else {
                    None
                };
                let hits = match target()? {
                    Target::Image(m) => m.query(request, before, &progress)?,
                    Target::Linux { session, .. } => session.query(request, before, &progress)?,
                };
                let response = json!({"context":context,"count":hits.rows.len(),"matches":hits.rows.iter().take(256).collect::<Vec<_>>()});
                self.snapshot = None;
                self.matches = Some(hits);
                return Ok(response);
            }
            Modules => {
                let modules = match target()? {
                    Target::Image(m) => m.modules(),
                    Target::Linux { session, .. } => session.modules()?,
                };
                return Ok(json!({"context": context, "modules": modules}));
            }
            Disassemble { address, count } => {
                let count = count.unwrap_or(16);
                let (bitness, instructions) = match target()? {
                    Target::Image(m) => (
                        (m.pointer_width() * 8) as u32,
                        m.disassemble(address, count)?,
                    ),
                    Target::Linux { session, .. } => {
                        session.disassemble_with_bitness(address, count)?
                    }
                };
                return Ok(json!({
                    "context": context,
                    "bitness": bitness,
                    "instructions": instructions,
                }));
            }
            Assemble {
                address,
                instruction,
            } => {
                let bitness = match target()? {
                    Target::Image(m) => (m.pointer_width() * 8) as u32,
                    Target::Linux { session, .. } => (session.pointer_width()? * 8) as u32,
                };
                let bytes = assemble_line(address, &instruction, bitness, &self.symbols)?;
                let hex = bytes
                    .iter()
                    .map(|b| format!("{b:02X}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                return Ok(json!({
                    "context": context,
                    "bytes": bytes,
                    "hex": hex,
                }));
            }
            AutoAssembleCheck {
                script,
                enable,
                allow_code_patch,
            } => {
                let enable = enable.unwrap_or(true);
                let check = match target()? {
                    Target::Image(m) => check_aa_script_image(m, &script, enable, &self.symbols),
                    Target::Linux { session, .. } => {
                        let policy = if allow_code_patch == Some(true) {
                            WritePolicy::CodePatch
                        } else {
                            session.write_policy()
                        };
                        check_aa_script_session(session, &script, enable, policy, &self.symbols)
                    }
                };
                return Ok(json!({
                    "context": context,
                    "ok": check.ok,
                    "error": check.error,
                    "patches": check.patches,
                }));
            }
            AutoAssemble {
                script,
                enable,
                allow_code_patch,
            } => {
                let session = match self.target.as_ref().context("Disconnected")? {
                    Target::Linux { session, .. } => session.clone(),
                    Target::Image(_) => anyhow::bail!("Offline images are read-only"),
                };
                ensure!(session.is_writable(), AccessError::ReadOnly);
                let enable = enable.unwrap_or(true);
                let policy = if allow_code_patch == Some(true) {
                    WritePolicy::CodePatch
                } else {
                    session.write_policy()
                };
                let result =
                    run_aa_script_session(&session, &script, enable, policy, &mut self.symbols)?;
                if let Some(freezer) = &self.freezer {
                    freezer.set_symbols(self.symbols.clone());
                }
                return Ok(json!({
                    "context": context,
                    "patches": result.patches,
                    "registered": result.registered,
                    "unregistered": result.unregistered,
                    "allocations": result.allocations,
                    "deallocated": result.deallocated,
                }));
            }
            Alloc {
                size,
                near,
                allow_code_patch,
            } => {
                let session = match self.target.as_ref().context("Disconnected")? {
                    Target::Linux { session, .. } => session.clone(),
                    Target::Image(_) => {
                        return Err(AccessError::Unsupported(
                            "Remote memory allocation requires a live Linux session".into(),
                        )
                        .into());
                    }
                };
                ensure!(session.is_writable(), AccessError::ReadOnly);
                let policy = if allow_code_patch == Some(true) {
                    WritePolicy::CodePatch
                } else {
                    session.write_policy()
                };
                let address = session.allocate_memory_with_policy(
                    size,
                    near,
                    RemoteProt::ReadWriteExec,
                    policy,
                )?;
                return Ok(json!({
                    "context": context,
                    "address": address,
                    "size": size,
                }));
            }
            Speed {
                speed,
                allow_code_patch,
            } => {
                let session = match self.target.as_ref().context("Disconnected")? {
                    Target::Linux { session, .. } => session.clone(),
                    Target::Image(_) => {
                        return Err(AccessError::Unsupported(
                            "Speedhack requires a live Linux session".into(),
                        )
                        .into());
                    }
                };
                if let Some(speed) = speed {
                    ensure!(session.is_writable(), AccessError::ReadOnly);
                    let policy = if allow_code_patch == Some(true) {
                        WritePolicy::CodePatch
                    } else {
                        session.write_policy()
                    };
                    session.set_speed_with_policy(speed, policy)?;
                }
                return Ok(json!({"context": context, "speed": session.speed()?}));
            }
            Dealloc {
                address,
                size,
                allow_code_patch,
            } => {
                let session = match self.target.as_ref().context("Disconnected")? {
                    Target::Linux { session, .. } => session.clone(),
                    Target::Image(_) => {
                        return Err(AccessError::Unsupported(
                            "Remote memory deallocation requires a live Linux session".into(),
                        )
                        .into());
                    }
                };
                ensure!(session.is_writable(), AccessError::ReadOnly);
                let policy = if allow_code_patch == Some(true) {
                    WritePolicy::CodePatch
                } else {
                    session.write_policy()
                };
                session.free_memory_with_policy(address, size, policy)?;
                return Ok(json!({
                    "context": context,
                    "address": address,
                    "freed": true,
                }));
            }
            WatchStart {
                address,
                kind,
                size,
            } => {
                let session = match self.target.as_ref().context("Disconnected")? {
                    Target::Linux { session, .. } => session.clone(),
                    Target::Image(_) => {
                        return Err(AccessError::Unsupported(
                            "Hardware watchpoints require a live Linux session".into(),
                        )
                        .into());
                    }
                };
                if self.watcher.is_some() || self.insn_watcher.is_some() {
                    return Err(AccessError::Busy(
                        "A hardware watchpoint is already active; stop it first with watch_stop or watch_instruction_stop"
                            .into(),
                    )
                    .into());
                }
                let watch_kind = WatchAccess::parse(&kind)?;
                let watcher = session.watch_access(address, watch_kind, size)?;
                let report = watcher.hits();
                self.watcher = Some(watcher);
                return Ok(serde_json::to_value(report)?);
            }
            WatchHits => {
                let watcher = self
                    .watcher
                    .as_ref()
                    .context("No active hardware watchpoint")?;
                return Ok(serde_json::to_value(watcher.hits())?);
            }
            WatchStop => {
                let mut watcher = self
                    .watcher
                    .take()
                    .context("No active hardware watchpoint")?;
                let stop_res = watcher.stop();
                let report = watcher.hits();
                stop_res?;
                return Ok(serde_json::to_value(report)?);
            }
            WatchInstructionStart { address } => {
                let session = match self.target.as_ref().context("Disconnected")? {
                    Target::Linux { session, .. } => session.clone(),
                    Target::Image(_) => {
                        return Err(AccessError::Unsupported(
                            "Hardware watchpoints require a live Linux session".into(),
                        )
                        .into());
                    }
                };
                if self.watcher.is_some() || self.insn_watcher.is_some() {
                    return Err(AccessError::Busy(
                        "A hardware watchpoint is already active; stop it first with watch_stop or watch_instruction_stop"
                            .into(),
                    )
                    .into());
                }
                let watcher = session.watch_instruction_addresses(address)?;
                let report = watcher.hits();
                self.insn_watcher = Some(watcher);
                return Ok(serde_json::to_value(report)?);
            }
            WatchInstructionHits => {
                let watcher = self
                    .insn_watcher
                    .as_ref()
                    .context("No active instruction address watchpoint")?;
                return Ok(serde_json::to_value(watcher.hits())?);
            }
            WatchInstructionStop => {
                let mut watcher = self
                    .insn_watcher
                    .take()
                    .context("No active instruction address watchpoint")?;
                let stop_res = watcher.stop();
                let report = watcher.hits();
                stop_res?;
                return Ok(serde_json::to_value(report)?);
            }
            InjectionTemplate {
                address,
                kind,
                symbol,
                alloc_size,
            } => {
                let mut opts = InjectionTemplateOptions::default();
                if let Some(k) = kind {
                    opts.kind = InjectionKind::parse(&k)?;
                }
                if let Some(sym) = symbol {
                    opts.symbol = sym;
                }
                if let Some(sz) = alloc_size {
                    opts.alloc_size = sz;
                }
                let tpl = match target()? {
                    Target::Linux { session, .. } => {
                        generate_injection_template_session(session, address, &opts)?
                    }
                    Target::Image(img) => generate_injection_template_image(img, address, &opts)?,
                };
                return Ok(serde_json::to_value(tpl)?);
            }
            CommonalityScan {
                group1,
                group2,
                source,
                start_offset,
                size,
                follow_pointers,
                sub_size,
                include_disjoint,
                max_results,
            } => {
                let session = match self.target.as_ref().context("Disconnected")? {
                    Target::Linux { session, .. } => session.clone(),
                    Target::Image(_) => {
                        return Err(AccessError::Unsupported(
                            "Commonality scan requires a live Linux session".into(),
                        )
                        .into());
                    }
                };
                let mut opts = CommonalityOptions::default();
                if let Some(v) = start_offset {
                    opts.start_offset = v;
                }
                if let Some(v) = size {
                    opts.size = v;
                }
                if let Some(v) = follow_pointers {
                    opts.follow_pointers = v;
                }
                if let Some(v) = sub_size {
                    opts.sub_size = v;
                }
                if let Some(v) = include_disjoint {
                    opts.include_disjoint = v;
                }
                if let Some(v) = max_results {
                    opts.max_results = v;
                }
                let report = session.scan_commonalities(
                    source.as_deref().unwrap_or("Base"),
                    &group1,
                    &group2,
                    opts,
                )?;
                return Ok(serde_json::to_value(report)?);
            }
            AobModule {
                module,
                pattern,
                protection,
            } => {
                let protection = protection.as_deref().unwrap_or("");
                let hits = match target()? {
                    Target::Image(m) => {
                        m.aob_scan_module(&module, &pattern, protection, &progress)?
                    }
                    Target::Linux { session, .. } => {
                        session.aob_scan_module(&module, &pattern, protection, &progress)?
                    }
                };
                let response = json!({"context":context,"count":hits.rows.len(),"matches":hits.rows.iter().take(256).collect::<Vec<_>>()});
                self.snapshot = None;
                self.matches = Some(hits);
                return Ok(response);
            }
            PointerScan {
                target: at,
                max_depth,
                max_offset,
                static_only,
                max_results,
                max_edges,
                max_visits,
                unaligned,
            } => {
                let defaults = PointerScanOptions::default();
                let options = PointerScanOptions {
                    max_depth: max_depth.unwrap_or(defaults.max_depth),
                    max_offset: max_offset.unwrap_or(defaults.max_offset),
                    static_only: static_only.unwrap_or(defaults.static_only),
                    max_results: max_results.unwrap_or(defaults.max_results),
                    max_edges: max_edges.unwrap_or(defaults.max_edges),
                    max_visits: max_visits.unwrap_or(defaults.max_visits),
                    unaligned: unaligned.unwrap_or(defaults.unaligned),
                    ..defaults
                };
                let result = match target()? {
                    Target::Image(m) => m.scan_pointers(at, &options, &progress)?,
                    Target::Linux { session, .. } => {
                        session.scan_pointers(at, &options, &progress)?
                    }
                };
                let rows: Vec<_> = result
                    .paths
                    .iter()
                    .take(256)
                    .map(pointer_path_json)
                    .collect();
                let response = json!({
                    "context": context,
                    "target": result.target,
                    "width": result.width,
                    "edges_indexed": result.edges_indexed,
                    "truncated_edges": result.truncated_edges,
                    "truncated_results": result.truncated_results,
                    "truncated_search": result.truncated_search,
                    "count": result.paths.len(),
                    "paths": rows,
                });
                self.pointers = Some(result);
                return Ok(response);
            }
            PointerRescan { target: at } => {
                let previous = self
                    .pointers
                    .as_mut()
                    .filter(|p| !p.paths.is_empty())
                    .context("No pointer scan results")?;
                let survived = match target()? {
                    Target::Image(m) => m.rescan_pointers(&previous.paths, at, &progress)?,
                    Target::Linux { session, .. } => {
                        session.rescan_pointers(&previous.paths, at, &progress)?
                    }
                };
                let rows: Vec<_> = survived.iter().take(256).map(pointer_path_json).collect();
                let response = json!({
                    "context": context,
                    "target": at,
                    "truncated_edges": previous.truncated_edges,
                    "truncated_results": previous.truncated_results,
                    "truncated_search": previous.truncated_search,
                    "count": survived.len(),
                    "paths": rows,
                });
                previous.paths = survived;
                previous.target = at;
                return Ok(response);
            }
            PointerAdd {
                index,
                name,
                kind,
                bytes,
            } => {
                if let Target::Linux { session, .. } = target()? {
                    session.process().check()?;
                }
                let path = self
                    .pointers
                    .as_ref()
                    .and_then(|p| p.paths.get(index))
                    .context("Unknown pointer index")?;
                let bytes = bytes.unwrap_or_else(|| if kind.text() { 32 } else { kind.width() });
                let record = path.to_record(name, kind, bytes);
                let entry = self
                    .table
                    .get_or_insert_with(Table::empty)
                    .append(vec![record])?;
                return Ok(json!({"entry": entry}));
            }
            Add { row, name } => {
                if let Target::Linux { session, .. } = target()? {
                    session.process().check()?;
                }
                let hit = self
                    .snapshot
                    .as_ref()
                    .context("Run first")?
                    .record(row, name)
                    .context("Unknown row")?;
                let entry = self
                    .table
                    .get_or_insert_with(Table::empty)
                    .append(vec![hit])?;
                return Ok(json!({"entry":entry}));
            }
            Watch { entry } => {
                let plan = document()?.watch(entry)?;
                let reading = match target()? {
                    Target::Image(m) => m.observe(&[&plan], &self.symbols),
                    Target::Linux { session, .. } => session.observe(&[&plan], &self.symbols)?,
                }
                .remove(0)?;
                return Ok(json!({
                    "context": context,
                    "address": reading.location,
                    "value": reading.value,
                    "editable": reading.editable,
                }));
            }
            Write {
                address,
                kind,
                value,
                hex,
                entry,
            } => {
                let Target::Linux { session, .. } = target()? else {
                    anyhow::bail!("Offline images are read-only")
                };
                ensure!(session.is_writable(), AccessError::ReadOnly);
                let (written_at, written) = match (address, kind, value, hex, entry) {
                    (Some(at), Some(kind), Some(value), None, None) => {
                        (at, session.write_value(at, kind, &value)?)
                    }
                    (Some(at), None, None, Some(hex), None) => {
                        let bytes = parse_hex_bytes(&hex)?;
                        session.write_bytes(at, &bytes)?;
                        (at, bytes)
                    }
                    (None, None, Some(value), None, Some(entry)) => {
                        let plan = document()?.watch(entry)?;
                        session.write_watch(&plan, &self.symbols, &value)?
                    }
                    _ => anyhow::bail!(
                        "Supply address with kind and value, address with hex, or entry with value"
                    ),
                };
                return Ok(json!({
                    "context": context,
                    "address": written_at,
                    "bytes": written.len(),
                }));
            }
            Freeze { entry, value } => {
                let Target::Linux { session, .. } = target()? else {
                    anyhow::bail!("Offline images are read-only")
                };
                ensure!(session.is_writable(), AccessError::ReadOnly);
                let plan = document()?.watch(entry)?;
                let session = session.clone();
                if self
                    .freezer
                    .as_ref()
                    .is_some_and(|f| f.status().fatal.is_some())
                    && let Some(old) = self.freezer.take()
                {
                    old.stop();
                }
                let freezer = match &self.freezer {
                    Some(f) => f,
                    None => {
                        let f = Freezer::new(session, Freezer::DEFAULT_INTERVAL)?;
                        f.set_symbols(self.symbols.clone());
                        self.freezer.insert(f)
                    }
                };
                freezer.set(entry, plan, value.clone())?;
                return Ok(json!({
                    "entry": entry,
                    "frozen": freezer.len(),
                    "value": value,
                }));
            }
            Unfreeze { entry } => {
                let frozen = if let Some(freezer) = &self.freezer {
                    match entry {
                        Some(id) => {
                            freezer.remove(id);
                        }
                        None => freezer.clear(),
                    }
                    freezer.len()
                } else {
                    0
                };
                return Ok(json!({"frozen": frozen}));
            }
            RunLua {
                record,
                allow_records,
                advance_ms,
            } => {
                let timeout = Some(lua_timeout()?);
                let doc = document()?;
                let id = record
                    .as_deref()
                    .map(str::parse::<cheat_star::lua::RecordSelector>)
                    .transpose()?;
                let allowed: Vec<cheat_star::lua::RecordSelector> = allow_records
                    .iter()
                    .map(|s| s.parse())
                    .collect::<Result<_, _>>()?;
                let run = match target()? {
                    Target::Linux { session, .. } => {
                        doc.run_lua_selected(cheat_star::lua::Session {
                            id,
                            live: Some(session.as_ref()),
                            allowed: &allowed,
                            advance_ms: advance_ms.unwrap_or(0),
                            extended_stdlib: true,
                            timeout,
                            ..Default::default()
                        })?
                    }
                    Target::Image(image) => doc.run_lua_selected(cheat_star::lua::Session {
                        id,
                        image: Some(image),
                        allowed: &allowed,
                        advance_ms: advance_ms.unwrap_or(0),
                        timeout,
                        ..Default::default()
                    })?,
                };
                if !run.symbols.is_empty() {
                    self.symbols
                        .extend(run.symbols.iter().map(|(k, &v)| (k.clone(), v)));
                    if let Some(freezer) = &self.freezer {
                        freezer.set_symbols(self.symbols.clone());
                    }
                }
                return Ok(serde_json::to_value(&run)?);
            }
            Save { path } => {
                self.table = Some(document()?.save_copy(&path)?);
                return Ok(json!({"saved":true}));
            }
            Disconnect => {
                self.reset(None)?;
                self.pointers = None;
                return Ok(json!({"context":"disconnected"}));
            }
            Quit => {
                self.reset(None)?;
                self.pointers = None;
                return Ok(json!({"quit":true}));
            }
        };
        let rows: Vec<_> = snapshot
            .hits()
            .iter()
            .take(256)
            .enumerate()
            .map(|(i, h)| {
                let (previous, value) = snapshot.display(i);
                json!({"address":h.address,"previous":previous,"value":value})
            })
            .collect();
        let answer = json!({"context":context,"count":snapshot.count(),"rows":rows,"lost":snapshot.lost,"skipped":snapshot.skipped_bytes});
        self.matches = None;
        self.snapshot = Some(Arc::new(snapshot));
        Ok(answer)
    }
}

pub fn session(start: Start) -> Result<()> {
    let (allow_write, target) = match start {
        Start::Image(path) => (false, Target::Image(MemoryImage::open(&path)?)),
        Start::Pid { pid, allow_write } => {
            let mode = if allow_write {
                AccessMode::ReadWrite
            } else {
                AccessMode::ReadOnly
            };
            (
                allow_write,
                Target::Linux {
                    session: Arc::new(Process::by_pid(pid)?.attach_mode(mode)?),
                    launched: None,
                },
            )
        }
        Start::Launch {
            program,
            args,
            allow_write,
        } => {
            let mode = if allow_write {
                AccessMode::ReadWrite
            } else {
                AccessMode::ReadOnly
            };
            let launched = Launched::command(&program, &args)?;
            let session = Arc::new(launched.attach_mode(mode)?);
            (
                allow_write,
                Target::Linux {
                    session,
                    launched: Some(OwnedChild::Launched(launched)),
                },
            )
        }
    };
    let mut state = State {
        allow_write,
        policy: WritePolicy::default(),
        target: Some(target),
        freezer: None,
        watcher: None,
        insn_watcher: None,
        table: None,
        snapshot: None,
        matches: None,
        pointers: None,
        symbols: BTreeMap::new(),
    };
    let mut input = io::stdin().lock();
    let mut out = io::stdout().lock();
    loop {
        let mut line = vec![];
        if input.by_ref().take(65537).read_until(b'\n', &mut line)? == 0 {
            break;
        }
        ensure!(line.len() <= 65536, "Command exceeds 64 KiB");
        let cmd = serde_json::from_slice::<Command>(&line);
        let done = matches!(cmd, Ok(Command::Quit));
        let result = cmd.map_err(anyhow::Error::from).and_then(|c| state.run(c));
        let reply = result.unwrap_or_else(|e| {
            let code = e
                .downcast_ref::<AccessError>()
                .or_else(|| e.chain().find_map(|c| c.downcast_ref::<AccessError>()))
                .map(AccessError::code)
                .unwrap_or("request");
            state.drop_closed_target();
            json!({"error":format!("{e:#}"),"code":code})
        });
        writeln!(out, "{reply}")?;
        out.flush()?;
        if done {
            break;
        }
    }
    state.reset(None)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failing_state(message: &'static str) -> (State, Launched) {
        let child = Launched::command("cat", &[]).unwrap();
        let session = Arc::new(child.attach().unwrap());
        let mut state = State {
            allow_write: false,
            policy: WritePolicy::default(),
            target: Some(Target::Linux {
                session,
                launched: Some(OwnedChild::FailStop(message)),
            }),
            freezer: None,
            watcher: None,
            insn_watcher: None,
            table: None,
            snapshot: None,
            matches: None,
            pointers: None,
            symbols: BTreeMap::new(),
        };
        state
            .run(Command::First {
                kind: Kind::I32,
                value: None,
                high: None,
            })
            .unwrap();
        assert!(state.snapshot.is_some());
        (state, child)
    }

    #[test]
    fn disconnect_quit_and_connect_propagate_child_stop_errors_while_drop_ignores_them() {
        let (mut state, mut child) = failing_state("stop failed on disconnect");
        let pid = child.pid();
        let before_count = state.snapshot.as_ref().unwrap().count();
        let err = state.run(Command::Disconnect).unwrap_err();
        assert!(format!("{err:#}").contains("stop failed on disconnect"));
        assert!(matches!(
            &state.target,
            Some(Target::Linux { session, launched: Some(_) }) if session.process().pid == pid
        ));
        assert_eq!(
            state.snapshot.as_deref().map(Snapshot::count),
            Some(before_count)
        );
        let status = state.run(Command::Status).unwrap();
        assert_eq!(status["context"], "linux");
        assert_eq!(status["pid"], pid);
        assert_eq!(status["snapshot"], true);
        drop(state);
        child.stop().unwrap();

        let (mut state, mut child) = failing_state("stop failed on quit");
        let pid = child.pid();
        let before_count = state.snapshot.as_ref().unwrap().count();
        let err = state.run(Command::Quit).unwrap_err();
        assert!(format!("{err:#}").contains("stop failed on quit"));
        assert!(matches!(
            &state.target,
            Some(Target::Linux { session, launched: Some(_) }) if session.process().pid == pid
        ));
        assert_eq!(
            state.snapshot.as_deref().map(Snapshot::count),
            Some(before_count)
        );
        drop(state);
        child.stop().unwrap();

        let (mut state, mut child) = failing_state("stop failed on connect");
        let pid = child.pid();
        let before_count = state.snapshot.as_ref().unwrap().count();
        let err = state
            .run(Command::Connect {
                pid: None,
                image: Some(PathBuf::from("tests/fixtures/bytes.json")),
            })
            .unwrap_err();
        assert!(format!("{err:#}").contains("stop failed on connect"));
        assert!(matches!(
            &state.target,
            Some(Target::Linux { session, launched: Some(_) }) if session.process().pid == pid
        ));
        assert_eq!(
            state.snapshot.as_deref().map(Snapshot::count),
            Some(before_count)
        );
        let status = state.run(Command::Status).unwrap();
        assert_eq!(status["context"], "linux");
        assert_eq!(status["pid"], pid);
        assert_eq!(status["snapshot"], true);
        drop(state);
        child.stop().unwrap();

        let (state, mut child) = failing_state("stop failed on drop");
        drop(state);
        child.stop().unwrap();
    }
}
