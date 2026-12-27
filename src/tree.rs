//! Tree edits on the flat, pre-order entry list. The original XML stays immutable.
use crate::partial_escape;
use crate::{Entry, Field, MAX_DEPTH, Table, child};
use anyhow::{Context, Result, ensure};
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Weak};

#[derive(Clone, Copy, Debug)]
pub enum Arrange {
    Up,
    Down,
    Group,
    MoveTo(Option<usize>),
}

/// A compact structural undo record. Field edits are kept separately.
pub struct Outline {
    source: Weak<String>,
    rows: Vec<(usize, Option<usize>)>,
}

impl Outline {
    pub fn contains(&self, key: usize) -> bool {
        self.rows.iter().any(|&(k, _)| k == key)
    }
}

impl Table {
    pub(super) fn next_id(&self) -> u64 {
        self.entries
            .iter()
            .filter_map(|e| e.id.trim().parse::<u32>().ok())
            .max()
            .map_or(0, |id| u64::from(id) + 1)
    }

    pub(super) fn structure_changed(&self) -> bool {
        self.entries.len() != self.saved_len
            || self
                .entries
                .iter()
                .enumerate()
                .any(|(i, e)| i != e.key || e.parent != e.original_parent)
    }

    pub fn outline(&self) -> Outline {
        Outline {
            source: Arc::downgrade(&self.source),
            rows: self.entries.iter().map(|e| (e.key, e.parent)).collect(),
        }
    }

    /// Reject stale undo records before modifying the entry list.
    pub fn restore(&mut self, outline: Outline, removed: Option<Entry>) -> Result<()> {
        self.restore_entries(outline, removed.into_iter().collect())
    }

    /// Restore an outline along with any entries previously deleted from the table.
    pub fn restore_entries(&mut self, outline: Outline, removed: Vec<Entry>) -> Result<()> {
        ensure!(
            outline.source.ptr_eq(&Arc::downgrade(&self.source)),
            "Undo belongs to another document"
        );
        let positions: HashMap<_, _> = self
            .entries
            .iter()
            .chain(removed.iter())
            .enumerate()
            .map(|(i, e)| (e.key, i))
            .collect();
        ensure!(
            outline
                .rows
                .iter()
                .all(|(key, _)| positions.contains_key(key)),
            "Missing entry for undo"
        );
        let mut entries: Vec<_> = self.entries.drain(..).chain(removed).map(Some).collect();
        for (key, parent) in outline.rows {
            let mut entry = entries[positions[&key]].take().unwrap();
            entry.parent = parent;
            self.entries.push(entry);
        }
        self.reindex();
        Ok(())
    }

    pub(super) fn reindex(&mut self) {
        for i in 0..self.entries.len() {
            let depth = self.entries[i]
                .parent
                .map_or(0, |p| self.entries[p].depth + 1);
            self.entries[i].depth = depth;
            self.entries[i].end = i + 1;
        }
        for i in (0..self.entries.len()).rev() {
            if let Some(p) = self.entries[i].parent {
                self.entries[p].end = self.entries[p].end.max(self.entries[i].end);
            }
        }
    }

    pub fn discard_new(&mut self, index: usize) -> Option<Entry> {
        if !self.is_new(index) || self.entries[index].end != index + 1 {
            return None;
        }
        let removed = self.entries.remove(index);
        for e in &mut self.entries[index..] {
            if let Some(p) = &mut e.parent
                && *p > index
            {
                *p -= 1;
            }
        }
        self.reindex();
        Some(removed)
    }

    /// Delete one or more selected entries (and their nested subtrees), whether
    /// newly added or originally saved in the XML table. Returns all removed
    /// entries so the caller can restore them with [`Table::restore_entries`].
    pub fn delete(&mut self, indices: &[usize]) -> Result<Vec<Entry>> {
        let n = self.entries.len();
        ensure!(!indices.is_empty(), "Select at least one entry");
        let mut remove_mask = vec![false; n];
        let mut end = 0;
        for i in indices.iter().copied().collect::<BTreeSet<_>>() {
            ensure!(i < n, "Unknown table row");
            if i < end {
                continue;
            }
            end = self.entries[i].end;
            for slot in &mut remove_mask[i..end] {
                *slot = true;
            }
        }
        let before = self.outline();
        let mut new_index = vec![None; n];
        let mut kept = Vec::with_capacity(n);
        let mut removed = Vec::new();
        for (i, mut entry) in self.entries.drain(..).enumerate() {
            if remove_mask[i] {
                removed.push(entry);
            } else {
                entry.parent = entry.parent.and_then(|p| new_index[p]);
                new_index[i] = Some(kept.len());
                kept.push(entry);
            }
        }
        self.entries = kept;
        self.reindex();
        if let Err(err) = self.to_xml() {
            self.restore_entries(before, removed)?;
            return Err(err);
        }
        Ok(removed)
    }

