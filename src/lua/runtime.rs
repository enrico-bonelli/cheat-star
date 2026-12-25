use super::{Block, Phase, Script, compile, vm};
use crate::compat::{AaPatch, AaResult};
use crate::{
    Table,
    compat::identifier,
    record::{self, Packed, StringOptions},
    scan::{DisplayMode, Kind, MemoryImage, Offline, OfflineTarget, Progress},
};
use anyhow::Result;
use mlua::{Error, HookTriggers, Lua, VmState};
use serde::Serialize;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    time::{Duration, Instant},
};

mod backend;
mod bindings;
mod capability;
mod encoding;
use backend::Backend;
pub use capability::Capability;

mod clock;
mod custom_aa;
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
use crate::scan::offline::Budget;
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
    pub live: Option<&'a crate::scan::Session>,
    pub allowed: &'a [T],
    pub hotkeys: &'a [T],
    pub advance_ms: u32,
    pub simulate: bool,
    pub extended_stdlib: bool,
    pub responses: Option<&'a Responses>,
    pub timeout: Option<Duration>,
    /// Optional single-phase override (`Some(true)` = `[ENABLE]` only,
    /// `Some(false)` = `[DISABLE]` only). `None` runs the default full cycle.
    pub phase: Option<bool>,
    /// Optional `WritePolicy` override for live sessions (still requires `ReadWrite`).
    pub write_policy: Option<crate::scan::WritePolicy>,
    /// Optional initial symbol bindings carried across interactive script toggles.
    pub symbols: Option<&'a BTreeMap<String, u64>>,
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

mod environment;
use environment::{environment, read_layout, records};

