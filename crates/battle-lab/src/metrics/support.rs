//! T3 and support numbers per match (`docs/design/s3-classes.md` 5.2):
//! downs by side; downs ending in a revive (anyone, medic), bleed-out,
//! give-up or a finish; revive attempts, successes, reviver deaths per
//! attempt; time downed; repair episodes and HP; B2 lifetime; the
//! Republic's ticket loss by death cause (C7). Owned by the **t3-support**
//! module; the skeleton counts nothing.

use battle_sim::Match;
use serde::{Deserialize, Serialize};

use crate::MatchReport;

/// Support counters over one match.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SupportMetrics {
    /// Per team slot.
    pub downs: [u32; 2],
    pub revives: [u32; 2],
}

impl SupportMetrics {
    /// Reads the tick `m` just stepped. Skeleton: nothing.
    pub fn observe(&mut self, _m: &Match) {}

    /// Once at the end. Skeleton: nothing.
    pub fn finish(&mut self) {}
}

/// The report's support lines (empty when there is nothing to say).
pub fn summary(_reports: &[MatchReport]) -> String {
    String::new()
}
