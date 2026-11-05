//! Fire points of guns that are part of a soldier's body.
//!
//! The B2's wrist blaster (`cis_weap_inf_wrist_blaster`) has no weapon
//! model and no `FirePointName`: the gun is modelled into the right
//! forearm. Its bolts leave from the forearm's wrist end, measured from
//! the model: the point on the forearm's axis (elbow to wrist) as far
//! along it as the forearm's own vertices reach, moved sideways to the
//! middle of the vertices within [`MUZZLE_DEPTH`] of that end (the
//! barrels sit on the outside of the arm). It is stored in the forearm
//! joint's frame, so it follows every animation.

use crate::animator::ThirdPersonRig;
use crate::math::{Vec3, Xform, add, dot, normalize_or, qfrom_to, scale, sub};
use crate::mesh::SkinnedModel;

/// Vertices this close to the far end of the forearm, along its axis, make
/// up the muzzle, metres.
pub const MUZZLE_DEPTH: f32 = 0.03;

/// A point on a joint that bolts leave from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyFirePoint {
    pub joint: usize,
    /// In the joint's frame; its +Z points along the barrel (the forearm,
    /// elbow to wrist).
    pub offset: Xform,
}

impl BodyFirePoint {
    /// The fire point's model-space placement for the animated skeleton's
    /// model-space joint transforms.
    pub fn placement(&self, model_pose: &[Xform]) -> Xform {
        model_pose.get(self.joint).copied().unwrap_or_default().then(&self.offset)
    }
}

/// The fire point at the wrist end of `bone_r_forearm` (see the module
/// docs), or `None` when the rig has no right forearm and hand or the
/// forearm has no vertices.
pub fn wrist_fire_point(rig: &ThirdPersonRig, model: &SkinnedModel) -> Option<BodyFirePoint> {
    let sk = &rig.skeleton;
    let (fa, hand) = (sk.find("bone_r_forearm")?, sk.find("bone_r_hand")?);
    let elbow = sk.joints[fa].bind_model.translation;
    let axis = normalize_or(sub(sk.joints[hand].bind_model.translation, elbow), [0.0; 3]);
    if axis == [0.0; 3] {
        return None;
    }
    let verts = model.vertices_of_joint(fa);
    let far = verts.iter().map(|&p| dot(sub(p, elbow), axis)).reduce(f32::max)?;
    let end: Vec<Vec3> = verts.into_iter().filter(|&p| dot(sub(p, elbow), axis) >= far - MUZZLE_DEPTH).collect();
    let mean = scale(end.iter().fold([0.0; 3], |s, &p| add(s, p)), 1.0 / end.len().max(1) as f32);
    // On the far end's plane, at the middle of the end vertices.
    let muzzle = add(mean, scale(axis, far - dot(sub(mean, elbow), axis)));
    let to_local = sk.joints[fa].bind_model.inverse();
    let local_axis = to_local.rotate(axis);
    Some(BodyFirePoint { joint: fa, offset: Xform::new(qfrom_to([0.0, 0.0, 1.0], local_axis), to_local.apply(muzzle)) })
}
