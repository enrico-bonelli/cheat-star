//! Little-endian test data. Module paths are display strings only and are never opened.
use super::{DisplayMode, Kind, Modules, Watch, hex, location};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{collections::BTreeMap, fs::File, io::Read, path::Path};

const MAX_JSON: usize = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Image {
    pointer_size: usize,
    #[serde(default)]
    modules: Vec<Module>,
    segments: Vec<Segment>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Module {
    name: String,
    base: String,
    size: Option<String>,
    path: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Segment {
    address: String,
    bytes: String,
    #[serde(default)]
    protection: String,
    #[serde(rename = "type")]
    kind: Option<RegionKind>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum RegionKind {
    Private,
    Mapped,
    Image,
}

#[derive(Clone)]
pub(crate) struct ImageModule {
    pub name: String,
    pub base: u64,
    pub size: Option<u64>,
    pub path: Option<String>,
}

impl ImageModule {
    fn contains(&self, at: u64) -> bool {
        at == self.base
            || self
                .size
                .is_some_and(|size| at >= self.base && at - self.base < size)
    }
}

/// A sparse virtual address space. Adjacent spans are merged, holes are never zero-filled.
#[derive(Clone)]
pub struct MemoryImage {
    pub(crate) width: usize,
    pub(in crate::scan) modules: Modules,
    pub(crate) module_list: Vec<ImageModule>,
    segments: BTreeMap<u64, Vec<u8>>,
    // Keep source permissions separate so ordinary reads can still cross
    // adjacent segments with different attributes.
    pub(in crate::scan) regions: Vec<(std::ops::Range<u64>, u8, u32)>,
}

impl MemoryImage {
    pub fn open(path: &Path) -> Result<Self> {
        let mut bytes = vec![];
        File::open(path)?
            .take(MAX_JSON as u64 + 1)
            .read_to_end(&mut bytes)?;
        Self::parse(&bytes)
    }

    pub fn parse(json: &[u8]) -> Result<Self> {
        ensure!(json.len() <= MAX_JSON, "Memory image exceeds 8 MiB");
        let Image {
            pointer_size: width,
            modules: names,
            segments: records,
        } = serde_json::from_slice(json).context("Invalid memory image JSON")?;
        ensure!(matches!(width, 4 | 8), "Expected pointer_size 4 or 8");
        ensure!(
            names.len() <= 1024 && (1..=16384).contains(&records.len()),
            "Expected 1..16384 segments and at most 1024 modules"
        );
        let max = if width == 4 {
            u32::MAX as u64
        } else {
            i64::MAX as u64
        };
        let address = |text: &str| -> Result<u64> {
            let at = hex(text)?;
            ensure!((1..=max).contains(&at), "Address outside image range");
            Ok(at)
        };
        let mut modules = Modules::new();
        let mut module_list = Vec::with_capacity(names.len());
        for m in names {
            ensure!(
                !m.name.trim().is_empty() && m.name.len() <= 256 && !m.name.contains(['/', '"']),
                "Invalid module name"
            );
            let base = address(&m.base)?;
            let size = m.size.as_deref().map(address).transpose()?;
            if let Some(length) = size {
                ensure!(
                    length - 1 <= max - base,
                    "Module extends beyond image range"
                );
            }
            ensure!(
                modules
                    .insert(m.name.to_ascii_lowercase(), Some(base))
                    .is_none(),
                "Duplicate image module"
            );
            ensure!(
                m.path
                    .as_ref()
                    .is_none_or(|p| p.len() <= 4096 && !p.contains('\0')),
                "Invalid module path"
            );
            module_list.push(ImageModule {
                name: m.name,
                base,
                size,
                path: m.path,
            });
        }
        module_list.sort_by_key(|m| m.base);
        let mut spans = Vec::with_capacity(records.len());
        for record in records {
            let start = address(&record.address)?;
            let mut data = vec![];
            for word in record.bytes.split_ascii_whitespace() {
                ensure!(
                    word.len().is_multiple_of(2) && word.bytes().all(|c| c.is_ascii_hexdigit()),
                    "Expected hexadecimal byte pairs at {start:X}"
                );
                for i in (0..word.len()).step_by(2) {
                    data.push(u8::from_str_radix(&word[i..i + 2], 16)?);
                }
            }
            ensure!(
                !data.is_empty() && data.len() as u64 <= max - start + 1,
                "Invalid segment at {start:X}"
            );
            spans.push((
                start,
                data,
                crate::scan::offline::protection(&record.protection)?,
                match record.kind {
                    None => 0,
                    Some(RegionKind::Private) => 0x20000,
                    Some(RegionKind::Mapped) => 0x40000,
                    Some(RegionKind::Image) => 0x1000000,
                },
            ));
        }
        spans.sort_unstable_by_key(|s| s.0);
        let mut segments = BTreeMap::<u64, Vec<u8>>::new();
        let mut regions = Vec::with_capacity(spans.len());
        for (start, data, flags, kind) in spans {
            regions.push((start..start + data.len() as u64, flags, kind));
            if let Some(mut last) = segments.last_entry() {
                let end = last.key() + last.get().len() as u64;
                ensure!(end <= start, "Overlapping segments at {start:X}");
                if end == start {
                    last.get_mut().extend(data);
                    continue;
                }
            }
            segments.insert(start, data);
        }
        Ok(Self {
            width,
            modules,
            module_list,
            regions,
            segments,
        })
    }

    pub fn pointer_width(&self) -> usize {
        self.width
    }

    /// A sparse image cannot infer a module's size from the segments it stores.
    pub(crate) fn module_size(&self, name: &str) -> Option<u64> {
        let base = self
            .modules
            .get(&name.to_ascii_lowercase())
            .copied()
            .flatten()?;
        let start = self.module_list.partition_point(|m| m.base < base);
        self.module_list[start..]
            .iter()
            .take_while(|m| m.base == base)
            .find(|m| m.name.eq_ignore_ascii_case(name))?
            .size
    }

    pub fn modules(&self) -> Vec<crate::scan::Module> {
        self.module_list
            .iter()
            .map(|m| crate::scan::Module {
                name: m.name.clone(),
                base: m.base,
                size: m.size.unwrap_or(0),
                format: crate::scan::ModuleFormat::Mapped,
                pointer_width: Some(self.width),
            })
            .collect()
    }

    pub fn module(&self, name: &str) -> Result<crate::scan::Module> {
        let wanted = name.trim();
        self.modules()
            .into_iter()
            .find(|m| m.name.eq_ignore_ascii_case(wanted))
            .with_context(|| format!("Unknown module ‘{wanted}’"))
    }

    pub(crate) fn module_at(&self, at: u64) -> Option<&ImageModule> {
        let end = self.module_list.partition_point(|m| m.base <= at);
        self.module_list[..end]
            .iter()
            .rev()
            .find(|m| m.contains(at))
    }

    // Ordinary reads coalesce adjacent spans. Region queries preserve their
    // individual attributes and keep the original exclusive upper bound.
    pub(crate) fn region_at(&self, at: u64) -> Option<(u64, u64, u32, u32)> {
        let index = self
            .regions
            .partition_point(|(range, _, _)| range.end <= at);
        let (span, flags, kind) = self.regions.get(index)?;
        if !span.contains(&at) {
            return None;
        }
        Some((
            span.start,
            span.end - span.start,
            crate::scan::protect_from_flags(*flags),
            *kind,
        ))
    }

    pub(crate) fn available(&self, at: u64) -> Option<&[u8]> {
        let (&start, data) = self.segments.range(..=at).next_back()?;
        data.get(usize::try_from(at - start).ok()?..)
            .filter(|s| !s.is_empty())
    }

    /// Return the maximal contiguous byte tail of length `<= max_len` ending
    /// immediately before `at` (covering `[at - tail.len() .. at)`).
    pub(crate) fn bytes_before(&self, at: u64, max_len: usize) -> Option<&[u8]> {
        if at == 0 || max_len == 0 {
            return None;
        }
        let (&start, data) = self.segments.range(..at).next_back()?;
        let end_off = usize::try_from(at - start).ok()?;
        if end_off == 0 || end_off > data.len() {
            return None;
        }
        let begin_off = end_off.saturating_sub(max_len);
        Some(&data[begin_off..end_off])
    }

    pub(crate) fn bytes(&self, at: u64, size: usize) -> Option<&[u8]> {
        self.available(at)?.get(..size)
    }

    pub(crate) fn validate_replace_len(len: usize) -> Result<()> {
        ensure!((1..=4096).contains(&len), "Expected 1..4096 bytes");
        Ok(())
    }

    /// Update an existing contiguous span of a private image in one operation.
    pub(crate) fn replace(&mut self, at: u64, bytes: &[u8]) -> Result<()> {
        Self::validate_replace_len(bytes.len())?;
        let target = self
            .segments
            .range_mut(..=at)
            .next_back()
            .and_then(|(&start, data)| data.get_mut(usize::try_from(at - start).ok()?..))
            .and_then(|tail| tail.get_mut(..bytes.len()))
            .with_context(|| format!("Missing image bytes at {at:X}"))?;
        target.copy_from_slice(bytes);
        Ok(())
    }

    pub(super) fn read(&self, at: u64, buffer: &mut [u8]) -> Result<()> {
        buffer.copy_from_slice(
            self.bytes(at, buffer.len())
                .with_context(|| format!("Missing image bytes at {at:X}"))?,
        );
        Ok(())
    }

    /// Return the display text and, when needed, a separate decimal input for
    /// NumericalValue. Both are derived from the same read, before Lua callbacks.
    pub(crate) fn value(
        &self,
        watch: &Watch,
        symbols: &BTreeMap<String, u64>,
    ) -> Result<(String, Option<String>)> {
        let at = location(
            &watch.base,
            &watch.steps,
            symbols,
            Some(&self.modules),
            Some(self.width),
            |at, buf| self.read(at, buf),
        )?;
        let data = self
            .bytes(at, watch.bytes)
            .with_context(|| format!("Missing image bytes at {at:X}"))?;
        let kind = watch.kind;
        let mode = watch.display;
        let mut value = kind.format_as(data, mode);
        if kind.text()
            && let Some(end) = value.find('\0')
        {
            value.truncate(end);
        }
        // Preserve all 64 bits with Lua's signed integer representation.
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

#[cfg(test)]
impl MemoryImage {
    pub(in crate::scan) fn captured(
        span: std::ops::Range<u64>,
        bytes: Vec<u8>,
        flags: u8,
        kind: u32,
    ) -> Self {
        Self {
            width: size_of::<usize>(),
            modules: Default::default(),
            module_list: vec![],
            segments: BTreeMap::from([(span.start, bytes)]),
            regions: vec![(span, flags, kind)],
        }
    }
}
