//! Multi-pass Auto Assembler engine:
//! - Pass 1: `[ENABLE]`/`[DISABLE]` section selection, comment stripping,
//!   embedded `{$lua}` evaluation with AA string splicing, and word-boundary
//!   textual `define(NAME, REPLACEMENT)` macro substitution.
//! - Pass 2: Directive & address resolution (`aobscan`, `aobscanmodule`,
//!   `assert`, `readmem`, `reassemble`, `label`, `registersymbol`,
//!   `unregistersymbol`, `origin:`, `db`/`dw`/`dd`/`dq`, and native x86/x86-64
//!   instructions via `crate::scan::asm`).
//! - Pass 3: Atomic validation, dry-run (`check`), write-policy & overlap
//!   checks, original-byte capture, and apply with best-effort rollback.
use super::{Comments, Phase, identifier, marker, names_valid};
use crate::scan::{
    AccessError, MAX_WRITE, MemoryImage, Progress, Session, WritePolicy,
    asm::{AsmItem, assemble_block_with_labels, eval_expr},
};
use anyhow::{Context, Result, bail, ensure};
use iced_x86::{Code, Decoder, DecoderOptions, Instruction as IcedInstruction};
use std::collections::{BTreeMap, BTreeSet};

const MAX_SCRIPT_BYTES: usize = 256 * 1024;
const MAX_EXPANDED_BYTES: usize = 512 * 1024;
const MAX_LINES: usize = 8192;
const MAX_LINE_LEN: usize = 8192;
const MAX_DEFINES: usize = 256;
const MAX_DEFINE_DEPTH: usize = 16;
const MAX_PATCHES: usize = 1024;
const MAX_TOTAL_PATCH_BYTES: usize = 256 * 1024;
const MAX_READMEM_BYTES: usize = 4096;

/// One contiguous byte patch produced by the Auto Assembler engine.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AaPatch {
    pub address: u64,
    pub original: Vec<u8>,
    pub bytes: Vec<u8>,
}

/// Output of applying an Auto Assembler script.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct AaResult {
    pub patches: Vec<AaPatch>,
    pub registered: BTreeMap<String, u64>,
    pub unregistered: Vec<String>,
    /// Private activation scope, separate from the exported symbol map.
    pub symbols: BTreeMap<String, u64>,
    pub spellings: BTreeMap<String, String>,
}

/// Output of dry-running an Auto Assembler script (`autoAssembleCheck`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AaCheck {
    pub ok: bool,
    pub error: Option<String>,
    pub patches: Vec<AaPatch>,
}

/// Memory, symbol, and optional Lua evaluation backend for the AA engine.
pub trait AaBackend {
    fn bitness(&self) -> Result<u32>;
    fn check_progress(&self) -> Result<()>;
    fn module_base(&self, name: &str) -> Result<u64>;
    fn aob_scan(&mut self, module: Option<&str>, pattern: &str) -> Result<u64>;
    fn read_bytes(&self, address: u64, len: usize) -> Result<Vec<u8>>;
    fn read_available(&self, address: u64, limit: usize) -> Result<Vec<u8>>;
    fn is_writable(&self) -> bool;
    fn can_write(&self, address: u64, len: usize) -> Result<bool>;
    fn write_bytes(&mut self, address: u64, data: &[u8]) -> Result<()>;
    fn resolve_symbol(&self, name: &str) -> Option<u64>;

    /// Validate backend-specific limits for the whole plan before any mutation.
    fn validate_plan(&mut self, _plan: &AaResult) -> Result<()> {
        Ok(())
    }

    /// Compensation must not depend on the remaining user write budget.
    fn restore(&mut self, patch: &AaPatch) -> Result<()> {
        ensure!(
            self.read_bytes(patch.address, patch.bytes.len())? == patch.bytes,
            "Data changed before rollback"
        );
        self.write_bytes(patch.address, &patch.original)
    }

    /// Evaluate an embedded `{$lua}` block and optionally return AA text to
    /// splice directly into the assembly stream.
    fn eval_lua(
        &mut self,
        _source: &str,
        _phase: Phase,
        _first_line: usize,
    ) -> Result<Option<String>> {
        bail!("Embedded {{$lua}} block requires a Lua runtime")
    }
}

/// Minimal Lua string/comment state tracker so `{$asm}` or `[DISABLE]` inside
/// Lua strings or block comments never prematurely closes a `{$lua}` block.
#[derive(Default)]
struct LuaLexState {
    long_eq: Option<usize>,
}

impl LuaLexState {
    fn outside_string(&self) -> bool {
        self.long_eq.is_none()
    }

    fn feed_line(&mut self, line: &str) {
        let bytes = line.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if let Some(eq) = self.long_eq {
                if bytes[i] == b']' && matches_long_close(bytes, i, eq) {
                    self.long_eq = None;
                    i += eq + 2;
                    continue;
                }
                i += 1;
                continue;
            }
            if bytes[i] == b'-' && bytes.get(i + 1) == Some(&b'-') {
                if let Some((eq, adv)) = match_long_open(bytes, i + 2) {
                    self.long_eq = Some(eq);
                    i += 2 + adv;
                    continue;
                }
                break; // single-line comment
            }
            if matches!(bytes[i], b'\'' | b'"') {
                let quote = bytes[i];
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i = (i + 2).min(bytes.len());
                    } else if bytes[i] == quote {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                continue;
            }
            if bytes[i] == b'['
                && let Some((eq, adv)) = match_long_open(bytes, i)
            {
                self.long_eq = Some(eq);
                i += adv;
                continue;
            }
            i += 1;
        }
    }
}

fn match_long_open(bytes: &[u8], start: usize) -> Option<(usize, usize)> {
    if bytes.get(start) != Some(&b'[') {
        return None;
    }
    let mut i = start + 1;
    while bytes.get(i) == Some(&b'=') {
        i += 1;
    }
    if bytes.get(i) == Some(&b'[') {
        let eq = i - (start + 1);
        Some((eq, eq + 2))
    } else {
        None
    }
}

