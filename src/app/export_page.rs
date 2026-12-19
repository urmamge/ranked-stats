//! STREAM › Export: pick what to include (each section's options only show once it's ticked),
//! preview it, then save a PDF / PNG / text file or copy the text.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{self, RichText, Ui, vec2};

use super::{App, Metric, Mode, Row, Stat, Target, graph_points, opt, rolling};
use crate::export::{self, Block, Cell, Doc, ExportOptions, Format, Palette, TableCols, Tone};
use crate::loader::PlayerData;
use crate::splits::SplitKind;
use crate::stats::{self, BASTION_TYPES, MyMatch, OW_TYPES, Outcome, Tier};
use crate::{fmt, theme};

#[derive(Default)]
pub(super) struct ExportView {
    /// Loaded on first use; None inside = no font found (PNG then has no text).
    fonts: Option<Option<Arc<export::Fonts>>>,
    /// What the preview textures show, and the textures.
    preview: Option<(Doc, (Format, bool, bool, bool), Vec<egui::TextureHandle>)>,
    saved: Option<Result<PathBuf, String>>,
    copied: Option<std::time::Instant>,
    /// Runs picked for "Individual runs" (match ids).
    picked: std::collections::BTreeSet<u64>,
    #[cfg(debug_assertions)]
    test_saved: Vec<Format>,
}

