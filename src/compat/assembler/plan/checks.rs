//! AA preconditions and layout. Verification reads the same immutable
//! image in every phase. Data rows never modify that image.
use super::{Parser, Phase, Position, Record, Table, size};
use crate::scan::{MemoryImage, Offline, OfflineTarget, StaticExpr, offline::pattern};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Unchecked,
    Unresolved,
    Missing,
    Matched,
    Mismatch,
    Readable,
}

#[derive(Default, Debug, Serialize)]
pub struct Verification {
    pub unchecked: usize,
    pub unresolved: usize,
    pub missing: usize,
    pub matched: usize,
    pub mismatched: usize,
    pub readable: usize,
}
impl Verification {
    pub fn failed(&self) -> bool {
        self.mismatched + self.missing + self.unresolved > 0
    }
    fn count(&mut self, status: Status) {
        let n = match status {
            Status::Unchecked => &mut self.unchecked,
            Status::Unresolved => &mut self.unresolved,
            Status::Missing => &mut self.missing,
            Status::Matched => &mut self.matched,
            Status::Mismatch => &mut self.mismatched,
            Status::Readable => &mut self.readable,
        };
        *n += 1
    }
}

#[derive(Debug, Serialize)]
pub struct Check {
    pub phase: Phase,
    pub line: usize,
    pub operation: &'static str,
    pub expression: String,
    pub base: Option<String>,
    pub offset: Option<i64>,
    pub bytes: usize,
    pub destination: Option<Position>,
    pub status: Status,
    pub address: Option<String>,
    pub mismatch_offset: Option<usize>,
    #[serde(skip)]
    expected: Option<Vec<(u8, u8)>>,
}

#[derive(Debug, Serialize)]
pub struct Alignment {
    pub phase: Phase,
    pub line: usize,
    pub boundary: usize,
    pub fill: u8,
    pub position: Option<Position>,
    pub padding: Option<usize>,
}

impl Record {
    // A data origin can itself be a placed label. Bound the walk even for
    // cyclic or incomplete references, and never wrap negative offsets.
    pub(super) fn allocation_offset(
        &self,
        base: &str,
        offset: i64,
    ) -> Option<(&super::Allocation, i128)> {
        let mut name = base;
        let mut start = i128::from(offset);
        for _ in 0..64 {
            if let Some(a) = self.allocations.get(name) {
                return Some((a, start));
            }
            let pos = self.labels.get(name)?.position.as_ref()?;
            name = &pos.base;
            start += i128::from(pos.offset);
        }
        None
    }

    fn span_error(&self, base: &str, offset: i64, bytes: usize) -> Option<&'static str> {
        let (a, start) = self.allocation_offset(base, offset)?;
        if start < 0 {
            Some("allocation_underflow")
        } else if start + bytes as i128 > a.bytes as i128 {
            Some("allocation_overflow")
        } else {
            None
        }
    }
}

