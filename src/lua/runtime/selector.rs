//! A qualified selector refers to the original document order for this run.
//! Both coordinates must match. Never fall back to another entry with the same ID.
use super::Table;
use anyhow::{Context, Result, ensure};
use std::str::FromStr;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecordSelector {
    pub id: u32,
    pub entry: Option<usize>,
}

impl From<u32> for RecordSelector {
    fn from(id: u32) -> Self {
        Self { id, entry: None }
    }
}

impl FromStr for RecordSelector {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        let decimal = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        let (id, entry) = match s.split_once('@') {
            Some((id, i)) => {
                ensure!(decimal(i), "Expected a decimal entry index");
                (id, Some(i.parse()?))
            }
            None => (s, None),
        };
        ensure!(decimal(id), "Expected a decimal record ID");
        Ok(Self {
            id: id.parse()?,
            entry,
        })
    }
}

impl RecordSelector {
    pub(super) fn resolve(self, table: &Table) -> Result<(usize, u32)> {
        let id = self.id;
        let matches = |r: &crate::Entry| r.id.trim().parse::<u32>() == Ok(id);
        if let Some(i) = self.entry {
            ensure!(
                table.entries.get(i).is_some_and(matches),
                "Selector {id}@{i} does not match the table"
            );
            return Ok((i, id));
        }
        let mut found = table
            .entries
            .iter()
            .enumerate()
            .filter(|(_, r)| matches(r))
            .map(|(i, _)| i);
        let index = found
            .next()
            .with_context(|| format!("Record ID not found: {id}"))?;
        if let Some(other) = found.next() {
            anyhow::bail!(
                "Ambiguous record ID {id}. Use ID@ENTRY, for example {id}@{index} or {id}@{other}"
            );
        }
        Ok((index, id))
    }
}
