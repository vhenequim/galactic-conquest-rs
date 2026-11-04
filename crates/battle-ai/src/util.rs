//! Small shared helpers: angles and the view frame, random draws, segment
//! distances, capture regions and floors.

use battle_scene::{BattleScene, Volume};
use battle_sim::SceneWorld;
use battle_sim::movement::basis;
use battle_sim::rng::SimRng;
use battle_sim::soldier::yaw_pitch_of;
use glam::{EulerRot, Quat, Vec2, Vec3};

/// An angle in degrees wrapped to -180..180.
pub(crate) fn wrap180(a: f32) -> f32 {
    (a + 180.0).rem_euclid(360.0) - 180.0
}

/// The horizontal part of a vector.
pub(crate) fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

/// Horizontal distance.
pub(crate) fn flat_dist(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).hypot(a.z - b.z)
}

/// View yaw and pitch (degrees) that look from `from` at `to`.
pub(crate) fn angles_to(from: Vec3, to: Vec3) -> Vec2 {
    let (y, p) = yaw_pitch_of(to - from);
    Vec2::new(y, p)
}

/// The angle in degrees between two directions (0 when either is zero).
pub(crate) fn angle_between(a: Vec3, b: Vec3) -> f32 {
    let (a, b) = (a.normalize_or_zero(), b.normalize_or_zero());
    if a == Vec3::ZERO || b == Vec3::ZERO {
        return 0.0;
    }
    a.dot(b).clamp(-1.0, 1.0).acos().to_degrees()
}

/// The difference between two view angles (yaw wrapped), degrees.
pub(crate) fn angle_delta(to: Vec2, from: Vec2) -> Vec2 {
    Vec2::new(wrap180(to.x - from.x), to.y - from.y)
}

/// A world direction as a movement wish in the view frame of `yaw_deg`
/// (x right, y forward).
pub(crate) fn wish_in_view(dir: Vec3, yaw_deg: f32) -> Vec2 {
    let (forward, right) = basis(yaw_deg.to_radians());
    Vec2::new(dir.dot(right), dir.dot(forward))
}

/// The right-hand horizontal unit vector of a view yaw.
pub(crate) fn view_right(yaw_deg: f32) -> Vec3 {
    basis(yaw_deg.to_radians()).1
}

/// Where a shot goes: the view rotated by the shot's cone offset (degrees,
/// x right, y up), as the player's rifle does.
pub(crate) fn shot_dir(view_yaw: f32, view_pitch: f32, spread: Vec2) -> Vec3 {
    let view = Quat::from_euler(EulerRot::YXZ, view_yaw.to_radians(), view_pitch.to_radians(), 0.0);
    let cone = Quat::from_euler(EulerRot::YXZ, (-spread.x).to_radians(), spread.y.to_radians(), 0.0);
    view * cone * Vec3::NEG_Z
}

/// A log-normal draw with the given mean and standard deviation.
pub(crate) fn lognormal(rng: &mut SimRng, mean: f32, sd: f32) -> f32 {
    let mean = mean.max(1e-4);
    let s2 = (1.0 + (sd / mean).powi(2)).ln();
    let mu = mean.ln() - 0.5 * s2;
    (mu + s2.sqrt() * rng.normal()).exp()
}

/// Two independent standard normals.
pub(crate) fn gauss2(rng: &mut SimRng) -> Vec2 {
    Vec2::new(rng.normal(), rng.normal())
}

/// A random unit vector in the plane.
pub(crate) fn random_unit2(rng: &mut SimRng) -> Vec2 {
    let a = rng.range(0.0, std::f32::consts::TAU);
    Vec2::new(a.cos(), a.sin())
}

/// A point uniformly inside a horizontal disc of radius `r` around `p`.
pub(crate) fn jitter_disc(rng: &mut SimRng, p: Vec3, r: f32) -> Vec3 {
    let d = random_unit2(rng) * r * rng.next_f32().sqrt();
    p + Vec3::new(d.x, 0.0, d.y)
}