/// One group of Overview numbers: (key for remembering, title, yours, theirs).
type Group = (&'static str, String, Vec<Stat>, Option<Vec<Stat>>);

/// Debug runs (RS_EXPORT_ALL): every section and column on.
#[cfg(debug_assertions)]
pub(super) fn everything(o: &mut ExportOptions) {
    let all = TableCols { mean: true, median: true, best: true, runs: true, compare: true, them: true, diff: true, faster_than: true, deaths: true, died_in: true, them_died: true, deaths_diff: true };
    *o = ExportOptions {
        format: o.format,
        wide: o.wide,
        overview: true,
        runs: true,
        r_entered: true,
        split_on: [true; 8],
        split_cols: all.clone(),
        steps: true,
        step_on: [true; 7],
        step_since: true,
        step_share: true,
        step_occasional: true,
        types: true,
        type_cols: all,
        matches: true,
        m_deaths: true,
        m_seed: true,
        graphs: true,
        g_finish: true,
        g_split: [false, false, true, false, false, false, false],
        ..ExportOptions::default()
    };
}

impl App {
    pub(super) fn export_page(&mut self, ui: &mut Ui, d: &PlayerData) {
        if self.analysis.is_none() {
            return;
        }
        let groups = self.overview_groups(d);
        let target = self.table_target();
        let names = self.analysis.as_ref().map(|a| a.splits.iter().map(|r| r.cat.label()).collect::<Vec<_>>()).unwrap_or_default();
        let before = self.settings.export.clone();
        let height = (ui.ctx().content_rect().height() - 210.0).max(300.0);
        let mode = self.mode;
        let comparing = self.comparing_player();
        let uuid = d.profile.as_ref().map(|p| p.uuid.clone()).unwrap_or_default();
        let runs: Vec<(u64, String)> = self.mode_matches(d).iter().map(|m| (m.m.id, run_line(m, &uuid))).collect();
        #[cfg(debug_assertions)]
        if self.settings.export.runs && self.export.picked.is_empty() && std::env::var_os("RS_EXPORT_ALL").is_some() {
            self.export.picked.extend(runs.iter().take(2).map(|r| r.0));
        }

        // side by side when there's room, otherwise the preview goes under the options
        let wide = ui.available_width() >= 900.0;
        let layout = if wide { egui::Layout::left_to_right(egui::Align::Min) } else { egui::Layout::top_down(egui::Align::Min) };
        ui.with_layout(layout, |ui| {
            ui.vertical(|ui| {
                ui.set_width(if wide { 450.0 } else { ui.available_width() });
                // unticked boxes would vanish into the cards otherwise
                ui.visuals_mut().widgets.inactive.bg_fill = theme::BORDER;
                egui::ScrollArea::vertical().id_salt("export-options").max_height(if wide { height } else { f32::INFINITY }).auto_shrink([false, !wide]).show(ui, |ui| {
                    options_ui(ui, &mut self.settings.export, &groups, &target, &names, mode, comparing, &runs, &mut self.export.picked);
                });
            });
            ui.add_space(10.0);
            ui.vertical(|ui| {
                let doc = self.export_doc(d, &groups, &target);
                self.export_preview(ui, &doc, d, height);
            });
        });

        if self.settings.export != before {
            self.settings.save();
            self.export.saved = None;
        }
    }

    /// The Overview's numbers, grouped as on the Overview page.
    fn overview_groups(&self, d: &PlayerData) -> Vec<Group> {
        let Some(pr) = d.profile.as_ref() else { return vec![] };
        let ms = self.mode_matches(d);
        let target = if self.comparing_player() { self.compare_data() } else { None };
        let tg = target.as_ref().map(|t| t.lock().unwrap());
        let their_pr = tg.as_ref().and_then(|t| t.profile.clone());
        let their_ms: Option<Vec<&MyMatch>> = tg.as_ref().map(|t| self.mode_matches(t));
        let mut g: Vec<Group> = vec![];
        match self.mode {
            Mode::Public => {
                let season = format!("Season {}", opt(self.current_season().map(|s| s.0), |n| n.to_string()));
                g.push(("season", season, self.season_stats(pr), their_pr.as_ref().map(|p| self.season_stats(p))));
                g.push(("lifetime", "Lifetime".into(), self.lifetime_stats(pr), their_pr.as_ref().map(|p| self.lifetime_stats(p))));
            }
            Mode::Private => {
                let theirs = match (&their_ms, &their_pr) {
                    (Some(t), Some(p)) => Some(self.private_stats(t, p)),
                    _ => None,
                };
                g.push(("private", format!("Private rooms · {}", self.settings.period.label()), self.private_stats(&ms, pr), theirs));
            }
        }
        if let Some(a) = &self.analysis {
            let theirs = match (&a.their_misc, &their_ms) {
                (Some(m), Some(t)) => Some(self.misc_stats(m, t)),
                _ => None,
            };
            let what = if self.mode == Mode::Public { "public matches" } else { "private rooms" };
            g.push(("misc", format!("From {} {what} · {}", a.n, self.settings.period.label()), self.misc_stats(&a.misc, &ms), theirs));
        }
        g
    }

    fn mode_label(&self) -> &'static str {
        match self.mode {
            Mode::Public if self.settings.include_casual => "Ranked + casual matches",
            Mode::Public => "Ranked matches",
            Mode::Private => "Private rooms",
        }
    }

    fn export_doc(&self, d: &PlayerData, groups: &[Group], t: &Target) -> Doc {
        let o = &self.settings.export;
        let Some(a) = &self.analysis else { return Doc::default() };
        let pr = d.profile.as_ref();
        let uuid = pr.map(|p| p.uuid.clone()).unwrap_or_default();
        let mut doc = Doc::default();
        if o.header {
            doc.title = pr.map(|p| p.nickname.clone()).unwrap_or_else(|| d.name.clone());
            if o.h_rank
                && let Some(p) = pr
            {
                let mut parts = vec![];
                if let Some(e) = p.elo {
                    parts.push(format!("{e} Elo"));
                    parts.push(Tier::of(e).name().to_string());
                }
                if let Some(r) = p.rank {
                    parts.push(format!("#{r}"));
                }
                if !parts.is_empty() {
                    doc.sub.push(parts.join(" · "));
                }
            }
            if o.h_period {
                doc.sub.push(format!("{} · {}", self.mode_label(), self.settings.period.label()));
            }
        }
        let cmp_note = Some(self.compare_label());

        if o.runs {
            let my_avg = |k: SplitKind| a.splits.iter().find(|r| r.cat == stats::Cat::Split(k)).and_then(|r| r.cmp.mine.mean());
            for m in self.mode_matches(d).iter().filter(|m| self.export.picked.contains(&m.m.id)) {
                doc.blocks.push(run_block(m, &uuid, o, &my_avg));
            }
        }

        if o.overview {
            for (key, title, mine, theirs) in groups {
                let theirs = theirs.as_ref().filter(|_| o.overview_them);
                let rows: Vec<Vec<Cell>> = mine
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| !o.overview_off.contains(&format!("{key}/{}", s.label)))
                    .map(|(i, s)| {
                        let mut r = vec![Cell::new(s.label), Cell::tone(&s.text, Tone::Strong)];
                        if let Some(th) = theirs {
                            let b = &th[i];
                            let (wa, wb) = match (s.num, b.num, s.better) {
                                (Some(x), Some(y), k) if k != 0 && x != y => {
                                    let a_wins = if k > 0 { x > y } else { x < y };
                                    (a_wins, !a_wins)
                                }
                                _ => (false, false),
                            };
                            if wa {
                                r[1].tone = Tone::Good;
                            }
                            r.push(Cell::tone(&b.text, if wb { Tone::Good } else { Tone::Normal }));
                        }
                        r
                    })
                    .collect();
                if !rows.is_empty() {
                    let head = if theirs.is_some() { vec![String::new(), "You".into(), t.name.clone()] } else { vec![] };
                    doc.blocks.push(Block::Table { title: title.clone(), note: None, head, rows, left: vec![] });
                }
            }
        }

        if o.splits {
            let rows: Vec<&Row> = a.splits.iter().enumerate().filter(|(i, _)| o.split_on.get(*i).copied().unwrap_or(true)).map(|(_, r)| r).collect();
            if let Some(b) = split_block("Split times", &rows, &o.split_cols, t, cmp_note.clone()) {
                doc.blocks.push(b);
            }
        }

        if o.steps {
            for k in SplitKind::ALL {
                if !o.step_on[k.index()] {
                    continue;
                }
                doc.blocks.push(step_block(a, k, o, t));
            }
        }

        if o.types {
            if o.ow
                && let Some(b) = split_block("Overworld by structure", &pick(&a.ows, &o.ow_on), &o.type_cols, t, Some("Overworld split time for each seed type.".into()))
            {
                doc.blocks.push(b);
            }
            if o.bastion
                && let Some(b) = split_block(
                    "Bastion by type",
                    &pick(&a.bastions, &o.bastion_on),
                    &o.type_cols,
                    t,
                    Some("Bastion split (entering the bastion to finding the fortress or blind travelling) for each bastion type.".into()),
                )
            {
                doc.blocks.push(b);
            }
        }

        let ms = self.mode_matches(d);
        if o.matches && !ms.is_empty() {
            let mut head = vec![];
            for (on, h) in [(o.m_date, "When"), (o.m_opp, "Opponents"), (o.m_result, "Result"), (o.m_time, "Time"), (o.m_elo, "Elo"), (o.m_deaths, "Deaths"), (o.m_seed, "Seed")] {
                if on {
                    head.push(h.to_string());
                }
            }
            // opponents, result and seed are words
            let left: Vec<usize> = head.iter().enumerate().filter(|(i, h)| *i > 0 && matches!(h.as_str(), "Opponents" | "Result" | "Seed")).map(|(i, _)| i).collect();
            if !head.is_empty() {
                let rows = ms
                    .iter()
                    .take(o.match_count)
                    .map(|m| {
                        let mut r = vec![];
                        if o.m_date {
                            r.push(Cell::new(fmt::date(m.m.date)));
                        }
                        if o.m_opp {
                            let opps: Vec<String> = m.m.opponents(&uuid).map(|p| p.nickname.clone()).collect();
                            r.push(if opps.is_empty() { Cell::tone("solo", Tone::Dim) } else { Cell::new(opps.join(", ")) });
                        }
                        if o.m_result {
                            r.push(match m.outcome(&uuid) {
                                Outcome::Win => Cell::tone("Won", Tone::Good),
                                Outcome::Loss => Cell::tone("Lost", Tone::Bad),
                                Outcome::Draw => Cell::tone("Draw", Tone::Dim),
                                Outcome::Finished => Cell::tone("Finished", Tone::Good),
                                Outcome::Unfinished => Cell::tone("Didn't finish", Tone::Dim),
                            });
                        }
                        if o.m_time {
                            r.push(match m.m.completion_for(&uuid) {
                                Some(x) => Cell::tone(fmt::time(x), Tone::Strong),
                                None => Cell::tone(fmt::time(crate::splits::player_end_ms(&m.m, &uuid)), Tone::Dim),
                            });
                        }
                        if o.m_elo {
                            r.push(match m.m.change_for(&uuid).and_then(|c| Some((c.elo?, c.change?))) {
                                Some((e, ch)) => Cell::tone(format!("{e} {ch:+}"), if ch >= 0 { Tone::Good } else { Tone::Bad }),
                                None => Cell::new(""),
                            });
                        }
                        if o.m_deaths {
                            let n = m.deaths();
                            r.push(Cell::tone(n.to_string(), if n > 0 { Tone::Bad } else { Tone::Dim }));
                        }
                        if o.m_seed {
                            r.push(Cell::new(format!(
                                "{} / {}",
                                m.m.overworld().map(stats::pretty_type).unwrap_or_default(),
                                m.m.bastion().map(stats::pretty_type).unwrap_or_default()
                            )));
                        }
                        r
                    })
                    .collect();
                let n = o.match_count.min(ms.len());
                let title = if n == 1 { "Last match".to_string() } else { format!("Last {n} matches") };
                doc.blocks.push(Block::Table { title, note: None, head, rows, left });
            }
        }

        if o.format != Format::Txt && o.graphs {
            let rules = self.rules();
            let mut add = |title: String, metric: Metric, time: bool| {
                let (pts, _) = graph_points(&ms, &uuid, metric, rules);
                if pts.is_empty() {
                    return;
                }
                let avg = rolling(&pts);
                doc.blocks.push(Block::Graph { title, time, points: pts, avg });
            };
            if o.g_elo && self.mode == Mode::Public {
                add("Elo over time".into(), Metric::Elo, false);
            }
            if o.g_finish {
                add("Finish time".into(), Metric::Finish, true);
            }
            for k in SplitKind::ALL {
                if o.g_split[k.index()] {
                    add(format!("{} split", k.name()), Metric::Split(k), true);
                }
            }
        }
        doc
    }

    pub(super) fn fonts(&mut self) -> Option<Arc<export::Fonts>> {
        self.export.fonts.get_or_insert_with(|| export::Fonts::load().map(Arc::new)).clone()
    }

    fn export_preview(&mut self, ui: &mut Ui, doc: &Doc, d: &PlayerData, height: f32) {
        let o = self.settings.export.clone();
        let text = export::to_text(doc, o.discord);
        let name = d.profile.as_ref().map(|p| p.nickname.clone()).unwrap_or_else(|| d.name.clone());

        #[cfg(debug_assertions)]
        if let Some(dir) = std::env::var_os("RS_SHOT_DIR")
            && std::env::var_os("RS_SHOTS").is_some_and(|s| s.to_string_lossy().contains("export"))
            && !self.export.test_saved.contains(&o.format)
        {
            self.export.test_saved.push(o.format);
            let _ = self.write_export(doc, &PathBuf::from(dir).join(format!("export.{}", o.format.ext())));
        }

        ui.horizontal(|ui| {
            let save = match o.format {
                Format::Pdf => "Save PDF",
                Format::Png => "Save PNG",
                Format::Txt => "Save .txt",
            };
            if ui.add(egui::Button::new(RichText::new(save).font(theme::bold(14.0))).fill(egui::Color32::from_rgb(124, 98, 214))).clicked() {
                let dir = export_dir();
                let stem = format!("{} {} {}", safe(&name), if self.mode == Mode::Public { "ranked" } else { "private" }, fmt::stamp(fmt::now()));
                let file = unused(&dir, &stem, o.format.ext());
                let r = std::fs::create_dir_all(&dir).map_err(|e| e.to_string()).and_then(|_| self.write_export(doc, &file)).map(|_| file);
                self.export.saved = Some(r);
            }
            if o.format == Format::Txt && ui.button("Copy text").clicked() {
                ui.ctx().copy_text(text.clone());
                self.export.copied = Some(std::time::Instant::now());
            }
            if self.export.copied.is_some_and(|t| t.elapsed().as_secs() < 3) {
                ui.label(RichText::new("Copied").color(theme::GOOD));
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
            }
        });
        match &self.export.saved {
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
                ui.label(RichText::new(format!("Saves to {}", export_dir().display())).size(12.0).color(theme::DIM));
            }
        }
        ui.add_space(6.0);

        match o.format {
            Format::Txt => {
                let n = text.chars().count();
                let mut info = format!("{n} characters");
                if o.discord && n > 2000 {
                    info.push_str(" · too long for one Discord message (2000, or 4000 with Nitro): turn some things off or send the .txt file");
                }
                ui.label(RichText::new(info).size(12.0).color(if o.discord && n > 2000 { theme::WARN } else { theme::DIM }));
                egui::Frame::new().fill(egui::Color32::from_rgb(13, 12, 16)).corner_radius(8).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
                    egui::ScrollArea::both().id_salt("export-text").max_height(height - 90.0).auto_shrink([false, false]).show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(&text).monospace().size(13.0)).extend());
                    });
                });
            }
            _ => {
                let key = (o.format, o.light, o.letter, o.wide);
                let fresh = self.export.preview.as_ref().is_some_and(|(pd, k, _)| pd == doc && *k == key);
                if !fresh {
                    let fonts = self.fonts();
                    let pal = Palette::new(o.light);
                    let (w, ph) = export::page_size(&o);
                    let pages = export::layout(doc, w, ph, &pal);
                    let scale = if o.format == Format::Pdf { 1.5 } else { export::png_scale(&o) };
                    let textures = pages
                        .iter()
                        .enumerate()
                        .filter_map(|(i, pg)| {
                            // keep textures inside what the GPU allows
                            let s = scale.min(8000.0 / pg.h).min(4000.0 / pg.w);
                            let pm = export::render_png(pg, s, fonts.as_deref(), &pal)?;
                            let img = egui::ColorImage::from_rgba_premultiplied([pm.width() as usize, pm.height() as usize], pm.data());
                            Some(ui.ctx().load_texture(format!("export-page-{i}"), img, egui::TextureOptions::LINEAR))
                        })
                        .collect();
                    self.export.preview = Some((doc.clone(), key, textures));
                }
                let textures = self.export.preview.as_ref().map(|p| p.2.clone()).unwrap_or_default();
                ui.label(
                    RichText::new(match o.format {
                        Format::Pdf => format!("{} page{}", textures.len(), if textures.len() == 1 { "" } else { "s" }),
                        _ => format!("{} px wide", if o.wide { 1600 } else { 1080 }),
                    })
                    .size(12.0)
                    .color(theme::DIM),
                );
                egui::ScrollArea::vertical().id_salt("export-pages").max_height(height - 90.0).auto_shrink([false, false]).show(ui, |ui| {
                    for t in &textures {
                        let [tw, th] = t.size();
                        let w = ui.available_width().min(760.0);
                        ui.add(egui::Image::new(t).fit_to_exact_size(vec2(w, w * th as f32 / tw as f32)));
                        ui.add_space(10.0);
                    }
                });
            }
        }
    }

    fn write_export(&mut self, doc: &Doc, path: &std::path::Path) -> Result<(), String> {
        let o = self.settings.export.clone();
        let pal = Palette::new(o.light);
        let (w, ph) = export::page_size(&o);
        let bytes = match o.format {
            // the file is plain text; the code block is only for pasting into Discord
            Format::Txt => export::to_text(doc, false).into_bytes(),
            Format::Pdf => export::render_pdf(&export::layout(doc, w, ph, &pal), &pal),
            Format::Png => {
                let fonts = self.fonts();
                let pages = export::layout(doc, w, None, &pal);
                let pm = export::render_png(&pages[0], export::png_scale(&o), fonts.as_deref(), &pal).ok_or("image too big")?;
                pm.encode_png().map_err(|e| e.to_string())?
            }
        };
        std::fs::write(path, bytes).map_err(|e| e.to_string())
    }
}

