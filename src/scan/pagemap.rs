//! Only for oversized Linux Unknown snapshots. Keep resident and swapped
//! pages. Never join separate mappings or infer values for excluded holes.
use super::{Progress, Source, access};
use anyhow::{Context, Result, ensure};
use std::{fs::File, ops::Range};
type Ranges = Vec<Range<u64>>;

pub(super) fn populated(
    pid: u32,
    maps: &[Range<u64>],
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
    collect(&file, maps, size, progress)
}

fn collect(
    file: &impl Source,
    maps: &[Range<u64>],
    size: u64,
    progress: &Progress,
) -> Result<(Ranges, u64)> {
    let mut ranges = Ranges::new();
    let mut skipped = 0;
    let mut buf = vec![0u8; 65536];
    for map in maps {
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
        let (ranges, holes) =
            collect(&file, &[0..size, size..end], size, &Progress::default()).unwrap();
        assert_eq!(ranges, [0..size, size..size * 3, end - size..end]);
        assert_eq!(holes, end - 4 * size);
    }
}
