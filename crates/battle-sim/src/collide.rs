//! The collision queries the simulation needs, behind one trait so the
//! movement and ballistics code stays pure and testable.
//!
//! * [`CollisionWorld`] is what [`crate::movement`] and
//!   [`crate::ballistics`] call: sweep an upright capsule, list its
//!   contacts, cast a ray. Bodies (soldier movement) and bolts (ordnance)
//!   may collide with different shapes, as in the original game, where
//!   collision masks separate them.
//! * [`ShapeWorld`] answers them by brute force over a list of parry
//!   shapes. Tests use it; it is fine for a few hundred shapes.
//! * [`crate::world::SceneWorld`] answers them from two BVHs over the scene
//!   colliders, for the match simulation (headless, and the app once it
//!   drives a [`crate::sim::Match`]).
//! * `battle::physics::AvianWorld` answers them from avian's spatial
//!   query (a BVH over every collider entity) inside the Bevy app.
//!
//! Positions are metres, right-handed, +Y up.

use glam::{Quat, Vec3};
use parry3d::math::Pose;
use parry3d::query::{self, Ray, ShapeCastOptions};
use parry3d::shape::{Capsule, SharedShape};

/// An upright capsule standing on its lowest point: a body's feet are at
/// its position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Body {
    pub radius: f32,
    /// Total height, caps included.
    pub height: f32,
}

impl Body {
    /// Half the length of the capsule's inner segment.
    pub fn half_segment(&self) -> f32 {
        (self.height * 0.5 - self.radius).max(0.0)
    }

    /// The capsule's centre for feet at `feet`.
    pub fn center(&self, feet: Vec3) -> Vec3 {
        feet + Vec3::Y * (self.height * 0.5)
    }

    /// The parry shape (Y axis, centred on the origin).
    pub fn capsule(&self) -> Capsule {
        Capsule::new_y(self.half_segment(), self.radius)
    }
}

/// Where a sweep stopped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SweepHit {
    /// Distance travelled before touching.
    pub distance: f32,
    /// The surface's outward normal at the contact.
    pub normal: Vec3,
    /// The contact point on the surface.
    pub point: Vec3,
}

/// A surface near or inside a body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Contact {
    /// Direction that moves the body away from the surface.
    pub normal: Vec3,
    /// Signed distance to the surface: negative when penetrating.
    pub distance: f32,
}

/// Where a ray hit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayHit {
    pub distance: f32,
    pub normal: Vec3,
    pub point: Vec3,
}

/// The static world as the simulation sees it.
pub trait CollisionWorld {
    /// Moves `body` from `feet` along the unit vector `dir` up to
    /// `max_distance` and returns the first surface it touches. A body
    /// already touching or inside a surface returns distance 0 for it.
    fn sweep(&self, body: Body, feet: Vec3, dir: Vec3, max_distance: f32) -> Option<SweepHit>;

    /// Every surface within `margin` of `body` at `feet`, appended to `out`.
    fn contacts(&self, body: Body, feet: Vec3, margin: f32, out: &mut Vec<Contact>);

    /// The first surface a bolt meets along the unit vector `dir`.
    fn ray(&self, origin: Vec3, dir: Vec3, max_distance: f32) -> Option<RayHit>;

    /// The first surface that stops bodies along the unit vector `dir`
    /// (the controller reads the true ground normal under an edge with it).
    fn body_ray(&self, origin: Vec3, dir: Vec3, max_distance: f32) -> Option<RayHit>;
}

/// What a shape of a [`ShapeWorld`] blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Blocks {
    pub bodies: bool,
    pub bolts: bool,
}

impl Blocks {
    pub const ALL: Blocks = Blocks { bodies: true, bolts: true };
}

/// One static shape.
#[derive(Clone)]
pub struct StaticShape {
    pub pose: Pose,
    pub shape: SharedShape,
    pub blocks: Blocks,
}

/// A brute-force [`CollisionWorld`] over a list of parry shapes.
#[derive(Clone, Default)]
pub struct ShapeWorld {
    pub shapes: Vec<StaticShape>,
}

