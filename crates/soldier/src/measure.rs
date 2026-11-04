//! Silhouette measurements: how much of a posed soldier's visible model its
//! hitboxes cover, seen flat from the front, the side and the back.
//!
//! Both are measured on one grid of square cells in the view plane
//! ([`View`]): a cell is *mesh* when its centre lies inside a skinned
//! triangle's projection, and *hitbox* when a ray through its centre
//! along the view direction hits a capsule (the first capsule it hits
//! gives the zone). From these come the areas the hitbox fit and its
//! install tests use (`docs/design/clone-wars.md`, 5.3 and gate C21):
//!
//! - hitboxes / visible mesh (every zone together);
//! - *holes*: mesh cells no ray hits (you hit the model and nothing
//!   happens) and *phantom* cells: hitbox cells with no mesh (you hit air);
//! - the head zone's area against the visible head's (the triangles of the
//!   head's vertices, [`crate::hitbox::head_vertex_mask`]), and the share of
//!   visible-head cells whose ray hits the head zone first.
//!
//! The soldier stands at the origin facing +Z.

use std::collections::HashSet;

use crate::hitbox::{PosedHitboxes, Zone};
use crate::math::{Vec3, Xform, add, scale};
use crate::mesh::SkinnedModel;
use crate::skeleton::Skeleton;

/// A set of grid cells `(i, j)`.
pub type Cells = HashSet<(i32, i32)>;

/// Cell size of the measurements in tests and reports, metres.
pub const CELL: f32 = 0.01;

/// A direction to look at a soldier from (orthographic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum View {
    /// From in front (+Z), looking along -Z.
    Front,
    /// From its left (+X), looking along -X.
    Side,
    /// From behind (-Z), looking along +Z.
    Back,
}

impl View {
    pub const ALL: [View; 3] = [View::Front, View::Side, View::Back];

    pub fn name(self) -> &'static str {
        match self {
            View::Front => "front",
            View::Side => "side",
            View::Back => "back",
        }
    }

    /// The view-plane coordinates (u, v) of a point (v is up).
    pub fn project(self, p: Vec3) -> [f32; 2] {
        match self {
            View::Front | View::Back => [p[0], p[1]],
            View::Side => [p[2], p[1]],
        }
    }

    /// The ray through view-plane point (u, v): origin and direction.
    pub(crate) fn ray(self, u: f32, v: f32) -> (Vec3, Vec3) {
        const FAR: f32 = 10.0;
        match self {
            View::Front => ([u, v, FAR], [0.0, 0.0, -1.0]),
            View::Back => ([u, v, -FAR], [0.0, 0.0, 1.0]),
            View::Side => ([FAR, v, u], [-1.0, 0.0, 0.0]),
        }
    }
}

/// Triangles of a skinned model in a pose (model-space joint transforms),
/// each marked when at least two of its corners are marked in `mask` (one
/// flag per vertex per part; no mask marks none).
pub fn posed_triangles(
    skeleton: &Skeleton,
    model: &SkinnedModel,
    model_pose: &[Xform],
    mask: Option<&[Vec<bool>]>,
) -> Vec<([Vec3; 3], bool)> {
    let skin = skeleton.skinning_matrices(model_pose);
    let pos = model.skin_positions(&skin);
    let mut out = Vec::new();
    for (k, (p, ps)) in model.parts.iter().zip(&pos).enumerate() {
        for t in p.mesh.indices.as_chunks::<3>().0 {
            let marked = mask.is_some_and(|m| {
                t.iter().filter(|&&i| m.get(k).and_then(|f| f.get(i as usize)) == Some(&true)).count() >= 2
            });
            out.push(([ps[t[0] as usize], ps[t[1] as usize], ps[t[2] as usize]], marked));
        }
    }
    out
}

impl View {
    /// How near a point is to the viewer (larger is nearer).
    fn nearness(self, p: Vec3) -> f32 {
        match self {
            View::Front => p[2],
            View::Back => -p[2],
            View::Side => p[0],
        }
    }
}

