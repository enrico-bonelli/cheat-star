//! Edits to data entries. Pointer steps are presented in evaluation order.
use crate::partial_escape;
use crate::{
    Address, Entry, Hotkey, Packed, Table, child,
    record::{Layout, ce_type},
    scan::{DisplayMode, Kind},
};
use anyhow::{Context, Result, ensure};
use roxmltree::Node;
use std::ops::Range;

pub(super) type Patch = (Range<usize>, String);

#[derive(Clone, Debug, PartialEq)]
pub(super) struct OriginalValue {
    kind: String,
    custom_type: Option<String>,
    layout: Option<Layout>,
    packed: Option<Packed>,
    offsets: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValueSettings {
    pub kind: Kind,
    /// Bytes for UTF-8, code units for UTF-16LE. Ignored for numbers.
    pub units: usize,
    /// Optional packed format (`Array of byte` or `Binary`) overriding `kind`.
    pub packed: Option<Packed>,
    pub address: String,
    /// Signed hexadecimal offsets, first dereference first.
    pub steps: Vec<String>,
}

impl Layout {
    pub(super) fn xml(self) -> String {
        let mut xml = format!("<VariableType>{}</VariableType>", ce_type(self.kind));
        if self.kind.text() {
            xml.push_str(&format!("<Length>{}</Length><Unicode>{}</Unicode><CodePage>0</CodePage><ZeroTerminate>0</ZeroTerminate>",self.units,u8::from(self.kind==Kind::Utf16)));
        } else if !matches!(self.kind, Kind::F32 | Kind::F64)
            && self.kind.fixed_decimals().is_none()
        {
            let signed = matches!(self.kind, Kind::I8 | Kind::I16 | Kind::I32 | Kind::I64);
            xml.push_str(&format!(
                "<ShowAsSigned>{}</ShowAsSigned>",
                u8::from(signed)
            ));
        }
        xml
    }
}

fn simple(node: Node) -> Result<()> {
    ensure!(
        node.attributes().len() == 0 && node.children().all(|n| n.is_text()),
        "Cannot replace enriched <{}> content",
        node.tag_name().name()
    );
    Ok(())
}

fn unique<'a, 'b>(node: Node<'a, 'b>, name: &str) -> Result<Option<Node<'a, 'b>>> {
    let mut fields = node.children().filter(|n| n.has_tag_name(name));
    let field = fields.next();
    ensure!(fields.next().is_none(), "Multiple <{name}> fields");
    Ok(field)
}

impl Entry {
    pub fn can_configure(&self) -> bool {
        (self.layout.is_some() || self.packed.is_some())
            && self.script.is_none()
            && self.address.editable()
    }

    pub fn settings(&self) -> Option<ValueSettings> {
        if !self.can_configure() {
            return None;
        }
        let (kind, units) = match self.layout {
            Some(layout) => (layout.kind, layout.units),
            None => (Kind::U8, 1),
        };
        Some(ValueSettings {
            kind,
            units,
            packed: self.packed,
            address: self.address.value.clone(),
            steps: self.offsets.iter().rev().cloned().collect(),
        })
    }

    pub fn revert(&mut self) {
        self.description.reset();
        self.address.reset();
        if let Some(old) = self.original_value.take() {
            self.kind = old.kind;
            self.custom_type = old.custom_type;
            self.layout = old.layout;
            self.packed = old.packed;
            self.offsets = old.offsets;
        }
        if let Some(old) = self.original_script.take() {
            self.script = Some(old);
        }
        if let Some(old) = self.original_hotkeys.take() {
            self.hotkeys = old;
        }
    }

    fn set_value(&mut self, value: ValueSettings) {
        let old = self.original_value.get_or_insert_with(|| {
            Box::new(OriginalValue {
                kind: self.kind.clone(),
                custom_type: self.custom_type.clone(),
                layout: self.layout,
                packed: self.packed,
                offsets: self.offsets.clone(),
            })
        });
        self.address.value = value.address;
        self.offsets = value.steps.into_iter().rev().collect();
        if let Some(packed) = value.packed {
            self.kind = packed.type_name().into();
            self.custom_type = None;
            self.layout = None;
            self.packed = Some(packed);
        } else {
            self.packed = None;
            if old.layout.is_some_and(|l| l.kind == value.kind) {
                let orig = old.layout.unwrap();
                self.kind.clone_from(&old.kind);
                self.custom_type.clone_from(&old.custom_type);
                self.layout = Some(Layout {
                    units: if value.kind.text() {
                        value.units
                    } else {
                        orig.units
                    },
                    ..orig
                });
            } else {
                self.kind = ce_type(value.kind).into();
                self.custom_type = None;
                let prev_same_ce = old
                    .layout
                    .is_some_and(|l| ce_type(value.kind) == ce_type(l.kind));
                self.layout = Some(Layout {
                    kind: value.kind,
                    units: if value.kind.text() { value.units } else { 1 },
                    display: if prev_same_ce {
                        old.layout.unwrap().display
                    } else {
                        DisplayMode::Standard
                    },
                });
            }
        }
        if self.layout == old.layout && self.packed == old.packed && self.offsets == old.offsets {
            self.original_value = None;
        }
    }

