//! Lossless editing of existing Cheat Engine XML tables.
//! Keep the input bytes as the source of truth, including unknown extensions.
#![forbid(unsafe_code)]
pub mod compare;
pub mod compat;
mod edit;
pub mod lua;
mod record;
pub use edit::ValueSettings;
mod tree;
pub use tree::{Arrange, Outline};
pub mod scan;
pub use record::{Address, DropDownItem, DropDownList, Hotkey, Packed, Record, TableRecord};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Write},
    ops::Range,
    path::Path,
};

use anyhow::{Context, Result, ensure};

use roxmltree::{Document, Node, ParsingOptions};
use tempfile::NamedTempFile;

pub const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_DEPTH: usize = 128;

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub value: String,
    original: String,
    span: Option<Range<usize>>,
    quoted: bool,
    added: bool,
}

impl Field {
    fn read(entry: Node, name: &str, source: &str) -> Self {
        let node = child(entry, name);
        let mut value = node.map(text).unwrap_or_default();
        let quoted = name == "Description"
            && value.len() >= 2
            && value.starts_with('"')
            && value.ends_with('"');
        if quoted {
            value = value[1..value.len() - 1].to_owned();
        }
        // Mixed content or extensions inside the field are deliberately read-only.
        let span = node.and_then(|n| {
            let range = n.range();
            let raw = &source[range.clone()];
            if n.children().any(|c| !c.is_text())
                || n.attributes().len() != 0
                || !raw.starts_with(&format!("<{name}>"))
                || !raw.ends_with(&format!("</{name}>"))
            {
                return None;
            }
            Some(range.start + name.len() + 2..range.end - name.len() - 3)
        });
        Self {
            original: value.clone(),
            value,
            span,
            quoted,
            added: false,
        }
    }

    pub fn editable(&self) -> bool {
        self.added || self.span.is_some()
    }
    pub fn changed(&self) -> bool {
        self.value != self.original
    }
    pub fn reset(&mut self) {
        self.value.clone_from(&self.original);
    }
}

/// Original CE flags. Reading a table never activates children or changes values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EntryOptions {
    pub hide_children: bool,
    pub always_hide_children: bool,
    pub activate_children: bool,
    pub deactivate_children: bool,
    pub recursive_set_value: bool,
    pub allow_manual_collapse_and_expand: bool,
    pub manual_expand_collapse: bool,
}