impl ShapeWorld {
    pub fn new() -> Self {
        ShapeWorld::default()
    }

    /// Adds any parry shape.
    pub fn add(&mut self, shape: SharedShape, position: Vec3, rotation: Quat, blocks: Blocks) -> &mut Self {
        self.shapes.push(StaticShape { pose: Pose::from_parts(position, rotation), shape, blocks });
        self
    }

    /// Adds a box from its centre and half extents.
    pub fn add_box(&mut self, center: Vec3, half: Vec3, rotation: Quat) -> &mut Self {
        self.add(SharedShape::cuboid(half.x, half.y, half.z), center, rotation, Blocks::ALL)
    }

    /// Adds an endless flat floor at height `y` (a half-space: a huge box
    /// would lose the skin gap to float precision in GJK).
    pub fn add_floor(&mut self, y: f32) -> &mut Self {
        self.add(SharedShape::halfspace(Vec3::Y), Vec3::new(0.0, y, 0.0), Quat::IDENTITY, Blocks::ALL)
    }
}

impl CollisionWorld for ShapeWorld {
    fn sweep(&self, body: Body, feet: Vec3, dir: Vec3, max_distance: f32) -> Option<SweepHit> {
        let q = SweepQuery::new(body, feet, dir, max_distance);
        nearest(self.shapes.iter().filter(|s| s.blocks.bodies).filter_map(|s| q.against(s)), |h| h.distance)
    }

    fn contacts(&self, body: Body, feet: Vec3, margin: f32, out: &mut Vec<Contact>) {
        let q = ContactQuery::new(body, feet, margin);
        out.extend(self.shapes.iter().filter(|s| s.blocks.bodies).filter_map(|s| q.against(s)));
    }

    fn ray(&self, origin: Vec3, dir: Vec3, max_distance: f32) -> Option<RayHit> {
        let ray = Ray::new(origin, dir);
        nearest(self.shapes.iter().filter(|s| s.blocks.bolts).filter_map(|s| ray_shape(s, &ray, max_distance)), |h| {
            h.distance
        })
    }

    fn body_ray(&self, origin: Vec3, dir: Vec3, max_distance: f32) -> Option<RayHit> {
        let ray = Ray::new(origin, dir);
        nearest(self.shapes.iter().filter(|s| s.blocks.bodies).filter_map(|s| ray_shape(s, &ray, max_distance)), |h| {
            h.distance
        })
    }
}

/// The first of `hits` with the smallest key (earlier wins ties), so every
/// world that tests shapes in the same order answers the same.
pub(crate) fn nearest<T>(hits: impl Iterator<Item = T>, key: impl Fn(&T) -> f32) -> Option<T> {
    let mut best: Option<T> = None;
    for h in hits {
        if best.as_ref().is_none_or(|b| key(&h) < key(b)) {
            best = Some(h);
        }
    }
    best
}

/// A capsule sweep against one shape at a time.
pub(crate) struct SweepQuery {
    capsule: Capsule,
    pose: Pose,
    dir: Vec3,
    options: ShapeCastOptions,
}

impl SweepQuery {
    pub(crate) fn new(body: Body, feet: Vec3, dir: Vec3, max_distance: f32) -> SweepQuery {
        let options = ShapeCastOptions {
            max_time_of_impact: max_distance,
            target_distance: 0.0,
            stop_at_penetration: false,
            compute_impact_geometry_on_penetration: true,
        };
        SweepQuery { capsule: body.capsule(), pose: Pose::from_translation(body.center(feet)), dir, options }
    }

    pub(crate) fn against(&self, s: &StaticShape) -> Option<SweepHit> {
        let hit = query::cast_shapes(
            &self.pose,
            self.dir,
            &self.capsule,
            &s.pose,
            Vec3::ZERO,
            s.shape.as_ref(),
            self.options,
        )
        .ok()??;
        // The second shape's normal and witness are in its own frame.
        let normal = (s.pose.rotation * hit.normal2).try_normalize().unwrap_or(-self.dir);
        let point = s.pose.transform_point(hit.witness2);
        Some(SweepHit { distance: hit.time_of_impact, normal, point })
    }
}

