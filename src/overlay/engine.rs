//! The overlay engine: a background thread, independent of the window (it keeps going while the
//! app is minimised). Once a second it checks whether MCSR Ranked is open, follows each
//! overlay player's live match, keeps their stats for each overlay's time span loaded, and
//! turns every overlay into a `Payload` the web server hands to OBS and the app previews.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::instances::{self, RankedStatus};
use super::palette::{self, Scheme};
use super::{Compare, Idle, Item, Layout, OverlayConfig, Source, Span};
use crate::api::Api;
use crate::baseline::Baseline;
use crate::config::Period;
use crate::fmt;
use crate::loader::{self, Decision, LoadArgs, PlayerHandle};
use crate::model;
use crate::names::Names;
use crate::splits::{self, SplitKind};
use crate::stats::{self, Cat, MyMatch, Outcome, Rules, Run, Tier};

/// What the engine needs from the app's settings (the app updates it when settings change).
#[derive(Clone, PartialEq, Debug, Default)]
pub struct EngineCfg {
    pub overlays: Vec<OverlayConfig>,
    pub default_player: String,
    pub key: String,
    pub public_rules: Option<Rules>,
    pub private_rules: Option<Rules>,
    pub include_casual: bool,
    /// (current season, when it started)
    pub season: Option<(u32, i64)>,
    pub compare_season: Option<u32>,
    pub ranked_dirs: Vec<String>,
}

