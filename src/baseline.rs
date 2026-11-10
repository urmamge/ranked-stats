//! Comparison data: other players' splits from a sample of ranked matches. Ranked Cards
//! downloads every ranked match of a season; at 500 API requests per 10 minutes that's not an
//! option for a desktop app, so this collects a sample in the background (a few thousand
//! matches, newest first, skipping ahead between pages so it spans more of the season) and
//! keeps it on disk. It only uses requests the API says are spare.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::api::Api;
use crate::stats::Run;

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
/// Match ids to skip after each page of 100, so the sample isn't all from one evening.
const JUMP: u64 = 3000;

#[derive(Default)]
pub struct SeasonData {
    pub runs: Vec<Run>,
    pub matches: usize,
    seen: HashSet<u64>,
    cursor: Option<u64>,
    pub done: bool,
}

#[derive(Serialize, Deserialize, Default)]
struct State {
    cursor: Option<u64>,
    done: bool,
}

#[derive(Serialize, Deserialize)]
struct Line {
    id: u64,
    runs: Vec<Run>,
}

pub struct Baseline {
    dir: PathBuf,
    pub seasons: Mutex<HashMap<u32, Arc<SeasonData>>>,
    /// (season, target number of matches) the crawler works on.
    pub want: Mutex<Option<(u32, usize)>>,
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
                    d.runs.extend(l.runs);
                }
            }
        }
        if let Ok(text) = std::fs::read_to_string(self.state_file(season))
            && let Ok(s) = serde_json::from_str::<State>(&text)
        {
            d.cursor = s.cursor;
            d.done = s.done;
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
            d.runs.extend(runs);
        }
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    fn save_state(&self, season: u32, cursor: Option<u64>, done: bool) {
        {
            let mut seasons = self.seasons.lock().unwrap();
            let cur = seasons.entry(season).or_default();
            let d = make_mut(cur);
            d.cursor = cursor;
            d.done = done;
        }
        std::fs::create_dir_all(&self.dir).ok();
        let _ = std::fs::write(self.state_file(season), serde_json::to_vec(&State { cursor, done }).unwrap());
    }

    fn set_status(&self, s: impl Into<String>) {
        *self.status.lock().unwrap() = s.into();
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    /// Runs forever on its own thread.
    pub fn crawl(self: Arc<Self>, api: Arc<Api>, wake: impl Fn() + Send + 'static) {
        loop {
            let Some((season, target)) = *self.want.lock().unwrap() else {
                std::thread::sleep(Duration::from_secs(1));
                continue;
            };
            let d = self.get(season);
            if d.done || d.matches >= target {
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
                    "Comparison data: {}/{} S{season} matches, paused {}:{:02} for the API limit",
                    d.matches, target, secs / 60, secs % 60
                ));
                wake();
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
            self.set_status(format!("Collecting comparison data: {}/{} S{season} matches", d.matches, target));
            wake();
            let page = match api.ranked_matches(season, d.cursor) {
                Ok(p) => p,
                Err(e) => {
                    self.set_status(format!("Comparison data: {e}"));
                    wake();
                    std::thread::sleep(Duration::from_secs(30));
                    continue;
                }
            };
            if page.is_empty() {
                self.save_state(season, d.cursor, true);
                continue;
            }
            let oldest = page.iter().map(|m| m.id).min().unwrap();
            for summary in page {
                if summary.decayed || summary.players.len() != 2 || self.get(season).seen.contains(&summary.id) {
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
                    self.set_status(format!("Collecting comparison data: {}/{} S{season} matches", d.matches, target));
                    wake();
                }
                if d.matches >= target {
                    break;
                }
                std::thread::sleep(Duration::from_millis(120));
            }
            self.save_state(season, Some(oldest.saturating_sub(JUMP)), false);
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
            seen: old.seen.clone(),
            cursor: old.cursor,
            done: old.done,
        });
    }
    Arc::get_mut(this).unwrap()
}

#[cfg(test)]
mod tests {
    #[test]
    fn reserve_shrinks_towards_the_reset() {
        assert_eq!(super::reserve(600), 200);
        assert_eq!(super::reserve(300), 100);
        assert_eq!(super::reserve(30), 20);
        assert_eq!(super::reserve(0), 20);
    }
}