/// A capsule's contacts with one shape at a time.
pub(crate) struct ContactQuery {
    capsule: Capsule,
    pose: Pose,
    margin: f32,
}

impl ContactQuery {
    pub(crate) fn new(body: Body, feet: Vec3, margin: f32) -> ContactQuery {
        ContactQuery { capsule: body.capsule(), pose: Pose::from_translation(body.center(feet)), margin }
    }

    pub(crate) fn against(&self, s: &StaticShape) -> Option<Contact> {
        // The obstacle first: normal1 then points out of it, towards the
        // body (parry mishandles a half-space as the second shape).
        let c = query::contact(&s.pose, s.shape.as_ref(), &self.pose, &self.capsule, self.margin).ok()??;
        let normal = c.normal1.try_normalize()?;
        Some(Contact { normal, distance: c.dist })
    }
}

/// A ray against one shape, solid: a ray starting inside hits at 0.
pub(crate) fn ray_shape(s: &StaticShape, ray: &Ray, max_distance: f32) -> Option<RayHit> {
    ray_shape_with(s, ray, max_distance, true)
}

/// A ray against one shape; not `solid`, a ray starting inside a closed
/// shape hits its boundary on the way out.
pub(crate) fn ray_shape_with(s: &StaticShape, ray: &Ray, max_distance: f32, solid: bool) -> Option<RayHit> {
    let hit = s.shape.cast_ray_and_get_normal(&s.pose, ray, max_distance, solid)?;
    Some(RayHit {
        distance: hit.time_of_impact,
        normal: hit.normal.try_normalize().unwrap_or(-ray.dir),
        point: ray.origin + ray.dir * hit.time_of_impact,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: Body = Body { radius: 0.35, height: 1.9 };

    #[test]
    fn sweep_hits_a_wall_and_the_floor() {
        let mut w = ShapeWorld::new();
        w.add_floor(0.0).add_box(Vec3::new(5.0, 1.0, 0.0), Vec3::new(0.5, 1.0, 2.0), Quat::IDENTITY);
        let feet = Vec3::new(0.0, 0.01, 0.0);
        let hit = w.sweep(BODY, feet, Vec3::X, 10.0).expect("wall ahead");
        // Wall face at x = 4.5, capsule radius 0.35.
        assert!((hit.distance - 4.15).abs() < 1e-3, "{hit:?}");
        assert!(hit.normal.abs_diff_eq(Vec3::NEG_X, 1e-3), "{hit:?}");
        let down = w.sweep(BODY, Vec3::new(0.0, 0.5, 0.0), Vec3::NEG_Y, 1.0).expect("floor below");
        assert!((down.distance - 0.5).abs() < 1e-3);
        assert!(down.normal.abs_diff_eq(Vec3::Y, 1e-3));
        assert!(w.sweep(BODY, feet, Vec3::NEG_X, 10.0).is_none());
    }

    #[test]
    fn contacts_report_penetration_with_push_out_normals() {
        let mut w = ShapeWorld::new();
        w.add_floor(0.0);
        let mut out = Vec::new();
        w.contacts(BODY, Vec3::new(0.0, -0.1, 0.0), 0.01, &mut out);
        assert_eq!(out.len(), 1);
        assert!((out[0].distance + 0.1).abs() < 1e-3, "{out:?}");
        assert!(out[0].normal.abs_diff_eq(Vec3::Y, 1e-3));
    }

    #[test]
    fn ray_hits_the_nearest_face() {
        let mut w = ShapeWorld::new();
        w.add_box(Vec3::new(10.0, 0.0, 0.0), Vec3::splat(1.0), Quat::IDENTITY);
        w.add_box(Vec3::new(20.0, 0.0, 0.0), Vec3::splat(1.0), Quat::IDENTITY);
        let hit = w.ray(Vec3::ZERO, Vec3::X, 100.0).unwrap();
        assert!((hit.distance - 9.0).abs() < 1e-4);
        assert!(hit.normal.abs_diff_eq(Vec3::NEG_X, 1e-4));
        assert!(w.ray(Vec3::ZERO, Vec3::X, 8.0).is_none());
    }
}
