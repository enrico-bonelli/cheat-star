//! Group scan: several values of different types close together.
//!
//! The command has CE's syntax, for example `4:100 F:1.5 W:8 S:'name' BA:8`:
//! `1 2 4 8` are integers, `F D` floats, `S SU` text and `W` skips bytes. `R`
//! after a type expects `low-high`, `P` marks what to add to the table. `BA`
//! is the alignment, `BS` the block size, and `OOO` (`OOO:A` for aligned
//! values) finds the values in any order within the block.
use crate::scan::Kind;
use anyhow::{Context, Result, bail, ensure};

const MAX_ELEMENTS: usize = 256;

enum Test {
    Any,
    Signed(i64, i64),
    Unsigned(u64, u64),
    Float(f64, f64),
    Text(Vec<u8>),
}

struct Element {
    /// `None` for skipped bytes.
    kind: Option<Kind>,
    width: usize,
    offset: usize,
    picked: bool,
    test: Test,
}

pub(in crate::scan) struct Group {
    elements: Vec<Element>,
    pub(in crate::scan) block: usize,
    pub(in crate::scan) stride: u64,
    any_order: bool,
    aligned: bool,
}

/// Split at spaces outside quotes.
fn tokens(command: &str) -> Result<Vec<&str>> {
    let mut found = Vec::new();
    let (mut start, mut quoted) = (0, false);
    for (i, c) in command.char_indices() {
        if c == '\'' {
            quoted = !quoted;
        } else if c.is_whitespace() && !quoted {
            found.push(&command[start..i]);
            start = i + c.len_utf8();
        }
    }
    ensure!(!quoted, "Group scan: missing closing quote");
    found.push(&command[start..]);
    found.retain(|t| !t.is_empty());
    Ok(found)
}

/// `low-high`, where both may be negative.
fn range(text: &str) -> Result<(&str, &str)> {
    let split = text
        .char_indices()
        .skip(1)
        .find(|&(i, c)| c == '-' && !text[..i].trim_end().ends_with(['-', 'e', 'E']))
        .context("Group scan: a range needs two values, such as 10-20")?;
    let (low, high) = (text[..split.0].trim(), text[split.0 + 1..].trim());
    ensure!(
        !low.is_empty() && !high.is_empty(),
        "Group scan: a range needs two values, such as 10-20"
    );
    Ok((low, high))
}

/// Decimal, or hexadecimal after `0x` or `$`. True if negative.
fn integer(text: &str, width: usize) -> Result<(u64, bool)> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let hex = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
        .or_else(|| digits.strip_prefix('$'));
    let number = match hex {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => digits.parse(),
    }
    .with_context(|| format!("Group scan: invalid number ‘{text}’"))?;
    let max = u64::MAX >> (64 - 8 * width);
    let limit = if negative { max / 2 + 1 } else { max };
    ensure!(
        number <= limit,
        "Group scan: ‘{text}’ does not fit in {width} bytes"
    );
    Ok((
        if negative {
            number.wrapping_neg()
        } else {
            number
        },
        negative,
    ))
}

fn float(text: &str) -> Result<f64> {
    let value: f64 = text
        .replace(',', ".")
        .parse()
        .with_context(|| format!("Group scan: invalid number ‘{text}’"))?;
    ensure!(value.is_finite(), "Group scan: invalid number ‘{text}’");
    Ok(value)
}

fn read(data: &[u8]) -> u64 {
    let mut raw = [0; 8];
    raw[..data.len()].copy_from_slice(data);
    u64::from_le_bytes(raw)
}

fn sign_extend(value: u64, width: usize) -> i64 {
    let shift = 64 - 8 * width as u32;
    ((value << shift) as i64) >> shift
}

