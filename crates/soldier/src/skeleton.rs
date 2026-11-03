//! The animation skeleton: joints with names, hashes, parents, bind
//! transforms and inverse bind matrices, in scene space.
//!
//! A [`Skeleton`] is built from a bank's `zaf_` (the joints every clip of the
//! bank is authored against; for soldiers `human_0`, 31 joints, and
//! `humanfp`, 8) and the `skel` of the model drawn with it, which supplies
//! the joint names (the `zaf_` stores only [`zero_crc`] hashes) and any node
//! the `zaf_` lacks. Joints are ordered parents first, so a single pass
//! computes model-space transforms.

use swbf_assets::anim::{self, AnimSkeleton, zero_crc};
use swbf_assets::model;

use crate::math::{Mat4, Xform, mat4_mul};
use crate::space;

/// Joint names known from the soldier models, used when the model drawn
/// with a skeleton lacks a node (the rebel first-person arms have no
/// `hp_camera` node, though the `humanfp` skeleton has the joint).
pub const KNOWN_JOINTS: [&str; 31] = [
    "DummyRoot",
    "bone_root",
    "bone_pelvis",
    "bone_a_spine",
    "bone_b_spine",
    "bone_ribcage",
    "bone_neck",
    "bone_head",
    "bone_l_clavicle",
    "bone_l_upperarm",
    "bone_l_forearm",
    "bone_l_hand",
    "bone_r_clavicle",
    "bone_r_upperarm",
    "bone_r_forearm",
    "bone_r_hand",
    "bone_l_thigh",
    "bone_l_calf",
    "bone_l_foot",
    "bone_l_toe",
    "bone_r_thigh",
    "bone_r_calf",
    "bone_r_foot",
    "bone_r_toe",
    "hp_weapons",
    "hp_camera",
    "bone_shoulders",
    "bone_l_wrist",
    "bone_r_wrist",
    "hp_fire",
    "hp_active",
];

/// One joint.
#[derive(Debug, Clone, PartialEq)]
pub struct Joint {
    /// The model node's name (`bone_l_thigh`, `hp_weapons`, ...), or
    /// `joint_<hash>` for a `zaf_` joint no model node names (six of
    /// `human_0`'s 31 joints: unused in the retail soldier models).
    pub name: String,
    /// [`zero_crc`] of the name, the key animation tracks use.
    pub hash: u32,
    /// Index of the parent; always less than this joint's own index.
    pub parent: Option<usize>,
    /// Bind transform relative to the parent.
    pub bind: Xform,
    /// Bind transform in model space.
    pub bind_model: Xform,
    /// Inverse of [`Joint::bind_model`] as a column-major matrix (glTF and
    /// Bevy `SkinnedMesh` convention): skinning matrix = model transform of
    /// the joint * inverse bind.
    pub inverse_bind: Mat4,
}

/// A joint hierarchy in scene space (right-handed, +Y up, metres; the
/// model origin is between the feet on the ground, facing +Z).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Skeleton {
    /// The `zaf_` bank name (`human_0`, `humanfp`).
    pub name: String,
    pub joints: Vec<Joint>,
}

impl Skeleton {
    /// Index of the joint with this name (case-insensitive, as the engine).
    pub fn find(&self, name: &str) -> Option<usize> {
        self.find_hash(zero_crc(name))
    }

    /// Index of the joint with this [`zero_crc`] hash.
    pub fn find_hash(&self, hash: u32) -> Option<usize> {
        self.joints.iter().position(|j| j.hash == hash)
    }

    pub fn len(&self) -> usize {
        self.joints.len()
    }

    pub fn is_empty(&self) -> bool {
        self.joints.is_empty()
    }

    /// Every joint's bind transform relative to its parent.
    pub fn bind_pose(&self) -> Vec<Xform> {
        self.joints.iter().map(|j| j.bind).collect()
    }

    /// Model-space transforms from parent-relative ones (one per joint;
    /// missing entries count as the bind transform).
    pub fn model_transforms(&self, local: &[Xform]) -> Vec<Xform> {
        let mut out = Vec::with_capacity(self.joints.len());
        self.model_transforms_into(local, &mut out);
        out
    }

    /// [`Skeleton::model_transforms`] into a reused buffer.
    pub fn model_transforms_into(&self, local: &[Xform], out: &mut Vec<Xform>) {
        out.clear();
        for (i, j) in self.joints.iter().enumerate() {
            let l = local.get(i).copied().unwrap_or(j.bind);
            let m = match j.parent {
                Some(p) if p < out.len() => out[p].then(&l),
                _ => l,
            };
            out.push(m);
        }
    }

    /// Skinning matrices (model transform * inverse bind) for model-space
    /// joint transforms, column-major.
    pub fn skinning_matrices(&self, model: &[Xform]) -> Vec<Mat4> {
        self.joints
            .iter()
            .enumerate()
            .map(|(i, j)| mat4_mul(&model.get(i).copied().unwrap_or(j.bind_model).to_mat4(), &j.inverse_bind))
            .collect()
    }

    /// True when `joint` is `ancestor` or below it.
    pub fn is_descendant(&self, joint: usize, ancestor: usize) -> bool {
        let mut cur = Some(joint);
        let mut steps = 0;
        while let Some(c) = cur {
            if c == ancestor {
                return true;
            }
            steps += 1;
            if steps > self.joints.len() {
                return false;
            }
            cur = self.joints.get(c).and_then(|j| j.parent);
        }
        false
    }

