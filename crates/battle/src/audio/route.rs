//! The match's events as sounds: shots, impacts, near misses, other
//! soldiers' footsteps, pain and deaths where they happen; the player's
//! reload and dry fire; the command post stingers and the announcer; the
//! bots' callouts (`AgentNote::Callout`) in their own voices.

use battle_sim::events::{MatchEvent, NoiseKind, noise};
use battle_sim::{AgentNote, PostId, TeamId};
use bevy::prelude::*;

use super::{Callout, Sound, SoundKind};
use crate::TuningRes;
use crate::camera::WorldCamera;
use crate::game::{MatchRes, MatchRestarted, SimEvent};
use crate::posts::viewer_team;

/// Shots farther than this are not heard at all, metres.
const SHOT_RANGE: f32 = 450.0;
/// Impacts, pain and deaths farther than this are not heard, metres.
const NEAR_RANGE: f32 = 120.0;
/// Callouts farther than this are not heard, metres.
const CALLOUT_RANGE: f32 = 150.0;

/// What the announcer has said this match.
#[derive(Resource, Debug, Clone, Default)]
pub struct AnnounceState {
    /// Each team's low-tickets line was played.
    pub low: [bool; 2],
    /// The viewer's posts the enemy neutralized (the "lost" stinger has
    /// played; the enemy's capture of it only gets the announcer's line).
    pub lost: Vec<PostId>,
}

/// The kinds a post captured by `team` plays for a viewer of `viewer`:
/// the stinger and the announcer's line.
pub fn captured(team: TeamId, viewer: TeamId) -> [SoundKind; 2] {
    if team == viewer {
        [SoundKind::Captured, SoundKind::AnnounceCaptured]
    } else {
        [SoundKind::Lost, SoundKind::AnnounceEnemyCaptured]
    }
}

/// Whether `left` tickets of `start` is low (`share` of the start, and at
/// least one ticket spent).
pub fn low_tickets(left: u32, start: u32, share: f32) -> bool {
    start > 0 && left < start && (left as f32) <= start as f32 * share
}

