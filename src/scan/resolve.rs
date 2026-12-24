//! Compile the data-only subset of CT addresses into a bounded list of reads and additions.
use super::{AccessError, DisplayMode, Kind, Session};
use crate::Address;
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    ops::Range,
    os::unix::fs::FileExt,
};

const MAX_STEPS: usize = 64;
const MAX_DEPTH: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Base {
    Literal(u64),
    Module(String),
    Name(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Add(i64),
    Pointer,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Watch {
    base: Base,
    steps: Vec<Step>,
    pub kind: Kind,
    pub bytes: usize,
    display: DisplayMode,
}

impl From<Address> for Watch {
    fn from(address: Address) -> Self {
        Self {
            base: Base::Literal(address.location),
            steps: vec![],
            kind: address.kind,
            bytes: address.bytes,
            display: DisplayMode::Standard,
        }
    }
}

impl Watch {
    pub fn display_note(&self) -> Option<&'static str> {
        match self.display {
            DisplayMode::Standard => None,
            DisplayMode::Whole => Some("whole part"),
            DisplayMode::Hex => Some("raw hex"),
        }
    }

    /// A quoted module must be resolved from its mapped filename.
    pub fn module(&self) -> Option<&str> {
        match &self.base {
            Base::Module(name) => Some(name),
            _ => None,
        }
    }

    /// An unquoted name can be supplied manually for this table and session.
    pub fn symbol(&self) -> Option<&str> {
        match &self.base {
            Base::Name(name) => Some(name),
            _ => None,
        }
    }
}

pub struct Reading {
    pub location: u64,
    pub value: String,
}

fn hex(s: &str) -> Result<u64> {
    let digits = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    ensure!(
        !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_hexdigit()),
        "Expected hexadecimal digits"
    );
    u64::from_str_radix(digits, 16).context("Hex number exceeds 64 bits")
}

mod expression;
pub(crate) use expression::{Offline, OfflineTarget, StaticExpr};
mod image;
pub use image::MemoryImage;

type Modules = BTreeMap<String, Option<u64>>;

fn modules(maps: &str) -> Modules {
    let mut result = Modules::new();
    for line in maps.lines() {
        let Some((fields, path)) = line.split_once('/') else {
            continue;
        };
        let mut fields = fields.split_whitespace();
        let Some((start, _)) = fields.next().and_then(|r| r.split_once('-')) else {
            continue;
        };
        let Ok(start) = hex(start) else { continue };
        // Use the file mapping at offset zero, not the first writable segment.
        if fields.next().is_none_or(|p| !p.ends_with('p'))
            || fields.next().and_then(|o| hex(o).ok()) != Some(0)
            || fields.nth(1).is_none_or(|inode| inode == "0")
            || path.starts_with("dev/")
            || path.ends_with(" (deleted)")
        {
            continue;
        }
        let name = path.rsplit('/').next().unwrap().to_ascii_lowercase();
        result
            .entry(name)
            .and_modify(|v| *v = None)
            .or_insert(Some(start));
    }
    result
}

fn pointer_size(pid: u32) -> Option<usize> {
    let mut header = [0; 6];
    File::open(format!("/proc/{pid}/exe"))
        .ok()?
        .read_exact_at(&mut header, 0)
        .ok()?;
    match &header {
        b"\x7fELF\x01\x01" => Some(4),
        b"\x7fELF\x02\x01" => Some(8),
        _ => None,
    }
}

// Keep offset checks, module precedence and pointer width identical for
// test images and read-only watches. The caller supplies the only byte source.
fn location(
    base: &Base,
    steps: &[Step],
    symbols: &BTreeMap<String, u64>,
    modules: Option<&Modules>,
    width: Option<usize>,
    read: impl Fn(u64, &mut [u8]) -> Result<()>,
) -> Result<u64> {
    let mut at = match base {
        Base::Literal(value) => *value,
        Base::Name(name) if symbols.contains_key(name) => symbols[name],
        Base::Name(name) | Base::Module(name) => modules
            .context("Module resolution requires an image or a process")?
            .get(name)
            .with_context(|| format!("Unknown module or symbol ‘{name}’"))?
            .with_context(|| AccessError::Ambiguous(name.clone()))?,
    };
    ensure!(
        at != 0 && (width != Some(4) || at <= u32::MAX as u64),
        "Invalid base address"
    );
    for step in steps {
        match step {
            Step::Add(n) => {
                at = at.checked_add_signed(*n).context("Address overflow")?;
                ensure!(
                    at != 0 && (width != Some(4) || at <= u32::MAX as u64),
                    "Invalid address after offset"
                );
            }
            Step::Pointer => {
                let width = width.context("Unknown target pointer width")?;
                let mut data = [0; 8];
                read(at, &mut data[..width])?;
                let next = u64::from_le_bytes(data);
                ensure!(next != 0, "Null pointer at {at:X}");
                at = next;
            }
        }
    }
    Ok(at)
}

