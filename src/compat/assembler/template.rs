//! Auto Assembler AOB Injection & Code Injection template generator.
//!
//! Decodes x86/x86-64 instructions at a hook address using `iced-x86`,
//! computes the minimal instruction-aligned hook footprint (>= 5 bytes for
//! `jmp rel32`), synthesizes a relocation-resilient unique AOB signature inside
//! the containing module, and emits a Cheat Engine + Cheat Star compatible
//! `[ENABLE]` / `[DISABLE]` Auto Assembler script.

use crate::scan::{
    MemoryImage, Module, Progress, Session, assemble_line, previous_opcode_in_bytes,
};
use anyhow::{Context, Result, bail, ensure};
use iced_x86::{
    Code, Decoder, DecoderOptions, Formatter, Instruction as IcedInstruction, IntelFormatter,
    Mnemonic, OpKind, Register,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;

const MIN_HOOK_BYTES: usize = 5;
const DEFAULT_ALLOC_SIZE: usize = 2048;
const DEFAULT_MIN_AOB_BYTES: usize = 12;
const DEFAULT_MAX_AOB_BYTES: usize = 48;
const MAX_READ_FORWARD: usize = 128;
const MAX_BACKWARD_BYTES: usize = 32;
const MAX_BACKWARD_INSNS: usize = 4;

/// Which Auto Assembler injection template style to generate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InjectionKind {
    /// AOB Injection (`aobscanmodule` + `alloc` + `registersymbol`).
    #[default]
    Aob,
    /// Direct Code Injection at `module+offset` (or absolute address) with `assert`.
    Code,
}

impl InjectionKind {
    pub fn parse(input: &str) -> Result<Self> {
        match input.trim().to_ascii_lowercase().as_str() {
            "aob" | "aob_injection" | "aobscan" => Ok(Self::Aob),
            "code" | "code_injection" | "direct" => Ok(Self::Code),
            other => bail!("Invalid injection template kind '{other}'; expected 'aob' or 'code'"),
        }
    }
}

/// Configuration for generating an Auto Assembler injection template.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InjectionTemplateOptions {
    #[serde(default)]
    pub kind: InjectionKind,
    /// Name registered by an AOB template. Leave it empty to derive one from
    /// the hook address: registered names are shared by all the scripts of a
    /// table, so two templates must never use the same one.
    #[serde(default)]
    pub symbol: String,
    #[serde(default = "default_alloc_size")]
    pub alloc_size: usize,
    #[serde(default = "default_min_aob_bytes")]
    pub min_aob_bytes: usize,
    #[serde(default = "default_max_aob_bytes")]
    pub max_aob_bytes: usize,
}

const fn default_alloc_size() -> usize {
    DEFAULT_ALLOC_SIZE
}

const fn default_min_aob_bytes() -> usize {
    DEFAULT_MIN_AOB_BYTES
}

const fn default_max_aob_bytes() -> usize {
    DEFAULT_MAX_AOB_BYTES
}

impl Default for InjectionTemplateOptions {
    fn default() -> Self {
        Self {
            kind: InjectionKind::Aob,
            symbol: String::new(),
            alloc_size: DEFAULT_ALLOC_SIZE,
            min_aob_bytes: DEFAULT_MIN_AOB_BYTES,
            max_aob_bytes: DEFAULT_MAX_AOB_BYTES,
        }
    }
}

/// Generated Auto Assembler injection template and metadata.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InjectionTemplate {
    pub address: u64,
    pub kind: InjectionKind,
    pub symbol: String,
    pub module: Option<String>,
    pub module_offset: Option<String>,
    pub stolen_bytes: Vec<u8>,
    pub stolen_hex: String,
    pub nop_padding: usize,
    pub aob_pattern: Option<String>,
    pub aob_offset: usize,
    pub aob_unique: bool,
    pub description: String,
    pub script: String,
}

#[derive(Clone, Debug)]
struct DecodedInsn {
    address: u64,
    bytes: Vec<u8>,
    /// Masked AOB tokens (`Some(byte)` = exact match, `None` = `??` wildcard).
    masked: Vec<Option<u8>>,
    text: String,
    relocatable: bool,
    /// Execution never continues with the next instruction.
    ends_flow: bool,
    /// Filler between functions, never executed.
    padding: bool,
}

