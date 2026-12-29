//! Commonality Scanner window — compares Group 1 vs Group 2 captured
//! instruction hits across CPU registers and pointed-to structures to isolate
//! fields for shared-code filtering (`cmp [reg+off], val`).
use crate::desktop::i18n::tr;
use crate::desktop::{ACCENT, AMBER, INK, MUTED, SURFACE, TEXT};
use cheat_star::scan::{
    AccessedAddressEntry, CommonalityOptions, CommonalityReport, CompareKind, Kind,
    OffsetCommonality, RegisterCommonality, SeparationKind, Session,
};
use eframe::egui::{self, Color32, Context, FontId, RichText, Sense, Ui, pos2, vec2};
use std::sync::Arc;

const ROW_H: f32 = 20.;
const OFF_W: f32 = 104.;
const TYPE_W: f32 = 72.;
const SEP_W: f32 = 86.;
const REG_NAME_W: f32 = 64.;
const REG_SEP_W: f32 = 96.;
const GROUP2_COLOR: Color32 = Color32::from_rgb(235, 118, 108);
const SCAN_SIZES: [usize; 7] = [0x100, 0x200, 0x400, 0x800, 0x1000, 0x2000, 0x4000];

/// Action emitted by [`CommonalityWindow::draw`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommonalityAction {
    DissectStructures(Vec<u64>),
    BrowseMemory { address: u64, kind: Kind },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum MatchFilter {
    #[default]
    All,
    ConstantOnly,
    Byte,
    Dword,
    Qword,
    Float,
    Pointer,
}

impl MatchFilter {
    const ALL: [Self; 7] = [
        Self::All,
        Self::ConstantOnly,
        Self::Byte,
        Self::Dword,
        Self::Qword,
        Self::Float,
        Self::Pointer,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::ConstantOnly => "Constant only",
            Self::Byte => "Byte",
            Self::Dword => "4 Bytes",
            Self::Qword => "8 Bytes",
            Self::Float => "Float",
            Self::Pointer => "Pointer",
        }
    }

    fn accepts(self, m: &OffsetCommonality) -> bool {
        match self {
            Self::All => true,
            Self::ConstantOnly => m.separation != SeparationKind::Disjoint,
            Self::Byte => m.kind == CompareKind::Byte,
            Self::Dword => m.kind == CompareKind::Dword,
            Self::Qword => m.kind == CompareKind::Qword,
            Self::Float => m.kind == CompareKind::Float,
            Self::Pointer => m.kind == CompareKind::Pointer,
        }
    }
}

fn kind_label(kind: CompareKind) -> &'static str {
    match kind {
        CompareKind::Byte => "Byte",
        CompareKind::Word => "2 Bytes",
        CompareKind::Dword => "4 Bytes",
        CompareKind::Qword => "8 Bytes",
        CompareKind::Float => "Float",
        CompareKind::Pointer => "Pointer",
    }
}

fn kind_to_scan(kind: CompareKind, pw: usize) -> Kind {
    match kind {
        CompareKind::Byte => Kind::U8,
        CompareKind::Word => Kind::U16,
        CompareKind::Dword => Kind::I32,
        CompareKind::Qword => Kind::I64,
        CompareKind::Float => Kind::F32,
        CompareKind::Pointer => {
            if pw == 4 {
                Kind::U32
            } else {
                Kind::U64
            }
        }
    }
}

fn separation_label(sep: SeparationKind) -> &'static str {
    match sep {
        SeparationKind::BothConstant => "Constant",
        SeparationKind::Group1Constant => "G1 const",
        SeparationKind::Group2Constant => "G2 const",
        SeparationKind::Disjoint => "Disjoint",
    }
}

fn separation_color(sep: SeparationKind) -> Color32 {
    match sep {
        SeparationKind::BothConstant => ACCENT,
        SeparationKind::Group1Constant => AMBER,
        SeparationKind::Group2Constant => GROUP2_COLOR,
        SeparationKind::Disjoint => MUTED,
    }
}

