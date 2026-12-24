//! Byte arrays and bit fields are interpreted only inside the offline Lua runtime.
use crate::{record::Packed, scan::MemoryImage};
use anyhow::{Context, Result, ensure};
use std::fmt::Write;

impl Packed {
    pub(super) fn install(self, lua: &mlua::Lua, row: &mlua::Table) -> mlua::Result<()> {
        let props = lua.create_table()?;
        match self {
            Self::Bytes { size, hex } => {
                props.set("Size", size)?;
                row.set("ShowAsHex", hex)?;
                row.set("Aob", props)?;
            }
            Self::Bits {
                start,
                size,
                binary,
            } => {
                props.set("Size", size)?;
                props.set("Startbit", start)?;
                row.set("ShowAsBinary", binary)?;
                row.set("Binary", props)?;
            }
        }
        Ok(())
    }

    pub(super) fn from_row(row: &mlua::Table) -> mlua::Result<Option<Self>> {
        match row.raw_get::<Option<u8>>("Type")? {
            Some(8) => {
                let props: mlua::Table = row.raw_get("Aob")?;
                Ok(Some(Self::Bytes {
                    size: props.get("Size")?,
                    hex: row.raw_get("ShowAsHex")?,
                }))
            }
            Some(9) => {
                let props: mlua::Table = row.raw_get("Binary")?;
                Ok(Some(Self::Bits {
                    start: props.get("Startbit")?,
                    size: props.get("Size")?,
                    binary: row.raw_get("ShowAsBinary")?,
                }))
            }
            _ => Ok(None),
        }
    }

    fn span(self, image: &MemoryImage, at: u64) -> Result<&[u8]> {
        let count = match self {
            Self::Bytes { size, .. } => {
                ensure!((1..=4096).contains(&size), "Invalid byte array size");
                size
            }
            Self::Bits { start, size, .. } => {
                ensure!(
                    start < 8 && (1..=64).contains(&size),
                    "Invalid binary layout"
                );
                (start + size).div_ceil(8)
            }
        };
        image
            .bytes(at, count)
            .with_context(|| format!("Missing image bytes at {at:X}"))
    }

    pub(super) fn value(self, image: &MemoryImage, at: u64) -> Result<(String, Option<String>)> {
        let bytes = self.span(image, at)?;
        match self {
            Self::Bytes { hex, .. } => {
                let mut out = String::new();
                for b in bytes {
                    if !out.is_empty() {
                        out.push(' ');
                    }
                    if hex {
                        write!(out, "{b:02X}")?;
                    } else {
                        write!(out, "{b}")?;
                    }
                }
                Ok((out, (bytes.len() == 1).then(|| bytes[0].to_string())))
            }
            Self::Bits {
                start,
                size,
                binary,
            } => {
                let n = ((word(bytes) >> start) & mask(size)) as u64;
                let text = if binary {
                    format!("{n:b}")
                } else {
                    n.to_string()
                };
                Ok((text, Some((n as i64).to_string())))
            }
        }
    }

    pub(super) fn encode(
        self,
        image: &MemoryImage,
        at: u64,
        input: &str,
        numerical: bool,
    ) -> Result<Vec<u8>> {
        ensure!(input.len() <= 16384, "Oversized record value");
        let bytes = self.span(image, at)?;
        match self {
            Self::Bytes { hex, size } => {
                ensure!(!numerical, "Use Value for byte arrays");
                let mut result = Vec::with_capacity(size);
                for part in input.split_ascii_whitespace() {
                    ensure!(result.len() < size, "Too many bytes");
                    let byte = match part {
                        "?" | "??" => bytes[result.len()],
                        _ => u8::from_str_radix(part, if hex { 16 } else { 10 })
                            .context("Invalid byte")?,
                    };
                    result.push(byte);
                }
                ensure!(result.len() == size, "Byte count must match Aob.Size");
                Ok(result)
            }
            Self::Bits {
                start,
                size,
                binary,
            } => {
                let radix = if binary && !numerical { 2 } else { 10 };
                let n = if numerical && size == 64 && input.starts_with('-') {
                    input.parse::<i64>()? as u64
                } else {
                    u64::from_str_radix(input.trim(), radix).context("Invalid binary value")?
                };
                let n = u128::from(n);
                ensure!(n <= mask(size), "Value does not fit the bit field");
                let raw = (word(bytes) & !(mask(size) << start)) | (n << start);
                Ok(raw.to_le_bytes()[..bytes.len()].to_vec())
            }
        }
    }
}

// A 64-bit field beginning at bit 7 spans nine bytes.
fn word(bytes: &[u8]) -> u128 {
    let mut raw = [0; 16];
    raw[..bytes.len()].copy_from_slice(bytes);
    u128::from_le_bytes(raw)
}
fn mask(size: usize) -> u128 {
    (1u128 << size) - 1
}

#[test]
fn all_bit_positions_and_widths_match_individual_bits() {
    let source = MemoryImage::parse(br#"{"pointer_size":8,"segments":[{"address":"1000","bytes":"A5 43 FE 77 19 00 8F 81 EB"}]}"#).unwrap();
    let original = source.bytes(0x1000, 9).unwrap();
    for start in 0..8 {
        for size in 1..=64 {
            let field = Packed::Bits {
                start,
                size,
                binary: false,
            };
            let mut raw = 0u64;
            let mut expected = original.to_vec();
            for i in 0..size {
                let pos = start + i;
                let bit = (original[pos / 8] >> (pos % 8)) & 1;
                raw |= u64::from(bit) << i;
                expected[pos / 8] ^= 1 << (pos % 8);
            }
            assert_eq!(field.value(&source, 0x1000).unwrap().0, raw.to_string());
            let flipped = !raw & (u64::MAX >> (64 - size));
            let patch = field
                .encode(&source, 0x1000, &flipped.to_string(), true)
                .unwrap();
            let mut image = source.clone();
            image.replace(0x1000, &patch).unwrap();
            assert_eq!(image.bytes(0x1000, 9).unwrap(), expected);
        }
    }
}
