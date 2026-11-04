//! Searches on the navgrid: A* with an octile heuristic, bounded Dijkstra
//! floods, the supercover line test behind [`crate::NavMesh::walkable_line`]
//! and string pulling. Every search breaks ties by cell index, so results
//! never depend on thread or call order.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

use glam::Vec3;

use crate::grid::{BARRIER, BARRIER_COST, CROUCH, DIRS, Grid, HAS_OFF, HAS_OFF_IN, NONE};
use crate::{LinkMask, PathError, PathPoint, StepKind};

/// Path cost multiplier of crouch-only cells.
pub(crate) const CROUCH_COST: f32 = 1.5;
/// Longest segment string pulling tries, metres.
const MAX_PULL: f32 = 60.0;

/// An open-list entry: smallest `f` first, then the lower cell.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Open {
    f: f32,
    cell: u32,
}

impl Eq for Open {}

impl PartialOrd for Open {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Open {
    fn cmp(&self, o: &Self) -> Ordering {
        o.f.total_cmp(&self.f).then(o.cell.cmp(&self.cell))
    }
}

/// Per-thread search buffers, reset by a generation stamp.
#[derive(Default)]
pub(crate) struct Scratch {
    g: Vec<f32>,
    parent: Vec<u32>,
    stamp: Vec<u32>,
    closed: Vec<u32>,
    generation: u32,
    heap: BinaryHeap<Open>,
}

impl Scratch {
    fn reset(&mut self, n: usize) {
        if self.g.len() != n {
            self.g = vec![f32::INFINITY; n];
            self.parent = vec![u32::MAX; n];
            self.stamp = vec![0; n];
            self.closed = vec![0; n];
            self.generation = 0;
        }
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.stamp.iter_mut().for_each(|s| *s = 0);
            self.closed.iter_mut().for_each(|s| *s = 0);
            self.generation = 1;
        }
        self.heap.clear();
    }

    fn g(&self, c: u32) -> f32 {
        if self.stamp[c as usize] == self.generation { self.g[c as usize] } else { f32::INFINITY }
    }

    fn set(&mut self, c: u32, g: f32, parent: u32) {
        self.stamp[c as usize] = self.generation;
        self.g[c as usize] = g;
        self.parent[c as usize] = parent;
    }

    fn is_closed(&self, c: u32) -> bool {
        self.closed[c as usize] == self.generation
    }

    fn close(&mut self, c: u32) {
        self.closed[c as usize] = self.generation;
    }

    /// The cells from the search's source to `c`, in order.
    fn chain(&self, c: u32) -> Vec<u32> {
        let mut out = vec![c];
        let mut cur = c;
        while self.parent[cur as usize] != u32::MAX {
            cur = self.parent[cur as usize];
            out.push(cur);
        }
        out.reverse();
        out
    }
}

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::new(Scratch::default());
}

/// Runs `f` with this thread's scratch buffers sized for `n` cells.
pub(crate) fn with_scratch<R>(n: usize, f: impl FnOnce(&mut Scratch) -> R) -> R {
    SCRATCH.with(|s| {
        let mut s = s.borrow_mut();
        s.reset(n);
        f(&mut s)
    })
}

/// True when the step kind is allowed by the mask.
pub(crate) fn allowed(kind: StepKind, links: LinkMask) -> bool {
    match kind {
        StepKind::Jump => links.jumps,
        StepKind::Drop => links.drops,
        StepKind::Mantle => links.mantles,
        StepKind::Walk | StepKind::Crouch => true,
    }
}

/// Calls `f(next, cost)` for every move out of `c` (forward) or into `c`
/// (reverse), with base costs in metres.
#[inline]
fn moves(g: &Grid, c: u32, reverse: bool, links: LinkMask, mut f: impl FnMut(u32, f32)) {
    let ci = c as usize;
    let y = g.y[ci];
    let col = g.col_of[ci] as usize;
    let nx = g.nx as isize;
    let lens = [g.cell, g.cell * std::f32::consts::SQRT_2];
    let here = g.flags[ci];
    let nb = &g.nbr[ci];
    for d in 0..8 {
        let l = nb[d];
        if l == NONE {
            continue;
        }
        // A stored neighbour is always inside the grid.
        let ncol = (col as isize + DIRS[d].1 as isize * nx + DIRS[d].0 as isize) as usize;
        let o = g.col_start[ncol] + l as u32;
        let dy = g.y[o as usize] - y;
        let h = lens[usize::from(d >= 4)];
        let mut len = if dy.abs() < 0.05 { h } else { (h * h + dy * dy).sqrt() };
        // Entering (forward) or leaving (reverse) the cell the move is charged to.
        let into = if reverse { here } else { g.flags[o as usize] };
        if into & CROUCH != 0 {
            len *= CROUCH_COST;
        }
        if into & BARRIER != 0 {
            len *= BARRIER_COST;
        }
        f(o, len);
    }
    if reverse {
        if here & HAS_OFF_IN != 0 {
            for l in g.offs_into(c) {
                if allowed(l.kind, links) {
                    f(l.from, l.cost);
                }
            }
        }
    } else if here & HAS_OFF != 0 {
        for l in g.offs_from(c) {
            if allowed(l.kind, links) {
                f(l.to, l.cost);
            }
        }
    }
}

