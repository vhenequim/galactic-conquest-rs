//! [`Match`]: one Conquest match as a pure fixed-step world. The headless
//! lab and the Bevy app step the same `Match`, so a lab result is game
//! behaviour and a seed replays the same in both.
//!
//! The order of one [`Match::step`] (the design's full order; the
//! skeleton runs the steps marked "now"):
//!
//! 1. Snapshot every soldier into the history (now).
//! 2. Bots think: `Agents::think` fills their inputs (now).
//! 3. Waiting soldiers whose wait is over spawn at their chosen post (now).
//! 4. Movement, parallel per soldier against the static world (now,
//!    sequential), then soft separation between soldiers.
//! 5. Weapons in id order: shots leave the eye along the view inside the
//!    cone, the kick goes into the aim.
//! 6. Bolts: swept against the world and every enemy's hitboxes; damage,
//!    near misses.
//! 7. Deaths, kill zones, tickets, regeneration, respawn waits.
//! 8. Conquest: presence in capture regions (now), capture, bleed, the
//!    defeat timer, the outcome.
//! 9. Animation and hitbox posing (now: mannequin capsules).
//!
//! Determinism: every random draw comes from a per-soldier stream
//! ([`crate::rng::SimRng::stream`]), parallel phases write only their own
//! soldier's slot and merge in id order, nothing iterates a hash map.

use std::sync::Arc;

use battle_scene::BattleScene;
use glam::{Vec2, Vec3};

use crate::agents::{AgentNote, Agents};
use crate::ballistics::Bolt;
use crate::classes::ClassSpec;
use crate::conquest::ConquestState;
use crate::events::{MatchEvent, Outcome};
use crate::history::{History, Snapshot, SoldierSnap};
use crate::hitbox::mannequin;
use crate::ids::{BoltId, PostId, SoldierId, TeamId, Tick};
use crate::movement::{MoveInput, MoveState};
use crate::rng::{SimRng, tag};
use crate::setup::{MatchConfig, MatchSetup};
use crate::soldier::{Control, Life, Score, Soldier, SoldierInput};
use crate::tuning::SimTuning;
use crate::view::MatchView;
use crate::weapon::{Aim, WeaponState};
use crate::world::SceneWorld;

/// Seconds of soldier history kept for perception lag.
pub const HISTORY_SECONDS: f32 = 0.5;

/// Ticks a shot counts as "firing" in snapshots (muzzle flash).
const FIRING_TICKS: Tick = 60;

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

/// One match.
pub struct Match {
    scene: Arc<BattleScene>,
    world: Arc<SceneWorld>,
    tuning: SimTuning,
    setup: MatchSetup,
    config: MatchConfig,
    /// One class per team slot.
    classes: Vec<ClassSpec>,
    soldiers: Vec<Soldier>,
    inputs: Vec<SoldierInput>,
    bolts: Vec<BoltFlight>,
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
}