/// The cells (i, j) of a grid of `cell` metres whose centres
/// `((i + 0.5) * cell, (j + 0.5) * cell)` lie inside the projection of a
/// triangle, and those of them where the nearest triangle is a marked one
/// (what the viewer sees of the marked part, in front of everything else).
pub fn raster(tris: &[([Vec3; 3], bool)], view: View, cell: f32) -> (Cells, Cells) {
    let mut nearest: std::collections::HashMap<(i32, i32), (f32, bool)> = std::collections::HashMap::new();
    for (t, marked) in tris {
        let p = t.map(|v| view.project(v));
        let w = t.map(|v| view.nearness(v));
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
        for i in (lo[0] / cell).floor() as i32 - 1..=(hi[0] / cell).ceil() as i32 {
            for j in (lo[1] / cell).floor() as i32 - 1..=(hi[1] / cell).ceil() as i32 {
                let (x, y) = ((i as f32 + 0.5) * cell, (j as f32 + 0.5) * cell);
                let e = |a: [f32; 2], b: [f32; 2]| (b[0] - a[0]) * (y - a[1]) - (x - a[0]) * (b[1] - a[1]);
                let (e0, e1, e2) = (e(p[1], p[2]), e(p[2], p[0]), e(p[0], p[1]));
                if (e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0) || (e0 <= 0.0 && e1 <= 0.0 && e2 <= 0.0) {
                    // Barycentric weights of the corners: e0 for corner 0...
                    let depth = (e0 * w[0] + e1 * w[1] + e2 * w[2]) / area;
                    let slot = nearest.entry((i, j)).or_insert((f32::NEG_INFINITY, false));
                    if depth > slot.0 {
                        *slot = (depth, *marked);
                    }
                }
            }
        }
    }
    let all = nearest.keys().copied().collect();
    let marked = nearest.iter().filter(|(_, v)| v.1).map(|(k, _)| *k).collect();
    (all, marked)
}

/// Areas of one view, square metres.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ViewAreas {
    /// The visible model.
    pub mesh: f32,
    /// Every cell a hitbox ray hits, by the zone it hits first.
    pub head: f32,
    pub torso: f32,
    pub limb: f32,
    /// Mesh cells no ray hits.
    pub holes: f32,
    /// Hitbox cells with no mesh.
    pub phantom: f32,
    /// The visible head: cells where the nearest triangle is a head
    /// triangle (two or three corners head vertices).
    pub visible_head: f32,
    /// Share of visible-head cells whose ray hits the head zone first.
    pub head_rays_on_head: f32,
}

impl ViewAreas {
    /// Every zone together.
    pub fn hitboxes(&self) -> f32 {
        self.head + self.torso + self.limb
    }

    /// Hitboxes over the visible mesh.
    pub fn ratio(&self) -> f32 {
        self.hitboxes() / self.mesh.max(1e-9)
    }

    /// The head zone over the visible head.
    pub fn head_ratio(&self) -> f32 {
        self.head / self.visible_head.max(1e-9)
    }
}

/// The silhouettes of one pose: per view, the mesh cells and the visible
/// head cells.
#[derive(Debug, Clone)]
pub struct PoseSilhouette {
    pub cell: f32,
    pub views: Vec<(View, Cells, Cells)>,
}

impl PoseSilhouette {
    /// Rasterize `tris` (the model, head triangles marked) for `views`.
    pub fn new(tris: &[([Vec3; 3], bool)], views: &[View], cell: f32) -> PoseSilhouette {
        let views = views
            .iter()
            .map(|&v| {
                let (mesh, head) = raster(tris, v, cell);
                (v, mesh, head)
            })
            .collect();
        PoseSilhouette { cell, views }
    }

    /// Measure `hitboxes` (posed at the origin like the mesh) against the
    /// silhouettes.
    pub fn measure(&self, hitboxes: &PosedHitboxes) -> Vec<(View, ViewAreas)> {
        self.views.iter().map(|(v, mesh, head)| (*v, measure_view(hitboxes, mesh, head, *v, self.cell))).collect()
    }
}