trait TemplateSource {
    fn bitness(&self) -> Result<u32>;
    fn read_available(&self, address: u64, max_len: usize) -> Result<Vec<u8>>;
    fn read_before(&self, address: u64, max_len: usize) -> Vec<u8>;
    fn modules(&self) -> Vec<Module>;
    fn aob_unique_in_module(&self, module: &str, pattern: &str) -> Result<Option<u64>>;
    fn aob_unique_global(&self, pattern: &str) -> Result<Option<u64>>;
}

struct SessionSource<'a> {
    session: &'a Session,
    progress: Progress,
}

impl TemplateSource for SessionSource<'_> {
    fn bitness(&self) -> Result<u32> {
        Ok((self.session.pointer_width()? * 8) as u32)
    }

    fn read_available(&self, address: u64, max_len: usize) -> Result<Vec<u8>> {
        self.session
            .read_available(address, max_len)?
            .with_context(|| format!("No readable code at {address:X}"))
    }

    fn read_before(&self, address: u64, max_len: usize) -> Vec<u8> {
        let want = max_len.min(address as usize);
        for len in (1..=want).rev() {
            if let Ok(bytes) = self.session.read_bytes(address - len as u64, len) {
                return bytes;
            }
        }
        Vec::new()
    }

    fn modules(&self) -> Vec<Module> {
        self.session.modules().unwrap_or_default()
    }

    fn aob_unique_in_module(&self, module: &str, pattern: &str) -> Result<Option<u64>> {
        self.session
            .aob_scan_module_unique(module, pattern, "", &self.progress)
    }

    fn aob_unique_global(&self, pattern: &str) -> Result<Option<u64>> {
        self.session
            // The same memory `aobscan` searches when the script is enabled.
            .aob_scan_unique(pattern, 0..u64::MAX, "", &self.progress)
    }
}

struct ImageSource<'a> {
    image: &'a MemoryImage,
    progress: Progress,
}

impl TemplateSource for ImageSource<'_> {
    fn bitness(&self) -> Result<u32> {
        Ok((self.image.width * 8) as u32)
    }

    fn read_available(&self, address: u64, max_len: usize) -> Result<Vec<u8>> {
        let slice = self
            .image
            .available(address)
            .with_context(|| format!("No readable code at {address:X}"))?;
        Ok(slice[..slice.len().min(max_len)].to_vec())
    }

    fn read_before(&self, address: u64, max_len: usize) -> Vec<u8> {
        self.image
            .bytes_before(address, max_len)
            .map(ToOwned::to_owned)
            .unwrap_or_default()
    }

    fn modules(&self) -> Vec<Module> {
        self.image.modules().to_vec()
    }

    fn aob_unique_in_module(&self, module: &str, pattern: &str) -> Result<Option<u64>> {
        self.image
            .aob_scan_module_unique(module, pattern, "", &self.progress)
    }

    fn aob_unique_global(&self, pattern: &str) -> Result<Option<u64>> {
        self.image
            .aob_scan_unique(pattern, 0..u64::MAX, "", &self.progress)
    }
}

fn ce_formatter() -> IntelFormatter {
    let mut formatter = IntelFormatter::new();
    let opts = formatter.options_mut();
    opts.set_hex_prefix("");
    opts.set_hex_suffix("");
    opts.set_uppercase_hex(true);
    opts.set_add_leading_zero_to_hex_numbers(false);
    opts.set_space_after_operand_separator(true);
    formatter
}

fn is_near_branch(insn: &IcedInstruction) -> bool {
    (0..insn.op_count()).any(|i| {
        matches!(
            insn.op_kind(i),
            OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64
        )
    })
}

fn ends_flow(insn: &IcedInstruction) -> bool {
    matches!(
        insn.mnemonic(),
        Mnemonic::Ret
            | Mnemonic::Retf
            | Mnemonic::Iret
            | Mnemonic::Iretd
            | Mnemonic::Iretq
            | Mnemonic::Jmp
            | Mnemonic::Int3
            | Mnemonic::Ud2
            | Mnemonic::Hlt
    )
}

/// `INJECT_<module>_<offset>`: different for every place of the game.
fn automatic_symbol(module: Option<&Module>, address: u64) -> String {
    let Some(module) = module else {
        return format!("INJECT_{address:X}");
    };
    let stem = module.name.split('.').next().unwrap_or_default();
    let stem: String = stem
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(32)
        .collect();
    format!("INJECT_{stem}_{:X}", address.saturating_sub(module.base))
}

