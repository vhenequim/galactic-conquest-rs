//! Sound: the game's own sounds, read from the install at start-up, with
//! the synthesized placeholders as the fallback.
//!
//! What plays. Every soldier fires, walks, hurts and dies with the sounds
//! of its own side or class, as `assets/sounds.ron` maps them ([`table`]):
//! on Mos Eisley's Galactic Civil War mission the E-11 and the A280, on
//! the Clone Wars one the DC-15A, the B1's E-5 and the B2's wrist
//! blaster, clone footsteps and droid clank. Shared: bolt impacts (ground
//! and wall variants), the bolt's hum at a near miss, reload and dry
//! fire, the command post stingers and the defeat-timer beep. The
//! player's side's officer announces posts captured and lost, bleeding
//! and low tickets; the side's battle music plays low (start, middle and
//! end by the player's tickets; victory or defeat at the end) over the
//! map's ambient loop. The hit tick, headshot ding and kill confirm stay
//! synthesized: the game has no such sounds.
//!
//! Where it plays. Other soldiers' sounds are positional: Bevy's spatial
//! audio pans them (the listener sits on the world camera), and
//! [`falloff`] fades them with distance by each sound property's own
//! `MinDistance`, `MaxDistance` and `RollOff`, scaled by the tuning.
//! Beyond `audio.distant_from` a shot plays its distant copy (low-passed;
//! the game's impacts are silent from 60 m anyway); a wall between any
//! sound and the ear (one ray through the map's collision) makes it
//! quieter and dull too, and a sound behind the listener plays a little
//! quieter (`audio.behind_gain`), a cue rodio's left/right pan lacks.
//! Positional sounds are lifted by [`SPATIAL_COMPENSATION`] so a sound
//! straight ahead is as loud as a non-positional one.
//!
//! How much plays. At most a few copies of one sound play at once
//! ([`SoundKind::voices`]), loudest first: a 56-soldier firefight would
//! otherwise start hundreds a second. The announcer is one voice: a line
//! that comes while another plays waits its turn. Suppression muffles everything but
//! the player's own rifle, hits and the shots aimed at them
//! ([`SoundKind::muffled`]). Volumes are in `tuning.ron` (`audio`:
//! master, sfx, music, voice, ambience) and reload with it.
//!
//! Callouts: the bots' own (`AgentNote::Callout` from the simulation:
//! contact, taking fire, man down, moving, covering, reloading) play by
//! themselves ([`route`]); anything else can write a [`Callout`] (a
//! soldier, where it is, what it says: [`CalloutKind`]). The soldier's
//! side's chatter line plays there (`callouts` in the table; the droids
//! say "Roger roger" when they move), one per soldier every
//! [`CALLOUT_GAP`] seconds.
//!
//! Loading runs on a thread ([`load`]); the synthesized sounds play until
//! it is done, and for anything the install lacks.

pub mod load;
pub mod music;
pub mod route;
pub mod table;

use std::collections::{HashMap, VecDeque};
use std::f32::consts::TAU;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use battle_sim::{SoldierId, TeamId};
use bevy::audio::{AudioPlayer, AudioSource, PlaybackSettings, SpatialListener, SpatialScale, Volume};
use bevy::prelude::*;

use crate::camera::WorldCamera;
use crate::game::MatchRes;
use load::{ANY, ClipParams, LoadRequest, LoadedSounds, SetKey, Surface};

/// Positional sounds are multiplied by this: rodio's pan gives a sound
/// straight ahead 0.75 per channel (1.0 and 0.5 fully to one side), a
/// non-positional one plays at 1.0.
pub const SPATIAL_COMPENSATION: f32 = 4.0 / 3.0;

/// Sample rate of the synthesized sounds.
pub const RATE: u32 = 44_100;

/// Every sound the game makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SoundKind {
    /// The player's own rifle.
    Blaster,
    EnemyBlaster,
    HitTick,
    Headshot,
    Kill,
    /// A running footstep.
    Footstep,
    Land,
    Reload,
    DryFire,
    /// The player is hit.
    Hurt,
    FriendBlaster,
    Whiz,
    Captured,
    Lost,
    Neutralized,
    Alarm,
    /// A walking footstep.
    Walk,
    /// Another soldier is hit.
    Pain,
    Death,
    /// A bolt hit a wall.
    Impact,
    /// A bolt hit the ground.
    ImpactGround,
    /// A bot's callout ([`Callout`]).
    Callout,
    AnnounceCaptured,
    AnnounceLost,
    AnnounceEnemyCaptured,
    AnnounceUsBleeding,
    AnnounceEnemyBleeding,
    AnnounceDefeatNear,
    AnnounceVictoryNear,
}

/// Which volume a sound follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bus {
    Sfx,
    Voice,
}

impl SoundKind {
    pub const ALL: [SoundKind; 29] = [
        SoundKind::Blaster,
        SoundKind::EnemyBlaster,
        SoundKind::HitTick,
        SoundKind::Headshot,
        SoundKind::Kill,
        SoundKind::Footstep,
        SoundKind::Land,
        SoundKind::Reload,
        SoundKind::DryFire,
        SoundKind::Hurt,
        SoundKind::FriendBlaster,
        SoundKind::Whiz,
        SoundKind::Captured,
        SoundKind::Lost,
        SoundKind::Neutralized,
        SoundKind::Alarm,
        SoundKind::Walk,
        SoundKind::Pain,
        SoundKind::Death,
        SoundKind::Impact,
        SoundKind::ImpactGround,
        SoundKind::Callout,
        SoundKind::AnnounceCaptured,
        SoundKind::AnnounceLost,
        SoundKind::AnnounceEnemyCaptured,
        SoundKind::AnnounceUsBleeding,
        SoundKind::AnnounceEnemyBleeding,
        SoundKind::AnnounceDefeatNear,
        SoundKind::AnnounceVictoryNear,
    ];

