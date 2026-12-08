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
pub struct Favourite {
    pub name: String,
    pub uuid: String,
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
    /// Comparison matches to collect for your own rank.
    pub sample_mine: usize,
    /// Comparison matches to collect for each rank, Coal..Netherite (your own rank uses
    /// `sample_mine` instead).
    pub sample_ranks: [usize; 6],
    /// Your rank (from the default player's Elo), remembered for the collector.
    pub my_tier: Option<Tier>,
    pub favourites: Vec<Favourite>,
    /// Last known (current season, when it started: the previous season's end), for when the API
    /// can't be reached.
    pub season_started: Option<(u32, i64)>,
    /// What the Export page includes (remembered between exports).
    pub export: crate::export::ExportOptions,
    /// OBS overlays (STREAM in the sidebar).
    pub overlays: Vec<crate::overlay::OverlayConfig>,
    /// The player's own MCSR Ranked private key, for their live match (kept only in this file).
    pub private_key: String,
    /// Port of the overlay web server (http://localhost:<port>/overlay/<id>).
    pub overlay_port: u16,
    /// Extra Minecraft folders to watch for MCSR Ranked besides the ones found automatically.
    pub ranked_dirs: Vec<String>,
    /// Open (in the tray) when Windows starts.
    pub start_with_windows: bool,
    /// Closing the window keeps the app running in the tray (so overlays keep working).
    pub close_to_tray: bool,
    /// Look for a new version on launch and once a day.
    pub update_check: bool,
    /// Download updates straight away and put them in the next time the app starts, instead
    /// of asking first.
    pub update_on_start: bool,
    /// A version the player said to skip.
    pub update_skip: String,
    /// "Later": no update banner until then (unix seconds).
    pub update_snooze: i64,
    /// Recaps watched, as "<player>:<year>:<public|private>".
    pub recap_seen: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            default_player: String::new(),
            period: Period::Days(30),
            include_casual: false,
            public_rules: Rules { exclude_deaths: false, drop_outliers: false },
            private_rules: Rules { exclude_deaths: true, drop_outliers: true },
            compare_tier: TierChoice::Auto,
            compare_season: None,
            sample_mine: 3000,
            sample_ranks: [750, 1000, 1000, 1000, 1500, 1500],
            my_tier: None,
            favourites: vec![],
            season_started: None,
            export: crate::export::ExportOptions::default(),
            overlays: vec![],
            private_key: String::new(),
            overlay_port: 47923,
            ranked_dirs: vec![],
            start_with_windows: false,
            close_to_tray: true,
            update_check: true,
            update_on_start: false,
            update_skip: String::new(),
            update_snooze: 0,
            recap_seen: vec![],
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
