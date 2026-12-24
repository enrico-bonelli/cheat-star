//! Validate exact pointers in supplied images only. Each root has at most
//! one successor. A second capture rejects incidental matches after relocation.
use super::MemoryImage;
use anyhow::{Result, ensure};
use std::collections::BTreeSet;

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct Chain {
    pub root: u64,
    pub depth: usize,
    pub expression: String,
}
impl MemoryImage {
    fn distance(&self, mut at: u64, target: u64, depth: usize) -> Option<usize> {
        let mut seen = BTreeSet::from([at]);
        for step in 1..=depth {
            let mut raw = [0; 8];
            raw[..self.width].copy_from_slice(self.bytes(at, self.width)?);
            at = u64::from_le_bytes(raw);
            if !seen.insert(at) {
                return None;
            }
            if at == target {
                return Some(step);
            }
        }
        None
    }
    /// Return only roots whose chain of the same length reaches each given target.
    pub fn verified_chains(
        &self,
        roots: &[u64],
        target: u64,
        other: &Self,
        moved: u64,
        depth: usize,
    ) -> Result<Vec<Chain>> {
        ensure!(self.width == other.width, "Pointer width changed");
        ensure!(
            target != moved && self.bytes(target, 1).is_some() && other.bytes(moved, 1).is_some(),
            "Expected two mapped, distinct targets"
        );
        ensure!(
            (1..=4096).contains(&roots.len()) && (1..=16).contains(&depth),
            "Expected 1..4096 roots and 1..16 levels"
        );
        let roots: BTreeSet<_> = roots.iter().copied().collect();
        Ok(roots
            .into_iter()
            .filter_map(|root| {
                let n = self.distance(root, target, depth)?;
                (other.distance(root, moved, n) == Some(n)).then(|| Chain {
                    root,
                    depth: n,
                    expression: format!("{}{root:X}{}", "[".repeat(n), "]".repeat(n)),
                })
            })
            .collect())
    }
}
