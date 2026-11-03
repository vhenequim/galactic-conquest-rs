//! Targets on a real map: rebel soldier rigs (`all_inf_rifleman`) animated
//! by the soldier crate's [`Animator`], hit through their skeleton-fitted
//! capsules, moved by the same character controller as the player.
//!
//! [`plan_targets`] places them: at every rebel command post a shooter
//! (fires back with the shooter-dummy rules), a soldier standing guard and
//! one strafing; a few on the AI graph near the player's spawn; and
//! patrols walking or running along the graph's links ([`crate::patrol`]).
//! A killed target plays its death clip and comes back at its post after
//! [`DummyTuning::respawn_time`](crate::tuning::DummyTuning). Hits play
//! the animator's hit reaction.
//!
//! The simulation (movement, animation, hitboxes, shots) runs at the fixed
//! rate so the capsules match the drawn pose of the same step; drawing
//! interpolates the root and shows the last step's joints.

use std::sync::Arc;

use avian3d::character_controller::move_and_slide::MoveAndSlide;
use avian3d::prelude::SpatialQuery;
use battle_scene::BattleScene;
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use bevy::prelude::*;
use soldier::{Animator, AnimatorConfig, HitboxRig, SoldierAsset, SoldierMotion, Xform};

use crate::TuningRes;
use crate::collide::CollisionWorld;
use crate::combat::{BoltDamage, BoltLook, Damaged, FireBolt, FollowInterp, Health, Interp, Target};
use crate::dummy::{Behavior, DUMMY_TEAM, DummyMeshes, setup_dummy_meshes, spawn_dummy};
use crate::hitbox::{Hitbox, Zone};
use crate::level::{Map, MapData, TARGET_SIDE, side_team};
use crate::movement::{MoveInput, MoveState};
use crate::patrol::{Route, plan_route, walk_points};
use crate::physics::AvianWorld;
use crate::player::{Player, PlayerSpawn};
use crate::rig::{self, RigMeshes};
use crate::tuning::MoveTuning;
use crate::{SimSet, combat};

/// Farthest a shooter fires from, metres.
const SHOOTER_RANGE: f32 = 40.0;
/// Shooters and strafers turn to face the player within this distance.
const NOTICE_RANGE: f32 = 60.0;
/// Turn rate, radians per second.
const TURN_RATE: f32 = 6.0;
/// Patrols count a waypoint reached within this distance, metres.
const WAYPOINT_RADIUS: f32 = 1.2;
/// Seconds without getting closer to a waypoint before skipping it, and
/// before jumping to it.
const STUCK_SKIP: f32 = 3.0;
const STUCK_WARP: f32 = 10.0;

/// What a target does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BotKind {
    /// Stands guard facing its heading.
    Stand,
    /// Walks (or runs) back and forth along a route.
    Patrol { run: bool },
    /// Strafes left and right `amplitude` metres either side, facing the
    /// player when near.
    Strafe { amplitude: f32 },
    /// Stands and fires at the player when it sees them.
    Shooter,
}

/// One planned target.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub kind: BotKind,
    pub feet: Vec3,
    /// Radians, 0 facing +Z, positive toward +X.
    pub heading: f32,
    /// Patrol waypoints (feet positions on the floor).
    pub route: Vec<Vec3>,
}

/// The heading from `from` toward `to` (radians, 0 = +Z).
pub fn heading_to(from: Vec3, to: Vec3) -> f32 {
    let d = to - from;
    d.x.atan2(d.z)
}

