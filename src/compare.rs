//! Static comparison of two saved Cheat Engine XML tables.
use crate::{Entry, Table, child};
use anyhow::{Context, Result, ensure};
use roxmltree::Node;
use serde::Serialize;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub enum Kind {
    Added,
    Removed,
    Modified,
    Review,
    Table,
}

#[derive(Debug, Serialize)]
pub struct Difference {
    pub field: &'static str,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Change {
    pub kind: Kind,
    pub title: String,
    pub matched_by_name: bool,
    pub fields: Vec<Difference>,
}

#[derive(Default, Debug, Serialize)]
pub struct Comparison {
    pub changes: Vec<Change>,
    pub unchanged: usize,
}

// Keep the XML of fields outside the editor's typed model. Child entries have
// their own rows. A saved runtime value is not a change to the table definition.
fn extra(node: Node, typed: &[&str]) -> String {
    let source = node.document().input_text();
    let mut xml = String::new();
    for field in node.children().filter(Node::is_element) {
        if !typed.contains(&field.tag_name().name()) {
            xml.push_str(&source[field.range()]);
        }
    }
    xml
}

fn collect_extra(parent: Node, rows: &mut Vec<String>) {
    let Some(list) = child(parent, "CheatEntries") else {
        return;
    };
    for entry in list.children().filter(|n| n.has_tag_name("CheatEntry")) {
        rows.push(extra(
            entry,
            &[
                "ID",
                "Description",
                "VariableType",
                "GroupHeader",
                "CustomType",
                "Address",
                "Offsets",
                "AssemblerScript",
                "LastState",
                "CheatEntries",
            ],
        ));
        collect_extra(entry, rows);
    }
}

struct Snapshot {
    table: Table,
    extra: Vec<String>,
    root: String,
}

type Fields<'a> = BTreeMap<&'static str, Cow<'a, str>>;

impl Snapshot {
    fn open(path: &Path) -> Result<Self> {
        ensure!(path.metadata()?.is_file(), "Expected a regular file");
        Self::parse(Table::read_source(path)?)
    }

    fn parse(source: String) -> Result<Self> {
        let mut extra_rows = Vec::new();
        let mut root = String::new();
        let table = Table::parse_with(source, |node| {
            root = extra(node, &["CheatEntries", "LuaScript"]);
            collect_extra(node, &mut extra_rows);
        })?;
        ensure!(
            extra_rows.len() == table.entries.len(),
            "Inconsistent entry tree"
        );
        Ok(Self {
            table,
            extra: extra_rows,
            root,
        })
    }

    fn header(&self) -> Fields<'_> {
        let mut fields = Fields::new();
        fields.insert("Table version", Cow::Borrowed(&self.table.version));
        if let Some(lua) = &self.table.lua {
            fields.insert("Table Lua", Cow::Borrowed(lua));
            if !self.table.lua_tabs().is_empty() {
                let labels = self
                    .table
                    .lua_tabs()
                    .iter()
                    .map(|tab| format!("{} {:?}", tab.first_line, tab.name))
                    .collect::<Vec<_>>()
                    .join("\n");
                fields.insert("Lua tabs", Cow::Owned(labels));
            }
        }
        if !self.root.is_empty() {
            fields.insert("Other XML", Cow::Borrowed(&self.root));
        }
        fields
    }

    fn title(&self, i: usize) -> String {
        let e = &self.table.entries[i];
        let name = if e.description.value.is_empty() {
            &e.kind
        } else {
            &e.description.value
        };
        let id = if e.id.is_empty() { "—" } else { &e.id };
        format!("#{}  {}", excerpt(id, 0), excerpt(name, 0))
    }

    fn fields(&self, i: usize, group: bool) -> Fields<'_> {
        let row = &self.table.entries[i];
        let mut fields = Fields::new();
        for (key, s) in [
            ("ID", &row.id),
            ("Description", &row.description.value),
            ("Type", &row.kind),
            ("Address", &row.address.value),
            ("Other XML", &self.extra[i]),
        ] {
            if !s.is_empty() {
                fields.insert(key, Cow::Borrowed(s.as_str()));
            }
        }
        if let Some(custom) = &row.custom_type {
            fields.insert("Custom type", Cow::Borrowed(custom));
        }
        if !row.offsets.is_empty() {
            fields.insert("Offsets", Cow::Owned(row.offsets.join(" -> ")));
        }
        if let Some(script) = &row.script {
            fields.insert("Assembler script", Cow::Borrowed(script));
        }
        if group && let Some(parent) = row.parent {
            fields.insert("Parent group", Cow::Owned(self.title(parent)));
        }
        fields
    }
}

