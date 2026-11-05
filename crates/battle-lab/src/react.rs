//! R1 reaction metrics (`docs/design/reactive-bots.md` section 4.1), every
//! tick from ground truth (the lab may use it; the bots never do).
//!
//! A **hit episode** starts at a non-lethal hit on a bot that took no
//! damage in the previous 5 s and is followed for 6 s or until death.
//! **Hidden** means the attacker's eye has no clear line to the victim's
//! chest or head. An episode is split by whether the victim knew the
//! attacker (a contact under 1 s old) when the bolt landed: about nine in
//! ten are duels the victim was already in; the rest are surprises.
//!
//! An **ally episode** starts at any first hit (lethal or not) for every
//! living team mate bot within 30 m of the victim that was not already
//! targeting the attacker, and is followed for 3 s: when it faces the
//! attacker (within 30 and 45 degrees), when it acts (its goal changes to
//! a fighting or cover goal, or it targets the attacker; whether it was
//! already in such a goal is kept), when its threat
//! level reaches Alert, and when it fires at the attacker (a shot passing
//! within 3 m of the attacker's chest).
//!
//! Every tick, per living bot: ticks moving to cover with a target and of
//! them standing still, cover episodes that froze (8 s without a shot or a
//! move while a known enemy is within 60 m), cover spot switches, entries
//! into the reaction and cover goals, how often a bot that left cover is
//! hit again by the same attacker within 10 s, the time at each threat
//! level and sprinting near posts. Bots' callouts are counted per kind,
//! and the direction cues they note are compared with the true attacker.

use std::collections::BTreeMap;

use battle_ai::BotBrief;
use battle_sim::agents::{AgentNote, CalloutKind};
use battle_sim::events::MatchEvent;
use battle_sim::soldier::Control;
use battle_sim::{Match, SoldierId};
use glam::Vec3;
use serde::{Deserialize, Serialize};

/// A hit starts an episode when the victim took no damage for this long, seconds.
pub const EPISODE_GAP: f32 = 5.0;
/// Victim episodes are followed this long, seconds.
pub const VICTIM_WINDOW: f32 = 6.0;
/// Ally episodes are followed this long, seconds.
pub const ALLY_WINDOW: f32 = 3.0;
/// Team mates this close to a victim are its allies, metres.
pub const ALLY_RANGE: f32 = 30.0;
/// A shot passing this close to the attacker's chest is fired at it, metres.
pub const FIRE_RADIUS: f32 = 3.0;
/// Moving faster than this counts as moving, m/s.
pub const MOVE_SPEED: f32 = 2.0;
/// A heading this far off the motion at the hit is a change of motion, degrees.
pub const SHIFT_ANGLE: f32 = 45.0;
/// Crouched this close to its cover spot counts as in cover, metres.
pub const COVER_RADIUS: f32 = 1.5;
/// A cover episode with no shot and no move for this long while an enemy
/// is known is frozen, seconds.
pub const FROZEN_SECONDS: f32 = 8.0;
/// A bot hit again by the same attacker this soon after leaving cover
/// counts as re-hit, seconds.
pub const REHIT_SECONDS: f32 = 10.0;
/// Soldiers within this of a post's centre are near it, metres.
pub const POST_RANGE: f32 = 25.0;

/// Goals that count as a reaction to fire.
pub const COVER_GOALS: [&str; 3] = ["take cover", "retreat", "react"];
/// Goals an ally switching to counts as acting.
pub const ACT_GOALS: [&str; 8] =
    ["take cover", "retreat", "react", "engage", "suppress", "investigate", "eyes on", "flank"];

