//! Perception: the only code allowed to call `MatchView::sensors()` (a
//! source test in `lib.rs` checks it). It turns ground truth into what a
//! bot could have noticed: sight through a view cone with awareness that
//! builds up over time and line-of-sight rays against bullet-blocking
//! shapes, hearing of gunshots, footsteps and landings, near misses and
//! damage directions, memory of last known positions, and squad callouts.
//! Everything downstream (aim, decisions, squads) reads [`Perception`]
//! only.
//!
//! Since R1 (`docs/design/reactive-bots.md`) a bot also keeps a **threat**
//! value with levels (calm, alert, danger), raised by its own hits and
//! near misses, by enemy bursts it hears (never past alert on their own),
//! by friends it sees or hears hit or killed, and by team mates' callouts;
//! and it turns those friends' misfortunes into direction **cues** for the
//! brain. A cue's direction comes from the bot's own senses (the bolt's
//! line at a friend it saw hit, the gunshot it heard) or from the callout;
//! never from who shot.
//!
//! Percepts are old: positions come from the match history
//! `perception_lag` ago, never from the current state. Sight runs at
//! 10 Hz, staggered by soldier id; hearing, near misses and damage every
//! tick. A visible contact's position is refreshed every tick from the
//! lagged snapshot (tracking), its visibility only at the sight updates.

use std::collections::HashMap;

use battle_sim::agents::{CalloutKind, CueSource};
use battle_sim::events::{MatchEvent, NoiseKind};
use battle_sim::history::SoldierSnap;
use battle_sim::rng::SimRng;
use battle_sim::view::AllyEventKind;
use battle_sim::{MatchView, SoldierId, TeamId, Tick};
use glam::Vec3;
use rayon::prelude::*;

use crate::profile::BotProfile;
use crate::util::{angle_between, flat};

pub mod ordnance;

/// Vision range at every difficulty, metres.
pub const VISION_RANGE: f32 = 150.0;
/// Half-angle of full-rate central vision, degrees.
pub const CENTRAL_HALF_ANGLE: f32 = 50.0;
/// Half-angle of peripheral vision (noticed at 0.35x the rate), degrees.
pub const PERIPHERAL_HALF_ANGLE: f32 = 80.0;
/// Awareness lost per second while a target is not visible.
pub const AWARENESS_DECAY: f32 = 0.3;
/// Sight updates per second.
pub const SIGHT_HZ: f32 = 10.0;
/// Most contacts remembered.
pub const MAX_CONTACTS: usize = 8;
/// Gunshots carry this far with a clear line, and half as far blocked.
pub const GUNSHOT_RANGE: f32 = 100.0;
/// Landings are heard within this.
pub const LANDING_RANGE: f32 = 15.0;
/// A lost contact is extrapolated for at most this long, seconds.
pub const EXTRAPOLATE: f32 = 1.0;
/// Within this distance an enemy in plain view is noticed quickly even in
/// the periphery or crouched, metres.
pub const CLOSE_RANGE: f32 = 15.0;
/// An enemy within this angle of where the last hit or near miss came
/// from is noticed 3x faster for [`ALERT_SECONDS`], degrees.
pub const ALERT_ANGLE: f32 = 25.0;
pub const ALERT_SECONDS: f32 = 2.0;
/// A friend hit or killed this close is felt as one's own danger, metres.
pub const ALLY_NEAR: f32 = 15.0;
/// A friend's hit is seen within this distance (and the 80 degree cone), metres.
pub const ALLY_SEEN: f32 = 80.0;
/// A callout from this close raises threat, metres.
pub const CALLOUT_NEAR: f32 = 40.0;
/// A hit or near miss's distance comes from a gunshot heard this recently
/// within this angle of its direction (else [`DEFAULT_SHOT_RANGE`]).
pub const SHOT_MATCH_SECONDS: f32 = 1.0;
pub const SHOT_MATCH_ANGLE: f32 = 20.0;
pub const DEFAULT_SHOT_RANGE: f32 = 30.0;
/// Danger needs a personal stimulus this recent, seconds, and ends at the
/// latest twice this long after the last one (hearing alone never keeps it).
pub const PERSONAL_SECONDS: f32 = 3.0;
/// Gunfire heard and friends' misfortunes seen raise threat only within
/// this of the bot (design 3.9: farther fights leave it calm), metres.
pub const ALERT_RANGE: f32 = 40.0;
/// Enemy bolts striking this close to the chest count as fire landing on
/// the bot (they pin it in cover as near misses do), metres.
pub const IMPACT_NEAR: f32 = 1.5;
/// One enemy's shots add hearing threat at most this often (once per burst), seconds.
pub const BURST_SECONDS: f32 = 0.5;
/// Threat increments are scaled by this in cover hidden from the threat.
pub const COVER_GAIN: f32 = 0.3;

/// How dangerous a bot's surroundings feel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Level {
    /// Today's behaviour: sprint, shortest paths, the objective first.
    #[default]
    Calm,
    /// A fight nearby: face it, no sprinting, ready.
    Alert,
    /// Being shot at (or a friend hit beside it): the contact reaction.
    Danger,
}

/// Something a bot learnt about a threat through its team: the direction
/// estimate as a point (`None`: only that it happened, there), the friend
/// it is about and where that friend was.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cue {
    pub source: CueSource,
    pub estimate: Option<Vec3>,
    /// The friend hit, killed or calling.
    pub about: SoldierId,
    pub at: Vec3,
    pub killed: bool,
}

/// Where a contact's knowledge came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Seen,
    Heard,
    /// A squad mate's callout.
    Told,
    /// Took damage from that direction.
    Hit,
}

