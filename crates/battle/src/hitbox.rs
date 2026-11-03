//! Hit volumes of soldiers: capsules tagged with a damage zone.
//!
//! The original soldier models have no collision, so hit volumes are
//! built here. [`mannequin`] is a fixed layout for the target dummies and
//! the player; the soldier crate can build the same [`Hitbox`]es from a
//! skeleton's bones each step.

use bevy::math::{Quat, Vec3};

/// Where a bolt hit, for damage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Zone {
    Head,
    Torso,
    Limb,
}

/// A capsule from `a` to `b`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hitbox {
    pub a: Vec3,
    pub b: Vec3,
    pub radius: f32,
    pub zone: Zone,
}

impl Hitbox {
    pub const fn new(a: Vec3, b: Vec3, radius: f32, zone: Zone) -> Hitbox {
        Hitbox { a, b, radius, zone }
    }

    /// The capsule moved to `feet` and turned by `yaw` (radians about +Y).
    pub fn placed(&self, feet: Vec3, yaw: f32) -> Hitbox {
        let q = Quat::from_rotation_y(yaw);
        Hitbox { a: feet + q * self.a, b: feet + q * self.b, ..*self }
    }

    /// Distance along the ray (unit `dir`) to the surface, if within
    /// `max`; 0 when the origin is inside.
    pub fn ray(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<f32> {
        ray_capsule(origin, dir, max, self.a, self.b, self.radius)
    }
}

/// The dummy and player layout for a soldier `height` metres tall
/// (feet at the origin, facing -Z, standing: 1.9 m). Seven capsules:
/// head, torso, two arms, two legs.
pub fn mannequin(height: f32) -> [Hitbox; 7] {
    let s = (height / 1.9).max(0.01);
    let p = |x: f32, y: f32, z: f32| Vec3::new(x, y * s, z);
    [
        Hitbox::new(p(0.0, 1.64, 0.0), p(0.0, 1.73, 0.0), 0.125, Zone::Head),
        Hitbox::new(p(0.0, 0.98, 0.0), p(0.0, 1.36, 0.0), 0.2, Zone::Torso),
        Hitbox::new(p(-0.29, 0.95, -0.04), p(-0.29, 1.4, 0.0), 0.075, Zone::Limb),
        Hitbox::new(p(0.29, 0.95, -0.04), p(0.29, 1.4, 0.0), 0.075, Zone::Limb),
        Hitbox::new(p(-0.11, 0.1, 0.0), p(-0.11, 0.8, 0.0), 0.095, Zone::Limb),
        Hitbox::new(p(0.11, 0.1, 0.0), p(0.11, 0.8, 0.0), 0.095, Zone::Limb),
        // Hips join the legs to the torso; they count as torso.
        Hitbox::new(p(-0.1, 0.86, 0.0), p(0.1, 0.86, 0.0), 0.15, Zone::Torso),
    ]
    .map(|h| Hitbox { radius: h.radius * s.sqrt(), ..h })
}

/// The nearest hitbox the ray meets within `max`: its distance and index.
pub fn ray_hitboxes(origin: Vec3, dir: Vec3, max: f32, boxes: &[Hitbox]) -> Option<(f32, usize)> {
    boxes
        .iter()
        .enumerate()
        .filter_map(|(i, h)| h.ray(origin, dir, max).map(|t| (t, i)))
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

/// Ray against a capsule (segment `a`-`b`, radius `r`): the distance to
/// the first surface point along the unit `dir`, within `max`. A ray that
/// starts inside returns 0.
pub fn ray_capsule(origin: Vec3, dir: Vec3, max: f32, a: Vec3, b: Vec3, r: f32) -> Option<f32> {
    if !(origin.is_finite() && dir.is_finite() && a.is_finite() && b.is_finite()) || r <= 0.0 {
        return None;
    }
    let ab = b - a;
    let len2 = ab.length_squared();
    // Inside?
    let along = if len2 > 0.0 { ((origin - a).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
    if (origin - (a + ab * along)).length_squared() <= r * r {
        return Some(0.0);
    }
    let mut best: Option<f32> = None;
    let mut consider = |t: f32| {
        if t >= 0.0 && t <= max && best.is_none_or(|b| t < b) {
            best = Some(t);
        }
    };
    // The cylinder's side.
    if len2 > 1e-12 {
        let axis = ab / len2.sqrt();
        let oa = origin - a;
        let d_perp = dir - axis * dir.dot(axis);
        let o_perp = oa - axis * oa.dot(axis);
        let qa = d_perp.length_squared();
        if qa > 1e-12 {
            let qb = 2.0 * d_perp.dot(o_perp);
            let qc = o_perp.length_squared() - r * r;
            let disc = qb * qb - 4.0 * qa * qc;
            if disc >= 0.0 {
                let t = (-qb - disc.sqrt()) / (2.0 * qa);
                let y = (oa + dir * t).dot(axis);
                if y >= 0.0 && y * y <= len2 {
                    consider(t);
                }
            }
        }
    }
    // The two end spheres.
    for c in [a, b] {
        let oc = origin - c;
        let hb = oc.dot(dir);
        let disc = hb * hb - (oc.length_squared() - r * r);
        if disc >= 0.0 {
            consider(-hb - disc.sqrt());
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ray_capsule_side_caps_and_misses() {
        let (a, b) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 2.0, 0.0));
        // Side.
        let t = ray_capsule(Vec3::new(-5.0, 1.0, 0.0), Vec3::X, 100.0, a, b, 0.5).unwrap();
        assert!((t - 4.5).abs() < 1e-5);
        // Top cap, straight down the axis.
        let t = ray_capsule(Vec3::new(0.0, 10.0, 0.0), Vec3::NEG_Y, 100.0, a, b, 0.5).unwrap();
        assert!((t - 7.5).abs() < 1e-5);
        // Below the bottom sphere's equator, from the side.
        let t = ray_capsule(Vec3::new(-5.0, -0.3, 0.0), Vec3::X, 100.0, a, b, 0.5).unwrap();
        assert!((t - (5.0 - 0.4)).abs() < 1e-4, "{t}");
        // Misses: beside, too short, pointing away.
        assert!(ray_capsule(Vec3::new(-5.0, 1.0, 0.6), Vec3::X, 100.0, a, b, 0.5).is_none());
        assert!(ray_capsule(Vec3::new(-5.0, 1.0, 0.0), Vec3::X, 4.0, a, b, 0.5).is_none());
        assert!(ray_capsule(Vec3::new(-5.0, 1.0, 0.0), Vec3::NEG_X, 100.0, a, b, 0.5).is_none());
        // Inside.
        assert_eq!(ray_capsule(Vec3::new(0.1, 1.0, 0.0), Vec3::X, 100.0, a, b, 0.5), Some(0.0));
        // Bad data.
        assert!(ray_capsule(Vec3::NAN, Vec3::X, 100.0, a, b, 0.5).is_none());
    }

    #[test]
    fn mannequin_zones() {
        let boxes: Vec<Hitbox> = mannequin(1.9).iter().map(|h| h.placed(Vec3::new(10.0, 0.0, 0.0), 0.0)).collect();
        let shoot =
            |y: f32| ray_hitboxes(Vec3::new(10.0, y, 20.0), Vec3::NEG_Z, 100.0, &boxes).map(|(_, i)| boxes[i].zone);
        assert_eq!(shoot(1.7), Some(Zone::Head));
        assert_eq!(shoot(1.2), Some(Zone::Torso));
        assert_eq!(shoot(0.4), None, "between the legs");
        assert_eq!(shoot(2.0), None, "over the head");
        let leg = ray_hitboxes(Vec3::new(10.11, 0.4, 20.0), Vec3::NEG_Z, 100.0, &boxes).unwrap();
        assert_eq!(boxes[leg.1].zone, Zone::Limb);
        // A crouched mannequin's head is lower.
        let low: Vec<Hitbox> = mannequin(1.4).to_vec();
        assert!(low[0].b.y < 1.35);
    }
}
