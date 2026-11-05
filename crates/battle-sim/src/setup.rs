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

/// An era: which mission a battle plays, the side the human plays and each
/// side's rules (`docs/design/clone-wars.md` section 9). The Clone Wars
/// ([`Era::clone_wars`]) become the default in CW1b; the Galactic Civil
/// War ([`Era::galactic_civil_war`]) is today's game. CW1a only defines
/// these: [`MatchSetup::from_scene`] does not read them yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Era {
    pub name: String,
    /// The mission script (`tat2c_con`).
    pub mission: String,
    /// The side key the human plays (`rep`).
    pub player_side: String,
    /// Each side's rules, by side key.
    pub sides: BTreeMap<String, SideRules>,
}

/// One side's rules in an era.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SideRules {
    /// The name on the score ("Republic", "Separatists").
    pub display: String,
    /// Soldiers on the field.
    pub units: u16,
    /// The classes the side fields, with their shares of its soldiers (the
    /// first is its main class). Squad rules ([`SquadRules::per_squad`])
    /// win over shares.
    pub roster: Vec<RosterEntry>,
    /// Classes to load that the mission does not add (`cis_inf_marine`).
    pub extra_classes: Vec<String>,
    pub squad: SquadRules,
    pub on_zero_health: ZeroHealth,
    /// Seconds between spawn waves (T3).
    pub wave_seconds: f32,
    pub bolts: BoltColours,
}

/// A class and its share of a side's soldiers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RosterEntry(pub String, pub f32);

/// How a side forms its squads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SquadRules {
    /// Soldiers per squad; the last squad takes what is left.
    pub size: u16,
    pub style: SquadStyle,
    /// Classes every squad of at least [`SquadRules::min_for_special`]
    /// soldiers has exactly this many of (one B2 per CIS squad).
    pub per_squad: BTreeMap<String, u16>,
    /// Smaller squads have none of them (all B1).
    pub min_for_special: u16,
    /// At most this many of a class on the field per side (8 B2s).
    pub alive_cap: BTreeMap<String, u16>,
}

/// How a squad moves and fights (the doctrines of `clone-wars.md` 7).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SquadStyle {
    /// Clone fireteams of 4: R1's full behaviour.
    Fireteam,
    /// Droid squads: line advance, volleys, shadow slots behind the B2 (CW2b).
    DroidLine,
}

/// What happens to a soldier at zero health.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ZeroHealth {
    /// Downed and revivable (clones; T3).
    Downed,
    /// Destroyed for good (droids).
    Destroyed,
}

/// How bolts are coloured.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BoltColours {
    /// By team, as today (the GCW era).
    Team,
    /// By the shooter's ordnance (Republic blue, CIS red).
    Ordnance,
}

impl Era {
    /// The Clone Wars on Mos Eisley (`clone-wars.md` 4.1 and 9): 24 clones
    /// in fireteams of 4 against 30 droids in squads of 5, one B2 in each.
    pub fn clone_wars() -> Era {
        let rep = SideRules {
            display: "Republic".into(),
            units: 24,
            roster: vec![RosterEntry("rep_inf_ep3_rifleman".into(), 1.0)],
            extra_classes: vec![],
            squad: SquadRules {
                size: 4,
                style: SquadStyle::Fireteam,
                per_squad: BTreeMap::new(),
                min_for_special: 4,
                alive_cap: BTreeMap::new(),
            },
            on_zero_health: ZeroHealth::Downed,
            wave_seconds: 12.0,
            bolts: BoltColours::Ordnance,
        };
        let cis = SideRules {
            display: "Separatists".into(),
            units: 30,
            roster: vec![RosterEntry("cis_inf_marine".into(), 0.8), RosterEntry("cis_inf_rifleman".into(), 0.2)],
            extra_classes: vec!["cis_inf_marine".into()],
            squad: SquadRules {
                size: 5,
                style: SquadStyle::DroidLine,
                per_squad: BTreeMap::from([("cis_inf_rifleman".into(), 1)]),
                min_for_special: 4,
                alive_cap: BTreeMap::from([("cis_inf_rifleman".into(), 8)]),
            },
            on_zero_health: ZeroHealth::Destroyed,
            wave_seconds: 15.0,
            bolts: BoltColours::Ordnance,
        };
        Era {
            name: "Clone Wars".into(),
            mission: "tat2c_con".into(),
            player_side: "rep".into(),
            sides: BTreeMap::from([("rep".into(), rep), ("cis".into(), cis)]),
        }
    }

