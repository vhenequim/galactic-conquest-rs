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
    /// Every soldier of a team plays this class (duels and probes), by side
    /// key or team number.
    pub class: TeamOverride<String>,
    /// The two teams start from each other's posts ([`MatchSetup::swap_posts`]).
    pub swap_posts: bool,
}

/// One team of a match.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TeamSetup {
    pub team: TeamId,
    /// Side key (`imp`, `all`).
    pub side: String,
    /// Team name for the HUD (`imp`).
    pub name: String,
    /// The team's main class (`imp_inf_rifleman`): what every soldier plays
    /// when [`TeamSetup::classes`] is empty, and the human's class.
    pub class: String,
    /// One class per soldier slot, in soldier order (the Clone Wars CIS:
    /// `[B1, B1, B1, B1, B2]` per squad); empty when every soldier plays
    /// [`TeamSetup::class`]. See [`MatchSetup::class_of`].
    #[serde(default)]
    pub classes: Vec<String>,
    /// Bots per squad (the AI chunks the team's bots by it): 4, the CIS 5.
    #[serde(default = "default_squad_size")]
    pub squad_size: u16,
    /// The name on the score ("Republic"); `None` shows the side's name.
    #[serde(default)]
    pub display: Option<String>,
    /// Soldiers on the field at once, the human included.
    pub units: u16,
    pub tickets: u16,
    pub difficulty: Difficulty,
    /// `SetTeamAggressiveness`, when the mission sets it.
    pub aggressiveness: Option<f32>,
    /// What happens at zero health (T3): the era side's rule; `Destroyed`
    /// on the era-less path ([`MatchSetup::from_scene`]).
    #[serde(default = "default_zero_health")]
    pub zero_health: ZeroHealth,
    /// How the dead come back (T3): the era side's waves; the individual
    /// wait (`conquest.respawn_wait`) on the era-less path.
    #[serde(default)]
    pub respawn: Respawn,
    /// The classes a human may pick on the spawn screen, with their limits
    /// (S3; empty: no pick, the team's main class).
    #[serde(default)]
    pub menu: Vec<MenuEntry>,
}

fn default_zero_health() -> ZeroHealth {
    ZeroHealth::Destroyed
}

/// How a team's dead come back (T3, `docs/design/s3-classes.md` 1.2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Respawn {
    /// Each soldier `conquest.respawn_wait` seconds after its death (S2).
    #[default]
    Individual,
    /// Everyone ready at the team's next wave: every `seconds` from the
    /// start of the match.
    Waves { seconds: f32 },
}

impl Respawn {
    /// The tick of the first wave at or after `from` (a wave is `k x seconds`
    /// from tick 0, k >= 1); `None` for [`Respawn::Individual`].
    pub fn wave_at_or_after(self, from: crate::ids::Tick, dt: f32) -> Option<crate::ids::Tick> {
        let Respawn::Waves { seconds } = self else { return None };
        let period = ((seconds / dt).round() as crate::ids::Tick).max(1);
        Some(from.div_ceil(period).max(1) * period)
    }
}

/// A class on a side's spawn menu and how many of the side may play it at
/// once (`None`: no limit). `("rep_inf_ep3_sniper", Some(3))`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MenuEntry(pub String, pub Option<u16>);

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
    /// The era's name ("Clone Wars") when set up from one
    /// ([`MatchSetup::from_era`]); `None` for [`MatchSetup::from_scene`].
    #[serde(default)]
    pub era: Option<String>,
    /// The teams start from each other's posts: a post team 1 owns at the
    /// start goes to team 2 and the reverse. Team numbers, classes and
    /// spawn rules stay (the lab runs both post sets).
    #[serde(default)]
    pub swap_posts: bool,
}

fn default_squad_size() -> u16 {
    4
}

