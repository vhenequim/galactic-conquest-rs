//! Target dummies: capsule mannequins with head, torso and limb hitboxes
//! that stand, strafe, bob between standing and crouching, or shoot back
//! (to test the damage indicator), fall over when killed and come back.

use avian3d::character_controller::move_and_slide::MoveAndSlide;
use avian3d::prelude::SpatialQuery;
use bevy::prelude::*;

use crate::TuningRes;
use crate::collide::CollisionWorld;
use crate::combat::{BoltDamage, BoltLook, Damaged, FireBolt, FollowInterp, Health, Interp, Target};
use crate::hitbox::{Zone, mannequin};
use crate::physics::AvianWorld;
use crate::player::Player;

/// The dummies' team.
pub const DUMMY_TEAM: u8 = 2;
/// Height of a standing dummy.
const STAND: f32 = 1.9;
/// Height of a crouched dummy.
const CROUCH: f32 = 1.35;
/// Farthest a shooter dummy fires from, metres.
const SHOOTER_RANGE: f32 = 40.0;

/// What a dummy does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Behavior {
    Stand,
    /// Back and forth along its local X axis, `amplitude` metres either
    /// side, peaking at `speed` m/s.
    Strafe {
        amplitude: f32,
        speed: f32,
    },
    /// Stands and crouches in turn, `period` seconds per cycle.
    Bob {
        period: f32,
    },
    /// Stands and fires at the player when it sees them.
    Shooter,
}

/// A target dummy.
#[derive(Component, Debug, Clone)]
pub struct Dummy {
    pub behavior: Behavior,
    pub home: Vec3,
    /// Facing (radians about +Y); strafes run across it.
    pub yaw: f32,
    pub clock: f32,
    /// Seconds since death, while dead.
    pub dead: Option<f32>,
    pub shot_timer: f32,
    pub height: f32,
    /// Seconds of hit flash left.
    pub flash: f32,
}

/// The visual body (pivot at the feet), tilted when the dummy dies.
#[derive(Component, Debug, Clone, Copy)]
pub struct DummyBody;

/// A dummy's own material, flashed when hit.
#[derive(Component, Debug, Clone)]
pub struct DummyLook {
    pub body: Handle<StandardMaterial>,
    pub head: Handle<StandardMaterial>,
    pub body_color: LinearRgba,
    pub head_color: LinearRgba,
}

/// Offset along the strafe axis at `time`: a sine whose peak speed is
/// `speed`, so it slows into each turn like a player.
pub fn strafe_offset(time: f32, amplitude: f32, speed: f32) -> f32 {
    if amplitude <= 0.0 {
        return 0.0;
    }
    amplitude * (time * speed / amplitude).sin()
}

/// Shared meshes for dummies.
#[derive(Resource, Clone)]
pub struct DummyMeshes {
    pub parts: Vec<(Handle<Mesh>, Transform, Zone)>,
    pub base: Handle<StandardMaterial>,
    pub head: Handle<StandardMaterial>,
}

/// Builds the dummy meshes from the mannequin layout.
pub fn setup_dummy_meshes(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let parts = mannequin(STAND)
        .iter()
        .map(|h| {
            let axis = h.b - h.a;
            let len = axis.length();
            let mesh = meshes.add(Capsule3d::new(h.radius, len));
            let rot = if len > 1e-4 { Quat::from_rotation_arc(Vec3::Y, axis / len) } else { Quat::IDENTITY };
            (mesh, Transform::from_translation((h.a + h.b) * 0.5).with_rotation(rot), h.zone)
        })
        .collect();
    let base = materials.add(StandardMaterial {
        base_color: Color::srgb(0.78, 0.74, 0.66),
        perceptual_roughness: 0.7,
        ..default()
    });
    let head = materials.add(StandardMaterial {
        base_color: Color::srgb(0.85, 0.55, 0.35),
        perceptual_roughness: 0.6,
        ..default()
    });
    commands.insert_resource(DummyMeshes { parts, base, head });
}

