//! Unified memory backend for Lua 5.3 runs: either an offline `MemoryImage`
//! snapshot or an explicitly attached live `scan::Session`.
use super::search::ScanHits;
use crate::{
    Table,
    scan::{
        AccessError, CaveOwner, LiveBudget, MemoryImage, Offline, OfflineTarget, Progress, Request,
        Session as LiveSession, Watch, offline::Budget, protect_from_flags,
    },
};
use anyhow::{Context, Result, ensure};
use mlua::{Error, Lua};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

#[derive(Default)]
pub(super) struct BreakpointState {
    specs: Vec<crate::scan::WatchSpec>,
    watcher: Option<crate::scan::AccessWatcher>,
    /// Hits accumulated before a re-arm (add/remove), keyed by
    /// `(spec_address, rip)` so counts survive slot index shifts.
    archived_hits: BTreeMap<(u64, u64), crate::scan::WatchHitEntry>,
    archived_totals: BTreeMap<u64, u64>,
    archived_truncated: bool,
}

impl BreakpointState {
    fn find_slot(&self, address: u64) -> Option<usize> {
        self.specs
            .iter()
            .position(|s| s.address == address)
            .or_else(|| {
                self.specs.iter().position(|s| {
                    address >= s.address && address < s.address.saturating_add(u64::from(s.size))
                })
            })
    }

    fn archive_snapshot(
        &mut self,
        old_specs: &[crate::scan::WatchSpec],
        snap: crate::scan::WatchReport,
        skip_address: Option<u64>,
    ) {
        if snap.truncated {
            self.archived_truncated = true;
        }
        for hit in snap.hits {
            let Some(spec) = old_specs.get(usize::from(hit.slot)) else {
                continue;
            };
            if skip_address == Some(spec.address) {
                continue;
            }
            let total = self.archived_totals.entry(spec.address).or_insert(0);
            *total = total.saturating_add(hit.count);
            let key = (spec.address, hit.rip);
            if let Some(entry) = self.archived_hits.get_mut(&key) {
                entry.count = entry.count.saturating_add(hit.count);
                entry.last_tid = hit.last_tid;
                entry.registers = hit.registers;
                entry.instruction_address = hit.instruction_address;
                entry.instruction = hit.instruction;
                entry.module_offset = hit.module_offset;
            } else {
                self.archived_hits.insert(key, hit);
            }
        }
    }

    fn purge_address(&mut self, address: u64) {
        self.archived_hits
            .retain(|&(spec_addr, _), _| spec_addr != address);
        self.archived_totals.remove(&address);
    }

    fn clear(&mut self) {
        if let Some(mut active) = self.watcher.take() {
            let _ = active.stop();
        }
        self.specs.clear();
        self.archived_hits.clear();
        self.archived_totals.clear();
        self.archived_truncated = false;
    }
}

pub(super) enum Backend<'a> {
    Image {
        image: RefCell<Cow<'a, MemoryImage>>,
        progress: Rc<Progress>,
        budget: Rc<RefCell<Budget>>,
        paused: Cell<bool>,
        #[cfg(test)]
        partial_write_fault: std::cell::Cell<Option<(u64, usize)>>,
    },
    Live {
        session: &'a LiveSession,
        policy: crate::scan::WritePolicy,
        progress: Rc<Progress>,
        budget: Rc<RefCell<LiveBudget>>,
        paused_by_lua: Cell<bool>,
        breakpoints: RefCell<BreakpointState>,
    },
}

impl Drop for Backend<'_> {
    fn drop(&mut self) {
        self.teardown_live();
    }
}

impl<'a> Backend<'a> {
    #[cfg(test)]
    pub(super) fn image(image: &'a MemoryImage) -> Self {
        let progress = Rc::new(Progress::default());
        let budget = Rc::new(RefCell::new(Budget::cancellable(&progress)));
        Self::image_with(image, progress, budget)
    }

    pub(super) fn image_with(
        image: &'a MemoryImage,
        progress: Rc<Progress>,
        budget: Rc<RefCell<Budget>>,
    ) -> Self {
        Self::Image {
            image: RefCell::new(Cow::Borrowed(image)),
            progress,
            budget,
            paused: Cell::new(false),
            #[cfg(test)]
            partial_write_fault: std::cell::Cell::new(None),
        }
    }

    pub(super) fn live_with_policy(
        session: &'a LiveSession,
        progress: Rc<Progress>,
        budget: Rc<RefCell<LiveBudget>>,
        policy: crate::scan::WritePolicy,
    ) -> Self {
        Self::Live {
            session,
            policy,
            progress,
            budget,
            paused_by_lua: Cell::new(false),
            breakpoints: RefCell::new(BreakpointState::default()),
        }
    }

    /// Unconditionally detach any active Lua hardware watchpoints and resume
    /// any process paused by Lua so errors or timeouts never leak state.
    pub(super) fn teardown_live(&self) {
        if let Self::Live {
            session,
            paused_by_lua,
            breakpoints,
            ..
        } = self
        {
            breakpoints.borrow_mut().clear();
            if paused_by_lua.replace(false) {
                let _ = session.unpause();
            }
        }
    }

