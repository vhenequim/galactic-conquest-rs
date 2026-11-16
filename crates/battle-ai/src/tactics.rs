//! Killzone-style position evaluation (design 5.6) and the tactical path
//! cost. Candidates are cover points within the search radius plus ring
//! samples around the bot; each is scored for cover from the primary
//! threat (the nav module's protect table as a cheap filter when it is
//! filled in, then rays), a peek pose that can fire back, range, cover
//! from other threats, distance, the objective, spacing from friends and
//! their lines of fire; the pick is a softmax over the best five (the
//! contact reaction has its own rules, [`Purpose::React`]). Threat
//! positions are percepts (remembered contacts), never true positions.

use std::cell::RefCell;
use std::collections::HashMap;

use battle_nav::{CoverHeight, NavMesh, PathCost, sector_of};
use battle_scene::BattleScene;
use battle_sim::SceneWorld;
use battle_sim::rng::SimRng;
use glam::Vec3;

use crate::util::{angle_between, flat, floor_at, in_region, segment_distance};

/// Heights above the feet used by the cover tests.
pub const CROUCH_CHEST: f32 = 0.75;
pub const CROUCH_HEAD: f32 = 1.15;
pub const STAND_CHEST: f32 = 1.2;
pub const STAND_HEAD: f32 = 1.7;
pub const STAND_EYE: f32 = 1.75;
/// Ring samples added to the cover points.
pub const RING_SAMPLES: usize = 12;

/// What the position is wanted for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Cover,
    /// Break line of sight from every threat, toward friends.
    Retreat,
    /// Cover that also comes at the primary threat from the side.
    Flank,
    /// The contact reaction (`docs/design/reactive-bots.md` 3.2): the
    /// nearest spot that hides from the threat's estimated direction and
    /// 15 degrees either side of it, reached without running toward the
    /// threat and, when the threat can see the bot, breaking its line
    /// within [`REACT_BREAK`].
    React,
    /// S3 (`docs/design/s3-classes.md` 3.6): a sniper spot with long lines
    /// to the objective's approaches. The skeleton scores it as [`Purpose::Cover`];
    /// the arms module gives it its own score.
    Overwatch,
    /// S3 (1.8): a cover spot near a held point. The skeleton scores it as
    /// [`Purpose::Cover`]; the squads-orders module filters spots by the point.
    Hold,
}

/// A reaction's path must leave the threat's sight within this when the
/// threat sees the bot (about half a second of sprinting), metres.
pub const REACT_BREAK: f32 = 5.0;
/// A spot this close to where a friend stands is taken, metres.
const CROWD: f32 = 1.2;
/// Distances of the reaction's step-behind samples, metres.
const STEP_BEHIND: [f32; 3] = [1.5, 2.5, 3.5];
/// A reaction's path may run toward the threat for at most this, metres.
pub const REACT_TOWARD: f32 = 2.0;
/// The reaction's direction error margin, degrees.
pub const REACT_FAN: f32 = 15.0;
/// A reaction stops scoring candidates whose best possible score is this
/// far below the best so far (at temperature 0.05 they would never be picked).
const REACT_CUTOFF: f32 = 0.5;

/// A chosen position.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub pos: Vec3,
    /// Hides a standing soldier (peek from the side); otherwise crouch behind it.
    pub high: bool,
    /// Peek positions with whether they are stand-up peeks (over the top).
    pub peeks: Vec<Vec3>,
    pub covered: bool,
    pub score: f32,
}

/// The inputs of one evaluation.
pub struct Evaluation<'a> {
    pub scene: &'a BattleScene,
    pub world: &'a SceneWorld,
    pub nav: &'a NavMesh,
    pub me: Vec3,
    /// Threat chest positions, the primary first.
    pub threats: &'a [Vec3],
    /// Friends' feet.
    pub friends: &'a [Vec3],
    /// Positions claimed by friends.
    pub claims: &'a [Vec3],
    /// The objective post, for Capture and Defend.
    pub objective: Option<usize>,
    /// Inside the objective with enemies around: cover inside counts double.
    pub objective_focus: bool,
    pub purpose: Purpose,
    pub radius: f32,
    pub max_candidates: usize,
    pub temperature: f32,
    /// Score of a peek pose that sees the primary threat (1.5; more for a
    /// squad's contact drill, whose members should fire back from cover).
    pub peek_weight: f32,
    /// [`Purpose::React`]: the threat can see the bot, so the path must
    /// break its line early.
    pub seen: bool,
    /// [`Purpose::React`] inside a capture region: only spots inside it,
    /// when there are any.
    pub region: Option<usize>,
}