impl Element {
    fn parse(command: &str, value: &str) -> Result<Self> {
        let letter = command.chars().next().unwrap_or_default();
        let mut flags = &command[letter.len_utf8()..];
        let (mut kind, mut width) = match letter {
            '1' => (Some(Kind::U8), 1),
            '2' => (Some(Kind::U16), 2),
            '4' => (Some(Kind::U32), 4),
            '8' => (Some(Kind::U64), 8),
            'F' => (Some(Kind::F32), 4),
            'D' => (Some(Kind::F64), 8),
            'S' => match flags.strip_prefix('U') {
                Some(rest) => {
                    flags = rest;
                    (Some(Kind::Utf16), 0)
                }
                None => (Some(Kind::Utf8), 0),
            },
            'W' => (None, 0),
            'P' => bail!("Group scan: pointers are not supported. Use 8: or 4: with an address"),
            'C' => bail!("Group scan: custom types are not supported"),
            _ => bail!("Group scan: unknown type ‘{command}’"),
        };
        let (mut picked, mut ranged) = (false, false);
        for flag in flags.chars() {
            match flag {
                'P' => picked = true,
                'R' => ranged = true,
                _ => bail!("Group scan: unknown type ‘{command}’"),
            }
        }
        let text = kind.is_some_and(Kind::text);
        ensure!(
            !ranged || kind.is_some() && !text,
            "Group scan: ‘{command}’ cannot have a range"
        );
        ensure!(
            !picked || kind.is_some(),
            "Group scan: ‘{command}’ cannot be picked"
        );
        let test = if kind.is_none() {
            width = value
                .parse()
                .context("Group scan: W: needs a number of bytes")?;
            Test::Any
        } else if text {
            let value = value
                .strip_prefix('\'')
                .and_then(|v| v.strip_suffix('\''))
                .unwrap_or(value);
            ensure!(!value.is_empty(), "Group scan: empty text");
            let bytes: Vec<u8> = if kind == Some(Kind::Utf16) {
                value.encode_utf16().flat_map(u16::to_le_bytes).collect()
            } else {
                value.as_bytes().to_vec()
            };
            width = bytes.len();
            Test::Text(bytes)
        } else if value.is_empty() || value == "*" {
            ensure!(!ranged, "Group scan: a range cannot be a wildcard");
            Test::Any
        } else if matches!(kind, Some(Kind::F32 | Kind::F64)) {
            if ranged {
                let (low, high) = range(value)?;
                let (low, high) = (float(low)?, float(high)?);
                Test::Float(low.min(high), low.max(high))
            } else {
                // Like CE: within one unit of the last digit given.
                let digits = value.split_once(['.', ',']).map_or(0, |(_, d)| d.len());
                let (value, margin) = (float(value)?, 10f64.powi(-(digits.min(300) as i32)));
                Test::Float(value - margin, value + margin)
            }
        } else {
            let (low, high) = if ranged {
                range(value)?
            } else {
                (value, value)
            };
            let ((low, minus), (high, also)) = (integer(low, width)?, integer(high, width)?);
            if minus || also {
                let signed_max = (1u64 << (8 * width - 1)) - 1;
                ensure!(
                    (minus || low <= signed_max) && (also || high <= signed_max),
                    "Group scan: signed range value exceeds {width}-byte limit"
                );
                kind = kind.map(|k| match k {
                    Kind::U8 => Kind::I8,
                    Kind::U16 => Kind::I16,
                    Kind::U32 => Kind::I32,
                    _ => Kind::I64,
                });
                let (low, high) = (sign_extend(low, width), sign_extend(high, width));
                Test::Signed(low.min(high), low.max(high))
            } else {
                Test::Unsigned(low.min(high), low.max(high))
            }
        };
        ensure!(width > 0, "Group scan: W: needs a number of bytes");
        Ok(Self {
            kind,
            width,
            offset: 0,
            picked,
            test,
        })
    }

