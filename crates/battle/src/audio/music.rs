//! The battle music and the ambient loop.
//!
//! The music follows the mission's setup: the player's side's opening
//! segments while its tickets are above `middle_below` of the start, the
//! middle ones below that, the end ones below `end_below`; at the end the
//! victory or defeat piece, once. A segment plays to its end, then the
//! next one of the current mood (decoded on a thread while the last one
//! plays); the end of the match fades the battle music out.

use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use bevy::audio::{AudioPlayer, AudioSink, AudioSinkPlayback, AudioSource, PlaybackSettings, Volume};
use bevy::prelude::*;

use super::load::MusicSource;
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

type Segment = Option<(Vec<u8>, f32, usize)>;

/// The music's state.
#[derive(Resource, Default)]
pub struct MusicPlayer {
    source: Option<Arc<MusicSource>>,
    /// The playing segment and its mood.
    current: Option<(Entity, Mood)>,
    /// The next segment of each mood to play.
    next: [usize; 5],
    /// A segment being decoded.
    pending: Option<(Mood, Mutex<Receiver<Segment>>)>,
    /// A decoded segment waiting: mood, WAV bytes, gain.
    ready: Option<(Mood, Vec<u8>, f32)>,
    /// The victory or defeat piece has played.
    final_played: bool,
    /// The opening segment, decoded with the sounds.
    first: Option<(Vec<u8>, f32, usize)>,
}

impl MusicPlayer {
    /// Takes the music in, with the first opening segment.
    pub fn start(&mut self, source: Option<Arc<MusicSource>>, first: Option<(Vec<u8>, f32, usize)>) {
        self.source = source;
        if let Some((bytes, gain, i)) = first {
            self.next[0] = i + 1;
            self.first = Some((bytes.clone(), gain, i));
            self.ready = Some((Mood::Start, bytes, gain));
        }
    }

    fn request(&mut self, mood: Mood) {
        let Some(src) = self.source.clone() else { return };
        let index = self.next[mood.index()];
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("music".into()).spawn(move || {
            let _ = tx.send(src.segment(mood.index(), index));
        });
        if spawned.is_ok() {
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
            // Nothing in the install for this mood: do not ask again and again.
            None => self.next[mood.index()] = usize::MAX / 2,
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
        if let Some((e, _)) = player.current.take() {
            commands.entity(e).insert(FadeOut { left: 1.5, total: 1.5 });
        }
        player.final_played = false;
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
    // The playing segment ended.
    if let Some((e, _)) = player.current
        && alive.get(e).is_err()
    {
        player.current = None;
    }
    // The match ended, or restarted: fade the battle music out.
    if let Some((e, mood)) = player.current
        && mood.is_final() != wanted.is_final()
    {
        commands.entity(e).insert(FadeOut { left: 1.5, total: 1.5 });
        player.current = None;
    }
    if player.current.is_none() && !(wanted.is_final() && player.final_played) {
        match player.ready.take() {
            Some((mood, bytes, gain)) if mood == wanted => {
                let e = commands
                    .spawn((
                        AudioPlayer(sources.add(AudioSource { bytes: Arc::from(bytes) })),
                        PlaybackSettings::DESPAWN.with_volume(Volume::SILENT),
                        Loop { gain, music: true },
                    ))
                    .id();
                player.current = Some((e, mood));
                player.final_played |= mood.is_final();
                info!("music: {mood:?}");
            }
            Some(_) | None => {
                if player.pending.as_ref().is_none_or(|(m, _)| *m != wanted) {
                    player.request(wanted);
                }
            }
        }
    }
    // Decode the next segment while this one plays.
    if let Some((_, mood)) = player.current
        && mood == wanted
        && !mood.is_final()
        && player.ready.is_none()
        && player.pending.is_none()
    {
        player.request(mood);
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

    #[test]
    fn moods_follow_tickets_and_the_end() {
        assert_eq!(mood(1.0, None, 0.8, 0.2), Mood::Start);
        assert_eq!(mood(0.8, None, 0.8, 0.2), Mood::Middle);
        assert_eq!(mood(0.15, None, 0.8, 0.2), Mood::End);
        assert_eq!(mood(0.5, Some(true), 0.8, 0.2), Mood::Victory);
        assert_eq!(mood(0.5, Some(false), 0.8, 0.2), Mood::Defeat);
        assert!(Mood::Defeat.is_final() && !Mood::End.is_final());
    }
}