/// Octile distance between two cells' columns, metres.
pub(crate) fn octile(g: &Grid, a: u32, b: u32) -> f32 {
    let (ax, az) = g.col_xz(g.col_of[a as usize] as usize);
    let (bx, bz) = g.col_xz(g.col_of[b as usize] as usize);
    let (dx, dz) = ((ax - bx).abs() as f32, (az - bz).abs() as f32);
    let (lo, hi) = if dx < dz { (dx, dz) } else { (dz, dx) };
    (hi - lo + std::f32::consts::SQRT_2 * lo) * g.cell
}

/// A* from `start` to `goal`. `extra(cell)` is the added cost per metre of
/// entering a cell. Gives up after `max_expand` expansions or when the
/// cheapest open estimate exceeds `max_cost`. Returns the cells and the cost.
pub(crate) fn astar(
    g: &Grid,
    start: u32,
    goal: u32,
    links: LinkMask,
    extra: &dyn Fn(u32) -> f32,
    max_expand: u32,
    max_cost: f32,
) -> Result<(Vec<u32>, f32), PathError> {
    if start == goal {
        return Ok((vec![start], 0.0));
    }
    with_scratch(g.len(), |s| {
        s.set(start, 0.0, u32::MAX);
        s.heap.push(Open { f: octile(g, start, goal), cell: start });
        let mut expanded = 0u32;
        let mut cut = false;
        while let Some(Open { f, cell }) = s.heap.pop() {
            if s.is_closed(cell) {
                continue;
            }
            if cell == goal {
                return Ok((s.chain(goal), s.g(goal)));
            }
            if f > max_cost {
                cut = true;
                break;
            }
            s.close(cell);
            expanded += 1;
            if expanded > max_expand {
                return Err(PathError::Budget);
            }
            let gc = s.g(cell);
            moves(g, cell, false, links, |o, len| {
                if s.is_closed(o) {
                    return;
                }
                let cost = gc + len * (1.0 + extra(o).max(0.0));
                if cost < s.g(o) {
                    s.set(o, cost, cell);
                    s.heap.push(Open { f: cost + octile(g, o, goal), cell: o });
                }
            });
        }
        if cut { Err(PathError::Budget) } else { Err(PathError::NoRoute) }
    })
}

/// How far a [`flood`] goes: expansions, cost, cells wanted.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FloodLimits {
    pub max_expand: u32,
    pub max_cost: f32,
    pub want: usize,
}

/// A Dijkstra flood from `start` (forward, or backward along reversed
/// moves) until `max_expand` cells or `max_cost`. Calls `found(cell)` on
/// every settled cell; when it returns true the cell is collected with its
/// cost and its chain from `start` (for a backward flood, the chain runs
/// from `start` back toward the found cell; reverse it for travel order).
/// Stops early after `want` cells are collected. `extra` is the added cost
/// per metre of a cell, as for [`astar`].
pub(crate) fn flood(
    g: &Grid,
    start: u32,
    reverse: bool,
    links: LinkMask,
    limits: FloodLimits,
    extra: &dyn Fn(u32) -> f32,
    found: &dyn Fn(u32) -> bool,
) -> Vec<(u32, f32, Vec<u32>)> {
    let FloodLimits { max_expand, max_cost, want } = limits;
    with_scratch(g.len(), |s| {
        let mut out = Vec::new();
        s.set(start, 0.0, u32::MAX);
        s.heap.push(Open { f: 0.0, cell: start });
        let mut expanded = 0u32;
        while let Some(Open { f, cell }) = s.heap.pop() {
            if s.is_closed(cell) {
                continue;
            }
            if f > max_cost {
                break;
            }
            s.close(cell);
            if found(cell) {
                out.push((cell, f, s.chain(cell)));
                if out.len() >= want {
                    break;
                }
            }
            expanded += 1;
            if expanded > max_expand {
                break;
            }
            moves(g, cell, reverse, links, |o, len| {
                if s.is_closed(o) {
                    return;
                }
                let at = if reverse { cell } else { o };
                let cost = f + len * (1.0 + extra(at).max(0.0));
                if cost < s.g(o) {
                    s.set(o, cost, cell);
                    s.heap.push(Open { f: cost, cell: o });
                }
            });
        }
        out
    })
}