    fn accepts(&self, data: &[u8]) -> bool {
        match &self.test {
            Test::Any => true,
            Test::Unsigned(low, high) => (*low..=*high).contains(&read(data)),
            Test::Signed(low, high) => {
                (*low..=*high).contains(&sign_extend(read(data), self.width))
            }
            Test::Float(low, high) => {
                let value = if self.width == 4 {
                    f64::from(f32::from_bits(read(data) as u32))
                } else {
                    f64::from_bits(read(data))
                };
                (*low..=*high).contains(&value)
            }
            Test::Text(text) if self.kind == Some(Kind::Utf16) => {
                let (a, _) = data.as_chunks::<2>();
                let (b, _) = text.as_chunks::<2>();
                a.iter().zip(b).all(|(a, b)| {
                    a == b || a[1] == 0 && b[1] == 0 && a[0].eq_ignore_ascii_case(&b[0])
                })
            }
            Test::Text(text) => data.eq_ignore_ascii_case(text),
        }
    }
}

impl Group {
    pub(super) fn parse(command: &str) -> Result<Self> {
        let mut group = Self {
            elements: Vec::new(),
            block: 0,
            stride: 4,
            any_order: false,
            aligned: false,
        };
        let mut block = None;
        let mut end = 0usize;
        for token in tokens(command)? {
            let (name, value) = token
                .split_once(':')
                .with_context(|| format!("Group scan: expected type:value, not ‘{token}’"))?;
            let name = name.to_ascii_uppercase();
            match name.as_str() {
                "BA" => {
                    let (stride, minus) = integer(value, 4)?;
                    ensure!(!minus, "Group scan: BA: must be positive");
                    group.stride = stride;
                }
                "BS" => {
                    let (size, minus) = integer(value, 4)?;
                    ensure!(!minus, "Group scan: BS: must be positive");
                    block = Some(size as usize);
                }
                "OOO" => {
                    group.any_order = true;
                    group.aligned = value.eq_ignore_ascii_case("A");
                }
                _ => {
                    let mut element = Element::parse(&name, value)?;
                    element.offset = end;
                    end = end.saturating_add(element.width);
                    group.elements.push(element);
                    ensure!(
                        group.elements.len() <= MAX_ELEMENTS && end <= super::MAX_PATTERN,
                        "Group scan: more than {MAX_ELEMENTS} values or {} bytes",
                        super::MAX_PATTERN
                    );
                }
            }
        }
        ensure!(
            group.elements.iter().any(|e| !matches!(e.test, Test::Any)),
            "Group scan: give at least one value, such as 4:100 F:1.5"
        );
        ensure!(group.stride > 0, "Group scan: BA must be at least 1");
        ensure!(
            !group.any_order || group.elements.iter().all(|e| !matches!(e.test, Test::Any)),
            "Group scan: OOO does not allow wildcards"
        );
        group.block = block.unwrap_or(end);
        ensure!(
            (end..=super::MAX_PATTERN).contains(&group.block),
            "Group scan: BS must be {end} to {}",
            super::MAX_PATTERN
        );
        if group.elements.iter().all(|e| !e.picked) {
            for element in &mut group.elements {
                element.picked = true;
            }
        }
        Ok(group)
    }

    /// Whether the block matches, and how many tests that took.
    pub(super) fn evaluate(&self, data: &[u8]) -> (bool, usize) {
        if self.any_order {
            return (self.offsets(data).is_some(), self.block);
        }
        let mut tests = 0;
        let found = self.elements.iter().all(|e| {
            tests += e.width;
            e.accepts(&data[e.offset..e.offset + e.width])
        });
        (found, tests)
    }

    /// Where the elements are. Like CE, each takes the first match whose
    /// start is still free.
    fn offsets(&self, data: &[u8]) -> Option<Vec<usize>> {
        if !self.any_order {
            return Some(self.elements.iter().map(|e| e.offset).collect());
        }
        let mut found = Vec::new();
        for e in &self.elements {
            let text = e.kind.is_some_and(Kind::text);
            let step = if self.aligned && !text {
                e.width.min(4)
            } else {
                1
            };
            let last = data.len().checked_sub(e.width)?;
            let at = (0..=last)
                .step_by(step)
                .find(|&at| e.accepts(&data[at..at + e.width]) && !found.contains(&at))?;
            found.push(at);
        }
        Some(found)
    }

