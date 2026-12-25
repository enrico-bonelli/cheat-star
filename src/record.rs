//! Direct and pointer entries shared by the table editor and the scanner.
use crate::partial_escape;
use crate::{
    Entry, Field, Table, child,
    scan::{DisplayMode, Kind},
    text,
};
use anyhow::{Context, Result, ensure};
use roxmltree::Node;
use std::fmt::Write;

/// Stored as metadata. Execution requires explicit per-session authorization.
#[derive(Debug)]
pub(crate) struct Hotkey {
    pub id: Option<u32>,
    pub keys: Vec<u8>,
    pub action: Option<u8>,
    pub value: String,
    pub description: String,
}

impl Hotkey {
    pub fn read(node: Node) -> Option<std::sync::Arc<[Self]>> {
        let list = child(node, "Hotkeys")?;
        Some(
            list.children()
                .filter(|n| n.has_tag_name("Hotkey"))
                .map(|binding| {
                    let field = |name| child(binding, name).map(text).unwrap_or_default();
                    let action = match field("Action").trim() {
                        "Toggle Activation" => Some(0),
                        "Toggle Activation Allow Increase" => Some(1),
                        "Toggle Activation Allow Decrease" => Some(2),
                        "Activate" => Some(3),
                        "Deactivate" => Some(4),
                        "Set Value" => Some(5),
                        "Increase Value" => Some(6),
                        "Decrease Value" => Some(7),
                        _ => None,
                    };
                    // Keep the slot even when malformed. Never shorten an invalid chord
                    // to a different, valid combination.
                    let keys = child(binding, "Keys")
                        .into_iter()
                        .flat_map(|keys| keys.children())
                        .filter(|n| n.has_tag_name("Key"))
                        .take(6)
                        .map(|key| text(key).trim().parse::<u8>().ok().filter(|k| *k != 0))
                        .collect::<Option<Vec<_>>>()
                        .filter(|v| v.len() <= 5)
                        .unwrap_or_default();
                    Self {
                        id: field("ID").trim().parse().ok(),
                        keys,
                        action,
                        value: field("Value"),
                        description: field("Description"),
                    }
                })
                .collect(),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Address {
    pub location: u64,
    pub kind: Kind,
    /// Number of bytes in the selected process, including for UTF-16LE.
    pub bytes: usize,
}

impl Address {
    pub fn parse(hex: &str, kind: Kind, units: usize) -> Result<Self> {
        let hex = hex.trim();
        let digits = hex
            .strip_prefix("0x")
            .or_else(|| hex.strip_prefix("0X"))
            .unwrap_or(hex);
        ensure!(
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_hexdigit()),
            "Enter a hexadecimal address"
        );
        let location = u64::from_str_radix(digits, 16).context("Address exceeds 64 bits")?;
        let bytes = Self::size(kind, units)?;
        ensure!(
            location != 0 && location.checked_add(bytes as u64).is_some(),
            "Invalid address range"
        );
        Ok(Self {
            location,
            kind,
            bytes,
        })
    }

    pub(crate) fn size(kind: Kind, units: usize) -> Result<usize> {
        let bytes = match kind {
            Kind::Utf8 => units,
            Kind::Utf16 => units.checked_mul(2).context("Invalid length")?,
            _ => kind.width(),
        };
        ensure!((1..=4096).contains(&bytes), "Text must occupy 1–4096 bytes");
        Ok(bytes)
    }

    pub fn units(self) -> usize {
        if self.kind == Kind::Utf16 {
            self.bytes / 2
        } else {
            self.bytes
        }
    }
}

/// Direct entry. The original two-field literal remains valid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub description: String,
    pub address: Address,
}

impl Record {
    pub fn direct(description: String, address: Address) -> Self {
        Self {
            description,
            address,
        }
    }
}

/// Input for a batch containing pointer entries or a mix of direct and pointer entries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableRecord {
    pub description: String,
    pub address: Address,
    pub base: Option<String>,
    /// Pointer offsets in Cheat Engine XML storage order (last dereference first).
    pub offsets: Vec<String>,
}

impl From<Record> for TableRecord {
    fn from(record: Record) -> Self {
        Self {
            description: record.description,
            address: record.address,
            base: None,
            offsets: Vec::new(),
        }
    }
}

