//! x86 and x86-64 disassembly powered by `iced-x86`.
use super::{AccessError, MemoryImage, Module, Session, Source};
use anyhow::{Context, Result, bail, ensure};
use iced_x86::{
    Code, Decoder, DecoderError, DecoderOptions, Formatter, Instruction as IcedInstruction,
    IntelFormatter, Mnemonic, OpKind,
};
use std::cell::OnceCell;

pub const MAX_DECODE_INSTRUCTIONS: usize = 4096;
pub const MAX_SESSION_INSTRUCTIONS: usize = 512;
const MAX_INSTRUCTION_LEN: usize = 15;
const MAX_READ_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Instruction {
    pub address: u64,
    /// False for a single undecodable data byte. Never treat it as an instruction.
    pub valid: bool,
    pub bytes: Vec<u8>,
    pub hex: String,
    pub text: String,
    pub branch_target: Option<u64>,
    pub symbol: Option<String>,
}

fn validate_bitness(bitness: u32) -> Result<()> {
    ensure!(
        matches!(bitness, 32 | 64),
        "Unsupported architecture bitness {bitness}; expected 32 or 64"
    );
    Ok(())
}

fn format_hex_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(3).saturating_sub(1));
    for (i, byte) in bytes.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02X}");
    }
    out
}

fn extract_branch_target(raw: &IcedInstruction) -> Option<u64> {
    if raw.mnemonic() != Mnemonic::Xbegin
        && matches!(
            raw.op0_kind(),
            OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64
        )
    {
        return Some(raw.near_branch_target());
    }
    if raw.is_ip_rel_memory_operand() {
        return Some(raw.ip_rel_memory_address());
    }
    None
}

fn format_module_symbol(name: &str, base: u64, target: u64) -> String {
    let offset = target.saturating_sub(base);
    if offset == 0 {
        name.to_owned()
    } else {
        format!("{name}+{offset:X}")
    }
}

pub(super) fn resolve_module_in(modules: &[Module], target: u64) -> Option<String> {
    let end = modules.partition_point(|m| m.base <= target);
    let module = modules[..end]
        .iter()
        .rev()
        .find(|m| target == m.base || (target >= m.base && target - m.base < m.size))?;
    Some(format_module_symbol(&module.name, module.base, target))
}

/// Decode up to `max_instructions` x86/x86-64 instructions from `bytes` starting at `address`.
/// Stops cleanly without emitting garbage if `bytes` ends mid-instruction (`DecoderError::NoMoreBytes`).
pub fn disassemble_bytes(
    address: u64,
    bytes: &[u8],
    bitness: u32,
    max_instructions: usize,
    resolver: impl Fn(u64) -> Option<String>,
) -> Result<Vec<Instruction>> {
    validate_bitness(bitness)?;
    ensure!(
        (1..=MAX_DECODE_INSTRUCTIONS).contains(&max_instructions),
        "Instruction count must be 1–{MAX_DECODE_INSTRUCTIONS}"
    );
    let mut decoder = Decoder::with_ip(bitness, bytes, address, DecoderOptions::NONE);
    let mut formatter = IntelFormatter::new();
    let mut raw = IcedInstruction::default();
    let mut instructions = Vec::with_capacity(max_instructions.min(bytes.len()));
    while decoder.can_decode() && instructions.len() < max_instructions {
        let offset = decoder.position();
        decoder.decode_out(&mut raw);
        if raw.code() == Code::INVALID {
            if decoder.last_error() == DecoderError::NoMoreBytes {
                break;
            }
            // iced may consume bytes belonging to the next instruction when
            // reporting an invalid encoding. Resynchronize one byte at a time.
            let at = raw.ip();
            let byte = bytes[offset];
            instructions.push(Instruction {
                address: at,
                valid: false,
                bytes: vec![byte],
                hex: format!("{byte:02X}"),
                text: format!("db {byte:02X}h"),
                branch_target: None,
                symbol: None,
            });
            decoder.set_position(offset + 1)?;
            decoder.set_ip(at.wrapping_add(1));
            continue;
        }
        let len = raw.len();
        let end = offset.saturating_add(len).min(bytes.len());
        let slice = &bytes[offset..end];
        let mut text = String::new();
        formatter.format(&raw, &mut text);
        let branch_target = extract_branch_target(&raw);
        let symbol = branch_target.and_then(&resolver);
        instructions.push(Instruction {
            address: raw.ip(),
            valid: true,
            bytes: slice.to_vec(),
            hex: format_hex_bytes(slice),
            text,
            branch_target,
            symbol,
        });
    }
    Ok(instructions)
}

