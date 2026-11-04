//! The navgrid: 0.5 m columns over the play area, each holding up to
//! `max_floors` walkable floors ("cells"), tested against the
//! [`SceneWorld`] with the controller's own capsule.
//!
//! A cell is a floor surface (normal within the walkable slope) where the
//! soldier's capsule, lifted by the step height and widened by 2 cm, fits
//! standing or crouched. That erodes every wall by the soldier radius, so a
//! straight move between two neighbouring cells never crosses a wall.
//! Cells link to their 8 neighbours when the height step is at most the
//! step height (diagonals only when both orthogonal moves exist), and by
//! one-way off-mesh links: drops off ledges, mantles onto them, and the AI
//! graph's jump links. Components not connected both ways to the main one
//! (sealed interiors, closed roofs, ledges reached only by a long fall)
//! are dropped. Cells inside soldier AI barriers are kept with a higher
//! path cost, and cells in death regions or outside the play area are
//! left out.

use battle_scene::{Barrier, BattleScene, RegionKind, Volume};
use battle_sim::SceneWorld;
use battle_sim::collide::{Body, RayHit};
use glam::Vec3;
use rayon::prelude::*;

use crate::{NavConfig, StepKind};

/// No neighbour in that direction.
pub(crate) const NONE: u8 = u8::MAX;
/// The standing capsule fits.
pub(crate) const STAND: u8 = 1;
/// Only the crouched capsule fits.
pub(crate) const CROUCH: u8 = 2;
/// The cell has outgoing off-mesh links.
pub(crate) const HAS_OFF: u8 = 4;
/// The cell has incoming off-mesh links.
pub(crate) const HAS_OFF_IN: u8 = 8;
/// A corridor node sits on the cell.
pub(crate) const NODE: u8 = 16;
/// Inside a soldier AI barrier: walkable at a higher cost.
pub(crate) const BARRIER: u8 = 32;
/// Path cost multiplier inside soldier barriers.
pub(crate) const BARRIER_COST: f32 = 2.0;

/// Neighbour directions in cells (x, z): four orthogonal, then four diagonal.
pub(crate) const DIRS: [(i32, i32); 8] = [(1, 0), (0, 1), (-1, 0), (0, -1), (1, 1), (-1, 1), (-1, -1), (1, -1)];
/// The orthogonal directions on either side of each diagonal.
const DIAG_ORTHO: [(usize, usize); 4] = [(0, 1), (1, 2), (2, 3), (3, 0)];

/// A one-way off-mesh step between two cells.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct OffLink {
    pub from: u32,
    pub to: u32,
    pub kind: StepKind,
    /// Path cost, metres.
    pub cost: f32,
}

/// The navgrid.
#[derive(Debug, Clone, Default)]
pub(crate) struct Grid {
    pub nx: usize,
    pub nz: usize,
    /// World x, z of the grid's corner.
    pub x0: f32,
    pub z0: f32,
    pub cell: f32,
    pub step: f32,
    /// First cell of each column (`nx * nz + 1` entries).
    pub col_start: Vec<u32>,
    /// The column of each cell.
    pub col_of: Vec<u32>,
    /// Floor height of each cell.
    pub y: Vec<f32>,
    pub flags: Vec<u8>,
    /// Per cell and direction: the layer in the neighbouring column, or [`NONE`].
    pub nbr: Vec<[u8; 8]>,
    /// Component of each cell.
    pub comp: Vec<u16>,
    pub comp_count: usize,
    /// Per component, a bit set of the components reachable from it.
    pub reach: Vec<u64>,
    /// Off-mesh links sorted by (from, to).
    pub off: Vec<OffLink>,
    /// Indices into `off` sorted by (to, from).
    pub off_in: Vec<u32>,
}

impl Grid {
    pub fn len(&self) -> usize {
        self.y.len()
    }

    /// The column at world x, z.
    pub fn col_at(&self, x: f32, z: f32) -> Option<usize> {
        let fx = ((x - self.x0) / self.cell).floor();
        let fz = ((z - self.z0) / self.cell).floor();
        if fx < 0.0 || fz < 0.0 || fx >= self.nx as f32 || fz >= self.nz as f32 {
            return None;
        }
        Some(fz as usize * self.nx + fx as usize)
    }

    /// Column coordinates.
    pub fn col_xz(&self, col: usize) -> (i32, i32) {
        ((col % self.nx) as i32, (col / self.nx) as i32)
    }

