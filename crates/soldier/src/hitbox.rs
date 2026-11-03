//! Hitboxes: capsules on the skeleton, fitted to the skinned vertices.
//!
//! Soldier models have no collision of their own, so hit detection uses
//! one capsule per body part, each attached to a joint and fitted (in that
//! joint's bind frame) to the bind-pose vertices skinned to the part's
//! joints: the axis is the vertices' principal direction, the radius covers
//! [`FIT_COVERAGE`] of them (a few outliers such as helmet ridges and
//! shoulder pads stay outside so the capsules do not balloon). The ends are
//! inset by whichever fraction of the radius gives the smallest capsule, so
//! wide, short parts (abdomen, pelvis) come out as spheres. Head-skinned
//! vertices well below the head joint (collar and neck, which the soldier
//! models skin to `bone_head`) are fitted as the neck instead, see
//! [`HEAD_NECK_SPLIT`]. A part with too few vertices gets a capsule from
//! its joint to its child joint.
//!
//! A capsule wraps whatever the model skins to its joints: the rebel
//! soldier skins its backpack to `bone_ribcage`, so its chest capsule is a
//! sphere of 0.35 m that also covers the pack (and reaches about 8 cm in
//! front of the chest). Splitting such parts into several capsules was
//! tried and dropped: fitted to surface vertices, the pieces hug the skin
//! and leave the inside of the body uncovered.
//!
//! [`HitboxRig::pose`] places the capsules with animated model-space joint
//! transforms and the capsule's world placement; [`PosedHitboxes::raycast`]
//! returns the nearest hit with its zone and damage multiplier.

use crate::math::{Vec3, Xform, add, cross, dot, length, normalize_or, scale, sub};
use crate::mesh::SkinnedModel;
use crate::skeleton::Skeleton;

/// Fraction of a part's vertices its fitted capsule contains.
pub const FIT_COVERAGE: f32 = 0.97;

/// Fraction of each contributing joint's own vertices a part's capsule
/// contains at least (a joint with few vertices, such as a shoulder pad
/// skinned to a clavicle, could otherwise fall mostly outside).
pub const JOINT_COVERAGE: f32 = 0.95;

/// Which damage rule a capsule uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Zone {
    Head,
    Torso,
    Limb,
}

/// Damage multiplier per zone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoneMultipliers {
    pub head: f32,
    pub torso: f32,
    pub limb: f32,
}

impl Default for ZoneMultipliers {
    /// Head 2, torso 1, limbs 0.75: a modern shooter's defaults, not from
    /// the game data (the original has no hit zones for soldiers).
    fn default() -> Self {
        Self { head: 2.0, torso: 1.0, limb: 0.75 }
    }
}

impl ZoneMultipliers {
    pub fn of(&self, zone: Zone) -> f32 {
        match zone {
            Zone::Head => self.head,
            Zone::Torso => self.torso,
            Zone::Limb => self.limb,
        }
    }
}

/// One body part: the joints whose vertices it is fitted to (the first is
/// the one it moves with) and its zone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PartSpec {
    pub name: &'static str,
    pub joints: &'static [&'static str],
    pub zone: Zone,
}

/// The soldier body parts.
pub const SOLDIER_PARTS: [PartSpec; 15] = [
    PartSpec { name: "head", joints: &["bone_head"], zone: Zone::Head },
    PartSpec { name: "neck", joints: &["bone_neck"], zone: Zone::Torso },
    PartSpec { name: "chest", joints: &["bone_ribcage", "bone_l_clavicle", "bone_r_clavicle"], zone: Zone::Torso },
    PartSpec { name: "abdomen", joints: &["bone_b_spine", "bone_a_spine"], zone: Zone::Torso },
    PartSpec { name: "pelvis", joints: &["bone_pelvis", "bone_root"], zone: Zone::Torso },
    PartSpec { name: "l_upperarm", joints: &["bone_l_upperarm"], zone: Zone::Limb },
    PartSpec { name: "r_upperarm", joints: &["bone_r_upperarm"], zone: Zone::Limb },
    PartSpec { name: "l_forearm", joints: &["bone_l_forearm", "bone_l_hand"], zone: Zone::Limb },
    PartSpec { name: "r_forearm", joints: &["bone_r_forearm", "bone_r_hand"], zone: Zone::Limb },
    PartSpec { name: "l_thigh", joints: &["bone_l_thigh"], zone: Zone::Limb },
    PartSpec { name: "r_thigh", joints: &["bone_r_thigh"], zone: Zone::Limb },
    PartSpec { name: "l_calf", joints: &["bone_l_calf"], zone: Zone::Limb },
    PartSpec { name: "r_calf", joints: &["bone_r_calf"], zone: Zone::Limb },
    PartSpec { name: "l_foot", joints: &["bone_l_foot", "bone_l_toe"], zone: Zone::Limb },
    PartSpec { name: "r_foot", joints: &["bone_r_foot", "bone_r_toe"], zone: Zone::Limb },
];