/// One line in the run picker: "3 Nov 22:10 · vs KhoaMC · Won 22:44.1 · Ruined Portal / Bridge".
fn run_line(m: &MyMatch, uuid: &str) -> String {
    let opps: Vec<String> = m.m.opponents(uuid).map(|p| p.nickname.clone()).collect();
    let who = if opps.is_empty() { "solo".to_string() } else { format!("vs {}", opps.join(", ")) };
    let res = match m.outcome(uuid) {
        Outcome::Win => "Won",
        Outcome::Loss => "Lost",
        Outcome::Draw => "Draw",
        Outcome::Finished => "Finished",
        Outcome::Unfinished => "Didn't finish",
    };
    let time = m.m.completion_for(uuid).map(fmt::time).unwrap_or_else(|| fmt::time(crate::splits::player_end_ms(&m.m, uuid)));
    format!(
        "{} · {who} · {res} {time} · {} / {}",
        fmt::date_time(m.m.date),
        m.m.overworld().map(stats::pretty_type).unwrap_or_default(),
        m.m.bastion().map(stats::pretty_type).unwrap_or_default()
    )
}

/// One run, split by split.
fn run_block(m: &MyMatch, uuid: &str, o: &ExportOptions, my_avg: &dyn Fn(SplitKind) -> Option<f64>) -> Block {
    let opp = m.opps.first().map(|(u, s)| (m.m.players.iter().find(|p| p.uuid == *u).map(|p| p.nickname.clone()).unwrap_or_else(|| "Opponent".into()), s));
    let mut head = vec!["Split".to_string()];
    if o.r_time {
        head.push("Time".into());
    }
    if o.r_entered {
        head.push("Entered at".into());
    }
    if o.r_avg {
        head.push("vs your avg".into());
    }
    if o.r_deaths {
        head.push("Deaths".into());
    }
    if o.r_opp
        && let Some((n, _)) = &opp
    {
        head.push(n.clone());
        head.push(format!("vs {n}"));
    }
    let rows = m
        .mine
        .iter()
        .map(|s| {
            let mut name = s.kind.name().to_string();
            if s.attempt > 0 {
                name.push_str(&format!(" (seed {})", s.attempt + 1));
            }
            if !s.finished {
                name.push_str(" (not finished)");
            }
            let mut v = vec![Cell::tone(name, if s.finished { Tone::Normal } else { Tone::Dim })];
            let dur = s.duration() as f64;
            if o.r_time {
                v.push(Cell::tone(fmt::time(s.duration()), Tone::Strong));
            }
            if o.r_entered {
                v.push(Cell::new(fmt::time(s.start_ms)));
            }
            if o.r_avg {
                v.push(match my_avg(s.kind).filter(|_| s.finished) {
                    Some(a) => Cell::tone(fmt::delta(dur - a), diff_tone((dur - a) / 10_000.0)),
                    None => Cell::new("–"),
                });
            }
            if o.r_deaths {
                v.push(if s.deaths > 0 { Cell::tone(s.deaths.to_string(), Tone::Bad) } else { Cell::tone("0", Tone::Dim) });
            }
            if o.r_opp
                && let Some((_, os)) = &opp
            {
                let theirs = os.iter().find(|x| x.kind == s.kind && x.finished);
                v.push(Cell::new(theirs.map(|x| fmt::time(x.duration())).unwrap_or_else(|| "–".into())));
                v.push(match theirs.filter(|_| s.finished) {
                    Some(x) => {
                        let d = dur - x.duration() as f64;
                        Cell::tone(fmt::delta(d), diff_tone(d / 10_000.0))
                    }
                    None => Cell::new("–"),
                });
            }
            v
        })
        .collect();
    let title = format!("Run · {}", run_line(m, uuid).split(" · ").take(3).collect::<Vec<_>>().join(" · "));
    let mut note = vec![format!(
        "Seed: {} / {}",
        m.m.overworld().map(stats::pretty_type).unwrap_or_default(),
        m.m.bastion().map(stats::pretty_type).unwrap_or_default()
    )];
    if let Some((e, ch)) = m.m.change_for(uuid).and_then(|c| Some((c.elo?, c.change?))) {
        note.push(format!("Elo {e} {ch:+}"));
    }
    Block::Table { title, note: Some(note.join(" · ")), head, rows, left: vec![] }
}

