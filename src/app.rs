use std::sync::Arc;
use std::sync::atomic::Ordering;

use eframe::egui::{self, Color32, RichText, Sense, Ui, vec2};

use crate::api::{Api, Res};
use crate::baseline::Baseline;
use crate::charts;
use crate::config::{Favourite, Period, Settings, TierChoice};
use crate::heads::Heads;
use crate::names::{Known, Names};
use crate::fmt;
use crate::loader::{self, Decision, PlayerData, PlayerHandle, Shared};
use crate::model::{self, Leaderboard, Live, RecordEntry, WeeklyRace};
use crate::splits::SplitKind;
use crate::stats::{self, BASTION_TYPES, Cat, Comparison, HeadToHead, MyMatch, OW_TYPES, Outcome, Rules, Run, Tier};
use crate::theme;

mod export_page;
mod overlay_page;
mod recap_page;
mod update_bar;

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
    Export,
    /// An OBS overlay, by id.
    Overlay(u32),
    /// The yearly recap: picking public or private, the story, and everything on one page.
    Recap,
    RecapStory,
    RecapResults,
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
    /// You against what you're comparing with (players at your rank, or one player).
    cmp: Comparison,
    h2h: Option<HeadToHead>,
    /// Radar: your percentile and (comparing with a player) theirs, both against players at
    /// your rank.
    radar: (Option<f64>, Option<f64>),
}

/// One stat on the Overview, with how to tell which of two players is better.
struct Stat {
    label: &'static str,
    text: String,
    num: Option<f64>,
    /// 1 = higher is better, -1 = lower is better, 0 = neither.
    better: i8,
    hint: &'static str,
}

/// When they first played MCSR Ranked. (Minecraft account creation dates aren't public:
/// Mojang stopped giving them out, so this is the closest there is.)
fn joined_stat(pr: &model::Profile) -> Stat {
    let f = pr.timestamp.first_online;
    st("Joined Ranked", opt(f, fmt::full_date), f.map(|x| x as f64), 0, "When this account was made on MCSR Ranked (its first time online)")
}

fn st(label: &'static str, text: String, num: Option<f64>, better: i8, hint: &'static str) -> Stat {
    Stat { label, text, num, better, hint }
}

/// State of one search box (the main one, and the one for picking who to compare with).
#[derive(Default)]
struct SearchBox {
    text: String,
    edited: Option<std::time::Instant>,
    sel: usize,
    open: bool,
    hovered: bool,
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
    /// Comparing with this player (name, their matches loaded so far).
    target: Option<(String, usize)>,
}

struct StepTable {
    rows: Vec<stats::StepRow>,
    /// Finished splits counted: yours, theirs.
    mine_runs: usize,
    others_runs: usize,
}

struct Analysis {
    key: AnalysisKey,
    splits: Vec<Row>,
    ows: Vec<Row>,
    bastions: Vec<Row>,
    /// Step breakdown per split (SplitKind::ALL order).
    steps: Vec<StepTable>,
    /// Matches analysed in this tab.
    n: usize,
    misc: stats::Misc,
    others_runs: usize,
    /// Comparing with a player: their matches in this tab and their misc stats.
    their_n: usize,
    their_misc: Option<stats::Misc>,
}

/// Exact-name lookups made while typing in the search box.
enum Lookup {
    Pending(Fetch<model::Profile>),
    Found,
    NotFound,
    Failed,
}