// Inspect the same adapter as the runner, with no records or user code.
// Sentinel functions describe the selected capabilities and are never called.
pub(super) fn globals(mode: super::Availability) -> mlua::Result<Vec<(String, bool)>> {
    use super::Availability::*;
    let lua = vm()?;
    let host = lua.create_table()?;
    let stub = lua.create_function(|_, ()| Ok(()))?;
    host.set("unregister", stub.clone())?;
    host.set("load", stub.clone())?;
    host.set("parseCustomTypeAA", stub.clone())?;
    host.set("utf8ToUtf16", stub.clone())?;
    host.set("utf16ToUtf8", stub.clone())?;
    host.set("processList", stub.clone())?;
    host.set("processIdByName", stub.clone())?;
    host.set("openProcess", stub.clone())?;
    match mode {
        Offline => {}
        LocalData => {
            host.set("localBytes", stub.clone())?;
            host.set("localState", stub)?;
        }
        Memory | Simulation => {
            host.set("width", 8)?;
            host.set("value", stub.clone())?;
            host.set("aobModule", stub.clone())?;
            host.set("aobUnique", stub.clone())?;
            host.set("aobModuleUnique", stub.clone())?;
            host.set("previousOpcode", stub.clone())?;
            host.set("debugSetBreakpoint", stub.clone())?;
            host.set("debugGetBreakpointList", stub.clone())?;
            host.set("debugRemoveBreakpoint", stub.clone())?;
            host.set("debugGetBreakpointHits", stub.clone())?;
            if mode == Simulation {
                host.set("simulation", true)?;
                host.set("patch", stub.clone())?;
                host.set("writeRecord", stub.clone())?;
                host.set("allocateMemory", stub.clone())?;
                host.set("deAlloc", stub.clone())?;
                host.set("patchCode", stub.clone())?;
                host.set("compareExchangeInteger", stub.clone())?;
                host.set("fullAccess", stub.clone())?;
                host.set("pause", stub.clone())?;
                host.set("unpause", stub)?;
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

#[derive(Clone)]
enum Fatal {
    InstructionLimit,
    WallTime,
    PartialWrite {
        address: u64,
        written: usize,
        total: usize,
        detail: String,
    },
}

impl Fatal {
    fn to_lua_error(&self) -> Error {
        match self {
            Self::InstructionLimit => Error::runtime("Lua instruction or time limit exceeded"),
            Self::WallTime => Error::runtime("Lua wall time limit exceeded"),
            Self::PartialWrite { detail, .. } => Error::runtime(detail.clone()),
        }
    }

    fn into_anyhow(self) -> anyhow::Error {
        match self {
            Self::InstructionLimit => anyhow::anyhow!("Lua instruction or time limit exceeded"),
            Self::WallTime => anyhow::anyhow!("Lua wall time limit exceeded"),
            Self::PartialWrite {
                address,
                written,
                total,
                detail,
            } => anyhow::anyhow!("{detail}").context(crate::scan::AccessError::PartialWrite {
                address,
                written,
                total,
            }),
        }
    }
}

fn check_fatal(fatal: &RefCell<Option<Fatal>>, progress: &Progress) -> mlua::Result<()> {
    if let Some(f) = fatal.borrow().as_ref() {
        return Err(f.to_lua_error());
    }
    if progress.cancelled() {
        let f = Fatal::WallTime;
        let err = f.to_lua_error();
        *fatal.borrow_mut() = Some(f);
        return Err(err);
    }
    Ok(())
}

struct LuaAaBackend<'a, 'b> {
    lua: &'a Lua,
    env: mlua::Table,
    memory: &'a Backend<'b>,
    offline: &'a RefCell<Offline>,
    names: &'a RefCell<lookup::Names>,
    writes: &'a Cell<WriteReport>,
    fatal: &'a RefCell<Option<Fatal>>,
    progress: &'a Progress,
    writable: bool,
    simulate: bool,
    syntaxcheck: bool,
    owners: &'a RefCell<BTreeMap<String, mlua::Table>>,
    disable_info: Option<mlua::Table>,
    locals: BTreeMap<String, u64>,
    allocs: BTreeMap<String, (u64, usize)>,
    prepared: Option<PreparedSymbols>,
}

struct PreparedSymbols {
    remove: std::collections::BTreeSet<String>,
    info: mlua::Table,
}

impl LuaAaBackend<'_, '_> {
    fn load_locals(info: Option<&mlua::Table>) -> mlua::Result<BTreeMap<String, u64>> {
        let mut locals = BTreeMap::new();
        if let Some(info) = info
            && let Some(symbols) = info.raw_get::<Option<mlua::Table>>("symbols")?
        {
            for pair in symbols.pairs::<String, u64>() {
                let (name, value) = pair?;
                if !identifier(&name) || locals.len() >= 8192 {
                    return Err(Error::runtime("Invalid disableInfo symbols"));
                }
                locals.insert(name.to_ascii_lowercase(), value);
            }
        }
        Ok(locals)
    }

    fn load_allocs(info: Option<&mlua::Table>) -> mlua::Result<BTreeMap<String, (u64, usize)>> {
        let mut allocs = BTreeMap::new();
        if let Some(info) = info
            && let Some(tbl) = info.raw_get::<Option<mlua::Table>>("allocs")?
        {
            for pair in tbl.pairs::<String, mlua::Table>() {
                let (name, entry) = pair?;
                if !identifier(&name) || allocs.len() >= 1024 {
                    return Err(Error::runtime("Invalid disableInfo allocs"));
                }
                let address: u64 = entry.raw_get("address")?;
                let size: usize = entry.raw_get("size")?;
                allocs.insert(name.to_ascii_lowercase(), (address, size));
            }
        }
        Ok(allocs)
    }

    fn publish(&mut self, result: AaResult) -> mlua::Table {
        // All fallible validation and Lua table construction precedes the writes.
        let PreparedSymbols { remove, info } = self.prepared.take().expect("preflighted AA batch");
        let mut state = self.offline.borrow_mut();
        let mut names = self.names.borrow_mut();
        let mut owners = self.owners.borrow_mut();
        for key in remove {
            state.exports.remove(&key);
            owners.remove(&key);
            if state.symbols.remove(&key).is_some() {
                names.register(&key, None);
            }
        }
        for (key, addr) in result.registered {
            state.symbols.insert(key.clone(), addr);
            owners.insert(key.clone(), info.clone());
            names.register(&key, Some(result.spellings[&key].clone()));
        }
        info
    }
}

impl crate::compat::AaBackend for LuaAaBackend<'_, '_> {
    fn bitness(&self) -> Result<u32> {
        Ok((self.memory.width()? * 8) as u32)
    }

    fn check_progress(&self) -> Result<()> {
        if let Some(f) = self.fatal.borrow().as_ref() {
            return Err(f.clone().into_anyhow());
        }
        self.progress.check()
    }

    fn module_base(&self, name: &str) -> Result<u64> {
        self.memory.module_base(name)
    }

    fn aob_scan(&mut self, module: Option<&str>, pattern: &str) -> Result<u64> {
        self.memory.aob_scan_unique_in(module, pattern)
    }

    fn read_bytes(&self, address: u64, len: usize) -> Result<Vec<u8>> {
        self.memory.read_bytes_required(address, len)
    }

    fn read_available(&self, address: u64, limit: usize) -> Result<Vec<u8>> {
        self.check_progress()?;
        if let Backend::Live { session, .. } = self.memory {
            return session.instruction_bytes(address, limit);
        }
        self.memory
            .read_available(address, limit)?
            .ok_or_else(|| crate::scan::AccessError::Missing(address).into())
    }

    fn is_writable(&self) -> bool {
        self.writable
    }

    fn can_write(&self, address: u64, len: usize) -> Result<bool> {
        self.memory.can_write_span(address, len)
    }

    fn validate_plan(&mut self, plan: &AaResult) -> Result<()> {
        self.check_progress()?;
        if !self.memory.is_live() {
            crate::compat::engine::validate_image_sizes(plan)?;
        }
        let count = self.writes.get();
        let bytes: usize = plan.patches.iter().map(|p| p.bytes.len()).sum();
        anyhow::ensure!(
            count.operations + plan.patches.len() <= 4096 && count.bytes + bytes <= 1024 * 1024,
            if self.simulate {
                "Simulated write limit exceeded"
            } else {
                "Live write limit exceeded"
            }
        );
        let owners = self.owners.borrow();
        let state = self.offline.borrow();
        let mut remove = std::collections::BTreeSet::new();
        for key in &plan.unregistered {
            if key == "*" {
                if let Some(info) = &self.disable_info {
                    remove.extend(
                        owners
                            .iter()
                            .filter(|(_, owner)| *owner == info)
                            .map(|(key, _)| key.clone()),
                    );
                }
            } else if self
                .disable_info
                .as_ref()
                .is_none_or(|info| owners.get(key) == Some(info))
            {
                remove.insert(key.clone());
            }
        }
        let kept = state
            .symbols
            .keys()
            .filter(|key| !remove.contains(*key) && !plan.registered.contains_key(*key))
            .count();
        anyhow::ensure!(
            kept + plan.registered.len() <= MAX_SYMBOLS,
            "Lua symbol limit exceeded"
        );
        anyhow::ensure!(
            plan.registered
                .keys()
                .all(|key| !state.exports.contains_key(key)),
            "AA symbol already owned by a record"
        );
        if !self.syntaxcheck {
            let info = self.lua.create_table()?;
            let symbols = self.lua.create_table()?;
            for (name, value) in &plan.symbols {
                symbols.raw_set(plan.spellings.get(name).unwrap_or(name).as_str(), *value)?;
            }
            let registered = self.lua.create_sequence_from(
                plan.registered
                    .keys()
                    .map(|key| plan.spellings[key].as_str()),
            )?;
            let allocs_tbl = self.lua.create_table()?;
            for (name, &(addr, size)) in &plan.allocations {
                let entry = self.lua.create_table()?;
                entry.raw_set("address", addr)?;
                entry.raw_set("size", size)?;
                allocs_tbl.raw_set(plan.spellings.get(name).unwrap_or(name).as_str(), entry)?;
            }
            info.raw_set("symbols", symbols)?;
            info.raw_set("allocs", allocs_tbl)?;
            info.raw_set("exceptionlist", self.lua.create_table()?)?;
            info.raw_set("registeredsymbols", registered)?;
            self.prepared = Some(PreparedSymbols { remove, info });
        }
        Ok(())
    }

    fn check_remote_alloc(&self) -> Result<()> {
        self.memory.check_remote_alloc()
    }

    fn allocate(&mut self, size: usize, near: Option<u64>) -> Result<u64> {
        if !self.writable {
            return Err(crate::scan::AccessError::ReadOnly.into());
        }
        self.check_progress()?;
        let mut report = self.writes.get();
        anyhow::ensure!(
            report.operations < 4096,
            if self.simulate {
                "Simulated write limit exceeded"
            } else {
                "Live write limit exceeded"
            }
        );
        let addr = self.memory.allocate_memory(size, near)?;
        report.operations += 1;
        self.names.borrow_mut().invalidate();
        self.writes.set(report);
        Ok(addr)
    }

    fn deallocate(&mut self, address: u64, size: usize) -> Result<()> {
        if !self.writable {
            return Err(crate::scan::AccessError::ReadOnly.into());
        }
        self.check_progress()?;
        self.memory.free_memory(address, Some(size))?;
        self.names.borrow_mut().invalidate();
        Ok(())
    }

    fn named_allocation(&self, name: &str) -> Option<(u64, usize)> {
        let key = name.to_ascii_lowercase();
        if let Some(&(addr, size)) = self.allocs.get(&key) {
            if self.memory.has_remote_allocation(addr) {
                return Some((addr, size));
            }
            return None;
        }
        self.memory.named_allocation(&key)
    }

    fn all_named_allocations(&self) -> Vec<(String, u64, usize)> {
        if self.disable_info.is_some() {
            return self
                .allocs
                .iter()
                .filter(|&(_, &(addr, _))| self.memory.has_remote_allocation(addr))
                .map(|(k, &(a, s))| (k.clone(), a, s))
                .collect();
        }
        self.memory.all_named_allocations()
    }

    fn record_named_allocation(&mut self, name: &str, address: u64, size: usize) {
        self.memory.record_named_allocation(name, address, size);
    }

    fn remove_named_allocation(&mut self, name: &str) -> Option<(u64, usize)> {
        let key = name.to_ascii_lowercase();
        let removed_local = self.allocs.remove(&key);
        if let Some(info) = &self.disable_info
            && let Ok(Some(tbl)) = info.raw_get::<Option<mlua::Table>>("allocs")
        {
            let matching_keys: Vec<String> = tbl
                .pairs::<String, mlua::Value>()
                .filter_map(std::result::Result::ok)
                .map(|(k, _)| k)
                .filter(|k| k.eq_ignore_ascii_case(&key))
                .collect();
            for orig_key in matching_keys {
                let _ = tbl.raw_set(orig_key, mlua::Value::Nil);
            }
        }
        self.memory.remove_named_allocation(&key).or(removed_local)
    }

    fn was_named_allocation_freed(&self, name: &str) -> bool {
        let key = name.to_ascii_lowercase();
        if let Some(&(addr, _)) = self.allocs.get(&key)
            && !self.memory.has_remote_allocation(addr)
        {
            return true;
        }
        self.memory.was_named_allocation_freed(&key)
    }

    fn apply_code_patches(
        &mut self,
        patches: &[AaPatch],
        guarded_ranges: &[(u64, u64)],
    ) -> Result<()> {
        if patches.is_empty() {
            return Ok(());
        }
        if !self.memory.has_code_patch_policy() {
            for (applied, p) in patches.iter().enumerate() {
                if let Err(err) = self.write_bytes(p.address, &p.bytes) {
                    let is_partial = matches!(
                        err.downcast_ref::<crate::scan::AccessError>(),
                        Some(crate::scan::AccessError::PartialWrite { .. })
                    );
                    if !is_partial {
                        for prev in patches[..applied].iter().rev() {
                            let _ = self.restore(prev);
                        }
                    }
                    return Err(err);
                }
            }
            return Ok(());
        }
        if !self.writable {
            return Err(crate::scan::AccessError::ReadOnly.into());
        }
        self.check_progress()?;
        let total_bytes: usize = patches.iter().map(|p| p.bytes.len()).sum();
        let mut report = self.writes.get();
        anyhow::ensure!(
            report.operations + patches.len() <= 4096 && report.bytes + total_bytes <= 1024 * 1024,
            "Live write limit exceeded"
        );
        let guarded: Vec<crate::scan::GuardedPatch> = patches
            .iter()
            .map(|p| crate::scan::GuardedPatch {
                address: p.address,
                expected: Some(p.original.clone()),
                bytes: p.bytes.clone(),
            })
            .collect();
        match self.memory.guarded_code_patch(&guarded, guarded_ranges) {
            Ok(()) => {
                report.operations += patches.len();
                report.bytes += total_bytes;
                self.names.borrow_mut().invalidate();
                self.writes.set(report);
                Ok(())
            }
            Err(err) => {
                if let Some(&crate::scan::AccessError::PartialWrite {
                    address,
                    written,
                    total,
                }) = err.downcast_ref::<crate::scan::AccessError>()
                {
                    report.operations += 1;
                    report.bytes += written;
                    self.names.borrow_mut().invalidate();
                    self.writes.set(report);
                    let detail = format!(
                        "{err:#} (total writes recorded: {} ops, {} bytes)",
                        report.operations, report.bytes
                    );
                    *self.fatal.borrow_mut() = Some(Fatal::PartialWrite {
                        address,
                        written,
                        total,
                        detail,
                    });
                }
                Err(err)
            }
        }
    }

    fn restore(&mut self, patch: &AaPatch) -> Result<()> {
        self.memory.restore(patch)?;
        self.names.borrow_mut().invalidate();
        Ok(())
    }

    fn write_bytes(&mut self, address: u64, data: &[u8]) -> Result<()> {
        if !self.writable {
            return Err(crate::scan::AccessError::ReadOnly.into());
        }
        self.check_progress()?;
        let mut report = self.writes.get();
        anyhow::ensure!(
            report.operations < 4096 && report.bytes + data.len() <= 1024 * 1024,
            if self.simulate {
                "Simulated write limit exceeded"
            } else {
                "Live write limit exceeded"
            }
        );
        match self.memory.write_bytes(address, data) {
            Ok(()) => {
                report.operations += 1;
                report.bytes += data.len();
                self.names.borrow_mut().invalidate();
                self.writes.set(report);
                Ok(())
            }
            Err(err) => {
                if let Some(&crate::scan::AccessError::PartialWrite {
                    address,
                    written,
                    total,
                }) = err.downcast_ref::<crate::scan::AccessError>()
                {
                    report.operations += 1;
                    report.bytes += written;
                    self.names.borrow_mut().invalidate();
                    self.writes.set(report);
                    let detail = format!(
                        "{err:#} (total writes recorded: {} ops, {} bytes)",
                        report.operations, report.bytes
                    );
                    *self.fatal.borrow_mut() = Some(Fatal::PartialWrite {
                        address,
                        written,
                        total,
                        detail,
                    });
                }
                Err(err)
            }
        }
    }

    fn resolve_symbol(&self, name: &str) -> Option<u64> {
        let key = name.to_ascii_lowercase();
        self.locals
            .get(&key)
            .copied()
            .or_else(|| self.offline.borrow().symbols.get(&key).copied())
    }

    fn eval_lua(
        &mut self,
        source: &str,
        phase: Phase,
        first_line: usize,
    ) -> Result<Option<String>> {
        self.check_progress()?;
        let block = Block {
            phase,
            first_line,
            source,
        };
        let func = compile(self.lua, block)
            .map_err(|e| anyhow::anyhow!("Embedded Lua line {first_line}: {e}"))?;
        anyhow::ensure!(
            func.set_environment(self.env.clone())
                .map_err(|e| anyhow::anyhow!("{e}"))?,
            "Missing Lua environment"
        );
        let prev_syntax: mlua::Value = self
            .env
            .raw_get("syntaxcheck")
            .unwrap_or(mlua::Value::Boolean(false));
        self.env.raw_set("syntaxcheck", self.syntaxcheck)?;
        let call_res = func.call::<mlua::Value>(());
        self.env.raw_set("syntaxcheck", prev_syntax)?;
        self.check_progress()?;
        match call_res.map_err(|e| anyhow::anyhow!("{e}"))? {
            mlua::Value::Nil => Ok(None),
            mlua::Value::String(s) => Ok(Some(
                s.to_str().map_err(|e| anyhow::anyhow!("{e}"))?.to_owned(),
            )),
            _ => anyhow::bail!("Embedded {{$lua}} block must return a string or nil"),
        }
    }
}

struct DepthGuard<'a>(&'a Cell<usize>);
impl Drop for DepthGuard<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get().saturating_sub(1));
    }
}

