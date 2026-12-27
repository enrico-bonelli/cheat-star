//! Compares the original instructions a table remembers with a game, and finds
//! where they moved in another version. Reads text and memory only: no script
//! and no Lua ever runs here.
//!
//! A script that writes to a fixed address usually also says what was there:
//! `[DISABLE]` puts it back, `assert` checks it, and the comments of Cheat
//! Engine's templates list the code around it.
mod pointers;
use super::{
    AaBackend, Comments, Phase,
    engine::{
        emit_data_line, pass1_preprocess, resolve_address_expr, split_directive, split_fields,
        split_origin_line,
    },
    marker,
};
use crate::{
    Entry, Table,
    scan::{Session, asm::AsmItem, assemble_block},
};
use anyhow::{Context, Result, bail, ensure};
use iced_x86::{
    Decoder, DecoderOptions, Formatter, Instruction, IntelFormatter, Mnemonic, OpKind, Register,
};
pub use pointers::ValueRepair;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::Path,
};

/// Known original bytes on each side of an address that help to find it.
const CONTEXT: u64 = 96;
/// Two places this close together usually moved by the same distance.
const NEARBY: u64 = 0x10000;
/// Places in the same function or the one beside it.
const CLOSE: u64 = 0x1000;
const MAX_CANDIDATES: usize = 4096;
const MAX_IMAGE: usize = 1 << 30;

/// The program a table is compared with.
pub trait Program {
    fn bitness(&self) -> Result<u32>;
    /// Name, base and size of each module.
    fn modules(&self) -> Result<Vec<(String, u64, u64)>>;
    /// Code as the program has it without the scripts that are active now.
    fn read(&self, address: u64, len: usize) -> Result<Vec<u8>>;
    /// Readable memory in ascending order, and whether it is writable. Empty
    /// for a program that does not run.
    fn data(&self) -> Result<Vec<(Range<u64>, bool)>> {
        Ok(Vec::new())
    }
    /// Code ranges of a module without a PE header.
    fn mapped_code(&self, _module: Range<u64>) -> Result<Vec<Range<u64>>> {
        bail!("Expected a Windows program")
    }
    fn check_progress(&self) -> Result<()> {
        Ok(())
    }
}

impl Program for Session {
    fn bitness(&self) -> Result<u32> {
        Ok((self.pointer_width()? * 8) as u32)
    }
    fn modules(&self) -> Result<Vec<(String, u64, u64)>> {
        let list = Session::modules(self)?;
        Ok(list.into_iter().map(|m| (m.name, m.base, m.size)).collect())
    }
    fn read(&self, address: u64, len: usize) -> Result<Vec<u8>> {
        let mut bytes = self.read_bytes(address, len)?;
        for (at, original) in self.hook_originals() {
            for (at, byte) in (at..).zip(original) {
                if let Some(slot) = at
                    .checked_sub(address)
                    .and_then(|i| bytes.get_mut(i as usize))
                {
                    *slot = byte;
                }
            }
        }
        Ok(bytes)
    }
    fn data(&self) -> Result<Vec<(Range<u64>, bool)>> {
        let regions = self.readable_regions()?;
        let writable = |r: &crate::scan::Region| r.permissions.contains('w');
        Ok(regions
            .into_iter()
            .map(|r| (r.span.clone(), writable(&r)))
            .collect())
    }
    fn mapped_code(&self, module: Range<u64>) -> Result<Vec<Range<u64>>> {
        self.code_ranges(module)
    }
}

/// A Windows program or library on disk, laid out as in memory.
pub struct ProgramFile {
    name: String,
    base: u64,
    bitness: u32,
    image: Vec<u8>,
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let raw = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(raw.try_into().ok()?))
}

struct Section {
    span: Range<usize>,
    file: Range<usize>,
    code: bool,
}

/// Preferred base, bitness, image size and sections.
fn pe_header(bytes: &[u8]) -> Option<(u64, u32, usize, Vec<Section>)> {
    let pe = u32_at(bytes, 0x3C)? as usize;
    if !bytes.starts_with(b"MZ") || u32_at(bytes, pe)? != 0x4550 {
        return None;
    }
    let optional = pe + 24;
    let count = (u32_at(bytes, pe + 4)? >> 16) as usize;
    let table = optional + (u32_at(bytes, pe + 20)? & 0xFFFF) as usize;
    let (base, bitness) = match u32_at(bytes, optional)? & 0xFFFF {
        0x10B => (u64::from(u32_at(bytes, optional + 28)?), 32),
        0x20B => {
            let low = u64::from(u32_at(bytes, optional + 24)?);
            (low | u64::from(u32_at(bytes, optional + 28)?) << 32, 64)
        }
        _ => return None,
    };
    let size = u32_at(bytes, optional + 56)? as usize;
    let sections = (0..count.min(96))
        .map(|i| {
            let field = |n: usize| u32_at(bytes, table + i * 40 + n).map(|v| v as usize);
            let (virtual_size, start) = (field(8)?, field(12)?);
            let (raw_size, raw) = (field(16)?, field(20)?);
            let len = if virtual_size == 0 {
                raw_size
            } else {
                virtual_size
            };
            Some(Section {
                span: start..start.checked_add(len)?,
                file: raw..raw.checked_add(raw_size.min(len))?,
                code: field(36)? & 0x2000_0000 != 0,
            })
        })
        .collect::<Option<_>>()?;
    Some((base, bitness, size, sections))
}

impl ProgramFile {
    pub fn open(path: &Path) -> Result<Self> {
        let name = path
            .file_name()
            .context("Expected a file name")?
            .to_string_lossy()
            .into_owned();
        let size = std::fs::metadata(path)?.len();
        ensure!(size <= MAX_IMAGE as u64, "The program exceeds 1 GiB");
        Self::parse(name, &std::fs::read(path)?)
    }

    fn parse(name: String, file: &[u8]) -> Result<Self> {
        let (base, bitness, size, sections) =
            pe_header(file).context("Expected a Windows program or DLL")?;
        ensure!(size <= MAX_IMAGE, "The program exceeds 1 GiB");
        let mut image = vec![0; size];
        let header = file.len().min(0x1000).min(size);
        image[..header].copy_from_slice(&file[..header]);
        for section in sections {
            let from = file.get(section.file).unwrap_or_default();
            if let Some(to) = image.get_mut(section.span.start..) {
                let len = from.len().min(to.len());
                to[..len].copy_from_slice(&from[..len]);
            }
        }
        Ok(Self {
            name,
            base,
            bitness,
            image,
        })
    }
}

impl Program for ProgramFile {
    fn bitness(&self) -> Result<u32> {
        Ok(self.bitness)
    }
    fn modules(&self) -> Result<Vec<(String, u64, u64)>> {
        Ok(vec![(
            self.name.clone(),
            self.base,
            self.image.len() as u64,
        )])
    }
    fn read(&self, address: u64, len: usize) -> Result<Vec<u8>> {
        let at = address.checked_sub(self.base).context("Missing address")? as usize;
        let end = at.checked_add(len).context("Address overflow")?;
        Ok(self.image.get(at..end).context("Missing address")?.to_vec())
    }
}

struct Module {
    name: String,
    span: Range<u64>,
    code: Vec<Range<u64>>,
}

/// Modules of the program, with addresses resolved the way scripts do it.
struct Layout<'a> {
    program: &'a dyn Program,
    bitness: u32,
    modules: Vec<Module>,
}

impl<'a> Layout<'a> {
    fn new(program: &'a dyn Program) -> Result<Self> {
        let modules = program
            .modules()?
            .into_iter()
            .filter(|&(_, _, size)| size > 0)
            .map(|(name, base, size)| Module {
                name,
                span: base..base.saturating_add(size),
                code: Vec::new(),
            })
            .collect();
        Ok(Self {
            program,
            bitness: program.bitness()?,
            modules,
        })
    }

    /// Find the code of the modules that `texts` can refer to.
    fn load_code<'t>(&mut self, texts: impl Iterator<Item = &'t str> + Clone) -> Result<()> {
        for module in &mut self.modules {
            self.program.check_progress()?;
            let name = module.name.to_ascii_lowercase();
            // Bare addresses carry no name. Only 32-bit programs load where
            // they ask to, so only there do tables use them.
            let bare = self.bitness == 32;
            if !bare && !texts.clone().any(|t| t.contains(&name)) {
                continue;
            }
            let base = module.span.start;
            let len = (module.span.end - base).min(0x1000) as usize;
            let header = self.program.read(base, len).unwrap_or_default();
            module.code = match pe_header(&header) {
                Some((_, _, _, sections)) => sections
                    .into_iter()
                    .filter(|s| s.code)
                    .map(|s| {
                        let at = |n: usize| (base + n as u64).min(module.span.end);
                        at(s.span.start)..at(s.span.end)
                    })
                    .collect(),
                None => self
                    .program
                    .mapped_code(module.span.clone())
                    .unwrap_or_default(),
            };
        }
        Ok(())
    }

    fn module_at(&self, address: u64) -> Option<&Module> {
        self.modules.iter().find(|m| m.span.contains(&address))
    }

    fn is_code(&self, address: u64) -> bool {
        self.module_at(address)
            .is_some_and(|m| m.code.iter().any(|r| r.contains(&address)))
    }

    /// The address as tables write it.
    fn name(&self, address: u64) -> String {
        match self.module_at(address) {
            Some(m) => format!("{}+{:X}", m.name, address - m.span.start),
            None => format!("{address:X}"),
        }
    }
}

