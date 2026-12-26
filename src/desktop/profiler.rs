use super::*;
use cheat_star::lua::{LuaProfile, LuaProfiles};
use std::{io::Write, path::Path};

#[derive(Default)]
pub(super) struct ProfilePanel {
    pub history: LuaProfiles,
    // Pin an explicit selection even when the next timer pulse replaces it.
    selected: Option<Arc<LuaProfile>>,
    status: Option<String>,
}

fn label(p: &LuaProfile) -> String {
    let phase = match p.phase.as_str() {
        "timers" => tr("Timers"),
        "initialization" => tr("Initialization"),
        phase => phase,
    };
    let outcome = match p.outcome {
        "ok" => "OK",
        "timeout" => tr("Time limit"),
        "instruction_limit" => tr("Instruction limit"),
        "cancelled" => tr("Cancelled"),
        _ => tr("Error"),
    };
    format!("{phase} · {outcome} · {:.2} ms", p.elapsed_ms)
}

fn save_json(path: &Path, profile: &LuaProfile) -> Result<()> {
    let dir = path.parent().context("Missing directory")?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    writeln!(tmp, "{}", profile.to_json()?)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

impl ProfilePanel {
    pub fn show(&mut self, ui: &mut Ui) {
        egui::CollapsingHeader::new(tr("Lua profiler"))
            .id_salt("lua-profiler")
            .show(ui, |ui| {
                let snapshots = self.history.snapshots();
                let Some(latest) = snapshots
                    .iter()
                    .find(|p| p.phase != "timers")
                    .or(snapshots.first())
                else {
                    return;
                };
                let current = self.selected.as_ref().unwrap_or(latest);
                egui::ComboBox::from_id_salt("lua-profile-select")
                    .selected_text(label(current))
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(self.selected.is_none(), tr("Latest command"))
                            .clicked()
                        {
                            self.selected = None;
                            self.status = None;
                        }
                        for p in &snapshots {
                            let selected =
                                self.selected.as_ref().is_some_and(|s| Arc::ptr_eq(s, p));
                            if ui.selectable_label(selected, label(p)).clicked() {
                                self.selected = Some(p.clone());
                                self.status = None;
                            }
                        }
                    });
                let profile = self.selected.as_ref().unwrap_or(latest);
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button(tr("Copy JSON")).clicked() {
                        self.status = match profile.to_json() {
                            Ok(json) => {
                                ui.ctx().copy_text(json);
                                None
                            }
                            Err(e) => Some(e.to_string()),
                        };
                    }
                    if ui.small_button(tr("Export JSON")).clicked()
                        && let Some(mut path) = rfd::FileDialog::new()
                            .add_filter("JSON", &["json"])
                            .set_file_name("lua-profile.json")
                            .save_file()
                    {
                        if path.extension().is_none() {
                            path.set_extension("json");
                        }
                        self.status = Some(match save_json(&path, profile) {
                            Ok(()) => format!("{} · {}", tr("Profile saved"), path.display()),
                            Err(e) => format!("{} · {e:#}", tr("Error")),
                        });
                    }
                });
                if let Some(text) = &self.status {
                    ui.label(text);
                }
                let cpu =
                    |value: Option<f64>| value.map_or_else(|| "—".into(), |v| format!("{v:.3} ms"));
                let split = |user, kernel| {
                    format!(
                        "{} {} · CPU kernel {}",
                        tr("CPU user"),
                        cpu(user),
                        cpu(kernel)
                    )
                };
                ui.label(format!(
                    "{} {:.3} ms · CPU {}",
                    tr("Execution wall time"),
                    profile.execution_wall_ms,
                    cpu(profile.execution_cpu_ms)
                ));
                ui.label(split(
                    profile.execution_cpu_user_ms,
                    profile.execution_cpu_kernel_ms,
                ));
                ui.label(format!(
                    "{} {:.3} ms · {} {:.3} ms · {} {:.3} ms",
                    tr("Preparation"),
                    profile.preparation_ms,
                    tr("Dialog wait"),
                    profile.ui_wait_ms,
                    tr("Memory search"),
                    profile.search_ms
                ));
                if !profile.apis.is_empty() {
                    ui.small(tr(
                        "Inclusive times in ms. Percentages use execution wall time.",
                    ));
                }
                for row in &profile.apis {
                    ui.separator();
                    ui.strong(format!(
                        "{} · {:.2}% · {}×",
                        row.name, row.wall_percent, row.calls
                    ));
                    ui.label(format!(
                        "{} {:.4} · CPU {}",
                        tr("Total"),
                        row.total_ms,
                        cpu(row.cpu_ms)
                    ));
                    ui.label(split(row.cpu_user_ms, row.cpu_kernel_ms));
                    ui.label(format!(
                        "{} {:.6} · Max {:.6}",
                        tr("Mean"),
                        row.mean_ms,
                        row.max_ms
                    ));
                    let approx = if row.approximate_percentiles { "~" } else { "" };
                    ui.label(format!(
                        "{approx}P50 {:.6} · P95 {:.6} · P99 {:.6}",
                        row.p50_ms, row.p95_ms, row.p99_ms
                    ));
                }
            });
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::desktop::{
        i18n::{self, Language},
        style,
        tests::label as find_label,
    };
    use cheat_star::scan::Launched;
    use egui::{Event, OutputCommand, Pos2, RawInput, Rect, vec2};

    #[test]
    fn successful_profile_can_be_copied_and_saved_in_narrow_inspector() {
        let child = Launched::spawn(std::process::Command::new("sleep").arg("15")).unwrap();
        let mut panel = ProfilePanel::default();
        let _vm=PersistentLiveLua::start_profiled(
            Table::parse("<CheatTable><LuaScript>print('private text')</LuaScript><CheatEntries/></CheatTable>".into()).unwrap(),
            Arc::new(child.attach().unwrap()), WritePolicy::PrivateData, Duration::from_secs(2),
            None,None,panel.history.clone(),
        ).unwrap();
        let profile = panel.history.snapshots()[0].clone();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("selected profile.json");
        save_json(&path, &profile).unwrap();
        let saved = std::fs::read_to_string(path).unwrap();
        assert_eq!(saved.trim(), profile.to_json().unwrap());
        assert!(!saved.contains("private text"));
        let ctx = Context::default();
        style(&ctx);
        let mut draw = |events| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(330., 480.))),
                predicted_dt: 0.1,
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                i18n::with_language(Language::Italian, || panel.show(ui))
            });
            out.textures_delta.clear();
            out
        };
        let mut press = |text| {
            draw(vec![]);
            let pos = find_label(&draw(vec![]), text).unwrap_or_else(|| panic!("missing {text}"));
            let pointer = |pressed| {
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            };
            draw(pointer(true));
            draw(pointer(false))
        };
        press("Profiler Lua");
        let out = press("Copia JSON");
        assert!(find_label(&out, "Esporta JSON").is_some());
        assert!(
            out.platform_output
                .commands
                .iter()
                .any(|c| matches!(c,OutputCommand::CopyText(t) if t==saved.trim()))
        );
    }
}
