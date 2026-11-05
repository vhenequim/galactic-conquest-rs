//! Aim duels for `battle-lab duel`: one bot against a scripted target on
//! the test arena (still, strafing, running) at a set range, scored by
//! bolts, many trials. Gives hit rate, damage per shot, time to kill and
//! reaction times per difficulty, to check the aim model against its
//! bands. A Clone Wars duel can also be a fight ([`DuelTarget::Fight`]):
//! the target is a bot that shoots back, and the series counts who wins
//! (gate C9).
//!
//! With an era ([`DuelConfig::era`], the Clone Wars) the duel is a pair of
//! classes (gate C5: clone against B1, B1 against clone, ...): it plays on
//! the Clone Wars arena, the bot plays the shooter's class on its side's
//! team and the target the target's class on the other (one class per
//! team, [`MatchOverrides::class`]), with the classes the lab passes (the
//! mission's numbers and, with rigs, each model's own hitboxes, so a B1's
//! thin body counts). Without an era it is the GCW duel, unchanged.
//!
//! The duel is a real [`Match`] with one soldier per team: the bot runs
//! on a fresh [`Brains`] each trial (in duel mode: it stands and fights,
//! no goals or movement); the target's inputs are scripted. Between trials
//! both are walked back to their marks: the bot at (-24, 0, -20) looking
//! along +X, its view a few degrees off the target (holding an angle), the
//! target `range` metres along +X, facing the bot.
//!
//! When the match simulates weapons (a `Shot` event for the bot), shots,
//! hits and kills come from its events. Otherwise the duel keeps the
//! bot's rifle itself: a [`WeaponState`] ticked with the bot's inputs,
//! shots leaving the eye along the view rotated by the cone offset, kicks
//! applied to a shadow [`Aim`] that the bot's view follows, and swept
//! [`Bolt`]s tested against the target's hitboxes.

use std::sync::Arc;

use battle_nav::{NavConfig, NavMesh};
use battle_sim::agents::AgentNote;
use battle_sim::ballistics::{Bolt, BoltStep};
use battle_sim::classes::{ClassSpec, damage_taken};
use battle_sim::events::MatchEvent;
use battle_sim::hitbox::Zone;
use battle_sim::rng::{SimRng, tag};
use battle_sim::setup::{HitboxMode, MatchOverrides};
use battle_sim::weapon::{Aim, WeaponInput, WeaponState};
use battle_sim::{Agents, Difficulty, Era, Match, MatchConfig, MatchSetup, MatchView, PostId, SceneWorld, SoldierId};
use battle_sim::{SoldierInput, TeamId};
use glam::{Vec2, Vec3};

use crate::brain::Mode;
use crate::util::{angle_delta, angles_to, median, shot_dir, wish_in_view, wrap180};
use crate::{AiSettings, Brains};

/// How the target moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DuelTarget {
    Still,
    /// Left-right strafing at strafe speed, reversing every 0.6 s.
    Strafe,
    /// Running across the bot's view at run speed.
    Run,
    /// A bot too, fighting back from its mark: the series counts who kills
    /// whom first (gate C9; Clone Wars duels, the match's own bolts).
    Fight,
}

/// One duel series.
#[derive(Debug, Clone)]
pub struct DuelConfig {
    pub difficulty: Difficulty,
    /// Metres.
    pub range: f32,
    pub target: DuelTarget,
    pub trials: u32,
    pub seed: u64,
    /// The era whose classes duel (the Clone Wars: on `test_arena_cw`);
    /// `None`: the GCW duel on the test arena, as before eras.
    pub era: Option<Era>,
    /// With an era: the bot's class (`rep_inf_ep3_rifleman`), played on
    /// the team of the side whose roster has it; `None`: the era's player
    /// side's main class.
    pub shooter_class: Option<String>,
    /// With an era: the target's class, on the other team; `None`: the
    /// other side's main class.
    pub target_class: Option<String>,
    /// Class specs to play, matched by name (the lab's, with the mission's
    /// numbers and rigs); a class not here is built from the arena's units.
    /// With rigs, hitboxes follow them ([`HitboxMode::Rig`]).
    pub classes: Vec<ClassSpec>,
}

