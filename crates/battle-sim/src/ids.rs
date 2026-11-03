//! Small ids shared by the simulation, the bots and the app.

use serde::{Deserialize, Serialize};

/// A soldier of a match: the index into [`crate::sim::Match::soldiers`],
/// fixed for the whole match (a respawn keeps the id).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SoldierId(pub u16);

impl SoldierId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// A team by its mission number: 1 and 2 are the armies (1 is the Empire
/// on tat2g_con). Locals (3 and up) are not part of S2.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TeamId(pub u8);

impl TeamId {
    pub const ONE: TeamId = TeamId(1);
    pub const TWO: TeamId = TeamId(2);

    /// 0 for team 1, 1 for team 2: the index into per-team arrays.
    pub fn slot(self) -> usize {
        usize::from(self.0 != 1)
    }

    /// The team of a per-team array slot.
    pub fn from_slot(slot: usize) -> TeamId {
        if slot == 0 { TeamId::ONE } else { TeamId::TWO }
    }

    /// The other army.
    pub fn other(self) -> TeamId {
        if self.0 == 1 { TeamId::TWO } else { TeamId::ONE }
    }
}

/// A command post: the index into `BattleScene::command_posts` (the
/// objective's posts, in the mission's order).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PostId(pub u8);

impl PostId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// A bolt in flight, unique for the match.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BoltId(pub u32);

/// Simulation steps since the match started.
pub type Tick = u64;
