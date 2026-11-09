//! Loads a player's profile and matches on a worker thread.

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use crate::api::{Api, Res};
use crate::baseline::Baseline;
use crate::model::{self, Profile};
use crate::stats::{self, MyMatch};

#[derive(Default)]
pub struct PlayerData {
    pub name: String,
    pub profile: Option<Profile>,
    /// (season, final Elo), oldest first.
    pub season_elos: Vec<(u32, i32)>,
    /// Newest first, public and private together.
    pub matches: Vec<MyMatch>,
    pub progress: Option<String>,
    pub error: Option<String>,
    pub done: bool,
}

pub type Shared<T> = Arc<Mutex<T>>;

/// Matches each tab wants, and a page cap so a huge history can't eat the request budget.
const MAX_PAGES: usize = 40;

pub fn load_player(
    api: Arc<Api>,
    baseline: Arc<Baseline>,
    name: String,
    count: usize,
    include_casual: bool,
    current_season: Option<u32>,
    wake: impl Fn() + Send + 'static,
) -> Shared<PlayerData> {
    let data = Arc::new(Mutex::new(PlayerData { name: name.clone(), ..Default::default() }));
    let out = data.clone();
    baseline.busy.fetch_add(1, Ordering::Relaxed);
    std::thread::spawn(move || {
        let set = |f: &dyn Fn(&mut PlayerData)| {
            f(&mut data.lock().unwrap());
            wake();
        };
        let result: Res<()> = (|| {
            set(&|d| d.progress = Some("Loading profile…".into()));
            let profile = api.profile(&name)?;
            let uuid = profile.uuid.clone();
            set(&|d| d.profile = Some(profile.clone()));
            if let Ok(se) = api.season_elos(&name) {
                set(&|d| d.season_elos = se.clone());
            }

            // Page through the history, season by season (newest first), until both tabs
            // have enough matches.
            let mut summaries = vec![];
            let (mut public, mut private) = (0, 0);
            let mut season: Option<u32> = None;
            let mut before = None;
            let mut pages = 0;
            loop {
                if (public >= count && private >= count) || pages >= MAX_PAGES {
                    break;
                }
                set(&|d| d.progress = Some(format!("Listing matches… {}", public + private)));
                let page = api.user_matches(&name, season, before)?;
                pages += 1;
                let current = season.or_else(|| page.iter().filter_map(|m| m.season).max()).or(current_season);
                if page.is_empty() {
                    // this season is done: go back one
                    match current {
                        Some(s) if s > 1 => {
                            season = Some(s - 1);
                            before = None;
                            continue;
                        }
                        _ => break,
                    }
                }
                season = current;
                before = page.iter().map(|m| m.id).min();
                let full = page.len() >= 100;
                for m in page {
                    if stats::is_public(m.match_type, include_casual) && public < count {
                        public += 1;
                        summaries.push(m);
                    } else if m.match_type == model::PRIVATE && private < count {
                        private += 1;
                        summaries.push(m);
                    }
                }
                if !full {
                    // short page = last of this season
                    match season {
                        Some(s) if s > 1 => {
                            season = Some(s - 1);
                            before = None;
                        }
                        _ => break,
                    }
                }
            }

            // Cached matches first, so whatever is already on disk shows straight away.
            let total = summaries.len();
            let mut seen = HashSet::new();
            let mut loaded = vec![];
            let mut missing = vec![];
            for s in &summaries {
                if !seen.insert(s.id) {
                    continue;
                }
                match api.cached_match(s.id) {
                    Some(m) => loaded.push(MyMatch::new(m, &uuid)),
                    None => missing.push(s.id),
                }
            }
            loaded.sort_by(|a, b| b.m.id.cmp(&a.m.id));
            let first = std::mem::take(&mut loaded);
            let n = first.len();
            {
                let mut d = data.lock().unwrap();
                d.matches = first;
                d.progress = Some(format!("Loading matches… {n}/{total}"));
            }
            wake();
            for (i, id) in missing.iter().enumerate() {
                let m = api.match_detail(*id)?;
                loaded.push(MyMatch::new(m, &uuid));
                if loaded.len() >= 10 || i + 1 == missing.len() {
                    let mut d = data.lock().unwrap();
                    d.matches.append(&mut loaded);
                    d.matches.sort_by(|a, b| b.m.id.cmp(&a.m.id));
                    d.progress = Some(format!("Loading matches… {}/{total}", d.matches.len()));
                    drop(d);
                    wake();
                }
            }
            Ok(())
        })();
        baseline.busy.fetch_sub(1, Ordering::Relaxed);
        set(&|d| {
            d.progress = None;
            d.done = true;
            if let Err(e) = &result {
                d.error = Some(e.clone());
            }
        });
    });
    out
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