    /// Today's game: `tat2g_con`, the human with the Empire, one rifleman
    /// class a side, 28 a side in fireteams of 4, bolts by team.
    pub fn galactic_civil_war() -> Era {
        let side = |display: &str, class: &str| SideRules {
            display: display.into(),
            units: 28,
            roster: vec![RosterEntry(class.into(), 1.0)],
            extra_classes: vec![],
            squad: SquadRules {
                size: 4,
                style: SquadStyle::Fireteam,
                per_squad: BTreeMap::new(),
                min_for_special: 4,
                alive_cap: BTreeMap::new(),
            },
            on_zero_health: ZeroHealth::Downed,
            wave_seconds: 12.0,
            bolts: BoltColours::Team,
        };
        Era {
            name: "Galactic Civil War".into(),
            mission: "tat2g_con".into(),
            player_side: HUMAN_SIDE.into(),
            sides: BTreeMap::from([
                ("imp".into(), side("Empire", "imp_inf_rifleman")),
                ("all".into(), side("Rebels", "all_inf_rifleman")),
            ]),
        }
    }

    /// The rules of a side (case-insensitive key).
    pub fn side(&self, key: &str) -> Option<&SideRules> {
        self.sides.get(&key.to_ascii_lowercase())
    }

    /// Every extra class any side loads.
    pub fn extra_classes(&self) -> Vec<&str> {
        self.sides.values().flat_map(|s| s.extra_classes.iter().map(String::as_str)).collect()
    }
}

impl SideRules {
    /// The side's main class: the first of its roster.
    pub fn main_class(&self) -> Option<&str> {
        self.roster.first().map(|r| r.0.as_str())
    }

    /// The squads `units` soldiers form, each a list of classes: squads of
    /// [`SquadRules::size`] (the last takes the rest); every squad of at
    /// least [`SquadRules::min_for_special`] gets its [`SquadRules::per_squad`]
    /// classes while their [`SquadRules::alive_cap`] allows, and the main
    /// class fills the rest (`clone-wars.md` 4.1: one B2 per squad of 4 or
    /// 5, never more; smaller squads all B1; at most 8 B2s).
    pub fn squads(&self, units: u16) -> Vec<Vec<String>> {
        let Some(main) = self.main_class() else { return Vec::new() };
        let size = self.squad.size.max(1);
        let mut used: BTreeMap<&str, u16> = BTreeMap::new();
        let mut out = Vec::new();
        let mut left = units;
        while left > 0 {
            let n = left.min(size);
            left -= n;
            let mut squad: Vec<String> = Vec::with_capacity(usize::from(n));
            if n >= self.squad.min_for_special {
                for (class, &count) in &self.squad.per_squad {
                    for _ in 0..count {
                        let cap = self.squad.alive_cap.get(class).copied().unwrap_or(u16::MAX);
                        let u = used.entry(class.as_str()).or_insert(0);
                        if *u < cap && squad.len() < usize::from(n) {
                            *u += 1;
                            squad.push(class.clone());
                        }
                    }
                }
            }
            while squad.len() < usize::from(n) {
                squad.insert(0, main.to_owned());
            }
            out.push(squad);
        }
        out
    }

