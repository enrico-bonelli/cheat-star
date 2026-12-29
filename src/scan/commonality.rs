//! Commonality scanner for "Find out what addresses this instruction accesses".
//!
//! Compares two groups of captured instruction hits (e.g. Group 1 = player,
//! Group 2 = enemies) across both CPU registers and pointed-to structures to
//! isolate constant or disjoint fields suitable for shared-code filtering
//! (`cmp [reg+off], val`).

use super::{AccessedAddressEntry, Session, WatchRegisters};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::ops::Range;

pub const DEFAULT_SCAN_SIZE: usize = 0x400;
pub const MAX_SCAN_SIZE: usize = 0x4000;
pub const DEFAULT_SUB_SIZE: usize = 0x100;
pub const MAX_SUB_SIZE: usize = 0x400;
pub const DEFAULT_MAX_RESULTS: usize = 512;
const MAX_POINTERS_PER_ENTITY: usize = 64;

/// How cleanly a register or memory offset separates Group 1 from Group 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeparationKind {
    /// Every item in Group 1 shares value V1, every item in Group 2 shares V2, and V1 != V2.
    BothConstant,
    /// Every item in Group 1 shares V1, and no item in Group 2 equals V1.
    Group1Constant,
    /// Every item in Group 2 shares V2, and no item in Group 1 equals V2.
    Group2Constant,
    /// Group 1 and Group 2 share no values in common.
    Disjoint,
}

impl SeparationKind {
    pub fn rank(self) -> u8 {
        match self {
            Self::BothConstant => 0,
            Self::Group1Constant => 1,
            Self::Group2Constant => 2,
            Self::Disjoint => 3,
        }
    }
}

/// Interpreted width/type of a structure offset match.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompareKind {
    Byte,
    Word,
    Dword,
    Qword,
    Float,
    Pointer,
}

impl CompareKind {
    pub fn size(self, pointer_width: usize) -> usize {
        match self {
            Self::Byte => 1,
            Self::Word => 2,
            Self::Dword | Self::Float => 4,
            Self::Qword => 8,
            Self::Pointer => pointer_width.clamp(4, 8),
        }
    }

    pub fn asm_size_prefix(self, pointer_width: usize) -> &'static str {
        match self {
            Self::Byte => "byte ptr",
            Self::Word => "word ptr",
            Self::Dword | Self::Float => "dword ptr",
            Self::Qword => "qword ptr",
            Self::Pointer => {
                if pointer_width == 4 {
                    "dword ptr"
                } else {
                    "qword ptr"
                }
            }
        }
    }
}

/// Summary of one register (or `Base`) across Group 1 and Group 2 hits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterCommonality {
    pub name: String,
    pub separation: Option<SeparationKind>,
    pub all_readable_pointers: bool,
    pub group1_values: Vec<u64>,
    pub group2_values: Vec<u64>,
}

/// Configuration for [`scan_struct_commonalities`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommonalityOptions {
    #[serde(default)]
    pub start_offset: i64,
    #[serde(default = "default_scan_size")]
    pub size: usize,
    #[serde(default)]
    pub follow_pointers: bool,
    #[serde(default = "default_sub_size")]
    pub sub_size: usize,
    #[serde(default)]
    pub include_disjoint: bool,
    #[serde(default = "default_max_results")]
    pub max_results: usize,
}

const fn default_scan_size() -> usize {
    DEFAULT_SCAN_SIZE
}

const fn default_sub_size() -> usize {
    DEFAULT_SUB_SIZE
}

const fn default_max_results() -> usize {
    DEFAULT_MAX_RESULTS
}

impl Default for CommonalityOptions {
    fn default() -> Self {
        Self {
            start_offset: 0,
            size: DEFAULT_SCAN_SIZE,
            follow_pointers: false,
            sub_size: DEFAULT_SUB_SIZE,
            include_disjoint: false,
            max_results: DEFAULT_MAX_RESULTS,
        }
    }
}

/// One field offset (or 2-level pointer chain) that cleanly separates Group 1 and Group 2.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OffsetCommonality {
    /// Offset chain from the chosen base register (`[off]` for depth 1, `[ptr_off, field_off]` for depth 2).
    pub offsets: Vec<i64>,
    pub kind: CompareKind,
    pub separation: SeparationKind,
    pub group1_values: Vec<u64>,
    pub group2_values: Vec<u64>,
    pub group1_display: String,
    pub group2_display: String,
    /// Optional Auto Assembler `cmp` snippet when directly expressible.
    pub cmp_hint: Option<String>,
}

/// Complete commonality scan report for a chosen pointer source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommonalityReport {
    pub source_name: String,
    pub pointer_width: usize,
    pub group1_count: usize,
    pub group2_count: usize,
    pub start_offset: i64,
    pub size: usize,
    /// Bytes readable in every structure, hence actually compared.
    pub compared_size: usize,
    /// The structure that limits `compared_size` when it is below `size`.
    pub shortest: Option<u64>,
    /// Structures left out because no byte was readable.
    pub group1_skipped: usize,
    pub group2_skipped: usize,
    pub follow_pointers: bool,
    pub truncated: bool,
    pub matches: Vec<OffsetCommonality>,
}

