//! Bots and S3 arms (`docs/design/s3-classes.md` 3.6 to 3.8): slot choice,
//! the rocket rule, grenades (arc, cook, cooldowns), evading grenades and
//! rockets, sniper overwatch and the scoped settle, packs. Owned by the
//! **arms** module; the skeleton's hooks do nothing.

use battle_sim::{Difficulty, Soldier, SoldierInput};
use serde::{Deserialize, Serialize};

use super::{Body, Bot, Ctx, Goal};

/// One bot's arms state (reset with each life).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ArmsState {
    /// When this bot may throw again.
    pub next_throw: f32,
    /// When the last arc solve ran (at most one a second).
    pub last_solve: f32,
}

/// The arms numbers of one difficulty (`s3-classes.md` 3.10).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArmsProfile {
    /// Chance to throw per opportunity.
    pub grenade_chance: f32,
    /// Cooks grenades so they land with about 1 s of fuse.
    pub grenade_cook: bool,
    /// Seconds before evading a grenade it noticed.
    pub evade_startle: f32,
    /// Reaction time scale while scoped (tunnel vision).
    pub scoped_reaction: f32,
    /// Seconds a sniper settles before its first shot at a new target.
    pub sniper_settle: f32,
}

impl ArmsProfile {
    /// The built-in numbers of a level.
    pub fn for_difficulty(d: Difficulty) -> ArmsProfile {
        let pick = |v: [f32; 4]| v[d as usize];
        ArmsProfile {
            grenade_chance: pick([0.3, 0.5, 0.7, 0.85]),
            grenade_cook: d >= Difficulty::Hard,
            evade_startle: pick([0.5, 0.4, 0.3, 0.2]),
            scoped_reaction: pick([1.5, 1.3, 1.2, 1.1]),
            sniper_settle: pick([1.2, 0.9, 0.7, 0.5]),
        }
    }
}

impl Default for ArmsProfile {
    fn default() -> Self {
        ArmsProfile::for_difficulty(Difficulty::Normal)
    }
}

/// Before the contact reaction: a perceived grenade close by starts
/// `Goal::Evade`. Skeleton: nothing.
pub(super) fn incoming(_bot: &mut Bot, _ctx: &Ctx<'_, '_>, _me: &Soldier, _now: f32) {}

/// Overwatch, evade and resupply options for `decide`. Skeleton: none.
pub(super) fn options(_bot: &mut Bot, _ctx: &Ctx<'_, '_>, _me: &Soldier, _now: f32, _options: &mut Vec<(Goal, f32)>) {}

/// Runs `Goal::Overwatch`, `Goal::Evade` and `Goal::Resupply`. Skeleton:
/// nothing.
pub(super) fn run(_bot: &mut Bot, _ctx: &Ctx<'_, '_>, _me: &Soldier, _now: f32, _body: &mut Body) {}

/// After the fight layer wrote the input: the slot to hold, the trigger
/// for rockets (the rocket rule), grenades and packs. Skeleton: nothing.
pub(super) fn fire_control(_bot: &mut Bot, _ctx: &Ctx<'_, '_>, _me: &Soldier, _now: f32, _input: &mut SoldierInput) {}
