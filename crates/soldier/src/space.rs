//! From the game's space to scene space: X mirrored, the convention of
//! `gc_scene` and `swbf_assets::model::gltf` (right-handed, +Y up, soldiers
//! facing +Z). Points become `S p` with `S = diag(-1, 1, 1)`, rigid
//! transforms `S R S` (a quaternion `(x, y, z, w)` becomes `(x, -y, -z, w)`)
//! with translation `S t`; triangles are re-wound. The conversion is linear,
//! so it commutes with composing and blending transforms: clips converted
//! once at load blend exactly like the originals.

use swbf_assets::model;

use crate::math::{Quat, Vec3, Xform, qfrom_rows, qnormalize};

/// A game-space point or direction in scene space.
pub fn point(p: Vec3) -> Vec3 {
    gc_scene::mirror(p)
}

/// A game-space quaternion in scene space.
pub fn quat(q: Quat) -> Quat {
    qnormalize([q[0], -q[1], -q[2], q[3]])
}

/// A game-space rigid transform in scene space.
pub fn xform_from_game(t: &model::Transform) -> Xform {
    let p = gc_scene::pose_from_game(t);
    Xform { rotation: qfrom_rows(p.rotation), translation: p.translation }
}

/// A game-space quaternion and translation (an animation key) in scene space.
pub fn key(q: Quat, t: Vec3) -> Xform {
    Xform { rotation: quat(q), translation: point(t) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swbf_assets::anim::quat_to_transform;

    #[test]
    fn quaternion_and_matrix_conversions_agree() {
        let q = qnormalize([0.3, -0.5, 0.2, 0.8]);
        let t = [0.4, 1.0, -2.0];
        let a = key(q, t);
        let b = xform_from_game(&quat_to_transform(q, t));
        let p = [0.7, -0.1, 0.25];
        let (pa, pb) = (a.apply(p), b.apply(p));
        assert!((0..3).all(|i| (pa[i] - pb[i]).abs() < 1e-5), "{pa:?} {pb:?}");
        // The mirror of placing a point in the game.
        let g = quat_to_transform(q, t).apply(point(p));
        assert!((0..3).all(|i| (point(g)[i] - pa[i]).abs() < 1e-5));
    }
}
