//! A bounded read-only view over readable mappings.
use super::{AccessError, Kind, MemoryImage, Session, Source};
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    ops::Range,
    os::unix::fs::FileExt,
    time::{Duration, Instant},
};

pub const ROW_BYTES: usize = 16;
pub const VIEW_BYTES: usize = 12 * ROW_BYTES;
pub const MAX_READ: usize = 1024 * 1024;
const MAX_AVAILABLE_READ: usize = 65536;
const READ_MAP_TTL: Duration = Duration::from_millis(250);

/// A snapshot from one refresh. Keep the readable intervals distinct, even
/// when two mappings are adjacent. A value must fit in one mapping.
pub struct MemoryPage {
    start: u64,
    data: Vec<u8>,
    readable: Vec<Range<usize>>,
}

/// Merge adjacent sorted readable mappings (`prev.end == next.start`), keeping
/// `/dev/*`, `[vvar*]`, and non-readable mappings excluded via `super::readable`.
fn merged_readable_spans(maps: &str) -> Vec<Range<u64>> {
    let mut merged: Vec<Range<u64>> = Vec::new();
    for region in super::readable(maps) {
        if let Some(last) = merged.last_mut()
            && last.end == region.span.start
        {
            last.end = region.span.end;
        } else {
            merged.push(region.span);
        }
    }
    merged
}

fn span_covers(spans: &[Range<u64>], start: u64, end: u64) -> bool {
    let idx = spans.partition_point(|r| r.end <= start);
    spans
        .get(idx)
        .is_some_and(|r| r.start <= start && end <= r.end)
}

fn span_end_at(spans: &[Range<u64>], address: u64) -> Option<u64> {
    let idx = spans.partition_point(|r| r.end <= address);
    spans.get(idx).filter(|r| r.start <= address).map(|r| r.end)
}

impl Session {
    pub(super) fn invalidate_read_maps(&self) {
        *self.read_maps.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    fn cached_read_covers(&self, start: u64, end: u64) -> bool {
        let guard = self.read_maps.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .as_ref()
            .filter(|(loaded, _)| loaded.elapsed() < READ_MAP_TTL)
            .is_some_and(|(_, spans)| span_covers(spans, start, end))
    }

    fn refresh_read_maps_covers(&self, start: u64, end: u64) -> Result<bool> {
        self.process.check()?;
        let loaded = Instant::now();
        let maps = self.process.maps()?;
        let spans = merged_readable_spans(&maps);
        let covered = span_covers(&spans, start, end);
        *self.read_maps.lock().unwrap_or_else(|e| e.into_inner()) = Some((loaded, spans));
        Ok(covered)
    }

    fn cached_read_span_end(&self, address: u64) -> Option<u64> {
        let guard = self.read_maps.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .as_ref()
            .filter(|(loaded, _)| loaded.elapsed() < READ_MAP_TTL)
            .and_then(|(_, spans)| span_end_at(spans, address))
    }

    fn refresh_read_maps_span_end(&self, address: u64) -> Result<Option<u64>> {
        self.process.check()?;
        let loaded = Instant::now();
        let maps = self.process.maps()?;
        let spans = merged_readable_spans(&maps);
        let span_end = span_end_at(&spans, address);
        *self.read_maps.lock().unwrap_or_else(|e| e.into_inner()) = Some((loaded, spans));
        Ok(span_end)
    }

    pub fn memory_page(&self, start: u64) -> Result<MemoryPage> {
        self.memory_window(start, VIEW_BYTES)
    }

    /// A single bounded sample for a scrollable window, with gaps left unreadable.
    pub fn memory_window(&self, start: u64, size: usize) -> Result<MemoryPage> {
        ensure!(
            (1..=MAX_AVAILABLE_READ).contains(&size),
            "Invalid memory window size"
        );
        self.process.check()?;
        let ranges = super::mappings(&self.process.maps()?, true);
        let page = MemoryPage::read(&self.memory, &ranges, start, size)?;
        self.process.check()?;
        Ok(page)
    }

    /// Read an exact bounded byte span contiguously covered by one or more
    /// adjacent readable mappings.
    pub fn read_bytes(&self, address: u64, count: usize) -> Result<Vec<u8>> {
        ensure!(
            (1..=MAX_READ).contains(&count),
            "Read size must be 1–{MAX_READ} bytes"
        );
        let end = address
            .checked_add(count as u64)
            .context("Address overflow")?;
        ensure!(address != 0, AccessError::Missing(address));
        let covered =
            self.cached_read_covers(address, end) || self.refresh_read_maps_covers(address, end)?;
        ensure!(covered, AccessError::Missing(address));
        let mut buffer = vec![0u8; count];
        if let Err(err) = Source::fill(&self.memory, &mut buffer, address) {
            self.invalidate_read_maps();
            self.process.check()?;
            return Err(super::access::classify_at(err.into(), address));
        }
        Ok(buffer)
    }

    /// Read up to `limit` (capped at 65,536) bytes from the readable mapping
    /// containing `address`, returning `Ok(None)` when `address` is unmapped.
    pub fn read_available(&self, address: u64, limit: usize) -> Result<Option<Vec<u8>>> {
        let cap = limit.min(MAX_AVAILABLE_READ);
        ensure!(cap > 0, "Expected 1..{MAX_AVAILABLE_READ} bytes");
        if address == 0 {
            return Ok(None);
        }
        let span_end = match self.cached_read_span_end(address) {
            Some(end) => end,
            None => match self.refresh_read_maps_span_end(address)? {
                Some(end) => end,
                None => return Ok(None),
            },
        };
        let len = (span_end - address).min(cap as u64) as usize;
        let mut buffer = vec![0u8; len];
        if Source::fill(&self.memory, &mut buffer, address).is_err() {
            self.invalidate_read_maps();
            self.process.check()?;
            let Some(fresh_end) = self.refresh_read_maps_span_end(address)? else {
                return Ok(None);
            };
            let fresh_len = (fresh_end - address).min(cap as u64) as usize;
            buffer.resize(fresh_len, 0);
            if let Err(err) = Source::fill(&self.memory, &mut buffer, address) {
                self.invalidate_read_maps();
                self.process.check()?;
                return Err(super::access::classify_at(err.into(), address));
            }
        }
        Ok(Some(buffer))
    }

    /// Return `(base, size, flags, kind)` for the readable region containing `address`.
    pub fn region_at(&self, address: u64) -> Result<Option<(u64, u64, u8, u32)>> {
        self.process.check()?;
        let maps = self.process.maps()?;
        let found = super::readable(&maps)
            .find(|r| r.span.contains(&address))
            .map(|r| (r.span.start, r.span.end - r.span.start, r.flags, r.kind));
        self.process.check()?;
        Ok(found)
    }
}

impl MemoryImage {
    /// Preview only bytes present in the image. Keep distinct region
    /// boundaries, including for two adjacent segments.
    pub fn memory_page(&self, start: u64) -> Result<MemoryPage> {
        self.memory_window(start, VIEW_BYTES)
    }