/// A capsule in the frame of its joint.
#[derive(Debug, Clone, PartialEq)]
pub struct Capsule {
    pub name: String,
    /// The joint it moves with.
    pub joint: usize,
    /// Segment ends in the joint's frame.
    pub a: Vec3,
    pub b: Vec3,
    pub radius: f32,
    pub zone: Zone,
    pub damage_multiplier: f32,
    /// Joints whose vertices it was fitted to (empty for a fallback capsule).
    pub fitted_to: Vec<usize>,
    /// Fraction of those vertices inside it in the bind pose (1 for a fallback).
    pub coverage: f32,
}

/// Every capsule of a soldier.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HitboxRig {
    pub capsules: Vec<Capsule>,
}

/// A capsule placed in the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldCapsule {
    pub a: Vec3,
    pub b: Vec3,
    pub radius: f32,
    pub zone: Zone,
    pub damage_multiplier: f32,
    pub joint: usize,
}

/// The capsules of one soldier in the world, with a bounding sphere for a
/// cheap first test.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PosedHitboxes {
    pub capsules: Vec<WorldCapsule>,
    /// `[x, y, z, radius]` around every capsule.
    pub bounds: [f32; 4],
}

/// The nearest capsule a ray hits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayHit {
    /// Distance along the (normalized) ray direction.
    pub distance: f32,
    pub point: Vec3,
    /// Index into [`PosedHitboxes::capsules`] (and [`HitboxRig::capsules`]).
    pub capsule: usize,
    pub zone: Zone,
    pub damage_multiplier: f32,
    pub joint: usize,
}

impl HitboxRig {
    /// Fit the [`SOLDIER_PARTS`] capsules to a skinned model's bind-pose
    /// vertices. Parts whose first joint the skeleton lacks are skipped.
    pub fn fit(skeleton: &Skeleton, model: &SkinnedModel, multipliers: &ZoneMultipliers) -> HitboxRig {
        // Model-space bind vertices per part, each with the joint it is skinned to.
        let mut sets: Vec<Vec<(usize, Vec3)>> = SOLDIER_PARTS
            .iter()
            .map(|spec| {
                let joints = spec.joints.iter().filter_map(|n| skeleton.find(n));
                joints.flat_map(|j| model.vertices_of_joint(j).into_iter().map(move |p| (j, p))).collect()
            })
            .collect();
        split_head_and_neck(skeleton, &mut sets);
        let mut capsules = Vec::new();
        for (spec, labelled) in SOLDIER_PARTS.iter().zip(sets) {
            let Some(primary) = skeleton.find(spec.joints[0]) else { continue };
            let to_local = skeleton.joints[primary].bind_model.inverse();
            let points: Vec<Vec3> = labelled.iter().map(|&(_, p)| to_local.apply(p)).collect();
            let mut joints: Vec<usize> = labelled.iter().map(|l| l.0).collect();
            joints.sort_unstable();
            joints.dedup();
            let ((a, b, radius), coverage, fitted_to) = if points.len() >= 8 {
                let (a, b, mut r) = fit_capsule(&points, FIT_COVERAGE);
                // Every joint keeps at least JOINT_COVERAGE of its own
                // vertices inside, however few it has.
                for &j in &joints {
                    let d: Vec<f32> = labelled
                        .iter()
                        .zip(&points)
                        .filter(|(l, _)| l.0 == j)
                        .map(|(_, &p)| distance_to_segment(p, a, b))
                        .collect();
                    r = r.max(percentile(d, JOINT_COVERAGE));
                }
                ((a, b, r), coverage(&points, a, b, r), joints)
            } else {
                (fallback(skeleton, primary), 1.0, Vec::new())
            };
            capsules.push(Capsule {
                name: spec.name.to_owned(),
                joint: primary,
                a,
                b,
                radius,
                zone: spec.zone,
                damage_multiplier: multipliers.of(spec.zone),
                fitted_to,
                coverage,
            });
        }
        HitboxRig { capsules }
    }