/// One victim's 6 s after a non-lethal hit. Times are seconds after the hit.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HitEpisode {
    pub t: f32,
    pub victim: u16,
    pub attacker: u16,
    /// The victim's team slot.
    pub team: u8,
    pub dist: f32,
    /// The victim had a contact of the attacker under 1 s old.
    pub known: bool,
    /// The attacker was the victim's target.
    pub was_target: bool,
    /// Degrees between the victim's view and the attacker.
    pub angle: f32,
    /// First tick moving over 2 m/s in a cover or reaction goal, or hidden.
    pub first_move: Option<f32>,
    /// First visible change of motion (the R1 review's G1): over 2 m/s on a
    /// heading at least 45 degrees off the motion at the hit (or starting
    /// from under 1 m/s), crouching when it stood, or hidden.
    pub first_shift: Option<f32>,
    /// Distance from the hit spot at +1 s (or at death).
    pub moved_1s: f32,
    /// Hidden, or crouched within 1.5 m of its cover spot, at +2 s (or at death).
    pub covered_2s: bool,
    /// Hidden, or at its cover spot in the cover goal (ducked or peeking),
    /// at +2 s (or at death).
    pub at_cover_2s: bool,
    /// Seconds visible to the attacker while alive, in the first 3 s.
    pub exposed_3s: f32,
    pub alive_3s: bool,
    /// First shot at the attacker.
    pub fire_back: Option<f32>,
    /// First tick hidden or crouched in cover.
    pub arrive: Option<f32>,
    /// First shot at the attacker after `arrive`.
    pub shot_after_arrive: Option<f32>,
    pub died: Option<f32>,
    /// First tick in a cover or reaction goal.
    pub react: Option<f32>,
}

/// One ally's 3 s after a team mate within 30 m was hit.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AllyEpisode {
    pub t: f32,
    /// The hit this episode belongs to (per match).
    pub event: u32,
    pub ally: u16,
    pub team: u8,
    /// In the victim's squad.
    pub mate: bool,
    pub dist: f32,
    /// A clear line from the ally's eye to the attacker's chest at the hit.
    pub los: bool,
    pub turn30: Option<f32>,
    pub turn45: Option<f32>,
    pub act: Option<f32>,
    pub alert: Option<f32>,
    pub fire: Option<f32>,
    /// In a fight or cover goal at the hit.
    pub busy: bool,
    /// The tick of `max(turn45, act)`, for same-tick pairs.
    pub alert_tick: Option<u64>,
}

impl AllyEpisode {
    /// The ally's visible response: it faced the attacker and acted.
    pub fn response(&self) -> Option<f32> {
        Some(self.turn45?.max(self.act?))
    }
}

/// The reaction metrics of one match.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Reactions {
    pub hits: Vec<HitEpisode>,
    pub allies: Vec<AllyEpisode>,
    /// Ticks in a cover goal walking (`goto`) with a target, and of them
    /// under 0.5 m/s.
    pub displace_ticks: u32,
    pub displace_still: u32,
    /// Cover-goal episodes and the frozen ones.
    pub cover_episodes: u32,
    pub frozen: u32,
    /// Cover spot changes.
    pub cover_switches: u32,
    /// Living bot seconds.
    pub bot_seconds: f32,
    /// Entries into the reaction goal and the take-cover goal.
    pub react_entries: u32,
    pub cover_entries: u32,
    /// Bots leaving a cover goal, and those hit again by their last
    /// attacker within 10 s.
    pub cover_leaves: u32,
    pub rehits: u32,
    /// Living-bot ticks at each threat level (calm, alert, danger, pinned).
    pub level_ticks: [u32; 4],
    /// Living-bot ticks near a post, and of them sprinting.
    pub post_ticks: u32,
    pub post_sprint: u32,
    /// Callouts per kind, and the same line again within 30 m and 4 s.
    pub callouts: BTreeMap<String, u32>,
    pub callout_repeats: u32,
    /// Degrees between each direction cue and the true attacker, per source.
    pub cue_errors: BTreeMap<String, Vec<f32>>,
    #[serde(skip)]
    state: Tracker,
}

#[derive(Debug, Clone)]
struct Active {
    ep: usize,
    victim: SoldierId,
    attacker: SoldierId,
    start: Vec3,
    /// The attacker's eye, last seen alive.
    eye: Vec3,
    /// The victim's horizontal velocity and stance at the hit.
    vel0: Vec3,
    crouched0: bool,
}

#[derive(Debug, Clone)]
struct ActiveAlly {
    ep: usize,
    ally: SoldierId,
    attacker: SoldierId,
    goal0: &'static str,
}

#[derive(Debug, Clone, Default)]
struct BotTrack {
    goal: &'static str,
    cover: Option<Vec3>,
    cover_since: Option<f32>,
    last_act: f32,
    frozen_counted: bool,
    last_attacker: Option<SoldierId>,
    left_cover: Option<(f32, SoldierId)>,
}

