//! Starting a game: a fixed scenario (`start_<id>: Start`) or a custom game
//! (`customsetup`, `init_custom`, `start_custom: Start`).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::event::Event;
use crate::luapat;
use crate::rng::Rng;
use crate::rules::{Era, FleetSetup, NodeId, Rules, Team};
use crate::state::{Controller, FleetSlot, GameState, Owner, Phase, SAVE_FORMAT, Victory, VictoryKind};

/// Scenario id of custom games (`start_custom` sets `scenario = "custom"`).
pub const CUSTOM_SCENARIO: &str = "custom";

/// Custom turn limit: default and range (`customsetup.Enter`: `iVictoryTurn`,
/// `iMinTurn`, `iMaxTurn`).
pub const CUSTOM_TURNS_DEFAULT: u32 = 10;
pub const CUSTOM_TURNS_MIN: u32 = 5;
pub const CUSTOM_TURNS_MAX: u32 = 100;
/// Custom credit limit: default, range and step (`iVictoryCredits`,
/// `iMinCredits`, `iMaxCredits`; `fnAdjustValue` steps by `10 * delta`).
pub const CUSTOM_CREDITS_DEFAULT: i32 = 200;
pub const CUSTOM_CREDITS_MIN: i32 = 40;
pub const CUSTOM_CREDITS_MAX: i32 = 1000;
pub const CUSTOM_CREDITS_STEP: i32 = 10;
/// Swaps of the random custom layout shuffle (`start_custom: Start`).
pub const CUSTOM_SHUFFLE_SWAPS: usize = 100;
/// Most bonus slots [`Rules::bonus_slots`] may ask for (the game has 3);
/// bounds a value from a user-edited rules file.
pub const MAX_BONUS_SLOTS: usize = 16;

/// How to start a game.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameSetup {
    pub mode: SetupMode,
    /// Who plays each team. `None` uses the original's defaults: the
    /// scenario's [`crate::rules::Scenario::human_teams`], or for custom games
    /// team 1 human and team 2 AI (one controller bound).
    pub controllers: Option<[Controller; 2]>,
    /// Seed of the game's [`Rng`].
    pub seed: u64,
}

/// A fixed scenario or a custom game.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SetupMode {
    /// A key of [`Rules::scenarios`].
    Scenario(String),
    Custom(CustomSetup),
}

/// The custom game options (`customsetup`, `Prefs`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomSetup {
    /// Era id (`iEra`: 1 = `cw`, 2 = `gcw`; default `cw`).
    pub era: String,
    /// `bRandomLayout` (default `true`).
    pub random_layout: bool,
    /// `iVictoryType` with its value (default planets).
    pub victory: CustomVictory,
}

impl Default for CustomSetup {
    /// The menu defaults: Clone Wars, random layout, planet victory.
    fn default() -> Self {
        CustomSetup { era: "cw".into(), random_layout: true, victory: CustomVictory::Planets }
    }
}

/// `iVictoryType` and its limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CustomVictory {
    /// Type 1.
    Planets,
    /// Type 2. The original menu skips it; accepted here for completeness.
    BaseCapture,
    /// Type 3 with `iVictoryTurn` (5..=100, default 10).
    Turns(u32),
    /// Type 4 with `iVictoryCredits` (40..=1000 in steps of 10, default 200).
    Credits(i32),
}

/// Why a game could not be set up.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SetupError {
    #[error("unknown scenario {0:?}")]
    UnknownScenario(String),
    #[error("unknown era {0:?}")]
    UnknownEra(String),
    #[error("custom turn limit {0} outside {CUSTOM_TURNS_MIN}..={CUSTOM_TURNS_MAX}")]
    TurnLimitOutOfRange(u32),
    #[error(
        "custom credit limit {0} outside {CUSTOM_CREDITS_MIN}..={CUSTOM_CREDITS_MAX} or not a multiple of {CUSTOM_CREDITS_STEP}"
    )]
    CreditLimitOutOfRange(i32),
    #[error("rules data unusable: {0}")]
    BadRules(String),
}

