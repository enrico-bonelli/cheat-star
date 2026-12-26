//! A block may be short. Exact reads retry short reads and never fill holes.
use super::{Filter, MemoryImage, Process, Progress, ScanOptions, Snapshot, search};
use anyhow::{Result, ensure};
use std::{fs::File, io, os::unix::fs::FileExt};

pub(super) trait Source: Sync {
    fn chunk(&self, out: &mut [u8], at: u64) -> io::Result<usize>;
    fn fill(&self, mut out: &mut [u8], mut at: u64) -> io::Result<()> {
        while !out.is_empty() {
            match self.chunk(out, at) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => {
                    at = at
                        .checked_add(n as u64)
                        .ok_or(io::ErrorKind::InvalidInput)?;
                    out = &mut out[n..];
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}
impl Source for File {
    fn chunk(&self, out: &mut [u8], at: u64) -> io::Result<usize> {
        self.read_at(out, at)
    }
}
impl Source for MemoryImage {
    fn chunk(&self, out: &mut [u8], at: u64) -> io::Result<usize> {
        let data = self
            .available(at)
            .ok_or_else(|| io::Error::from_raw_os_error(5))?;
        let n = data.len().min(out.len());
        out[..n].copy_from_slice(&data[..n]);
        Ok(n)
    }
}
impl MemoryImage {
    /// Native scanner semantics, preserving segment boundaries. CE-style
    /// searches with decimal rounding use query() instead.
    pub fn scan(
        &self,
        before: Option<&Snapshot>,
        filter: Filter,
        progress: &Progress,
        options: impl Into<ScanOptions>,
    ) -> Result<Snapshot> {
        ensure!(
            before.is_none_or(|s| s.process.is_none()),
            "Expected an image snapshot"
        );
        let ranges = self
            .regions
            .iter()
            .map(|(r, _, _)| r.clone())
            .collect::<Vec<_>>();
        let result = search(
            self,
            None::<Process>,
            &ranges,
            before,
            filter,
            progress,
            options,
        )?;
        progress.check()?;
        Ok(result)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    struct Short;
    impl Source for Short {
        fn chunk(&self, b: &mut [u8], at: u64) -> io::Result<usize> {
            if at >= 4 {
                return Ok(0);
            }
            b[0] = [40, 0, 0, 0][at as usize];
            Ok(1)
        }
    }
    #[test]
    fn one_byte_reads_form_one_word_but_never_cross_a_mapping() {
        let mut bytes = [0; 4];
        Short.fill(&mut bytes, 0).unwrap();
        assert_eq!(bytes, 40u32.to_le_bytes());
        assert!(Short.fill(&mut bytes, 1).is_err());
        for (ranges, count) in [(vec![0..2, 2..4], 0), (std::iter::once(0..4).collect(), 1)] {
            let s = search(
                &Short,
                None,
                &ranges,
                None,
                Filter::exact(super::super::Kind::U32, "40").unwrap(),
                &Progress::default(),
                1,
            )
            .unwrap();
            assert_eq!(s.count(), count);
        }
    }
}
