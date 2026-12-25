//! Hardware watchpoints ("Find what writes / accesses this address") backed
//! by `cheat-star-ptrace::HwWatcher` with x86/x86-64 trap-RIP resolution.

use super::{Module, Process, Session, Source};
use anyhow::{Context, Result, bail, ensure};
use iced_x86::{
    Code, Decoder, DecoderOptions, Formatter, Instruction as IcedInstruction, IntelFormatter,
    Mnemonic, OpKind,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs::File, sync::Mutex};

const DEFAULT_MAX_UNIQUE_RIPS: usize = 1024;
const TRAP_LOOKBACK_BYTES: usize = 64;
const EXEC_HEAD_BYTES: usize = 15;

/// Hardware watchpoint trigger mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchAccess {
    Execute,
    Write,
    ReadWrite,
}

impl WatchAccess {
    /// Parse a watch kind from `"write"`, `"read_write"`, or `"execute"`.
    pub fn parse(input: &str) -> Result<Self> {
        match input.trim().to_ascii_lowercase().as_str() {
            "write" => Ok(Self::Write),
            "read_write" | "readwrite" | "access" => Ok(Self::ReadWrite),
            "execute" | "exec" => Ok(Self::Execute),
            other => {
                bail!("Invalid watch kind '{other}'; expected 'write', 'read_write', or 'execute'")
            }
        }
    }
}

#[cfg(target_os = "linux")]
impl WatchAccess {
    fn to_ptrace(self) -> cheat_star_ptrace::WatchKind {
        match self {
            Self::Execute => cheat_star_ptrace::WatchKind::Execute,
            Self::Write => cheat_star_ptrace::WatchKind::Write,
            Self::ReadWrite => cheat_star_ptrace::WatchKind::ReadWrite,
        }
    }
}

/// Snapshot of general-purpose `x86_64` registers captured at a watchpoint hit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchRegisters {
    pub rip: u64,
    pub rsp: u64,
    pub rbp: u64,
    pub rax: u64,
    pub rbx: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub r8: u64,
    pub r9: u64,
    pub r10: u64,
    pub r11: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
    pub eflags: u64,
    pub cs: u64,
}

#[cfg(target_os = "linux")]
impl From<cheat_star_ptrace::Registers> for WatchRegisters {
    fn from(r: cheat_star_ptrace::Registers) -> Self {
        Self {
            rip: r.rip,
            rsp: r.rsp,
            rbp: r.rbp,
            rax: r.rax,
            rbx: r.rbx,
            rcx: r.rcx,
            rdx: r.rdx,
            rsi: r.rsi,
            rdi: r.rdi,
            r8: r.r8,
            r9: r.r9,
            r10: r.r10,
            r11: r.r11,
            r12: r.r12,
            r13: r.r13,
            r14: r.r14,
            r15: r.r15,
            eflags: r.eflags,
            cs: r.cs,
        }
    }
}

/// Infer x86 execution mode (`32` vs `64`) from the Linux x86-64 `CS` selector
/// (`0x23` = 32-bit compatibility / WoW64, `0x33` = 64-bit long mode), falling
/// back to `fallback` when `cs` is unknown or zero.
pub(crate) fn bitness_for_cs(cs: u64, fallback: u32) -> u32 {
    match cs {
        0x23 => 32,
        0x33 => 64,
        _ => fallback,
    }
}

/// One enriched hardware watchpoint hit grouped by trap `RIP`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchHitEntry {
    pub rip: u64,
    pub instruction_address: u64,
    pub instruction: String,
    pub module_offset: Option<String>,
    pub slot: u8,
    pub count: u64,
    pub last_tid: u32,
    pub registers: WatchRegisters,
}

/// Configuration for a single hardware watchpoint slot (`DR0`–`DR3`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchSpec {
    pub address: u64,
    pub kind: WatchAccess,
    pub size: u8,
}

/// Point-in-time report returned by [`AccessWatcher::hits`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchReport {
    pub address: u64,
    pub kind: WatchAccess,
    pub size: u8,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub specs: Vec<WatchSpec>,
    pub active: bool,
    pub total_hits: u64,
    pub truncated: bool,
    pub error: Option<String>,
    pub hits: Vec<WatchHitEntry>,
}

