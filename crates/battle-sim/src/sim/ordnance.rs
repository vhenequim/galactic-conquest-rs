//! Phase 7b: grenades (flight, bounce, fuse), blasts (splash through
//! `Match::apply_hit`, cover by rays) and packs (expire, pick up)
//! (`docs/design/s3-classes.md` 1.3 and 1.5). Owned by the **arms**
//! module; the skeleton's phase does nothing.

use super::Match;
use super::damage::Fall;

impl Match {
    /// Phase 7b. Skeleton: nothing (nobody throws).
    pub(super) fn ordnance(&mut self, _dt: f32, _falls: &mut Vec<Fall>) {}
}
