//! The yearly recap pages: the picker, the story (one slide at a time) and the results, plus the
//! summary card PNG. Nothing here runs outside 3 to 24 December, and the numbers are only
//! worked out when a recap page is opened.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, Ui, vec2};

use super::{App, Fetch, Page, card, stat_grid};
use crate::export::{self, Op, Rgb};
use crate::loader::{self, Control, Shared};
use crate::recap::{self, Coverage, DAY_NAMES, Data, Kind, MONTH_NAMES, Recap};
use crate::splits::SplitKind;
use crate::{fmt, theme};

/// Seconds before a slide moves on by itself.
const SLIDE_SECS: f64 = 7.0;

/// Progress text, then the result.
type DownloadState = Shared<(String, Option<Result<(), String>>)>;

#[derive(Default)]
pub struct RecapView {
    /// Lower-case player name and year the data is for.
    for_player: Option<(String, i64)>,
    data: Option<Fetch<Arc<Data>>>,
    /// Worked out after the player had finished loading (before that it's only what was saved).
    complete: bool,
    /// "Get the rest of 2026".
    download: Option<(Arc<Control>, DownloadState)>,
    pub kind: Option<Kind>,
    slide: usize,
    /// When the slide started (egui time), and when it was paused.
    slide_start: f64,
    paused_at: Option<f64>,
    card: Option<CardDialog>,
}

struct CardDialog {
    kind: Kind,
    portrait: bool,
    saved: Option<Result<PathBuf, String>>,
}

fn seen_key(name: &str, year: i64, k: Kind) -> String {
    format!("{}:{year}:{}", name.to_lowercase(), k.key())
}

fn hours(ms: u64) -> String {
    let h = ms as f64 / 3_600_000.0;
    if h >= 10.0 { format!("{h:.0}h") } else { format!("{h:.1}h") }
}

fn duration(secs: i64) -> String {
    let m = secs / 60;
    if m >= 60 { format!("{}h {:02}m", m / 60, m % 60) } else { format!("{m}m") }
}

fn split_colour(k: SplitKind) -> Color32 {
    theme::split_colour(k.index())
}

fn month(m: usize) -> &'static str {
    MONTH_NAMES[m]
}

fn fade<R>(ui: &mut Ui, t: f64, delay: f64, add: impl FnOnce(&mut Ui) -> R) -> R {
    let a = ((t - delay) / 0.4).clamp(0.0, 1.0) as f32;
    ui.scope(|ui| {
        ui.multiply_opacity(a);
        add(ui)
    })
    .inner
}

/// Counts up to `v` over the first second of a slide.
fn up(t: f64, delay: f64, v: f64) -> f64 {
    let p = ((t - delay) / 0.9).clamp(0.0, 1.0);
    v * (1.0 - (1.0 - p).powi(3))
}

fn grow(t: f64, delay: f64) -> f32 {
    let p = ((t - delay) / 0.7).clamp(0.0, 1.0);
    (1.0 - (1.0 - p).powi(3)) as f32
}

fn n(v: f64) -> String {
    let s = format!("{}", v.round() as i64);
    // 1284 -> 1,284
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 && c.is_ascii_digit() {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn over(ui: &mut Ui, colour: Color32, text: &str) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(18.0, 4.0), Sense::hover());
        ui.painter().rect_filled(r, 2.0, colour);
        ui.label(RichText::new(text).size(14.0).color(theme::DIM));
    });
    ui.add_space(4.0);
}

fn title(ui: &mut Ui, text: &str, size: f32) {
    ui.label(RichText::new(text).font(theme::bold(size)));
}

/// A line of dim text with some parts picked out (Some colour = bold in that colour).
fn para(ui: &mut Ui, parts: &[(&str, Option<Color32>)]) {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = 760.0;
    for (t, c) in parts {
        let (font_id, color) = match c {
            Some(c) => (theme::bold(19.0), *c),
            None => (FontId::proportional(19.0), theme::DIM),
        };
        job.append(t, 0.0, egui::TextFormat { font_id, color, ..Default::default() });
    }
    ui.add_space(8.0);
    ui.label(job);
}

fn boxes(ui: &mut Ui, items: &[(&str, String, Color32)]) {
    ui.add_space(20.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        for (k, v, c) in items {
            egui::Frame::new().fill(theme::CARD).stroke(Stroke::new(1.0, theme::BORDER)).corner_radius(6).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.set_min_width(130.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(*k).size(12.0).color(theme::DIM));
                    ui.label(RichText::new(v).font(theme::bold(24.0)).color(*c));
                });
            });
        }
    });
}

/// Horizontal bars: (label, 0..1, colour, text on the right).
fn bars(ui: &mut Ui, rows: &[(String, f32, Color32, RichText)], t: f64) {
    ui.add_space(18.0);
    for (label, frac, colour, right) in rows {
        ui.horizontal(|ui| {
            ui.add_sized([100.0, 22.0], egui::Label::new(RichText::new(label).size(15.0)).halign(egui::Align::Min));
            let (r, _) = ui.allocate_exact_size(vec2(520.0, 20.0), Sense::hover());
            ui.painter().rect_filled(r, 4.0, Color32::from_rgb(34, 30, 43));
            let w = r.width() * frac.clamp(0.0, 1.0) * grow(t, 0.2);
            ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(w, r.height())), 4.0, *colour);
            ui.label(right.clone());
        });
        ui.add_space(3.0);
    }
}