struct EnvGuard<'a> {
    slot: &'a RefCell<Option<mlua::Table>>,
    previous: Option<mlua::Table>,
}

impl<'a> EnvGuard<'a> {
    fn push(slot: &'a RefCell<Option<mlua::Table>>, next: mlua::Table) -> Self {
        let previous = slot.borrow_mut().replace(next);
        Self { slot, previous }
    }
}

impl Drop for EnvGuard<'_> {
    fn drop(&mut self) {
        *self.slot.borrow_mut() = self.previous.take();
    }
}

fn std_error_is_read_only(mut cur: &(dyn std::error::Error + 'static)) -> bool {
    loop {
        if cur.downcast_ref::<crate::scan::AccessError>()
            == Some(&crate::scan::AccessError::ReadOnly)
        {
            return true;
        }
        let Some(next) = cur.source() else {
            return false;
        };
        cur = next;
    }
}

fn lua_error_is_read_only(err: &Error) -> bool {
    match err {
        Error::CallbackError { cause, .. } => lua_error_is_read_only(cause),
        Error::ExternalError(ext) => std_error_is_read_only(ext.as_ref()),
        _ => false,
    }
}

const MAX_LOAD_CHUNK_BYTES: usize = 256 * 1024;

fn strip_exe_suffix(name: &str) -> &str {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name).trim();
    if base.len() > 4 && base[base.len() - 4..].eq_ignore_ascii_case(".exe") {
        &base[..base.len() - 4]
    } else {
        base
    }
}

fn process_name_matches(actual: &str, query: &str) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return false;
    }
    actual.eq_ignore_ascii_case(q)
        || strip_exe_suffix(actual).eq_ignore_ascii_case(strip_exe_suffix(q))
}

fn process_matches_query(pid: u32, comm: &str, query: &str) -> bool {
    if process_name_matches(comm, query) {
        return true;
    }
    #[cfg(target_os = "linux")]
    if comm.len() >= 15
        && let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe"))
        && let Some(base) = exe.file_name().and_then(|s| s.to_str())
        && process_name_matches(base, query)
    {
        return true;
    }
    #[cfg(not(target_os = "linux"))]
    let _ = pid;
    false
}

fn parse_hex_bytes(input: &str) -> Result<Vec<u8>> {
    anyhow::ensure!(
        input.len() <= 4096,
        "patchCode hex input exceeds maximum length"
    );
    let compact: String = input.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    anyhow::ensure!(
        !compact.is_empty()
            && compact.len() <= 512
            && compact.len().is_multiple_of(2)
            && compact.bytes().all(|b| b.is_ascii_hexdigit()),
        "patchCode requires equal hex byte strings in 1..256 bytes"
    );
    let mut out = Vec::with_capacity(compact.len() / 2);
    for pair in compact.as_bytes().as_chunks::<2>().0 {
        let s = std::str::from_utf8(pair).expect("ascii hex");
        out.push(u8::from_str_radix(s, 16)?);
    }
    Ok(out)
}

fn read_only_lua_error() -> Error {
    Error::external(anyhow::Error::new(crate::scan::AccessError::ReadOnly).context("read_only"))
}