#[derive(Clone, Debug)]
struct ResolvedSite {
    instruction_address: u64,
    instruction: String,
    module_offset: Option<String>,
}

/// Live hardware watchpoint session attached to all threads of a process.
pub struct AccessWatcher {
    specs: Vec<WatchSpec>,
    bitness: u32,
    process: Process,
    memory: File,
    modules: Vec<Module>,
    cache: Mutex<BTreeMap<(u64, u32, bool), ResolvedSite>>,
    #[cfg(target_os = "linux")]
    inner: cheat_star_ptrace::HwWatcher,
}

fn format_module_offset(modules: &[Module], address: u64) -> Option<String> {
    let end = modules.partition_point(|m| m.base <= address);
    let module = modules[..end]
        .iter()
        .rev()
        .find(|m| address == m.base || (address >= m.base && address - m.base < m.size))?;
    let offset = address.saturating_sub(module.base);
    if offset == 0 {
        Some(module.name.clone())
    } else {
        Some(format!("{}+{offset:X}", module.name))
    }
}

fn instruction_accesses_memory(insn: &IcedInstruction) -> bool {
    if matches!(
        insn.mnemonic(),
        Mnemonic::Lea
            | Mnemonic::Nop
            | Mnemonic::Fnop
            | Mnemonic::Prefetch
            | Mnemonic::Prefetchw
            | Mnemonic::Prefetchwt1
            | Mnemonic::Prefetchnta
            | Mnemonic::Prefetcht0
            | Mnemonic::Prefetcht1
            | Mnemonic::Prefetcht2
            | Mnemonic::Prefetchit0
            | Mnemonic::Prefetchit1
    ) {
        return false;
    }
    (0..insn.op_count()).any(|i| {
        matches!(
            insn.op_kind(i),
            OpKind::Memory
                | OpKind::MemorySegSI
                | OpKind::MemorySegESI
                | OpKind::MemorySegRSI
                | OpKind::MemorySegDI
                | OpKind::MemorySegEDI
                | OpKind::MemorySegRDI
                | OpKind::MemoryESDI
                | OpKind::MemoryESEDI
                | OpKind::MemoryESRDI
        )
    }) || matches!(
        insn.mnemonic(),
        Mnemonic::Push
            | Mnemonic::Pop
            | Mnemonic::Pusha
            | Mnemonic::Pushad
            | Mnemonic::Popa
            | Mnemonic::Popad
            | Mnemonic::Pushf
            | Mnemonic::Pushfd
            | Mnemonic::Pushfq
            | Mnemonic::Popf
            | Mnemonic::Popfd
            | Mnemonic::Popfq
            | Mnemonic::Call
            | Mnemonic::Ret
            | Mnemonic::Enter
            | Mnemonic::Leave
    )
}

/// Decode forward across `bytes_before` (covering `[address - len .. address)`)
/// to estimate the start address of the x86/x86-64 instruction immediately
/// preceding `address`.
///
/// Prefers the longest valid synchronized instruction stream ending cleanly at
/// `address` (standard x86 backward disassembly heuristic).
pub fn previous_opcode_in_bytes(address: u64, bytes_before: &[u8], bitness: u32) -> Option<u64> {
    if bytes_before.is_empty() || !matches!(bitness, 32 | 64) {
        return None;
    }
    let len = bytes_before.len();
    let base = address.checked_sub(len as u64)?;
    for start_off in 0..len {
        let slice = &bytes_before[start_off..];
        let start_ip = base + start_off as u64;
        let mut decoder = Decoder::with_ip(bitness, slice, start_ip, DecoderOptions::NONE);
        let mut raw = IcedInstruction::default();
        let mut last: Option<IcedInstruction> = None;
        let mut ok = true;

        while decoder.can_decode() && decoder.ip() < address {
            decoder.decode_out(&mut raw);
            if raw.code() == Code::INVALID {
                ok = false;
                break;
            }
            last = Some(raw);
        }

        if ok
            && decoder.ip() == address
            && let Some(insn) = last
        {
            return Some(insn.ip());
        }
    }
    None
}

