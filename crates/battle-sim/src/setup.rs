//! What a match is: the two teams (side, class, units on the field,
//! tickets, bot difficulty), who the human plays, the seed, and the knobs
//! of the simulation itself. [`MatchSetup::from_scene`] reads the mission's
//! numbers (28 units and 150 tickets per side on tat2g_con) and applies
//! the command line's [`MatchOverrides`].
//!
//! Both command lines (`battle` and `battle-lab`) parse the same override
//! syntax: `--units 20` sets both teams, `--units imp=20,all=28` sets them
//! by side key (or team number: `1=20,2=28`).

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use battle_scene::BattleScene;
use serde::{Deserialize, Serialize};

use crate::ids::TeamId;

/// Bot skill. It changes reaction, aim error, tracking and decision
/// quality, never what a bot can perceive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Difficulty {
    Easy,
    #[default]
    Normal,
    Hard,
    Elite,
}

impl Difficulty {
    pub const ALL: [Difficulty; 4] = [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard, Difficulty::Elite];

    pub fn name(self) -> &'static str {
        match self {
            Difficulty::Easy => "easy",
            Difficulty::Normal => "normal",
            Difficulty::Hard => "hard",
            Difficulty::Elite => "elite",
        }
    }
}

impl fmt::Display for Difficulty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Difficulty {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Difficulty::ALL
            .into_iter()
            .find(|d| d.name().eq_ignore_ascii_case(s.trim()))
            .ok_or_else(|| format!("unknown difficulty {s:?} (easy, normal, hard, elite)"))
    }
}

/// A value for both teams, per side, or both (per side wins).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamOverride<T> {
    pub both: Option<T>,
    /// Lowercase side key (`imp`, `all`) or team number (`1`, `2`).
    pub sides: BTreeMap<String, T>,
}

impl<T> Default for TeamOverride<T> {
    fn default() -> Self {
        TeamOverride { both: None, sides: BTreeMap::new() }
    }
}

impl<T> TeamOverride<T> {
    pub fn is_empty(&self) -> bool {
        self.both.is_none() && self.sides.is_empty()
    }
}

impl<T: Clone> TeamOverride<T> {
    /// The value for a team with side key `side` and number `team`.
    pub fn get(&self, side: &str, team: TeamId) -> Option<T> {
        self.sides
            .get(&side.to_ascii_lowercase())
            .or_else(|| self.sides.get(&team.0.to_string()))
            .or(self.both.as_ref())
            .cloned()
    }
}

impl<T: FromStr> FromStr for TeamOverride<T>
where
    T::Err: fmt::Display,
{
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let mut out = TeamOverride::default();
        for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            match part.split_once('=') {
                Some((side, v)) => {
                    let v = v.trim().parse::<T>().map_err(|e| format!("{part:?}: {e}"))?;
                    out.sides.insert(side.trim().to_ascii_lowercase(), v);
                }
                None => out.both = Some(part.parse::<T>().map_err(|e| format!("{part:?}: {e}"))?),
            }
        }
        if out.is_empty() {
            return Err("empty value".into());
        }
        Ok(out)
    }
}

/// What the command line changes about a match.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MatchOverrides {
    /// Soldiers on the field per team (the human counts).
    pub units: TeamOverride<u16>,
    /// Starting tickets per team.
    pub tickets: TeamOverride<u16>,
    pub difficulty: TeamOverride<Difficulty>,
    pub seed: Option<u64>,
    /// Seconds; `None` keeps the mission's limit (none on tat2g_con).
    pub time_limit: Option<f32>,
}

/// One team of a match.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TeamSetup {
    pub team: TeamId,
    /// Side key (`imp`, `all`).
    pub side: String,
    /// Team name for the HUD (`imp`).
    pub name: String,
    /// The soldier class every member plays (`imp_inf_rifleman`).
    pub class: String,
    /// Soldiers on the field at once, the human included.
    pub units: u16,
    pub tickets: u16,
    pub difficulty: Difficulty,
    /// `SetTeamAggressiveness`, when the mission sets it.
    pub aggressiveness: Option<f32>,
}

/// A whole match: teams, the human's team and the seed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatchSetup {
    pub mission: String,
    /// Team 1 then team 2.
    pub teams: [TeamSetup; 2],
    /// The team the human plays on; `None` when every soldier is a bot.
    pub human: Option<TeamId>,
    pub seed: u64,
    /// Seconds; the match ends in a draw (or on tickets) after it.
    pub time_limit: Option<f32>,
}

/// Why a match cannot be set up.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SetupError {
    #[error("mission {mission} has no team {team}")]
    NoTeam { mission: String, team: u8 },
    #[error("team {team} has no soldier class")]
    NoClass { team: u8 },
}

/// The side the human plays by default: the Empire.
pub const HUMAN_SIDE: &str = "imp";