/// Resolves addresses for the script reader and refuses everything else.
struct Reader<'a>(&'a Layout<'a>);

impl AaBackend for Reader<'_> {
    fn bitness(&self) -> Result<u32> {
        Ok(self.0.bitness)
    }
    fn check_progress(&self) -> Result<()> {
        self.0.program.check_progress()
    }
    fn module_base(&self, name: &str) -> Result<u64> {
        let module = self
            .0
            .modules
            .iter()
            .find(|m| m.name.eq_ignore_ascii_case(name.trim()));
        Ok(module.context("Unknown module")?.span.start)
    }
    fn aob_scan(&mut self, _: Option<&str>, _: &str) -> Result<u64> {
        bail!("Not available while reading a script")
    }
    fn read_bytes(&self, _: u64, _: usize) -> Result<Vec<u8>> {
        bail!("Not available while reading a script")
    }
    fn read_available(&self, _: u64, _: usize) -> Result<Vec<u8>> {
        bail!("Not available while reading a script")
    }
    fn is_writable(&self) -> bool {
        false
    }
    fn can_write(&self, _: u64, _: usize) -> Result<bool> {
        Ok(false)
    }
    fn write_bytes(&mut self, _: u64, _: &[u8]) -> Result<()> {
        bail!("Not available while reading a script")
    }
    fn resolve_symbol(&self, _: &str) -> Option<u64> {
        None
    }
    /// Lua is skipped: what it would add to the script stays unknown.
    fn eval_lua(&mut self, _: &str, _: Phase, _: usize) -> Result<Option<String>> {
        Ok(None)
    }
}

/// A byte and the bits of it that are known.
type Masked = (u8, u8);

/// Original code that a script expects at a fixed address.
struct Expected {
    address: u64,
    bytes: Vec<Masked>,
    /// Assembled from text: other encodings of the same instructions also fit.
    assembled: bool,
}

/// What a script expects in the program before it is enabled.
fn expected(script: &str, layout: &Layout) -> Vec<Expected> {
    let mut found = Vec::new();
    for enable in [true, false] {
        let mut reader = Reader(layout);
        let Ok(lines) = pass1_preprocess(script, enable, &mut reader) else {
            continue;
        };
        let none = BTreeMap::new();
        let mut blocks: Vec<(u64, Vec<AsmItem>)> = Vec::new();
        let mut open = false;
        for line in &lines {
            let mut text = line.text.trim();
            if let Some((prefix, rest)) = split_origin_line(text) {
                // Labels and symbols found by scans do not resolve here.
                open = false;
                if let Ok(address) = resolve_address_expr(prefix, &none, &reader) {
                    blocks.push((address, Vec::new()));
                    open = true;
                }
                text = rest;
                if text.is_empty() {
                    continue;
                }
            }
            if let Some((op, args)) = split_directive(text) {
                if op.eq_ignore_ascii_case("assert") {
                    // In `[DISABLE]` it describes the code already changed.
                    if !enable {
                        continue;
                    }
                    let parts = split_fields(args);
                    if let [address, bytes] = parts[..]
                        && let Ok(address) = resolve_address_expr(address, &none, &reader)
                        && let Ok(bytes) = crate::scan::offline::pattern(bytes)
                    {
                        found.push(Expected {
                            address,
                            bytes,
                            assembled: false,
                        });
                    }
                } else if matches!(
                    op.to_ascii_lowercase().as_str(),
                    "readmem" | "reassemble" | "luacall"
                ) {
                    open = false;
                }
                continue;
            }
            // Only `[DISABLE]` writes what was there before.
            if enable || !open {
                continue;
            }
            let Some((_, items)) = blocks.last_mut() else {
                continue;
            };
            let (head, tail) = text
                .split_once(|c: char| c.is_ascii_whitespace())
                .unwrap_or((text, ""));
            let width = match head.to_ascii_lowercase().as_str() {
                "db" => 1,
                "dw" => 2,
                "dd" => 4,
                "dq" => 8,
                _ => {
                    items.push(AsmItem::Instruction(text.to_owned()));
                    continue;
                }
            };
            open = emit_data_line(width, tail.trim(), items).is_ok();
        }
        for (address, mut items) in blocks {
            // Keep the part before the first line that needs a symbol.
            while !items.is_empty() {
                if let Ok(bytes) = assemble_block(address, &items, layout.bitness, &none) {
                    found.push(Expected {
                        address,
                        assembled: items.iter().any(|i| matches!(i, AsmItem::Instruction(_))),
                        bytes: bytes.into_iter().map(|b| (b, 0xFF)).collect(),
                    });
                    break;
                }
                items.pop();
            }
        }
    }
    found.retain(|e| layout.is_code(e.address));
    found
}

fn fits(bytes: &[u8], wanted: &[Masked]) -> bool {
    bytes.len() >= wanted.len() && wanted.iter().zip(bytes).all(|(&(v, m), &b)| b & m == v & m)
}

fn decode(bitness: u32, bytes: &[u8], ip: u64) -> impl Iterator<Item = Instruction> + '_ {
    let mut decoder = Decoder::with_ip(bitness, bytes, ip, DecoderOptions::NONE);
    std::iter::from_fn(move || {
        let next = decoder.can_decode().then(|| decoder.decode())?;
        (!next.is_invalid()).then_some(next)
    })
}

/// Whether two instructions do the same, in whatever encoding.
fn same(wanted: &Instruction, found: &Instruction) -> bool {
    let immediate = |kind| {
        matches!(
            kind,
            OpKind::Immediate8
                | OpKind::Immediate8_2nd
                | OpKind::Immediate16
                | OpKind::Immediate32
                | OpKind::Immediate64
                | OpKind::Immediate8to16
                | OpKind::Immediate8to32
                | OpKind::Immediate8to64
                | OpKind::Immediate32to64
        )
    };
    wanted.mnemonic() == found.mnemonic()
        && wanted.op_count() == found.op_count()
        && (0..wanted.op_count()).all(|i| {
            let (a, b) = (wanted.op_kind(i), found.op_kind(i));
            if immediate(a) && immediate(b) {
                let (va, vb) = (wanted.immediate(i), found.immediate(i));
                if matches!(a, OpKind::Immediate64) || matches!(b, OpKind::Immediate64) {
                    va == vb
                } else {
                    // Old assemblers read `add [esi+1C],FF` as -1.
                    va as u32 == vb as u32 || va < 0x100 && vb as i64 == i64::from(va as u8 as i8)
                }
            } else if a == OpKind::Register {
                b == a && wanted.op_register(i) == found.op_register(i)
            } else if a == OpKind::Memory {
                b == a
                    && wanted.memory_base() == found.memory_base()
                    && wanted.memory_index() == found.memory_index()
                    && wanted.memory_index_scale() == found.memory_index_scale()
                    && wanted.memory_displacement64() == found.memory_displacement64()
                    && wanted.memory_segment() == found.memory_segment()
                    && wanted.memory_size() == found.memory_size()
            } else {
                b == a && wanted.near_branch_target() == found.near_branch_target()
            }
        })
}

impl Expected {
    fn values(&self) -> Vec<u8> {
        self.bytes.iter().map(|&(v, _)| v).collect()
    }

    fn holds(&self, bitness: u32, memory: &[u8]) -> bool {
        if fits(memory, &self.bytes) {
            return true;
        }
        if !self.assembled {
            return false;
        }
        let values = self.values();
        let mut found = decode(bitness, memory, self.address);
        let mut len = 0;
        for wanted in decode(bitness, &values, self.address) {
            if !found.next().is_some_and(|next| same(&wanted, &next)) {
                return false;
            }
            len += wanted.len();
        }
        len == values.len()
    }
}

/// Code that differs from what a script was written for.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Mismatch {
    pub address: String,
    pub expected: String,
    pub found: String,
}

fn listing(bitness: u32, bytes: &[Masked], ip: u64) -> String {
    let values: Vec<u8> = bytes.iter().map(|&(v, _)| v).collect();
    let mut formatter = IntelFormatter::new();
    let mut out = String::new();
    let mut len = 0;
    if bytes.iter().all(|&(_, m)| m == 0xFF) {
        for insn in decode(bitness, &values, ip).take(4) {
            if !out.is_empty() {
                out.push_str("; ");
            }
            formatter.format(&insn, &mut out);
            len += insn.len();
        }
    }
    if len == 0 {
        let byte = |&(v, m): &Masked| match m {
            0xFF => format!("{v:02X}"),
            0 => "??".into(),
            0xF0 => format!("{:X}?", v >> 4),
            _ => format!("?{:X}", v & 15),
        };
        return bytes.iter().map(byte).collect::<Vec<_>>().join(" ");
    }
    out
}