    /// Resume the live target if Lua previously paused it, without detaching
    /// active hardware watchpoints (used to recover after a script/timer error).
    pub(super) fn resume_if_paused(&self) {
        if let Self::Live {
            session,
            paused_by_lua,
            ..
        } = self
            && paused_by_lua.replace(false)
        {
            let _ = session.unpause();
        }
    }

    #[cfg(test)]
    pub(super) fn inject_partial_write(&self, address: u64, written: usize) {
        if let Self::Image {
            partial_write_fault,
            ..
        } = self
        {
            partial_write_fault.set(Some((address, written)));
        }
    }

    pub(super) fn pid(&self) -> u32 {
        match self {
            Self::Image { .. } => 0,
            Self::Live { session, .. } => session.process().pid,
        }
    }

    pub(super) fn process_name(&self) -> Option<&str> {
        match self {
            Self::Image { .. } => None,
            Self::Live { session, .. } => Some(session.process().name.as_str()),
        }
    }

    pub(super) fn is_live(&self) -> bool {
        matches!(self, Self::Live { .. })
    }

    pub(super) fn is_writable(&self, simulate: bool) -> bool {
        match self {
            Self::Image { .. } => simulate,
            Self::Live { session, .. } => session.is_writable(),
        }
    }

    pub(super) fn width(&self) -> Result<usize> {
        match self {
            Self::Image { image, .. } => Ok(image.borrow().width),
            Self::Live {
                session, progress, ..
            } => {
                progress.check()?;
                session.pointer_width()
            }
        }
    }

    /// Read bytes, returning `Ok(None)` when the address is unmapped while
    /// propagating fatal process errors (`Closed`, `Replaced`, `Denied`, `Cancelled`).
    pub(super) fn read_bytes(&self, at: u64, count: usize) -> Result<Option<Vec<u8>>> {
        match self {
            Self::Image {
                image, progress, ..
            } => {
                progress.check()?;
                Ok(image.borrow().bytes(at, count).map(<[u8]>::to_vec))
            }
            Self::Live {
                session, progress, ..
            } => {
                progress.check()?;
                let res = match session.read_bytes(at, count) {
                    Ok(bytes) => Ok(Some(bytes)),
                    Err(err)
                        if matches!(
                            err.downcast_ref::<AccessError>(),
                            Some(AccessError::Missing(_))
                        ) =>
                    {
                        Ok(None)
                    }
                    Err(err) => Err(err),
                };
                progress.check()?;
                res
            }
        }
    }

    /// Read an exact byte span or fail when missing.
    pub(super) fn read_bytes_required(&self, at: u64, count: usize) -> Result<Vec<u8>> {
        match self {
            Self::Image {
                image, progress, ..
            } => {
                progress.check()?;
                image
                    .borrow()
                    .bytes(at, count)
                    .map(<[u8]>::to_vec)
                    .with_context(|| format!("Missing image bytes at {at:X}"))
            }
            Self::Live {
                session, progress, ..
            } => {
                progress.check()?;
                let bytes = session.read_bytes(at, count)?;
                progress.check()?;
                Ok(bytes)
            }
        }
    }

    pub(super) fn read_available(&self, at: u64, limit: usize) -> Result<Option<Vec<u8>>> {
        match self {
            Self::Image {
                image, progress, ..
            } => {
                progress.check()?;
                Ok(image
                    .borrow()
                    .available(at)
                    .map(|data| data[..limit.min(data.len())].to_vec()))
            }
            Self::Live {
                session, progress, ..
            } => {
                progress.check()?;
                let res = match session.read_available(at, limit) {
                    Ok(bytes) => Ok(bytes),
                    Err(err)
                        if matches!(
                            err.downcast_ref::<AccessError>(),
                            Some(AccessError::Missing(_))
                        ) =>
                    {
                        Ok(None)
                    }
                    Err(err) => Err(err),
                };
                progress.check()?;
                res
            }
        }
    }

    pub(super) fn can_write_span(&self, at: u64, count: usize) -> Result<bool> {
        match self {
            Self::Image {
                image, progress, ..
            } => {
                progress.check()?;
                Ok(image.borrow().bytes(at, count).is_some())
            }
            Self::Live {
                session,
                policy,
                progress,
                ..
            } => {
                progress.check()?;
                session.can_write_span_with_policy(at, count, *policy)
            }
        }
    }

    /// Undo only bytes committed by the current batch, even on cancellation.
    /// A concurrent change is reported instead of being overwritten.
    pub(super) fn restore(&self, patch: &crate::compat::AaPatch) -> Result<()> {
        match self {
            Self::Image { image, .. } => {
                let mut image = image.borrow_mut();
                ensure!(
                    image.bytes(patch.address, patch.bytes.len()) == Some(patch.bytes.as_slice()),
                    "Image changed before rollback"
                );
                image.to_mut().replace(patch.address, &patch.original)
            }
            Self::Live {
                session, policy, ..
            } => {
                ensure!(
                    session.write_bytes_if_unchanged_with_policy(
                        patch.address,
                        &patch.bytes,
                        &patch.original,
                        *policy,
                    )?,
                    "Data changed before rollback"
                );
                Ok(())
            }
        }
    }

