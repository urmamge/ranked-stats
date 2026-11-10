use std::sync::Arc;
use std::sync::atomic::Ordering;

use eframe::egui::{self, Color32, RichText, Sense, Ui, vec2};

use crate::api::{Api, Res};
use crate::baseline::Baseline;
use crate::charts;
use crate::config::{Period, Settings, TierChoice};
use crate::fmt;
use crate::loader::{self, Decision, PlayerData, PlayerHandle, Shared};
use crate::model::{self, Leaderboard, Live, RecordEntry, WeeklyRace};
use crate::splits::SplitKind;
use crate::stats::{self, BASTION_TYPES, Cat, Comparison, HeadToHead, MyMatch, OW_TYPES, Outcome, Rules, Run, Tier};
use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Overview,
    Splits,
    Types,
    Matches,
    Graphs,
    Leaderboard,
    Race,
    Live,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
enum Mode {
    Public,
    Private,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Metric {
    Elo,
    Finish,
    Split(SplitKind),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LbKind {
    Elo,
    Phase,
    Records,
}

type Fetch<T> = Shared<Option<Res<T>>>;

enum LbData {
    Board(Leaderboard),
    Records(Vec<RecordEntry>),
}

struct Row {
    cat: Cat,
    cmp: Comparison,
    h2h: Option<HeadToHead>,
}

#[derive(PartialEq, Clone)]
struct AnalysisKey {
    player: String,
    matches: usize,
    baseline: (u32, usize),
    mode: Mode,
    rules: Rules,
    tier: Option<Tier>,
    period: Period,
    casual: bool,
}

struct Analysis {
    key: AnalysisKey,
    splits: Vec<Row>,
    ows: Vec<Row>,
    bastions: Vec<Row>,
    /// Matches analysed in this tab.
    n: usize,
    misc: stats::Misc,
    others_runs: usize,
}

pub struct App {
    api: Arc<Api>,
    baseline: Arc<Baseline>,
    settings: Settings,
    draft: Option<Settings>,
    search: String,
    player: Option<PlayerHandle>,
    /// Days typed into the custom period box.
    custom_days: u32,
    season_retry: Option<std::time::Instant>,
    /// Previous season's leaderboard: its end is when the current season started (the API's
    /// own `startsAt` for the current season moves forward every day).
    season_prev: Option<(u32, Fetch<Leaderboard>)>,
    page: Page,
    mode: Mode,
    season: Option<Fetch<Leaderboard>>,
    analysis: Option<Analysis>,
    selected_match: Option<u64>,
    metric: Metric,
    lb_kind: LbKind,
    lb_season: Option<u32>,
    lb: Option<(LbKind, Option<u32>, Fetch<LbData>)>,
    race_id: Option<u32>,
    race: Option<(Option<u32>, Fetch<WeeklyRace>)>,
    live: Option<Fetch<Live>>,
    open_player: Option<String>,
    #[cfg(debug_assertions)]
    shots: Option<crate::selftest::Shots>,
}

fn waker(ctx: &egui::Context) -> impl Fn() + Send + Clone + 'static {
    let ctx = ctx.clone();
    move || ctx.request_repaint()
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> App {
        theme::fonts(&cc.egui_ctx);
        theme::apply(&cc.egui_ctx);
        let settings = Settings::load();
        let api = Arc::new(Api::new(crate::config::cache_dir()));
        let baseline = Arc::new(Baseline::new(crate::config::data_dir().join("comparison")));
        {
            let b = baseline.clone();
            let a = api.clone();
            let w = waker(&cc.egui_ctx);
            std::thread::spawn(move || b.crawl(a, w));
        }
        let a = api.clone();
        let season = loader::fetch(move || a.leaderboard(None), waker(&cc.egui_ctx));
        let mut app = App {
            api,
            baseline,
            search: String::new(),
            player: None,
            custom_days: 14,
            season_retry: None,
            season_prev: None,
            page: Page::Overview,
            mode: Mode::Public,
            season: Some(season),
            analysis: None,
            selected_match: None,
            metric: Metric::Finish,
            lb_kind: LbKind::Elo,
            lb_season: None,
            lb: None,
            race_id: None,
            race: None,
            live: None,
            open_player: None,
            draft: None,
            settings,
            #[cfg(debug_assertions)]
            shots: crate::selftest::Shots::from_env(),
        };
        // screenshot runs can pick a period without saving it
        #[cfg(debug_assertions)]
        if let Ok(p) = std::env::var("RS_PERIOD") {
            app.settings.period = match p.as_str() {
                "lifetime" => Period::Lifetime,
                "season" => Period::Season,
                d => Period::Days(d.parse().unwrap_or(30)),
            };
        }
        if !app.settings.default_player.trim().is_empty() {
            app.open_player = Some(app.settings.default_player.clone());
        }
        app
    }

    fn load_player(&mut self, ctx: &egui::Context, name: String) {
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        self.search = name.clone();
        self.selected_match = None;
        self.analysis = None;
        if let Some(old) = &self.player {
            old.ctl.cancel.store(true, Ordering::Relaxed);
        }
        let season = self.current_season();
        self.player = Some(loader::load_player(
            self.api.clone(),
            self.baseline.clone(),
            loader::LoadArgs {
                name,
                since: self.settings.period.since(season.map(|s| s.1)),
                period: self.settings.period,
                season_start: season.map(|s| s.1),
                include_casual: self.settings.include_casual,
                current_season: season.map(|s| s.0),
                players_dir: crate::config::cache_dir().join("players"),
            },
            waker(ctx),
        ));
        if matches!(self.page, Page::Leaderboard | Page::Race | Page::Live) {
            self.page = Page::Overview;
        }
    }

    /// (current season number, its start) once known.
    /// (current season, when it started).
    fn current_season(&self) -> Option<(u32, i64)> {
        let fetched = self.season.as_ref().and_then(|f| match f.lock().unwrap().as_ref() {
            Some(Ok(lb)) => lb.season.as_ref().map(|s| s.number),
            _ => None,
        });
        match (fetched, self.settings.season_started) {
            (Some(n), Some((k, start))) if n == k => Some((n, start)),
            // start not looked up yet: seasons run about 3-4 months
            (Some(n), _) => Some((n, fmt::now() - 75 * 86400)),
            (None, known) => known,
        }
    }

    /// Oldest match date the player pages use.
    fn since(&self) -> i64 {
        self.settings.period.since(self.current_season().map(|s| s.1))
    }

    /// The season "This season" means, if that's the period.
    fn season_only(&self) -> Option<u32> {
        (self.settings.period == Period::Season).then(|| self.current_season().map(|s| s.0)).flatten()
    }

    fn reload_player(&mut self) {
        if let Some(p) = &self.player {
            self.open_player = Some(p.data.lock().unwrap().name.clone());
        }
    }

    /// Season whose ranked matches are the comparison data.
    fn compare_season(&self) -> Option<u32> {
        if let Some(s) = self.settings.compare_season {
            return Some(s);
        }
        let (n, start) = self.current_season()?;
        // A new season has few matches and players haven't settled into their Elo yet.
        if fmt::now() - start < 21 * 86400 && n > 1 { Some(n - 1) } else { Some(n) }
    }

    fn rules(&self) -> Rules {
        match self.mode {
            Mode::Public => self.settings.public_rules,
            Mode::Private => self.settings.private_rules,
        }
    }

    fn tier_for(&self, d: &PlayerData) -> Option<Tier> {
        match self.settings.compare_tier {
            TierChoice::All => None,
            TierChoice::Tier(t) => Some(t),
            TierChoice::Auto => {
                let elo = d.profile.as_ref().and_then(|p| p.elo).or_else(|| d.season_elos.last().map(|s| s.1));
                elo.map(Tier::of)
            }
        }
    }

    fn mode_matches<'a>(&self, d: &'a PlayerData) -> Vec<&'a MyMatch> {
        let since = self.since();
        let season_only = self.season_only();
        d.matches
            .iter()
            .filter(|m| match self.mode {
                Mode::Public => stats::is_public(m.m.match_type, self.settings.include_casual),
                Mode::Private => m.m.match_type == model::PRIVATE,
            })
            .filter(|m| m.m.date >= since && season_only.is_none_or(|s| m.m.season == Some(s)))
            .collect()
    }

    fn ensure_analysis(&mut self, d: &PlayerData) {
        let season = self.compare_season();
        let base = season.map(|s| self.baseline.get(s));
        let key = AnalysisKey {
            player: d.name.clone(),
            matches: d.matches.len(),
            // recompute every 25 new comparison matches, not every one
            baseline: (season.unwrap_or(0), base.as_ref().map(|b| b.matches / 25).unwrap_or(0)),
            mode: self.mode,
            rules: self.rules(),
            tier: self.tier_for(d),
            period: self.settings.period,
            casual: self.settings.include_casual,
        };
        if self.analysis.as_ref().is_some_and(|a| a.key == key) {
            return;
        }
        let uuid = d.profile.as_ref().map(|p| p.uuid.clone()).unwrap_or_default();
        let mine_m = self.mode_matches(d);
        let mine: Vec<&Run> = mine_m.iter().map(|m| &m.run).collect();
        let others: Vec<&Run> = base
            .as_ref()
            .map(|b| b.runs.iter().filter(|r| key.tier.is_none_or(|t| t.contains(r.elo))).collect())
            .unwrap_or_default();
        let rules = key.rules;
        let row = |cat: Cat, h2h: bool| Row {
            cmp: Comparison {
                mine: stats::summarise(mine.iter().copied(), &cat, rules),
                others: stats::summarise(others.iter().copied(), &cat, rules),
            },
            h2h: match (&cat, h2h) {
                (Cat::Split(k), true) => Some(stats::head_to_head(&mine_m, *k)),
                _ => None,
            },
            cat,
        };
        let h2h = self.mode == Mode::Public;
        let mut splits: Vec<Row> = SplitKind::ALL.iter().map(|k| row(Cat::Split(*k), h2h)).collect();
        splits.insert(5, row(Cat::FortBlind, false));
        let ows = OW_TYPES.iter().map(|t| row(Cat::Ow(t.to_string()), false)).collect();
        let bastions = BASTION_TYPES.iter().map(|t| row(Cat::Bastion(t.to_string()), false)).collect();
        self.analysis = Some(Analysis {
            n: mine_m.len(),
            misc: stats::misc(&mine_m, &uuid),
            others_runs: others.len(),
            key,
            splits,
            ows,
            bastions,
        });
    }
}

