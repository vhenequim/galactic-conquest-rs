//! Phase 6a: hands-on interactions (`docs/design/s3-classes.md` 1.1 and
//! 1.3): starting, continuing, cancelling and finishing revives (anyone
//! 5 s to 25%, the medic 2 s to full) and the repair beam (4 m, line of
//! sight, 75 HP/s). Runs before the weapons, so it sets `Soldier::busy`
//! (no fire) for this tick. Owned by the **t3-support** module; the
//! skeleton's phase does nothing.

use super::Match;
use crate::events::InteractKind;
use crate::ids::SoldierId;

impl Match {
    /// Phase 6a. Skeleton: nothing (nobody is ever downed or repaired).
    pub(super) fn interact_phase(&mut self, _dt: f32) {}

    /// What `id` would revive or repair if it held interact now: the
    /// downed friend or damaged droid in front of it within reach (the
    /// HUD's prompt; pure). Skeleton: nothing.
    pub fn interact_candidate(&self, _id: SoldierId) -> Option<(SoldierId, InteractKind)> {
        None
    }
}