/// Why a match cannot be set up.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SetupError {
    #[error("mission {mission} has no team {team}")]
    NoTeam { mission: String, team: u8 },
    #[error("team {team} has no soldier class")]
    NoClass { team: u8 },
    #[error("era {era} has no rules for side {side} (team {team})")]
    NoSide { era: String, side: String, team: u8 },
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
            let class = o
                .class
                .get(&side, id)
                .map(|c| c.to_ascii_lowercase())
                .or_else(|| {
                    t.classes
                        .iter()
                        .map(|c| c.class.to_ascii_lowercase())
                        .find(|c| c.contains("_inf_rifleman"))
                        .or_else(|| t.classes.first().map(|c| c.class.to_ascii_lowercase()))
                })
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
                classes: Vec::new(),
                squad_size: default_squad_size(),
                display: None,
                zero_health: ZeroHealth::Destroyed,
                respawn: Respawn::Individual,
                menu: Vec::new(),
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
            era: None,
            swap_posts: o.swap_posts,
        })
    }

    /// The mission's teams 1 and 2 under `era`'s rules (`clone-wars.md` 4.1
    /// and 9): each team's side finds its rules by side key; its units are
    /// the override's, else the era's; its tickets the override's, else the
    /// mission's; one class per soldier from the side's squads
    /// ([`SideRules::squads`]: the CIS `[B1, B1, B1, B1, B2]` per squad of
    /// 5), or every soldier the override's class. `human` puts the human on
    /// the era's player side as soldier 0, playing the side's main class.
    /// [`MatchSetup::from_scene`] stays the GCW path; this one is new code
    /// beside it.
    pub fn from_era(scene: &BattleScene, era: &Era, o: &MatchOverrides, human: bool) -> Result<MatchSetup, SetupError> {
        let player = era.player_side.to_ascii_lowercase();
        let team = |n: u8| -> Result<TeamSetup, SetupError> {
            let id = TeamId(n);
            let t = scene
                .team(i32::from(n))
                .ok_or_else(|| SetupError::NoTeam { mission: scene.mission.clone(), team: n })?;
            let side = scene_side(t, n);
            let rules = era.side(&side).ok_or_else(|| SetupError::NoSide {
                era: era.name.clone(),
                side: side.clone(),
                team: n,
            })?;
            let clamp = |v: i32, fallback: u16| u16::try_from(v).ok().filter(|&v| v > 0).unwrap_or(fallback);
            let units = o.units.get(&side, id).unwrap_or(rules.units).max(1);
            let (class, mut classes) = match o.class.get(&side, id).map(|c| c.to_ascii_lowercase()) {
                Some(c) => (c.clone(), vec![c; usize::from(units)]),
                None => {
                    let main = rules.main_class().ok_or(SetupError::NoClass { team: n })?.to_ascii_lowercase();
                    let classes: Vec<String> =
                        rules.squads(units).concat().into_iter().map(|c| c.to_ascii_lowercase()).collect();
                    (main, classes)
                }
            };
            // The human (soldier 0 of the player's side) plays the main class.
            if human
                && side == player
                && let Some(first) = classes.first_mut()
            {
                first.clone_from(&class);
            }
            Ok(TeamSetup {
                team: id,
                name: t.name.clone().unwrap_or_else(|| side.clone()),
                class,
                classes,
                squad_size: rules.squad.size.max(1),
                display: Some(rules.display.clone()),
                units,
                tickets: o.tickets.get(&side, id).unwrap_or(clamp(t.tickets, 100)).max(1),
                difficulty: o.difficulty.get(&side, id).unwrap_or_default(),
                aggressiveness: t.aggressiveness,
                zero_health: rules.on_zero_health,
                respawn: if rules.wave_seconds > 0.0 {
                    Respawn::Waves { seconds: rules.wave_seconds }
                } else {
                    Respawn::Individual
                },
                menu: rules
                    .menu
                    .iter()
                    .map(|m| MenuEntry(m.0.to_ascii_lowercase(), m.1))
                    .filter(|_| o.class.get(&side, id).is_none())
                    .collect(),
                side,
            })
        };
        let teams = [team(1)?, team(2)?];
        let human = human.then(|| teams.iter().find(|t| t.side == player).map_or(TeamId::ONE, |t| t.team));
        let limit = (scene.conquest.time_limit > 0.0).then_some(scene.conquest.time_limit);
        Ok(MatchSetup {
            mission: scene.mission.clone(),
            teams,
            human,
            seed: o.seed.unwrap_or(1),
            time_limit: o.time_limit.or(limit),
            era: Some(era.name.clone()),
            swap_posts: o.swap_posts,
        })
    }

    /// The setup of a team.
    pub fn team(&self, team: TeamId) -> &TeamSetup {
        &self.teams[team.slot()]
    }

    /// The class soldier `n` of `team` plays: its slot in
    /// [`TeamSetup::classes`], else the team's main class.
    pub fn class_of(&self, team: TeamId, n: usize) -> &str {
        let t = self.team(team);
        t.classes.get(n).unwrap_or(&t.class)
    }

    /// The match's classes: team 1's distinct classes in soldier order, then
    /// team 2's. Never merged across teams, so a GCW setup gives
    /// `[imp_inf_rifleman, all_inf_rifleman]` (indices 0 and 1, one per
    /// team, as before CW1b) and a Clone Wars one `[clone, B1, B2]`.
    /// `Soldier::class` indexes it ([`MatchSetup::class_index`]).
    pub fn class_names(&self) -> Vec<String> {
        self.teams.iter().flat_map(|t| self.team_classes(t.team)).map(str::to_owned).collect()
    }

    /// The index in [`MatchSetup::class_names`] of the class soldier `n` of
    /// `team` plays.
    pub fn class_index(&self, team: TeamId, n: usize) -> usize {
        let before: usize = self.teams[..team.slot()].iter().map(|t| self.team_classes(t.team).len()).sum();
        let mine = self.class_of(team, n);
        before + self.team_classes(team).iter().position(|c| *c == mine).unwrap_or(0)
    }

    /// One team's distinct classes in soldier order, then the menu's classes
    /// no soldier starts with (S3), so indices of the soldiers' classes never
    /// move.
    fn team_classes(&self, team: TeamId) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for n in 0..usize::from(self.team(team).units).max(1) {
            let c = self.class_of(team, n);
            if !out.contains(&c) {
                out.push(c);
            }
        }
        for m in &self.team(team).menu {
            if !out.contains(&m.0.as_str()) {
                out.push(&m.0);
            }
        }
        out
    }

    /// The index in [`MatchSetup::class_names`] of `class` on `team`'s side
    /// (`None`: the team does not play it).
    pub fn class_index_of(&self, team: TeamId, class: &str) -> Option<usize> {
        let before: usize = self.teams[..team.slot()].iter().map(|t| self.team_classes(t.team).len()).sum();
        let class = class.to_ascii_lowercase();
        self.team_classes(team).iter().position(|c| *c == class).map(|i| before + i)
    }

    /// The menu limit of `class` on `team` (`Some(None)`: on the menu with no
    /// limit; `None`: not on the menu).
    pub fn menu_limit(&self, team: TeamId, class: &str) -> Option<Option<u16>> {
        self.team(team).menu.iter().find(|m| m.0.eq_ignore_ascii_case(class)).map(|m| m.1)
    }
}

