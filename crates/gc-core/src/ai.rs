//! The computer player, a port of `ifs_freeform_ai` (`docs/gc-rules.md`
//! section 9).
//!
//! Contract used by front ends: when [`GameState::acting_team`] is AI
//! controlled, call [`next_action`] and [`crate::apply`] the result, until the
//! acting team is human or the game is over. Randomness comes from the
//! state's RNG, so AI games stay reproducible from the seed.
//!
//! # The original half-turn
//!
//! `main: NextTurn` pushes `ifs_freeform_ai` for a team without a
//! controller. `ai: Enter` evaluates the map once (`CalculateWeights`, see
//! [`weights`]) and installs `CalculatePurchaseItem` as the screen's
//! `Update`. Each step replaces `Update` with the next one and calls it at
//! once, so the three decisions are taken in the first frame, in this
//! order, each at most once:
//!
//! 1. **Purchase** (`CalculatePurchaseItem`): one weighted random unit class
//!    or bonus card, if any is affordable ([`choice::purchase_options`]).
//! 2. **Fleet build** (`CalculateBuildFleet`): with probability
//!    `1 - 0.75 * cost / credits`, one fleet on an own planet without a
//!    fleet, weighted by value and enemy pressure ([`choice::build_options`]).
//!    It is placed two seconds later (`UpdateBuildFleet`).
//! 3. **Move** (`CalculateMoveFleet`): one weighted random lane for one of
//!    its fleets, the new one included, always taken when one exists
//!    ([`choice::move_options`]). Two seconds later `UpdateMoveFleet` moves
//!    it and pushes `ifs_freeform_battle` (enemy planet or fleet) or
//!    `ifs_freeform_summary`; with no move, `UpdateDone` pushes the summary.
//!    The summary screen ends an AI turn at once (`summary: Enter` calls
//!    `main: NextTurn` when `joystick` is nil).
//!
//! The map values from `Enter` are used for all three steps; the build and
//! move see the credits and fleets as changed by the earlier steps.
//!
//! On the battle screens the AI never backs out (`battle: Enter` shows no
//! "back" without a controller) and its bonus card is drawn by the engine
//! (`battle_card: Enter`, [`crate::battle::ai_pick_card`]). The battle and
//! result screens wait for the player to press on (they run on a timer only
//! in `soakMode`); that changes nothing in the game.
//!
//! # As engine actions
//!
//! | Phase | AI action |
//! |---|---|
//! | [`Phase::Command`] | the plan above: [`Action::BuyUnit`] / [`Action::SlotBonus`] / [`Action::ResearchBonus`], then [`Action::BuildFleet`], then [`Action::MoveFleet`] or [`Action::EndTurn`] |
//! | [`Phase::Moved`], [`Phase::Summary`] | [`Action::EndTurn`] |
//! | [`Phase::BattlePending`] | [`Action::StartBattle`] |
//! | [`Phase::BonusCard`] | the original card draw (the engine normally does it itself) |
//! | [`Phase::Battle`] | [`Action::AutoResolve`]: a front end that plays real battles reports the winner itself instead of asking the AI |
//!
//! The whole Command-phase plan is computed on the first call of the
//! half-turn, from the state at that point; the steps still to come are
//! carried to the next calls in the state's RNG word (module `ai::memory`).
//!
//! # Differences from the original
//!
//! * Numbers are `f64` where the build's Lua uses 32-bit floats, and the
//!   draws come from the engine's [`Rng`], not the C library's `rand()`.
//!   The weights differ at most in the last bits, so a choice can only
//!   differ when a draw lands on a boundary between two candidates.
//! * The purchase walks its candidates in `pairs` order over a table keyed
//!   by fresh closures, an order set by memory addresses; the engine draws
//!   a random order instead ([`choice::choose_purchase`]). The other picks
//!   do not depend on the walk order and use a fixed one.
//! * Moves into a contested node, which the original would offer but the
//!   rules refuse, are left out, and a unit class costing 0 (owned from the
//!   start in GC) is never offered (the original would divide by zero).
//! * The screen timers (`displayTime`: 2 s before the build and the move,
//!   1 s after it, `autoaccept`, skipping them with accept) are not
//!   modelled; they change nothing in the game.
//! * After a plan of more than one action the RNG is reseeded from the
//!   stored plan and the state (see `ai::memory`); the game stays
//!   reproducible from its seed and from any save.

pub mod choice;
mod memory;
pub mod weights;

use thiserror::Error;

pub use weights::{Weights, calculate_weights, spread_weight};

