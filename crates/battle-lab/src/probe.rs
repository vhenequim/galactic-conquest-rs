//! The player-shaped probe (`battle-lab probe`, design gate G23): a
//! scripted Empire shooter that cannot die appears 20 to 40 m from a squad
//! of four Rebel bots walking to their post, in front of, beside or behind
//! the bot it picks (the one with the most squad mates around), and taps
//! it in the chest every 0.45 s with perfect aim (about the 1 s from first
//! hit to death of a player's T2 fight); once it is dead, the nearest bot
//! in sight. What it measures over 6 s: whether the victim is hidden by
//! 2 s and alive at 3 s, how soon each other squad member visibly
//! responds (faces within 45 degrees of the shooter and switches to a
//! fight or cover goal), how many were in a cover goal by 2 s, and the squad's
//! first and second shots at the shooter.

use battle_ai::{AiSettings, Brains};
use battle_sim::events::MatchEvent;
use battle_sim::scripted::look_toward;
use battle_sim::setup::HitboxMode;
use battle_sim::setup::TeamOverride;
use battle_sim::soldier::yaw_pitch_of;
use battle_sim::{Difficulty, Match, MatchConfig, MatchOverrides, MatchSetup, SoldierId, SoldierInput};
use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::Lab;
use crate::react::{ACT_GOALS, COVER_GOALS, FIRE_RADIUS};

/// Where the shooter appears relative to the victim's view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Front,
    Side,
    Behind,
}

impl Side {
    pub const ALL: [Side; 3] = [Side::Front, Side::Side, Side::Behind];

    fn bearing(self) -> f32 {
        match self {
            Side::Front => 0.0,
            Side::Side => 90.0,
            Side::Behind => 180.0,
        }
    }
}

/// One probe. Times are seconds after the shooter appeared.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProbeTrial {
    pub seed: u64,
    pub side: String,
    pub dist: f32,
    pub victim_first_move: Option<f32>,
    pub victim_hidden: Option<f32>,
    pub victim_died: Option<f32>,
    /// The other squad members alive at the start.
    pub allies: u32,
    /// Each ally's visible response.
    pub responses: Vec<Option<f32>>,
    /// Allies in a cover or reaction goal by 2 s.
    pub allies_cover_2s: u32,
    /// The squad's first and second shots at the shooter.
    pub return_1: Option<f32>,
    pub return_2: Option<f32>,
    pub shooter_hits: u32,
}

impl ProbeTrial {
    pub fn hidden_by_2s(&self) -> bool {
        self.victim_hidden.is_some_and(|t| t <= 2.0)
    }

    pub fn alive_3s(&self) -> bool {
        self.victim_died.is_none_or(|t| t > 3.0)
    }

    /// The first ally's visible response.
    pub fn first_response(&self) -> Option<f32> {
        self.responses.iter().flatten().copied().reduce(f32::min)
    }
}

fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

fn angle(a: Vec3, b: Vec3) -> f32 {
    a.normalize_or_zero().dot(b.normalize_or_zero()).clamp(-1.0, 1.0).acos().to_degrees()
}

fn rot_y(v: Vec3, deg: f32) -> Vec3 {
    let (s, c) = deg.to_radians().sin_cos();
    Vec3::new(v.x * c + v.z * s, v.y, -v.x * s + v.z * c)
}

fn ray_distance(origin: Vec3, dir: Vec3, p: Vec3) -> f32 {
    let along = (p - origin).dot(dir);
    if along < 0.0 { f32::INFINITY } else { (origin + dir * along).distance(p) }
}