/// Decode forward across `bytes_before_rip` (covering `[rip - len .. rip]`) to
/// find the x86/x86-64 instruction ending exactly at `rip`.
///
/// For `Write` / `ReadWrite` data watchpoints, x86-64 traps *after* the memory
/// access completes, so `regs.rip` points to the next instruction.
pub(crate) fn resolve_preceding_instruction(
    rip: u64,
    bytes_before_rip: &[u8],
    bitness: u32,
) -> Option<(u64, String)> {
    if bytes_before_rip.is_empty() || !matches!(bitness, 32 | 64) {
        return None;
    }
    let len = bytes_before_rip.len();
    let base = rip.checked_sub(len as u64)?;
    let mut best: Option<((bool, usize, usize), IcedInstruction)> = None;

    for start_off in 0..len {
        let slice = &bytes_before_rip[start_off..];
        let start_ip = base + start_off as u64;
        let mut decoder = Decoder::with_ip(bitness, slice, start_ip, DecoderOptions::NONE);
        let mut raw = IcedInstruction::default();
        let mut last: Option<IcedInstruction> = None;
        let mut ok = true;

        while decoder.can_decode() && decoder.ip() < rip {
            decoder.decode_out(&mut raw);
            if raw.code() == Code::INVALID {
                ok = false;
                break;
            }
            last = Some(raw);
        }

        if ok
            && decoder.ip() == rip
            && let Some(insn) = last
        {
            let score = (
                instruction_accesses_memory(&insn),
                len - start_off,
                insn.len(),
            );
            if best
                .as_ref()
                .is_none_or(|(best_score, _)| score > *best_score)
            {
                best = Some((score, insn));
            }
        }
    }

    let (_, insn) = best?;
    let mut formatter = IntelFormatter::new();
    let mut text = String::new();
    formatter.format(&insn, &mut text);
    Some((insn.ip(), text))
}

fn decode_instruction_at(address: u64, bytes: &[u8], bitness: u32) -> Option<String> {
    if bytes.is_empty() || !matches!(bitness, 32 | 64) {
        return None;
    }
    let mut decoder = Decoder::with_ip(bitness, bytes, address, DecoderOptions::NONE);
    let mut raw = IcedInstruction::default();
    decoder.decode_out(&mut raw);
    if raw.code() == Code::INVALID {
        return None;
    }
    let mut formatter = IntelFormatter::new();
    let mut text = String::new();
    formatter.format(&raw, &mut text);
    Some(text)
}

fn read_tail_before_rip(memory: &File, rip: u64, max_len: usize) -> Vec<u8> {
    if rip == 0 || max_len == 0 {
        return Vec::new();
    }
    let want = max_len.min(rip as usize);
    // Try full window first; if near the start of a mapping, shrink from the
    // left until we read the maximal contiguous readable tail ending at `rip`.
    for len in (1..=want).rev() {
        let start = rip - len as u64;
        let mut buf = vec![0u8; len];
        if memory.fill(&mut buf, start).is_ok() {
            return buf;
        }
    }
    Vec::new()
}

fn read_head_at_rip(memory: &File, rip: u64, max_len: usize) -> Vec<u8> {
    if rip == 0 || max_len == 0 {
        return Vec::new();
    }
    let mut buf = vec![0u8; max_len];
    match memory.chunk(&mut buf, rip) {
        Ok(n) if n > 0 => {
            buf.truncate(n);
            buf
        }
        _ => Vec::new(),
    }
}

impl AccessWatcher {
    fn resolve_site(&self, rip: u64, cs: u64, slot: u8) -> ResolvedSite {
        let kind = self
            .specs
            .get(usize::from(slot))
            .map_or(self.specs[0].kind, |s| s.kind);
        let is_execute = kind == WatchAccess::Execute;
        let bitness = bitness_for_cs(cs, self.bitness);
        let key = (rip, bitness, is_execute);
        if let Some(cached) = self
            .cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&key)
            .cloned()
        {
            return cached;
        }