/// The Elo line, drawn left to right as the slide starts.
fn elo_chart(ui: &mut Ui, e: &recap::Elo, size: egui::Vec2, t: f64) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(rect);
    let (lo, hi) = e.points.iter().fold((i32::MAX, i32::MIN), |(a, b), (_, v)| (a.min(*v), b.max(*v)));
    let (lo, hi) = (lo as f32 - 20.0, hi as f32 + 20.0);
    let (t0, t1) = (e.points[0].0 as f32, e.points.last().unwrap().0.max(e.points[0].0 + 1) as f32);
    let x = |d: i64| rect.left() + (d as f32 - t0) / (t1 - t0) * rect.width();
    let y = |v: f32| rect.bottom() - (v - lo) / (hi - lo) * rect.height();
    for tier in crate::stats::Tier::ALL {
        let b = tier.bounds().0 as f32;
        if b > lo && b < hi {
            let c = theme::tier_colour(tier).gamma_multiply(0.45);
            p.line_segment([egui::pos2(rect.left(), y(b)), egui::pos2(rect.right(), y(b))], Stroke::new(1.0, c));
            p.text(egui::pos2(rect.right() - 4.0, y(b) - 3.0), Align2::RIGHT_BOTTOM, tier.name(), FontId::proportional(11.0), c);
        }
    }
    for (i, (d, s)) in e.seasons.iter().enumerate() {
        if i == 0 {
            continue;
        }
        p.line_segment([egui::pos2(x(*d), rect.top()), egui::pos2(x(*d), rect.bottom())], Stroke::new(1.0, theme::BORDER));
        p.text(egui::pos2(x(*d) + 4.0, rect.top()), Align2::LEFT_TOP, format!("Season {s}"), FontId::proportional(11.0), theme::DIM);
    }
    let shown = ((e.points.len() as f32) * grow(t, 0.3)).ceil() as usize;
    let pts: Vec<egui::Pos2> = e.points.iter().take(shown.max(1)).map(|(d, v)| egui::pos2(x(*d), y(*v as f32))).collect();
    p.add(egui::Shape::line(pts, Stroke::new(2.0, theme::ACCENT)));
    if shown >= e.points.len()
        && let Some((d, v)) = e.points.iter().max_by_key(|(_, v)| *v)
    {
        let c = theme::tier_colour(crate::stats::Tier::of(*v));
        p.circle_filled(egui::pos2(x(*d), y(*v as f32)), 4.0, c);
        p.text(egui::pos2(x(*d), y(*v as f32) - 8.0), Align2::CENTER_BOTTOM, n(*v as f64), FontId::proportional(12.0), c);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Slide {
    Intro,
    Matches,
    Elo,
    Speed,
    BestSplit,
    Improved,
    Bastions,
    Deaths,
    Opponents,
    Regulars,
    Habits,
    Type,
    End,
}

fn slides(r: &Recap) -> Vec<Slide> {
    let public = r.kind == Kind::Public;
    let mut v = vec![Slide::Intro, Slide::Matches];
    if public && r.elo.as_ref().is_some_and(|e| e.points.len() >= 2) {
        v.push(Slide::Elo);
    }
    if r.pb.is_some() {
        v.push(Slide::Speed);
    }
    if r.best_split().is_some_and(|(_, x)| x > 0.0) {
        v.push(Slide::BestSplit);
    }
    if !r.improved.is_empty() {
        v.push(Slide::Improved);
    }
    if r.bastions.len() >= 2 {
        v.push(Slide::Bastions);
    }
    if r.deaths.is_some() {
        v.push(Slide::Deaths);
    }
    if public && !r.people.is_empty() {
        v.push(Slide::Opponents);
    }
    if !public && !r.people.is_empty() {
        v.push(Slide::Regulars);
    }
    v.extend([Slide::Habits, Slide::Type, Slide::End]);
    v
}

impl App {
    /// The open player's name, once their profile is loaded.
    fn recap_player(&self) -> Option<String> {
        let p = self.player.as_ref()?;
        let d = p.data.lock().unwrap();
        d.profile.as_ref().map(|p| p.nickname.clone())
    }

    fn recap_seen(&self, name: &str, year: i64) -> bool {
        [Kind::Public, Kind::Private].iter().any(|k| self.settings.recap_seen.contains(&seen_key(name, year, *k)))
    }

    /// The recap data for the open player, worked out on a worker thread the first time.
    fn recap_data(&mut self, ctx: &egui::Context) -> Option<Arc<Data>> {
        let name = self.recap_player()?;
        let year = recap::active_year(fmt::now())?;
        let key = (name.to_lowercase(), year);
        let done = self.player.as_ref().is_some_and(|p| p.data.lock().unwrap().done);
        let same = self.recap.for_player.as_ref() == Some(&key);
        self.recap.complete &= done;
        // again once everything's loaded, but not in the middle of the story
        let redo = done && !self.recap.complete && self.page != Page::RecapStory;
        if !same || self.recap.data.is_none() || redo {
            if !same {
                self.recap.kind = None;
            }
            self.recap.for_player = Some(key);
            self.recap.complete = done;
            let api = self.api.clone();
            let others = self.compare_season().map(|s| self.baseline.get(s));
            let (public_rules, private_rules) = (self.settings.public_rules, self.settings.private_rules);
            let dir = crate::config::cache_dir().join("players");
            self.recap.data = Some(loader::fetch(
                move || {
                    let (profile, list, complete_since) = loader::saved_list(&dir, &name).ok_or("no saved matches for this player yet")?;
                    let details = |id| api.cached_match(id);
                    Ok(Arc::new(recap::build(&recap::Input {
                        year,
                        profile: &profile,
                        list: &list,
                        complete_since,
                        details: &details,
                        public_rules,
                        private_rules,
                        others: others.as_ref().map(|o| o.runs.as_slice()).unwrap_or(&[]),
                    })))
                },
                super::waker(ctx),
            ));
        }
        let f = self.recap.data.as_ref()?.lock().unwrap();
        f.as_ref()?.as_ref().ok().cloned()
    }

    /// Top of the sidebar until one's been watched, then its own section at the bottom.
    pub(super) fn recap_nav(&mut self, ui: &mut Ui, top: bool) {
        let Some(year) = recap::active_year(fmt::now()) else { return };
        let Some(name) = self.recap_player() else { return };
        let seen = self.recap_seen(&name, year);
        if top && !seen {
            let r = egui::Frame::new().fill(theme::CARD).stroke(Stroke::new(1.0, theme::ACCENT)).corner_radius(6).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(format!("{year} Recap")).font(theme::bold(15.0)));
                ui.label(RichText::new("Your year in Ranked, until 24 Dec").size(12.0).color(theme::DIM));
            });
            if ui.interact(r.response.rect, egui::Id::unique("recap-btn"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.page = Page::Recap;
            }
            ui.add_space(12.0);
        }
        if !top && seen {
            let data = self.recap_data(ui.ctx());
            ui.add_space(14.0);
            ui.label(RichText::new(format!("{year} RECAP")).size(11.0).color(theme::DIM));
            let kinds = data.map(|d| d.kinds()).unwrap_or_default();
            let item = |ui: &mut Ui, sel: bool, label: &str| {
                // smaller than the other pages' names, so "Watch again: private" fits the column
                let text = if sel { RichText::new(label).color(theme::TEXT).font(theme::bold(13.0)) } else { RichText::new(label).size(13.0).color(theme::DIM) };
                ui.add_sized([ui.available_width(), 30.0], egui::Button::selectable(sel, text)).clicked()
            };
            for k in &kinds {
                let label = if kinds.len() == 1 { "Watch again".to_string() } else { format!("Watch again: {}", if *k == Kind::Public { "public" } else { "private" }) };
                let sel = self.page == Page::RecapStory && self.recap.kind == Some(*k);
                if item(ui, sel, &label) {
                    self.recap_watch(ui.ctx(), *k);
                }
            }
            if item(ui, self.page == Page::RecapResults, "Results") {
                self.page = Page::RecapResults;
            }
        }
    }

    fn recap_watch(&mut self, ctx: &egui::Context, k: Kind) {
        self.recap.kind = Some(k);
        self.recap.slide = 0;
        self.recap.slide_start = ctx.input(|i| i.time);
        self.recap.paused_at = None;
        self.page = Page::RecapStory;
    }

    fn mark_seen(&mut self, year: i64, k: Kind) {
        let Some(name) = self.recap_player() else { return };
        let key = seen_key(&name, year, k);
        if !self.settings.recap_seen.contains(&key) {
            self.settings.recap_seen.push(key);
            self.settings.save();
        }
    }

    /// The "get the rest of the year" button and its progress.
    fn recap_download(&mut self, ui: &mut Ui, year: i64) {
        if let Some((_, st)) = &self.recap.download {
            let (text, res) = st.lock().unwrap().clone();
            match res {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new(text).color(theme::DIM));
                    });
                    return;
                }
                Some(Ok(())) => {
                    // worked out again with the longer list
                    self.recap.download = None;
                    self.recap.data = None;
                    return;
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(format!("Couldn't download them: {e}")).color(theme::BAD));
                }
            }
        }
        let busy = self.player.as_ref().is_some_and(|p| !p.data.lock().unwrap().done);
        let r = ui.add_enabled(!busy, egui::Button::new(format!("Get the rest of {year}"))).on_hover_text("Lists your matches back to 1 January: one API request per 100 matches, no match details");
        if busy {
            ui.label(RichText::new("Waiting for the player to finish loading").size(12.0).color(theme::DIM));
        }
        if r.clicked()
            && let Some(name) = self.recap_player()
        {
            let ctl = Arc::new(Control::default());
            let st: DownloadState = Arc::new(std::sync::Mutex::new(("Listing matches…".into(), None)));
            let (api, c, s, w) = (self.api.clone(), ctl.clone(), st.clone(), super::waker(ui.ctx()));
            let season = self.current_season().map(|s| s.0);
            std::thread::spawn(move || {
                let dir = crate::config::cache_dir().join("players");
                let progress = |n: usize| {
                    s.lock().unwrap().0 = format!("Listing matches… {n}");
                    w();
                };
                let r = loader::list_back_to(&api, &dir, &name, fmt::year_start(year), season, &c, &progress);
                s.lock().unwrap().1 = Some(r);
                w();
            });
            self.recap.download = Some((ctl, st));
        }
    }

    /// Picks public or private (or explains why there's no recap).
    pub(super) fn recap_page(&mut self, ui: &mut Ui) {
        let Some(year) = recap::active_year(fmt::now()) else {
            self.page = Page::Overview;
            return;
        };
        let Some(d) = self.recap_data(ui.ctx()) else {
            ui.add_space(60.0);
            ui.vertical_centered(|ui| match self.recap.data.as_ref().and_then(|f| f.lock().unwrap().as_ref().and_then(|r| r.as_ref().err().cloned())) {
                Some(e) if self.recap.complete => {
                    ui.label(RichText::new(format!("No recap: {e}")).color(theme::BAD));
                }
                _ => {
                    ui.spinner();
                    ui.label(RichText::new("Working out your year…").color(theme::DIM));
                }
            });
            return;
        };
        let kinds = d.kinds();
        if kinds.len() == 1 && self.recap.download.is_none() {
            return self.recap_watch(ui.ctx(), kinds[0]);
        }
        ui.add_space(40.0);
        ui.horizontal(|ui| {
            ui.add_space(60.0);
            ui.vertical(|ui| {
                ui.set_max_width(780.0);
                ui.label(RichText::new(format!("Your {year} Recap")).font(theme::bold(28.0)));
                if kinds.is_empty() {
                    let (pubs, privs) = (d.get(Kind::Public).err().unwrap_or(0), d.get(Kind::Private).err().unwrap_or(0));
                    ui.add_space(14.0);
                    if d.partial() {
                        let have = pubs + privs;
                        ui.label(RichText::new(format!("Only {have} of your {year} matches are downloaded. A recap needs {}, or all of them.", recap::PARTIAL_MIN)).color(theme::BAD));
                        ui.add_space(8.0);
                        self.recap_download(ui, year);
                    } else {
                        ui.label(RichText::new(format!("Not enough {year} matches for a recap ({pubs} public, {privs} private). See you next year.")).color(theme::DIM));
                    }
                    return;
                }
                ui.label(RichText::new("You've got two this year. Which one first?").size(15.0).color(theme::DIM));
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    for k in [Kind::Public, Kind::Private] {
                        let Ok(r) = d.get(k) else { continue };
                        let stroke = if k == Kind::Public { theme::ACCENT } else { theme::BORDER };
                        let resp = egui::Frame::new().fill(theme::CARD).stroke(Stroke::new(1.0, stroke)).corner_radius(6).inner_margin(egui::Margin::symmetric(18, 16)).show(ui, |ui| {
                            ui.set_width(330.0);
                            ui.vertical(|ui| {
                                ui.label(RichText::new(k.label()).font(theme::bold(20.0)));
                                let what = if k == Kind::Public { format!("Ranked matches · {} played", n(r.matches as f64)) } else { format!("{} played", n(r.matches as f64)) };
                                ui.label(RichText::new(what).color(theme::DIM));
                                ui.add_space(8.0);
                                coverage_tag(ui, r);
                            });
                        });
                        if ui.interact(resp.response.rect, egui::Id::unique(("recap-pick", k.key())), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            self.recap_watch(ui.ctx(), k);
                        }
                    }
                });
                ui.add_space(12.0);
                ui.label(RichText::new("You'll get the other one straight after.").size(12.0).color(theme::DIM));
                if d.partial() {
                    ui.add_space(16.0);
                    ui.label(RichText::new("Your earlier matches this year aren't downloaded, so these are partial.").color(theme::WARN));
                    self.recap_download(ui, year);
                }
            });
        });
    }

    /// One slide at a time over the whole page. Click or use the arrow keys.
    pub(super) fn recap_story(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let Some(year) = recap::active_year(fmt::now()) else {
            self.page = Page::Overview;
            return;
        };
        let Some(d) = self.recap_data(&ctx) else {
            self.page = Page::Recap;
            return;
        };
        let Some(kind) = self.recap.kind.filter(|k| d.get(*k).is_ok()) else {
            self.page = Page::Recap;
            return;
        };
        let r = d.get(kind).unwrap();
        let list = slides(r);
        self.recap.slide = self.recap.slide.min(list.len() - 1);
        let now = ctx.input(|i| i.time);
        let t = self.recap.paused_at.unwrap_or(now) - self.recap.slide_start;
        let last = self.recap.slide == list.len() - 1;
        if last {
            self.mark_seen(year, kind);
        }

        let mut step = 0i32;
        let (next, back, close) = ctx.input(|i| {
            (i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::Space), i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::Escape))
        });
        if close {
            self.page = Page::RecapResults;
            return;
        }
        if next {
            step = 1;
        }
        if back {
            step = -1;
        }
        if self.recap.paused_at.is_none() && !last && t >= SLIDE_SECS {
            step = 1;
        }

        let rect = ui.max_rect();
        ui.painter().rect_filled(rect, 0.0, theme::BG);
        // clicks anywhere else: left third back, the rest forward (buttons on the slide win)
        let tap = ui.interact(rect, egui::Id::unique("recap-tap"), Sense::click());
        if tap.clicked()
            && let Some(p) = tap.interact_pointer_pos()
        {
            step = if p.x < rect.left() + rect.width() * 0.35 { -1 } else { 1 };
        }

        // progress along the top
        let segs = list.len() as f32;
        let gap = 4.0;
        let w = (rect.width() - 40.0 - gap * (segs - 1.0)) / segs;
        for i in 0..list.len() {
            let x = rect.left() + 20.0 + i as f32 * (w + gap);
            let bar = Rect::from_min_size(egui::pos2(x, rect.top() + 12.0), vec2(w, 3.0));
            ui.painter().rect_filled(bar, 2.0, theme::BORDER);
            let fill = match i.cmp(&self.recap.slide) {
                std::cmp::Ordering::Less => 1.0,
                std::cmp::Ordering::Equal if last => 1.0,
                std::cmp::Ordering::Equal => (t / SLIDE_SECS).clamp(0.0, 1.0) as f32,
                std::cmp::Ordering::Greater => 0.0,
            };
            ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(w * fill, 3.0)), 2.0, theme::TEXT);
        }
        let head = Rect::from_min_max(egui::pos2(rect.left() + 20.0, rect.top() + 22.0), egui::pos2(rect.right() - 20.0, rect.top() + 46.0));
        ui.painter().text(head.left_center(), Align2::LEFT_CENTER, format!("{} · {year} · {}", d.name, kind.label()), FontId::proportional(12.0), theme::DIM);
        ui.scope_builder(egui::UiBuilder::new().max_rect(head).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
            if ui.add(egui::Button::new(RichText::new("✕").size(14.0)).frame(false)).on_hover_text("Close (Esc)").clicked() {
                self.page = Page::RecapResults;
            }
            let paused = self.recap.paused_at.is_some();
            if !last && ui.add(egui::Button::new(RichText::new(if paused { "▶" } else { "❚❚" }).size(13.0)).frame(false)).on_hover_text(if paused { "Play" } else { "Pause" }).clicked() {
                match self.recap.paused_at.take() {
                    Some(at) => self.recap.slide_start += now - at,
                    None => self.recap.paused_at = Some(now),
                }
            }
        });
        ui.painter().text(egui::pos2(rect.center().x, rect.bottom() - 14.0), Align2::CENTER_CENTER, format!("{} / {}", self.recap.slide + 1, list.len()), FontId::proportional(12.0), theme::DIM);

        let body = Rect::from_min_max(egui::pos2(rect.left() + 80.0, rect.top() + rect.height() * 0.16), egui::pos2(rect.right() - 60.0, rect.bottom() - 40.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| self.slide(ui, &d, r, list[self.recap.slide], t));

        if step != 0 && self.page == Page::RecapStory && self.recap.kind == Some(kind) {
            let next = self.recap.slide as i32 + step;
            if next >= 0 && (next as usize) < list.len() {
                self.recap.slide = next as usize;
                // while paused, the next slide shows with its animations finished
                let paused = self.recap.paused_at.is_some();
                self.recap.slide_start = if paused { now - 3.0 } else { now };
                self.recap.paused_at = paused.then_some(now);
            }
        }
        if self.recap.paused_at.is_none() && !last {
            // smooth while things animate, then just enough for the progress bar
            ctx.request_repaint_after(std::time::Duration::from_millis(if t < 1.5 { 16 } else { 100 }));
        } else if t < 1.5 {
            ctx.request_repaint();
        }
    }

    fn slide(&mut self, ui: &mut Ui, d: &Data, r: &Recap, s: Slide, t: f64) {
        let public = r.kind == Kind::Public;
        let what = if public { "matches" } else { "rooms" };
        match s {
            Slide::Intro => {
                fade(ui, t, 0.0, |ui| {
                    over(ui, theme::ACCENT, &format!("{} · {}", if public { "MCSR Ranked" } else { "Private rooms" }, d.year));
                    title(ui, &format!("{},\nhere's your year in {}.", d.name, if public { "Ranked" } else { "private rooms" }), 52.0);
                });
                fade(ui, t, 0.25, |ui| {
                    ui.add_space(12.0);
                    coverage_tag(ui, r);
                    if !public && r.detailed > 0 {
                        ui.add_space(8.0);
                        ui.label(RichText::new("Split times follow your Private tab settings (deaths and AFK splits).").size(12.0).color(theme::DIM));
                    }
                });
            }
            Slide::Matches => {
                fade(ui, t, 0.0, |ui| {
                    over(ui, theme::ACCENT, if public { "Matches" } else { "Rooms" });
                    ui.label(RichText::new(n(up(t, 0.0, r.matches as f64))).font(theme::bold(88.0)));
                });
                let days = r.play_ms as f64 / 86_400_000.0;
                fade(ui, t, 0.25, |ui| {
                    let h = hours(r.play_ms);
                    let rest = if days >= 2.0 { format!(" That's over {} days straight.", days.floor()) } else { String::new() };
                    para(ui, &[(if public { "ranked matches, about " } else { "private rooms, about " }, None), (&format!("{h} of playing"), Some(theme::TEXT)), (&format!(".{rest}"), None)]);
                });
                fade(ui, t, 0.5, |ui| {
                    if public {
                        boxes(ui, &[
                            ("Won", n(up(t, 0.5, r.wins as f64)), theme::GOOD),
                            ("Lost", n(up(t, 0.5, r.losses as f64)), theme::BAD),
                            ("Drawn", n(up(t, 0.5, r.draws as f64)), theme::TEXT),
                            ("Forfeited", n(up(t, 0.5, r.forfeits as f64)), theme::DIM),
                        ]);
                    } else {
                        let mut items = vec![];
                        if r.rooms.0 + r.rooms.1 > 0 {
                            items.push(("With others", n((r.rooms.0 + r.rooms.1) as f64), theme::TEXT));
                            items.push(("Finished first", format!("{:.0}%", r.win_rate() * 100.0), theme::GOOD));
                        }
                        if r.solo.0 > 0 {
                            items.push(("On your own", n(r.solo.0 as f64), theme::TEXT));
                            items.push(("Solo runs finished", n(r.solo.1 as f64), theme::GOOD));
                        }
                        boxes(ui, &items);
                    }
                });
            }
            Slide::Elo => {
                let e = r.elo.as_ref().unwrap();
                let tier = crate::stats::Tier::of(e.end);
                fade(ui, t, 0.0, |ui| {
                    over(ui, theme::tier_colour(crate::stats::Tier::of(e.peak)), "Elo");
                    title(ui, &format!("{} in {}, {} at your peak", n(e.start as f64), month(fmt::local(r.first).1 as usize - 1), n(e.peak as f64)), 40.0);
                });
                fade(ui, t, 0.25, |ui| {
                    let seasons = e.seasons.len().max(1);
                    let s = if seasons == 1 { "One season".to_string() } else { format!("{seasons} seasons") };
                    para(ui, &[(&format!("{s}, finishing on "), None), (&format!("{} Elo ({})", n(e.end as f64), tier.name()), Some(theme::tier_colour(tier))), (".", None)]);
                    ui.add_space(16.0);
                    elo_chart(ui, e, vec2(ui.available_width().min(900.0), 220.0), t);
                });
            }
            Slide::Speed => {
                let pb = r.pb.as_ref().unwrap();
                fade(ui, t, 0.0, |ui| {
                    over(ui, theme::GOOD, "Personal best");
                    ui.label(RichText::new(fmt::time(pb.ms)).font(theme::bold(88.0)).color(theme::GOOD));
                });
                fade(ui, t, 0.25, |ui| {
                    let against = pb.against.as_ref().map(|a| format!(" against {a}")).unwrap_or_default();
                    para(ui, &[("Set on ", None), (&fmt::full_date(pb.date), Some(theme::TEXT)), (&format!("{against}."), None)]);
                });
                fade(ui, t, 0.5, |ui| {
                    let mut items = vec![];
                    if let (Some(a), Some(b)) = (r.avg_first, r.avg_last) {
                        items.push((format!("Average in {}", month(a.month)), fmt::time(a.ms as u64), theme::TEXT));
                        items.push((format!("Average in {}", month(b.month)), fmt::time(b.ms as u64), theme::TEXT));
                        let diff = b.ms - a.ms;
                        items.push(("Difference".into(), fmt::delta_ms(diff as i64), if diff < 0.0 { theme::GOOD } else { theme::BAD }));
                    }
                    if r.sub10 > 0 {
                        items.push(("Sub-10s".into(), n(r.sub10 as f64), theme::TEXT));
                    }
                    let items: Vec<(&str, String, Color32)> = items.iter().map(|(k, v, c)| (k.as_str(), v.clone(), *c)).collect();
                    boxes(ui, &items);
                });
            }
            Slide::BestSplit => {
                let (k, v) = r.best_split().unwrap();
                fade(ui, t, 0.0, |ui| {
                    over(ui, split_colour(k), "Best split");
                    title(ui, k.name(), 52.0);
                });
                fade(ui, t, 0.25, |ui| {
                    let name = k.name().to_lowercase();
                    if public {
                        para(ui, &[(&format!("Your {name} split was faster than "), None), (&format!("{:.0}%", v * 100.0), Some(theme::TEXT)), (" of players at your Elo.", None)]);
                    } else {
                        para(ui, &[(&format!("Your {name} got "), None), (&format!("{:.0}% faster", v * 100.0), Some(theme::GOOD)), (" over the year. There's no one else to compare with in private rooms, so it's against how you started.", None)]);
                    }
                    let rows: Vec<(String, f32, Color32, RichText)> = r
                        .splits
                        .iter()
                        .filter(|(_, x)| public || *x > 0.0)
                        .map(|(k, x)| {
                            let right = if public { RichText::new(format!("{:.0}%", x * 100.0)).color(theme::DIM) } else { RichText::new(format!("−{:.0}%", x * 100.0)).color(theme::GOOD) };
                            let frac = if public { *x as f32 } else { (*x / v) as f32 };
                            (k.name().to_string(), frac, split_colour(*k), right)
                        })
                        .collect();
                    bars(ui, &rows, t);
                    let note = if public { "% of players at your Elo you were faster than" } else { "How much faster each split got" };
                    ui.label(RichText::new(note).size(12.0).color(theme::DIM));
                });
            }
            Slide::Improved => {
                let c = &r.improved[0];
                fade(ui, t, 0.0, |ui| {
                    over(ui, split_colour(c.kind), "Most improved split");
                    ui.horizontal(|ui| {
                        title(ui, &format!("{}, down", c.kind.name()), 40.0);
                        ui.label(RichText::new(format!("{:.0} seconds", c.saved_ms() / 1000.0)).font(theme::bold(40.0)).color(theme::GOOD));
                    });
                });
                fade(ui, t, 0.25, |ui| {
                    para(ui, &[
                        ("Your average went from ", None),
                        (&fmt::time(c.first.ms as u64), Some(theme::TEXT)),
                        (&format!(" in {} to ", month(c.first.month)), None),
                        (&fmt::time(c.last.ms as u64), Some(theme::TEXT)),
                        (&format!(" in {}.", month(c.last.month)), None),
                    ]);
                    let top = r.improved[0].saved_ms();
                    let rows: Vec<(String, f32, Color32, RichText)> = r
                        .improved
                        .iter()
                        .take(4)
                        .map(|c| (c.kind.name().to_string(), (c.saved_ms() / top) as f32, split_colour(c.kind), RichText::new(fmt::delta_ms(-c.saved_ms() as i64)).color(theme::GOOD)))
                        .collect();
                    bars(ui, &rows, t);
                });
            }
            Slide::Bastions => {
                let best = &r.bastions[0];
                let worst = r.bastions.last().unwrap();
                fade(ui, t, 0.0, |ui| {
                    over(ui, theme::split_colour(SplitKind::Bastion.index()), "Bastions");
                    let line = if public {
                        format!("{} was your best bastion.\n{}, not so much.", crate::stats::pretty_type(&best.kind), crate::stats::pretty_type(&worst.kind))
                    } else {
                        format!("{} was your fastest bastion in privates.", crate::stats::pretty_type(&best.kind))
                    };
                    title(ui, &line, 40.0);
                });
                fade(ui, t, 0.25, |ui| {
                    let slowest = r.bastions.iter().filter_map(|b| b.avg_split).fold(0.0, f64::max);
                    let rows: Vec<(String, f32, Color32, RichText)> = r
                        .bastions
                        .iter()
                        .enumerate()
                        .map(|(i, b)| {
                            let colour = if i == 0 { theme::GOOD } else if i == r.bastions.len() - 1 { theme::BAD } else { theme::split_colour(SplitKind::Bastion.index()) };
                            let name = crate::stats::pretty_type(&b.kind);
                            if public {
                                (name, b.win_rate as f32, colour, RichText::new(format!("{:.0}%  {}", b.win_rate * 100.0, b.matches)).color(theme::TEXT))
                            } else {
                                let a = b.avg_split.unwrap_or(0.0);
                                (name, (a / slowest) as f32, colour, RichText::new(fmt::time(a as u64)).color(theme::TEXT))
                            }
                        })
                        .collect();
                    bars(ui, &rows, t);
                    let note = if public { "Win rate and number of matches for each bastion type" } else { "Average bastion split for each type, shorter is faster" };
                    ui.label(RichText::new(note).size(12.0).color(theme::DIM));
                });
            }
            Slide::Deaths => {
                let x = r.deaths.as_ref().unwrap();
                fade(ui, t, 0.0, |ui| {
                    over(ui, theme::BAD, "Chokes");
                    ui.label(RichText::new(format!("{:.0}%", up(t, 0.0, x.choke_rate * 100.0))).font(theme::bold(88.0)));
                });
                fade(ui, t, 0.25, |ui| {
                    let mut parts: Vec<(String, Option<Color32>)> = vec![(format!("of your {what} had a death or a reset."), None)];
                    if let Some((c, mo)) = x.compare {
                        let lower = x.choke_rate < c;
                        let who = match mo {
                            Some(m) => format!("your {:.0}% in {}", c * 100.0, month(m)),
                            None => format!("the {:.0}% for players at your Elo", c * 100.0),
                        };
                        parts.push((" That's ".into(), None));
                        parts.push((if lower { "lower than".into() } else { "higher than".into() }, Some(if lower { theme::GOOD } else { theme::BAD })));
                        parts.push((format!(" {who}."), None));
                    }
                    let parts: Vec<(&str, Option<Color32>)> = parts.iter().map(|(s, c)| (s.as_str(), *c)).collect();
                    para(ui, &parts);
                });
                fade(ui, t, 0.5, |ui| {
                    let mut items = vec![];
                    if let Some((k, deaths)) = x.worst {
                        items.push(("Died most in", k.name().to_string(), split_colour(k)));
                        items.push(("Deaths there", n(deaths as f64), theme::TEXT));
                    }
                    items.push(("Deaths this year", n(x.total as f64), theme::TEXT));
                    boxes(ui, &items);
                    if r.detailed < r.matches {
                        ui.add_space(10.0);
                        ui.label(RichText::new(format!("From the {} {what} with full details downloaded", n(r.detailed as f64))).size(12.0).color(theme::DIM));
                    }
                });
            }
            Slide::Opponents => {
                fade(ui, t, 0.0, |ui| {
                    over(ui, theme::ACCENT, "Opponents");
                    let countries = if r.countries > 1 { format!(" from {} countries", r.countries) } else { String::new() };
                    title(ui, &format!("{} different players{countries}", n(up(t, 0.0, r.people.len() as f64))), 40.0);
                });
                fade(ui, t, 0.25, |ui| {
                    ui.add_space(20.0);
                    let mut cards: Vec<(&str, &str, String, String, Color32)> = vec![];
                    if let Some(p) = r.most_played() {
                        cards.push(("Played the most", &p.uuid, p.name.clone(), format!("{} matches · {}–{}", p.matches, p.wins, p.losses), theme::DIM));
                    }
                    if let Some(p) = r.nemesis() {
                        cards.push(("Nemesis", &p.uuid, p.name.clone(), format!("{}–{}", p.wins, p.losses), theme::BAD));
                    }
                    if let Some(p) = r.victim() {
                        cards.push(("Beat the most", &p.uuid, p.name.clone(), format!("{}–{}", p.wins, p.losses), theme::GOOD));
                    }
                    if let Some(u) = &r.upset {
                        cards.push(("Biggest upset", &u.uuid, u.name.clone(), format!("Beat them {} Elo above you", u.gap), theme::DIM));
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        for (k, uuid, name, sub, c) in cards {
                            egui::Frame::new().fill(theme::CARD).stroke(Stroke::new(1.0, theme::BORDER)).corner_radius(6).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
                                ui.set_width(190.0);
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(k).size(12.0).color(theme::DIM));
                                    ui.horizontal(|ui| {
                                        self.heads.show(ui, uuid, 26.0);
                                        ui.add(egui::Label::new(RichText::new(name).font(theme::bold(18.0))).truncate());
                                    });
                                    ui.label(RichText::new(sub).color(c));
                                });
                            });
                        }
                    });
                });
            }
            Slide::Regulars => {
                fade(ui, t, 0.0, |ui| {
                    over(ui, theme::ACCENT, "Your regulars");
                    title(ui, &format!("You played {} {} in private rooms", n(up(t, 0.0, r.people.len() as f64)), if r.people.len() == 1 { "person" } else { "people" }), 40.0);
                });
                fade(ui, t, 0.25, |ui| {
                    ui.add_space(20.0);
                    egui::Grid::new("regulars").spacing([16.0, 10.0]).show(ui, |ui| {
                        for p in r.people.iter().take(5) {
                            self.heads.show(ui, &p.uuid, 26.0);
                            ui.label(RichText::new(&p.name).font(theme::bold(17.0)));
                            ui.label(RichText::new(format!("{} rooms", p.matches)).size(16.0).color(theme::DIM));
                            let colour = if p.wins >= p.losses { theme::GOOD } else { theme::BAD };
                            ui.label(RichText::new(format!("you finished first {}, they did {}", p.wins, p.losses)).size(16.0).color(colour));
                            ui.end_row();
                        }
                    });
                });
            }
            Slide::Habits => {
                let h = &r.habits;
                let busiest = (0..12).max_by_key(|&m| h.per_month[m]).unwrap_or(0);
                fade(ui, t, 0.0, |ui| {
                    over(ui, theme::ACCENT, "Habits");
                    title(ui, &format!("{} was your busiest month, {} {what}", month(busiest), n(up(t, 0.0, h.per_month[busiest] as f64))), 40.0);
                });
                fade(ui, t, 0.25, |ui| {
                    ui.add_space(20.0);
                    let top = h.per_month.iter().copied().max().unwrap_or(1).max(1) as f32;
                    let (rect, _) = ui.allocate_exact_size(vec2(12.0 * 54.0, 140.0), Sense::hover());
                    for m in 0..12 {
                        let x = rect.left() + m as f32 * 54.0;
                        let hgt = h.per_month[m] as f32 / top * 112.0 * grow(t, 0.25 + m as f64 * 0.03);
                        let bar = Rect::from_min_max(egui::pos2(x, rect.top() + 112.0 - hgt), egui::pos2(x + 44.0, rect.top() + 112.0));
                        ui.painter().rect_filled(bar, 4.0, if m == busiest { theme::ACCENT } else { theme::BORDER });
                        ui.painter().text(egui::pos2(x + 22.0, rect.top() + 128.0), Align2::CENTER_CENTER, &MONTH_NAMES[m][..1], FontId::proportional(12.0), theme::DIM);
                    }
                });
                fade(ui, t, 0.5, |ui| {
                    let mut items = vec![
                        ("After midnight", format!("{:.0}%", h.after_midnight * 100.0), theme::TEXT),
                        ("Busiest day", DAY_NAMES[h.busiest_day].to_string(), theme::TEXT),
                        (if public { "Best win streak" } else { "Best streak" }, n(h.best_streak as f64), theme::GOOD),
                    ];
                    if let Some((_, secs, _)) = h.longest_session {
                        items.push(("Longest session", duration(secs), theme::TEXT));
                    }
                    boxes(ui, &items);
                });
            }
            Slide::Type => {
                let colour = type_colour(r);
                fade(ui, t, 0.0, |ui| over(ui, colour, "Player type"));
                fade(ui, t, 0.2, |ui| {
                    ui.add_space(10.0);
                    let resp = egui::Frame::new().fill(theme::CARD).stroke(Stroke::new(1.0, theme::BORDER)).corner_radius(6).inner_margin(egui::Margin { left: 24, right: 20, top: 16, bottom: 16 }).show(ui, |ui| {
                        ui.set_max_width(720.0);
                        ui.label(RichText::new(r.player_type.0).font(theme::bold(40.0)));
                        ui.add_space(4.0);
                        ui.label(RichText::new(&r.player_type.1).size(17.0).color(theme::DIM));
                    });
                    let rr = resp.response.rect;
                    ui.painter().rect_filled(Rect::from_min_size(rr.min, vec2(4.0, rr.height())), egui::CornerRadius { nw: 6, sw: 6, ne: 0, se: 0 }, colour);
                });
            }
            Slide::End => {
                let other = if public { Kind::Private } else { Kind::Public };
                let other_new = d.get(other).is_ok() && !self.settings.recap_seen.contains(&seen_key(&d.name, d.year, other));
                fade(ui, t, 0.0, |ui| {
                    over(ui, theme::ACCENT, "That's it");
                    title(ui, if public { "See you in the queue next year." } else { "That's your private rooms done." }, 40.0);
                });
                fade(ui, t, 0.25, |ui| {
                    ui.add_space(24.0);
                    ui.horizontal(|ui| {
                        let big = |s: &str| RichText::new(s).size(15.0);
                        if other_new && ui.add(egui::Button::new(big(&format!("Watch your {} recap next", if public { "private rooms" } else { "public" }))).fill(theme::CARD).stroke(Stroke::new(1.0, theme::ACCENT)).min_size(vec2(0.0, 34.0))).clicked() {
                            self.recap_watch(ui.ctx(), other);
                        }
                        if ui.add(egui::Button::new(big("Download summary card")).min_size(vec2(0.0, 34.0))).clicked() {
                            self.recap.card = Some(CardDialog { kind: r.kind, portrait: true, saved: None });
                        }
                        if ui.add(egui::Button::new(big("All results")).min_size(vec2(0.0, 34.0))).clicked() {
                            self.recap.kind = Some(r.kind);
                            self.page = Page::RecapResults;
                        }
                    });
                });
            }
        }
    }

    /// Everything from the story on one page.
    pub(super) fn recap_results(&mut self, ui: &mut Ui) {
        let Some(year) = recap::active_year(fmt::now()) else {
            self.page = Page::Overview;
            return;
        };
        let Some(d) = self.recap_data(ui.ctx()) else {
            ui.spinner();
            return;
        };
        let kinds = d.kinds();
        let Some(kind) = self.recap.kind.filter(|k| kinds.contains(k)).or(kinds.first().copied()) else {
            self.page = Page::Recap;
            return;
        };
        self.recap.kind = Some(kind);
        let r = d.get(kind).unwrap();
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{year} Recap")).font(theme::bold(20.0)));
            coverage_tag(ui, r);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Download summary card").clicked() {
                    self.recap.card = Some(CardDialog { kind, portrait: true, saved: None });
                }
                if ui.button("Watch again").clicked() {
                    self.recap_watch(ui.ctx(), kind);
                }
                if kinds.len() > 1 {
                    for k in [Kind::Private, Kind::Public] {
                        if ui.selectable_label(kind == k, if k == Kind::Public { "Public" } else { "Private" }).clicked() {
                            self.recap.kind = Some(k);
                        }
                    }
                }
            });
        });
        if d.partial() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Your earlier {year} matches aren't downloaded, so this only covers part of the year.")).color(theme::WARN));
                self.recap_download(ui, year);
            });
        }
        ui.add_space(8.0);
        let public = kind == Kind::Public;
        let mut top = vec![(if public { "Matches" } else { "Rooms" }, n(r.matches as f64), "")];
        if public {
            top.push(("W–L–D", format!("{}–{}–{}", r.wins, r.losses, r.draws), ""));
        } else {
            if r.rooms.0 + r.rooms.1 > 0 {
                top.push(("Finished first", format!("{:.0}%", r.win_rate() * 100.0), "Of rooms with other people"));
            }
            top.push(("Solo rooms", n(r.solo.0 as f64), ""));
        }
        top.push(("Time playing", hours(r.play_ms), ""));
        if let Some(e) = &r.elo {
            top.push(("Peak Elo", n(e.peak as f64), ""));
        }
        if let Some(pb) = &r.pb {
            top.push(("Personal best", fmt::time(pb.ms), ""));
        }
        if let (Some(a), Some(b)) = (r.avg_first, r.avg_last) {
            top.push(("Average", format!("{} ({})", fmt::time(b.ms as u64), fmt::delta_ms((b.ms - a.ms) as i64)), "Last month with enough finishes, and the change since the first"));
        }
        card(ui, |ui| stat_grid(ui, "recap-top", top));
        if let Some(e) = r.elo.as_ref().filter(|e| e.points.len() >= 2) {
            ui.add_space(10.0);
            card(ui, |ui| {
                ui.label(RichText::new("Elo").font(theme::bold(15.0)));
                elo_chart(ui, e, vec2(ui.available_width(), 170.0), 10.0);
            });
        }
        ui.add_space(10.0);
        ui.columns(3, |c| {
            card(&mut c[0], |ui| {
                ui.label(RichText::new(if public { "Bastions (win rate)" } else { "Bastions (average split)" }).font(theme::bold(15.0)));
                if r.bastions.is_empty() {
                    ui.label(RichText::new("Not enough matches").color(theme::DIM));
                }
                for b in &r.bastions {
                    let v = if public { format!("{:.0}% · {}", b.win_rate * 100.0, b.matches) } else { b.avg_split.map(|a| fmt::time(a as u64)).unwrap_or_default() };
                    row(&mut *ui, &crate::stats::pretty_type(&b.kind), &v);
                }
                if let Some(x) = &r.deaths {
                    ui.add_space(8.0);
                    ui.label(RichText::new("Chokes").font(theme::bold(15.0)));
                    let cmp = match x.compare {
                        Some((c, Some(m))) => format!(" ({} {:.0}% in {})", if x.choke_rate < c { "lower than" } else { "higher than" }, c * 100.0, &month(m)[..3]),
                        Some((c, None)) => format!(" ({} {:.0}% at your Elo)", if x.choke_rate < c { "lower than" } else { "higher than" }, c * 100.0),
                        None => String::new(),
                    };
                    row(ui, "Choke rate", &format!("{:.0}%{cmp}", x.choke_rate * 100.0));
                    if let Some((k, deaths)) = x.worst {
                        row(ui, "Died most in", &format!("{} ({deaths})", k.name()));
                    }
                    row(ui, "Deaths", &n(x.total as f64));
                }
            });
            card(&mut c[1], |ui| {
                if public {
                    ui.label(RichText::new("Opponents").font(theme::bold(15.0)));
                    if let Some(p) = r.most_played() {
                        row(ui, "Played the most", &format!("{} ({})", p.name, p.matches));
                    }
                    if let Some(p) = r.nemesis() {
                        row(ui, "Nemesis", &format!("{} {}–{}", p.name, p.wins, p.losses));
                    }
                    if let Some(p) = r.victim() {
                        row(ui, "Beat the most", &format!("{} {}–{}", p.name, p.wins, p.losses));
                    }
                    if let Some(u) = &r.upset {
                        row(ui, "Biggest upset", &format!("{} (+{} Elo)", u.name, u.gap));
                    }
                    row(ui, "Countries", &r.countries.to_string());
                } else {
                    ui.label(RichText::new("Regulars").font(theme::bold(15.0)));
                    if r.people.is_empty() {
                        ui.label(RichText::new("You played on your own").color(theme::DIM));
                    }
                    for p in r.people.iter().take(5) {
                        row(ui, &p.name, &format!("{} rooms · {}–{}", p.matches, p.wins, p.losses));
                    }
                }
            });
            card(&mut c[2], |ui| {
                let h = &r.habits;
                ui.label(RichText::new("Habits").font(theme::bold(15.0)));
                let busiest = (0..12).max_by_key(|&m| h.per_month[m]).unwrap_or(0);
                row(ui, "Busiest month", &format!("{} ({})", month(busiest), h.per_month[busiest]));
                row(ui, "Busiest day", DAY_NAMES[h.busiest_day]);
                row(ui, "Best streak", &h.best_streak.to_string());
                if let Some((_, secs, games)) = h.longest_session {
                    row(ui, "Longest session", &format!("{} ({games})", duration(secs)));
                }
                row(ui, "After midnight", &format!("{:.0}%", h.after_midnight * 100.0));
            });
        });
        ui.add_space(10.0);
        ui.columns(3, |c| {
            card(&mut c[0], |ui| {
                ui.label(RichText::new(if public { "Best split" } else { "Best split (vs your start)" }).size(12.0).color(theme::DIM));
                let v = match r.best_split() {
                    Some((k, x)) if public => format!("{} · faster than {:.0}%", k.name(), x * 100.0),
                    Some((k, x)) => format!("{} · {:.0}% faster", k.name(), x * 100.0),
                    None => "Not enough matches with details".into(),
                };
                ui.label(RichText::new(v).font(theme::bold(16.0)));
            });
            card(&mut c[1], |ui| {
                ui.label(RichText::new("Most improved split").size(12.0).color(theme::DIM));
                let v = r.improved.first().map(|c| format!("{} · {}", c.kind.name(), fmt::delta_ms(-c.saved_ms() as i64))).unwrap_or_else(|| "Not enough matches with details".into());
                ui.label(RichText::new(v).font(theme::bold(16.0)));
            });
            card(&mut c[2], |ui| {
                ui.label(RichText::new("Player type").size(12.0).color(theme::DIM));
                ui.label(RichText::new(r.player_type.0).font(theme::bold(16.0)).color(type_colour(r)));
            });
        });
        if r.detailed < r.matches {
            ui.add_space(6.0);
            ui.label(RichText::new(format!("Splits and chokes are from the {} {} with full details downloaded.", n(r.detailed as f64), if public { "matches" } else { "rooms" })).size(12.0).color(theme::DIM));
        }
    }

    #[cfg(debug_assertions)]
    pub(super) fn recap_ready(&self) -> bool {
        self.recap.data.as_ref().is_some_and(|f| f.lock().unwrap().is_some())
    }

    /// Screenshot runs: show a slide with its animations finished, or save both summary cards.
    #[cfg(debug_assertions)]
    pub(super) fn recap_shot(&mut self, ctx: &egui::Context, k: Kind, slide: Option<usize>, cards: bool) {
        let now = ctx.input(|i| i.time);
        self.recap.kind = Some(k);
        if let Some(n) = slide {
            self.recap.slide = n;
            self.recap.slide_start = now - 3.0;
            self.recap.paused_at = Some(now);
        }
        if cards
            && let (Some(d), Some(dir)) = (self.recap_data(ctx), std::env::var_os("RS_SHOT_DIR"))
            && let Ok(r) = d.get(k)
        {
            let fonts = self.fonts();
            for portrait in [true, false] {
                let file = PathBuf::from(&dir).join(format!("card-{}-{}.png", k.key(), if portrait { "portrait" } else { "landscape" }));
                if !file.exists()
                    && let Some(pm) = export::render_png(&summary_card(&d, r, portrait), 1.0, fonts.as_deref(), &export::Palette::new(false))
                {
                    let _ = pm.save_png(&file);
                }
            }
        }
    }

    /// The "Download summary card" window.
    pub(super) fn recap_card_window(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.recap.card.take() else { return };
        let Some(d) = self.recap_data(ctx) else { return };
        let mut open = true;
        let mut save = false;
        let before = (dlg.kind, dlg.portrait);
        egui::Window::new("Download summary card").open(&mut open).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            egui::Grid::new("card-opts").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                let kinds = d.kinds();
                if kinds.len() > 1 {
                    ui.label("Recap");
                    ui.horizontal(|ui| {
                        for k in kinds {
                            ui.selectable_value(&mut dlg.kind, k, if k == Kind::Public { "Public" } else { "Private" });
                        }
                    });
                    ui.end_row();
                }
                ui.label("Size");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut dlg.portrait, true, "1080×1920 (phone, stories)");
                    ui.selectable_value(&mut dlg.portrait, false, "1920×1080");
                });
                ui.end_row();
            });
            ui.add_space(10.0);
            match &dlg.saved {
                Some(Ok(p)) => {
                    let p = p.clone();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("Saved {}", p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default())).color(theme::GOOD));
                        if ui.small_button("Open").clicked() {
                            crate::platform::open(&p);
                        }
                        if ui.small_button("Show in folder").clicked() {
                            crate::platform::show_in_folder(&p);
                        }
                    });
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(format!("Couldn't save: {e}")).color(theme::BAD));
                }
                None => {
                    ui.label(RichText::new(format!("Saves to {}", super::export_page::export_dir().display())).size(12.0).color(theme::DIM));
                }
            }
            ui.add_space(6.0);
            if ui.button(RichText::new("Save PNG").font(theme::bold(14.0))).clicked() {
                save = true;
            }
        });
        if (dlg.kind, dlg.portrait) != before {
            dlg.saved = None;
        }
        if save && let Ok(r) = d.get(dlg.kind) {
            let page = summary_card(&d, r, dlg.portrait);
            let fonts = self.fonts();
            let dir = super::export_page::export_dir();
            let size = if dlg.portrait { "1080x1920" } else { "1920x1080" };
            let file = dir.join(format!("{} {} recap {} {size}.png", super::export_page::safe(&d.name), d.year, dlg.kind.key()));
            dlg.saved = Some(
                std::fs::create_dir_all(&dir)
                    .map_err(|e| e.to_string())
                    .and_then(|_| export::render_png(&page, 1.0, fonts.as_deref(), &export::Palette::new(false)).ok_or_else(|| "couldn't draw it".to_string()))
                    .and_then(|pm| pm.save_png(&file).map_err(|e| e.to_string()))
                    .map(|_| file),
            );
        }
        if open {
            self.recap.card = Some(dlg);
        }
    }
}

