//! Pure-Rust x86/x86-64 instruction parser and encoder powered by `iced-x86`.
//! Supports Intel syntax with Cheat Engine numeric conventions (hex default,
//! `#` decimal prefix, `$` / `0x` / `h` hex forms) and multi-pass label
//! resolution via `iced_x86::BlockEncoder`.
use anyhow::{Context, Result, anyhow, bail, ensure};
use iced_x86::{
    BlockEncoder, BlockEncoderOptions, Code, Instruction, InstructionBlock, MemoryOperand, OpKind,
    Register, RepPrefixKind,
};
use std::collections::{BTreeMap, BTreeSet};

const MAX_BLOCK_BYTES: usize = 64 * 1024;
const MAX_RELAX_PASSES: usize = 16;

/// One item in an assembly block passed to [`assemble_block`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AsmItem {
    /// Local label definition placed at the current cursor IP.
    Label(String),
    /// Intel/CE-syntax x86/x86-64 instruction text.
    Instruction(String),
    /// Pre-decoded `iced-x86` instruction to be re-encoded at the current IP
    /// (used by Auto Assembler `reassemble(addr)`).
    RawInstruction(Instruction),
    /// Literal pre-encoded bytes (e.g. `db`/`readmem`).
    Bytes(Vec<u8>),
    /// Deferred integer data item whose expression may reference local labels.
    DataExpr { width: usize, expr: String },
    /// Repeats `fill` until the address is a multiple of `boundary`.
    Align { boundary: u64, fill: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RegClass {
    Gpr8,
    Gpr16,
    Gpr32,
    Gpr64,
    Xmm,
    Ymm,
    St,
    Rip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SizeHint {
    Byte,
    Word,
    Dword,
    Qword,
    Tbyte,
    Xmmword,
    Ymmword,
}

impl SizeHint {
    fn bits(self) -> u32 {
        match self {
            Self::Byte => 8,
            Self::Word => 16,
            Self::Dword => 32,
            Self::Qword => 64,
            Self::Tbyte => 80,
            Self::Xmmword => 128,
            Self::Ymmword => 256,
        }
    }
}

#[derive(Clone, Debug)]
struct MemSpec {
    size: Option<SizeHint>,
    base: Register,
    index: Register,
    scale: u32,
    disp: i64,
    /// True when the user wrote `[rip+disp]` (displacement relative to next-IP)
    /// rather than `[symbol]` (target virtual address).
    explicit_rip_disp: bool,
    /// True when the user wrote a displacement-only memory operand (`[addr]` or `[sym]`).
    has_disp: bool,
    /// True when a displacement-only operand was symbolic (prefer RIP-relative on x64).
    symbolic_disp: bool,
}

#[derive(Clone, Debug)]
enum Operand {
    Reg(Register, RegClass),
    Mem(MemSpec),
    Imm(i64),
}

fn validate_bitness(bitness: u32) -> Result<()> {
    ensure!(
        matches!(bitness, 32 | 64),
        "Unsupported architecture bitness {bitness}; expected 32 or 64"
    );
    Ok(())
}

fn parse_register(token: &str, bitness: u32) -> Result<Option<(Register, RegClass)>> {
    let lower = token.to_ascii_lowercase();
    let found = match lower.as_str() {
        // 8-bit
        "al" => (Register::AL, RegClass::Gpr8, false),
        "cl" => (Register::CL, RegClass::Gpr8, false),
        "dl" => (Register::DL, RegClass::Gpr8, false),
        "bl" => (Register::BL, RegClass::Gpr8, false),
        "ah" => (Register::AH, RegClass::Gpr8, false),
        "ch" => (Register::CH, RegClass::Gpr8, false),
        "dh" => (Register::DH, RegClass::Gpr8, false),
        "bh" => (Register::BH, RegClass::Gpr8, false),
        "spl" => (Register::SPL, RegClass::Gpr8, true),
        "bpl" => (Register::BPL, RegClass::Gpr8, true),
        "sil" => (Register::SIL, RegClass::Gpr8, true),
        "dil" => (Register::DIL, RegClass::Gpr8, true),
        "r8b" | "r8l" => (Register::R8L, RegClass::Gpr8, true),
        "r9b" | "r9l" => (Register::R9L, RegClass::Gpr8, true),
        "r10b" | "r10l" => (Register::R10L, RegClass::Gpr8, true),
        "r11b" | "r11l" => (Register::R11L, RegClass::Gpr8, true),
        "r12b" | "r12l" => (Register::R12L, RegClass::Gpr8, true),
        "r13b" | "r13l" => (Register::R13L, RegClass::Gpr8, true),
        "r14b" | "r14l" => (Register::R14L, RegClass::Gpr8, true),
        "r15b" | "r15l" => (Register::R15L, RegClass::Gpr8, true),
        // 16-bit
        "ax" => (Register::AX, RegClass::Gpr16, false),
        "cx" => (Register::CX, RegClass::Gpr16, false),
        "dx" => (Register::DX, RegClass::Gpr16, false),
        "bx" => (Register::BX, RegClass::Gpr16, false),
        "sp" => (Register::SP, RegClass::Gpr16, false),
        "bp" => (Register::BP, RegClass::Gpr16, false),
        "si" => (Register::SI, RegClass::Gpr16, false),
        "di" => (Register::DI, RegClass::Gpr16, false),
        "r8w" => (Register::R8W, RegClass::Gpr16, true),
        "r9w" => (Register::R9W, RegClass::Gpr16, true),
        "r10w" => (Register::R10W, RegClass::Gpr16, true),
        "r11w" => (Register::R11W, RegClass::Gpr16, true),
        "r12w" => (Register::R12W, RegClass::Gpr16, true),
        "r13w" => (Register::R13W, RegClass::Gpr16, true),
        "r14w" => (Register::R14W, RegClass::Gpr16, true),
        "r15w" => (Register::R15W, RegClass::Gpr16, true),
        // 32-bit
        "eax" => (Register::EAX, RegClass::Gpr32, false),
        "ecx" => (Register::ECX, RegClass::Gpr32, false),
        "edx" => (Register::EDX, RegClass::Gpr32, false),
        "ebx" => (Register::EBX, RegClass::Gpr32, false),
        "esp" => (Register::ESP, RegClass::Gpr32, false),
        "ebp" => (Register::EBP, RegClass::Gpr32, false),
        "esi" => (Register::ESI, RegClass::Gpr32, false),
        "edi" => (Register::EDI, RegClass::Gpr32, false),
        "r8d" => (Register::R8D, RegClass::Gpr32, true),
        "r9d" => (Register::R9D, RegClass::Gpr32, true),
        "r10d" => (Register::R10D, RegClass::Gpr32, true),
        "r11d" => (Register::R11D, RegClass::Gpr32, true),
        "r12d" => (Register::R12D, RegClass::Gpr32, true),
        "r13d" => (Register::R13D, RegClass::Gpr32, true),
        "r14d" => (Register::R14D, RegClass::Gpr32, true),
        "r15d" => (Register::R15D, RegClass::Gpr32, true),
        // 64-bit
        "rax" => (Register::RAX, RegClass::Gpr64, true),
        "rcx" => (Register::RCX, RegClass::Gpr64, true),
        "rdx" => (Register::RDX, RegClass::Gpr64, true),
        "rbx" => (Register::RBX, RegClass::Gpr64, true),
        "rsp" => (Register::RSP, RegClass::Gpr64, true),
        "rbp" => (Register::RBP, RegClass::Gpr64, true),
        "rsi" => (Register::RSI, RegClass::Gpr64, true),
        "rdi" => (Register::RDI, RegClass::Gpr64, true),
        "r8" => (Register::R8, RegClass::Gpr64, true),
        "r9" => (Register::R9, RegClass::Gpr64, true),
        "r10" => (Register::R10, RegClass::Gpr64, true),
        "r11" => (Register::R11, RegClass::Gpr64, true),
        "r12" => (Register::R12, RegClass::Gpr64, true),
        "r13" => (Register::R13, RegClass::Gpr64, true),
        "r14" => (Register::R14, RegClass::Gpr64, true),
        "r15" => (Register::R15, RegClass::Gpr64, true),
        "rip" => (Register::RIP, RegClass::Rip, true),
        // XMM
        "xmm0" => (Register::XMM0, RegClass::Xmm, false),
        "xmm1" => (Register::XMM1, RegClass::Xmm, false),
        "xmm2" => (Register::XMM2, RegClass::Xmm, false),
        "xmm3" => (Register::XMM3, RegClass::Xmm, false),
        "xmm4" => (Register::XMM4, RegClass::Xmm, false),
        "xmm5" => (Register::XMM5, RegClass::Xmm, false),
        "xmm6" => (Register::XMM6, RegClass::Xmm, false),
        "xmm7" => (Register::XMM7, RegClass::Xmm, false),
        "xmm8" => (Register::XMM8, RegClass::Xmm, true),
        "xmm9" => (Register::XMM9, RegClass::Xmm, true),
        "xmm10" => (Register::XMM10, RegClass::Xmm, true),
        "xmm11" => (Register::XMM11, RegClass::Xmm, true),
        "xmm12" => (Register::XMM12, RegClass::Xmm, true),
        "xmm13" => (Register::XMM13, RegClass::Xmm, true),
        "xmm14" => (Register::XMM14, RegClass::Xmm, true),
        "xmm15" => (Register::XMM15, RegClass::Xmm, true),
        // YMM (AVX 256-bit)
        "ymm0" => (Register::YMM0, RegClass::Ymm, false),
        "ymm1" => (Register::YMM1, RegClass::Ymm, false),
        "ymm2" => (Register::YMM2, RegClass::Ymm, false),
        "ymm3" => (Register::YMM3, RegClass::Ymm, false),
        "ymm4" => (Register::YMM4, RegClass::Ymm, false),
        "ymm5" => (Register::YMM5, RegClass::Ymm, false),
        "ymm6" => (Register::YMM6, RegClass::Ymm, false),
        "ymm7" => (Register::YMM7, RegClass::Ymm, false),
        "ymm8" => (Register::YMM8, RegClass::Ymm, true),
        "ymm9" => (Register::YMM9, RegClass::Ymm, true),
        "ymm10" => (Register::YMM10, RegClass::Ymm, true),
        "ymm11" => (Register::YMM11, RegClass::Ymm, true),
        "ymm12" => (Register::YMM12, RegClass::Ymm, true),
        "ymm13" => (Register::YMM13, RegClass::Ymm, true),
        "ymm14" => (Register::YMM14, RegClass::Ymm, true),
        "ymm15" => (Register::YMM15, RegClass::Ymm, true),
        // x87 FPU stack
        "st" | "st0" | "st(0)" => (Register::ST0, RegClass::St, false),
        "st1" | "st(1)" => (Register::ST1, RegClass::St, false),
        "st2" | "st(2)" => (Register::ST2, RegClass::St, false),
        "st3" | "st(3)" => (Register::ST3, RegClass::St, false),
        "st4" | "st(4)" => (Register::ST4, RegClass::St, false),
        "st5" | "st(5)" => (Register::ST5, RegClass::St, false),
        "st6" | "st(6)" => (Register::ST6, RegClass::St, false),
        "st7" | "st(7)" => (Register::ST7, RegClass::St, false),
        _ => return Ok(None),
    };
    if found.2 && bitness != 64 {
        bail!("Register '{token}' requires 64-bit mode");
    }
    Ok(Some((found.0, found.1)))
}

fn parse_number_atom(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(dec) = s.strip_prefix('#') {
        if dec.is_empty() || !dec.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        return dec.parse::<u64>().ok();
    }
    if let Some(hex) = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .or_else(|| s.strip_prefix('$'))
    {
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        return u64::from_str_radix(hex, 16).ok();
    }
    if let Some(hex) = s.strip_suffix('h').or_else(|| s.strip_suffix('H'))
        && !hex.is_empty()
        && hex.as_bytes()[0].is_ascii_digit()
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return u64::from_str_radix(hex, 16).ok();
    }
    if s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return u64::from_str_radix(s, 16).ok();
    }
    None
}

fn lookup_symbol(
    name: &str,
    symbols: &BTreeMap<String, u64>,
    fallback_labels: Option<(&BTreeSet<String>, u64)>,
) -> Option<u64> {
    let key = name.trim().to_ascii_lowercase();
    if let Some(&addr) = symbols.get(&key) {
        return Some(addr);
    }
    if let Some((labels, default_ip)) = fallback_labels
        && labels.contains(&key)
    {
        return Some(default_ip);
    }
    None
}

/// Evaluate a CE integer/symbol additive expression (`a + b - c`), returning
/// `(value, used_symbol)`.
pub(crate) fn eval_expr(
    expr: &str,
    symbols: &BTreeMap<String, u64>,
    fallback_labels: Option<(&BTreeSet<String>, u64)>,
) -> Result<(i128, bool)> {
    let trimmed = expr.trim();
    ensure!(!trimmed.is_empty(), "Empty numeric expression");
    let mut acc: i128 = 0;
    let mut used_sym = false;
    let mut sign: i128 = 1;
    let bytes = trimmed.as_bytes();
    let mut i = 0usize;
    let mut expect_term = true;

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if expect_term {
            while i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
                if bytes[i] == b'-' {
                    sign = -sign;
                }
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
            }
            ensure!(i < bytes.len(), "Trailing operator in expression '{expr}'");
            let start = i;
            if bytes[i] == b'"' {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += 1;
                }
                ensure!(i < bytes.len(), "Unclosed quoted symbol in '{expr}'");
                i += 1;
            } else {
                while i < bytes.len()
                    && !bytes[i].is_ascii_whitespace()
                    && !matches!(bytes[i], b'+' | b'-')
                {
                    i += 1;
                }
            }
            let atom = trimmed[start..i].trim();
            let unquoted = atom
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(atom);
            let value = if atom.starts_with('"') {
                used_sym = true;
                lookup_symbol(unquoted, symbols, fallback_labels)
                    .with_context(|| format!("Unknown symbol '{unquoted}'"))?
            } else if atom.starts_with(['#', '$'])
                || atom.starts_with("0x")
                || atom.starts_with("0X")
                || atom.as_bytes()[0].is_ascii_digit()
            {
                parse_number_atom(atom)
                    .with_context(|| format!("Invalid numeric literal '{atom}'"))?
            } else if let Some(sym) = lookup_symbol(atom, symbols, fallback_labels) {
                used_sym = true;
                sym
            } else if let Some(num) = parse_number_atom(atom) {
                num
            } else {
                bail!("Unknown symbol or invalid literal '{atom}'");
            };
            acc = acc
                .checked_add(sign * i128::from(value))
                .context("Expression overflow")?;
            sign = 1;
            expect_term = false;
        } else {
            match bytes[i] {
                b'+' => {
                    sign = 1;
                    i += 1;
                    expect_term = true;
                }
                b'-' => {
                    sign = -1;
                    i += 1;
                    expect_term = true;
                }
                _ => bail!("Unexpected token in expression '{expr}'"),
            }
        }
    }
    ensure!(!expect_term, "Incomplete expression '{expr}'");
    ensure!(
        (i128::from(i64::MIN)..=i128::from(u64::MAX)).contains(&acc),
        "Expression out of range: {expr}"
    );
    Ok((acc, used_sym))
}

fn parse_size_hint(prefix: &str) -> Result<Option<SizeHint>> {
    let words: Vec<&str> = prefix.split_ascii_whitespace().collect();
    if words.is_empty() {
        return Ok(None);
    }
    let hint = match words[0].to_ascii_lowercase().as_str() {
        "byte" => SizeHint::Byte,
        "word" => SizeHint::Word,
        "dword" => SizeHint::Dword,
        "qword" => SizeHint::Qword,
        "tbyte" | "tword" => SizeHint::Tbyte,
        "xmmword" | "oword" | "dqword" => SizeHint::Xmmword,
        "ymmword" => SizeHint::Ymmword,
        other => bail!("Unknown memory size specifier '{other}'"),
    };
    match words.len() {
        1 => Ok(Some(hint)),
        2 if words[1].eq_ignore_ascii_case("ptr") => Ok(Some(hint)),
        _ => bail!("Invalid memory operand prefix '{prefix}'"),
    }
}

fn parse_memory_operand(
    raw: &str,
    bitness: u32,
    symbols: &BTreeMap<String, u64>,
    fallback_labels: Option<(&BTreeSet<String>, u64)>,
) -> Result<MemSpec> {
    let open = raw.find('[').context("Missing '[' in memory operand")?;
    let close = raw.rfind(']').context("Missing ']' in memory operand")?;
    ensure!(close > open, "Invalid memory brackets in '{raw}'");
    ensure!(
        raw[close + 1..].trim().is_empty(),
        "Unexpected text after ']' in '{raw}'"
    );
    let size = parse_size_hint(raw[..open].trim())?;
    let inner = raw[open + 1..close].trim();
    ensure!(!inner.is_empty(), "Empty memory operand '[]'");

    // Split `inner` into signed terms separated by `+` or `-` (outside quotes).
    let mut terms: Vec<(i64, &str)> = Vec::new();
    let bytes = inner.as_bytes();
    let mut i = 0usize;
    let mut sign = 1i64;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        while i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
            if bytes[i] == b'-' {
                sign = -sign;
            }
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
        }
        let start = i;
        let mut quoted = false;
        while i < bytes.len() {
            if bytes[i] == b'"' {
                quoted = !quoted;
            } else if !quoted && matches!(bytes[i], b'+' | b'-') {
                break;
            }
            i += 1;
        }
        let term = inner[start..i].trim();
        ensure!(!term.is_empty(), "Empty term in memory operand '{raw}'");
        terms.push((sign, term));
        sign = 1;
    }

    let mut base = Register::None;
    let mut index = Register::None;
    let mut scale = 1u32;
    let mut disp: i128 = 0;
    let mut has_disp = false;
    let mut symbolic_disp = false;

    for (term_sign, term) in terms {
        if let Some((lhs, rhs)) = term.split_once('*') {
            ensure!(
                term_sign > 0,
                "Scaled index cannot be subtracted in '{raw}'"
            );
            let lhs = lhs.trim();
            let rhs = rhs.trim();
            let (reg_tok, scale_tok) = if parse_register(lhs, bitness)?.is_some() {
                (lhs, rhs)
            } else {
                (rhs, lhs)
            };
            let Some((reg, class)) = parse_register(reg_tok, bitness)? else {
                bail!("Expected register in scaled term '{term}'");
            };
            ensure!(
                matches!(class, RegClass::Gpr32 | RegClass::Gpr64),
                "Invalid index register '{reg_tok}'"
            );
            ensure!(
                reg != Register::RSP && reg != Register::ESP,
                "ESP/RSP cannot be used as an index register"
            );
            let s = parse_number_atom(scale_tok)
                .with_context(|| format!("Invalid scale '{scale_tok}'"))?;
            ensure!(
                matches!(s, 1 | 2 | 4 | 8),
                "Scale must be 1, 2, 4, or 8 (got {s})"
            );
            ensure!(
                index == Register::None,
                "Multiple index registers in '{raw}'"
            );
            index = reg;
            scale = s as u32;
        } else if let Some((reg, class)) = parse_register(term, bitness)? {
            ensure!(term_sign > 0, "Register cannot be subtracted in '{raw}'");
            match class {
                RegClass::Rip => {
                    ensure!(
                        base == Register::None && index == Register::None,
                        "RIP cannot be combined with other registers"
                    );
                    base = Register::RIP;
                }
                RegClass::Gpr32 | RegClass::Gpr64 => {
                    if base == Register::None {
                        base = reg;
                    } else if index == Register::None {
                        if reg == Register::RSP || reg == Register::ESP {
                            ensure!(
                                base != Register::RSP && base != Register::ESP,
                                "ESP/RSP cannot be used as an index register"
                            );
                            // Swap so RSP/ESP stays as base.
                            index = base;
                            base = reg;
                        } else {
                            index = reg;
                        }
                        scale = 1;
                    } else {
                        bail!("Too many registers in memory operand '{raw}'");
                    }
                }
                _ => bail!("Invalid address register '{term}'"),
            }
        } else {
            let (val, used_sym) = eval_expr(term, symbols, fallback_labels)?;
            disp = disp
                .checked_add((term_sign as i128) * val)
                .context("Displacement overflow")?;
            has_disp = true;
            symbolic_disp |= used_sym;
        }
    }

    let explicit_rip_disp = base == Register::RIP;
    if explicit_rip_disp {
        ensure!(
            index == Register::None,
            "RIP-relative addressing cannot have an index register"
        );
    }
    if base != Register::None
        && index != Register::None
        && ((base.is_gpr64() && !index.is_gpr64()) || (base.is_gpr32() && !index.is_gpr32()))
    {
        bail!("Mismatched address register sizes in '{raw}'");
    }

    let max_disp = if bitness == 64 && base == Register::None && index == Register::None {
        i128::from(u64::MAX)
    } else {
        i128::from(i64::MAX)
    };
    ensure!(
        (i128::from(i64::MIN)..=max_disp).contains(&disp),
        "Displacement out of range: {raw}"
    );
    Ok(MemSpec {
        size,
        base,
        index,
        scale,
        disp: disp as i64,
        explicit_rip_disp,
        has_disp,
        symbolic_disp,
    })
}

impl MemSpec {
    fn to_iced(&self, ip: u64, bitness: u32, rip_insn_len: Option<u64>) -> Result<MemoryOperand> {
        if self.explicit_rip_disp {
            ensure!(
                bitness == 64,
                "RIP-relative addressing requires 64-bit mode"
            );
            ensure!(
                fits_i32(self.disp),
                "RIP-relative displacement {:X} out of signed 32-bit range",
                self.disp
            );
            let next_ip = ip.wrapping_add(rip_insn_len.unwrap_or(0));
            let target = next_ip.wrapping_add_signed(self.disp);
            return Ok(MemoryOperand::with_base_displ(Register::RIP, target as i64));
        }
        if self.base == Register::None && self.index == Register::None {
            if bitness == 32 {
                ensure!(
                    fits_u32_or_i32(self.disp),
                    "32-bit memory address {:X} out of range",
                    self.disp
                );
                return Ok(MemoryOperand::with_displ(self.disp as u64, 4));
            }
            // In 64-bit mode: `[symbol]` or large 64-bit addresses encode as
            // RIP-relative when within ±2GiB of `ip`; small 32-bit addresses
            // encode as absolute disp32 when non-symbolic (or out of RIP range).
            let target = self.disp as u64;
            let delta = (target as i128) - (ip as i128);
            let rip_ok = (i32::MIN as i128 + 16..=i32::MAX as i128 - 16).contains(&delta);
            if self.symbolic_disp && rip_ok {
                return Ok(MemoryOperand::with_base_displ(Register::RIP, target as i64));
            }
            if (i32::MIN as i64..=i32::MAX as i64).contains(&self.disp) {
                return Ok(MemoryOperand::with_displ(target, 4));
            }
            if rip_ok {
                return Ok(MemoryOperand::with_base_displ(Register::RIP, target as i64));
            }
            bail!("64-bit memory target {target:X} is out of RIP-relative range from {ip:X}");
        }
        if self.has_disp {
            if bitness == 64 {
                ensure!(
                    fits_i32(self.disp),
                    "Memory displacement {:X} out of signed 32-bit range",
                    self.disp
                );
            } else {
                ensure!(
                    fits_u32_or_i32(self.disp),
                    "Memory displacement {:X} out of 32-bit range",
                    self.disp
                );
            }
        }
        let displ_size = if !self.has_disp || self.disp == 0 {
            0
        } else if (i8::MIN as i64..=i8::MAX as i64).contains(&self.disp) {
            1
        } else if self.base.is_gpr64() {
            // iced takes the address size as a hint for a full displacement.
            8
        } else {
            4
        };
        if self.index == Register::None {
            Ok(MemoryOperand::new(
                self.base,
                Register::None,
                1,
                self.disp,
                displ_size,
                false,
                Register::None,
            ))
        } else {
            let dsize = if self.base == Register::None {
                4
            } else {
                displ_size
            };
            Ok(MemoryOperand::new(
                self.base,
                self.index,
                self.scale,
                self.disp,
                dsize,
                false,
                Register::None,
            ))
        }
    }
}