impl Evaluation<'_> {
    /// The default peek weight.
    pub const PEEK_WEIGHT: f32 = 1.5;
}

/// The three rays of [`Purpose::React`]: hidden (crouched) from the threat
/// estimate and from points 15 degrees either side of it at its distance.
pub fn hides_fan(world: &SceneWorld, p: Vec3, threat: Vec3) -> (bool, bool) {
    let (crouch, stand) = hides(world, p, threat);
    if !crouch {
        return (false, false);
    }
    let to = threat - p;
    let mut stand_all = stand;
    for deg in [-REACT_FAN, REACT_FAN] {
        let (s, c) = deg.to_radians().sin_cos();
        let t = p + Vec3::new(to.x * c + to.z * s, to.y, -to.x * s + to.z * c);
        let (cr, st) = hides(world, p, t);
        if !cr {
            return (false, false);
        }
        stand_all &= st;
    }
    (true, stand_all)
}

/// Metres along the straight line from `from` to `to` (1 m steps) until a
/// standing chest is hidden from `threat`, and the share of the steps it can
/// see. A line that never breaks returns its length.
pub fn path_exposure(world: &SceneWorld, from: Vec3, to: Vec3, threat: Vec3) -> (f32, f32) {
    let len = flat(to - from).length();
    let steps = (len.ceil() as usize).clamp(1, 16);
    let eye = threat_eye(threat);
    let (mut first, mut seen) = (None, 0usize);
    for k in 1..=steps {
        let q = from.lerp(to, k as f32 / steps as f32);
        if world.clear_line(eye, q + Vec3::Y * STAND_CHEST) {
            seen += 1;
        } else if first.is_none() {
            first = Some(len * k as f32 / steps as f32);
        }
    }
    (first.unwrap_or(len), seen as f32 / steps as f32)
}

/// The eye of a threat at chest `c`.
fn threat_eye(c: Vec3) -> Vec3 {
    c + Vec3::Y * 0.45
}

/// 1 inside 15..40 m, falling to 0 at 5 m and 70 m.
pub fn in_range(d: f32) -> f32 {
    if d < 15.0 {
        ((d - 5.0) / 10.0).clamp(0.0, 1.0)
    } else if d <= 40.0 {
        1.0
    } else {
        (1.0 - (d - 40.0) / 30.0).clamp(0.0, 1.0)
    }
}

/// How a position hides from a threat: (crouched hidden, standing hidden).
pub fn hides(world: &SceneWorld, p: Vec3, threat: Vec3) -> (bool, bool) {
    let eye = threat_eye(threat);
    if world.clear_line(eye, p + Vec3::Y * CROUCH_HEAD) || world.clear_line(eye, p + Vec3::Y * CROUCH_CHEST) {
        return (false, false);
    }
    let stand = !world.clear_line(eye, p + Vec3::Y * STAND_HEAD);
    (true, stand)
}

/// Peek positions of a spot facing `threat`: stand up (Low) or step out
/// 0.8 m to either side (High).
fn peeks(p: Vec3, threat: Vec3, high: bool) -> Vec<Vec3> {
    if !high {
        return vec![p];
    }
    let to = flat(threat - p).normalize_or(Vec3::Z);
    let side = Vec3::new(-to.z, 0.0, to.x);
    vec![p - side * 0.8, p + side * 0.8]
}

