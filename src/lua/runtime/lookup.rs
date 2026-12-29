//! Reverse lookups are scoped to one Lua run. Reuse resolved definitions
//! until a write, registration change or different set of AA aliases.
use super::{MemoryImage, Offline, OfflineTarget, Table, backend::Backend, identifier};
use mlua::{Error, Lua};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Names {
    registered: BTreeMap<String, String>,
    aliases: BTreeMap<String, String>,
    reverse: Option<BTreeMap<u64, String>>,
    work: usize,
}

impl Names {
    pub fn register(&mut self, key: &str, spelling: Option<String>) {
        if let Some(name) = spelling {
            self.registered.insert(key.to_owned(), name);
        } else {
            self.registered.remove(key);
        }
        self.invalidate();
    }

    pub fn spelling(&self, key: &str) -> Option<String> {
        self.registered.get(key).cloned()
    }

    pub fn invalidate(&mut self) {
        self.reverse = None;
    }

    fn exact(
        &mut self,
        table: &Table,
        state: &Offline,
        backend: Option<&Backend<'_>>,
        at: u64,
    ) -> mlua::Result<Option<String>> {
        if self.reverse.is_none() || self.aliases != state.aliases {
            // A single call can otherwise do unbounded native work inside
            // the Lua instruction hook. Charge for all candidate names.
            let count = state.symbols.len() + state.aliases.len() + table.symbols.len();
            if count > 131_072 - self.work {
                return Err(Error::runtime("Reverse symbol lookup limit exceeded"));
            }
            self.work += count;
            let mut reverse = BTreeMap::new();
            for (key, value) in &state.symbols {
                reverse
                    .entry(*value)
                    .or_insert_with(|| self.registered.get(key).unwrap_or(key).clone());
            }
            for key in state.aliases.keys().chain(table.symbols.keys()) {
                if !identifier(key) || key.bytes().all(|b| b.is_ascii_hexdigit()) {
                    continue;
                }
                let resolved = match backend {
                    Some(b) => b.resolve(table, OfflineTarget::Expression(key), state),
                    None => table.offline_address(OfflineTarget::Expression(key), state, None),
                };
                if let Ok(value) = resolved {
                    reverse
                        .entry(value)
                        .or_insert_with(|| table.symbol_spellings.get(key).unwrap_or(key).clone());
                }
            }
            self.aliases.clone_from(&state.aliases);
            self.reverse = Some(reverse);
        }
        Ok(self.reverse.as_ref().and_then(|r| r.get(&at)).cloned())
    }

    pub fn describe(
        &mut self,
        table: &Table,
        state: &Offline,
        backend: Option<&Backend<'_>>,
        at: u64,
        modules: bool,
        symbols: bool,
    ) -> mlua::Result<String> {
        if let Some(b) = backend {
            let width = b.width().map_err(Error::external)?;
            if width == 4 && at > u32::MAX as u64 {
                return Err(Error::runtime(if b.is_live() {
                    "Address exceeds target pointer width"
                } else {
                    "Address exceeds image pointer width"
                }));
            }
        }
        if symbols
            && at != 0
            && let Some(name) = self.exact(table, state, backend, at)?
        {
            return Ok(name);
        }
        if modules
            && let Some((mod_name, base)) = backend
                .map(|b| b.module_at(at))
                .transpose()
                .map_err(Error::external)?
                .flatten()
        {
            let key = mod_name.to_ascii_lowercase();
            // Quoting forces module resolution when a name could also be
            // hexadecimal, an expression or a symbol in the current scope.
            let mut name = if !identifier(&key)
                || key.bytes().all(|b| b.is_ascii_hexdigit())
                || table.symbols.contains_key(&key)
                || state.aliases.contains_key(&key)
                || state.symbols.contains_key(&key)
            {
                format!("\"{mod_name}\"")
            } else {
                mod_name
            };
            if at != base {
                name.push_str(&format!("+{:X}", at - base));
            }
            return Ok(name);
        }
        Ok(format!("{at:08X}"))
    }
}

pub(super) fn modules(lua: &Lua, memory: &MemoryImage) -> mlua::Result<mlua::Table> {
    let list = lua.create_table_with_capacity(memory.module_list.len(), 0)?;
    for m in &memory.module_list {
        let row = lua.create_table()?;
        row.set("Name", m.name.as_str())?;
        row.set("Address", m.base)?;
        row.set("Is64Bit", memory.width == 8)?;
        row.set("PathToFile", m.path.as_deref())?;
        row.set("Size", m.size)?;
        list.push(row)?;
    }
    Ok(list)
}

pub(super) fn region(
    lua: &Lua,
    memory: &MemoryImage,
    at: u64,
) -> mlua::Result<Option<mlua::Table>> {
    let Some((base, len, protect, kind)) = memory.region_at(at) else {
        return Ok(None);
    };
    let row = lua.create_table()?;
    row.set("BaseAddress", base)?;
    row.set("RegionSize", len)?;
    row.set("Protect", protect)?;
    row.set("Type", kind)?;
    Ok(Some(row))
}

