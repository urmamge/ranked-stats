//! Comparison data: other players' splits from a sample of ranked matches. Ranked Cards
//! downloads every ranked match of a season; at 500 API requests per 10 minutes that's not an
//! option for a desktop app, so this collects a sample in the background and keeps it on disk,
//! using only requests the API says are spare.
//!
//! Each rank has its own target (more for your own rank and the top ranks). Match lists
//! (100 per request) already carry both players' Elo, so the crawler only downloads matches
//! for ranks that still need more: a rare rank like Netherite costs list requests, not
//! downloads. It walks the season newest to oldest; if ranks are still short at the start of
//! the season, it makes one more pass from the newest match to fill the gaps left by older
//! versions (which skipped ahead between pages).

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::api::Api;
use crate::stats::{Run, Tier};

/// Requests left for lookups at the start of a 10-minute window. The reserve shrinks as the
/// reset gets closer (it'd be wasted otherwise), down to `MIN_RESERVE` in the last minute.
const RESERVE: u32 = 200;
const MIN_RESERVE: u32 = 20;

pub fn reserve(secs_to_reset: u64) -> u32 {
    let scaled = (RESERVE as u64 * secs_to_reset.min(600) / 600) as u32;
    scaled.max(MIN_RESERVE)
}

fn too_low(b: &crate::api::Budget) -> bool {
    let secs = b.resets_at.saturating_duration_since(std::time::Instant::now()).as_secs();
    b.remaining < reserve(secs)
}
fn tier_index(elo: Option<i32>) -> Option<usize> {
    let e = elo?;
    Some(Tier::ALL.iter().position(|t| *t == Tier::of(e)).unwrap())
}

/// Ranks with a player in this match (a match counts towards each).
fn tiers_of_runs(runs: &[Run]) -> [bool; 6] {
    let mut t = [false; 6];
    for r in runs {
        if let Some(i) = tier_index(r.elo) {
            t[i] = true;
        }
    }
    t
}

#[derive(Default)]
pub struct SeasonData {
    pub runs: Vec<Run>,
    pub matches: usize,
    /// Matches per rank (Coal..Netherite).
    pub per_tier: [usize; 6],
    seen: HashSet<u64>,
    cursor: Option<u64>,
    /// 0 = first walk through the season, 1 = the gap-filling pass.
    pass: u8,
    pub done: bool,
}

#[derive(Serialize, Deserialize, Default)]
struct State {
    cursor: Option<u64>,
    done: bool,
    #[serde(default)]
    pass: u8,
}

#[derive(Serialize, Deserialize)]
struct Line {
    id: u64,
    runs: Vec<Run>,
}

pub struct Baseline {
    dir: PathBuf,
    pub seasons: Mutex<HashMap<u32, Arc<SeasonData>>>,
    /// (season, matches wanted per rank Coal..Netherite) the crawler works on.
    pub want: Mutex<Option<(u32, [usize; 6])>>,
    /// Foreground loads in progress; the crawler waits while this is non-zero.
    pub busy: AtomicUsize,
    pub status: Mutex<String>,
    pub version: AtomicUsize,
}

impl Baseline {
    pub fn new(dir: PathBuf) -> Baseline {
        Baseline {
            dir,
            seasons: Mutex::new(HashMap::new()),
            want: Mutex::new(None),
            busy: AtomicUsize::new(0),
            status: Mutex::new(String::new()),
            version: AtomicUsize::new(0),
        }
    }

    // v2: death resets stored apart from real deaths (v1 files lumped them together).
    fn file(&self, season: u32) -> PathBuf {
        self.dir.join(format!("s{season}.v2.jsonl"))
    }
    fn state_file(&self, season: u32) -> PathBuf {
        self.dir.join(format!("s{season}.v2.state.json"))
    }

    pub fn get(&self, season: u32) -> Arc<SeasonData> {
        if let Some(d) = self.seasons.lock().unwrap().get(&season) {
            return d.clone();
        }
        let d = Arc::new(self.load(season));
        self.seasons.lock().unwrap().insert(season, d.clone());
        d
    }

