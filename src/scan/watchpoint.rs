//! Hardware watchpoints ("Find what writes / accesses this address") backed
//! by `cheat-star-ptrace::HwWatcher` with x86/x86-64 trap-RIP resolution.

use super::{Kind, Module, Process, Session, Source};
use anyhow::{Context, Result, bail, ensure};
use iced_x86::{
    Code, Decoder, DecoderOptions, Formatter, Instruction as IcedInstruction, IntelFormatter,
    MemorySize, Mnemonic, OpKind, Register,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs::File, sync::Mutex};

const DEFAULT_MAX_UNIQUE_RIPS: usize = 1024;
const DEFAULT_MAX_UNIQUE_ADDRESSES: usize = 2048;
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

/// One unique effective memory address observed by [`InstructionAddressWatcher`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessedAddressEntry {
    pub address: u64,
    pub base: Option<u64>,
    pub count: u64,
    pub last_tid: u32,
    pub registers: WatchRegisters,
}

/// Point-in-time report returned by [`InstructionAddressWatcher::hits`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstructionWatchReport {
    pub instruction_address: u64,
    pub instruction: String,
    pub module_offset: Option<String>,
    pub suggested_kind: Kind,
    pub displacement: i64,
    pub active: bool,
    pub total_hits: u64,
    pub truncated: bool,
    pub error: Option<String>,
    pub entries: Vec<AccessedAddressEntry>,
}

/// Live execute-breakpoint session that collects every unique memory address
/// accessed by a single instruction ("Find out what addresses this instruction
/// accesses").
pub struct InstructionAddressWatcher {
    instruction_address: u64,
    instruction: String,
    module_offset: Option<String>,
    suggested_kind: Kind,
    displacement: i64,
    #[cfg(target_os = "linux")]
    inner: cheat_star_ptrace::AddressWatcher,
}

