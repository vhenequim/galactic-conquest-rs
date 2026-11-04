//! The battle music and the ambient loop.
//!
//! The music follows the mission's setup: the player's side's opening
//! segments while its tickets are above `middle_below` of the start, the
//! middle ones below that, the end ones below `end_below`; at the end the
//! victory or defeat piece, once. A segment plays to its end and the next
//! one of the current mood starts just before it (decoded on a thread
//! while the last one plays), so the pieces join without a gap; the end
//! of the match fades the battle music out. A mood the install lacks
//! falls back to the one before it (end to middle to start).

use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use bevy::audio::{AudioPlayer, AudioSink, AudioSinkPlayback, AudioSource, PlaybackSettings, Volume};
use bevy::prelude::*;

use super::load::{MusicSource, Wav};
use crate::game::{ForcedEnd, MatchRes, MatchRestarted};
use crate::posts::viewer_team;

/// Which music plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mood {
    Start,
    Middle,
    End,
    Victory,
    Defeat,
}

impl Mood {
    fn index(self) -> usize {
        self as usize
    }

    /// Victory and defeat play once.
    fn is_final(self) -> bool {
        matches!(self, Mood::Victory | Mood::Defeat)
    }

    /// The mood to play when this one has no music: the one before it.
    fn fallback(self) -> Option<Mood> {
        match self {
            Mood::End => Some(Mood::Middle),
            Mood::Middle => Some(Mood::Start),
            _ => None,
        }
    }
}

/// The mood for the viewer's `share` of their starting tickets, or the
/// match's end (`won`: `Some(true)` the viewer's side won).
pub fn mood(share: f32, won: Option<bool>, middle_below: f32, end_below: f32) -> Mood {
    match won {
        Some(true) => Mood::Victory,
        Some(false) => Mood::Defeat,
        None if share <= end_below => Mood::End,
        None if share <= middle_below => Mood::Middle,
        None => Mood::Start,
    }
}

/// A looping or streaming sound under the mix: `gain` is its property's.
#[derive(Component, Debug, Clone, Copy)]
pub struct Loop {
    pub gain: f32,
    /// Music (else ambience).
    pub music: bool,
}

/// Fading out over `left` of `total` seconds, then gone.
#[derive(Component, Debug, Clone, Copy)]
pub struct FadeOut {
    pub left: f32,
    pub total: f32,
}

type Segment = Option<(Wav, f32, usize)>;

/// Seconds of a 16-bit PCM WAV (from its header; 0 if it has none).
pub fn wav_seconds(bytes: &[u8]) -> f32 {
    let word = |at: usize| bytes.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (byte_rate, data) = (word(28), word(40));
    if byte_rate == 0 { 0.0 } else { data as f32 / byte_rate as f32 }
}

/// The music's state.
#[derive(Resource, Default)]
pub struct MusicPlayer {
    source: Option<Arc<MusicSource>>,
    /// The playing segment: its entity, mood and length in seconds.
    current: Option<(Entity, Mood, f32)>,
    /// The next segment of each mood to play.
    next: [usize; 5],
    /// Moods with no playable segment in the install: never asked again.
    missing: [bool; 5],
    /// A segment being decoded.
    pending: Option<(Mood, Mutex<Receiver<Segment>>)>,
    /// A decoded segment waiting: mood, WAV bytes, gain.
    ready: Option<(Mood, Wav, f32)>,
    /// The victory or defeat piece has played.
    final_played: bool,
    /// The opening segment, decoded with the sounds (shared bytes).
    first: Option<(Wav, f32, usize)>,
    /// Decoder threads started (for the tests).
    requests: u32,
}

impl MusicPlayer {
    /// Takes the music in, with the first opening segment.
    pub fn start(&mut self, source: Option<Arc<MusicSource>>, first: Option<(Wav, f32, usize)>) {
        self.source = source;
        if let Some((bytes, gain, i)) = first {
            self.next[0] = i + 1;
            self.ready = Some((Mood::Start, bytes.clone(), gain));
            self.first = Some((bytes, gain, i));
        }
    }

    /// Whether `mood` may have music: named in the install and not found
    /// to have no playable segment.
    fn available(&self, mood: Mood) -> bool {
        !self.missing[mood.index()]
            && self.source.as_ref().is_some_and(|s| s.moods.get(mood.index()).copied().flatten().is_some())
    }