/// A remembered enemy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Contact {
    /// Known identity (heard contacts may have none).
    pub soldier: Option<SoldierId>,
    /// The chest, as last perceived.
    pub pos: Vec3,
    pub vel: Vec3,
    /// Match seconds when last seen or heard.
    pub last: f32,
    pub source: Source,
    /// 0..1.
    pub confidence: f32,
    pub visible_now: bool,
    /// The head, as last perceived.
    pub head: Vec3,
    /// A point of the body that was visible at the last sight update (the
    /// chest when it was): where to aim when the chest is hidden.
    pub aim_point: Vec3,
    /// Fraction of the sample points visible at the last sight update.
    pub visible: f32,
    /// Crouched when last seen.
    pub crouched: bool,
    /// Lying downed when last seen (T3): seen bodies only, never learnt
    /// otherwise. A downed contact is no threat; the finishing rule
    /// (`brain/support.rs`) decides when it is a target.
    pub downed: bool,
}

impl Contact {
    /// Where the contact probably is now: its last position moved on by
    /// its velocity for at most [`EXTRAPOLATE`] seconds.
    pub fn predicted(&self, now: f32) -> Vec3 {
        let t = (now - self.last).clamp(0.0, EXTRAPOLATE);
        self.pos + flat(self.vel) * t
    }

    /// Seconds since last seen or heard.
    pub fn age(&self, now: f32) -> f32 {
        (now - self.last).max(0.0)
    }
}

/// What one sight check found about one enemy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SightResult {
    pub enemy: SoldierId,
    /// Fraction of chest, head and pelvis visible (chest clear counts as 1).
    pub visible: f32,
    pub distance: f32,
    /// Outside central vision (noticed at 0.35x).
    pub peripheral: bool,
    /// The lagged snapshot the check used.
    pub snap: SoldierSnap,
    /// The visible sample point.
    pub point: Vec3,
}

/// One bot's percepts.
#[derive(Debug, Clone)]
pub struct Perception {
    pub contacts: Vec<Contact>,
    /// Awareness building up per enemy, 0..1.
    pub awareness: Vec<(SoldierId, f32)>,
    /// Suppression from near misses (+0.25 each times
    /// [`Perception::suppression_scale`], decays 0.5/s).
    pub suppression: f32,
    /// The share of suppression that reaches this bot: its class's (droids
    /// 0.5). Set by the brain before each update; 1 by default.
    pub suppression_scale: f32,
    /// Match seconds of the last near miss or damage.
    pub under_fire_at: Option<f32>,
    /// Match seconds of the last damage.
    pub damaged_at: Option<f32>,
    /// Hits taken during the last update (for flinching).
    pub hits: u32,
    /// Where the last noise worth turning to came from, and when.
    pub heard: Option<(Vec3, f32)>,
    /// Enemies spotted (awareness reached 1) during the last update.
    pub spotted: Vec<(SoldierId, f32)>,
    /// Contacts seen during the last update, for squad callouts.
    pub sightings: Vec<Contact>,
    /// Match seconds of the last sight update.
    pub last_sight: Option<f32>,
    rng: SimRng,
    /// When each enemy was last called out.
    called: Vec<(SoldierId, f32)>,
    /// Where the last hit or near miss seemed to come from (a direction
    /// from the eye), and when.
    alert: Option<(Vec3, f32)>,
    /// The eye at the last update.
    eye: Vec3,
    /// Threat, 0..1 (see the module docs), and its level.
    pub threat: f32,
    pub level: Level,
    /// When the bot last had a personal stimulus: a hit, a near miss, a
    /// friend hit within 15 m.
    pub personal_at: Option<f32>,
    /// Hidden from the threat in cover (set by the brain): threat rises
    /// slower and suppression wears off faster.
    pub in_cover: bool,
    /// Near misses during the last update: the direction they seemed to
    /// come from (unit, horizontal) and whether no seen enemy is within 30
    /// degrees of it.
    pub near_misses: Vec<(Vec3, bool)>,
    /// Near misses of the last second.
    recent_misses: Vec<f32>,
    /// Enemy bolts that struck the world within [`IMPACT_NEAR`] of the
    /// chest during the last update (fire landing on the bot's cover).
    pub impacts_near: u32,
    /// The direction the last hit seemed to come from, and when.
    pub hit_dir: Option<(Vec3, f32)>,
    /// Where the last hit or near miss seemed to come from, and when.
    pub shot_from: Option<(Vec3, f32)>,
    /// Cues due this update, and cues waiting for the bot's alert delay.
    pub cues: Vec<Cue>,
    pending: Vec<(f32, Cue)>,
    /// Callouts the bot wants to make (Brains sends them, rate limited).
    pub calls: Vec<(CalloutKind, Option<Vec3>)>,
    /// Per enemy, when its shots last added hearing threat.
    bursts: Vec<(SoldierId, f32)>,
    /// Gunshots heard in the last second (the position guessed).
    recent_shots: Vec<(Vec3, f32)>,
    /// S3: grenades and rockets seen or heard, glints (the arms module's,
    /// `perception/ordnance.rs`).
    pub ordnance: ordnance::OrdnanceSense,
}

impl Default for Perception {
    fn default() -> Self {
        Perception::new(SimRng::new(0))
    }
}

/// What a bot needs to know about itself to look around.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewer {
    pub id: SoldierId,
    pub team: TeamId,
    pub eye: Vec3,
    pub dir: Vec3,
    /// Perception lag in ticks.
    pub lag: usize,
}