/// Scores the candidates and picks one (`None` when nothing is worth going to).
pub fn evaluate(ev: &Evaluation<'_>, rng: &mut SimRng) -> Option<Spot> {
    let primary = *ev.threats.first()?;
    let react = ev.purpose == Purpose::React;
    let mut cands: Vec<(Vec3, Option<&battle_nav::CoverPoint>)> = Vec::new();
    let mut ids = Vec::new();
    ev.nav.covers_near(ev.me, ev.radius, &mut ids);
    for id in ids.iter().take(ev.max_candidates) {
        let c = ev.nav.cover(*id);
        cands.push((c.pos, Some(c)));
    }
    // A reaction also looks right around the bot (2.5 and 5 m), for a
    // step that breaks the line.
    let rings: &[(f32, f32)] = if react { &[(2.5, 2.5), (5.0, 5.0), (3.0, 0.0)] } else { &[(3.0, 0.0)] };
    for &(lo, hi) in rings {
        let hi = if hi > 0.0 { hi } else { ev.radius.max(lo + 1.0) };
        for k in 0..RING_SAMPLES {
            let a = (k as f32 + rng.next_f32()) / RING_SAMPLES as f32 * std::f32::consts::TAU;
            let r = if hi > lo { rng.range(lo, hi) } else { lo };
            let q = ev.me + Vec3::new(a.cos() * r, 0.0, a.sin() * r);
            let Some(y) = floor_at(ev.world, q.x, q.z, ev.me.y + 2.0, ev.me.y - 3.0) else { continue };
            let q = Vec3::new(q.x, y, q.z);
            if ev.nav.walkable_line(ev.me, q) {
                cands.push((q, None));
            }
        }
    }
    let toward = flat(primary - ev.me).normalize_or(Vec3::Z);
    // A reaction also tries a step behind whatever stands next to the bot
    // (a crate, a pillar, a doorway): points 1.5 to 3.5 m away on the far
    // side from the threat, reached round the obstacle (no straight walk),
    // so cover right beside it is not missed for want of a ring sample.
    if react {
        for r in STEP_BEHIND {
            for k in 0..16 {
                let deg = -105.0 + 14.0 * k as f32;
                let (sn, cs) = deg.to_radians().sin_cos();
                let away = -toward;
                let d = Vec3::new(away.x * cs + away.z * sn, 0.0, -away.x * sn + away.z * cs);
                let q = ev.me + d * r;
                let Some(y) = floor_at(ev.world, q.x, q.z, ev.me.y + 1.5, ev.me.y - 2.0) else { continue };
                let q = Vec3::new(q.x, y, q.z);
                if ev.nav.nearest_walkable(q, 0.4).is_some() && !ev.nav.walkable_line(ev.me, q) {
                    cands.push((q, None));
                }
            }
        }
    }
    // Inside a capture region, a reaction keeps to the region when it can.
    let in_region_only = ev
        .region
        .filter(|_| react)
        .filter(|&post| cands.iter().any(|(p, _)| in_region(ev.scene, post, *p) && p.distance(ev.me) <= ev.radius));
    let mut scored: Vec<Spot> = Vec::new();
    // A reaction weighs distance heavily at a low temperature: candidates
    // are tried nearest first and the search stops once even a perfect
    // spot that far could no longer compete (the rays are the cost).
    if react {
        cands.sort_by(|a, b| a.0.distance(ev.me).total_cmp(&b.0.distance(ev.me)));
    }
    let bonus = 1.0 + ev.peek_weight / Evaluation::PEEK_WEIGHT;
    let mut best_react = f32::NEG_INFINITY;
    for (p, cover) in cands {
        // Not on a friend's claim, nor where a friend stands (bodies stacked
        // on one doorway spot hide nobody and look robotic).
        if ev.claims.iter().any(|c| c.distance(p) < 1.2) || ev.friends.iter().any(|f| flat(*f - p).length() < CROWD) {
            continue;
        }
        let dist = p.distance(ev.me);
        if react && 3.0 + 2.0 * (1.0 - dist / ev.radius.max(1.0)).max(0.0) + bonus < best_react - REACT_CUTOFF {
            break;
        }
        let straight = ev.nav.walkable_line(ev.me, p);
        let path = dist * if straight { 1.0 } else { 1.4 };
        if path > ev.radius * 1.5 {
            continue;
        }
        if react {
            if path > ev.radius {
                continue;
            }
            if in_region_only.is_some_and(|post| !in_region(ev.scene, post, p)) {
                continue;
            }
            // Never run at the threat to reach cover (The Last of Us' fix).
            let step = flat(p - ev.me);
            if step.length() > REACT_TOWARD && step.normalize_or_zero().dot(toward) > 0.5 {
                continue;
            }
            let (crouch, stand) = hides_fan(ev.world, p, primary);
            if !crouch {
                continue;
            }
            let (breaks, exposed) = if straight { path_exposure(ev.world, ev.me, p, primary) } else { (path, 1.0) };
            if ev.seen && path > REACT_BREAK && breaks > REACT_BREAK {
                continue;
            }
            let high = stand || cover.is_some_and(|c| c.height == CoverHeight::High);
            let pk: Vec<Vec3> = match cover.map(|c| c.peek) {
                Some([Some(l), Some(r), _]) if high => vec![l, r],
                _ => peeks(p, primary, high),
            };
            let mut score = 3.0 + 2.0 * (1.0 - path / ev.radius.max(1.0)).max(0.0) - 1.5 * exposed;
            if pk.iter().any(|q| ev.world.clear_line(*q + Vec3::Y * STAND_EYE, primary)) {
                // 1.0 as the design has it, more when the squad wants fire back.
                score += ev.peek_weight / Evaluation::PEEK_WEIGHT;
            }
            if let Some(post) = ev.objective
                && in_region(ev.scene, post, p)
            {
                score += 0.5;
            }
            if ev.friends.iter().chain(ev.claims).all(|f| f.distance(p) >= 3.0) {
                score += 0.5;
            }
            best_react = best_react.max(score);
            scored.push(Spot { pos: p, high, peeks: pk, covered: true, score });
            continue;
        }
        // The protect table, when the nav module filled it in, rules out open spots cheaply.
        let table_open = cover.is_some_and(|c| {
            let filled = c.protect.iter().any(|s| s.iter().any(|&v| v > 0));
            filled && c.protect[0][sector_of(flat(primary - p))] == 0
        });
        let (crouch_hidden, stand_hidden) = if table_open { (false, false) } else { hides(ev.world, p, primary) };
        let high = stand_hidden || cover.is_some_and(|c| c.height == CoverHeight::High && crouch_hidden);
        // Peek poses: the cover point's left and right ones when it has both.
        let pk: Vec<Vec3> = match cover.map(|c| c.peek) {
            Some([Some(l), Some(r), _]) if high => vec![l, r],
            _ => peeks(p, primary, high),
        };
        let mut score = 0.0;
        let covered = crouch_hidden;
        let d_threat = p.distance(primary);
        let spacing = ev.friends.iter().chain(ev.claims).all(|f| f.distance(p) >= 3.0);
        let outside_lines = ev.friends.iter().all(|f| {
            segment_distance(p, p + Vec3::Y, *f + Vec3::Y * STAND_CHEST, primary) > 1.5 || f.distance(p) < 0.5
        });
        match ev.purpose {
            Purpose::Cover | Purpose::Flank | Purpose::Overwatch | Purpose::Hold => {
                if covered {
                    score += 3.0;
                    // A peek pose that sees the threat (the poses the bot will use).
                    if pk.iter().any(|q| ev.world.clear_line(*q + Vec3::Y * STAND_EYE, primary)) {
                        score += ev.peek_weight;
                    }
                }
                score += in_range(d_threat);
                let others = &ev.threats[1..ev.threats.len().min(4)];
                if !others.is_empty() && covered {
                    let hidden = others.iter().filter(|t| hides(ev.world, p, **t).0).count();
                    score += hidden as f32 / others.len() as f32;
                }
                score += (1.0 - path / ev.radius.max(1.0)).max(0.0);
                if let Some(post) = ev.objective
                    && in_region(ev.scene, post, p)
                {
                    score += if ev.objective_focus { 4.0 } else { 2.0 };
                }
                if spacing {
                    score += 0.5;
                }
                if outside_lines {
                    score += 0.5;
                }
                if ev.purpose == Purpose::Flank {
                    score += (angle_between(flat(primary - p), flat(primary - ev.me)) / 90.0).min(1.0);
                }
            }
            Purpose::React => unreachable!("scored above"),
            Purpose::Retreat => {
                let all_hidden = covered && ev.threats.iter().skip(1).take(3).all(|t| hides(ev.world, p, *t).0);
                if !all_hidden {
                    continue;
                }
                score += 3.0;
                let friend = ev.friends.iter().map(|f| f.distance(p)).fold(f32::INFINITY, f32::min);
                score += 1.5 * (1.0 - friend / 40.0).max(0.0);
                score += ((d_threat - ev.me.distance(primary)) / 20.0).clamp(-1.0, 1.0);
                if spacing {
                    score += 0.5;
                }
            }
        }
        let pk = if covered { pk } else { Vec::new() };
        scored.push(Spot { pos: p, high, peeks: pk, covered, score });
    }
    scored.sort_by(|a, b| b.score.total_cmp(&a.score));
    scored.truncate(5);
    let best = scored.first()?;
    if !best.covered {
        return None;
    }
    let top = best.score;
    let t = ev.temperature.max(1e-3);
    let weights: Vec<f32> = scored.iter().map(|s| if s.covered { ((s.score - top) / t).exp() } else { 0.0 }).collect();
    let total: f32 = weights.iter().sum();
    let mut x = rng.next_f32() * total;
    for (s, w) in scored.iter().zip(&weights) {
        if x < *w {
            return Some(s.clone());
        }
        x -= w;
    }
    Some(scored[0].clone())
}

