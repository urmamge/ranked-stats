//! OBS overlays: small browser sources served by the app (`server`), filled by a background
//! thread (`engine`) that keeps each overlay's stats for its own time span, follows the live
//! match (with the player's private key) and checks whether MCSR Ranked is open (`instances`).

pub mod engine;
pub mod instances;
pub mod palette;
pub mod server;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layout {
    Pill,
    List,
    Strip,
}

/// Things an overlay can show, in the order the user ticked them.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Item {
    /// The split you're in, ticking.
    Split,
    /// Your average (or whatever `compare` is) under the split timer.
    AvgUnder,
    /// Match timer.
    Run,
    /// The last finished split against the comparison.
    Last,
    /// Every split, one line each (List only).
    Splits,
    Elo,
    Change,
    WinLoss,
    WinRate,
    Peak,
    Place,
    Streak,
    Pb,
    AvgFinish,
    Played,
}

impl Item {
    pub const LIVE: [Item; 5] = [Item::Split, Item::AvgUnder, Item::Run, Item::Last, Item::Splits];
    pub const STATS: [Item; 10] = [Item::Elo, Item::Change, Item::WinLoss, Item::WinRate, Item::Peak, Item::Place, Item::Streak, Item::Pb, Item::AvgFinish, Item::Played];

    pub fn label(self) -> &'static str {
        match self {
            Item::Split => "Current split timer",
            Item::AvgUnder => "Average under the timer",
            Item::Run => "Run timer",
            Item::Last => "Last split vs average",
            Item::Splits => "All splits",
            Item::Elo => "Elo",
            Item::Change => "Elo gained / lost",
            Item::WinLoss => "Wins / losses",
            Item::WinRate => "Win rate",
            Item::Peak => "Peak Elo",
            Item::Place => "Leaderboard place",
            Item::Streak => "Win streak",
            Item::Pb => "Personal best",
            Item::AvgFinish => "Average finish",
            Item::Played => "Matches played",
        }
    }

    pub fn is_live(self) -> bool {
        Item::LIVE.contains(&self)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Span {
    Season,
    Today,
    /// Since MCSR Ranked was opened.
    Session,
    Week,
    Lifetime,
}

impl Span {
    pub const ALL: [Span; 5] = [Span::Season, Span::Today, Span::Session, Span::Week, Span::Lifetime];
    pub fn label(self) -> &'static str {
        match self {
            Span::Season => "This season",
            Span::Today => "Today",
            Span::Session => "This session",
            Span::Week => "Last 7 days",
            Span::Lifetime => "Lifetime",
        }
    }
    /// Short label for the Elo change ("TODAY +38").
    pub fn short(self) -> &'static str {
        match self {
            Span::Season => "Season",
            Span::Today => "Today",
            Span::Session => "Session",
            Span::Week => "7 days",
            Span::Lifetime => "All time",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Source {
    Ranked,
    Private,
    Both,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Compare {
    Average,
    Median,
    Best,
    /// Players at your rank (the comparison sample).
    Rank,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Idle {
    /// Live parts show averages / PB / last run instead.
    Averages,
    /// Live parts disappear, stats stay.
    HideLive,
    /// The whole overlay disappears.
    Hide,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mix {
    Bold,
    Muted,
    Light,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Colours {
    Default,
    Skin(Mix),
    Custom { bg: [u8; 3], text: [u8; 3], label: [u8; 3] },
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct OverlayConfig {
    /// In the URL (/overlay/<id>), so it never changes.
    pub id: u32,
    pub name: String,
    /// None = the default player.
    pub player: Option<String>,
    pub layout: Layout,
    pub items: Vec<Item>,
    pub span: Span,
    pub source: Source,
    pub compare: Compare,
    pub idle: Idle,
    pub only_ranked: bool,
    pub head: bool,
    pub colours: Colours,
    /// Background opacity, 0-100.
    pub opacity: u8,
    /// 0.8 / 1.0 / 1.3
    pub size: f32,
    /// Font family: one of FONTS, or any font installed on the PC.
    pub font: String,
    /// Text (and skin head) size, 0.7-1.8; the box grows to fit.
    pub font_scale: f32,
    /// Weight of the numbers: 400, 600 or 700.
    pub number_weight: u16,
    /// Labels in capitals (pill).
    pub caps: bool,
    /// The user's own CSS, added after the page's.
    pub css: String,
    /// Peak Elo of this season, or the best of every season.
    pub peak: PeakSpan,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum PeakSpan {
    Season,
    Lifetime,
}

/// Fonts offered in the list: (name, Google Fonts query, or None for one installed on Windows).
pub const FONTS: [(&str, Option<&str>); 9] = [
    ("Inter", Some("Inter:wght@400;600;700")),
    ("Segoe UI", None),
    ("Roboto", Some("Roboto:wght@400;600;700")),
    ("Montserrat", Some("Montserrat:wght@400;600;700")),
    ("Poppins", Some("Poppins:wght@400;600;700")),
    ("Rubik", Some("Rubik:wght@400;600;700")),
    ("JetBrains Mono", Some("JetBrains+Mono:wght@400;600;700")),
    ("Silkscreen", Some("Silkscreen:wght@400;700")),
    ("Press Start 2P", Some("Press+Start+2P")),
];

/// (CSS font-family, Google Fonts query to load it if it's one of theirs).
pub fn font_css(name: &str) -> (String, Option<String>) {
    let clean: String = name.chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).collect();
    let clean = clean.trim();
    let clean = if clean.is_empty() { "Inter" } else { clean };
    let google = FONTS.iter().find(|f| f.0.eq_ignore_ascii_case(clean)).and_then(|f| f.1).map(str::to_string);
    (format!("'{clean}', 'Segoe UI', system-ui, sans-serif"), google)
}

impl Default for OverlayConfig {
    fn default() -> Self {
        OverlayConfig {
            id: 1,
            name: "Overlay 1".into(),
            player: None,
            layout: Layout::Pill,
            items: vec![Item::Split, Item::AvgUnder, Item::Run, Item::Last],
            span: Span::Season,
            source: Source::Ranked,
            compare: Compare::Average,
            idle: Idle::Averages,
            only_ranked: true,
            head: true,
            colours: Colours::Default,
            opacity: 85,
            size: 1.0,
            font: "Inter".into(),
            font_scale: 1.0,
            number_weight: 600,
            caps: true,
            css: String::new(),
            peak: PeakSpan::Season,
        }
    }
}

impl OverlayConfig {
    pub fn has(&self, i: Item) -> bool {
        self.items.contains(&i)
    }
    pub fn toggle(&mut self, i: Item) {
        if let Some(p) = self.items.iter().position(|x| *x == i) {
            self.items.remove(p);
        } else {
            self.items.push(i);
        }
    }
    pub fn has_live(&self) -> bool {
        self.items.iter().any(|i| i.is_live() && *i != Item::AvgUnder)
    }
}