fn matches_long_close(bytes: &[u8], start: usize, eq: usize) -> bool {
    if bytes.get(start) != Some(&b']') {
        return false;
    }
    for k in 0..eq {
        if bytes.get(start + 1 + k) != Some(&b'=') {
            return false;
        }
    }
    bytes.get(start + 1 + eq) == Some(&b']')
}

struct PreprocessedLine {
    line: usize,
    text: String,
}

fn phase_selected(phase: Phase, enable: bool) -> bool {
    match phase {
        Phase::Shared | Phase::Table => true,
        Phase::Enable => enable,
        Phase::Disable => !enable,
    }
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn parse_define_directive(text: &str) -> Result<Option<(String, String)>> {
    let trimmed = text.trim();
    let Some(rest) = trimmed.get(6..) else {
        return Ok(None);
    };
    if !trimmed[..6].eq_ignore_ascii_case("define") {
        return Ok(None);
    }
    let rest = rest.trim_start();
    if !rest.starts_with('(') {
        return Ok(None);
    }
    let inner = rest
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .context("Malformed define(NAME, REPLACEMENT)")?;
    let (name, replacement) = inner
        .split_once(',')
        .context("define requires NAME, REPLACEMENT")?;
    let name = name.trim();
    ensure!(
        identifier(name) && !name.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid define macro name '{name}'"
    );
    Ok(Some((
        name.to_ascii_lowercase(),
        replacement.trim().to_owned(),
    )))
}

/// Word-boundary aware, quote-preserving macro expansion with bounded depth.
fn expand_defines(line: &str, defines: &BTreeMap<String, String>) -> Result<String> {
    if defines.is_empty() {
        return Ok(line.to_owned());
    }
    let mut current = line.to_owned();
    for _ in 0..MAX_DEFINE_DEPTH {
        let mut next = String::with_capacity(current.len());
        let bytes = current.as_bytes();
        let mut i = 0usize;
        let mut changed = false;
        while i < bytes.len() {
            if matches!(bytes[i], b'\'' | b'"') {
                let quote = bytes[i];
                let start = i;
                i += 1;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                }
                next.push_str(&current[start..i]);
                continue;
            }
            if is_ident_byte(bytes[i]) {
                let start = i;
                while i < bytes.len() && (is_ident_byte(bytes[i]) || bytes[i] == b'.') {
                    i += 1;
                }
                let token = &current[start..i];
                let key = token.to_ascii_lowercase();
                if let Some(replacement) = defines.get(&key) {
                    next.push_str(replacement);
                    changed = true;
                } else {
                    next.push_str(token);
                }
                ensure!(
                    next.len() <= MAX_LINE_LEN,
                    "Expanded AA line exceeds {MAX_LINE_LEN} bytes"
                );
                continue;
            }
            let ch = current[i..].chars().next().unwrap();
            next.push(ch);
            i += ch.len_utf8();
        }
        if !changed {
            return Ok(next);
        }
        current = next;
    }
    bail!("Macro expansion depth exceeded (possible define cycle)")
}

fn push_aa_lines(
    source: &str,
    line_num: usize,
    defines: &mut BTreeMap<String, String>,
    out: &mut Vec<PreprocessedLine>,
    expanded_bytes: &mut usize,
) -> Result<()> {
    let mut comments = Comments::default();
    let mut cleaned = String::new();
    for raw in source.lines() {
        let raw = raw.trim_start_matches('\u{feff}').trim();
        comments.strip(raw, &mut cleaned);
        let text = cleaned.trim();
        if text.is_empty() {
            continue;
        }
        if let Some((name, replacement)) = parse_define_directive(text)? {
            ensure!(
                defines.len() < MAX_DEFINES || defines.contains_key(&name),
                "Too many define() macros (max {MAX_DEFINES})"
            );
            defines.insert(name, replacement);
            continue;
        }
        let expanded = expand_defines(text, defines)?;
        *expanded_bytes = expanded_bytes.saturating_add(expanded.len() + 1);
        ensure!(
            *expanded_bytes <= MAX_EXPANDED_BYTES,
            "Expanded Auto Assembler script exceeds {MAX_EXPANDED_BYTES} bytes"
        );
        ensure!(
            out.len() < MAX_LINES,
            "Auto Assembler script exceeds {MAX_LINES} lines"
        );
        out.push(PreprocessedLine {
            line: line_num,
            text: expanded,
        });
    }
    ensure!(
        comments.end.is_none(),
        "Unterminated block comment in Auto Assembler output"
    );
    Ok(())
}

