//! Match metrics (design section 7), gathered from the events of every
//! tick plus a few looks at the match state. Per team (each team has one
//! difficulty, so "by difficulty" is "by team"): kills, deaths, accuracy
//! by range band, headshots, time to kill, reaction and first contact
//! (from the bots' notes). Per match: ticket curves, the post timeline,
//! bleeding, stuck events, warps, path failures, overlap between soldiers,
//! spawn deaths, cost per tick, and an omniscience audit that does not
//! trust the AI: a bot shot passing within 2 m of an enemy counts when no
//! enemy near the shot's line was in sight of the shooter or a team mate
//! in the last 20 s, or heard firing by the shooter in the last 6 s
//! (footsteps are not modelled: a shot at an enemy only heard walking
//! still counts).
//!
//! With the real AI, [`Metrics::observe_bots`] samples every living bot's
//! goal and action twice a second ([`Behaviour`]): time in the take-cover
//! goal, peeks with and without a target. Shots whose bolt hits the world
//! within 2 m of the muzzle count as wall shots; a bot's view turning more
//! than 120 degrees within a quarter second counts as a snap.
//!
//! Every shot also records whether its shooter had stopped (horizontal
//! speed under [`STOPPED_SPEED_FRAC`] of its run speed), overall and by
//! range band: how often bots stop before shooting.
//!
//! [`crate::react`] measures what bots do in the seconds after they or a
//! friend near them are shot at.
//!
//! S3 (`docs/design/s3-classes.md` 5.2): each build module counts its own
//! numbers in its own child module, observed every tick after these:
//! [`support`] (downs, revives, repair; t3-support), [`arms`] (grenades,
//! rockets, snipers, packs; arms) and [`orders`] (the human's fireteam;
//! squads-orders).
//!
//! Per class ([`ClassMetrics`], the Clone Wars' clone, B1 and B2): kills,
//! deaths, shots, hits, headshots (overall and per target class, for gate
//! C6), and per death the seconds from the victim's first damage in that
//! life to its death (gate C4). Per team, the seconds alive on the field
//! (soldier-seconds, for the alive-on-field ratio of gate C8).
//!
//! Not measured: engagement length, view tracking without contact.

use std::collections::{BTreeMap, HashMap, VecDeque};

use battle_ai::BotDebug;
use battle_sim::agents::AgentNote;
use battle_sim::collide::CollisionWorld;
use battle_sim::events::{EndReason, MatchEvent};
use battle_sim::hitbox::Zone;
use battle_sim::sim::PhaseTimes;
use battle_sim::soldier::Control;
use battle_sim::{BoltId, Match, SoldierId, TeamId};
use glam::Vec3;
use serde::{Deserialize, Serialize};

pub mod arms;
pub mod orders;
pub mod support;

/// Range bands for accuracy, metres: 0-15, 15-40, 40-80, 80+.
pub const BANDS: [f32; 3] = [15.0, 40.0, 80.0];
/// Band names, in order.
pub const BAND_NAMES: [&str; 4] = ["0-15", "15-40", "40-80", "80+"];
/// A shot counts towards an enemy's band when it passes this close, metres.
const SHOT_TARGET_RADIUS: f32 = 3.0;
/// The audit: a shot this close to an enemy needs line of sight...
const AUDIT_RADIUS: f32 = 2.0;
/// Any enemy this close to a flagged shot's line that the shooter knew of
/// clears it (bots miss by a few metres), metres.
const KNOWN_RADIUS: f32 = 5.0;
/// Landings carry this far (as the bots hear them), metres.
const LANDING_HEARD: f32 = 15.0;
/// ...from the shooter, or from a team mate (callouts), at some point in
/// the last this many seconds (the longest memory of a sighting, elite's).
const AUDIT_SECONDS: f32 = 20.0;
/// Team mates' sight is checked at every this many samples.
const AUDIT_MATE_STRIDE: usize = 4;
/// A gunshot is heard this far with a clear line, and this far through
/// walls (design 5.2), and remembered this long, metres and seconds.
const GUNSHOT_CLEAR: f32 = 100.0;
const GUNSHOT_BLOCKED: f32 = 50.0;
const HEARD_SECONDS: f32 = 6.0;
/// Audit and overlap sampling period, ticks.
const SAMPLE_TICKS: u64 = 6;
/// Soldiers closer than this (horizontally) overlap, metres.
const OVERLAP_DISTANCE: f32 = 0.6;
/// A death this soon after spawning is a spawn death, seconds.
const SPAWN_DEATH_SECONDS: f32 = 3.0;
/// A bolt that hits the world this close to its muzzle is a wall shot, metres.
const WALL_SHOT_DISTANCE: f32 = 2.0;
/// A view turn of more than this many degrees within [`SNAP_SECONDS`] is a snap.
const SNAP_DEGREES: f32 = 120.0;
const SNAP_SECONDS: f32 = 0.25;

