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
use crate::measure::{Cells, View};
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

/// Hitboxes over the visible model that [`HitboxRig::fit_model`] aims
/// for, from the front and from the side, on average over its poses: a
/// small inflation, the same for every class (`docs/design/clone-wars.md`
/// 5.1 and 5.3; the gate is 1.15 to 1.35 in every pose and view).
pub const BODY_TARGET: f32 = 1.25;

/// The head zone over the visible head that [`HitboxRig::fit_model`]
/// aims for, front and side, on average over its poses (gate: 0.8 to 1.2
/// in every pose and view, and 90% of the visible head's rays on the head
/// zone).
pub const HEAD_TARGET: f32 = 1.0;

/// The torso and limb scales of [`HitboxRig::fit_model`] differ by at most
/// this factor each way from their common scale.
pub const BALANCE_MAX: f32 = 1.6;

/// Trunk vertices more than this above the top of the shoulders are gear
/// (the B1's antenna and pack top reach 2.04 m over shoulders at 1.66 m),
/// not chest, metres. The clone's chest ends 1 cm below its shoulders.
pub const CHEST_TOP_MARGIN: f32 = 0.06;

/// Cell size of the silhouettes [`HitboxRig::fit_model`] scales on, metres.
pub const FIT_CELL: f32 = 0.02;