    /// The mood that plays for `wanted`: itself, or the one before it
    /// when it has no music; `None`: silence.
    fn resolve(&self, wanted: Mood) -> Option<Mood> {
        let mut m = Some(wanted);
        while let Some(x) = m {
            if self.available(x) || self.ready.as_ref().is_some_and(|(r, _, _)| *r == x) {
                return Some(x);
            }
            m = x.fallback();
        }
        None
    }

    fn request(&mut self, mood: Mood) {
        if !self.available(mood) || self.pending.is_some() {
            return;
        }
        let Some(src) = self.source.clone() else { return };
        let index = self.next[mood.index()];
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("music".into()).spawn(move || {
            let _ = tx.send(src.segment(mood.index(), index));
        });
        if spawned.is_ok() {
            self.requests += 1;
            self.pending = Some((mood, Mutex::new(rx)));
        }
    }

    /// A decoded segment, once its thread is done.
    fn poll(&mut self) {
        let Some((mood, rx)) = &self.pending else { return };
        let got = match rx.lock() {
            Ok(rx) => match rx.try_recv() {
                Ok(seg) => Some(seg),
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => None,
            },
            Err(_) => None,
        };
        let mood = *mood;
        self.pending = None;
        match got.flatten() {
            Some((bytes, gain, i)) => {
                self.next[mood.index()] = i + 1;
                self.ready = Some((mood, bytes, gain));
            }
            // Nothing playable in the install for this mood: do not ask again.
            None => self.missing[mood.index()] = true,
        }
    }
}

/// Plays, queues and fades the music.
#[allow(clippy::too_many_arguments)]
pub fn drive_music(
    mut commands: Commands,
    mut player: ResMut<MusicPlayer>,
    mut restarted: MessageReader<MatchRestarted>,
    game: Res<MatchRes>,
    forced: Option<Res<ForcedEnd>>,
    mut sources: ResMut<Assets<AudioSource>>,
    alive: Query<(), With<Loop>>,
    sinks: Query<&AudioSink, With<Loop>>,
    time: Res<Time<Real>>,
    mut fading: Query<(Entity, &mut FadeOut)>,
) {
    let dt = time.delta_secs();
    for (e, mut f) in &mut fading {
        f.left -= dt;
        if f.left <= 0.0 {
            commands.entity(e).despawn();
        }
    }
    if player.source.is_none() && player.ready.is_none() {
        return;
    }
    let m = &game.0;
    if restarted.read().count() > 0 {
        if let Some((e, _, _)) = player.current.take() {
            commands.entity(e).insert(FadeOut { left: 1.5, total: 1.5 });
        }
        player.final_played = false;
        player.missing = [false; 5];
        player.ready = player.first.clone().map(|(b, g, _)| (Mood::Start, b, g));
        player.next = [player.first.as_ref().map_or(0, |f| f.2 + 1), 0, 0, 0, 0];
    }
    let viewer = viewer_team(m);
    let i = viewer.slot();
    let start = f32::from(m.setup().teams[i].tickets).max(1.0);
    let share = m.conquest().tickets_of(viewer) as f32 / start;
    let outcome = forced.as_deref().map_or_else(|| m.outcome(), |f| f.outcome(m));
    let won = outcome.map(|o| o.winner == Some(viewer));
    let (middle, end) = player.source.as_ref().map_or((0.8, 0.2), |s| (s.middle_below, s.end_below));
    let wanted = mood(share, won, middle, end);
    player.poll();
    let target = player.resolve(wanted);
    // The playing segment ended, or is about to: the next one starts now,
    // while it plays out its last frame or two (no gap between pieces).
    if let Some((e, _, len)) = player.current {
        let lead = (dt * 1.5).clamp(0.01, 0.1);
        let ending = sinks.get(e).is_ok_and(|s| s.position().as_secs_f32() >= len - lead);
        if alive.get(e).is_err() || ending {
            player.current = None;
        }
    }
    // The match ended, or restarted: fade the battle music out.
    if let Some((e, mood, _)) = player.current
        && mood.is_final() != wanted.is_final()
    {
        commands.entity(e).insert(FadeOut { left: 1.5, total: 1.5 });
        player.current = None;
    }
    let Some(target) = target else { return };
    if player.current.is_none() && !(target.is_final() && player.final_played) {
        match player.ready.take() {
            Some((mood, bytes, gain)) if mood == target => {
                let len = wav_seconds(&bytes);
                let e = commands
                    .spawn((
                        AudioPlayer(sources.add(AudioSource { bytes })),
                        PlaybackSettings::DESPAWN.with_volume(Volume::SILENT),
                        Loop { gain, music: true },
                    ))
                    .id();
                player.current = Some((e, mood, len));
                player.final_played |= mood.is_final();
                info!("music: {mood:?}");
            }
            // Nothing decoded, or a piece of a mood no longer wanted (dropped).
            Some(_) | None => player.request(target),
        }
    }
    // Decode the next segment while this one plays, of the mood wanted
    // now: a mood change (start to middle) also joins without a gap.
    if let Some((_, mood, _)) = player.current
        && !mood.is_final()
        && !target.is_final()
        && player.pending.is_none()
        && player.ready.as_ref().is_none_or(|(r, _, _)| *r != target)
    {
        player.ready = None;
        player.request(target);
    }
}