impl EntryOptions {
    fn read(node: Node) -> Self {
        let options = child(node, "Options");
        let enabled = |name: &str| options.is_some_and(|o| o.attribute(name) == Some("1"));
        let bind = enabled("moBindActivation");
        Self {
            hide_children: enabled("moHideChildren"),
            always_hide_children: enabled("moAlwaysHideChildren"),
            activate_children: bind || enabled("moActivateChildrenAsWell"),
            deactivate_children: bind || enabled("moDeactivateChildrenAsWell"),
            recursive_set_value: enabled("moRecursiveSetValue"),
            allow_manual_collapse_and_expand: enabled("moAllowManualCollapseAndExpand"),
            manual_expand_collapse: enabled("moManualExpandCollapse"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    // Stable across moves, even when a CT has duplicate or missing IDs.
    key: usize,
    // Copies reuse the original XML template but get independent edits and IDs.
    template: Option<usize>,
    original_value: Option<Box<edit::OriginalValue>>,
    original_script: Option<String>,
    original_hotkeys: Option<Option<std::sync::Arc<[record::Hotkey]>>>,
    original_parent: Option<usize>,
    pub id: String,
    pub description: Field,
    color: u32,
    no_checkbox: bool,
    options: EntryOptions,
    hotkeys: Option<std::sync::Arc<[record::Hotkey]>>,
    dropdown: Option<std::sync::Arc<record::DropDown>>,
    source_string: Option<record::StringOptions>,
    packed: Option<record::Packed>,
    pub address: Field,
    pub kind: String,
    pub custom_type: Option<String>,
    layout: Option<record::Layout>,
    pub offsets: Vec<String>,
    pub script: Option<String>,
    pub parent: Option<usize>,
    pub depth: usize,
    /// Exclusive end of this subtree in document order.
    pub end: usize,
}

impl Entry {
    pub fn options(&self) -> EntryOptions {
        self.options
    }

    pub fn hotkeys(&self) -> &[record::Hotkey] {
        self.hotkeys.as_deref().unwrap_or(&[])
    }

    pub fn key(&self) -> usize {
        self.key
    }

    pub fn changed(&self) -> bool {
        self.description.changed()
            || self.address.changed()
            || self.original_value.is_some()
            || self.original_script.is_some()
            || self.original_hotkeys.is_some()
    }
    pub fn matches(&self, lowercase_query: &str) -> bool {
        [
            &self.description.value,
            &self.id,
            &self.kind,
            self.custom_type.as_deref().unwrap_or_default(),
            &self.address.value,
        ]
        .iter()
        .any(|s| s.to_lowercase().contains(lowercase_query))
    }
}

/// One LuaScriptEntry in document order. Lines refer to the joined preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LuaTab {
    pub name: Option<String>,
    pub first_line: usize,
    pub bytes: Range<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    source: std::sync::Arc<String>,
    saved_len: usize,
    next_key: usize,
    symbols: BTreeMap<String, Option<String>>,
    symbol_spellings: BTreeMap<String, String>,
    pub version: String,
    pub entries: Vec<Entry>,
    /// Table script preview. Separate tabs are joined by a single newline.
    pub lua: Option<String>,
    /// What the author wrote about the table.
    pub comments: Option<String>,
    original_lua: Option<Option<String>>,
    lua_tabs: Vec<LuaTab>,
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|c| c.has_tag_name(name))
}

fn text(node: Node) -> String {
    node.children()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .collect()
}

fn collect_entries(
    container: Node,
    source: &str,
    entries: &mut Vec<Entry>,
    parent: Option<usize>,
    depth: usize,
) -> Result<()> {
    ensure!(
        depth <= MAX_DEPTH,
        "Table nesting exceeds {MAX_DEPTH} levels"
    );
    for node in container
        .children()
        .filter(|n| n.has_tag_name("CheatEntry"))
    {
        let index = entries.len();
        let kind = if child(node, "GroupHeader").is_some_and(|n| text(n).trim() == "1") {
            "Group".into()
        } else {
            child(node, "VariableType")
                .map(text)
                .unwrap_or_else(|| "Unknown".into())
        };
        let custom_type = if kind == "Custom" {
            child(node, "CustomType").map(text)
        } else {
            None
        };
        let source_string = (kind == "String").then(|| record::StringOptions::read(node));
        entries.push(Entry {
            key: index,
            template: Some(index),
            original_value: None,
            original_script: None,
            original_hotkeys: None,
            original_parent: parent,
            id: child(node, "ID").map(text).unwrap_or_default(),
            description: Field::read(node, "Description", source),
            color: child(node, "Color")
                .and_then(|n| u32::from_str_radix(text(n).trim(), 16).ok())
                .unwrap_or_default(),
            options: EntryOptions::read(node),
            no_checkbox: node.attribute("NoCheckbox") == Some("1"),
            address: Field::read(node, "Address", source),
            layout: record::layout(node, &kind, custom_type.as_deref(), source_string),
            hotkeys: record::Hotkey::read(node),
            dropdown: record::DropDown::read(node),
            packed: record::Packed::read(node, &kind),
            source_string,
            custom_type,
            kind,
            offsets: child(node, "Offsets")
                .into_iter()
                .flat_map(|n| n.children())
                .filter(|n| n.has_tag_name("Offset"))
                .map(text)
                .collect(),
            script: child(node, "AssemblerScript").map(text),
            depth,
            parent,
            end: 0,
        });
        if let Some(children) = child(node, "CheatEntries") {
            collect_entries(children, source, entries, Some(index), depth + 1)?;
        }
        entries[index].end = entries.len();
    }
    Ok(())
}

impl Table {
    pub fn open(path: &Path) -> Result<Self> {
        Self::parse(Self::read_source(path)?)
    }

    fn read_source(path: &Path) -> Result<String> {
        let mut source = String::new();
        File::open(path)?
            .take(MAX_BYTES as u64 + 1)
            .read_to_string(&mut source)
            .context("Expected a UTF-8 XML table")?;
        Ok(source)
    }

    pub fn parse(source: String) -> Result<Self> {
        Self::parse_with(source, |_| {})
    }

    fn parse_with(source: String, inspect: impl FnOnce(Node<'_, '_>)) -> Result<Self> {
        ensure!(source.len() <= MAX_BYTES, "File exceeds 64 MiB");
        let doc = Document::parse_with_options(
            &source,
            ParsingOptions {
                allow_dtd: false,
                nodes_limit: 1_000_000,
                ..Default::default()
            },
        )?;
        let root = doc.root_element();
        ensure!(
            root.has_tag_name("CheatTable"),
            "Expected a CheatTable root"
        );
        let version = root
            .attribute("CheatEngineTableVersion")
            .unwrap_or("unknown")
            .to_owned();
        let mut lua_tabs = Vec::new();
        let lua = if let Some(script) = child(root, "LuaScript") {
            let mut preview = String::new();
            let mut first_line = 1;
            for tab in script
                .children()
                .filter(|n| n.has_tag_name("LuaScriptEntry"))
            {
                ensure!(lua_tabs.len() < 16384, "Too many Lua table tabs");
                if !lua_tabs.is_empty() {
                    preview.push('\n');
                }
                let start = preview.len();
                let body = text(tab);
                preview.push_str(&body);
                lua_tabs.push(LuaTab {
                    name: tab.attribute("Name").map(str::to_owned),
                    first_line,
                    bytes: start..preview.len(),
                });
                first_line += 1 + body.bytes().filter(|b| *b == b'\n').count();
            }
            Some(if lua_tabs.is_empty() {
                text(script)
            } else {
                preview
            })
        } else {
            None
        };
        let mut entries = Vec::new();
        if let Some(container) = child(root, "CheatEntries") {
            collect_entries(container, &source, &mut entries, None, 0)?;
        }
        inspect(root);
        let comments = child(root, "Comments").map(text);
        let mut symbols = BTreeMap::new();
        let mut symbol_spellings = BTreeMap::new();
        for list in root.children().filter(|n| {
            n.has_tag_name("UserdefinedSymbols") || n.has_tag_name("UserDefinedSymbols")
        }) {
            for node in list.children().filter(|n| n.has_tag_name("SymbolEntry")) {
                let original = child(node, "Name").map(text).unwrap_or_default();
                let name = original.trim();
                let key = name.to_ascii_lowercase();
                if key != name && name.len() <= 256 {
                    symbol_spellings.insert(key.clone(), name.to_owned());
                }
                // Duplicate names cannot identify a unique address.
                symbols
                    .entry(key)
                    .and_modify(|v| *v = None)
                    .or_insert_with(|| child(node, "Address").map(text));
            }
        }
        Ok(Self {
            symbols,
            symbol_spellings,
            source: std::sync::Arc::new(source),
            version,
            saved_len: entries.len(),
            next_key: entries.len(),
            entries,
            lua_tabs,
            lua,
            comments,
            original_lua: None,
        })
    }

