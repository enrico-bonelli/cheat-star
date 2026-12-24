//! Single-entry preflight shared by the inspector and CLI. Never run Lua here.
use super::{AaBlocker, RecordSelector, Session, Table, program::Plan};
use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Capability {
    Watch {
        symbol: Option<String>,
    },
    Group {
        requires_children: bool,
    },
    Offline,
    Image {
        operation: String,
        line: Option<usize>,
    },
    LocalCandidate {
        line: usize,
    },
    Blocked {
        reason: String,
    },
}
impl Table {
    pub fn capability(&self, index: usize) -> Capability {
        self.inspect_capability(index)
            .unwrap_or_else(|e| Capability::Blocked {
                reason: format!("{e:#}"),
            })
    }
    fn inspect_capability(&self, index: usize) -> anyhow::Result<Capability> {
        let e = self
            .entries
            .get(index)
            .ok_or_else(|| anyhow::anyhow!("Unknown entry"))?;
        if e.script.is_none() {
            if e.kind == "Group" {
                return Ok(Capability::Group {
                    requires_children: e.options().activate_children,
                });
            }
            return Ok(Capability::Watch {
                symbol: self.watch(index)?.symbol().map(str::to_string),
            });
        }
        let selector = RecordSelector {
            id: e.id.trim().parse()?,
            entry: Some(index),
        };
        let opts = Session {
            id: Some(selector),
            ..Default::default()
        };
        match Plan::prepare(self, &opts) {
            Ok(plan) => {
                plan.check_compilation()?;
                Ok(if plan.image_required_by().is_some() {
                    Capability::Image {
                        operation: "assert".into(),
                        line: None,
                    }
                } else {
                    Capability::Offline
                })
            }
            Err(err) => {
                if let Some(b) = err.downcast_ref::<AaBlocker>() {
                    let line = b.finding.line;
                    match b.finding.operation.as_str() {
                        "aobscan" | "aobscanmodule" => {
                            return Ok(Capability::Image {
                                operation: b.finding.operation.clone(),
                                line: Some(line),
                            });
                        }
                        "origin" | "db" | "dw" | "dd" | "dq" | "label" => {
                            let row = e
                                .script
                                .as_deref()
                                .and_then(|src| src.lines().nth(line - 1))
                                .unwrap_or_default();
                            let row = row.split_once(':').map_or(row, |(_, body)| body).trim();
                            let op = row
                                .split([' ', '\t', '('])
                                .next()
                                .unwrap_or("")
                                .to_ascii_lowercase();
                            if matches!(op.as_str(), "" | "db" | "dw" | "dd" | "dq" | "label") {
                                return Ok(Capability::Image {
                                    operation: "data (--simulate-writes)".into(),
                                    line: Some(line),
                                });
                            }
                        }
                        "alloc" if b.lua_blocks > 0 => {
                            return Ok(Capability::LocalCandidate { line });
                        }
                        _ => {}
                    }
                }
                Err(err)
            }
        }
    }
}

use crate::lua::{
    CallSite, LocalApiReport,
    audit::{self, Inventory},
};
use crate::scan::MemoryImage;
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

impl Table {
    // Direct calls are evidence of dependencies, not proof of execution.
    // Keep roots separate so a helper in one record never masks another.
    fn requirements(
        &self,
    ) -> Result<(
        crate::lua::SyntaxReport,
        BTreeMap<Option<usize>, LocalApiReport>,
    )> {
        let mut inventory = BTreeMap::<Option<usize>, Inventory>::new();
        let mut shared = BTreeSet::new();
        let syntax = self.inspect_lua(|entry, chunk, function| {
            if entry.is_none() {
                shared.extend(audit::initializer_assignments(&function)?);
            }
            inventory
                .entry(entry)
                .or_default()
                .inspect(&function, chunk.first_line, |line| CallSite {
                    entry,
                    id: entry.map(|i| self.entries[i].id.clone()),
                    phase: chunk.phase,
                    line,
                })
        })?;
        let catalog = audit::catalog(false)?;
        Ok((
            syntax,
            inventory
                .into_iter()
                .map(|(entry, calls)| (entry, calls.local_report(&catalog, &shared)))
                .collect(),
        ))
    }

    pub fn entry_calls(&self, index: usize) -> Result<Option<LocalApiReport>> {
        Ok(self.requirements()?.1.remove(&Some(index)))
    }