/// Spawns a dummy at `home` facing `yaw` (radians).
pub fn spawn_dummy(
    commands: &mut Commands,
    meshes: &DummyMeshes,
    materials: &mut Assets<StandardMaterial>,
    health: f32,
    home: Vec3,
    yaw: f32,
    behavior: Behavior,
) -> Entity {
    let body_mat = materials.get(&meshes.base).cloned().unwrap_or_default();
    let head_mat = materials.get(&meshes.head).cloned().unwrap_or_default();
    let tint = if behavior == Behavior::Shooter { Color::srgb(0.45, 0.6, 0.45) } else { body_mat.base_color };
    let body = materials.add(StandardMaterial { base_color: tint, ..body_mat });
    let head_color = head_mat.base_color.to_linear();
    let head = materials.add(head_mat);
    commands
        .spawn((
            Dummy { behavior, home, yaw, clock: 0.0, dead: None, shot_timer: 1.0, height: STAND, flash: 0.0 },
            DummyLook { body: body.clone(), head: head.clone(), body_color: tint.to_linear(), head_color },
            Name::new("dummy"),
            Target { team: DUMMY_TEAM, hitboxes: Vec::new() },
            Health::new(health),
            Interp::at(home),
            FollowInterp,
            Transform::from_translation(home).with_rotation(Quat::from_rotation_y(yaw)),
            Visibility::default(),
        ))
        .with_children(|p| {
            p.spawn((DummyBody, Transform::default(), Visibility::default())).with_children(|b| {
                for (mesh, t, zone) in &meshes.parts {
                    let m = if *zone == Zone::Head { head.clone() } else { body.clone() };
                    b.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(m), *t));
                }
            });
        })
        .id()
}

/// One fixed step of every dummy: movement, death and respawn, shooting.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn simulate_dummies(
    time: Res<Time>,
    tuning: Res<TuningRes>,
    spatial: SpatialQuery,
    mover: MoveAndSlide,
    player: Query<(&Interp, &Health), (With<Player>, Without<Dummy>)>,
    mut fire: MessageWriter<FireBolt>,
    mut sounds: MessageWriter<crate::audio::Sound>,
    mut dummies: Query<(Entity, &mut Dummy, &mut Health, &mut Interp, &mut Target)>,
) {
    let t = &tuning.0;
    let dt = time.delta_secs();
    let world = AvianWorld { query: &spatial, mover: &mover };
    let player_chest = player.single().ok().filter(|(_, h)| !h.is_dead()).map(|(i, _)| i.curr + Vec3::Y * 1.3);
    for (e, mut d, mut health, mut interp, mut target) in &mut dummies {
        d.flash = (d.flash - dt).max(0.0);
        if let Some(dead) = d.dead.as_mut() {
            *dead += dt;
            if *dead >= t.dummy.respawn_time {
                d.dead = None;
                d.clock = 0.0;
                *health = Health::new(t.dummy.health);
            } else {
                target.hitboxes.clear();
                let here = interp.curr;
                interp.push(here);
                continue;
            }
        }
        if health.is_dead() {
            d.dead = Some(0.0);
            target.hitboxes.clear();
            let here = interp.curr;
            interp.push(here);
            continue;
        }
        d.clock += dt;
        let across = Quat::from_rotation_y(d.yaw) * Vec3::X;
        let (pos, height) = match d.behavior {
            Behavior::Stand | Behavior::Shooter => (d.home, STAND),
            Behavior::Strafe { amplitude, speed } => {
                (d.home + across * strafe_offset(d.clock, amplitude, speed), STAND)
            }
            Behavior::Bob { period } => {
                let crouched = (d.clock / period.max(0.1)).fract() >= 0.5;
                (d.home, if crouched { CROUCH } else { STAND })
            }
        };
        d.height = height;
        interp.push(pos);
        target.hitboxes = mannequin(height).iter().map(|h| h.placed(pos, d.yaw)).collect();

        if d.behavior == Behavior::Shooter
            && let Some(chest) = player_chest
        {
            d.shot_timer -= dt;
            let muzzle = pos + Vec3::Y * 1.45 + across * 0.3;
            let to = chest - muzzle;
            let dist = to.length();
            if d.shot_timer <= 0.0 && dist < SHOOTER_RANGE && dist > 0.5 {
                d.shot_timer = t.dummy.shooter_interval;
                let dir = to / dist;
                let clear = world.ray(muzzle, dir, dist - 0.5).is_none();
                debug!("shooter dummy at {dist:.1} m: {}", if clear { "fires" } else { "no line of sight" });
                if clear {
                    let s = t.dummy.shooter_spread_deg.to_radians();
                    let k = d.clock * 12.9898;
                    let jitter = Vec2::new(
                        (k.sin() * 43758.55).rem_euclid(1.0) - 0.5,
                        (k.cos() * 24634.63).rem_euclid(1.0) - 0.5,
                    ) * 2.0;
                    let q = Quat::from_euler(EulerRot::YXZ, jitter.x * s, jitter.y * s, 0.0);
                    let look = Transform::default().looking_to(dir, Vec3::Y).rotation;
                    fire.write(FireBolt {
                        origin: muzzle,
                        dir: look * q * Vec3::NEG_Z,
                        muzzle: None,
                        speed: t.bolt.enemy_speed,
                        age: 0.0,
                        team: DUMMY_TEAM,
                        shooter: Some(e),
                        damage: BoltDamage::Flat(t.dummy.shooter_damage),
                        look: BoltLook::Enemy,
                    });
                    sounds.write(crate::audio::Sound {
                        kind: crate::audio::SoundKind::EnemyBlaster,
                        volume: (8.0 / dist.max(8.0)).max(0.15),
                    });
                }
            }
        }
    }
}

