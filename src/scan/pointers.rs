//! Live and offline pointer scanner with non-zero offsets and static module anchoring.
use super::{AccessError, Kind, MemoryImage, ModuleFormat, Progress, Session, Source, access};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BinaryHeap},
    io::ErrorKind,
    ops::Range,
    sync::atomic::Ordering::Relaxed,
};

const CHUNK_BYTES: usize = 1024 * 1024;
const MAX_DEPTH_LIMIT: usize = 7;
const MAX_OFFSET_LIMIT: u64 = 0x10_0000;
const MAX_RESULTS_LIMIT: usize = 100_000;
const MAX_EDGES_LIMIT: usize = 8_000_000;
const MAX_VISITS_LIMIT: usize = 16_000_000;
const PAGEMAP_THRESHOLD: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PointerScanOptions {
    pub max_depth: usize,
    pub max_offset: u64,
    pub static_only: bool,
    pub max_results: usize,
    pub max_edges: usize,
    /// Maximum candidate edges examined across all depths, including cycles.
    pub max_visits: usize,
    pub range: Option<Range<u64>>,
    /// Inspect every byte position, including packed 64-bit pointers.
    pub unaligned: bool,
}

impl Default for PointerScanOptions {
    fn default() -> Self {
        Self {
            max_depth: 4,
            max_offset: 4096,
            static_only: true,
            max_results: 10_000,
            max_edges: 4_000_000,
            max_visits: 2_000_000,
            range: None,
            unaligned: false,
        }
    }
}

