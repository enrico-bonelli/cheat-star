//! One neighborhood per name or record ID, without multiplying edges for
//! ambiguous sources. All indices refer to the current compatibility report.
use super::{LuaAction, Origin, Report, Target};
use crate::Table;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Link {
    Entry(usize),
    Lua(usize),
    Definition(usize),
}

#[derive(Default, Debug)]
pub struct Links {
    pub symbol: Option<usize>,
    pub sources: Vec<Link>,
    pub uses: Vec<Link>,
}

impl Links {
    pub fn ambiguous(&self, key: &Target) -> bool {
        match key {
            Target::Record(_) => self.uses.len() > 1,
            _ => self.sources.len() > 1,
        }
    }
}

impl Report {
    pub(super) fn build_graph(&self, table: &Table) -> BTreeMap<Target, Links> {
        let mut graph = BTreeMap::<Target, Links>::new();
        for (index, symbol) in self.symbols.iter().enumerate() {
            let key = if symbol.origin == Origin::Module {
                Target::Module(symbol.name.clone())
            } else {
                Target::Symbol(symbol.name.clone())
            };
            let links = graph.entry(key).or_default();
            links.symbol = Some(index);
            if symbol.origin == Origin::Table {
                links.sources.push(Link::Definition(index));
            } else {
                links
                    .sources
                    .extend(symbol.providers.iter().copied().map(Link::Entry));
            }
            links
                .uses
                .extend(symbol.entries.iter().copied().map(Link::Entry));
        }
        for (i, call) in self.lua.calls.iter().enumerate() {
            let links = graph.entry(call.target.clone()).or_default();
            match call.action {
                LuaAction::Record => links.sources.push(Link::Lua(i)),
                LuaAction::Register => {
                    // Cleanup code and shadowed names are listed in Lua, but
                    // must not look like providers for ordinary CT addresses.
                    if !call.disabling
                        && !links
                            .symbol
                            .is_some_and(|s| self.symbols[s].origin == Origin::Table)
                    {
                        links.sources.push(Link::Lua(i));
                    }
                }
                LuaAction::Unregister => links.uses.push(Link::Lua(i)),
                _ => links.uses.push(Link::Lua(i)),
            }
        }
        for (i, entry) in table.entries.iter().enumerate() {
            if let Ok(id) = entry.id.trim().parse::<u32>()
                && let Some(links) = graph.get_mut(&Target::Record(id))
            {
                links.uses.push(Link::Entry(i));
            }
        }
        graph
    }
}
