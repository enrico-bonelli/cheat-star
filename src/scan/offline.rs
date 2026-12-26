//! Bounded searches within a sparse MemoryImage. No process access.
mod binary;
mod floating;
mod group;
use super::{Filter, Kind, MemoryImage, Progress};
use anyhow::{Context, Result, bail, ensure};
use binary::Fields;
use std::{ops::Range, sync::Arc};

const MAX_HITS: usize = 16_384;
const MAX_PATTERN: usize = 4096;
/// Scan type of a group scan, as in CE.
pub const GROUP: u8 = 14;

fn flag(byte: u8) -> Result<u8> {
    match byte.to_ascii_uppercase() {
        b'X' => Ok(1),
        b'W' => Ok(2),
        b'C' => Ok(4),
        _ => bail!("Expected X, W or C protection flag"),
    }
}

pub(super) fn protection(text: &str) -> Result<u8> {
    let mut mask = 0;
    for byte in text.bytes() {
        let bit = flag(byte)?;
        ensure!(mask & bit == 0, "Duplicate protection flag");
        mask |= bit;
    }
    Ok(mask)
}

pub(super) fn permissions(input: &str) -> Result<(u8, u8)> {
    let (pairs, tail) = input.as_bytes().as_chunks::<2>();
    ensure!(tail.is_empty(), "Incomplete scan protection");
    let (mut required, mut excluded) = (0, 0);
    for &[sign, letter] in pairs {
        let bit = flag(letter)?;
        match sign {
            b'+' => required |= bit,
            b'-' => excluded |= bit,
            b'*' => {}
            _ => bail!("Expected +, - or * before protection flag"),
        }
    }
    ensure!(required & excluded == 0, "Conflicting scan protection");
    Ok((required, excluded))
}

// Return the first eligible address and the stride between candidates.
// A full 16-digit suffix identifies at most one address in the image.
pub(super) fn alignment(mode: u8, param: &str) -> Result<(u64, u64)> {
    if mode == 0 {
        return Ok((1, 0));
    }
    let digits = param.trim();
    ensure!(
        (1..=16).contains(&digits.len()) && digits.bytes().all(|c| c.is_ascii_hexdigit()),
        "Expected hexadecimal alignment"
    );
    let value = u64::from_str_radix(digits, 16)?;
    match mode {
        1 if value > 0 => Ok((value, 0)),
        2 => Ok((
            1u64.checked_shl(4 * digits.len() as u32)
                .unwrap_or(u64::MAX),
            value,
        )),
        _ => bail!("Invalid scan alignment"),
    }
}

fn nibble(c: u8) -> Result<(u8, u8)> {
    match c {
        b'?' | b'*' => Ok((0, 0)),
        _ => Ok((
            (c as char).to_digit(16).context("Invalid byte pattern")? as u8,
            15,
        )),
    }
}