impl Parser<'_> {
    pub(super) fn byte_count(&self, table: &Table, text: &str) -> Option<usize> {
        if let Some(n) = size(text) {
            return Some(n);
        }
        let key = text.to_ascii_lowercase();
        if !self.scope.names.contains_key(&key)
            && !table.symbols.contains_key(&key)
            && !text.contains(['+', '-', '*', '(', '#'])
        {
            return None;
        }
        match table.aa_expression(text, &self.scope.names).ok()? {
            StaticExpr::Number(n) if (1..=i32::MAX as i64).contains(&n) => Some(n as usize),
            _ => None,
        }
    }

    pub(super) fn advance(&mut self, phase: Phase, line: usize, op: &str, bytes: usize) {
        let Some(at) = self.cursor.as_mut() else {
            return;
        };
        let start = at.offset;
        let Some(end) = start.checked_add(bytes as i64) else {
            return self.finding(phase, line, op, "offset_overflow");
        };
        at.offset = end;
        if let Some(code) = self.record.span_error(&at.base, start, bytes) {
            self.finding(phase, line, op, code);
        }
    }

    pub(super) fn align(&mut self, table: &Table, phase: Phase, line: usize, rest: &str) {
        let mut args = rest.split_ascii_whitespace();
        let number = |text: &str| match table.aa_expression(text, &self.scope.names).ok()? {
            StaticExpr::Number(n) => usize::try_from(n).ok(),
            _ => None,
        };
        let Some(boundary) = args
            .next()
            .and_then(number)
            .filter(|n| (1..=i32::MAX as usize).contains(n))
        else {
            return self.finding(phase, line, "align", "invalid_alignment");
        };
        let Some(fill) = number(args.next().unwrap_or("0")).and_then(|n| u8::try_from(n).ok())
        else {
            return self.finding(phase, line, "align", "invalid_fill");
        };
        if args.next().is_some() {
            return self.finding(phase, line, "align", "bad_alignment");
        }
        // A named origin has no guaranteed alignment. Never infer padding
        // just from the offset within an unplaced allocation.
        let padding = if boundary == 1 {
            Some(0)
        } else {
            self.cursor.as_ref().and_then(|p| {
                if self.record.local(&p.base) {
                    return None;
                }
                let base = usize::from_str_radix(&p.base, 16).ok().or_else(|| {
                    let image = self.image?;
                    let address = table
                        .offline_address(OfflineTarget::Expression(&p.base), &self.env, Some(image))
                        .ok()?;
                    usize::try_from(address).ok()
                })?;
                let at = base.checked_add_signed(isize::try_from(p.offset).ok()?)?;
                Some((boundary - at % boundary) % boundary)
            })
        };
        self.record.alignments.push(Alignment {
            phase,
            line,
            boundary,
            fill,
            position: self.cursor.clone(),
            padding,
        });
        if let Some(n) = padding {
            self.advance(phase, line, "align", n)
        } else {
            self.cursor = None
        }
    }

    pub(super) fn check(&mut self, table: &Table, phase: Phase, line: usize, op: &str, args: &str) {
        let mut args = super::fields(args);
        let (Some(source), Some(argument)) = (args.next(), args.next()) else {
            return self.finding(phase, line, op, "missing_argument");
        };
        if source.is_empty() || argument.is_empty() || args.next().is_some() {
            return self.finding(phase, line, op, "bad_arguments");
        }
        let (base, offset) = match table.aa_expression(source, &self.scope.names) {
            Ok(StaticExpr::Number(n)) if n > 0 => (None, Some(n)),
            Ok(StaticExpr::Relative(name, n)) => (Some(name), Some(n)),
            Ok(StaticExpr::Indirect) => (None, None),
            _ => return self.finding(phase, line, op, "invalid_source"),
        };
        let (operation, bytes, expected, destination) = if op == "assert" {
            let Ok(bytes) = pattern(argument) else {
                return self.finding(phase, line, op, "invalid_pattern");
            };
            ("assert", bytes.len(), self.image.map(|_| bytes), None)
        } else {
            let Some(bytes) = self.byte_count(table, argument) else {
                return self.finding(phase, line, op, "invalid_size");
            };
            ("readmem", bytes, None, self.cursor.clone())
        };
        self.record.checks.push(Check {
            phase,
            line,
            operation,
            expression: source.to_owned(),
            base,
            offset,
            bytes,
            destination,
            expected,
            status: Status::Unchecked,
            address: None,
            mismatch_offset: None,
        });
        if op == "readmem" {
            self.advance(phase, line, op, bytes)
        }
    }

    pub(super) fn finish_checks(&mut self, table: &Table, totals: &mut Verification) {
        // The layout is complete here, including forward references.
        for i in 0..self.record.checks.len() {
            let check = &self.record.checks[i];
            let (Some(base), Some(delta)) = (&check.base, check.offset) else {
                continue;
            };
            if self.record.span_error(base, delta, check.bytes).is_some() {
                self.finding(
                    check.phase,
                    check.line,
                    check.operation,
                    "source_out_of_bounds",
                );
            }
        }
        if self.record.checks.is_empty() {
            return;
        }
        let Some(image) = self.image else {
            totals.unchecked += self.record.checks.len();
            return;
        };
        let env = &mut self.env;
        // An unplaced local must not accidentally resolve as an image module.
        let locals = self
            .record
            .allocations
            .keys()
            .chain(self.record.labels.keys())
            .chain(self.record.pattern_symbols.keys())
            .map(|name| (name, env.symbols.insert(name.clone(), 0)))
            .collect::<Vec<_>>();
        let resolve = |env: &Offline, expr: &str| {
            table
                .offline_address(OfflineTarget::Expression(expr), env, Some(image))
                .ok()
        };
        for (name, label) in &self.record.labels {
            if let Some(pos) = &label.position
                && let Some(base) = resolve(env, &pos.base)
                && let Some(at) = base.checked_add_signed(pos.offset)
            {
                env.symbols.insert(name.clone(), at);
            }
        }
        // Recreate only definitions visible at each check, even for an
        // indirect expression whose pointer bytes come from the image.
        let mut phase = None;
        let mut pending = self.scope.definitions.iter().peekable();
        for check in &mut self.record.checks {
            if phase.replace(check.phase) != Some(check.phase) {
                env.aliases.clear();
                pending = self.scope.definitions.iter().peekable();
            }
            while let Some(def) = pending.next_if(|d| d.line < check.line) {
                if def.visible(check.phase, check.line) {
                    def.bind(&mut env.aliases)
                }
            }
            let at = match (&check.base, check.offset) {
                (None, Some(absolute)) => {
                    Some(absolute as u64).filter(|n| image.width == 8 || *n <= u32::MAX as u64)
                }
                _ => resolve(env, &check.expression),
            };
            check.status = check.verify(image, at);
            totals.count(check.status);
        }
        env.aliases.clear();
        for (name, previous) in locals {
            if let Some(value) = previous {
                env.symbols.insert(name.clone(), value);
            } else {
                env.symbols.remove(name);
            }
        }
    }
}

impl Check {
    fn verify(&mut self, image: &MemoryImage, at: Option<u64>) -> Status {
        let Some(at) = at else {
            return Status::Unresolved;
        };
        self.address = Some(format!("{at:08X}"));
        let Some(bytes) = image.bytes(at, self.bytes) else {
            return Status::Missing;
        };
        let Some(expected) = self.expected.take() else {
            return Status::Readable;
        };
        self.mismatch_offset = bytes
            .iter()
            .zip(expected)
            .position(|(&actual, (value, mask))| actual & mask != value);
        if self.mismatch_offset.is_some() {
            Status::Mismatch
        } else {
            Status::Matched
        }
    }
}