    /// Most copies playing at once; more are dropped.
    pub fn voices(self) -> usize {
        match self {
            SoundKind::EnemyBlaster | SoundKind::FriendBlaster => 10,
            SoundKind::Blaster
            | SoundKind::Footstep
            | SoundKind::Walk
            | SoundKind::Impact
            | SoundKind::ImpactGround => 6,
            SoundKind::Whiz | SoundKind::Pain | SoundKind::Death => 3,
            SoundKind::Callout => 2,
            k if k.is_announcer() => 1,
            _ => 4,
        }
    }

    /// The kind its voices are counted under: the announcer's lines share
    /// one voice (one officer), every other kind has its own.
    pub fn voice_key(self) -> SoundKind {
        if self.is_announcer() { SoundKind::AnnounceCaptured } else { self }
    }

    /// The rifles: the only sounds that carry far enough to play their
    /// distant copy (the game's impacts are silent from 60 m).
    pub fn is_fire(self) -> bool {
        matches!(self, SoundKind::Blaster | SoundKind::FriendBlaster | SoundKind::EnemyBlaster)
    }

    /// The volume factor of this sound while suppression muffles the
    /// world to `muffle`: the player's own rifle, hits and kills, and the
    /// shots aimed at them (enemy fire and the whiz of a near miss, the
    /// cues of being shot at) stay clear.
    pub fn muffled(self, muffle: f32) -> f32 {
        match self {
            SoundKind::Blaster
            | SoundKind::HitTick
            | SoundKind::Headshot
            | SoundKind::Kill
            | SoundKind::Hurt
            | SoundKind::Whiz
            | SoundKind::EnemyBlaster => 1.0,
            _ => muffle.clamp(0.0, 1.0),
        }
    }

    /// How many synthesized variations are made (picked in turn).
    pub fn variants(self) -> u32 {
        match self {
            SoundKind::Footstep => 4,
            SoundKind::Blaster => 3,
            _ => 1,
        }
    }

    /// The announcer's lines.
    pub fn is_announcer(self) -> bool {
        matches!(
            self,
            SoundKind::AnnounceCaptured
                | SoundKind::AnnounceLost
                | SoundKind::AnnounceEnemyCaptured
                | SoundKind::AnnounceUsBleeding
                | SoundKind::AnnounceEnemyBleeding
                | SoundKind::AnnounceDefeatNear
                | SoundKind::AnnounceVictoryNear
        )
    }

    pub fn bus(self) -> Bus {
        match self {
            SoundKind::Hurt | SoundKind::Pain | SoundKind::Death | SoundKind::Callout => Bus::Voice,
            k if k.is_announcer() => Bus::Voice,
            _ => Bus::Sfx,
        }
    }

    /// Least seconds between two plays (the announcer does not chatter).
    pub fn cooldown(self) -> f32 {
        match self {
            SoundKind::Hurt => 0.6,
            SoundKind::AnnounceUsBleeding | SoundKind::AnnounceEnemyBleeding => 30.0,
            k if k.is_announcer() => 2.5,
            _ => 0.0,
        }
    }

    /// Whether its sounds belong to a side (the soldier's, or the
    /// viewer's) rather than to everyone.
    fn per_side(self) -> bool {
        matches!(
            self,
            SoundKind::Blaster
                | SoundKind::EnemyBlaster
                | SoundKind::FriendBlaster
                | SoundKind::Footstep
                | SoundKind::Walk
                | SoundKind::Land
                | SoundKind::Hurt
                | SoundKind::Pain
                | SoundKind::Death
        ) || self.is_announcer()
    }

    /// The set of the game's sounds this kind plays.
    fn set_key(self, slot: u8) -> SetKey {
        let kind = match self {
            SoundKind::EnemyBlaster | SoundKind::FriendBlaster => SoundKind::Blaster,
            SoundKind::Pain => SoundKind::Hurt,
            k => k,
        };
        match kind {
            SoundKind::Impact => SetKey::Impact(Surface::Wall),
            SoundKind::ImpactGround => SetKey::Impact(Surface::Ground),
            k => SetKey::Kind(k, if k.per_side() { slot } else { ANY }),
        }
    }

    /// The synthesized sound that stands in for it, if any.
    fn synth_kind(self) -> Option<SoundKind> {
        match self {
            SoundKind::Walk => Some(SoundKind::Footstep),
            SoundKind::Pain
            | SoundKind::Death
            | SoundKind::Impact
            | SoundKind::ImpactGround
            | SoundKind::Callout
            | SoundKind::AnnounceCaptured
            | SoundKind::AnnounceLost
            | SoundKind::AnnounceEnemyCaptured
            | SoundKind::AnnounceUsBleeding
            | SoundKind::AnnounceEnemyBleeding
            | SoundKind::AnnounceDefeatNear
            | SoundKind::AnnounceVictoryNear => None,
            k => Some(k),
        }
    }
}

/// What a bot calls out: the simulation's callouts
/// (`battle_sim::agents::CalloutKind`) and a few more lines the table has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CalloutKind {
    /// Enemy spotted.
    Contact,
    TakingFire,
    Moving,
    ManDown,
    /// Giving cover fire.
    Covering,
    Reloading,
    Grenade,
    NeedMedic,
    EnemyDown,
    /// "Yes sir" / "Roger roger".
    Acknowledge,
}

