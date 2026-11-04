//! `battle-nav`: how bots get around a battle map. See
//! `docs/design/s2-bots.md`, "Navigation".
//!
//! Three layers, all built from the same [`SceneWorld`] queries and
//! capsule the controller uses, so "walkable" means "the controller can
//! stand there":
//!
//! 1. The navgrid (`grid`): 0.5 m columns over the play area, up to
//!    `max_floors` floors each, eroded by the soldier radius, with walk
//!    links between neighbours within the step height and one-way off-mesh
//!    links (drops, mantles, the AI graph's jumps). Only the main
//!    component (the one with the most hubs and spawn points) and pieces
//!    connected to it both ways are kept. Soldier AI barriers raise the
//!    path cost inside them instead of removing cells: on tat2 they cover
//!    open streets and hold 33 of the AI graph's hubs.
//! 2. The corridor graph (`corridor`): the AI graph's hubs snapped onto the
//!    grid, its links validated by grid searches, auto-nodes where it is
//!    sparse, every edge with its grid path, all-pairs next hops.
//! 3. [`CoverPoint`]s from the geometry, seeded by the Cover hints.
//!
//! Paths ([`NavMesh::find_path`]): grid A* for trips up to 40 m, the
//! corridor plus short grid floods at both ends beyond, string-pulled with
//! [`NavMesh::walkable_line`] but never across an off-mesh step.
//! [`Follower`] steers along a path with a carrot, avoidance and staged
//! stuck recovery. [`NavMesh::load_or_build`] caches a build under
//! `out/nav`. Every query is deterministic (ties by index) and a
//! [`NavMesh`] is `Send + Sync`.
//!
//! Space: right-handed, +Y up, metres; positions are feet on the floor.

mod cache;
mod corridor;
mod cover;
pub mod debug;
mod follow;
mod grid;
mod search;
pub mod soak;

use std::collections::BinaryHeap;
use std::path::Path;
use std::time::Instant;

use battle_scene::BattleScene;
use battle_sim::SceneWorld;
use battle_sim::rng::SimRng;
use battle_sim::tuning::MoveTuning;
use glam::Vec3;

use crate::corridor::Corridor;
use crate::grid::Grid;

pub use cover::{COVER_HEIGHTS, CoverHeight, CoverId, CoverPoint, SnipeSpot, sector_dir, sector_of};
pub use follow::{FollowStatus, Follower, Neighbor, SpeedMode, Steer, SteerAgent};

/// Trips up to this long (straight, horizontal) use grid A* alone, metres.
pub const LOCAL_TRIP: f32 = 40.0;
/// Default A* expansion budget.
pub const DEFAULT_EXPAND: u32 = 6000;
/// How far a query point may lie from the walkable cells, metres.
const SNAP: f32 = 3.0;
/// The floods from a long trip's ends to the corridor's nodes.
const ENTRY: search::FloodLimits = search::FloodLimits { max_expand: 5000, max_cost: 30.0, want: 4 };

/// How the navgrid is built. [`NavConfig::from_movement`] takes the
/// soldier's numbers from the controller's tuning.
#[derive(Debug, Clone, PartialEq)]
pub struct NavConfig {
    /// Column size, metres.
    pub cell: f32,
    pub agent_radius: f32,
    pub stand_height: f32,
    pub crouch_height: f32,
    /// Highest step walked without jumping.
    pub step_height: f32,
    pub max_slope_deg: f32,
    /// Highest drop a path may walk off, metres.
    pub max_drop: f32,
    /// Highest ledge a path may mantle, metres.
    pub mantle_height: f32,
    /// Most floors kept per column.
    pub max_floors: usize,
    /// Auto-nodes are added where no corridor node is within this, metres.
    pub densify_spacing: f32,
}

impl NavConfig {
    pub fn from_movement(m: &MoveTuning) -> NavConfig {
        NavConfig {
            cell: 0.5,
            agent_radius: m.radius,
            stand_height: m.stand_height,
            crouch_height: m.crouch_height,
            step_height: m.step_height,
            max_slope_deg: m.max_slope_deg,
            max_drop: 3.5,
            mantle_height: m.mantle_max_height,
            max_floors: 4,
            densify_spacing: 10.0,
        }
    }
}

