//! In-memory ELF32/ELF64 and PE32/PE64 module header parsing and discovery.
//! All headers are read directly from target memory; untrusted process paths are never opened.
use super::{AccessError, Session};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    ops::Range,
    os::unix::fs::FileExt,
};

const MAX_IMAGE_SIZE: u64 = 0x8000_0000;
const MIN_IMAGE_SIZE: u64 = 0x1000;
const MAX_PE_LFANEW: u64 = 0x10_0000;
const MAX_ELF_PHNUM: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModuleFormat {
    Elf,
    Pe,
    Mapped,
}

impl ModuleFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Elf => "ELF",
            Self::Pe => "PE",
            Self::Mapped => "Mapped",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Module {
    pub name: String,
    pub base: u64,
    pub size: u64,
    pub format: ModuleFormat,
    pub pointer_width: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PeInfo {
    pub size: u64,
    pub width: usize,
    pub is_dll: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ElfInfo {
    pub size: Option<u64>,
    pub width: usize,
}

fn read_u16_le(buf: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([buf[offset], buf[offset + 1]])
}

fn read_u32_le(buf: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        buf[offset],
        buf[offset + 1],
        buf[offset + 2],
        buf[offset + 3],
    ])
}

fn read_u64_le(buf: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes([
        buf[offset],
        buf[offset + 1],
        buf[offset + 2],
        buf[offset + 3],
        buf[offset + 4],
        buf[offset + 5],
        buf[offset + 6],
        buf[offset + 7],
    ])
}

/// Inspect a PE32/PE64 image header directly from mapped memory.
pub(super) fn inspect_pe(file: &File, span: &Range<u64>) -> Option<PeInfo> {
    let available = span.end.checked_sub(span.start)?;
    if available < 64 {
        return None;
    }
    let mut dos = [0u8; 64];
    file.read_exact_at(&mut dos, span.start).ok()?;
    if &dos[..2] != b"MZ" {
        return None;
    }
    let e_lfanew = read_u32_le(&dos, 60) as u64;
    if !(64..=MAX_PE_LFANEW).contains(&e_lfanew) {
        return None;
    }
    let need = e_lfanew.checked_add(88)?;
    if need > available {
        return None;
    }
    let pe_at = span.start.checked_add(e_lfanew)?;
    let mut head = [0u8; 88];
    file.read_exact_at(&mut head, pe_at).ok()?;
    if &head[..4] != b"PE\0\0" {
        return None;
    }
    let machine = read_u16_le(&head, 4);
    let sections = read_u16_le(&head, 6);
    let opt_size = read_u16_le(&head, 20);
    let chars = read_u16_le(&head, 22);
    let magic = read_u16_le(&head, 24);
    if !(1..=96).contains(&sections) || opt_size < 64 || (chars & 0x0002) == 0 {
        return None;
    }
    let width = match (machine, magic) {
        (0x014C, 0x010B) => 4,
        (0x8664, 0x020B) => 8,
        _ => return None,
    };
    let size_of_image = read_u32_le(&head, 80) as u64;
    let size_of_headers = read_u32_le(&head, 84) as u64;
    if !(MIN_IMAGE_SIZE..=MAX_IMAGE_SIZE).contains(&size_of_image) {
        return None;
    }
    let min_headers = e_lfanew
        .checked_add(24)?
        .checked_add(u64::from(opt_size))?
        .checked_add(u64::from(sections) * 40)?;
    if size_of_headers < min_headers
        || size_of_headers > size_of_image
        || size_of_headers > available
    {
        return None;
    }
    span.start.checked_add(size_of_image)?;
    Some(PeInfo {
        size: size_of_image,
        width,
        is_dll: (chars & 0x2000) != 0,
    })
}

