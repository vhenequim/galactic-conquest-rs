//! Auto-resolve: deciding a battle without playing it.
//!
//! **Not in the original game**, where every battle is a real mission
//! (`ScriptCB_EnterMission`). This is the engine's own stand-in until the
//! battle bridge (M3) exists, and the fallback after it. It is kept in this
//! one module so it is easy to tune.
//!
//! Model: the attacker (the active team) wins with probability
//!
//! ```text
//! p = 0.5
//!   + 0.04 * (attacker's played bonus weight - defender's played bonus weight)
//!   + 0.02 * (attacker's bought unit classes - defender's)        ground only
//!   - 0.10 if the defender defends its own base                   ground only
//! clamped to [0.1, 0.9]
//! ```
//!
//! * Bonus weight: the hint weight (0-3) of the card each side played for
//!   this mission (`battle_card`), 0 if none. The designers' hints say how
//!   useful a card is on a map, so a better-suited card helps more.
//! * Bought unit classes: owned units that cost credits (assault, sniper,
//!   engineer, marine, officer, special; at most 6). They only exist on the
//!   ground, so space battles ignore them.
//! * Base defence: the bases are the 100-credit planets; defending one is
//!   harder to break.
//!
//! One draw of the game's [`crate::Rng`] decides: attacker wins when
//! `random() < p`. With no bonuses or units and away from bases it is a coin
//! flip, like the original's own `soakMode` (`math.random(2)`).

use crate::battle::bonus_weight;
use crate::rng::Rng;
use crate::rules::{Rules, Team};
use crate::state::{BattleKind, GameState};

/// Starting probability of an attacker win.
pub const BASE_PROBABILITY: f64 = 0.5;
/// Added per point of the attacker's played bonus weight (subtracted for the defender's).
pub const BONUS_WEIGHT_STEP: f64 = 0.04;
/// Added per bought unit class of the attacker (subtracted for the defender's); ground only.
pub const UNIT_STEP: f64 = 0.02;
/// Subtracted when the defender holds the battle planet as its base; ground only.
pub const BASE_DEFENCE: f64 = 0.10;
/// Lowest and highest attacker win probability.
pub const MIN_PROBABILITY: f64 = 0.1;
pub const MAX_PROBABILITY: f64 = 0.9;

/// The attacker's chance to win the battle at `node`, mission `mission`.
pub fn attacker_win_probability(rules: &Rules, state: &GameState, node: &str, kind: BattleKind, mission: &str) -> f64 {
    let attacker = state.active_team;
    let defender = attacker.other();
    let played = |t: Team| -> f64 {
        state.active_bonus[t.index()]
            .as_deref()
            .and_then(|id| rules.bonus(id))
            .map_or(0.0, |b| f64::from(bonus_weight(b, mission)))
    };
    let mut p = BASE_PROBABILITY + BONUS_WEIGHT_STEP * (played(attacker) - played(defender));
    if kind == BattleKind::Ground {
        let bought = |t: Team| -> f64 {
            state.units[t.index()].iter().filter(|u| rules.unit(u).is_some_and(|u| u.cost > 0)).count() as f64
        };
        p += UNIT_STEP * (bought(attacker) - bought(defender));
        if rules.era(&state.era).is_some_and(|e| e.base(defender) == node) {
            p -= BASE_DEFENCE;
        }
    }
    p.clamp(MIN_PROBABILITY, MAX_PROBABILITY)
}

/// Decides the winner with one draw from `rng`.
pub fn roll(attacker: Team, probability: f64, rng: &mut Rng) -> Team {
    if rng.random_f64() < probability { attacker } else { attacker.other() }
}