/// A scene team's side key, lowercase: its side, else its name, else its
/// number (as [`MatchSetup::from_scene`] reads it).
fn scene_side(t: &battle_scene::Team, n: u8) -> String {
    t.side.clone().or_else(|| t.name.clone()).unwrap_or_else(|| n.to_string()).to_ascii_lowercase()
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
/// ([`Era::clone_wars`]) are the default from CW1b; the Galactic Civil War
/// ([`Era::galactic_civil_war`]) is the game before them.
/// [`MatchSetup::from_era`] sets a match up from one;
/// [`MatchSetup::from_scene`] stays the era-less GCW path.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Era {
    pub name: String,
    /// The mission script (`tat2c_con`).
    pub mission: String,
    /// The side key the human plays (`rep`).
    pub player_side: String,
    /// How hitboxes are fitted: the Clone Wars to each model, the GCW equal.
    #[serde(default)]
    pub hitboxes: HitboxFit,
    /// Extra droids on the CIS when a human plays, per level (easy, normal,
    /// hard, elite). Zeros: reserved for gate C2 (CW2a).
    #[serde(default)]
    pub player_bonus: [u16; 4],
    /// Each side's rules, by side key.
    pub sides: BTreeMap<String, SideRules>,
}

/// How an era fits its classes' hitboxes (`clone-wars.md` 5.3 and 9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HitboxFit {
    /// The same human-shaped hitboxes on every body (the GCW era).
    #[default]
    Equal,
    /// Each class's hitboxes follow its own visible model (the Clone Wars).
    Model,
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
    /// Seconds between spawn waves (T3); 0: the individual wait.
    pub wave_seconds: f32,
    pub bolts: BoltColours,
    /// The classes a human may pick, with limits (S3; empty: none).
    #[serde(default)]
    pub menu: Vec<MenuEntry>,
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
    /// S3: classes given to some squads only, in this order after the main
    /// class and before [`SquadRules::per_squad`]'s: a class and the squad
    /// indices (0-based) that get one. Empty before S3.
    #[serde(default)]
    pub slots: Vec<SlotRule>,
}