        let (instruction_address, instruction) = if self.process.check().is_ok() {
            match kind {
                WatchAccess::Execute => {
                    let bytes = read_head_at_rip(&self.memory, rip, EXEC_HEAD_BYTES);
                    let text = decode_instruction_at(rip, &bytes, bitness).unwrap_or_default();
                    (rip, text)
                }
                WatchAccess::Write | WatchAccess::ReadWrite => {
                    let bytes = read_tail_before_rip(&self.memory, rip, TRAP_LOOKBACK_BYTES);
                    resolve_preceding_instruction(rip, &bytes, bitness)
                        .unwrap_or_else(|| (rip, String::new()))
                }
            }
        } else {
            (rip, String::new())
        };

        let module_offset = format_module_offset(&self.modules, instruction_address);
        let site = ResolvedSite {
            instruction_address,
            instruction,
            module_offset,
        };
        self.cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key, site.clone());
        site
    }

    /// Return a point-in-time snapshot of all hits observed so far, enriched
    /// with decoded instructions and module offsets.
    pub fn hits(&self) -> WatchReport {
        let primary = self.specs[0];
        #[cfg(target_os = "linux")]
        {
            let snap = self.inner.hits();
            let mut entries: Vec<WatchHitEntry> = snap
                .hits
                .into_iter()
                .map(|hit| {
                    let site = self.resolve_site(hit.rip, hit.registers.cs, hit.slot);
                    WatchHitEntry {
                        rip: hit.rip,
                        instruction_address: site.instruction_address,
                        instruction: site.instruction,
                        module_offset: site.module_offset,
                        slot: hit.slot,
                        count: hit.count,
                        last_tid: hit.last_tid,
                        registers: hit.registers.into(),
                    }
                })
                .collect();
            entries.sort_by(|a, b| {
                b.count
                    .cmp(&a.count)
                    .then_with(|| a.instruction_address.cmp(&b.instruction_address))
                    .then_with(|| a.rip.cmp(&b.rip))
                    .then_with(|| a.slot.cmp(&b.slot))
            });
            WatchReport {
                address: primary.address,
                kind: primary.kind,
                size: primary.size,
                specs: self.specs.clone(),
                active: snap.active,
                total_hits: snap.total_hits,
                truncated: snap.truncated,
                error: snap.error,
                hits: entries,
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            WatchReport {
                address: primary.address,
                kind: primary.kind,
                size: primary.size,
                specs: self.specs.clone(),
                active: false,
                total_hits: 0,
                truncated: false,
                error: Some("Hardware watchpoints are only supported on Linux".into()),
                hits: Vec::new(),
            }
        }
    }

    /// Clear hardware debug registers on every tracked thread and detach cleanly.
    pub fn stop(&mut self) -> Result<()> {
        // Resolve any newly observed RIPs while the target is still guaranteed readable.
        let _ = self.hits();
        #[cfg(target_os = "linux")]
        {
            self.inner.stop().map_err(super::remote::map_ptrace_error)?;
        }
        Ok(())
    }
}

impl Session {
    /// Estimate the start address of the instruction immediately preceding
    /// `address` in the attached live process.
    pub fn previous_opcode(&self, address: u64) -> Result<u64> {
        ensure!(address != 0, super::AccessError::Missing(address));
        self.process.check()?;
        let bitness = (self.pointer_width()? * 8) as u32;
        let bytes = read_tail_before_rip(&self.memory, address, TRAP_LOOKBACK_BYTES);
        ensure!(!bytes.is_empty(), super::AccessError::Missing(address));
        let prev = previous_opcode_in_bytes(address, &bytes, bitness)
            .with_context(|| format!("Cannot determine previous opcode before {address:X}"))?;
        self.process.check()?;
        Ok(prev)
    }

    /// Start a hardware watchpoint on `address` (`size` in `{1, 2, 4, 8}`) across
    /// all current and future threads of the attached live process.
    pub fn watch_access(&self, address: u64, kind: WatchAccess, size: u8) -> Result<AccessWatcher> {
        self.watch_access_multi(&[WatchSpec {
            address,
            kind,
            size,
        }])
    }