/// One probe on `lab` (`None` when no spot 20 to 40 m away sees the victim).
pub fn run_probe(lab: &Lab, difficulty: Difficulty, seed: u64, side: Side) -> anyhow::Result<Option<ProbeTrial>> {
    let o = MatchOverrides {
        units: "imp=1,all=4".parse().map_err(|e| anyhow::anyhow!("{e}"))?,
        difficulty: TeamOverride { both: Some(difficulty), ..Default::default() },
        seed: Some(seed),
        ..Default::default()
    };
    let setup = MatchSetup::from_scene(&lab.scene, &o, true)?;
    let tuning = Default::default();
    let classes = lab.classes(&setup, &tuning, HitboxMode::Rig);
    let config = MatchConfig::default();
    let mut m = Match::new(lab.scene.clone(), lab.world.clone(), tuning, setup.clone(), config, classes);
    let mut brains = Brains::new(&m.view(), lab.nav.clone(), AiSettings::from_setup(&setup));
    let shooter = m.human().ok_or_else(|| anyhow::anyhow!("no human soldier"))?;
    let bots: Vec<SoldierId> = m.soldiers().iter().filter(|s| s.is_bot()).map(|s| s.id).collect();
    let warmup = if lab.lvl_dir.is_some() { 14.0 } else { 6.0 } + (seed % 7) as f32 * 1.7;
    while m.time() < warmup {
        m.step(&mut brains);
    }
    let alive: Vec<SoldierId> = bots.iter().copied().filter(|b| m.soldier(*b).is_some_and(|s| s.is_alive())).collect();
    let Some(&victim) = alive.iter().max_by_key(|&&b| {
        let f = m.soldier(b).map_or(Vec3::ZERO, |s| s.mover.feet);
        alive
            .iter()
            .filter(|&&o| o != b && (5.0..40.0).contains(&m.soldier(o).map_or(0.0, |s| s.mover.feet.distance(f))))
            .count()
    }) else {
        return Ok(None);
    };
    let t = m.soldier(victim).expect("victim").clone();
    let fwd = flat(t.view_dir()).normalize_or(Vec3::NEG_Z);
    let mut spot = None;
    'search: for dd in [30.0f32, 27.0, 33.0, 24.0, 36.0, 21.0, 39.0] {
        for k in 0..=12 {
            for sgn in [1.0f32, -1.0] {
                let b = side.bearing() + sgn * k as f32 * 5.0;
                let p = t.mover.feet + rot_y(fwd, b) * dd;
                if let Some(q) = lab.nav.nearest_walkable(p, 3.0)
                    && lab.world.clear_line(q + Vec3::Y * 1.6, t.chest())
                    && (q.distance(t.mover.feet) - dd).abs() < 4.0
                {
                    spot = Some(q);
                    break 'search;
                }
                if k == 0 {
                    break;
                }
            }
        }
    }
    let Some(spot) = spot else { return Ok(None) };
    let (yaw, pitch) = yaw_pitch_of(t.chest() - (spot + Vec3::Y * 1.6));
    m.debug_place(shooter, spot, yaw, pitch);
    let t0 = m.time();
    let others: Vec<SoldierId> = alive.iter().copied().filter(|&b| b != victim).collect();
    let goal0: Vec<&'static str> = others.iter().map(|&b| brains.brief(b).map_or("", |x| x.goal)).collect();
    let mut trial = ProbeTrial {
        seed,
        side: format!("{side:?}").to_ascii_lowercase(),
        dist: t.mover.feet.distance(spot),
        allies: others.len() as u32,
        ..Default::default()
    };
    let (mut turned, mut acted) = (vec![None::<f32>; others.len()], vec![None::<f32>; others.len()]);
    let mut covered = vec![false; others.len()];
    let tap = (0.45 / m.dt()).round().max(1.0) as u64;
    let start_tick = m.tick();
    let mut aim_at = victim;
    let world = lab.world.clone();
    // A per-trial log of the squad every 0.05 s (debugging aid).
    let trace = std::env::var_os("GC_PROBE_TRACE").is_some();
    let mut fired: Vec<(SoldierId, bool)> = Vec::new();
    if trace {
        eprintln!("seed {seed} {side:?} at {:.0} m: victim first, then the others", trial.dist);
    }
    while m.time() < t0 + 6.0 {
        let rel = m.time() - t0;
        // The shooter: the victim, then the nearest bot in sight.
        let me = m.soldier(shooter).expect("shooter").clone();
        let eye = me.eye();
        if !m.soldier(aim_at).is_some_and(|s| s.is_alive())
            && let Some(next) = bots
                .iter()
                .filter_map(|&b| m.soldier(b))
                .filter(|s| s.is_alive() && world.clear_line(eye, s.chest()))
                .min_by(|a, b| a.chest().distance(eye).total_cmp(&b.chest().distance(eye)))
        {
            aim_at = next.id;
        }
        let target = m.soldier(aim_at).filter(|s| s.is_alive()).map(|s| s.chest());
        if let Some(c) = target {
            m.look(shooter, look_toward(me.aim.view_yaw(), me.aim.view_pitch(), c - eye, 90.0));
        }
        let fire = target.is_some() && rel < 5.0 && (m.tick() - start_tick).is_multiple_of(tap);
        m.set_input(shooter, SoldierInput { fire, ..Default::default() });
        if let Some(s) = m.debug_soldier_mut(shooter) {
            s.health = 1.0e6;
        }
        let events = m.step(&mut brains).to_vec();
        let rel = m.time() - t0;
        let sh = m.soldier(shooter).expect("shooter").clone();
        for e in &events {
            match e {
                MatchEvent::Damaged { shooter: s, .. } if *s == shooter => trial.shooter_hits += 1,
                MatchEvent::Shot { soldier, origin, dir, .. }
                    if *soldier != shooter && ray_distance(*origin, *dir, sh.chest()) <= FIRE_RADIUS =>
                {
                    if trial.return_1.is_none() {
                        trial.return_1 = Some(rel);
                    } else if trial.return_2.is_none() {
                        trial.return_2 = Some(rel);
                    }
                }
                _ => {}
            }
        }
        let hidden_from =
            |s: &battle_sim::Soldier| !world.clear_line(sh.eye(), s.chest()) && !world.clear_line(sh.eye(), s.head());
        if let Some(v) = m.soldier(victim) {
            if !v.is_alive() {
                trial.victim_died.get_or_insert(rel);
            } else {
                let covering = brains.brief(victim).is_some_and(|b| COVER_GOALS.contains(&b.goal));
                if trial.victim_first_move.is_none()
                    && ((covering && flat(v.mover.velocity).length() > 2.0) || hidden_from(v))
                {
                    trial.victim_first_move = Some(rel);
                }
                if hidden_from(v) {
                    trial.victim_hidden.get_or_insert(rel);
                }
            }
        }
        for e in &events {
            if let MatchEvent::Shot { soldier, origin, dir, .. } = e
                && *soldier != shooter
            {
                fired.push((*soldier, ray_distance(*origin, *dir, sh.chest()) <= FIRE_RADIUS));
            }
        }
        if trace && (m.tick() - start_tick).is_multiple_of(6) {
            let mut line = format!("{rel:5.2}");
            for &b in std::iter::once(&victim).chain(&others) {
                let Some(s) = m.soldier(b).filter(|s| s.is_alive()) else {
                    line.push_str(" | dead");
                    continue;
                };
                let Some(x) = brains.brief(b) else { continue };
                let shots = fired.iter().filter(|f| f.0 == b).count();
                let at = fired.iter().filter(|f| f.0 == b && f.1).count();
                line.push_str(&format!(
                    " | {} {} {}{}{} L{} {:.0}hp {:.0}deg {at}/{shots} {}",
                    x.goal,
                    x.action,
                    if x.target == Some(shooter) { "T" } else { "-" },
                    if hidden_from(s) { "H" } else { "-" },
                    if s.mover.crouched { "c" } else { "-" },
                    x.level,
                    s.health,
                    angle(s.view_dir(), sh.chest() - s.eye()),
                    x.cover.map_or(String::new(), |c| format!("spot {:.1} m", flat(c - s.mover.feet).length())),
                ));
            }
            eprintln!("{line}");
            fired.clear();
        }
        for (k, &b) in others.iter().enumerate() {
            let Some(s) = m.soldier(b).filter(|s| s.is_alive()) else { continue };
            if angle(s.view_dir(), sh.chest() - s.eye()) < 45.0 {
                turned[k].get_or_insert(rel);
            }
            if let Some(x) = brains.brief(b) {
                if (x.goal != goal0[k] && ACT_GOALS.contains(&x.goal)) || x.target == Some(shooter) {
                    acted[k].get_or_insert(rel);
                }
                if rel <= 2.0 && COVER_GOALS.contains(&x.goal) {
                    covered[k] = true;
                }
            }
        }
    }
    trial.responses = turned.iter().zip(&acted).map(|(t, a)| Some(t.as_ref()?.max(*a.as_ref()?))).collect();
    trial.allies_cover_2s = covered.iter().filter(|&&c| c).count() as u32;
    Ok(Some(trial))
}

