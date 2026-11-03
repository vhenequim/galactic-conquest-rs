//! `battle-nav`: how bots get around a battle map. See
//! `docs/design/s2-bots.md`, "Navigation".
//!
//! The design: a 2.5D navgrid (0.5 m columns, several floors each, eroded
//! by the soldier radius, tested against [`battle_sim::SceneWorld`] with
//! the same capsule the controller uses), the original AI graph validated
//! and densified into a corridor graph for long trips, grid A* for local
//! and tactical trips, string-pulled paths, a [`Follower`] with avoidance
//! and stuck recovery, and [`CoverPoint`]s from the hint nodes plus
//! geometry.
//!
//! Skeleton state: the public API below is fixed; the implementation is
//! graph-only. [`NavMesh::build`] makes one node per AI hub (at its walk
//! point) and one edge per soldier link, [`NavMesh::find_path`] runs A*
//! over them, [`Follower`] steers straight at the next point, and the
//! cover points are the Cover hints with no geometry tests. The nav module
//! replaces all of it behind the same signatures.

mod cover;
pub mod debug;
mod follow;
pub mod soak;

use std::collections::BinaryHeap;
use std::path::Path;

use battle_scene::BattleScene;
use battle_sim::SceneWorld;
use battle_sim::rng::SimRng;
use battle_sim::tuning::MoveTuning;
use glam::Vec3;

pub use cover::{CoverHeight, CoverId, CoverPoint, sector_of};
pub use follow::{FollowStatus, Follower, Neighbor, SpeedMode, Steer, SteerAgent};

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
    /// Extra cost of walking one metre at `at`.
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
    fn from_points(pts: Vec<Vec3>) -> NavPath {
        let length = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
        NavPath { points: pts.into_iter().map(|pos| PathPoint { pos, kind: StepKind::Walk }).collect(), length }
    }
}

/// A corridor node: a hub's walk point (or, once built, an auto-node).
#[derive(Debug, Clone, PartialEq)]
struct Node {
    pos: Vec3,
    /// The AI hub it comes from.
    hub: Option<usize>,
    radius: f32,
}

/// Navigation data of one map.
#[derive(Debug, Clone)]
pub struct NavMesh {
    nodes: Vec<Node>,
    /// Directed edges: (to, cost) per node.
    edges: Vec<Vec<(u32, f32)>>,
    covers: Vec<CoverPoint>,
    /// Soldier barriers as (centre, half extents, rotation) checks.
    barriers: Vec<battle_scene::Barrier>,
    report: NavReport,
}

impl NavMesh {
    /// Builds the navigation data. Skeleton: graph only.
    pub fn build(scene: &BattleScene, _world: &SceneWorld, _cfg: &NavConfig) -> NavMesh {
        let start = std::time::Instant::now();
        let nav = &scene.nav;
        let nodes: Vec<Node> = nav
            .hubs
            .iter()
            .enumerate()
            .map(|(i, h)| Node {
                pos: Vec3::from(nav.walk_point(i).unwrap_or(h.position)),
                hub: Some(i),
                radius: h.radius,
            })
            .collect();
        let mut edges = vec![Vec::new(); nodes.len()];
        for l in &nav.links {
            if l.from >= nodes.len() || l.to >= nodes.len() {
                continue;
            }
            let cost = nodes[l.from].pos.distance(nodes[l.to].pos);
            edges[l.from].push((l.to as u32, cost));
            if !l.one_way {
                edges[l.to].push((l.from as u32, cost));
            }
        }
        let covers = cover::from_hints(scene);
        let report = NavReport {
            hubs_snapped: nodes.len(),
            links_valid: nav.links.len(),
            cover_points: covers.len(),
            build_ms: start.elapsed().as_secs_f64() * 1000.0,
            ..Default::default()
        };
        let barriers = scene.barriers.iter().filter(|b| b.blocks_soldiers()).cloned().collect();
        NavMesh { nodes, edges, covers, barriers, report }
    }

    /// Loads the cached build for this map and config from `cache_dir`
    /// (`out/nav`), or builds and writes it. Skeleton: always builds.
    pub fn load_or_build(
        scene: &BattleScene,
        world: &SceneWorld,
        cfg: &NavConfig,
        _cache_dir: Option<&Path>,
    ) -> NavMesh {
        NavMesh::build(scene, world, cfg)
    }

    pub fn report(&self) -> &NavReport {
        &self.report
    }

    /// The nearest walkable floor point within `max_dist` of `p`.
    /// Skeleton: the nearest corridor node within that distance.
    pub fn nearest_walkable(&self, p: Vec3, max_dist: f32) -> Option<Vec3> {
        let i = self.nearest_node(p)?;
        let q = self.nodes[i as usize].pos;
        (q.distance(p) <= max_dist).then_some(q)
    }

    /// A path from `req.from` to `req.to`.
    pub fn find_path(&self, req: &PathRequest, cost: &dyn PathCost) -> Result<NavPath, PathError> {
        let a = self.nearest_node(req.from).ok_or(PathError::StartOff)?;
        let b = self.nearest_node(req.to).ok_or(PathError::GoalOff)?;
        let route = self.node_route(a, b, &|x, y| cost.node_edge(x, y)).ok_or(PathError::NoRoute)?;
        let mut pts = vec![req.from];
        pts.extend(route.iter().map(|&n| self.nodes[n as usize].pos));
        pts.push(req.to);
        pts.dedup_by(|x, y| x.distance(*y) < 0.05);
        Ok(NavPath::from_points(pts))
    }