impl CalloutKind {
    pub const ALL: [CalloutKind; 10] = [
        CalloutKind::Contact,
        CalloutKind::TakingFire,
        CalloutKind::Moving,
        CalloutKind::ManDown,
        CalloutKind::Covering,
        CalloutKind::Reloading,
        CalloutKind::Grenade,
        CalloutKind::NeedMedic,
        CalloutKind::EnemyDown,
        CalloutKind::Acknowledge,
    ];

    /// Its name in the sound table.
    pub fn key(self) -> &'static str {
        match self {
            CalloutKind::Contact => "contact",
            CalloutKind::TakingFire => "taking_fire",
            CalloutKind::Moving => "moving",
            CalloutKind::ManDown => "man_down",
            CalloutKind::Covering => "covering",
            CalloutKind::Reloading => "reloading",
            CalloutKind::Grenade => "grenade",
            CalloutKind::NeedMedic => "need_medic",
            CalloutKind::EnemyDown => "enemy_down",
            CalloutKind::Acknowledge => "acknowledge",
        }
    }
}

impl From<battle_sim::agents::CalloutKind> for CalloutKind {
    fn from(k: battle_sim::agents::CalloutKind) -> Self {
        use battle_sim::agents::CalloutKind as Sim;
        match k {
            Sim::Contact => CalloutKind::Contact,
            Sim::TakingFire => CalloutKind::TakingFire,
            Sim::ManDown => CalloutKind::ManDown,
            Sim::Moving => CalloutKind::Moving,
            Sim::Covering => CalloutKind::Covering,
            Sim::Reloading => CalloutKind::Reloading,
            Sim::Grenade => CalloutKind::Grenade,
            Sim::NeedMedic => CalloutKind::NeedMedic,
            Sim::EnemyDown => CalloutKind::EnemyDown,
            Sim::Acknowledge => CalloutKind::Acknowledge,
            // S3: no line of their own yet (the app module maps them).
            Sim::Reviving => CalloutKind::Covering,
            Sim::Rocket => CalloutKind::Grenade,
        }
    }
}

/// Mono samples in -1..1 at [`RATE`]; empty for the kinds that have no
/// synthesized sound.
pub fn synth(kind: SoundKind, variant: u32) -> Vec<f32> {
    let mut noise = Noise(0x2545_f491_4f6c_dd1d ^ (u64::from(variant) + 1).wrapping_mul(0x9e37_79b9));
    let v = variant as f32;
    match kind {
        SoundKind::Blaster | SoundKind::EnemyBlaster | SoundKind::FriendBlaster => {
            let enemy = kind == SoundKind::EnemyBlaster;
            let (f0, f1) = match kind {
                SoundKind::EnemyBlaster => (1100.0, 180.0),
                SoundKind::FriendBlaster => (1600.0, 320.0),
                _ => (1900.0 + 60.0 * v, 260.0),
            };
            let len = if enemy { 0.24 } else { 0.2 };
            let mut phase = 0.0f32;
            render(len, |t, _| {
                let f = f0 * (f1 / f0).powf(t / len);
                phase += TAU * f / RATE as f32;
                let tone = phase.sin() + 0.35 * (phase * 2.0).sin() + 0.2 * (phase * 3.0).sin().signum();
                let hiss = noise.next() * (-t * 90.0).exp();
                let env = (t * 600.0).min(1.0) * (-t * 14.0).exp();
                (tone * 0.45 + hiss * 0.5) * env
            })
        }
        SoundKind::HitTick => render(0.05, |t, _| {
            let env = (-t * 120.0).exp();
            ((TAU * 2600.0 * t).sin() * 0.6 + noise.next() * 0.25 * (-t * 400.0).exp()) * env
        }),
        SoundKind::Headshot => render(0.4, |t, _| {
            let env = (t * 2000.0).min(1.0) * (-t * 9.0).exp();
            let f = 1480.0;
            ((TAU * f * t).sin() + 0.5 * (TAU * 2.0 * f * t).sin() + 0.2 * (TAU * 3.01 * f * t).sin()) * 0.4 * env
        }),
        SoundKind::Kill => render(0.5, |t, _| {
            let f = if t < 0.09 { 880.0 } else { 1320.0 };
            let local = if t < 0.09 { t } else { t - 0.09 };
            let env = (local * 1500.0).min(1.0) * (-local * 8.0).exp();
            ((TAU * f * t).sin() + 0.35 * (TAU * 2.0 * f * t).sin()) * 0.45 * env
        }),
        SoundKind::Footstep | SoundKind::Walk => {
            let mut low = 0.0f32;
            let k = 0.18 + 0.04 * v;
            render(0.11, |t, _| {
                low += (noise.next() - low) * k;
                let env = (t * 400.0).min(1.0) * (-t * 45.0).exp();
                low * 1.6 * env
            })
        }
        SoundKind::Land => {
            let mut low = 0.0f32;
            render(0.22, |t, _| {
                low += (noise.next() - low) * 0.06;
                let env = (t * 300.0).min(1.0) * (-t * 18.0).exp();
                (low * 2.5 + (TAU * 70.0 * t).sin() * 0.5) * env
            })
        }
        SoundKind::Reload => render(0.3, |t, _| {
            let click = |t0: f32, f: f32| {
                let l = t - t0;
                if l < 0.0 { 0.0 } else { (TAU * f * l).sin() * (-l * 90.0).exp() }
            };
            (click(0.0, 1800.0) + click(0.17, 1400.0)) * 0.5 + noise.next() * 0.05 * (-t * 20.0).exp()
        }),
        SoundKind::DryFire => {
            render(0.04, |t, _| ((TAU * 3200.0 * t).sin() * 0.4 + noise.next() * 0.2) * (-t * 150.0).exp())
        }
        SoundKind::Hurt => render(0.18, |t, _| {
            let env = (t * 500.0).min(1.0) * (-t * 16.0).exp();
            ((TAU * 110.0 * t).sin().signum() * 0.3 + noise.next() * 0.3) * env
        }),
        SoundKind::Whiz => {
            // A falling hiss: a bolt passing close.
            let mut low = 0.0f32;
            render(0.25, |t, _| {
                low += (noise.next() - low) * (0.5 - t);
                let env = (t * 40.0).min(1.0) * (-((t - 0.08) * 18.0).powi(2)).exp();
                (low * 1.4 + (TAU * (900.0 - 1800.0 * t) * t).sin() * 0.2) * env
            })
        }
        SoundKind::Captured | SoundKind::Lost | SoundKind::Neutralized => {
            // Three notes: rising (captured), falling (lost), flat (neutralised).
            let notes: [f32; 3] = match kind {
                SoundKind::Captured => [660.0, 880.0, 1320.0],
                SoundKind::Lost => [880.0, 660.0, 440.0],
                _ => [660.0, 660.0, 880.0],
            };
            render(0.55, |t, _| {
                let k = ((t / 0.15) as usize).min(2);
                let local = t - 0.15 * k as f32;
                let env = (local * 800.0).min(1.0) * (-local * 7.0).exp();
                let f = notes[k];
                ((TAU * f * t).sin() + 0.3 * (TAU * 2.0 * f * t).sin()) * 0.4 * env
            })
        }
        SoundKind::Alarm => render(0.6, |t, _| {
            let on = ((t * 5.0) as u32).is_multiple_of(2);
            let env = if on { (-(t % 0.2) * 6.0).exp() } else { 0.0 };
            (TAU * 520.0 * t).sin().signum() * 0.25 * env
        }),
        _ => Vec::new(),
    }
}