    /// Start `1..=4` simultaneous hardware watchpoints (`DR0`–`DR3`) across all
    /// current and future threads of the attached live process.
    pub fn watch_access_multi(&self, specs: &[WatchSpec]) -> Result<AccessWatcher> {
        ensure!(
            !specs.is_empty() && specs.len() <= 4,
            "Hardware watchpoints require 1..=4 slots (got {})",
            specs.len()
        );
        #[cfg(target_os = "linux")]
        let mut configs = Vec::with_capacity(specs.len());
        for spec in specs {
            ensure!(spec.address != 0, "Watchpoint address must be non-zero");
            #[cfg(target_os = "linux")]
            let watch_size = match spec.size {
                1 => cheat_star_ptrace::WatchSize::Byte1,
                2 => cheat_star_ptrace::WatchSize::Byte2,
                4 => cheat_star_ptrace::WatchSize::Byte4,
                8 => cheat_star_ptrace::WatchSize::Byte8,
                other => bail!("Watchpoint size must be 1, 2, 4, or 8 bytes (got {other})"),
            };
            #[cfg(target_os = "linux")]
            configs.push(cheat_star_ptrace::WatchConfig {
                address: spec.address,
                kind: spec.kind.to_ptrace(),
                size: watch_size,
                max_unique_rips: DEFAULT_MAX_UNIQUE_RIPS,
            });
        }
        #[cfg(not(target_os = "linux"))]
        {
            return Err(super::AccessError::Unsupported(
                "Hardware watchpoints are only supported on Linux".into(),
            )
            .into());
        }

        self.process.check()?;
        let bitness = self.pointer_width().map(|w| (w * 8) as u32).unwrap_or(64);
        let modules = self.modules().unwrap_or_default();
        let memory = self
            .memory
            .try_clone()
            .context("Failed to clone process memory handle")?;

        #[cfg(target_os = "linux")]
        let mut inner = cheat_star_ptrace::HwWatcher::start_multi(self.process.pid, &configs)
            .map_err(super::remote::map_ptrace_error)?;

        if let Err(err) = self.process.check() {
            #[cfg(target_os = "linux")]
            {
                let _ = inner.stop();
            }
            return Err(err);
        }

        Ok(AccessWatcher {
            specs: specs.to_vec(),
            bitness,
            process: self.process.clone(),
            memory,
            modules,
            cache: Mutex::new(BTreeMap::new()),
            #[cfg(target_os = "linux")]
            inner,
        })
    }
}