/// [`ViewAreas`] of one view.
pub fn measure_view(
    hitboxes: &PosedHitboxes,
    mesh: &HashSet<(i32, i32)>,
    visible_head: &HashSet<(i32, i32)>,
    view: View,
    cell: f32,
) -> ViewAreas {
    // The cells to cast: the mesh's and the hitboxes' bounds.
    let [cx, cy, cz, r] = hitboxes.bounds;
    let c = view.project([cx, cy, cz]);
    let (mut lo, mut hi) = ([c[0] - r, c[1] - r], [c[0] + r, c[1] + r]);
    for &(i, j) in mesh {
        let (u, v) = ((i as f32 + 0.5) * cell, (j as f32 + 0.5) * cell);
        lo = [lo[0].min(u), lo[1].min(v)];
        hi = [hi[0].max(u), hi[1].max(v)];
    }
    let (mut n_head, mut n_torso, mut n_limb, mut holes, mut phantom, mut head_on_head) = (0, 0, 0, 0, 0, 0);
    for i in (lo[0] / cell).floor() as i32 - 1..=(hi[0] / cell).ceil() as i32 {
        for j in (lo[1] / cell).floor() as i32 - 1..=(hi[1] / cell).ceil() as i32 {
            let (u, v) = ((i as f32 + 0.5) * cell, (j as f32 + 0.5) * cell);
            let (o, d) = view.ray(u, v);
            let zone = hitboxes.raycast(o, d, 20.0).map(|h| h.zone);
            let in_mesh = mesh.contains(&(i, j));
            match zone {
                Some(Zone::Head) => n_head += 1,
                Some(Zone::Torso) => n_torso += 1,
                Some(Zone::Limb) => n_limb += 1,
                None => {}
            }
            if zone.is_some() && !in_mesh {
                phantom += 1;
            }
            if zone.is_none() && in_mesh {
                holes += 1;
            }
            if zone == Some(Zone::Head) && visible_head.contains(&(i, j)) {
                head_on_head += 1;
            }
        }
    }
    let a = |n: usize| n as f32 * cell * cell;
    ViewAreas {
        mesh: a(mesh.len()),
        head: a(n_head),
        torso: a(n_torso),
        limb: a(n_limb),
        holes: a(holes),
        phantom: a(phantom),
        visible_head: a(visible_head.len()),
        head_rays_on_head: if visible_head.is_empty() { 1.0 } else { head_on_head as f32 / visible_head.len() as f32 },
    }
}

/// The centre of the bounding box of a set of triangles, or `None` for no
/// triangles.
pub fn centre(tris: &[[Vec3; 3]]) -> Option<Vec3> {
    let mut corners = tris.iter().flatten();
    let first = *corners.next()?;
    let (lo, hi) = corners.fold((first, first), |(lo, hi), p| {
        (std::array::from_fn(|k| lo[k].min(p[k])), std::array::from_fn(|k| hi[k].max(p[k])))
    });
    Some(scale(add(lo, hi), 0.5))
}

/// One pose's measurements of a soldier.
#[derive(Debug, Clone)]
pub struct PoseMeasure {
    /// `idle`, `aim`, `run`, `run_b`, `crouch` ([`crate::hitbox::fit_poses`]).
    pub pose: &'static str,
    pub views: Vec<(View, ViewAreas)>,
    /// Distance from the head capsule's centre to the visible head's
    /// ([`centre`]), metres; `None` without a head capsule or head.
    pub head_centre_error: Option<f32>,
}