/// Whether a PE32 image is .NET code that runs in 64-bit programs as well, so
/// that its header does not tell how wide the program's pointers are.
pub(super) fn is_neutral_dotnet(file: &File, base: u64, windows: bool) -> bool {
    let word = |at: u64| {
        let mut word = [0; 4];
        file.read_exact_at(&mut word, at).ok()?;
        Some(u32::from_le_bytes(word))
    };
    let header = || {
        let pe = base + u64::from(word(base + 60)?);
        let magic = word(pe + 24)? as u16;
        // Entry 14 of the data directories describes .NET code.
        let rva = word(pe + 24 + 96 + 14 * 8)?;
        (magic == 0x010B && rva != 0).then_some(rva)
    };
    let Some(rva) = header() else {
        return false;
    };
    // Native Mono loads the file as it is and ignores these flags.
    !windows || word(base + u64::from(rva) + 16).is_some_and(|flags| flags & 3 == 1)
}

fn align_down_4k(addr: u64) -> u64 {
    addr & !0xfff
}

fn align_up_4k(addr: u64) -> Option<u64> {
    Some(addr.checked_add(0xfff)? & !0xfff)
}

/// Inspect an ELF32/ELF64 header and `PT_LOAD` program headers directly from mapped memory.
pub(super) fn inspect_elf(file: &File, span: &Range<u64>) -> Option<ElfInfo> {
    let available = span.end.checked_sub(span.start)?;
    if available < 52 {
        return None;
    }
    let mut ident = [0u8; 16];
    file.read_exact_at(&mut ident, span.start).ok()?;
    if &ident[..4] != b"\x7fELF" || ident[5] != 1 {
        return None;
    }
    let (width, header_len, min_phentsize) = match ident[4] {
        1 => (4usize, 52usize, 32usize),
        2 => (8usize, 64usize, 56usize),
        _ => return None,
    };
    if available < header_len as u64 {
        return None;
    }
    let mut ehdr = [0u8; 64];
    file.read_exact_at(&mut ehdr[..header_len], span.start)
        .ok()?;
    let (e_phoff, e_phentsize, e_phnum) = if width == 4 {
        (
            read_u32_le(&ehdr, 28) as u64,
            read_u16_le(&ehdr, 42) as usize,
            read_u16_le(&ehdr, 44) as usize,
        )
    } else {
        (
            read_u64_le(&ehdr, 32),
            read_u16_le(&ehdr, 54) as usize,
            read_u16_le(&ehdr, 56) as usize,
        )
    };
    let size = parse_elf_pt_load(
        file,
        span,
        available,
        width,
        e_phoff,
        e_phentsize,
        min_phentsize,
        e_phnum,
    );
    Some(ElfInfo { size, width })
}

#[allow(clippy::too_many_arguments)]
fn parse_elf_pt_load(
    file: &File,
    span: &Range<u64>,
    available: u64,
    width: usize,
    e_phoff: u64,
    e_phentsize: usize,
    min_phentsize: usize,
    e_phnum: usize,
) -> Option<u64> {
    if e_phoff == 0
        || e_phnum == 0
        || e_phnum > MAX_ELF_PHNUM
        || e_phentsize < min_phentsize
        || e_phentsize > 128
    {
        return None;
    }
    let table_len = e_phentsize.checked_mul(e_phnum)?;
    let need = e_phoff.checked_add(table_len as u64)?;
    if need > available {
        return None;
    }
    let ph_at = span.start.checked_add(e_phoff)?;
    let mut table = vec![0u8; table_len];
    file.read_exact_at(&mut table, ph_at).ok()?;

    let mut min_start = u64::MAX;
    let mut max_end = 0u64;
    let mut found = false;
    for chunk in table.chunks_exact(e_phentsize) {
        let p_type = read_u32_le(chunk, 0);
        if p_type != 1 {
            continue;
        }
        let (p_vaddr, p_memsz) = if width == 4 {
            (read_u32_le(chunk, 8) as u64, read_u32_le(chunk, 20) as u64)
        } else {
            (read_u64_le(chunk, 16), read_u64_le(chunk, 40))
        };
        if p_memsz == 0 {
            continue;
        }
        let start = align_down_4k(p_vaddr);
        let end = align_up_4k(p_vaddr.checked_add(p_memsz)?)?;
        min_start = min_start.min(start);
        max_end = max_end.max(end);
        found = true;
    }
    if !found {
        return None;
    }
    let total = max_end.checked_sub(min_start)?;
    if !(MIN_IMAGE_SIZE..=MAX_IMAGE_SIZE).contains(&total) {
        return None;
    }
    span.start.checked_add(total)?;
    Some(total)
}

