use super::{
    Block, Phase, Script, compile, compile_named, join_lua_blocks, leading_blocks,
    should_merge_shared, vm,
};
use crate::compat::{AaPatch, AaResult};
use crate::{
    Table,
    compat::identifier,
    record::{self, Packed, StringOptions},
    scan::{CaveOwner, DisplayMode, Kind, MemoryImage, Offline, OfflineTarget, Progress},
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
mod forms;
use backend::Backend;
pub use capability::Capability;
pub use forms::{Control, ControlKind, FormAction, FormEvent, FormHost};

mod clock;
mod custom_aa;
mod host;
mod lookup;
mod packed;
mod patterns;
mod persistent;
mod profile;
pub use profile::{LuaProfile, LuaProfiles, NativeApiProfile};
mod program;
mod selector;
pub use persistent::{
    FnUiBridge, LivePulseReport, LiveStepReport, PersistentLiveLua, UiAnswer, UiBridge,
    UiChannelBridge, UiPrompt, UiPromptReceiver, UiRequest, ui_channel,
};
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
    /// Stops the run when set, see [`Progress::cancel_flag`].
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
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
mod mono;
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
                host.set("setSpeed", stub.clone())?;
                host.set("getSpeed", stub.clone())?;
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
    Cancelled,
    PartialWrite {
        address: u64,
        written: usize,
        total: usize,
        detail: String,
    },
}

impl Fatal {
    fn stop_reason(progress: &Progress) -> Self {
        if progress.external_cancelled() || progress.deadline().is_none_or(|d| Instant::now() < d) {
            Self::Cancelled
        } else {
            Self::WallTime
        }
    }

    fn message(&self) -> &str {
        match self {
            Self::InstructionLimit => "Lua instruction limit exceeded",
            Self::WallTime => "Lua wall time limit exceeded",
            Self::Cancelled => "Lua execution cancelled",
            Self::PartialWrite { detail, .. } => detail,
        }
    }

    fn to_lua_error(&self) -> Error {
        Error::runtime(self.message().to_owned())
    }

    // Progress reports an expired deadline to a native callback as Cancelled.
    // Replace only that external cause, leaving Lua messages and frames intact.
    fn normalize_stop(&self, mut err: Error) -> Error {
        if !matches!(self, Self::WallTime | Self::Cancelled) {
            return err;
        }
        let mut cause = &mut err;
        while let Error::CallbackError { cause: inner, .. } = cause {
            cause = std::sync::Arc::make_mut(inner);
        }
        if let Error::ExternalError(external) = cause {
            let cancelled = crate::scan::AccessError::Cancelled;
            // Boxed anyhow errors may no longer downcast to the concrete variant.
            if external.downcast_ref::<crate::scan::AccessError>() == Some(&cancelled)
                || external.to_string() == cancelled.to_string()
            {
                *cause = self.to_lua_error();
            }
        }
        err
    }

    fn into_anyhow(self) -> anyhow::Error {
        match self {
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
            other => anyhow::anyhow!("{}", other.message()),
        }
    }
}

fn check_fatal(fatal: &RefCell<Option<Fatal>>, progress: &Progress) -> mlua::Result<()> {
    if let Some(f) = fatal.borrow().as_ref() {
        return Err(f.to_lua_error());
    }
    if progress.cancelled() {
        let f = Fatal::stop_reason(progress);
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
    /// Not zero while a script is prepared, which forbids side effects.
    depth: &'a Cell<usize>,
    owners: &'a RefCell<BTreeMap<String, mlua::Table>>,
    disable_info: Option<mlua::Table>,
    owner: CaveOwner,
    locals: BTreeMap<String, u64>,
    allocs: BTreeMap<String, (u64, usize)>,
    prepared: Option<PreparedSymbols>,
}

thread_local! {
    /// How many `luacall` lines are running inside one another.
    static LUA_CALLS: Cell<usize> = const { Cell::new(0) };
}
const MAX_LUA_CALLS: usize = 4;

/// Lifts the ban on side effects while a `luacall` runs, whose purpose they are.
struct LuaCallGuard<'a> {
    depth: &'a Cell<usize>,
    saved: usize,
}