/// Recover static operands from the encoded instruction, without evaluating
/// arbitrary opcode text or guessing values for registers we don't have.
fn operand(ip: &str, hex: &str, width: usize) -> Option<(u64, usize, bool)> {
    use iced_x86::{Decoder, DecoderOptions, OpKind, Register};
    if hex.len() > 64 || !hex.is_ascii() {
        return None;
    }
    let digits: Vec<_> = hex.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let (pairs, rem) = digits.as_chunks::<2>();
    if !rem.is_empty() || !(1..=15).contains(&pairs.len()) {
        return None;
    }
    let bytes = pairs
        .iter()
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect::<Option<Vec<_>>>()?;
    let at = u64::from_str_radix(ip, 16).ok()?;
    let insn = Decoder::with_ip((width * 8) as u32, &bytes, at, DecoderOptions::NONE).decode();
    if insn.is_invalid() || insn.len() != bytes.len() || insn.has_segment_prefix() {
        return None;
    }
    if matches!(
        insn.op0_kind(),
        OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64
    ) {
        return Some((insn.near_branch_target(), 4, true));
    }
    let target = if insn.is_ip_rel_memory_operand() {
        insn.ip_rel_memory_address()
    } else if insn.memory_base() == Register::None
        && insn.memory_index() == Register::None
        && insn.op_kinds().any(|kind| kind == OpKind::Memory)
    {
        insn.memory_displacement64()
    } else {
        return None;
    };
    Some((target, insn.memory_size().size(), false))
}

/// CE's data preview is heuristic. Keep reads bounded even for unterminated strings.
fn preview(data: &[u8], size: usize, opcode: &str) -> Option<String> {
    let printable = |b: &u8| (32..=126).contains(b);
    match size {
        1 => return Some(format!("{:02X}", data.first()?)),
        2 => return Some(format!("{:04X}", u16::from_le_bytes(*data.first_chunk()?))),
        8 if opcode.contains("qword ptr")
            || opcode.starts_with("fld ")
            || opcode.starts_with("movsd ") =>
        {
            return Some(format!(
                "(double){:.4}",
                f64::from_le_bytes(*data.first_chunk()?)
            ));
        }
        _ => {}
    }
    let first = *data.first_chunk::<4>()?;
    if first.iter().all(printable) {
        let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
        return Some(format!("\"{}\"", String::from_utf8_lossy(&data[..end])));
    }
    if data.len() >= 8
        && data[..8]
            .as_chunks::<2>()
            .0
            .iter()
            .all(|p| printable(&p[0]) && p[1] == 0)
    {
        let units: Vec<_> = data
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .take_while(|&n| n != 0)
            .collect();
        return Some(format!("\"\"{}\"\"", String::from_utf16_lossy(&units)));
    }
    let plausible = |f: f64| (0.0001..=100_000.).contains(&f.abs());
    let single = f32::from_le_bytes(first);
    if plausible(single.into()) || opcode.starts_with("movss ") || opcode.starts_with("fld ") {
        return Some(format!("(float){single:.4}"));
    }
    if let Some(bytes) = data.first_chunk() {
        let double = f64::from_le_bytes(*bytes);
        if plausible(double) {
            return Some(format!("(double){double:.4}"));
        }
    }
    None
}

pub(super) fn disassembly_extra(
    memory: &Backend<'_>,
    width: usize,
    address: &str,
    bytes: &str,
    opcode: &str,
    describe: impl Fn(u64) -> mlua::Result<String>,
) -> mlua::Result<Option<String>> {
    let Some((at, size, branch)) = operand(address, bytes, width) else {
        return Ok(None);
    };
    let limit = if branch {
        6
    } else if matches!(size, 1 | 2) {
        size
    } else {
        128
    };
    let Some(data) = memory.read_available(at, limit).map_err(Error::external)? else {
        return Ok(None);
    };
    if !branch && let Some(value) = preview(&data, size, opcode) {
        return Ok(Some(format!("[{value}]")));
    }
    // A direct call may lead to an indirect import jump. CE displays the
    // resolved name, with an arrow, instead of the bytes of the jump itself.
    if branch && data.starts_with(&[0xFF, 0x25]) {
        let Some(disp) = data[2..].first_chunk() else {
            return Ok(None);
        };
        let slot = if width == 8 {
            at.wrapping_add(6)
                .wrapping_add_signed(i32::from_le_bytes(*disp) as i64)
        } else {
            u32::from_le_bytes(*disp) as u64
        };
        let Some(pointer) = memory.read_bytes(slot, width).map_err(Error::external)? else {
            return Ok(None);
        };
        let mut raw = [0; 8];
        raw[..width].copy_from_slice(&pointer);
        return Ok(Some(format!("[->{}]", describe(u64::from_le_bytes(raw))?)));
    }
    let Some(dword) = data.first_chunk() else {
        return Ok(None);
    };
    let value = u32::from_le_bytes(*dword) as u64;
    let name = describe(value)?;
    if branch && name.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Ok(None);
    }
    Ok(Some(format!("[{name}]")))
}
