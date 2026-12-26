//! CE-compatible range queries and streaming multi-region scans.
//! Never expose a process handle to Lua or reuse another PID's hits.
use super::{
    AccessError, MAX_HITS, MemoryImage, Process, Progress, Region, Session, Source,
    offline::{Budget, CompiledQuery, Criteria, QueryPlan, Request, Results},
};
use anyhow::{Context, Result, ensure};
use std::{io::ErrorKind, ops::Range, sync::atomic::Ordering::Relaxed};

const WINDOW: u64 = 4 * 1024 * 1024;
const MAX_SAMPLE_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const MAX_LIVE_SCANS: usize = 256;
pub(crate) const MAX_LIVE_RETAINED_BYTES: usize = 64 * 1024 * 1024;

/// Shared per-run scan count and cumulative retained hit-memory budget across
/// AA preparation and live Lua execution.
#[derive(Debug, Default)]
pub(crate) struct LiveBudget {
    pub runs: usize,
    pub retained_bytes: usize,
}

impl LiveBudget {
    pub(crate) fn charge_run(&mut self) -> Result<()> {
        self.runs += 1;
        ensure!(self.runs <= MAX_LIVE_SCANS, "Scan count limit exceeded");
        Ok(())
    }

    pub(crate) fn remaining_bytes(&self) -> usize {
        MAX_LIVE_RETAINED_BYTES.saturating_sub(self.retained_bytes)
    }

    pub(crate) fn charge_retained(&mut self, bytes: usize) -> Result<()> {
        let next = self.retained_bytes.saturating_add(bytes);
        ensure!(
            next <= MAX_LIVE_RETAINED_BYTES,
            "Live scan memory limit exceeded"
        );
        self.retained_bytes = next;
        Ok(())
    }
}

pub struct Matches {
    prior: Results,
    criteria: Criteria,
    process: Option<Process>,
    range: Range<u64>,
    pub rows: Vec<Match>,
}
#[derive(Debug, serde::Serialize, PartialEq, Eq)]
pub struct Match {
    pub address: u64,
    pub bit: Option<u8>,
    pub value: String,
}

impl Progress {
    pub(super) fn begin_query(&self, total: u64) {
        self.done.store(0, Relaxed);
        self.total.store(total.max(1), Relaxed);
    }

    pub(super) fn query_progress(&self, done: u64) -> Result<()> {
        self.check()?;
        self.done.store(done, Relaxed);
        Ok(())
    }

    fn finish_query(&self) -> Result<()> {
        self.query_progress(self.total.load(Relaxed))
    }
}

fn prepare(
    request: &Request,
    previous: Option<&Matches>,
    process: Option<&Process>,
) -> Result<QueryPlan> {
    ensure!(!request.range.is_empty(), "End must exceed start.");
    if let Some(old) = previous {
        ensure!(
            old.process.as_ref() == process && old.range == request.range,
            "Refine the original target and interval"
        );
    }
    let plan = QueryPlan::compile(request, previous.map(|old| &old.prior))?;
    if let Some(old) = previous {
        ensure!(
            plan.criteria == old.criteria,
            "Keep the original protection and alignment"
        );
    }
    Ok(plan)
}

impl MemoryImage {
    pub fn query(
        &self,
        request: Request,
        previous: Option<&Matches>,
        progress: &Progress,
    ) -> Result<Matches> {
        progress.check()?;
        let plan = prepare(&request, previous, None)?;
        let prior = self.search_plan(
            &request.range,
            &plan,
            previous.map(|old| &old.prior),
            &mut Budget::cancellable(progress),
            Some(progress),
        )?;
        let rows = prior
            .addresses
            .iter()
            .enumerate()
            .map(|(i, &address)| {
                progress.check()?;
                Ok(Match {
                    address,
                    bit: prior.bit(i)?,
                    value: prior.value(self, i)?,
                })
            })
            .collect::<Result<_>>()?;
        progress.finish_query()?;
        Ok(Matches {
            prior,
            criteria: plan.criteria,
            process: None,
            range: request.range,
            rows,
        })
    }

    pub fn aob_scan_module(
        &self,
        module: &str,
        pattern: &str,
        protection: &str,
        progress: &Progress,
    ) -> Result<Matches> {
        let info = self.module(module)?;
        ensure!(info.size > 0, "Module ‘{}’ has no declared size", info.name);
        let end = info
            .base
            .checked_add(info.size)
            .context("Module address range overflow")?;
        let request = Request {
            option: 1,
            vartype: 8,
            low: pattern.to_owned(),
            range: info.base..end,
            flags: protection.to_owned(),
            ..Default::default()
        };
        self.query(request, None, progress)
    }

    pub fn aob_scan_first(
        &self,
        pattern: &str,
        range: Range<u64>,
        protection: &str,
        progress: &Progress,
    ) -> Result<Option<u64>> {
        progress.check()?;
        let request = Request {
            option: 1,
            vartype: 8,
            low: pattern.to_owned(),
            range,
            flags: protection.to_owned(),
            ..Default::default()
        };
        let mut plan = prepare(&request, None, None)?;
        plan.limit = Some(1);
        let prior = self.search_plan(
            &request.range,
            &plan,
            None,
            &mut Budget::cancellable(progress),
            Some(progress),
        )?;
        progress.finish_query()?;
        Ok(prior.addresses.first().copied())
    }