impl<'a> LuaCallGuard<'a> {
    fn enter(depth: &'a Cell<usize>) -> Result<Self> {
        let calls = LUA_CALLS.get();
        anyhow::ensure!(calls < MAX_LUA_CALLS, "luacall nesting limit exceeded");
        LUA_CALLS.set(calls + 1);
        Ok(Self {
            depth,
            saved: depth.replace(0),
        })
    }
}

impl Drop for LuaCallGuard<'_> {
    fn drop(&mut self) {
        self.depth.set(self.saved);
        LUA_CALLS.set(LUA_CALLS.get().saturating_sub(1));
    }
}

struct PreparedSymbols {
    remove: std::collections::BTreeSet<String>,
    info: mlua::Table,
    published: bool,
    /// What the changed names stood for before, to undo a failed `luacall`.
    replaced: Vec<ReplacedSymbol>,
}

struct ReplacedSymbol {
    key: String,
    address: Option<u64>,
    owner: Option<mlua::Table>,
    spelling: Option<String>,
    export: Option<usize>,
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

    fn publish_into_state(&mut self, result: &AaResult) {
        let Some(prep) = self.prepared.as_mut() else {
            return;
        };
        if prep.published {
            return;
        }
        prep.published = true;
        let mut state = self.offline.borrow_mut();
        let mut names = self.names.borrow_mut();
        let mut owners = self.owners.borrow_mut();
        let remove = std::mem::take(&mut prep.remove);
        let changed: std::collections::BTreeSet<_> =
            remove.iter().chain(result.registered.keys()).collect();
        prep.replaced = changed
            .into_iter()
            .map(|key| ReplacedSymbol {
                key: key.clone(),
                address: state.symbols.get(key).copied(),
                owner: owners.get(key).cloned(),
                spelling: names.spelling(key),
                export: state.exports.get(key).copied(),
            })
            .collect();
        for key in remove {
            state.exports.remove(&key);
            owners.remove(&key);
            if state.symbols.remove(&key).is_some() {
                names.register(&key, None);
            }
        }
        for (key, addr) in &result.registered {
            state.symbols.insert(key.clone(), *addr);
            owners.insert(key.clone(), prep.info.clone());
            names.register(key, Some(result.spellings[key].clone()));
        }
    }

    fn publish(&mut self, result: AaResult) -> mlua::Table {
        // All fallible validation and Lua table construction precedes the writes.
        self.publish_into_state(&result);
        self.prepared.take().expect("preflighted AA batch").info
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
        self.memory.aob_scan_first_in(module, pattern)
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
            self.prepared = Some(PreparedSymbols {
                remove,
                info,
                published: false,
                replaced: Vec::new(),
            });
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
        self.memory.named_allocation(self.owner, &key)
    }

    fn shared_allocation(&self, name: &str) -> Option<(u64, usize)> {
        self.memory.shared_allocation(name)
    }

    fn all_named_allocations(&self) -> Vec<(String, u64, usize)> {
        if self.disable_info.is_some() {
            return self
                .allocs
                .iter()
                .filter(|&(name, &(addr, _))| {
                    self.memory.has_remote_allocation(addr)
                        && self
                            .memory
                            .shared_allocation(name)
                            .is_none_or(|(shared, _)| shared != addr)
                })
                .map(|(k, &(a, s))| (k.clone(), a, s))
                .collect();
        }
        self.memory.owned_allocations(self.owner)
    }

    fn record_hooks(&mut self, patches: &[crate::compat::AaPatch]) {
        if let Backend::Live { session, .. } = self.memory {
            session.record_hooks(self.owner, patches);
        }
    }

    fn forget_hooks(&mut self, patches: &[crate::compat::AaPatch]) {
        if let Backend::Live { session, .. } = self.memory {
            session.forget_hooks(self.owner, patches);
        }
    }

    fn hook_original(&self, address: u64) -> Option<Vec<u8>> {
        match self.memory {
            Backend::Live { session, .. } => session.hook_original(self.owner, address),
            _ => None,
        }
    }

    fn record_named_allocation(&mut self, name: &str, address: u64, size: usize) {
        self.memory
            .record_named_allocation(self.owner, name, address, size);
    }