/// Samples `len` seconds of `f(t, i)`, clamped to -1..1.
fn render(len: f32, mut f: impl FnMut(f32, usize) -> f32) -> Vec<f32> {
    let n = (len * RATE as f32) as usize;
    (0..n).map(|i| f(i as f32 / RATE as f32, i).clamp(-1.0, 1.0)).collect()
}

/// White noise in -1..1.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 23) as f32 - 1.0
    }
}

/// A 16-bit mono PCM WAV file of the samples.
pub fn wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// How loud a sound is at `distance` metres: full up to `min`, silent
/// from `max`, and `(1 - x)^roll_off` between (`x` the share of the way
/// from `min` to `max`).
pub fn falloff(distance: f32, min: f32, max: f32, roll_off: f32) -> f32 {
    if distance <= min {
        return 1.0;
    }
    if distance >= max || max <= min {
        return 0.0;
    }
    (1.0 - (distance - min) / (max - min)).powf(roll_off.max(0.0))
}

/// Positions are scaled by this before Bevy's spatial audio sees them, so
/// every distance on a map is under 1 and rodio's own inverse-square
/// attenuation (clamped at 1) never applies: [`falloff`] does it.
pub const SPATIAL_SCALE: f32 = 1.0 / 2000.0;

/// The ears of the listener, metres apart.
pub const EAR_GAP: f32 = 0.5;

/// The listener: rodio 0.22's `Spatial` gives the ear *farther* from the
/// sound the louder channel (`((left - right) / gap + 1) / 4 + 0.5` for
/// the left), so the ears are placed swapped to pan a sound on the left
/// to the left.
pub fn listener() -> SpatialListener {
    SpatialListener { left_ear_offset: Vec3::X * EAR_GAP / 2.0, right_ear_offset: Vec3::NEG_X * EAR_GAP / 2.0 }
}

/// Play a sound now; `volume` scales its tuned volume.
#[derive(Message, Debug, Clone, Copy)]
pub struct Sound {
    pub kind: SoundKind,
    pub volume: f32,
    /// Where it happens; `None`: at the listener (the player's own
    /// sounds, the announcer).
    pub at: Option<Vec3>,
    /// The soldier making it, whose side's sounds play; `None`: the
    /// viewer's side.
    pub soldier: Option<SoldierId>,
}

impl Sound {
    pub fn new(kind: SoundKind) -> Sound {
        Sound { kind, volume: 1.0, at: None, soldier: None }
    }

    /// Made by `soldier` at `at`.
    pub fn at(kind: SoundKind, at: Vec3, soldier: Option<SoldierId>) -> Sound {
        Sound { kind, volume: 1.0, at: Some(at), soldier }
    }

    /// Made by `soldier`, at the listener.
    pub fn by(kind: SoundKind, soldier: SoldierId) -> Sound {
        Sound { soldier: Some(soldier), ..Sound::new(kind) }
    }

    pub fn volume(self, volume: f32) -> Sound {
        Sound { volume, ..self }
    }
}

/// A bot calls out: its side's chatter line plays where it stands. The
/// bots' own callouts arrive this way from [`route`].
#[derive(Message, Debug, Clone, Copy)]
pub struct Callout {
    pub soldier: SoldierId,
    pub at: Vec3,
    pub kind: CalloutKind,
}

/// Least seconds between two callouts of one soldier.
pub const CALLOUT_GAP: f32 = 4.0;

/// A playing sound, counted against its kind's voices.
#[derive(Component, Debug, Clone, Copy)]
pub struct Voice(pub SoundKind);

/// Clips of one set: each with its dull copy, if any.
struct ClipSet {
    params: ClipParams,
    clips: Vec<(Handle<AudioSource>, Option<Handle<AudioSource>>)>,
}