#[derive(Clone, Debug)]
struct FileMapping {
    start: u64,
    end: u64,
    offset: u64,
    exec: bool,
}

#[derive(Clone, Debug)]
struct Candidate {
    name: String,
    base: u64,
    size: u64,
    format: ModuleFormat,
    pointer_width: Option<usize>,
}

fn parse_hex(s: &str) -> Option<u64> {
    u64::from_str_radix(s, 16).ok()
}

// A header may cross a protection boundary, but never a gap, another
// file, a second view, or a discontinuity in the file offsets. The loaded
// image size is independent of this prefix (e.g. anonymous PE .bss).
fn file_prefix(mappings: &[FileMapping], base: u64) -> Range<u64> {
    let pos = mappings.partition_point(|m| m.start < base);
    let mut end = base;
    for m in &mappings[pos..] {
        if m.start != end || m.offset != end - base {
            break;
        }
        end = m.end;
    }
    base..end
}

/// Discover mapped modules from `/proc/<pid>/maps` and inspect PE32/PE64 & ELF32/ELF64 headers
/// directly from target memory.
pub(super) fn discover_modules(memory: &File, maps: &str) -> Vec<Module> {
    type FileId<'a> = (&'a str, &'a str, &'a str);

    let mut anon_exec: Vec<Range<u64>> = Vec::new();
    let mut per_file: BTreeMap<FileId<'_>, Vec<FileMapping>> = BTreeMap::new();
    let mut offset_zero: BTreeMap<FileId<'_>, Vec<(String, u64)>> = BTreeMap::new();

    for line in maps.lines() {
        let mut head = line.split_whitespace();
        let Some((lo, hi)) = head.next().and_then(|r| r.split_once('-')) else {
            continue;
        };
        let (Some(flags), Some(offset_str), Some(dev), Some(inode)) =
            (head.next(), head.next(), head.next(), head.next())
        else {
            continue;
        };
        if !flags.starts_with('r') {
            continue;
        }
        let (Some(start), Some(end), Some(offset)) =
            (parse_hex(lo), parse_hex(hi), parse_hex(offset_str))
        else {
            continue;
        };
        if start >= end {
            continue;
        }
        let exec = flags.as_bytes().get(2) == Some(&b'x');
        let rest_path = line.split_once('/').map(|(_, p)| p);
        if let Some(raw_path) = rest_path {
            if raw_path.starts_with("dev/") {
                continue;
            }
            if inode == "0" {
                continue;
            }
            let clean_path = raw_path.strip_suffix(" (deleted)").unwrap_or(raw_path);
            let name = clean_path.rsplit('/').next().unwrap_or("");
            if name.is_empty() {
                continue;
            }
            let id = (dev, inode, clean_path);
            per_file.entry(id).or_default().push(FileMapping {
                start,
                end,
                offset,
                exec,
            });
            if offset == 0 {
                offset_zero
                    .entry(id)
                    .or_default()
                    .push((name.to_owned(), start));
            }
        } else {
            let tail = head.next().unwrap_or("");
            if tail.starts_with("[vvar") {
                continue;
            }
            if exec && inode == "0" && tail.is_empty() {
                anon_exec.push(start..end);
            }
        }
    }

    let mut modules = Vec::new();
    for (id, views) in offset_zero {
        let mappings = per_file.get(&id).map(Vec::as_slice).unwrap_or(&[]);
        let exact_code_bases: BTreeSet<u64> = mappings
            .iter()
            .filter(|m| m.exec)
            .filter_map(|m| m.start.checked_sub(m.offset))
            .collect();

        let candidates: Vec<Candidate> = views
            .into_iter()
            .map(|(name, base)| {
                let readable = file_prefix(mappings, base);
                let fallback = readable.end - base;
                if let Some(pe) = inspect_pe(memory, &readable) {
                    Candidate {
                        name,
                        base,
                        size: pe.size,
                        format: ModuleFormat::Pe,
                        pointer_width: Some(pe.width),
                    }
                } else if let Some(elf) = inspect_elf(memory, &readable) {
                    Candidate {
                        name,
                        base,
                        size: elf.size.unwrap_or(fallback),
                        format: ModuleFormat::Elf,
                        pointer_width: Some(elf.width),
                    }
                } else {
                    Candidate {
                        name,
                        base,
                        size: fallback,
                        format: ModuleFormat::Mapped,
                        pointer_width: None,
                    }
                }
            })
            .collect();

        let selected = disambiguate_same_file(candidates, mappings, &exact_code_bases, &anon_exec);
        for c in selected {
            modules.push(Module {
                name: c.name,
                base: c.base,
                size: c.size,
                format: c.format,
                pointer_width: c.pointer_width,
            });
        }
    }

    modules.sort_by(|a, b| {
        a.base.cmp(&b.base).then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });
    modules
}