impl DuelConfig {
    /// The GCW duel (no era), as before eras.
    pub fn gcw(difficulty: Difficulty, range: f32, target: DuelTarget, trials: u32, seed: u64) -> DuelConfig {
        DuelConfig {
            difficulty,
            range,
            target,
            trials,
            seed,
            era: None,
            shooter_class: None,
            target_class: None,
            classes: Vec::new(),
        }
    }
}

/// What a series measured.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DuelReport {
    pub trials: u32,
    pub shots: u32,
    pub hits: u32,
    pub headshots: u32,
    /// Seconds from first shot to kill, median.
    pub time_to_kill: f32,
    /// Seconds from spotting the target to the first shot, median (the
    /// lab's `AgentNote::Reacted`).
    pub reaction: f32,
    /// Why nothing ran, when nothing did.
    pub note: Option<String>,
    /// Seconds from the target appearing to being spotted, median.
    pub notice: f32,
    /// Seconds from the target appearing to the first shot, median.
    pub first_shot: f32,
    /// Trials that ended in a kill (the rest timed out).
    pub kills: u32,
    /// With [`DuelTarget::Fight`]: trials the target won (it killed the
    /// bot first).
    pub losses: u32,
    /// Damage the bot's hits dealt, each hit capped at the health the
    /// target had left (overkill does not count: a kill is worth the
    /// target's health, however many hits it took).
    pub damage: f32,
    /// Shots were scored by the match's own bolts (else by the duel's).
    pub match_bolts: bool,
    /// Mean view offset at the shots from where the target's chest would
    /// be on the bolt's arrival, degrees: x behind the target's motion
    /// (positive trails it), y above.
    pub offset_mean: Vec2,
    /// Standard deviation of that offset, degrees.
    pub offset_sd: Vec2,
    /// The bot's and the target's classes, and the bot's team number.
    pub shooter_class: String,
    pub target_class: String,
    pub bot_team: u8,
    /// Hitboxes followed the classes' rigs.
    pub rig_hitboxes: bool,
}

impl DuelReport {
    pub fn accuracy(&self) -> f32 {
        if self.shots == 0 { 0.0 } else { self.hits as f32 / self.shots as f32 }
    }

    /// Damage per shot fired: hit chance times damage per hit (each hit
    /// capped at the health the target had left).
    pub fn damage_per_shot(&self) -> f32 {
        if self.shots == 0 { 0.0 } else { self.damage / self.shots as f32 }
    }
}

/// Where the bot stands.
const BOT_MARK: Vec3 = Vec3::new(-24.0, 0.0, -20.0);
/// Longest trial, seconds.
const TRIAL_TIME: f32 = 10.0;
/// Longest walk back to the marks, seconds.
const RESET_TIME: f32 = 25.0;
/// The running target turns at these z.
const RUN_Z: [f32; 2] = [-30.0, -10.0];

/// The duel's agents: the bot's brains (during trials) and the scripts.
struct DuelAgents {
    brains: Option<Brains>,
    bot: SoldierId,
    target: SoldierId,
    bot_input: SoldierInput,
    target_input: SoldierInput,
    /// The target fights too: its brains drive it during trials.
    fight: bool,
    /// The bot's aim with recoil, when the duel keeps the rifle.
    shadow: Option<Aim>,
    kicks: Vec<Vec2>,
    since_shot: f32,
    recoil: battle_sim::tuning::RecoilTuning,
}

impl Agents for DuelAgents {
    fn think(&mut self, view: &MatchView<'_>, inputs: &mut [SoldierInput]) {
        match &mut self.brains {
            Some(b) => b.think(view, inputs),
            None => inputs[self.bot.index()] = self.bot_input,
        }
        if !(self.fight && self.brains.is_some()) {
            inputs[self.target.index()] = self.target_input;
        }
        if let (Some(shadow), Some(_)) = (&mut self.shadow, &self.brains) {
            let Some(team) = view.roster().find(|r| r.id == self.bot).map(|r| r.team) else { return };
            let me = view.team(team).get(self.bot);
            let Some(me) = me else { return };
            let input = &mut inputs[self.bot.index()];
            shadow.look(input.look);
            for k in self.kicks.drain(..) {
                shadow.kick(k);
            }
            shadow.recover(self.since_shot, &self.recoil, view.dt());
            let want = Vec2::new(shadow.view_yaw(), shadow.view_pitch());
            let cur = Vec2::new(me.aim.view_yaw(), me.aim.view_pitch());
            let d = angle_delta(want, cur);
            input.look = Vec2::new(-d.x, d.y);
        }
    }