/// A shot counts as fired standing still below this fraction of the
/// shooter's run speed (where the weapon's moving penalty starts).
pub const STOPPED_SPEED_FRAC: f32 = 0.25;

/// The band of a distance.
pub fn band(d: f32) -> usize {
    BANDS.iter().position(|&b| d < b).unwrap_or(3)
}

/// Shots and hits in one range band.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct BandStat {
    pub shots: u32,
    pub hits: u32,
}

impl BandStat {
    pub fn accuracy(&self) -> Option<f32> {
        (self.shots > 0).then(|| self.hits as f32 / self.shots as f32)
    }
}

/// One team's combat numbers.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TeamMetrics {
    pub team: u8,
    pub difficulty: String,
    pub kills: u32,
    pub deaths: u32,
    pub shots: u32,
    pub hits: u32,
    pub headshots: u32,
    pub damage: f32,
    pub captures: u32,
    pub neutralizations: u32,
    /// Shots and hits by range band ([`BAND_NAMES`]); shots are banded by
    /// the enemy they passed nearest to (unbanded shots count in `shots` only).
    pub bands: [BandStat; 4],
    /// Shots fired stopped (under [`STOPPED_SPEED_FRAC`] of run speed),
    /// overall and by the band their shot was counted in.
    pub stopped_shots: u32,
    pub stopped_bands: [u32; 4],
    /// Seconds from the first hit on a victim to its death, per kill.
    pub time_to_kill: Vec<f32>,
    /// `AgentNote::Reacted` seconds.
    pub reactions: Vec<f32>,
    /// `AgentNote::Spotted` distances.
    pub spotted_at: Vec<f32>,
    /// Seconds into the match of the team's first spotting and first hit.
    pub first_contact_s: Option<f32>,
    pub first_damage_s: Option<f32>,
    /// Seconds this team bled.
    pub bleed_s: f32,
    pub tickets_left: u32,
}

impl TeamMetrics {
    pub fn accuracy(&self) -> Option<f32> {
        (self.shots > 0).then(|| self.hits as f32 / self.shots as f32)
    }

    pub fn kd(&self) -> f32 {
        self.kills as f32 / self.deaths.max(1) as f32
    }

    pub fn headshot_share(&self) -> Option<f32> {
        (self.hits > 0).then(|| self.headshots as f32 / self.hits as f32)
    }

    /// Share of the shots fired stopped.
    pub fn stopped_share(&self) -> Option<f32> {
        (self.shots > 0).then(|| self.stopped_shots as f32 / self.shots as f32)
    }
}

/// One class's combat numbers (by the shooter's class for shots, hits
/// and kills; by the victim's for deaths).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ClassMetrics {
    /// The team the class plays for (its first soldier's).
    pub team: u8,
    /// Soldiers of the class in the match.
    pub soldiers: u32,
    pub kills: u32,
    pub deaths: u32,
    pub shots: u32,
    /// Hits on enemies, and of them on the head.
    pub hits: u32,
    pub headshots: u32,
    /// Hits and headshots on enemies, by the target's class.
    pub hits_on: BTreeMap<String, [u32; 2]>,
    /// Per death of this class: seconds from its first damage in that life
    /// to its death (0 for a one-bolt kill; deaths with no damage taken,
    /// such as kill zones, are left out). Gate C4.
    pub first_hit_to_death: Vec<f32>,
}

impl ClassMetrics {
    pub fn headshot_share(&self) -> Option<f32> {
        (self.hits > 0).then(|| self.headshots as f32 / self.hits as f32)
    }
}

/// A stuck event.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct StuckAt {
    pub t: f32,
    pub soldier: u16,
    pub stage: u8,
    pub pos: [f32; 3],
}

/// A path request that failed: where the soldier stood and where it
/// wanted to go.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct PathFailAt {
    pub t: f32,
    pub soldier: u16,
    pub from: [f32; 3],
    pub to: [f32; 3],
}

