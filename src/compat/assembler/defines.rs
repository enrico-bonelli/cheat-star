//! Expression aliases only. Never substitute text into a Lua block or AA operation.
use super::plan::{Finding, operation};
use super::{Event, Phase, Script, identifier};
use crate::{Table, scan::StaticExpr};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Serialize)]
pub struct Definition {
    pub name: String,
    pub phase: Phase,
    pub line: usize,
    pub expression: String,
    pub number: Option<i64>,
}

impl Definition {
    fn binding(&self) -> String {
        match self.number {
            Some(n) if n < 0 => format!("-#{}", n.unsigned_abs()),
            Some(n) => format!("#{n}"),
            None => self.expression.clone(),
        }
    }

    pub(crate) fn visible(&self, phase: Phase, line: usize) -> bool {
        (self.phase == Phase::Shared && phase != Phase::Shared)
            || (self.phase == phase && self.line < line)
    }

    pub(crate) fn bind(&self, names: &mut BTreeMap<String, String>) {
        names.insert(self.name.clone(), self.binding());
    }
}

#[derive(Default)]
pub(super) struct Scope {
    pub names: BTreeMap<String, String>,
    pub definitions: Vec<Definition>,
    phase: Option<Phase>,
    cursor: Option<u64>,
    pending: BTreeMap<(Phase, String), usize>,
    exported: BTreeSet<String>,
}

pub(super) fn is_define(text: &str) -> bool {
    text.split(['(', ' ', '\t'])
        .next()
        .is_some_and(|s| s.eq_ignore_ascii_case("define"))
}

impl Scope {
    pub fn enter(&mut self, phase: Phase) {
        if self.phase != Some(phase) {
            self.cursor = None;
        }
        if self
            .phase
            .replace(phase)
            .is_some_and(|previous| previous != phase && previous != Phase::Shared)
        {
            self.names.retain(|name, _| self.exported.contains(name));
            for def in &self.definitions {
                if def.phase == Phase::Shared || def.phase == phase {
                    def.bind(&mut self.names);
                }
            }
        }
    }