impl Viewer {
    /// Bot `me` as it stands in `view` (`None` when dead or not on a team view).
    pub fn of(me: SoldierId, view: &MatchView<'_>, profile: &BotProfile) -> Option<Viewer> {
        let team = view.roster().nth(me.index())?.team;
        let s = view.team(team).get(me)?;
        s.is_alive().then(|| Viewer { id: me, team, eye: s.eye(), dir: s.view_dir(), lag: lag_ticks(view, profile) })
    }
}

/// The perception lag of a profile in ticks of `view`.
pub fn lag_ticks(view: &MatchView<'_>, profile: &BotProfile) -> usize {
    (profile.perception_lag / view.dt()).round().max(0.0) as usize
}

/// Ticks between sight updates.
pub fn sight_period(view: &MatchView<'_>) -> u64 {
    ((1.0 / SIGHT_HZ) / view.dt()).round().max(1.0) as u64
}

/// True when bot `id` updates its sight this tick (staggered by id).
pub fn sight_due(view: &MatchView<'_>, id: SoldierId) -> bool {
    (view.tick() + u64::from(id.0)) % sight_period(view) == 0
}

/// The pelvis of a snapshot.
fn pelvis(s: &SoldierSnap) -> Vec3 {
    s.feet + Vec3::Y * if s.crouched { 0.6 } else { 0.9 }
}

/// Which soldiers are alive now, by index (public: the scoreboard shows it).
fn alive_now(view: &MatchView<'_>) -> Vec<bool> {
    view.roster().map(|r| r.alive).collect()
}

/// Enemies inside the viewer's range and cone in its lagged snapshot, with
/// distance and whether they are peripheral (no rays yet). An enemy dead
/// now is skipped although the lagged snapshot still shows it alive: the
/// kill feed has already told everyone.
fn candidates(view: &MatchView<'_>, v: &Viewer, alive: &[bool]) -> Vec<(SoldierSnap, f32, bool)> {
    let sensors = view.sensors();
    let Some(snap) = sensors.history().ago(v.lag) else { return Vec::new() };
    snap.soldiers
        .iter()
        // A downed body is seen as a body (T3); the roster shows it alive.
        .filter(|s| (s.alive || s.downed) && s.team != v.team && alive.get(s.id.index()).copied().unwrap_or(false))
        .filter_map(|s| {
            let to = s.chest - v.eye;
            let d = to.length();
            if d > VISION_RANGE {
                return None;
            }
            let angle = angle_between(v.dir, to);
            (angle <= PERIPHERAL_HALF_ANGLE).then_some((*s, d, angle > CENTRAL_HALF_ANGLE))
        })
        .collect()
}

/// Line of sight from `eye` to a snapshot: chest, then head and pelvis.
/// Returns the visible fraction and a visible point.
fn line_of_sight(view: &MatchView<'_>, eye: Vec3, s: &SoldierSnap) -> (f32, Vec3) {
    let world = view.world();
    if world.clear_line(eye, s.chest) {
        return (1.0, s.chest);
    }
    let head = world.clear_line(eye, s.head);
    let pel = pelvis(s);
    let low = world.clear_line(eye, pel);
    let vis = (u8::from(head) + u8::from(low)) as f32 / 3.0;
    let point = if head { s.head } else { pel };
    (vis, point)
}

/// Sight checks for one viewer, without the shared cache.
pub fn look(view: &MatchView<'_>, v: &Viewer) -> Vec<SightResult> {
    candidates(view, v, &alive_now(view))
        .into_iter()
        .map(|(snap, distance, peripheral)| {
            let (visible, point) = line_of_sight(view, v.eye, &snap);
            SightResult { enemy: snap.id, visible, distance, peripheral, snap, point }
        })
        .collect()
}

/// Line-of-sight results shared between the bots of a match: the line
/// between two soldiers is about the same both ways, so a result is
/// reused for the other direction for one sight period.
#[derive(Debug, Clone, Default)]
pub struct SightCache {
    /// Unordered pair -> (tick computed, visible fraction).
    entries: HashMap<(u16, u16), (Tick, f32)>,
    pub rays: u64,
    pub hits: u64,
    /// Cast the rays on the rayon pool (same results either way).
    pub parallel: bool,
}