    pub(super) fn write_bytes(&self, at: u64, data: &[u8]) -> Result<()> {
        match self {
            Self::Image {
                image,
                progress,
                #[cfg(test)]
                partial_write_fault,
                ..
            } => {
                progress.check()?;
                #[cfg(test)]
                if let Some((fault_at, written)) = partial_write_fault.get()
                    && fault_at == at
                    && written < data.len()
                {
                    partial_write_fault.set(None);
                    if written > 0 {
                        image.borrow_mut().to_mut().replace(at, &data[..written])?;
                    }
                    return Err(anyhow::anyhow!(
                        "Simulated write failure at {:X}",
                        at + written as u64
                    )
                    .context(AccessError::PartialWrite {
                        address: at,
                        written,
                        total: data.len(),
                    }));
                }
                image.borrow_mut().to_mut().replace(at, data)
            }
            Self::Live {
                session,
                policy,
                progress,
                ..
            } => {
                progress.check()?;
                session.write_bytes_with_policy(at, data, *policy)
            }
        }
    }

    pub(super) fn resolve(
        &self,
        table: &Table,
        target: OfflineTarget<'_>,
        offline: &Offline,
    ) -> Result<u64> {
        match self {
            Self::Image {
                image, progress, ..
            } => {
                progress.check()?;
                table.offline_address(target, offline, Some(&image.borrow()))
            }
            Self::Live {
                session,
                progress,
                policy,
                ..
            } => {
                progress.check()?;
                let mut res = table.live_address(target, offline, session);
                // Only after `LaunchMonoDataCollector`, as in Cheat Engine.
                if res.is_err()
                    && let OfflineTarget::Expression(text) = target
                    && text.contains(':')
                    && session.mono_connected()
                {
                    let text = session.expand_mono_names(text, *policy)?;
                    res = table.live_address(OfflineTarget::Expression(&text), offline, session);
                }
                progress.check()?;
                res
            }
        }
    }

    pub(super) fn value(
        &self,
        watch: &Watch,
        symbols: &BTreeMap<String, u64>,
    ) -> Result<(String, Option<String>)> {
        match self {
            Self::Image {
                image, progress, ..
            } => {
                progress.check()?;
                image.borrow().value(watch, symbols)
            }
            Self::Live {
                session, progress, ..
            } => {
                progress.check()?;
                let res = session.live_value(watch, symbols);
                progress.check()?;
                res
            }
        }
    }

    pub(super) fn modules(&self, lua: &Lua) -> mlua::Result<mlua::Table> {
        match self {
            Self::Image {
                image, progress, ..
            } => {
                progress.check().map_err(Error::external)?;
                super::lookup::modules(lua, &image.borrow())
            }
            Self::Live {
                session, progress, ..
            } => {
                progress.check().map_err(Error::external)?;
                let default_width = session.pointer_width().unwrap_or(size_of::<usize>());
                let modules = session.modules().map_err(Error::external)?;
                let list = lua.create_table_with_capacity(modules.len(), 0)?;
                for m in &modules {
                    let row = lua.create_table()?;
                    row.set("Name", m.name.as_str())?;
                    row.set("Address", m.base)?;
                    row.set("Is64Bit", m.pointer_width.unwrap_or(default_width) == 8)?;
                    row.set("PathToFile", mlua::Value::Nil)?;
                    row.set("Size", m.size)?;
                    list.push(row)?;
                }
                progress.check().map_err(Error::external)?;
                Ok(list)
            }
        }
    }

    pub(super) fn region(&self, lua: &Lua, at: u64) -> mlua::Result<Option<mlua::Table>> {
        match self {
            Self::Image {
                image, progress, ..
            } => {
                progress.check().map_err(Error::external)?;
                super::lookup::region(lua, &image.borrow(), at)
            }
            Self::Live {
                session, progress, ..
            } => {
                progress.check().map_err(Error::external)?;
                let Some((base, size, flags, kind)) =
                    session.region_at(at).map_err(Error::external)?
                else {
                    return Ok(None);
                };
                let row = lua.create_table()?;
                row.set("BaseAddress", base)?;
                row.set("RegionSize", size)?;
                row.set("Protect", protect_from_flags(flags))?;
                row.set("Type", kind)?;
                Ok(Some(row))
            }
        }
    }

    pub(super) fn module_at(&self, at: u64) -> Result<Option<(String, u64)>> {
        match self {
            Self::Image {
                image, progress, ..
            } => {
                progress.check()?;
                Ok(image
                    .borrow()
                    .module_at(at)
                    .map(|m| (m.name.clone(), m.base)))
            }
            Self::Live {
                session, progress, ..
            } => {
                progress.check()?;
                let modules = session.modules()?;
                let end = modules.partition_point(|m| m.base <= at);
                Ok(modules[..end]
                    .iter()
                    .rev()
                    .find(|m| at == m.base || (at >= m.base && at - m.base < m.size))
                    .map(|m| (m.name.clone(), m.base)))
            }
        }
    }

    pub(super) fn in_module(&self, at: u64) -> Result<bool> {
        Ok(self.module_at(at)?.is_some())
    }