/// Pass 1: select `[ENABLE]`/`[DISABLE]` sections, evaluate `{$lua}` blocks
/// and splice returned AA strings, and expand `define(NAME, REPLACEMENT)`.
fn pass1_preprocess(
    script: &str,
    enable: bool,
    backend: &mut dyn AaBackend,
) -> Result<Vec<PreprocessedLine>> {
    ensure!(
        script.len() <= MAX_SCRIPT_BYTES,
        "Auto Assembler script exceeds {MAX_SCRIPT_BYTES} bytes"
    );
    let mut lines_out = Vec::new();
    let mut defines = BTreeMap::new();
    let mut expanded_bytes = 0usize;
    let mut phase = Phase::Shared;
    let mut shared_lua = false;
    let mut comments = Comments::default();
    let mut code = String::new();
    let mut lua_block: Option<(usize, usize, Phase)> = None;
    let mut lua_lex = LuaLexState::default();
    let mut offset = 0usize;

    for (index, raw_slice) in script.split_inclusive('\n').enumerate() {
        backend.check_progress()?;
        let start = offset;
        offset += raw_slice.len();
        let line_no = index + 1;
        let raw = raw_slice.trim_start_matches('\u{feff}').trim();

        let text = if let Some((from, first_line, block_phase)) = lua_block {
            if !lua_lex.outside_string()
                || !["{$asm}", "{$lua}", "[enable]", "[disable]"]
                    .iter()
                    .any(|m| marker(raw, m))
            {
                lua_lex.feed_line(raw);
                continue;
            }
            let body = &script[from..start];
            lua_block = None;
            lua_lex = LuaLexState::default();
            if phase_selected(block_phase, enable)
                && !body.trim().is_empty()
                && let Some(returned) = backend.eval_lua(body, block_phase, first_line)?
                && !returned.trim().is_empty()
            {
                push_aa_lines(
                    &returned,
                    first_line,
                    &mut defines,
                    &mut lines_out,
                    &mut expanded_bytes,
                )?;
            }
            raw
        } else {
            comments.strip(raw, &mut code);
            code.trim()
        };

        if marker(text, "{$asm}") {
            lua_block = None;
            if phase == Phase::Shared {
                shared_lua = false;
            }
            continue;
        }
        if marker(text, "{$lua}") {
            if phase == Phase::Shared {
                shared_lua = true;
            }
            lua_block = Some((offset, line_no + 1, phase));
            lua_lex = LuaLexState::default();
            continue;
        }
        if marker(text, "[enable]") {
            phase = Phase::Enable;
            if shared_lua {
                lua_block = Some((offset, line_no + 1, phase));
                lua_lex = LuaLexState::default();
            }
            continue;
        }
        if marker(text, "[disable]") {
            phase = Phase::Disable;
            if shared_lua {
                lua_block = Some((offset, line_no + 1, phase));
                lua_lex = LuaLexState::default();
            }
            continue;
        }
        if text.is_empty() || !phase_selected(phase, enable) {
            continue;
        }
        if let Some((name, replacement)) = parse_define_directive(text)? {
            ensure!(
                defines.len() < MAX_DEFINES || defines.contains_key(&name),
                "Too many define() macros (max {MAX_DEFINES})"
            );
            defines.insert(name, replacement);
            continue;
        }
        let expanded = expand_defines(text, &defines)?;
        expanded_bytes = expanded_bytes.saturating_add(expanded.len() + 1);
        ensure!(
            expanded_bytes <= MAX_EXPANDED_BYTES,
            "Expanded Auto Assembler script exceeds {MAX_EXPANDED_BYTES} bytes"
        );
        ensure!(
            lines_out.len() < MAX_LINES,
            "Auto Assembler script exceeds {MAX_LINES} lines"
        );
        lines_out.push(PreprocessedLine {
            line: line_no,
            text: expanded,
        });
    }

    if let Some((from, first_line, block_phase)) = lua_block {
        ensure!(
            lua_lex.outside_string(),
            "Unterminated string or comment inside {{$lua}} block"
        );
        let body = &script[from..];
        if phase_selected(block_phase, enable)
            && !body.trim().is_empty()
            && let Some(returned) = backend.eval_lua(body, block_phase, first_line)?
            && !returned.trim().is_empty()
        {
            push_aa_lines(
                &returned,
                first_line,
                &mut defines,
                &mut lines_out,
                &mut expanded_bytes,
            )?;
        }
    }
    ensure!(
        comments.end.is_none(),
        "Unterminated block comment in Auto Assembler script"
    );
    Ok(lines_out)
}

fn split_fields(args: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut quoted = false;
    for (i, b) in args.bytes().enumerate() {
        match b {
            b'"' => quoted = !quoted,
            b',' if !quoted => {
                out.push(args[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(args[start..].trim());
    out
}

fn split_directive(text: &str) -> Option<(&str, &str)> {
    let open = text.find('(')?;
    let op = text[..open].trim();
    if op.is_empty() || !op.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return None;
    }
    let args = text[open..].strip_prefix('(')?.strip_suffix(')')?;
    Some((op, args.trim()))
}

fn split_origin_line(text: &str) -> Option<(&str, &str)> {
    let mut in_single = false;
    let mut in_double = false;
    let mut colon = None;
    for (i, b) in text.bytes().enumerate() {
        match b {
            b'\'' if !in_double => in_single = !in_single,
            b'"' if !in_single => in_double = !in_double,
            b':' if !in_single && !in_double => {
                colon = Some(i);
                break;
            }
            _ => {}
        }
    }
    let colon = colon?;
    let prefix = text[..colon].trim();
    if prefix.is_empty() || prefix.contains([',', '[', ']', '\'']) {
        return None;
    }
    // Reject instruction prefixes like `mov eax, fs:` (already filtered by `,`)
    // or two adjacent words without `+`/`-` (e.g. `push fs:`).
    let unquoted_words = prefix.split('"').enumerate().any(|(idx, seg)| {
        idx % 2 == 0
            && seg
                .split(['+', '-'])
                .any(|part| part.split_ascii_whitespace().count() > 1)
    });
    if unquoted_words {
        return None;
    }
    Some((prefix, text[colon + 1..].trim()))
}

fn resolve_address_expr(
    expr: &str,
    local_symbols: &BTreeMap<String, u64>,
    backend: &dyn AaBackend,
) -> Result<u64> {
    let trimmed = expr.trim();
    ensure!(!trimmed.is_empty(), "Empty address expression");
    let mut acc: i128 = 0;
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
            ensure!(i < bytes.len(), "Trailing operator in address '{expr}'");
            let start = i;
            let quoted = bytes[i] == b'"';
            if quoted {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += 1;
                }
                ensure!(i < bytes.len(), "Unclosed quoted module in '{expr}'");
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
            let val: u64 = if quoted {
                let mod_name = &atom[1..atom.len() - 1];
                backend.module_base(mod_name)?
            } else if atom.starts_with(['#', '$'])
                || atom.starts_with("0x")
                || atom.starts_with("0X")
                || atom.as_bytes()[0].is_ascii_digit()
            {
                let (v, _) = eval_expr(atom, local_symbols, None)?;
                v as u64
            } else {
                let lower = atom.to_ascii_lowercase();
                if let Some(&v) = local_symbols.get(&lower) {
                    v
                } else if let Some(v) = backend.resolve_symbol(&lower) {
                    v
                } else if let Ok(base) = backend.module_base(atom) {
                    base
                } else if let Ok((v, _)) = eval_expr(atom, local_symbols, None) {
                    v as u64
                } else {
                    bail!("Unknown symbol or module '{atom}' in '{expr}'");
                }
            };
            acc = acc
                .checked_add(sign * (val as i128))
                .context("Address overflow")?;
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
                _ => bail!("Unexpected token in address '{expr}'"),
            }
        }
    }
    ensure!(!expect_term, "Incomplete address expression '{expr}'");
    ensure!(
        acc > 0 && acc <= u64::MAX as i128,
        "Invalid resolved address {acc:#x}"
    );
    Ok(acc as u64)
}

fn tokenize_data_args(rest: &str) -> Result<Vec<String>> {
    let mut tokens = Vec::new();
    let bytes = rest.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if matches!(bytes[i], b'\'' | b'"') {
            let quote = bytes[i];
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            ensure!(
                i < bytes.len(),
                "Unterminated string literal in data directive"
            );
            i += 1;
            tokens.push(rest[start..i].to_owned());
        } else {
            let start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b',' {
                i += 1;
            }
            tokens.push(rest[start..i].to_owned());
        }
    }
    ensure!(!tokens.is_empty(), "Missing data operands");
    Ok(tokens)
}