fn mismatches(script: &str, layout: &Layout) -> Vec<Mismatch> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for want in expected(script, layout) {
        // Room for a longer encoding of the same instructions.
        let memory = [want.bytes.len() + 16, want.bytes.len()]
            .into_iter()
            .find_map(|len| layout.program.read(want.address, len).ok())
            .unwrap_or_default();
        if want.holds(layout.bitness, &memory) || !seen.insert(want.address) {
            continue;
        }
        let len = want.bytes.len().min(memory.len());
        let found: Vec<Masked> = memory[..len].iter().map(|&b| (b, 0xFF)).collect();
        out.push(Mismatch {
            address: layout.name(want.address),
            expected: listing(layout.bitness, &want.bytes, want.address),
            found: listing(layout.bitness, &found, want.address),
        });
    }
    out
}

/// Compares scripts with the code of a program before they are enabled.
pub struct VersionCheck<'a>(Layout<'a>);

impl<'a> VersionCheck<'a> {
    /// Prepare to check any of `scripts`.
    pub fn new<'t>(
        program: &'a dyn Program,
        scripts: impl Iterator<Item = &'t str>,
    ) -> Result<Self> {
        let texts: Vec<String> = scripts.map(str::to_ascii_lowercase).collect();
        let mut layout = Layout::new(program)?;
        layout.load_code(texts.iter().map(String::as_str))?;
        Ok(Self(layout))
    }

    /// Compare the code at the fixed addresses of `script` with what the script
    /// says was there. An empty list means that nothing contradicts it.
    pub fn mismatches(&self, script: &str) -> Vec<Mismatch> {
        mismatches(script, &self.0)
    }
}

/// A fixed address written in a script.
struct Mention {
    /// The hexadecimal digits that say where it is.
    digits: Range<usize>,
    /// Zero for a bare address.
    base: u64,
    address: u64,
    /// Only a hint about where to allocate.
    near: bool,
}

impl Mention {
    /// The digits for another address, in the style of the old ones.
    fn digits_for(&self, script: &str, address: u64) -> String {
        let value = address.saturating_sub(self.base);
        let old = &script[self.digits.clone()];
        let width = old.len();
        if old.bytes().any(|b| b.is_ascii_lowercase()) {
            format!("{value:0width$x}")
        } else {
            format!("{value:0width$X}")
        }
    }
}

fn lua_long_open(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
    if bytes.get(i) != Some(&b'[') {
        return None;
    }
    let mut eq = 0usize;
    while bytes.get(i + 1 + eq) == Some(&b'=') {
        eq += 1;
    }
    (bytes.get(i + 1 + eq) == Some(&b'[')).then_some((eq, eq + 2))
}

fn lua_long_close(bytes: &[u8], i: usize, eq: usize) -> bool {
    bytes.get(i) == Some(&b']')
        && (0..eq).all(|k| bytes.get(i + 1 + k) == Some(&b'='))
        && bytes.get(i + 1 + eq) == Some(&b']')
}

/// Parts of `script` that are not comments, with whether each span is in Lua.
fn code_spans(script: &str) -> Vec<(Range<usize>, bool)> {
    let mut spans = Vec::new();
    let mut comments = Comments::default();
    let (mut lua, mut lua_comment_eq, mut at) = (false, None::<usize>, 0usize);
    for line in script.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let text = line.trim();
        if comments.end.is_none() && lua_comment_eq.is_none() {
            if marker(text, "{$lua}") {
                lua = true;
                continue;
            } else if marker(text, "{$asm}") {
                lua = false;
                continue;
            }
        }
        if lua {
            let bytes = line.as_bytes();
            let mut i = 0usize;
            let mut seg_start = 0usize;
            let mut quote: Option<u8> = None;
            let mut escape = false;
            while i < bytes.len() {
                if let Some(eq) = lua_comment_eq {
                    if lua_long_close(bytes, i, eq) {
                        lua_comment_eq = None;
                        i += eq + 2;
                        seg_start = i;
                    } else {
                        i += 1;
                    }
                    continue;
                }
                let b = bytes[i];
                if let Some(q) = quote {
                    if escape {
                        escape = false;
                    } else if b == b'\\' {
                        escape = true;
                    } else if b == q {
                        quote = None;
                    }
                    i += 1;
                    continue;
                }
                if b == b'\'' || b == b'"' {
                    quote = Some(b);
                    i += 1;
                } else if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
                    if i > seg_start {
                        spans.push((start + seg_start..start + i, true));
                    }
                    if let Some((eq, len)) = lua_long_open(bytes, i + 2) {
                        lua_comment_eq = Some(eq);
                        i += 2 + len;
                        seg_start = i;
                    } else {
                        seg_start = bytes.len();
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            if lua_comment_eq.is_none() && seg_start < bytes.len() {
                spans.push((start + seg_start..start + bytes.len(), true));
            }
            continue;
        }
        let mut rest = start;
        while rest < at {
            let tail = &script[rest..at];
            if let Some(end) = comments.end {
                let Some(n) = tail.find(end) else { break };
                comments.end = None;
                rest += n + end.len();
                continue;
            }
            let trimmed = tail.trim_start();
            let leading = tail.len() - trimmed.len();
            if rest == start
                && trimmed
                    .get(..7)
                    .is_some_and(|w| w.eq_ignore_ascii_case("luacall"))
            {
                let after = &trimmed[7..];
                let ws = after.len() - after.trim_start().len();
                let open = rest + leading + 7 + ws;
                if script.as_bytes().get(open) == Some(&b'(') {
                    let bytes = script.as_bytes();
                    let mut i = open;
                    let mut depth = 0usize;
                    let mut quote: Option<u8> = None;
                    let mut escape = false;
                    let mut end_call = at;
                    while i < at {
                        let b = bytes[i];
                        if let Some(q) = quote {
                            if escape {
                                escape = false;
                            } else if b == b'\\' {
                                escape = true;
                            } else if b == q {
                                quote = None;
                            }
                            i += 1;
                            continue;
                        }
                        match b {
                            b'\'' | b'"' => quote = Some(b),
                            b'(' => depth += 1,
                            b')' => {
                                depth -= 1;
                                if depth == 0 {
                                    end_call = i + 1;
                                    break;
                                }
                            }
                            _ => {}
                        }
                        i += 1;
                    }
                    spans.push((rest..end_call, true));
                    rest = end_call;
                    continue;
                }
            }
            let bytes = tail.as_bytes();
            let mut i = 0usize;
            let mut quote: Option<u8> = None;
            let mut escape = false;
            let mut hit: Option<(usize, usize, Option<&'static str>)> = None;
            while i < bytes.len() {
                let b = bytes[i];
                if let Some(q) = quote {
                    if escape {
                        escape = false;
                    } else if b == b'\\' {
                        escape = true;
                    } else if b == q {
                        quote = None;
                    }
                    i += 1;
                    continue;
                }
                if b == b'\'' || b == b'"' {
                    quote = Some(b);
                    i += 1;
                } else if b == b';' {
                    hit = Some((i, 1, None));
                    break;
                } else if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
                    hit = Some((i, 2, None));
                    break;
                } else if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    hit = Some((i, 2, Some("*/")));
                    break;
                } else if b == b'{' && bytes.get(i + 1) != Some(&b'$') {
                    hit = Some((i, 1, Some("}")));
                    break;
                } else {
                    i += 1;
                }
            }
            let Some((n, len, close)) = hit else {
                spans.push((rest..at, false));
                break;
            };
            spans.push((rest..rest + n, false));
            if close.is_none() {
                break;
            }
            comments.end = close;
            rest += n + len;
        }
    }
    spans
}

/// Byte offset within `text` after which tokens are raw AOB/assert patterns
/// rather than addresses (so bare hex sequences are not mistaken for addresses).
fn bare_address_limit(text: &str) -> Option<usize> {
    let trimmed = text.trim_start();
    let offset = text.len() - trimmed.len();
    let head = trimmed
        .split_once(|c: char| c.is_ascii_whitespace())
        .map_or(trimmed, |(h, _)| h);
    if matches!(
        head.to_ascii_lowercase().as_str(),
        "db" | "dw" | "dd" | "dq"
    ) {
        return Some(offset);
    }
    let (op, _) = split_directive(trimmed)?;
    let commas = match op.to_ascii_lowercase().as_str() {
        "assert" | "aobscan" => 1,
        "aobscanmodule" => 2,
        "aobscanregion" => 3,
        _ => return None,
    };
    let open = trimmed.find('(')?;
    let mut seen = 0usize;
    for (idx, b) in trimmed[open + 1..].bytes().enumerate() {
        if b == b',' {
            seen += 1;
            if seen == commas {
                return Some(offset + open + 1 + idx);
            }
        }
    }
    None
}

