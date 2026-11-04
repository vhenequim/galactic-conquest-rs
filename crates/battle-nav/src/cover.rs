//! Cover points: where a soldier can hide from some directions and fire
//! from a peek position.
//!
//! Generation: walkable cells on the edge of the walkable area cast 32
//! horizontal rays of 1 m against bullet-blocking shapes at 0.9 m and
//! 1.4 m above the floor. At least four neighbouring rays (34 degrees of
//! wall) blocked at 0.9 m make cover; Low when the wall's centre is open at 1.4 m, High
//! when blocked there too. The wall direction gives the normal. High
//! points peek left and right (0.7 m sideways, or up to 1.3 m when that
//! clears a corner, open toward the wall's side), Low points peek over.
//! Points within 1.2 m merge, the map's Cover hints first (each kept only
//! where the geometry confirms it, with its hint index); the
//! [`CoverPoint::protect`] table records, per stance and sector, the
//! distance to the first bullet blocker up to 3 m.

use battle_scene::{BattleScene, HintKind};
use battle_sim::SceneWorld;
use battle_sim::collide::CollisionWorld;
use glam::Vec3;
use rayon::prelude::*;

use crate::grid::Grid;
use crate::search::line;

/// An index into [`crate::NavMesh::covers`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CoverId(pub u32);

/// How tall the cover is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverHeight {
    /// Hides a crouched soldier (blocks at 0.9 m, open at 1.4 m): fire over it standing.
    Low,
    /// Hides a standing soldier: fire from a side peek.
    High,
}

/// One cover point.
#[derive(Debug, Clone, PartialEq)]
pub struct CoverPoint {
    /// Feet position on the floor.
    pub pos: Vec3,
    /// Horizontal unit vector pointing away from the wall, towards where
    /// the soldier stands relative to it.
    pub normal: Vec3,
    pub height: CoverHeight,
    /// Peek positions: left, right, over (Low only). Left and right as
    /// seen by a soldier facing the wall (along `-normal`).
    pub peek: [Option<Vec3>; 3],
    /// Per stance (crouched, standing) and 16 sectors around (see
    /// [`sector_of`]): distance to the first bullet blocker in decimetres,
    /// 0 for open, up to 3 m.
    pub protect: [[u8; 16]; 2],
    /// The hint node it comes from (index into `BattleScene::hints`).
    pub hint: Option<u16>,
}

/// A Snipe hint on the navgrid: a long-range hold spot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnipeSpot {
    /// Feet position on the floor.
    pub pos: Vec3,
    /// Horizontal unit vector the hint faces.
    pub facing: Vec3,
    /// Index into `BattleScene::hints`.
    pub hint: u16,
}

/// Heights of the cover rays above the floor: crouched chest, standing chest.
pub const COVER_HEIGHTS: [f32; 2] = [0.9, 1.4];
/// Length of the generation rays, metres.
const PROBE: f32 = 1.0;
/// Range of the protect table, metres.
const PROTECT_RANGE: f32 = 3.0;
/// Points closer than this merge, metres.
const MERGE: f32 = 1.2;
/// Sideways offsets tried for a peek, metres.
const PEEK_OFFSETS: [f32; 3] = [0.7, 1.0, 1.3];

/// The sector (0..16) of a horizontal direction: 0 along +Z, 4 along +X.
pub fn sector_of(dir: Vec3) -> usize {
    let a = dir.x.atan2(dir.z).rem_euclid(std::f32::consts::TAU);
    ((a / std::f32::consts::TAU * 16.0).round() as usize) % 16
}

/// The horizontal unit direction of a sector.
pub fn sector_dir(s: usize) -> Vec3 {
    let a = (s % 16) as f32 / 16.0 * std::f32::consts::TAU;
    Vec3::new(a.sin(), 0.0, a.cos())
}

/// A cover candidate from the ray test at one floor point.
#[derive(Debug, Clone, Copy)]
struct Probe {
    normal: Vec3,
    height: CoverHeight,
    /// Blocked rays in the longest run at 0.9 m.
    run: u32,
}

/// Directions of the generation rays.
const PROBE_RAYS: usize = 32;
/// Neighbouring blocked rays that make cover (about 34 degrees of wall).
const PROBE_RUN: usize = 4;

fn probe_dir(k: usize) -> Vec3 {
    let a = (k % PROBE_RAYS) as f32 / PROBE_RAYS as f32 * std::f32::consts::TAU;
    Vec3::new(a.sin(), 0.0, a.cos())
}