    /// The values that go to the table: offset, type and bytes.
    pub(in crate::scan) fn picked(&self, data: &[u8]) -> Vec<(usize, Kind, usize)> {
        let mut rows: Vec<_> = self
            .offsets(data)
            .into_iter()
            .flatten()
            .zip(&self.elements)
            .filter(|(_, e)| e.picked)
            .filter_map(|(at, e)| Some((at, e.kind?, e.width)))
            .collect();
        rows.sort_by_key(|row| row.0);
        rows
    }

    pub(super) fn format(&self, data: &[u8]) -> String {
        let values: Vec<_> = self
            .picked(data)
            .into_iter()
            .map(|(at, kind, width)| kind.format(&data[at..at + width]))
            .collect();
        if values.is_empty() {
            return super::format_bytes(None, data);
        }
        values.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(command: &str, data: &[u8]) -> Option<String> {
        let group = Group::parse(command).unwrap();
        assert!(group.block <= data.len(), "{command}");
        let data = &data[..group.block];
        group.evaluate(data).0.then(|| group.format(data))
    }

    fn sample() -> Vec<u8> {
        let mut data = 100u32.to_le_bytes().to_vec();
        data.extend(1.52f32.to_le_bytes());
        data.extend((-7i16).to_le_bytes());
        data.extend([9, 200]);
        data.extend(b"Hero");
        data.extend("Ab".encode_utf16().flat_map(u16::to_le_bytes));
        data
    }

    #[test]
    fn ordered_values_ranges_wildcards_and_text() {
        let data = sample();
        for (command, expected) in [
            ("4:100 F:1.5", Some("100 · 1.52")),
            ("4:0x64 f:1,5", Some("100 · 1.52")),
            ("4:100 F:1.50", None),
            ("4:100 F:1.4", None),
            ("4R:200-50 FR:-1-2.5 2R:-10--5", Some("100 · 1.52 · -7")),
            ("4: F:* 2:-7 1:9 1:200", Some("100 · 1.52 · -7 · 9 · 200")),
            ("W:12 S:'hERO' SU:ab", Some("Hero · Ab")),
            ("4P:100 W:6 1:9 1P:200", Some("100 · 200")),
            ("4:101", None),
        ] {
            assert_eq!(found(command, &data).as_deref(), expected, "{command}");
        }
        let group = Group::parse("4:1 S:'a b' BA:$10 BS:64").unwrap();
        assert_eq!(
            (group.block, group.stride, group.elements.len()),
            (64, 16, 2)
        );
    }

    #[test]
    fn any_order_uses_each_place_once() {
        let mut data = vec![0; 16];
        data[3..7].copy_from_slice(&5u32.to_le_bytes());
        data[8..12].copy_from_slice(&5u32.to_le_bytes());
        data[12..16].copy_from_slice(&6u32.to_le_bytes());
        assert_eq!(found("4:6 4:5 BS:16 OOO:", &data).unwrap(), "5 · 6");
        assert_eq!(found("4:5 4:5 BS:16 OOO:", &data).unwrap(), "5 · 5");
        assert_eq!(found("4:5 4:5 4:5 BS:16 OOO:", &data), None);
        assert_eq!(found("4:5 4:5 BS:16 OOO:A", &data), None);
        let picked = Group::parse("4:6 4P:5 BS:16 OOO:A").unwrap().picked(&data);
        assert_eq!(picked, [(8, Kind::U32, 4)]);
    }

    #[test]
    fn mistakes_are_explained() {
        for command in [
            "",
            "4",
            "4:",
            "4:x",
            "1:256",
            "1:-129",
            "Q:1",
            "4X:1",
            "4R:5",
            "4R:",
            "SR:a-b",
            "S:",
            "S:'a",
            "W:0",
            "W:x",
            "4:1 W:9999",
            "4:1 BA:0",
            "4:1 8:1 BS:8",
            "4:1 4: OOO:",
            "P:*",
            "C(x):1",
            "F:nan",
        ] {
            let err = Group::parse(command).err().expect(command);
            assert!(
                format!("{err:#}").contains("Group scan"),
                "{command}: {err:#}"
            );
        }
    }
}