/// The sounds: the game's, once loaded, and the synthesized ones.
#[derive(Resource, Default)]
pub struct SoundBank {
    synth: Vec<(SoundKind, Vec<Handle<AudioSource>>)>,
    sets: HashMap<SetKey, ClipSet>,
    class_slot: Vec<u8>,
    team_slot: [u8; 2],
    /// The game's sounds are in.
    pub real: bool,
    next: u32,
    rng: u64,
    last_pick: HashMap<SetKey, usize>,
    last_played: HashMap<SoundKind, f32>,
    last_callout: HashMap<SoldierId, f32>,
    /// Announcer lines waiting for the officer to finish, with when they came.
    announce_queue: VecDeque<(Sound, f32)>,
    stats: PlayStats,
}

/// What played since the last report (`RUST_LOG=battle::audio=debug`).
#[derive(Debug, Default, Clone, Copy)]
struct PlayStats {
    played: u32,
    positional: u32,
    dull: u32,
    occluded: u32,
    /// Bots' callouts among the played.
    callouts: u32,
    /// Over their kind's voices.
    dropped: u32,
    since: f32,
}

impl SoundBank {
    fn random(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }

    /// The faction slot of a soldier (by its class), or of the viewer's team.
    fn slot(&self, m: Option<&battle_sim::Match>, soldier: Option<SoldierId>, viewer: TeamId) -> u8 {
        let by_class = soldier.and_then(|id| m?.soldier(id)).and_then(|s| self.class_slot.get(s.class).copied());
        by_class.unwrap_or(self.team_slot[viewer.slot()])
    }
}

/// The loading thread's result, until it arrives.
#[derive(Resource, Default)]
pub struct SoundLoading(Option<Mutex<Receiver<Result<LoadedSounds, String>>>>);

/// Plays [`Sound`] and [`Callout`] messages; `muted` keeps the messages
/// but plays nothing. `lvl_dir` is the install's `_lvl_pc` folder: the
/// game's sounds load from it (`None`: the synthesized sounds only).
pub struct SoundPlugin {
    pub muted: bool,
    pub lvl_dir: Option<PathBuf>,
    /// The sound table; `None`: the shipped one.
    pub table: Option<PathBuf>,
}

/// Where the sounds come from, for the start-up system.
#[derive(Resource, Clone)]
struct SoundSource {
    lvl_dir: Option<PathBuf>,
    table: PathBuf,
}

impl Plugin for SoundPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<Sound>()
            .add_message::<Callout>()
            .init_resource::<SoundBank>()
            .init_resource::<SoundLoading>()
            .init_resource::<route::AnnounceState>()
            .init_resource::<music::MusicPlayer>();
        if !self.muted {
            app.insert_resource(SoundSource {
                lvl_dir: self.lvl_dir.clone(),
                table: self.table.clone().unwrap_or_else(table::default_path),
            })
            .add_systems(Startup, (build_bank, start_loading))
            .add_systems(
                Update,
                (
                    receive_sounds,
                    attach_listener,
                    route::match_sounds,
                    play_sounds,
                    music::drive_music,
                    music::mix_loops,
                )
                    .chain()
                    .after(crate::FrameSet::Hud),
            );
        }
    }
}

fn build_bank(mut bank: ResMut<SoundBank>, mut sources: ResMut<Assets<AudioSource>>) {
    bank.rng = 0x9e37_79b9_7f4a_7c15;
    for kind in SoundKind::ALL {
        let handles: Vec<_> = (0..kind.variants())
            .map(|v| synth(kind, v))
            .filter(|s| !s.is_empty())
            .map(|s| sources.add(AudioSource { bytes: Arc::from(wav(&s, RATE)) }))
            .collect();
        bank.synth.push((kind, handles));
    }
}

/// Starts loading the game's sounds for the match on a thread.
fn start_loading(
    source: Res<SoundSource>,
    game: Option<Res<MatchRes>>,
    tuning: Res<crate::TuningRes>,
    mut loading: ResMut<SoundLoading>,
) {
    let (Some(lvl_dir), Some(game)) = (source.lvl_dir.clone(), game) else { return };
    let m = &game.0;
    let (table, err) = table::SoundTable::load_or_shipped(&source.table);
    if let Some(e) = err {
        warn!("sound table: {e}; using the built-in one");
    }
    let setup = m.setup();
    let req = LoadRequest {
        lvl_dir,
        mission: setup.mission.clone(),
        classes: m.classes().iter().map(|c| c.class.clone()).collect(),
        // Each team's sounds (its voice, the enemy's rifle) are its first
        // soldier's class's, looked up per class (the GCW: the team's one
        // class, as before; the CIS: the B1).
        team_classes: [battle_sim::TeamId::ONE, battle_sim::TeamId::TWO].map(|t| {
            let i = setup.class_index(t, 0);
            m.classes().get(i).map_or_else(|| setup.team(t).class.clone(), |c| c.class.clone())
        }),
        viewer: setup.human.map_or(0, |t| t.slot()),
        table,
        dull_cutoff: tuning.0.audio.dull_cutoff,
    };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("sound loader".into())
        .spawn(move || {
            let _ = tx.send(load::load(&req));
        })
        .map_err(|e| warn!("cannot start the sound loader: {e}"))
        .ok();
    loading.0 = Some(Mutex::new(rx));
}