    pub(super) fn offset_xml(&self) -> String {
        if self.offsets.is_empty() {
            return String::new();
        }
        let mut xml = String::from("<Offsets>");
        for step in &self.offsets {
            xml.push_str(&format!(
                "<Offset>{}</Offset>",
                partial_escape(step.as_str())
            ));
        }
        xml.push_str("</Offsets>");
        xml
    }

    pub(super) fn patches(&self, node: Node, source: &str) -> Result<Vec<Patch>> {
        let mut edits = Vec::new();
        for field in [&self.description, &self.address] {
            if field.changed() {
                let span = field
                    .span
                    .clone()
                    .context("Field contains protected markup")?;
                let escaped = partial_escape(field.value.as_str());
                edits.push((
                    span,
                    if field.quoted {
                        format!("\"{escaped}\"")
                    } else {
                        escaped.into_owned()
                    },
                ));
            }
        }
        if self.template != Some(self.key) {
            let id = format!("<ID>{}</ID>", self.id);
            if let Some(n) = unique(node, "ID")? {
                simple(n)?;
                edits.push((n.range(), id));
            } else {
                let span = node.range();
                let raw = &source[span.clone()];
                if raw.ends_with("/>") {
                    edits.push((span.end - 2..span.end, format!(">{id}</CheatEntry>")));
                } else {
                    let at = span.start + raw.rfind("</").context("Missing closing tag")?;
                    edits.push((at..at, id));
                }
            }
        }
        if self.original_script.is_some() {
            let n = unique(node, "AssemblerScript")?.context("Missing <AssemblerScript> field")?;
            simple(n)?;
            let body = partial_escape(self.script.as_deref().unwrap_or(""));
            edits.push((
                n.range(),
                format!("<AssemblerScript>{body}</AssemblerScript>"),
            ));
        }
        if self.original_hotkeys.is_some() {
            let xml = self
                .hotkeys
                .as_deref()
                .map(Hotkey::list_xml)
                .unwrap_or_default();
            if let Some(n) = unique(node, "Hotkeys")? {
                edits.push((n.range(), xml));
            } else if !xml.is_empty() {
                let span = node.range();
                let raw = &source[span.clone()];
                let at = span.start + raw.rfind("</").context("Missing closing tag")?;
                edits.push((at..at, xml));
            }
        }
        let Some(old) = &self.original_value else {
            return Ok(edits);
        };
        let type_changed =
            self.packed != old.packed || self.layout.map(|l| l.kind) != old.layout.map(|l| l.kind);
        if type_changed {
            let new_xml = if let Some(packed) = self.packed {
                packed.xml()
            } else {
                self.layout.context("Missing layout")?.xml()
            };
            let keep_hex =
                self.packed.is_none() && self.layout.is_some_and(|l| l.display == DisplayMode::Hex);
            for name in [
                "VariableType",
                "CustomType",
                "ShowAsSigned",
                "ShowAsHex",
                "Length",
                "Unicode",
                "CodePage",
                "ZeroTerminate",
                "ByteLength",
                "BitStart",
                "BitLength",
                "ShowAsBinary",
            ] {
                if name == "ShowAsHex" && keep_hex {
                    continue;
                }
                if let Some(n) = unique(node, name)? {
                    simple(n)?;
                    edits.push((
                        n.range(),
                        if name == "VariableType" {
                            new_xml.clone()
                        } else {
                            String::new()
                        },
                    ));
                }
            }
        } else if let (Some(layout), Some(old_layout)) = (self.layout, old.layout)
            && layout.units != old_layout.units
        {
            let n = unique(node, "Length")?.context("Missing text length")?;
            simple(n)?;
            edits.push((n.range(), format!("<Length>{}</Length>", layout.units)));
        }
        if old.offsets != self.offsets {
            let span = if let Some(n) = unique(node, "Offsets")? {
                ensure!(n.attributes().len() == 0, "Offsets have extra attributes");
                for part in n.children() {
                    if part.is_text() && part.text().unwrap_or("").trim().is_empty() {
                        continue;
                    }
                    ensure!(part.has_tag_name("Offset"), "Offsets contain extra markup");
                    simple(part)?;
                }
                n.range()
            } else {
                let at = child(node, "Address")
                    .context("Missing address")?
                    .range()
                    .end;
                at..at
            };
            edits.push((span, self.offset_xml()));
        }
        Ok(edits)
    }
}

impl Table {
    /// Update an existing Auto Assembler script entry atomically. Returns the
    /// previous entry for undo when changed.
    pub fn set_script(&mut self, index: usize, script: String) -> Result<Option<Entry>> {
        let entry = self.entries.get(index).context("Missing entry")?;
        ensure!(entry.script.is_some(), "This entry has no script");
        if entry.script.as_deref() == Some(script.as_str()) {
            return Ok(None);
        }
        let before = entry.clone();
        let entry = &mut self.entries[index];
        if entry.original_script.is_none() {
            entry.original_script = entry.script.clone();
        }
        entry.script = Some(script);
        if entry.original_script.as_deref() == entry.script.as_deref() {
            entry.original_script = None;
        }
        if let Err(err) = self.to_xml() {
            self.entries[index] = before;
            return Err(err);
        }
        Ok(Some(before))
    }