    pub(super) fn module_size(&self, name: &str) -> Result<Option<u64>> {
        match self {
            Self::Image {
                image, progress, ..
            } => {
                progress.check()?;
                Ok(image.borrow().module_size(name))
            }
            Self::Live {
                session, progress, ..
            } => {
                progress.check()?;
                let wanted = name.trim();
                let mut matches = session
                    .modules()?
                    .into_iter()
                    .filter(|m| m.name.eq_ignore_ascii_case(wanted));
                let Some(first) = matches.next() else {
                    return Ok(None);
                };
                if matches.next().is_some() {
                    return Ok(None);
                }
                Ok(Some(first.size))
            }
        }
    }

    pub(super) fn scan(&self, request: Request, previous: Option<&ScanHits>) -> Result<ScanHits> {
        match self {
            Self::Image {
                image,
                progress,
                budget,
                ..
            } => {
                progress.check()?;
                let prev = match previous {
                    None => None,
                    Some(ScanHits::Offline(r)) => Some(r),
                    Some(ScanHits::Live(_)) => anyhow::bail!("Mismatched scan backend"),
                };
                let hits = image
                    .borrow()
                    .search(request, prev, &mut budget.borrow_mut())?;
                progress.check()?;
                Ok(ScanHits::Offline(hits))
            }
            Self::Live {
                session,
                progress,
                budget,
                ..
            } => {
                progress.check()?;
                budget.borrow_mut().charge_run()?;
                let remaining = budget.borrow().remaining_bytes();
                let prev = match previous {
                    None => None,
                    Some(ScanHits::Live(m)) => Some(m),
                    Some(ScanHits::Offline(_)) => anyhow::bail!("Mismatched scan backend"),
                };
                let matches =
                    progress.search(|| session.query_capped(request, prev, progress, remaining))?;
                budget
                    .borrow_mut()
                    .charge_retained(matches.retained_bytes())?;
                progress.check()?;
                Ok(ScanHits::Live(matches))
            }
        }
    }

    pub(super) fn aob_unique(&self, request: Request) -> Result<Option<u64>> {
        match self {
            Self::Image {
                image,
                progress,
                budget,
                ..
            } => {
                progress.check()?;
                let hits = image.borrow().search_limited(
                    request,
                    None,
                    Some(2),
                    &mut budget.borrow_mut(),
                )?;
                progress.check()?;
                Ok((hits.addresses.len() == 1).then(|| hits.addresses[0]))
            }
            Self::Live {
                session,
                progress,
                budget,
                ..
            } => {
                progress.check()?;
                budget.borrow_mut().charge_run()?;
                let found =
                    progress.search(|| session.aob_scan_unique_request(request, progress))?;
                progress.check()?;
                Ok(found)
            }
        }
    }

    pub(super) fn aob_module(
        &self,
        module: &str,
        pattern: &str,
        protection: &str,
    ) -> Result<ScanHits> {
        match self {
            Self::Image {
                image,
                progress,
                budget,
                ..
            } => {
                progress.check()?;
                let info = image.borrow().module(module)?;
                ensure!(info.size > 0, "Module ‘{}’ has no declared size", info.name);
                let end = info
                    .base
                    .checked_add(info.size)
                    .context("Module address range overflow")?;
                let request = Request {
                    option: 1,
                    vartype: 8,
                    low: pattern.to_owned(),
                    range: info.base..end,
                    flags: protection.to_owned(),
                    ..Default::default()
                };
                let hits = image
                    .borrow()
                    .search(request, None, &mut budget.borrow_mut())?;
                progress.check()?;
                Ok(ScanHits::Offline(hits))
            }
            Self::Live {
                session,
                progress,
                budget,
                ..
            } => {
                progress.check()?;
                budget.borrow_mut().charge_run()?;
                let remaining = budget.borrow().remaining_bytes();
                let matches = progress.search(|| {
                    session.aob_scan_module_capped(module, pattern, protection, progress, remaining)
                })?;
                budget
                    .borrow_mut()
                    .charge_retained(matches.retained_bytes())?;
                progress.check()?;
                Ok(ScanHits::Live(matches))
            }
        }
    }

    pub(super) fn aob_module_unique(
        &self,
        module: &str,
        pattern: &str,
        protection: &str,
    ) -> Result<Option<u64>> {
        match self {
            Self::Image {
                image,
                progress,
                budget,
                ..
            } => {
                progress.check()?;
                let info = image.borrow().module(module)?;
                ensure!(info.size > 0, "Module ‘{}’ has no declared size", info.name);
                let end = info
                    .base
                    .checked_add(info.size)
                    .context("Module address range overflow")?;
                let request = Request {
                    option: 1,
                    vartype: 8,
                    low: pattern.to_owned(),
                    range: info.base..end,
                    flags: protection.to_owned(),
                    ..Default::default()
                };
                let hits = image.borrow().search_limited(
                    request,
                    None,
                    Some(2),
                    &mut budget.borrow_mut(),
                )?;
                progress.check()?;
                Ok((hits.addresses.len() == 1).then(|| hits.addresses[0]))
            }
            Self::Live {
                session,
                progress,
                budget,
                ..
            } => {
                progress.check()?;
                budget.borrow_mut().charge_run()?;
                let found = progress.search(|| {
                    session.aob_scan_module_unique(module, pattern, protection, progress)
                })?;
                progress.check()?;
                Ok(found)
            }
        }
    }

