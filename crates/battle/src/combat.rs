//! The match's shots and hits as the app shows them: every bolt in flight
//! drawn from [`battle_sim::Match::bolts`] as a streak between its last two
//! steps, and the match's events turned into effect messages ([`Impact`],
//! [`MuzzleFlashAt`]) and sounds.
//!
//! Bolts really leave the shooter's eye (the simulation's rule); their
//! streaks start at the muzzle the viewer sees, the human's first-person
//! rifle or a bot's drawn rifle, and join the true path over
//! `bolt.converge_distance` metres.

use std::collections::{BTreeMap, BTreeSet};

use battle_sim::events::MatchEvent;
use battle_sim::sim::BoltFlight;
use battle_sim::{BoltId, TeamId};
use bevy::prelude::*;

use crate::TuningRes;
use crate::audio::{Sound, SoundKind};
use crate::camera::{CameraView, WorldCamera, view_rotation, viewmodel_fov, world_fov};
use crate::effects::EffectAssets;
use crate::fpview::ViewmodelMuzzle;
use crate::game::{MatchRes, MatchRestarted, SimEvent};
use crate::posts::viewer_team;
use crate::soldiers::SoldierMuzzles;
use crate::viewmodel::{carry_over, muzzle_in_view};

/// The colour of a bolt: team 1's (`bolt.color`, red) or team 2's
/// (`bolt.enemy_color`, green).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoltLook {
    Player,
    Enemy,
}

/// The bolt colour of a team.
pub fn look_of(team: TeamId) -> BoltLook {
    if team == TeamId::ONE { BoltLook::Player } else { BoltLook::Enemy }
}

/// A bolt stopped: sparks, a scorch mark and a flash of light.
#[derive(Message, Debug, Clone, Copy)]
pub struct Impact {
    pub point: Vec3,
    pub normal: Vec3,
    /// It hit a soldier, not the world.
    pub on_target: bool,
    pub look: BoltLook,
}

/// A shot left a muzzle here: a brief light.
#[derive(Message, Debug, Clone, Copy)]
pub struct MuzzleFlashAt {
    pub at: Vec3,
    pub look: BoltLook,
}

/// A drawn bolt.
#[derive(Component, Debug, Clone, Copy)]
pub struct BoltView {
    pub id: BoltId,
    /// From the true start (the eye) to where the streak starts (the muzzle).
    pub offset: Vec3,
}

/// The drawn bolts by id, and the muzzle offsets of shots not drawn yet.
#[derive(Resource, Debug, Clone, Default)]
pub struct BoltViews {
    pub by_id: BTreeMap<BoltId, Entity>,
    pub offsets: BTreeMap<BoltId, Vec3>,
}

/// Where the streak of a bolt is drawn: its head (between the last two
/// steps, `alpha` of the way), its direction and length. `travelled` is
/// the true distance flown at the last step, `step` the distance of one
/// step.
pub fn streak(
    b: &battle_sim::ballistics::Bolt,
    offset: Vec3,
    step: f32,
    alpha: f32,
    converge: f32,
    length: f32,
) -> (Vec3, f32) {
    let back = (step * (1.0 - alpha)).min(b.travelled).max(0.0);
    let flown = b.travelled - back;
    let f = if converge > 0.0 { (1.0 - flown / converge).clamp(0.0, 1.0) } else { 0.0 };
    let head = b.pos - b.dir * back + offset * f;
    (head, length.min(flown + 0.05).max(0.05))
}

