//! [`Match`]: one Conquest match as a pure fixed-step world. The headless
//! lab and the Bevy app step the same `Match`, so a lab result is game
//! behaviour and a seed replays the same in both.
//!
//! The order of one [`Match::step`]:
//!
//! 1. Snapshot every soldier into the history.
//! 2. Bots think: `Agents::think` fills their inputs from the previous
//!    tick's state and events.
//! 3. Waiting soldiers whose wait is over spawn at their chosen post, at a
//!    free spawn point no enemy can see if there is one.
//! 4. Movement, parallel per soldier: bots' `look` through `Aim::look`,
//!    sprint cancelled by fire, ADS and reloads, `MoveState::step`. Then
//!    soft separation between soldiers (a spatial hash; pushes through
//!    collide-and-slide, so never into walls). Footsteps and landings
//!    become `Noise` events.
//! 5. Animation and hitboxes, parallel per soldier: the class rig's
//!    `Animator` and `HitboxRig::pose` (every `anim_every` ticks,
//!    staggered by id; shifted with the feet in between), mannequin
//!    capsules without a rig. Posed before the shots so bolts hit the pose
//!    of this tick, the one the app draws. (The design lists this last;
//!    the order only moves the pose one tick earlier.)
//! 6. Weapons in id order: `WeaponState::tick`; each shot leaves the eye
//!    along the view turned by its cone offset, the kick goes into the
//!    aim, a `Shot` and a gunshot `Noise`.
//! 7. Bolts, parallel per bolt: swept against the world and the hitboxes
//!    of every soldier not on the shooter's team (friendly fire off),
//!    sphere broadphase first; merged in bolt-id order into `Damaged`,
//!    `Impact` and `NearMiss` events.
//! 8. Deaths (`Killed`, a ticket each), kill zones, regeneration, `Dead`
//!    to `Waiting` after the death clip.
//! 9. Conquest: presence in capture regions, capture, bleed, the defeat
//!    timer, the outcome.
//! 10. `Agents::drain_notes`; `Stuck` notes become events.
//!
//! Determinism: every random draw comes from a per-soldier stream
//! ([`crate::rng::SimRng::stream`]), parallel phases write only their own
//! slot and merge in id order, nothing iterates a hash map. The result is
//! the same for any [`MatchConfig::threads`].

use std::f32::consts::PI;
use std::sync::Arc;
use std::time::Instant;

use battle_scene::{BattleScene, RegionKind, Volume};
use glam::{EulerRot, Quat, Vec2, Vec3};
use rayon::prelude::*;
use soldier::{Animator, AnimatorConfig, SoldierMotion, Xform};

use crate::agents::{AgentNote, Agents};
use crate::ballistics::{Bolt, BoltStep};
use crate::classes::{ClassSpec, damage_taken};
use crate::collide::{Body, CollisionWorld};
use crate::conquest::{ConquestState, PostPresence};
use crate::events::{MatchEvent, NoiseKind, Outcome, noise};
use crate::history::{History, Snapshot, SoldierSnap};
use crate::hitbox::{Hitbox, Zone, mannequin};
use crate::ids::{BoltId, PostId, SoldierId, TeamId, Tick};
use crate::movement::{MoveEvents, MoveInput, MoveState};
use crate::rng::{SimRng, tag};
use crate::setup::{HitboxMode, MatchConfig, MatchSetup};
use crate::soldier::{Control, Life, Score, Soldier, SoldierInput};
use crate::tuning::SimTuning;
use crate::view::MatchView;
use crate::weapon::{Aim, WeaponInput, WeaponState};
use crate::world::SceneWorld;

/// Seconds of soldier history kept for perception lag.
pub const HISTORY_SECONDS: f32 = 0.5;

/// Seconds a shot counts as "firing" in snapshots (muzzle flash).
const FIRING_SECONDS: f32 = 0.25;

/// Seconds a dead soldier lies in its death clip before it waits to spawn.
pub const DEATH_CLIP_SECONDS: f32 = 1.5;

/// A bolt passing this close to a head (metres) without hitting is a near miss.
pub const NEAR_MISS_RADIUS: f32 = 2.5;

/// Spawn points seen by an enemy within this distance are avoided, metres.
pub const SPAWN_SIGHT_RANGE: f32 = 150.0;

/// Seconds after a shot the third-person rig keeps the rifle raised.
const AIMING_HOLD: f32 = 0.6;

/// A bolt in flight.
#[derive(Clone, Debug, PartialEq)]
pub struct BoltFlight {
    pub id: BoltId,
    pub shooter: SoldierId,
    pub team: TeamId,
    pub bolt: Bolt,
    pub born: Tick,
}

/// Why a spawn request was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SpawnError {
    #[error("no such soldier")]
    NoSoldier,
    #[error("the soldier is alive")]
    Alive,
    #[error("no such post")]
    NoPost,
    #[error("the team does not own that post, or enemies are inside it")]
    NotOwned,
}

/// One soldier's input when it changed (with [`MatchConfig::record_inputs`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputRecord {
    pub tick: Tick,
    pub soldier: SoldierId,
    pub input: SoldierInput,
}

/// Places that kill: death regions and the void under the map.
#[derive(Clone, Debug, Default)]
pub struct KillZones {
    pub volumes: Vec<Volume>,
    /// Feet below this height die.
    pub floor: f32,
}

impl KillZones {
    /// The scene's death regions and 20 m under its bounds.
    pub fn from_scene(scene: &BattleScene) -> KillZones {
        let volumes = scene.regions.iter().filter(|r| r.kind == RegionKind::Death).map(|r| r.volume.clone()).collect();
        let floor = if scene.bounds.is_empty() { -100.0 } else { scene.bounds.min[1] - 20.0 };
        KillZones { volumes, floor }
    }

    /// True when feet at `p` are in a kill zone.
    pub fn kills(&self, p: Vec3) -> bool {
        p.y < self.floor || self.volumes.iter().any(|v| v.contains(p.to_array()))
    }
}

/// Per-soldier state only the simulation needs.
#[derive(Clone, Debug, Default)]
struct SoldierExtra {
    /// Shots since the last animator update.
    anim_shots: u32,
    /// Direction of the last bolt that hit, since the last animator update.
    anim_hit: Option<Vec3>,
    /// Feet and heading the hitboxes were posed at.
    pose_feet: Vec3,
    pose_heading: f32,
    /// A spawn post asked for while still dead.
    spawn_request: Option<PostId>,
}

/// Per-bolt state only the simulation needs.
#[derive(Clone, Debug, Default)]
struct BoltExtra {
    /// The first step's length: the shot's age inside the tick it left.
    first_step: Option<f32>,
    /// Soldiers this bolt already passed near (reported).
    near: Vec<SoldierId>,
    /// Soldiers it is passing near, not yet at its closest to their head:
    /// the closest point and distance so far.
    nearing: Vec<(SoldierId, Vec3, f32)>,
}

/// A soldier as a bolt target this tick.
#[derive(Clone, Copy, Debug)]
struct Target {
    id: SoldierId,
    team: TeamId,
    centre: Vec3,
    radius: f32,
    head: Vec3,
}

/// What one bolt did this tick.
struct BoltResult {
    step: BoltStep<SoldierId>,
    near: Vec<(SoldierId, Vec3, f32)>,
}

/// A death to apply.
struct Death {
    victim: SoldierId,
    killer: Option<SoldierId>,
    zone: Option<Zone>,
    distance: f32,
}