// ---------- small widgets ----------

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).font(theme::bold(20.0)));
    ui.add_space(2.0);
}

fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(theme::PANEL)
        .stroke(egui::Stroke::new(1.0, theme::BORDER))
        .corner_radius(10)
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
}

/// Label above a big value, for stat grids.
fn stat(ui: &mut Ui, label: &str, value: String, hint: &str) {
    ui.vertical(|ui| {
        ui.set_min_width(120.0);
        ui.label(RichText::new(label).size(12.5).color(theme::DIM));
        let r = ui.label(RichText::new(value).font(theme::bold(19.0)));
        if !hint.is_empty() {
            r.on_hover_text(hint);
        }
    });
}

fn stat_grid(ui: &mut Ui, id: &str, items: Vec<(&str, String, &str)>) {
    let cols = ((ui.available_width() / 150.0) as usize).clamp(2, 6);
    egui::Grid::new(id).spacing([18.0, 14.0]).show(ui, |ui| {
        for (i, (l, v, h)) in items.into_iter().enumerate() {
            stat(ui, l, v, h);
            if (i + 1) % cols == 0 {
                ui.end_row();
            }
        }
    });
}

fn opt<T>(v: Option<T>, f: impl Fn(T) -> String) -> String {
    v.map(f).unwrap_or_else(|| "–".into())
}

/// Green when lower is better and it's lower.
fn diff_colour(d: f64, lower_is_better: bool) -> Color32 {
    let good = if lower_is_better { d < 0.0 } else { d > 0.0 };
    if d.abs() < 0.03 {
        theme::TEXT
    } else if good {
        theme::GOOD
    } else {
        theme::BAD
    }
}

fn open_url(url: &str) {
    if url.starts_with("https://") || url.starts_with("http://") {
        let _ = std::process::Command::new("explorer").arg(url).spawn();
    }
}

fn player_link(ui: &mut Ui, name: &str, open: &mut Option<String>) {
    let r = ui.add(egui::Label::new(RichText::new(name).color(theme::ACCENT)).sense(Sense::click()));
    if r.on_hover_text("Open this player").clicked() {
        *open = Some(name.to_string());
    }
}

fn type_tag(t: u8) -> (&'static str, Color32) {
    match t {
        model::RANKED => ("Ranked", theme::ACCENT),
        model::PRIVATE => ("Private", theme::WARN),
        model::CASUAL => ("Casual", theme::DIM),
        _ => ("Event", theme::DIM),
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some(name) = self.open_player.take() {
            self.load_player(&ctx, name);
        }
        #[cfg(debug_assertions)]
        self.selftest_step(&ctx);
        // Keep the comparison crawler on the season we compare against.
        if let Some(s) = self.compare_season() {
            *self.baseline.want.lock().unwrap() = Some((s, self.settings.baseline_target));
        }

        egui::Panel::top("top")
            .frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::symmetric(14, 10)))
            .show(ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("status")
            .frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::symmetric(14, 5)))
            .show(ui, |ui| self.status_bar(ui));
        egui::Panel::left("nav")
            .resizable(false)
            .exact_size(176.0)
            .frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::same(12)))
            .show(ui, |ui| self.nav(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BG).inner_margin(egui::Margin::same(18)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.page(ui));
            });
        self.settings_window(&ctx);
        self.confirm_dialog(&ctx);
        self.keep_season(&ctx);
    }
}

impl App {
    /// Remembers the current season (for when the API can't be reached) and retries the
    /// lookup when it failed.
    fn keep_season(&mut self, ctx: &egui::Context) {
        let state = self.season.as_ref().map(|f| match f.lock().unwrap().as_ref() {
            None => None,
            Some(Ok(lb)) => Some(lb.season.as_ref().map(|s| (s.number, s.starts_at))),
            Some(Err(_)) => Some(None),
        });
        match state {
            Some(Some(Some((n, _)))) => {
                if self.settings.season_started.is_some_and(|k| k.0 == n) {
                    return;
                }
                if n <= 1 {
                    return;
                }
                if self.season_prev.as_ref().is_none_or(|(s, _)| *s != n) {
                    let a = self.api.clone();
                    self.season_prev = Some((n, loader::fetch(move || a.leaderboard(Some(n - 1)), waker(ctx))));
                }
                let (end, failed) = match self.season_prev.as_ref().map(|(_, f)| f.lock().unwrap().as_ref().map(|r| r.as_ref().ok().and_then(|lb| lb.season.as_ref().map(|s| s.ends_at)))) {
                    Some(Some(Some(e))) => (Some(e), false),
                    Some(Some(None)) => (None, true),
                    _ => (None, false),
                };
                if failed {
                    // e.g. hit the API limit: try again in a minute
                    let now = std::time::Instant::now();
                    match self.season_retry {
                        None => self.season_retry = Some(now + std::time::Duration::from_secs(60)),
                        Some(t) if now >= t => {
                            self.season_retry = None;
                            self.season_prev = None;
                        }
                        Some(_) => ctx.request_repaint_after(std::time::Duration::from_secs(5)),
                    }
                }
                if let Some(start) = end {
                    self.settings.season_started = Some((n, start));
                    self.settings.save();
                    self.analysis = None;
                }
            }
            Some(Some(None)) => {
                let now = std::time::Instant::now();
                match self.season_retry {
                    None => self.season_retry = Some(now + std::time::Duration::from_secs(60)),
                    Some(t) if now >= t => {
                        self.season_retry = None;
                        let a = self.api.clone();
                        self.season = Some(loader::fetch(move || a.leaderboard(None), waker(ctx)));
                    }
                    Some(_) => ctx.request_repaint_after(std::time::Duration::from_secs(5)),
                }
            }
            _ => {}
        }
    }