/// Takes the loaded sounds in: clips into assets, the ambient loop and
/// the opening music started.
fn receive_sounds(
    mut commands: Commands,
    mut loading: ResMut<SoundLoading>,
    mut bank: ResMut<SoundBank>,
    mut player: ResMut<music::MusicPlayer>,
    mut sources: ResMut<Assets<AudioSource>>,
) {
    let Some(rx) = &loading.0 else { return };
    let got = match rx.lock() {
        Ok(rx) => match rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("the sound loader stopped".into()),
        },
        Err(_) => Err("the sound loader stopped".into()),
    };
    loading.0 = None;
    let loaded = match got {
        Ok(l) => l,
        Err(e) => {
            warn!("game sounds not loaded ({e}); playing the synthesized ones");
            return;
        }
    };
    let mut add = |bytes: load::Wav| sources.add(AudioSource { bytes });
    let clips = loaded.clip_count();
    for (key, set) in loaded.sets {
        let clips = set.clips.into_iter().map(|c| (add(c.near), c.far.map(&mut add))).collect();
        bank.sets.insert(key, ClipSet { params: set.params, clips });
    }
    bank.class_slot = loaded.class_slot;
    bank.team_slot = loaded.team_slot;
    bank.real = true;
    for (bytes, gain) in loaded.ambience {
        commands.spawn((
            AudioPlayer(add(bytes)),
            PlaybackSettings::LOOP.with_volume(Volume::SILENT),
            music::Loop { gain, music: false },
        ));
    }
    player.start(loaded.music.map(Arc::new), loaded.first_music);
    info!(
        "game sounds ({}): {} sets, {} clips loaded in {:.0} ms",
        loaded.sub_level,
        bank.sets.len(),
        clips,
        loaded.millis
    );
    if !loaded.missing.is_empty() {
        warn!("sounds not in the install (synthesized or silent): {}", loaded.missing.join(", "));
    }
}

/// Puts the listener on the world camera.
fn attach_listener(mut commands: Commands, cams: Query<Entity, (With<WorldCamera>, Without<SpatialListener>)>) {
    for e in &cams {
        commands.entity(e).insert(listener());
    }
}

/// One sound to play, before the voices are handed out.
struct Wanted {
    sound: Sound,
    key: Option<SetKey>,
    gain: f32,
    at: Option<Vec3>,
    distance: f32,
    /// The soldier whose callout this is.
    caller: Option<SoldierId>,
}

/// Announcer lines wait at most this long for the officer, seconds.
const ANNOUNCE_WAIT: f32 = 8.0;