fn mentions(script: &str, layout: &Layout) -> Vec<Mention> {
    let word = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.');
    let mut out = Vec::new();
    for (span, in_lua) in code_spans(script) {
        let text = &script[span.clone()];
        let bytes = text.as_bytes();
        let near = !in_lua
            && split_directive(text.trim()).is_some_and(|(op, _)| {
                op.eq_ignore_ascii_case("alloc") || op.eq_ignore_ascii_case("globalalloc")
            });
        let bare_limit = if in_lua {
            Some(0)
        } else {
            bare_address_limit(text)
        };
        let mut i = 0;
        while i < bytes.len() {
            if !word(bytes[i]) {
                i += 1;
                continue;
            }
            let start = i;
            while i < bytes.len() && word(bytes[i]) {
                i += 1;
            }
            let mut digits = start..i;
            if text[digits.clone()].to_ascii_lowercase().starts_with("0x") {
                digits.start += 2;
            }
            let raw = &text[digits.clone()];
            if raw.is_empty() || raw.len() > 16 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let Ok(value) = u64::from_str_radix(raw, 16) else {
                continue;
            };
            let before = text[..start].trim_end_matches(['$', ' ', '\t']);
            let base = if let Some(left) = before.strip_suffix('+') {
                let left = left.trim_end();
                let name = match left.strip_suffix('"') {
                    Some(quoted) => quoted.rsplit('"').next().unwrap_or_default(),
                    None => {
                        let from = left
                            .bytes()
                            .rposition(|b| !word(b) && b != b'-')
                            .map_or(0, |n| n + 1);
                        left.get(from..).unwrap_or_default()
                    }
                };
                match layout
                    .modules
                    .iter()
                    .find(|m| m.name.eq_ignore_ascii_case(name))
                {
                    Some(module) => module.span.start,
                    None => continue,
                }
            } else if bare_limit.is_none_or(|limit| start < limit)
                && raw.len() >= 6
                && !before.ends_with(['-', '#'])
                && layout.module_at(value).is_some()
            {
                0
            } else {
                continue;
            };
            out.push(Mention {
                digits: span.start + digits.start..span.start + digits.end,
                base,
                address: base.saturating_add(value),
                near,
            });
        }
    }
    out
}

/// Everything the table remembers about the program it was made for.
#[derive(Default)]
struct Memory {
    bytes: BTreeMap<u64, u8>,
    /// Addresses where an instruction starts.
    starts: BTreeSet<u64>,
}

impl Memory {
    fn add(&mut self, address: u64, bytes: &[u8]) {
        for (at, &byte) in (address..).zip(bytes) {
            self.bytes.entry(at).or_insert(byte);
        }
    }

    /// Read the listings that Cheat Engine's templates put into comments:
    /// `game.exe+1234: 8B 0D 10 20 30 40  - mov ecx,[game.exe+302010]`.
    fn read_listings(&mut self, script: &str, layout: &Layout) {
        for line in script.lines() {
            let Some((place, rest)) = line.trim().split_once(": ") else {
                continue;
            };
            let Some((bytes, _)) = rest.split_once(" - ") else {
                continue;
            };
            let place = place.trim_start_matches('/').trim();
            let Ok(address) = resolve_address_expr(place, &BTreeMap::new(), &Reader(layout)) else {
                continue;
            };
            let bytes: Option<Vec<u8>> = bytes
                .split_ascii_whitespace()
                .map(|b| (b.len() == 2).then(|| u8::from_str_radix(b, 16).ok())?)
                .collect();
            if let Some(bytes) = bytes.filter(|b| (1..=15).contains(&b.len())) {
                self.starts.insert(address);
                self.add(address, &bytes);
            }
        }
    }

    /// Read the code list, which keeps the bytes around each instruction.
    fn read_code_list(&mut self, source: &str, layout: &Layout) {
        let options = roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 1_000_000,
            ..Default::default()
        };
        let Ok(doc) = roxmltree::Document::parse_with_options(source, options) else {
            return;
        };
        for entry in doc.descendants().filter(|n| n.has_tag_name("CodeEntry")) {
            let field = |name| {
                let node = entry.children().find(|n| n.has_tag_name(name));
                node.and_then(|n| n.text()).unwrap_or_default().trim()
            };
            let bytes = |name| -> Vec<u8> {
                let node = entry.children().find(|n| n.has_tag_name(name));
                node.into_iter()
                    .flat_map(|n| n.children().filter(|b| b.has_tag_name("Byte")))
                    .filter_map(|b| u8::from_str_radix(b.text()?.trim(), 16).ok())
                    .collect()
            };
            let place = format!("\"{}\"+{}", field("ModuleName"), field("ModuleNameOffset"));
            let place = resolve_address_expr(&place, &BTreeMap::new(), &Reader(layout));
            let (before, actual) = (bytes("Before"), bytes("Actual"));
            let Some(address) = place.ok().filter(|_| !actual.is_empty()) else {
                continue;
            };
            self.starts.insert(address);
            self.add(address.saturating_sub(before.len() as u64), &before);
            self.add(address, &actual);
            self.add(address + actual.len() as u64, &bytes("After"));
        }
    }

    /// Known bytes without a gap around `address`.
    fn run(&self, address: u64) -> Range<u64> {
        let mut run = address..address;
        while address - run.start < CONTEXT
            && run.start > 0
            && self.bytes.contains_key(&(run.start - 1))
        {
            run.start -= 1;
        }
        while run.end - address < CONTEXT && self.bytes.contains_key(&run.end) {
            run.end += 1;
        }
        run
    }

    /// Known instructions in `run`, for operands that refer to other places.
    fn instructions(&self, run: Range<u64>, bitness: u32) -> Vec<(u64, Instruction)> {
        let mut out = Vec::new();
        let mut at = run.start;
        while at < run.end {
            let Some(&start) = self.starts.range(at..run.end).next() else {
                break;
            };
            let mut chunk = Vec::new();
            let mut cur = start;
            while cur < run.end
                && let Some(&b) = self.bytes.get(&cur)
            {
                chunk.push(b);
                cur += 1;
            }
            if chunk.is_empty() {
                at = start + 1;
                continue;
            }
            at = start;
            for insn in decode(bitness, &chunk, start) {
                at = insn.next_ip();
                out.push((insn.ip(), insn));
            }
            at = at.max(start + 1);
        }
        out
    }
}

/// The part of an instruction that says where something else is, as an offset
/// into its bytes, and that place.
fn reference(insn: &Instruction, bytes: &[u8], layout: &Layout) -> Option<(Range<usize>, u64)> {
    let mut decoder = Decoder::with_ip(layout.bitness, bytes, insn.ip(), DecoderOptions::NONE);
    let again = decoder.decode();
    let offsets = decoder.get_constant_offsets(&again);
    let field = |at: usize, len: usize| (len == 4).then_some(at..at + len);
    if insn.is_ip_rel_memory_operand() {
        let span = field(offsets.displacement_offset(), offsets.displacement_size())?;
        return Some((span, insn.ip_rel_memory_address()));
    }
    if matches!(insn.op_kind(0), OpKind::NearBranch32 | OpKind::NearBranch64) {
        let span = field(offsets.immediate_offset(), offsets.immediate_size())?;
        return Some((span, insn.near_branch_target()));
    }
    // 32-bit code refers to data by its full address.
    if layout.bitness == 32 {
        if (0..insn.op_count()).any(|i| insn.op_kind(i) == OpKind::Memory)
            && insn.memory_segment() == Register::DS
            && let at = insn.memory_displacement64()
            && layout.module_at(at).is_some()
        {
            let span = field(offsets.displacement_offset(), offsets.displacement_size())?;
            return Some((span, at));
        }
        if let Some(i) = (0..insn.op_count()).find(|&i| insn.op_kind(i) == OpKind::Immediate32)
            && let at = insn.immediate(i)
            && layout.module_at(at).is_some()
        {
            return Some((
                field(offsets.immediate_offset(), offsets.immediate_size())?,
                at,
            ));
        }
    }
    None
}

/// What identifies one address of the old program.
struct Clue {
    address: u64,
    /// Every way to write the original code. References are masked out.
    cores: Vec<Vec<Masked>>,
    /// Exact (unmasked, no wildcard) original byte sequences safe for target learning.
    exact_cores: Vec<Vec<u8>>,
    /// Known bytes around it: first address and contents.
    context: (u64, Vec<Masked>),
}

impl Clue {
    fn new(address: u64, wanted: &[&Expected], memory: &Memory, layout: &Layout) -> Option<Self> {
        let bitness = layout.bitness;
        let mask = |bytes: &mut Vec<Masked>, ip: u64| {
            let values: Vec<u8> = bytes.iter().map(|&(v, _)| v).collect();
            for insn in decode(bitness, &values, ip) {
                let at = (insn.ip() - ip) as usize;
                if let Some((span, _)) = reference(&insn, &values[at..], layout) {
                    for slot in &mut bytes[at + span.start..at + span.end] {
                        slot.1 = 0;
                    }
                }
            }
        };
        let run = memory.run(address);
        let mut context: Vec<Masked> = memory
            .bytes
            .range(run.clone())
            .map(|(_, &b)| (b, 0xFF))
            .collect();
        for (ip, insn) in memory.instructions(run.clone(), bitness) {
            let at = (ip - run.start) as usize;
            let values: Vec<u8> = context[at..].iter().map(|&(v, _)| v).take(15).collect();
            if let Some((span, _)) = reference(&insn, &values, layout) {
                for slot in &mut context[at + span.start..at + span.end] {
                    slot.1 = 0;
                }
            }
        }
        let mut cores: Vec<Vec<Masked>> = Vec::new();
        let mut exact_cores: Vec<Vec<u8>> = Vec::new();
        for want in wanted {
            if want.bytes.iter().all(|&(_, m)| m == 0xFF) {
                exact_cores.push(want.values());
            }
            let mut core = want.bytes.clone();
            mask(&mut core, address);
            if want.assembled {
                cores.extend(encodings(bitness, &want.values(), address, &core));
            }
            cores.push(core);
        }
        if cores.is_empty() {
            let from = (address - run.start) as usize;
            let core: Vec<_> = context[from..].iter().copied().take(24).collect();
            cores.push(core);
        }
        cores.retain(|c| known(c) >= 3);
        cores.sort();
        cores.dedup();
        exact_cores.sort();
        exact_cores.dedup();
        (!cores.is_empty()).then_some(Self {
            address,
            cores,
            exact_cores,
            context: (run.start, context),
        })
    }

