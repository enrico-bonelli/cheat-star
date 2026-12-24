//! Expression aliases only. Never substitute text into a Lua block or AA operation.
use super::plan::{Finding, operation};
use super::{Event, Phase, Script, identifier};
use crate::{Table, scan::StaticExpr};
use serde::Serialize;
use std::collections::BTreeMap;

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
}

pub(super) fn is_define(text: &str) -> bool {
    text.split(['(', ' ', '\t'])
        .next()
        .is_some_and(|s| s.eq_ignore_ascii_case("define"))
}

impl Scope {
    pub fn enter(&mut self, phase: Phase) {
        if self
            .phase
            .replace(phase)
            .is_some_and(|previous| previous != phase && previous != Phase::Shared)
        {
            self.names.clear();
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
    Store(Vec<u8>),
}

/// Resolve unique patterns in the caller's original image. The resulting
/// alias obeys the same phase and line visibility rules as define.
pub(crate) struct ImagePlan<'a> {
    pub memory: &'a crate::scan::MemoryImage,
    pub simulate: bool,
    pub budget: crate::scan::offline::Budget,
}
impl ImagePlan<'_> {
    fn prepare(
        &mut self,
        table: &Table,
        scope: &mut Scope,
        steps: &mut Vec<ImageStep>,
        phase: Phase,
        line: usize,
        text: &str,
    ) -> Result<(), &'static str> {
        use crate::scan::{Request, StaticExpr};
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
            let range = if op.eq_ignore_ascii_case("aobscanmodule") {
                let raw = fields.next().ok_or("missing_module")?;
                let name = raw
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .unwrap_or(raw);
                let m = self
                    .memory
                    .module_list
                    .iter()
                    .find(|m| m.name.eq_ignore_ascii_case(name))
                    .ok_or("unknown_module")?;
                m.base..m.base + m.size.ok_or("unknown_module_size")?
            } else {
                0..u64::MAX
            };
            let low = fields.next().ok_or("missing_pattern")?;
            if fields.next().is_some() {
                return Err("bad_arguments");
            }
            let q = Request {
                range,
                low: low.into(),
                option: 1,
                vartype: 8,
                ..Default::default()
            };
            let hits = self
                .memory
                .search(q, None, &mut self.budget)
                .map_err(|_| "invalid_or_excessive_pattern")?;
            let at = match hits.addresses.as_slice() {
                [] => return Err("pattern_missing"),
                [at] => at,
                _ => return Err("pattern_ambiguous"),
            };
            scope.enter(phase);
            return scope.declare(table, phase, line, &format!("define({name},#{at})"));
        }
        // Only a literal byte row with its own address is executable.
        // No cursor, code, implicit allocation or process writer is involved.
        if let Some((origin, row)) = text.split_once(':')
            && let (op, data) = operation(row.trim())
            && op.eq_ignore_ascii_case("db")
        {
            if !self.simulate {
                return Err("requires_simulated_writes");
            }
            if phase == Phase::Shared || steps.len() >= 256 || text.len() > 16384 {
                return Err("invalid_data_row");
            }
            scope.enter(phase);
            let address = match table.aa_expression(origin.trim(), &scope.names) {
                Ok(StaticExpr::Number(n)) if n > 0 => n as u64,
                _ => return Err("unresolved_data_address"),
            };
            let bytes = data
                .split_ascii_whitespace()
                .map(|b| {
                    if b.len() != 2 || !b.bytes().all(|c| c.is_ascii_hexdigit()) {
                        return Err("invalid_byte");
                    }
                    u8::from_str_radix(b, 16).map_err(|_| "invalid_byte")
                })
                .collect::<Result<Vec<_>, _>>()?;
            if !(1..=4096).contains(&bytes.len())
                || self.memory.bytes(address, bytes.len()).is_none()
            {
                return Err("missing_data_span");
            }
            steps.push(ImageStep {
                phase,
                line,
                expression: format!("{address:X}"),
                action: ImageAction::Store(bytes),
            });
            return Ok(());
        }
        scope.check_line(table, steps, phase, line, text)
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
    /// Only scoped aliases and read-only pattern checks can accompany Lua.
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
        let mut budget = 0;
        let (script, _) = Script::walk(source, &mut budget, 0, &mut Default::default(), |event| {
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
        if let Some(error) = problem {
            return Err(error);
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