/// Checks the parts of `rules` the engine relies on for `era`, so that play
/// never meets missing data: every planet has a ground mission and is in
/// the lane map, bases and start planets are planets, lanes point to known
/// nodes, there is a space mission, every bonus hint is a valid pattern and
/// there are at most [`MAX_BONUS_SLOTS`] bonus slots.
pub fn validate_rules(rules: &Rules, era: &Era) -> Result<(), SetupError> {
    let bad = |m: String| Err(SetupError::BadRules(m));
    if rules.bonus_slots > MAX_BONUS_SLOTS {
        return bad(format!("{} bonus slots (at most {MAX_BONUS_SLOTS})", rules.bonus_slots));
    }
    if era.planets.is_empty() {
        return bad(format!("era {} has no planets", era.id));
    }
    for p in &era.planets {
        if p.missions.get("con").is_none_or(Vec::is_empty) {
            return bad(format!("planet {} has no conquest mission", p.id));
        }
        if !era.lanes.contains_key(&p.id) {
            return bad(format!("planet {} is not on the lane map", p.id));
        }
    }
    for (node, next) in &era.lanes {
        for n in next {
            if !era.lanes.contains_key(n) {
                return bad(format!("lane {node}-{n} leads to an unknown node"));
            }
        }
    }
    if era.space_missions.is_empty() {
        return bad(format!("era {} has no space missions", era.id));
    }
    for b in &era.bases {
        if !era.is_planet(b) {
            return bad(format!("base {b} is not a planet"));
        }
    }
    for p in era.start_planets.iter().flatten() {
        if !era.is_planet(p) {
            return bad(format!("start planet {p} is not a planet"));
        }
    }
    for b in &rules.bonuses {
        for (pat, _) in &b.hints {
            if let Err(e) = luapat::validate(pat) {
                return bad(format!("bonus {} hint {pat:?}: {e}", b.id));
            }
        }
    }
    Ok(())
}

/// Sets up a new game as `start_<scenario>: Start` (or `start_custom`) and
/// `main: Enter` do.
///
/// * Credits from [`Rules::start_credits`] (100 each), `turnNumber` 1.
/// * Units with cost 0 owned (soldier, pilot); every bonus researched when
///   [`Rules::bonuses_start_researched`]; all bonus slots empty.
/// * The first team is the one of the start controller: the scenario's
///   first human team (team 2 in `cis` and `imp`), team 1 in custom games.
/// * Random draws, in order: the random start planet of team 1 then team 2
///   (`RandomStartPlanet`), or the custom layout shuffle.
pub fn new_game(rules: &Rules, setup: &GameSetup) -> Result<(GameState, Vec<Event>), SetupError> {
    let mut rng = Rng::new(setup.seed);
    let (scenario_id, era, owners, fleets, victory, humans, first_team) = match &setup.mode {
        SetupMode::Scenario(id) => {
            let sc = rules.scenarios.get(id).ok_or_else(|| SetupError::UnknownScenario(id.clone()))?;
            let era = rules.era(&sc.era).ok_or_else(|| SetupError::UnknownEra(sc.era.clone()))?;
            validate_rules(rules, era)?;
            let owners = scenario_owners(era, &sc.ownership)?;
            let mut fleets = Vec::new();
            match &sc.fleets {
                FleetSetup::Fixed(map) => {
                    for (node, &team) in map {
                        if !era.lanes.contains_key(node) {
                            return Err(SetupError::BadRules(format!("start fleet on unknown node {node}")));
                        }
                        fleets.push((node.clone(), team));
                    }
                }
                FleetSetup::RandomStartPlanet => {
                    for team in Team::BOTH {
                        let list = &era.start_planets[team.index()];
                        if list.is_empty() {
                            return Err(SetupError::BadRules(format!("team {} has no start planets", team.number())));
                        }
                        fleets.push((list[rng.index(list.len())].clone(), team));
                    }
                }
                FleetSetup::None => {}
            }
            let first = sc.human_teams.first().copied().unwrap_or(Team::One);
            let humans: BTreeSet<Team> = sc.human_teams.iter().copied().collect();
            (id.clone(), era, owners, fleets, VictoryKind::Planets, humans, first)
        }
        SetupMode::Custom(custom) => {
            let era = rules.era(&custom.era).ok_or_else(|| SetupError::UnknownEra(custom.era.clone()))?;
            validate_rules(rules, era)?;
            let victory = match custom.victory {
                CustomVictory::Planets => VictoryKind::Planets,
                CustomVictory::BaseCapture => VictoryKind::BaseCapture,
                CustomVictory::Turns(n) => {
                    if !(CUSTOM_TURNS_MIN..=CUSTOM_TURNS_MAX).contains(&n) {
                        return Err(SetupError::TurnLimitOutOfRange(n));
                    }
                    VictoryKind::Turns(n)
                }
                CustomVictory::Credits(n) => {
                    if !(CUSTOM_CREDITS_MIN..=CUSTOM_CREDITS_MAX).contains(&n) || n % CUSTOM_CREDITS_STEP != 0 {
                        return Err(SetupError::CreditLimitOutOfRange(n));
                    }
                    VictoryKind::Credits(n)
                }
            };
            let owners = if custom.random_layout {
                random_layout(era, &mut rng)
            } else {
                // The fixed custom layout is the hot-seat scenario's (`start_custom: Start`
                // writes the same table as `start_cw` / `start_gcw`).
                let sc = rules.scenarios.get(&era.id).ok_or_else(|| {
                    SetupError::BadRules(format!("no scenario {:?} for the fixed custom layout", era.id))
                })?;
                scenario_owners(era, &sc.ownership)?
            };
            (CUSTOM_SCENARIO.to_string(), era, owners, Vec::new(), victory, BTreeSet::from([Team::One]), Team::One)
        }
    };

    let controllers = setup
        .controllers
        .unwrap_or_else(|| Team::BOTH.map(|t| if humans.contains(&t) { Controller::Human } else { Controller::Ai }));

    let mut events =
        vec![Event::GameStarted { era: era.id.clone(), scenario: scenario_id.clone(), first_team, victory }];
    let mut fleet_map = BTreeMap::new();
    for (node, team) in fleets {
        // `planetFleet[node] = team`: a later entry for the same node overwrites.
        fleet_map.insert(node.clone(), FleetSlot::Team(team));
        events.push(Event::FleetPlaced { team, node });
    }

    let free_units: BTreeSet<String> = rules.units.iter().filter(|u| u.cost == 0).map(|u| u.id.clone()).collect();
    let researched: BTreeSet<String> = if rules.bonuses_start_researched {
        rules.bonuses.iter().map(|b| b.id.clone()).collect()
    } else {
        BTreeSet::new()
    };

    let state = GameState {
        format: SAVE_FORMAT,
        era: era.id.clone(),
        scenario: scenario_id,
        turn: 1,
        active_team: first_team,
        credits: rules.start_credits,
        owners,
        fleets: fleet_map,
        units: [free_units.clone(), free_units],
        researched: [researched.clone(), researched],
        bonus_slots: [vec![None; rules.bonus_slots], vec![None; rules.bonus_slots]],
        active_bonus: [None, None],
        recent_planets: Vec::new(),
        launch_mission: None,
        victory: Victory { kind: victory, planet_limit: None },
        phase: Phase::Command,
        controllers,
        rng,
        ai_plan: None,
    };
    Ok((state, events))
}