fn pick<'a>(rows: &'a [Row], on: &[bool]) -> Vec<&'a Row> {
    rows.iter().enumerate().filter(|(i, _)| on.get(*i).copied().unwrap_or(true)).map(|(_, r)| r).collect()
}

pub(super) fn export_dir() -> PathBuf {
    dirs::document_dir().unwrap_or_else(|| PathBuf::from(".")).join("Ranked Stats exports")
}

/// `stem.ext`, or `stem (2).ext` and so on if there's already one.
fn unused(dir: &std::path::Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    (2..).map(|n| dir.join(format!("{stem} ({n}).{ext}"))).find(|p| !p.exists()).unwrap()
}

pub(super) fn safe(name: &str) -> String {
    name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect()
}

fn diff_tone(d: f64) -> Tone {
    if d.abs() < 0.03 {
        Tone::Normal
    } else if d < 0.0 {
        Tone::Good
    } else {
        Tone::Bad
    }
}

/// A split-style table (splits, overworld types, bastion types) with the chosen columns.
fn split_block(title: &str, rows: &[&Row], c: &TableCols, t: &Target, note: Option<String>) -> Option<Block> {
    if rows.is_empty() {
        return None;
    }
    let cmp = c.compare;
    let deaths = c.deaths;
    let mut head = vec![String::new()];
    let cols: [(bool, String); 11] = [
        (c.mean, "Average".into()),
        (c.median, "Median".into()),
        (c.best, "Best".into()),
        (c.runs, "Runs".into()),
        (cmp && c.them, format!("{} avg", t.name)),
        (cmp && c.diff, "Difference".into()),
        (cmp && c.faster_than && !t.player, "Faster than".into()),
        (deaths && c.died_in, "You died in".into()),
        (deaths && c.them_died, format!("{} died in", t.name)),
        (deaths && c.deaths_diff, "Deaths vs them".into()),
        (false, String::new()),
    ];
    head.extend(cols.iter().filter(|x| x.0).map(|x| x.1.clone()));
    if head.len() == 1 {
        return None;
    }
    let rows = rows
        .iter()
        .map(|r| {
            let m = &r.cmp;
            let mut v = vec![Cell::new(r.cat.label())];
            if c.mean {
                v.push(Cell::tone(opt(m.mine.mean(), fmt::time_f), Tone::Strong));
            }
            if c.median {
                v.push(Cell::new(opt(m.mine.median(), fmt::time_f)));
            }
            if c.best {
                v.push(Cell::new(opt(m.mine.best(), fmt::time)));
            }
            if c.runs {
                v.push(Cell::new(m.mine.times.len().to_string()));
            }
            if cmp && c.them {
                v.push(Cell::new(opt(m.others.mean(), fmt::time_f)));
            }
            if cmp && c.diff {
                v.push(match m.time_diff() {
                    Some(d) => Cell::tone(format!("{} {}", fmt::pct(d.abs()), if d < 0.0 { "faster" } else { "slower" }), diff_tone(d)),
                    None => Cell::new("–"),
                });
            }
            if cmp && c.faster_than && !t.player {
                v.push(Cell::new(opt(m.percentile(), fmt::pct)));
            }
            if deaths && c.died_in {
                v.push(Cell::new(opt(m.mine.death_rate(), fmt::pct)));
            }
            if deaths && c.them_died {
                v.push(Cell::new(opt(m.others.death_rate(), fmt::pct)));
            }
            if deaths && c.deaths_diff {
                v.push(match m.death_diff() {
                    Some(d) if m.mine.entries >= 3 => Cell::tone(format!("{} {}", fmt::pct(d.abs()), if d >= 0.0 { "more" } else { "less" }), diff_tone(d)),
                    _ => Cell::new("–"),
                });
            }
            v
        })
        .collect();
    let note = if cmp || deaths { note } else { note.filter(|n| !n.starts_with("Compared")) };
    Some(Block::Table { title: title.into(), note, head, rows, left: vec![] })
}