    /// Move entire subtrees once, even when both parent and child are selected.
    /// Returns false for a boundary move that leaves the order unchanged.
    pub fn arrange(&mut self, indices: &[usize], action: Arrange) -> Result<bool> {
        let n = self.entries.len();
        let root = n + 1;
        let mut children = vec![Vec::new(); n + 2];
        for (i, e) in self.entries.iter().enumerate() {
            children[e.parent.unwrap_or(root)].push(i);
        }
        let mut selected = vec![false; n];
        let mut roots = Vec::new();
        let mut end = 0;
        for i in indices.iter().copied().collect::<BTreeSet<_>>() {
            ensure!(i < n, "Unknown table row");
            if i >= end {
                selected[i] = true;
                roots.push(i);
                end = self.entries[i].end;
            }
        }
        ensure!(
            !roots.is_empty() || matches!(action, Arrange::Group),
            "Select at least one entry"
        );
        match action {
            Arrange::Up | Arrange::Down => {
                let down = matches!(action, Arrange::Down);
                for list in &mut children {
                    if down {
                        list.reverse();
                    }
                    for j in 1..list.len() {
                        if selected[list[j]] && !selected[list[j - 1]] {
                            list.swap(j - 1, j);
                        }
                    }
                    if down {
                        list.reverse();
                    }
                }
            }
            Arrange::Group | Arrange::MoveTo(_) => {
                let dest = match action {
                    Arrange::MoveTo(Some(i)) => {
                        ensure!(
                            self.entries.get(i).is_some_and(|e| e.kind == "Group"),
                            "Choose a group"
                        );
                        ensure!(
                            !roots.iter().any(|&r| (r..self.entries[r].end).contains(&i)),
                            "Cannot move a group inside itself"
                        );
                        i
                    }
                    Arrange::MoveTo(None) => root,
                    Arrange::Group => {
                        let parent = roots
                            .first()
                            .and_then(|&i| self.entries[i].parent)
                            .filter(|&p| roots.iter().all(|&i| self.entries[i].parent == Some(p)))
                            .unwrap_or(root);
                        let at = children[parent]
                            .iter()
                            .position(|&i| selected[i])
                            .unwrap_or(children[parent].len());
                        children[parent].insert(at, n);
                        n
                    }
                    _ => unreachable!(),
                };
                for list in &mut children {
                    list.retain(|&i| i == n || !selected[i]);
                }
                children[dest].extend(roots);
            }
        }
        // Validate depth before committing any changes.
        let mut order = Vec::with_capacity(n + 1);
        flatten(&children, root, None, 0, &mut order)?;
        if order
            .iter()
            .enumerate()
            .all(|(i, &(old, parent))| i == old && i < n && self.entries[i].parent == parent)
        {
            return Ok(false);
        }
        if matches!(action, Arrange::Group) {
            let id = self.next_id();
            ensure!(id <= u32::MAX as u64, "No more entry IDs available");
            self.entries.push(Entry {
                key: self.next_key,
                template: None,
                color: 0,
                no_checkbox: false,
                options: Default::default(),
                hotkeys: None,
                dropdown: None,
                source_string: None,
                packed: None,
                original_value: None,
                original_script: None,
                original_hotkeys: None,
                original_parent: None,
                id: id.to_string(),
                description: Field::new_value("New group".into()),
                address: Field {
                    added: false,
                    ..Field::new_value(String::new())
                },
                kind: "Group".into(),
                custom_type: None,
                layout: None,
                offsets: Vec::new(),
                script: None,
                parent: None,
                depth: 0,
                end: 0,
            });
            self.next_key += 1;
        }
        let mut entries: Vec<_> = self.entries.drain(..).map(Some).collect();
        for (old, parent) in order {
            let mut e = entries[old].take().unwrap();
            e.parent = parent;
            self.entries.push(e);
        }
        self.reindex();
        Ok(true)
    }
}