fn scenario_owners(era: &Era, ownership: &BTreeMap<NodeId, Team>) -> Result<BTreeMap<NodeId, Owner>, SetupError> {
    let mut owners = BTreeMap::new();
    for (p, &t) in ownership {
        if !era.is_planet(p) {
            return Err(SetupError::BadRules(format!("scenario owns unknown planet {p}")));
        }
        owners.insert(p.clone(), Owner::Team(t));
    }
    Ok(owners)
}

/// `start_custom: Start` with `bRandomLayout`: each team gets its
/// `planetStart` planets, the remaining planets are shuffled with 100
/// random swaps and split in order, `team = ceil(2i / n)`.
///
/// The original collects the remaining planets in `pairs()` order over
/// `planetDestination` (Lua hash order); the engine uses sorted ids.
pub fn random_layout(era: &Era, rng: &mut Rng) -> BTreeMap<NodeId, Owner> {
    let mut owners = BTreeMap::new();
    for team in Team::BOTH {
        for p in &era.start_planets[team.index()] {
            owners.insert(p.clone(), Owner::Team(team));
        }
    }
    let mut rest: Vec<NodeId> =
        era.planets.iter().map(|p| p.id.clone()).filter(|id| !owners.contains_key(id)).collect();
    let n = rest.len();
    if n > 0 {
        for _ in 0..CUSTOM_SHUFFLE_SWAPS {
            let i = rng.index(n);
            let j = rng.index(n);
            rest.swap(i, j);
        }
        for (k, p) in rest.into_iter().enumerate() {
            let i = k + 1;
            let team = if (2 * i).div_ceil(n) <= 1 { Team::One } else { Team::Two };
            owners.insert(p, Owner::Team(team));
        }
    }
    owners
}