/// One match.
pub struct Match {
    scene: Arc<BattleScene>,
    world: Arc<SceneWorld>,
    tuning: SimTuning,
    setup: MatchSetup,
    config: MatchConfig,
    /// One class per name of [`MatchSetup::class_names`] (`Soldier::class`
    /// indexes it): team 1's, then team 2's.
    classes: Vec<ClassSpec>,
    soldiers: Vec<Soldier>,
    extra: Vec<SoldierExtra>,
    inputs: Vec<SoldierInput>,
    bolts: Vec<BoltFlight>,
    bolt_extra: Vec<BoltExtra>,
    next_bolt: u32,
    conquest: ConquestState,
    history: History,
    /// This tick's events.
    events: Vec<MatchEvent>,
    /// The previous tick's events (what the bots see).
    prev_events: Vec<MatchEvent>,
    notes: Vec<AgentNote>,
    tick: Tick,
    /// Next spawn point to try, per post.
    spawn_cursor: Vec<usize>,
    kill_zones: KillZones,
    pool: Option<Arc<rayon::ThreadPool>>,
    input_log: Vec<InputRecord>,
    last_logged: Vec<Option<SoldierInput>>,
    times: PhaseTimes,
}

/// Wall-clock milliseconds of one tick's phases (diagnostics only).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PhaseTimes {
    /// `Agents::think`.
    pub think: f64,
    /// Spawn choices and spawning.
    pub spawn: f64,
    pub movement: f64,
    /// Separation and footsteps.
    pub separation: f64,
    /// Animation and hitboxes.
    pub pose: f64,
    pub weapons: f64,
    pub bolts: f64,
    /// Deaths, life, Conquest, notes.
    pub rules: f64,
}

impl Match {
    /// A match on `scene` with every soldier waiting to spawn: bots in
    /// waves over the first seconds, the human at once (once it picks a
    /// post with [`Match::request_spawn`]). The match plays the classes of
    /// [`MatchSetup::class_names`]: each takes the passed spec of that
    /// class name (with its rig), else one made from `tuning` and the
    /// scene's unit stats. The callers that pass one spec per team keep
    /// working (a GCW setup's names are its two team classes).
    pub fn new(
        scene: Arc<BattleScene>,
        world: Arc<SceneWorld>,
        tuning: SimTuning,
        setup: MatchSetup,
        config: MatchConfig,
        classes: Vec<ClassSpec>,
    ) -> Match {
        let classes = match_classes(&setup, &tuning, &scene, classes);
        let dt = config.dt();
        let total: usize = setup.teams.iter().map(|t| usize::from(t.units)).sum();
        let mut soldiers: Vec<Soldier> = Vec::with_capacity(total);
        let centre = Vec3::from(scene.play_area.center());
        for team in &setup.teams {
            for n in 0..usize::from(team.units) {
                let id = SoldierId(soldiers.len() as u16);
                let class_index = setup.class_index(team.team, n);
                let class = &classes[class_index];
                let human = setup.human == Some(team.team) && n == 0;
                let name = soldier_name(&setup, class, team, n, id, &soldiers);
                // Bots spawn in waves spread over the first seconds.
                let wave = if human {
                    0.0
                } else {
                    tuning.conquest.start_wave_seconds * n as f32 / f32::from(team.units).max(1.0)
                };
                let mut weapon_rng = SimRng::stream(setup.seed, tag::WEAPON, u64::from(id.0));
                soldiers.push(Soldier {
                    id,
                    team: team.team,
                    class: class_index,
                    name,
                    control: if human { Control::Human } else { Control::Bot },
                    life: Life::Waiting { ready_at: (wave / dt).round() as Tick, choice: None },
                    mover: MoveState::new(centre, &class.movement),
                    aim: Aim::default(),
                    gun: WeaponState::new(&class.weapon, weapon_rng.next_u64()),
                    health: class.soldier.health,
                    max_health: class.soldier.health,
                    since_damage: 0.0,
                    hitboxes: Vec::new(),
                    animator: class.rig.as_ref().map(|_| Animator::new(animator_config(class))),
                    feet_prev: centre,
                    input: SoldierInput::default(),
                    fired_at: None,
                    spawned_at: 0,
                    score: Score::default(),
                });
            }
        }
        let conquest = ConquestState::new(&scene, &setup, &tuning.conquest);
        let posts = scene.command_posts.len();
        let pool = (config.threads > 0)
            .then(|| rayon::ThreadPoolBuilder::new().num_threads(config.threads).build().ok().map(Arc::new))
            .flatten();
        let n = soldiers.len();
        Match {
            history: History::new(HISTORY_SECONDS, config.tick_hz),
            inputs: vec![SoldierInput::default(); n],
            extra: vec![SoldierExtra::default(); n],
            kill_zones: KillZones::from_scene(&scene),
            scene,
            world,
            tuning,
            setup,
            config,
            classes,
            soldiers,
            bolts: Vec::new(),
            bolt_extra: Vec::new(),
            next_bolt: 0,
            conquest,
            events: Vec::new(),
            prev_events: Vec::new(),
            notes: Vec::new(),
            tick: 0,
            spawn_cursor: vec![0; posts],
            pool,
            input_log: Vec::new(),
            last_logged: vec![None; n],
            times: PhaseTimes::default(),
        }
    }

    /// One fixed tick of [`MatchConfig::dt`] seconds. Returns this tick's
    /// events. After the outcome, nothing moves and no events come.
    pub fn step(&mut self, agents: &mut dyn Agents) -> &[MatchEvent] {
        if self.conquest.outcome.is_some() {
            self.events.clear();
            return &self.events;
        }
        let dt = self.config.dt();
        std::mem::swap(&mut self.events, &mut self.prev_events);
        self.events.clear();
        // Wall-clock cost per phase, for the lab (never used to decide anything).
        let mut times = PhaseTimes::default();
        let mut clock = Instant::now();
        let mut lap = |slot: &mut f64| {
            let now = Instant::now();
            *slot = (now - clock).as_secs_f64() * 1e3;
            clock = now;
        };

        // 1. History.
        let snap = self.snapshot();
        self.history.push(snap);

        // A human's choice of a post the team can no longer spawn at is
        // dropped (the spawn screen asks again).
        for (s, ex) in self.soldiers.iter_mut().zip(&mut self.extra) {
            if s.is_bot() {
                continue;
            }
            let team = s.team;
            let usable = |p: &PostId| self.conquest.can_spawn(team, *p);
            match &mut s.life {
                Life::Waiting { choice, .. } if choice.as_ref().is_some_and(|p| !usable(p)) => *choice = None,
                Life::Dead { .. } if ex.spawn_request.as_ref().is_some_and(|p| !usable(p)) => ex.spawn_request = None,
                _ => {}
            }
        }

        // 2. Bots think on last tick's state and events.
        for (input, s) in self.inputs.iter_mut().zip(&self.soldiers) {
            if s.is_bot() {
                *input = SoldierInput::default();
            }
        }
        let view = MatchView {
            tick: self.tick,
            dt,
            scene: &self.scene,
            world: &self.world,
            setup: &self.setup,
            classes: &self.classes,
            conquest: &self.conquest,
            soldiers: &self.soldiers,
            history: &self.history,
            events: &self.prev_events,
            bolts: &self.bolts,
        };
        agents.think(&view, &mut self.inputs);
        lap(&mut times.think);

        // 3. Spawns.
        let mut choices = Vec::new();
        for s in &self.soldiers {
            if let Life::Waiting { ready_at, choice } = s.life
                && ready_at <= self.tick
            {
                let pick = if s.is_bot() { agents.spawn_choice(&view, s.id) } else { choice };
                if let Some(post) = pick {
                    choices.push((s.id, post));
                }
            }
        }
        // A post with no free point stays full for the rest of the tick.
        let mut full = vec![false; self.scene.command_posts.len()];
        for (id, post) in choices {
            if full.get(post.index()).copied().unwrap_or(true) {
                continue;
            }
            if self.spawn(id, post) == Some(false) {
                full[post.index()] = true;
            }
        }
        if self.config.record_inputs {
            self.log_inputs();
        }
        lap(&mut times.spawn);

        // 4. Movement, separation, footsteps.
        let moves = self.movement(dt);
        lap(&mut times.movement);
        self.separation(dt);
        self.footsteps(&moves);
        lap(&mut times.separation);

        // 5. Animation and hitboxes.
        self.pose(dt);
        lap(&mut times.pose);

        // 6. Weapons.
        self.weapons(dt);
        lap(&mut times.weapons);

        // 7. Bolts.
        let mut deaths = self.fly_bolts(dt);
        lap(&mut times.bolts);

        // 8. Deaths, kill zones, regeneration, respawn waits.
        for s in self.soldiers.iter().filter(|s| s.is_alive()) {
            if self.kill_zones.kills(s.mover.feet) && !deaths.iter().any(|d| d.victim == s.id) {
                deaths.push(Death { victim: s.id, killer: None, zone: None, distance: 0.0 });
            }
        }
        for d in deaths {
            self.kill(d);
        }
        self.life(dt);

        // 9. Conquest.
        let presence = self.presence();
        let from = self.events.len();
        self.conquest.step_with(dt, &presence, &self.scene.conquest, &self.tuning.conquest, &mut self.events);
        for e in &self.events[from..] {
            if let MatchEvent::PostCaptured { by, .. } = e {
                for id in by {
                    self.soldiers[id.index()].score.captures += 1;
                }
            }
        }

        // 10. Telemetry.
        agents.drain_notes(&mut self.notes);
        for note in self.notes.drain(..) {
            match note {
                AgentNote::Stuck { soldier, stage, at } => {
                    self.events.push(MatchEvent::Stuck { soldier, stage, pos: at })
                }
                other => self.events.push(MatchEvent::Agent(other)),
            }
        }
        lap(&mut times.rules);
        self.times = times;
        self.tick += 1;
        &self.events
    }