    pub(super) fn hit_value(&self, hits: &ScanHits, index: usize) -> Result<String> {
        match (self, hits) {
            (
                Self::Image {
                    image, progress, ..
                },
                ScanHits::Offline(results),
            ) => {
                progress.check()?;
                results.value(&image.borrow(), index)
            }
            (
                Self::Live {
                    session, progress, ..
                },
                ScanHits::Live(matches),
            ) => {
                progress.check()?;
                let val = matches.value_live(session, index)?;
                progress.check()?;
                Ok(val)
            }
            _ => anyhow::bail!("Mismatched scan backend"),
        }
    }

    pub(super) fn instruction_size(&self, at: u64) -> Result<usize> {
        match self {
            Self::Image {
                image, progress, ..
            } => {
                progress.check()?;
                image.borrow().instruction_size(at)
            }
            Self::Live {
                session, progress, ..
            } => {
                progress.check()?;
                let size = session.instruction_size(at)?;
                progress.check()?;
                Ok(size)
            }
        }
    }

    pub(super) fn disassemble_one(&self, at: u64) -> Result<String> {
        let insns = match self {
            Self::Image {
                image, progress, ..
            } => {
                progress.check()?;
                image.borrow().disassemble(at, 1)?
            }
            Self::Live {
                session, progress, ..
            } => {
                progress.check()?;
                let rows = session.disassemble(at, 1)?;
                progress.check()?;
                rows
            }
        };
        let insn = insns
            .first()
            .with_context(|| format!("Truncated instruction at {at:X}"))?;
        ensure!(insn.valid, "Invalid instruction at {at:X}");
        Ok(crate::scan::format_ce_disassembly(insn))
    }

    pub(super) fn module_base(&self, name: &str) -> Result<u64> {
        match self {
            Self::Image {
                image, progress, ..
            } => {
                progress.check()?;
                Ok(image.borrow().module(name)?.base)
            }
            Self::Live {
                session, progress, ..
            } => {
                progress.check()?;
                let base = session.module(name)?.base;
                progress.check()?;
                Ok(base)
            }
        }
    }

    pub(super) fn aob_scan_first_in(&self, module: Option<&str>, pattern: &str) -> Result<u64> {
        let found = match self {
            Self::Image {
                image,
                progress,
                budget,
                ..
            } => {
                progress.check()?;
                let range = match module {
                    Some(m) => {
                        let info = image.borrow().module(m)?;
                        ensure!(info.size > 0, "Module ‘{}’ has no declared size", info.name);
                        let end = info
                            .base
                            .checked_add(info.size)
                            .context("Module address range overflow")?;
                        info.base..end
                    }
                    None => 0..u64::MAX,
                };
                let request = Request {
                    option: 1,
                    vartype: 8,
                    low: pattern.to_owned(),
                    range,
                    ..Default::default()
                };
                let hits = image.borrow().search_limited(
                    request,
                    None,
                    Some(1),
                    &mut budget.borrow_mut(),
                )?;
                progress.check()?;
                hits.addresses.first().copied()
            }
            Self::Live {
                session,
                progress,
                budget,
                ..
            } => {
                progress.check()?;
                budget.borrow_mut().charge_run()?;
                let found = progress.search(|| match module {
                    Some(m) => session.aob_scan_module_first(m, pattern, "", progress),
                    None => session.aob_scan_first(pattern, 0..u64::MAX, "", progress),
                })?;
                progress.check()?;
                found
            }
        };
        found.context("AOB pattern not found")
    }

    pub(super) fn into_image(mut self) -> Option<MemoryImage> {
        match &mut self {
            Self::Image { image, .. } => Some(image.borrow().as_ref().clone()),
            Self::Live { .. } => None,
        }
    }

    pub(super) fn has_code_patch_policy(&self) -> bool {
        matches!(
            self,
            Self::Live { policy, .. } if *policy == crate::scan::WritePolicy::CodePatch
        )
    }

    pub(super) fn check_remote_alloc(&self) -> Result<()> {
        match self {
            Self::Image { .. } => Err(AccessError::Unsupported(
                "Remote memory allocation requires a live Linux session (not supported on offline images)"
                    .into(),
            )
            .into()),
            Self::Live { policy, .. } => {
                ensure!(
                    *policy == crate::scan::WritePolicy::CodePatch,
                    "Remote memory and code-cave patching require WritePolicy::CodePatch opt-in"
                );
                Ok(())
            }
        }
    }

    pub(super) fn speed(&self) -> Result<f64> {
        match self {
            Self::Image { .. } => Ok(1.),
            Self::Live { session, .. } => session.speed(),
        }
    }

    pub(super) fn set_speed(&self, speed: f64) -> Result<()> {
        match self {
            Self::Image { .. } => Err(AccessError::Unsupported(
                "Speedhack requires a live session (not supported on offline images)".into(),
            )
            .into()),
            Self::Live {
                session,
                policy,
                progress,
                ..
            } => {
                progress.check()?;
                session.set_speed_with_policy(speed, *policy)
            }
        }
    }

