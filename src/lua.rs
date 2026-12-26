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

const DATES: [&str; 3] = ["date", "time", "difftime"];
const DATE_FUNCTIONS: &str = "cheat-star date functions";

fn vm() -> mlua::Result<Lua> {
    let lua = Lua::new_with(
        StdLib::MATH | StdLib::STRING | StdLib::TABLE | StdLib::UTF8 | StdLib::OS,
        LuaOptions::default(),
    )?;
    lua.set_memory_limit(MEMORY)?;
    // Only the calendar is harmless. The rest of `os` can run programs and
    // delete files, so no script may reach it.
    let os: mlua::Table = lua.globals().raw_get("os")?;
    let dates = lua.create_table()?;
    for name in DATES {
        dates.raw_set(name, os.raw_get::<mlua::Function>(name)?)?;
    }
    os.clear()?;
    lua.globals().raw_set("os", mlua::Value::Nil)?;
    lua.set_named_registry_value(DATE_FUNCTIONS, dates)?;
    Ok(lua)
}

fn compile(lua: &Lua, chunk: Block<'_>) -> mlua::Result<mlua::Function> {
    compile_named(lua, chunk.source, format!("={:?}", chunk.phase))
}

fn compile_named(lua: &Lua, source: &str, name: String) -> mlua::Result<mlua::Function> {
    lua.load(source.trim_start_matches('\u{feff}'))
        .set_name(name)
        .set_mode(ChunkMode::Text)
        .into_function()
}