// Use a small window around the first differing byte, including for large scripts.
fn excerpt(s: &str, at: usize) -> String {
    const LIMIT: usize = 768;
    if s.len() <= LIMIT {
        return s.to_owned();
    }
    let offset = at.saturating_sub(160).min(s.len() - LIMIT);
    let start = s.floor_char_boundary(offset);
    let end = s.ceil_char_boundary(offset + LIMIT);
    format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        &s[start..end],
        if end < s.len() { "…" } else { "" }
    )
}

fn differences(old: Fields, new: Fields) -> Vec<Difference> {
    let keys: BTreeSet<_> = old.keys().chain(new.keys()).copied().collect();
    keys.into_iter()
        .filter_map(|field| {
            let a = old.get(field);
            let b = new.get(field);
            if a == b {
                return None;
            }
            let at = match (a, b) {
                (Some(a), Some(b)) => a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count(),
                _ => 0,
            };
            Some(Difference {
                field,
                before: a.map(|s| excerpt(s, at)),
                after: b.map(|s| excerpt(s, at)),
            })
        })
        .collect()
}

// None means the key occurred more than once. Never pair duplicate keys by position.
fn index<'a>(items: impl Iterator<Item = (usize, &'a str)>) -> BTreeMap<&'a str, Option<usize>> {
    let mut map = BTreeMap::new();
    for (i, key) in items {
        if !key.trim().is_empty() {
            map.entry(key).and_modify(|v| *v = None).or_insert(Some(i));
        }
    }
    map
}

fn names(entries: &[Entry], parent: Option<usize>) -> BTreeMap<&str, Option<usize>> {
    let mut i = parent.map_or(0, |p| p + 1);
    let end = parent.map_or(entries.len(), |p| entries[p].end);
    index(std::iter::from_fn(|| {
        if i >= end {
            return None;
        }
        let item = (i, entries[i].description.value.as_str());
        i = entries[i].end;
        Some(item)
    }))
}

struct Pairs {
    forward: Vec<Option<usize>>,
    reverse: Vec<Option<usize>>,
    by_name: Vec<bool>,
    review_old: Vec<bool>,
    review_new: Vec<bool>,
}

impl Pairs {
    fn build(a: &[Entry], b: &[Entry]) -> Self {
        let mut pairs = Self {
            forward: vec![None; a.len()],
            reverse: vec![None; b.len()],
            by_name: vec![false; a.len()],
            review_old: Vec::new(),
            review_new: Vec::new(),
        };
        let left = index(a.iter().enumerate().map(|(i, e)| (i, e.id.trim())));
        let right = index(b.iter().enumerate().map(|(i, e)| (i, e.id.trim())));
        let mut parents = vec![(None, None)];
        for (id, i) in &left {
            if let (Some(i), Some(Some(j))) = (i, right.get(id)) {
                pairs.forward[*i] = Some(*j);
                pairs.reverse[*j] = Some(*i);
                parents.push((Some(*i), Some(*j)));
            }
        }
        // Only fall back to a unique sibling name under already paired parents.
        while let Some((old, new)) = parents.pop() {
            let l = names(a, old);
            let r = names(b, new);
            for (name, i) in &l {
                if let (Some(i), Some(Some(j))) = (i, r.get(name))
                    && pairs.forward[*i].is_none()
                    && pairs.reverse[*j].is_none()
                {
                    pairs.forward[*i] = Some(*j);
                    pairs.reverse[*j] = Some(*i);
                    pairs.by_name[*i] = true;
                    parents.push((Some(*i), Some(*j)));
                }
            }
        }
        pairs.review_old = review(a, b, &pairs.forward, &pairs.reverse);
        pairs.review_new = review(b, a, &pairs.reverse, &pairs.forward);
        pairs
    }
}