fn format_offsets(offsets: &[i64]) -> String {
    if offsets.len() == 1 {
        let o = offsets[0];
        if o >= 0 {
            format!("+{o:X}")
        } else {
            format!("-{:X}", o.unsigned_abs())
        }
    } else {
        let mut out = String::new();
        for (i, &o) in offsets.iter().enumerate() {
            if i == 0 {
                if o >= 0 {
                    out.push_str(&format!("[+{o:X}]"));
                } else {
                    out.push_str(&format!("[-{:X}]", o.unsigned_abs()));
                }
            } else if o >= 0 {
                out.push_str(&format!("+{o:X}"));
            } else {
                out.push_str(&format!("-{:X}", o.unsigned_abs()));
            }
        }
        out
    }
}

fn format_reg_preview(vals: &[u64]) -> String {
    if vals.is_empty() {
        return "—".into();
    }
    if vals.iter().all(|&v| v == vals[0]) {
        return format!("{:X}", vals[0]);
    }
    let mut uniq = Vec::new();
    for &v in vals {
        if !uniq.contains(&v) {
            uniq.push(v);
            if uniq.len() >= 2 {
                break;
            }
        }
    }
    let joined = uniq
        .iter()
        .map(|v| format!("{v:X}"))
        .collect::<Vec<_>>()
        .join(", ");
    if vals.iter().any(|v| !uniq.contains(v)) {
        format!("{joined}, …")
    } else {
        joined
    }
}

fn parse_signed_hex(input: &str) -> Option<i64> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Some(0);
    }
    let (neg, rest) = if let Some(r) = trimmed.strip_prefix('-') {
        (true, r.trim())
    } else if let Some(r) = trimmed.strip_prefix('+') {
        (false, r.trim())
    } else {
        (false, trimmed)
    };
    let digits = rest
        .strip_prefix("0x")
        .or_else(|| rest.strip_prefix("0X"))
        .unwrap_or(rest);
    let mag = i64::from_str_radix(digits, 16).ok()?;
    Some(if neg { -mag } else { mag })
}

/// A byte and a wider field can start at the same offset.
fn match_id(m: &OffsetCommonality) -> (Vec<i64>, CompareKind) {
    (m.offsets.clone(), m.kind)
}

fn is_match(selected: &Option<(Vec<i64>, CompareKind)>, m: &OffsetCommonality) -> bool {
    selected
        .as_ref()
        .is_some_and(|(offsets, kind)| *offsets == m.offsets && *kind == m.kind)
}

/// The register that holds the base, when there is one: unlike "Base" it can
/// be used in a `cmp`.
fn best_source(regs: &[RegisterCommonality]) -> Option<&RegisterCommonality> {
    let base = regs.iter().find(|r| r.name == "Base");
    regs.iter()
        .find(|r| {
            r.all_readable_pointers
                && !matches!(r.name.as_str(), "Base" | "Address")
                && base.is_some_and(|b| {
                    b.group1_values == r.group1_values && b.group2_values == r.group2_values
                })
        })
        .or_else(|| regs.iter().find(|r| r.all_readable_pointers))
        .or_else(|| regs.first())
}

fn draw_cell(painter: &egui::Painter, x: f32, width: f32, y: f32, text: &str, color: Color32) {
    let mut job =
        egui::text::LayoutJob::simple_singleline(text.to_owned(), FontId::monospace(12.), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(1.));
    let galley = painter.layout_job(job);
    painter.galley(pos2(x, y - galley.size().y / 2.), galley, color);
}

/// What makes a report less reliable than it looks.
fn report_notes(report: &CommonalityReport) -> Vec<String> {
    let mut notes = Vec::new();
    if report.group1_count == 1 || report.group2_count == 1 {
        notes.push(
            tr("With a single item in a group almost every difference looks constant.").to_owned(),
        );
    }
    let skipped = report.group1_skipped + report.group2_skipped;
    if skipped > 0 {
        notes.push(localized_format!(
            "Unreadable structures left out: {skipped}",
            "Strutture illeggibili escluse: {skipped}"
        ));
    }
    if let Some(at) = report.shortest {
        let (done, size) = (report.compared_size, report.size);
        notes.push(localized_format!(
            "Compared 0x{done:X} of 0x{size:X} bytes: {at:X} is not readable any further",
            "Confrontati 0x{done:X} di 0x{size:X} byte: {at:X} non è leggibile oltre"
        ));
    }
    notes
}