/// Hit flashes, crouching and the death fall, every rendered frame.
pub fn animate_dummies(
    mut damaged: MessageReader<Damaged>,
    mut dummies: Query<(&mut Dummy, &DummyLook, &Children)>,
    mut bodies: Query<&mut Transform, With<DummyBody>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    for hit in damaged.read() {
        if let Ok((mut d, _, _)) = dummies.get_mut(hit.target) {
            d.flash = 0.12;
        }
    }
    for (d, look, children) in &mut dummies {
        let tilt = d.dead.map_or(0.0, |s| (s / 0.35).clamp(0.0, 1.0));
        let tilt = tilt * tilt * (std::f32::consts::FRAC_PI_2 - 0.05);
        let squash = d.height / STAND;
        for child in children.iter() {
            if let Ok(mut body) = bodies.get_mut(child) {
                body.rotation = Quat::from_rotation_x(-tilt);
                body.scale = Vec3::new(1.0, squash, 1.0);
            }
        }
        let glow =
            if d.flash > 0.0 { LinearRgba::rgb(2500.0, 300.0, 150.0) * (d.flash / 0.12) } else { LinearRgba::BLACK };
        let dark = if d.dead.is_some() { 0.4 } else { 1.0 };
        for (h, color) in [(&look.body, look.body_color), (&look.head, look.head_color)] {
            if let Some(mut m) = materials.get_mut(h) {
                m.emissive = glow;
                m.base_color = Color::LinearRgba(color * dark);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strafe_peaks_at_its_speed_and_stays_in_range() {
        let (a, v) = (3.0, 5.25);
        let mut max_speed = 0.0f32;
        let dt = 1.0 / 120.0;
        for i in 0..1200 {
            let x0 = strafe_offset(i as f32 * dt, a, v);
            let x1 = strafe_offset((i + 1) as f32 * dt, a, v);
            assert!(x0.abs() <= a + 1e-5);
            max_speed = max_speed.max((x1 - x0).abs() / dt);
        }
        assert!((max_speed - v).abs() < 0.05, "{max_speed}");
        assert_eq!(strafe_offset(1.0, 0.0, 5.0), 0.0);
    }
}