/// What [`HitboxRig::fit_model`] chose and measured.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FitReport {
    /// The scales on the vertex-fitted radii: torso, limbs and head.
    pub torso_scale: f32,
    pub limb_scale: f32,
    pub head_scale: f32,
    /// Hitboxes / visible mesh from the front and from the side, the head
    /// zone / visible head, and the share of visible-head cells on the
    /// head zone (front and side), each the mean over
    /// [`FitReport::poses`] at [`FIT_CELL`].
    pub front_ratio: f32,
    pub side_ratio: f32,
    pub head_ratio: f32,
    pub head_cover: f32,
    pub poses: Vec<&'static str>,
    /// The parts left out: no vertices to fit (the B2's neck).
    pub skipped: Vec<&'static str>,
    /// The trunk parts whose capsule lies across the body (shoulder to
    /// shoulder) rather than upright: the smaller of the two.
    pub lateral: Vec<&'static str>,
    /// The trunk parts whose radius the chest-top cap holds below the
    /// torso scale.
    pub capped: Vec<&'static str>,
    /// Where the visible head's vertices came from: `bone_head`, or the
    /// chest above the shoulders for a model with none (the B2).
    pub head_from_trunk: bool,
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
/// 2. head vertices more than [`HEAD_NECK_SPLIT`] below the head joint are
///    neck (as in [`HitboxRig::fit`]);
/// 3. a model with no head vertices (the B2's head is skinned to its
///    ribcage) takes as its head the chest vertices above its shoulders;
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
    let head_at = skeleton.find("bone_head").map(|h| skeleton.joints[h].bind_model.translation);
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
    let head_from_trunk = head_count < 8 && shoulders.is_some();
    let forward = body_forward(skeleton);
    for (k, labels) in parts.iter_mut().enumerate() {
        for (i, label) in labels.iter_mut().enumerate() {
            let Some(part) = *label else { continue };
            let pos = model.parts[k].mesh.positions[i];
            if let Some(top) = shoulders {
                if head_from_trunk && Some(part) == chest && pos[1] > top {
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

/// Per part of the model, per vertex: whether it is the visible head
/// under [`HitboxRule::Model`] (see [`model_parts`]).
pub fn head_vertex_mask(skeleton: &Skeleton, model: &SkinnedModel) -> Vec<Vec<bool>> {
    let head = SOLDIER_PARTS.iter().position(|p| p.zone == Zone::Head);
    model_parts(skeleton, model)
        .0
        .into_iter()
        .map(|l| l.into_iter().map(|p| p.is_some() && p == head).collect())
        .collect()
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

/// One cell of a fit silhouette: per capsule, the distance from the cell
/// centre to the capsule's projected segment over its radius (the cell is
/// inside the capsule scaled by `f` when this is at most `f`), and whether
/// it is visible head.
struct FitCell {
    m: Vec<f32>,
    head: bool,
    ray: (Vec3, Vec3),
}

/// The cells of one pose seen from one view, with the posed (unscaled)
/// capsules.
struct FitView {
    front: bool,
    cells: Vec<FitCell>,
    mesh: usize,
    head: usize,
    capsules: Vec<WorldCapsule>,
}

fn zone_index(z: Zone) -> usize {
    match z {
        Zone::Head => 0,
        Zone::Torso => 1,
        Zone::Limb => 2,
    }
}

/// 2D distance from `p` to the segment `a`-`b`.
fn distance_2d(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let l2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if l2 > 1e-12 { (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let d = [p[0] - a[0] - ab[0] * t, p[1] - a[1] - ab[1] * t];
    (d[0] * d[0] + d[1] * d[1]).sqrt()
}

impl FitView {
    fn new(posed: &PosedHitboxes, silhouette: (&Cells, &Cells), view: View) -> FitView {
        let (mesh, head) = silhouette;
        let proj: Vec<([f32; 2], [f32; 2], f32, usize)> = posed
            .capsules
            .iter()
            .map(|c| (view.project(c.a), view.project(c.b), c.radius.max(1e-4), zone_index(c.zone)))
            .collect();
        // Every cell a capsule could reach scaled up to 2.5 times, and the mesh.
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for &(a, b, r, _) in &proj {
            for p in [a, b] {
                for k in 0..2 {
                    lo[k] = lo[k].min(p[k] - 2.5 * r);
                    hi[k] = hi[k].max(p[k] + 2.5 * r);
                }
            }
        }
        for &(i, j) in mesh {
            let p = [(i as f32 + 0.5) * FIT_CELL, (j as f32 + 0.5) * FIT_CELL];
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let mut cells = Vec::new();
        for i in (lo[0] / FIT_CELL).floor() as i32..=(hi[0] / FIT_CELL).ceil() as i32 {
            for j in (lo[1] / FIT_CELL).floor() as i32..=(hi[1] / FIT_CELL).ceil() as i32 {
                let p = [(i as f32 + 0.5) * FIT_CELL, (j as f32 + 0.5) * FIT_CELL];
                let m: Vec<f32> = proj.iter().map(|&(a, b, r, _)| distance_2d(p, a, b) / r).collect();
                let (in_mesh, in_head) = (mesh.contains(&(i, j)), head.contains(&(i, j)));
                if m.iter().all(|&x| x > 2.5) && !in_mesh {
                    continue;
                }
                cells.push(FitCell { m, head: in_head, ray: view.ray(p[0], p[1]) });
            }
        }
        FitView {
            front: view == View::Front,
            mesh: mesh.len(),
            head: head.len(),
            cells,
            capsules: posed.capsules.clone(),
        }
    }

    /// Hitboxes / mesh, head zone / visible head and the share of visible
    /// head on the head zone, with each capsule's radius scaled by `f`.
    fn ratios(&self, f: &[f32], with_head: bool) -> (f32, f32, f32) {
        let (mut boxes, mut head, mut cover) = (0usize, 0usize, 0usize);
        let heads: Vec<usize> = (0..self.capsules.len()).filter(|&k| self.capsules[k].zone == Zone::Head).collect();
        for c in &self.cells {
            if !c.m.iter().zip(f).any(|(m, f)| m <= f) {
                continue;
            }
            boxes += 1;
            if with_head && heads.iter().any(|&k| c.m[k] <= f[k]) {
                // The head zone counts where a ray meets it first.
                let first = self
                    .capsules
                    .iter()
                    .zip(f)
                    .filter_map(|(k, f)| ray_capsule(c.ray.0, c.ray.1, k.a, k.b, k.radius * f).map(|t| (t, k.zone)))
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                if first.is_some_and(|f| f.1 == Zone::Head) {
                    head += 1;
                    if c.head {
                        cover += 1;
                    }
                }
            }
        }
        let n = |x: usize| x as f32;
        (n(boxes) / n(self.mesh.max(1)), n(head) / n(self.head.max(1)), n(cover) / n(self.head.max(1)))
    }
}

impl HitboxRig {
    /// Fit hitboxes to the class's own visible model ([`HitboxRule::Model`],
    /// the Clone Wars era; `docs/design/clone-wars.md` 5.3).
    ///
    /// Each part's vertices ([`model_parts`]) get a capsule as in
    /// [`HitboxRig::fit`] (limbs along their vertices' main direction),
    /// without the equal-hitbox clamps (no standard head sphere, no trunk
    /// thickness cap). A trunk part stands upright or lies across the body,
    /// whichever capsule is smaller (a B2's chest is wider than it is
    /// deep); the head lies along its long axis (the smallest capsule along
    /// its vertices' main direction or a body axis). A part with no
    /// vertices gets no capsule (nothing visible to hit), and a capsule
    /// moves with the joint its vertices are skinned to. Then the radii are
    /// scaled, one factor per zone, over the poses of [`fit_poses`]
    /// (crouched with `crouch`): the torso and limb factors so that the
    /// hitboxes cover [`BODY_TARGET`] times the visible model from the
    /// front and from the side (as evenly as a factor of at most
    /// [`BALANCE_MAX`] between them allows), the head factor so that the
    /// head zone covers [`HEAD_TARGET`] times the visible head.
    pub fn fit_model(
        rig: &crate::animator::ThirdPersonRig,
        model: &SkinnedModel,
        multipliers: &ZoneMultipliers,
        crouch: bool,
    ) -> (HitboxRig, FitReport) {
        use crate::measure::{PoseSilhouette, posed_triangles};
        let skeleton = &rig.skeleton;
        let (labels, head_from_trunk) = model_parts(skeleton, model);
        let forward = body_forward(skeleton);
        let across = normalize_or(cross([0.0, 1.0, 0.0], forward), [1.0, 0.0, 0.0]);
        let mut capsules = Vec::new();
        let (mut skipped, mut lateral) = (Vec::new(), Vec::new());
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
            if labelled.len() < 8 {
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
            let (a, b, mut r) = if spec.trunk {
                let upright = fit_capsule_along(&points, to_local.rotate([0.0, 1.0, 0.0]), FIT_COVERAGE);
                let across = fit_capsule_along(&points, to_local.rotate(across), FIT_COVERAGE);
                if capsule_volume(across.0, across.1, across.2) < capsule_volume(upright.0, upright.1, upright.2) {
                    lateral.push(spec.name);
                    across
                } else {
                    upright
                }
            } else if spec.zone == Zone::Head {
                // The head along its long axis: the smallest of the capsules
                // along the vertices' main direction and along the body's
                // three axes (a B1's head is a long snout, a B2's a flat dome).
                let body_axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], forward].map(|d| to_local.rotate(d));
                std::iter::once(fit_capsule(&points, FIT_COVERAGE))
                    .chain(body_axes.iter().map(|&d| fit_capsule_along(&points, d, FIT_COVERAGE)))
                    .min_by(|x, y| capsule_volume(x.0, x.1, x.2).total_cmp(&capsule_volume(y.0, y.1, y.2)))
                    .unwrap_or_else(|| fit_capsule(&points, FIT_COVERAGE))
            } else {
                fit_capsule(&points, FIT_COVERAGE)
            };
            let mut joints: Vec<usize> = labelled.iter().map(|l| l.0).collect();
            joints.sort_unstable();
            joints.dedup();
            for &j in &joints {
                let d: Vec<f32> = labelled
                    .iter()
                    .zip(&points)
                    .filter(|(l, _)| l.0 == j)
                    .map(|(_, &q)| distance_to_segment(q, a, b))
                    .collect();
                r = r.max(percentile(d, JOINT_COVERAGE));
            }
            capsules.push(Capsule {
                name: spec.name.to_owned(),
                joint: primary,
                a,
                b,
                radius: r,
                zone: spec.zone,
                damage_multiplier: multipliers.of(spec.zone),
                fitted_to: joints,
                coverage: coverage(&points, a, b, r),
            });
        }
        let fitted = HitboxRig { capsules };

        // The chest stops where the head starts, and at most
        // CHEST_TOP_MARGIN above the shoulders: a trunk capsule's top (bind
        // pose) stays below both, whatever its scale.
        let head_part = SOLDIER_PARTS.iter().position(|p| p.zone == Zone::Head);
        let head_bottom = model
            .parts
            .iter()
            .zip(&labels)
            .flat_map(|(p, l)| p.mesh.positions.iter().zip(l).filter(|(_, l)| l.is_some() && **l == head_part))
            .map(|(q, _)| q[1])
            .reduce(f32::min);
        let top_cap = [shoulder_top(skeleton, model).map(|t| t + CHEST_TOP_MARGIN), head_bottom]
            .into_iter()
            .flatten()
            .reduce(f32::min);
        let caps: Vec<f32> = fitted
            .capsules
            .iter()
            .map(|c| {
                let trunk = SOLDIER_PARTS.iter().any(|p| p.trunk && p.name == c.name);
                match top_cap.filter(|_| trunk) {
                    Some(cap) => {
                        let bind = skeleton.joints[c.joint].bind_model;
                        let top = bind.apply(c.a)[1].max(bind.apply(c.b)[1]);
                        ((cap - top) / c.radius).max(0.25)
                    }
                    None => f32::INFINITY,
                }
            })
            .collect();
        let factors = |s: [f32; 3]| -> Vec<f32> {
            fitted.capsules.iter().zip(&caps).map(|(c, cap)| s[zone_index(c.zone)].min(*cap)).collect()
        };

        // The silhouettes of the poses, front and side.
        let head_mask: Vec<Vec<bool>> = labels
            .iter()
            .map(|l| l.iter().map(|p| p.is_some_and(|p| SOLDIER_PARTS[p].zone == Zone::Head)).collect())
            .collect();
        let poses = fit_poses(rig, crouch);
        let mut views = Vec::new();
        for (_, pose) in &poses {
            let tris = posed_triangles(skeleton, model, pose, Some(&head_mask));
            let s = PoseSilhouette::new(&tris, &[View::Front, View::Side], FIT_CELL);
            let posed = fitted.pose(pose, &Xform::default());
            for (v, mesh, head) in &s.views {
                views.push(FitView::new(&posed, (mesh, head), *v));
            }
        }
        // Means over the poses: front ratio, side ratio and, with `head`,
        // the head ratio and the head cover.
        let measure = |s: [f32; 3], head: bool| {
            let mut sum = [0.0f32; 4];
            let mut n = [0.0f32; 2];
            for v in &views {
                let (ratio, h, cover) = v.ratios(&factors(s), head);
                sum[usize::from(!v.front)] += ratio;
                n[usize::from(!v.front)] += 1.0;
                sum[2] += h;
                sum[3] += cover;
            }
            let all = n[0] + n[1];
            [sum[0] / n[0].max(1.0), sum[1] / n[1].max(1.0), sum[2] / all.max(1.0), sum[3] / all.max(1.0)]
        };
        // Bisection for an increasing function of one scale.
        let solve = |f: &dyn Fn(f32) -> f32, target: f32| {
            let (mut lo, mut hi) = (0.25f32, 2.5f32);
            for _ in 0..16 {
                let mid = 0.5 * (lo + hi);
                if f(mid) < target {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            0.5 * (lo + hi)
        };
        let has_head = fitted.capsules.iter().any(|c| c.zone == Zone::Head);
        // The body: torso and limb scales `s * k` and `s / k`. For each
        // balance `k`, the `s` that puts the mean of front and side on
        // target; then the `k` whose worst pose and view sits nearest it
        // (a wide chest needs a thicker trunk and thinner arms than its
        // vertices give; ties go to `k` = 1).
        let mut s = [1.0f32; 3];
        for _ in 0..2 {
            let mut best: Option<(f32, [f32; 3])> = None;
            for step in -8..=8 {
                let k = BALANCE_MAX.powf(step as f32 / 8.0);
                let sc = solve(
                    &|x| {
                        let m = measure([s[0], x * k, x / k], false);
                        0.5 * (m[0] + m[1])
                    },
                    BODY_TARGET,
                );
                let scales = [s[0], sc * k, sc / k];
                let f = factors(scales);
                let worst = views.iter().map(|v| (v.ratios(&f, false).0 - BODY_TARGET).abs()).fold(0.0f32, f32::max);
                let cost = worst + 0.01 * (step as f32).abs() / 8.0;
                if best.is_none_or(|b| cost < b.0) {
                    best = Some((cost, scales));
                }
            }
            s = best.map_or(s, |b| b.1);
            // The head: the scale that makes the head zone HEAD_TARGET
            // times the visible head.
            if has_head {
                s[0] = solve(&|x| measure([x, s[1], s[2]], true)[2], HEAD_TARGET);
            }
        }
        let m = measure(s, true);
        let capped: Vec<&'static str> = fitted
            .capsules
            .iter()
            .zip(factors(s))
            .filter(|(c, f)| *f < s[zone_index(c.zone)])
            .filter_map(|(c, _)| SOLDIER_PARTS.iter().find(|p| p.name == c.name).map(|p| p.name))
            .collect();
        let mut out = fitted.clone();
        for (c, f) in out.capsules.iter_mut().zip(factors(s)) {
            c.radius *= f;
        }
        let report = FitReport {
            torso_scale: s[1],
            limb_scale: s[2],
            head_scale: s[0],
            front_ratio: m[0],
            side_ratio: m[1],
            head_ratio: m[2],
            head_cover: m[3],
            poses: poses.iter().map(|p| p.0).collect(),
            skipped,
            lateral,
            capped,
            head_from_trunk,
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