use crate::battle::{ai_pick_card, slotted_cards};
use crate::engine::{Action, apply, legal_actions, validate};
use crate::rng::Rng;
use crate::rules::{Era, NodeId, Rules};
use crate::state::{GameState, Phase};
use memory::Pending;

/// Why the AI could not decide. [`next_action`] falls back to a legal
/// action instead; [`try_next_action`] reports it.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AiError {
    #[error("unknown era {0:?}")]
    UnknownEra(String),
    #[error("the state owns planet {0:?}, which the era does not have")]
    UnknownPlanet(String),
    #[error("planned action {action:?} was refused: {reason}")]
    Refused { action: Action, reason: String },
}

/// The decisions of one AI half-turn, as taken at `ai: Enter`.
#[derive(Debug, Clone, PartialEq)]
pub struct HalfTurnPlan {
    /// The purchase: [`Action::BuyUnit`], [`Action::SlotBonus`] or
    /// [`Action::ResearchBonus`]; `None` when nothing is affordable.
    pub purchase: Option<Action>,
    /// The planet a fleet is built on.
    pub build: Option<NodeId>,
    /// The move, `None` for ending the turn without one.
    pub finish: Option<(NodeId, NodeId)>,
}

impl HalfTurnPlan {
    /// The plan as the actions to apply, in order. Always ends with
    /// [`Action::MoveFleet`] or [`Action::EndTurn`].
    pub fn actions(&self) -> Vec<Action> {
        let mut out: Vec<Action> = self.purchase.iter().cloned().collect();
        out.extend(self.build.iter().map(|node| Action::BuildFleet { node: node.clone() }));
        out.push(finish_action(&self.finish));
        out
    }
}

fn finish_action(finish: &Option<(NodeId, NodeId)>) -> Action {
    match finish {
        Some((from, to)) => Action::MoveFleet { from: from.clone(), to: to.clone() },
        None => Action::EndTurn,
    }
}

fn era<'r>(rules: &'r Rules, state: &GameState) -> Result<&'r Era, AiError> {
    rules.era(&state.era).ok_or_else(|| AiError::UnknownEra(state.era.clone()))
}

/// Applies `action` to a copy of `state`.
fn simulate(rules: &Rules, state: &GameState, action: &Action) -> Result<GameState, AiError> {
    let mut next = state.clone();
    apply(rules, &mut next, action.clone())
        .map_err(|e| AiError::Refused { action: action.clone(), reason: e.to_string() })?;
    Ok(next)
}

/// Plans the acting team's half-turn as `ai: Enter` does, drawing from
/// `rng`: the weights, then the purchase, the build and the move, each
/// decided on the state left by the previous ones. `state` must be in
/// [`Phase::Command`]; it is not changed.
///
/// Draws, in order: the purchase (one number, then the shuffle that stands
/// for `pairs` order), the build (one number, only when a fleet is
/// affordable) and the move (one number).
pub fn plan_half_turn(rules: &Rules, state: &GameState, rng: &mut Rng) -> Result<HalfTurnPlan, AiError> {
    let era = era(rules, state)?;
    let team = state.acting_team();
    let weights = calculate_weights(rules, era, state, team)?;

    let purchase = choice::choose_purchase(&choice::purchase_options(rules, state, team), rng);
    let mut sim = state.clone();
    if let Some(a) = &purchase {
        sim = simulate(rules, &sim, a)?;
    }

    let build = choice::build_options(rules, era, &sim, team, &weights).and_then(|b| choice::choose_build(&b, rng));
    if let Some(node) = &build {
        sim = simulate(rules, &sim, &Action::BuildFleet { node: node.clone() })?;
    }

    let finish = choice::choose_move(&choice::move_options(era, &sim, team, &weights), rng);
    Ok(HalfTurnPlan { purchase, build, finish })
}

/// The AI's next action for the acting team, or `None` when the game is over.
///
/// Never fails: if the AI cannot decide (bad rules data), it ends the turn
/// when it may, else takes the first legal action.
pub fn next_action(rules: &Rules, state: &mut GameState) -> Option<Action> {
    match try_next_action(rules, state) {
        Ok(Some(a)) if validate(rules, state, &a).is_ok() => Some(a),
        Ok(None) => None,
        _ => {
            let legal = legal_actions(rules, state);
            legal.iter().find(|a| matches!(a, Action::EndTurn)).cloned().or_else(|| legal.into_iter().next())
        }
    }
}

