//! Data-only model for a single record. No process addresses, Lua calls or native code.
//! The inventory holds sparse initializers. Only an explicit activation allocates storage.
use super::{
    AllocationClass, AllocationReview, Data, Event, Phase, Record, Script, Table, integer,
    operation, split_origin,
};
use serde::Serialize;
use std::collections::BTreeMap;

const MAX_LOCAL_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum LocalModel {
    Ready(LocalLayout),
    Rejected { line: usize, code: &'static str },
}

#[derive(Debug, Serialize)]
struct Export {
    #[serde(skip)]
    name: String,
    allocation_line: usize,
    offset: usize,
    register_line: usize,
    unregister_line: usize,
}

#[derive(Debug, Serialize, Default)]
pub struct LocalLayout {
    declared_bytes: u64,
    initialized_bytes: usize,
    integer_values: usize,
    float_values: usize,
    exports: Vec<Export>,
    #[serde(skip)]
    sizes: BTreeMap<usize, usize>,
    #[serde(skip)]
    initial: BTreeMap<(usize, usize), Vec<u8>>,
}

/// One independent activation. Exports refer only to this instance's local buffers.
pub struct LocalMemory<'a> {
    layout: &'a LocalLayout,
    buffers: Option<BTreeMap<usize, Vec<u8>>>,
}

impl LocalLayout {
    pub fn activate(&self) -> LocalMemory<'_> {
        let mut buffers: BTreeMap<_, _> = self
            .sizes
            .iter()
            .map(|(&line, &size)| (line, vec![0; size]))
            .collect();
        for (&(line, start), values) in &self.initial {
            let buffer = buffers.get_mut(&line).expect("validated local allocation");
            buffer[start..start + values.len()].copy_from_slice(values);
        }
        LocalMemory {
            layout: self,
            buffers: Some(buffers),
        }
    }
}

impl LocalMemory<'_> {
    fn locate(
        &self,
        name: &str,
        offset: usize,
        source_line: Option<usize>,
    ) -> Option<(usize, usize)> {
        let exports = &self.layout.exports;
        let key = name.to_ascii_lowercase();
        let symbol = &exports[exports.binary_search_by(|s| s.name.cmp(&key)).ok()?];
        if source_line
            .is_some_and(|line| line <= symbol.register_line || line >= symbol.unregister_line)
        {
            return None;
        }
        Some((symbol.allocation_line, symbol.offset.checked_add(offset)?))
    }

    /// Offsets are relative to the exported name. No access can cross allocations.
    pub fn read(&self, name: &str, offset: usize, count: usize) -> Option<&[u8]> {
        self.read_at(name, offset, count, None)
    }

    /// During an AA section only registrations in scope at this line are visible.
    /// Between sections an active record sees its complete export set.
    pub(crate) fn read_at(
        &self,
        name: &str,
        offset: usize,
        count: usize,
        source_line: Option<usize>,
    ) -> Option<&[u8]> {
        let (line, start) = self.locate(name, offset, source_line)?;
        self.buffers
            .as_ref()?
            .get(&line)?
            .get(start..start.checked_add(count)?)
    }

    /// A failed write leaves every byte unchanged.
    pub fn write(&mut self, name: &str, offset: usize, values: &[u8]) -> Option<()> {
        let (line, start) = self.locate(name, offset, None)?;
        let buffer = self.buffers.as_mut()?.get_mut(&line)?;
        buffer
            .get_mut(start..start.checked_add(values.len())?)?
            .copy_from_slice(values);
        Some(())
    }

    pub fn is_active(&self) -> bool {
        self.buffers.is_some()
    }

    /// Drop all data and invalidate every export together. Repeated release is harmless.
    pub fn release(&mut self) {
        self.buffers = None;
    }
}