/// Turns the match's events into effect messages and sounds, and keeps
/// where each new bolt's streak starts.
#[allow(clippy::too_many_arguments)]
pub fn route_events(
    mut events: MessageReader<SimEvent>,
    game: Res<MatchRes>,
    view: Res<CameraView>,
    tuning: Res<TuningRes>,
    muzzles: Res<SoldierMuzzles>,
    vm: Res<ViewmodelMuzzle>,
    mut bolts: ResMut<BoltViews>,
    mut impacts: MessageWriter<Impact>,
    mut flashes: MessageWriter<MuzzleFlashAt>,
    mut sounds: MessageWriter<Sound>,
    camera: Query<&Transform, With<WorldCamera>>,
    real: Query<&crate::fpview::FpRig>,
) {
    let m = &game.0;
    let t = &tuning.0;
    let me = m.human();
    let first_person = view.is_human(m);
    let ear = camera.single().map(|c| c.translation).ok();
    let team_of = |id| m.soldier(id).map_or(TeamId::ONE, |s| s.team);
    for SimEvent(e) in events.read() {
        match e {
            MatchEvent::Shot { soldier, bolt, origin, dir } => {
                let Some(s) = m.soldier(*soldier) else { continue };
                let muzzle = if Some(*soldier) == me && first_person {
                    let fov = world_fov(t, s.gun.ads);
                    let offset = match vm.0 {
                        Some(p) => carry_over(p, viewmodel_fov(t, real.single().is_ok()), fov),
                        None => muzzle_in_view(s.gun.ads, viewmodel_fov(t, false), fov),
                    };
                    *origin + view_rotation(s.aim.view_yaw(), s.aim.view_pitch(), 0.0) * offset
                } else {
                    muzzles.0.get(soldier.index()).copied().flatten().unwrap_or(*origin + *dir * 0.5)
                };
                bolts.offsets.insert(*bolt, muzzle - *origin);
                let look = look_of(s.team);
                flashes.write(MuzzleFlashAt { at: muzzle + *dir * 0.3, look });
                if Some(*soldier) == me {
                    sounds.write(Sound::new(SoundKind::Blaster));
                } else if let Some(ear) = ear {
                    let d = ear.distance(*origin);
                    if d < 150.0 {
                        let kind =
                            if s.team == viewer_team(m) { SoundKind::FriendBlaster } else { SoundKind::EnemyBlaster };
                        sounds.write(Sound { kind, volume: (8.0 / d.max(8.0)).max(0.12) });
                    }
                }
            }
            MatchEvent::Impact { shooter, point, normal, on_target, .. } => {
                impacts.write(Impact {
                    point: *point,
                    normal: *normal,
                    on_target: *on_target,
                    look: look_of(team_of(*shooter)),
                });
            }
            MatchEvent::Reload { soldier } if Some(*soldier) == me => {
                sounds.write(Sound::new(SoundKind::Reload));
            }
            MatchEvent::DryFire { soldier } if Some(*soldier) == me => {
                sounds.write(Sound::new(SoundKind::DryFire));
            }
            MatchEvent::NearMiss { soldier, .. } if Some(*soldier) == me => {
                sounds.write(Sound { kind: SoundKind::Whiz, volume: 0.8 });
            }
            MatchEvent::PostCaptured { team, .. } => {
                let kind = if *team == viewer_team(m) { SoundKind::Captured } else { SoundKind::Lost };
                sounds.write(Sound { kind, volume: 0.7 });
            }
            MatchEvent::PostNeutralized { from, .. } => {
                let kind = if *from == viewer_team(m) { SoundKind::Lost } else { SoundKind::Neutralized };
                sounds.write(Sound { kind, volume: 0.6 });
            }
            MatchEvent::DefeatTimer { seconds_left: Some(_), .. } => {
                sounds.write(Sound { kind: SoundKind::Alarm, volume: 0.6 });
            }
            _ => {}
        }
    }
}

/// Narrowest a bolt is drawn, as an angle from the camera (radians): far
/// bolts stay a couple of pixels wide.
pub const MIN_BOLT_ANGLE: f32 = 0.0022;

