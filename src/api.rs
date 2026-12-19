//! MCSR Ranked API client. The API allows 500 requests per 10 minutes per IP and says how
//! many are left in a `RateLimit` header; the comparison-data crawler reads that through
//! `budget()` so it never eats into what lookups need.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;

use crate::model::*;

const BASE: &str = "https://api.mcsrranked.com";
pub const UA: &str = concat!("RankedStats/", env!("CARGO_PKG_VERSION"), " (personal stats viewer)");

#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub remaining: u32,
    pub resets_at: Instant,
}

pub struct Api {
    agent: ureq::Agent,
    match_cache: PathBuf,
    budget: Mutex<Option<Budget>>,
}

pub type Res<T> = Result<T, String>;

fn parse_ratelimit(h: &str) -> Option<(u32, u64)> {
    // `"500-in-10min"; r=499; t=600`
    let mut r = None;
    let mut t = None;
    for part in h.split(';') {
        let part = part.trim();
        if let Some(v) = part.strip_prefix("r=") {
            r = v.parse().ok();
        } else if let Some(v) = part.strip_prefix("t=") {
            t = v.parse().ok();
        }
    }
    Some((r?, t?))
}

impl Api {
    pub fn new(cache_dir: PathBuf) -> Api {
        let agent = ureq::Agent::config_builder()
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .user_agent(UA)
            .build()
            .into();
        Api {
            agent,
            match_cache: cache_dir.join("matches"),
            budget: Mutex::new(None),
        }
    }

    /// Requests left before the limit, as of the last response (None until the first one).
    pub fn budget(&self) -> Option<Budget> {
        let b = (*self.budget.lock().unwrap())?;
        if Instant::now() >= b.resets_at {
            return Some(Budget { remaining: 500, resets_at: Instant::now() + Duration::from_secs(600) });
        }
        Some(b)
    }

    fn get_value(&self, url: &str) -> Res<serde_json::Value> {
        self.get_value_key(url, None)
    }

    /// `key`: the player's own private key (sent as `Private-Key`), for their live match.
    fn get_value_key(&self, url: &str, key: Option<&str>) -> Res<serde_json::Value> {
        for attempt in 0..3 {
            let mut req = self.agent.get(url);
            if let Some(k) = key {
                req = req.header("Private-Key", k);
            }
            let mut resp = match req.call() {
                Ok(r) => r,
                Err(e) => {
                    if attempt < 2 {
                        std::thread::sleep(Duration::from_secs(2));
                        continue;
                    }
                    return Err(format!("couldn't reach the MCSR Ranked API ({e})"));
                }
            };
            let rl = resp
                .headers()
                .get("ratelimit")
                .and_then(|v| v.to_str().ok())
                .and_then(parse_ratelimit);
            if let Some((r, t)) = rl {
                *self.budget.lock().unwrap() = Some(Budget {
                    remaining: r,
                    resets_at: Instant::now() + Duration::from_secs(t),
                });
            }
            let status = resp.status().as_u16();
            if status == 429 {
                let wait = rl.map(|(_, t)| t).unwrap_or(60);
                *self.budget.lock().unwrap() = Some(Budget {
                    remaining: 0,
                    resets_at: Instant::now() + Duration::from_secs(wait),
                });
                return Err(format!(
                    "MCSR Ranked's request limit was hit; try again in {} min",
                    wait.div_ceil(60)
                ));
            }
            let body = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
            let v: serde_json::Value = serde_json::from_str(&body)
                .map_err(|_| format!("MCSR Ranked API returned {status}"))?;
            if v["status"] != "success" {
                let msg = error_text(&v["data"]).unwrap_or_else(|| format!("MCSR Ranked API returned {status}"));
                return Err(if msg == "User is not exists." {
                    "No player with that name".into()
                } else {
                    msg
                });
            }
            return Ok(v["data"].clone());
        }
        unreachable!()
    }

    /// Size of a file on GitHub (the shared comparison data), without downloading it.
    /// None when it isn't there or GitHub can't be reached.
    pub fn remote_size(&self, url: &str) -> Option<u64> {
        let resp = self.agent.head(url).call().ok()?;
        if resp.status() != 200 {
            return None;
        }
        resp.headers().get("content-length")?.to_str().ok()?.parse().ok()
    }

    pub fn download(&self, url: &str) -> Option<Vec<u8>> {
        let mut resp = self.agent.get(url).call().ok()?;
        if resp.status() != 200 {
            return None;
        }
        resp.body_mut().with_config().limit(64 << 20).read_to_vec().ok()
    }

    fn get<T: DeserializeOwned>(&self, url: &str) -> Res<T> {
        serde_json::from_value(self.get_value(url)?).map_err(|e| format!("unexpected API data: {e}"))
    }

    pub fn profile(&self, name: &str) -> Res<Profile> {
        // enc() would drop the odd characters and look up somebody else
        if name.is_empty() || enc(name) != name {
            return Err("No player with that name".into());
        }
        self.get(&format!("{BASE}/users/{}", enc(name)))
    }