#[allow(clippy::too_many_arguments)]
fn play_sounds(
    mut commands: Commands,
    mut sounds: MessageReader<Sound>,
    mut callouts: MessageReader<Callout>,
    mut bank: ResMut<SoundBank>,
    tuning: Res<crate::TuningRes>,
    suppression: Option<Res<crate::feedback::Suppression>>,
    game: Option<Res<MatchRes>>,
    time: Res<Time<Real>>,
    playing: Query<&Voice>,
    ear: Query<&GlobalTransform, With<WorldCamera>>,
) {
    let a = &tuning.0.audio;
    let master = a.volume;
    // Suppressed: everything but your own rifle, hit sounds and the shots at you is muffled.
    let muffle = suppression.map_or(1.0, |s| s.muffle(&tuning.0.feedback));
    let now = time.elapsed_secs();
    let m = game.as_deref().map(|g| &g.0);
    let viewer = m.map_or(TeamId::ONE, crate::posts::viewer_team);
    let (ear, ear_forward) = ear.single().ok().map(|t| (t.translation(), t.forward().as_vec3())).unzip();
    let mut count: HashMap<SoundKind, usize> = HashMap::new();
    for v in &playing {
        *count.entry(v.0.voice_key()).or_default() += 1;
    }
    let mut requests: Vec<(Sound, Option<CalloutKind>)> = sounds
        .read()
        .map(|s| (*s, None))
        .chain(callouts.read().map(|c| (Sound::at(SoundKind::Callout, c.at, Some(c.soldier)), Some(c.kind))))
        .collect();
    // The officer is free: the oldest waiting line (if not stale) goes first.
    bank.announce_queue.retain(|(_, t)| now - t < ANNOUNCE_WAIT);
    if count.get(&SoundKind::AnnounceCaptured).copied().unwrap_or(0) == 0
        && let Some((line, _)) = bank.announce_queue.pop_front()
    {
        requests.insert(0, (line, None));
    }
    if master <= 0.0 {
        return;
    }
    let mut wanted = Vec::with_capacity(requests.len());
    for (Sound { kind, volume, at, soldier }, callout) in requests {
        // One callout per soldier every few seconds.
        if callout.is_some()
            && let Some(s) = soldier
            && bank.last_callout.get(&s).is_some_and(|t| now - t < CALLOUT_GAP)
        {
            continue;
        }
        let slot = bank.slot(m, soldier, viewer);
        let mut key = match callout {
            Some(c) => SetKey::Callout(c, slot),
            None => kind.set_key(slot),
        };
        // An impact surface without its own variants plays them all.
        if matches!(key, SetKey::Impact(_)) && !bank.sets.contains_key(&key) {
            key = SetKey::Impact(Surface::Any);
        }
        let real = bank.sets.get(&key).map(|s| s.params);
        let params = match real {
            Some(p) => p,
            None if kind.synth_kind().is_some() => synth_params(kind),
            None => continue,
        };
        // Other soldiers' pain already rolled `pain_chance`, which replaces the game's.
        if kind != SoundKind::Pain && params.probability < 1.0 && bank.random() > params.probability {
            continue;
        }
        let distance = match (at, ear) {
            (Some(p), Some(e)) => p.distance(e),
            _ => 0.0,
        };
        let fade = if at.is_some() && (params.positional || real.is_none()) {
            falloff(
                distance,
                params.min_distance * a.distance_scale,
                params.max_distance * a.distance_scale,
                params.roll_off * a.roll_off_scale,
            )
        } else {
            1.0
        };
        let bus = match kind.bus() {
            Bus::Sfx => a.sfx,
            Bus::Voice => a.voice,
        };
        let trim = if kind == SoundKind::Hurt { a.hurt_gain } else { 1.0 };
        let gain = master * bus * volume.clamp(0.0, 4.0) * params.gain * fade * kind.muffled(muffle) * trim;
        if gain < 1e-3 {
            continue;
        }
        wanted.push(Wanted {
            sound: Sound { kind, volume, at, soldier },
            key: real.map(|_| key),
            gain,
            at: at.filter(|_| ear.is_some()),
            distance,
            caller: soldier.filter(|_| callout.is_some()),
        });
    }
    // Loudest first, so the voices go to the nearest sounds.
    wanted.sort_by(|a, b| b.gain.total_cmp(&a.gain));
    let mut rays = a.occlusion_rays;
    for w in wanted {
        let kind = w.sound.kind;
        let c = count.entry(kind.voice_key()).or_default();
        if *c >= kind.voices() {
            bank.stats.dropped += 1;
            // The officer is talking: the line waits its turn (once).
            if kind.is_announcer()
                && bank.announce_queue.len() < 3
                && !bank.announce_queue.iter().any(|(s, _)| s.kind == kind)
            {
                bank.announce_queue.push_back((w.sound, now));
            }
            continue;
        }
        let cd = kind.cooldown();
        if cd > 0.0 && bank.last_played.get(&kind).is_some_and(|t| now - t < cd) {
            continue;
        }
        *c += 1;
        bank.last_played.insert(kind, now);
        // The callout gap starts only when the line really plays.
        if let Some(s) = w.caller {
            bank.last_callout.insert(s, now);
        }
        let mut gain = w.gain;
        let mut dull = w.at.is_some() && kind.is_fire() && w.distance > a.distant_from;
        if let (Some(p), Some(e), Some(f)) = (w.at, ear, ear_forward) {
            gain *= SPATIAL_COMPENSATION;
            // Behind the listener: a little quieter (rodio pans front and back alike).
            if w.distance > 1.0 && f.dot((p - e) / w.distance) < -0.3 {
                gain *= a.behind_gain;
            }
        }
        if let (Some(p), Some(e), Some(m)) = (w.at, ear, m)
            && rays > 0
            && w.distance > 2.0
        {
            rays -= 1;
            // A little above the source, so a step or a ground hit does not graze the terrain.
            if !m.world().clear_line(e, p + Vec3::Y * 0.3) {
                gain *= a.occluded_gain;
                dull = true;
                bank.stats.occluded += 1;
            }
        }
        let jitter = (bank.random() * 2.0 - 1.0, bank.random() * 2.0 - 1.0);
        let (handle, speed) = match w.key {
            Some(key) => {
                let n = bank.sets[&key].clips.len();
                let last = bank.last_pick.get(&key).copied();
                let mut i = (bank.random() * n as f32) as usize % n.max(1);
                if n > 1 && Some(i) == last {
                    i = (i + 1) % n;
                }
                bank.last_pick.insert(key, i);
                let set = &bank.sets[&key];
                let (near, far) = &set.clips[i];
                let h = if dull { far.clone().unwrap_or_else(|| near.clone()) } else { near.clone() };
                gain *= 1.0 + set.params.gain_dev * jitter.0;
                (h, (set.params.pitch * (1.0 + set.params.pitch_dev * jitter.1)).clamp(0.25, 4.0))
            }
            None => {
                let Some(sk) = kind.synth_kind() else { continue };
                let n = bank.next;
                bank.next = bank.next.wrapping_add(1);
                let Some((_, handles)) = bank.synth.iter().find(|(k, _)| *k == sk) else { continue };
                if handles.is_empty() {
                    continue;
                }
                (handles[n as usize % handles.len()].clone(), 1.0)
            }
        };
        let settings = PlaybackSettings::DESPAWN.with_volume(Volume::Linear(gain.max(0.0))).with_speed(speed);
        bank.stats.played += 1;
        bank.stats.positional += u32::from(w.at.is_some());
        bank.stats.callouts += u32::from(kind == SoundKind::Callout);
        bank.stats.dull += u32::from(dull);
        match w.at {
            Some(p) => commands.spawn((
                AudioPlayer(handle),
                settings.with_spatial(true).with_spatial_scale(SpatialScale::new(SPATIAL_SCALE)),
                Transform::from_translation(p),
                Voice(kind),
            )),
            None => commands.spawn((AudioPlayer(handle), settings, Voice(kind))),
        };
    }
    if now - bank.stats.since >= 10.0 {
        let s = bank.stats;
        debug!(
            "sounds in {:.0} s: {} played ({} positional, {} dull, {} behind walls, {} callouts), {} over their voices",
            now - s.since,
            s.played,
            s.positional,
            s.dull,
            s.occluded,
            s.callouts,
            s.dropped
        );
        bank.stats = PlayStats { since: now, ..default() };
    }
}