    fn load(&self, season: u32) -> SeasonData {
        let mut d = SeasonData::default();
        if let Ok(text) = std::fs::read_to_string(self.file(season)) {
            for line in text.lines() {
                if let Ok(l) = serde_json::from_str::<Line>(line)
                    && d.seen.insert(l.id)
                {
                    d.matches += 1;
                    for (i, has) in tiers_of_runs(&l.runs).into_iter().enumerate() {
                        d.per_tier[i] += has as usize;
                    }
                    d.runs.extend(l.runs);
                }
            }
        }
        if let Ok(text) = std::fs::read_to_string(self.state_file(season))
            && let Ok(s) = serde_json::from_str::<State>(&text)
        {
            d.cursor = s.cursor;
            d.done = s.done;
            d.pass = s.pass;
        }
        d
    }

    fn add(&self, season: u32, id: u64, runs: Vec<Run>) {
        let line = serde_json::to_string(&Line { id, runs: runs.clone() }).unwrap();
        std::fs::create_dir_all(&self.dir).ok();
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.file(season)) {
            let _ = writeln!(f, "{line}");
        }
        let mut seasons = self.seasons.lock().unwrap();
        let cur = seasons.entry(season).or_default();
        let d = make_mut(cur);
        if d.seen.insert(id) {
            d.matches += 1;
            for (i, has) in tiers_of_runs(&runs).into_iter().enumerate() {
                d.per_tier[i] += has as usize;
            }
            d.runs.extend(runs);
        }
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    fn save_state(&self, season: u32, cursor: Option<u64>, pass: u8, done: bool) {
        {
            let mut seasons = self.seasons.lock().unwrap();
            let cur = seasons.entry(season).or_default();
            let d = make_mut(cur);
            d.cursor = cursor;
            d.pass = pass;
            d.done = done;
        }
        std::fs::create_dir_all(&self.dir).ok();
        let _ = std::fs::write(self.state_file(season), serde_json::to_vec(&State { cursor, done, pass }).unwrap());
    }

    /// "Netherite 340/1500, Diamond 900/1500" for ranks still short.
    fn short_list(d: &SeasonData, target: &[usize; 6]) -> String {
        let mut short: Vec<String> = (0..6)
            .rev()
            .filter(|&i| d.per_tier[i] < target[i])
            .map(|i| format!("{} {}/{}", Tier::ALL[i].name(), d.per_tier[i], target[i]))
            .collect();
        if short.len() > 3 {
            let n = short.len() - 3;
            short.truncate(3);
            short.push(format!("+{n} more"));
        }
        short.join(", ")
    }

