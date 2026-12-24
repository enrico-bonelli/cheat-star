//! Bounded searches within a sparse MemoryImage. No process access.
mod binary;
mod floating;
use super::{Filter, Kind, MemoryImage};
use anyhow::{Context, Result, bail, ensure};
use std::ops::Range;

const MAX_HITS: usize = 16_384;
const MAX_PATTERN: usize = 4096;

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

fn permissions(input: &str) -> Result<(u8, u8)> {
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
fn alignment(mode: u8, param: &str) -> Result<(u64, u64)> {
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
            8 => None,
            _ => bail!("Unsupported offline scan type"),
        };
        if let Some(old) = previous {
            ensure!(
                kind == old.kind && old.fields.is_none(),
                "Scan type changed"
            );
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

#[derive(Default)]
pub(crate) struct Budget {
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    work: usize,
    stored: usize,
    runs: usize,
}
impl Budget {
    pub(super) fn cancellable(progress: &super::Progress) -> Self {
        Self {
            cancel: Some(progress.cancelled.clone()),
            ..Default::default()
        }
    }
    fn charge(&mut self, cost: usize) -> Result<()> {
        if let Some(cancel) = &self.cancel {
            ensure!(
                !cancel.load(std::sync::atomic::Ordering::Relaxed),
                super::AccessError::Cancelled
            );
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
    kind: Option<Kind>,
    width: usize,
    samples: Vec<u8>,
    fields: Option<binary::Fields>,
}
impl Results {
    fn new(kind: Option<Kind>, width: usize) -> Self {
        Self {
            addresses: vec![],
            samples: vec![],
            kind,
            width,
            fields: None,
        }
    }

    fn push(&mut self, at: u64, data: &[u8], extra: usize, budget: &mut Budget) -> Result<()> {
        debug_assert_eq!(data.len(), self.width);
        ensure!(
            self.addresses.len() < MAX_HITS,
            "Offline scan exceeds 16384 results"
        );
        budget.stored += 8 + self.width + extra;
        ensure!(
            budget.stored <= 16 * 1024 * 1024,
            "Offline scan snapshot limit exceeded"
        );
        self.addresses.push(at);
        self.samples.extend_from_slice(data);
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
        Ok(match self.kind {
            Some(k) => k.format(data),
            None => data
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(" "),
        })
    }
}

impl MemoryImage {
    pub(crate) fn search(
        &self,
        request: Request,
        previous: Option<&Results>,
        budget: &mut Budget,
    ) -> Result<Results> {
        budget.runs += 1;
        ensure!(budget.runs <= 256, "Offline scan count limit exceeded");
        ensure!(
            request.range.start <= request.range.end,
            "Reversed scan range"
        );
        if request.vartype == 9 {
            return self.search_bits(&request, previous, budget);
        }
        let (kind, width, test) = request.predicate(previous)?;
        if let Some(old) = previous {
            ensure!(width == old.width, "Scan width changed")
        }
        let mut result = Results::new(kind, width);
        let mut visit = |at: u64, data: &[u8], old: &[u8]| -> Result<bool> {
            budget.charge(1)?;
            let found = match &test {
                Test::Masked(p) => {
                    let mut equal = true;
                    for (&b, &(value, mask)) in data.iter().zip(p) {
                        budget.charge(1)?;
                        if b & mask != value {
                            equal = false;
                            break;
                        }
                    }
                    equal
                }
                Test::Text(text, case) => {
                    budget.charge(width)?;
                    if *case {
                        data == text
                    } else if kind == Some(Kind::Utf16) {
                        // Only fold ASCII code units, never an individual byte
                        // within a non-ASCII character or surrogate pair.
                        data.as_chunks::<2>()
                            .0
                            .iter()
                            .zip(text.as_chunks::<2>().0)
                            .all(|(a, b)| {
                                a == b
                                    || (a[1] == 0 && b[1] == 0 && a[0].eq_ignore_ascii_case(&b[0]))
                            })
                    } else {
                        data.eq_ignore_ascii_case(text)
                    }
                }
                Test::Float(f) => f.accepts(data, old),
                Test::Delta(n, up) => {
                    let read = |b: &[u8]| {
                        let mut raw = [0; 8];
                        raw[..width].copy_from_slice(b);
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
                    raw[..width].copy_from_slice(data);
                    let value = u64::from_le_bytes(raw);
                    if *greater { value > *n } else { value < *n }
                }
                Test::Any => true,
                Test::Changed(changed) => (data != old) == *changed,
            };
            if found {
                result.push(at, data, 0, budget)?;
            }
            Ok(found && request.first_only)
        };
        if let Some(old) = previous {
            for (&at, sample) in old.addresses.iter().zip(old.samples.chunks_exact(width)) {
                let data = self.bytes(at, width).context("Missing previous result")?;
                if visit(at, data, sample)? {
                    break;
                }
            }
        } else {
            self.walk(&request, width, |at, bytes| visit(at, &bytes[..width], &[]))?;
        }
        Ok(result)
    }

    // Give each visitor the remaining eligible bytes. An unaligned binary
    // field may need one more byte than its minimum width.
    fn walk(
        &self,
        request: &Request,
        width: usize,
        mut visit: impl FnMut(u64, &[u8]) -> Result<bool>,
    ) -> Result<()> {
        let (required, excluded) = permissions(&request.flags)?;
        let (stride, suffix) = alignment(request.mode, &request.param)?;
        // Join only adjacent eligible spans. Never match across a gap
        // or a protected segment, even when ordinary reads span both.
        let mut spans: Vec<Range<u64>> = vec![];
        for (segment, flags, _) in &self.regions {
            if flags & required != required || flags & excluded != 0 {
                continue;
            }
            let range = segment.start.max(request.range.start)..segment.end.min(request.range.end);
            if range.is_empty() {
                continue;
            }
            if let Some(last) = spans.last_mut()
                && last.end == range.start
            {
                last.end = range.end
            } else {
                spans.push(range)
            }
        }
        'scan: for span in spans {
            let offset =
                (suffix as u128 + stride as u128 - (span.start % stride) as u128) % stride as u128;
            let mut at = span.start.saturating_add(offset as u64);
            if at >= span.end {
                continue;
            }
            let bytes = self
                .available(span.start)
                .context("Missing image segment")?;
            while span.end - at >= width as u64 {
                let i = (at - span.start) as usize;
                if visit(at, &bytes[i..(span.end - span.start) as usize])? {
                    break 'scan;
                }
                if stride >= span.end - at {
                    break;
                }
                at += stride;
            }
        }
        Ok(())
    }
}