fn emit_data_line(width: usize, rest: &str, items: &mut Vec<AsmItem>) -> Result<()> {
    let tokens = tokenize_data_args(rest)?;
    for tok in tokens {
        if (tok.starts_with('\'') && tok.ends_with('\''))
            || (tok.starts_with('"') && tok.ends_with('"'))
        {
            ensure!(
                width == 1,
                "Quoted string literals are only supported in 'db'"
            );
            let inner = &tok[1..tok.len() - 1];
            items.push(AsmItem::Bytes(inner.as_bytes().to_vec()));
            continue;
        }
        let lower = tok.to_ascii_lowercase();
        if width == 4
            && let Some(num) = lower.strip_prefix("(float)")
        {
            let v: f32 = num
                .parse()
                .with_context(|| format!("Invalid float literal '{tok}'"))?;
            ensure!(v.is_finite(), "Non-finite float literal '{tok}'");
            items.push(AsmItem::Bytes(v.to_le_bytes().to_vec()));
            continue;
        }
        if width == 8
            && let Some(num) = lower.strip_prefix("(double)")
        {
            let v: f64 = num
                .parse()
                .with_context(|| format!("Invalid double literal '{tok}'"))?;
            ensure!(v.is_finite(), "Non-finite double literal '{tok}'");
            items.push(AsmItem::Bytes(v.to_le_bytes().to_vec()));
            continue;
        }
        if width == 4
            && let Some(num) = lower.strip_prefix("(int)")
        {
            let v: i32 = num
                .parse()
                .with_context(|| format!("Invalid int literal '{tok}'"))?;
            items.push(AsmItem::Bytes(v.to_le_bytes().to_vec()));
            continue;
        }
        items.push(AsmItem::DataExpr { width, expr: tok });
    }
    Ok(())
}

struct AssertCheck {
    address: u64,
    expected: Vec<(u8, u8)>,
    line: usize,
}

struct OriginBlock {
    address: u64,
    items: Vec<AsmItem>,
}

