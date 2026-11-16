//! The team's arms pass (`docs/design/s3-classes.md` 3.7): grenades in
//! flight per squad (one at a time), the team cap, throw cooldowns.
//! Owned by the **arms** module; the skeleton's passes do nothing.

use battle_sim::MatchView;

use crate::Brains;

/// A team's arms bookkeeping for its bots this tick (`Ctx::arms`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TeamArms {
    /// Per squad index: when its last grenade was thrown.
    pub squad_throws: Vec<(usize, f32)>,
}

/// Before the bots think. Skeleton: nothing.
pub fn before(_brains: &mut Brains, _view: &MatchView<'_>, _now: f32) {}

/// After the bots thought. Skeleton: nothing.
pub fn after(_brains: &mut Brains, _view: &MatchView<'_>, _now: f32) {}