    pub fn col_index(&self, ix: i32, iz: i32) -> Option<usize> {
        (ix >= 0 && iz >= 0 && (ix as usize) < self.nx && (iz as usize) < self.nz)
            .then(|| iz as usize * self.nx + ix as usize)
    }

    /// The centre of a column, at height 0.
    pub fn col_centre(&self, col: usize) -> (f32, f32) {
        let (ix, iz) = self.col_xz(col);
        (self.x0 + (ix as f32 + 0.5) * self.cell, self.z0 + (iz as f32 + 0.5) * self.cell)
    }

    /// The cell's centre on its floor.
    pub fn pos(&self, cell: u32) -> Vec3 {
        let (x, z) = self.col_centre(self.col_of[cell as usize] as usize);
        Vec3::new(x, self.y[cell as usize], z)
    }

    pub fn layers(&self, col: usize) -> std::ops::Range<u32> {
        self.col_start[col]..self.col_start[col + 1]
    }

    /// The walk neighbour of `cell` in direction `d`.
    pub fn neighbour(&self, cell: u32, d: usize) -> Option<u32> {
        let l = self.nbr[cell as usize][d];
        if l == NONE {
            return None;
        }
        let (ix, iz) = self.col_xz(self.col_of[cell as usize] as usize);
        let col = self.col_index(ix + DIRS[d].0, iz + DIRS[d].1)?;
        Some(self.col_start[col] + l as u32)
    }

    /// The direction from `a` to the neighbouring column of `b`, if adjacent.
    pub fn dir_between(&self, a: u32, b: u32) -> Option<usize> {
        let (ax, az) = self.col_xz(self.col_of[a as usize] as usize);
        let (bx, bz) = self.col_xz(self.col_of[b as usize] as usize);
        DIRS.iter().position(|&d| d == (bx - ax, bz - az))
    }

    /// Off-mesh links leaving `cell`.
    pub fn offs_from(&self, cell: u32) -> &[OffLink] {
        if self.flags[cell as usize] & HAS_OFF == 0 {
            return &[];
        }
        let lo = self.off.partition_point(|o| o.from < cell);
        let hi = self.off.partition_point(|o| o.from <= cell);
        &self.off[lo..hi]
    }

    /// Off-mesh links arriving at `cell`.
    pub fn offs_into(&self, cell: u32) -> impl Iterator<Item = &OffLink> + '_ {
        let (lo, hi) = if self.flags[cell as usize] & HAS_OFF_IN == 0 {
            (0, 0)
        } else {
            (
                self.off_in.partition_point(|&i| self.off[i as usize].to < cell),
                self.off_in.partition_point(|&i| self.off[i as usize].to <= cell),
            )
        };
        self.off_in[lo..hi].iter().map(|&i| &self.off[i as usize])
    }

    /// The off-mesh link from `a` to `b`, if any.
    pub fn off_between(&self, a: u32, b: u32) -> Option<&OffLink> {
        self.offs_from(a).iter().find(|o| o.to == b)
    }

    pub fn crouch_only(&self, cell: u32) -> bool {
        self.flags[cell as usize] & CROUCH != 0
    }

    /// The cell of the column under `p` whose floor is nearest to `p.y`
    /// within `below` metres under it and `above` metres over it.
    pub fn cell_at(&self, p: Vec3, below: f32, above: f32) -> Option<u32> {
        let col = self.col_at(p.x, p.z)?;
        self.layers(col)
            .filter(|&c| {
                let dy = self.y[c as usize] - p.y;
                dy >= -below && dy <= above
            })
            .min_by(|&a, &b| (self.y[a as usize] - p.y).abs().total_cmp(&(self.y[b as usize] - p.y).abs()))
    }

    /// The cell nearest to `p` within `max_dist`: horizontal distance plus
    /// the height difference (doubled when the floor is above `p`).
    pub fn nearest_cell(&self, p: Vec3, max_dist: f32) -> Option<u32> {
        if let Some(c) = self.cell_at(p, 1.0, 0.5) {
            return Some(c);
        }
        let r = (max_dist / self.cell).ceil() as i32;
        let (cx, cz) = (((p.x - self.x0) / self.cell).floor() as i32, ((p.z - self.z0) / self.cell).floor() as i32);
        let mut best: Option<(f32, u32)> = None;
        for iz in cz - r..=cz + r {
            for ix in cx - r..=cx + r {
                let Some(col) = self.col_index(ix, iz) else { continue };
                for c in self.layers(col) {
                    let d = self.score(p, c);
                    if d <= max_dist && best.is_none_or(|(bd, bc)| d < bd || (d == bd && c < bc)) {
                        best = Some((d, c));
                    }
                }
            }
        }
        best.map(|(_, c)| c)
    }

    /// The distance [`Grid::nearest_cell`] ranks cells by.
    pub fn score(&self, p: Vec3, c: u32) -> f32 {
        let q = self.pos(c);
        let h = (q.x - p.x).hypot(q.z - p.z);
        let dy = q.y - p.y;
        let v = if dy > 0.0 { 2.0 * dy } else { -dy };
        (h * h + v * v).sqrt()
    }

    /// True when components `a` and `b` are connected from `a` to `b`.
    pub fn reaches(&self, a: u16, b: u16) -> bool {
        let words = self.comp_count.div_ceil(64);
        let w = self.reach.get(a as usize * words + b as usize / 64).copied().unwrap_or(0);
        w >> (b % 64) & 1 == 1
    }
}

