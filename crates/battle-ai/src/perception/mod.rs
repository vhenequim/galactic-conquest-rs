//! Perception: the only code allowed to call `MatchView::sensors()` (a
//! source test in `lib.rs` checks it). It turns ground truth into what a
//! bot could have noticed: sight through a view cone with awareness that
//! builds up over time and line-of-sight rays against bullet-blocking
//! shapes, hearing of gunshots, footsteps and landings, near misses and
//! damage directions, memory of last known positions, and squad callouts.
//! Everything downstream (aim, decisions, squads) reads [`Perception`]
//! only.
//!
//! Skeleton state: nothing is perceived yet.

use battle_sim::{MatchView, SoldierId};
use glam::Vec3;

use crate::profile::BotProfile;

/// Where a contact's knowledge came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Seen,
    Heard,
    /// A squad mate's callout.
    Told,
    /// Took damage from that direction.
    Hit,
}

/// A remembered enemy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Contact {
    /// Known identity (heard contacts may have none).
    pub soldier: Option<SoldierId>,
    pub pos: Vec3,
    pub vel: Vec3,
    /// Match seconds when last seen or heard.
    pub last: f32,
    pub source: Source,
    /// 0..1.
    pub confidence: f32,
    pub visible_now: bool,
}

/// One bot's percepts.
#[derive(Debug, Clone, Default)]
pub struct Perception {
    pub contacts: Vec<Contact>,
    /// Awareness building up per enemy, 0..1.
    pub awareness: Vec<(SoldierId, f32)>,
}

impl Perception {
    /// Senses for bot `me` this tick. Skeleton: perceives nothing.
    pub fn update(&mut self, _me: SoldierId, _view: &MatchView<'_>, _profile: &BotProfile) {}
}
