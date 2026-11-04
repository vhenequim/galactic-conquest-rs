//! The corridor graph for long trips: the AI graph's hubs snapped onto the
//! navgrid, its soldier links validated by bounded grid searches, and
//! auto-nodes where the graph is sparse (rooms, roofs, the docking bay),
//! joined by validated grid paths. Every edge keeps its grid path, so a
//! long trip is a concatenation of stored paths, and all-pairs costs and
//! next hops make "which node toward" a lookup.

use std::collections::BinaryHeap;

use battle_scene::BattleScene;
use glam::Vec3;
use rayon::prelude::*;

use crate::grid::{Grid, NODE, OffLink};
use crate::search::{astar, octile};
use crate::{LinkMask, PathError, StepKind};

/// Auto-nodes connect to nodes within this distance, metres.
const AUTO_LINK_RANGE: f32 = 25.0;
/// At most this many auto connections per node.
const AUTO_LINK_COUNT: usize = 10;
/// Cost factor of a link walked against its one-way flag.
const AGAINST_ONE_WAY: f32 = 1.5;
/// Expansion budget of a validation search.
const VALIDATE_EXPAND: u32 = 400_000;
/// Longest jump link accepted, metres.
const MAX_JUMP: f32 = 8.0;

/// A corridor node.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Node {
    pub pos: Vec3,
    /// The AI hub it comes from (`None` for auto-nodes).
    pub hub: Option<usize>,
    pub radius: f32,
    pub cell: u32,
}

/// A directed corridor edge with its grid path.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Edge {
    pub to: u32,
    pub cost: f32,
    /// Cells from the edge's start node to its end node, both included.
    pub path: Vec<u32>,
}

/// The corridor graph.
#[derive(Debug, Clone, Default)]
pub(crate) struct Corridor {
    pub nodes: Vec<Node>,
    pub edges: Vec<Vec<Edge>>,
    /// All-pairs costs, `from * n + to`.
    pub dist: Vec<f32>,
    /// All-pairs first hops, `u16::MAX` for none.
    pub next: Vec<u16>,
    /// Per AI link: usable.
    pub link_ok: Vec<bool>,
    pub links_disabled: Vec<(usize, String)>,
    pub auto_nodes: usize,
}

impl Corridor {
    pub fn n(&self) -> usize {
        self.nodes.len()
    }

    pub fn dist(&self, a: u32, b: u32) -> f32 {
        self.dist[a as usize * self.n() + b as usize]
    }

    /// The node on `cell`, if any (binary search over node cells).
    pub fn node_at(&self, g: &Grid, cell: u32, sorted: &[(u32, u32)]) -> Option<u32> {
        if g.flags[cell as usize] & NODE == 0 {
            return None;
        }
        sorted.binary_search_by(|&(c, _)| c.cmp(&cell)).ok().map(|i| sorted[i].1)
    }
}

/// A validated edge: from node, to node, cost, grid path.
type EdgeFound = (u32, u32, f32, Vec<u32>);

/// Snaps every hub's walk point onto the nearest cell within its radius.
pub(crate) fn snap_hubs(g: &Grid, scene: &BattleScene) -> Vec<Result<u32, String>> {
    let nav = &scene.nav;
    (0..nav.hubs.len())
        .map(|i| {
            let w = Vec3::from(nav.walk_point(i).expect("hub exists"));
            let r = nav.hubs[i].radius.clamp(1.0, 12.0);
            snap(g, w, r, 1.5)
        })
        .collect()
}

/// The cell nearest to `w` within horizontal radius `r` and `max_dy` of
/// its height, ranked by horizontal distance plus twice the height
/// difference; else why none fits.
pub(crate) fn snap(g: &Grid, w: Vec3, r: f32, max_dy: f32) -> Result<u32, String> {
    let n = (r / g.cell).ceil() as i32;
    let (cx, cz) = (((w.x - g.x0) / g.cell).floor() as i32, ((w.z - g.z0) / g.cell).floor() as i32);
    let mut best: Option<(f32, u32)> = None;
    let mut nearest_any: Option<(f32, f32)> = None;
    for iz in cz - n..=cz + n {
        for ix in cx - n..=cx + n {
            let Some(col) = g.col_index(ix, iz) else { continue };
            for c in g.layers(col) {
                let p = g.pos(c);
                let h = (p.x - w.x).hypot(p.z - w.z);
                if h > r {
                    continue;
                }
                let dy = p.y - w.y;
                if nearest_any.is_none_or(|(bh, _)| h < bh) {
                    nearest_any = Some((h, dy));
                }
                if dy.abs() > max_dy {
                    continue;
                }
                let s = h + 2.0 * dy.abs();
                if best.is_none_or(|(bs, bc)| s < bs || (s == bs && c < bc)) {
                    best = Some((s, c));
                }
            }
        }
    }
    if let Some((_, c)) = best {
        return Ok(c);
    }
    match nearest_any {
        Some((h, dy)) => Err(format!(
            "the nearest walkable cell within {r:.1} m ({h:.1} m away) is {:.1} m {} the floor",
            dy.abs(),
            if dy > 0.0 { "above" } else { "below" }
        )),
        None => match g.nearest_cell(w, 10.0) {
            Some(c) => Err(format!("no walkable cell within {r:.1} m (nearest {:.1} m away)", g.pos(c).distance(w))),
            None => Err(format!("no walkable cell within {r:.1} m nor 10 m")),
        },
    }
}

