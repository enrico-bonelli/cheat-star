//! Static layout and optional verification against an immutable offline image.
mod allocations;
pub use allocations::{AllocationClass, AllocationReview, LocalAllocation};
mod checks;
mod lifecycle;
mod local;
pub(super) use local::literal;
pub use local::{LocalLayout, LocalMemory, LocalModel};
mod symbols;
pub use super::defines::Definition;
pub(crate) use super::defines::{
    ConditionError, Conditions, ImageAction, ImagePlan, ImageStep, PlanSource,
};
use super::defines::{Scope, is_define};
use super::{Event, Phase, Registration, Script, identifier, names_valid};
use crate::{
    Table,
    scan::{MemoryImage, Offline, StaticExpr},
};
use anyhow::{Result, ensure};
pub use checks::{Alignment, Check, Status, Verification};
pub use lifecycle::{Lifecycle, LuaSymbol, PhaseCoverage, Warning};
use serde::Serialize;
use std::collections::BTreeMap;
pub use symbols::{PatternSymbol, SymbolLinks};

#[derive(Default, Debug, Serialize)]
pub struct Report {
    pub mixed_records: usize,
    pub mixed_partial_records: usize,
    pub partial_records: usize,
    pub errors: usize,
    pub records: Vec<Record>,
    pub lifecycle_warnings: BTreeMap<&'static str, usize>,
    pub verification: Verification,
    pub symbol_links: BTreeMap<String, SymbolLinks>,
    pub unsupported_operations: BTreeMap<String, usize>,
}

#[derive(Default, Debug, Serialize)]
pub struct Record {
    pub entry: usize,
    pub id: String,
    pub lua_blocks: usize,
    pub mixed: bool,
    pub assembly_lines: usize,
    pub lifecycle: Lifecycle,
    pub coverage: BTreeMap<Phase, PhaseCoverage>,
    pub definitions: Vec<Definition>,
    pub defines_only: bool,
    pub exports: BTreeMap<String, Registration>,
    pub allocations: BTreeMap<String, Allocation>,
    pub labels: BTreeMap<String, Label>,
    pub data: Vec<Data>,
    pub checks: Vec<Check>,
    pub pattern_symbols: BTreeMap<String, PatternSymbol>,
    #[serde(skip)]
    opaque_references: Vec<String>,
    pub alignments: Vec<Alignment>,
    pub unsupported_operations: BTreeMap<String, usize>,
    pub unsupported: usize,
    pub errors: usize,
    /// Up to 16 findings, retaining the first error even after many unsupported lines.
    pub findings: Vec<Finding>,
    // Forward references are checked after parsing and may precede every retained finding.
    #[serde(skip)]
    pub(crate) first_finding: Option<Finding>,
}

