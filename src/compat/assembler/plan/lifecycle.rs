//! Pair literal declarations with cleanup in the same script. These
//! observations are advisory: a Lua block may manage resources itself.
use super::{Parser, Phase, Record, identifier};
use crate::compat::{LuaAction, LuaIndex, Target};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Default, Debug, Serialize)]
pub struct PhaseCoverage {
    pub assembly_lines: usize,
    pub unsupported: usize,
    pub first_unsupported_line: Option<usize>,
}

#[derive(Default, Debug, Serialize)]
pub struct LuaSymbol {
    pub register_line: Option<usize>,
    pub disable_unregister_line: Option<usize>,
}

#[derive(Default, Debug, Serialize)]
pub struct Lifecycle {
    pub lua_symbols: BTreeMap<String, LuaSymbol>,
    pub lua_index_partial: bool,
    pub enable_line: Option<usize>,
    pub disable_line: Option<usize>,
    pub counts: BTreeMap<&'static str, usize>,
    pub warnings: Vec<Warning>,
}

#[derive(Debug, Serialize)]
pub struct Warning {
    pub phase: Phase,
    pub line: usize,
    pub code: &'static str,
    pub name: Option<String>,
    pub previous_line: Option<usize>,
}

impl Lifecycle {
    // Lua can be conditional or return early. Keep literal call sites
    // separate from AA declarations, even when both use the same name.
    pub(super) fn index_lua(&mut self, lua: LuaIndex, remaining: &mut usize) {
        self.lua_index_partial = lua.partial || lua.skipped > 0;
        for call in lua.calls {
            let Target::Symbol(name) = call.target else {
                continue;
            };
            let cleanup = match (call.action, call.disabling) {
                (LuaAction::Register, false) => false,
                (LuaAction::Unregister, true) => true,
                _ => continue,
            };
            let entry = match self.lua_symbols.entry(name) {
                std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::btree_map::Entry::Vacant(e) if *remaining > 0 => {
                    *remaining -= 1;
                    e.insert(LuaSymbol::default())
                }
                _ => {
                    self.lua_index_partial = true;
                    continue;
                }
            };
            if cleanup {
                entry.disable_unregister_line.get_or_insert(call.line);
            } else {
                entry.register_line.get_or_insert(call.line);
            }
        }
    }

    pub(super) fn warn(
        &mut self,
        phase: Phase,
        line: usize,
        code: &'static str,
        name: Option<&str>,
        previous_line: Option<usize>,
    ) {
        *self.counts.entry(code).or_default() += 1;
        if self.warnings.len() < 32 {
            self.warnings.push(Warning {
                phase,
                line,
                code,
                name: name.map(str::to_ascii_lowercase),
                previous_line,
            });
        }
    }

    pub(super) fn section(&mut self, phase: Phase, line: usize) {
        let start = if phase == Phase::Enable {
            &mut self.enable_line
        } else {
            &mut self.disable_line
        };
        if let Some(first) = *start {
            self.warn(phase, line, "duplicate_section", None, Some(first));
        } else {
            *start = Some(line);
            if phase == Phase::Enable && self.disable_line.is_some() {
                self.warn(phase, line, "enable_after_disable", None, self.disable_line);
            }
        }
    }
}

impl Parser<'_> {
    pub(super) fn deallocate(&mut self, line: usize, args: &str) {
        let phase = Phase::Disable;
        if args == "*" {
            // Each local is visited at most once across all wildcards.
            for name in self.pending_allocations.drain(..) {
                if let Some(a) = self.record.allocations.get_mut(&name) {
                    a.dealloc_line.get_or_insert(line);
                }
            }
            return;
        }
        // Some tables include a trailing number. CE treats it as an
        // additional name. Never use it to change a declaration's size.
        let tokens = || args.split(',').flat_map(str::split_ascii_whitespace);
        if args.split(',').any(|s| s.trim().is_empty())
            || !tokens()
                .all(|n| identifier(n) || n.len() <= 256 && n.bytes().all(|b| b.is_ascii_digit()))
        {
            return self.finding(phase, line, "dealloc", "invalid_names");
        }
        for token in tokens() {
            let name = token.to_ascii_lowercase();
            let review = &mut self.record.lifecycle;
            match self.record.allocations.get_mut(&name) {
                None => review.warn(phase, line, "unmatched_dealloc", Some(&name), None),
                Some(a) => {
                    if let Some(first) = a.dealloc_line {
                        review.warn(phase, line, "duplicate_dealloc", Some(&name), Some(first));
                    } else {
                        a.dealloc_line = Some(line);
                        if a.global {
                            review.warn(phase, line, "global_dealloc", Some(&name), Some(a.line));
                        }
                    }
                }
            }
        }
    }
}

impl Record {
    pub(super) fn review_lifecycle(&mut self) {
        let review = &mut self.lifecycle;
        if let Some(line) = review.enable_line
            && review.disable_line.is_none()
            && (self.allocations.values().any(|a| !a.global)
                || self
                    .exports
                    .keys()
                    .any(|n| !self.allocations.get(n).is_some_and(|a| a.global)))
        {
            review.warn(Phase::Enable, line, "missing_disable", None, None);
        }
        for (name, a) in &self.allocations {
            if !a.global && a.dealloc_line.is_none() {
                review.warn(a.phase, a.line, "missing_dealloc", Some(name), None);
            }
        }
        for (name, reg) in &self.exports {
            if reg.unregister_line.is_none()
                && !self.allocations.get(name).is_some_and(|a| a.global)
            {
                review.warn(reg.phase, reg.line, "missing_unregister", Some(name), None);
            }
        }
        for (name, label) in &self.labels {
            if label.placed_line.is_none() {
                review.warn(label.phase, label.line, "unplaced_label", Some(name), None);
            }
        }
    }
}
