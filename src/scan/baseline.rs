//! Numeric scans with aligned or overlapping windows. Dense candidates use one bit per
//! slot after filtering, rather than a separate address and value per slot.
use super::{BLOCK, Filter, Hit, Kind, MAX_HITS, Progress, Sample, Snapshot, blocks_shard};
use anyhow::{Result, ensure};
use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
};

const PAGE: usize = 4096;
const PARALLEL_THRESHOLD: u64 = 8 * 1024 * 1024;
const MAX_SCAN_THREADS: usize = 8;

#[derive(Clone, Debug)]
pub(super) struct Page {
    start: u64,
    len: usize,
    // Exact results can share a single word, even at overlapping addresses.
    data: Arc<[u8]>,
    // One zero or exact-word pool per snapshot, independent of history.
    pooled: bool,
    active: Option<Arc<[u64]>>,
    count: usize,
}

impl Page {
    fn active(&self, i: usize) -> bool {
        self.active
            .as_ref()
            .is_none_or(|m| m[i / 64] & (1u64 << (i % 64)) != 0)
    }
}

struct ShardOutcome {
    hits: Vec<Hit>,
    pages: Vec<Page>,
    count: usize,
    retained: u64,
    skipped_bytes: u64,
}

/// Split `ranges` into up to `parts` roughly equal-byte shards. When
/// `split_inside` is true (aligned scans), large contiguous ranges are cut on
/// `BLOCK` boundaries so values never straddle shards; when false (unaligned),
/// cuts only occur between distinct mappings.
fn partition_ranges(
    ranges: &[Range<u64>],
    parts: usize,
    split_inside: bool,
) -> Vec<Vec<Range<u64>>> {
    let total: u64 = ranges.iter().map(|r| r.end - r.start).sum();
    if parts <= 1 || total == 0 {
        return vec![ranges.to_vec()];
    }
    let target = (total / parts as u64).max(BLOCK as u64);
    let mut shards: Vec<Vec<Range<u64>>> = Vec::with_capacity(parts);
    let mut current: Vec<Range<u64>> = Vec::new();
    let mut current_bytes = 0u64;

    for range in ranges {
        let mut start = range.start;
        while start < range.end {
            let rem_in_range = range.end - start;
            if split_inside && shards.len() + 1 < parts && current_bytes + rem_in_range > target {
                let want = target.saturating_sub(current_bytes);
                let cut_len = want.next_multiple_of(BLOCK as u64).min(rem_in_range);
                let mid = start + cut_len;
                if mid > start {
                    current.push(start..mid);
                    current_bytes += mid - start;
                    start = mid;
                }
                if current_bytes >= target && !current.is_empty() {
                    shards.push(std::mem::take(&mut current));
                    current_bytes = 0;
                }
            } else {
                current.push(start..range.end);
                current_bytes += rem_in_range;
                start = range.end;
                if shards.len() + 1 < parts && current_bytes >= target {
                    shards.push(std::mem::take(&mut current));
                    current_bytes = 0;
                }
            }
        }
    }
    if !current.is_empty() {
        shards.push(current);
    }
    shards
}

