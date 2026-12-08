//! The update banner under the top bar, and the Updates part of Settings.

use std::sync::Arc;

use eframe::egui::{self, Color32, RichText, Ui};

use super::App;
use crate::config::Settings;
use crate::update::{Status, VERSION};
use crate::{fmt, theme};

const BANNER: Color32 = Color32::from_rgb(34, 30, 45);

fn mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1_048_576.0)
}

impl App {
    /// Call before the central panel, after the top bar.
    pub(super) fn update_banner(&mut self, ui: &mut Ui) {
        self.updater.auto.store(self.settings.update_check, std::sync::atomic::Ordering::Relaxed);
        self.updater.on_start.store(self.settings.update_on_start, std::sync::atomic::Ordering::Relaxed);
        let s = self.updater.status();
        let show = match &s {
            Status::Available(r) => fmt::now() >= self.settings.update_snooze && r.version != self.settings.update_skip,
            Status::Downloading { .. } | Status::DownloadFailed(_) => true,
            Status::Ready(_) => !self.update_hidden,
            _ => false,
        };
        if !show {
            return;
        }
        egui::Panel::top("update")
            .frame(egui::Frame::new().fill(BANNER).inner_margin(egui::Margin::symmetric(14, 6)))
            .show(ui, |ui| {
                let mut snooze = false;
                let mut skip = None;
                ui.horizontal(|ui| match &s {
                    Status::Available(r) => {
                        ui.label(RichText::new(format!("Ranked Stats {}", r.version)).font(theme::bold(14.0)));
                        ui.label(format!("is out. You're on {VERSION}."));
                        if !self.updater.can_install() {
                            ui.label(RichText::new("It was installed by a package manager, so update it there.").color(theme::DIM));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add(egui::Button::new(RichText::new("Skip this version").color(theme::DIM)).frame(false)).clicked() {
                                skip = Some(r.version.clone());
                            }
                            if ui.button("Later").on_hover_text("Hide this until tomorrow").clicked() {
                                snooze = true;
                            }
                            if self.updater.can_install() && ui.button(RichText::new("Update now").color(theme::TEXT)).clicked() {
                                let (u, r) = (self.updater.clone(), r.clone());
                                std::thread::spawn(move || u.download(r));
                            }
                            if !r.notes.is_empty() {
                                let label = if self.update_notes { "Hide notes" } else { "What's new" };
                                if ui.add(egui::Button::new(RichText::new(label).color(theme::ACCENT)).frame(false)).clicked() {
                                    self.update_notes = !self.update_notes;
                                }
                            }
                        });
                    }
                    Status::Downloading { release, got, total } => {
                        ui.label(format!("Downloading {}…", release.version));
                        let frac = if *total > 0 { *got as f32 / *total as f32 } else { 0.0 };
                        ui.add(egui::ProgressBar::new(frac).desired_width(200.0).desired_height(8.0).fill(theme::ACCENT));
                        if *total > 0 {
                            ui.label(RichText::new(format!("{} / {} MB", mb(*got), mb(*total))).size(12.0).color(theme::DIM));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Cancel").clicked() {
                                self.updater.cancel();
                            }
                        });
                    }
                    Status::DownloadFailed(e) => {
                        ui.label(RichText::new(format!("The update didn't install: {e}")).color(theme::BAD));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Close").clicked() {
                                self.updater.dismiss();
                            }
                            if ui.button("Try again").clicked() {
                                let u = self.updater.clone();
                                std::thread::spawn(move || u.check());
                            }
                        });
                    }
                    Status::Ready(r) => {
                        ui.label(RichText::new(format!("{} is downloaded and checked.", r.version)).color(theme::GOOD));
                        ui.label(RichText::new("Restarting stops overlays for a few seconds.").size(12.0).color(theme::DIM));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("When it next starts").on_hover_text("Installs the next time Ranked Stats opens").clicked() {
                                self.update_hidden = true;
                            }
                            if ui.button(RichText::new("Restart now").color(theme::TEXT)).clicked() && self.updater.restart() {
                                self.names.save_if_dirty();
                                std::process::exit(0);
                            }
                        });
                    }
                    _ => {}
                });
                if let Status::Available(r) = &s
                    && self.update_notes
                    && !r.notes.is_empty()
                {
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(&r.notes).color(theme::TEXT)).wrap());
                    });
                    ui.add_space(2.0);
                }
                if snooze || skip.is_some() {
                    if snooze {
                        self.settings.update_snooze = fmt::now() + 86400;
                    }
                    if let Some(v) = skip {
                        self.settings.update_skip = v;
                    }
                    self.settings.save();
                }
            });
    }

    /// The Updates row of the Settings grid.
    pub(super) fn update_settings(&mut self, ui: &mut Ui, draft: &mut Settings) {
        ui.label("Updates");
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(format!("Version {VERSION}"));
                let s = self.updater.status();
                let busy = matches!(s, Status::Checking | Status::Downloading { .. });
                if ui.add_enabled(!busy, egui::Button::new("Check now")).clicked() {
                    // asking again brings back a skipped or snoozed update
                    for st in [&mut self.settings, draft] {
                        st.update_skip.clear();
                        st.update_snooze = 0;
                    }
                    self.settings.save();
                    self.update_hidden = false;
                    let u = Arc::clone(&self.updater);
                    std::thread::spawn(move || u.check());
                }
                let (text, colour) = match &s {
                    Status::Idle => (String::new(), theme::DIM),
                    Status::Checking => ("Checking…".into(), theme::DIM),
                    Status::UpToDate => ("Up to date".into(), theme::GOOD),
                    Status::CheckFailed(e) => (format!("Couldn't check: {e}"), theme::BAD),
                    Status::Available(r) => (format!("{} is out", r.version), theme::ACCENT),
                    Status::Downloading { release, .. } => (format!("Downloading {}…", release.version), theme::DIM),
                    Status::DownloadFailed(e) => (format!("Didn't install: {e}"), theme::BAD),
                    Status::Ready(r) => (format!("{} installs when the app restarts", r.version), theme::GOOD),
                };
                if busy {
                    ui.spinner();
                }
                ui.add(egui::Label::new(RichText::new(text).size(12.0).color(colour)).truncate());
            });
            ui.checkbox(&mut draft.update_check, "Check for updates automatically");
            if self.updater.can_install() {
                ui.label(RichText::new("When there's an update").size(12.0).color(theme::DIM));
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut draft.update_on_start, false, "Ask me");
                    ui.selectable_value(&mut draft.update_on_start, true, "Install it the next time the app starts");
                });
            }
            ui.set_max_width(380.0);
            let mut note = if self.updater.can_install() {
                "Updates come from the GitHub releases, and their signature is checked before they're installed.".to_string()
            } else {
                "This copy was installed somewhere the app can't change (a package manager's folder), so it only says when there's an update.".to_string()
            };
            if let Some(t) = *self.updater.checked_at.lock().unwrap() {
                note.push_str(&format!(" Last checked {}.", fmt::date_time(t)));
            }
            ui.add(egui::Label::new(RichText::new(note).size(12.0).color(theme::DIM)).wrap());
        });
        ui.end_row();
    }
}