    fn occurs(&self, at: u64, image: &Image) -> bool {
        self.cores.iter().any(|core| fits_at(image, at, core))
    }

    /// How much of the surroundings still fits at `at`: matching and known
    /// bytes outside the code itself.
    fn surroundings(&self, at: u64, image: &Image) -> (usize, usize) {
        let core = self.cores.iter().map(Vec::len).max().unwrap_or(0) as u64;
        let (start, bytes) = &self.context;
        let (mut same, mut all) = (0, 0);
        for (old, &(value, mask)) in (*start..).zip(bytes) {
            if mask == 0 || (self.address..self.address + core).contains(&old) {
                continue;
            }
            all += 1;
            let new = at.wrapping_add(old.wrapping_sub(self.address));
            same += usize::from(image.byte(new) == Some(value));
        }
        (same, all)
    }
}

fn fits_at(image: &Image, at: u64, core: &[Masked]) -> bool {
    image.slice(at).is_some_and(|bytes| fits(bytes, core))
}

fn known(bytes: &[Masked]) -> usize {
    bytes.iter().filter(|&&(_, m)| m == 0xFF).count()
}

/// Shorter encodings that older assemblers chose for the same text.
fn encodings(bitness: u32, bytes: &[u8], ip: u64, masked: &[Masked]) -> Vec<Vec<Masked>> {
    let mut out: Vec<Vec<Masked>> = vec![Vec::new()];
    let mut changed = false;
    for insn in decode(bitness, bytes, ip) {
        let at = (insn.ip() - ip) as usize;
        let own = &masked[at..at + insn.len()];
        let mut options = vec![own.to_vec()];
        let mut decoder = Decoder::with_ip(bitness, &bytes[at..], insn.ip(), DecoderOptions::NONE);
        let offsets = {
            let again = decoder.decode();
            decoder.get_constant_offsets(&again)
        };
        let opcode = own.len().checked_sub(offsets.immediate_size());
        // `81 /n imm32` and `83 /n imm8` do the same for small numbers (ALU ops only).
        let is_alu_imm = matches!(
            insn.mnemonic(),
            Mnemonic::Add
                | Mnemonic::Or
                | Mnemonic::Adc
                | Mnemonic::Sbb
                | Mnemonic::And
                | Mnemonic::Sub
                | Mnemonic::Xor
                | Mnemonic::Cmp
        );
        let op_pos = |bytes: &[Masked]| -> Option<usize> {
            let mut i = 0;
            while i < bytes.len() {
                let (v, m) = bytes[i];
                if m != 0xFF {
                    return None;
                }
                let legacy = matches!(
                    v,
                    0x26 | 0x2E | 0x36 | 0x3E | 0x64 | 0x65 | 0x66 | 0x67 | 0xF0 | 0xF2 | 0xF3
                );
                let rex = bitness == 64 && (0x40..=0x4F).contains(&v);
                if legacy || rex {
                    i += 1;
                } else {
                    return (v == 0x81).then_some(i);
                }
            }
            None
        };
        if is_alu_imm
            && offsets.immediate_size() == 4
            && let Some(end) = opcode
            && let Some(op) = op_pos(&own[..end])
            && let value = insn.immediate(insn.op_count().saturating_sub(1)) as u32
            && !(0x100..0xFFFF_FF80).contains(&value)
        {
            let mut short = own[..end].to_vec();
            short[op].0 = 0x83;
            short.push((value as u8, 0xFF));
            options.push(short);
        }
        // Copies between registers can be encoded in two directions.
        if insn.op_count() == 2
            && insn.op_kind(0) == OpKind::Register
            && insn.op_kind(1) == OpKind::Register
            && offsets.immediate_size() == 0
            && let [.., (op @ (0x89 | 0x8B), _), (modrm, _)] = own[..]
        {
            let mut other = own.to_vec();
            let n = other.len();
            other[n - 2].0 = op ^ 2;
            other[n - 1].0 = 0xC0 | (modrm & 7) << 3 | modrm >> 3 & 7;
            // A prefix that extends one register must extend the other.
            let rex = n.checked_sub(3).map(|i| other[i].0).unwrap_or(0);
            if !(0x40..0x50).contains(&rex) || rex & 5 == 0 || rex & 5 == 5 {
                options.push(other);
            }
        }
        changed |= options.len() > 1;
        out = out
            .iter()
            .flat_map(|head| options.iter().map(move |o| [&head[..], &o[..]].concat()))
            .take(16)
            .collect();
    }
    if changed { out } else { Vec::new() }
}

/// The code of one module.
struct Image {
    ranges: Vec<(u64, Vec<u8>)>,
}

impl Image {
    fn read(program: &dyn Program, module: &Module) -> Result<Self> {
        const CHUNK: u64 = 64 * 1024;
        let total: u64 = module.code.iter().map(|r| r.end - r.start).sum();
        ensure!(total <= MAX_IMAGE as u64, "The program exceeds 1 GiB");
        let mut ranges = Vec::new();
        for range in &module.code {
            let mut bytes = Vec::with_capacity((range.end - range.start) as usize);
            let mut at = range.start;
            while at < range.end {
                program.check_progress()?;
                let len = (range.end - at).min(CHUNK) as usize;
                match program.read(at, len) {
                    Ok(chunk) => bytes.extend(chunk),
                    // A guard/unmapped page inside a 64 KiB chunk should not
                    // zero out the remaining readable 4 KiB pages.
                    Err(_) => {
                        let mut page_at = at;
                        let chunk_end = at + len as u64;
                        while page_at < chunk_end {
                            let step = (chunk_end - page_at).min(4096) as usize;
                            match program.read(page_at, step) {
                                Ok(page) => bytes.extend(page),
                                Err(_) => bytes.resize(bytes.len() + step, 0),
                            }
                            page_at += step as u64;
                        }
                    }
                }
                at += len as u64;
            }
            ranges.push((range.start, bytes));
        }
        Ok(Self { ranges })
    }

    fn slice(&self, address: u64) -> Option<&[u8]> {
        self.ranges.iter().find_map(|(start, bytes)| {
            let at = usize::try_from(address.checked_sub(*start)?).ok()?;
            bytes.get(at..).filter(|b| !b.is_empty())
        })
    }

    fn byte(&self, address: u64) -> Option<u8> {
        self.slice(address)?.first().copied()
    }

    /// Whether code read from a little earlier has an instruction starting
    /// here. Decoding falls into step within a few instructions.
    fn starts_instruction(&self, bitness: u32, address: u64) -> bool {
        let (mut hits, mut tries) = (0, 0);
        for back in 24..40 {
            let Some(bytes) = self.slice(address.wrapping_sub(back)) else {
                continue;
            };
            let bytes = &bytes[..bytes.len().min(back as usize + 15)];
            tries += 1;
            let options = DecoderOptions::NONE;
            let mut decoder = Decoder::with_ip(bitness, bytes, address - back, options);
            // An early start can meet nonsense before it falls into step.
            while decoder.can_decode() && decoder.ip() < address {
                let _ = decoder.decode();
            }
            hits += usize::from(decoder.ip() == address);
        }
        hits * 2 >= tries
    }

    /// Every place where a clue's code occurs.
    fn find(&self, clues: &[Clue], bitness: u32, program: &dyn Program) -> Result<Vec<Vec<u64>>> {
        // Look up each position by the two least common neighbouring bytes.
        let mut frequency = [1u64; 256];
        for (_, bytes) in &self.ranges {
            for &b in bytes.iter().step_by(61) {
                frequency[usize::from(b)] += 1;
            }
        }
        let mut index: BTreeMap<u16, Vec<(usize, usize, usize)>> = BTreeMap::new();
        let mut listed = vec![false; 1 << 16];
        // Cores with ≥3 known bytes but no two adjacent known bytes (e.g. `48 ?? 8B ?? 10`).
        let mut sparse: [Vec<(usize, usize, usize)>; 256] = std::array::from_fn(|_| Vec::new());
        let mut has_sparse = false;
        for (clue, core, bytes) in clues
            .iter()
            .enumerate()
            .flat_map(|(i, c)| c.cores.iter().enumerate().map(move |(j, b)| (i, j, b)))
        {
            let pair = (0..bytes.len().saturating_sub(1))
                .filter(|&i| bytes[i].1 == 0xFF && bytes[i + 1].1 == 0xFF)
                .min_by_key(|&i| {
                    frequency[usize::from(bytes[i].0)] * frequency[usize::from(bytes[i + 1].0)]
                });
            if let Some(at) = pair {
                let key = u16::from_le_bytes([bytes[at].0, bytes[at + 1].0]);
                listed[usize::from(key)] = true;
                index.entry(key).or_default().push((clue, core, at));
            } else if let Some(at) = (0..bytes.len())
                .filter(|&i| bytes[i].1 == 0xFF)
                .min_by_key(|&i| frequency[usize::from(bytes[i].0)])
            {
                sparse[usize::from(bytes[at].0)].push((clue, core, at));
                has_sparse = true;
            }
        }
        let mut found = vec![Vec::new(); clues.len()];
        for (start, bytes) in &self.ranges {
            for (at, pair) in bytes.windows(2).enumerate() {
                if at % (1 << 20) == 0 {
                    program.check_progress()?;
                }
                let key = u16::from_le_bytes([pair[0], pair[1]]);
                if listed[usize::from(key)] {
                    for &(clue, core, offset) in &index[&key] {
                        if let Some(from) = at.checked_sub(offset)
                            && found[clue].len() <= MAX_CANDIDATES
                            && fits(&bytes[from..], &clues[clue].cores[core])
                        {
                            found[clue].push(start + from as u64);
                        }
                    }
                }
                if has_sparse {
                    for &(clue, core, offset) in &sparse[usize::from(pair[0])] {
                        if let Some(from) = at.checked_sub(offset)
                            && found[clue].len() <= MAX_CANDIDATES
                            && fits(&bytes[from..], &clues[clue].cores[core])
                        {
                            found[clue].push(start + from as u64);
                        }
                    }
                }
            }
        }
        for places in &mut found {
            places.sort_unstable();
            places.dedup();
            if places.len() <= MAX_CANDIDATES {
                places.retain(|&at| self.starts_instruction(bitness, at));
            }
        }
        Ok(found)
    }
}

