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
            if e.kind == "Group" && e.address.value.is_empty() {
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
                        "origin"
                            if e.script
                                .as_deref()
                                .and_then(|s| s.lines().nth(line - 1))
                                .and_then(|s| s.split_once(':'))
                                .and_then(|(_, row)| row.split_whitespace().next())
                                .is_some_and(|op| op.eq_ignore_ascii_case("db")) =>
                        {
                            return Ok(Capability::Image {
                                operation: "db (--simulate-writes)".into(),
                                line: Some(line),
                            });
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
