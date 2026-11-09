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

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Shown when the app opens.
    pub default_player: String,
    /// Matches analysed per tab (newest first).
    pub match_count: usize,
    /// Count casual matches as public too (Ranked Cards only uses ranked).
    pub include_casual: bool,
    pub public_rules: Rules,
    pub private_rules: Rules,
    pub compare_tier: TierChoice,
    /// None = the current season once it's 3 weeks old, the last one before that.
    pub compare_season: Option<u32>,
    /// Ranked matches to collect for comparison data.
    pub baseline_target: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            default_player: "lady_slayer".into(),
            match_count: 300,
            include_casual: false,
            public_rules: Rules { exclude_deaths: false, drop_outliers: false },
            private_rules: Rules { exclude_deaths: true, drop_outliers: true },
            compare_tier: TierChoice::Auto,
            compare_season: None,
            baseline_target: 3000,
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
        let dir = data_dir();
        std::fs::create_dir_all(&dir).ok();
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(dir.join("settings.json"), text);
        }
    }
}
