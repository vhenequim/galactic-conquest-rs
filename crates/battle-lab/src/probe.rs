//! The player-shaped probe (`battle-lab probe`, design gate G23): a
//! scripted shooter on the era's player side (a Republic clone with its
//! DC-15A in the Clone Wars, the Empire's E-11 in the GCW) that cannot die
//! appears 20 to 40 m (or 60 to 80 m, [`ProbeRange`]) from an enemy squad
//! walking to its post (four Rebels; five droids, 4 B1 and a B2, in the
//! Clone Wars), in front of, beside or behind the bot it picks (the one with
//! the most squad mates around), and taps it in the chest every 0.45 s with
//! perfect aim (about the 1 s from first hit to death of a player's T2
//! fight); once it is dead, the nearest bot in sight. What it measures over
//! 6 s: whether the victim is hidden by 2 s and alive at 3 s, how soon each
//! other squad member visibly responds (faces within 45 degrees of the
//! shooter and switches to a fight or cover goal), how many were in a cover
//! goal by 2 s, and the squad's first and second shots at the shooter.
//!
//! [`MatchProbe`] plays the same shooter in a whole match (`battle-lab run
//! --probe`, gate C2): it takes the human's slot, walks to the nearest post
//! its team does not hold and taps the nearest enemy in sight within 60 m;
//! it can die and respawns at its team's posts.

use battle_ai::{AiSettings, Brains};
use battle_sim::events::MatchEvent;
use battle_sim::scripted::look_toward;
use battle_sim::setup::HitboxMode;
use battle_sim::setup::TeamOverride;
use battle_sim::soldier::yaw_pitch_of;
use battle_sim::{Difficulty, Match, MatchConfig, MatchOverrides, PostId, SoldierId, SoldierInput, TeamId};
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
    /// The post set (`normal` or `swapped`) and the range asked for.
    pub posts: String,
    pub range: String,
    /// The victim's class.
    pub victim_class: String,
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

/// How far from the victim the shooter appears.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ProbeRange {
    /// A spot between these distances, metres, nearest their middle first
    /// (20 to 40 m, as before eras; 60 to 80 m for gate C14).
    Band(f32, f32),
    /// A spot about this far away with a clear line to every living member
    /// of the squad: no cover between the shooter and the squad (gate C15).
    Open(f32),
}

impl Default for ProbeRange {
    fn default() -> Self {
        ProbeRange::Band(20.0, 40.0)
    }
}

impl ProbeRange {
    /// Distances to try, nearest the middle first: the middle, then 3 m
    /// steps either side (30, 27, 33, 24, 36, 21, 39 m for 20 to 40 m).
    fn tries(self) -> Vec<f32> {
        let (mid, half) = match self {
            ProbeRange::Band(lo, hi) => (0.5 * (lo + hi), 0.5 * (hi - lo).abs()),
            ProbeRange::Open(d) => (d, 3.0),
        };
        let mut out = vec![mid];
        let mut k = 1.0;
        while 3.0 * k < half {
            out.push(mid - 3.0 * k);
            out.push(mid + 3.0 * k);
            k += 1.0;
        }
        out
    }

    /// The label in the summary (`20-40 m`, `open 30 m`).
    pub fn label(self) -> String {
        match self {
            ProbeRange::Band(lo, hi) => format!("{lo:.0}-{hi:.0} m"),
            ProbeRange::Open(d) => format!("open {d:.0} m"),
        }
    }
}

impl std::str::FromStr for ProbeRange {
    type Err = String;
    /// `20..40`: a band, metres.
    fn from_str(s: &str) -> Result<Self, String> {
        let (a, b) = s.split_once("..").ok_or_else(|| format!("expected LO..HI metres, got {s:?}"))?;
        let num = |x: &str| x.trim().parse::<f32>().map_err(|e| format!("{s:?}: {e}"));
        let (a, b) = (num(a)?, num(b)?);
        if !(a > 0.0 && b > a) {
            return Err(format!("empty range {s:?}"));
        }
        Ok(ProbeRange::Band(a, b))
    }
}

/// The size of the squad the probe fires at: a squad of the side facing
/// the era's player side (5 in the Clone Wars: 4 B1 and a B2), else 4.
pub fn squad_size(lab: &Lab) -> u16 {
    lab.setup(&MatchOverrides::default(), true)
        .ok()
        .and_then(|s| Some(s.team(s.human?.other()).squad_size))
        .unwrap_or(4)
}