    /// Fraction of the vertices skinned to `joint` (bind pose) inside any
    /// capsule; `None` when it has no vertices.
    pub fn joint_coverage(&self, skeleton: &Skeleton, model: &SkinnedModel, joint: usize) -> Option<f32> {
        let points = model.vertices_of_joint(joint);
        if points.is_empty() {
            return None;
        }
        let inside = points
            .iter()
            .filter(|&&p| {
                self.capsules.iter().any(|c| {
                    let to_local = skeleton.joints[c.joint].bind_model.inverse();
                    distance_to_segment(to_local.apply(p), c.a, c.b) <= c.radius * (1.0 + 1e-4)
                })
            })
            .count();
        Some(inside as f32 / points.len() as f32)
    }

    /// Set every capsule's multiplier from its zone.
    pub fn set_multipliers(&mut self, m: &ZoneMultipliers) {
        for c in &mut self.capsules {
            c.damage_multiplier = m.of(c.zone);
        }
    }

    /// The capsule with this name.
    pub fn find(&self, name: &str) -> Option<&Capsule> {
        self.capsules.iter().find(|c| c.name == name)
    }

    /// Place the capsules: `model_pose` are the joints' model-space
    /// transforms (e.g. [`crate::Animator::model_pose`]), `root` the
    /// soldier's world placement (capsule origin between the feet).
    pub fn pose(&self, model_pose: &[Xform], root: &Xform) -> PosedHitboxes {
        let capsules: Vec<WorldCapsule> = self
            .capsules
            .iter()
            .map(|c| {
                let xf = root.then(&model_pose.get(c.joint).copied().unwrap_or_default());
                WorldCapsule {
                    a: xf.apply(c.a),
                    b: xf.apply(c.b),
                    radius: c.radius,
                    zone: c.zone,
                    damage_multiplier: c.damage_multiplier,
                    joint: c.joint,
                }
            })
            .collect();
        let bounds = if capsules.is_empty() {
            [0.0; 4]
        } else {
            let n = capsules.len() as f32 * 2.0;
            let c = capsules.iter().fold([0.0; 3], |s, k| add(s, add(k.a, k.b)));
            let c = scale(c, 1.0 / n);
            let r =
                capsules.iter().map(|k| length(sub(k.a, c)).max(length(sub(k.b, c))) + k.radius).fold(0.0f32, f32::max);
            [c[0], c[1], c[2], r]
        };
        PosedHitboxes { capsules, bounds }
    }
}

impl PosedHitboxes {
    /// The nearest capsule along a ray within `max_distance`. `direction`
    /// need not be normalized; the distance is in metres along it.
    pub fn raycast(&self, origin: Vec3, direction: Vec3, max_distance: f32) -> Option<RayHit> {
        let d = normalize_or(direction, [0.0; 3]);
        if d == [0.0; 3] {
            return None;
        }
        let [cx, cy, cz, r] = self.bounds;
        ray_sphere(origin, d, [cx, cy, cz], r).filter(|&t| t <= max_distance)?;
        let mut best: Option<RayHit> = None;
        for (i, c) in self.capsules.iter().enumerate() {
            if let Some(t) = ray_capsule(origin, d, c.a, c.b, c.radius)
                && t <= max_distance
                && best.is_none_or(|b| t < b.distance)
            {
                best = Some(RayHit {
                    distance: t,
                    point: add(origin, scale(d, t)),
                    capsule: i,
                    zone: c.zone,
                    damage_multiplier: c.damage_multiplier,
                    joint: c.joint,
                });
            }
        }
        best
    }
}