/// The soldier barriers. They mark cells [`BARRIER`] (a path cost) rather
/// than removing them: on tat2 33 hubs stand inside barriers, and
/// barriers cover open streets the controller walks straight along, so as
/// hard exclusions they cut the town apart.
pub(crate) fn soldier_barriers(scene: &BattleScene) -> Vec<&Barrier> {
    scene.barriers.iter().filter(|b| b.blocks_soldiers()).collect()
}

/// The soldier capsules the clearance test uses: standing and crouched,
/// lifted by the step height.
fn bodies(cfg: &NavConfig) -> (Body, Body) {
    let r = cfg.agent_radius + 0.02;
    (
        Body { radius: r, height: cfg.stand_height - cfg.step_height },
        Body { radius: r, height: (cfg.crouch_height - cfg.step_height).max(2.0 * r) },
    )
}

/// A barrier's rectangle with its bounds on the ground.
struct BarrierBox<'a> {
    min: [f32; 2],
    max: [f32; 2],
    barrier: &'a Barrier,
}

/// Builds the columns, their cells and the walk links (no off-mesh links,
/// no components yet).
pub(crate) fn build_cells(scene: &BattleScene, world: &SceneWorld, cfg: &NavConfig) -> Grid {
    let pa = scene.play_area;
    let pad = 2.0;
    let x0 = pa.min[0] - pad;
    let z0 = pa.min[2] - pad;
    let nx = ((pa.max[0] + pad - x0) / cfg.cell).ceil().max(1.0) as usize;
    let nz = ((pa.max[2] + pad - z0) / cfg.cell).ceil().max(1.0) as usize;
    let y_top = scene.bounds.max[1].min(pa.max[1] + 60.0) + 0.5;
    let y_bot = scene.bounds.min[1].max(pa.min[1] - 60.0) - 0.5;
    let walk_y = cfg.max_slope_deg.to_radians().cos();
    let (stand, crouch) = bodies(cfg);
    let barriers: Vec<BarrierBox> = soldier_barriers(scene)
        .into_iter()
        .map(|b| {
            let mut min = [f32::INFINITY; 2];
            let mut max = [f32::NEG_INFINITY; 2];
            for c in b.corners {
                for k in 0..2 {
                    min[k] = min[k].min(c[k]);
                    max[k] = max[k].max(c[k]);
                }
            }
            BarrierBox { min, max, barrier: b }
        })
        .collect();
    let deaths: Vec<&Volume> =
        scene.regions.iter().filter(|r| r.kind == RegionKind::Death).map(|r| &r.volume).collect();
    let cell = cfg.cell;

    let rows: Vec<Vec<Vec<(f32, u8)>>> = (0..nz)
        .into_par_iter()
        .map(|iz| {
            let z = z0 + (iz as f32 + 0.5) * cell;
            let row_barriers: Vec<&BarrierBox> =
                barriers.iter().filter(|b| b.min[1] <= z + cell && b.max[1] >= z - cell).collect();
            let mut hits: Vec<RayHit> = Vec::new();
            (0..nx)
                .map(|ix| {
                    let x = x0 + (ix as f32 + 0.5) * cell;
                    if x < pa.min[0] || x > pa.max[0] || z < pa.min[2] || z > pa.max[2] {
                        return Vec::new();
                    }
                    let barred =
                        row_barriers.iter().any(|b| x >= b.min[0] && x <= b.max[0] && b.barrier.contains_xz(x, z));
                    let mark = if barred { BARRIER } else { 0 };
                    hits.clear();
                    world.floors(x, z, y_top, y_bot, &mut hits);
                    let mut out = Vec::new();
                    for (k, h) in hits.iter().enumerate() {
                        if h.normal.y < walk_y {
                            continue;
                        }
                        let y = h.point.y;
                        // A surface just above: the underside of a slab or the
                        // ground under a floor, not a place to stand.
                        if k > 0 && hits[k - 1].point.y - y < cfg.step_height + 0.05 {
                            continue;
                        }
                        let probe = [x, y + 0.5, z];
                        if deaths.iter().any(|v| v.contains(probe)) {
                            continue;
                        }
                        let feet = Vec3::new(x, y + cfg.step_height, z);
                        let flag = if world.fits(stand, feet) {
                            STAND
                        } else if world.fits(crouch, feet) {
                            CROUCH
                        } else {
                            continue;
                        };
                        out.push((y, flag | mark));
                    }
                    out.reverse();
                    out.truncate(cfg.max_floors.clamp(1, 32));
                    out
                })
                .collect()
        })
        .collect();

    let mut g = Grid { nx, nz, x0, z0, cell, step: cfg.step_height, ..Default::default() };
    g.col_start.reserve(nx * nz + 1);
    for row in &rows {
        for col in row {
            g.col_start.push(g.y.len() as u32);
            let ci = g.col_start.len() as u32 - 1;
            for &(y, f) in col {
                g.y.push(y);
                g.flags.push(f);
                g.col_of.push(ci);
            }
        }
    }
    g.col_start.push(g.y.len() as u32);
    link_neighbours(&mut g);
    g
}