/// One class given to the listed squads (S3): `("rep_inf_ep3_sniper", [0, 3])`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlotRule(pub String, pub Vec<u16>);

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
    /// in fireteams of 4 against 25 droids in squads of 5, one B2 in each
    /// (the headcount gate C1 picked from the sweep, balance step 3).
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
                slots: vec![],
            },
            on_zero_health: ZeroHealth::Downed,
            wave_seconds: 12.0,
            bolts: BoltColours::Ordnance,
            menu: vec![],
        };
        let cis = SideRules {
            display: "Separatists".into(),
            units: 25,
            roster: vec![RosterEntry("cis_inf_marine".into(), 0.8), RosterEntry("cis_inf_rifleman".into(), 0.2)],
            extra_classes: vec!["cis_inf_marine".into()],
            squad: SquadRules {
                size: 5,
                style: SquadStyle::DroidLine,
                per_squad: BTreeMap::from([("cis_inf_rifleman".into(), 1)]),
                min_for_special: 4,
                alive_cap: BTreeMap::from([("cis_inf_rifleman".into(), 8)]),
                slots: vec![],
            },
            on_zero_health: ZeroHealth::Destroyed,
            wave_seconds: 15.0,
            bolts: BoltColours::Ordnance,
            menu: vec![],
        };
        Era {
            name: "Clone Wars".into(),
            mission: "tat2c_con".into(),
            player_side: "rep".into(),
            hitboxes: HitboxFit::Model,
            player_bonus: [0; 4],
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
                slots: vec![],
            },
            on_zero_health: ZeroHealth::Downed,
            wave_seconds: 12.0,
            bolts: BoltColours::Team,
            menu: vec![],
        };
        Era {
            name: "Galactic Civil War".into(),
            mission: "tat2g_con".into(),
            player_side: HUMAN_SIDE.into(),
            hitboxes: HitboxFit::Equal,
            player_bonus: [0; 4],
            sides: BTreeMap::from([
                ("imp".into(), side("Empire", "imp_inf_rifleman")),
                ("all".into(), side("Rebels", "all_inf_rifleman")),
            ]),
        }
    }

    /// The Clone Wars with the S3 classes (`docs/design/s3-classes.md` 1.7),
    /// `--era cw-s3` while S3 is built; integration makes it the default
    /// `cw`. The same 24 against 25 as [`Era::clone_wars`], now per fireteam
    /// `[rifleman, rifleman, engineer-medic, X]` (X: sniper in fireteams 1
    /// and 4, heavy in 2, 3 and 5, rifleman in 6) and per CIS squad
    /// `[B1, B1, B1 engineer, X, B2]` (X: rocketeer in squads 1, 3 and 5,
    /// sniper in 2 and 4). Menu limits are the composition plus one, so the
    /// human may always take any clone class without a bot giving way.
    pub fn clone_wars_s3() -> Era {
        let mut era = Era::clone_wars();
        era.name = "Clone Wars S3".into();
        let rep = era.sides.get_mut("rep").expect("the Republic");
        rep.roster = vec![
            RosterEntry("rep_inf_ep3_rifleman".into(), 0.54),
            RosterEntry("rep_inf_ep3_engineer".into(), 0.25),
            RosterEntry("rep_inf_ep3_sniper".into(), 0.08),
            RosterEntry("rep_inf_ep3_rocketeer".into(), 0.13),
        ];
        rep.squad.slots = vec![
            SlotRule("rep_inf_ep3_engineer".into(), vec![0, 1, 2, 3, 4, 5]),
            SlotRule("rep_inf_ep3_sniper".into(), vec![0, 3]),
            SlotRule("rep_inf_ep3_rocketeer".into(), vec![1, 2, 4]),
        ];
        rep.menu = vec![
            MenuEntry("rep_inf_ep3_rifleman".into(), None),
            MenuEntry("rep_inf_ep3_engineer".into(), Some(7)),
            MenuEntry("rep_inf_ep3_sniper".into(), Some(3)),
            MenuEntry("rep_inf_ep3_rocketeer".into(), Some(4)),
        ];
        let cis = era.sides.get_mut("cis").expect("the CIS");
        cis.roster = vec![
            RosterEntry("cis_inf_marine".into(), 0.4),
            RosterEntry("cis_inf_rifleman".into(), 0.2),
            RosterEntry("cis_inf_engineer".into(), 0.2),
            RosterEntry("cis_inf_rocketeer".into(), 0.12),
            RosterEntry("cis_inf_sniper".into(), 0.08),
        ];
        cis.squad.slots = vec![
            SlotRule("cis_inf_engineer".into(), vec![0, 1, 2, 3, 4]),
            SlotRule("cis_inf_rocketeer".into(), vec![0, 2, 4]),
            SlotRule("cis_inf_sniper".into(), vec![1, 3]),
        ];
        cis.menu = vec![
            MenuEntry("cis_inf_marine".into(), None),
            MenuEntry("cis_inf_engineer".into(), Some(6)),
            MenuEntry("cis_inf_rocketeer".into(), Some(4)),
            MenuEntry("cis_inf_sniper".into(), Some(3)),
            // Bots only (the squads place them; 8 alive at most).
            MenuEntry("cis_inf_rifleman".into(), Some(0)),
        ];
        era
    }

    /// A built-in era by key: `cw` (or its name, "Clone Wars"), `cw-s3`
    /// ("Clone Wars S3") or `gcw` ("Galactic Civil War"), case-insensitive.
    /// The app's era files (`crates/battle/assets/eras`) hold the same
    /// values.
    pub fn named(key: &str) -> Option<Era> {
        let k = key.trim().to_ascii_lowercase().replace(['_', '-'], " ");
        match k.as_str() {
            "cw" | "clone wars" => Some(Era::clone_wars()),
            "cw s3" | "clone wars s3" => Some(Era::clone_wars_s3()),
            "gcw" | "galactic civil war" => Some(Era::galactic_civil_war()),
            _ => None,
        }
    }

    /// The built-in era made for `mission` (`tat2c_con` is the Clone Wars,
    /// `tat2g_con` the GCW), case-insensitive.
    pub fn for_mission(mission: &str) -> Option<Era> {
        [Era::clone_wars(), Era::galactic_civil_war()].into_iter().find(|e| e.mission.eq_ignore_ascii_case(mission))
    }

    /// True when every side of this era is the side of the scene's team 1
    /// or 2, so [`MatchSetup::from_era`] can set the scene up.
    pub fn fits(&self, scene: &BattleScene) -> bool {
        let sides: Vec<String> = (1..=2u8).filter_map(|n| scene.team(i32::from(n)).map(|t| scene_side(t, n))).collect();
        !self.sides.is_empty() && self.sides.keys().all(|k| sides.iter().any(|s| s.eq_ignore_ascii_case(k)))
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
                let k = out.len() as u16;
                for SlotRule(class, squads) in &self.squad.slots {
                    if squads.contains(&k) && squad.len() < usize::from(n) {
                        squad.push(class.clone());
                    }
                }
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
        assert_eq!((rep.units, cis.units), (24, 25));
        assert_eq!((rep.on_zero_health, cis.on_zero_health), (ZeroHealth::Downed, ZeroHealth::Destroyed));
        assert_eq!((rep.wave_seconds, cis.wave_seconds), (12.0, 15.0));
        // 24 clones: six fireteams of four.
        let teams = rep.squads(rep.units);
        assert_eq!(teams.len(), 6);
        assert!(teams.iter().all(|t| t.len() == 4 && t.iter().all(|c| c == "rep_inf_ep3_rifleman")));
        // 25 droids: five squads of 4 B1 and 1 B2 (20 and 5).
        let squads = cis.squads(cis.units);
        assert_eq!(squads.len(), 5);
        for s in &squads {
            assert_eq!(s.len(), 5);
            assert_eq!(s.iter().filter(|c| *c == "cis_inf_rifleman").count(), 1);
        }
        assert_eq!(cis.class_counts(25), [("cis_inf_marine".to_owned(), 20), ("cis_inf_rifleman".to_owned(), 5)]);
        assert_eq!(cis.class_counts(30), [("cis_inf_marine".to_owned(), 24), ("cis_inf_rifleman".to_owned(), 6)]);
        // The headcount sweep (24 to 34): a last squad under 4 is all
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
        // The era-less path (`from_scene`, kept for the GCW) on the CW
        // arena still picks the first rifleman class, the B2.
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

    const CLONE: &str = "rep_inf_ep3_rifleman";
    const B1: &str = "cis_inf_marine";
    const B2: &str = "cis_inf_rifleman";

    /// The GCW path keeps one class per team: class indices 0 and 1, no
    /// era, posts as the mission has them.
    #[test]
    fn from_scene_keeps_one_class_per_team() {
        let scene = battle_scene::test_arena();
        let s = MatchSetup::from_scene(&scene, &MatchOverrides::default(), true).unwrap();
        assert_eq!(s.class_names(), ["imp_inf_rifleman", "all_inf_rifleman"]);
        assert!(s.teams.iter().all(|t| t.classes.is_empty() && t.squad_size == 4 && t.display.is_none()));
        for n in 0..8 {
            assert_eq!(s.class_index(TeamId::ONE, n), 0);
            assert_eq!(s.class_index(TeamId::TWO, n), 1);
            assert_eq!(s.class_of(TeamId::TWO, n), "all_inf_rifleman");
        }
        assert_eq!((s.era.as_deref(), s.swap_posts), (None, false));
        // Both teams on one class: still two entries, never merged.
        let o = MatchOverrides { class: "imp_inf_rifleman".parse().unwrap(), ..Default::default() };
        let s = MatchSetup::from_scene(&scene, &o, false).unwrap();
        assert_eq!(s.class_names(), ["imp_inf_rifleman", "imp_inf_rifleman"]);
        assert_eq!((s.class_index(TeamId::ONE, 3), s.class_index(TeamId::TWO, 3)), (0, 1));
    }

    /// The Clone Wars on the CW arena: 24 clones against 25 droids (20 B1
    /// and a B2 at every fifth slot), the human a clone.
    #[test]
    fn from_era_fields_one_class_per_soldier() {
        let scene = battle_scene::test_arena_cw();
        let era = Era::clone_wars();
        assert!(era.fits(&scene) && !Era::galactic_civil_war().fits(&scene));
        assert!(Era::galactic_civil_war().fits(&battle_scene::test_arena()));
        let s = MatchSetup::from_era(&scene, &era, &MatchOverrides::default(), true).unwrap();
        let (rep, cis) = (&s.teams[0], &s.teams[1]);
        assert_eq!((rep.side.as_str(), cis.side.as_str()), ("rep", "cis"));
        assert_eq!((rep.units, cis.units), (24, 25));
        assert_eq!((rep.tickets, cis.tickets), (50, 50), "the mission's tickets");
        assert_eq!((rep.squad_size, cis.squad_size), (4, 5));
        assert_eq!((rep.display.as_deref(), cis.display.as_deref()), (Some("Republic"), Some("Separatists")));
        assert_eq!((rep.class.as_str(), cis.class.as_str()), (CLONE, B1));
        assert_eq!((s.era.as_deref(), s.human), (Some("Clone Wars"), Some(TeamId::ONE)));
        assert_eq!(s.class_of(TeamId::ONE, 0), CLONE, "the human plays the clone");
        assert!(rep.classes.len() == 24 && rep.classes.iter().all(|c| c == CLONE));
        assert_eq!(cis.classes.len(), 25);
        let b2s: Vec<usize> = (0..25).filter(|&n| s.class_of(TeamId::TWO, n) == B2).collect();
        assert_eq!(b2s, [4, 9, 14, 19, 24], "the B2 last in every squad of 5");
        assert_eq!(cis.classes.iter().filter(|c| *c == B1).count(), 20);
        assert_eq!(s.class_names(), [CLONE, B1, B2]);
        assert_eq!(s.class_index(TeamId::ONE, 23), 0);
        assert_eq!((s.class_index(TeamId::TWO, 0), s.class_index(TeamId::TWO, 4)), (1, 2));
        // Overrides by side: units, tickets, and one class for every soldier.
        let o = MatchOverrides {
            units: "rep=4,cis=12".parse().unwrap(),
            tickets: "cis=80".parse().unwrap(),
            class: "cis=cis_inf_rifleman".parse().unwrap(),
            swap_posts: true,
            ..Default::default()
        };
        let s = MatchSetup::from_era(&scene, &era, &o, false).unwrap();
        assert_eq!((s.teams[0].units, s.teams[1].units, s.teams[1].tickets), (4, 12, 80));
        assert!(s.teams[1].classes.iter().all(|c| c == B2) && s.teams[1].class == B2);
        assert_eq!((s.class_names(), s.human, s.swap_posts), (vec![CLONE.to_owned(), B2.to_owned()], None, true));
        // 28 droids: five squads of 5 and one of 3 (all B1).
        let o = MatchOverrides { units: "cis=28".parse().unwrap(), ..Default::default() };
        let s = MatchSetup::from_era(&scene, &era, &o, false).unwrap();
        let b2s: Vec<usize> = (0..28).filter(|&n| s.class_of(TeamId::TWO, n) == B2).collect();
        assert_eq!(b2s, [4, 9, 14, 19, 24]);
        // A scene without the era's sides cannot be set up from it.
        let e = MatchSetup::from_era(&battle_scene::test_arena(), &era, &MatchOverrides::default(), true);
        assert!(matches!(e, Err(SetupError::NoSide { team: 1, .. })), "{e:?}");
        // The GCW era on the GCW arena: one class a side, 28 a side.
        let s = MatchSetup::from_era(&battle_scene::test_arena(), &Era::galactic_civil_war(), &o, true).unwrap();
        assert_eq!(s.class_names(), ["imp_inf_rifleman", "all_inf_rifleman"]);
        assert_eq!((s.teams[0].units, s.human), (28, Some(TeamId::ONE)));
        assert_eq!(s.teams[1].display.as_deref(), Some("Rebels"));
    }

    #[test]
    fn eras_by_key_and_by_mission() {
        assert_eq!(Era::named("cw"), Some(Era::clone_wars()));
        assert_eq!(Era::named(" GCW "), Some(Era::galactic_civil_war()));
        assert_eq!(Era::named("Clone Wars"), Some(Era::clone_wars()));
        assert_eq!(Era::named("clone_wars"), Some(Era::clone_wars()));
        assert_eq!(Era::named("kotor"), None);
        assert_eq!(Era::for_mission("tat2c_con"), Some(Era::clone_wars()));
        assert_eq!(Era::for_mission("TAT2G_CON"), Some(Era::galactic_civil_war()));
        assert_eq!(Era::for_mission("test_arena"), None);
        let (cw, gcw) = (Era::clone_wars(), Era::galactic_civil_war());
        assert_eq!((cw.hitboxes, gcw.hitboxes), (HitboxFit::Model, HitboxFit::Equal));
        assert_eq!((cw.player_bonus, gcw.player_bonus), ([0; 4], [0; 4]));
        assert_eq!(Era::named("cw-s3"), Some(Era::clone_wars_s3()));
        assert_eq!(Era::named("CW_S3"), Some(Era::clone_wars_s3()));
        assert_eq!(Era::for_mission("tat2c_con"), Some(Era::clone_wars()), "tat2c_con stays the CW1b era");
    }

    /// S3 (`docs/design/s3-classes.md` 1.7): squads from slots, the menu
    /// and the T3 rules copied into the teams.
    #[test]
    fn the_s3_era_composes_squads_from_slots() {
        const ENG: &str = "rep_inf_ep3_engineer";
        const SNI: &str = "rep_inf_ep3_sniper";
        const HVY: &str = "rep_inf_ep3_rocketeer";
        let era = Era::clone_wars_s3();
        let rep = era.side("rep").unwrap();
        let teams = rep.squads(24);
        let count = |sq: &[Vec<String>], c: &str| sq.iter().flatten().filter(|x| *x == c).count();
        assert_eq!(teams.len(), 6);
        assert_eq!([CLONE, ENG, SNI, HVY].map(|c| count(&teams, c)), [13, 6, 2, 3]);
        assert_eq!(teams[0], [CLONE, CLONE, ENG, SNI]);
        assert_eq!(teams[1], [CLONE, CLONE, ENG, HVY]);
        assert_eq!(teams[5], [CLONE, CLONE, CLONE, ENG]);
        let cis = era.side("cis").unwrap();
        let squads = cis.squads(25);
        let (eng, rkt, sni) = ("cis_inf_engineer", "cis_inf_rocketeer", "cis_inf_sniper");
        assert_eq!([B1, eng, rkt, sni, B2].map(|c| count(&squads, c)), [10, 5, 3, 2, 5]);
        assert_eq!(squads[0], [B1, B1, eng, rkt, B2]);
        assert_eq!(squads[1], [B1, B1, eng, sni, B2]);
        // The CW1b era keeps its squads: no slots, no menu.
        let cw = Era::clone_wars();
        assert!(cw.sides.values().all(|s| s.squad.slots.is_empty() && s.menu.is_empty()));

        let scene = battle_scene::test_arena_cw();
        let s = MatchSetup::from_era(&scene, &era, &MatchOverrides::default(), true).unwrap();
        assert_eq!((s.teams[0].zero_health, s.teams[1].zero_health), (ZeroHealth::Downed, ZeroHealth::Destroyed));
        assert_eq!(s.teams[0].respawn, Respawn::Waves { seconds: 12.0 });
        assert_eq!(s.teams[1].respawn, Respawn::Waves { seconds: 15.0 });
        assert_eq!(s.class_of(TeamId::ONE, 0), CLONE, "the human starts as a rifleman");
        assert_eq!(s.class_names(), [CLONE, ENG, SNI, HVY, B1, eng, rkt, B2, sni]);
        assert_eq!(s.class_index_of(TeamId::TWO, "CIS_INF_SNIPER"), Some(8));
        assert_eq!(s.class_index_of(TeamId::ONE, B1), None);
        assert_eq!(s.menu_limit(TeamId::ONE, SNI), Some(Some(3)));
        assert_eq!(s.menu_limit(TeamId::ONE, CLONE), Some(None));
        assert_eq!(s.menu_limit(TeamId::TWO, B2), Some(Some(0)));
        // A class override plays one class: no menu.
        let o = MatchOverrides { class: "rep=rep_inf_ep3_sniper".parse().unwrap(), ..Default::default() };
        let s = MatchSetup::from_era(&scene, &era, &o, false).unwrap();
        assert!(s.teams[0].menu.is_empty() && !s.teams[1].menu.is_empty());
        // The era-less path: destroyed at zero health, the individual wait.
        let s = MatchSetup::from_scene(&battle_scene::test_arena(), &MatchOverrides::default(), true).unwrap();
        assert!(s.teams.iter().all(|t| t.zero_health == ZeroHealth::Destroyed && t.respawn == Respawn::Individual));
    }

    #[test]
    fn waves_come_every_interval_from_the_start() {
        let dt = 1.0 / 120.0;
        let w = Respawn::Waves { seconds: 12.0 };
        assert_eq!(w.wave_at_or_after(0, dt), Some(1440));
        assert_eq!(w.wave_at_or_after(1440, dt), Some(1440));
        assert_eq!(w.wave_at_or_after(1441, dt), Some(2880));
        assert_eq!(Respawn::Individual.wave_at_or_after(5, dt), None);
    }
}
