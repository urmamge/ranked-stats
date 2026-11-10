//! Every player name the app has seen (opponents, comparison matches, leaderboards, live),
//! for the search box's autofill. The API has no search, so this list is what makes typing a
//! few letters enough. Saved to `names.json` every so often.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::model::{Match, Player};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Known {
    pub name: String,
    pub uuid: String,
    #[serde(default)]
    pub elo: Option<i32>,
    /// Last time this player was seen (unix seconds).
    #[serde(default)]
    pub seen: i64,
}

pub struct Names {
    path: PathBuf,
    map: Mutex<HashMap<String, Known>>,
    dirty: AtomicBool,
}

impl Names {
    pub fn load(path: PathBuf) -> Names {
        let map: HashMap<String, Known> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<Vec<Known>>(&t).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|k| (k.name.to_lowercase(), k))
            .collect();
        Names { path, map: Mutex::new(map), dirty: AtomicBool::new(false) }
    }

    pub fn add(&self, name: &str, uuid: &str, elo: Option<i32>, seen: i64) {
        if name.is_empty() || uuid.is_empty() {
            return;
        }
        let mut map = self.map.lock().unwrap();
        // a player who renamed keeps one entry: drop the old name
        if let Some(old) = map.iter().find(|(k, v)| v.uuid == uuid && **k != name.to_lowercase()).map(|(k, _)| k.clone()) {
            let older = map[&old].seen;
            if older > seen {
                return;
            }
            map.remove(&old);
        }
        let e = map.entry(name.to_lowercase()).or_insert_with(|| Known { name: name.to_string(), uuid: uuid.to_string(), elo, seen });
        if seen >= e.seen {
            e.name = name.to_string();
            e.uuid = uuid.to_string();
            if elo.is_some() {
                e.elo = elo;
            }
            e.seen = seen;
        }
        self.dirty.store(true, Ordering::Relaxed);
    }

    pub fn add_player(&self, p: &Player, seen: i64) {
        self.add(&p.nickname, &p.uuid, p.elo, seen);
    }

    pub fn add_matches<'a>(&self, ms: impl IntoIterator<Item = &'a Match>) {
        for m in ms {
            for p in &m.players {
                self.add_player(p, m.date);
            }
        }
    }

    pub fn get(&self, name: &str) -> Option<Known> {
        self.map.lock().unwrap().get(&name.to_lowercase()).cloned()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.map.lock().unwrap().len()
    }

    /// Best matches for what's typed: exact, then names starting with it, then names
    /// containing it; within each, higher Elo first (more likely the one you mean).
    pub fn search(&self, typed: &str, limit: usize) -> Vec<Known> {
        let q = typed.trim().to_lowercase();
        if q.is_empty() {
            return vec![];
        }
        let map = self.map.lock().unwrap();
        let mut hits: Vec<(u8, &Known)> = map
            .iter()
            .filter_map(|(k, v)| {
                let rank = if *k == q {
                    0
                } else if k.starts_with(&q) {
                    1
                } else if k.contains(&q) {
                    2
                } else {
                    return None;
                };
                Some((rank, v))
            })
            .collect();
        hits.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.elo.unwrap_or(0).cmp(&a.1.elo.unwrap_or(0))).then(a.1.name.cmp(&b.1.name)));
        hits.into_iter().take(limit).map(|(_, k)| k.clone()).collect()
    }

    pub fn save_if_dirty(&self) {
        if !self.dirty.swap(false, Ordering::Relaxed) {
            return;
        }
        let list: Vec<Known> = self.map.lock().unwrap().values().cloned().collect();
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        if let Ok(t) = serde_json::to_string(&list) {
            let tmp = self.path.with_extension("tmp");
            if std::fs::write(&tmp, t).is_ok() {
                let _ = std::fs::rename(&tmp, &self.path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_orders_exact_prefix_contains() {
        let n = Names::load(PathBuf::from("does-not-exist.json"));
        n.add("anjou", "u1", Some(900), 1);
        n.add("anjouu", "u2", Some(1700), 1);
        n.add("xanjoux", "u3", Some(2000), 1);
        n.add("someone", "u4", Some(1500), 1);
        let names: Vec<String> = n.search("anjou", 10).into_iter().map(|k| k.name).collect();
        assert_eq!(names, vec!["anjou", "anjouu", "xanjoux"]);
        let names: Vec<String> = n.search("ANJ", 10).into_iter().map(|k| k.name).collect();
        assert_eq!(names, vec!["anjouu", "anjou", "xanjoux"]);
    }

    #[test]
    fn rename_keeps_one_entry() {
        let n = Names::load(PathBuf::from("does-not-exist.json"));
        n.add("oldname", "u1", Some(900), 1);
        n.add("newname", "u1", Some(950), 2);
        assert!(n.get("oldname").is_none());
        assert_eq!(n.get("newname").unwrap().elo, Some(950));
        assert_eq!(n.len(), 1);
    }
}