/// Produce per-byte AOB mask for `insn`: wildcard relocation/ASLR-sensitive
/// branch targets, RIP-relative displacements, absolute 32/64-bit memory
/// addresses, and 64-bit immediates; keep opcodes and base-relative struct
/// displacements exact.
fn mask_instruction_bytes(
    decoder: &Decoder<'_>,
    insn: &IcedInstruction,
    bytes: &[u8],
) -> Vec<Option<u8>> {
    let mut masked: Vec<Option<u8>> = bytes.iter().copied().map(Some).collect();
    let co = decoder.get_constant_offsets(insn);

    let wildcard_range = |buf: &mut [Option<u8>], off: usize, size: usize| {
        if size > 0 {
            let end = off.saturating_add(size).min(buf.len());
            for slot in &mut buf[off.min(end)..end] {
                *slot = None;
            }
        }
    };

    if is_near_branch(insn) {
        if co.has_displacement() {
            wildcard_range(
                &mut masked,
                co.displacement_offset(),
                co.displacement_size(),
            );
        }
        if co.has_immediate() {
            wildcard_range(&mut masked, co.immediate_offset(), co.immediate_size());
        }
    }

    if insn.is_ip_rel_memory_operand() && co.has_displacement() {
        wildcard_range(
            &mut masked,
            co.displacement_offset(),
            co.displacement_size(),
        );
    }

    // Direct absolute memory operand with no base/index register (e.g. 32-bit `mov eax, [00403004]`).
    let has_abs_mem = (0..insn.op_count()).any(|i| insn.op_kind(i) == OpKind::Memory)
        && insn.memory_base() == Register::None
        && insn.memory_index() == Register::None
        && !insn.is_ip_rel_memory_operand();
    if has_abs_mem && co.has_displacement() && co.displacement_size() >= 4 {
        wildcard_range(
            &mut masked,
            co.displacement_offset(),
            co.displacement_size(),
        );
    }

    // 64-bit immediates (often pointers/addresses).
    if co.has_immediate() && co.immediate_size() >= 8 {
        wildcard_range(&mut masked, co.immediate_offset(), co.immediate_size());
    }

    masked
}

fn decode_stream(address: u64, bytes: &[u8], bitness: u32, max_bytes: usize) -> Vec<DecodedInsn> {
    let mut decoder = Decoder::with_ip(bitness, bytes, address, DecoderOptions::NONE);
    let mut formatter = ce_formatter();
    let mut raw = IcedInstruction::default();
    let mut out = Vec::new();
    let mut total = 0usize;

    while decoder.can_decode() && total < max_bytes {
        let start = decoder.position();
        decoder.decode_out(&mut raw);
        if raw.code() == Code::INVALID {
            break;
        }
        let len = raw.len();
        let Some(slice) = bytes.get(start..start + len) else {
            break;
        };
        let mut text = String::new();
        formatter.format(&raw, &mut text);
        let masked = mask_instruction_bytes(&decoder, &raw, slice);
        let relocatable = raw.is_ip_rel_memory_operand() || is_near_branch(&raw);
        out.push(DecodedInsn {
            address: raw.ip(),
            bytes: slice.to_vec(),
            masked,
            text,
            relocatable,
            ends_flow: ends_flow(&raw),
            padding: raw.mnemonic() == Mnemonic::Nop
                || slice.iter().all(|&b| b == 0xCC)
                || slice.iter().all(|&b| b == 0),
        });
        total += len;
    }
    out
}

fn format_hex_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(3).saturating_sub(1));
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let _ = write!(out, "{b:02X}");
    }
    out
}

fn format_aob_tokens(tokens: &[Option<u8>]) -> String {
    let mut out = String::with_capacity(tokens.len().saturating_mul(3).saturating_sub(1));
    for (i, tok) in tokens.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        match tok {
            Some(b) => {
                let _ = write!(out, "{b:02X}");
            }
            None => out.push_str("??"),
        }
    }
    out
}

fn find_containing_module(modules: &[Module], address: u64) -> Option<Module> {
    let end = modules.partition_point(|m| m.base <= address);
    modules[..end]
        .iter()
        .rev()
        .find(|m| address >= m.base && m.size > 0 && address - m.base < m.size)
        .cloned()
}

fn format_module_ref(name: &str) -> String {
    if name
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, ',' | '+' | '-' | '"' | '\''))
    {
        format!("\"{name}\"")
    } else {
        name.to_owned()
    }
}