/// Fills `nbr`: orthogonal neighbours within the step height, then
/// diagonals where both orthogonal moves exist and agree.
pub(crate) fn link_neighbours(g: &mut Grid) {
    let step = g.step;
    let n = g.len();
    let ortho: Vec<[u8; 4]> = (0..n as u32)
        .into_par_iter()
        .map(|c| {
            let mut out = [NONE; 4];
            let (ix, iz) = g.col_xz(g.col_of[c as usize] as usize);
            let y = g.y[c as usize];
            for (d, slot) in out.iter_mut().enumerate() {
                let Some(col) = g.col_index(ix + DIRS[d].0, iz + DIRS[d].1) else { continue };
                let start = g.col_start[col];
                let best = g
                    .layers(col)
                    .filter(|&o| (g.y[o as usize] - y).abs() <= step)
                    .min_by(|&a, &b| (g.y[a as usize] - y).abs().total_cmp(&(g.y[b as usize] - y).abs()));
                if let Some(o) = best {
                    *slot = (o - start) as u8;
                }
            }
            out
        })
        .collect();
    g.nbr = ortho.iter().map(|o| [o[0], o[1], o[2], o[3], NONE, NONE, NONE, NONE]).collect();
    let diag: Vec<[u8; 4]> = (0..n as u32)
        .into_par_iter()
        .map(|c| {
            let mut out = [NONE; 4];
            let (ix, iz) = g.col_xz(g.col_of[c as usize] as usize);
            let y = g.y[c as usize];
            for (k, slot) in out.iter_mut().enumerate() {
                let (d1, d2) = DIAG_ORTHO[k];
                let (Some(o1), Some(o2)) = (g.neighbour(c, d1), g.neighbour(c, d2)) else { continue };
                let d = 4 + k;
                let Some(col) = g.col_index(ix + DIRS[d].0, iz + DIRS[d].1) else { continue };
                let start = g.col_start[col];
                let (y1, y2) = (g.y[o1 as usize], g.y[o2 as usize]);
                let best = g
                    .layers(col)
                    .filter(|&o| {
                        let yo = g.y[o as usize];
                        (yo - y).abs() <= step && (yo - y1).abs() <= step && (yo - y2).abs() <= step
                    })
                    .min_by(|&a, &b| (g.y[a as usize] - y).abs().total_cmp(&(g.y[b as usize] - y).abs()));
                if let Some(o) = best {
                    *slot = (o - start) as u8;
                }
            }
            out
        })
        .collect();
    for (c, d) in diag.iter().enumerate() {
        g.nbr[c][4..8].copy_from_slice(d);
    }
}