/// Exposure results kept by one bot between path queries: per 1 m cell,
/// valid for half a second while the threats stay where they were.
#[derive(Debug, Clone, Default)]
pub struct ExposureCache {
    cells: HashMap<(i32, i32, i32), bool>,
    made: f32,
    threats: Vec<Vec3>,
    pub rays: u64,
}

impl ExposureCache {
    /// Forgets old results: after 0.5 s, or when a threat moved over 2 m.
    pub fn refresh(&mut self, now: f32, threats: &[Vec3]) {
        let same =
            self.threats.len() == threats.len() && self.threats.iter().zip(threats).all(|(a, b)| a.distance(*b) < 2.0);
        if !same || now - self.made > 0.5 {
            self.cells.clear();
            self.made = now;
            self.threats = threats.to_vec();
        }
    }
}

/// Threats farther than this are not tested for exposure, metres.
const EXPOSURE_RANGE: f32 = 100.0;
/// Rays one path search may cast for exposure; past it, untested cells
/// count as hidden. A long tactical search touched thousands of cells,
/// with up to four rays each, in one tick.
pub const EXPOSURE_RAY_BUDGET: u32 = 400;

/// Exposure to remembered threats as a path cost: a cell or corridor edge
/// a threat can see costs `weight` extra per metre.
pub struct Tactical<'a> {
    pub world: &'a SceneWorld,
    pub nav: &'a NavMesh,
    /// Threat chest positions.
    pub threats: &'a [Vec3],
    pub weight: f32,
    cache: RefCell<&'a mut ExposureCache>,
    /// Rays this search may still cast.
    budget: std::cell::Cell<u32>,
}

