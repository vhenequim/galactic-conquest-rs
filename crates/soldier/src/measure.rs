//! Silhouette measurements: how much of a posed soldier's visible model its
//! hitboxes cover, seen flat from the front, the sides and the back.
//!
//! Both are measured on one grid of square cells in the view plane
//! ([`View`]): a cell is *mesh* when its centre lies inside a skinned
//! triangle's projection, and the nearest such triangle says which zone of
//! the body the viewer sees there (head, torso, limb, or gear such as a
//! pack: [`crate::hitbox::zone_labels`]). A cell is *hitbox* when a ray
//! through its centre along the view direction hits a capsule, and the
//! first capsule it hits gives the zone the shot counts as. From these come
//! the areas the hitbox fit and its install tests use
//! (`docs/design/clone-wars.md`, 5.3 and gate C21):
//!
//! - hitboxes / visible mesh (every zone together), and per zone: the
//!   zone's hitbox area over the area of the body the viewer sees as that
//!   zone;
//! - *holes*: mesh cells no ray hits (you hit the model and nothing
//!   happens), in all and per zone, and *phantom* cells: hitbox cells with
//!   no mesh (you hit air);
//! - misplaced zones: visible limb that counts as torso and the reverse,
//!   and head zone over the body or over air;
//! - the head zone's area against the visible head's (the triangles of the
//!   vertices skinned to the head), and the share of visible-head cells
//!   whose ray hits the head zone first.
//!
//! The soldier stands at the origin facing +Z; its left is +X.

use std::collections::{HashMap, HashSet};

use crate::hitbox::{PosedHitboxes, Zone};
use crate::math::{Vec3, Xform, add, scale};
use crate::mesh::SkinnedModel;
use crate::skeleton::Skeleton;

/// A set of grid cells `(i, j)`.
pub type Cells = HashSet<(i32, i32)>;

/// Grid cells and the label of the nearest triangle in each.
pub type LabelledCells = HashMap<(i32, i32), Label>;

/// What a vertex, triangle or cell is part of: [`GEAR`] (model with no
/// zone: packs, antennas) or a zone ([`label_of`]).
pub type Label = u8;
pub const GEAR: Label = 0;
pub const HEAD: Label = 1;
pub const TORSO: Label = 2;
pub const LIMB: Label = 3;

/// The label of a zone.
pub fn label_of(zone: Zone) -> Label {
    match zone {
        Zone::Head => HEAD,
        Zone::Torso => TORSO,
        Zone::Limb => LIMB,
    }
}

/// Cell size of the measurements in tests and reports, metres.
pub const CELL: f32 = 0.01;

/// A direction to look at a soldier from (orthographic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum View {
    /// From in front (+Z), looking along -Z.
    Front,
    /// From 45 degrees to its front left (+X +Z).
    FrontLeft,
    /// From its left (+X), looking along -X.
    Side,
    /// From 45 degrees to its back left (+X -Z).
    BackLeft,
    /// From behind (-Z), looking along +Z.
    Back,
}

impl View {
    /// Front, side and back.
    pub const ALL: [View; 3] = [View::Front, View::Side, View::Back];
    /// Every 45 degrees from the front round the left to the back (the
    /// right side mirrors the left).
    pub const AROUND: [View; 5] = [View::Front, View::FrontLeft, View::Side, View::BackLeft, View::Back];

