//! Blaster bolts: fast projectiles moved by swept rays, so nothing
//! tunnels at any speed or step length, and damage by hit zone.
//!
//! Each step a bolt tests the whole segment it covers against the world
//! ([`CollisionWorld::ray`]) and every target's hitboxes, and stops at the
//! nearest. The logical bolt flies from the eye along the aim; the streak
//! drawn for it starts at the viewmodel's muzzle and joins that path over
//! [`BoltTuning::converge_distance`](crate::tuning::BoltTuning) metres
//! ([`Bolt::visual_offset`]).

use bevy::math::Vec3;

use crate::collide::{CollisionWorld, RayHit};
use crate::hitbox::{Hitbox, Zone, ray_hitboxes};
use crate::tuning::DamageTuning;

/// A bolt in flight.
#[derive(Debug, Clone, PartialEq)]
pub struct Bolt {
    pub pos: Vec3,
    /// Unit direction.
    pub dir: Vec3,
    pub speed: f32,
    pub travelled: f32,
    pub max_range: f32,
    /// Offset of the drawn streak from the true path at the start
    /// (muzzle minus eye), fading out with distance.
    pub muzzle_offset: Vec3,
    pub converge_distance: f32,
}

/// What a bolt step ended with.
#[derive(Debug, Clone, PartialEq)]
pub enum BoltStep<T> {
    /// Still flying.
    Flying,
    /// Out of range.
    Expired,
    /// Hit the world.
    World(RayHit),
    /// Hit a target's hitbox.
    Target { target: T, zone: Zone, point: Vec3, distance: f32 },
}

impl Bolt {
    /// A bolt from `origin` along `dir` (normalized here; a zero direction
    /// flies along -Z).
    pub fn new(origin: Vec3, dir: Vec3, speed: f32, max_range: f32) -> Bolt {
        Bolt {
            pos: origin,
            dir: dir.try_normalize().unwrap_or(Vec3::NEG_Z),
            speed: speed.max(0.0),
            travelled: 0.0,
            max_range: max_range.max(0.0),
            muzzle_offset: Vec3::ZERO,
            converge_distance: 0.0,
        }
    }

    /// Draws the streak from `muzzle` and joins the true path over
    /// `distance` metres.
    pub fn with_muzzle(mut self, muzzle: Vec3, distance: f32) -> Bolt {
        self.muzzle_offset = muzzle - self.pos;
        self.converge_distance = distance.max(0.0);
        self
    }

    /// Offset of the drawn streak from the true position now.
    pub fn visual_offset(&self) -> Vec3 {
        if self.converge_distance <= 0.0 {
            return Vec3::ZERO;
        }
        let f = (1.0 - self.travelled / self.converge_distance).clamp(0.0, 1.0);
        self.muzzle_offset * f
    }

    /// Moves the bolt by `dt` seconds, stopping at the first thing on the
    /// way. `targets` gives each target's id and its hitboxes, already
    /// placed in the world.
    pub fn step<'a, T: Copy + 'a>(
        &mut self,
        dt: f32,
        world: &impl CollisionWorld,
        targets: impl IntoIterator<Item = (T, &'a [Hitbox])>,
    ) -> BoltStep<T> {
        if dt.is_nan() || dt <= 0.0 {
            return BoltStep::Flying;
        }
        let left = self.max_range - self.travelled;
        let len = (self.speed * dt).min(left.max(0.0));
        let world_hit = world.ray(self.pos, self.dir, len);
        let mut reach = world_hit.map_or(len, |h| h.distance);
        let mut target_hit = None;
        for (id, boxes) in targets {
            if let Some((t, i)) = ray_hitboxes(self.pos, self.dir, reach, boxes)
                && t <= reach
            {
                reach = t;
                target_hit = Some((id, boxes[i].zone));
            }
        }
        let start = self.pos;
        self.pos = start + self.dir * reach;
        self.travelled += reach;
        if let Some((target, zone)) = target_hit {
            return BoltStep::Target { target, zone, point: self.pos, distance: self.travelled };
        }
        if let Some(h) = world_hit {
            return BoltStep::World(h);
        }
        if self.travelled >= self.max_range - 1e-4 { BoltStep::Expired } else { BoltStep::Flying }
    }
}

/// Damage of one bolt hitting `zone` after flying `distance` metres.
pub fn damage(t: &DamageTuning, zone: Zone, distance: f32) -> f32 {
    let zone_scale = match zone {
        Zone::Head => t.head,
        Zone::Torso => t.torso,
        Zone::Limb => t.limb,
    };
    let falloff = match t.falloff {
        Some(f) if distance > f.start => {
            let span = f.end - f.start;
            let x = if span <= 0.0 { 1.0 } else { ((distance - f.start) / span).clamp(0.0, 1.0) };
            1.0 + (f.min_scale - 1.0) * x
        }
        _ => 1.0,
    };
    t.base * zone_scale * falloff
}

#[cfg(test)]
mod tests {
    use bevy::math::Quat;

    use super::*;
    use crate::collide::ShapeWorld;
    use crate::hitbox::mannequin;
    use crate::tuning::Falloff;

