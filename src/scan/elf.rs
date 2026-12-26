//! Exported symbols of a loaded 64-bit ELF module, read from its memory.
use super::Session;
use anyhow::{Context, Result, ensure};

const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const DT_HASH: u64 = 4;
const DT_STRTAB: u64 = 5;
const DT_SYMTAB: u64 = 6;
const DT_STRSZ: u64 = 10;
const DT_GNU_HASH: u64 = 0x6FFF_FEF5;
const SYMBOL: usize = 24;
const MAX_SYMBOLS: usize = 1 << 20;
const MAX_STRINGS: u64 = 64 << 20;

fn dword(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}
/// Big modules have more names than one read may return.
fn read(session: &Session, at: u64, len: usize) -> Result<Vec<u8>> {
    const PART: usize = 1 << 20;
    let mut bytes = Vec::with_capacity(len);
    while bytes.len() < len {
        let part = PART.min(len - bytes.len());
        bytes.extend(session.read_bytes(at + bytes.len() as u64, part)?);
    }
    Ok(bytes)
}

fn qword(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

/// Number of entries in the symbol table, which only the hash tables tell.
fn count(session: &Session, hash: Option<u64>, gnu: Option<u64>) -> Result<usize> {
    if let Some(at) = hash {
        return Ok(dword(&session.read_bytes(at, 8)?, 4) as usize);
    }
    let at = gnu.context("Module has no symbol hash table")?;
    let head = session.read_bytes(at, 16)?;
    let [buckets, first, bloom] = [0, 4, 8].map(|i| dword(&head, i) as usize);
    ensure!(
        (1..=MAX_SYMBOLS).contains(&buckets) && bloom <= MAX_SYMBOLS,
        "Invalid symbol hash table"
    );
    let table = at + 16 + bloom as u64 * 8;
    let last = session
        .read_bytes(table, buckets * 4)?
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| dword(b, 0) as usize)
        .max()
        .unwrap_or(0);
    if last < first {
        return Ok(first);
    }
    // The chain of the last bucket ends with an odd entry.
    let chains = table + buckets as u64 * 4;
    let mut index = last;
    loop {
        ensure!(index < MAX_SYMBOLS, "Invalid symbol hash table");
        let word = session.read_bytes(chains + (index - first) as u64 * 4, 4)?;
        index += 1;
        if dword(&word, 0) & 1 == 1 {
            return Ok(index);
        }
    }
}

/// Where the functions called `names` are. One name can have several versions.
pub(super) fn functions(session: &Session, base: u64, names: &[&str]) -> Result<Vec<Vec<u64>>> {
    let header = session.read_bytes(base, 64)?;
    ensure!(
        header.starts_with(b"\x7fELF\x02\x01"),
        "Expected a 64-bit ELF module"
    );
    let (start, size) = (qword(&header, 32), 56);
    let number = usize::from(u16::from_le_bytes([header[56], header[57]]));
    ensure!((1..=64).contains(&number), "Invalid ELF header");
    let table = session.read_bytes(base + start, number * size)?;
    let rows: Vec<&[u8]> = table.chunks_exact(size).collect();
    let first = rows.iter().filter(|r| dword(r, 0) == PT_LOAD);
    let first = first.map(|r| qword(r, 16)).min().context("Invalid ELF")?;
    let bias = base.wrapping_sub(first & !0xFFF);
    let dynamic = rows
        .iter()
        .find(|r| dword(r, 0) == PT_DYNAMIC)
        .context("Module has no dynamic section")?;
    let len = qword(dynamic, 40).min(64 * 1024) as usize & !15;
    let entries = session.read_bytes(bias.wrapping_add(qword(dynamic, 16)), len)?;
    let find = |tag: u64| {
        let mut rows = entries.as_chunks::<16>().0.iter();
        let value = rows
            .find(|r| qword(&r[..], 0) == tag)
            .map(|r| qword(r, 8))?;
        // The loader turns offsets into addresses, but not in every module.
        let pointer = tag != DT_STRSZ && value < base;
        Some(if pointer {
            bias.wrapping_add(value)
        } else {
            value
        })
    };
    let symbols = find(DT_SYMTAB).context("Module has no symbols")?;
    let strings = find(DT_STRTAB).context("Module has no symbols")?;
    let length = find(DT_STRSZ).context("Module has no symbols")?;
    ensure!(length <= MAX_STRINGS, "Symbol names are too long");
    let count = count(session, find(DT_HASH), find(DT_GNU_HASH))?;
    ensure!(count <= MAX_SYMBOLS, "Too many symbols");
    let symbols = read(session, symbols, count * SYMBOL)?;
    let strings = read(session, strings, length as usize)?;
    let mut found = vec![Vec::new(); names.len()];
    for row in symbols.as_chunks::<SYMBOL>().0 {
        let (kind, section, value) = (row[4] & 15, row[6..8] != [0, 0], qword(row, 8));
        // Only defined functions with one fixed implementation.
        if kind != 2 || !section || value == 0 {
            continue;
        }
        let Some(name) = strings.get(dword(row, 0) as usize..) else {
            continue;
        };
        for (name_wanted, list) in names.iter().zip(&mut found) {
            if name.starts_with(name_wanted.as_bytes()) && name.get(name_wanted.len()) == Some(&0) {
                let address = bias.wrapping_add(value);
                if !list.contains(&address) {
                    list.push(address);
                }
            }
        }
    }
    Ok(found)
}