#[allow(clippy::too_many_arguments)]
fn scan_shard(
    file: &impl super::Source,
    ranges: &[Range<u64>],
    filter: &Filter,
    kind: Kind,
    width: usize,
    stride: usize,
    unknown: bool,
    pattern: Option<&Arc<[u8]>>,
    zeros: &Arc<[u8]>,
    zero_matches: bool,
    progress: &Progress,
    limit_mib: usize,
    shared_retained: &AtomicU64,
    budget_exceeded: &AtomicBool,
) -> Result<ShardOutcome> {
    let mut hits = Vec::new();
    let mut pages = Vec::new();
    let mut total_count = 0usize;
    let mut retained = 0u64;
    let mut joined = Vec::new();
    let skipped_bytes = blocks_shard(file, ranges, progress, |base, buffer, contiguous| {
        if budget_exceeded.load(Relaxed) {
            check_range_budget(shared_retained.load(Relaxed), limit_mib)?;
        }
        // Keep only bytes that could start a value ending in the next read.
        // On a gap or new mapping restart at the next naturally aligned address.
        if !contiguous {
            joined.clear();
        }
        let offset = if !joined.is_empty() {
            0
        } else {
            (stride - base as usize % stride) % stride
        };
        if offset >= buffer.len() {
            return Ok(());
        }
        let start = base + offset as u64 - joined.len() as u64;
        let carry = joined.len();
        // The aligned path normally has no carry. Scan the borrowed block
        // directly, copying only an incomplete trailing window for the next read.
        let input = &buffer[offset..];
        let window = if carry == 0 {
            input
        } else {
            joined.extend_from_slice(input);
            joined.as_slice()
        };
        let slots = (window.len() + stride).saturating_sub(width) / stride;
        // Keep the crossing candidates separate so an unavailable previous
        // block cannot hide an entire page of still-readable addresses.
        let prefix = carry.div_ceil(stride).min(slots);
        let mut first = 0;
        while first < slots {
            let count = if first == 0 && prefix > 0 {
                prefix
            } else {
                (slots - first).min(PAGE / stride)
            };
            let at = start + (first * stride) as u64;
            let data = &window[first * stride..(first + count - 1) * stride + width];
            first += count;
            let zero_page = data == zeros.as_ref();
            if zero_page && !unknown && !zero_matches {
                continue;
            }
            let mut mask = [0u64; PAGE / 64];
            let mut matches = 0;
            let mut record = |i: usize, word: &[u8]| {
                mask[i / 64] |= 1u64 << (i % 64);
                matches += 1;
                if total_count + matches <= MAX_HITS {
                    let value = Sample::new(word);
                    hits.push(Hit {
                        address: at + (i * stride) as u64,
                        previous: value.clone(),
                        value,
                    });
                }
            };
            if unknown || (zero_page && total_count >= MAX_HITS) {
                matches = count;
            } else if let Some(target) = pattern {
                // Specialize exact comparisons in the hot loop for each width.
                macro_rules! words {
                    ($n:literal) => {{
                        let wanted: [u8; $n] = target.as_ref().try_into().unwrap();
                        if stride == $n {
                            for (i, word) in data.as_chunks::<$n>().0.iter().enumerate() {
                                if *word == wanted {
                                    record(i, word);
                                }
                            }
                        } else {
                            for (i, word) in data.windows($n).enumerate() {
                                if word == wanted {
                                    record(i, word);
                                }
                            }
                        }
                    }};
                }
                match width {
                    1 => words!(1),
                    2 => words!(2),
                    4 => words!(4),
                    8 => words!(8),
                    _ => unreachable!(),
                }
            } else {
                for (i, word) in data.windows(width).step_by(stride).enumerate() {
                    if filter.accepts(kind, word, word) {
                        record(i, word);
                    }
                }
            }
            if matches == 0 {
                continue;
            }
            let delta = (count * stride) as u64;
            retained += delta;
            let global_retained = shared_retained.fetch_add(delta, Relaxed) + delta;
            if matches!(filter, Filter::Exact(_)) {
                ensure!(
                    global_retained <= 4096u64 * 1024 * 1024,
                    "Matches span more than 4 GiB of pages. Choose a less common value."
                );
            } else if !unknown && let Err(err) = check_range_budget(global_retained, limit_mib) {
                budget_exceeded.store(true, Relaxed);
                return Err(err);
            }
            let active = (matches < count).then(|| Arc::from(&mask[..count.div_ceil(64)]));
            let previous = if let Some(pattern) = pattern {
                pattern.clone()
            } else if zero_page {
                zeros.clone()
            } else {
                Arc::from(data)
            };
            pages.push(Page {
                start: at,
                len: data.len(),
                data: previous,
                pooled: pattern.is_some() || zero_page,
                active,
                count: matches,
            });
            total_count += matches;
        }
        let consumed = slots * stride;
        if carry == 0 {
            joined.extend_from_slice(&input[consumed..]);
        } else {
            joined.copy_within(consumed.., 0);
            joined.truncate(joined.len() - consumed);
        }
        Ok(())
    })?;
    Ok(ShardOutcome {
        hits,
        pages,
        count: total_count,
        retained,
        skipped_bytes,
    })
}