fn compile_plan(script: &str, enable: bool, backend: &mut dyn AaBackend) -> Result<AaResult> {
    let bitness = backend.bitness()?;
    let lines = pass1_preprocess(script, enable, backend)?;

    let mut spellings = BTreeMap::new();
    let mut local_symbols: BTreeMap<String, u64> = BTreeMap::new();
    let mut declared_labels: BTreeSet<String> = BTreeSet::new();
    let mut pending_registers: Vec<String> = Vec::new();
    let mut unregistered: Vec<String> = Vec::new();
    let mut asserts: Vec<AssertCheck> = Vec::new();
    let mut blocks: Vec<OriginBlock> = Vec::new();

    for entry in lines {
        backend.check_progress()?;
        let line_no = entry.line;
        let mut text = entry.text.as_str().trim();

        // Handle optional `origin:` or `label:` prefix (possibly with a statement after `:`).
        if let Some((prefix, rest)) = split_origin_line(text) {
            let prefix_lower = prefix.to_ascii_lowercase();
            if declared_labels.contains(&prefix_lower) {
                let current = blocks.last_mut().with_context(|| {
                    format!("Line {line_no}: label '{prefix}' placed outside an origin block")
                })?;
                current.items.push(AsmItem::Label(prefix_lower));
            } else {
                let addr =
                    resolve_address_expr(prefix, &local_symbols, backend).with_context(|| {
                        format!("Line {line_no}: failed to resolve origin '{prefix}'")
                    })?;
                blocks.push(OriginBlock {
                    address: addr,
                    items: Vec::new(),
                });
            }
            text = rest;
            if text.is_empty() {
                continue;
            }
        }

        // Directives with parentheses: `op(args)`
        if let Some((op, args)) = split_directive(text) {
            match op.to_ascii_lowercase().as_str() {
                "alloc" | "globalalloc" => {
                    bail!(
                        "Line {line_no}: alloc requires remote memory allocation (planned in Step 8)"
                    );
                }
                "dealloc" => {
                    bail!(
                        "Line {line_no}: dealloc requires remote memory allocation (planned in Step 8)"
                    );
                }
                "aobscan" => {
                    let parts = split_fields(args);
                    ensure!(
                        parts.len() == 2 && identifier(parts[0]) && !parts[1].is_empty(),
                        "Line {line_no}: aobscan expects (name, pattern)"
                    );
                    let addr = backend
                        .aob_scan(None, parts[1])
                        .with_context(|| format!("Line {line_no}: aobscan '{}'", parts[0]))?;
                    spellings.insert(parts[0].to_ascii_lowercase(), parts[0].to_owned());
                    local_symbols.insert(parts[0].to_ascii_lowercase(), addr);
                    continue;
                }
                "aobscanmodule" => {
                    let parts = split_fields(args);
                    ensure!(
                        parts.len() == 3
                            && identifier(parts[0])
                            && !parts[1].is_empty()
                            && !parts[2].is_empty(),
                        "Line {line_no}: aobscanmodule expects (name, module, pattern)"
                    );
                    let module = parts[1].trim_matches('"');
                    let addr = backend
                        .aob_scan(Some(module), parts[2])
                        .with_context(|| format!("Line {line_no}: aobscanmodule '{}'", parts[0]))?;
                    spellings.insert(parts[0].to_ascii_lowercase(), parts[0].to_owned());
                    local_symbols.insert(parts[0].to_ascii_lowercase(), addr);
                    continue;
                }
                "assert" => {
                    let parts = split_fields(args);
                    ensure!(
                        parts.len() == 2,
                        "Line {line_no}: assert expects (address, bytes)"
                    );
                    let addr = resolve_address_expr(parts[0], &local_symbols, backend)
                        .with_context(|| format!("Line {line_no}: assert address"))?;
                    let pat = crate::scan::offline::pattern(parts[1])
                        .with_context(|| format!("Line {line_no}: assert byte pattern"))?;
                    asserts.push(AssertCheck {
                        address: addr,
                        expected: pat,
                        line: line_no,
                    });
                    continue;
                }
                "readmem" => {
                    let parts = split_fields(args);
                    ensure!(
                        parts.len() == 2,
                        "Line {line_no}: readmem expects (address, size)"
                    );
                    let current = blocks.last_mut().with_context(|| {
                        format!("Line {line_no}: readmem requires an active origin block")
                    })?;
                    let addr = resolve_address_expr(parts[0], &local_symbols, backend)
                        .with_context(|| format!("Line {line_no}: readmem address"))?;
                    let (size_value, _) = eval_expr(parts[1], &local_symbols, None)
                        .with_context(|| format!("Line {line_no}: readmem size"))?;
                    ensure!(
                        (1..=MAX_READMEM_BYTES as i128).contains(&size_value),
                        "Line {line_no}: readmem size must be 1..={MAX_READMEM_BYTES}"
                    );
                    let bytes = backend
                        .read_bytes(addr, size_value as usize)
                        .with_context(|| format!("Line {line_no}: readmem at {addr:X}"))?;
                    current.items.push(AsmItem::Bytes(bytes));
                    continue;
                }
                "reassemble" => {
                    ensure!(
                        !args.is_empty(),
                        "Line {line_no}: reassemble expects (address)"
                    );
                    let current = blocks.last_mut().with_context(|| {
                        format!("Line {line_no}: reassemble requires an active origin block")
                    })?;
                    let addr = resolve_address_expr(args, &local_symbols, backend)
                        .with_context(|| format!("Line {line_no}: reassemble address"))?;
                    let raw = backend
                        .read_available(addr, 15)
                        .with_context(|| format!("Line {line_no}: reassemble read at {addr:X}"))?;
                    ensure!(
                        !raw.is_empty(),
                        "Line {line_no}: no instruction bytes at {addr:X}"
                    );
                    let mut decoder = Decoder::with_ip(bitness, &raw, addr, DecoderOptions::NONE);
                    let mut decoded = IcedInstruction::default();
                    decoder.decode_out(&mut decoded);
                    ensure!(
                        decoded.code() != Code::INVALID,
                        "Line {line_no}: invalid instruction at {addr:X} for reassemble"
                    );
                    current.items.push(AsmItem::RawInstruction(decoded));
                    continue;
                }
                "label" => {
                    ensure!(
                        identifier(args),
                        "Line {line_no}: invalid label name '{args}'"
                    );
                    let key = args.to_ascii_lowercase();
                    spellings.insert(key.clone(), args.to_owned());
                    ensure!(
                        declared_labels.insert(key),
                        "Line {line_no}: duplicate label '{args}'"
                    );
                    continue;
                }
                "registersymbol" => {
                    ensure!(
                        names_valid(args),
                        "Line {line_no}: invalid symbol names in registersymbol({args})"
                    );
                    for tok in args.split(',').flat_map(str::split_ascii_whitespace) {
                        pending_registers.push(tok.to_owned());
                    }
                    continue;
                }
                "unregistersymbol" => {
                    if args == "*" {
                        unregistered.push("*".to_owned());
                    } else {
                        ensure!(
                            names_valid(args),
                            "Line {line_no}: invalid symbol names in unregistersymbol({args})"
                        );
                        for tok in args.split(',').flat_map(str::split_ascii_whitespace) {
                            unregistered.push(tok.to_ascii_lowercase());
                        }
                    }
                    continue;
                }
                _ => bail!("Line {line_no}: unsupported Auto Assembler directive '{op}'"),
            }
        }

        // Data directives (`db`/`dw`/`dd`/`dq`) or native x86/x86-64 instructions.
        let current = blocks.last_mut().with_context(|| {
            format!("Line {line_no}: instruction or data requires an origin address (e.g. addr:)")
        })?;
        let end = text
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(text.len());
        let head = &text[..end];
        let tail = text[end..].trim();
        let data_width = match head.to_ascii_lowercase().as_str() {
            "db" => Some(1),
            "dw" => Some(2),
            "dd" => Some(4),
            "dq" => Some(8),
            _ => None,
        };
        if let Some(width) = data_width {
            emit_data_line(width, tail, &mut current.items)
                .with_context(|| format!("Line {line_no}: {head}"))?;
        } else {
            current.items.push(AsmItem::Instruction(text.to_owned()));
        }
    }

    // Pass 3a: Validate label uniqueness across all blocks and assemble every
    // origin block using a bounded outer relaxation loop so mutual cross-block
    // forward jumps (`cave` <-> `returnhere`) converge in any block order.
    let mut placed_labels: BTreeMap<String, u64> = BTreeMap::new();
    for block in &blocks {
        for item in &block.items {
            if let AsmItem::Label(name) = item {
                let key = name.to_ascii_lowercase();
                ensure!(
                    placed_labels.insert(key, block.address).is_none(),
                    "Duplicate label '{name}' placed in multiple locations"
                );
            }
        }
    }

    let mut known_symbols = local_symbols.clone();
    for (name, &origin_addr) in &placed_labels {
        known_symbols.insert(name.clone(), origin_addr);
    }
    for block in &blocks {
        populate_external_symbols(&block.items, &mut known_symbols, backend);
    }

    const MAX_OUTER_RELAX: usize = 16;
    let mut assembled_blocks: Vec<(u64, Vec<u8>)> = Vec::new();
    let mut prev_labels = placed_labels.clone();

    for outer in 0..MAX_OUTER_RELAX {
        backend.check_progress()?;
        let mut next_labels: BTreeMap<String, u64> = BTreeMap::new();
        let mut pass_blocks: Vec<(u64, Vec<u8>)> = Vec::new();
        for block in &blocks {
            backend.check_progress()?;
            if block.items.is_empty() {
                continue;
            }
            let (bytes, labels) =
                assemble_block_with_labels(block.address, &block.items, bitness, &known_symbols)?;
            for (name, addr) in labels {
                known_symbols.insert(name.clone(), addr);
                next_labels.insert(name, addr);
            }
            if !bytes.is_empty() {
                pass_blocks.push((block.address, bytes));
            }
        }
        if placed_labels.is_empty() || (outer > 0 && next_labels == prev_labels) {
            for (name, addr) in next_labels {
                known_symbols.insert(name.clone(), addr);
                local_symbols.insert(name, addr);
            }
            assembled_blocks = pass_blocks;
            break;
        }
        prev_labels = next_labels;
        if outer + 1 == MAX_OUTER_RELAX {
            bail!("Cross-block label layout did not converge within {MAX_OUTER_RELAX} passes");
        }
    }

    let mut total_bytes = 0usize;
    ensure!(
        assembled_blocks.len() <= MAX_PATCHES,
        "Too many Auto Assembler patches (max {MAX_PATCHES})"
    );
    for (addr, bytes) in &assembled_blocks {
        ensure!(
            bytes.len() <= MAX_WRITE,
            "Patch at {addr:X} exceeds maximum write size ({MAX_WRITE} bytes)"
        );
        total_bytes = total_bytes.saturating_add(bytes.len());
        ensure!(
            total_bytes <= MAX_TOTAL_PATCH_BYTES,
            "Total Auto Assembler patch size exceeds {MAX_TOTAL_PATCH_BYTES} bytes"
        );
    }

    // Pass 3b: Verify all `assert(...)` directives before any write.
    for AssertCheck {
        address: addr,
        expected,
        line: line_no,
    } in asserts
    {
        backend.check_progress()?;
        let actual = backend
            .read_bytes(addr, expected.len())
            .with_context(|| format!("Line {line_no}: assert read failed at {addr:X}"))?;
        if let Some(off) = expected
            .iter()
            .zip(&actual)
            .position(|(&(val, mask), &byte)| (byte & mask) != val)
        {
            bail!(
                "Line {line_no}: assert mismatch at {addr:X} + {off} (found {:02X})",
                actual[off]
            );
        }
    }

    // Pass 3c: Check non-overlapping patch spans.
    let mut spans: BTreeMap<u64, u64> = BTreeMap::new();
    for (addr, bytes) in &assembled_blocks {
        let end = addr
            .checked_add(bytes.len() as u64)
            .context("Patch address overflow")?;
        if let Some((&prev_start, &prev_end)) = spans.range(..end).next_back()
            && prev_end > *addr
        {
            bail!("Overlapping patch spans at {addr:X}..{end:X} and {prev_start:X}..{prev_end:X}");
        }
        spans.insert(*addr, end);
    }

    // Pass 3d: Capture original bytes for every patch.
    let mut patches = Vec::with_capacity(assembled_blocks.len());
    for (addr, bytes) in assembled_blocks {
        backend.check_progress()?;
        let original = backend
            .read_bytes(addr, bytes.len())
            .with_context(|| format!("Cannot read original bytes at {addr:X}"))?;
        patches.push(AaPatch {
            address: addr,
            original,
            bytes,
        });
    }

    // Pass 3e: Resolve registered symbols.
    let mut registered = BTreeMap::new();
    for original in pending_registers {
        let name = original.to_ascii_lowercase();
        spellings.insert(name.clone(), original);
        let addr = known_symbols
            .get(&name)
            .copied()
            .or_else(|| backend.resolve_symbol(&name))
            .with_context(|| format!("registersymbol: unknown symbol '{name}'"))?;
        registered.insert(name, addr);
    }

    let plan = AaResult {
        patches,
        registered,
        unregistered,
        symbols: local_symbols,
        spellings,
    };
    backend.validate_plan(&plan)?;
    Ok(plan)
}