/// Path failures kept with their positions per match (the count goes on).
const PATH_FAILS_KEPT: usize = 4000;

/// What the bots were doing, from samples of their goals and actions
/// (the real AI only).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Behaviour {
    /// Living bots sampled (one per bot per sample).
    pub samples: u32,
    /// Samples by goal.
    pub take_cover: u32,
    pub objective: u32,
    pub engage: u32,
    pub suppress: u32,
    pub retreat: u32,
    pub investigate: u32,
    /// The R1 reaction goal and "get eyes on".
    pub react: u32,
    pub eyes_on: u32,
    /// Flanking (a squad's flank order).
    pub flank: u32,
    /// Samples with a target.
    pub with_target: u32,
    /// Samples peeking left or right, and those of them with a target.
    pub side_peeks: u32,
    pub side_peeks_with_target: u32,
}

impl Behaviour {
    /// Share of the samples, 0..1.
    pub fn share(&self, n: u32) -> f32 {
        n as f32 / self.samples.max(1) as f32
    }
}

/// A shot the audit flagged.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct AuditHit {
    pub t: f32,
    pub shooter: u16,
    pub target: u16,
}

/// Counters over one match.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Metrics {
    pub spawns: u32,
    pub shots: u32,
    pub kills: u32,
    pub captures: u32,
    pub neutralizations: u32,
    /// Stuck events per stage (index 0 is stage 1).
    pub stuck: [u32; 4],
    /// Seconds into the match of the first damage, if any.
    pub first_damage_s: Option<f32>,
    /// (seconds, team 1 tickets, team 2 tickets) every 5 s.
    pub tickets: Vec<(f32, u32, u32)>,
    /// Per team slot.
    pub teams: [TeamMetrics; 2],
    /// (seconds, post, new owner: 0 neutral) for every capture and neutralisation.
    pub post_timeline: Vec<(f32, u8, u8)>,
    /// Ownership changes per 10 minutes.
    pub post_flips_per_10min: f32,
    pub defeat_timer_starts: u32,
    pub stuck_events: Vec<StuckAt>,
    pub warps: u32,
    pub path_failures: u32,
    /// The most path failures of one soldier (a trapped bot shows here).
    pub max_path_failures_one: u32,
    /// Bot behaviour samples.
    pub behaviour: Behaviour,
    /// Shots whose bolt hit the world within 2 m of the muzzle.
    pub wall_shots: u32,
    /// Bots' view turns of more than 120 degrees in a quarter second.
    pub snaps: u32,
    /// The first path failures with their positions.
    pub path_failed_at: Vec<PathFailAt>,
    pub kill_zone_deaths: u32,
    pub teamkills: u32,
    /// Pair-seconds of soldiers standing inside each other.
    pub overlap_s: f32,
    pub spawn_deaths: u32,
    pub spawns_per_post: Vec<u32>,
    /// `AgentNote::Omniscience` notes.
    pub omniscience_notes: u32,
    /// Shots flagged by the independent audit.
    pub omniscience_shots: Vec<AuditHit>,
    /// Wall-clock milliseconds per tick: everything, and the agents' part.
    pub step_ms_mean: f64,
    pub step_ms_p99: f64,
    pub ai_ms_mean: f64,
    pub ai_ms_p99: f64,
    /// Mean milliseconds per tick of each simulation phase.
    pub phase_ms_mean: PhaseTimes,
    /// Seconds into the match and the outcome (`None`: stopped at the cap).
    pub duration_s: f32,
    pub ended: Option<String>,
    /// R1 reaction metrics (the real AI only).
    pub react: crate::react::Reactions,
    /// Per class, by lowercase class name.
    pub classes: BTreeMap<String, ClassMetrics>,
    /// Per team slot: soldier-seconds alive on the field (the mean number
    /// alive is this over [`Metrics::duration_s`]).
    pub alive_s: [f32; 2],
    /// S3: downs, revives, repair (gates C7, C8, C17, C18).
    pub support: support::SupportMetrics,
    /// S3: grenades, rockets, snipers, packs (gates C24 to C26).
    pub arms: arms::ArmsMetrics,
    /// S3: the human's fireteam (gate C28 in matches; scenarios separately).
    pub orders: orders::OrdersMetrics,
    #[serde(skip)]
    state: Tracker,
}

