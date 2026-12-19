//! The yearly recap, shown 3 to 24 December: one for ranked matches and one for private rooms,
//! worked out once from what's saved. Records, Elo, opponents, habits and bastion types come
//! from the match list. Splits and deaths need each match's details, so they only use matches
//! whose details are already downloaded, and are left out when there aren't enough.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::fmt;
use crate::model::{self, Match, Profile};
use crate::splits::SplitKind;
use crate::stats::{self, Cat, MyMatch, Rules, Run, Tier};

/// Matches needed when the saved list doesn't cover the whole year.
pub const PARTIAL_MIN: usize = 50;
/// Matches needed at all (a new player whose whole history is saved).
pub const MIN: usize = 5;
/// Matches with details needed for the split and death slides.
const DETAILED_MIN: usize = 30;
/// Split times needed in a month for it to count as a start or end of the year.
const MONTH_MIN: usize = 8;
/// A gap longer than this between matches ends a session.
const SESSION_GAP: i64 = 20 * 60;

pub const MONTH_NAMES: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
pub const DAY_NAMES: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// The year whose recap shows today: 3 to 24 December, local time.
pub fn active_year(now: i64) -> Option<i64> {
    // screenshot runs can show it any time of year
    if cfg!(debug_assertions)
        && let Some(y) = std::env::var("RS_RECAP_YEAR").ok().and_then(|y| y.parse().ok())
    {
        return Some(y);
    }
    let (y, m, d, _, _) = fmt::local(now);
    (m == 12 && (3..=24).contains(&d)).then_some(y)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Serialize, Deserialize)]