impl SightCache {
    /// Sight checks for every viewer (in id order), parallel and
    /// deterministic: the order of reuse is fixed by the viewers' order.
    pub fn look_all(&mut self, view: &MatchView<'_>, viewers: &[Viewer]) -> Vec<Vec<SightResult>> {
        let tick = view.tick();
        let period = sight_period(view);
        let alive = alive_now(view);
        let cands: Vec<Vec<(SoldierSnap, f32, bool)>> = if self.parallel {
            viewers.par_iter().map(|v| candidates(view, v, &alive)).collect()
        } else {
            viewers.iter().map(|v| candidates(view, v, &alive)).collect()
        };
        // Which pairs need rays, in viewer order; the first viewer of a pair
        // this tick computes it.
        enum Slot {
            Cached(f32),
            Job(usize),
        }
        let mut jobs: Vec<(usize, SoldierSnap)> = Vec::new();
        let mut scheduled: HashMap<(u16, u16), usize> = HashMap::new();
        let mut slots: Vec<Vec<Slot>> = Vec::with_capacity(viewers.len());
        for (vi, (v, cs)) in viewers.iter().zip(&cands).enumerate() {
            let mut row = Vec::with_capacity(cs.len());
            for (snap, _, _) in cs {
                let key = (v.id.0.min(snap.id.0), v.id.0.max(snap.id.0));
                if let Some(&(t, vis)) = self.entries.get(&key)
                    && tick.saturating_sub(t) < period
                {
                    self.hits += 1;
                    row.push(Slot::Cached(vis));
                } else if let Some(&j) = scheduled.get(&key) {
                    self.hits += 1;
                    row.push(Slot::Job(j));
                } else {
                    scheduled.insert(key, jobs.len());
                    row.push(Slot::Job(jobs.len()));
                    jobs.push((vi, *snap));
                }
            }
            slots.push(row);
        }
        let ray = |(vi, snap): &(usize, SoldierSnap)| line_of_sight(view, viewers[*vi].eye, snap);
        let done: Vec<(f32, Vec3)> =
            if self.parallel { jobs.par_iter().map(ray).collect() } else { jobs.iter().map(ray).collect() };
        self.rays += jobs.len() as u64;
        for ((vi, snap), (vis, _)) in jobs.iter().zip(&done) {
            let a = viewers[*vi].id.0;
            self.entries.insert((a.min(snap.id.0), a.max(snap.id.0)), (tick, *vis));
        }
        if tick % 240 == 0 {
            self.entries.retain(|_, (t, _)| tick.saturating_sub(*t) < 4 * period);
        }
        viewers
            .iter()
            .zip(cands)
            .zip(slots)
            .map(|((_, cs), row)| {
                cs.into_iter()
                    .zip(row)
                    .map(|((snap, distance, peripheral), slot)| {
                        let (visible, point) = match slot {
                            Slot::Job(j) => done[j],
                            Slot::Cached(vis) => (vis, snap.chest),
                        };
                        let point = if visible >= 1.0 { snap.chest } else { point };
                        SightResult { enemy: snap.id, visible, distance, peripheral, snap, point }
                    })
                    .collect()
            })
            .collect()
    }
}

/// True when no human and no enemy of `team` could see any of `points`
/// (eye to the point plus 1 m, within vision range): where a stuck bot may
/// be moved without anyone noticing. Ground truth, booleans out only.
pub fn hidden_from_witnesses(view: &MatchView<'_>, team: TeamId, points: &[Vec3]) -> bool {
    let sensors = view.sensors();
    let world = view.world();
    sensors.soldiers().iter().filter(|s| s.is_alive() && (s.team != team || !s.is_bot())).all(|s| {
        let eye = s.eye();
        points.iter().all(|p| {
            let q = *p + Vec3::Y;
            eye.distance(q) > VISION_RANGE || !world.clear_line(eye, q)
        })
    })
}

impl Perception {
    /// Empty percepts with their own random stream (hearing errors).
    pub fn new(rng: SimRng) -> Perception {
        Perception {
            contacts: Vec::new(),
            awareness: Vec::new(),
            suppression: 0.0,
            suppression_scale: 1.0,
            under_fire_at: None,
            damaged_at: None,
            hits: 0,
            heard: None,
            spotted: Vec::new(),
            sightings: Vec::new(),
            last_sight: None,
            rng,
            called: Vec::new(),
            alert: None,
            eye: Vec3::ZERO,
            threat: 0.0,
            level: Level::Calm,
            personal_at: None,
            in_cover: false,
            near_misses: Vec::new(),
            recent_misses: Vec::new(),
            impacts_near: 0,
            hit_dir: None,
            shot_from: None,
            cues: Vec::new(),
            pending: Vec::new(),
            calls: Vec::new(),
            bursts: Vec::new(),
            recent_shots: Vec::new(),
            ordnance: ordnance::OrdnanceSense::default(),
        }
    }

    /// Forgets everything (on death).
    pub fn clear(&mut self) {
        let rng = self.rng;
        *self = Perception::new(rng);
    }

    /// Senses for bot `me` this tick, checking sight itself when due.
    pub fn update(&mut self, me: SoldierId, view: &MatchView<'_>, profile: &BotProfile) {
        let sight = if sight_due(view, me) { Viewer::of(me, view, profile).map(|v| look(view, &v)) } else { None };
        self.update_with(me, view, profile, sight.as_deref());
    }

    /// Senses for bot `me` this tick with sight results computed elsewhere
    /// (`None` when this is not a sight tick).
    pub fn update_with(
        &mut self,
        me: SoldierId,
        view: &MatchView<'_>,
        profile: &BotProfile,
        sight: Option<&[SightResult]>,
    ) {
        let now = view.time();
        let dt = view.dt();
        self.spotted.clear();
        self.sightings.clear();
        self.hits = 0;
        self.near_misses.clear();
        self.impacts_near = 0;
        self.cues.clear();
        let Some(team) = view.roster().nth(me.index()).map(|r| r.team) else { return };
        let tv = view.team(team);
        let Some(meself) = tv.get(me).filter(|s| s.is_alive()) else { return };
        let eye = meself.eye();
        self.eye = eye;

        // The kill feed: dead enemies are forgotten, every tick, so a callout
        // still on its way when the enemy died brings nothing back.
        let alive = alive_now(view);
        let lives = |id: SoldierId| alive.get(id.index()).copied().unwrap_or(false);
        self.contacts.retain(|c| c.soldier.is_none_or(lives));
        self.awareness.retain(|(s, _)| lives(*s));

        let recovery = if self.in_cover { 1.0 } else { 0.5 };
        self.suppression = (self.suppression - recovery * dt).max(0.0);
        self.threat *= profile.threat_keep.clamp(0.0, 1.0).powf(dt);
        self.recent_shots.retain(|(_, t)| now - t <= SHOT_MATCH_SECONDS);
        self.recent_misses.retain(|t| now - t <= 1.0);
        self.track(view, profile);
        if let Some(results) = sight {
            self.sight(results, now, profile);
        }
        self.hear(me, team, eye, view, profile);
        self.feel(me, team, eye, view, profile);
        self.friends(me, team, eye, meself.view_dir(), view, profile);
        let (due, wait): (Vec<_>, Vec<_>) = self.pending.drain(..).partition(|(t, _)| *t <= now);
        self.pending = wait;
        self.cues.extend(due.into_iter().map(|(_, c)| c));
        self.forget(now, profile);
        self.update_level(now, profile);
        ordnance::sense(self, me, view, profile);
    }

