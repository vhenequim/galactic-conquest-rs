//! Hitboxes: capsules on the skeleton, fitted to the skinned vertices.
//!
//! Soldier models have no collision of their own, so hit detection uses
//! one capsule per body part, each attached to a joint and fitted (in that
//! joint's bind frame) to the bind-pose vertices skinned to the part's
//! joints: the axis is the vertices' principal direction (the trunk's
//! parts stand upright along the body instead), the radius covers
//! [`FIT_COVERAGE`] of them (a few outliers such as helmet ridges and
//! shoulder pads stay outside so the capsules do not balloon). The ends are
//! inset by whichever fraction of the radius gives the smallest capsule, so
//! wide, short parts (abdomen, pelvis) come out as spheres. Head-skinned
//! vertices well below the head joint (collar and neck, which the soldier
//! models skin to `bone_head`) are fitted as the neck instead, see
//! [`HEAD_NECK_SPLIT`]. A part with too few vertices gets a capsule from
//! its joint to its child joint.
//!
//! Two rules keep every model's hitboxes the same size whatever it wears,
//! so the factions' rifles, not their models, make the difference:
//!
//! * Gear carried on the back is not body: a torso part's vertices more
//!   than [`TORSO_BACK_DEPTH`] behind its joint (along the way the model
//!   faces, from heel to toe) are left out of the fit. The rebel soldier
//!   skins its backpack to `bone_ribcage`; fitted with it, its chest was a
//!   0.35 m sphere that covered the pack. What is left of a torso part
//!   can be a sparse ring of collar and strap vertices, whose principal
//!   direction is anyone's guess, so the trunk's capsules (chest, abdomen,
//!   pelvis) stand upright, and are at most [`TRUNK_MAX_RADIUS`] thick
//!   (loose clothes and armour stay outside).
//! * Every head is a sphere of [`HEAD_RADIUS`] at the fitted head's
//!   centre: a stormtrooper helmet (fitted 0.21 m) and a bare rebel head
//!   (0.15 m) take the same hits.
//!
//! Splitting a part into several capsules was tried and dropped: fitted
//! to surface vertices, the pieces hug the skin and leave the inside of
//! the body uncovered.
//!
//! Those two rules are the Galactic Civil War's ([`HitboxRule::Equal`],
//! [`HitboxRig::fit`]). The Clone Wars fit each class to its own visible
//! model instead ([`HitboxRule::Model`], [`HitboxRig::fit_model`]): a B1
//! is half a clone's target and a B2 about a clone's, by the same rules
//! for every class (`docs/design/clone-wars.md` 5.3).
//!
//! [`HitboxRig::pose`] places the capsules with animated model-space joint
//! transforms and the capsule's world placement; [`PosedHitboxes::raycast`]
//! returns the nearest hit with its zone and damage multiplier.

use crate::math::{Vec3, Xform, add, cross, dot, length, normalize_or, scale, sub};
use crate::measure::View;
use crate::mesh::SkinnedModel;
use crate::skeleton::Skeleton;

/// Fraction of a part's vertices its fitted capsule contains.
pub const FIT_COVERAGE: f32 = 0.97;

/// Fraction of each contributing joint's own vertices a part's capsule
/// contains at least (a joint with few vertices, such as a shoulder pad
/// skinned to a clavicle, could otherwise fall mostly outside).
pub const JOINT_COVERAGE: f32 = 0.95;

/// Torso vertices further than this behind their part's joint, metres,
/// are gear on the back (packs, tanks), not body. The stormtrooper's back
/// plate reaches 0.175 m behind its ribcage joint and stays; the rebel's
/// pack reaches 0.35 m.
pub const TORSO_BACK_DEPTH: f32 = 0.18;

/// The trunk's capsules are at most this thick, metres (a chest is about
/// 0.2 m from the spine to the skin): the rebel's loose jacket fitted a
/// 0.27 m chest and pelvis against the stormtrooper's 0.21 to 0.25 m.
pub const TRUNK_MAX_RADIUS: f32 = 0.22;

/// The radius of every head hitbox, metres.
pub const HEAD_RADIUS: f32 = 0.16;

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
/// the one it moves with), its zone, and whether it is part of the trunk
/// (chest, abdomen, pelvis: upright, at most [`TRUNK_MAX_RADIUS`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PartSpec {
    pub name: &'static str,
    pub joints: &'static [&'static str],
    pub zone: Zone,
    pub trunk: bool,
}

