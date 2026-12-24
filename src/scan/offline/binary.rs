//! Multiple results may share one byte address. Retain the starting bit
//! and snapshot only the selected bits, independent of neighboring fields.
use super::{Budget, MemoryImage, Request, Results};
use anyhow::{Context, Result, bail, ensure};

pub(super) struct Fields {
    size: usize,
    decimal: bool,
    pub(super) starts: Vec<u8>,
}

impl Fields {
    fn span(&self, bit: u8) -> usize {
        (self.size + usize::from(bit)).div_ceil(8)
    }

    fn extract(&self, bytes: &[u8], bit: u8) -> u64 {
        // A 64-bit field starting at bit 7 occupies nine bytes.
        let mut word = [0u8; 16];
        word[..bytes.len()].copy_from_slice(bytes);
        ((u128::from_le_bytes(word) >> bit) & ((1u128 << self.size) - 1)) as u64
    }

    pub(super) fn value(&self, image: &MemoryImage, at: u64, index: usize) -> Result<String> {
        let bit = self.starts[index];
        let bytes = image
            .bytes(at, self.span(bit))
            .context("Missing binary field")?;
        let n = self.extract(bytes, bit);
        Ok(if self.decimal {
            n.to_string()
        } else {
            format!("{n:0width$b}", width = self.size)
        })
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

impl MemoryImage {
    pub(super) fn search_bits(
        &self,
        r: &Request,
        previous: Option<&Results>,
        budget: &mut Budget,
    ) -> Result<Results> {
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
        let mut fields = Fields {
            size,
            decimal,
            starts: Vec::new(),
        };
        let mut result = Results::new(None, 8);
        let mut visit = |at: u64, bytes: &[u8], bit: u8, old: u64| -> Result<bool> {
            budget.charge(1)?;
            let Some(data) = bytes.get(..fields.span(bit)) else {
                return Ok(false);
            };
            let n = fields.extract(data, bit);
            let found = match &pattern {
                Some(p) => n & p.mask == p.bits,
                None => match r.option {
                    5 => n > old,
                    7 => n < old,
                    9 => n != old,
                    10 => n == old,
                    _ => unreachable!(),
                },
            };
            if found {
                result.push(at, &n.to_le_bytes(), 1, budget)?;
                fields.starts.push(bit);
            }
            Ok(found && r.first_only)
        };
        if let (Some(old), Some(layout)) = (previous, prior) {
            for ((&at, &bit), sample) in old
                .addresses
                .iter()
                .zip(&layout.starts)
                .zip(old.samples.as_chunks::<8>().0)
            {
                let bytes = self
                    .bytes(at, layout.span(bit))
                    .context("Missing binary field")?;
                if visit(at, bytes, bit, u64::from_le_bytes(*sample))? {
                    break;
                }
            }
        } else {
            self.walk(r, size.div_ceil(8), |at, bytes| {
                for bit in 0..8 {
                    if visit(at, bytes, bit, 0)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            })?;
        }
        result.fields = Some(fields);
        Ok(result)
    }
}