    /// Wall-clock milliseconds the last tick spent in each phase.
    pub fn phase_times(&self) -> PhaseTimes {
        self.times
    }

    /// Phase 4a: every alive soldier's controller, in parallel.
    fn movement(&mut self, dt: f32) -> Vec<MoveEvents> {
        let classes = &self.classes;
        let world = &*self.world;
        let inputs = &self.inputs;
        let step = |i: usize, s: &mut Soldier| -> MoveEvents {
            s.feet_prev = s.mover.feet;
            if !s.is_alive() {
                return MoveEvents::default();
            }
            let input = &inputs[i];
            let class = &classes[s.class];
            if s.is_bot() {
                s.aim.look(input.look);
                if let Some(to) = input.warp {
                    let body = Body { radius: class.movement.radius, height: class.movement.stand_height };
                    if world.fits(body, to + Vec3::Y * 0.05) {
                        s.input = *input;
                        s.mover = MoveState::new(to, &class.movement);
                        s.feet_prev = to;
                        return MoveEvents::default();
                    }
                }
            }
            s.input = *input;
            // A class that may not sprint (the B2) ignores the sprint input,
            // so it never enters the sprint state (no sprint clip, no weapon
            // lockout); one that may not crouch ignores crouching.
            let sprint = class.can_sprint
                && input.sprint
                && !input.fire
                && !input.ads
                && !s.gun.holds_sprint(input.reload_pressed, &class.weapon);
            let mi = MoveInput {
                wish: input.wish.clamp_length_max(1.0),
                yaw: s.aim.view_yaw().to_radians(),
                jump_pressed: input.jump_pressed,
                jump_held: input.jump_held,
                crouch: class.can_crouch && input.crouch,
                crouch_pressed: class.can_crouch && input.crouch_pressed,
                sprint,
                walk: input.walk,
                ads: s.gun.ads,
            };
            s.mover.step(&mi, &class.movement, world, dt)
        };
        match &self.pool {
            Some(pool) => pool.install(|| self.soldiers.par_iter_mut().enumerate().map(|(i, s)| step(i, s)).collect()),
            None => self.soldiers.iter_mut().enumerate().map(|(i, s)| step(i, s)).collect(),
        }
    }

    /// Phase 4b: overlapping soldiers push apart (design 4.6). Two parts
    /// per pair, along the horizontal line between them: whatever this
    /// tick's moves closed of the gap below contact is undone (so soldiers
    /// walking into each other stop or shove, never pass through), and the
    /// overlap left eases out at `min(gain * overlap, max_speed)`. The
    /// faster mover takes the smaller share. Each soldier's total push is
    /// one collide-and-slide move; when a wall stops a soldier's push, a
    /// second pass gives its partner the whole correction.
    fn separation(&mut self, dt: f32) {
        const CELL: f32 = 1.0;
        let alive: Vec<usize> = (0..self.soldiers.len()).filter(|&i| self.soldiers[i].is_alive()).collect();
        if alive.len() < 2 {
            return;
        }
        let key = |p: Vec3| ((p.x / CELL).floor() as i64, (p.z / CELL).floor() as i64);
        let mut grid: Vec<((i64, i64), usize)> = alive.iter().map(|&i| (key(self.soldiers[i].mover.feet), i)).collect();
        grid.sort_unstable();
        // Pairs that can touch (the cells are larger than any two radii).
        let mut pairs = Vec::new();
        for &a in &alive {
            let (ka, kz) = key(self.soldiers[a].mover.feet);
            for dx in -1..=1 {
                for dz in -1..=1 {
                    let cell = (ka + dx, kz + dz);
                    let start = grid.partition_point(|(k, _)| *k < cell);
                    pairs.extend(
                        grid[start..]
                            .iter()
                            .take_while(|(k, _)| *k == cell)
                            .filter(|(_, b)| *b > a)
                            .map(|(_, b)| (a, *b)),
                    );
                }
            }
        }
        pairs.sort_unstable();
        let mut blocked = vec![false; self.soldiers.len()];
        for pass in 0..2 {
            let soft = pass == 0;
            let mut push = vec![Vec3::ZERO; self.soldiers.len()];
            let mut any = false;
            for &(a, b) in &pairs {
                let (sa, sb) = (&self.soldiers[a], &self.soldiers[b]);
                let Some((n, c, mut share_a)) =
                    separation_pair(sa, sb, &self.classes, &self.tuning.separation, dt, soft)
                else {
                    continue;
                };
                if pass == 1 {
                    match (blocked[a], blocked[b]) {
                        (true, false) => share_a = 0.0,
                        (false, true) => share_a = 1.0,
                        _ => continue,
                    }
                }
                push[a] -= n * c * share_a;
                push[b] += n * c * (1.0 - share_a);
                any = true;
            }
            if !any {
                return;
            }
            for (i, (s, p)) in self.soldiers.iter_mut().zip(&push).enumerate() {
                if *p != Vec3::ZERO {
                    let before = s.mover.feet;
                    s.mover.nudge(*p, &self.classes[s.class].movement, &*self.world);
                    let moved = Vec2::new(s.mover.feet.x - before.x, s.mover.feet.z - before.z).length();
                    blocked[i] = moved < 0.5 * Vec2::new(p.x, p.z).length();
                }
            }
            if !blocked.iter().any(|&b| b) {
                return;
            }
        }
    }

    /// Footsteps and landings as noises, in id order.
    fn footsteps(&mut self, moves: &[MoveEvents]) {
        for (s, ev) in self.soldiers.iter().zip(moves) {
            if !s.is_alive() {
                continue;
            }
            let m = &self.classes[s.class].movement;
            let (radius, kind) = if let Some(speed) = ev.landed {
                if speed < noise::LAND_MIN_SPEED {
                    continue;
                }
                (noise::LAND, NoiseKind::Land)
            } else if ev.footstep && s.mover.grounded {
                let r = if s.mover.crouched {
                    noise::CROUCH
                } else if s.mover.sprinting {
                    noise::SPRINT
                } else if s.input.walk || s.mover.speed() <= m.walk_speed + 0.2 {
                    noise::WALK
                } else {
                    noise::RUN
                };
                (r, NoiseKind::Footstep)
            } else {
                continue;
            };
            if radius > 0.0 {
                self.events.push(MatchEvent::Noise { source: s.id, pos: s.mover.feet, radius, kind });
            }
        }
    }