/// A timer the page keeps ticking: shows `base + (now - at)` ms.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Tick {
    pub base: u64,
    /// Unix ms when `base` was right.
    pub at: i64,
    /// Turns the "slower" colour past this.
    pub avg: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct CellOut {
    /// Upper case, for the pill.
    pub label: String,
    /// As written, for list lines.
    pub name: String,
    pub short: String,
    pub value: String,
    pub sub: String,
    pub colour: String,
    pub tick: Option<Tick>,
    #[serde(skip)]
    pub is_split: bool,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct RowOut {
    pub name: String,
    pub value: String,
    pub sub: String,
    pub delta: String,
    pub delta_colour: String,
    pub colour: String,
    pub name_colour: String,
    /// Split colour dot ("" = none).
    pub dot: String,
    pub current: bool,
    pub tick: Option<Tick>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Payload {
    pub visible: bool,
    /// Why it's hidden right now (shown in the app, never in OBS).
    pub note: String,
    pub layout: &'static str,
    pub size: f32,
    pub opacity: f32,
    /// "/head/<uuid>.png" or "".
    pub head: String,
    pub uuid: String,
    pub name: String,
    pub span: String,
    pub scheme: Scheme,
    pub cells: Vec<CellOut>,
    pub rows: Vec<RowOut>,
    pub running: bool,
    /// CSS font-family, and the Google Fonts query to load it (if it's one of theirs).
    pub font: String,
    pub google: Option<String>,
    pub font_scale: f32,
    pub weight: u16,
    pub caps: bool,
    pub css: String,
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub ranked: RankedStatus,
    /// None = no key, Some(false) = the API turned it down.
    pub key_ok: Option<bool>,
    pub key_error: Option<String>,
    /// Err = the web server couldn't start.
    pub server: Option<Result<u16, String>>,
    /// Player (lowercase) -> what the live feed is doing.
    pub live: HashMap<String, String>,
}

pub struct Engine {
    pub cfg: Mutex<EngineCfg>,
    pub out: Mutex<HashMap<u32, Payload>>,
    pub status: Mutex<Status>,
    pub heads_dir: PathBuf,
    /// Size each overlay page measured itself at in OBS (px, size setting included).
    pub measured: Mutex<HashMap<u32, (u32, u32)>>,
    /// Ports the web server is listening on.
    pub ports: Mutex<Vec<u16>>,
}

/// One player's live match as far as it's known.
#[derive(Clone, Debug, Default)]
struct LiveState {
    running: bool,
    /// Match time (ms) at `at`.
    time: u64,
    at: i64,
    /// (time, event), this player's.
    events: Vec<(u64, String)>,
    /// Who's in it, to tell one match from the next (public feed).
    who: Vec<String>,
}

struct Load {
    handle: PlayerHandle,
    since: i64,
    at: Instant,
}

/// Numbers an overlay shows, from a player's matches in its span.
#[derive(Clone, Debug, Default)]
struct Base {
    uuid: String,
    name: String,
    elo: Option<i32>,
    tier: Option<Tier>,
    /// Comparison time per split (SplitKind order).
    refs: [Option<u64>; 7],
    avg_finish: Option<u64>,
    pb: Option<u64>,
    last_finish: Option<u64>,
    change: Option<i32>,
    wins: u32,
    losses: u32,
    played: usize,
    peak: Option<i32>,
    peak_life: Option<i32>,
    place: Option<i32>,
    streak: Option<u32>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn mss(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn thousands(n: i32) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

fn signed(n: i32) -> String {
    if n >= 0 { format!("+{}", thousands(n)) } else { format!("−{}", thousands(-n)) }
}

const SPLIT_COLOURS: [&str; 7] = ["#6ebe5a", "#c8463c", "#e6b43c", "#8c3246", "#5aa0dc", "#78c8b4", "#be96e6"];

/// (finished splits: kind, duration), the split you're in (kind, start) from live events.
fn live_splits(events: &[(u64, String)]) -> (Vec<(SplitKind, u64)>, Option<(SplitKind, u64)>) {
    let mut ev: Vec<&(u64, String)> = events.iter().collect();
    ev.sort_by_key(|e| e.0);
    let start = ev.iter().filter(|e| e.1 == splits::RESET_EVENT).map(|e| e.0).max().unwrap_or(0);
    let mut marks = vec![(start, SplitKind::Overworld)];
    for k in SplitKind::ALL.into_iter().skip(1) {
        let s = k.start_event().unwrap();
        if let Some(e) = ev.iter().find(|e| e.1 == s && e.0 > start) {
            marks.push((e.0, k));
        }
    }
    marks.sort_by_key(|m| m.0);
    let done = marks.windows(2).map(|w| (w[0].1, w[1].0 - w[0].0)).collect();
    (done, marks.last().map(|m| (m.1, m.0)))
}

impl Engine {
    pub fn start(api: Arc<Api>, baseline: Arc<Baseline>, names: Arc<Names>, cfg: EngineCfg) -> Arc<Engine> {
        let heads_dir = crate::config::cache_dir().join("heads2");
        let e = Arc::new(Engine { cfg: Mutex::new(cfg), out: Mutex::new(HashMap::new()), status: Mutex::new(Status::default()), heads_dir, measured: Mutex::new(HashMap::new()), ports: Mutex::new(vec![]) });
        let me = e.clone();
        std::thread::spawn(move || me.run(api, baseline, names));
        e
    }

    fn run(self: Arc<Self>, api: Arc<Api>, baseline: Arc<Baseline>, names: Arc<Names>) {
        let app_start = fmt::now();
        let mut session_start = app_start;
        let mut dirs: Vec<PathBuf> = vec![];
        let mut dirs_for: Option<(Vec<String>, Instant)> = None;
        let mut loads: HashMap<(String, Span), Load> = HashMap::new();
        let mut lives: HashMap<String, LiveState> = HashMap::new();
        let mut live_polled: HashMap<String, Instant> = HashMap::new();
        let mut public_polled: Option<Instant> = None;
        let mut bases: HashMap<(String, Span, Source, Compare), (Instant, usize, Base)> = HashMap::new();
        let mut skins: HashMap<String, (Instant, Vec<[u8; 3]>)> = HashMap::new();
        let mut key_for = String::new();
        let mut rank_refs: HashMap<(u32, Option<Tier>, Rules), (Instant, [Option<u64>; 7])> = HashMap::new();
        loop {
            let cfg = self.cfg.lock().unwrap().clone();
            if cfg.overlays.is_empty() {
                self.out.lock().unwrap().clear();
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }

            // Is MCSR Ranked open?
            if dirs_for.as_ref().is_none_or(|(d, t)| *d != cfg.ranked_dirs || t.elapsed() > Duration::from_secs(60)) {
                dirs = instances::find(&cfg.ranked_dirs);
                dirs_for = Some((cfg.ranked_dirs.clone(), Instant::now()));
            }
            let ranked = instances::check(&dirs);
            if let Some(s) = ranked.started {
                session_start = s;
            }
            let ranked_open = ranked.open.is_some();
            self.status.lock().unwrap().ranked = ranked.clone();

            // Keep each (player, span) loaded.
            let player_of = |o: &OverlayConfig| o.player.clone().filter(|p| !p.trim().is_empty()).unwrap_or_else(|| cfg.default_player.clone());
            let season_start = cfg.season.map(|s| s.1);
            for o in &cfg.overlays {
                let name = player_of(o);
                if name.trim().is_empty() {
                    continue;
                }
                let now = fmt::now();
                let (since, period) = match o.span {
                    Span::Season => (season_start.unwrap_or(now - 90 * 86400), Period::Season),
                    Span::Today => (fmt::local_midnight(now), Period::Days(1)),
                    Span::Session => (session_start, Period::Days(((now - session_start) / 86400 + 1) as u32)),
                    // to the hour, so it doesn't reload every second
                    Span::Week => (now - 7 * 86400 - (now % 3600), Period::Days(7)),
                    Span::Lifetime => (0, Period::Lifetime),
                };
                let key = (name.to_lowercase(), o.span);
                let stale = loads.get(&key).is_none_or(|l| l.since != since || l.at.elapsed() > Duration::from_secs(300));
                if stale {
                    let handle = loader::load_player(
                        api.clone(),
                        baseline.clone(),
                        LoadArgs {
                            name: name.clone(),
                            since,
                            period,
                            season_start,
                            include_casual: cfg.include_casual,
                            current_season: cfg.season.map(|s| s.0),
                            players_dir: crate::config::cache_dir().join("players"),
                            names: names.clone(),
                        },
                        || {},
                    );
                    loads.insert(key.clone(), Load { handle, since, at: Instant::now() });
                }
                // nobody's there to answer download questions: list fully (except a whole
                // lifetime) and download the newest 40 matches at most
                if let Some(l) = loads.get(&key) {
                    let c = l.handle.data.lock().unwrap().confirm.clone();
                    if let Some(c) = c {
                        let d = match c.listing {
                            Some(_) if o.span == Span::Lifetime => Decision::Cancel,
                            Some(_) => Decision::Download(40),
                            None => Decision::Download(40),
                        };
                        *l.handle.ctl.decision.lock().unwrap() = Some(d);
                    }
                }
            }

            // Live matches, for players with live parts on an overlay that can show now.
            let key = cfg.key.trim().to_string();
            if key != key_for {
                // a new key gets its own try, whatever happened to the last one
                key_for = key.clone();
                let mut s = self.status.lock().unwrap();
                s.key_ok = None;
                s.key_error = None;
            }
            let budget_low = |min: u32| api.budget().is_some_and(|b| b.remaining < min);
            let mut want_public = false;
            let mut live_msgs: HashMap<String, String> = HashMap::new();
            let mut key_ok = if key.is_empty() { None } else { self.status.lock().unwrap().key_ok.or(Some(true)) };
            let mut key_error = self.status.lock().unwrap().key_error.clone();
            let live_players: Vec<String> = {
                let mut v: Vec<String> = cfg.overlays.iter().filter(|o| o.has_live() && (ranked_open || !o.only_ranked)).map(player_of).filter(|n| !n.trim().is_empty()).collect();
                v.sort_by_key(|n| n.to_lowercase());
                v.dedup_by_key(|n| n.to_lowercase());
                v
            };
            for name in &live_players {
                let lname = name.to_lowercase();
                let uuid = loads
                    .iter()
                    .find(|((n, _), _)| *n == lname)
                    .and_then(|(_, l)| l.handle.data.lock().unwrap().profile.as_ref().map(|p| p.uuid.clone()))
                    .unwrap_or_default();
                let own = !key.is_empty() && lname == cfg.default_player.to_lowercase() && key_ok != Some(false);
                if !own {
                    want_public = true;
                    live_msgs.insert(lname.clone(), "Public live feed (ranked matches you stream, latest event only)".into());
                    continue;
                }
                let gap = if budget_low(15) { Duration::from_secs(30) } else if budget_low(60) { Duration::from_secs(6) } else { Duration::from_secs(2) };
                if live_polled.get(&lname).is_some_and(|t| t.elapsed() < gap) {
                    live_msgs.insert(lname.clone(), "Private key".into());
                    continue;
                }
                live_polled.insert(lname.clone(), Instant::now());
                let was_running = lives.get(&lname).is_some_and(|l| l.running);
                match api.user_live(name, &key) {
                    Ok(Some(ul)) => {
                        key_ok = Some(true);
                        key_error = None;
                        let st = LiveState {
                            running: ul.status == "running",
                            time: ul.time,
                            at: now_ms(),
                            events: ul.timelines.iter().filter(|t| uuid.is_empty() || t.uuid == uuid).map(|t| (t.time, t.kind.clone())).collect(),
                            who: ul.players.iter().map(|p| p.uuid.clone()).collect(),
                        };
                        live_msgs.insert(lname.clone(), format!("Private key · {}", if st.running { "in a match" } else { "between matches" }));
                        lives.insert(lname.clone(), st);
                    }
                    Ok(None) => {
                        key_ok = Some(true);
                        live_msgs.insert(lname.clone(), "Private key · not in a match".into());
                        lives.insert(lname.clone(), LiveState::default());
                    }
                    Err(e) => {
                        let lower = e.to_lowercase();
                        if lower.contains("key") || lower.contains("auth") || lower.contains("401") || lower.contains("403") || lower.contains("permission") {
                            key_ok = Some(false);
                        } else {
                            // e.g. not in a room: the API answers with an error message
                            lives.insert(lname.clone(), LiveState::default());
                        }
                        key_error = Some(e.clone());
                        live_msgs.insert(lname.clone(), format!("Private key · {e}"));
                    }
                }
                let running = lives.get(&lname).is_some_and(|l| l.running);
                if was_running && !running {
                    // a match just ended: refresh this player's stats soon
                    for ((n, _), l) in loads.iter_mut() {
                        if *n == lname {
                            l.at = Instant::now() - Duration::from_secs(285);
                        }
                    }
                }
            }
            if want_public && public_polled.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) && !budget_low(30) {
                public_polled = Some(Instant::now());
                if let Ok(live) = api.live() {
                    for name in &live_players {
                        let lname = name.to_lowercase();
                        if live_msgs.get(&lname).is_some_and(|m| m.starts_with("Private")) {
                            continue;
                        }
                        let uuid = loads
                            .iter()
                            .find(|((n, _), _)| *n == lname)
                            .and_then(|(_, l)| l.handle.data.lock().unwrap().profile.as_ref().map(|p| p.uuid.clone()))
                            .unwrap_or_default();
                        let found = live.matches.iter().find(|m| m.players.iter().any(|p| p.uuid == uuid));
                        let st = lives.entry(lname.clone()).or_default();
                        match found {
                            Some(m) => {
                                let mut who: Vec<String> = m.players.iter().map(|p| p.uuid.clone()).collect();
                                who.sort();
                                if st.who != who {
                                    *st = LiveState { who, ..Default::default() };
                                }
                                st.running = true;
                                st.time = m.current_time;
                                st.at = now_ms();
                                if let Some(t) = m.data.get(&uuid).and_then(|d| d.timeline.clone())
                                    && !st.events.iter().any(|e| e.0 == t.time && e.1 == t.kind)
                                {
                                    st.events.push((t.time, t.kind));
                                }
                            }
                            None => *st = LiveState::default(),
                        }
                    }
                }
            }
            {
                let mut s = self.status.lock().unwrap();
                s.ranked = ranked.clone();
                s.key_ok = key_ok;
                s.key_error = key_error;
                s.live = live_msgs;
            }

            // Each overlay's numbers and payload.
            let mut out = HashMap::new();
            for o in &cfg.overlays {
                let name = player_of(o);
                let lname = name.to_lowercase();
                if lname.trim().is_empty() {
                    let mut p = build(o, &Base::default(), &LiveState::default(), palette::scheme(o.colours, &[]), ranked_open, false);
                    p.note = "No player yet: pick one above, or set a default player in Settings".into();
                    out.insert(o.id, p);
                    continue;
                }
                let Some(load) = loads.get(&(lname.clone(), o.span)) else { continue };
                let rules = if o.source == Source::Private { cfg.private_rules } else { cfg.public_rules }.unwrap_or(Rules { exclude_deaths: false, drop_outliers: false });
                let bkey = (lname.clone(), o.span, o.source, o.compare);
                let n_matches = load.handle.data.lock().unwrap().matches.len();
                let fresh = bases.get(&bkey).is_some_and(|(t, n, _)| t.elapsed() < Duration::from_secs(20) && *n == n_matches);
                if !fresh {
                    let d = load.handle.data.lock().unwrap();
                    let mut b = base_of(&d, o, rules, cfg.include_casual);
                    drop(d);
                    if o.compare == Compare::Rank
                        && let Some(season) = cfg.compare_season
                    {
                        let rk = (season, b.tier, rules);
                        let cached = rank_refs.get(&rk).filter(|(t, _)| t.elapsed() < Duration::from_secs(300)).map(|x| x.1);
                        b.refs = match cached {
                            Some(r) => r,
                            None => {
                                let data = baseline.get(season);
                                let runs: Vec<&Run> = data.runs.iter().filter(|r| b.tier.is_none_or(|t| t.contains(r.elo))).collect();
                                let r = SplitKind::ALL.map(|k| stats::summarise(runs.iter().copied(), &Cat::Split(k), rules).mean().map(|v| v as u64));
                                rank_refs.insert(rk, (Instant::now(), r));
                                r
                            }
                        };
                    }
                    bases.insert(bkey.clone(), (Instant::now(), n_matches, b));
                }
                let b = bases.get(&bkey).map(|x| x.2.clone()).unwrap_or_default();
                let skin = if matches!(o.colours, super::Colours::Skin(_)) && !b.uuid.is_empty() {
                    let fresh = skins.get(&b.uuid).is_some_and(|(t, c)| t.elapsed() < Duration::from_secs(600) && !c.is_empty());
                    if !fresh {
                        let cols = std::fs::read(self.heads_dir.join(format!("{}.png", b.uuid))).map(|png| palette::colours(&png)).unwrap_or_default();
                        skins.insert(b.uuid.clone(), (Instant::now(), cols));
                    }
                    skins.get(&b.uuid).map(|x| x.1.clone()).unwrap_or_default()
                } else {
                    vec![]
                };
                let live = lives.get(&lname).cloned().unwrap_or_default();
                let has_head = o.head && !b.uuid.is_empty() && self.heads_dir.join(format!("{}.png", b.uuid)).exists();
                let mut p = build(o, &b, &live, palette::scheme(o.colours, &skin), ranked_open, has_head);
                if b.uuid.is_empty()
                    && let Some(e) = load.handle.data.lock().unwrap().error.clone()
                {
                    p.note = e;
                }
                out.insert(o.id, p);
            }
            *self.out.lock().unwrap() = out;
            std::thread::sleep(Duration::from_millis(1000));
        }
    }
}

fn source_ok(t: u8, s: Source, include_casual: bool) -> bool {
    match s {
        Source::Ranked => stats::is_public(t, include_casual),
        Source::Private => t == model::PRIVATE,
        Source::Both => stats::is_public(t, include_casual) || t == model::PRIVATE,
    }
}

fn base_of(d: &loader::PlayerData, o: &OverlayConfig, rules: Rules, include_casual: bool) -> Base {
    let Some(p) = &d.profile else { return Base::default() };
    let uuid = p.uuid.as_str();
    let ms: Vec<&MyMatch> = d.matches.iter().filter(|m| source_ok(m.m.match_type, o.source, include_casual)).collect();
    let runs: Vec<&Run> = ms.iter().map(|m| &m.run).collect();
    let refs = SplitKind::ALL.map(|k| {
        let s = stats::summarise(runs.iter().copied(), &Cat::Split(k), rules);
        match o.compare {
            Compare::Average | Compare::Rank => s.mean().map(|v| v as u64),
            Compare::Median => s.median().map(|v| v as u64),
            Compare::Best => s.best(),
        }
    });
    let finishes: Vec<u64> = ms.iter().filter_map(|m| m.m.finish_for(uuid)).collect();
    let avg_finish = (!finishes.is_empty()).then(|| finishes.iter().sum::<u64>() / finishes.len() as u64);
    let mut wins = 0;
    let mut losses = 0;
    let mut change = 0;
    let mut any_change = false;
    let mut peak = p.elo;
    for m in &ms {
        match m.outcome(uuid) {
            Outcome::Win => wins += 1,
            Outcome::Loss => losses += 1,
            _ => {}
        }
        if let Some(c) = m.m.change_for(uuid) {
            if let Some(ch) = c.change {
                change += ch;
                any_change = true;
            }
            if let (Some(e), Some(ch)) = (c.elo, c.change) {
                peak = peak.max(Some(e + ch));
            }
        }
    }
    let ranked_only = o.source == Source::Ranked;
    let (season_b, total_b) = (&p.statistics.season, &p.statistics.total);
    // the profile's own season / lifetime numbers are complete, so use them for ranked
    match (o.span, ranked_only) {
        (Span::Season, true) => {
            wins = season_b.wins.ranked.unwrap_or(wins);
            losses = season_b.loses.ranked.unwrap_or(losses);
        }
        (Span::Lifetime, true) => {
            wins = total_b.wins.ranked.unwrap_or(wins);
            losses = total_b.loses.ranked.unwrap_or(losses);
        }
        _ => {}
    }
    let pb = match (o.span, ranked_only) {
        (Span::Season, true) => season_b.best_time.ranked,
        (Span::Lifetime, true) => total_b.best_time.ranked,
        _ => None,
    }
    .or_else(|| finishes.iter().min().copied());
    // this season's peak (the profile's own, else the highest seen in these matches), and the
    // best of every season's peak
    let peak = p.season_result.highest.or(peak);
    let peak_life = peak.max(d.season_peaks.iter().map(|s| s.1).max()).max(d.season_elos.iter().map(|s| s.1).max());
    Base {
        uuid: p.uuid.clone(),
        name: p.nickname.clone(),
        elo: p.elo,
        tier: p.elo.map(Tier::of),
        refs,
        avg_finish,
        pb,
        last_finish: ms.iter().find_map(|m| m.m.finish_for(uuid)),
        change: (any_change && o.span != Span::Lifetime).then_some(change),
        wins,
        losses,
        played: if (o.span, ranked_only) == (Span::Season, true) { season_b.played.ranked.map(|x| x as usize).unwrap_or(ms.len()) } else { ms.len() },
        peak,
        peak_life,
        place: p.rank,
        streak: season_b.current_ws.ranked,
    }
}

fn build(o: &OverlayConfig, b: &Base, live: &LiveState, sc: Scheme, ranked_open: bool, has_head: bool) -> Payload {
    let mut p = Payload {
        visible: true,
        note: String::new(),
        layout: match o.layout {
            Layout::Pill => "pill",
            Layout::List => "list",
            Layout::Strip => "strip",
        },
        size: o.size,
        opacity: o.opacity as f32 / 100.0,
        head: if has_head { format!("/head/{}.png", b.uuid) } else { String::new() },
        uuid: b.uuid.clone(),
        name: b.name.clone(),
        span: o.span.label().into(),
        scheme: sc.clone(),
        cells: vec![],
        rows: vec![],
        running: live.running,
        font: super::font_css(&o.font).0,
        google: super::font_css(&o.font).1,
        font_scale: o.font_scale.clamp(0.5, 2.5),
        weight: o.number_weight,
        caps: o.caps,
        css: o.css.clone(),
    };
    let word = match o.compare {
        Compare::Average => "avg".to_string(),
        Compare::Median => "median".into(),
        Compare::Best => "best".into(),
        Compare::Rank => b.tier.map(|t| t.name().to_string()).unwrap_or_else(|| "rank".into()),
    };
    let (done, current) = if live.running { live_splits(&live.events) } else { (vec![], None) };
    let tick = |base: u64, avg: Option<u64>| Some(Tick { base, at: live.at, avg });
    let opt_t = |v: Option<u64>| v.map(mss).unwrap_or_else(|| "–".into());
    let colour_vs = |d: i64| if d <= 0 { sc.good.clone() } else { sc.bad.clone() };
    let show_live = live.running || o.idle == Idle::Averages;

    for &it in &o.items {
        let c = |label: &str, short: &str, value: String, sub: String, colour: &str| CellOut {
            label: label.to_uppercase(),
            name: label.into(),
            short: short.into(),
            value,
            sub,
            colour: colour.into(),
            tick: None,
            is_split: it == Item::Split,
        };
        let cell = match it {
            Item::AvgUnder | Item::Splits => continue,
            _ if it.is_live() && !show_live => continue,
            Item::Split => match current {
                Some((k, start)) => {
                    let r = b.refs[k.index()];
                    let sub = if o.has(Item::AvgUnder) { r.map(|r| format!("{word} {}", mss(r))).unwrap_or_default() } else { String::new() };
                    let base = live.time.saturating_sub(start);
                    CellOut { tick: tick(base, r), ..c(k.name(), k.name(), mss(base), sub, &sc.text) }
                }
                None => c("Avg finish", "Avg finish", opt_t(b.avg_finish), String::new(), &sc.text),
            },
            Item::Run => match live.running {
                true => CellOut { tick: tick(live.time, None), ..c("Run", "Run", mss(live.time), String::new(), &sc.text) },
                false => c("PB", "PB", opt_t(b.pb), String::new(), &sc.text),
            },
            Item::Last => match (live.running, done.last()) {
                (true, Some(&(k, d))) => match b.refs[k.index()] {
                    Some(r) => {
                        let diff = d as i64 - r as i64;
                        c(k.name(), k.name(), fmt::delta_ms(diff), format!("vs {word}"), &colour_vs(diff))
                    }
                    None => c(k.name(), k.name(), mss(d), String::new(), &sc.text),
                },
                (true, None) => continue,
                (false, _) => match (b.last_finish, b.avg_finish) {
                    (Some(l), Some(a)) => c("Last run", "Last run", mss(l), format!("{} vs avg", fmt::delta_ms(l as i64 - a as i64)), &sc.text),
                    (Some(l), None) => c("Last run", "Last run", mss(l), String::new(), &sc.text),
                    _ => continue,
                },
            },
            Item::Elo => c("Elo", "Elo", b.elo.map(thousands).unwrap_or_else(|| "–".into()), b.tier.map(|t| t.name().to_string()).unwrap_or_default(), &sc.text),
            Item::Change => match b.change {
                Some(ch) => c(o.span.short(), o.span.short(), signed(ch), String::new(), if ch >= 0 { &sc.good } else { &sc.bad }),
                None => c(o.span.short(), o.span.short(), "–".into(), String::new(), &sc.text),
            },
            Item::WinLoss => c("W / L", "W/L", format!("{} / {}", b.wins, b.losses), String::new(), &sc.text),
            Item::WinRate => {
                let t = b.wins + b.losses;
                c("Win rate", "Win", if t > 0 { format!("{:.0}%", b.wins as f64 * 100.0 / t as f64) } else { "–".into() }, String::new(), &sc.text)
            }
            Item::Peak => {
                let (v, when) = match o.peak {
                    super::PeakSpan::Season => (b.peak, "this season"),
                    super::PeakSpan::Lifetime => (b.peak_life, "all time"),
                };
                c("Peak Elo", "Peak", v.map(thousands).unwrap_or_else(|| "–".into()), when.into(), &sc.text)
            }
            Item::Place => c("Place", "Place", b.place.map(|r| format!("#{}", thousands(r))).unwrap_or_else(|| "–".into()), String::new(), &sc.text),
            Item::Streak => c("Streak", "Streak", b.streak.map(|s| s.to_string()).unwrap_or_else(|| "–".into()), String::new(), &sc.text),
            Item::Pb => c("PB", "PB", opt_t(b.pb), String::new(), &sc.text),
            Item::AvgFinish => c("Avg finish", "Avg", opt_t(b.avg_finish), String::new(), &sc.text),
            Item::Played => c("Matches", "Matches", b.played.to_string(), String::new(), &sc.text),
        };
        p.cells.push(cell);
    }

    // List: the splits first (if ticked), then everything else as lines
    if o.layout == Layout::List {
        if o.has(Item::Splits) && show_live {
            for k in SplitKind::ALL {
                let r = b.refs[k.index()];
                let mut row = RowOut { name: k.name().into(), dot: SPLIT_COLOURS[k.index()].into(), colour: sc.dim.clone(), name_colour: sc.dim.clone(), ..Default::default() };
                if let Some(&(_, d)) = done.iter().find(|x| x.0 == k) {
                    row.value = mss(d);
                    row.colour = sc.text.clone();
                    row.name_colour = sc.text.clone();
                    if let Some(r) = r {
                        let diff = d as i64 - r as i64;
                        row.delta = fmt::delta_ms(diff);
                        row.delta_colour = colour_vs(diff);
                    }
                } else if let Some((ck, start)) = current.filter(|c| c.0 == k) {
                    let base = live.time.saturating_sub(start);
                    row.value = mss(base);
                    row.tick = tick(base, r);
                    row.current = true;
                    row.colour = sc.text.clone();
                    row.name_colour = sc.text.clone();
                    if o.has(Item::AvgUnder) {
                        row.sub = r.map(|r| format!("{word} {}", mss(r))).unwrap_or_default();
                    }
                    let _ = ck;
                } else {
                    row.value = opt_t(r);
                }
                p.rows.push(row);
            }
        }
        for c in p.cells.iter().filter(|c| !(c.is_split && o.has(Item::Splits))) {
            p.rows.push(RowOut { name: c.name.clone(), value: c.value.clone(), sub: c.sub.clone(), colour: c.colour.clone(), name_colour: sc.dim.clone(), tick: c.tick.clone(), ..Default::default() });
        }
    }

    let empty = match o.layout {
        Layout::List => p.rows.is_empty(),
        _ => p.cells.is_empty(),
    };
    if b.uuid.is_empty() {
        // nothing but dashes until there's a player
        p.visible = false;
        p.cells.clear();
        p.rows.clear();
        p.note = "Loading the player…".into();
    } else if o.only_ranked && !ranked_open {
        p.visible = false;
        p.note = "Hidden: MCSR Ranked isn't open".into();
    } else if o.idle == Idle::Hide && !live.running && o.has_live() {
        p.visible = false;
        p.note = "Hidden between matches".into();
    } else if empty {
        p.visible = false;
        p.note = "Nothing to show yet".into();
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_splits_follow_events() {
        let ev = vec![
            (60_000, "story.enter_the_nether".to_string()),
            (90_000, "nether.find_bastion".to_string()),
            (95_000, "projectelo.timeline.death".to_string()),
        ];
        let (done, cur) = live_splits(&ev);
        assert_eq!(done, vec![(SplitKind::Overworld, 60_000), (SplitKind::Nether, 30_000)]);
        assert_eq!(cur, Some((SplitKind::Bastion, 90_000)));
        // a seed reset starts again from the overworld
        let mut ev2 = ev.clone();
        ev2.push((120_000, splits::RESET_EVENT.to_string()));
        assert_eq!(live_splits(&ev2), (vec![], Some((SplitKind::Overworld, 120_000))));
    }

    #[test]
    fn numbers() {
        assert_eq!(thousands(1612), "1,612");
        assert_eq!(thousands(-1234567), "-1,234,567");
        assert_eq!(signed(38), "+38");
        assert_eq!(mss(83_400), "1:23");
    }

    fn base() -> Base {
        Base { uuid: "u".into(), name: "me".into(), elo: Some(1612), tier: Some(Tier::Diamond), refs: [Some(240_000), Some(100_000), Some(125_000), None, None, None, None], avg_finish: Some(751_000), pb: Some(588_000), wins: 7, losses: 3, change: Some(38), ..Default::default() }
    }

    #[test]
    fn split_overlay_while_running() {
        let o = OverlayConfig::default();
        let live = LiveState { running: true, time: 416_000, at: 1, events: vec![(221_000, "story.enter_the_nether".into()), (333_000, "nether.find_bastion".into())], who: vec![] };
        let p = build(&o, &base(), &live, palette::default_scheme(), true, false);
        assert!(p.visible);
        let labels: Vec<&str> = p.cells.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["BASTION", "RUN", "NETHER"]);
        assert_eq!(p.cells[0].value, "1:23");
        assert_eq!(p.cells[0].sub, "avg 2:05");
        assert_eq!(p.cells[2].value, "+0:12");
    }

    #[test]
    fn hidden_when_ranked_is_closed_and_averages_between_matches() {
        let o = OverlayConfig::default();
        let p = build(&o, &base(), &LiveState::default(), palette::default_scheme(), false, false);
        assert!(!p.visible);
        let p = build(&o, &base(), &LiveState::default(), palette::default_scheme(), true, false);
        assert!(p.visible);
        assert_eq!(p.cells[0].label, "AVG FINISH");
        assert_eq!(p.cells[1].label, "PB");
    }

    #[test]
    fn hidden_without_a_player() {
        let o = OverlayConfig { only_ranked: false, ..Default::default() };
        let p = build(&o, &Base::default(), &LiveState::default(), palette::default_scheme(), false, false);
        assert!(!p.visible && p.cells.is_empty());
    }

    #[test]
    fn stats_list() {
        let o = OverlayConfig { layout: Layout::List, items: vec![Item::Elo, Item::Change, Item::WinLoss], only_ranked: false, ..Default::default() };
        let p = build(&o, &base(), &LiveState::default(), palette::default_scheme(), false, false);
        assert!(p.visible);
        let rows: Vec<(&str, &str)> = p.rows.iter().map(|r| (r.name.as_str(), r.value.as_str())).collect();
        assert_eq!(rows, [("Elo", "1,612"), ("Season", "+38"), ("W / L", "7 / 3")]);
    }
}