    /// Soldiers per class for `units`, from [`SideRules::squads`], in roster
    /// order.
    pub fn class_counts(&self, units: u16) -> Vec<(String, u16)> {
        let squads = self.squads(units);
        let count = |c: &str| squads.iter().flatten().filter(|x| x.as_str() == c).count() as u16;
        let mut out: Vec<(String, u16)> = self.roster.iter().map(|r| (r.0.clone(), count(&r.0))).collect();
        out.retain(|(_, n)| *n > 0);
        out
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
    fn the_clone_wars_era_fields_one_b2_per_squad() {
        let era = Era::clone_wars();
        assert_eq!((era.mission.as_str(), era.player_side.as_str()), ("tat2c_con", "rep"));
        assert_eq!(era.extra_classes(), ["cis_inf_marine"]);
        let (rep, cis) = (era.side("rep").unwrap(), era.side("CIS").unwrap());
        assert_eq!((rep.units, cis.units), (24, 30));
        assert_eq!((rep.on_zero_health, cis.on_zero_health), (ZeroHealth::Downed, ZeroHealth::Destroyed));
        assert_eq!((rep.wave_seconds, cis.wave_seconds), (12.0, 15.0));
        // 24 clones: six fireteams of four.
        let teams = rep.squads(rep.units);
        assert_eq!(teams.len(), 6);
        assert!(teams.iter().all(|t| t.len() == 4 && t.iter().all(|c| c == "rep_inf_ep3_rifleman")));
        // 30 droids: six squads of 4 B1 and 1 B2 (24 and 6).
        let squads = cis.squads(cis.units);
        assert_eq!(squads.len(), 6);
        for s in &squads {
            assert_eq!(s.len(), 5);
            assert_eq!(s.iter().filter(|c| *c == "cis_inf_rifleman").count(), 1);
        }
        assert_eq!(cis.class_counts(30), [("cis_inf_marine".to_owned(), 24), ("cis_inf_rifleman".to_owned(), 6)]);
        // The headcount sweep (24 / 28 / 34): a last squad under 4 is all
        // B1; never more than one B2 a squad; at most 8.
        assert_eq!(cis.class_counts(24), [("cis_inf_marine".to_owned(), 19), ("cis_inf_rifleman".to_owned(), 5)]);
        assert_eq!(cis.class_counts(28), [("cis_inf_marine".to_owned(), 23), ("cis_inf_rifleman".to_owned(), 5)]);
        assert_eq!(cis.class_counts(34), [("cis_inf_marine".to_owned(), 27), ("cis_inf_rifleman".to_owned(), 7)]);
        assert_eq!(cis.class_counts(50), [("cis_inf_marine".to_owned(), 42), ("cis_inf_rifleman".to_owned(), 8)]);
        assert_eq!(cis.squads(3), [vec!["cis_inf_marine".to_owned(); 3]]);
        assert!(cis.squads(0).is_empty());
    }

    #[test]
    fn the_galactic_civil_war_era_is_todays_game() {
        let era = Era::galactic_civil_war();
        assert_eq!((era.mission.as_str(), era.player_side.as_str()), ("tat2g_con", HUMAN_SIDE));
        assert!(era.extra_classes().is_empty());
        for (key, class) in [("imp", "imp_inf_rifleman"), ("all", "all_inf_rifleman")] {
            let s = era.side(key).unwrap();
            assert_eq!((s.units, s.main_class(), s.bolts), (28, Some(class), BoltColours::Team));
            assert_eq!(s.class_counts(28), [(class.to_owned(), 28)]);
        }
        // The setup the arena and the missions build today does not read
        // eras yet: the CW arena still picks the first rifleman class.
        let scene = battle_scene::test_arena_cw();
        let s = MatchSetup::from_scene(&scene, &MatchOverrides::default(), true).unwrap();
        assert_eq!(
            (s.teams[0].class.as_str(), s.teams[1].class.as_str()),
            ("rep_inf_ep3_rifleman", "cis_inf_rifleman")
        );
        assert_eq!(s.human, Some(TeamId::ONE), "no imp side: team 1");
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