fn populate_external_symbols(
    items: &[AsmItem],
    known: &mut BTreeMap<String, u64>,
    backend: &dyn AaBackend,
) {
    let mut inspect = |text: &str| {
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'"' {
                let start = i + 1;
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += 1;
                }
                let name = &text[start..i];
                let key = name.to_ascii_lowercase();
                if !known.contains_key(&key)
                    && let Ok(base) = backend.module_base(name)
                {
                    known.insert(key, base);
                }
                if i < bytes.len() {
                    i += 1;
                }
                continue;
            }
            if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
                let start = i;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.'))
                {
                    i += 1;
                }
                let tok = &text[start..i];
                let key = tok.to_ascii_lowercase();
                if let std::collections::btree_map::Entry::Vacant(slot) = known.entry(key) {
                    if let Some(addr) = backend.resolve_symbol(slot.key()) {
                        slot.insert(addr);
                    } else if tok.contains('.')
                        && let Ok(base) = backend.module_base(tok)
                    {
                        slot.insert(base);
                    }
                }
                continue;
            }
            i += 1;
        }
    };
    for item in items {
        match item {
            AsmItem::Instruction(s) => inspect(s),
            AsmItem::DataExpr { expr, .. } => inspect(expr),
            _ => {}
        }
    }
}

/// Dry-run an Auto Assembler script with ZERO writes.
pub fn check_aa_script(backend: &mut dyn AaBackend, script: &str, enable: bool) -> AaCheck {
    match compile_plan(script, enable, backend) {
        Ok(plan) => {
            if backend.is_writable() {
                for p in &plan.patches {
                    match backend.can_write(p.address, p.bytes.len()) {
                        Ok(true) => {}
                        Ok(false) => {
                            return AaCheck {
                                ok: false,
                                error: Some(AccessError::Missing(p.address).to_string()),
                                patches: Vec::new(),
                            };
                        }
                        Err(err) => {
                            return AaCheck {
                                ok: false,
                                error: Some(format!("{err:#}")),
                                patches: Vec::new(),
                            };
                        }
                    }
                }
            }
            AaCheck {
                ok: true,
                error: None,
                patches: plan.patches,
            }
        }
        Err(err) => AaCheck {
            ok: false,
            error: Some(format!("{err:#}")),
            patches: Vec::new(),
        },
    }
}