/// Finds drops (walk off a ledge onto a floor 0.45 to `max_drop` m lower,
/// landing within 1.5 m) and mantles (climb a ledge up to `mantle_height`).
pub(crate) fn find_offmesh(g: &Grid, world: &SceneWorld, cfg: &NavConfig) -> Vec<OffLink> {
    let (stand, crouch) = bodies(cfg);
    let step = cfg.step_height;
    let reach = (1.5 / g.cell).round().max(1.0) as i32;
    let mut links: Vec<OffLink> = (0..g.len() as u32)
        .into_par_iter()
        .flat_map_iter(|c| {
            let mut out = Vec::new();
            let (ix, iz) = g.col_xz(g.col_of[c as usize] as usize);
            let y = g.y[c as usize];
            let (cx, cz) = g.col_centre(g.col_of[c as usize] as usize);
            for (d, &(dx, dz)) in DIRS.iter().enumerate().take(4) {
                if g.nbr[c as usize][d] != NONE {
                    continue;
                }
                // Drop: open air past the edge at this height, then a floor below.
                let mut open = true;
                for k in 1..=reach {
                    let Some(col) = g.col_index(ix + dx * k, iz + dz * k) else { break };
                    let (x, z) = g.col_centre(col);
                    if open && !world.fits(stand, Vec3::new(x, y + step, z)) {
                        open = false;
                    }
                    if !open {
                        break;
                    }
                    let land = g
                        .layers(col)
                        .filter(|&o| {
                            let dy = y - g.y[o as usize];
                            dy > step && dy <= cfg.max_drop
                        })
                        .max_by(|&a, &b| g.y[a as usize].total_cmp(&g.y[b as usize]));
                    if let Some(o) = land {
                        let ly = g.y[o as usize];
                        // The fall itself must be clear.
                        let mut h = ly + step + 1.0;
                        let mut clear = true;
                        while h < y + step {
                            if !world.fits(stand, Vec3::new(x, h, z)) {
                                clear = false;
                                break;
                            }
                            h += 1.0;
                        }
                        if clear {
                            let hd = (x - cx).hypot(z - cz);
                            out.push(OffLink { from: c, to: o, kind: StepKind::Drop, cost: hd + 1.0 + 0.2 * (y - ly) });
                        }
                        break;
                    }
                }
                // Mantle: a ledge up to the mantle height within two columns.
                if cfg.mantle_height > step {
                    for k in 1..=2 {
                        let Some(col) = g.col_index(ix + dx * k, iz + dz * k) else { break };
                        let top = g
                            .layers(col)
                            .filter(|&o| {
                                let dy = g.y[o as usize] - y;
                                dy > step && dy <= cfg.mantle_height
                            })
                            .min_by(|&a, &b| g.y[a as usize].total_cmp(&g.y[b as usize]));
                        let Some(o) = top else { continue };
                        let ty = g.y[o as usize];
                        // Room to rise crouched where the soldier stands.
                        if world.fits(crouch, Vec3::new(cx, ty + 0.05, cz)) {
                            let (x, z) = g.col_centre(col);
                            let hd = (x - cx).hypot(z - cz);
                            out.push(OffLink { from: c, to: o, kind: StepKind::Mantle, cost: hd + 2.0 });
                        }
                        break;
                    }
                }
            }
            out
        })
        .collect();
    links.sort_by(|a, b| a.from.cmp(&b.from).then(a.to.cmp(&b.to)));
    links.dedup_by(|a, b| a.from == b.from && a.to == b.to);
    links
}

/// Installs off-mesh links (sorted by from, to) and their flags.
pub(crate) fn set_offmesh(g: &mut Grid, mut links: Vec<OffLink>) {
    links.sort_by(|a, b| a.from.cmp(&b.from).then(a.to.cmp(&b.to)));
    links.dedup_by(|a, b| a.from == b.from && a.to == b.to);
    for f in &mut g.flags {
        *f &= !(HAS_OFF | HAS_OFF_IN);
    }
    for l in &links {
        g.flags[l.from as usize] |= HAS_OFF;
        g.flags[l.to as usize] |= HAS_OFF_IN;
    }
    let mut idx: Vec<u32> = (0..links.len() as u32).collect();
    idx.sort_by(|&a, &b| {
        let (a, b) = (&links[a as usize], &links[b as usize]);
        a.to.cmp(&b.to).then(a.from.cmp(&b.from))
    });
    g.off = links;
    g.off_in = idx;
}