/// [`next_action`] that reports why the AI could not decide instead of
/// falling back. The action returned is legal in `state`.
pub fn try_next_action(rules: &Rules, state: &mut GameState) -> Result<Option<Action>, AiError> {
    if state.is_over() {
        return Ok(None);
    }
    let team = state.acting_team();
    let action = match &state.phase {
        Phase::Command => command_action(rules, state)?,
        Phase::Moved { .. } | Phase::Summary => Action::EndTurn,
        Phase::BattlePending { .. } => Action::StartBattle,
        Phase::BonusCard { mission, .. } => {
            let cards = slotted_cards(rules, state, team, mission);
            let draw = state.rng.random_f64();
            match ai_pick_card(&cards, draw).and_then(|i| cards.get(i)) {
                // A weight-0 card can only come out of an exact 0 draw; it cannot be played.
                Some(&(slot, _, weight)) if weight > 0.0 => Action::PlayBonus { slot },
                _ => Action::SkipBonus,
            }
        }
        Phase::Battle { .. } => Action::AutoResolve,
        Phase::GameOver { .. } => return Ok(None),
    };
    validate(rules, state, &action).map_err(|e| AiError::Refused { action: action.clone(), reason: e.to_string() })?;
    Ok(Some(action))
}

/// The next step of the Command-phase plan: continue the stored plan if
/// there is one for this exact state, else plan the half-turn now.
fn command_action(rules: &Rules, state: &mut GameState) -> Result<Action, AiError> {
    let era = era(rules, state)?;
    if let Some(pending) = memory::recall(era, state) {
        let carry = state.rng.state();
        let (action, rest) = match pending.build {
            Some(node) => (Action::BuildFleet { node }, Some(Pending { build: None, finish: pending.finish })),
            None => (finish_action(&pending.finish), None),
        };
        if validate(rules, state, &action).is_ok() {
            state.rng = match rest {
                Some(rest) => {
                    let expected = simulate(rules, state, &action)?;
                    memory::remember(era, &expected, &rest, carry).unwrap_or_else(|| memory::release(state))
                }
                None => memory::release(state),
            };
            return Ok(action);
        }
        // A stale plan (should not happen once the check matched): plan afresh.
    }

    let mut rng = state.rng.clone();
    let plan = plan_half_turn(rules, state, &mut rng)?;
    let first = match (&plan.purchase, &plan.build) {
        (Some(purchase), _) => purchase.clone(),
        (None, Some(node)) => Action::BuildFleet { node: node.clone() },
        (None, None) => finish_action(&plan.finish),
    };
    let rest = match (&plan.purchase, &plan.build) {
        (Some(_), build) => Some(Pending { build: build.clone(), finish: plan.finish.clone() }),
        (None, Some(_)) => Some(Pending { build: None, finish: plan.finish.clone() }),
        (None, None) => None,
    };
    state.rng = match rest {
        Some(rest) => {
            let carry = rng.next_u64();
            let expected = simulate(rules, state, &first)?;
            // Without room for the plan, the next call plans again (see `memory::remember`).
            memory::remember(era, &expected, &rest, carry).unwrap_or(rng)
        }
        None => rng,
    };
    Ok(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_takes_the_first_weight_that_exhausts_the_draw() {
        let items = [("a", 1.0), ("b", 2.0), ("c", 1.0)];
        assert_eq!(choice::pick(&items, 0.0), Some(0));
        assert_eq!(choice::pick(&items, 1.0), Some(0));
        assert_eq!(choice::pick(&items, 1.5), Some(1));
        assert_eq!(choice::pick(&items, 3.0), Some(1));
        assert_eq!(choice::pick(&items, 3.5), Some(2));
        assert_eq!(choice::pick(&items, 4.5), None);
        assert_eq!(choice::pick::<&str>(&[], 0.0), None);
    }

    #[test]
    fn plan_actions_end_with_the_move_or_end_turn() {
        let plan = HalfTurnPlan {
            purchase: Some(Action::BuyUnit { unit: "marine".into() }),
            build: Some("tat".into()),
            finish: Some(("tat".into(), "geo".into())),
        };
        assert_eq!(
            plan.actions(),
            vec![
                Action::BuyUnit { unit: "marine".into() },
                Action::BuildFleet { node: "tat".into() },
                Action::MoveFleet { from: "tat".into(), to: "geo".into() },
            ]
        );
        let idle = HalfTurnPlan { purchase: None, build: None, finish: None };
        assert_eq!(idle.actions(), vec![Action::EndTurn]);
    }
}