/// The step kind of the move from `a` to `b`, or `None` when no move links them.
pub(crate) fn step_kind(g: &Grid, a: u32, b: u32) -> Option<StepKind> {
    if let Some(d) = g.dir_between(a, b)
        && g.neighbour(a, d) == Some(b)
    {
        return Some(if g.crouch_only(b) { StepKind::Crouch } else { StepKind::Walk });
    }
    g.off_between(a, b).map(|l| l.kind)
}

/// Walks the supercover of the segment from `a` to `b` over walk links.
/// Returns `None` when the line leaves the walkable cells, else the flags
/// of every crossed cell or'ed together.
pub(crate) fn line(g: &Grid, a: Vec3, b: Vec3) -> Option<u8> {
    let start = g.cell_at(a, 0.75, 0.75).or_else(|| {
        // Feet touching a wall stand just outside the eroded cells.
        let c = g.nearest_cell(a, 0.5)?;
        (g.score(a, c) <= 0.5).then_some(c)
    })?;
    line_from(g, start, a, b)
}

/// [`line`] from a known start cell.
pub(crate) fn line_from(g: &Grid, start: u32, a: Vec3, b: Vec3) -> Option<u8> {
    let goal_col = g.col_at(b.x, b.z)?;
    // A start cell beside the point: trace from its centre.
    let a = if g.col_at(a.x, a.z) == Some(g.col_of[start as usize] as usize) { a } else { g.pos(start) };
    let mut cur = start;
    let mut flags = g.flags[cur as usize];
    let fx = (a.x - g.x0) / g.cell;
    let fz = (a.z - g.z0) / g.cell;
    let tx = (b.x - g.x0) / g.cell;
    let tz = (b.z - g.z0) / g.cell;
    let (mut ix, mut iz) = g.col_xz(g.col_of[cur as usize] as usize);
    let (dx, dz) = (tx - fx, tz - fz);
    let step_x: i32 = if dx > 0.0 { 1 } else { -1 };
    let step_z: i32 = if dz > 0.0 { 1 } else { -1 };
    let inv_x = if dx.abs() > 1e-9 { 1.0 / dx.abs() } else { f32::INFINITY };
    let inv_z = if dz.abs() > 1e-9 { 1.0 / dz.abs() } else { f32::INFINITY };
    // Parameter t (0..1 along the segment) of the next x and z boundaries.
    let next_bound = |f: f32, i: i32, s: i32| if s > 0 { (i + 1) as f32 - f } else { f - i as f32 };
    let mut t_x = if inv_x.is_finite() { next_bound(fx, ix, step_x).max(0.0) * inv_x } else { f32::INFINITY };
    let mut t_z = if inv_z.is_finite() { next_bound(fz, iz, step_z).max(0.0) * inv_z } else { f32::INFINITY };
    let (gx, gz) = g.col_xz(goal_col);
    let max_steps = ((gx - ix).abs() + (gz - iz).abs() + 4) as usize;
    for _ in 0..max_steps {
        if (ix, iz) == (gx, gz) {
            return ((g.y[cur as usize] - b.y).abs() <= 1.0).then_some(flags);
        }
        let (mut mx, mut mz) = if (t_x - t_z).abs() < 1e-5 {
            (step_x, step_z)
        } else if t_x < t_z {
            (step_x, 0)
        } else {
            (0, step_z)
        };
        // Never step past the goal's row or column (an end on a cell corner ties at t = 1).
        if ix == gx {
            mx = 0;
        }
        if iz == gz {
            mz = 0;
        }
        if (mx, mz) == (0, 0) {
            mx = (gx - ix).signum();
            mz = if mx == 0 { (gz - iz).signum() } else { 0 };
        }
        let d = DIRS.iter().position(|&v| v == (mx, mz))?;
        cur = g.neighbour(cur, d)?;
        flags |= g.flags[cur as usize];
        if mx != 0 {
            ix += mx;
            t_x += inv_x;
        }
        if mz != 0 {
            iz += mz;
            t_z += inv_z;
        }
    }
    None
}