impl Match {
    /// A match on `scene` with every soldier waiting to spawn: bots in
    /// waves over the first seconds, the human at once (once it picks a
    /// post with [`Match::request_spawn`]). `classes` holds one class per
    /// team slot; a missing one is made from `tuning` and the scene's unit
    /// stats.
    pub fn new(
        scene: Arc<BattleScene>,
        world: Arc<SceneWorld>,
        tuning: SimTuning,
        setup: MatchSetup,
        config: MatchConfig,
        mut classes: Vec<ClassSpec>,
    ) -> Match {
        for slot in classes.len()..2 {
            let class = &setup.teams[slot].class;
            classes.push(ClassSpec::new(class, &tuning, scene.unit(class), None));
        }
        let dt = config.dt();
        let total: usize = setup.teams.iter().map(|t| usize::from(t.units)).sum();
        let mut soldiers = Vec::with_capacity(total);
        let centre = Vec3::from(scene.play_area.center());
        for (slot, team) in setup.teams.iter().enumerate() {
            let class = &classes[slot];
            for n in 0..usize::from(team.units) {
                let id = SoldierId(soldiers.len() as u16);
                let human = setup.human == Some(team.team) && n == 0;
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
                    class: slot,
                    name: format!("{}-{:02}", team.side.to_ascii_uppercase(), n + 1),
                    control: if human { Control::Human } else { Control::Bot },
                    life: Life::Waiting { ready_at: (wave / dt).round() as Tick, choice: None },
                    mover: MoveState::new(centre, &class.movement),
                    aim: Aim::default(),
                    gun: WeaponState::new(&class.weapon, weapon_rng.next_u64()),
                    health: class.soldier.health,
                    max_health: class.soldier.health,
                    since_damage: 0.0,
                    hitboxes: Vec::new(),
                    animator: None,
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
        Match {
            history: History::new(HISTORY_SECONDS, config.tick_hz),
            inputs: vec![SoldierInput::default(); soldiers.len()],
            scene,
            world,
            tuning,
            setup,
            config,
            classes,
            soldiers,
            bolts: Vec::new(),
            conquest,
            events: Vec::new(),
            prev_events: Vec::new(),
            notes: Vec::new(),
            tick: 0,
            spawn_cursor: vec![0; posts],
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

        // 1. History.
        let snap = self.snapshot();
        self.history.push(snap);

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
        for (id, post) in choices {
            self.spawn(id, post);
        }

        // 4. Movement.
        for (s, input) in self.soldiers.iter_mut().zip(&self.inputs) {
            s.feet_prev = s.mover.feet;
            if !s.is_alive() {
                continue;
            }
            let class = &self.classes[s.class];
            if s.is_bot() {
                s.aim.look(input.look);
            }
            s.input = *input;
            let sprint =
                input.sprint && !input.fire && !input.ads && !s.gun.holds_sprint(input.reload_pressed, &class.weapon);
            let mi = MoveInput {
                wish: input.wish.clamp_length_max(1.0),
                yaw: s.aim.view_yaw().to_radians(),
                jump_pressed: input.jump_pressed,
                jump_held: input.jump_held,
                crouch: input.crouch,
                crouch_pressed: input.crouch_pressed,
                sprint,
                walk: input.walk,
                ads: s.gun.ads,
            };
            s.mover.step(&mi, &class.movement, &*self.world, dt);
            s.aim.recover(s.gun.since_shot, &class.weapon.recoil, dt);
        }

        // 8. Conquest: who is inside each capture region.
        let presence = self.presence();
        self.conquest.step(dt, &presence, &self.scene.conquest, &self.tuning.conquest, &mut self.events);

        // 9. Hitboxes (mannequin until the class rigs are animated).
        for s in &mut self.soldiers {
            s.hitboxes.clear();
            if s.is_alive() {
                let m = &self.classes[s.class].movement;
                let height = if s.mover.crouched { m.crouch_height } else { m.stand_height };
                let yaw = s.aim.view_yaw().to_radians();
                s.hitboxes.extend(mannequin(height).iter().map(|h| h.placed(s.mover.feet, yaw)));
            }
        }

        agents.drain_notes(&mut self.notes);
        for note in self.notes.drain(..) {
            if let AgentNote::Stuck { soldier, stage, at } = note {
                self.events.push(MatchEvent::Stuck { soldier, stage, pos: at });
            }
        }
        self.tick += 1;
        &self.events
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

    /// Picks the post a waiting soldier spawns at once its wait is over.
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
            _ => Err(SpawnError::Alive),
        }
    }

    /// Puts a soldier at a free spawn point of `post` (skipped when the
    /// team cannot spawn there or no point is free).
    fn spawn(&mut self, id: SoldierId, post: PostId) {
        let team = self.soldiers[id.index()].team;
        if !self.conquest.can_spawn(team, post) {
            return;
        }
        let Some(cp) = self.scene.command_posts.get(post.index()) else { return };
        let n = cp.spawns.len();
        let clear = self.tuning.conquest.spawn_clear_radius;
        let class = &self.classes[self.soldiers[id.index()].class];
        let body = crate::collide::Body { radius: class.movement.radius, height: class.movement.stand_height };
        let start = self.spawn_cursor[post.index()];
        let free = (0..n).map(|k| (start + k) % n).find(|&k| {
            let p = Vec3::from(cp.spawns[k].position);
            let taken = self.soldiers.iter().any(|o| o.is_alive() && o.mover.feet.distance(p) < clear);
            !taken && self.world.fits(body, p + Vec3::Y * 0.05)
        });
        let Some(k) = free else { return };
        self.spawn_cursor[post.index()] = (k + 1) % n.max(1);
        let point = cp.spawns[k];
        let feet = Vec3::from(point.position) + Vec3::Y * 0.02;
        let s = &mut self.soldiers[id.index()];
        s.mover = MoveState::new(feet, &class.movement);
        // A scene heading (0 faces +Z) as a view yaw (0 looks along -Z).
        s.aim = Aim { yaw: (point.yaw.to_degrees() + 180.0).rem_euclid(360.0), pitch: 0.0, recoil: Vec2::ZERO };
        s.gun = WeaponState::new(
            &class.weapon,
            SimRng::stream(self.setup.seed, tag::WEAPON, self.tick ^ u64::from(id.0) << 32).next_u64(),
        );
        s.health = class.soldier.health;
        s.max_health = class.soldier.health;
        s.since_damage = 0.0;
        s.life = Life::Alive;
        s.feet_prev = feet;
        s.spawned_at = self.tick;
        self.events.push(MatchEvent::Spawned { soldier: id, post, at: feet });
    }

    /// Alive soldiers inside each post's capture region, per team slot
    /// (feet or chest inside).
    fn presence(&self) -> Vec<[u8; 2]> {
        self.scene
            .command_posts
            .iter()
            .map(|cp| {
                let mut n = [0u8; 2];
                if let Some(v) = &cp.capture {
                    for s in self.soldiers.iter().filter(|s| s.is_alive()) {
                        let feet = s.mover.feet;
                        if v.contains(feet.to_array()) || v.contains((feet + Vec3::Y * 1.2).to_array()) {
                            n[s.team.slot()] = n[s.team.slot()].saturating_add(1);
                        }
                    }
                }
                n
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
                firing: s.fired_at.is_some_and(|t| self.tick.saturating_sub(t) < FIRING_TICKS / 2),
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
        for (slot, class) in self.classes.iter_mut().enumerate() {
            let name = self.setup.teams[slot.min(1)].class.clone();
            *class = ClassSpec::new(&name, &tuning, self.scene.unit(&name), class.rig.clone());
        }
        self.tuning = tuning;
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
        h.0
    }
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
}