    /// Threat from a stimulus (less in cover).
    fn add_threat(&mut self, x: f32) {
        let gain = if self.in_cover { COVER_GAIN } else { 1.0 };
        self.threat = (self.threat + x * gain).min(1.0);
    }

    /// The level from threat, with hysteresis; danger needs a personal
    /// stimulus to start and a fairly recent one to last.
    fn update_level(&mut self, now: f32, p: &BotProfile) {
        let personal = self.personal_at.is_some_and(|t| now - t <= PERSONAL_SECONDS);
        let lately = self.personal_at.is_some_and(|t| now - t <= 2.0 * PERSONAL_SECONDS);
        let t = self.threat;
        let danger = t >= p.danger_at[0] && personal;
        self.level = match self.level {
            _ if danger => Level::Danger,
            Level::Danger if t >= p.danger_at[1] && lately => Level::Danger,
            Level::Calm if t < p.alert_at[0] => Level::Calm,
            _ if t >= p.alert_at[1] => Level::Alert,
            _ => Level::Calm,
        };
    }

    /// How far away the shooter of a hit or near miss from direction `dir`
    /// (unit, horizontal, from the eye) probably is: a gunshot heard in the
    /// last second from about that direction, else 30 m.
    fn shot_range(&self, eye: Vec3, dir: Vec3) -> f32 {
        self.recent_shots
            .iter()
            .rev()
            .find(|(p, _)| angle_between(dir, flat(*p - eye)) <= SHOT_MATCH_ANGLE)
            .map_or(DEFAULT_SHOT_RANGE, |(p, _)| flat(*p - eye).length().max(3.0))
    }

    /// A team mate's callout reached this bot: threat when the caller is
    /// near, the estimate as a contact, and a cue for the brain.
    #[allow(clippy::too_many_arguments)]
    pub fn hear_callout(
        &mut self,
        kind: CalloutKind,
        caller: SoldierId,
        caller_pos: Vec3,
        estimate: Option<Vec3>,
        now: f32,
        p: &BotProfile,
    ) {
        if caller_pos.distance(self.eye) <= CALLOUT_NEAR {
            self.add_threat(p.threat_callout);
        }
        if let Some(e) = estimate {
            self.note_unknown(e, now, Source::Told, 0.5, 10.0);
            self.alert = Some((flat(e - self.eye).normalize_or(Vec3::Z), now));
        }
        let cue = Cue {
            source: CueSource::Callout,
            estimate,
            about: caller,
            at: caller_pos,
            killed: kind == CalloutKind::ManDown,
        };
        self.pending.push((now, cue));
    }

    /// Visible contacts follow the lagged snapshot every tick.
    fn track(&mut self, view: &MatchView<'_>, profile: &BotProfile) {
        if !self.contacts.iter().any(|c| c.visible_now) {
            return;
        }
        let sensors = view.sensors();
        let lag = lag_ticks(view, profile);
        let Some(snap) = sensors.history().ago(lag) else { return };
        let t = snap.tick as f32 * view.dt();
        let alpha = 1.0 - (-view.dt() / 0.15f32).exp();
        for c in self.contacts.iter_mut().filter(|c| c.visible_now) {
            let Some(s) = c.soldier.and_then(|id| snap.soldiers.get(id.index())).filter(|s| s.alive || s.downed) else {
                continue;
            };
            let dtp = t - c.last;
            if dtp > 1e-4 {
                let v = (s.chest - c.pos) / dtp;
                c.vel += (v - c.vel) * alpha;
            }
            let shift = s.chest - c.pos;
            c.pos = s.chest;
            c.head = s.head;
            c.aim_point += shift;
            c.crouched = s.crouched;
            c.downed = s.downed;
            c.last = t.max(c.last);
        }
    }