    /// Append a new top-level Auto Assembler script entry.
    pub fn add_script(&mut self, description: String, script: String) -> Result<usize> {
        let id = self.next_id();
        ensure!(id <= u32::MAX as u64, "No more entry IDs available");
        let description = if description.trim().is_empty() {
            "Auto Assemble script".into()
        } else {
            description
        };
        let index = self.entries.len();
        let key = self.next_key;
        self.next_key += 1;
        self.entries.push(Entry {
            key,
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
            description: crate::Field::new_value(description),
            address: crate::Field::new_value(String::new()),
            kind: "Auto Assembler Script".into(),
            custom_type: None,
            layout: None,
            offsets: Vec::new(),
            script: Some(script),
            parent: None,
            depth: 0,
            end: index + 1,
        });
        if let Err(err) = self.to_xml() {
            self.entries.pop();
            self.next_key -= 1;
            return Err(err);
        }
        Ok(index)
    }

    /// Update an entry's `<Hotkeys>` list atomically. Returns the previous entry for undo.
    pub fn set_hotkeys(&mut self, index: usize, hotkeys: Vec<Hotkey>) -> Result<Option<Entry>> {
        let entry = self.entries.get(index).context("Missing entry")?;
        for hk in &hotkeys {
            ensure!(
                (1..=5).contains(&hk.keys.len()) && hk.keys.iter().all(|&k| k != 0),
                "Each hotkey must have 1–5 non-zero keys"
            );
        }
        let next: Option<std::sync::Arc<[Hotkey]>> = if hotkeys.is_empty() {
            None
        } else {
            Some(hotkeys.into())
        };
        if entry.hotkeys == next {
            return Ok(None);
        }
        let before = entry.clone();
        let entry = &mut self.entries[index];
        if entry.original_hotkeys.is_none() {
            entry.original_hotkeys = Some(entry.hotkeys.clone());
        }
        entry.hotkeys = next;
        if entry.original_hotkeys.as_ref() == Some(&entry.hotkeys) {
            entry.original_hotkeys = None;
        }
        if let Err(err) = self.to_xml() {
            self.entries[index] = before;
            return Err(err);
        }
        Ok(Some(before))
    }

    /// Apply a draft atomically. Return the previous entry for undo.
    pub fn configure(&mut self, index: usize, mut value: ValueSettings) -> Result<Option<Entry>> {
        let entry = self.entries.get(index).context("Missing entry")?;
        let current = entry.settings().context("This entry is read-only")?;
        if let Some(packed) = value.packed {
            packed.byte_count()?;
        } else {
            if !value.kind.text() {
                value.units = 1;
            }
            Address::size(value.kind, value.units)?;
        }
        if current == value {
            return Ok(None);
        }
        let before = entry.clone();
        self.entries[index].set_value(value);
        if let Err(err) = self.watch(index).and_then(|_| self.to_xml()) {
            self.entries[index] = before;
            return Err(err);
        }
        Ok(Some(before))
    }

    /// Copy disjoint subtrees immediately after their originals in document order.
    pub fn duplicate(&mut self, indices: &[usize]) -> Result<Vec<usize>> {
        ensure!(!indices.is_empty(), "Select entries to duplicate");
        let mut selected = indices.to_vec();
        selected.sort_unstable();
        let mut ranges = Vec::new();
        let mut end = 0;
        let mut count = 0;
        for start in selected {
            if start < end {
                continue;
            }
            end = self.entries.get(start).context("Missing entry")?.end;
            ranges.push(start..end);
            count += end - start;
        }
        let mut id = self.next_id();
        ensure!(
            id + count as u64 <= u64::from(u32::MAX) + 1,
            "No free entry IDs"
        );
        let before = self.outline();
        let mut ranges = ranges.into_iter().peekable();
        let mut positions = Vec::with_capacity(self.entries.len());
        let mut rows = Vec::with_capacity(self.entries.len() + count);
        let mut roots = Vec::new();
        for (i, mut row) in self.entries.drain(..).enumerate() {
            row.parent = row.parent.map(|p| positions[p]);
            positions.push(rows.len());
            rows.push(row);
            if ranges.peek().is_some_and(|r| r.end == i + 1) {
                let range = ranges.next().unwrap();
                let start = positions[range.start];
                let length = range.len();
                roots.push(rows.len());
                for j in start..start + length {
                    let mut copy = rows[j].clone();
                    if j != start {
                        copy.parent = copy.parent.map(|p| p + length);
                    }
                    copy.key = self.next_key;
                    self.next_key += 1;
                    copy.id = id.to_string();
                    id += 1;
                    rows.push(copy);
                }
            }
        }
        self.entries = rows;
        self.reindex();
        if let Err(err) = self.to_xml() {
            self.restore(before, None)?;
            return Err(err);
        }
        Ok(roots)
    }
}
