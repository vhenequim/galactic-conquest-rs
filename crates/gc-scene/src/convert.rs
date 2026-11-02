//! Conversion from the game's left-handed space to the scene's right-handed
//! one: mirror X (`S = diag(-1, 1, 1)`), the same as
//! `swbf_assets::model::gltf::to_gltf_space`. Points and directions become
//! `S p`, rigid transforms `S R S` with translation `S t`, so a model point
//! placed by an instance lands at `S (R p + t)`, the mirror of where the
//! game puts it. Triangles are re-wound so front faces stay front faces.

use swbf_assets::model::{self, Skeleton, Transform, material_flags};

use crate::{Key, Material, MeshPart, Model, Pose};

/// Mirror a point or direction from game space into scene space (and back).
pub fn mirror(p: [f32; 3]) -> [f32; 3] {
    [-p[0], p[1], p[2]]
}

/// A game-space rigid transform as a scene-space [`Pose`].
pub fn pose_from_game(t: &Transform) -> Pose {
    let s = [-1.0f32, 1.0, 1.0];
    let r = &t.rotation;
    Pose {
        rotation: std::array::from_fn(|i| std::array::from_fn(|j| s[i] * r[i][j] * s[j])),
        translation: mirror(t.translation),
    }
}

/// Euler rotation key: mirroring X keeps turns about X and negates turns
/// about Y and Z (`S Rx(a) S = Rx(a)`, `S Ry(b) S = Ry(-b)`, `S Rz(c) S =
/// Rz(-c)`), whatever order they compose in.
pub fn rotation_key(time: f32, v: [f32; 3]) -> Key {
    Key { time, value: [v[0], -v[1], -v[2]] }
}

/// Offset key: a plain mirrored vector.
pub fn position_key(time: f32, v: [f32; 3]) -> Key {
    Key { time, value: mirror(v) }
}

/// The scene material for a segment. `texture` maps a stored texture name
/// to its scene key when the scene holds it.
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
        // The two MTRL parameters of a scrolling material are its U and V
        // speeds (2 and 0 on every retail cloud layer); the engine's unit is
        // unknown, so they are passed through scaled by 1/255 (the range of
        // the editor's byte fields), read as texture repeats per second.
        scroll: has(material_flags::SCROLLING).then(|| m.params.map(|p| p.min(255) as f32 / 255.0)),
    }
}

/// A decoded model posed into model space with its skeleton and converted
/// to scene space. Segments without triangles are dropped.
pub fn model(
    name: &str,
    m: &model::Model,
    skel: Option<&Skeleton>,
    texture: &mut impl FnMut(&str) -> Option<String>,
) -> Model {
    let posed = m.posed(skel);
    let mut parts = Vec::new();
    for (s, p) in m.segments.iter().zip(&posed) {
        if s.indices.is_empty() || p.positions.is_empty() {
            continue;
        }
        let n = p.positions.len();
        let part = MeshPart {
            positions: p.positions.iter().map(|&v| mirror(v)).collect(),
            normals: if p.normals.len() == n { p.normals.iter().map(|&v| mirror(v)).collect() } else { Vec::new() },
            uvs: if s.uvs.len() == n { s.uvs.clone() } else { Vec::new() },
            colors: if s.colors.len() == n { s.colors.clone() } else { Vec::new() },
            indices: s.indices.as_chunks::<3>().0.iter().flat_map(|t| [t[0], t[2], t[1]]).collect(),
            material: material(&s.material, texture),
        };
        parts.push(part);
    }
    let bounds = bounding_sphere(parts.iter().flat_map(|p| p.positions.iter().copied()));
    Model { name: name.to_owned(), parts, bounds }
}

/// `[center, radius]` around the box centre of `points`; zeros when empty.
pub fn bounding_sphere(points: impl Iterator<Item = [f32; 3]> + Clone) -> [f32; 4] {
    let mut b = model::Aabb::empty();
    points.clone().for_each(|p| b.grow(p));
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
    use swbf_assets::model::{Aabb, Segment};

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5)
    }

    #[test]
    fn pose_conversion_mirrors_placed_points() {
        // A turn about Y and a turn about X, then a move.
        let (s, c) = 0.7f32.sin_cos();
        let ry = Transform { rotation: [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]], translation: [3.0, -1.0, 5.0] };
        let rx = Transform { rotation: [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]], translation: [0.0; 3] };
        let t = ry.then_after(&rx);
        let pose = pose_from_game(&t);
        for p in [[1.0, 2.0, 3.0], [-4.0, 0.5, 0.0]] {
            // Placing the mirrored point with the converted pose is the
            // mirror of placing the point in the game.
            assert!(close(pose.apply(mirror(p)), mirror(t.apply(p))));
        }
        // Still a rotation (determinant +1).
        let r = pose.rotation;
        let det = r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1]) - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0])
            + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0]);
        assert!((det - 1.0).abs() < 1e-5);
    }

    #[test]
    fn euler_keys_convert_consistently() {
        let anim = |keys: Vec<Key>| crate::Animation { rotation_keys: keys, ..Default::default() };
        let game = anim(vec![Key { time: 0.0, value: [0.3, 1.1, -0.4] }]).sample(0.0);
        let scene = anim(vec![rotation_key(0.0, [0.3, 1.1, -0.4])]).sample(0.0);
        let game_t = Transform { rotation: game.rotation, translation: [0.0; 3] };
        assert_eq!(
            pose_from_game(&game_t).rotation.map(|r| r.map(|x| (x * 1e4).round())),
            scene.rotation.map(|r| r.map(|x| (x * 1e4).round()))
        );
    }

    #[test]
    fn model_is_mirrored_and_rewound() {
        let seg = Segment {
            material: model::Material {
                flags: material_flags::TRANSPARENT | material_flags::SCROLLING | material_flags::BUMPMAP,
                params: [51, 255],
                textures: ["Clouds".into(), "Clouds_NM".into(), String::new(), String::new()],
                ..Default::default()
            },
            positions: vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            normals: vec![[1.0, 0.0, 0.0]; 3],
            uvs: vec![[0.0, 0.0]; 3],
            indices: vec![0, 1, 2],
            ..Default::default()
        };
        let m =
            model::Model { name: "m".into(), segments: vec![seg], vertex_box: Aabb::default(), ..Default::default() };
        let mut lookup = |t: &str| (t == "Clouds").then(|| t.to_ascii_lowercase());
        let out = model("m", &m, None, &mut lookup);
        let p = &out.parts[0];
        assert_eq!(p.positions[0], [-1.0, 0.0, 0.0]);
        assert_eq!(p.normals[0], [-1.0, 0.0, 0.0]);
        assert_eq!(p.indices, vec![0, 2, 1]);
        assert_eq!(p.material.texture.as_deref(), Some("clouds"));
        assert_eq!(p.material.normal_map, None);
        assert!(p.material.transparent && !p.material.additive);
        assert_eq!(p.material.scroll, Some([0.2, 1.0]));
        assert!(out.bounds[3] > 0.0);
    }
}