/// Decode the first instruction in `bytes` at `address` and return its length (`1..=15`).
pub fn instruction_size_bytes(address: u64, bytes: &[u8], bitness: u32) -> Result<usize> {
    validate_bitness(bitness)?;
    ensure!(!bytes.is_empty(), "No instruction bytes available");
    let mut decoder = Decoder::with_ip(bitness, bytes, address, DecoderOptions::NONE);
    let mut raw = IcedInstruction::default();
    decoder.decode_out(&mut raw);
    if raw.code() == Code::INVALID && decoder.last_error() == DecoderError::NoMoreBytes {
        bail!("Truncated instruction at {address:X}");
    }
    ensure!(
        raw.code() != Code::INVALID,
        "Invalid instruction at {address:X}"
    );
    let len = raw.len();
    ensure!(
        (1..=MAX_INSTRUCTION_LEN).contains(&len),
        "Invalid decoded instruction length {len}"
    );
    Ok(len)
}

/// Format an instruction in Cheat Engine's `disassemble` string layout:
/// `"<HEX_ADDR> - <HEX_BYTES> - <OPCODE>"` with optional `" : <SYMBOL>"`.
pub fn format_ce_disassembly(insn: &Instruction) -> String {
    match &insn.symbol {
        Some(symbol) => format!(
            "{:08X} - {} - {} : {}",
            insn.address, insn.hex, insn.text, symbol
        ),
        None => format!("{:08X} - {} - {}", insn.address, insn.hex, insn.text),
    }
}

/// Split a Cheat Engine disassembled line into `(extraField, opcode, bytes, address)`,
/// matching Cheat Engine's `splitDisassembledString` Lua return order.
pub fn split_disassembled(line: &str) -> (String, String, String, String) {
    let Some((addr, rest)) = line.split_once(" - ") else {
        return (
            String::new(),
            line.trim().to_owned(),
            String::new(),
            String::new(),
        );
    };
    let address = addr.trim().to_ascii_uppercase();
    let (bytes, op_and_extra) = match rest.split_once(" - ") {
        Some((bytes, tail)) => (bytes.trim().to_owned(), tail),
        None => {
            return (
                String::new(),
                String::new(),
                rest.trim().to_owned(),
                address,
            );
        }
    };
    let (opcode, extra) = match op_and_extra.split_once(" : ") {
        Some((opcode, extra)) => (opcode.trim().to_owned(), extra.trim().to_owned()),
        None => (op_and_extra.trim().to_owned(), String::new()),
    };
    (extra, opcode, bytes, address)
}

/// Return `size` x86 NOP (`0x90`) bytes for `size` in `1..=15`.
pub fn nop_bytes(size: usize) -> Result<Vec<u8>> {
    ensure!(
        (1..=MAX_INSTRUCTION_LEN).contains(&size),
        "NOP size must be 1–{MAX_INSTRUCTION_LEN} bytes"
    );
    Ok(vec![0x90; size])
}

// Keep read_available's single-region contract for its other callers.
// Never skip a gap or synthesize bytes after an unreadable page.
fn instruction_window(
    source: &impl Source,
    maps: &str,
    address: u64,
    limit: usize,
) -> Result<Vec<u8>> {
    let mut buffer = vec![0; limit];
    let mut used = 0;
    for region in super::readable(maps) {
        let at = address + used as u64;
        if region.span.end <= at {
            continue;
        }
        if region.span.start > at {
            break;
        }
        let len = (region.span.end - at).min((limit - used) as u64) as usize;
        match source.fill(&mut buffer[used..used + len], at) {
            Ok(()) => used += len,
            Err(e) if used > 0 && matches!(e.raw_os_error(), Some(5 | 14)) => break,
            Err(e) => return Err(super::access::classify_at(e.into(), at)),
        }
        if used == limit {
            break;
        }
    }
    ensure!(used > 0, AccessError::Missing(address));
    buffer.truncate(used);
    Ok(buffer)
}