    pub fn name(self) -> &'static str {
        match self {
            View::Front => "front",
            View::FrontLeft => "45",
            View::Side => "side",
            View::BackLeft => "135",
            View::Back => "back",
        }
    }

    /// The viewer's direction from the soldier (horizontal, unit) and the
    /// view plane's horizontal axis, for the oblique views.
    fn oblique(self) -> Option<(Vec3, Vec3)> {
        let s = std::f32::consts::FRAC_1_SQRT_2;
        match self {
            View::FrontLeft => Some(([s, 0.0, s], [s, 0.0, -s])),
            View::BackLeft => Some(([s, 0.0, -s], [-s, 0.0, -s])),
            _ => None,
        }
    }

    /// The view-plane coordinates (u, v) of a point (v is up).
    pub fn project(self, p: Vec3) -> [f32; 2] {
        if let Some((_, u)) = self.oblique() {
            return [p[0] * u[0] + p[2] * u[2], p[1]];
        }
        match self {
            View::Side => [p[2], p[1]],
            _ => [p[0], p[1]],
        }
    }

    /// The ray through view-plane point (u, v): origin and direction.
    pub(crate) fn ray(self, u: f32, v: f32) -> (Vec3, Vec3) {
        const FAR: f32 = 10.0;
        if let Some((d, a)) = self.oblique() {
            let o = [a[0] * u + d[0] * FAR, v, a[2] * u + d[2] * FAR];
            return (o, [-d[0], 0.0, -d[2]]);
        }
        match self {
            View::Back => ([u, v, -FAR], [0.0, 0.0, 1.0]),
            View::Side => ([FAR, v, u], [-1.0, 0.0, 0.0]),
            _ => ([u, v, FAR], [0.0, 0.0, -1.0]),
        }
    }

    /// How near a point is to the viewer (larger is nearer).
    fn nearness(self, p: Vec3) -> f32 {
        if let Some((d, _)) = self.oblique() {
            return p[0] * d[0] + p[2] * d[2];
        }
        match self {
            View::Back => -p[2],
            View::Side => p[0],
            _ => p[2],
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
    let labels: Vec<Vec<Label>> = match mask {
        Some(m) => m.iter().map(|f| f.iter().map(|&b| Label::from(b)).collect()).collect(),
        None => Vec::new(),
    };
    posed_triangles_labelled(skeleton, model, model_pose, &labels).into_iter().map(|(t, l)| (t, l == 1)).collect()
}

/// Triangles of a skinned model in a pose, each with the label two or three
/// of its corners share in `labels` (one per vertex per part), or its
/// first corner's when all three differ ([`GEAR`] for vertices `labels`
/// lacks).
pub fn posed_triangles_labelled(
    skeleton: &Skeleton,
    model: &SkinnedModel,
    model_pose: &[Xform],
    labels: &[Vec<Label>],
) -> Vec<([Vec3; 3], Label)> {
    let skin = skeleton.skinning_matrices(model_pose);
    let pos = model.skin_positions(&skin);
    let mut out = Vec::new();
    for (k, (p, ps)) in model.parts.iter().zip(&pos).enumerate() {
        for t in p.mesh.indices.as_chunks::<3>().0 {
            let l = t.map(|i| labels.get(k).and_then(|f| f.get(i as usize)).copied().unwrap_or(GEAR));
            let label = if l[1] == l[2] { l[1] } else { l[0] };
            out.push(([ps[t[0] as usize], ps[t[1] as usize], ps[t[2] as usize]], label));
        }
    }
    out
}

/// The cells (i, j) of a grid of `cell` metres whose centres
/// `((i + 0.5) * cell, (j + 0.5) * cell)` lie inside the projection of a
/// triangle, each with the label of the nearest such triangle (what the
/// viewer sees there).
pub fn raster_labels(tris: &[([Vec3; 3], Label)], view: View, cell: f32) -> LabelledCells {
    let mut nearest: HashMap<(i32, i32), (f32, Label)> = HashMap::new();
    for (t, label) in tris {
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
                    let slot = nearest.entry((i, j)).or_insert((f32::NEG_INFINITY, GEAR));
                    if depth > slot.0 {
                        *slot = (depth, *label);
                    }
                }
            }
        }
    }
    nearest.into_iter().map(|(k, v)| (k, v.1)).collect()
}