    pub fn declare(
        &mut self,
        table: &Table,
        phase: Phase,
        line: usize,
        text: &str,
    ) -> std::result::Result<(), &'static str> {
        if text.len() > 4096 || !is_define(text) {
            return Err("unsupported");
        }
        if self.definitions.len() >= 256 {
            return Err("define_limit");
        }
        let (command, args) = text.split_once('(').ok_or("bad_define")?;
        if !command.trim().eq_ignore_ascii_case("define") {
            return Err("bad_define");
        }
        let (key, expr) = args
            .strip_suffix(')')
            .and_then(|s| s.split_once(','))
            .ok_or("bad_define")?;
        let name = key.trim().to_ascii_lowercase();
        let expression = expr.trim();
        if !identifier(&name)
            || name.bytes().all(|c| c.is_ascii_hexdigit())
            || expression.is_empty()
            || expression.len() > 1024
        {
            return Err("bad_define");
        }
        if table.symbols.contains_key(&name) || self.names.contains_key(&name) {
            return Err("duplicate_define");
        }
        // Insert before validation to catch self references as well as cycles
        // through a previously declared alias. The compiler bounds recursion.
        self.names.insert(name.clone(), expression.to_owned());
        let number = match table.aa_expression(expression, &self.names) {
            Ok(StaticExpr::Number(n)) => Some(n),
            Ok(_) => None,
            Err(_) => {
                self.names.remove(&name);
                return Err("invalid_define_expression");
            }
        };
        let def = Definition {
            name,
            phase,
            line,
            expression: expression.to_owned(),
            number,
        };
        def.bind(&mut self.names);
        self.definitions.push(def);
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Conditions {
    pub definitions: Vec<Definition>,
    pub steps: Vec<ImageStep>,
}

pub(crate) struct ImageStep {
    pub phase: Phase,
    pub line: usize,
    pub expression: String,
    pub action: ImageAction,
}

pub(crate) enum ImageAction {
    Verify(Vec<(u8, u8)>),
    Store(String, Vec<u8>),
    // Forward labels receive their resolved address before execution.
    Symbol(bool, Option<u64>),
}

pub(crate) enum PlanSource<'a> {
    Image(&'a crate::scan::MemoryImage),
    Live(&'a crate::scan::Session),
}

/// Resolve unique patterns in the caller's original image or live process.
/// The resulting alias obeys the same phase and line visibility rules as define.
pub(crate) struct ImagePlan<'a> {
    pub source: PlanSource<'a>,
    pub writable: bool,
    pub offline_budget: std::rc::Rc<std::cell::RefCell<crate::scan::offline::Budget>>,
    pub live_budget: std::rc::Rc<std::cell::RefCell<crate::scan::LiveBudget>>,
    pub progress: std::rc::Rc<crate::scan::Progress>,
    pub abort: Option<anyhow::Error>,
}
impl ImagePlan<'_> {
    fn aob_unique(&mut self, module: Option<&str>, low: &str) -> Result<u64, &'static str> {
        use crate::scan::{AccessError, Request};
        if let Err(err) = self.progress.check() {
            self.abort = Some(err);
            return Err("aborted");
        }
        match self.source {
            PlanSource::Image(memory) => {
                let range = if let Some(raw) = module {
                    let name = raw
                        .strip_prefix('"')
                        .and_then(|s| s.strip_suffix('"'))
                        .unwrap_or(raw);
                    let m = memory
                        .module_list
                        .iter()
                        .find(|m| m.name.eq_ignore_ascii_case(name))
                        .ok_or("unknown_module")?;
                    m.base..m.base + m.size.ok_or("unknown_module_size")?
                } else {
                    0..u64::MAX
                };
                let q = Request {
                    range,
                    low: low.into(),
                    option: 1,
                    vartype: 8,
                    ..Default::default()
                };
                let hits = match memory.search_limited(
                    q,
                    None,
                    Some(2),
                    &mut self.offline_budget.borrow_mut(),
                ) {
                    Ok(hits) => hits,
                    Err(err) => {
                        if err.downcast_ref::<AccessError>() == Some(&AccessError::Cancelled) {
                            self.abort = Some(err);
                            return Err("aborted");
                        }
                        return Err("invalid_or_excessive_pattern");
                    }
                };
                match hits.addresses.as_slice() {
                    [] => Err("pattern_missing"),
                    [at] => Ok(*at),
                    _ => Err("pattern_ambiguous"),
                }
            }
            PlanSource::Live(session) => {
                if let Err(err) = self.live_budget.borrow_mut().charge_run() {
                    self.abort = Some(err);
                    return Err("aborted");
                }
                let range = if let Some(raw) = module {
                    let name = raw
                        .strip_prefix('"')
                        .and_then(|s| s.strip_suffix('"'))
                        .unwrap_or(raw);
                    let info = session.module(name).map_err(|_| "unknown_module")?;
                    let end = info
                        .base
                        .checked_add(info.size)
                        .ok_or("unknown_module_size")?;
                    info.base..end
                } else {
                    0..u64::MAX
                };
                let hits = match session.aob_scan_limited(low, range, "", Some(2), &self.progress) {
                    Ok(hits) => hits,
                    Err(err) => {
                        if err.downcast_ref::<AccessError>() == Some(&AccessError::Cancelled) {
                            self.abort = Some(err);
                            return Err("aborted");
                        }
                        return Err("invalid_or_excessive_pattern");
                    }
                };
                match hits.rows.as_slice() {
                    [] => Err("pattern_missing"),
                    [hit] => Ok(hit.address),
                    _ => Err("pattern_ambiguous"),
                }
            }
        }
    }

    fn module_base(&self, name: &str) -> Option<u64> {
        let wanted = name.trim_matches('"');
        match self.source {
            PlanSource::Image(memory) => memory
                .module_list
                .iter()
                .find(|m| m.name.eq_ignore_ascii_case(wanted))
                .map(|m| m.base),
            PlanSource::Live(session) => session.module(wanted).ok().map(|m| m.base),
        }
    }

    fn has_bytes(&self, address: u64, count: usize) -> bool {
        match self.source {
            PlanSource::Image(memory) => memory.bytes(address, count).is_some(),
            PlanSource::Live(session) => session.read_bytes(address, count).is_ok(),
        }
    }

    fn prepare(
        &mut self,
        table: &Table,
        scope: &mut Scope,
        steps: &mut Vec<ImageStep>,
        phase: Phase,
        line: usize,
        text: &str,
    ) -> Result<(), &'static str> {
        use crate::scan::StaticExpr;
        let (op, rest) = operation(text);
        if op.eq_ignore_ascii_case("aobscan") || op.eq_ignore_ascii_case("aobscanmodule") {
            if phase == Phase::Disable || text.len() > 16384 {
                return Err("invalid_pattern_declaration");
            }
            let args = rest
                .strip_prefix('(')
                .and_then(|s| s.strip_suffix(')'))
                .ok_or("bad_arguments")?;
            let mut fields = super::plan::fields(args);
            let name = fields.next().ok_or("missing_name")?;
            let module = if op.eq_ignore_ascii_case("aobscanmodule") {
                Some(fields.next().ok_or("missing_module")?)
            } else {
                None
            };
            let low = fields.next().ok_or("missing_pattern")?;
            if fields.next().is_some() {
                return Err("bad_arguments");
            }
            let at = self.aob_unique(module, low)?;
            scope.enter(phase);
            return scope.declare(table, phase, line, &format!("define({name},#{at})"));
        }
        scope.enter(phase);
        if op.eq_ignore_ascii_case("registersymbol") || op.eq_ignore_ascii_case("unregistersymbol")
        {
            let register = op.eq_ignore_ascii_case("registersymbol");
            let args = rest
                .strip_prefix('(')
                .and_then(|s| s.strip_suffix(')'))
                .ok_or("bad_arguments")?
                .trim();
            let wildcard = !register && args == "*";
            if text.len() > 4096 || (!wildcard && !super::names_valid(args)) {
                return Err("invalid_names");
            }
            // Expand only this record's exports, never symbols from Lua or
            // another active record.
            let items: Vec<String> = if wildcard {
                scope.exported.iter().cloned().collect()
            } else {
                args.split(',')
                    .flat_map(str::split_ascii_whitespace)
                    .map(str::to_owned)
                    .collect()
            };
            for item in items {
                let name = item.to_ascii_lowercase();
                if steps.len() >= 256 {
                    return Err("symbol_limit");
                }
                if register {
                    if !scope.names.contains_key(&name)
                        && !scope.pending.contains_key(&(phase, name.clone()))
                    {
                        return Err("unknown_symbol");
                    }
                    scope.exported.insert(name.clone());
                } else if !scope.exported.remove(&name) {
                    return Err("unregistered_symbol");
                } else if !scope
                    .definitions
                    .iter()
                    .any(|d| d.name == name && d.visible(phase, line))
                {
                    scope.names.remove(&name);
                }
                steps.push(ImageStep {
                    phase,
                    line,
                    expression: item,
                    action: ImageAction::Symbol(register, None),
                });
            }
            return Ok(());
        }
        if op.eq_ignore_ascii_case("label") {
            let name = rest
                .strip_prefix('(')
                .and_then(|s| s.strip_suffix(')'))
                .ok_or("bad_label")?
                .trim()
                .to_ascii_lowercase();
            if !identifier(&name)
                || name.len() > 256
                || name.bytes().all(|c| c.is_ascii_hexdigit())
                || phase == Phase::Shared
                || scope.pending.len() >= 256
            {
                return Err("bad_label");
            }
            if scope.names.contains_key(&name)
                || table.symbols.contains_key(&name)
                || scope.pending.insert((phase, name), line).is_some()
            {
                return Err("duplicate_label");
            }
            return Ok(());
        }
        let (origin, row) = match super::plan::split_origin(text) {
            Some((name, row)) => (Some(name.trim()), row.trim()),
            None => (None, text),
        };
        let (command, data) = operation(row);
        let width = match command.to_ascii_lowercase().as_str() {
            "db" => 1,
            "dw" => 2,
            "dd" => 4,
            "dq" => 8,
            _ if origin.is_some() && row.is_empty() => 0,
            _ if origin.is_some() => return Err("unsupported"),
            _ => return scope.check_line(table, steps, phase, line, text),
        };
        if !self.writable {
            return Err(match self.source {
                PlanSource::Image(_) => "requires_simulated_writes",
                PlanSource::Live(_) => "read_only",
            });
        }
        if phase == Phase::Shared || steps.len() >= 256 || text.len() > 16384 {
            return Err("invalid_data_row");
        }
        if let Some(origin) = origin {
            let key = origin.to_ascii_lowercase();
            if scope.pending.remove(&(phase, key.clone())).is_some() {
                let at = scope.cursor.ok_or("label_without_origin")?;
                scope.declare(table, phase, line, &format!("define({origin},#{at})"))?;
                for step in steps.iter_mut() {
                    if step.phase == phase
                        && step.expression.eq_ignore_ascii_case(&key)
                        && let ImageAction::Symbol(true, address) = &mut step.action
                    {
                        *address = Some(at);
                    }
                }
            } else {
                let address = match table.aa_expression(origin, &scope.names) {
                    Ok(StaticExpr::Number(n)) if n > 0 => n as u64,
                    Ok(StaticExpr::Relative(name, offset)) => self
                        .module_base(&name)
                        .and_then(|base| base.checked_add_signed(offset))
                        .ok_or("unresolved_data_address")?,
                    _ => return Err("unresolved_data_address"),
                };
                if !self.has_bytes(address, 1) {
                    return Err("missing_data_span");
                }
                scope.cursor = Some(address);
            }
        }
        if width == 0 {
            return Ok(());
        }
        let address = scope.cursor.ok_or("missing_data_origin")?;
        let mut bytes = Vec::new();
        for part in data.split(',') {
            if part.trim().is_empty() {
                return Err("invalid_data_row");
            }
            for token in part.split_ascii_whitespace() {
                if !super::plan::integer(token) {
                    return Err(if width == 1 {
                        "invalid_byte"
                    } else {
                        "invalid_integer"
                    });
                }
                let n = super::plan::literal(token, width).ok_or("integer_range")?;
                bytes.extend_from_slice(&n.to_le_bytes()[..width]);
                if bytes.len() > 4096 {
                    return Err("invalid_data_row");
                }
            }
        }
        if !self.has_bytes(address, bytes.len()) {
            return Err("missing_data_span");
        }
        scope.cursor = address.checked_add(bytes.len() as u64);
        steps.push(ImageStep {
            phase,
            line,
            expression: format!("{address:X}"),
            action: ImageAction::Store(command.to_ascii_lowercase(), bytes),
        });
        Ok(())
    }
}