fn disambiguate_same_file(
    candidates: Vec<Candidate>,
    mappings: &[FileMapping],
    exact_code_bases: &BTreeSet<u64>,
    anon_exec: &[Range<u64>],
) -> Vec<Candidate> {
    if candidates.len() <= 1 {
        return candidates;
    }

    // Prefer valid parsed PE/ELF header views over raw unparsed views of the same file.
    let parsed: Vec<Candidate> = candidates
        .iter()
        .filter(|c| c.format != ModuleFormat::Mapped)
        .cloned()
        .collect();
    if parsed.len() == 1 {
        return parsed;
    }
    if parsed.len() > 1 {
        // When the same PE/ELF file is mapped both as a loaded image and as a raw data view,
        // both offset-0 headers parse identically. Prefer the unique view whose computed image
        // span contains an executable mapping of the same file (handles PE RVA != PointerToRawData).
        // The next offset-zero view starts a new image. Its code cannot
        // corroborate the preceding raw view even if SizeOfImage overlaps.
        let view_end = |c: &Candidate| {
            let next = candidates.partition_point(|v| v.base <= c.base);
            let end = c.base.saturating_add(c.size);
            candidates.get(next).map_or(end, |v| v.base.min(end))
        };
        let has_same_file_code = |c: &Candidate| {
            let end = view_end(c);
            mappings
                .iter()
                .any(|m| m.exec && m.start >= c.base && m.start < end)
        };
        let same_file_hits: Vec<Candidate> = parsed
            .iter()
            .filter(|c| has_same_file_code(c))
            .cloned()
            .collect();
        if same_file_hits.len() == 1 {
            return same_file_hits;
        }
        if same_file_hits.is_empty() {
            let has_anon_code = |c: &Candidate| {
                c.format == ModuleFormat::Pe && {
                    let end = view_end(c);
                    anon_exec.iter().any(|r| r.start >= c.base && r.start < end)
                }
            };
            let anon_hits: Vec<Candidate> = parsed
                .iter()
                .filter(|c| has_anon_code(c))
                .cloned()
                .collect();
            if anon_hits.len() == 1 {
                return anon_hits;
            }
        }
        return parsed;
    }

    // All views are ModuleFormat::Mapped: prefer the unique view corroborated by
    // a same-file executable segment at `exec_start - exec_offset == base`.
    let corroborated: Vec<Candidate> = candidates
        .iter()
        .filter(|c| exact_code_bases.contains(&c.base))
        .cloned()
        .collect();
    if corroborated.len() == 1 {
        return corroborated;
    }
    candidates
}

pub(super) fn to_base_map(modules: &[Module]) -> BTreeMap<String, Option<u64>> {
    let mut map = BTreeMap::new();
    for m in modules {
        let key = m.name.to_ascii_lowercase();
        map.entry(key)
            .and_modify(|slot| *slot = None)
            .or_insert(Some(m.base));
    }
    map
}

impl Session {
    pub fn modules(&self) -> Result<Vec<Module>> {
        self.process.check()?;
        let maps = self.process.maps()?;
        let list = discover_modules(&self.memory, &maps);
        self.process.check()?;
        Ok(list)
    }

