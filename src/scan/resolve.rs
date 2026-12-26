//! Compile the data-only subset of CT addresses into a bounded list of reads and additions.
use super::{AccessError, DisplayMode, Kind, Session};
use crate::Address;
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    fs::File,
    ops::Range,
    os::unix::fs::FileExt,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

const WATCH_MAP_TTL: Duration = Duration::from_secs(3);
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
    pub(super) display: DisplayMode,
    pub packed: Option<crate::Packed>,
}

impl From<Address> for Watch {
    fn from(address: Address) -> Self {
        Self {
            base: Base::Literal(address.location),
            steps: vec![],
            kind: address.kind,
            bytes: address.bytes,
            display: DisplayMode::Standard,
            packed: None,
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

    /// What is added after following each pointer, in reading order. Empty when
    /// the address does not start with a pointer.
    pub(crate) fn pointer_offsets(&self) -> Vec<i64> {
        let mut offsets = Vec::new();
        for step in &self.steps {
            match (step, offsets.last_mut()) {
                (Step::Pointer, _) => offsets.push(0),
                (Step::Add(n), Some(last)) => *last = i64::wrapping_add(*last, *n),
                (Step::Add(_), None) => {}
            }
        }
        offsets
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
    pub editable: String,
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

fn elf_width(pid: u32) -> Option<usize> {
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

// Only mapping metadata is cached. Pointer values and target bytes must
// always come from the pinned session, even on successive UI frames.
pub(super) struct WatchMaps {
    loaded: Instant,
    maps: String,
    ranges: Arc<[Range<u64>]>,
    modules: OnceLock<Arc<Modules>>,
    width: OnceLock<Option<usize>>,
}

struct Reader<'a> {
    memory: &'a File,
    ranges: Arc<[Range<u64>]>,
    modules: Arc<Modules>,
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
            .map_err(|e| super::access::classify_at(e.into(), at))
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
    if let Some(packed) = watch.packed {
        let expected = packed.byte_count()?;
        ensure!(
            size == expected && (1..=buffer.len()).contains(&size),
            "Invalid data size"
        );
        read(at, &mut buffer[..size])?;
        let value = packed.format(&buffer[..size]);
        return Ok(Reading {
            location: at,
            editable: value.clone(),
            value,
        });
    }
    ensure!(
        (1..=buffer.len()).contains(&size)
            && (watch.kind.text() || size == watch.kind.width())
            && (watch.kind != Kind::Utf16 || size.is_multiple_of(2)),
        "Invalid data size"
    );
    read(at, &mut buffer[..size])?;
    let value = watch.kind.format_as(&buffer[..size], watch.display);
    let editable = if watch.kind.text() {
        match value.find('\0') {
            Some(end) => value[..end].to_owned(),
            None => value.clone(),
        }
    } else {
        match watch.display {
            DisplayMode::Hex if watch.kind.is_integer() => value.clone(),
            DisplayMode::Standard => value.clone(),
            DisplayMode::Whole | DisplayMode::Hex => {
                watch.kind.format_as(&buffer[..size], DisplayMode::Standard)
            }
        }
    };
    Ok(Reading {
        location: at,
        value,
        editable,
    })
}

impl Session {
    fn watch_metadata(&self) -> Result<Arc<WatchMaps>> {
        let mut slot = self.watch_maps.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cache) = slot.as_ref().filter(|c| c.loaded.elapsed() < WATCH_MAP_TTL) {
            return Ok(cache.clone());
        }
        let maps = self.process.maps()?;
        let ranges = super::mappings(&maps, true);
        ensure!(!ranges.is_empty(), "No readable mappings");
        let cache = Arc::new(WatchMaps {
            loaded: Instant::now(),
            ranges: ranges.into(),
            maps,
            modules: OnceLock::new(),
            width: OnceLock::new(),
        });
        *slot = Some(cache.clone());
        Ok(cache)
    }
    /// Resolve every pointer again on each sample. Errors in one row are local
    /// to that row. Session bindings use lowercase keys and are never exported.
    pub fn observe(
        &self,
        watches: &[&Watch],
        symbols: &BTreeMap<String, u64>,
    ) -> Result<Vec<Result<Reading>>> {
        self.process.check()?;
        let cache = self.watch_metadata()?;
        let reader = Reader {
            memory: &self.memory,
            ranges: cache.ranges.clone(),
            symbols,
            modules: if watches.iter().any(|w| !matches!(w.base, Base::Literal(_))) {
                cache
                    .modules
                    .get_or_init(|| {
                        let discovered =
                            super::modules::discover_modules(&self.memory, &cache.maps);
                        Arc::new(super::modules::to_base_map(&discovered))
                    })
                    .clone()
            } else {
                Arc::default()
            },
            width: if watches.iter().any(|w| w.steps.contains(&Step::Pointer)) {
                *cache
                    .width
                    .get_or_init(|| self.pointer_width_in(&cache.maps))
            } else {
                None
            },
        };
        let results = watches.iter().map(|w| reader.observe(w)).collect();
        self.process.check()?;
        Ok(results)
    }

    /// Resolve a compiled base and pointer/offset chain against fresh
    /// `/proc/<pid>/maps`, bypassing the 3-second `WatchMaps` cache.
    fn resolve_compiled(
        &self,
        base: &Base,
        steps: &[Step],
        symbols: &BTreeMap<String, u64>,
    ) -> Result<u64> {
        self.process.check()?;
        let maps = self.process.maps()?;
        let ranges = super::mappings(&maps, true);
        ensure!(!ranges.is_empty(), "No readable mappings");
        let reader = Reader {
            memory: &self.memory,
            ranges: ranges.into(),
            symbols,
            modules: if !matches!(base, Base::Literal(_)) {
                let discovered = super::modules::discover_modules(&self.memory, &maps);
                Arc::new(super::modules::to_base_map(&discovered))
            } else {
                Arc::default()
            },
            width: self.pointer_width_in(&maps),
        };
        let at = location(
            base,
            steps,
            reader.symbols,
            Some(&reader.modules),
            reader.width,
            |at, buf| reader.read(at, buf),
        )?;
        self.process.check()?;
        Ok(at)
    }

    /// Resolve a watch against fresh `/proc/<pid>/maps`, bypassing the 3-second
    /// `WatchMaps` cache used by read-only `observe()`.
    pub(super) fn resolve_watch_fresh(
        &self,
        watch: &Watch,
        symbols: &BTreeMap<String, u64>,
    ) -> Result<u64> {
        self.resolve_compiled(&watch.base, &watch.steps, symbols)
    }

    /// Resolve a standalone address expression against fresh live process maps.
    pub fn resolve_expression(
        &self,
        expr: &str,
        symbols: &BTreeMap<String, u64>,
        aliases: &BTreeMap<String, String>,
    ) -> Result<u64> {
        let mut offline = Offline::default();
        offline.symbols.clone_from(symbols);
        offline.aliases.clone_from(aliases);
        crate::Table::empty().live_address(OfflineTarget::Expression(expr), &offline, self)
    }

    /// Format a live address as an exact symbol, `module+offset`, or padded hex.
    pub fn describe_address(
        &self,
        address: u64,
        include_modules: bool,
        include_symbols: bool,
        symbols: &BTreeMap<String, u64>,
        display_names: &BTreeMap<String, String>,
    ) -> Result<String> {
        self.process.check()?;
        let maps = self.process.maps()?;
        if self.pointer_width_in(&maps) == Some(4) && address > u32::MAX as u64 {
            anyhow::bail!("Address exceeds target pointer width");
        }
        if include_symbols
            && address != 0
            && let Some((key, _)) = symbols.iter().find(|&(_, &value)| value == address)
        {
            self.process.check()?;
            return Ok(display_names.get(key).unwrap_or(key).clone());
        }
        if include_modules {
            let modules = super::modules::discover_modules(&self.memory, &maps);
            let end = modules.partition_point(|m| m.base <= address);
            if let Some(m) = modules[..end]
                .iter()
                .rev()
                .find(|m| address == m.base || (address >= m.base && address - m.base < m.size))
            {
                let key = m.name.to_ascii_lowercase();
                let mut name = if !crate::compat::identifier(&key)
                    || key.bytes().all(|b| b.is_ascii_hexdigit())
                    || symbols.contains_key(&key)
                {
                    format!("\"{}\"", m.name)
                } else {
                    m.name.clone()
                };
                if address != m.base {
                    name.push_str(&format!("+{:X}", address - m.base));
                }
                self.process.check()?;
                return Ok(name);
            }
        }
        self.process.check()?;
        Ok(format!("{address:08X}"))
    }

    /// Read a live record value formatted identically to `MemoryImage::value`.
    pub(crate) fn live_value(
        &self,
        watch: &Watch,
        symbols: &BTreeMap<String, u64>,
    ) -> Result<(String, Option<String>)> {
        self.process.check()?;
        let maps = self.process.maps()?;
        let ranges = super::mappings(&maps, true);
        ensure!(!ranges.is_empty(), "No readable mappings");
        let reader = Reader {
            memory: &self.memory,
            ranges: ranges.into(),
            symbols,
            modules: if !matches!(watch.base, Base::Literal(_)) {
                let discovered = super::modules::discover_modules(&self.memory, &maps);
                Arc::new(super::modules::to_base_map(&discovered))
            } else {
                Arc::default()
            },
            width: self.pointer_width_in(&maps),
        };
        let at = location(
            &watch.base,
            &watch.steps,
            reader.symbols,
            Some(&reader.modules),
            reader.width,
            |at, buf| reader.read(at, buf),
        )?;
        let mut buffer = [0u8; 4096];
        let size = watch.bytes;
        if let Some(packed) = watch.packed {
            let expected = packed.byte_count()?;
            ensure!(
                size == expected && (1..=buffer.len()).contains(&size),
                "Invalid data size"
            );
            reader.read(at, &mut buffer[..size])?;
            self.process.check()?;
            let value = packed.format(&buffer[..size]);
            return Ok((value, None));
        }
        ensure!(
            (1..=buffer.len()).contains(&size)
                && (watch.kind.text() || size == watch.kind.width())
                && (watch.kind != Kind::Utf16 || size.is_multiple_of(2)),
            "Invalid data size"
        );
        reader.read(at, &mut buffer[..size])?;
        self.process.check()?;
        let data = &buffer[..size];
        let kind = watch.kind;
        let mode = watch.display;
        let mut value = kind.format_as(data, mode);
        if kind.text()
            && let Some(end) = value.find('\0')
        {
            value.truncate(end);
        }
        let numeric = if kind == Kind::U64 {
            Some(Kind::I64.format(data))
        } else if mode == DisplayMode::Hex {
            Some(kind.format(data))
        } else {
            None
        };
        Ok((value, numeric))
    }
}

// Inspect the mapped image, never reopen a pathname supplied by a process.
// A Wine loader may be ELF64 even when the main PE is 32 bit.
fn choose_width(widths: impl Iterator<Item = usize>, pid: u32) -> Option<usize> {
    let mut pe = None;
    for width in widths {
        if pe.is_some_and(|prior| prior != width) {
            return elf_width(pid);
        }
        pe = Some(width);
    }
    pe.or_else(|| elf_width(pid))
}
impl Session {
    pub(super) fn pointer_width_in(&self, maps: &str) -> Option<usize> {
        let mut saw_exe = false;
        let mut exe_pe = None;
        let windows = maps.to_ascii_lowercase().contains("/ntdll.dll");
        let neutral = |base| super::modules::is_neutral_dotnet(&self.memory, base, windows);
        for region in super::readable(maps).filter(|r| {
            r.name
                .trim_end_matches(" (deleted)")
                .to_ascii_lowercase()
                .ends_with(".exe")
        }) {
            if let Some(pe) = super::modules::inspect_pe(&self.memory, &region.span)
                && !pe.is_dll
                && !neutral(region.span.start)
            {
                saw_exe = true;
                if exe_pe.is_some_and(|prior| prior != pe.width) {
                    return elf_width(self.process.pid);
                }
                exe_pe = Some(pe.width);
            }
        }
        if saw_exe {
            return exe_pe;
        }
        let anon_widths = super::readable(maps)
            .filter(|r| {
                r.name.is_empty() || r.name.starts_with("/memfd:") || r.name.starts_with("memfd:")
            })
            .take(256)
            .filter_map(|r| {
                let pe = super::modules::inspect_pe(&self.memory, &r.span)?;
                (!pe.is_dll && !neutral(r.span.start)).then_some(pe.width)
            });
        choose_width(anon_widths, self.process.pid)
    }
    pub fn pointer_width(&self) -> Result<usize> {
        self.process.check()?;
        let width = self.pointer_width_in(&self.process.maps()?);
        self.process.check()?;
        width.context("Unknown target pointer width")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Table;
    use tempfile::tempfile;

    #[test]
    #[cfg(target_os = "linux")]
    fn watch_metadata_is_reused_and_expires() {
        let mut child = crate::scan::Launched::command("cat", &[]).unwrap();
        let mut session = child.attach().unwrap();
        let cached = session.watch_metadata().unwrap();
        assert!(Arc::ptr_eq(&cached, &session.watch_metadata().unwrap()));
        drop(cached);
        let slot = session.watch_maps.get_mut().unwrap().as_mut().unwrap();
        Arc::get_mut(slot).unwrap().loaded -= WATCH_MAP_TTL;
        let expired = slot.clone();
        assert!(!Arc::ptr_eq(&expired, &session.watch_metadata().unwrap()));
        child.stop().unwrap();
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn resolve_watch_fresh_bypasses_stale_watch_maps_cache() {
        let mut child = crate::scan::Launched::command("cat", &[]).unwrap();
        let session = child.attach().unwrap();
        let rw_start = session
            .readable_regions()
            .unwrap()
            .into_iter()
            .find(|r| r.permissions == "rw-p")
            .unwrap()
            .span
            .start;
        // Poison the read-only watch_maps cache with empty ranges and fresh timestamp.
        *session.watch_maps.lock().unwrap() = Some(Arc::new(WatchMaps {
            loaded: Instant::now(),
            maps: String::new(),
            ranges: Arc::from([]),
            modules: OnceLock::new(),
            width: OnceLock::new(),
        }));
        let plan = table(&format!("{rw_start:X}")).watch(0).unwrap();
        // Read-only observe uses the poisoned cache and fails with Missing.
        assert!(
            session
                .observe(&[&plan], &Default::default())
                .unwrap()
                .remove(0)
                .is_err()
        );
        // Fresh resolution for writes bypasses watch_maps and resolves cleanly.
        assert_eq!(
            session
                .resolve_watch_fresh(&plan, &Default::default())
                .unwrap(),
            rw_start
        );
        child.stop().unwrap();
    }

    #[test]
    fn conflicting_pe_widths_use_the_host_elf_class() {
        let pid = std::process::id();
        assert_eq!(
            choose_width([4, 8].into_iter(), pid),
            Some(size_of::<usize>())
        );
        assert_eq!(choose_width([4, 4].into_iter(), pid), Some(4));
    }

    #[test]
    #[ignore = "packaging/windows-check.sh supplies compiled PE32 and PE64 files"]
    fn compiled_pe_headers() {
        let path = std::path::PathBuf::from(std::env::var_os("SCORE_EXE").unwrap());
        for (file, width) in [("cs-score32.exe", 4), ("cs-score.exe", 8)] {
            let f = File::open(path.with_file_name(file)).unwrap();
            let info = super::super::modules::inspect_pe(&f, &(0..4096)).unwrap();
            assert_eq!(info.width, width);
            assert!(!info.is_dll);
            assert!(info.size >= 0x1000);
            assert_eq!(super::super::modules::inspect_pe(&f, &(0..64)), None);
        }
    }

    #[test]
    fn module_views_require_a_unique_loaded_base() {
        let f = tempfile().unwrap();
        let maps = "1000-2000 r--s 0 00:01 1 /tmp/unit.so (deleted)\n2000-3000 r-xp 1000 00:01 1 /tmp/unit.so (deleted)\n5000-6000 r--p 0 00:01 1 /tmp/unit.so";
        let resolved = |m: &str| {
            super::super::modules::to_base_map(&super::super::modules::discover_modules(&f, m))
        };
        assert_eq!(resolved(maps)["unit.so"], Some(0x1000));
        assert_eq!(
            resolved(&format!("{maps}\n6000-7000 r-xp 1000 00:01 1 /tmp/unit.so"))["unit.so"],
            None
        );
    }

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
        let mods = super::super::modules::to_base_map(&super::super::modules::discover_modules(
            memory, MAPS,
        ));
        Reader {
            memory,
            ranges: crate::scan::regions(MAPS).into(),
            modules: mods.into(),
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
            assert_eq!(
                reader.observe(&plan).unwrap().editable,
                if custom == "CK3 Percent (4 Bytes)" || ty == "Fixed point 32 (x1000)" {
                    "-123.5"
                } else {
                    "-1.235"
                },
                "editable {ty} {custom}"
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
        // Integer ShowAsHex watches keep hex in both value and editable.
        f.write_all_at(&40u32.to_le_bytes(), 0x1804).unwrap();
        let hex_u32 = Table::parse(
            r#"<CheatTable><CheatEntries><CheatEntry>
              <VariableType>4 Bytes</VariableType><ShowAsHex>1</ShowAsHex>
              <Address>1100</Address><Offsets><Offset>4</Offset></Offsets>
            </CheatEntry></CheatEntries></CheatTable>"#
                .into(),
        )
        .unwrap()
        .watch(0)
        .unwrap();
        let reading = reader.observe(&hex_u32).unwrap();
        assert_eq!(reading.value, "00000028");
        assert_eq!(reading.editable, "00000028");
    }
}
