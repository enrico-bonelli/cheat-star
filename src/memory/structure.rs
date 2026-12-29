//! Structure Dissect window — inspect live memory structs, guess field types,
//! expand nested pointers, compare up to 4 base addresses, edit live values,
//! and add fields (or pointer chains) to the Cheat Table.
use crate::desktop::i18n::tr;
use crate::desktop::{ACCENT, AMBER, MUTED, TEXT};
use cheat_star::{
    Address, TableRecord,
    scan::{Kind, Session},
};
use eframe::egui::{self, Color32, Context, RichText, ScrollArea, TextEdit, Ui, vec2};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

const REFRESH_INTERVAL: Duration = Duration::from_secs(1);
const DEFAULT_SIZE: usize = 256;
const CHILD_SIZE: usize = 128;
const MAX_SIZE: usize = 4096;
const MAX_COLUMNS: usize = 4;
const MAX_DEPTH: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldType {
    U8,
    I8,
    U16,
    I16,
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
    Pointer,
    Utf8(usize),
}

impl FieldType {
    const STANDARD: [Self; 11] = [
        Self::U8,
        Self::I8,
        Self::U16,
        Self::I16,
        Self::I32,
        Self::U32,
        Self::I64,
        Self::U64,
        Self::F32,
        Self::F64,
        Self::Pointer,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::U8 => "Byte",
            Self::I8 => "Byte (signed)",
            Self::U16 => "2 Bytes",
            Self::I16 => "2 Bytes (signed)",
            Self::I32 => "4 Bytes",
            Self::U32 => "4 Bytes (unsigned)",
            Self::I64 => "8 Bytes",
            Self::U64 => "8 Bytes (unsigned)",
            Self::F32 => "Float",
            Self::F64 => "Double",
            Self::Pointer => "Pointer",
            Self::Utf8(_) => "String",
        }
    }

    fn size(self, pointer_width: usize) -> usize {
        match self {
            Self::U8 | Self::I8 => 1,
            Self::U16 | Self::I16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::I64 | Self::U64 | Self::F64 => 8,
            Self::Pointer => pointer_width.clamp(4, 8),
            Self::Utf8(n) => n.clamp(1, 128),
        }
    }

    fn scan_kind(self, pointer_width: usize) -> Kind {
        match self {
            Self::U8 => Kind::U8,
            Self::I8 => Kind::I8,
            Self::U16 => Kind::U16,
            Self::I16 => Kind::I16,
            Self::I32 => Kind::I32,
            Self::U32 => Kind::U32,
            Self::I64 => Kind::I64,
            Self::U64 => Kind::U64,
            Self::F32 => Kind::F32,
            Self::F64 => Kind::F64,
            Self::Pointer => {
                if pointer_width == 4 {
                    Kind::U32
                } else {
                    Kind::U64
                }
            }
            Self::Utf8(_) => Kind::Utf8,
        }
    }

    fn format(self, bytes: &[u8], pointer_width: usize) -> String {
        let sz = self.size(pointer_width);
        if bytes.len() < sz {
            return "??".into();
        }
        let slice = &bytes[..sz];
        match self {
            Self::U8 => slice[0].to_string(),
            Self::I8 => (slice[0] as i8).to_string(),
            Self::U16 => u16::from_le_bytes(slice.try_into().unwrap()).to_string(),
            Self::I16 => i16::from_le_bytes(slice.try_into().unwrap()).to_string(),
            Self::I32 => i32::from_le_bytes(slice.try_into().unwrap()).to_string(),
            Self::U32 => u32::from_le_bytes(slice.try_into().unwrap()).to_string(),
            Self::I64 => i64::from_le_bytes(slice.try_into().unwrap()).to_string(),
            Self::U64 => u64::from_le_bytes(slice.try_into().unwrap()).to_string(),
            Self::F32 => {
                let v = f32::from_le_bytes(slice.try_into().unwrap());
                format!("{v:.4}")
            }
            Self::F64 => {
                let v = f64::from_le_bytes(slice.try_into().unwrap());
                format!("{v:.6}")
            }
            Self::Pointer => {
                let ptr = read_ptr(slice, pointer_width);
                if pointer_width == 4 {
                    format!("0x{ptr:08X}")
                } else {
                    format!("0x{ptr:016X}")
                }
            }
            Self::Utf8(_) => {
                let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
                let text: String = String::from_utf8_lossy(&slice[..end])
                    .chars()
                    .map(|c| if c.is_control() { '.' } else { c })
                    .collect();
                format!("\"{text}\"")
            }
        }
    }
}