/// [`raster_labels`] for marked and unmarked triangles: every mesh cell,
/// and the cells where the nearest triangle is a marked one (what the
/// viewer sees of the marked part, in front of everything else).
pub fn raster(tris: &[([Vec3; 3], bool)], view: View, cell: f32) -> (Cells, Cells) {
    let labelled: Vec<([Vec3; 3], Label)> = tris.iter().map(|&(t, m)| (t, Label::from(m))).collect();
    let cells = raster_labels(&labelled, view, cell);
    let all = cells.keys().copied().collect();
    let marked = cells.iter().filter(|(_, l)| **l == 1).map(|(k, _)| *k).collect();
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
    /// The visible body by zone: cells whose nearest triangle is a head,
    /// torso or limb triangle (the rest of the mesh is gear).
    pub visible_head: f32,
    pub visible_torso: f32,
    pub visible_limb: f32,
    /// Holes in each visible zone.
    pub head_holes: f32,
    pub torso_holes: f32,
    pub limb_holes: f32,
    /// Visible limb whose ray hits the torso zone first, and the reverse.
    pub limb_as_torso: f32,
    pub torso_as_limb: f32,
    /// Head-zone cells over visible model that is not head (torso, limb or
    /// gear), and over no model at all.
    pub head_on_body: f32,
    pub head_on_air: f32,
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

    /// Holes over the visible mesh.
    pub fn hole_share(&self) -> f32 {
        self.holes / self.mesh.max(1e-9)
    }

    /// Holes in the visible limbs over the visible limbs.
    pub fn limb_hole_share(&self) -> f32 {
        self.limb_holes / self.visible_limb.max(1e-9)
    }

    /// Holes in the visible torso over the visible torso.
    pub fn torso_hole_share(&self) -> f32 {
        self.torso_holes / self.visible_torso.max(1e-9)
    }

    /// Visible limb that counts as torso, over the visible limbs.
    pub fn limb_as_torso_share(&self) -> f32 {
        self.limb_as_torso / self.visible_limb.max(1e-9)
    }

    /// Head zone over model that is not head, over the head zone.
    pub fn head_on_body_share(&self) -> f32 {
        self.head_on_body / self.head.max(1e-9)
    }
}

/// The silhouettes of one pose: per view, the mesh cells with what the
/// viewer sees in each.
#[derive(Debug, Clone)]
pub struct PoseSilhouette {
    pub cell: f32,
    pub views: Vec<(View, LabelledCells)>,
}

impl PoseSilhouette {
    /// Rasterize `tris` (the model, labelled) for `views`.
    pub fn new(tris: &[([Vec3; 3], Label)], views: &[View], cell: f32) -> PoseSilhouette {
        let views = views.iter().map(|&v| (v, raster_labels(tris, v, cell))).collect();
        PoseSilhouette { cell, views }
    }

    /// Measure `hitboxes` (posed at the origin like the mesh) against the
    /// silhouettes.
    pub fn measure(&self, hitboxes: &PosedHitboxes) -> Vec<(View, ViewAreas)> {
        self.views.iter().map(|(v, cells)| (*v, measure_view(hitboxes, cells, *v, self.cell))).collect()
    }
}