fn row(ui: &mut Ui, k: &str, v: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(k).color(theme::DIM));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(v));
    });
}

fn coverage_tag(ui: &mut Ui, r: &Recap) {
    let (fg, bg) = match r.coverage {
        Coverage::Partial(_) => (theme::WARN, Color32::from_rgb(42, 36, 22)),
        _ if r.kind == Kind::Private => (theme::ACCENT, Color32::from_rgb(36, 31, 51)),
        _ => (theme::GOOD, Color32::from_rgb(27, 42, 32)),
    };
    let text = format!("{} · {} {}", r.coverage.label(r.last), n(r.matches as f64), if r.kind == Kind::Public { "matches" } else { "rooms" });
    egui::Frame::new().fill(bg).corner_radius(4).inner_margin(egui::Margin::symmetric(8, 2)).show(ui, |ui| {
        ui.label(RichText::new(text).size(12.0).color(fg));
    });
}

fn type_colour(r: &Recap) -> Color32 {
    match r.player_type.0 {
        "Bastion Merchant" => split_colour(SplitKind::Bastion),
        "Fortress Finder" => split_colour(SplitKind::Fortress),
        "The Closer" => split_colour(SplitKind::End),
        _ => theme::ACCENT,
    }
}

fn rgb(c: Color32) -> Rgb {
    Rgb(c.r(), c.g(), c.b())
}