/// Off-mesh jump links for the AI graph's jump links whose hubs snapped.
pub(crate) fn jump_links(scene: &BattleScene, hubs: &[Result<u32, String>], g: &Grid) -> Vec<OffLink> {
    let mut out = Vec::new();
    for l in &scene.nav.links {
        if !l.jump {
            continue;
        }
        let (Some(Ok(a)), Some(Ok(b))) = (hubs.get(l.from), hubs.get(l.to)) else { continue };
        let (pa, pb) = (g.pos(*a), g.pos(*b));
        let h = (pa.x - pb.x).hypot(pa.z - pb.z);
        if h > MAX_JUMP || a == b {
            continue;
        }
        let cost = pa.distance(pb) + 2.0;
        out.push(OffLink { from: *a, to: *b, kind: StepKind::Jump, cost });
        if !l.one_way {
            out.push(OffLink { from: *b, to: *a, kind: StepKind::Jump, cost });
        }
    }
    out
}

/// True when a cell path uses an off-mesh step (so its reverse is not a path).
fn has_offmesh(g: &Grid, path: &[u32]) -> bool {
    path.windows(2).any(|w| g.dir_between(w[0], w[1]).is_none_or(|d| g.neighbour(w[0], d) != Some(w[1])))
}

/// A validated grid path from `a` to `b` costing at most `limit`.
fn validate(g: &Grid, a: u32, b: u32, limit: f32) -> Result<(Vec<u32>, f32), PathError> {
    astar(g, a, b, LinkMask::default(), &|_| 0.0, VALIDATE_EXPAND, limit)
}