/// Where the targets go: three at each rebel command post (a shooter, a
/// guard, a strafer), three on the AI graph 15 to 45 m from the player's
/// spawn, level with it and in its sight (a guard, a strafer and a walking
/// patrol), and six patrols spread over the graph (walking and running in
/// turn).
pub fn plan_targets(scene: &BattleScene, player: Vec3) -> Vec<Plan> {
    let mut plans = Vec::new();
    let team = side_team(scene, TARGET_SIDE).unwrap_or(2);
    for cp in scene.command_posts.iter().filter(|cp| i64::from(cp.team) == i64::from(team)) {
        let kinds = [BotKind::Shooter, BotKind::Stand, BotKind::Strafe { amplitude: 2.5 }];
        for (s, kind) in cp.spawns.iter().zip(kinds) {
            plans.push(Plan { kind, feet: Vec3::from(s.position), heading: s.yaw, route: Vec::new() });
        }
    }
    let nav = &scene.nav;
    // Hubs the player sees from the spawn, about level with it.
    let eye = player + Vec3::Y * 1.8;
    let mut near: Vec<(usize, f32)> = (0..nav.hubs.len())
        .filter_map(|i| {
            let p = Vec3::from(nav.walk_point(i)?);
            let d = (p - player).length();
            let chest = p + Vec3::Y * 1.3;
            let to = chest - eye;
            let seen = scene
                .raycast(eye.to_array(), (to / to.length()).to_array(), to.length(), battle_scene::Blocks::BULLET)
                .is_none();
            ((15.0..=45.0).contains(&d) && (p.y - player.y).abs() < 1.0 && seen).then_some((i, d))
        })
        .collect();
    near.sort_by(|a, b| a.1.total_cmp(&b.1));
    let near_kinds = [BotKind::Stand, BotKind::Strafe { amplitude: 3.0 }, BotKind::Patrol { run: false }];
    for (k, &(hub, _)) in near.iter().take(3).enumerate() {
        let feet = Vec3::from(nav.walk_point(hub).expect("hub exists"));
        let kind = near_kinds[k];
        let route = if matches!(kind, BotKind::Patrol { .. }) {
            walk_points(nav, &plan_route(nav, hub, 5, 7 + k as u64))
        } else {
            Vec::new()
        };
        plans.push(Plan { kind, feet, heading: heading_to(feet, player), route });
    }
    let n = nav.hubs.len();
    for i in 0..6usize.min(n) {
        let hub = (i * n / 6 + n / 12) % n;
        let route = walk_points(nav, &plan_route(nav, hub, 6, 101 + i as u64));
        if route.len() < 2 {
            continue;
        }
        let feet = route[0];
        let heading = heading_to(route[0], route[1]);
        plans.push(Plan { kind: BotKind::Patrol { run: i % 2 == 1 }, feet, heading, route });
    }
    plans
}

/// The rig's capsules placed for a pose: `model_pose` are the joints'
/// model-space transforms, the soldier stands at `feet` facing `heading`.
pub fn posed_hitboxes(rig: &HitboxRig, model_pose: &[Xform], feet: Vec3, heading: f32) -> Vec<Hitbox> {
    let root = rig::xform(Quat::from_rotation_y(heading), feet);
    rig.pose(model_pose, &root)
        .capsules
        .iter()
        .map(|c| {
            let zone = match c.zone {
                soldier::Zone::Head => Zone::Head,
                soldier::Zone::Torso => Zone::Torso,
                soldier::Zone::Limb => Zone::Limb,
            };
            Hitbox::new(Vec3::from(c.a), Vec3::from(c.b), c.radius, zone)
        })
        .collect()
}

/// The controller yaw (0 looks along -Z) that faces a heading.
pub fn move_yaw(heading: f32) -> f32 {
    heading + std::f32::consts::PI
}