    #[test]
    fn swept_bolt_never_tunnels_through_a_thin_wall() {
        let mut w = ShapeWorld::new();
        // A 1 cm wall at x = 50.
        w.add_box(Vec3::new(50.0, 0.0, 0.0), Vec3::new(0.005, 5.0, 5.0), Quat::IDENTITY);
        // From slow to absurd speeds, at long steps, from many starts.
        for speed in [100.0, 600.0, 3000.0, 20_000.0] {
            for dt in [1.0 / 240.0, 1.0 / 120.0, 1.0 / 30.0, 0.25] {
                for start in 0..20 {
                    let x0 = start as f32 * 0.37;
                    let mut b = Bolt::new(Vec3::new(x0, 0.5, 0.0), Vec3::X, speed, 1000.0);
                    let hit = loop {
                        match b.step::<u32>(dt, &w, []) {
                            BoltStep::Flying => {}
                            other => break other,
                        }
                    };
                    match hit {
                        BoltStep::World(h) => {
                            assert!((h.point.x - 49.995).abs() < 1e-3, "{speed} {dt}: {h:?}");
                            assert!(h.normal.abs_diff_eq(Vec3::NEG_X, 1e-4));
                        }
                        other => panic!("tunnelled at {speed} m/s, dt {dt}: {other:?}"),
                    }
                    assert!(b.pos.x <= 49.996);
                }
            }
        }
    }

    #[test]
    fn bolt_hits_the_nearest_of_targets_and_walls() {
        let mut w = ShapeWorld::new();
        w.add_box(Vec3::new(0.0, 0.0, -40.0), Vec3::new(5.0, 5.0, 0.1), Quat::IDENTITY);
        let near: Vec<Hitbox> = mannequin(1.9).iter().map(|h| h.placed(Vec3::new(0.0, 0.0, -20.0), 0.0)).collect();
        let far: Vec<Hitbox> = mannequin(1.9).iter().map(|h| h.placed(Vec3::new(0.0, 0.0, -30.0), 0.0)).collect();
        let mut b = Bolt::new(Vec3::new(0.0, 1.7, 0.0), Vec3::NEG_Z, 600.0, 500.0);
        // One long step covers everything: the near head wins.
        match b.step(1.0, &w, [(2u8, far.as_slice()), (1u8, near.as_slice())]) {
            BoltStep::Target { target, zone, distance, .. } => {
                assert_eq!((target, zone), (1, Zone::Head));
                assert!((distance - (20.0 - 0.125)).abs() < 0.01, "{distance}");
            }
            other => panic!("{other:?}"),
        }
        // Behind a wall, a target is safe.
        let behind: Vec<Hitbox> = mannequin(1.9).iter().map(|h| h.placed(Vec3::new(0.0, 0.0, -45.0), 0.0)).collect();
        let mut b = Bolt::new(Vec3::new(0.0, 1.2, 0.0), Vec3::NEG_Z, 600.0, 500.0);
        assert!(matches!(b.step(1.0, &w, [(3u8, behind.as_slice())]), BoltStep::World(_)));
        // Out of range.
        let mut b = Bolt::new(Vec3::new(0.0, 1.2, 0.0), Vec3::Z, 600.0, 100.0);
        assert_eq!(b.step::<u8>(0.1, &w, []), BoltStep::Flying);
        assert_eq!(b.step::<u8>(0.1, &w, []), BoltStep::Expired);
        assert!((b.travelled - 100.0).abs() < 1e-3);
    }

    #[test]
    fn streak_converges_on_the_true_path() {
        let mut b = Bolt::new(Vec3::ZERO, Vec3::NEG_Z, 600.0, 500.0).with_muzzle(Vec3::new(0.2, -0.2, -0.5), 6.0);
        assert!(b.visual_offset().abs_diff_eq(Vec3::new(0.2, -0.2, -0.5), 1e-6));
        b.travelled = 3.0;
        assert!(b.visual_offset().abs_diff_eq(Vec3::new(0.1, -0.1, -0.25), 1e-6));
        b.travelled = 7.0;
        assert_eq!(b.visual_offset(), Vec3::ZERO);
    }

    #[test]
    fn damage_by_zone_and_distance() {
        let t = DamageTuning::default();
        assert_eq!(damage(&t, Zone::Head, 10.0), 120.0);
        assert_eq!(damage(&t, Zone::Torso, 10.0), 60.0);
        assert_eq!(damage(&t, Zone::Limb, 10.0), 45.0);
        assert_eq!(damage(&t, Zone::Torso, 10_000.0), 60.0, "no falloff by default");
        let t = DamageTuning { falloff: Some(Falloff { start: 50.0, end: 100.0, min_scale: 0.5 }), ..t };
        assert_eq!(damage(&t, Zone::Torso, 40.0), 60.0);
        assert!((damage(&t, Zone::Torso, 75.0) - 45.0).abs() < 1e-4);
        assert!((damage(&t, Zone::Head, 200.0) - 60.0).abs() < 1e-4);
        // 400 HP: seven body shots or four head shots.
        let hp = 400.0;
        let t = DamageTuning::default();
        assert_eq!((hp / damage(&t, Zone::Torso, 0.0)).ceil(), 7.0);
        assert_eq!((hp / damage(&t, Zone::Head, 0.0)).ceil(), 4.0);
    }
}