#[derive(Default)]
pub struct CommonalityWindow {
    open: bool,
    instruction_label: String,
    group1: Vec<AccessedAddressEntry>,
    group2: Vec<AccessedAddressEntry>,
    registers: Vec<RegisterCommonality>,
    pending_regs: super::super::sampling::Pending<Vec<RegisterCommonality>>,
    selected_source: Option<String>,
    start_offset_input: String,
    scan_size: usize,
    follow_pointers: bool,
    include_disjoint: bool,
    filter: MatchFilter,
    pending_scan: super::super::sampling::Pending<CommonalityReport>,
    trigger_scan: bool,
    report: Option<CommonalityReport>,
    selected_match: Option<(Vec<i64>, CompareKind)>,
    error: Option<String>,
    copied_note: Option<String>,
}

impl CommonalityWindow {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn reset(&mut self) {
        self.open = false;
        self.group1.clear();
        self.group2.clear();
        self.registers.clear();
        self.pending_regs.invalidate();
        self.pending_scan.invalidate();
        self.selected_source = None;
        self.trigger_scan = false;
        self.report = None;
        self.selected_match = None;
        self.error = None;
        self.copied_note = None;
    }

    pub fn open(
        &mut self,
        instruction_label: String,
        group1: Vec<AccessedAddressEntry>,
        group2: Vec<AccessedAddressEntry>,
    ) {
        self.open = true;
        self.instruction_label = instruction_label;
        self.group1 = group1;
        self.group2 = group2;
        self.registers.clear();
        self.pending_regs.invalidate();
        self.pending_scan.invalidate();
        self.selected_source = None;
        if self.scan_size == 0 {
            self.scan_size = 0x400;
        }
        if self.start_offset_input.is_empty() {
            self.start_offset_input = "0".into();
        }
        self.filter = MatchFilter::All;
        self.trigger_scan = false;
        self.report = None;
        self.selected_match = None;
        self.error = None;
        self.copied_note = None;
    }

    fn current_source(&self) -> Option<&RegisterCommonality> {
        let name = self.selected_source.as_deref()?;
        self.registers.iter().find(|r| r.name == name)
    }