impl Default for NavConfig {
    fn default() -> Self {
        NavConfig::from_movement(&MoveTuning::default())
    }
}

/// What a build found, for reports and the acceptance checks.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NavReport {
    pub walkable_cells: usize,
    /// Components kept after pruning.
    pub components: usize,
    pub hubs_snapped: usize,
    /// Hubs that found no walkable cell, with the reason.
    pub hubs_failed: Vec<(usize, String)>,
    pub links_valid: usize,
    /// Links with no grid path, with the reason.
    pub links_disabled: Vec<(usize, String)>,
    pub auto_nodes: usize,
    pub cover_points: usize,
    pub build_ms: f64,
    /// Loaded from the cache instead of built.
    pub cached: bool,
    /// Corridor nodes (snapped hubs plus auto-nodes) and directed edges.
    pub corridor_nodes: usize,
    pub corridor_edges: usize,
    /// Off-mesh links by kind.
    pub drops: usize,
    pub mantles: usize,
    pub jumps: usize,
    /// Cells and components pruned as unreachable.
    pub cells_dropped: usize,
    pub components_dropped: usize,
    /// Cover hints on the map and how many the geometry confirmed.
    pub cover_hints: usize,
    pub cover_hints_confirmed: usize,
    /// Spawn points with no cell within 1.5 m on the kept cells.
    pub spawns_isolated: usize,
    /// Soldier AI barriers, and the walkable cells inside them (walkable at
    /// twice the cost: the barriers cover open streets on tat2).
    pub barriers: usize,
    pub barrier_cells: usize,
    /// The cache file read or written, when a cache was used.
    pub cache_file: Option<String>,
}

/// Why navigation data could not be made or written.
#[derive(Debug, thiserror::Error)]
pub enum NavError {
    #[error("{path}: {source}")]
    Io { path: String, source: std::io::Error },
    #[error("{0}")]
    NotAvailable(String),
}

/// Why a path query failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    #[error("the start is not on the navigation data")]
    StartOff,
    #[error("the goal is not on the navigation data")]
    GoalOff,
    #[error("no route between start and goal")]
    NoRoute,
    #[error("the search ran out of its expansion budget")]
    Budget,
}

/// Which off-mesh steps a path may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkMask {
    pub jumps: bool,
    pub drops: bool,
    pub mantles: bool,
}

impl Default for LinkMask {
    fn default() -> Self {
        LinkMask { jumps: true, drops: true, mantles: true }
    }
}

/// A path query.
#[derive(Debug, Clone, PartialEq)]
pub struct PathRequest {
    pub from: Vec3,
    pub to: Vec3,
    pub links: LinkMask,
    /// Most A* expansions (0: the default budget).
    pub max_expand: u32,
}

impl PathRequest {
    pub fn new(from: Vec3, to: Vec3) -> PathRequest {
        PathRequest { from, to, links: LinkMask::default(), max_expand: 0 }
    }
}

/// Extra costs for tactical paths (threat exposure, flanking).
pub trait PathCost {
    /// Extra cost of walking one metre at `at` (a cell centre on its
    /// floor). Applied by grid searches: the whole of a local trip, the
    /// ends of a long one.
    fn cell(&self, _at: Vec3) -> f32 {
        0.0
    }
    /// Extra cost of a corridor edge between nodes `a` and `b`.
    fn node_edge(&self, _a: u32, _b: u32) -> f32 {
        0.0
    }
}

/// No extra cost: the shortest path.
pub struct Shortest;

impl PathCost for Shortest {}

/// How a path point is reached from the previous one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    Walk,
    /// Crouch under something.
    Crouch,
    /// Jump across (hold jump and forward at the point before).
    Jump,
    /// Walk off a ledge.
    Drop,
    /// Climb onto a ledge (jump and forward into it).
    Mantle,
}

impl StepKind {
    /// True for the off-mesh steps (jump, drop, mantle).
    pub fn is_offmesh(self) -> bool {
        matches!(self, StepKind::Jump | StepKind::Drop | StepKind::Mantle)
    }
}

/// One point of a path: feet position on the floor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathPoint {
    pub pos: Vec3,
    pub kind: StepKind,
}

