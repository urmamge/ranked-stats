//! STREAM › one page per OBS overlay: player, what to show, time span, look, when it shows,
//! and the URL for OBS. The preview draws the same numbers OBS gets.

use std::collections::HashMap;
use std::time::Duration;

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Sense, Stroke, Ui, vec2};

use super::{App, Page, SearchBox};
use crate::overlay::engine::{EngineCfg, Payload, Tick};
use crate::overlay::{Colours, Compare, FONTS, Idle, Item, Layout, Mix, OverlayConfig, PeakSpan, Source, Span, instances, palette};
use crate::theme;

#[derive(Default)]
pub(super) struct OverlayView {
    search: SearchBox,
    typing: bool,
    skins: HashMap<String, Vec<[u8; 3]>>,
    copied: Option<std::time::Instant>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn mss(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// "#rrggbb" or "rgba(r,g,b,a)".
fn css(s: &str) -> Color32 {
    if let Some(h) = s.strip_prefix('#')
        && h.len() == 6
    {
        let v = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0);
        return Color32::from_rgb(v(0), v(2), v(4));
    }
    if let Some(inner) = s.strip_prefix("rgba(").and_then(|x| x.strip_suffix(')')) {
        let p: Vec<f32> = inner.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if p.len() == 4 {
            return Color32::from_rgba_unmultiplied(p[0] as u8, p[1] as u8, p[2] as u8, (p[3] * 255.0) as u8);
        }
    }
    Color32::WHITE
}

/// A ticking value now, and its colour.
fn ticked(value: &str, colour: &str, tick: &Option<Tick>, bad: &str) -> (String, Color32) {
    match tick {
        Some(t) => {
            let v = t.base + (now_ms() - t.at).max(0) as u64;
            let c = if t.avg.is_some_and(|a| v > a) { css(bad) } else { css(colour) };
            (mss(v), c)
        }
        None => (value.to_string(), css(colour)),
    }
}

impl App {
    pub(super) fn engine_cfg(&self) -> EngineCfg {
        EngineCfg {
            overlays: self.settings.overlays.clone(),
            default_player: self.settings.default_player.clone(),
            key: self.settings.private_key.clone(),
            public_rules: Some(self.settings.public_rules),
            private_rules: Some(self.settings.private_rules),
            include_casual: self.settings.include_casual,
            season: self.current_season(),
            compare_season: self.compare_season(),
            ranked_dirs: self.settings.ranked_dirs.clone(),
        }
    }

    pub(super) fn add_overlay(&mut self) {
        let id = self.settings.overlays.iter().map(|o| o.id).max().unwrap_or(0) + 1;
        self.settings.overlays.push(OverlayConfig { id, name: format!("Overlay {id}"), ..OverlayConfig::default() });
        self.settings.save();
        self.page = Page::Overlay(id);
    }