/// Measure a soldier's hitboxes against its model in every pose of
/// [`crate::hitbox::fit_poses`] (crouched included), from every view, on a
/// grid of `cell` metres. The visible head is [`head_vertex_mask`]'s.
///
/// [`head_vertex_mask`]: crate::hitbox::head_vertex_mask
pub fn measure_soldier(
    rig: &crate::animator::ThirdPersonRig,
    model: &SkinnedModel,
    hitboxes: &crate::hitbox::HitboxRig,
    cell: f32,
) -> Vec<PoseMeasure> {
    let mask = crate::hitbox::head_vertex_mask(&rig.skeleton, model);
    crate::hitbox::fit_poses(rig, true)
        .into_iter()
        .map(|(pose, model_pose)| {
            let tris = posed_triangles(&rig.skeleton, model, &model_pose, Some(&mask));
            let head: Vec<[Vec3; 3]> = tris.iter().filter(|t| t.1).map(|t| t.0).collect();
            let posed = hitboxes.pose(&model_pose, &Xform::default());
            let views = PoseSilhouette::new(&tris, &View::ALL, cell).measure(&posed);
            let capsule = posed.capsules.iter().find(|c| c.zone == Zone::Head);
            let head_centre_error = match (capsule, centre(&head)) {
                (Some(c), Some(v)) => Some(crate::math::length(crate::math::sub(scale(add(c.a, c.b), 0.5), v))),
                _ => None,
            };
            PoseMeasure { pose, views, head_centre_error }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hitbox::WorldCapsule;

    fn square(x0: f32, y0: f32, x1: f32, y1: f32, z: f32) -> Vec<[Vec3; 3]> {
        vec![[[x0, y0, z], [x1, y0, z], [x1, y1, z]], [[x0, y0, z], [x1, y1, z], [x0, y1, z]]]
    }

    #[test]
    fn a_capsule_over_a_square() {
        // A 0.2 x 0.4 m square in the XY plane and a capsule just inside it.
        let tris: Vec<([Vec3; 3], bool)> = square(-0.1, 1.0, 0.1, 1.4, 0.0).into_iter().map(|t| (t, false)).collect();
        let cap = WorldCapsule {
            a: [0.0, 1.1, 0.0],
            b: [0.0, 1.3, 0.0],
            radius: 0.1,
            zone: Zone::Torso,
            damage_multiplier: 1.0,
            joint: 0,
        };
        let posed = PosedHitboxes { capsules: vec![cap], bounds: [0.0, 1.2, 0.0, 0.2] };
        let s = PoseSilhouette::new(&tris, &View::ALL, CELL);
        let m = s.measure(&posed);
        let front = m[0].1;
        assert!((front.mesh - 0.08).abs() < 0.002, "{front:?}");
        // The capsule is the square less its rounded corners: 0.2 * 0.2 + pi * 0.01.
        let cap_area = 0.04 + std::f32::consts::PI * 0.01;
        assert!((front.hitboxes() - cap_area).abs() < 0.002, "{front:?}");
        assert!((front.holes - (0.08 - cap_area)).abs() < 0.002 && front.phantom < 1e-6, "{front:?}");
        // Seen from the side the square is a line: next to no mesh, all phantom.
        let side = m[1].1;
        assert!(side.mesh < 0.005 && side.phantom > 0.05, "{side:?}");
        assert_eq!(m[2].1.hitboxes(), front.hitboxes());
    }
}

#[cfg(test)]
mod depth_tests {
    use super::*;

    #[test]
    fn the_nearest_triangle_wins() {
        // A marked square at z = 0 behind an unmarked one at z = 0.5 that
        // covers its left half.
        let quad = |x0: f32, x1: f32, z: f32, m: bool| {
            vec![([[x0, 0.0, z], [x1, 0.0, z], [x1, 1.0, z]], m), ([[x0, 0.0, z], [x1, 1.0, z], [x0, 1.0, z]], m)]
        };
        let mut tris = quad(0.0, 1.0, 0.0, true);
        tris.extend(quad(0.0, 0.5, 0.5, false));
        let (all, marked) = raster(&tris, View::Front, 0.1);
        assert_eq!(all.len(), 100);
        assert_eq!(marked.len(), 50, "the front half hides the marked one");
        // From behind the marked square is nearest everywhere.
        let (_, marked) = raster(&tris, View::Back, 0.1);
        assert_eq!(marked.len(), 100);
    }
}
