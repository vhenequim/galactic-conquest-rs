//! What happened in a tick: [`crate::sim::Match::step`] returns these. The
//! app turns them into effects, sounds, the kill feed and HUD changes; the
//! lab counts them; perception hears the noisy ones (through
//! [`crate::view::Sensors`] only, since they carry enemy positions).

use glam::Vec3;

use crate::agents::AgentNote;
use crate::hitbox::Zone;
use crate::ids::{BoltId, PostId, SoldierId, TeamId};

/// Why a sound was made, for hearing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoiseKind {
    Gunshot,
    Footstep,
    Land,
}

/// How far each sound carries, metres (the design's hearing radii).
pub mod noise {
    /// A rifle shot.
    pub const GUNSHOT: f32 = 100.0;
    /// A running footstep.
    pub const RUN: f32 = 18.0;
    pub const SPRINT: f32 = 28.0;
    /// Walking (the walk key, or slower than walking speed).
    pub const WALK: f32 = 6.0;
    /// Crouched footsteps are silent.
    pub const CROUCH: f32 = 0.0;
    /// Landing from a fall or jump.
    pub const LAND: f32 = 15.0;
    /// Landings slower than this (m/s, downwards) make no sound.
    pub const LAND_MIN_SPEED: f32 = 2.0;
}

/// Why a match ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReason {
    /// The loser ran out of tickets (deaths and bleeding).
    Tickets,
    /// The winner held every post for the defeat timer.
    Posts,
    /// The time limit ran out (the team with more tickets wins).
    TimeLimit,
}

/// How a match ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outcome {
    /// `None` for a draw.
    pub winner: Option<TeamId>,
    pub reason: EndReason,
    /// Seconds into the match.
    pub at: f32,
}

/// One thing that happened in a tick.
#[derive(Clone, Debug, PartialEq)]
pub enum MatchEvent {
    Spawned {
        soldier: SoldierId,
        post: PostId,
        at: Vec3,
    },
    Shot {
        soldier: SoldierId,
        bolt: BoltId,
        origin: Vec3,
        dir: Vec3,
    },
    /// A bolt hit the world or a soldier and is gone.
    Impact {
        bolt: BoltId,
        shooter: SoldierId,
        point: Vec3,
        normal: Vec3,
        on_target: bool,
    },
    /// A bolt passed close to a soldier's head without hitting (suppression).
    NearMiss {
        soldier: SoldierId,
        shooter: SoldierId,
        point: Vec3,
        distance: f32,
        /// The bolt's unit direction (its line is what the soldier saw and heard pass).
        dir: Vec3,
    },
    Damaged {
        target: SoldierId,
        shooter: SoldierId,
        amount: f32,
        zone: Zone,
        point: Vec3,
        from: Vec3,
        killed: bool,
    },
    Killed {
        victim: SoldierId,
        killer: Option<SoldierId>,
        zone: Option<Zone>,
        distance: f32,
    },
    /// A sound: gunshots, footsteps and landings, heard within `radius`.
    Noise {
        source: SoldierId,
        pos: Vec3,
        radius: f32,
        kind: NoiseKind,
    },
    Reload {
        soldier: SoldierId,
    },
    DryFire {
        soldier: SoldierId,
    },
    /// Capture progress changed noticeably (at most a few times a second per post).
    PostCharge {
        post: PostId,
        team: Option<TeamId>,
        charge: f32,
    },
    PostContested {
        post: PostId,
        contested: bool,
    },
    PostNeutralized {
        post: PostId,
        from: TeamId,
        by: Vec<SoldierId>,
    },
    PostCaptured {
        post: PostId,
        team: TeamId,
        by: Vec<SoldierId>,
    },
    Tickets {
        team: TeamId,
        left: u32,
    },
    Bleeding {
        team: TeamId,
        on: bool,
    },
    /// The defeat timer runs against `loser` (`None` seconds: cancelled).
    DefeatTimer {
        loser: TeamId,
        seconds_left: Option<f32>,
    },
    /// A bot was stuck at a stage of recovery (from `Agents::drain_notes`).
    Stuck {
        soldier: SoldierId,
        stage: u8,
        pos: Vec3,
    },
    /// Any other bot telemetry from `Agents::drain_notes` (spotting,
    /// reaction, warps, path failures, omniscience), for the lab. Not
    /// public: it can carry positions.
    Agent(AgentNote),
    MatchOver(Outcome),
}