    /// Phase 5: animators and hitboxes, in parallel.
    fn pose(&mut self, dt: f32) {
        let classes = &self.classes;
        let rig_hitboxes = self.config.hitboxes == HitboxMode::Rig;
        let every = u64::from(self.config.anim_every.max(1));
        let tick = self.tick;
        let pose_one = |i: usize, s: &mut Soldier, ex: &mut SoldierExtra| {
            if matches!(s.life, Life::Waiting { .. }) {
                s.hitboxes.clear();
                return;
            }
            let alive = s.is_alive();
            let class = &classes[s.class];
            let heading = s.aim.view_yaw().to_radians() + PI;
            let rig = class.rig.as_deref();
            let mut posed = false;
            if let (Some(rig), Some(anim)) = (rig, s.animator.as_mut()) {
                let due = (tick + i as u64).is_multiple_of(every) || (alive && s.hitboxes.is_empty());
                if due {
                    let local = Quat::from_rotation_y(-heading);
                    let m = &s.mover;
                    let fired_recently = s.fired_at.is_some_and(|t| (tick.saturating_sub(t) as f32) * dt < AIMING_HOLD);
                    let motion = SoldierMotion {
                        velocity: (local * m.velocity).to_array(),
                        body_yaw: heading,
                        crouch: m.crouched,
                        sprint: m.sprinting,
                        airborne: !m.grounded && (m.air_time > 0.15 || m.velocity.y > 1.0),
                        aim_pitch: s.aim.view_pitch().to_radians(),
                        aim_yaw: 0.0,
                        aiming: s.input.fire || s.input.ads || s.gun.ads > 0.01 || fired_recently,
                        shots: std::mem::take(&mut ex.anim_shots),
                        reloading: s.gun.reload.is_some(),
                        hit: ex.anim_hit.take().map(|d| (local * d).to_array()),
                        dead: !alive,
                    };
                    anim.update(&rig.rig, dt * every as f32, &motion);
                    if alive && rig_hitboxes {
                        let root = Xform::new(Quat::from_rotation_y(heading).to_array(), m.feet.to_array());
                        s.hitboxes.clear();
                        s.hitboxes.extend(rig.hitboxes.pose(anim.model_pose(), &root).capsules.iter().map(|c| {
                            let zone = match c.zone {
                                soldier::Zone::Head => Zone::Head,
                                soldier::Zone::Torso => Zone::Torso,
                                soldier::Zone::Limb => Zone::Limb,
                            };
                            Hitbox::new(Vec3::from(c.a), Vec3::from(c.b), c.radius, zone)
                        }));
                        ex.pose_feet = m.feet;
                        ex.pose_heading = heading;
                    }
                    posed = true;
                }
            }
            if !alive {
                s.hitboxes.clear();
                return;
            }
            if rig.is_some() && rig_hitboxes {
                if !posed && !s.hitboxes.is_empty() {
                    // Between animator updates the capsules follow the feet.
                    let turn = Quat::from_rotation_y(heading - ex.pose_heading);
                    let (from, to) = (ex.pose_feet, s.mover.feet);
                    for h in &mut s.hitboxes {
                        h.a = to + turn * (h.a - from);
                        h.b = to + turn * (h.b - from);
                    }
                    ex.pose_feet = to;
                    ex.pose_heading = heading;
                }
            } else {
                let m = &class.movement;
                let height = if s.mover.crouched { m.crouch_height } else { m.stand_height };
                let yaw = s.aim.view_yaw().to_radians();
                s.hitboxes.clear();
                s.hitboxes.extend(mannequin(height).iter().map(|h| h.placed(s.mover.feet, yaw)));
            }
        };
        match &self.pool {
            Some(pool) => pool.install(|| {
                self.soldiers
                    .par_iter_mut()
                    .zip(self.extra.par_iter_mut())
                    .enumerate()
                    .for_each(|(i, (s, ex))| pose_one(i, s, ex))
            }),
            None => {
                for (i, (s, ex)) in self.soldiers.iter_mut().zip(self.extra.iter_mut()).enumerate() {
                    pose_one(i, s, ex);
                }
            }
        }
    }

    /// Phase 6: rifles in id order; shots become bolts.
    fn weapons(&mut self, dt: f32) {
        for i in 0..self.soldiers.len() {
            let s = &mut self.soldiers[i];
            if !s.is_alive() {
                continue;
            }
            let class = &self.classes[s.class];
            let input = s.input;
            let m = &s.mover;
            let winput = WeaponInput {
                trigger: input.fire,
                ads: input.ads,
                reload: input.reload_pressed,
                sprinting: m.sprinting,
                blocked: m.is_mantling(),
                speed_frac: m.speed() / class.movement.run_speed.max(1e-3),
                airborne: !m.grounded,
                crouched: m.crouched,
            };
            let wev = s.gun.tick(&winput, &class.weapon, dt);
            let eye = s.eye();
            for shot in &wev.shots {
                // The shot leaves where the crosshair is, then the view kicks.
                let view = Quat::from_euler(
                    EulerRot::YXZ,
                    s.aim.view_yaw().to_radians(),
                    s.aim.view_pitch().to_radians(),
                    0.0,
                );
                let cone =
                    Quat::from_euler(EulerRot::YXZ, (-shot.spread.x).to_radians(), shot.spread.y.to_radians(), 0.0);
                let dir = view * cone * Vec3::NEG_Z;
                let id = BoltId(self.next_bolt);
                self.next_bolt = self.next_bolt.wrapping_add(1);
                let bolt = Bolt::new(eye, dir, class.bolt.speed, class.bolt.max_range);
                let dir = bolt.dir;
                self.bolts.push(BoltFlight { id, shooter: s.id, team: s.team, bolt, born: self.tick });
                self.bolt_extra.push(BoltExtra { first_step: Some(shot.age), near: Vec::new(), nearing: Vec::new() });
                s.aim.kick(shot.kick);
                s.fired_at = Some(self.tick);
                s.score.shots += 1;
                self.extra[i].anim_shots += 1;
                self.events.push(MatchEvent::Shot { soldier: s.id, bolt: id, origin: eye, dir });
                self.events.push(MatchEvent::Noise {
                    source: s.id,
                    pos: eye,
                    radius: noise::GUNSHOT,
                    kind: NoiseKind::Gunshot,
                });
            }
            if wev.reload_started {
                self.events.push(MatchEvent::Reload { soldier: s.id });
            }
            if wev.dry_fire {
                self.events.push(MatchEvent::DryFire { soldier: s.id });
            }
            s.aim.recover(s.gun.since_shot, &class.weapon.recoil, dt);
        }
    }

