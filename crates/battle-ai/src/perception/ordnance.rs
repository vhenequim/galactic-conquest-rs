//! What a bot perceives of ordnance (`docs/design/s3-classes.md` 3.6 and
//! 3.7): grenades seen in flight or heard bouncing, rockets seen coming,
//! and a scoped sniper's glint. Owned by the **arms** module; this file is
//! the only place perception reads `Sensors::grenades()` and rockets. The
//! skeleton senses nothing and the glint changes nothing.
//!
//! Information rule (gate C20): a grenade is known only by sight (in the
//! view cone, a clear line, within 40 m), by its bounce within hearing, or
//! by a squadmate's "Grenade!"; never from the true list alone.

use battle_sim::history::SoldierSnap;
use battle_sim::{MatchView, SoldierId};
use glam::Vec3;

use super::Perception;
use crate::profile::BotProfile;

/// A grenade a bot knows of.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeenGrenade {
    pub id: u32,
    /// Where the bot believes it is, and where it will come to rest.
    pub pos: Vec3,
    pub landing: Vec3,
    /// Match seconds when last seen or heard.
    pub last: f32,
}

/// A bot's ordnance percepts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OrdnanceSense {
    pub grenades: Vec<SeenGrenade>,
    /// A rocket seen flying at the bot: its position and direction.
    pub rocket: Option<(Vec3, Vec3)>,
}

/// Updates `p`'s ordnance percepts for bot `me` (called at the end of every
/// perception update). Skeleton: nothing.
pub fn sense(_p: &mut Perception, _me: SoldierId, _view: &MatchView<'_>, _profile: &BotProfile) {}

/// How much faster a bot notices `s` (the glint of a scoped sniper facing
/// it: 2 in the design). Skeleton: 1, no change.
pub fn awareness_scale(_s: &SoldierSnap) -> f32 {
    1.0
}