fn split_operands(rest: &str) -> Vec<&str> {
    if rest.trim().is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut brackets = 0usize;
    let mut quoted = false;
    for (i, b) in rest.bytes().enumerate() {
        match b {
            b'"' => quoted = !quoted,
            b'[' if !quoted => brackets += 1,
            b']' if !quoted => brackets = brackets.saturating_sub(1),
            b',' if !quoted && brackets == 0 => {
                out.push(rest[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(rest[start..].trim());
    out
}

/// Parse Cheat Engine typed immediate casts such as `(float)100`,
/// `(float)-1.5`, `(double)2.5`, or `(int)100` (decimal).
fn parse_typed_cast(raw: &str) -> Result<Option<(i64, bool)>> {
    let s = raw.trim();
    if !s.starts_with('(') {
        return Ok(None);
    }
    let Some(close) = s.find(')') else {
        return Ok(None);
    };
    let kind = s[1..close].trim().to_ascii_lowercase();
    let value = s[close + 1..].trim();
    match kind.as_str() {
        "float" => {
            ensure!(!value.is_empty(), "Missing value after '(float)'");
            let v: f32 = value
                .parse()
                .with_context(|| format!("Invalid float literal '{value}'"))?;
            Ok(Some((i64::from(v.to_bits()), false)))
        }
        "double" => {
            ensure!(!value.is_empty(), "Missing value after '(double)'");
            let v: f64 = value
                .parse()
                .with_context(|| format!("Invalid double literal '{value}'"))?;
            Ok(Some((v.to_bits() as i64, true)))
        }
        "int" => {
            ensure!(!value.is_empty(), "Missing value after '(int)'");
            let v: i64 = value
                .parse()
                .with_context(|| format!("Invalid integer literal '{value}'"))?;
            let is_wide = !(i32::MIN as i64..=u32::MAX as i64).contains(&v);
            Ok(Some((v, is_wide)))
        }
        _ => Ok(None),
    }
}

/// Emit Intel/AMD recommended multi-byte NOPs matching Cheat Engine's `nop N`.
fn encode_multibyte_nop(mut count: usize) -> Vec<u8> {
    const TABLE: [&[u8]; 9] = [
        &[0x90],
        &[0x66, 0x90],
        &[0x0F, 0x1F, 0x00],
        &[0x0F, 0x1F, 0x40, 0x00],
        &[0x0F, 0x1F, 0x44, 0x00, 0x00],
        &[0x66, 0x0F, 0x1F, 0x44, 0x00, 0x00],
        &[0x0F, 0x1F, 0x80, 0x00, 0x00, 0x00, 0x00],
        &[0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00],
        &[0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00],
    ];
    let mut out = Vec::with_capacity(count);
    while count > 0 {
        let chunk = count.min(9);
        out.extend_from_slice(TABLE[chunk - 1]);
        count -= chunk;
    }
    out
}

fn parse_operand(
    raw: &str,
    wide: bool,
    bitness: u32,
    symbols: &BTreeMap<String, u64>,
    fallback_labels: Option<(&BTreeSet<String>, u64)>,
) -> Result<Operand> {
    let s = raw.trim();
    ensure!(!s.is_empty(), "Empty operand");
    if s.contains('[') {
        return Ok(Operand::Mem(parse_memory_operand(
            s,
            bitness,
            symbols,
            fallback_labels,
        )?));
    }
    if let Some((reg, class)) = parse_register(s, bitness)? {
        ensure!(
            class != RegClass::Rip,
            "RIP can only be used inside memory brackets"
        );
        return Ok(Operand::Reg(reg, class));
    }
    if let Some((val, is_wide)) = parse_typed_cast(s)? {
        ensure!(
            !is_wide || (bitness == 64 && wide),
            "64-bit typed immediate out of range: {s}"
        );
        return Ok(Operand::Imm(val));
    }
    let (val, _) = eval_expr(s, symbols, fallback_labels)?;
    ensure!(
        (bitness == 64 && wide) || val <= i128::from(u32::MAX),
        "Immediate out of range: {s}"
    );
    Ok(Operand::Imm(val as i64))
}

fn reg_bits(class: RegClass) -> Result<u32> {
    match class {
        RegClass::Gpr8 => Ok(8),
        RegClass::Gpr16 => Ok(16),
        RegClass::Gpr32 => Ok(32),
        RegClass::Gpr64 => Ok(64),
        _ => bail!("Expected general-purpose register"),
    }
}

fn fits_i8(v: i64) -> bool {
    (i8::MIN as i64..=i8::MAX as i64).contains(&v)
}

fn fits_u8_or_i8(v: i64) -> bool {
    (i8::MIN as i64..=u8::MAX as i64).contains(&v)
}

fn fits_u16_or_i16(v: i64) -> bool {
    (i16::MIN as i64..=u16::MAX as i64).contains(&v)
}

fn fits_i32(v: i64) -> bool {
    (i32::MIN as i64..=i32::MAX as i64).contains(&v)
}

fn fits_u32_or_i32(v: i64) -> bool {
    (i32::MIN as i64..=u32::MAX as i64).contains(&v)
}

/// Read an immediate as the operand width does, so `FFFFFFFF` is -1 for a dword
/// and takes the sign-extended imm8 form.
fn sign_extended(v: i64, bits: u32) -> i64 {
    match bits {
        16 if fits_u16_or_i16(v) => i64::from(v as i16),
        32 if fits_u32_or_i32(v) => i64::from(v as i32),
        _ => v,
    }
}

fn iced_err(e: iced_x86::IcedError) -> anyhow::Error {
    anyhow!("Instruction encoding failed: {e}")
}

fn build_instruction(
    mnemonic: &str,
    ops: &[Operand],
    ip: u64,
    bitness: u32,
    rip_insn_len: Option<u64>,
) -> Result<Instruction> {
    let branch = |code, target: i64| -> Result<Instruction> {
        ensure!(
            bitness == 64 || u32::try_from(target).is_ok(),
            "32-bit branch target out of range"
        );
        Instruction::with_branch(code, target as u64).map_err(iced_err)
    };
    let mem = |m: &MemSpec| m.to_iced(ip, bitness, rip_insn_len);
    let m = mnemonic.to_ascii_lowercase();
    match m.as_str() {
        // --- Zero-operand & control ---
        "nop" => match ops {
            [] => Ok(Instruction::with(Code::Nopd)),
            [Operand::Reg(r, c)] => {
                let code = match c {
                    RegClass::Gpr16 => Code::Nop_rm16,
                    RegClass::Gpr32 => Code::Nop_rm32,
                    RegClass::Gpr64 => Code::Nop_rm64,
                    _ => bail!("Invalid register for 'nop'"),
                };
                Instruction::with1(code, *r).map_err(iced_err)
            }
            [Operand::Mem(spec)] => {
                let code = match spec.size.unwrap_or(SizeHint::Dword) {
                    SizeHint::Word => Code::Nop_rm16,
                    SizeHint::Dword => Code::Nop_rm32,
                    SizeHint::Qword => Code::Nop_rm64,
                    _ => bail!("Invalid memory size for 'nop'"),
                };
                Instruction::with1(code, mem(spec)?).map_err(iced_err)
            }
            _ => bail!("Invalid operands for 'nop'"),
        },
        "int3" => {
            ensure!(ops.is_empty(), "'int3' takes no operands");
            Ok(Instruction::with(Code::Int3))
        }
        "int" => {
            ensure!(ops.len() == 1, "'int' expects 1 immediate operand");
            let Operand::Imm(3) = ops[0] else {
                bail!("Only 'int 3' / 'int3' is supported");
            };
            Ok(Instruction::with(Code::Int3))
        }
        "ret" | "retn" => match ops {
            [] => Ok(Instruction::with(if bitness == 64 {
                Code::Retnq
            } else {
                Code::Retnd
            })),
            [Operand::Imm(imm)] => {
                ensure!(
                    (0..=u16::MAX as i64).contains(imm),
                    "ret immediate out of u16 range"
                );
                let code = if bitness == 64 {
                    Code::Retnq_imm16
                } else {
                    Code::Retnd_imm16
                };
                Instruction::with1(code, *imm as u32).map_err(iced_err)
            }
            _ => bail!("Invalid operands for '{mnemonic}'"),
        },
        "cdq" => {
            ensure!(ops.is_empty(), "'cdq' takes no operands");
            Ok(Instruction::with(Code::Cdq))
        }
        "cqo" => {
            ensure!(bitness == 64, "'cqo' requires 64-bit mode");
            ensure!(ops.is_empty(), "'cqo' takes no operands");
            Ok(Instruction::with(Code::Cqo))
        }
        "cwd" => {
            ensure!(ops.is_empty(), "'cwd' takes no operands");
            Ok(Instruction::with(Code::Cwd))
        }
        "cbw" => {
            ensure!(ops.is_empty(), "'cbw' takes no operands");
            Ok(Instruction::with(Code::Cbw))
        }
        "cwde" => {
            ensure!(ops.is_empty(), "'cwde' takes no operands");
            Ok(Instruction::with(Code::Cwde))
        }
        "cdqe" => {
            ensure!(bitness == 64, "'cdqe' requires 64-bit mode");
            ensure!(ops.is_empty(), "'cdqe' takes no operands");
            Ok(Instruction::with(Code::Cdqe))
        }
        "pushad" | "pusha" => {
            ensure!(bitness == 32, "'{mnemonic}' requires 32-bit mode");
            ensure!(ops.is_empty(), "'{mnemonic}' takes no operands");
            Ok(Instruction::with(Code::Pushad))
        }
        "popad" | "popa" => {
            ensure!(bitness == 32, "'{mnemonic}' requires 32-bit mode");
            ensure!(ops.is_empty(), "'{mnemonic}' takes no operands");
            Ok(Instruction::with(Code::Popad))
        }
        "lahf" => {
            ensure!(ops.is_empty(), "'lahf' takes no operands");
            Ok(Instruction::with(Code::Lahf))
        }
        "sahf" => {
            ensure!(ops.is_empty(), "'sahf' takes no operands");
            Ok(Instruction::with(Code::Sahf))
        }
        "cmc" => {
            ensure!(ops.is_empty(), "'cmc' takes no operands");
            Ok(Instruction::with(Code::Cmc))
        }
        "cpuid" => {
            ensure!(ops.is_empty(), "'cpuid' takes no operands");
            Ok(Instruction::with(Code::Cpuid))
        }
        "rdtsc" => {
            ensure!(ops.is_empty(), "'rdtsc' takes no operands");
            Ok(Instruction::with(Code::Rdtsc))
        }
        "ud2" => {
            ensure!(ops.is_empty(), "'ud2' takes no operands");
            Ok(Instruction::with(Code::Ud2))
        }
        "mfence" => {
            ensure!(ops.is_empty(), "'mfence' takes no operands");
            Ok(Instruction::with(Code::Mfence))
        }
        "lfence" => {
            ensure!(ops.is_empty(), "'lfence' takes no operands");
            Ok(Instruction::with(Code::Lfence))
        }
        "sfence" => {
            ensure!(ops.is_empty(), "'sfence' takes no operands");
            Ok(Instruction::with(Code::Sfence))
        }
        "movsb" | "movsw" | "movsq" | "stosb" | "stosw" | "stosd" | "stosq" | "lodsb" | "lodsw"
        | "lodsd" | "lodsq" => {
            ensure!(ops.is_empty(), "'{mnemonic}' takes no operands");
            if matches!(m.as_str(), "movsq" | "stosq" | "lodsq") {
                ensure!(bitness == 64, "'{mnemonic}' requires 64-bit mode");
            }
            let rep = RepPrefixKind::None;
            match m.as_str() {
                "movsb" => Instruction::with_movsb(bitness, Register::None, rep),
                "movsw" => Instruction::with_movsw(bitness, Register::None, rep),
                "movsq" => Instruction::with_movsq(bitness, Register::None, rep),
                "stosb" => Instruction::with_stosb(bitness, rep),
                "stosw" => Instruction::with_stosw(bitness, rep),
                "stosd" => Instruction::with_stosd(bitness, rep),
                "stosq" => Instruction::with_stosq(bitness, rep),
                "lodsb" => Instruction::with_lodsb(bitness, Register::None, rep),
                "lodsw" => Instruction::with_lodsw(bitness, Register::None, rep),
                "lodsd" => Instruction::with_lodsd(bitness, Register::None, rep),
                "lodsq" => Instruction::with_lodsq(bitness, Register::None, rep),
                _ => unreachable!(),
            }
            .map_err(iced_err)
        }
        "loop" | "loope" | "loopz" | "loopne" | "loopnz" | "jecxz" | "jrcxz" => {
            ensure!(ops.len() == 1, "'{mnemonic}' expects 1 target operand");
            let Operand::Imm(target) = ops[0] else {
                bail!("'{mnemonic}' expects a direct target address or label");
            };
            let code = match (m.as_str(), bitness) {
                ("loop", 32) => Code::Loop_rel8_32_ECX,
                ("loop", 64) => Code::Loop_rel8_64_RCX,
                ("loope" | "loopz", 32) => Code::Loope_rel8_32_ECX,
                ("loope" | "loopz", 64) => Code::Loope_rel8_64_RCX,
                ("loopne" | "loopnz", 32) => Code::Loopne_rel8_32_ECX,
                ("loopne" | "loopnz", 64) => Code::Loopne_rel8_64_RCX,
                ("jecxz", 32) => Code::Jecxz_rel8_32,
                ("jecxz", 64) => Code::Jecxz_rel8_64,
                ("jrcxz", 64) => Code::Jrcxz_rel8_64,
                ("jrcxz", _) => bail!("'jrcxz' requires 64-bit mode"),
                _ => unreachable!(),
            };
            branch(code, target)
        }
        "pushfq" => {
            ensure!(bitness == 64, "'pushfq' requires 64-bit mode");
            ensure!(ops.is_empty(), "'pushfq' takes no operands");
            Ok(Instruction::with(Code::Pushfq))
        }
        "popfq" => {
            ensure!(bitness == 64, "'popfq' requires 64-bit mode");
            ensure!(ops.is_empty(), "'popfq' takes no operands");
            Ok(Instruction::with(Code::Popfq))
        }
        "pushfd" => {
            ensure!(bitness == 32, "'pushfd' requires 32-bit mode");
            ensure!(ops.is_empty(), "'pushfd' takes no operands");
            Ok(Instruction::with(Code::Pushfd))
        }
        "popfd" => {
            ensure!(bitness == 32, "'popfd' requires 32-bit mode");
            ensure!(ops.is_empty(), "'popfd' takes no operands");
            Ok(Instruction::with(Code::Popfd))
        }
        "leave" => {
            ensure!(ops.is_empty(), "'leave' takes no operands");
            Ok(Instruction::with(if bitness == 64 {
                Code::Leaveq
            } else {
                Code::Leaved
            }))
        }
        "clc" => {
            ensure!(ops.is_empty(), "'clc' takes no operands");
            Ok(Instruction::with(Code::Clc))
        }
        "stc" => {
            ensure!(ops.is_empty(), "'stc' takes no operands");
            Ok(Instruction::with(Code::Stc))
        }
        "cld" => {
            ensure!(ops.is_empty(), "'cld' takes no operands");
            Ok(Instruction::with(Code::Cld))
        }
        "std" => {
            ensure!(ops.is_empty(), "'std' takes no operands");
            Ok(Instruction::with(Code::Std))
        }
        "pause" => {
            ensure!(ops.is_empty(), "'pause' takes no operands");
            Ok(Instruction::with(Code::Pause))
        }
        "syscall" => {
            ensure!(ops.is_empty(), "'syscall' takes no operands");
            Ok(Instruction::with(Code::Syscall))
        }

        // --- Branches & calls ---
        "jmp" => {
            ensure!(ops.len() == 1, "'jmp' expects 1 operand");
            match &ops[0] {
                Operand::Imm(target) => {
                    let code = if bitness == 64 {
                        Code::Jmp_rel8_64
                    } else {
                        Code::Jmp_rel8_32
                    };
                    branch(code, *target)
                }
                Operand::Reg(r, class) => {
                    let expected = if bitness == 64 {
                        RegClass::Gpr64
                    } else {
                        RegClass::Gpr32
                    };
                    ensure!(
                        *class == expected,
                        "Indirect jmp requires pointer-width register"
                    );
                    let code = if bitness == 64 {
                        Code::Jmp_rm64
                    } else {
                        Code::Jmp_rm32
                    };
                    Instruction::with1(code, *r).map_err(iced_err)
                }
                Operand::Mem(spec) => {
                    let code = if bitness == 64 {
                        Code::Jmp_rm64
                    } else {
                        Code::Jmp_rm32
                    };
                    Instruction::with1(code, mem(spec)?).map_err(iced_err)
                }
            }
        }
        "call" => {
            ensure!(ops.len() == 1, "'call' expects 1 operand");
            match &ops[0] {
                Operand::Imm(target) => {
                    let code = if bitness == 64 {
                        Code::Call_rel32_64
                    } else {
                        Code::Call_rel32_32
                    };
                    branch(code, *target)
                }
                Operand::Reg(r, class) => {
                    let expected = if bitness == 64 {
                        RegClass::Gpr64
                    } else {
                        RegClass::Gpr32
                    };
                    ensure!(
                        *class == expected,
                        "Indirect call requires pointer-width register"
                    );
                    let code = if bitness == 64 {
                        Code::Call_rm64
                    } else {
                        Code::Call_rm32
                    };
                    Instruction::with1(code, *r).map_err(iced_err)
                }
                Operand::Mem(spec) => {
                    let code = if bitness == 64 {
                        Code::Call_rm64
                    } else {
                        Code::Call_rm32
                    };
                    Instruction::with1(code, mem(spec)?).map_err(iced_err)
                }
            }
        }
        "je" | "jz" | "jne" | "jnz" | "ja" | "jnbe" | "jae" | "jnb" | "jnc" | "jb" | "jnae"
        | "jc" | "jbe" | "jna" | "jg" | "jnle" | "jge" | "jnl" | "jl" | "jnge" | "jle" | "jng"
        | "jo" | "jno" | "js" | "jns" | "jp" | "jpe" | "jnp" | "jpo" => {
            ensure!(ops.len() == 1, "'{mnemonic}' expects 1 target operand");
            let Operand::Imm(target) = ops[0] else {
                bail!("'{mnemonic}' expects a direct target address or label");
            };
            let (c32, c64) = match m.as_str() {
                "je" | "jz" => (Code::Je_rel8_32, Code::Je_rel8_64),
                "jne" | "jnz" => (Code::Jne_rel8_32, Code::Jne_rel8_64),
                "ja" | "jnbe" => (Code::Ja_rel8_32, Code::Ja_rel8_64),
                "jae" | "jnb" | "jnc" => (Code::Jae_rel8_32, Code::Jae_rel8_64),
                "jb" | "jnae" | "jc" => (Code::Jb_rel8_32, Code::Jb_rel8_64),
                "jbe" | "jna" => (Code::Jbe_rel8_32, Code::Jbe_rel8_64),
                "jg" | "jnle" => (Code::Jg_rel8_32, Code::Jg_rel8_64),
                "jge" | "jnl" => (Code::Jge_rel8_32, Code::Jge_rel8_64),
                "jl" | "jnge" => (Code::Jl_rel8_32, Code::Jl_rel8_64),
                "jle" | "jng" => (Code::Jle_rel8_32, Code::Jle_rel8_64),
                "jo" => (Code::Jo_rel8_32, Code::Jo_rel8_64),
                "jno" => (Code::Jno_rel8_32, Code::Jno_rel8_64),
                "js" => (Code::Js_rel8_32, Code::Js_rel8_64),
                "jns" => (Code::Jns_rel8_32, Code::Jns_rel8_64),
                "jp" | "jpe" => (Code::Jp_rel8_32, Code::Jp_rel8_64),
                "jnp" | "jpo" => (Code::Jnp_rel8_32, Code::Jnp_rel8_64),
                _ => unreachable!(),
            };
            let code = if bitness == 64 { c64 } else { c32 };
            branch(code, target)
        }

        // --- Data movement & stack ---
        "mov" => build_mov(ops, mem),
        "movzx" => build_mov_extend(ops, mem, false),
        "movsx" => build_mov_extend(ops, mem, true),
        "movsxd" => {
            ensure!(bitness == 64, "'movsxd' requires 64-bit mode");
            ensure!(ops.len() == 2, "'movsxd' expects 2 operands");
            let Operand::Reg(dst, RegClass::Gpr64) = ops[0] else {
                bail!("'movsxd' destination must be a 64-bit register");
            };
            match &ops[1] {
                Operand::Reg(src, RegClass::Gpr32) => {
                    Instruction::with2(Code::Movsxd_r64_rm32, dst, *src).map_err(iced_err)
                }
                Operand::Mem(spec) => {
                    ensure!(
                        spec.size.is_none() || spec.size == Some(SizeHint::Dword),
                        "'movsxd' memory source must be dword"
                    );
                    Instruction::with2(Code::Movsxd_r64_rm32, dst, mem(spec)?).map_err(iced_err)
                }
                _ => bail!("'movsxd' source must be r32 or m32"),
            }
        }
        "lea" => {
            ensure!(ops.len() == 2, "'lea' expects 2 operands");
            let Operand::Reg(dst, class) = ops[0] else {
                bail!("'lea' destination must be a register");
            };
            let Operand::Mem(spec) = &ops[1] else {
                bail!("'lea' source must be a memory operand");
            };
            let code = match class {
                RegClass::Gpr16 => Code::Lea_r16_m,
                RegClass::Gpr32 => Code::Lea_r32_m,
                RegClass::Gpr64 => Code::Lea_r64_m,
                _ => bail!("'lea' destination must be 16/32/64-bit register"),
            };
            Instruction::with2(code, dst, mem(spec)?).map_err(iced_err)
        }
        "xchg" => build_xchg(ops, mem),
        "xadd" | "cmpxchg" => build_rm_r(&m, ops, mem),
        "bt" | "bts" | "btr" | "btc" => build_bit_test(&m, ops, mem),
        "bsf" | "bsr" | "popcnt" | "tzcnt" | "lzcnt" => build_bit_scan(&m, ops, mem),
        "shld" | "shrd" => build_double_shift(&m, ops, mem),
        "push" => build_push(ops, mem, bitness),
        "pop" => build_pop(ops, mem, bitness),
        "cmove" | "cmovz" | "cmovne" | "cmovnz" | "cmovg" | "cmovnle" | "cmovge" | "cmovnl"
        | "cmovl" | "cmovnge" | "cmovle" | "cmovng" | "cmova" | "cmovnbe" | "cmovae" | "cmovnb"
        | "cmovnc" | "cmovb" | "cmovnae" | "cmovc" | "cmovbe" | "cmovna" => {
            build_cmov(&m, ops, mem)
        }

        // --- Integer ALU / shifts / sets ---
        "add" | "sub" | "adc" | "sbb" | "cmp" | "and" | "or" | "xor" => build_alu(&m, ops, mem),
        "test" => build_test(ops, mem),
        "inc" | "dec" | "neg" | "not" | "mul" | "div" | "idiv" => build_unary(&m, ops, mem),
        "bswap" => build_bswap(ops),
        "imul" => build_imul(ops, mem),
        "shl" | "sal" | "shr" | "sar" | "rol" | "ror" => build_shift(&m, ops, mem),
        "sete" | "setz" | "setne" | "setnz" | "setg" | "setnle" | "setge" | "setnl" | "setl"
        | "setnge" | "setle" | "setng" | "seta" | "setnbe" | "setae" | "setnb" | "setnc"
        | "setb" | "setnae" | "setc" | "setbe" | "setna" => build_setcc(&m, ops, mem),

        // --- x87 FPU ---
        "fld" | "fst" | "fstp" | "fild" | "fist" | "fistp" | "fisttp" | "fadd" | "fsub"
        | "fsubr" | "fmul" | "fdiv" | "fdivr" | "faddp" | "fsubp" | "fsubrp" | "fmulp"
        | "fdivp" | "fdivrp" | "fiadd" | "fisub" | "fisubr" | "fimul" | "fidiv" | "fidivr"
        | "fcom" | "fcomp" | "fcompp" | "fucom" | "fucomp" | "fucompp" | "ficom" | "ficomp"
        | "fcomi" | "fcomip" | "fucomi" | "fucomip" | "fxch" | "ffree" | "fldz" | "fld1"
        | "fldpi" | "fldl2t" | "fldl2e" | "fldlg2" | "fldln2" | "fchs" | "fabs" | "fsqrt"
        | "fsin" | "fcos" | "fsincos" | "fptan" | "fpatan" | "ftst" | "fxam" | "fscale"
        | "frndint" | "f2xm1" | "fyl2x" | "fyl2xp1" | "fprem" | "fprem1" | "fdecstp"
        | "fincstp" | "fnop" | "fwait" | "wait" | "finit" | "fninit" | "fclex" | "fnclex"
        | "fstsw" | "fnstsw" | "fldcw" | "fstcw" | "fnstcw" | "fcmovb" | "fcmove" | "fcmovbe"
        | "fcmovu" | "fcmovnb" | "fcmovne" | "fcmovnbe" | "fcmovnu" => build_x87(&m, ops, mem),

        // --- SSE / SSE2 / SSE4.1 ---
        "movsd" if ops.is_empty() => {
            Instruction::with_movsd(bitness, Register::None, RepPrefixKind::None).map_err(iced_err)
        }
        "movss" | "movsd" | "movaps" | "movups" | "movdqa" | "movdqu" | "movlps" | "movhps"
        | "movlpd" | "movhpd" | "movlhps" | "movhlps" | "movntps" | "movntpd" | "movntdq"
        | "movd" | "movq" | "addss" | "addsd" | "addps" | "addpd" | "subss" | "subsd" | "subps"
        | "subpd" | "mulss" | "mulsd" | "mulps" | "mulpd" | "divss" | "divsd" | "divps"
        | "divpd" | "sqrtss" | "sqrtsd" | "sqrtps" | "sqrtpd" | "rsqrtss" | "rsqrtps" | "rcpss"
        | "rcpps" | "xorps" | "xorpd" | "andps" | "andpd" | "andnps" | "andnpd" | "orps"
        | "orpd" | "ucomiss" | "ucomisd" | "comiss" | "comisd" | "cvtsi2ss" | "cvtsi2sd"
        | "cvttss2si" | "cvttsd2si" | "cvtss2si" | "cvtsd2si" | "cvtss2sd" | "cvtsd2ss"
        | "cvtps2pd" | "cvtpd2ps" | "cvtdq2ps" | "cvtdq2pd" | "cvtps2dq" | "cvttps2dq"
        | "cvtpd2dq" | "cvttpd2dq" | "minss" | "minsd" | "minps" | "minpd" | "maxss" | "maxsd"
        | "maxps" | "maxpd" | "pxor" | "por" | "pand" | "pandn" | "paddb" | "paddw" | "paddd"
        | "paddq" | "psubb" | "psubw" | "psubd" | "psubq" | "pcmpeqb" | "pcmpeqw" | "pcmpeqd"
        | "pcmpgtb" | "pcmpgtw" | "pcmpgtd" | "pmullw" | "pmulld" | "pmuludq" | "pminsd"
        | "pmaxsd" | "pminud" | "pmaxud" | "unpcklps" | "unpckhps" | "unpcklpd" | "unpckhpd"
        | "punpcklbw" | "punpcklwd" | "punpckldq" | "punpcklqdq" | "shufps" | "shufpd"
        | "pshufd" | "pshuflw" | "pshufhw" | "roundss" | "roundsd" | "roundps" | "roundpd"
        | "cmpss" | "cmpsd" | "cmpps" | "cmppd" | "pslld" | "psrld" | "psrad" | "psllq"
        | "psrlq" | "pslldq" | "psrldq" | "movmskps" | "movmskpd" | "pmovmskb" => {
            build_sse(&m, ops, mem)
        }

        // --- AVX / FMA3 ---
        "vzeroall" => {
            ensure!(ops.is_empty(), "'vzeroall' takes no operands");
            Ok(Instruction::with(Code::VEX_Vzeroall))
        }
        "vzeroupper" => {
            ensure!(ops.is_empty(), "'vzeroupper' takes no operands");
            Ok(Instruction::with(Code::VEX_Vzeroupper))
        }
        m if m.starts_with('v') => build_avx(m, ops, mem),

        _ => bail!("Unsupported instruction '{mnemonic}'"),
    }
}

fn build_mov(
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
) -> Result<Instruction> {
    ensure!(ops.len() == 2, "'mov' expects 2 operands");
    match (&ops[0], &ops[1]) {
        (Operand::Reg(dst, dc), Operand::Reg(src, sc)) => {
            ensure!(dc == sc, "Mismatched register sizes in 'mov'");
            let code = match dc {
                RegClass::Gpr8 => Code::Mov_rm8_r8,
                RegClass::Gpr16 => Code::Mov_rm16_r16,
                RegClass::Gpr32 => Code::Mov_rm32_r32,
                RegClass::Gpr64 => Code::Mov_rm64_r64,
                _ => bail!("Invalid register class for 'mov'"),
            };
            Instruction::with2(code, *dst, *src).map_err(iced_err)
        }
        (Operand::Reg(dst, dc), Operand::Mem(spec)) => {
            let bits = reg_bits(*dc)?;
            if let Some(sz) = spec.size {
                ensure!(sz.bits() == bits, "Memory size mismatch in 'mov'");
            }
            let code = match dc {
                RegClass::Gpr8 => Code::Mov_r8_rm8,
                RegClass::Gpr16 => Code::Mov_r16_rm16,
                RegClass::Gpr32 => Code::Mov_r32_rm32,
                RegClass::Gpr64 => Code::Mov_r64_rm64,
                _ => unreachable!(),
            };
            Instruction::with2(code, *dst, mem(spec)?).map_err(iced_err)
        }
        (Operand::Mem(spec), Operand::Reg(src, sc)) => {
            let bits = reg_bits(*sc)?;
            if let Some(sz) = spec.size {
                ensure!(sz.bits() == bits, "Memory size mismatch in 'mov'");
            }
            let code = match sc {
                RegClass::Gpr8 => Code::Mov_rm8_r8,
                RegClass::Gpr16 => Code::Mov_rm16_r16,
                RegClass::Gpr32 => Code::Mov_rm32_r32,
                RegClass::Gpr64 => Code::Mov_rm64_r64,
                _ => unreachable!(),
            };
            Instruction::with2(code, mem(spec)?, *src).map_err(iced_err)
        }
        (Operand::Reg(dst, dc), Operand::Imm(imm)) => match dc {
            RegClass::Gpr8 => {
                ensure!(fits_u8_or_i8(*imm), "8-bit immediate out of range");
                Instruction::with2(Code::Mov_r8_imm8, *dst, (*imm as u8) as u32).map_err(iced_err)
            }
            RegClass::Gpr16 => {
                ensure!(fits_u16_or_i16(*imm), "16-bit immediate out of range");
                Instruction::with2(Code::Mov_r16_imm16, *dst, (*imm as u16) as u32)
                    .map_err(iced_err)
            }
            RegClass::Gpr32 => {
                ensure!(fits_u32_or_i32(*imm), "32-bit immediate out of range");
                Instruction::with2(Code::Mov_r32_imm32, *dst, *imm as u32).map_err(iced_err)
            }
            RegClass::Gpr64 => {
                if fits_i32(*imm) {
                    Instruction::with2(Code::Mov_rm64_imm32, *dst, *imm as i32).map_err(iced_err)
                } else {
                    Instruction::with2(Code::Mov_r64_imm64, *dst, *imm as u64).map_err(iced_err)
                }
            }
            _ => bail!("Invalid destination for 'mov'"),
        },
        (Operand::Mem(spec), Operand::Imm(imm)) => {
            let sz = spec.size.unwrap_or(SizeHint::Dword);
            match sz {
                SizeHint::Byte => {
                    ensure!(fits_u8_or_i8(*imm), "8-bit immediate out of range");
                    Instruction::with2(Code::Mov_rm8_imm8, mem(spec)?, (*imm as u8) as u32)
                        .map_err(iced_err)
                }
                SizeHint::Word => {
                    ensure!(fits_u16_or_i16(*imm), "16-bit immediate out of range");
                    Instruction::with2(Code::Mov_rm16_imm16, mem(spec)?, (*imm as u16) as u32)
                        .map_err(iced_err)
                }
                SizeHint::Dword => {
                    ensure!(fits_u32_or_i32(*imm), "32-bit immediate out of range");
                    Instruction::with2(Code::Mov_rm32_imm32, mem(spec)?, *imm as u32)
                        .map_err(iced_err)
                }
                SizeHint::Qword => {
                    ensure!(
                        fits_i32(*imm),
                        "64-bit memory immediate must fit in signed 32-bit"
                    );
                    Instruction::with2(Code::Mov_rm64_imm32, mem(spec)?, *imm as i32)
                        .map_err(iced_err)
                }
                SizeHint::Tbyte | SizeHint::Xmmword | SizeHint::Ymmword => {
                    bail!("'mov' does not accept {sz:?} immediate")
                }
            }
        }
        _ => bail!("Invalid operands for 'mov'"),
    }
}

fn build_mov_extend(
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
    signed: bool,
) -> Result<Instruction> {
    let name = if signed { "movsx" } else { "movzx" };
    ensure!(ops.len() == 2, "'{name}' expects 2 operands");
    let Operand::Reg(dst, dc) = ops[0] else {
        bail!("'{name}' destination must be a register");
    };
    let dst_bits = reg_bits(dc)?;
    ensure!(
        matches!(dst_bits, 16 | 32 | 64),
        "'{name}' destination must be 16/32/64-bit register"
    );
    match &ops[1] {
        Operand::Reg(src, sc) => {
            let src_bits = reg_bits(*sc)?;
            let code = match (signed, dst_bits, src_bits) {
                (false, 16, 8) => Code::Movzx_r16_rm8,
                (false, 32, 8) => Code::Movzx_r32_rm8,
                (false, 64, 8) => Code::Movzx_r64_rm8,
                (false, 32, 16) => Code::Movzx_r32_rm16,
                (false, 64, 16) => Code::Movzx_r64_rm16,
                (true, 16, 8) => Code::Movsx_r16_rm8,
                (true, 32, 8) => Code::Movsx_r32_rm8,
                (true, 64, 8) => Code::Movsx_r64_rm8,
                (true, 32, 16) => Code::Movsx_r32_rm16,
                (true, 64, 16) => Code::Movsx_r64_rm16,
                (true, 64, 32) => Code::Movsxd_r64_rm32,
                _ => bail!("Unsupported register widths for '{name}' ({dst_bits} <- {src_bits})"),
            };
            Instruction::with2(code, dst, *src).map_err(iced_err)
        }
        Operand::Mem(spec) => {
            let sz = spec.size.with_context(|| {
                format!("'{name}' memory source requires explicit byte/word size")
            })?;
            let src_bits = sz.bits();
            let code = match (signed, dst_bits, src_bits) {
                (false, 16, 8) => Code::Movzx_r16_rm8,
                (false, 32, 8) => Code::Movzx_r32_rm8,
                (false, 64, 8) => Code::Movzx_r64_rm8,
                (false, 32, 16) => Code::Movzx_r32_rm16,
                (false, 64, 16) => Code::Movzx_r64_rm16,
                (true, 16, 8) => Code::Movsx_r16_rm8,
                (true, 32, 8) => Code::Movsx_r32_rm8,
                (true, 64, 8) => Code::Movsx_r64_rm8,
                (true, 32, 16) => Code::Movsx_r32_rm16,
                (true, 64, 16) => Code::Movsx_r64_rm16,
                (true, 64, 32) => Code::Movsxd_r64_rm32,
                _ => bail!("Unsupported widths for '{name}' ({dst_bits} <- {src_bits})"),
            };
            Instruction::with2(code, dst, mem(spec)?).map_err(iced_err)
        }
        _ => bail!("Invalid source operand for '{name}'"),
    }
}

fn build_xchg(
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
) -> Result<Instruction> {
    ensure!(ops.len() == 2, "'xchg' expects 2 operands");
    let code_for = |c: RegClass| -> Result<Code> {
        Ok(match c {
            RegClass::Gpr8 => Code::Xchg_rm8_r8,
            RegClass::Gpr16 => Code::Xchg_rm16_r16,
            RegClass::Gpr32 => Code::Xchg_rm32_r32,
            RegClass::Gpr64 => Code::Xchg_rm64_r64,
            _ => bail!("Invalid register class for 'xchg'"),
        })
    };
    match (&ops[0], &ops[1]) {
        (Operand::Reg(a, ac), Operand::Reg(b, bc)) => {
            ensure!(ac == bc, "Mismatched register sizes in 'xchg'");
            Instruction::with2(code_for(*ac)?, *a, *b).map_err(iced_err)
        }
        (Operand::Mem(spec), Operand::Reg(r, rc)) | (Operand::Reg(r, rc), Operand::Mem(spec)) => {
            if let Some(sz) = spec.size {
                ensure!(
                    sz.bits() == reg_bits(*rc)?,
                    "Memory size mismatch in 'xchg'"
                );
            }
            Instruction::with2(code_for(*rc)?, mem(spec)?, *r).map_err(iced_err)
        }
        _ => bail!("Invalid operands for 'xchg'"),
    }
}

fn build_push(
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
    bitness: u32,
) -> Result<Instruction> {
    ensure!(ops.len() == 1, "'push' expects 1 operand");
    match &ops[0] {
        Operand::Reg(r, c) => match c {
            RegClass::Gpr16 => Instruction::with1(Code::Push_r16, *r).map_err(iced_err),
            RegClass::Gpr32 if bitness == 32 => {
                Instruction::with1(Code::Push_r32, *r).map_err(iced_err)
            }
            RegClass::Gpr64 if bitness == 64 => {
                Instruction::with1(Code::Push_r64, *r).map_err(iced_err)
            }
            _ => bail!("Cannot push register in {bitness}-bit mode"),
        },
        Operand::Mem(spec) => {
            let code = match spec.size {
                Some(SizeHint::Word) => Code::Push_rm16,
                Some(SizeHint::Dword) if bitness == 32 => Code::Push_rm32,
                Some(SizeHint::Qword) if bitness == 64 => Code::Push_rm64,
                None if bitness == 64 => Code::Push_rm64,
                None => Code::Push_rm32,
                _ => bail!("Invalid memory size for 'push' in {bitness}-bit mode"),
            };
            Instruction::with1(code, mem(spec)?).map_err(iced_err)
        }
        Operand::Imm(imm) => {
            let val = if bitness == 32 && *imm >= 0 && *imm <= i64::from(u32::MAX) {
                i64::from((*imm as u32) as i32)
            } else {
                *imm
            };
            if fits_i8(val) {
                let code = if bitness == 64 {
                    Code::Pushq_imm8
                } else {
                    Code::Pushd_imm8
                };
                Instruction::with1(code, val as i32).map_err(iced_err)
            } else {
                ensure!(fits_i32(val), "'push' immediate must fit in signed 32-bit");
                let code = if bitness == 64 {
                    Code::Pushq_imm32
                } else {
                    Code::Pushd_imm32
                };
                Instruction::with1(code, val as i32).map_err(iced_err)
            }
        }
    }
}

fn build_pop(
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
    bitness: u32,
) -> Result<Instruction> {
    ensure!(ops.len() == 1, "'pop' expects 1 operand");
    match &ops[0] {
        Operand::Reg(r, c) => match c {
            RegClass::Gpr16 => Instruction::with1(Code::Pop_r16, *r).map_err(iced_err),
            RegClass::Gpr32 if bitness == 32 => {
                Instruction::with1(Code::Pop_r32, *r).map_err(iced_err)
            }
            RegClass::Gpr64 if bitness == 64 => {
                Instruction::with1(Code::Pop_r64, *r).map_err(iced_err)
            }
            _ => bail!("Cannot pop register in {bitness}-bit mode"),
        },
        Operand::Mem(spec) => {
            let code = match spec.size {
                Some(SizeHint::Word) => Code::Pop_rm16,
                Some(SizeHint::Dword) if bitness == 32 => Code::Pop_rm32,
                Some(SizeHint::Qword) if bitness == 64 => Code::Pop_rm64,
                None if bitness == 64 => Code::Pop_rm64,
                None => Code::Pop_rm32,
                _ => bail!("Invalid memory size for 'pop' in {bitness}-bit mode"),
            };
            Instruction::with1(code, mem(spec)?).map_err(iced_err)
        }
        Operand::Imm(_) => bail!("'pop' cannot take an immediate operand"),
    }
}

fn build_cmov(
    m: &str,
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
) -> Result<Instruction> {
    ensure!(ops.len() == 2, "'{m}' expects 2 operands");
    let Operand::Reg(dst, dc) = ops[0] else {
        bail!("'{m}' destination must be a 16/32/64-bit register");
    };
    let (c16, c32, c64) = match m {
        "cmove" | "cmovz" => (
            Code::Cmove_r16_rm16,
            Code::Cmove_r32_rm32,
            Code::Cmove_r64_rm64,
        ),
        "cmovne" | "cmovnz" => (
            Code::Cmovne_r16_rm16,
            Code::Cmovne_r32_rm32,
            Code::Cmovne_r64_rm64,
        ),
        "cmovg" | "cmovnle" => (
            Code::Cmovg_r16_rm16,
            Code::Cmovg_r32_rm32,
            Code::Cmovg_r64_rm64,
        ),
        "cmovge" | "cmovnl" => (
            Code::Cmovge_r16_rm16,
            Code::Cmovge_r32_rm32,
            Code::Cmovge_r64_rm64,
        ),
        "cmovl" | "cmovnge" => (
            Code::Cmovl_r16_rm16,
            Code::Cmovl_r32_rm32,
            Code::Cmovl_r64_rm64,
        ),
        "cmovle" | "cmovng" => (
            Code::Cmovle_r16_rm16,
            Code::Cmovle_r32_rm32,
            Code::Cmovle_r64_rm64,
        ),
        "cmova" | "cmovnbe" => (
            Code::Cmova_r16_rm16,
            Code::Cmova_r32_rm32,
            Code::Cmova_r64_rm64,
        ),
        "cmovae" | "cmovnb" | "cmovnc" => (
            Code::Cmovae_r16_rm16,
            Code::Cmovae_r32_rm32,
            Code::Cmovae_r64_rm64,
        ),
        "cmovb" | "cmovnae" | "cmovc" => (
            Code::Cmovb_r16_rm16,
            Code::Cmovb_r32_rm32,
            Code::Cmovb_r64_rm64,
        ),
        "cmovbe" | "cmovna" => (
            Code::Cmovbe_r16_rm16,
            Code::Cmovbe_r32_rm32,
            Code::Cmovbe_r64_rm64,
        ),
        _ => unreachable!(),
    };
    let code = match dc {
        RegClass::Gpr16 => c16,
        RegClass::Gpr32 => c32,
        RegClass::Gpr64 => c64,
        _ => bail!("'{m}' destination must be 16/32/64-bit register"),
    };
    match &ops[1] {
        Operand::Reg(src, sc) => {
            ensure!(*sc == dc, "Mismatched register sizes in '{m}'");
            Instruction::with2(code, dst, *src).map_err(iced_err)
        }
        Operand::Mem(spec) => {
            if let Some(sz) = spec.size {
                ensure!(sz.bits() == reg_bits(dc)?, "Memory size mismatch in '{m}'");
            }
            Instruction::with2(code, dst, mem(spec)?).map_err(iced_err)
        }
        _ => bail!("Invalid source operand for '{m}'"),
    }
}

struct AluCodes {
    rm8_r8: Code,
    rm16_r16: Code,
    rm32_r32: Code,
    rm64_r64: Code,
    r8_rm8: Code,
    r16_rm16: Code,
    r32_rm32: Code,
    r64_rm64: Code,
    rm8_imm8: Code,
    rm16_imm8: Code,
    rm16_imm16: Code,
    rm32_imm8: Code,
    rm32_imm32: Code,
    rm64_imm8: Code,
    rm64_imm32: Code,
}

fn alu_codes(m: &str) -> AluCodes {
    macro_rules! codes {
        ($rm8_r8:ident, $rm16_r16:ident, $rm32_r32:ident, $rm64_r64:ident,
         $r8_rm8:ident, $r16_rm16:ident, $r32_rm32:ident, $r64_rm64:ident,
         $rm8_imm8:ident, $rm16_imm8:ident, $rm16_imm16:ident,
         $rm32_imm8:ident, $rm32_imm32:ident, $rm64_imm8:ident, $rm64_imm32:ident) => {
            AluCodes {
                rm8_r8: Code::$rm8_r8,
                rm16_r16: Code::$rm16_r16,
                rm32_r32: Code::$rm32_r32,
                rm64_r64: Code::$rm64_r64,
                r8_rm8: Code::$r8_rm8,
                r16_rm16: Code::$r16_rm16,
                r32_rm32: Code::$r32_rm32,
                r64_rm64: Code::$r64_rm64,
                rm8_imm8: Code::$rm8_imm8,
                rm16_imm8: Code::$rm16_imm8,
                rm16_imm16: Code::$rm16_imm16,
                rm32_imm8: Code::$rm32_imm8,
                rm32_imm32: Code::$rm32_imm32,
                rm64_imm8: Code::$rm64_imm8,
                rm64_imm32: Code::$rm64_imm32,
            }
        };
    }
    match m {
        "add" => codes!(
            Add_rm8_r8,
            Add_rm16_r16,
            Add_rm32_r32,
            Add_rm64_r64,
            Add_r8_rm8,
            Add_r16_rm16,
            Add_r32_rm32,
            Add_r64_rm64,
            Add_rm8_imm8,
            Add_rm16_imm8,
            Add_rm16_imm16,
            Add_rm32_imm8,
            Add_rm32_imm32,
            Add_rm64_imm8,
            Add_rm64_imm32
        ),
        "sub" => codes!(
            Sub_rm8_r8,
            Sub_rm16_r16,
            Sub_rm32_r32,
            Sub_rm64_r64,
            Sub_r8_rm8,
            Sub_r16_rm16,
            Sub_r32_rm32,
            Sub_r64_rm64,
            Sub_rm8_imm8,
            Sub_rm16_imm8,
            Sub_rm16_imm16,
            Sub_rm32_imm8,
            Sub_rm32_imm32,
            Sub_rm64_imm8,
            Sub_rm64_imm32
        ),
        "adc" => codes!(
            Adc_rm8_r8,
            Adc_rm16_r16,
            Adc_rm32_r32,
            Adc_rm64_r64,
            Adc_r8_rm8,
            Adc_r16_rm16,
            Adc_r32_rm32,
            Adc_r64_rm64,
            Adc_rm8_imm8,
            Adc_rm16_imm8,
            Adc_rm16_imm16,
            Adc_rm32_imm8,
            Adc_rm32_imm32,
            Adc_rm64_imm8,
            Adc_rm64_imm32
        ),
        "sbb" => codes!(
            Sbb_rm8_r8,
            Sbb_rm16_r16,
            Sbb_rm32_r32,
            Sbb_rm64_r64,
            Sbb_r8_rm8,
            Sbb_r16_rm16,
            Sbb_r32_rm32,
            Sbb_r64_rm64,
            Sbb_rm8_imm8,
            Sbb_rm16_imm8,
            Sbb_rm16_imm16,
            Sbb_rm32_imm8,
            Sbb_rm32_imm32,
            Sbb_rm64_imm8,
            Sbb_rm64_imm32
        ),
        "cmp" => codes!(
            Cmp_rm8_r8,
            Cmp_rm16_r16,
            Cmp_rm32_r32,
            Cmp_rm64_r64,
            Cmp_r8_rm8,
            Cmp_r16_rm16,
            Cmp_r32_rm32,
            Cmp_r64_rm64,
            Cmp_rm8_imm8,
            Cmp_rm16_imm8,
            Cmp_rm16_imm16,
            Cmp_rm32_imm8,
            Cmp_rm32_imm32,
            Cmp_rm64_imm8,
            Cmp_rm64_imm32
        ),
        "and" => codes!(
            And_rm8_r8,
            And_rm16_r16,
            And_rm32_r32,
            And_rm64_r64,
            And_r8_rm8,
            And_r16_rm16,
            And_r32_rm32,
            And_r64_rm64,
            And_rm8_imm8,
            And_rm16_imm8,
            And_rm16_imm16,
            And_rm32_imm8,
            And_rm32_imm32,
            And_rm64_imm8,
            And_rm64_imm32
        ),
        "or" => codes!(
            Or_rm8_r8,
            Or_rm16_r16,
            Or_rm32_r32,
            Or_rm64_r64,
            Or_r8_rm8,
            Or_r16_rm16,
            Or_r32_rm32,
            Or_r64_rm64,
            Or_rm8_imm8,
            Or_rm16_imm8,
            Or_rm16_imm16,
            Or_rm32_imm8,
            Or_rm32_imm32,
            Or_rm64_imm8,
            Or_rm64_imm32
        ),
        "xor" => codes!(
            Xor_rm8_r8,
            Xor_rm16_r16,
            Xor_rm32_r32,
            Xor_rm64_r64,
            Xor_r8_rm8,
            Xor_r16_rm16,
            Xor_r32_rm32,
            Xor_r64_rm64,
            Xor_rm8_imm8,
            Xor_rm16_imm8,
            Xor_rm16_imm16,
            Xor_rm32_imm8,
            Xor_rm32_imm32,
            Xor_rm64_imm8,
            Xor_rm64_imm32
        ),
        _ => unreachable!(),
    }
}

fn build_alu(
    m: &str,
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
) -> Result<Instruction> {
    ensure!(ops.len() == 2, "'{m}' expects 2 operands");
    let c = alu_codes(m);
    match (&ops[0], &ops[1]) {
        (Operand::Reg(dst, dc), Operand::Reg(src, sc)) => {
            ensure!(dc == sc, "Mismatched register sizes in '{m}'");
            let code = match dc {
                RegClass::Gpr8 => c.rm8_r8,
                RegClass::Gpr16 => c.rm16_r16,
                RegClass::Gpr32 => c.rm32_r32,
                RegClass::Gpr64 => c.rm64_r64,
                _ => bail!("Invalid register class in '{m}'"),
            };
            Instruction::with2(code, *dst, *src).map_err(iced_err)
        }
        (Operand::Reg(dst, dc), Operand::Mem(spec)) => {
            if let Some(sz) = spec.size {
                ensure!(sz.bits() == reg_bits(*dc)?, "Memory size mismatch in '{m}'");
            }
            let code = match dc {
                RegClass::Gpr8 => c.r8_rm8,
                RegClass::Gpr16 => c.r16_rm16,
                RegClass::Gpr32 => c.r32_rm32,
                RegClass::Gpr64 => c.r64_rm64,
                _ => bail!("Invalid register class in '{m}'"),
            };
            Instruction::with2(code, *dst, mem(spec)?).map_err(iced_err)
        }
        (Operand::Mem(spec), Operand::Reg(src, sc)) => {
            if let Some(sz) = spec.size {
                ensure!(sz.bits() == reg_bits(*sc)?, "Memory size mismatch in '{m}'");
            }
            let code = match sc {
                RegClass::Gpr8 => c.rm8_r8,
                RegClass::Gpr16 => c.rm16_r16,
                RegClass::Gpr32 => c.rm32_r32,
                RegClass::Gpr64 => c.rm64_r64,
                _ => bail!("Invalid register class in '{m}'"),
            };
            Instruction::with2(code, mem(spec)?, *src).map_err(iced_err)
        }
        (Operand::Reg(dst, dc), Operand::Imm(imm)) => match dc {
            RegClass::Gpr8 => {
                ensure!(fits_u8_or_i8(*imm), "8-bit immediate out of range");
                Instruction::with2(c.rm8_imm8, *dst, (*imm as u8) as u32).map_err(iced_err)
            }
            RegClass::Gpr16 => {
                let imm = &sign_extended(*imm, 16);
                if fits_i8(*imm) {
                    Instruction::with2(c.rm16_imm8, *dst, *imm as i32).map_err(iced_err)
                } else {
                    ensure!(fits_u16_or_i16(*imm), "16-bit immediate out of range");
                    Instruction::with2(c.rm16_imm16, *dst, (*imm as u16) as u32).map_err(iced_err)
                }
            }
            RegClass::Gpr32 => {
                let imm = &sign_extended(*imm, 32);
                if fits_i8(*imm) {
                    Instruction::with2(c.rm32_imm8, *dst, *imm as i32).map_err(iced_err)
                } else {
                    ensure!(fits_u32_or_i32(*imm), "32-bit immediate out of range");
                    Instruction::with2(c.rm32_imm32, *dst, *imm as u32).map_err(iced_err)
                }
            }
            RegClass::Gpr64 => {
                if fits_i8(*imm) {
                    Instruction::with2(c.rm64_imm8, *dst, *imm as i32).map_err(iced_err)
                } else {
                    ensure!(
                        fits_i32(*imm),
                        "64-bit ALU immediate must fit in signed 32-bit"
                    );
                    Instruction::with2(c.rm64_imm32, *dst, *imm as i32).map_err(iced_err)
                }
            }
            _ => bail!("Invalid register class in '{m}'"),
        },
        (Operand::Mem(spec), Operand::Imm(imm)) => {
            let sz = spec.size.unwrap_or(SizeHint::Dword);
            match sz {
                SizeHint::Byte => {
                    ensure!(fits_u8_or_i8(*imm), "8-bit immediate out of range");
                    Instruction::with2(c.rm8_imm8, mem(spec)?, (*imm as u8) as u32)
                        .map_err(iced_err)
                }
                SizeHint::Word => {
                    let imm = &sign_extended(*imm, 16);
                    if fits_i8(*imm) {
                        Instruction::with2(c.rm16_imm8, mem(spec)?, *imm as i32).map_err(iced_err)
                    } else {
                        ensure!(fits_u16_or_i16(*imm), "16-bit immediate out of range");
                        Instruction::with2(c.rm16_imm16, mem(spec)?, (*imm as u16) as u32)
                            .map_err(iced_err)
                    }
                }
                SizeHint::Dword => {
                    let imm = &sign_extended(*imm, 32);
                    if fits_i8(*imm) {
                        Instruction::with2(c.rm32_imm8, mem(spec)?, *imm as i32).map_err(iced_err)
                    } else {
                        ensure!(fits_u32_or_i32(*imm), "32-bit immediate out of range");
                        Instruction::with2(c.rm32_imm32, mem(spec)?, *imm as u32).map_err(iced_err)
                    }
                }
                SizeHint::Qword => {
                    if fits_i8(*imm) {
                        Instruction::with2(c.rm64_imm8, mem(spec)?, *imm as i32).map_err(iced_err)
                    } else {
                        ensure!(
                            fits_i32(*imm),
                            "64-bit ALU immediate must fit in signed 32-bit"
                        );
                        Instruction::with2(c.rm64_imm32, mem(spec)?, *imm as i32).map_err(iced_err)
                    }
                }
                SizeHint::Tbyte | SizeHint::Xmmword | SizeHint::Ymmword => {
                    bail!("'{m}' does not accept {sz:?} memory operand")
                }
            }
        }
        _ => bail!("Invalid operands for '{m}'"),
    }
}

fn build_test(
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
) -> Result<Instruction> {
    ensure!(ops.len() == 2, "'test' expects 2 operands");
    match (&ops[0], &ops[1]) {
        (Operand::Reg(a, ac), Operand::Reg(b, bc)) => {
            ensure!(ac == bc, "Mismatched register sizes in 'test'");
            let code = match ac {
                RegClass::Gpr8 => Code::Test_rm8_r8,
                RegClass::Gpr16 => Code::Test_rm16_r16,
                RegClass::Gpr32 => Code::Test_rm32_r32,
                RegClass::Gpr64 => Code::Test_rm64_r64,
                _ => bail!("Invalid register class in 'test'"),
            };
            Instruction::with2(code, *a, *b).map_err(iced_err)
        }
        (Operand::Mem(spec), Operand::Reg(r, rc)) | (Operand::Reg(r, rc), Operand::Mem(spec)) => {
            if let Some(sz) = spec.size {
                ensure!(
                    sz.bits() == reg_bits(*rc)?,
                    "Memory size mismatch in 'test'"
                );
            }
            let code = match rc {
                RegClass::Gpr8 => Code::Test_rm8_r8,
                RegClass::Gpr16 => Code::Test_rm16_r16,
                RegClass::Gpr32 => Code::Test_rm32_r32,
                RegClass::Gpr64 => Code::Test_rm64_r64,
                _ => bail!("Invalid register class in 'test'"),
            };
            Instruction::with2(code, mem(spec)?, *r).map_err(iced_err)
        }
        (Operand::Reg(r, rc), Operand::Imm(imm)) => match rc {
            RegClass::Gpr8 => {
                ensure!(fits_u8_or_i8(*imm), "8-bit immediate out of range");
                Instruction::with2(Code::Test_rm8_imm8, *r, (*imm as u8) as u32).map_err(iced_err)
            }
            RegClass::Gpr16 => {
                ensure!(fits_u16_or_i16(*imm), "16-bit immediate out of range");
                Instruction::with2(Code::Test_rm16_imm16, *r, (*imm as u16) as u32)
                    .map_err(iced_err)
            }
            RegClass::Gpr32 => {
                ensure!(fits_u32_or_i32(*imm), "32-bit immediate out of range");
                Instruction::with2(Code::Test_rm32_imm32, *r, *imm as u32).map_err(iced_err)
            }
            RegClass::Gpr64 => {
                ensure!(
                    fits_i32(*imm),
                    "64-bit 'test' immediate must fit in signed 32-bit"
                );
                Instruction::with2(Code::Test_rm64_imm32, *r, *imm as i32).map_err(iced_err)
            }
            _ => bail!("Invalid register class in 'test'"),
        },
        (Operand::Mem(spec), Operand::Imm(imm)) => {
            let sz = spec.size.unwrap_or(SizeHint::Dword);
            match sz {
                SizeHint::Byte => {
                    ensure!(fits_u8_or_i8(*imm), "8-bit immediate out of range");
                    Instruction::with2(Code::Test_rm8_imm8, mem(spec)?, (*imm as u8) as u32)
                        .map_err(iced_err)
                }
                SizeHint::Word => {
                    ensure!(fits_u16_or_i16(*imm), "16-bit immediate out of range");
                    Instruction::with2(Code::Test_rm16_imm16, mem(spec)?, (*imm as u16) as u32)
                        .map_err(iced_err)
                }
                SizeHint::Dword => {
                    ensure!(fits_u32_or_i32(*imm), "32-bit immediate out of range");
                    Instruction::with2(Code::Test_rm32_imm32, mem(spec)?, *imm as u32)
                        .map_err(iced_err)
                }
                SizeHint::Qword => {
                    ensure!(
                        fits_i32(*imm),
                        "64-bit 'test' immediate must fit in signed 32-bit"
                    );
                    Instruction::with2(Code::Test_rm64_imm32, mem(spec)?, *imm as i32)
                        .map_err(iced_err)
                }
                SizeHint::Tbyte | SizeHint::Xmmword | SizeHint::Ymmword => {
                    bail!("'test' does not accept {sz:?}")
                }
            }
        }
        _ => bail!("Invalid operands for 'test'"),
    }
}

fn build_unary(
    m: &str,
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
) -> Result<Instruction> {
    ensure!(ops.len() == 1, "'{m}' expects 1 operand");
    let (c8, c16, c32, c64) = match m {
        "inc" => (
            Code::Inc_rm8,
            Code::Inc_rm16,
            Code::Inc_rm32,
            Code::Inc_rm64,
        ),
        "dec" => (
            Code::Dec_rm8,
            Code::Dec_rm16,
            Code::Dec_rm32,
            Code::Dec_rm64,
        ),
        "neg" => (
            Code::Neg_rm8,
            Code::Neg_rm16,
            Code::Neg_rm32,
            Code::Neg_rm64,
        ),
        "not" => (
            Code::Not_rm8,
            Code::Not_rm16,
            Code::Not_rm32,
            Code::Not_rm64,
        ),
        "mul" => (
            Code::Mul_rm8,
            Code::Mul_rm16,
            Code::Mul_rm32,
            Code::Mul_rm64,
        ),
        "div" => (
            Code::Div_rm8,
            Code::Div_rm16,
            Code::Div_rm32,
            Code::Div_rm64,
        ),
        "idiv" => (
            Code::Idiv_rm8,
            Code::Idiv_rm16,
            Code::Idiv_rm32,
            Code::Idiv_rm64,
        ),
        _ => unreachable!(),
    };
    match &ops[0] {
        Operand::Reg(r, rc) => {
            let code = match rc {
                RegClass::Gpr8 => c8,
                RegClass::Gpr16 => c16,
                RegClass::Gpr32 => c32,
                RegClass::Gpr64 => c64,
                _ => bail!("Invalid register class for '{m}'"),
            };
            Instruction::with1(code, *r).map_err(iced_err)
        }
        Operand::Mem(spec) => {
            let sz = spec.size.unwrap_or(SizeHint::Dword);
            let code = match sz {
                SizeHint::Byte => c8,
                SizeHint::Word => c16,
                SizeHint::Dword => c32,
                SizeHint::Qword => c64,
                SizeHint::Tbyte | SizeHint::Xmmword | SizeHint::Ymmword => {
                    bail!("'{m}' does not accept {sz:?}")
                }
            };
            Instruction::with1(code, mem(spec)?).map_err(iced_err)
        }
        Operand::Imm(_) => bail!("'{m}' cannot take an immediate operand"),
    }
}

fn build_bswap(ops: &[Operand]) -> Result<Instruction> {
    ensure!(ops.len() == 1, "'bswap' expects 1 operand");
    match &ops[0] {
        Operand::Reg(r, RegClass::Gpr32) => {
            Instruction::with1(Code::Bswap_r32, *r).map_err(iced_err)
        }
        Operand::Reg(r, RegClass::Gpr64) => {
            Instruction::with1(Code::Bswap_r64, *r).map_err(iced_err)
        }
        _ => bail!("'bswap' requires a 32-bit or 64-bit general-purpose register"),
    }
}

fn build_imul(
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
) -> Result<Instruction> {
    match ops {
        [Operand::Reg(r, rc)] => {
            let code = match rc {
                RegClass::Gpr8 => Code::Imul_rm8,
                RegClass::Gpr16 => Code::Imul_rm16,
                RegClass::Gpr32 => Code::Imul_rm32,
                RegClass::Gpr64 => Code::Imul_rm64,
                _ => bail!("Invalid register class for 'imul'"),
            };
            Instruction::with1(code, *r).map_err(iced_err)
        }
        [Operand::Mem(spec)] => {
            let sz = spec.size.unwrap_or(SizeHint::Dword);
            let code = match sz {
                SizeHint::Byte => Code::Imul_rm8,
                SizeHint::Word => Code::Imul_rm16,
                SizeHint::Dword => Code::Imul_rm32,
                SizeHint::Qword => Code::Imul_rm64,
                SizeHint::Tbyte | SizeHint::Xmmword | SizeHint::Ymmword => {
                    bail!("'imul' does not accept {sz:?}")
                }
            };
            Instruction::with1(code, mem(spec)?).map_err(iced_err)
        }
        [Operand::Reg(dst, dc), Operand::Reg(src, sc)] => {
            ensure!(dc == sc, "Mismatched register sizes in 'imul'");
            let code = match dc {
                RegClass::Gpr16 => Code::Imul_r16_rm16,
                RegClass::Gpr32 => Code::Imul_r32_rm32,
                RegClass::Gpr64 => Code::Imul_r64_rm64,
                _ => bail!("Two-operand 'imul' requires 16/32/64-bit registers"),
            };
            Instruction::with2(code, *dst, *src).map_err(iced_err)
        }
        [Operand::Reg(dst, dc), Operand::Mem(spec)] => {
            if let Some(sz) = spec.size {
                ensure!(
                    sz.bits() == reg_bits(*dc)?,
                    "Memory size mismatch in 'imul'"
                );
            }
            let code = match dc {
                RegClass::Gpr16 => Code::Imul_r16_rm16,
                RegClass::Gpr32 => Code::Imul_r32_rm32,
                RegClass::Gpr64 => Code::Imul_r64_rm64,
                _ => bail!("Two-operand 'imul' requires 16/32/64-bit register"),
            };
            Instruction::with2(code, *dst, mem(spec)?).map_err(iced_err)
        }
        [Operand::Reg(dst, dc), Operand::Imm(imm)] => build_imul(
            &[
                Operand::Reg(*dst, *dc),
                Operand::Reg(*dst, *dc),
                Operand::Imm(*imm),
            ],
            mem,
        ),
        [Operand::Reg(dst, dc), src, Operand::Imm(imm)] => {
            let (c_i8, c_full) = match dc {
                RegClass::Gpr16 => (Code::Imul_r16_rm16_imm8, Code::Imul_r16_rm16_imm16),
                RegClass::Gpr32 => (Code::Imul_r32_rm32_imm8, Code::Imul_r32_rm32_imm32),
                RegClass::Gpr64 => (Code::Imul_r64_rm64_imm8, Code::Imul_r64_rm64_imm32),
                _ => bail!("Three-operand 'imul' requires 16/32/64-bit register"),
            };
            let imm = &sign_extended(*imm, reg_bits(*dc)?);
            let use_i8 = fits_i8(*imm);
            let code = if use_i8 { c_i8 } else { c_full };
            if !use_i8 {
                match dc {
                    RegClass::Gpr16 => {
                        ensure!(fits_u16_or_i16(*imm), "16-bit imul immediate out of range")
                    }
                    RegClass::Gpr32 => {
                        ensure!(fits_u32_or_i32(*imm), "32-bit imul immediate out of range")
                    }
                    RegClass::Gpr64 => ensure!(
                        fits_i32(*imm),
                        "64-bit imul immediate must fit in signed 32-bit"
                    ),
                    _ => unreachable!(),
                }
            }
            match src {
                Operand::Reg(sreg, sc) => {
                    ensure!(sc == dc, "Mismatched register sizes in 'imul'");
                    Instruction::with3(code, *dst, *sreg, *imm as i32).map_err(iced_err)
                }
                Operand::Mem(spec) => {
                    if let Some(sz) = spec.size {
                        ensure!(
                            sz.bits() == reg_bits(*dc)?,
                            "Memory size mismatch in 'imul'"
                        );
                    }
                    Instruction::with3(code, *dst, mem(spec)?, *imm as i32).map_err(iced_err)
                }
                Operand::Imm(_) => bail!("Invalid second operand for 'imul'"),
            }
        }
        _ => bail!("Invalid operands for 'imul'"),
    }
}

fn build_shift(
    m: &str,
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
) -> Result<Instruction> {
    ensure!(ops.len() == 2, "'{m}' expects 2 operands");
    let (c8_1, c16_1, c32_1, c64_1, c8_cl, c16_cl, c32_cl, c64_cl, c8_i, c16_i, c32_i, c64_i) =
        match m {
            "shl" | "sal" => (
                Code::Shl_rm8_1,
                Code::Shl_rm16_1,
                Code::Shl_rm32_1,
                Code::Shl_rm64_1,
                Code::Shl_rm8_CL,
                Code::Shl_rm16_CL,
                Code::Shl_rm32_CL,
                Code::Shl_rm64_CL,
                Code::Shl_rm8_imm8,
                Code::Shl_rm16_imm8,
                Code::Shl_rm32_imm8,
                Code::Shl_rm64_imm8,
            ),
            "shr" => (
                Code::Shr_rm8_1,
                Code::Shr_rm16_1,
                Code::Shr_rm32_1,
                Code::Shr_rm64_1,
                Code::Shr_rm8_CL,
                Code::Shr_rm16_CL,
                Code::Shr_rm32_CL,
                Code::Shr_rm64_CL,
                Code::Shr_rm8_imm8,
                Code::Shr_rm16_imm8,
                Code::Shr_rm32_imm8,
                Code::Shr_rm64_imm8,
            ),
            "sar" => (
                Code::Sar_rm8_1,
                Code::Sar_rm16_1,
                Code::Sar_rm32_1,
                Code::Sar_rm64_1,
                Code::Sar_rm8_CL,
                Code::Sar_rm16_CL,
                Code::Sar_rm32_CL,
                Code::Sar_rm64_CL,
                Code::Sar_rm8_imm8,
                Code::Sar_rm16_imm8,
                Code::Sar_rm32_imm8,
                Code::Sar_rm64_imm8,
            ),
            "rol" => (
                Code::Rol_rm8_1,
                Code::Rol_rm16_1,
                Code::Rol_rm32_1,
                Code::Rol_rm64_1,
                Code::Rol_rm8_CL,
                Code::Rol_rm16_CL,
                Code::Rol_rm32_CL,
                Code::Rol_rm64_CL,
                Code::Rol_rm8_imm8,
                Code::Rol_rm16_imm8,
                Code::Rol_rm32_imm8,
                Code::Rol_rm64_imm8,
            ),
            "ror" => (
                Code::Ror_rm8_1,
                Code::Ror_rm16_1,
                Code::Ror_rm32_1,
                Code::Ror_rm64_1,
                Code::Ror_rm8_CL,
                Code::Ror_rm16_CL,
                Code::Ror_rm32_CL,
                Code::Ror_rm64_CL,
                Code::Ror_rm8_imm8,
                Code::Ror_rm16_imm8,
                Code::Ror_rm32_imm8,
                Code::Ror_rm64_imm8,
            ),
            _ => unreachable!(),
        };
    let pick = |bits: u32, count: &Operand| -> Result<Code> {
        match count {
            Operand::Reg(Register::CL, _) => Ok(match bits {
                8 => c8_cl,
                16 => c16_cl,
                32 => c32_cl,
                64 => c64_cl,
                _ => unreachable!(),
            }),
            Operand::Imm(1) => Ok(match bits {
                8 => c8_1,
                16 => c16_1,
                32 => c32_1,
                64 => c64_1,
                _ => unreachable!(),
            }),
            Operand::Imm(v) if (0..=255).contains(v) => Ok(match bits {
                8 => c8_i,
                16 => c16_i,
                32 => c32_i,
                64 => c64_i,
                _ => unreachable!(),
            }),
            _ => bail!("Shift count must be CL or an 8-bit immediate"),
        }
    };
    match (&ops[0], &ops[1]) {
        (Operand::Reg(dst, dc), Operand::Reg(Register::CL, _)) => {
            Instruction::with2(pick(reg_bits(*dc)?, &ops[1])?, *dst, Register::CL).map_err(iced_err)
        }
        (Operand::Reg(dst, dc), Operand::Imm(imm)) => {
            Instruction::with2(pick(reg_bits(*dc)?, &ops[1])?, *dst, *imm as u32).map_err(iced_err)
        }
        (Operand::Mem(spec), Operand::Reg(Register::CL, _)) => {
            let sz = spec.size.unwrap_or(SizeHint::Dword);
            ensure!(
                matches!(
                    sz,
                    SizeHint::Byte | SizeHint::Word | SizeHint::Dword | SizeHint::Qword
                ),
                "'{m}' does not accept {sz:?}"
            );
            Instruction::with2(pick(sz.bits(), &ops[1])?, mem(spec)?, Register::CL)
                .map_err(iced_err)
        }
        (Operand::Mem(spec), Operand::Imm(imm)) => {
            let sz = spec.size.unwrap_or(SizeHint::Dword);
            ensure!(
                matches!(
                    sz,
                    SizeHint::Byte | SizeHint::Word | SizeHint::Dword | SizeHint::Qword
                ),
                "'{m}' does not accept {sz:?}"
            );
            Instruction::with2(pick(sz.bits(), &ops[1])?, mem(spec)?, *imm as u32).map_err(iced_err)
        }
        _ => bail!("Invalid operands for '{m}'"),
    }
}

fn build_setcc(
    m: &str,
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
) -> Result<Instruction> {
    ensure!(ops.len() == 1, "'{m}' expects 1 operand");
    let code = match m {
        "sete" | "setz" => Code::Sete_rm8,
        "setne" | "setnz" => Code::Setne_rm8,
        "setg" | "setnle" => Code::Setg_rm8,
        "setge" | "setnl" => Code::Setge_rm8,
        "setl" | "setnge" => Code::Setl_rm8,
        "setle" | "setng" => Code::Setle_rm8,
        "seta" | "setnbe" => Code::Seta_rm8,
        "setae" | "setnb" | "setnc" => Code::Setae_rm8,
        "setb" | "setnae" | "setc" => Code::Setb_rm8,
        "setbe" | "setna" => Code::Setbe_rm8,
        _ => unreachable!(),
    };
    match &ops[0] {
        Operand::Reg(r, RegClass::Gpr8) => Instruction::with1(code, *r).map_err(iced_err),
        Operand::Mem(spec) => {
            ensure!(
                spec.size.is_none() || spec.size == Some(SizeHint::Byte),
                "'{m}' memory operand must be byte"
            );
            Instruction::with1(code, mem(spec)?).map_err(iced_err)
        }
        _ => bail!("'{m}' requires an 8-bit register or memory operand"),
    }
}

fn build_rm_r(
    m: &str,
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
) -> Result<Instruction> {
    ensure!(ops.len() == 2, "'{m}' expects 2 operands");
    let (c8, c16, c32, c64) = match m {
        "xadd" => (
            Code::Xadd_rm8_r8,
            Code::Xadd_rm16_r16,
            Code::Xadd_rm32_r32,
            Code::Xadd_rm64_r64,
        ),
        "cmpxchg" => (
            Code::Cmpxchg_rm8_r8,
            Code::Cmpxchg_rm16_r16,
            Code::Cmpxchg_rm32_r32,
            Code::Cmpxchg_rm64_r64,
        ),
        _ => unreachable!(),
    };
    let pick = |c: RegClass| -> Result<Code> {
        Ok(match c {
            RegClass::Gpr8 => c8,
            RegClass::Gpr16 => c16,
            RegClass::Gpr32 => c32,
            RegClass::Gpr64 => c64,
            _ => bail!("Invalid register class for '{m}'"),
        })
    };
    match (&ops[0], &ops[1]) {
        (Operand::Reg(d, dc), Operand::Reg(s, sc)) => {
            ensure!(dc == sc, "Mismatched register sizes in '{m}'");
            Instruction::with2(pick(*dc)?, *d, *s).map_err(iced_err)
        }
        (Operand::Mem(spec), Operand::Reg(s, sc)) => {
            if let Some(sz) = spec.size {
                ensure!(sz.bits() == reg_bits(*sc)?, "Memory size mismatch in '{m}'");
            }
            Instruction::with2(pick(*sc)?, mem(spec)?, *s).map_err(iced_err)
        }
        _ => bail!("Invalid operands for '{m}'"),
    }
}

fn build_bit_test(
    m: &str,
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
) -> Result<Instruction> {
    ensure!(ops.len() == 2, "'{m}' expects 2 operands");
    let (r16, r32, r64, i16, i32, i64) = match m {
        "bt" => (
            Code::Bt_rm16_r16,
            Code::Bt_rm32_r32,
            Code::Bt_rm64_r64,
            Code::Bt_rm16_imm8,
            Code::Bt_rm32_imm8,
            Code::Bt_rm64_imm8,
        ),
        "bts" => (
            Code::Bts_rm16_r16,
            Code::Bts_rm32_r32,
            Code::Bts_rm64_r64,
            Code::Bts_rm16_imm8,
            Code::Bts_rm32_imm8,
            Code::Bts_rm64_imm8,
        ),
        "btr" => (
            Code::Btr_rm16_r16,
            Code::Btr_rm32_r32,
            Code::Btr_rm64_r64,
            Code::Btr_rm16_imm8,
            Code::Btr_rm32_imm8,
            Code::Btr_rm64_imm8,
        ),
        "btc" => (
            Code::Btc_rm16_r16,
            Code::Btc_rm32_r32,
            Code::Btc_rm64_r64,
            Code::Btc_rm16_imm8,
            Code::Btc_rm32_imm8,
            Code::Btc_rm64_imm8,
        ),
        _ => unreachable!(),
    };
    match (&ops[0], &ops[1]) {
        (Operand::Reg(d, dc), Operand::Reg(s, sc)) => {
            ensure!(dc == sc, "Mismatched register sizes in '{m}'");
            let code = match dc {
                RegClass::Gpr16 => r16,
                RegClass::Gpr32 => r32,
                RegClass::Gpr64 => r64,
                _ => bail!("'{m}' requires 16/32/64-bit register"),
            };
            Instruction::with2(code, *d, *s).map_err(iced_err)
        }
        (Operand::Mem(spec), Operand::Reg(s, sc)) => {
            let code = match sc {
                RegClass::Gpr16 => r16,
                RegClass::Gpr32 => r32,
                RegClass::Gpr64 => r64,
                _ => bail!("'{m}' requires 16/32/64-bit register"),
            };
            Instruction::with2(code, mem(spec)?, *s).map_err(iced_err)
        }
        (Operand::Reg(d, dc), Operand::Imm(imm)) => {
            ensure!((0..=255).contains(imm), "'{m}' bit index must be 0..=255");
            let code = match dc {
                RegClass::Gpr16 => i16,
                RegClass::Gpr32 => i32,
                RegClass::Gpr64 => i64,
                _ => bail!("'{m}' requires 16/32/64-bit register"),
            };
            Instruction::with2(code, *d, *imm as u32).map_err(iced_err)
        }
        (Operand::Mem(spec), Operand::Imm(imm)) => {
            ensure!((0..=255).contains(imm), "'{m}' bit index must be 0..=255");
            let code = match spec.size.unwrap_or(SizeHint::Dword) {
                SizeHint::Word => i16,
                SizeHint::Dword => i32,
                SizeHint::Qword => i64,
                _ => bail!("'{m}' memory operand must be word, dword, or qword"),
            };
            Instruction::with2(code, mem(spec)?, *imm as u32).map_err(iced_err)
        }
        _ => bail!("Invalid operands for '{m}'"),
    }
}

fn build_bit_scan(
    m: &str,
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
) -> Result<Instruction> {
    ensure!(ops.len() == 2, "'{m}' expects 2 operands");
    let Operand::Reg(dst, dc) = ops[0] else {
        bail!("'{m}' destination must be a 16/32/64-bit register");
    };
    let (c16, c32, c64) = match m {
        "bsf" => (Code::Bsf_r16_rm16, Code::Bsf_r32_rm32, Code::Bsf_r64_rm64),
        "bsr" => (Code::Bsr_r16_rm16, Code::Bsr_r32_rm32, Code::Bsr_r64_rm64),
        "popcnt" => (
            Code::Popcnt_r16_rm16,
            Code::Popcnt_r32_rm32,
            Code::Popcnt_r64_rm64,
        ),
        "tzcnt" => (
            Code::Tzcnt_r16_rm16,
            Code::Tzcnt_r32_rm32,
            Code::Tzcnt_r64_rm64,
        ),
        "lzcnt" => (
            Code::Lzcnt_r16_rm16,
            Code::Lzcnt_r32_rm32,
            Code::Lzcnt_r64_rm64,
        ),
        _ => unreachable!(),
    };
    let code = match dc {
        RegClass::Gpr16 => c16,
        RegClass::Gpr32 => c32,
        RegClass::Gpr64 => c64,
        _ => bail!("'{m}' destination must be a 16/32/64-bit register"),
    };
    match &ops[1] {
        Operand::Reg(src, sc) => {
            ensure!(*sc == dc, "Mismatched register sizes in '{m}'");
            Instruction::with2(code, dst, *src).map_err(iced_err)
        }
        Operand::Mem(spec) => Instruction::with2(code, dst, mem(spec)?).map_err(iced_err),
        _ => bail!("Invalid source operand for '{m}'"),
    }
}

fn build_double_shift(
    m: &str,
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
) -> Result<Instruction> {
    ensure!(ops.len() == 3, "'{m}' expects 3 operands");
    let Operand::Reg(src, sc) = ops[1] else {
        bail!("'{m}' second operand must be a register");
    };
    let (c16_i, c32_i, c64_i, c16_cl, c32_cl, c64_cl) = if m == "shld" {
        (
            Code::Shld_rm16_r16_imm8,
            Code::Shld_rm32_r32_imm8,
            Code::Shld_rm64_r64_imm8,
            Code::Shld_rm16_r16_CL,
            Code::Shld_rm32_r32_CL,
            Code::Shld_rm64_r64_CL,
        )
    } else {
        (
            Code::Shrd_rm16_r16_imm8,
            Code::Shrd_rm32_r32_imm8,
            Code::Shrd_rm64_r64_imm8,
            Code::Shrd_rm16_r16_CL,
            Code::Shrd_rm32_r32_CL,
            Code::Shrd_rm64_r64_CL,
        )
    };
    let is_cl = matches!(ops[2], Operand::Reg(Register::CL, _));
    let code = match (sc, is_cl) {
        (RegClass::Gpr16, false) => c16_i,
        (RegClass::Gpr32, false) => c32_i,
        (RegClass::Gpr64, false) => c64_i,
        (RegClass::Gpr16, true) => c16_cl,
        (RegClass::Gpr32, true) => c32_cl,
        (RegClass::Gpr64, true) => c64_cl,
        _ => bail!("'{m}' requires 16/32/64-bit register"),
    };
    match (&ops[0], &ops[2]) {
        (Operand::Reg(d, dc), Operand::Reg(Register::CL, _)) => {
            ensure!(*dc == sc, "Mismatched register sizes in '{m}'");
            Instruction::with3(code, *d, src, Register::CL).map_err(iced_err)
        }
        (Operand::Reg(d, dc), Operand::Imm(imm)) if (0..=255).contains(imm) => {
            ensure!(*dc == sc, "Mismatched register sizes in '{m}'");
            Instruction::with3(code, *d, src, *imm as u32).map_err(iced_err)
        }
        (Operand::Mem(spec), Operand::Reg(Register::CL, _)) => {
            Instruction::with3(code, mem(spec)?, src, Register::CL).map_err(iced_err)
        }
        (Operand::Mem(spec), Operand::Imm(imm)) if (0..=255).contains(imm) => {
            Instruction::with3(code, mem(spec)?, src, *imm as u32).map_err(iced_err)
        }
        _ => bail!("Invalid operands for '{m}'"),
    }
}

fn build_x87(
    m: &str,
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
) -> Result<Instruction> {
    // Zero-operand x87 instructions
    let zero_op = match m {
        "fldz" => Some(Code::Fldz),
        "fld1" => Some(Code::Fld1),
        "fldpi" => Some(Code::Fldpi),
        "fldl2t" => Some(Code::Fldl2t),
        "fldl2e" => Some(Code::Fldl2e),
        "fldlg2" => Some(Code::Fldlg2),
        "fldln2" => Some(Code::Fldln2),
        "fchs" => Some(Code::Fchs),
        "fabs" => Some(Code::Fabs),
        "fsqrt" => Some(Code::Fsqrt),
        "fsin" => Some(Code::Fsin),
        "fcos" => Some(Code::Fcos),
        "fsincos" => Some(Code::Fsincos),
        "fptan" => Some(Code::Fptan),
        "fpatan" => Some(Code::Fpatan),
        "ftst" => Some(Code::Ftst),
        "fxam" => Some(Code::Fxam),
        "fscale" => Some(Code::Fscale),
        "frndint" => Some(Code::Frndint),
        "f2xm1" => Some(Code::F2xm1),
        "fyl2x" => Some(Code::Fyl2x),
        "fyl2xp1" => Some(Code::Fyl2xp1),
        "fprem" => Some(Code::Fprem),
        "fprem1" => Some(Code::Fprem1),
        "fdecstp" => Some(Code::Fdecstp),
        "fincstp" => Some(Code::Fincstp),
        "fnop" => Some(Code::Fnop),
        "fwait" | "wait" => Some(Code::Wait),
        "finit" | "fninit" => Some(Code::Fninit),
        "fclex" | "fnclex" => Some(Code::Fnclex),
        "fcompp" => Some(Code::Fcompp),
        "fucompp" => Some(Code::Fucompp),
        _ => None,
    };
    if let Some(code) = zero_op {
        ensure!(ops.is_empty(), "'{m}' takes no operands");
        return Ok(Instruction::with(code));
    }

    match m {
        "fld" | "fst" | "fstp" => {
            ensure!(ops.len() == 1, "'{m}' expects 1 operand");
            match &ops[0] {
                Operand::Reg(r, RegClass::St) => {
                    let code = match m {
                        "fld" => Code::Fld_sti,
                        "fst" => Code::Fst_sti,
                        _ => Code::Fstp_sti,
                    };
                    Instruction::with1(code, *r).map_err(iced_err)
                }
                Operand::Mem(spec) => {
                    let code = match (m, spec.size.unwrap_or(SizeHint::Dword)) {
                        ("fld", SizeHint::Dword) => Code::Fld_m32fp,
                        ("fld", SizeHint::Qword) => Code::Fld_m64fp,
                        ("fld", SizeHint::Tbyte) => Code::Fld_m80fp,
                        ("fst", SizeHint::Dword) => Code::Fst_m32fp,
                        ("fst", SizeHint::Qword) => Code::Fst_m64fp,
                        ("fstp", SizeHint::Dword) => Code::Fstp_m32fp,
                        ("fstp", SizeHint::Qword) => Code::Fstp_m64fp,
                        ("fstp", SizeHint::Tbyte) => Code::Fstp_m80fp,
                        _ => bail!("Invalid memory size for '{m}'"),
                    };
                    Instruction::with1(code, mem(spec)?).map_err(iced_err)
                }
                _ => bail!("Invalid operand for '{m}'"),
            }
        }
        "fild" | "fist" | "fistp" | "fisttp" => {
            ensure!(ops.len() == 1, "'{m}' expects 1 memory operand");
            let Operand::Mem(spec) = &ops[0] else {
                bail!("'{m}' expects a memory operand");
            };
            let code = match (m, spec.size.unwrap_or(SizeHint::Dword)) {
                ("fild", SizeHint::Word) => Code::Fild_m16int,
                ("fild", SizeHint::Dword) => Code::Fild_m32int,
                ("fild", SizeHint::Qword) => Code::Fild_m64int,
                ("fist", SizeHint::Word) => Code::Fist_m16int,
                ("fist", SizeHint::Dword) => Code::Fist_m32int,
                ("fistp", SizeHint::Word) => Code::Fistp_m16int,
                ("fistp", SizeHint::Dword) => Code::Fistp_m32int,
                ("fistp", SizeHint::Qword) => Code::Fistp_m64int,
                ("fisttp", SizeHint::Word) => Code::Fisttp_m16int,
                ("fisttp", SizeHint::Dword) => Code::Fisttp_m32int,
                ("fisttp", SizeHint::Qword) => Code::Fisttp_m64int,
                _ => bail!("Invalid memory size for '{m}'"),
            };
            Instruction::with1(code, mem(spec)?).map_err(iced_err)
        }
        "fadd" | "fsub" | "fsubr" | "fmul" | "fdiv" | "fdivr" => {
            let (m32, m64, st0_sti, sti_st0) = match m {
                "fadd" => (
                    Code::Fadd_m32fp,
                    Code::Fadd_m64fp,
                    Code::Fadd_st0_sti,
                    Code::Fadd_sti_st0,
                ),
                "fsub" => (
                    Code::Fsub_m32fp,
                    Code::Fsub_m64fp,
                    Code::Fsub_st0_sti,
                    Code::Fsub_sti_st0,
                ),
                "fsubr" => (
                    Code::Fsubr_m32fp,
                    Code::Fsubr_m64fp,
                    Code::Fsubr_st0_sti,
                    Code::Fsubr_sti_st0,
                ),
                "fmul" => (
                    Code::Fmul_m32fp,
                    Code::Fmul_m64fp,
                    Code::Fmul_st0_sti,
                    Code::Fmul_sti_st0,
                ),
                "fdiv" => (
                    Code::Fdiv_m32fp,
                    Code::Fdiv_m64fp,
                    Code::Fdiv_st0_sti,
                    Code::Fdiv_sti_st0,
                ),
                "fdivr" => (
                    Code::Fdivr_m32fp,
                    Code::Fdivr_m64fp,
                    Code::Fdivr_st0_sti,
                    Code::Fdivr_sti_st0,
                ),
                _ => unreachable!(),
            };
            match ops {
                [Operand::Mem(spec)] => {
                    let code = match spec.size.unwrap_or(SizeHint::Dword) {
                        SizeHint::Dword => m32,
                        SizeHint::Qword => m64,
                        _ => bail!("'{m}' memory operand must be dword or qword"),
                    };
                    Instruction::with1(code, mem(spec)?).map_err(iced_err)
                }
                [Operand::Reg(r, RegClass::St)] => {
                    Instruction::with2(st0_sti, Register::ST0, *r).map_err(iced_err)
                }
                [
                    Operand::Reg(Register::ST0, RegClass::St),
                    Operand::Reg(r, RegClass::St),
                ] => Instruction::with2(st0_sti, Register::ST0, *r).map_err(iced_err),
                [
                    Operand::Reg(r, RegClass::St),
                    Operand::Reg(Register::ST0, RegClass::St),
                ] => Instruction::with2(sti_st0, *r, Register::ST0).map_err(iced_err),
                _ => bail!("Invalid operands for '{m}'"),
            }
        }
        "faddp" | "fsubp" | "fsubrp" | "fmulp" | "fdivp" | "fdivrp" => {
            let code = match m {
                "faddp" => Code::Faddp_sti_st0,
                "fsubp" => Code::Fsubp_sti_st0,
                "fsubrp" => Code::Fsubrp_sti_st0,
                "fmulp" => Code::Fmulp_sti_st0,
                "fdivp" => Code::Fdivp_sti_st0,
                "fdivrp" => Code::Fdivrp_sti_st0,
                _ => unreachable!(),
            };
            match ops {
                [] => Instruction::with2(code, Register::ST1, Register::ST0).map_err(iced_err),
                [Operand::Reg(r, RegClass::St)]
                | [
                    Operand::Reg(r, RegClass::St),
                    Operand::Reg(Register::ST0, RegClass::St),
                ] => Instruction::with2(code, *r, Register::ST0).map_err(iced_err),
                _ => bail!("Invalid operands for '{m}'"),
            }
        }
        "fiadd" | "fisub" | "fisubr" | "fimul" | "fidiv" | "fidivr" | "ficom" | "ficomp" => {
            ensure!(ops.len() == 1, "'{m}' expects 1 memory operand");
            let Operand::Mem(spec) = &ops[0] else {
                bail!("'{m}' expects a memory operand");
            };
            let (m16, m32) = match m {
                "fiadd" => (Code::Fiadd_m16int, Code::Fiadd_m32int),
                "fisub" => (Code::Fisub_m16int, Code::Fisub_m32int),
                "fisubr" => (Code::Fisubr_m16int, Code::Fisubr_m32int),
                "fimul" => (Code::Fimul_m16int, Code::Fimul_m32int),
                "fidiv" => (Code::Fidiv_m16int, Code::Fidiv_m32int),
                "fidivr" => (Code::Fidivr_m16int, Code::Fidivr_m32int),
                "ficom" => (Code::Ficom_m16int, Code::Ficom_m32int),
                "ficomp" => (Code::Ficomp_m16int, Code::Ficomp_m32int),
                _ => unreachable!(),
            };
            let code = match spec.size.unwrap_or(SizeHint::Dword) {
                SizeHint::Word => m16,
                SizeHint::Dword => m32,
                _ => bail!("'{m}' memory operand must be word or dword"),
            };
            Instruction::with1(code, mem(spec)?).map_err(iced_err)
        }
        "fcom" | "fcomp" => {
            let (m32, m64, sti) = if m == "fcom" {
                (Code::Fcom_m32fp, Code::Fcom_m64fp, Code::Fcom_st0_sti)
            } else {
                (Code::Fcomp_m32fp, Code::Fcomp_m64fp, Code::Fcomp_st0_sti)
            };
            match ops {
                [] => Instruction::with2(sti, Register::ST0, Register::ST1).map_err(iced_err),
                [Operand::Reg(r, RegClass::St)]
                | [
                    Operand::Reg(Register::ST0, RegClass::St),
                    Operand::Reg(r, RegClass::St),
                ] => Instruction::with2(sti, Register::ST0, *r).map_err(iced_err),
                [Operand::Mem(spec)] => {
                    let code = match spec.size.unwrap_or(SizeHint::Dword) {
                        SizeHint::Dword => m32,
                        SizeHint::Qword => m64,
                        _ => bail!("'{m}' memory operand must be dword or qword"),
                    };
                    Instruction::with1(code, mem(spec)?).map_err(iced_err)
                }
                _ => bail!("Invalid operands for '{m}'"),
            }
        }
        "fucom" | "fucomp" => {
            let code = if m == "fucom" {
                Code::Fucom_st0_sti
            } else {
                Code::Fucomp_st0_sti
            };
            match ops {
                [] => Instruction::with2(code, Register::ST0, Register::ST1).map_err(iced_err),
                [Operand::Reg(r, RegClass::St)]
                | [
                    Operand::Reg(Register::ST0, RegClass::St),
                    Operand::Reg(r, RegClass::St),
                ] => Instruction::with2(code, Register::ST0, *r).map_err(iced_err),
                _ => bail!("Invalid operands for '{m}'"),
            }
        }
        "fcomi" | "fcomip" | "fucomi" | "fucomip" | "fcmovb" | "fcmove" | "fcmovbe" | "fcmovu"
        | "fcmovnb" | "fcmovne" | "fcmovnbe" | "fcmovnu" => {
            let code = match m {
                "fcomi" => Code::Fcomi_st0_sti,
                "fcomip" => Code::Fcomip_st0_sti,
                "fucomi" => Code::Fucomi_st0_sti,
                "fucomip" => Code::Fucomip_st0_sti,
                "fcmovb" => Code::Fcmovb_st0_sti,
                "fcmove" => Code::Fcmove_st0_sti,
                "fcmovbe" => Code::Fcmovbe_st0_sti,
                "fcmovu" => Code::Fcmovu_st0_sti,
                "fcmovnb" => Code::Fcmovnb_st0_sti,
                "fcmovne" => Code::Fcmovne_st0_sti,
                "fcmovnbe" => Code::Fcmovnbe_st0_sti,
                "fcmovnu" => Code::Fcmovnu_st0_sti,
                _ => unreachable!(),
            };
            match ops {
                [Operand::Reg(r, RegClass::St)]
                | [
                    Operand::Reg(Register::ST0, RegClass::St),
                    Operand::Reg(r, RegClass::St),
                ] => Instruction::with2(code, Register::ST0, *r).map_err(iced_err),
                _ => bail!("Invalid operands for '{m}'"),
            }
        }
        "fxch" => match ops {
            [] => Instruction::with2(Code::Fxch_st0_sti, Register::ST0, Register::ST1)
                .map_err(iced_err),
            [Operand::Reg(r, RegClass::St)]
            | [
                Operand::Reg(Register::ST0, RegClass::St),
                Operand::Reg(r, RegClass::St),
            ] => Instruction::with2(Code::Fxch_st0_sti, Register::ST0, *r).map_err(iced_err),
            _ => bail!("Invalid operands for 'fxch'"),
        },
        "ffree" => match ops {
            [Operand::Reg(r, RegClass::St)] => {
                Instruction::with1(Code::Ffree_sti, *r).map_err(iced_err)
            }
            _ => bail!("'ffree' expects an st(i) register"),
        },
        "fstsw" | "fnstsw" => match ops {
            [Operand::Reg(Register::AX, _)] => {
                Instruction::with1(Code::Fnstsw_AX, Register::AX).map_err(iced_err)
            }
            [Operand::Mem(spec)] => {
                Instruction::with1(Code::Fnstsw_m2byte, mem(spec)?).map_err(iced_err)
            }
            _ => bail!("'{m}' expects 'ax' or word memory operand"),
        },
        "fldcw" | "fstcw" | "fnstcw" => {
            ensure!(ops.len() == 1, "'{m}' expects 1 memory operand");
            let Operand::Mem(spec) = &ops[0] else {
                bail!("'{m}' expects a memory operand");
            };
            let code = if m == "fldcw" {
                Code::Fldcw_m2byte
            } else {
                Code::Fnstcw_m2byte
            };
            Instruction::with1(code, mem(spec)?).map_err(iced_err)
        }
        _ => bail!("Unsupported x87 instruction '{m}'"),
    }
}

fn build_sse(
    m: &str,
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
) -> Result<Instruction> {
    // 3-operand SSE instructions with imm8
    if matches!(
        m,
        "shufps"
            | "shufpd"
            | "pshufd"
            | "pshuflw"
            | "pshufhw"
            | "roundss"
            | "roundsd"
            | "roundps"
            | "roundpd"
            | "cmpss"
            | "cmpsd"
            | "cmpps"
            | "cmppd"
    ) {
        ensure!(ops.len() == 3, "'{m}' expects 3 operands");
        let Operand::Reg(d, RegClass::Xmm) = ops[0] else {
            bail!("'{m}' destination must be an xmm register");
        };
        let Operand::Imm(imm) = ops[2] else {
            bail!("'{m}' third operand must be an 8-bit immediate");
        };
        ensure!((0..=255).contains(&imm), "'{m}' immediate must be 0..=255");
        let code = match m {
            "shufps" => Code::Shufps_xmm_xmmm128_imm8,
            "shufpd" => Code::Shufpd_xmm_xmmm128_imm8,
            "pshufd" => Code::Pshufd_xmm_xmmm128_imm8,
            "pshuflw" => Code::Pshuflw_xmm_xmmm128_imm8,
            "pshufhw" => Code::Pshufhw_xmm_xmmm128_imm8,
            "roundss" => Code::Roundss_xmm_xmmm32_imm8,
            "roundsd" => Code::Roundsd_xmm_xmmm64_imm8,
            "roundps" => Code::Roundps_xmm_xmmm128_imm8,
            "roundpd" => Code::Roundpd_xmm_xmmm128_imm8,
            "cmpss" => Code::Cmpss_xmm_xmmm32_imm8,
            "cmpsd" => Code::Cmpsd_xmm_xmmm64_imm8,
            "cmpps" => Code::Cmpps_xmm_xmmm128_imm8,
            "cmppd" => Code::Cmppd_xmm_xmmm128_imm8,
            _ => unreachable!(),
        };
        return match &ops[1] {
            Operand::Reg(s, RegClass::Xmm) => {
                Instruction::with3(code, d, *s, imm as u32).map_err(iced_err)
            }
            Operand::Mem(spec) => {
                Instruction::with3(code, d, mem(spec)?, imm as u32).map_err(iced_err)
            }
            _ => bail!("Invalid source operand for '{m}'"),
        };
    }

    ensure!(ops.len() == 2, "'{m}' expects 2 operands");
    match m {
        "movss" | "movsd" | "movaps" | "movups" | "movdqa" | "movdqu" => {
            let (to_xmm, to_mem) = match m {
                "movss" => (Code::Movss_xmm_xmmm32, Code::Movss_xmmm32_xmm),
                "movsd" => (Code::Movsd_xmm_xmmm64, Code::Movsd_xmmm64_xmm),
                "movaps" => (Code::Movaps_xmm_xmmm128, Code::Movaps_xmmm128_xmm),
                "movups" => (Code::Movups_xmm_xmmm128, Code::Movups_xmmm128_xmm),
                "movdqa" => (Code::Movdqa_xmm_xmmm128, Code::Movdqa_xmmm128_xmm),
                "movdqu" => (Code::Movdqu_xmm_xmmm128, Code::Movdqu_xmmm128_xmm),
                _ => unreachable!(),
            };
            match (&ops[0], &ops[1]) {
                (Operand::Reg(d, RegClass::Xmm), Operand::Reg(s, RegClass::Xmm)) => {
                    Instruction::with2(to_xmm, *d, *s).map_err(iced_err)
                }
                (Operand::Reg(d, RegClass::Xmm), Operand::Mem(spec)) => {
                    Instruction::with2(to_xmm, *d, mem(spec)?).map_err(iced_err)
                }
                (Operand::Mem(spec), Operand::Reg(s, RegClass::Xmm)) => {
                    Instruction::with2(to_mem, mem(spec)?, *s).map_err(iced_err)
                }
                _ => bail!("Invalid operands for '{m}'"),
            }
        }
        "movlps" | "movhps" | "movlpd" | "movhpd" => {
            let (to_xmm, to_mem) = match m {
                "movlps" => (Code::Movlps_xmm_m64, Code::Movlps_m64_xmm),
                "movhps" => (Code::Movhps_xmm_m64, Code::Movhps_m64_xmm),
                "movlpd" => (Code::Movlpd_xmm_m64, Code::Movlpd_m64_xmm),
                "movhpd" => (Code::Movhpd_xmm_m64, Code::Movhpd_m64_xmm),
                _ => unreachable!(),
            };
            match (&ops[0], &ops[1]) {
                (Operand::Reg(d, RegClass::Xmm), Operand::Mem(spec)) => {
                    Instruction::with2(to_xmm, *d, mem(spec)?).map_err(iced_err)
                }
                (Operand::Mem(spec), Operand::Reg(s, RegClass::Xmm)) => {
                    Instruction::with2(to_mem, mem(spec)?, *s).map_err(iced_err)
                }
                _ => bail!("Invalid operands for '{m}'"),
            }
        }
        "movlhps" | "movhlps" => {
            let code = if m == "movlhps" {
                Code::Movlhps_xmm_xmm
            } else {
                Code::Movhlps_xmm_xmm
            };
            match (&ops[0], &ops[1]) {
                (Operand::Reg(d, RegClass::Xmm), Operand::Reg(s, RegClass::Xmm)) => {
                    Instruction::with2(code, *d, *s).map_err(iced_err)
                }
                _ => bail!("'{m}' expects two xmm registers"),
            }
        }
        "movntps" | "movntpd" | "movntdq" => {
            let code = match m {
                "movntps" => Code::Movntps_m128_xmm,
                "movntpd" => Code::Movntpd_m128_xmm,
                _ => Code::Movntdq_m128_xmm,
            };
            match (&ops[0], &ops[1]) {
                (Operand::Mem(spec), Operand::Reg(s, RegClass::Xmm)) => {
                    Instruction::with2(code, mem(spec)?, *s).map_err(iced_err)
                }
                _ => bail!("'{m}' expects (mem128, xmm)"),
            }
        }
        "movmskps" | "movmskpd" | "pmovmskb" => {
            let (c32, c64) = match m {
                "movmskps" => (Code::Movmskps_r32_xmm, Code::Movmskps_r64_xmm),
                "movmskpd" => (Code::Movmskpd_r32_xmm, Code::Movmskpd_r64_xmm),
                _ => (Code::Pmovmskb_r32_xmm, Code::Pmovmskb_r64_xmm),
            };
            match (&ops[0], &ops[1]) {
                (Operand::Reg(d, RegClass::Gpr32), Operand::Reg(s, RegClass::Xmm)) => {
                    Instruction::with2(c32, *d, *s).map_err(iced_err)
                }
                (Operand::Reg(d, RegClass::Gpr64), Operand::Reg(s, RegClass::Xmm)) => {
                    Instruction::with2(c64, *d, *s).map_err(iced_err)
                }
                _ => bail!("'{m}' expects (r32/r64, xmm)"),
            }
        }
        "pslld" | "psrld" | "psrad" | "psllq" | "psrlq" | "pslldq" | "psrldq" => {
            let Operand::Reg(d, RegClass::Xmm) = ops[0] else {
                bail!("'{m}' destination must be an xmm register");
            };
            match &ops[1] {
                Operand::Imm(imm) if (0..=255).contains(imm) => {
                    let code = match m {
                        "pslld" => Code::Pslld_xmm_imm8,
                        "psrld" => Code::Psrld_xmm_imm8,
                        "psrad" => Code::Psrad_xmm_imm8,
                        "psllq" => Code::Psllq_xmm_imm8,
                        "psrlq" => Code::Psrlq_xmm_imm8,
                        "pslldq" => Code::Pslldq_xmm_imm8,
                        _ => Code::Psrldq_xmm_imm8,
                    };
                    Instruction::with2(code, d, *imm as u32).map_err(iced_err)
                }
                Operand::Reg(s, RegClass::Xmm) if !matches!(m, "pslldq" | "psrldq") => {
                    let code = match m {
                        "pslld" => Code::Pslld_xmm_xmmm128,
                        "psrld" => Code::Psrld_xmm_xmmm128,
                        "psrad" => Code::Psrad_xmm_xmmm128,
                        "psllq" => Code::Psllq_xmm_xmmm128,
                        _ => Code::Psrlq_xmm_xmmm128,
                    };
                    Instruction::with2(code, d, *s).map_err(iced_err)
                }
                Operand::Mem(spec) if !matches!(m, "pslldq" | "psrldq") => {
                    let code = match m {
                        "pslld" => Code::Pslld_xmm_xmmm128,
                        "psrld" => Code::Psrld_xmm_xmmm128,
                        "psrad" => Code::Psrad_xmm_xmmm128,
                        "psllq" => Code::Psllq_xmm_xmmm128,
                        _ => Code::Psrlq_xmm_xmmm128,
                    };
                    Instruction::with2(code, d, mem(spec)?).map_err(iced_err)
                }
                _ => bail!("Invalid operands for '{m}'"),
            }
        }
        "movd" => match (&ops[0], &ops[1]) {
            (Operand::Reg(d, RegClass::Xmm), Operand::Reg(s, RegClass::Gpr32)) => {
                Instruction::with2(Code::Movd_xmm_rm32, *d, *s).map_err(iced_err)
            }
            (Operand::Reg(d, RegClass::Xmm), Operand::Mem(spec)) => {
                Instruction::with2(Code::Movd_xmm_rm32, *d, mem(spec)?).map_err(iced_err)
            }
            (Operand::Reg(d, RegClass::Gpr32), Operand::Reg(s, RegClass::Xmm)) => {
                Instruction::with2(Code::Movd_rm32_xmm, *d, *s).map_err(iced_err)
            }
            (Operand::Mem(spec), Operand::Reg(s, RegClass::Xmm)) => {
                Instruction::with2(Code::Movd_rm32_xmm, mem(spec)?, *s).map_err(iced_err)
            }
            _ => bail!("Invalid operands for 'movd'"),
        },
        "movq" => match (&ops[0], &ops[1]) {
            (Operand::Reg(d, RegClass::Xmm), Operand::Reg(s, RegClass::Xmm)) => {
                Instruction::with2(Code::Movq_xmm_xmmm64, *d, *s).map_err(iced_err)
            }
            (Operand::Reg(d, RegClass::Xmm), Operand::Reg(s, RegClass::Gpr64)) => {
                Instruction::with2(Code::Movq_xmm_rm64, *d, *s).map_err(iced_err)
            }
            (Operand::Reg(d, RegClass::Gpr64), Operand::Reg(s, RegClass::Xmm)) => {
                Instruction::with2(Code::Movq_rm64_xmm, *d, *s).map_err(iced_err)
            }
            (Operand::Reg(d, RegClass::Xmm), Operand::Mem(spec)) => {
                Instruction::with2(Code::Movq_xmm_xmmm64, *d, mem(spec)?).map_err(iced_err)
            }
            (Operand::Mem(spec), Operand::Reg(s, RegClass::Xmm)) => {
                Instruction::with2(Code::Movq_xmmm64_xmm, mem(spec)?, *s).map_err(iced_err)
            }
            _ => bail!("Invalid operands for 'movq'"),
        },
        "cvtsi2ss" | "cvtsi2sd" => {
            let (c32, c64) = if m == "cvtsi2ss" {
                (Code::Cvtsi2ss_xmm_rm32, Code::Cvtsi2ss_xmm_rm64)
            } else {
                (Code::Cvtsi2sd_xmm_rm32, Code::Cvtsi2sd_xmm_rm64)
            };
            let Operand::Reg(d, RegClass::Xmm) = ops[0] else {
                bail!("'{m}' destination must be an xmm register");
            };
            match &ops[1] {
                Operand::Reg(s, RegClass::Gpr32) => {
                    Instruction::with2(c32, d, *s).map_err(iced_err)
                }
                Operand::Reg(s, RegClass::Gpr64) => {
                    Instruction::with2(c64, d, *s).map_err(iced_err)
                }
                Operand::Mem(spec) => match spec.size {
                    Some(SizeHint::Qword) => {
                        Instruction::with2(c64, d, mem(spec)?).map_err(iced_err)
                    }
                    Some(SizeHint::Dword) | None => {
                        Instruction::with2(c32, d, mem(spec)?).map_err(iced_err)
                    }
                    _ => bail!("'{m}' memory source must be dword or qword"),
                },
                _ => bail!("Invalid source operand for '{m}'"),
            }
        }
        "cvttss2si" | "cvttsd2si" | "cvtss2si" | "cvtsd2si" => {
            let (c32, c64) = match m {
                "cvttss2si" => (Code::Cvttss2si_r32_xmmm32, Code::Cvttss2si_r64_xmmm32),
                "cvttsd2si" => (Code::Cvttsd2si_r32_xmmm64, Code::Cvttsd2si_r64_xmmm64),
                "cvtss2si" => (Code::Cvtss2si_r32_xmmm32, Code::Cvtss2si_r64_xmmm32),
                "cvtsd2si" => (Code::Cvtsd2si_r32_xmmm64, Code::Cvtsd2si_r64_xmmm64),
                _ => unreachable!(),
            };
            let code = match ops[0] {
                Operand::Reg(_, RegClass::Gpr32) => c32,
                Operand::Reg(_, RegClass::Gpr64) => c64,
                _ => bail!("'{m}' destination must be r32 or r64"),
            };
            let Operand::Reg(d, _) = ops[0] else {
                unreachable!()
            };
            match &ops[1] {
                Operand::Reg(s, RegClass::Xmm) => Instruction::with2(code, d, *s).map_err(iced_err),
                Operand::Mem(spec) => Instruction::with2(code, d, mem(spec)?).map_err(iced_err),
                _ => bail!("Invalid source operand for '{m}'"),
            }
        }
        _ => {
            let code = match m {
                "addss" => Code::Addss_xmm_xmmm32,
                "addsd" => Code::Addsd_xmm_xmmm64,
                "addps" => Code::Addps_xmm_xmmm128,
                "addpd" => Code::Addpd_xmm_xmmm128,
                "subss" => Code::Subss_xmm_xmmm32,
                "subsd" => Code::Subsd_xmm_xmmm64,
                "subps" => Code::Subps_xmm_xmmm128,
                "subpd" => Code::Subpd_xmm_xmmm128,
                "mulss" => Code::Mulss_xmm_xmmm32,
                "mulsd" => Code::Mulsd_xmm_xmmm64,
                "mulps" => Code::Mulps_xmm_xmmm128,
                "mulpd" => Code::Mulpd_xmm_xmmm128,
                "divss" => Code::Divss_xmm_xmmm32,
                "divsd" => Code::Divsd_xmm_xmmm64,
                "divps" => Code::Divps_xmm_xmmm128,
                "divpd" => Code::Divpd_xmm_xmmm128,
                "sqrtss" => Code::Sqrtss_xmm_xmmm32,
                "sqrtsd" => Code::Sqrtsd_xmm_xmmm64,
                "sqrtps" => Code::Sqrtps_xmm_xmmm128,
                "sqrtpd" => Code::Sqrtpd_xmm_xmmm128,
                "rsqrtss" => Code::Rsqrtss_xmm_xmmm32,
                "rsqrtps" => Code::Rsqrtps_xmm_xmmm128,
                "rcpss" => Code::Rcpss_xmm_xmmm32,
                "rcpps" => Code::Rcpps_xmm_xmmm128,
                "xorps" => Code::Xorps_xmm_xmmm128,
                "xorpd" => Code::Xorpd_xmm_xmmm128,
                "andps" => Code::Andps_xmm_xmmm128,
                "andpd" => Code::Andpd_xmm_xmmm128,
                "andnps" => Code::Andnps_xmm_xmmm128,
                "andnpd" => Code::Andnpd_xmm_xmmm128,
                "orps" => Code::Orps_xmm_xmmm128,
                "orpd" => Code::Orpd_xmm_xmmm128,
                "ucomiss" => Code::Ucomiss_xmm_xmmm32,
                "ucomisd" => Code::Ucomisd_xmm_xmmm64,
                "comiss" => Code::Comiss_xmm_xmmm32,
                "comisd" => Code::Comisd_xmm_xmmm64,
                "cvtss2sd" => Code::Cvtss2sd_xmm_xmmm32,
                "cvtsd2ss" => Code::Cvtsd2ss_xmm_xmmm64,
                "cvtps2pd" => Code::Cvtps2pd_xmm_xmmm64,
                "cvtpd2ps" => Code::Cvtpd2ps_xmm_xmmm128,
                "cvtdq2ps" => Code::Cvtdq2ps_xmm_xmmm128,
                "cvtdq2pd" => Code::Cvtdq2pd_xmm_xmmm64,
                "cvtps2dq" => Code::Cvtps2dq_xmm_xmmm128,
                "cvttps2dq" => Code::Cvttps2dq_xmm_xmmm128,
                "cvtpd2dq" => Code::Cvtpd2dq_xmm_xmmm128,
                "cvttpd2dq" => Code::Cvttpd2dq_xmm_xmmm128,
                "minss" => Code::Minss_xmm_xmmm32,
                "minsd" => Code::Minsd_xmm_xmmm64,
                "minps" => Code::Minps_xmm_xmmm128,
                "minpd" => Code::Minpd_xmm_xmmm128,
                "maxss" => Code::Maxss_xmm_xmmm32,
                "maxsd" => Code::Maxsd_xmm_xmmm64,
                "maxps" => Code::Maxps_xmm_xmmm128,
                "maxpd" => Code::Maxpd_xmm_xmmm128,
                "pxor" => Code::Pxor_xmm_xmmm128,
                "por" => Code::Por_xmm_xmmm128,
                "pand" => Code::Pand_xmm_xmmm128,
                "pandn" => Code::Pandn_xmm_xmmm128,
                "paddb" => Code::Paddb_xmm_xmmm128,
                "paddw" => Code::Paddw_xmm_xmmm128,
                "paddd" => Code::Paddd_xmm_xmmm128,
                "paddq" => Code::Paddq_xmm_xmmm128,
                "psubb" => Code::Psubb_xmm_xmmm128,
                "psubw" => Code::Psubw_xmm_xmmm128,
                "psubd" => Code::Psubd_xmm_xmmm128,
                "psubq" => Code::Psubq_xmm_xmmm128,
                "pcmpeqb" => Code::Pcmpeqb_xmm_xmmm128,
                "pcmpeqw" => Code::Pcmpeqw_xmm_xmmm128,
                "pcmpeqd" => Code::Pcmpeqd_xmm_xmmm128,
                "pcmpgtb" => Code::Pcmpgtb_xmm_xmmm128,
                "pcmpgtw" => Code::Pcmpgtw_xmm_xmmm128,
                "pcmpgtd" => Code::Pcmpgtd_xmm_xmmm128,
                "pmullw" => Code::Pmullw_xmm_xmmm128,
                "pmulld" => Code::Pmulld_xmm_xmmm128,
                "pmuludq" => Code::Pmuludq_xmm_xmmm128,
                "pminsd" => Code::Pminsd_xmm_xmmm128,
                "pmaxsd" => Code::Pmaxsd_xmm_xmmm128,
                "pminud" => Code::Pminud_xmm_xmmm128,
                "pmaxud" => Code::Pmaxud_xmm_xmmm128,
                "unpcklps" => Code::Unpcklps_xmm_xmmm128,
                "unpckhps" => Code::Unpckhps_xmm_xmmm128,
                "unpcklpd" => Code::Unpcklpd_xmm_xmmm128,
                "unpckhpd" => Code::Unpckhpd_xmm_xmmm128,
                "punpcklbw" => Code::Punpcklbw_xmm_xmmm128,
                "punpcklwd" => Code::Punpcklwd_xmm_xmmm128,
                "punpckldq" => Code::Punpckldq_xmm_xmmm128,
                "punpcklqdq" => Code::Punpcklqdq_xmm_xmmm128,
                _ => unreachable!(),
            };
            let Operand::Reg(d, RegClass::Xmm) = ops[0] else {
                bail!("'{m}' destination must be an xmm register");
            };
            match &ops[1] {
                Operand::Reg(s, RegClass::Xmm) => Instruction::with2(code, d, *s).map_err(iced_err),
                Operand::Mem(spec) => Instruction::with2(code, d, mem(spec)?).map_err(iced_err),
                _ => bail!("Invalid source operand for '{m}'"),
            }
        }
    }
}

fn build_avx(
    m: &str,
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
) -> Result<Instruction> {
    match m {
        "vmovss" | "vmovsd" => {
            let (r_m, m_r, r_r_r) = if m == "vmovss" {
                (
                    Code::VEX_Vmovss_xmm_m32,
                    Code::VEX_Vmovss_m32_xmm,
                    Code::VEX_Vmovss_xmm_xmm_xmm,
                )
            } else {
                (
                    Code::VEX_Vmovsd_xmm_m64,
                    Code::VEX_Vmovsd_m64_xmm,
                    Code::VEX_Vmovsd_xmm_xmm_xmm,
                )
            };
            match ops {
                [Operand::Reg(d, RegClass::Xmm), Operand::Mem(spec)] => {
                    Instruction::with2(r_m, *d, mem(spec)?).map_err(iced_err)
                }
                [Operand::Mem(spec), Operand::Reg(s, RegClass::Xmm)] => {
                    Instruction::with2(m_r, mem(spec)?, *s).map_err(iced_err)
                }
                [
                    Operand::Reg(d, RegClass::Xmm),
                    Operand::Reg(s, RegClass::Xmm),
                ] => Instruction::with3(r_r_r, *d, *d, *s).map_err(iced_err),
                [
                    Operand::Reg(d, RegClass::Xmm),
                    Operand::Reg(s1, RegClass::Xmm),
                    Operand::Reg(s2, RegClass::Xmm),
                ] => Instruction::with3(r_r_r, *d, *s1, *s2).map_err(iced_err),
                _ => bail!("Invalid operands for '{m}'"),
            }
        }
        "vmovaps" | "vmovups" | "vmovdqa" | "vmovdqu" => {
            ensure!(ops.len() == 2, "'{m}' expects 2 operands");
            let (x_xm, xm_x, y_ym, ym_y) = match m {
                "vmovaps" => (
                    Code::VEX_Vmovaps_xmm_xmmm128,
                    Code::VEX_Vmovaps_xmmm128_xmm,
                    Code::VEX_Vmovaps_ymm_ymmm256,
                    Code::VEX_Vmovaps_ymmm256_ymm,
                ),
                "vmovups" => (
                    Code::VEX_Vmovups_xmm_xmmm128,
                    Code::VEX_Vmovups_xmmm128_xmm,
                    Code::VEX_Vmovups_ymm_ymmm256,
                    Code::VEX_Vmovups_ymmm256_ymm,
                ),
                "vmovdqa" => (
                    Code::VEX_Vmovdqa_xmm_xmmm128,
                    Code::VEX_Vmovdqa_xmmm128_xmm,
                    Code::VEX_Vmovdqa_ymm_ymmm256,
                    Code::VEX_Vmovdqa_ymmm256_ymm,
                ),
                _ => (
                    Code::VEX_Vmovdqu_xmm_xmmm128,
                    Code::VEX_Vmovdqu_xmmm128_xmm,
                    Code::VEX_Vmovdqu_ymm_ymmm256,
                    Code::VEX_Vmovdqu_ymmm256_ymm,
                ),
            };
            match (&ops[0], &ops[1]) {
                (Operand::Reg(d, RegClass::Xmm), Operand::Reg(s, RegClass::Xmm)) => {
                    Instruction::with2(x_xm, *d, *s).map_err(iced_err)
                }
                (Operand::Reg(d, RegClass::Xmm), Operand::Mem(spec)) => {
                    Instruction::with2(x_xm, *d, mem(spec)?).map_err(iced_err)
                }
                (Operand::Mem(spec), Operand::Reg(s, RegClass::Xmm)) => {
                    Instruction::with2(xm_x, mem(spec)?, *s).map_err(iced_err)
                }
                (Operand::Reg(d, RegClass::Ymm), Operand::Reg(s, RegClass::Ymm)) => {
                    Instruction::with2(y_ym, *d, *s).map_err(iced_err)
                }
                (Operand::Reg(d, RegClass::Ymm), Operand::Mem(spec)) => {
                    Instruction::with2(y_ym, *d, mem(spec)?).map_err(iced_err)
                }
                (Operand::Mem(spec), Operand::Reg(s, RegClass::Ymm)) => {
                    Instruction::with2(ym_y, mem(spec)?, *s).map_err(iced_err)
                }
                _ => bail!("Invalid operands for '{m}'"),
            }
        }
        "vmovd" => match ops {
            [
                Operand::Reg(d, RegClass::Xmm),
                Operand::Reg(s, RegClass::Gpr32),
            ] => Instruction::with2(Code::VEX_Vmovd_xmm_rm32, *d, *s).map_err(iced_err),
            [Operand::Reg(d, RegClass::Xmm), Operand::Mem(spec)] => {
                Instruction::with2(Code::VEX_Vmovd_xmm_rm32, *d, mem(spec)?).map_err(iced_err)
            }
            [
                Operand::Reg(d, RegClass::Gpr32),
                Operand::Reg(s, RegClass::Xmm),
            ] => Instruction::with2(Code::VEX_Vmovd_rm32_xmm, *d, *s).map_err(iced_err),
            [Operand::Mem(spec), Operand::Reg(s, RegClass::Xmm)] => {
                Instruction::with2(Code::VEX_Vmovd_rm32_xmm, mem(spec)?, *s).map_err(iced_err)
            }
            _ => bail!("Invalid operands for 'vmovd'"),
        },
        "vmovq" => match ops {
            [
                Operand::Reg(d, RegClass::Xmm),
                Operand::Reg(s, RegClass::Xmm),
            ] => Instruction::with2(Code::VEX_Vmovq_xmm_xmmm64, *d, *s).map_err(iced_err),
            [
                Operand::Reg(d, RegClass::Xmm),
                Operand::Reg(s, RegClass::Gpr64),
            ] => Instruction::with2(Code::VEX_Vmovq_xmm_rm64, *d, *s).map_err(iced_err),
            [
                Operand::Reg(d, RegClass::Gpr64),
                Operand::Reg(s, RegClass::Xmm),
            ] => Instruction::with2(Code::VEX_Vmovq_rm64_xmm, *d, *s).map_err(iced_err),
            [Operand::Reg(d, RegClass::Xmm), Operand::Mem(spec)] => {
                Instruction::with2(Code::VEX_Vmovq_xmm_xmmm64, *d, mem(spec)?).map_err(iced_err)
            }
            [Operand::Mem(spec), Operand::Reg(s, RegClass::Xmm)] => {
                Instruction::with2(Code::VEX_Vmovq_xmmm64_xmm, mem(spec)?, *s).map_err(iced_err)
            }
            _ => bail!("Invalid operands for 'vmovq'"),
        },
        "vucomiss" | "vucomisd" | "vcomiss" | "vcomisd" => {
            ensure!(ops.len() == 2, "'{m}' expects 2 operands");
            let code = match m {
                "vucomiss" => Code::VEX_Vucomiss_xmm_xmmm32,
                "vucomisd" => Code::VEX_Vucomisd_xmm_xmmm64,
                "vcomiss" => Code::VEX_Vcomiss_xmm_xmmm32,
                _ => Code::VEX_Vcomisd_xmm_xmmm64,
            };
            let Operand::Reg(d, RegClass::Xmm) = ops[0] else {
                bail!("'{m}' first operand must be an xmm register");
            };
            match &ops[1] {
                Operand::Reg(s, RegClass::Xmm) => Instruction::with2(code, d, *s).map_err(iced_err),
                Operand::Mem(spec) => Instruction::with2(code, d, mem(spec)?).map_err(iced_err),
                _ => bail!("Invalid operands for '{m}'"),
            }
        }
        "vcvttss2si" | "vcvttsd2si" | "vcvtss2si" | "vcvtsd2si" => {
            ensure!(ops.len() == 2, "'{m}' expects 2 operands");
            let (c32, c64) = match m {
                "vcvttss2si" => (
                    Code::VEX_Vcvttss2si_r32_xmmm32,
                    Code::VEX_Vcvttss2si_r64_xmmm32,
                ),
                "vcvttsd2si" => (
                    Code::VEX_Vcvttsd2si_r32_xmmm64,
                    Code::VEX_Vcvttsd2si_r64_xmmm64,
                ),
                "vcvtss2si" => (
                    Code::VEX_Vcvtss2si_r32_xmmm32,
                    Code::VEX_Vcvtss2si_r64_xmmm32,
                ),
                _ => (
                    Code::VEX_Vcvtsd2si_r32_xmmm64,
                    Code::VEX_Vcvtsd2si_r64_xmmm64,
                ),
            };
            let (d, code) = match ops[0] {
                Operand::Reg(d, RegClass::Gpr32) => (d, c32),
                Operand::Reg(d, RegClass::Gpr64) => (d, c64),
                _ => bail!("'{m}' destination must be r32 or r64"),
            };
            match &ops[1] {
                Operand::Reg(s, RegClass::Xmm) => Instruction::with2(code, d, *s).map_err(iced_err),
                Operand::Mem(spec) => Instruction::with2(code, d, mem(spec)?).map_err(iced_err),
                _ => bail!("Invalid source operand for '{m}'"),
            }
        }
        "vcvtsi2ss" | "vcvtsi2sd" => {
            ensure!(ops.len() == 3, "'{m}' expects 3 operands");
            let (c32, c64) = if m == "vcvtsi2ss" {
                (
                    Code::VEX_Vcvtsi2ss_xmm_xmm_rm32,
                    Code::VEX_Vcvtsi2ss_xmm_xmm_rm64,
                )
            } else {
                (
                    Code::VEX_Vcvtsi2sd_xmm_xmm_rm32,
                    Code::VEX_Vcvtsi2sd_xmm_xmm_rm64,
                )
            };
            let (Operand::Reg(d, RegClass::Xmm), Operand::Reg(s1, RegClass::Xmm)) =
                (&ops[0], &ops[1])
            else {
                bail!("'{m}' first two operands must be xmm registers");
            };
            match &ops[2] {
                Operand::Reg(s2, RegClass::Gpr32) => {
                    Instruction::with3(c32, *d, *s1, *s2).map_err(iced_err)
                }
                Operand::Reg(s2, RegClass::Gpr64) => {
                    Instruction::with3(c64, *d, *s1, *s2).map_err(iced_err)
                }
                Operand::Mem(spec) => {
                    let code = match spec.size {
                        Some(SizeHint::Qword) => c64,
                        Some(SizeHint::Dword) | None => c32,
                        _ => bail!("'{m}' memory source must be dword or qword"),
                    };
                    Instruction::with3(code, *d, *s1, mem(spec)?).map_err(iced_err)
                }
                _ => bail!("Invalid third operand for '{m}'"),
            }
        }
        "vbroadcastss" => match ops {
            [
                Operand::Reg(d, RegClass::Xmm),
                Operand::Reg(s, RegClass::Xmm),
            ] => Instruction::with2(Code::VEX_Vbroadcastss_xmm_xmm, *d, *s).map_err(iced_err),
            [Operand::Reg(d, RegClass::Xmm), Operand::Mem(spec)] => {
                Instruction::with2(Code::VEX_Vbroadcastss_xmm_m32, *d, mem(spec)?).map_err(iced_err)
            }
            [
                Operand::Reg(d, RegClass::Ymm),
                Operand::Reg(s, RegClass::Xmm),
            ] => Instruction::with2(Code::VEX_Vbroadcastss_ymm_xmm, *d, *s).map_err(iced_err),
            [Operand::Reg(d, RegClass::Ymm), Operand::Mem(spec)] => {
                Instruction::with2(Code::VEX_Vbroadcastss_ymm_m32, *d, mem(spec)?).map_err(iced_err)
            }
            _ => bail!("Invalid operands for 'vbroadcastss'"),
        },
        "vbroadcastsd" => match ops {
            [
                Operand::Reg(d, RegClass::Ymm),
                Operand::Reg(s, RegClass::Xmm),
            ] => Instruction::with2(Code::VEX_Vbroadcastsd_ymm_xmm, *d, *s).map_err(iced_err),
            [Operand::Reg(d, RegClass::Ymm), Operand::Mem(spec)] => {
                Instruction::with2(Code::VEX_Vbroadcastsd_ymm_m64, *d, mem(spec)?).map_err(iced_err)
            }
            _ => bail!("Invalid operands for 'vbroadcastsd'"),
        },
        // 2-op packed unary AVX (xmm or ymm)
        "vsqrtps" | "vsqrtpd" | "vrsqrtps" | "vrcpps" | "vcvtdq2ps" | "vcvtps2dq"
        | "vcvttps2dq" => {
            ensure!(ops.len() == 2, "'{m}' expects 2 operands");
            let (cx, cy) = match m {
                "vsqrtps" => (Code::VEX_Vsqrtps_xmm_xmmm128, Code::VEX_Vsqrtps_ymm_ymmm256),
                "vsqrtpd" => (Code::VEX_Vsqrtpd_xmm_xmmm128, Code::VEX_Vsqrtpd_ymm_ymmm256),
                "vrsqrtps" => (
                    Code::VEX_Vrsqrtps_xmm_xmmm128,
                    Code::VEX_Vrsqrtps_ymm_ymmm256,
                ),
                "vrcpps" => (Code::VEX_Vrcpps_xmm_xmmm128, Code::VEX_Vrcpps_ymm_ymmm256),
                "vcvtdq2ps" => (
                    Code::VEX_Vcvtdq2ps_xmm_xmmm128,
                    Code::VEX_Vcvtdq2ps_ymm_ymmm256,
                ),
                "vcvtps2dq" => (
                    Code::VEX_Vcvtps2dq_xmm_xmmm128,
                    Code::VEX_Vcvtps2dq_ymm_ymmm256,
                ),
                _ => (
                    Code::VEX_Vcvttps2dq_xmm_xmmm128,
                    Code::VEX_Vcvttps2dq_ymm_ymmm256,
                ),
            };
            match (&ops[0], &ops[1]) {
                (Operand::Reg(d, RegClass::Xmm), Operand::Reg(s, RegClass::Xmm)) => {
                    Instruction::with2(cx, *d, *s).map_err(iced_err)
                }
                (Operand::Reg(d, RegClass::Xmm), Operand::Mem(spec)) => {
                    Instruction::with2(cx, *d, mem(spec)?).map_err(iced_err)
                }
                (Operand::Reg(d, RegClass::Ymm), Operand::Reg(s, RegClass::Ymm)) => {
                    Instruction::with2(cy, *d, *s).map_err(iced_err)
                }
                (Operand::Reg(d, RegClass::Ymm), Operand::Mem(spec)) => {
                    Instruction::with2(cy, *d, mem(spec)?).map_err(iced_err)
                }
                _ => bail!("Invalid operands for '{m}'"),
            }
        }
        // 3-op scalar AVX (`xmm, xmm, xmm/mem`)
        "vaddss" | "vaddsd" | "vsubss" | "vsubsd" | "vmulss" | "vmulsd" | "vdivss" | "vdivsd"
        | "vsqrtss" | "vsqrtsd" | "vrsqrtss" | "vrcpss" | "vminss" | "vminsd" | "vmaxss"
        | "vmaxsd" | "vcvtss2sd" | "vcvtsd2ss" | "vfmadd132ss" | "vfmadd213ss" | "vfmadd231ss"
        | "vfmadd132sd" | "vfmadd213sd" | "vfmadd231sd" | "vfmsub132ss" | "vfmsub213ss"
        | "vfmsub231ss" | "vfmsub132sd" | "vfmsub213sd" | "vfmsub231sd" | "vfnmadd132ss"
        | "vfnmadd213ss" | "vfnmadd231ss" | "vfnmadd132sd" | "vfnmadd213sd" | "vfnmadd231sd" => {
            ensure!(ops.len() == 3, "'{m}' expects 3 operands");
            let code = match m {
                "vaddss" => Code::VEX_Vaddss_xmm_xmm_xmmm32,
                "vaddsd" => Code::VEX_Vaddsd_xmm_xmm_xmmm64,
                "vsubss" => Code::VEX_Vsubss_xmm_xmm_xmmm32,
                "vsubsd" => Code::VEX_Vsubsd_xmm_xmm_xmmm64,
                "vmulss" => Code::VEX_Vmulss_xmm_xmm_xmmm32,
                "vmulsd" => Code::VEX_Vmulsd_xmm_xmm_xmmm64,
                "vdivss" => Code::VEX_Vdivss_xmm_xmm_xmmm32,
                "vdivsd" => Code::VEX_Vdivsd_xmm_xmm_xmmm64,
                "vsqrtss" => Code::VEX_Vsqrtss_xmm_xmm_xmmm32,
                "vsqrtsd" => Code::VEX_Vsqrtsd_xmm_xmm_xmmm64,
                "vrsqrtss" => Code::VEX_Vrsqrtss_xmm_xmm_xmmm32,
                "vrcpss" => Code::VEX_Vrcpss_xmm_xmm_xmmm32,
                "vminss" => Code::VEX_Vminss_xmm_xmm_xmmm32,
                "vminsd" => Code::VEX_Vminsd_xmm_xmm_xmmm64,
                "vmaxss" => Code::VEX_Vmaxss_xmm_xmm_xmmm32,
                "vmaxsd" => Code::VEX_Vmaxsd_xmm_xmm_xmmm64,
                "vcvtss2sd" => Code::VEX_Vcvtss2sd_xmm_xmm_xmmm32,
                "vcvtsd2ss" => Code::VEX_Vcvtsd2ss_xmm_xmm_xmmm64,
                "vfmadd132ss" => Code::VEX_Vfmadd132ss_xmm_xmm_xmmm32,
                "vfmadd213ss" => Code::VEX_Vfmadd213ss_xmm_xmm_xmmm32,
                "vfmadd231ss" => Code::VEX_Vfmadd231ss_xmm_xmm_xmmm32,
                "vfmadd132sd" => Code::VEX_Vfmadd132sd_xmm_xmm_xmmm64,
                "vfmadd213sd" => Code::VEX_Vfmadd213sd_xmm_xmm_xmmm64,
                "vfmadd231sd" => Code::VEX_Vfmadd231sd_xmm_xmm_xmmm64,
                "vfmsub132ss" => Code::VEX_Vfmsub132ss_xmm_xmm_xmmm32,
                "vfmsub213ss" => Code::VEX_Vfmsub213ss_xmm_xmm_xmmm32,
                "vfmsub231ss" => Code::VEX_Vfmsub231ss_xmm_xmm_xmmm32,
                "vfmsub132sd" => Code::VEX_Vfmsub132sd_xmm_xmm_xmmm64,
                "vfmsub213sd" => Code::VEX_Vfmsub213sd_xmm_xmm_xmmm64,
                "vfmsub231sd" => Code::VEX_Vfmsub231sd_xmm_xmm_xmmm64,
                "vfnmadd132ss" => Code::VEX_Vfnmadd132ss_xmm_xmm_xmmm32,
                "vfnmadd213ss" => Code::VEX_Vfnmadd213ss_xmm_xmm_xmmm32,
                "vfnmadd231ss" => Code::VEX_Vfnmadd231ss_xmm_xmm_xmmm32,
                "vfnmadd132sd" => Code::VEX_Vfnmadd132sd_xmm_xmm_xmmm64,
                "vfnmadd213sd" => Code::VEX_Vfnmadd213sd_xmm_xmm_xmmm64,
                _ => Code::VEX_Vfnmadd231sd_xmm_xmm_xmmm64,
            };
            let (Operand::Reg(d, RegClass::Xmm), Operand::Reg(s1, RegClass::Xmm)) =
                (&ops[0], &ops[1])
            else {
                bail!("'{m}' first two operands must be xmm registers");
            };
            match &ops[2] {
                Operand::Reg(s2, RegClass::Xmm) => {
                    Instruction::with3(code, *d, *s1, *s2).map_err(iced_err)
                }
                Operand::Mem(spec) => {
                    Instruction::with3(code, *d, *s1, mem(spec)?).map_err(iced_err)
                }
                _ => bail!("Invalid third operand for '{m}'"),
            }
        }
        // 3-op packed AVX/FMA (`xmm, xmm, xmm/m128` or `ymm, ymm, ymm/m256`)
        "vaddps" | "vaddpd" | "vsubps" | "vsubpd" | "vmulps" | "vmulpd" | "vdivps" | "vdivpd"
        | "vminps" | "vminpd" | "vmaxps" | "vmaxpd" | "vxorps" | "vxorpd" | "vandps" | "vandpd"
        | "vandnps" | "vandnpd" | "vorps" | "vorpd" | "vpxor" | "vpor" | "vpand" | "vpandn"
        | "vpaddb" | "vpaddw" | "vpaddd" | "vpaddq" | "vpsubb" | "vpsubw" | "vpsubd" | "vpsubq"
        | "vfmadd132ps" | "vfmadd213ps" | "vfmadd231ps" | "vfmadd132pd" | "vfmadd213pd"
        | "vfmadd231pd" => {
            ensure!(ops.len() == 3, "'{m}' expects 3 operands");
            let (cx, cy) = match m {
                "vaddps" => (
                    Code::VEX_Vaddps_xmm_xmm_xmmm128,
                    Code::VEX_Vaddps_ymm_ymm_ymmm256,
                ),
                "vaddpd" => (
                    Code::VEX_Vaddpd_xmm_xmm_xmmm128,
                    Code::VEX_Vaddpd_ymm_ymm_ymmm256,
                ),
                "vsubps" => (
                    Code::VEX_Vsubps_xmm_xmm_xmmm128,
                    Code::VEX_Vsubps_ymm_ymm_ymmm256,
                ),
                "vsubpd" => (
                    Code::VEX_Vsubpd_xmm_xmm_xmmm128,
                    Code::VEX_Vsubpd_ymm_ymm_ymmm256,
                ),
                "vmulps" => (
                    Code::VEX_Vmulps_xmm_xmm_xmmm128,
                    Code::VEX_Vmulps_ymm_ymm_ymmm256,
                ),
                "vmulpd" => (
                    Code::VEX_Vmulpd_xmm_xmm_xmmm128,
                    Code::VEX_Vmulpd_ymm_ymm_ymmm256,
                ),
                "vdivps" => (
                    Code::VEX_Vdivps_xmm_xmm_xmmm128,
                    Code::VEX_Vdivps_ymm_ymm_ymmm256,
                ),
                "vdivpd" => (
                    Code::VEX_Vdivpd_xmm_xmm_xmmm128,
                    Code::VEX_Vdivpd_ymm_ymm_ymmm256,
                ),
                "vminps" => (
                    Code::VEX_Vminps_xmm_xmm_xmmm128,
                    Code::VEX_Vminps_ymm_ymm_ymmm256,
                ),
                "vminpd" => (
                    Code::VEX_Vminpd_xmm_xmm_xmmm128,
                    Code::VEX_Vminpd_ymm_ymm_ymmm256,
                ),
                "vmaxps" => (
                    Code::VEX_Vmaxps_xmm_xmm_xmmm128,
                    Code::VEX_Vmaxps_ymm_ymm_ymmm256,
                ),
                "vmaxpd" => (
                    Code::VEX_Vmaxpd_xmm_xmm_xmmm128,
                    Code::VEX_Vmaxpd_ymm_ymm_ymmm256,
                ),
                "vxorps" => (
                    Code::VEX_Vxorps_xmm_xmm_xmmm128,
                    Code::VEX_Vxorps_ymm_ymm_ymmm256,
                ),
                "vxorpd" => (
                    Code::VEX_Vxorpd_xmm_xmm_xmmm128,
                    Code::VEX_Vxorpd_ymm_ymm_ymmm256,
                ),
                "vandps" => (
                    Code::VEX_Vandps_xmm_xmm_xmmm128,
                    Code::VEX_Vandps_ymm_ymm_ymmm256,
                ),
                "vandpd" => (
                    Code::VEX_Vandpd_xmm_xmm_xmmm128,
                    Code::VEX_Vandpd_ymm_ymm_ymmm256,
                ),
                "vandnps" => (
                    Code::VEX_Vandnps_xmm_xmm_xmmm128,
                    Code::VEX_Vandnps_ymm_ymm_ymmm256,
                ),
                "vandnpd" => (
                    Code::VEX_Vandnpd_xmm_xmm_xmmm128,
                    Code::VEX_Vandnpd_ymm_ymm_ymmm256,
                ),
                "vorps" => (
                    Code::VEX_Vorps_xmm_xmm_xmmm128,
                    Code::VEX_Vorps_ymm_ymm_ymmm256,
                ),
                "vorpd" => (
                    Code::VEX_Vorpd_xmm_xmm_xmmm128,
                    Code::VEX_Vorpd_ymm_ymm_ymmm256,
                ),
                "vpxor" => (
                    Code::VEX_Vpxor_xmm_xmm_xmmm128,
                    Code::VEX_Vpxor_ymm_ymm_ymmm256,
                ),
                "vpor" => (
                    Code::VEX_Vpor_xmm_xmm_xmmm128,
                    Code::VEX_Vpor_ymm_ymm_ymmm256,
                ),
                "vpand" => (
                    Code::VEX_Vpand_xmm_xmm_xmmm128,
                    Code::VEX_Vpand_ymm_ymm_ymmm256,
                ),
                "vpandn" => (
                    Code::VEX_Vpandn_xmm_xmm_xmmm128,
                    Code::VEX_Vpandn_ymm_ymm_ymmm256,
                ),
                "vpaddb" => (
                    Code::VEX_Vpaddb_xmm_xmm_xmmm128,
                    Code::VEX_Vpaddb_ymm_ymm_ymmm256,
                ),
                "vpaddw" => (
                    Code::VEX_Vpaddw_xmm_xmm_xmmm128,
                    Code::VEX_Vpaddw_ymm_ymm_ymmm256,
                ),
                "vpaddd" => (
                    Code::VEX_Vpaddd_xmm_xmm_xmmm128,
                    Code::VEX_Vpaddd_ymm_ymm_ymmm256,
                ),
                "vpaddq" => (
                    Code::VEX_Vpaddq_xmm_xmm_xmmm128,
                    Code::VEX_Vpaddq_ymm_ymm_ymmm256,
                ),
                "vpsubb" => (
                    Code::VEX_Vpsubb_xmm_xmm_xmmm128,
                    Code::VEX_Vpsubb_ymm_ymm_ymmm256,
                ),
                "vpsubw" => (
                    Code::VEX_Vpsubw_xmm_xmm_xmmm128,
                    Code::VEX_Vpsubw_ymm_ymm_ymmm256,
                ),
                "vpsubd" => (
                    Code::VEX_Vpsubd_xmm_xmm_xmmm128,
                    Code::VEX_Vpsubd_ymm_ymm_ymmm256,
                ),
                "vpsubq" => (
                    Code::VEX_Vpsubq_xmm_xmm_xmmm128,
                    Code::VEX_Vpsubq_ymm_ymm_ymmm256,
                ),
                "vfmadd132ps" => (
                    Code::VEX_Vfmadd132ps_xmm_xmm_xmmm128,
                    Code::VEX_Vfmadd132ps_ymm_ymm_ymmm256,
                ),
                "vfmadd213ps" => (
                    Code::VEX_Vfmadd213ps_xmm_xmm_xmmm128,
                    Code::VEX_Vfmadd213ps_ymm_ymm_ymmm256,
                ),
                "vfmadd231ps" => (
                    Code::VEX_Vfmadd231ps_xmm_xmm_xmmm128,
                    Code::VEX_Vfmadd231ps_ymm_ymm_ymmm256,
                ),
                "vfmadd132pd" => (
                    Code::VEX_Vfmadd132pd_xmm_xmm_xmmm128,
                    Code::VEX_Vfmadd132pd_ymm_ymm_ymmm256,
                ),
                "vfmadd213pd" => (
                    Code::VEX_Vfmadd213pd_xmm_xmm_xmmm128,
                    Code::VEX_Vfmadd213pd_ymm_ymm_ymmm256,
                ),
                _ => (
                    Code::VEX_Vfmadd231pd_xmm_xmm_xmmm128,
                    Code::VEX_Vfmadd231pd_ymm_ymm_ymmm256,
                ),
            };
            match (&ops[0], &ops[1], &ops[2]) {
                (
                    Operand::Reg(d, RegClass::Xmm),
                    Operand::Reg(s1, RegClass::Xmm),
                    Operand::Reg(s2, RegClass::Xmm),
                ) => Instruction::with3(cx, *d, *s1, *s2).map_err(iced_err),
                (
                    Operand::Reg(d, RegClass::Xmm),
                    Operand::Reg(s1, RegClass::Xmm),
                    Operand::Mem(spec),
                ) => Instruction::with3(cx, *d, *s1, mem(spec)?).map_err(iced_err),
                (
                    Operand::Reg(d, RegClass::Ymm),
                    Operand::Reg(s1, RegClass::Ymm),
                    Operand::Reg(s2, RegClass::Ymm),
                ) => Instruction::with3(cy, *d, *s1, *s2).map_err(iced_err),
                (
                    Operand::Reg(d, RegClass::Ymm),
                    Operand::Reg(s1, RegClass::Ymm),
                    Operand::Mem(spec),
                ) => Instruction::with3(cy, *d, *s1, mem(spec)?).map_err(iced_err),
                _ => bail!("Invalid operands for '{m}'"),
            }
        }
        "vshufps" | "vshufpd" | "vcmpss" | "vcmpsd" | "vcmpps" | "vcmppd" | "vroundss"
        | "vroundsd" => {
            ensure!(ops.len() == 4, "'{m}' expects 4 operands");
            let Operand::Imm(imm) = ops[3] else {
                bail!("'{m}' fourth operand must be an 8-bit immediate");
            };
            ensure!((0..=255).contains(&imm), "'{m}' immediate must be 0..=255");
            let (cx, cy) = match m {
                "vshufps" => (
                    Code::VEX_Vshufps_xmm_xmm_xmmm128_imm8,
                    Some(Code::VEX_Vshufps_ymm_ymm_ymmm256_imm8),
                ),
                "vshufpd" => (
                    Code::VEX_Vshufpd_xmm_xmm_xmmm128_imm8,
                    Some(Code::VEX_Vshufpd_ymm_ymm_ymmm256_imm8),
                ),
                "vcmpss" => (Code::VEX_Vcmpss_xmm_xmm_xmmm32_imm8, None),
                "vcmpsd" => (Code::VEX_Vcmpsd_xmm_xmm_xmmm64_imm8, None),
                "vcmpps" => (
                    Code::VEX_Vcmpps_xmm_xmm_xmmm128_imm8,
                    Some(Code::VEX_Vcmpps_ymm_ymm_ymmm256_imm8),
                ),
                "vcmppd" => (
                    Code::VEX_Vcmppd_xmm_xmm_xmmm128_imm8,
                    Some(Code::VEX_Vcmppd_ymm_ymm_ymmm256_imm8),
                ),
                "vroundss" => (Code::VEX_Vroundss_xmm_xmm_xmmm32_imm8, None),
                _ => (Code::VEX_Vroundsd_xmm_xmm_xmmm64_imm8, None),
            };
            match (&ops[0], &ops[1], &ops[2]) {
                (
                    Operand::Reg(d, RegClass::Xmm),
                    Operand::Reg(s1, RegClass::Xmm),
                    Operand::Reg(s2, RegClass::Xmm),
                ) => Instruction::with4(cx, *d, *s1, *s2, imm as u32).map_err(iced_err),
                (
                    Operand::Reg(d, RegClass::Xmm),
                    Operand::Reg(s1, RegClass::Xmm),
                    Operand::Mem(spec),
                ) => Instruction::with4(cx, *d, *s1, mem(spec)?, imm as u32).map_err(iced_err),
                (
                    Operand::Reg(d, RegClass::Ymm),
                    Operand::Reg(s1, RegClass::Ymm),
                    Operand::Reg(s2, RegClass::Ymm),
                ) if cy.is_some() => {
                    Instruction::with4(cy.unwrap(), *d, *s1, *s2, imm as u32).map_err(iced_err)
                }
                (
                    Operand::Reg(d, RegClass::Ymm),
                    Operand::Reg(s1, RegClass::Ymm),
                    Operand::Mem(spec),
                ) if cy.is_some() => {
                    Instruction::with4(cy.unwrap(), *d, *s1, mem(spec)?, imm as u32)
                        .map_err(iced_err)
                }
                _ => bail!("Invalid operands for '{m}'"),
            }
        }
        "vpshufd" | "vroundps" | "vroundpd" => {
            ensure!(ops.len() == 3, "'{m}' expects 3 operands");
            let Operand::Imm(imm) = ops[2] else {
                bail!("'{m}' third operand must be an 8-bit immediate");
            };
            ensure!((0..=255).contains(&imm), "'{m}' immediate must be 0..=255");
            let (cx, cy) = match m {
                "vpshufd" => (
                    Code::VEX_Vpshufd_xmm_xmmm128_imm8,
                    Code::VEX_Vpshufd_ymm_ymmm256_imm8,
                ),
                "vroundps" => (
                    Code::VEX_Vroundps_xmm_xmmm128_imm8,
                    Code::VEX_Vroundps_ymm_ymmm256_imm8,
                ),
                _ => (
                    Code::VEX_Vroundpd_xmm_xmmm128_imm8,
                    Code::VEX_Vroundpd_ymm_ymmm256_imm8,
                ),
            };
            match (&ops[0], &ops[1]) {
                (Operand::Reg(d, RegClass::Xmm), Operand::Reg(s, RegClass::Xmm)) => {
                    Instruction::with3(cx, *d, *s, imm as u32).map_err(iced_err)
                }
                (Operand::Reg(d, RegClass::Xmm), Operand::Mem(spec)) => {
                    Instruction::with3(cx, *d, mem(spec)?, imm as u32).map_err(iced_err)
                }
                (Operand::Reg(d, RegClass::Ymm), Operand::Reg(s, RegClass::Ymm)) => {
                    Instruction::with3(cy, *d, *s, imm as u32).map_err(iced_err)
                }
                (Operand::Reg(d, RegClass::Ymm), Operand::Mem(spec)) => {
                    Instruction::with3(cy, *d, mem(spec)?, imm as u32).map_err(iced_err)
                }
                _ => bail!("Invalid operands for '{m}'"),
            }
        }
        _ => bail!("Unsupported instruction '{m}'"),
    }
}

/// Switch to the shorter opcode Cheat Engine picks when one exists. In-place
/// patches rely on exact lengths: one extra byte overwrites the next instruction.
fn use_short_form(insn: &mut Instruction, bitness: u32) -> Result<()> {
    let first = if insn.op0_kind() == OpKind::Register {
        insn.op0_register()
    } else {
        Register::None
    };
    let absolute = bitness == 32
        && (insn.op0_kind() == OpKind::Memory || insn.op1_kind() == OpKind::Memory)
        && insn.memory_base() == Register::None
        && insn.memory_index() == Register::None;
    let stored = if insn.op1_kind() == OpKind::Register {
        insn.op1_register()
    } else {
        Register::None
    };
    let code = match insn.code() {
        // 40..4F are REX prefixes in 64-bit code.
        Code::Inc_rm16 if bitness == 32 && first != Register::None => Code::Inc_r16,
        Code::Inc_rm32 if bitness == 32 && first != Register::None => Code::Inc_r32,
        Code::Dec_rm16 if bitness == 32 && first != Register::None => Code::Dec_r16,
        Code::Dec_rm32 if bitness == 32 && first != Register::None => Code::Dec_r32,
        Code::Mov_r8_rm8 if absolute && first == Register::AL => Code::Mov_AL_moffs8,
        Code::Mov_r16_rm16 if absolute && first == Register::AX => Code::Mov_AX_moffs16,
        Code::Mov_r32_rm32 if absolute && first == Register::EAX => Code::Mov_EAX_moffs32,
        Code::Mov_rm8_r8 if absolute && stored == Register::AL => Code::Mov_moffs8_AL,
        Code::Mov_rm16_r16 if absolute && stored == Register::AX => Code::Mov_moffs16_AX,
        Code::Mov_rm32_r32 if absolute && stored == Register::EAX => Code::Mov_moffs32_EAX,
        Code::Add_rm8_imm8 if first == Register::AL => Code::Add_AL_imm8,
        Code::Add_rm16_imm16 if first == Register::AX => Code::Add_AX_imm16,
        Code::Add_rm32_imm32 if first == Register::EAX => Code::Add_EAX_imm32,
        Code::Add_rm64_imm32 if first == Register::RAX => Code::Add_RAX_imm32,
        Code::Or_rm8_imm8 if first == Register::AL => Code::Or_AL_imm8,
        Code::Or_rm16_imm16 if first == Register::AX => Code::Or_AX_imm16,
        Code::Or_rm32_imm32 if first == Register::EAX => Code::Or_EAX_imm32,
        Code::Or_rm64_imm32 if first == Register::RAX => Code::Or_RAX_imm32,
        Code::Adc_rm8_imm8 if first == Register::AL => Code::Adc_AL_imm8,
        Code::Adc_rm16_imm16 if first == Register::AX => Code::Adc_AX_imm16,
        Code::Adc_rm32_imm32 if first == Register::EAX => Code::Adc_EAX_imm32,
        Code::Adc_rm64_imm32 if first == Register::RAX => Code::Adc_RAX_imm32,
        Code::Sbb_rm8_imm8 if first == Register::AL => Code::Sbb_AL_imm8,
        Code::Sbb_rm16_imm16 if first == Register::AX => Code::Sbb_AX_imm16,
        Code::Sbb_rm32_imm32 if first == Register::EAX => Code::Sbb_EAX_imm32,
        Code::Sbb_rm64_imm32 if first == Register::RAX => Code::Sbb_RAX_imm32,
        Code::And_rm8_imm8 if first == Register::AL => Code::And_AL_imm8,
        Code::And_rm16_imm16 if first == Register::AX => Code::And_AX_imm16,
        Code::And_rm32_imm32 if first == Register::EAX => Code::And_EAX_imm32,
        Code::And_rm64_imm32 if first == Register::RAX => Code::And_RAX_imm32,
        Code::Sub_rm8_imm8 if first == Register::AL => Code::Sub_AL_imm8,
        Code::Sub_rm16_imm16 if first == Register::AX => Code::Sub_AX_imm16,
        Code::Sub_rm32_imm32 if first == Register::EAX => Code::Sub_EAX_imm32,
        Code::Sub_rm64_imm32 if first == Register::RAX => Code::Sub_RAX_imm32,
        Code::Xor_rm8_imm8 if first == Register::AL => Code::Xor_AL_imm8,
        Code::Xor_rm16_imm16 if first == Register::AX => Code::Xor_AX_imm16,
        Code::Xor_rm32_imm32 if first == Register::EAX => Code::Xor_EAX_imm32,
        Code::Xor_rm64_imm32 if first == Register::RAX => Code::Xor_RAX_imm32,
        Code::Cmp_rm8_imm8 if first == Register::AL => Code::Cmp_AL_imm8,
        Code::Cmp_rm16_imm16 if first == Register::AX => Code::Cmp_AX_imm16,
        Code::Cmp_rm32_imm32 if first == Register::EAX => Code::Cmp_EAX_imm32,
        Code::Cmp_rm64_imm32 if first == Register::RAX => Code::Cmp_RAX_imm32,
        Code::Test_rm8_imm8 if first == Register::AL => Code::Test_AL_imm8,
        Code::Test_rm16_imm16 if first == Register::AX => Code::Test_AX_imm16,
        Code::Test_rm32_imm32 if first == Register::EAX => Code::Test_EAX_imm32,
        Code::Test_rm64_imm32 if first == Register::RAX => Code::Test_RAX_imm32,
        code @ (Code::Xchg_rm16_r16 | Code::Xchg_rm32_r32 | Code::Xchg_rm64_r64)
            if first != Register::None =>
        {
            let (short, acc) = match code {
                Code::Xchg_rm16_r16 => (Code::Xchg_r16_AX, Register::AX),
                Code::Xchg_rm32_r32 => (Code::Xchg_r32_EAX, Register::EAX),
                _ => (Code::Xchg_r64_RAX, Register::RAX),
            };
            let other = if stored == acc {
                first
            } else if first == acc {
                stored
            } else {
                return Ok(());
            };
            // Opcode 90 is a true NOP in 64-bit code: it would not clear the
            // upper half of RAX as `xchg eax,eax` does.
            if bitness == 64 && code == Code::Xchg_rm32_r32 && other == acc {
                return Ok(());
            }
            *insn = Instruction::with2(short, other, acc).map_err(iced_err)?;
            return Ok(());
        }
        _ => return Ok(()),
    };
    insn.set_code(code);
    Ok(())
}

/// Branches past ±2 GiB, encoded as Cheat Engine does: the target follows an
/// indirect branch, and execution that returns or falls through skips it.
fn far_branch(insn: &Instruction, ip: u64) -> Result<Option<Vec<u8>>> {
    if insn.op_count() != 1 || insn.op0_kind() != OpKind::NearBranch64 {
        return Ok(None);
    }
    let target = insn.near_branch64();
    let mut test = *insn;
    test.set_near_branch64(ip);
    let mut short = encode_block(&test, ip, 64)?;
    // The near form of a conditional jump is the longest: 6 bytes.
    let conditional = matches!(short[..], [0x70..=0x7F, _]);
    let next = ip.wrapping_add(if conditional { 6 } else { 5 });
    if i32::try_from(target.wrapping_sub(next) as i64).is_ok() {
        return Ok(None);
    }
    let mut jump = vec![0xFF, 0x25, 0, 0, 0, 0];
    jump.extend(target.to_le_bytes());
    let over = jump.len() as u8;
    match short[0] {
        0xEB | 0xE9 => return Ok(Some(jump)),
        0xE8 => {
            let mut call = vec![0xFF, 0x15, 2, 0, 0, 0, 0xEB, 8];
            call.extend(target.to_le_bytes());
            return Ok(Some(call));
        }
        // Skip the jump when the opposite condition holds.
        opcode if conditional => short = vec![opcode ^ 1, over],
        // `loop` and `jrcxz` have no opposite, so they step over a short jump.
        _ => {
            *short.last_mut().expect("encoded branch") = 2;
            short.extend([0xEB, over]);
        }
    }
    short.extend(jump);
    Ok(Some(short))
}

fn encode_single_insn(insn: &Instruction, ip: u64, bitness: u32) -> Result<Vec<u8>> {
    if bitness == 64
        && let Some(code) = far_branch(insn, ip)?
    {
        return Ok(code);
    }
    encode_block(insn, ip, bitness)
}

fn encode_block(insn: &Instruction, ip: u64, bitness: u32) -> Result<Vec<u8>> {
    let block = InstructionBlock::new(std::slice::from_ref(insn), ip);
    let encoded =
        BlockEncoder::encode(bitness, block, BlockEncoderOptions::NONE).map_err(iced_err)?;
    Ok(encoded.code_buffer)
}

fn parse_and_encode_line(
    ip: u64,
    text: &str,
    bitness: u32,
    symbols: &BTreeMap<String, u64>,
    fallback_labels: Option<(&BTreeSet<String>, u64)>,
) -> Result<Vec<u8>> {
    let mut trimmed = text.trim();
    ensure!(!trimmed.is_empty(), "Empty instruction");
    let mut lock_prefix = false;
    let mut rep_prefix = false;
    let mut repne_prefix = false;
    loop {
        let end = trimmed
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(trimmed.len());
        let word = &trimmed[..end];
        let after = trimmed[end..].trim();
        if after.is_empty() {
            break;
        }
        match word.to_ascii_lowercase().as_str() {
            "lock" => {
                lock_prefix = true;
                trimmed = after;
            }
            "rep" | "repe" | "repz" => {
                rep_prefix = true;
                trimmed = after;
            }
            "repne" | "repnz" => {
                repne_prefix = true;
                trimmed = after;
            }
            _ => break,
        }
    }
    let end = trimmed
        .find(|c: char| c.is_ascii_whitespace())
        .unwrap_or(trimmed.len());
    let mnemonic = &trimmed[..end];
    let rest = trimmed[end..].trim();
    let raw_ops = split_operands(rest);

    // Cheat Engine multi-byte NOP shorthand: `nop 2`, `nop 5`, `nop #10`.
    if mnemonic.eq_ignore_ascii_case("nop")
        && raw_ops.len() == 1
        && !lock_prefix
        && !rep_prefix
        && !repne_prefix
        && !raw_ops[0].contains('[')
        && parse_register(raw_ops[0], bitness)?.is_none()
    {
        let (count, _) = eval_expr(raw_ops[0], symbols, fallback_labels)?;
        ensure!(
            (1..=MAX_BLOCK_BYTES as i128).contains(&count),
            "'nop' byte count must be 1..={MAX_BLOCK_BYTES} (got {count})"
        );
        return Ok(encode_multibyte_nop(count as usize));
    }

    let mut ops = Vec::with_capacity(raw_ops.len());
    for raw in raw_ops {
        let wide = matches!(
            ops.first(),
            None | Some(Operand::Reg(_, RegClass::Gpr64))
                | Some(Operand::Mem(MemSpec {
                    size: Some(SizeHint::Qword),
                    ..
                }))
        );
        ops.push(parse_operand(raw, wide, bitness, symbols, fallback_labels)?);
    }
    ensure!(
        bitness == 64 || u32::try_from(ip).is_ok(),
        "32-bit instruction address out of range"
    );
    let encode = |len| {
        let mut insn = build_instruction(mnemonic, &ops, ip, bitness, len)?;
        use_short_form(&mut insn, bitness)?;
        if lock_prefix {
            insn.set_has_lock_prefix(true);
        }
        if rep_prefix {
            insn.set_has_rep_prefix(true);
        }
        if repne_prefix {
            insn.set_has_repne_prefix(true);
        }
        // A newly parsed instruction has no previous address. Leaving iced's
        // default IP of zero would relocate references to zero as self-branches.
        insn.set_ip(ip);
        for op in &ops {
            if let Operand::Mem(MemSpec {
                size: Some(size), ..
            }) = op
            {
                let bytes = insn.memory_size().size();
                ensure!(
                    bytes == 0 || bytes * 8 == size.bits() as usize,
                    "Memory size mismatch for '{mnemonic}'"
                );
            }
        }
        encode_single_insn(&insn, ip, bitness)
    };
    let has_explicit_rip = ops
        .iter()
        .any(|op| matches!(op, Operand::Mem(m) if m.explicit_rip_disp));
    if has_explicit_rip {
        // RIP-relative instructions always use disp32, so a probe encode gives
        // the exact instruction length before computing `next_ip + disp`.
        let probe_len = encode(Some(0))?.len() as u64;
        return encode(Some(probe_len));
    }
    encode(None)
}

/// Assemble a single Intel/CE-syntax x86 or x86-64 instruction at virtual
/// address `ip`.
pub fn assemble_line(
    ip: u64,
    text: &str,
    bitness: u32,
    symbols: &BTreeMap<String, u64>,
) -> Result<Vec<u8>> {
    validate_bitness(bitness)?;
    let lower_syms: BTreeMap<String, u64> = symbols
        .iter()
        .map(|(k, &v)| (k.to_ascii_lowercase(), v))
        .collect();
    parse_and_encode_line(ip, text, bitness, &lower_syms, None)
}

/// Assemble a sequence of labels, instructions, reassembled instructions, and
/// data items at `ip`, resolving forward and backward local labels to exact
/// short/near branch and RIP-relative encodings via `iced_x86::BlockEncoder`.
pub fn assemble_block(
    ip: u64,
    items: &[AsmItem],
    bitness: u32,
    symbols: &BTreeMap<String, u64>,
) -> Result<Vec<u8>> {
    assemble_block_with_labels(ip, items, bitness, symbols).map(|(bytes, _)| bytes)
}

pub(crate) fn assemble_block_with_labels(
    ip: u64,
    items: &[AsmItem],
    bitness: u32,
    symbols: &BTreeMap<String, u64>,
) -> Result<(Vec<u8>, BTreeMap<String, u64>)> {
    validate_bitness(bitness)?;
    ensure!(
        bitness == 64 || u32::try_from(ip).is_ok(),
        "32-bit block address out of range"
    );
    let mut base_syms: BTreeMap<String, u64> = symbols
        .iter()
        .map(|(k, &v)| (k.to_ascii_lowercase(), v))
        .collect();
    let mut declared_labels = BTreeSet::new();
    for item in items {
        if let AsmItem::Label(name) = item {
            let key = name.to_ascii_lowercase();
            ensure!(
                declared_labels.insert(key),
                "Duplicate local label '{name}'"
            );
        }
    }

    let mut label_addrs: BTreeMap<String, u64> = BTreeMap::new();
    let mut final_bytes = Vec::new();

    for pass in 0..MAX_RELAX_PASSES {
        let mut pass_syms = base_syms.clone();
        for (k, &v) in &label_addrs {
            pass_syms.insert(k.clone(), v);
        }
        let mut next_labels: BTreeMap<String, u64> = BTreeMap::new();
        let mut out = Vec::new();
        let mut cur_ip = ip;

        for item in items {
            match item {
                AsmItem::Label(name) => {
                    let key = name.to_ascii_lowercase();
                    next_labels.insert(key.clone(), cur_ip);
                    pass_syms.insert(key, cur_ip);
                }
                AsmItem::Bytes(data) => {
                    ensure!(
                        out.len().saturating_add(data.len()) <= MAX_BLOCK_BYTES,
                        "Assembled block exceeds {MAX_BLOCK_BYTES} bytes"
                    );
                    out.extend_from_slice(data);
                    cur_ip = cur_ip
                        .checked_add(data.len() as u64)
                        .context("Instruction pointer overflow")?;
                }
                AsmItem::Align { boundary, fill } => {
                    let count = cur_ip
                        .checked_next_multiple_of(*boundary)
                        .context("Invalid alignment")?
                        - cur_ip;
                    ensure!(
                        count <= MAX_BLOCK_BYTES.saturating_sub(out.len()) as u64,
                        "Assembled block exceeds {MAX_BLOCK_BYTES} bytes"
                    );
                    out.resize(out.len() + count as usize, *fill);
                    cur_ip += count;
                }
                AsmItem::DataExpr { width, expr } => {
                    ensure!(
                        matches!(*width, 1 | 2 | 4 | 8),
                        "Invalid data width {width}"
                    );
                    let fallback = if pass == 0 {
                        Some((&declared_labels, cur_ip))
                    } else {
                        None
                    };
                    let (val, _) = eval_expr(expr, &pass_syms, fallback)?;
                    let bits = *width * 8;
                    ensure!(
                        (-(1i128 << (bits - 1))..(1i128 << bits)).contains(&val),
                        "Value {val} out of range for {bits}-bit data"
                    );
                    ensure!(
                        out.len().saturating_add(*width) <= MAX_BLOCK_BYTES,
                        "Assembled block exceeds {MAX_BLOCK_BYTES} bytes"
                    );
                    out.extend_from_slice(&val.to_le_bytes()[..*width]);
                    cur_ip = cur_ip
                        .checked_add(*width as u64)
                        .context("Instruction pointer overflow")?;
                }
                AsmItem::RawInstruction(insn) => {
                    let bytes = encode_single_insn(insn, cur_ip, bitness)?;
                    ensure!(
                        out.len().saturating_add(bytes.len()) <= MAX_BLOCK_BYTES,
                        "Assembled block exceeds {MAX_BLOCK_BYTES} bytes"
                    );
                    out.extend_from_slice(&bytes);
                    cur_ip = cur_ip
                        .checked_add(bytes.len() as u64)
                        .context("Instruction pointer overflow")?;
                }
                AsmItem::Instruction(text) => {
                    // On pass 0, unresolved forward local labels default to
                    // `cur_ip` (minimum short branch size), ensuring monotonic
                    // address growth during relaxation.
                    let fallback = if pass == 0 {
                        Some((&declared_labels, cur_ip))
                    } else {
                        None
                    };
                    let bytes = parse_and_encode_line(cur_ip, text, bitness, &pass_syms, fallback)?;
                    ensure!(
                        out.len().saturating_add(bytes.len()) <= MAX_BLOCK_BYTES,
                        "Assembled block exceeds {MAX_BLOCK_BYTES} bytes"
                    );
                    out.extend_from_slice(&bytes);
                    cur_ip = cur_ip
                        .checked_add(bytes.len() as u64)
                        .context("Instruction pointer overflow")?;
                }
            }
        }

        if declared_labels.is_empty() || (pass > 0 && next_labels == label_addrs) {
            final_bytes = out;
            label_addrs = next_labels;
            break;
        }
        label_addrs = next_labels;
        if pass + 1 == MAX_RELAX_PASSES {
            bail!("Local label layout did not converge within {MAX_RELAX_PASSES} passes");
        }
    }

    for (k, &v) in &label_addrs {
        base_syms.insert(k.clone(), v);
    }
    Ok((final_bytes, label_addrs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::disassemble_bytes;

    fn roundtrip(
        ip: u64,
        bitness: u32,
        text: &str,
        syms: &BTreeMap<String, u64>,
    ) -> (Vec<u8>, String) {
        let bytes = assemble_line(ip, text, bitness, syms)
            .unwrap_or_else(|e| panic!("failed to assemble '{text}' ({bitness}-bit): {e:#}"));
        let decoded = disassemble_bytes(ip, &bytes, bitness, 4, |_| None).unwrap();
        assert_eq!(
            decoded.len(),
            1,
            "expected 1 decoded instruction for '{text}', got {decoded:?}"
        );
        assert!(decoded[0].valid, "invalid decode for '{text}': {decoded:?}");
        assert_eq!(decoded[0].bytes, bytes);
        (bytes, decoded[0].text.clone())
    }

    #[test]
    fn short_opcodes_keep_in_place_patch_lengths() {
        let syms = BTreeMap::new();
        for (bits, text, expected) in [
            (32, "inc eax", "40"),
            (32, "dec edi", "4F"),
            (32, "inc cx", "66 41"),
            (32, "inc dword ptr [eax]", "FF 00"),
            (32, "inc al", "FE C0"),
            (64, "inc eax", "FF C0"),
            (64, "dec rcx", "48 FF C9"),
            (32, "mov eax,[00401234]", "A1 34 12 40 00"),
            (32, "mov [00401234],eax", "A3 34 12 40 00"),
            (32, "mov al,[00401234]", "A0 34 12 40 00"),
            (32, "mov [00401234],al", "A2 34 12 40 00"),
            (32, "mov ax,[00401234]", "66 A1 34 12 40 00"),
            (32, "mov ecx,[00401234]", "8B 0D 34 12 40 00"),
            (32, "mov eax,[ebx]", "8B 03"),
            (64, "cmp eax,1000", "3D 00 10 00 00"),
            (64, "add rax,1000", "48 05 00 10 00 00"),
            (64, "sub ax,1000", "66 2D 00 10"),
            (64, "cmp al,10", "3C 10"),
            (64, "cmp eax,10", "83 F8 10"),
            (64, "cmp ecx,1000", "81 F9 00 10 00 00"),
            (64, "add ecx,FFFFFFFF", "83 C1 FF"),
            (64, "cmp dword ptr [rax],FFFFFFFF", "83 38 FF"),
            (64, "cmp word ptr [rax],FFFF", "66 83 38 FF"),
            (64, "and eax,FFFFFFF0", "83 E0 F0"),
            (64, "imul eax,ecx,FFFFFFFF", "6B C1 FF"),
            (64, "test al,1", "A8 01"),
            (64, "test eax,1", "A9 01 00 00 00"),
            (64, "test rax,1", "48 A9 01 00 00 00"),
            (64, "test cl,1", "F6 C1 01"),
            (64, "xchg eax,ecx", "91"),
            (64, "xchg ecx,eax", "91"),
            (64, "xchg rax,r8", "49 90"),
            // Not 90: that is a NOP and would leave the upper half of RAX.
            (64, "xchg eax,eax", "87 C0"),
        ] {
            let bytes = roundtrip(0x40_1000, bits, text, &syms).0;
            let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
            assert_eq!(hex.join(" "), expected, "{text} ({bits}-bit)");
        }
    }

    #[test]
    fn code_after_a_far_branch_is_still_reached() {
        let hex = |op: &str| {
            let line = format!("{op} 7FF712345678");
            let bytes = assemble_line(0x1_4000_0001, &line, 64, &BTreeMap::new()).unwrap();
            let hex: Vec<_> = bytes.iter().map(|b| format!("{b:02X}")).collect();
            hex.join(" ")
        };
        let target = "78 56 34 12 F7 7F 00 00";
        assert_eq!(hex("jmp"), format!("FF 25 00 00 00 00 {target}"));
        assert_eq!(hex("call"), format!("FF 15 02 00 00 00 EB 08 {target}"));
        assert_eq!(hex("je"), format!("75 0E FF 25 00 00 00 00 {target}"));
        assert_eq!(
            hex("jrcxz"),
            format!("E3 02 EB 0E FF 25 00 00 00 00 {target}")
        );
    }

    #[test]
    fn exact_targets_and_numeric_bounds() {
        let syms = BTreeMap::new();
        for bits in [32, 64] {
            for op in ["jmp", "call", "je"] {
                let bytes = assemble_line(0x1000, &format!("{op} 0"), bits, &syms).unwrap();
                let decoded = disassemble_bytes(0x1000, &bytes, bits, 1, |_| None).unwrap();
                assert_eq!(decoded[0].branch_target, Some(0));
                assert!(assemble_line(0x1000, &format!("{op} 100000010"), 32, &syms).is_err());
            }
            for op in [
                "mov eax, FFFFFFFFFFFFFFFF+1",
                "mov eax, FFFFFFFFFFFFFFFF",
                "mov eax,[eax+FFFFFFFFFFFFFFFF+1]",
                "movss xmm0,qword ptr [eax]",
                "movsd xmm0,dword ptr [eax]",
            ] {
                assert!(assemble_line(0x1000, op, bits, &syms).is_err(), "{op}");
            }
            for width in [1, 2, 4, 8] {
                let item = AsmItem::DataExpr {
                    width,
                    expr: "FFFFFFFFFFFFFFFF+1".into(),
                };
                assert!(assemble_block(0x1000, &[item], bits, &syms).is_err());
            }
        }
        let bytes = assemble_line(0x1000, "mov eax,[rip-1006]", 64, &syms).unwrap();
        assert_eq!(
            disassemble_bytes(0x1000, &bytes, 64, 1, |_| None).unwrap()[0].branch_target,
            Some(0)
        );
    }

    #[test]
    fn displacement_boundaries_roundtrip() {
        for base in ["rax", "rax+rcx*4"] {
            for disp in [i32::MIN, -129, -128, 127, 128, 256, i32::MAX] {
                let sign = if disp < 0 { '-' } else { '+' };
                let line = format!("mov eax, [{base}{sign}{:X}]", disp.unsigned_abs());
                let (bytes, _) = roundtrip(0x1000, 64, &line, &BTreeMap::new());
                let insn = iced_x86::Decoder::new(64, &bytes, 0).decode();
                assert_eq!(insn.memory_displacement64() as i64, i64::from(disp));
            }
        }
    }

    #[test]
    fn roundtrip_x86_64_core_instructions() {
        let mut syms = BTreeMap::new();
        syms.insert("target_fn".into(), 0x10_1000);
        syms.insert("global_var".into(), 0x10_2000);
        let ip = 0x10_0000;

        for insn in [
            "nop",
            "ret",
            "ret 10",
            "int3",
            "cdq",
            "cqo",
            "cwd",
            "pushfq",
            "popfq",
            "leave",
            "clc",
            "stc",
            "cld",
            "std",
            "pause",
            "syscall",
            "push rbp",
            "pop rbp",
            "push #16",
            "push 1234",
            "mov rbp, rsp",
            "mov eax, #999",
            "mov eax, 10",
            "mov eax, 0x10",
            "mov eax, $10",
            "mov eax, 10h",
            "mov rax, 123456789ABCDEF0",
            "mov byte ptr [rax+10], ff",
            "mov dword [rbx+rcx*4+#16], -#10",
            "mov qword ptr [rbp-8], rdx",
            "movzx eax, byte ptr [rsi]",
            "movsx rdx, word ptr [rdi+2]",
            "movsxd rax, dword ptr [rcx]",
            "lea rax, [rbx+rcx*8+20]",
            "lea rdx, [global_var]",
            "xchg rax, rbx",
            "cmove eax, ebx",
            "cmovge r8, [rax+8]",
            "add rax, rbx",
            "sub rsp, 28",
            "adc ecx, edx",
            "sbb eax, #5",
            "cmp dword ptr [rax], #0",
            "test eax, eax",
            "and r8d, ff",
            "or r9, 1",
            "xor eax, eax",
            "inc rcx",
            "dec dword ptr [rbx+4]",
            "neg rax",
            "not edx",
            "imul eax, ebx, #10",
            "imul rcx, rdx",
            "mul rbx",
            "idiv ecx",
            "div r8",
            "shl eax, 1",
            "shr rbx, cl",
            "sar edx, 4",
            "rol eax, 3",
            "ror rcx, 2",
            "sete al",
            "setne byte ptr [rdi]",
            "jmp target_fn",
            "call target_fn",
            "jmp rax",
            "call qword ptr [rax+18]",
            "je target_fn",
            "jnz target_fn",
            "jg target_fn",
            "jle target_fn",
            "movss xmm0, [rax+4]",
            "movss [rax+4], xmm1",
            "movsd xmm2, xmm3",
            "movaps xmm0, xmm1",
            "movups [rbx], xmm0",
            "movd xmm0, eax",
            "movd eax, xmm0",
            "movq xmm1, rax",
            "movq rax, xmm1",
            "addss xmm0, xmm1",
            "addsd xmm2, [global_var]",
            "subss xmm0, xmm1",
            "subsd xmm0, xmm1",
            "mulss xmm0, xmm1",
            "mulsd xmm0, xmm1",
            "divss xmm0, xmm1",
            "divsd xmm0, xmm1",
            "xorps xmm0, xmm0",
            "xorpd xmm1, xmm1",
            "ucomiss xmm0, xmm1",
            "ucomisd xmm0, xmm1",
            "comiss xmm0, xmm1",
            "comisd xmm0, xmm1",
            "cvtsi2ss xmm0, eax",
            "cvtsi2sd xmm0, rcx",
            "cvttss2si eax, xmm0",
            "cvttsd2si rax, xmm1",
            "cvtss2sd xmm0, xmm1",
            "cvtsd2ss xmm0, xmm1",
            "minss xmm0, xmm1",
            "minsd xmm0, xmm1",
            "maxss xmm0, xmm1",
            "maxsd xmm0, xmm1",
        ] {
            roundtrip(ip, 64, insn, &syms);
        }

        // Verify exact CE numeric values (#999 = 0x3E7, hex 10 = 0x10).
        assert_eq!(
            assemble_line(ip, "mov eax, #999", 64, &syms).unwrap(),
            [0xB8, 0xE7, 0x03, 0x00, 0x00]
        );
        assert_eq!(
            assemble_line(ip, "mov eax, 10", 64, &syms).unwrap(),
            [0xB8, 0x10, 0x00, 0x00, 0x00]
        );

        // Verify RIP-relative `[symbol]` and `[rip+disp]` resolve to exact target addresses.
        let sym_bytes = assemble_line(ip, "mov rax, [global_var]", 64, &syms).unwrap();
        let sym_dec = disassemble_bytes(ip, &sym_bytes, 64, 1, |_| None).unwrap();
        assert_eq!(sym_dec[0].branch_target, Some(0x10_2000));

        let rip_bytes = assemble_line(ip, "mov rax, [rip+10]", 64, &syms).unwrap();
        let rip_dec = disassemble_bytes(ip, &rip_bytes, 64, 1, |_| None).unwrap();
        assert_eq!(
            rip_dec[0].branch_target,
            Some(ip + rip_bytes.len() as u64 + 0x10)
        );
    }

    #[test]
    fn roundtrip_x86_32_instructions_and_mode_guards() {
        let mut syms = BTreeMap::new();
        syms.insert("helper".into(), 0x0040_1200);
        let ip = 0x0040_1000;

        for insn in [
            "push ebp",
            "mov ebp, esp",
            "pushfd",
            "popfd",
            "mov eax, [ebp+8]",
            "add eax, [helper]",
            "mov dword ptr [402000], #42",
            "lea ecx, [eax+edx*4-10]",
            "call helper",
            "jne helper",
            "movss xmm0, [eax]",
            "mulss xmm0, xmm1",
            "leave",
            "ret 4",
        ] {
            roundtrip(ip, 32, insn, &syms);
        }

        // 64-bit-only registers & instructions are rejected in 32-bit mode.
        for bad in [
            "mov rax, rbx",
            "pushfq",
            "cqo",
            "movsxd rax, eax",
            "addss xmm8, xmm0",
            "mov eax, [esp+esp]",
            "mov eax, [eax+100000000]",
        ] {
            assert!(
                assemble_line(ip, bad, 32, &syms).is_err(),
                "expected error for '{bad}'"
            );
        }

        // Out-of-range displacements and illegal RSP index are rejected in 64-bit mode.
        for bad64 in [
            "mov eax, [rax+100000000]",
            "mov eax, [rax-100000000]",
            "mov rax, [rip+100000000]",
            "mov eax, [rsp+rsp]",
        ] {
            assert!(
                assemble_line(0x10_0000, bad64, 64, &syms).is_err(),
                "expected error for '{bad64}'"
            );
        }
    }

    #[test]
    fn block_encoder_resolves_forward_and_backward_labels_with_branch_relaxation() {
        let items = vec![
            AsmItem::Instruction("test ecx, ecx".into()),
            AsmItem::Instruction("je done".into()),
            AsmItem::Label("loop_head".into()),
            AsmItem::Instruction("add eax, #1".into()),
            AsmItem::Instruction("dec ecx".into()),
            AsmItem::Instruction("jnz loop_head".into()),
            AsmItem::Label("done".into()),
            AsmItem::Instruction("ret".into()),
        ];
        let ip = 0x1400_0100;
        let (bytes, labels) = assemble_block_with_labels(ip, &items, 64, &BTreeMap::new()).unwrap();
        let decoded = disassemble_bytes(ip, &bytes, 64, 16, |_| None).unwrap();
        assert_eq!(decoded.len(), 6);
        assert_eq!(decoded[1].branch_target, Some(labels["done"]));
        assert_eq!(decoded[4].branch_target, Some(labels["loop_head"]));
        assert_eq!(decoded[5].address, labels["done"]);
        assert_eq!(decoded[5].text, "ret");

        // Long forward branch (>127 bytes) relaxes cleanly from rel8 to rel32.
        let mut long_items = vec![AsmItem::Instruction("je far_label".into())];
        long_items.push(AsmItem::Bytes(vec![0x90; 200]));
        long_items.push(AsmItem::Label("far_label".into()));
        long_items.push(AsmItem::Instruction("ret".into()));
        let (long_bytes, long_labels) =
            assemble_block_with_labels(ip, &long_items, 64, &BTreeMap::new()).unwrap();
        let first = disassemble_bytes(ip, &long_bytes, 64, 1, |_| None).unwrap();
        assert_eq!(first[0].branch_target, Some(long_labels["far_label"]));
        assert_eq!(first[0].bytes.len(), 6); // near je rel32 = 0F 84 xx xx xx xx
    }

    #[test]
    fn ce_real_template_instructions_nop_n_casts_implicit_dword_x87_sse_avx() {
        let syms = BTreeMap::new();
        let ip64 = 0x1400_1000;
        let ip32 = 0x0040_1000;

        // Multi-byte NOP shorthand (`nop N`, hex default, `#` decimal).
        assert_eq!(
            assemble_line(ip64, "nop 2", 64, &syms).unwrap(),
            [0x66, 0x90]
        );
        assert_eq!(
            assemble_line(ip64, "nop 3", 64, &syms).unwrap(),
            [0x0F, 0x1F, 0x00]
        );
        assert_eq!(
            assemble_line(ip64, "nop 5", 64, &syms).unwrap(),
            [0x0F, 0x1F, 0x44, 0x00, 0x00]
        );
        assert_eq!(assemble_line(ip64, "nop 10", 64, &syms).unwrap().len(), 16);
        assert_eq!(assemble_line(ip64, "nop #10", 64, &syms).unwrap().len(), 10);

        // Implicit dword ptr on memory + immediate and unary ops, plus typed casts.
        assert_eq!(
            assemble_line(ip64, "mov [rbx+10], 1", 64, &syms).unwrap(),
            assemble_line(ip64, "mov dword ptr [rbx+10], 1", 64, &syms).unwrap()
        );
        assert_eq!(
            assemble_line(ip64, "mov [rbx+10], (float)100", 64, &syms).unwrap(),
            assemble_line(ip64, "mov dword ptr [rbx+10], 42C80000", 64, &syms).unwrap()
        );
        assert_eq!(
            assemble_line(ip64, "mov eax, (float)-1.5", 64, &syms).unwrap(),
            assemble_line(ip64, "mov eax, BFC00000", 64, &syms).unwrap()
        );
        assert_eq!(
            assemble_line(ip64, "mov eax, (int)100", 64, &syms).unwrap(),
            assemble_line(ip64, "mov eax, #100", 64, &syms).unwrap()
        );
        assert_eq!(
            assemble_line(ip64, "mov rax, (double)1.5", 64, &syms).unwrap(),
            assemble_line(ip64, "mov rax, 3FF8000000000000", 64, &syms).unwrap()
        );
        for implicit in [
            "add [rbx+10], 5",
            "cmp [rcx+4], 0",
            "test [rax], 1",
            "inc [rax+8]",
            "dec [rax+8]",
            "shl [rax], 2",
        ] {
            roundtrip(ip64, 64, implicit, &syms);
        }

        // 32-bit pushad/popad + x87 FPU.
        assert_eq!(assemble_line(ip32, "pushad", 32, &syms).unwrap(), [0x60]);
        assert_eq!(assemble_line(ip32, "popad", 32, &syms).unwrap(), [0x61]);
        assert!(assemble_line(ip64, "pushad", 64, &syms).is_err());
        for x87 in [
            "fld dword ptr [ebx+10]",
            "fld qword ptr [ebx+10]",
            "fld tbyte ptr [ebx+10]",
            "fld [ebx+10]",
            "fstp dword ptr [ebx+10]",
            "fstp st(0)",
            "fild dword ptr [ebx]",
            "fistp qword ptr [ebx]",
            "fldz",
            "fld1",
            "fchs",
            "fabs",
            "fsqrt",
            "fadd dword ptr [ebx+4]",
            "fadd st(0), st(1)",
            "fsubp",
            "fmulp st(1), st(0)",
            "fdiv qword ptr [ebx]",
            "fcomip st(0), st(1)",
            "fxch st(1)",
            "fnstsw ax",
        ] {
            roundtrip(ip32, 32, x87, &syms);
        }

        // 32-bit unsigned hex immediates for push (0xFFFFFFFF -> 6A FF, 0x80000000 -> 68 00 00 00 80).
        assert_eq!(
            assemble_line(ip32, "push FFFFFFFF", 32, &syms).unwrap(),
            [0x6A, 0xFF]
        );
        assert_eq!(
            assemble_line(ip32, "push 80000000", 32, &syms).unwrap(),
            [0x68, 0x00, 0x00, 0x00, 0x80]
        );
        assert!(assemble_line(ip32, "push 100000000", 32, &syms).is_err());

        // Expanded SSE, AVX/FMA, and GP prefixes/instructions.
        for modern64 in [
            "sqrtss xmm0, xmm1",
            "sqrtsd xmm0, qword ptr [rax]",
            "rsqrtss xmm0, xmm1",
            "movdqa xmm0, [rax]",
            "movdqu [rax], xmm1",
            "addps xmm0, xmm1",
            "mulpd xmm0, xmm2",
            "pxor xmm0, xmm0",
            "paddd xmm0, xmm1",
            "shufps xmm0, xmm1, 0",
            "pshufd xmm0, xmm1, 1B",
            "roundss xmm0, xmm1, 1",
            "movmskps eax, xmm0",
            "vmovss xmm0, dword ptr [rbx+10]",
            "vmovss [rbx+10], xmm0",
            "vmovss xmm0, xmm1, xmm2",
            "vmovsd xmm0, qword ptr [rbx+10]",
            "vmovaps ymm0, ymm1",
            "vmovups ymm0, ymmword ptr [rax]",
            "vmovups [rax], ymm2",
            "vaddss xmm0, xmm1, xmm2",
            "vmulps ymm0, ymm1, [rax]",
            "vsqrtss xmm0, xmm1, xmm2",
            "vsqrtps ymm0, ymm1",
            "vcvtsi2ss xmm0, xmm1, eax",
            "vfmadd213ss xmm0, xmm1, xmm2",
            "vfmadd231ps ymm0, ymm1, [rax]",
            "vzeroupper",
            "lock xadd [rax], ecx",
            "lock cmpxchg [rax], edx",
            "rep movsb",
            "rep stosd",
            "bt eax, 3",
            "bsf rcx, rax",
            "popcnt eax, ecx",
            "cdqe",
        ] {
            roundtrip(ip64, 64, modern64, &syms);
        }
    }
}
