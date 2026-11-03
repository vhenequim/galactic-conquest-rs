//! Skinned meshes in bind pose.
//!
//! A soldier `modl` stores each skinned vertex in the space of the `skel`
//! node it is bound to, and rigid segments in the space of their `BNAM`
//! node. [`build_skinned`] places every vertex at its bind position in model
//! space with the [`Skeleton`]'s bind transforms, converts to scene space and
//! records the joint (an index into that skeleton) and weight of each
//! vertex. The retail soldier, first-person and weapon models carry no blend
//! weights (`VBUF` flags `0x226` / `0x222`), so they come out hard-skinned:
//! one joint per vertex with weight 1. When a `VBUF` does carry weights
//! they are used (up to three joints per vertex); such vertices are placed
//! with their first joint, as [`swbf_assets::model::Model::posed`] does
//! (unverified: no retail soldier has them).

use swbf_assets::anim::zero_crc;
use swbf_assets::model::{self, material_flags, vbuf};
use ucfb::Chunk;

use crate::math::{Mat4, Vec3, mat4_point};
use crate::skeleton::Skeleton;
use crate::space;

/// One draw call of a skinned model.
#[derive(Debug, Clone, Default)]
pub struct SkinnedPart {
    /// Bind-pose geometry in model (scene) space: positions, normals, UVs,
    /// counter-clockwise triangles and the material. Texture names are keys
    /// of [`crate::SoldierAsset::textures`].
    pub mesh: gc_scene::MeshPart,
    /// Per vertex, up to four joint indices into the skeleton (unused slots 0).
    pub joints: Vec<[u16; 4]>,
    /// Per vertex, the weight of each joint slot; they sum to 1.
    pub weights: Vec<[f32; 4]>,
}

/// A model ready for GPU skinning with a [`Skeleton`].
#[derive(Debug, Clone, Default)]
pub struct SkinnedModel {
    /// The `modl` name.
    pub name: String,
    pub parts: Vec<SkinnedPart>,
    /// Bounding sphere of the bind pose `[x, y, z, radius]`.
    pub bounds: [f32; 4],
    /// True when no vertex has more than one joint.
    pub hard_skinned: bool,
}

impl SkinnedModel {
    pub fn vertex_count(&self) -> usize {
        self.parts.iter().map(|p| p.mesh.positions.len()).sum()
    }

    pub fn triangle_count(&self) -> usize {
        self.parts.iter().map(|p| p.mesh.indices.len() / 3).sum()
    }

    /// Bind positions of the vertices whose strongest joint is `joint`.
    pub fn vertices_of_joint(&self, joint: usize) -> Vec<Vec3> {
        let mut out = Vec::new();
        for p in &self.parts {
            for (i, pos) in p.mesh.positions.iter().enumerate() {
                if dominant(p, i) == Some(joint) {
                    out.push(*pos);
                }
            }
        }
        out
    }

    /// Positions skinned on the CPU with skinning matrices (from
    /// [`Skeleton::skinning_matrices`]), one list per part. For previews
    /// and tests; a renderer skins on the GPU.
    pub fn skin_positions(&self, skinning: &[Mat4]) -> Vec<Vec<Vec3>> {
        self.parts
            .iter()
            .map(|p| {
                p.mesh
                    .positions
                    .iter()
                    .enumerate()
                    .map(|(i, &v)| {
                        let (js, ws) = (p.joints.get(i).copied().unwrap_or_default(), p.weights.get(i).copied());
                        let ws = ws.unwrap_or([1.0, 0.0, 0.0, 0.0]);
                        let mut acc = [0.0; 3];
                        for k in 0..4 {
                            if ws[k] <= 0.0 {
                                continue;
                            }
                            let Some(m) = skinning.get(usize::from(js[k])) else { continue };
                            let q = mat4_point(m, v);
                            for a in 0..3 {
                                acc[a] += q[a] * ws[k];
                            }
                        }
                        acc
                    })
                    .collect()
            })
            .collect()
    }
}

