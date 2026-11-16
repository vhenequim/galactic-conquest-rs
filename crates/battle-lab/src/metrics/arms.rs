//! Arms numbers per match (`docs/design/s3-classes.md` 5.2): grenades per
//! bot-minute, kills and downs per throw, throws at covered contacts,
//! self-harm, evasion; rockets by target kind and range; sniper kill
//! distance, shots per kill, glint notices; per-class K/D and accuracy per
//! slot; packs dropped and picked up. Owned by the **arms** module; the
//! skeleton counts nothing.

use battle_sim::Match;
use serde::{Deserialize, Serialize};

use crate::MatchReport;

/// Arms counters over one match.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArmsMetrics {
    /// Per team slot.
    pub grenades: [u32; 2],
    pub rockets: [u32; 2],
}

impl ArmsMetrics {
    /// Reads the tick `m` just stepped. Skeleton: nothing.
    pub fn observe(&mut self, _m: &Match) {}

    /// Once at the end. Skeleton: nothing.
    pub fn finish(&mut self) {}
}

/// The report's arms lines (empty when there is nothing to say).
pub fn summary(_reports: &[MatchReport]) -> String {
    String::new()
}
