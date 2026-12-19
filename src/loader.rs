//! Loads a player's profile and matches on a worker thread.
//!
//! Every player's profile and match list is saved (`players/<name>.json`) next to the match
//! cache, so a player opens instantly from disk, and only matches newer than the saved list
//! are asked for. When the API limit is used up, the saved data is still shown.
//! Downloading more than a few matches waits for the user to confirm (see `Confirm`), and can
//! be cancelled, so a misclick on a top player can't burn the whole request budget.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::api::{Api, Res};
use crate::baseline::Baseline;
use crate::model::{self, Match, Profile};
use crate::stats::MyMatch;

/// Downloads up to this many new matches without asking.
const ASK_ABOVE: usize = 10;
/// Lists up to this many pages without asking.
const ASK_LISTING_ABOVE: usize = 5;
/// Listing pages (100 matches each) per load, so listing a huge history can't run away.
const MAX_PAGES: usize = 80;

#[derive(Clone, Debug)]
pub struct Confirm {
    /// Some = asking before listing the match history: estimated requests for that.
    /// None = asking before downloading `to_download` matches (exact).
    pub listing: Option<usize>,
    /// Matches in the period that aren't saved yet (one request each); an estimate when
    /// `listing` is Some (ranked and casual only: private rooms aren't counted anywhere).
    pub to_download: usize,
    /// Matches in the period already saved.
    pub saved: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Decision {
    /// Download the newest n (all of them when n >= to_download).
    Download(usize),
    Cancel,
}

#[derive(Default)]
pub struct PlayerData {
    pub name: String,
    pub profile: Option<Profile>,
    /// (season, final Elo), oldest first.
    pub season_elos: Vec<(u32, i32)>,
    /// (season, highest Elo that season), oldest first.
    pub season_peaks: Vec<(u32, i32)>,
    /// Newest first, public and private together, within the period.
    pub matches: Vec<MyMatch>,
    pub progress: Option<String>,
    /// Waiting for the API limit to reset, until then.
    pub waiting_until: Option<Instant>,
    pub confirm: Option<Confirm>,
    /// Something to tell the user that isn't an error, e.g. "showing saved data".
    pub notice: Option<String>,
    pub error: Option<String>,
    pub done: bool,
}

#[derive(Default)]
pub struct Control {
    pub cancel: AtomicBool,
    pub decision: Mutex<Option<Decision>>,
}

#[derive(Clone)]
pub struct PlayerHandle {
    pub data: Shared<PlayerData>,
    pub ctl: Arc<Control>,
}

pub type Shared<T> = Arc<Mutex<T>>;

/// What's saved about a player between runs.
#[derive(Serialize, Deserialize, Default)]
struct PlayerCache {
    profile: Option<Profile>,
    season_elos: Vec<(u32, i32)>,
    #[serde(default)]
    season_peaks: Vec<(u32, i32)>,
    /// Match list entries (no timelines), newest first.
    summaries: Vec<Match>,
    /// The list is complete from this unix time up to the newest entry (0 = whole history).
    complete_since: i64,
}

fn cache_path(dir: &std::path::Path, name: &str) -> PathBuf {
    let safe: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    dir.join(format!("{}.json", safe.to_lowercase()))
}

impl PlayerCache {
    fn load(dir: &std::path::Path, name: &str) -> Option<PlayerCache> {
        serde_json::from_str(&std::fs::read_to_string(cache_path(dir, name)).ok()?).ok()
    }
    fn save(&self, dir: &std::path::Path, name: &str) {
        std::fs::create_dir_all(dir).ok();
        if let Ok(t) = serde_json::to_string(self) {
            let _ = std::fs::write(cache_path(dir, name), t);
        }
    }
}

pub struct LoadArgs {
    pub name: String,
    /// Oldest match date wanted (unix seconds; 0 = lifetime).
    pub since: i64,
    pub period: crate::config::Period,
    /// When the current season started (unix seconds), for estimates.
    pub season_start: Option<i64>,
    pub include_casual: bool,
    pub current_season: Option<u32>,
    pub players_dir: PathBuf,
    pub names: Arc<crate::names::Names>,
}

fn wanted_type(t: u8, include_casual: bool) -> bool {
    t == model::RANKED || t == model::PRIVATE || (include_casual && t == model::CASUAL)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum End {
    /// `stop` returned true (the stopping match isn't included).
    Stopped,
    /// Listed the whole history.
    RanOut,
    /// Hit the page cap or was cancelled.
    Cut,
}

/// Walks a player's match list newest first, season by season (the API lists one season per
/// request), from `season`/`before`, until `stop` says so or the history runs out.
fn walk(
    api: &Api,
    name: &str,
    mut season: Option<u32>,
    mut before: Option<u64>,
    current_season: Option<u32>,
    pages: &mut usize,
    ctl: &Control,
    stop: &dyn Fn(&Match) -> bool,
    progress: &dyn Fn(usize),
) -> Res<(Vec<Match>, End)> {
    let mut out = vec![];
    loop {
        if *pages >= MAX_PAGES || ctl.cancel.load(Ordering::Relaxed) {
            return Ok((out, End::Cut));
        }
        progress(out.len());
        let page = api.user_matches(name, season, before)?;
        *pages += 1;
        let this = season.or_else(|| page.iter().filter_map(|m| m.season).max()).or(current_season);
        let full = page.len() >= 100;
        before = page.iter().map(|m| m.id).min();
        for m in page {
            if stop(&m) {
                return Ok((out, End::Stopped));
            }
            out.push(m);
        }
        if !full {
            // last page of this season: go back one
            match this {
                Some(s) if s > 1 => {
                    season = Some(s - 1);
                    before = None;
                }
                _ => return Ok((out, End::RanOut)),
            }
        } else {
            season = this;
        }
    }
}

/// Brings a saved match list up to date and back to `since`: new matches first (until one
/// that's already saved), then older ones if the saved list doesn't reach back that far.
#[allow(clippy::too_many_arguments)]
fn update_list(
    api: &Api,
    cache: &mut PlayerCache,
    name: &str,
    since: i64,
    season_only: Option<u32>,
    current_season: Option<u32>,
    ctl: &Control,
    progress: &dyn Fn(usize),
) -> Res<()> {
    let mut pages = 0;
    let known: HashSet<u64> = cache.summaries.iter().map(|m| m.id).collect();
    // How far back a list is complete after a walk that ended like this.
    let complete = |end: End, listed: &[Match], fallback: i64| match end {
        End::RanOut => 0,
        End::Stopped => fallback,
        End::Cut => listed.iter().map(|m| m.date).min().unwrap_or(i64::MAX),
    };
    // newest first, until a saved match or the start of the period
    let hit_known = std::cell::Cell::new(false);
    let (new, end) = walk(
        api,
        name,
        None,
        None,
        current_season,
        &mut pages,
        ctl,
        &|m| {
            if known.contains(&m.id) {
                hit_known.set(true);
                return true;
            }
            m.date < since || season_only.is_some_and(|s| m.season.is_some_and(|ms| ms < s))
        },
        progress,
    )?;
    if !hit_known.get() {
        // didn't join up with the saved list, so only the new part is known complete
        cache.complete_since = complete(end, &new, since);
    }
    let mut summaries = new;
    summaries.extend(std::mem::take(&mut cache.summaries));
    // older than the saved list, if the period reaches further back
    if cache.complete_since > since
        && let Some(oldest) = summaries.iter().min_by_key(|m| m.id).cloned()
    {
        let base = summaries.len();
        let (older, end) = walk(
            api,
            name,
            oldest.season,
            Some(oldest.id),
            current_season,
            &mut pages,
            ctl,
            &|m| m.date < since || season_only.is_some_and(|s| m.season.is_some_and(|ms| ms < s)),
            &|n| progress(base + n),
        )?;
        cache.complete_since = complete(end, &older, since).min(cache.complete_since);
        summaries.extend(older);
    }
    summaries.sort_by(|a, b| b.id.cmp(&a.id));
    summaries.dedup_by_key(|m| m.id);
    cache.summaries = summaries;
    Ok(())
}

/// What's saved for a player: profile, match list (newest first, no timelines) and how far
/// back the list is complete (0 = their whole history).
pub fn saved_list(dir: &std::path::Path, name: &str) -> Option<(Profile, Vec<Match>, i64)> {
    let c = PlayerCache::load(dir, name)?;
    Some((c.profile?, c.summaries, c.complete_since))
}

/// Extends a player's saved match list back to `since`: list pages only (100 matches each),
/// no match details.
pub fn list_back_to(api: &Api, dir: &std::path::Path, name: &str, since: i64, current_season: Option<u32>, ctl: &Control, progress: &dyn Fn(usize)) -> Res<()> {
    let mut cache = PlayerCache::load(dir, name).unwrap_or_default();
    if cache.profile.is_none() {
        cache.profile = Some(api.profile(name)?);
    }
    update_list(api, &mut cache, name, since, None, current_season, ctl, progress)?;
    cache.save(dir, name);
    Ok(())
}

pub fn load_player(api: Arc<Api>, baseline: Arc<Baseline>, args: LoadArgs, wake: impl Fn() + Send + 'static) -> PlayerHandle {
    let data = Arc::new(Mutex::new(PlayerData { name: args.name.clone(), ..Default::default() }));
    let ctl = Arc::new(Control::default());
    let handle = PlayerHandle { data: data.clone(), ctl: ctl.clone() };
    std::thread::spawn(move || {
        let set = |f: &dyn Fn(&mut PlayerData)| {
            f(&mut data.lock().unwrap());
            wake();
        };
        let season_only = (args.period == crate::config::Period::Season).then_some(args.current_season).flatten();
        let in_period = |m: &Match| {
            m.date >= args.since
                && season_only.is_none_or(|s| m.season == Some(s))
                && wanted_type(m.match_type, args.include_casual)
        };
        // Waits for the user's answer to a question.
        let ask = |c: Confirm| -> Decision {
            set(&|d| {
                d.progress = None;
                d.confirm = Some(c.clone());
            });
            let decision = loop {
                if let Some(dec) = ctl.decision.lock().unwrap().take() {
                    break dec;
                }
                if ctl.cancel.load(Ordering::Relaxed) {
                    break Decision::Cancel;
                }
                std::thread::sleep(Duration::from_millis(100));
            };
            set(&|d| d.confirm = None);
            decision
        };
        // downloads the user already agreed to before listing
        let mut approved: Option<usize> = None;
        let dir = &args.players_dir;

        // Whatever is saved, straight away.
        let mut cache = PlayerCache::load(dir, &args.name).unwrap_or_default();
        if let Some(p) = &cache.profile {
            let uuid = p.uuid.clone();
            let mut ms: Vec<MyMatch> = cache
                .summaries
                .iter()
                .filter(|m| in_period(m))
                .filter_map(|s| api.cached_match(s.id))
                .map(|m| MyMatch::new(m, &uuid))
                .collect();
            ms.sort_by(|a, b| b.m.id.cmp(&a.m.id));
            let (p, se, sp) = (p.clone(), cache.season_elos.clone(), cache.season_peaks.clone());
            let mut d = data.lock().unwrap();
            d.profile = Some(p);
            d.season_elos = se;
            d.season_peaks = sp;
            d.matches = ms;
            drop(d);
            wake();
        }

        let finish = |error: Option<String>, notice: Option<String>| {
            set(&|d| {
                d.progress = None;
                d.waiting_until = None;
                d.confirm = None;
                d.done = true;
                if let Some(e) = &error {
                    if d.profile.is_some() {
                        d.notice = Some(format!("Showing saved data. {}", crate::fmt::sentence(e)));
                    } else {
                        d.error = Some(crate::fmt::sentence(e));
                    }
                }
                if notice.is_some() {
                    d.notice = notice.clone();
                }
            });
        };

        // Refresh the profile and the match list (cheap: one request per 100 matches).
        baseline.busy.fetch_add(1, Ordering::Relaxed);
        let listed: Res<()> = (|| {
            set(&|d| d.progress = Some("Checking for new matches…".into()));
            let profile = api.profile(&args.name)?;
            cache.profile = Some(profile.clone());
            set(&|d| d.profile = Some(profile.clone()));
            args.names.add(&profile.nickname, &profile.uuid, profile.elo, crate::fmt::now());
            if let Ok((se, sp)) = api.season_elos(&args.name) {
                cache.season_elos = se.clone();
                cache.season_peaks = sp.clone();
                set(&|d| {
                    d.season_elos = se.clone();
                    d.season_peaks = sp.clone();
                });
            }
            // Listing a long history costs one request per 100 matches: ask first when it's a lot.
            {
                let st = &profile.statistics;
                let played = |b: &crate::model::StatBlock| {
                    (b.played.ranked.unwrap_or(0) + if args.include_casual { b.played.casual.unwrap_or(0) } else { 0 }) as usize
                };
                let season_days = args.season_start.map(|s| ((crate::fmt::now() - s) / 86400).max(1) as f64).unwrap_or(60.0);
                let est = match args.period {
                    crate::config::Period::Lifetime => played(&st.total),
                    crate::config::Period::Season => played(&st.season),
                    crate::config::Period::Days(d) => {
                        ((played(&st.season) as f64 * d as f64 / season_days).ceil() as usize).min(played(&st.total).max(played(&st.season)))
                    }
                };
                let listed_already = if cache.complete_since <= args.since && !cache.summaries.is_empty() {
                    cache.summaries.iter().filter(|m| in_period(m)).count()
                } else {
                    0
                };
                let seasons = if args.period == crate::config::Period::Lifetime && cache.complete_since > 0 {
                    args.current_season.unwrap_or(12) as usize
                } else {
                    1
                };
                let pages_est = est.saturating_sub(listed_already).div_ceil(100) + seasons;
                if pages_est > ASK_LISTING_ABOVE {
                    let saved = cache.summaries.iter().filter(|m| in_period(m) && api.cached_match_exists(m.id)).count();
                    let to_download = est.saturating_sub(saved);
                    match ask(Confirm { listing: Some(pages_est), to_download, saved }) {
                        Decision::Cancel => {
                            ctl.cancel.store(true, Ordering::Relaxed);
                            return Ok(());
                        }
                        Decision::Download(_) => approved = Some(to_download),
                    }
                }
            }
            let progress = |n: usize| set(&|d| d.progress = Some(format!("Listing matches… {n}")));
            update_list(&api, &mut cache, &args.name, args.since, season_only, args.current_season, &ctl, &progress)?;
            args.names.add_matches(cache.summaries.iter().take(300));
            cache.save(dir, &args.name);
            if !profile.nickname.eq_ignore_ascii_case(&args.name) {
                cache.save(dir, &profile.nickname);
            }
            Ok(())
        })();
        baseline.busy.fetch_sub(1, Ordering::Relaxed);
        if let Err(e) = listed {
            return finish(Some(e), None);
        }
        if ctl.cancel.load(Ordering::Relaxed) {
            return finish(None, Some("Cancelled. Showing saved matches only.".into()));
        }

        // Matches in the period that aren't saved yet.
        let uuid = cache.profile.as_ref().unwrap().uuid.clone();
        let have: HashSet<u64> = data.lock().unwrap().matches.iter().map(|m| m.m.id).collect();
        let mut missing = vec![];
        let mut newly_cached = vec![];
        for s in cache.summaries.iter().filter(|m| in_period(m)) {
            if have.contains(&s.id) {
                continue;
            }
            match api.cached_match(s.id) {
                Some(m) => newly_cached.push(MyMatch::new(m, &uuid)),
                None => missing.push(s.id),
            }
        }
        {
            let mut d = data.lock().unwrap();
            d.matches.append(&mut newly_cached);
            d.matches.sort_by(|a, b| b.m.id.cmp(&a.m.id));
        }
        if missing.is_empty() {
            return finish(None, None);
        }
        let saved = data.lock().unwrap().matches.len();
        let mut take = missing.len();
        // Ask, unless it's a handful, or about what was agreed to before listing.
        let agreed = approved.is_some_and(|a| missing.len() <= a + a / 10 + 10);
        if missing.len() > ASK_ABOVE && !agreed {
            match ask(Confirm { listing: None, to_download: missing.len(), saved }) {
                Decision::Cancel => {
                    return finish(None, Some(format!("Not downloaded: {} matches. Showing the {saved} saved ones.", missing.len())));
                }
                Decision::Download(n) => take = n.min(missing.len()),
            }
        }

        // Download, newest first, waiting out the API limit when it's hit.
        baseline.busy.fetch_add(1, Ordering::Relaxed);
        let total = take;
        let mut loaded = vec![];
        let mut failed = 0;
        let mut cancelled = false;
        for (i, id) in missing.iter().take(take).enumerate() {
            let mut tries = 0;
            loop {
                if ctl.cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    break;
                }
                if let Some(b) = api.budget()
                    && b.remaining == 0
                {
                    set(&|d| d.waiting_until = Some(b.resets_at));
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
                set(&|d| {
                    d.waiting_until = None;
                    d.progress = Some(format!("Downloading matches… {i}/{total}"));
                });
                match api.match_detail(*id) {
                    Ok(m) => {
                        loaded.push(MyMatch::new(m, &uuid));
                        break;
                    }
                    Err(_) if api.budget().is_some_and(|b| b.remaining == 0) => continue,
                    Err(_) => {
                        tries += 1;
                        if tries >= 2 {
                            failed += 1;
                            break;
                        }
                        std::thread::sleep(Duration::from_secs(2));
                    }
                }
            }
            if cancelled {
                break;
            }
            if loaded.len() >= 10 || i + 1 == total {
                let mut d = data.lock().unwrap();
                d.matches.append(&mut loaded);
                d.matches.sort_by(|a, b| b.m.id.cmp(&a.m.id));
                drop(d);
                wake();
            }
        }
        {
            let mut d = data.lock().unwrap();
            d.matches.append(&mut loaded);
            d.matches.sort_by(|a, b| b.m.id.cmp(&a.m.id));
        }
        baseline.busy.fetch_sub(1, Ordering::Relaxed);
        let left = missing.len() - take;
        let notice = if cancelled {
            Some("Download cancelled. Showing what was downloaded so far.".to_string())
        } else if left > 0 {
            Some(format!("{left} older matches weren't downloaded. Refresh to get them."))
        } else if failed > 0 {
            Some(format!("{failed} matches couldn't be downloaded."))
        } else {
            None
        };
        finish(None, notice);
    });
    handle
}

/// A one-off request on a worker thread.
pub fn fetch<T: Send + 'static>(
    f: impl FnOnce() -> Res<T> + Send + 'static,
    wake: impl Fn() + Send + 'static,
) -> Shared<Option<Res<T>>> {
    let slot = Arc::new(Mutex::new(None));
    let out = slot.clone();
    std::thread::spawn(move || {
        let r = f();
        *slot.lock().unwrap() = Some(r);
        wake();
    });
    out
}

/// A player whose saved data covers a period, so they can be compared with at no cost.
#[derive(Clone, Debug)]
pub struct Saved {
    pub name: String,
    pub uuid: String,
    pub elo: Option<i32>,
    /// Matches in the period (public and private).
    pub matches: usize,
}

/// Players saved far enough back for this period: someone saved for 90 days also counts for
/// 30 days, but not the other way round.
pub fn saved_players(dir: &std::path::Path, since: i64, season_only: Option<u32>, include_casual: bool) -> Vec<Saved> {
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<Saved> = entries
        .flatten()
        .filter_map(|e| {
            let cache: PlayerCache = serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok()?;
            let p = cache.profile?;
            if cache.complete_since > since {
                return None;
            }
            let matches = cache
                .summaries
                .iter()
                .filter(|m| m.date >= since && season_only.is_none_or(|s| m.season == Some(s)) && wanted_type(m.match_type, include_casual))
                .count();
            Some(Saved { name: p.nickname, uuid: p.uuid, elo: p.elo, matches })
        })
        .collect();
    // the same player can be saved under an old and a new name
    out.sort_by(|a, b| a.uuid.cmp(&b.uuid).then(b.matches.cmp(&a.matches)));
    out.dedup_by(|a, b| a.uuid == b.uuid);
    out.sort_by(|a, b| b.elo.unwrap_or(0).cmp(&a.elo.unwrap_or(0)).then(a.name.cmp(&b.name)));
    out
}