    pub fn module(&self, name: &str) -> Result<Module> {
        let wanted = name.trim();
        let mut matches = self
            .modules()?
            .into_iter()
            .filter(|m| m.name.eq_ignore_ascii_case(wanted));
        let first = matches
            .next()
            .with_context(|| format!("Unknown module ‘{wanted}’"))?;
        ensure!(
            matches.next().is_none(),
            AccessError::Ambiguous(wanted.to_owned())
        );
        Ok(first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempfile;

    fn build_pe(pe64: bool, size_of_image: u32, is_dll: bool) -> Vec<u8> {
        let mut buf = vec![0u8; 0x1000];
        buf[0..2].copy_from_slice(b"MZ");
        let e_lfanew = 0x80u32;
        buf[60..64].copy_from_slice(&e_lfanew.to_le_bytes());
        let p = e_lfanew as usize;
        buf[p..p + 4].copy_from_slice(b"PE\0\0");
        let (machine, opt_size, magic) = if pe64 {
            (0x8664u16, 0xF0u16, 0x020Bu16)
        } else {
            (0x014Cu16, 0xE0u16, 0x010Bu16)
        };
        buf[p + 4..p + 6].copy_from_slice(&machine.to_le_bytes());
        buf[p + 6..p + 8].copy_from_slice(&2u16.to_le_bytes()); // NumberOfSections = 2
        buf[p + 20..p + 22].copy_from_slice(&opt_size.to_le_bytes());
        let chars = 0x0002u16 | if is_dll { 0x2000 } else { 0 };
        buf[p + 22..p + 24].copy_from_slice(&chars.to_le_bytes());
        buf[p + 24..p + 26].copy_from_slice(&magic.to_le_bytes());
        buf[p + 80..p + 84].copy_from_slice(&size_of_image.to_le_bytes());
        buf[p + 84..p + 88].copy_from_slice(&0x400u32.to_le_bytes()); // SizeOfHeaders
        buf
    }

    fn build_elf64(segments: &[(u32, u64, u64)]) -> Vec<u8> {
        let mut buf = vec![0u8; 0x1000];
        buf[0..4].copy_from_slice(b"\x7fELF");
        buf[4] = 2; // ELF64
        buf[5] = 1; // little-endian
        let phoff = 64u64;
        buf[32..40].copy_from_slice(&phoff.to_le_bytes());
        buf[54..56].copy_from_slice(&56u16.to_le_bytes()); // e_phentsize
        buf[56..58].copy_from_slice(&(segments.len() as u16).to_le_bytes());
        for (i, &(p_type, p_vaddr, p_memsz)) in segments.iter().enumerate() {
            let off = phoff as usize + i * 56;
            buf[off..off + 4].copy_from_slice(&p_type.to_le_bytes());
            buf[off + 16..off + 24].copy_from_slice(&p_vaddr.to_le_bytes());
            buf[off + 40..off + 48].copy_from_slice(&p_memsz.to_le_bytes());
        }
        buf
    }

    fn build_elf32(segments: &[(u32, u32, u32)]) -> Vec<u8> {
        let mut buf = vec![0u8; 0x1000];
        buf[0..4].copy_from_slice(b"\x7fELF");
        buf[4] = 1; // ELF32
        buf[5] = 1; // little-endian
        let phoff = 52u32;
        buf[28..32].copy_from_slice(&phoff.to_le_bytes());
        buf[42..44].copy_from_slice(&32u16.to_le_bytes());
        buf[44..46].copy_from_slice(&(segments.len() as u16).to_le_bytes());
        for (i, &(p_type, p_vaddr, p_memsz)) in segments.iter().enumerate() {
            let off = phoff as usize + i * 32;
            buf[off..off + 4].copy_from_slice(&p_type.to_le_bytes());
            buf[off + 8..off + 12].copy_from_slice(&p_vaddr.to_le_bytes());
            buf[off + 20..off + 24].copy_from_slice(&p_memsz.to_le_bytes());
        }
        buf
    }

    #[test]
    fn fallback_excludes_distant_views_and_unrelated_files() {
        let f = tempfile().unwrap();
        f.set_len(0x51000).unwrap();
        let maps = "\
1000-2000 r--p 00000000 08:02 11 /tmp/a.bin
3000-4000 r--p 00000000 08:02 12 /tmp/b.bin
50000-51000 r--p 00001000 08:02 11 /tmp/a.bin";
        let found = discover_modules(&f, maps);
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].base, found[0].size), (0x1000, 0x1000));
        assert_eq!(found[1].base, 0x3000);
    }

    #[test]
    fn split_headers_require_contiguous_offsets_in_the_same_view() {
        let f = tempfile().unwrap();
        let mut pe = build_pe(true, 0x5000, false);
        pe[60..64].copy_from_slice(&0x1000u32.to_le_bytes());
        pe[0x80 + 84..0x80 + 88].copy_from_slice(&0x1400u32.to_le_bytes());
        f.write_all_at(&pe[..64], 0x1000).unwrap();
        f.write_all_at(&pe[0x80..], 0x2000).unwrap();
        let mut elf = build_elf64(&[(1, 0, 0x8000)]);
        elf[32..40].copy_from_slice(&0x1000u64.to_le_bytes());
        f.write_all_at(&elf[..64], 0x4000).unwrap();
        f.write_all_at(&elf[64..], 0x5000).unwrap();
        for (next, contiguous) in [
            ("00001000 08:02 11 /tmp/a", true),
            ("00001000 08:02 12 /tmp/b", false),
            ("00002000 08:02 11 /tmp/a", false),
            ("00000000 08:02 12 /tmp/b", false),
            ("00000000 00:00 0", false),
        ] {
            let modules = |start, mid, end| {
                discover_modules(
                    &f,
                    &format!(
                        "{start:x}-{mid:x} r--p 00000000 08:02 11 /tmp/a\n{mid:x}-{end:x} rw-p {next}"
                    ),
                )
            };
            let pe = &modules(0x1000, 0x2000, 0x3000)[0];
            assert_eq!(pe.format == ModuleFormat::Pe, contiguous, "{next}");
            assert_eq!(pe.size, if contiguous { 0x5000 } else { 0x1000 });
            let elf = &modules(0x4000, 0x5000, 0x6000)[0];
            assert_eq!(elf.size, if contiguous { 0x8000 } else { 0x1000 }, "{next}");
        }
    }

    #[test]
    fn adjacent_raw_view_does_not_claim_loaded_image_code() {
        let f = tempfile().unwrap();
        let pe = build_pe(true, 0x5000, false);
        for at in [0x10000, 0x12000] {
            f.write_all_at(&pe, at).unwrap();
        }
        let maps = "\
10000-12000 r--p 00000000 08:02 11 /tmp/a.exe
12000-13000 r--p 00000000 08:02 11 /tmp/a.exe
13000-14000 r-xp 00001000 08:02 11 /tmp/a.exe";
        let found = discover_modules(&f, maps);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].base, 0x12000);
        let copies = maps.replace("10000-12000 r--p", "10000-12000 r-xp");
        assert_eq!(to_base_map(&discover_modules(&f, &copies))["a.exe"], None);
    }

    #[test]
    fn pe32_and_pe64_headers_validate_size_of_image_and_flags() {
        let f = tempfile().unwrap();
        let pe32 = build_pe(false, 0x18000, false);
        let pe64 = build_pe(true, 0x24000, true);
        f.write_all_at(&pe32, 0x1000).unwrap();
        f.write_all_at(&pe64, 0x3000).unwrap();

        assert_eq!(
            inspect_pe(&f, &(0x1000..0x2000)),
            Some(PeInfo {
                size: 0x18000,
                width: 4,
                is_dll: false,
            })
        );
        assert_eq!(
            inspect_pe(&f, &(0x3000..0x4000)),
            Some(PeInfo {
                size: 0x24000,
                width: 8,
                is_dll: true,
            })
        );
        // Truncated span rejected.
        assert_eq!(inspect_pe(&f, &(0x1000..0x1040)), None);

        // Mismatched Machine vs Magic rejected.
        let mut bad = pe64.clone();
        bad[0x80 + 24..0x80 + 26].copy_from_slice(&0x010Bu16.to_le_bytes());
        f.write_all_at(&bad, 0x5000).unwrap();
        assert_eq!(inspect_pe(&f, &(0x5000..0x6000)), None);

        // SizeOfHeaders > SizeOfImage rejected.
        let mut bad_hdr = pe64;
        bad_hdr[0x80 + 84..0x80 + 88].copy_from_slice(&0x30000u32.to_le_bytes());
        f.write_all_at(&bad_hdr, 0x7000).unwrap();
        assert_eq!(inspect_pe(&f, &(0x7000..0x8000)), None);
    }

    #[test]
    fn pe_rva_not_equal_pointer_to_raw_data_disambiguates_duplicate_views() {
        let f = tempfile().unwrap();
        let pe = build_pe(true, 0x5000, false);
        // Raw file mapping at 0x10000 (no executable section in 0x10000..0x15000).
        f.write_all_at(&pe, 0x10000).unwrap();
        // Loaded PE image at 0x40000 with .text at RVA 0x1000 but file offset 0x400
        // (RVA != PointerToRawData, so exec_start - exec_offset != 0x40000).
        f.write_all_at(&pe, 0x40000).unwrap();

        let maps = "\
10000-12000 r--p 00000000 08:02 99 /wine/drive_c/game.exe
40000-41000 r--p 00000000 08:02 99 /wine/drive_c/game.exe
41000-43000 r-xp 00000400 08:02 99 /wine/drive_c/game.exe
43000-45000 rw-p 00000000 00:00 0
";
        let found = discover_modules(&f, maps);
        assert_eq!(
            found,
            vec![Module {
                name: "game.exe".into(),
                base: 0x40000,
                size: 0x5000,
                format: ModuleFormat::Pe,
                pointer_width: Some(8),
            }]
        );
        assert_eq!(to_base_map(&found)["game.exe"], Some(0x40000));

        // If BOTH views have executable mappings inside base..base+SizeOfImage, remain ambiguous.
        let both_loaded = maps.replace(
            "10000-12000 r--p 00000000",
            "10000-11000 r--p 00000000 08:02 99 /wine/drive_c/game.exe\n11000-12000 r-xp 00000400",
        );
        let dup = discover_modules(&f, &both_loaded);
        assert_eq!(dup.len(), 2);
        assert_eq!(to_base_map(&dup)["game.exe"], None);
    }

    #[test]
    fn elf64_and_elf32_pt_load_compute_span_and_fall_back_when_phdr_missing() {
        let f = tempfile().unwrap();
        // PIE ELF64 with PT_LOAD at 0x0..0x2400 and 0x3000..0x4120 (+ PT_DYNAMIC ignored).
        let elf64 = build_elf64(&[(1, 0x0, 0x2400), (2, 0x90000, 0x100), (1, 0x3000, 0x1120)]);
        f.write_all_at(&elf64, 0x10000).unwrap();
        // Non-PIE ET_EXEC ELF32 starting at 0x08048000 with .bss extending to 0x0804c500.
        let elf32 = build_elf32(&[(1, 0x0804_8000, 0x1800), (1, 0x0804_a000, 0x2500)]);
        f.write_all_at(&elf32, 0x20000).unwrap();
        // ELF64 with e_phnum == 0 -> falls back to maps span.
        let elf_no_ph = build_elf64(&[]);
        f.write_all_at(&elf_no_ph, 0x30000).unwrap();

        let maps = "\
10000-11000 r--p 00000000 08:02 10 /usr/lib/libfoo.so
11000-13000 r-xp 00001000 08:02 10 /usr/lib/libfoo.so
20000-21000 r--p 00000000 08:02 20 /opt/app32
30000-31000 r--p 00000000 08:02 30 /opt/noph.so
31000-33000 rw-p 00001000 08:02 30 /opt/noph.so
";
        let found = discover_modules(&f, maps);
        assert_eq!(
            found,
            vec![
                Module {
                    name: "libfoo.so".into(),
                    base: 0x10000,
                    size: 0x5000,
                    format: ModuleFormat::Elf,
                    pointer_width: Some(8),
                },
                Module {
                    name: "app32".into(),
                    base: 0x20000,
                    size: 0x5000,
                    format: ModuleFormat::Elf,
                    pointer_width: Some(4),
                },
                Module {
                    name: "noph.so".into(),
                    base: 0x30000,
                    size: 0x3000,
                    format: ModuleFormat::Elf,
                    pointer_width: Some(8),
                },
            ]
        );
    }
}
