//! The dynamic state of a game: everything a save holds.
//!
//! [`GameState`] mirrors the fields the original saves with
//! `main: SaveState` (`planetTeam`, `planetFleet`, `teamResources`,
//! `ifs_purchase_unit_owned`, `ifs_purchase_tech_using`, `turnNumber`,
//! `activeBonus`, `recentPlanets`, ...) plus what the original keeps in
//! closures and screens: the victory closure's planet count, the current
//! screen (as a [`Phase`]) and the move that can still be undone.
//!
//! It is the save format: serialize it with serde (JSON via `serde_json`).
//! Loading a save restores the exact state, RNG included, so the game
//! continues identically.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::rng::Rng;
use crate::rules::{NodeId, Team};

/// Version of the save layout written in [`GameState::format`].
pub const SAVE_FORMAT: u32 = 1;

/// Owner of a planet (`planetTeam[p]`): a team, or `0` for a base lost in a
/// ground battle, which nobody can own again (`main: ApplyBattleResult`).
/// Serializes as the Lua number: `0`, `1` or `2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum Owner {
    Neutral,
    Team(Team),
}

impl Owner {
    /// The owning team, `None` when neutral.
    pub fn team(self) -> Option<Team> {
        match self {
            Owner::Team(t) => Some(t),
            Owner::Neutral => None,
        }
    }
}

impl TryFrom<u8> for Owner {
    type Error = String;

    fn try_from(v: u8) -> Result<Self, Self::Error> {
        match v {
            0 => Ok(Owner::Neutral),
            _ => Team::try_from(v).map(Owner::Team).map_err(|_| format!("owner must be 0, 1 or 2, got {v}")),
        }
    }
}

impl From<Owner> for u8 {
    fn from(o: Owner) -> u8 {
        match o {
            Owner::Neutral => 0,
            Owner::Team(t) => t.number(),
        }
    }
}

/// What sits on a node (`planetFleet[node]`): one team's fleet, or `0` when
/// both teams' fleets are there (contested). An empty node has no entry.
/// Serializes as the Lua number: `0`, `1` or `2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum FleetSlot {
    Contested,
    Team(Team),
}

impl FleetSlot {
    /// Whether `team` has a fleet here (alone or contested).
    pub fn has(self, team: Team) -> bool {
        match self {
            FleetSlot::Contested => true,
            FleetSlot::Team(t) => t == team,
        }
    }
}

impl TryFrom<u8> for FleetSlot {
    type Error = String;

    fn try_from(v: u8) -> Result<Self, Self::Error> {
        match v {
            0 => Ok(FleetSlot::Contested),
            _ => Team::try_from(v).map(FleetSlot::Team).map_err(|_| format!("fleet must be 0, 1 or 2, got {v}")),
        }
    }
}

impl From<FleetSlot> for u8 {
    fn from(f: FleetSlot) -> u8 {
        match f {
            FleetSlot::Contested => 0,
            FleetSlot::Team(t) => t.number(),
        }
    }
}

/// Who plays a team. The original plays a team with no bound controller
/// with `ifs_freeform_ai` (`main: NextTurn`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Controller {
    Human,
    Ai,
}

/// Space battle (contested node) or ground battle (`battle_mode: Enter`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BattleKind {
    Space,
    Ground,
}

/// A fleet move that can still be undone (`ifs_freeform_fleet.turnNumber`,
/// `planetStart`, `planetNext`; `fleet: AttemptUndo`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveRecord {
    pub team: Team,
    pub from: NodeId,
    pub to: NodeId,
    /// `turnNumber` when the move was made; undo is only allowed in that turn.
    pub turn: u32,
}

