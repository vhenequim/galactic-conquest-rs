//! The navigation soak for `battle-lab walk`: walkers driven by the real
//! controller ([`battle_sim::movement::MoveState`] against the
//! [`SceneWorld`]) and a [`Follower`] each, on random reachable start and
//! goal pairs, counting arrivals, stuck stages, warps (stage 4 teleports
//! the walker to the point it was heading for) and falls into kill zones.
//! No shooting and no soft separation between walkers; overlaps are
//! counted. Deterministic for a seed: walkers step in parallel from the
//! previous tick's positions and events are applied in walker order.

use std::time::Instant;

use battle_scene::{BattleScene, RegionKind};
use battle_sim::SceneWorld;
use battle_sim::movement::{MoveInput, MoveState};
use battle_sim::rng::{SimRng, tag};
use battle_sim::tuning::MoveTuning;
use glam::{Vec2, Vec3};
use rayon::prelude::*;

use crate::{FollowStatus, Follower, NavMesh, NavPath, Neighbor, PathRequest, Shortest, SpeedMode, Steer, SteerAgent};

/// What a soak runs.
#[derive(Debug, Clone, PartialEq)]
pub struct SoakConfig {
    pub walkers: usize,
    /// Simulated minutes.
    pub minutes: f32,
    pub tick_hz: u32,
    pub seed: u64,
}

/// What a soak found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SoakReport {
    /// Paths that ended (arrived, failed, timed out or fell).
    pub paths: usize,
    pub arrived: usize,
    /// Stuck events per stage (index 0 is stage 1; stage 3 is the failure report).
    pub stuck: [usize; 4],
    pub warps: usize,
    pub falls: usize,
    /// Mean path length over straight-line distance (paths of 10 m or more).
    pub path_ratio: f32,
    /// Why nothing ran, when nothing did.
    pub note: Option<String>,
    /// Paths given up (stage 3 or a failed replan).
    pub failed: usize,
    /// Paths that took longer than their length at 2 m/s plus 30 s.
    pub timeouts: usize,
    /// Paths still under way at the end.
    pub unfinished: usize,
    /// Plans the followers made themselves.
    pub replans: usize,
    /// Soldier-seconds spent overlapping another walker (closer than 0.7 m).
    pub overlap_seconds: f32,
    /// Median and 95th percentile of the path ratio.
    pub path_ratio_median: f32,
    pub path_ratio_p95: f32,
    /// Mean distance walked over path length (arrived paths of 10 m or more).
    pub walked_ratio: f32,
    /// Wall-clock time of the soak, milliseconds.
    pub wall_ms: f64,
}

/// The controller input that carries out a steer: the view yaw faces the
/// steering direction (keeping `yaw` when standing) and the wish is
/// straight ahead. `jump_was_down` is last tick's `steer.jump`, so a
/// press is a rising edge.
pub fn steer_input(steer: &Steer, yaw: f32, jump_was_down: bool) -> MoveInput {
    let moving = steer.dir.length_squared() > 1e-6;
    let yaw = if moving { (-steer.dir.x).atan2(-steer.dir.z) } else { yaw };
    MoveInput {
        wish: if moving { Vec2::Y } else { Vec2::ZERO },
        yaw,
        jump_pressed: steer.jump && !jump_was_down,
        jump_held: steer.jump,
        crouch: steer.crouch || steer.speed == SpeedMode::CrouchWalk,
        crouch_pressed: false,
        sprint: steer.speed == SpeedMode::Sprint,
        walk: steer.speed == SpeedMode::Walk,
        ads: 0.0,
    }
}

struct Walker {
    id: u16,
    mover: MoveState,
    follower: Follower,
    rng: SimRng,
    yaw: f32,
    jump_down: bool,
    started: f32,
    budget: f32,
    straight: f32,
    planned: f32,
    walked: f32,
    last_status: FollowStatus,
    replans_seen: u32,
}

/// A random walkable point (any cell).
fn random_point(nav: &NavMesh, rng: &mut SimRng) -> Vec3 {
    let g = nav.grid();
    g.pos(rng.below(g.len()) as u32)
}

/// A random reachable goal from `from` with its path.
fn new_goal(nav: &NavMesh, from: Vec3, rng: &mut SimRng) -> Option<(Vec3, NavPath)> {
    for _ in 0..32 {
        let to = random_point(nav, rng);
        if (to.x - from.x).hypot(to.z - from.z) < 5.0 {
            continue;
        }
        if let Ok(p) = nav.find_path(&PathRequest::new(from, to), &Shortest)
            && p.points.len() >= 2
        {
            return Some((to, p));
        }
    }
    None
}