impl InstructionAddressWatcher {
    /// Return a point-in-time snapshot of all unique addresses accessed so far.
    pub fn hits(&self) -> InstructionWatchReport {
        #[cfg(target_os = "linux")]
        {
            let snap = self.inner.hits();
            let entries = snap
                .hits
                .into_iter()
                .map(|h| AccessedAddressEntry {
                    address: h.address,
                    base: h.base,
                    count: h.count,
                    last_tid: h.last_tid,
                    registers: h.registers.into(),
                })
                .collect();
            InstructionWatchReport {
                instruction_address: self.instruction_address,
                instruction: self.instruction.clone(),
                module_offset: self.module_offset.clone(),
                suggested_kind: self.suggested_kind,
                displacement: self.displacement,
                active: snap.active,
                total_hits: snap.total_hits,
                truncated: snap.truncated,
                error: snap.error,
                entries,
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            InstructionWatchReport {
                instruction_address: self.instruction_address,
                instruction: self.instruction.clone(),
                module_offset: self.module_offset.clone(),
                suggested_kind: self.suggested_kind,
                displacement: self.displacement,
                active: false,
                total_hits: 0,
                truncated: false,
                error: Some("Hardware watchpoints are only supported on Linux".into()),
                entries: Vec::new(),
            }
        }
    }

    /// Clear hardware debug registers on every tracked thread and detach cleanly.
    pub fn stop(&mut self) -> Result<()> {
        #[cfg(target_os = "linux")]
        {
            self.inner.stop().map_err(super::remote::map_ptrace_error)?;
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn iced_reg_to_gp(reg: Register) -> Option<cheat_star_ptrace::GpReg> {
    use cheat_star_ptrace::GpReg;
    match reg {
        Register::RAX => Some(GpReg::Rax),
        Register::RBX => Some(GpReg::Rbx),
        Register::RCX => Some(GpReg::Rcx),
        Register::RDX => Some(GpReg::Rdx),
        Register::RSI => Some(GpReg::Rsi),
        Register::RDI => Some(GpReg::Rdi),
        Register::RBP => Some(GpReg::Rbp),
        Register::RSP => Some(GpReg::Rsp),
        Register::R8 => Some(GpReg::R8),
        Register::R9 => Some(GpReg::R9),
        Register::R10 => Some(GpReg::R10),
        Register::R11 => Some(GpReg::R11),
        Register::R12 => Some(GpReg::R12),
        Register::R13 => Some(GpReg::R13),
        Register::R14 => Some(GpReg::R14),
        Register::R15 => Some(GpReg::R15),
        Register::EAX => Some(GpReg::Eax),
        Register::EBX => Some(GpReg::Ebx),
        Register::ECX => Some(GpReg::Ecx),
        Register::EDX => Some(GpReg::Edx),
        Register::ESI => Some(GpReg::Esi),
        Register::EDI => Some(GpReg::Edi),
        Register::EBP => Some(GpReg::Ebp),
        Register::ESP => Some(GpReg::Esp),
        Register::R8D => Some(GpReg::R8d),
        Register::R9D => Some(GpReg::R9d),
        Register::R10D => Some(GpReg::R10d),
        Register::R11D => Some(GpReg::R11d),
        Register::R12D => Some(GpReg::R12d),
        Register::R13D => Some(GpReg::R13d),
        Register::R14D => Some(GpReg::R14d),
        Register::R15D => Some(GpReg::R15d),
        Register::AX => Some(GpReg::Ax),
        Register::BX => Some(GpReg::Bx),
        Register::CX => Some(GpReg::Cx),
        Register::DX => Some(GpReg::Dx),
        Register::SI => Some(GpReg::Si),
        Register::DI => Some(GpReg::Di),
        Register::BP => Some(GpReg::Bp),
        Register::SP => Some(GpReg::Sp),
        Register::AL => Some(GpReg::Al),
        _ => None,
    }
}

fn suggested_kind_for_instruction(insn: &IcedInstruction, bitness: u32) -> Kind {
    let explicit = (0..insn.op_count()).any(|i| insn.op_kind(i) == OpKind::Memory);
    if !explicit && let Some((_, width)) = stack_slot(insn, bitness) {
        return match width {
            2 => Kind::U16,
            4 => Kind::U32,
            _ => Kind::U64,
        };
    }
    // The string instruction `movsd` shares its mnemonic with the SSE one.
    if insn.code() == Code::Movsd_m32_m32 {
        return Kind::I32;
    }
    if matches!(
        insn.mnemonic(),
        Mnemonic::Movss
            | Mnemonic::Addss
            | Mnemonic::Subss
            | Mnemonic::Mulss
            | Mnemonic::Divss
            | Mnemonic::Minss
            | Mnemonic::Maxss
            | Mnemonic::Sqrtss
            | Mnemonic::Comiss
            | Mnemonic::Ucomiss
            | Mnemonic::Cvtss2sd
            | Mnemonic::Cvtss2si
            | Mnemonic::Cvttss2si
            | Mnemonic::Vmovss
            | Mnemonic::Vaddss
            | Mnemonic::Vsubss
            | Mnemonic::Vmulss
            | Mnemonic::Vdivss
            | Mnemonic::Vcomiss
            | Mnemonic::Vucomiss
    ) {
        return Kind::F32;
    }
    if matches!(
        insn.mnemonic(),
        Mnemonic::Movsd
            | Mnemonic::Addsd
            | Mnemonic::Subsd
            | Mnemonic::Mulsd
            | Mnemonic::Divsd
            | Mnemonic::Minsd
            | Mnemonic::Maxsd
            | Mnemonic::Sqrtsd
            | Mnemonic::Comisd
            | Mnemonic::Ucomisd
            | Mnemonic::Cvtsd2ss
            | Mnemonic::Cvtsd2si
            | Mnemonic::Cvttsd2si
            | Mnemonic::Vmovsd
            | Mnemonic::Vaddsd
            | Mnemonic::Vsubsd
            | Mnemonic::Vmulsd
            | Mnemonic::Vdivsd
            | Mnemonic::Vcomisd
            | Mnemonic::Vucomisd
    ) {
        return Kind::F64;
    }
    match insn.memory_size() {
        MemorySize::Float32 | MemorySize::Packed128_Float32 | MemorySize::Packed256_Float32 => {
            Kind::F32
        }
        MemorySize::Float64 | MemorySize::Packed128_Float64 | MemorySize::Packed256_Float64 => {
            Kind::F64
        }
        MemorySize::UInt8 => Kind::U8,
        MemorySize::Int8 => Kind::I8,
        MemorySize::UInt16 => Kind::U16,
        MemorySize::Int16 => Kind::I16,
        MemorySize::UInt32 | MemorySize::Int32 | MemorySize::DwordOffset => Kind::I32,
        MemorySize::UInt64 | MemorySize::Int64 | MemorySize::QwordOffset => Kind::I64,
        _ => Kind::I32,
    }
}

/// Stack slot used by an instruction without a memory operand: its distance
/// from `RSP` (from `RBP` for `leave`) and its width.
fn stack_slot(insn: &IcedInstruction, bitness: u32) -> Option<(i64, u8)> {
    let word = if bitness == 32 { 4 } else { 8 };
    // Only these can move two bytes instead of a whole word.
    let width = match insn.code() {
        Code::Push_r16
        | Code::Push_imm16
        | Code::Pushw_imm8
        | Code::Pushfw
        | Code::Pushw_FS
        | Code::Pushw_GS
        | Code::Pop_r16
        | Code::Popfw
        | Code::Popw_FS
        | Code::Popw_GS => 2,
        _ => word,
    };
    match insn.mnemonic() {
        Mnemonic::Push
        | Mnemonic::Pushf
        | Mnemonic::Pushfd
        | Mnemonic::Pushfq
        | Mnemonic::Call
        | Mnemonic::Enter => Some((-i64::from(width), width)),
        Mnemonic::Pop
        | Mnemonic::Popf
        | Mnemonic::Popfd
        | Mnemonic::Popfq
        | Mnemonic::Ret
        | Mnemonic::Leave => Some((0, width)),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn reg_address_size(reg: Register) -> Option<u8> {
    match reg {
        Register::RAX
        | Register::RBX
        | Register::RCX
        | Register::RDX
        | Register::RSI
        | Register::RDI
        | Register::RBP
        | Register::RSP
        | Register::R8
        | Register::R9
        | Register::R10
        | Register::R11
        | Register::R12
        | Register::R13
        | Register::R14
        | Register::R15
        | Register::RIP => Some(64),
        Register::EAX
        | Register::EBX
        | Register::ECX
        | Register::EDX
        | Register::ESI
        | Register::EDI
        | Register::EBP
        | Register::ESP
        | Register::R8D
        | Register::R9D
        | Register::R10D
        | Register::R11D
        | Register::R12D
        | Register::R13D
        | Register::R14D
        | Register::R15D
        | Register::EIP => Some(32),
        Register::AX
        | Register::BX
        | Register::CX
        | Register::DX
        | Register::SI
        | Register::DI
        | Register::BP
        | Register::SP => Some(16),
        _ => None,
    }
}

/// Extracts the memory operand formula and suggested display `Kind` from a
/// decoded x86/x86-64 instruction. Supports standard `[base + index*scale + disp]`,
/// `RIP`/`EIP`-relative, `FS`/`GS` segment overrides, string instructions, and
/// implicit stack accesses (`PUSH`/`POP`/`CALL`/`RET`/`ENTER`/`LEAVE`). `LEA` and
/// `NOP` only name an address. Gather and scatter use several at once.
#[cfg(target_os = "linux")]
pub(crate) fn extract_memory_operand(
    insn: &IcedInstruction,
    bitness: u32,
) -> Option<(cheat_star_ptrace::MemoryOperand, Kind)> {
    use cheat_star_ptrace::{GpReg, MemoryOperand, SegmentReg};

    if matches!(insn.mnemonic(), Mnemonic::Lea | Mnemonic::Nop) || insn.is_vsib() {
        return None;
    }
    let suggested = suggested_kind_for_instruction(insn, bitness);
    let default_addr_size = if bitness == 32 { 32u8 } else { 64u8 };
    let segment = match insn.segment_prefix() {
        Register::FS => SegmentReg::Fs,
        Register::GS => SegmentReg::Gs,
        _ => SegmentReg::None,
    };

    for i in 0..insn.op_count() {
        match insn.op_kind(i) {
            OpKind::Memory => {
                if insn.is_ip_rel_memory_operand() {
                    let addr_size = if insn.memory_base() == Register::EIP {
                        32
                    } else {
                        64
                    };
                    let rel = insn.ip_rel_memory_address().wrapping_sub(insn.next_ip()) as i64;
                    return Some((
                        MemoryOperand {
                            base: None,
                            index: None,
                            scale: 1,
                            displacement: rel,
                            segment,
                            address_size: addr_size,
                            ip_relative: true,
                            instruction_len: insn.len() as u8,
                        },
                        suggested,
                    ));
                }

                let base_reg = insn.memory_base();
                let index_reg = insn.memory_index();
                let base = if base_reg == Register::None {
                    None
                } else {
                    Some(iced_reg_to_gp(base_reg)?)
                };
                let index = if index_reg == Register::None {
                    None
                } else {
                    Some(iced_reg_to_gp(index_reg)?)
                };
                let addr_size = reg_address_size(base_reg)
                    .or_else(|| reg_address_size(index_reg))
                    .unwrap_or(default_addr_size);
                let scale = match insn.memory_index_scale() {
                    1 | 2 | 4 | 8 => insn.memory_index_scale() as u8,
                    _ => 1,
                };
                let raw_disp = insn.memory_displacement64();
                // For 32-bit base-relative operands (e.g. `[eax - 0x10]`), sign-extend
                // the 32-bit displacement so UI display shows `-10h` instead of `+FFFFFFF0h`.
                let displacement = if addr_size == 32 && (base.is_some() || index.is_some()) {
                    i64::from(raw_disp as u32 as i32)
                } else {
                    raw_disp as i64
                };
                return Some((
                    MemoryOperand {
                        base,
                        index,
                        scale,
                        displacement,
                        segment,
                        address_size: addr_size,
                        ip_relative: false,
                        instruction_len: insn.len() as u8,
                    },
                    suggested,
                ));
            }
            OpKind::MemorySegSI => {
                return Some((
                    MemoryOperand {
                        base: Some(GpReg::Si),
                        index: None,
                        scale: 1,
                        displacement: 0,
                        segment,
                        address_size: 16,
                        ip_relative: false,
                        instruction_len: insn.len() as u8,
                    },
                    suggested,
                ));
            }
            OpKind::MemorySegESI => {
                return Some((
                    MemoryOperand {
                        base: Some(GpReg::Esi),
                        index: None,
                        scale: 1,
                        displacement: 0,
                        segment,
                        address_size: 32,
                        ip_relative: false,
                        instruction_len: insn.len() as u8,
                    },
                    suggested,
                ));
            }
            OpKind::MemorySegRSI => {
                return Some((
                    MemoryOperand {
                        base: Some(GpReg::Rsi),
                        index: None,
                        scale: 1,
                        displacement: 0,
                        segment,
                        address_size: 64,
                        ip_relative: false,
                        instruction_len: insn.len() as u8,
                    },
                    suggested,
                ));
            }
            OpKind::MemorySegDI | OpKind::MemoryESDI => {
                return Some((
                    MemoryOperand {
                        base: Some(GpReg::Di),
                        index: None,
                        scale: 1,
                        displacement: 0,
                        segment: SegmentReg::None,
                        address_size: 16,
                        ip_relative: false,
                        instruction_len: insn.len() as u8,
                    },
                    suggested,
                ));
            }
            OpKind::MemorySegEDI | OpKind::MemoryESEDI => {
                return Some((
                    MemoryOperand {
                        base: Some(GpReg::Edi),
                        index: None,
                        scale: 1,
                        displacement: 0,
                        segment: SegmentReg::None,
                        address_size: 32,
                        ip_relative: false,
                        instruction_len: insn.len() as u8,
                    },
                    suggested,
                ));
            }
            OpKind::MemorySegRDI | OpKind::MemoryESRDI => {
                return Some((
                    MemoryOperand {
                        base: Some(GpReg::Rdi),
                        index: None,
                        scale: 1,
                        displacement: 0,
                        segment: SegmentReg::None,
                        address_size: 64,
                        ip_relative: false,
                        instruction_len: insn.len() as u8,
                    },
                    suggested,
                ));
            }
            _ => {}
        }
    }

    // Implicit stack memory accesses when no explicit memory operand exists.
    let (displacement, _) = stack_slot(insn, bitness)?;
    let base = match (insn.mnemonic(), bitness) {
        (Mnemonic::Leave, 32) => GpReg::Ebp,
        (Mnemonic::Leave, _) => GpReg::Rbp,
        (_, 32) => GpReg::Esp,
        _ => GpReg::Rsp,
    };
    Some((
        MemoryOperand {
            base: Some(base),
            index: None,
            scale: 1,
            displacement,
            segment: SegmentReg::None,
            address_size: default_addr_size,
            ip_relative: false,
            instruction_len: insn.len() as u8,
        },
        suggested,
    ))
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

    /// Start an execute hardware breakpoint on `instruction_address` and record
    /// every unique effective memory address accessed by that instruction across
    /// all current and future threads ("Find out what addresses this instruction
    /// accesses").
    pub fn watch_instruction_addresses(
        &self,
        instruction_address: u64,
    ) -> Result<InstructionAddressWatcher> {
        ensure!(
            instruction_address != 0,
            "Instruction address must be non-zero"
        );
        #[cfg(not(target_os = "linux"))]
        {
            return Err(super::AccessError::Unsupported(
                "Hardware watchpoints are only supported on Linux".into(),
            )
            .into());
        }

        #[cfg(target_os = "linux")]
        {
            self.process.check()?;
            let bitness = self.pointer_width().map(|w| (w * 8) as u32).unwrap_or(64);
            let bytes = read_head_at_rip(&self.memory, instruction_address, EXEC_HEAD_BYTES);
            ensure!(
                !bytes.is_empty(),
                super::AccessError::Missing(instruction_address)
            );
            let mut decoder =
                Decoder::with_ip(bitness, &bytes, instruction_address, DecoderOptions::NONE);
            let mut raw = IcedInstruction::default();
            decoder.decode_out(&mut raw);
            ensure!(
                raw.code() != Code::INVALID,
                "Invalid instruction at {instruction_address:X}"
            );
            let mut formatter = IntelFormatter::new();
            let mut instruction = String::new();
            formatter.format(&raw, &mut instruction);

            let (operand, suggested_kind) =
                extract_memory_operand(&raw, bitness).ok_or_else(|| {
                    if raw.is_vsib() {
                        anyhow::anyhow!(
                            "Instruction accesses several addresses at once · {instruction}"
                        )
                    } else {
                        anyhow::anyhow!("Instruction does not access memory · {instruction}")
                    }
                })?;

            let modules = self.modules().unwrap_or_default();
            let module_offset = format_module_offset(&modules, instruction_address);
            let mut inner = cheat_star_ptrace::AddressWatcher::start(
                self.process.pid,
                instruction_address,
                operand,
                DEFAULT_MAX_UNIQUE_ADDRESSES,
            )
            .map_err(super::remote::map_ptrace_error)?;

            if let Err(err) = self.process.check() {
                let _ = inner.stop();
                return Err(err);
            }

            Ok(InstructionAddressWatcher {
                instruction_address,
                instruction,
                module_offset,
                suggested_kind,
                displacement: operand.displacement,
                inner,
            })
        }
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

    #[cfg(target_os = "linux")]
    #[test]
    fn extract_memory_operand_decodes_sib_float_ip_rel_32bit_stack_and_rejects_reg_only() {
        use cheat_star_ptrace::{GpReg, Registers};

        let decode = |bytes: &[u8], ip: u64, bitness: u32| {
            let mut dec = Decoder::with_ip(bitness, bytes, ip, DecoderOptions::NONE);
            let mut insn = IcedInstruction::default();
            dec.decode_out(&mut insn);
            assert_ne!(insn.code(), Code::INVALID);
            extract_memory_operand(&insn, bitness)
        };

        // 1. 64-bit `mov [rbx + rax*4 + 0x18], edx` -> 89 54 83 18
        let (op, kind) = decode(&[0x89, 0x54, 0x83, 0x18], 0x40_1000, 64).unwrap();
        assert_eq!(kind, Kind::I32);
        assert_eq!(op.base, Some(GpReg::Rbx));
        assert_eq!(op.index, Some(GpReg::Rax));
        assert_eq!(op.scale, 4);
        assert_eq!(op.displacement, 0x18);
        let regs = Registers {
            rbx: 0x1000_0000,
            rax: 3,
            ..Registers::default()
        };
        assert_eq!(op.evaluate(&regs, 0, 0), (0x1000_0024, Some(0x1000_0000)));

        // 2. 64-bit `addss xmm0, dword ptr [rcx + 0x120]` -> F3 0F 58 81 20 01 00 00
        let (op_f32, kind_f32) = decode(
            &[0xF3, 0x0F, 0x58, 0x81, 0x20, 0x01, 0x00, 0x00],
            0x40_1000,
            64,
        )
        .unwrap();
        assert_eq!(kind_f32, Kind::F32);
        assert_eq!(op_f32.base, Some(GpReg::Rcx));
        assert_eq!(op_f32.displacement, 0x120);

        // 3. 64-bit `movsd qword ptr [rdi + 0x08], xmm1` -> F2 0F 11 4F 08
        let (op_f64, kind_f64) = decode(&[0xF2, 0x0F, 0x11, 0x4F, 0x08], 0x40_1000, 64).unwrap();
        assert_eq!(kind_f64, Kind::F64);
        assert_eq!(op_f64.base, Some(GpReg::Rdi));
        assert_eq!(op_f64.displacement, 0x08);

        // 4. 64-bit RIP-relative `mov [rip + 0x100], eax` -> 89 05 00 01 00 00 (len=6)
        let (op_rip, kind_rip) =
            decode(&[0x89, 0x05, 0x00, 0x01, 0x00, 0x00], 0x0001_4000_1000, 64).unwrap();
        assert_eq!(kind_rip, Kind::I32);
        assert!(op_rip.ip_relative);
        let regs_rip = Registers {
            rip: 0x0001_4000_1000,
            ..Registers::default()
        };
        assert_eq!(op_rip.evaluate(&regs_rip, 0, 0), (0x0001_4000_1106, None));

        // 5. 32-bit `mov [esi - 0x10], eax` -> 89 46 F0
        let (op32, kind32) = decode(&[0x89, 0x46, 0xF0], 0x0040_1000, 32).unwrap();
        assert_eq!(kind32, Kind::I32);
        assert_eq!(op32.base, Some(GpReg::Esi));
        assert_eq!(op32.address_size, 32);
        assert_eq!(op32.displacement, -0x10);
        let regs32 = Registers {
            rsi: 0xDEAD_0000_1234_5670,
            ..Registers::default()
        };
        assert_eq!(
            op32.evaluate(&regs32, 0, 0),
            (0x1234_5660, Some(0x1234_5670))
        );

        // 6. Implicit stack access: `push rbx` -> 53
        let (op_push, kind_push) = decode(&[0x53], 0x40_1000, 64).unwrap();
        assert_eq!(kind_push, Kind::U64);
        assert_eq!(op_push.base, Some(GpReg::Rsp));
        assert_eq!(op_push.displacement, -8);

        for (bytes, bitness, base, displacement, kind) in [
            // String `movsd`, with and without `rep`: not the SSE instruction.
            (&[0xF3, 0xA5][..], 64, GpReg::Rdi, 0, Kind::I32),
            (&[0xA4], 64, GpReg::Rdi, 0, Kind::U8),
            (&[0xC9], 64, GpReg::Rbp, 0, Kind::U64),
            (&[0xC9], 32, GpReg::Ebp, 0, Kind::U32),
            (&[0xE8, 0, 0, 0, 0], 64, GpReg::Rsp, -8, Kind::U64),
            (&[0xFF, 0xD0], 32, GpReg::Esp, -4, Kind::U32),
            (&[0x66, 0x50], 64, GpReg::Rsp, -2, Kind::U16),
            (&[0xC2, 0x08, 0x00], 64, GpReg::Rsp, 0, Kind::U64),
        ] {
            let (op, found) = decode(bytes, 0x40_1000, bitness).unwrap();
            assert_eq!(
                (op.base, op.displacement, found),
                (Some(base), displacement, kind),
                "{bytes:X?}"
            );
        }
        // `xlatb` reads [rbx + al].
        let (xlat, _) = decode(&[0xD7], 0x40_1000, 64).unwrap();
        let regs = Registers {
            rbx: 0x5000,
            rax: 0xFF12,
            ..Registers::default()
        };
        assert_eq!(xlat.evaluate(&regs, 0, 0), (0x5012, Some(0x5000)));
        // `lea` and `nop [mem]` never access the address; gather uses several.
        for bytes in [
            &[0x48, 0x8D, 0x43, 0x10][..],
            &[0x0F, 0x1F, 0x40, 0x00],
            &[0xC4, 0xE2, 0x69, 0x92, 0x04, 0x88],
        ] {
            assert!(decode(bytes, 0x40_1000, 64).is_none(), "{bytes:X?}");
        }

        // 7. Register-only instruction `add eax, ebx` -> 01 D8 has no memory operand.
        assert!(decode(&[0x01, 0xD8], 0x40_1000, 64).is_none());
    }
}
