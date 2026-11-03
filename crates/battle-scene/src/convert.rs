//! Conversions into the scene's right-handed space: decoded models into
//! [`gc_scene::Model`]s (the same conversion as `gc_scene`'s loader: X
//! mirrored, triangles re-wound) and world poses into [`Pose`]s.

use swbf_assets::model::{self, Skeleton, Transform, material_flags};
use swbf_assets::world;

use crate::{Material, MeshPart, Model, Pose};

/// Mirror a point or direction between game and scene space.
pub fn mirror(p: [f32; 3]) -> [f32; 3] {
    [-p[0], p[1], p[2]]
}

/// A decoded world pose (already right-handed, rotation stored as columns)
/// as a [`Pose`] (row-major rotation).
pub fn pose_from_world(p: &world::Pose) -> Pose {
    let c = &p.rotation;
    Pose { rotation: std::array::from_fn(|i| std::array::from_fn(|j| c[j][i])), translation: p.position }
}

/// A model-space transform that `swbf_assets` already expressed in scene
/// space (collision shape poses) as a [`Pose`].
pub fn pose_from_transform(t: &Transform) -> Pose {
    Pose { rotation: t.rotation, translation: t.translation }
}

/// The scene material for a segment. `texture` maps a stored texture name to
/// its scene key when the scene holds it.
pub fn material(m: &model::Material, texture: &mut impl FnMut(&str) -> Option<String>) -> Material {
    let f = m.flags;
    let has = |bit: u32| f & bit != 0;
    let mut tex = |slot: usize| Some(m.textures[slot].as_str()).filter(|t| !t.is_empty()).and_then(&mut *texture);
    let additive = has(material_flags::ADDITIVE);
    Material {
        texture: tex(0),
        normal_map: if has(material_flags::BUMPMAP) { tex(1) } else { None },
        color: m.diffuse,
        transparent: has(material_flags::TRANSPARENT) && !additive,
        additive,
        alpha_mask: has(material_flags::HARD_EDGED),
        double_sided: has(material_flags::DOUBLESIDED),
        glow: has(material_flags::GLOW),
        // As gc_scene: the two MTRL parameters of a scrolling material,
        // scaled by 1/255 and read as repeats per second (unit unverified).
        scroll: has(material_flags::SCROLLING).then(|| m.params.map(|p| p.min(255) as f32 / 255.0)),
    }
}

/// A decoded model posed with its skeleton and converted to scene space.
/// Segments without triangles are dropped, as are triangles whose indices
/// run past the vertices.
pub fn model(
    name: &str,
    m: &model::Model,
    skel: Option<&Skeleton>,
    texture: &mut impl FnMut(&str) -> Option<String>,
) -> Model {
    let posed = m.posed(skel);
    let mut parts = Vec::new();
    for (s, p) in m.segments.iter().zip(&posed) {
        let n = p.positions.len();
        if s.indices.is_empty() || n == 0 {
            continue;
        }
        let indices: Vec<u32> = s
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|t| t.iter().all(|&i| (i as usize) < n))
            .flat_map(|t| [t[0], t[2], t[1]])
            .collect();
        if indices.is_empty() {
            continue;
        }
        parts.push(MeshPart {
            positions: p.positions.iter().map(|&v| mirror(v)).collect(),
            normals: if p.normals.len() == n { p.normals.iter().map(|&v| mirror(v)).collect() } else { Vec::new() },
            uvs: if s.uvs.len() == n { s.uvs.clone() } else { Vec::new() },
            colors: if s.colors.len() == n { s.colors.clone() } else { Vec::new() },
            indices,
            material: material(&s.material, texture),
        });
    }
    let bounds = bounding_sphere(parts.iter().flat_map(|p| p.positions.iter().copied()));
    Model { name: name.to_owned(), parts, bounds }
}

/// `[center, radius]` around the box centre of `points`; zeros when empty.
pub fn bounding_sphere(points: impl Iterator<Item = [f32; 3]> + Clone) -> [f32; 4] {
    let b = crate::Aabb::from_points(points.clone());
    if b.is_empty() {
        return [0.0; 4];
    }
    let c = b.center();
    let r = points.map(|p| (0..3).map(|i| (p[i] - c[i]).powi(2)).sum::<f32>()).fold(0.0f32, f32::max).sqrt();
    [c[0], c[1], c[2], r]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_pose_columns_become_rows() {
        // Local +Z of the object points along world -X.
        let w =
            world::Pose { position: [1.0, 2.0, 3.0], rotation: [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]] };
        let p = pose_from_world(&w);
        assert_eq!(p.apply([0.0, 0.0, 1.0]), w.transform_point([0.0, 0.0, 1.0]));
        assert_eq!(p.apply([1.0, 0.5, 0.0]), w.transform_point([1.0, 0.5, 0.0]));
    }
}
