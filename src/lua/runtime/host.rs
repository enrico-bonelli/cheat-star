//! Shared host function bindings for both one-shot Lua runs and `PersistentLiveLua`.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct HostContext<'a, 'b> {
    pub table: &'a Table,
    pub backend: Option<&'a Backend<'b>>,
    pub offline: &'a RefCell<Offline>,
    pub names: &'a RefCell<lookup::Names>,
    pub writes: &'a Cell<WriteReport>,
    pub fatal: &'a Rc<RefCell<Option<Fatal>>>,
    pub progress: &'a Rc<Progress>,
    pub aa_depth: &'a Cell<usize>,
    pub aa_owners: &'a RefCell<BTreeMap<String, mlua::Table>>,
    pub stack: &'a RefCell<Vec<BTreeMap<String, String>>>,
    pub output: &'a RefCell<Vec<String>>,
    pub output_bytes: &'a Cell<usize>,
    pub copied: &'a Cell<usize>,
    pub lua_env_slot: &'a RefCell<Option<mlua::Table>>,
    pub memory_width: Option<usize>,
    pub writable: bool,
    pub simulate: bool,
    pub extended: bool,
    pub run_start: Instant,
}

impl HostContext<'_, '_> {
    pub(super) fn allow_mutation(&self) -> mlua::Result<()> {
        if self.aa_depth.get() != 0 {
            return Err(Error::runtime(
                "Side effects are disabled during Auto Assembler preparation",
            ));
        }
        Ok(())
    }

    pub(super) fn resolve(&self, target: OfflineTarget<'_>) -> mlua::Result<u64> {
        match self.backend {
            Some(memory) => memory
                .resolve(self.table, target, &self.offline.borrow())
                .map_err(Error::external),
            None => self
                .table
                .offline_address(target, &self.offline.borrow(), None)
                .map_err(Error::external),
        }
    }

    pub(super) fn patch(&self, at: u64, data: &[u8]) -> mlua::Result<()> {
        self.allow_mutation()?;
        if !self.writable {
            return Err(Error::external(crate::scan::AccessError::ReadOnly));
        }
        check_fatal(self.fatal, self.progress)?;
        let mut report = self.writes.get();
        if report.operations >= 4096 || report.bytes + data.len() > 1024 * 1024 {
            return Err(Error::runtime(if self.simulate {
                "Simulated write limit exceeded"
            } else {
                "Live write limit exceeded"
            }));
        }
        let memory = self
            .backend
            .ok_or_else(|| Error::runtime("Missing memory backend"))?;
        match memory.write_bytes(at, data) {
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
                        detail: detail.clone(),
                    });
                    return Err(Error::runtime(detail));
                }
                Err(Error::external(err))
            }
        }
    }
}