    /// Asks before downloading a lot of matches for a player.
    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(p) = self.player.clone() else { return };
        let (confirm, name) = {
            let d = p.data.lock().unwrap();
            (d.confirm.clone(), d.profile.as_ref().map(|p| p.nickname.clone()).unwrap_or_else(|| d.name.clone()))
        };
        let Some(c) = confirm else { return };
        let budget = self.api.budget();
        let left = budget.map(|b| b.remaining as usize).unwrap_or(500);
        let resets = budget.map(|b| b.resets_at.saturating_duration_since(std::time::Instant::now()).as_secs());
        let mut decision = None;
        let resp = egui::Modal::new(egui::Id::unique("confirm-download")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(RichText::new(format!("Download {name}'s matches?")).font(theme::bold(18.0)));
            ui.add_space(6.0);
            let period = self.settings.period.label().to_lowercase();
            let total = match c.listing {
                Some(pages) => {
                    ui.label(format!(
                        "First the app lists {name}'s matches for {period}: about {pages} requests (100 matches per request, one more per season)."
                    ));
                    ui.label(format!(
                        "Then it downloads the ones that aren't saved yet: about {} more requests{}. That's from their ranked{} games; private rooms can't be counted beforehand, so if there are a lot of those you'll be asked again.",
                        c.to_download,
                        if c.saved > 0 { format!(" ({} are already saved)", c.saved) } else { String::new() },
                        if self.settings.include_casual { " and casual" } else { "" },
                    ));
                    pages + c.to_download
                }
                None => {
                    ui.label(format!(
                        "{} has {} matches in {} that aren't saved yet{}. Downloading them uses {} requests.",
                        name,
                        c.to_download,
                        period,
                        if c.saved > 0 { format!(" ({} more are already saved)", c.saved) } else { String::new() },
                        c.to_download
                    ));
                    c.to_download
                }
            };
            ui.add_space(4.0);
            let reset_txt = resets.map(|s| format!(", resets in {}:{:02}", s / 60, s % 60)).unwrap_or_default();
            ui.label(RichText::new(format!("You have {left} of 500 requests left{reset_txt}.")).font(theme::bold(14.0)));
            if total > left {
                let waits = (total - left).div_ceil(500);
                ui.label(
                    RichText::new(format!(
                        "That's more than you have left: downloading all of them waits for the limit to reset {} time{} (about {} min).",
                        waits,
                        if waits > 1 { "s" } else { "" },
                        waits * 10
                    ))
                    .color(theme::WARN),
                );
            }
            ui.label(RichText::new("While it downloads, collecting comparison data pauses. You can cancel at any time from the bottom bar.").size(12.5).color(theme::DIM));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let go = if c.listing.is_some() { format!("Continue (about {total} requests)") } else { format!("Download all {}", c.to_download) };
                if ui.button(RichText::new(go).font(theme::bold(14.0))).clicked() {
                    decision = Some(Decision::Download(c.to_download));
                }
                if c.listing.is_none() && c.to_download > left && left > 0 && ui.button(format!("Only the newest {left}")).on_hover_text("What fits in the requests you have left").clicked() {
                    decision = Some(Decision::Download(left));
                }
                if ui.button("Cancel").on_hover_text("Show only what's already saved").clicked() {
                    decision = Some(Decision::Cancel);
                }
            });
        });
        if resp.should_close() && decision.is_none() {
            decision = Some(Decision::Cancel);
        }
        if let Some(dec) = decision {
            *p.ctl.decision.lock().unwrap() = Some(dec);
        }
    }

    #[cfg(debug_assertions)]
    fn selftest_step(&mut self, ctx: &egui::Context) {
        let Some(mut s) = self.shots.take() else { return };
        let fetched = |f: Option<bool>| f.unwrap_or(false);
        let want_base: usize = std::env::var("RS_WAIT_BASELINE").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let base_ok = self.compare_season().is_some_and(|s| self.baseline.get(s).matches >= want_base);
        // "player=NAME" steps open that player and are ready once it's loaded or asking to download
        if let Some((page, _)) = s.steps.get(s.i)
            && let Some(name) = page.strip_prefix("player=")
            && !self.player.as_ref().is_some_and(|p| p.data.lock().unwrap().name.eq_ignore_ascii_case(name))
        {
            self.open_player = Some(name.to_string());
            self.shots = Some(s);
            ctx.request_repaint();
            return;
        }
        let ready = base_ok
            && self.player.as_ref().is_none_or(|p| {
                let d = p.data.lock().unwrap();
                d.done || d.confirm.is_some()
            })
            && match self.page {
                Page::Leaderboard => fetched(self.lb.as_ref().map(|l| l.2.lock().unwrap().is_some())),
                Page::Race => fetched(self.race.as_ref().map(|l| l.1.lock().unwrap().is_some())),
                Page::Live => fetched(self.live.as_ref().map(|l| l.lock().unwrap().is_some())),
                _ => true,
            };
        match s.step(ctx, ready) {
            Some((page, mode)) => {
                self.page = match page.as_str() {
                    "splits" => Page::Splits,
                    "types" => Page::Types,
                    "matches" | "match" => Page::Matches,
                    "graphs" | "graph-elo" => Page::Graphs,
                    "leaderboard" => Page::Leaderboard,
                    "records" => Page::Leaderboard,
                    "race" => Page::Race,
                    "live" => Page::Live,
                    _ => Page::Overview,
                };
                if page == "records" {
                    self.lb_kind = LbKind::Records;
                }
                if page == "graph-elo" {
                    self.metric = Metric::Elo;
                } else if page == "graphs" {
                    self.metric = Metric::Split(SplitKind::Bastion);
                }
                self.mode = if mode == "private" { Mode::Private } else { Mode::Public };
                if page == "match" && self.selected_match.is_none()
                    && let Some(p) = &self.player
                {
                    let d = p.data.lock().unwrap();
                    let want = if self.mode == Mode::Private { model::PRIVATE } else { model::RANKED };
                    self.selected_match = d.matches.iter().find(|m| m.m.match_type == want && m.opp.is_some() || m.m.match_type == want && m.m.completion_for(&d.profile.as_ref().unwrap().uuid).is_some()).map(|m| m.m.id);
                }
                if page != "match" {
                    self.selected_match = None;
                }
                if std::env::var_os("RS_SETTINGS").is_some() && self.draft.is_none() && page == "settings" {
                    self.draft = Some(self.settings.clone());
                }
                self.shots = Some(s);
            }
            None => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Ranked Stats").font(theme::bold(18.0)));
            ui.add_space(16.0);
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Search a player…")
                    .desired_width(220.0),
            );
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button("Search").clicked() || enter {
                self.open_player = Some(self.search.clone());
            }
            if let Some(p) = &self.player {
                let d = p.data.lock().unwrap();
                if let Some(pr) = &d.profile {
                    ui.add_space(12.0);
                    ui.label(RichText::new(&pr.nickname).font(theme::bold(16.0)));
                    if let Some(e) = pr.elo {
                        let t = Tier::of(e);
                        ui.label(RichText::new(format!("{} {e}", t.name())).color(theme::tier_colour(t)));
                    }
                    if !self.settings.default_player.eq_ignore_ascii_case(&pr.nickname) {
                        let name = pr.nickname.clone();
                        drop(d);
                        if ui.small_button("Make default").on_hover_text("Open this player when the app starts").clicked() {
                            self.settings.default_player = name;
                            self.settings.save();
                        }
                    }
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Settings").clicked() {
                    self.draft = Some(self.settings.clone());
                }
                if let Some(p) = &self.player
                    && p.data.lock().unwrap().done
                    && ui.button("Refresh").on_hover_text("Fetch new matches").clicked()
                {
                    self.reload_player();
                }
                self.period_picker(ui);
            });
        });
    }

    /// Period for every player page, next to Refresh and Settings (right-to-left layout).
    fn period_picker(&mut self, ui: &mut Ui) {
        let before = self.settings.period;
        let mut p = before;
        let custom = matches!(p, Period::Days(d) if d != 30 && d != 90);
        if custom {
            let r = ui.add(egui::DragValue::new(&mut self.custom_days).range(1..=3650).suffix(" days"));
            if (r.lost_focus() || r.drag_stopped()) && self.custom_days != match p { Period::Days(d) => d, _ => 0 } {
                p = Period::Days(self.custom_days);
            }
        }
        egui::ComboBox::from_id_salt("period")
            .selected_text(if custom { "Custom".to_string() } else { p.label() })
            .width(130.0)
            .show_ui(ui, |ui| {
                for opt in [Period::Lifetime, Period::Days(90), Period::Days(30), Period::Season] {
                    ui.selectable_value(&mut p, opt, opt.label());
                }
                if ui.selectable_label(custom, "Custom…").clicked() && !custom {
                    if self.custom_days == 30 || self.custom_days == 90 {
                        self.custom_days = 14;
                    }
                    p = Period::Days(self.custom_days);
                }
            })
            .response
            .on_hover_text("Which of the player's matches every page uses");
        ui.label(RichText::new("Period").color(theme::DIM));
        if p != before {
            self.settings.period = p;
            self.settings.save();
            self.analysis = None;
            self.reload_player();
        }
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if let Some(p) = &self.player {
                let d = p.data.lock().unwrap();
                let busy = !d.done && d.confirm.is_none();
                if let Some(until) = d.waiting_until {
                    let secs = until.saturating_duration_since(std::time::Instant::now()).as_secs();
                    ui.spinner();
                    ui.label(RichText::new(format!("API limit reached: carrying on in {}:{:02}", secs / 60, secs % 60)).color(theme::WARN));
                    ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
                } else if let Some(pr) = &d.progress {
                    ui.spinner();
                    ui.label(RichText::new(pr).color(theme::DIM));
                }
                if busy && ui.small_button("Cancel").on_hover_text("Stop downloading; the comparison data carries on").clicked() {
                    p.ctl.cancel.store(true, Ordering::Relaxed);
                }
                if let Some(n) = &d.notice {
                    ui.label(RichText::new(n).color(theme::WARN));
                }
                if let Some(e) = &d.error {
                    ui.label(RichText::new(e).color(theme::BAD));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let s = self.baseline.status.lock().unwrap().clone();
                if s.is_empty() {
                    if let Some(season) = self.compare_season() {
                        let b = self.baseline.get(season);
                        ui.label(RichText::new(format!("Comparison data: {} S{season} ranked matches", b.matches)).color(theme::DIM));
                    }
                } else {
                    ui.label(RichText::new(s).color(theme::DIM));
                }
                let _ = self.baseline.version.load(Ordering::Relaxed);
            });
        });
    }

    fn nav(&mut self, ui: &mut Ui) {
        let item = |ui: &mut Ui, page: &mut Page, p: Page, label: &str| {
            let sel = *page == p;
            let text = if sel { RichText::new(label).color(theme::TEXT).font(theme::bold(15.0)) } else { RichText::new(label).size(15.0).color(theme::DIM) };
            let r = ui.add_sized([ui.available_width(), 30.0], egui::Button::selectable(sel, text));
            if r.clicked() {
                *page = p;
            }
        };
        ui.label(RichText::new("PLAYER").size(11.0).color(theme::DIM));
        item(ui, &mut self.page, Page::Overview, "Overview");
        item(ui, &mut self.page, Page::Splits, "Splits");
        item(ui, &mut self.page, Page::Types, "Overworld & Bastion");
        item(ui, &mut self.page, Page::Matches, "Matches");
        item(ui, &mut self.page, Page::Graphs, "Graphs");
        ui.add_space(14.0);
        ui.label(RichText::new("EVERYONE").size(11.0).color(theme::DIM));
        item(ui, &mut self.page, Page::Leaderboard, "Leaderboards");
        item(ui, &mut self.page, Page::Race, "Weekly race");
        item(ui, &mut self.page, Page::Live, "Live");
    }

    fn page(&mut self, ui: &mut Ui) {
        match self.page {
            Page::Leaderboard => return self.leaderboard_page(ui),
            Page::Race => return self.race_page(ui),
            Page::Live => return self.live_page(ui),
            _ => {}
        }
        let Some(p) = self.player.as_ref().map(|p| p.data.clone()) else {
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Search for a player to see their stats").size(18.0).color(theme::DIM));
                ui.label(RichText::new("Set a default player in Settings to open them straight away").color(theme::DIM));
            });
            return;
        };
        let d = p.lock().unwrap();
        if d.profile.is_none() {
            if let Some(e) = &d.error {
                ui.label(RichText::new(e).color(theme::BAD).size(16.0));
            } else {
                ui.spinner();
            }
            return;
        }

        // Public / Private tabs
        ui.horizontal(|ui| {
            for (m, label) in [(Mode::Public, "Public"), (Mode::Private, "Private rooms")] {
                let sel = self.mode == m;
                let text = RichText::new(label).font(theme::bold(16.0)).color(if sel { theme::TEXT } else { theme::DIM });
                if ui.add_sized([150.0, 34.0], egui::Button::selectable(sel, text)).clicked() {
                    self.mode = m;
                    self.selected_match = None;
                }
            }
            ui.add_space(10.0);
            let r = self.rules();
            let mut parts = vec![match self.mode {
                Mode::Public if self.settings.include_casual => "Ranked + casual matches".to_string(),
                Mode::Public => "Ranked matches".to_string(),
                Mode::Private => "Private rooms".to_string(),
            }];
            parts.push(if r.exclude_deaths { "splits with a death left out of times".into() } else { "deaths included in times".into() });
            if r.drop_outliers {
                parts.push("AFK/outlier splits left out".into());
            }
            ui.label(RichText::new(parts.join(" · ")).color(theme::DIM));
        });
        ui.add_space(8.0);

        self.ensure_analysis(&d);
        match self.page {
            Page::Overview => self.overview_page(ui, &d),
            Page::Splits => self.splits_page(ui, &d),
            Page::Types => self.types_page(ui),
            Page::Matches => self.matches_page(ui, &d),
            Page::Graphs => self.graphs_page(ui, &d),
            _ => {}
        }
    }

    fn compare_label(&self) -> String {
        let Some(a) = &self.analysis else { return String::new() };
        let tier = a.key.tier.map(|t| format!("{} ", t.name())).unwrap_or_else(|| "all ".into());
        format!("Compared with {}players from a sample of S{} ranked matches ({} runs)", tier, a.key.baseline.0, a.others_runs)
    }

    // ---------- Overview ----------

    fn overview_page(&mut self, ui: &mut Ui, d: &PlayerData) {
        let pr = d.profile.as_ref().unwrap();
        let ms = self.mode_matches(d);
        let uuid = pr.uuid.as_str();
        match self.mode {
            Mode::Public => {
                let s = &pr.statistics.season;
                let t = &pr.statistics.total;
                let wins = s.wins.ranked.unwrap_or(0);
                let losses = s.loses.ranked.unwrap_or(0);
                let played = s.played.ranked.unwrap_or(0);
                let draws = played.saturating_sub(wins + losses);
                let comps = s.completions.ranked.unwrap_or(0);
                let ffl = s.forfeits.ranked.unwrap_or(0) as f64 / losses.max(1) as f64;
                let avg_finish = (comps > 0).then(|| s.completion_time.ranked.unwrap_or(0) / comps as u64);
                let season_no = self.current_season().map(|s| s.0);
                heading(ui, &format!("Season {}", opt(season_no, |n| n.to_string())));
                card(ui, |ui| {
                    stat_grid(
                        ui,
                        "season",
                        vec![
                            ("Elo", opt(pr.elo, |e| e.to_string()), ""),
                            ("Rank", opt(pr.rank, |r| format!("#{r}")), ""),
                            ("Peak Elo", opt(pr.season_result.highest, |e| e.to_string()), ""),
                            ("Top", opt(pr.season_result.last.percentile, |p| format!("{p:.1}%")), "Share of ranked players at or above your Elo, as reported by MCSR Ranked"),
                            ("W / L / D", format!("{wins} / {losses} / {draws}"), ""),
                            ("Win rate", if wins + losses > 0 { fmt::pct1(wins as f64 / (wins + losses) as f64) } else { "–".into() }, "Wins out of wins + losses"),
                            ("Forfeit / loss", if losses > 0 { fmt::pct1(ffl) } else { "–".into() }, "Forfeits per loss"),
                            ("Season best", opt(s.best_time.ranked, fmt::time), ""),
                            ("Avg finish", opt(avg_finish, fmt::time), ""),
                            ("Completion rate", if played > 0 { fmt::pct1(comps as f64 / played as f64) } else { "–".into() }, "Matches you finished"),
                            ("Win streak", format!("{} (best {})", s.current_ws.ranked.unwrap_or(0), s.highest_ws.ranked.unwrap_or(0)), ""),
                            ("Phase points", opt(pr.season_result.last.phase_points, |p| p.to_string()), ""),
                        ],
                    );
                });
                ui.add_space(12.0);
                heading(ui, "Lifetime");
                let playtime_h = t.playtime.ranked.unwrap_or(0) as f64 / 3_600_000.0;
                let per_day = pr.timestamp.first_online.map(|f| {
                    let days = ((fmt::now() - f) as f64 / 86400.0).max(1.0);
                    t.playtime.ranked.unwrap_or(0) as f64 / 60_000.0 / days
                });
                card(ui, |ui| {
                    stat_grid(
                        ui,
                        "life",
                        vec![
                            ("Personal best", opt(t.best_time.ranked, fmt::time), ""),
                            ("Games", t.played.ranked.unwrap_or(0).to_string(), ""),
                            ("Wins", t.wins.ranked.unwrap_or(0).to_string(), ""),
                            ("Completions", t.completions.ranked.unwrap_or(0).to_string(), ""),
                            ("Best win streak", t.highest_ws.ranked.unwrap_or(0).to_string(), ""),
                            ("Playtime", format!("{playtime_h:.1} h"), ""),
                            ("Playtime / day", opt(per_day, |m| format!("{m:.1} min")), "Since first playing ranked"),
                        ],
                    );
                });
            }
            Mode::Private => {
                let n = ms.len();
                let finishes: Vec<u64> = ms.iter().filter_map(|m| m.m.completion_for(uuid)).collect();
                let clean: Vec<u64> = ms
                    .iter()
                    .filter(|m| m.deaths() == 0 && !m.mine.iter().any(|s| s.attempt > 0))
                    .filter_map(|m| m.m.completion_for(uuid))
                    .collect();
                let deaths: u32 = ms.iter().map(|m| m.deaths()).sum();
                let death_resets: u32 = ms.iter().map(|m| m.death_resets()).sum();
                let with_death = ms.iter().filter(|m| m.deaths() > 0).count();
                let resets = ms.iter().filter(|m| m.mine.iter().any(|s| s.attempt > 0)).count();
                let playtime: u64 = ms.iter().map(|m| crate::splits::player_end_ms(&m.m, uuid)).sum();
                let avg = |v: &[u64]| (!v.is_empty()).then(|| v.iter().sum::<u64>() / v.len() as u64);
                heading(ui, &format!("Private rooms · {}", self.settings.period.label()));
                card(ui, |ui| {
                    stat_grid(
                        ui,
                        "priv",
                        vec![
                            ("Matches", n.to_string(), ""),
                            ("Finished", format!("{} ({})", finishes.len(), if n > 0 { fmt::pct(finishes.len() as f64 / n as f64) } else { "–".into() }), ""),
                            ("Best time", opt(finishes.iter().min().copied(), fmt::time), ""),
                            ("Avg finish", opt(avg(&finishes), fmt::time), "Every finished run"),
                            ("Avg finish, no deaths", opt(avg(&clean), fmt::time), "Finished runs with no real death or seed reset (death resets are fine)"),
                            ("Deaths / match", if n > 0 { format!("{:.2}", deaths as f64 / n as f64) } else { "–".into() }, ""),
                            ("Matches with a death", if n > 0 { format!("{with_death} ({})", fmt::pct(with_death as f64 / n as f64)) } else { "–".into() }, ""),
                            ("Matches with a reset", resets.to_string(), "Seed resets"),
                            ("Death resets / match", if n > 0 { format!("{:.2}", death_resets as f64 / n as f64) } else { "–".into() }, "Dying on purpose after setting your spawn; not counted as deaths"),
                            ("Playtime", format!("{:.1} h", playtime as f64 / 3_600_000.0), "Time spent in these matches"),
                            ("Last played", opt(ms.first().map(|m| m.m.date), fmt::ago), ""),
                        ],
                    );
                });
            }
        }
        ui.add_space(12.0);
        if let Some(a) = &self.analysis {
            heading(ui, &format!("From {} {} · {}", a.n, if self.mode == Mode::Public { "public matches" } else { "private rooms" }, self.settings.period.label()));
            card(ui, |ui| {
                let mut items = vec![
                    ("Choke rate", fmt::pct1(a.misc.choke_rate), "Matches with a real death or a seed reset (death resets don't count)"),
                ];
                if self.mode == Mode::Public {
                    items.push(("Resilience", fmt::pct1(a.misc.resilience), "Of matches with a death or reset, how many you still won"));
                    items.push(("Momentum", format!("{:+.3}", a.misc.momentum), "Above 0: wins follow wins and losses follow losses more than chance would say. Below 0: you bounce back."));
                    let opp: Vec<i32> = ms.iter().filter_map(|m| m.opp.as_ref().and_then(|(u, _)| m.m.change_for(u)).and_then(|c| c.elo)).collect();
                    if !opp.is_empty() {
                        items.push(("Avg opponent Elo", (opp.iter().sum::<i32>() / opp.len() as i32).to_string(), ""));
                    }
                }
                stat_grid(ui, "misc", items);
            });
            ui.add_space(12.0);
            self.insights(ui);
        }
    }

    /// Strongest and weakest splits, and where you die most.
    fn insights(&self, ui: &mut Ui) {
        let Some(a) = &self.analysis else { return };
        let mut ranked: Vec<(&Row, f64)> = a
            .splits
            .iter()
            .filter(|r| !matches!(r.cat, Cat::FortBlind))
            .filter(|r| r.cmp.mine.times.len() >= 3)
            .filter_map(|r| Some((r, r.cmp.percentile()?)))
            .collect();
        heading(ui, "Where you stand");
        card(ui, |ui| {
            ui.label(RichText::new(self.compare_label()).color(theme::DIM));
            ui.add_space(6.0);
            if ranked.is_empty() {
                ui.label("Not enough data yet: the comparison sample is still being collected, or you have fewer than 3 runs through each split.");
                return;
            }
            ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
            let line = |ui: &mut Ui, title: &str, rows: &[(&Row, f64)]| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(title).font(theme::bold(15.0)));
                    for (r, p) in rows {
                        let diff = r.cmp.time_diff().map(fmt::pct_signed).unwrap_or_default();
                        ui.label(
                            RichText::new(format!("{} (faster than {}, {} time)", r.cat.label(), fmt::pct(*p), diff))
                                .color(theme::percentile_colour(*p)),
                        );
                    }
                });
            };
            let n = ranked.len();
            line(ui, "Strongest:", &ranked[..2.min(n)]);
            if n > 2 {
                let mut worst: Vec<_> = ranked[n.saturating_sub(2)..].to_vec();
                worst.reverse();
                line(ui, "Work on:", &worst);
            }
            let mut deadly: Vec<(&Row, f64, Option<f64>)> = a
                .splits
                .iter()
                .filter(|r| !matches!(r.cat, Cat::FortBlind) && r.cmp.mine.entries >= 3)
                .filter_map(|r| Some((r, r.cmp.mine.death_rate()?, r.cmp.death_diff())))
                .filter(|x| x.1 > 0.0)
                .collect();
            deadly.sort_by(|a, b| b.1.total_cmp(&a.1));
            if let Some((r, rate, diff)) = deadly.first() {
                let vs = diff.map(|d| format!(", {} {} than others", fmt::pct(d.abs()), if d >= 0.0 { "more often" } else { "less often" })).unwrap_or_default();
                ui.label(format!("You die most in {}: {} of the time{}", r.cat.label(), fmt::pct(*rate), vs));
            } else {
                ui.label("No deaths in these matches.");
            }
        });
    }

    // ---------- Splits ----------

    fn splits_page(&mut self, ui: &mut Ui, _d: &PlayerData) {
        let Some(a) = &self.analysis else { return };
        heading(ui, "Split performance");
        ui.label(RichText::new(self.compare_label()).color(theme::DIM));
        ui.add_space(6.0);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let rows: Vec<&Row> = a.splits.iter().filter(|r| !matches!(r.cat, Cat::FortBlind)).collect();
                let labels: Vec<String> = rows.iter().map(|r| r.cat.label()).collect();
                let vals: Vec<Option<f64>> = rows.iter().map(|r| r.cmp.percentile()).collect();
                charts::radar(ui, &labels, &vals, 260.0);
                ui.vertical(|ui| {
                    ui.add_space(20.0);
                    ui.label(RichText::new("Further out = faster than more players.").color(theme::DIM));
                    ui.label(RichText::new("The middle ring is the median player.").color(theme::DIM));
                    ui.add_space(8.0);
                    for (p, l) in [(0.0, "under 30%"), (0.3, "30-50%"), (0.5, "50-70%"), (0.7, "70-90%"), (0.9, "90-95%"), (0.95, "top 5%")] {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                            ui.painter().rect_filled(r, 3.0, theme::percentile_colour(p));
                            ui.label(RichText::new(l).size(13.0));
                        });
                    }
                });
            });
        });
        ui.add_space(12.0);
        card(ui, |ui| split_table(ui, "splits", &a.splits, self.mode == Mode::Public));
        ui.add_space(12.0);
        self.insights(ui);
        ui.add_space(8.0);
        explain(ui, self.mode, self.rules());
    }

    fn types_page(&mut self, ui: &mut Ui) {
        let Some(a) = &self.analysis else { return };
        heading(ui, "Overworld by structure");
        ui.label(RichText::new(format!("Overworld split time for each seed type. {}", self.compare_label())).color(theme::DIM));
        card(ui, |ui| split_table(ui, "ows", &a.ows, false));
        ui.add_space(14.0);
        heading(ui, "Bastion by type");
        ui.label(RichText::new("Bastion split (entering the bastion to finding the fortress or blind travelling) for each bastion type.").color(theme::DIM));
        card(ui, |ui| split_table(ui, "bastions", &a.bastions, false));
        ui.add_space(8.0);
        explain(ui, self.mode, self.rules());
    }

    // ---------- Matches ----------

    fn matches_page(&mut self, ui: &mut Ui, d: &PlayerData) {
        let uuid = d.profile.as_ref().unwrap().uuid.clone();
        let ms = self.mode_matches(d);
        heading(ui, &format!("Matches ({}) · {}", ms.len(), self.settings.period.label()));
        if ms.is_empty() {
            ui.label(RichText::new("No matches here yet.").color(theme::DIM));
            return;
        }
        if let Some(id) = self.selected_match
            && let Some(m) = ms.iter().find(|m| m.m.id == id)
        {
            let ctx = ui.ctx().clone();
            let width = (ctx.content_rect().width() - 120.0).clamp(400.0, 1100.0);
            let height = ctx.content_rect().height() - 120.0;
            let name = d.profile.as_ref().map(|p| p.nickname.clone()).unwrap_or_else(|| d.name.clone());
            let resp = egui::Modal::new(egui::Id::unique("match-detail"))
                .frame(egui::Frame::new().fill(theme::PANEL).stroke(egui::Stroke::new(1.0, theme::BORDER)).corner_radius(12).inner_margin(egui::Margin::same(18)))
                .show(&ctx, |ui| {
                    ui.set_width(width);
                    egui::ScrollArea::vertical().max_height(height).show(ui, |ui| self.match_detail(ui, m, &name, &uuid));
                });
            if resp.should_close() {
                self.selected_match = None;
            }
        }
        card(ui, |ui| {
            egui::Grid::new("matches").striped(true).spacing([18.0, 6.0]).show(ui, |ui| {
                for h in ["When", "Type", "Opponent", "Result", "Time", "Elo", "Deaths", "Seed", ""] {
                    ui.label(RichText::new(h).color(theme::DIM));
                }
                ui.end_row();
                for m in &ms {
                    ui.label(fmt::ago(m.m.date)).on_hover_text(fmt::date_time(m.m.date));
                    let (t, c) = type_tag(m.m.match_type);
                    ui.label(RichText::new(t).color(c));
                    match m.m.opponents(&uuid).next() {
                        Some(o) => player_link(ui, &o.nickname, &mut self.open_player),
                        None => {
                            ui.label(RichText::new("solo").color(theme::DIM));
                        }
                    }
                    let (txt, col) = match m.outcome(&uuid) {
                        Outcome::Win => ("Won", theme::GOOD),
                        Outcome::Loss => ("Lost", theme::BAD),
                        Outcome::Draw => ("Draw", theme::DIM),
                        Outcome::Finished => ("Finished", theme::GOOD),
                        Outcome::Unfinished => ("Didn't finish", theme::DIM),
                    };
                    ui.label(RichText::new(txt).color(col));
                    let fin = m.m.completion_for(&uuid);
                    ui.label(match fin {
                        Some(t) => RichText::new(fmt::time(t)).font(theme::bold(14.0)),
                        None => RichText::new(fmt::time(crate::splits::player_end_ms(&m.m, &uuid))).color(theme::DIM),
                    });
                    match m.m.change_for(&uuid).and_then(|c| Some((c.elo?, c.change?))) {
                        Some((e, ch)) => ui.label(RichText::new(format!("{e} {ch:+}")).color(if ch >= 0 { theme::GOOD } else { theme::BAD })),
                        None => ui.label(""),
                    };
                    let deaths = m.deaths();
                    let dr = m.death_resets();
                    let r = ui.label(if deaths > 0 { RichText::new(deaths.to_string()).color(theme::BAD) } else { RichText::new("0").color(theme::DIM) });
                    if dr > 0 {
                        r.on_hover_text(format!("+ {dr} death reset{} (not counted)", if dr > 1 { "s" } else { "" }));
                    }
                    ui.label(
                        RichText::new(format!(
                            "{} / {}",
                            m.m.overworld().map(stats::pretty_type).unwrap_or_default(),
                            m.m.bastion().map(stats::pretty_type).unwrap_or_default()
                        ))
                        .color(theme::DIM),
                    );
                    let sel = self.selected_match == Some(m.m.id);
                    if ui.add(egui::Button::selectable(sel, "Splits")).clicked() {
                        self.selected_match = if sel { None } else { Some(m.m.id) };
                    }
                    ui.end_row();
                }
            });
        });
    }

    fn match_detail(&mut self, ui: &mut Ui, m: &MyMatch, my_name: &str, uuid: &str) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Match {}", m.m.id)).font(theme::bold(17.0)));
            ui.label(RichText::new(fmt::date_time(m.m.date)).color(theme::DIM));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Close").on_hover_text("Or click outside / press Esc").clicked() {
                    self.selected_match = None;
                }
            });
        });
        let events = |u: &str| -> Vec<(u64, &str)> {
            m.m.timelines.iter().filter(|t| t.uuid == u).map(|t| (t.time, t.kind.as_str())).collect()
        };
        let mut lanes = vec![charts::Lane { name: my_name, splits: &m.mine, events: events(uuid), finish: m.m.completion_for(uuid) }];
        let opp_name = m.opp.as_ref().and_then(|(u, _)| m.m.players.iter().find(|p| &p.uuid == u)).map(|p| p.nickname.clone());
        if let (Some((ou, os)), Some(name)) = (&m.opp, &opp_name) {
            lanes.push(charts::Lane { name, splits: os, events: events(ou), finish: m.m.completion_for(ou) });
        }
        ui.add_space(6.0);
        charts::match_lanes(ui, &lanes, crate::splits::match_end_ms(&m.m));
        ui.label(RichText::new("Faded = didn't finish that split · red dot = death · hollow dot = death reset (on purpose) · white line = seed reset · yellow line = finished").size(12.0).color(theme::DIM));
        ui.add_space(6.0);
        egui::Grid::new("mdetail").striped(true).spacing([22.0, 4.0]).show(ui, |ui| {
            ui.label(RichText::new("Split").color(theme::DIM));
            ui.label(RichText::new(my_name).color(theme::DIM));
            if let Some(n) = &opp_name {
                ui.label(RichText::new(n).color(theme::DIM));
                ui.label(RichText::new("Diff").color(theme::DIM));
            }
            ui.end_row();
            for k in SplitKind::ALL {
                let mine: Vec<_> = m.mine.iter().filter(|s| s.kind == k).collect();
                let theirs: Vec<_> = m.opp.as_ref().map(|(_, s)| s.iter().filter(|s| s.kind == k).collect()).unwrap_or_default();
                if mine.is_empty() && theirs.is_empty() {
                    continue;
                }
                ui.label(k.name());
                let cell = |ui: &mut Ui, v: &[&crate::splits::Split]| {
                    let txt: Vec<String> = v
                        .iter()
                        .map(|s| {
                            let mut t = fmt::time(s.duration());
                            if s.deaths > 0 {
                                t.push_str(&format!(" ({} death{})", s.deaths, if s.deaths > 1 { "s" } else { "" }));
                            }
                            if s.death_resets > 0 {
                                t.push_str(&format!(" ({} death reset{})", s.death_resets, if s.death_resets > 1 { "s" } else { "" }));
                            }
                            if !s.finished {
                                t.push_str(" (dnf)");
                            }
                            t
                        })
                        .collect();
                    let died = v.iter().any(|s| s.deaths > 0);
                    ui.label(RichText::new(txt.join(", ")).color(if died { theme::BAD } else { theme::TEXT }));
                };
                cell(ui, &mine);
                if opp_name.is_some() {
                    cell(ui, &theirs);
                    let a = mine.iter().find(|s| s.finished).map(|s| s.duration() as f64);
                    let b = theirs.iter().find(|s| s.finished).map(|s| s.duration() as f64);
                    match (a, b) {
                        (Some(a), Some(b)) => ui.label(RichText::new(fmt::delta(a - b)).color(diff_colour(a - b, true))),
                        _ => ui.label(""),
                    };
                }
                ui.end_row();
            }
        });
    }

    // ---------- Graphs ----------

    fn graphs_page(&mut self, ui: &mut Ui, d: &PlayerData) {
        let uuid = d.profile.as_ref().unwrap().uuid.clone();
        if self.mode == Mode::Private && self.metric == Metric::Elo {
            self.metric = Metric::Finish;
        }
        ui.horizontal(|ui| {
            heading(ui, "Graphs");
            ui.add_space(12.0);
            if self.mode == Mode::Public {
                ui.selectable_value(&mut self.metric, Metric::Elo, "Elo");
            }
            ui.selectable_value(&mut self.metric, Metric::Finish, "Finish time");
            for k in SplitKind::ALL {
                ui.selectable_value(&mut self.metric, Metric::Split(k), k.name());
            }
        });
        let ms = self.mode_matches(d);
        let rules = self.rules();
        let mut kept: Vec<(f64, f64)> = vec![];
        let mut dropped: Vec<(f64, f64)> = vec![];
        let fmt_y: Box<dyn Fn(f64) -> String>;
        let mut invert = false;
        match self.metric {
            Metric::Elo => {
                for (idx, m) in ms.iter().rev().enumerate() {
                    if let Some(c) = m.m.change_for(&uuid)
                        && let (Some(e), Some(ch)) = (c.elo, c.change)
                    {
                        kept.push((idx as f64, (e + ch) as f64));
                    }
                }
                fmt_y = Box::new(|y| format!("{y:.0}"));
            }
            Metric::Finish => {
                for (idx, m) in ms.iter().rev().enumerate() {
                    if let Some(t) = m.m.completion_for(&uuid) {
                        let died = m.deaths() > 0;
                        if died && rules.exclude_deaths { &mut dropped } else { &mut kept }.push((idx as f64, t as f64));
                    }
                }
                fmt_y = Box::new(fmt::time_f);
                invert = true;
            }
            Metric::Split(k) => {
                for (idx, m) in ms.iter().rev().enumerate() {
                    for s in m.mine.iter().filter(|s| s.kind == k && s.finished) {
                        let died = s.deaths > 0;
                        if died && rules.exclude_deaths { &mut dropped } else { &mut kept }.push((idx as f64, s.duration() as f64));
                    }
                }
                if rules.drop_outliers {
                    let times: Vec<u64> = kept.iter().map(|p| p.1 as u64).collect();
                    if let Some(cut) = stats::outlier_cut(&times) {
                        let (keep, out): (Vec<_>, Vec<_>) = kept.into_iter().partition(|p| p.1 as u64 <= cut);
                        kept = keep;
                        dropped.extend(out);
                    }
                }
                fmt_y = Box::new(fmt::time_f);
                invert = true;
            }
        }
        // rolling average over the last 10 kept points
        let avg: Vec<(f64, f64)> = (0..kept.len())
            .map(|i| {
                let w = &kept[i.saturating_sub(9)..=i];
                (kept[i].0, w.iter().map(|p| p.1).sum::<f64>() / w.len() as f64)
            })
            .collect();
        let series = [
            charts::Series { points: &kept, colour: theme::ACCENT.gamma_multiply(0.7), dots: true },
            charts::Series { points: &dropped, colour: theme::BAD.gamma_multiply(0.8), dots: true },
            charts::Series { points: &avg, colour: theme::GOOD, dots: false },
        ];
        let dates: Vec<i64> = ms.iter().rev().map(|m| m.m.date).collect();
        let fmt_x = |x: f64| dates.get(x.round().max(0.0) as usize).map(|d| fmt::date(*d)).unwrap_or_default();
        let fmt_x_long = |x: f64| dates.get(x.round().max(0.0) as usize).map(|d| fmt::date_time(*d)).unwrap_or_default();
        card(ui, |ui| charts::line_chart(ui, &series, 360.0, &*fmt_y, &fmt_x, &fmt_x_long, invert));
        let mut legend = vec!["One dot per match, oldest on the left".to_string(), "green line: average of the last 10".to_string()];
        if !dropped.is_empty() {
            legend.push(format!("red: {} left out (death{})", dropped.len(), if rules.drop_outliers { " or outlier" } else { "" }));
        }
        if invert {
            legend.push("faster is higher".into());
        }
        ui.label(RichText::new(legend.join(" · ")).color(theme::DIM));
    }

    // ---------- Everyone ----------

    fn leaderboard_page(&mut self, ui: &mut Ui) {
        let current = self.current_season().map(|s| s.0);
        ui.horizontal(|ui| {
            heading(ui, "Leaderboards");
            ui.add_space(12.0);
            ui.selectable_value(&mut self.lb_kind, LbKind::Elo, "Elo");
            ui.selectable_value(&mut self.lb_kind, LbKind::Phase, "Phase points");
            ui.selectable_value(&mut self.lb_kind, LbKind::Records, "Fastest times");
            ui.add_space(12.0);
            let label = |s: Option<u32>| s.map(|s| format!("Season {s}")).unwrap_or_else(|| "Current season".into());
            egui::ComboBox::from_id_salt("lbseason").selected_text(label(self.lb_season)).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.lb_season, None, "Current season");
                for s in (1..current.unwrap_or(1)).rev() {
                    ui.selectable_value(&mut self.lb_season, Some(s), label(Some(s)));
                }
            });
        });
        let want = (self.lb_kind, self.lb_season);
        if self.lb.as_ref().is_none_or(|(k, s, _)| (*k, *s) != want) {
            let api = self.api.clone();
            let (kind, season) = want;
            let f = loader::fetch(
                move || match kind {
                    LbKind::Elo => api.leaderboard(season).map(LbData::Board),
                    LbKind::Phase => api.phase_leaderboard(season).map(LbData::Board),
                    LbKind::Records => api.record_leaderboard(season).map(LbData::Records),
                },
                waker(ui.ctx()),
            );
            self.lb = Some((kind, season, f));
        }
        let f = self.lb.as_ref().unwrap().2.clone();
        let g = f.lock().unwrap();
        match g.as_ref() {
            None => {
                ui.spinner();
            }
            Some(Err(e)) => {
                ui.label(RichText::new(e).color(theme::BAD));
            }
            Some(Ok(LbData::Board(lb))) => card(ui, |ui| {
                egui::Grid::new("lb").striped(true).spacing([24.0, 5.0]).show(ui, |ui| {
                    let phase = self.lb_kind == LbKind::Phase;
                    let heads: &[&str] = if phase { &["#", "Player", "Phase points", "Predicted", "Elo", "Country"] } else { &["#", "Player", "Elo", "Peak", "Country"] };
                    for h in heads {
                        ui.label(RichText::new(*h).color(theme::DIM));
                    }
                    ui.end_row();
                    for (i, u) in lb.users.iter().enumerate() {
                        ui.label(if phase { (i + 1).to_string() } else { opt(u.rank, |r| r.to_string()) });
                        player_link(ui, &u.nickname, &mut self.open_player);
                        if phase {
                            ui.label(RichText::new(opt(u.season_result.phase_points, |p| p.to_string())).font(theme::bold(14.0)));
                            ui.label(opt(u.pred_phase_points, |p| p.to_string()));
                        }
                        let elo = u.elo;
                        ui.label(RichText::new(opt(elo, |e| e.to_string())).color(elo.map(|e| theme::tier_colour(Tier::of(e))).unwrap_or(theme::DIM)));
                        if !phase {
                            ui.label(opt(u.season_result.highest, |e| e.to_string()));
                        }
                        ui.label(RichText::new(u.country.clone().unwrap_or_default().to_uppercase()).color(theme::DIM));
                        ui.end_row();
                    }
                });
            }),
            Some(Ok(LbData::Records(rs))) => card(ui, |ui| {
                egui::Grid::new("rec").striped(true).spacing([24.0, 5.0]).show(ui, |ui| {
                    for h in ["#", "Time", "Player", "Date", "Seed"] {
                        ui.label(RichText::new(h).color(theme::DIM));
                    }
                    ui.end_row();
                    for r in rs {
                        ui.label(r.rank.to_string());
                        ui.label(RichText::new(fmt::time(r.time)).font(theme::bold(14.0)));
                        player_link(ui, &r.user.nickname, &mut self.open_player);
                        ui.label(fmt::date(r.date));
                        let seed = r.seed.as_ref();
                        ui.label(
                            RichText::new(format!(
                                "{} / {}",
                                seed.and_then(|s| s.overworld.as_deref()).map(stats::pretty_type).unwrap_or_default(),
                                seed.and_then(|s| s.nether.as_deref()).map(stats::pretty_type).unwrap_or_default()
                            ))
                            .color(theme::DIM),
                        );
                        ui.end_row();
                    }
                });
            }),
        }
    }

    fn race_page(&mut self, ui: &mut Ui) {
        if self.race.as_ref().is_none_or(|(id, _)| *id != self.race_id) {
            let api = self.api.clone();
            let id = self.race_id;
            self.race = Some((id, loader::fetch(move || api.weekly_race(id), waker(ui.ctx()))));
        }
        let f = self.race.as_ref().unwrap().1.clone();
        let g = f.lock().unwrap();
        let shown = g.as_ref().and_then(|r| r.as_ref().ok()).map(|r| r.id);
        ui.horizontal(|ui| {
            heading(ui, &format!("Weekly race {}", opt(shown, |i| format!("#{i}"))));
            ui.add_space(12.0);
            if let Some(id) = shown {
                if id > 1 && ui.button("◀ Previous").clicked() {
                    self.race_id = Some(id - 1);
                }
                if self.race_id.is_some() && ui.button("Next ▶").clicked() {
                    self.race_id = Some(id + 1);
                }
                if self.race_id.is_some() && ui.button("Current").clicked() {
                    self.race_id = None;
                }
            }
        });
        match g.as_ref() {
            None => {
                ui.spinner();
            }
            Some(Err(e)) => {
                ui.label(RichText::new(e).color(theme::BAD));
                if ui.button("Back to the current race").clicked() {
                    self.race_id = None;
                }
            }
            Some(Ok(r)) => {
                if r.ends_at > fmt::now() {
                    let left = r.ends_at - fmt::now();
                    ui.label(RichText::new(format!("Ends in {}d {}h", left / 86400, (left / 3600) % 24)).color(theme::DIM));
                }
                card(ui, |ui| {
                    egui::Grid::new("race").striped(true).spacing([24.0, 5.0]).show(ui, |ui| {
                        for h in ["#", "Player", "Time"] {
                            ui.label(RichText::new(h).color(theme::DIM));
                        }
                        ui.end_row();
                        for e in &r.leaderboard {
                            ui.label(e.rank.to_string());
                            player_link(ui, &e.player.nickname, &mut self.open_player);
                            ui.label(RichText::new(fmt::time(e.time)).font(theme::bold(14.0)));
                            ui.end_row();
                        }
                    });
                });
            }
        }
    }

    fn live_page(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            heading(ui, "Live matches");
            ui.add_space(12.0);
            if ui.button("Refresh").clicked() {
                self.live = None;
            }
        });
        if self.live.is_none() {
            let api = self.api.clone();
            self.live = Some(loader::fetch(move || api.live(), waker(ui.ctx())));
        }
        let f = self.live.clone().unwrap();
        let g = f.lock().unwrap();
        match g.as_ref() {
            None => {
                ui.spinner();
            }
            Some(Err(e)) => {
                ui.label(RichText::new(e).color(theme::BAD));
            }
            Some(Ok(live)) => {
                ui.label(RichText::new(format!("{} players online · {} matches with a public stream", live.players, live.matches.len())).color(theme::DIM));
                ui.add_space(6.0);
                card(ui, |ui| {
                    egui::Grid::new("live").striped(true).spacing([24.0, 6.0]).show(ui, |ui| {
                        for h in ["Match time", "Player", "Elo", "Now in", "Stream"] {
                            ui.label(RichText::new(h).color(theme::DIM));
                        }
                        ui.end_row();
                        for m in &live.matches {
                            for (i, p) in m.players.iter().enumerate() {
                                ui.label(if i == 0 { fmt::time_short(m.current_time) } else { String::new() });
                                player_link(ui, &p.nickname, &mut self.open_player);
                                ui.label(RichText::new(opt(p.elo, |e| e.to_string())).color(p.elo.map(|e| theme::tier_colour(Tier::of(e))).unwrap_or(theme::DIM)));
                                let data = m.data.get(&p.uuid);
                                let now_in = data
                                    .and_then(|d| d.timeline.as_ref())
                                    .map(|t| {
                                        SplitKind::ALL
                                            .iter()
                                            .find(|k| k.start_event() == Some(t.kind.as_str()))
                                            .map(|k| format!("{} ({})", k.name(), fmt::time_short(t.time)))
                                            .unwrap_or_else(|| "Overworld".into())
                                    })
                                    .unwrap_or_else(|| "Overworld".into());
                                ui.label(now_in);
                                match data.and_then(|d| d.live_url.clone()) {
                                    Some(url) => {
                                        if ui.link("Watch").on_hover_text(&url).clicked() {
                                            open_url(&url);
                                        }
                                    }
                                    None => {
                                        ui.label("");
                                    }
                                }
                                ui.end_row();
                            }
                        }
                    });
                });
            }
        }
    }

    // ---------- Settings ----------

    fn settings_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.draft.take() else { return };
        let mut open = true;
        let mut save = false;
        let mut cancel = false;
        let current = self.current_season().map(|s| s.0).unwrap_or(1);
        egui::Window::new("Settings")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(520.0)
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                egui::Grid::new("settings").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                    ui.label("Default player");
                    ui.add(egui::TextEdit::singleline(&mut draft.default_player).hint_text("Opens when the app starts").desired_width(220.0));
                    ui.end_row();

                    ui.label("Period");
                    ui.label(RichText::new("Pick it in the top bar, next to Refresh.").color(theme::DIM));
                    ui.end_row();

                    ui.label("Public tab");
                    ui.vertical(|ui| {
                        ui.checkbox(&mut draft.include_casual, "Include casual matches");
                        ui.checkbox(&mut draft.public_rules.exclude_deaths, "Leave splits with a death out of times");
                        ui.checkbox(&mut draft.public_rules.drop_outliers, "Leave out AFK / outlier splits");
                    });
                    ui.end_row();

                    ui.label("Private tab");
                    ui.vertical(|ui| {
                        ui.checkbox(&mut draft.private_rules.exclude_deaths, "Leave splits with a death out of times");
                        ui.checkbox(&mut draft.private_rules.drop_outliers, "Leave out AFK / outlier splits");
                    });
                    ui.end_row();

                    ui.label("Compare with");
                    let tier_label = |t: TierChoice| match t {
                        TierChoice::Auto => "Players at my rank".to_string(),
                        TierChoice::All => "Everyone".to_string(),
                        TierChoice::Tier(t) => format!("{} players", t.name()),
                    };
                    egui::ComboBox::from_id_salt("tier").selected_text(tier_label(draft.compare_tier)).show_ui(ui, |ui| {
                        ui.selectable_value(&mut draft.compare_tier, TierChoice::Auto, tier_label(TierChoice::Auto));
                        ui.selectable_value(&mut draft.compare_tier, TierChoice::All, tier_label(TierChoice::All));
                        for t in Tier::ALL {
                            ui.selectable_value(&mut draft.compare_tier, TierChoice::Tier(t), tier_label(TierChoice::Tier(t)));
                        }
                    });
                    ui.end_row();

                    ui.label("Comparison season");
                    let s_label = |s: Option<u32>| s.map(|s| format!("Season {s}")).unwrap_or_else(|| "Automatic".into());
                    egui::ComboBox::from_id_salt("cseason").selected_text(s_label(draft.compare_season)).show_ui(ui, |ui| {
                        ui.selectable_value(&mut draft.compare_season, None, "Automatic");
                        for s in (1..=current).rev() {
                            ui.selectable_value(&mut draft.compare_season, Some(s), s_label(Some(s)));
                        }
                    });
                    ui.end_row();
                    ui.label("");
                    ui.label(RichText::new("Automatic uses the last season until the current one is 3 weeks old.").size(12.0).color(theme::DIM));
                    ui.end_row();

                    ui.label("Comparison sample");
                    egui::ComboBox::from_id_salt("target").selected_text(format!("{} matches", draft.baseline_target)).show_ui(ui, |ui| {
                        for n in [1000, 3000, 6000, 10000] {
                            ui.selectable_value(&mut draft.baseline_target, n, format!("{n} matches"));
                        }
                    });
                    ui.end_row();
                    ui.label("");
                    ui.label(RichText::new("Collected in the background from spare API requests, up to about 480 matches per 10 minutes when you're not looking anyone up. Kept on disk.").size(12.0).color(theme::DIM));
                    ui.end_row();
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("Save").font(theme::bold(14.0))).clicked() {
                        save = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if save {
            let reload = draft.include_casual != self.settings.include_casual;
            self.settings = draft;
            self.settings.save();
            self.analysis = None;
            if reload {
                self.reload_player();
            }
        } else if open && !cancel {
            self.draft = Some(draft);
        }
    }
}