/// The ray test at a floor point: `None` unless at least [`PROBE_RUN`]
/// neighbouring rays of [`PROBE_RAYS`] are blocked at 0.9 m.
fn probe(world: &SceneWorld, pos: Vec3) -> Option<Probe> {
    let low = pos + Vec3::Y * COVER_HEIGHTS[0];
    let mut blocked = [false; PROBE_RAYS];
    for (k, b) in blocked.iter_mut().enumerate() {
        *b = world.ray(low, probe_dir(k), PROBE).is_some();
    }
    let count = blocked.iter().filter(|&&b| b).count();
    if count < PROBE_RUN {
        return None;
    }
    // The longest circular run of blocked rays.
    let (mut best_len, mut best_start) = (0usize, 0usize);
    if count == PROBE_RAYS {
        best_len = PROBE_RAYS;
    } else {
        let first_open = blocked.iter().position(|&b| !b).unwrap_or(0);
        let mut len = 0;
        let mut start = 0;
        for k in 1..=PROBE_RAYS {
            let s = (first_open + k) % PROBE_RAYS;
            if blocked[s] {
                if len == 0 {
                    start = s;
                }
                len += 1;
                if len > best_len {
                    best_len = len;
                    best_start = start;
                }
            } else {
                len = 0;
            }
        }
    }
    if best_len < PROBE_RUN {
        return None;
    }
    let mut wall = Vec3::ZERO;
    for k in 0..best_len {
        wall += probe_dir(best_start + k);
    }
    let wall = Vec3::new(wall.x, 0.0, wall.z).try_normalize()?;
    let a = wall.x.atan2(wall.z).rem_euclid(std::f32::consts::TAU);
    let centre = ((a / std::f32::consts::TAU * PROBE_RAYS as f32).round() as usize) % PROBE_RAYS;
    let high_ray = |k: usize| world.ray(pos + Vec3::Y * COVER_HEIGHTS[1], probe_dir(k), PROBE).is_some();
    let high =
        high_ray(centre) && (high_ray((centre + 1) % PROBE_RAYS) || high_ray((centre + PROBE_RAYS - 1) % PROBE_RAYS));
    Some(Probe { normal: -wall, height: if high { CoverHeight::High } else { CoverHeight::Low }, run: best_len as u32 })
}

/// Peeks and the protect table of a point.
fn finish(g: &Grid, world: &SceneWorld, pos: Vec3, p: &Probe, hint: Option<u16>) -> CoverPoint {
    let facing = -p.normal;
    let right = Vec3::new(-facing.z, 0.0, facing.x);
    let open_from = |q: Vec3| world.ray(q + Vec3::Y * COVER_HEIGHTS[1], facing, 1.5).is_none();
    let mut peek = [None; 3];
    match p.height {
        CoverHeight::High => {
            for (k, side) in [-right, right].into_iter().enumerate() {
                // The nearest open offset: a point a little short of a corner still peeks round it.
                for off in PEEK_OFFSETS {
                    let q = pos + side * off;
                    let Some(c) = g.cell_at(q, g.step, g.step) else { break };
                    let q = Vec3::new(q.x, g.y[c as usize], q.z);
                    if line(g, pos, q).is_none() {
                        break;
                    }
                    if open_from(q) {
                        peek[k] = Some(q);
                        break;
                    }
                }
            }
        }
        CoverHeight::Low => {
            if open_from(pos) {
                peek[2] = Some(pos);
            }
        }
    }
    let mut protect = [[0u8; 16]; 2];
    for (k, h) in COVER_HEIGHTS.iter().enumerate() {
        let o = pos + Vec3::Y * *h;
        for (s, slot) in protect[k].iter_mut().enumerate() {
            if let Some(hit) = world.ray(o, sector_dir(s), PROTECT_RANGE) {
                *slot = (hit.distance * 10.0).round().clamp(1.0, 30.0) as u8;
            }
        }
    }
    CoverPoint { pos, normal: p.normal, height: p.height, peek, protect, hint }
}

/// What cover generation found.
#[derive(Debug, Clone, Default)]
pub(crate) struct CoverStats {
    pub hints: usize,
    pub hints_confirmed: usize,
}

