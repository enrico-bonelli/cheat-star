//! A bounded read-only view over readable mappings.
use super::{Kind, MemoryImage, Session};
use anyhow::{Context, Result};
use std::{fs::File, ops::Range, os::unix::fs::FileExt};

pub const ROW_BYTES: usize = 16;
pub const VIEW_BYTES: usize = 12 * ROW_BYTES;

/// A snapshot from one refresh. Keep the readable intervals distinct, even
/// when two mappings are adjacent. A value must fit in one mapping.
pub struct MemoryPage {
    start: u64,
    data: [u8; VIEW_BYTES],
    readable: Vec<Range<usize>>,
}

impl Session {
    pub fn memory_page(&self, start: u64) -> Result<MemoryPage> {
        self.process.check()?;
        let ranges = super::mappings(&self.process.maps()?, true);
        let page = MemoryPage::read(&self.memory, &ranges, start)?;
        self.process.check()?;
        Ok(page)
    }
}

impl MemoryImage {
    /// Preview only bytes present in the image. Keep distinct region
    /// boundaries, including for two adjacent segments.
    pub fn memory_page(&self, start: u64) -> Result<MemoryPage> {
        let first = self
            .regions
            .partition_point(|(range, _, _)| range.end <= start);
        MemoryPage::from_ranges(
            start,
            self.regions[first..].iter().map(|(range, _, _)| range),
            |at, buf| {
                let bytes = self.bytes(at, buf.len())?;
                buf.copy_from_slice(bytes);
                Some(buf.len())
            },
        )
    }
}

impl MemoryPage {
    fn read(memory: &File, ranges: &[Range<u64>], start: u64) -> Result<Self> {
        let first = ranges.partition_point(|r| r.end <= start);
        Self::from_ranges(start, ranges[first..].iter(), |at, buf| {
            let mut used = 0;
            while used < buf.len() {
                match memory.read_at(&mut buf[used..], at + used as u64) {
                    Ok(0) => break,
                    Ok(n) => used += n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            Some(used)
        })
    }

    fn from_ranges<'a>(
        start: u64,
        ranges: impl Iterator<Item = &'a Range<u64>>,
        read: impl Fn(u64, &mut [u8]) -> Option<usize>,
    ) -> Result<Self> {
        let end = start
            .checked_add(VIEW_BYTES as u64)
            .context("Page exceeds address space")?;
        let mut page = Self {
            start,
            data: [0; VIEW_BYTES],
            readable: Vec::new(),
        };
        for range in ranges.take_while(|r| r.start < end) {
            let at = range.start.max(start);
            let lo = (at - start) as usize;
            let hi = (range.end.min(end) - start) as usize;
            if let Some(n) = read(at, &mut page.data[lo..hi])
                && n > 0
            {
                page.readable.push(lo..lo + n);
            }
        }
        Ok(page)
    }

    pub fn start(&self) -> u64 {
        self.start
    }

    fn slice(&self, at: u64) -> Option<&[u8]> {
        let offset = usize::try_from(at.checked_sub(self.start)?).ok()?;
        let range = self.readable.iter().find(|r| r.contains(&offset))?;
        Some(&self.data[offset..range.end])
    }

    pub fn byte(&self, at: u64) -> Option<u8> {
        self.slice(at)?.first().copied()
    }

    pub fn changed_since(&self, previous: &Self, at: u64) -> bool {
        self.byte(at)
            .zip(previous.byte(at))
            .is_some_and(|(a, b)| a != b)
    }

    /// Return the display value and its byte count. Text previews stop at a
    /// terminator, the end of the readable interval or 16 bytes.
    pub fn preview(&self, at: u64, kind: Kind) -> Option<(String, usize)> {
        let bytes = self.slice(at)?;
        let n = if kind.text() {
            let unit = if kind == Kind::Utf16 { 2 } else { 1 };
            let chunks = bytes[..bytes.len().min(ROW_BYTES)].chunks_exact(unit);
            let count = chunks
                .take_while(|chunk| chunk.iter().any(|b| *b != 0))
                .count();
            unit * count.max(1)
        } else {
            kind.width()
        };
        let mut value = kind.format(bytes.get(..n)?);
        if value == "\0" {
            value.clear();
        }
        Some((value, n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::regions;
    use tempfile::tempfile;

    #[test]
    fn holes_forbidden_mappings_and_short_reads_are_not_zeroes() {
        let file = tempfile().unwrap();
        file.write_all_at(&[0xAA; 38], 0x1000).unwrap();
        let maps = "1000-1004 rw-p 0 00:00 0\n1004-1008 r--p 0 00:00 0\n1008-100c rwxp 0 00:00 0\n100c-1010 rw-s 0 00:00 0\n1010-1014 rw-p 0 00:00 1 /dev/test\n1018-1020 rw-p 0 00:00 0\n1020-1100 rw-p 0 00:00 0";
        let ranges = regions(maps);
        let page = MemoryPage::read(&file, &ranges, 0x1000).unwrap();
        assert_eq!(page.byte(0xfff), None);
        assert_eq!(page.byte(0x1000), Some(0xAA));
        assert!(page.byte(0x1004).is_none());
        assert_eq!(page.byte(0x1008), Some(0xAA));
        assert_eq!(page.byte(0x100c), Some(0xAA));
        assert!((0x1010..0x1018).all(|a| page.byte(a).is_none()));
        assert!(page.preview(0x101f, Kind::U16).is_none());
        assert_eq!(page.byte(0x1025), Some(0xAA));
        assert_eq!(page.byte(0x1026), None);
        assert!(MemoryPage::read(&file, &ranges, u64::MAX - 15).is_err());
    }

    #[test]
    fn previews_are_little_endian_and_bounded_by_the_page() {
        let file = tempfile().unwrap();
        file.set_len(8192).unwrap();
        file.write_all_at(&(-123500_i32).to_le_bytes(), 0x100f)
            .unwrap();
        file.write_all_at(b"hello\0world", 0x1020).unwrap();
        file.write_all_at(b"A\0B\0\0\0C\0", 0x1030).unwrap();
        let page = MemoryPage::read(&file, &regions("1000-2000 rw-p 0 00:00 0"), 0x1000).unwrap();
        assert_eq!(
            page.preview(0x100f, Kind::Fixed32x100000),
            Some(("-1.235".into(), 4))
        );
        assert_eq!(page.preview(0x1020, Kind::Utf8), Some(("hello".into(), 5)));
        assert_eq!(page.preview(0x1030, Kind::Utf16), Some(("AB".into(), 4)));
        let last = page.start() + VIEW_BYTES as u64 - 1;
        assert_eq!(page.byte(last), Some(0));
        assert!(page.preview(last, Kind::U16).is_none());
        assert!(page.preview(last, Kind::Utf16).is_none());
        assert_eq!(page.byte(last + 1), None);
    }
}