    /// True when a soldier can walk straight from `a` to `b`. Skeleton:
    /// the segment crosses no soldier barrier (no floor or wall checks).
    pub fn walkable_line(&self, a: Vec3, b: Vec3) -> bool {
        let n = (a.distance(b) / 0.5).ceil().max(1.0) as usize;
        (0..=n).all(|k| {
            let p = a.lerp(b, k as f32 / n as f32);
            !self.barriers.iter().any(|bar| bar.contains_xz(p.x, p.z))
        })
    }

    /// Corridor nodes: count, position, the AI hub each comes from.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn node_pos(&self, node: u32) -> Vec3 {
        self.nodes[node as usize].pos
    }

    pub fn node_hub(&self, node: u32) -> Option<usize> {
        self.nodes[node as usize].hub
    }

    /// The corridor node nearest to `p` (horizontal distance, then height).
    pub fn nearest_node(&self, p: Vec3) -> Option<u32> {
        let d = |n: &Node| {
            let h = (n.pos.x - p.x).hypot(n.pos.z - p.z);
            h + 0.5 * (n.pos.y - p.y).abs()
        };
        (0..self.nodes.len())
            .min_by(|&x, &y| d(&self.nodes[x]).total_cmp(&d(&self.nodes[y])).then(x.cmp(&y)))
            .map(|i| i as u32)
    }

    /// The cheapest node route from `from` to `to` with `extra(a, b)` added
    /// to each edge's length (flanking routes raise the primary route's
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
        let n = self.nodes.len();
        if from as usize >= n || to as usize >= n {
            return None;
        }
        let goal = self.nodes[to as usize].pos;
        let mut g = vec![f32::INFINITY; n];
        let mut prev = vec![u32::MAX; n];
        let mut open = BinaryHeap::new();
        g[from as usize] = 0.0;
        open.push(Open(self.nodes[from as usize].pos.distance(goal), from));
        while let Some(Open(_, u)) = open.pop() {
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
            for &(v, len) in &self.edges[u as usize] {
                let cost = g[u as usize] + len + extra(u, v).max(0.0);
                if cost < g[v as usize] {
                    g[v as usize] = cost;
                    prev[v as usize] = u;
                    open.push(Open(cost + self.nodes[v as usize].pos.distance(goal), v));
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
        out.extend(
            self.covers.iter().enumerate().filter(|(_, c)| c.pos.distance(p) <= radius).map(|(i, _)| CoverId(i as u32)),
        );
        out[start..]
            .sort_by(|a, b| self.cover(*a).pos.distance(p).total_cmp(&self.cover(*b).pos.distance(p)).then(a.cmp(b)));
    }

    /// A walkable point between `r0` and `r1` metres from `centre`.
    /// Skeleton: a random corridor node in that ring.
    pub fn random_point_near(&self, centre: Vec3, r0: f32, r1: f32, rng: &mut SimRng) -> Option<Vec3> {
        let ring: Vec<Vec3> =
            self.nodes.iter().map(|n| n.pos).filter(|p| (r0..=r1).contains(&p.distance(centre))).collect();
        (!ring.is_empty()).then(|| ring[rng.below(ring.len())])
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

    #[test]
    fn paths_run_along_the_graph() {
        let (_, nav) = arena();
        assert_eq!(nav.node_count(), 6);
        let from = Vec3::new(-20.0, 0.0, -19.0);
        let to = Vec3::new(20.0, 0.0, 9.0);
        let path = nav.find_path(&PathRequest::new(from, to), &Shortest).expect("a path");
        assert_eq!(path.points.first().unwrap().pos, from);
        assert_eq!(path.points.last().unwrap().pos, to);
        // cp1 -> centre -> cp2.
        assert!(path.points.iter().any(|p| p.pos.distance(Vec3::ZERO) < 0.1), "{path:?}");
        assert!(path.length > from.distance(to) - 1e-3);
    }

    #[test]
    fn extra_costs_change_the_route() {
        let (_, nav) = arena();
        let direct = nav.node_route(1, 2, &|_, _| 0.0).unwrap();
        assert_eq!(direct, vec![1, 2]);
        // Make the direct edge expensive: the route goes round by the wall.
        let around = nav.node_route(1, 2, &|a, b| if (a, b) == (1, 2) { 1000.0 } else { 0.0 }).unwrap();
        assert_eq!(around, vec![1, 4, 2]);
    }

    #[test]
    fn barriers_block_lines_and_hints_give_cover() {
        let (_, nav) = arena();
        assert!(!nav.walkable_line(Vec3::new(12.0, 0.0, -20.0), Vec3::new(12.0, 0.0, -12.0)));
        assert!(nav.walkable_line(Vec3::new(0.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0)));
        assert_eq!(nav.covers().len(), 2);
        let mut near = Vec::new();
        nav.covers_near(Vec3::new(-8.0, 0.0, 0.0), 3.0, &mut near);
        assert_eq!(near.len(), 1);
    }
}