/// Where the game is in its screen flow. Each variant names the original
/// screen it stands for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Phase {
    /// `ifs_freeform_fleet` and its purchase tabs: buy units and bonuses,
    /// build fleets, make the half-turn's move, or end the turn without one.
    Command,
    /// `ifs_freeform_summary` after a move that started no battle: end the
    /// turn, or (human) go back and undo the move.
    Moved { last_move: MoveRecord },
    /// `ifs_freeform_battle`: a battle is about to start at `node`. `undo` is
    /// the move that led here while the human can still back out
    /// ("noattack"); it is `None` for the AI and for the ground battle that
    /// follows a space win (`result: Input_Accept`).
    BattlePending { node: NodeId, undo: Option<MoveRecord> },
    /// `ifs_freeform_battle_card`: one side may play a slotted bonus. The
    /// attacker picks first, then the defender (`defending`).
    BonusCard { node: NodeId, kind: BattleKind, mission: String, defending: bool },
    /// The mission is running; the engine waits for its winner (from the
    /// real game, or auto-resolved).
    Battle { node: NodeId, kind: BattleKind, mission: String },
    /// `ifs_freeform_summary` after a battle (`ifs_freeform_result` done):
    /// only ending the turn is left.
    Summary,
    /// `ifs_freeform_end`: `main: NextTurn` found a winner.
    GameOver { winner: Team },
}

/// The victory rule (`this.CheckVictory`, installed by one of the four
/// `main: SetVictory*` setters).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VictoryKind {
    /// `SetVictoryPlanetLimit(nil)`: own every planet that still has an owner.
    Planets,
    /// `SetVictoryBaseCapture`: the first base not held by its team loses.
    /// Unreachable from the original menu (`customsetup: fnAdjustValue`
    /// skips it).
    BaseCapture,
    /// `SetVictoryTurnLimit(n)`: after `2n` half-turns the side with more
    /// planets (then more credits) wins; the planet rule applies throughout.
    Turns(u32),
    /// `SetVictoryResourceLimit(n)`: the first team with `n` credits wins;
    /// the planet rule applies throughout.
    Credits(i32),
}

/// The installed victory rule and the state of its closure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Victory {
    pub kind: VictoryKind,
    /// The planet rule's `limit` upvalue. `None` until the closure's first
    /// call, which counts the owned planets into it **and** requires the
    /// enemy to have no fleet. The original re-installs the closure (so this
    /// goes back to `None`) whenever the shell reloads its saved state, which
    /// happens after every battle; the engine resets it when a battle
    /// result is applied. Loading a save made with this engine does not
    /// reset it (see [`GameState::mark_reloaded`]).
    pub planet_limit: Option<u32>,
}

/// Everything about a game in progress.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameState {
    /// [`SAVE_FORMAT`] when written.
    pub format: u32,
    /// Era id, a key of [`crate::Rules::eras`].
    pub era: String,
    /// Scenario id (`rep`, `cis`, `all`, `imp`, `cw`, `gcw`) or `custom`.
    pub scenario: String,
    /// `turnNumber`: half-turns, starting at 1, +1 per `main: NextTurn`.
    pub turn: u32,
    /// `playerTeam`: the team whose half-turn it is (the attacker in a battle).
    pub active_team: Team,
    /// `teamResources`, `[team 1, team 2]`. Never negative.
    pub credits: [i32; 2],
    /// `planetTeam`: owner of every planet of the era.
    pub owners: BTreeMap<NodeId, Owner>,
    /// `planetFleet`: fleets per node (planets and deep-space nodes). At most
    /// one fleet per team per node by construction.
    pub fleets: BTreeMap<NodeId, FleetSlot>,
    /// `ifs_purchase_unit_owned[team]`: unit ids owned, `[team 1, team 2]`.
    pub units: [BTreeSet<String>; 2],
    /// `ifs_purchase_tech_cards[team]`: bonus ids researched.
    pub researched: [BTreeSet<String>; 2],
    /// `ifs_purchase_tech_using[team]`: the bonus in each slot, `None` = empty (0).
    pub bonus_slots: [Vec<Option<String>>; 2],
    /// `activeBonus[team]`: the bonus id played for the current battle;
    /// cleared by `main: NextTurn`. (The original stores the effect name.)
    pub active_bonus: [Option<String>; 2],
    /// `recentPlanets`: the last three owned battle locations, newest first.
    pub recent_planets: Vec<NodeId>,
    /// `launchMission`: the mission of the current or last battle this half-turn.
    pub launch_mission: Option<String>,
    pub victory: Victory,
    pub phase: Phase,
    /// Who plays each team, `[team 1, team 2]`.
    pub controllers: [Controller; 2],
    pub rng: Rng,
    /// The rest of an AI half-turn decided at `ai: Enter` (see
    /// [`crate::ai`]); `None` otherwise. Older saves load with `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_plan: Option<AiPlan>,
}