fn format_module_offset(module: &Module, address: u64) -> String {
    let offset = address.saturating_sub(module.base);
    let mref = format_module_ref(&module.name);
    if offset == 0 {
        mref
    } else {
        format!("{mref}+{offset:X}")
    }
}

fn emit_nop_padding(out: &mut String, mut count: usize) {
    while count > 0 {
        if count == 1 {
            out.push_str("  nop\n");
            break;
        }
        // `nop 2`..`nop 9` have identical meaning in hex and decimal across both
        // Cheat Star and Cheat Engine.
        let step = count.min(9);
        let _ = writeln!(out, "  nop {step}");
        count -= step;
    }
}

fn format_original_code_lines(
    stolen: &[DecodedInsn],
    hook_expr: &str,
    bitness: u32,
) -> Vec<String> {
    let empty_syms = BTreeMap::new();
    let mut lines = Vec::with_capacity(stolen.len());
    let mut rel_off = 0usize;
    for insn in stolen {
        let site = if rel_off == 0 {
            hook_expr.to_owned()
        } else {
            format!("{hook_expr}+{rel_off:X}")
        };
        if insn.relocatable {
            lines.push(format!("  reassemble({site}) // {}", insn.text));
        } else if assemble_line(insn.address, &insn.text, bitness, &empty_syms).is_ok() {
            lines.push(format!("  {}", insn.text));
        } else {
            lines.push(format!(
                "  db {} // {}",
                format_hex_bytes(&insn.bytes),
                insn.text
            ));
        }
        rel_off += insn.bytes.len();
    }
    lines
}

fn synthesize_aob(
    source: &dyn TemplateSource,
    address: u64,
    bitness: u32,
    forward: &[DecodedInsn],
    module: Option<&Module>,
    min_bytes: usize,
    max_bytes: usize,
) -> Result<(String, usize, bool)> {
    let check_unique = |pattern: &str, expected_addr: u64| -> Result<bool> {
        let found = match module {
            Some(m) => source.aob_unique_in_module(&m.name, pattern)?,
            None => source.aob_unique_global(pattern)?,
        };
        Ok(found == Some(expected_addr))
    };

    // 1. Expand forward instruction-by-instruction starting at `address`.
    let mut tokens: Vec<Option<u8>> = Vec::new();
    let mut last_pattern = String::new();
    for insn in forward {
        if !tokens.is_empty() && tokens.len() + insn.masked.len() > max_bytes {
            break;
        }
        tokens.extend_from_slice(&insn.masked);
        if tokens.len() >= min_bytes {
            let pat = format_aob_tokens(&tokens);
            if check_unique(&pat, address)? {
                return Ok((pat, 0, true));
            }
            last_pattern = pat;
        }
    }
    if last_pattern.is_empty() && !tokens.is_empty() {
        last_pattern = format_aob_tokens(&tokens);
        if check_unique(&last_pattern, address)? {
            return Ok((last_pattern, 0, true));
        }
    }

    // 2. If still ambiguous, step backward up to MAX_BACKWARD_INSNS instructions
    //    and prepend their masked bytes until the combined AOB is unique.
    let before = source.read_before(address, MAX_BACKWARD_BYTES);
    if !before.is_empty() {
        let mut cur = address;
        let mut prefix_starts = Vec::new();
        for _ in 0..MAX_BACKWARD_INSNS {
            let tail_len = (cur - (address - before.len() as u64)) as usize;
            if tail_len == 0 {
                break;
            }
            let Some(prev) = previous_opcode_in_bytes(cur, &before[..tail_len], bitness) else {
                break;
            };
            prefix_starts.push(prev);
            cur = prev;
        }

        let base_before = address - before.len() as u64;
        for &start in &prefix_starts {
            let off_in_before = (start - base_before) as usize;
            let prefix_len = (address - start) as usize;
            let prefix_insns = decode_stream(start, &before[off_in_before..], bitness, prefix_len);
            let decoded_len: usize = prefix_insns.iter().map(|i| i.bytes.len()).sum();
            if decoded_len != prefix_len {
                continue;
            }
            let mut combined: Vec<Option<u8>> = Vec::with_capacity(prefix_len + tokens.len());
            for pi in &prefix_insns {
                combined.extend_from_slice(&pi.masked);
            }
            combined.extend_from_slice(&tokens);
            let pat = format_aob_tokens(&combined);
            if check_unique(&pat, start)? {
                return Ok((pat, prefix_len, true));
            }
        }
    }

    Ok((last_pattern, 0, false))
}