    /// The caller can repeat this preflight with a specific private image.
    /// No initializer, user chunk, callback, timer or write is run.
    pub fn compatibility_matrix(&self, image: Option<&MemoryImage>) -> Result<Value> {
        let (syntax, mut calls) = self.requirements()?;
        let mixed = self.check_mixed_with_local_data()?;
        let local: BTreeMap<_, _> = mixed
            .records
            .iter()
            .filter_map(|r| r.local_preflight.as_ref().map(|p| (r.entry, p)))
            .collect();
        let keys = self.check_hotkeys()?;
        let owners: BTreeMap<_, _> = keys.owners.iter().map(|k| (k.entry, k)).collect();
        let mut rows = Vec::with_capacity(self.entries.len());
        let failed: BTreeSet<_> = syntax.errors.iter().map(|e| e.entry).collect();
        let xml = self.to_xml()?;
        let reopened = Table::parse(xml.clone())?.to_xml()? == xml;
        for (index, e) in self.entries.iter().enumerate() {
            let cap = self.capability(index);
            let mut row = json!({"id":e.id,"entry":index,"capability":cap,"xml":"passed",
                "copy_reopen":if reopened{"passed_in_memory"}else{"failed"},"resolution":"not_tested",
                "compilation":"not_applicable","activation":"not_tested","effect":"not_tested","deactivation":"not_tested","reactivation":"not_tested"});
            if let Some(owner) = owners.get(&index) {
                row["hotkeys"] = json!({"bindings":owner.bindings,"requires_memory":owner.requires_memory,
                "requires_simulation":owner.requires_simulation,"error":owner.error});
            }
            if let Some(source) = &e.script {
                let (blocks, assembly) = crate::compat::Script::lua_blocks(source)?;
                row["family"] = json!(match (blocks.is_empty(), assembly) {
                    (false, true) => "mixed",
                    (false, false) => "lua",
                    (true, true) => "aa",
                    (true, false) => "empty",
                });
                if let Some(api) = calls.remove(&Some(index)) {
                    row["compilation"] = json!("passed");
                    row["calls"] = json!(api);
                }
                if failed.contains(&Some(index)) {
                    row["compilation"] = json!("failed");
                }
                if let Some(status) = local.get(&index) {
                    row["local_data"] = json!(status);
                }
                if let Some(memory) = image {
                    let preflight = |simulate| -> Result<()> {
                        let id = Some(RecordSelector {
                            id: e.id.trim().parse()?,
                            entry: Some(index),
                        });
                        Plan::prepare(
                            self,
                            &Session {
                                id,
                                image: Some(memory),
                                simulate,
                                ..Default::default()
                            },
                        )?
                        .check_compilation()
                    };
                    for (field, simulate) in [("image_read", false), ("image_simulation", true)] {
                        row[field] = match preflight(simulate) {
                            Ok(()) => json!({"status":"prepared"}),
                            Err(e) => json!({"status":"blocked","reason":format!("{e:#}")}),
                        };
                    }
                }
            } else if matches!(cap, Capability::Group { .. }) {
                row["family"] = json!("group");
                if e.address.value.is_empty() {
                    row["resolution"] = json!("not_applicable");
                } else if let Some(memory) = image {
                    match self.offline_address(
                        crate::scan::OfflineTarget::Record(index),
                        &Default::default(),
                        Some(memory),
                    ) {
                        Ok(_) => row["resolution"] = json!("passed"),
                        Err(error) => {
                            row["resolution"] = json!("blocked");
                            row["reason"] = json!(format!("{error:#}"));
                        }
                    }
                }
            } else {
                row["family"] = json!("value");
                for key in ["activation", "effect", "deactivation", "reactivation"] {
                    row[key] = json!("not_applicable");
                }
                if let Some(memory) = image {
                    match self
                        .watch(index)
                        .and_then(|watch| memory.observe(&[&watch], &Default::default()).remove(0))
                    {
                        Ok(_) => row["resolution"] = json!("passed"),
                        Err(e) => {
                            row["resolution"] = json!("blocked");
                            row["reason"] = json!(format!("{e:#}"));
                        }
                    }
                }
            }
            rows.push(row);
        }
        Ok(
            json!({"version":env!("CARGO_PKG_VERSION"),"platform":std::env::consts::OS,"architecture":std::env::consts::ARCH,
            "context":if image.is_some(){"image"}else{"offline"},"executed":false,"syntax":syntax,
            "initializer_calls":calls.remove(&None),"entries":rows}),
        )
    }
}