pub struct App {
    api: Arc<Api>,
    names: Arc<Names>,
    heads: Heads,
    lookups: std::collections::HashMap<String, Lookup>,
    /// Who the player pages compare with: None = players at your rank.
    compare_to: Option<String>,
    compare: Option<PlayerHandle>,
    /// The compared-with player's (name, uuid) once loaded, read once per frame so drawing
    /// code never has to lock their data a second time (std mutexes aren't re-entrant).
    compare_info: Option<(String, String)>,
    open_compare: Option<String>,
    compare_box: SearchBox,
    compare_adding: bool,
    /// Players saved for the current period, refreshed every few seconds.
    saved: Option<(Period, std::time::Instant, Vec<loader::Saved>)>,
    baseline: Arc<Baseline>,
    settings: Settings,
    draft: Option<Settings>,
    search: SearchBox,
    player: Option<PlayerHandle>,
    /// Days typed into the custom period box.
    custom_days: u32,
    season_retry: Option<std::time::Instant>,
    /// Previous season's leaderboard: its end is when the current season started (the API's
    /// own `startsAt` for the current season moves forward every day).
    season_prev: Option<(u32, Fetch<Leaderboard>)>,
    page: Page,
    /// Split shown in the step breakdown.
    step_split: SplitKind,
    /// Debug screenshots ("steps-<split>"): show the step breakdown first.
    steps_on_top: bool,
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
    export: export_page::ExportView,
    engine: Arc<crate::overlay::engine::Engine>,
    _tray: Option<crate::tray::Tray>,
    settings_error: Option<String>,
    /// Width the top bar's right-hand buttons took last frame, to tell if they fit next to
    /// the player or need their own row.
    top_right_w: f32,
    /// Started at login: frames left before hiding to the tray (eframe shows the window after
    /// its first frame whatever the builder said).
    hide_in: u8,
    ov: overlay_page::OverlayView,
    updater: Arc<crate::update::Updater>,
    /// The update banner's release notes are open.
    update_notes: bool,
    /// "When it next starts": no banner for a downloaded update until then.
    update_hidden: bool,
    recap: recap_page::RecapView,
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
        let names = Arc::new(Names::load(crate::config::cache_dir().join("names.json")));
        {
            let b = baseline.clone();
            let a = api.clone();
            let n = names.clone();
            let w = waker(&cc.egui_ctx);
            std::thread::spawn(move || b.crawl(a, n, w));
        }
        {
            let n = names.clone();
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(20));
                    n.save_if_dirty();
                }
            });
        }
        let a = api.clone();
        // the current leaderboard (needed for the season anyway) also seeds autofill with the
        // top players
        let n = names.clone();
        let season = loader::fetch(
            move || {
                let r = a.leaderboard(None);
                if let Ok(lb) = &r {
                    let now = fmt::now();
                    lb.users.iter().for_each(|u| n.add(&u.nickname, &u.uuid, u.elo, now));
                }
                r
            },
            waker(&cc.egui_ctx),
        );
        let engine = crate::overlay::engine::Engine::start(api.clone(), baseline.clone(), names.clone(), Default::default());
        crate::overlay::server::start(engine.clone(), settings.overlay_port);
        let tray = crate::tray::create(&cc.egui_ctx, names.clone());
        let ctx = cc.egui_ctx.clone();
        let updater = Arc::new(crate::update::Updater::new(move || ctx.request_repaint()));
        {
            let u = updater.clone();
            std::thread::spawn(move || u.run());
        }
        let mut app = App {
            _tray: tray,
            settings_error: None,
            top_right_w: 560.0,
            hide_in: if crate::tray::started_minimised() { 3 } else { 0 },
            engine,
            ov: overlay_page::OverlayView::default(),
            updater,
            update_notes: false,
            update_hidden: false,
            recap: recap_page::RecapView::default(),
            api,
            names,
            heads: Heads::new(crate::config::cache_dir().join("heads2")),
            lookups: std::collections::HashMap::new(),
            compare_to: None,
            compare: None,
            compare_info: None,
            open_compare: None,
            compare_box: SearchBox::default(),
            compare_adding: false,
            saved: None,
            baseline,
            search: SearchBox::default(),
            player: None,
            custom_days: match settings.period {
                Period::Days(d) => d,
                _ => 14,
            },
            season_retry: None,
            season_prev: None,
            page: Page::Overview,
            step_split: SplitKind::Overworld,
            steps_on_top: false,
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
            export: export_page::ExportView::default(),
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

    fn start_load(&self, ctx: &egui::Context, name: String) -> PlayerHandle {
        let season = self.current_season();
        loader::load_player(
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
                names: self.names.clone(),
            },
            waker(ctx),
        )
    }

    fn load_player(&mut self, ctx: &egui::Context, name: String) {
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        self.search.text = name.clone();
        self.selected_match = None;
        self.analysis = None;
        if let Some(old) = &self.player {
            old.ctl.cancel.store(true, Ordering::Relaxed);
        }
        self.player = Some(self.start_load(ctx, name));
        if matches!(self.page, Page::Leaderboard | Page::Race | Page::Live) {
            self.page = Page::Overview;
        }
    }

    /// Loads someone to compare with (None = back to players at your rank).
    fn load_compare(&mut self, ctx: &egui::Context, name: Option<String>) {
        if let Some(old) = &self.compare {
            old.ctl.cancel.store(true, Ordering::Relaxed);
        }
        self.analysis = None;
        self.compare_to = name.clone().filter(|n| !n.trim().is_empty());
        self.compare = self.compare_to.clone().map(|n| self.start_load(ctx, n));
        self.saved = None;
    }

    /// The compared-with player's data, once their profile is there (doesn't lock it).
    fn compare_data(&self) -> Option<Shared<PlayerData>> {
        self.compare_info.as_ref()?;
        Some(self.compare.as_ref()?.data.clone())
    }

    /// (current season number, its start) once known.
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
        if let Some(name) = &self.compare_to {
            self.open_compare = Some(name.clone());
        }
    }

    /// Matches wanted per rank: your rank gets `sample_mine`.
    fn sample_targets(&self) -> [usize; 6] {
        let mut t = self.settings.sample_ranks;
        if let Some(mine) = self.settings.my_tier {
            t[Tier::ALL.iter().position(|x| *x == mine).unwrap()] = self.settings.sample_mine;
        }
        t
    }

    /// Your rank = the default player's latest Elo, whenever they're the one loaded.
    fn remember_my_tier(&mut self) {
        let Some(p) = &self.player else { return };
        let Ok(d) = p.data.try_lock() else { return };
        let Some(pr) = &d.profile else { return };
        if !pr.nickname.eq_ignore_ascii_case(&self.settings.default_player) {
            return;
        }
        let elo = pr.elo.or_else(|| d.season_elos.last().map(|s| s.1));
        let tier = elo.map(Tier::of);
        drop(d);
        if tier.is_some() && tier != self.settings.my_tier {
            self.settings.my_tier = tier;
            self.settings.save();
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
            baseline: (
                season.unwrap_or(0),
                // and every 250 matches given step times
                base.as_ref().map(|b| b.matches / 25 + (b.no_steps.len() / 250) * 100_000).unwrap_or(0),
            ),
            mode: self.mode,
            rules: self.rules(),
            tier: self.tier_for(d),
            period: self.settings.period,
            casual: self.settings.include_casual,
            target: self.compare_data().map(|c| {
                let c = c.lock().unwrap();
                (c.name.clone(), c.matches.len())
            }),
        };
        if self.analysis.as_ref().is_some_and(|a| a.key == key) {
            return;
        }
        let target = self.compare_data();
        let target_guard = target.as_ref().map(|t| t.lock().unwrap());
        let theirs_m: Option<Vec<&MyMatch>> = target_guard.as_ref().map(|t| self.mode_matches(t));
        let theirs: Option<Vec<&Run>> = theirs_m.as_ref().map(|ms| ms.iter().map(|m| &m.run).collect());
        let their_uuid = target_guard.as_ref().and_then(|t| t.profile.as_ref().map(|p| p.uuid.clone())).unwrap_or_default();
        let uuid = d.profile.as_ref().map(|p| p.uuid.clone()).unwrap_or_default();
        let mine_m = self.mode_matches(d);
        let mine: Vec<&Run> = mine_m.iter().map(|m| &m.run).collect();
        let others: Vec<&Run> = base
            .as_ref()
            .map(|b| b.runs.iter().filter(|r| key.tier.is_none_or(|t| t.contains(r.elo))).collect())
            .unwrap_or_default();
        let rules = key.rules;
        let row = |cat: Cat, h2h: bool| {
            let mine_s = stats::summarise(mine.iter().copied(), &cat, rules);
            let rank_s = stats::summarise(others.iter().copied(), &cat, rules);
            let vs_rank = Comparison { mine: mine_s.clone(), others: rank_s.clone() };
            let (cmp, radar) = match &theirs {
                Some(t) => {
                    let their_s = stats::summarise(t.iter().copied(), &cat, rules);
                    let them_vs_rank = Comparison { mine: their_s.clone(), others: rank_s };
                    (Comparison { mine: mine_s, others: their_s }, (vs_rank.percentile(), them_vs_rank.percentile()))
                }
                None => {
                    let p = vs_rank.percentile();
                    (vs_rank, (p, None))
                }
            };
            Row {
                cmp,
                radar,
                h2h: match (&cat, h2h) {
                    (Cat::Split(k), true) => Some(stats::head_to_head(&mine_m, *k)),
                    _ => None,
                },
                cat,
            }
        };
        let h2h = self.mode == Mode::Public && theirs.is_none();
        let mut splits: Vec<Row> = SplitKind::ALL.iter().map(|k| row(Cat::Split(*k), h2h)).collect();
        splits.insert(5, row(Cat::FortBlind, false));
        let ows = OW_TYPES.iter().map(|t| row(Cat::Ow(t.to_string()), false)).collect();
        let bastions = BASTION_TYPES.iter().map(|t| row(Cat::Bastion(t.to_string()), false)).collect();
        let steps = SplitKind::ALL
            .iter()
            .map(|&k| {
                let mine_b = stats::breakdown(mine.iter().copied(), k, rules);
                let others_b = match &theirs {
                    Some(t) => stats::breakdown(t.iter().copied(), k, rules),
                    None => stats::breakdown(others.iter().copied(), k, rules),
                };
                StepTable { rows: stats::step_rows(&mine_b, &others_b), mine_runs: mine_b.runs, others_runs: others_b.runs }
            })
            .collect();
        let their_n = theirs_m.as_ref().map(|t| t.len()).unwrap_or(0);
        let their_misc = theirs_m.as_ref().map(|t| stats::misc(t, &their_uuid));
        drop(theirs);
        drop(theirs_m);
        drop(target_guard);
        self.analysis = Some(Analysis {
            n: mine_m.len(),
            misc: stats::misc(&mine_m, &uuid),
            others_runs: others.len(),
            their_n,
            their_misc,
            key,
            splits,
            ows,
            bastions,
            steps,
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
        crate::platform::open(url);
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
        if self.hide_in > 0 {
            self.hide_in -= 1;
            if self.hide_in == 0 {
                // without a tray icon there'd be no way to bring it back
                if self._tray.is_some() {
                    crate::tray::hide();
                }
            } else {
                ctx.request_repaint();
            }
        }
        // closing keeps it running in the tray (when there is one), so overlays keep going
        // (screenshot runs close themselves when done, so they really close)
        if ctx.input(|i| i.viewport().close_requested()) && self.settings.close_to_tray && self._tray.is_some() && std::env::var_os("RS_SHOTS").is_none() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            crate::tray::hide();
        }
        if let Some(name) = self.open_player.take() {
            self.load_player(&ctx, name);
        }
        if let Some(name) = self.open_compare.take() {
            self.load_compare(&ctx, Some(name));
        }
        self.compare_info = self.compare.as_ref().and_then(|c| {
            let d = c.data.lock().unwrap();
            d.profile.as_ref().map(|p| (p.nickname.clone(), p.uuid.clone()))
        });
        #[cfg(debug_assertions)]
        self.selftest_step(&ctx);
        // Keep the comparison crawler on the season we compare against, with a target per rank.
        if let Some(s) = self.compare_season() {
            *self.baseline.want.lock().unwrap() = Some((s, self.sample_targets()));
        }
        self.remember_my_tier();
        // the overlay engine follows the settings
        let ecfg = self.engine_cfg();
        {
            let mut cur = self.engine.cfg.lock().unwrap();
            if *cur != ecfg {
                *cur = ecfg;
            }
        }

        egui::Panel::top("top")
            .frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::symmetric(14, 10)))
            .show(ui, |ui| self.top_bar(ui));
        self.update_banner(ui);
        egui::Panel::bottom("status")
            .frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::symmetric(14, 5)))
            .show(ui, |ui| self.status_bar(ui));
        egui::Panel::left("nav")
            .resizable(false)
            .exact_size(176.0)
            .frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::same(12)))
            // scrolls when the window is too short for every page
            .show(ui, |ui| egui::ScrollArea::vertical().id_salt("nav-scroll").auto_shrink([false, false]).show(ui, |ui| self.nav(ui)));
        if self.page == Page::RecapStory {
            egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::BG)).show(ui, |ui| self.recap_story(ui));
        } else {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(theme::BG).inner_margin(egui::Margin::same(18)))
                .show(ui, |ui| {
                    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| self.page(ui));
                });
        }
        self.settings_window(&ctx);
        self.recap_card_window(&ctx);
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
        // the viewed player first, then whoever is being compared with
        let asking = [self.player.clone(), self.compare.clone()].into_iter().flatten().find_map(|p| {
            let d = p.data.lock().unwrap();
            let c = d.confirm.clone()?;
            let name = d.profile.as_ref().map(|p| p.nickname.clone()).unwrap_or_else(|| d.name.clone());
            drop(d);
            Some((p, c, name))
        });
        let Some((p, c, name)) = asking else { return };
        let budget = self.api.budget();
        let left = budget.map(|b| b.remaining as usize).unwrap_or(500);
        let resets = budget.map(|b| b.resets_at.saturating_duration_since(std::time::Instant::now()).as_secs());
        let mut decision = None;
        let max_h = (ctx.content_rect().height() - 160.0).max(100.0);
        let resp = egui::Modal::new(egui::Id::unique("confirm-download")).show(ctx, |ui| {
            ui.set_width(460.0_f32.min(ctx.content_rect().width() - 60.0));
            let total = egui::ScrollArea::vertical().id_salt("confirm-scroll").max_height(max_h).show(ui, |ui| {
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
            total
            }).inner;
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
        // RS_NO_DOWNLOAD: answer "Cancel" to download prompts (use only saved data)
        if std::env::var_os("RS_NO_DOWNLOAD").is_some() {
            for h in [&self.player, &self.compare].into_iter().flatten() {
                if h.data.lock().unwrap().confirm.is_some() {
                    *h.ctl.decision.lock().unwrap() = Some(Decision::Cancel);
                }
            }
        }
        let fetched = |f: Option<bool>| f.unwrap_or(false);
        let want_base: usize = std::env::var("RS_WAIT_BASELINE").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let base_ok = self.compare_season().is_some_and(|s| self.baseline.get(s).matches >= want_base);
        // "type=TEXT" steps type into the search box and wait for any name check
        if let Some((page, _)) = s.steps.get(s.i)
            && let Some(text) = page.strip_prefix("type=")
        {
            if self.search.text != text {
                self.search.text = text.to_string();
                self.search.edited = Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
                self.search.open = true;
            }
            ctx.memory_mut(|m| m.request_focus(egui::Id::unique("search-box")));
            let pending = self.lookups.values().any(|l| matches!(l, Lookup::Pending(_)));
            let page_name = page.clone();
            match s.step(ctx, !pending && self.heads.loading() == 0 && self.search.edited.is_some_and(|t| t.elapsed().as_millis() > 1500)) {
                Some(_) => self.shots = Some(s),
                None => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
            let _ = page_name;
            return;
        }
        // "compare=NAME" steps compare with that player (needs them saved for the period)
        if let Some((page, _)) = s.steps.get(s.i)
            && let Some(name) = page.strip_prefix("compare=")
            && self.compare_to.as_deref() != Some(name)
        {
            self.open_compare = Some(name.to_string());
            self.shots = Some(s);
            ctx.request_repaint();
            return;
        }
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
        let settled = |h: &Option<PlayerHandle>| {
            h.as_ref().is_none_or(|p| {
                let d = p.data.lock().unwrap();
                d.done || d.confirm.is_some() || d.waiting_until.is_some()
            })
        };
        let ready = base_ok
            && settled(&self.player)
            && settled(&self.compare)
            && self.heads.loading() == 0
            && match self.page {
                Page::Leaderboard => fetched(self.lb.as_ref().map(|l| l.2.lock().unwrap().is_some())),
                Page::Race => fetched(self.race.as_ref().map(|l| l.1.lock().unwrap().is_some())),
                Page::Live => fetched(self.live.as_ref().map(|l| l.lock().unwrap().is_some())),
                Page::Overlay(id) => self.engine.out.lock().unwrap().get(&id).is_some_and(|p| !p.name.is_empty()),
                Page::Recap | Page::RecapStory | Page::RecapResults => self.recap_ready(),
                _ => true,
            };
        if let Some(log) = std::env::var_os("RS_SHOT_LOG") {
            let line = format!(
                "step {} base_ok {} player {} compare {} heads {} page {:?} compare-state {:?}
",
                s.i,
                base_ok,
                settled(&self.player),
                settled(&self.compare),
                self.heads.loading(),
                self.page,
                self.compare.as_ref().map(|c| {
                    let d = c.data.lock().unwrap();
                    (d.progress.clone(), d.notice.clone(), d.error.clone(), d.matches.len(), d.done)
                })
            );
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
                let _ = f.write_all(line.as_bytes());
            }
        }
        match s.step(ctx, ready) {
            Some((page, mode)) => {
                let page = page.split_once('#').map(|(p, _)| p.to_string()).unwrap_or(page);
                let page = if page.starts_with("compare=") { "overview".to_string() } else { page };
                self.steps_on_top = false;
                if let Some(k) = page.strip_prefix("steps-") {
                    self.steps_on_top = true;
                    self.step_split = SplitKind::ALL.into_iter().find(|s| s.name().eq_ignore_ascii_case(k)).unwrap_or(SplitKind::Overworld);
                }
                self.page = match page.as_str() {
                    "splits" => Page::Splits,
                    p if p.starts_with("steps-") => Page::Splits,
                    "types" => Page::Types,
                    "matches" | "match" => Page::Matches,
                    "graphs" | "graph-elo" => Page::Graphs,
                    "leaderboard" => Page::Leaderboard,
                    "records" => Page::Leaderboard,
                    "race" => Page::Race,
                    "live" => Page::Live,
                    p if p.starts_with("export") => Page::Export,
                    p if p.starts_with("overlay") => Page::Overlay(self.settings.overlays.first().map(|o| o.id).unwrap_or(1)),
                    "recap" => Page::Recap,
                    p if p.starts_with("recap-story-") => Page::RecapStory,
                    "recap-results" | "recap-cards" => Page::RecapResults,
                    _ => Page::Overview,
                };
                if page.starts_with("recap-") {
                    let slide = page.strip_prefix("recap-story-").and_then(|n| n.parse().ok());
                    self.recap_shot(ctx, if mode == "private" { crate::recap::Kind::Private } else { crate::recap::Kind::Public }, slide, page == "recap-cards");
                }
                if let Some(f) = page.strip_prefix("export-") {
                    self.settings.export.format = match f {
                        "pdf" => crate::export::Format::Pdf,
                        "png" => crate::export::Format::Png,
                        _ => crate::export::Format::Txt,
                    };
                    if std::env::var_os("RS_EXPORT_ALL").is_some() {
                        export_page::everything(&mut self.settings.export);
                    }
                }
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
                    let of_type = || d.matches.iter().filter(|m| m.m.match_type == want);
                    self.selected_match = of_type().find(|m| m.opps.len() >= 2).or_else(|| of_type().find(|m| !m.opps.is_empty())).map(|m| m.m.id);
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
        // buttons on the right get their own row when they don't fit after the name and buttons
        let mut fits = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Ranked Stats").font(theme::bold(18.0)));
            ui.add_space(16.0);
            self.search_box(ui);
            let shown = self.player.as_ref().and_then(|p| {
                let d = p.data.lock().unwrap();
                d.profile.as_ref().map(|pr| (pr.nickname.clone(), pr.uuid.clone(), pr.elo))
            });
            if let Some((name, uuid, elo)) = shown {
                ui.add_space(12.0);
                self.heads.show(ui, &uuid, 24.0);
                ui.label(RichText::new(&name).font(theme::bold(16.0)));
                if let Some(e) = elo {
                    let t = Tier::of(e);
                    ui.label(RichText::new(format!("{} {e}", t.name())).color(theme::tier_colour(t)));
                }
                if !self.settings.default_player.eq_ignore_ascii_case(&name)
                    && ui.small_button("Make default").on_hover_text("Open this player when the app starts").clicked()
                {
                    self.settings.default_player = name.clone();
                    if let Some(d) = &mut self.draft {
                        d.default_player = name.clone();
                    }
                    self.settings.save();
                }
                let fav = self.settings.favourites.iter().position(|f| f.uuid == uuid);
                let (icon, tip) = if fav.is_some() { ("★ Favourite", "Remove from favourites") } else { ("☆ Favourite", "Add to favourites") };
                let col = if fav.is_some() { theme::WARN } else { theme::TEXT };
                if ui.add(egui::Button::new(RichText::new(icon).color(col)).small()).on_hover_text(tip).clicked() {
                    match fav {
                        Some(i) => {
                            self.settings.favourites.remove(i);
                        }
                        None => self.settings.favourites.push(Favourite { name: name.clone(), uuid: uuid.clone() }),
                    }
                    self.settings.save();
                }
            }
            self.favourites_menu(ui);
            fits = ui.available_size_before_wrap().x >= self.top_right_w + 16.0;
            if fits {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.top_right(ui));
            }
        });
        if !fits {
            ui.add_space(4.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.top_right(ui));
        }
    }

    /// Ko-fi, Settings, Export, Refresh and the period picker (right to left).
    fn top_right(&mut self, ui: &mut Ui) {
                if ui.button("Ko-fi").on_hover_text("Support Ranked Stats on Ko-fi (ko-fi.com/urmamge)").clicked() {
                    open_url("https://ko-fi.com/urmamge");
                }
                if ui.button("Settings").clicked() {
                    let mut d = self.settings.clone();
                    d.start_with_windows = crate::tray::autostart_on();
                    self.settings_error = None;
                    self.draft = Some(d);
                }
                if ui.add(egui::Button::selectable(self.page == Page::Export, "Export")).on_hover_text("Save stats as a PDF, image or text").clicked() {
                    self.page = if self.page == Page::Export { Page::Overview } else { Page::Export };
                }
                if let Some(p) = &self.player
                    && p.data.lock().unwrap().done
                    && ui.button("Refresh").on_hover_text("Fetch new matches").clicked()
                {
                    self.reload_player();
                }
                self.period_picker(ui);
                self.top_right_w = ui.min_rect().width();
    }

    /// Favourite players, one click to open.
    fn favourites_menu(&mut self, ui: &mut Ui) {
        let label = format!("Favourites ({})", self.settings.favourites.len());
        ui.menu_button(label, |ui| {
            if self.settings.favourites.is_empty() {
                ui.label(RichText::new("Open a player and press ☆ Favourite to add them here.").color(theme::DIM));
                return;
            }
            let mut remove = None;
            let favs = self.settings.favourites.clone();
            let max_h = (ui.ctx().content_rect().height() - 120.0).max(150.0);
            egui::ScrollArea::vertical().id_salt("favs-scroll").max_height(max_h).show(ui, |ui| {
            for (i, f) in favs.iter().enumerate() {
                ui.horizontal(|ui| {
                    self.heads.show(ui, &f.uuid, 22.0);
                    let elo = self.names.get(&f.name).and_then(|k| k.elo);
                    let text = match elo {
                        Some(e) => RichText::new(format!("{}  {}", f.name, e)),
                        None => RichText::new(&f.name),
                    };
                    if ui.add(egui::Button::new(text).frame(false).min_size(vec2(170.0, 22.0))).clicked() {
                        self.open_player = Some(f.name.clone());
                        ui.close();
                    }
                    if ui.small_button("✕").on_hover_text("Remove from favourites").clicked() {
                        remove = Some(i);
                    }
                });
            }
            });
            if let Some(i) = remove {
                self.settings.favourites.remove(i);
                self.settings.save();
            }
        });
    }

    /// Suggestions for a search box: favourites first, then known names.
    fn suggestions(&self, text: &str) -> Vec<Known> {
        let q = text.trim().to_lowercase();
        if q.is_empty() {
            return vec![];
        }
        let mut out: Vec<Known> = self
            .settings
            .favourites
            .iter()
            .filter(|f| f.name.to_lowercase().contains(&q))
            .map(|f| self.names.get(&f.name).unwrap_or(Known { name: f.name.clone(), uuid: f.uuid.clone(), elo: None, seen: 0 }))
            .collect();
        for k in self.names.search(&q, 8) {
            if !out.iter().any(|o| o.uuid == k.uuid) {
                out.push(k);
            }
        }
        // the exact name first, whoever it is
        if let Some(i) = out.iter().position(|k| k.name.to_lowercase() == q) {
            let k = out.remove(i);
            out.insert(0, k);
        }
        out.truncate(8);
        out
    }

    /// Search box with autofill from known names; an unknown name is looked up (one request)
    /// once you stop typing, so you see whether it exists before opening it.
    fn search_box(&mut self, ui: &mut Ui) {
        let mut sb = std::mem::take(&mut self.search);
        let picked = self.search_widget(ui, &mut sb, "search-box", "Search a player…", true);
        self.search = sb;
        if let Some(name) = picked {
            self.search.text = name.clone();
            self.open_player = Some(name);
        }
    }

    /// A search box with autofill. Returns the name picked (Enter, click or the button).
    fn search_widget(&mut self, ui: &mut Ui, sb: &mut SearchBox, id: &str, hint: &str, with_button: bool) -> Option<String> {
        let ctx = ui.ctx().clone();
        let suggest_id = format!("{id}-suggestions");
        let id = egui::Id::unique(id);
        let list = self.suggestions(&sb.text);
        let open_list = sb.open && !sb.text.trim().is_empty();
        // arrow keys move through the list while typing
        let focused_before = ctx.memory(|m| m.has_focus(id));
        if focused_before && open_list && !list.is_empty() {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)) {
                sb.sel = (sb.sel + 1).min(list.len() - 1);
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
                sb.sel = sb.sel.saturating_sub(1);
            }
        }
        let r = ui.add(egui::TextEdit::singleline(&mut sb.text).id(id).hint_text(hint).desired_width(220.0));
        if r.changed() {
            sb.edited = Some(std::time::Instant::now());
            sb.sel = 0;
            sb.open = true;
        }
        if r.gained_focus() {
            sb.open = true;
        }
        if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            sb.open = false;
        }
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let mut pick: Option<String> = None;
        if enter {
            pick = Some(match list.get(sb.sel) {
                Some(k) if open_list => k.name.clone(),
                _ => sb.text.trim().to_string(),
            });
        }
        if with_button && ui.button("Search").clicked() {
            pick = Some(sb.text.trim().to_string());
        }

        // exact lookup of an unknown name, half a second after the last key
        let typed = sb.text.trim().to_lowercase();
        let valid = typed.len() >= 2 && typed.len() <= 16 && typed.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if valid
            && self.names.get(&typed).is_none()
            && !self.lookups.contains_key(&typed)
            && sb.edited.is_some_and(|t| t.elapsed() > std::time::Duration::from_millis(500))
            && self.api.budget().is_none_or(|b| b.remaining > 5)
        {
            let api = self.api.clone();
            let names = self.names.clone();
            let q = typed.clone();
            let f = loader::fetch(
                move || {
                    let r = api.profile(&q);
                    if let Ok(p) = &r {
                        names.add(&p.nickname, &p.uuid, p.elo, fmt::now());
                    }
                    r
                },
                waker(&ctx),
            );
            self.lookups.insert(typed.clone(), Lookup::Pending(f));
        } else if valid && sb.edited.is_some_and(|t| t.elapsed() <= std::time::Duration::from_millis(500)) {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        for l in self.lookups.values_mut() {
            if let Lookup::Pending(f) = l {
                let done = f.lock().unwrap().as_ref().map(|r| match r {
                    Ok(_) => Lookup::Found,
                    Err(e) if e.starts_with("No player") => Lookup::NotFound,
                    Err(_) => Lookup::Failed,
                });
                if let Some(d) = done {
                    *l = d;
                }
            }
        }
        // a failed lookup (network, limit) can be tried again later
        self.lookups.retain(|_, l| !matches!(l, Lookup::Failed));

        let show = open_list && (r.has_focus() || sb.hovered) && pick.is_none();
        sb.hovered = false;
        if show {
            let width = r.rect.width().max(300.0);
            let area = egui::Area::new(egui::Id::unique(&suggest_id))
                .order(egui::Order::Foreground)
                .fixed_pos(r.rect.left_bottom() + vec2(0.0, 4.0))
                .show(&ctx, |ui| {
                    egui::Frame::popup(ui.style()).fill(theme::PANEL).show(ui, |ui| {
                        ui.set_width(width);
                        for (i, k) in list.iter().enumerate() {
                            let sel = i == sb.sel;
                            let fav = self.settings.favourites.iter().any(|f| f.uuid == k.uuid);
                            let row = ui.horizontal(|ui| {
                                self.heads.show(ui, &k.uuid, 22.0);
                                let mut name = RichText::new(&k.name).size(15.0);
                                if k.name.to_lowercase() == typed {
                                    name = name.font(theme::bold(15.0));
                                }
                                ui.label(name);
                                if fav {
                                    ui.label(RichText::new("★").color(theme::WARN));
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match k.elo {
                                    Some(e) => {
                                        let t = Tier::of(e);
                                        ui.label(RichText::new(format!("{} {e}", t.name())).color(theme::tier_colour(t)));
                                    }
                                    None => {
                                        ui.label(RichText::new("unranked").color(theme::DIM));
                                    }
                                });
                            });
                            let rect = row.response.rect.expand2(vec2(4.0, 2.0));
                            let resp = ui.interact(rect, egui::Id::unique((suggest_id.as_str(), i)), Sense::click());
                            if sel || resp.hovered() {
                                ui.painter().rect_filled(rect, 4.0, theme::ACCENT.gamma_multiply(0.18));
                            }
                            if resp.clicked() {
                                pick = Some(k.name.clone());
                            }
                        }
                        if !valid && list.is_empty() {
                            let why = if typed.len() < 2 { "Keep typing…" } else { "Names only have letters, numbers and _, up to 16" };
                            ui.label(RichText::new(why).color(theme::DIM));
                        }
                        let exact_known = list.iter().any(|k| k.name.to_lowercase() == typed);
                        if !exact_known && valid {
                            match self.lookups.get(&typed) {
                                Some(Lookup::Pending(_)) => {
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.label(RichText::new(format!("Checking \"{}\"…", sb.text.trim())).color(theme::DIM));
                                    });
                                }
                                Some(Lookup::NotFound) => {
                                    ui.label(RichText::new(format!("No player called \"{}\"", sb.text.trim())).color(theme::BAD));
                                }
                                _ if list.is_empty() => {
                                    ui.label(RichText::new("Keep typing…").color(theme::DIM));
                                }
                                _ => {}
                            }
                        }
                    });
                });
            sb.hovered = area.response.hovered() || area.response.contains_pointer();
        }
        let pick = pick.filter(|n| !n.is_empty());
        if pick.is_some() {
            sb.open = false;
        }
        pick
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
        // Right side first, so the left side gets what's left over and is cut short (full text
        // on hover) instead of drawing over it.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let s = self.baseline.status.lock().unwrap().clone();
            let right = if s.is_empty() {
                self.compare_season().map(|season| format!("Comparison data: {} S{season} ranked matches", self.baseline.get(season).matches))
            } else {
                Some(s)
            };
            if let Some(r) = right {
                ui.add(egui::Label::new(RichText::new(r).color(theme::DIM)).truncate());
            }
            let _ = self.baseline.version.load(Ordering::Relaxed);
            ui.add_space(16.0);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| self.status_left(ui));
        });
    }

    fn status_left(&mut self, ui: &mut Ui) {
        let handles: Vec<(PlayerHandle, bool)> =
            [self.player.clone().map(|p| (p, false)), self.compare.clone().map(|p| (p, true))].into_iter().flatten().collect();
        let mut shown_notice: Option<String> = None;
        for (p, is_compare) in &handles {
            let d = p.data.lock().unwrap();
            // The compared player's notice is usually the same rate-limit message: say it once.
            let notice = d.notice.clone().filter(|n| shown_notice.as_ref() != Some(n));
            let busy = !d.done && d.confirm.is_none();
            if *is_compare && d.done && notice.is_none() && d.error.is_none() {
                continue;
            }
            if *is_compare {
                ui.label(RichText::new(format!("Comparing with {}:", d.name)).color(theme::DIM));
            }
            if let Some(until) = d.waiting_until {
                let secs = until.saturating_duration_since(std::time::Instant::now()).as_secs();
                ui.spinner();
                ui.add(egui::Label::new(RichText::new(format!("API limit reached: carrying on in {}:{:02}", secs / 60, secs % 60)).color(theme::WARN)).truncate());
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
            } else if let Some(pr) = &d.progress {
                ui.spinner();
                ui.add(egui::Label::new(RichText::new(pr).color(theme::DIM)).truncate());
            }
            if busy && ui.small_button("Cancel").on_hover_text("Stop downloading; the comparison data carries on").clicked() {
                p.ctl.cancel.store(true, Ordering::Relaxed);
            }
            if let Some(n) = &notice {
                ui.add(egui::Label::new(RichText::new(n).color(theme::WARN)).truncate());
            }
            if let Some(e) = &d.error {
                ui.add(egui::Label::new(RichText::new(e).color(theme::BAD)).truncate());
            }
            if notice.is_some() {
                shown_notice = notice;
            }
            ui.add_space(12.0);
        }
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
        self.recap_nav(ui, true);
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
        ui.add_space(14.0);
        ui.label(RichText::new("STREAM").size(11.0).color(theme::DIM));
        let overlays: Vec<(u32, String)> = self.settings.overlays.iter().map(|o| (o.id, o.name.clone())).collect();
        for (id, name) in overlays {
            item(ui, &mut self.page, Page::Overlay(id), &name);
        }
        let add = ui.add_sized([ui.available_width(), 28.0], egui::Button::new(RichText::new("+ Add overlay").color(theme::ACCENT)).fill(theme::PANEL).stroke(egui::Stroke::new(1.0, theme::BORDER)));
        if add.on_hover_text("A small OBS browser source showing your splits or stats").clicked() {
            self.add_overlay();
        }
        self.recap_nav(ui, false);
    }

    fn page(&mut self, ui: &mut Ui) {
        match self.page {
            Page::Leaderboard => return self.leaderboard_page(ui),
            Page::Race => return self.race_page(ui),
            Page::Live => return self.live_page(ui),
            Page::Overlay(id) => return self.overlay_page(ui, id),
            Page::Recap | Page::RecapStory => return self.recap_page(ui),
            Page::RecapResults => return self.recap_results(ui),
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
        if matches!(self.page, Page::Overview | Page::Splits | Page::Types | Page::Graphs | Page::Export) {
            ui.add_space(6.0);
            self.compare_bar(ui, &d);
        }
        ui.add_space(8.0);

        self.ensure_analysis(&d);
        match self.page {
            Page::Overview => self.overview_page(ui, &d),
            Page::Splits => self.splits_page(ui, &d),
            Page::Types => self.types_page(ui),
            Page::Matches => self.matches_page(ui, &d),
            Page::Graphs => self.graphs_page(ui, &d),
            Page::Export => self.export_page(ui, &d),
            _ => {}
        }
    }

    /// "Gold players" / "All players", or the compared-with player's name.
    fn target_name(&self) -> String {
        if let Some(n) = &self.compare_to {
            return self.compare_info.as_ref().map(|i| i.0.clone()).unwrap_or_else(|| n.clone());
        }
        self.rank_name()
    }

    fn rank_name(&self) -> String {
        // try_lock: the page may already hold the player's data (it's only a fallback until
        // the analysis exists)
        let tier = self.analysis.as_ref().and_then(|a| a.key.tier).or_else(|| {
            let p = self.player.as_ref()?;
            let d = p.data.try_lock().ok()?;
            self.tier_for(&d)
        });
        tier.map(|t| format!("{} players", t.name())).unwrap_or_else(|| "All players".into())
    }

    fn comparing_player(&self) -> bool {
        self.compare_to.is_some() && self.compare_data().is_some()
    }

    fn compare_label(&self) -> String {
        let Some(a) = &self.analysis else { return String::new() };
        if self.comparing_player() {
            let what = if self.mode == Mode::Public { "public matches" } else { "private rooms" };
            return format!("Compared with {}'s {} {} ({}), same rules as yours", self.target_name(), a.their_n, what, self.settings.period.label().to_lowercase());
        }
        format!("Compared with {} from a sample of S{} ranked matches ({} runs)", self.rank_name(), a.key.baseline.0, a.others_runs)
    }

    /// "Compare with: [players at my rank / a player ▾] [+]".
    fn compare_bar(&mut self, ui: &mut Ui, d: &PlayerData) {
        let since = self.since();
        let season_only = self.season_only();
        let period = self.settings.period;
        let stale = self.saved.as_ref().is_none_or(|(p, t, _)| *p != period || t.elapsed() > std::time::Duration::from_secs(10));
        if stale {
            let list = loader::saved_players(&crate::config::cache_dir().join("players"), since, season_only, self.settings.include_casual);
            self.saved = Some((period, std::time::Instant::now(), list));
        }
        let me = d.profile.as_ref().map(|p| p.uuid.clone()).unwrap_or_default();
        let saved: Vec<loader::Saved> = self.saved.as_ref().map(|s| s.2.iter().filter(|p| p.uuid != me).cloned().collect()).unwrap_or_default();
        // my own tier, whatever the comparison is set to
        let my_tier = d.profile.as_ref().and_then(|p| p.elo).or_else(|| d.season_elos.last().map(|s| s.1)).map(Tier::of);
        let my_label = format!("Players at my rank ({} players)", my_tier.map(|t| t.name()).unwrap_or("All"));
        let rank_label = match self.settings.compare_tier {
            TierChoice::Auto => my_label.clone(),
            TierChoice::All => "All players".to_string(),
            TierChoice::Tier(t) if Some(t) == my_tier => my_label.clone(),
            TierChoice::Tier(t) => format!("{} players", t.name()),
        };
        let per_tier = self.compare_season().map(|s| self.baseline.get(s).per_tier).unwrap_or_default();
        let ctx = ui.ctx().clone();
        let mut choose: Option<Option<String>> = None;
        let mut pick_tier: Option<TierChoice> = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Compare with").font(theme::bold(15.0)));
            let current = match &self.compare_to {
                Some(n) => n.clone(),
                None => rank_label.clone(),
            };
            let compare_uuid = self.compare_info.as_ref().map(|i| i.1.clone());
            if let Some(u) = &compare_uuid {
                self.heads.show(ui, u, 22.0);
            }
            egui::ComboBox::from_id_salt("compare-with")
                .selected_text(RichText::new(current).font(theme::bold(14.0)))
                .width(260.0)
                .show_ui(ui, |ui| {
                    let on_ranks = self.compare_to.is_none();
                    let tier_now = self.settings.compare_tier;
                    let mine_sel = on_ranks && (tier_now == TierChoice::Auto || my_tier.is_some_and(|t| tier_now == TierChoice::Tier(t)));
                    if ui.selectable_label(mine_sel, &my_label).on_hover_text("The comparison sample: ranked runs by players in your rank tier").clicked() {
                        pick_tier = Some(TierChoice::Auto);
                    }
                    ui.label(RichText::new("Other ranks (what you do better or worse than them)").size(12.0).color(theme::DIM));
                    for (i, t) in Tier::ALL.into_iter().enumerate().rev() {
                        if Some(t) == my_tier {
                            continue;
                        }
                        let rel = match my_tier {
                            Some(m) if t.bounds().0 > m.bounds().0 => " · higher",
                            Some(_) => " · lower",
                            None => "",
                        };
                        let sel = on_ranks && tier_now == TierChoice::Tier(t);
                        let text = format!("{} players{rel} · {} matches", t.name(), per_tier[i]);
                        if ui.selectable_label(sel, text).on_hover_text(format!("Ranked runs by {} players ({}–{} Elo) from the sample", t.name(), t.bounds().0, t.bounds().1 - 1)).clicked() {
                            pick_tier = Some(TierChoice::Tier(t));
                        }
                    }
                    if ui.selectable_label(on_ranks && tier_now == TierChoice::All, "All players").clicked() {
                        pick_tier = Some(TierChoice::All);
                    }
                    ui.separator();
                    ui.label(RichText::new(format!("Saved for {}", period.label().to_lowercase())).size(12.0).color(theme::DIM));
                    if saved.is_empty() {
                        ui.label(RichText::new("Nobody yet: use + to add someone").color(theme::DIM));
                    }
                    for p in &saved {
                        let sel = self.compare_to.as_ref().is_some_and(|c| c.eq_ignore_ascii_case(&p.name));
                        let row = ui.horizontal(|ui| {
                            self.heads.show(ui, &p.uuid, 20.0);
                            let elo = p.elo.map(|e| format!("{} {e}", Tier::of(e).name())).unwrap_or_else(|| "unranked".into());
                            ui.add(egui::Button::selectable(sel, format!("{}   {} · {} matches", p.name, elo, p.matches)))
                        });
                        if row.inner.clicked() {
                            choose = Some(Some(p.name.clone()));
                        }
                    }
                });
            if ui.button("+").on_hover_text("Compare with someone else (search)").clicked() {
                self.compare_adding = !self.compare_adding;
                self.compare_box = SearchBox::default();
                if self.compare_adding {
                    ctx.memory_mut(|m| m.request_focus(egui::Id::unique("compare-box")));
                }
            }
            if self.compare_adding {
                let mut sb = std::mem::take(&mut self.compare_box);
                let picked = self.search_widget(ui, &mut sb, "compare-box", "Who to compare with…", false);
                self.compare_box = sb;
                if let Some(name) = picked {
                    choose = Some(Some(name));
                    self.compare_adding = false;
                }
            }
            let off_my_rank = match self.settings.compare_tier {
                TierChoice::Auto => false,
                TierChoice::Tier(t) => Some(t) != my_tier,
                TierChoice::All => true,
            };
            if self.compare_to.is_none() && off_my_rank && ui.small_button("Back to my rank").clicked() {
                pick_tier = Some(TierChoice::Auto);
            }
            if self.compare_to.is_some() {
                if ui.small_button("Back to my rank").clicked() {
                    pick_tier = Some(TierChoice::Auto);
                }
                if let Some(c) = self.compare_data() {
                    let c = c.lock().unwrap();
                    let empty = self.mode_matches(&c).is_empty();
                    if empty && c.done {
                        let what = if self.mode == Mode::Public { "public matches" } else { "private rooms" };
                        ui.label(RichText::new(format!("{} has no {what} in this period", c.name)).color(theme::WARN));
                    }
                } else if self.compare.is_some() {
                    ui.spinner();
                }
            }
        });
        if let Some(t) = pick_tier {
            if self.settings.compare_tier != t {
                self.settings.compare_tier = t;
                if let Some(d) = &mut self.draft {
                    d.compare_tier = t;
                }
                self.settings.save();
            }
            choose = Some(None);
        }
        if let Some(c) = choose {
            self.compare_adding = false;
            self.load_compare(&ctx, c);
        }
    }

    // ---------- Overview stats ----------

    fn season_stats(&self, pr: &model::Profile) -> Vec<Stat> {
        let s = &pr.statistics.season;
        let wins = s.wins.ranked.unwrap_or(0);
        let losses = s.loses.ranked.unwrap_or(0);
        let played = s.played.ranked.unwrap_or(0);
        let draws = played.saturating_sub(wins + losses);
        let comps = s.completions.ranked.unwrap_or(0);
        let ffl = s.forfeits.ranked.unwrap_or(0) as f64 / losses.max(1) as f64;
        let avg_finish = (comps > 0).then(|| s.completion_time.ranked.unwrap_or(0) / comps as u64);
        let wr = (wins + losses > 0).then(|| wins as f64 / (wins + losses) as f64);
        let cr = (played > 0).then(|| comps as f64 / played as f64);
        vec![
            st("Elo", opt(pr.elo, |e| e.to_string()), pr.elo.map(|e| e as f64), 1, ""),
            st("Rank", opt(pr.rank, |r| format!("#{r}")), pr.rank.map(|r| r as f64), -1, ""),
            st("Peak Elo", opt(pr.season_result.highest, |e| e.to_string()), pr.season_result.highest.map(|e| e as f64), 1, ""),
            st("Top", opt(pr.season_result.last.percentile, |p| format!("{p:.1}%")), pr.season_result.last.percentile, -1, "Share of ranked players at or above this Elo, as reported by MCSR Ranked"),
            st("W / L / D", format!("{wins} / {losses} / {draws}"), None, 0, ""),
            st("Win rate", opt(wr, fmt::pct1), wr, 1, "Wins out of wins + losses"),
            st("Forfeit / loss", if losses > 0 { fmt::pct1(ffl) } else { "–".into() }, (losses > 0).then_some(ffl), -1, "Forfeits per loss"),
            st("Season best", opt(s.best_time.ranked, fmt::time), s.best_time.ranked.map(|t| t as f64), -1, ""),
            st("Avg finish", opt(avg_finish, fmt::time), avg_finish.map(|t| t as f64), -1, ""),
            st("Completion rate", opt(cr, fmt::pct1), cr, 1, "Matches finished"),
            st("Win streak", format!("{} (best {})", s.current_ws.ranked.unwrap_or(0), s.highest_ws.ranked.unwrap_or(0)), s.highest_ws.ranked.map(|w| w as f64), 1, ""),
            st("Phase points", opt(pr.season_result.last.phase_points, |p| p.to_string()), pr.season_result.last.phase_points.map(|p| p as f64), 1, ""),
        ]
    }

    fn lifetime_stats(&self, pr: &model::Profile) -> Vec<Stat> {
        let t = &pr.statistics.total;
        let playtime_h = t.playtime.ranked.unwrap_or(0) as f64 / 3_600_000.0;
        let per_day = pr.timestamp.first_online.map(|f| {
            let days = ((fmt::now() - f) as f64 / 86400.0).max(1.0);
            t.playtime.ranked.unwrap_or(0) as f64 / 60_000.0 / days
        });
        let n = |v: Option<u32>| v.map(|x| x as f64);
        vec![
            st("Personal best", opt(t.best_time.ranked, fmt::time), t.best_time.ranked.map(|x| x as f64), -1, ""),
            st("Games", t.played.ranked.unwrap_or(0).to_string(), n(t.played.ranked), 1, ""),
            st("Wins", t.wins.ranked.unwrap_or(0).to_string(), n(t.wins.ranked), 1, ""),
            st("Completions", t.completions.ranked.unwrap_or(0).to_string(), n(t.completions.ranked), 1, ""),
            st("Best win streak", t.highest_ws.ranked.unwrap_or(0).to_string(), n(t.highest_ws.ranked), 1, ""),
            st("Playtime", format!("{playtime_h:.1} h"), Some(playtime_h), 0, ""),
            st("Playtime / day", opt(per_day, |m| format!("{m:.1} min")), per_day, 0, "Since first playing ranked"),
            joined_stat(pr),
        ]
    }

    fn private_stats(&self, ms: &[&MyMatch], pr: &model::Profile) -> Vec<Stat> {
        let uuid = pr.uuid.as_str();
        let n = ms.len();
        let finishes: Vec<u64> = ms.iter().filter_map(|m| m.m.finish_for(uuid)).collect();
        let clean: Vec<u64> = ms
            .iter()
            .filter(|m| m.deaths() == 0 && !m.mine.iter().any(|s| s.attempt > 0))
            .filter_map(|m| m.m.finish_for(uuid))
            .collect();
        let deaths: u32 = ms.iter().map(|m| m.deaths()).sum();
        let death_resets: u32 = ms.iter().map(|m| m.death_resets()).sum();
        let with_death = ms.iter().filter(|m| m.deaths() > 0).count();
        let resets = ms.iter().filter(|m| m.mine.iter().any(|s| s.attempt > 0)).count();
        let playtime: u64 = ms.iter().map(|m| crate::splits::player_end_ms(&m.m, uuid)).sum();
        let avg = |v: &[u64]| (!v.is_empty()).then(|| v.iter().sum::<u64>() / v.len() as u64);
        let per = |x: usize| (n > 0).then(|| x as f64 / n as f64);
        vec![
            st("Matches", n.to_string(), Some(n as f64), 0, ""),
            st("Finished", format!("{} ({})", finishes.len(), opt(per(finishes.len()), fmt::pct)), per(finishes.len()), 1, ""),
            st("Best time", opt(finishes.iter().min().copied(), fmt::time), finishes.iter().min().map(|t| *t as f64), -1, ""),
            st("Avg finish", opt(avg(&finishes), fmt::time), avg(&finishes).map(|t| t as f64), -1, "Every finished run"),
            st("Avg finish, no deaths", opt(avg(&clean), fmt::time), avg(&clean).map(|t| t as f64), -1, "Finished runs with no real death or seed reset (death resets are fine)"),
            st("Deaths / match", opt(per(deaths as usize), |x| format!("{x:.2}")), per(deaths as usize), -1, ""),
            st("Matches with a death", format!("{with_death} ({})", opt(per(with_death), fmt::pct)), per(with_death), -1, ""),
            st("Matches with a reset", format!("{resets} ({})", opt(per(resets), fmt::pct)), per(resets), -1, "Seed resets"),
            st("Death resets / match", opt(per(death_resets as usize), |x| format!("{x:.2}")), per(death_resets as usize), 0, "Dying on purpose after setting your spawn; not counted as deaths"),
            st("Playtime", format!("{:.1} h", playtime as f64 / 3_600_000.0), None, 0, "Time spent in these matches"),
            st("Last played", opt(ms.first().map(|m| m.m.date), fmt::ago), None, 0, ""),
            joined_stat(pr),
        ]
    }

    fn misc_stats(&self, misc: &stats::Misc, ms: &[&MyMatch]) -> Vec<Stat> {
        misc_list(self.mode, misc, ms)
    }

    /// One stat section: a grid on its own, or You | Them rows when comparing with a player.
    fn stat_section(&self, ui: &mut Ui, id: &str, mine: Vec<Stat>, theirs: Option<Vec<Stat>>) {
        let Some(theirs) = theirs else {
            stat_grid(ui, id, mine.into_iter().map(|s| (s.label, s.text, s.hint)).collect());
            return;
        };
        let them = self.target_name();
        let cols_n = if mine.len() > 4 { 2 } else { 1 };
        let half = mine.len().div_ceil(cols_n);
        ui.columns(cols_n, |cols| {
            for (c, range) in [(0, 0..half), (1, half..mine.len())].into_iter().take(cols_n) {
                egui::Grid::new((id, c)).striped(true).spacing([18.0, 6.0]).min_col_width(80.0).show(&mut cols[c], |ui| {
                    ui.label("");
                    ui.label(RichText::new("You").color(theme::DIM));
                    ui.label(RichText::new(&them).color(theme::DIM));
                    ui.end_row();
                    for i in range.clone() {
                        let (a, b) = (&mine[i], &theirs[i]);
                        ui.label(RichText::new(a.label).color(theme::DIM)).on_hover_text(a.hint);
                        let (wa, wb) = match (a.num, b.num, a.better) {
                            (Some(x), Some(y), k) if k != 0 && x != y => {
                                let a_wins = if k > 0 { x > y } else { x < y };
                                (a_wins, !a_wins)
                            }
                            _ => (false, false),
                        };
                        let cell = |t: &str, w: bool| {
                            let r = RichText::new(t).font(theme::bold(16.0));
                            if w { r.color(theme::GOOD) } else { r }
                        };
                        ui.label(cell(&a.text, wa));
                        ui.label(cell(&b.text, wb));
                        ui.end_row();
                    }
                });
            }
        });
        ui.label(RichText::new("Green = better of the two").size(12.0).color(theme::DIM));
    }

    // ---------- Overview ----------

    fn overview_page(&mut self, ui: &mut Ui, d: &PlayerData) {
        let pr = d.profile.as_ref().unwrap();
        let ms = self.mode_matches(d);
        let target = if self.comparing_player() { self.compare_data() } else { None };
        let tg = target.as_ref().map(|t| t.lock().unwrap());
        let their_pr = tg.as_ref().and_then(|t| t.profile.clone());
        let their_ms: Option<Vec<&MyMatch>> = tg.as_ref().map(|t| self.mode_matches(t));
        match self.mode {
            Mode::Public => {
                let season_no = self.current_season().map(|s| s.0);
                heading(ui, &format!("Season {}", opt(season_no, |n| n.to_string())));
                let mine = self.season_stats(pr);
                let theirs = their_pr.as_ref().map(|p| self.season_stats(p));
                card(ui, |ui| self.stat_section(ui, "season", mine, theirs));
                ui.add_space(12.0);
                heading(ui, "Lifetime");
                let mine = self.lifetime_stats(pr);
                let theirs = their_pr.as_ref().map(|p| self.lifetime_stats(p));
                card(ui, |ui| self.stat_section(ui, "life", mine, theirs));
            }
            Mode::Private => {
                heading(ui, &format!("Private rooms · {}", self.settings.period.label()));
                let mine = self.private_stats(&ms, pr);
                let theirs = match (&their_ms, &their_pr) {
                    (Some(t), Some(p)) => Some(self.private_stats(t, p)),
                    _ => None,
                };
                card(ui, |ui| self.stat_section(ui, "priv", mine, theirs));
            }
        }
        ui.add_space(12.0);
        if let Some(a) = &self.analysis {
            heading(ui, &format!("From {} {} · {}", a.n, if self.mode == Mode::Public { "public matches" } else { "private rooms" }, self.settings.period.label()));
            let mine = self.misc_stats(&a.misc, &ms);
            let theirs = match (&a.their_misc, &their_ms) {
                (Some(m), Some(t)) => Some(self.misc_stats(m, t)),
                _ => None,
            };
            card(ui, |ui| self.stat_section(ui, "misc", mine, theirs));
            ui.add_space(12.0);
            self.insights(ui);
        }
    }

    /// Strongest and weakest splits, and where you die most.
    fn insights(&self, ui: &mut Ui) {
        let Some(a) = &self.analysis else { return };
        if self.comparing_player() {
            return self.insights_vs_player(ui, a);
        }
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

    /// Where you're closest to (or ahead of) the compared-with player, and the biggest gaps.
    fn insights_vs_player(&self, ui: &mut Ui, a: &Analysis) {
        let them = self.target_name();
        let mut diffs: Vec<(&Row, f64)> = a
            .splits
            .iter()
            .filter(|r| !matches!(r.cat, Cat::FortBlind))
            .filter(|r| r.cmp.mine.times.len() >= 3 && r.cmp.others.times.len() >= 3)
            .filter_map(|r| Some((r, r.cmp.time_diff()?)))
            .collect();
        heading(ui, &format!("You vs {them}"));
        card(ui, |ui| {
            ui.label(RichText::new(self.compare_label()).color(theme::DIM));
            ui.add_space(6.0);
            if diffs.is_empty() {
                ui.label("Not enough data: you both need 3+ runs through a split to compare it.");
                return;
            }
            diffs.sort_by(|x, y| x.1.total_cmp(&y.1));
            let line = |ui: &mut Ui, title: &str, rows: &[(&Row, f64)]| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(title).font(theme::bold(15.0)));
                    for (r, d) in rows {
                        let txt = format!("{} ({} {})", r.cat.label(), fmt::pct(d.abs()), if *d < 0.0 { "faster" } else { "slower" });
                        ui.label(RichText::new(txt).color(diff_colour(*d, true)));
                    }
                });
            };
            let n = diffs.len();
            line(ui, "Closest / ahead:", &diffs[..2.min(n)]);
            if n > 2 {
                let mut worst: Vec<_> = diffs[n.saturating_sub(2)..].to_vec();
                worst.reverse();
                line(ui, "Biggest gaps:", &worst);
            }
            let mut deadly: Vec<(&Row, f64)> = a
                .splits
                .iter()
                .filter(|r| !matches!(r.cat, Cat::FortBlind) && r.cmp.mine.entries >= 3)
                .filter_map(|r| Some((r, r.cmp.mine.death_rate()? - r.cmp.others.death_rate()?)))
                .filter(|x| x.1 > 0.0)
                .collect();
            deadly.sort_by(|x, y| y.1.total_cmp(&x.1));
            match deadly.first() {
                Some((r, _)) => {
                    ui.label(format!(
                        "You die more than {them} most in {}: {} of the time vs {}",
                        r.cat.label(),
                        opt(r.cmp.mine.death_rate(), fmt::pct),
                        opt(r.cmp.others.death_rate(), fmt::pct)
                    ));
                }
                None => {
                    ui.label(format!("You don't die more often than {them} in any split."));
                }
            }
        });
    }

    // ---------- Splits ----------

    fn splits_page(&mut self, ui: &mut Ui, _d: &PlayerData) {
        let Some(a) = &self.analysis else { return };
        let missing = self.compare_season().map(|s| self.baseline.get(s).no_steps.len()).unwrap_or(0);
        if self.steps_on_top {
            let mut pick = self.step_split;
            ui.label(RichText::new(self.compare_label()).color(theme::DIM));
            step_breakdown(ui, a, &mut pick, &self.table_target(), missing);
            return;
        }
        heading(ui, "Split performance");
        ui.label(RichText::new(self.compare_label()).color(theme::DIM));
        ui.add_space(6.0);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let rows: Vec<&Row> = a.splits.iter().filter(|r| !matches!(r.cat, Cat::FortBlind)).collect();
                let labels: Vec<String> = rows.iter().map(|r| r.cat.label()).collect();
                let vals: Vec<Option<f64>> = rows.iter().map(|r| r.radar.0).collect();
                let theirs: Option<Vec<Option<f64>>> = self.comparing_player().then(|| rows.iter().map(|r| r.radar.1).collect());
                charts::radar(ui, &labels, &vals, theirs.as_deref(), 260.0);
                ui.vertical(|ui| {
                    ui.add_space(20.0);
                    if theirs.is_some() {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("■ You").color(theme::ACCENT).font(theme::bold(14.0)));
                            ui.label(RichText::new(format!("■ {}", self.target_name())).color(theme::THEM).font(theme::bold(14.0)));
                        });
                        ui.label(RichText::new(format!("Both placed against {}.", self.rank_name())).color(theme::DIM));
                    }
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
        let t = self.table_target();
        card(ui, |ui| split_table(ui, "splits", &a.splits, self.mode == Mode::Public && !t.player, &t));
        ui.add_space(12.0);
        let mut pick = self.step_split;
        step_breakdown(ui, a, &mut pick, &t, if t.player { 0 } else { missing });
        self.step_split = pick;
        ui.add_space(12.0);
        self.insights(ui);
        ui.add_space(8.0);
        explain(ui, self.mode, self.rules(), self.comparing_player());
    }

    fn table_target(&self) -> Target {
        Target { name: self.target_name(), player: self.comparing_player() }
    }

    fn types_page(&mut self, ui: &mut Ui) {
        let Some(a) = &self.analysis else { return };
        heading(ui, "Overworld by structure");
        ui.label(RichText::new(format!("Overworld split time for each seed type. {}", self.compare_label())).color(theme::DIM));
        let t = self.table_target();
        card(ui, |ui| split_table(ui, "ows", &a.ows, false, &t));
        ui.add_space(14.0);
        heading(ui, "Bastion by type");
        ui.label(RichText::new("Bastion split (entering the bastion to finding the fortress or blind travelling) for each bastion type.").color(theme::DIM));
        card(ui, |ui| split_table(ui, "bastions", &a.bastions, false, &t));
        ui.add_space(8.0);
        explain(ui, self.mode, self.rules(), self.comparing_player());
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
                    egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).show(ui, |ui| self.match_detail(ui, m, &name, &uuid));
                });
            if resp.should_close() {
                self.selected_match = None;
            }
        }
        card(ui, |ui| {
            egui::Grid::new("matches").striped(true).spacing([18.0, 6.0]).show(ui, |ui| {
                for h in ["When", "Type", "Opponents", "Result", "Time", "Elo", "Deaths", "Seed", ""] {
                    ui.label(RichText::new(h).color(theme::DIM));
                }
                ui.end_row();
                for m in &ms {
                    ui.label(fmt::ago(m.m.date)).on_hover_text(fmt::date_time(m.m.date));
                    let (t, c) = type_tag(m.m.match_type);
                    ui.label(RichText::new(t).color(c));
                    let opps: Vec<&model::Player> = m.m.opponents(&uuid).collect();
                    if opps.is_empty() {
                        ui.label(RichText::new("solo").color(theme::DIM));
                    } else {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            // a big room would push the other columns off the page
                            let shown = if opps.len() > 4 { 3 } else { opps.len() };
                            for (i, o) in opps[..shown].iter().enumerate() {
                                if i > 0 {
                                    ui.label(RichText::new(", ").color(theme::DIM));
                                }
                                player_link(ui, &o.nickname, &mut self.open_player);
                            }
                            if shown < opps.len() {
                                let rest: Vec<&str> = opps[shown..].iter().map(|o| o.nickname.as_str()).collect();
                                ui.label(RichText::new(format!(" + {} more", rest.len())).color(theme::DIM)).on_hover_text(rest.join(", "));
                            }
                        });
                    }
                    let (txt, col) = match m.outcome(&uuid) {
                        Outcome::Win => ("Won", theme::GOOD),
                        Outcome::Loss => ("Lost", theme::BAD),
                        Outcome::Draw => ("Draw", theme::DIM),
                        Outcome::Finished => ("Finished", theme::GOOD),
                        Outcome::Unfinished => ("Didn't finish", theme::DIM),
                    };
                    match m.m.category_label() {
                        Some(c) => ui.label(RichText::new(format!("{txt} ({c})")).color(col)).on_hover_text("Room goal wasn't a full run, so this time isn't used for bests or averages"),
                        None => ui.label(RichText::new(txt).color(col)),
                    };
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
        let name_of = |u: &str| m.m.players.iter().find(|p| p.uuid == u).map(|p| p.nickname.clone()).unwrap_or_else(|| "?".into());
        let opp_names: Vec<String> = m.opps.iter().map(|(u, _)| name_of(u)).collect();
        let mut lanes = vec![charts::Lane { name: my_name, splits: &m.mine, events: events(uuid), finish: m.m.completion_for(uuid) }];
        for ((ou, os), name) in m.opps.iter().zip(&opp_names) {
            lanes.push(charts::Lane { name, splits: os, events: events(ou), finish: m.m.completion_for(ou) });
        }
        ui.add_space(6.0);
        charts::match_lanes(ui, &lanes, crate::splits::match_end_ms(&m.m));
        ui.label(RichText::new("Faded = didn't finish that split · red dot = death · hollow dot = death reset (on purpose) · white line = seed reset · yellow line = finished").size(12.0).color(theme::DIM));
        ui.add_space(6.0);
        egui::Grid::new("mdetail").striped(true).spacing([22.0, 4.0]).show(ui, |ui| {
            ui.label(RichText::new("Split").color(theme::DIM));
            ui.label(RichText::new(my_name).color(theme::DIM));
            for n in &opp_names {
                ui.label(RichText::new(n).color(theme::DIM));
            }
            ui.end_row();
            for k in SplitKind::ALL {
                let mine: Vec<_> = m.mine.iter().filter(|s| s.kind == k).collect();
                let theirs: Vec<Vec<&crate::splits::Split>> = m.opps.iter().map(|(_, s)| s.iter().filter(|s| s.kind == k).collect()).collect();
                if mine.is_empty() && theirs.iter().all(|t| t.is_empty()) {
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
                // each opponent's time, with how you compare: "you +7.6s" = you were 7.6 s slower
                let a = mine.iter().find(|s| s.finished).map(|s| s.duration() as f64);
                for t in &theirs {
                    ui.horizontal(|ui| {
                        cell(ui, t);
                        let b = t.iter().find(|s| s.finished).map(|s| s.duration() as f64);
                        if let (Some(a), Some(b)) = (a, b) {
                            ui.label(RichText::new(format!("you {}", fmt::delta(a - b))).size(12.5).color(diff_colour(a - b, true)))
                                .on_hover_text("Your first time through this split minus theirs (negative = you were faster)");
                        }
                    });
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
        let metric = self.metric;
        let (fmt_y, invert): (Box<dyn Fn(f64) -> String>, bool) = match metric {
            Metric::Elo => (Box::new(|y| format!("{y:.0}")), false),
            _ => (Box::new(fmt::time_f), true),
        };
        // x = position in your matches (oldest first), so gaps between sessions don't stretch
        // the graph; when comparing with someone, real dates, so both fit on one timeline
        let target = if self.comparing_player() { self.compare_data() } else { None };
        let by_date = target.is_some();
        let dates: Vec<i64> = ms.iter().rev().map(|m| m.m.date).collect();
        let x_of = |date: i64| -> Option<f64> {
            if by_date {
                return Some(date as f64);
            }
            let i = dates.partition_point(|&d| d < date);
            if i < dates.len() && dates[i] == date {
                return Some(i as f64);
            }
            if i == 0 || i >= dates.len() {
                return None;
            }
            let (a, b) = (dates[i - 1] as f64, dates[i] as f64);
            Some(i as f64 - 1.0 + (date as f64 - a) / (b - a).max(1.0))
        };
        let (mine_kept, mine_dropped) = graph_points(&ms, &uuid, metric, rules);
        let to_x = |pts: &[(i64, f64)]| -> Vec<(f64, f64)> { pts.iter().filter_map(|&(d, y)| Some((x_of(d)?, y))).collect() };
        let kept = to_x(&mine_kept);
        let dropped = to_x(&mine_dropped);
        let avg = to_x(&rolling(&mine_kept));
        // the compared-with player's average of their last 10, on the same timeline
        let their_avg: Vec<(f64, f64)> = target
            .as_ref()
            .map(|t| {
                let t = t.lock().unwrap();
                let their_uuid = t.profile.as_ref().map(|p| p.uuid.clone()).unwrap_or_default();
                let tms = self.mode_matches(&t);
                let (k, _) = graph_points(&tms, &their_uuid, metric, rules);
                to_x(&rolling(&k))
            })
            .unwrap_or_default();
        let series = [
            charts::Series { points: &kept, colour: theme::ACCENT.gamma_multiply(0.7), dots: true },
            charts::Series { points: &dropped, colour: theme::BAD.gamma_multiply(0.8), dots: true },
            charts::Series { points: &avg, colour: theme::GOOD, dots: false },
            charts::Series { points: &their_avg, colour: theme::THEM, dots: false },
        ];
        let fmt_x = |x: f64| {
            if by_date {
                return fmt::date(x as i64);
            }
            dates.get(x.round().max(0.0) as usize).map(|d| fmt::date(*d)).unwrap_or_default()
        };
        let fmt_x_long = |x: f64| {
            if by_date {
                return fmt::date_time(x as i64);
            }
            dates.get(x.round().max(0.0) as usize).map(|d| fmt::date_time(*d)).unwrap_or_default()
        };
        card(ui, |ui| charts::line_chart(ui, &series, 360.0, &*fmt_y, &fmt_x, &fmt_x_long, invert));
        let first = if by_date { "One dot per match, by date" } else { "One dot per match, oldest on the left" };
        let mut legend = vec![first.to_string(), "green line: your average of the last 10".to_string()];
        if target.is_some() {
            legend.push(if their_avg.is_empty() {
                format!("{} has nothing to plot here", self.target_name())
            } else {
                format!("orange line: {}'s average of their last 10", self.target_name())
            });
        }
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
            let names = self.names.clone();
            let (kind, season) = want;
            let f = loader::fetch(
                move || {
                    let r = match kind {
                        LbKind::Elo => api.leaderboard(season).map(LbData::Board),
                        LbKind::Phase => api.phase_leaderboard(season).map(LbData::Board),
                        LbKind::Records => api.record_leaderboard(season).map(LbData::Records),
                    };
                    let now = fmt::now();
                    match &r {
                        Ok(LbData::Board(lb)) => lb.users.iter().for_each(|u| names.add(&u.nickname, &u.uuid, u.elo, now)),
                        Ok(LbData::Records(rs)) => rs.iter().for_each(|e| names.add_player(&e.user, e.date)),
                        Err(_) => {}
                    }
                    r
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
                        let (elo, rank) = u.standing(self.lb_season.is_some());
                        ui.label(if phase { (i + 1).to_string() } else { opt(rank, |r| r.to_string()) });
                        player_link(ui, &u.nickname, &mut self.open_player);
                        if phase {
                            ui.label(RichText::new(opt(u.season_result.phase_points, |p| p.to_string())).font(theme::bold(14.0)));
                            ui.label(opt(u.pred_phase_points, |p| p.to_string()));
                        }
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
            let names = self.names.clone();
            let id = self.race_id;
            self.race = Some((
                id,
                loader::fetch(
                    move || {
                        let r = api.weekly_race(id);
                        if let Ok(race) = &r {
                            race.leaderboard.iter().for_each(|e| names.add_player(&e.player, 0));
                        }
                        r
                    },
                    waker(ui.ctx()),
                ),
            ));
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
            let names = self.names.clone();
            self.live = Some(loader::fetch(
                move || {
                    let r = api.live();
                    if let Ok(live) = &r {
                        let now = fmt::now();
                        live.matches.iter().flat_map(|m| &m.players).for_each(|p| names.add_player(p, now));
                    }
                    r
                },
                waker(ui.ctx()),
            ));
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
            .max_width((ctx.content_rect().width() - 40.0).max(300.0))
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                // the window never gets taller than the app: the settings scroll, the buttons stay
                let max_h = (ctx.content_rect().height() - 150.0).max(120.0);
                egui::ScrollArea::vertical().id_salt("settings-scroll").max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("settings").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                    ui.label("Default player");
                    ui.add(egui::TextEdit::singleline(&mut draft.default_player).hint_text("Opens when the app starts").desired_width(220.0));
                    ui.end_row();

                    ui.label("Period");
                    ui.label(RichText::new("Pick it in the top bar, next to Refresh.").color(theme::DIM));
                    ui.end_row();

                    ui.label("Private key");
                    ui.vertical(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut draft.private_key).password(true).hint_text("Paste it here").desired_width(260.0));
                        ui.set_max_width(380.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new("Lets overlays follow your own matches live, private rooms included. In MCSR Ranked: Profile › Settings › Generate & Copy API Private Key. Only sent to MCSR Ranked; saved in this app's settings file.")
                                    .size(12.0)
                                    .color(theme::DIM),
                            )
                            .wrap(),
                        );
                    });
                    ui.end_row();

                    ui.label(if cfg!(windows) { "Windows" } else { "Window" });
                    ui.vertical(|ui| {
                        ui.checkbox(&mut draft.start_with_windows, if cfg!(windows) { "Start with Windows (in the system tray)" } else { "Start at login (in the system tray)" });
                        ui.checkbox(&mut draft.close_to_tray, "Closing the window keeps it running in the tray");
                        ui.label(RichText::new("Overlays only work while the app runs. Quit it from the tray icon's menu.").size(12.0).color(theme::DIM));
                        if let Some(e) = &self.settings_error {
                            ui.label(RichText::new(e).size(12.0).color(theme::BAD));
                        }
                    });
                    ui.end_row();

                    self.update_settings(ui, &mut draft);

                    ui.label("Overlay port");
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut draft.overlay_port).range(1024..=65535));
                        ui.label(RichText::new("Update the URLs in OBS after changing it").size(12.0).color(theme::DIM));
                    });
                    ui.end_row();

                    ui.label("MCSR Ranked folders");
                    ui.vertical(|ui| {
                        let mut text = draft.ranked_dirs.join("
");
                        if ui.add(egui::TextEdit::multiline(&mut text).hint_text("Found automatically. Add a .minecraft folder here if yours isn't.").desired_rows(2).desired_width(320.0)).changed() {
                            draft.ranked_dirs = text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
                        }
                        let found = crate::overlay::instances::find(&draft.ranked_dirs);
                        let names: Vec<String> = found.iter().map(|d| crate::overlay::instances::name(d)).collect();
                        ui.label(RichText::new(if names.is_empty() { "None found".to_string() } else { format!("Found: {}", names.join(", ")) }).size(12.0).color(theme::DIM));
                    });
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
                    ui.vertical(|ui| {
                        let mine = draft.my_tier;
                        let have = self.compare_season().map(|s| self.baseline.get(s).per_tier).unwrap_or_default();
                        egui::Grid::new("sample-ranks").spacing([12.0, 4.0]).show(ui, |ui| {
                            for (i, t) in Tier::ALL.iter().enumerate() {
                                let is_mine = mine == Some(*t);
                                let name = if is_mine { format!("{} (your rank)", t.name()) } else { t.name().to_string() };
                                ui.label(RichText::new(name).color(theme::tier_colour(*t)));
                                let v = if is_mine { &mut draft.sample_mine } else { &mut draft.sample_ranks[i] };
                                ui.add(egui::DragValue::new(v).range(0..=20000).speed(50).suffix(" matches"));
                                ui.label(RichText::new(format!("{} collected", have[i])).size(12.0).color(theme::DIM));
                                ui.end_row();
                            }
                        });
                    });
                    ui.end_row();
                    ui.label("");
                    ui.vertical(|ui| {
                        ui.set_max_width(380.0);
                        ui.add(
                            egui::Label::new(RichText::new("Collected in the background from spare API requests, only downloading matches for ranks that still need more (up to about 480 per 10 minutes when you're not looking anyone up). Your rank follows your default player.").size(12.0).color(theme::DIM))
                                .wrap(),
                        );
                    });
                    ui.end_row();
                });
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
            if draft.start_with_windows != crate::tray::autostart_on()
                && let Err(e) = crate::tray::set_autostart(draft.start_with_windows)
            {
                draft.start_with_windows = !draft.start_with_windows;
                self.settings_error = Some(format!("Couldn't change starting with Windows: {e}"));
            }
            let reload = draft.include_casual != self.settings.include_casual;
            if draft.overlay_port != self.settings.overlay_port {
                crate::overlay::server::start(self.engine.clone(), draft.overlay_port);
            }
            self.settings = self.settings.with_edits(draft);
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

/// (date, value) points for a graph: kept, and left out by the rules (deaths, outliers).
fn graph_points(ms: &[&MyMatch], uuid: &str, metric: Metric, rules: Rules) -> (Vec<(i64, f64)>, Vec<(i64, f64)>) {
    let mut kept = vec![];
    let mut dropped = vec![];
    for m in ms.iter().rev() {
        let date = m.m.date;
        match metric {
            Metric::Elo => {
                if let Some(c) = m.m.change_for(uuid)
                    && let (Some(e), Some(ch)) = (c.elo, c.change)
                {
                    kept.push((date, (e + ch) as f64));
                }
            }
            Metric::Finish => {
                if let Some(t) = m.m.finish_for(uuid) {
                    let died = m.deaths() > 0;
                    if died && rules.exclude_deaths { &mut dropped } else { &mut kept }.push((date, t as f64));
                }
            }
            Metric::Split(k) => {
                for s in m.mine.iter().filter(|s| s.kind == k && s.finished) {
                    let died = s.deaths > 0;
                    if died && rules.exclude_deaths { &mut dropped } else { &mut kept }.push((date, s.duration() as f64));
                }
            }
        }
    }
    if matches!(metric, Metric::Split(_)) && rules.drop_outliers {
        let times: Vec<u64> = kept.iter().map(|p| p.1 as u64).collect();
        if let Some(cut) = stats::outlier_cut(&times) {
            let (keep, out): (Vec<_>, Vec<_>) = kept.into_iter().partition(|p| p.1 as u64 <= cut);
            kept = keep;
            dropped.extend(out);
        }
    }
    (kept, dropped)
}

/// Average of the last 10 points at each point.
fn rolling(pts: &[(i64, f64)]) -> Vec<(i64, f64)> {
    (0..pts.len())
        .map(|i| {
            let w = &pts[i.saturating_sub(9)..=i];
            (pts[i].0, w.iter().map(|p| p.1).sum::<f64>() / w.len() as f64)
        })
        .collect()
}

/// What a split table compares you with.
struct Target {
    /// "Gold players" or the player's name.
    name: String,
    player: bool,
}

fn split_table(ui: &mut Ui, id: &str, rows: &[Row], h2h: bool, target: &Target) {
    egui::Grid::new(id).striped(true).spacing([20.0, 7.0]).show(ui, |ui| {
        let them_died = format!("{} died in", target.name);
        let deaths_vs = if target.player { format!("Deaths vs {}", target.name) } else { "Deaths vs them".to_string() };
        let mut heads: Vec<&str> = vec!["", "You", &target.name, "Difference"];
        heads.push(if target.player { "Runs (you / them)" } else { "Faster than" });
        if !target.player {
            heads.push("Runs");
        }
        heads.extend([ "You died in", them_died.as_str(), deaths_vs.as_str()]);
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
            if target.player {
                ui.label(format!("{} / {}", c.mine.times.len(), c.others.times.len()))
                    .on_hover_text(format!("Times counted: you {} of {} entries, them {} of {}", c.mine.times.len(), c.mine.entries, c.others.times.len(), c.others.entries));
            } else {
                let p = c.percentile();
                ui.horizontal(|ui| {
                    charts::percentile_bar(ui, p, 90.0).on_hover_text("Share of the comparison group's splits that were slower than your average");
                    ui.label(opt(p, fmt::pct));
                });
                ui.label(c.mine.times.len().to_string()).on_hover_text(format!("{} times counted out of {} entries", c.mine.times.len(), c.mine.entries));
            }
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

fn step_breakdown(ui: &mut Ui, a: &Analysis, pick: &mut SplitKind, target: &Target, missing: usize) {
    heading(ui, "Step breakdown");
    ui.label(
        RichText::new("When each step inside a split usually happens, timed from the start of the split. Where the difference grows is where the time goes.")
            .color(theme::DIM),
    );
    ui.add_space(6.0);
    card(ui, |ui| {
        ui.horizontal(|ui| {
            for k in SplitKind::ALL {
                ui.selectable_value(pick, k, k.name());
            }
        });
        ui.add_space(8.0);
        let t = &a.steps[pick.index()];
        let has_steps = t.rows.iter().any(|r| r.event.is_some());
        if !has_steps {
            let why = if t.mine_runs == 0 && t.others_runs == 0 {
                "No finished splits here yet.".to_string()
            } else {
                format!(
                    "Nothing happens inside the {} split that the API records (it only logs advancements, and none are usually earned here), so it can't be broken down.",
                    pick.name()
                )
            };
            ui.label(RichText::new(why).color(theme::DIM));
            return;
        }
        egui::Grid::new("steps").striped(true).spacing([20.0, 7.0]).show(ui, |ui| {
            let happens = format!("Happens (you / {})", if target.player { "them" } else { "rank" });
            for h in ["Step", "You", target.name.as_str(), "Difference", "Since last step", happens.as_str()] {
                ui.label(RichText::new(h).color(theme::DIM));
            }
            ui.end_row();
            let mut prev = Some(0.0);
            for r in &t.rows {
                let name = match &r.event {
                    Some(e) => crate::splits::step_label(e),
                    None => format!("{} done", pick.name()),
                };
                let usual = r.usual();
                let label = if usual { RichText::new(name).font(theme::bold(14.0)) } else { RichText::new(format!("{name} (sometimes)")).color(theme::DIM) };
                match &r.event {
                    Some(e) if usual => ui.label(label).on_hover_text(e.as_str()),
                    Some(e) => ui.label(label).on_hover_text(format!("{e}
Only happens in some of these splits, so its time isn't chained with the usual steps")),
                    None => ui.label(label).on_hover_text("Median split time"),
                };
                let mine = RichText::new(opt(r.mine, fmt::time_f));
                ui.label(if usual { mine.font(theme::bold(15.0)) } else { mine.color(theme::DIM) });
                ui.label(opt(r.others, fmt::time_f));
                let d = r.diff();
                match d {
                    Some(d) => ui.label(RichText::new(fmt::delta(d)).color(diff_colour(d / 10_000.0, true))),
                    None => ui.label("–"),
                };
                match (d, prev) {
                    (Some(d), Some(p)) if usual => ui
                        .label(RichText::new(fmt::delta(d - p)).color(diff_colour((d - p) / 10_000.0, true)))
                        .on_hover_text("How much the difference grew (or shrank) since the step above: time lost or gained between the two"),
                    _ => ui.label("–"),
                };
                if usual && d.is_some() {
                    prev = d;
                }
                let share = |s: Option<f64>| opt(s, fmt::pct);
                ui.label(format!("{} / {}", share(r.mine_share), share(r.others_share)));
                ui.end_row();
            }
        });
        ui.add_space(6.0);
        let mut notes = vec![format!(
            "Medians from {} of your finished {} splits and {} of {}. A step's time only counts the splits it happened in. \"Since last step\" follows the usual steps (in 60%+ of both sides' splits). Each advancement fires once per seed, so \"First blaze rod\" is the first rod only.",
            t.mine_runs,
            pick.name(),
            t.others_runs,
            if target.player { target.name.clone() } else { "the comparison group's".to_string() },
        )];
        if missing > 0 {
            notes.push(format!("Still adding step times to the comparison data in the background ({missing} matches left); the rank's side fills in as it goes."));
        }
        for n in notes {
            ui.label(RichText::new(n).size(12.5).color(theme::DIM));
        }
    });
}

fn explain(ui: &mut Ui, mode: Mode, rules: Rules, vs_player: bool) {
    let mut lines = vec![
        "Times are averages per split. Hover for the median and how many were left out.".to_string(),
    ];
    if !vs_player {
        lines.push("Faster than: share of the comparison group's splits slower than your average (50% = median player).".to_string());
    }
    lines.extend([
        "Died in: share of times the split was entered and had at least one death in it. Death resets (dying on purpose after setting your spawn) never count as deaths.".to_string(),
    ]);
    if rules.exclude_deaths {
        lines.push("Splits with a death are left out of the times (yours and others'), but still counted in the death columns.".into());
    }
    if rules.drop_outliers {
        lines.push("Outliers: splits slower than median + 3.5 × the typical spread (MAD) are left out, so an AFK split doesn't drag your average. Fast splits are never removed.".into());
    }
    if mode == Mode::Private && !vs_player {
        lines.push("Players at your rank are ranked runs: private room data isn't public for everyone, so this compares your private runs with ranked runs under the same rules.".into());
    }
    for l in lines {
        ui.label(RichText::new(l).size(12.5).color(theme::DIM));
    }
}

/// The same rows with or without matches: two players' lists are shown side by side.
fn misc_list(mode: Mode, misc: &stats::Misc, ms: &[&MyMatch]) -> Vec<Stat> {
    let mut items = vec![st("Choke rate", fmt::pct1(misc.choke_rate), Some(misc.choke_rate), -1, "Matches with a real death or a seed reset (death resets don't count)")];
    if mode == Mode::Public {
        items.push(st("Resilience", fmt::pct1(misc.resilience), Some(misc.resilience), 1, "Of matches with a death or reset, how many were still won"));
        items.push(st("Momentum", format!("{:+.3}", misc.momentum), None, 0, "Above 0: wins follow wins and losses follow losses more than chance would say. Below 0: bouncing back."));
        let opp: Vec<i32> = ms.iter().flat_map(|m| m.opps.iter().filter_map(|(u, _)| m.m.change_for(u).and_then(|c| c.elo))).collect();
        let avg = (!opp.is_empty()).then(|| opp.iter().sum::<i32>() / opp.len() as i32);
        items.push(st("Avg opponent Elo", opt(avg, |a| a.to_string()), avg.map(|a| a as f64), 0, ""));
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn misc_rows_without_matches() {
        let rows = misc_list(Mode::Public, &stats::Misc::default(), &[]);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[3].text, "–");
    }
}