#[derive(Debug, Serialize)]
pub struct Allocation {
    pub phase: Phase,
    pub line: usize,
    pub bytes: usize,
    pub global: bool,
    pub dealloc_line: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct Label {
    pub phase: Phase,
    pub line: usize,
    pub placed_line: Option<usize>,
    pub position: Option<Position>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Position {
    pub base: String,
    pub offset: i64,
}

#[derive(Debug, Serialize)]
pub struct Data {
    pub phase: Phase,
    pub line: usize,
    pub width: usize,
    pub count: usize,
    /// Symbolic bases remaining after expression resolution.
    pub references: Vec<String>,
    pub position: Option<Position>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub phase: Phase,
    pub line: usize,
    pub code: &'static str,
    pub operation: String,
}

#[derive(Default)]
struct Parser<'a> {
    image: Option<&'a MemoryImage>,
    env: Offline,
    record: Record,
    phase: Option<Phase>,
    cursor: Option<Position>,
    pending_allocations: Vec<String>,
    scope: Scope,
}

pub(super) fn operation(text: &str) -> (&str, &str) {
    let end = text
        .find(|c: char| c.is_whitespace() || c == '(')
        .unwrap_or(text.len());
    (&text[..end], text[end..].trim_start())
}

// Module filenames can contain punctuation inside double quotes.
pub(super) fn fields(text: &str) -> impl Iterator<Item = &str> {
    let mut quoted = false;
    text.split(move |c| {
        if c == '"' {
            quoted = !quoted;
        }
        c == ',' && !quoted
    })
    .map(str::trim)
}

fn size(text: &str) -> Option<usize> {
    let n = if let Some(hex) = text
        .strip_prefix('$')
        .or_else(|| text.strip_prefix("0x"))
        .or_else(|| text.strip_prefix("0X"))
    {
        usize::from_str_radix(hex, 16).ok()?
    } else {
        text.parse().ok()?
    };
    (1..=i32::MAX as usize).contains(&n).then_some(n)
}

// Recognize literals only to determine their width, never to generate bytes.
pub(super) fn integer(token: &str) -> bool {
    let token = token.strip_prefix(['+', '-']).unwrap_or(token);
    if let Some(decimal) = token.strip_prefix('#') {
        return !decimal.is_empty() && decimal.bytes().all(|c| c.is_ascii_digit());
    }
    let hex = token
        .strip_prefix('$')
        .or_else(|| token.strip_prefix("0x"))
        .or_else(|| token.strip_prefix("0X"))
        .unwrap_or(token);
    !hex.is_empty() && hex.bytes().all(|c| c.is_ascii_hexdigit())
}

pub(super) fn split_origin(text: &str) -> Option<(&str, &str)> {
    let (prefix, tail) = text.split_once(':')?;
    (!prefix.contains(['\'', ','])
        && prefix.matches('"').count().is_multiple_of(2)
        && !prefix.is_empty())
    .then_some((prefix, tail))
}

impl Parser<'_> {
    fn finding(&mut self, phase: Phase, line: usize, op: &str, code: &'static str) {
        self.cursor = None;
        if code == "unsupported" {
            self.record.unsupported += 1;
            let coverage = self.record.coverage.entry(phase).or_default();
            coverage.first_unsupported_line.get_or_insert(line);
            coverage.unsupported += 1;
            *self
                .record
                .unsupported_operations
                .entry(op.chars().take(48).collect())
                .or_default() += 1;
        } else {
            self.record.errors += 1;
        }
        if code != "unsupported" && self.record.errors == 1 && self.record.findings.len() == 16 {
            self.record.findings.pop();
        }
        let first = self
            .record
            .first_finding
            .as_ref()
            .is_none_or(|f| line < f.line);
        if first || self.record.findings.len() < 16 {
            let finding = Finding {
                phase,
                line,
                code,
                operation: op.chars().take(48).collect(),
            };
            if first {
                self.record.first_finding = Some(finding.clone());
            }
            if self.record.findings.len() < 16 {
                self.record.findings.push(finding);
            }
        }
    }