/// Sets the music's and the ambience's volume from the tuning every frame
/// (suppression muffles them too).
pub fn mix_loops(
    tuning: Res<crate::TuningRes>,
    suppression: Option<Res<crate::feedback::Suppression>>,
    mut sinks: Query<(&Loop, &mut AudioSink, Option<&FadeOut>)>,
) {
    let a = &tuning.0.audio;
    let muffle = suppression.map_or(1.0, |s| s.muffle(&tuning.0.feedback)).clamp(0.0, 1.0);
    for (l, mut sink, fade) in &mut sinks {
        let bus = if l.music { a.music } else { a.ambience };
        let fade = fade.map_or(1.0, |f| (f.left / f.total.max(1e-3)).clamp(0.0, 1.0));
        sink.set_volume(Volume::Linear((a.volume * bus * l.gain * muffle * fade).max(0.0)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swbf_assets::sound::SoundLibrary;

    #[test]
    fn moods_follow_tickets_and_the_end() {
        assert_eq!(mood(1.0, None, 0.8, 0.2), Mood::Start);
        assert_eq!(mood(0.8, None, 0.8, 0.2), Mood::Middle);
        assert_eq!(mood(0.15, None, 0.8, 0.2), Mood::End);
        assert_eq!(mood(0.5, Some(true), 0.8, 0.2), Mood::Victory);
        assert_eq!(mood(0.5, Some(false), 0.8, 0.2), Mood::Defeat);
        assert!(Mood::Defeat.is_final() && !Mood::End.is_final());
    }

    fn player(moods: [Option<u32>; 5]) -> MusicPlayer {
        let lib = Arc::new(SoundLibrary::new(Vec::new()));
        let src = MusicSource { lib, moods, middle_below: 0.8, end_below: 0.2 };
        let mut p = MusicPlayer::default();
        p.start(Some(Arc::new(src)), None);
        p
    }

    #[test]
    fn a_mood_without_music_is_asked_for_at_most_once() {
        // Not named in the install: never asked.
        let mut p = player([None; 5]);
        for _ in 0..100 {
            p.poll();
            p.request(Mood::Middle);
        }
        assert_eq!(p.requests, 0);
        assert_eq!(p.resolve(Mood::End), None);
        // Named, but no segment decodes: asked once, then known missing.
        let mut p = player([Some(1); 5]);
        for _ in 0..200 {
            p.poll();
            p.request(Mood::Start);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(p.requests, 1);
        assert!(p.missing[Mood::Start.index()]);
    }

    #[test]
    fn a_missing_mood_falls_back_to_the_one_before() {
        let p = player([Some(1), None, None, Some(4), None]);
        assert_eq!(p.resolve(Mood::End), Some(Mood::Start));
        assert_eq!(p.resolve(Mood::Middle), Some(Mood::Start));
        assert_eq!(p.resolve(Mood::Victory), Some(Mood::Victory));
        assert_eq!(p.resolve(Mood::Defeat), None);
    }

    #[test]
    fn wav_length_from_its_header() {
        let pcm = swbf_assets::sound::Pcm::mono(22050, vec![0; 11025]);
        assert!((wav_seconds(&pcm.to_wav()) - 0.5).abs() < 1e-4);
        assert_eq!(wav_seconds(&[]), 0.0);
    }
}
