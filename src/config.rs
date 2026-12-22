use std::path::{Path, PathBuf};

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

/// Only lets this user read the file, as the private key is in it. Windows does that for its data
/// folder already.
fn write_private(file: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    // one left by a crash would keep its old permissions
    let _ = std::fs::remove_file(file);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(file)?.write_all(text.as_bytes())
}

impl Settings {
    pub fn load() -> Settings {
        Settings::load_from(&data_dir().join("settings.json"))
    }

    /// A file that can't be read is kept as settings.json.broken, so saving the defaults over
    /// it doesn't lose the overlays and private key in it.
    fn load_from(file: &Path) -> Settings {
        let Ok(text) = std::fs::read_to_string(file) else { return Settings::default() };
        // some editors put a byte order mark at the start
        serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_else(|_| {
            let _ = std::fs::rename(file, file.with_extension("json.broken"));
            Settings::default()
        })
    }

    pub fn save(&self) {
        // a screenshot run with an overridden period must not write it into the real settings
        if cfg!(debug_assertions) && std::env::var_os("RS_PERIOD").is_some() {
            return;
        }
        let dir = data_dir();
        std::fs::create_dir_all(&dir).ok();
        if let Ok(text) = serde_json::to_string_pretty(self) {
            // written next to it first, so a crash can't leave half a file
            let tmp = dir.join("settings.json.tmp");
            if write_private(&tmp, &text).is_ok() {
                let _ = std::fs::rename(&tmp, dir.join("settings.json"));
            }
        }
    }

    /// What the Settings window changed, on top of whatever else changed while it was open
    /// (overlays, favourites, ...).
    pub fn with_edits(&self, draft: Settings) -> Settings {
        Settings {
            default_player: draft.default_player,
            private_key: draft.private_key,
            start_with_windows: draft.start_with_windows,
            close_to_tray: draft.close_to_tray,
            update_check: draft.update_check,
            update_on_start: draft.update_on_start,
            overlay_port: draft.overlay_port,
            ranked_dirs: draft.ranked_dirs,
            include_casual: draft.include_casual,
            public_rules: draft.public_rules,
            private_rules: draft.private_rules,
            compare_tier: draft.compare_tier,
            compare_season: draft.compare_season,
            sample_mine: draft.sample_mine,
            sample_ranks: draft.sample_ranks,
            ..self.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_settings_are_kept() {
        let dir = std::env::temp_dir().join(format!("rs-settings-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        std::fs::write(&file, "{\"private_key\": \"abc").unwrap();
        assert_eq!(Settings::load_from(&file), Settings::default());
        assert_eq!(std::fs::read_to_string(dir.join("settings.json.broken")).unwrap(), "{\"private_key\": \"abc");
        std::fs::write(&file, "\u{feff}{\"default_player\": \"someone\"}").unwrap();
        assert_eq!(Settings::load_from(&file).default_player, "someone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_window_keeps_other_changes() {
        let mut now = Settings::default();
        let mut draft = now.clone();
        draft.default_player = "someone".into();
        now.favourites.push(Favourite { name: "a".into(), uuid: "b".into() });
        now.overlays.push(crate::overlay::OverlayConfig::default());
        let saved = now.with_edits(draft);
        assert_eq!(saved.default_player, "someone");
        assert_eq!((saved.favourites.len(), saved.overlays.len()), (1, 1));
    }

    #[cfg(unix)]
    #[test]
    fn settings_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let file = std::env::temp_dir().join(format!("rs-private-test-{}", std::process::id()));
        std::fs::write(&file, "left by a crash").unwrap();
        write_private(&file, "{}").unwrap();
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}");
        let _ = std::fs::remove_file(&file);
    }
}