impl super::MemoryImage {
    /// Estimate the start address of the instruction immediately preceding
    /// `address` in this offline memory image.
    pub fn previous_opcode(&self, address: u64) -> Result<u64> {
        ensure!(address != 0, super::AccessError::Missing(address));
        let bytes = self
            .bytes_before(address, TRAP_LOOKBACK_BYTES)
            .ok_or(super::AccessError::Missing(address))?;
        previous_opcode_in_bytes(address, bytes, (self.width * 8) as u32)
            .with_context(|| format!("Cannot determine previous opcode before {address:X}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_preceding_memory_instruction_before_trap_rip() {
        // 0x401000: 48 8B 05 10 00 00 00  mov rax, [rip+0x10]
        // 0x401007: 83 C0 01              add eax, 1
        // 0x40100A: 89 05 07 00 00 00     mov [rip+0x7], eax   (6 bytes -> trap RIP = 0x401010)
        let bytes: [u8; 15] = [
            0x8B, 0x05, 0x10, 0x00, 0x00, 0x00, // misaligned tail of first insn (6 bytes)
            0x83, 0xC0, 0x01, // add eax, 1 (3 bytes)
            0x89, 0x05, 0x07, 0x00, 0x00, 0x00, // mov [rip+0x7], eax (6 bytes)
        ];
        let rip = 0x401010u64;
        let (addr, text) = resolve_preceding_instruction(rip, &bytes, 64).unwrap();
        assert_eq!(addr, 0x40100A);
        assert!(text.starts_with("mov"), "unexpected instruction: {text}");

        // 32-bit x86: `C7 00 2A 00 00 00` -> `mov dword ptr [eax], 2Ah` (6 bytes -> RIP = 0x1006)
        let bytes32 = [0x90, 0x90, 0xC7, 0x00, 0x2A, 0x00, 0x00, 0x00];
        let (addr32, text32) = resolve_preceding_instruction(0x1008, &bytes32, 32).unwrap();
        assert_eq!(addr32, 0x1002);
        assert!(
            text32.starts_with("mov"),
            "unexpected 32-bit insn: {text32}"
        );
    }

    #[test]
    fn parse_watch_access_kinds() {
        assert_eq!(WatchAccess::parse("write").unwrap(), WatchAccess::Write);
        assert_eq!(
            WatchAccess::parse("read_write").unwrap(),
            WatchAccess::ReadWrite
        );
        assert_eq!(WatchAccess::parse("execute").unwrap(), WatchAccess::Execute);
        assert!(WatchAccess::parse("invalid").is_err());
    }

    #[test]
    fn trap_rip_lookback_handles_small_rip_short_tail_and_excludes_lea_nop() {
        // 1. rip < 15 (rip == 6, 6-byte `mov dword ptr [rax], 1`).
        let small = [0xC7, 0x00, 0x01, 0x00, 0x00, 0x00];
        let (addr, text) = resolve_preceding_instruction(6, &small, 64).unwrap();
        assert_eq!(addr, 0);
        assert!(text.starts_with("mov"), "got {text}");

        // 2. Short cross-mapping tail (2 bytes: `mov [rax], eax`).
        let tail = [0x89, 0x00];
        let (addr_tail, text_tail) = resolve_preceding_instruction(0x4002, &tail, 64).unwrap();
        assert_eq!(addr_tail, 0x4000);
        assert!(text_tail.starts_with("mov"), "got {text_tail}");

        // 3. `lea` and multi-byte `nop` must not be classified as memory accesses.
        let lea_bytes = [0x48, 0x8D, 0x05, 0x10, 0x00, 0x00, 0x00];
        let mut d1 = Decoder::with_ip(64, &lea_bytes, 0x1000, DecoderOptions::NONE);
        let mut raw_lea = IcedInstruction::default();
        d1.decode_out(&mut raw_lea);
        assert_eq!(raw_lea.mnemonic(), Mnemonic::Lea);
        assert!(!instruction_accesses_memory(&raw_lea));

        let nop_bytes = [0x0F, 0x1F, 0x44, 0x00, 0x00];
        let mut d2 = Decoder::with_ip(64, &nop_bytes, 0x1000, DecoderOptions::NONE);
        let mut raw_nop = IcedInstruction::default();
        d2.decode_out(&mut raw_nop);
        assert_eq!(raw_nop.mnemonic(), Mnemonic::Nop);
        assert!(!instruction_accesses_memory(&raw_nop));

        // 4. Prefixed bytes forming a longer multi-byte NOP (`0F 1F ...`) must not beat
        //    the real memory-writing instruction ending at `rip`.
        let tricky = [0x0F, 0x1F, 0x89, 0x44, 0x00, 0x00];
        let (addr_t, text_t) = resolve_preceding_instruction(0x2006, &tricky, 64).unwrap();
        assert_eq!(addr_t, 0x2002);
        assert!(
            text_t.starts_with("mov"),
            "expected mov over nop, got {text_t}"
        );
    }

    #[test]
    fn bitness_for_cs_selects_32_64_or_fallback_and_decodes_accordingly() {
        assert_eq!(bitness_for_cs(0x23, 64), 32);
        assert_eq!(bitness_for_cs(0x33, 32), 64);
        assert_eq!(bitness_for_cs(0, 64), 64);
        assert_eq!(bitness_for_cs(0, 32), 32);
        assert_eq!(bitness_for_cs(0x1B, 64), 64);

        // `48 89 00`: in 64-bit (CS=0x33) it is 3-byte `mov [rax], rax`;
        // in 32-bit (CS=0x23) `48` is `dec eax` followed by 2-byte `mov [eax], eax`.
        let code = [0x48, 0x89, 0x00];
        let (addr64, insn64) =
            resolve_preceding_instruction(0x1003, &code, bitness_for_cs(0x33, 32)).unwrap();
        assert_eq!(addr64, 0x1000);
        assert!(insn64.contains("rax"), "expected 64-bit decode: {insn64}");

        let (addr32, insn32) =
            resolve_preceding_instruction(0x1003, &code, bitness_for_cs(0x23, 64)).unwrap();
        assert_eq!(addr32, 0x1001);
        assert!(insn32.contains("eax"), "expected 32-bit decode: {insn32}");

        // CS=0 falls back to the supplied process bitness (32 vs 64).
        let (fb32_addr, fb32_text) =
            resolve_preceding_instruction(0x1003, &code, bitness_for_cs(0, 32)).unwrap();
        assert_eq!(fb32_addr, 0x1001);
        assert!(fb32_text.contains("eax"), "got {fb32_text}");

        let (fb64_addr, fb64_text) =
            resolve_preceding_instruction(0x1003, &code, bitness_for_cs(0, 64)).unwrap();
        assert_eq!(fb64_addr, 0x1000);
        assert!(fb64_text.contains("rax"), "got {fb64_text}");
    }

    #[test]
    fn previous_opcode_in_bytes_and_memory_image_lookback() {
        // 0x1000: 55             push rbp
        // 0x1001: 48 89 E5       mov rbp, rsp
        // 0x1004: 83 C0 01       add eax, 1
        // 0x1007: C3             ret
        let code = [0x55, 0x48, 0x89, 0xE5, 0x83, 0xC0, 0x01, 0xC3];
        assert_eq!(previous_opcode_in_bytes(0x1008, &code, 64), Some(0x1007));
        assert_eq!(
            previous_opcode_in_bytes(0x1007, &code[..7], 64),
            Some(0x1004)
        );
        assert_eq!(
            previous_opcode_in_bytes(0x1004, &code[..4], 64),
            Some(0x1001)
        );
        assert_eq!(
            previous_opcode_in_bytes(0x1001, &code[..1], 64),
            Some(0x1000)
        );
        assert_eq!(previous_opcode_in_bytes(0x1000, &[], 64), None);

        let img = super::super::MemoryImage::parse(
            br#"{"pointer_size":8,"segments":[{"address":"1000","bytes":"55 48 89 E5 83 C0 01 C3","protection":"X"}]}"#,
        )
        .unwrap();
        assert_eq!(img.previous_opcode(0x1008).unwrap(), 0x1007);
        assert_eq!(img.previous_opcode(0x1007).unwrap(), 0x1004);
        assert_eq!(img.previous_opcode(0x1004).unwrap(), 0x1001);
        assert_eq!(img.previous_opcode(0x1001).unwrap(), 0x1000);
        assert!(img.previous_opcode(0x1000).is_err());
        assert!(img.previous_opcode(0).is_err());
    }

    #[test]
    fn watch_report_specs_json_roundtrip_and_backwards_compat() {
        // Legacy JSON without `specs` deserializes cleanly with empty `specs`.
        let legacy = r#"{"address":4096,"kind":"write","size":4,"active":false,"total_hits":0,"truncated":false,"error":null,"hits":[]}"#;
        let parsed: WatchReport = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.address, 4096);
        assert!(parsed.specs.is_empty());
        // Empty `specs` is omitted on serialization.
        let reserialized = serde_json::to_string(&parsed).unwrap();
        assert!(!reserialized.contains("\"specs\""), "{reserialized}");

        // Populated `specs` round-trips cleanly.
        let multi = WatchReport {
            specs: vec![
                WatchSpec {
                    address: 0x1000,
                    kind: WatchAccess::Write,
                    size: 4,
                },
                WatchSpec {
                    address: 0x2000,
                    kind: WatchAccess::Execute,
                    size: 1,
                },
            ],
            ..parsed
        };
        let multi_json = serde_json::to_string(&multi).unwrap();
        assert!(multi_json.contains("\"specs\""), "{multi_json}");
        let multi_parsed: WatchReport = serde_json::from_str(&multi_json).unwrap();
        assert_eq!(multi_parsed, multi);
    }
}
