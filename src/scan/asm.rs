//! Pure-Rust x86/x86-64 instruction parser and encoder powered by `iced-x86`.
//! Supports Intel syntax with Cheat Engine numeric conventions (hex default,
//! `#` decimal prefix, `$` / `0x` / `h` hex forms) and multi-pass label
//! resolution via `iced_x86::BlockEncoder`.
use anyhow::{Context, Result, anyhow, bail, ensure};
use iced_x86::{
    BlockEncoder, BlockEncoderOptions, Code, Instruction, InstructionBlock, MemoryOperand, OpKind,
    Register,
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RegClass {
    Gpr8,
    Gpr16,
    Gpr32,
    Gpr64,
    Xmm,
    Rip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SizeHint {
    Byte,
    Word,
    Dword,
    Qword,
    Xmmword,
}

impl SizeHint {
    fn bits(self) -> u32 {
        match self {
            Self::Byte => 8,
            Self::Word => 16,
            Self::Dword => 32,
            Self::Qword => 64,
            Self::Xmmword => 128,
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
        "xmmword" | "oword" | "dqword" => SizeHint::Xmmword,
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
        "nop" => {
            ensure!(ops.is_empty(), "'nop' takes no operands");
            Ok(Instruction::with(Code::Nopd))
        }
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

        // --- SSE / FP ---
        "movss" | "movsd" | "movaps" | "movups" | "movd" | "movq" | "addss" | "addsd" | "subss"
        | "subsd" | "mulss" | "mulsd" | "divss" | "divsd" | "xorps" | "xorpd" | "ucomiss"
        | "ucomisd" | "comiss" | "comisd" | "cvtsi2ss" | "cvtsi2sd" | "cvttss2si" | "cvttsd2si"
        | "cvtss2si" | "cvtsd2si" | "cvtss2sd" | "cvtsd2ss" | "minss" | "minsd" | "maxss"
        | "maxsd" => build_sse(&m, ops, mem),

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
            let sz = spec.size.context(
                "Memory operand requires explicit size (byte/word/dword/qword) in 'mov'",
            )?;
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
                SizeHint::Xmmword => bail!("'mov' does not accept xmmword immediate"),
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
            if fits_i8(*imm) {
                let code = if bitness == 64 {
                    Code::Pushq_imm8
                } else {
                    Code::Pushd_imm8
                };
                Instruction::with1(code, *imm as i32).map_err(iced_err)
            } else {
                ensure!(fits_i32(*imm), "'push' immediate must fit in signed 32-bit");
                let code = if bitness == 64 {
                    Code::Pushq_imm32
                } else {
                    Code::Pushd_imm32
                };
                Instruction::with1(code, *imm as i32).map_err(iced_err)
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
            let sz = spec
                .size
                .with_context(|| format!("Memory operand requires explicit size in '{m}'"))?;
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
                SizeHint::Xmmword => bail!("'{m}' does not accept xmmword memory operand"),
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
            let sz = spec
                .size
                .context("Memory operand requires explicit size in 'test'")?;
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
                SizeHint::Xmmword => bail!("'test' does not accept xmmword"),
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
            let sz = spec
                .size
                .with_context(|| format!("Memory operand requires explicit size in '{m}'"))?;
            let code = match sz {
                SizeHint::Byte => c8,
                SizeHint::Word => c16,
                SizeHint::Dword => c32,
                SizeHint::Qword => c64,
                SizeHint::Xmmword => bail!("'{m}' does not accept xmmword"),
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
            let sz = spec
                .size
                .context("Memory operand requires explicit size in 'imul'")?;
            let code = match sz {
                SizeHint::Byte => Code::Imul_rm8,
                SizeHint::Word => Code::Imul_rm16,
                SizeHint::Dword => Code::Imul_rm32,
                SizeHint::Qword => Code::Imul_rm64,
                SizeHint::Xmmword => bail!("'imul' does not accept xmmword"),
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
            let sz = spec
                .size
                .with_context(|| format!("Memory operand requires explicit size in '{m}'"))?;
            Instruction::with2(pick(sz.bits(), &ops[1])?, mem(spec)?, Register::CL)
                .map_err(iced_err)
        }
        (Operand::Mem(spec), Operand::Imm(imm)) => {
            let sz = spec
                .size
                .with_context(|| format!("Memory operand requires explicit size in '{m}'"))?;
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

fn build_sse(
    m: &str,
    ops: &[Operand],
    mem: impl Fn(&MemSpec) -> Result<MemoryOperand>,
) -> Result<Instruction> {
    ensure!(ops.len() == 2, "'{m}' expects 2 operands");
    match m {
        "movss" | "movsd" | "movaps" | "movups" => {
            let (to_xmm, to_mem) = match m {
                "movss" => (Code::Movss_xmm_xmmm32, Code::Movss_xmmm32_xmm),
                "movsd" => (Code::Movsd_xmm_xmmm64, Code::Movsd_xmmm64_xmm),
                "movaps" => (Code::Movaps_xmm_xmmm128, Code::Movaps_xmmm128_xmm),
                "movups" => (Code::Movups_xmm_xmmm128, Code::Movups_xmmm128_xmm),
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
                "subss" => Code::Subss_xmm_xmmm32,
                "subsd" => Code::Subsd_xmm_xmmm64,
                "mulss" => Code::Mulss_xmm_xmmm32,
                "mulsd" => Code::Mulsd_xmm_xmmm64,
                "divss" => Code::Divss_xmm_xmmm32,
                "divsd" => Code::Divsd_xmm_xmmm64,
                "xorps" => Code::Xorps_xmm_xmmm128,
                "xorpd" => Code::Xorpd_xmm_xmmm128,
                "ucomiss" => Code::Ucomiss_xmm_xmmm32,
                "ucomisd" => Code::Ucomisd_xmm_xmmm64,
                "comiss" => Code::Comiss_xmm_xmmm32,
                "comisd" => Code::Comisd_xmm_xmmm64,
                "cvtss2sd" => Code::Cvtss2sd_xmm_xmmm32,
                "cvtsd2ss" => Code::Cvtsd2ss_xmm_xmmm64,
                "minss" => Code::Minss_xmm_xmmm32,
                "minsd" => Code::Minsd_xmm_xmmm64,
                "maxss" => Code::Maxss_xmm_xmmm32,
                "maxsd" => Code::Maxsd_xmm_xmmm64,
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

fn encode_single_insn(insn: &Instruction, ip: u64, bitness: u32) -> Result<Vec<u8>> {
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
    let trimmed = text.trim();
    ensure!(!trimmed.is_empty(), "Empty instruction");
    let end = trimmed
        .find(|c: char| c.is_ascii_whitespace())
        .unwrap_or(trimmed.len());
    let mnemonic = &trimmed[..end];
    let rest = trimmed[end..].trim();
    let raw_ops = split_operands(rest);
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
}