fn watch_report_to_lua(
    lua: &Lua,
    report: Option<crate::scan::WatchReport>,
) -> mlua::Result<mlua::Table> {
    let tbl = lua.create_table()?;
    let Some(report) = report else {
        tbl.raw_set("active", false)?;
        tbl.raw_set("total_hits", 0u64)?;
        tbl.raw_set("truncated", false)?;
        tbl.raw_set("error", mlua::Value::Nil)?;
        tbl.raw_set("hits", lua.create_table()?)?;
        return Ok(tbl);
    };
    tbl.raw_set("address", report.address)?;
    if !report.specs.is_empty() {
        let specs = lua.create_table_with_capacity(report.specs.len(), 0)?;
        for (i, s) in report.specs.iter().enumerate() {
            let entry = lua.create_table()?;
            entry.raw_set("address", s.address)?;
            entry.raw_set("size", s.size)?;
            entry.raw_set(
                "kind",
                match s.kind {
                    crate::scan::WatchAccess::Execute => "execute",
                    crate::scan::WatchAccess::Write => "write",
                    crate::scan::WatchAccess::ReadWrite => "read_write",
                },
            )?;
            entry.raw_set("slot", i as u8)?;
            specs.raw_set(i + 1, entry)?;
        }
        tbl.raw_set("specs", specs)?;
    }
    tbl.raw_set("active", report.active)?;
    tbl.raw_set("total_hits", report.total_hits)?;
    tbl.raw_set("truncated", report.truncated)?;
    tbl.raw_set("error", report.error)?;
    let hits = lua.create_table_with_capacity(report.hits.len(), 0)?;
    for (i, h) in report.hits.into_iter().enumerate() {
        let entry = lua.create_table()?;
        entry.raw_set("rip", h.rip)?;
        entry.raw_set("instruction_address", h.instruction_address)?;
        entry.raw_set("instruction", h.instruction)?;
        entry.raw_set("module_offset", h.module_offset)?;
        entry.raw_set("slot", h.slot)?;
        entry.raw_set("count", h.count)?;
        entry.raw_set("last_tid", h.last_tid)?;
        let regs = lua.create_table()?;
        let r = h.registers;
        regs.raw_set("RAX", r.rax)?;
        regs.raw_set("RBX", r.rbx)?;
        regs.raw_set("RCX", r.rcx)?;
        regs.raw_set("RDX", r.rdx)?;
        regs.raw_set("RSI", r.rsi)?;
        regs.raw_set("RDI", r.rdi)?;
        regs.raw_set("RBP", r.rbp)?;
        regs.raw_set("RSP", r.rsp)?;
        regs.raw_set("R8", r.r8)?;
        regs.raw_set("R9", r.r9)?;
        regs.raw_set("R10", r.r10)?;
        regs.raw_set("R11", r.r11)?;
        regs.raw_set("R12", r.r12)?;
        regs.raw_set("R13", r.r13)?;
        regs.raw_set("R14", r.r14)?;
        regs.raw_set("R15", r.r15)?;
        regs.raw_set("RIP", r.rip)?;
        regs.raw_set("EFLAGS", r.eflags)?;
        regs.raw_set("CS", r.cs)?;
        entry.raw_set("registers", regs)?;
        hits.raw_set(i + 1, entry)?;
    }
    tbl.raw_set("hits", hits)?;
    Ok(tbl)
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
            live,
            advance_ms,
            simulate,
            extended_stdlib,
            responses,
            timeout,
            write_policy,
            symbols,
            ..
        } = options;
        anyhow::ensure!(
            image.is_none() || live.is_none(),
            "Cannot combine --memory with a live process"
        );
        anyhow::ensure!(
            !(live.is_some() && simulate),
            "Cannot combine --simulate-writes with a live process"
        );
        anyhow::ensure!(
            !simulate || image.is_some(),
            "Simulated writes require an image"
        );
        let timeout = timeout.unwrap_or_else(|| {
            if live.is_some() {
                Duration::from_secs(5)
            } else {
                Duration::from_secs(2)
            }
        });
        let run_start = Instant::now();
        let deadline = run_start
            .checked_add(timeout)
            .ok_or_else(|| anyhow::anyhow!("Lua timeout exceeds supported range"))?;
        let progress = Rc::new(Progress::with_deadline(deadline));
        let offline_budget = Rc::new(RefCell::new(Budget::cancellable(&progress)));
        let live_budget = Rc::new(RefCell::new(crate::scan::LiveBudget::default()));
        let keys = responses.map_or(&[][..], |r| r.keys.as_slice());
        let clock = clock::Clock::new(advance_ms, keys)?;
        let plan = match program::Plan::prepare_with_context(
            self,
            &options,
            local_data,
            None,
            progress.clone(),
            offline_budget.clone(),
            live_budget.clone(),
        ) {
            Ok(plan) => plan,
            Err(err) => {
                if progress.cancelled() {
                    anyhow::bail!("Lua wall time limit exceeded");
                }
                return Err(err);
            }
        };
        if progress.cancelled() {
            anyhow::bail!("Lua wall time limit exceeded");
        }
        if let Some(id) = plan.image_required_by() {
            anyhow::ensure!(
                image.is_some() || live.is_some(),
                "Record #{id}: AA assert requires --memory"
            );
        }
        let backend = match (image, live) {
            (Some(m), None) => Some(Backend::image_with(m, progress.clone(), offline_budget)),
            (None, Some(s)) => {
                let policy = write_policy.unwrap_or_else(|| s.write_policy());
                Some(Backend::live_with_policy(
                    s,
                    progress.clone(),
                    live_budget,
                    policy,
                ))
            }
            (None, None) => None,
            (Some(_), Some(_)) => unreachable!(),
        };
        self.execute_with_backend(
            plan,
            backend,
            clock,
            simulate,
            extended_stdlib || live.is_some(),
            responses,
            symbols,
            run_start,
            progress,
            result,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_with_backend(
        &self,
        plan: program::Plan<'_>,
        backend: Option<Backend<'_>>,
        clock: clock::Clock,
        simulate: bool,
        extended: bool,
        responses: Option<&Responses>,
        initial_symbols: Option<&BTreeMap<String, u64>>,
        run_start: Instant,
        progress: Rc<Progress>,
        result: Option<&mut Option<MemoryImage>>,
    ) -> Result<Run> {
        let local_banks = RefCell::new(BTreeMap::new());
        let lua = vm()?;
        let clock = lua.create_userdata(clock)?;
        let mut chunks = 0;
        let mut virtual_ui = None;
        let mut dependencies = Vec::new();
        let stack = RefCell::new(Vec::new());
        let mut initial_offline = Offline::default();
        let mut initial_names = lookup::Names::default();
        if let Some(syms) = initial_symbols {
            for (name, &addr) in syms {
                let key = name.to_ascii_lowercase();
                if initial_offline.symbols.len() < MAX_SYMBOLS {
                    initial_offline.symbols.insert(key.clone(), addr);
                    initial_names.register(&key, Some(name.clone()));
                }
            }
        }
        let offline = RefCell::new(initial_offline);
        let names = RefCell::new(initial_names);
        let writable = backend.as_ref().is_some_and(|b| b.is_writable(simulate));
        let writes = Cell::new(WriteReport::default());
        let fatal = Rc::new(RefCell::new(None::<Fatal>));
        let aa_depth = Cell::new(0usize);
        let aa_owners = RefCell::new(BTreeMap::new());
        // Embedded Lua may compute and return AA text, never mutate the backend
        // before the enclosing batch has passed validation. This guard lives
        // outside the script environment, including for callbacks and aliases.
        let allow_mutation = || -> mlua::Result<()> {
            if aa_depth.get() != 0 {
                return Err(Error::runtime(
                    "Side effects are disabled during Auto Assembler preparation",
                ));
            }
            Ok(())
        };
        let patch = |at: u64, data: &[u8]| -> mlua::Result<()> {
            allow_mutation()?;
            if !writable {
                return Err(Error::external(crate::scan::AccessError::ReadOnly));
            }
            check_fatal(&fatal, &progress)?;
            let mut report = writes.get();
            if report.operations >= 4096 || report.bytes + data.len() > 1024 * 1024 {
                return Err(Error::runtime(if simulate {
                    "Simulated write limit exceeded"
                } else {
                    "Live write limit exceeded"
                }));
            }
            let memory = backend
                .as_ref()
                .ok_or_else(|| Error::runtime("Missing memory backend"))?;
            match memory.write_bytes(at, data) {
                Ok(()) => {
                    report.operations += 1;
                    report.bytes += data.len();
                    names.borrow_mut().invalidate();
                    writes.set(report);
                    Ok(())
                }
                Err(err) => {
                    if let Some(&crate::scan::AccessError::PartialWrite {
                        address,
                        written,
                        total,
                    }) = err.downcast_ref::<crate::scan::AccessError>()
                    {
                        report.operations += 1;
                        report.bytes += written;
                        names.borrow_mut().invalidate();
                        writes.set(report);
                        let detail = format!(
                            "{err:#} (total writes recorded: {} ops, {} bytes)",
                            report.operations, report.bytes
                        );
                        *fatal.borrow_mut() = Some(Fatal::PartialWrite {
                            address,
                            written,
                            total,
                            detail: detail.clone(),
                        });
                        return Err(Error::runtime(detail));
                    }
                    Err(Error::external(err))
                }
            }
        };
        let resolve = |target: OfflineTarget<'_>| match &backend {
            Some(memory) => memory
                .resolve(self, target, &offline.borrow())
                .map_err(Error::external),
            None => self
                .offline_address(target, &offline.borrow(), None)
                .map_err(Error::external),
        };
        let mut output = Vec::new();
        let mut bytes = 0;
        let mut keyboard = None;
        let memory_width = backend.as_ref().map(Backend::width).transpose()?;
        let lua_env_slot: RefCell<Option<mlua::Table>> = RefCell::new(None);

        let scope_result = lua.scope(|scope| {
            let host = lua.create_table()?;
            host.set("pid", backend.as_ref().map_or(0, Backend::pid))?;
            if let Some(name) = backend.as_ref().and_then(Backend::process_name) {
                host.set("processName", name)?;
            }
            host.set(
                "load",
                scope.create_function(
                    |lua,
                     (chunk, chunkname, mode, custom_env): (
                        mlua::String,
                        Option<String>,
                        Option<String>,
                        Option<mlua::Table>,
                    )| {
                        check_fatal(&fatal, &progress)?;
                        let raw = chunk.as_bytes();
                        if raw.len() > MAX_LOAD_CHUNK_BYTES {
                            return Err(Error::runtime(
                                "Lua load chunk exceeds 256 KiB limit",
                            ));
                        }
                        if let Some(m) = mode.as_deref()
                            && m != "t"
                        {
                            return Ok((
                                None::<mlua::Function>,
                                Some("Binary Lua chunks are disabled (text mode 't' only)".to_owned()),
                            ));
                        }
                        if raw.first() == Some(&0x1b) {
                            return Ok((
                                None::<mlua::Function>,
                                Some("Binary Lua chunks are disabled (text mode 't' only)".to_owned()),
                            ));
                        }
                        let target_env = match custom_env {
                            Some(e) => e,
                            None => lua_env_slot
                                .borrow()
                                .clone()
                                .ok_or_else(|| Error::runtime("Lua environment not ready"))?,
                        };
                        let name = chunkname
                            .as_deref()
                            .unwrap_or("=(load)")
                            .chars()
                            .take(256)
                            .collect::<String>();
                        let source = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&raw);
                        match lua
                            .load(source)
                            .set_name(name)
                            .set_mode(mlua::ChunkMode::Text)
                            .set_environment(target_env)
                            .into_function()
                        {
                            Ok(func) => Ok((Some(func), None)),
                            Err(err) => Ok((None, Some(err.to_string()))),
                        }
                    },
                )?,
            )?;
            host.set(
                "utf8ToUtf16",
                lua.create_function(|lua, text: mlua::String| {
                    let raw = text.as_bytes();
                    if raw.len() > 512 * 1024 {
                        return Err(Error::runtime("Wide string exceeds 512 KiB limit"));
                    }
                    let s = std::str::from_utf8(&raw).map_err(Error::external)?;
                    let mut out = Vec::with_capacity(s.len().saturating_mul(2));
                    for unit in s.encode_utf16() {
                        out.extend_from_slice(&unit.to_le_bytes());
                    }
                    lua.create_string(out)
                })?,
            )?;
            host.set(
                "utf16ToUtf8",
                lua.create_function(|lua, raw: mlua::String| {
                    let bytes = raw.as_bytes();
                    if bytes.len() > 1024 * 1024 {
                        return Err(Error::runtime("Wide byte table exceeds 1 MiB limit"));
                    }
                    let mut units = Vec::with_capacity(bytes.len().div_ceil(2));
                    let mut i = 0;
                    while i < bytes.len() {
                        let lo = bytes[i];
                        let hi = bytes.get(i + 1).copied().unwrap_or(0);
                        let u = u16::from_le_bytes([lo, hi]);
                        if u == 0 {
                            break;
                        }
                        units.push(u);
                        i += 2;
                    }
                    let decoded: String = char::decode_utf16(units)
                        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                        .collect();
                    lua.create_string(decoded)
                })?,
            )?;
            host.set(
                "parseCustomTypeAA",
                scope.create_function(|lua, script: String| {
                    check_fatal(&fatal, &progress)?;
                    let bitness = memory_width.map_or(64, |w| (w * 8) as u32);
                    let parsed = custom_aa::parse_custom_type_aa(&script, bitness)
                        .map_err(Error::external)?;
                    let tbl = lua.create_table()?;
                    tbl.raw_set("name", parsed.name)?;
                    tbl.raw_set("byteSize", parsed.byte_size)?;
                    tbl.raw_set("usesFloat", parsed.uses_float)?;
                    match parsed.mode {
                        custom_aa::CustomAaMode::Identity => {
                            tbl.raw_set("mode", "identity")?;
                        }
                        custom_aa::CustomAaMode::ByteSwap => {
                            tbl.raw_set("mode", "byteswap")?;
                        }
                        custom_aa::CustomAaMode::FixedPointInt {
                            scale,
                            div_kind,
                            preserve_remainder,
                        } => {
                            tbl.raw_set("mode", "fixed_int")?;
                            tbl.raw_set("scale", scale)?;
                            tbl.raw_set(
                                "divKind",
                                match div_kind {
                                    custom_aa::IntDivKind::SignedDiv => "idiv",
                                    custom_aa::IntDivKind::UnsignedDiv => "div",
                                    custom_aa::IntDivKind::SignedShift => "sar",
                                    custom_aa::IntDivKind::UnsignedShift => "shr",
                                },
                            )?;
                            tbl.raw_set("preserveRemainder", preserve_remainder)?;
                        }
                        custom_aa::CustomAaMode::FixedPointFloat {
                            scale,
                            integer_backed,
                            rounding,
                        } => {
                            tbl.raw_set("mode", "fixed_float")?;
                            tbl.raw_set("scale", scale)?;
                            tbl.raw_set("integerBacked", integer_backed)?;
                            tbl.raw_set(
                                "rounding",
                                match rounding {
                                    custom_aa::FloatRounding::None => "none",
                                    custom_aa::FloatRounding::TruncTowardZero => {
                                        "trunc_toward_zero"
                                    }
                                    custom_aa::FloatRounding::RoundNearestEven => {
                                        "round_nearest_even"
                                    }
                                },
                            )?;
                        }
                        custom_aa::CustomAaMode::Unsupported => {
                            tbl.raw_set("mode", "unsupported")?;
                        }
                    }
                    Ok(tbl)
                })?,
            )?;
            host.set(
                "processList",
                scope.create_function(|lua, ()| {
                    check_fatal(&fatal, &progress)?;
                    let tbl = lua.create_table()?;
                    if backend.as_ref().is_some_and(Backend::is_live) {
                        for proc in crate::scan::Process::list().map_err(Error::external)? {
                            tbl.raw_set(proc.pid, proc.name)?;
                        }
                    }
                    Ok(tbl)
                })?,
            )?;
            host.set(
                "processIdByName",
                scope.create_function(|_, name: String| {
                    check_fatal(&fatal, &progress)?;
                    if let Some(Backend::Live { session, .. }) = &backend {
                        let attached = session.process();
                        if process_matches_query(attached.pid, &attached.name, &name) {
                            return Ok(Some(attached.pid));
                        }
                        for proc in crate::scan::Process::list().map_err(Error::external)? {
                            if process_matches_query(proc.pid, &proc.name, &name) {
                                return Ok(Some(proc.pid));
                            }
                        }
                    }
                    Ok(None::<u32>)
                })?,
            )?;
            host.set(
                "raise",
                scope.create_function(|_, (message, raw): (String, mlua::Value)| {
                    if let mlua::Value::Error(err) = raw
                        && lua_error_is_read_only(&err)
                    {
                        return Err::<(), Error>(Error::external(
                            anyhow::Error::new(crate::scan::AccessError::ReadOnly)
                                .context(message),
                        ));
                    }
                    Ok(())
                })?,
            )?;
            host.set(
                "openProcess",
                scope.create_function(|_, target: mlua::Value| {
                    check_fatal(&fatal, &progress)?;
                    let matched = match (&backend, target) {
                        (Some(Backend::Live { session, .. }), mlua::Value::Integer(pid)) => {
                            u32::try_from(pid).ok() == Some(session.process().pid)
                        }
                        (Some(Backend::Live { session, .. }), mlua::Value::String(name)) => {
                            let q = name.to_str()?;
                            let attached = session.process();
                            process_matches_query(attached.pid, &attached.name, &q)
                        }
                        (_, mlua::Value::Integer(_)) | (_, mlua::Value::String(_)) => false,
                        _ => {
                            return Err(Error::runtime(
                                "openProcess expects a process ID integer or process name string",
                            ));
                        }
                    };
                    Ok(matched)
                })?,
            )?;
            if extended {
                host.set("extendedStdlib", true)?;
                host.set(
                    "clockSeconds",
                    scope.create_function(move |_, ()| Ok(run_start.elapsed().as_secs_f64()))?,
                )?;
            }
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
                "allowMutation",
                scope.create_function(|_, ()| allow_mutation())?,
            )?;
            let check_fatal_ref = fatal.clone();
            let check_progress = progress.clone();
            host.set(
                "check",
                scope
                    .create_function(move |_, ()| check_fatal(&check_fatal_ref, &check_progress))?,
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
                    names.borrow_mut().describe(
                        self,
                        &offline.borrow(),
                        backend.as_ref(),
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
                        allow_mutation()?;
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
                    allow_mutation()?;
                    let name = original.to_ascii_lowercase();
                    if !identifier(&name)
                        || name.bytes().all(|c| c.is_ascii_hexdigit())
                        || offline.borrow().aliases.contains_key(&name)
                    {
                        return Err(Error::runtime("Invalid or reserved symbol name"));
                    }
                    let state = &mut *offline.borrow_mut();
                    state.exports.remove(&name);
                    let map = &mut state.symbols;
                    if map.len() >= MAX_SYMBOLS && !map.contains_key(&name) {
                        return Err(Error::runtime("Lua symbol limit exceeded"));
                    }
                    aa_owners.borrow_mut().remove(&name);
                    names.borrow_mut().register(&name, Some(original));
                    map.insert(name, value);
                    Ok(())
                })?,
            )?;
            host.set(
                "unregister",
                scope.create_function(|_, name: String| {
                    allow_mutation()?;
                    let key = name.to_ascii_lowercase();
                    aa_owners.borrow_mut().remove(&key);
                    offline.borrow_mut().exports.remove(&key);
                    if offline.borrow_mut().symbols.remove(&key).is_some() {
                        names.borrow_mut().register(&key, None);
                    }
                    Ok(())
                })?,
            )?;
            host.set(
                "splitDisassembled",
                scope.create_function(|_, line: String| {
                    let (mut extra, opcode, bytes, address) =
                        crate::scan::split_disassembled(&line);
                    if let (Some(memory), Some(width)) = (&backend, memory_width)
                        && let Some(value) = lookup::disassembly_extra(
                            memory,
                            width,
                            &address,
                            &bytes,
                            &opcode,
                            |at| {
                                names.borrow_mut().describe(
                                    self,
                                    &offline.borrow(),
                                    Some(memory),
                                    at,
                                    true,
                                    true,
                                )
                            },
                        )?
                    {
                        extra = value;
                    }
                    Ok((extra, opcode, bytes, address))
                })?,
            )?;
            if let Some(memory) = &backend {
                host.set("width", memory_width)?;
                host.set(
                    "pause",
                    scope.create_function(|_, ()| {
                        allow_mutation()?;
                        if !writable {
                            return Err(read_only_lua_error());
                        }
                        check_fatal(&fatal, &progress)?;
                        memory.pause().map_err(Error::external)?;
                        Ok(true)
                    })?,
                )?;
                host.set(
                    "unpause",
                    scope.create_function(|_, ()| {
                        allow_mutation()?;
                        if !writable {
                            return Err(read_only_lua_error());
                        }
                        check_fatal(&fatal, &progress)?;
                        memory.unpause().map_err(Error::external)?;
                        Ok(true)
                    })?,
                )?;
                host.set(
                    "debugSetBreakpoint",
                    scope.create_function(|_, (at, size, trigger): (u64, u8, i64)| {
                        allow_mutation()?;
                        check_fatal(&fatal, &progress)?;
                        let kind = match trigger {
                            0 => crate::scan::WatchAccess::Execute,
                            1 => crate::scan::WatchAccess::ReadWrite,
                            2 => crate::scan::WatchAccess::Write,
                            other => {
                                return Err(Error::runtime(format!(
                                    "Unsupported breakpoint trigger {other}; expected bptExecute (0), bptAccess (1), or bptWrite (2)"
                                )));
                            }
                        };
                        let effective_size = if kind == crate::scan::WatchAccess::Execute {
                            1
                        } else {
                            size
                        };
                        memory
                            .debug_set_breakpoint(at, effective_size, kind)
                            .map_err(Error::external)?;
                        Ok(true)
                    })?,
                )?;
                host.set(
                    "debugGetBreakpointList",
                    scope.create_function(|lua, ()| {
                        check_fatal(&fatal, &progress)?;
                        let list = memory.debug_get_breakpoint_list();
                        let tbl = lua.create_table_with_capacity(list.len(), 0)?;
                        for (i, addr) in list.into_iter().enumerate() {
                            tbl.raw_set(i + 1, addr)?;
                        }
                        Ok(tbl)
                    })?,
                )?;
                host.set(
                    "debugRemoveBreakpoint",
                    scope.create_function(|_, at: u64| {
                        allow_mutation()?;
                        check_fatal(&fatal, &progress)?;
                        memory.debug_remove_breakpoint(at).map_err(Error::external)
                    })?,
                )?;
                host.set(
                    "debugGetBreakpointHits",
                    scope.create_function(|lua, filter: Option<u64>| {
                        check_fatal(&fatal, &progress)?;
                        let report = memory.debug_get_breakpoint_hits(filter);
                        watch_report_to_lua(lua, report)
                    })?,
                )?;
                if memory.is_live() {
                    host.set(
                        "liveSleep",
                        scope.create_function(|_, ms: u32| {
                            check_fatal(&fatal, &progress)?;
                            let target = Instant::now() + Duration::from_millis(u64::from(ms));
                            while Instant::now() < target {
                                check_fatal(&fatal, &progress)?;
                                let rem = target.saturating_duration_since(Instant::now());
                                std::thread::sleep(rem.min(Duration::from_millis(5)));
                            }
                            check_fatal(&fatal, &progress)?;
                            Ok(())
                        })?,
                    )?;
                }
                host.set(
                    "previousOpcode",
                    scope.create_function(|_, at: u64| {
                        check_fatal(&fatal, &progress)?;
                        memory.previous_opcode(at).map_err(Error::external)
                    })?,
                )?;
                host.set(
                    "patchCode",
                    scope.create_function(
                        |_,
                         (at, expected_hex, replacement_hex, tramp_addr, tramp_size): (
                            u64,
                            String,
                            String,
                            Option<u64>,
                            Option<usize>,
                        )| {
                            allow_mutation()?;
                            if !writable {
                                return Err(read_only_lua_error());
                            }
                            check_fatal(&fatal, &progress)?;
                            let expected =
                                parse_hex_bytes(&expected_hex).map_err(Error::external)?;
                            let replacement =
                                parse_hex_bytes(&replacement_hex).map_err(Error::external)?;
                            if expected.len() != replacement.len() {
                                return Err(Error::runtime(
                                    "patchCode requires equal hex byte strings in 1..256 bytes",
                                ));
                            }
                            let mut guarded_ranges = Vec::new();
                            if let (Some(t_addr), Some(t_size)) = (tramp_addr, tramp_size)
                                && t_addr != 0
                                && t_size > 0
                            {
                                if t_size > crate::scan::MAX_REMOTE_SIZE {
                                    return Err(Error::runtime(
                                        "patchCode trampoline size exceeds maximum",
                                    ));
                                }
                                let t_end = t_addr
                                    .checked_add(t_size as u64)
                                    .ok_or_else(|| Error::runtime("Trampoline address overflow"))?;
                                guarded_ranges.push((t_addr, t_end));
                            }
                            let mut report = writes.get();
                            if report.operations >= 4096
                                || report.bytes + replacement.len() > 1024 * 1024
                            {
                                return Err(Error::runtime(if simulate {
                                    "Simulated write limit exceeded"
                                } else {
                                    "Live write limit exceeded"
                                }));
                            }
                            match memory.patch_code(at, &expected, &replacement, &guarded_ranges) {
                                Ok(()) => {
                                    report.operations += 1;
                                    report.bytes += replacement.len();
                                    names.borrow_mut().invalidate();
                                    writes.set(report);
                                    Ok(true)
                                }
                                Err(err) => {
                                    if let Some(&crate::scan::AccessError::PartialWrite {
                                        address,
                                        written,
                                        total,
                                    }) = err.downcast_ref::<crate::scan::AccessError>()
                                    {
                                        report.operations += 1;
                                        report.bytes += written;
                                        names.borrow_mut().invalidate();
                                        writes.set(report);
                                        let detail = format!(
                                            "{err:#} (total writes recorded: {} ops, {} bytes)",
                                            report.operations, report.bytes
                                        );
                                        *fatal.borrow_mut() = Some(Fatal::PartialWrite {
                                            address,
                                            written,
                                            total,
                                            detail: detail.clone(),
                                        });
                                        return Err(Error::runtime(detail));
                                    }
                                    Err(Error::external(err))
                                }
                            }
                        },
                    )?,
                )?;
                host.set(
                    "compareExchangeInteger",
                    scope.create_function(|_, (at, expected, desired): (u64, i64, i64)| {
                        allow_mutation()?;
                        if !writable {
                            return Err(read_only_lua_error());
                        }
                        check_fatal(&fatal, &progress)?;
                        let min32 = i64::from(i32::MIN);
                        let max32 = i64::from(u32::MAX);
                        if !(min32..=max32).contains(&expected)
                            || !(min32..=max32).contains(&desired)
                        {
                            return Err(Error::runtime(
                                "compareExchangeInteger values must fit in 32-bit signed/unsigned range",
                            ));
                        }
                        let mut report = writes.get();
                        if report.operations >= 4096 || report.bytes + 4 > 1024 * 1024 {
                            return Err(Error::runtime(if simulate {
                                "Simulated write limit exceeded"
                            } else {
                                "Live write limit exceeded"
                            }));
                        }
                        match memory.compare_exchange_u32(at, expected as u32, desired as u32) {
                            Ok(swapped) => {
                                if swapped {
                                    report.operations += 1;
                                    report.bytes += 4;
                                    names.borrow_mut().invalidate();
                                    writes.set(report);
                                }
                                Ok(swapped)
                            }
                            Err(err) => {
                                if let Some(&crate::scan::AccessError::PartialWrite {
                                    address,
                                    written,
                                    total,
                                }) = err.downcast_ref::<crate::scan::AccessError>()
                                {
                                    report.operations += 1;
                                    report.bytes += written;
                                    names.borrow_mut().invalidate();
                                    writes.set(report);
                                    let detail = format!(
                                        "{err:#} (total writes recorded: {} ops, {} bytes)",
                                        report.operations, report.bytes
                                    );
                                    *fatal.borrow_mut() = Some(Fatal::PartialWrite {
                                        address,
                                        written,
                                        total,
                                        detail: detail.clone(),
                                    });
                                    return Err(Error::runtime(detail));
                                }
                                Err(Error::external(err))
                            }
                        }
                    })?,
                )?;
                host.set(
                    "fullAccess",
                    scope.create_function(|_, (at, size): (u64, usize)| {
                        allow_mutation()?;
                        if !writable {
                            return Err(read_only_lua_error());
                        }
                        check_fatal(&fatal, &progress)?;
                        let mut report = writes.get();
                        if report.operations >= 4096 {
                            return Err(Error::runtime(if simulate {
                                "Simulated write limit exceeded"
                            } else {
                                "Live write limit exceeded"
                            }));
                        }
                        memory.full_access(at, size).map_err(Error::external)?;
                        report.operations += 1;
                        names.borrow_mut().invalidate();
                        writes.set(report);
                        Ok(true)
                    })?,
                )?;
                host.set(
                    "scan",
                    scope.create_function(
                        |_, (params, old): (mlua::Table, Option<mlua::AnyUserData>)| {
                            let request = search::request(params)?;
                            let previous = old
                                .as_ref()
                                .map(|u| u.borrow::<search::ScanHits>())
                                .transpose()?;
                            memory
                                .scan(request, previous.as_deref())
                                .map_err(Error::external)
                        },
                    )?,
                )?;
                host.set(
                    "aobUnique",
                    scope.create_function(|_, params: mlua::Table| {
                        let request = search::request(params)?;
                        memory.aob_unique(request).map_err(Error::external)
                    })?,
                )?;
                host.set(
                    "aobModule",
                    scope.create_function(
                        |_, (module, pattern, protection): (String, String, String)| {
                            memory
                                .aob_module(&module, &pattern, &protection)
                                .map_err(Error::external)
                        },
                    )?,
                )?;
                host.set(
                    "aobModuleUnique",
                    scope.create_function(
                        |_, (module, pattern, protection): (String, String, String)| {
                            memory
                                .aob_module_unique(&module, &pattern, &protection)
                                .map_err(Error::external)
                        },
                    )?,
                )?;
                host.set(
                    "hitValue",
                    scope.create_function(|_, (hits, i): (mlua::AnyUserData, usize)| {
                        let hits = hits.borrow::<search::ScanHits>()?;
                        memory.hit_value(&hits, i).map_err(Error::external)
                    })?,
                )?;
                host.set(
                    "modules",
                    scope.create_function(|lua, (): ()| memory.modules(lua))?,
                )?;
                host.set(
                    "region",
                    scope.create_function(|lua, at: u64| memory.region(lua, at))?,
                )?;
                host.set(
                    "inModule",
                    scope.create_function(|_, at: u64| {
                        memory.in_module(at).map_err(Error::external)
                    })?,
                )?;
                host.set(
                    "moduleSize",
                    scope.create_function(|_, name: String| {
                        memory.module_size(&name).map_err(Error::external)
                    })?,
                )?;
                host.set(
                    "disassemble",
                    scope.create_function(|_, at: u64| {
                        memory.disassemble_one(at).map_err(Error::external)
                    })?,
                )?;
                host.set(
                    "instructionSize",
                    scope.create_function(|_, at: u64| {
                        memory.instruction_size(at).map_err(Error::external)
                    })?,
                )?;
                host.set(
                    "assemble",
                    scope.create_function(|lua, (instruction, at): (String, u64)| {
                        check_fatal(&fatal, &progress)?;
                        let bitness = (memory.width().map_err(Error::external)? * 8) as u32;
                        let syms = offline.borrow().symbols.clone();
                        match crate::scan::assemble_line(at, &instruction, bitness, &syms) {
                            Ok(bytes) => {
                                let tbl = lua.create_table_with_capacity(bytes.len(), 0)?;
                                for (i, b) in bytes.into_iter().enumerate() {
                                    tbl.raw_set(i + 1, b)?;
                                }
                                Ok((Some(tbl), None::<String>))
                            }
                            Err(err) => Ok((None, Some(format!("{err:#}")))),
                        }
                    })?,
                )?;
                host.set(
                    "autoAssembleCheck",
                    scope.create_function(|lua, (script, enable): (String, bool)| {
                        check_fatal(&fatal, &progress)?;
                        if aa_depth.get() >= 4 {
                            return Ok((
                                false,
                                Some("Auto Assembler nesting depth limit exceeded".to_owned()),
                            ));
                        }
                        aa_depth.set(aa_depth.get() + 1);
                        let _guard = DepthGuard(&aa_depth);
                        let env = lua_env_slot
                            .borrow()
                            .clone()
                            .ok_or_else(|| Error::runtime("Lua environment not ready"))?;
                        // Share reads with the caller but keep check-only globals private
                        // across all embedded blocks of this one check.
                        let sandbox = lua.create_table()?;
                        let mt = lua.create_table()?;
                        mt.raw_set("__index", env)?;
                        mt.raw_set("__metatable", false)?;
                        sandbox.set_metatable(Some(mt))?;
                        sandbox.raw_set("_G", sandbox.clone())?;
                        let _env_guard = EnvGuard::push(&lua_env_slot, sandbox.clone());
                        let mut aa_backend = LuaAaBackend {
                            lua,
                            env: sandbox,
                            memory,
                            offline: &offline,
                            names: &names,
                            writes: &writes,
                            fatal: &fatal,
                            progress: &progress,
                            writable,
                            simulate,
                            syntaxcheck: true,
                            owners: &aa_owners,
                            disable_info: None,
                            locals: BTreeMap::new(),
                            allocs: BTreeMap::new(),
                            prepared: None,
                        };
                        let check =
                            crate::compat::check_aa_script(&mut aa_backend, &script, enable);
                        check_fatal(&fatal, &progress)?;
                        Ok((check.ok, check.error))
                    })?,
                )?;
                let run_aa_closure = |lua: &Lua,
                                      script: String,
                                      enable: bool,
                                      disable_info: Option<mlua::Table>|
                 -> mlua::Result<(
                    bool,
                    Option<mlua::Table>,
                    Option<String>,
                )> {
                    check_fatal(&fatal, &progress)?;
                    if aa_depth.get() != 0 {
                        return Ok((
                            false,
                            None,
                            Some(
                                "Nested Auto Assembler execution is disabled during preparation"
                                    .to_owned(),
                            ),
                        ));
                    }
                    aa_depth.set(aa_depth.get() + 1);
                    let _guard = DepthGuard(&aa_depth);
                    let env = lua_env_slot
                        .borrow()
                        .clone()
                        .ok_or_else(|| Error::runtime("Lua environment not ready"))?;
                    let mut aa_backend = LuaAaBackend {
                        lua,
                        env,
                        memory,
                        offline: &offline,
                        names: &names,
                        writes: &writes,
                        fatal: &fatal,
                        progress: &progress,
                        writable,
                        simulate,
                        syntaxcheck: false,
                        owners: &aa_owners,
                        locals: LuaAaBackend::load_locals(disable_info.as_ref())?,
                        allocs: LuaAaBackend::load_allocs(disable_info.as_ref())?,
                        disable_info,
                        prepared: None,
                    };
                    let outcome = crate::compat::run_aa_script(&mut aa_backend, &script, enable);
                    if let Err(err) = &outcome
                        && let Some(&crate::scan::AccessError::PartialWrite {
                            address,
                            written,
                            total,
                        }) = err.downcast_ref::<crate::scan::AccessError>()
                        && !matches!(fatal.borrow().as_ref(), Some(Fatal::PartialWrite { .. }))
                    {
                        *fatal.borrow_mut() = Some(Fatal::PartialWrite {
                            address,
                            written,
                            total,
                            detail: format!("{err:#}"),
                        });
                    }
                    check_fatal(&fatal, &progress)?;
                    match outcome {
                        Ok(res) => Ok((true, Some(aa_backend.publish(res)), None)),
                        Err(err) => {
                            let is_ro = err.downcast_ref::<crate::scan::AccessError>()
                                == Some(&crate::scan::AccessError::ReadOnly)
                                || err.chain().any(|c| {
                                    c.downcast_ref::<crate::scan::AccessError>()
                                        == Some(&crate::scan::AccessError::ReadOnly)
                                });
                            let msg = if is_ro {
                                format!("read_only: {err:#}")
                            } else {
                                format!("{err:#}")
                            };
                            Ok((false, None, Some(msg)))
                        }
                    }
                };
                host.set(
                    "autoAssemble",
                    scope.create_function(
                        move |lua,
                              (script, enable, disable_info): (
                            String,
                            bool,
                            Option<mlua::Table>,
                        )| {
                            run_aa_closure(lua, script, enable, disable_info)
                        },
                    )?,
                )?;
                host.set(
                    "execLuaAA",
                    scope.create_function(
                        move |lua, (script, enable, info): (String, bool, Option<mlua::Table>)| {
                            run_aa_closure(lua, script, enable, info)
                        },
                    )?,
                )?;
                host.set(
                    "allocateMemory",
                    scope.create_function(|_, (size, near): (usize, Option<u64>)| {
                        allow_mutation()?;
                        if !writable {
                            return Err(Error::external(
                                anyhow::Error::new(crate::scan::AccessError::ReadOnly)
                                    .context("read_only"),
                            ));
                        }
                        check_fatal(&fatal, &progress)?;
                        let mut report = writes.get();
                        if report.operations >= 4096 {
                            return Err(Error::runtime(if simulate {
                                "Simulated write limit exceeded"
                            } else {
                                "Live write limit exceeded"
                            }));
                        }
                        let addr = memory
                            .allocate_memory(size, near)
                            .map_err(Error::external)?;
                        report.operations += 1;
                        names.borrow_mut().invalidate();
                        writes.set(report);
                        Ok(addr)
                    })?,
                )?;
                host.set(
                    "deAlloc",
                    scope.create_function(|_, (address, size): (u64, Option<usize>)| {
                        allow_mutation()?;
                        if !writable {
                            return Err(Error::external(
                                anyhow::Error::new(crate::scan::AccessError::ReadOnly)
                                    .context("read_only"),
                            ));
                        }
                        check_fatal(&fatal, &progress)?;
                        let mut report = writes.get();
                        if report.operations >= 4096 {
                            return Err(Error::runtime(if simulate {
                                "Simulated write limit exceeded"
                            } else {
                                "Live write limit exceeded"
                            }));
                        }
                        memory.free_memory(address, size).map_err(Error::external)?;
                        report.operations += 1;
                        names.borrow_mut().invalidate();
                        writes.set(report);
                        Ok(true)
                    })?,
                )?;
                if writable {
                    if simulate {
                        host.set("simulation", true)?;
                    }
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
                                let data =
                                    bindings::encode(binding, read_layout(&row)?, memory, at)
                                        .map_err(Error::external)?;
                                patch(at, &data)
                            },
                        )?,
                    )?;
                    // Validate every target against the same snapshot before any mutation.
                    host.set(
                        "writeRecord",
                        scope.create_function(
                            |_,
                             (rows, value, numerical, recursive): (
                                mlua::Table,
                                mlua::Value,
                                bool,
                                bool,
                            )| {
                                let input = encoding::input(value)?;
                                let mut batch = Vec::new();
                                let mut total = 0;
                                let mut ranges = std::collections::BTreeMap::new();
                                for pair in rows.sequence_values::<mlua::Table>() {
                                    let pair = pair?;
                                    let slot = pair.raw_get::<usize>(1)?;
                                    let row = pair.raw_get::<mlua::Table>(2)?;
                                    let at = resolve(OfflineTarget::Record(slot))?;
                                    let data = if let Some(bytes) =
                                        pair.raw_get::<Option<mlua::String>>(3)?
                                    {
                                        if pair.raw_get::<u64>(4)? != at {
                                            return Err(Error::runtime(
                                                "Custom target changed during conversion",
                                            ));
                                        }
                                        bytes.as_bytes().to_vec()
                                    } else {
                                        match encoding::encode(&row, memory, at, &input, numerical)
                                        {
                                            Ok(bytes) => bytes,
                                            Err(_) if recursive => continue,
                                            Err(error) => return Err(error),
                                        }
                                    };
                                    let end = at
                                        .checked_add(data.len() as u64)
                                        .ok_or_else(|| Error::runtime("Address overflow"))?;
                                    if ranges
                                        .range(..end)
                                        .next_back()
                                        .is_some_and(|(_, last)| *last > at)
                                        || !memory
                                            .can_write_span(at, data.len())
                                            .map_err(Error::external)?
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
                                        return Err(Error::runtime(if simulate {
                                            "Simulated write limit exceeded"
                                        } else {
                                            "Live write limit exceeded"
                                        }));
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
                            .read_bytes(at, count)
                            .map_err(Error::external)?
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
                            .read_bytes(at, count)
                            .map_err(Error::external)?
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
                        let Some(data) =
                            memory.read_available(at, limit).map_err(Error::external)?
                        else {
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
                            return packed.value(memory, at).map_err(Error::external);
                        }
                        let layout = read_layout(&row)?;
                        let state = offline.borrow();
                        let (watch, _) = self
                            .compile_watch(index, Some(&state), layout)
                            .map_err(Error::external)?;
                        memory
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
                    allow_mutation()?;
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
                    plan.bind(index, part, state)
                })?,
            )?;
            if let Some(memory) = &backend {
                host.set(
                    "assertAA",
                    scope.create_function(|_, (index, check): (usize, usize)| {
                        allow_mutation()?;
                        let check = plan.assertion(index, check, &mut offline.borrow_mut())?;
                        use crate::compat::plan::ImageAction;
                        if let ImageAction::Symbol(register, forward) = check.action {
                            let name = &check.expression.to_ascii_lowercase();
                            let value = if forward.is_some() {
                                forward
                            } else if register {
                                Some(resolve(OfflineTarget::Expression(name))?)
                            } else {
                                None
                            };
                            let state = &mut *offline.borrow_mut();
                            if let Some(at) = value {
                                // A forward label isn't visible to bind_at yet.
                                // Apply the same ownership check before export.
                                if state.symbols.contains_key(name)
                                    && state.exports.get(name) != Some(&index)
                                {
                                    return Err(Error::runtime(format!(
                                        "AA export conflicts with existing symbol '{}'",
                                        check.expression
                                    )));
                                }
                                if state.symbols.len() >= MAX_SYMBOLS
                                    && !state.symbols.contains_key(name)
                                {
                                    return Err(Error::runtime("Lua symbol limit exceeded"));
                                }
                                state.exports.insert(name.clone(), index);
                                state.symbols.insert(name.clone(), at);
                            } else if state.exports.get(name) == Some(&index) {
                                state.exports.remove(name);
                                state.symbols.remove(name);
                            } else {
                                return Err(Error::runtime(
                                    "AA symbol no longer owned by this record",
                                ));
                            }
                            names
                                .borrow_mut()
                                .register(name, value.map(|_| check.expression.clone()));
                            return Ok(());
                        }
                        let at = resolve(OfflineTarget::Expression(&check.expression))?;
                        let expected = match &check.action {
                            ImageAction::Verify(bytes) => bytes,
                            ImageAction::Symbol(..) => unreachable!(),
                            ImageAction::Store(_, data) => return patch(at, data),
                        };
                        let bytes = memory
                            .read_bytes(at, expected.len())
                            .map_err(Error::external)?
                            .ok_or_else(|| Error::runtime(format!("Missing bytes at {at:X}")))?;
                        if let Some(offset) = expected
                            .iter()
                            .zip(&bytes)
                            .position(|(&(value, mask), &byte)| byte & mask != value)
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
            *lua_env_slot.borrow_mut() = Some(env.clone());
            plan.install(&lua, &host, &env).map_err(Error::external)?;
            let hook_fatal = fatal.clone();
            let hook_progress = progress.clone();
            let budget = Cell::new(2000_u32);
            lua.set_hook(
                HookTriggers::new().every_nth_instruction(1000),
                move |_, _| {
                    budget.set(budget.get().saturating_sub(1));
                    if hook_fatal.borrow().is_none() {
                        if hook_progress.cancelled() {
                            *hook_fatal.borrow_mut() = Some(Fatal::WallTime);
                        } else if budget.get() == 0 {
                            *hook_fatal.borrow_mut() = Some(Fatal::InstructionLimit);
                        }
                    }
                    check_fatal(&hook_fatal, &hook_progress)?;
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
            check_fatal(&fatal, &progress)?;
            Ok(())
        });
        if let Some(memory) = &backend {
            memory.teardown_live();
        }
        if let Some(terminal) = fatal.borrow().clone() {
            return Err(terminal.into_anyhow());
        }
        if progress.cancelled() {
            anyhow::bail!("Lua wall time limit exceeded");
        }
        if let Err(err) = scope_result {
            if lua_error_is_read_only(&err) {
                return Err(anyhow::Error::new(crate::scan::AccessError::ReadOnly)
                    .context(format!("{err}")));
            }
            return Err(err.into());
        }
        let report = clock.take::<clock::Clock>()?.report;
        if let Some(result) = result {
            *result = backend.and_then(Backend::into_image);
        }
        Ok(Run {
            dependencies,
            virtual_ui,
            keyboard,
            chunks,
            timers: (report.elapsed_ms > 0).then_some(report),
            output,
            writes: writable.then(|| writes.get()),
            symbols: offline.into_inner().symbols,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_write_is_terminal_uncatchable_by_pcall_and_accounts_for_written_bytes() {
        let img = MemoryImage::parse(
            br#"{"pointer_size":8,"segments":[{"address":"1000","bytes":"00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00","protection":"W"}]}"#,
        )
        .unwrap();
        let table = Table::parse(
            r#"<CheatTable><LuaScript><![CDATA[
assert(writeInteger(0x1000, 42))
local ok, err = xpcall(function()
  return pcall(writeBytes, 0x1004, 1, 2, 3, 4, 5, 6, 7, 8)
end, function(e) return 'handled:' .. tostring(e) end)
print('swallowed', tostring(ok), tostring(err))
writeInteger(0x100C, 99)
]]></LuaScript></CheatTable>"#
                .into(),
        )
        .unwrap();
        let options: Session<'_> = Session {
            image: Some(&img),
            simulate: true,
            ..Default::default()
        };
        let progress = Rc::new(Progress::with_deadline(
            Instant::now() + Duration::from_secs(2),
        ));
        let offline_budget = Rc::new(RefCell::new(Budget::cancellable(&progress)));
        let live_budget = Rc::new(RefCell::new(crate::scan::LiveBudget::default()));
        let plan = program::Plan::prepare_with_context(
            &table,
            &options,
            &[],
            None,
            progress.clone(),
            offline_budget.clone(),
            live_budget,
        )
        .unwrap();
        let backend = Backend::image_with(&img, progress.clone(), offline_budget);
        backend.inject_partial_write(0x1004, 3);
        let clock = clock::Clock::new(0, &[]).unwrap();
        let err = table
            .execute_with_backend(
                plan,
                Some(backend),
                clock,
                true,
                false,
                None,
                None,
                Instant::now(),
                progress,
                None,
            )
            .unwrap_err();
        assert_eq!(
            err.downcast_ref::<crate::scan::AccessError>(),
            Some(&crate::scan::AccessError::PartialWrite {
                address: 0x1004,
                written: 3,
                total: 8,
            })
        );
        let msg = format!("{err:#}");
        assert!(
            msg.contains("Partial write at 1004: 3 of 8 bytes written"),
            "{msg}"
        );
        assert!(msg.contains("2 ops, 7 bytes"), "{msg}");
    }
}