impl Session {
    /// A single instruction may straddle adjacent readable mappings.
    pub(crate) fn instruction_bytes(&self, address: u64, limit: usize) -> Result<Vec<u8>> {
        ensure!(
            (1..=MAX_INSTRUCTION_LEN).contains(&limit),
            "Invalid instruction window"
        );
        ensure!(address != 0, AccessError::Missing(address));
        self.process.check()?;
        let bytes = instruction_window(&self.memory, &self.process.maps()?, address, limit)?;
        self.process.check()?;
        Ok(bytes)
    }

    fn instruction_input(&self, address: u64, count: usize) -> Result<(u32, Vec<u8>, String)> {
        ensure!(
            (1..=MAX_SESSION_INSTRUCTIONS).contains(&count),
            "Instruction count must be 1–{MAX_SESSION_INSTRUCTIONS}"
        );
        ensure!(address != 0, AccessError::Missing(address));
        self.process.check()?;
        let maps = self.process.maps()?;
        let width = self
            .pointer_width_in(&maps)
            .context("Unknown target pointer width")?;
        let limit = (count * MAX_INSTRUCTION_LEN).min(MAX_READ_BYTES);
        let bytes = instruction_window(&self.memory, &maps, address, limit)?;
        Ok(((width * 8) as u32, bytes, maps))
    }

    /// Return the bitness used by this exact decode, without a second maps lookup.
    pub fn disassemble_with_bitness(
        &self,
        address: u64,
        count: usize,
    ) -> Result<(u32, Vec<Instruction>)> {
        let (bitness, bytes, maps) = self.instruction_input(address, count)?;
        let modules = OnceCell::new();
        let instructions = disassemble_bytes(address, &bytes, bitness, count, |target| {
            let modules =
                modules.get_or_init(|| super::modules::discover_modules(&self.memory, &maps));
            resolve_module_in(modules, target)
        })?;
        self.process.check()?;
        Ok((bitness, instructions))
    }

    /// Disassemble up to `count` (`1..=512`) instructions from the attached live process.
    pub fn disassemble(&self, address: u64, count: usize) -> Result<Vec<Instruction>> {
        self.disassemble_with_bitness(address, count)
            .map(|(_, rows)| rows)
    }

    /// Return the byte length (`1..=15`) of the instruction at `address`.
    pub fn instruction_size(&self, address: u64) -> Result<usize> {
        let (bitness, bytes, _) = self.instruction_input(address, 1)?;
        self.process.check()?;
        instruction_size_bytes(address, &bytes, bitness)
    }
}

impl MemoryImage {
    /// Disassemble up to `count` (`1..=512`) instructions from this offline image.
    pub fn disassemble(&self, address: u64, count: usize) -> Result<Vec<Instruction>> {
        ensure!(
            (1..=MAX_SESSION_INSTRUCTIONS).contains(&count),
            "Instruction count must be 1–{MAX_SESSION_INSTRUCTIONS}"
        );
        ensure!(address != 0, AccessError::Missing(address));
        let bitness = (self.width * 8) as u32;
        let limit = count
            .saturating_mul(MAX_INSTRUCTION_LEN)
            .min(MAX_READ_BYTES);
        let available = self
            .available(address)
            .ok_or(AccessError::Missing(address))?;
        let slice = &available[..available.len().min(limit)];
        disassemble_bytes(address, slice, bitness, count, |target| {
            self.module_at(target)
                .map(|m| format_module_symbol(&m.name, m.base, target))
        })
    }

