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
//!
//! A fresh install starts from a shared copy on GitHub (a `comparison-data` release, uploaded
//! with `scripts/upload-comparison-data.sh`), so it doesn't spend hours collecting matches
//! someone else already has.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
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

const SHARED_URL: &str = "https://github.com/urmamge/ranked-stats/releases/download/comparison-data";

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

impl SeasonData {
    /// Adds a match, or swaps in a re-download that has steps for one saved without them.
    fn insert(&mut self, id: u64, runs: Vec<Run>) {
        let has_steps = runs.iter().all(|r| r.steps.is_some());
        if self.seen.insert(id) {
            self.matches += 1;
            for (i, has) in tiers_of_runs(&runs).into_iter().enumerate() {
                self.per_tier[i] += has as usize;
            }
            self.pos.insert(id, (self.runs.len(), runs.len()));
            if !has_steps {
                self.no_steps.push(id);
            }
            self.runs.extend(runs);
        } else if has_steps
            && let Some(&(start, n)) = self.pos.get(&id)
            && self.runs[start..start + n].iter().any(|r| r.steps.is_none())
        {
            if n == runs.len() {
                self.runs.splice(start..start + n, runs);
            } else {
                // can't happen (same match), but never shift the other matches' positions
                for r in &mut self.runs[start..start + n] {
                    r.steps = Some(Vec::new());
                }
            }
            self.no_steps.retain(|&x| x != id);
        }
    }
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
    /// Where each match's runs are in `runs` (start, count), to swap in a re-download.
    pos: HashMap<u64, (usize, usize)>,
    /// Matches saved before steps were recorded, in the order they were collected.
    pub no_steps: Vec<u64>,
    cursor: Option<u64>,
    /// 0 = first walk through the season, 1 = the gap-filling pass.
    pass: u8,
    pub done: bool,
    /// Size of the shared copy merged last time, so it's only downloaded again when it changes.
    shared: Option<u64>,
}

