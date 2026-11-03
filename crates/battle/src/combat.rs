//! Shared combat state in the Bevy app: who can be hit ([`Target`]), their
//! [`Health`], bolts in flight, and render interpolation of everything the
//! fixed-rate simulation moves.
//!
//! Anything that shoots writes a [`FireBolt`]; [`step_bolts`] moves every
//! bolt each fixed step with swept rays against the world and every
//! target's hitboxes, applies damage, and reports [`Damaged`] and
//! [`Impact`]. Targets of the shooter's team are never hit.

use avian3d::character_controller::move_and_slide::MoveAndSlide;
use avian3d::prelude::SpatialQuery;
use bevy::prelude::*;

use crate::TuningRes;
use crate::ballistics::{Bolt, BoltStep, damage};
use crate::hitbox::{Hitbox, Zone};
use crate::physics::AvianWorld;

/// Something bolts can hit: its team and its hitboxes in world space,
/// refreshed by its owner every fixed step (empty when dead).
#[derive(Component, Debug, Clone, Default)]
pub struct Target {
    pub team: u8,
    pub hitboxes: Vec<Hitbox>,
}

/// Hit points.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct Health {
    pub current: f32,
    pub max: f32,
    /// Seconds since the last damage.
    pub since_damage: f32,
}

impl Health {
    pub fn new(max: f32) -> Health {
        Health { current: max, max, since_damage: f32::INFINITY }
    }

    pub fn is_dead(&self) -> bool {
        self.current <= 0.0
    }
}

/// How a bolt deals damage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BoltDamage {
    /// The tuned rifle damage, scaled by hit zone and distance.
    Rifle,
    /// A fixed amount, whatever the zone.
    Flat(f32),
}

/// The look of a bolt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoltLook {
    Player,
    Enemy,
}

/// Fire a bolt.
#[derive(Message, Debug, Clone, Copy)]
pub struct FireBolt {
    /// Where the bolt really starts (the shooter's eye).
    pub origin: Vec3,
    pub dir: Vec3,
    /// Where its streak starts (the viewmodel's muzzle), if elsewhere.
    pub muzzle: Option<Vec3>,
    pub speed: f32,
    /// Seconds it has already flown (shots between fixed steps).
    pub age: f32,
    pub team: u8,
    pub shooter: Option<Entity>,
    pub damage: BoltDamage,
    pub look: BoltLook,
}

/// A target took damage.
#[derive(Message, Debug, Clone, Copy)]
pub struct Damaged {
    pub target: Entity,
    pub shooter: Option<Entity>,
    pub amount: f32,
    pub zone: Zone,
    pub point: Vec3,
    /// Where the bolt came from.
    pub from: Vec3,
    pub killed: bool,
}

/// A bolt stopped.
#[derive(Message, Debug, Clone, Copy)]
pub struct Impact {
    pub point: Vec3,
    pub normal: Vec3,
    /// It hit a target, not the world.
    pub on_target: bool,
    pub look: BoltLook,
}

/// A bolt in flight.
#[derive(Component, Debug, Clone)]
pub struct BoltFlight {
    pub bolt: Bolt,
    pub team: u8,
    pub shooter: Option<Entity>,
    pub damage: BoltDamage,
    pub look: BoltLook,
    pub origin: Vec3,
    /// Drawn position (true position plus the muzzle offset) before and
    /// after the last fixed step.
    pub drawn_prev: Vec3,
    pub drawn_curr: Vec3,
}

/// Positions before and after the last fixed step, for drawing in between.
#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
pub struct Interp {
    pub prev: Vec3,
    pub curr: Vec3,
}

impl Interp {
    pub fn at(p: Vec3) -> Interp {
        Interp { prev: p, curr: p }
    }

    /// Moves to `p`, keeping the old position for interpolation.
    pub fn push(&mut self, p: Vec3) {
        self.prev = self.curr;
        self.curr = p;
    }

    /// Jumps to `p` without interpolating (teleports, respawns).
    pub fn snap(&mut self, p: Vec3) {
        self.prev = p;
        self.curr = p;
    }

    pub fn lerp(&self, alpha: f32) -> Vec3 {
        self.prev.lerp(self.curr, alpha)
    }
}

/// Entities whose [`Transform`] translation follows their [`Interp`].
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct FollowInterp;

/// Places every [`FollowInterp`] entity between its last two fixed steps.
pub fn interpolate(fixed: Res<Time<Fixed>>, mut q: Query<(&Interp, &mut Transform), With<FollowInterp>>) {
    let alpha = fixed.overstep_fraction();
    for (i, mut t) in &mut q {
        t.translation = i.lerp(alpha);
    }
}