pub enum Kind {
    Public,
    Private,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Public => "Public",
            Kind::Private => "Private rooms",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Kind::Public => "public",
            Kind::Private => "private",
        }
    }
    fn wants(self, t: u8) -> bool {
        match self {
            Kind::Public => t == model::RANKED,
            Kind::Private => t == model::PRIVATE,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Coverage {
    /// The saved list reaches back past 1 January.
    Full,
    /// Their whole history is saved, and it started this year (unix time of the first match).
    SinceStart(i64),
    /// The saved list only goes back to then.
    Partial(i64),
}

impl Coverage {
    /// "Full year · 1 Jan – 8 Dec" and so on, for tags.
    pub fn label(self, last: i64) -> String {
        match self {
            Coverage::Full => format!("Full year · 1 Jan – {}", fmt::date(last)),
            Coverage::SinceStart(t) => format!("Since you started · {} – {}", fmt::date(t), fmt::date(last)),
            Coverage::Partial(t) => format!("Partial · {} – {}", fmt::date(t), fmt::date(last)),
        }
    }
}

/// Both recaps for one player.
pub struct Data {
    pub year: i64,
    pub name: String,
    pub coverage: Coverage,
    /// Err(n): not enough, with n of that kind this year.
    pub public: Result<Recap, usize>,
    pub private: Result<Recap, usize>,
}

impl Data {
    pub fn get(&self, k: Kind) -> Result<&Recap, usize> {
        match k {
            Kind::Public => self.public.as_ref().map_err(|n| *n),
            Kind::Private => self.private.as_ref().map_err(|n| *n),
        }
    }
    /// The ones there's enough for, public first.
    pub fn kinds(&self) -> Vec<Kind> {
        [Kind::Public, Kind::Private].into_iter().filter(|k| self.get(*k).is_ok()).collect()
    }
    /// Downloading the rest of the year's list would help.
    pub fn partial(&self) -> bool {
        matches!(self.coverage, Coverage::Partial(_))
    }
}

pub struct Input<'a> {
    pub year: i64,
    pub profile: &'a Profile,
    /// The saved match list, newest first.
    pub list: &'a [Match],
    /// How far back the list is complete (0 = whole history).
    pub complete_since: i64,
    /// A match's details, when they're saved.
    pub details: &'a dyn Fn(u64) -> Option<Match>,
    pub public_rules: Rules,
    pub private_rules: Rules,
    /// Comparison data for public split times (all ranks: filtered to the player's here).
    pub others: &'a [Run],
}

pub fn build(i: &Input) -> Data {
    let start = fmt::year_start(i.year);
    let end = fmt::year_start(i.year + 1);
    let uuid = i.profile.uuid.clone();
    let year: Vec<&Match> = i.list.iter().filter(|m| m.date >= start && m.date < end && m.players.iter().any(|p| p.uuid == uuid)).collect();
    let coverage = if i.complete_since <= start {
        match i.list.iter().map(|m| m.date).min() {
            Some(first) if i.complete_since == 0 && first >= start => Coverage::SinceStart(first),
            _ => Coverage::Full,
        }
    } else {
        Coverage::Partial(year.iter().map(|m| m.date).min().unwrap_or(i.complete_since))
    };
    let need = if matches!(coverage, Coverage::Partial(_)) { PARTIAL_MIN } else { MIN };
    let one = |kind: Kind| -> Result<Recap, usize> {
        // oldest first
        let ms: Vec<&Match> = year.iter().rev().filter(|m| kind.wants(m.match_type)).copied().collect();
        if ms.len() < need {
            return Err(ms.len());
        }
        Ok(recap(kind, i, &uuid, &ms, coverage))
    };
    Data {
        year: i.year,
        name: i.profile.nickname.clone(),
        coverage,
        public: one(Kind::Public),
        private: one(Kind::Private),
    }
}

#[derive(Clone, Debug)]
pub struct Elo {
    /// (unix time, Elo after the match), oldest first.
    pub points: Vec<(i64, i32)>,
    pub start: i32,
    pub peak: i32,
    pub end: i32,
    /// (unix time, season) where each season starts in the points.
    pub seasons: Vec<(i64, u32)>,
}

#[derive(Clone, Debug)]
pub struct Pb {
    pub ms: u64,
    pub date: i64,
    pub against: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct MonthAvg {
    /// 0-11.
    pub month: usize,
    pub ms: f64,
}

#[derive(Clone, Debug)]
pub struct SplitChange {
    pub kind: SplitKind,
    pub first: MonthAvg,
    pub last: MonthAvg,
}

impl SplitChange {
    pub fn saved_ms(&self) -> f64 {
        self.first.ms - self.last.ms
    }
    pub fn frac(&self) -> f64 {
        self.saved_ms() / self.first.ms
    }
}

#[derive(Clone, Debug)]
pub struct BastionRow {
    pub kind: String,
    pub matches: u32,
    pub win_rate: f64,
    /// Average bastion split (matches with details).
    pub avg_split: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct Deaths {
    /// Share of matches with a death or a reset (the Overview's choke rate).
    pub choke_rate: f64,
    /// Public: players at your Elo. Private: your first month (and which).
    pub compare: Option<(f64, Option<usize>)>,
    pub total: u32,
    /// The split you died in most, and how often.
    pub worst: Option<(SplitKind, u32)>,
    /// Of the matches with a death or reset, the share you still won.
    pub resilience: f64,
}

#[derive(Clone, Debug)]
pub struct Person {
    pub uuid: String,
    pub name: String,
    pub matches: u32,
    pub wins: u32,
    pub losses: u32,
}

#[derive(Clone, Debug)]
pub struct Upset {
    pub uuid: String,
    pub name: String,
    pub gap: i32,
}

#[derive(Clone, Debug, Default)]
pub struct Habits {
    pub per_month: [u32; 12],
    /// Share of matches between midnight and 6am.
    pub after_midnight: f64,
    pub busiest_day: usize,
    pub best_streak: u32,
    /// (start, length in seconds, matches).
    pub longest_session: Option<(i64, i64, u32)>,
}

#[derive(Clone, Debug)]
pub struct Recap {
    pub kind: Kind,
    pub coverage: Coverage,
    pub first: i64,
    pub last: i64,
    pub matches: usize,
    pub wins: u32,
    pub losses: u32,
    pub draws: u32,
    /// Matches you forfeited (public).
    pub forfeits: u32,
    pub play_ms: u64,
    /// Private: rooms with 2 players, and with 3 or more.
    pub rooms: (u32, u32),
    /// Private: rooms on your own, and how many of those you finished.
    pub solo: (u32, u32),
    pub elo: Option<Elo>,
    pub pb: Option<Pb>,
    pub avg_first: Option<MonthAvg>,
    pub avg_last: Option<MonthAvg>,
    pub sub10: u32,
    /// Matches with details (what the split and death numbers come from).
    pub detailed: usize,
    /// Per split: public, the share of players at your Elo you were faster than. Private, how
    /// much faster than at the start of the year (0.19 = 19%).
    pub splits: Vec<(SplitKind, f64)>,
    /// Splits that got faster, most seconds saved first.
    pub improved: Vec<SplitChange>,
    pub bastions: Vec<BastionRow>,
    pub deaths: Option<Deaths>,
    /// Everyone you played, most played first.
    pub people: Vec<Person>,
    pub countries: usize,
    pub upset: Option<Upset>,
    pub habits: Habits,
    pub player_type: (&'static str, String),
}

impl Recap {
    pub fn best_split(&self) -> Option<(SplitKind, f64)> {
        self.splits.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1))
    }
    pub fn most_played(&self) -> Option<&Person> {
        self.people.first()
    }
    /// Lost to the most (more losses than wins, at least 3 matches).
    pub fn nemesis(&self) -> Option<&Person> {
        self.people.iter().filter(|p| p.matches >= 3 && p.losses > p.wins).max_by_key(|p| (p.losses as i64 - p.wins as i64, p.losses))
    }
    /// Beat the most (more wins than losses, at least 3 matches).
    pub fn victim(&self) -> Option<&Person> {
        self.people.iter().filter(|p| p.matches >= 3 && p.wins > p.losses).max_by_key(|p| (p.wins as i64 - p.losses as i64, p.wins))
    }
    pub fn win_rate(&self) -> f64 {
        let decided = self.wins + self.losses;
        if decided == 0 { 0.0 } else { self.wins as f64 / decided as f64 }
    }
}

fn mean(xs: &[f64]) -> Option<f64> {
    (!xs.is_empty()).then(|| xs.iter().sum::<f64>() / xs.len() as f64)
}

fn month_of(t: i64) -> usize {
    fmt::local(t).1 as usize - 1
}

/// Average of each month's values, then the earliest and latest months with at least `min`.
fn first_last(by_month: &[Vec<f64>; 12], min: usize) -> Option<(MonthAvg, MonthAvg)> {
    let ok: Vec<usize> = (0..12).filter(|&m| by_month[m].len() >= min).collect();
    let (&a, &b) = (ok.first()?, ok.last()?);
    if a == b {
        return None;
    }
    Some((MonthAvg { month: a, ms: mean(&by_month[a])? }, MonthAvg { month: b, ms: mean(&by_month[b])? }))
}

fn recap(kind: Kind, i: &Input, me: &str, ms: &[&Match], coverage: Coverage) -> Recap {
    let rules = if kind == Kind::Public { i.public_rules } else { i.private_rules };
    let (mut wins, mut losses, mut draws, mut forfeits) = (0, 0, 0, 0);
    let mut play_ms = 0;
    let mut rooms = (0, 0);
    let mut solo = (0, 0);
    let mut pb: Option<Pb> = None;
    let mut finishes: [Vec<f64>; 12] = Default::default();
    let mut sub10 = 0;
    let mut bastions: HashMap<String, (u32, u32, u32)> = HashMap::new();
    let mut people: HashMap<String, Person> = HashMap::new();
    let mut countries = HashSet::new();
    let mut upset: Option<Upset> = None;
    let mut habits = Habits::default();
    let mut days = [0u32; 7];
    let mut night = 0;
    let mut streak = 0;
    let mut points = vec![];
    let mut seasons: Vec<(i64, u32)> = vec![];
    let mut elo_start = None;
    for m in ms {
        let winner = m.winner();
        let won = winner == Some(me);
        if m.players.len() == 1 {
            solo.0 += 1;
            if won {
                solo.1 += 1;
            }
        } else {
            match winner {
                Some(_) if won => wins += 1,
                Some(_) => losses += 1,
                None => draws += 1,
            }
        }
        streak = if won { streak + 1 } else { 0 };
        habits.best_streak = habits.best_streak.max(streak);
        if kind == Kind::Public && m.forfeited && winner.is_some() && !won {
            forfeits += 1;
        }
        let time = m.result.as_ref().and_then(|r| r.time).unwrap_or(0);
        play_ms += time;
        if m.players.len() == 2 {
            rooms.0 += 1;
        } else if m.players.len() > 2 {
            rooms.1 += 1;
        }
        if won && !m.forfeited && m.is_full_run() && time > 0 {
            finishes[month_of(m.date)].push(time as f64);
            if time < 600_000 {
                sub10 += 1;
            }
            if pb.as_ref().is_none_or(|p| time < p.ms) {
                pb = Some(Pb { ms: time, date: m.date, against: m.opponents(me).next().map(|p| p.nickname.clone()) });
            }
        }
        if let Some(b) = m.bastion() {
            let e = bastions.entry(b.to_string()).or_default();
            e.0 += 1;
            if won {
                e.1 += 1;
            }
            if winner.is_some() {
                e.2 += 1;
            }
        }
        let my_elo = m.change_for(me).and_then(|c| c.elo);
        for p in m.opponents(me) {
            let e = people.entry(p.uuid.clone()).or_insert_with(|| Person { uuid: p.uuid.clone(), name: String::new(), matches: 0, wins: 0, losses: 0 });
            // the list is oldest first, so this ends on their latest name
            e.name = p.nickname.clone();
            e.matches += 1;
            if won {
                e.wins += 1;
            } else if winner == Some(p.uuid.as_str()) {
                e.losses += 1;
            }
            if let Some(c) = &p.country {
                countries.insert(c.clone());
            }
            if kind == Kind::Public
                && won
                && let (Some(a), Some(b)) = (my_elo, m.change_for(&p.uuid).and_then(|c| c.elo))
                && b - a > upset.as_ref().map_or(0, |u| u.gap)
            {
                upset = Some(Upset { uuid: p.uuid.clone(), name: p.nickname.clone(), gap: b - a });
            }
        }
        if kind == Kind::Public
            && let Some(c) = m.change_for(me)
            && let Some(before) = c.elo
        {
            elo_start.get_or_insert(before);
            points.push((m.date, before + c.change.unwrap_or(0)));
            if let Some(s) = m.season
                && seasons.last().is_none_or(|l| l.1 != s)
            {
                seasons.push((m.date, s));
            }
        }
        habits.per_month[month_of(m.date)] += 1;
        days[fmt::weekday(m.date)] += 1;
        if fmt::local(m.date).3 < 6 {
            night += 1;
        }
    }
    habits.after_midnight = night as f64 / ms.len().max(1) as f64;
    habits.busiest_day = (0..7).max_by_key(|&d| days[d]).unwrap_or(0);
    // sessions: matches less than SESSION_GAP apart
    let mut cur: Option<(i64, i64, u32)> = None;
    for m in ms {
        let len = m.result.as_ref().and_then(|r| r.time).unwrap_or(0) as i64 / 1000;
        let begin = m.date - len;
        cur = match cur {
            Some((s, e, n)) if begin - e < SESSION_GAP => Some((s, m.date, n + 1)),
            _ => Some((begin, m.date, 1)),
        };
        if let Some((s, e, n)) = cur
            && habits.longest_session.is_none_or(|l| e - s > l.1)
        {
            habits.longest_session = Some((s, e - s, n));
        }
    }

    let elo = (!points.is_empty()).then(|| Elo {
        start: elo_start.unwrap_or(points[0].1),
        peak: points.iter().map(|p| p.1).max().unwrap_or(0),
        end: points.last().map(|p| p.1).unwrap_or(0),
        points,
        seasons,
    });
    let (avg_first, avg_last) = match first_last(&finishes, 3) {
        Some((a, b)) => (Some(a), Some(b)),
        None => (None, None),
    };

    // the rest needs match details
    let detailed: Vec<MyMatch> = ms.iter().filter_map(|m| (i.details)(m.id)).map(|m| MyMatch::new(m, me)).collect();
    let runs: Vec<&Run> = detailed.iter().map(|d| &d.run).collect();
    let enough = detailed.len() >= DETAILED_MIN;
    let tier = elo.as_ref().map(|e| Tier::of(e.end));
    let others: Vec<&Run> = match tier {
        Some(t) => i.others.iter().filter(|r| t.contains(r.elo)).collect(),
        None => vec![],
    };
    let mut improved = vec![];
    let mut splits = vec![];
    if enough {
        for k in SplitKind::ALL {
            let mut by_month: [Vec<f64>; 12] = Default::default();
            for d in &detailed {
                let s = stats::summarise([&d.run], &Cat::Split(k), Rules { drop_outliers: false, ..rules });
                by_month[month_of(d.m.date)].extend(s.times.iter().map(|&t| t as f64));
            }
            // outliers are cut over the whole year at once, not per match
            if rules.drop_outliers {
                let all: Vec<u64> = by_month.iter().flatten().map(|&t| t as u64).collect();
                if let Some(cut) = stats::outlier_cut(&all) {
                    by_month.iter_mut().for_each(|v| v.retain(|&t| t as u64 <= cut));
                }
            }
            if let Some((first, last)) = first_last(&by_month, MONTH_MIN) {
                let c = SplitChange { kind: k, first, last };
                if kind == Kind::Private && c.frac().is_finite() {
                    splits.push((k, c.frac()));
                }
                // less would show as -0:00
                if c.saved_ms() >= 1000.0 {
                    improved.push(c);
                }
            }
            if kind == Kind::Public && others.len() >= 50 {
                let cmp = stats::Comparison {
                    mine: stats::summarise(runs.iter().copied(), &Cat::Split(k), rules),
                    others: stats::summarise(others.iter().copied(), &Cat::Split(k), rules),
                };
                if cmp.mine.times.len() >= 10
                    && let Some(p) = cmp.percentile()
                {
                    splits.push((k, p));
                }
            }
        }
        improved.sort_by(|a, b| b.saved_ms().total_cmp(&a.saved_ms()));
    }
    let bastion_splits: HashMap<String, Vec<f64>> = if enough {
        let mut h: HashMap<String, Vec<f64>> = HashMap::new();
        for d in &detailed {
            if let Some(b) = d.m.bastion() {
                let s = stats::summarise([&d.run], &Cat::Split(SplitKind::Bastion), Rules { drop_outliers: false, ..rules });
                h.entry(b.to_string()).or_default().extend(s.times.iter().map(|&t| t as f64));
            }
        }
        h
    } else {
        HashMap::new()
    };
    let mut bastions: Vec<BastionRow> = bastions
        .into_iter()
        .filter(|(_, (n, _, _))| *n >= 5)
        .map(|(b, (n, w, decided))| BastionRow {
            avg_split: bastion_splits.get(&b).filter(|v| v.len() >= 5).and_then(|v| mean(v)),
            kind: b,
            matches: n,
            win_rate: if decided > 0 { w as f64 / decided as f64 } else { 0.0 },
        })
        .collect();
    if kind == Kind::Public {
        bastions.sort_by(|a, b| b.win_rate.total_cmp(&a.win_rate));
    } else {
        bastions.retain(|b| b.avg_split.is_some());
        bastions.sort_by(|a, b| a.avg_split.unwrap_or(f64::MAX).total_cmp(&b.avg_split.unwrap_or(f64::MAX)));
    }

    let deaths = enough.then(|| {
        let refs: Vec<&MyMatch> = detailed.iter().collect();
        let misc = stats::misc(&refs, me);
        let mut per_split = [0u32; 7];
        for d in &detailed {
            for s in &d.mine {
                per_split[s.kind.index()] += s.deaths;
            }
        }
        let worst = (0..7).max_by_key(|&k| per_split[k]).filter(|&k| per_split[k] > 0).map(|k| (SplitKind::ALL[k], per_split[k]));
        let compare = match kind {
            Kind::Public if others.len() >= 50 => {
                let bad = others.iter().filter(|r| r.splits.iter().any(|s| s.x > 0 || s.a > 0)).count();
                Some((bad as f64 / others.len() as f64, None))
            }
            Kind::Public => None,
            Kind::Private => {
                // your first month with enough matches
                let mut by_month: [Vec<&MyMatch>; 12] = Default::default();
                for d in &detailed {
                    by_month[month_of(d.m.date)].push(d);
                }
                (0..12)
                    .find(|&mo| by_month[mo].len() >= 10)
                    .filter(|&mo| by_month[mo].len() < detailed.len())
                    .map(|mo| (stats::misc(&by_month[mo], me).choke_rate, Some(mo)))
            }
        };
        Deaths { choke_rate: misc.choke_rate, compare, total: detailed.iter().map(|d| d.deaths()).sum(), worst, resilience: misc.resilience }
    });

    let mut people: Vec<Person> = people.into_values().collect();
    people.sort_by(|a, b| b.matches.cmp(&a.matches).then(a.name.cmp(&b.name)));
    let mut r = Recap {
        kind,
        coverage,
        first: ms.first().map(|m| m.date).unwrap_or(0),
        last: ms.last().map(|m| m.date).unwrap_or(0),
        matches: ms.len(),
        wins,
        losses,
        draws,
        forfeits,
        play_ms,
        rooms,
        solo,
        elo,
        pb,
        avg_first,
        avg_last,
        sub10,
        detailed: detailed.len(),
        splits,
        improved,
        bastions,
        deaths,
        people,
        countries: countries.len(),
        upset,
        habits,
        player_type: ("", String::new()),
    };
    r.player_type = player_type(&r);
    r
}

/// Checked in order, first match wins.
fn player_type(r: &Recap) -> (&'static str, String) {
    let public = r.kind == Kind::Public;
    let against = if public { "players at your Elo" } else { "how you started the year" };
    if let Some((k, v)) = r.best_split()
        && (if public { v >= 0.6 } else { v >= 0.05 })
    {
        let low_deaths = r.deaths.as_ref().is_some_and(|d| d.compare.is_some_and(|c| d.choke_rate < c.0));
        match k {
            SplitKind::Bastion => return ("Bastion Merchant", format!("Bastion was your best split compared with {against}.")),
            SplitKind::Fortress => return ("Fortress Finder", format!("Fortress was your best split compared with {against}.")),
            SplitKind::Stronghold | SplitKind::End if low_deaths => {
                return ("The Closer", format!("Your {} split was your best compared with {against}, and you choked less {}.", k.name().to_lowercase(), if public { "than them" } else { "than you used to" }))
            }
            _ => {}
        }
    }
    if !public {
        let top3: u32 = r.people.iter().take(3).map(|p| p.matches).sum();
        if r.people.len() > 3 && top3 as f64 >= r.matches as f64 * 0.5 {
            return ("The Regular", format!("Over half your rooms were with the same {} people.", r.people.len().min(3)));
        }
    }
    if r.matches >= 1000 {
        let per_day = r.matches as f64 / ((r.last - r.first) as f64 / 86400.0).max(1.0);
        return ("The Grinder", format!("{} {} this year, about {:.0} a day.", r.matches, if public { "matches" } else { "rooms" }, per_day));
    }
    if r.habits.after_midnight >= 0.6 {
        return ("Night Owl", format!("{:.0}% of your games were between midnight and 6am.", r.habits.after_midnight * 100.0));
    }
    if let Some(d) = &r.deaths
        && d.resilience >= 0.45
    {
        return ("Comeback Kid", format!("You still won {:.0}% of the matches where you died or reset.", d.resilience * 100.0));
    }
    if public && r.matches > 0 && r.forfeits as f64 / r.matches as f64 >= 0.25 {
        return ("Forfeit Enjoyer", format!("You forfeited {} of your {} matches.", r.forfeits, r.matches));
    }
    ("Steady Hands", "Nothing too wild either way, just a steady year of runs.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Change, MatchResult, Player};

    const ME: &str = "me";

    fn player(uuid: &str, name: &str) -> Player {
        Player { uuid: uuid.into(), nickname: name.into(), ..Default::default() }
    }

    /// A ranked match against `opp` on `date`: won in `time` ms, or lost.
    fn ranked(id: u64, date: i64, opp: &str, won: bool, time: u64, elo: i32) -> Match {
        Match {
            id,
            match_type: model::RANKED,
            date,
            season: Some(10),
            seed: None,
            seed_type: None,
            bastion_type: Some(if won { "HOUSING" } else { "BRIDGE" }.into()),
            players: vec![player(ME, "Me"), player(opp, opp)],
            result: Some(MatchResult { uuid: Some(if won { ME } else { opp }.into()), time: Some(time) }),
            forfeited: false,
            decayed: false,
            category: None,
            changes: vec![
                Change { uuid: ME.into(), change: Some(if won { 10 } else { -10 }), elo: Some(elo) },
                Change { uuid: opp.into(), change: Some(0), elo: Some(elo + 100) },
            ],
            completions: vec![],
            timelines: vec![],
        }
    }

    fn profile() -> Profile {
        serde_json::from_value(serde_json::json!({ "uuid": ME, "nickname": "Me" })).unwrap()
    }

    fn build_with(list: &[Match], complete_since: i64) -> Data {
        let p = profile();
        build(&Input {
            year: 2026,
            profile: &p,
            list,
            complete_since,
            details: &|_| None,
            public_rules: Rules { exclude_deaths: false, drop_outliers: false },
            private_rules: Rules { exclude_deaths: true, drop_outliers: true },
            others: &[],
        })
    }

    /// `n` matches across 2026, newest first like the saved list, every third one lost.
    fn year_of(n: u64) -> Vec<Match> {
        let start = fmt::year_start(2026) + 3600 * 14;
        let mut v: Vec<Match> = (0..n).map(|i| ranked(i + 1, start + i as i64 * 86400 * 3, if i % 2 == 0 { "a" } else { "b" }, i % 3 != 0, 600_000 + i * 1000, 1000 + i as i32)).collect();
        v.reverse();
        v
    }

    #[test]
    fn coverage_and_minimums() {
        let start = fmt::year_start(2026);
        // whole history saved, started this year: a recap even from 5 matches
        let d = build_with(&year_of(5), 0);
        assert!(matches!(d.coverage, Coverage::SinceStart(_)));
        assert!(d.public.is_ok());
        assert_eq!(d.private.as_ref().err(), Some(&0));
        // list reaches back past 1 January
        let d = build_with(&year_of(60), start - 1);
        assert_eq!(d.coverage, Coverage::Full);
        // only part of the year saved: needs 50
        let d = build_with(&year_of(40), start + 86400 * 30);
        assert!(d.partial());
        assert_eq!(d.public.as_ref().err(), Some(&40));
        let d = build_with(&year_of(60), start + 86400 * 30);
        assert!(d.partial() && d.public.is_ok());
    }

    #[test]
    fn records_and_people() {
        let d = build_with(&year_of(60), 0);
        let r = d.public.unwrap();
        assert_eq!(r.matches, 60);
        assert_eq!((r.wins, r.losses, r.draws), (40, 20, 0));
        // the fastest win is the second match (the first was lost)
        assert_eq!(r.pb.as_ref().map(|p| p.ms), Some(601_000));
        assert_eq!(r.people.len(), 2);
        assert_eq!(r.people.iter().map(|p| p.matches).sum::<u32>(), 60);
        let e = r.elo.unwrap();
        assert_eq!((e.start, e.end), (1000, 1059 + 10));
        assert_eq!(r.bastions[0].kind, "HOUSING");
        assert_eq!(r.bastions[0].win_rate, 1.0);
        // a match every 3 days: no two in one session
        assert_eq!(r.habits.longest_session.map(|s| s.2), Some(1));
        assert_eq!(r.upset.map(|u| u.gap), Some(100));
    }
}