/// One split's step breakdown, as on the Splits page.
fn step_block(a: &super::Analysis, k: SplitKind, o: &ExportOptions, t: &Target) -> Block {
    let st = &a.steps[k.index()];
    let title = format!("Steps · {}", k.name());
    if !st.rows.iter().any(|r| r.event.is_some()) {
        let why = if st.mine_runs == 0 && st.others_runs == 0 { "No finished splits here yet" } else { "Nothing the API records happens inside this split" };
        return Block::Table { title, note: None, head: vec![], rows: vec![vec![Cell::tone(why, Tone::Dim)]], left: vec![] };
    }
    let them = if t.player { "them" } else { "rank" };
    let mut head = vec!["Step".to_string(), "You".into()];
    if o.step_them {
        head.push(t.name.clone());
    }
    if o.step_diff {
        head.push("Difference".into());
    }
    if o.step_since {
        head.push("Since last step".into());
    }
    if o.step_share {
        head.push(format!("Happens (you / {them})"));
    }
    let mut rows = vec![];
    let mut prev = Some(0.0);
    for r in &st.rows {
        let usual = r.usual();
        let d = r.diff();
        let since = match (d, prev) {
            (Some(d), Some(p)) if usual => Some(d - p),
            _ => None,
        };
        if usual && d.is_some() {
            prev = d;
        }
        if !usual && !o.step_occasional {
            continue;
        }
        let mut name = match &r.event {
            Some(e) => crate::splits::step_label(e),
            None => format!("{} done", k.name()),
        };
        if !usual {
            name.push_str(" (sometimes)");
        }
        let mut v = vec![Cell::tone(name, if usual { Tone::Normal } else { Tone::Dim }), Cell::tone(opt(r.mine, fmt::time_f), if usual { Tone::Strong } else { Tone::Dim })];
        if o.step_them {
            v.push(Cell::new(opt(r.others, fmt::time_f)));
        }
        if o.step_diff {
            v.push(match d {
                Some(d) => Cell::tone(fmt::delta(d), diff_tone(d / 10_000.0)),
                None => Cell::new("–"),
            });
        }
        if o.step_since {
            v.push(match since {
                Some(s) => Cell::tone(fmt::delta(s), diff_tone(s / 10_000.0)),
                None => Cell::new("–"),
            });
        }
        if o.step_share {
            v.push(Cell::new(format!("{} / {}", opt(r.mine_share, fmt::pct), opt(r.others_share, fmt::pct))));
        }
        rows.push(v);
    }
    let note = format!(
        "Medians, timed from the start of the split, from {} of your finished {} splits and {} of {}.",
        st.mine_runs,
        k.name(),
        st.others_runs,
        if t.player { t.name.clone() } else { "the comparison group's".into() }
    );
    Block::Table { title, note: Some(note), head, rows, left: vec![] }
}