    fn line(&mut self, table: &Table, phase: Phase, line: usize, text: &str) {
        if self.phase.replace(phase) != Some(phase) {
            self.cursor = None;
        }
        self.record.assembly_lines += 1;
        self.record
            .coverage
            .entry(phase)
            .or_default()
            .assembly_lines += 1;
        if text.len() > 4096 {
            return self.finding(phase, line, "line", "unsupported");
        }
        self.scope.enter(phase);
        if is_define(text) {
            if let Err(code) = self.scope.declare(table, phase, line, text) {
                self.finding(phase, line, "define", code);
            }
            return;
        }
        let mut text = text.trim();
        if let Some((prefix, tail)) = split_origin(text) {
            let name = prefix.trim().to_ascii_lowercase();
            // An undeclared label is a symbolic origin, not necessarily
            // storage owned by this script. Only label() places an alias.
            if phase != Phase::Disable
                && let Some(label) = self.record.labels.get_mut(&name)
            {
                if label.placed_line.is_some() {
                    return self.finding(phase, line, "label", "duplicate_placement");
                }
                label.placed_line = Some(line);
                label.position = self.cursor.clone();
            } else if identifier(&name)
                && !self.scope.names.contains_key(&name)
                && !table.symbols.contains_key(&name)
            {
                self.cursor = Some(Position {
                    base: name,
                    offset: 0,
                });
            } else {
                self.cursor = match table.aa_expression(&name, &self.scope.names) {
                    Ok(StaticExpr::Relative(base, offset)) => Some(Position { base, offset }),
                    Ok(StaticExpr::Number(n)) if n > 0 => Some(Position {
                        base: format!("{n:x}"),
                        offset: 0,
                    }),
                    _ => return self.finding(phase, line, "origin", "unsupported"),
                };
            }
            text = tail.trim_start();
            if text.is_empty() {
                return;
            }
        }
        let (name, rest) = operation(text);
        let op = name.to_ascii_lowercase();
        if op == "align" {
            return self.align(table, phase, line, rest);
        }
        let width = match op.as_str() {
            "db" => 1,
            "dw" => 2,
            "dd" => 4,
            "dq" => 8,
            _ => 0,
        };
        if width != 0 {
            if rest.split(',').any(|s| s.trim().is_empty()) {
                return self.finding(phase, line, &op, "missing_data");
            }
            let mut count = 0;
            let mut references = Vec::new();
            for token in rest.split(',').flat_map(str::split_ascii_whitespace) {
                if !integer(token) {
                    let literal = token.to_ascii_lowercase();
                    let float = match width {
                        4 => literal
                            .strip_prefix("(float)")
                            .is_some_and(|s| s.parse::<f32>().is_ok_and(f32::is_finite)),
                        8 => literal
                            .strip_prefix("(double)")
                            .is_some_and(|s| s.parse::<f64>().is_ok_and(f64::is_finite)),
                        _ => false,
                    };
                    if !float {
                        if identifier(token)
                            && !self.scope.names.contains_key(&literal)
                            && !table.symbols.contains_key(&literal)
                            && references.len() < 64
                        {
                            references.push(literal);
                        } else {
                            match table.aa_expression(token, &self.scope.names) {
                                Ok(StaticExpr::Number(_)) => {}
                                Ok(StaticExpr::Relative(name, _)) if references.len() < 64 => {
                                    references.push(name)
                                }
                                _ => return self.finding(phase, line, &op, "unsupported"),
                            }
                        }
                    }
                }
                count += 1;
            }
            self.record.data.push(Data {
                phase,
                line,
                width,
                count,
                references,
                position: self.cursor.clone(),
            });
            self.advance(phase, line, &op, width * count);
            return;
        }
        // Preserve the dependency of this opaque operation. It still
        // counts as unsupported and never authorizes any execution.
        if op == "createthread"
            && let Some(name) = rest
                .strip_prefix('(')
                .and_then(|s| s.strip_suffix(')'))
                .map(str::trim)
            && identifier(name)
        {
            self.record
                .opaque_references
                .push(name.to_ascii_lowercase());
        }
        if !matches!(
            op.as_str(),
            "assert"
                | "aobscan"
                | "aobscanmodule"
                | "aobscanregion"
                | "readmem"
                | "alloc"
                | "globalalloc"
                | "label"
                | "dealloc"
                | "registersymbol"
                | "unregistersymbol"
        ) {
            return self.finding(phase, line, &op, "unsupported");
        }
        let Some(args) = rest
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(')'))
            .map(str::trim)
        else {
            return self.finding(phase, line, &op, "bad_parentheses");
        };
        if args.is_empty() {
            return self.finding(phase, line, &op, "missing_argument");
        }
        if matches!(op.as_str(), "dealloc" | "unregistersymbol") && phase != Phase::Disable
            || matches!(op.as_str(), "alloc" | "globalalloc" | "registersymbol")
                && phase == Phase::Disable
        {
            self.record
                .lifecycle
                .warn(phase, line, "unexpected_phase", Some(&op), None);
            return self.finding(phase, line, &op, "unsupported");
        }
        match op.as_str() {
            "aobscan" | "aobscanmodule" | "aobscanregion" if phase != Phase::Disable => {
                self.pattern_symbol(phase, line, &op, args)
            }
            "assert" | "readmem" => self.check(table, phase, line, &op, args),
            "registersymbol" | "unregistersymbol" => {
                if !names_valid(args) && !(op == "unregistersymbol" && args == "*") {
                    self.finding(phase, line, &op, "invalid_names");
                }
            }
            "alloc" | "globalalloc" => {
                let mut fields = fields(args);
                let name = fields.next().unwrap().to_ascii_lowercase();
                let Some(length) = fields.next() else {
                    return self.finding(phase, line, &op, "missing_size");
                };
                if !identifier(&name)
                    || fields.next().is_some_and(str::is_empty)
                    || fields.next().is_some()
                {
                    return self.finding(phase, line, &op, "bad_allocation");
                }
                let Some(bytes) = self.byte_count(table, length) else {
                    return self.finding(
                        phase,
                        line,
                        &op,
                        if identifier(length)
                            && !self.scope.names.contains_key(&length.to_ascii_lowercase())
                        {
                            "unsupported"
                        } else {
                            "invalid_size"
                        },
                    );
                };
                if self.record.local(&name) {
                    return self.finding(phase, line, &op, "duplicate_declaration");
                }
                if op == "alloc" {
                    self.pending_allocations.push(name.clone());
                }
                self.record.allocations.insert(
                    name,
                    Allocation {
                        phase,
                        line,
                        bytes,
                        global: op == "globalalloc",
                        dealloc_line: None,
                    },
                );
            }
            "label" if phase != Phase::Disable => {
                let name = args.to_ascii_lowercase();
                if !identifier(&name) {
                    return self.finding(phase, line, &op, "unsupported");
                }
                if self.record.local(&name) {
                    return self.finding(phase, line, &op, "duplicate_declaration");
                }
                self.record.labels.insert(
                    name,
                    Label {
                        phase,
                        line,
                        placed_line: None,
                        position: None,
                    },
                );
            }
            "dealloc" => self.deallocate(line, args),
            _ => self.finding(phase, line, &op, "unsupported"),
        }
    }
}