    /// Phase 7: every bolt one step (new ones by their age), in parallel;
    /// hits merged in bolt-id order. Returns the deaths.
    fn fly_bolts(&mut self, dt: f32) -> Vec<Death> {
        if self.bolts.is_empty() {
            return Vec::new();
        }
        let targets: Vec<Target> = self
            .soldiers
            .iter()
            .filter(|s| s.is_alive() && !s.hitboxes.is_empty())
            .map(|s| {
                let n = s.hitboxes.len() as f32 * 2.0;
                let centre = s.hitboxes.iter().fold(Vec3::ZERO, |c, h| c + h.a + h.b) / n;
                let radius = s
                    .hitboxes
                    .iter()
                    .map(|h| (h.a - centre).length().max((h.b - centre).length()) + h.radius)
                    .fold(0.0, f32::max);
                Target { id: s.id, team: s.team, centre, radius, head: s.head() }
            })
            .collect();
        let soldiers = &self.soldiers;
        let world = &*self.world;
        let ff = self.config.friendly_fire;
        let fly = |b: &mut BoltFlight, ex: &mut BoltExtra| -> BoltResult {
            let step = ex.first_step.take().unwrap_or(dt);
            let start = b.bolt.pos;
            let dir = b.bolt.dir;
            let reach = b.bolt.speed * step.max(0.0);
            let hittable = |t: &&Target| t.id != b.shooter && (ff || t.team != b.team);
            let candidates = targets
                .iter()
                .filter(hittable)
                .filter(|t| segment_sphere(start, dir, reach, t.centre, t.radius))
                .map(|t| (t.id, soldiers[t.id.index()].hitboxes.as_slice()));
            let result = b.bolt.step(step, world, candidates);
            let hit = match &result {
                BoltStep::Target { target, .. } => Some(*target),
                _ => None,
            };
            let travelled = (b.bolt.pos - start).length();
            let ended = !matches!(result, BoltStep::Flying);
            let mut near = Vec::new();
            // A near miss is reported once, at the bolt's closest approach
            // to the head (not where a step happened to end), so the
            // distance is the same at any tick rate.
            for t in targets.iter().filter(hittable) {
                if Some(t.id) == hit || ex.near.contains(&t.id) {
                    continue;
                }
                let raw = (t.head - start).dot(dir);
                let point = start + dir * raw.clamp(0.0, travelled);
                let distance = point.distance(t.head);
                let slot = ex.nearing.iter().position(|n| n.0 == t.id);
                if distance < NEAR_MISS_RADIUS {
                    match slot {
                        Some(i) if ex.nearing[i].2 <= distance => {}
                        Some(i) => ex.nearing[i] = (t.id, point, distance),
                        None => ex.nearing.push((t.id, point, distance)),
                    }
                }
                // Past the closest point: report the closest seen.
                if raw <= travelled
                    && let Some(i) = ex.nearing.iter().position(|n| n.0 == t.id)
                {
                    let (id, point, distance) = ex.nearing.swap_remove(i);
                    ex.near.push(id);
                    near.push((id, point, distance));
                }
            }
            if ended {
                // The bolt stops here: whatever it was nearing, it got no closer.
                for (id, point, distance) in ex.nearing.drain(..) {
                    if Some(id) != hit && !ex.near.contains(&id) {
                        ex.near.push(id);
                        near.push((id, point, distance));
                    }
                }
            }
            BoltResult { step: result, near }
        };
        let results: Vec<BoltResult> = match &self.pool {
            Some(pool) => pool.install(|| {
                self.bolts.par_iter_mut().zip(self.bolt_extra.par_iter_mut()).map(|(b, ex)| fly(b, ex)).collect()
            }),
            None => self.bolts.iter_mut().zip(self.bolt_extra.iter_mut()).map(|(b, ex)| fly(b, ex)).collect(),
        };

        let mut deaths = Vec::new();
        let mut keep = Vec::with_capacity(results.len());
        for (i, r) in results.into_iter().enumerate() {
            let b = &self.bolts[i];
            for (soldier, point, distance) in r.near {
                let dir = b.bolt.dir;
                self.events.push(MatchEvent::NearMiss { soldier, shooter: b.shooter, point, distance, dir });
            }
            match r.step {
                BoltStep::Flying => keep.push(true),
                BoltStep::Expired => keep.push(false),
                BoltStep::World(hit) => {
                    self.events.push(MatchEvent::Impact {
                        bolt: b.id,
                        shooter: b.shooter,
                        point: hit.point,
                        normal: hit.normal,
                        on_target: false,
                    });
                    keep.push(false);
                }
                BoltStep::Target { target, zone, point, distance } => {
                    let (shooter, dir, id) = (b.shooter, b.bolt.dir, b.id);
                    let from = point - dir * distance;
                    let shooter_class = self.soldiers[shooter.index()].class;
                    let target_class = &self.classes[self.soldiers[target.index()].class];
                    let amount = damage_taken(&self.classes[shooter_class].damage, &target_class.taken, zone, distance);
                    let flinches = target_class.flinch > 0.0;
                    let enemy = self.soldiers[shooter.index()].team != self.soldiers[target.index()].team;
                    let t = &mut self.soldiers[target.index()];
                    if t.is_alive() && t.health > 0.0 {
                        let dealt = amount.min(t.health);
                        t.health -= amount;
                        t.since_damage = 0.0;
                        let killed = t.health <= 0.0;
                        // Droids (flinch 0) play no hit reaction.
                        if flinches {
                            self.extra[target.index()].anim_hit = Some(dir);
                        }
                        self.events.push(MatchEvent::Damaged { target, shooter, amount, zone, point, from, killed });
                        if enemy {
                            let sc = &mut self.soldiers[shooter.index()].score;
                            sc.hits += 1;
                            sc.headshots += u32::from(zone == Zone::Head);
                            sc.damage += dealt;
                        }
                        if killed {
                            deaths.push(Death { victim: target, killer: Some(shooter), zone: Some(zone), distance });
                        }
                    }
                    self.events.push(MatchEvent::Impact { bolt: id, shooter, point, normal: -dir, on_target: true });
                    keep.push(false);
                }
            }
        }
        let mut k = keep.iter();
        self.bolts.retain(|_| *k.next().unwrap_or(&false));
        let mut k = keep.iter();
        self.bolt_extra.retain(|_| *k.next().unwrap_or(&false));
        deaths
    }

    /// A soldier dies: the death clip starts, its class's ticket cost goes
    /// (a B1 half a ticket).
    fn kill(&mut self, d: Death) {
        let s = &mut self.soldiers[d.victim.index()];
        if !s.is_alive() {
            return;
        }
        s.life = Life::Dead { at: self.tick };
        s.health = s.health.min(0.0);
        s.hitboxes.clear();
        s.score.deaths += 1;
        let (team, halves) = (s.team, self.classes[s.class].ticket_halves);
        if let Some(k) = d.killer
            && k != d.victim
            && self.soldiers[k.index()].team != team
        {
            self.soldiers[k.index()].score.kills += 1;
        }
        self.events.push(MatchEvent::Killed { victim: d.victim, killer: d.killer, zone: d.zone, distance: d.distance });
        self.conquest.on_death_cost(team, halves, &mut self.events);
    }

    /// Regeneration and the respawn wait.
    fn life(&mut self, dt: f32) {
        let clip = (DEATH_CLIP_SECONDS / dt).round() as Tick;
        let wait = (self.tuning.conquest.respawn_wait / dt).round() as Tick;
        for (s, ex) in self.soldiers.iter_mut().zip(&mut self.extra) {
            match s.life {
                Life::Alive => {
                    let t = &self.classes[s.class].soldier;
                    s.since_damage += dt;
                    if t.regen_rate > 0.0 && s.since_damage >= t.regen_delay && s.health < s.max_health {
                        s.health = (s.health + t.regen_rate * dt).min(s.max_health);
                    }
                }
                Life::Dead { at } if self.tick >= at + clip => {
                    s.life = Life::Waiting { ready_at: at + wait, choice: ex.spawn_request.take() };
                }
                _ => {}
            }
        }
    }

    fn log_inputs(&mut self) {
        for (i, (input, s)) in self.inputs.iter().zip(&self.soldiers).enumerate() {
            if s.is_alive() && self.last_logged[i] != Some(*input) {
                self.last_logged[i] = Some(*input);
                self.input_log.push(InputRecord { tick: self.tick, soldier: s.id, input: *input });
            }
        }
    }

    /// The human's input for the next ticks (kept until replaced).
    pub fn set_input(&mut self, id: SoldierId, input: SoldierInput) {
        if let Some(slot) = self.inputs.get_mut(id.index())
            && self.soldiers[id.index()].control == Control::Human
        {
            *slot = input;
        }
    }

