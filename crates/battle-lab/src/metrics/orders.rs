//! The human's fireteam per match (`docs/design/s3-classes.md` 5.2):
//! orders given and how the fireteam kept them (with a probe in the
//! human's slot). The C28 order scenarios live in `crate::scenario`.
//! Owned by the **squads-orders** module; the skeleton counts nothing.

use battle_sim::Match;
use serde::{Deserialize, Serialize};

use crate::MatchReport;

/// Order counters over one match.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OrdersMetrics {
    pub orders: u32,
}

impl OrdersMetrics {
    /// Reads the tick `m` just stepped. Skeleton: nothing.
    pub fn observe(&mut self, _m: &Match) {}

    /// Once at the end. Skeleton: nothing.
    pub fn finish(&mut self) {}
}

/// The report's order lines (empty when there is nothing to say).
pub fn summary(_reports: &[MatchReport]) -> String {
    String::new()
}
