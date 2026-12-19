//! MCSR Ranked API types (only the fields this app reads).

use serde::{Deserialize, Serialize};

pub const RANKED: u8 = 2;
pub const CASUAL: u8 = 1;
pub const PRIVATE: u8 = 3;

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct Player {
    pub uuid: String,
    pub nickname: String,
    #[serde(rename = "eloRate", default)]
    pub elo: Option<i32>,
    #[serde(rename = "eloRank", default)]
    pub rank: Option<i32>,
    #[serde(default)]
    pub country: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct MatchResult {
    #[serde(default)]
    pub uuid: Option<String>,
    #[serde(default)]
    pub time: Option<u64>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct Seed {
    #[serde(default)]
    pub overworld: Option<String>,
    #[serde(default)]
    pub nether: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Change {
    pub uuid: String,
    #[serde(default)]
    pub change: Option<i32>,
    /// Elo before the match.
    #[serde(rename = "eloRate", default)]
    pub elo: Option<i32>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Completion {
    pub uuid: String,
    pub time: u64,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct TimelineEvent {
    pub uuid: String,
    pub time: u64,
    #[serde(rename = "type")]
    pub kind: String,
}

/// A match, as listed (no timelines) or in full (`/matches/{id}`).
#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Match {
    pub id: u64,
    #[serde(rename = "type")]
    pub match_type: u8,
    /// Unix seconds when the match ended.
    pub date: i64,
    #[serde(default)]
    pub season: Option<u32>,
    #[serde(default)]
    pub seed: Option<Seed>,
    #[serde(rename = "seedType", default)]
    pub seed_type: Option<String>,
    #[serde(rename = "bastionType", default)]
    pub bastion_type: Option<String>,
    #[serde(default)]
    pub players: Vec<Player>,
    #[serde(default)]
    pub result: Option<MatchResult>,
    #[serde(default)]
    pub forfeited: bool,
    #[serde(default)]
    pub decayed: bool,
    /// What finishing means: "ANY" is a full run (ranked is always this); private rooms can
    /// be set to e.g. "ENTER_NETHER", where a "completion" is just entering the nether.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default)]
    pub changes: Vec<Change>,
    #[serde(default)]
    pub completions: Vec<Completion>,
    #[serde(default)]
    pub timelines: Vec<TimelineEvent>,
}

impl Match {
    pub fn overworld(&self) -> Option<&str> {
        self.seed
            .as_ref()
            .and_then(|s| s.overworld.as_deref())
            .or(self.seed_type.as_deref())
    }
    pub fn bastion(&self) -> Option<&str> {
        self.seed
            .as_ref()
            .and_then(|s| s.nether.as_deref())
            .or(self.bastion_type.as_deref())
    }
    pub fn change_for(&self, uuid: &str) -> Option<&Change> {
        self.changes.iter().find(|c| c.uuid == uuid)
    }
    pub fn opponents(&self, uuid: &str) -> impl Iterator<Item = &Player> {
        self.players.iter().filter(move |p| p.uuid != uuid)
    }
    pub fn winner(&self) -> Option<&str> {
        self.result.as_ref().and_then(|r| r.uuid.as_deref())
    }
    pub fn completion_for(&self, uuid: &str) -> Option<u64> {
        self.completions.iter().find(|c| c.uuid == uuid).map(|c| c.time)
    }
    /// A full any% run (not a room with a shorter goal like Enter Nether).
    pub fn is_full_run(&self) -> bool {
        self.category.as_deref().is_none_or(|c| c.eq_ignore_ascii_case("ANY"))
    }
    /// Finish time of a real, complete run: what best times and averages are built from.
    /// A win by the other player forfeiting isn't a completion, so it never counts.
    pub fn finish_for(&self, uuid: &str) -> Option<u64> {
        if self.is_full_run() { self.completion_for(uuid) } else { None }
    }
    /// "Enter Nether" etc. for rooms that aren't a full run.
    pub fn category_label(&self) -> Option<String> {
        (!self.is_full_run()).then(|| crate::stats::pretty_type(self.category.as_deref().unwrap_or_default()))
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct RankedCasual<T> {
    #[serde(default)]
    pub ranked: Option<T>,
    #[serde(default)]
    pub casual: Option<T>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct StatBlock {
    #[serde(rename = "bestTime", default)]
    pub best_time: RankedCasual<u64>,
    #[serde(rename = "highestWinStreak", default)]
    pub highest_ws: RankedCasual<u32>,
    #[serde(rename = "currentWinStreak", default)]
    pub current_ws: RankedCasual<u32>,
    #[serde(rename = "playedMatches", default)]
    pub played: RankedCasual<u32>,
    #[serde(default)]
    pub playtime: RankedCasual<u64>,
    #[serde(rename = "completionTime", default)]
    pub completion_time: RankedCasual<u64>,
    #[serde(default)]
    pub forfeits: RankedCasual<u32>,
    #[serde(default)]
    pub completions: RankedCasual<u32>,
    #[serde(default)]
    pub wins: RankedCasual<u32>,
    #[serde(default)]
    pub loses: RankedCasual<u32>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct Statistics {
    #[serde(default)]
    pub season: StatBlock,
    #[serde(default)]
    pub total: StatBlock,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct LastResult {
    #[serde(rename = "eloRate", default)]
    pub elo: Option<i32>,
    #[serde(rename = "eloRank", default)]
    pub rank: Option<i32>,
    #[serde(rename = "phasePoint", default)]
    pub phase_points: Option<i32>,
    #[serde(default)]
    pub percentile: Option<f64>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct SeasonResult {
    #[serde(default)]
    pub last: LastResult,
    #[serde(default)]
    pub highest: Option<i32>,
    #[serde(default)]
    pub lowest: Option<i32>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct Timestamps {
    #[serde(rename = "firstOnline", default)]
    pub first_online: Option<i64>,
    #[serde(rename = "lastOnline", default)]
    pub last_online: Option<i64>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct Profile {
    pub uuid: String,
    pub nickname: String,
    #[serde(rename = "eloRate", default)]
    pub elo: Option<i32>,
    #[serde(rename = "eloRank", default)]
    pub rank: Option<i32>,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub statistics: Statistics,
    #[serde(rename = "seasonResult", default)]
    pub season_result: SeasonResult,
    #[serde(default)]
    pub timestamp: Timestamps,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct SeasonInfo {
    pub number: u32,
    #[serde(rename = "startsAt", default)]
    pub starts_at: i64,
    #[serde(rename = "endsAt", default)]
    pub ends_at: i64,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct LbSeasonResult {
    #[serde(rename = "eloRate", default)]
    pub elo: Option<i32>,
    #[serde(rename = "eloRank", default)]
    pub rank: Option<i32>,
    #[serde(rename = "phasePoint", default)]
    pub phase_points: Option<i32>,
    #[serde(default)]
    pub highest: Option<i32>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct LbUser {
    pub uuid: String,
    pub nickname: String,
    #[serde(rename = "eloRate", default)]
    pub elo: Option<i32>,
    #[serde(rename = "eloRank", default)]
    pub rank: Option<i32>,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(rename = "seasonResult", default)]
    pub season_result: LbSeasonResult,
    #[serde(rename = "predPhasePoint", default)]
    pub pred_phase_points: Option<i32>,
}

impl LbUser {
    /// (Elo, rank) at the end of the season a past leaderboard is for. The top-level ones are
    /// always the current season's.
    pub fn standing(&self, past: bool) -> (Option<i32>, Option<i32>) {
        if past { (self.season_result.elo, self.season_result.rank) } else { (self.elo, self.rank) }
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct Leaderboard {
    #[serde(default)]
    pub season: Option<SeasonInfo>,
    #[serde(default)]
    pub users: Vec<LbUser>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct RecordEntry {
    pub rank: u32,
    pub id: u64,
    pub date: i64,
    pub time: u64,
    pub user: Player,
    #[serde(default)]
    pub seed: Option<Seed>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct RaceEntry {
    pub rank: u32,
    pub player: Player,
    pub time: u64,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct WeeklyRace {
    pub id: u32,
    #[serde(rename = "endsAt", default)]
    pub ends_at: i64,
    #[serde(default)]
    pub leaderboard: Vec<RaceEntry>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct LiveTimeline {
    pub time: u64,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct LivePlayerData {
    #[serde(rename = "liveUrl", default)]
    pub live_url: Option<String>,
    #[serde(default)]
    pub timeline: Option<LiveTimeline>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct LiveMatch {
    #[serde(rename = "currentTime", default)]
    pub current_time: u64,
    #[serde(default)]
    pub players: Vec<Player>,
    #[serde(default)]
    pub data: std::collections::HashMap<String, LivePlayerData>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct Live {
    #[serde(default)]
    pub players: u32,
    #[serde(rename = "liveMatches", default)]
    pub matches: Vec<LiveMatch>,
}

/// `/users/{name}/live`: the match the key's owner is in (private rooms at least).
#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct UserLive {
    #[serde(rename = "lastId", default)]
    pub last_id: Option<u64>,
    #[serde(rename = "type", default)]
    pub match_type: Option<u8>,
    /// idle, counting, generate, ready, running or done.
    #[serde(default)]
    pub status: String,
    /// Match time (ms) when asked.
    #[serde(default)]
    pub time: u64,
    #[serde(default)]
    pub players: Vec<Player>,
    #[serde(default)]
    pub timelines: Vec<TimelineEvent>,
    #[serde(default)]
    pub completions: Vec<Completion>,
}

#[cfg(test)]
mod tests {
    #[test]
    fn past_season_standing() {
        let u: super::LbUser = serde_json::from_str(r#"{"uuid":"a","nickname":"lowk3y_","eloRate":2311,"eloRank":37,"seasonResult":{"eloRate":2699,"eloRank":1,"phasePoint":229,"highest":2699}}"#).unwrap();
        assert_eq!(u.standing(true), (Some(2699), Some(1)));
        assert_eq!(u.standing(false), (Some(2311), Some(37)));
    }
}