// A name already claimed by a matched ID is not a competing candidate.
fn review(
    entries: &[Entry],
    other: &[Entry],
    forward: &[Option<usize>],
    reverse: &[Option<usize>],
) -> Vec<bool> {
    let mut ids = BTreeSet::new();
    let mut siblings = BTreeSet::new();
    for (e, pair) in other.iter().zip(reverse) {
        if pair.is_some() {
            continue;
        }
        if !e.id.trim().is_empty() {
            ids.insert(e.id.trim());
        }
        if !e.description.value.is_empty() || e.id.is_empty() {
            siblings.insert((e.parent, e.description.value.as_str()));
        }
    }
    let mut review = vec![false; entries.len()];
    for (i, e) in entries.iter().enumerate() {
        if forward[i].is_some() {
            continue;
        }
        let parent = e.parent.and_then(|p| forward[p]);
        let comparable = e.parent.is_none() || parent.is_some();
        review[i] = ids.contains(e.id.trim())
            || e.parent.is_some_and(|p| review[p])
            || (comparable && siblings.contains(&(parent, e.description.value.as_str())));
    }
    review
}

impl Comparison {
    /// Compare saved files in the indicated direction. Never evaluates scripts.
    pub fn open(before: &Path, after: &Path) -> Result<Self> {
        let read = |path: &Path| Snapshot::open(path).with_context(|| path.display().to_string());
        Ok(Self::between(read(before)?, read(after)?))
    }

    fn between(old: Snapshot, new: Snapshot) -> Self {
        let mut report = Self::default();
        let a = &old.table.entries;
        let b = &new.table.entries;
        if old.table.source == new.table.source {
            report.unchanged = a.len();
            return report;
        }
        let pairs = Pairs::build(a, b);
        for (i, entry) in a.iter().enumerate() {
            if let Some(j) = pairs.forward[i] {
                let moved = match (entry.parent, b[j].parent) {
                    (Some(p), Some(q)) => pairs.forward[p] != Some(q),
                    (x, y) => x != y,
                };
                let mut fields = differences(old.fields(i, moved), new.fields(j, moved));
                if moved && !fields.iter().any(|f| f.field == "Parent group") {
                    fields.push(Difference {
                        field: "Parent group",
                        before: entry
                            .parent
                            .map(|p| format!("{} [{}]", old.title(p), p + 1)),
                        after: b[j].parent.map(|p| format!("{} [{}]", new.title(p), p + 1)),
                    });
                }
                if fields.is_empty() {
                    report.unchanged += 1;
                    continue;
                }
                report.changes.push(Change {
                    kind: Kind::Modified,
                    title: new.title(j),
                    matched_by_name: pairs.by_name[i],
                    fields,
                });
            } else {
                report.changes.push(Change {
                    kind: if pairs.review_old[i] {
                        Kind::Review
                    } else {
                        Kind::Removed
                    },
                    title: old.title(i),
                    matched_by_name: false,
                    fields: differences(old.fields(i, true), Fields::new()),
                });
            }
        }
        for (j, pair) in pairs.reverse.iter().enumerate() {
            if pair.is_none() {
                report.changes.push(Change {
                    kind: if pairs.review_new[j] {
                        Kind::Review
                    } else {
                        Kind::Added
                    },
                    title: new.title(j),
                    matched_by_name: false,
                    fields: differences(Fields::new(), new.fields(j, true)),
                });
            }
        }
        let fields = differences(old.header(), new.header());
        if !fields.is_empty() {
            report.changes.push(Change {
                kind: Kind::Table,
                title: String::new(),
                matched_by_name: false,
                fields,
            });
        }
        report
    }
}

#[cfg(test)]
mod tests;