struct Reader<'a> {
    memory: &'a File,
    ranges: Vec<Range<u64>>,
    modules: Modules,
    symbols: &'a BTreeMap<String, u64>,
    width: Option<usize>,
}

impl Reader<'_> {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<()> {
        let index = self.ranges.partition_point(|r| r.end <= at);
        ensure!(
            at != 0
                && self
                    .ranges
                    .get(index)
                    .is_some_and(|r| r.contains(&at) && r.end - at >= buffer.len() as u64),
            AccessError::Missing(at)
        );
        self.memory
            .read_exact_at(buffer, at)
            .with_context(|| format!("Cannot read {at:X}"))
    }

    fn observe(&self, watch: &Watch) -> Result<Reading> {
        observe_with(watch, self.symbols, &self.modules, self.width, |at, buf| {
            self.read(at, buf)
        })
    }
}

impl MemoryImage {
    /// Resolve a read-only watch batch using the same display and pointer rules
    /// as a session. Each unavailable address fails independently.
    pub fn observe(
        &self,
        watches: &[&Watch],
        symbols: &BTreeMap<String, u64>,
    ) -> Vec<Result<Reading>> {
        watches
            .iter()
            .map(|watch| {
                observe_with(
                    watch,
                    symbols,
                    &self.modules,
                    Some(self.width),
                    |at, buf| self.read(at, buf),
                )
            })
            .collect()
    }
}

fn observe_with(
    watch: &Watch,
    symbols: &BTreeMap<String, u64>,
    modules: &Modules,
    width: Option<usize>,
    read: impl Fn(u64, &mut [u8]) -> Result<()>,
) -> Result<Reading> {
    let at = location(
        &watch.base,
        &watch.steps,
        symbols,
        Some(modules),
        width,
        &read,
    )?;
    let mut buffer = [0; 4096];
    let size = watch.bytes;
    ensure!(
        (1..=buffer.len()).contains(&size)
            && (watch.kind.text() || size == watch.kind.width())
            && (watch.kind != Kind::Utf16 || size.is_multiple_of(2)),
        "Invalid data size"
    );
    read(at, &mut buffer[..size])?;
    Ok(Reading {
        location: at,
        value: watch.kind.format_as(&buffer[..size], watch.display),
    })
}