/// Runs the soak.
pub fn walk(scene: &BattleScene, world: &SceneWorld, nav: &NavMesh, cfg: &SoakConfig) -> SoakReport {
    let wall = Instant::now();
    let mut report = SoakReport::default();
    if nav.grid().len() == 0 {
        report.note = Some("the navigation data has no walkable cells".into());
        return report;
    }
    let tuning = MoveTuning::default();
    let hz = cfg.tick_hz.max(1);
    let dt = 1.0 / hz as f32;
    let ticks = (cfg.minutes.max(0.0) * 60.0 * hz as f32).round() as u64;
    let deaths: Vec<_> = scene.regions.iter().filter(|r| r.kind == RegionKind::Death).map(|r| &r.volume).collect();
    let floor_kill = scene.bounds.min[1] - 20.0;
    let fallen = |p: Vec3| p.y < floor_kill || deaths.iter().any(|v| v.contains(p.into()));

    let mut ratios: Vec<f32> = Vec::new();
    let mut walked: Vec<f32> = Vec::new();
    let assign = |w: &mut Walker, now: f32, resume: bool| -> bool {
        let from = w.mover.feet;
        let Some((to, path)) = new_goal(nav, from, &mut w.rng) else { return false };
        w.straight = from.distance(to);
        w.planned = path.length;
        w.walked = 0.0;
        w.started = now;
        w.budget = path.length / 2.0 + 30.0;
        w.follower = if resume { Follower::resume(path, 0.6, &w.follower) } else { Follower::new(path, 0.6) };
        w.replans_seen = 0;
        true
    };
    let mut walkers: Vec<Walker> = Vec::with_capacity(cfg.walkers);
    for i in 0..cfg.walkers {
        let mut rng = SimRng::stream(cfg.seed, tag::NAV, i as u64);
        let start = random_point(nav, &mut rng);
        let mut w = Walker {
            id: i as u16,
            mover: MoveState::new(start + Vec3::Y * 0.02, &tuning),
            follower: Follower::new(NavPath::default(), 0.6),
            rng,
            yaw: 0.0,
            jump_down: false,
            started: 0.0,
            budget: 0.0,
            straight: 0.0,
            planned: 0.0,
            walked: 0.0,
            last_status: FollowStatus::Moving,
            replans_seen: 0,
        };
        for _ in 0..8 {
            if assign(&mut w, 0.0, false) {
                break;
            }
            let p = random_point(nav, &mut w.rng);
            w.mover = MoveState::new(p + Vec3::Y * 0.02, &tuning);
        }
        walkers.push(w);
    }

    for tick in 0..ticks {
        let now = tick as f32 * dt;
        let snapshot: Vec<Neighbor> = walkers
            .iter()
            .map(|w| Neighbor {
                pos: w.mover.feet,
                vel: w.mover.velocity,
                radius: tuning.radius,
                id: w.id,
                moving: w.mover.speed() > 0.5,
            })
            .collect();
        walkers.par_iter_mut().for_each(|w| {
            let near: Vec<Neighbor> = snapshot
                .iter()
                .filter(|n| n.id != w.id && n.pos.distance_squared(w.mover.feet) < 16.0)
                .copied()
                .collect();
            let me = SteerAgent {
                feet: w.mover.feet,
                velocity: w.mover.velocity,
                radius: tuning.radius,
                grounded: w.mover.grounded,
                id: w.id,
                speed_scale: 1.0,
            };
            let steer = w.follower.steer(&me, nav, &near, dt);
            let input = steer_input(&steer, w.yaw, w.jump_down);
            w.yaw = input.yaw;
            w.jump_down = steer.jump;
            let before = w.mover.feet;
            w.mover.step(&input, &tuning, world, dt);
            w.walked += before.distance(w.mover.feet);
            w.last_status = steer.status;
        });
        // Overlaps.
        for a in 0..snapshot.len() {
            for b in a + 1..snapshot.len() {
                let (p, q) = (snapshot[a].pos, snapshot[b].pos);
                if (p.x - q.x).hypot(p.z - q.z) < 2.0 * tuning.radius && (p.y - q.y).abs() < 1.5 {
                    report.overlap_seconds += 2.0 * dt;
                }
            }
        }
        // Events, in walker order.
        for w in &mut walkers {
            let status = w.last_status;
            let fresh = w.follower.replans();
            report.replans += (fresh - w.replans_seen.min(fresh)) as usize;
            w.replans_seen = fresh;
            if fallen(w.mover.feet) {
                report.falls += 1;
                report.paths += 1;
                let p = random_point(nav, &mut w.rng);
                w.mover = MoveState::new(p + Vec3::Y * 0.02, &tuning);
                assign(w, now, false);
                continue;
            }
            match status {
                FollowStatus::Arrived => {
                    report.arrived += 1;
                    report.paths += 1;
                    if w.straight >= 10.0 {
                        ratios.push(w.planned / w.straight);
                        walked.push(w.walked / w.planned.max(1e-3));
                    }
                    assign(w, now, false);
                    continue;
                }
                FollowStatus::Failed | FollowStatus::NeedRepath => {
                    if status == FollowStatus::Failed {
                        report.stuck[2] += 1;
                    }
                    report.failed += 1;
                    report.paths += 1;
                    assign(w, now, true);
                    continue;
                }
                FollowStatus::Stuck(k) => {
                    report.stuck[(k.clamp(1, 4) - 1) as usize] += 1;
                    if k >= 4 {
                        report.warps += 1;
                        let to = w.follower.target().unwrap_or(w.mover.feet);
                        let to = nav.nearest_walkable(to, 1.5).unwrap_or(to);
                        w.mover = MoveState::new(to + Vec3::Y * 0.02, &tuning);
                        w.follower.reset_stuck();
                    }
                }
                FollowStatus::Moving => {}
            }
            if now - w.started > w.budget {
                report.timeouts += 1;
                report.paths += 1;
                assign(w, now, true);
            }
        }
    }
    report.unfinished = walkers.len();
    let mean = |v: &[f32]| if v.is_empty() { 0.0 } else { v.iter().sum::<f32>() / v.len() as f32 };
    report.path_ratio = mean(&ratios);
    ratios.sort_by(f32::total_cmp);
    let pick = |q: f32| ratios.get(((ratios.len() as f32 - 1.0) * q).round() as usize).copied().unwrap_or(0.0);
    report.path_ratio_median = pick(0.5);
    report.path_ratio_p95 = pick(0.95);
    if std::env::var_os("NAV_SOAK_RATIOS").is_some() {
        for w in ratios.chunks(ratios.len().div_ceil(20).max(1)) {
            eprint!("{:.2} ", w[0]);
        }
        eprintln!("max {:.2}", ratios.last().copied().unwrap_or(0.0));
    }
    report.walked_ratio = mean(&walked);
    report.wall_ms = wall.elapsed().as_secs_f64() * 1000.0;
    report
}
