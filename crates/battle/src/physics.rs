//! avian3d behind [`CollisionWorld`]: static colliders are entities, and
//! the controller's sweeps and the bolts' rays go through avian's spatial
//! query.
//!
//! A static collider belongs to [`Layer::Body`] when it stops soldiers and
//! to [`Layer::Bolt`] when it stops bolts (the original collision masks
//! `s` and `o`). [`static_collider`] makes the components for one.

use avian3d::character_controller::move_and_slide::MoveAndSlide;
use avian3d::prelude::*;
use bevy::prelude::*;

use crate::collide::{Body, CollisionWorld, Contact, RayHit, SweepHit};

/// Collision layers.
#[derive(PhysicsLayer, Clone, Copy, Debug, Default)]
pub enum Layer {
    #[default]
    Default,
    /// Stops soldier movement.
    Body,
    /// Stops blaster bolts.
    Bolt,
}

/// Components of a static collider that stops bodies and/or bolts.
pub fn static_collider(collider: Collider, bodies: bool, bolts: bool) -> impl Bundle {
    let mut layers = LayerMask::NONE;
    if bodies {
        layers |= Layer::Body;
    }
    if bolts {
        layers |= Layer::Bolt;
    }
    (RigidBody::Static, collider, CollisionLayers::new(layers, LayerMask::NONE))
}

/// The [`CollisionWorld`] of the running app.
pub struct AvianWorld<'a, 'w, 's> {
    pub query: &'a SpatialQuery<'w, 's>,
    pub mover: &'a MoveAndSlide<'w, 's>,
}

impl AvianWorld<'_, '_, '_> {
    fn capsule(body: Body) -> Collider {
        Collider::capsule(body.radius, body.half_segment() * 2.0)
    }
}

impl CollisionWorld for AvianWorld<'_, '_, '_> {
    fn sweep(&self, body: Body, feet: Vec3, dir: Vec3, max_distance: f32) -> Option<SweepHit> {
        let dir = Dir3::new(dir).ok()?;
        let config = ShapeCastConfig {
            max_distance,
            target_distance: 0.0,
            compute_contact_on_penetration: true,
            ignore_origin_penetration: true,
        };
        let filter = SpatialQueryFilter::from_mask(Layer::Body);
        let hit =
            self.query.cast_shape(&Self::capsule(body), body.center(feet), Quat::IDENTITY, dir, &config, &filter)?;
        let normal = hit.normal1.try_normalize().unwrap_or(-*dir);
        Some(SweepHit { distance: hit.distance, normal, point: hit.point1 })
    }

    fn contacts(&self, body: Body, feet: Vec3, margin: f32, out: &mut Vec<Contact>) {
        let filter = SpatialQueryFilter::from_mask(Layer::Body);
        self.mover.intersections(
            &Self::capsule(body),
            body.center(feet),
            Quat::IDENTITY,
            margin,
            &filter,
            |_, point, normal| {
                out.push(Contact { normal: *normal, distance: -point.penetration });
                true
            },
        );
    }

    fn ray(&self, origin: Vec3, dir: Vec3, max_distance: f32) -> Option<RayHit> {
        self.cast_ray(origin, dir, max_distance, Layer::Bolt)
    }

    fn body_ray(&self, origin: Vec3, dir: Vec3, max_distance: f32) -> Option<RayHit> {
        self.cast_ray(origin, dir, max_distance, Layer::Body)
    }
}

impl AvianWorld<'_, '_, '_> {
    fn cast_ray(&self, origin: Vec3, dir: Vec3, max_distance: f32, layer: Layer) -> Option<RayHit> {
        let d = Dir3::new(dir).ok()?;
        let filter = SpatialQueryFilter::from_mask(layer);
        let hit = self.query.cast_ray(origin, d, max_distance, true, &filter)?;
        Some(RayHit { distance: hit.distance, normal: hit.normal, point: origin + dir * hit.distance })
    }
}