/// Builds the corridor on the pruned grid. `hubs` are the snapped hub
/// cells (already remapped to `g`).
pub(crate) fn build(g: &mut Grid, scene: &BattleScene, spacing: f32, hubs: &[Result<u32, String>]) -> Corridor {
    let nav = &scene.nav;
    let mut c = Corridor::default();
    let mut hub_node = vec![None; nav.hubs.len()];
    for (i, h) in hubs.iter().enumerate() {
        if let Ok(cell) = h {
            hub_node[i] = Some(c.nodes.len() as u32);
            c.nodes.push(Node { pos: g.pos(*cell), hub: Some(i), radius: nav.hubs[i].radius, cell: *cell });
        }
    }
    // Validate the AI links.
    type Found = Result<Vec<EdgeFound>, String>;
    let checked: Vec<Found> = nav
        .links
        .par_iter()
        .map(|l| {
            let (Some(a), Some(b)) = (hub_node.get(l.from).copied().flatten(), hub_node.get(l.to).copied().flatten())
            else {
                let bad = if hub_node.get(l.from).copied().flatten().is_none() { l.from } else { l.to };
                return Err(format!("hub {bad} ({}) did not snap", nav.hubs.get(bad).map_or("?", |h| &h.name)));
            };
            let (ca, cb) = (c.nodes[a as usize].cell, c.nodes[b as usize].cell);
            if l.jump {
                return if g.off_between(ca, cb).is_some() {
                    let cost = g.off_between(ca, cb).map_or(0.0, |o| o.cost);
                    let mut out = vec![(a, b, cost, vec![ca, cb])];
                    if let Some(o) = g.off_between(cb, ca) {
                        out.push((b, a, o.cost * if l.one_way { AGAINST_ONE_WAY } else { 1.0 }, vec![cb, ca]));
                    }
                    Ok(out)
                } else {
                    Err(format!("jump link longer than {MAX_JUMP} m"))
                };
            }
            let straight = g.pos(ca).distance(g.pos(cb));
            let limit = 3.0 * straight + 2.0;
            let fwd = validate(g, ca, cb, limit);
            let back = match &fwd {
                Ok((p, cost)) if !has_offmesh(g, p) => Ok((p.iter().rev().copied().collect::<Vec<u32>>(), *cost)),
                _ => validate(g, cb, ca, limit),
            };
            let bias = if l.one_way { AGAINST_ONE_WAY } else { 1.0 };
            let mut out = Vec::new();
            if let Ok((p, cost)) = fwd {
                out.push((a, b, cost, p));
            }
            if let Ok((p, cost)) = back {
                out.push((b, a, cost * bias, p));
            }
            if out.is_empty() {
                Err(format!("no grid path within 3x the straight distance ({straight:.1} m)"))
            } else {
                Ok(out)
            }
        })
        .collect();
    c.edges = vec![Vec::new(); c.nodes.len()];
    c.link_ok = vec![false; nav.links.len()];
    for (i, r) in checked.into_iter().enumerate() {
        match r {
            Ok(list) => {
                c.link_ok[i] = true;
                for (a, b, cost, path) in list {
                    add_edge(&mut c.edges, a, b, cost, path);
                }
            }
            Err(why) => c.links_disabled.push((i, why)),
        }
    }

    // Auto-nodes by farthest-point sampling on walking distance.
    let before = c.nodes.len();
    let mut dist = vec![f32::INFINITY; g.len()];
    let sources: Vec<u32> = c.nodes.iter().map(|n| n.cell).collect();
    relax(g, &sources, &mut dist);
    loop {
        let mut best: Option<(f32, u32)> = None;
        for (i, &d) in dist.iter().enumerate() {
            if best.is_none_or(|(bd, _)| d > bd) {
                best = Some((d, i as u32));
            }
        }
        let Some((d, cell)) = best else { break };
        if d <= spacing || c.nodes.len() >= 4000 {
            break;
        }
        c.nodes.push(Node { pos: g.pos(cell), hub: None, radius: spacing * 0.5, cell });
        relax(g, &[cell], &mut dist);
    }
    c.auto_nodes = c.nodes.len() - before;
    c.edges.resize(c.nodes.len(), Vec::new());
    for n in &c.nodes {
        g.flags[n.cell as usize] |= NODE;
    }

    // Connect nodes to nearby nodes (auto-nodes always, hubs to each other
    // where the AI graph has no link).
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    for a in 0..c.nodes.len() {
        let pa = c.nodes[a].pos;
        let mut near: Vec<(f32, usize)> = (0..c.nodes.len())
            .filter(|&b| b != a)
            .map(|b| (c.nodes[b].pos.distance(pa), b))
            .filter(|&(d, _)| d <= AUTO_LINK_RANGE)
            .collect();
        near.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        for &(_, b) in near.iter().take(AUTO_LINK_COUNT) {
            let (lo, hi) = (a.min(b) as u32, a.max(b) as u32);
            pairs.push((lo, hi));
        }
    }
    pairs.sort_unstable();
    pairs.dedup();
    pairs.retain(|&(a, b)| {
        !c.edges[a as usize].iter().any(|e| e.to == b) && !c.edges[b as usize].iter().any(|e| e.to == a)
    });
    let found: Vec<Vec<EdgeFound>> = pairs
        .par_iter()
        .map(|&(a, b)| {
            let (ca, cb) = (c.nodes[a as usize].cell, c.nodes[b as usize].cell);
            if g.comp[ca as usize] != g.comp[cb as usize]
                && !g.reaches(g.comp[ca as usize], g.comp[cb as usize])
                && !g.reaches(g.comp[cb as usize], g.comp[ca as usize])
            {
                return Vec::new();
            }
            let straight = g.pos(ca).distance(g.pos(cb));
            let limit = 2.0 * straight + 2.0;
            let mut out = Vec::new();
            let fwd = validate(g, ca, cb, limit);
            let back = match &fwd {
                Ok((p, cost)) if !has_offmesh(g, p) => Ok((p.iter().rev().copied().collect::<Vec<u32>>(), *cost)),
                _ => validate(g, cb, ca, limit),
            };
            if let Ok((p, cost)) = fwd {
                out.push((a, b, cost, p));
            }
            if let Ok((p, cost)) = back {
                out.push((b, a, cost, p));
            }
            out
        })
        .collect();
    for list in found {
        for (a, b, cost, path) in list {
            add_edge(&mut c.edges, a, b, cost, path);
        }
    }
    repair(g, &mut c);
    for e in &mut c.edges {
        e.sort_by_key(|x| x.to);
    }
    all_pairs(&mut c);
    c
}

fn add_edge(edges: &mut [Vec<Edge>], a: u32, b: u32, cost: f32, path: Vec<u32>) {
    let list = &mut edges[a as usize];
    if let Some(e) = list.iter_mut().find(|e| e.to == b) {
        if cost < e.cost {
            e.cost = cost;
            e.path = path;
        }
    } else {
        list.push(Edge { to: b, cost, path });
    }
}

