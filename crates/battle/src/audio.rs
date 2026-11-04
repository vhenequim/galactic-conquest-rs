//! Placeholder sounds, synthesized at start-up (no sound assets exist yet):
//! the blaster shot, hit tick, headshot ding, kill confirm, footsteps,
//! landing, reload, dry fire, other soldiers' shots (friends and enemies
//! sound different), being hit, bolts whizzing past, and the Conquest
//! stingers: a post captured, lost or neutralised, and the defeat timer.
//!
//! At most a few copies of one sound play at once ([`SoundKind::voices`]):
//! a 56-soldier firefight would otherwise start hundreds of players a
//! second. Sounds are not positional yet (volume falls with distance).
//!
//! [`synth`] and [`wav`] are pure; [`SoundPlugin`] turns them into
//! [`AudioSource`]s and plays a [`Sound`] message. Replace the
//! synthesized bytes with the game's own sounds once their format is read.

use std::f32::consts::TAU;
use std::sync::Arc;

use bevy::audio::{AudioPlayer, AudioSource, PlaybackSettings, Volume};
use bevy::prelude::*;

/// Sample rate of the synthesized sounds.
pub const RATE: u32 = 44_100;

/// Every sound the game makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SoundKind {
    Blaster,
    EnemyBlaster,
    HitTick,
    Headshot,
    Kill,
    Footstep,
    Land,
    Reload,
    DryFire,
    Hurt,
    FriendBlaster,
    Whiz,
    Captured,
    Lost,
    Neutralized,
    Alarm,
}

impl SoundKind {
    pub const ALL: [SoundKind; 16] = [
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
    ];

    /// Most copies playing at once; more are dropped.
    pub fn voices(self) -> usize {
        match self {
            SoundKind::EnemyBlaster | SoundKind::FriendBlaster => 10,
            SoundKind::Blaster | SoundKind::Footstep => 6,
            SoundKind::Whiz => 3,
            _ => 4,
        }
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

    /// How many variations are made (picked in turn to avoid repetition).
    pub fn variants(self) -> u32 {
        match self {
            SoundKind::Footstep => 4,
            SoundKind::Blaster => 3,
            _ => 1,
        }
    }
}

/// Mono samples in -1..1 at [`RATE`].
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
        SoundKind::Footstep => {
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

/// Play a sound now; `volume` scales the tuned master volume.
#[derive(Message, Debug, Clone, Copy)]
pub struct Sound {
    pub kind: SoundKind,
    pub volume: f32,
}

impl Sound {
    pub fn new(kind: SoundKind) -> Sound {
        Sound { kind, volume: 1.0 }
    }
}

/// A playing sound, counted against its kind's voices.
#[derive(Component, Debug, Clone, Copy)]
pub struct Voice(pub SoundKind);

/// The synthesized sounds.
#[derive(Resource, Default)]
pub struct SoundBank {
    clips: Vec<(SoundKind, Vec<Handle<AudioSource>>)>,
    next: u32,
}

/// Synthesizes the sounds and plays [`Sound`] messages; `muted` keeps the
/// messages but plays nothing.
pub struct SoundPlugin {
    pub muted: bool,
}

impl Plugin for SoundPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<Sound>().init_resource::<SoundBank>();
        if !self.muted {
            app.add_systems(Startup, build_bank).add_systems(Update, play_sounds);
        }
    }
}

fn build_bank(mut bank: ResMut<SoundBank>, mut sources: ResMut<Assets<AudioSource>>) {
    for kind in SoundKind::ALL {
        let handles = (0..kind.variants())
            .map(|v| sources.add(AudioSource { bytes: Arc::from(wav(&synth(kind, v), RATE)) }))
            .collect();
        bank.clips.push((kind, handles));
    }
}

fn play_sounds(
    mut commands: Commands,
    mut sounds: MessageReader<Sound>,
    mut bank: ResMut<SoundBank>,
    tuning: Res<crate::TuningRes>,
    suppression: Option<Res<crate::feedback::Suppression>>,
    playing: Query<&Voice>,
) {
    let master = tuning.0.audio.volume;
    // Suppressed: everything but your own rifle, hit sounds and the shots at you is muffled.
    let muffle = suppression.map_or(1.0, |s| s.muffle(&tuning.0.feedback));
    let mut count: Vec<(SoundKind, usize)> = SoundKind::ALL.iter().map(|&k| (k, 0)).collect();
    for v in &playing {
        if let Some(c) = count.iter_mut().find(|(k, _)| *k == v.0) {
            c.1 += 1;
        }
    }
    // Loudest first, so the voices go to the nearest sounds.
    let mut wanted: Vec<Sound> = sounds.read().copied().collect();
    wanted.sort_by(|a, b| b.volume.total_cmp(&a.volume));
    for s in &wanted {
        let Some(c) = count.iter_mut().find(|(k, _)| *k == s.kind) else { continue };
        if c.1 >= s.kind.voices() {
            continue;
        }
        c.1 += 1;
        let n = bank.next;
        bank.next = bank.next.wrapping_add(1);
        let Some((_, handles)) = bank.clips.iter().find(|(k, _)| *k == s.kind) else { continue };
        if handles.is_empty() || master <= 0.0 {
            continue;
        }
        let handle = handles[n as usize % handles.len()].clone();
        commands.spawn((
            AudioPlayer(handle),
            PlaybackSettings::DESPAWN
                .with_volume(Volume::Linear(master * s.volume.clamp(0.0, 4.0) * s.kind.muffled(muffle))),
            Voice(s.kind),
        ));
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
}