    /// The offline counterpart of Session::memory_window.
    pub fn memory_window(&self, start: u64, size: usize) -> Result<MemoryPage> {
        let first = self
            .regions
            .partition_point(|(range, _, _)| range.end <= start);
        MemoryPage::from_ranges(
            start,
            size,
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
    fn read(memory: &File, ranges: &[Range<u64>], start: u64, size: usize) -> Result<Self> {
        let first = ranges.partition_point(|r| r.end <= start);
        Self::from_ranges(start, size, ranges[first..].iter(), |at, buf| {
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
        size: usize,
        ranges: impl Iterator<Item = &'a Range<u64>>,
        read: impl Fn(u64, &mut [u8]) -> Option<usize>,
    ) -> Result<Self> {
        ensure!(
            (1..=MAX_AVAILABLE_READ).contains(&size),
            "Invalid memory window size"
        );
        let end = start
            .checked_add(size as u64)
            .context("Page exceeds address space")?;
        let mut page = Self {
            start,
            data: vec![0; size],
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

    pub fn size(&self) -> usize {
        self.data.len()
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
    fn browser_window_respects_size_holes_and_region_boundaries() {
        let img = MemoryImage::parse(
            br#"{"pointer_size":8,"segments":[
          {"address":"1000","bytes":"2A"},{"address":"1001","bytes":"FF"},
          {"address":"10FFF","bytes":"0B"}]}"#,
        )
        .unwrap();
        let page = img.memory_window(0x1000, 65536).unwrap();
        assert_eq!(page.size(), 65536);
        assert!(page.preview(0x1000, Kind::U16).is_none());
        assert_eq!(page.byte(0x1001), Some(255));
        assert_eq!(page.byte(0x1002), None);
        assert_eq!(page.byte(0x10FFF), Some(11));
        assert_eq!(img.memory_page(0x1000).unwrap().size(), VIEW_BYTES);
        assert!(img.memory_window(0x1000, 0).is_err());
        assert!(img.memory_window(0x1000, 65537).is_err());
        assert!(img.memory_window(u64::MAX - 15, 1024).is_err());
    }

    #[test]
    fn holes_forbidden_mappings_and_short_reads_are_not_zeroes() {
        let file = tempfile().unwrap();
        file.write_all_at(&[0xAA; 38], 0x1000).unwrap();
        let maps = "1000-1004 rw-p 0 00:00 0\n1004-1008 r--p 0 00:00 0\n1008-100c rwxp 0 00:00 0\n100c-1010 rw-s 0 00:00 0\n1010-1014 rw-p 0 00:00 1 /dev/test\n1018-1020 rw-p 0 00:00 0\n1020-1100 rw-p 0 00:00 0";
        let ranges = regions(maps);
        let page = MemoryPage::read(&file, &ranges, 0x1000, VIEW_BYTES).unwrap();
        assert_eq!(page.byte(0xfff), None);
        assert_eq!(page.byte(0x1000), Some(0xAA));
        assert!(page.byte(0x1004).is_none());
        assert_eq!(page.byte(0x1008), Some(0xAA));
        assert_eq!(page.byte(0x100c), Some(0xAA));
        assert!((0x1010..0x1018).all(|a| page.byte(a).is_none()));
        assert!(page.preview(0x101f, Kind::U16).is_none());
        assert_eq!(page.byte(0x1025), Some(0xAA));
        assert_eq!(page.byte(0x1026), None);
        assert!(MemoryPage::read(&file, &ranges, u64::MAX - 15, VIEW_BYTES).is_err());
    }

    #[test]
    fn previews_are_little_endian_and_bounded_by_the_page() {
        let file = tempfile().unwrap();
        file.set_len(8192).unwrap();
        file.write_all_at(&(-123500_i32).to_le_bytes(), 0x100f)
            .unwrap();
        file.write_all_at(b"hello\0world", 0x1020).unwrap();
        file.write_all_at(b"A\0B\0\0\0C\0", 0x1030).unwrap();
        let page = MemoryPage::read(
            &file,
            &regions("1000-2000 rw-p 0 00:00 0"),
            0x1000,
            VIEW_BYTES,
        )
        .unwrap();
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

    #[test]
    fn merged_readable_spans_accepts_adjacent_readable_mappings_and_rejects_gaps_or_devices() {
        let maps = "\
1000-2000 rw-p 0 00:00 0
2000-3000 r--p 0 00:00 0
3000-4000 r-xp 0 00:00 0
4000-5000 ---p 0 00:00 0
5000-6000 rw-p 0 00:00 0
6000-7000 rw-p 0 00:00 1 /dev/example
7000-8000 rw-p 0 00:00 0
9000-a000 rw-p 0 00:00 0";
        let spans = merged_readable_spans(maps);
        assert_eq!(
            spans,
            vec![
                0x1000..0x4000,
                0x5000..0x6000,
                0x7000..0x8000,
                0x9000..0xa000
            ]
        );
        // Single mapping and multi-mapping contiguous readable spans succeed.
        assert!(span_covers(&spans, 0x1000, 0x1008));
        assert!(span_covers(&spans, 0x1ffc, 0x2004));
        assert!(span_covers(&spans, 0x1ffc, 0x3004));
        assert!(span_covers(&spans, 0x1000, 0x4000));
        // Crossing into ---p, /dev/*, or a gap is rejected.
        assert!(!span_covers(&spans, 0x3ffc, 0x4004));
        assert!(!span_covers(&spans, 0x3ffc, 0x5004));
        assert!(!span_covers(&spans, 0x5ffc, 0x6004));
        assert!(!span_covers(&spans, 0x5ffc, 0x7004));
        assert!(!span_covers(&spans, 0x7ffc, 0x9004));
        assert!(!span_covers(&spans, 0x0ffc, 0x1004));
        // span_end_at resolves mapped addresses and rejects boundaries/holes.
        assert_eq!(span_end_at(&spans, 0x1000), Some(0x4000));
        assert_eq!(span_end_at(&spans, 0x3fff), Some(0x4000));
        assert_eq!(span_end_at(&spans, 0x4000), None);
        assert_eq!(span_end_at(&spans, 0x6000), None);
        assert_eq!(span_end_at(&spans, 0x9500), Some(0xa000));
        assert_eq!(span_end_at(&spans, 0xa000), None);
    }
}