/// The shareable PNG: 1080×1920 or 1920×1080, drawn by the export code.
fn summary_card(d: &Data, r: &Recap, portrait: bool) -> export::Page {
    let (w, h) = if portrait { (1080.0, 1920.0) } else { (1920.0, 1080.0) };
    let mut ops = vec![Op::Rect { x: 0.0, y: 0.0, w, h, c: rgb(theme::BG) }];
    let text = |ops: &mut Vec<Op>, x: f32, y: f32, size: f32, bold: bool, c: Color32, s: String| ops.push(Op::Text { x, y, size, bold, c: rgb(c), s, right: false });
    let public = r.kind == Kind::Public;
    let pad = if portrait { 90.0 } else { 110.0 };
    let head = format!("MCSR Ranked · {} recap{}", d.year, if public { "" } else { " · Private rooms" });
    text(&mut ops, pad, pad + 40.0, 32.0, false, theme::DIM, head);
    text(&mut ops, pad, pad + 140.0, 84.0, true, theme::TEXT, d.name.clone());
    match &r.elo {
        Some(e) if public => {
            let t = crate::stats::Tier::of(e.end);
            text(&mut ops, pad, pad + 210.0, 38.0, true, theme::tier_colour(t), format!("{} · peak {}", t.name(), n(e.peak as f64)));
        }
        _ => text(&mut ops, pad, pad + 210.0, 38.0, false, theme::DIM, format!("{} {}", n(r.matches as f64), if public { "ranked matches" } else { "private rooms" })),
    }
    let dash = || "–".to_string();
    let best_bastion = r.bastions.first().map(|b| crate::stats::pretty_type(&b.kind)).unwrap_or_else(dash);
    let busiest = (0..12).max_by_key(|&m| r.habits.per_month[m]).map(|m| month(m).to_string()).unwrap_or_else(dash);
    let items: Vec<(&str, String, Color32)> = if public {
        vec![
            ("Matches", n(r.matches as f64), theme::TEXT),
            ("Win rate", format!("{:.0}%", r.win_rate() * 100.0), theme::TEXT),
            ("Personal best", r.pb.as_ref().map(|p| fmt::time(p.ms)).unwrap_or_else(dash), theme::GOOD),
            ("Time playing", hours(r.play_ms), theme::TEXT),
            ("Best bastion", best_bastion, theme::TEXT),
            ("Best win streak", r.habits.best_streak.to_string(), theme::TEXT),
            ("Nemesis", r.nemesis().map(|p| p.name.clone()).unwrap_or_else(dash), theme::TEXT),
            ("Played the most", r.most_played().map(|p| p.name.clone()).unwrap_or_else(dash), theme::TEXT),
        ]
    } else {
        vec![
            ("Rooms", n(r.matches as f64), theme::TEXT),
            ("Personal best", r.pb.as_ref().map(|p| fmt::time(p.ms)).unwrap_or_else(dash), theme::GOOD),
            ("Average change", match (r.avg_first, r.avg_last) {
                (Some(a), Some(b)) => fmt::delta_ms((b.ms - a.ms) as i64),
                _ => dash(),
            }, theme::TEXT),
            ("Most improved", r.improved.first().map(|c| c.kind.name().to_string()).unwrap_or_else(dash), theme::TEXT),
            ("Fastest bastion", best_bastion, theme::TEXT),
            ("Played the most with", r.most_played().map(|p| p.name.clone()).unwrap_or_else(dash), theme::TEXT),
            ("Busiest month", busiest, theme::TEXT),
            ("Longest session", r.habits.longest_session.map(|s| duration(s.1)).unwrap_or_else(dash), theme::TEXT),
        ]
    };
    let (cols, top, col_w, row_h) = if portrait { (2, pad + 380.0, (w - pad * 2.0) / 2.0, 230.0) } else { (4, pad + 330.0, (w - pad * 2.0) / 4.0, 180.0) };
    for (i, (k, v, c)) in items.into_iter().enumerate() {
        let x = pad + (i % cols) as f32 * col_w;
        let y = top + (i / cols) as f32 * row_h;
        text(&mut ops, x, y, 30.0, false, theme::DIM, k.to_string());
        let size = if v.chars().count() > 12 { 44.0 } else { 60.0 };
        text(&mut ops, x, y + 76.0, size, true, c, v);
    }
    // player type
    let (bx, by, bw) = if portrait { (pad, top + 4.0 * 230.0 + 40.0, w - pad * 2.0) } else { (w - pad - 620.0, pad, 620.0) };
    ops.push(Op::Rect { x: bx, y: by, w: bw, h: 190.0, c: rgb(theme::CARD) });
    ops.push(Op::Rect { x: bx, y: by, w: 10.0, h: 190.0, c: rgb(type_colour(r)) });
    text(&mut ops, bx + 44.0, by + 64.0, 30.0, false, theme::DIM, "Player type".into());
    text(&mut ops, bx + 44.0, by + 140.0, 60.0, true, theme::TEXT, r.player_type.0.to_string());
    // footer
    text(&mut ops, pad, h - pad + 20.0, 28.0, false, theme::DIM, r.coverage.label(r.last));
    ops.push(Op::Text { x: w - pad, y: h - pad + 20.0, size: 28.0, bold: false, c: rgb(theme::DIM), s: "Ranked Stats".into(), right: true });
    export::Page { w, h, ops }
}
