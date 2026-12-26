//! Opt-in bounded memory writes to a live same-user Linux process.
use super::{AccessError, AccessMode, DisplayMode, Kind, Session, Watch};
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeMap, io::ErrorKind, os::unix::fs::FileExt};

pub const MAX_WRITE: usize = 64 * 1024;

/// Controls which writable memory mappings `Session` writes may target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WritePolicy {
    /// Conservative default: allow writes only into private, non-executable
    /// writable data mappings (`rw-p`), excluding executable (`rwxp`/`rwxs`)
    /// and shared (`rw-s`) mappings.
    #[default]
    PrivateData,
    /// Policy of the desktop: private mappings that the game itself can write
    /// (`rw-p`, `rwxp`). Wine makes nearly all memory of old games executable,
    /// because they do not declare support for NX, so their data is `rwxp`.
    PrivateWritable,
    /// Opt-in policy for Auto Assembler code patching & rollback: allows
    /// private mappings (`rw-p`, `r-xp`, `rwxp`) while still excluding shared
    /// mappings (`rw-s`, `r-xs`, `rwxs`) and `/dev/` paths.
    CodePatch,
    /// Explicitly allow writes into any readable+writable mapping (`rw-p`,
    /// `rwxp`, `rw-s`, `rwxs`), excluding device paths under `/dev/`.
    AllWritable,
}

fn write_loop(
    address: u64,
    bytes: &[u8],
    mut write_chunk: impl FnMut(&[u8], u64) -> std::io::Result<usize>,
) -> Result<()> {
    let mut written = 0;
    while written < bytes.len() {
        let at = address + written as u64;
        match write_chunk(&bytes[written..], at) {
            Ok(0) => {
                let err = anyhow::Error::new(AccessError::Closed);
                if written > 0 {
                    return Err(err.context(AccessError::PartialWrite {
                        address,
                        written,
                        total: bytes.len(),
                    }));
                }
                return Err(err);
            }
            Ok(n) => written += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => {
                let err = super::access::classify_at(e.into(), at);
                if written > 0 {
                    return Err(err.context(AccessError::PartialWrite {
                        address,
                        written,
                        total: bytes.len(),
                    }));
                }
                return Err(err);
            }
        }
    }
    Ok(())
}

impl Session {
    /// Write raw bytes into a single eligible writable mapping of the attached
    /// process using the session's configured [`WritePolicy`] (default:
    /// [`WritePolicy::PrivateData`]).
    /// Requires an explicit `AccessMode::ReadWrite` session.
    pub fn write_bytes(&self, address: u64, bytes: &[u8]) -> Result<()> {
        self.write_bytes_with_policy(address, bytes, self.write_policy)
    }

    /// Write raw bytes into a single writable mapping permitted by `policy`.
    /// Requires an explicit `AccessMode::ReadWrite` session.
    pub fn write_bytes_with_policy(
        &self,
        address: u64,
        bytes: &[u8],
        policy: WritePolicy,
    ) -> Result<()> {
        self.write_checked(address, bytes, policy, None).map(|_| ())
    }

    /// Reject a stale sample immediately before writing. This checks for
    /// changes but is not an atomic compare-and-swap against a running process.
    pub fn write_bytes_if_unchanged(
        &self,
        address: u64,
        expected: &[u8],
        bytes: &[u8],
    ) -> Result<bool> {
        self.write_bytes_if_unchanged_with_policy(address, expected, bytes, self.write_policy)
    }

    pub(crate) fn write_bytes_if_unchanged_with_policy(
        &self,
        address: u64,
        expected: &[u8],
        bytes: &[u8],
        policy: WritePolicy,
    ) -> Result<bool> {
        ensure!(expected.len() == bytes.len(), "Mismatched sample length");
        self.write_checked(address, bytes, policy, Some(expected))
    }

