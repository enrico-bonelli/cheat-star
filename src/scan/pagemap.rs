//! Only for oversized Linux Unknown snapshots. Trim only uncommitted
//! private anonymous pages. Never join separate mappings or infer values for excluded holes.
use super::{Progress, Source, access};
use anyhow::{Context, Result, ensure};
use std::{fs::File, ops::Range};
type Ranges = Vec<Range<u64>>;

pub(super) fn populated(pid: u32, maps: &str, progress: &Progress) -> Result<(Ranges, u64)> {
    populated_with(pid, maps, true, progress)
}

pub(super) fn populated_readable(
    pid: u32,
    maps: &str,
    progress: &Progress,
) -> Result<(Ranges, u64)> {
    populated_with(pid, maps, false, progress)
}

fn populated_with(
    pid: u32,
    maps: &str,
    writable_only: bool,
    progress: &Progress,
) -> Result<(Ranges, u64)> {
    let aux = std::fs::read("/proc/self/auxv")?;
    let size = aux
        .as_chunks::<{ 2 * size_of::<usize>() }>()
        .0
        .iter()
        .find_map(|pair| {
            let (key, value) = pair.split_at(size_of::<usize>());
            (usize::from_ne_bytes(key.try_into().ok()?) == 6)
                .then_some(usize::from_ne_bytes(value.try_into().ok()?) as u64)
        })
        .context("Unknown Linux page size")?;
    ensure!(
        size.is_power_of_two() && size >= 4096,
        "Unsupported Linux page size"
    );
    let file =
        File::open(format!("/proc/{pid}/pagemap")).map_err(|e| access::classify(e.into()))?;
    collect(&file, maps, size, writable_only, progress)
}

fn collect(
    file: &impl Source,
    maps: &str,
    size: u64,
    writable_only: bool,
    progress: &Progress,
) -> Result<(Ranges, u64)> {
    let mut ranges = Ranges::new();
    let mut skipped = 0;
    let mut buf = vec![0u8; 65536];
    for region in super::readable(maps).filter(|r| !writable_only || r.flags & 2 != 0) {
        progress.check()?;
        let map = region.span;
        // A missing PTE says nothing about bytes backed by a file or
        // shared object. Include those mappings in the normal size check.
        if region.kind != 0x20000 {
            ranges.push(map);
            continue;
        }
        ensure!(
            map.start.is_multiple_of(size) && map.end.is_multiple_of(size),
            "Unaligned mapping"
        );
        let mut start = None;
        let mut at = map.start;
        while at < map.end {
            progress.check()?;
            let n = ((map.end - at) / size).min(8192) as usize;
            file.fill(&mut buf[..8 * n], (at / size) * 8)
                .map_err(|e| access::classify_at(e.into(), at))?;
            for raw in buf[..8 * n].as_chunks::<8>().0 {
                if u64::from_ne_bytes(*raw) >> 62 != 0 {
                    start.get_or_insert(at);
                } else {
                    if let Some(first) = start.take() {
                        ranges.push(first..at)
                    }
                    skipped += size;
                }
                at += size;
            }
            ensure!(ranges.len() <= 1_048_576, "Too many fragmented page ranges");
        }
        if let Some(first) = start {
            ranges.push(first..at)
        }
    }
    ensure!(!ranges.is_empty(), "No populated pages");
    Ok((ranges, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::FileExt;
    #[test]
    fn unfaulted_file_and_shared_regions_are_kept() {
        let file = tempfile::tempfile().unwrap();
        file.set_len(8 * 5).unwrap();
        let maps = "0-1000 rw-p 0 00:00 0\n1000-2000 rw-p 0 08:02 2 /a.exe\n2000-3000 rw-s 0 00:01 0\n3000-4000 r--p 0 08:02 3 /b\n4000-5000 rw-p 0 08:02 4";
        let (ranges, skipped) = collect(&file, maps, 4096, true, &Progress::default()).unwrap();
        assert_eq!(ranges, [4096..8192, 8192..12288, 16384..20480]);
        assert_eq!(skipped, 4096);
    }
    #[test]
    fn large_sparse_snapshot_keeps_swapped_pages_and_mapping_boundaries() {
        let file = tempfile::tempfile().unwrap();
        let size = 4096;
        let end = 5 * 1024 * 1024 * 1024u64;
        file.set_len(end / size * 8).unwrap();
        for (page, flags) in [
            (0, 1u64 << 63),
            (1, 1 << 62),
            (2, 1 << 63),
            (end / size - 1, 1 << 63),
        ] {
            file.write_all_at(&flags.to_ne_bytes(), page * 8).unwrap();
        }
        let (ranges, holes) = collect(
            &file,
            &format!("0-1000 rw-p 0 00:00 0\n1000-{end:x} rw-p 0 00:00 0"),
            size,
            true,
            &Progress::default(),
        )
        .unwrap();
        assert_eq!(ranges, [0..size, size..size * 3, end - size..end]);
        assert_eq!(holes, end - 4 * size);
    }
}