/// Draws every bolt in flight, spawning and removing streaks as bolts
/// come and go.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn sync_bolts(
    mut commands: Commands,
    game: Res<MatchRes>,
    fixed: Res<Time<Fixed>>,
    tuning: Res<TuningRes>,
    assets: Option<Res<EffectAssets>>,
    mut views: ResMut<BoltViews>,
    mut restarted: MessageReader<MatchRestarted>,
    camera: Query<&Transform, (With<WorldCamera>, Without<BoltView>)>,
    mut q: Query<(&BoltView, &mut Transform, &mut Visibility)>,
) {
    let m = &game.0;
    let flights: &[BoltFlight] = m.bolts();
    if restarted.read().count() > 0 {
        views.offsets.clear();
    }
    let live: BTreeSet<BoltId> = flights.iter().map(|f| f.id).collect();
    views.by_id.retain(|id, e| {
        let keep = live.contains(id);
        if !keep {
            commands.entity(*e).despawn();
        }
        keep
    });
    let b = &tuning.0.bolt;
    let alpha = fixed.overstep_fraction();
    let eye = camera.single().map(|c| c.translation).ok();
    let place =
        |f: &BoltFlight, offset: Vec3| {
            let step = f.bolt.speed * m.dt();
            let (head, len) = streak(&f.bolt, offset, step, alpha, b.converge_distance, b.length);
            let dir = f.bolt.dir;
            // The capsule mesh is 2 long on Y; stretched, its caps taper the streak.
            let centre = head - dir * (len * 0.5);
            let thickness = eye.map_or(b.thickness, |e| b.thickness.max(e.distance(centre) * MIN_BOLT_ANGLE));
            Transform::from_translation(centre)
                .with_rotation(Quat::from_rotation_arc(Vec3::Y, dir))
                .with_scale(Vec3::new(thickness, len * 0.5, thickness))
        };
    for f in flights {
        match views.by_id.get(&f.id) {
            Some(&e) => {
                if let Ok((v, mut t, mut vis)) = q.get_mut(e) {
                    *t = place(f, v.offset);
                    *vis = Visibility::Visible;
                }
            }
            None => {
                let offset = views.offsets.remove(&f.id).unwrap_or(Vec3::ZERO);
                let look = look_of(f.team);
                let mut e = commands.spawn((BoltView { id: f.id, offset }, place(f, offset), Visibility::Visible));
                if let Some(a) = &assets {
                    e.insert(a.bolt_bundle(look));
                }
                let id = e.id();
                views.by_id.insert(f.id, id);
            }
        }
    }
    // Offsets of shots whose bolt never showed (stopped within the step).
    if views.offsets.len() > 256 {
        let cut = views.offsets.len() - 256;
        let old: Vec<BoltId> = views.offsets.keys().take(cut).copied().collect();
        for id in old {
            views.offsets.remove(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use battle_sim::ballistics::Bolt;

    #[test]
    fn streaks_trail_one_step_and_join_the_true_path() {
        let mut b = Bolt::new(Vec3::ZERO, Vec3::NEG_Z, 600.0, 500.0);
        let step = 5.0;
        b.pos = Vec3::new(0.0, 0.0, -10.0);
        b.travelled = 10.0;
        let offset = Vec3::new(0.2, -0.1, 0.0);
        // At the start of the frame the head is one step back, half joined.
        let (head, len) = streak(&b, offset, step, 0.0, 10.0, 3.0);
        assert!(head.abs_diff_eq(Vec3::new(0.1, -0.05, -5.0), 1e-5), "{head}");
        assert_eq!(len, 3.0);
        // At the end of it, on the true path.
        let (head, _) = streak(&b, offset, step, 1.0, 10.0, 3.0);
        assert!(head.abs_diff_eq(Vec3::new(0.0, 0.0, -10.0), 1e-5));
        // A new bolt never draws behind its start, and starts short.
        b.pos = Vec3::new(0.0, 0.0, -1.0);
        b.travelled = 1.0;
        let (head, len) = streak(&b, offset, step, 0.0, 10.0, 3.0);
        assert!(head.abs_diff_eq(offset, 1e-5), "{head}");
        assert!((len - 0.05).abs() < 1e-6);
        assert_eq!(look_of(TeamId::TWO), BoltLook::Enemy);
    }
}