    fn write_checked(
        &self,
        address: u64,
        bytes: &[u8],
        policy: WritePolicy,
        expected: Option<&[u8]>,
    ) -> Result<bool> {
        ensure!(self.mode == AccessMode::ReadWrite, AccessError::ReadOnly);
        ensure!(
            !bytes.is_empty() && bytes.len() <= MAX_WRITE,
            "Write size must be 1–{MAX_WRITE} bytes"
        );
        let end = address
            .checked_add(bytes.len() as u64)
            .context("Address overflow")?;
        self.process.check()?;
        let maps = self.process.maps()?;
        let ranges = super::writable_ranges(&maps, policy);
        let index = ranges.partition_point(|r| r.end <= address);
        let in_policy = address != 0
            && ranges
                .get(index)
                .is_some_and(|r| r.start <= address && end <= r.end);
        let in_owned_cave = !in_policy
            && policy == WritePolicy::PrivateData
            && self.in_remote_allocation(address, end)
            && super::is_private_writable_cave(&maps, address, end);
        ensure!(in_policy || in_owned_cave, AccessError::Missing(address));
        if let Some(expected) = expected {
            let mut current = vec![0; expected.len()];
            super::Source::fill(&self.memory, &mut current, address)
                .map_err(|e| super::access::classify_at(e.into(), address))?;
            if current != expected {
                self.process.check()?;
                return Ok(false);
            }
        }
        write_loop(address, bytes, |chunk, at| self.memory.write_at(chunk, at))?;
        if let Err(err) = self.process.check() {
            return Err(err.context(AccessError::PartialWrite {
                address,
                written: bytes.len(),
                total: bytes.len(),
            }));
        }
        Ok(true)
    }

    /// Check whether `[address, address + count)` lies inside a single
    /// writable mapping allowed by `policy`.
    pub(crate) fn can_write_span_with_policy(
        &self,
        address: u64,
        count: usize,
        policy: WritePolicy,
    ) -> Result<bool> {
        if self.mode != AccessMode::ReadWrite || address == 0 || count == 0 || count > MAX_WRITE {
            return Ok(false);
        }
        let Some(end) = address.checked_add(count as u64) else {
            return Ok(false);
        };
        self.process.check()?;
        let maps = self.process.maps()?;
        let ranges = super::writable_ranges(&maps, policy);
        let index = ranges.partition_point(|r| r.end <= address);
        let in_policy = ranges
            .get(index)
            .is_some_and(|r| r.start <= address && end <= r.end);
        let ok = in_policy
            || (policy == WritePolicy::PrivateData
                && self.in_remote_allocation(address, end)
                && super::is_private_writable_cave(&maps, address, end));
        self.process.check()?;
        Ok(ok)
    }

    /// Encode a value according to `kind` and write it to `address`.
    pub fn write_value(&self, address: u64, kind: Kind, value: &str) -> Result<Vec<u8>> {
        ensure!(self.mode == AccessMode::ReadWrite, AccessError::ReadOnly);
        let bytes = kind.encode(value)?;
        self.write_bytes(address, &bytes)?;
        Ok(bytes)
    }

    /// Resolve a live watch against fresh process maps (bypassing the read-only
    /// `WatchMaps` cache), encode `value` according to the watch's type and
    /// display mode, and write it.
    ///
    /// - Integer watches with `DisplayMode::Hex` parse raw hexadecimal digits
    ///   (optional `0x`, `0X`, or `$` prefix), preserving raw signed bits.
    /// - Fixed-point watches (`DisplayMode::Standard` or `DisplayMode::Whole`)
    ///   encode full decimal precision without truncating fractional digits.
    /// - Text watches (`Kind::Utf8` / `Kind::Utf16`) reject embedded NULs,
    ///   require encoded length `<= watch.bytes`, and zero-pad the buffer to the
    ///   full fixed `watch.bytes` slot so shorter writes leave no stale tail.
    pub fn write_watch(
        &self,
        watch: &Watch,
        symbols: &BTreeMap<String, u64>,
        value: &str,
    ) -> Result<(u64, Vec<u8>)> {
        ensure!(self.mode == AccessMode::ReadWrite, AccessError::ReadOnly);
        if let Some(packed) = watch.packed {
            let size = packed.byte_count()?;
            ensure!(size == watch.bytes, "Invalid data size");
            let address = self.resolve_watch_fresh(watch, symbols)?;
            let current = self.read_bytes(address, size)?;
            let bytes = packed.encode_with_current(&current, value)?;
            self.write_bytes(address, &bytes)?;
            return Ok((address, bytes));
        }
        let bytes = encode_watch_value(watch, value)?;
        let address = self.resolve_watch_fresh(watch, symbols)?;
        self.write_bytes(address, &bytes)?;
        Ok((address, bytes))
    }
}