    /// One sight update: awareness, spotting, contacts.
    fn sight(&mut self, results: &[SightResult], now: f32, profile: &BotProfile) {
        let step = self.last_sight.map_or(1.0 / SIGHT_HZ, |t| (now - t).clamp(0.0, 0.25));
        self.last_sight = Some(now);
        for c in &mut self.contacts {
            c.visible_now = false;
        }
        let mut seen_ids = Vec::new();
        for r in results.iter().filter(|r| r.visible > 0.0) {
            seen_ids.push(r.enemy);
            let s = &r.snap;
            let speed = flat(s.velocity).length();
            let f_motion = if s.firing {
                0.25
            } else if s.sprinting {
                0.5
            } else if speed > 2.0 {
                0.7
            } else {
                1.0
            };
            let f_periph = if r.peripheral { 1.0 / 0.35 } else { 1.0 };
            let f_stance = if s.crouched { 1.3 } else { 1.0 };
            let mut t_notice =
                profile.notice_time * (1.0 + r.distance / 35.0) * f_periph * f_stance * f_motion / r.visible.max(1e-3);
            // Close and in plain view: noticed quickly wherever in the cone.
            if r.distance < CLOSE_RANGE && r.visible >= 0.5 {
                t_notice = t_notice.min(profile.notice_time * (1.0 + r.distance / CLOSE_RANGE));
            }
            // S3: a glinting sniper is noticed faster (perception/ordnance.rs).
            t_notice /= ordnance::awareness_scale(s).max(1e-3);
            // A remembered enemy showing up where it was expected, or where
            // the last shots came from, is noticed sooner.
            let expected = self
                .contacts
                .iter()
                .find(|c| c.soldier == Some(r.enemy))
                .is_some_and(|c| c.predicted(now).distance(s.chest) < 6.0);
            let alerted = self.alert.is_some_and(|(dir, t)| {
                now - t <= ALERT_SECONDS && angle_between(dir, s.chest - self.eye) < ALERT_ANGLE
            });
            if expected || alerted {
                t_notice *= 0.3;
            }
            let a = match self.awareness.iter_mut().find(|(id, _)| *id == r.enemy) {
                Some((_, a)) => a,
                None => {
                    self.awareness.push((r.enemy, 0.0));
                    &mut self.awareness.last_mut().unwrap().1
                }
            };
            let was = *a;
            *a = (*a + step / t_notice.max(1e-3)).min(1.0);
            if *a < 1.0 {
                continue;
            }
            let t_seen = now - profile.perception_lag;
            let fresh = Contact {
                soldier: Some(r.enemy),
                pos: s.chest,
                vel: s.velocity,
                last: t_seen.max(0.0),
                source: Source::Seen,
                confidence: 1.0,
                visible_now: true,
                head: s.head,
                aim_point: r.point,
                visible: r.visible,
                crouched: s.crouched,
                downed: s.downed,
            };
            let known = self.contacts.iter_mut().find(|c| c.soldier == Some(r.enemy));
            let newly = match known {
                Some(c) => {
                    let was_seen = c.source == Source::Seen && now - c.last < 1.0;
                    let vel = if c.source == Source::Seen { c.vel } else { fresh.vel };
                    *c = Contact { vel, ..fresh };
                    !was_seen || was < 1.0
                }
                None => {
                    self.insert(fresh);
                    true
                }
            };
            if newly {
                self.spotted.push((r.enemy, r.distance));
            }
            let call = self.called.iter_mut().find(|(id, _)| *id == r.enemy);
            match call {
                Some((_, t)) if now - *t < 1.0 => {}
                Some((_, t)) => {
                    *t = now;
                    self.sightings.push(fresh);
                }
                None => {
                    self.called.push((r.enemy, now));
                    self.sightings.push(fresh);
                }
            }
        }
        // Awareness of enemies not visible fades.
        for (id, a) in &mut self.awareness {
            if !seen_ids.contains(id) {
                *a = (*a - AWARENESS_DECAY * step).max(0.0);
            }
        }
        let contacts = &self.contacts;
        self.awareness.retain(|(id, a)| *a > 0.0 || contacts.iter().any(|c| c.soldier == Some(*id)));
    }

    /// Gunshots, footsteps and landings of enemies.
    fn hear(&mut self, me: SoldierId, team: TeamId, eye: Vec3, view: &MatchView<'_>, p: &BotProfile) {
        let now = view.time();
        let sensors = view.sensors();
        let soldiers = sensors.soldiers();
        for e in sensors.noises() {
            let MatchEvent::Noise { source, pos, radius, kind } = *e else { continue };
            if source == me || soldiers.get(source.index()).is_none_or(|s| s.team == team) {
                continue;
            }
            let d = eye.distance(pos);
            let known = || self.contacts.iter().any(|c| c.age(now) < 1.0 && c.predicted(now).distance(pos) < 10.0);
            // Skip the ray for far gunshots when that spot is already followed.
            let heard = hears(kind, d, radius, || !known() && view.world().clear_line(eye, pos));
            if !heard {
                continue;
            }
            let sigma = 0.15 * d + 2.0;
            let err = Vec3::new(self.rng.normal(), 0.0, self.rng.normal()) * sigma;
            let guess = pos + err;
            self.heard = Some((guess, now));
            self.note_unknown(guess, now, Source::Heard, 0.5, (2.0 * sigma).max(3.0));
            if kind == NoiseKind::Gunshot {
                self.recent_shots.push((guess, now));
                // Threat once per burst; hearing alone never passes the cap.
                let fresh = match self.bursts.iter_mut().find(|(s, _)| *s == source) {
                    Some((_, t)) if now - *t < BURST_SECONDS => false,
                    Some((_, t)) => {
                        *t = now;
                        true
                    }
                    None => {
                        self.bursts.push((source, now));
                        true
                    }
                };
                if fresh && d <= ALERT_RANGE && self.threat < p.threat_heard_cap {
                    self.add_threat(p.threat_heard / (d + 5.0));
                    self.threat = self.threat.min(p.threat_heard_cap);
                }
            }
        }
        self.bursts.retain(|(_, t)| now - t < 4.0 * BURST_SECONDS);
    }