    fn spawn_choice(&mut self, _view: &MatchView<'_>, soldier: SoldierId) -> Option<PostId> {
        // The bot's team holds the first post (the posts are swapped when
        // it plays team 2), the target's the second.
        Some(if soldier == self.bot { PostId(0) } else { PostId(1) })
    }

    // The brains' notes stay with the duel (the match keeps only stuck notes).
}

/// Input that walks a soldier toward `to` and turns its view to `view`,
/// and whether it is there and settled.
pub(crate) fn walk_to(m: &Match, id: SoldierId, to: Vec3, view: Vec2) -> (SoldierInput, bool) {
    let s = m.soldier(id).expect("soldier");
    let cur = Vec2::new(s.aim.view_yaw(), s.aim.view_pitch());
    let d = angle_delta(view, cur);
    let look = Vec2::new(-d.x, d.y);
    let off = Vec3::new(to.x - s.mover.feet.x, 0.0, to.z - s.mover.feet.z);
    let dist = off.length();
    let yaw_next = cur.x + d.x;
    let wish = if dist > 0.15 { wish_in_view(off / dist, yaw_next) * (dist / 1.5).min(1.0) } else { Vec2::ZERO };
    let settled = dist < 0.3 && s.mover.velocity.length() < 0.3 && d.length() < 0.05;
    (SoldierInput { wish, look, walk: dist < 1.5, ..Default::default() }, settled)
}

/// The duel's match: the scene, its setup (one soldier a team), the
/// hitbox mode and the class specs, and the team the bot plays on.
type DuelMatch = (Arc<battle_scene::BattleScene>, MatchSetup, HitboxMode, Vec<ClassSpec>, TeamId);

/// Sets a duel up: the GCW test arena with its riflemen and mannequin
/// hitboxes (no era, as before eras), or the era's arena with the pair's
/// classes, one per team.
fn duel_match(cfg: &DuelConfig) -> Result<DuelMatch, String> {
    let mut overrides = MatchOverrides {
        units: "1".parse().expect("units"),
        tickets: "1000".parse().expect("tickets"),
        seed: Some(cfg.seed),
        ..Default::default()
    };
    let Some(era) = &cfg.era else {
        let scene = Arc::new(battle_scene::test_arena());
        let setup = MatchSetup::from_scene(&scene, &overrides, false).map_err(|e| e.to_string())?;
        return Ok((scene, setup, HitboxMode::Mannequin, Vec::new(), TeamId::ONE));
    };
    let scene = Arc::new(battle_scene::test_arena_cw());
    if !era.fits(&scene) {
        return Err(format!("era {} has no duel arena", era.name));
    }
    // The side whose roster has a class (else the given default side).
    let side_of = |class: &str| {
        era.sides.iter().find(|(_, s)| s.roster.iter().any(|r| r.0.eq_ignore_ascii_case(class))).map(|(k, _)| k.clone())
    };
    let player = era.player_side.to_ascii_lowercase();
    let other = era.sides.keys().find(|k| !k.eq_ignore_ascii_case(&player)).cloned().unwrap_or_default();
    let main = |side: &str| era.side(side).and_then(|s| s.main_class()).map(str::to_owned).unwrap_or_default();
    let shooter = cfg.shooter_class.clone().unwrap_or_else(|| main(&player)).to_ascii_lowercase();
    let shooter_side = side_of(&shooter).ok_or_else(|| format!("no side of era {} fields {shooter}", era.name))?;
    let target_side = if shooter_side == player { other } else { player };
    let target = cfg.target_class.clone().unwrap_or_else(|| main(&target_side)).to_ascii_lowercase();
    if side_of(&target).is_some_and(|s| s == shooter_side) {
        return Err(format!("{shooter} and {target} fight for the same side"));
    }
    overrides.class.sides.insert(shooter_side.clone(), shooter);
    overrides.class.sides.insert(target_side, target);
    // The bot stands at the first post (cp1, team 1's): a bot on team 2
    // gets that post by swapping the starting posts, or it would capture
    // team 1's only post and end the match.
    let bot_team = (1..=2u8)
        .map(TeamId)
        .find(|&t| {
            scene
                .team(i32::from(t.0))
                .is_some_and(|x| x.side.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(&shooter_side)))
        })
        .unwrap_or(TeamId::ONE);
    overrides.swap_posts = bot_team != TeamId::ONE;
    let setup = MatchSetup::from_era(&scene, era, &overrides, false).map_err(|e| e.to_string())?;
    let rigged = !cfg.classes.is_empty() && cfg.classes.iter().all(|c| c.rig.is_some());
    let mode = if rigged { HitboxMode::Rig } else { HitboxMode::Mannequin };
    Ok((scene, setup, mode, cfg.classes.clone(), bot_team))
}