    pub fn aob_scan_module_first(
        &self,
        module: &str,
        pattern: &str,
        protection: &str,
        progress: &Progress,
    ) -> Result<Option<u64>> {
        let info = self.module(module)?;
        ensure!(info.size > 0, "Module ‘{}’ has no declared size", info.name);
        let end = info
            .base
            .checked_add(info.size)
            .context("Module address range overflow")?;
        self.aob_scan_first(pattern, info.base..end, protection, progress)
    }

    pub fn aob_scan_unique(
        &self,
        pattern: &str,
        range: Range<u64>,
        protection: &str,
        progress: &Progress,
    ) -> Result<Option<u64>> {
        progress.check()?;
        let request = Request {
            option: 1,
            vartype: 8,
            low: pattern.to_owned(),
            range,
            flags: protection.to_owned(),
            ..Default::default()
        };
        let mut plan = prepare(&request, None, None)?;
        plan.limit = Some(2);
        let prior = self.search_plan(
            &request.range,
            &plan,
            None,
            &mut Budget::cancellable(progress),
            Some(progress),
        )?;
        progress.finish_query()?;
        Ok((prior.addresses.len() == 1).then(|| prior.addresses[0]))
    }

    pub fn aob_scan_module_unique(
        &self,
        module: &str,
        pattern: &str,
        protection: &str,
        progress: &Progress,
    ) -> Result<Option<u64>> {
        let info = self.module(module)?;
        ensure!(info.size > 0, "Module ‘{}’ has no declared size", info.name);
        let end = info
            .base
            .checked_add(info.size)
            .context("Module address range overflow")?;
        self.aob_scan_unique(pattern, info.base..end, protection, progress)
    }
}

fn check_hit_cap(
    count: usize,
    width: usize,
    retained: &mut usize,
    value_len: usize,
    has_bit: bool,
    max_retained: Option<usize>,
) -> Result<()> {
    ensure!(
        count < MAX_HITS,
        "More than one million matches. Choose a less common value."
    );
    ensure!(
        (count + 1).saturating_mul(width) <= MAX_SAMPLE_BYTES,
        "Too many long text matches to keep. Choose a more specific string."
    );
    let entry_bytes = std::mem::size_of::<Match>()
        + std::mem::size_of::<u64>()
        + width
        + value_len
        + usize::from(has_bit);
    *retained = retained.saturating_add(entry_bytes);
    if let Some(limit) = max_retained {
        ensure!(*retained <= limit, "Live scan memory limit exceeded");
    }
    Ok(())
}

fn read_chunk_skipping_eio(
    source: &impl Source,
    base: u64,
    buf: &mut [u8],
    progress: &Progress,
) -> Result<Vec<Range<usize>>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut pos = 0usize;
    while pos < buf.len() {
        progress.check()?;
        let at = base + pos as u64;
        let step = (buf.len() - pos).min(super::BLOCK);
        match source.chunk(&mut buf[pos..pos + step], at) {
            Ok(0) => anyhow::bail!(AccessError::Closed),
            Ok(n) => {
                if let Some(last) = ranges.last_mut()
                    && last.end == pos
                {
                    last.end = pos + n;
                } else {
                    ranges.push(pos..pos + n);
                }
                pos += n;
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) if matches!(e.raw_os_error(), Some(5 | 14)) => {
                let skip = (buf.len() - pos).min(4096 - (at as usize & 4095));
                pos += skip;
            }
            Err(e) => return Err(super::access::classify_at(e.into(), at)),
        }
    }
    Ok(ranges)
}

#[cfg(test)]
fn query_live(
    source: &impl Source,
    regions: &[Region],
    process: Option<Process>,
    request: Request,
    previous: Option<&Matches>,
    progress: &Progress,
) -> Result<Matches> {
    query_live_with_limits(
        source, regions, process, request, previous, progress, None, None,
    )
}