    pub(super) fn allocate_memory(&self, size: usize, near: Option<u64>) -> Result<u64> {
        match self {
            Self::Image { .. } => Err(AccessError::Unsupported(
                "Remote memory allocation requires a live Linux session (not supported on offline images)"
                    .into(),
            )
            .into()),
            Self::Live {
                session,
                policy,
                progress,
                ..
            } => {
                progress.check()?;
                let addr = session.allocate_memory_with_policy(
                    size,
                    near,
                    crate::scan::RemoteProt::ReadWriteExec,
                    *policy,
                )?;
                progress.check()?;
                Ok(addr)
            }
        }
    }

    pub(super) fn free_memory(&self, address: u64, size: Option<usize>) -> Result<()> {
        match self {
            Self::Image { .. } => Err(AccessError::Unsupported(
                "Remote memory deallocation requires a live Linux session (not supported on offline images)"
                    .into(),
            )
            .into()),
            Self::Live {
                session,
                policy,
                progress,
                ..
            } => {
                progress.check()?;
                session.free_memory_with_policy(address, size, *policy)?;
                progress.check()?;
                Ok(())
            }
        }
    }

    pub(super) fn has_remote_allocation(&self, address: u64) -> bool {
        match self {
            Self::Image { .. } => false,
            Self::Live { session, .. } => session.has_remote_allocation(address),
        }
    }

    fn session(&self) -> Option<&crate::scan::Session> {
        match self {
            Self::Image { .. } => None,
            Self::Live { session, .. } => Some(session),
        }
    }

    pub(super) fn named_allocation(&self, owner: CaveOwner, name: &str) -> Option<(u64, usize)> {
        let found = self.session()?.owned_allocation(owner, name)?;
        Some((found.address, found.size))
    }

    pub(super) fn shared_allocation(&self, name: &str) -> Option<(u64, usize)> {
        let found = self.session()?.shared_allocation(name)?;
        Some((found.address, found.size))
    }

    pub(super) fn owned_allocations(&self, owner: CaveOwner) -> Vec<(String, u64, usize)> {
        self.session().map_or_else(Vec::new, |session| {
            session
                .owned_allocations(owner)
                .into_iter()
                .map(|(k, a)| (k, a.address, a.size))
                .collect()
        })
    }

    pub(super) fn record_named_allocation(
        &self,
        owner: CaveOwner,
        name: &str,
        address: u64,
        size: usize,
    ) {
        if let Some(session) = self.session() {
            session.record_named_allocation(owner, name, address, size);
        }
    }

    pub(super) fn was_named_allocation_freed(&self, owner: CaveOwner, name: &str) -> bool {
        self.session()
            .is_some_and(|session| session.was_named_allocation_freed(owner, name))
    }

    pub(super) fn guarded_code_patch(
        &self,
        patches: &[crate::scan::GuardedPatch],
        guarded_ranges: &[(u64, u64)],
    ) -> Result<()> {
        match self {
            Self::Image { .. } => Err(AccessError::Unsupported(
                "RIP-guarded code patching requires a live Linux session".into(),
            )
            .into()),
            Self::Live {
                session,
                policy,
                progress,
                ..
            } => {
                progress.check()?;
                session.guarded_code_patch_with_policy(patches, guarded_ranges, *policy)?;
                progress.check()?;
                Ok(())
            }
        }
    }

    pub(super) fn previous_opcode(&self, at: u64) -> Result<u64> {
        match self {
            Self::Image {
                image, progress, ..
            } => {
                progress.check()?;
                image.borrow().previous_opcode(at)
            }
            Self::Live {
                session, progress, ..
            } => {
                progress.check()?;
                let prev = session.previous_opcode(at)?;
                progress.check()?;
                Ok(prev)
            }
        }
    }

    pub(super) fn patch_code(
        &self,
        address: u64,
        expected: &[u8],
        replacement: &[u8],
        guarded_ranges: &[(u64, u64)],
    ) -> Result<()> {
        ensure!(
            !expected.is_empty() && expected.len() <= 256 && expected.len() == replacement.len(),
            "patchCode requires equal hex byte strings in 1..256 bytes"
        );
        match self {
            Self::Image {
                image, progress, ..
            } => {
                progress.check()?;
                let mut img = image.borrow_mut();
                let actual = img
                    .bytes(address, expected.len())
                    .ok_or(AccessError::Missing(address))?;
                ensure!(actual == expected, AccessError::StaleBytes);
                img.to_mut().replace(address, replacement)
            }
            Self::Live {
                session,
                policy,
                progress,
                ..
            } => {
                progress.check()?;
                let patch = crate::scan::GuardedPatch {
                    address,
                    expected: Some(expected.to_vec()),
                    bytes: replacement.to_vec(),
                };
                session.guarded_code_patch_with_policy(&[patch], guarded_ranges, *policy)?;
                progress.check()?;
                Ok(())
            }
        }
    }