pub(super) fn install_common_host<'scope, 'b: 'scope>(
    lua: &Lua,
    scope: &'scope mlua::Scope<'scope, '_>,
    host: &mlua::Table,
    ctx: HostContext<'scope, 'b>,
) -> mlua::Result<()> {
    host.set("pid", ctx.backend.map_or(0, Backend::pid))?;
    if let Some(name) = ctx.backend.and_then(Backend::process_name) {
        host.set("processName", name)?;
    }
    host.set(
        "load",
        scope.create_function(
            move |lua,
                  (chunk, chunkname, mode, custom_env): (
                mlua::String,
                Option<String>,
                Option<String>,
                Option<mlua::Table>,
            )| {
                check_fatal(ctx.fatal, ctx.progress)?;
                let raw = chunk.as_bytes();
                if raw.len() > MAX_LOAD_CHUNK_BYTES {
                    return Err(Error::runtime("Lua load chunk exceeds 256 KiB limit"));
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
                    None => ctx
                        .lua_env_slot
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
        scope.create_function(move |lua, script: String| {
            check_fatal(ctx.fatal, ctx.progress)?;
            let bitness = ctx.memory_width.map_or(64, |w| (w * 8) as u32);
            let parsed =
                custom_aa::parse_custom_type_aa(&script, bitness).map_err(Error::external)?;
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
                            custom_aa::FloatRounding::TruncTowardZero => "trunc_toward_zero",
                            custom_aa::FloatRounding::RoundNearestEven => "round_nearest_even",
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
        scope.create_function(move |lua, ()| {
            check_fatal(ctx.fatal, ctx.progress)?;
            let tbl = lua.create_table()?;
            if ctx.backend.is_some_and(Backend::is_live) {
                for proc in crate::scan::Process::list().map_err(Error::external)? {
                    tbl.raw_set(proc.pid, proc.name)?;
                }
            }
            Ok(tbl)
        })?,
    )?;
    host.set(
        "processIdByName",
        scope.create_function(move |_, name: String| {
            check_fatal(ctx.fatal, ctx.progress)?;
            if let Some(Backend::Live { session, .. }) = ctx.backend {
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
                    anyhow::Error::new(crate::scan::AccessError::ReadOnly).context(message),
                ));
            }
            Ok(())
        })?,
    )?;
    host.set(
        "openProcess",
        scope.create_function(move |_, target: mlua::Value| {
            check_fatal(ctx.fatal, ctx.progress)?;
            let matched = match (ctx.backend, target) {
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
    if ctx.extended {
        host.set("extendedStdlib", true)?;
        let start = ctx.run_start;
        host.set(
            "clockSeconds",
            scope.create_function(move |_, ()| Ok(start.elapsed().as_secs_f64()))?,
        )?;
    }
    host.set(
        "allowMutation",
        scope.create_function(move |_, ()| ctx.allow_mutation())?,
    )?;
    host.set(
        "check",
        scope.create_function(move |_, ()| check_fatal(ctx.fatal, ctx.progress))?,
    )?;
    host.set(
        "print",
        scope.create_function(move |_, line: String| {
            let next_bytes = ctx.output_bytes.get() + line.len() + 1;
            let mut out = ctx.output.borrow_mut();
            if next_bytes > MAX_LOG || out.len() >= 256 {
                return Err(Error::runtime("Lua output limit exceeded"));
            }
            ctx.output_bytes.set(next_bytes);
            out.push(line);
            Ok(())
        })?,
    )?;
    host.set(
        "resolve",
        scope.create_function(move |_, expr: String| {
            ctx.resolve(OfflineTarget::Expression(&expr))
        })?,
    )?;
    host.set(
        "describe",
        scope.create_function(move |_, (at, modules, symbols): (u64, bool, bool)| {
            ctx.names.borrow_mut().describe(
                ctx.table,
                &ctx.offline.borrow(),
                ctx.backend,
                at,
                modules,
                symbols,
            )
        })?,
    )?;
    host.set(
        "current",
        scope.create_function(move |_, (index, base): (usize, bool)| {
            let target = if base {
                OfflineTarget::PointerBase(index)
            } else {
                OfflineTarget::Record(index)
            };
            ctx.resolve(target)
        })?,
    )?;
    host.set(
        "setParent",
        scope.create_function(move |_, (slot, parent): (usize, Option<usize>)| {
            ctx.offline.borrow_mut().set_parent(slot, parent);
            Ok(())
        })?,
    )?;
    host.set(
        "removeRecord",
        scope.create_function(move |_, slot: usize| {
            ctx.offline.borrow_mut().remove_record(slot);
            Ok(())
        })?,
    )?;
    host.set(
        "setAddress",
        scope.create_function(
            move |_, (index, address, offsets): (usize, String, Vec<String>)| {
                ctx.allow_mutation()?;
                ctx.offline
                    .borrow_mut()
                    .replace_address(index, address, offsets)
                    .map_err(Error::external)
            },
        )?,
    )?;
    host.set(
        "offset",
        scope.create_function(move |_, text: String| {
            Ok(ctx.offline.borrow().offset(ctx.table, &text))
        })?,
    )?;
    host.set(
        "register",
        scope.create_function(move |_, (original, value): (String, u64)| {
            ctx.allow_mutation()?;
            let name = original.to_ascii_lowercase();
            if !identifier(&name)
                || name.bytes().all(|c| c.is_ascii_hexdigit())
                || ctx.offline.borrow().aliases.contains_key(&name)
            {
                return Err(Error::runtime("Invalid or reserved symbol name"));
            }
            let state = &mut *ctx.offline.borrow_mut();
            state.exports.remove(&name);
            let map = &mut state.symbols;
            if map.len() >= MAX_SYMBOLS && !map.contains_key(&name) {
                return Err(Error::runtime("Lua symbol limit exceeded"));
            }
            ctx.aa_owners.borrow_mut().remove(&name);
            ctx.names.borrow_mut().register(&name, Some(original));
            map.insert(name, value);
            Ok(())
        })?,
    )?;
    host.set(
        "unregister",
        scope.create_function(move |_, name: String| {
            ctx.allow_mutation()?;
            let key = name.to_ascii_lowercase();
            ctx.aa_owners.borrow_mut().remove(&key);
            ctx.offline.borrow_mut().exports.remove(&key);
            if ctx.offline.borrow_mut().symbols.remove(&key).is_some() {
                ctx.names.borrow_mut().register(&key, None);
            }
            Ok(())
        })?,
    )?;
    host.set(
        "splitDisassembled",
        scope.create_function(move |_, line: String| {
            let (mut extra, opcode, bytes, address) = crate::scan::split_disassembled(&line);
            if let (Some(memory), Some(width)) = (ctx.backend, ctx.memory_width)
                && let Some(value) =
                    lookup::disassembly_extra(memory, width, &address, &bytes, &opcode, |at| {
                        ctx.names.borrow_mut().describe(
                            ctx.table,
                            &ctx.offline.borrow(),
                            Some(memory),
                            at,
                            true,
                            true,
                        )
                    })?
            {
                extra = value;
            }
            Ok((extra, opcode, bytes, address))
        })?,
    )?;
    if let Some(memory) = ctx.backend {
        host.set("width", ctx.memory_width)?;
        host.set(
            "pause",
            scope.create_function(move |_, ()| {
                ctx.allow_mutation()?;
                if !ctx.writable {
                    return Err(read_only_lua_error());
                }
                check_fatal(ctx.fatal, ctx.progress)?;
                memory.pause().map_err(Error::external)?;
                Ok(true)
            })?,
        )?;
        host.set(
            "unpause",
            scope.create_function(move |_, ()| {
                ctx.allow_mutation()?;
                if !ctx.writable {
                    return Err(read_only_lua_error());
                }
                check_fatal(ctx.fatal, ctx.progress)?;
                memory.unpause().map_err(Error::external)?;
                Ok(true)
            })?,
        )?;
        host.set(
            "debugSetBreakpoint",
            scope.create_function(move |_, (at, size, trigger): (u64, u8, i64)| {
                ctx.allow_mutation()?;
                check_fatal(ctx.fatal, ctx.progress)?;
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
            scope.create_function(move |lua, ()| {
                check_fatal(ctx.fatal, ctx.progress)?;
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
            scope.create_function(move |_, at: u64| {
                ctx.allow_mutation()?;
                check_fatal(ctx.fatal, ctx.progress)?;
                memory.debug_remove_breakpoint(at).map_err(Error::external)
            })?,
        )?;
        host.set(
            "debugGetBreakpointHits",
            scope.create_function(move |lua, filter: Option<u64>| {
                check_fatal(ctx.fatal, ctx.progress)?;
                let report = memory.debug_get_breakpoint_hits(filter);
                watch_report_to_lua(lua, report)
            })?,
        )?;
        if memory.is_live() {
            host.set(
                "liveSleep",
                scope.create_function(move |_, ms: u32| {
                    check_fatal(ctx.fatal, ctx.progress)?;
                    let target = Instant::now() + Duration::from_millis(u64::from(ms));
                    while Instant::now() < target {
                        check_fatal(ctx.fatal, ctx.progress)?;
                        let rem = target.saturating_duration_since(Instant::now());
                        std::thread::sleep(rem.min(Duration::from_millis(5)));
                    }
                    check_fatal(ctx.fatal, ctx.progress)?;
                    Ok(())
                })?,
            )?;
        }
        host.set(
            "previousOpcode",
            scope.create_function(move |_, at: u64| {
                check_fatal(ctx.fatal, ctx.progress)?;
                memory.previous_opcode(at).map_err(Error::external)
            })?,
        )?;
        host.set(
            "patchCode",
            scope.create_function(
                move |_,
                      (at, expected_hex, replacement_hex, tramp_addr, tramp_size): (
                    u64,
                    String,
                    String,
                    Option<u64>,
                    Option<usize>,
                )| {
                    ctx.allow_mutation()?;
                    if !ctx.writable {
                        return Err(read_only_lua_error());
                    }
                    check_fatal(ctx.fatal, ctx.progress)?;
                    let expected = parse_hex_bytes(&expected_hex).map_err(Error::external)?;
                    let replacement = parse_hex_bytes(&replacement_hex).map_err(Error::external)?;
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
                    let mut report = ctx.writes.get();
                    if report.operations >= 4096 || report.bytes + replacement.len() > 1024 * 1024 {
                        return Err(Error::runtime(if ctx.simulate {
                            "Simulated write limit exceeded"
                        } else {
                            "Live write limit exceeded"
                        }));
                    }
                    match memory.patch_code(at, &expected, &replacement, &guarded_ranges) {
                        Ok(()) => {
                            report.operations += 1;
                            report.bytes += replacement.len();
                            ctx.names.borrow_mut().invalidate();
                            ctx.writes.set(report);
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
                                ctx.names.borrow_mut().invalidate();
                                ctx.writes.set(report);
                                let detail = format!(
                                    "{err:#} (total writes recorded: {} ops, {} bytes)",
                                    report.operations, report.bytes
                                );
                                *ctx.fatal.borrow_mut() = Some(Fatal::PartialWrite {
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
            scope.create_function(move |_, (at, expected, desired): (u64, i64, i64)| {
                ctx.allow_mutation()?;
                if !ctx.writable {
                    return Err(read_only_lua_error());
                }
                check_fatal(ctx.fatal, ctx.progress)?;
                let min32 = i64::from(i32::MIN);
                let max32 = i64::from(u32::MAX);
                if !(min32..=max32).contains(&expected) || !(min32..=max32).contains(&desired) {
                    return Err(Error::runtime(
                        "compareExchangeInteger values must fit in 32-bit signed/unsigned range",
                    ));
                }
                let mut report = ctx.writes.get();
                if report.operations >= 4096 || report.bytes + 4 > 1024 * 1024 {
                    return Err(Error::runtime(if ctx.simulate {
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
                            ctx.names.borrow_mut().invalidate();
                            ctx.writes.set(report);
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
                            ctx.names.borrow_mut().invalidate();
                            ctx.writes.set(report);
                            let detail = format!(
                                "{err:#} (total writes recorded: {} ops, {} bytes)",
                                report.operations, report.bytes
                            );
                            *ctx.fatal.borrow_mut() = Some(Fatal::PartialWrite {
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
            scope.create_function(move |_, (at, size): (u64, usize)| {
                ctx.allow_mutation()?;
                if !ctx.writable {
                    return Err(read_only_lua_error());
                }
                check_fatal(ctx.fatal, ctx.progress)?;
                let mut report = ctx.writes.get();
                if report.operations >= 4096 {
                    return Err(Error::runtime(if ctx.simulate {
                        "Simulated write limit exceeded"
                    } else {
                        "Live write limit exceeded"
                    }));
                }
                memory.full_access(at, size).map_err(Error::external)?;
                report.operations += 1;
                ctx.names.borrow_mut().invalidate();
                ctx.writes.set(report);
                Ok(true)
            })?,
        )?;
        host.set(
            "scan",
            scope.create_function(
                move |_, (params, old): (mlua::Table, Option<mlua::AnyUserData>)| {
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
            scope.create_function(move |_, params: mlua::Table| {
                let request = search::request(params)?;
                memory.aob_unique(request).map_err(Error::external)
            })?,
        )?;
        host.set(
            "aobModule",
            scope.create_function(
                move |_, (module, pattern, protection): (String, String, String)| {
                    memory
                        .aob_module(&module, &pattern, &protection)
                        .map_err(Error::external)
                },
            )?,
        )?;
        host.set(
            "aobModuleUnique",
            scope.create_function(
                move |_, (module, pattern, protection): (String, String, String)| {
                    memory
                        .aob_module_unique(&module, &pattern, &protection)
                        .map_err(Error::external)
                },
            )?,
        )?;
        host.set(
            "hitValue",
            scope.create_function(move |_, (hits, i): (mlua::AnyUserData, usize)| {
                let hits = hits.borrow::<search::ScanHits>()?;
                memory.hit_value(&hits, i).map_err(Error::external)
            })?,
        )?;
        host.set(
            "modules",
            scope.create_function(move |lua, (): ()| memory.modules(lua))?,
        )?;
        host.set(
            "region",
            scope.create_function(move |lua, at: u64| memory.region(lua, at))?,
        )?;
        host.set(
            "inModule",
            scope
                .create_function(move |_, at: u64| memory.in_module(at).map_err(Error::external))?,
        )?;
        host.set(
            "moduleSize",
            scope.create_function(move |_, name: String| {
                memory.module_size(&name).map_err(Error::external)
            })?,
        )?;
        host.set(
            "disassemble",
            scope.create_function(move |_, at: u64| {
                memory.disassemble_one(at).map_err(Error::external)
            })?,
        )?;
        host.set(
            "instructionSize",
            scope.create_function(move |_, at: u64| {
                memory.instruction_size(at).map_err(Error::external)
            })?,
        )?;
        host.set(
            "assemble",
            scope.create_function(move |lua, (instruction, at): (String, u64)| {
                check_fatal(ctx.fatal, ctx.progress)?;
                let bitness = (memory.width().map_err(Error::external)? * 8) as u32;
                let syms = ctx.offline.borrow().symbols.clone();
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
            scope.create_function(move |lua, (script, enable): (String, bool)| {
                check_fatal(ctx.fatal, ctx.progress)?;
                if ctx.aa_depth.get() >= 4 {
                    return Ok((
                        false,
                        Some("Auto Assembler nesting depth limit exceeded".to_owned()),
                    ));
                }
                ctx.aa_depth.set(ctx.aa_depth.get() + 1);
                let _guard = DepthGuard(ctx.aa_depth);
                let env = ctx
                    .lua_env_slot
                    .borrow()
                    .clone()
                    .ok_or_else(|| Error::runtime("Lua environment not ready"))?;
                let sandbox = lua.create_table()?;
                let mt = lua.create_table()?;
                mt.raw_set("__index", env)?;
                mt.raw_set("__metatable", false)?;
                sandbox.set_metatable(Some(mt))?;
                sandbox.raw_set("_G", sandbox.clone())?;
                let _env_guard = EnvGuard::push(ctx.lua_env_slot, sandbox.clone());
                let mut aa_backend = LuaAaBackend {
                    lua,
                    env: sandbox,
                    memory,
                    offline: ctx.offline,
                    names: ctx.names,
                    writes: ctx.writes,
                    fatal: ctx.fatal,
                    progress: ctx.progress,
                    writable: ctx.writable,
                    simulate: ctx.simulate,
                    syntaxcheck: true,
                    owners: ctx.aa_owners,
                    disable_info: None,
                    locals: BTreeMap::new(),
                    allocs: BTreeMap::new(),
                    prepared: None,
                };
                let check = crate::compat::check_aa_script(&mut aa_backend, &script, enable);
                check_fatal(ctx.fatal, ctx.progress)?;
                Ok((check.ok, check.error))
            })?,
        )?;
        let run_aa_closure =
            move |lua: &Lua,
                  script: String,
                  enable: bool,
                  disable_info: Option<mlua::Table>|
                  -> mlua::Result<(bool, Option<mlua::Table>, Option<String>)> {
                check_fatal(ctx.fatal, ctx.progress)?;
                if ctx.aa_depth.get() != 0 {
                    return Ok((
                        false,
                        None,
                        Some(
                            "Nested Auto Assembler execution is disabled during preparation"
                                .to_owned(),
                        ),
                    ));
                }
                ctx.aa_depth.set(ctx.aa_depth.get() + 1);
                let _guard = DepthGuard(ctx.aa_depth);
                let env = ctx
                    .lua_env_slot
                    .borrow()
                    .clone()
                    .ok_or_else(|| Error::runtime("Lua environment not ready"))?;
                let mut aa_backend = LuaAaBackend {
                    lua,
                    env,
                    memory,
                    offline: ctx.offline,
                    names: ctx.names,
                    writes: ctx.writes,
                    fatal: ctx.fatal,
                    progress: ctx.progress,
                    writable: ctx.writable,
                    simulate: ctx.simulate,
                    syntaxcheck: false,
                    owners: ctx.aa_owners,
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
                    && !matches!(
                        ctx.fatal.borrow().as_ref(),
                        Some(Fatal::PartialWrite { .. })
                    )
                {
                    *ctx.fatal.borrow_mut() = Some(Fatal::PartialWrite {
                        address,
                        written,
                        total,
                        detail: format!("{err:#}"),
                    });
                }
                check_fatal(ctx.fatal, ctx.progress)?;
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
                move |lua, (script, enable, disable_info): (String, bool, Option<mlua::Table>)| {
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
            scope.create_function(move |_, (size, near): (usize, Option<u64>)| {
                ctx.allow_mutation()?;
                if !ctx.writable {
                    return Err(Error::external(
                        anyhow::Error::new(crate::scan::AccessError::ReadOnly).context("read_only"),
                    ));
                }
                check_fatal(ctx.fatal, ctx.progress)?;
                let mut report = ctx.writes.get();
                if report.operations >= 4096 {
                    return Err(Error::runtime(if ctx.simulate {
                        "Simulated write limit exceeded"
                    } else {
                        "Live write limit exceeded"
                    }));
                }
                let addr = memory
                    .allocate_memory(size, near)
                    .map_err(Error::external)?;
                report.operations += 1;
                ctx.names.borrow_mut().invalidate();
                ctx.writes.set(report);
                Ok(addr)
            })?,
        )?;
        host.set(
            "deAlloc",
            scope.create_function(move |_, (address, size): (u64, Option<usize>)| {
                ctx.allow_mutation()?;
                if !ctx.writable {
                    return Err(Error::external(
                        anyhow::Error::new(crate::scan::AccessError::ReadOnly).context("read_only"),
                    ));
                }
                check_fatal(ctx.fatal, ctx.progress)?;
                let mut report = ctx.writes.get();
                if report.operations >= 4096 {
                    return Err(Error::runtime(if ctx.simulate {
                        "Simulated write limit exceeded"
                    } else {
                        "Live write limit exceeded"
                    }));
                }
                memory.free_memory(address, size).map_err(Error::external)?;
                report.operations += 1;
                ctx.names.borrow_mut().invalidate();
                ctx.writes.set(report);
                Ok(true)
            })?,
        )?;
        if ctx.writable {
            if ctx.simulate {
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
                scope.create_function(move |_, (at, data): (u64, mlua::String)| {
                    ctx.patch(at, &data.as_bytes())
                })?,
            )?;
            host.set(
                "writeRecord",
                scope.create_function(
                    move |_,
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
                            let at = ctx.resolve(OfflineTarget::Record(slot))?;
                            let data =
                                if let Some(bytes) = pair.raw_get::<Option<mlua::String>>(3)? {
                                    if pair.raw_get::<u64>(4)? != at {
                                        return Err(Error::runtime(
                                            "Custom target changed during conversion",
                                        ));
                                    }
                                    bytes.as_bytes().to_vec()
                                } else {
                                    match encoding::encode(&row, memory, at, &input, numerical) {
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
                                return Err(Error::runtime("Missing or overlapping record data"));
                            }
                            ranges.insert(at, end);
                            total += data.len();
                            batch.push((at, data));
                            if batch.len() + ctx.writes.get().operations > 4096
                                || total + ctx.writes.get().bytes > 1024 * 1024
                            {
                                return Err(Error::runtime(if ctx.simulate {
                                    "Simulated write limit exceeded"
                                } else {
                                    "Live write limit exceeded"
                                }));
                            }
                        }
                        for (at, data) in batch {
                            ctx.patch(at, &data)?;
                        }
                        Ok(())
                    },
                )?,
            )?;
        }
        host.set(
            "copyBytes",
            scope.create_function(move |lua, (at, count): (u64, usize)| {
                let next_copied = ctx.copied.get().saturating_add(count);
                if !(1..=1024 * 1024).contains(&count) || next_copied > 64 * 1024 * 1024 {
                    return Err(Error::runtime("Offline copy limit exceeded"));
                }
                ctx.copied.set(next_copied);
                memory
                    .read_bytes(at, count)
                    .map_err(Error::external)?
                    .map(|data| lua.create_string(data))
                    .transpose()
            })?,
        )?;
        host.set(
            "bytes",
            scope.create_function(move |lua, (at, count): (u64, usize)| {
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
            scope.create_function(move |lua, (at, limit, wide): (u64, usize, bool)| {
                if !(1..=65536).contains(&limit) {
                    return Err(Error::runtime("Expected 1..65536 string bytes"));
                }
                let Some(data) = memory.read_available(at, limit).map_err(Error::external)? else {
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
            scope.create_function(move |_, (index, row): (usize, mlua::Table)| {
                if let Some(packed) = Packed::from_row(&row)? {
                    let at = ctx.resolve(OfflineTarget::Record(index))?;
                    return packed.value(memory, at).map_err(Error::external);
                }
                let layout = read_layout(&row)?;
                let state = ctx.offline.borrow();
                let (watch, _) = ctx
                    .table
                    .compile_watch(index, Some(&state), layout)
                    .map_err(Error::external)?;
                memory
                    .value(&watch, &state.symbols)
                    .map_err(Error::external)
            })?,
        )?;
    }
    host.set(
        "enter",
        scope.create_function(move |_, ()| {
            ctx.allow_mutation()?;
            ctx.stack
                .borrow_mut()
                .push(std::mem::take(&mut ctx.offline.borrow_mut().aliases));
            Ok(())
        })?,
    )?;
    host.set(
        "leave",
        scope.create_function(move |_, ()| {
            let old = ctx
                .stack
                .borrow_mut()
                .pop()
                .ok_or_else(|| Error::runtime("Missing record context"))?;
            ctx.offline.borrow_mut().aliases = old;
            Ok(())
        })?,
    )?;
    Ok(())
}