/// Return true when a Lua source snippet contains a `local` keyword token
/// outside line/block comments and string literals.
fn has_local_keyword(source: &str) -> bool {
    let bytes = source.as_bytes();
    let n = bytes.len();
    let mut i = 0;
    while i < n {
        // Line or long comment `--`
        if bytes[i] == b'-' && i + 1 < n && bytes[i + 1] == b'-' {
            i += 2;
            if i < n && bytes[i] == b'[' {
                let mut eq = 0;
                let mut j = i + 1;
                while j < n && bytes[j] == b'=' {
                    eq += 1;
                    j += 1;
                }
                if j < n && bytes[j] == b'[' {
                    i = j + 1;
                    while i < n {
                        if bytes[i] == b']' {
                            let mut k = i + 1;
                            let mut seen = 0;
                            while k < n && bytes[k] == b'=' && seen < eq {
                                seen += 1;
                                k += 1;
                            }
                            if seen == eq && k < n && bytes[k] == b']' {
                                i = k + 1;
                                break;
                            }
                        }
                        i += 1;
                    }
                    continue;
                }
            }
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Quoted string
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            i += 1;
            while i < n && bytes[i] != q {
                if bytes[i] == b'\\' && i + 1 < n {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if i < n {
                i += 1;
            }
            continue;
        }
        // Long bracket string `[=[ ... ]=]`
        if bytes[i] == b'[' && i + 1 < n && (bytes[i + 1] == b'[' || bytes[i + 1] == b'=') {
            let mut eq = 0;
            let mut j = i + 1;
            while j < n && bytes[j] == b'=' {
                eq += 1;
                j += 1;
            }
            if j < n && bytes[j] == b'[' {
                i = j + 1;
                while i < n {
                    if bytes[i] == b']' {
                        let mut k = i + 1;
                        let mut seen = 0;
                        while k < n && bytes[k] == b'=' && seen < eq {
                            seen += 1;
                            k += 1;
                        }
                        if seen == eq && k < n && bytes[k] == b']' {
                            i = k + 1;
                            break;
                        }
                    }
                    i += 1;
                }
                continue;
            }
        }
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            if &bytes[start..i] == b"local" {
                return true;
            }
            continue;
        }
        i += 1;
    }
    false
}

/// Shared blocks before `[ENABLE]` should only be concatenated with `[ENABLE]`
/// / `[DISABLE]` when they were NOT closed by `{$asm}`, actually declare
/// `local` bindings needed across sections, and compile cleanly when joined
/// (so scripts ending with `return ''` or `do return end` run as independent
/// chunks without breaking or skipping `[ENABLE]`).
pub(crate) fn should_merge_shared(
    lua: &Lua,
    shared: &[Block<'_>],
    enable: &[Block<'_>],
    disable: &[Block<'_>],
) -> bool {
    if shared.is_empty() || (enable.is_empty() && disable.is_empty()) {
        return false;
    }
    if shared.iter().any(|b| b.closed_by_asm) {
        return false;
    }
    if !shared.iter().any(|b| has_local_keyword(b.source)) {
        return false;
    }
    for group in [enable, disable] {
        if group.is_empty() {
            continue;
        }
        let mut combined = shared.to_vec();
        combined.extend_from_slice(&group[..leading_blocks(group)]);
        let (_, joined) = join_lua_blocks(&combined);
        if compile_named(lua, &joined, "=check".into()).is_err() {
            return false;
        }
    }
    true
}

/// How many blocks of a section belong to the chunk that starts before it.
/// `{$asm}` ends that chunk, so a `return` inside it never skips later blocks.
pub(crate) fn leading_blocks(section: &[Block<'_>]) -> usize {
    section
        .iter()
        .position(|b| b.closed_by_asm)
        .map_or(section.len(), |i| i + 1)
}

/// Concatenate multiple Lua blocks from the same script into one chunk while
/// preserving line numbers so `local` declarations before `[ENABLE]` remain in
/// scope inside `[ENABLE]` and `[DISABLE]`.
fn join_lua_blocks(blocks: &[Block<'_>]) -> (usize, String) {
    let first_line = blocks[0].first_line;
    let mut out = String::new();
    let mut line = first_line;
    for (i, b) in blocks.iter().enumerate() {
        if i > 0 {
            let gap = b.first_line.saturating_sub(line).max(1);
            for _ in 0..gap {
                out.push('\n');
            }
            line += gap;
        }
        let src = b.source.trim_start_matches('\u{feff}');
        out.push_str(src);
        line += src.bytes().filter(|&c| c == b'\n').count();
    }
    (first_line, out)
}

fn diagnostic_line(chunk: Block<'_>, error: &mlua::Error) -> Option<usize> {
    let mlua::Error::SyntaxError { message, .. } = error else {
        return None;
    };
    let relative = message.split(':').nth(1)?.parse::<usize>().ok()?;
    Some(chunk.first_line + relative.saturating_sub(1))
}

/// Compile a standalone Lua script chunk without executing it.
pub fn validate_lua_chunk(source: &str) -> Result<()> {
    let lua = vm().context("Could not initialize Lua compiler")?;
    compile_named(&lua, source, "=TableLua".into())
        .map(|_| ())
        .map_err(|err| anyhow::anyhow!("{err}"))
}

/// Validate an Auto Assembler / embedded `{$lua}` script without executing it.
pub fn validate_entry_script(source: &str) -> Result<String> {
    let mut budget = 0usize;
    let parsed = Script::analyze(source, &mut budget, 0, &mut Default::default());
    let (blocks, _mixed) = Script::lua_blocks(source)?;
    if !blocks.is_empty() {
        let lua = vm().context("Could not initialize Lua compiler")?;
        let shared: Vec<_> = blocks
            .iter()
            .copied()
            .filter(|b| b.phase == Phase::Shared)
            .collect();
        let enable: Vec<_> = blocks
            .iter()
            .copied()
            .filter(|b| b.phase == Phase::Enable)
            .collect();
        let disable: Vec<_> = blocks
            .iter()
            .copied()
            .filter(|b| b.phase == Phase::Disable)
            .collect();
        if should_merge_shared(&lua, &shared, &enable, &disable) {
            for (phase, group) in [(Phase::Enable, enable), (Phase::Disable, disable)] {
                if group.is_empty() {
                    continue;
                }
                let mut combined = shared.clone();
                let lead = leading_blocks(&group);
                combined.extend_from_slice(&group[..lead]);
                let (first_line, joined) = join_lua_blocks(&combined);
                let block = Block {
                    phase,
                    first_line,
                    source: &joined,
                    closed_by_asm: false,
                };
                for block in std::iter::once(block).chain(group.into_iter().skip(lead)) {
                    if let Err(err) = compile(&lua, block) {
                        if let Some(line) = diagnostic_line(block, &err) {
                            anyhow::bail!("Line {line}: {err}");
                        }
                        anyhow::bail!("{err}");
                    }
                }
            }
        } else {
            for block in blocks.iter().copied() {
                if let Err(err) = compile(&lua, block) {
                    if let Some(line) = diagnostic_line(block, &err) {
                        anyhow::bail!("Line {line}: {err}");
                    }
                    anyhow::bail!("{err}");
                }
            }
        }
    }
    let mut parts = Vec::new();
    if parsed.enable {
        parts.push("[ENABLE]");
    }
    if parsed.disable {
        parts.push("[DISABLE]");
    }
    if !blocks.is_empty() {
        parts.push("Lua OK");
    }
    if parts.is_empty() {
        Ok("Syntax OK (no [ENABLE]/[DISABLE] sections)".into())
    } else {
        Ok(format!("Valid: {}", parts.join(" · ")))
    }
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
            closed_by_asm: false,
        });
        plain
            .into_iter()
            .chain(tabs.iter().filter_map(move |tab| {
                Some(Block {
                    phase: Phase::Table,
                    first_line: tab.first_line,
                    source: source.get(tab.bytes.clone())?,
                    closed_by_asm: false,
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
    AaBlocker, Capability, Control, ControlKind, DependencyChange, FnUiBridge, FormAction,
    FormEvent, FormHost, HotkeyCheck, HotkeyOwner, KeyboardReport, LivePulseReport, LiveStepReport,
    LuaProfile, LuaProfiles, MixedCheck, MixedRecord, NativeApiProfile, PersistentLiveLua,
    Preflight, RecordSelector, Responses, Run, Session, TimerReport, UiAnswer, UiBridge,
    UiChannelBridge, UiPrompt, UiPromptReceiver, UiRequest, VirtualReport, WriteReport, ui_channel,
};

#[cfg(test)]
mod tests;