    /// Turns the human's view now (the app calls it every rendered frame,
    /// for the lowest mouse latency).
    pub fn look(&mut self, id: SoldierId, delta: Vec2) {
        if let Some(s) = self.soldiers.get_mut(id.index())
            && s.control == Control::Human
            && s.is_alive()
        {
            s.aim.look(delta);
        }
    }

    /// Sets the human's view jolt ([`crate::weapon::Aim::shake`]: the
    /// flinch when hit and the suppression sway), the whole offset each
    /// frame; bolts leave along the shaken view, like the crosshair.
    pub fn set_shake(&mut self, id: SoldierId, shake: Vec2) {
        if let Some(s) = self.soldiers.get_mut(id.index())
            && s.control == Control::Human
        {
            s.aim.shake = if s.is_alive() && shake.is_finite() { shake } else { Vec2::ZERO };
        }
    }

    /// Picks the post a dead or waiting soldier spawns at once its wait is
    /// over.
    pub fn request_spawn(&mut self, id: SoldierId, post: PostId) -> Result<(), SpawnError> {
        let s = self.soldiers.get(id.index()).ok_or(SpawnError::NoSoldier)?;
        if post.index() >= self.scene.command_posts.len() {
            return Err(SpawnError::NoPost);
        }
        if !self.conquest.can_spawn(s.team, post) {
            return Err(SpawnError::NotOwned);
        }
        match &mut self.soldiers[id.index()].life {
            Life::Waiting { choice, .. } => {
                *choice = Some(post);
                Ok(())
            }
            Life::Dead { .. } => {
                self.extra[id.index()].spawn_request = Some(post);
                Ok(())
            }
            Life::Alive => Err(SpawnError::Alive),
        }
    }

    /// Puts a soldier at a free spawn point of `post`: no soldier within
    /// the clear radius, the standing capsule fits, and preferably no
    /// enemy can see it (a rule of the game, the same for everyone).
    /// `Some(true)` when it spawned, `Some(false)` when no point is free,
    /// `None` when the team may not spawn there.
    fn spawn(&mut self, id: SoldierId, post: PostId) -> Option<bool> {
        let team = self.soldiers[id.index()].team;
        if !self.conquest.can_spawn(team, post) {
            return None;
        }
        let units = usize::from(self.setup.team(team).units);
        if self.soldiers.iter().filter(|s| s.team == team && s.is_alive()).count() >= units {
            return None;
        }
        let cp = self.scene.command_posts.get(post.index())?;
        let n = cp.spawns.len();
        if n == 0 {
            return None;
        }
        // Presence is last tick's: check for enemies inside now too.
        if let Some(v) = &cp.capture {
            let inside = |s: &Soldier| {
                let f = s.mover.feet;
                v.contains(f.to_array()) || v.contains((f + Vec3::Y * 1.2).to_array())
            };
            if self.soldiers.iter().any(|o| o.is_alive() && o.team != team && inside(o)) {
                return None;
            }
        }
        let clear = self.tuning.conquest.spawn_clear_radius;
        let class = &self.classes[self.soldiers[id.index()].class];
        let body = Body { radius: class.movement.radius, height: class.movement.stand_height };
        let start = self.spawn_cursor[post.index()] % n;
        let enemies: Vec<Vec3> =
            self.soldiers.iter().filter(|o| o.is_alive() && o.team != team).map(|o| o.eye()).collect();
        let mut fallback = None;
        let mut pick = None;
        for k in (0..n).map(|k| (start + k) % n) {
            let p = Vec3::from(cp.spawns[k].position);
            let taken = self.soldiers.iter().any(|o| o.is_alive() && o.mover.feet.distance(p) < clear);
            if taken || !self.world.fits(body, p + Vec3::Y * 0.05) {
                continue;
            }
            let chest = p + Vec3::Y * 1.2;
            let seen =
                enemies.iter().any(|&e| e.distance(chest) < SPAWN_SIGHT_RANGE && self.world.clear_line(e, chest));
            if !seen {
                pick = Some(k);
                break;
            }
            fallback.get_or_insert(k);
        }
        let Some(k) = pick.or(fallback) else { return Some(false) };
        self.spawn_cursor[post.index()] = (k + 1) % n;
        let point = cp.spawns[k];
        let feet = Vec3::from(point.position) + Vec3::Y * 0.02;
        let config = animator_config(class);
        // A scene heading (0 faces +Z) as a view yaw (0 looks along -Z);
        // a spawn point facing a wall turns to the most open direction.
        let yaw = open_yaw(&self.world, feet + Vec3::Y * class.movement.eye_stand, point.yaw.to_degrees() + 180.0);
        let s = &mut self.soldiers[id.index()];
        s.mover = MoveState::new(feet, &class.movement);
        s.aim = Aim { yaw: yaw.rem_euclid(360.0), pitch: 0.0, recoil: Vec2::ZERO, shake: Vec2::ZERO };
        s.gun = WeaponState::new(
            &class.weapon,
            SimRng::stream(self.setup.seed, tag::WEAPON, self.tick ^ (u64::from(id.0) << 32)).next_u64(),
        );
        s.health = class.soldier.health;
        s.max_health = class.soldier.health;
        s.since_damage = 0.0;
        s.life = Life::Alive;
        s.feet_prev = feet;
        s.spawned_at = self.tick;
        s.fired_at = None;
        s.hitboxes.clear();
        if let Some(a) = s.animator.as_mut() {
            *a = Animator::new(config);
        }
        let ex = &mut self.extra[id.index()];
        ex.anim_shots = 0;
        ex.anim_hit = None;
        ex.spawn_request = None;
        self.events.push(MatchEvent::Spawned { soldier: id, post, at: feet });
        Some(true)
    }

    /// Alive soldiers inside each post's capture region, per team slot
    /// (feet or chest inside).
    fn presence(&self) -> Vec<PostPresence> {
        self.scene
            .command_posts
            .iter()
            .map(|cp| {
                let mut p = PostPresence::default();
                if let Some(v) = &cp.capture {
                    for s in self.soldiers.iter().filter(|s| s.is_alive()) {
                        let feet = s.mover.feet;
                        if v.contains(feet.to_array()) || v.contains((feet + Vec3::Y * 1.2).to_array()) {
                            let slot = s.team.slot();
                            p.count[slot] = p.count[slot].saturating_add(1);
                            p.inside[slot].push(s.id);
                        }
                    }
                }
                p
            })
            .collect()
    }

    fn snapshot(&self) -> Snapshot {
        let soldiers = self
            .soldiers
            .iter()
            .map(|s| SoldierSnap {
                id: s.id,
                team: s.team,
                alive: s.is_alive(),
                feet: s.mover.feet,
                velocity: s.mover.velocity,
                eye: s.eye(),
                chest: s.chest(),
                head: s.head(),
                view_dir: s.view_dir(),
                crouched: s.mover.crouched,
                sprinting: s.mover.sprinting,
                firing: s.fired_at.is_some_and(|t| (self.tick.saturating_sub(t) as f32) * self.dt() < FIRING_SECONDS),
            })
            .collect();
        Snapshot { tick: self.tick, soldiers }
    }

