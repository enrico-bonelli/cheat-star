//! Conservative, static review of mixed records whose first rejection is alloc.
//! No symbol values, source operands or executable plans leave this pass.
use super::{Finding, Record, SymbolLinks, Table};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AllocationClass {
    Invalid,
    Native,
    Opaque,
    Unresolved,
    Declarations,
    Data,
}

#[derive(Debug, Serialize)]
pub struct LocalAllocation {
    pub line: usize,
    pub bytes: usize,
    pub dealloc_line: Option<usize>,
    /// Exclusive high-water mark of confirmed data rows, not a sum of writes.
    pub data_end: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct AllocationReview {
    pub class: AllocationClass,
    pub locals: Vec<LocalAllocation>,
    pub global_count: usize,
    pub declared_bytes: u64,
    pub data_rows: usize,
    pub unplaced_rows: usize,
    pub out_of_bounds_rows: usize,
    pub unknown_alignments: usize,
    pub exports: usize,
    pub external_symbols: usize,
    pub unresolved_symbols: usize,
    pub lifecycle_warnings: BTreeMap<&'static str, usize>,
    pub first_declaration_valid: bool,
    pub next_blocker: Option<Finding>,
}

impl Record {
    pub(crate) fn review_allocations(
        &self,
        table: &Table,
        links: &BTreeMap<String, SymbolLinks>,
        first: usize,
    ) -> AllocationReview {
        let mut locals: BTreeMap<_, _> = self
            .allocations
            .values()
            .filter(|a| !a.global)
            .map(|a| {
                (
                    a.line,
                    LocalAllocation {
                        line: a.line,
                        bytes: a.bytes,
                        dealloc_line: a.dealloc_line,
                        data_end: None,
                    },
                )
            })
            .collect();
        let global_count = self.allocations.len() - locals.len();
        let first_declaration_valid = locals.contains_key(&first);
        let mut unplaced_rows = 0;
        let mut out_of_bounds_rows = 0;
        for data in &self.data {
            let at = data
                .position
                .as_ref()
                .and_then(|pos| self.allocation_offset(&pos.base, pos.offset));
            let Some((allocation, start)) = at.filter(|(a, _)| !a.global) else {
                unplaced_rows += 1;
                continue;
            };
            let end = start + data.width as i128 * data.count as i128;
            if start < 0 || end > allocation.bytes as i128 {
                out_of_bounds_rows += 1;
                continue;
            }
            if let Some(local) = locals.get_mut(&allocation.line) {
                local.data_end = Some(local.data_end.unwrap_or(0).max(end as usize));
            }
        }

        // Count distinct named references, including exports and unplaced labels.
        // Another record's declaration does not prove that the name is live.
        let names: BTreeSet<_> = self
            .exports
            .keys()
            .chain(self.labels.keys())
            .chain(self.data.iter().flat_map(|d| d.references.iter()))
            .chain(
                self.data
                    .iter()
                    .filter_map(|d| d.position.as_ref().map(|pos| &pos.base))
                    .filter(|name| !name.bytes().all(|c| c.is_ascii_hexdigit())),
            )
            .chain(self.checks.iter().filter_map(|c| c.base.as_ref()))
            .chain(&self.opaque_references)
            .collect();
        let mut external_symbols = 0;
        let mut unresolved_symbols = 0;
        for name in names {
            if self.allocation_offset(name, 0).is_some() || table.symbols.contains_key(name) {
                continue;
            }
            if !self.local(name)
                && links.get(name).is_some_and(|link| {
                    link.providers.len() == 1 && link.providers[0] != self.entry
                })
            {
                external_symbols += 1;
            } else {
                unresolved_symbols += 1;
            }
        }
        let unknown_alignments = self
            .alignments
            .iter()
            .filter(|a| a.padding.is_none())
            .count();
        // Positive evidence only. Unrecognized syntax never qualifies as data.
        const MNEMONICS: &[&str] = &[
            "mov", "movss", "movzx", "movsx", "lea", "jmp", "call", "ret", "nop", "push", "pop",
            "pushfq", "popfq", "add", "sub", "imul", "xor", "cmp", "test", "jne", "je",
        ];
        let native = self
            .unsupported_operations
            .keys()
            .any(|op| MNEMONICS.contains(&op.as_str()));
        let class = if !first_declaration_valid || self.errors > 0 || out_of_bounds_rows > 0 {
            AllocationClass::Invalid
        } else if native {
            AllocationClass::Native
        } else if self.unsupported > 0
            || !self.pattern_symbols.is_empty()
            || global_count > 0
            || self.checks.iter().any(|c| c.operation == "readmem")
        {
            AllocationClass::Opaque
        } else if unplaced_rows + unknown_alignments + external_symbols + unresolved_symbols > 0 {
            AllocationClass::Unresolved
        } else if self.data.is_empty() {
            AllocationClass::Declarations
        } else {
            AllocationClass::Data
        };
        let next_blocker = if first_declaration_valid {
            table.entries[self.entry]
                .script
                .as_deref()
                .and_then(|source| {
                    table.next_after_alloc(source, &locals.keys().copied().collect())
                })
        } else {
            None
        };
        AllocationReview {
            class,
            declared_bytes: locals.values().map(|a| a.bytes as u64).sum(),
            locals: locals.into_values().collect(),
            global_count,
            data_rows: self.data.len(),
            unplaced_rows,
            out_of_bounds_rows,
            unknown_alignments,
            exports: self.exports.len(),
            external_symbols,
            unresolved_symbols,
            lifecycle_warnings: self.lifecycle.counts.clone(),
            first_declaration_valid,
            next_blocker,
        }
    }
}