/// Each page owns at most PAGE starting positions. Overlapping windows share
/// the trailing bytes with the next page, but never share a start address.
pub(super) fn first(
    file: &impl super::Source,
    ranges: &[Range<u64>],
    filter: &Filter,
    progress: &Progress,
    limit_mib: usize,
    out: &mut Snapshot,
) -> Result<()> {
    let width = out.width;
    let stride = out.stride;
    let unknown = matches!(filter, Filter::Unknown(_));
    let pattern: Option<Arc<[u8]>> = filter.exact_pattern().map(Arc::from);
    let total_bytes: u64 = ranges.iter().map(|r| r.end - r.start).sum();
    if unknown {
        ensure!(
            (1..=4096).contains(&limit_mib),
            "Snapshot limit must be 1–4096 MiB"
        );
        let required = total_bytes.div_ceil(1024 * 1024);
        ensure!(
            required <= limit_mib as u64,
            "Unknown scan covers {required} MiB. Increase the {limit_mib} MiB limit or try an exact value."
        );
        out.pages
            .try_reserve(total_bytes.div_ceil(PAGE as u64) as usize)?;
    }
    progress.total.store(total_bytes, Relaxed);
    let zeros: Arc<[u8]> = Arc::from(vec![0u8; PAGE + width - stride]);
    let zero_matches = filter.accepts(out.kind, &zeros[..width], &zeros[..width]);

    let threads = if !unknown && total_bytes >= PARALLEL_THRESHOLD {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .clamp(1, MAX_SCAN_THREADS)
    } else {
        1
    };
    let shards = partition_ranges(ranges, threads, stride == width);
    let shared_retained = AtomicU64::new(0);
    let budget_exceeded = AtomicBool::new(false);

    let outcomes: Vec<ShardOutcome> = if shards.len() <= 1 {
        vec![scan_shard(
            file,
            ranges,
            filter,
            out.kind,
            width,
            stride,
            unknown,
            pattern.as_ref(),
            &zeros,
            zero_matches,
            progress,
            limit_mib,
            &shared_retained,
            &budget_exceeded,
        )?]
    } else {
        let kind = out.kind;
        let pattern_ref = pattern.as_ref();
        let zeros_ref = &zeros;
        let shared_ref = &shared_retained;
        let exceeded_ref = &budget_exceeded;
        std::thread::scope(|scope| -> Result<Vec<ShardOutcome>> {
            let handles: Vec<_> = shards
                .iter()
                .map(|shard| {
                    scope.spawn(move || {
                        scan_shard(
                            file,
                            shard,
                            filter,
                            kind,
                            width,
                            stride,
                            unknown,
                            pattern_ref,
                            zeros_ref,
                            zero_matches,
                            progress,
                            limit_mib,
                            shared_ref,
                            exceeded_ref,
                        )
                    })
                })
                .collect();
            let mut merged = Vec::with_capacity(handles.len());
            let mut first_err = None;
            for handle in handles {
                match handle
                    .join()
                    .map_err(|_| anyhow::anyhow!("Scanner worker thread panicked"))?
                {
                    Ok(outcome) => merged.push(outcome),
                    Err(err) => {
                        if first_err.is_none() {
                            first_err = Some(err);
                        }
                    }
                }
            }
            if let Some(err) = first_err {
                return Err(err);
            }
            Ok(merged)
        })?
    };

    let mut total_retained = 0u64;
    let mut total_skipped = 0u64;
    for shard in outcomes {
        total_retained = total_retained.saturating_add(shard.retained);
        total_skipped = total_skipped.saturating_add(shard.skipped_bytes);
        if matches!(filter, Filter::Exact(_)) {
            ensure!(
                total_retained <= 4096u64 * 1024 * 1024,
                "Matches span more than 4 GiB of pages. Choose a less common value."
            );
        } else if !unknown {
            check_range_budget(total_retained, limit_mib)?;
        }
        if out.count < MAX_HITS && !shard.hits.is_empty() {
            let take = (MAX_HITS - out.count).min(shard.hits.len());
            out.hits.extend(shard.hits.into_iter().take(take));
        }
        out.pages.extend(shard.pages);
        out.count += shard.count;
    }
    ensure!(total_skipped < total_bytes, "No region could be read");
    out.skipped_bytes = total_skipped;
    finish(out, unknown);
    Ok(())
}

fn check_range_budget(retained: u64, limit_mib: usize) -> Result<()> {
    ensure!(
        retained <= limit_mib as u64 * 1024 * 1024,
        "Matching pages exceed the {limit_mib} MiB limit. Narrow the interval or increase the limit."
    );
    Ok(())
}

fn finish(out: &mut Snapshot, unknown: bool) {
    // Unknown initial scans only build pages, even below the hit limit.
    if !unknown && out.count <= MAX_HITS {
        out.pages = Vec::new();
    } else {
        out.hits = Vec::new();
        // Finalize this on the scan worker. History queries run on the UI
        // thread and must not traverse millions of pages per entry.
        out.page_storage = storage(&out.pages);
    }
}