/// How sure a new address is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Certainty {
    /// The nearest of several places with the same code.
    Guess,
    /// The only place, or the one confirmed by the code around it.
    Sure,
}

#[derive(Clone, Copy)]
struct Place {
    address: u64,
    certainty: Certainty,
}

/// The only distance by which this clue and others close to it can all have
/// moved, when each of them alone occurs in several places.
fn agree(clues: &[Clue], found: &[Vec<u64>], index: usize, image: &Image) -> Option<u64> {
    let clue = &clues[index];
    let places = &found[index];
    if places.is_empty() || places.len() > MAX_CANDIDATES {
        return None;
    }
    let near: Vec<&Clue> = clues
        .iter()
        .enumerate()
        .filter(|&(i, c)| i != index && c.address.abs_diff(clue.address) < CLOSE)
        .map(|(_, c)| c)
        .collect();
    let votes = |at: u64| {
        let shift = at.wrapping_sub(clue.address);
        let follow = |c: &&&Clue| c.occurs(c.address.wrapping_add(shift), image);
        near.iter().filter(follow).count()
    };
    let mut ranked: Vec<(usize, u64)> = places.iter().map(|&at| (votes(at), at)).collect();
    ranked.sort_unstable_by_key(|&(votes, _)| std::cmp::Reverse(votes));
    match ranked[..] {
        [(votes, at)] if votes > 0 => Some(at),
        [(votes, at), (second, _), ..] if votes > second => Some(at),
        _ => None,
    }
}

/// Decide where each clue is now.
fn settle(clues: &[Clue], found: &[Vec<u64>], image: &Image) -> Vec<Option<Place>> {
    let sure = |address| {
        Some(Place {
            address,
            certainty: Certainty::Sure,
        })
    };
    let mut places: Vec<Option<Place>> = vec![None; clues.len()];
    for ((clue, found), place) in clues.iter().zip(found).zip(&mut places) {
        if found.len() > MAX_CANDIDATES {
            continue;
        }
        let mut ranked: Vec<(usize, u64)> = found
            .iter()
            .map(|&at| (clue.surroundings(at, image).0, at))
            .collect();
        ranked.sort_unstable_by_key(|&(score, at)| (std::cmp::Reverse(score), at));
        let all = clue.surroundings(clue.address, image).1;
        *place = match ranked[..] {
            // Nothing moved here.
            _ if found.contains(&clue.address)
                && clue.surroundings(clue.address, image).0 * 4 >= all * 3 =>
            {
                sure(clue.address)
            }
            [] => None,
            [(score, at), ref rest @ ..] => {
                let second = rest.first().map_or(0, |&(score, _)| score);
                let context = all >= 4 && score * 3 >= all * 2;
                // Short code can occur just once by chance.
                let here = clue.cores.iter().filter(|core| fits_at(image, at, core));
                let length = here.map(|core| known(core)).max().unwrap_or(0);
                let alone = rest.is_empty() && length >= 7 && (all < 6 || score * 3 >= all);
                if alone || context && (rest.is_empty() || score >= second + all.div_ceil(5).max(3))
                {
                    sure(at)
                } else {
                    None
                }
            }
        };
    }
    // Neighbouring code moves together. Each place found can confirm others.
    loop {
        let known: Vec<(u64, u64)> = clues
            .iter()
            .zip(&places)
            .filter_map(|(c, p)| Some((c.address, p.as_ref()?.address)))
            .collect();
        let mut progress = false;
        for (i, clue) in clues.iter().enumerate() {
            if places[i].is_some() {
                continue;
            }
            let after = known.partition_point(|&(old, _)| old < clue.address);
            let beside = [after.checked_sub(1), Some(after)];
            let confirmed = beside
                .into_iter()
                .flatten()
                .filter_map(|i| known.get(i))
                .filter(|(old, _)| old.abs_diff(clue.address) < NEARBY)
                .map(|(old, new)| clue.address.wrapping_add(new.wrapping_sub(*old)))
                .find(|&at| clue.occurs(at, image));
            if let Some(at) = confirmed.or_else(|| agree(clues, found, i, image)) {
                places[i] = sure(at);
                progress = true;
            }
        }
        if !progress {
            break;
        }
    }
    let known: Vec<(u64, u64)> = clues
        .iter()
        .zip(&places)
        .filter_map(|(c, p)| Some((c.address, p.as_ref()?.address)))
        .collect();
    for ((clue, found), place) in clues.iter().zip(found).zip(&mut places) {
        if place.is_some() || found.len() > MAX_CANDIDATES {
            continue;
        }
        let near = known.iter().min_by_key(|k| k.0.abs_diff(clue.address));
        let shift = near.map_or(0, |(old, new)| new.wrapping_sub(*old));
        let expected = clue.address.wrapping_add(shift);
        let closest = found.iter().min_by_key(|at| at.abs_diff(expected));
        *place = closest.map(|&address| Place {
            address,
            certainty: Certainty::Guess,
        });
    }
    places
}

/// One address of a script and where it is now.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Move {
    pub from: String,
    pub to: String,
    pub certainty: Certainty,
    /// How many places in the program have the same code.
    pub matches: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The original code is where the script expects it.
    Fits,
    /// Every address was found and the repaired script fits.
    Repaired,
    /// Found, but only as the most likely of several places.
    Likely,
    /// Some address has no new place.
    Missing,
    /// The addresses were found, but the code around them differs.
    Changed,
    /// The script says nothing about the original code.
    Unknown,
}

/// The result for one script of a table.
#[derive(Clone, Debug, serde::Serialize)]
pub struct ScriptRepair {
    /// Position in [`Table::entries`].
    pub entry: usize,
    pub description: String,
    pub outcome: Outcome,
    pub moves: Vec<Move>,
    /// Addresses that could not be found.
    pub missing: Vec<String>,
    /// The script with new addresses.
    #[serde(skip)]
    pub script: Option<String>,
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct TableRepair {
    pub scripts: Vec<ScriptRepair>,
    /// Values that start from a fixed place in a module.
    pub values: Vec<ValueRepair>,
}

impl TableRepair {
    /// Change the scripts and values whose outcome `accept` allows. Returns how
    /// many changed.
    pub fn apply(&self, table: &mut Table, accept: impl Fn(Outcome) -> bool) -> Result<usize> {
        let scripts = self.scripts.iter().map(|r| (r.entry, r.outcome));
        let values = self.values.iter().map(|r| (r.entry, r.outcome));
        let mut count = 0;
        for (entry, outcome) in scripts.chain(values) {
            if accept(outcome) && self.apply_entry(table, entry)?.is_some() {
                count += 1;
            }
        }
        Ok(count)
    }

    /// Change one entry as proposed. Returns the previous one for undo.
    pub fn apply_entry(&self, table: &mut Table, entry: usize) -> Result<Option<Entry>> {
        let mut scripts = self.scripts.iter().filter(|r| r.entry == entry);
        if let Some(script) = scripts.find_map(|r| r.script.clone()) {
            return table.set_script(entry, script);
        }
        let mut values = self.values.iter().filter(|r| r.entry == entry);
        let Some(address) = values.find_map(|r| r.address.clone()) else {
            return Ok(None);
        };
        let before = table.entries.get(entry).context("Missing entry")?.clone();
        table.entries[entry].address.value = address;
        if let Err(err) = table.watch(entry).and_then(|_| table.to_xml()) {
            table.entries[entry] = before;
            return Err(err);
        }
        Ok(Some(before))
    }
}

/// Look for the code that the scripts of `table` patch at fixed addresses and
/// propose scripts with the addresses it has in `program`. Changes nothing.
pub fn repair_table(program: &dyn Program, table: &Table) -> Result<TableRepair> {
    let mut layout = Layout::new(program)?;
    let scripts: Vec<(usize, &str)> = table
        .entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| Some((i, e.script.as_deref()?)))
        .collect();
    let lower: Vec<String> = scripts
        .iter()
        .map(|(_, s)| s.to_ascii_lowercase())
        .collect();
    layout.load_code(lower.iter().map(String::as_str))?;

