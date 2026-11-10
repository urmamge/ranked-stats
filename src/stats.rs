//! Split averages, death rates and comparisons. Both the player's matches and the
//! comparison data go through the same `Rules`, so like is always compared with like.

use serde::{Deserialize, Serialize};

use crate::model::{self, Match};
use crate::splits::{self, Split, SplitKind};

/// One player's splits in one match, in a compact form (the comparison data stores thousands).
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Run {
    #[serde(rename = "e", default, skip_serializing_if = "Option::is_none")]
    pub elo: Option<i32>,
    #[serde(rename = "o", default, skip_serializing_if = "Option::is_none")]
    pub ow: Option<String>,
    #[serde(rename = "b", default, skip_serializing_if = "Option::is_none")]
    pub bastion: Option<String>,
    #[serde(rename = "s")]
    pub splits: Vec<Lite>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Lite {
    pub k: SplitKind,
    /// Duration in ms.
    pub d: u32,
    pub f: bool,
    /// Real deaths.
    pub x: u8,
    pub a: u8,
    /// Death resets (on purpose).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub r: u8,
}

fn is_zero(v: &u8) -> bool {
    *v == 0
}

impl Run {
    pub fn from_match(m: &Match, uuid: &str) -> Run {
        Run::from_splits(m, uuid, &splits::compute_splits(m, uuid))
    }

    pub fn from_splits(m: &Match, uuid: &str, s: &[Split]) -> Run {
        Run {
            elo: m.change_for(uuid).and_then(|c| c.elo),
            ow: m.overworld().map(str::to_string),
            bastion: m.bastion().map(str::to_string),
            splits: s
                .iter()
                .map(|s| Lite {
                    k: s.kind,
                    d: s.duration().min(u32::MAX as u64) as u32,
                    f: s.finished,
                    x: s.deaths.min(255) as u8,
                    a: s.attempt.min(255) as u8,
                    r: s.death_resets.min(255) as u8,
                })
                .collect(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Rules {
    /// Leave out splits with a death in them (the deaths are still counted separately).
    pub exclude_deaths: bool,
    /// Leave out unusually slow splits (AFK, tabbed out): see `outlier_cut`.
    pub drop_outliers: bool,
}

#[derive(Clone, PartialEq, Eq, Debug, Hash)]
pub enum Cat {
    Split(SplitKind),
    FortBlind,
    Ow(String),
    Bastion(String),
}

impl Cat {
    pub fn label(&self) -> String {
        match self {
            Cat::Split(k) => k.name().to_string(),
            Cat::FortBlind => "Fort + Blind".into(),
            Cat::Ow(t) | Cat::Bastion(t) => pretty_type(t),
        }
    }
}

pub const OW_TYPES: [&str; 5] = ["BURIED_TREASURE", "DESERT_TEMPLE", "RUINED_PORTAL", "SHIPWRECK", "VILLAGE"];
pub const BASTION_TYPES: [&str; 4] = ["BRIDGE", "HOUSING", "STABLES", "TREASURE"];

pub fn pretty_type(t: &str) -> String {
    t.split('_')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Clone, Debug, Default)]
pub struct Summary {
    /// Split times that count (after the rules).
    pub times: Vec<u64>,
    /// Times this split was started.
    pub entries: u32,
    /// Of those, how many had at least one death.
    pub died_in: u32,
    pub deaths: u32,
    pub left_out_deaths: u32,
    pub left_out_outliers: u32,
    /// Slowest time kept by the outlier filter, if it ran.
    pub cut: Option<u64>,
}

impl Summary {
    pub fn mean(&self) -> Option<f64> {
        if self.times.is_empty() {
            return None;
        }
        Some(self.times.iter().sum::<u64>() as f64 / self.times.len() as f64)
    }
    pub fn median(&self) -> Option<f64> {
        median(&self.times)
    }
    pub fn best(&self) -> Option<u64> {
        self.times.iter().copied().min()
    }
    /// Share of entries into this split that had a death.
    pub fn death_rate(&self) -> Option<f64> {
        (self.entries > 0).then(|| self.died_in as f64 / self.entries as f64)
    }
}

pub fn median(xs: &[u64]) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    let mut v = xs.to_vec();
    v.sort_unstable();
    let n = v.len();
    Some(if n % 2 == 1 { v[n / 2] as f64 } else { (v[n / 2 - 1] + v[n / 2]) as f64 / 2.0 })
}

/// Slowest split time that still counts. Uses the median and the median absolute deviation
/// (MAD) instead of mean and standard deviation, because one 20-minute AFK split drags a mean
/// and a standard deviation a long way but barely moves a median. Only the slow side is cut:
/// a very fast split is a good split, not an accident. Needs 6+ times to say anything.
pub fn outlier_cut(times: &[u64]) -> Option<u64> {
    if times.len() < 6 {
        return None;
    }
    let m = median(times)?;
    let dev: Vec<u64> = times.iter().map(|&t| (t as f64 - m).abs() as u64).collect();
    let mad = median(&dev)?.max(1000.0); // at least 1 s, or near-identical times cut everything
    Some((m + 3.5 * 1.4826 * mad) as u64)
}

fn matching<'a>(run: &'a Run, cat: &Cat) -> Vec<(u64, u8, bool)> {
    match cat {
        Cat::Split(k) => run.splits.iter().filter(|s| s.k == *k).map(|s| (s.d as u64, s.x, s.f)).collect(),
        Cat::Ow(t) if run.ow.as_deref() == Some(t) => run
            .splits
            .iter()
            .filter(|s| s.k == SplitKind::Overworld)
            .map(|s| (s.d as u64, s.x, s.f))
            .collect(),
        Cat::Bastion(t) if run.bastion.as_deref() == Some(t) => run
            .splits
            .iter()
            .filter(|s| s.k == SplitKind::Bastion)
            .map(|s| (s.d as u64, s.x, s.f))
            .collect(),
        Cat::FortBlind => run
            .splits
            .windows(2)
            .filter(|w| w[0].k == SplitKind::Fortress && w[1].k == SplitKind::Blind && w[0].a == w[1].a)
            .map(|w| ((w[0].d + w[1].d) as u64, w[0].x + w[1].x, w[0].f && w[1].f))
            .collect(),
        _ => vec![],
    }
}

pub fn summarise<'a>(runs: impl IntoIterator<Item = &'a Run>, cat: &Cat, rules: Rules) -> Summary {
    let mut s = Summary::default();
    for run in runs {
        for (d, x, f) in matching(run, cat) {
            s.entries += 1;
            s.deaths += x as u32;
            if x > 0 {
                s.died_in += 1;
            }
            if !f {
                continue;
            }
            if x > 0 && rules.exclude_deaths {
                s.left_out_deaths += 1;
                continue;
            }
            s.times.push(d);
        }
    }
    if rules.drop_outliers
        && let Some(cut) = outlier_cut(&s.times)
    {
        let before = s.times.len();
        s.times.retain(|&t| t <= cut);
        s.left_out_outliers = (before - s.times.len()) as u32;
        s.cut = Some(cut);
    }
    s
}

#[derive(Clone, Debug, Default)]
pub struct Comparison {
    pub mine: Summary,
    pub others: Summary,
}

impl Comparison {
    /// +0.12 = your average is 12% slower than others'.
    pub fn time_diff(&self) -> Option<f64> {
        Some(self.mine.mean()? / self.others.mean()? - 1.0)
    }
    /// Share of others' split times that are slower than your average (higher is better).
    pub fn percentile(&self) -> Option<f64> {
        let mine = self.mine.mean()?;
        if self.others.times.is_empty() {
            return None;
        }
        let slower = self.others.times.iter().filter(|&&t| t as f64 > mine).count();
        Some(slower as f64 / self.others.times.len() as f64)
    }
    /// +0.5 = you die in this split 50% more often than others.
    pub fn death_diff(&self) -> Option<f64> {
        let mine = self.mine.death_rate()?;
        let others = self.others.death_rate()?;
        if others == 0.0 {
            return None;
        }
        Some(mine / others - 1.0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash)]
pub enum Tier {
    Coal,
    Iron,
    Gold,
    Emerald,
    Diamond,
    Netherite,
}

impl Tier {
    pub const ALL: [Tier; 6] = [Tier::Coal, Tier::Iron, Tier::Gold, Tier::Emerald, Tier::Diamond, Tier::Netherite];

    /// Ranked Cards' boundaries.
    pub fn bounds(self) -> (i32, i32) {
        match self {
            Tier::Coal => (0, 600),
            Tier::Iron => (600, 900),
            Tier::Gold => (900, 1200),
            Tier::Emerald => (1200, 1500),
            Tier::Diamond => (1500, 2000),
            Tier::Netherite => (2000, 10000),
        }
    }
    pub fn of(elo: i32) -> Tier {
        Tier::ALL.into_iter().find(|t| elo < t.bounds().1).unwrap_or(Tier::Netherite)
    }
    pub fn name(self) -> &'static str {
        match self {
            Tier::Coal => "Coal",
            Tier::Iron => "Iron",
            Tier::Gold => "Gold",
            Tier::Emerald => "Emerald",
            Tier::Diamond => "Diamond",
            Tier::Netherite => "Netherite",
        }
    }
    pub fn contains(self, elo: Option<i32>) -> bool {
        let (lo, hi) = self.bounds();
        elo.is_some_and(|e| e >= lo && e < hi)
    }
}

/// A match from the viewed player's side.
#[derive(Clone, Debug)]
pub struct MyMatch {
    pub m: Match,
    pub mine: Vec<Split>,
    pub run: Run,
    /// Every other player's (uuid, splits): one in ranked, any number in private rooms.
    pub opps: Vec<(String, Vec<Split>)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Win,
    Loss,
    Draw,
    /// Solo private room: finished or not.
    Finished,
    Unfinished,
}

impl MyMatch {
    pub fn new(m: Match, uuid: &str) -> MyMatch {
        let mine = splits::compute_splits(&m, uuid);
        let run = Run::from_splits(&m, uuid, &mine);
        let opps = m
            .opponents(uuid)
            .map(|p| (p.uuid.clone(), splits::compute_splits(&m, &p.uuid)))
            .collect();
        MyMatch { m, mine, run, opps }
    }

    pub fn outcome(&self, uuid: &str) -> Outcome {
        if self.m.players.len() <= 1 {
            return if self.m.completion_for(uuid).is_some() { Outcome::Finished } else { Outcome::Unfinished };
        }
        match self.m.winner() {
            Some(w) if w == uuid => Outcome::Win,
            Some(_) => Outcome::Loss,
            None => Outcome::Draw,
        }
    }

    pub fn died_or_reset(&self) -> bool {
        self.mine.iter().any(|s| s.deaths > 0) || self.mine.iter().any(|s| s.attempt > 0)
    }

    pub fn deaths(&self) -> u32 {
        self.mine.iter().map(|s| s.deaths).sum()
    }

    pub fn death_resets(&self) -> u32 {
        self.mine.iter().map(|s| s.death_resets).sum()
    }
}

/// Head to head per split: your first time through a split minus each opponent's.
#[derive(Clone, Debug, Default)]
pub struct HeadToHead {
    pub timesaves: Vec<i64>,
    pub wins: u32,
}

impl HeadToHead {
    pub fn median(&self) -> Option<f64> {
        if self.timesaves.is_empty() {
            return None;
        }
        let mut v = self.timesaves.clone();
        v.sort_unstable();
        let n = v.len();
        Some(if n % 2 == 1 { v[n / 2] as f64 } else { (v[n / 2 - 1] + v[n / 2]) as f64 / 2.0 })
    }
}

fn first_finished(s: &[Split], k: SplitKind) -> Option<u64> {
    s.iter().find(|s| s.kind == k && s.finished).map(|s| s.duration())
}

pub fn head_to_head(matches: &[&MyMatch], k: SplitKind) -> HeadToHead {
    let mut h = HeadToHead::default();
    for m in matches {
        let Some(a) = first_finished(&m.mine, k) else { continue };
        for (_, opp) in &m.opps {
            let Some(b) = first_finished(opp, k) else { continue };
            let save = a as i64 - b as i64;
            if save < 0 {
                h.wins += 1;
            }
            h.timesaves.push(save);
        }
    }
    h
}

/// Ranked Cards' misc stats over the analysed matches.
#[derive(Clone, Debug, Default)]
pub struct Misc {
    /// Share of matches with a death or reset.
    pub choke_rate: f64,
    /// Of those, the share you still won.
    pub resilience: f64,
    /// How much more often a result repeats than chance would say (-1..1; 0 = streak-free).
    pub momentum: f64,
}

pub fn misc(matches: &[&MyMatch], uuid: &str) -> Misc {
    // matches are newest first; momentum needs them in play order
    let mut chokes = 0;
    let mut comebacks = 0;
    let (mut ww, mut ll, mut pairs, mut wins, mut decided) = (0, 0, 0, 0, 0);
    let mut prev: Option<bool> = None;
    for m in matches.iter().rev() {
        let o = m.outcome(uuid);
        if m.died_or_reset() {
            chokes += 1;
            if o == Outcome::Win {
                comebacks += 1;
            }
        }
        let won = match o {
            Outcome::Win => true,
            Outcome::Loss => false,
            _ => continue,
        };
        decided += 1;
        if won {
            wins += 1;
        }
        if let Some(p) = prev {
            pairs += 1;
            if p && won {
                ww += 1;
            }
            if !p && !won {
                ll += 1;
            }
        }
        prev = Some(won);
    }
    let n = matches.len().max(1) as f64;
    let momentum = if pairs == 0 || decided == 0 {
        0.0
    } else {
        let wr = wins as f64 / decided as f64;
        let repeat = (ww + ll) as f64 / pairs as f64;
        let expected = wr * wr + (1.0 - wr) * (1.0 - wr);
        if expected >= 1.0 { 0.0 } else { (repeat - expected) / (1.0 - expected) }
    };
    Misc {
        choke_rate: chokes as f64 / n,
        resilience: if chokes > 0 { comebacks as f64 / chokes as f64 } else { 0.0 },
        momentum,
    }
}

pub fn is_public(t: u8, include_casual: bool) -> bool {
    t == model::RANKED || (include_casual && t == model::CASUAL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::splits::tests::{ME, load};

    #[test]
    fn outlier_cut_drops_afk_split_only() {
        let mut t: Vec<u64> = vec![60_000, 65_000, 70_000, 62_000, 68_000, 75_000, 58_000];
        t.push(900_000); // 15 min AFK
        t.push(20_000); // very fast: kept
        let cut = outlier_cut(&t).unwrap();
        assert!(cut > 75_000 && cut < 900_000, "{cut}");
    }

    #[test]
    fn death_resets_are_not_deaths() {
        let m = load(14761471);
        let run = Run::from_match(&m, ME);
        let rules = Rules { exclude_deaths: true, drop_outliers: false };
        let blind = summarise([&run], &Cat::Split(SplitKind::Blind), rules);
        assert_eq!((blind.entries, blind.died_in, blind.times.len()), (1, 0, 1));
    }

    #[test]
    fn deaths_left_out_but_counted() {
        let mut m = load(14761471);
        for t in &mut m.timelines {
            if t.kind == crate::splits::DEATH_RESET_EVENT {
                t.kind = crate::splits::DEATH_EVENT.into();
            }
        }
        let run = Run::from_match(&m, ME);
        let rules = Rules { exclude_deaths: true, drop_outliers: false };
        let blind = summarise([&run], &Cat::Split(SplitKind::Blind), rules);
        assert_eq!(blind.entries, 1);
        assert_eq!(blind.died_in, 1);
        assert!(blind.times.is_empty());
        assert_eq!(blind.left_out_deaths, 1);
        let incl = summarise([&run], &Cat::Split(SplitKind::Blind), Rules { exclude_deaths: false, drop_outliers: false });
        assert_eq!(incl.times.len(), 1);
        let ow = summarise([&run], &Cat::Ow("BURIED_TREASURE".into()), rules);
        assert_eq!(ow.times, vec![182641]);
    }

    #[test]
    fn tiers() {
        assert_eq!(Tier::of(599), Tier::Coal);
        assert_eq!(Tier::of(900), Tier::Gold);
        assert_eq!(Tier::of(2400), Tier::Netherite);
    }

    #[test]
    fn momentum_is_zero_for_alternating_half_wins() {
        // W L W L ... repeat rate 0, expected 0.5 -> momentum -1
        let base = load(14679907); // a ranked 1v1 that lady_slayer won
        let opp = "c65e6ca5d376476dab905e16a3a457bd";
        let mut ms = vec![];
        for i in 0..4 {
            let mut m = base.clone();
            m.result = Some(model::MatchResult { uuid: Some(if i % 2 == 0 { ME } else { opp }.into()), time: Some(1) });
            ms.push(MyMatch::new(m, ME));
        }
        let refs: Vec<&MyMatch> = ms.iter().collect();
        let x = misc(&refs, ME);
        assert!((x.momentum + 1.0).abs() < 1e-9);
    }
}
