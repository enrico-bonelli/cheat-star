//! Speed of the game's clocks. Changes run in a worker, because the first one
//! waits for the game to reach a safe place.
use super::*;
use cheat_star::scan::{MAX_SPEED, WritePolicy};
use egui::containers::menu::{MenuButton, MenuConfig};

const PRESETS: [f64; 6] = [0., 0.5, 1., 2., 5., 10.];

#[derive(Default)]
pub(super) struct Speed {
    /// The game that `current` belongs to.
    session: std::sync::Weak<Session>,
    /// `None` until read.
    current: Option<f64>,
    stale: bool,
    wanted: f64,
    change: Option<f64>,
    worker: crate::desktop::sampling::Pending<f64>,
    error: Option<String>,
}

impl Speed {
    /// Read the speed again, since something else may have changed it.
    pub(super) fn read_again(&mut self) {
        // A change by the user reads it anyway.
        if self.change.is_none() {
            self.worker.invalidate();
            self.stale = true;
        }
    }

    fn poll(&mut self, ctx: &egui::Context, session: &Arc<Session>) {
        if !std::ptr::eq(self.session.as_ptr(), Arc::as_ptr(session)) {
            self.session = Arc::downgrade(session);
            (self.current, self.change, self.error) = (None, None, None);
            self.worker.invalidate();
        }
        if self.current.is_some() && self.change.is_none() && !self.stale {
            return;
        }
        let change = self.change;
        let result = self.worker.poll(ctx, || {
            let session = session.clone();
            move || {
                if let Some(speed) = change {
                    session.set_speed_with_policy(speed, WritePolicy::CodePatch)?;
                }
                session.speed()
            }
        });
        if let Some(result) = result {
            self.change = None;
            self.stale = false;
            match result {
                Ok(speed) => {
                    self.current = Some(speed);
                    self.wanted = speed;
                }
                Err(e) => {
                    // Silent if nobody asked for another speed yet.
                    if change.is_some() {
                        self.error = Some(crate::desktop::i18n::engine(&e));
                    }
                    self.wanted = *self.current.get_or_insert(1.);
                }
            }
        }
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, session: &Arc<Session>, enabled: bool) {
        self.poll(ui.ctx(), session);
        let current = self.current.unwrap_or(1.);
        let title = format!("{} {current}×", tr("Speed"));
        let title = if current == 1. {
            RichText::new(title)
        } else {
            RichText::new(title).color(AMBER)
        };
        let writable = session.is_writable();
        // This scope cannot move to the next line by itself.
        let wide = egui::WidgetText::from(title.clone())
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Button,
            )
            .size()
            .x
            + 2. * ui.spacing().button_padding.x;
        if ui.available_size_before_wrap().x < wide {
            ui.end_row();
        }
        ui.add_enabled_ui(enabled && writable, |ui| {
            // Stay open while a speed is typed.
            let config =
                MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
            let (response, _) = MenuButton::new(title).config(config).ui(ui, |ui| {
                ui.set_width(220.);
                ui.label(tr("Speed of the game's clocks"));
                let mut change = None;
                ui.horizontal(|ui| {
                    for speed in PRESETS {
                        if ui.button(format!("{speed}×")).clicked() {
                            change = Some(speed);
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut self.wanted)
                            .range(0. ..=MAX_SPEED)
                            .speed(0.05)
                            .suffix("×"),
                    );
                    if ui.button(tr("Apply")).clicked() {
                        change = Some(self.wanted);
                    }
                });
                if change.is_some() && self.change.is_none() {
                    // Discard any in-flight initial speed probe so its reply
                    // cannot clear this user-requested speed change.
                    self.worker.invalidate();
                    (self.change, self.error) = (change, None);
                    ui.ctx().request_repaint();
                    ui.close();
                }
            });
            response.on_disabled_hover_text(tr("Enable writes to change the speed of the game."));
        });
        if self.change.is_some() {
            ui.spinner();
        }
        if let Some(error) = &self.error {
            ui.colored_label(Color32::LIGHT_RED, error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::tests::{click, frame, label};
    use crate::desktop::{App, style};
    use cheat_star::scan::Launched;

    #[test]
    fn choosing_a_speed_reports_what_happened() {
        let mut cmd = std::process::Command::new("sleep");
        let game = Launched::spawn(cmd.arg("30")).unwrap();
        let session = game.attach_writable_with_policy(WritePolicy::CodePatch);
        let ctx = egui::Context::default();
        style(&ctx);
        let mut app = App::default();
        app.scanner.selected = Some(game.process().clone());
        app.scanner.session = Some(Arc::new(session.unwrap()));
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Speed 1×");
        // A click on the number keeps the menu open.
        click(&ctx, &mut app, "×");
        let open = frame(&ctx, &mut app, vec![]);
        assert!(label(&open, "Apply").is_some());
        click(&ctx, &mut app, "2×");
        let started = Instant::now();
        while app.scanner.speed.error.is_none() {
            assert!(started.elapsed() < Duration::from_secs(5));
            frame(&ctx, &mut app, vec![]);
            thread::sleep(Duration::from_millis(5));
        }
        let error = app.scanner.speed.error.clone().unwrap();
        assert!(error.contains("Wine or Proton"), "{error}");
        assert_eq!(app.scanner.speed.current, Some(1.));
    }
}