    pub fn lua_tabs(&self) -> &[LuaTab] {
        &self.lua_tabs
    }

    pub fn can_edit_lua(&self) -> bool {
        self.lua_tabs.is_empty()
    }

    pub fn set_lua(&mut self, next: Option<String>) -> Result<bool> {
        ensure!(
            self.lua_tabs.is_empty(),
            "Multi-tab <LuaScriptEntry> scripts cannot be edited in-place"
        );
        let next = next.filter(|s| !s.is_empty());
        if self.lua == next {
            return Ok(false);
        }
        let prev_lua = self.lua.clone();
        let prev_orig = self.original_lua.clone();
        if self.original_lua.is_none() {
            self.original_lua = Some(prev_lua.clone());
        }
        self.lua = next;
        if self.original_lua.as_ref() == Some(&self.lua) {
            self.original_lua = None;
        }
        if let Err(err) = self.to_xml() {
            self.lua = prev_lua;
            self.original_lua = prev_orig;
            return Err(err);
        }
        Ok(true)
    }

    pub fn changed(&self) -> bool {
        self.structure_changed()
            || self.original_lua.is_some()
            || self.entries.iter().any(Entry::changed)
    }

    /// Initial presentation only. The editor can still reveal and edit
    /// hidden children without ever activating their scripts.
    pub fn initial_folds(&self) -> Vec<bool> {
        self.entries
            .iter()
            .map(|e| e.options.hide_children || e.options.always_hide_children)
            .collect()
    }

    /// During search include the ancestor chain, without changing expansion state.
    pub fn visible(&self, query: &str, collapsed: &[bool]) -> Vec<usize> {
        if !query.trim().is_empty() {
            return self.search(query).0;
        }
        let mut visible = Vec::new();
        let mut i = 0;
        while i < self.entries.len() {
            visible.push(i);
            i = if collapsed.get(i) == Some(&true) {
                self.entries[i].end
            } else {
                i + 1
            };
        }
        visible
    }

    /// Rows to display (including ancestors) and direct matches in document order.
    pub fn search(&self, query: &str) -> (Vec<usize>, Vec<usize>) {
        let q = query.trim().to_lowercase();
        let mut visible = Vec::new();
        let mut matches = Vec::new();
        let mut include = vec![false; self.entries.len()];
        for (i, entry) in self.entries.iter().enumerate().rev() {
            if entry.matches(&q) {
                matches.push(i);
            } else if !include[i] {
                continue;
            }
            visible.push(i);
            if let Some(parent) = entry.parent {
                include[parent] = true;
            }
        }
        visible.reverse();
        matches.reverse();
        (visible, matches)
    }

    pub fn to_xml(&self) -> Result<String> {
        if !self.changed() {
            return Ok(self.source.as_str().to_owned());
        }
        let xml = self.tree_xml(&self.source)?;
        ensure!(xml.len() <= MAX_BYTES, "File exceeds 64 MiB");
        Ok(xml)
    }

    /// Validate before touching disk. Never replace an existing file.
    pub fn save_copy(&self, path: &Path) -> Result<Self> {
        let saved = Self::parse(self.to_xml()?)?;
        let mut temp = NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
        temp.write_all(saved.source.as_bytes())?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(path)
            .context("Choose a new file name in a writable directory")?;
        Ok(saved)
    }
}

// XML character data only. Preserve literal CR across XML line normalization.
fn partial_escape(input: &str) -> std::borrow::Cow<'_, str> {
    let mut start = 0;
    let mut out = String::new();
    for (i, c) in input.bytes().enumerate() {
        let escaped = match c {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'\r' => "&#13;",
            _ => continue,
        };
        out.push_str(&input[start..i]);
        out.push_str(escaped);
        start = i + 1;
    }
    if start == 0 {
        return input.into();
    }
    out.push_str(&input[start..]);
    out.into()
}