/// Turns `from` toward `to` by at most `max` radians.
pub fn turn_toward(from: f32, to: f32, max: f32) -> f32 {
    let d = (to - from + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    from + d.clamp(-max, max)
}

/// A target on the map.
#[derive(Component, Debug, Clone)]
pub struct Bot {
    pub kind: BotKind,
    pub home: Vec3,
    pub home_heading: f32,
    pub route: Option<Route>,
    pub mover: MoveState,
    pub heading: f32,
    pub heading_prev: f32,
    pub animator: Animator,
    pub clock: f32,
    pub dead: Option<f32>,
    pub shot_timer: f32,
    pub shots: u32,
    pub hit: Option<Vec3>,
    pub strafe_dir: f32,
    /// Patrol progress: best distance to the waypoint and seconds since it improved.
    pub best: f32,
    pub stuck: f32,
}

impl Bot {
    /// Back at its post with full health, facing its heading, its route
    /// restarted and its patrol progress cleared.
    pub fn respawn(&mut self, movement: &MoveTuning) {
        self.dead = None;
        self.mover = MoveState::new(self.home + Vec3::Y * 0.05, movement);
        self.heading = self.home_heading;
        self.heading_prev = self.heading;
        self.route = self.route.take().map(|r| Route::new(r.points));
        self.best = f32::INFINITY;
        self.stuck = 0.0;
        self.hit = None;
    }
}

/// The joint entities of a drawn bot.
#[derive(Component, Debug, Clone)]
pub struct BotJoints(pub Vec<Entity>);

/// The target class's rig, shared by every bot.
#[derive(Resource, Clone)]
pub struct TargetRig {
    pub meshes: RigMeshes,
    pub asset: Arc<MapData>,
}

impl TargetRig {
    fn soldier(&self) -> &SoldierAsset {
        self.asset.target.as_ref().expect("a target rig needs the target soldier")
    }
}

/// Adds the targets: soldier rigs when the target class loaded, else
/// capsule dummies at the same places.
pub fn add_targets(app: &mut App, data: &Arc<MapData>) {
    if data.target.is_some() {
        app.add_systems(Startup, spawn_bots.after(crate::player::spawn_player))
            .add_systems(FixedUpdate, simulate_bots.in_set(SimSet::Actors).after(crate::player::simulate_player))
            .add_systems(Update, draw_bots.after(combat::interpolate));
    } else {
        app.add_systems(Startup, (setup_dummy_meshes, spawn_dummy_targets.after(setup_dummy_meshes)));
    }
}

fn spawn_dummy_targets(
    mut commands: Commands,
    map: Res<Map>,
    spawn: Res<PlayerSpawn>,
    meshes: Res<DummyMeshes>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    tuning: Res<TuningRes>,
) {
    for p in plan_targets(&map.0.scene, spawn.feet) {
        let behavior = match p.kind {
            BotKind::Stand | BotKind::Patrol { .. } => Behavior::Stand,
            BotKind::Strafe { amplitude } => Behavior::Strafe { amplitude, speed: tuning.0.movement.strafe_speed },
            BotKind::Shooter => Behavior::Shooter,
        };
        // Dummies face -Z at yaw 0.
        spawn_dummy(
            &mut commands,
            &meshes,
            &mut materials,
            tuning.0.dummy.health,
            p.feet,
            p.heading + std::f32::consts::PI,
            behavior,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_bots(
    mut commands: Commands,
    map: Res<Map>,
    spawn: Res<PlayerSpawn>,
    tuning: Res<TuningRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut bindposes: ResMut<Assets<SkinnedMeshInverseBindposes>>,
) {
    let data = map.0.clone();
    let Some(asset) = data.target.as_ref() else { return };
    let textures = &asset.textures;
    let rig_meshes = rig::build(
        &asset.model,
        &asset.rig.skeleton,
        asset.weapon.as_ref(),
        textures,
        &mut meshes,
        &mut materials,
        &mut images,
        &mut bindposes,
    );
    let t = &tuning.0;
    let bind: Vec<Xform> = asset.rig.skeleton.joints.iter().map(|j| j.bind_model).collect();
    let config = AnimatorConfig {
        reload_time: data.scene.unit(&asset.class).and_then(|u| u.primary()).map_or(1.5, |w| w.reload_time),
        ..default()
    };
    let plans = plan_targets(&data.scene, spawn.feet);
    for (i, p) in plans.iter().enumerate() {
        info!("target {i}: {:?} at {:.1} heading {:.0}", p.kind, p.feet, p.heading.to_degrees());
        let bot = Bot {
            kind: p.kind,
            home: p.feet,
            home_heading: p.heading,
            route: (!p.route.is_empty()).then(|| Route::new(p.route.clone())),
            mover: MoveState::new(p.feet + Vec3::Y * 0.05, &t.movement),
            heading: p.heading,
            heading_prev: p.heading,
            animator: Animator::new(config),
            clock: i as f32 * 0.37,
            dead: None,
            shot_timer: 1.0 + i as f32 * 0.13,
            shots: 0,
            hit: None,
            strafe_dir: if i % 2 == 0 { 1.0 } else { -1.0 },
            best: f32::INFINITY,
            stuck: 0.0,
        };
        let root = commands
            .spawn((
                bot,
                Name::new(format!("target {i}")),
                Target { team: DUMMY_TEAM, hitboxes: Vec::new() },
                Health::new(t.dummy.health),
                Interp::at(p.feet),
                FollowInterp,
                Transform::from_translation(p.feet).with_rotation(Quat::from_rotation_y(p.heading)),
                Visibility::default(),
            ))
            .id();
        let joints = rig::spawn(&mut commands, root, &rig_meshes, &bind, &rig::DrawOptions::default());
        commands.entity(root).insert(BotJoints(joints));
    }
    commands.insert_resource(TargetRig { meshes: rig_meshes, asset: data.clone() });
}

/// One fixed step of every target: behaviour, movement, animation,
/// hitboxes, shots, death and respawn.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn simulate_bots(
    time: Res<Time>,
    tuning: Res<TuningRes>,
    rig: Option<Res<TargetRig>>,
    spatial: SpatialQuery,
    mover_query: MoveAndSlide,
    player: Query<(&Interp, &Health), (With<Player>, Without<Bot>)>,
    mut damaged: MessageReader<Damaged>,
    mut fire: MessageWriter<FireBolt>,
    mut sounds: MessageWriter<crate::audio::Sound>,
    mut bots: Query<(Entity, &mut Bot, &mut Health, &mut Interp, &mut Target)>,
) {
    let Some(rig) = rig else { return };
    let asset = rig.soldier();
    let t = &tuning.0;
    let dt = time.delta_secs();
    let world = AvianWorld { query: &spatial, mover: &mover_query };
    let hits: Vec<Damaged> = damaged.read().copied().collect();
    let player_feet = player.single().ok().filter(|(_, h)| !h.is_dead()).map(|(i, _)| i.curr);
    for (e, mut bot, mut health, mut interp, mut target) in &mut bots {
        let bot = &mut *bot;
        bot.heading_prev = bot.heading;
        bot.clock += dt;
        for h in hits.iter().filter(|h| h.target == e) {
            let dir = (h.point - h.from).normalize_or_zero();
            // Into the soldier's local frame.
            bot.hit = Some(Quat::from_rotation_y(-bot.heading) * dir);
        }

        // Death and respawn.
        if bot.dead.is_none() && health.is_dead() {
            bot.dead = Some(0.0);
        }
        if let Some(d) = bot.dead.as_mut() {
            *d += dt;
            if *d >= t.dummy.respawn_time.max(2.5) {
                bot.respawn(&t.movement);
                *health = Health::new(t.dummy.health);
                interp.snap(bot.mover.feet);
            } else {
                let motion = SoldierMotion {
                    body_yaw: bot.heading,
                    dead: true,
                    hit: bot.hit.take().map(|v| v.to_array()),
                    ..default()
                };
                bot.animator.update(&asset.rig, dt, &motion);
                target.hitboxes.clear();
                let here = interp.curr;
                interp.push(here);
                continue;
            }
        }

        // Behaviour: where to face and where to go.
        let feet = bot.mover.feet;
        let to_player = player_feet.map(|p| p - feet);
        let near = to_player.filter(|d| d.length() < NOTICE_RANGE);
        let mut wish = Vec2::ZERO;
        let mut walk = false;
        let mut want_heading = bot.home_heading;
        let mut aiming = false;
        match bot.kind {
            BotKind::Stand => {}
            BotKind::Shooter => {
                if let Some(d) = near {
                    want_heading = d.x.atan2(d.z);
                    aiming = true;
                }
            }
            BotKind::Strafe { amplitude } => {
                if let Some(d) = near {
                    want_heading = d.x.atan2(d.z);
                    aiming = true;
                }
                let right = Vec3::new(-bot.heading.cos(), 0.0, bot.heading.sin());
                let offset = (feet - bot.home).dot(right);
                if offset > amplitude {
                    bot.strafe_dir = -1.0;
                } else if offset < -amplitude {
                    bot.strafe_dir = 1.0;
                }
                wish.x = bot.strafe_dir;
            }
            BotKind::Patrol { run } => {
                walk = !run;
                if let Some(route) = bot.route.as_mut() {
                    if route.reached(feet, WAYPOINT_RADIUS) {
                        bot.best = f32::INFINITY;
                        bot.stuck = 0.0;
                    }
                    if let Some(goal) = route.target() {
                        let d = goal - feet;
                        let dist = d.x.hypot(d.z);
                        want_heading = d.x.atan2(d.z);
                        let facing = (turn_toward(bot.heading, want_heading, 10.0) - bot.heading).abs();
                        if facing < 1.0 {
                            wish.y = 1.0;
                        }
                        if dist < bot.best - 0.3 {
                            bot.best = dist;
                            bot.stuck = 0.0;
                        } else {
                            bot.stuck += dt;
                        }
                        if bot.stuck > STUCK_WARP {
                            bot.mover = MoveState::new(goal + Vec3::Y * 0.05, &t.movement);
                            interp.snap(bot.mover.feet);
                            route.advance();
                            bot.best = f32::INFINITY;
                            bot.stuck = 0.0;
                        } else if bot.stuck > STUCK_SKIP && bot.best.is_finite() && bot.stuck - dt <= STUCK_SKIP {
                            route.advance();
                            bot.best = f32::INFINITY;
                        }
                    }
                }
            }
        }
        bot.heading = turn_toward(bot.heading, want_heading, TURN_RATE * dt);

        let input = MoveInput { wish, yaw: move_yaw(bot.heading), walk, ..default() };
        bot.mover.step(&input, &t.movement, &world, dt);
        let feet = bot.mover.feet;
        interp.push(feet);

        // Shooting back.
        let root = rig::xform(Quat::from_rotation_y(bot.heading), feet);
        let mut shots = 0;
        if bot.kind == BotKind::Shooter
            && let Some(p) = player_feet
        {
            bot.shot_timer -= dt;
            let muzzle = muzzle_world(asset, bot.animator.model_pose(), &root).unwrap_or(feet + Vec3::Y * 1.45);
            let chest = p + Vec3::Y * 1.3;
            let to = chest - muzzle;
            let dist = to.length();
            if bot.shot_timer <= 0.0 && dist < SHOOTER_RANGE && dist > 0.5 {
                bot.shot_timer = t.dummy.shooter_interval;
                let dir = to / dist;
                if world.ray(muzzle, dir, dist - 0.5).is_none() {
                    let s = t.dummy.shooter_spread_deg.to_radians();
                    let k = bot.clock * 12.9898;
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
                    shots = 1;
                }
            }
        }

        // Animation, then the capsules of this very pose.
        let local_v = Quat::from_rotation_y(-bot.heading) * bot.mover.velocity;
        let aim_pitch = match (aiming, to_player) {
            (true, Some(d)) => (d.y + 0.3).atan2(d.x.hypot(d.z)),
            _ => 0.0,
        };
        let motion = SoldierMotion {
            velocity: local_v.to_array(),
            body_yaw: bot.heading,
            crouch: bot.mover.crouched,
            sprint: bot.mover.sprinting,
            airborne: !bot.mover.grounded
                && (bot.mover.air_time > crate::fpview::AIR_DELAY || bot.mover.velocity.y > 1.0),
            aim_pitch,
            aim_yaw: 0.0,
            aiming: aiming || shots > 0,
            shots,
            reloading: false,
            hit: bot.hit.take().map(|v| v.to_array()),
            dead: false,
        };
        bot.animator.update(&asset.rig, dt, &motion);
        target.hitboxes = posed_hitboxes(&asset.hitboxes, bot.animator.model_pose(), feet, bot.heading);
    }
}

/// The weapon's muzzle in the world for a pose, if the rig has a weapon.
pub fn muzzle_world(asset: &SoldierAsset, model_pose: &[Xform], root: &Xform) -> Option<Vec3> {
    let w = asset.weapon.as_ref()?;
    let m = w.muzzle()?;
    let p = root.then(&w.placement(model_pose)).then(&m).translation;
    let v = Vec3::from(p);
    v.is_finite().then_some(v)
}

/// Turns the drawn bots and poses their joints.
pub fn draw_bots(
    fixed: Res<Time<Fixed>>,
    bots: Query<(&Bot, &BotJoints, Entity)>,
    mut transforms: Query<&mut Transform>,
) {
    let alpha = fixed.overstep_fraction();
    for (bot, joints, e) in &bots {
        if let Ok(mut t) = transforms.get_mut(e) {
            let a = bot.heading_prev;
            let h = turn_toward(a, bot.heading, std::f32::consts::PI) - a;
            t.rotation = Quat::from_rotation_y(a + h * alpha);
        }
        rig::pose_joints(&joints.0, bot.animator.model_pose(), &mut transforms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use soldier::{Capsule, Joint, Skeleton};

    #[test]
    fn targets_are_placed_at_rebel_posts_near_the_player_and_on_patrols() {
        let scene = battle_scene::test_arena();
        let player = Vec3::from(scene.command_posts[0].spawns[0].position);
        let plans = plan_targets(&scene, player);
        let at_posts = plans.iter().filter(|p| matches!(p.kind, BotKind::Shooter)).count();
        assert_eq!(at_posts, 1, "one rebel post, one shooter");
        // The guard near the player faces them.
        let near: Vec<&Plan> = plans
            .iter()
            .filter(|p| {
                let d = (p.feet - player).length();
                (15.0..=45.0).contains(&d) && matches!(p.kind, BotKind::Stand)
            })
            .collect();
        assert!(!near.is_empty());
        let facing = Vec3::new(near[0].heading.sin(), 0.0, near[0].heading.cos());
        assert!(facing.dot((player - near[0].feet).normalize()) > 0.99);
        // Patrols walk between linked hubs' walk points.
        let patrols: Vec<&Plan> = plans.iter().filter(|p| matches!(p.kind, BotKind::Patrol { .. })).collect();
        assert!(!patrols.is_empty());
        for p in patrols {
            assert!(p.route.len() >= 2 && p.route[0] == p.feet);
            for w in &p.route {
                assert!(
                    scene.nav.hubs.iter().any(|h| (h.position[0] - w.x).abs() < 1e-4 && (h.floor - w.y).abs() < 1e-4)
                );
            }
        }
    }

    #[test]
    fn headings_and_turns() {
        assert!((heading_to(Vec3::ZERO, Vec3::X) - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        // The controller's forward for a heading is that heading.
        let h = 0.7f32;
        let (fwd, _) = crate::movement::basis(move_yaw(h));
        assert!(fwd.abs_diff_eq(Vec3::new(h.sin(), 0.0, h.cos()), 1e-5));
        // Turning takes the short way round and stops at the target.
        let a = turn_toward(3.0, -3.0, 0.1);
        assert!(a > 3.0, "{a}");
        assert!((turn_toward(0.0, 0.05, 0.1) - 0.05).abs() < 1e-6);
    }

    #[test]
    fn respawn_restarts_the_route_and_clears_patrol_progress() {
        let movement = MoveTuning::default();
        let route = vec![Vec3::ZERO, Vec3::new(0.0, 0.0, 15.0), Vec3::new(10.0, 0.0, 15.0)];
        let mut route_state = Route::new(route.clone());
        route_state.advance();
        let mut bot = Bot {
            kind: BotKind::Patrol { run: false },
            home: route[0],
            home_heading: 0.0,
            route: Some(route_state),
            mover: MoveState::new(Vec3::new(9.0, 0.05, 14.0), &movement),
            heading: 2.0,
            heading_prev: 2.0,
            animator: Animator::new(AnimatorConfig::default()),
            clock: 0.0,
            dead: Some(3.0),
            shot_timer: 0.0,
            shots: 0,
            hit: Some(Vec3::X),
            strafe_dir: 1.0,
            best: 2.0,
            stuck: 4.0,
        };
        bot.respawn(&movement);
        assert!(bot.dead.is_none() && bot.hit.is_none());
        assert_eq!(bot.best, f32::INFINITY);
        assert_eq!(bot.stuck, 0.0);
        assert_eq!(bot.heading, 0.0);
        assert!(bot.mover.feet.abs_diff_eq(Vec3::Y * 0.05, 1e-4));
        assert_eq!(bot.route.as_ref().and_then(|r| r.target()), Some(route[1]));
    }

    /// A two-joint skeleton: a root and a head joint 1.6 m up.
    fn skeleton() -> Skeleton {
        let joint = |name: &str, parent: Option<usize>, t: [f32; 3]| {
            let bind = Xform { rotation: [0.0, 0.0, 0.0, 1.0], translation: t };
            let model = if parent.is_some() { Xform { translation: [0.0, 1.6, 0.0], ..bind } } else { bind };
            Joint {
                name: name.into(),
                hash: soldier::zero_crc(name),
                parent,
                bind,
                bind_model: model,
                inverse_bind: model.inverse().to_mat4(),
            }
        };
        Skeleton {
            name: "t".into(),
            joints: vec![joint("DummyRoot", None, [0.0; 3]), joint("bone_head", Some(0), [0.0, 1.6, 0.0])],
        }
    }

    #[test]
    fn hitboxes_follow_the_animated_skeleton() {
        let sk = skeleton();
        let rig = HitboxRig {
            capsules: vec![Capsule {
                name: "head".into(),
                joint: 1,
                a: [0.0, 0.0, 0.05],
                b: [0.0, 0.2, 0.05],
                radius: 0.15,
                zone: soldier::Zone::Head,
                damage_multiplier: 2.0,
                fitted_to: vec![],
                coverage: 1.0,
            }],
        };
        // The head joint nods forward 90 degrees about X in the pose.
        let mut pose: Vec<Xform> = sk.joints.iter().map(|j| j.bind_model).collect();
        let nod = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        pose[1].rotation = nod.to_array();
        let feet = Vec3::new(10.0, 2.0, -5.0);
        let heading = std::f32::consts::FRAC_PI_2;
        let boxes = posed_hitboxes(&rig, &pose, feet, heading);
        assert_eq!(boxes.len(), 1);
        assert_eq!(boxes[0].zone, Zone::Head);
        // By hand: joint frame, then the root's turn and position.
        let place = |p: Vec3| feet + Quat::from_rotation_y(heading) * (Vec3::new(0.0, 1.6, 0.0) + nod * p);
        assert!(boxes[0].a.abs_diff_eq(place(Vec3::new(0.0, 0.0, 0.05)), 1e-5), "{:?}", boxes[0]);
        assert!(boxes[0].b.abs_diff_eq(place(Vec3::new(0.0, 0.2, 0.05)), 1e-5));
        // And it is the rig's own placement.
        let own = rig.pose(&pose, &rig::xform(Quat::from_rotation_y(heading), feet));
        assert!(boxes[0].b.abs_diff_eq(Vec3::from(own.capsules[0].b), 1e-6));
    }

    /// The rebel rig walking: every capsule still wraps the skinned
    /// vertices it was fitted to. Skips without the install.
    #[test]
    fn rebel_hitboxes_wrap_the_animated_mesh() {
        let Some(root) = swbf_assets::install::find() else {
            eprintln!("skipped: no Battlefront II install");
            return;
        };
        let asset = soldier::load_soldier(&swbf_assets::install::lvl_dir(&root), "all_inf_rifleman").expect("loads");
        let mut anim = Animator::default();
        let motion = SoldierMotion { velocity: [0.0, 0.0, 3.0], aiming: true, aim_pitch: 0.2, ..Default::default() };
        for _ in 0..90 {
            anim.update(&asset.rig, 1.0 / 120.0, &motion);
        }
        let (feet, heading) = (Vec3::new(5.0, 1.0, -3.0), 0.8);
        let boxes = posed_hitboxes(&asset.hitboxes, anim.model_pose(), feet, heading);
        assert_eq!(boxes.len(), asset.hitboxes.capsules.len());
        let skin = asset.rig.skeleton.skinning_matrices(anim.model_pose());
        let skinned = asset.model.skin_positions(&skin);
        let place = |p: [f32; 3]| feet + Quat::from_rotation_y(heading) * Vec3::from(p);
        for (cap, b) in asset.hitboxes.capsules.iter().zip(&boxes) {
            let mut inside = 0;
            let mut total = 0;
            for (part, verts) in asset.model.parts.iter().zip(&skinned) {
                for (j, v) in part.joints.iter().zip(verts) {
                    if cap.fitted_to.contains(&usize::from(j[0])) {
                        total += 1;
                        let p = place(*v);
                        let ab = b.b - b.a;
                        let t = ((p - b.a).dot(ab) / ab.length_squared().max(1e-9)).clamp(0.0, 1.0);
                        inside += usize::from((p - (b.a + ab * t)).length() <= b.radius * 1.05);
                    }
                }
            }
            if total > 0 {
                let share = inside as f32 / total as f32;
                assert!(share > 0.85, "{}: {share:.2} of {total} vertices inside", cap.name);
            }
        }
    }
}