/// Turns a cell path into a smoothed path: `first` and `last` replace the
/// end cells' centres; off-mesh steps and stance changes are kept as
/// corners; walk runs are string-pulled with [`line_from`].
pub(crate) fn smooth(g: &Grid, cells: &[u32], first: Vec3, last: Vec3) -> Vec<PathPoint> {
    let n = cells.len();
    if n == 0 {
        return Vec::new();
    }
    let pos = |i: usize| {
        if i == 0 {
            first
        } else if i == n - 1 {
            last
        } else {
            g.pos(cells[i])
        }
    };
    if n == 1 {
        let mut out = vec![PathPoint { pos: first, kind: StepKind::Walk }];
        if first.distance(last) > 0.05 {
            out.push(PathPoint { pos: last, kind: StepKind::Walk });
        }
        return out;
    }
    // Kind of the step into each cell.
    let kinds: Vec<StepKind> = (0..n)
        .map(|i| if i == 0 { StepKind::Walk } else { step_kind(g, cells[i - 1], cells[i]).unwrap_or(StepKind::Walk) })
        .collect();
    let off = |k: StepKind| matches!(k, StepKind::Jump | StepKind::Drop | StepKind::Mantle);
    // Corners that must stay: around off-mesh steps and stance changes.
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    for i in 1..n {
        if off(kinds[i]) || g.crouch_only(cells[i]) != g.crouch_only(cells[i - 1]) {
            keep[i] = true;
            keep[i - 1] = true;
        }
    }
    // Prefix counts of barrier cells on the cell path.
    let mut barriers = vec![0u32; n + 1];
    for i in 0..n {
        barriers[i + 1] = barriers[i] + u32::from(g.flags[cells[i] as usize] & BARRIER != 0);
    }
    let mut out = vec![PathPoint { pos: first, kind: StepKind::Walk }];
    let mut anchor = 0usize;
    while anchor < n - 1 {
        // The next kept corner bounds this run.
        let end = (anchor + 1..n).find(|&i| keep[i]).unwrap_or(n - 1);
        if off(kinds[anchor + 1]) {
            out.push(PathPoint { pos: pos(anchor + 1), kind: kinds[anchor + 1] });
            anchor += 1;
            continue;
        }
        let visible = |j: usize| {
            let (a, b) = (pos(anchor), pos(j));
            if a.distance(b) > MAX_PULL {
                return false;
            }
            // Not into barrier cells the cell path kept out of.
            line_from(g, cells[anchor], a, b).is_some_and(|f| f & BARRIER == 0 || barriers[j + 1] > barriers[anchor])
        };
        // Exponential then binary search for the farthest visible point.
        let mut good = anchor + 1;
        let mut stepn = 1usize;
        let mut bad = None;
        loop {
            let j = (anchor + stepn * 2).min(end);
            if j <= good {
                break;
            }
            if visible(j) {
                good = j;
                if j == end {
                    break;
                }
                stepn *= 2;
            } else {
                bad = Some(j);
                break;
            }
        }
        if let Some(mut hi) = bad {
            let mut lo = good;
            while hi - lo > 1 {
                let mid = (lo + hi) / 2;
                if visible(mid) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            good = lo;
        }
        let crouch = (anchor + 1..=good).any(|i| g.crouch_only(cells[i]));
        out.push(PathPoint { pos: pos(good), kind: if crouch { StepKind::Crouch } else { StepKind::Walk } });
        anchor = good;
    }
    out.dedup_by(|b, a| a.pos.distance(b.pos) < 0.05 && b.kind == StepKind::Walk);
    out
}

/// Removes loops from a cell path (a cell visited twice keeps only the
/// shortcut).
pub(crate) fn remove_loops(cells: &mut Vec<u32>) {
    let mut out: Vec<u32> = Vec::with_capacity(cells.len());
    let mut seen: std::collections::BTreeMap<u32, usize> = std::collections::BTreeMap::new();
    for &c in cells.iter() {
        if let Some(&i) = seen.get(&c) {
            for removed in out.drain(i + 1..) {
                seen.remove(&removed);
            }
        } else {
            seen.insert(c, out.len());
            out.push(c);
        }
    }
    *cells = out;
}