/// [`ViewAreas`] of one view.
pub fn measure_view(hitboxes: &PosedHitboxes, cells: &LabelledCells, view: View, cell: f32) -> ViewAreas {
    // The cells to cast: the mesh's and the hitboxes' bounds.
    let [cx, cy, cz, r] = hitboxes.bounds;
    let c = view.project([cx, cy, cz]);
    let (mut lo, mut hi) = ([c[0] - r, c[1] - r], [c[0] + r, c[1] + r]);
    for &(i, j) in cells.keys() {
        let (u, v) = ((i as f32 + 0.5) * cell, (j as f32 + 0.5) * cell);
        lo = [lo[0].min(u), lo[1].min(v)];
        hi = [hi[0].max(u), hi[1].max(v)];
    }
    // Counts by (first zone hit or none, label seen or no mesh).
    let mut n = [[0usize; 5]; 4];
    let slot = |z: Option<Zone>| z.map_or(0, |z| label_of(z) as usize);
    for i in (lo[0] / cell).floor() as i32 - 1..=(hi[0] / cell).ceil() as i32 {
        for j in (lo[1] / cell).floor() as i32 - 1..=(hi[1] / cell).ceil() as i32 {
            let (u, v) = ((i as f32 + 0.5) * cell, (j as f32 + 0.5) * cell);
            let (o, d) = view.ray(u, v);
            let zone = hitboxes.raycast(o, d, 20.0).map(|h| h.zone);
            let seen = cells.get(&(i, j)).map_or(4, |&l| l as usize);
            n[slot(zone)][seen] += 1;
        }
    }
    let a = |k: usize| k as f32 * cell * cell;
    let zone = |z: usize| n[z].iter().sum::<usize>();
    let seen = |l: usize| (0..4).map(|z| n[z][l]).sum::<usize>();
    let visible_head = seen(HEAD as usize);
    let (h, t, l) = (HEAD as usize, TORSO as usize, LIMB as usize);
    ViewAreas {
        mesh: a(cells.len()),
        head: a(zone(h)),
        torso: a(zone(t)),
        limb: a(zone(l)),
        holes: a(n[0][..4].iter().sum()),
        phantom: a(n[1][4] + n[2][4] + n[3][4]),
        visible_head: a(visible_head),
        visible_torso: a(seen(t)),
        visible_limb: a(seen(l)),
        head_holes: a(n[0][h]),
        torso_holes: a(n[0][t]),
        limb_holes: a(n[0][l]),
        limb_as_torso: a(n[t][l]),
        torso_as_limb: a(n[l][t]),
        head_on_body: a(n[h][GEAR as usize] + n[h][t] + n[h][l]),
        head_on_air: a(n[h][4]),
        head_rays_on_head: if visible_head == 0 { 1.0 } else { n[h][h] as f32 / visible_head as f32 },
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
    /// Distance from the head capsules' centre (the mean of their centres)
    /// to the visible head's ([`centre`]), metres; `None` without a head
    /// capsule or head.
    pub head_centre_error: Option<f32>,
}

impl PoseMeasure {
    /// The areas of one view.
    pub fn view(&self, view: View) -> Option<&ViewAreas> {
        self.views.iter().find(|v| v.0 == view).map(|v| &v.1)
    }
}

/// Measure a soldier's hitboxes against its model in every pose of
/// [`crate::hitbox::fit_poses`] (crouched included), from every view of
/// [`View::AROUND`], on a grid of `cell` metres. What the viewer sees is
/// [`crate::hitbox::zone_labels`]': the visible head is every vertex
/// skinned to the head.
pub fn measure_soldier(
    rig: &crate::animator::ThirdPersonRig,
    model: &SkinnedModel,
    hitboxes: &crate::hitbox::HitboxRig,
    cell: f32,
) -> Vec<PoseMeasure> {
    let labels = crate::hitbox::zone_labels(&rig.skeleton, model);
    crate::hitbox::fit_poses(rig, true)
        .into_iter()
        .map(|(pose, model_pose)| {
            let tris = posed_triangles_labelled(&rig.skeleton, model, &model_pose, &labels);
            let head: Vec<[Vec3; 3]> = tris.iter().filter(|t| t.1 == HEAD).map(|t| t.0).collect();
            let posed = hitboxes.pose(&model_pose, &Xform::default());
            let views = PoseSilhouette::new(&tris, &View::AROUND, cell).measure(&posed);
            let heads: Vec<Vec3> =
                posed.capsules.iter().filter(|c| c.zone == Zone::Head).map(|c| scale(add(c.a, c.b), 0.5)).collect();
            let at = (!heads.is_empty())
                .then(|| scale(heads.iter().fold([0.0; 3], |s, &c| add(s, c)), 1.0 / heads.len() as f32));
            let head_centre_error = match (at, centre(&head)) {
                (Some(c), Some(v)) => Some(crate::math::length(crate::math::sub(c, v))),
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
        // A 0.2 x 0.4 m square of torso in the XY plane and a capsule just
        // inside it.
        let tris: Vec<([Vec3; 3], Label)> = square(-0.1, 1.0, 0.1, 1.4, 0.0).into_iter().map(|t| (t, TORSO)).collect();
        let cap = WorldCapsule {
            a: [0.0, 1.1, 0.0],
            b: [0.0, 1.3, 0.0],
            radius: 0.1,
            zone: Zone::Torso,
            damage_multiplier: 1.0,
            joint: 0,
        };
        let posed = PosedHitboxes { capsules: vec![cap], bounds: [0.0, 1.2, 0.0, 0.2] };
        let s = PoseSilhouette::new(&tris, &View::AROUND, CELL);
        let m = s.measure(&posed);
        let front = m[0].1;
        assert!((front.mesh - 0.08).abs() < 0.002, "{front:?}");
        // The capsule is the square less its rounded corners: 0.2 * 0.2 + pi * 0.01.
        let cap_area = 0.04 + std::f32::consts::PI * 0.01;
        assert!((front.hitboxes() - cap_area).abs() < 0.002, "{front:?}");
        assert!((front.holes - (0.08 - cap_area)).abs() < 0.002 && front.phantom < 1e-6, "{front:?}");
        assert_eq!((front.visible_torso, front.torso_holes), (front.mesh, front.holes));
        assert_eq!((front.visible_head, front.head_rays_on_head), (0.0, 1.0));
        // From 45 degrees the square is 0.71 as wide; the capsule is not.
        let oblique = m[1].1;
        assert!((oblique.mesh - 0.08 * std::f32::consts::FRAC_1_SQRT_2).abs() < 0.003, "{oblique:?}");
        assert!((oblique.hitboxes() - cap_area).abs() < 0.003, "{oblique:?}");
        // Seen from the side the square is a line: next to no mesh, all phantom.
        let side = m[2].1;
        assert!(side.mesh < 0.005 && side.phantom > 0.05, "{side:?}");
        assert_eq!(m[4].1.hitboxes(), front.hitboxes());
        assert_eq!(m[3].1.hitboxes(), oblique.hitboxes());
    }

    #[test]
    fn zones_seen_and_hit_are_counted_apart() {
        // A head square above a limb square; a head capsule over both.
        let mut tris: Vec<([Vec3; 3], Label)> =
            square(-0.1, 1.6, 0.1, 1.8, 0.0).into_iter().map(|t| (t, HEAD)).collect();
        tris.extend(square(-0.1, 1.4, 0.1, 1.6, 0.0).into_iter().map(|t| (t, LIMB)));
        let cap = WorldCapsule {
            a: [0.0, 1.6, 0.0],
            b: [0.0, 1.6, 0.0],
            radius: 0.1,
            zone: Zone::Head,
            damage_multiplier: 2.0,
            joint: 0,
        };
        let posed = PosedHitboxes { capsules: vec![cap], bounds: [0.0, 1.6, 0.0, 0.1] };
        let cells = raster_labels(&tris, View::Front, CELL);
        let x = measure_view(&posed, &cells, View::Front, CELL);
        let half_disc = std::f32::consts::PI * 0.01 / 2.0;
        assert!((x.visible_head - 0.04).abs() < 0.001 && (x.visible_limb - 0.04).abs() < 0.001, "{x:?}");
        assert!((x.head - 2.0 * half_disc).abs() < 0.002, "{x:?}");
        assert!((x.head_on_body - half_disc).abs() < 0.002, "{x:?}");
        assert!((x.head_rays_on_head - half_disc / 0.04).abs() < 0.02, "{x:?}");
        assert!((x.limb_holes - (0.04 - half_disc)).abs() < 0.002, "{x:?}");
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
        // From 45 degrees front left (+X), the near square hides less.
        let (_, marked) = raster(&tris, View::FrontLeft, 0.1);
        assert!(marked.len() > 30 && marked.len() < 100, "{}", marked.len());
    }
}