/// The closest distance between segments `p1`-`q1` and `p2`-`q2`.
pub(crate) fn segment_distance(p1: Vec3, q1: Vec3, p2: Vec3, q2: Vec3) -> f32 {
    let d1 = q1 - p1;
    let d2 = q2 - p2;
    let r = p1 - p2;
    let a = d1.length_squared();
    let e = d2.length_squared();
    let f = d2.dot(r);
    let (s, t);
    if a <= 1e-9 && e <= 1e-9 {
        return r.length();
    }
    if a <= 1e-9 {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = d1.dot(r);
        if e <= 1e-9 {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut s0 = if denom > 1e-9 { ((b * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
            let mut t0 = (b * s0 + f) / e;
            if t0 < 0.0 {
                t0 = 0.0;
                s0 = (-c / a).clamp(0.0, 1.0);
            } else if t0 > 1.0 {
                t0 = 1.0;
                s0 = ((b - c) / a).clamp(0.0, 1.0);
            }
            s = s0;
            t = t0;
        }
    }
    ((p1 + d1 * s) - (p2 + d2 * t)).length()
}

/// The median of `v` (0 when empty); sorts it.
pub(crate) fn median(v: &mut [f32]) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f32::total_cmp);
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { 0.5 * (v[n / 2 - 1] + v[n / 2]) }
}

/// A post's capture volume.
pub(crate) fn capture_volume(scene: &BattleScene, post: usize) -> Option<&Volume> {
    scene.command_posts.get(post)?.capture.as_ref()
}

/// The centre of a post: its capture volume's centre, else the post itself.
pub(crate) fn post_centre(scene: &BattleScene, post: usize) -> Vec3 {
    let Some(cp) = scene.command_posts.get(post) else { return Vec3::ZERO };
    match &cp.capture {
        Some(v) => Vec3::from(v.pose.translation),
        None => Vec3::from(cp.pose.translation),
    }
}

/// True when a soldier with feet at `feet` counts as inside the post's
/// capture region (feet or chest inside, as the simulation counts).
pub(crate) fn in_region(scene: &BattleScene, post: usize, feet: Vec3) -> bool {
    capture_volume(scene, post)
        .is_some_and(|v| v.contains(feet.to_array()) || v.contains((feet + Vec3::Y * 1.2).to_array()))
}

/// The highest walkable floor at `x, z` between `top` and `bottom`.
pub(crate) fn floor_at(world: &SceneWorld, x: f32, z: f32, top: f32, bottom: f32) -> Option<f32> {
    let mut hits = Vec::new();
    world.floors(x, z, top, bottom, &mut hits);
    hits.iter().find(|h| h.normal.y > 0.7).map(|h| h.point.y)
}

/// A random standing point inside a post's capture region (on a floor,
/// with room to stand), or `None` after a few tries.
pub(crate) fn random_point_in_region(
    scene: &BattleScene,
    world: &SceneWorld,
    post: usize,
    rng: &mut SimRng,
) -> Option<Vec3> {
    let v = capture_volume(scene, post)?;
    let half = match v.shape {
        battle_scene::VolumeShape::Box { half_extents } => Vec3::from(half_extents),
        battle_scene::VolumeShape::Sphere { radius } => Vec3::splat(radius * 0.7),
        battle_scene::VolumeShape::Cylinder { radius, half_height } => {
            Vec3::new(radius * 0.7, half_height, radius * 0.7)
        }
    };
    let body = battle_sim::collide::Body { radius: 0.4, height: 1.8 };
    for _ in 0..12 {
        let local = [rng.range(-0.75, 0.75) * half.x, half.y, rng.range(-0.75, 0.75) * half.z];
        let top = Vec3::from(v.pose.apply(local));
        let bottom = Vec3::from(v.pose.apply([local[0], -half.y - 2.0, local[2]]));
        let Some(y) = floor_at(world, top.x, top.z, top.y.max(bottom.y), top.y.min(bottom.y)) else { continue };
        let p = Vec3::new(top.x, y, top.z);
        if in_region(scene, post, p) && world.fits(body, p + Vec3::Y * 0.05) {
            return Some(p);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angles_wrap_and_turn() {
        assert_eq!(wrap180(190.0), -170.0);
        assert_eq!(wrap180(-190.0), 170.0);
        let a = angles_to(Vec3::ZERO, Vec3::new(-1.0, 0.0, 0.0));
        assert!((a.x - 90.0).abs() < 1e-3 && a.y.abs() < 1e-3);
        // Looking along -X (yaw 90), +Z is to the left: a wish to the left.
        let w = wish_in_view(Vec3::Z, 90.0);
        assert!((w.x + 1.0).abs() < 1e-5 && w.y.abs() < 1e-5, "{w}");
        assert!(shot_dir(0.0, 0.0, Vec2::ZERO).abs_diff_eq(Vec3::NEG_Z, 1e-6));
        // A spread to the right turns the shot toward +X at yaw 0.
        assert!(shot_dir(0.0, 0.0, Vec2::new(5.0, 0.0)).x > 0.0);
    }

    #[test]
    fn segments_and_lognormals() {
        let d = segment_distance(Vec3::ZERO, Vec3::X, Vec3::new(0.5, 1.0, -1.0), Vec3::new(0.5, 1.0, 1.0));
        assert!((d - 1.0).abs() < 1e-5);
        let mut r = SimRng::new(3);
        let n = 20_000;
        let mean: f32 = (0..n).map(|_| lognormal(&mut r, 0.4, 0.1)).sum::<f32>() / n as f32;
        assert!((mean - 0.4).abs() < 0.01, "{mean}");
    }
}
