//! From the game's space to scene space. They are the same space:
//! right-handed, +Y up, metres, soldiers facing +Z (the convention of
//! `gc_scene` and `swbf_assets::model::gltf`), so points, quaternions and
//! transforms pass through unchanged and triangles keep their stored order.
//! These functions stay as the one place where data enters scene space.

use swbf_assets::model;

use crate::math::{Quat, Vec3, Xform, qfrom_rows, qnormalize};

/// A game-space point or direction in scene space.
pub fn point(p: Vec3) -> Vec3 {
    p
}

/// A game-space quaternion in scene space (normalized).
pub fn quat(q: Quat) -> Quat {
    qnormalize(q)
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
        // Where the game places the point.
        let g = quat_to_transform(q, t).apply(p);
        assert!((0..3).all(|i| (g[i] - pa[i]).abs() < 1e-5));
    }
}
