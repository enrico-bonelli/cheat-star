//! Independent checks on each original record. Never install or call a chunk.
use super::{AaBlocker, Finding, Plan, RecordSelector, Session, Table};
use crate::{
    compat::{
        identifier,
        plan::{AllocationReview, LocalModel},
    },
    lua::{
        Block, CallSite, LocalApiReport,
        audit::{Inventory, catalog, initializer_assignments},
        compile, diagnostic_line, vm,
    },
};
use anyhow::{Result, ensure};
use mlua::Lua;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct MixedCheck {
    /// Compiled separately so a broken initializer doesn't hide record-level blockers.
    pub initializer_error: Option<Finding>,
    pub partial_records: usize,
    pub prepared_records: usize,
    /// Additional roots prepared individually with read-only local data.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_prepared_records: Option<usize>,
    pub records: Vec<MixedRecord>,
}

#[derive(Debug, Serialize)]
pub struct MixedRecord {
    pub entry: usize,
    pub selector: Option<String>,
    pub lua_blocks: usize,
    pub static_finding: Option<Finding>,
    pub preflight: Preflight,
    /// Only present when requested and the record has a ready local model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_preflight: Option<Preflight>,
    /// Direct calls in the local root. Absent for incomplete compilations.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_api: Option<LocalApiReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allocation_review: Option<AllocationReview>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_model: Option<LocalModel>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Preflight {
    Prepared { requires_memory: bool },
    AaRejected { finding: Finding },
    LuaError { finding: Finding },
    InvalidId,
    PlanError { error: String },
}

fn compile_block(lua: &Lua, block: Block<'_>) -> std::result::Result<mlua::Function, Finding> {
    compile(lua, block).map_err(|err| Finding {
        phase: block.phase,
        line: diagnostic_line(block, &err).unwrap_or(block.first_line),
        operation: "lua".into(),
        code: if matches!(err, mlua::Error::SyntaxError { .. }) {
            "syntax_error"
        } else {
            "compile_error"
        },
    })
}

fn preflight(
    table: &Table,
    lua: &Lua,
    selector: RecordSelector,
    mut local: Option<(&mut crate::compat::plan::Report, &mut Inventory)>,
) -> Result<Preflight> {
    let options = Session {
        id: Some(selector),
        ..Session::default()
    };
    let prepared = match &mut local {
        Some((aa, _)) => Plan::prepare_using(table, &options, &[selector], Some(aa)),
        None => Plan::prepare(table, &options),
    };
    let plan = match prepared {
        Ok(plan) => plan,
        Err(err) => {
            return Ok(match err.downcast::<AaBlocker>() {
                Ok(blocker) => Preflight::AaRejected {
                    finding: blocker.finding,
                },
                Err(err) => Preflight::PlanError {
                    error: err.to_string(),
                },
            });
        }
    };
    for program in plan.programs.values() {
        for &block in &program.blocks {
            let function = match compile_block(lua, block) {
                Ok(function) => function,
                Err(finding) => return Ok(Preflight::LuaError { finding }),
            };
            if let Some((_, calls)) = &mut local {
                calls.inspect(&function, block.first_line, |line| CallSite {
                    entry: selector.entry,
                    id: Some(selector.id.to_string()),
                    phase: block.phase,
                    line,
                })?;
            }
        }
    }
    Ok(Preflight::Prepared {
        requires_memory: plan.image_required_by().is_some(),
    })
}

impl Table {
    /// Inspect each mixed script as a single root, without a memory image or user code execution.
    pub fn check_mixed(&self) -> Result<MixedCheck> {
        self.inspect_mixed(false)
    }

    /// Keep the strict results and also try each ready model as a separate
    /// local-data root. Never activate a layout or install Lua functions.
    pub fn check_mixed_with_local_data(&self) -> Result<MixedCheck> {
        self.inspect_mixed(true)
    }

    fn inspect_mixed(&self, local: bool) -> Result<MixedCheck> {
        let mut aa = self.check_aa()?;
        let lua = vm()?;
        let mut local_catalog = None;
        let mut initializer = std::collections::BTreeSet::new();
        let mut initializer_error = None;
        for block in self.lua_initializers() {
            match compile_block(&lua, block) {
                Ok(function) if local => {
                    initializer.extend(initializer_assignments(&function)?);
                    ensure!(initializer.len() <= 16384, "Too many global assignments");
                }
                Ok(_) => {}
                Err(finding) => {
                    initializer_error = Some(finding);
                    initializer.clear();
                    break;
                }
            }
        }
        let mut report = MixedCheck {
            initializer_error,
            partial_records: aa.mixed_partial_records,
            prepared_records: 0,
            local_prepared_records: local.then_some(0),
            records: Vec::with_capacity(aa.mixed_records),
        };
        let mut blocks = 0;
        for pos in 0..aa.records.len() {
            let record = &aa.records[pos];
            if !record.mixed {
                continue;
            }
            blocks += record.lua_blocks;
            ensure!(blocks <= 16384, "Too many Lua blocks");
            let entry = record.entry;
            let id = self.entries[entry].id.trim().parse::<u32>().ok();
            let selector = id.map(|id| RecordSelector {
                id,
                entry: Some(entry),
            });
            let result = match selector {
                Some(selector) => preflight(self, &lua, selector, None)?,
                None => Preflight::InvalidId,
            };
            report.prepared_records += usize::from(matches!(result, Preflight::Prepared { .. }));
            let allocation_review = match &result {
                Preflight::AaRejected { finding } if finding.operation == "alloc" => {
                    Some(record.review_allocations(self, &aa.symbol_links, finding.line))
                }
                _ => None,
            };
            let local_model = allocation_review
                .as_ref()
                .and_then(|review| record.local_model(self, review));
            let mut local_api = None;
            let local_preflight = match (selector, &local_model, &mut report.local_prepared_records)
            {
                (Some(selector), Some(LocalModel::Ready(_)), Some(count)) => {
                    let mut calls = Inventory::default();
                    let outcome = preflight(self, &lua, selector, Some((&mut aa, &mut calls)))?;
                    if matches!(outcome, Preflight::Prepared { .. }) {
                        *count += 1;
                        let names = match &local_catalog {
                            Some(names) => names,
                            None => local_catalog.insert(catalog(true)?),
                        };
                        local_api = Some(calls.local_report(names, &initializer));
                    }
                    Some(outcome)
                }
                _ => None,
            };
            let record = &mut aa.records[pos];
            let mut static_finding = record.first_finding.take();
            if let Some(finding) = &mut static_finding
                && !identifier(&finding.operation)
            {
                finding.operation = "other".into();
            }
            report.records.push(MixedRecord {
                entry,
                selector: id.map(|id| format!("{id}@{entry}")),
                lua_blocks: record.lua_blocks,
                static_finding,
                preflight: result,
                local_preflight,
                local_api,
                allocation_review,
                local_model,
            });
        }
        Ok(report)
    }
}