/// Runs a duel series.
pub fn run_duel(cfg: &DuelConfig) -> DuelReport {
    let mut report = DuelReport { trials: cfg.trials, ..Default::default() };
    let (scene, setup, hitboxes, classes, bot_team) = match duel_match(cfg) {
        Ok(d) => d,
        Err(e) => {
            report.note = Some(format!("duel setup: {e}"));
            return report;
        }
    };
    let world = Arc::new(SceneWorld::build(&scene));
    let nav = Arc::new(NavMesh::build(&scene, &world, &NavConfig::default()));
    let range = cfg.range.clamp(2.0, 54.0);
    let target_mark = BOT_MARK + Vec3::X * range;
    let config = MatchConfig { hitboxes, ..Default::default() };
    let mut m = Match::new(scene, world.clone(), Default::default(), setup.clone(), config, classes);
    let dt = m.dt();
    // One soldier a team: team 1's is soldier 0.
    let (bot, target) =
        if bot_team == TeamId::ONE { (SoldierId(0), SoldierId(1)) } else { (SoldierId(1), SoldierId(0)) };
    let class = m.classes()[m.soldier(bot).expect("bot").class].clone();
    let target_spec = m.classes()[m.soldier(target).expect("target").class].clone();
    let target_health = target_spec.soldier.health;
    report.shooter_class = class.class.clone();
    report.target_class = target_spec.class.clone();
    report.bot_team = bot_team.0;
    report.rig_hitboxes = hitboxes == HitboxMode::Rig;
    let mut agents = DuelAgents {
        brains: None,
        bot,
        target,
        bot_input: SoldierInput::default(),
        target_input: SoldierInput::default(),
        fight: false,
        shadow: None,
        kicks: Vec::new(),
        since_shot: f32::INFINITY,
        recoil: class.weapon.recoil.clone(),
    };
    let mut rng = battle_sim::rng::SimRng::stream(cfg.seed, battle_sim::rng::tag::MATCH, 77);

    // Spawn both and find out whether the match fires rifles itself.
    let mut match_bolts = false;
    for k in 0..240 {
        let alive = m.soldier(bot).is_some_and(|s| s.is_alive());
        agents.bot_input =
            SoldierInput { fire: alive && k > 30 && k < 40, look: Vec2::new(0.0, 2.0), ..Default::default() };
        let events = m.step(&mut agents);
        match_bolts |= events.iter().any(|e| matches!(e, MatchEvent::Shot { soldier, .. } if *soldier == bot));
    }
    report.match_bolts = match_bolts;
    let fight = cfg.target == DuelTarget::Fight;
    if fight && (!match_bolts || cfg.era.is_none()) {
        report.note = Some("a fight needs a Clone Wars duel with the match's own bolts".into());
        return report;
    }
    agents.fight = fight;

    let bot_view = |offset: Vec2| {
        let base = angles_to(BOT_MARK + Vec3::Y * 1.8, target_mark + Vec3::Y * 1.2);
        Vec2::new(wrap180(base.x + offset.x).rem_euclid(360.0), base.y + offset.y)
    };
    let target_view = angles_to(target_mark, BOT_MARK);
    // A fighting target holds an angle a few degrees off the bot, as the
    // bot does off it.
    let fight_view = |offset: Vec2| {
        let base = angles_to(target_mark + Vec3::Y * 1.8, BOT_MARK + Vec3::Y * 1.2);
        Vec2::new(wrap180(base.x + offset.x).rem_euclid(360.0), base.y + offset.y)
    };
    let (mut ttk, mut reactions, mut notices, mut firsts) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut bolts: Vec<Bolt> = Vec::new();
    // The shipped overrides, as the lab and the app use them.
    let profile_path = Some(crate::profile::default_path());
    let mut offsets: Vec<Vec2> = Vec::new();
    for trial in 0..cfg.trials {
        // Walk both back to their marks.
        let a = rng.range(0.0, std::f32::consts::TAU);
        let offset = Vec2::new(a.cos(), a.sin() * 0.5) * rng.range(2.0, 8.0);
        let target_view = if fight {
            let a = rng.range(0.0, std::f32::consts::TAU);
            fight_view(Vec2::new(a.cos(), a.sin() * 0.5) * rng.range(2.0, 8.0))
        } else {
            target_view
        };
        agents.brains = None;
        agents.shadow = None;
        // A soldier the last trial killed (it would respawn at its post) or
        // left far from its mark is put back on it; both start healthy.
        for (id, mark, view) in [(bot, BOT_MARK, bot_view(offset)), (target, target_mark, target_view)] {
            let s = m.soldier(id).expect("soldier");
            if !s.is_alive() || s.mover.feet.distance(mark) > 3.0 {
                m.debug_place(id, mark, view.x, view.y);
            }
            if let Some(s) = m.debug_soldier_mut(id) {
                s.health = s.max_health;
            }
        }
        let mut ready = false;
        for _ in 0..(RESET_TIME / dt) as u32 {
            // A Clone Wars soldier killed by a bolt still in flight after
            // the trial respawns at its post, maybe behind a wall: put it
            // back on its mark. (The GCW duel keeps its old behaviour.)
            if cfg.era.is_some() {
                for (id, mark, view) in [(bot, BOT_MARK, bot_view(offset)), (target, target_mark, target_view)] {
                    if m.soldier(id).is_some_and(|s| s.is_alive() && s.mover.feet.distance(mark) > 3.0) {
                        m.debug_place(id, mark, view.x, view.y);
                    }
                }
            }
            let b_alive = m.soldier(bot).is_some_and(|s| s.is_alive());
            let t_alive = m.soldier(target).is_some_and(|s| s.is_alive());
            let (bi, bs) = if b_alive { walk_to(&m, bot, BOT_MARK, bot_view(offset)) } else { Default::default() };
            let (ti, ts) = if t_alive { walk_to(&m, target, target_mark, target_view) } else { Default::default() };
            let clip_low = m.soldier(bot).is_some_and(|s| s.gun.clip < class.weapon.clip);
            agents.bot_input = SoldierInput { reload_pressed: match_bolts && clip_low, ..bi };
            let target_low = fight && m.soldier(target).is_some_and(|s| s.gun.clip < target_spec.weapon.clip);
            agents.target_input = SoldierInput { reload_pressed: target_low, ..ti };
            if bs && ts && b_alive && t_alive {
                ready = true;
                break;
            }
            m.step(&mut agents);
        }
        if !ready {
            report.note = Some(format!("trial {trial}: the soldiers did not reach their marks"));
            break;
        }
        // Clone Wars duels start every trial with a fresh rifle of its own
        // random stream: a full clip and reserve (over many trials the bot
        // would otherwise empty its reserve and stop firing), no bloom or
        // sights carried over from the last trial, and spread draws that
        // do not repeat (a soldier put back after a death gets the same
        // weapon seed every time, so the loser of each trial replayed one
        // spread sequence and the trials of a series were not
        // independent). (The GCW duel keeps its old behaviour.)
        if cfg.era.is_some() {
            for (side, id, spec) in [(0u64, bot, &class), (1, target, &target_spec)] {
                if (id == bot || fight)
                    && let Some(s) = m.debug_soldier_mut(id)
                {
                    let seed = SimRng::stream(cfg.seed, tag::WEAPON, (u64::from(trial) << 1) | side).next_u64();
                    s.gun = WeaponState::new(&spec.weapon, seed);
                }
            }
        }

        // The trial.
        let settings = AiSettings {
            difficulty: [cfg.difficulty; 2],
            seed: cfg.seed ^ (u64::from(trial) << 20),
            profile_path: profile_path.clone(),
        };
        let mut brains = Brains::new(&m.view(), nav.clone(), settings);
        brains.mode = Mode::Duel;
        let mut gun = WeaponState::new(&class.weapon, rng.next_u64());
        if !match_bolts {
            let s = m.soldier(bot).expect("bot");
            agents.shadow =
                Some(Aim { yaw: s.aim.view_yaw(), pitch: s.aim.view_pitch(), recoil: Vec2::ZERO, shake: Vec2::ZERO });
            agents.kicks.clear();
            agents.since_shot = f32::INFINITY;
            brains.guns = vec![(bot, gun.clone())];
        }
        agents.brains = Some(brains);
        bolts.clear();
        let start = m.time();
        let mut health = target_health;
        let mut first_shot: Option<f32> = None;
        let mut spotted = false;
        let mut killed = None;
        let mut lost = false;
        let mut strafe_sign = if rng.chance(0.5) { 1.0 } else { -1.0 };
        let mut next_flip = start + 0.3;
        let mut run_dir = if rng.chance(0.5) { 1.0f32 } else { -1.0 };
        let mut notes = Vec::new();
        let mut shots = 0u32;
        let mut hits = 0u32;
        let mut heads = 0u32;
        let mut damage = 0.0f32;
        while m.time() - start < TRIAL_TIME {
            let now = m.time();
            // The target's script.
            let ts = m.soldier(target).expect("target");
            agents.target_input = match cfg.target {
                DuelTarget::Still | DuelTarget::Fight => {
                    SoldierInput { look: look_to(ts, target_view), ..Default::default() }
                }
                DuelTarget::Strafe => {
                    if now >= next_flip {
                        strafe_sign = -strafe_sign;
                        next_flip = now + 0.6;
                    }
                    SoldierInput {
                        wish: Vec2::new(strafe_sign, 0.0),
                        look: look_to(ts, target_view),
                        ..Default::default()
                    }
                }
                DuelTarget::Run => {
                    let z = ts.mover.feet.z;
                    if (run_dir > 0.0 && z > RUN_Z[1]) || (run_dir < 0.0 && z < RUN_Z[0]) {
                        run_dir = -run_dir;
                    }
                    let yaw = if run_dir > 0.0 { 180.0 } else { 0.0 };
                    SoldierInput { wish: Vec2::Y, look: look_to(ts, Vec2::new(yaw, 0.0)), ..Default::default() }
                }
            };
            // The duel's rifle: last tick's trigger, shots from where the view ended.
            if !match_bolts {
                let s = m.soldier(bot).expect("bot");
                let winput = WeaponInput {
                    trigger: s.input.fire,
                    ads: s.input.ads,
                    reload: s.input.reload_pressed,
                    sprinting: s.mover.sprinting,
                    blocked: false,
                    speed_frac: s.mover.speed() / class.movement.run_speed,
                    airborne: !s.mover.grounded,
                    crouched: s.mover.crouched,
                };
                let ev = gun.tick(&winput, &class.weapon, dt);
                for shot in &ev.shots {
                    let dir = shot_dir(s.aim.view_yaw(), s.aim.view_pitch(), shot.spread);
                    offsets.push(view_offset(s, m.soldier(target).expect("target"), class.bolt.speed));
                    let mut b = Bolt::new(s.eye(), dir, class.bolt.speed, class.bolt.max_range);
                    // Shots left during the last tick: catch up their age.
                    let _ = b.step(shot.age, &*world, std::iter::empty::<(SoldierId, &[battle_sim::hitbox::Hitbox])>());
                    bolts.push(b);
                    agents.kicks.push(shot.kick);
                    first_shot.get_or_insert(now - dt);
                    shots += 1;
                }
                agents.since_shot = gun.since_shot;
                if let Some(b) = &mut agents.brains {
                    b.guns = vec![(bot, gun.clone())];
                }
                let t = m.soldier(target).expect("target");
                let boxes = &t.hitboxes[..];
                bolts.retain_mut(|b| match b.step(dt, &*world, [(target, boxes)]) {
                    BoltStep::Flying => true,
                    BoltStep::Target { zone, distance, .. } => {
                        hits += 1;
                        heads += u32::from(zone == Zone::Head);
                        let dealt = damage_taken(&class.damage, &target_spec.taken, zone, distance);
                        damage += dealt.min(health.max(0.0));
                        health -= dealt;
                        false
                    }
                    _ => false,
                });
                if health <= 0.0 {
                    killed = Some(now);
                    break;
                }
            }
            if m.outcome().is_some() {
                report.note = Some(format!("trial {trial}: the match ended ({:?})", m.outcome()));
                break;
            }
            let events = m.step(&mut agents);
            if match_bolts {
                for e in events {
                    match e {
                        MatchEvent::Shot { soldier, .. } if *soldier == bot => {
                            shots += 1;
                            first_shot.get_or_insert(now);
                        }
                        MatchEvent::Damaged { shooter, zone, killed: k, amount, .. } if *shooter == bot => {
                            hits += 1;
                            heads += u32::from(*zone == Zone::Head);
                            damage += amount.min(health.max(0.0));
                            health -= amount;
                            if *k {
                                killed = Some(now);
                            }
                        }
                        MatchEvent::Damaged { shooter, killed: true, .. } if fight && *shooter == target => {
                            lost = true;
                        }
                        _ => {}
                    }
                }
                if killed.is_some() || lost {
                    break;
                }
            }
            if let Some(b) = &mut agents.brains {
                b.drain_notes(&mut notes);
            }
            for n in notes.drain(..) {
                match n {
                    AgentNote::Spotted { .. } if !spotted => {
                        spotted = true;
                        notices.push(m.time() - start);
                    }
                    AgentNote::Reacted { seconds, .. } => reactions.push(seconds),
                    _ => {}
                }
            }
        }
        if m.outcome().is_some() {
            break;
        }
        // Bolts still flying when the trial ends are not counted.
        if !match_bolts {
            shots -= bolts.len() as u32;
        }
        report.shots += shots;
        report.hits += hits;
        report.headshots += heads;
        report.damage += damage;
        report.losses += u32::from(lost && killed.is_none());
        if let Some(f) = first_shot {
            firsts.push(f - start);
            if let Some(k) = killed {
                ttk.push(k - f);
                report.kills += 1;
            }
        }
    }
    agents.brains = None;
    if !offsets.is_empty() {
        let n = offsets.len() as f32;
        let mean = offsets.iter().sum::<Vec2>() / n;
        report.offset_mean = mean;
        report.offset_sd = (offsets.iter().map(|o| (*o - mean) * (*o - mean)).sum::<Vec2>() / n).map(f32::sqrt);
    }
    report.time_to_kill = median(&mut ttk);
    report.reaction = median(&mut reactions);
    report.notice = median(&mut notices);
    report.first_shot = median(&mut firsts);
    report
}