/// Flood-fills walk components (off-mesh links excluded) and the directed
/// reachability between them (off-mesh links included).
pub(crate) fn components(g: &mut Grid) {
    let n = g.len();
    let mut comp = vec![u32::MAX; n];
    let mut count = 0u32;
    let mut stack = Vec::new();
    for s in 0..n as u32 {
        if comp[s as usize] != u32::MAX {
            continue;
        }
        comp[s as usize] = count;
        stack.push(s);
        while let Some(c) = stack.pop() {
            for d in 0..4 {
                if let Some(o) = g.neighbour(c, d)
                    && comp[o as usize] == u32::MAX
                {
                    comp[o as usize] = count;
                    stack.push(o);
                }
            }
        }
        count += 1;
    }
    g.comp_count = count as usize;
    g.comp = comp.iter().map(|&c| c.min(u16::MAX as u32) as u16).collect();
    // Reachability: transitive closure over the component graph.
    let k = g.comp_count;
    let words = k.div_ceil(64);
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); k];
    for l in &g.off {
        let (a, b) = (g.comp[l.from as usize] as usize, g.comp[l.to as usize] as usize);
        if a != b {
            adj[a].push(b);
        }
    }
    for a in &mut adj {
        a.sort_unstable();
        a.dedup();
    }
    let mut reach = vec![0u64; k * words];
    let mut seen = vec![false; k];
    for s in 0..k {
        seen.iter_mut().for_each(|v| *v = false);
        let mut st = vec![s];
        seen[s] = true;
        while let Some(c) = st.pop() {
            reach[s * words + c / 64] |= 1 << (c % 64);
            for &o in &adj[c] {
                if !seen[o] {
                    seen[o] = true;
                    st.push(o);
                }
            }
        }
    }
    g.reach = reach;
}

/// Keeps the main component (the one holding the most seed cells: hubs and
/// spawn points) and every component connected to it both ways through
/// off-mesh links. Returns the kept-cell mask.
pub(crate) fn keep_mask(g: &Grid, seeds: &[u32]) -> Vec<bool> {
    let k = g.comp_count;
    let mut count = vec![0usize; k];
    for &s in seeds {
        count[g.comp[s as usize] as usize] += 1;
    }
    let main = (0..k).max_by(|&a, &b| count[a].cmp(&count[b]).then(b.cmp(&a))).unwrap_or(0) as u16;
    let keep: Vec<bool> =
        (0..k).map(|c| c as u16 == main || (g.reaches(main, c as u16) && g.reaches(c as u16, main))).collect();
    g.comp.iter().map(|&c| keep[c as usize]).collect()
}

/// A grid with only the kept cells. Returns it and the old-to-new cell map
/// (`u32::MAX` for dropped cells).
pub(crate) fn compact(g: &Grid, keep: &[bool]) -> (Grid, Vec<u32>) {
    let mut map = vec![u32::MAX; g.len()];
    let mut out = Grid { nx: g.nx, nz: g.nz, x0: g.x0, z0: g.z0, cell: g.cell, step: g.step, ..Default::default() };
    out.col_start.reserve(g.nx * g.nz + 1);
    for col in 0..g.nx * g.nz {
        out.col_start.push(out.y.len() as u32);
        for c in g.layers(col) {
            if keep[c as usize] {
                map[c as usize] = out.y.len() as u32;
                out.y.push(g.y[c as usize]);
                out.flags.push(g.flags[c as usize] & (STAND | CROUCH | BARRIER));
                out.col_of.push(col as u32);
            }
        }
    }
    out.col_start.push(out.y.len() as u32);
    link_neighbours(&mut out);
    let links = g
        .off
        .iter()
        .filter(|l| map[l.from as usize] != u32::MAX && map[l.to as usize] != u32::MAX)
        .map(|l| OffLink { from: map[l.from as usize], to: map[l.to as usize], ..*l })
        .collect();
    set_offmesh(&mut out, links);
    components(&mut out);
    (out, map)
}