impl<'a> Tactical<'a> {
    pub fn new(
        world: &'a SceneWorld,
        nav: &'a NavMesh,
        threats: &'a [Vec3],
        weight: f32,
        cache: &'a mut ExposureCache,
    ) -> Tactical<'a> {
        Tactical { world, nav, threats, weight, cache: RefCell::new(cache), budget: EXPOSURE_RAY_BUDGET.into() }
    }

    /// True when some threat sees the chest of a soldier standing at `p`.
    pub fn exposed(&self, p: Vec3) -> bool {
        let key = ((p.x).floor() as i32, (p.y).floor() as i32, (p.z).floor() as i32);
        if let Some(&e) = self.cache.borrow().cells.get(&key) {
            return e;
        }
        if self.budget.get() == 0 {
            return false;
        }
        let chest = p + Vec3::Y * STAND_CHEST;
        let mut rays = 0;
        let e = self.threats.iter().filter(|t| t.distance(chest) < EXPOSURE_RANGE).any(|t| {
            rays += 1;
            self.world.clear_line(threat_eye(*t), chest)
        });
        self.budget.set(self.budget.get().saturating_sub(rays as u32));
        let mut c = self.cache.borrow_mut();
        c.rays += rays;
        c.cells.insert(key, e);
        e
    }
}

impl PathCost for Tactical<'_> {
    fn cell(&self, at: Vec3) -> f32 {
        if self.exposed(at) { self.weight } else { 0.0 }
    }

    fn node_edge(&self, a: u32, b: u32) -> f32 {
        let (pa, pb) = (self.nav.node_pos(a), self.nav.node_pos(b));
        let len = pa.distance(pb);
        let samples = [pa, pa.lerp(pb, 0.5), pb];
        let seen = samples.iter().filter(|p| self.exposed(**p)).count() as f32 / 3.0;
        self.weight * seen * len
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_hides_from_a_threat_beyond_it() {
        let scene = battle_scene::test_arena();
        let world = SceneWorld::build(&scene);
        let nav = NavMesh::build(&scene, &world, &Default::default());
        // A threat east of the block (x -12..-8, 3 m tall); the bot west of it.
        let threat = Vec3::new(10.0, 1.2, 0.0);
        let behind = Vec3::new(-13.0, 0.0, 0.0);
        assert_eq!(hides(&world, behind, threat), (true, true));
        assert_eq!(hides(&world, Vec3::new(-6.0, 0.0, 0.0), threat), (false, false));
        let ev = Evaluation {
            scene: &scene,
            world: &world,
            nav: &nav,
            me: Vec3::new(-16.0, 0.0, 6.0),
            threats: &[threat],
            friends: &[],
            claims: &[],
            objective: None,
            objective_focus: false,
            purpose: Purpose::Cover,
            radius: 12.0,
            max_candidates: 40,
            temperature: 0.2,
            peek_weight: Evaluation::PEEK_WEIGHT,
            seen: false,
            region: None,
        };
        let mut rng = SimRng::new(4);
        let spot = evaluate(&ev, &mut rng).expect("cover behind the block");
        assert!(spot.covered && spot.pos.x < -12.0, "{spot:?}");
        // Tactical costs rise where the threat can see.
        let threats = [threat];
        let mut cache = ExposureCache::default();
        let t = Tactical::new(&world, &nav, &threats, 2.0, &mut cache);
        assert_eq!(t.cell(Vec3::new(0.0, 0.0, 0.0)), 2.0);
        assert_eq!(t.cell(behind), 0.0);
    }
}
