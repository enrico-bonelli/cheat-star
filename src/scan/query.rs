//! CE-compatible range queries. Session input is a bounded, single-mapping
//! snapshot. Never expose a process handle to Lua or reuse another PID's hits.
use super::{
    MemoryImage, Process, Progress, Session, Source,
    offline::{Budget, Request, Results},
};
use anyhow::{Result, ensure};
use std::ops::Range;

pub struct Matches {
    prior: Results,
    process: Option<Process>,
    range: Range<u64>,
    pub rows: Vec<Match>,
}
#[derive(Debug, serde::Serialize, PartialEq, Eq)]
pub struct Match {
    pub address: u64,
    pub bit: Option<u8>,
    pub value: String,
}

impl MemoryImage {
    pub fn query(
        &self,
        request: Request,
        previous: Option<&Matches>,
        progress: &Progress,
    ) -> Result<Matches> {
        self.query_in(request, previous, progress, None)
    }
    fn query_in(
        &self,
        request: Request,
        previous: Option<&Matches>,
        progress: &Progress,
        process: Option<Process>,
    ) -> Result<Matches> {
        progress.check()?;
        let range = request.range.clone();
        if let Some(old) = previous {
            ensure!(
                old.process == process && old.range == range,
                "Refine the original target and interval"
            );
        }
        let prior = self.search(
            request,
            previous.map(|old| &old.prior),
            &mut Budget::cancellable(progress),
        )?;
        let rows = prior
            .addresses
            .iter()
            .enumerate()
            .map(|(i, &address)| {
                progress.check()?;
                Ok(Match {
                    address,
                    bit: prior.bit(i)?,
                    value: prior.value(self, i)?,
                })
            })
            .collect::<Result<_>>()?;
        progress.check()?;
        Ok(Matches {
            prior,
            process,
            range,
            rows,
        })
    }
}
impl Session {
    pub fn query(
        &self,
        request: Request,
        previous: Option<&Matches>,
        progress: &Progress,
    ) -> Result<Matches> {
        progress.check()?;
        self.process.check()?;
        let span = &request.range;
        ensure!(
            !span.is_empty() && span.end - span.start <= 4 * 1024 * 1024,
            "Select 1 byte to 4 MiB"
        );
        let region = super::readable(&self.process.maps()?)
            .find(|r| r.span.start <= span.start && r.span.end >= span.end)
            .ok_or(super::AccessError::Missing(span.start))?;
        let mut bytes = vec![0; (span.end - span.start) as usize];
        for (i, buf) in bytes.chunks_mut(super::BLOCK).enumerate() {
            progress.check()?;
            self.memory
                .fill(buf, span.start + (i * super::BLOCK) as u64)
                .map_err(|e| {
                    super::access::classify_at(e.into(), span.start + (i * super::BLOCK) as u64)
                })?;
        }
        let image = MemoryImage::captured(span.clone(), bytes, region.flags, region.kind);
        let matches = image.query_in(request, previous, progress, Some(self.process.clone()))?;
        self.process.check()?;
        Ok(matches)
    }
}

impl Matches {
    /// An attached result retains its scanned layout even if the form has
    /// since changed. Arrays and bit fields may still be opened as bytes.
    pub fn live_address(&self, index: usize) -> Option<crate::Address> {
        self.process.as_ref()?;
        let location = self.rows.get(index)?.address;
        let kind = self.prior.kind.unwrap_or(super::Kind::U8);
        let bytes = if self.prior.kind.is_some() {
            self.prior.width
        } else {
            1
        };
        (location != 0).then_some(crate::Address {
            location,
            kind,
            bytes,
        })
    }
}