fn flatten(
    children: &[Vec<usize>],
    node: usize,
    parent: Option<usize>,
    depth: usize,
    order: &mut Vec<(usize, Option<usize>)>,
) -> Result<()> {
    for &i in &children[node] {
        ensure!(
            depth <= MAX_DEPTH,
            "Table nesting exceeds {MAX_DEPTH} levels"
        );
        let index = order.len();
        order.push((i, parent));
        flatten(children, i, Some(index), depth + 1, order)?;
    }
    Ok(())
}

impl Table {
    pub(super) fn tree_xml(&self, source: &str) -> Result<String> {
        let doc = Document::parse_with_options(
            source,
            ParsingOptions {
                allow_dtd: false,
                nodes_limit: 1_000_000,
                ..Default::default()
            },
        )?;
        let root = doc.root_element();
        let mut nodes = Vec::with_capacity(self.saved_len);
        collect_nodes(root, &mut nodes);
        ensure!(nodes.len() == self.saved_len, "Source entry count changed");
        let mut writer = Writer {
            table: self,
            source,
            nodes,
            output: String::with_capacity(source.len()),
            newline: if source.contains("\r\n") {
                "\r\n"
            } else {
                "\n"
            },
        };
        let mut root_edits = Vec::new();
        if self.original_lua.is_some() {
            let existing: Vec<_> = root
                .children()
                .filter(|n| n.has_tag_name("LuaScript"))
                .collect();
            ensure!(existing.len() <= 1, "Multiple <LuaScript> fields");
            if let Some(node) = existing.into_iter().next() {
                ensure!(
                    node.attributes().len() == 0 && node.children().all(|n| n.is_text()),
                    "Cannot replace enriched <LuaScript> content"
                );
                let replacement = match &self.lua {
                    Some(text) if !text.is_empty() => {
                        format!("<LuaScript>{}</LuaScript>", partial_escape(text.as_str()))
                    }
                    _ => String::new(),
                };
                root_edits.push((node.range(), replacement));
            } else if let Some(text) = &self.lua
                && !text.is_empty()
            {
                let span = root.range();
                let raw = &source[span.clone()];
                let at = span.start + raw.rfind("</").context("Missing XML closing tag")?;
                root_edits.push((
                    at..at,
                    format!(
                        "  <LuaScript>{}</LuaScript>{}",
                        partial_escape(text.as_str()),
                        writer.newline
                    ),
                ));
            }
        }
        writer.output.push_str(&source[..root.range().start]);
        writer.container(root, 0, self.entries.len(), root_edits)?;
        writer.output.push_str(&source[root.range().end..]);
        Ok(writer.output)
    }
}

fn collect_nodes<'a, 's>(parent: Node<'a, 's>, nodes: &mut Vec<Node<'a, 's>>) {
    if let Some(list) = child(parent, "CheatEntries") {
        for node in list.children().filter(|n| n.has_tag_name("CheatEntry")) {
            nodes.push(node);
            collect_nodes(node, nodes);
        }
    }
}

struct Writer<'a, 's> {
    table: &'a Table,
    source: &'s str,
    nodes: Vec<Node<'a, 's>>,
    output: String,
    newline: &'static str,
}

