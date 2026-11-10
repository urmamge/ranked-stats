//! Turns a match timeline into one player's splits.

use serde::{Deserialize, Serialize};

use crate::model::Match;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum SplitKind {
    Overworld,
    Nether,
    Bastion,
    Fortress,
    Blind,
    Stronghold,
    End,
}

impl SplitKind {
    pub const ALL: [SplitKind; 7] = [
        SplitKind::Overworld,
        SplitKind::Nether,
        SplitKind::Bastion,
        SplitKind::Fortress,
        SplitKind::Blind,
        SplitKind::Stronghold,
        SplitKind::End,
    ];

    pub fn name(self) -> &'static str {
        match self {
            SplitKind::Overworld => "Overworld",
            SplitKind::Nether => "Nether",
            SplitKind::Bastion => "Bastion",
            SplitKind::Fortress => "Fortress",
            SplitKind::Blind => "Blind",
            SplitKind::Stronghold => "Stronghold",
            SplitKind::End => "End",
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }

    /// Timeline event that starts this split (Overworld starts at the match or a reset).
    pub fn start_event(self) -> Option<&'static str> {
        match self {
            SplitKind::Overworld => None,
            SplitKind::Nether => Some("story.enter_the_nether"),
            SplitKind::Bastion => Some("nether.find_bastion"),
            SplitKind::Fortress => Some("nether.find_fortress"),
            SplitKind::Blind => Some("projectelo.timeline.blind_travel"),
            SplitKind::Stronghold => Some("story.follow_ender_eye"),
            SplitKind::End => Some("story.enter_the_end"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Split {
    pub kind: SplitKind,
    /// 0 for the first attempt, +1 after each seed reset.
    pub attempt: u32,
    pub start_ms: u64,
    pub end_ms: u64,
    /// Ended by reaching the next split (or finishing the run), not by a reset, forfeit or the
    /// match ending.
    pub finished: bool,
    /// Real deaths (mistakes).
    pub deaths: u32,
    /// Death resets: dying on purpose after setting a spawnpoint (the API's
    /// `death_spawnpoint`). Part of the route, so never counted as a death.
    pub death_resets: u32,
}

impl Split {
    pub fn duration(&self) -> u64 {
        self.end_ms - self.start_ms
    }
}

pub const DEATH_EVENT: &str = "projectelo.timeline.death";
pub const DEATH_RESET_EVENT: &str = "projectelo.timeline.death_spawnpoint";
pub const RESET_EVENT: &str = "projectelo.timeline.reset";
pub const FORFEIT_EVENT: &str = "projectelo.timeline.forfeit";
pub const DRAGON_DEATH_EVENT: &str = "projectelo.timeline.dragon_death";

/// Timeline events that count as a step inside a split: advancements (each fires once per
/// seed) plus death resets and the dragon dying. Not the root advancements (they fire at the
/// start), split starts (those are split boundaries) or match bookkeeping.
pub fn is_step_event(kind: &str) -> bool {
    // end.kill_dragon only fires for some players; the dragon_death event is the real one
    if kind.ends_with(".root") || kind == "end.kill_dragon" || SplitKind::ALL.iter().any(|k| k.start_event() == Some(kind)) {
        return false;
    }
    if kind.starts_with("projectelo.") {
        return kind == DEATH_RESET_EVENT || kind == DRAGON_DEATH_EVENT;
    }
    true
}

/// A readable name for a step event.
pub fn step_label(kind: &str) -> String {
    let known = match kind {
        "story.smelt_iron" => "Iron smelted",
        "story.mine_stone" => "Stone mined",
        "story.iron_tools" => "Iron pickaxe",
        "story.lava_bucket" => "Lava bucket",
        "story.form_obsidian" => "Obsidian made",
        "story.mine_diamond" => "Diamond mined",
        "story.obtain_armor" => "Armour on",
        "story.upgrade_tools" => "Stone tools",
        "story.shiny_gear" => "Diamond armour",
        "story.enchant_item" => "Enchanted",
        "story.deflect_arrow" => "Shield block",
        "nether.loot_bastion" => "Bastion chest opened",
        "nether.obtain_crying_obsidian" => "Crying obsidian",
        "nether.distract_piglin" => "Piglin given gold",
        "nether.obtain_blaze_rod" => "First blaze rod",
        "nether.charge_respawn_anchor" => "Anchor charged",
        "nether.get_wither_skull" => "Wither skull",
        "nether.obtain_ancient_debris" => "Ancient debris",
        "nether.return_to_sender" => "Ghast killed with its fireball",
        "nether.explore_nether" => "Nether biomes",
        "adventure.kill_a_mob" => "First mob killed",
        "adventure.shoot_arrow" => "First arrow shot",
        "adventure.sleep_in_bed" => "Slept / bed used",
        "adventure.ol_betsy" => "Crossbow shot",
        "adventure.trade" => "Traded",
        "husbandry.tactical_fishing" => "Fish bucket",
        "end.dragon_breath" => "Dragon's breath",
        "end.dragon_egg" => "Dragon egg",
        DEATH_RESET_EVENT => "Death reset",
        DRAGON_DEATH_EVENT => "Dragon killed",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_string();
    }
    let last = kind.rsplit(['.', '/']).next().unwrap_or(kind);
    let mut out = last.replace('_', " ");
    if let Some(f) = out.get(..1) {
        out = f.to_uppercase() + &out[1..];
    }
    out
}

/// Step events inside one split for one player: each event's first time in the split, as ms
/// from the split's start, in the order they happened.
pub fn steps_in(m: &Match, uuid: &str, split: &Split) -> Vec<(String, u64)> {
    let mut events: Vec<_> = m
        .timelines
        .iter()
        .filter(|t| t.uuid == uuid && t.time > split.start_ms && t.time < split.end_ms && is_step_event(&t.kind))
        .collect();
    events.sort_by_key(|t| t.time);
    let mut out: Vec<(String, u64)> = Vec::new();
    for t in events {
        if !out.iter().any(|(k, _)| *k == t.kind) {
            out.push((t.kind.clone(), t.time - split.start_ms));
        }
    }
    out
}

/// Match time (ms) when the match ended for everyone.
pub fn match_end_ms(m: &Match) -> u64 {
    m.result
        .as_ref()
        .and_then(|r| r.time)
        .or_else(|| m.timelines.iter().map(|t| t.time).max())
        .unwrap_or(0)
}

/// When this player stopped playing: finished, forfeited or the match ended.
pub fn player_end_ms(m: &Match, uuid: &str) -> u64 {
    let forfeit = m
        .timelines
        .iter()
        .filter(|t| t.uuid == uuid && t.kind == FORFEIT_EVENT)
        .map(|t| t.time)
        .min();
    m.completion_for(uuid).or(forfeit).unwrap_or_else(|| match_end_ms(m))
}

pub fn compute_splits(m: &Match, uuid: &str) -> Vec<Split> {
    let mut events: Vec<_> = m.timelines.iter().filter(|t| t.uuid == uuid).collect();
    events.sort_by_key(|t| t.time);

    let completion = m.completion_for(uuid);
    let player_end = player_end_ms(m, uuid);

    let mut bounds = vec![0u64];
    bounds.extend(
        events
            .iter()
            .filter(|t| t.kind == RESET_EVENT && t.time < player_end)
            .map(|t| t.time),
    );

    let mut out = Vec::new();
    for (attempt, &a_start) in bounds.iter().enumerate() {
        let a_end = bounds.get(attempt + 1).copied().unwrap_or(player_end);
        let last_attempt = attempt + 1 == bounds.len();

        let mut marks = vec![(a_start, SplitKind::Overworld)];
        for kind in SplitKind::ALL.into_iter().skip(1) {
            let ev = kind.start_event().unwrap();
            if let Some(t) = events
                .iter()
                .find(|t| t.kind == ev && t.time > a_start && t.time < a_end)
            {
                marks.push((t.time, kind));
            }
        }
        marks.sort_by_key(|m| m.0);

        for (j, &(start, kind)) in marks.iter().enumerate() {
            let end = marks.get(j + 1).map(|m| m.0).unwrap_or(a_end);
            let finished = j + 1 < marks.len()
                || (last_attempt && completion.is_some() && kind == SplitKind::End);
            let count = |kind: &str| {
                events.iter().filter(|t| t.kind == kind && t.time >= start && t.time < end).count() as u32
            };
            let deaths = count(DEATH_EVENT);
            let death_resets = count(DEATH_RESET_EVENT);
            if end > start {
                out.push(Split { kind, attempt: attempt as u32, start_ms: start, end_ms: end, finished, deaths, death_resets });
            }
        }
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn load(id: u64) -> Match {
        let text = std::fs::read_to_string(format!("fixtures/{id}.json")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        serde_json::from_value(v["data"].clone()).unwrap()
    }

    pub const ME: &str = "194fae4cfa6e4e5e8afa2364c95aef54";

    #[test]
    fn completed_run_has_all_seven_splits() {
        let m = load(14761471);
        let s = compute_splits(&m, ME);
        let kinds: Vec<_> = s.iter().map(|s| s.kind).collect();
        assert_eq!(kinds, SplitKind::ALL.to_vec());
        assert!(s.iter().all(|s| s.finished));
        assert_eq!(s[0].end_ms, 182641);
        assert_eq!(s[6].end_ms, 993045);
        // both deaths are spawnpoint deaths (death resets), not real deaths
        assert_eq!((s[4].deaths, s[4].death_resets), (0, 1));
        assert_eq!((s[5].deaths, s[5].death_resets), (0, 1));
        assert_eq!(s[2].deaths, 0);
    }

    #[test]
    fn unfinished_run_last_split_is_unfinished() {
        let m = load(14679907);
        let s = compute_splits(&m, ME);
        assert_eq!(s.len(), 6);
        assert!(!s.last().unwrap().finished);
        assert_eq!(s.last().unwrap().end_ms, 1364189);
        assert!(s[..5].iter().all(|s| s.finished));
    }

    #[test]
    fn reset_starts_a_new_attempt() {
        let m = load(14679907);
        let s = compute_splits(&m, "c65e6ca5d376476dab905e16a3a457bd");
        let first: Vec<_> = s.iter().filter(|s| s.attempt == 0).collect();
        assert_eq!(first.last().unwrap().kind, SplitKind::Bastion);
        assert!(!first.last().unwrap().finished);
        assert_eq!(first.last().unwrap().end_ms, 174594);
        let second: Vec<_> = s.iter().filter(|s| s.attempt == 1).collect();
        assert_eq!(second[0].kind, SplitKind::Overworld);
        assert_eq!(second[0].start_ms, 174594);
    }

    #[test]
    fn forfeited_private_run_ends_at_forfeit() {
        let m = load(14833575);
        let s = compute_splits(&m, ME);
        assert_eq!(s[0].kind, SplitKind::Overworld);
        assert!(s[0].finished);
        assert_eq!(s.last().unwrap().kind, SplitKind::Nether);
        assert!(!s.last().unwrap().finished);
    }
}