fn encode_watch_value(watch: &Watch, value: &str) -> Result<Vec<u8>> {
    if watch.kind.text() {
        ensure!(
            !value.contains('\0'),
            "Text value cannot contain embedded NUL"
        );
        ensure!(
            (1..=4096).contains(&watch.bytes)
                && (watch.kind != Kind::Utf16 || watch.bytes.is_multiple_of(2)),
            "Invalid data size"
        );
        let mut encoded = if value.is_empty() {
            Vec::new()
        } else {
            watch.kind.encode(value)?
        };
        ensure!(
            encoded.len() <= watch.bytes,
            "Encoded text exceeds watch length ({} bytes)",
            watch.bytes
        );
        encoded.resize(watch.bytes, 0);
        return Ok(encoded);
    }
    if watch.display == DisplayMode::Hex && watch.kind.is_integer() {
        return watch.kind.encode_hex(value);
    }
    watch.kind.encode(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Table;
    use std::io;

    #[test]
    fn write_loop_reports_partial_write_on_mid_buffer_failure() {
        let mut calls = 0usize;
        let err = write_loop(0x2000, &[1, 2, 3, 4, 5, 6, 7, 8], |chunk, at| {
            calls += 1;
            match calls {
                1 => {
                    assert_eq!(at, 0x2000);
                    assert_eq!(chunk.len(), 8);
                    Ok(3)
                }
                2 => {
                    assert_eq!(at, 0x2003);
                    Err(io::Error::from(ErrorKind::Interrupted))
                }
                3 => {
                    assert_eq!(at, 0x2003);
                    Err(io::Error::from_raw_os_error(5))
                }
                _ => unreachable!(),
            }
        })
        .unwrap_err();
        assert_eq!(
            err.downcast_ref::<AccessError>(),
            Some(&AccessError::PartialWrite {
                address: 0x2000,
                written: 3,
                total: 8,
            })
        );
        assert_eq!(
            err.downcast_ref::<AccessError>().unwrap().code(),
            "partial_write"
        );
        let msg = format!("{err:#}");
        assert!(
            msg.contains("Partial write at 2000: 3 of 8 bytes written")
                && msg.contains("Outside readable game data at 2003"),
            "{msg}"
        );

        // Ok(0) after writing some bytes also reports PartialWrite wrapping Closed.
        let mut step = 0usize;
        let eof_err = write_loop(0x3000, &[9, 8, 7, 6], |_, _| {
            step += 1;
            if step == 1 { Ok(2) } else { Ok(0) }
        })
        .unwrap_err();
        assert_eq!(
            eof_err.downcast_ref::<AccessError>(),
            Some(&AccessError::PartialWrite {
                address: 0x3000,
                written: 2,
                total: 4,
            })
        );
        assert!(
            eof_err
                .chain()
                .any(|c| c.downcast_ref::<AccessError>() == Some(&AccessError::Closed))
        );

        // Failure at 0 bytes written returns the classified error directly (not PartialWrite).
        let zero_err =
            write_loop(0x4000, &[1, 2], |_, _| Err(io::Error::from_raw_os_error(5))).unwrap_err();
        assert_eq!(
            zero_err.downcast_ref::<AccessError>(),
            Some(&AccessError::Missing(0x4000))
        );
    }

    #[test]
    fn write_policy_filters_shared_and_executable_mappings_by_default() {
        let maps = "\
1000-2000 rw-p 0 00:00 0 [heap]
2000-3000 r--p 0 00:00 0
3000-4000 rw-s 0 00:00 0 /tmp/shared
4000-5000 rwxp 0 00:00 0 [jit]
5000-6000 rwxs 0 00:00 0 /tmp/shared_jit
6000-7000 rw-p 0 00:00 10 /dev/example
7000-8000 r-xp 0 00:00 11 /usr/bin/game
8000-9000 r-xs 0 00:00 12 /tmp/shared_code";
        assert_eq!(
            super::super::writable_ranges(maps, WritePolicy::PrivateData),
            vec![0x1000..0x2000]
        );
        assert_eq!(
            super::super::writable_ranges(maps, WritePolicy::PrivateWritable),
            vec![0x1000..0x2000, 0x4000..0x5000]
        );
        assert_eq!(
            super::super::writable_ranges(maps, WritePolicy::CodePatch),
            vec![0x1000..0x2000, 0x4000..0x5000, 0x7000..0x8000]
        );
        assert_eq!(
            super::super::writable_ranges(maps, WritePolicy::AllWritable),
            vec![
                0x1000..0x2000,
                0x3000..0x4000,
                0x4000..0x5000,
                0x5000..0x6000
            ]
        );
    }

    #[test]
    fn encode_watch_value_respects_hex_whole_and_text_zero_padding() {
        // Hex integer watches accept raw hex with optional prefix and preserve signed bits.
        let hex_u32 = Table::parse(
            "<CheatTable><CheatEntries><CheatEntry><VariableType>4 Bytes</VariableType><ShowAsHex>1</ShowAsHex><Address>1000</Address></CheatEntry></CheatEntries></CheatTable>"
                .into(),
        )
        .unwrap()
        .watch(0)
        .unwrap();
        assert_eq!(
            encode_watch_value(&hex_u32, "28").unwrap(),
            40u32.to_le_bytes()
        );
        assert_eq!(
            encode_watch_value(&hex_u32, "0x10").unwrap(),
            16u32.to_le_bytes()
        );
        assert_eq!(
            encode_watch_value(&hex_u32, "$FF").unwrap(),
            255u32.to_le_bytes()
        );
        assert!(encode_watch_value(&hex_u32, "100000000").is_err());
        assert!(encode_watch_value(&hex_u32, "ZZ").is_err());

        let hex_i8 = Table::parse(
            "<CheatTable><CheatEntries><CheatEntry><VariableType>Byte</VariableType><ShowAsSigned>1</ShowAsSigned><ShowAsHex>1</ShowAsHex><Address>1000</Address></CheatEntry></CheatEntries></CheatTable>"
                .into(),
        )
        .unwrap()
        .watch(0)
        .unwrap();
        assert_eq!(encode_watch_value(&hex_i8, "FF").unwrap(), vec![0xFF]);
        assert!(encode_watch_value(&hex_i8, "100").is_err());

        // DisplayMode::Whole fixed-point preserves fractional digits on write.
        let whole_fp = Table::parse(
            "<CheatTable><CheatEntries><CheatEntry><VariableType>Custom</VariableType><CustomType>CK3 Whole Number</CustomType><Address>1000</Address></CheatEntry></CheatEntries></CheatTable>"
                .into(),
        )
        .unwrap()
        .watch(0)
        .unwrap();
        assert_eq!(
            encode_watch_value(&whole_fp, "12.34567").unwrap(),
            1_234_567i64.to_le_bytes()
        );

        // Text watches reject embedded NUL and zero-pad to watch.bytes.
        let utf8 = Table::parse(
            "<CheatTable><CheatEntries><CheatEntry><VariableType>String</VariableType><Length>5</Length><Address>1000</Address></CheatEntry></CheatEntries></CheatTable>"
                .into(),
        )
        .unwrap()
        .watch(0)
        .unwrap();
        assert_eq!(encode_watch_value(&utf8, "HI").unwrap(), b"HI\0\0\0");
        assert_eq!(encode_watch_value(&utf8, "").unwrap(), b"\0\0\0\0\0");
        assert!(encode_watch_value(&utf8, "HI\0X").is_err());
        assert!(encode_watch_value(&utf8, "123456").is_err());

        let utf16 = Table::parse(
            "<CheatTable><CheatEntries><CheatEntry><VariableType>String</VariableType><Length>4</Length><Unicode>1</Unicode><Address>1000</Address></CheatEntry></CheatEntries></CheatTable>"
                .into(),
        )
        .unwrap()
        .watch(0)
        .unwrap();
        assert_eq!(
            encode_watch_value(&utf16, "HI").unwrap(),
            vec![b'H', 0, b'I', 0, 0, 0, 0, 0]
        );
        assert!(encode_watch_value(&utf16, "H\0I").is_err());
    }
}