#[derive(Serialize, Deserialize, Default)]
struct State {
    cursor: Option<u64>,
    done: bool,
    #[serde(default)]
    pass: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shared: Option<u64>,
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
                if let Ok(l) = serde_json::from_str::<Line>(line) {
                    d.insert(l.id, l.runs);
                }
            }
        }
        if let Ok(text) = std::fs::read_to_string(self.state_file(season))
            && let Ok(s) = serde_json::from_str::<State>(&text)
        {
            d.cursor = s.cursor;
            d.done = s.done;
            d.pass = s.pass;
            d.shared = s.shared;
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
        make_mut(cur).insert(id, runs);
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    fn save_state(&self, season: u32, cursor: Option<u64>, pass: u8, done: bool) {
        let shared = {
            let mut seasons = self.seasons.lock().unwrap();
            let cur = seasons.entry(season).or_default();
            let d = make_mut(cur);
            d.cursor = cursor;
            d.pass = pass;
            d.done = done;
            d.shared
        };
        std::fs::create_dir_all(&self.dir).ok();
        let state = State { cursor, done, pass, shared };
        let _ = std::fs::write(self.state_file(season), serde_json::to_vec(&state).unwrap());
    }

    /// Merges in the shared copy of this season's sample from GitHub: matches this one doesn't
    /// have, and step times for ones saved without them. Checked once per start.
    fn merge_shared(&self, api: &Api, season: u32) {
        // RS_SHARED_URL: somewhere else to get it from (a fork, or a local server to test with)
        let base = std::env::var("RS_SHARED_URL").unwrap_or_else(|_| SHARED_URL.into());
        let url = format!("{base}/s{season}.v2.jsonl.gz");
        let Some(size) = api.remote_size(&url) else { return };
        if self.get(season).shared == Some(size) {
            return;
        }
        self.set_status(format!("Downloading comparison data (S{season})"));
        let mut text = String::new();
        let Some(gz) = api.download(&url) else { return };
        // a whole season's sample is about 20 MB unzipped
        if flate2::read::GzDecoder::new(&gz[..]).take(512 << 20).read_to_string(&mut text).is_err() {
            return;
        }
        let d = self.get(season);
        let no_steps: HashSet<u64> = d.no_steps.iter().copied().collect();
        let mut out = String::new();
        let mut new = Vec::new();
        for line in text.lines() {
            let Ok(l) = serde_json::from_str::<Line>(line) else { continue };
            let adds_steps = no_steps.contains(&l.id) && l.runs.iter().all(|r| r.steps.is_some());
            if !d.seen.contains(&l.id) || adds_steps {
                out.push_str(line);
                out.push('\n');
                new.push(l);
            }
        }
        drop(d);
        if !new.is_empty() {
            std::fs::create_dir_all(&self.dir).ok();
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.file(season)) {
                let _ = f.write_all(out.as_bytes());
            }
        }
        let (cursor, pass, done) = {
            let mut seasons = self.seasons.lock().unwrap();
            let d = make_mut(seasons.entry(season).or_default());
            let oldest = new.iter().map(|l| l.id).min();
            for l in new {
                d.insert(l.id, l.runs);
            }
            // a fresh install carries on from where the shared copy got to, instead of
            // listing the whole season again to reach it (pass 1 picks up anything newer)
            if d.cursor.is_none() && d.pass == 0 {
                d.cursor = oldest;
            }
            d.shared = Some(size);
            (d.cursor, d.pass, d.done)
        };
        self.save_state(season, cursor, pass, done);
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    /// Once the sample is big enough: re-download one match saved before steps were recorded.
    /// Returns false when there's nothing to do.
    fn backfill_one(&self, api: &Api, season: u32, d: &SeasonData, failed: &mut HashMap<u64, u8>) -> bool {
        let Some(&id) = d.no_steps.iter().find(|id| failed.get(id).is_none_or(|&n| n < 3)) else {
            return false;
        };
        if self.busy.load(Ordering::Relaxed) > 0 {
            std::thread::sleep(Duration::from_millis(500));
            return true;
        }
        let left = d.no_steps.len();
        if let Some(b) = api.budget()
            && too_low(&b)
        {
            let secs = b.resets_at.saturating_duration_since(std::time::Instant::now()).as_secs();
            self.set_status(format!(
                "Comparison data (S{season}): adding step times, {left} matches left, paused {}:{:02} for the API limit",
                secs / 60,
                secs % 60
            ));
            std::thread::sleep(Duration::from_secs(5));
            return true;
        }
        if left.is_multiple_of(10) {
            self.set_status(format!("Comparison data (S{season}): adding step times, {left} matches left"));
        }
        match api.match_detail_uncached(id) {
            Ok(m) => {
                let runs: Vec<Run> = if m.timelines.is_empty() {
                    // nothing to read steps from: keep the saved runs, marked as done
                    let (start, n) = d.pos[&id];
                    d.runs[start..start + n].iter().cloned().map(|mut r| {
                        r.steps = Some(Vec::new());
                        r
                    }).collect()
                } else {
                    m.players.iter().map(|p| Run::from_match(&m, &p.uuid)).collect()
                };
                self.add(season, id, runs);
            }
            Err(_) => {
                *failed.entry(id).or_default() += 1;
                std::thread::sleep(Duration::from_secs(3));
            }
        }
        std::thread::sleep(Duration::from_millis(120));
        true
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
        // matches whose re-download failed this session (tried 3 times)
        let mut failed: HashMap<u64, u8> = HashMap::new();
        let mut checked_shared = HashSet::new();
        loop {
            let Some((season, target)) = *self.want.lock().unwrap() else {
                std::thread::sleep(Duration::from_secs(1));
                continue;
            };
            if checked_shared.insert(season) {
                self.merge_shared(&api, season);
            }
            let d = self.get(season);
            let needs = |d: &SeasonData| -> [bool; 6] { std::array::from_fn(|i| d.per_tier[i] < target[i]) };
            if d.done || !needs(&d).iter().any(|n| *n) {
                if !self.backfill_one(&api, season, &d, &mut failed) {
                    self.set_status(String::new());
                    wake();
                    std::thread::sleep(Duration::from_secs(5));
                } else {
                    wake();
                }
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
            pos: old.pos.clone(),
            no_steps: old.no_steps.clone(),
            cursor: old.cursor,
            pass: old.pass,
            done: old.done,
            shared: old.shared,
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
    fn a_redownload_with_steps_replaces_the_old_runs_in_place() {
        use crate::stats::{Run, Step};
        let run = |e, steps: Option<Vec<Step>>| Run { elo: Some(e), steps, ..Default::default() };
        let mut d = super::SeasonData::default();
        d.insert(1, vec![run(1000, None), run(1100, None)]);
        d.insert(2, vec![run(2000, Some(vec![])), run(2100, Some(vec![]))]);
        assert_eq!(d.no_steps, vec![1]);
        let step = Step { i: 0, v: "story.smelt_iron".into(), t: 25_000 };
        d.insert(1, vec![run(1000, Some(vec![step.clone()])), run(1100, Some(vec![]))]);
        assert!(d.no_steps.is_empty());
        assert_eq!(d.matches, 2);
        assert_eq!(d.runs.len(), 4);
        assert_eq!(d.runs[0].steps.as_deref(), Some(&[step][..]));
        // the other match is untouched, and a repeat download changes nothing
        assert_eq!(d.runs[2].elo, Some(2000));
        d.insert(2, vec![run(9999, Some(vec![])), run(9999, Some(vec![]))]);
        assert_eq!(d.runs[2].elo, Some(2000));
    }

    #[test]
    fn reserve_shrinks_towards_the_reset() {
        assert_eq!(super::reserve(600), 200);
        assert_eq!(super::reserve(300), 100);
        assert_eq!(super::reserve(30), 20);
        assert_eq!(super::reserve(0), 20);
    }
}