/// A path from start to goal, smoothed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NavPath {
    pub points: Vec<PathPoint>,
    pub length: f32,
}

impl NavPath {
    pub(crate) fn from_points(points: Vec<PathPoint>) -> NavPath {
        let length = points.windows(2).map(|w| w[0].pos.distance(w[1].pos)).sum();
        NavPath { points, length }
    }
}

/// Navigation data of one map.
#[derive(Debug, Clone)]
pub struct NavMesh {
    cfg: NavConfig,
    grid: Grid,
    corridor: Corridor,
    /// (cell, node) sorted by cell.
    node_cells: Vec<(u32, u32)>,
    covers: Vec<CoverPoint>,
    snipes: Vec<SnipeSpot>,
    report: NavReport,
}

impl NavMesh {
    /// Builds the navigation data (about a second on tat2 in release,
    /// using every core).
    pub fn build(scene: &BattleScene, world: &SceneWorld, cfg: &NavConfig) -> NavMesh {
        let start = Instant::now();
        let mut raw = grid::build_cells(scene, world, cfg);
        let offs = grid::find_offmesh(&raw, world, cfg);
        grid::set_offmesh(&mut raw, offs);
        let hubs_raw = corridor::snap_hubs(&raw, scene);
        let mut links = raw.off.clone();
        links.extend(corridor::jump_links(scene, &hubs_raw, &raw));
        grid::set_offmesh(&mut raw, links);
        grid::components(&mut raw);

        // Seeds: hubs and spawn points. The main component is the one with
        // the most; what is not connected to it both ways is dropped.
        let mut seeds: Vec<u32> = hubs_raw.iter().filter_map(|h| h.as_ref().ok().copied()).collect();
        let mut spawns = Vec::new();
        for cp in &scene.command_posts {
            for s in &cp.spawns {
                let c = corridor::snap(&raw, Vec3::from(s.position), 1.5, 1.0).ok();
                seeds.extend(c);
                spawns.push(c);
            }
        }
        let keep = grid::keep_mask(&raw, &seeds);
        let (mut g, map) = grid::compact(&raw, &keep);
        let raw_size = |c: u32| raw.comp.iter().filter(|&&k| k == raw.comp[c as usize]).count();
        let hubs: Vec<Result<u32, String>> = hubs_raw
            .into_iter()
            .map(|h| {
                h.and_then(|c| {
                    let m = map[c as usize];
                    if m == u32::MAX {
                        Err(format!(
                            "its cell lies on a piece of {} cells not connected both ways to the main area",
                            raw_size(c)
                        ))
                    } else {
                        Ok(m)
                    }
                })
            })
            .collect();
        let spawns_isolated = spawns.iter().filter(|c| c.is_none_or(|c| map[c as usize] == u32::MAX)).count();
        let corridor = corridor::build(&mut g, scene, cfg.densify_spacing, &hubs);
        let (covers, snipes, cstats) = cover::generate(&g, world, scene);

        let count = |k: StepKind| g.off.iter().filter(|l| l.kind == k).count();
        let report = NavReport {
            walkable_cells: g.len(),
            components: g.comp_count,
            hubs_snapped: hubs.iter().filter(|h| h.is_ok()).count(),
            hubs_failed: hubs
                .iter()
                .enumerate()
                .filter_map(|(i, h)| h.as_ref().err().map(|e| (i, e.clone())))
                .collect(),
            links_valid: corridor.link_ok.iter().filter(|&&b| b).count(),
            links_disabled: corridor.links_disabled.clone(),
            auto_nodes: corridor.auto_nodes,
            cover_points: covers.len(),
            build_ms: 0.0,
            cached: false,
            corridor_nodes: corridor.nodes.len(),
            corridor_edges: corridor.edges.iter().map(Vec::len).sum(),
            drops: count(StepKind::Drop),
            mantles: count(StepKind::Mantle),
            jumps: count(StepKind::Jump),
            cells_dropped: raw.len() - g.len(),
            components_dropped: raw.comp_count - g.comp_count,
            cover_hints: cstats.hints,
            cover_hints_confirmed: cstats.hints_confirmed,
            spawns_isolated,
            barriers: grid::soldier_barriers(scene).len(),
            barrier_cells: g.flags.iter().filter(|&&f| f & grid::BARRIER != 0).count(),
            cache_file: None,
        };
        let mut nav = NavMesh::assemble(cfg.clone(), g, corridor, covers, snipes, report);
        nav.report.build_ms = start.elapsed().as_secs_f64() * 1000.0;
        nav
    }