    /// What the bots see now (the same view `step` gives them).
    pub fn view(&self) -> MatchView<'_> {
        MatchView {
            tick: self.tick,
            dt: self.config.dt(),
            scene: &self.scene,
            world: &self.world,
            setup: &self.setup,
            classes: &self.classes,
            conquest: &self.conquest,
            soldiers: &self.soldiers,
            history: &self.history,
            events: &self.events,
            bolts: &self.bolts,
        }
    }

    /// Every soldier, for drawing and the HUD (not for bots: they get a
    /// [`MatchView`]).
    pub fn soldiers(&self) -> &[Soldier] {
        &self.soldiers
    }

    pub fn soldier(&self, id: SoldierId) -> Option<&Soldier> {
        self.soldiers.get(id.index())
    }

    /// The human's soldier, if a human plays.
    pub fn human(&self) -> Option<SoldierId> {
        self.soldiers.iter().find(|s| s.control == Control::Human).map(|s| s.id)
    }

    pub fn bolts(&self) -> &[BoltFlight] {
        &self.bolts
    }

    pub fn conquest(&self) -> &ConquestState {
        &self.conquest
    }

    pub fn outcome(&self) -> Option<Outcome> {
        self.conquest.outcome
    }

    /// This tick's events (the last `step`'s).
    pub fn events(&self) -> &[MatchEvent] {
        &self.events
    }

    /// The soldier history perception reads (the last half second).
    pub fn history(&self) -> &History {
        &self.history
    }

    /// Death regions and the floor under the map.
    pub fn kill_zones(&self) -> &KillZones {
        &self.kill_zones
    }

    /// Every input change, with [`MatchConfig::record_inputs`] (the human's
    /// mouse goes through [`Match::look`] and is not in it).
    pub fn input_log(&self) -> &[InputRecord] {
        &self.input_log
    }

    pub fn tick(&self) -> Tick {
        self.tick
    }

    /// Seconds since the match started.
    pub fn time(&self) -> f32 {
        self.tick as f32 * self.config.dt()
    }

    pub fn dt(&self) -> f32 {
        self.config.dt()
    }

    pub fn scene(&self) -> &Arc<BattleScene> {
        &self.scene
    }

    pub fn world(&self) -> &Arc<SceneWorld> {
        &self.world
    }

    pub fn setup(&self) -> &MatchSetup {
        &self.setup
    }

    pub fn config(&self) -> &MatchConfig {
        &self.config
    }

    pub fn tuning(&self) -> &SimTuning {
        &self.tuning
    }

    pub fn classes(&self) -> &[ClassSpec] {
        &self.classes
    }

    /// New tuning while the match runs (the app's hot-reloaded tuning
    /// file): every class is rebuilt from it and the scene's unit stats,
    /// keeping its rig. Soldiers keep their state; new numbers apply from
    /// the next tick (health limits at the next spawn).
    pub fn retune(&mut self, tuning: SimTuning) {
        let names = self.setup.class_names();
        for (class, name) in self.classes.iter_mut().zip(&names) {
            *class = ClassSpec::new(name, &tuning, self.scene.unit(name), class.rig.clone());
        }
        self.tuning = tuning;
    }

    /// Puts a soldier at `feet` looking at (`yaw`, `pitch`) degrees, alive
    /// with full health and a full rifle (scripts and tests). A soldier
    /// that was not alive spawns there, without a `Spawned` event.
    pub fn debug_place(&mut self, id: SoldierId, feet: Vec3, yaw: f32, pitch: f32) {
        let Some(s) = self.soldiers.get_mut(id.index()) else { return };
        let class = &self.classes[s.class];
        if !s.is_alive() {
            s.health = class.soldier.health;
            s.max_health = class.soldier.health;
            s.gun = WeaponState::new(
                &class.weapon,
                SimRng::stream(self.setup.seed, tag::WEAPON, u64::from(id.0)).next_u64(),
            );
            s.life = Life::Alive;
            s.spawned_at = self.tick;
            if let Some(a) = s.animator.as_mut() {
                *a = Animator::new(animator_config(class));
            }
        }
        s.mover = MoveState::new(feet, &class.movement);
        s.feet_prev = feet;
        s.aim = Aim { yaw: yaw.rem_euclid(360.0), pitch, recoil: Vec2::ZERO, shake: Vec2::ZERO };
        s.hitboxes.clear();
    }

    /// A soldier to change directly, for the app's scripts and debug tools
    /// only (teleports, god mode); gameplay never calls it.
    pub fn debug_soldier_mut(&mut self, id: SoldierId) -> Option<&mut Soldier> {
        self.soldiers.get_mut(id.index())
    }

    /// Sets a post's owner and charge (scripts and HUD work).
    pub fn debug_set_post(&mut self, post: PostId, owner: Option<TeamId>, charge: f32) {
        if let Some(p) = self.conquest.posts.get_mut(post.index()) {
            p.owner = owner;
            p.charging = None;
            p.charge = charge.clamp(0.0, 1.0);
        }
    }

    /// A hash of the quantised state (tick, soldiers, bolts, posts,
    /// tickets): equal for equal runs. Exact only on the same binary and
    /// machine.
    pub fn state_hash(&self) -> u64 {
        let mut h = Fnv::new();
        h.u64(self.tick);
        for s in &self.soldiers {
            let life = match s.life {
                Life::Alive => 0,
                Life::Dead { .. } => 1,
                Life::Waiting { .. } => 2,
            };
            h.u64(life);
            h.vec3(s.mover.feet);
            h.vec3(s.mover.velocity);
            h.f32(s.aim.yaw);
            h.f32(s.aim.pitch);
            h.f32(s.health);
            h.u64(u64::from(s.gun.clip));
            for b in &s.hitboxes {
                h.vec3(b.a);
            }
        }
        for b in &self.bolts {
            h.u64(u64::from(b.id.0));
            h.vec3(b.bolt.pos);
        }
        for p in &self.conquest.posts {
            h.u64(p.owner.map_or(0, |t| u64::from(t.0)));
            h.f32(p.charge);
        }
        h.u64(u64::from(self.conquest.tickets[0]));
        h.u64(u64::from(self.conquest.tickets[1]));
        // Half tickets (a B1's death) show only when odd: a GCW match never
        // has them, so its hash is as before.
        for halves in self.conquest.halves {
            if halves % 2 == 1 {
                h.u64(u64::from(halves));
            }
        }
        h.0
    }
}

/// The classes a match plays, one per [`MatchSetup::class_names`]: the
/// passed spec with that class name (it keeps its rig), else, for a setup
/// with one class per team (the callers that pass one spec per team), the
/// passed spec in that position, else one made from `tuning` and the
/// scene's unit stats.
fn match_classes(
    setup: &MatchSetup,
    tuning: &SimTuning,
    scene: &BattleScene,
    passed: Vec<ClassSpec>,
) -> Vec<ClassSpec> {
    let names = setup.class_names();
    let per_team = names.len() == 2 && setup.teams.iter().all(|t| t.classes.is_empty());
    names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let by_name = if passed.get(i).is_some_and(|c| c.class == *name) {
                Some(i)
            } else {
                passed.iter().position(|c| c.class == *name)
            };
            match by_name.or_else(|| (per_team && i < passed.len()).then_some(i)) {
                Some(k) => passed[k].clone(),
                None => ClassSpec::new(name, tuning, scene.unit(name), None),
            }
        })
        .collect()
}

/// Soldier `n` of `team`'s name: its class's call sign (`CT-5597`), digits
/// drawn from its own stream and drawn again on a clash with a name already
/// given; without one, the side and number (`IMP-01`).
fn soldier_name(
    setup: &MatchSetup,
    class: &ClassSpec,
    team: &crate::setup::TeamSetup,
    n: usize,
    id: SoldierId,
    named: &[Soldier],
) -> String {
    let Some(sign) = &class.call_sign else {
        return format!("{}-{:02}", team.side.to_ascii_uppercase(), n + 1);
    };
    let digits = usize::from(sign.digits.clamp(1, 9));
    let space = 10u64.pow(digits as u32);
    let mut rng = SimRng::stream(setup.seed, tag::NAME, u64::from(id.0));
    for _ in 0..1000 {
        let name = format!("{}{:0digits$}", sign.prefix, rng.next_u64() % space);
        if !named.iter().any(|s| s.name == name) {
            return name;
        }
    }
    // More soldiers than numbers: the id keeps it unique.
    format!("{}{}", sign.prefix, id.0)
}