impl Session {
    /// Resolve every pointer again on each sample. Errors in one row are local
    /// to that row. Session bindings use lowercase keys and are never exported.
    pub fn observe(
        &self,
        watches: &[&Watch],
        symbols: &BTreeMap<String, u64>,
    ) -> Result<Vec<Result<Reading>>> {
        self.process.check()?;
        let maps = fs::read(format!("/proc/{}/maps", self.process.pid))?;
        let maps = String::from_utf8_lossy(&maps);
        let ranges = super::mappings(&maps, true);
        ensure!(!ranges.is_empty(), "No readable private data");
        let reader = Reader {
            memory: &self.memory,
            ranges,
            symbols,
            modules: if watches.iter().any(|w| !matches!(w.base, Base::Literal(_))) {
                modules(&maps)
            } else {
                Modules::new()
            },
            width: if watches.iter().any(|w| w.steps.contains(&Step::Pointer)) {
                pointer_size(self.process.pid)
            } else {
                None
            },
        };
        let results = watches.iter().map(|w| reader.observe(w)).collect();
        self.process.check()?;
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Table;
    use tempfile::tempfile;

    const MAPS: &str = "1000-1100 r--p 000000 08:02 11 /Some Game/My-Game.bin
1100-4000 rw-p 000100 08:02 11 /Some Game/My-Game.bin
4000-5000 r-xp 000000 08:02 22 /Other/plugin.so
5000-6000 rw-p 000000 08:02 33 /More/Plugin.SO
6000-7000 rw-p 000000 08:02 44 /dev/test";

    fn table(source: &str) -> Table {
        Table::parse(format!(
            r#"<CheatTable><CheatEntries>
          <CheatEntry><VariableType>4 Bytes</VariableType><Address>{source}</Address></CheatEntry>
        </CheatEntries><UserdefinedSymbols>
          <SymbolEntry><Name>player</Name><Address>"My-Game.bin"+100</Address></SymbolEntry>
          <SymbolEntry><Name>Loop</Name><Address>loop+8</Address></SymbolEntry>
        </UserdefinedSymbols></CheatTable>"#
        ))
        .unwrap()
    }

    fn reader<'a>(memory: &'a File, symbols: &'a BTreeMap<String, u64>) -> Reader<'a> {
        Reader {
            memory,
            ranges: crate::scan::regions(MAPS),
            modules: modules(MAPS),
            symbols,
            width: Some(8),
        }
    }

    #[test]
    fn offsets_and_brackets_follow_a_moving_chain() {
        let f = tempfile().unwrap();
        let symbols = BTreeMap::new();
        let mut reader = reader(&f, &symbols);
        f.write_all_at(&0x1800_u64.to_le_bytes(), 0x1100).unwrap();
        let mut xml = table("Player");
        xml.entries[0].offsets = vec!["-20".into(), "+8".into()];
        let from_offsets = xml.watch(0).unwrap();
        let from_expression = table(" [[PLAYER] + 8] - 0x20 ").watch(0).unwrap();
        assert_eq!(from_offsets, from_expression);
        for (next, expected) in [(0x2000_u64, 51_u32), (0x3000, 62)] {
            f.write_all_at(&next.to_le_bytes(), 0x1808).unwrap();
            f.write_all_at(&expected.to_le_bytes(), next - 0x20)
                .unwrap();
            let observed = reader.observe(&from_offsets).unwrap();
            assert_eq!(observed.location, next - 0x20);
            assert_eq!(observed.value, expected.to_string());
        }
        f.write_all_at(&[0xff; 4], 0x1104).unwrap();
        assert!(reader.observe(&from_offsets).is_err());
        reader.width = Some(4);
        assert_eq!(reader.observe(&from_offsets).unwrap().value, "62");
        reader.width = None;
        assert!(reader.observe(&from_offsets).is_err());
    }

    #[test]
    fn relative_children_follow_the_nearest_parent_even_under_groups() {
        let source = r#"<CheatTable><CheatEntries>
        <CheatEntry><Address>[base]+30</Address><CheatEntries>
        <CheatEntry><GroupHeader>1</GroupHeader><CheatEntries>
        <CheatEntry><VariableType>4 Bytes</VariableType><Address>-18</Address>
        <Offsets><Offset>4</Offset></Offsets></CheatEntry>
        </CheatEntries></CheatEntry></CheatEntries></CheatEntry></CheatEntries></CheatTable>"#;
        let mut xml = Table::parse(source.into()).unwrap();
        let target = xml.watch(2).unwrap();
        let f = tempfile().unwrap();
        f.write_all_at(&0x2000_u64.to_le_bytes(), 0x1100).unwrap();
        f.write_all_at(&0x3000_u64.to_le_bytes(), 0x2018).unwrap();
        f.write_all_at(&89_u32.to_le_bytes(), 0x3004).unwrap();
        assert!(reader(&f, &BTreeMap::new()).observe(&target).is_err());
        let bindings = BTreeMap::from([("base".into(), 0x1100)]);
        let value = reader(&f, &bindings).observe(&target).unwrap();
        assert_eq!(value.location, 0x3004);
        assert_eq!(value.value, "89");
        assert_eq!(xml.to_xml().unwrap(), source);
        xml.entries[0].address.value = "base+30".into();
        assert_ne!(target, xml.watch(2).unwrap());
    }

    #[test]
    fn invalid_or_unavailable_data_never_falls_back_to_another_address() {
        let f = tempfile().unwrap();
        f.set_len(0x7000).unwrap();
        let bindings = BTreeMap::from([("my-game.bin".into(), 0x3000)]);
        let reader = reader(&f, &bindings);
        for expr in [
            "loop",
            "Player+GG",
            "[base",
            "player]",
            "++8",
            "AA+1+",
            "x()*3",
            "0x12Q",
            "0",
            "X+1 2",
            "+8",
            "1--2",
        ] {
            assert!(table(expr).watch(0).is_err(), "{expr}");
        }
        assert!(
            table(&format!("1{}", "+1".repeat(MAX_STEPS + 1)))
                .watch(0)
                .is_err()
        );
        for expr in [
            "plugin.so",
            "unknown",
            "test",
            "1000",
            "[10FC]",
            "[1100]+1300",
            "3FFD",
            "FFFFFFFFFFFFFFFF+1101",
            "1-10",
            "[3FFC]",
            "6000",
        ] {
            assert!(
                reader.observe(&table(expr).watch(0).unwrap()).is_err(),
                "{expr}"
            );
        }
        let mut duplicate = table("Player");
        duplicate.symbols.insert("player".into(), None);
        assert!(duplicate.watch(0).is_err());
        let direct = table(r#""MY-GAME.bin"+100"#).watch(0).unwrap();
        assert_eq!(reader.observe(&direct).unwrap().location, 0x1100);
        let mut xml = table("1100");
        xml.entries[0].script = Some("ignored".into());
        assert!(xml.watch(0).is_err());
    }

    #[test]
    fn fixed_table_types_use_the_active_layout_and_preserve_xml() {
        let f = tempfile().unwrap();
        let symbols = BTreeMap::new();
        let reader = reader(&f, &symbols);
        f.write_all_at(&0x1800_u64.to_le_bytes(), 0x1100).unwrap();
        for (ty, custom, size, expected) in [
            ("Fixed point (x100000)", "", 8, "-1.235"),
            ("Fixed point 32 (x100000)", "", 4, "-1.235"),
            ("Fixed point 32 (x1000)", "", 4, "-123.5"),
            ("Custom", "CK3 Decimal", 8, "-1.235"),
            ("Custom", "CK3 Whole Number", 8, "-1"),
            ("Custom", "CK3 Decimal (4 Bytes)", 4, "-1.235"),
            ("Custom", "CK3 Whole Number (4 Bytes)", 4, "-1"),
            ("Custom", "CK3 Percent (4 Bytes)", 4, "-123.5"),
            ("Custom", "Stellaris Integer8 (x100000)", 8, "-1"),
        ] {
            f.write_all_at(&(-123500_i64).to_le_bytes(), 0x1804)
                .unwrap();
            let source = format!(
                r#"<CheatTable><CheatEntries><CheatEntry>
              <VariableType>{ty}</VariableType><CustomType>{custom}</CustomType>
              <WindowsCustomType>CK3 Percent (4 Bytes)</WindowsCustomType>
              <ShowAsSigned>0</ShowAsSigned><Address>1100</Address>
              <Offsets><Offset>4</Offset></Offsets>
            </CheatEntry></CheatEntries></CheatTable>"#
            );
            let xml = Table::parse(source.clone()).unwrap();
            let plan = xml.watch(0).unwrap();
            assert_eq!(plan.bytes, size);
            assert_eq!(
                reader.observe(&plan).unwrap().value,
                expected,
                "{ty} {custom}"
            );
            assert_eq!(xml.to_xml().unwrap(), source);
            if !custom.is_empty() {
                assert!(xml.entries[0].matches(&custom.to_lowercase()));
                let unknown = Table::parse(source.replace(custom, "unregistered")).unwrap();
                assert!(unknown.watch(0).is_err());
            }
            f.write_all_at(&(-1_i64).to_le_bytes(), 0x1804).unwrap();
            let hex =
                Table::parse(source.replace("<Address>", "<ShowAsHex>1</ShowAsHex><Address>"))
                    .unwrap();
            assert_eq!(
                reader.observe(&hex.watch(0).unwrap()).unwrap().value,
                "F".repeat(size * 2)
            );
        }
    }
}
