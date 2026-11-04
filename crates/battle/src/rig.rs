//! Drawing a soldier rig with Bevy skinning: one skinned mesh per part of
//! a [`soldier::SkinnedModel`], a flat set of joint entities under the
//! soldier's root whose transforms are the animator's model-space (or
//! camera-space) joint transforms, and the rigid weapon hanging from the
//! `hp_weapons` joint.
//!
//! The models are hard-skinned (one joint per vertex), which skinning
//! handles exactly; the same meshes and materials serve every soldier of a
//! class.

use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::math::{Affine3A, Mat4};
use bevy::mesh::VertexAttributeValues;
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::prelude::*;
use soldier::{Skeleton, SkinnedModel, WeaponModel, Xform};

use crate::scenery::{TextureCache, mesh_from_part, standard_material};

/// A [`soldier::Xform`] as a Bevy transform.
pub fn transform(x: &Xform) -> Transform {
    let [qx, qy, qz, qw] = x.rotation;
    let q = Quat::from_xyzw(qx, qy, qz, qw);
    let q = if q.is_finite() && q.length_squared() > 1e-8 { q.normalize() } else { Quat::IDENTITY };
    let t = Vec3::from(x.translation);
    Transform::from_translation(if t.is_finite() { t } else { Vec3::ZERO }).with_rotation(q)
}

/// A Bevy rotation and translation as a [`soldier::Xform`].
pub fn xform(rotation: Quat, translation: Vec3) -> Xform {
    Xform { rotation: rotation.to_array(), translation: translation.to_array() }
}

/// Meshes and materials of one rig, shared by every soldier drawn with it.
#[derive(Clone)]
pub struct RigMeshes {
    pub parts: Vec<(Handle<Mesh>, Handle<StandardMaterial>)>,
    pub inverse_bindposes: Handle<SkinnedMeshInverseBindposes>,
    pub joint_count: usize,
    /// The weapon's rigid parts, and the joint it hangs from.
    pub weapon: Vec<(Handle<Mesh>, Handle<StandardMaterial>)>,
    pub weapon_joint: Option<usize>,
}

/// A skinned Bevy mesh from a part: its geometry plus joint indices and
/// weights. `None` when the part has no triangle.
pub fn skinned_mesh(part: &soldier::SkinnedPart, joint_count: usize) -> Option<Mesh> {
    let mut mesh = mesh_from_part(&part.mesh)?;
    let n = part.mesh.positions.len();
    let last = joint_count.saturating_sub(1) as u16;
    let joints: Vec<[u16; 4]> =
        (0..n).map(|i| part.joints.get(i).copied().unwrap_or_default().map(|j| j.min(last))).collect();
    let weights: Vec<[f32; 4]> = (0..n)
        .map(|i| {
            let w = part.weights.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]);
            let sum: f32 = w.iter().sum();
            if sum > 1e-6 && sum.is_finite() { w.map(|v| v / sum) } else { [1.0, 0.0, 0.0, 0.0] }
        })
        .collect();
    mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(joints));
    mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, weights);
    Some(mesh)
}

/// Builds the shared meshes of a rig.
#[allow(clippy::too_many_arguments)]
pub fn build(
    model: &SkinnedModel,
    skeleton: &Skeleton,
    weapon: Option<&WeaponModel>,
    textures: &std::collections::BTreeMap<String, battle_scene::Texture>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    bindposes: &mut Assets<SkinnedMeshInverseBindposes>,
) -> RigMeshes {
    let mut cache = TextureCache::default();
    let n = skeleton.joints.len().max(1);
    let mut parts = Vec::new();
    for p in &model.parts {
        let Some(mesh) = skinned_mesh(p, n) else { continue };
        let tex = cache.get(p.mesh.material.texture.as_deref(), textures, images);
        parts.push((meshes.add(mesh), materials.add(standard_material(&p.mesh.material, tex))));
    }
    let inverse: Vec<Mat4> = skeleton.joints.iter().map(|j| Mat4::from_cols_array_2d(&j.inverse_bind)).collect();
    let inverse_bindposes = bindposes.add(SkinnedMeshInverseBindposes::from(inverse));
    let mut weapon_parts = Vec::new();
    if let Some(w) = weapon {
        for p in &w.model.parts {
            let Some(mesh) = mesh_from_part(p) else { continue };
            let tex = cache.get(p.material.texture.as_deref(), textures, images);
            weapon_parts.push((meshes.add(mesh), materials.add(standard_material(&p.material, tex))));
        }
    }
    RigMeshes {
        parts,
        inverse_bindposes,
        joint_count: skeleton.joints.len(),
        weapon: weapon_parts,
        weapon_joint: weapon.and_then(|w| w.attach_joint),
    }
}

/// How a spawned rig is drawn.
#[derive(Clone, Default)]
pub struct DrawOptions {
    /// Render layers of its meshes (the viewmodel's layer).
    pub layers: Option<RenderLayers>,
    /// No shadows (viewmodels).
    pub no_shadows: bool,
    /// Culling bounds of every skinned part in the root's frame; `None`
    /// never culls them (the bind-pose bounds do not follow the joints).
    pub bounds: Option<Aabb>,
}