fn assertion(
    table: &Table,
    scope: &Scope,
    phase: Phase,
    line: usize,
    args: &str,
) -> std::result::Result<ImageStep, &'static str> {
    let mut args = super::plan::fields(args.strip_suffix(')').ok_or("bad_assert")?);
    let (Some(source), Some(pattern), None) = (args.next(), args.next(), args.next()) else {
        return Err("bad_assert");
    };
    match table.aa_expression(source, &scope.names) {
        Ok(StaticExpr::Number(n)) if n > 0 => (),
        Ok(StaticExpr::Relative(..) | StaticExpr::Indirect) => (),
        _ => return Err("invalid_source"),
    }
    let expected = crate::scan::offline::pattern(pattern).map_err(|_| "invalid_pattern")?;
    Ok(ImageStep {
        phase,
        line,
        expression: source.to_owned(),
        action: ImageAction::Verify(expected),
    })
}

pub(crate) enum ConditionError {
    Rejected(Finding),
    Incomplete,
    Aborted(anyhow::Error),
}

// Keep the original operation, phase and line at the point of rejection.
// Do not put operands, paths, or unbounded source text in diagnostics.
fn rejected(phase: Phase, line: usize, text: &str, code: &'static str) -> Finding {
    let (name, _) = operation(text);
    let operation = if name.ends_with(':') {
        "origin".to_owned()
    } else if identifier(name) && name.len() <= 48 {
        name.to_ascii_lowercase()
    } else {
        "other".to_owned()
    };
    Finding {
        phase,
        line,
        code,
        operation,
    }
}

