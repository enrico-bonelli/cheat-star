//! A literal directive index for the compatibility report. It never evaluates
//! expressions, follows includes, invokes Lua or changes the address compiler.
use std::collections::BTreeMap;
mod defines;
pub mod engine;
pub mod plan;
pub mod repair;
pub mod template;
pub use engine::{
    AaBackend, AaCheck, AaPatch, AaResult, check_aa_script, check_aa_script_image,
    check_aa_script_session, run_aa_record_session, run_aa_script, run_aa_script_image,
    run_aa_script_session,
};
pub use template::{
    InjectionKind, InjectionTemplate, InjectionTemplateOptions, generate_injection_template_image,
    generate_injection_template_session,
};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Script {
    pub enable: bool,
    pub disable: bool,
    pub lua: bool,
    pub partial: bool,
    /// ASCII-folded names, deduplicated within each script.
    pub exports: BTreeMap<String, Registration>,
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct Registration {
    pub phase: Phase,
    /// One-based line number in the decoded AssemblerScript element.
    pub line: usize,
    pub unregister_line: Option<usize>,
}

// Bound index growth independently of the size limit on input XML.
pub(super) const MAX_NAMES: usize = 32_768;

#[derive(Default)]
struct Comments {
    end: Option<&'static str>,
}

/// Finds the end index (exclusive) of a `luacall(...)` directive starting at
/// the beginning of `text`, preserving Lua `{...}`, `//`, `/*`, `;`, and
/// escaped quotes inside the balanced argument list.
fn luacall_span(text: &str) -> Option<usize> {
    let head = text.get(..7)?;
    if !head.eq_ignore_ascii_case("luacall") {
        return None;
    }
    let after = &text[7..];
    let ws = after.len() - after.trim_start().len();
    let bytes = text.as_bytes();
    let open = 7 + ws;
    if bytes.get(open) != Some(&b'(') {
        return None;
    }
    let mut depth = 0usize;
    let mut i = open;
    let mut quote: Option<u8> = None;
    let mut escape = false;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'\'' | b'"' => quote = Some(b),
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    // Unclosed `luacall(` — preserve the rest of the line so the Lua parser
    // reports the syntax error cleanly instead of stripping Lua tokens.
    Some(bytes.len())
}

fn quoted_end(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    let quote = *bytes.first()?;
    let mut i = 1usize;
    let mut escape = false;
    while i < bytes.len() {
        let b = bytes[i];
        if escape {
            escape = false;
        } else if b == b'\\' {
            escape = true;
        } else if b == quote {
            return Some(i + 1);
        }
        i += 1;
    }
    None
}

impl Comments {
    // Preserve quoted strings as opaque tokens, so quoted directives never
    // become commands. A comment creates a token boundary.
    fn strip(&mut self, line: &str, out: &mut String) {
        out.clear();
        let mut rest = line;
        while !rest.is_empty() {
            if let Some(end) = self.end {
                let Some((_, tail)) = rest.split_once(end) else {
                    break;
                };
                self.end = None;
                rest = tail;
                out.push(' ');
                continue;
            }
            if out.trim().is_empty() {
                let trimmed = rest.trim_start();
                let leading = rest.len() - trimmed.len();
                if let Some(span) = luacall_span(trimmed) {
                    out.push_str(&rest[..leading + span]);
                    rest = &rest[leading + span..];
                    continue;
                }
            }
            let n = rest.find(['/', '{', ';', '"', '\'']).unwrap_or(rest.len());
            out.push_str(&rest[..n]);
            rest = &rest[n..];
            if rest.is_empty() || rest.starts_with("//") || rest.starts_with(';') {
                break;
            }
            if let Some(tail) = rest.strip_prefix("/*") {
                self.end = Some("*/");
                rest = tail;
            } else if rest.starts_with("{$") {
                let Some(n) = rest.find('}') else {
                    // A broken compiler directive is still AA, never a comment.
                    out.push_str(rest);
                    break;
                };
                out.push_str(&rest[..=n]);
                rest = &rest[n + 1..];
            } else if let Some(tail) = rest.strip_prefix('{') {
                self.end = Some("}");
                rest = tail;
            } else if rest.starts_with(['"', '\'']) {
                let Some(end) = quoted_end(rest) else {
                    out.push_str(rest);
                    break;
                };
                out.push_str(&rest[..end]);
                rest = &rest[end..];
            } else {
                out.push('/');
                rest = &rest[1..];
            }
        }
    }
}

pub(crate) fn identifier(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && !name.as_bytes()[0].is_ascii_digit()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.'))
}

fn names_valid(names: &str) -> bool {
    !names.split(',').any(|part| part.trim().is_empty())
        && names
            .split(',')
            .flat_map(str::split_ascii_whitespace)
            .all(identifier)
}

fn marker(text: &str, name: &str) -> bool {
    if !text
        .get(..name.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(name))
    {
        return false;
    }
    let rest = text[name.len()..].trim_start();
    rest.is_empty() || rest.starts_with("//") || rest.starts_with("--") || rest.starts_with(';')
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub enum Phase {
    Table,
    Shared,
    Enable,
    Disable,
}

#[derive(Clone, Copy)]
pub(crate) struct Block<'a> {
    pub phase: Phase,
    pub first_line: usize,
    pub source: &'a str,
    /// True when closed explicitly by `{$asm}` (never merged with a later phase).
    pub closed_by_asm: bool,
}

// Lua borrows the original script. AA text borrows the per-line comment buffer.
enum Event<'a, 'line> {
    Lua(Block<'a>),
    Section(Phase, usize),
    SymbolWarning {
        phase: Phase,
        line: usize,
        code: &'static str,
        name: &'line str,
        previous: Option<usize>,
    },
    Assembly(Phase, usize, &'line str),
}

impl Script {
    pub(crate) fn analyze(
        source: &str,
        budget: &mut usize,
        entry: usize,
        index_lua: &mut super::LuaIndex,
    ) -> Self {
        Self::walk(source, budget, entry, index_lua, |_| {}).0
    }

    /// Return `true` when `source` contains any `{$lua}` block or
    /// `luacall` outside comments.
    pub fn has_lua(source: &str) -> bool {
        let mut budget = 0;
        Self::walk(source, &mut budget, 0, &mut Default::default(), |_| {})
            .0
            .lua
    }

    /// The syntax checker and static index share one lexer and section rules.
    pub(crate) fn lua_blocks(source: &str) -> anyhow::Result<(Vec<Block<'_>>, bool)> {
        let mut blocks = Vec::new();
        let mut budget = 0;
        let (_, mixed) = Self::walk(source, &mut budget, 0, &mut Default::default(), |event| {
            if let Event::Lua(block) = event
                && !block.source.trim().is_empty()
                && blocks.len() <= 4096
            {
                blocks.push(block);
            }
        });
        anyhow::ensure!(blocks.len() <= 4096, "Too many Lua sections");
        Ok((blocks, mixed))
    }

    fn walk<'a>(
        source: &'a str,
        budget: &mut usize,
        entry: usize,
        index_lua: &mut super::LuaIndex,
        mut emit: impl FnMut(Event<'a, '_>),
    ) -> (Self, bool) {
        let mut script = Self::default();
        let mut disabling = false;
        // Visit each name at most once for wildcard cleanup, even if a file
        // contains thousands of repeated unregistersymbol(*) lines.
        let mut pending = Vec::<String>::new();
        let mut block = None;
        let mut phase = Phase::Shared;
        let mut mixed = false;
        let mut offset = 0;
        let mut reader = super::lua::Reader::embedded(entry, false);
        let mut comments = Comments::default();
        let mut code = String::new();
        for (index, raw) in source.split_inclusive('\n').enumerate() {
            let start = offset;
            offset += raw.len();
            let line = index + 1;
            let raw = raw.trim_start_matches('\u{feff}').trim();
            let text = if let Some((from, first_line)) = block {
                if !reader.outside_string()
                    || !["{$asm}", "{$lua}", "[enable]", "[disable]"]
                        .iter()
                        .any(|name| marker(raw, name))
                {
                    reader.line(raw, line, index_lua);
                    continue;
                }
                emit(Event::Lua(Block {
                    phase,
                    first_line,
                    source: &source[from..start],
                    closed_by_asm: marker(raw, "{$asm}"),
                }));
                reader.finish(index_lua);
                raw
            } else {
                comments.strip(raw, &mut code);
                code.trim()
            };
            if marker(text, "{$asm}") {
                block = None;
                continue;
            }
            if marker(text, "{$lua}") {
                script.lua = true;
                block = Some((offset, line + 1));
                reader.disabling = disabling;
                continue;
            }
            if marker(text, "[enable]") || marker(text, "[disable]") {
                disabling = marker(text, "[disable]");
                script.enable |= !disabling;
                script.disable |= disabling;
                phase = if disabling {
                    Phase::Disable
                } else {
                    Phase::Enable
                };
                emit(Event::Section(phase, line));
                reader.disabling = disabling;
                if block.is_some() {
                    block = Some((offset, line + 1));
                }
                continue;
            }
            if text.is_empty() {
                continue;
            }
            mixed = true;
            emit(Event::Assembly(phase, line, text));
            let Some((command, args)) = text.split_once('(') else {
                continue;
            };
            let command = command.trim_end();
            script.lua |= command.eq_ignore_ascii_case("luacall");
            let global = command.eq_ignore_ascii_case("globalalloc");
            let relevant = if disabling {
                command.eq_ignore_ascii_case("unregistersymbol")
            } else {
                global || command.eq_ignore_ascii_case("registersymbol")
            };
            if !relevant {
                continue;
            }
            let Some(args) = args.strip_suffix(')') else {
                script.partial = true;
                continue;
            };
            let names = if global {
                let Some((name, size)) = args.split_once(',') else {
                    script.partial = true;
                    continue;
                };
                if !identifier(name.trim()) || size.trim().is_empty() {
                    script.partial = true;
                    continue;
                }
                name.trim()
            } else {
                args.trim()
            };
            if disabling && names == "*" {
                for name in pending.drain(..) {
                    if let Some(registration) = script.exports.get_mut(&name) {
                        registration.unregister_line.get_or_insert(line);
                    }
                }
                continue;
            }
            let tokens = || names.split(',').flat_map(str::split_ascii_whitespace);
            if !names_valid(names) {
                script.partial = true;
                continue;
            }
            for token in tokens() {
                let name = token.to_ascii_lowercase();
                let mut warn = |code, previous| {
                    emit(Event::SymbolWarning {
                        phase,
                        line,
                        code,
                        name: token,
                        previous,
                    })
                };
                if disabling {
                    match script.exports.get_mut(&name) {
                        None => warn("unmatched_unregister", None),
                        Some(registration) => {
                            if let Some(first) = registration.unregister_line {
                                warn("duplicate_unregister", Some(first));
                            } else {
                                registration.unregister_line = Some(line);
                            }
                        }
                    }
                } else if let Some(first) = script.exports.get(&name) {
                    warn("duplicate_export", Some(first.line));
                } else {
                    if *budget == 0 {
                        script.partial = true;
                        break;
                    }
                    *budget -= 1;
                    pending.push(name.clone());
                    script.exports.insert(
                        name,
                        Registration {
                            phase,
                            line,
                            unregister_line: None,
                        },
                    );
                }
            }
        }
        if let Some((from, first_line)) = block {
            emit(Event::Lua(Block {
                phase,
                first_line,
                source: &source[from..],
                closed_by_asm: false,
            }));
        }
        script.partial |= comments.end.is_some() || !reader.outside_string();
        reader.finish(index_lua);
        (script, mixed || comments.end.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_index_deduplicates_before_counting_and_retains_cleanup() {
        let mut budget = 2;
        let script = Script::analyze(
            "[enable]\nregistersymbol(one ONE Two three)\n[disable]\nunregistersymbol(Two)\nunregistersymbol(*)\nunregistersymbol(*)",
            &mut budget,
            0,
            &mut Default::default(),
        );
        assert!(script.partial);
        assert_eq!(budget, 0);
        assert_eq!(script.exports.len(), 2);
        assert_eq!(script.exports["one"].unregister_line, Some(5));
        assert_eq!(script.exports["two"].unregister_line, Some(4));
        let next = Script::analyze(
            "globalalloc(other,4)",
            &mut budget,
            1,
            &mut Default::default(),
        );
        assert!(next.partial && next.exports.is_empty());
    }
}