#[derive(Debug, Clone, Default)]
struct Tracker {
    init: bool,
    last_damage: Vec<f32>,
    /// The last enemy that hit or near-missed each soldier, and when.
    attacked_by: Vec<Option<(f32, SoldierId)>>,
    active: Vec<Active>,
    allies: Vec<ActiveAlly>,
    bots: Vec<BotTrack>,
    callouts: Vec<(f32, CalloutKind, Vec3)>,
    events: u32,
    posts: Vec<Vec3>,
}

fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

fn angle(a: Vec3, b: Vec3) -> f32 {
    a.normalize_or_zero().dot(b.normalize_or_zero()).clamp(-1.0, 1.0).acos().to_degrees()
}

/// Distance from `p` to the ray from `origin` along unit `dir` (infinite
/// behind the origin).
fn ray_distance(origin: Vec3, dir: Vec3, p: Vec3) -> f32 {
    let along = (p - origin).dot(dir);
    if along < 0.0 {
        return f32::INFINITY;
    }
    (origin + dir * along).distance(p)
}

impl Reactions {
    /// Reads the tick `m` just stepped. `brief` and `knows` are
    /// `Brains::brief` and `Brains::knows`.
    pub fn observe(
        &mut self,
        m: &Match,
        brief: impl Fn(SoldierId) -> Option<BotBrief>,
        knows: impl Fn(SoldierId, SoldierId) -> bool,
    ) {
        let now = m.time();
        let dt = m.dt();
        let n = m.soldiers().len();
        if !self.state.init {
            self.state.init = true;
            self.state.last_damage = vec![f32::NEG_INFINITY; n];
            self.state.attacked_by = vec![None; n];
            self.state.bots = vec![BotTrack::default(); n];
            self.state.posts = m
                .scene()
                .command_posts
                .iter()
                .map(|c| Vec3::from(c.capture.as_ref().map_or(c.pose.translation, |v| v.pose.translation)))
                .collect();
        }
        let world = m.world();
        for e in m.events() {
            match e {
                MatchEvent::Damaged { target, shooter, killed, .. } => {
                    let (Some(v), Some(a)) = (m.soldier(*target), m.soldier(*shooter)) else { continue };
                    if v.team == a.team || v.control != Control::Bot {
                        continue;
                    }
                    self.state.attacked_by[target.index()] = Some((now, *shooter));
                    let track = &mut self.state.bots[target.index()];
                    if let Some((left, by)) = track.left_cover
                        && by == *shooter
                        && now - left <= REHIT_SECONDS
                    {
                        self.rehits += 1;
                        track.left_cover = None;
                    }
                    track.last_attacker = Some(*shooter);
                    let first = now - self.state.last_damage[target.index()] > EPISODE_GAP;
                    self.state.last_damage[target.index()] = now;
                    if !first {
                        continue;
                    }
                    let vb = brief(*target);
                    if !killed {
                        self.hits.push(HitEpisode {
                            t: now,
                            victim: target.0,
                            attacker: shooter.0,
                            team: v.team.slot() as u8,
                            dist: v.chest().distance(a.eye()),
                            known: knows(*target, *shooter),
                            was_target: vb.is_some_and(|b| b.target == Some(*shooter)),
                            angle: angle(v.view_dir(), a.chest() - v.eye()),
                            react: vb.filter(|b| COVER_GOALS.contains(&b.goal)).map(|_| 0.0),
                            ..Default::default()
                        });
                        self.state.active.push(Active {
                            ep: self.hits.len() - 1,
                            victim: *target,
                            attacker: *shooter,
                            start: v.mover.feet,
                            eye: a.eye(),
                            vel0: flat(v.mover.velocity),
                            crouched0: v.mover.crouched,
                        });
                    }
                    let event = self.state.events;
                    self.state.events += 1;
                    for s in m.soldiers() {
                        if s.id == *target
                            || s.team != v.team
                            || !s.is_alive()
                            || s.control != Control::Bot
                            || s.mover.feet.distance(v.mover.feet) > ALLY_RANGE
                        {
                            continue;
                        }
                        let Some(b) = brief(s.id) else { continue };
                        if b.target == Some(*shooter) {
                            continue;
                        }
                        self.allies.push(AllyEpisode {
                            t: now,
                            event,
                            ally: s.id.0,
                            team: s.team.slot() as u8,
                            mate: b.squad.is_some() && b.squad == vb.and_then(|x| x.squad),
                            dist: s.mover.feet.distance(v.mover.feet),
                            los: world.clear_line(s.eye(), a.chest()),
                            ..Default::default()
                        });
                        self.state.allies.push(ActiveAlly {
                            ep: self.allies.len() - 1,
                            ally: s.id,
                            attacker: *shooter,
                            goal0: b.goal,
                        });
                        // Already fighting or in cover (G7 and G9 are about the others).
                        if ACT_GOALS.contains(&b.goal) {
                            let last = self.allies.len() - 1;
                            self.allies[last].busy = true;
                        }
                    }
                }
                MatchEvent::NearMiss { soldier, shooter, .. } => {
                    self.state.attacked_by[soldier.index()] = Some((now, *shooter));
                }
                MatchEvent::Shot { soldier, origin, dir, .. } => {
                    self.state.bots[soldier.index()].last_act = now;
                    for a in &self.state.active {
                        if a.victim != *soldier {
                            continue;
                        }
                        let Some(att) = m.soldier(a.attacker) else { continue };
                        if ray_distance(*origin, *dir, att.chest()) > FIRE_RADIUS {
                            continue;
                        }
                        let ep = &mut self.hits[a.ep];
                        let rel = now - ep.t;
                        ep.fire_back.get_or_insert(rel);
                        if ep.arrive.is_some_and(|t| rel >= t) {
                            ep.shot_after_arrive.get_or_insert(rel);
                        }
                    }
                    for a in &self.state.allies {
                        if a.ally != *soldier {
                            continue;
                        }
                        let Some(att) = m.soldier(a.attacker) else { continue };
                        if ray_distance(*origin, *dir, att.chest()) <= FIRE_RADIUS {
                            let ep = &mut self.allies[a.ep];
                            ep.fire.get_or_insert(now - ep.t);
                        }
                    }
                }
                MatchEvent::Agent(AgentNote::Callout { soldier, kind }) => {
                    *self.callouts.entry(kind.text().to_string()).or_default() += 1;
                    let at = m.soldier(*soldier).map_or(Vec3::ZERO, |s| s.mover.feet);
                    self.state.callouts.retain(|(t, _, _)| now - t <= 4.0);
                    if self.state.callouts.iter().any(|(_, k, p)| k == kind && p.distance(at) <= 30.0) {
                        self.callout_repeats += 1;
                    }
                    self.state.callouts.push((now, *kind, at));
                }
                MatchEvent::Agent(AgentNote::Cue { soldier, source, eye, dir, about }) => {
                    let subject = about.unwrap_or(*soldier);
                    let Some(Some((t, by))) = self.state.attacked_by.get(subject.index()) else { continue };
                    let Some(att) = m.soldier(*by).filter(|_| now - t <= 2.0) else { continue };
                    let err = angle(flat(*dir), flat(att.chest() - *eye));
                    self.cue_errors.entry(source.name().to_string()).or_default().push(err);
                }
                _ => {}
            }
        }

        // Victims.
        let hits = &mut self.hits;
        self.state.active.retain_mut(|a| {
            let ep = &mut hits[a.ep];
            let rel = now - ep.t;
            let Some(v) = m.soldier(a.victim) else { return false };
            if !v.is_alive() || ep.died.is_some() {
                ep.died.get_or_insert(rel);
                ep.alive_3s = ep.died.is_none_or(|d| d > 3.0);
                return false;
            }
            if let Some(att) = m.soldier(a.attacker).filter(|s| s.is_alive()) {
                a.eye = att.eye();
            }
            let hidden = !world.clear_line(a.eye, v.chest()) && !world.clear_line(a.eye, v.head());
            let speed = flat(v.mover.velocity).length();
            let b = brief(a.victim);
            let covering = b.is_some_and(|b| COVER_GOALS.contains(&b.goal));
            if ep.first_move.is_none() && ((speed > MOVE_SPEED && covering) || hidden) {
                ep.first_move = Some(rel);
            }
            let vel = flat(v.mover.velocity);
            let turned = speed > MOVE_SPEED && (a.vel0.length() < 1.0 || angle(vel, a.vel0) >= SHIFT_ANGLE);
            if ep.first_shift.is_none() && rel > 0.0 && (turned || (v.mover.crouched && !a.crouched0) || hidden) {
                ep.first_shift = Some(rel);
            }
            if rel <= 1.0 {
                ep.moved_1s = flat(v.mover.feet - a.start).length();
            }
            let at_spot = b.and_then(|b| b.cover).is_some_and(|c| flat(c - v.mover.feet).length() < COVER_RADIUS);
            let in_cover = hidden || (v.mover.crouched && at_spot);
            if rel <= 2.0 {
                ep.covered_2s = in_cover;
                // Peeking from its spot is still in cover.
                ep.at_cover_2s = hidden || (at_spot && b.is_some_and(|b| b.goal == "take cover"));
            }
            if rel <= 3.0 && !hidden {
                ep.exposed_3s += dt;
            }
            if ep.arrive.is_none() && in_cover {
                ep.arrive = Some(rel);
            }
            if ep.react.is_none() && b.is_some_and(|b| COVER_GOALS.contains(&b.goal)) {
                ep.react = Some(rel);
            }
            if rel >= VICTIM_WINDOW {
                ep.alive_3s = true;
                return false;
            }
            true
        });

        // Allies.
        let allies = &mut self.allies;
        let tick = m.tick();
        self.state.allies.retain(|a| {
            let ep = &mut allies[a.ep];
            let rel = now - ep.t;
            let (Some(s), Some(att)) = (m.soldier(a.ally), m.soldier(a.attacker)) else { return false };
            if !s.is_alive() || rel > ALLY_WINDOW {
                return false;
            }
            let off = angle(s.view_dir(), att.chest() - s.eye());
            if off < 30.0 {
                ep.turn30.get_or_insert(rel);
            }
            if off < 45.0 {
                ep.turn45.get_or_insert(rel);
            }
            if let Some(b) = brief(a.ally) {
                if ep.act.is_none()
                    && ((b.goal != a.goal0 && ACT_GOALS.contains(&b.goal)) || b.target == Some(a.attacker))
                {
                    ep.act = Some(rel);
                }
                if b.level >= 1 {
                    ep.alert.get_or_insert(rel);
                }
            }
            if ep.alert_tick.is_none() && ep.response().is_some() {
                ep.alert_tick = Some(tick);
            }
            true
        });

        // Every living bot.
        for s in m.soldiers().iter().filter(|s| s.is_alive() && s.control == Control::Bot) {
            let Some(b) = brief(s.id) else { continue };
            let track = &mut self.state.bots[s.id.index()];
            self.bot_seconds += dt;
            self.level_ticks[usize::from(b.level.min(3))] += 1;
            if self.state.posts.iter().any(|p| flat(*p - s.mover.feet).length() < POST_RANGE) {
                self.post_ticks += 1;
                self.post_sprint += u32::from(s.mover.sprinting);
            }
            let speed = flat(s.mover.velocity).length();
            let covering = COVER_GOALS.contains(&b.goal);
            if covering && b.action == "goto" && b.target.is_some() {
                self.displace_ticks += 1;
                self.displace_still += u32::from(speed < 0.5);
            }
            if b.goal != track.goal {
                let was = COVER_GOALS.contains(&track.goal);
                if b.goal == "react" {
                    self.react_entries += 1;
                }
                if b.goal == "take cover" {
                    self.cover_entries += 1;
                }
                if b.goal == "take cover" && track.goal != "take cover" {
                    self.cover_episodes += 1;
                    track.cover_since = Some(now);
                    track.frozen_counted = false;
                    track.last_act = now;
                }
                if b.goal != "take cover" {
                    track.cover_since = None;
                }
                if was && !covering {
                    self.cover_leaves += 1;
                    track.left_cover = track.last_attacker.map(|a| (now, a));
                }
                track.goal = b.goal;
            }
            if let (Some(c), Some(p)) = (b.cover, track.cover)
                && c.distance(p) > 1.0
            {
                self.cover_switches += 1;
            }
            track.cover = b.cover.or(track.cover.filter(|_| covering));
            if speed > 1.0 {
                track.last_act = now;
            }
            if let Some(since) = track.cover_since
                && !track.frozen_counted
                && b.threat_near
                && now - since > FROZEN_SECONDS
                && now - track.last_act > FROZEN_SECONDS
            {
                self.frozen += 1;
                track.frozen_counted = true;
            }
        }
        // A dead bot starts afresh.
        for s in m.soldiers().iter().filter(|s| !s.is_alive()) {
            let track = &mut self.state.bots[s.id.index()];
            if !track.goal.is_empty() {
                *track = BotTrack::default();
            }
        }
    }
}