/// Spawns new bolts and moves every bolt one fixed step.
#[allow(clippy::too_many_arguments)]
pub fn step_bolts(
    mut commands: Commands,
    time: Res<Time>,
    tuning: Res<TuningRes>,
    spatial: SpatialQuery,
    mover: MoveAndSlide,
    mut fire: MessageReader<FireBolt>,
    mut bolts: Query<(Entity, &mut BoltFlight)>,
    mut targets: Query<(Entity, &Target, &mut Health)>,
    mut damaged: MessageWriter<Damaged>,
    mut impacts: MessageWriter<Impact>,
    assets: Option<Res<crate::effects::EffectAssets>>,
) {
    let world = AvianWorld { query: &spatial, mover: &mover };
    let dt = time.delta_secs();
    let t = &tuning.0;
    let snapshot: Vec<(Entity, u8, Vec<Hitbox>)> = targets
        .iter()
        .filter(|(_, tg, h)| !h.is_dead() && !tg.hitboxes.is_empty())
        .map(|(e, tg, _)| (e, tg.team, tg.hitboxes.clone()))
        .collect();

    let mut fly = |flight: &mut BoltFlight, step: f32| -> bool {
        let candidates = snapshot
            .iter()
            .filter(|(e, team, _)| *team != flight.team && Some(*e) != flight.shooter)
            .map(|(e, _, boxes)| (*e, boxes.as_slice()));
        match flight.bolt.step(step, &world, candidates) {
            BoltStep::Flying => true,
            BoltStep::Expired => false,
            BoltStep::World(hit) => {
                impacts.write(Impact { point: hit.point, normal: hit.normal, on_target: false, look: flight.look });
                false
            }
            BoltStep::Target { target, zone, point, distance } => {
                let amount = match flight.damage {
                    BoltDamage::Rifle => damage(&t.damage, zone, distance),
                    BoltDamage::Flat(x) => x,
                };
                if let Ok((_, _, mut health)) = targets.get_mut(target)
                    && !health.is_dead()
                {
                    health.current -= amount;
                    health.since_damage = 0.0;
                    damaged.write(Damaged {
                        target,
                        shooter: flight.shooter,
                        amount,
                        zone,
                        point,
                        from: flight.origin,
                        killed: health.is_dead(),
                    });
                }
                impacts.write(Impact { point, normal: -flight.bolt.dir, on_target: true, look: flight.look });
                false
            }
        }
    };

    for (e, mut flight) in &mut bolts {
        flight.drawn_prev = flight.drawn_curr;
        if fly(&mut flight, dt) {
            flight.drawn_curr = flight.bolt.pos + flight.bolt.visual_offset();
        } else {
            commands.entity(e).despawn();
        }
    }

    for f in fire.read() {
        let mut bolt = Bolt::new(f.origin, f.dir, f.speed, t.bolt.max_range);
        if let Some(m) = f.muzzle {
            bolt = bolt.with_muzzle(m, t.bolt.converge_distance);
        }
        let start = f.origin + bolt.visual_offset();
        let mut flight = BoltFlight {
            bolt,
            team: f.team,
            shooter: f.shooter,
            damage: f.damage,
            look: f.look,
            origin: f.origin,
            drawn_prev: start,
            drawn_curr: start,
        };
        // A shot fired inside the step has already flown for its age.
        if f.age > 0.0 && !fly(&mut flight, f.age) {
            continue;
        }
        flight.drawn_curr = flight.bolt.pos + flight.bolt.visual_offset();
        let mut entity = commands.spawn((flight, Transform::from_translation(start), Visibility::Hidden));
        if let Some(a) = &assets {
            entity.insert(a.bolt_bundle(f.look));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interp_lerps_and_snaps() {
        let mut i = Interp::at(Vec3::ZERO);
        i.push(Vec3::X);
        assert_eq!(i.lerp(0.5), Vec3::new(0.5, 0.0, 0.0));
        i.snap(Vec3::Y);
        assert_eq!(i.lerp(0.3), Vec3::Y);
        let mut h = Health::new(400.0);
        assert!(!h.is_dead());
        h.current -= 400.0;
        assert!(h.is_dead());
    }
}

#[cfg(test)]
mod headless {
    //! The bolt pipeline in an app without a window: avian's spatial
    //! query, a target, a wall.

    use std::time::Duration;

    use avian3d::prelude::{Collider, PhysicsPlugins};
    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use crate::hitbox::mannequin;
    use crate::physics::static_collider;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin, PhysicsPlugins::default()))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(1.0 / 60.0)))
            .insert_resource(Time::<Fixed>::from_hz(120.0))
            .insert_resource(TuningRes::default())
            .add_message::<FireBolt>()
            .add_message::<Damaged>()
            .add_message::<Impact>()
            .add_systems(FixedUpdate, step_bolts);
        app.finish();
        app.cleanup();
        app
    }

    fn fire(app: &mut App, origin: Vec3, dir: Vec3, team: u8) {
        app.world_mut().write_message(FireBolt {
            origin,
            dir,
            muzzle: None,
            speed: 150.0,
            age: 0.0,
            team,
            shooter: None,
            damage: BoltDamage::Flat(40.0),
            look: BoltLook::Enemy,
        });
    }

    #[test]
    fn bolts_hit_targets_and_stop_at_walls() {
        let mut app = app();
        let feet = Vec3::new(0.0, 0.0, -14.0);
        let boxes = mannequin(1.9).iter().map(|h| h.placed(feet, 0.0)).collect();
        let target = app.world_mut().spawn((Target { team: 1, hitboxes: boxes }, Health::new(400.0))).id();
        app.world_mut().spawn((
            Transform::from_xyz(5.0, 1.5, -10.0),
            static_collider(Collider::cuboid(2.0, 3.0, 0.2), true, true),
        ));
        for _ in 0..3 {
            app.update();
        }
        // Straight at the chest: hit.
        let eye = Vec3::new(0.0, 1.45, 0.0);
        fire(&mut app, eye, (feet + Vec3::Y * 1.3 - eye).normalize(), 2);
        for _ in 0..30 {
            app.update();
        }
        let h = app.world().get::<Health>(target).unwrap();
        assert_eq!(h.current, 360.0, "the bolt hit the chest");
        // Same team: no damage. Through the wall at x = 5: stopped.
        fire(&mut app, eye, Vec3::NEG_Z, 1);
        fire(&mut app, Vec3::new(5.0, 1.45, 0.0), Vec3::NEG_Z, 2);
        for _ in 0..30 {
            app.update();
        }
        assert_eq!(app.world().get::<Health>(target).unwrap().current, 360.0);
        let bolts = app.world_mut().query::<&BoltFlight>().iter(app.world()).count();
        assert_eq!(bolts, 1, "only the same-team bolt still flies");
    }
}