impl PointerScanOptions {
    fn validate(&self) -> Result<()> {
        ensure!(
            (1..=MAX_DEPTH_LIMIT).contains(&self.max_depth),
            "Max depth must be 1–7"
        );
        ensure!(
            self.max_offset <= MAX_OFFSET_LIMIT,
            "Max offset exceeds 1 MiB"
        );
        ensure!(
            (1..=MAX_RESULTS_LIMIT).contains(&self.max_results),
            "Max results must be 1–100000"
        );
        ensure!(
            (1..=MAX_EDGES_LIMIT).contains(&self.max_edges),
            "Max edges must be 1–8000000"
        );
        ensure!(
            (1..=MAX_VISITS_LIMIT).contains(&self.max_visits),
            "Max visits must be 1–16000000"
        );
        if let Some(range) = &self.range {
            ensure!(range.start < range.end, "End must exceed start.");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PointerPath {
    pub module: Option<String>,
    pub base_offset: u64,
    pub root: u64,
    /// Outer-to-inner dereference offsets: `[[root] + offsets[0]] + offsets[1] ...`.
    pub offsets: Vec<u64>,
}

impl PointerPath {
    pub fn base_expression(&self) -> String {
        if let Some(module) = &self.module {
            if self.base_offset == 0 {
                format!("\"{module}\"")
            } else {
                format!("\"{module}\"+{:X}", self.base_offset)
            }
        } else {
            format!("{:X}", self.root)
        }
    }

    pub fn expression(&self) -> String {
        let mut out = "[".repeat(self.offsets.len());
        out.push_str(&self.base_expression());
        for &offset in &self.offsets {
            out.push_str(&format!("]+{offset:X}"));
        }
        out
    }

    pub fn to_record(&self, description: String, kind: Kind, bytes: usize) -> crate::TableRecord {
        crate::TableRecord {
            description,
            address: crate::Address {
                location: if self.root != 0 { self.root } else { 1 },
                kind,
                bytes,
            },
            base: Some(self.base_expression()),
            offsets: self
                .offsets
                .iter()
                .rev()
                .map(|off| format!("{off:X}"))
                .collect(),
            packed: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PointerScanResult {
    pub target: u64,
    pub width: usize,
    pub edges_indexed: usize,
    pub truncated_edges: bool,
    pub truncated_results: bool,
    /// The exploration budget ran out before all candidates could be ranked.
    pub truncated_search: bool,
    pub paths: Vec<PointerPath>,
}

fn align_up(addr: u64, stride: u64) -> Option<u64> {
    let rem = addr % stride;
    if rem == 0 {
        Some(addr)
    } else {
        addr.checked_add(stride - rem)
    }
}

fn merge_ranges(mut ranges: Vec<Range<u64>>) -> Vec<Range<u64>> {
    ranges.retain(|r| r.start < r.end);
    ranges.sort_unstable_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<u64>> = Vec::with_capacity(ranges.len());
    for r in ranges {
        if let Some(last) = merged.last_mut()
            && r.start <= last.end
        {
            last.end = last.end.max(r.end);
            continue;
        }
        merged.push(r);
    }
    merged
}

fn intersect_ranges(ranges: &[Range<u64>], limit: Option<&Range<u64>>) -> Vec<Range<u64>> {
    let Some(limit) = limit else {
        return ranges.to_vec();
    };
    ranges
        .iter()
        .filter_map(|r| {
            let start = r.start.max(limit.start);
            let end = r.end.min(limit.end);
            (start < end).then_some(start..end)
        })
        .collect()
}

fn contains_span(ranges: &[Range<u64>], at: u64, len: u64) -> bool {
    let Some(end) = at.checked_add(len) else {
        return false;
    };
    let idx = ranges.partition_point(|r| r.end <= at);
    ranges
        .get(idx)
        .is_some_and(|r| r.start <= at && end <= r.end)
}

fn contains_addr(ranges: &[Range<u64>], at: u64) -> bool {
    let idx = ranges.partition_point(|r| r.end <= at);
    ranges.get(idx).is_some_and(|r| r.start <= at && at < r.end)
}

fn find_static(spans: &[(Range<u64>, String)], addr: u64, width: usize) -> Option<(&str, u64)> {
    let end = addr.checked_add(width as u64)?;
    let idx = spans.partition_point(|(r, _)| r.start <= addr);
    spans[..idx]
        .iter()
        .rev()
        .find(|(r, _)| end <= r.end)
        .map(|(r, name)| (name.as_str(), addr - r.start))
}

fn static_spans_from_modules(
    modules: &[super::Module],
    allow_mapped: bool,
) -> Vec<(Range<u64>, String)> {
    let base_map = super::modules::to_base_map(modules);
    let mut spans = Vec::new();
    for m in modules {
        if m.size == 0
            || m.name.is_empty()
            || m.name.contains(['"', '/'])
            || (!allow_mapped && m.format == ModuleFormat::Mapped)
        {
            continue;
        }
        let key = m.name.to_ascii_lowercase();
        if base_map.get(&key) != Some(&Some(m.base)) {
            continue;
        }
        if let Some(end) = m.base.checked_add(m.size) {
            spans.push((m.base..end, m.name.clone()));
        }
    }
    spans.sort_unstable_by(|a, b| {
        a.0.start
            .cmp(&b.0.start)
            .then_with(|| a.0.end.cmp(&b.0.end))
    });
    spans
}

fn decode_ptr(bytes: &[u8], width: usize) -> u64 {
    if width == 8 {
        u64::from_le_bytes(bytes[..8].try_into().unwrap())
    } else {
        u64::from(u32::from_le_bytes(bytes[..4].try_into().unwrap()))
    }
}

struct EdgeIndex {
    static_edges: Vec<(u64, u64)>,
    dynamic_edges: Vec<(u64, u64)>,
    truncated_edges: bool,
}

struct ScanSpace<'a> {
    scan_ranges: &'a [Range<u64>],
    readable_ranges: &'a [Range<u64>],
    static_spans: &'a [(Range<u64>, String)],
    width: usize,
}

fn index_edges(
    source: &impl Source,
    space: &ScanSpace<'_>,
    options: &PointerScanOptions,
    progress: &Progress,
) -> Result<EdgeIndex> {
    let ScanSpace {
        scan_ranges,
        readable_ranges,
        static_spans,
        width,
    } = *space;
    let stride = if options.unaligned { 1 } else { width as u64 };
    let total: u64 = scan_ranges.iter().map(|r| r.end - r.start).sum();
    // The first half measures indexed bytes. The second tracks the search budget.
    progress
        .total
        .store(total.max(1).saturating_mul(2), Relaxed);
    progress.done.store(0, Relaxed);

    let (min_readable, max_readable) = match (readable_ranges.first(), readable_ranges.last()) {
        (Some(first), Some(last)) => (first.start, last.end),
        _ => anyhow::bail!("No readable mappings"),
    };

    let mut static_edges = Vec::new();
    let mut dynamic_edges = Vec::new();
    let mut truncated_edges = false;
    let mut buffer = vec![0u8; CHUNK_BYTES];
    let mut tail = [0u8; 8];
    let mut joined = [0u8; 16];

    'ranges: for range in scan_ranges {
        let mut at = range.start;
        let mut tail_len = 0usize;
        let Some(mut next_loc) = align_up(range.start, stride) else {
            continue;
        };
        while at < range.end {
            progress.check()?;
            let len = (range.end - at).min(CHUNK_BYTES as u64) as usize;
            let step = match source.chunk(&mut buffer[..len], at) {
                Ok(0) => anyhow::bail!(AccessError::Closed),
                Ok(n) => {
                    let data = &buffer[..n];
                    let win_start = at - tail_len as u64;
                    let win_end = at + n as u64;
                    let width_u64 = width as u64;

                    while next_loc <= win_end && win_end - next_loc >= width_u64 {
                        let off = (next_loc - win_start) as usize;
                        let value = if off >= tail_len {
                            decode_ptr(&data[off - tail_len..off - tail_len + width], width)
                        } else {
                            let from_tail = tail_len - off;
                            joined[..from_tail].copy_from_slice(&tail[off..tail_len]);
                            let from_data = width - from_tail;
                            joined[from_tail..width].copy_from_slice(&data[..from_data]);
                            decode_ptr(&joined[..width], width)
                        };

                        if value >= min_readable
                            && value < max_readable
                            && contains_addr(readable_ranges, value)
                        {
                            if static_edges.len() + dynamic_edges.len() >= options.max_edges {
                                truncated_edges = true;
                                break 'ranges;
                            }
                            if find_static(static_spans, next_loc, width).is_some() {
                                static_edges.push((value, next_loc));
                            } else {
                                dynamic_edges.push((value, next_loc));
                            }
                        }

                        match next_loc.checked_add(stride) {
                            Some(next) => next_loc = next,
                            None => break,
                        }
                    }

                    let keep = (width - 1).min(tail_len + n);
                    if keep > 0 {
                        if n >= keep {
                            tail[..keep].copy_from_slice(&data[n - keep..n]);
                        } else {
                            let from_tail = keep - n;
                            tail.copy_within(tail_len - from_tail..tail_len, 0);
                            tail[from_tail..keep].copy_from_slice(data);
                        }
                    }
                    tail_len = keep;
                    n
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if matches!(e.raw_os_error(), Some(5 | 14)) => {
                    let skip = len.min(4096 - (at as usize & 4095));
                    tail_len = 0;
                    let resume = at.saturating_add(skip as u64);
                    if let Some(aligned) = align_up(resume, stride) {
                        next_loc = next_loc.max(aligned);
                    } else {
                        break;
                    }
                    skip
                }
                Err(e) => return Err(access::classify_at(e.into(), at)),
            };
            at += step as u64;
            progress.done.fetch_add(step as u64, Relaxed);
        }
    }

    progress.check()?;
    static_edges.sort_unstable();
    progress.check()?;
    dynamic_edges.sort_unstable();
    progress.done.store(total.max(1), Relaxed);
    Ok(EdgeIndex {
        static_edges,
        dynamic_edges,
        truncated_edges,
    })
}

/// Backward target-directed frontier scan used when a process has more total
/// pointers than `options.max_edges` (e.g. a 1+ GiB heap). Instead of stopping
/// after the first `max_edges` pointers in address order, each hop scans all
/// mappings keeping only pointers whose values land within `max_offset` of the
/// current frontier, so chains anywhere in memory are found with bounded RAM.
fn index_edges_frontier(
    source: &impl Source,
    space: &ScanSpace<'_>,
    target: u64,
    options: &PointerScanOptions,
    progress: &Progress,
) -> Result<EdgeIndex> {
    let ScanSpace {
        scan_ranges,
        static_spans,
        width,
        ..
    } = *space;
    let stride = if options.unaligned { 1 } else { width as u64 };
    let mut static_edges: Vec<(u64, u64)> = Vec::new();
    let mut dynamic_edges: Vec<(u64, u64)> = Vec::new();
    let mut seen_dynamic_locs = std::collections::HashSet::new();
    let mut frontier = vec![target];
    let mut truncated_edges = false;
    let mut buffer = vec![0u8; CHUNK_BYTES];
    let mut tail = [0u8; 8];
    let mut joined = [0u8; 16];

    'hops: for hop in 0..options.max_depth {
        if frontier.is_empty() {
            break;
        }
        let intervals = merge_ranges(
            frontier
                .iter()
                .map(|&t| t.saturating_sub(options.max_offset)..t.saturating_add(1))
                .collect(),
        );
        let (Some(first_iv), Some(last_iv)) = (intervals.first(), intervals.last()) else {
            break;
        };
        let min_val = first_iv.start;
        let max_val = last_iv.end;
        let last_hop = hop + 1 == options.max_depth;
        let mut next_frontier = Vec::new();

        for range in scan_ranges {
            let mut at = range.start;
            let mut tail_len = 0usize;
            let Some(mut next_loc) = align_up(range.start, stride) else {
                continue;
            };
            while at < range.end {
                progress.check()?;
                let len = (range.end - at).min(CHUNK_BYTES as u64) as usize;
                let step = match source.chunk(&mut buffer[..len], at) {
                    Ok(0) => anyhow::bail!(AccessError::Closed),
                    Ok(n) => {
                        let data = &buffer[..n];
                        let win_start = at - tail_len as u64;
                        let win_end = at + n as u64;
                        let width_u64 = width as u64;

                        while next_loc <= win_end && win_end - next_loc >= width_u64 {
                            let off = (next_loc - win_start) as usize;
                            let value = if off >= tail_len {
                                decode_ptr(&data[off - tail_len..off - tail_len + width], width)
                            } else {
                                let from_tail = tail_len - off;
                                joined[..from_tail].copy_from_slice(&tail[off..tail_len]);
                                let from_data = width - from_tail;
                                joined[from_tail..width].copy_from_slice(&data[..from_data]);
                                decode_ptr(&joined[..width], width)
                            };

                            if value >= min_val
                                && value < max_val
                                && contains_addr(&intervals, value)
                            {
                                let is_static =
                                    find_static(static_spans, next_loc, width).is_some();
                                if !last_hop || is_static || !options.static_only {
                                    if static_edges.len() + dynamic_edges.len() >= options.max_edges
                                    {
                                        truncated_edges = true;
                                        break 'hops;
                                    }
                                    if is_static {
                                        static_edges.push((value, next_loc));
                                    } else {
                                        dynamic_edges.push((value, next_loc));
                                        if !last_hop && seen_dynamic_locs.insert(next_loc) {
                                            next_frontier.push(next_loc);
                                        }
                                    }
                                }
                            }

                            match next_loc.checked_add(stride) {
                                Some(next) => next_loc = next,
                                None => break,
                            }
                        }

                        let keep = (width - 1).min(tail_len + n);
                        if keep > 0 {
                            if n >= keep {
                                tail[..keep].copy_from_slice(&data[n - keep..n]);
                            } else {
                                let from_tail = keep - n;
                                tail.copy_within(tail_len - from_tail..tail_len, 0);
                                tail[from_tail..keep].copy_from_slice(data);
                            }
                        }
                        tail_len = keep;
                        n
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(e) if matches!(e.raw_os_error(), Some(5 | 14)) => {
                        let skip = len.min(4096 - (at as usize & 4095));
                        tail_len = 0;
                        let resume = at.saturating_add(skip as u64);
                        if let Some(aligned) = align_up(resume, stride) {
                            next_loc = next_loc.max(aligned);
                        } else {
                            break;
                        }
                        skip
                    }
                    Err(e) => return Err(access::classify_at(e.into(), at)),
                };
                at += step as u64;
            }
        }
        frontier = next_frontier;
    }

    progress.check()?;
    static_edges.sort_unstable();
    static_edges.dedup();
    progress.check()?;
    dynamic_edges.sort_unstable();
    dynamic_edges.dedup();
    Ok(EdgeIndex {
        static_edges,
        dynamic_edges,
        truncated_edges,
    })
}

// Field order defines the global ranking. Keep only the best max_results
// candidates in a max-heap and allocate module names only for the final paths.
#[derive(Eq, PartialEq, Ord, PartialOrd)]
struct Candidate {
    dynamic: bool,
    depth: usize,
    total_offset: u64,
    offsets: [u64; MAX_DEPTH_LIMIT],
    root: u64,
}

impl Candidate {
    fn path(self, space: &ScanSpace<'_>) -> PointerPath {
        let (module, base_offset) = if self.dynamic {
            (None, self.root)
        } else {
            let (name, offset) = find_static(space.static_spans, self.root, space.width)
                .expect("static edges were indexed against these same spans");
            (Some(name.to_owned()), offset)
        };
        PointerPath {
            module,
            base_offset,
            root: self.root,
            offsets: self.offsets[..self.depth].to_vec(),
        }
    }
}

struct SearchCtx<'a> {
    index: &'a EdgeIndex,
    options: &'a PointerScanOptions,
    progress: &'a Progress,
    visited: usize,
    truncated_results: bool,
    truncated_search: bool,
    best: BinaryHeap<Candidate>,
}

impl SearchCtx<'_> {
    fn visit(&mut self) -> Result<bool> {
        if self.visited == self.options.max_visits {
            self.truncated_search = true;
            return Ok(false);
        }
        self.visited += 1;
        if self.visited.is_multiple_of(256) {
            self.progress.check()?;
            let half = self.progress.total.load(Relaxed) / 2;
            let used =
                (u128::from(half) * self.visited as u128 / self.options.max_visits as u128) as u64;
            self.progress.done.store(half + used, Relaxed);
        }
        Ok(true)
    }

    fn keep(&mut self, candidate: Candidate) {
        if self.best.len() < self.options.max_results {
            self.best.push(candidate);
        } else {
            self.truncated_results = true;
            let mut worst = self.best.peek_mut().unwrap();
            if candidate < *worst {
                *worst = candidate;
            }
        }
    }

    fn dfs(
        &mut self,
        goal: u64,
        remaining: usize,
        offsets_rev: &mut Vec<u64>,
        stack: &mut Vec<u64>,
    ) -> Result<()> {
        let lo = goal.saturating_sub(self.options.max_offset);
        let index = self.index;
        // Only dynamic locations can be intermediate nodes. Static roots
        // terminate a chain at the first module encountered in reverse.
        for (dynamic, edges) in [(false, &index.static_edges), (true, &index.dynamic_edges)] {
            if (!dynamic && remaining != 1)
                || (dynamic && remaining == 1 && self.options.static_only)
            {
                continue;
            }
            let start = edges.partition_point(|&(v, _)| v < lo);
            let end = edges.partition_point(|&(v, _)| v <= goal);
            for &(value, loc) in edges[start..end].iter().rev() {
                if !self.visit()? {
                    return Ok(());
                }
                if stack.contains(&loc) {
                    continue;
                }
                offsets_rev.push(goal - value);
                if remaining == 1 {
                    let mut offsets = [0; MAX_DEPTH_LIMIT];
                    for (dst, src) in offsets.iter_mut().zip(offsets_rev.iter().rev()) {
                        *dst = *src;
                    }
                    self.keep(Candidate {
                        dynamic,
                        depth: offsets_rev.len(),
                        total_offset: offsets_rev.iter().sum(),
                        offsets,
                        root: loc,
                    });
                } else {
                    stack.push(loc);
                    self.dfs(loc, remaining - 1, offsets_rev, stack)?;
                    stack.pop();
                }
                offsets_rev.pop();
                if self.truncated_search {
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}

fn scan_pointers_with(
    source: &impl Source,
    space: &ScanSpace<'_>,
    target: u64,
    options: &PointerScanOptions,
    progress: &Progress,
) -> Result<PointerScanResult> {
    options.validate()?;
    progress.check()?;
    ensure!(
        target != 0 && (space.width != 4 || target <= u32::MAX as u64),
        "Invalid target address"
    );
    ensure!(
        contains_addr(space.readable_ranges, target),
        AccessError::Missing(target)
    );

    let mut index = index_edges(source, space, options, progress)?;
    if index.truncated_edges {
        index = index_edges_frontier(source, space, target, options, progress)?;
    }
    let edges_indexed = index.static_edges.len() + index.dynamic_edges.len();

    let mut ctx = SearchCtx {
        index: &index,
        options,
        progress,
        visited: 0,
        truncated_results: false,
        truncated_search: false,
        best: BinaryHeap::new(),
    };
    let mut offsets_rev = Vec::with_capacity(options.max_depth);
    let mut stack = Vec::with_capacity(options.max_depth + 1);
    stack.push(target);

    if !options.static_only || !index.static_edges.is_empty() {
        for depth in 1..=options.max_depth {
            progress.check()?;
            ctx.dfs(target, depth, &mut offsets_rev, &mut stack)?;
            // Finish the entire depth before stopping. Deeper static paths
            // can still displace dynamic paths, regardless of their length.
            if ctx.truncated_search
                || index.dynamic_edges.is_empty()
                || (ctx.truncated_results
                    && (index.static_edges.is_empty()
                        || ctx.best.peek().is_some_and(|worst| !worst.dynamic)))
            {
                break;
            }
        }
    }
    progress.check()?;
    let mut paths = Vec::with_capacity(ctx.best.len());
    for candidate in ctx.best.into_sorted_vec() {
        if paths.len().is_multiple_of(256) {
            progress.check()?;
        }
        paths.push(candidate.path(space));
    }
    progress.done.store(progress.total.load(Relaxed), Relaxed);
    progress.check()?;

    Ok(PointerScanResult {
        target,
        width: space.width,
        edges_indexed,
        truncated_edges: index.truncated_edges,
        truncated_results: ctx.truncated_results,
        truncated_search: ctx.truncated_search,
        paths,
    })
}

enum ReadPointerError {
    Skip,
    Fatal(anyhow::Error),
}

fn read_pointer(
    source: &impl Source,
    at: u64,
    width: usize,
) -> std::result::Result<u64, ReadPointerError> {
    let mut buf = [0u8; 8];
    match source.fill(&mut buf[..width], at) {
        Ok(()) => Ok(decode_ptr(&buf[..width], width)),
        Err(e) if matches!(e.raw_os_error(), Some(5 | 14)) => Err(ReadPointerError::Skip),
        Err(e) => Err(ReadPointerError::Fatal(access::classify_at(e.into(), at))),
    }
}

fn rescan_pointers_with(
    source: &impl Source,
    readable_ranges: &[Range<u64>],
    static_spans: &[(Range<u64>, String)],
    width: usize,
    paths: &[PointerPath],
    new_target: u64,
    progress: &Progress,
) -> Result<Vec<PointerPath>> {
    progress.check()?;
    ensure!(
        new_target != 0 && (width != 4 || new_target <= u32::MAX as u64),
        "Invalid target address"
    );
    ensure!(
        contains_addr(readable_ranges, new_target),
        AccessError::Missing(new_target)
    );
    progress.total.store(paths.len() as u64, Relaxed);
    progress.done.store(0, Relaxed);

    // Apply the same module eligibility, ambiguity and size rules as a fresh scan.
    let by_name: BTreeMap<_, _> = static_spans
        .iter()
        .map(|(span, name)| (name.to_ascii_lowercase(), span))
        .collect();
    let mut survived = Vec::new();
    let mut seen = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        if i.is_multiple_of(64) {
            progress.check()?;
        }
        if path.offsets.is_empty() || path.offsets.len() > MAX_DEPTH_LIMIT {
            progress.done.store((i + 1) as u64, Relaxed);
            continue;
        }
        let root = if let Some(name) = &path.module {
            let Some(span) = by_name.get(&name.to_ascii_lowercase()) else {
                progress.done.store((i + 1) as u64, Relaxed);
                continue;
            };
            let Some(rebased) = span.start.checked_add(path.base_offset).filter(|at| {
                at.checked_add(width as u64)
                    .is_some_and(|end| end <= span.end)
            }) else {
                progress.done.store((i + 1) as u64, Relaxed);
                continue;
            };
            rebased
        } else {
            path.root
        };
        if root == 0 || (width == 4 && root > u32::MAX as u64) {
            progress.done.store((i + 1) as u64, Relaxed);
            continue;
        }

        let mut at = root;
        seen.clear();
        let mut valid = true;
        for &offset in &path.offsets {
            if seen.contains(&at) || !contains_span(readable_ranges, at, width as u64) {
                valid = false;
                break;
            }
            seen.push(at);
            match read_pointer(source, at, width) {
                Ok(next) if next != 0 => {
                    let Some(sum) = next.checked_add(offset) else {
                        valid = false;
                        break;
                    };
                    if width == 4 && sum > u32::MAX as u64 {
                        valid = false;
                        break;
                    }
                    at = sum;
                }
                Ok(_) | Err(ReadPointerError::Skip) => {
                    valid = false;
                    break;
                }
                Err(ReadPointerError::Fatal(err)) => return Err(err),
            }
        }
        if valid && at == new_target && !seen.contains(&at) {
            survived.push(PointerPath {
                module: path.module.clone(),
                base_offset: path.base_offset,
                root,
                offsets: path.offsets.clone(),
            });
        }
        progress.done.store((i + 1) as u64, Relaxed);
    }
    progress.check()?;
    Ok(survived)
}

impl Session {
    pub fn scan_pointers(
        &self,
        target: u64,
        options: &PointerScanOptions,
        progress: &Progress,
    ) -> Result<PointerScanResult> {
        options.validate()?;
        self.process.check()?;
        let maps = self.process.maps()?;
        let width = self
            .pointer_width_in(&maps)
            .context("Unknown target pointer width")?;
        let regions: Vec<_> = super::readable(&maps).collect();
        let raw_readable: Vec<Range<u64>> = regions.iter().map(|r| r.span.clone()).collect();
        ensure!(!raw_readable.is_empty(), "No readable mappings");
        let readable_ranges = merge_ranges(raw_readable.clone());

        let anon_total: u64 = regions
            .iter()
            .filter(|r| r.kind == 0x20000)
            .map(|r| {
                let span = &r.span;
                match &options.range {
                    Some(limit) => {
                        let s = span.start.max(limit.start);
                        let e = span.end.min(limit.end);
                        e.saturating_sub(s)
                    }
                    None => span.end - span.start,
                }
            })
            .sum();

        let scan_base = if anon_total > PAGEMAP_THRESHOLD {
            match super::pagemap::populated_readable(self.process.pid, &maps, progress) {
                Ok((populated, _)) => populated,
                Err(err)
                    if err.downcast_ref::<AccessError>().is_some_and(|e| {
                        matches!(e, AccessError::Cancelled | AccessError::Closed)
                    }) =>
                {
                    return Err(err);
                }
                Err(_) => raw_readable,
            }
        } else {
            raw_readable
        };
        let scan_ranges = intersect_ranges(&scan_base, options.range.as_ref());

        let modules = super::modules::discover_modules(&self.memory, &maps);
        let static_spans = static_spans_from_modules(&modules, false);

        let space = ScanSpace {
            scan_ranges: &scan_ranges,
            readable_ranges: &readable_ranges,
            static_spans: &static_spans,
            width,
        };
        let result = scan_pointers_with(&self.memory, &space, target, options, progress)?;
        self.process.check()?;
        progress.check()?;
        Ok(result)
    }

    pub fn rescan_pointers(
        &self,
        paths: &[PointerPath],
        new_target: u64,
        progress: &Progress,
    ) -> Result<Vec<PointerPath>> {
        self.process.check()?;
        let maps = self.process.maps()?;
        let width = self
            .pointer_width_in(&maps)
            .context("Unknown target pointer width")?;
        let raw_readable = super::mappings(&maps, true);
        ensure!(!raw_readable.is_empty(), "No readable mappings");
        let readable_ranges = merge_ranges(raw_readable);
        let modules = super::modules::discover_modules(&self.memory, &maps);
        let static_spans = static_spans_from_modules(&modules, false);

        let survived = rescan_pointers_with(
            &self.memory,
            &readable_ranges,
            &static_spans,
            width,
            paths,
            new_target,
            progress,
        )?;
        self.process.check()?;
        progress.check()?;
        Ok(survived)
    }
}

impl MemoryImage {
    pub fn scan_pointers(
        &self,
        target: u64,
        options: &PointerScanOptions,
        progress: &Progress,
    ) -> Result<PointerScanResult> {
        options.validate()?;
        let raw_readable: Vec<Range<u64>> =
            self.regions.iter().map(|(r, _, _)| r.clone()).collect();
        ensure!(!raw_readable.is_empty(), "No readable mappings");
        let readable_ranges = merge_ranges(raw_readable);
        let scan_ranges = intersect_ranges(&readable_ranges, options.range.as_ref());
        let modules = self.modules();
        let static_spans = static_spans_from_modules(&modules, true);

        let space = ScanSpace {
            scan_ranges: &scan_ranges,
            readable_ranges: &readable_ranges,
            static_spans: &static_spans,
            width: self.width,
        };
        scan_pointers_with(self, &space, target, options, progress)
    }

    pub fn rescan_pointers(
        &self,
        paths: &[PointerPath],
        new_target: u64,
        progress: &Progress,
    ) -> Result<Vec<PointerPath>> {
        let raw_readable: Vec<Range<u64>> =
            self.regions.iter().map(|(r, _, _)| r.clone()).collect();
        ensure!(!raw_readable.is_empty(), "No readable mappings");
        let readable_ranges = merge_ranges(raw_readable);
        rescan_pointers_with(
            self,
            &readable_ranges,
            &static_spans_from_modules(&self.modules(), true),
            self.width,
            paths,
            new_target,
            progress,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Table;
    use serde_json::json;

    fn hex_bytes(words: &[u64], width: usize) -> String {
        let mut out = String::new();
        for &w in words {
            let bytes = w.to_le_bytes();
            for b in &bytes[..width] {
                out.push_str(&format!("{b:02X}"));
            }
        }
        out
    }

    fn image(size: &str, segments: &[(u64, &[u64])]) -> MemoryImage {
        let segments: Vec<_> = segments
            .iter()
            .map(|(addr, words)| {
                json!({
                    "address": format!("{addr:X}"), "bytes": hex_bytes(words, 8)
                })
            })
            .collect();
        MemoryImage::parse(
            &serde_json::to_vec(&json!({
                "pointer_size": 8,
                "modules": [{"name": "demo.exe", "base": "1000", "size": size}],
                "segments": segments,
            }))
            .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn result_cap_retains_the_global_best_across_branches_and_depths() {
        let img = image(
            "100",
            &[
                (0x1000, &[0x2000]),
                (0x2000, &[0x4000]),
                (0x3000, &[0x4000]),
                (0x4000, &[0, 123]),
                (0x5000, &[0x3000]),
            ],
        );
        for (static_only, max_offset) in [(true, 0x1000), (false, 0x10)] {
            let mut opts = PointerScanOptions {
                static_only,
                max_offset,
                max_depth: 2,
                ..Default::default()
            };
            let full = img
                .scan_pointers(0x4008, &opts, &Progress::default())
                .unwrap();
            assert!(!full.truncated_results && !full.truncated_search);
            assert_eq!(full.paths.len(), if static_only { 2 } else { 4 });
            assert_eq!(full.paths[0].module.as_deref(), Some("demo.exe"));
            assert_eq!(full.paths[0].offsets, [0, 8]);
            for cap in 1..=full.paths.len() {
                opts.max_results = cap;
                let limited = img
                    .scan_pointers(0x4008, &opts, &Progress::default())
                    .unwrap();
                assert_eq!(limited.paths, full.paths[..cap]);
                assert_eq!(limited.truncated_results, cap < full.paths.len());
            }
        }
    }

    #[test]
    fn dense_unreachable_graph_exhausts_search_budget_even_without_results() {
        let mut words = vec![0x2000; 48];
        words.push(0);
        let img = image(
            "100",
            &[(0x1000, &[0x9000]), (0x9000, &[0]), (0x2000, &words)],
        );
        let opts = PointerScanOptions {
            max_depth: 7,
            max_results: 1,
            max_visits: 512,
            ..Default::default()
        };
        let progress = Progress::default();
        let result = img.scan_pointers(0x2180, &opts, &progress).unwrap();
        assert!(result.paths.is_empty() && result.truncated_search);
        assert!(!result.truncated_results && !result.truncated_edges);
        assert_eq!(progress.fraction(), 1.);
        progress.cancel();
        assert!(matches!(
            img.scan_pointers(0x2180, &opts, &progress)
                .unwrap_err()
                .downcast_ref::<AccessError>(),
            Some(AccessError::Cancelled)
        ));
        // Finishing with exactly the permitted number of visits is complete.
        let opts = PointerScanOptions {
            max_depth: 1,
            max_visits: 1,
            ..opts
        };
        let exact = img
            .scan_pointers(0x9000, &opts, &Progress::default())
            .unwrap();
        assert!(!exact.truncated_search && !exact.truncated_results);
        assert_eq!(exact.paths.len(), 1);
    }

    #[test]
    fn rescan_requires_the_whole_static_root_to_fit_in_the_current_module() {
        let segments: &[(u64, &[u64])] = &[(0x1040, &[0x2000]), (0x2000, &[0, 42])];
        let opts = PointerScanOptions::default();
        let initial = image("100", segments)
            .scan_pointers(0x2008, &opts, &Progress::default())
            .unwrap();
        assert_eq!(initial.paths.len(), 1);
        for (size, count) in [("20", 0), ("47", 0), ("48", 1)] {
            let img = image(size, segments);
            let rescanned = img
                .rescan_pointers(&initial.paths, 0x2008, &Progress::default())
                .unwrap();
            assert_eq!(rescanned.len(), count);
            assert_eq!(
                rescanned,
                img.scan_pointers(0x2008, &opts, &Progress::default())
                    .unwrap()
                    .paths
            );
        }
    }

    #[test]
    fn packed_pointers_at_every_byte_alignment_are_found_once() {
        for width in [4, 8] {
            for delta in 0..width {
                let img = MemoryImage::parse(&serde_json::to_vec(&json!({
                    "pointer_size": width,
                    "modules": [{"name":"packed", "base":"1000", "size":"100"}],
                    "segments": [
                        {"address":"1000", "bytes":format!("{}{}", "FF".repeat(delta), hex_bytes(&[0x2000], width))},
                        {"address":"2000", "bytes":"01000000"}
                    ]
                })).unwrap()).unwrap();
                let opts = PointerScanOptions {
                    unaligned: true,
                    max_depth: 1,
                    ..Default::default()
                };
                let result = img
                    .scan_pointers(0x2000, &opts, &Progress::default())
                    .unwrap();
                assert_eq!(result.paths.len(), 1);
                assert_eq!(result.paths[0].root, 0x1000 + delta as u64);
            }
        }
    }

    #[test]
    fn mixed_batch_keeps_direct_record_literals_and_rolls_back_invalid_pointers() {
        let direct = crate::Record {
            description: "Direct".into(),
            address: crate::Address::parse("1000", Kind::I32, 4).unwrap(),
        };
        let mut table = Table::empty();
        table.append(vec![direct.clone()]).unwrap();
        let before = table.to_xml().unwrap();
        let path = PointerPath {
            module: None,
            root: 0x1010,
            base_offset: 0x1010,
            offsets: vec![0x20, 0x18],
        };
        let record = path.to_record("Pointer".into(), Kind::I32, 4);
        let mut invalid = record.clone();
        invalid.offsets.push("???".into());
        assert!(table.append(vec![direct.clone().into(), invalid]).is_err());
        assert_eq!(table.to_xml().unwrap(), before);
        assert_eq!(table.append(vec![direct.into(), record]).unwrap(), 1);
        let after = Table::parse(table.to_xml().unwrap()).unwrap();
        assert_eq!(after.entries[2].offsets, ["18", "20"]);
        assert_eq!(after.watch(2).unwrap(), table.watch(2).unwrap());
    }

    #[test]
    fn to_record_and_expression_compile_to_identical_watches() {
        for path in [
            PointerPath {
                module: Some("my-game.bin".into()),
                base_offset: 0x1234,
                root: 0x401234,
                offsets: vec![0x20, 0x18],
            },
            PointerPath {
                module: Some("game.exe".into()),
                base_offset: 0,
                root: 0x140000000,
                offsets: vec![0],
            },
            PointerPath {
                module: None,
                base_offset: 0x5000,
                root: 0x5000,
                offsets: vec![0x10, 0x0, 0x38],
            },
        ] {
            let mut from_record = Table::empty();
            from_record
                .append(vec![path.to_record("Score".into(), Kind::I32, 4)])
                .unwrap();
            let xml = from_record.to_xml().unwrap();
            let reparsed = Table::parse(xml).unwrap();
            let watch_record = reparsed.watch(0).unwrap();

            let expr = path.expression();
            let from_expr = Table::parse(format!(
                "<CheatTable><CheatEntries><CheatEntry><ID>0</ID><VariableType>4 Bytes</VariableType><ShowAsSigned>1</ShowAsSigned><Address>{expr}</Address></CheatEntry></CheatEntries></CheatTable>"
            ))
            .unwrap();
            let watch_expr = from_expr.watch(0).unwrap();

            assert_eq!(watch_record, watch_expr, "mismatch for {expr}");
        }
    }

    #[test]
    fn offline_image_pointer_scan_rescan_cycles_and_dynamic_roots() {
        // Build a 64-bit image with:
        // - Static module "game.bin" at 0x10000..0x11000:
        //   0x10040 -> 0x20000 (outer)
        // - Heap outer at 0x20000:
        //   0x20020 -> 0x30000 (inner)
        // - Heap inner at 0x30000:
        //   0x30018 = 555i32 (target = 0x30018)
        // - Cycle on heap:
        //   0x40000 -> 0x40010, 0x40010 -> 0x40000, 0x40018 -> 0x30018
        let mut outer = vec![0u64; 8];
        outer[4] = 0x30000; // offset 0x20
        let mut inner = vec![0u64; 8];
        inner[3] = 555; // offset 0x18
        let img1 = MemoryImage::parse(
            &serde_json::to_vec(&json!({
                "pointer_size": 8,
                "modules": [{"name": "game.bin", "base": "10000", "size": "1000"}],
                "segments": [
                    {"address": "10040", "bytes": hex_bytes(&[0x20000], 8)},
                    {"address": "20000", "bytes": hex_bytes(&outer, 8)},
                    {"address": "30000", "bytes": hex_bytes(&inner, 8)},
                    {"address": "40000", "bytes": hex_bytes(&[0x40010, 0x40000, 0x40000, 0x30018], 8)},
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        let opts = PointerScanOptions {
            max_depth: 3,
            max_offset: 0x100,
            static_only: true,
            ..Default::default()
        };
        let res = img1
            .scan_pointers(0x30018, &opts, &Progress::default())
            .unwrap();
        assert_eq!(res.width, 8);
        assert_eq!(res.paths.len(), 1);
        assert_eq!(res.paths[0].module.as_deref(), Some("game.bin"));
        assert_eq!(res.paths[0].base_offset, 0x40);
        assert_eq!(res.paths[0].root, 0x10040);
        assert_eq!(res.paths[0].offsets, vec![0x20, 0x18]);
        assert_eq!(res.paths[0].expression(), r#"[["game.bin"+40]+20]+18"#);

        // Verify static_only = false also finds dynamic roots without infinite cycle loops.
        let dyn_res = img1
            .scan_pointers(
                0x30018,
                &PointerScanOptions {
                    max_depth: 4,
                    max_offset: 0x100,
                    static_only: false,
                    ..Default::default()
                },
                &Progress::default(),
            )
            .unwrap();
        assert!(
            dyn_res
                .paths
                .iter()
                .any(|p| p.module.is_none() && p.root == 0x20020 && p.offsets == [0x18])
        );
        assert!(
            dyn_res
                .paths
                .iter()
                .any(|p| p.module.as_deref() == Some("game.bin"))
        );

        // Rebased ASLR image: "game.bin" moved to 0x500000, outer moved to 0x600000, inner moved to 0x700000.
        let mut outer2 = vec![0u64; 8];
        outer2[4] = 0x700000;
        let img2 = MemoryImage::parse(
            &serde_json::to_vec(&json!({
                "pointer_size": 8,
                "modules": [{"name": "game.bin", "base": "500000", "size": "1000"}],
                "segments": [
                    {"address": "500040", "bytes": hex_bytes(&[0x600000], 8)},
                    {"address": "600000", "bytes": hex_bytes(&outer2, 8)},
                    {"address": "700000", "bytes": hex_bytes(&inner, 8)},
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        let survived = img2
            .rescan_pointers(&dyn_res.paths, 0x700018, &Progress::default())
            .unwrap();
        assert_eq!(survived.len(), 1);
        assert_eq!(survived[0].module.as_deref(), Some("game.bin"));
        assert_eq!(survived[0].base_offset, 0x40);
        assert_eq!(survived[0].root, 0x500040);
        assert_eq!(survived[0].offsets, vec![0x20, 0x18]);
    }

    #[test]
    fn options_validation_32bit_unaligned_and_edge_truncation() {
        // 32-bit image with an unaligned pointer at 0x1001 (1-byte offset inside module).
        let mut mod_bytes = [0u8; 16];
        mod_bytes[1..5].copy_from_slice(&0x2000u32.to_le_bytes());
        mod_bytes[8..12].copy_from_slice(&0x2000u32.to_le_bytes());
        let mod_hex: String = mod_bytes.iter().map(|b| format!("{b:02X}")).collect();
        let target_hex = hex_bytes(&[0, 0, 99], 4);
        let img = MemoryImage::parse(
            &serde_json::to_vec(&json!({
                "pointer_size": 4,
                "modules": [{"name": "game32.exe", "base": "1000", "size": "1000"}],
                "segments": [
                    {"address": "1000", "bytes": mod_hex},
                    {"address": "2000", "bytes": target_hex},
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        // Invalid options rejected.
        for bad in [
            PointerScanOptions {
                max_depth: 0,
                ..Default::default()
            },
            PointerScanOptions {
                max_depth: 8,
                ..Default::default()
            },
            PointerScanOptions {
                max_offset: MAX_OFFSET_LIMIT + 1,
                ..Default::default()
            },
            PointerScanOptions {
                max_results: 0,
                ..Default::default()
            },
            PointerScanOptions {
                max_visits: 0,
                ..Default::default()
            },
            PointerScanOptions {
                max_visits: MAX_VISITS_LIMIT + 1,
                ..Default::default()
            },
            PointerScanOptions {
                max_edges: 0,
                ..Default::default()
            },
            PointerScanOptions {
                range: Some(Range {
                    start: 0x2000,
                    end: 0x1000,
                }),
                ..Default::default()
            },
        ] {
            assert!(
                img.scan_pointers(0x2008, &bad, &Progress::default())
                    .is_err()
            );
        }
        assert!(
            img.scan_pointers(0, &PointerScanOptions::default(), &Progress::default())
                .is_err()
        );
        assert!(
            img.scan_pointers(0x9000, &PointerScanOptions::default(), &Progress::default())
                .is_err()
        );

        // 32-bit unaligned uses stride 1 and finds both 0x1001 and 0x1008.
        let unaligned = img
            .scan_pointers(
                0x2008,
                &PointerScanOptions {
                    max_depth: 2,
                    max_offset: 0x20,
                    static_only: true,
                    unaligned: true,
                    ..Default::default()
                },
                &Progress::default(),
            )
            .unwrap();
        assert_eq!(unaligned.width, 4);
        assert_eq!(unaligned.paths.len(), 2);
        assert!(
            unaligned
                .paths
                .iter()
                .any(|p| p.base_offset == 1 && p.offsets == [8])
        );
        assert!(
            unaligned
                .paths
                .iter()
                .any(|p| p.base_offset == 8 && p.offsets == [8])
        );

        // max_edges = 1 truncates edge indexing cleanly.
        let trunc = img
            .scan_pointers(
                0x2008,
                &PointerScanOptions {
                    max_depth: 2,
                    max_offset: 0x20,
                    static_only: true,
                    unaligned: true,
                    max_edges: 1,
                    ..Default::default()
                },
                &Progress::default(),
            )
            .unwrap();
        assert_eq!(trunc.edges_indexed, 1);
        assert!(trunc.truncated_edges);
    }

    #[test]
    fn frontier_fallback_finds_chain_beyond_max_edges_noise() {
        // Fill a low heap with 64 noise pointers (exceeding max_edges=16), while
        // the real depth-2 chain (`game.exe+8` -> `0x3000` -> `0x4010`) sits
        // at higher addresses after the noise.
        let mut noise = Vec::with_capacity(64 * 8);
        for _ in 0..64 {
            noise.extend_from_slice(&0x1000u64.to_le_bytes());
        }
        let hex = |bs: &[u8]| {
            bs.iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let mut heap_mid = vec![0u8; 32];
        heap_mid[0x10..0x18].copy_from_slice(&0x4000u64.to_le_bytes());
        let mut static_mod = vec![0u8; 32];
        static_mod[0x08..0x10].copy_from_slice(&0x3000u64.to_le_bytes());
        let target_seg = vec![0x2Au8; 32];
        let json = format!(
            r#"{{"pointer_size":8,"modules":[{{"name":"game.exe","base":"5000","size":"20"}}],"segments":[
                {{"address":"1000","protection":"W","bytes":"{}"}},
                {{"address":"3000","protection":"W","bytes":"{}"}},
                {{"address":"4000","protection":"W","bytes":"{}"}},
                {{"address":"5000","protection":"W","bytes":"{}"}}
            ]}}"#,
            hex(&noise),
            hex(&heap_mid),
            hex(&target_seg),
            hex(&static_mod),
        );
        let img = MemoryImage::parse(json.as_bytes()).unwrap();
        let result = img
            .scan_pointers(
                0x4018,
                &PointerScanOptions {
                    max_depth: 2,
                    max_offset: 0x40,
                    static_only: true,
                    max_edges: 16,
                    ..Default::default()
                },
                &Progress::default(),
            )
            .unwrap();
        assert!(!result.truncated_edges);
        assert!(
            result.paths.iter().any(|p| {
                p.module.as_deref() == Some("game.exe")
                    && p.base_offset == 0x08
                    && p.offsets == [0x10, 0x18]
            }),
            "expected chain not found in {:?}",
            result.paths
        );
    }
}