/// The points of a soldier the audit's sight lines use: eye, chest, head
/// and pelvis (the points bot perception tests).
type Sighting = [Vec3; 4];

/// A soldier's [`Sighting`].
fn sighting(s: &battle_sim::Soldier) -> Sighting {
    let pelvis = s.mover.feet + Vec3::Y * if s.mover.crouched { 0.6 } else { 0.9 };
    [s.eye(), s.chest(), s.head(), pelvis]
}

/// True when `a` and `b` see each other: from either eye to the other's
/// chest, head or pelvis (bot perception shares one result for both
/// directions of a pair).
fn mutual_sight(world: &battle_sim::SceneWorld, a: &Sighting, b: &Sighting) -> bool {
    let from = |x: &Sighting, y: &Sighting| y[1..].iter().any(|&p| world.clear_line(x[0], p));
    from(a, b) || from(b, a)
}

/// What the metrics remember between ticks.
#[derive(Debug, Clone, Default)]
struct Tracker {
    /// Per soldier: spawn tick, first hit taken since full health.
    spawned: Vec<u64>,
    first_hit: Vec<Option<f32>>,
    /// Per soldier: its first damage in this life (reset at spawn only).
    life_first_hit: Vec<Option<f32>>,
    /// Per soldier: its class's name.
    class: Vec<String>,
    /// Eye, chest and head of every soldier (`None` when not alive), every
    /// `SAMPLE_TICKS`, for the last `AUDIT_SECONDS`.
    sight: VecDeque<Vec<Option<Sighting>>>,
    step_ms: Vec<f64>,
    ai_ms: Vec<f64>,
    /// Per soldier: when and where it last fired (the audit's hearing).
    last_shot: Vec<Option<(f32, Vec3)>>,
    /// Each soldier's last footstep or landing: when, where and how far it carried.
    last_step: Vec<Option<(f32, Vec3, f32)>>,
    /// Muzzles of the bolts in flight.
    bolts: HashMap<BoltId, Vec3>,
    /// Path failures per soldier.
    path_fails: Vec<u32>,
    /// Per soldier: view yaw and spawn tick at the last snap sample.
    yaw: Vec<Option<(f32, u64)>>,
}