/// Entry distance of a ray into a sphere (0 when starting inside).
fn ray_sphere(o: Vec3, d: Vec3, c: Vec3, r: f32) -> Option<f32> {
    let oc = sub(o, c);
    let b = dot(oc, d);
    let cc = dot(oc, oc) - r * r;
    if cc <= 0.0 {
        return Some(0.0);
    }
    let h = b * b - cc;
    if h < 0.0 || b > 0.0 {
        return None;
    }
    Some(-b - h.sqrt())
}

/// Distance along a ray (`direction` normalized) to where it enters the
/// capsule with segment `a`-`b` and radius `r`; 0 when the origin is
/// inside, `None` when it misses or the capsule is behind.
pub fn ray_capsule(origin: Vec3, direction: Vec3, a: Vec3, b: Vec3, r: f32) -> Option<f32> {
    let d = normalize_or(direction, [0.0; 3]);
    if d == [0.0; 3] || r.is_nan() || r <= 0.0 {
        return None;
    }
    if distance_to_segment(origin, a, b) <= r {
        return Some(0.0);
    }
    let ba = sub(b, a);
    let oa = sub(origin, a);
    let baba = dot(ba, ba);
    let bard = dot(ba, d);
    let baoa = dot(ba, oa);
    let rdoa = dot(d, oa);
    let oaoa = dot(oa, oa);
    let mut best: Option<f32> = None;
    // The cylinder side.
    let qa = baba - bard * bard;
    if qa > 1e-9 {
        let qb = baba * rdoa - baoa * bard;
        let qc = baba * oaoa - baoa * baoa - r * r * baba;
        let h = qb * qb - qa * qc;
        if h >= 0.0 {
            let t = (-qb - h.sqrt()) / qa;
            let y = baoa + t * bard;
            if t >= 0.0 && y > 0.0 && y < baba {
                best = Some(t);
            }
        }
    }
    // The end caps.
    for c in [a, b] {
        if let Some(t) = ray_sphere(origin, d, c, r)
            && best.is_none_or(|bt| t < bt)
        {
            best = Some(t);
        }
    }
    best
}

/// Distance from `p` to the segment `a`-`b`.
pub fn distance_to_segment(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    let t = if l2 > 1e-12 { (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    length(sub(p, add(a, scale(ab, t))))
}

/// Fraction of `points` within `r` of the segment.
pub fn coverage(points: &[Vec3], a: Vec3, b: Vec3, r: f32) -> f32 {
    if points.is_empty() {
        return 1.0;
    }
    let inside = points.iter().filter(|&&p| distance_to_segment(p, a, b) <= r * (1.0 + 1e-4)).count();
    inside as f32 / points.len() as f32
}

fn percentile(mut v: Vec<f32>, q: f32) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f32::total_cmp);
    let i = ((v.len() as f32 * q).ceil() as usize).clamp(1, v.len()) - 1;
    v[i]
}

