//! Bots and T3 (`docs/design/s3-classes.md` 3.2 to 3.5): the Revive goal
//! (Downed sides only, with claims, danger and the per-difficulty rolls),
//! the Repair goal (repair-beam classes only), downed bots (call for a
//! medic, give up at a wave) and the finishing rule. Owned by the
//! **t3-support** module; the skeleton's hooks do nothing.

use battle_sim::{Difficulty, Soldier, SoldierInput};
use serde::{Deserialize, Serialize};

use super::{Body, Bot, Ctx, Goal};
use crate::perception::{Contact, Perception};

/// One bot's support state (reset with each life).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SupportState {
    /// The revive chance rolled once per body: (body, accepted).
    pub rolled: Vec<(battle_sim::SoldierId, bool)>,
    /// When this bot last called for a medic while downed.
    pub called_at: Option<f32>,
}

/// The support numbers of one difficulty (`s3-classes.md` 3.10).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SupportProfile {
    /// Chance to accept a revive, rolled once per (bot, body): anyone, and
    /// a medic.
    pub revive_chance: f32,
    pub medic_revive_chance: f32,
    /// The most danger at the body a bot accepts (0..1).
    pub revive_max_danger: f32,
    /// Chance to accept a repair.
    pub repair_chance: f32,
}

impl SupportProfile {
    /// The built-in numbers of a level.
    pub fn for_difficulty(d: Difficulty) -> SupportProfile {
        let pick = |v: [f32; 4]| v[d as usize];
        SupportProfile {
            revive_chance: pick([0.3, 0.6, 0.8, 0.9]),
            medic_revive_chance: pick([0.6, 0.85, 0.95, 1.0]),
            revive_max_danger: pick([0.8, 0.5, 0.35, 0.25]),
            repair_chance: pick([0.5, 0.8, 0.9, 1.0]),
        }
    }
}

impl Default for SupportProfile {
    fn default() -> Self {
        SupportProfile::for_difficulty(Difficulty::Normal)
    }
}

/// A downed bot's tick: call for a medic, give up. Skeleton: nothing.
pub(super) fn think_downed(_bot: &mut Bot, _ctx: &Ctx<'_, '_>, _me: &Soldier, _input: &mut SoldierInput) {}

/// Revive and repair options for `decide`. Skeleton: none.
pub(super) fn options(_bot: &mut Bot, _ctx: &Ctx<'_, '_>, _me: &Soldier, _now: f32, _options: &mut Vec<(Goal, f32)>) {}

/// Runs `Goal::Revive` and `Goal::Repair`. Skeleton: nothing.
pub(super) fn run(_bot: &mut Bot, _ctx: &Ctx<'_, '_>, _me: &Soldier, _now: f32, _body: &mut Body) {}

/// After the fight layer wrote the input: hold interact while reviving or
/// repairing. Skeleton: nothing.
pub(super) fn finish_input(_bot: &mut Bot, _ctx: &Ctx<'_, '_>, _me: &Soldier, _now: f32, _input: &mut SoldierInput) {}

/// The finishing rule: a downed enemy is a target only when no standing
/// enemy is visible. Skeleton: every contact is (nobody is ever downed).
pub(super) fn targetable(_perception: &Perception, _contact: &Contact) -> bool {
    true
}