    pub fn draw(&mut self, ctx: &Context, session: &Arc<Session>) -> Option<CommonalityAction> {
        if !self.open {
            return None;
        }

        // Phase 1: Analyze registers once on open.
        if self.registers.is_empty()
            && self.error.is_none()
            && !self.group1.is_empty()
            && !self.group2.is_empty()
        {
            let g1 = self.group1.clone();
            let g2 = self.group2.clone();
            if let Some(res) = self.pending_regs.poll(ctx, || {
                let session = Arc::clone(session);
                move || session.analyze_register_commonalities(&g1, &g2)
            }) {
                match res {
                    Ok(regs) => {
                        let best_ptr = best_source(&regs).map(|r| r.name.clone());
                        let auto_scan = regs.iter().any(|r| r.all_readable_pointers);
                        self.registers = regs;
                        self.selected_source = best_ptr;
                        self.trigger_scan = auto_scan;
                        ctx.request_repaint();
                    }
                    Err(err) => {
                        self.error = Some(crate::desktop::i18n::engine(&err));
                    }
                }
            }
        }

        // Phase 2: Run structure commonality scan when triggered.
        if self.trigger_scan {
            let Some(src) = self.current_source().cloned() else {
                self.trigger_scan = false;
                return None;
            };
            let Some(start_offset) = parse_signed_hex(&self.start_offset_input) else {
                self.error = Some(tr("Invalid hexadecimal start offset").into());
                self.trigger_scan = false;
                return None;
            };
            let opts = CommonalityOptions {
                start_offset,
                size: self.scan_size,
                follow_pointers: self.follow_pointers,
                sub_size: 0x100,
                include_disjoint: self.include_disjoint,
                max_results: 4096,
            };
            if let Some(res) = self.pending_scan.poll(ctx, || {
                let session = Arc::clone(session);
                move || {
                    session.scan_commonalities(
                        &src.name,
                        &src.group1_values,
                        &src.group2_values,
                        opts,
                    )
                }
            }) {
                self.trigger_scan = false;
                match res {
                    Ok(report) => {
                        self.error = None;
                        self.selected_match = report.matches.first().map(match_id);
                        self.report = Some(report);
                    }
                    Err(err) => {
                        self.report = None;
                        self.error = Some(crate::desktop::i18n::engine(&err));
                    }
                }
            }
        }

        let mut open = true;
        let mut action = None;
        let mut rescan = false;

        let viewport = ctx.content_rect();
        let default_size =
            vec2(780., 540.).min((viewport.size() - vec2(16., 16.)).max(vec2(380., 360.)));
        let default_pos = pos2(
            (viewport.center().x - default_size.x * 0.5 + 48.).max(viewport.left() + 4.),
            (viewport.center().y - default_size.y * 0.5 + 48.).max(viewport.top() + 4.),
        );

        egui::Window::new(tr("Commonality scanner"))
            .default_pos(default_pos)
            .default_size(default_size)
            .min_size(vec2(620., 400.))
            .constrain_to(viewport)
            .fade_in(false)
            .fade_out(false)
            .frame(egui::Frame::window(&ctx.global_style()).fill(SURFACE))
            .resizable(true)
            .collapsible(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = vec2(6., 4.);
                ui.spacing_mut().button_padding = vec2(8., 3.);
                ui.spacing_mut().interact_size.y = 22.;

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&self.instruction_label)
                            .monospace()
                            .color(ACCENT),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("G2: {}", self.group2.len()))
                                .monospace()
                                .color(GROUP2_COLOR),
                        );
                        ui.separator();
                        ui.label(
                            RichText::new(format!("G1: {}", self.group1.len()))
                                .monospace()
                                .color(ACCENT),
                        );
                    });
                });

                ui.separator();

                // Register / pointer source summary
                ui.strong(tr("Registers & pointers"));
                let reg_h = (self.registers.len().clamp(1, 5) as f32) * ROW_H + 6.;
                egui::ScrollArea::vertical()
                    .id_salt("commonality-regs")
                    .auto_shrink([false, false])
                    .min_scrolled_height(reg_h)
                    .max_height(112.)
                    .show(ui, |ui| {
                        if self.registers.is_empty() {
                            if self.error.is_none() {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.colored_label(MUTED, tr("Analyzing registers…"));
                                });
                            }
                            return;
                        }
                        ui.spacing_mut().item_spacing.y = 0.;
                        for (idx, reg) in self.registers.iter().enumerate() {
                            let (rect, resp) = ui.allocate_exact_size(
                                vec2(ui.available_width(), ROW_H),
                                Sense::click(),
                            );
                            let selected = self.selected_source.as_deref() == Some(reg.name.as_str());
                            let bg = if selected {
                                Color32::from_rgb(27, 54, 63)
                            } else if resp.hovered() {
                                Color32::from_rgb(33, 44, 52)
                            } else if idx % 2 == 0 {
                                SURFACE
                            } else {
                                INK
                            };
                            let p = ui.painter_at(rect);
                            p.rect_filled(rect, 0., bg);
                            let x = rect.left();
                            let y = rect.center().y;
                            let name_txt = if reg.all_readable_pointers {
                                format!("{}*", reg.name)
                            } else {
                                reg.name.clone()
                            };
                            draw_cell(
                                &p,
                                x + 6.,
                                REG_NAME_W - 6.,
                                y,
                                &name_txt,
                                if selected || reg.all_readable_pointers {
                                    ACCENT
                                } else {
                                    TEXT
                                },
                            );
                            let (sep_txt, sep_col) = match reg.separation {
                                Some(s) => (tr(separation_label(s)), separation_color(s)),
                                None => (tr("Pointer"), MUTED),
                            };
                            draw_cell(
                                &p,
                                x + REG_NAME_W + 4.,
                                REG_SEP_W - 6.,
                                y,
                                sep_txt,
                                sep_col,
                            );
                            let vals_x = x + REG_NAME_W + REG_SEP_W + 4.;
                            let half_w = ((rect.right() - vals_x - 8.) * 0.5).max(80.);
                            draw_cell(
                                &p,
                                vals_x,
                                half_w - 4.,
                                y,
                                &format!("G1: {}", format_reg_preview(&reg.group1_values)),
                                TEXT,
                            );
                            draw_cell(
                                &p,
                                vals_x + half_w + 4.,
                                half_w - 4.,
                                y,
                                &format!("G2: {}", format_reg_preview(&reg.group2_values)),
                                TEXT,
                            );
                            if resp.clicked() {
                                self.selected_source = Some(reg.name.clone());
                                if reg.all_readable_pointers {
                                    rescan = true;
                                }
                            }
                        }
                    });

                ui.separator();

                // Structure scan controls
                ui.horizontal_wrapped(|ui| {
                    ui.label(tr("Start (hex)"));
                    let start_edit = ui.add(
                        egui::TextEdit::singleline(&mut self.start_offset_input)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(64.)
                            .hint_text("0"),
                    );
                    if start_edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        rescan = true;
                    }
                    ui.label(tr("Size"));
                    let prev_size = self.scan_size;
                    egui::ComboBox::from_id_salt("commonality-size")
                        .width(78.)
                        .selected_text(format!("0x{:X}", self.scan_size))
                        .show_ui(ui, |ui| {
                            for sz in SCAN_SIZES {
                                ui.selectable_value(&mut self.scan_size, sz, format!("0x{sz:X}"));
                            }
                        });
                    if self.scan_size != prev_size {
                        rescan = true;
                    }
                    if ui
                        .checkbox(&mut self.follow_pointers, tr("Follow pointers"))
                        .on_hover_text(tr(
                            "Also compare offsets inside sub-structures pointed to at depth 2",
                        ))
                        .changed()
                    {
                        rescan = true;
                    }
                    if ui
                        .checkbox(&mut self.include_disjoint, tr("Include disjoint"))
                        .on_hover_text(tr(
                            "Also include offsets whose values do not overlap between groups even if not constant",
                        ))
                        .changed()
                    {
                        rescan = true;
                    }
                    if ui
                        .add_enabled(
                            self.selected_source.is_some() && !self.trigger_scan,
                            egui::Button::new(tr("Scan")),
                        )
                        .clicked()
                    {
                        rescan = true;
                    }
                    if self.trigger_scan {
                        ui.spinner();
                    }
                });

                ui.horizontal_wrapped(|ui| {
                    ui.label(tr("Filter"));
                    egui::ComboBox::from_id_salt("commonality-filter")
                        .width(120.)
                        .selected_text(tr(self.filter.label()))
                        .show_ui(ui, |ui| {
                            for f in MatchFilter::ALL {
                                ui.selectable_value(&mut self.filter, f, tr(f.label()));
                            }
                        });
                    if let Some(report) = &self.report {
                        let shown = report
                            .matches
                            .iter()
                            .filter(|m| self.filter.accepts(m))
                            .count();
                        ui.separator();
                        ui.colored_label(
                            MUTED,
                            localized_format!(
                                "Source: {} · Matches: {}",
                                "Sorgente: {} · Risultati: {}",
                                report.source_name,
                                shown
                            ),
                        );
                        if report.truncated {
                            ui.colored_label(AMBER, tr("(truncated)"));
                        }
                    }
                });

                if let Some(err) = &self.error {
                    ui.colored_label(Color32::LIGHT_RED, err);
                }
                if let Some(report) = &self.report {
                    for note in report_notes(report) {
                        ui.colored_label(AMBER, note);
                    }
                }

                ui.separator();

                // Offset matches table
                let filtered: Vec<&OffsetCommonality> = self
                    .report
                    .as_ref()
                    .map(|r| {
                        r.matches
                            .iter()
                            .filter(|m| self.filter.accepts(m))
                            .collect()
                    })
                    .unwrap_or_default();

                let (header, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
                let hp = ui.painter_at(header);
                let hx = header.left();
                let hy = header.center().y;
                draw_cell(&hp, hx + 6., OFF_W - 8., hy, tr("Offset"), MUTED);
                draw_cell(&hp, hx + OFF_W + 4., TYPE_W - 8., hy, tr("Type"), MUTED);
                draw_cell(
                    &hp,
                    hx + OFF_W + TYPE_W + 4.,
                    SEP_W - 8.,
                    hy,
                    tr("Match"),
                    MUTED,
                );
                let gx = hx + OFF_W + TYPE_W + SEP_W + 4.;
                let gw = ((header.right() - gx - 8.) * 0.5).max(80.);
                draw_cell(&hp, gx, gw - 4., hy, tr("Group 1"), ACCENT);
                draw_cell(&hp, gx + gw + 4., gw - 4., hy, tr("Group 2"), GROUP2_COLOR);

                let table_h = (ui.available_height() - 62.).max(4. * ROW_H);
                let scroll = egui::ScrollArea::vertical()
                    .id_salt("commonality-matches")
                    .auto_shrink([false, false])
                    .min_scrolled_height(table_h)
                    .max_height(table_h);

                if filtered.is_empty() {
                    scroll.show(ui, |ui| {
                        if self.trigger_scan {
                            ui.colored_label(MUTED, tr("Scanning structures…"));
                        } else if self.report.is_some() {
                            ui.colored_label(
                                MUTED,
                                tr("No separating offsets found in this range. Try another register, larger size, or Follow pointers."),
                            );
                        } else if self.error.is_none() {
                            ui.colored_label(
                                MUTED,
                                tr("Select a pointer register (*) above and click Scan."),
                            );
                        }
                    });
                } else {
                    scroll.show_rows(ui, ROW_H, filtered.len(), |ui, row_range| {
                        ui.spacing_mut().item_spacing.y = 0.;
                        for idx in row_range {
                            let m = filtered[idx];
                            let (rect, resp) = ui.allocate_exact_size(
                                vec2(ui.available_width(), ROW_H),
                                Sense::click(),
                            );
                            let is_sel = is_match(&self.selected_match, m);
                            let bg = if is_sel {
                                Color32::from_rgb(27, 54, 63)
                            } else if resp.hovered() {
                                Color32::from_rgb(33, 44, 52)
                            } else if idx % 2 == 0 {
                                SURFACE
                            } else {
                                INK
                            };
                            let p = ui.painter_at(rect);
                            p.rect_filled(rect, 0., bg);
                            let x = rect.left();
                            let y = rect.center().y;
                            draw_cell(
                                &p,
                                x + 6.,
                                OFF_W - 8.,
                                y,
                                &format_offsets(&m.offsets),
                                if is_sel { ACCENT } else { TEXT },
                            );
                            draw_cell(
                                &p,
                                x + OFF_W + 4.,
                                TYPE_W - 8.,
                                y,
                                tr(kind_label(m.kind)),
                                MUTED,
                            );
                            draw_cell(
                                &p,
                                x + OFF_W + TYPE_W + 4.,
                                SEP_W - 8.,
                                y,
                                tr(separation_label(m.separation)),
                                separation_color(m.separation),
                            );
                            let vx = x + OFF_W + TYPE_W + SEP_W + 4.;
                            let vw = ((rect.right() - vx - 8.) * 0.5).max(80.);
                            draw_cell(&p, vx, vw - 4., y, &m.group1_display, TEXT);
                            draw_cell(&p, vx + vw + 4., vw - 4., y, &m.group2_display, TEXT);

                            if resp.clicked() {
                                self.selected_match = Some(match_id(m));
                                self.copied_note = None;
                            }
                        }
                    });
                }

                let selected_row = filtered
                    .iter()
                    .copied()
                    .find(|m| is_match(&self.selected_match, m))
                    .cloned();

                ui.separator();
                self.draw_footer(ui, selected_row.as_ref(), &mut action);
            });

        if rescan {
            self.pending_scan.invalidate();
            self.trigger_scan = true;
            self.error = None;
            self.copied_note = None;
            ctx.request_repaint();
        }
        if !open {
            self.reset();
        }
        action
    }

    fn draw_footer(
        &mut self,
        ui: &mut Ui,
        selected: Option<&OffsetCommonality>,
        action: &mut Option<CommonalityAction>,
    ) {
        let src = self.current_source().cloned();
        let pw = self.report.as_ref().map_or(8, |r| r.pointer_width);

        ui.horizontal_wrapped(|ui| {
            let cmp_hint = selected.and_then(|m| m.cmp_hint.as_deref());
            if ui
                .add_enabled(cmp_hint.is_some(), egui::Button::new(tr("Copy cmp")))
                .on_disabled_hover_text(tr(
                    "Needs a register as source and a constant value that fits in a cmp",
                ))
                .clicked()
                && let Some(hint) = cmp_hint
            {
                ui.ctx().copy_text(hint.to_owned());
                self.copied_note = Some(hint.to_owned());
            }

            let can_dissect = src.as_ref().is_some_and(|s| s.all_readable_pointers);
            if ui
                .add_enabled(can_dissect, egui::Button::new(tr("Dissect G1 vs G2")))
                .on_hover_text(tr(
                    "Open Structure Dissect comparing up to 2 Group 1 and 2 Group 2 base addresses side by side",
                ))
                .clicked()
                && let Some(s) = &src
            {
                let mut bases = Vec::new();
                for &b in s.group1_values.iter().take(2) {
                    if b != 0 && !bases.contains(&b) {
                        bases.push(b);
                    }
                }
                for &b in s.group2_values.iter().take(2) {
                    if b != 0 && !bases.contains(&b) {
                        bases.push(b);
                    }
                }
                if !bases.is_empty() {
                    *action = Some(CommonalityAction::DissectStructures(bases));
                }
            }

            let first_g1_field = selected.and_then(|m| {
                if m.offsets.len() != 1 {
                    return None;
                }
                let base = src.as_ref()?.group1_values.first().copied()?;
                base.checked_add_signed(m.offsets[0])
            });
            if ui
                .add_enabled(first_g1_field.is_some(), egui::Button::new(tr("Browse G1 field")))
                .clicked()
                && let (Some(addr), Some(m)) = (first_g1_field, selected)
            {
                *action = Some(CommonalityAction::BrowseMemory {
                    address: addr,
                    kind: kind_to_scan(m.kind, pw),
                });
            }

            if ui
                .add_enabled(selected.is_some(), egui::Button::new(tr("Copy")))
                .clicked()
                && let Some(m) = selected
            {
                let src_name = self.selected_source.as_deref().unwrap_or("Base");
                let text = format!(
                    "{src_name}{} ({})  G1: {}  |  G2: {}",
                    format_offsets(&m.offsets),
                    kind_label(m.kind),
                    m.group1_display,
                    m.group2_display
                );
                ui.ctx().copy_text(text);
                self.copied_note = Some(tr("Copied").into());
            }

            if let Some(hint) = cmp_hint {
                ui.separator();
                ui.label(RichText::new(hint).monospace().color(ACCENT));
            } else if let Some(note) = &self.copied_note {
                ui.separator();
                ui.colored_label(ACCENT, note);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_signed_hex_handles_positive_negative_and_prefix() {
        assert_eq!(parse_signed_hex(""), Some(0));
        assert_eq!(parse_signed_hex("0"), Some(0));
        assert_eq!(parse_signed_hex("100"), Some(0x100));
        assert_eq!(parse_signed_hex("+0x40"), Some(0x40));
        assert_eq!(parse_signed_hex("-100"), Some(-0x100));
        assert_eq!(parse_signed_hex("-0x20"), Some(-0x20));
        assert_eq!(parse_signed_hex("xyz"), None);
    }

    #[test]
    fn default_source_is_the_register_that_holds_the_base() {
        let reg = |name: &str, pointer: bool, value: u64| RegisterCommonality {
            name: name.into(),
            separation: None,
            all_readable_pointers: pointer,
            group1_values: vec![value],
            group2_values: vec![value + 0x100],
        };
        let base = reg("Base", true, 0x1000);
        let regs = [
            base.clone(),
            reg("RAX", true, 0x5000),
            reg("RDI", true, 0x1000),
        ];
        assert_eq!(best_source(&regs).unwrap().name, "RDI");
        assert_eq!(best_source(&regs[..2]).unwrap().name, "Base");
        assert!(best_source(&[]).is_none());
    }

    #[test]
    fn selection_tells_apart_two_types_at_the_same_offset() {
        let row = |kind| OffsetCommonality {
            offsets: vec![0x10],
            kind,
            separation: SeparationKind::BothConstant,
            group1_values: vec![1],
            group2_values: vec![2],
            group1_display: String::new(),
            group2_display: String::new(),
            cmp_hint: None,
        };
        let selected = Some(match_id(&row(CompareKind::Dword)));
        assert!(is_match(&selected, &row(CompareKind::Dword)));
        assert!(!is_match(&selected, &row(CompareKind::Byte)));
    }

    #[test]
    fn format_offsets_formats_single_and_chained() {
        assert_eq!(format_offsets(&[0x18]), "+18");
        assert_eq!(format_offsets(&[-0x10]), "-10");
        assert_eq!(format_offsets(&[0x08, 0x04]), "[+8]+4");
    }
}