impl Writer<'_, '_> {
    // Replace only the original entry slots. Keep every intervening byte,
    // including comments, extension nodes, whitespace and container attributes.
    fn container(
        &mut self,
        parent: Node<'_, '_>,
        mut first: usize,
        end: usize,
        mut edits: Vec<crate::edit::Patch>,
    ) -> Result<()> {
        let span = parent.range();
        edits.sort_by_key(|(span, _)| (span.start, span.end));
        let mut edits = edits.into_iter().peekable();
        let source = self.source;
        let mut emit = |output: &mut String, range: std::ops::Range<usize>| -> Result<()> {
            let mut cursor = range.start;
            while edits.peek().is_some_and(|(span, _)| span.start < range.end) {
                let (span, replacement) = edits.next().unwrap();
                ensure!(
                    span.start >= cursor && span.end <= range.end,
                    "Overlapping entry fields"
                );
                output.push_str(&source[cursor..span.start]);
                output.push_str(&replacement);
                cursor = span.end;
            }
            output.push_str(&source[cursor..range.end]);
            Ok(())
        };
        let list = child(parent, "CheatEntries");
        let node = list.unwrap_or(parent);
        let raw = &self.source[node.range()];
        let empty = raw.ends_with("/>");
        if first == end && (list.is_none() || empty) {
            emit(&mut self.output, span)?;
            return Ok(());
        }
        let mut cursor = span.start;
        if let Some(list) = list {
            for slot in list.children().filter(|n| n.has_tag_name("CheatEntry")) {
                emit(&mut self.output, cursor..slot.range().start)?;
                if first < end {
                    first = self.entry(first)?;
                }
                cursor = slot.range().end;
            }
        }
        if first < end {
            let at = if empty {
                node.range().end - 2
            } else {
                node.range().start + raw.rfind("</").context("Missing XML closing tag")?
            };
            emit(&mut self.output, cursor..at)?;
            if empty {
                self.output.push('>');
            }
            if list.is_none() {
                self.output.push_str("<CheatEntries>");
            }
            self.extra_entries(first, end)?;
            if list.is_none() {
                self.output.push_str("</CheatEntries>");
            }
            if empty {
                self.output.push_str("</");
                self.output.push_str(node.tag_name().name());
                self.output.push('>');
                cursor = node.range().end;
            } else {
                cursor = at;
            }
        }
        emit(&mut self.output, cursor..span.end)?;
        ensure!(edits.next().is_none(), "Unapplied entry field");
        Ok(())
    }

    fn extra_entries(&mut self, mut i: usize, end: usize) -> Result<()> {
        let depth = self.table.entries[i].depth;
        while i < end {
            self.output.push_str(self.newline);
            self.output.push_str(&"  ".repeat(2 * depth + 2));
            i = self.entry(i)?;
        }
        self.output.push_str(self.newline);
        self.output.push_str(&"  ".repeat(2 * depth + 1));
        Ok(())
    }

    fn entry(&mut self, index: usize) -> Result<usize> {
        let e = &self.table.entries[index];
        let end = e.end;
        let label = || {
            if e.description.value.is_empty() {
                format!("Entry #{}", e.id)
            } else {
                format!("Entry #{} ({:?})", e.id, e.description.value)
            }
        };
        if let Some(template) = e.template {
            let node = self.nodes[template];
            let patches = e
                .patches(node, self.source)
                .with_context(|| format!("{} cannot be saved", label()))?;
            self.container(node, index + 1, end, patches)?;
        } else if e.kind == "Group" {
            let name = partial_escape(e.description.value.as_str());
            self.output.push_str(&format!("<CheatEntry><ID>{}</ID><Description>\"{name}\"</Description><GroupHeader>1</GroupHeader>",e.id));
            if index + 1 < end {
                self.output.push_str("<CheatEntries>");
                self.extra_entries(index + 1, end)?;
                self.output.push_str("</CheatEntries>");
            }
            self.output.push_str("</CheatEntry>");
        } else if let Some(script) = &e.script {
            let name = partial_escape(e.description.value.as_str());
            let body = partial_escape(script.as_str());
            let hotkeys_xml = e
                .hotkeys
                .as_deref()
                .map(crate::Hotkey::list_xml)
                .unwrap_or_default();
            self.output.push_str(&format!(
                "<CheatEntry><ID>{}</ID><Description>\"{name}\"</Description><VariableType>Auto Assembler Script</VariableType><AssemblerScript>{body}</AssemblerScript>{hotkeys_xml}",
                e.id
            ));
            if index + 1 < end {
                self.output.push_str("<CheatEntries>");
                self.extra_entries(index + 1, end)?;
                self.output.push_str("</CheatEntries>");
            }
            self.output.push_str("</CheatEntry>");
        } else {
            let mut raw = String::new();
            self.table
                .watch(index)
                .with_context(|| format!("{} has an invalid address", label()))?;
            e.write_record(&mut raw)
                .with_context(|| format!("{} cannot be saved", label()))?;
            self.output
                .push_str(&raw.trim_start().replace('\n', self.newline));
        }
        Ok(end)
    }
}