pub(super) fn ce_type(kind: Kind) -> &'static str {
    match kind {
        Kind::I8 | Kind::U8 => "Byte",
        Kind::I16 | Kind::U16 => "2 Bytes",
        Kind::I32 | Kind::U32 => "4 Bytes",
        Kind::I64 | Kind::U64 => "8 Bytes",
        Kind::F32 => "Float",
        Kind::F64 => "Double",
        Kind::Fixed64x100000 => "Fixed point (x100000)",
        Kind::Fixed32x100000 => "Fixed point 32 (x100000)",
        Kind::Fixed32x1000 => "Fixed point 32 (x1000)",
        Kind::Utf8 | Kind::Utf16 => "String",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub kind: Kind,
    pub units: usize,
    pub display: DisplayMode,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct StringOptions {
    pub units: usize,
    pub unicode: bool,
    pub codepage: bool,
}

impl StringOptions {
    pub fn read(node: Node) -> Self {
        Self {
            units: child(node, "Length")
                .and_then(|n| text(n).trim().parse().ok())
                .unwrap_or(0),
            unicode: flag(node, "Unicode"),
            codepage: flag(node, "CodePage"),
        }
    }
}

fn flag(node: Node, name: &str) -> bool {
    child(node, name).is_some_and(|n| text(n).trim() == "1")
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Packed {
    Bytes {
        size: usize,
        hex: bool,
    },
    Bits {
        start: usize,
        size: usize,
        binary: bool,
    },
}

impl Packed {
    pub fn read(node: Node, name: &str) -> Option<Self> {
        let number = |tag, default| {
            child(node, tag).map_or(default, |n| text(n).trim().parse().unwrap_or(usize::MAX))
        };
        match name {
            "Array of byte" => Some(Self::Bytes {
                size: number("ByteLength", 0),
                hex: flag(node, "ShowAsHex"),
            }),
            "Binary" => Some(Self::Bits {
                start: number("BitStart", 0),
                size: number("BitLength", 0),
                binary: flag(node, "ShowAsBinary"),
            }),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(crate) struct DropDown {
    pub text: String,
    pub link: Option<String>,
    pub read_only: bool,
    pub description_only: bool,
    pub display: bool,
}

impl DropDown {
    pub fn read(node: Node) -> Option<std::sync::Arc<Self>> {
        let list = child(node, "DropDownList");
        let link = child(node, "DropDownListLink").map(text);
        if list.is_none() && link.is_none() {
            return None;
        }
        let enabled = |name: &str| list.and_then(|n| n.attribute(name)) == Some("1");
        Some(std::sync::Arc::new(Self {
            text: list.map(text).unwrap_or_default(),
            link,
            read_only: enabled("ReadOnly"),
            description_only: enabled("DescriptionOnly"),
            display: enabled("DisplayValueAsItem"),
        }))
    }
}

pub(super) fn layout(
    node: Node,
    name: &str,
    custom: Option<&str>,
    string: Option<StringOptions>,
) -> Option<Layout> {
    value_layout(
        name,
        custom,
        flag(node, "ShowAsSigned"),
        flag(node, "ShowAsHex"),
        string,
    )
}

/// XML entries and per-run Lua records share the same type and display rules.
pub(crate) fn value_layout(
    name: &str,
    custom: Option<&str>,
    signed: bool,
    hex: bool,
    string: Option<StringOptions>,
) -> Option<Layout> {
    let mut display = DisplayMode::Standard;
    let kind = match name {
        "Byte" => {
            if signed {
                Kind::I8
            } else {
                Kind::U8
            }
        }
        "2 Bytes" => {
            if signed {
                Kind::I16
            } else {
                Kind::U16
            }
        }
        "4 Bytes" => {
            if signed {
                Kind::I32
            } else {
                Kind::U32
            }
        }
        "8 Bytes" => {
            if signed {
                Kind::I64
            } else {
                Kind::U64
            }
        }
        "Float" => Kind::F32,
        "Double" => Kind::F64,
        "Fixed point (x100000)" => Kind::Fixed64x100000,
        "Fixed point 32 (x100000)" => Kind::Fixed32x100000,
        "Fixed point 32 (x1000)" => Kind::Fixed32x1000,
        // Recognize only verified names in the active CustomType field.
        // WindowsCustomType in a Linux port is archival metadata.
        "Custom" => match custom?.trim() {
            "CK3 Decimal" => Kind::Fixed64x100000,
            "CK3 Decimal (4 Bytes)" => Kind::Fixed32x100000,
            "CK3 Percent (4 Bytes)" => Kind::Fixed32x1000,
            "CK3 Whole Number" | "Stellaris Integer8 (x100000)" => {
                display = DisplayMode::Whole;
                Kind::Fixed64x100000
            }
            "CK3 Whole Number (4 Bytes)" => {
                display = DisplayMode::Whole;
                Kind::Fixed32x100000
            }
            _ => return None,
        },
        "String" if string.is_some_and(|s| !s.codepage && s.units > 0) => {
            if string?.unicode {
                Kind::Utf16
            } else {
                Kind::Utf8
            }
        }
        _ => return None,
    };
    let units = if kind.text() { string?.units } else { 1 };
    if !kind.text() && hex {
        display = DisplayMode::Hex;
    }
    Some(Layout {
        kind,
        units,
        display,
    })
}

impl Entry {
    pub fn direct_address(&self) -> Option<Address> {
        if self.script.is_some() || !self.offsets.is_empty() {
            return None;
        }
        let Layout { kind, units, .. } = self.layout?;
        Address::parse(&self.address.value, kind, units).ok()
    }

    pub(super) fn write_record(&self, xml: &mut String) -> Result<()> {
        let layout = self.layout.context("Missing entry type")?;
        let name = partial_escape(self.description.value.as_str());
        let address = self
            .direct_address()
            .map(|a| format!("{:X}", a.location))
            .unwrap_or_else(|| partial_escape(self.address.value.as_str()).into_owned());
        write!(
            xml,
            "<CheatEntry>\n      <ID>{}</ID>\n      <Description>\"{name}\"</Description>\n      {}\n      <Address>{address}</Address>{}\n    </CheatEntry>",
            self.id,
            layout.xml(),
            self.offset_xml()
        )?;
        Ok(())
    }
}

impl Field {
    pub(super) fn new_value(value: String) -> Self {
        Self {
            original: value.clone(),
            value,
            span: None,
            quoted: false,
            added: true,
        }
    }
}

impl Table {
    pub fn empty() -> Self {
        Self::parse("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<CheatTable CheatEngineTableVersion=\"45\">\n  <CheatEntries/>\n</CheatTable>\n".into()).expect("valid empty table")
    }

    /// Append top-level records as one transaction, without rebasing pending XML edits.
    pub fn append(&mut self, records: Vec<impl Into<TableRecord>>) -> Result<usize> {
        ensure!(!records.is_empty(), "Select at least one result");
        let start = self.entries.len();
        let next = self.next_id();
        let mut entries = Vec::with_capacity(records.len());
        let mut check_watches = Vec::new();
        for (next, record) in (next..).zip(records) {
            ensure!(next <= u32::MAX as u64, "No more entry IDs available");
            let record = record.into();
            let a = record.address;
            let has_pointer_meta = record.base.is_some() || !record.offsets.is_empty();
            let address_text = if let Some(base) = record.base {
                ensure!(
                    Address::size(a.kind, a.units())? == a.bytes,
                    "Invalid value size"
                );
                ensure!(!base.trim().is_empty(), "Missing address base");
                base
            } else {
                let hex = format!("{:X}", a.location);
                ensure!(
                    Address::parse(&hex, a.kind, a.units())? == a,
                    "Invalid value size"
                );
                hex
            };
            let description = if record.description.trim().is_empty() {
                format!("{} at {address_text}", ce_type(a.kind))
            } else {
                record.description
            };
            if has_pointer_meta {
                check_watches.push(start + entries.len());
            }
            entries.push(Entry {
                key: self.next_key + entries.len(),
                template: None,
                color: 0,
                no_checkbox: false,
                options: Default::default(),
                hotkeys: None,
                dropdown: None,
                source_string: None,
                packed: None,
                original_value: None,
                original_parent: None,
                id: next.to_string(),
                description: Field::new_value(description),
                address: Field::new_value(address_text),
                kind: ce_type(a.kind).into(),
                custom_type: None,
                layout: Some(Layout {
                    kind: a.kind,
                    units: if a.kind.text() { a.units() } else { 1 },
                    display: DisplayMode::Standard,
                }),
                offsets: record.offsets,
                script: None,
                parent: None,
                depth: 0,
                end: start + entries.len() + 1,
            });
        }
        let added = entries.len();
        self.next_key += added;
        self.entries.extend(entries);
        for index in check_watches {
            if let Err(err) = self.watch(index) {
                self.entries.truncate(start);
                self.next_key -= added;
                return Err(err);
            }
        }
        Ok(start)
    }

    pub fn is_new(&self, index: usize) -> bool {
        self.entries
            .get(index)
            .is_some_and(|e| e.key >= self.saved_len)
    }
}
