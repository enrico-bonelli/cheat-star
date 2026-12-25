//! Explicit, offline Lua 5.3 evaluation. Loading or editing a table never calls this module.
use crate::{
    Table,
    compat::{Block, Phase, Script},
};
use anyhow::{Context, Result, ensure};
use mlua::{ChunkMode, Lua, LuaOptions, StdLib};
use serde::Serialize;

const MEMORY: usize = 64 * 1024 * 1024;

#[derive(Debug, Serialize, Default)]
pub struct SyntaxReport {
    pub table_chunks: usize,
    pub embedded_chunks: usize,
    pub mixed_records: usize,
    pub errors: Vec<Diagnostic>,
}

#[derive(Debug, Serialize)]
pub struct Diagnostic {
    pub entry: Option<usize>,
    pub id: Option<String>,
    pub phase: Phase,
    pub first_line: usize,
    /// One-based line in the decoded XML field, when provided by the compiler.
    pub line: Option<usize>,
    pub error: String,
}

fn vm() -> mlua::Result<Lua> {
    let lua = Lua::new_with(
        StdLib::MATH | StdLib::STRING | StdLib::TABLE | StdLib::UTF8,
        LuaOptions::default(),
    )?;
    lua.set_memory_limit(MEMORY)?;
    Ok(lua)
}

fn compile(lua: &Lua, chunk: Block<'_>) -> mlua::Result<mlua::Function> {
    lua.load(chunk.source.trim_start_matches('\u{feff}'))
        .set_name(format!("={:?}", chunk.phase))
        .set_mode(ChunkMode::Text)
        .into_function()
}

fn diagnostic_line(chunk: Block<'_>, error: &mlua::Error) -> Option<usize> {
    let mlua::Error::SyntaxError { message, .. } = error else {
        return None;
    };
    let relative = message.split(':').nth(1)?.parse::<usize>().ok()?;
    Some(chunk.first_line + relative.saturating_sub(1))
}

impl Table {
    // CE runs each tab as an independent chunk, sharing globals only. Never
    // splice source across a return, local declaration or unfinished expression.
    pub(crate) fn lua_initializers(&self) -> impl Iterator<Item = Block<'_>> {
        let source = self.lua.as_deref().unwrap_or_default();
        let tabs = self.lua_tabs();
        let plain = tabs.is_empty().then_some(Block {
            phase: Phase::Table,
            first_line: 1,
            source,
        });
        plain
            .into_iter()
            .chain(tabs.iter().filter_map(move |tab| {
                Some(Block {
                    phase: Phase::Table,
                    first_line: tab.first_line,
                    source: source.get(tab.bytes.clone())?,
                })
            }))
            .filter(|chunk| !chunk.source.trim().is_empty())
    }

    /// Only compile, never call, the table script and each Lua section.
    pub fn check_lua(&self) -> Result<SyntaxReport> {
        self.inspect_lua(|_, _, _| Ok(()))
    }

    fn inspect_lua(
        &self,
        visit: impl FnMut(Option<usize>, Block<'_>, mlua::Function) -> Result<()>,
    ) -> Result<SyntaxReport> {
        self.inspect_selected(None, visit)
    }

    fn inspect_selected(
        &self,
        selected: Option<usize>,
        mut visit: impl FnMut(Option<usize>, Block<'_>, mlua::Function) -> Result<()>,
    ) -> Result<SyntaxReport> {
        let lua = vm()?;
        let mut report = SyntaxReport::default();
        let mut check = |entry: Option<usize>, chunk: Block<'_>| -> Result<()> {
            if entry.is_some() {
                report.embedded_chunks += 1
            } else {
                report.table_chunks += 1
            }
            ensure!(report.embedded_chunks <= 16384, "Too many Lua blocks");
            match compile(&lua, chunk) {
                Ok(function) => visit(entry, chunk, function)?,
                Err(e) => {
                    let line = diagnostic_line(chunk, &e);
                    report.errors.push(Diagnostic {
                        line,
                        entry,
                        id: entry.map(|i| self.entries[i].id.chars().take(128).collect()),
                        phase: chunk.phase,
                        first_line: chunk.first_line,
                        error: e.to_string(),
                    });
                }
            }
            Ok(())
        };
        for chunk in self.lua_initializers() {
            check(None, chunk)?;
        }
        for (i, e) in self.entries.iter().enumerate() {
            if selected.is_some_and(|index| index != i) {
                continue;
            }
            let Some(script) = &e.script else { continue };
            let (blocks, mixed) =
                Script::lua_blocks(script).with_context(|| format!("Entry {i}"))?;
            report.mixed_records += usize::from(mixed && !blocks.is_empty());
            for chunk in blocks {
                check(Some(i), chunk)?;
            }
        }
        Ok(report)
    }
}

mod audit;
pub use audit::{ApiReport, Availability, CallSite, GlobalCalls, LocalApiReport, RecordReference};
mod runtime;
pub use runtime::{
    AaBlocker, Capability, DependencyChange, FnUiBridge, HotkeyCheck, HotkeyOwner, KeyboardReport,
    LivePulseReport, LiveStepReport, LuaProfile, LuaProfiles, MixedCheck, MixedRecord,
    NativeApiProfile, PersistentLiveLua, Preflight, RecordSelector, Responses, Run, Session,
    TimerReport, UiAnswer, UiBridge, UiChannelBridge, UiPrompt, UiPromptReceiver, UiRequest,
    VirtualReport, WriteReport, ui_channel,
};

#[cfg(test)]
mod tests;