    /// Return the byte length (`1..=15`) of the instruction at `address` in this offline image.
    pub fn instruction_size(&self, address: u64) -> Result<usize> {
        ensure!(address != 0, AccessError::Missing(address));
        let bitness = (self.width * 8) as u32;
        let available = self
            .available(address)
            .ok_or(AccessError::Missing(address))?;
        let slice = &available[..available.len().min(MAX_INSTRUCTION_LEN)];
        instruction_size_bytes(address, slice, bitness)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_x86_64_and_x86_32_with_branches_rip_relative_and_symbols() {
        // 0x1000: 55                   push rbp
        // 0x1001: 48 89 E5             mov rbp,rsp
        // 0x1004: 48 8B 05 10 00 00 00 mov rax,[rip+0x10] -> target 0x101B
        // 0x100B: E8 20 00 00 00       call 0x1030
        // 0x1010: 74 05                je 0x1017
        // 0x1012: C3                   ret
        let code64 = [
            0x55, 0x48, 0x89, 0xE5, 0x48, 0x8B, 0x05, 0x10, 0x00, 0x00, 0x00, 0xE8, 0x20, 0x00,
            0x00, 0x00, 0x74, 0x05, 0xC3,
        ];
        let insns = disassemble_bytes(0x1000, &code64, 64, 16, |target| {
            (0x1000..0x2000)
                .contains(&target)
                .then(|| format!("demo.exe+{:X}", target - 0x1000))
        })
        .unwrap();
        assert_eq!(insns.len(), 6);
        assert_eq!(insns[0].address, 0x1000);
        assert_eq!(insns[0].hex, "55");
        assert_eq!(insns[0].text, "push rbp");
        assert_eq!(insns[0].branch_target, None);
        assert_eq!(insns[1].address, 0x1001);
        assert_eq!(insns[1].hex, "48 89 E5");
        assert_eq!(insns[1].text, "mov rbp,rsp");
        assert_eq!(insns[2].address, 0x1004);
        assert_eq!(insns[2].branch_target, Some(0x101B));
        assert_eq!(insns[2].symbol.as_deref(), Some("demo.exe+1B"));
        assert_eq!(insns[3].address, 0x100B);
        assert_eq!(insns[3].branch_target, Some(0x1030));
        assert_eq!(insns[3].symbol.as_deref(), Some("demo.exe+30"));
        assert_eq!(insns[4].address, 0x1010);
        assert_eq!(insns[4].branch_target, Some(0x1017));
        assert_eq!(insns[4].symbol.as_deref(), Some("demo.exe+17"));
        assert_eq!(insns[5].address, 0x1012);
        assert_eq!(insns[5].text, "ret");

        // x86-32: 55 (push ebp), 89 E5 (mov ebp,esp), EB 02 (jmp +2 -> 0x401007), C3 (ret)
        let code32 = [0x55, 0x89, 0xE5, 0xEB, 0x02, 0xC3];
        let insns32 = disassemble_bytes(0x401000, &code32, 32, 10, |_| None).unwrap();
        assert_eq!(insns32.len(), 4);
        assert_eq!(insns32[0].text, "push ebp");
        assert_eq!(insns32[1].text, "mov ebp,esp");
        assert_eq!(insns32[2].branch_target, Some(0x401007));
        assert_eq!(insns32[3].text, "ret");
    }

    #[test]
    fn stops_cleanly_on_truncated_tail_and_validates_bounds() {
        // Complete `push rbp` (55) + `nop` (90) followed by truncated `call rel32` (E8 01 02).
        let truncated = [0x55, 0x90, 0xE8, 0x01, 0x02];
        let insns = disassemble_bytes(0x2000, &truncated, 64, 16, |_| None).unwrap();
        assert_eq!(insns.len(), 2);
        assert_eq!(insns[0].text, "push rbp");
        assert_eq!(insns[1].text, "nop");

        assert!(instruction_size_bytes(0x2000, &[0xE8, 0x01], 64).is_err());
        assert_eq!(
            instruction_size_bytes(0x2000, &[0x48, 0x89, 0xE5], 64).unwrap(),
            3
        );
        assert!(disassemble_bytes(0x2000, &[0x90], 16, 1, |_| None).is_err());
        assert!(disassemble_bytes(0x2000, &[0x90], 64, 0, |_| None).is_err());
        assert!(
            disassemble_bytes(0x2000, &[0x90], 64, MAX_DECODE_INSTRUCTIONS + 1, |_| None).is_err()
        );
    }

    #[test]
    fn invalid_encoding_is_data_and_preserves_the_next_opcode() {
        let bytes = [0x06, 0x90, 0xE8, 0x01];
        let rows = disassemble_bytes(0x1000, &bytes, 64, 3, |_| None).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(!rows[0].valid);
        assert_eq!(rows[0].bytes, [0x06]);
        assert_eq!(rows[0].branch_target, None);
        assert!(rows[1].valid);
        assert_eq!(rows[1].address, 0x1001);
        assert_eq!(rows[1].text, "nop");
        assert!(instruction_size_bytes(0x1000, &bytes, 64).is_err());
        assert_eq!(instruction_size_bytes(0x1000, &bytes, 32).unwrap(), 1);
    }

    #[test]
    fn instruction_window_stops_at_gaps_and_excluded_regions() {
        let image = MemoryImage::parse(
            br#"{"pointer_size":8,"segments":[
          {"address":"1003","bytes":"48"},{"address":"1004","bytes":"89 E5 90 C3"}
        ]}"#,
        )
        .unwrap();
        let maps = "1000-1004 rw-p 0 00:00 0\n1004-1008 r--p 0 00:00 0";
        let bytes = instruction_window(&image, maps, 0x1003, 15).unwrap();
        assert_eq!(bytes, [0x48, 0x89, 0xe5, 0x90, 0xc3]);
        assert_eq!(
            instruction_size_bytes(0x1003, &bytes, 64).unwrap(),
            image.instruction_size(0x1003).unwrap()
        );
        for excluded in ["---p", "--xp"] {
            let maps = maps.replace("r--p", excluded);
            assert_eq!(
                instruction_window(&image, &maps, 0x1003, 15).unwrap(),
                [0x48]
            );
            assert!(instruction_window(&image, &maps, 0x1004, 15).is_err());
        }
    }

    #[test]
    fn ce_format_split_order_and_nop_bytes() {
        let insn = Instruction {
            address: 0x0040_1000,
            valid: true,
            bytes: vec![0xE8, 0x10, 0x00, 0x00, 0x00],
            hex: "E8 10 00 00 00".into(),
            text: "call 0000000000401015h".into(),
            branch_target: Some(0x0040_1015),
            symbol: Some("game.exe+1015".into()),
        };
        let line = format_ce_disassembly(&insn);
        assert_eq!(
            line,
            "00401000 - E8 10 00 00 00 - call 0000000000401015h : game.exe+1015"
        );
        // Exact CE splitDisassembledString return order: (extra, opcode, bytes, address)
        let (extra, opcode, bytes, address) = split_disassembled(&line);
        assert_eq!(extra, "game.exe+1015");
        assert_eq!(opcode, "call 0000000000401015h");
        assert_eq!(bytes, "E8 10 00 00 00");
        assert_eq!(address, "00401000");

        let plain = Instruction {
            symbol: None,
            ..insn
        };
        let (extra2, opcode2, bytes2, address2) =
            split_disassembled(&format_ce_disassembly(&plain));
        assert_eq!(extra2, "");
        assert_eq!(opcode2, "call 0000000000401015h");
        assert_eq!(bytes2, "E8 10 00 00 00");
        assert_eq!(address2, "00401000");

        assert_eq!(nop_bytes(1).unwrap(), vec![0x90]);
        assert_eq!(nop_bytes(5).unwrap(), vec![0x90; 5]);
        assert_eq!(nop_bytes(15).unwrap(), vec![0x90; 15]);
        assert!(nop_bytes(0).is_err());
        assert!(nop_bytes(16).is_err());
    }

    #[test]
    fn memory_image_disassemble_and_instruction_size_parity() {
        let img = MemoryImage::parse(
            br#"{
                "pointer_size": 8,
                "modules": [{"name": "demo.exe", "base": "1000", "size": "1000"}],
                "segments": [{
                    "address": "1000",
                    "bytes": "48 89 E5 E8 10 00 00 00 C3",
                    "protection": "X"
                }]
            }"#,
        )
        .unwrap();
        let insns = img.disassemble(0x1000, 8).unwrap();
        assert_eq!(insns.len(), 3);
        assert_eq!(insns[0].text, "mov rbp,rsp");
        assert_eq!(insns[1].branch_target, Some(0x1018));
        assert_eq!(insns[1].symbol.as_deref(), Some("demo.exe+18"));
        assert_eq!(insns[2].text, "ret");
        assert_eq!(img.instruction_size(0x1000).unwrap(), 3);
        assert_eq!(img.instruction_size(0x1003).unwrap(), 5);
        assert_eq!(img.instruction_size(0x1008).unwrap(), 1);
        assert_eq!(
            img.disassemble(0x9000, 4)
                .unwrap_err()
                .downcast_ref::<AccessError>(),
            Some(&AccessError::Missing(0x9000))
        );
        assert!(img.disassemble(0x1000, 0).is_err());
        assert!(
            img.disassemble(0x1000, MAX_SESSION_INSTRUCTIONS + 1)
                .is_err()
        );
    }
}
