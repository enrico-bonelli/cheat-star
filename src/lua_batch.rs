//! Aggregate unresolved direct calls. Classify each table independently so a
//! helper in one game's initializer never masks a gap in another table.
use anyhow::{Context, Result, ensure};
use cheat_star::{
    Table,
    lua::{Availability, CallSite},
};
use serde::Serialize;
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Serialize, Default)]
pub struct Batch {
    calls: usize,
    unresolved_calls: usize,
    virtual_calls: usize,
    pub errors: usize,
    tables: Vec<Summary>,
    unresolved: Vec<Gap>,
    virtual_globals: BTreeMap<String, usize>,
}

#[derive(Serialize)]
struct Summary {
    path: PathBuf,
    chunks: usize,
    literal_id_calls: usize,
    missing_record_ids: Vec<u32>,
    ambiguous_record_ids: Vec<u32>,
    reference_index_partial: bool,
    errors: usize,
    calls: usize,
    unresolved_calls: usize,
    virtual_calls: usize,
}

#[derive(Serialize)]
struct Gap {
    name: String,
    calls: usize,
    tables: usize,
    first_table: usize,
    example: CallSite,
}

pub fn audit(paths: impl Iterator<Item = PathBuf>) -> Result<Batch> {
    let mut batch = Batch::default();
    let mut gaps = BTreeMap::<String, Gap>::new();
    for (index, path) in paths.enumerate() {
        let report = Table::open(&path)
            .and_then(|t| t.audit_lua())
            .with_context(|| path.display().to_string())?;
        let errors = report.syntax.errors.len();
        batch.calls += report.calls;
        batch.unresolved_calls += report.unresolved_calls;
        batch.errors += errors;
        batch.virtual_calls += report.virtual_calls;
        batch.tables.push(Summary {
            path,
            chunks: report.syntax.table_chunks + report.syntax.embedded_chunks,
            literal_id_calls: report.record_references.values().map(|r| r.calls).sum(),
            missing_record_ids: report
                .record_references
                .iter()
                .filter_map(|(&id, r)| r.matching_entries.is_empty().then_some(id))
                .collect(),
            ambiguous_record_ids: report
                .record_references
                .iter()
                .filter_map(|(&id, r)| (r.matching_entries.len() > 1).then_some(id))
                .collect(),
            reference_index_partial: report.reference_index_partial,
            errors,
            calls: report.calls,
            unresolved_calls: report.unresolved_calls,
            virtual_calls: report.virtual_calls,
        });
        for global in report.globals {
            if global.availability == Availability::Virtual {
                *batch.virtual_globals.entry(global.name).or_default() += global.calls;
                continue;
            }
            if global.availability != Availability::Unresolved {
                continue;
            }
            let gap = gaps.entry(global.name.clone()).or_insert_with(|| Gap {
                name: global.name,
                calls: 0,
                tables: 0,
                first_table: index,
                example: global
                    .examples
                    .into_iter()
                    .next()
                    .expect("a counted call has a site"),
            });
            gap.calls += global.calls;
            gap.tables += 1;
            ensure!(gaps.len() <= 65536, "Too many unresolved Lua globals");
        }
    }
    batch.unresolved = gaps.into_values().collect();
    batch
        .unresolved
        .sort_by_key(|g| std::cmp::Reverse((g.calls, g.tables)));
    Ok(batch)
}