impl Metrics {
    pub fn new(m: &Match) -> Metrics {
        let n = m.soldiers().len();
        let mut teams: [TeamMetrics; 2] = Default::default();
        for (slot, t) in teams.iter_mut().enumerate() {
            let setup = &m.setup().teams[slot];
            t.team = setup.team.0;
            t.difficulty = setup.difficulty.to_string();
        }
        let class: Vec<String> = m.soldiers().iter().map(|s| m.classes()[s.class].class.clone()).collect();
        let mut classes: BTreeMap<String, ClassMetrics> = BTreeMap::new();
        for s in m.soldiers() {
            let c = classes
                .entry(class[s.id.index()].clone())
                .or_insert_with(|| ClassMetrics { team: s.team.0, ..Default::default() });
            c.soldiers += 1;
        }
        Metrics {
            teams,
            classes,
            spawns_per_post: vec![0; m.scene().command_posts.len()],
            state: Tracker {
                spawned: vec![0; n],
                first_hit: vec![None; n],
                life_first_hit: vec![None; n],
                class,
                last_shot: vec![None; n],
                last_step: vec![None; n],
                path_fails: vec![0; n],
                yaw: vec![None; n],
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// Reads the tick `m` just stepped.
    pub fn observe(&mut self, m: &Match) {
        let now = m.time();
        let dt = m.dt();
        let tick = m.tick();
        let team_of = |id: SoldierId| m.soldier(id).map_or(TeamId::ONE, |s| s.team);
        for e in m.events() {
            match e {
                MatchEvent::Spawned { soldier, post, .. } => {
                    self.spawns += 1;
                    if let Some(c) = self.spawns_per_post.get_mut(post.index()) {
                        *c += 1;
                    }
                    self.state.spawned[soldier.index()] = tick;
                    self.state.first_hit[soldier.index()] = None;
                    self.state.life_first_hit[soldier.index()] = None;
                }
                MatchEvent::Shot { soldier, bolt, origin, dir, .. } => {
                    self.shots += 1;
                    self.state.bolts.insert(*bolt, *origin);
                    let slot = team_of(*soldier).slot();
                    self.teams[slot].shots += 1;
                    if let Some(c) = self.class_mut(*soldier) {
                        c.shots += 1;
                    }
                    let stopped = m.soldier(*soldier).is_some_and(|s| {
                        let run = m.classes()[s.class].movement.run_speed.max(1e-3);
                        s.mover.speed() < STOPPED_SPEED_FRAC * run
                    });
                    self.teams[slot].stopped_shots += u32::from(stopped);
                    self.band_shot(m, *soldier, *origin, *dir, stopped);
                    if m.soldier(*soldier).is_some_and(|s| s.control == Control::Bot) {
                        self.audit(m, *soldier, *origin, *dir);
                    }
                    self.state.last_shot[soldier.index()] = Some((now, *origin));
                }
                MatchEvent::Noise { source, pos, radius, kind } if *kind != battle_sim::events::NoiseKind::Gunshot => {
                    let r = if *kind == battle_sim::events::NoiseKind::Land { LANDING_HEARD } else { *radius };
                    if let Some(slot) = self.state.last_step.get_mut(source.index()) {
                        *slot = Some((now, *pos, r));
                    }
                }
                MatchEvent::Impact { bolt, point, on_target, .. } => {
                    if let Some(origin) = self.state.bolts.remove(bolt)
                        && !on_target
                        && origin.distance(*point) < WALL_SHOT_DISTANCE
                    {
                        self.wall_shots += 1;
                    }
                }
                MatchEvent::Damaged { target, shooter, amount, zone, point, from, .. } => {
                    if self.first_damage_s.is_none() {
                        self.first_damage_s = Some(now);
                    }
                    let (st, tt) = (team_of(*shooter), team_of(*target));
                    if st != tt {
                        let t = &mut self.teams[st.slot()];
                        t.hits += 1;
                        t.headshots += u32::from(*zone == Zone::Head);
                        t.damage += amount;
                        t.bands[band(from.distance(*point))].hits += 1;
                        t.first_damage_s.get_or_insert(now);
                        let head = u32::from(*zone == Zone::Head);
                        let victim = self.state.class.get(target.index()).cloned().unwrap_or_default();
                        if let Some(c) = self.class_mut(*shooter) {
                            c.hits += 1;
                            c.headshots += head;
                            let on = c.hits_on.entry(victim).or_default();
                            on[0] += 1;
                            on[1] += head;
                        }
                    }
                    self.state.first_hit[target.index()].get_or_insert(now);
                    self.state.life_first_hit[target.index()].get_or_insert(now);
                }
                MatchEvent::Killed { victim, killer, .. } => {
                    self.kills += 1;
                    let vt = team_of(*victim);
                    self.teams[vt.slot()].deaths += 1;
                    let first = self.state.life_first_hit[victim.index()].take();
                    if let Some(c) = self.class_mut(*victim) {
                        c.deaths += 1;
                        if let Some(f) = first {
                            c.first_hit_to_death.push(now - f);
                        }
                    }
                    match killer {
                        Some(k) if team_of(*k) != vt => {
                            if let Some(c) = self.class_mut(*k) {
                                c.kills += 1;
                            }
                            let t = &mut self.teams[team_of(*k).slot()];
                            t.kills += 1;
                            if let Some(first) = self.state.first_hit[victim.index()] {
                                t.time_to_kill.push(now - first);
                            }
                        }
                        Some(_) => self.teamkills += 1,
                        None => self.kill_zone_deaths += 1,
                    }
                    self.state.first_hit[victim.index()] = None;
                    let alive_for = (tick.saturating_sub(self.state.spawned[victim.index()])) as f32 * dt;
                    if alive_for < SPAWN_DEATH_SECONDS {
                        self.spawn_deaths += 1;
                    }
                }
                MatchEvent::PostCaptured { post, team, by } => {
                    self.captures += 1;
                    self.teams[team.slot()].captures += 1;
                    self.post_timeline.push((now, post.0, team.0));
                    let _ = by;
                }
                MatchEvent::PostNeutralized { post, from, .. } => {
                    self.neutralizations += 1;
                    self.teams[from.other().slot()].neutralizations += 1;
                    self.post_timeline.push((now, post.0, 0));
                }
                MatchEvent::DefeatTimer { seconds_left: Some(s), .. } if *s > 0.0 => self.defeat_timer_starts += 1,
                MatchEvent::Stuck { soldier, stage, pos } => {
                    let i = usize::from(stage.saturating_sub(1)).min(3);
                    self.stuck[i] += 1;
                    self.stuck_events.push(StuckAt { t: now, soldier: soldier.0, stage: *stage, pos: pos.to_array() });
                }
                MatchEvent::Agent(note) => match note {
                    AgentNote::Warped { .. } => self.warps += 1,
                    AgentNote::PathFailed { soldier, to } => {
                        self.path_failures += 1;
                        if let Some(n) = self.state.path_fails.get_mut(soldier.index()) {
                            *n += 1;
                            self.max_path_failures_one = self.max_path_failures_one.max(*n);
                        }
                        if self.path_failed_at.len() < PATH_FAILS_KEPT {
                            let from = m.soldier(*soldier).map_or(Vec3::ZERO, |s| s.mover.feet);
                            self.path_failed_at.push(PathFailAt {
                                t: now,
                                soldier: soldier.0,
                                from: from.to_array(),
                                to: to.to_array(),
                            });
                        }
                    }
                    AgentNote::Spotted { soldier, distance, .. } => {
                        let t = &mut self.teams[team_of(*soldier).slot()];
                        t.spotted_at.push(*distance);
                        t.first_contact_s.get_or_insert(now);
                    }
                    AgentNote::Reacted { soldier, seconds, .. } => {
                        self.teams[team_of(*soldier).slot()].reactions.push(*seconds);
                    }
                    AgentNote::Omniscience { .. } => self.omniscience_notes += 1,
                    AgentNote::Stuck { .. } | AgentNote::Callout { .. } | AgentNote::Cue { .. } => {}
                },
                MatchEvent::MatchOver(o) => {
                    let who = o.winner.map_or("draw".to_string(), |t| format!("team {}", t.0));
                    let why = match o.reason {
                        EndReason::Tickets => "tickets",
                        EndReason::Posts => "posts",
                        EndReason::TimeLimit => "time limit",
                    };
                    self.ended = Some(format!("{who} by {why}"));
                }
                _ => {}
            }
        }
        let snap_every = ((SNAP_SECONDS / dt).round() as u64).max(1);
        if tick.is_multiple_of(snap_every) {
            for s in m.soldiers() {
                let now_yaw = (s.is_alive() && s.control == Control::Bot).then(|| (s.aim.view_yaw(), s.spawned_at));
                if let (Some((a, life)), Some((b, was))) = (now_yaw, self.state.yaw[s.id.index()])
                    && life == was
                {
                    let turn = (a - b + 540.0).rem_euclid(360.0) - 180.0;
                    self.snaps += u32::from(turn.abs() > SNAP_DEGREES);
                }
                self.state.yaw[s.id.index()] = now_yaw;
            }
        }
        // Time to kill counts from the first hit since full health.
        for s in m.soldiers() {
            if s.is_alive() && s.health >= s.max_health {
                self.state.first_hit[s.id.index()] = None;
            }
        }
        for s in m.soldiers().iter().filter(|s| s.is_alive()) {
            self.alive_s[s.team.slot()] += dt;
        }
        let c = m.conquest();
        for slot in 0..2 {
            if c.bleeding[slot] {
                self.teams[slot].bleed_s += dt;
            }
            self.teams[slot].tickets_left = c.tickets[slot];
        }
        if tick.is_multiple_of(SAMPLE_TICKS) {
            self.sample(m, SAMPLE_TICKS as f32 * dt);
        }
        let every = (5.0 / dt).round().max(1.0) as u64;
        if tick.is_multiple_of(every) {
            self.tickets.push((now, c.tickets[0], c.tickets[1]));
        }
        self.duration_s = now;
        self.post_flips_per_10min = self.post_timeline.len() as f32 / (now / 600.0).max(1e-3);
        self.support.observe(m);
        self.arms.observe(m);
        self.orders.observe(m);
    }

    /// The numbers of a soldier's class.
    fn class_mut(&mut self, id: SoldierId) -> Option<&mut ClassMetrics> {
        let name = self.state.class.get(id.index())?;
        self.classes.get_mut(name)
    }

    /// Mean soldiers alive on the field per team slot.
    pub fn mean_alive(&self) -> [f32; 2] {
        self.alive_s.map(|a| a / self.duration_s.max(1e-3))
    }

    /// One sample of every living bot's goal and action (`debug` is
    /// `Brains::debug`).
    pub fn observe_bots(&mut self, m: &Match, debug: impl Fn(SoldierId) -> Option<BotDebug>) {
        let b = &mut self.behaviour;
        for s in m.soldiers().iter().filter(|s| s.is_alive() && s.control == Control::Bot) {
            let Some(d) = debug(s.id) else { continue };
            b.samples += 1;
            let goal = d.goal.as_str();
            if goal == "take cover" {
                b.take_cover += 1;
            } else if goal.starts_with("capture") || goal.starts_with("defend") {
                b.objective += 1;
            } else if goal.starts_with("engage") {
                b.engage += 1;
            } else if goal == "suppress" {
                b.suppress += 1;
            } else if goal == "retreat" {
                b.retreat += 1;
            } else if goal == "investigate" {
                b.investigate += 1;
            } else if goal.starts_with("react") {
                b.react += 1;
            } else if goal.starts_with("eyes on") {
                b.eyes_on += 1;
            } else if goal == "flank" {
                b.flank += 1;
            }
            b.with_target += u32::from(d.target.is_some());
            if d.action == "peek left" || d.action == "peek right" {
                b.side_peeks += 1;
                b.side_peeks_with_target += u32::from(d.target.is_some());
            }
        }
    }

    /// Wall-clock cost of one tick: all of it, the agents' share, and the
    /// simulation's phases.
    pub fn observe_cost(&mut self, step_ms: f64, ai_ms: f64, phases: PhaseTimes) {
        self.state.step_ms.push(step_ms);
        self.state.ai_ms.push(ai_ms);
        let p = &mut self.phase_ms_mean;
        let n = self.state.step_ms.len() as f64;
        let mix = |mean: &mut f64, x: f64| *mean += (x - *mean) / n;
        mix(&mut p.think, phases.think);
        mix(&mut p.spawn, phases.spawn);
        mix(&mut p.movement, phases.movement);
        mix(&mut p.separation, phases.separation);
        mix(&mut p.pose, phases.pose);
        mix(&mut p.weapons, phases.weapons);
        mix(&mut p.bolts, phases.bolts);
        mix(&mut p.rules, phases.rules);
    }

    /// Fills the cost summary (call once at the end).
    pub fn finish(&mut self) {
        let mean = |v: &[f64]| if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 };
        self.step_ms_mean = mean(&self.state.step_ms);
        self.ai_ms_mean = mean(&self.state.ai_ms);
        let p99 = |v: &[f64]| {
            let mut sorted = v.to_vec();
            sorted.sort_by(f64::total_cmp);
            sorted
                .get(((sorted.len() as f64 * 0.99) as usize).min(sorted.len().saturating_sub(1)))
                .copied()
                .unwrap_or(0.0)
        };
        self.step_ms_p99 = p99(&self.state.step_ms);
        self.ai_ms_p99 = p99(&self.state.ai_ms);
        self.support.finish();
        self.arms.finish();
        self.orders.finish();
    }

    /// Positions for the audit, and soldiers standing inside each other.
    fn sample(&mut self, m: &Match, period: f32) {
        let snap: Vec<Option<Sighting>> = m.soldiers().iter().map(|s| s.is_alive().then(|| sighting(s))).collect();
        let keep = (AUDIT_SECONDS / period).ceil() as usize + 1;
        if self.state.sight.len() >= keep {
            self.state.sight.pop_front();
        }
        self.state.sight.push_back(snap);
        let alive: Vec<Vec3> = m.soldiers().iter().filter(|s| s.is_alive()).map(|s| s.mover.feet).collect();
        let mut pairs = 0;
        for (i, a) in alive.iter().enumerate() {
            for b in &alive[i + 1..] {
                let d = glam::Vec2::new(a.x - b.x, a.z - b.z).length();
                if d < OVERLAP_DISTANCE && (a.y - b.y).abs() < 1.5 {
                    pairs += 1;
                }
            }
        }
        self.overlap_s += pairs as f32 * period;
    }

    /// The enemy a shot passed nearest to (within 3 m), for its band.
    fn band_shot(&mut self, m: &Match, shooter: SoldierId, origin: Vec3, dir: Vec3, stopped: bool) {
        let Some(s) = m.soldier(shooter) else { return };
        let reach = m.world().ray(origin, dir, 500.0).map_or(500.0, |h| h.distance);
        let nearest = m
            .soldiers()
            .iter()
            .filter(|o| o.is_alive() && o.team != s.team)
            .filter_map(|o| {
                let c = o.chest();
                let along = (c - origin).dot(dir);
                if along < 0.0 || along > reach + 1.0 {
                    return None;
                }
                let miss = (origin + dir * along).distance(c);
                (miss < SHOT_TARGET_RADIUS).then_some((miss, along))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, along)) = nearest {
            let t = &mut self.teams[s.team.slot()];
            t.bands[band(along)].shots += 1;
            t.stopped_bands[band(along)] += u32::from(stopped);
        }
    }

    /// Flags a bot shot passing within 2 m of an enemy when no enemy within
    /// 5 m of the shot's line is one the shooter could know of: in sight of
    /// the shooter or a team mate at some sample of the last 20 s, heard
    /// firing within earshot of the shooter in the last 6 s, or heard
    /// walking or landing within its noise's radius of the shooter in that
    /// time. (A shot at a known enemy that passes nearer a hidden one, a
    /// miss of a few metres, is not flagged.)
    fn audit(&mut self, m: &Match, shooter: SoldierId, origin: Vec3, dir: Vec3) {
        let Some(s) = m.soldier(shooter) else { return };
        let world = m.world();
        let reach = world.ray(origin, dir, 500.0).map_or(500.0, |h| h.distance);
        // Enemies along the shot, nearest to the line first.
        let mut near: Vec<(&battle_sim::Soldier, f32)> = m
            .soldiers()
            .iter()
            .filter(|o| o.is_alive() && o.team != s.team)
            .filter_map(|o| {
                let c = o.chest();
                let along = (c - origin).dot(dir);
                let miss = (origin + dir * along).distance(c);
                (along >= 0.0 && along <= reach + KNOWN_RADIUS && miss <= KNOWN_RADIUS).then_some((o, miss))
            })
            .collect();
        near.sort_by(|a, b| a.1.total_cmp(&b.1));
        let Some(&(nearest, miss)) = near.first() else { return };
        if miss > AUDIT_RADIUS {
            return;
        }
        let me = sighting(s);
        let mates: Vec<usize> =
            m.soldiers().iter().filter(|q| q.team == s.team && q.id != shooter).map(|q| q.id.index()).collect();
        let known = |o: &battle_sim::Soldier| {
            if mutual_sight(world, &me, &sighting(o)) {
                return true;
            }
            // Heard: the enemy fired lately within earshot of the shooter.
            if let Some((at, from)) = self.state.last_shot[o.id.index()]
                && m.time() - at <= HEARD_SECONDS
            {
                let d = from.distance(s.eye());
                if d <= GUNSHOT_BLOCKED || (d <= GUNSHOT_CLEAR && world.clear_line(from, s.eye())) {
                    return true;
                }
            }
            // Heard walking or landing close enough.
            if let Some((at, pos, r)) = self.state.last_step[o.id.index()]
                && m.time() - at <= HEARD_SECONDS
                && pos.distance(s.eye()) <= r
            {
                return true;
            }
            let oi = o.id.index();
            let seen_by = |snap: &Vec<Option<Sighting>>, viewer: usize| match (snap.get(viewer), snap.get(oi)) {
                (Some(Some(a)), Some(Some(b))) => mutual_sight(world, a, b),
                _ => false,
            };
            self.state.sight.iter().rev().any(|snap| seen_by(snap, shooter.index()))
                || self
                    .state
                    .sight
                    .iter()
                    .rev()
                    .step_by(AUDIT_MATE_STRIDE)
                    .any(|snap| mates.iter().any(|&q| seen_by(snap, q)))
        };
        if !near.iter().any(|(o, _)| known(o)) {
            self.omniscience_shots.push(AuditHit { t: m.time(), shooter: shooter.0, target: nearest.id.0 });
        }
    }
}

/// The median of some numbers.
pub fn median(v: &[f32]) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    let mut s = v.to_vec();
    s.sort_by(f32::total_cmp);
    let n = s.len();
    Some(if n % 2 == 1 { s[n / 2] } else { 0.5 * (s[n / 2 - 1] + s[n / 2]) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_and_medians() {
        assert_eq!([band(3.0), band(15.0), band(39.9), band(60.0), band(200.0)], [0, 1, 1, 2, 3]);
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), Some(2.5));
        assert_eq!(median(&[]), None);
    }
}
