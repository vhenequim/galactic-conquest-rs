//! What happened in a tick: [`crate::sim::Match::step`] returns these. The
//! app turns them into effects, sounds, the kill feed and HUD changes; the
//! lab counts them; perception hears the noisy ones (through
//! [`crate::view::Sensors`] only, since they carry enemy positions).

use glam::Vec3;

use crate::agents::AgentNote;
use crate::hitbox::Zone;
use crate::ids::{BoltId, PostId, SoldierId, TeamId};
use crate::soldier::PlayerOrder;

/// Why a sound was made, for hearing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoiseKind {
    Gunshot,
    Footstep,
    Land,
    /// A rocket or grenade going off (S3).
    Explosion,
    /// A shout: a downed soldier calling for a medic (S3).
    Voice,
    /// A grenade bouncing (S3).
    Bounce,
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
    /// A rocket or grenade explosion (S3, ours).
    pub const EXPLOSION: f32 = 150.0;
    /// A downed soldier's call for a medic (S3, ours).
    pub const VOICE: f32 = 30.0;
    /// A grenade bouncing (S3, ours).
    pub const BOUNCE: f32 = 15.0;
}

/// Why a soldier really died (S3, `docs/design/s3-classes.md` 1.1). Rides
/// on [`MatchEvent::Killed`]; gate C7 counts the Republic's tickets by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum DeathCause {
    /// Shot to zero health on a side whose soldiers are destroyed (droids,
    /// and every side before T3).
    Shot,
    /// The killing hit was a head hit: no downed state.
    Headshot,
    /// Explosive damage of at least health left + 100 (overkill).
    Explosive,
    /// The third zero-health of one life.
    ThirdDown,
    /// A downed body shot to 0 or hit in the head.
    Finished,
    /// The bleed-out ran out.
    BledOut,
    /// A downed soldier gave up (hold Space; bots at a wave).
    GaveUp,
    /// A death region or the void under the map.
    KillZone,
}

/// What dealt a hit (S3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum HitCause {
    /// A blaster bolt (rifles, pistols, the sniper rifle).
    #[default]
    Bolt,
    /// One shotgun pellet.
    Pellet,
    /// A rocket's direct hit.
    Rocket,
    /// A rocket's blast.
    Splash,
    /// A grenade's blast.
    Grenade,
}

impl HitCause {
    /// Explosive damage (the overkill rule, `taken.explosive`).
    pub fn explosive(self) -> bool {
        matches!(self, HitCause::Rocket | HitCause::Splash | HitCause::Grenade)
    }
}

/// What a projectile is (S3): pellets and rockets fly as bolts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum ProjectileKind {
    #[default]
    Bolt,
    Pellet,
    Rocket,
}

/// A hands-on interaction (S3): reviving a downed friend, repairing a droid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum InteractKind {
    Revive,
    Repair,
}

/// Why an interaction stopped early.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum CancelReason {
    /// The interact key was let go (or the bot gave up the goal).
    Released,
    /// The actor moved too far from where it started, or the target left the range.
    Moved,
    /// The actor fired, sprinted, jumped, reloaded or switched weapons.
    Fired,
    /// The actor was hit (the repair beam's rule).
    Hit,
    /// The target was revived by someone else, died, or is full.
    TargetGone,
    /// No line of sight (the repair beam).
    Blocked,
}

/// Where an interaction is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum InteractPhase {
    Start,
    Done,
    Cancelled(CancelReason),
}

/// Where health came from (S3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum HealSource {
    Revive,
    Repair,
    Pickup,
}

/// What blew up (S3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum ExplosionKind {
    Rocket,
    Grenade,
}

/// What left a hand (S3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum ThrownKind {
    /// A thermal detonator.
    Grenade,
    /// A bacta and ammo pack (the dispenser).
    Pack,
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
        /// The weapon slot that fired (0 primary, 1 sidearm; S3).
        slot: u8,
        kind: ProjectileKind,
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
        /// A real death (S3: never a down).
        killed: bool,
        /// The hit downed the target (S3, T3).
        downed: bool,
        cause: HitCause,
    },
    /// A real death (public: the kill feed). Downs are never public.
    Killed {
        victim: SoldierId,
        killer: Option<SoldierId>,
        zone: Option<Zone>,
        distance: f32,
        cause: DeathCause,
    },
    /// A soldier went down (T3). Only its team ([`crate::view::TeamView`])
    /// and the shooter (through its own `Damaged { downed: true }`) learn it.
    Downed {
        victim: SoldierId,
        by: Option<SoldierId>,
        zone: Option<Zone>,
        at: Vec3,
    },
    /// A downed soldier is back up (T3; the team only).
    Revived {
        soldier: SoldierId,
        by: SoldierId,
        medic: bool,
        health: f32,
    },
    /// A revive or repair started, finished or stopped (the team; the app).
    Interaction {
        actor: SoldierId,
        target: SoldierId,
        kind: InteractKind,
        phase: InteractPhase,
    },
    /// Health given back (revive, repair beam, pack), at most 4 per second
    /// per interaction (the team; the lab).
    Healed {
        target: SoldierId,
        by: Option<SoldierId>,
        amount: f32,
        source: HealSource,
    },
    /// A downed soldier called for a medic (the team; also a `Voice` noise).
    MedicCall {
        soldier: SoldierId,
        at: Vec3,
    },
    /// A soldier changed weapon slot (S3).
    WeaponSwitch {
        soldier: SoldierId,
        slot: u8,
    },
    /// A grenade or pack left a hand (S3). Perception sees grenades only by
    /// sight or sound (through `Sensors`).
    Thrown {
        soldier: SoldierId,
        id: u32,
        kind: ThrownKind,
        origin: Vec3,
        vel: Vec3,
    },
    /// A grenade bounced (S3; also a `Bounce` noise).
    Bounce {
        id: u32,
        at: Vec3,
    },
    /// A rocket or grenade went off (S3; also an `Explosion` noise).
    Explosion {
        source: Option<SoldierId>,
        id: u32,
        kind: ExplosionKind,
        at: Vec3,
        radius: f32,
    },
    /// A pack landed and can be picked up (S3; the team).
    PickupDropped {
        id: u32,
        owner: SoldierId,
        at: Vec3,
    },
    /// A soldier picked a pack up (S3; the team).
    PickedUp {
        id: u32,
        soldier: SoldierId,
        health: f32,
        clips: u8,
        grenades: u8,
    },
    /// The human gave its fireteam an order (S3; the team).
    Order {
        from: SoldierId,
        order: PlayerOrder,
    },
    /// A team's spawn wave came (S3; public, like the spawn screen's timer).
    Wave {
        team: TeamId,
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
