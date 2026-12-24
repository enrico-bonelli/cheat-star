//! Multiple results may share one byte address. Retain the starting bit
//! and snapshot only the selected bits, independent of neighboring fields.
use super::{MemoryImage, Request, Results};
use anyhow::{Context, Result, bail, ensure};

pub(in crate::scan) struct Fields {
    pub(in crate::scan) size: usize,
    pub(in crate::scan) decimal: bool,
    pub(in crate::scan) starts: Vec<u8>,
}

fn extract(size: usize, bytes: &[u8], bit: u8) -> u64 {
    // A 64-bit field starting at bit 7 occupies nine bytes.
    let mut word = [0u8; 16];
    word[..bytes.len()].copy_from_slice(bytes);
    ((u128::from_le_bytes(word) >> bit) & ((1u128 << size) - 1)) as u64
}

fn format_value(size: usize, decimal: bool, value: u64) -> String {
    if decimal {
        value.to_string()
    } else {
        format!("{value:0size$b}")
    }
}

impl Fields {
    pub(super) fn span(&self, bit: u8) -> usize {
        (self.size + usize::from(bit)).div_ceil(8)
    }

    pub(super) fn value(&self, image: &MemoryImage, at: u64, index: usize) -> Result<String> {
        let bit = self.starts[index];
        let bytes = image
            .bytes(at, self.span(bit))
            .context("Missing binary field")?;
        let n = extract(self.size, bytes, bit);
        Ok(format_value(self.size, self.decimal, n))
    }

    pub(super) fn value_with(
        &self,
        at: u64,
        index: usize,
        read: impl FnOnce(u64, usize) -> Result<Vec<u8>>,
    ) -> Result<String> {
        let bit = self.starts[index];
        let bytes = read(at, self.span(bit))?;
        let n = extract(self.size, &bytes, bit);
        Ok(format_value(self.size, self.decimal, n))
    }
}

pub(in crate::scan) struct BitMatcher {
    pub(in crate::scan) size: usize,
    pub(in crate::scan) decimal: bool,
    pattern: Option<Pattern>,
    option: u8,
}

impl BitMatcher {
    pub(in crate::scan) fn compile(r: &Request, previous: Option<&Results>) -> Result<Self> {
        let prior = previous
            .map(|old| old.fields.as_ref().context("Expected binary results"))
            .transpose()?;
        let (size, decimal, pattern) = if r.option == 1 {
            let p = Pattern::parse(r, prior)?;
            (p.size, r.decimal, Some(p))
        } else {
            let old = prior.context("First binary scan requires an exact pattern")?;
            ensure!(
                matches!(r.option, 5 | 7 | 9 | 10),
                "Unsupported binary refinement"
            );
            (old.size, old.decimal, None)
        };
        Ok(Self {
            size,
            decimal,
            pattern,
            option: r.option,
        })
    }

    pub(in crate::scan) fn span(&self, bit: u8) -> usize {
        (self.size + usize::from(bit)).div_ceil(8)
    }

    pub(in crate::scan) fn min_span(&self) -> usize {
        self.size.div_ceil(8)
    }

    pub(in crate::scan) fn max_span(&self) -> usize {
        (self.size + 7).div_ceil(8)
    }

    pub(in crate::scan) fn extract(&self, bytes: &[u8], bit: u8) -> u64 {
        extract(self.size, bytes, bit)
    }

    pub(in crate::scan) fn accepts(&self, now: u64, old: u64) -> bool {
        match &self.pattern {
            Some(p) => now & p.mask == p.bits,
            None => match self.option {
                5 => now > old,
                7 => now < old,
                9 => now != old,
                10 => now == old,
                _ => unreachable!(),
            },
        }
    }

    pub(in crate::scan) fn format(&self, value: u64) -> String {
        format_value(self.size, self.decimal, value)
    }
}

struct Pattern {
    size: usize,
    mask: u64,
    bits: u64,
}

impl Pattern {
    fn parse(r: &Request, previous: Option<&Fields>) -> Result<Self> {
        if r.decimal {
            let text = r.low.trim();
            let bits = if r.hex {
                u64::from_str_radix(
                    text.strip_prefix("0x")
                        .or_else(|| text.strip_prefix("0X"))
                        .unwrap_or(text),
                    16,
                )?
            } else {
                text.parse::<u64>()?
            };
            let needed = (64 - bits.leading_zeros() as usize).max(1);
            let size = previous.map_or(needed, |p| p.size);
            ensure!(needed <= size, "Number exceeds binary field width");
            return Ok(Self {
                size,
                mask: u64::MAX,
                bits,
            });
        }
        let mut p = Self {
            size: 0,
            mask: 0,
            bits: 0,
        };
        for digit in r.low.bytes().filter(|b| !b.is_ascii_whitespace()) {
            ensure!(p.size < 64, "Binary pattern exceeds 64 bits");
            p.size += 1;
            p.mask <<= 1;
            p.bits <<= 1;
            match digit {
                b'0' | b'1' => {
                    p.mask |= 1;
                    p.bits |= u64::from(digit == b'1')
                }
                b'?' | b'*' => {}
                _ => bail!("Expected binary digits or wildcards"),
            }
        }
        ensure!(p.size > 0, "Empty binary pattern");
        if let Some(old) = previous {
            ensure!(p.size == old.size, "Binary scan width changed")
        }
        Ok(p)
    }
}
