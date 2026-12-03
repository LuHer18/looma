//! `looma settings`: a small window to change the capture shortcuts.
//!
//! Click "Add", press the new shortcut, then "Save". While a shortcut is
//! being recorded the daemon's hotkeys are paused (SIGUSR1), so pressing a
//! current shortcut records it instead of starting a capture; SIGHUP makes
//! the daemon reload the config afterwards.

use std::str::FromStr;

use eframe::egui;
use global_hotkey::hotkey::HotKey;

use crate::config::{self, Action, Config};

pub fn run() -> Result<(), String> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(crate::icons::app_icon())
            .with_app_id(crate::login::BUNDLE_ID)
            .with_title("looma settings")
            .with_inner_size([600.0, 270.0])
            .with_resizable(false)
            .with_active(true),
        ..Default::default()
    };
    let cfg = config::load();
    eframe::run_native(
        "looma settings",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(Settings {
                saved: cfg.clone(),
                cfg,
                recording: None,
                message: None,
            }))
        }),
    )
    .map_err(|e| format!("settings: {e}"))
}

struct Settings {
    cfg: Config,
    saved: Config,
    /// The action a shortcut is being recorded for.
    recording: Option<Action>,
    /// Feedback line: (text, is_error).
    message: Option<(String, bool)>,
}

/// A bare key (no modifier) is only allowed for keys nobody types with:
/// function keys and Print Screen.
fn bare_key_allowed(key: &str) -> bool {
    key.eq_ignore_ascii_case("PrintScreen")
        || key
            .strip_prefix('F')
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

impl Settings {
    fn start_recording(&mut self, action: Action) {
        self.recording = Some(action);
        self.message = Some(("Press the new shortcut (Esc to cancel)".into(), false));
        crate::daemon::signal(libc::SIGUSR1);
    }

    fn stop_recording(&mut self) {
        if self.recording.take().is_some() {
            crate::daemon::signal(libc::SIGHUP);
        }
    }

    /// Handle key presses while recording.
    fn record(&mut self, ctx: &egui::Context) {
        let Some(action) = self.recording else { return };
        let pressed = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => Some((*key, *modifiers)),
                _ => None,
            })
        });
        let Some((key, m)) = pressed else { return };
        let any_mod = m.ctrl || m.alt || m.shift || m.mac_cmd;
        if key == egui::Key::Escape && !any_mod {
            self.stop_recording();
            self.message = None;
            return;
        }
        let name = key.name();
        if !any_mod && !bare_key_allowed(name) {
            self.message = Some((
                "Use at least one modifier (Cmd, Ctrl, Alt or Shift), or a function key".into(),
                true,
            ));
            return;
        }
        let cmd = cfg!(target_os = "macos") && m.mac_cmd;
        let Some(text) = config::shortcut_text(cmd, m.ctrl, m.alt, m.shift, name) else {
            self.message = Some((format!("{name} can't be a global shortcut"), true));
            return;
        };
        if let Some(other) = Action::ALL
            .into_iter()
            .find(|a| self.cfg.get(*a).iter().any(|s| config::same(s, &text)))
        {
            self.message = Some((format!("Already used for \"{}\"", other.label()), true));
            return;
        }
        self.cfg.get_mut(action).push(text);
        self.message = None;
        self.stop_recording();
    }

    fn save(&mut self, ctx: &egui::Context) {
        match config::save(&self.cfg) {
            Ok(()) => {
                self.saved = self.cfg.clone();
                if crate::daemon::signal(libc::SIGHUP) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else {
                    self.message = Some((
                        "Saved. Start `looma daemon` to use the shortcuts.".into(),
                        false,
                    ));
                }
            }
            Err(e) => self.message = Some((e, true)),
        }
    }
}

fn pretty(s: &str) -> String {
    HotKey::from_str(s)
        .map(|hk| config::display(&hk))
        .unwrap_or_else(|_| format!("{s} (invalid)"))
}

impl eframe::App for Settings {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.stop_recording();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.record(&ctx);
        egui::Frame::new().inner_margin(18.0).show(ui, |ui| {
            ui.heading("Capture shortcuts");
            ui.add_space(10.0);
            let mut remove = None;
            let mut add = None;
            egui::Grid::new("shortcuts")
                .num_columns(2)
                .spacing([18.0, 14.0])
                .show(ui, |ui| {
                    for action in Action::ALL {
                        ui.label(action.label());
                        ui.horizontal_wrapped(|ui| {
                            for (i, s) in self.cfg.get(action).iter().enumerate() {
                                egui::Frame::new()
                                    .fill(ui.visuals().widgets.inactive.bg_fill)
                                    .corner_radius(6)
                                    .inner_margin(egui::Margin::symmetric(8, 3))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(pretty(s));
                                            if ui.small_button("×").on_hover_text("Remove").clicked()
                                            {
                                                remove = Some((action, i));
                                            }
                                        });
                                    });
                            }
                            if self.recording == Some(action) {
                                ui.label(
                                    egui::RichText::new("Press keys…")
                                        .color(egui::Color32::from_rgb(110, 170, 255)),
                                );
                            } else if ui.button("+ Add").clicked() {
                                add = Some(action);
                            }
                        });
                        ui.end_row();
                    }
                });
            if let Some((action, i)) = remove {
                self.cfg.get_mut(action).remove(i);
            }
            if let Some(action) = add {
                self.stop_recording();
                self.start_recording(action);
            }

            ui.add_space(12.0);
            if let Some((text, error)) = &self.message {
                let color = if *error {
                    egui::Color32::from_rgb(255, 120, 110)
                } else {
                    ui.visuals().weak_text_color()
                };
                ui.label(egui::RichText::new(text).color(color));
            }
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(format!(
                    "Saved in {}. Keys like Print Screen that can't be recorded here can be added in that file.",
                    config::path().display()
                ))
                .small()
                .color(ui.visuals().weak_text_color()),
            );

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Reset to defaults").clicked() {
                    self.stop_recording();
                    self.cfg = Config::default();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let changed = self.cfg != self.saved;
                    if ui
                        .add_enabled(changed, egui::Button::new("Save"))
                        .clicked()
                    {
                        self.stop_recording();
                        self.save(&ctx);
                    }
                    if ui.button("Cancel").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_function_keys_may_be_bare() {
        assert!(bare_key_allowed("F13"));
        assert!(bare_key_allowed("PrintScreen"));
        assert!(!bare_key_allowed("A"));
        assert!(!bare_key_allowed("F"));
        assert!(!bare_key_allowed("Fx"));
    }
}