/// Lowers `dist` with walking distances from `sources` (moves in both
/// directions), only where they improve.
fn relax(g: &Grid, sources: &[u32], dist: &mut [f32]) {
    #[derive(PartialEq)]
    struct Item(f32, u32);
    impl Eq for Item {}
    impl PartialOrd for Item {
        fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(o))
        }
    }
    impl Ord for Item {
        fn cmp(&self, o: &Self) -> std::cmp::Ordering {
            o.0.total_cmp(&self.0).then(o.1.cmp(&self.1))
        }
    }
    let mut heap = BinaryHeap::new();
    for &s in sources {
        dist[s as usize] = 0.0;
        heap.push(Item(0.0, s));
    }
    while let Some(Item(d, c)) = heap.pop() {
        if d > dist[c as usize] {
            continue;
        }
        let mut visit = |o: u32, len: f32| {
            let nd = d + len;
            if nd < dist[o as usize] {
                dist[o as usize] = nd;
                heap.push(Item(nd, o));
            }
        };
        for k in 0..8 {
            if let Some(o) = g.neighbour(c, k) {
                visit(o, if k < 4 { g.cell } else { g.cell * std::f32::consts::SQRT_2 });
            }
        }
        for l in g.offs_from(c) {
            visit(l.to, l.cost);
        }
        let ins: Vec<(u32, f32)> = g.offs_into(c).map(|l| (l.from, l.cost)).collect();
        for (o, len) in ins {
            visit(o, len);
        }
    }
}

/// Joins corridor pieces that the grid connects: for every pair of
/// corridor components whose nodes share a grid component, the closest
/// node pair gets an unbounded grid path.
fn repair(g: &Grid, c: &mut Corridor) {
    for _ in 0..64 {
        let n = c.nodes.len();
        let mut parent: Vec<usize> = (0..n).collect();
        fn find(p: &mut [usize], mut x: usize) -> usize {
            while p[x] != x {
                p[x] = p[p[x]];
                x = p[x];
            }
            x
        }
        for (a, list) in c.edges.iter().enumerate() {
            for e in list {
                let (ra, rb) = (find(&mut parent, a), find(&mut parent, e.to as usize));
                if ra != rb {
                    parent[ra.max(rb)] = ra.min(rb);
                }
            }
        }
        let roots: Vec<usize> = (0..n).map(|i| find(&mut parent, i)).collect();
        // The closest pair of nodes in different pieces of one grid component.
        let mut best: Option<(f32, usize, usize)> = None;
        for a in 0..n {
            for b in a + 1..n {
                if roots[a] == roots[b] {
                    continue;
                }
                let (ca, cb) = (c.nodes[a].cell, c.nodes[b].cell);
                if g.comp[ca as usize] != g.comp[cb as usize] {
                    continue;
                }
                let d = octile(g, ca, cb);
                if best.is_none_or(|(bd, _, _)| d < bd) {
                    best = Some((d, a, b));
                }
            }
        }
        let Some((_, a, b)) = best else { return };
        let (ca, cb) = (c.nodes[a].cell, c.nodes[b].cell);
        match validate(g, ca, cb, f32::INFINITY) {
            Ok((p, cost)) => {
                let back: Vec<u32> = p.iter().rev().copied().collect();
                add_edge(&mut c.edges, a as u32, b as u32, cost, p);
                add_edge(&mut c.edges, b as u32, a as u32, cost, back);
            }
            Err(_) => return,
        }
    }
}

/// All-pairs costs and first hops by a Dijkstra per source.
fn all_pairs(c: &mut Corridor) {
    let n = c.nodes.len();
    let rows: Vec<(Vec<f32>, Vec<u16>)> = (0..n)
        .into_par_iter()
        .map(|s| {
            let mut dist = vec![f32::INFINITY; n];
            let mut first = vec![u16::MAX; n];
            let mut done = vec![false; n];
            #[derive(PartialEq)]
            struct Item(f32, u32);
            impl Eq for Item {}
            impl PartialOrd for Item {
                fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
                    Some(self.cmp(o))
                }
            }
            impl Ord for Item {
                fn cmp(&self, o: &Self) -> std::cmp::Ordering {
                    o.0.total_cmp(&self.0).then(o.1.cmp(&self.1))
                }
            }
            let mut heap = BinaryHeap::new();
            dist[s] = 0.0;
            first[s] = s as u16;
            heap.push(Item(0.0, s as u32));
            while let Some(Item(d, u)) = heap.pop() {
                if done[u as usize] {
                    continue;
                }
                done[u as usize] = true;
                for e in &c.edges[u as usize] {
                    let nd = d + e.cost;
                    if nd < dist[e.to as usize] {
                        dist[e.to as usize] = nd;
                        first[e.to as usize] = if u as usize == s { e.to as u16 } else { first[u as usize] };
                        heap.push(Item(nd, e.to));
                    }
                }
            }
            (dist, first)
        })
        .collect();
    c.dist = Vec::with_capacity(n * n);
    c.next = Vec::with_capacity(n * n);
    for (d, f) in rows {
        c.dist.extend(d);
        c.next.extend(f);
    }
}