#[allow(clippy::too_many_arguments)]
fn query_live_with_limits(
    source: &impl Source,
    regions: &[Region],
    process: Option<Process>,
    request: Request,
    previous: Option<&Matches>,
    progress: &Progress,
    limit: Option<usize>,
    max_retained: Option<usize>,
) -> Result<Matches> {
    progress.check()?;
    let mut plan = prepare(&request, previous, process.as_ref())?;
    if let Some(cap) = limit {
        plan.limit = Some(plan.limit.map_or(cap, |existing| existing.min(cap)));
    }
    let range = request.range;
    let (spans, mapped) = plan
        .criteria
        .spans(&range, regions.iter().map(|r| (&r.span, r.flags)));
    if let Some(old) = previous {
        let matches = refine_live(
            source,
            &spans,
            process,
            range,
            &plan,
            &old.prior,
            progress,
            max_retained,
        )?;
        progress.finish_query()?;
        return Ok(matches);
    }
    ensure!(mapped, AccessError::Missing(range.start));
    progress.begin_query(spans.iter().map(|s| s.end - s.start).sum());
    let mut prior = Results::for_plan(&plan);
    let mut rows = Vec::new();
    let mut retained = 0usize;
    let overlap_bytes = plan.matcher.max_read_width().saturating_sub(1) as u64;
    let mut buf = vec![0u8; (WINDOW as usize) + (overlap_bytes as usize)];

    'scan: for span in spans {
        let mut chunk_start = span.start;
        while chunk_start < span.end {
            progress.check()?;
            let chunk_end = chunk_start.saturating_add(WINDOW).min(span.end);
            let read_end = chunk_end.saturating_add(overlap_bytes).min(span.end);
            let read_len = (read_end - chunk_start) as usize;
            let sub_ranges =
                read_chunk_skipping_eio(source, chunk_start, &mut buf[..read_len], progress)?;

            for sub in sub_ranges {
                let sub_base = chunk_start + sub.start as u64;
                let sub_data = &buf[sub];
                let emit_end = chunk_end.min(sub_base + sub_data.len() as u64);
                if sub_base >= emit_end {
                    continue;
                }
                match &plan.matcher {
                    CompiledQuery::Bytes(matcher) => {
                        let width = matcher.width;
                        if sub_data.len() < width {
                            continue;
                        }
                        if plan.criteria.stride == 1
                            && let Some((anchor_idx, anchor_byte)) = matcher.aob_anchor()
                        {
                            let max_start =
                                ((emit_end - sub_base) as usize).min(sub_data.len() - width + 1);
                            let mut off = 0usize;
                            let mut checks = 0usize;
                            while off < max_start {
                                checks += 1;
                                if checks.is_multiple_of(4096) {
                                    progress.check()?;
                                }
                                let haystack = &sub_data[off + anchor_idx..max_start + anchor_idx];
                                let Some(rel) = memchr::memchr(anchor_byte, haystack) else {
                                    break;
                                };
                                let cand = off + rel;
                                let slice = &sub_data[cand..cand + width];
                                if matcher.accepts(slice, &[]) {
                                    let value = matcher.format(slice);
                                    check_hit_cap(
                                        prior.addresses.len(),
                                        width,
                                        &mut retained,
                                        value.len(),
                                        false,
                                        max_retained,
                                    )?;
                                    let at = sub_base + cand as u64;
                                    prior.record(at, slice, None);
                                    rows.push(Match {
                                        address: at,
                                        bit: None,
                                        value,
                                    });
                                    if plan.limit.is_some_and(|n| rows.len() >= n) {
                                        break 'scan;
                                    }
                                }
                                off = cand + 1;
                            }
                        } else {
                            let mut at = plan.criteria.first_aligned(sub_base);
                            let mut iters = 0usize;
                            while at < emit_end
                                && (sub_base + sub_data.len() as u64 - at) >= width as u64
                            {
                                iters += 1;
                                if iters.is_multiple_of(65536) {
                                    progress.check()?;
                                }
                                let pos = (at - sub_base) as usize;
                                let slice = &sub_data[pos..pos + width];
                                if matcher.accepts(slice, &[]) {
                                    let value = matcher.format(slice);
                                    check_hit_cap(
                                        prior.addresses.len(),
                                        width,
                                        &mut retained,
                                        value.len(),
                                        false,
                                        max_retained,
                                    )?;
                                    prior.record(at, slice, None);
                                    rows.push(Match {
                                        address: at,
                                        bit: None,
                                        value,
                                    });
                                    if plan.limit.is_some_and(|n| rows.len() >= n) {
                                        break 'scan;
                                    }
                                }
                                if plan.criteria.stride >= emit_end - at {
                                    break;
                                }
                                at += plan.criteria.stride;
                            }
                        }
                    }
                    CompiledQuery::Bits(matcher) => {
                        let min_width = matcher.min_span() as u64;
                        let mut at = plan.criteria.first_aligned(sub_base);
                        let mut iters = 0usize;
                        while at < emit_end && (sub_base + sub_data.len() as u64 - at) >= min_width
                        {
                            iters += 1;
                            if iters.is_multiple_of(65536) {
                                progress.check()?;
                            }
                            let pos = (at - sub_base) as usize;
                            let tail = &sub_data[pos..];
                            for bit in 0..8u8 {
                                let Some(slice) = tail.get(..matcher.span(bit)) else {
                                    continue;
                                };
                                let value = matcher.extract(slice, bit);
                                if matcher.accepts(value, 0) {
                                    let formatted = matcher.format(value);
                                    check_hit_cap(
                                        prior.addresses.len(),
                                        8,
                                        &mut retained,
                                        formatted.len(),
                                        true,
                                        max_retained,
                                    )?;
                                    prior.record(at, &value.to_le_bytes(), Some(bit));
                                    rows.push(Match {
                                        address: at,
                                        bit: Some(bit),
                                        value: formatted,
                                    });
                                    if plan.limit.is_some_and(|n| rows.len() >= n) {
                                        break 'scan;
                                    }
                                }
                            }
                            if plan.criteria.stride >= emit_end - at {
                                break;
                            }
                            at += plan.criteria.stride;
                        }
                    }
                }
            }
            progress.done.fetch_add(chunk_end - chunk_start, Relaxed);
            chunk_start = chunk_end;
        }
    }

    progress.finish_query()?;
    Ok(Matches {
        criteria: plan.criteria,
        prior,
        process,
        range,
        rows,
    })
}