/// Fit a capsule `(a, b, radius)` around `points` covering `q` of them:
/// axis along the principal direction, ends inset by the fraction of the
/// radius that gives the smallest capsule.
pub fn fit_capsule(points: &[Vec3], q: f32) -> (Vec3, Vec3, f32) {
    let n = points.len().max(1) as f32;
    let c = scale(points.iter().fold([0.0; 3], |s, &p| add(s, p)), 1.0 / n);
    let mut cov = [[0.0f32; 3]; 3];
    for p in points {
        let d = sub(*p, c);
        for i in 0..3 {
            for j in 0..3 {
                cov[i][j] += d[i] * d[j] / n;
            }
        }
    }
    // Power iteration from the coordinate axis of largest variance.
    let start = (0..3).max_by(|&i, &j| cov[i][i].total_cmp(&cov[j][j])).unwrap_or(0);
    let mut axis = [0.0; 3];
    axis[start] = 1.0;
    for _ in 0..64 {
        let v: Vec3 = std::array::from_fn(|i| (0..3).map(|j| cov[i][j] * axis[j]).sum());
        axis = normalize_or(v, axis);
    }
    let proj: Vec<f32> = points.iter().map(|&p| dot(sub(p, c), axis)).collect();
    let (lo, hi) = proj.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), &s| (l.min(s), h.max(s)));
    let radial = |p: Vec3| length(cross(sub(p, c), axis));
    let r0 = percentile(points.iter().map(|&p| radial(p)).collect(), q);
    // Inset the ends by a fraction of the radius; keep the smallest volume.
    let mut best: Option<(f32, (Vec3, Vec3, f32))> = None;
    for k in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let mut r = r0;
        let mut seg = ([0.0; 3], [0.0; 3]);
        for _ in 0..3 {
            let e = k * r;
            let (s0, s1) = if lo + e <= hi - e { (lo + e, hi - e) } else { ((lo + hi) * 0.5, (lo + hi) * 0.5) };
            seg = (add(c, scale(axis, s0)), add(c, scale(axis, s1)));
            r = percentile(points.iter().map(|&p| distance_to_segment(p, seg.0, seg.1)).collect(), q).max(1e-3);
        }
        let volume = capsule_volume(seg.0, seg.1, r);
        if best.is_none_or(|b| volume < b.0) {
            best = Some((volume, (seg.0, seg.1, r)));
        }
    }
    best.map_or((c, c, r0.max(1e-3)), |b| b.1)
}

/// Volume of a capsule.
pub fn capsule_volume(a: Vec3, b: Vec3, r: f32) -> f32 {
    std::f32::consts::PI * r * r * (length(sub(b, a)) + 4.0 / 3.0 * r)
}

/// How far below the head joint (along the neck) head-skinned vertices
/// stop counting as head, metres. Soldier models skin the collar and the
/// neck to `bone_head` (the stormtrooper's head vertices reach 14 cm below
/// the joint, down to the shoulders); fitted as head they would make a
/// head sphere reaching the collarbones.
pub const HEAD_NECK_SPLIT: f32 = 0.08;

/// Move the head part's vertices lying more than [`HEAD_NECK_SPLIT`] below
/// the head joint (along the neck-to-head direction) into the neck part.
fn split_head_and_neck(skeleton: &Skeleton, sets: &mut [Vec<(usize, Vec3)>]) {
    let idx = |name: &str| SOLDIER_PARTS.iter().position(|p| p.name == name);
    let (Some(hi), Some(ni)) = (idx("head"), idx("neck")) else { return };
    let (Some(h), Some(n)) = (skeleton.find("bone_head"), skeleton.find("bone_neck")) else { return };
    let ph = skeleton.joints[h].bind_model.translation;
    let up = normalize_or(sub(ph, skeleton.joints[n].bind_model.translation), [0.0, 1.0, 0.0]);
    type Labelled = Vec<(usize, Vec3)>;
    let (keep, moved): (Labelled, Labelled) =
        sets[hi].iter().partition(|&&(_, p)| dot(sub(p, ph), up) >= -HEAD_NECK_SPLIT);
    sets[hi] = keep;
    sets[ni].extend(moved);
}