pub(super) fn refine(
    file: &impl super::Source,
    ranges: &[Range<u64>],
    old: &Snapshot,
    filter: &Filter,
    progress: &Progress,
    out: &mut Snapshot,
    limit_mib: usize,
) -> Result<()> {
    let mut retained = 0u64;
    progress.total.store(old.pages.len() as u64, Relaxed);
    let mut region = 0;
    let mut buf = vec![0u8; super::BLOCK];
    let mut buffered = 0..0;
    let width = old.width;
    let stride = old.stride;
    let pattern: Option<Arc<[u8]>> = filter.exact_pattern().map(Arc::from);
    let finder = pattern.as_deref().map(memchr::memmem::Finder::new);
    for (p, page) in old.pages.iter().enumerate() {
        progress.check()?;
        progress.done.store((p + 1) as u64, Relaxed);
        let start = page.start;
        while region < ranges.len() && ranges[region].end <= start {
            region += 1;
        }
        if region == ranges.len()
            || !ranges[region].contains(&start)
            || ranges[region].end < start + width as u64
        {
            out.lost += page.count;
            continue;
        }
        let end = ranges[region].end.min(start + page.len as u64);
        let len = (end - start) as usize;
        let slots = (len - width) / stride + 1;
        if len < page.len {
            let total = (page.len - width) / stride + 1;
            out.lost += (slots..total).filter(|&i| page.active(i)).count();
        }
        if !buffered.contains(&start) || buffered.end < end {
            // Batch only contiguous candidate pages in this mapping. If a
            // mapping changes mid-read, retry the single page before skipping.
            let mut last = end;
            for next in &old.pages[p + 1..] {
                let next_end = next.start + next.len as u64;
                if next.start > last
                    || next_end > ranges[region].end
                    || next_end - start > buf.len() as u64
                {
                    break;
                }
                last = next_end;
            }
            let mut read = file.fill(&mut buf[..(last - start) as usize], start);
            if read.is_err() && last != end {
                last = end;
                read = file.fill(&mut buf[..len], start);
            }
            if let Err(e) = read {
                if !matches!(e.raw_os_error(), Some(5 | 14)) {
                    return Err(super::access::classify_at(e.into(), start));
                }
                out.lost += (0..slots).filter(|&i| page.active(i)).count();
                continue;
            }
            buffered = start..last;
        }
        let offset = (start - buffered.start) as usize;
        let current = &buf[offset..offset + len];
        // Reject entire pages before decoding slots. A byte match still has
        // to pass the alignment and active-slot checks below.
        if finder.as_ref().is_some_and(|f| f.find(current).is_none()) {
            continue;
        }
        // Exact snapshots may store one word for the entire page. Compare
        // repeated aligned words in bulk, only when every slot is present.
        let same = len == page.len
            && (page.data.as_ref() == current
                || (page.data.len() == width
                    && width == stride
                    && page.active.is_none()
                    && page.data.as_ref() == &current[..width]
                    && current[width..] == current[..len - width]));
        if same {
            match filter {
                Filter::Changed | Filter::Increased | Filter::Decreased => continue,
                Filter::Unchanged if out.count + page.count > MAX_HITS => {
                    out.count += page.count;
                    out.pages.push(page.clone());
                    continue;
                }
                _ => {}
            }
        }
        let mut mask = [0u64; PAGE / 64];
        let mut count = 0;
        for (i, b) in current.windows(width).step_by(stride).enumerate() {
            if !page.active(i) {
                continue;
            }
            let a = if page.data.len() == width {
                page.data.as_ref()
            } else {
                &page.data[i * stride..i * stride + width]
            };
            if filter.accepts(out.kind, a, b) {
                mask[i / 64] |= 1u64 << (i % 64);
                count += 1;
                if out.count + count <= MAX_HITS {
                    out.hits.push(Hit {
                        address: start + (i * stride) as u64,
                        previous: Sample::new(a),
                        value: Sample::new(b),
                    });
                }
            }
        }
        if count > 0 {
            if matches!(filter, Filter::Between(_)) {
                retained += (slots * stride) as u64;
                check_range_budget(retained, limit_mib)?;
            }
            out.count += count;
            let active = if count == page.count {
                page.active.clone()
            } else {
                Some(Arc::from(&mask[..slots.div_ceil(64)]))
            };
            let (data, pooled) = if let Some(word) = &pattern {
                (word.clone(), true)
            } else if same || (len == page.len && matches!(filter, Filter::Unchanged)) {
                (page.data.clone(), page.pooled)
            } else {
                (Arc::from(current), false)
            };
            out.pages.push(Page {
                start,
                len,
                data,
                pooled,
                active,
                count,
            });
        }
    }
    ensure!(
        old.count == 0 || out.lost < old.count,
        "All candidate addresses are unavailable"
    );
    finish(out, false);
    Ok(())
}

// Zero-filled pages and exact words share their allocation. Count it once,
// even when nonzero pages are interspersed. Masks are private to each page.
fn storage(pages: &[Page]) -> usize {
    let mut counted_pool = false;
    pages
        .iter()
        .map(|p| {
            let mut bytes = p.active.as_ref().map_or(0, |m| 32 + 8 * m.len());
            if !p.pooled || !counted_pool {
                bytes += 32 + p.data.len();
                counted_pool |= p.pooled;
            }
            bytes
        })
        .sum()
}