/// Classify whether `g1` and `g2` are separated and how strongly.
pub fn classify_separation(g1: &[u64], g2: &[u64]) -> Option<SeparationKind> {
    if g1.is_empty() || g2.is_empty() {
        return None;
    }
    let g1_const = g1.iter().all(|&v| v == g1[0]);
    let g2_const = g2.iter().all(|&v| v == g2[0]);
    if g1_const && g2_const {
        return (g1[0] != g2[0]).then_some(SeparationKind::BothConstant);
    }
    if g1_const && !g2.contains(&g1[0]) {
        return Some(SeparationKind::Group1Constant);
    }
    if g2_const && !g1.contains(&g2[0]) {
        return Some(SeparationKind::Group2Constant);
    }
    if g1.iter().all(|v| !g2.contains(v)) {
        return Some(SeparationKind::Disjoint);
    }
    None
}

fn is_readable_addr(addr: u64, readable: &[Range<u64>]) -> bool {
    if addr < 0x10000 {
        return false;
    }
    let idx = readable.partition_point(|r| r.end <= addr);
    readable
        .get(idx)
        .is_some_and(|r| r.start <= addr && addr < r.end)
}

fn reg_value(r: &WatchRegisters, idx: usize, mask: u64) -> u64 {
    let raw = match idx {
        0 => r.rax,
        1 => r.rbx,
        2 => r.rcx,
        3 => r.rdx,
        4 => r.rsi,
        5 => r.rdi,
        6 => r.rbp,
        7 => r.rsp,
        8 => r.r8,
        9 => r.r9,
        10 => r.r10,
        11 => r.r11,
        12 => r.r12,
        13 => r.r13,
        14 => r.r14,
        15 => r.r15,
        _ => 0,
    };
    raw & mask
}

const REG_NAMES_64: [&str; 16] = [
    "RAX", "RBX", "RCX", "RDX", "RSI", "RDI", "RBP", "RSP", "R8", "R9", "R10", "R11", "R12", "R13",
    "R14", "R15",
];
const REG_NAMES_32: [&str; 8] = ["EAX", "EBX", "ECX", "EDX", "ESI", "EDI", "EBP", "ESP"];