pub(crate) fn pattern(text: &str) -> Result<Vec<(u8, u8)>> {
    let mut bytes = vec![];
    for token in text.split_ascii_whitespace() {
        let raw = token.as_bytes();
        if matches!(raw, b"?" | b"*") {
            bytes.push((0, 0))
        } else {
            let (pairs, tail) = raw.as_chunks::<2>();
            ensure!(
                tail.is_empty(),
                "Expected pairs of hexadecimal digits or wildcards"
            );
            for &[a, b] in pairs {
                let (x, m) = nibble(a)?;
                let (y, n) = nibble(b)?;
                bytes.push(((x << 4) | y, (m << 4) | n));
            }
        }
        ensure!(
            bytes.len() <= MAX_PATTERN,
            "Byte pattern exceeds 4096 bytes"
        );
    }
    ensure!(!bytes.is_empty(), "Empty byte pattern");
    Ok(bytes)
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Request {
    pub option: u8,
    pub rounding: u8,
    pub decimal: bool,
    pub vartype: u8,
    pub low: String,
    pub high: String,
    pub range: Range<u64>,
    pub flags: String,
    pub mode: u8,
    pub param: String,
    pub hex: bool,
    pub wide: bool,
    pub case_sensitive: bool,
    pub first_only: bool,
}

enum Test {
    Masked(Vec<(u8, u8)>),
    Text(Vec<u8>, bool),
    Numeric(Kind, Filter),
    Float(floating::FloatTest),
    Delta(u64, bool),
    Compare(u64, bool),
    Any,
    Changed(bool),
    Group(Arc<group::Group>),
}

impl Request {
    fn predicate(&self, previous: Option<&Results>) -> Result<(Option<Kind>, usize, Test)> {
        let kind = match self.vartype {
            0 => Some(Kind::U8),
            1 => Some(Kind::U16),
            2 => Some(Kind::U32),
            3 => Some(Kind::U64),
            4 => Some(Kind::F32),
            5 => Some(Kind::F64),
            6 if !self.wide => Some(Kind::Utf8),
            6 | 7 => Some(Kind::Utf16),
            8 | GROUP => None,
            _ => bail!("Unsupported offline scan type"),
        };
        if let Some(old) = previous {
            ensure!(
                kind == old.kind
                    && old.fields.is_none()
                    && old.group.is_some() == (self.vartype == GROUP),
                "Scan type changed"
            );
        }
        if self.vartype == GROUP {
            ensure!(self.option == 1, "Expected exact group scan");
            let group = group::Group::parse(&self.low)?;
            return Ok((None, group.block, Test::Group(Arc::new(group))));
        }
        if let Some(k @ (Kind::F32 | Kind::F64)) = kind {
            return Ok((
                kind,
                k.width(),
                Test::Float(floating::FloatTest::compile(self, k, previous.is_some())?),
            ));
        }
        if let Some(old) = previous
            && matches!(self.option, 9 | 10)
        {
            return Ok((kind, old.width, Test::Changed(self.option == 9)));
        }
        let Some(k) = kind else {
            ensure!(self.option == 1, "Expected exact byte array scan");
            let bytes = pattern(&self.low)?;
            return Ok((None, bytes.len(), Test::Masked(bytes)));
        };
        if k.text() {
            ensure!(self.option == 1, "Expected exact text scan");
            let Filter::Exact(data) = Filter::exact(k, &self.low)? else {
                unreachable!()
            };
            return Ok((
                kind,
                data.data.len(),
                Test::Text(data.data, self.case_sensitive),
            ));
        }
        let max = u64::MAX >> (64 - 8 * k.width());
        let number = |text: &str| -> Result<u64> {
            let raw = text.trim();
            let value = if self.hex {
                u64::from_str_radix(
                    raw.strip_prefix("0x")
                        .or_else(|| raw.strip_prefix("0X"))
                        .unwrap_or(raw),
                    16,
                )?
            } else {
                raw.parse()?
            };
            ensure!(value <= max, "Value exceeds scan width");
            Ok(value)
        };
        let filter = match self.option {
            0 if previous.is_none() => return Ok((kind, k.width(), Test::Any)),
            1 => Filter::exact(k, &number(&self.low)?.to_string())?,
            2 => Filter::between(
                k,
                &number(&self.low)?.to_string(),
                &number(&self.high)?.to_string(),
            )?,
            3 | 4 => {
                let n = number(&self.low)?;
                return Ok((kind, k.width(), Test::Compare(n, self.option == 3)));
            }
            6 | 8 if previous.is_some() => {
                return Ok((
                    kind,
                    k.width(),
                    Test::Delta(number(&self.low)?, self.option == 6),
                ));
            }
            5 if previous.is_some() => Filter::Increased,
            7 if previous.is_some() => Filter::Decreased,
            _ => bail!("Unsupported offline scan option"),
        };
        Ok((kind, k.width(), Test::Numeric(k, filter)))
    }
}

pub(super) struct ByteMatcher {
    pub(super) kind: Option<Kind>,
    pub(super) width: usize,
    test: Test,
}

impl ByteMatcher {
    fn group(&self) -> Option<&Arc<group::Group>> {
        match &self.test {
            Test::Group(group) => Some(group),
            _ => None,
        }
    }

    pub(super) fn format(&self, data: &[u8]) -> String {
        match self.group() {
            Some(group) => group.format(data),
            None => format_bytes(self.kind, data),
        }
    }

    pub(super) fn accepts(&self, data: &[u8], old: &[u8]) -> bool {
        self.evaluate(data, old).0
    }

    // Offline scans charge the actual prefix compared. Live scans use the
    // same predicate and discard the cost.
    fn evaluate(&self, data: &[u8], old: &[u8]) -> (bool, usize) {
        let mut inspected = 0;
        let found = match &self.test {
            Test::Masked(p) => data.iter().zip(p).all(|(&b, &(value, mask))| {
                inspected += 1;
                b & mask == value
            }),
            Test::Text(text, case) => {
                let unit = if self.kind == Some(Kind::Utf16) { 2 } else { 1 };
                data.chunks_exact(unit)
                    .zip(text.chunks_exact(unit))
                    .all(|(a, b)| {
                        inspected += unit;
                        a == b
                            || (!*case
                                && (unit == 1 || (a[1] == 0 && b[1] == 0))
                                && a[0].eq_ignore_ascii_case(&b[0]))
                    })
            }
            Test::Float(f) => f.accepts(data, old),
            Test::Delta(n, up) => {
                let read = |b: &[u8]| {
                    let mut raw = [0; 8];
                    raw[..self.width].copy_from_slice(b);
                    u64::from_le_bytes(raw)
                };
                let (now, before) = (read(data), read(old));
                if *up {
                    now.checked_sub(before) == Some(*n)
                } else {
                    before.checked_sub(now) == Some(*n)
                }
            }
            Test::Numeric(k, f) => f.accepts(*k, old, data),
            Test::Compare(n, greater) => {
                let mut raw = [0; 8];
                raw[..self.width].copy_from_slice(data);
                let value = u64::from_le_bytes(raw);
                if *greater { value > *n } else { value < *n }
            }
            Test::Any => true,
            Test::Group(group) => {
                let (found, cost) = group.evaluate(data);
                inspected = cost;
                found
            }
            Test::Changed(changed) => (data != old) == *changed,
        };
        (found, 1 + inspected)
    }

    pub(super) fn aob_anchor(&self) -> Option<(usize, u8)> {
        let Test::Masked(p) = &self.test else {
            return None;
        };
        p.iter()
            .enumerate()
            .find(|&(_, &(v, m))| m == 0xFF && v != 0)
            .or_else(|| p.iter().enumerate().find(|&(_, &(_, m))| m == 0xFF))
            .map(|(i, &(v, _))| (i, v))
    }
}

pub(super) enum CompiledQuery {
    Bytes(ByteMatcher),
    Bits(binary::BitMatcher),
}

impl CompiledQuery {
    pub(super) fn max_read_width(&self) -> usize {
        match self {
            Self::Bytes(m) => m.width,
            Self::Bits(m) => m.max_span(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Criteria {
    required: u8,
    excluded: u8,
    pub(super) stride: u64,
    suffix: u64,
}

impl Criteria {
    pub(super) fn first_aligned(self, start: u64) -> u64 {
        let stride = u128::from(self.stride);
        let offset = (u128::from(self.suffix) + stride - u128::from(start) % stride) % stride;
        start.saturating_add(offset as u64)
    }

    // Join only adjacent eligible spans. Every byte of a candidate must
    // remain in one such span, including on subsequent scans.
    pub(super) fn spans<'a>(
        self,
        range: &Range<u64>,
        regions: impl Iterator<Item = (&'a Range<u64>, u8)>,
    ) -> (Vec<Range<u64>>, bool) {
        let mut spans: Vec<Range<u64>> = Vec::new();
        let mut mapped = false;
        for (span, flags) in regions {
            let overlap = span.start.max(range.start)..span.end.min(range.end);
            if overlap.is_empty() {
                continue;
            }
            mapped = true;
            if flags & self.required != self.required || flags & self.excluded != 0 {
                continue;
            }
            if let Some(last) = spans.last_mut()
                && last.end == overlap.start
            {
                last.end = overlap.end;
            } else {
                spans.push(overlap);
            }
        }
        (spans, mapped)
    }
}

pub(super) struct QueryPlan {
    pub(super) criteria: Criteria,
    pub(super) limit: Option<usize>,
    pub(super) matcher: CompiledQuery,
}

impl QueryPlan {
    pub(super) fn compile(request: &Request, previous: Option<&Results>) -> Result<Self> {
        ensure!(
            request.range.start <= request.range.end,
            "Reversed scan range"
        );
        let (required, excluded) = permissions(&request.flags)?;
        let (mut stride, mut suffix) = alignment(request.mode, &request.param)?;
        let matcher = if request.vartype == 9 {
            CompiledQuery::Bits(binary::BitMatcher::compile(request, previous)?)
        } else {
            let (kind, width, test) = request.predicate(previous)?;
            if let Some(old) = previous {
                ensure!(width == old.width, "Scan width changed");
            }
            if let Test::Group(group) = &test {
                // The command brings its own alignment.
                (stride, suffix) = (group.stride, 0);
            }
            CompiledQuery::Bytes(ByteMatcher { kind, width, test })
        };
        Ok(Self {
            criteria: Criteria {
                required,
                excluded,
                stride,
                suffix,
            },
            limit: request.first_only.then_some(1),
            matcher,
        })
    }
}

pub(super) fn format_bytes(kind: Option<Kind>, data: &[u8]) -> String {
    match kind {
        Some(k) => k.format(data),
        None => {
            const HEX: &[u8] = b"0123456789ABCDEF";
            let mut out = String::with_capacity(data.len() * 3);
            for &byte in data {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push(HEX[usize::from(byte >> 4)] as char);
                out.push(HEX[usize::from(byte & 15)] as char);
            }
            out
        }
    }
}

#[derive(Default)]
pub(crate) struct Budget {
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    deadline: Option<std::time::Instant>,
    checks: usize,
    work: usize,
    stored: usize,
    runs: usize,
}
impl Budget {
    pub(crate) fn cancellable(progress: &super::Progress) -> Self {
        Self {
            cancel: Some(progress.cancelled.clone()),
            deadline: progress.deadline(),
            ..Default::default()
        }
    }
    fn charge(&mut self, cost: usize) -> Result<()> {
        if let Some(cancel) = &self.cancel {
            ensure!(
                !cancel.load(std::sync::atomic::Ordering::Relaxed),
                super::AccessError::Cancelled
            );
            self.checks += 1;
            if self.checks & 1023 == 0
                && let Some(deadline) = self.deadline
                && std::time::Instant::now() >= deadline
            {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                anyhow::bail!(super::AccessError::Cancelled);
            }
        }
        self.work += cost;
        ensure!(
            self.work <= 64 * 1024 * 1024,
            "Offline scan work limit exceeded"
        );
        Ok(())
    }
}
pub(crate) struct Results {
    pub addresses: Vec<u64>,
    pub(super) kind: Option<Kind>,
    pub(super) width: usize,
    samples: Vec<u8>,
    fields: Option<binary::Fields>,
    pub(super) group: Option<Arc<group::Group>>,
}
impl Results {
    pub(super) fn for_plan(plan: &QueryPlan) -> Self {
        let (kind, width, fields) = match &plan.matcher {
            CompiledQuery::Bytes(m) => (m.kind, m.width, None),
            CompiledQuery::Bits(m) => (
                None,
                8,
                Some(Fields {
                    size: m.size,
                    decimal: m.decimal,
                    starts: Vec::new(),
                }),
            ),
        };
        let group = match &plan.matcher {
            CompiledQuery::Bytes(m) => m.group().cloned(),
            CompiledQuery::Bits(_) => None,
        };
        Self {
            addresses: Vec::new(),
            samples: Vec::new(),
            kind,
            width,
            fields,
            group,
        }
    }

    fn format(&self, data: &[u8]) -> String {
        match &self.group {
            Some(group) => group.format(data),
            None => format_bytes(self.kind, data),
        }
    }

    pub(super) fn record(&mut self, at: u64, data: &[u8], bit: Option<u8>) {
        debug_assert_eq!(data.len(), self.width);
        self.addresses.push(at);
        self.samples.extend_from_slice(data);
        if let (Some(fields), Some(start_bit)) = (&mut self.fields, bit) {
            fields.starts.push(start_bit);
        }
    }

    pub(super) fn samples(&self) -> &[u8] {
        &self.samples
    }

    pub(super) fn fields(&self) -> Option<&binary::Fields> {
        self.fields.as_ref()
    }

    fn push(&mut self, at: u64, data: &[u8], bit: Option<u8>, budget: &mut Budget) -> Result<()> {
        debug_assert_eq!(data.len(), self.width);
        ensure!(
            self.addresses.len() < MAX_HITS,
            "Offline scan exceeds 16384 results"
        );
        budget.stored += 8 + self.width + usize::from(bit.is_some());
        ensure!(
            budget.stored <= 16 * 1024 * 1024,
            "Offline scan snapshot limit exceeded"
        );
        self.record(at, data, bit);
        Ok(())
    }

    pub fn bit(&self, index: usize) -> Result<Option<u8>> {
        ensure!(index < self.addresses.len(), "FoundList index out of range");
        Ok(self.fields.as_ref().map(|f| f.starts[index]))
    }

    pub fn value(&self, image: &MemoryImage, index: usize) -> Result<String> {
        let &at = self
            .addresses
            .get(index)
            .context("FoundList index out of range")?;
        if let Some(f) = &self.fields {
            return f.value(image, at, index);
        }
        let data = image.bytes(at, self.width).context("Missing scan value")?;
        Ok(self.format(data))
    }

    pub(crate) fn value_with(
        &self,
        index: usize,
        read: impl FnOnce(u64, usize) -> Result<Vec<u8>>,
    ) -> Result<String> {
        let &at = self
            .addresses
            .get(index)
            .context("FoundList index out of range")?;
        if let Some(f) = &self.fields {
            return f.value_with(at, index, read);
        }
        let data = read(at, self.width)?;
        Ok(self.format(&data))
    }
}

impl MemoryImage {
    pub(crate) fn search(
        &self,
        request: Request,
        previous: Option<&Results>,
        budget: &mut Budget,
    ) -> Result<Results> {
        self.search_limited(request, previous, None, budget)
    }

    pub(crate) fn search_limited(
        &self,
        request: Request,
        previous: Option<&Results>,
        limit: Option<usize>,
        budget: &mut Budget,
    ) -> Result<Results> {
        // Count rejected attempts too, including invalid Lua requests.
        budget.runs += 1;
        ensure!(budget.runs <= 256, "Offline scan count limit exceeded");
        let mut plan = QueryPlan::compile(&request, previous)?;
        if let Some(cap) = limit {
            plan.limit = Some(plan.limit.map_or(cap, |existing| existing.min(cap)));
        }
        self.search_plan(&request.range, &plan, previous, budget, None)
    }

    pub(super) fn search_plan(
        &self,
        range: &Range<u64>,
        plan: &QueryPlan,
        previous: Option<&Results>,
        budget: &mut Budget,
        progress: Option<&Progress>,
    ) -> Result<Results> {
        let (spans, _) = plan
            .criteria
            .spans(range, self.regions.iter().map(|(r, f, _)| (r, *f)));
        let mut result = Results::for_plan(plan);
        let mut visit =
            |at: u64, bytes: &[u8], old: &[u8], start_bit: Option<u8>| -> Result<bool> {
                match &plan.matcher {
                    CompiledQuery::Bytes(m) => {
                        let data = &bytes[..m.width];
                        let (found, cost) = m.evaluate(data, old);
                        budget.charge(cost)?;
                        if found {
                            result.push(at, data, None, budget)?;
                            return Ok(plan.limit.is_some_and(|n| result.addresses.len() >= n));
                        }
                    }
                    CompiledQuery::Bits(m) => {
                        let before = if old.is_empty() {
                            0
                        } else {
                            u64::from_le_bytes(old.try_into()?)
                        };
                        let bits = start_bit.map_or(0..8, |b| b..b + 1);
                        for bit in bits {
                            budget.charge(1)?;
                            let Some(data) = bytes.get(..m.span(bit)) else {
                                continue;
                            };
                            let now = m.extract(data, bit);
                            if m.accepts(now, before) {
                                result.push(at, &now.to_le_bytes(), Some(bit), budget)?;
                                if plan.limit.is_some_and(|n| result.addresses.len() >= n) {
                                    return Ok(true);
                                }
                            }
                        }
                    }
                }
                Ok(false)
            };
        if let Some(old) = previous {
            if let Some(p) = progress {
                p.begin_query(old.addresses.len() as u64);
            }
            let mut spans = spans.iter().peekable();
            for (i, &at) in old.addresses.iter().enumerate() {
                if i.is_multiple_of(256)
                    && let Some(p) = progress
                {
                    p.query_progress(i as u64)?;
                }
                while spans.next_if(|span| span.end <= at).is_some() {}
                let Some(span) = spans.peek() else { break };
                let bit = old.bit(i)?;
                let width = old
                    .fields
                    .as_ref()
                    .map_or(old.width, |f| f.span(f.starts[i]));
                if !span.contains(&at) || width as u64 > span.end - at {
                    continue;
                }
                let data = self.bytes(at, width).context("Missing previous result")?;
                let sample = &old.samples[i * old.width..(i + 1) * old.width];
                if visit(at, data, sample, bit)? {
                    break;
                }
            }
        } else {
            if let Some(p) = progress {
                p.begin_query(spans.iter().map(|s| s.end - s.start).sum());
            }
            let width = match &plan.matcher {
                CompiledQuery::Bytes(m) => m.width,
                CompiledQuery::Bits(m) => m.min_span(),
            };
            let mut done = 0;
            'scan: for span in spans {
                let mut at = plan.criteria.first_aligned(span.start);
                let bytes = self
                    .available(span.start)
                    .context("Missing image segment")?;
                let bytes = &bytes[..(span.end - span.start) as usize];
                let mut checkpoint = at;
                while at < span.end && span.end - at >= width as u64 {
                    if at >= checkpoint
                        && let Some(p) = progress
                    {
                        p.query_progress(done + (at - span.start))?;
                        checkpoint = at.saturating_add(4096);
                    }
                    if visit(at, &bytes[(at - span.start) as usize..], &[], None)? {
                        break 'scan;
                    }
                    if plan.criteria.stride >= span.end - at {
                        break;
                    }
                    at += plan.criteria.stride;
                }
                done += span.end - span.start;
            }
        }
        Ok(result)
    }
}
