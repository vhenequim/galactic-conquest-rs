//! Match metrics (design section 7), gathered from the events of every
//! tick plus a few looks at the match state. Per team (each team has one
//! difficulty, so "by difficulty" is "by team"): kills, deaths, accuracy
//! by range band, headshots, time to kill, reaction and first contact
//! (from the bots' notes). Per match: ticket curves, the post timeline,
//! bleeding, stuck events, warps, path failures, overlap between soldiers,
//! spawn deaths, cost per tick, and an omniscience audit that does not
//! trust the AI: a bot shot passing within 2 m of an enemy the shooter had
//! no line of sight to at any time in the last 4 s counts.
//!
//! Not measured (they need the AI's internal state): engagement length,
//! time in cover, suppression shots, view tracking without contact.

use std::collections::VecDeque;

use battle_sim::agents::AgentNote;
use battle_sim::collide::CollisionWorld;
use battle_sim::events::{EndReason, MatchEvent};
use battle_sim::hitbox::Zone;
use battle_sim::sim::PhaseTimes;
use battle_sim::soldier::Control;
use battle_sim::{Match, SoldierId, TeamId};
use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Range bands for accuracy, metres: 0-15, 15-40, 40-80, 80+.
pub const BANDS: [f32; 3] = [15.0, 40.0, 80.0];
/// Band names, in order.
pub const BAND_NAMES: [&str; 4] = ["0-15", "15-40", "40-80", "80+"];
/// A shot counts towards an enemy's band when it passes this close, metres.
const SHOT_TARGET_RADIUS: f32 = 3.0;
/// The audit: a shot this close to an enemy needs line of sight...
const AUDIT_RADIUS: f32 = 2.0;
/// ...at some point in the last this many seconds.
const AUDIT_SECONDS: f32 = 4.0;
/// Audit and overlap sampling period, ticks.
const SAMPLE_TICKS: u64 = 6;
/// Soldiers closer than this (horizontally) overlap, metres.
const OVERLAP_DISTANCE: f32 = 0.6;
/// A death this soon after spawning is a spawn death, seconds.
const SPAWN_DEATH_SECONDS: f32 = 3.0;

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
}

/// A stuck event.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct StuckAt {
    pub t: f32,
    pub soldier: u16,
    pub stage: u8,
    pub pos: [f32; 3],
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
    /// Mean milliseconds per tick of each simulation phase.
    pub phase_ms_mean: PhaseTimes,
    /// Seconds into the match and the outcome (`None`: stopped at the cap).
    pub duration_s: f32,
    pub ended: Option<String>,
    #[serde(skip)]
    state: Tracker,
}

/// What the metrics remember between ticks.
#[derive(Debug, Clone, Default)]
struct Tracker {
    /// Per soldier: spawn tick, first hit taken since full health.
    spawned: Vec<u64>,
    first_hit: Vec<Option<f32>>,
    /// Eye, chest and head of every soldier (`None` when not alive), every
    /// `SAMPLE_TICKS`, for the last `AUDIT_SECONDS`.
    sight: VecDeque<Vec<Option<[Vec3; 3]>>>,
    step_ms: Vec<f64>,
    ai_ms: Vec<f64>,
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
        Metrics {
            teams,
            spawns_per_post: vec![0; m.scene().command_posts.len()],
            state: Tracker { spawned: vec![0; n], first_hit: vec![None; n], ..Default::default() },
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
                }
                MatchEvent::Shot { soldier, origin, dir, .. } => {
                    self.shots += 1;
                    let slot = team_of(*soldier).slot();
                    self.teams[slot].shots += 1;
                    self.band_shot(m, *soldier, *origin, *dir);
                    if m.soldier(*soldier).is_some_and(|s| s.control == Control::Bot) {
                        self.audit(m, *soldier, *origin, *dir);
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
                    }
                    self.state.first_hit[target.index()].get_or_insert(now);
                }
                MatchEvent::Killed { victim, killer, .. } => {
                    self.kills += 1;
                    let vt = team_of(*victim);
                    self.teams[vt.slot()].deaths += 1;
                    match killer {
                        Some(k) if team_of(*k) != vt => {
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
                    AgentNote::PathFailed { .. } => self.path_failures += 1,
                    AgentNote::Spotted { soldier, distance, .. } => {
                        let t = &mut self.teams[team_of(*soldier).slot()];
                        t.spotted_at.push(*distance);
                        t.first_contact_s.get_or_insert(now);
                    }
                    AgentNote::Reacted { soldier, seconds, .. } => {
                        self.teams[team_of(*soldier).slot()].reactions.push(*seconds);
                    }
                    AgentNote::Omniscience { .. } => self.omniscience_notes += 1,
                    AgentNote::Stuck { .. } => {}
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
        let mut sorted = self.state.step_ms.clone();
        sorted.sort_by(f64::total_cmp);
        self.step_ms_p99 = sorted
            .get(((sorted.len() as f64 * 0.99) as usize).min(sorted.len().saturating_sub(1)))
            .copied()
            .unwrap_or(0.0);
    }

    /// Positions for the audit, and soldiers standing inside each other.
    fn sample(&mut self, m: &Match, period: f32) {
        let snap: Vec<Option<[Vec3; 3]>> =
            m.soldiers().iter().map(|s| s.is_alive().then(|| [s.eye(), s.chest(), s.head()])).collect();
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
    fn band_shot(&mut self, m: &Match, shooter: SoldierId, origin: Vec3, dir: Vec3) {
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
            self.teams[s.team.slot()].bands[band(along)].shots += 1;
        }
    }

    /// Flags a bot shot passing within 2 m of an enemy the shooter could
    /// not see at any sample of the last 4 s.
    fn audit(&mut self, m: &Match, shooter: SoldierId, origin: Vec3, dir: Vec3) {
        let Some(s) = m.soldier(shooter) else { return };
        let world = m.world();
        let reach = world.ray(origin, dir, 500.0).map_or(500.0, |h| h.distance);
        // The shot's likely target: the enemy it passes nearest to.
        let target = m
            .soldiers()
            .iter()
            .filter(|o| o.is_alive() && o.team != s.team)
            .filter_map(|o| {
                let c = o.chest();
                let along = (c - origin).dot(dir);
                let miss = (origin + dir * along).distance(c);
                (along >= 0.0 && along <= reach + AUDIT_RADIUS && miss <= AUDIT_RADIUS).then_some((o, miss))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((o, _)) = target {
            let c = o.chest();
            let sees = |eye: Vec3, chest: Vec3, head: Vec3| world.clear_line(eye, chest) || world.clear_line(eye, head);
            if sees(s.eye(), c, o.head()) {
                return;
            }
            let (si, oi) = (shooter.index(), o.id.index());
            let seen = self.state.sight.iter().rev().any(|snap| match (snap.get(si), snap.get(oi)) {
                (Some(Some([eye, _, _])), Some(Some([_, chest, head]))) => sees(*eye, *chest, *head),
                _ => false,
            });
            if !seen {
                self.omniscience_shots.push(AuditHit { t: m.time(), shooter: shooter.0, target: o.id.0 });
            }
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