/// Compare `Base` (or accessed address) and all GPRs between Group 1 and Group 2 hits.
pub fn analyze_registers(
    group1: &[AccessedAddressEntry],
    group2: &[AccessedAddressEntry],
    bitness: u32,
    readable: &[Range<u64>],
) -> Vec<RegisterCommonality> {
    if group1.is_empty() || group2.is_empty() {
        return Vec::new();
    }
    let is_32 = bitness == 32;
    let mask = if is_32 { 0xFFFF_FFFF } else { u64::MAX };
    let mut out = Vec::new();

    // 1. Base pointer (falling back to effective address when base is absent).
    let g1_base: Vec<u64> = group1
        .iter()
        .map(|e| e.base.unwrap_or(e.address) & mask)
        .collect();
    let g2_base: Vec<u64> = group2
        .iter()
        .map(|e| e.base.unwrap_or(e.address) & mask)
        .collect();
    let base_sep = classify_separation(&g1_base, &g2_base);
    let base_ptrs = g1_base
        .iter()
        .chain(&g2_base)
        .all(|&a| is_readable_addr(a, readable));
    out.push(RegisterCommonality {
        name: "Base".into(),
        separation: base_sep,
        all_readable_pointers: base_ptrs,
        group1_values: g1_base,
        group2_values: g2_base,
    });

    // 2. Effective accessed address (if any entry has a distinct base != address).
    let has_distinct_base = group1
        .iter()
        .chain(group2)
        .any(|e| e.base.is_some_and(|b| b != e.address));
    if has_distinct_base {
        let g1_addr: Vec<u64> = group1.iter().map(|e| e.address & mask).collect();
        let g2_addr: Vec<u64> = group2.iter().map(|e| e.address & mask).collect();
        let addr_sep = classify_separation(&g1_addr, &g2_addr);
        let addr_ptrs = g1_addr
            .iter()
            .chain(&g2_addr)
            .all(|&a| is_readable_addr(a, readable));
        out.push(RegisterCommonality {
            name: "Address".into(),
            separation: addr_sep,
            all_readable_pointers: addr_ptrs,
            group1_values: g1_addr,
            group2_values: g2_addr,
        });
    }

    // 3. General-purpose registers.
    let names: &[&str] = if is_32 { &REG_NAMES_32 } else { &REG_NAMES_64 };
    for (idx, &name) in names.iter().enumerate() {
        let g1_vals: Vec<u64> = group1
            .iter()
            .map(|e| reg_value(&e.registers, idx, mask))
            .collect();
        let g2_vals: Vec<u64> = group2
            .iter()
            .map(|e| reg_value(&e.registers, idx, mask))
            .collect();
        let sep = classify_separation(&g1_vals, &g2_vals);
        let all_ptrs = g1_vals
            .iter()
            .chain(&g2_vals)
            .all(|&a| is_readable_addr(a, readable));
        if sep.is_some() || all_ptrs {
            out.push(RegisterCommonality {
                name: name.into(),
                separation: sep,
                all_readable_pointers: all_ptrs,
                group1_values: g1_vals,
                group2_values: g2_vals,
            });
        }
    }

    // Keep Base first, then rank by strongest direct separation, then readable pointers.
    out.sort_by(|a, b| {
        let a_base = a.name == "Base";
        let b_base = b.name == "Base";
        b_base
            .cmp(&a_base)
            .then_with(|| {
                let ra = a.separation.map_or(10, SeparationKind::rank);
                let rb = b.separation.map_or(10, SeparationKind::rank);
                ra.cmp(&rb)
            })
            .then_with(|| b.all_readable_pointers.cmp(&a.all_readable_pointers))
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

fn looks_like_float(bits: u32) -> bool {
    let abs_bits = bits & 0x7FFF_FFFF;
    if !(0x38D1_B717..=0x4B18_9680).contains(&abs_bits) {
        return false;
    }
    let v = f32::from_bits(bits);
    v.is_finite() && v.abs() >= 1e-4 && v.abs() <= 1e7
}

fn format_single_value(val: u64, kind: CompareKind) -> String {
    match kind {
        CompareKind::Byte => format!("{val} (0x{val:02X})"),
        CompareKind::Word => format!("{val} (0x{val:04X})"),
        CompareKind::Dword => {
            let signed = val as u32 as i32;
            if signed < 0 {
                format!("{signed} (0x{:08X})", val as u32)
            } else {
                format!("{} (0x{:X})", val as u32, val as u32)
            }
        }
        CompareKind::Qword => format!("0x{val:X}"),
        CompareKind::Pointer => format!("{val:016X}"),
        CompareKind::Float => {
            let v = f32::from_bits(val as u32);
            if v.is_finite() {
                format!("{v:.4}")
                    .trim_end_matches('0')
                    .trim_end_matches('.')
                    .to_owned()
            } else {
                format!("{v}")
            }
        }
    }
}

fn format_group_values(vals: &[u64], kind: CompareKind) -> String {
    if vals.is_empty() {
        return "—".into();
    }
    if vals.iter().all(|&v| v == vals[0]) {
        return format_single_value(vals[0], kind);
    }
    let mut unique = Vec::new();
    for &v in vals {
        if !unique.contains(&v) {
            unique.push(v);
            if unique.len() >= 3 {
                break;
            }
        }
    }
    let joined = unique
        .iter()
        .map(|&v| format_single_value(v, kind))
        .collect::<Vec<_>>()
        .join(", ");
    if vals.iter().any(|v| !unique.contains(v)) {
        format!("{joined}, …")
    } else {
        joined
    }
}

fn format_offset_expr(reg: &str, offset: i64) -> String {
    let reg_lc = reg.to_ascii_lowercase();
    if offset == 0 {
        format!("[{reg_lc}]")
    } else if offset > 0 {
        format!("[{reg_lc}+{offset:X}]")
    } else {
        format!("[{reg_lc}-{:X}]", offset.unsigned_abs())
    }
}

fn build_cmp_hint(
    source_name: &str,
    offsets: &[i64],
    kind: CompareKind,
    separation: SeparationKind,
    g1: &[u64],
    g2: &[u64],
    pointer_width: usize,
) -> Option<String> {
    // Only emit a direct single-instruction `cmp` for 1-level GPR expressions with an immediate <= u32.
    if offsets.len() != 1 || matches!(source_name, "Base" | "Address") {
        return None;
    }
    let imm = match separation {
        SeparationKind::BothConstant | SeparationKind::Group1Constant => g1.first().copied()?,
        SeparationKind::Group2Constant => g2.first().copied()?,
        SeparationKind::Disjoint => return None,
    };
    // A 64-bit `cmp` sign-extends its 32-bit immediate.
    if kind.size(pointer_width) == 8 && imm > i32::MAX as u64 {
        return None;
    }
    let prefix = kind.asm_size_prefix(pointer_width);
    let expr = format_offset_expr(source_name, offsets[0]);
    if kind == CompareKind::Float {
        return Some(format!(
            "cmp {prefix} {expr}, {:08X} // {}",
            imm as u32,
            format_single_value(imm, kind)
        ));
    }
    Some(format!("cmp {prefix} {expr}, {imm:X}"))
}

fn read_u(buf: &[u8], off: usize, size: usize) -> Option<u64> {
    let slice = buf.get(off..off + size)?;
    Some(match size {
        1 => u64::from(slice[0]),
        2 => u64::from(u16::from_le_bytes(slice.try_into().unwrap())),
        4 => u64::from(u32::from_le_bytes(slice.try_into().unwrap())),
        8 => u64::from_le_bytes(slice.try_into().unwrap()),
        _ => return None,
    })
}

struct ScanCtx<'a> {
    source_name: &'a str,
    pointer_width: usize,
    readable: &'a [Range<u64>],
    include_disjoint: bool,
    max_results: usize,
    matches: Vec<OffsetCommonality>,
    /// Matches kept for each [`SeparationKind::rank`]. Every rank has its own
    /// limit, so weak matches at low offsets cannot push out better ones.
    kept: [usize; 4],
    truncated: bool,
}

impl ScanCtx<'_> {
    fn allow(&self, sep: SeparationKind) -> bool {
        self.include_disjoint || sep != SeparationKind::Disjoint
    }

    fn emit(
        &mut self,
        offsets: Vec<i64>,
        kind: CompareKind,
        sep: SeparationKind,
        g1: Vec<u64>,
        g2: Vec<u64>,
    ) {
        let kept = &mut self.kept[usize::from(sep.rank())];
        if *kept >= self.max_results {
            self.truncated = true;
            return;
        }
        *kept += 1;
        let group1_display = format_group_values(&g1, kind);
        let group2_display = format_group_values(&g2, kind);
        let cmp_hint = build_cmp_hint(
            self.source_name,
            &offsets,
            kind,
            sep,
            &g1,
            &g2,
            self.pointer_width,
        );
        self.matches.push(OffsetCommonality {
            offsets,
            kind,
            separation: sep,
            group1_values: g1,
            group2_values: g2,
            group1_display,
            group2_display,
            cmp_hint,
        });
    }

    fn offsets_for(prefix_offsets: &[i64], start_offset: i64, off: usize) -> Vec<i64> {
        let mut offsets = Vec::with_capacity(prefix_offsets.len() + 1);
        offsets.extend_from_slice(prefix_offsets);
        offsets.push(start_offset.wrapping_add(off as i64));
        offsets
    }

    fn scan_buffers(
        &mut self,
        prefix_offsets: &[i64],
        start_offset: i64,
        g1_bufs: &[Vec<u8>],
        g2_bufs: &[Vec<u8>],
    ) {
        let min_len = g1_bufs
            .iter()
            .chain(g2_bufs)
            .map(Vec::len)
            .min()
            .unwrap_or(0);
        if min_len == 0 {
            return;
        }

        let mut covered_qword_slots = vec![false; min_len];

        // Pass 1: 64-bit pointer / Qword checks at 8-byte aligned offsets (on 64-bit targets).
        if self.pointer_width == 8 {
            let mut off = 0usize;
            while off + 8 <= min_len {
                let g1: Vec<u64> = g1_bufs.iter().filter_map(|b| read_u(b, off, 8)).collect();
                let g2: Vec<u64> = g2_bufs.iter().filter_map(|b| read_u(b, off, 8)).collect();
                if g1.len() == g1_bufs.len()
                    && g2.len() == g2_bufs.len()
                    && let Some(sep) = classify_separation(&g1, &g2)
                    && self.allow(sep)
                {
                    let all_ptrs = g1
                        .iter()
                        .chain(&g2)
                        .all(|&a| is_readable_addr(a, self.readable));
                    if all_ptrs {
                        self.emit(
                            Self::offsets_for(prefix_offsets, start_offset, off),
                            CompareKind::Pointer,
                            sep,
                            g1,
                            g2,
                        );
                        for slot in &mut covered_qword_slots[off..off + 8] {
                            *slot = true;
                        }
                    } else {
                        // Emit a non-pointer Qword only when BOTH halves vary across groups;
                        // if either 32-bit half is uniform, or separates them better than the
                        // whole, Pass 2 reports the exact 4-byte field.
                        let first_lo = g1[0] as u32;
                        let first_hi = (g1[0] >> 32) as u32;
                        let lo_varies = g1.iter().chain(&g2).any(|&v| (v as u32) != first_lo);
                        let hi_varies = g1
                            .iter()
                            .chain(&g2)
                            .any(|&v| ((v >> 32) as u32) != first_hi);
                        let better_half = [0, 32].into_iter().any(|shift| {
                            let half = |values: &[u64]| -> Vec<u64> {
                                values.iter().map(|v| (v >> shift) & 0xFFFF_FFFF).collect()
                            };
                            classify_separation(&half(&g1), &half(&g2))
                                .is_some_and(|s| s.rank() < sep.rank())
                        });
                        if lo_varies && hi_varies && !better_half && sep != SeparationKind::Disjoint
                        {
                            self.emit(
                                Self::offsets_for(prefix_offsets, start_offset, off),
                                CompareKind::Qword,
                                sep,
                                g1,
                                g2,
                            );
                            for slot in &mut covered_qword_slots[off..off + 8] {
                                *slot = true;
                            }
                        }
                    }
                }
                off += 8;
            }
        }

        // Pass 2: 4-byte aligned Dword / Float / 32-bit Pointer, plus refined 1-byte flags
        // when the enclosing 4-byte word does NOT separate cleanly (or has weaker separation).
        let mut off = 0usize;
        while off + 4 <= min_len {
            if covered_qword_slots[off] {
                off += 4;
                continue;
            }
            let g1_dw: Vec<u64> = g1_bufs.iter().filter_map(|b| read_u(b, off, 4)).collect();
            let g2_dw: Vec<u64> = g2_bufs.iter().filter_map(|b| read_u(b, off, 4)).collect();

            let mut dw_sep: Option<SeparationKind> = None;
            if g1_dw.len() == g1_bufs.len()
                && g2_dw.len() == g2_bufs.len()
                && let Some(sep) = classify_separation(&g1_dw, &g2_dw)
            {
                dw_sep = Some(sep);
                if self.allow(sep) {
                    let kind = if self.pointer_width == 4
                        && g1_dw
                            .iter()
                            .chain(&g2_dw)
                            .all(|&a| is_readable_addr(a, self.readable))
                    {
                        CompareKind::Pointer
                    } else if g1_dw
                        .iter()
                        .chain(&g2_dw)
                        .all(|&v| v == 0 || looks_like_float(v as u32))
                        && g1_dw
                            .iter()
                            .chain(&g2_dw)
                            .any(|&v| looks_like_float(v as u32))
                    {
                        CompareKind::Float
                    } else {
                        CompareKind::Dword
                    };
                    self.emit(
                        Self::offsets_for(prefix_offsets, start_offset, off),
                        kind,
                        sep,
                        g1_dw,
                        g2_dw,
                    );
                }
            }

            let dw_rank = dw_sep.map_or(u8::MAX, SeparationKind::rank);
            for delta in 0..4usize {
                let b_off = off + delta;
                let g1_b: Vec<u64> = g1_bufs.iter().filter_map(|b| read_u(b, b_off, 1)).collect();
                let g2_b: Vec<u64> = g2_bufs.iter().filter_map(|b| read_u(b, b_off, 1)).collect();
                if g1_b.len() == g1_bufs.len()
                    && g2_b.len() == g2_bufs.len()
                    && let Some(b_sep) = classify_separation(&g1_b, &g2_b)
                    && b_sep.rank() < dw_rank
                    && self.allow(b_sep)
                {
                    self.emit(
                        Self::offsets_for(prefix_offsets, start_offset, b_off),
                        CompareKind::Byte,
                        b_sep,
                        g1_b,
                        g2_b,
                    );
                }
            }
            off += 4;
        }

        // Trailing 1..3 bytes if `min_len` is not a multiple of 4.
        while off < min_len {
            let g1_b: Vec<u64> = g1_bufs.iter().filter_map(|b| read_u(b, off, 1)).collect();
            let g2_b: Vec<u64> = g2_bufs.iter().filter_map(|b| read_u(b, off, 1)).collect();
            if g1_b.len() == g1_bufs.len()
                && g2_b.len() == g2_bufs.len()
                && let Some(b_sep) = classify_separation(&g1_b, &g2_b)
                && self.allow(b_sep)
            {
                self.emit(
                    Self::offsets_for(prefix_offsets, start_offset, off),
                    CompareKind::Byte,
                    b_sep,
                    g1_b,
                    g2_b,
                );
            }
            off += 1;
        }
    }
}

/// Core memory-agnostic commonality scan over arbitrary reader closure (used by
/// both live `Session` and offline unit tests).
pub(crate) fn scan_with_reader(
    source_name: &str,
    group1_bases: &[u64],
    group2_bases: &[u64],
    pointer_width: usize,
    readable: &[Range<u64>],
    options: CommonalityOptions,
    mut read_block: impl FnMut(u64, usize) -> Option<Vec<u8>>,
) -> Result<CommonalityReport> {
    ensure!(
        !group1_bases.is_empty() && !group2_bases.is_empty(),
        "Commonality scan requires at least one address in both Group 1 and Group 2"
    );
    let pw = pointer_width.clamp(4, 8);
    let size = options.size.clamp(4, MAX_SCAN_SIZE);
    let sub_size = options.sub_size.clamp(4, MAX_SUB_SIZE);
    let max_results = options.max_results.clamp(1, 4096);

    let read_group = |bases: &[u64], read_fn: &mut dyn FnMut(u64, usize) -> Option<Vec<u8>>| {
        bases
            .iter()
            .filter_map(|&b| {
                let addr = b.checked_add_signed(options.start_offset)?;
                if addr == 0 {
                    return None;
                }
                Some((addr, read_fn(addr, size).filter(|b| !b.is_empty())?))
            })
            .collect::<Vec<_>>()
    };

    let g1_bufs = read_group(group1_bases, &mut read_block);
    let g2_bufs = read_group(group2_bases, &mut read_block);
    ensure!(
        !g1_bufs.is_empty() && !g2_bufs.is_empty(),
        "No readable structure in one of the two groups"
    );
    let (compared_size, shortest) = g1_bufs
        .iter()
        .chain(&g2_bufs)
        .map(|(addr, bytes)| (bytes.len(), *addr))
        .min_by_key(|(len, _)| *len)
        .map_or((0, None), |(len, addr)| (len, (len < size).then_some(addr)));
    let bytes_only = |group: Vec<(u64, Vec<u8>)>| group.into_iter().map(|(_, b)| b).collect();
    let g1_bufs: Vec<Vec<u8>> = bytes_only(g1_bufs);
    let g2_bufs: Vec<Vec<u8>> = bytes_only(g2_bufs);

    let mut ctx = ScanCtx {
        source_name,
        pointer_width: pw,
        readable,
        include_disjoint: options.include_disjoint,
        max_results,
        matches: Vec::new(),
        kept: [0; 4],
        truncated: false,
    };
    ctx.scan_buffers(&[], options.start_offset, &g1_bufs, &g2_bufs);

    // Optional depth-2 pointer chase: for every pointer-aligned offset where ALL
    // entries in G1 and G2 hold readable pointers (and they are not all identical
    // to a single shared object), read sub-structures and compare their fields!
    if options.follow_pointers {
        let mut chased = 0usize;
        let mut off = 0usize;
        while off + pw <= compared_size {
            let g1_ptrs: Vec<u64> = g1_bufs.iter().filter_map(|b| read_u(b, off, pw)).collect();
            let g2_ptrs: Vec<u64> = g2_bufs.iter().filter_map(|b| read_u(b, off, pw)).collect();
            if g1_ptrs.len() == g1_bufs.len()
                && g2_ptrs.len() == g2_bufs.len()
                && g1_ptrs
                    .iter()
                    .chain(&g2_ptrs)
                    .all(|&p| is_readable_addr(p, readable))
            {
                let first = g1_ptrs[0];
                let all_same = g1_ptrs.iter().chain(&g2_ptrs).all(|&p| p == first);
                if !all_same {
                    if chased == MAX_POINTERS_PER_ENTITY {
                        ctx.truncated = true;
                        break;
                    }
                    chased += 1;
                    let sub_g1: Vec<Vec<u8>> = g1_ptrs
                        .iter()
                        .filter_map(|&p| read_block(p, sub_size))
                        .collect();
                    let sub_g2: Vec<Vec<u8>> = g2_ptrs
                        .iter()
                        .filter_map(|&p| read_block(p, sub_size))
                        .collect();
                    if sub_g1.len() == g1_ptrs.len() && sub_g2.len() == g2_ptrs.len() {
                        let ptr_off = options.start_offset.wrapping_add(off as i64);
                        ctx.scan_buffers(&[ptr_off], 0, &sub_g1, &sub_g2);
                    }
                }
            }
            off += pw;
        }
    }

    ctx.matches.sort_by(|a, b| {
        a.separation
            .rank()
            .cmp(&b.separation.rank())
            .then_with(|| a.offsets.len().cmp(&b.offsets.len()))
            .then_with(|| a.offsets.cmp(&b.offsets))
    });
    if ctx.matches.len() > max_results {
        ctx.matches.truncate(max_results);
        ctx.truncated = true;
    }

    Ok(CommonalityReport {
        source_name: source_name.to_owned(),
        pointer_width: pw,
        group1_count: g1_bufs.len(),
        group2_count: g2_bufs.len(),
        start_offset: options.start_offset,
        size,
        compared_size,
        shortest,
        group1_skipped: group1_bases.len() - g1_bufs.len(),
        group2_skipped: group2_bases.len() - g2_bufs.len(),
        follow_pointers: options.follow_pointers,
        truncated: ctx.truncated,
        matches: ctx.matches,
    })
}

impl Session {
    /// Scan memory structures pointed to by `group1_bases` vs `group2_bases`
    /// and return field offsets (and optional 2-level pointer chains) that
    /// cleanly separate Group 1 from Group 2.
    pub fn scan_commonalities(
        &self,
        source_name: &str,
        group1_bases: &[u64],
        group2_bases: &[u64],
        options: CommonalityOptions,
    ) -> Result<CommonalityReport> {
        self.process.check()?;
        let pw = self.pointer_width().unwrap_or(8).clamp(4, 8);
        let readable: Vec<Range<u64>> = self
            .readable_regions()
            .unwrap_or_default()
            .into_iter()
            .map(|r| r.span)
            .collect();
        scan_with_reader(
            source_name,
            group1_bases,
            group2_bases,
            pw,
            &readable,
            options,
            |addr, len| self.read_available(addr, len).ok().flatten(),
        )
    }

    /// Analyze registers and base pointers across Group 1 vs Group 2 captured
    /// instruction hits against this live session's readable memory map.
    pub fn analyze_register_commonalities(
        &self,
        group1: &[AccessedAddressEntry],
        group2: &[AccessedAddressEntry],
    ) -> Result<Vec<RegisterCommonality>> {
        self.process.check()?;
        let bitness = self.pointer_width().map(|w| (w * 8) as u32).unwrap_or(64);
        let readable: Vec<Range<u64>> = self
            .readable_regions()
            .unwrap_or_default()
            .into_iter()
            .map(|r| r.span)
            .collect();
        Ok(analyze_registers(group1, group2, bitness, &readable))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn classify_separation_handles_all_cases() {
        assert_eq!(
            classify_separation(&[1, 1], &[2, 2]),
            Some(SeparationKind::BothConstant)
        );
        assert_eq!(
            classify_separation(&[1, 1], &[0, 2, 3]),
            Some(SeparationKind::Group1Constant)
        );
        assert_eq!(
            classify_separation(&[1, 2], &[0, 0]),
            Some(SeparationKind::Group2Constant)
        );
        assert_eq!(
            classify_separation(&[1, 2], &[3, 4]),
            Some(SeparationKind::Disjoint)
        );
        // Overlapping values -> None.
        assert_eq!(classify_separation(&[1, 2], &[2, 3]), None);
        assert_eq!(classify_separation(&[5, 5], &[5, 5]), None);
        assert_eq!(classify_separation(&[], &[1]), None);
    }

    #[test]
    fn weak_matches_do_not_hide_the_best_one_or_stop_the_pointers() {
        // Every dword is constant in group 1 only, but the flag at the end is
        // constant in both.
        let build = |group: u8, noise: u8| {
            let mut bytes: Vec<u8> = (0..MAX_SCAN_SIZE)
                .map(|i| match (i % 4, group) {
                    (0, 1) => 9,
                    (0, _) => 20 + noise,
                    _ => 0,
                })
                .collect();
            bytes[0x3F00] = group;
            bytes[0x3F08..0x3F10].copy_from_slice(&(0x9_0000 + u64::from(noise)).to_le_bytes());
            bytes
        };
        let options = CommonalityOptions {
            size: MAX_SCAN_SIZE,
            follow_pointers: true,
            ..Default::default()
        };
        let mut followed = 0;
        let report = scan_with_reader(
            "RCX",
            &[0x1_0000, 0x2_0000],
            &[0x3_0000, 0x4_0000],
            8,
            std::slice::from_ref(&(0x9_0000..0xA_0000)),
            options,
            |addr, len| {
                if addr >= 0x9_0000 {
                    followed += 1;
                    return Some(vec![0; len]);
                }
                let group = if addr < 0x3_0000 { 1 } else { 2 };
                Some(build(group, (addr >> 16) as u8)[..len].to_vec())
            },
        )
        .unwrap();
        assert!(report.truncated);
        assert_eq!(report.matches.len(), DEFAULT_MAX_RESULTS);
        assert_eq!(report.matches[0].offsets, [0x3F00]);
        assert_eq!(report.matches[0].separation, SeparationKind::BothConstant);
        assert_eq!(followed, 4);
    }

    #[test]
    fn partly_readable_structures_are_reported() {
        let report = scan_with_reader(
            "RCX",
            &[0x1_0000, 0x2_0000],
            &[0x3_0000, 0x4_0000],
            8,
            &[],
            Default::default(),
            |addr, len| match addr {
                0x1_0000 => Some(vec![1; len]),
                0x2_0000 => None,
                0x3_0000 => Some(vec![2; len]),
                _ => Some(vec![2; 8]),
            },
        )
        .unwrap();
        assert_eq!((report.group1_count, report.group1_skipped), (1, 1));
        assert_eq!((report.group2_count, report.group2_skipped), (2, 0));
        assert_eq!((report.size, report.compared_size), (0x400, 8));
        assert_eq!(report.shortest, Some(0x4_0000));
    }

    #[test]
    fn suggested_cmp_always_assembles() {
        for value in [1, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF, u64::MAX] {
            for (kind, width) in [
                (CompareKind::Qword, 8),
                (CompareKind::Pointer, 8),
                (CompareKind::Pointer, 4),
                (CompareKind::Dword, 8),
            ] {
                let value = if kind.size(width) == 4 {
                    value & 0xFFFF_FFFF
                } else {
                    value
                };
                let hint = build_cmp_hint(
                    "RCX",
                    &[0x10],
                    kind,
                    SeparationKind::BothConstant,
                    &[value],
                    &[0],
                    width,
                );
                if let Some(hint) = hint {
                    crate::scan::assemble_line(0x1000, &hint, 64, &BTreeMap::new())
                        .unwrap_or_else(|e| panic!("{hint}: {e}"));
                } else {
                    assert!(kind.size(width) == 8 && value > 0x7FFF_FFFF);
                }
            }
        }
    }

    #[test]
    fn scan_with_reader_finds_constant_dword_packed_byte_and_depth2_pointer_flag() {
        // Synthetic 64-bit game objects:
        //   Player objects: 0x1000_0000, 0x1000_1000
        //   Enemy objects:  0x1000_2000, 0x1000_3000
        // Layout:
        //   +0x00: unique entity ID (disjoint across all 4)
        //   +0x08: pointer to FactionInfo (player -> 0x2000_0000, enemies -> 0x2000_0100 / 0x2000_0200)
        //   +0x10: team_id u32 (player=1, enemy=2) -> BothConstant Dword!
        //   +0x14: packed bytes: byte 0 = noisy counter, byte 1 = is_player (1 vs 0), bytes 2..4 = 0 -> BothConstant Byte at +0x15!
        // FactionInfo layout:
        //   +0x04: is_human_controlled u32 (player=1, enemies=0) -> depth-2 [0x08, 0x04] BothConstant!
        let mut mem: BTreeMap<u64, Vec<u8>> = BTreeMap::new();
        let make_entity = |id: u32, faction_ptr: u64, team: u32, noise: u8, is_player: u8| {
            let mut buf = vec![0u8; 64];
            buf[0..4].copy_from_slice(&id.to_le_bytes());
            buf[8..16].copy_from_slice(&faction_ptr.to_le_bytes());
            buf[0x10..0x14].copy_from_slice(&team.to_le_bytes());
            buf[0x14] = noise;
            buf[0x15] = is_player;
            buf
        };
        mem.insert(0x1000_0000, make_entity(10, 0x2000_0000, 1, 0xAA, 1));
        mem.insert(0x1000_1000, make_entity(11, 0x2000_0000, 1, 0xBB, 1));
        mem.insert(0x1000_2000, make_entity(20, 0x2000_0100, 2, 0xCC, 0));
        mem.insert(0x1000_3000, make_entity(21, 0x2000_0200, 2, 0xDD, 0));

        let make_faction = |human: u32| {
            let mut buf = vec![0u8; 32];
            buf[4..8].copy_from_slice(&human.to_le_bytes());
            buf
        };
        mem.insert(0x2000_0000, make_faction(1));
        mem.insert(0x2000_0100, make_faction(0));
        mem.insert(0x2000_0200, make_faction(0));

        let readable = vec![0x1000_0000..0x1000_4000, 0x2000_0000..0x2000_1000];
        let report = scan_with_reader(
            "RCX",
            &[0x1000_0000, 0x1000_1000],
            &[0x1000_2000, 0x1000_3000],
            8,
            &readable,
            CommonalityOptions {
                size: 64,
                follow_pointers: true,
                sub_size: 32,
                include_disjoint: false,
                ..CommonalityOptions::default()
            },
            |addr, len| mem.get(&addr).map(|b| b[..len.min(b.len())].to_vec()),
        )
        .unwrap();

        // +0x10 team_id: BothConstant Dword with cmp hint.
        let team = report
            .matches
            .iter()
            .find(|m| m.offsets == vec![0x10])
            .expect("expected +0x10 team_id");
        assert_eq!(team.kind, CompareKind::Dword);
        assert_eq!(team.separation, SeparationKind::BothConstant);
        assert_eq!(team.cmp_hint.as_deref(), Some("cmp dword ptr [rcx+10], 1"));

        // +0x15 packed is_player byte: BothConstant Byte despite noisy +0x14.
        let flag = report
            .matches
            .iter()
            .find(|m| m.offsets == vec![0x15])
            .expect("expected +0x15 packed byte flag");
        assert_eq!(flag.kind, CompareKind::Byte);
        assert_eq!(flag.separation, SeparationKind::BothConstant);
        assert_eq!(flag.cmp_hint.as_deref(), Some("cmp byte ptr [rcx+15], 1"));

        // +0x08 faction pointer: Group1Constant Pointer.
        let ptr_hit = report
            .matches
            .iter()
            .find(|m| m.offsets == vec![0x08])
            .expect("expected +0x08 faction pointer");
        assert_eq!(ptr_hit.kind, CompareKind::Pointer);
        assert_eq!(ptr_hit.separation, SeparationKind::Group1Constant);

        // Depth-2 [0x08, 0x04] human flag inside FactionInfo: BothConstant Dword!
        let sub_flag = report
            .matches
            .iter()
            .find(|m| m.offsets == vec![0x08, 0x04])
            .expect("expected depth-2 [0x08, 0x04] faction flag");
        assert_eq!(sub_flag.kind, CompareKind::Dword);
        assert_eq!(sub_flag.separation, SeparationKind::BothConstant);

        // Unique entity ID at +0x00 is Disjoint, so excluded when include_disjoint=false.
        assert!(!report.matches.iter().any(|m| m.offsets == vec![0x00]));
    }

    #[test]
    fn analyze_registers_ranks_base_constant_flags_and_pointer_candidates() {
        let mk = |addr: u64, base: u64, rcx: u64, r12: u64| AccessedAddressEntry {
            address: addr,
            base: Some(base),
            count: 1,
            last_tid: 100,
            registers: WatchRegisters {
                rcx,
                r12,
                rax: 42, // identical across all entries -> excluded
                ..WatchRegisters::default()
            },
        };
        let g1 = vec![
            mk(0x1000_0010, 0x1000_0000, 0x1000_0000, 1),
            mk(0x1000_1010, 0x1000_1000, 0x1000_1000, 1),
        ];
        let g2 = vec![
            mk(0x1000_2010, 0x1000_2000, 0x1000_2000, 0),
            mk(0x1000_3010, 0x1000_3000, 0x1000_3000, 0),
        ];
        let range = 0x1000_0000..0x1000_4000;
        let regs = analyze_registers(&g1, &g2, 64, std::slice::from_ref(&range));

        assert_eq!(regs[0].name, "Base");
        assert!(regs[0].all_readable_pointers);

        let r12 = regs.iter().find(|r| r.name == "R12").expect("R12 present");
        assert_eq!(r12.separation, Some(SeparationKind::BothConstant));
        assert!(!r12.all_readable_pointers);

        let rcx = regs.iter().find(|r| r.name == "RCX").expect("RCX present");
        assert_eq!(rcx.separation, Some(SeparationKind::Disjoint));
        assert!(rcx.all_readable_pointers);

        // Identical non-pointer RAX should be filtered out.
        assert!(!regs.iter().any(|r| r.name == "RAX"));
    }
}