/// The animator settings of a class: its reload time fits the reload clip.
fn animator_config(class: &ClassSpec) -> AnimatorConfig {
    AnimatorConfig { reload_time: class.weapon.reload_time, ..Default::default() }
}

/// The push between two alive soldiers, if they overlap: the unit
/// horizontal direction from `a` to `b`, the distance to correct this
/// tick (with the soft ease-out when `soft`), and `a`'s share of it.
fn separation_pair(
    a: &Soldier,
    b: &Soldier,
    classes: &[ClassSpec],
    t: &crate::tuning::SeparationTuning,
    dt: f32,
    soft: bool,
) -> Option<(Vec3, f32, f32)> {
    let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z);
    let (ma, mb) = (&classes[a.class].movement, &classes[b.class].movement);
    let reach = ma.radius + mb.radius;
    let d = flat(b.mover.feet - a.mover.feet);
    let dist = d.length();
    if dist >= reach {
        return None;
    }
    // Only bodies at about the same height touch.
    let height = ma.stand_height.min(mb.stand_height) * 0.8;
    if (b.mover.feet.y - a.mover.feet.y).abs() > height {
        return None;
    }
    let n = if dist > 1e-4 {
        d / dist
    } else {
        // Exactly on top of each other: a fixed direction from the ids.
        let angle = (a.id.0 as f32 * 2.399_963 + b.id.0 as f32 * 0.618) % std::f32::consts::TAU;
        Vec3::new(angle.cos(), 0.0, angle.sin())
    };
    let overlap = reach - dist;
    let before = flat(b.feet_prev - a.feet_prev).length();
    let closed = (before.min(reach) - dist).max(0.0);
    let ease = if soft { (t.gain * overlap).min(t.max_speed) * dt } else { 0.0 };
    let c = (closed + ease).min(overlap);
    if c <= 0.0 {
        return None;
    }
    let moved_a = flat(a.mover.feet - a.feet_prev).length();
    let moved_b = flat(b.mover.feet - b.feet_prev).length();
    const EPS: f32 = 1e-4;
    let share_a = (moved_b + EPS) / (moved_a + moved_b + 2.0 * EPS);
    Some((n, c, share_a))
}

/// True when the segment from `start` along unit `dir` for `len` metres
/// passes within `radius` of `centre`.
fn segment_sphere(start: Vec3, dir: Vec3, len: f32, centre: Vec3, radius: f32) -> bool {
    let along = (centre - start).dot(dir).clamp(0.0, len.max(0.0));
    (start + dir * along).distance_squared(centre) <= radius * radius
}

/// FNV-1a over quantised values.
struct Fnv(u64);

impl Fnv {
    fn new() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    fn u64(&mut self, v: u64) {
        for b in v.to_le_bytes() {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    /// Millimetres (or thousandths).
    fn f32(&mut self, v: f32) {
        self.u64((v * 1000.0).round() as i64 as u64);
    }

    fn vec3(&mut self, v: Vec3) {
        self.f32(v.x);
        self.f32(v.y);
        self.f32(v.z);
    }
}

/// Metres of free view a spawn heading needs before it is turned.
const SPAWN_VIEW_CLEAR: f32 = 3.0;

/// `yaw` (degrees, 0 looks along -Z) when the view from `eye` is free for
/// 3 m, else the heading of 16 around it that sees farthest (nearest to
/// `yaw` on ties).
fn open_yaw(world: &SceneWorld, eye: Vec3, yaw: f32) -> f32 {
    let reach = |y: f32| world.ray(eye, crate::soldier::view_dir(y, 0.0), 30.0).map_or(30.0, |h| h.distance);
    if reach(yaw) >= SPAWN_VIEW_CLEAR {
        return yaw;
    }
    (0..16)
        .map(|k| {
            let off = [
                0.0, 22.5, -22.5, 45.0, -45.0, 67.5, -67.5, 90.0, -90.0, 112.5, -112.5, 135.0, -135.0, 157.5, -157.5,
                180.0,
            ][k];
            (yaw + off, reach(yaw + off))
        })
        .fold((yaw, -1.0), |best, c| if c.1 > best.1 + 0.01 { c } else { best })
        .0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::NoAgents;
    use crate::setup::MatchOverrides;

    fn arena_match(human: bool, seed: u64) -> Match {
        let scene = Arc::new(battle_scene::test_arena());
        let world = Arc::new(SceneWorld::build(&scene));
        let o = MatchOverrides { seed: Some(seed), ..Default::default() };
        let setup = MatchSetup::from_scene(&scene, &o, human).unwrap();
        Match::new(scene, world, SimTuning::default(), setup, MatchConfig::default(), Vec::new())
    }

    #[test]
    fn bots_spawn_in_waves_at_owned_posts_and_stand() {
        let mut m = arena_match(false, 3);
        assert_eq!(m.soldiers().len(), 16);
        let mut spawned = 0;
        for _ in 0..(4 * 120) {
            spawned += m.step(&mut NoAgents).iter().filter(|e| matches!(e, MatchEvent::Spawned { .. })).count();
        }
        // Four spawn points per post, one soldier each until they move away.
        assert_eq!(spawned, 8, "every free spawn point used once");
        for s in m.soldiers().iter().filter(|s| s.is_alive()) {
            let post = if s.team == TeamId::ONE { [-20.0, -20.0] } else { [20.0, 8.0] };
            let d = Vec2::new(s.mover.feet.x - post[0], s.mover.feet.z - post[1]).length();
            assert!(d < 6.0, "{} spawned {d:.1} m from its post", s.name);
            assert!(s.mover.grounded && s.mover.feet.y.abs() < 0.05, "{} stands: {}", s.name, s.mover.feet);
            assert_eq!(s.hitboxes.len(), 7);
        }
        // Spawned soldiers stand inside their own capture region.
        assert_eq!(m.conquest().posts[0].present[0], 4);
        assert_eq!(m.conquest().posts[1].present[1], 4);
    }

    #[test]
    fn the_human_spawns_where_it_asks_and_walks() {
        let mut m = arena_match(true, 1);
        let me = m.human().expect("a human");
        assert_eq!(m.request_spawn(me, PostId(1)), Err(SpawnError::NotOwned));
        m.request_spawn(me, PostId(0)).unwrap();
        m.step(&mut NoAgents);
        let start = m.soldier(me).unwrap().mover.feet;
        m.set_input(me, SoldierInput { wish: Vec2::Y, ..Default::default() });
        for _ in 0..120 {
            m.step(&mut NoAgents);
        }
        let end = m.soldier(me).unwrap().mover.feet;
        assert!(end.distance(start) > 4.0, "walked from {start} to {end}");
        assert_eq!(m.request_spawn(me, PostId(0)), Err(SpawnError::Alive));
    }

    #[test]
    fn equal_seeds_give_equal_hashes() {
        let run = |seed| {
            let mut m = arena_match(false, seed);
            (0..600)
                .map(|_| {
                    m.step(&mut NoAgents);
                    m.state_hash()
                })
                .last()
                .unwrap()
        };
        assert_eq!(run(5), run(5));
    }

    #[test]
    fn segment_sphere_culls() {
        assert!(segment_sphere(Vec3::ZERO, Vec3::X, 10.0, Vec3::new(5.0, 0.5, 0.0), 1.0));
        assert!(!segment_sphere(Vec3::ZERO, Vec3::X, 10.0, Vec3::new(5.0, 1.5, 0.0), 1.0));
        assert!(!segment_sphere(Vec3::ZERO, Vec3::X, 3.0, Vec3::new(5.0, 0.0, 0.0), 1.0));
        assert!(segment_sphere(Vec3::ZERO, Vec3::X, 3.0, Vec3::new(-0.5, 0.0, 0.0), 1.0));
    }
}