/// One probe on `lab` (`None` when no spot in `range` sees the victim),
/// from the post set `swap_posts` names.
pub fn run_probe(
    lab: &Lab,
    difficulty: Difficulty,
    seed: u64,
    side: Side,
    range: ProbeRange,
    swap_posts: bool,
) -> anyhow::Result<Option<ProbeTrial>> {
    // By team number: the human's team fields the shooter alone, the other
    // one squad (GCW: "1=1,2=4", as "imp=1,all=4" before eras).
    let human = lab.setup(&MatchOverrides::default(), true)?.human.unwrap_or(TeamId::ONE);
    let units = format!("{}=1,{}={}", human.0, human.other().0, squad_size(lab));
    let o = MatchOverrides {
        units: units.parse().map_err(|e| anyhow::anyhow!("{e}"))?,
        difficulty: TeamOverride { both: Some(difficulty), ..Default::default() },
        seed: Some(seed),
        swap_posts,
        ..Default::default()
    };
    let setup = lab.setup(&o, true)?;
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
    // In the open: a clear line to every living squad member's chest.
    let squad_chests: Vec<Vec3> = alive.iter().filter_map(|&b| m.soldier(b)).map(|s| s.chest()).collect();
    let open = |q: Vec3| match range {
        ProbeRange::Open(_) => squad_chests.iter().all(|&c| lab.world.clear_line(q + Vec3::Y * 1.6, c)),
        ProbeRange::Band(..) => true,
    };
    'search: for dd in range.tries() {
        for k in 0..=12 {
            for sgn in [1.0f32, -1.0] {
                let b = side.bearing() + sgn * k as f32 * 5.0;
                let p = t.mover.feet + rot_y(fwd, b) * dd;
                if let Some(q) = lab.nav.nearest_walkable(p, 3.0)
                    && lab.world.clear_line(q + Vec3::Y * 1.6, t.chest())
                    && (q.distance(t.mover.feet) - dd).abs() < 4.0
                    && open(q)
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
        posts: crate::Posts::label(swap_posts).to_owned(),
        range: range.label(),
        victim_class: m.classes()[t.class].class.clone(),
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

/// The probe shooter taps every this many seconds.
pub const TAP_SECONDS: f32 = 0.45;
/// The match probe's farthest target, metres.
pub const MATCH_RANGE: f32 = 60.0;
/// The match probe's turn while walking, degrees per tick.
const WALK_TURN: f32 = 8.0;

/// The probe shooter in a whole match (`battle-lab run --probe`, gate C2):
/// it drives the human's slot with the probe's script. In sight of an
/// enemy within [`MATCH_RANGE`] (ground truth, with a clear line to the
/// chest) it stands, snaps its view to the chest and taps every
/// [`TAP_SECONDS`]; otherwise it runs to the nearest post its team does
/// not hold. Unlike the probe it can die; it then asks to respawn at the
/// post of its team nearest that goal. It uses only the match's state, so
/// a seed still plays the same match.
#[derive(Debug, Clone)]
pub struct MatchProbe {
    shooter: SoldierId,
    tap: u64,
    last_tap: Option<u64>,
    aim_at: Option<SoldierId>,
}

impl MatchProbe {
    pub fn new(m: &Match, shooter: SoldierId) -> MatchProbe {
        MatchProbe { shooter, tap: (TAP_SECONDS / m.dt()).round().max(1.0) as u64, last_tap: None, aim_at: None }
    }

    /// Sets the shooter's view and input for the next step.
    pub fn drive(&mut self, m: &mut Match) {
        let Some(me) = m.soldier(self.shooter).cloned() else { return };
        let goal = goal_post(m, me.team, me.mover.feet);
        if !me.is_alive() {
            self.aim_at = None;
            let c = m.conquest();
            let pick = c.owned_by(me.team).filter(|&p| c.can_spawn(me.team, p)).min_by(|&a, &b| {
                let d = |p: PostId| goal.map_or(0.0, |g| post_centre(m, p.index()).distance(g));
                d(a).total_cmp(&d(b))
            });
            if let Some(p) = pick {
                let _ = m.request_spawn(self.shooter, p);
            }
            m.set_input(self.shooter, SoldierInput::default());
            return;
        }
        let eye = me.eye();
        {
            let world = m.world();
            let seen = |s: &battle_sim::Soldier| {
                s.is_alive()
                    && s.team != me.team
                    && s.chest().distance(eye) <= MATCH_RANGE
                    && world.clear_line(eye, s.chest())
            };
            if !self.aim_at.and_then(|id| m.soldier(id)).is_some_and(seen) {
                self.aim_at = m
                    .soldiers()
                    .iter()
                    .filter(|s| seen(s))
                    .min_by(|a, b| a.chest().distance(eye).total_cmp(&b.chest().distance(eye)))
                    .map(|s| s.id);
            }
        }
        let target = self.aim_at.and_then(|id| m.soldier(id)).map(|s| s.chest());
        let tick = m.tick();
        let input = match target {
            Some(c) => {
                m.look(self.shooter, look_toward(me.aim.view_yaw(), me.aim.view_pitch(), c - eye, 90.0));
                let fire = self.last_tap.is_none_or(|t| tick >= t + self.tap);
                if fire {
                    self.last_tap = Some(tick);
                }
                SoldierInput { fire, ..Default::default() }
            }
            None => match goal {
                Some(g) if flat(g - me.mover.feet).length() > 1.5 => {
                    let dir = flat(g - me.mover.feet);
                    m.look(self.shooter, look_toward(me.aim.view_yaw(), me.aim.view_pitch(), dir, WALK_TURN));
                    let stopped = me.mover.speed() < 0.5 && tick > me.spawned_at + 60;
                    SoldierInput {
                        wish: glam::Vec2::Y,
                        jump_pressed: stopped && tick.is_multiple_of(60),
                        ..Default::default()
                    }
                }
                _ => SoldierInput::default(),
            },
        };
        m.set_input(self.shooter, input);
    }
}

/// A post's capture centre (its own position when it has no capture volume).
fn post_centre(m: &Match, i: usize) -> Vec3 {
    let cp = &m.scene().command_posts[i];
    cp.capture.as_ref().map_or(Vec3::from(cp.pose.translation), |v| Vec3::from(v.pose.translation))
}

/// The capture centre of the post nearest `from` that `team` does not hold.
fn goal_post(m: &Match, team: TeamId, from: Vec3) -> Option<Vec3> {
    let c = m.conquest();
    (0..m.scene().command_posts.len())
        .filter(|&i| c.posts[i].owner != Some(team))
        .map(|i| post_centre(m, i))
        .min_by(|a, b| a.distance(from).total_cmp(&b.distance(from)))
}

/// The summary's bucket of every trial.
pub const EVERY: &str = "every";

/// Markdown table of probes, per side and overall ([`EVERY`]).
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
    // "all" is the Rebels' side key: the bucket of every trial is "every".
    sides.push(EVERY.into());
    for side in sides {
        let ts: Vec<&ProbeTrial> = trials.iter().filter(|t| side == EVERY || t.side == side).collect();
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
