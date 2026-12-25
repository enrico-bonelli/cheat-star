//! Sample just the visible rows. Scan snapshots remain immutable for refinement and undo.
use super::*;
use cheat_star::scan::Watch;
use std::{ops::Range, sync::Weak};

#[derive(Default)]
pub(in crate::desktop) struct VisibleValues {
    snapshot: Weak<Snapshot>,
    rows: Range<usize>,
    pending: super::super::sampling::Pending<Vec<Option<String>>>,
    values: Vec<Option<String>>,
    last: Option<Instant>,
}

impl VisibleValues {
    pub fn invalidate(&mut self) {
        self.pending.invalidate();
        self.values.clear();
        self.last = None;
    }

    pub fn sample(
        &mut self,
        ctx: &egui::Context,
        session: Option<&Arc<Session>>,
        snapshot: &Arc<Snapshot>,
        rows: Range<usize>,
    ) {
        const INTERVAL: Duration = Duration::from_secs(1);
        let Some(session) = session else {
            self.invalidate();
            return;
        };
        let key = Arc::downgrade(snapshot);
        if !key.ptr_eq(&self.snapshot) || self.rows != rows {
            self.invalidate();
            self.snapshot = key;
            self.rows = rows.clone();
        }
        if let Some(t) = self.last
            && t.elapsed() < INTERVAL
        {
            ctx.request_repaint_after(INTERVAL.saturating_sub(t.elapsed()));
            return;
        }
        let Some(result) = self.pending.poll(ctx, || {
            let session = session.clone();
            let plans: Vec<Watch> = rows
                .take(watch::LIMIT)
                .filter_map(|i| snapshot.record(i, String::new()).map(|r| r.address.into()))
                .collect();
            move || {
                let readings =
                    session.observe(&plans.iter().collect::<Vec<_>>(), &Default::default())?;
                Ok(readings
                    .into_iter()
                    .map(|r| r.ok().map(|v| v.value))
                    .collect())
            }
        }) else {
            return;
        };
        self.values = result.unwrap_or_default();
        self.last = Some(Instant::now());
        ctx.request_repaint_after(INTERVAL);
    }

    pub fn value(&self, index: usize) -> &str {
        if self.last.is_none() {
            return "…";
        }
        self.values
            .get(index - self.rows.start)
            .and_then(|v| v.as_deref())
            .unwrap_or("—")
    }
}

pub(super) fn button(ui: &mut Ui, current: &str, scanned: &str, editable: bool) -> egui::Response {
    let tint = if matches!(current, "…" | "—") {
        MUTED
    } else if current == scanned {
        ACCENT
    } else {
        AMBER
    };
    let value = RichText::new(current.replace(['\r', '\n'], " "))
        .monospace()
        .color(tint);
    let hint = if editable {
        "Change value"
    } else {
        "Browse memory"
    };
    ui.add_sized(
        vec2(ui.available_width(), 28.),
        Button::new(value).frame(false).truncate(),
    )
    .on_hover_text(format!("{} · {}", current, tr(hint)))
}