/// The actions an AI team still has to take this half-turn. The original
/// AI decides its purchase, fleet build and move all at once when its
/// screen opens, then carries them out one by one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiPlan {
    /// The half-turn the plan belongs to ([`GameState::turn`]).
    pub turn: u32,
    pub team: Team,
    /// Remaining actions, next first.
    pub remaining: Vec<crate::Action>,
}

impl GameState {
    /// The team that must act now: the defender while it picks its bonus
    /// card, otherwise the active team.
    pub fn acting_team(&self) -> Team {
        match &self.phase {
            Phase::BonusCard { defending: true, .. } => self.active_team.other(),
            _ => self.active_team,
        }
    }

    pub fn controller(&self, team: Team) -> Controller {
        self.controllers[team.index()]
    }

    pub fn credits_of(&self, team: Team) -> i32 {
        self.credits[team.index()]
    }

    pub fn owner(&self, node: &str) -> Option<Owner> {
        self.owners.get(node).copied()
    }

    pub fn fleet(&self, node: &str) -> Option<FleetSlot> {
        self.fleets.get(node).copied()
    }

    /// Planets owned by `team`.
    pub fn planet_count(&self, team: Team) -> u32 {
        self.owners.values().filter(|&&o| o == Owner::Team(team)).count() as u32
    }

    /// Nodes where `planetFleet == team` (contested nodes not counted), the
    /// count `fleet: UpdateFleetCost` prices the next fleet with.
    pub fn fleet_count(&self, team: Team) -> usize {
        self.fleets.values().filter(|&&f| f == FleetSlot::Team(team)).count()
    }

    /// Whether `team` has any fleet, contested ones included (the original's
    /// `fleetPtr[team]` is non-empty).
    pub fn has_any_fleet(&self, team: Team) -> bool {
        self.fleets.values().any(|f| f.has(team))
    }

    /// The winner once the game is over.
    pub fn winner(&self) -> Option<Team> {
        match self.phase {
            Phase::GameOver { winner } => Some(winner),
            _ => None,
        }
    }

    pub fn is_over(&self) -> bool {
        self.winner().is_some()
    }

    /// Treat the state as freshly reloaded by the shell: the victory closure
    /// is re-installed, so its next check recounts the planets and tests
    /// enemy fleets. The engine does this itself when a battle result is
    /// applied (the original reloads after every mission). A front end that
    /// wants the original's behaviour when the player loads a saved game
    /// from a menu can call it after deserializing.
    pub fn mark_reloaded(&mut self) {
        self.victory.planet_limit = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_and_fleet_serialize_as_lua_numbers() {
        assert_eq!(serde_json::to_string(&Owner::Neutral).unwrap(), "0");
        assert_eq!(serde_json::to_string(&Owner::Team(Team::Two)).unwrap(), "2");
        assert_eq!(serde_json::from_str::<FleetSlot>("0").unwrap(), FleetSlot::Contested);
        assert_eq!(serde_json::from_str::<FleetSlot>("1").unwrap(), FleetSlot::Team(Team::One));
        assert!(serde_json::from_str::<Owner>("3").is_err());
        assert!(serde_json::from_str::<FleetSlot>("7").is_err());
    }

    #[test]
    fn fleet_slot_has() {
        assert!(FleetSlot::Contested.has(Team::One));
        assert!(FleetSlot::Contested.has(Team::Two));
        assert!(FleetSlot::Team(Team::One).has(Team::One));
        assert!(!FleetSlot::Team(Team::One).has(Team::Two));
    }
}