    /// Build from a `zaf_` and (optionally) the model `skel` that names its
    /// joints. Every `skel` node the `zaf_` lacks is added with its own bind
    /// transform, so the result covers both. Cycles and dangling parents in
    /// bad data become roots.
    pub fn from_sources(zaf: &AnimSkeleton, skel: Option<&model::Skeleton>) -> Skeleton {
        // (name, hash, parent hash, engine-space local bind)
        let mut raw: Vec<(String, u32, Option<u32>, model::Transform)> = Vec::new();
        let name_of = |hash: u32| -> Option<String> {
            skel.and_then(|s| s.nodes.iter().find(|n| zero_crc(&n.name) == hash))
                .map(|n| n.name.clone())
                .or_else(|| KNOWN_JOINTS.iter().find(|n| zero_crc(n) == hash).map(|n| (*n).to_owned()))
        };
        for j in &zaf.joints {
            let name = name_of(j.bone).unwrap_or_else(|| format!("joint_{:08x}", j.bone));
            raw.push((name, j.bone, j.parent_bone, anim::quat_to_transform(j.rotation, j.translation)));
        }
        if let Some(s) = skel {
            for n in &s.nodes {
                let h = zero_crc(&n.name);
                if raw.iter().any(|r| r.1 == h) {
                    continue;
                }
                let parent = n.parent.map(|p| zero_crc(&s.nodes[p].name));
                raw.push((n.name.clone(), h, parent, n.transform));
            }
        }
        Self::from_raw(&zaf.name, raw)
    }

    /// Build from a model `skel` alone (rigid models such as weapons).
    pub fn from_model_skeleton(name: &str, skel: &model::Skeleton) -> Skeleton {
        let raw = skel
            .nodes
            .iter()
            .map(|n| (n.name.clone(), zero_crc(&n.name), n.parent.map(|p| zero_crc(&skel.nodes[p].name)), n.transform))
            .collect();
        Self::from_raw(name, raw)
    }

    fn from_raw(name: &str, raw: Vec<(String, u32, Option<u32>, model::Transform)>) -> Skeleton {
        let n = raw.len();
        let index_of = |h: u32| raw.iter().position(|r| r.1 == h);
        let parent: Vec<Option<usize>> =
            raw.iter().enumerate().map(|(i, r)| r.2.and_then(index_of).filter(|&p| p != i)).collect();
        // Parents first: depth-first from the roots; joints in cycles become roots.
        let mut order = Vec::with_capacity(n);
        let mut placed = vec![false; n];
        let mut stack: Vec<usize> = (0..n).rev().filter(|&i| parent[i].is_none()).collect();
        loop {
            while let Some(i) = stack.pop() {
                if placed[i] {
                    continue;
                }
                placed[i] = true;
                order.push(i);
                stack.extend((0..n).rev().filter(|&c| parent[c] == Some(i) && !placed[c]));
            }
            match (0..n).find(|&i| !placed[i]) {
                Some(i) => stack.push(i),
                None => break,
            }
        }
        let new_index: Vec<usize> = {
            let mut v = vec![0; n];
            for (k, &i) in order.iter().enumerate() {
                v[i] = k;
            }
            v
        };
        let mut joints: Vec<Joint> = Vec::with_capacity(n);
        for &i in &order {
            let (jname, hash, _, xf) = &raw[i];
            let bind = space::xform_from_game(xf);
            let p = parent[i].map(|p| new_index[p]).filter(|&p| p < joints.len());
            let bind_model = match p {
                Some(p) => joints[p].bind_model.then(&bind),
                None => bind,
            };
            joints.push(Joint {
                name: jname.clone(),
                hash: *hash,
                parent: p,
                bind,
                bind_model,
                inverse_bind: bind_model.inverse().to_mat4(),
            });
        }
        Skeleton { name: name.to_owned(), joints }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{mat4_point, qaxis_angle};

    #[test]
    fn orders_parents_first_and_inverts_bind() {
        let t = |x: f32, y: f32| model::Transform { translation: [x, y, 0.0], ..model::Transform::IDENTITY };
        // Child listed before its parent.
        let raw = vec![
            ("child".to_owned(), zero_crc("child"), Some(zero_crc("root")), t(0.0, 1.0)),
            ("root".to_owned(), zero_crc("root"), None, t(2.0, 0.0)),
            ("loop_a".to_owned(), 1, Some(2), t(0.0, 0.0)),
            ("loop_b".to_owned(), 2, Some(1), t(0.0, 0.0)),
        ];
        let s = Skeleton::from_raw("t", raw);
        assert_eq!(s.joints[0].name, "root");
        assert_eq!(s.joints[1].parent, Some(0));
        for (i, j) in s.joints.iter().enumerate() {
            assert!(j.parent.is_none_or(|p| p < i));
        }
        let c = s.find("child").unwrap();
        // Scene space is the game's: root at +2, child one up.
        assert_eq!(s.joints[c].bind_model.translation, [2.0, 1.0, 0.0]);
        let back = mat4_point(&s.joints[c].inverse_bind, [2.0, 1.0, 0.0]);
        assert!(back.iter().all(|x| x.abs() < 1e-6));
        let mut local = s.bind_pose();
        local[0].rotation = qaxis_angle([0.0, 1.0, 0.0], 1.0);
        let m = s.model_transforms(&local);
        assert!((m[c].translation[1] - 1.0).abs() < 1e-6);
        assert!(s.is_descendant(c, 0) && !s.is_descendant(0, c));
    }
}