#[allow(clippy::too_many_arguments)]
pub fn match_sounds(
    mut events: MessageReader<SimEvent>,
    mut restarted: MessageReader<MatchRestarted>,
    game: Res<MatchRes>,
    tuning: Res<TuningRes>,
    mut state: ResMut<AnnounceState>,
    mut sounds: MessageWriter<Sound>,
    mut callouts: MessageWriter<Callout>,
    ear: Query<&GlobalTransform, With<WorldCamera>>,
) {
    if restarted.read().count() > 0 {
        *state = AnnounceState::default();
    }
    let m = &game.0;
    let a = &tuning.0.audio;
    let me = m.human();
    let viewer = viewer_team(m);
    let ear = ear.single().ok().map(|t| t.translation());
    let near = |p: Vec3, range: f32| ear.is_none_or(|e| e.distance(p) < range);
    for SimEvent(e) in events.read() {
        match e {
            MatchEvent::Shot { soldier, origin, .. } => {
                if Some(*soldier) == me {
                    sounds.write(Sound::by(SoundKind::Blaster, *soldier));
                } else if near(*origin, SHOT_RANGE) {
                    let team = m.soldier(*soldier).map_or(viewer, |s| s.team);
                    let kind = if team == viewer { SoundKind::FriendBlaster } else { SoundKind::EnemyBlaster };
                    sounds.write(Sound::at(kind, *origin, Some(*soldier)));
                }
            }
            MatchEvent::Impact { point, normal, on_target: false, .. } if near(*point, NEAR_RANGE) => {
                let kind = if normal.y > 0.7 { SoundKind::ImpactGround } else { SoundKind::Impact };
                // Off the surface, so the occlusion ray does not start inside it.
                sounds.write(Sound::at(kind, *point + *normal * 0.25, None));
            }
            MatchEvent::NearMiss { soldier, point, .. } if Some(*soldier) == me => {
                sounds.write(Sound::at(SoundKind::Whiz, *point, None).volume(0.8));
            }
            MatchEvent::Reload { soldier } if Some(*soldier) == me => {
                sounds.write(Sound::by(SoundKind::Reload, *soldier));
            }
            MatchEvent::DryFire { soldier } if Some(*soldier) == me => {
                sounds.write(Sound::by(SoundKind::DryFire, *soldier));
            }
            MatchEvent::Damaged { target, point, killed, .. } => {
                if Some(*target) == me {
                    // The HUD plays the player's own hurt; a death is heard here.
                    if *killed {
                        sounds.write(Sound::by(SoundKind::Death, *target));
                    }
                } else if near(*point, NEAR_RANGE) {
                    if *killed {
                        sounds.write(Sound::at(SoundKind::Death, *point, Some(*target)));
                    } else if pseudo_random(point) < a.pain_chance {
                        sounds.write(Sound::at(SoundKind::Pain, *point, Some(*target)));
                    }
                }
            }
            MatchEvent::Noise { source, pos, radius, kind } if Some(*source) != me => {
                if !near(*pos, a.footstep_range) {
                    continue;
                }
                let at = *pos + Vec3::Y * 0.1;
                let sound = match kind {
                    NoiseKind::Footstep if *radius >= noise::RUN => Sound::at(SoundKind::Footstep, at, Some(*source)),
                    NoiseKind::Footstep => Sound::at(SoundKind::Walk, at, Some(*source)),
                    NoiseKind::Land => Sound::at(SoundKind::Land, at, Some(*source)),
                    // S3: explosions, shouts and bounces get their own
                    // sounds from the app module.
                    NoiseKind::Gunshot | NoiseKind::Explosion | NoiseKind::Voice | NoiseKind::Bounce => continue,
                };
                sounds.write(sound);
            }
            MatchEvent::PostCaptured { post, team, .. } => {
                let [sting, line] = captured(*team, viewer);
                // A post of ours the enemy neutralized already rang "lost".
                let was_lost = state.lost.iter().position(|p| p == post).map(|i| state.lost.swap_remove(i));
                if was_lost.is_none() || *team == viewer {
                    sounds.write(Sound::new(sting).volume(0.7));
                }
                sounds.write(Sound::new(line));
            }
            MatchEvent::PostNeutralized { post, from, .. } => {
                if *from == viewer {
                    if !state.lost.contains(post) {
                        state.lost.push(*post);
                    }
                    sounds.write(Sound::new(SoundKind::Lost).volume(0.6));
                    sounds.write(Sound::new(SoundKind::AnnounceLost));
                } else {
                    sounds.write(Sound::new(SoundKind::Neutralized).volume(0.6));
                }
            }
            MatchEvent::Bleeding { team, on: true } => {
                let kind =
                    if *team == viewer { SoundKind::AnnounceUsBleeding } else { SoundKind::AnnounceEnemyBleeding };
                sounds.write(Sound::new(kind));
            }
            MatchEvent::Tickets { team, left } => {
                let i = team.slot();
                let start = u32::from(m.setup().teams[i].tickets);
                if !state.low[i] && low_tickets(*left, start, a.low_tickets) {
                    state.low[i] = true;
                    let kind =
                        if *team == viewer { SoundKind::AnnounceDefeatNear } else { SoundKind::AnnounceVictoryNear };
                    sounds.write(Sound::new(kind));
                }
            }
            MatchEvent::DefeatTimer { seconds_left: Some(_), .. } => {
                sounds.write(Sound::new(SoundKind::Alarm).volume(0.6));
            }
            // A bot's callout: its side's line where it stands.
            MatchEvent::Agent(AgentNote::Callout { soldier, kind }) if Some(*soldier) != me => {
                if let Some(s) = m.soldier(*soldier)
                    && near(s.head(), CALLOUT_RANGE)
                {
                    callouts.write(Callout { soldier: *soldier, at: s.head(), kind: (*kind).into() });
                }
            }
            _ => {}
        }
    }
}

/// A number in 0..1 from a position: which hits cry out, without a
/// random generator of its own.
fn pseudo_random(p: &Vec3) -> f32 {
    let h = (p.x * 12.9898 + p.y * 78.233 + p.z * 37.719).sin() * 43_758.547;
    h - h.floor()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stingers_and_lines_by_side() {
        assert_eq!(captured(TeamId::ONE, TeamId::ONE), [SoundKind::Captured, SoundKind::AnnounceCaptured]);
        assert_eq!(captured(TeamId::TWO, TeamId::ONE), [SoundKind::Lost, SoundKind::AnnounceEnemyCaptured]);
        assert!(low_tickets(15, 150, 0.1));
        assert!(!low_tickets(16, 150, 0.1));
        assert!(!low_tickets(0, 0, 0.1));
        assert!(!low_tickets(10, 10, 1.0), "nothing spent yet");
        let r = pseudo_random(&Vec3::new(1.5, 2.0, -7.25));
        assert!((0.0..1.0).contains(&r));
    }
}
