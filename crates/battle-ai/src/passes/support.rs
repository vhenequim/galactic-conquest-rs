//! The team's support pass (`docs/design/s3-classes.md` 3.2): the downed
//! list, one revive claim per body (best priority, then ETA, then id; a
//! free medic takes over a slower claim), repair targets, and what the
//! human's HUD reads ("medic en route, 14 m"). Owned by the **t3-support**
//! module; the skeleton's passes do nothing.

use battle_sim::{MatchView, SoldierId};

use crate::Brains;

/// A team's support knowledge for its bots this tick (`Ctx::support`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TeamSupport {
    /// Revive claims: (body, reviver, ETA seconds).
    pub claims: Vec<(SoldierId, SoldierId, f32)>,
}

/// Before the bots think. Skeleton: nothing.
pub fn before(_brains: &mut Brains, _view: &MatchView<'_>, _now: f32) {}

/// After the bots thought (claims made this tick). Skeleton: nothing.
pub fn after(_brains: &mut Brains, _view: &MatchView<'_>, _now: f32) {}

/// Who claimed downed soldier `id`, and how far away it is (the HUD).
/// Skeleton: nobody.
pub fn claim_on(_brains: &Brains, _id: SoldierId) -> Option<(SoldierId, f32)> {
    None
}