    /// Final Elo and highest Elo of each season the player played, by season number.
    pub fn season_elos(&self, name: &str) -> Res<(Vec<(u32, i32)>, Vec<(u32, i32)>)> {
        let v = self.get_value(&format!("{BASE}/users/{}/seasons", enc(name)))?;
        let pick = |field: &dyn Fn(&serde_json::Value) -> Option<i64>| {
            let mut out: Vec<(u32, i32)> = v["seasonResults"]
                .as_object()
                .map(|o| o.iter().filter_map(|(k, r)| Some((k.parse().ok()?, field(r)? as i32))).collect())
                .unwrap_or_default();
            out.sort();
            out
        };
        Ok((pick(&|r| r["last"]["eloRate"].as_i64()), pick(&|r| r["highest"].as_i64())))
    }

    /// Newest-first page of a player's matches (all types) in one season (the API only lists
    /// one season at a time; None = current), older than `before` when given.
    pub fn user_matches(&self, name: &str, season: Option<u32>, before: Option<u64>) -> Res<Vec<Match>> {
        let mut url = format!("{BASE}/users/{}/matches?count=100&excludedecay=true", enc(name));
        if let Some(s) = season {
            url.push_str(&format!("&season={s}"));
        }
        if let Some(b) = before {
            url.push_str(&format!("&before={b}"));
        }
        self.get(&url)
    }

    /// Newest-first page of everyone's ranked matches in a season.
    pub fn ranked_matches(&self, season: u32, before: Option<u64>) -> Res<Vec<Match>> {
        let mut url = format!("{BASE}/matches?count=100&type={RANKED}&season={season}&excludedecay=true");
        if let Some(b) = before {
            url.push_str(&format!("&before={b}"));
        }
        self.get(&url)
    }

    pub fn cached_match_exists(&self, id: u64) -> bool {
        self.match_cache.join(format!("{id}.json")).exists()
    }

    pub fn cached_match(&self, id: u64) -> Option<Match> {
        let text = std::fs::read_to_string(self.match_cache.join(format!("{id}.json"))).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Full match with timelines. Finished matches never change, so they're kept on disk.
    pub fn match_detail(&self, id: u64) -> Res<Match> {
        if let Some(m) = self.cached_match(id) {
            return Ok(m);
        }
        let value = self.get_value(&format!("{BASE}/matches/{id}"))?;
        let m: Match = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&self.match_cache).ok();
        std::fs::write(
            self.match_cache.join(format!("{id}.json")),
            serde_json::to_vec(&value).unwrap_or_default(),
        )
        .ok();
        Ok(m)
    }

    /// Full match without touching the disk cache (comparison data keeps its own compact copy).
    pub fn match_detail_uncached(&self, id: u64) -> Res<Match> {
        self.get(&format!("{BASE}/matches/{id}"))
    }

    pub fn leaderboard(&self, season: Option<u32>) -> Res<Leaderboard> {
        let q = season.map(|s| format!("?season={s}")).unwrap_or_default();
        self.get(&format!("{BASE}/leaderboard{q}"))
    }

    pub fn phase_leaderboard(&self, season: Option<u32>) -> Res<Leaderboard> {
        let q = season.map(|s| format!("?season={s}")).unwrap_or_default();
        self.get(&format!("{BASE}/phase-leaderboard{q}"))
    }

    pub fn record_leaderboard(&self, season: Option<u32>) -> Res<Vec<RecordEntry>> {
        let q = season.map(|s| format!("?season={s}")).unwrap_or_default();
        self.get(&format!("{BASE}/record-leaderboard{q}"))
    }

    pub fn weekly_race(&self, id: Option<u32>) -> Res<WeeklyRace> {
        let p = id.map(|i| format!("/{i}")).unwrap_or_default();
        self.get(&format!("{BASE}/weekly-race{p}"))
    }

    pub fn live(&self) -> Res<Live> {
        self.get(&format!("{BASE}/live"))
    }

    /// The match this player is in right now, using their private key (made in game: Profile ›
    /// Settings › Generate & Copy API Private Key). Not cached by the API, unlike the rest.
    pub fn user_live(&self, name: &str, key: &str) -> Res<Option<UserLive>> {
        let v = self.get_value_key(&format!("{BASE}/users/{}/live", enc(name)), Some(key.trim()))?;
        if v.is_null() {
            return Ok(None);
        }
        serde_json::from_value(v).map(Some).map_err(|e| format!("unexpected API data: {e}"))
    }
}

/// The message in an API error: `{"error": "..."}`, or deeper for a bad header
/// (`{"headers": {"Private-Key": "..."}}`).
fn error_text(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Object(o) => o.values().find_map(error_text),
        _ => None,
    }
}

fn enc(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn error_messages() {
        let t = |s: &str| super::error_text(&serde_json::from_str(s).unwrap());
        assert_eq!(t(r#"{"error":"not found"}"#).unwrap(), "not found");
        assert_eq!(t(r#"{"headers":{"Private-Key":"Private key is incorrect."}}"#).unwrap(), "Private key is incorrect.");
        assert_eq!(t("null"), None);
    }

    #[test]
    fn ratelimit_header() {
        assert_eq!(super::parse_ratelimit(r#""500-in-10min"; r=499; t=600"#), Some((499, 600)));
    }
}