/// A capsule from a joint to its first child (or a small sphere), in the
/// joint's frame, for parts with no vertices.
fn fallback(skeleton: &Skeleton, joint: usize) -> (Vec3, Vec3, f32) {
    let child = skeleton.joints.iter().find(|j| j.parent == Some(joint) && length(j.bind.translation) > 0.02);
    match child {
        Some(c) => ([0.0; 3], c.bind.translation, 0.065),
        None => ([0.0; 3], [0.0; 3], 0.08),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn ray_hits_side_caps_and_misses() {
        let (a, b, r) = ([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.25);
        // Side, from +Z.
        let t = ray_capsule([0.0, 0.5, 5.0], [0.0, 0.0, -1.0], a, b, r).unwrap();
        assert!(close(t, 4.75), "{t}");
        // Top cap, from above.
        let t = ray_capsule([0.0, 3.0, 0.0], [0.0, -1.0, 0.0], a, b, r).unwrap();
        assert!(close(t, 1.75), "{t}");
        // Bottom cap from below, parallel to the axis.
        let t = ray_capsule([0.0, -2.0, 0.0], [0.0, 2.0, 0.0], a, b, r).unwrap();
        assert!(close(t, 1.75), "{t}");
        // Grazing the side just outside, and pointing away.
        assert!(ray_capsule([0.26, 0.5, 5.0], [0.0, 0.0, -1.0], a, b, r).is_none());
        assert!(ray_capsule([0.0, 0.5, 5.0], [0.0, 0.0, 1.0], a, b, r).is_none());
        // Starting inside.
        assert_eq!(ray_capsule([0.0, 0.5, 0.1], [1.0, 0.0, 0.0], a, b, r), Some(0.0));
        // Diagonal through the cap region.
        let t = ray_capsule([2.0, 1.0 + 2.0, 0.0], [-1.0, -1.0, 0.0], a, b, r).unwrap();
        assert!(close(t, 2.0 * 2f32.sqrt() - 0.25), "{t}");
        // Degenerate inputs.
        assert!(ray_capsule([0.0; 3], [0.0; 3], a, b, r).is_none());
        assert!(ray_capsule([0.0, 0.5, 5.0], [0.0, 0.0, -1.0], a, b, f32::NAN).is_none());
    }

    #[test]
    fn raycast_picks_nearest_and_reports_zone() {
        let rig = HitboxRig {
            capsules: vec![
                Capsule {
                    name: "head".into(),
                    joint: 1,
                    a: [0.0, 0.0, 0.0],
                    b: [0.0, 0.1, 0.0],
                    radius: 0.12,
                    zone: Zone::Head,
                    damage_multiplier: 2.0,
                    fitted_to: vec![],
                    coverage: 1.0,
                },
                Capsule {
                    name: "chest".into(),
                    joint: 0,
                    a: [0.0, 0.0, 0.0],
                    b: [0.0, 0.5, 0.0],
                    radius: 0.2,
                    zone: Zone::Torso,
                    damage_multiplier: 1.0,
                    fitted_to: vec![],
                    coverage: 1.0,
                },
            ],
        };
        let pose = [
            Xform::new(crate::math::QUAT_IDENTITY, [0.0, 1.0, 0.0]),
            Xform::new(crate::math::QUAT_IDENTITY, [0.0, 1.7, 0.0]),
        ];
        let root = Xform::new(crate::math::QUAT_IDENTITY, [10.0, 0.0, 0.0]);
        let posed = rig.pose(&pose, &root);
        let hit = posed.raycast([10.0, 1.75, -20.0], [0.0, 0.0, 1.0], 100.0).unwrap();
        assert_eq!((hit.capsule, hit.zone), (0, Zone::Head));
        assert!(close(hit.distance, 20.0 - 0.12));
        let hit = posed.raycast([10.0, 1.2, 20.0], [0.0, 0.0, -2.0], 100.0).unwrap();
        assert_eq!(hit.zone, Zone::Torso);
        assert!(posed.raycast([10.0, 1.2, 20.0], [0.0, 0.0, -1.0], 5.0).is_none());
        assert!(posed.raycast([0.0, 1.2, 20.0], [0.0, 0.0, -1.0], 100.0).is_none());
    }

    #[test]
    fn fitted_capsule_covers_a_noisy_cylinder() {
        let mut seed = 3u32;
        let mut r = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1 << 24) as f32
        };
        let pts: Vec<Vec3> = (0..2000)
            .map(|_| {
                let (a, h, rad) = (r() * std::f32::consts::TAU, r() * 0.4, 0.06 * r().sqrt());
                // A tilted limb: axis (1, 1, 0).
                let s = std::f32::consts::FRAC_1_SQRT_2;
                let along = [h * s, h * s, 0.0];
                let side = [rad * a.cos() * s, -rad * a.cos() * s, rad * a.sin()];
                add(along, side)
            })
            .collect();
        let (a, b, rad) = fit_capsule(&pts, FIT_COVERAGE);
        assert!(coverage(&pts, a, b, rad) >= 0.95);
        assert!(rad < 0.07 && rad > 0.04, "{rad}");
        assert!(length(sub(b, a)) > 0.25, "{a:?} {b:?}");
    }
}