impl Scope {
    fn check_line(
        &mut self,
        table: &Table,
        steps: &mut Vec<ImageStep>,
        phase: Phase,
        line: usize,
        text: &str,
    ) -> Result<(), &'static str> {
        self.enter(phase);
        if let Some((name, args)) = text.split_once('(')
            && name.trim().eq_ignore_ascii_case("assert")
        {
            if steps.len() >= 256 || text.len() > 16384 {
                Err("assert_limit")
            } else {
                assertion(table, self, phase, line, args).map(|check| steps.push(check))
            }
        } else {
            self.declare(table, phase, line, text)
        }
    }
}

impl Table {
    // Diagnostic only. Do not construct a program or remove lines from the source.
    pub(super) fn next_after_alloc(
        &self,
        source: &str,
        declarations: &std::collections::BTreeSet<usize>,
    ) -> Option<Finding> {
        let mut scope = Scope::default();
        let mut steps = Vec::new();
        let mut next = None;
        let mut budget = 0;
        Script::walk(source, &mut budget, 0, &mut Default::default(), |event| {
            if let Event::Assembly(phase, line, text) = event
                && next.is_none()
                && !(declarations.contains(&line)
                    && operation(text).0.eq_ignore_ascii_case("alloc"))
                && let Err(code) = scope.check_line(self, &mut steps, phase, line, text)
            {
                next = Some(rejected(phase, line, text, code));
            }
        });
        next
    }