    fn record_shared_allocation(&mut self, name: &str, address: u64, size: usize) {
        self.memory
            .record_named_allocation(CaveOwner::Shared, name, address, size);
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
        // Freeing the cave already dropped it from the session by address.
        removed_local
    }

    fn was_named_allocation_freed(&self, name: &str) -> bool {
        let key = name.to_ascii_lowercase();
        if let Some(&(addr, _)) = self.allocs.get(&key)
            && !self.memory.has_remote_allocation(addr)
        {
            return true;
        }
        self.memory.was_named_allocation_freed(self.owner, &key)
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

    fn restore_code_patches(
        &mut self,
        patches: &[crate::compat::AaPatch],
        guarded_ranges: &[(u64, u64)],
    ) -> Result<()> {
        if patches.is_empty() {
            return Ok(());
        }
        if !self.memory.has_code_patch_policy() {
            // `restore` takes the patch to undo, while these already undo one.
            for p in patches {
                self.restore(&AaPatch {
                    address: p.address,
                    original: p.bytes.clone(),
                    bytes: p.original.clone(),
                })?;
            }
            return Ok(());
        }
        let guarded: Vec<crate::scan::GuardedPatch> = patches
            .iter()
            .map(|p| crate::scan::GuardedPatch {
                address: p.address,
                expected: Some(p.original.clone()),
                bytes: p.bytes.clone(),
            })
            .collect();
        self.memory.guarded_code_patch(&guarded, guarded_ranges)?;
        self.names.borrow_mut().invalidate();
        Ok(())
    }

    fn publish_symbols(&mut self, result: &AaResult) {
        self.publish_into_state(result);
    }

    fn retract_symbols(&mut self) {
        let Some(prep) = self.prepared.take() else {
            return;
        };
        let mut state = self.offline.borrow_mut();
        let mut names = self.names.borrow_mut();
        let mut owners = self.owners.borrow_mut();
        for old in prep.replaced {
            // Leave a name alone that the command itself registered anew.
            let ours = owners.get(&old.key) == Some(&prep.info);
            if !ours && state.symbols.contains_key(&old.key) {
                continue;
            }
            match old.address {
                Some(address) => state.symbols.insert(old.key.clone(), address),
                None => state.symbols.remove(&old.key),
            };
            match old.owner {
                Some(owner) => owners.insert(old.key.clone(), owner),
                None => owners.remove(&old.key),
            };
            if let Some(index) = old.export {
                state.exports.insert(old.key.clone(), index);
            }
            names.register(&old.key, old.spelling);
        }
    }

    fn release(&mut self, address: u64, size: usize) -> Result<()> {
        if let Backend::Live {
            session, policy, ..
        } = self.memory
        {
            session.free_memory_with_policy(address, Some(size), *policy)?;
            self.names.borrow_mut().invalidate();
        }
        Ok(())
    }

    fn change_count(&self) -> usize {
        self.writes.get().operations
    }

    fn call_lua(&mut self, command: &str, line: usize, run: bool) -> Result<()> {
        self.check_progress()?;
        let block = Block {
            phase: Phase::Shared,
            first_line: line,
            source: command,
            closed_by_asm: false,
        };
        let func = compile(self.lua, block).map_err(|e| anyhow::anyhow!("{e}"))?;
        // A check must not have the effects of the command.
        if self.syntaxcheck || !run {
            return Ok(());
        }
        // The patches of the script would be refused too, but only later.
        if !self.writable {
            return Err(crate::scan::AccessError::ReadOnly.into());
        }
        anyhow::ensure!(
            func.set_environment(self.env.clone())
                .map_err(|e| anyhow::anyhow!("{e}"))?,
            "Missing Lua environment"
        );
        let guard = LuaCallGuard::enter(self.depth)?;
        let result = func.call::<mlua::MultiValue>(());
        drop(guard);
        self.check_progress()?;
        result.map(drop).map_err(|e| anyhow::anyhow!("{e}"))
    }

    fn start_thread(&mut self, address: u64) -> Result<()> {
        if !self.writable {
            return Err(crate::scan::AccessError::ReadOnly.into());
        }
        self.check_progress()?;
        let Backend::Live {
            session, policy, ..
        } = self.memory
        else {
            return Err(crate::scan::AccessError::Unsupported(
                "createThread requires a live game".into(),
            )
            .into());
        };
        session.start_thread_with_policy(address, *policy)?;
        let mut report = self.writes.get();
        report.operations += 1;
        self.writes.set(report);
        self.names.borrow_mut().invalidate();
        Ok(())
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

    fn expand_names(&mut self, line: &str) -> Result<String> {
        match self.memory {
            Backend::Live {
                session, policy, ..
            } if self.writable && !self.syntaxcheck => session.expand_mono_names(line, *policy),
            _ => Ok(line.to_owned()),
        }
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
            closed_by_asm: false,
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

struct RunGuard<'a>(&'a Cell<bool>);
impl Drop for RunGuard<'_> {
    fn drop(&mut self) {
        self.0.set(false);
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
        let progress = Rc::new(match &options.cancel {
            Some(cancel) => Progress::with_deadline_and_cancel(deadline, cancel.clone()),
            None => Progress::with_deadline(deadline),
        });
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
        let aa_runs = Cell::new(false);
        let aa_owners = RefCell::new(BTreeMap::new());
        let output = RefCell::new(Vec::new());
        let output_bytes = Cell::new(0usize);
        let copied = Cell::new(0usize);
        let mut keyboard = None;
        let memory_width = backend.as_ref().map(Backend::width).transpose()?;
        let lua_env_slot: RefCell<Option<mlua::Table>> = RefCell::new(None);
        let ctx = host::HostContext {
            table: self,
            backend: backend.as_ref(),
            offline: &offline,
            names: &names,
            writes: &writes,
            fatal: &fatal,
            progress: &progress,
            aa_depth: &aa_depth,
            aa_runs: &aa_runs,
            aa_owners: &aa_owners,
            stack: &stack,
            output: &output,
            output_bytes: &output_bytes,
            copied: &copied,
            lua_env_slot: &lua_env_slot,
            memory_width,
            writable,
            simulate,
            extended,
            run_start,
            sleep_stats: None,
        };

        let scope_result = lua.scope(|scope| {
            let host = lua.create_table()?;
            host::install_common_host(
                &profile::HostApi {
                    host: &host,
                    scope,
                    profile: None,
                },
                ctx,
            )?;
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
            if let Some(memory) = &backend
                && writable
            {
                let plan_ref = &plan;
                host.set(
                    "hotkeyValue",
                    scope.create_function(
                        move |_, (slot, index, row): (usize, usize, mlua::Table)| {
                            let binding = plan_ref.binding(self, slot, index)?;
                            let at = ctx.resolve(OfflineTarget::Record(slot))?;
                            let data = bindings::encode(binding, read_layout(&row)?, memory, at)
                                .map_err(Error::external)?;
                            ctx.patch(at, &data)
                        },
                    )?,
                )?;
            }
            host.set(
                "bind",
                scope.create_function(|_, (index, part): (usize, usize)| {
                    let state = &mut *offline.borrow_mut();
                    plan.bind(index, part, state)
                })?,
            )?;
            if let Some(memory) = &backend {
                let plan_ref = &plan;
                host.set(
                    "assertAA",
                    scope.create_function(move |_, (index, check): (usize, usize)| {
                        ctx.allow_mutation()?;
                        let check =
                            plan_ref.assertion(index, check, &mut ctx.offline.borrow_mut())?;
                        use crate::compat::plan::ImageAction;
                        if let ImageAction::Symbol(register, forward) = check.action {
                            let name = &check.expression.to_ascii_lowercase();
                            let value = if forward.is_some() {
                                forward
                            } else if register {
                                Some(ctx.resolve(OfflineTarget::Expression(name))?)
                            } else {
                                None
                            };
                            let state = &mut *ctx.offline.borrow_mut();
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
                            ctx.names
                                .borrow_mut()
                                .register(name, value.map(|_| check.expression.clone()));
                            return Ok(());
                        }
                        let at = ctx.resolve(OfflineTarget::Expression(&check.expression))?;
                        let expected = match &check.action {
                            ImageAction::Verify(bytes) => bytes,
                            ImageAction::Symbol(..) => unreachable!(),
                            ImageAction::Store(_, data) => return ctx.patch(at, data),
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
            let budget = Cell::new(persistent::HOOK_BUDGET);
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
            output: output.into_inner(),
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