    // 1. Collect what the table knows about the old program.
    let mut memory = Memory::default();
    let mut wanted: BTreeMap<u64, Vec<Expected>> = BTreeMap::new();
    let mut mentioned = Vec::with_capacity(scripts.len());
    for &(_, script) in &scripts {
        program.check_progress()?;
        memory.read_listings(script, &layout);
        for want in expected(script, &layout) {
            if !want.assembled && want.bytes.iter().all(|&(_, m)| m == 0xFF) {
                memory.starts.insert(want.address);
                memory.add(want.address, &want.values());
            }
            wanted.entry(want.address).or_default().push(want);
        }
        mentioned.push(mentions(script, &layout));
    }
    memory.read_code_list(&table.source, &layout);

    // 2. Find it in the new one, module by module.
    let addresses: BTreeSet<u64> = mentioned
        .iter()
        .flatten()
        .map(|m| m.address)
        .chain(wanted.keys().copied())
        .filter(|&a| layout.is_code(a))
        .collect();
    let mut moved: BTreeMap<u64, (Place, usize)> = BTreeMap::new();
    let mut regions: Vec<(Range<u64>, u64, Certainty)> = Vec::new();
    let mut targets: BTreeMap<u64, Option<(u64, Certainty)>> = BTreeMap::new();
    for module in &layout.modules {
        let clues: Vec<Clue> = addresses
            .iter()
            .filter(|a| module.span.contains(a))
            .filter_map(|&a| {
                let wanted: Vec<_> = wanted.get(&a).into_iter().flatten().collect();
                Clue::new(a, &wanted, &memory, &layout)
            })
            .collect();
        if clues.is_empty() {
            continue;
        }
        let image = Image::read(program, module)?;
        let found = image.find(&clues, layout.bitness, program)?;
        let places = settle(&clues, &found, &image);
        for ((clue, found), place) in clues.iter().zip(&found).zip(places) {
            let Some(place) = place else { continue };
            moved.insert(clue.address, (place, found.len()));
            follow(
                clue,
                place,
                &image,
                &memory,
                &layout,
                &mut regions,
                &mut targets,
            );
        }
    }

    // 3. Rewrite the scripts and compare each one again.
    let mut report = TableRepair::default();
    for ((entry, script), mentions) in scripts.into_iter().zip(mentioned) {
        program.check_progress()?;
        let description = table.entries[entry].description.value.clone();
        if let Some(repair) = rewrite(script, &mentions, &layout, &moved, &regions, &targets) {
            report.scripts.push(ScriptRepair {
                entry,
                description,
                ..repair
            });
        }
    }
    report.values = pointers::repair(program, table, &layout)?;
    Ok(report)
}

/// Learn from code found at `place` where the things it refers to are now.
fn follow(
    clue: &Clue,
    place: Place,
    image: &Image,
    memory: &Memory,
    layout: &Layout,
    regions: &mut Vec<(Range<u64>, u64, Certainty)>,
    targets: &mut BTreeMap<u64, Option<(u64, Certainty)>>,
) {
    let shift = place.address.wrapping_sub(clue.address);
    let Some(core) = clue
        .cores
        .iter()
        .find(|core| fits_at(image, place.address, core))
    else {
        return;
    };
    let mut region = clue.address..clue.address + core.len() as u64;
    let (start, bytes) = &clue.context;
    let fits_at = |old: u64| {
        let i = usize::try_from(old.checked_sub(*start)?).ok()?;
        let &(value, mask) = bytes.get(i)?;
        let new = image.byte(old.wrapping_add(shift))?;
        Some(new & mask == value & mask)
    };
    while region.start > 0 && fits_at(region.start - 1) == Some(true) {
        region.start -= 1;
    }
    while fits_at(region.end) == Some(true) {
        region.end += 1;
    }
    let mut learn = |old: &Instruction, old_bytes: &[u8]| {
        let new_ip = old.ip().wrapping_add(shift);
        let Some(new_bytes) = image.slice(new_ip) else {
            return;
        };
        let new_bytes = &new_bytes[..new_bytes.len().min(15)];
        let Some(new) = decode(layout.bitness, new_bytes, new_ip).next() else {
            return;
        };
        if new.code() == old.code()
            && let Some((_, from)) = reference(old, old_bytes, layout)
            && let Some((_, to)) = reference(&new, new_bytes, layout)
        {
            targets
                .entry(from)
                .and_modify(|known| {
                    // Two answers are none.
                    if known.is_some_and(|(at, _)| at != to) {
                        *known = None;
                    }
                })
                .or_insert(Some((to, place.certainty)));
        }
    };
    for (ip, insn) in memory.instructions(region.clone(), layout.bitness) {
        let bytes: Vec<u8> = memory
            .bytes
            .range(ip..ip + insn.len() as u64)
            .map(|(_, &b)| b)
            .collect();
        learn(&insn, &bytes);
    }
    for values in &clue.exact_cores {
        for insn in decode(layout.bitness, values, clue.address) {
            let at = (insn.ip() - clue.address) as usize;
            learn(&insn, &values[at..]);
        }
    }
    regions.push((region, shift, place.certainty));
}