/// Generates the cover points and snipe spots.
pub(crate) fn generate(
    g: &Grid,
    world: &SceneWorld,
    scene: &BattleScene,
) -> (Vec<CoverPoint>, Vec<SnipeSpot>, CoverStats) {
    let mut stats = CoverStats::default();
    // Hints: the best confirmed cell within 1.5 m of each Cover hint.
    let hint_list: Vec<(usize, Vec3)> = scene
        .hints
        .iter()
        .enumerate()
        .filter(|(_, h)| h.kind == HintKind::Cover)
        .map(|(i, h)| (i, Vec3::from(h.pose.translation)))
        .collect();
    stats.hints = hint_list.len();
    let hinted: Vec<Option<(u32, Probe, u16)>> = hint_list
        .par_iter()
        .map(|&(i, t)| {
            let hint = u16::try_from(i).ok()?;
            let r = (1.5 / g.cell).ceil() as i32;
            let (cx, cz) = (((t.x - g.x0) / g.cell).floor() as i32, ((t.z - g.z0) / g.cell).floor() as i32);
            let mut best: Option<(u32, f32, u32, Probe)> = None;
            for iz in cz - r..=cz + r {
                for ix in cx - r..=cx + r {
                    let Some(col) = g.col_index(ix, iz) else { continue };
                    for c in g.layers(col) {
                        let p = g.pos(c);
                        let h = (p.x - t.x).hypot(p.z - t.z);
                        if h > 1.5 || (p.y - t.y).abs() > 1.5 {
                            continue;
                        }
                        let Some(pr) = probe(world, p) else { continue };
                        let better = best.is_none_or(|(br, bh, bc, _)| {
                            pr.run > br || (pr.run == br && (h < bh || (h == bh && c < bc)))
                        });
                        if better {
                            best = Some((pr.run, h, c, pr));
                        }
                    }
                }
            }
            best.map(|(_, _, c, pr)| (c, pr, hint))
        })
        .collect();
    stats.hints_confirmed = hinted.iter().flatten().count();

    // Geometry: every cell on the edge of the walkable area.
    let edge: Vec<u32> = (0..g.len() as u32).filter(|&c| g.nbr[c as usize].contains(&crate::grid::NONE)).collect();
    let found: Vec<Option<(u32, Probe)>> = edge.par_iter().map(|&c| probe(world, g.pos(c)).map(|p| (c, p))).collect();

    // Merge: hints first, then longer walls, then cell order.
    let mut cands: Vec<(u32, Probe, Option<u16>)> =
        hinted.into_iter().flatten().map(|(c, p, h)| (c, p, Some(h))).collect();
    let mut geo: Vec<(u32, Probe)> = found.into_iter().flatten().collect();
    geo.sort_by(|a, b| b.1.run.cmp(&a.1.run).then(a.0.cmp(&b.0)));
    cands.extend(geo.into_iter().map(|(c, p)| (c, p, None)));
    let bucket = |p: Vec3| ((p.x / MERGE).floor() as i32, (p.z / MERGE).floor() as i32);
    let mut taken: std::collections::BTreeMap<(i32, i32), Vec<Vec3>> = std::collections::BTreeMap::new();
    let mut chosen: Vec<(Vec3, Probe, Option<u16>)> = Vec::new();
    for (c, p, hint) in cands {
        let pos = g.pos(c);
        let (bx, bz) = bucket(pos);
        let near = (bx - 1..=bx + 1).any(|x| {
            (bz - 1..=bz + 1).any(|z| {
                taken.get(&(x, z)).is_some_and(|v| {
                    v.iter().any(|q| (q.x - pos.x).hypot(q.z - pos.z) < MERGE && (q.y - pos.y).abs() < 1.0)
                })
            })
        });
        if near {
            continue;
        }
        taken.entry((bx, bz)).or_default().push(pos);
        chosen.push((pos, p, hint));
    }
    let covers: Vec<CoverPoint> = chosen.par_iter().map(|(pos, p, hint)| finish(g, world, *pos, p, *hint)).collect();

    // Snipe hints snapped onto the grid.
    let snipes = scene
        .hints
        .iter()
        .enumerate()
        .filter(|(_, h)| h.kind == HintKind::Snipe)
        .filter_map(|(i, h)| {
            let t = Vec3::from(h.pose.translation);
            let c = g.nearest_cell(t, 2.0)?;
            let r = h.pose.rotation;
            let facing = Vec3::new(r[0][2], 0.0, r[2][2]).normalize_or(Vec3::Z);
            Some(SnipeSpot { pos: g.pos(c), facing, hint: u16::try_from(i).ok()? })
        })
        .collect();
    (covers, snipes, stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sectors_go_round() {
        assert_eq!(sector_of(Vec3::Z), 0);
        assert_eq!(sector_of(Vec3::X), 4);
        assert_eq!(sector_of(Vec3::NEG_Z), 8);
        assert_eq!(sector_of(Vec3::NEG_X), 12);
        for s in 0..16 {
            assert_eq!(sector_of(sector_dir(s)), s);
        }
    }
}