/// Where the view pointed at a shot relative to where the target's chest
/// would be when the bolt arrived, degrees: x behind the target's motion
/// (to the right of a still target), y up.
fn view_offset(s: &battle_sim::Soldier, t: &battle_sim::Soldier, bolt_speed: f32) -> Vec2 {
    let d = t.chest().distance(s.eye());
    let future = t.chest() + t.mover.velocity * (d / bolt_speed.max(1.0));
    let want = angles_to(s.eye(), future);
    let off = angle_delta(Vec2::new(s.aim.view_yaw(), s.aim.view_pitch()), want);
    // Yaw grows to the left: a positive yaw offset is left of the target.
    let right = wish_in_view(t.mover.velocity.normalize_or_zero(), want.x).x;
    let behind = if right.abs() > 0.3 { off.x * right.signum() } else { -off.x };
    Vec2::new(behind, off.y)
}

/// The look input that turns a soldier's view to `view`.
fn look_to(s: &battle_sim::Soldier, view: Vec2) -> Vec2 {
    let d = angle_delta(view, Vec2::new(s.aim.view_yaw(), s.aim.view_pitch()));
    Vec2::new(-d.x, d.y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_duel_runs_and_scores() {
        let r = run_duel(&DuelConfig::gcw(Difficulty::Normal, 25.0, DuelTarget::Still, 4, 1));
        assert!(r.note.is_none(), "{:?}", r.note);
        assert_eq!(
            (r.shooter_class.as_str(), r.target_class.as_str(), r.bot_team),
            ("imp_inf_rifleman", "all_inf_rifleman", 1)
        );
        assert!(r.shots > 10 && r.hits > 0, "{r:?}");
        assert!(r.kills >= 3, "{r:?}");
        assert!(r.reaction > 0.05 && r.reaction < 1.5, "{r:?}");
    }

    /// Clone Wars duels find their classes by team: the bot plays the
    /// shooter's class on its side's team (a B1 on the CIS, team 2), the
    /// target the other's; a pair on one side is refused.
    #[test]
    fn a_clone_wars_duel_finds_its_classes_by_team() {
        let cw = |shooter: &str, target: &str| DuelConfig {
            era: Era::named("cw"),
            shooter_class: Some(shooter.into()),
            target_class: Some(target.into()),
            ..DuelConfig::gcw(Difficulty::Normal, 20.0, DuelTarget::Still, 2, 1)
        };
        let r = run_duel(&cw("cis_inf_marine", "rep_inf_ep3_rifleman"));
        assert!(r.note.is_none(), "{:?}", r.note);
        assert_eq!(
            (r.shooter_class.as_str(), r.target_class.as_str(), r.bot_team),
            ("cis_inf_marine", "rep_inf_ep3_rifleman", 2)
        );
        assert!(r.shots > 0 && r.hits > 0, "the B1 fires and hits: {r:?}");
        let r = run_duel(&cw("rep_inf_ep3_rifleman", "cis_inf_rifleman"));
        assert!(r.note.is_none(), "{:?}", r.note);
        assert_eq!((r.target_class.as_str(), r.bot_team), ("cis_inf_rifleman", 1));
        assert!(!r.rig_hitboxes, "no rigs passed: mannequin hitboxes");
        assert!(r.shots > 0, "{r:?}");
        let r = run_duel(&cw("cis_inf_marine", "cis_inf_rifleman"));
        assert!(r.note.as_deref().is_some_and(|n| n.contains("same side")), "{:?}", r.note);
    }

    /// A fight (gate C9): the target is a bot too and shoots back, so every
    /// trial ends with one of them dead or at the time limit; the GCW duel
    /// refuses it.
    #[test]
    fn a_clone_wars_fight_counts_both_sides() {
        let cfg = DuelConfig {
            era: Era::named("cw"),
            shooter_class: Some("rep_inf_ep3_rifleman".into()),
            target_class: Some("cis_inf_marine".into()),
            ..DuelConfig::gcw(Difficulty::Normal, 20.0, DuelTarget::Fight, 6, 1)
        };
        let r = run_duel(&cfg);
        assert!(r.note.is_none(), "{:?}", r.note);
        assert!(r.kills + r.losses > 0 && r.kills + r.losses <= r.trials, "{r:?}");
        assert!(r.kills == 0 || r.damage_per_shot() > 0.0, "a kill deals damage: {r:?}");
        let r = run_duel(&DuelConfig::gcw(Difficulty::Normal, 20.0, DuelTarget::Fight, 2, 1));
        assert!(r.note.is_some(), "the GCW duel has no fight");
    }

    /// The duel table (run with `cargo test --release -p battle-ai duel_table -- --ignored --nocapture`).
    #[test]
    #[ignore = "slow: prints the duel table"]
    fn duel_table() {
        let trials = std::env::var("DUEL_TRIALS").ok().and_then(|v| v.parse().ok()).unwrap_or(200);
        for d in Difficulty::ALL {
            for target in [DuelTarget::Still, DuelTarget::Strafe, DuelTarget::Run] {
                let r = run_duel(&DuelConfig::gcw(d, 25.0, target, trials, 1));
                println!(
                    "{d:>6} {target:?}: accuracy {:.1}% ({}/{}), ttk {:.2} s, reaction {:.3} s, notice {:.2} s, \
                     first shot {:.2} s, kills {}/{}, offset {:.2}/{:.2} deg sd {:.2}/{:.2}",
                    r.accuracy() * 100.0,
                    r.hits,
                    r.shots,
                    r.time_to_kill,
                    r.reaction,
                    r.notice,
                    r.first_shot,
                    r.kills,
                    r.trials,
                    r.offset_mean.x,
                    r.offset_mean.y,
                    r.offset_sd.x,
                    r.offset_sd.y
                );
            }
        }
    }
}