    pub(super) fn compare_exchange_u32(
        &self,
        address: u64,
        expected: u32,
        desired: u32,
    ) -> Result<bool> {
        let exp = expected.to_le_bytes();
        let des = desired.to_le_bytes();
        match self {
            Self::Image {
                image, progress, ..
            } => {
                progress.check()?;
                let mut img = image.borrow_mut();
                let actual = img.bytes(address, 4).ok_or(AccessError::Missing(address))?;
                if actual != exp {
                    return Ok(false);
                }
                img.to_mut().replace(address, &des)?;
                Ok(true)
            }
            Self::Live {
                session,
                policy,
                progress,
                ..
            } => {
                progress.check()?;
                let swapped =
                    session.write_bytes_if_unchanged_with_policy(address, &exp, &des, *policy)?;
                progress.check()?;
                Ok(swapped)
            }
        }
    }

    pub(super) fn full_access(&self, address: u64, size: usize) -> Result<()> {
        ensure!(address != 0, "fullAccess address must be non-zero");
        ensure!(
            (1..=crate::scan::MAX_REMOTE_SIZE).contains(&size),
            "fullAccess size must be 1–{} bytes",
            crate::scan::MAX_REMOTE_SIZE
        );
        let end = address
            .checked_add(size as u64)
            .context("Address overflow")?;
        let aligned_start = address & !0xFFF;
        let aligned_end = end.checked_add(0xFFF).context("Address overflow")? & !0xFFF;
        let aligned_size =
            usize::try_from(aligned_end - aligned_start).context("fullAccess size overflow")?;
        ensure!(
            aligned_start != 0 && (1..=crate::scan::MAX_REMOTE_SIZE).contains(&aligned_size),
            "Page-aligned fullAccess size must be 1–{} bytes",
            crate::scan::MAX_REMOTE_SIZE
        );
        match self {
            Self::Image {
                image, progress, ..
            } => {
                progress.check()?;
                ensure!(
                    image.borrow().bytes(address, size).is_some(),
                    AccessError::Missing(address)
                );
                Ok(())
            }
            Self::Live {
                session,
                policy,
                progress,
                ..
            } => {
                progress.check()?;
                session.protect_memory_with_policy(
                    aligned_start,
                    aligned_size,
                    crate::scan::RemoteProt::ReadWriteExec,
                    *policy,
                )?;
                progress.check()?;
                Ok(())
            }
        }
    }

    pub(super) fn pause(&self) -> Result<()> {
        match self {
            Self::Image {
                paused, progress, ..
            } => {
                progress.check()?;
                paused.set(true);
                Ok(())
            }
            Self::Live {
                session,
                paused_by_lua,
                progress,
                ..
            } => {
                progress.check()?;
                session.pause()?;
                paused_by_lua.set(true);
                progress.check()?;
                Ok(())
            }
        }
    }

    pub(super) fn unpause(&self) -> Result<()> {
        match self {
            Self::Image {
                paused, progress, ..
            } => {
                progress.check()?;
                paused.set(false);
                Ok(())
            }
            Self::Live {
                session,
                paused_by_lua,
                progress,
                ..
            } => {
                progress.check()?;
                session.unpause()?;
                paused_by_lua.set(false);
                progress.check()?;
                Ok(())
            }
        }
    }

    pub(super) fn debug_set_breakpoint(
        &self,
        address: u64,
        size: u8,
        kind: crate::scan::WatchAccess,
    ) -> Result<()> {
        match self {
            Self::Image { .. } => Err(AccessError::Unsupported(
                "Hardware watchpoints require a live Linux session".into(),
            )
            .into()),
            Self::Live {
                session,
                breakpoints,
                progress,
                ..
            } => {
                progress.check()?;
                ensure!(address != 0, "Watchpoint address must be non-zero");
                ensure!(
                    matches!(size, 1 | 2 | 4 | 8),
                    "Watchpoint size must be 1, 2, 4, or 8 bytes (got {size})"
                );
                ensure!(
                    kind != crate::scan::WatchAccess::Execute || size == 1,
                    "x86-64 execute breakpoints require 1-byte size"
                );
                ensure!(
                    address.is_multiple_of(u64::from(size)),
                    "Watchpoint address {address:#x} is not aligned to {size} bytes"
                );

                let mut state = breakpoints.borrow_mut();
                if state.specs.iter().any(|s| s.address == address) {
                    return Err(AccessError::Busy(format!(
                        "A hardware watchpoint at {address:#x} is already active; call debug_removeBreakpoint first"
                    ))
                    .into());
                }
                if state.specs.len() >= 4 {
                    return Err(AccessError::Busy(
                        "All 4 hardware watchpoint slots (DR0-DR3) are already active; call debug_removeBreakpoint first"
                            .into(),
                    )
                    .into());
                }

                let old_specs = state.specs.clone();
                let mut new_specs = old_specs.clone();
                new_specs.push(crate::scan::WatchSpec {
                    address,
                    kind,
                    size,
                });

                if let Some(mut old_watcher) = state.watcher.take() {
                    old_watcher.stop()?;
                    let snap = old_watcher.hits();
                    state.archive_snapshot(&old_specs, snap, None);
                }

                match session.watch_access_multi(&new_specs) {
                    Ok(active) => {
                        state.specs = new_specs;
                        state.watcher = Some(active);
                    }
                    Err(err) => {
                        if !old_specs.is_empty()
                            && let Ok(restored) = session.watch_access_multi(&old_specs)
                        {
                            state.watcher = Some(restored);
                        }
                        return Err(err);
                    }
                }
                drop(state);
                progress.check()?;
                Ok(())
            }
        }
    }