    pub(super) fn overlay_page(&mut self, ui: &mut Ui, id: u32) {
        let Some(idx) = self.settings.overlays.iter().position(|o| o.id == id) else {
            self.page = Page::Overview;
            return;
        };
        ui.ctx().request_repaint_after(Duration::from_millis(200));
        // unticked boxes would vanish into the cards otherwise
        ui.visuals_mut().widgets.inactive.bg_fill = theme::BORDER;
        let before = self.settings.overlays[idx].clone();
        let mut o = before.clone();
        let payload = self.engine.out.lock().unwrap().get(&id).cloned();
        let status = self.engine.status.lock().unwrap().clone();
        let mut delete = false;

        // name, player, delete, showing or not (wraps onto two lines in a narrow window)
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Name").color(theme::DIM));
            ui.add(egui::TextEdit::singleline(&mut o.name).desired_width(160.0).font(theme::bold(16.0)));
            ui.add_space(12.0);
            ui.label(RichText::new("Player").color(theme::DIM));
            let default_label = match self.settings.default_player.trim() {
                "" => "Default player (none set)".to_string(),
                p => format!("Default player ({p})"),
            };
            let shown = o.player.clone().unwrap_or_else(|| default_label.clone());
            egui::ComboBox::from_id_salt("ov-player").selected_text(shown).width(220.0).show_ui(ui, |ui| {
                if ui.selectable_label(o.player.is_none(), &default_label).clicked() {
                    o.player = None;
                    self.ov.typing = false;
                }
                for f in &self.settings.favourites {
                    if ui.selectable_label(o.player.as_deref() == Some(f.name.as_str()), &f.name).clicked() {
                        o.player = Some(f.name.clone());
                        self.ov.typing = false;
                    }
                }
                if ui.selectable_label(self.ov.typing, "Someone else…").clicked() {
                    self.ov.typing = true;
                }
            });
            if self.ov.typing {
                let mut sb = std::mem::take(&mut self.ov.search);
                if let Some(name) = self.search_widget(ui, &mut sb, "ov-search", "Type a name", false) {
                    o.player = Some(name);
                    self.ov.typing = false;
                    sb = SearchBox::default();
                }
                self.ov.search = sb;
            }
            ui.add_space(12.0);
            {
                let (text, fill, col) = match &payload {
                    Some(p) if p.visible => ("Showing in OBS".to_string(), Color32::from_rgb(31, 42, 34), theme::GOOD),
                    Some(p) => (p.note.clone(), Color32::from_rgb(42, 36, 30), theme::WARN),
                    None => ("Starting…".to_string(), theme::CARD, theme::DIM),
                };
                egui::Frame::new().fill(fill).corner_radius(12).inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(text).size(12.5).color(col)).extend());
                });
                if ui.button(RichText::new("Delete overlay").color(theme::BAD)).clicked() {
                    delete = true;
                }
            }
        });
        ui.add_space(10.0);

        let height = (ui.ctx().content_rect().height() - 200.0).max(300.0);
        // side by side when there's room, otherwise the settings go under the preview
        let wide = ui.available_width() >= 900.0;
        let layout = if wide { egui::Layout::left_to_right(egui::Align::Min) } else { egui::Layout::top_down(egui::Align::Min) };
        ui.with_layout(layout, |ui| {
            // left: preview, when it shows, OBS, live data
            ui.vertical(|ui| {
                ui.set_width(if wide { (ui.available_width() - 440.0).max(360.0) } else { ui.available_width() });
                egui::ScrollArea::vertical().id_salt("ov-left").max_height(if wide { height } else { f32::INFINITY }).auto_shrink([false, true]).show(ui, |ui| {
                    card(ui, "Preview", |ui| {
                        egui::Frame::new().fill(Color32::from_rgb(38, 38, 43)).corner_radius(8).inner_margin(Margin::same(24)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.set_min_height(160.0);
                            ui.horizontal(|ui| match &payload {
                                Some(p) if !p.cells.is_empty() || !p.rows.is_empty() => self.draw_payload(ui, p),
                                Some(p) => {
                                    ui.label(RichText::new(&p.note).color(theme::DIM));
                                }
                                None => {
                                    ui.spinner();
                                }
                            });
                        });
                        ui.label(RichText::new("Real numbers for the player and time span picked. Live parts show once a match is running.").size(12.0).color(theme::DIM));
                    });
                    card(ui, "When it shows", |ui| {
                        ui.checkbox(&mut o.only_ranked, "Only while MCSR Ranked is open");
                        let st = &status.ranked;
                        let names: Vec<String> = st.dirs.iter().map(|d| instances::name(d)).collect();
                        let line = if names.is_empty() {
                            "No MCSR Ranked instance found. Add its folder in Settings.".to_string()
                        } else {
                            match &st.open {
                                Some(d) => format!("Watching {} · {} is open", names.join(", "), instances::name(d)),
                                None => format!("Watching {} · closed", names.join(", ")),
                            }
                        };
                        ui.label(RichText::new(line).size(12.5).color(if st.open.is_some() { theme::GOOD } else { theme::DIM }));
                        if !st.no_hermes.is_empty() {
                            let n: Vec<String> = st.no_hermes.iter().map(|d| instances::name(d)).collect();
                            ui.label(RichText::new(format!("Can't tell when {} is open (no Hermes mod)", n.join(", "))).size(12.0).color(theme::WARN));
                        }
                        if o.has_live() {
                            ui.add_space(4.0);
                            ui.label("Between matches");
                            ui.horizontal_wrapped(|ui| {
                                ui.selectable_value(&mut o.idle, Idle::Averages, "Show averages and PB");
                                ui.selectable_value(&mut o.idle, Idle::HideLive, "Hide the live parts");
                                ui.selectable_value(&mut o.idle, Idle::Hide, "Hide the overlay");
                            });
                        }
                    });
                    card(ui, "Add it to OBS", |ui| {
                        let port = match &status.server {
                            Some(Ok(p)) => *p,
                            _ => self.settings.overlay_port,
                        };
                        let url = format!("http://localhost:{port}/overlay/{}", o.id);
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut url.clone()).desired_width(300.0).font(egui::TextStyle::Monospace));
                            if ui.button("Copy URL").clicked() {
                                ui.ctx().copy_text(url.clone());
                                self.ov.copied = Some(std::time::Instant::now());
                            }
                            if ui.button("Open in browser").clicked() {
                                crate::platform::open(&url);
                            }
                            if self.ov.copied.is_some_and(|t| t.elapsed().as_secs() < 3) {
                                ui.label(RichText::new("Copied").color(theme::GOOD));
                            }
                        });
                        let n = payload.as_ref().map(|p| p.cells.len().max(1)).unwrap_or(3) as f32;
                        let rows = payload.as_ref().map(|p| p.rows.len().max(1)).unwrap_or(5) as f32;
                        let (w, h) = match o.layout {
                            Layout::Pill => (110.0 + 96.0 * n, 80.0),
                            Layout::List => (260.0, 70.0 + 25.0 * rows),
                            Layout::Strip => (60.0 + 115.0 * n, 48.0),
                        };
                        // the page measures itself once OBS (or a browser) has it open
                        let measured = self.engine.measured.lock().unwrap().get(&o.id).copied();
                        let (w, h) = match measured {
                            Some((mw, mh)) => (mw as f32 + 4.0, mh as f32 + 4.0),
                            None => (w * o.size, h * o.size),
                        };
                        ui.label(
                            RichText::new(format!(
                                "In OBS: Sources › + › Browser, paste the URL, width {} and height {}{}. If the box is smaller the overlay shrinks to fit rather than getting cut off. Each overlay has its own URL.",
                                w.round(),
                                h.round(),
                                if measured.is_some() { " (measured from the overlay itself)" } else { " (a guess until the overlay is open in OBS)" }
                            ))
                            .size(12.5)
                            .color(theme::DIM),
                        );
                        if let Some(Err(e)) = &status.server {
                            ui.label(RichText::new(e).color(theme::BAD));
                        }
                    });
                    if o.has_live() {
                        card(ui, "Live data", |ui| {
                            let me = o.player.as_ref().is_none_or(|p| p.eq_ignore_ascii_case(&self.settings.default_player));
                            if self.settings.private_key.trim().is_empty() {
                                ui.label("No private key yet, so only ranked matches you stream publicly are followed (and only their latest event).");
                                ui.label(RichText::new("In MCSR Ranked: Profile › Settings › Generate & Copy API Private Key, then paste it in Settings here.").size(12.5).color(theme::DIM));
                            } else if status.key_ok == Some(false) {
                                ui.label(RichText::new(format!("MCSR Ranked turned the private key down: {}", status.key_error.clone().unwrap_or_default())).color(theme::BAD));
                            } else if !me {
                                ui.label("The private key only covers your own matches, so this player's live matches come from the public feed (ranked matches they stream).");
                            } else {
                                let name = o.player.clone().unwrap_or_else(|| self.settings.default_player.clone()).to_lowercase();
                                let msg = status.live.get(&name).cloned().unwrap_or_else(|| "Waiting for MCSR Ranked to open".into());
                                ui.label(RichText::new(msg).color(theme::GOOD));
                            }
                        });
                    }
                });
            });
            ui.add_space(12.0);
            // right: the settings
            ui.vertical(|ui| {
                ui.set_width(if wide { 420.0 } else { ui.available_width() });
                egui::ScrollArea::vertical().id_salt("ov-right").max_height(if wide { height } else { f32::INFINITY }).auto_shrink([false, true]).show(ui, |ui| {
                    ui.visuals_mut().widgets.inactive.bg_fill = theme::BORDER;
                    card(ui, "Layout", |ui| {
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut o.layout, Layout::Pill, "A · Pill");
                            ui.selectable_value(&mut o.layout, Layout::List, "B · List");
                            ui.selectable_value(&mut o.layout, Layout::Strip, "C · Strip");
                        });
                    });
                    card(ui, "What to show", |ui| {
                        dim(ui, "LIVE RUN");
                        let mut live = vec![Item::Split];
                        if o.has(Item::Split) || o.has(Item::Splits) {
                            live.push(Item::AvgUnder);
                        }
                        live.extend([Item::Run, Item::Last]);
                        if o.layout == Layout::List {
                            live.push(Item::Splits);
                        }
                        chips(ui, &mut o, &live);
                        if o.has(Item::Split) || o.has(Item::Last) || o.has(Item::Splits) {
                            ui.indent("cmp", |ui| {
                                dim(ui, "Compare the live split with");
                                ui.horizontal_wrapped(|ui| {
                                    ui.selectable_value(&mut o.compare, Compare::Average, "My average");
                                    ui.selectable_value(&mut o.compare, Compare::Median, "My median");
                                    ui.selectable_value(&mut o.compare, Compare::Best, "My best");
                                    ui.selectable_value(&mut o.compare, Compare::Rank, "Players at my rank");
                                });
                            });
                        }
                        ui.add_space(4.0);
                        dim(ui, "STATS");
                        chips(ui, &mut o, &Item::STATS);
                        if o.has(Item::Peak) {
                            ui.indent("peak", |ui| {
                                ui.horizontal(|ui| {
                                    dim(ui, "Peak Elo from");
                                    ui.selectable_value(&mut o.peak, PeakSpan::Season, "This season");
                                    ui.selectable_value(&mut o.peak, PeakSpan::Lifetime, "Lifetime");
                                });
                            });
                        }
                        let order: Vec<Item> = o.items.iter().copied().filter(|i| *i != Item::AvgUnder).collect();
                        if order.len() > 1 {
                            ui.add_space(4.0);
                            ui.collapsing("Order", |ui| {
                                let mut swap: Option<(usize, usize)> = None;
                                for (i, it) in order.iter().enumerate() {
                                    ui.horizontal(|ui| {
                                        if ui.add_enabled(i > 0, egui::Button::new("↑").small()).clicked() {
                                            swap = Some((i, i - 1));
                                        }
                                        if ui.add_enabled(i + 1 < order.len(), egui::Button::new("↓").small()).clicked() {
                                            swap = Some((i, i + 1));
                                        }
                                        ui.label(it.label());
                                    });
                                }
                                if let Some((a, b)) = swap {
                                    let pa = o.items.iter().position(|x| *x == order[a]).unwrap();
                                    let pb = o.items.iter().position(|x| *x == order[b]).unwrap();
                                    o.items.swap(pa, pb);
                                }
                            });
                        }
                    });
                    card(ui, "Time span", |ui| {
                        dim(ui, "For this overlay only; the period in the top bar doesn't change it.");
                        ui.horizontal_wrapped(|ui| {
                            for s in Span::ALL {
                                ui.selectable_value(&mut o.span, s, s.label());
                            }
                        });
                        if o.span == Span::Session {
                            dim(ui, "A session starts when you open MCSR Ranked.");
                        }
                        ui.horizontal_wrapped(|ui| {
                            ui.selectable_value(&mut o.source, Source::Ranked, "Ranked");
                            ui.selectable_value(&mut o.source, Source::Private, "Private rooms");
                            ui.selectable_value(&mut o.source, Source::Both, "Both");
                        });
                    });
                    card(ui, "Look", |ui| {
                        ui.checkbox(&mut o.head, "Skin head");
                        ui.label("Colours");
                        let is_skin = matches!(o.colours, Colours::Skin(_));
                        let is_custom = matches!(o.colours, Colours::Custom { .. });
                        ui.horizontal(|ui| {
                            if ui.selectable_label(o.colours == Colours::Default, "Default black").clicked() {
                                o.colours = Colours::Default;
                            }
                            if ui.selectable_label(is_skin, "From my skin").clicked() && !is_skin {
                                o.colours = Colours::Skin(Mix::Bold);
                            }
                            if ui.selectable_label(is_custom, "Custom").clicked() && !is_custom {
                                o.colours = Colours::Custom { bg: [20, 16, 24], text: [255, 255, 255], label: [170, 140, 255] };
                            }
                        });
                        if let Colours::Skin(mix) = o.colours {
                            let uuid = payload.as_ref().map(|p| p.uuid.clone()).unwrap_or_default();
                            let cols = self.skin_colours(&uuid);
                            ui.indent("skin", |ui| {
                                ui.horizontal(|ui| {
                                    dim(ui, "Your skin's colours");
                                    for c in &cols {
                                        swatch(ui, Color32::from_rgb(c[0], c[1], c[2]));
                                    }
                                });
                                ui.horizontal(|ui| {
                                    for (m, label) in [(Mix::Bold, "Bold"), (Mix::Muted, "Muted"), (Mix::Light, "Light")] {
                                        let sc = palette::skin_scheme(&cols, m);
                                        ui.horizontal(|ui| {
                                            swatch(ui, Color32::from_rgb(sc.bg[0], sc.bg[1], sc.bg[2]));
                                            if ui.selectable_label(mix == m, label).clicked() {
                                                o.colours = Colours::Skin(m);
                                            }
                                        });
                                    }
                                });
                                dim(ui, "Follows your skin: change skin and the colours change too.");
                            });
                        }
                        if let Colours::Custom { bg, text, label } = &mut o.colours {
                            ui.indent("custom", |ui| {
                                for (name, c) in [("Background", bg), ("Text", text), ("Labels", label)] {
                                    ui.horizontal(|ui| {
                                        ui.color_edit_button_srgb(c);
                                        ui.label(name);
                                    });
                                }
                            });
                        }
                        ui.horizontal(|ui| {
                            ui.label("See-through");
                            let mut op = o.opacity as f32;
                            ui.add(egui::Slider::new(&mut op, 30.0..=100.0).suffix("%").integer());
                            o.opacity = op as u8;
                        });
                        ui.horizontal(|ui| {
                            ui.label("Size");
                            for (v, l) in [(0.8, "Small"), (1.0, "Medium"), (1.3, "Large")] {
                                if ui.selectable_label((o.size - v).abs() < 0.01, l).clicked() {
                                    o.size = v;
                                }
                            }
                        });
                        dim(ui, "Size makes the whole overlay bigger or smaller. Font size below only changes the text (and skin head); the box grows to fit.");
                        ui.separator();
                        let preset = FONTS.iter().any(|f| f.0 == o.font);
                        ui.horizontal(|ui| {
                            ui.label("Font");
                            let shown = if preset { o.font.clone() } else { "Other (on this PC)".to_string() };
                            egui::ComboBox::from_id_salt("ov-font").selected_text(shown).width(200.0).show_ui(ui, |ui| {
                                for (name, google) in FONTS {
                                    let label = if google.is_none() { format!("{name} (Windows)") } else { name.to_string() };
                                    if ui.selectable_label(o.font == name, label).clicked() {
                                        o.font = name.to_string();
                                    }
                                }
                                if ui.selectable_label(!preset, "Other (a font on this PC)…").clicked() && preset {
                                    o.font = String::new();
                                }
                            });
                        });
                        if !preset {
                            ui.horizontal(|ui| {
                                ui.label("Font name");
                                ui.add(egui::TextEdit::singleline(&mut o.font).hint_text("e.g. Minecraft").desired_width(200.0));
                            });
                            dim(ui, if cfg!(windows) {
                                "Exactly as Windows names it (Settings › Personalisation › Fonts). OBS can only use fonts installed on this PC."
                            } else {
                                "Exactly as the font is named (fc-list : family). OBS can only use fonts installed on this PC."
                            });
                        }
                        ui.horizontal(|ui| {
                            ui.label("Font size");
                            let mut pct = (o.font_scale * 100.0).round();
                            ui.add(egui::Slider::new(&mut pct, 70.0..=180.0).suffix("%").integer());
                            o.font_scale = pct / 100.0;
                        });
                        ui.horizontal(|ui| {
                            ui.label("Numbers");
                            ui.selectable_value(&mut o.number_weight, 400, "Regular");
                            ui.selectable_value(&mut o.number_weight, 600, "Semi-bold");
                            ui.selectable_value(&mut o.number_weight, 700, "Bold");
                        });
                        ui.checkbox(&mut o.caps, "Labels in capitals");
                        dim(ui, "The preview here uses the app's own font; OBS shows the one picked.");
                    });
                    card(ui, "Edit CSS", |ui| {
                        dim(ui, "For full control: your CSS goes after the overlay's own, so it can change anything. It shows in OBS and the browser (Open in browser to check), not in this preview.");
                        ui.add(
                            egui::TextEdit::multiline(&mut o.css)
                                .code_editor()
                                .desired_rows(8)
                                .desired_width(f32::INFINITY)
                                .hint_text(".val { text-shadow: 0 1px 3px #000; }\n.pill { border: 2px solid #ffffff55; }"),
                        );
                        ui.horizontal(|ui| {
                            if ui.add_enabled(!o.css.is_empty(), egui::Button::new("Clear")).clicked() {
                                o.css.clear();
                            }
                        });
                        ui.collapsing("What to target", |ui| {
                            egui::Grid::new("css-classes").num_columns(2).spacing([14.0, 3.0]).show(ui, |ui| {
                                for (sel, what) in [
                                    ("#root", "everything (also --fs: font size, --wv: number weight)"),
                                    (".pill  .list  .strip", "the box, one per layout"),
                                    ("img", "the skin head"),
                                    (".cell  .cell.big", "a block in the pill (the first is .big)"),
                                    (".lab", "pill labels"),
                                    (".val", "pill numbers"),
                                    (".sub", "small text under a number"),
                                    (".line  .sline", "dividers (pill, strip)"),
                                    (".slab  .sval", "strip labels and numbers"),
                                    (".hdr  .ttl", "list header and player name"),
                                    (".row  .row.cur", "list lines (.cur = the split you're in)"),
                                    (".nm  .v  .dl  .dot", "list line: name, value, difference, split colour dot"),
                                    (".tick", "timers that tick"),
                                ] {
                                    ui.label(RichText::new(sel).monospace().color(theme::ACCENT));
                                    ui.label(RichText::new(what).size(12.5));
                                    ui.end_row();
                                }
                            });
                        });
                    });
                });
            });
        });

        if delete {
            self.settings.overlays.remove(idx);
            self.settings.save();
            self.page = match self.settings.overlays.first() {
                Some(f) => Page::Overlay(f.id),
                None => Page::Overview,
            };
            return;
        }
        if o != before {
            // its size changes with the settings: measure again
            self.engine.measured.lock().unwrap().remove(&id);
            self.settings.overlays[idx] = o;
            self.settings.save();
        }
    }

    fn skin_colours(&mut self, uuid: &str) -> Vec<[u8; 3]> {
        if uuid.is_empty() {
            return vec![];
        }
        if let Some(c) = self.ov.skins.get(uuid).filter(|c| !c.is_empty()) {
            return c.clone();
        }
        let cols = std::fs::read(crate::config::cache_dir().join("heads2").join(format!("{uuid}.png"))).map(|b| palette::colours(&b)).unwrap_or_default();
        self.ov.skins.insert(uuid.to_string(), cols.clone());
        cols
    }

    /// The overlay as OBS shows it.
    fn draw_payload(&mut self, ui: &mut Ui, p: &Payload) {
        let sc = &p.scheme;
        let k = p.size;
        // text and heads follow the font size too (the box grows round them, as in OBS)
        let t = p.size * p.font_scale;
        let bg = Color32::from_rgba_unmultiplied(sc.bg[0], sc.bg[1], sc.bg[2], (p.opacity * 255.0) as u8);
        let line = css(&sc.line);
        let vline = |ui: &mut Ui, h: f32| {
            let (r, _) = ui.allocate_exact_size(vec2(1.0, h * k), Sense::hover());
            ui.painter().rect_filled(r, 0.0, line);
        };
        let show_head = !p.head.is_empty() && !p.uuid.is_empty();
        match p.layout {
            "pill" => {
                egui::Frame::new().fill(bg).corner_radius(CornerRadius::same((32.0 * k) as u8)).inner_margin(Margin { left: ((if show_head { 12.0 } else { 20.0 }) * k) as i8, right: (18.0 * k) as i8, top: 0, bottom: 0 }).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(12.0 * k, 0.0);
                    ui.horizontal(|ui| {
                        ui.set_min_height(64.0 * k);
                        if show_head {
                            self.heads.show(ui, &p.uuid, 40.0 * t);
                        }
                        for (i, c) in p.cells.iter().enumerate() {
                            if i > 0 {
                                vline(ui, 38.0);
                            }
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                if i == 0 {
                                    ui.set_min_width(58.0 * t);
                                }
                                ui.label(RichText::new(if p.caps { &c.label } else { &c.name }).font(theme::bold(10.0 * t)).color(css(&sc.label)));
                                let (v, col) = ticked(&c.value, &c.colour, &c.tick, &sc.bad);
                                ui.label(RichText::new(v).font(theme::bold(if i == 0 { 24.0 } else { 16.0 } * t)).color(col));
                                if !c.sub.is_empty() {
                                    ui.label(RichText::new(&c.sub).size(11.0 * t).color(css(&sc.dim)));
                                }
                            });
                        }
                    });
                });
            }
            "list" => {
                egui::Frame::new().fill(bg).corner_radius(CornerRadius::same((16.0 * k) as u8)).inner_margin(Margin::same((10.0 * k) as i8)).show(ui, |ui| {
                    // the preview is in a horizontal row, which the rows here would follow
                    ui.vertical(|ui| {
                        ui.set_width(220.0 * k);
                        ui.spacing_mut().item_spacing = vec2(7.0 * k, 3.0 * k);
                        ui.horizontal(|ui| {
                            if show_head {
                                self.heads.show(ui, &p.uuid, 24.0 * t);
                            }
                            ui.label(RichText::new(&p.name).font(theme::bold(15.0 * t)).color(css(&sc.text)));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(RichText::new(&p.span).size(11.0 * t).color(css(&sc.dim)));
                            });
                        });
                        for r in &p.rows {
                            let fill = if r.current { css(&sc.hi) } else { Color32::TRANSPARENT };
                            egui::Frame::new().fill(fill).corner_radius(8).inner_margin(Margin::symmetric((6.0 * k) as i8, (2.0 * k) as i8)).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    if !r.dot.is_empty() {
                                        let (rect, _) = ui.allocate_exact_size(vec2(6.0 * k, 6.0 * k), Sense::hover());
                                        ui.painter().circle_filled(rect.center(), 3.0 * k, css(&r.dot));
                                    }
                                    let nc = if r.name_colour.is_empty() { css(&sc.dim) } else { css(&r.name_colour) };
                                    let name = RichText::new(&r.name).size(12.5 * t).color(nc);
                                    ui.label(if r.current { name.strong() } else { name });
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 0.0;
                                            ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                                                let (v, col) = ticked(&r.value, &r.colour, &r.tick, &sc.bad);
                                                ui.label(RichText::new(v).font(theme::bold(if r.current { 15.0 } else { 12.5 } * t)).color(col));
                                                if !r.sub.is_empty() {
                                                    ui.label(RichText::new(&r.sub).size(10.0 * t).color(css(&sc.dim)));
                                                }
                                            });
                                        });
                                        if !r.delta.is_empty() {
                                            ui.label(RichText::new(&r.delta).size(11.0 * t).color(css(&r.delta_colour)));
                                        }
                                    });
                                });
                            });
                        }
                    });
                });
            }
            _ => {
                egui::Frame::new().fill(bg).corner_radius(CornerRadius::same((17.0 * k) as u8)).inner_margin(Margin { left: ((if show_head { 8.0 } else { 14.0 }) * k) as i8, right: (14.0 * k) as i8, top: 0, bottom: 0 }).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0 * k, 0.0);
                    ui.horizontal(|ui| {
                        ui.set_min_height(34.0 * k);
                        if show_head {
                            self.heads.show(ui, &p.uuid, 20.0 * t);
                        }
                        for (i, c) in p.cells.iter().enumerate() {
                            if i > 0 {
                                vline(ui, 16.0);
                            }
                            ui.label(RichText::new(&c.short).size(12.0 * t).color(css(&sc.label)));
                            let (v, col) = ticked(&c.value, &c.colour, &c.tick, &sc.bad);
                            ui.label(RichText::new(v).font(theme::bold(14.0 * t)).color(col));
                            if c.tick.is_some() && !c.sub.is_empty() {
                                ui.label(RichText::new(&c.sub).size(11.0 * t).color(css(&sc.dim)));
                            }
                        }
                    });
                });
            }
        }
    }
}

fn card(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(theme::CARD).stroke(Stroke::new(1.0, theme::BORDER)).corner_radius(10).inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(title).font(theme::bold(15.0)));
        ui.add_space(4.0);
        body(ui);
    });
    ui.add_space(8.0);
}

fn dim(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(theme::DIM));
}

fn swatch(ui: &mut Ui, c: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    ui.painter().rect_filled(r, 3.0, c);
    ui.painter().rect_stroke(r, 3.0, Stroke::new(1.0, Color32::from_rgb(90, 84, 104)), egui::StrokeKind::Inside);
}

fn chips(ui: &mut Ui, o: &mut OverlayConfig, items: &[Item]) {
    ui.horizontal_wrapped(|ui| {
        for &it in items {
            if ui.add(egui::Button::selectable(o.has(it), it.label())).clicked() {
                o.toggle(it);
            }
        }
    });
}