fn split_table(ui: &mut Ui, id: &str, rows: &[Row], h2h: bool) {
    egui::Grid::new(id).striped(true).spacing([20.0, 7.0]).show(ui, |ui| {
        let mut heads = vec!["", "You", "Others", "Difference", "Faster than", "Runs", "You died in", "Others died in", "Deaths vs others"];
        if h2h {
            heads.push("vs your opponent");
        }
        for h in heads {
            ui.label(RichText::new(h).color(theme::DIM));
        }
        ui.end_row();
        for r in rows {
            let c = &r.cmp;
            ui.label(RichText::new(r.cat.label()).font(theme::bold(14.0)));
            let mine = ui.label(RichText::new(opt(c.mine.mean(), fmt::time_f)).font(theme::bold(15.0)));
            let mut tip = vec![
                format!("Median {}", opt(c.mine.median(), fmt::time_f)),
                format!("Best {}", opt(c.mine.best(), fmt::time)),
            ];
            if c.mine.left_out_deaths > 0 {
                tip.push(format!("{} left out for a death", c.mine.left_out_deaths));
            }
            if c.mine.left_out_outliers > 0 {
                tip.push(format!("{} left out as outliers (slower than {})", c.mine.left_out_outliers, opt(c.mine.cut, fmt::time)));
            }
            mine.on_hover_text(tip.join("\n"));
            ui.label(opt(c.others.mean(), fmt::time_f)).on_hover_text(format!("Median {} from {} runs", opt(c.others.median(), fmt::time_f), c.others.times.len()));
            match c.time_diff() {
                Some(d) => ui.label(RichText::new(format!("{} {}", fmt::pct_signed(d), if d < 0.0 { "faster" } else { "slower" }).replace(['-', '+'], "")).color(diff_colour(d, true))),
                None => ui.label("–"),
            };
            let p = c.percentile();
            ui.horizontal(|ui| {
                charts::percentile_bar(ui, p, 90.0).on_hover_text("Share of the comparison group's splits that were slower than your average");
                ui.label(opt(p, fmt::pct));
            });
            ui.label(c.mine.times.len().to_string()).on_hover_text(format!("{} times counted out of {} entries", c.mine.times.len(), c.mine.entries));
            match c.mine.death_rate() {
                Some(rate) => ui.label(format!("{} ({} of {})", fmt::pct(rate), c.mine.died_in, c.mine.entries)),
                None => ui.label("–"),
            };
            ui.label(opt(c.others.death_rate(), fmt::pct));
            match c.death_diff() {
                Some(d) if c.mine.entries >= 3 => ui.label(
                    RichText::new(format!("{} {}", fmt::pct(d.abs()), if d >= 0.0 { "more" } else { "less" })).color(diff_colour(d, true)),
                ),
                _ => ui.label("–"),
            };
            if h2h {
                match &r.h2h {
                    Some(h) if !h.timesaves.is_empty() => ui
                        .label(format!("won {}/{} · median {}", h.wins, h.timesaves.len(), opt(h.median(), fmt::delta)))
                        .on_hover_text("Your first time through this split against your opponent's, in matches where you both finished it"),
                    _ => ui.label("–"),
                };
            }
            ui.end_row();
        }
    });
}

fn explain(ui: &mut Ui, mode: Mode, rules: Rules) {
    let mut lines = vec![
        "You / Others: average split time. Hover for the median and how many were left out.".to_string(),
        "Faster than: share of the comparison group's splits slower than your average (50% = median player).".to_string(),
        "Died in: share of times you entered the split and died at least once in it. Death resets (dying on purpose after setting your spawn) never count as deaths.".to_string(),
    ];
    if rules.exclude_deaths {
        lines.push("Splits with a death are left out of the times (yours and others'), but still counted in the death columns.".into());
    }
    if rules.drop_outliers {
        lines.push("Outliers: splits slower than median + 3.5 × the typical spread (MAD) are left out, so an AFK split doesn't drag your average. Fast splits are never removed.".into());
    }
    if mode == Mode::Private {
        lines.push("Others are ranked players: private room data isn't public for everyone, so this compares your private runs with ranked runs under the same rules.".into());
    }
    for l in lines {
        ui.label(RichText::new(l).size(12.5).color(theme::DIM));
    }
}