    pub(super) fn debug_get_breakpoint_list(&self) -> Vec<u64> {
        match self {
            Self::Image { .. } => Vec::new(),
            Self::Live { breakpoints, .. } => breakpoints
                .borrow()
                .specs
                .iter()
                .map(|s| s.address)
                .collect(),
        }
    }

    pub(super) fn debug_remove_breakpoint(&self, address: u64) -> Result<bool> {
        match self {
            Self::Image { .. } => Ok(false),
            Self::Live {
                session,
                breakpoints,
                progress,
                ..
            } => {
                progress.check()?;
                let mut state = breakpoints.borrow_mut();
                let Some(idx) = state.find_slot(address) else {
                    return Ok(false);
                };
                let old_specs = state.specs.clone();
                let removed = state.specs.remove(idx);

                if let Some(mut old_watcher) = state.watcher.take() {
                    old_watcher.stop()?;
                    let snap = old_watcher.hits();
                    state.archive_snapshot(&old_specs, snap, Some(removed.address));
                }
                state.purge_address(removed.address);

                if state.specs.is_empty() {
                    state.archived_hits.clear();
                    state.archived_totals.clear();
                    state.archived_truncated = false;
                } else {
                    let active = session.watch_access_multi(&state.specs)?;
                    state.watcher = Some(active);
                }
                drop(state);
                progress.check()?;
                Ok(true)
            }
        }
    }

    pub(super) fn debug_get_breakpoint_hits(
        &self,
        filter_address: Option<u64>,
    ) -> Option<crate::scan::WatchReport> {
        match self {
            Self::Image { .. } => None,
            Self::Live { breakpoints, .. } => {
                let state = breakpoints.borrow();
                let active = state.watcher.as_ref()?;
                let target_slot = match filter_address {
                    Some(addr) => Some(state.find_slot(addr)?),
                    None => None,
                };
                let snap = active.hits();

                let mut merged: BTreeMap<(u64, u64), crate::scan::WatchHitEntry> = BTreeMap::new();
                for (&(spec_addr, rip), entry) in &state.archived_hits {
                    if let Some(slot_idx) = state.specs.iter().position(|s| s.address == spec_addr)
                    {
                        let mut remapped = entry.clone();
                        remapped.slot = slot_idx as u8;
                        merged.insert((spec_addr, rip), remapped);
                    }
                }

                let mut active_slot_total = 0u64;
                for hit in snap.hits {
                    let Some(spec) = state.specs.get(usize::from(hit.slot)) else {
                        continue;
                    };
                    if target_slot == Some(usize::from(hit.slot)) {
                        active_slot_total = active_slot_total.saturating_add(hit.count);
                    }
                    let key = (spec.address, hit.rip);
                    if let Some(entry) = merged.get_mut(&key) {
                        entry.count = entry.count.saturating_add(hit.count);
                        entry.slot = hit.slot;
                        entry.last_tid = hit.last_tid;
                        entry.registers = hit.registers;
                        entry.instruction_address = hit.instruction_address;
                        entry.instruction = hit.instruction;
                        entry.module_offset = hit.module_offset;
                    } else {
                        merged.insert(key, hit);
                    }
                }

                let mut hits: Vec<crate::scan::WatchHitEntry> = if let Some(slot) = target_slot {
                    merged
                        .into_values()
                        .filter(|h| usize::from(h.slot) == slot)
                        .collect()
                } else {
                    merged.into_values().collect()
                };
                hits.sort_by(|a, b| {
                    b.count
                        .cmp(&a.count)
                        .then_with(|| a.instruction_address.cmp(&b.instruction_address))
                        .then_with(|| a.rip.cmp(&b.rip))
                        .then_with(|| a.slot.cmp(&b.slot))
                });

                if let Some(slot) = target_slot {
                    let spec = state.specs[slot];
                    let archived_for_spec = state
                        .archived_totals
                        .get(&spec.address)
                        .copied()
                        .unwrap_or(0);
                    Some(crate::scan::WatchReport {
                        address: spec.address,
                        kind: spec.kind,
                        size: spec.size,
                        specs: vec![spec],
                        active: snap.active,
                        total_hits: archived_for_spec.saturating_add(active_slot_total),
                        truncated: snap.truncated || state.archived_truncated,
                        error: snap.error,
                        hits,
                    })
                } else {
                    let primary = state.specs[0];
                    let archived_sum = state
                        .archived_totals
                        .values()
                        .copied()
                        .fold(0u64, u64::saturating_add);
                    Some(crate::scan::WatchReport {
                        address: primary.address,
                        kind: primary.kind,
                        size: primary.size,
                        specs: state.specs.clone(),
                        active: snap.active,
                        total_hits: archived_sum.saturating_add(snap.total_hits),
                        truncated: snap.truncated || state.archived_truncated,
                        error: snap.error,
                        hits,
                    })
                }
            }
        }
    }
}