/// Preflight the complete batch, then apply sequentially. A partial write or
/// a failed restore is terminal. A live target may change between operations.
pub fn run_aa_script(backend: &mut dyn AaBackend, script: &str, enable: bool) -> Result<AaResult> {
    let plan = compile_plan(script, enable, backend)?;
    if !plan.patches.is_empty() {
        ensure!(backend.is_writable(), AccessError::ReadOnly);
        for p in &plan.patches {
            backend.check_progress()?;
            ensure!(
                backend.can_write(p.address, p.bytes.len())?,
                AccessError::Missing(p.address)
            );
        }
        backend.check_progress()?;
        for (applied, p) in plan.patches.iter().enumerate() {
            let write = backend
                .check_progress()
                .and_then(|_| backend.write_bytes(p.address, &p.bytes));
            if let Err(err) = write {
                let is_partial = matches!(
                    err.downcast_ref::<AccessError>(),
                    Some(AccessError::PartialWrite { .. })
                ) || err.chain().any(|c| {
                    matches!(
                        c.downcast_ref::<AccessError>(),
                        Some(AccessError::PartialWrite { .. })
                    )
                });
                if !is_partial {
                    let mut failures = Vec::new();
                    for prev in plan.patches[..applied].iter().rev() {
                        if let Err(cause) = backend.restore(prev) {
                            failures.push((prev, cause));
                        }
                    }
                    if let Some((first, _)) = failures.first() {
                        let details = failures
                            .iter()
                            .map(|(p, e)| {
                                format!("{:X} ({} bytes): {e:#}", p.address, p.bytes.len())
                            })
                            .collect::<Vec<_>>()
                            .join(", ");
                        let uncertain = failures.iter().map(|(p, _)| p.bytes.len()).sum();
                        let total = plan.patches.iter().map(|p| p.bytes.len()).sum();
                        return Err(anyhow::anyhow!(
                            "Rollback incomplete at {details}. Original failure: {err:#}"
                        )
                        .context(AccessError::PartialWrite {
                            address: first.address,
                            written: uncertain,
                            total,
                        }));
                    }
                }
                return Err(err);
            }
        }
    }
    Ok(plan)
}

pub(crate) fn validate_image_sizes(plan: &AaResult) -> Result<()> {
    for p in &plan.patches {
        MemoryImage::validate_replace_len(p.bytes.len())?;
    }
    Ok(())
}

// --- Built-in MemoryImage & Session backend adapters ---

struct ImageBackend<'a> {
    image: &'a MemoryImage,
    symbols: &'a BTreeMap<String, u64>,
    progress: Progress,
}

impl AaBackend for ImageBackend<'_> {
    fn bitness(&self) -> Result<u32> {
        Ok((self.image.pointer_width() * 8) as u32)
    }
    fn check_progress(&self) -> Result<()> {
        self.progress.check()
    }
    fn module_base(&self, name: &str) -> Result<u64> {
        Ok(self.image.module(name)?.base)
    }
    fn aob_scan(&mut self, module: Option<&str>, pattern: &str) -> Result<u64> {
        let found = match module {
            Some(m) => self
                .image
                .aob_scan_module_unique(m, pattern, "", &self.progress)?,
            None => self
                .image
                .aob_scan_unique(pattern, 0..u64::MAX, "", &self.progress)?,
        };
        found.context("AOB pattern not found or ambiguous")
    }
    fn read_bytes(&self, address: u64, len: usize) -> Result<Vec<u8>> {
        self.image
            .bytes(address, len)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| AccessError::Missing(address).into())
    }
    fn read_available(&self, address: u64, limit: usize) -> Result<Vec<u8>> {
        let slice = self
            .image
            .available(address)
            .ok_or(AccessError::Missing(address))?;
        Ok(slice[..slice.len().min(limit)].to_vec())
    }
    fn is_writable(&self) -> bool {
        false
    }
    fn can_write(&self, address: u64, len: usize) -> Result<bool> {
        Ok(self.image.bytes(address, len).is_some())
    }
    fn validate_plan(&mut self, plan: &AaResult) -> Result<()> {
        validate_image_sizes(plan)
    }
    fn write_bytes(&mut self, _address: u64, _data: &[u8]) -> Result<()> {
        Err(AccessError::ReadOnly.into())
    }
    fn resolve_symbol(&self, name: &str) -> Option<u64> {
        self.symbols.get(&name.to_ascii_lowercase()).copied()
    }
}

struct ImageMutBackend<'a> {
    image: &'a mut MemoryImage,
    symbols: &'a BTreeMap<String, u64>,
    progress: &'a Progress,
}

impl AaBackend for ImageMutBackend<'_> {
    fn bitness(&self) -> Result<u32> {
        Ok((self.image.pointer_width() * 8) as u32)
    }
    fn check_progress(&self) -> Result<()> {
        self.progress.check()
    }
    fn module_base(&self, name: &str) -> Result<u64> {
        Ok(self.image.module(name)?.base)
    }
    fn aob_scan(&mut self, module: Option<&str>, pattern: &str) -> Result<u64> {
        let found = match module {
            Some(m) => self
                .image
                .aob_scan_module_unique(m, pattern, "", self.progress)?,
            None => self
                .image
                .aob_scan_unique(pattern, 0..u64::MAX, "", self.progress)?,
        };
        found.context("AOB pattern not found or ambiguous")
    }
    fn read_bytes(&self, address: u64, len: usize) -> Result<Vec<u8>> {
        self.image
            .bytes(address, len)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| AccessError::Missing(address).into())
    }
    fn read_available(&self, address: u64, limit: usize) -> Result<Vec<u8>> {
        let slice = self
            .image
            .available(address)
            .ok_or(AccessError::Missing(address))?;
        Ok(slice[..slice.len().min(limit)].to_vec())
    }
    fn is_writable(&self) -> bool {
        true
    }
    fn can_write(&self, address: u64, len: usize) -> Result<bool> {
        Ok(self.image.bytes(address, len).is_some())
    }
    fn validate_plan(&mut self, plan: &AaResult) -> Result<()> {
        validate_image_sizes(plan)
    }
    fn write_bytes(&mut self, address: u64, data: &[u8]) -> Result<()> {
        self.image.replace(address, data)
    }
    fn resolve_symbol(&self, name: &str) -> Option<u64> {
        self.symbols.get(&name.to_ascii_lowercase()).copied()
    }
}