/// The strongest joint of vertex `i`.
fn dominant(p: &SkinnedPart, i: usize) -> Option<usize> {
    let js = p.joints.get(i)?;
    let ws = p.weights.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]);
    let k = (0..4).max_by(|&a, &b| ws[a].total_cmp(&ws[b]))?;
    Some(usize::from(js[k]))
}

/// The scene material of a segment; `texture` maps a stored texture name
/// to its key, or `None` when it is not loaded.
pub fn material(m: &model::Material, texture: &mut impl FnMut(&str) -> Option<String>) -> gc_scene::Material {
    let has = |bit: u32| m.flags & bit != 0;
    let mut tex = |slot: usize| Some(m.textures[slot].as_str()).filter(|t| !t.is_empty()).and_then(&mut *texture);
    let additive = has(material_flags::ADDITIVE);
    gc_scene::Material {
        texture: tex(0),
        normal_map: if has(material_flags::BUMPMAP) { tex(1) } else { None },
        color: m.diffuse,
        transparent: has(material_flags::TRANSPARENT) && !additive,
        additive,
        alpha_mask: has(material_flags::HARD_EDGED),
        double_sided: has(material_flags::DOUBLESIDED),
        glow: has(material_flags::GLOW),
        scroll: None,
    }
}

/// Per-vertex weighted bone indices of a segment, when one of its `VBUF`s
/// carries blend weights: (skel node indices, weights) per vertex.
fn weighted_vertices(segm: Chunk<'_>, vertex_box: &model::Aabb) -> Option<Vec<([u16; 3], [f32; 3])>> {
    let mut bmap: Option<Vec<u16>> = None;
    let mut found = None;
    for c in segm.children().flatten() {
        if c.id == b"BMAP" {
            let n = c.data.get(..4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
            bmap = c.data.get(4..4 + n).map(|b| b.iter().map(|&x| u16::from(x)).collect());
        } else if c.id == b"VBUF"
            && found.is_none()
            && let Ok(h) = vbuf::header(c.data)
            && h.flags & vbuf::BONE_WEIGHTS != 0
            && h.flags & vbuf::BONE_INDICES != 0
            && let Ok(v) = vbuf::decode(c.data, vertex_box)
        {
            found = Some(v);
        }
    }
    let v = found?;
    let map = |b: u8| -> Option<u16> {
        match &bmap {
            Some(m) => m.get(usize::from(b)).copied(),
            None => Some(u16::from(b)),
        }
    };
    v.bone_indices.iter().zip(&v.bone_weights).map(|(b, w)| Some(([map(b[0])?, map(b[1])?, map(b[2])?], *w))).collect()
}

/// Build a skinned model in bind pose. `skel` is the model's own `skel`
/// (its node indices are what segments refer to), `modl` the raw chunk
/// (read for blend weights), `skeleton` the joints to bind to. Vertices
/// bound to a node the skeleton lacks go to joint 0.
pub fn build_skinned(
    m: &model::Model,
    modl: Option<Chunk<'_>>,
    skel: Option<&model::Skeleton>,
    skeleton: &Skeleton,
    texture: &mut impl FnMut(&str) -> Option<String>,
) -> SkinnedModel {
    let joint_of_node = |node: usize| -> Option<usize> {
        let name = &skel?.nodes.get(node)?.name;
        skeleton.find_hash(zero_crc(name))
    };
    let joint_of_name = |name: &str| skeleton.find(name);
    let segms: Vec<Chunk<'_>> =
        modl.map(|c| c.children().flatten().filter(|c| c.id == b"segm").collect()).unwrap_or_default();
    let mut parts = Vec::new();
    let mut hard = true;
    for (si, s) in m.segments.iter().enumerate() {
        let n = s.positions.len();
        if s.indices.is_empty() || n == 0 {
            continue;
        }
        let weighted = segms.get(si).and_then(|c| weighted_vertices(*c, &m.vertex_box)).filter(|w| w.len() == n);
        let rigid_joint = s.node.as_deref().and_then(joint_of_name);
        let mut joints = Vec::with_capacity(n);
        let mut weights = Vec::with_capacity(n);
        let mut positions = Vec::with_capacity(n);
        let mut normals = Vec::with_capacity(n);
        for i in 0..n {
            let (js, ws): ([u16; 4], [f32; 4]) = match &weighted {
                Some(w) => {
                    let (b, wt) = w[i];
                    let j = b.map(|node| joint_of_node(usize::from(node)).unwrap_or(0) as u16);
                    let wt = wt.map(|x| if x.is_finite() { x.max(0.0) } else { 0.0 });
                    let sum: f32 = wt.iter().sum();
                    let wt = if sum > 1e-6 { wt.map(|x| x / sum) } else { [1.0, 0.0, 0.0] };
                    if wt[1] > 0.0 || wt[2] > 0.0 {
                        hard = false;
                    }
                    ([j[0], j[1], j[2], 0], [wt[0], wt[1], wt[2], 0.0])
                }
                None => {
                    let j = match s.bones.get(i) {
                        Some(&node) => joint_of_node(usize::from(node)).unwrap_or(0),
                        None => rigid_joint.unwrap_or(0),
                    };
                    ([j as u16, 0, 0, 0], [1.0, 0.0, 0.0, 0.0])
                }
            };
            // Placed by the first joint (see the module docs).
            let place = skeleton.joints.get(usize::from(js[0])).map(|j| j.bind_model).unwrap_or_default();
            let bound = s.bones.get(i).is_some() || rigid_joint.is_some();
            let p = space::point(s.positions[i]);
            positions.push(if bound { place.apply(p) } else { p });
            if let Some(nrm) = s.normals.get(i) {
                let v = space::point(*nrm);
                normals.push(if bound { place.rotate(v) } else { v });
            }
            joints.push(js);
            weights.push(ws);
        }
        let mesh = gc_scene::MeshPart {
            positions,
            normals: if normals.len() == n { normals } else { Vec::new() },
            uvs: if s.uvs.len() == n { s.uvs.clone() } else { Vec::new() },
            colors: if s.colors.len() == n { s.colors.clone() } else { Vec::new() },
            indices: s.indices.as_chunks::<3>().0.iter().flat_map(|t| [t[0], t[2], t[1]]).collect(),
            material: material(&s.material, texture),
        };
        parts.push(SkinnedPart { mesh, joints, weights });
    }
    let bounds = sphere(parts.iter().flat_map(|p| p.mesh.positions.iter().copied()));
    SkinnedModel { name: m.name.clone(), parts, bounds, hard_skinned: hard }
}

/// A rigid model (a weapon) placed by its own `skel`, in scene space.
pub fn build_rigid(
    m: &model::Model,
    skel: Option<&model::Skeleton>,
    texture: &mut impl FnMut(&str) -> Option<String>,
) -> gc_scene::Model {
    let posed = m.posed(skel);
    let mut parts = Vec::new();
    for (s, p) in m.segments.iter().zip(&posed) {
        let n = p.positions.len();
        if s.indices.is_empty() || n == 0 {
            continue;
        }
        parts.push(gc_scene::MeshPart {
            positions: p.positions.iter().map(|&v| space::point(v)).collect(),
            normals: if p.normals.len() == n {
                p.normals.iter().map(|&v| space::point(v)).collect()
            } else {
                Vec::new()
            },
            uvs: if s.uvs.len() == n { s.uvs.clone() } else { Vec::new() },
            colors: if s.colors.len() == n { s.colors.clone() } else { Vec::new() },
            indices: s.indices.as_chunks::<3>().0.iter().flat_map(|t| [t[0], t[2], t[1]]).collect(),
            material: material(&s.material, texture),
        });
    }
    let bounds = sphere(parts.iter().flat_map(|p| p.positions.iter().copied()));
    gc_scene::Model { name: m.name.clone(), parts, bounds }
}

/// Bounding sphere around the box centre; zeros when empty.
pub(crate) fn sphere(points: impl Iterator<Item = Vec3> + Clone) -> [f32; 4] {
    let mut b = model::Aabb::empty();
    points.clone().for_each(|p| b.grow(p));
    if b.is_empty() {
        return [0.0; 4];
    }
    let c = b.center();
    let r = points.map(|p| (0..3).map(|i| (p[i] - c[i]).powi(2)).sum::<f32>()).fold(0.0f32, f32::max).sqrt();
    [c[0], c[1], c[2], r]
}
