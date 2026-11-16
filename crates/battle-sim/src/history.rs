//! Recent soldier states, so perception can see the world as it was a
//! short reaction lag ago (a bot's percepts are always slightly old, like
//! a human's). A ring buffer of [`Snapshot`]s, one per tick.

use std::collections::VecDeque;

use glam::Vec3;

use crate::ids::{SoldierId, TeamId, Tick};

/// What could be seen of one soldier at one tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoldierSnap {
    pub id: SoldierId,
    pub team: TeamId,
    pub alive: bool,
    pub feet: Vec3,
    pub velocity: Vec3,
    pub eye: Vec3,
    pub chest: Vec3,
    pub head: Vec3,
    pub view_dir: Vec3,
    pub crouched: bool,
    pub sprinting: bool,
    /// Fired during this tick or the ones just before (muzzle flash).
    pub firing: bool,
    /// Lying downed (T3): visible as a body, never as standing.
    pub downed: bool,
    /// Looking through a sniper scope (the glint, S3).
    pub scoped: bool,
    /// Kneeling over a revive or holding a repair beam (visible, S3).
    pub busy: bool,
}

/// Every soldier at one tick, in id order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub tick: Tick,
    pub soldiers: Vec<SoldierSnap>,
}

/// The last few ticks of snapshots.
#[derive(Clone, Debug)]
pub struct History {
    ticks: usize,
    ring: VecDeque<Snapshot>,
}

impl History {
    /// Keeps `seconds` of history at `tick_hz`.
    pub fn new(seconds: f32, tick_hz: u32) -> History {
        let ticks = ((seconds * tick_hz as f32).ceil() as usize).max(1);
        History { ticks, ring: VecDeque::with_capacity(ticks + 1) }
    }

    pub fn push(&mut self, snap: Snapshot) {
        if self.ring.len() == self.ticks {
            self.ring.pop_front();
        }
        self.ring.push_back(snap);
    }

    pub fn latest(&self) -> Option<&Snapshot> {
        self.ring.back()
    }

    /// The snapshot `ticks_ago` ticks before the latest, or the oldest kept.
    pub fn ago(&self, ticks_ago: usize) -> Option<&Snapshot> {
        let n = self.ring.len();
        if n == 0 {
            return None;
        }
        self.ring.get(n - 1 - ticks_ago.min(n - 1))
    }

    pub fn len(&self) -> usize {
        self.ring.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ring.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_last_ticks() {
        let mut h = History::new(0.05, 100);
        assert!(h.ago(3).is_none());
        for t in 0..10 {
            h.push(Snapshot { tick: t, soldiers: Vec::new() });
        }
        assert_eq!(h.len(), 5);
        assert_eq!(h.latest().unwrap().tick, 9);
        assert_eq!(h.ago(2).unwrap().tick, 7);
        assert_eq!(h.ago(99).unwrap().tick, 5);
    }
}