    fn set_status(&self, s: impl Into<String>) {
        *self.status.lock().unwrap() = s.into();
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    /// Runs forever on its own thread.
    pub fn crawl(self: Arc<Self>, api: Arc<Api>, names: Arc<crate::names::Names>, wake: impl Fn() + Send + 'static) {
        loop {
            let Some((season, target)) = *self.want.lock().unwrap() else {
                std::thread::sleep(Duration::from_secs(1));
                continue;
            };
            let d = self.get(season);
            let needs = |d: &SeasonData| -> [bool; 6] { std::array::from_fn(|i| d.per_tier[i] < target[i]) };
            if d.done || !needs(&d).iter().any(|n| *n) {
                self.set_status(String::new());
                wake();
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
            if self.busy.load(Ordering::Relaxed) > 0 {
                std::thread::sleep(Duration::from_millis(500));
                continue;
            }
            if let Some(b) = api.budget()
                && too_low(&b)
            {
                let secs = b.resets_at.saturating_duration_since(std::time::Instant::now()).as_secs();
                self.set_status(format!(
                    "Comparison data (S{season}): {}, paused {}:{:02} for the API limit",
                    Self::short_list(&d, &target),
                    secs / 60,
                    secs % 60
                ));
                wake();
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
            self.set_status(format!("Collecting comparison data (S{season}): {}", Self::short_list(&d, &target)));
            wake();
            let page = match api.ranked_matches(season, d.cursor) {
                Ok(p) => {
                    names.add_matches(&p);
                    p
                }
                Err(e) => {
                    self.set_status(format!("Comparison data: {e}"));
                    wake();
                    std::thread::sleep(Duration::from_secs(30));
                    continue;
                }
            };
            if page.is_empty() {
                // reached the start of the season: one more pass from the newest match fills
                // the gaps older versions left; after that, this season has no more to give
                if d.pass == 0 {
                    self.save_state(season, None, 1, false);
                } else {
                    self.save_state(season, d.cursor, d.pass, true);
                }
                continue;
            }
            let oldest = page.iter().map(|m| m.id).min().unwrap();
            for summary in page {
                if summary.decayed || summary.players.len() != 2 || self.get(season).seen.contains(&summary.id) {
                    continue;
                }
                // only download matches for ranks that still need more
                let want_now = needs(&self.get(season));
                let wanted = summary.players.iter().any(|p| {
                    let elo = summary.change_for(&p.uuid).and_then(|c| c.elo).or(p.elo);
                    tier_index(elo).is_some_and(|i| want_now[i])
                });
                if !wanted {
                    continue;
                }
                // keep the reserve for lookups while working through the page
                loop {
                    let busy = self.busy.load(Ordering::Relaxed) > 0;
                    let low = api.budget().is_some_and(|b| too_low(&b));
                    if !busy && !low {
                        break;
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
                match api.match_detail_uncached(summary.id) {
                    Ok(m) if !m.timelines.is_empty() => {
                        let runs = m.players.iter().map(|p| Run::from_match(&m, &p.uuid)).collect();
                        self.add(season, m.id, runs);
                    }
                    Ok(_) => {}
                    Err(_) => std::thread::sleep(Duration::from_secs(3)),
                }
                let d = self.get(season);
                if d.matches % 10 == 0 {
                    self.set_status(format!("Collecting comparison data (S{season}): {}", Self::short_list(&d, &target)));
                    wake();
                }
                std::thread::sleep(Duration::from_millis(120));
            }
            let d = self.get(season);
            self.save_state(season, Some(oldest), d.pass, false);
        }
    }
}

/// Readers hold an `Arc` snapshot while the crawler swaps in a new one (copy on write).
fn make_mut(this: &mut Arc<SeasonData>) -> &mut SeasonData {
    if Arc::get_mut(this).is_none() {
        let old: &SeasonData = this;
        *this = Arc::new(SeasonData {
            runs: old.runs.clone(),
            matches: old.matches,
            per_tier: old.per_tier,
            seen: old.seen.clone(),
            cursor: old.cursor,
            pass: old.pass,
            done: old.done,
        });
    }
    Arc::get_mut(this).unwrap()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_match_counts_for_each_rank_in_it() {
        use crate::stats::Run;
        let run = |e| Run { elo: Some(e), ..Default::default() };
        assert_eq!(super::tiers_of_runs(&[run(2100), run(1950)]), [false, false, false, false, true, true]);
        assert_eq!(super::tiers_of_runs(&[run(1000), run(1100)]), [false, false, true, false, false, false]);
        let d = super::SeasonData { per_tier: [10, 0, 3000, 900, 1500, 340], ..Default::default() };
        let s = super::Baseline::short_list(&d, &[750, 1000, 3000, 1000, 1500, 1500]);
        assert_eq!(s, "Netherite 340/1500, Emerald 900/1000, Iron 0/1000, +1 more");
    }

    #[test]
    fn reserve_shrinks_towards_the_reset() {
        assert_eq!(super::reserve(600), 200);
        assert_eq!(super::reserve(300), 100);
        assert_eq!(super::reserve(30), 20);
        assert_eq!(super::reserve(0), 20);
    }
}