fn read_ptr(bytes: &[u8], pointer_width: usize) -> u64 {
    let mut raw = [0u8; 8];
    let n = pointer_width.min(bytes.len()).min(8);
    raw[..n].copy_from_slice(&bytes[..n]);
    u64::from_le_bytes(raw)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldDef {
    pub offset: usize,
    pub ty: FieldType,
    pub name: String,
}

fn is_readable_ptr(value: u64, readable: &[Range<u64>]) -> bool {
    if value < 0x10000 {
        return false;
    }
    let idx = readable.partition_point(|r| r.end <= value);
    readable.get(idx).is_some_and(|r| r.contains(&value))
}

fn looks_like_ascii_string(slice: &[u8]) -> Option<usize> {
    let mut printable = 0usize;
    let mut nul_terminated = false;
    for &b in slice.iter().take(64) {
        if b == 0 {
            nul_terminated = true;
            break;
        }
        if (0x20..=0x7E).contains(&b) {
            printable += 1;
        } else {
            return None;
        }
    }
    if (nul_terminated && printable >= 4) || printable >= 6 {
        let raw_len = if nul_terminated {
            printable + 1
        } else {
            printable
        };
        let aligned = raw_len.div_ceil(4) * 4;
        Some(aligned.min(slice.len()).min(64))
    } else {
        None
    }
}

fn looks_like_float(slice: &[u8]) -> bool {
    if slice.len() < 4 {
        return false;
    }
    let bits = u32::from_le_bytes(slice[..4].try_into().unwrap());
    let abs_bits = bits & 0x7FFF_FFFF;
    // Exclude small integers (exponent ~0) and NaN/Inf/huge exponents.
    if !(0x38D1_B717..=0x4B18_9680).contains(&abs_bits) {
        return false;
    }
    let val = f32::from_bits(bits);
    val.is_finite() && val.abs() >= 1e-4 && val.abs() <= 1e7
}

/// Cheat Engine–style automatic field type inference for a live struct snapshot.
pub fn guess_fields(bytes: &[u8], pointer_width: usize, readable: &[Range<u64>]) -> Vec<FieldDef> {
    let pw = pointer_width.clamp(4, 8);
    let mut fields = Vec::new();
    let mut off = 0usize;
    while off < bytes.len() {
        let rem = bytes.len() - off;
        if off.is_multiple_of(pw) && rem >= pw {
            let ptr = read_ptr(&bytes[off..off + pw], pw);
            if is_readable_ptr(ptr, readable) {
                fields.push(FieldDef {
                    offset: off,
                    ty: FieldType::Pointer,
                    name: String::new(),
                });
                off += pw;
                continue;
            }
        }
        if off.is_multiple_of(4)
            && rem >= 4
            && let Some(str_len) = looks_like_ascii_string(&bytes[off..])
        {
            fields.push(FieldDef {
                offset: off,
                ty: FieldType::Utf8(str_len),
                name: String::new(),
            });
            off += str_len;
            continue;
        }
        if off.is_multiple_of(4) && rem >= 4 {
            let ty = if looks_like_float(&bytes[off..off + 4]) {
                FieldType::F32
            } else {
                FieldType::I32
            };
            fields.push(FieldDef {
                offset: off,
                ty,
                name: String::new(),
            });
            off += 4;
            continue;
        }
        fields.push(FieldDef {
            offset: off,
            ty: FieldType::U8,
            name: String::new(),
        });
        off += 1;
    }
    fields
}

/// Snapshot of root columns + any expanded pointer sub-blocks.
struct Sample {
    pointer_width: usize,
    readable: Vec<Range<u64>>,
    /// Maps `(column_index, path_of_offsets)` -> `(resolved_address, bytes)`.
    blocks: BTreeMap<(usize, Vec<usize>), (u64, Vec<u8>)>,
}

fn read_best_effort(session: &Session, address: u64, size: usize) -> Option<Vec<u8>> {
    if address == 0 || size == 0 {
        return None;
    }
    if let Ok(bytes) = session.read_bytes(address, size) {
        return Some(bytes);
    }
    // Fall back to smaller prefix if near mapping end.
    let mut len = size / 2;
    while len >= 8 {
        if let Ok(bytes) = session.read_bytes(address, len) {
            return Some(bytes);
        }
        len /= 2;
    }
    None
}

fn collect_sample(
    session: &Session,
    bases: &[u64],
    root_size: usize,
    expanded: &BTreeSet<Vec<usize>>,
) -> anyhow::Result<Sample> {
    let pointer_width = session.pointer_width().unwrap_or(8).clamp(4, 8);
    let readable: Vec<Range<u64>> = session
        .readable_regions()?
        .into_iter()
        .map(|r| r.span)
        .collect();
    let mut blocks = BTreeMap::new();
    for (col, &base) in bases.iter().enumerate() {
        if let Some(root_bytes) = read_best_effort(session, base, root_size) {
            blocks.insert((col, Vec::new()), (base, root_bytes));
        }
        // Sort expanded paths by depth so parent blocks are available first.
        let mut paths: Vec<&Vec<usize>> = expanded.iter().collect();
        paths.sort_by_key(|p| p.len());
        for path in paths {
            if path.is_empty() || path.len() > MAX_DEPTH {
                continue;
            }
            let parent_path = path[..path.len() - 1].to_vec();
            let offset = *path.last().unwrap();
            let Some((_, parent_bytes)) = blocks.get(&(col, parent_path)) else {
                continue;
            };
            if offset + pointer_width > parent_bytes.len() {
                continue;
            }
            let target = read_ptr(&parent_bytes[offset..offset + pointer_width], pointer_width);
            if !is_readable_ptr(target, &readable) {
                continue;
            }
            if let Some(child_bytes) = read_best_effort(session, target, CHILD_SIZE) {
                blocks.insert((col, path.clone()), (target, child_bytes));
            }
        }
    }
    Ok(Sample {
        pointer_width,
        readable,
        blocks,
    })
}

#[derive(Default)]
pub struct StructureWindow {
    open: bool,
    bases: Vec<u64>,
    add_input: String,
    size: usize,
    paused: bool,
    last: Option<Instant>,
    pending: super::super::sampling::Pending<Sample>,
    current: Option<Sample>,
    previous: Option<Sample>,
    /// Field definitions per path (empty vec = root struct).
    fields: BTreeMap<Vec<usize>, Vec<FieldDef>>,
    expanded: BTreeSet<Vec<usize>>,
    editing: Option<(usize, Vec<usize>, usize, FieldType, String)>,
    error: Option<String>,
    note: Option<String>,
}

impl StructureWindow {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open_at(&mut self, base: u64) {
        self.open_many(&[base]);
    }

    pub fn open_many(&mut self, bases: &[u64]) {
        let mut unique = Vec::new();
        for &b in bases {
            if b != 0 && !unique.contains(&b) {
                unique.push(b);
                if unique.len() >= MAX_COLUMNS {
                    break;
                }
            }
        }
        if unique.is_empty() {
            return;
        }
        self.open = true;
        self.size = DEFAULT_SIZE;
        self.bases = unique;
        self.add_input.clear();
        self.fields.clear();
        self.expanded.clear();
        self.current = None;
        self.previous = None;
        self.editing = None;
        self.error = None;
        self.note = None;
        self.last = None;
        self.pending.invalidate();
    }

    pub fn reset(&mut self) {
        self.open = false;
        self.pending.invalidate();
        self.current = None;
        self.previous = None;
        self.editing = None;
        self.error = None;
        self.note = None;
        self.last = None;
    }

    fn trigger_refresh(&mut self) {
        self.pending.invalidate();
        self.last = None;
    }

    fn ensure_fields_for(&mut self, path: &[usize]) {
        if self.fields.contains_key(path) {
            return;
        }
        let Some(sample) = &self.current else {
            return;
        };
        if let Some((_, bytes)) = sample.blocks.get(&(0, path.to_vec())) {
            let guessed = guess_fields(bytes, sample.pointer_width, &sample.readable);
            self.fields.insert(path.to_vec(), guessed);
        }
    }

    fn reguess_all(&mut self) {
        let Some(sample) = &self.current else {
            return;
        };
        self.fields.clear();
        let keys: Vec<Vec<usize>> = sample
            .blocks
            .keys()
            .filter(|(col, _)| *col == 0)
            .map(|(_, p)| p.clone())
            .collect();
        for path in keys {
            if let Some((_, bytes)) = sample.blocks.get(&(0, path.clone())) {
                let guessed = guess_fields(bytes, sample.pointer_width, &sample.readable);
                self.fields.insert(path, guessed);
            }
        }
    }

    pub fn draw(&mut self, ctx: &Context, session: &Arc<Session>) -> Option<TableRecord> {
        if !self.open {
            return None;
        }
        if self.size == 0 {
            self.size = DEFAULT_SIZE;
        }
        let due = (!self.paused && self.last.is_none_or(|t| t.elapsed() >= REFRESH_INTERVAL))
            || self.last.is_none();
        if due {
            let bases = self.bases.clone();
            let size = self.size;
            let expanded = self.expanded.clone();
            let sess = Arc::clone(session);
            if let Some(res) = self.pending.poll(ctx, move || {
                move || collect_sample(&sess, &bases, size, &expanded)
            }) {
                match res {
                    Ok(sample) => {
                        self.previous = self.current.replace(sample);
                        self.error = None;
                        self.last = Some(Instant::now());
                        if !self.fields.contains_key(&Vec::new()) {
                            self.ensure_fields_for(&[]);
                        }
                        let paths: Vec<_> = self.expanded.iter().cloned().collect();
                        for p in paths {
                            self.ensure_fields_for(&p);
                        }
                    }
                    Err(err) => {
                        self.error = Some(crate::desktop::i18n::engine(&err));
                        self.last = Some(Instant::now());
                    }
                }
            }
        } else if !self.paused
            && let Some(t) = self.last
        {
            ctx.request_repaint_after(REFRESH_INTERVAL.saturating_sub(t.elapsed()));
        }

        let mut open = self.open;
        let mut add_record: Option<TableRecord> = None;
        let writable = session.is_writable();
        egui::Window::new(tr("Structure dissect"))
            .id(egui::Id::new("structure-dissect-window"))
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_size(vec2(760., 500.))
            .min_size(vec2(520., 340.))
            .show(ctx, |ui| {
                self.draw_toolbar(ui);
                if let Some(err) = &self.error {
                    ui.colored_label(Color32::LIGHT_RED, err);
                }
                if let Some(note) = &self.note {
                    ui.colored_label(ACCENT, note);
                }
                ui.separator();
                self.draw_tree(ui, session, writable, &mut add_record);
            });
        self.open = open;
        if !self.open {
            self.pending.invalidate();
        }
        add_record
    }

    fn draw_toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Size"));
            let mut size = self.size;
            if ui
                .add(
                    egui::DragValue::new(&mut size)
                        .range(32..=MAX_SIZE)
                        .speed(16),
                )
                .changed()
            {
                self.size = size;
                self.fields.remove(&Vec::new());
                self.trigger_refresh();
            }
            if ui.button("+128").clicked() {
                self.size = (self.size + 128).min(MAX_SIZE);
                self.fields.remove(&Vec::new());
                self.trigger_refresh();
            }
            if ui.button(tr("Guess types")).clicked() {
                self.reguess_all();
            }
            if ui.button(tr("Refresh")).clicked() {
                self.trigger_refresh();
            }
            let mut auto = !self.paused;
            if ui.checkbox(&mut auto, "Auto · 1 s").changed() {
                self.paused = !auto;
            }
            if self.bases.len() < MAX_COLUMNS {
                ui.separator();
                ui.add(
                    TextEdit::singleline(&mut self.add_input)
                        .font(egui::TextStyle::Monospace)
                        .desired_width(130.)
                        .hint_text(tr("Compare hex address")),
                );
                if ui.button(tr("Add column")).clicked() {
                    match Address::parse(&self.add_input, Kind::U8, 1) {
                        Ok(addr) => {
                            if !self.bases.contains(&addr.location) {
                                self.bases.push(addr.location);
                                self.add_input.clear();
                                self.error = None;
                                self.trigger_refresh();
                            }
                        }
                        Err(err) => self.error = Some(crate::desktop::i18n::engine(&err)),
                    }
                }
            }
        });
        if self.bases.len() > 1 {
            let mut remove_col = None;
            ui.horizontal_wrapped(|ui| {
                for (i, &base) in self.bases.iter().enumerate() {
                    ui.monospace(format!("#{i}: {base:X}"));
                    if i > 0 && ui.small_button("×").clicked() {
                        remove_col = Some(i);
                    }
                }
            });
            if let Some(i) = remove_col {
                self.bases.remove(i);
                self.trigger_refresh();
            }
        }
    }

    fn draw_tree(
        &mut self,
        ui: &mut Ui,
        session: &Session,
        writable: bool,
        add_record: &mut Option<TableRecord>,
    ) {
        let Some(sample) = &self.current else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(tr("Reading structure…"));
            });
            return;
        };
        let pw = sample.pointer_width;
        let col_count = self.bases.len();
        let mut toggle_expand: Option<Vec<usize>> = None;
        let mut change_type: Option<(Vec<usize>, usize, FieldType)> = None;
        let mut write_req: Option<(u64, FieldType, String)> = None;
        let mut start_edit: Option<(usize, Vec<usize>, usize, FieldType, String)> = None;
        let mut cancel_edit = false;
        let mut note_added = false;
        let bases = &self.bases;
        let fields = &self.fields;
        let expanded = &self.expanded;
        let previous = self.previous.as_ref();
        let editing = &mut self.editing;

        ScrollArea::both()
            .id_salt("struct-dissect-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Grid::new("struct-dissect-grid")
                    .striped(true)
                    .spacing(vec2(10., 4.))
                    .show(ui, |ui| {
                        ui.strong(tr("Offset"));
                        ui.strong(tr("Type"));
                        for (c, &base) in bases.iter().enumerate() {
                            ui.strong(if col_count == 1 {
                                format!("Value ({base:X})")
                            } else {
                                format!("#{c} ({base:X})")
                            });
                        }
                        ui.strong(tr("Actions"));
                        ui.end_row();

                        // Flatten visible rows (root + expanded pointer children).
                        let mut queue: Vec<(Vec<usize>, usize)> = vec![(Vec::new(), 0)];
                        while let Some((path, depth)) = queue.pop() {
                            let Some(defs) = fields.get(&path) else {
                                continue;
                            };
                            for (fi, def) in defs.iter().enumerate() {
                                let indent = "  ".repeat(depth);
                                let mut child_path = path.clone();
                                child_path.push(def.offset);
                                let is_ptr = def.ty == FieldType::Pointer && depth < MAX_DEPTH;
                                let is_expanded = is_ptr && expanded.contains(&child_path);

                                ui.horizontal(|ui| {
                                    if !indent.is_empty() {
                                        ui.monospace(&indent);
                                    }
                                    if is_ptr {
                                        let arrow = if is_expanded { "▼" } else { "▶" };
                                        if ui.small_button(arrow).clicked() {
                                            toggle_expand = Some(child_path.clone());
                                        }
                                    }
                                    ui.monospace(format!("+{:04X}", def.offset));
                                });

                                let mut selected_ty = def.ty;
                                egui::ComboBox::from_id_salt(("struct-ty", &path, def.offset))
                                    .width(106.)
                                    .selected_text(selected_ty.label())
                                    .show_ui(ui, |ui| {
                                        for ty in FieldType::STANDARD {
                                            ui.selectable_value(&mut selected_ty, ty, ty.label());
                                        }
                                        ui.selectable_value(
                                            &mut selected_ty,
                                            FieldType::Utf8(16),
                                            "String (16)",
                                        );
                                        ui.selectable_value(
                                            &mut selected_ty,
                                            FieldType::Utf8(32),
                                            "String (32)",
                                        );
                                    });
                                if selected_ty != def.ty {
                                    change_type = Some((path.clone(), fi, selected_ty));
                                }

                                let sz = def.ty.size(pw);
                                let mut col_texts: Vec<String> = Vec::with_capacity(col_count);
                                let mut col_addrs: Vec<Option<u64>> = Vec::with_capacity(col_count);
                                for c in 0..col_count {
                                    if let Some((block_addr, bytes)) =
                                        sample.blocks.get(&(c, path.clone()))
                                        && def.offset + sz <= bytes.len()
                                    {
                                        let slice = &bytes[def.offset..def.offset + sz];
                                        col_texts.push(def.ty.format(slice, pw));
                                        col_addrs.push(block_addr.checked_add(def.offset as u64));
                                    } else {
                                        col_texts.push("??".into());
                                        col_addrs.push(None);
                                    }
                                }
                                let differs_across_cols =
                                    col_count > 1 && col_texts.windows(2).any(|w| w[0] != w[1]);

                                for c in 0..col_count {
                                    let changed = previous
                                        .and_then(|prev| prev.blocks.get(&(c, path.clone())))
                                        .and_then(|(_, pb)| pb.get(def.offset..def.offset + sz))
                                        .zip(sample.blocks.get(&(c, path.clone())).and_then(
                                            |(_, cb)| cb.get(def.offset..def.offset + sz),
                                        ))
                                        .is_some_and(|(a, b)| a != b);
                                    let is_editing =
                                        editing.as_ref().is_some_and(|(ec, ep, eo, _, _)| {
                                            *ec == c && *ep == path && *eo == def.offset
                                        });
                                    if is_editing {
                                        if let Some((_, _, _, ety, buf)) = editing {
                                            ui.horizontal(|ui| {
                                                let resp = ui.add(
                                                    TextEdit::singleline(buf)
                                                        .font(egui::TextStyle::Monospace)
                                                        .desired_width(92.),
                                                );
                                                let enter = resp.lost_focus()
                                                    && ui
                                                        .input(|i| i.key_pressed(egui::Key::Enter));
                                                if (ui.small_button("✓").clicked() || enter)
                                                    && let Some(addr) = col_addrs[c]
                                                {
                                                    write_req = Some((addr, *ety, buf.clone()));
                                                }
                                                if ui.small_button("×").clicked() {
                                                    cancel_edit = true;
                                                }
                                            });
                                        }
                                    } else {
                                        let color = if changed {
                                            AMBER
                                        } else if differs_across_cols {
                                            Color32::from_rgb(255, 160, 120)
                                        } else if def.ty == FieldType::Pointer {
                                            ACCENT
                                        } else {
                                            TEXT
                                        };
                                        let lbl = ui.add(
                                            egui::Label::new(
                                                RichText::new(&col_texts[c])
                                                    .monospace()
                                                    .color(color),
                                            )
                                            .sense(egui::Sense::click()),
                                        );
                                        if lbl.double_clicked()
                                            && writable
                                            && col_addrs[c].is_some()
                                            && def.ty != FieldType::Pointer
                                        {
                                            let initial = col_texts[c].trim_matches('"').to_owned();
                                            start_edit = Some((
                                                c,
                                                path.clone(),
                                                def.offset,
                                                def.ty,
                                                initial,
                                            ));
                                        }
                                    }
                                }

                                ui.horizontal(|ui| {
                                    if ui
                                        .small_button("+")
                                        .on_hover_text(tr("Add to table"))
                                        .clicked()
                                        && let Some(&base0) = bases.first()
                                    {
                                        let kind = def.ty.scan_kind(pw);
                                        let bytes = def.ty.size(pw);
                                        let desc = if path.is_empty() {
                                            format!("{base0:X}+{:X}", def.offset)
                                        } else {
                                            let chain: Vec<String> = path
                                                .iter()
                                                .chain(std::iter::once(&def.offset))
                                                .map(|o| format!("{o:X}"))
                                                .collect();
                                            format!("{base0:X} [{}]", chain.join(" -> "))
                                        };
                                        let record = if path.is_empty() {
                                            let location = base0.saturating_add(def.offset as u64);
                                            TableRecord {
                                                description: desc,
                                                address: Address {
                                                    location,
                                                    kind,
                                                    bytes,
                                                },
                                                base: None,
                                                offsets: Vec::new(),
                                                packed: None,
                                            }
                                        } else {
                                            let base_addr = base0.saturating_add(path[0] as u64);
                                            let mut offsets: Vec<String> = path[1..]
                                                .iter()
                                                .chain(std::iter::once(&def.offset))
                                                .rev()
                                                .map(|o| format!("{o:X}"))
                                                .collect();
                                            if offsets.is_empty() {
                                                offsets.push(format!("{:X}", def.offset));
                                            }
                                            TableRecord {
                                                description: desc,
                                                address: Address {
                                                    location: base_addr,
                                                    kind,
                                                    bytes,
                                                },
                                                base: Some(format!("{base_addr:X}")),
                                                offsets,
                                                packed: None,
                                            }
                                        };
                                        *add_record = Some(record);
                                        note_added = true;
                                    }
                                    if writable
                                        && def.ty != FieldType::Pointer
                                        && col_addrs[0].is_some()
                                        && ui.small_button(tr("Edit")).clicked()
                                    {
                                        let initial = col_texts[0].trim_matches('"').to_owned();
                                        start_edit =
                                            Some((0, path.clone(), def.offset, def.ty, initial));
                                    }
                                });
                                ui.end_row();

                                if is_expanded && fields.contains_key(&child_path) {
                                    draw_child_rows(
                                        ui,
                                        bases,
                                        fields,
                                        expanded,
                                        sample,
                                        &child_path,
                                        depth + 1,
                                        pw,
                                        col_count,
                                        writable,
                                        &mut toggle_expand,
                                        &mut change_type,
                                        &mut start_edit,
                                        add_record,
                                    );
                                }
                            }
                        }
                    });
            });

        if note_added {
            self.note = Some(tr("Added to table").into());
        }

        if cancel_edit {
            self.editing = None;
        }
        if let Some(edit) = start_edit {
            self.editing = Some(edit);
        }
        if let Some((addr, ty, val)) = write_req {
            let kind = ty.scan_kind(pw);
            match session.write_value(addr, kind, &val) {
                Ok(_) => {
                    self.editing = None;
                    self.error = None;
                    self.note = Some(tr("Written").into());
                    self.trigger_refresh();
                }
                Err(err) => {
                    self.error = Some(crate::desktop::i18n::engine(&err));
                }
            }
        }
        if let Some((path, fi, new_ty)) = change_type
            && let Some(defs) = self.fields.get_mut(&path)
            && fi < defs.len()
        {
            defs[fi].ty = new_ty;
        }
        if let Some(path) = toggle_expand {
            if !self.expanded.remove(&path) {
                self.expanded.insert(path);
            }
            self.trigger_refresh();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_child_rows(
    ui: &mut Ui,
    bases: &[u64],
    fields: &BTreeMap<Vec<usize>, Vec<FieldDef>>,
    expanded: &BTreeSet<Vec<usize>>,
    sample: &Sample,
    path: &[usize],
    depth: usize,
    pw: usize,
    col_count: usize,
    writable: bool,
    toggle_expand: &mut Option<Vec<usize>>,
    change_type: &mut Option<(Vec<usize>, usize, FieldType)>,
    start_edit: &mut Option<(usize, Vec<usize>, usize, FieldType, String)>,
    add_record: &mut Option<TableRecord>,
) {
    let Some(defs) = fields.get(path) else {
        return;
    };
    let indent = "  ".repeat(depth);
    for (fi, def) in defs.iter().enumerate() {
        let mut child_path = path.to_vec();
        child_path.push(def.offset);
        let is_ptr = def.ty == FieldType::Pointer && depth < MAX_DEPTH;
        let is_expanded = is_ptr && expanded.contains(&child_path);

        ui.horizontal(|ui| {
            ui.monospace(&indent);
            if is_ptr {
                let arrow = if is_expanded { "▼" } else { "▶" };
                if ui.small_button(arrow).clicked() {
                    *toggle_expand = Some(child_path.clone());
                }
            }
            ui.colored_label(MUTED, format!("+{:04X}", def.offset));
        });

        let mut selected_ty = def.ty;
        egui::ComboBox::from_id_salt(("struct-child-ty", path, def.offset))
            .width(106.)
            .selected_text(selected_ty.label())
            .show_ui(ui, |ui| {
                for ty in FieldType::STANDARD {
                    ui.selectable_value(&mut selected_ty, ty, ty.label());
                }
                ui.selectable_value(&mut selected_ty, FieldType::Utf8(16), "String (16)");
            });
        if selected_ty != def.ty {
            *change_type = Some((path.to_vec(), fi, selected_ty));
        }

        let sz = def.ty.size(pw);
        let mut first_val = String::new();
        let mut first_addr = None;
        for c in 0..col_count {
            let (text, addr) = if let Some((block_addr, bytes)) =
                sample.blocks.get(&(c, path.to_vec()))
                && def.offset + sz <= bytes.len()
            {
                (
                    def.ty.format(&bytes[def.offset..def.offset + sz], pw),
                    block_addr.checked_add(def.offset as u64),
                )
            } else {
                ("??".into(), None)
            };
            if c == 0 {
                first_val = text.clone();
                first_addr = addr;
            }
            let color = if def.ty == FieldType::Pointer {
                ACCENT
            } else {
                TEXT
            };
            ui.monospace(RichText::new(text).color(color));
        }

        ui.horizontal(|ui| {
            if ui
                .small_button("+")
                .on_hover_text(tr("Add to table"))
                .clicked()
                && let Some(&base0) = bases.first()
            {
                let kind = def.ty.scan_kind(pw);
                let bytes = def.ty.size(pw);
                let base_addr = base0.saturating_add(path[0] as u64);
                let offsets: Vec<String> = path[1..]
                    .iter()
                    .chain(std::iter::once(&def.offset))
                    .rev()
                    .map(|o| format!("{o:X}"))
                    .collect();
                let chain: Vec<String> = path
                    .iter()
                    .chain(std::iter::once(&def.offset))
                    .map(|o| format!("{o:X}"))
                    .collect();
                *add_record = Some(TableRecord {
                    description: format!("{base0:X} [{}]", chain.join(" -> ")),
                    address: Address {
                        location: base_addr,
                        kind,
                        bytes,
                    },
                    base: Some(format!("{base_addr:X}")),
                    offsets,
                    packed: None,
                });
            }
            if writable
                && def.ty != FieldType::Pointer
                && first_addr.is_some()
                && ui.small_button(tr("Edit")).clicked()
            {
                *start_edit = Some((
                    0,
                    path.to_vec(),
                    def.offset,
                    def.ty,
                    first_val.trim_matches('"').to_owned(),
                ));
            }
        });
        ui.end_row();
        if is_expanded && fields.contains_key(&child_path) {
            draw_child_rows(
                ui,
                bases,
                fields,
                expanded,
                sample,
                &child_path,
                depth + 1,
                pw,
                col_count,
                writable,
                toggle_expand,
                change_type,
                start_edit,
                add_record,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guess_fields_identifies_pointer_float_string_and_integers() {
        let mut buf = Vec::new();
        // +0x00: 64-bit pointer into readable heap range 0x1000_0000..0x2000_0000
        buf.extend_from_slice(&0x1000_1234u64.to_le_bytes());
        // +0x08: float 100.5
        buf.extend_from_slice(&100.5f32.to_le_bytes());
        // +0x0C: integer 42
        buf.extend_from_slice(&42i32.to_le_bytes());
        // +0x10: ASCII string "Hero\0\0\0\0"
        buf.extend_from_slice(b"Hero\0\0\0\0");

        let readable = [0x1000_0000..0x2000_0000, 0x3000_0000..0x4000_0000];
        let fields = guess_fields(&buf, 8, &readable);
        assert_eq!(fields[0].offset, 0x00);
        assert_eq!(fields[0].ty, FieldType::Pointer);
        assert_eq!(fields[1].offset, 0x08);
        assert_eq!(fields[1].ty, FieldType::F32);
        assert_eq!(fields[2].offset, 0x0C);
        assert_eq!(fields[2].ty, FieldType::I32);
        assert_eq!(fields[3].offset, 0x10);
        assert!(matches!(fields[3].ty, FieldType::Utf8(_)));
    }
}