#[allow(clippy::too_many_arguments)]
fn refine_live(
    source: &impl Source,
    readable_spans: &[Range<u64>],
    process: Option<Process>,
    range: Range<u64>,
    plan: &QueryPlan,
    old: &Results,
    progress: &Progress,
    max_retained: Option<usize>,
) -> Result<Matches> {
    progress.begin_query(old.addresses.len() as u64);
    let mut prior = Results::for_plan(plan);
    let mut rows = Vec::new();
    let mut retained = 0usize;
    let mut buf = vec![0u8; 8192];
    let mut region = 0usize;
    let mut i = 0usize;

    match &plan.matcher {
        CompiledQuery::Bytes(matcher) => {
            let width = matcher.width;
            let old_samples = old.samples();
            'candidates: while i < old.addresses.len() {
                progress.check()?;
                let start = old.addresses[i];
                while region < readable_spans.len() && readable_spans[region].end <= start {
                    region += 1;
                }
                if region == readable_spans.len()
                    || !readable_spans[region].contains(&start)
                    || width as u64 > readable_spans[region].end - start
                {
                    i += 1;
                    progress.done.store(i as u64, Relaxed);
                    continue;
                }
                let page_end = (start | 4095).saturating_add(1);
                let batch_end = readable_spans[region].end.min(page_end);
                let mut j = i + 1;
                if start + width as u64 <= batch_end {
                    while j < old.addresses.len()
                        && old.addresses[j] <= batch_end.saturating_sub(width as u64)
                    {
                        j += 1;
                    }
                }
                let read_len = (old.addresses[j - 1] + width as u64 - start) as usize;
                match source.fill(&mut buf[..read_len], start) {
                    Ok(()) => {
                        for k in i..j {
                            let at = old.addresses[k];
                            let pos = (at - start) as usize;
                            let data = &buf[pos..pos + width];
                            let prev = &old_samples[k * width..(k + 1) * width];
                            if matcher.accepts(data, prev) {
                                let value = matcher.format(data);
                                check_hit_cap(
                                    prior.addresses.len(),
                                    width,
                                    &mut retained,
                                    value.len(),
                                    false,
                                    max_retained,
                                )?;
                                prior.record(at, data, None);
                                rows.push(Match {
                                    address: at,
                                    bit: None,
                                    value,
                                });
                                if plan.limit.is_some_and(|n| rows.len() >= n) {
                                    break 'candidates;
                                }
                            }
                        }
                    }
                    Err(e) if matches!(e.raw_os_error(), Some(5 | 14)) => {}
                    Err(e) => return Err(super::access::classify_at(e.into(), start)),
                }
                i = j;
                progress.done.store(i as u64, Relaxed);
            }
        }
        CompiledQuery::Bits(matcher) => {
            let layout = old.fields().context("Expected binary results")?;
            let old_samples = old.samples();
            'candidates: while i < old.addresses.len() {
                progress.check()?;
                let start = old.addresses[i];
                let need_i = matcher.span(layout.starts[i]) as u64;
                while region < readable_spans.len() && readable_spans[region].end <= start {
                    region += 1;
                }
                if region == readable_spans.len()
                    || !readable_spans[region].contains(&start)
                    || need_i > readable_spans[region].end - start
                {
                    i += 1;
                    progress.done.store(i as u64, Relaxed);
                    continue;
                }
                let page_end = (start | 4095).saturating_add(1);
                let batch_end = readable_spans[region].end.min(page_end);
                let mut max_end = start + need_i;
                let mut j = i + 1;
                if max_end <= batch_end {
                    while j < old.addresses.len() {
                        let need_j = matcher.span(layout.starts[j]) as u64;
                        let end_j = old.addresses[j].saturating_add(need_j);
                        if end_j > batch_end {
                            break;
                        }
                        max_end = max_end.max(end_j);
                        j += 1;
                    }
                }
                let read_len = (max_end - start) as usize;
                match source.fill(&mut buf[..read_len], start) {
                    Ok(()) => {
                        for k in i..j {
                            let at = old.addresses[k];
                            let bit = layout.starts[k];
                            let span = matcher.span(bit);
                            let pos = (at - start) as usize;
                            let now = matcher.extract(&buf[pos..pos + span], bit);
                            let prev = u64::from_le_bytes(
                                old_samples[k * 8..(k + 1) * 8].try_into().unwrap(),
                            );
                            if matcher.accepts(now, prev) {
                                let formatted = matcher.format(now);
                                check_hit_cap(
                                    prior.addresses.len(),
                                    8,
                                    &mut retained,
                                    formatted.len(),
                                    true,
                                    max_retained,
                                )?;
                                prior.record(at, &now.to_le_bytes(), Some(bit));
                                rows.push(Match {
                                    address: at,
                                    bit: Some(bit),
                                    value: formatted,
                                });
                                if plan.limit.is_some_and(|n| rows.len() >= n) {
                                    break 'candidates;
                                }
                            }
                        }
                    }
                    Err(e) if matches!(e.raw_os_error(), Some(5 | 14)) => {}
                    Err(e) => return Err(super::access::classify_at(e.into(), start)),
                }
                i = j;
                progress.done.store(i as u64, Relaxed);
            }
        }
    }

    Ok(Matches {
        criteria: plan.criteria,
        prior,
        process,
        range,
        rows,
    })
}

