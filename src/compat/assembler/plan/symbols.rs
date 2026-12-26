//! Declaration and dependency metadata only. Patterns have no runtime
//! address and never trigger a search.
use super::{Parser, Phase, Record, Report, Table, identifier};
use crate::scan::offline::pattern;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct PatternSymbol {
    pub phase: Phase,
    pub line: usize,
    pub module: Option<String>,
    pub bytes: usize,
}

#[derive(Default, Debug, Serialize)]
pub struct SymbolLinks {
    pub providers: Vec<usize>,
    pub consumers: Vec<usize>,
}

impl Record {
    pub(super) fn local(&self, name: &str) -> bool {
        self.allocations.contains_key(name)
            || self.labels.contains_key(name)
            || self.pattern_symbols.contains_key(name)
    }
}

impl Parser<'_> {
    pub(super) fn pattern_symbol(&mut self, phase: Phase, line: usize, op: &str, args: &str) {
        let mut fields = super::fields(args);
        let name = fields.next().unwrap_or_default().to_ascii_lowercase();
        if !identifier(&name) {
            return self.finding(phase, line, op, "invalid_name");
        }
        let module = if op == "aobscanmodule" {
            let raw = fields.next().unwrap_or_default();
            let module = raw
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(raw);
            if module.trim().is_empty() || module.len() > 256 || module.contains(['"', '/', '\\']) {
                return self.finding(phase, line, op, "invalid_module");
            }
            Some(module.to_owned())
        } else {
            if op == "aobscanregion" {
                // Start and end, which only a live game can resolve.
                fields.nth(1);
            }
            None
        };
        let Some(text) = fields.next() else {
            return self.finding(phase, line, op, "missing_argument");
        };
        if fields.next().is_some() {
            return self.finding(phase, line, op, "bad_arguments");
        }
        let Ok(mask) = pattern(text) else {
            return self.finding(phase, line, op, "invalid_pattern");
        };
        if self.record.local(&name) {
            return self.finding(phase, line, op, "duplicate_declaration");
        }
        self.record.pattern_symbols.insert(
            name,
            PatternSymbol {
                phase,
                line,
                module,
                bytes: mask.len(),
            },
        );
    }
}

impl Report {
    pub(super) fn link_symbols(&mut self, table: &Table) {
        for r in &self.records {
            for name in r.exports.keys().filter(|n| !table.symbols.contains_key(*n)) {
                self.symbol_links
                    .entry(name.clone())
                    .or_default()
                    .providers
                    .push(r.entry);
            }
        }
        for r in &self.records {
            let checks = r.checks.iter().filter_map(|c| c.base.as_ref());
            let data = r.data.iter().flat_map(|d| d.references.iter());
            for name in checks.chain(data).chain(&r.opaque_references) {
                if !r.local(name)
                    && !r.exports.contains_key(name)
                    && let Some(links) = self.symbol_links.get_mut(name)
                    && links.consumers.last() != Some(&r.entry)
                {
                    links.consumers.push(r.entry);
                }
            }
        }
    }
}
