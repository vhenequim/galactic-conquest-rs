//! The computer player, a port of `ifs_freeform_ai`. Stub: to be implemented.
//!
//! Contract used by front ends: when [`GameState::acting_team`] is AI
//! controlled, call [`next_action`] and [`crate::apply`] the result, until the
//! acting team is human or the game is over. Randomness comes from the
//! state's RNG, so AI games stay reproducible from the seed.

use crate::{Action, GameState, Rules, legal_actions};

/// The AI's next action for the acting team, or `None` when the game is over.
pub fn next_action(rules: &Rules, state: &mut GameState) -> Option<Action> {
    let legal = legal_actions(rules, state);
    if legal.contains(&Action::AutoResolve) {
        return Some(Action::AutoResolve);
    }
    // Placeholder until the port lands: end the turn when possible.
    legal.iter().find(|a| matches!(a, Action::EndTurn)).cloned().or_else(|| legal.into_iter().next())
}