impl Session {
    fn query_with_limits(
        &self,
        request: Request,
        previous: Option<&Matches>,
        progress: &Progress,
        limit: Option<usize>,
        max_retained: Option<usize>,
    ) -> Result<Matches> {
        progress.check()?;
        self.process.check()?;
        let maps = self.process.maps()?;
        let regions: Vec<Region> = super::readable(&maps).collect();
        let matches = query_live_with_limits(
            &self.memory,
            &regions,
            Some(self.process.clone()),
            request,
            previous,
            progress,
            limit,
            max_retained,
        )?;
        self.process.check()?;
        Ok(matches)
    }

    pub fn query(
        &self,
        request: Request,
        previous: Option<&Matches>,
        progress: &Progress,
    ) -> Result<Matches> {
        self.query_with_limits(request, previous, progress, None, None)
    }

    pub(crate) fn query_capped(
        &self,
        request: Request,
        previous: Option<&Matches>,
        progress: &Progress,
        max_retained: usize,
    ) -> Result<Matches> {
        self.query_with_limits(request, previous, progress, None, Some(max_retained))
    }

    pub fn aob_scan(
        &self,
        pattern: &str,
        range: Range<u64>,
        protection: &str,
        progress: &Progress,
    ) -> Result<Matches> {
        let request = Request {
            option: 1,
            vartype: 8,
            low: pattern.to_owned(),
            range,
            flags: protection.to_owned(),
            ..Default::default()
        };
        self.query(request, None, progress)
    }

    pub(crate) fn aob_scan_limited(
        &self,
        pattern: &str,
        range: Range<u64>,
        protection: &str,
        limit: Option<usize>,
        progress: &Progress,
    ) -> Result<Matches> {
        let request = Request {
            option: 1,
            vartype: 8,
            low: pattern.to_owned(),
            range,
            flags: protection.to_owned(),
            ..Default::default()
        };
        self.query_with_limits(request, None, progress, limit, None)
    }

    pub fn aob_scan_first(
        &self,
        pattern: &str,
        range: Range<u64>,
        protection: &str,
        progress: &Progress,
    ) -> Result<Option<u64>> {
        let hits = self.aob_scan_limited(pattern, range, protection, Some(1), progress)?;
        Ok(hits.rows.first().map(|row| row.address))
    }

    pub fn aob_scan_module_first(
        &self,
        module: &str,
        pattern: &str,
        protection: &str,
        progress: &Progress,
    ) -> Result<Option<u64>> {
        let info = self.module(module)?;
        let end = info
            .base
            .checked_add(info.size)
            .context("Module address range overflow")?;
        self.aob_scan_first(pattern, info.base..end, protection, progress)
    }

    pub fn aob_scan_unique(
        &self,
        pattern: &str,
        range: Range<u64>,
        protection: &str,
        progress: &Progress,
    ) -> Result<Option<u64>> {
        let hits = self.aob_scan_limited(pattern, range, protection, Some(2), progress)?;
        Ok((hits.rows.len() == 1).then(|| hits.rows[0].address))
    }

    pub(crate) fn aob_scan_unique_request(
        &self,
        request: Request,
        progress: &Progress,
    ) -> Result<Option<u64>> {
        let hits = self.query_with_limits(request, None, progress, Some(2), None)?;
        Ok((hits.rows.len() == 1).then(|| hits.rows[0].address))
    }

    pub fn aob_scan_module(
        &self,
        module: &str,
        pattern: &str,
        protection: &str,
        progress: &Progress,
    ) -> Result<Matches> {
        let info = self.module(module)?;
        let end = info
            .base
            .checked_add(info.size)
            .context("Module address range overflow")?;
        self.aob_scan(pattern, info.base..end, protection, progress)
    }

    pub(crate) fn aob_scan_module_capped(
        &self,
        module: &str,
        pattern: &str,
        protection: &str,
        progress: &Progress,
        max_retained: usize,
    ) -> Result<Matches> {
        let info = self.module(module)?;
        let end = info
            .base
            .checked_add(info.size)
            .context("Module address range overflow")?;
        let request = Request {
            option: 1,
            vartype: 8,
            low: pattern.to_owned(),
            range: info.base..end,
            flags: protection.to_owned(),
            ..Default::default()
        };
        self.query_capped(request, None, progress, max_retained)
    }

    pub fn aob_scan_module_unique(
        &self,
        module: &str,
        pattern: &str,
        protection: &str,
        progress: &Progress,
    ) -> Result<Option<u64>> {
        let info = self.module(module)?;
        let end = info
            .base
            .checked_add(info.size)
            .context("Module address range overflow")?;
        self.aob_scan_unique(pattern, info.base..end, protection, progress)
    }
}

impl Matches {
    /// An attached result retains its scanned layout even if the form has
    /// since changed. Arrays and bit fields may still be opened as bytes.
    pub fn live_address(&self, index: usize) -> Option<crate::Address> {
        self.process.as_ref()?;
        let location = self.rows.get(index)?.address;
        let kind = self.prior.kind.unwrap_or(super::Kind::U8);
        let bytes = if self.prior.kind.is_some() {
            self.prior.width
        } else {
            1
        };
        (location != 0).then_some(crate::Address {
            location,
            kind,
            bytes,
        })
    }