fn generate_from_source(
    source: &dyn TemplateSource,
    address: u64,
    options: &InjectionTemplateOptions,
) -> Result<InjectionTemplate> {
    ensure!(address != 0, "Hook address must be non-zero");
    let bitness = source.bitness()?;
    ensure!(
        matches!(bitness, 32 | 64),
        "Unsupported target bitness {bitness}"
    );
    let alloc_size = options.alloc_size.clamp(64, 65536);
    let min_aob = options.min_aob_bytes.clamp(MIN_HOOK_BYTES, 64);
    let max_aob = options.max_aob_bytes.clamp(min_aob, 96);

    let forward_bytes = source.read_available(address, MAX_READ_FORWARD)?;
    let forward = decode_stream(address, &forward_bytes, bitness, MAX_READ_FORWARD);
    ensure!(
        !forward.is_empty(),
        "No valid x86/x86-64 instruction at {address:X}"
    );

    // Collect minimal instruction-aligned prefix covering at least 5 bytes (`jmp rel32`).
    let mut stolen: Vec<DecodedInsn> = Vec::new();
    let mut stolen_len = 0usize;
    let mut code_end = None;
    for insn in &forward {
        // Code after a `ret` or `jmp` is reached from elsewhere: overwriting
        // it would crash whoever calls or jumps to it.
        if let Some(end) = code_end {
            ensure!(
                insn.padding,
                "The code at {address:X} ends after {end} bytes, too few for a {MIN_HOOK_BYTES}-byte jump. Choose an earlier instruction"
            );
        } else if insn.ends_flow {
            code_end = Some(stolen_len + insn.bytes.len());
        }
        stolen.push(insn.clone());
        stolen_len += insn.bytes.len();
        if stolen_len >= MIN_HOOK_BYTES {
            break;
        }
    }
    ensure!(
        stolen_len >= MIN_HOOK_BYTES,
        "Need at least {MIN_HOOK_BYTES} contiguous valid instruction bytes at {address:X} (decoded only {stolen_len})"
    );

    let stolen_bytes: Vec<u8> = stolen
        .iter()
        .flat_map(|i| i.bytes.iter().copied())
        .collect();
    let stolen_hex = format_hex_bytes(&stolen_bytes);
    let nop_padding = stolen_len - MIN_HOOK_BYTES;

    let modules = source.modules();
    let module = find_containing_module(&modules, address);
    let module_offset = module.as_ref().map(|m| format_module_offset(m, address));
    let site_comment = module_offset
        .clone()
        .unwrap_or_else(|| format!("{address:X}"));

    let automatic = automatic_symbol(module.as_ref(), address);
    let symbol = match options.symbol.trim() {
        "" => automatic.as_str(),
        name => name,
    };
    ensure!(
        super::identifier(symbol),
        "Invalid injection symbol name '{symbol}'"
    );

    let (aob_pattern, aob_offset, aob_unique) = match options.kind {
        InjectionKind::Aob => {
            let (pat, off, unique) = synthesize_aob(
                source,
                address,
                bitness,
                &forward,
                module.as_ref(),
                min_aob.max(stolen_len),
                max_aob.max(stolen_len),
            )?;
            if unique {
                (Some(pat), off, true)
            } else {
                (None, 0, false)
            }
        }
        InjectionKind::Code => (None, 0, false),
    };

    // A signature found in several places would hook the first of them, not
    // the chosen one. The fixed address, checked by `assert`, is exact.
    let kind = if aob_unique {
        InjectionKind::Aob
    } else {
        InjectionKind::Code
    };

    let hook_expr = match kind {
        InjectionKind::Aob => {
            if aob_offset == 0 {
                symbol.to_owned()
            } else {
                format!("{symbol}+{aob_offset:X}")
            }
        }
        InjectionKind::Code => site_comment.clone(),
    };

    let orig_lines = format_original_code_lines(&stolen, &hook_expr, bitness);

    let mut script = String::with_capacity(512);
    script.push_str("[ENABLE]\n");
    let _ = writeln!(script, "// Hook at {site_comment}");
    if kind != options.kind {
        script.push_str(
            "// No unique AOB signature here: this script uses the fixed address instead.\n",
        );
    }

    match kind {
        InjectionKind::Aob => {
            let pat = aob_pattern.as_deref().unwrap_or(&stolen_hex);
            if let Some(m) = &module {
                let mref = format_module_ref(&m.name);
                let _ = writeln!(script, "aobscanmodule({symbol},{mref},{pat})");
            } else {
                let _ = writeln!(script, "aobscan({symbol},{pat})");
            }
            let _ = writeln!(script, "alloc(newmem,{alloc_size},{hook_expr})\n");
        }
        InjectionKind::Code => {
            let _ = writeln!(script, "assert({hook_expr},{stolen_hex})");
            let _ = writeln!(script, "alloc(newmem,{alloc_size},{hook_expr})\n");
        }
    }

    script.push_str("label(code)\n");
    script.push_str("label(return)\n\n");
    script.push_str("newmem:\n");
    script.push_str("  // Your custom code here\n\n");
    script.push_str("code:\n");
    for line in &orig_lines {
        script.push_str(line);
        script.push('\n');
    }
    script.push_str("  jmp return\n\n");
    let _ = writeln!(script, "{hook_expr}:");
    script.push_str("  jmp newmem\n");
    emit_nop_padding(&mut script, nop_padding);
    script.push_str("return:\n");
    if kind == InjectionKind::Aob {
        let _ = writeln!(script, "registersymbol({symbol})");
    }

    script.push_str("\n[DISABLE]\n");
    let _ = writeln!(script, "{hook_expr}:");
    let _ = writeln!(script, "  db {stolen_hex}\n");
    if kind == InjectionKind::Aob {
        let _ = writeln!(script, "unregistersymbol({symbol})");
    }
    script.push_str("dealloc(newmem)\n");

    let description = match kind {
        InjectionKind::Aob => format!("AOB Injection ({site_comment})"),
        InjectionKind::Code => format!("Code Injection ({site_comment})"),
    };

    Ok(InjectionTemplate {
        address,
        kind,
        symbol: symbol.to_owned(),
        module: module.map(|m| m.name),
        module_offset,
        stolen_bytes,
        stolen_hex,
        nop_padding,
        aob_pattern,
        aob_offset,
        aob_unique,
        description,
        script,
    })
}

