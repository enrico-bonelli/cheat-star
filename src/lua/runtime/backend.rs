//! Unified memory backend for Lua 5.3 runs: either an offline `MemoryImage`
//! snapshot or an explicitly attached live `scan::Session`.
use super::search::ScanHits;
use crate::{
    Table,
    scan::{
        AccessError, LiveBudget, MemoryImage, Offline, OfflineTarget, Progress, Request,
        Session as LiveSession, Watch, offline::Budget, protect_from_flags,
    },
};
use anyhow::{Context, Result, ensure};
use mlua::{Error, Lua};
use std::{borrow::Cow, cell::RefCell, collections::BTreeMap, rc::Rc};

pub(super) enum Backend<'a> {
    Image {
        image: RefCell<Cow<'a, MemoryImage>>,
        progress: Rc<Progress>,
        budget: Rc<RefCell<Budget>>,
        #[cfg(test)]
        partial_write_fault: std::cell::Cell<Option<(u64, usize)>>,
    },
    Live {
        session: &'a LiveSession,
        progress: Rc<Progress>,
        budget: Rc<RefCell<LiveBudget>>,
    },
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
            #[cfg(test)]
            partial_write_fault: std::cell::Cell::new(None),
        }
    }

    pub(super) fn live_with(
        session: &'a LiveSession,
        progress: Rc<Progress>,
        budget: Rc<RefCell<LiveBudget>>,
    ) -> Self {
        Self::Live {
            session,
            progress,
            budget,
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
                session, progress, ..
            } => {
                progress.check()?;
                session.can_write_span(at, count)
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
            Self::Live { session, .. } => {
                ensure!(
                    session.write_bytes_if_unchanged(
                        patch.address,
                        &patch.bytes,
                        &patch.original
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
                session, progress, ..
            } => {
                progress.check()?;
                session.write_bytes(at, data)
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
                session, progress, ..
            } => {
                progress.check()?;
                let res = table.live_address(target, offline, session);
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
            } => {
                progress.check()?;
                budget.borrow_mut().charge_run()?;
                let remaining = budget.borrow().remaining_bytes();
                let prev = match previous {
                    None => None,
                    Some(ScanHits::Live(m)) => Some(m),
                    Some(ScanHits::Offline(_)) => anyhow::bail!("Mismatched scan backend"),
                };
                let matches = session.query_capped(request, prev, progress, remaining)?;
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
            } => {
                progress.check()?;
                budget.borrow_mut().charge_run()?;
                let found = session.aob_scan_unique_request(request, progress)?;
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
            } => {
                progress.check()?;
                budget.borrow_mut().charge_run()?;
                let remaining = budget.borrow().remaining_bytes();
                let matches = session
                    .aob_scan_module_capped(module, pattern, protection, progress, remaining)?;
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
            } => {
                progress.check()?;
                budget.borrow_mut().charge_run()?;
                let found =
                    session.aob_scan_module_unique(module, pattern, protection, progress)?;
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

    pub(super) fn aob_scan_unique_in(&self, module: Option<&str>, pattern: &str) -> Result<u64> {
        let found = match module {
            Some(m) => self.aob_module_unique(m, pattern, "")?,
            None => {
                let request = Request {
                    option: 1,
                    vartype: 8,
                    low: pattern.to_owned(),
                    range: 0..u64::MAX,
                    ..Default::default()
                };
                self.aob_unique(request)?
            }
        };
        found.context("AOB pattern not found or ambiguous")
    }

    pub(super) fn into_image(self) -> Option<MemoryImage> {
        match self {
            Self::Image { image, .. } => Some(image.into_inner().into_owned()),
            Self::Live { .. } => None,
        }
    }

    pub(super) fn has_code_patch_policy(&self) -> bool {
        matches!(
            self,
            Self::Live { session, .. }
                if session.write_policy() == crate::scan::WritePolicy::CodePatch
        )
    }

    pub(super) fn check_remote_alloc(&self) -> Result<()> {
        match self {
            Self::Image { .. } => Err(AccessError::Unsupported(
                "Remote memory allocation requires a live Linux session (not supported on offline images)"
                    .into(),
            )
            .into()),
            Self::Live { session, .. } => {
                ensure!(
                    session.write_policy() == crate::scan::WritePolicy::CodePatch,
                    "Remote memory and code-cave patching require WritePolicy::CodePatch opt-in"
                );
                Ok(())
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
                session, progress, ..
            } => {
                progress.check()?;
                let addr = session.allocate_memory(size, near)?;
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
                session, progress, ..
            } => {
                progress.check()?;
                session.free_memory(address, size)?;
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

    pub(super) fn named_allocation(&self, name: &str) -> Option<(u64, usize)> {
        match self {
            Self::Image { .. } => None,
            Self::Live { session, .. } => {
                session.named_allocation(name).map(|a| (a.address, a.size))
            }
        }
    }

    pub(super) fn all_named_allocations(&self) -> Vec<(String, u64, usize)> {
        match self {
            Self::Image { .. } => Vec::new(),
            Self::Live { session, .. } => session
                .named_allocations()
                .into_iter()
                .map(|(k, a)| (k, a.address, a.size))
                .collect(),
        }
    }

    pub(super) fn record_named_allocation(&self, name: &str, address: u64, size: usize) {
        if let Self::Live { session, .. } = self {
            session.record_named_allocation(name, address, size);
        }
    }

    pub(super) fn remove_named_allocation(&self, name: &str) -> Option<(u64, usize)> {
        match self {
            Self::Image { .. } => None,
            Self::Live { session, .. } => session
                .remove_named_allocation(name)
                .map(|a| (a.address, a.size)),
        }
    }

    pub(super) fn was_named_allocation_freed(&self, name: &str) -> bool {
        match self {
            Self::Image { .. } => false,
            Self::Live { session, .. } => session.was_named_allocation_freed(name),
        }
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
                session, progress, ..
            } => {
                progress.check()?;
                session.guarded_code_patch(patches, guarded_ranges)?;
                progress.check()?;
                Ok(())
            }
        }
    }
}