/// Falloff of a synthesized sound placed in the world.
fn synth_params(kind: SoundKind) -> ClipParams {
    let (min, max) = match kind {
        SoundKind::Footstep | SoundKind::Walk | SoundKind::Land => (2.0, 30.0),
        SoundKind::Whiz => (2.0, 30.0),
        _ => (8.0, 200.0),
    };
    ClipParams {
        gain: 1.0,
        gain_dev: 0.0,
        pitch: 1.0,
        pitch_dev: 0.0,
        min_distance: min,
        max_distance: max,
        roll_off: 1.5,
        probability: 1.0,
        positional: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_is_short_finite_and_audible() {
        for kind in SoundKind::ALL {
            for v in 0..kind.variants() {
                let s = synth(kind, v);
                if kind.synth_kind() != Some(kind) {
                    continue;
                }
                assert!(!s.is_empty() && s.len() < RATE as usize, "{kind:?}");
                assert!(s.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
                let peak = s.iter().fold(0.0f32, |m, x| m.max(x.abs()));
                assert!(peak > 0.05, "{kind:?} is silent: {peak}");
            }
        }
    }

    #[test]
    fn wav_header() {
        let bytes = wav(&[0.0, 1.0, -1.0], RATE);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..16], b"WAVEfmt ");
        assert_eq!(bytes.len(), 44 + 6);
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 6);
        assert_eq!(i16::from_le_bytes([bytes[46], bytes[47]]), i16::MAX);
    }

    #[test]
    fn falloff_is_full_near_silent_far_and_monotonic() {
        // The game's rifle template: 5 to 400 m, roll-off 3.5.
        assert_eq!(falloff(3.0, 5.0, 400.0, 3.5), 1.0);
        assert_eq!(falloff(400.0, 5.0, 400.0, 3.5), 0.0);
        let mut last = 1.0;
        for d in (5..400).step_by(5) {
            let g = falloff(d as f32, 5.0, 400.0, 3.5);
            assert!(g <= last && g >= 0.0);
            last = g;
        }
        // A shot across a 300 m map is faint, not gone, at the tuned 0.8 x 3.5.
        let far = falloff(300.0, 5.0, 400.0, 2.8);
        assert!(far > 0.01 && far < 0.05, "{far}");
        assert!(falloff(50.0, 5.0, 400.0, 2.8) > 0.6);
    }

    #[test]
    fn kinds_find_their_sets() {
        // The three rifles share the shooter's fire set; pain is the hurt set.
        for k in [SoundKind::Blaster, SoundKind::EnemyBlaster, SoundKind::FriendBlaster] {
            assert_eq!(k.set_key(1), SetKey::Kind(SoundKind::Blaster, 1));
        }
        assert_eq!(SoundKind::Pain.set_key(0), SetKey::Kind(SoundKind::Hurt, 0));
        assert_eq!(SoundKind::Reload.set_key(3), SetKey::Kind(SoundKind::Reload, ANY));
        assert_eq!(SoundKind::ImpactGround.set_key(0), SetKey::Impact(Surface::Ground));
        assert_eq!(SoundKind::AnnounceLost.set_key(1), SetKey::Kind(SoundKind::AnnounceLost, 1));
        assert_eq!(SoundKind::AnnounceLost.bus(), Bus::Voice);
        // Hits stay synthesized; the new kinds without a stand-in are silent without the install.
        assert_eq!(SoundKind::HitTick.synth_kind(), Some(SoundKind::HitTick));
        assert_eq!(SoundKind::Death.synth_kind(), None);
        // Suppression keeps the cues of being shot at.
        assert_eq!(SoundKind::Whiz.muffled(0.2), 1.0);
        assert_eq!(SoundKind::Impact.muffled(0.2), 0.2);
    }

    /// The first frame (left, right) rodio's own `Spatial` plays for a
    /// constant mono source at `src` (listener-space metres, scaled as
    /// the app scales them), with the app's ears.
    fn rodio_pan(src: Vec3) -> (f32, f32) {
        use rodio::Source;
        let l = listener();
        let p = |v: Vec3| (v * SPATIAL_SCALE).to_array();
        let one = rodio::buffer::SamplesBuffer::new(
            std::num::NonZero::new(1).unwrap(),
            std::num::NonZero::new(RATE).unwrap(),
            vec![1.0; 16],
        );
        let mut s = rodio::source::Spatial::new(one, p(src), p(l.left_ear_offset), p(l.right_ear_offset));
        assert_eq!(s.channels().get(), 2);
        (s.next().unwrap(), s.next().unwrap())
    }

    #[test]
    fn the_listener_pans_by_rodio_s_own_rule() {
        // A sound on the camera's left (-X) is louder on the left channel:
        // rodio's Spatial itself, so a rodio fix would fail here.
        let (left, right) = rodio_pan(Vec3::new(-10.0, 0.0, 0.0));
        assert!(left > right, "{left} {right}");
        let (left, right) = rodio_pan(Vec3::new(10.0, 0.0, 0.0));
        assert!(right > left, "{left} {right}");
        // Straight ahead: 0.75 a channel, which the compensation lifts to 1.
        let (left, right) = rodio_pan(Vec3::new(0.0, 0.0, -10.0));
        assert!((left - right).abs() < 1e-4);
        assert!((left * SPATIAL_COMPENSATION - 1.0).abs() < 0.01, "{left}");
    }

    #[test]
    fn the_bots_callouts_and_the_announcer() {
        use battle_sim::agents::CalloutKind as Sim;
        // Every callout of the simulation has its sound key.
        for k in Sim::ALL {
            let c: CalloutKind = k.into();
            assert!(CalloutKind::ALL.contains(&c));
            assert!(!c.key().is_empty());
        }
        assert_eq!(CalloutKind::from(Sim::Covering).key(), "covering");
        // One officer: all the announcer's lines share one voice.
        let lines: Vec<_> = SoundKind::ALL.into_iter().filter(|k| k.is_announcer()).collect();
        assert!(lines.len() > 1 && lines.iter().all(|k| k.voice_key() == SoundKind::AnnounceCaptured));
        assert_eq!(SoundKind::AnnounceVictoryNear.voices(), 1);
        assert_eq!(SoundKind::Pain.voice_key(), SoundKind::Pain);
        // Only the rifles turn dull with distance.
        assert!(SoundKind::EnemyBlaster.is_fire() && !SoundKind::Death.is_fire() && !SoundKind::Impact.is_fire());
    }
}
