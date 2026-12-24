//! Compile-only inventory of direct global calls in Lua 5.3 scripts.
use super::{Phase, SyntaxReport, runtime};
use crate::{
    Table,
    compat::{LuaIndex, Target},
};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

mod bytecode;

#[derive(Debug, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    Offline,
    Virtual,
    LocalData,
    Memory,
    Simulation,
    TableAssigned,
    Unresolved,
}

#[derive(Debug, Serialize)]
pub struct CallSite {
    pub entry: Option<usize>,
    pub id: Option<String>,
    pub phase: Phase,
    pub line: usize,
}

#[derive(Debug, Serialize)]
pub struct GlobalCalls {
    pub name: String,
    pub availability: Availability,
    pub calls: usize,
    pub examples: Vec<CallSite>,
}

#[derive(Debug, Serialize)]
pub struct RecordReference {
    pub calls: usize,
    pub examples: Vec<CallSite>,
    pub matching_entries: Vec<usize>,
    pub script_entries: Vec<usize>,
}

#[derive(Debug, Serialize)]
pub struct ApiReport {
    pub record_references: BTreeMap<u32, RecordReference>,
    pub reference_index_partial: bool,
    pub syntax: SyntaxReport,
    pub calls: usize,
    pub unresolved_calls: usize,
    pub virtual_calls: usize,
    pub globals: Vec<GlobalCalls>,
}

pub(super) type Catalog = BTreeMap<String, Availability>;

pub(super) fn catalog(local: bool) -> Result<Catalog> {
    use Availability::*;
    let mut names = BTreeMap::new();
    // Prefer the local implementation of a reader shared with image mode.
    for mode in [Offline, LocalData, Memory, Simulation] {
        if mode == LocalData && !local {
            continue;
        }
        for (name, virtualized) in runtime::globals(mode)? {
            names
                .entry(name)
                .or_insert(if virtualized { Virtual } else { mode });
        }
    }
    Ok(names)
}

/// Direct global call sites in the prepared root only, across both phases.
#[derive(Debug, Default, Serialize)]
pub struct LocalApiReport {
    pub calls: usize,
    pub available_calls: usize,
    pub image_calls: usize,
    pub simulation_calls: usize,
    pub assigned_calls: usize,
    pub unresolved_calls: usize,
    pub globals: Vec<GlobalCalls>,
}

#[derive(Default)]
pub(super) struct Inventory {
    assigned: BTreeSet<String>,
    grouped: BTreeMap<String, GlobalCalls>,
}

// A table initializer may provide helpers. Calls made by the initializer
// itself are outside the root's count, even if they use the same name.
pub(super) fn initializer_assignments(function: &mlua::Function) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    bytecode::inspect(function, |name, line| {
        if line.is_none() {
            add_assignment(&mut names, name)?;
        }
        Ok(())
    })?;
    Ok(names)
}

fn add_assignment(names: &mut BTreeSet<String>, name: &str) -> Result<()> {
    ensure!(name.len() <= 256, "Lua audit name too long");
    names.insert(name.to_owned());
    ensure!(names.len() <= 16384, "Too many global assignments");
    Ok(())
}

impl Inventory {
    pub(super) fn inspect(
        &mut self,
        function: &mlua::Function,
        first_line: usize,
        site: impl Fn(usize) -> CallSite,
    ) -> Result<()> {
        bytecode::inspect(function, |name, line| {
            let Some(line) = line else {
                return add_assignment(&mut self.assigned, name);
            };
            ensure!(name.len() <= 256, "Lua audit name too long");
            let group = self
                .grouped
                .entry(name.to_owned())
                .or_insert_with(|| GlobalCalls {
                    name: name.to_owned(),
                    calls: 0,
                    examples: vec![],
                    availability: Availability::Unresolved,
                });
            group.calls += 1;
            if group.examples.len() < 5 {
                group
                    .examples
                    .push(site(first_line + line.saturating_sub(1)));
            }
            ensure!(self.grouped.len() <= 16384, "Too many called globals");
            Ok(())
        })
    }

    fn classify(self, catalog: &Catalog, inherited: &BTreeSet<String>) -> Vec<GlobalCalls> {
        let mut globals: Vec<_> = self.grouped.into_values().collect();
        for group in &mut globals {
            if let Some(mode) = catalog.get(&group.name) {
                group.availability = *mode;
            } else if self.assigned.contains(&group.name) || inherited.contains(&group.name) {
                group.availability = Availability::TableAssigned;
            }
        }
        globals.sort_by_key(|g| std::cmp::Reverse(g.calls));
        globals
    }

    pub(super) fn local_report(
        self,
        catalog: &Catalog,
        initializer: &BTreeSet<String>,
    ) -> LocalApiReport {
        use Availability::*;
        let mut report = LocalApiReport {
            globals: self.classify(catalog, initializer),
            ..Default::default()
        };
        for group in &report.globals {
            report.calls += group.calls;
            match group.availability {
                Offline | Virtual | LocalData => report.available_calls += group.calls,
                Memory => report.image_calls += group.calls,
                Simulation => report.simulation_calls += group.calls,
                TableAssigned => report.assigned_calls += group.calls,
                Unresolved => report.unresolved_calls += group.calls,
            }
        }
        report
    }
}

impl Table {
    /// Count call sites, not runtime executions. Assignments from all phases
    /// are hints only: a given activation may never reach the assignment.
    pub fn audit_lua(&self) -> Result<ApiReport> {
        let catalog = catalog(false)?;
        let mut inventory = Inventory::default();
        let mut index = LuaIndex::default();
        let mut record_references = BTreeMap::new();
        let syntax = self.inspect_lua(|entry, chunk, function| {
            let site = |line| CallSite {
                entry,
                id: entry.map(|i| self.entries[i].id.chars().take(128).collect()),
                phase: chunk.phase,
                line,
            };
            for call in index.chunk(entry, chunk) {
                let Target::Record(id) = call.target else {
                    continue;
                };
                let r = record_references
                    .entry(id)
                    .or_insert_with(|| RecordReference {
                        calls: 0,
                        examples: Vec::new(),
                        matching_entries: Vec::new(),
                        script_entries: Vec::new(),
                    });
                r.calls += 1;
                if r.examples.len() < 5 {
                    r.examples.push(site(call.line));
                }
            }
            inventory.inspect(&function, chunk.first_line, site)
        })?;
        for (i, row) in self.entries.iter().enumerate() {
            if let Ok(id) = row.id.trim().parse::<u32>()
                && let Some(r) = record_references.get_mut(&id)
            {
                r.matching_entries.push(i);
                if row.script.is_some() {
                    r.script_entries.push(i);
                }
            }
        }
        let globals = inventory.classify(&catalog, &BTreeSet::new());
        let calls = globals.iter().map(|g| g.calls).sum();
        let unresolved_calls = globals
            .iter()
            .filter(|g| g.availability == Availability::Unresolved)
            .map(|g| g.calls)
            .sum();
        Ok(ApiReport {
            record_references,
            reference_index_partial: index.partial
                || index.skipped > 0
                || !syntax.errors.is_empty(),
            syntax,
            calls,
            unresolved_calls,
            virtual_calls: globals
                .iter()
                .filter(|g| g.availability == Availability::Virtual)
                .map(|g| g.calls)
                .sum(),
            globals,
        })
    }
}