/// Everything but the entry itself. `None` for a script without fixed places.
fn rewrite(
    script: &str,
    mentions: &[Mention],
    layout: &Layout,
    moved: &BTreeMap<u64, (Place, usize)>,
    regions: &[(Range<u64>, u64, Certainty)],
    targets: &BTreeMap<u64, Option<(u64, Certainty)>>,
) -> Option<ScriptRepair> {
    if mentions.is_empty() {
        return None;
    }
    let place = |address: u64| -> Option<(u64, Certainty, usize)> {
        if let Some((place, matches)) = moved.get(&address) {
            return Some((place.address, place.certainty, *matches));
        }
        // The end counts too: scripts jump back behind the code they replace.
        let inside = regions
            .iter()
            .filter(|(r, ..)| r.start <= address && address <= r.end)
            .max_by_key(|(_, _, certainty)| *certainty);
        if let Some((_, shift, certainty)) = inside {
            return Some((address.wrapping_add(*shift), *certainty, 1));
        }
        let (at, certainty) = (*targets.get(&address)?)?;
        Some((at, certainty, 1))
    };
    let mut moves: BTreeMap<u64, Move> = BTreeMap::new();
    let mut missing = BTreeSet::new();
    let mut edits = Vec::new();
    let mut known = 0;
    for mention in mentions {
        let Some((to, certainty, matches)) = place(mention.address) else {
            if !mention.near {
                missing.insert(mention.address);
            }
            continue;
        };
        known += 1;
        if mention.base != 0
            && layout
                .module_at(to)
                .is_none_or(|m| m.span.start != mention.base)
        {
            missing.insert(mention.address);
            continue;
        }
        if to == mention.address {
            continue;
        }
        moves.entry(mention.address).or_insert_with(|| Move {
            from: layout.name(mention.address),
            to: layout.name(to),
            certainty,
            matches,
        });
        edits.push((mention.digits.clone(), mention.digits_for(script, to)));
    }
    let mut fixed = script.to_owned();
    for (span, new) in edits.iter().rev() {
        fixed.replace_range(span.clone(), new);
    }
    let before = mismatches(script, layout);
    let checked = !expected(script, layout).is_empty();
    let outcome = if moves.is_empty() && before.is_empty() && (checked || known > 0) {
        Outcome::Fits
    } else if moves.is_empty() && !checked {
        Outcome::Unknown
    } else if !missing.is_empty() || moves.is_empty() {
        Outcome::Missing
    } else if !mismatches(&fixed, layout).is_empty() {
        Outcome::Changed
    } else if moves.values().any(|m| m.certainty == Certainty::Guess) {
        Outcome::Likely
    } else {
        Outcome::Repaired
    };
    let usable = matches!(outcome, Outcome::Repaired | Outcome::Likely);
    Some(ScriptRepair {
        entry: 0,
        description: String::new(),
        outcome,
        moves: moves.into_values().collect(),
        missing: missing.into_iter().map(|a| layout.name(a)).collect(),
        script: usable.then_some(fixed),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u64 = 0x1_4000_0000;

    /// A 64-bit program with one page of code and one of data.
    fn program(parts: &[(usize, &[u8])]) -> ProgramFile {
        let mut file = vec![0; 0x3000];
        file[..2].copy_from_slice(b"MZ");
        file[0x3C] = 0x80;
        let mut put = |at: usize, value: u32| {
            file[at..at + 4].copy_from_slice(&value.to_le_bytes());
        };
        put(0x80, 0x4550);
        put(0x84, 2 << 16); // sections
        put(0x94, 0xF0); // size of the optional header
        put(0x98, 0x20B);
        put(0xB0, BASE as u32);
        put(0xB4, (BASE >> 32) as u32);
        put(0xD0, 0x3000);
        for (i, flags) in [(0, 0x6000_0020), (1, 0xC000_0040u32)] {
            let at = 0x188 + 40 * i as usize;
            for (field, value) in [(8, 0x1000), (12, 0x1000 * (i + 1)), (16, 0x1000)] {
                put(at + field, value);
            }
            put(at + 20, 0x1000 * (i + 1));
            put(at + 36, flags);
        }
        file[0x1000..0x2000].fill(0xCC);
        for (at, bytes) in parts {
            file[*at..at + bytes.len()].copy_from_slice(bytes);
        }
        ProgramFile::parse("game.exe".into(), &file).unwrap()
    }

    fn table(script: &str) -> Table {
        let mut table = Table::empty();
        table.add_script("Cheat".into(), script.into()).unwrap();
        table
    }

    fn repair(program: &ProgramFile, script: &str) -> ScriptRepair {
        let mut report = repair_table(program, &table(script)).unwrap();
        assert_eq!(report.scripts.len(), 1);
        report.scripts.remove(0)
    }

    /// `call helper; mov rcx,[counter]; add [rdi],esi; ret` at `at`.
    fn function(at: usize, helper: usize, counter: usize) -> Vec<u8> {
        let to = |target: usize, end: usize| (target as i32 - end as i32).to_le_bytes();
        let mut code = vec![0xE8];
        code.extend(to(helper, at + 5));
        code.extend([0x48, 0x8B, 0x0D]);
        code.extend(to(counter, at + 12));
        code.extend([0x01, 0x37, 0x48, 0x83, 0xC3, 0x10, 0xC3]);
        code
    }

    const SCRIPT: &str = "[ENABLE]
alloc(newmem,64,game.exe+110C)
newmem:
  mov rax,[game.exe+2010]
  call game.exe+1500
  jmp game.exe+1112 // game.exe+110C stays in comments
\"game.exe\"+110C:
  jmp newmem
  nop
[DISABLE]
game.exe+110C:
  add [rdi],esi
  add rbx,10
dealloc(newmem)
{
// ORIGINAL CODE - INJECTION POINT: game.exe+110C

game.exe+1100: E8 FB 03 00 00  - call game.exe+1500
game.exe+1105: 48 8B 0D 04 0F 00 00  - mov rcx,[game.exe+2010]
// ---------- INJECTING HERE ----------
game.exe+110C: 01 37           - add [rdi],esi
// ---------- DONE INJECTING  ----------
game.exe+110E: 48 83 C3 10     - add rbx,10
game.exe+1112: C3              - ret
}
";

    #[test]
    fn a_listing_leads_to_moved_code_and_to_what_it_refers_to() {
        let old = program(&[(0x1100, &function(0x1100, 0x1500, 0x2010))]);
        let fits = repair(&old, SCRIPT);
        assert_eq!((fits.outcome, fits.moves.len()), (Outcome::Fits, 0));

        // The same instruction elsewhere must not mislead it.
        let decoy: &[u8] = &[0x01, 0x37, 0x48, 0x83, 0xC3, 0x10];
        let new = program(&[(0x1300, &function(0x1300, 0x1720, 0x2048)), (0x1120, decoy)]);
        let found = repair(&new, SCRIPT);
        assert_eq!(found.outcome, Outcome::Repaired, "{found:?}");
        let script = found.script.unwrap();
        let (code, comments) = script.split_once('{').unwrap();
        assert_eq!(comments, SCRIPT.split_once('{').unwrap().1);
        let expected = SCRIPT
            .split_once('{')
            .unwrap()
            .0
            .replace("+2010", "+2048")
            .replace("+1500", "+1720")
            .replace("+1112", "+1312")
            .replace("+110C", "+130C")
            .replace("+130C stays", "+110C stays");
        assert_eq!(code, expected);
        let check = VersionCheck::new(&new, std::iter::once(SCRIPT)).unwrap();
        assert_eq!(check.mismatches(&script), []);
        assert_eq!(check.mismatches(SCRIPT)[0].address, "game.exe+110C");
    }

    #[test]
    fn uncertain_results_are_never_presented_as_repairs() {
        let gone = program(&[]);
        let result = repair(&gone, SCRIPT);
        assert_eq!(result.outcome, Outcome::Missing);
        assert!(result.script.is_none());

        // Two equal places and nothing that tells them apart.
        let short = "[ENABLE]\ngame.exe+1100:\n nop 2\n[DISABLE]\ngame.exe+1100:\n db 01 37 5B\n";
        let twice = program(&[(0x1400, &[0x01, 0x37, 0x5B]), (0x1600, &[0x01, 0x37, 0x5B])]);
        let result = repair(&twice, short);
        assert_eq!(result.outcome, Outcome::Likely);
        assert_eq!(result.moves[0].matches, 2);
        assert_eq!(result.moves[0].to, "game.exe+1400");

        // `[DISABLE]` would write back a call with the old distance.
        let call = "[ENABLE]\ngame.exe+1100:\n nop 5\n[DISABLE]\ngame.exe+1100:\n db E8 FB 03 00 00 01 37 48 83 C3 10 C3\n";
        let code = |at: usize| {
            let mut code = function(at, 0x1720, 0)[..5].to_vec();
            code.extend([0x01, 0x37, 0x48, 0x83, 0xC3, 0x10, 0xC3]);
            code
        };
        let result = repair(&program(&[(0x1300, &code(0x1300))]), call);
        assert_eq!(result.outcome, Outcome::Changed, "{result:?}");
        assert!(result.script.is_none());

        // Nothing says what was there.
        let silent = "[ENABLE]\ngame.exe+1100:\n nop 5\n[DISABLE]\n";
        assert_eq!(repair(&gone, silent).outcome, Outcome::Unknown);
    }

    #[test]
    fn assertions_about_the_changed_code_are_not_the_original() {
        let script = "[ENABLE]\nassert(game.exe+1100,01 37)\ngame.exe+1100:\n db 90 90\n\
            [DISABLE]\nassert(game.exe+1100,90 90)\ngame.exe+1100:\n db 01 37\n";
        let game = program(&[(0x1100, &[0x01, 0x37])]);
        let check = VersionCheck::new(&game, std::iter::once(script)).unwrap();
        assert_eq!(check.mismatches(script), []);
        assert_eq!(repair(&game, script).outcome, Outcome::Fits);
        let other = program(&[(0x1100, &[0x01, 0x38])]);
        let check = VersionCheck::new(&other, std::iter::once(script)).unwrap();
        assert_eq!(check.mismatches(script).len(), 1);
    }

    #[test]
    fn data_lua_and_unknown_modules_cause_no_warning() {
        let game = program(&[]);
        for script in [
            // A setting in the data section may have any value.
            "[ENABLE]\ngame.exe+2010:\n db 1\n[DISABLE]\ngame.exe+2010:\n db 7\n",
            "[ENABLE]\nother.dll+1100:\n db 1\n[DISABLE]\nother.dll+1100:\n db 7\n",
            "[ENABLE]\naobscan(here,01 37)\nhere:\n nop\n[DISABLE]\nhere:\n db 01\n",
            "[ENABLE]\n{$lua}\nerror('never run')\n{$asm}\n[DISABLE]\n",
        ] {
            let check = VersionCheck::new(&game, std::iter::once(script)).unwrap();
            assert_eq!(check.mismatches(script), [], "{script}");
        }
        // An assertion says it outright.
        let script = "[ENABLE]\nassert(game.exe+1100,48 8B ?? 10)\n[DISABLE]\n";
        let check = VersionCheck::new(&game, std::iter::once(script)).unwrap();
        assert_eq!(check.mismatches(script)[0].expected, "48 8B ?? 10");
    }

    #[test]
    fn gapped_memory_sparse_wildcards_and_64bit_immediates_are_handled_safely() {
        // Gapped memory region must not panic in `Memory::instructions` when
        // an assembled `[DISABLE]` block overlaps a partial listing.
        let script = "[ENABLE]\ngame.exe+1100:\n nop 10\n[DISABLE]\ngame.exe+1100:\n mov rax,1111111100000001\n{\ngame.exe+1105: 00 00 11 11 11 - db 0\n}\n";
        let bytes_ok = [0x48, 0xB8, 0x01, 0x00, 0x00, 0x00, 0x11, 0x11, 0x11, 0x11];
        let bytes_diff_hi = [0x48, 0xB8, 0x01, 0x00, 0x00, 0x00, 0x22, 0x22, 0x22, 0x22];
        let moved = program(&[(0x1300, &bytes_ok)]);
        let repaired = repair(&moved, script);
        assert_eq!(repaired.outcome, Outcome::Repaired);

        // 64-bit immediates differing in the upper 32 bits must mismatch.
        let diff_hi = program(&[(0x1100, &bytes_diff_hi)]);
        let check = VersionCheck::new(&diff_hi, std::iter::once(script)).unwrap();
        assert_eq!(check.mismatches(script).len(), 1);

        // Sparse pattern with no two adjacent unmasked bytes is still found.
        let sparse =
            "[ENABLE]\nassert(game.exe+1100,48 ?? 8B ?? 10)\ngame.exe+1100:\n nop 5\n[DISABLE]\n";
        let target = program(&[(0x1300, &[0x48, 0x89, 0x8B, 0x40, 0x10])]);
        let found = repair(&target, sparse);
        assert!(matches!(found.outcome, Outcome::Likely | Outcome::Repaired));
    }
}