impl MatchSetup {
    /// The mission's teams 1 and 2 with their first rifleman class (or
    /// first class), unit count and tickets, then the overrides. `human`
    /// puts the human on the `imp` side (team 1 when no team has that
    /// side).
    pub fn from_scene(scene: &BattleScene, o: &MatchOverrides, human: bool) -> Result<MatchSetup, SetupError> {
        let team = |n: u8| -> Result<TeamSetup, SetupError> {
            let id = TeamId(n);
            let t = scene
                .team(i32::from(n))
                .ok_or_else(|| SetupError::NoTeam { mission: scene.mission.clone(), team: n })?;
            let side = t.side.clone().or_else(|| t.name.clone()).unwrap_or_else(|| n.to_string()).to_ascii_lowercase();
            let class = t
                .classes
                .iter()
                .map(|c| c.class.to_ascii_lowercase())
                .find(|c| c.contains("_inf_rifleman"))
                .or_else(|| t.classes.first().map(|c| c.class.to_ascii_lowercase()))
                .ok_or(SetupError::NoClass { team: n })?;
            let clamp = |v: i32, fallback: u16| u16::try_from(v).ok().filter(|&v| v > 0).unwrap_or(fallback);
            Ok(TeamSetup {
                team: id,
                name: t.name.clone().unwrap_or_else(|| side.clone()),
                class,
                units: o.units.get(&side, id).unwrap_or(clamp(t.units, 16)).max(1),
                // A team with no tickets would play on until its first death.
                tickets: o.tickets.get(&side, id).unwrap_or(clamp(t.tickets, 100)).max(1),
                difficulty: o.difficulty.get(&side, id).unwrap_or_default(),
                aggressiveness: t.aggressiveness,
                side,
            })
        };
        let teams = [team(1)?, team(2)?];
        let human = human.then(|| teams.iter().find(|t| t.side == HUMAN_SIDE).map_or(TeamId::ONE, |t| t.team));
        let limit = (scene.conquest.time_limit > 0.0).then_some(scene.conquest.time_limit);
        Ok(MatchSetup {
            mission: scene.mission.clone(),
            teams,
            human,
            seed: o.seed.unwrap_or(1),
            time_limit: o.time_limit.or(limit),
        })
    }

    /// The setup of a team.
    pub fn team(&self, team: TeamId) -> &TeamSetup {
        &self.teams[team.slot()]
    }
}

/// How hitboxes are posed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HitboxMode {
    /// Capsules fitted to the animated skeleton (the class rig), as the
    /// app shows them.
    #[default]
    Rig,
    /// The fixed mannequin layout (faster, for quick headless sweeps).
    Mannequin,
}

/// Knobs of the simulation, not of the match.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatchConfig {
    /// Fixed steps per second (120, as the app).
    pub tick_hz: u32,
    /// Worker threads for the parallel phases; 0 runs them inline. The
    /// result is the same for any value.
    pub threads: usize,
    pub hitboxes: HitboxMode,
    /// Animate and pose hitboxes every this many ticks (1 in the app).
    pub anim_every: u32,
    pub friendly_fire: bool,
    /// Keep every soldier's inputs for replays.
    pub record_inputs: bool,
}

impl Default for MatchConfig {
    fn default() -> Self {
        MatchConfig {
            tick_hz: 120,
            threads: 0,
            hitboxes: HitboxMode::Rig,
            anim_every: 1,
            friendly_fire: false,
            record_inputs: false,
        }
    }
}

impl MatchConfig {
    /// Seconds per tick.
    pub fn dt(&self) -> f32 {
        1.0 / self.tick_hz.clamp(10, 1000) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_parse_for_both_teams_or_by_side() {
        let o: TeamOverride<u16> = "20".parse().unwrap();
        assert_eq!(o.get("imp", TeamId::ONE), Some(20));
        let o: TeamOverride<u16> = "imp=20, all=28".parse().unwrap();
        assert_eq!(o.get("imp", TeamId::ONE), Some(20));
        assert_eq!(o.get("ALL", TeamId::TWO), Some(28));
        let o: TeamOverride<u16> = "10,2=5".parse().unwrap();
        assert_eq!(o.get("imp", TeamId::ONE), Some(10));
        assert_eq!(o.get("all", TeamId::TWO), Some(5));
        let d: TeamOverride<Difficulty> = "imp=hard,all=easy".parse().unwrap();
        assert_eq!(d.get("imp", TeamId::ONE), Some(Difficulty::Hard));
        assert!("".parse::<TeamOverride<u16>>().is_err());
        assert!("imp=x".parse::<TeamOverride<u16>>().is_err());
        assert!("expert".parse::<Difficulty>().is_err());
    }

    #[test]
    fn the_test_arena_sets_up_with_its_own_numbers() {
        let scene = battle_scene::test_arena();
        let s = MatchSetup::from_scene(&scene, &MatchOverrides::default(), true).unwrap();
        assert_eq!(s.teams[0].class, "imp_inf_rifleman");
        assert_eq!(s.teams[1].class, "all_inf_rifleman");
        assert_eq!((s.teams[0].units, s.teams[0].tickets), (8, 50));
        assert_eq!(s.human, Some(TeamId::ONE));
        let o = MatchOverrides { tickets: "all=10".parse().unwrap(), ..Default::default() };
        let s = MatchSetup::from_scene(&scene, &o, false).unwrap();
        assert_eq!((s.teams[0].tickets, s.teams[1].tickets), (50, 10));
        assert_eq!(s.human, None);
    }
}