    /// Preflight the entire record before starting even the table initializer.
    /// Image writes require a private, explicitly enabled simulation.
    pub(crate) fn lua_conditions(&self, source: &str) -> Result<Conditions, ConditionError> {
        self.image_conditions(source, None)
    }

    pub(crate) fn image_conditions(
        &self,
        source: &str,
        mut image: Option<&mut ImagePlan<'_>>,
    ) -> Result<Conditions, ConditionError> {
        let mut steps = Vec::new();
        let mut scope = Scope::default();
        let mut problem = None;
        let mut budget = 256;
        let (script, _) = Script::walk(source, &mut budget, 0, &mut Default::default(), |event| {
            if matches!(event, Event::Lua(_) | Event::Section(_, _)) {
                scope.cursor = None;
            }
            if let Event::Assembly(phase, line, text) = event
                && problem.is_none()
                && let Err(code) = match image.as_deref_mut() {
                    Some(plan) => plan.prepare(self, &mut scope, &mut steps, phase, line, text),
                    None => scope.check_line(self, &mut steps, phase, line, text),
                }
            {
                problem = Some(ConditionError::Rejected(rejected(phase, line, text, code)));
            }
        });
        if let Some(err) = image.as_mut().and_then(|plan| plan.abort.take()) {
            return Err(ConditionError::Aborted(err));
        }
        if let Some(error) = problem {
            return Err(error);
        }
        if let Some(((phase, _), line)) = scope.pending.iter().min_by_key(|(_, line)| *line) {
            return Err(ConditionError::Rejected(rejected(
                *phase,
                *line,
                "label",
                "unplaced_label",
            )));
        }
        if script.partial || (scope.definitions.is_empty() && steps.is_empty()) {
            return Err(ConditionError::Incomplete);
        }
        Ok(Conditions {
            definitions: scope.definitions,
            steps,
        })
    }
}

// Inspect all assembly lines using the same lexer as image preparation.
// Addresses, bounds and patterns still require the selected image.
impl Script {
    pub(crate) fn image_operations(source: &str) -> anyhow::Result<bool> {
        let mut data = false;
        let mut problem = None;
        let (script, _) = Script::walk(source, &mut 256, 0, &mut Default::default(), |event| {
            let Event::Assembly(_, line, text) = event else {
                return;
            };
            if problem.is_some() {
                return;
            }
            let (origin, row) = match super::plan::split_origin(text) {
                Some((_, row)) => (true, row.trim()),
                None => (false, text),
            };
            let (op, _) = operation(row);
            match op.to_ascii_lowercase().as_str() {
                "" if origin => data = true,
                "db" | "dw" | "dd" | "dq" => data = true,
                "aobscan" | "aobscanmodule" | "define" | "assert" | "label" | "registersymbol"
                | "unregistersymbol"
                    if !origin => {}
                _ => problem = Some(line),
            }
        });
        if let Some(line) = problem {
            anyhow::bail!("Unsupported image operation at line {line}")
        }
        anyhow::ensure!(!script.partial, "Incomplete image script");
        Ok(data)
    }
}