// ---------- the options column ----------

fn section(ui: &mut Ui, on: &mut bool, title: &str, hint: &str, body: impl FnOnce(&mut Ui)) {
    let stroke = if *on { theme::BORDER } else { theme::CARD };
    egui::Frame::new().fill(theme::CARD).stroke(egui::Stroke::new(1.0, stroke)).corner_radius(8).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.checkbox(on, RichText::new(title).font(theme::bold(15.0)));
            ui.label(RichText::new(hint).size(12.5).color(theme::DIM));
        });
        if *on {
            ui.add_space(4.0);
            ui.indent(title, body);
        }
    });
    ui.add_space(6.0);
}

fn chips(ui: &mut Ui, label: &str, items: Vec<(String, &mut bool)>) {
    ui.label(RichText::new(label).size(12.5).color(theme::DIM));
    ui.horizontal_wrapped(|ui| {
        for (l, v) in items {
            if ui.add(egui::Button::selectable(*v, l)).clicked() {
                *v = !*v;
            }
        }
    });
    ui.add_space(2.0);
}

fn cols_ui(ui: &mut Ui, c: &mut TableCols, t: &Target) {
    chips(
        ui,
        "Your numbers",
        vec![("Average".into(), &mut c.mean), ("Median".into(), &mut c.median), ("Best".into(), &mut c.best), ("Runs counted".into(), &mut c.runs)],
    );
    ui.checkbox(&mut c.compare, format!("Compare with {}", t.name));
    if c.compare {
        ui.indent("cmp", |ui| {
            let mut v = vec![(format!("{} average", t.name), &mut c.them), ("Difference".to_string(), &mut c.diff)];
            if !t.player {
                v.push(("Faster than (percentile)".into(), &mut c.faster_than));
            }
            chips(ui, "Show", v);
        });
    }
    ui.checkbox(&mut c.deaths, "Deaths");
    if c.deaths {
        ui.indent("deaths", |ui| {
            let mut v = vec![("How often you died in it".to_string(), &mut c.died_in)];
            if c.compare {
                v.push((format!("{} died in", t.name), &mut c.them_died));
                v.push(("Difference".into(), &mut c.deaths_diff));
            }
            chips(ui, "Show", v);
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn options_ui(
    ui: &mut Ui,
    o: &mut ExportOptions,
    groups: &[Group],
    t: &Target,
    split_names: &[String],
    mode: Mode,
    comparing: bool,
    runs: &[(u64, String)],
    picked: &mut std::collections::BTreeSet<u64>,
) {
    egui::Frame::new().fill(theme::CARD).corner_radius(8).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("Format").font(theme::bold(15.0)));
            ui.add_space(8.0);
            for (f, l) in [(Format::Pdf, "PDF"), (Format::Png, "PNG"), (Format::Txt, "Text")] {
                ui.selectable_value(&mut o.format, f, RichText::new(l).font(theme::bold(14.0)));
            }
        });
        ui.horizontal_wrapped(|ui| match o.format {
            Format::Txt => {
                ui.selectable_value(&mut o.discord, true, "Discord code block");
                ui.selectable_value(&mut o.discord, false, "Plain text");
            }
            Format::Pdf => {
                ui.selectable_value(&mut o.letter, false, "A4");
                ui.selectable_value(&mut o.letter, true, "Letter");
                ui.separator();
                ui.selectable_value(&mut o.light, false, "Dark");
                ui.selectable_value(&mut o.light, true, "Light");
            }
            Format::Png => {
                ui.selectable_value(&mut o.wide, false, "1080 px");
                ui.selectable_value(&mut o.wide, true, "1600 px");
                ui.separator();
                ui.selectable_value(&mut o.light, false, "Dark");
                ui.selectable_value(&mut o.light, true, "Light");
            }
        });
        if o.format == Format::Txt {
            ui.label(RichText::new("Copy text adds the code block; a saved .txt is plain.").size(12.0).color(theme::DIM));
        }
    });
    ui.add_space(8.0);
    ui.label(RichText::new("WHAT TO INCLUDE").size(11.0).color(theme::DIM));
    ui.label(RichText::new("Uses the player, Public / Private tab, period and comparison chosen above.").size(12.0).color(theme::DIM));
    ui.add_space(4.0);

    let mut header = o.header;
    section(ui, &mut header, "Player header", "name at the top", |ui| {
        chips(ui, "Also show", vec![("Elo, rank and place".into(), &mut o.h_rank), ("Period and match type".into(), &mut o.h_period)]);
    });
    o.header = header;

    let mut on = o.runs;
    let hint = if picked.is_empty() { "pick one or more runs".to_string() } else { format!("{} picked", picked.len()) };
    section(ui, &mut on, "Individual runs", &hint, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} runs in this period", runs.len())).size(12.5).color(theme::DIM));
            if ui.small_button("Newest").clicked() {
                picked.clear();
                picked.extend(runs.first().map(|r| r.0));
            }
            if ui.small_button("Clear").clicked() {
                picked.clear();
            }
        });
        egui::Frame::new().fill(theme::PANEL).corner_radius(6).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("export-runs").max_height(240.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if runs.is_empty() {
                    ui.label(RichText::new("No runs here. Pick another period or tab above.").color(theme::DIM));
                }
                for (id, line) in runs {
                    let mut sel = picked.contains(id);
                    if ui.checkbox(&mut sel, RichText::new(line).size(12.5)).changed() {
                        if sel {
                            picked.insert(*id);
                        } else {
                            picked.remove(id);
                        }
                    }
                }
            });
        });
        ui.add_space(4.0);
        chips(
            ui,
            "For each run show",
            vec![
                ("Split times".into(), &mut o.r_time),
                ("When each split started".into(), &mut o.r_entered),
                ("Difference from your average".into(), &mut o.r_avg),
                ("Deaths".into(), &mut o.r_deaths),
                ("Opponent's splits".into(), &mut o.r_opp),
            ],
        );
    });
    o.runs = on;

    let mut on = o.overview;
    section(ui, &mut on, "Overview numbers", "the stats from Overview", |ui| {
        for (key, title, stats, _) in groups {
            ui.label(RichText::new(title).size(12.5).color(theme::DIM));
            ui.horizontal_wrapped(|ui| {
                for s in stats {
                    let k = format!("{key}/{}", s.label);
                    let sel = !o.overview_off.contains(&k);
                    if ui.add(egui::Button::selectable(sel, s.label)).clicked() {
                        if sel {
                            o.overview_off.push(k);
                        } else {
                            o.overview_off.retain(|x| x != &k);
                        }
                    }
                }
            });
            ui.add_space(2.0);
        }
        if comparing {
            ui.checkbox(&mut o.overview_them, format!("{}'s numbers beside yours", t.name));
        }
    });
    o.overview = on;

    let mut on = o.splits;
    section(ui, &mut on, "Split times", "one line per split", |ui| {
        chips(ui, "Splits", split_names.iter().cloned().zip(o.split_on.iter_mut()).collect());
        cols_ui(ui, &mut o.split_cols, t);
    });
    o.splits = on;

    let mut on = o.steps;
    section(ui, &mut on, "Step breakdown", "the steps inside a split", |ui| {
        chips(ui, "Which splits", SplitKind::ALL.iter().map(|k| k.name().to_string()).zip(o.step_on.iter_mut()).collect());
        if o.step_on[SplitKind::Blind.index()] || o.step_on[SplitKind::Stronghold.index()] {
            ui.label(RichText::new("Blind and Stronghold have no recorded steps, so they only get a line saying so.").size(12.0).color(theme::DIM));
        }
        chips(
            ui,
            "Columns",
            vec![
                (t.name.clone(), &mut o.step_them),
                ("Difference".into(), &mut o.step_diff),
                ("Since last step".into(), &mut o.step_since),
                ("How often it happens".into(), &mut o.step_share),
            ],
        );
        ui.checkbox(&mut o.step_occasional, "Include steps that only happen sometimes");
    });
    o.steps = on;

    let mut on = o.types;
    section(ui, &mut on, "Overworld & bastion types", "how each seed type goes", |ui| {
        ui.checkbox(&mut o.ow, "Overworld types");
        if o.ow {
            ui.indent("ow", |ui| chips(ui, "Which", OW_TYPES.iter().map(|x| stats::pretty_type(x)).zip(o.ow_on.iter_mut()).collect()));
        }
        ui.checkbox(&mut o.bastion, "Bastion types");
        if o.bastion {
            ui.indent("bastion", |ui| chips(ui, "Which", BASTION_TYPES.iter().map(|x| stats::pretty_type(x)).zip(o.bastion_on.iter_mut()).collect()));
        }
        if o.ow || o.bastion {
            cols_ui(ui, &mut o.type_cols, t);
        }
    });
    o.types = on;

    let mut on = o.matches;
    section(ui, &mut on, "Recent matches", "a short match list", |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("How many").size(12.5).color(theme::DIM));
            for n in [5, 10, 20, 50] {
                ui.selectable_value(&mut o.match_count, n, n.to_string());
            }
        });
        let mut v = vec![("Date".to_string(), &mut o.m_date), ("Opponents".into(), &mut o.m_opp), ("Result".into(), &mut o.m_result), ("Time".into(), &mut o.m_time)];
        if mode == Mode::Public {
            v.push(("Elo change".into(), &mut o.m_elo));
        }
        v.push(("Deaths".into(), &mut o.m_deaths));
        v.push(("Seed type".into(), &mut o.m_seed));
        chips(ui, "Columns", v);
    });
    o.matches = on;

    if o.format != Format::Txt {
        let mut on = o.graphs;
        section(ui, &mut on, "Graphs", "PDF and PNG only", |ui| {
            let mut v = vec![];
            if mode == Mode::Public {
                v.push(("Elo".to_string(), &mut o.g_elo));
            }
            v.push(("Finish time".into(), &mut o.g_finish));
            chips(ui, "Over time", v);
            chips(ui, "Split times over time", SplitKind::ALL.iter().map(|k| k.name().to_string()).zip(o.g_split.iter_mut()).collect());
        });
        o.graphs = on;
    }
}