    /// Puts the parts together.
    pub(crate) fn assemble(
        cfg: NavConfig,
        mut grid: Grid,
        corridor: Corridor,
        covers: Vec<CoverPoint>,
        snipes: Vec<SnipeSpot>,
        report: NavReport,
    ) -> NavMesh {
        let mut node_cells: Vec<(u32, u32)> =
            corridor.nodes.iter().enumerate().map(|(i, n)| (n.cell, i as u32)).collect();
        node_cells.sort_unstable();
        node_cells.dedup_by_key(|x| x.0);
        for &(c, _) in &node_cells {
            grid.flags[c as usize] |= grid::NODE;
        }
        NavMesh { cfg, grid, corridor, node_cells, covers, snipes, report }
    }

    /// Loads the cached build for this map and config from `cache_dir`
    /// (`out/nav`), or builds and writes it there. Without a directory it
    /// always builds. A cache that cannot be written is noted in the
    /// report's `cache_file`, not an error.
    pub fn load_or_build(
        scene: &BattleScene,
        world: &SceneWorld,
        cfg: &NavConfig,
        cache_dir: Option<&Path>,
    ) -> NavMesh {
        let Some(dir) = cache_dir else { return NavMesh::build(scene, world, cfg) };
        let start = Instant::now();
        let path = cache::file(dir, scene, cfg);
        let hash = cache::hash(scene, cfg);
        if let Ok(bytes) = std::fs::read(&path)
            && let Some(mut nav) = cache::decode(&bytes, hash, cfg)
        {
            nav.report.build_ms = start.elapsed().as_secs_f64() * 1000.0;
            nav.report.cache_file = Some(path.display().to_string());
            return nav;
        }
        let mut nav = NavMesh::build(scene, world, cfg);
        let written = std::fs::create_dir_all(dir).and_then(|_| {
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, cache::encode(&nav, hash))?;
            std::fs::rename(&tmp, &path)
        });
        nav.report.cache_file = Some(match written {
            Ok(()) => path.display().to_string(),
            Err(e) => format!("{} (not written: {e})", path.display()),
        });
        nav
    }

    pub fn report(&self) -> &NavReport {
        &self.report
    }

    pub fn config(&self) -> &NavConfig {
        &self.cfg
    }

    /// The cell a query point stands on or next to.
    pub(crate) fn snap_cell(&self, p: Vec3) -> Option<u32> {
        self.grid.nearest_cell(p, SNAP)
    }

    pub(crate) fn grid(&self) -> &Grid {
        &self.grid
    }

    /// The nearest walkable floor point within `max_dist` of `p` (a cell
    /// centre on its floor; floors above `p` count double).
    pub fn nearest_walkable(&self, p: Vec3, max_dist: f32) -> Option<Vec3> {
        self.grid.nearest_cell(p, max_dist).map(|c| self.grid.pos(c))
    }

    /// True when `a` and `b` are on the walkable cells and a walking path
    /// may lead from `a` to `b` (component reachability, no search).
    pub fn reachable(&self, a: Vec3, b: Vec3) -> bool {
        match (self.snap_cell(a), self.snap_cell(b)) {
            (Some(x), Some(y)) => self.grid.reaches(self.grid.comp[x as usize], self.grid.comp[y as usize]),
            _ => false,
        }
    }

    /// A path from `req.from` to `req.to`. The first point is `from` on
    /// its floor (or the nearest cell centre when `from` is off the
    /// cells), the last `to` likewise; points carry the [`StepKind`] that
    /// reaches them.
    pub fn find_path(&self, req: &PathRequest, cost: &dyn PathCost) -> Result<NavPath, PathError> {
        let g = &self.grid;
        let s = self.snap_cell(req.from).ok_or(PathError::StartOff)?;
        let t = self.snap_cell(req.to).ok_or(PathError::GoalOff)?;
        if !g.reaches(g.comp[s as usize], g.comp[t as usize]) {
            return Err(PathError::NoRoute);
        }
        let first = self.endpoint(req.from, s);
        let last = self.endpoint(req.to, t);
        let extra = |c: u32| cost.cell(g.pos(c));
        let budget = if req.max_expand == 0 { DEFAULT_EXPAND } else { req.max_expand };
        let horizontal = (first.x - last.x).hypot(first.z - last.z);
        let default_links = req.links == LinkMask::default();
        if horizontal <= LOCAL_TRIP || !default_links {
            let budget = if default_links { budget } else { budget.max(200_000) };
            match search::astar(g, s, t, req.links, &extra, budget, f32::INFINITY) {
                Ok((cells, _)) => return Ok(self.finish(&cells, first, last)),
                Err(PathError::Budget) if default_links => {}
                Err(e) => return Err(e),
            }
        }
        let cells = self.corridor_cells(s, t, cost, &extra)?;
        Ok(self.finish(&cells, first, last))
    }

    /// The query point on its cell's floor when it lies in the cell's
    /// column, else the cell centre.
    fn endpoint(&self, p: Vec3, cell: u32) -> Vec3 {
        let c = self.grid.pos(cell);
        let same = self.grid.col_at(p.x, p.z) == Some(self.grid.col_of[cell as usize] as usize);
        if same { Vec3::new(p.x, c.y, p.z) } else { c }
    }

    fn finish(&self, cells: &[u32], first: Vec3, last: Vec3) -> NavPath {
        NavPath::from_points(search::smooth(&self.grid, cells, first, last))
    }

    /// A long trip's cells: a flood from each end to the nearest corridor
    /// nodes, the cheapest pair through the corridor, the stored edge paths
    /// between.
    fn corridor_cells(
        &self,
        s: u32,
        t: u32,
        cost: &dyn PathCost,
        extra: &dyn Fn(u32) -> f32,
    ) -> Result<Vec<u32>, PathError> {
        let g = &self.grid;
        let links = LinkMask::default();
        let is_node = |c: u32| g.flags[c as usize] & grid::NODE != 0;
        let fwd = search::flood(g, s, false, links, ENTRY, extra, &is_node);
        let back = search::flood(g, t, true, links, ENTRY, extra, &is_node);
        let node = |c: u32| self.corridor.node_at(g, c, &self.node_cells);
        let mut best: Option<(f32, usize, usize)> = None;
        for (i, (ca, ga, _)) in fwd.iter().enumerate() {
            let Some(a) = node(*ca) else { continue };
            for (j, (cb, gb, _)) in back.iter().enumerate() {
                let Some(b) = node(*cb) else { continue };
                let total = ga + self.corridor.dist(a, b) + gb;
                if total.is_finite() && best.is_none_or(|(bt, _, _)| total < bt) {
                    best = Some((total, i, j));
                }
            }
        }
        let Some((_, i, j)) = best else {
            // No corridor between the ends: one big search.
            return search::astar(g, s, t, links, extra, 400_000, f32::INFINITY).map(|(c, _)| c);
        };
        let (ca, _, chain_a) = &fwd[i];
        let (cb, _, chain_b) = &back[j];
        let (a, b) = (node(*ca).ok_or(PathError::NoRoute)?, node(*cb).ok_or(PathError::NoRoute)?);
        let route = self.node_route(a, b, &|x, y| cost.node_edge(x, y)).ok_or(PathError::NoRoute)?;
        let mut cells = chain_a.clone();
        for w in route.windows(2) {
            let e = self.corridor.edges[w[0] as usize].iter().find(|e| e.to == w[1]).ok_or(PathError::NoRoute)?;
            cells.extend_from_slice(&e.path[1..]);
        }
        // The backward chain runs from t to the node: walk it the other way.
        cells.extend(chain_b.iter().rev().skip(1));
        search::remove_loops(&mut cells);
        Ok(cells)
    }

    /// True when a soldier can walk straight from `a` to `b`: the segment
    /// stays on walk links between cells (no wall, no drop, no step over
    /// the step height) and ends on `b`'s floor. A start just outside the
    /// cells (feet against a wall) uses the nearest cell within 0.5 m.
    pub fn walkable_line(&self, a: Vec3, b: Vec3) -> bool {
        search::line(&self.grid, a, b).is_some()
    }

    /// Corridor nodes: count, position, the AI hub each comes from.
    pub fn node_count(&self) -> usize {
        self.corridor.nodes.len()
    }

    pub fn node_pos(&self, node: u32) -> Vec3 {
        self.corridor.nodes[node as usize].pos
    }

    pub fn node_hub(&self, node: u32) -> Option<usize> {
        self.corridor.nodes[node as usize].hub
    }

    /// The corridor node nearest to `p` (horizontal distance, then height).
    pub fn nearest_node(&self, p: Vec3) -> Option<u32> {
        let d = |q: Vec3| (q.x - p.x).hypot(q.z - p.z) + 0.5 * (q.y - p.y).abs();
        let nodes = &self.corridor.nodes;
        (0..nodes.len()).min_by(|&x, &y| d(nodes[x].pos).total_cmp(&d(nodes[y].pos)).then(x.cmp(&y))).map(|i| i as u32)
    }

    /// The corridor edges leaving `node`: (next node, cost in metres).
    pub fn node_edges(&self, node: u32) -> impl Iterator<Item = (u32, f32)> + '_ {
        self.corridor.edges[node as usize].iter().map(|e| (e.to, e.cost))
    }

    /// The precomputed corridor cost from node `a` to node `b`
    /// (infinite when there is no route).
    pub fn node_distance(&self, a: u32, b: u32) -> f32 {
        self.corridor.dist(a, b)
    }

    /// The first node after `from` on the cheapest corridor route to `to`
    /// (`to` itself when adjacent; `None` without a route or when equal).
    pub fn next_node(&self, from: u32, to: u32) -> Option<u32> {
        if from == to {
            return None;
        }
        let n = self.corridor.n();
        let h = *self.corridor.next.get(from as usize * n + to as usize)?;
        (h != u16::MAX).then_some(h as u32)
    }

    /// The cheapest node route from `from` to `to` with `extra(a, b)` added
    /// to each edge's cost (flanking routes raise the primary route's
    /// edges). Includes both ends.
    pub fn node_route(&self, from: u32, to: u32, extra: &dyn Fn(u32, u32) -> f32) -> Option<Vec<u32>> {
        #[derive(PartialEq)]
        struct Open(f32, u32);
        impl Eq for Open {}
        impl PartialOrd for Open {
            fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
                Some(self.cmp(o))
            }
        }
        impl Ord for Open {
            fn cmp(&self, o: &Self) -> std::cmp::Ordering {
                o.0.total_cmp(&self.0).then(o.1.cmp(&self.1))
            }
        }
        let nodes = &self.corridor.nodes;
        let n = nodes.len();
        if from as usize >= n || to as usize >= n {
            return None;
        }
        let goal = nodes[to as usize].pos;
        let mut g = vec![f32::INFINITY; n];
        let mut prev = vec![u32::MAX; n];
        let mut closed = vec![false; n];
        let mut open = BinaryHeap::new();
        g[from as usize] = 0.0;
        open.push(Open(nodes[from as usize].pos.distance(goal), from));
        while let Some(Open(_, u)) = open.pop() {
            if closed[u as usize] {
                continue;
            }
            closed[u as usize] = true;
            if u == to {
                let mut route = vec![to];
                let mut c = to;
                while c != from {
                    c = prev[c as usize];
                    route.push(c);
                }
                route.reverse();
                return Some(route);
            }
            for e in &self.corridor.edges[u as usize] {
                let v = e.to;
                let cost = g[u as usize] + e.cost + extra(u, v).max(0.0);
                if cost < g[v as usize] {
                    g[v as usize] = cost;
                    prev[v as usize] = u;
                    // Edge costs are walking lengths, never below the straight distance.
                    open.push(Open(cost + nodes[v as usize].pos.distance(goal) * 0.999, v));
                }
            }
        }
        None
    }

    pub fn covers(&self) -> &[CoverPoint] {
        &self.covers
    }

    pub fn cover(&self, id: CoverId) -> &CoverPoint {
        &self.covers[id.0 as usize]
    }

    /// Cover points within `radius` of `p`, nearest first, appended to `out`.
    pub fn covers_near(&self, p: Vec3, radius: f32, out: &mut Vec<CoverId>) {
        let start = out.len();
        let r2 = radius * radius;
        out.extend(
            self.covers
                .iter()
                .enumerate()
                .filter(|(_, c)| c.pos.distance_squared(p) <= r2)
                .map(|(i, _)| CoverId(i as u32)),
        );
        out[start..].sort_by(|a, b| {
            let (da, db) = (self.cover(*a).pos.distance_squared(p), self.cover(*b).pos.distance_squared(p));
            da.total_cmp(&db).then(a.cmp(b))
        });
    }

    /// The map's Snipe hints on the walkable cells: long-range hold spots.
    pub fn snipes(&self) -> &[SnipeSpot] {
        &self.snipes
    }

    /// A walkable point between `r0` and `r1` metres (horizontally) from
    /// `centre`, reachable from it and back.
    pub fn random_point_near(&self, centre: Vec3, r0: f32, r1: f32, rng: &mut SimRng) -> Option<Vec3> {
        let g = &self.grid;
        let home = g.comp[self.snap_cell(centre)? as usize];
        let (lo, hi) = (r0.max(0.0), r1.max(r0.max(0.0)));
        for _ in 0..48 {
            let a = rng.range(0.0, std::f32::consts::TAU);
            let r = rng.range(lo * lo, hi * hi).sqrt();
            let p = centre + Vec3::new(a.sin() * r, 0.0, a.cos() * r);
            let Some(c) = g.cell_at(p, 3.0, 3.0).or_else(|| g.nearest_cell(p, 1.0)) else { continue };
            let q = g.pos(c);
            let d = (q.x - centre.x).hypot(q.z - centre.z);
            let comp = g.comp[c as usize];
            if d >= lo && d <= hi && g.reaches(home, comp) && g.reaches(comp, home) {
                return Some(q);
            }
        }
        None
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    use std::time::Instant;

    /// Times the phases of long path queries on tat2 (install only).
    #[test]
    #[ignore]
    fn path_phases_on_tat2() {
        let Some(root) = swbf_assets::install::find() else { return };
        let lvl = swbf_assets::install::lvl_dir(&root);
        let options = battle_scene::LoadOptions { render: false, textures: false };
        let scene = battle_scene::load_battle_with(&lvl, "tat2g_con", &options).unwrap();
        let world = SceneWorld::build(&scene);
        let nav = NavMesh::build(&scene, &world, &NavConfig::default());
        let g = &nav.grid;
        let centre = nav.nearest_walkable(Vec3::new(0.0, 0.0, 10.0), 20.0).unwrap();
        let mut rng = SimRng::new(5);
        let mut t = [0.0f64; 6];
        let mut n = 0;
        for _ in 0..300 {
            let a = nav.random_point_near(centre, 0.0, 200.0, &mut rng).unwrap();
            let b = nav.random_point_near(centre, 0.0, 200.0, &mut rng).unwrap();
            if (a.x - b.x).hypot(a.z - b.z) <= LOCAL_TRIP {
                continue;
            }
            n += 1;
            let c0 = Instant::now();
            let s = nav.snap_cell(a).unwrap();
            let e = nav.snap_cell(b).unwrap();
            let c1 = Instant::now();
            let is_node = |c: u32| g.flags[c as usize] & grid::NODE != 0;
            let fwd = search::flood(g, s, false, LinkMask::default(), ENTRY, &|_| 0.0, &is_node);
            let back = search::flood(g, e, true, LinkMask::default(), ENTRY, &|_| 0.0, &is_node);
            let c2 = Instant::now();
            let cells = nav.corridor_cells(s, e, &Shortest, &|_| 0.0).unwrap();
            let c3 = Instant::now();
            let pts = search::smooth(g, &cells, a, b);
            let c4 = Instant::now();
            let _ = nav.find_path(&PathRequest::new(a, b), &Shortest).unwrap();
            let c5 = Instant::now();
            let ms = |x: Instant, y: Instant| (y - x).as_secs_f64() * 1000.0;
            t[0] += ms(c0, c1);
            t[1] += ms(c1, c2);
            t[2] += ms(c2, c3);
            t[3] += ms(c3, c4);
            t[4] += ms(c4, c5);
            t[5] += cells.len() as f64 + 0.0 * (fwd.len() + back.len() + pts.len()) as f64;
        }
        // Corridor paths against the best grid path, and both against the straight line.
        let (mut ratio_opt, mut ratio_straight, mut ratio_corr, mut m) = (0.0f64, 0.0f64, 0.0f64, 0);
        let mut rng = SimRng::new(9);
        let mut worst: Vec<(f32, f32, Vec3, Vec3)> = Vec::new();
        for _ in 0..400 {
            let a = g.pos(rng.below(g.len()) as u32);
            let b = g.pos(rng.below(g.len()) as u32);
            if a.distance(b) < 10.0 || !nav.reachable(a, b) {
                continue;
            }
            let p = nav.find_path(&PathRequest::new(a, b), &Shortest).unwrap();
            let (s, e) = (nav.snap_cell(a).unwrap(), nav.snap_cell(b).unwrap());
            let free = |_c: u32| 0.0;
            let Ok((cells, _)) = search::astar(g, s, e, LinkMask::default(), &free, 2_000_000, f32::INFINITY) else {
                continue;
            };
            let best = NavPath::from_points(search::smooth(g, &cells, a, b));
            m += 1;
            ratio_opt += (p.length / best.length) as f64;
            ratio_straight += (best.length / a.distance(b)) as f64;
            ratio_corr += (p.length / a.distance(b)) as f64;
            worst.push((p.length / a.distance(b), p.length / best.length, a, b));
        }
        worst.sort_by(|x, y| y.0.total_cmp(&x.0));
        for w in worst.iter().take(8) {
            eprintln!("ratio {:.2} (found/best {:.3}) {} -> {}", w.0, w.1, w.2, w.3);
        }
        let m = m as f64;
        eprintln!(
            "{m} pairs: found/best {:.3}, best/straight {:.3}, found/straight {:.3}",
            ratio_opt / m,
            ratio_straight / m,
            ratio_corr / m
        );
        let n = n as f64;
        eprintln!(
            "{n} long paths: snap {:.3} floods {:.3} corridor cells {:.3} smooth {:.3} whole {:.3} ms, {:.0} cells",
            t[0] / n,
            t[1] / n,
            t[2] / n,
            t[3] / n,
            t[4] / n,
            t[5] / n
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arena() -> (BattleScene, NavMesh) {
        let scene = battle_scene::test_arena();
        let world = SceneWorld::build(&scene);
        let nav = NavMesh::build(&scene, &world, &NavConfig::default());
        (scene, nav)
    }

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn navmesh_is_send_and_sync() {
        assert_send_sync::<NavMesh>();
    }

    #[test]
    fn the_cache_round_trips() {
        let (scene, nav) = arena();
        let hash = cache::hash(&scene, nav.config());
        let bytes = cache::encode(&nav, hash);
        let back = cache::decode(&bytes, hash, nav.config()).expect("decodes");
        assert!(back.report().cached);
        assert_eq!(back.grid.y, nav.grid.y);
        assert_eq!(back.grid.nbr, nav.grid.nbr);
        assert_eq!(back.grid.off, nav.grid.off);
        assert_eq!(back.corridor.edges, nav.corridor.edges);
        assert_eq!(back.covers, nav.covers);
        let mut r = back.report().clone();
        r.cached = false;
        assert_eq!(&r, nav.report());
        assert!(cache::decode(&bytes, hash ^ 1, nav.config()).is_none(), "another hash");
        assert!(cache::decode(&bytes[..bytes.len() / 2], hash, nav.config()).is_none(), "truncated");
        let from = Vec3::new(-20.0, 0.0, -19.0);
        let to = Vec3::new(20.0, 0.0, 9.0);
        assert_eq!(
            nav.find_path(&PathRequest::new(from, to), &Shortest),
            back.find_path(&PathRequest::new(from, to), &Shortest)
        );
    }
}
