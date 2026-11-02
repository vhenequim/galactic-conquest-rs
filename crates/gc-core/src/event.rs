//! What happened: [`crate::apply`] and [`crate::new_game`] return the events
//! of each step, in order, for a front end to animate or log.

use serde::{Deserialize, Serialize};

use crate::rules::{NodeId, Team};
use crate::state::{BattleKind, Owner, VictoryKind};

/// One thing that happened in the game.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// A new game was set up; `first_team` moves first.
    GameStarted { era: String, scenario: String, first_team: Team, victory: VictoryKind },
    /// A starting fleet was placed (fixed or random start planet).
    FleetPlaced { team: Team, node: NodeId },
    /// `purchase_unit: Input_Accept`.
    UnitBought { team: Team, unit: String, cost: i32 },
    /// `purchase_tech: Input_Accept` on a card not yet researched.
    BonusResearched { team: Team, bonus: String, cost: i32 },
    /// `purchase_tech: PlaceUsing`; `replaced` is the card that was in the
    /// slot (lost, no refund).
    BonusSlotted { team: Team, bonus: String, slot: usize, cost: i32, replaced: Option<String> },
    /// `fleet: BuildFleet`; `contested` when an enemy fleet was there.
    FleetBuilt { team: Team, node: NodeId, cost: i32, contested: bool },
    /// `fleet: AttemptMove`.
    FleetMoved { team: Team, from: NodeId, to: NodeId },
    /// `fleet: AttemptUndo`: the fleet went back from `to` to `from`.
    MoveUndone { team: Team, from: NodeId, to: NodeId },
    /// The battle at `node` begins with `mission` (`battle_mode: Input_Accept`).
    BattleStarted { attacker: Team, defender: Team, node: NodeId, kind: BattleKind, mission: String },
    /// `battle_card: AcceptBonus` with a card; `weight` is its hint weight here.
    BonusPlayed { team: Team, bonus: String, slot: usize, weight: f32 },
    /// The side played no card (skipped, the AI drew "none", or it had none slotted).
    BonusSkipped { team: Team },
    /// `main: ApplyBattleResult`.
    BattleResolved {
        node: NodeId,
        kind: BattleKind,
        attacker: Team,
        winner: Team,
        /// `true` when the engine's auto-resolve model decided it.
        auto: bool,
        /// Credits for the battle itself (`battleResources`), `[team 1, team 2]`.
        battle_credits: [i32; 2],
        /// Planet income (`planetResources`), ground battles only.
        planet_income: [i32; 2],
        /// The planet's owner after a ground battle (`None` for space battles).
        owner_after: Option<Owner>,
    },
    /// A ground battle changed the planet's owner.
    PlanetCaptured { node: NodeId, from: Owner, to: Owner },
    /// `DestroyFleet(loser, planet)` removed a fleet.
    FleetDestroyed { team: Team, node: NodeId },
    /// `main: NextTurn` without a winner: `turn` is the new `turnNumber`.
    TurnStarted { team: Team, turn: u32 },
    /// `main: NextTurn` found a winner.
    GameOver { winner: Team },
}
