//! Static parser, `iced-x86` validator, and safe pattern recognizer for
//! Cheat Engine `registerCustomTypeAutoAssembler(script)` scripts.
//!
//! Zero native code is ever executed in the host process (`#![forbid(unsafe_code)]`).
use anyhow::{Context, Result, bail, ensure};
use std::collections::{BTreeMap, BTreeSet};

const MAX_SCRIPT_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum IntDivKind {
    SignedDiv,
    UnsignedDiv,
    SignedShift,
    UnsignedShift,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FloatRounding {
    None,
    TruncTowardZero,
    RoundNearestEven,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum CustomAaMode {
    Identity,
    ByteSwap,
    FixedPointInt {
        scale: i64,
        div_kind: IntDivKind,
        preserve_remainder: bool,
    },
    FixedPointFloat {
        scale: f64,
        integer_backed: bool,
        rounding: FloatRounding,
    },
    Unsupported,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ParsedCustomTypeAa {
    pub name: String,
    pub byte_size: usize,
    pub uses_float: bool,
    pub mode: CustomAaMode,
}

fn strip_comments(script: &str) -> String {
    let mut out = String::with_capacity(script.len());
    let bytes = script.as_bytes();
    let mut i = 0;
    let mut in_quote: Option<u8> = None;
    let mut brace_depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if brace_depth > 0 {
            if b == b'{' {
                brace_depth += 1;
            } else if b == b'}' {
                brace_depth -= 1;
            } else if b == b'\n' {
                out.push('\n');
            }
            i += 1;
            continue;
        }
        if let Some(q) = in_quote {
            let ch = script[i..].chars().next().unwrap();
            out.push(ch);
            if ch == q as char {
                in_quote = None;
            }
            i += ch.len_utf8();
            continue;
        }
        if b == b'\'' || b == b'"' {
            in_quote = Some(b);
            out.push(b as char);
            i += 1;
            continue;
        }
        if b == b'{' {
            brace_depth = 1;
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            if i + 1 < bytes.len() {
                i += 2;
            }
            continue;
        }
        let ch = script[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn parse_aa_int(raw: &str) -> Result<i64> {
    let s = raw.trim();
    ensure!(!s.is_empty(), "Empty integer literal");
    let (neg, body) = if let Some(rest) = s.strip_prefix('-') {
        (true, rest.trim())
    } else if let Some(rest) = s.strip_prefix('+') {
        (false, rest.trim())
    } else {
        (false, s)
    };
    let mag: u64 = if let Some(dec) = body.strip_prefix('#') {
        dec.parse::<u64>()
            .with_context(|| format!("Invalid decimal literal '{s}'"))?
    } else if let Some(hex) = body
        .strip_prefix("0x")
        .or_else(|| body.strip_prefix("0X"))
        .or_else(|| body.strip_prefix('$'))
    {
        u64::from_str_radix(hex, 16)
            .with_context(|| format!("Invalid hexadecimal literal '{s}'"))?
    } else if let Some(hex) = body.strip_suffix('h').or_else(|| body.strip_suffix('H')) {
        u64::from_str_radix(hex, 16)
            .with_context(|| format!("Invalid hexadecimal literal '{s}'"))?
    } else {
        u64::from_str_radix(body, 16)
            .with_context(|| format!("Invalid Auto Assembler integer '{s}'"))?
    };
    let val = if neg {
        (mag as i64).wrapping_neg()
    } else {
        mag as i64
    };
    Ok(val)
}

fn parse_aa_float(raw: &str) -> Result<f64> {
    let s = raw.trim();
    let body = s
        .strip_prefix("(float)")
        .or_else(|| s.strip_prefix("(double)"))
        .or_else(|| s.strip_prefix('#'))
        .unwrap_or(s)
        .trim();
    let v: f64 = body
        .parse()
        .with_context(|| format!("Invalid float literal '{s}'"))?;
    ensure!(v.is_finite(), "Non-finite float literal '{s}'");
    Ok(v)
}

fn parse_db_bytes(lines: &[String]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for line in lines {
        let trimmed = line.trim();
        let Some(rest) = trimmed
            .strip_prefix("db")
            .or_else(|| trimmed.strip_prefix("DB"))
            .or_else(|| trimmed.strip_prefix("Db"))
            .filter(|r| r.starts_with(char::is_whitespace))
        else {
            bail!("Expected 'db' directive in TypeName block, got '{trimmed}'");
        };
        let rest = rest.trim();
        let bytes = rest.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            if bytes[i] == b'\'' || bytes[i] == b'"' {
                let quote = bytes[i];
                i += 1;
                let start = i;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                ensure!(i < bytes.len(), "Unterminated string literal in TypeName");
                out.extend_from_slice(&bytes[start..i]);
                i += 1;
            } else {
                let start = i;
                while i < bytes.len() && bytes[i] != b',' && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                let token = &rest[start..i];
                let val = parse_aa_int(token)?;
                ensure!(
                    (0..=255).contains(&val),
                    "Byte value out of range in TypeName: '{token}'"
                );
                out.push(val as u8);
            }
        }
    }
    Ok(out)
}

fn parse_scalar_section(lines: &[String], section_name: &str) -> Result<i64> {
    ensure!(
        !lines.is_empty(),
        "Missing data directive in {section_name}"
    );
    let line = lines[0].trim();
    let mut parts = line.splitn(2, char::is_whitespace);
    let directive = parts.next().unwrap_or("").to_ascii_lowercase();
    let operand = parts.next().unwrap_or("").trim();
    ensure!(
        matches!(directive.as_str(), "db" | "dw" | "dd" | "dq") && !operand.is_empty(),
        "Expected db/dw/dd/dq integer in {section_name}, got '{line}'"
    );
    let first = operand.split(',').next().unwrap_or("").trim();
    parse_aa_int(first)
}

fn parse_float_section(lines: &[String]) -> Option<f64> {
    let line = lines.first()?.trim();
    let mut parts = line.splitn(2, char::is_whitespace);
    let directive = parts.next()?.to_ascii_lowercase();
    let operand = parts.next()?.trim();
    if !matches!(directive.as_str(), "dd" | "dq") {
        return None;
    }
    let first = operand.split(',').next()?.trim();
    if first.starts_with("(float)") || first.starts_with("(double)") || first.contains('.') {
        parse_aa_float(first).ok()
    } else {
        None
    }
}

fn is_label_def(line: &str) -> Option<(&str, &str)> {
    let mut in_quote = None;
    for (idx, ch) in line.char_indices() {
        if let Some(q) = in_quote {
            if ch == q {
                in_quote = None;
            }
            continue;
        }
        if ch == '\'' || ch == '"' {
            in_quote = Some(ch);
            continue;
        }
        if ch == ':' {
            let name = line[..idx].trim();
            if !name.is_empty()
                && !name.contains(char::is_whitespace)
                && crate::compat::identifier(name)
            {
                return Some((name, line[idx + 1..].trim()));
            }
            return None;
        }
    }
    None
}

fn parse_directive_call(line: &str) -> Option<(String, Vec<String>)> {
    let open = line.find('(')?;
    let close = line.rfind(')')?;
    if close < open || !line[close + 1..].trim().is_empty() {
        return None;
    }
    let name = line[..open].trim().to_ascii_lowercase();
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return None;
    }
    let args = line[open + 1..close]
        .split(',')
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    Some((name, args))
}

fn strip_leading_label(line: &str) -> (Option<&str>, &str) {
    let trimmed = line.trim();
    if let Some((label, tail)) = is_label_def(trimmed) {
        let mut rest = tail;
        while let Some((_, next_tail)) = is_label_def(rest) {
            rest = next_tail;
        }
        (Some(label), rest)
    } else {
        (None, trimmed)
    }
}

fn normalized_instructions(lines: &[String]) -> Vec<&str> {
    lines
        .iter()
        .filter_map(|l| {
            let (_, insn) = strip_leading_label(l);
            (!insn.is_empty()).then_some(insn)
        })
        .collect()
}

fn validate_routine_asm(
    routine_name: &str,
    insns: &[&str],
    bitness: u32,
    syms: &BTreeMap<String, u64>,
) -> Result<()> {
    ensure!(
        !insns.is_empty(),
        "{routine_name} must contain at least one instruction"
    );
    let try_bitness = |bits: u32| -> Result<()> {
        let mut ip = 0x10_0000u64;
        for line in insns {
            let encoded = crate::scan::assemble_line(ip, line, bits, syms)
                .with_context(|| format!("{routine_name}: failed to assemble '{line}'"))?;
            ip += encoded.len() as u64;
        }
        Ok(())
    };
    if let Err(primary_err) = try_bitness(bitness) {
        let alt = if bitness == 64 { 32 } else { 64 };
        if try_bitness(alt).is_err() {
            return Err(primary_err);
        }
    }
    Ok(())
}

fn reg_canonical(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

fn gp_reg_width(reg: &str) -> Option<usize> {
    match reg {
        "al" | "ah" | "bl" | "bh" | "cl" | "ch" | "dl" | "dh" | "sil" | "dil" | "bpl" | "spl"
        | "r8b" | "r9b" | "r10b" | "r11b" | "r12b" | "r13b" | "r14b" | "r15b" => Some(1),
        "ax" | "bx" | "cx" | "dx" | "si" | "di" | "bp" | "sp" | "r8w" | "r9w" | "r10w" | "r11w"
        | "r12w" | "r13w" | "r14w" | "r15w" => Some(2),
        "eax" | "ebx" | "ecx" | "edx" | "esi" | "edi" | "ebp" | "esp" | "r8d" | "r9d" | "r10d"
        | "r11d" | "r12d" | "r13d" | "r14d" | "r15d" => Some(4),
        "rax" | "rbx" | "rcx" | "rdx" | "rsi" | "rdi" | "rbp" | "rsp" | "r8" | "r9" | "r10"
        | "r11" | "r12" | "r13" | "r14" | "r15" => Some(8),
        _ => None,
    }
}

fn is_stack_ptr_reg(reg: &str) -> bool {
    matches!(reg, "sp" | "bp" | "esp" | "ebp" | "rsp" | "rbp")
}

fn is_mem_operand(op: &str) -> bool {
    op.contains('[') && op.contains(']')
}

fn extract_mem_inner(op: &str) -> Option<String> {
    let open = op.find('[')?;
    let close = op.rfind(']')?;
    if close <= open {
        return None;
    }
    Some(op[open + 1..close].trim().to_ascii_lowercase())
}

fn is_stack_mem_operand(op: &str) -> bool {
    let Some(inner) = extract_mem_inner(op) else {
        return false;
    };
    ["esp", "ebp", "rsp", "rbp"].iter().any(|base| {
        inner.strip_prefix(base).is_some_and(|rest| {
            rest.is_empty()
                || rest.starts_with('+')
                || rest.starts_with('-')
                || rest.starts_with('*')
                || rest.starts_with(char::is_whitespace)
        })
    })
}

fn mem_explicit_width(op: &str) -> Option<usize> {
    let open = op.find('[')?;
    let prefix = op[..open].trim().to_ascii_lowercase();
    if prefix == "byte" || prefix.starts_with("byte ") {
        Some(1)
    } else if prefix == "word" || prefix.starts_with("word ") {
        Some(2)
    } else if prefix == "dword" || prefix.starts_with("dword ") {
        Some(4)
    } else if prefix == "qword" || prefix.starts_with("qword ") {
        Some(8)
    } else {
        None
    }
}

fn is_return_reg(reg: &str, byte_size: usize, uses_float: bool) -> bool {
    if uses_float {
        reg == "xmm0" || (byte_size == 4 && reg == "eax") || (byte_size == 8 && reg == "rax")
    } else {
        match byte_size {
            1 => matches!(reg, "al" | "ax" | "eax" | "rax"),
            2 => matches!(reg, "ax" | "eax" | "rax"),
            4 => matches!(reg, "eax" | "rax"),
            8 => reg == "rax",
            _ => false,
        }
    }
}

fn data_load_width_matches(
    mnemonic: &str,
    dst: &str,
    src: &str,
    byte_size: usize,
    uses_float: bool,
    allow_sign_ext: bool,
) -> bool {
    let dst_reg = reg_canonical(dst);
    let explicit = mem_explicit_width(src);
    match mnemonic {
        "mov" => {
            gp_reg_width(&dst_reg) == Some(byte_size) && explicit.is_none_or(|w| w == byte_size)
        }
        "movzx" => {
            !uses_float
                && byte_size <= 2
                && explicit == Some(byte_size)
                && gp_reg_width(&dst_reg).is_some()
        }
        "movsx" => {
            allow_sign_ext
                && byte_size <= 2
                && explicit == Some(byte_size)
                && gp_reg_width(&dst_reg).is_some()
        }
        "movsxd" => {
            allow_sign_ext
                && byte_size == 4
                && explicit.is_none_or(|w| w == 4)
                && gp_reg_width(&dst_reg) == Some(8)
        }
        "movss" | "movd" => byte_size == 4 && explicit.is_none_or(|w| w == 4),
        "movsd" | "movq" => byte_size == 8 && explicit.is_none_or(|w| w == 8),
        _ => false,
    }
}

fn data_store_width_matches(mnemonic: &str, dst: &str, src: &str, byte_size: usize) -> bool {
    let src_reg = reg_canonical(src);
    let explicit = mem_explicit_width(dst);
    match mnemonic {
        "mov" => {
            gp_reg_width(&src_reg) == Some(byte_size) && explicit.is_none_or(|w| w == byte_size)
        }
        "movss" | "movd" => byte_size == 4 && explicit.is_none_or(|w| w == 4),
        "movsd" | "movq" => byte_size == 8 && explicit.is_none_or(|w| w == 8),
        _ => false,
    }
}

fn split_mnemonic_operands(line: &str) -> Option<(String, Vec<String>)> {
    let (_, trimmed) = strip_leading_label(line);
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let mnemonic = parts.next()?.to_ascii_lowercase();
    let ops = match parts.next() {
        Some(rest) => rest
            .split(',')
            .map(|o| o.trim().to_owned())
            .filter(|o| !o.is_empty())
            .collect(),
        None => Vec::new(),
    };
    Some((mnemonic, ops))
}

fn is_self_xor(ops: &[String]) -> bool {
    ops.len() == 2 && reg_canonical(&ops[0]) == reg_canonical(&ops[1])
}

fn detect_fixed_point_int(
    convert: &[&str],
    convert_back: &[&str],
    byte_size: usize,
) -> Option<(i64, IntDivKind, bool)> {
    let mut conv_consts: BTreeMap<String, i64> = BTreeMap::new();
    let mut div_op: Option<(i64, IntDivKind)> = None;
    let mut saw_conv_load = false;
    let mut saw_movzx = false;
    let mut saw_movsx = false;

    for &line in convert {
        let Some((m, ops)) = split_mnemonic_operands(line) else {
            continue;
        };
        match m.as_str() {
            "mov" if ops.len() == 2 => {
                let dst = reg_canonical(&ops[0]);
                if is_mem_operand(&ops[0]) && !is_stack_mem_operand(&ops[0]) {
                    return None;
                }
                if let Ok(v) = parse_aa_int(&ops[1]) {
                    conv_consts.insert(dst, v);
                } else {
                    conv_consts.remove(&dst);
                    if is_mem_operand(&ops[1]) && !is_stack_mem_operand(&ops[1]) {
                        if !data_load_width_matches("mov", &ops[0], &ops[1], byte_size, false, true)
                        {
                            return None;
                        }
                        saw_conv_load = true;
                    }
                }
            }
            "movzx" if ops.len() == 2 => {
                conv_consts.remove(&reg_canonical(&ops[0]));
                if is_mem_operand(&ops[1]) && !is_stack_mem_operand(&ops[1]) {
                    if !data_load_width_matches("movzx", &ops[0], &ops[1], byte_size, false, false)
                    {
                        return None;
                    }
                    saw_conv_load = true;
                    saw_movzx = true;
                }
            }
            "movsx" | "movsxd" if ops.len() == 2 => {
                conv_consts.remove(&reg_canonical(&ops[0]));
                if is_mem_operand(&ops[1]) && !is_stack_mem_operand(&ops[1]) {
                    if !data_load_width_matches(&m, &ops[0], &ops[1], byte_size, false, true) {
                        return None;
                    }
                    saw_conv_load = true;
                    saw_movsx = true;
                }
            }
            "push" | "pop" | "ret" | "nop" | "cdq" | "cqo" | "cwd" => {}
            "xor" if is_self_xor(&ops) => {
                conv_consts.remove(&reg_canonical(&ops[0]));
            }
            "idiv" | "div" if ops.len() == 1 => {
                if div_op.is_some() {
                    return None;
                }
                let reg = reg_canonical(&ops[0]);
                let width = gp_reg_width(&reg)?;
                let width_ok = match byte_size {
                    4 | 8 => width == byte_size,
                    1 | 2 => width == byte_size || width == 4,
                    _ => false,
                };
                if !width_ok {
                    return None;
                }
                let v = *conv_consts.get(&reg)?;
                if v <= 1 {
                    return None;
                }
                let kind = if m == "idiv" {
                    IntDivKind::SignedDiv
                } else {
                    IntDivKind::UnsignedDiv
                };
                div_op = Some((v, kind));
            }
            "sar" | "shr" if ops.len() == 2 => {
                if div_op.is_some() {
                    return None;
                }
                let reg = reg_canonical(&ops[0]);
                if gp_reg_width(&reg) != Some(byte_size) {
                    return None;
                }
                let shift = parse_aa_int(&ops[1]).ok()?;
                let max_shift = ((byte_size * 8) as i64 - 1).min(30);
                if !(1..=max_shift).contains(&shift) {
                    return None;
                }
                let kind = if m == "sar" {
                    IntDivKind::SignedShift
                } else {
                    IntDivKind::UnsignedShift
                };
                div_op = Some((1i64 << shift, kind));
            }
            _ => return None,
        }
    }

    if !saw_conv_load {
        return None;
    }
    let (scale, div_kind) = div_op?;
    match div_kind {
        IntDivKind::SignedDiv | IntDivKind::SignedShift if saw_movzx => return None,
        IntDivKind::UnsignedDiv | IntDivKind::UnsignedShift if saw_movsx => return None,
        _ => {}
    }

    let mut back_consts: BTreeMap<String, i64> = BTreeMap::new();
    let mut matched_mul = false;
    let mut saw_back_store = false;
    let mut saw_back_load = false;
    let mut saw_rem_div = false;
    let mut saw_add = false;

    for &line in convert_back {
        let Some((m, ops)) = split_mnemonic_operands(line) else {
            continue;
        };
        match m.as_str() {
            "mov" if ops.len() == 2 => {
                let dst = reg_canonical(&ops[0]);
                if is_mem_operand(&ops[0]) {
                    if !is_stack_mem_operand(&ops[0]) {
                        if parse_aa_int(&ops[1]).is_ok()
                            || !data_store_width_matches("mov", &ops[0], &ops[1], byte_size)
                        {
                            return None;
                        }
                        saw_back_store = true;
                    }
                } else if let Ok(v) = parse_aa_int(&ops[1]) {
                    back_consts.insert(dst, v);
                } else {
                    back_consts.remove(&dst);
                    if is_mem_operand(&ops[1]) && !is_stack_mem_operand(&ops[1]) {
                        if !data_load_width_matches("mov", &ops[0], &ops[1], byte_size, false, true)
                        {
                            return None;
                        }
                        saw_back_load = true;
                    }
                }
            }
            "movzx" if ops.len() == 2 => {
                back_consts.remove(&reg_canonical(&ops[0]));
                if is_mem_operand(&ops[1]) && !is_stack_mem_operand(&ops[1]) {
                    if !data_load_width_matches("movzx", &ops[0], &ops[1], byte_size, false, false)
                    {
                        return None;
                    }
                    saw_back_load = true;
                }
            }
            "movsx" | "movsxd" if ops.len() == 2 => {
                back_consts.remove(&reg_canonical(&ops[0]));
                if is_mem_operand(&ops[1]) && !is_stack_mem_operand(&ops[1]) {
                    if !data_load_width_matches(&m, &ops[0], &ops[1], byte_size, false, true) {
                        return None;
                    }
                    saw_back_load = true;
                }
            }
            "push" | "pop" | "ret" | "nop" | "cdq" | "cqo" | "cwd" => {}
            "xor" if is_self_xor(&ops) => {
                back_consts.remove(&reg_canonical(&ops[0]));
            }
            "add" if ops.len() == 2 => {
                let a = reg_canonical(&ops[0]);
                let b = reg_canonical(&ops[1]);
                if gp_reg_width(&a).is_none() || gp_reg_width(&b).is_none() {
                    return None;
                }
                back_consts.remove(&a);
                saw_add = true;
            }
            "imul" | "mul" => {
                let mut hit = false;
                for op in &ops {
                    if parse_aa_int(op).ok() == Some(scale)
                        || back_consts.get(&reg_canonical(op)) == Some(&scale)
                    {
                        hit = true;
                    }
                }
                if !hit {
                    return None;
                }
                if ops.len() >= 2
                    && let Some(dst) = ops.first()
                {
                    back_consts.remove(&reg_canonical(dst));
                }
                matched_mul = true;
            }
            "idiv" | "div" if ops.len() == 1 => {
                // Allow remainder-preserving `idiv`/`div <scale>` in ConvertBackRoutine.
                let expected = match div_kind {
                    IntDivKind::SignedDiv => "idiv",
                    IntDivKind::UnsignedDiv => "div",
                    _ => return None,
                };
                if m != expected || saw_rem_div {
                    return None;
                }
                let reg = reg_canonical(&ops[0]);
                let width = gp_reg_width(&reg)?;
                let width_ok = match byte_size {
                    4 | 8 => width == byte_size,
                    1 | 2 => width == byte_size || width == 4,
                    _ => false,
                };
                if !width_ok || back_consts.get(&reg) != Some(&scale) {
                    return None;
                }
                saw_rem_div = true;
            }
            "shl" | "sal" if ops.len() == 2 => {
                let reg = reg_canonical(&ops[0]);
                if gp_reg_width(&reg) != Some(byte_size) {
                    return None;
                }
                let shift = parse_aa_int(&ops[1]).ok()?;
                let max_shift = ((byte_size * 8) as i64 - 1).min(30);
                if !(1..=max_shift).contains(&shift) || (1i64 << shift) != scale {
                    return None;
                }
                back_consts.remove(&reg);
                matched_mul = true;
            }
            _ => return None,
        }
    }

    if !matched_mul || !saw_back_store {
        return None;
    }
    let preserve_remainder = match (saw_back_load, saw_rem_div, saw_add) {
        (true, true, true) => true,
        (false, false, false) => false,
        _ => return None,
    };
    Some((scale, div_kind, preserve_remainder))
}

fn detect_fixed_point_float(
    convert: &[&str],
    convert_back: &[&str],
    float_consts: &BTreeMap<String, f64>,
    byte_size: usize,
) -> Option<(f64, bool, FloatRounding)> {
    let mut int_consts: BTreeMap<String, i64> = BTreeMap::new();
    let mut xmm_consts: BTreeMap<String, f64> = BTreeMap::new();
    let mut integer_backed = false;
    let mut div_scale: Option<f64> = None;
    let mut saw_conv_load = false;

    for &line in convert {
        let Some((m, ops)) = split_mnemonic_operands(line) else {
            continue;
        };
        match m.as_str() {
            "mov" if ops.len() == 2 => {
                let dst = reg_canonical(&ops[0]);
                if is_mem_operand(&ops[0]) && !is_stack_mem_operand(&ops[0]) {
                    return None;
                }
                if let Ok(v) = parse_aa_int(&ops[1]) {
                    int_consts.insert(dst, v);
                } else {
                    int_consts.remove(&dst);
                    if is_mem_operand(&ops[1]) && !is_stack_mem_operand(&ops[1]) {
                        if !data_load_width_matches("mov", &ops[0], &ops[1], byte_size, true, true)
                        {
                            return None;
                        }
                        saw_conv_load = true;
                    }
                }
            }
            "push" | "pop" | "ret" | "nop" => {}
            "xor" | "xorps" | "xorpd" if is_self_xor(&ops) => {
                let r = reg_canonical(&ops[0]);
                int_consts.remove(&r);
                xmm_consts.remove(&r);
            }
            "cvtsi2ss" | "cvtsi2sd" if ops.len() == 2 => {
                let dst = reg_canonical(&ops[0]);
                let src = reg_canonical(&ops[1]);
                if let Some(&v) = int_consts.get(&src) {
                    xmm_consts.insert(dst, v as f64);
                } else {
                    if gp_reg_width(&src) != Some(byte_size) {
                        return None;
                    }
                    xmm_consts.remove(&dst);
                    integer_backed = true;
                }
            }
            "movss" | "movsd" if ops.len() == 2 => {
                let dst = reg_canonical(&ops[0]);
                if is_mem_operand(&ops[0]) && !is_stack_mem_operand(&ops[0]) {
                    return None;
                }
                if let Some(lbl) = extract_mem_inner(&ops[1])
                    && let Some(&v) = float_consts.get(&lbl)
                {
                    xmm_consts.insert(dst, v);
                } else {
                    xmm_consts.remove(&dst);
                    if is_mem_operand(&ops[1]) && !is_stack_mem_operand(&ops[1]) {
                        if !data_load_width_matches(&m, &ops[0], &ops[1], byte_size, true, false) {
                            return None;
                        }
                        saw_conv_load = true;
                    }
                }
            }
            "divss" | "divsd" if ops.len() == 2 => {
                if div_scale.is_some() {
                    return None;
                }
                let v = xmm_consts
                    .get(&reg_canonical(&ops[1]))
                    .copied()
                    .or_else(|| {
                        extract_mem_inner(&ops[1]).and_then(|lbl| float_consts.get(&lbl).copied())
                    })?;
                div_scale = Some(v);
            }
            _ => return None,
        }
    }

    if !saw_conv_load {
        return None;
    }
    let scale = div_scale.filter(|&v| v.is_finite() && v != 0.0)?;
    let mut back_int_consts: BTreeMap<String, i64> = BTreeMap::new();
    let mut back_xmm_consts: BTreeMap<String, f64> = BTreeMap::new();
    let mut back_mul_scale: Option<f64> = None;
    let mut rounding: Option<FloatRounding> = None;
    let mut saw_back_store = false;

    for &line in convert_back {
        let Some((m, ops)) = split_mnemonic_operands(line) else {
            continue;
        };
        match m.as_str() {
            "mov" if ops.len() == 2 => {
                let dst = reg_canonical(&ops[0]);
                if is_mem_operand(&ops[0]) {
                    if !is_stack_mem_operand(&ops[0]) {
                        if parse_aa_int(&ops[1]).is_ok()
                            || !data_store_width_matches("mov", &ops[0], &ops[1], byte_size)
                        {
                            return None;
                        }
                        saw_back_store = true;
                    }
                } else if let Ok(v) = parse_aa_int(&ops[1]) {
                    back_int_consts.insert(dst, v);
                } else {
                    back_int_consts.remove(&dst);
                }
            }
            "push" | "pop" | "ret" | "nop" => {}
            "cvttss2si" | "cvttsd2si" if ops.len() == 2 => {
                if rounding.is_some() {
                    return None;
                }
                let dst = reg_canonical(&ops[0]);
                if gp_reg_width(&dst) != Some(byte_size) {
                    return None;
                }
                back_int_consts.remove(&dst);
                rounding = Some(FloatRounding::TruncTowardZero);
            }
            "cvtss2si" | "cvtsd2si" if ops.len() == 2 => {
                if rounding.is_some() {
                    return None;
                }
                let dst = reg_canonical(&ops[0]);
                if gp_reg_width(&dst) != Some(byte_size) {
                    return None;
                }
                back_int_consts.remove(&dst);
                rounding = Some(FloatRounding::RoundNearestEven);
            }
            "xor" | "xorps" | "xorpd" if is_self_xor(&ops) => {
                let r = reg_canonical(&ops[0]);
                back_int_consts.remove(&r);
                back_xmm_consts.remove(&r);
            }
            "cvtsi2ss" | "cvtsi2sd" if ops.len() == 2 => {
                let dst = reg_canonical(&ops[0]);
                if let Some(&v) = back_int_consts.get(&reg_canonical(&ops[1])) {
                    back_xmm_consts.insert(dst, v as f64);
                } else {
                    back_xmm_consts.remove(&dst);
                }
            }
            "movss" | "movsd" if ops.len() == 2 => {
                if is_mem_operand(&ops[0]) {
                    if !is_stack_mem_operand(&ops[0]) {
                        if !data_store_width_matches(&m, &ops[0], &ops[1], byte_size) {
                            return None;
                        }
                        saw_back_store = true;
                    }
                } else {
                    let dst = reg_canonical(&ops[0]);
                    if let Some(lbl) = extract_mem_inner(&ops[1])
                        && let Some(&v) = float_consts.get(&lbl)
                    {
                        back_xmm_consts.insert(dst, v);
                    } else {
                        back_xmm_consts.remove(&dst);
                    }
                }
            }
            "mulss" | "mulsd" if ops.len() == 2 => {
                if back_mul_scale.is_some() {
                    return None;
                }
                let v = back_xmm_consts
                    .get(&reg_canonical(&ops[1]))
                    .copied()
                    .or_else(|| {
                        extract_mem_inner(&ops[1]).and_then(|lbl| float_consts.get(&lbl).copied())
                    })?;
                back_mul_scale = Some(v);
            }
            _ => return None,
        }
    }

    if !saw_back_store {
        return None;
    }
    let resolved_rounding = if integer_backed {
        rounding?
    } else {
        if rounding.is_some() {
            return None;
        }
        FloatRounding::None
    };
    let mul_scale = back_mul_scale?;
    let eps = 1e-6 * scale.abs().max(1.0);
    ((mul_scale - scale).abs() <= eps).then_some((scale, integer_backed, resolved_rounding))
}

fn is_byte_swap_routine(
    insns: &[&str],
    byte_size: usize,
    uses_float: bool,
    is_convert_back: bool,
) -> bool {
    if !matches!(byte_size, 2 | 4 | 8) {
        return false;
    }
    if uses_float && !matches!(byte_size, 4 | 8) {
        return false;
    }
    let mut swap_count = 0usize;
    let mut saw_data_load = false;
    let mut saw_data_store = false;
    let mut wrote_ret = false;

    for &line in insns {
        let Some((m, ops)) = split_mnemonic_operands(line) else {
            continue;
        };
        match m.as_str() {
            "bswap" if ops.len() == 1 => {
                let reg = reg_canonical(&ops[0]);
                if is_stack_ptr_reg(&reg) {
                    return false;
                }
                let valid = match byte_size {
                    4 => gp_reg_width(&reg) == Some(4),
                    8 => gp_reg_width(&reg) == Some(8),
                    _ => false,
                };
                if !valid {
                    return false;
                }
                swap_count += 1;
                if is_return_reg(&reg, byte_size, uses_float) {
                    wrote_ret = true;
                }
            }
            "xchg" if ops.len() == 2 => {
                if byte_size != 2 {
                    return false;
                }
                let a = reg_canonical(&ops[0]);
                let b = reg_canonical(&ops[1]);
                if (a == "al" && b == "ah") || (a == "ah" && b == "al") {
                    swap_count += 1;
                    wrote_ret = true;
                } else {
                    return false;
                }
            }
            "rol" | "ror" if ops.len() == 2 => {
                if byte_size != 2 {
                    return false;
                }
                let reg = reg_canonical(&ops[0]);
                if is_stack_ptr_reg(&reg) || gp_reg_width(&reg) != Some(2) {
                    return false;
                }
                if parse_aa_int(&ops[1]).ok() == Some(8) {
                    swap_count += 1;
                    if is_return_reg(&reg, byte_size, uses_float) {
                        wrote_ret = true;
                    }
                } else {
                    return false;
                }
            }
            "mov" | "movzx" | "movd" | "movq" | "movss" | "movsd" if ops.len() == 2 => {
                if parse_aa_int(&ops[1]).is_ok() {
                    return false;
                }
                if is_mem_operand(&ops[0]) {
                    if !is_stack_mem_operand(&ops[0]) {
                        if !is_convert_back
                            || !data_store_width_matches(&m, &ops[0], &ops[1], byte_size)
                        {
                            return false;
                        }
                        saw_data_store = true;
                    }
                } else {
                    if is_mem_operand(&ops[1]) && !is_stack_mem_operand(&ops[1]) {
                        if is_convert_back
                            || !data_load_width_matches(
                                &m, &ops[0], &ops[1], byte_size, uses_float, false,
                            )
                        {
                            return false;
                        }
                        saw_data_load = true;
                    }
                    let dst = reg_canonical(&ops[0]);
                    if is_return_reg(&dst, byte_size, uses_float) {
                        wrote_ret = true;
                    }
                }
            }
            "push" | "pop" | "ret" | "nop" => {}
            _ => return false,
        }
    }
    if swap_count != 1 {
        return false;
    }
    if is_convert_back {
        saw_data_store
    } else {
        saw_data_load && wrote_ret
    }
}

fn is_identity_routine(
    insns: &[&str],
    byte_size: usize,
    uses_float: bool,
    is_convert_back: bool,
) -> bool {
    if !matches!(byte_size, 1 | 2 | 4 | 8) {
        return false;
    }
    if uses_float && !matches!(byte_size, 4 | 8) {
        return false;
    }
    let mut saw_data_load = false;
    let mut saw_data_store = false;
    let mut wrote_ret = false;

    for &line in insns {
        let Some((m, ops)) = split_mnemonic_operands(line) else {
            continue;
        };
        match m.as_str() {
            "mov" | "movzx" | "movd" | "movq" | "movss" | "movsd" if ops.len() == 2 => {
                if parse_aa_int(&ops[1]).is_ok() {
                    return false;
                }
                if is_mem_operand(&ops[0]) {
                    if !is_stack_mem_operand(&ops[0]) {
                        if !is_convert_back
                            || !data_store_width_matches(&m, &ops[0], &ops[1], byte_size)
                        {
                            return false;
                        }
                        saw_data_store = true;
                    }
                } else {
                    if is_mem_operand(&ops[1]) && !is_stack_mem_operand(&ops[1]) {
                        if is_convert_back
                            || !data_load_width_matches(
                                &m, &ops[0], &ops[1], byte_size, uses_float, false,
                            )
                        {
                            return false;
                        }
                        saw_data_load = true;
                    }
                    let dst = reg_canonical(&ops[0]);
                    if is_return_reg(&dst, byte_size, uses_float) {
                        wrote_ret = true;
                    }
                }
            }
            "push" | "pop" | "ret" | "nop" => {}
            _ => return false,
        }
    }
    if is_convert_back {
        saw_data_store
    } else {
        saw_data_load && wrote_ret
    }
}

/// Parse and statically validate a Cheat Engine Auto Assembler custom type script.
pub(super) fn parse_custom_type_aa(script: &str, bitness: u32) -> Result<ParsedCustomTypeAa> {
    ensure!(
        script.len() <= MAX_SCRIPT_BYTES,
        "Custom type Auto Assembler script exceeds 64 KiB"
    );
    let cleaned = strip_comments(script);
    let mut sections: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut allocated: BTreeSet<String> = BTreeSet::new();
    let mut declared: BTreeSet<String> = BTreeSet::new();
    let mut current: Option<String> = None;

    for raw_line in cleaned.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let upper = line.to_ascii_uppercase();
        if upper == "[ENABLE]" {
            continue;
        }
        if upper == "[DISABLE]" {
            break;
        }
        if let Some((directive, args)) = parse_directive_call(line) {
            match directive.as_str() {
                "alloc" => {
                    ensure!(
                        args.len() >= 2 && crate::compat::identifier(&args[0]),
                        "Invalid alloc directive: '{line}'"
                    );
                    let size = parse_aa_int(&args[1])?;
                    ensure!(size > 0, "Invalid alloc size in '{line}'");
                    let sym = args[0].to_ascii_lowercase();
                    allocated.insert(sym.clone());
                    declared.insert(sym);
                    continue;
                }
                "label" | "registersymbol" | "unregistersymbol" | "dealloc" => {
                    if let Some(first) = args.first()
                        && crate::compat::identifier(first)
                    {
                        declared.insert(first.to_ascii_lowercase());
                    }
                    continue;
                }
                _ => {}
            }
        }
        if let Some((label, tail)) = is_label_def(line) {
            let key = label.to_ascii_lowercase();
            // Switch sections on built-in custom type labels or any `alloc(...)` symbol,
            // while keeping undeclared internal branch sub-labels inside ConvertRoutine / ConvertBackRoutine.
            let is_top_level = matches!(
                key.as_str(),
                "typename"
                    | "bytesize"
                    | "usesfloat"
                    | "callmethod"
                    | "preferedalignment"
                    | "convertroutine"
                    | "convertbackroutine"
            ) || allocated.contains(&key);
            declared.insert(key.clone());
            if is_top_level {
                current = Some(key.clone());
                let entry = sections.entry(key).or_default();
                if !tail.is_empty() {
                    entry.push(tail.to_owned());
                }
            } else if let Some(sec) = &current {
                sections
                    .entry(sec.clone())
                    .or_default()
                    .push(line.to_owned());
            }
            continue;
        }
        if let Some(sec) = &current {
            sections
                .entry(sec.clone())
                .or_default()
                .push(line.to_owned());
        } else {
            bail!("Unexpected line before section label in custom type script: '{line}'");
        }
    }

    let type_name_lines = sections
        .get("typename")
        .context("Custom type script missing TypeName label")?;
    let mut name_bytes = parse_db_bytes(type_name_lines)?;
    while name_bytes.last() == Some(&0) {
        name_bytes.pop();
    }
    ensure!(
        !name_bytes.contains(&0),
        "Custom type TypeName contains embedded NUL"
    );
    let name = String::from_utf8(name_bytes).context("Custom type TypeName is not valid UTF-8")?;
    ensure!(
        !name.trim().is_empty() && name.len() <= 256,
        "Custom type TypeName must be 1..=256 non-blank bytes"
    );

    let byte_size_lines = sections
        .get("bytesize")
        .context("Custom type script missing ByteSize label")?;
    let raw_size = parse_scalar_section(byte_size_lines, "ByteSize")?;
    ensure!(
        (1..=16).contains(&raw_size),
        "Custom type ByteSize must be 1..=16 bytes (got {raw_size})"
    );
    let byte_size = raw_size as usize;

    let uses_float = match sections.get("usesfloat") {
        Some(lines) => parse_scalar_section(lines, "UsesFloat")? != 0,
        None => false,
    };

    let convert = sections
        .get("convertroutine")
        .context("Custom type script missing ConvertRoutine label")?;
    let convert_back = sections
        .get("convertbackroutine")
        .context("Custom type script missing ConvertBackRoutine label")?;

    let convert_insns = normalized_instructions(convert);
    let convert_back_insns = normalized_instructions(convert_back);

    let mut dummy_syms = BTreeMap::new();
    for (idx, sym) in declared.iter().enumerate() {
        dummy_syms.insert(sym.clone(), 0x20_0000 + (idx as u64) * 0x100);
    }
    validate_routine_asm("ConvertRoutine", &convert_insns, bitness, &dummy_syms)?;
    validate_routine_asm(
        "ConvertBackRoutine",
        &convert_back_insns,
        bitness,
        &dummy_syms,
    )?;

    let mut float_consts = BTreeMap::new();
    for (sec, lines) in &sections {
        if let Some(v) = parse_float_section(lines) {
            float_consts.insert(sec.clone(), v);
        }
    }

    let mode = if !uses_float
        && matches!(byte_size, 1 | 2 | 4 | 8)
        && let Some((scale, div_kind, preserve_remainder)) =
            detect_fixed_point_int(&convert_insns, &convert_back_insns, byte_size)
    {
        CustomAaMode::FixedPointInt {
            scale,
            div_kind,
            preserve_remainder,
        }
    } else if uses_float
        && matches!(byte_size, 4 | 8)
        && let Some((scale, integer_backed, rounding)) = detect_fixed_point_float(
            &convert_insns,
            &convert_back_insns,
            &float_consts,
            byte_size,
        )
    {
        CustomAaMode::FixedPointFloat {
            scale,
            integer_backed,
            rounding,
        }
    } else if matches!(byte_size, 2 | 4 | 8)
        && is_byte_swap_routine(&convert_insns, byte_size, uses_float, false)
        && is_byte_swap_routine(&convert_back_insns, byte_size, uses_float, true)
    {
        CustomAaMode::ByteSwap
    } else if matches!(byte_size, 1 | 2 | 4 | 8)
        && (!uses_float || matches!(byte_size, 4 | 8))
        && is_identity_routine(&convert_insns, byte_size, uses_float, false)
        && is_identity_routine(&convert_back_insns, byte_size, uses_float, true)
    {
        CustomAaMode::Identity
    } else {
        CustomAaMode::Unsupported
    };

    Ok(ParsedCustomTypeAa {
        name,
        byte_size,
        uses_float,
        mode,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_stellaris_x100000_fixed_point_custom_type() {
        let script = r#"
alloc(TypeName,256)
alloc(ByteSize,8)
alloc(ConvertRoutine,1024)
alloc(ConvertBackRoutine,1024)

TypeName:
db 'Stellaris Integer8 (x100000)',0

ByteSize:
dd 8

ConvertRoutine:
push rdx
push r8
mov r8, #100000
mov rax,[rcx]
xor rdx,rdx
idiv r8
pop r8
pop rdx
ret

ConvertBackRoutine:
push rax
push rcx
push rdx
push r8

mov r8, #100000
imul rcx,rcx,#100000
mov rax,[rdx]
xor rdx,rdx
idiv r8
mov rax,rdx
add rax,rcx

pop r8
pop rdx
pop rcx
mov [rdx],rax
pop rax
ret
"#;
        let parsed = parse_custom_type_aa(script, 64).unwrap();
        assert_eq!(parsed.name, "Stellaris Integer8 (x100000)");
        assert_eq!(parsed.byte_size, 8);
        assert!(!parsed.uses_float);
        assert_eq!(
            parsed.mode,
            CustomAaMode::FixedPointInt {
                scale: 100000,
                div_kind: IntDivKind::SignedDiv,
                preserve_remainder: true,
            }
        );
    }

    #[test]
    fn parses_byte_swap_identity_and_unrecognized_routines() {
        let bswap = r#"
alloc(TypeName,64)
alloc(ByteSize,4)
alloc(ConvertRoutine,64)
alloc(ConvertBackRoutine,64)
TypeName:
db '4 Byte Big Endian',0
ByteSize:
dd 4
ConvertRoutine:
mov eax,[rcx]
bswap eax
ret
ConvertBackRoutine:
mov eax,ecx
bswap eax
mov [rdx],eax
ret
"#;
        let p = parse_custom_type_aa(bswap, 64).unwrap();
        assert_eq!(p.name, "4 Byte Big Endian");
        assert_eq!(p.byte_size, 4);
        assert_eq!(p.mode, CustomAaMode::ByteSwap);

        let unrecognized = r#"
alloc(TypeName,64)
alloc(ByteSize,4)
alloc(ConvertRoutine,64)
alloc(ConvertBackRoutine,64)
TypeName:
db 'Custom XOR',0
ByteSize:
dd 4
ConvertRoutine:
mov eax,[rcx]
xor eax,12345678
ret
ConvertBackRoutine:
mov eax,ecx
xor eax,12345678
mov [rdx],eax
ret
"#;
        let p2 = parse_custom_type_aa(unrecognized, 64).unwrap();
        assert_eq!(p2.name, "Custom XOR");
        assert_eq!(p2.byte_size, 4);
        assert_eq!(p2.mode, CustomAaMode::Unsupported);
    }

    #[test]
    fn rejects_invalid_assembly_and_missing_sections() {
        assert!(parse_custom_type_aa("TypeName:\ndb 'Bad',0\n", 64).is_err());
        let bad_asm = r#"
alloc(TypeName,64)
alloc(ByteSize,4)
alloc(ConvertRoutine,64)
alloc(ConvertBackRoutine,64)
TypeName:
db 'Broken',0
ByteSize:
dd 4
ConvertRoutine:
not_a_real_opcode eax, ebx
ret
ConvertBackRoutine:
ret
"#;
        assert!(parse_custom_type_aa(bad_asm, 64).is_err());
    }

    #[test]
    fn enforces_strict_identity_byteswap_labels_rounding_and_shifts() {
        // #1a: constant-7 routine must be Unsupported (not Identity)
        let const7 = r#"
TypeName:
db 'Const7',0
ByteSize:
dd 4
ConvertRoutine:
mov eax, 7
ret
ConvertBackRoutine:
mov [rdx], ecx
ret
"#;
        assert_eq!(
            parse_custom_type_aa(const7, 64).unwrap().mode,
            CustomAaMode::Unsupported
        );

        // #1b: 32-bit rol/ror by 8 is a rotation, NOT a 4-byte swap -> Unsupported
        let rol32 = r#"
TypeName:
db 'Rol32',0
ByteSize:
dd 4
ConvertRoutine:
mov eax, [rcx]
rol eax, 8
ret
ConvertBackRoutine:
mov eax, ecx
ror eax, 8
mov [rdx], eax
ret
"#;
        assert_eq!(
            parse_custom_type_aa(rol32, 64).unwrap().mode,
            CustomAaMode::Unsupported
        );

        // #1c: valid 2-byte rol/ror and 8-byte bswap
        let swap2 = r#"
TypeName:
db 'Swap2',0
ByteSize:
dd 2
ConvertRoutine:
mov ax, [rcx]
rol ax, 8
ret
ConvertBackRoutine:
mov ax, cx
ror ax, 8
mov [rdx], ax
ret
"#;
        assert_eq!(
            parse_custom_type_aa(swap2, 64).unwrap().mode,
            CustomAaMode::ByteSwap
        );
        let swap8 = r#"
TypeName:
db 'Swap8',0
ByteSize:
dd 8
ConvertRoutine:
mov rax, [rcx]
bswap rax
ret
ConvertBackRoutine:
mov rax, rcx
bswap rax
mov [rdx], rax
ret
"#;
        assert_eq!(
            parse_custom_type_aa(swap8, 64).unwrap().mode,
            CustomAaMode::ByteSwap
        );

        // #3: sar vs shr vs cvttss2si vs cvtss2si
        let sar4 = r#"
TypeName:
db 'Sar4',0
ByteSize:
dd 4
ConvertRoutine:
mov eax, [rcx]
sar eax, 1
ret
ConvertBackRoutine:
mov eax, ecx
shl eax, 1
mov [rdx], eax
ret
"#;
        assert_eq!(
            parse_custom_type_aa(sar4, 64).unwrap().mode,
            CustomAaMode::FixedPointInt {
                scale: 2,
                div_kind: IntDivKind::SignedShift,
                preserve_remainder: false,
            }
        );
        let shr4 = r#"
TypeName:
db 'Shr4',0
ByteSize:
dd 4
ConvertRoutine:
mov eax, [rcx]
shr eax, 1
ret
ConvertBackRoutine:
mov eax, ecx
shl eax, 1
mov [rdx], eax
ret
"#;
        assert_eq!(
            parse_custom_type_aa(shr4, 64).unwrap().mode,
            CustomAaMode::FixedPointInt {
                scale: 2,
                div_kind: IntDivKind::UnsignedShift,
                preserve_remainder: false,
            }
        );
        // Width mismatch on shift register -> Unsupported
        let bad_sar_width = r#"
TypeName:
db 'BadSarWidth',0
ByteSize:
dd 4
ConvertRoutine:
mov eax, [rcx]
sar ax, 1
ret
ConvertBackRoutine:
mov eax, ecx
shl eax, 1
mov [rdx], eax
ret
"#;
        assert_eq!(
            parse_custom_type_aa(bad_sar_width, 64).unwrap().mode,
            CustomAaMode::Unsupported
        );

        // #4: internal labels (label-only, label + valid insn, label + invalid insn, label + const mov)
        let label_only = r#"
TypeName:
db 'LabelOnly',0
ByteSize:
dd 4
ConvertRoutine:
inner:
mov eax, [rcx]
ret
ConvertBackRoutine:
mov [rdx], ecx
ret
"#;
        assert_eq!(
            parse_custom_type_aa(label_only, 64).unwrap().mode,
            CustomAaMode::Identity
        );
        let label_valid_insn = r#"
TypeName:
db 'LabelValid',0
ByteSize:
dd 4
ConvertRoutine:
inner: nop
mov eax, [rcx]
ret
ConvertBackRoutine:
mov [rdx], ecx
ret
"#;
        assert_eq!(
            parse_custom_type_aa(label_valid_insn, 64).unwrap().mode,
            CustomAaMode::Identity
        );
        let label_const_mov = r#"
TypeName:
db 'LabelConst',0
ByteSize:
dd 4
ConvertRoutine:
mov eax, [rcx]
inner: mov eax, 7
ret
ConvertBackRoutine:
mov [rdx], ecx
ret
"#;
        assert_eq!(
            parse_custom_type_aa(label_const_mov, 64).unwrap().mode,
            CustomAaMode::Unsupported
        );
        let label_invalid_insn = r#"
TypeName:
db 'LabelBad',0
ByteSize:
dd 4
ConvertRoutine:
inner: totally_invalid_mnemonic eax
mov eax, [rcx]
ret
ConvertBackRoutine:
mov [rdx], ecx
ret
"#;
        assert!(parse_custom_type_aa(label_invalid_insn, 64).is_err());
    }
}