/// Validate both static record phases before table initializers run. Disable
/// assertions must see the simulated enable bytes and private labels.
pub(crate) fn validate_image_record(
    image: &MemoryImage,
    source: &str,
    progress: &Progress,
) -> Result<()> {
    progress.check()?;
    let mut scratch = image.clone();
    let mut symbols = BTreeMap::new();
    let enabled = run_aa_script(
        &mut ImageMutBackend {
            image: &mut scratch,
            symbols: &symbols,
            progress,
        },
        source,
        true,
    )?;
    symbols.extend(enabled.registered);
    symbols.extend(enabled.symbols);
    compile_plan(
        source,
        false,
        &mut ImageMutBackend {
            image: &mut scratch,
            symbols: &symbols,
            progress,
        },
    )?;
    Ok(())
}

struct SessionBackend<'a> {
    session: &'a Session,
    policy: WritePolicy,
    symbols: &'a BTreeMap<String, u64>,
    progress: Progress,
    budget: crate::scan::LiveBudget,
}

impl AaBackend for SessionBackend<'_> {
    fn bitness(&self) -> Result<u32> {
        Ok((self.session.pointer_width()? * 8) as u32)
    }
    fn check_progress(&self) -> Result<()> {
        self.progress.check()
    }
    fn module_base(&self, name: &str) -> Result<u64> {
        Ok(self.session.module(name)?.base)
    }
    fn aob_scan(&mut self, module: Option<&str>, pattern: &str) -> Result<u64> {
        self.budget.charge_run()?;
        let found = match module {
            Some(m) => self
                .session
                .aob_scan_module_unique(m, pattern, "", &self.progress)?,
            None => self
                .session
                .aob_scan_unique(pattern, 0..u64::MAX, "", &self.progress)?,
        };
        found.context("AOB pattern not found or ambiguous")
    }
    fn read_bytes(&self, address: u64, len: usize) -> Result<Vec<u8>> {
        self.session.read_bytes(address, len)
    }
    fn read_available(&self, address: u64, limit: usize) -> Result<Vec<u8>> {
        self.session.instruction_bytes(address, limit)
    }
    fn is_writable(&self) -> bool {
        self.session.is_writable()
    }
    fn can_write(&self, address: u64, len: usize) -> Result<bool> {
        self.session
            .can_write_span_with_policy(address, len, self.policy)
    }
    fn write_bytes(&mut self, address: u64, data: &[u8]) -> Result<()> {
        self.session
            .write_bytes_with_policy(address, data, self.policy)
    }
    fn resolve_symbol(&self, name: &str) -> Option<u64> {
        self.symbols.get(&name.to_ascii_lowercase()).copied()
    }
}

/// Dry-run an Auto Assembler script against an offline [`MemoryImage`].
pub fn check_aa_script_image(
    image: &MemoryImage,
    script: &str,
    enable: bool,
    symbols: &BTreeMap<String, u64>,
) -> AaCheck {
    let mut backend = ImageBackend {
        image,
        symbols,
        progress: Progress::default(),
    };
    check_aa_script(&mut backend, script, enable)
}

/// Apply an Auto Assembler script to a mutable [`MemoryImage`] and update `symbols`.
pub fn run_aa_script_image(
    image: &mut MemoryImage,
    script: &str,
    enable: bool,
    symbols: &mut BTreeMap<String, u64>,
) -> Result<AaResult> {
    let snapshot_syms: BTreeMap<String, u64> = symbols
        .iter()
        .map(|(k, &v)| (k.to_ascii_lowercase(), v))
        .collect();
    let result = {
        let mut backend = ImageMutBackend {
            image,
            symbols: &snapshot_syms,
            progress: &Progress::default(),
        };
        run_aa_script(&mut backend, script, enable)?
    };
    apply_symbol_updates(symbols, &result, script);
    Ok(result)
}

/// Dry-run an Auto Assembler script against a live [`Session`] (zero writes).
pub fn check_aa_script_session(
    session: &Session,
    script: &str,
    enable: bool,
    policy: WritePolicy,
    symbols: &BTreeMap<String, u64>,
) -> AaCheck {
    let mut backend = SessionBackend {
        session,
        policy,
        symbols,
        progress: Progress::default(),
        budget: crate::scan::LiveBudget::default(),
    };
    check_aa_script(&mut backend, script, enable)
}

/// Apply an Auto Assembler script against a live writable [`Session`].
pub fn run_aa_script_session(
    session: &Session,
    script: &str,
    enable: bool,
    policy: WritePolicy,
    symbols: &mut BTreeMap<String, u64>,
) -> Result<AaResult> {
    let snapshot_syms: BTreeMap<String, u64> = symbols
        .iter()
        .map(|(k, &v)| (k.to_ascii_lowercase(), v))
        .collect();
    let result = {
        let mut backend = SessionBackend {
            session,
            policy,
            symbols: &snapshot_syms,
            progress: Progress::default(),
            budget: crate::scan::LiveBudget::default(),
        };
        run_aa_script(&mut backend, script, enable)?
    };
    apply_symbol_updates(symbols, &result, script);
    Ok(result)
}

fn apply_symbol_updates(symbols: &mut BTreeMap<String, u64>, result: &AaResult, script: &str) {
    // A caller can share the map between scripts. A wildcard only owns the
    // names declared by this script, never the entire map.
    let mut removed: BTreeSet<_> = result.unregistered.iter().cloned().collect();
    if removed.remove("*") {
        let mut budget = super::MAX_NAMES;
        let inventory = super::Script::analyze(script, &mut budget, 0, &mut Default::default());
        removed.extend(inventory.exports.into_keys());
    }
    if !removed.is_empty() || !result.registered.is_empty() {
        symbols.retain(|name, _| {
            let key = name.to_ascii_lowercase();
            !removed.contains(&key) && !result.registered.contains_key(&key)
        });
        symbols.extend(result.registered.clone());
    }
}