/// Markdown table of probes, per side and overall.
pub fn probe_summary(title: &str, trials: &[ProbeTrial]) -> String {
    use crate::metrics::median;
    let mut out = format!("### {title}\n\n");
    out.push_str(
        "| side | trials | victim hidden by 2 s | victim alive at 3 s | victim first move (median) | allies' first \
         response (median) | allies responding within 1.5 s | allies in cover by 2 s | squad's first return shot \
         (median) | second return shot (median) | return fire within 2 s |\n|---|---|---|---|---|---|---|---|---|---|---|\n",
    );
    let fmt = |v: Option<f32>| v.map_or("-".into(), |x| format!("{x:.2} s"));
    let mut sides: Vec<String> = Side::ALL.iter().map(|s| format!("{s:?}").to_ascii_lowercase()).collect();
    sides.push("all".into());
    for side in sides {
        let ts: Vec<&ProbeTrial> = trials.iter().filter(|t| side == "all" || t.side == side).collect();
        if ts.is_empty() {
            continue;
        }
        let n = ts.len() as f32;
        let share = |k: usize| format!("{:.0}%", 100.0 * k as f32 / n);
        let allies: u32 = ts.iter().map(|t| t.allies).sum();
        let resp: Vec<f32> = ts.iter().flat_map(|t| t.responses.iter().flatten().copied()).collect();
        let within = resp.iter().filter(|&&r| r <= 1.5).count();
        let firsts: Vec<f32> = ts.iter().filter_map(|t| t.first_response()).collect();
        let r1: Vec<f32> = ts.iter().filter_map(|t| t.return_1).collect();
        let r2: Vec<f32> = ts.iter().filter_map(|t| t.return_2).collect();
        let moves: Vec<f32> = ts.iter().filter_map(|t| t.victim_first_move).collect();
        out.push_str(&format!(
            "| {side} | {} | {} | {} | {} | {} | {:.0}% | {:.0}% | {} | {} | {} |\n",
            ts.len(),
            share(ts.iter().filter(|t| t.hidden_by_2s()).count()),
            share(ts.iter().filter(|t| t.alive_3s()).count()),
            fmt(median(&moves)),
            fmt(median(&firsts)),
            100.0 * within as f32 / allies.max(1) as f32,
            100.0 * ts.iter().map(|t| t.allies_cover_2s).sum::<u32>() as f32 / allies.max(1) as f32,
            fmt(median(&r1)),
            fmt(median(&r2)),
            share(ts.iter().filter(|t| t.return_1.is_some_and(|r| r <= 2.0)).count()),
        ));
    }
    out
}