type Failure = (usize, &'static str);

impl Record {
    pub(crate) fn local_model(
        &self,
        table: &Table,
        review: &AllocationReview,
    ) -> Option<LocalModel> {
        if !matches!(
            review.class,
            AllocationClass::Data | AllocationClass::Declarations
        ) {
            return None;
        }
        let source = table.entries[self.entry].script.as_deref()?;
        Some(match self.build_layout(source, review) {
            Ok(layout) => LocalModel::Ready(layout),
            Err((line, code)) => LocalModel::Rejected { line, code },
        })
    }

    fn build_layout(
        &self,
        source: &str,
        review: &AllocationReview,
    ) -> Result<LocalLayout, Failure> {
        if review.declared_bytes > MAX_LOCAL_BYTES {
            return Err((review.locals[0].line, "local_size_limit"));
        }
        if let Some(warning) = self.lifecycle.warnings.first() {
            return Err((warning.line, warning.code));
        }
        if let Some(check) = self.checks.first() {
            return Err((check.line, "requires_image"));
        }
        let mut layout = LocalLayout {
            declared_bytes: review.declared_bytes,
            ..Default::default()
        };
        for local in &review.locals {
            layout.sizes.insert(local.line, local.bytes);
        }
        // Validate non-exported labels too. An end marker can lie just past the
        // last byte, but it cannot be exported as a readable symbol.
        for (name, label) in &self.labels {
            let (a, offset) = self
                .allocation_offset(name, 0)
                .ok_or((label.line, "unknown_label"))?;
            if !(0..=a.bytes as i128).contains(&offset) {
                return Err((label.line, "label_bounds"));
            }
        }
        // BTreeMap supplies the case-folded sort order used by locate().
        for (name, reg) in &self.exports {
            let (a, offset) = self
                .allocation_offset(name, 0)
                .ok_or((reg.line, "unknown_export"))?;
            if !(0..a.bytes as i128).contains(&offset) {
                return Err((reg.line, "export_bounds"));
            }
            let unregister_line = reg
                .unregister_line
                .ok_or((reg.line, "missing_unregister"))?;
            let release = a.dealloc_line.ok_or((a.line, "missing_dealloc"))?;
            if reg.line < a.line || unregister_line <= reg.line || unregister_line >= release {
                return Err((reg.line, "export_lifetime"));
            }
            layout.exports.push(Export {
                name: name.clone(),
                allocation_line: a.line,
                offset: offset as usize,
                register_line: reg.line,
                unregister_line,
            });
        }

        // Reuse the AA lexer so Lua strings, comments and XML escaping cannot
        // become data. Keep decoded bytes out of the public serialized inventory.
        let mut rows = self.data.iter().peekable();
        let mut result = Ok(());
        let mut budget = 0;
        Script::walk(
            source,
            &mut budget,
            self.entry,
            &mut Default::default(),
            |event| {
                if let Event::Assembly(_, line, text) = event
                    && result.is_ok()
                    && let Some(data) = rows.next_if(|row| row.line == line)
                {
                    result = layout.add_row(self, data, text);
                }
            },
        );
        result?;
        if let Some(data) = rows.next() {
            return Err((data.line, "missing_data_row"));
        }
        Ok(layout)
    }
}

impl LocalLayout {
    fn add_row(&mut self, record: &Record, row: &Data, text: &str) -> Result<(), Failure> {
        let line = row.line;
        if row.phase == Phase::Disable {
            return Err((line, "disable_data"));
        }
        let (a, start) = row
            .position
            .as_ref()
            .and_then(|pos| record.allocation_offset(&pos.base, pos.offset))
            .ok_or((line, "unknown_position"))?;
        let size = row.width * row.count;
        if a.line > line || start < 0 || start + size as i128 > a.bytes as i128 {
            return Err((line, "data_bounds"));
        }
        let start = start as usize;
        let end = start + size;
        // Earlier ranges are disjoint. Only the last one starting before end can intersect.
        if let Some((&(bank, other), values)) = self.initial.range(..(a.line, end)).next_back()
            && bank == a.line
            && other + values.len() > start
        {
            return Err((line, "overlapping_data"));
        }
        let body = split_origin(text).map_or(text, |(_, tail)| tail.trim_start());
        let (_, rest) = operation(body);
        let mut values = Vec::with_capacity(size);
        for token in rest.split(',').flat_map(str::split_ascii_whitespace) {
            if integer(token) {
                let number = literal(token, row.width).ok_or((line, "integer_range"))?;
                values.extend_from_slice(&number.to_le_bytes()[..row.width]);
                self.integer_values += 1;
            } else {
                let lower = token.to_ascii_lowercase();
                match row.width {
                    4 if lower.starts_with("(float)") => {
                        let n = lower[7..]
                            .parse::<f32>()
                            .ok()
                            .filter(|n| n.is_finite())
                            .ok_or((line, "float_range"))?;
                        values.extend_from_slice(&n.to_le_bytes());
                    }
                    8 if lower.starts_with("(double)") => {
                        let n = lower[8..]
                            .parse::<f64>()
                            .ok()
                            .filter(|n| n.is_finite())
                            .ok_or((line, "float_range"))?;
                        values.extend_from_slice(&n.to_le_bytes());
                    }
                    _ => return Err((line, "nonliteral_data")),
                }
                self.float_values += 1;
            }
        }
        if values.len() != size {
            return Err((line, "data_width"));
        }
        self.initialized_bytes += size;
        self.initial.insert((a.line, start), values);
        Ok(())
    }
}

// AA integers default to hex. Accept the full unsigned range or a signed
// negative value fitting the field. Never truncate an oversized magnitude.
pub(crate) fn literal(token: &str, width: usize) -> Option<u64> {
    let magnitude = token.strip_prefix(['+', '-']).unwrap_or(token);
    let value = if let Some(decimal) = magnitude.strip_prefix('#') {
        decimal.parse::<i128>().ok()?
    } else {
        let hex = magnitude
            .strip_prefix('$')
            .or_else(|| magnitude.strip_prefix("0x"))
            .or_else(|| magnitude.strip_prefix("0X"))
            .unwrap_or(magnitude);
        i128::from_str_radix(hex, 16).ok()?
    };
    let value = if token.starts_with('-') {
        -value
    } else {
        value
    };
    let limit = 1_i128 << (width * 8);
    (-limit / 2..limit).contains(&value).then_some(value as u64)
}
