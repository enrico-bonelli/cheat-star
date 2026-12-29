//! Static table analysis. No session is needed and scripts are never executed.
mod assembler;
mod graph;
mod lua;
use crate::Table;
pub use assembler::{
    AaBackend, AaCheck, AaPatch, AaResult, InjectionKind, InjectionTemplate,
    InjectionTemplateOptions, Phase, Registration, Script, check_aa_script, check_aa_script_image,
    check_aa_script_session, engine, generate_injection_template_image,
    generate_injection_template_session, plan, repair, run_aa_record_session, run_aa_script,
    run_aa_script_image, run_aa_script_session, template,
};
pub(crate) use assembler::{Block, identifier};
pub use graph::{Link, Links};
pub use lua::{LuaAction, LuaCall, LuaIndex, Target};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Status {
    Standalone,
    External,
    Unsupported,
    Script,
    Group,
}

impl Status {
    pub const ALL: [Self; 5] = [
        Self::Standalone,
        Self::External,
        Self::Unsupported,
        Self::Script,
        Self::Group,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Standalone => "Standalone",
            Self::External => "External",
            Self::Unsupported => "Unsupported",
            Self::Script => "Scripts",
            Self::Group => "Groups",
        }
    }
}

pub struct Row {
    pub status: Status,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    Table,
    External,
    Module,
}

pub struct Symbol {
    pub name: String,
    pub origin: Origin,
    pub definition: Option<String>,
    pub issue: Option<String>,
    /// Indices of compiled rows that depend on this symbol, including aliases.
    pub entries: Vec<usize>,
    /// Script entry indices with a literal declaration of this name.
    /// These are candidates only. A table definition still takes priority.
    pub providers: Vec<usize>,
}

pub struct Report {
    /// Indices match the table at the time this report was generated.
    pub rows: Vec<Row>,
    pub symbols: Vec<Symbol>,
    pub scripts: BTreeMap<usize, Script>,
    pub has_lua: bool,
    pub lua: LuaIndex,
    pub graph: BTreeMap<Target, Links>,
}

impl Report {
    /// Each compiled expression has at most one external base.
    pub fn script_dependents(&self) -> usize {
        self.symbols
            .iter()
            .filter(|s| s.origin == Origin::External && !s.providers.is_empty())
            .map(|s| s.entries.len())
            .sum()
    }

    pub fn count(&self, status: Status) -> usize {
        self.rows.iter().filter(|r| r.status == status).count()
    }
}

impl Table {
    pub fn compatibility(&self) -> Report {
        let mut uses = BTreeMap::<(Origin, String), Vec<usize>>::new();
        for key in self.symbols.keys() {
            uses.entry((Origin::Table, key.clone())).or_default();
        }
        let mut scripts = BTreeMap::new();
        let mut lua = LuaIndex::default();
        for block in self.lua_initializers() {
            lua.chunk(None, block);
        }
        let mut budget = assembler::MAX_NAMES;
        let mut providers = BTreeMap::<String, Vec<usize>>::new();
        let mut rows = Vec::with_capacity(self.entries.len());
        for (index, e) in self.entries.iter().enumerate() {
            let (status, detail) = if e.script.is_some() || e.kind == "Auto Assembler Script" {
                let script = Script::analyze(
                    e.script.as_deref().unwrap_or_default(),
                    &mut budget,
                    index,
                    &mut lua,
                );
                for name in script.exports.keys() {
                    let origin = if self.symbols.contains_key(name) {
                        Origin::Table
                    } else {
                        Origin::External
                    };
                    uses.entry((origin, name.clone())).or_default();
                    providers.entry(name.clone()).or_default().push(index);
                }
                scripts.insert(index, script);
                (
                    Status::Script,
                    "Auto Assembler · preserved, never executed".into(),
                )
            } else if e.kind == "Group" {
                (
                    Status::Group,
                    format!("{} nested entries", e.end - index - 1),
                )
            } else if e.layout.is_none() {
                (
                    Status::Unsupported,
                    format!(
                        "Unsupported type · {}",
                        e.custom_type.as_ref().unwrap_or(&e.kind)
                    ),
                )
            } else {
                match self.inspect_address(index) {
                    Err(err) => (Status::Unsupported, format!("{err:#}")),
                    Ok((plan, definitions)) => {
                        let external = plan
                            .symbol()
                            .map(|name| (Origin::External, name))
                            .or_else(|| plan.module().map(|name| (Origin::Module, name)));
                        let mut detail = plan.kind.name().to_owned();
                        if !definitions.is_empty() {
                            detail.push_str(" · table ");
                            detail.push_str(&definitions.join(", "));
                            for name in definitions {
                                uses.entry((Origin::Table, name)).or_default().push(index);
                            }
                        }
                        if let Some((origin, name)) = external {
                            uses.entry((origin, name.into())).or_default().push(index);
                            detail.push_str(if origin == Origin::Module {
                                " · module "
                            } else {
                                " · symbol or module "
                            });
                            detail.push_str(name);
                            (Status::External, detail)
                        } else {
                            (Status::Standalone, detail)
                        }
                    }
                }
            };
            rows.push(Row { status, detail });
        }
        let mut symbols: Vec<_> = uses
            .into_iter()
            .map(|((origin, name), entries)| {
                let (definition, issue) = if origin == Origin::Table {
                    (
                        self.symbols[&name].clone(),
                        self.check_symbol(&name).err().map(|err| format!("{err:#}")),
                    )
                } else {
                    (None, None)
                };
                let providers = if origin == Origin::Module {
                    Vec::new()
                } else {
                    providers.remove(&name).unwrap_or_default()
                };
                Symbol {
                    providers,
                    name,
                    origin,
                    definition,
                    issue,
                    entries,
                }
            })
            .collect();
        symbols.sort_by_key(|s| std::cmp::Reverse(s.entries.len()));
        let mut report = Report {
            graph: BTreeMap::new(),
            rows,
            symbols,
            scripts,
            has_lua: self.lua.is_some(),
            lua,
        };
        report.graph = report.build_graph(self);
        report
    }
}