    /// Near misses and damage taken. A near miss's direction is the bolt's
    /// own line (+-12 degrees), a hit's the damage direction (+-15), each
    /// with its slope (+-3 degrees: a shot from a roof comes from above);
    /// the distance is a gunshot heard from about there, else 30 m. Enemy
    /// bolts striking the world next to the bot are counted (fire landing
    /// on its cover).
    fn feel(&mut self, me: SoldierId, team: TeamId, eye: Vec3, view: &MatchView<'_>, p: &BotProfile) {
        let now = view.time();
        let tv = view.team(team);
        let chest = eye - Vec3::Y * 0.55;
        let soldiers = view.sensors().soldiers();
        self.impacts_near = view
            .sensors()
            .events()
            .iter()
            .filter(|e| match **e {
                MatchEvent::Impact { shooter, point, on_target, .. } => {
                    !on_target
                        && point.distance(chest) <= IMPACT_NEAR
                        && soldiers.get(shooter.index()).is_some_and(|s| s.team != team)
                }
                _ => false,
            })
            .count() as u32;
        for e in tv.events_of(me) {
            match *e {
                MatchEvent::NearMiss { dir: bolt, .. } => {
                    self.suppression = (self.suppression + 0.25 * p.suppress_gain * self.suppression_scale).min(3.0);
                    self.under_fire_at = Some(now);
                    self.personal_at = Some(now);
                    self.add_threat(p.threat_near_miss);
                    self.recent_misses.push(now);
                    let back = flat(-bolt).normalize_or(Vec3::Z);
                    let dir = rotate_y(back, self.rng.range(-12.0, 12.0));
                    let d = self.shot_range(eye, dir);
                    self.alert = Some((dir, now));
                    let rise = self.slope(-bolt, d);
                    let guess = eye + dir * d + Vec3::Y * rise;
                    self.note_unknown(guess, now, Source::Hit, 0.4, (0.35 * d).max(4.0));
                    self.shot_from = Some((guess, now));
                    let unseen = !self.visible().any(|c| angle_between(dir, flat(c.pos - eye)) < 30.0);
                    self.near_misses.push((dir, unseen));
                }
                MatchEvent::Damaged { from, .. } => {
                    self.under_fire_at = Some(now);
                    self.damaged_at = Some(now);
                    self.personal_at = Some(now);
                    self.hits += 1;
                    self.add_threat(p.threat_hit);
                    let to = flat(from - eye);
                    let dir = rotate_y(to.normalize_or(Vec3::Z), self.rng.range(-15.0, 15.0));
                    let d = self.shot_range(eye, dir);
                    self.alert = Some((dir, now));
                    self.hit_dir = Some((dir, now));
                    let rise = self.slope(from - eye, d);
                    let guess = eye + dir * d + Vec3::Y * rise;
                    self.note_unknown(guess, now, Source::Hit, 0.4, 12.0);
                    self.shot_from = Some((guess, now));
                    self.calls.push((CalloutKind::TakingFire, Some(guess)));
                }
                _ => {}
            }
        }
    }

    /// How much higher than the eye a shooter `d` metres away along `back`
    /// (pointing at it) seems: the line's slope, +-3 degrees, at most 12 m.
    fn slope(&mut self, back: Vec3, d: f32) -> f32 {
        let run = flat(back).length().max(1e-3);
        let pitch = back.y.atan2(run) + self.rng.range(-3.0f32, 3.0).to_radians();
        (d * pitch.clamp(-1.2, 1.2).tan()).clamp(-12.0, 12.0)
    }

    /// The gunshot heard most recently within `secs` (where it seemed to
    /// be), if any: a bot's own estimate of where the shooting is.
    pub fn last_shot_heard(&self, now: f32, secs: f32) -> Option<Vec3> {
        self.recent_shots.iter().rev().find(|(_, t)| now - t <= secs).map(|(q, _)| *q)
    }

    /// Near misses in the last second.
    pub fn near_misses_lately(&self) -> usize {
        self.recent_misses.len()
    }

    /// Friends hit or killed last tick that this bot saw (in its 80 degree
    /// cone, a clear line, within 80 m) or that were within 15 m: threat
    /// now, a cue after the bot's alert delay. A hit it saw gives the bolt's
    /// line at the friend (+-20 degrees, distance unknown: 30 m along it);
    /// one it only heard, the gunshot it heard last; else only where.
    #[allow(clippy::too_many_arguments)]
    fn friends(
        &mut self,
        me: SoldierId,
        team: TeamId,
        eye: Vec3,
        view_dir: Vec3,
        view: &MatchView<'_>,
        p: &BotProfile,
    ) {
        let now = view.time();
        let tv = view.team(team);
        for e in tv.ally_events() {
            if e.victim == me {
                continue;
            }
            let d = eye.distance(e.pos);
            let near = d <= ALLY_NEAR;
            let seen = d <= ALLY_SEEN
                && angle_between(view_dir, e.pos - eye) <= PERIPHERAL_HALF_ANGLE
                && view.world().clear_line(eye, e.pos);
            if !near && !seen {
                continue;
            }
            let killed = e.kind == AllyEventKind::Killed;
            if d <= ALERT_RANGE {
                self.add_threat(if killed { p.threat_ally_killed } else { p.threat_ally_hit });
            }
            if near {
                self.personal_at = Some(now);
            }
            // The bolt's line at a friend in sight (only perception reads it).
            let line = if seen {
                view.sensors().events().iter().find_map(|x| match *x {
                    MatchEvent::Damaged { target, from, .. } if target == e.victim => Some(from),
                    _ => None,
                })
            } else {
                None
            };
            let (estimate, source) = match line {
                Some(from) => {
                    let dir = rotate_y(flat(from - e.pos).normalize_or(Vec3::Z), self.rng.range(-20.0, 20.0));
                    (Some(e.pos + dir * DEFAULT_SHOT_RANGE), CueSource::SeenAllyHit)
                }
                None => (self.recent_shots.last().map(|(q, _)| *q), CueSource::AllyNear),
            };
            if let Some(q) = estimate {
                self.note_unknown(q, now, Source::Told, 0.3, 10.0);
                self.alert = Some((flat(q - eye).normalize_or(Vec3::Z), now));
            }
            if killed {
                self.calls.push((CalloutKind::ManDown, estimate));
            }
            let delay = self.rng.range(p.alert_reaction[0], p.alert_reaction[1].max(p.alert_reaction[0]));
            let cue = Cue { source, estimate, about: e.victim, at: e.pos, killed };
            self.pending.push((now + delay, cue));
        }
    }