    /// What to add to the table for a result: its address, or the picked
    /// values of a group.
    pub fn live_addresses(&self, index: usize) -> Vec<crate::Address> {
        let Some(address) = self.live_address(index) else {
            return Vec::new();
        };
        let Some(group) = &self.prior.group else {
            return vec![address];
        };
        let width = self.prior.width;
        let data = &self.prior.samples()[index * width..(index + 1) * width];
        group
            .picked(data)
            .into_iter()
            .map(|(offset, kind, bytes)| crate::Address {
                location: address.location + offset as u64,
                kind,
                bytes,
            })
            .collect()
    }

    pub(crate) fn len(&self) -> usize {
        self.prior.addresses.len()
    }

    pub(crate) fn first(&self) -> Option<u64> {
        self.prior.addresses.first().copied()
    }

    pub(crate) fn address_hex(&self, index: usize) -> Result<String> {
        let at = self
            .prior
            .addresses
            .get(index)
            .context("FoundList index out of range")?;
        Ok(format!("{at:08X}"))
    }

    pub(crate) fn bit(&self, index: usize) -> Result<Option<u8>> {
        self.prior.bit(index)
    }

    pub(crate) fn text(&self) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        for at in &self.prior.addresses {
            writeln!(s, "{at:08X}").unwrap();
        }
        s
    }

    pub(crate) fn value_live(&self, session: &Session, index: usize) -> Result<String> {
        self.prior
            .value_with(index, |at, count| session.read_bytes(at, count))
    }

    pub(crate) fn retained_bytes(&self) -> usize {
        let prior_bytes = self.prior.addresses.capacity() * std::mem::size_of::<u64>()
            + self.prior.samples().len()
            + self.prior.fields().map_or(0, |f| f.starts.capacity());
        let rows_bytes = self.rows.capacity() * std::mem::size_of::<Match>()
            + self.rows.iter().map(|r| r.value.capacity()).sum::<usize>();
        prior_bytes + rows_bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    struct SparseSource {
        pages: std::collections::BTreeMap<u64, Vec<u8>>,
        eio_pages: std::collections::BTreeSet<u64>,
    }

    impl Source for SparseSource {
        fn chunk(&self, out: &mut [u8], at: u64) -> io::Result<usize> {
            let page = at & !4095;
            if self.eio_pages.contains(&page) {
                return Err(io::Error::from_raw_os_error(5));
            }
            let off = (at - page) as usize;
            let len = out.len().min(4096 - off);
            if let Some(data) = self.pages.get(&page) {
                out[..len].copy_from_slice(&data[off..off + len]);
            } else {
                out[..len].fill(0);
            }
            Ok(len)
        }
    }

    fn region(span: Range<u64>, flags: u8) -> Region {
        Region {
            span,
            permissions: if flags & 1 != 0 {
                "r-xp".into()
            } else if flags & 2 != 0 {
                "rw-p".into()
            } else {
                "r--p".into()
            },
            name: String::new(),
            flags,
            kind: 0x20000,
        }
    }

    #[test]
    fn current_protection_must_cover_the_whole_candidate_on_both_sources() {
        let before = MemoryImage::captured(0x1000..0x1008, vec![0; 8], 2, 0x20000);
        let mut after = before.clone();
        after.regions = vec![(0x1000..0x1004, 2, 0x20000), (0x1004..0x1008, 1, 0x20000)];
        let old_regions = [region(0x1000..0x1008, 2)];
        let new_regions = [region(0x1000..0x1004, 2), region(0x1004..0x1008, 1)];
        let p = Progress::default();
        for (vartype, low, expected) in [(0, "0", 4), (8, "00 00", 3), (9, "00000000", 25)] {
            for flags in ["+W", "-X"] {
                let first = Request {
                    range: 0x1000..0x1008,
                    option: 1,
                    vartype,
                    low: low.into(),
                    flags: flags.into(),
                    ..Default::default()
                };
                let image = before.query(first.clone(), None, &p).unwrap();
                let live =
                    query_live(&before, &old_regions, None, first.clone(), None, &p).unwrap();
                assert_eq!(live.rows, image.rows);
                let next = Request {
                    option: 10,
                    ..first.clone()
                };
                let image_next = after.query(next.clone(), Some(&image), &p).unwrap();
                let live_next =
                    query_live(&after, &new_regions, None, next.clone(), Some(&live), &p).unwrap();
                assert_eq!(live_next.rows.len(), expected);
                assert_eq!(live_next.rows, image_next.rows);
                assert_eq!(live_next.rows, after.query(first, None, &p).unwrap().rows);

                let none = MemoryImage::captured(0x1000..0x1008, vec![0; 8], 1, 0x20000);
                assert!(
                    none.query(next.clone(), Some(&image), &p)
                        .unwrap()
                        .rows
                        .is_empty()
                );
                let empty = query_live(
                    &none,
                    &[region(0x1000..0x1008, 1)],
                    None,
                    next,
                    Some(&live),
                    &p,
                )
                .unwrap();
                assert!(empty.rows.is_empty());
                assert_eq!(p.fraction(), 1.);
            }
        }
    }

    #[test]
    fn refinement_validates_normalized_criteria_and_keeps_the_baseline() {
        let img = MemoryImage::captured(0x1000..0x1008, vec![0; 8], 2, 0x20000);
        let regs = [region(0x1000..0x1008, 2)];
        let first = Request {
            range: 0x1000..0x1008,
            option: 1,
            low: "0".into(),
            flags: "+W-X".into(),
            mode: 1,
            param: "2".into(),
            ..Default::default()
        };
        let p = Progress::default();
        let image = img.query(first.clone(), None, &p).unwrap();
        let live = query_live(&img, &regs, None, first.clone(), None, &p).unwrap();
        for (flags, param) in [("+Z", "2"), ("+X", "2"), ("+W-X", "4"), ("+W-X", "GG")] {
            let req = Request {
                option: 10,
                flags: flags.into(),
                param: param.into(),
                ..first.clone()
            };
            assert!(img.query(req.clone(), Some(&image), &p).is_err());
            assert!(query_live(&img, &regs, None, req, Some(&live), &p).is_err());
        }
        let same = Request {
            option: 10,
            flags: "-x+w*C".into(),
            param: "02".into(),
            ..first
        };
        assert_eq!(
            img.query(same.clone(), Some(&image), &p).unwrap().rows,
            image.rows
        );
        assert_eq!(
            query_live(&img, &regs, None, same, Some(&live), &p)
                .unwrap()
                .rows,
            live.rows
        );
    }

    #[test]
    fn first_only_finishes_progress_and_checks_cancellation_after_the_read() {
        struct CancelOnRead<'a>(&'a Progress);
        impl Source for CancelOnRead<'_> {
            fn chunk(&self, out: &mut [u8], _: u64) -> io::Result<usize> {
                out.fill(0);
                self.0.cancel();
                Ok(out.len())
            }
        }
        let img = MemoryImage::captured(0x1000..0x1008, vec![0; 8], 2, 0x20000);
        let regs = [region(0x1000..0x1008, 2)];
        for (vartype, low) in [(0, "0"), (8, "00"), (9, "00000000")] {
            let first = Request {
                range: 0x1000..0x1008,
                option: 1,
                vartype,
                low: low.into(),
                first_only: true,
                ..Default::default()
            };
            let p = Progress::default();
            let live = query_live(&img, &regs, None, first.clone(), None, &p).unwrap();
            assert_eq!(live.rows.len(), 1);
            assert_eq!(p.fraction(), 1.);
            let offline = Progress::default();
            let old = img.query(first.clone(), None, &offline).unwrap();
            assert_eq!(offline.fraction(), 1.);
            let next = Request {
                option: 10,
                ..first
            };
            let offline = Progress::default();
            assert_eq!(
                img.query(next.clone(), Some(&old), &offline).unwrap().rows,
                live.rows
            );
            assert_eq!(offline.fraction(), 1.);
            let result = query_live(&CancelOnRead(&p), &regs, None, next, Some(&live), &p);
            let err = result.err().expect("cancelled during refinement");
            assert_eq!(
                err.downcast_ref::<AccessError>(),
                Some(&AccessError::Cancelled)
            );
        }
    }

    #[test]
    fn unaligned_64_bit_field_crossing_a_window_is_emitted_once() {
        let base = 0x10000;
        let boundary = base + WINDOW;
        let mut left = vec![0; 4096];
        let mut right = vec![0; 4096];
        left[4095] = 128;
        right[..7].fill(255);
        right[7] = 127;
        let src = SparseSource {
            pages: [(boundary - 4096, left), (boundary, right)].into(),
            eio_pages: Default::default(),
        };
        let regs = [
            region(base..boundary, 2),
            region(boundary..boundary + 4096, 1),
        ];
        let req = Request {
            range: base..boundary + 4096,
            option: 1,
            vartype: 9,
            low: "1".repeat(64),
            ..Default::default()
        };
        let p = Progress::default();
        let hits = query_live(&src, &regs, None, req.clone(), None, &p).unwrap();
        assert_eq!(hits.rows.len(), 1);
        assert_eq!(
            (hits.rows[0].address, hits.rows[0].bit),
            (boundary - 1, Some(7))
        );
        let same = query_live(
            &src,
            &regs,
            None,
            Request { option: 10, ..req },
            Some(&hits),
            &p,
        )
        .unwrap();
        assert_eq!(same.rows, hits.rows);
    }

    #[test]
    fn streaming_query_finds_chunk_boundary_pattern_once_and_skips_eio_pages() {
        let base = 0x10000u64;
        let boundary = base + WINDOW;
        let pat = [0xDE, 0xAD, 0xBE, 0xEF, 0x12, 0x34, 0x56, 0x78];

        let mut pages = std::collections::BTreeMap::new();
        // Place pattern straddling the 4 MiB boundary (boundary - 3 .. boundary + 5).
        let mut p_before = vec![0u8; 4096];
        p_before[4093..4096].copy_from_slice(&pat[0..3]);
        pages.insert(boundary - 4096, p_before);
        let mut p_after = vec![0u8; 4096];
        p_after[0..5].copy_from_slice(&pat[3..8]);
        pages.insert(boundary, p_after);
        // Place a second hit in a disjoint region after an EIO page.
        let second_region = 0x90_0000u64;
        let mut p_second = vec![0u8; 4096];
        p_second[0x20..0x28].copy_from_slice(&pat);
        pages.insert(second_region + 4096, p_second);

        let mut eio_pages = std::collections::BTreeSet::new();
        eio_pages.insert(base + 4096); // unreadable guard page in first region
        eio_pages.insert(second_region); // unreadable first page in second region

        let src = SparseSource { pages, eio_pages };
        let regions = vec![
            region(base..base + 6 * 1024 * 1024, 2),
            region(second_region..second_region + 8192, 1),
        ];
        let progress = Progress::default();
        let req = Request {
            option: 1,
            vartype: 8,
            low: "DE A? ?? EF 12 34 56 78".into(),
            range: base..second_region + 8192,
            ..Default::default()
        };
        let found = query_live(&src, &regions, None, req, None, &progress).unwrap();
        assert_eq!(
            found.rows.iter().map(|r| r.address).collect::<Vec<_>>(),
            vec![boundary - 3, second_region + 4096 + 0x20]
        );
        assert_eq!(progress.fraction(), 1.0);

        // Protection filter +X finds only the hit in the executable second region.
        let exec_req = Request {
            option: 1,
            vartype: 8,
            low: "DE AD BE EF 12 34 56 78".into(),
            range: base..second_region + 8192,
            flags: "+X".into(),
            ..Default::default()
        };
        let exec_found =
            query_live(&src, &regions, None, exec_req, None, &Progress::default()).unwrap();
        assert_eq!(exec_found.rows.len(), 1);
        assert_eq!(exec_found.rows[0].address, second_region + 4096 + 0x20);
    }

    #[test]
    fn refinement_reads_only_candidates_and_skips_unmapped_or_eio_hits() {
        let mut pages = std::collections::BTreeMap::new();
        let mut p1 = vec![0u8; 4096];
        p1[0..4].copy_from_slice(&40u32.to_le_bytes());
        p1[8..12].copy_from_slice(&40u32.to_le_bytes());
        pages.insert(0x1000, p1);
        let mut p2 = vec![0u8; 4096];
        p2[0..4].copy_from_slice(&40u32.to_le_bytes());
        pages.insert(0x4000, p2);

        let mut src = SparseSource {
            pages,
            eio_pages: Default::default(),
        };
        let regions = vec![region(0x1000..0x2000, 2), region(0x4000..0x5000, 2)];
        let req = Request {
            option: 1,
            vartype: 2,
            low: "40".into(),
            range: 0x1000..0x5000,
            ..Default::default()
        };
        let initial = query_live(
            &src,
            &regions,
            None,
            req.clone(),
            None,
            &Progress::default(),
        )
        .unwrap();
        assert_eq!(
            initial.rows.iter().map(|r| r.address).collect::<Vec<_>>(),
            vec![0x1000, 0x1008, 0x4000]
        );

        // Increase 0x1000 to 45, keep 0x1008 at 40, and turn 0x4000 into EIO.
        src.pages.get_mut(&0x1000).unwrap()[0..4].copy_from_slice(&45u32.to_le_bytes());
        src.eio_pages.insert(0x4000);
        let inc = query_live(
            &src,
            &regions,
            None,
            Request {
                option: 5,
                ..req.clone()
            },
            Some(&initial),
            &Progress::default(),
        )
        .unwrap();
        assert_eq!(inc.rows.len(), 1);
        assert_eq!(inc.rows[0].address, 0x1000);
        assert_eq!(inc.rows[0].value, "45");

        let same = query_live(
            &src,
            &regions,
            None,
            Request { option: 10, ..req },
            Some(&initial),
            &Progress::default(),
        )
        .unwrap();
        assert_eq!(same.rows.len(), 1);
        assert_eq!(same.rows[0].address, 0x1008);
    }

    #[test]
    fn unique_limit_stops_after_two_matches_and_live_budget_caps_retained_memory() {
        let img = MemoryImage::captured(0x1000..0x6000, vec![0xAA; 0x5000], 2, 0x20000);
        let regs = [region(0x1000..0x6000, 2)];
        let p = Progress::default();
        // >16,384 identical matches return None cleanly via aob_scan_unique.
        assert_eq!(
            img.aob_scan_unique("AA", 0x1000..0x6000, "", &p).unwrap(),
            None
        );
        let req = Request {
            option: 1,
            vartype: 8,
            low: "AA".into(),
            range: 0x1000..0x6000,
            ..Default::default()
        };
        let limited =
            query_live_with_limits(&img, &regs, None, req.clone(), None, &p, Some(2), None)
                .unwrap();
        assert_eq!(limited.rows.len(), 2);

        // max_retained aborts cleanly when hit storage would exceed the cap.
        let capped = query_live_with_limits(&img, &regs, None, req, None, &p, None, Some(1024));
        assert!(
            format!("{:#}", capped.err().expect("expected cap")).contains("Live scan memory limit"),
        );

        let mut budget = LiveBudget::default();
        for _ in 0..MAX_LIVE_SCANS {
            budget.charge_run().unwrap();
        }
        assert!(budget.charge_run().is_err());
        budget.charge_retained(MAX_LIVE_RETAINED_BYTES).unwrap();
        assert_eq!(budget.remaining_bytes(), 0);
        assert!(budget.charge_retained(1).is_err());
    }
}
