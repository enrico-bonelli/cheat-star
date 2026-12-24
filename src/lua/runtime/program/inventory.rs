//! Compile-only checks on each original hotkey owner. A successful check does
//! not resolve target addresses, dispatch input, or execute the initializer.
use super::{AaBlocker, Plan, RecordSelector, Session, Table, compile};
use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Serialize, Default)]
pub struct HotkeyCheck {
    pub bindings: usize,
    pub prepared: usize,
    pub ambiguous_bindings: usize,
    /// Number of bindings affected by each first rejected AA operation.
    pub aa_blockers: BTreeMap<String, usize>,
    pub initializer_error: Option<String>,
    pub owners: Vec<HotkeyOwner>,
}

#[derive(Debug, Serialize)]
pub struct HotkeyOwner {
    pub entry: usize,
    pub id: Option<u32>,
    pub selector: Option<String>,
    pub description: String,
    pub duplicate_id: bool,
    pub bindings: usize,
    pub requires_memory: bool,
    pub requires_simulation: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aa_blocker: Option<AaBlocker>,
    pub error: Option<String>,
}

impl Table {
    pub fn check_hotkeys(&self) -> Result<HotkeyCheck> {
        let lua = super::super::vm()?;
        let mut report = HotkeyCheck::default();
        for init in self.lua_initializers() {
            if let Err(e) = compile(&lua, init) {
                report.initializer_error = Some(if self.lua_tabs().is_empty() {
                    e.to_string()
                } else {
                    format!("Table block at line {}: {e}", init.first_line)
                });
                break;
            }
        }
        let mut counts = BTreeMap::new();
        for row in &self.entries {
            if let Ok(id) = row.id.trim().parse::<u32>() {
                *counts.entry(id).or_insert(0usize) += 1;
            }
        }
        for (entry, row) in self.entries.iter().enumerate() {
            let Some(list) = row.hotkeys.as_ref().filter(|v| !v.is_empty()) else {
                continue;
            };
            let id = row.id.trim().parse::<u32>().ok();
            let duplicate_id = id.is_some_and(|id| counts[&id] > 1);
            let requires_simulation = list.iter().any(|b| matches!(b.action, Some(5..=7)));
            let mut requires_memory = requires_simulation;
            let mut check = || -> Result<()> {
                let owner = RecordSelector {
                    id: id.context("Missing or invalid record ID")?,
                    entry: Some(entry),
                };
                let plan = Plan::prepare(
                    self,
                    &Session {
                        hotkeys: &[owner],
                        simulate: true,
                        ..Session::default()
                    },
                )?;
                requires_memory |= plan.image_required_by().is_some();
                for program in plan.programs.values() {
                    for &block in &program.blocks {
                        compile(&lua, block).with_context(|| {
                            format!("{:?} block at line {}", block.phase, block.first_line)
                        })?;
                    }
                }
                Ok(())
            };
            let failure = check().err();
            let aa_blocker = failure
                .as_ref()
                .and_then(|e| e.downcast_ref::<AaBlocker>())
                .cloned();
            if let Some(blocker) = &aa_blocker {
                *report
                    .aa_blockers
                    .entry(blocker.finding.operation.clone())
                    .or_default() += list.len();
            }
            let error = failure.map(|e| format!("{e:#}"));
            report.bindings += list.len();
            if duplicate_id {
                report.ambiguous_bindings += list.len();
            }
            if error.is_none() && report.initializer_error.is_none() {
                report.prepared += list.len();
            }
            report.owners.push(HotkeyOwner {
                entry,
                id,
                selector: id.map(|id| format!("{id}@{entry}")),
                description: row.description.value.chars().take(256).collect(),
                duplicate_id,
                bindings: list.len(),
                requires_memory,
                requires_simulation,
                aa_blocker,
                error,
            });
        }
        Ok(report)
    }
}