    /// A noise or hit from somewhere: refreshes a nearby contact or adds
    /// one without identity.
    fn note_unknown(&mut self, guess: Vec3, now: f32, source: Source, confidence: f32, merge: f32) {
        if let Some(c) = self
            .contacts
            .iter_mut()
            .filter(|c| c.predicted(now).distance(guess) < merge)
            .min_by(|a, b| a.predicted(now).distance(guess).total_cmp(&b.predicted(now).distance(guess)))
        {
            if c.visible_now {
                return;
            }
            if c.source == Source::Seen && now - c.last < 0.5 {
                return;
            }
            c.pos = c.predicted(now).lerp(guess, 0.5);
            c.aim_point = c.pos;
            c.head = c.pos + Vec3::Y * 0.4;
            c.last = now;
            c.confidence = c.confidence.max(confidence);
            if c.source != Source::Seen {
                c.source = source;
            }
            return;
        }
        self.insert(Contact {
            soldier: None,
            pos: guess,
            vel: Vec3::ZERO,
            last: now,
            source,
            confidence,
            visible_now: false,
            head: guess + Vec3::Y * 0.4,
            aim_point: guess,
            visible: 0.0,
            crouched: false,
            downed: false,
        });
    }

    /// A squad mate's callout: newer knowledge replaces older.
    pub fn tell(&mut self, c: Contact) {
        let told = Contact { source: Source::Told, visible_now: false, confidence: 0.7, ..c };
        match self.contacts.iter_mut().find(|k| k.soldier.is_some() && k.soldier == c.soldier) {
            Some(k) if k.last >= c.last || k.visible_now => {}
            Some(k) => *k = told,
            None => self.insert(told),
        }
    }

    fn insert(&mut self, c: Contact) {
        if self.contacts.len() >= MAX_CONTACTS {
            // Drop the stalest, keeping visible ones.
            if let Some(i) = (0..self.contacts.len()).filter(|&i| !self.contacts[i].visible_now).min_by(|&a, &b| {
                let (x, y) = (&self.contacts[a], &self.contacts[b]);
                (x.last + 5.0 * x.confidence).total_cmp(&(y.last + 5.0 * y.confidence))
            }) {
                self.contacts.remove(i);
            } else {
                return;
            }
        }
        self.contacts.push(c);
    }

    fn forget(&mut self, now: f32, profile: &BotProfile) {
        self.contacts.retain(|c| {
            let span = match c.source {
                // A told direction without a name is as vague as a sound.
                Source::Told if c.soldier.is_none() => profile.memory_heard,
                Source::Seen | Source::Told => profile.memory_seen,
                Source::Heard | Source::Hit => profile.memory_heard,
            };
            c.visible_now || now - c.last <= span
        });
    }

    /// The eye at the last update.
    pub fn eye(&self) -> Vec3 {
        self.eye
    }

    /// The contact for soldier `id`.
    pub fn contact(&self, id: SoldierId) -> Option<&Contact> {
        self.contacts.iter().find(|c| c.soldier == Some(id))
    }

    /// Awareness of soldier `id`, 0..1.
    pub fn awareness_of(&self, id: SoldierId) -> f32 {
        self.awareness.iter().find(|(s, _)| *s == id).map_or(0.0, |(_, a)| *a)
    }

    /// Contacts seen right now.
    pub fn visible(&self) -> impl Iterator<Item = &Contact> {
        self.contacts.iter().filter(|c| c.visible_now && c.source == Source::Seen)
    }

    /// True when shot at or hit within `secs`.
    pub fn under_fire(&self, now: f32, secs: f32) -> bool {
        self.under_fire_at.is_some_and(|t| now - t <= secs)
    }

    /// Where the last hit or near miss seemed to come from, when that was
    /// at most `secs` ago.
    pub fn shot_from(&self, now: f32, secs: f32) -> Option<Vec3> {
        self.shot_from.filter(|(_, t)| now - t <= secs).map(|(p, _)| p)
    }

    /// The direction (from the eye) of the last hit, near miss or cue, if recent.
    pub fn alert_dir(&self, now: f32, secs: f32) -> Option<Vec3> {
        self.alert.filter(|(_, t)| now - t <= secs).map(|(d, _)| d)
    }
}

/// Whether a noise of `kind` made `d` metres away is heard: gunshots
/// within 50 m always and up to 100 m with a clear line (`clear`, only
/// asked then), landings within 15 m, footsteps within the radius the
/// simulation gave them (18 m running, 28 m sprinting, 6 m walking, none
/// crouched).
pub fn hears(kind: NoiseKind, d: f32, radius: f32, clear: impl FnOnce() -> bool) -> bool {
    match kind {
        NoiseKind::Gunshot => d <= GUNSHOT_RANGE * 0.5 || (d <= GUNSHOT_RANGE && clear()),
        NoiseKind::Land => d <= LANDING_RANGE,
        NoiseKind::Footstep => d <= radius,
        // S3: explosions, shouts and grenade bounces carry their own radius.
        NoiseKind::Explosion | NoiseKind::Voice | NoiseKind::Bounce => d <= radius,
    }
}

/// Turns a horizontal direction by `deg` about +Y.
fn rotate_y(v: Vec3, deg: f32) -> Vec3 {
    let (s, c) = deg.to_radians().sin_cos();
    Vec3::new(v.x * c + v.z * s, v.y, -v.x * s + v.z * c)
}

#[cfg(test)]
mod tests;