/// The entities of a spawned rig.
#[derive(Debug, Clone, Default)]
pub struct RigEntities {
    /// One per joint, in skeleton order.
    pub joints: Vec<Entity>,
    /// The skinned parts and the weapon's parts.
    pub meshes: Vec<Entity>,
}

/// Bounds that hold a soldier in any pose, standing or fallen: 3 m wide
/// and 2.4 m tall around its feet.
pub fn soldier_bounds() -> Aabb {
    Aabb::from_min_max(Vec3::new(-1.5, -0.3, -1.5), Vec3::new(1.5, 2.4, 1.5))
}

/// Spawns the joints and meshes of a rig under `root`, joints at `pose`
/// (one transform per joint, in the root's frame).
pub fn spawn(
    commands: &mut Commands,
    root: Entity,
    rig: &RigMeshes,
    pose: &[Xform],
    opts: &DrawOptions,
) -> RigEntities {
    let joints: Vec<Entity> = (0..rig.joint_count)
        .map(|i| {
            let t = pose.get(i).map(transform).unwrap_or_default();
            let e = commands.spawn((t, Visibility::default())).id();
            commands.entity(root).add_child(e);
            e
        })
        .collect();
    let mut meshes = Vec::new();
    for (mesh, mat) in &rig.parts {
        let mut e = commands.spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(mat.clone()),
            SkinnedMesh { inverse_bindposes: rig.inverse_bindposes.clone(), joints: joints.clone() },
            Transform::default(),
        ));
        match opts.bounds {
            Some(b) => e.insert(b),
            None => e.insert((NoFrustumCulling, Aabb::default())),
        };
        decorate(&mut e, opts);
        let id = e.id();
        meshes.push(id);
        commands.entity(root).add_child(id);
    }
    if let Some(&joint) = rig.weapon_joint.and_then(|j| joints.get(j)) {
        for (mesh, mat) in &rig.weapon {
            let mut e = commands.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(mat.clone()), Transform::default()));
            decorate(&mut e, opts);
            let id = e.id();
            meshes.push(id);
            commands.entity(joint).add_child(id);
        }
    }
    RigEntities { joints, meshes }
}

fn decorate(e: &mut EntityCommands, opts: &DrawOptions) {
    if let Some(l) = &opts.layers {
        e.insert(l.clone());
    }
    if opts.no_shadows {
        e.insert((NotShadowCaster, NotShadowReceiver));
    }
}

/// Writes joint transforms.
pub fn pose_joints<F: bevy::ecs::query::QueryFilter>(
    joints: &[Entity],
    pose: &[Xform],
    q: &mut Query<&mut Transform, F>,
) {
    for (e, x) in joints.iter().zip(pose) {
        if let Ok(mut t) = q.get_mut(*e) {
            *t = transform(x);
        }
    }
}

/// A transform as an affine map, for composing poses.
pub fn affine(t: &Transform) -> Affine3A {
    Affine3A::from_scale_rotation_translation(t.scale, t.rotation, t.translation)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xforms_and_transforms_round_trip() {
        let q = Quat::from_euler(EulerRot::YXZ, 0.4, -0.2, 0.1);
        let x = xform(q, Vec3::new(1.0, 2.0, 3.0));
        let t = transform(&x);
        assert!(t.rotation.abs_diff_eq(q, 1e-6) && t.translation == Vec3::new(1.0, 2.0, 3.0));
        // A point placed by both agrees.
        let p = Vec3::new(0.3, -0.7, 0.2);
        assert!(Vec3::from(x.apply(p.to_array())).abs_diff_eq(t.transform_point(p), 1e-5));
        let bad = Xform { rotation: [0.0; 4], translation: [f32::NAN; 3] };
        assert_eq!(transform(&bad), Transform::default());
    }

    #[test]
    fn skinned_parts_get_clamped_joints_and_normalised_weights() {
        let part = soldier::SkinnedPart {
            mesh: battle_scene::MeshPart {
                positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                indices: vec![0, 1, 2],
                ..Default::default()
            },
            joints: vec![[0, 0, 0, 0], [7, 0, 0, 0], [1, 2, 0, 0]],
            weights: vec![[1.0, 0.0, 0.0, 0.0], [2.0, 0.0, 0.0, 0.0], [0.5, 0.5, 0.0, 0.0]],
        };
        let mesh = skinned_mesh(&part, 3).unwrap();
        let Some(VertexAttributeValues::Uint16x4(j)) = mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX) else { panic!() };
        assert_eq!(j[1], [2, 0, 0, 0], "an out-of-range joint is clamped");
        let Some(VertexAttributeValues::Float32x4(w)) = mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT) else { panic!() };
        assert_eq!(w[1], [1.0, 0.0, 0.0, 0.0]);
    }
}