/// The soldier body parts.
pub const SOLDIER_PARTS: [PartSpec; 15] = [
    PartSpec { name: "head", joints: &["bone_head"], zone: Zone::Head, trunk: false },
    PartSpec { name: "neck", joints: &["bone_neck"], zone: Zone::Torso, trunk: false },
    PartSpec {
        name: "chest",
        joints: &["bone_ribcage", "bone_l_clavicle", "bone_r_clavicle"],
        zone: Zone::Torso,
        trunk: true,
    },
    PartSpec { name: "abdomen", joints: &["bone_b_spine", "bone_a_spine"], zone: Zone::Torso, trunk: true },
    PartSpec { name: "pelvis", joints: &["bone_pelvis", "bone_root"], zone: Zone::Torso, trunk: true },
    PartSpec { name: "l_upperarm", joints: &["bone_l_upperarm"], zone: Zone::Limb, trunk: false },
    PartSpec { name: "r_upperarm", joints: &["bone_r_upperarm"], zone: Zone::Limb, trunk: false },
    PartSpec { name: "l_forearm", joints: &["bone_l_forearm", "bone_l_hand"], zone: Zone::Limb, trunk: false },
    PartSpec { name: "r_forearm", joints: &["bone_r_forearm", "bone_r_hand"], zone: Zone::Limb, trunk: false },
    PartSpec { name: "l_thigh", joints: &["bone_l_thigh"], zone: Zone::Limb, trunk: false },
    PartSpec { name: "r_thigh", joints: &["bone_r_thigh"], zone: Zone::Limb, trunk: false },
    PartSpec { name: "l_calf", joints: &["bone_l_calf"], zone: Zone::Limb, trunk: false },
    PartSpec { name: "r_calf", joints: &["bone_r_calf"], zone: Zone::Limb, trunk: false },
    PartSpec { name: "l_foot", joints: &["bone_l_foot", "bone_l_toe"], zone: Zone::Limb, trunk: false },
    PartSpec { name: "r_foot", joints: &["bone_r_foot", "bone_r_toe"], zone: Zone::Limb, trunk: false },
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
        drop_back_gear(skeleton, &mut sets);
        let mut capsules = Vec::new();
        for (spec, labelled) in SOLDIER_PARTS.iter().zip(sets) {
            let Some(primary) = skeleton.find(spec.joints[0]) else { continue };
            let to_local = skeleton.joints[primary].bind_model.inverse();
            let points: Vec<Vec3> = labelled.iter().map(|&(_, p)| to_local.apply(p)).collect();
            let mut joints: Vec<usize> = labelled.iter().map(|l| l.0).collect();
            joints.sort_unstable();
            joints.dedup();
            let ((mut a, mut b, mut radius), mut coverage, fitted_to) = if points.len() >= 8 {
                // Torso capsules stand upright along the body; limbs follow
                // their vertices' main direction.
                let (a, b, mut r) = if spec.trunk {
                    fit_capsule_along(&points, to_local.rotate([0.0, 1.0, 0.0]), FIT_COVERAGE)
                } else {
                    fit_capsule(&points, FIT_COVERAGE)
                };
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
            if spec.trunk {
                // Loose clothes and armour stay outside the trunk.
                radius = radius.min(TRUNK_MAX_RADIUS);
                coverage = self::coverage(&points, a, b, radius);
            }
            if spec.zone == Zone::Head {
                // The standard head: a sphere at the fitted head's centre.
                let centre = scale(add(a, b), 0.5);
                (a, b, radius) = (centre, centre, HEAD_RADIUS);
                coverage = self::coverage(&points, a, b, radius);
            }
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
    /// capsule, gear on the back of a torso part left out; `None` when it
    /// has no such vertices.
    pub fn joint_coverage(&self, skeleton: &Skeleton, model: &SkinnedModel, joint: usize) -> Option<f32> {
        let mut points = model.vertices_of_joint(joint);
        let forward = body_forward(skeleton);
        for spec in SOLDIER_PARTS.iter().filter(|s| s.zone == Zone::Torso) {
            let owns = spec.joints.iter().any(|n| skeleton.find(n) == Some(joint));
            if let (true, Some(primary)) = (owns, skeleton.find(spec.joints[0])) {
                let at = skeleton.joints[primary].bind_model.translation;
                points.retain(|&p| !is_back_gear(p, at, forward));
            }
        }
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
    fit_capsule_along(points, axis, q)
}

/// [`fit_capsule`] with a given axis direction through the points' centre.
pub fn fit_capsule_along(points: &[Vec3], axis: Vec3, q: f32) -> (Vec3, Vec3, f32) {
    let n = points.len().max(1) as f32;
    let c = scale(points.iter().fold([0.0; 3], |s, &p| add(s, p)), 1.0 / n);
    let axis = normalize_or(axis, [0.0, 1.0, 0.0]);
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

/// The way the model faces in its bind pose (horizontal, model space):
/// from the heels to the toes, +Z when the feet are missing.
pub fn body_forward(skeleton: &Skeleton) -> Vec3 {
    let mut sum = [0.0; 3];
    for (foot, toe) in [("bone_l_foot", "bone_l_toe"), ("bone_r_foot", "bone_r_toe")] {
        if let (Some(f), Some(t)) = (skeleton.find(foot), skeleton.find(toe)) {
            let d = sub(skeleton.joints[t].bind_model.translation, skeleton.joints[f].bind_model.translation);
            sum = add(sum, [d[0], 0.0, d[2]]);
        }
    }
    normalize_or(sum, [0.0, 0.0, 1.0])
}

/// True when `p` lies more than [`TORSO_BACK_DEPTH`] behind the joint at
/// `joint` for a body facing `forward`.
pub fn is_back_gear(p: Vec3, joint: Vec3, forward: Vec3) -> bool {
    dot(sub(p, joint), forward) < -TORSO_BACK_DEPTH
}

/// Leave out of every torso part the vertices of gear on its back
/// ([`is_back_gear`] behind the part's own joint).
fn drop_back_gear(skeleton: &Skeleton, sets: &mut [Vec<(usize, Vec3)>]) {
    let forward = body_forward(skeleton);
    for (spec, set) in SOLDIER_PARTS.iter().zip(sets.iter_mut()) {
        if spec.zone != Zone::Torso {
            continue;
        }
        let Some(j) = skeleton.find(spec.joints[0]) else { continue };
        let at = skeleton.joints[j].bind_model.translation;
        set.retain(|&(_, p)| !is_back_gear(p, at, forward));
    }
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

/// How a class's hitboxes are fitted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HitboxRule {
    /// Equal hitboxes for every model (the Galactic Civil War).
    #[default]
    Equal,
    /// Fitted to each class's visible model.
    Model,
}

/// Gate C21 (`docs/design/clone-wars.md` 5.3): hitboxes over the visible
/// model, 1.15 to 1.35 in every pose, front and side; the fit sizes parts
/// ([`PART_COVER`], [`PART_AREA_MAX`]) and lands inside this band, but does
/// not aim at it.
pub const BODY_GATE: (f32, f32) = (1.15, 1.35);

/// Gate C21: the head zone over the visible head, 0.8 to 1.2 in every pose,
/// front and side, with at least [`HEAD_COVER_GATE`] of the visible head's
/// rays on the head zone.
pub const HEAD_GATE: (f32, f32) = (0.8, 1.2);

/// Gate C21: the share of the visible head whose rays meet the head zone
/// first.
pub const HEAD_COVER_GATE: f32 = 0.9;

/// The share of each part's own area (its triangles, front and side, on
/// average over the poses) [`HitboxRig::fit_model`] sizes its capsules to
/// cover: what you see of an arm is what you hit. The head's is
/// [`HEAD_COVER`].
pub const PART_COVER: f32 = 0.95;

/// The most area a part's capsules may have against the part's own, which
/// holds a part that a capsule fits badly (a hand, a boot) from spreading
/// air around it to reach [`PART_COVER`].
pub const PART_AREA_MAX: f32 = 1.6;

/// [`PART_COVER`] for the head (gate C21: 90% of the visible head's rays on
/// the head zone).
pub const HEAD_COVER: f32 = 0.95;

/// [`PART_AREA_MAX`] for the head (gate C21: head zone at most 1.2 times
/// the visible head).
pub const HEAD_AREA_MAX: f32 = 1.2;

/// A head capsule longer than this many times its thickness (ends
/// included) is split in two along its length, one capsule per half: a
/// B1's head is a skull and a long snout, which one capsule covers only
/// with air around the snout or holes at the skull. The clone's head is
/// 1.2 times as long as it is thick, the B1's 2.1.
pub const HEAD_SPLIT_ASPECT: f32 = 1.8;

/// Parts with fewer vertices than this are not fitted (nothing visible to
/// hit), and a model with fewer head vertices takes its head from the
/// chest.
pub const MIN_PART_VERTICES: usize = 8;

/// For a model whose head is its chest above the shoulders (the B2), chest
/// vertices more than this behind the chest joint are the back plate, not
/// the head, metres (the B2's dome reaches 3 cm behind its ribcage joint,
/// its back plate 14 to 20 cm).
pub const HEAD_BACK_DEPTH: f32 = 0.08;

/// Trunk vertices more than this above the top of the shoulders are gear
/// (the B1's antenna and pack top reach 2.04 m over shoulders at 1.66 m),
/// not chest, metres. The clone's chest ends 1 cm below its shoulders.
pub const CHEST_TOP_MARGIN: f32 = 0.06;

/// [`HEAD_AREA_MAX`] for a head taken from the chest (the B2's flat dome,
/// two capsules): measured on the B2 (CW1b), the most that keeps its head
/// zone within 1.2 times the dome side-on while 85% of the dome's rays
/// from the front still meet it.
pub const TRUNK_HEAD_AREA_MAX: f32 = 1.08;

/// On a model whose head comes from its chest (the B2), the chest vertices
/// up to this far below the head's lowest vertex and more than
/// [`HEAD_BACK_DEPTH`] behind the chest joint are the top of its back
/// plate: they get a torso capsule of their own (`back_top`), so the chest
/// can stop under the dome without leaving the head zone on the back,
/// metres.
pub const BACK_TOP_DROP: f32 = 0.10;

/// On a model whose head comes from its chest, the shoulder end of each
/// upper arm's capsule is moved this many radii along the arm: a bulky
/// shoulder capsule (the B2's) otherwise reaches above its shoulder and
/// hides the dome from the side.
pub const SHOULDER_INSET: f32 = 0.5;

/// The name of the back plate's top capsule ([`BACK_TOP_DROP`]).
pub const BACK_TOP: &str = "back_top";

/// Cell size of the silhouettes [`HitboxRig::fit_model`] scales on, metres.
pub const FIT_CELL: f32 = 0.02;

/// What [`HitboxRig::fit_model`] chose and measured.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FitReport {
    /// The scale on each fitted part's vertex-fitted radius (before the
    /// trunk's caps), by part name: the least that covers [`PART_COVER`]
    /// ([`HEAD_COVER`]) of its own area, held at [`PART_AREA_MAX`]
    /// ([`HEAD_AREA_MAX`]) times that area.
    pub scales: Vec<(&'static str, f32)>,
    /// What the viewer gets, each the mean over [`FitReport::poses`] at
    /// [`FIT_CELL`] (a cell counts for the zone its ray meets first):
    /// hitboxes / visible mesh from the front and from the side; the torso
    /// zone / visible torso, the limb zone / visible limbs and the head
    /// zone / visible head, front and side; and the share of the visible
    /// head on the head zone, front and side.
    pub front_ratio: f32,
    pub side_ratio: f32,
    pub torso_ratio: f32,
    pub limb_ratio: f32,
    pub head_ratio: f32,
    pub head_cover: f32,
    pub poses: Vec<&'static str>,
    /// The parts left out: no vertices to fit (the B2's neck).
    pub skipped: Vec<&'static str>,
    /// The trunk parts whose capsule lies across the body (shoulder to
    /// shoulder) rather than upright: the smaller of the two.
    pub lateral: Vec<&'static str>,
    /// The trunk parts whose radius a cap holds below their scale: the
    /// chest-top cap or [`TRUNK_MAX_RADIUS`].
    pub capped: Vec<&'static str>,
    /// Where the visible head's vertices came from: `bone_head`, or the
    /// chest above the shoulders for a model with none (the B2).
    pub head_from_trunk: bool,
    /// The head is two capsules: a long head ([`HEAD_SPLIT_ASPECT`], the
    /// B1's), or a flat dome taken from the chest (the B2's).
    pub split_head: bool,
}

/// The highest bind-pose vertex of the shoulders (upper arms and
/// clavicles), metres.
pub fn shoulder_top(skeleton: &Skeleton, model: &SkinnedModel) -> Option<f32> {
    ["bone_l_upperarm", "bone_r_upperarm", "bone_l_clavicle", "bone_r_clavicle"]
        .iter()
        .filter_map(|n| skeleton.find(n))
        .flat_map(|j| model.vertices_of_joint(j))
        .map(|p| p[1])
        .reduce(f32::max)
}

/// The [`SOLDIER_PARTS`] index each vertex (per part of the model) is
/// fitted to under [`HitboxRule::Model`], or `None` when it is gear; and
/// whether the head came from the chest. The rules, the same for every
/// class:
///
/// 1. a vertex belongs to the part of its strongest joint;
/// 2. on a model that skins no vertices to its neck joint (the human
///    soldiers, whose collars are skinned to the head), head vertices more
///    than [`HEAD_NECK_SPLIT`] below the head joint are neck (as in
///    [`HitboxRig::fit`]); a model with a neck of its own (the B1's rod)
///    keeps every head vertex as head (the B1's snout hangs below its head
///    joint);
/// 3. a model with no head vertices (the B2's head is skinned to its
///    ribcage) takes as its head the chest vertices above its shoulders
///    and no more than [`HEAD_BACK_DEPTH`] behind the chest joint (its
///    dome, not the top of its back plate);
/// 4. trunk vertices more than [`CHEST_TOP_MARGIN`] above the shoulders
///    are gear;
/// 5. torso vertices more than [`TORSO_BACK_DEPTH`] behind their part's
///    joint are gear on the back (as in [`HitboxRig::fit`]).
pub fn model_parts(skeleton: &Skeleton, model: &SkinnedModel) -> (Vec<Vec<Option<usize>>>, bool) {
    let part_of = |j: usize| {
        let name = &skeleton.joints[j].name;
        SOLDIER_PARTS.iter().position(|p| p.joints.iter().any(|n| n.eq_ignore_ascii_case(name)))
    };
    let idx = |name: &str| SOLDIER_PARTS.iter().position(|p| p.name == name);
    let (head, neck, chest) = (idx("head"), idx("neck"), idx("chest"));
    let own_neck = skeleton.find("bone_neck").is_some_and(|n| model.vertices_of_joint(n).len() >= MIN_PART_VERTICES);
    let head_at = skeleton.find("bone_head").filter(|_| !own_neck).map(|h| skeleton.joints[h].bind_model.translation);
    let up = match (skeleton.find("bone_head"), skeleton.find("bone_neck")) {
        (Some(h), Some(n)) => normalize_or(
            sub(skeleton.joints[h].bind_model.translation, skeleton.joints[n].bind_model.translation),
            [0.0, 1.0, 0.0],
        ),
        _ => [0.0, 1.0, 0.0],
    };
    let mut parts: Vec<Vec<Option<usize>>> = model
        .parts
        .iter()
        .map(|p| {
            (0..p.mesh.positions.len())
                .map(|i| {
                    let part = crate::mesh::dominant(p, i).and_then(part_of)?;
                    let pos = p.mesh.positions[i];
                    if Some(part) == head && head_at.is_some_and(|h| dot(sub(pos, h), up) < -HEAD_NECK_SPLIT) {
                        return neck;
                    }
                    Some(part)
                })
                .collect()
        })
        .collect();
    let shoulders = shoulder_top(skeleton, model);
    let head_count = parts.iter().flatten().filter(|&&p| p.is_some() && p == head).count();
    let head_from_trunk = head_count < MIN_PART_VERTICES && shoulders.is_some();
    let forward = body_forward(skeleton);
    let chest_at = skeleton.find("bone_ribcage").map(|j| skeleton.joints[j].bind_model.translation);
    for (k, labels) in parts.iter_mut().enumerate() {
        for (i, label) in labels.iter_mut().enumerate() {
            let Some(part) = *label else { continue };
            let pos = model.parts[k].mesh.positions[i];
            if let Some(top) = shoulders {
                let front = chest_at.is_none_or(|c| dot(sub(pos, c), forward) >= -HEAD_BACK_DEPTH);
                if head_from_trunk && Some(part) == chest && pos[1] > top && front {
                    *label = head;
                    continue;
                }
                if SOLDIER_PARTS[part].trunk && pos[1] > top + CHEST_TOP_MARGIN {
                    *label = None;
                    continue;
                }
            }
            let spec = &SOLDIER_PARTS[part];
            if spec.zone == Zone::Torso
                && let Some(j) = skeleton.find(spec.joints[0])
                && is_back_gear(pos, skeleton.joints[j].bind_model.translation, forward)
            {
                *label = None;
            }
        }
    }
    (parts, head_from_trunk)
}

/// Per part of the model, per vertex: the zone a viewer sees it as
/// ([`crate::measure::Label`]), for the fit's targets and the
/// measurements. The head is every vertex skinned to the head joint (from
/// the raw skinning, not the fit's own split: a clone's collar and a B1's
/// snout are head to whoever looks at them), or for a model with none the
/// head [`model_parts`] takes from the chest (the B2's dome); the rest take
/// their [`model_parts`] zone, and gear is [`crate::measure::GEAR`].
pub fn zone_labels(skeleton: &Skeleton, model: &SkinnedModel) -> Vec<Vec<crate::measure::Label>> {
    use crate::measure::{GEAR, HEAD, label_of};
    let (parts, from_trunk) = model_parts(skeleton, model);
    let head_joint = skeleton.find("bone_head").filter(|_| !from_trunk);
    model
        .parts
        .iter()
        .zip(parts)
        .map(|(p, labels)| {
            labels
                .into_iter()
                .enumerate()
                .map(|(i, l)| {
                    if head_joint.is_some() && crate::mesh::dominant(p, i) == head_joint {
                        return HEAD;
                    }
                    l.map_or(GEAR, |part| label_of(SOLDIER_PARTS[part].zone))
                })
                .collect()
        })
        .collect()
}

/// Per part of the model, per vertex: whether it is the visible head
/// ([`zone_labels`]).
pub fn head_vertex_mask(skeleton: &Skeleton, model: &SkinnedModel) -> Vec<Vec<bool>> {
    zone_labels(skeleton, model)
        .into_iter()
        .map(|l| l.into_iter().map(|z| z == crate::measure::HEAD).collect())
        .collect()
}

/// The head's capsule along its long axis: the smallest of the capsules
/// along its vertices' main direction and along the body's three axes
/// (`forward` in the points' frame; a B1's head is a long snout, a B2's a
/// flat dome).
fn head_fit(points: &[Vec3], forward: Vec3) -> (Vec3, Vec3, f32) {
    let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], forward];
    std::iter::once(fit_capsule(points, FIT_COVERAGE))
        .chain(axes.iter().map(|&d| fit_capsule_along(points, d, FIT_COVERAGE)))
        .min_by(|x, y| capsule_volume(x.0, x.1, x.2).total_cmp(&capsule_volume(y.0, y.1, y.2)))
        .unwrap_or_else(|| fit_capsule(points, FIT_COVERAGE))
}

/// The poses [`HitboxRig::fit_model`] scales over: standing idle, aiming,
/// running at 6 m/s (twice in the cycle) and, with `crouch`, crouched
/// aiming. Each is the animator's pose after settling.
pub fn fit_poses(rig: &crate::animator::ThirdPersonRig, crouch: bool) -> Vec<(&'static str, Vec<Xform>)> {
    use crate::animator::{Animator, AnimatorConfig, SoldierMotion};
    let run = SoldierMotion { velocity: [0.0, 0.0, 6.0], aiming: true, ..Default::default() };
    let mut cases = vec![
        ("idle", SoldierMotion::default(), 60),
        ("aim", SoldierMotion { aiming: true, ..Default::default() }, 60),
        ("run", run, 45),
        ("run_b", run, 52),
    ];
    if crouch {
        cases.push(("crouch", SoldierMotion { crouch: true, aiming: true, ..Default::default() }, 60));
    }
    cases
        .into_iter()
        .map(|(name, motion, steps)| {
            let mut a = Animator::new(AnimatorConfig::default());
            for _ in 0..steps {
                a.update(rig, 1.0 / 30.0, &motion);
            }
            (name, a.model_pose().to_vec())
        })
        .collect()
}

/// 2D distance from `p` to the segment `a`-`b`.
fn distance_2d(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let l2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if l2 > 1e-12 { (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let d = [p[0] - a[0] - ab[0] * t, p[1] - a[1] - ab[1] * t];
    (d[0] * d[0] + d[1] * d[1]).sqrt()
}

/// The largest factor [`HitboxRig::fit_model`] tries on a radius.
const FIT_FACTOR_MAX: f32 = 2.5;

/// One part seen from one view in one pose. For every cell its capsules
/// could reach at [`FIT_FACTOR_MAX`], and for every cell of the part's own
/// triangles (whatever is in front of them), the smallest distance to a
/// capsule's projected segment over that capsule's radius, sorted: the
/// capsules scaled by `f` cover the cells whose value is at most `f`.
struct PartView {
    own: Vec<f32>,
    reach: Vec<f32>,
}

impl PartView {
    fn new(capsules: &[&WorldCapsule], own: &std::collections::HashSet<(i32, i32)>, view: View) -> PartView {
        let proj: Vec<([f32; 2], [f32; 2], f32)> =
            capsules.iter().map(|c| (view.project(c.a), view.project(c.b), c.radius.max(1e-4))).collect();
        let m = |i: i32, j: i32| {
            let p = [(i as f32 + 0.5) * FIT_CELL, (j as f32 + 0.5) * FIT_CELL];
            proj.iter().map(|&(a, b, r)| distance_2d(p, a, b) / r).fold(f32::INFINITY, f32::min)
        };
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for &(a, b, r) in &proj {
            for p in [a, b] {
                for k in 0..2 {
                    lo[k] = lo[k].min(p[k] - FIT_FACTOR_MAX * r);
                    hi[k] = hi[k].max(p[k] + FIT_FACTOR_MAX * r);
                }
            }
        }
        let mut reach = Vec::new();
        for i in (lo[0] / FIT_CELL).floor() as i32..=(hi[0] / FIT_CELL).ceil() as i32 {
            for j in (lo[1] / FIT_CELL).floor() as i32..=(hi[1] / FIT_CELL).ceil() as i32 {
                let x = m(i, j);
                if x <= FIT_FACTOR_MAX {
                    reach.push(x);
                }
            }
        }
        reach.sort_by(f32::total_cmp);
        let mut own: Vec<f32> = own.iter().map(|&(i, j)| m(i, j)).collect();
        own.sort_by(f32::total_cmp);
        PartView { own, reach }
    }

    /// The capsules' area over the part's own, with radii scaled by `f`.
    fn area(&self, f: f32) -> f32 {
        self.reach.partition_point(|&m| m <= f) as f32 / self.own.len().max(1) as f32
    }

    /// The share of the part's own cells the capsules cover, scaled by `f`.
    fn cover(&self, f: f32) -> f32 {
        self.own.partition_point(|&m| m <= f) as f32 / self.own.len().max(1) as f32
    }
}

/// The cells each label's triangles cover, whatever is in front of them.
fn cover_by_label(
    tris: &[([Vec3; 3], u8)],
    view: View,
) -> std::collections::HashMap<u8, std::collections::HashSet<(i32, i32)>> {
    let mut out: std::collections::HashMap<u8, std::collections::HashSet<(i32, i32)>> = Default::default();
    for (t, label) in tris {
        let p = t.map(|v| view.project(v));
        let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
        if area.abs() < 1e-9 {
            continue;
        }
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for q in &p {
            for k in 0..2 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        let set = out.entry(*label).or_default();
        for i in (lo[0] / FIT_CELL).floor() as i32 - 1..=(hi[0] / FIT_CELL).ceil() as i32 {
            for j in (lo[1] / FIT_CELL).floor() as i32 - 1..=(hi[1] / FIT_CELL).ceil() as i32 {
                let (x, y) = ((i as f32 + 0.5) * FIT_CELL, (j as f32 + 0.5) * FIT_CELL);
                let e = |a: [f32; 2], b: [f32; 2]| (b[0] - a[0]) * (y - a[1]) - (x - a[0]) * (b[1] - a[1]);
                let (e0, e1, e2) = (e(p[1], p[2]), e(p[2], p[0]), e(p[0], p[1]));
                if (e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0) || (e0 <= 0.0 && e1 <= 0.0 && e2 <= 0.0) {
                    set.insert((i, j));
                }
            }
        }
    }
    out
}

impl HitboxRig {
    /// Fit hitboxes to the class's own visible model ([`HitboxRule::Model`],
    /// the Clone Wars era; `docs/design/clone-wars.md` 5.3).
    ///
    /// Each part's vertices ([`model_parts`]) get a capsule as in
    /// [`HitboxRig::fit`] (limbs along their vertices' main direction),
    /// without the equal-hitbox clamps (no standard head sphere). A trunk
    /// part stands upright or lies across the body, whichever capsule is
    /// smaller (a B2's chest is wider than it is deep); the head lies along its long axis (the smallest capsule along
    /// its vertices' main direction or a body axis). A part with no
    /// vertices gets no capsule (nothing visible to hit), and a capsule
    /// moves with the joint its vertices are skinned to; a long head is two
    /// capsules ([`HEAD_SPLIT_ASPECT`]).
    ///
    /// Then each part's capsules are sized to that part alone, over the
    /// poses of [`fit_poses`] (crouched with `crouch`), front and side: the
    /// part's own area is the cells of its triangles, whatever is in front
    /// of them, and its radius scale is the least that covers
    /// [`PART_COVER`] of that area ([`HEAD_COVER`] for the head), but no
    /// more than makes the capsules [`PART_AREA_MAX`] ([`HEAD_AREA_MAX`])
    /// times as large. So an arm's hitbox is the arm, a B1's thin calf a
    /// thin capsule and a clone's hips no wider than its hips. The trunk is
    /// held below the head and the shoulders (its ends lowered, its radius
    /// kept) and at [`TRUNK_MAX_RADIUS`] unless its vertices need more, and
    /// takes whichever orientation, upright or across, covers more of it
    /// once held. The report measures what the viewer gets: each zone's
    /// hitboxes against the body seen as that zone ([`zone_labels`]).
    pub fn fit_model(
        rig: &crate::animator::ThirdPersonRig,
        model: &SkinnedModel,
        multipliers: &ZoneMultipliers,
        crouch: bool,
    ) -> (HitboxRig, FitReport) {
        use crate::measure::{PoseSilhouette, posed_triangles_labelled};
        let skeleton = &rig.skeleton;
        let (labels, head_from_trunk) = model_parts(skeleton, model);
        let forward = body_forward(skeleton);
        let across = normalize_or(cross([0.0, 1.0, 0.0], forward), [1.0, 0.0, 0.0]);
        let mut capsules = Vec::new();
        // The SOLDIER_PARTS index of each capsule.
        let mut owner: Vec<usize> = Vec::new();
        let (mut skipped, mut lateral) = (Vec::new(), Vec::new());
        let mut split_head = false;
        // A trunk capsule's other orientation, by capsule index.
        let mut alt_of: Vec<(usize, (Vec3, Vec3, f32))> = Vec::new();
        // The lowest head vertex (bind pose).
        let head_part = SOLDIER_PARTS.iter().position(|p| p.zone == Zone::Head);
        let head_bottom = model
            .parts
            .iter()
            .zip(&labels)
            .flat_map(|(p, l)| p.mesh.positions.iter().zip(l).filter(|(_, l)| l.is_some() && **l == head_part))
            .map(|(q, _)| q[1])
            .reduce(f32::min);
        for (p, spec) in SOLDIER_PARTS.iter().enumerate() {
            let Some(primary) = skeleton.find(spec.joints[0]) else { continue };
            let mut labelled: Vec<(usize, Vec3)> = Vec::new();
            for (k, part) in model.parts.iter().enumerate() {
                for (i, l) in labels[k].iter().enumerate() {
                    if *l == Some(p) {
                        labelled.push((crate::mesh::dominant(part, i).unwrap_or(primary), part.mesh.positions[i]));
                    }
                }
            }
            if labelled.len() < MIN_PART_VERTICES {
                skipped.push(spec.name);
                continue;
            }
            // The capsule moves with the part's joint, or, when none of its
            // vertices are skinned to that joint (the B2's head is skinned
            // to its ribcage), with the joint most of them are.
            let primary = if labelled.iter().any(|l| l.0 == primary) {
                primary
            } else {
                let mut counts: Vec<(usize, usize)> = Vec::new();
                for l in &labelled {
                    match counts.iter_mut().find(|c| c.0 == l.0) {
                        Some(c) => c.1 += 1,
                        None => counts.push((l.0, 1)),
                    }
                }
                counts.iter().max_by_key(|c| (c.1, std::cmp::Reverse(c.0))).map_or(primary, |c| c.0)
            };
            let to_local = skeleton.joints[primary].bind_model.inverse();
            let points: Vec<Vec3> = labelled.iter().map(|&(_, q)| to_local.apply(q)).collect();
            let (a, b, r) = if spec.trunk {
                let upright = fit_capsule_along(&points, to_local.rotate([0.0, 1.0, 0.0]), FIT_COVERAGE);
                let across = fit_capsule_along(&points, to_local.rotate(across), FIT_COVERAGE);
                if capsule_volume(across.0, across.1, across.2) < capsule_volume(upright.0, upright.1, upright.2) {
                    lateral.push(spec.name);
                    alt_of.push((capsules.len(), upright));
                    across
                } else {
                    alt_of.push((capsules.len(), across));
                    upright
                }
            } else if spec.zone == Zone::Head {
                head_fit(&points, to_local.rotate(forward))
            } else {
                fit_capsule(&points, FIT_COVERAGE)
            };
            // A head much longer than it is thick (the B1's: a skull and a
            // snout) is two capsules, one per half along its length.
            let mut pieces: Vec<Vec<usize>> = vec![(0..points.len()).collect()];
            // A head taken from the chest (the B2's dome: wide, deep and
            // flat) is two capsules lying across the body, its front and
            // its back half: one round capsule stood above the dome's sides,
            // where the chest and the shoulders hid it side-on.
            let flat_head = head_from_trunk && spec.zone == Zone::Head;
            if flat_head {
                let axis = to_local.rotate(forward);
                let along: Vec<f32> = points.iter().map(|&q| dot(q, axis)).collect();
                let mid = percentile(along.clone(), 0.5);
                let (back, front): (Vec<usize>, Vec<usize>) = (0..points.len()).partition(|&i| along[i] <= mid);
                if back.len() >= MIN_PART_VERTICES && front.len() >= MIN_PART_VERTICES {
                    pieces = vec![front, back];
                    split_head = true;
                }
            } else if spec.zone == Zone::Head && length(sub(b, a)) + 2.0 * r > HEAD_SPLIT_ASPECT * 2.0 * r {
                let axis = normalize_or(sub(b, a), [0.0, 1.0, 0.0]);
                let along: Vec<f32> = points.iter().map(|&q| dot(q, axis)).collect();
                let mid = percentile(along.clone(), 0.5);
                let (near, far): (Vec<usize>, Vec<usize>) = (0..points.len()).partition(|&i| along[i] <= mid);
                if near.len() >= MIN_PART_VERTICES && far.len() >= MIN_PART_VERTICES {
                    pieces = vec![near, far];
                    split_head = true;
                }
            }
            for (k, piece) in pieces.iter().enumerate() {
                let pts: Vec<Vec3> = piece.iter().map(|&i| points[i]).collect();
                let (a, b, mut r) = if flat_head {
                    fit_capsule_along(&pts, to_local.rotate(across), FIT_COVERAGE)
                } else if pieces.len() == 1 {
                    (a, b, r)
                } else {
                    head_fit(&pts, to_local.rotate(forward))
                };
                let mut joints: Vec<usize> = piece.iter().map(|&i| labelled[i].0).collect();
                joints.sort_unstable();
                joints.dedup();
                for &j in &joints {
                    let d: Vec<f32> = piece
                        .iter()
                        .filter(|&&i| labelled[i].0 == j)
                        .map(|&i| distance_to_segment(points[i], a, b))
                        .collect();
                    r = r.max(percentile(d, JOINT_COVERAGE));
                }
                capsules.push(Capsule {
                    name: if k == 0 { spec.name.to_owned() } else { format!("{}{}", spec.name, k + 1) },
                    joint: primary,
                    a,
                    b,
                    radius: r,
                    zone: spec.zone,
                    damage_multiplier: multipliers.of(spec.zone),
                    fitted_to: joints,
                    coverage: coverage(&pts, a, b, r),
                });
                owner.push(p);
            }
            // The top of the back plate behind a dome taken from the chest:
            // a torso capsule of its own, which the caps below leave alone.
            if head_from_trunk
                && spec.name == "chest"
                && let Some(bottom) = head_bottom
            {
                let at = skeleton.joints[primary].bind_model.translation;
                let top: Vec<Vec3> = labelled
                    .iter()
                    .zip(&points)
                    .filter(|((_, q), _)| q[1] > bottom - BACK_TOP_DROP && dot(sub(*q, at), forward) < -HEAD_BACK_DEPTH)
                    .map(|(_, &local)| local)
                    .collect();
                if top.len() >= MIN_PART_VERTICES {
                    let (a, b, r) = fit_capsule_along(&top, to_local.rotate(across), FIT_COVERAGE);
                    capsules.push(Capsule {
                        name: BACK_TOP.to_owned(),
                        joint: primary,
                        a,
                        b,
                        radius: r,
                        zone: spec.zone,
                        damage_multiplier: multipliers.of(spec.zone),
                        fitted_to: vec![primary],
                        coverage: coverage(&top, a, b, r),
                    });
                    owner.push(p);
                }
            }
        }
        let fitted = HitboxRig { capsules };

        // The chest stops where the head starts, and at most
        // CHEST_TOP_MARGIN above the shoulders: a trunk capsule's top (bind
        // pose) stays below both, its ends lowered as far as that takes,
        // whatever its radius. A trunk capsule grows no thicker than
        // TRUNK_MAX_RADIUS unless its vertices need it, so the hips do not
        // swallow the hands.
        //
        // A head made from the chest (the B2's dome) holds the chest under
        // it too (CW1b; before, only the shoulders held it there): the
        // chest's top otherwise reached over the dome's
        // lower half and, wider than the dome, hid it side-on. The back
        // plate's top keeps its own capsule (`back_top`, not held), so the
        // head zone does not show on the back; the upper arms are held under
        // the dome as well and their shoulder ends moved in by
        // SHOULDER_INSET radii, so the shoulder capsules do not hide it.
        let top_cap = [shoulder_top(skeleton, model).map(|t| t + CHEST_TOP_MARGIN), head_bottom]
            .into_iter()
            .flatten()
            .reduce(f32::min);
        // A capsule of part `p` scaled by `f`, held under the caps; and
        // whether a cap held it.
        // Holds a capsule's ends (bind pose) at most `cap` minus its radius
        // high; true when it moved one.
        let hold = |c: &mut Capsule, cap: f32| -> bool {
            let bind = skeleton.joints[c.joint].bind_model;
            let to_local = bind.inverse();
            let room = cap - c.radius;
            let mut held = false;
            for end in [&mut c.a, &mut c.b] {
                let mut q = bind.apply(*end);
                if q[1] > room {
                    q[1] = room;
                    *end = to_local.apply(q);
                    held = true;
                }
            }
            held
        };
        let place = |c: &Capsule, p: usize, f: f32| -> (Capsule, bool) {
            let mut c = c.clone();
            if c.name == BACK_TOP {
                c.radius *= f.min(1.0);
                return (c, false);
            }
            if !SOLDIER_PARTS[p].trunk {
                c.radius *= f;
                if head_from_trunk
                    && SOLDIER_PARTS[p].name.ends_with("upperarm")
                    && let Some(bottom) = head_bottom
                {
                    // The shoulder end is the one nearer the joint.
                    let near_a = length(c.a) <= length(c.b);
                    let (near, far) = if near_a { (c.a, c.b) } else { (c.b, c.a) };
                    let along = sub(far, near);
                    let step = (SHOULDER_INSET * c.radius).min(length(along));
                    let moved = add(near, scale(normalize_or(along, [0.0; 3]), step));
                    if near_a {
                        c.a = moved;
                    } else {
                        c.b = moved;
                    }
                    hold(&mut c, bottom);
                }
                return (c, false);
            }
            let thick = (TRUNK_MAX_RADIUS / c.radius).max(1.0);
            c.radius *= f.min(thick);
            let mut held = f > thick;
            if let Some(cap) = top_cap {
                held |= hold(&mut c, cap);
            }
            (c, held)
        };
        // The other orientation of each trunk capsule: under the caps the
        // smaller capsule can cover less than the other.
        let mut other = fitted.clone();
        for &(k, (a, b, r)) in &alt_of {
            other.capsules[k].a = a;
            other.capsules[k].b = b;
            other.capsules[k].radius = r;
        }

        // Each part's own area in every pose, front and side: the cells of
        // its triangles, whatever is in front of them.
        let part_labels: Vec<Vec<u8>> =
            labels.iter().map(|l| l.iter().map(|p| p.map_or(0, |p| p as u8 + 1)).collect()).collect();
        let mut parts: Vec<usize> = owner.clone();
        parts.dedup();
        let poses = fit_poses(rig, crouch);
        type Own = std::collections::HashMap<u8, std::collections::HashSet<(i32, i32)>>;
        let mut own: Vec<(usize, View, Own)> = Vec::new();
        for (i, (_, pose)) in poses.iter().enumerate() {
            let tris = posed_triangles_labelled(skeleton, model, pose, &part_labels);
            for view in [View::Front, View::Side] {
                own.push((i, view, cover_by_label(&tris, view)));
            }
        }
        // The views of part `p`'s capsules in `rig` against its own area.
        let part_views = |rig: &HitboxRig, p: usize| -> Vec<PartView> {
            let posed: Vec<PosedHitboxes> = poses.iter().map(|(_, pose)| rig.pose(pose, &Xform::default())).collect();
            own.iter()
                .filter_map(|(i, view, cells)| {
                    let cells = cells.get(&(p as u8 + 1))?;
                    let mine: Vec<&WorldCapsule> =
                        posed[*i].capsules.iter().zip(&owner).filter(|(_, o)| **o == p).map(|(c, _)| c).collect();
                    Some(PartView::new(&mine, cells, *view))
                })
                .collect()
        };
        let mean = |v: &[PartView], g: &dyn Fn(&PartView) -> f32| v.iter().map(g).sum::<f32>() / v.len().max(1) as f32;
        let solve = |f: &dyn Fn(f32) -> f32, target: f32| {
            let (mut lo, mut hi) = (0.25f32, FIT_FACTOR_MAX);
            for _ in 0..20 {
                let mid = 0.5 * (lo + hi);
                if f(mid) < target {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            0.5 * (lo + hi)
        };
        // Each part's factor: the least that covers PART_COVER (the head
        // HEAD_COVER) of its own area, on average over the views, but no
        // more than makes its capsules PART_AREA_MAX (HEAD_AREA_MAX) times
        // its own area; then the caps. A trunk part takes the orientation
        // that covers more of it once capped.
        let mut out = fitted.clone();
        let mut scales: Vec<(&'static str, f32)> = Vec::new();
        let mut capped: Vec<&'static str> = Vec::new();
        for &p in &parts {
            let (cover, area) = if SOLDIER_PARTS[p].zone == Zone::Head {
                (HEAD_COVER, if head_from_trunk { TRUNK_HEAD_AREA_MAX } else { HEAD_AREA_MAX })
            } else {
                (PART_COVER, PART_AREA_MAX)
            };
            let mine = |rig: &HitboxRig| -> Vec<usize> { (0..rig.capsules.len()).filter(|&k| owner[k] == p).collect() };
            // (orientation, scale, placed capsules, held, cover reached, area)
            let mut best: Option<(usize, f32, Vec<Capsule>, bool, f32, f32)> = None;
            let candidates: &[&HitboxRig] = if SOLDIER_PARTS[p].trunk { &[&fitted, &other] } else { &[&fitted] };
            for (c, rig) in candidates.iter().enumerate() {
                let v = part_views(rig, p);
                if v.is_empty() {
                    continue;
                }
                let to_cover = solve(&|f| mean(&v, &|x| x.cover(f)), cover);
                let to_area = solve(&|f| mean(&v, &|x| x.area(f)), area);
                let s = to_cover.min(to_area);
                let mut held = false;
                let mut trial = (*rig).clone();
                let placed: Vec<Capsule> = mine(rig)
                    .into_iter()
                    .map(|k| {
                        let (c, h) = place(&rig.capsules[k], p, s);
                        held |= h;
                        trial.capsules[k] = c.clone();
                        c
                    })
                    .collect();
                let (got, spread) = if held {
                    let w = part_views(&trial, p);
                    (mean(&w, &|x| x.cover(1.0)), mean(&w, &|x| x.area(1.0)))
                } else {
                    (mean(&v, &|x| x.cover(s)), mean(&v, &|x| x.area(s)))
                };
                let better = match &best {
                    None => true,
                    Some(b) => got > b.4 + 0.005 || ((got - b.4).abs() <= 0.005 && spread < b.5),
                };
                if better {
                    best = Some((c, s, placed, held, got, spread));
                }
            }
            let Some((c, s, placed, held, _, _)) = best else { continue };
            for (k, cap) in mine(&fitted).into_iter().zip(placed) {
                out.capsules[k] = cap;
            }
            scales.push((SOLDIER_PARTS[p].name, s));
            if held {
                capped.push(SOLDIER_PARTS[p].name);
            }
            if c == 1 {
                match lateral.iter().position(|n| *n == SOLDIER_PARTS[p].name) {
                    Some(i) => {
                        lateral.remove(i);
                    }
                    None => lateral.push(SOLDIER_PARTS[p].name),
                }
            }
        }

        // What the viewer gets, front and side over the poses: the zone a
        // ray meets first against the zone the viewer sees.
        let seen = zone_labels(skeleton, model);
        let mut sum = [0.0f32; 6];
        let mut n = [0.0f32; 6];
        for (_, pose) in &poses {
            let tris = posed_triangles_labelled(skeleton, model, pose, &seen);
            let s = PoseSilhouette::new(&tris, &[View::Front, View::Side], FIT_CELL);
            for (v, x) in s.measure(&out.pose(pose, &Xform::default())) {
                let mut add = |k: usize, num: f32, den: f32| {
                    if den > 0.0 {
                        sum[k] += num / den;
                        n[k] += 1.0;
                    }
                };
                add(usize::from(v != View::Front), x.hitboxes(), x.mesh);
                add(2, x.torso, x.visible_torso);
                add(3, x.limb, x.visible_limb);
                add(4, x.head, x.visible_head);
                add(5, x.head_rays_on_head * x.visible_head, x.visible_head);
            }
        }
        let m: [f32; 6] = std::array::from_fn(|k| if n[k] > 0.0 { sum[k] / n[k] } else { f32::NAN });
        let report = FitReport {
            scales,
            front_ratio: m[0],
            side_ratio: m[1],
            torso_ratio: m[2],
            limb_ratio: m[3],
            head_ratio: m[4],
            head_cover: m[5],
            poses: poses.iter().map(|p| p.0).collect(),
            skipped,
            lateral,
            capped,
            head_from_trunk,
            split_head,
        };
        (out, report)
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

    /// A standing skeleton facing +Z (heels behind toes) with the joints
    /// the soldier parts need; every joint unrotated.
    fn skeleton() -> Skeleton {
        use crate::math::QUAT_IDENTITY;
        let joints = [
            ("bone_root", None, [0.0, 1.0, 0.0]),
            ("bone_pelvis", Some(0), [0.0, 1.0, 0.0]),
            ("bone_ribcage", Some(1), [0.0, 1.45, 0.0]),
            ("bone_neck", Some(2), [0.0, 1.7, 0.0]),
            ("bone_head", Some(3), [0.0, 1.82, 0.0]),
            ("bone_l_foot", Some(0), [0.2, 0.1, -0.08]),
            ("bone_l_toe", Some(5), [0.2, 0.03, 0.05]),
            ("bone_r_foot", Some(0), [-0.2, 0.1, -0.08]),
            ("bone_r_toe", Some(7), [-0.2, 0.03, 0.05]),
        ];
        Skeleton {
            name: "test".into(),
            joints: joints
                .iter()
                .map(|&(name, parent, at)| {
                    let parent_at: Vec3 = parent.map_or([0.0; 3], |p: usize| joints[p].2);
                    crate::skeleton::Joint {
                        name: name.into(),
                        hash: swbf_assets::anim::zero_crc(name),
                        parent,
                        bind: Xform::new(QUAT_IDENTITY, sub(at, parent_at)),
                        bind_model: Xform::new(QUAT_IDENTITY, at),
                        inverse_bind: Xform::new(QUAT_IDENTITY, scale(at, -1.0)).to_mat4(),
                    }
                })
                .collect(),
        }
    }

    /// A model skinning `points` (joint name, position) hard to their joints.
    fn model(sk: &Skeleton, points: &[(&str, Vec3)]) -> SkinnedModel {
        let mut part = crate::mesh::SkinnedPart::default();
        for &(joint, p) in points {
            part.mesh.positions.push(p);
            part.joints.push([sk.find(joint).unwrap() as u16, 0, 0, 0]);
            part.weights.push([1.0, 0.0, 0.0, 0.0]);
        }
        SkinnedModel { name: "test".into(), parts: vec![part], ..Default::default() }
    }

    /// Points on a sphere (a head or helmet) or on the surface of an
    /// upright box (a torso, a pack), deterministic.
    fn ball(centre: Vec3, r: f32, n: usize) -> Vec<Vec3> {
        (0..n)
            .map(|i| {
                let y = 1.0 - 2.0 * (i as f32 + 0.5) / n as f32;
                let a = i as f32 * 2.399_963;
                let s = (1.0 - y * y).sqrt();
                add(centre, scale([s * a.cos(), y, s * a.sin()], r))
            })
            .collect()
    }

    fn slab(lo: Vec3, hi: Vec3, n: usize) -> Vec<Vec3> {
        let mut out = Vec::new();
        for i in 0..n {
            for j in 0..n {
                let (u, v) = ((i as f32 + 0.5) / n as f32, (j as f32 + 0.5) / n as f32);
                let at = |a: f32, b: f32, t: f32| a + (b - a) * t;
                // Front and back faces, and the two sides.
                out.push([at(lo[0], hi[0], u), at(lo[1], hi[1], v), lo[2]]);
                out.push([at(lo[0], hi[0], u), at(lo[1], hi[1], v), hi[2]]);
                out.push([lo[0], at(lo[1], hi[1], v), at(lo[2], hi[2], u)]);
                out.push([hi[0], at(lo[1], hi[1], v), at(lo[2], hi[2], u)]);
            }
        }
        out
    }

    /// A soldier with a chest, a head of `head` radius and, maybe, a pack.
    fn soldier(head: f32, pack: bool) -> HitboxRig {
        let sk = skeleton();
        let mut points: Vec<(&str, Vec3)> = Vec::new();
        points.extend(slab([-0.2, 1.4, -0.15], [0.2, 1.7, 0.13], 8).into_iter().map(|p| ("bone_ribcage", p)));
        if pack {
            points.extend(slab([-0.17, 1.35, -0.36], [0.17, 1.75, -0.2], 8).into_iter().map(|p| ("bone_ribcage", p)));
        }
        points.extend(ball([0.0, 1.9, 0.0], head, 200).into_iter().map(|p| ("bone_head", p)));
        HitboxRig::fit(&sk, &model(&sk, &points), &ZoneMultipliers::default())
    }

    #[test]
    fn the_body_faces_from_heel_to_toe() {
        let f = body_forward(&skeleton());
        assert!(close(f[2], 1.0) && close(f[1], 0.0), "{f:?}");
        assert_eq!(body_forward(&Skeleton::default()), [0.0, 0.0, 1.0]);
    }

    #[test]
    fn a_pack_on_the_back_is_not_chest() {
        let bare = soldier(0.15, false);
        let packed = soldier(0.15, true);
        let (a, b) = (bare.find("chest").unwrap(), packed.find("chest").unwrap());
        // The pack (20 to 36 cm behind the ribcage joint) changes nothing.
        assert!((a.radius - b.radius).abs() < 1e-4, "{} vs {}", a.radius, b.radius);
        assert!(length(sub(a.a, b.a)) < 1e-4 && length(sub(a.b, b.b)) < 1e-4);
        // Fitted with the pack, the chest would sit 9 cm further back and grow.
        let sk = skeleton();
        let all: Vec<Vec3> = slab([-0.2, 1.4, -0.15], [0.2, 1.7, 0.13], 8)
            .into_iter()
            .chain(slab([-0.17, 1.35, -0.36], [0.17, 1.75, -0.2], 8))
            .map(|p| sub(p, [0.0, 1.45, 0.0]))
            .collect();
        let (_, _, r) = fit_capsule_along(&all, [0.0, 1.0, 0.0], FIT_COVERAGE);
        assert!(r > a.radius + 0.05, "{r} vs {}", a.radius);
        assert!(sk.find("bone_ribcage").is_some());
        // Upright along the body.
        let axis = sub(a.b, a.a);
        assert!(axis[0].abs() < 1e-4 && axis[2].abs() < 1e-4, "{axis:?}");
        assert!(is_back_gear([0.0, 1.5, -0.3], [0.0, 1.45, 0.0], [0.0, 0.0, 1.0]));
        assert!(!is_back_gear([0.0, 1.5, -0.17], [0.0, 1.45, 0.0], [0.0, 0.0, 1.0]));
    }

    #[test]
    fn every_head_is_the_same_sphere() {
        let helmet = soldier(0.21, false);
        let bare = soldier(0.13, true);
        for rig in [&helmet, &bare] {
            let h = rig.find("head").unwrap();
            assert_eq!(h.radius, HEAD_RADIUS);
            assert_eq!(h.a, h.b, "a sphere");
            // At the fitted head's centre (the joint is 8 cm below it; a
            // helmet's rim below the split counts as neck).
            let world = add(h.a, [0.0, 1.82, 0.0]);
            assert!(length(sub(world, [0.0, 1.9, 0.0])) < 0.03, "{world:?}");
        }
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
