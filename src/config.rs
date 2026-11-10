use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::stats::{Rules, Tier};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum TierChoice {
    /// The viewed player's tier (their latest Elo).
    Auto,
    All,
    Tier(Tier),
}

/// Which matches the player pages use.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Period {
    Lifetime,
    Days(u32),
    Season,
}

impl Period {
    /// Oldest match date included (unix seconds). `season_start` is the current season's start.
    pub fn since(self, season_start: Option<i64>) -> i64 {
        match self {
            Period::Lifetime => 0,
            Period::Days(d) => crate::fmt::now() - d as i64 * 86400,
            // until the season start is known, a season is at most ~3 months
            Period::Season => season_start.unwrap_or_else(|| crate::fmt::now() - 90 * 86400),
        }
    }

    pub fn label(self) -> String {
        match self {
            Period::Lifetime => "Lifetime".into(),
            Period::Days(d) => format!("Last {d} days"),
            Period::Season => "This season".into(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Shown when the app opens.
    pub default_player: String,
    /// Matches the player pages use.
    pub period: Period,
    /// Count casual matches as public too (Ranked Cards only uses ranked).
    pub include_casual: bool,
    pub public_rules: Rules,
    pub private_rules: Rules,
    pub compare_tier: TierChoice,
    /// None = the current season once it's 3 weeks old, the last one before that.
    pub compare_season: Option<u32>,
    /// Ranked matches to collect for comparison data.
    pub baseline_target: usize,
    /// Last known (current season, when it started: the previous season's end), for when the API
    /// can't be reached.
    pub season_started: Option<(u32, i64)>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            default_player: "lady_slayer".into(),
            period: Period::Days(30),
            include_casual: false,
            public_rules: Rules { exclude_deaths: false, drop_outliers: false },
            private_rules: Rules { exclude_deaths: true, drop_outliers: true },
            compare_tier: TierChoice::Auto,
            compare_season: None,
            baseline_target: 3000,
            season_started: None,
        }
    }
}

pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("RS_DATA_DIR") {
        return PathBuf::from(d);
    }
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("ranked-stats")
}

pub fn cache_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("RS_DATA_DIR") {
        return PathBuf::from(d).join("cache");
    }
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("ranked-stats")
}

impl Settings {
    pub fn load() -> Settings {
        std::fs::read_to_string(data_dir().join("settings.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        // a screenshot run with an overridden period must not write it into the real settings
        if cfg!(debug_assertions) && std::env::var_os("RS_PERIOD").is_some() {
            return;
        }
        let dir = data_dir();
        std::fs::create_dir_all(&dir).ok();
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(dir.join("settings.json"), text);
        }
    }
}