impl Table {
    /// Analyze the literal AA subset in isolation. Unsupported source breaks
    /// offset inference but the next independent origin can restart it.
    pub fn check_aa(&self) -> Result<Report> {
        self.analyze_aa(None)
    }

    /// Check declared source spans only. No script is run or simulated.
    pub fn check_aa_with_image(&self, image: &MemoryImage) -> Result<Report> {
        self.analyze_aa(Some(image))
    }

    fn analyze_aa(&self, image: Option<&MemoryImage>) -> Result<Report> {
        let mut report = Report::default();
        // An export is a dependency, even if a module with that name
        // exists in the image. Reserve names before visiting consumers.
        let mut env = Offline::default();
        if image.is_some() {
            let mut budget = super::MAX_NAMES;
            for (entry, row) in self.entries.iter().enumerate() {
                if let Some(source) = row.script.as_deref() {
                    let script =
                        Script::analyze(source, &mut budget, entry, &mut Default::default());
                    for name in script.exports.into_keys() {
                        env.symbols.insert(name, 0);
                    }
                }
            }
        }
        let mut lines = 0usize;
        let mut names = super::MAX_NAMES;
        let mut lua_names = super::MAX_NAMES;
        for (entry, row) in self.entries.iter().enumerate() {
            let Some(source) = row.script.as_deref() else {
                continue;
            };
            ensure!(report.records.len() < 16_384, "Too many AA records");
            let mut parser = Parser {
                image,
                env,
                ..Default::default()
            };

            let mut lua = Default::default();
            let (script, mixed) =
                Script::walk(source, &mut names, entry, &mut lua, |event| match event {
                    Event::Lua(b) if !b.source.trim().is_empty() => {
                        parser.record.lua_blocks += 1;
                        // Lua can return arbitrary assembly, so never assume size zero.
                        parser.cursor = None;
                    }
                    Event::Lua(_) => {}
                    Event::Section(phase, line) => {
                        parser.cursor = None;
                        parser.record.lifecycle.section(phase, line);
                    }
                    Event::SymbolWarning {
                        phase,
                        line,
                        code,
                        name,
                        previous,
                    } => {
                        parser
                            .record
                            .lifecycle
                            .warn(phase, line, code, Some(name), previous);
                    }
                    Event::Assembly(phase, line, text) => {
                        lines += 1;
                        if lines <= 131_072 {
                            parser.line(self, phase, line, text);
                        }
                    }
                });
            ensure!(lines <= 131_072, "Too many AA lines");
            if script.partial && parser.record.errors == 0 {
                parser.finding(
                    parser.phase.unwrap_or(Phase::Shared),
                    source.lines().count().max(1),
                    "index",
                    "incomplete_index",
                );
            }
            parser.finish_checks(self, &mut report.verification);
            env = parser.env;
            let mut record = parser.record;
            for (op, count) in &record.unsupported_operations {
                *report.unsupported_operations.entry(op.clone()).or_default() += count;
            }
            record.definitions = parser.scope.definitions;
            record.defines_only = !record.definitions.is_empty()
                && record.definitions.len() == record.assembly_lines
                && record.errors == 0
                && record.unsupported == 0;
            record.entry = entry;
            record.id = row.id.chars().take(128).collect();
            record.mixed = mixed && record.lua_blocks > 0;
            record.exports = script.exports;
            record.lifecycle.index_lua(lua, &mut lua_names);
            record.review_lifecycle();
            for (&code, count) in &record.lifecycle.counts {
                *report.lifecycle_warnings.entry(code).or_default() += count;
            }
            report.errors += record.errors;
            report.mixed_records += usize::from(record.mixed);
            if record.unsupported > 0 || record.errors > 0 {
                report.partial_records += 1;
                report.mixed_partial_records += usize::from(record.mixed);
            }
            report.records.push(record);
        }
        report.link_symbols(self);
        Ok(report)
    }
}