/// Generate an AOB Injection or Code Injection Auto Assembler template for a
/// live attached process.
pub fn generate_injection_template_session(
    session: &Session,
    address: u64,
    options: &InjectionTemplateOptions,
) -> Result<InjectionTemplate> {
    let src = SessionSource {
        session,
        progress: Progress::default(),
    };
    generate_from_source(&src, address, options)
}

/// Generate an AOB Injection or Code Injection Auto Assembler template for an
/// offline [`MemoryImage`].
pub fn generate_injection_template_image(
    image: &MemoryImage,
    address: u64,
    options: &InjectionTemplateOptions,
) -> Result<InjectionTemplate> {
    let src = ImageSource {
        image,
        progress: Progress::default(),
    };
    generate_from_source(&src, address, options)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compat::assembler::engine::{AaBackend, AaCheck, check_aa_script};

    struct CaveMockImageBackend<'a> {
        image: &'a MemoryImage,
        cave_addr: u64,
        progress: Progress,
    }

    impl AaBackend for CaveMockImageBackend<'_> {
        fn bitness(&self) -> Result<u32> {
            Ok((self.image.width * 8) as u32)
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
                    .aob_scan_module_first(m, pattern, "", &self.progress)?,
                None => self
                    .image
                    .aob_scan_first(pattern, 0..u64::MAX, "", &self.progress)?,
            };
            found.context("AOB pattern not found")
        }
        fn read_bytes(&self, address: u64, len: usize) -> Result<Vec<u8>> {
            self.image
                .bytes(address, len)
                .map(<[u8]>::to_vec)
                .context("unreadable")
        }
        fn read_available(&self, address: u64, limit: usize) -> Result<Vec<u8>> {
            let slice = self.image.available(address).context("unreadable")?;
            Ok(slice[..slice.len().min(limit)].to_vec())
        }
        fn is_writable(&self) -> bool {
            true
        }
        fn can_write(&self, _address: u64, _len: usize) -> Result<bool> {
            Ok(true)
        }
        fn write_bytes(&mut self, _address: u64, _data: &[u8]) -> Result<()> {
            Ok(())
        }
        fn resolve_symbol(&self, _name: &str) -> Option<u64> {
            None
        }
        fn check_remote_alloc(&self) -> Result<()> {
            Ok(())
        }
        fn allocate(&mut self, _size: usize, _near: Option<u64>) -> Result<u64> {
            Ok(self.cave_addr)
        }
        fn deallocate(&mut self, _address: u64, _size: usize) -> Result<()> {
            Ok(())
        }
    }

    fn make_image(hex: &str) -> MemoryImage {
        let json = format!(
            r#"{{
                "pointer_size": 8,
                "modules": [{{"name": "game.exe", "base": "1000", "size": "1000"}}],
                "segments": [{{"address": "1000", "bytes": "{hex}", "protection": "X"}}]
            }}"#
        );
        MemoryImage::parse(json.as_bytes()).unwrap()
    }

    #[test]
    fn generates_unique_aob_injection_with_reloc_wildcards_and_validates_in_aa_engine() {
        // 0x1000: 89 41 18                mov [rcx+18], eax           (3 B)
        // 0x1003: 8B 41 1C                mov eax, [rcx+1C]           (3 B) -> stolen = 6 B, nop = 1
        // 0x1006: 48 8B 05 20 00 00 00    mov rax, [rip+0x20]         (7 B -> disp wildcarded!)
        // 0x100D: E8 50 00 00 00          call 0x1062                 (5 B -> rel32 wildcarded!)
        // 0x1012: C3                      ret
        let img = make_image("89 41 18 8B 41 1C 48 8B 05 20 00 00 00 E8 50 00 00 00 C3");

        let tpl =
            generate_injection_template_image(&img, 0x1000, &InjectionTemplateOptions::default())
                .unwrap();

        assert_eq!(tpl.kind, InjectionKind::Aob);
        assert_eq!(tpl.stolen_bytes, vec![0x89, 0x41, 0x18, 0x8B, 0x41, 0x1C]);
        assert_eq!(tpl.nop_padding, 1);
        assert!(tpl.aob_unique, "expected unique AOB: {tpl:?}");
        assert_eq!(tpl.aob_offset, 0);
        let pat = tpl.aob_pattern.as_deref().unwrap();
        assert!(
            pat.starts_with("89 41 18 8B 41 1C 48 8B 05 ?? ?? ?? ??"),
            "expected RIP-relative displacement wildcarded, got: {pat}"
        );
        assert!(tpl.script.contains("aobscanmodule(INJECT_game_0,game.exe,"));
        assert!(tpl.script.contains("alloc(newmem,2048,INJECT_game_0)"));
        assert!(tpl.script.contains("  mov [rcx+18], eax"));
        assert!(tpl.script.contains("  mov eax, [rcx+1C]"));
        assert!(tpl.script.contains("  jmp newmem\n  nop\nreturn:"));
        assert!(tpl.script.contains("  db 89 41 18 8B 41 1C"));

        // Verify the generated script passes our own AA engine dry-run check!
        let mut backend = CaveMockImageBackend {
            image: &img,
            cave_addr: 0x2000,
            progress: Progress::default(),
        };
        let check: AaCheck = check_aa_script(&mut backend, &tpl.script, true);
        assert!(
            check.ok,
            "generated AOB template failed AA check: {:?}",
            check.error
        );
    }

    #[test]
    fn uses_reassemble_for_stolen_rip_relative_instruction_and_backward_context_when_duplicated() {
        // Two identical sequences at 0x1004 and 0x1020, distinguished only by preceding `push rbp` (55) vs `push rbx` (53).
        // 0x1000: 55 48 89 E5             push rbp; mov rbp, rsp
        // 0x1004: 48 8B 05 10 00 00 00    mov rax, [rip+0x10]   (7 B, RIP-relative!)
        // 0x100B: 83 C0 01                add eax, 1            (3 B)
        // 0x100E: C3                      ret                   (1 B)
        // 0x100F..0x101C: padding nops
        // 0x101C: 53 48 89 E5             push rbx; mov rbp, rsp
        // 0x1020: 48 8B 05 20 00 00 00    mov rax, [rip+0x20]   (same masked AOB!)
        // 0x1027: 83 C0 01                add eax, 1
        // 0x102A: C3                      ret
        let img = make_image(
            "55 48 89 E5 48 8B 05 10 00 00 00 83 C0 01 C3 \
             90 90 90 90 90 90 90 90 90 90 90 90 90 \
             53 48 89 E5 48 8B 05 20 00 00 00 83 C0 01 C3",
        );

        let tpl = generate_injection_template_image(
            &img,
            0x1004,
            &InjectionTemplateOptions {
                min_aob_bytes: 10,
                max_aob_bytes: 11, // force forward scan to match both copies so backward context kicks in
                ..InjectionTemplateOptions::default()
            },
        )
        .unwrap();

        assert!(
            tpl.aob_unique,
            "expected backward context to disambiguate: {tpl:?}"
        );
        assert!(tpl.aob_offset > 0, "expected non-zero aob_offset: {tpl:?}");
        assert!(
            tpl.script.contains("reassemble(INJECT_game_4+"),
            "expected reassemble for RIP-relative stolen instruction:\n{}",
            tpl.script
        );

        let mut backend = CaveMockImageBackend {
            image: &img,
            cave_addr: 0x2000,
            progress: Progress::default(),
        };
        let check = check_aa_script(&mut backend, &tpl.script, true);
        assert!(
            check.ok,
            "generated backward-context AOB template failed AA check: {:?}\n{}",
            check.error, tpl.script
        );
    }

    #[test]
    fn templates_for_different_places_register_different_names() {
        let img = make_image("89 41 18 8B 41 1C 31 C0 B9 34 12 00 00 89 51 28 8B 51 2C 31 D2 C3");
        let names: Vec<_> = [0x1000, 0x100D]
            .map(|at| {
                generate_injection_template_image(&img, at, &Default::default())
                    .unwrap()
                    .symbol
            })
            .into();
        assert_eq!(names, ["INJECT_game_0", "INJECT_game_D"]);
        let named = InjectionTemplateOptions {
            symbol: "health".into(),
            ..Default::default()
        };
        let tpl = generate_injection_template_image(&img, 0x1000, &named).unwrap();
        assert!(tpl.script.contains("registersymbol(health)"));
    }

    #[test]
    fn ambiguous_signature_falls_back_to_the_fixed_address() {
        let copy = "89 77 30 83 47 34 07 C3 ".repeat(20);
        let img = make_image(copy.trim());
        let tpl = generate_injection_template_image(&img, 0x1050, &Default::default()).unwrap();
        assert_eq!(tpl.kind, InjectionKind::Code);
        assert!(!tpl.aob_unique && tpl.aob_pattern.is_none());
        assert!(!tpl.script.contains("aobscan"), "{}", tpl.script);
        assert!(tpl.script.contains("assert(game.exe+50,"));
        assert!(tpl.script.contains("No unique AOB signature"));
    }

    #[test]
    fn hook_never_overwrites_the_code_after_a_return() {
        // mov [rdi],esi; ret, then another function or filler.
        let hook = |hex: &str| {
            generate_injection_template_image(&make_image(hex), 0x1000, &Default::default())
        };
        let err = hook("89 37 C3 89 77 04 B8 55 55 00 00 C3").unwrap_err();
        assert!(err.to_string().contains("ends after 3 bytes"), "{err}");
        assert!(hook("89 37 C3 CC 89 77 04 C3").is_err());
        assert!(hook("EB 10 89 77 04 C3").is_err());
        for filler in ["CC CC", "90 90", "00 00", "0F 1F 00"] {
            hook(&format!("89 37 C3 {filler} 89 77 04 C3")).unwrap();
        }
        // The return may be the last hooked instruction.
        hook("89 77 10 90 C3 89 77 04 C3").unwrap();
    }

    #[test]
    fn generates_code_injection_template_with_assert() {
        let img = make_image("89 41 18 8B 41 1C C3");
        let tpl = generate_injection_template_image(
            &img,
            0x1000,
            &InjectionTemplateOptions {
                kind: InjectionKind::Code,
                ..InjectionTemplateOptions::default()
            },
        )
        .unwrap();

        assert_eq!(tpl.kind, InjectionKind::Code);
        assert!(tpl.aob_pattern.is_none());
        assert!(tpl.script.contains("assert(game.exe,89 41 18 8B 41 1C)"));
        assert!(tpl.script.contains("alloc(newmem,2048,game.exe)"));
        assert!(!tpl.script.contains("registersymbol("));

        let mut backend = CaveMockImageBackend {
            image: &img,
            cave_addr: 0x2000,
            progress: Progress::default(),
        };
        let check = check_aa_script(&mut backend, &tpl.script, true);
        assert!(
            check.ok,
            "code injection failed AA check: {:?}",
            check.error
        );
    }
}
