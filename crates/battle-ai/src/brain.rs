//! One bot's brain: utility goals with hysteresis over a small action
//! machine, and the fight layer (target choice, reaction, aim, trigger,
//! fight movement) on top of any action. Reads only the bot's own
//! [`Perception`], its team's view and public match state.
//!
//! R1 (`docs/design/reactive-bots.md`) adds a hard layer before the
//! utility goals: the **contact reaction** ([`Goal::React`]). Shot at, a
//! bot keeps doing what it did for its `startle`, finishes the burst it is
//! firing at the shooter when it was already in that duel, then (with
//! `react_chance`) moves to the nearest spot that hides it from the
//! shooter's estimated direction, sprinting when it is over 4 m away; with
//! no cover it fights where it stands (strafing or crouched) or steps
//! across the line. Moving to a new position **displaces**: no stop to
//! shoot, no trigger, until it arrives (an enemy in sight within 8 m is
//! still fought). In cover it ducks, peeks soon (`first_peek`), and leaves
//! after its hold time unless still shot at, in danger or ordered to stay.
//! Friends' hits, deaths and callouts alert a bot: it turns to the
//! estimate and gets eyes on it or takes cover ([`Goal::EyesOn`]); a bot
//! that only saw a friend hit fights an enemy it sees instead of hiding.
//!
//! S3 (`docs/design/s3-classes.md` section 3) hangs its behaviour on hooks
//! here, one child module per build module, so none of them edits this
//! file: [`support`] (revive, repair, downed bots, the finishing rule),
//! [`arms`] (slots, rockets, grenades, evading, sniper overwatch, packs)
//! and [`orders`] (the human's fireteam orders). Each keeps its per-bot
//! state in a field of [`Bot`] and its numbers in a sub-profile.

pub mod arms;
pub mod orders;
pub mod support;

use battle_nav::{FollowStatus, Follower, NavMesh, Neighbor, PathRequest, Shortest, SpeedMode, SteerAgent};
use battle_sim::agents::AgentNote;
use battle_sim::classes::ClassSpec;
use battle_sim::collide::CollisionWorld;
use battle_sim::events::MatchEvent;
use battle_sim::rng::SimRng;
use battle_sim::weapon::{WeaponInput, WeaponState, recoil_kick};
use battle_sim::{Difficulty, MatchView, PostId, SceneWorld, Soldier, SoldierId, SoldierInput, TeamId};
use glam::{Vec2, Vec3};

use battle_sim::agents::CalloutKind;

use crate::aim::{AimModel, ErrorInputs, aim_point, screen_omega};
use crate::perception::{Contact, Level, Perception, SightResult, Source};
use crate::profile::BotProfile;
use crate::squad::{MemberOrder, SquadOrder};
use crate::tactics::{Evaluation, ExposureCache, Purpose, STAND_EYE, Spot, Tactical, evaluate, hides, hides_fan};
use crate::util::{
    angle_between, angle_delta, angles_to, flat, flat_dist, in_region, lognormal, post_centre, random_point_in_region,
    segment_distance, view_right, wish_in_view,
};

/// Torso radius used for the trigger gate, metres.
const TORSO_RADIUS: f32 = 0.2;
/// Hysteresis bonus of the current goal.
const HYSTERESIS: f32 = 0.15;
/// Minimum commitment to a goal, seconds (unless damaged).
const COMMITMENT: f32 = 0.8;
/// A lost target is tracked (predicted) this long before it is dropped.
const TRACK_LOST: f32 = 1.5;
/// A shot needs a free line for this share of the distance to its aim point.
const LINE_OF_FIRE: f32 = 0.85;
/// The take-cover goal ends after this long without a visible enemy, a
/// near miss or a shot of its own, seconds...
const COVER_CALM: f32 = 2.5;
/// ...and after this long in any case once the fight paused for a second.
const COVER_MAX: f32 = 7.0;
/// A contact reaction lasts at most this long, seconds.
const REACT_MAX: f32 = 4.0;
/// A new reaction within this of the last needs a new direction, seconds...
const REACT_AGAIN: f32 = 1.5;
/// ...more than this many degrees from the last.
const REACT_SECTOR: f32 = 60.0;
/// An enemy in sight this close is fought, not run from, metres.
const POINT_BLANK: f32 = 8.0;
/// A bot hit in a duel moves to cover only this close, metres.
const DUEL_STEP: f32 = 4.0;
/// A hit bot is in a duel with its target when its aim error is under this
/// many fire gates.
const DUEL_AIM: f32 = 2.0;
/// In a duel, a burst starting this soon after the hit is fired first, seconds.
const DUEL_WAIT: f32 = 0.5;
/// A peek stays up to this much longer while the aim error is under this
/// many fire gates (seconds, ratio).
const PEEK_GRACE: f32 = 0.8;
const PEEK_AIM_RATIO: f32 = 3.0;
/// A peek may look at a point this far beside the threat estimate, metres.
const PEEK_SLACK: f32 = 2.0;
/// The peek side of a step out of the spot to a point that sees the threat.
const STEP_OUT: i8 = 2;
/// A peek that does not see its threat yet goes on this many times as far
/// from the spot as its peek point.
const PEEK_LEAN: f32 = 1.6;
/// A peek moves on until a point this far behind its chest is in view, metres.
const PEEK_CLEAR: f32 = 0.25;
/// How far a step out may go from the spot, metres.
const STEP_OUT_RANGE: [f32; 3] = [1.2, 2.0, 2.8];
/// A reaction's move counts as arrived this close to its spot, metres.
const ARRIVED: f32 = 1.5;
/// A reaction's path to cover may be at most this many times the straight
/// distance (plus 3 m): a spot just behind a wall may be a long way round.
const REACT_DETOUR: f32 = 2.0;
/// Without cover, a visible shooter this close is fought strafing, metres.
const JIGGLE_RANGE: f32 = 15.0;
/// Bots aim at a target's head only when a head hit on it does at least
/// this many times a torso hit (`clone-wars.md` 7.1): a DC-15A on a clone
/// or a B1 (2.5), never on a B2 (1.25) or with an E-5 (1.35).
pub const HEAD_WORTH_MIN: f32 = 1.5;
/// A lost target is kept this long while reacting or in cover (the first
/// peek starts on it), seconds.
const TRACK_LOST_COVER: f32 = 4.0;
/// An alert from a friend's misfortune makes the bot act on it when the
/// friend or the estimate is within this, metres.
const ALLY_ACT_RANGE: f32 = 30.0;
/// What a friend's alert (eyes on or cover) scores for its 4 s: above the
/// objective even when leapfrogging toward it.
const ALLY_ALERT_SCORE: f32 = 0.8;

/// How much more a head hit from a bot of class `shooter` does on soldier
/// `target` than a torso hit ([`ClassSpec::head_worth`]). The target's
/// class comes from the roster (public, like its model); 0 for a soldier
/// not in it.
pub fn head_worth(view: &MatchView<'_>, shooter: &ClassSpec, target: SoldierId) -> f32 {
    view.roster()
        .nth(target.index())
        .filter(|r| r.id == target)
        .and_then(|r| view.classes().get(r.class))
        .map_or(0.0, |c| c.head_worth(&shooter.damage))
}

/// The range within which bots aim at soldier `target`'s head, metres: its
/// class's `head_aim_range` (the B1's: its small head is worth a tap only
/// up close), infinite for a class without one or a soldier not in the
/// roster. The shooter's rifle `head_range` applies as well.
pub fn head_aim_range(view: &MatchView<'_>, target: SoldierId) -> f32 {
    view.roster()
        .nth(target.index())
        .filter(|r| r.id == target)
        .and_then(|r| view.classes().get(r.class))
        .map_or(f32::INFINITY, |c| c.head_aim_range)
}

/// True when the bot's team is losing tickets to posts (public) and its
/// squad is attacking a post: it presses (shorter cover, holds farther out).
fn pressing(ctx: &Ctx<'_, '_>, team: TeamId) -> bool {
    matches!(ctx.squad_order, SquadOrder::Attack(_)) && ctx.view.conquest().bleeding[team.slot()]
}

/// A bot this close to its post's centre (or inside its region) holds the
/// post instead of taking cover for a friend's alert, metres.
const POST_HOLD: f32 = 20.0;
/// Paths avoid the line of the last shooter's estimate this long, seconds.
const AVOID_SHOOTER: f32 = 10.0;
/// Cover spells this long apart belong to different fights, seconds.
const FIGHT_GAP: f32 = 15.0;
/// Suppression in cover from one bolt striking beside the bot (a near miss is 0.25).
const IMPACT_SUPPRESSION: f32 = 0.15;
/// A pin lasts while the suppression landed in cover stays over this.
const PIN_HOLD: f32 = 0.25;
/// Suppression landed in cover wears off at this rate, per second.
const PIN_DECAY: f32 = 0.5;
/// A drill's peek from cover fires at a named contact this recent, seconds.
const PEEK_FIRE_AGE: f32 = 2.5;
/// A friend in the line of fire this long makes the bot step out of it, seconds.
const FRIEND_BLOCK: f32 = 0.3;
/// Suppression without a line of fire is given up after this long, seconds.
const SUPPRESS_BLIND: f32 = 1.0;
/// Path searches failing running from one spot (the start off the
/// navigation data) before the bot counts as trapped and warps out.
const TRAPPED_FAILURES: u8 = 3;
/// How far a trapped bot looks for walkable floor to warp to, metres.
const TRAPPED_RADIUS: f32 = 12.0;
/// Longest straight walk out of a trap, seconds.
const ESCAPE_TIME: f32 = 4.0;
/// Paths avoid the sight of threats within this of either end, metres.
const TACTICAL_RANGE: f32 = 60.0;

/// What a bot is trying to do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Goal {
    Idle,
    Capture(PostId),
    Defend(PostId),
    Engage(SoldierId),
    TakeCover,
    Retreat,
    Reload,
    Investigate(Vec3),
    Flank,
    Suppress(Vec3),
    Regroup(Vec3),
    /// The contact reaction (a hard layer, see the module docs).
    React,
    /// Step to where the bot can see a threat estimate a friend's
    /// misfortune gave it, and watch it.
    EyesOn(Vec3),
    /// S3: revive this downed friend (`support`; Downed sides only).
    Revive(SoldierId),
    /// S3: repair this droid with the beam (`support`; repair classes only).
    Repair(SoldierId),
    /// S3: hold this point (`orders`: the human's Hold order).
    Hold(Vec3),
    /// S3: watch the objective's approaches from this spot (`arms`: snipers).
    Overwatch(Vec3),
    /// S3: get away from a grenade there (`arms`; a hard layer before React).
    Evade(Vec3),
    /// S3: walk to this friendly pack and pick it up (`arms`).
    Resupply(u32),
}

impl Goal {
    fn kind(&self) -> u8 {
        match self {
            Goal::Idle => 0,
            Goal::Capture(_) => 1,
            Goal::Defend(_) => 2,
            Goal::Engage(_) => 3,
            Goal::TakeCover => 4,
            Goal::Retreat => 5,
            Goal::Reload => 6,
            Goal::Investigate(_) => 7,
            Goal::Flank => 8,
            Goal::Suppress(_) => 9,
            Goal::Regroup(_) => 10,
            Goal::React => 11,
            Goal::EyesOn(_) => 12,
            Goal::Revive(_) => 13,
            Goal::Repair(_) => 14,
            Goal::Hold(_) => 15,
            Goal::Overwatch(_) => 16,
            Goal::Evade(_) => 17,
            Goal::Resupply(_) => 18,
        }
    }

    /// Same goal for hysteresis (positions may move).
    fn same(&self, o: &Goal) -> bool {
        match (self, o) {
            (Goal::Capture(a), Goal::Capture(b)) | (Goal::Defend(a), Goal::Defend(b)) => a == b,
            (Goal::Engage(a), Goal::Engage(b))
            | (Goal::Revive(a), Goal::Revive(b))
            | (Goal::Repair(a), Goal::Repair(b)) => a == b,
            (Goal::Resupply(a), Goal::Resupply(b)) => a == b,
            _ => self.kind() == o.kind(),
        }
    }

    /// The goal's kind as a fixed name (`capture`, `take cover`...), for the lab.
    pub fn name(&self) -> &'static str {
        match self {
            Goal::Idle => "idle",
            Goal::Capture(_) => "capture",
            Goal::Defend(_) => "defend",
            Goal::Engage(_) => "engage",
            Goal::TakeCover => "take cover",
            Goal::Retreat => "retreat",
            Goal::Reload => "reload",
            Goal::Investigate(_) => "investigate",
            Goal::Flank => "flank",
            Goal::Suppress(_) => "suppress",
            Goal::Regroup(_) => "regroup",
            Goal::React => "react",
            Goal::EyesOn(_) => "eyes on",
            Goal::Revive(_) => "revive",
            Goal::Repair(_) => "repair",
            Goal::Hold(_) => "hold",
            Goal::Overwatch(_) => "overwatch",
            Goal::Evade(_) => "evade",
            Goal::Resupply(_) => "resupply",
        }
    }

    /// A short name for debug output (`capture cp3`), with the posts' names.
    pub fn label(&self, posts: &[String]) -> String {
        let post = |p: &PostId| posts.get(p.index()).cloned().unwrap_or_else(|| "?".to_string());
        match self {
            Goal::Idle => "idle".into(),
            Goal::Capture(p) => format!("capture {}", post(p)),
            Goal::Defend(p) => format!("defend {}", post(p)),
            Goal::Engage(t) => format!("engage {}", t.0),
            Goal::TakeCover => "take cover".into(),
            Goal::Retreat => "retreat".into(),
            Goal::Reload => "reload".into(),
            Goal::Investigate(_) => "investigate".into(),
            Goal::Flank => "flank".into(),
            Goal::Suppress(_) => "suppress".into(),
            Goal::Regroup(_) => "regroup".into(),
            Goal::React => "react".into(),
            Goal::EyesOn(_) => "eyes on".into(),
            Goal::Revive(t) => format!("revive {}", t.0),
            Goal::Repair(t) => format!("repair {}", t.0),
            Goal::Hold(_) => "hold".into(),
            Goal::Overwatch(_) => "overwatch".into(),
            Goal::Evade(_) => "evade".into(),
            Goal::Resupply(_) => "resupply".into(),
        }
    }
}

/// A contact reaction in progress.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ReactState {
    since: f32,
    /// The startle ends then.
    act_at: f32,
    /// Finishing the burst at the shooter (the duel rule) until at most then.
    duel_until: f32,
    /// A burst was seen during the duel wait.
    burst_seen: bool,
    /// Where the threat seems to be.
    threat: Vec3,
    /// The bot knows the shooter (it is in sight or was a moment ago).
    known: bool,
    /// The startle is over and the move chosen.
    acted: bool,
    /// It was in a duel with the shooter when hit: it fights on from where
    /// it stands unless cover is a short step away.
    duel: bool,
    /// No cover: stepping across the threat's line until then.
    sidestep_until: f32,
}

/// What an alert from a friend asks of the bot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AllyRole {
    /// Turn and watch (too far, or already in a line to it).
    Watch,
    /// Step out to get eyes on the threat.
    EyesOn,
    /// Take cover from it.
    Cover,
}

/// An alert from a friend's hit, death or callout.
#[derive(Debug, Clone, Copy, PartialEq)]
struct AllyAlert {
    /// The threat estimate (or where the friend was).
    point: Vec3,
    role: AllyRole,
    until: f32,
}

/// The action machine.
#[derive(Debug, Clone)]
pub enum Action {
    Idle,
    Goto {
        follower: Follower,
        dest: Vec3,
        sprint: bool,
    },
    Hold {
        until: f32,
        crouch: bool,
    },
    /// Side -1 left, +1 right, 0 over the top.
    Peek {
        side: i8,
        until: f32,
        pos: Vec3,
    },
    Duck {
        until: f32,
    },
    Turn {
        yaw: f32,
        until: f32,
    },
    /// S3: kneel at a downed friend or face a droid and hold interact.
    Interact {
        target: SoldierId,
    },
    /// S3: a grenade cooking in hand, thrown at `release_at`.
    Throw {
        release_at: f32,
    },
}

impl Action {
    /// The action's kind as a fixed name, for the lab.
    pub fn name(&self) -> &'static str {
        match self {
            Action::Idle => "idle",
            Action::Goto { .. } => "goto",
            Action::Hold { .. } => "hold",
            Action::Peek { .. } => "peek",
            Action::Duck { .. } => "duck",
            Action::Turn { .. } => "turn",
            Action::Interact { .. } => "interact",
            Action::Throw { .. } => "throw",
        }
    }

    pub fn label(&self) -> String {
        match self {
            Action::Idle => "idle".into(),
            Action::Goto { .. } => "goto".into(),
            Action::Hold { .. } => "hold".into(),
            Action::Peek { side, .. } => match *side {
                -1 => "peek left".into(),
                1 => "peek right".into(),
                STEP_OUT => "step out".into(),
                _ => "peek over".into(),
            },
            Action::Duck { .. } => "duck".into(),
            Action::Turn { .. } => "turn".into(),
            Action::Interact { .. } => "interact".into(),
            Action::Throw { .. } => "throw".into(),
        }
    }
}

/// How a bot is run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Match,
    /// Aim duels: stand and fight, no goals, no movement.
    Duel,
}

/// What every brain reads this tick.
pub struct Ctx<'a, 'v> {
    pub view: &'a MatchView<'v>,
    pub nav: &'a NavMesh,
    pub profile: &'a BotProfile,
    /// The bot's squad order (from the commander).
    pub squad_order: SquadOrder,
    /// The squad's order to this bot.
    pub order: &'a MemberOrder,
    /// The squad leader.
    pub leader: Option<SoldierId>,
    /// Positions claimed by other bots of the team.
    pub claims: &'a [(SoldierId, Vec3)],
    pub mode: Mode,
    /// Replaces the bot's rifle state (duels without simulated weapons).
    pub gun: Option<&'a WeaponState>,
    /// A post changed hands last tick.
    pub post_event: bool,
    // S3 (one owner each, see the module docs).
    /// The team's revive claims, downed and repair targets (`support`).
    pub support: &'a crate::passes::support::TeamSupport,
    /// The team's grenades in flight and throw cooldowns (`arms`).
    pub arms: &'a crate::passes::arms::TeamArms,
    /// The human's order to this bot's squad, if it is the human's (`orders`).
    pub command: Option<&'a crate::passes::orders::SquadCommand>,
}

/// What the goal and action layers ask of the body this tick.
#[derive(Debug, Clone, Copy, Default)]
struct Body {
    /// World direction to move in (horizontal, length up to 1).
    dir: Vec3,
    speed: Option<SpeedMode>,
    crouch: bool,
    jump: bool,
    /// Where to look when not aiming at an enemy.
    face: Option<Vec3>,
    reload: bool,
    ads: bool,
    /// The fight layer may strafe and crouch.
    fight_moves: bool,
    /// Sprinting away to cover: the view follows the path, not the target.
    sprint_away: bool,
}

/// Fight-layer movement state.
#[derive(Debug, Clone, Copy, Default)]
struct FightMove {
    for_target: Option<SoldierId>,
    sign: f32,
    reverse_at: f32,
    crouch: bool,
    next_jump: f32,
}

/// Trigger and burst state.
#[derive(Debug, Clone, Copy, Default)]
struct Trigger {
    for_target: Option<SoldierId>,
    burst_left: u32,
    in_burst: bool,
    burst_started: f32,
    pause_until: f32,
    ads: bool,
    head: bool,
    /// Stops (counter-strafes) before firing in this fight.
    stop: bool,
    /// Since when the bot has been stopping to fire.
    stop_since: Option<f32>,
}

/// Stuck detection from progress, alongside the follower's own.
#[derive(Debug, Clone, Default)]
struct Stuck {
    samples: Vec<(f32, Vec3)>,
    time: f32,
    stage: u8,
    side_until: f32,
    side: f32,
}

/// Per-goal script state.
#[derive(Debug, Clone, Default)]
struct Script {
    phase: u8,
    dest: Option<Vec3>,
    until: f32,
    since: f32,
    spot: Option<Spot>,
    last_eval: f32,
    peeks: [i8; 2],
    /// Spots this goal gave up (no peek saw the threat): not picked again.
    avoid: Vec<Vec3>,
    /// Since when the bot has had no line of fire (suppression).
    blind_since: Option<f32>,
    /// Peeks toward a threat estimate no peek pose has a line to (a guess
    /// may sit inside a wall): looked at anyway, twice, before giving up.
    blind_peeks: u8,
}

/// One bot.
#[derive(Debug, Clone)]
pub struct Bot {
    pub id: SoldierId,
    pub team: TeamId,
    pub difficulty: Difficulty,
    pub squad: Option<usize>,
    pub perception: Perception,
    pub aim: AimModel,
    pub goal: Goal,
    pub action: Action,
    pub target: Option<SoldierId>,
    pub claim: Option<Vec3>,
    pub notes: Vec<AgentNote>,
    pub alive: bool,
    rng: SimRng,
    aim_rng: SimRng,
    goal_since: f32,
    next_think: f32,
    rethink: bool,
    blocked: Vec<(u8, f32)>,
    script: Script,
    react_until: f32,
    aiming: bool,
    reacquire: bool,
    lost_since: Option<f32>,
    lost: Option<(SoldierId, f32)>,
    react_note: Option<(SoldierId, f32)>,
    trigger: Trigger,
    fight: FightMove,
    last_fight: f32,
    prev_clip: Option<u32>,
    prev_crouch: bool,
    stuck: Stuck,
    /// The class's run speed as a share of the nominal run (7 m/s), at most
    /// 1: the stuck tests expect this share of their speeds (a B2 0.6).
    speed_scale: f32,
    cover_roll: Option<(f32, bool)>,
    last_desired: Vec2,
    /// Seconds of fighting without a result, decaying out of fights.
    fight_time: f32,
    /// The fight layer stops the body to shoot until then (the stuck
    /// watch does not count it).
    halt_until: f32,
    exposure: ExposureCache,
    /// The tracked aim point's angular velocity: target, rate, last angles.
    track_rate: Option<(SoldierId, Vec2, Vec2)>,
    /// The last destination no path reached, and when: not searched again
    /// for `PATH_RETRY` seconds.
    failed_path: Option<(Vec3, f32)>,
    /// The last input's trigger was pulled at a contact the bot had (the
    /// audit checks the shots it sees a tick later against this).
    fire_known: bool,
    /// Where the bot last gave a goal up as stuck (stage 3), and how many
    /// times running it did so there: goals change, the spot does not.
    stuck_spot: Option<(Vec3, u8)>,
    /// A warp out of a spot the bot cannot walk out of, for the next input.
    warp_to: Option<Vec3>,
    /// Where path searches kept failing because the start was off the
    /// navigation data, and how many times running.
    trapped: Option<(Vec3, u8)>,
    /// The contact reaction in progress.
    react: Option<ReactState>,
    /// When and toward where the last reaction started.
    last_react: Option<(f32, Vec3)>,
    /// Fighting from where it stands (the reaction roll failed) until then.
    stand_until: f32,
    /// The least time in cover after arriving (one exit rule).
    hold_until: f32,
    /// Cover spells in this fight, and when the last began.
    cover_spells: (u32, f32),
    /// Pinned in cover (no peeking) until then, the spells of it in this
    /// fight, and the suppression landed since the bot reached cover.
    pinned_until: f32,
    pinned_spells: u32,
    cover_suppression: f32,
    /// The alert from a friend.
    ally_alert: Option<AllyAlert>,
    /// Moving to a new position: no stop to shoot and no trigger.
    displacing: bool,
    /// Sprinting to cover may start this close to it (`goto` is 12 m).
    urgent: bool,
    /// The aim error over the fire gate last tick (the duel rule).
    err_ratio: f32,
    /// The contact an investigate chance was rolled for, and the roll.
    investigate_roll: Option<(Vec3, bool)>,
    /// Since when the line of fire has been blocked by a friend, and a
    /// sidestep out of it until then.
    friend_block: Option<f32>,
    unblock_until: f32,
    /// Walking straight toward walkable floor (off a wall top, out of a
    /// pocket) until then, when a warp could be seen.
    escape: Option<(Vec3, f32)>,
    /// Escape targets already tried from the current trap (the nearest
    /// floor can be out of reach, on a crate or past a rail).
    escape_tried: Vec<Vec3>,
    // S3 per-bot state, one owner each (reset with each life).
    pub support: support::SupportState,
    pub arms: arms::ArmsState,
    pub orders: orders::OrderState,
}

/// Seconds before a destination no path reached is searched for again.
const PATH_RETRY: f32 = 1.0;

/// Goals given up as stuck (stage 3) at one spot before the bot warps out
/// (stage 4).
const STUCK_SPOT_GIVE_UPS: u8 = 2;

impl Bot {
    pub fn new(id: SoldierId, team: TeamId, difficulty: Difficulty, squad: Option<usize>, seed: u64) -> Bot {
        use battle_sim::rng::tag;
        let id64 = u64::from(id.0);
        Bot {
            id,
            team,
            difficulty,
            squad,
            perception: Perception::new(SimRng::stream(seed, tag::PERCEPTION, id64)),
            aim: AimModel::default(),
            goal: Goal::Idle,
            action: Action::Idle,
            target: None,
            claim: None,
            notes: Vec::new(),
            alive: false,
            rng: SimRng::stream(seed, tag::DECISION, id64),
            aim_rng: SimRng::stream(seed, tag::AIM, id64),
            goal_since: 0.0,
            next_think: 0.0,
            rethink: true,
            blocked: Vec::new(),
            script: Script::default(),
            react_until: 0.0,
            aiming: false,
            reacquire: false,
            lost_since: None,
            lost: None,
            react_note: None,
            trigger: Trigger::default(),
            fight: FightMove::default(),
            last_fight: f32::NEG_INFINITY,
            prev_clip: None,
            prev_crouch: false,
            stuck: Stuck::default(),
            speed_scale: 1.0,
            cover_roll: None,
            last_desired: Vec2::ZERO,
            fight_time: 0.0,
            halt_until: 0.0,
            exposure: ExposureCache::default(),
            track_rate: None,
            failed_path: None,
            fire_known: false,
            stuck_spot: None,
            warp_to: None,
            trapped: None,
            escape: None,
            escape_tried: Vec::new(),
            react: None,
            last_react: None,
            stand_until: 0.0,
            hold_until: 0.0,
            cover_spells: (0, f32::NEG_INFINITY),
            pinned_until: 0.0,
            pinned_spells: 0,
            cover_suppression: 0.0,
            ally_alert: None,
            displacing: false,
            urgent: false,
            err_ratio: f32::INFINITY,
            investigate_roll: None,
            friend_block: None,
            unblock_until: 0.0,
            support: support::SupportState::default(),
            arms: arms::ArmsState::default(),
            orders: orders::OrderState::default(),
        }
    }

    /// A random index below `n` from the bot's decision stream (spawn ties).
    pub fn spawn_pick(&mut self, n: usize) -> usize {
        self.rng.below(n)
    }

    /// Still inside the reaction time for the current target.
    pub fn reacting(&self, now: f32) -> bool {
        self.target.is_some() && now < self.react_until
    }

    /// The path being followed, if any.
    pub fn path(&self) -> Vec<Vec3> {
        match &self.action {
            Action::Goto { follower, .. } => follower.path().points.iter().map(|p| p.pos).collect(),
            _ => Vec::new(),
        }
    }

    pub fn cover(&self) -> Option<Vec3> {
        self.script.spot.as_ref().map(|s| s.pos)
    }

    /// Threat level: 0 calm, 1 alert, 2 danger, 3 pinned.
    pub fn level(&self, now: f32) -> u8 {
        if self.pinned(now) {
            return 3;
        }
        self.perception.level as u8
    }

    /// Pinned in cover: no peeking, for the pin's time while fire still
    /// lands on the bot (once it stops, the bot peeks again).
    fn pinned(&self, now: f32) -> bool {
        self.goal == Goal::TakeCover
            && now < self.pinned_until
            && (self.perception.suppression >= 0.5 || self.cover_suppression >= PIN_HOLD)
    }

    /// The point a friend's alert or a recent hit points at.
    pub fn alert_point(&self) -> Option<Vec3> {
        self.ally_alert.map(|a| a.point)
    }

    fn reset_life(&mut self, now: f32) {
        self.perception.clear();
        self.aim.reset();
        self.goal = Goal::Idle;
        self.action = Action::Idle;
        self.target = None;
        self.claim = None;
        self.script = Script::default();
        self.aiming = false;
        self.lost_since = None;
        self.lost = None;
        self.react_note = None;
        self.trigger = Trigger::default();
        self.fight = FightMove::default();
        self.prev_clip = None;
        self.prev_crouch = false;
        self.stuck = Stuck::default();
        self.cover_roll = None;
        self.fight_time = 0.0;
        self.rethink = true;
        self.goal_since = now;
        self.next_think = now;
        self.react = None;
        self.last_react = None;
        self.stand_until = 0.0;
        self.hold_until = 0.0;
        self.cover_spells = (0, f32::NEG_INFINITY);
        self.pinned_until = 0.0;
        self.pinned_spells = 0;
        self.cover_suppression = 0.0;
        self.ally_alert = None;
        self.displacing = false;
        self.urgent = false;
        self.err_ratio = f32::INFINITY;
        self.investigate_roll = None;
        self.friend_block = None;
        self.unblock_until = 0.0;
        self.support = support::SupportState::default();
        self.arms = arms::ArmsState::default();
        self.orders = orders::OrderState::default();
    }

    /// Whether the trigger aims at its target's head (not its chest);
    /// `None` while it aims at nobody.
    pub fn aims_at_head(&self) -> Option<bool> {
        self.trigger.for_target.map(|_| self.trigger.head)
    }

    /// One tick: perceive, decide, act, aim and shoot.
    pub fn think(&mut self, ctx: &Ctx<'_, '_>, sight: Option<&[SightResult]>, input: &mut SoldierInput) {
        let view = ctx.view;
        let now = view.time();
        let dt = view.dt();
        let p = ctx.profile;
        let tv = view.team(self.team);
        let Some(me) = tv.get(self.id) else { return };
        if !me.is_alive() {
            if self.alive {
                self.alive = false;
                self.reset_life(now);
            }
            // T3: a downed bot calls for a medic or gives up (`support`).
            if me.is_downed() {
                support::think_downed(self, ctx, me, input);
            }
            return;
        }
        if !self.alive {
            self.alive = true;
            self.reset_life(now);
            // Stagger first decisions.
            self.next_think = now + p.think_period * (self.id.0 % 8) as f32 / 8.0;
        }
        let class = &view.classes()[me.class.min(view.classes().len().saturating_sub(1))];
        // The share of suppression that reaches this bot (droids half).
        self.perception.suppression_scale = class.suppression;
        // A class slower than the nominal run is not stuck at its own speed.
        self.speed_scale = (class.movement.run_speed / SpeedMode::Run.nominal()).min(1.0);
        self.perception.update_with(self.id, view, p, sight);
        let gun = ctx.gun.unwrap_or(&me.gun);

        self.observe_shots(me, gun, class, now, p);
        for _ in 0..self.perception.hits {
            // Droids (flinch 0) do not flinch: their aim holds when hit.
            if class.flinch > 0.0 {
                self.aim.flinch(p, &mut self.aim_rng);
            }
            self.rethink = true;
        }
        // A near miss is a reason to think again, as a hit is.
        if !self.perception.near_misses.is_empty() {
            self.rethink = true;
        }
        let spotted = std::mem::take(&mut self.perception.spotted);
        for &(t, d) in &spotted {
            self.notes.push(AgentNote::Spotted { soldier: self.id, target: t, distance: d });
            self.rethink = true;
        }
        if !spotted.is_empty() {
            self.perception.calls.push((CalloutKind::Contact, None));
        }
        self.perception.spotted = spotted;
        if self.perception.under_fire(now, 0.0) {
            self.last_fight = now;
        }
        self.cover_state(p, now, dt);
        if ctx.post_event {
            self.rethink = true;
        }

        self.select_target(me, now, p);
        if self.target.is_some() && self.perception.visible().next().is_some() {
            self.last_fight = now;
            self.fight_time += dt;
        } else {
            self.fight_time = (self.fight_time - 0.3 * dt).max(0.0);
        }

        let mut body = Body::default();
        if ctx.mode == Mode::Duel {
            self.goal = self.target.map_or(Goal::Idle, Goal::Engage);
            body.ads = self.trigger.ads;
        } else {
            self.handle_cues(ctx, me, now);
            // S3: a grenade seen or heard close by comes first (`arms`).
            arms::incoming(self, ctx, me, now);
            self.check_react(ctx, me, gun, now);
            if self.rethink || now >= self.next_think {
                self.decide(ctx, me, gun, class, now);
            }
            self.run_goal(ctx, me, gun, class, now, &mut body);
            self.run_action(ctx, me, now, dt, &mut body);
            if body.reload && self.perception.level >= Level::Alert {
                self.perception.calls.push((CalloutKind::Reloading, None));
            }
        }
        // A reaction displaces only once its own move has started (through
        // the startle the bot keeps doing what it did, firing included); an
        // enemy in sight within point blank range is fought whatever the move.
        let point_blank = self
            .perception
            .visible()
            .any(|c| c.pos.distance(me.eye()) < POINT_BLANK && c.soldier.is_some_and(|id| Some(id) == self.target));
        self.displacing = matches!(self.action, Action::Goto { .. })
            && !point_blank
            && match self.goal {
                Goal::React => self.react.is_some_and(|r| r.acted),
                Goal::Retreat | Goal::Flank => true,
                Goal::TakeCover => self.script.phase == 1,
                _ => false,
            };
        self.fight_layer(ctx, me, gun, class, now, dt, body, input);
    }

    /// Cover bookkeeping each tick: whether the bot is hidden in cover (for
    /// perception's gains), the suppression landing on it there, and pinning.
    fn cover_state(&mut self, p: &BotProfile, now: f32, dt: f32) {
        let at_spot = self.goal == Goal::TakeCover && self.script.phase == 2;
        self.perception.in_cover = at_spot
            && self.script.spot.as_ref().is_some_and(|s| s.covered)
            && !matches!(self.action, Action::Peek { .. });
        if !at_spot {
            self.cover_suppression = 0.0;
            return;
        }
        // Near misses, and bolts striking the cover beside it, pin a bot:
        // a steady stream of about three a second does within 2 to 3 s.
        let landed = (self.perception.near_misses.len() as f32 * 0.25
            + self.perception.impacts_near as f32 * IMPACT_SUPPRESSION)
            * p.suppress_gain
            * self.perception.suppression_scale;
        self.cover_suppression = (self.cover_suppression - PIN_DECAY * dt).max(0.0) + landed;
        if self.cover_suppression >= p.pinned_at && now >= self.pinned_until {
            // Each spell in the same fight is shorter, so bots never freeze.
            let base = self.rng.range(p.pinned_time[0], p.pinned_time[1].max(p.pinned_time[0]));
            self.pinned_until = now + (base / (1.0 + self.pinned_spells as f32)).max(1.5);
            self.pinned_spells += 1;
            self.cover_suppression = 2.0 * PIN_HOLD;
            if matches!(self.action, Action::Peek { .. }) {
                self.action = Action::Duck { until: self.pinned_until };
            }
        }
    }

    /// Friends' hits, deaths and callouts that reached the bot: it notes
    /// the cue, turns to it and, when near, gets eyes on it or takes cover.
    fn handle_cues(&mut self, ctx: &Ctx<'_, '_>, me: &Soldier, now: f32) {
        if self.perception.cues.is_empty() {
            return;
        }
        let eye = me.eye();
        let feet = me.mover.feet;
        let cues = std::mem::take(&mut self.perception.cues);
        for cue in &cues {
            if let Some(e) = cue.estimate {
                let dir = flat(e - eye).normalize_or(Vec3::Z);
                self.notes.push(AgentNote::Cue {
                    soldier: self.id,
                    source: cue.source,
                    eye,
                    dir,
                    about: Some(cue.about),
                });
            }
            let fighting = self.target.is_some() && self.perception.visible().next().is_some();
            if fighting || self.goal == Goal::React {
                continue;
            }
            let point = cue.estimate.unwrap_or(cue.at);
            let close = cue.at.distance(feet) <= ALLY_ACT_RANGE || point.distance(feet) <= ALLY_ACT_RANGE;
            let role = match cue.estimate {
                None => AllyRole::Watch,
                Some(_) if !close => AllyRole::Watch,
                // A line to it already: stop and watch it from here.
                Some(e) if ctx.view.world().clear_line(eye, e) => AllyRole::EyesOn,
                Some(_) if self.rng.chance(ctx.profile.eyes_on_chance) => AllyRole::EyesOn,
                Some(_) => AllyRole::Cover,
            };
            self.ally_alert = Some(AllyAlert { point, role, until: now + 4.0 });
            self.rethink = true;
        }
    }

    /// The contact reaction's trigger: a hit, two near misses within a
    /// second, or a near miss from where the bot sees nobody. (Danger from a
    /// friend's misfortune alone does not move the bot: its cue does, see
    /// [`Bot::handle_cues`].) Not again within 1.5 s from the same direction,
    /// not when the bot's cover still hides it (it ducks), not with an enemy
    /// in sight within 8 m (it fights). "Taking fire!" after a near miss is
    /// said only when the bot moves; a hit always says it (the squad drills).
    fn check_react(&mut self, ctx: &Ctx<'_, '_>, me: &Soldier, gun: &WeaponState, now: f32) {
        let p = ctx.profile;
        let eye = me.eye();
        let hit = self.perception.hits > 0;
        let misses = &self.perception.near_misses;
        let miss = !misses.is_empty() && (self.perception.near_misses_lately() >= 2 || misses.iter().any(|m| m.1));
        if !(hit || miss) {
            return;
        }
        if let Some(dir) = self.perception.hit_dir.filter(|_| hit).map(|(d, _)| d) {
            self.notes.push(AgentNote::Cue {
                soldier: self.id,
                source: battle_sim::agents::CueSource::Hit,
                eye,
                dir,
                about: None,
            });
        } else if let Some(&(dir, _)) = misses.first() {
            self.notes.push(AgentNote::Cue {
                soldier: self.id,
                source: battle_sim::agents::CueSource::NearMiss,
                eye,
                dir,
                about: None,
            });
        }
        let Some(threat) = self.perception.shot_from(now, 1.0).or_else(|| self.primary_threat(now, eye)) else {
            return;
        };
        let dir = flat(threat - eye).normalize_or(Vec3::Z);
        let new_sector = self.last_react.is_none_or(|(_, d)| angle_between(d, dir) >= REACT_SECTOR);
        if let Some((t, _)) = self.last_react
            && now - t < REACT_AGAIN
            && !new_sector
        {
            return;
        }
        // Already moving to cover: only a hit from a new direction changes the plan.
        let moving = self.displacing && matches!(self.goal, Goal::React | Goal::TakeCover);
        if moving && !(hit && new_sector) {
            return;
        }
        // In cover: the estimate is rough (+-15 degrees, a guessed range), so
        // the spot counts as hiding when it hides from most points about it.
        // A peeking bot ducks at once (Halo 2's rule); a ducked one stays
        // unless hit where it ducks, or shot at from a new side its spot
        // does not hide it from.
        if self.goal == Goal::TakeCover
            && self.script.phase == 2
            && let Some(spot) = &self.script.spot
        {
            let peeking = matches!(self.action, Action::Peek { .. });
            let hidden = spot.covered && cover_holds(ctx.view.world(), spot.pos, eye, threat);
            if (peeking && hidden) || (!hit && (hidden || !new_sector)) {
                if peeking {
                    let s = self.perception.suppression.min(1.0);
                    self.action = Action::Duck { until: now + self.rng.range(0.8, 2.5) * (1.0 + 0.5 * s) };
                }
                return;
            }
        }
        let point_blank = self.perception.visible().any(|c| c.pos.distance(eye) < POINT_BLANK);
        if point_blank || matches!(self.goal, Goal::Retreat) {
            return;
        }
        self.last_react = Some((now, dir));
        if !self.rng.chance(p.react_chance) {
            // Fights from where it stands.
            self.stand_until = now + 2.5;
            self.rethink = true;
            return;
        }
        if !hit {
            self.perception.calls.push((CalloutKind::TakingFire, self.perception.shot_from(now, 0.5)));
        }
        // The shooter it knows: its target, or an enemy in sight about there.
        let target = self
            .target
            .and_then(|t| self.perception.contact(t))
            .filter(|c| c.visible_now && angle_between(dir, flat(c.pos - eye)) < 25.0);
        let known = target.is_some() || self.perception.visible().any(|c| angle_between(dir, flat(c.pos - eye)) < 25.0);
        // The duel rule: aim on (or closing on) that shooter and bullets
        // left: finish the burst, then cover only a short step away.
        let duel = target.is_some() && self.err_ratio < DUEL_AIM && gun.clip > 0;
        let threat = target.map_or(threat, |c| c.pos);
        let startle = self.rng.range(p.startle[0], p.startle[1].max(p.startle[0]));
        self.react = Some(ReactState {
            since: now,
            act_at: now + startle,
            duel_until: if duel { now + 1.0 } else { now },
            burst_seen: false,
            threat,
            known,
            acted: false,
            duel,
            sidestep_until: 0.0,
        });
        // The reaction keeps the current action through the startle.
        self.goal = Goal::React;
        self.goal_since = now;
        self.script = Script { since: now, ..Default::default() };
        self.claim = None;
        self.rethink = false;
    }

    /// Own shots since last tick: recoil compensation, bursts, reaction notes.
    fn observe_shots(&mut self, me: &Soldier, gun: &WeaponState, class: &ClassSpec, now: f32, p: &BotProfile) {
        let shots = match self.prev_clip {
            Some(c) if gun.clip < c => c - gun.clip,
            _ => 0,
        };
        self.prev_clip = Some(gun.clip);
        if shots == 0 {
            return;
        }
        let r = &class.weapon.recoil;
        let ads = 1.0 + (r.ads_scale - 1.0) * gun.ads.clamp(0.0, 1.0);
        let crouch = if me.mover.crouched && me.mover.grounded { r.crouch_scale } else { 1.0 };
        for k in 0..shots {
            let index = gun.pattern_index.saturating_sub(shots - k);
            self.aim.kicked(now, recoil_kick(r, index) * ads * crouch, p);
        }
        self.trigger.burst_left = self.trigger.burst_left.saturating_sub(shots);
        self.last_fight = now;
        if let Some((t, at)) = self.react_note.take() {
            self.notes.push(AgentNote::Reacted { soldier: self.id, target: t, seconds: (now - at).max(0.0) });
        }
        // The audit: a shot needs a contact the bot had seen, heard or been
        // told of when it pulled the trigger (the contact of a target just
        // killed is gone by now).
        if !self.fire_known
            && let Some(t) = self.target
        {
            self.notes.push(AgentNote::Omniscience { soldier: self.id, target: t });
        }
    }

    /// Picks the enemy to fight among the spotted, visible ones; starts the
    /// reaction time on a new one.
    fn select_target(&mut self, me: &Soldier, now: f32, p: &BotProfile) {
        let eye = me.eye();
        let revenge = self.perception.hit_dir.filter(|(_, t)| now - t <= p.revenge).map(|(d, _)| d);
        let track_lost = if matches!(self.goal, Goal::React | Goal::TakeCover) { TRACK_LOST_COVER } else { TRACK_LOST };
        let best = self
            .perception
            .visible()
            .filter_map(|c| c.soldier.map(|id| (id, c)))
            .filter(|(id, _)| self.perception.awareness_of(*id) >= 1.0)
            // T3: the finishing rule (`support`).
            .filter(|(_, c)| support::targetable(&self.perception, c))
            .map(|(id, c)| {
                let d = c.pos.distance(eye);
                let mut s = 1.0 / (1.0 + d / 15.0);
                if Some(id) == self.target {
                    s += 0.35;
                }
                // Revenge: an enemy where the last hit came from (Crytek's stick pulse).
                if revenge.is_some_and(|r| angle_between(r, flat(c.pos - eye)) < 25.0) {
                    s += p.revenge_bonus;
                }
                (id, s)
            })
            .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
            .map(|(id, _)| id);
        match best {
            Some(id) if Some(id) != self.target => {
                let c = *self.perception.contact(id).expect("visible contact");
                let off = angle_between(me.view_dir(), c.pos - eye);
                let mut t = lognormal(&mut self.rng, p.reaction_mean, 0.25 * p.reaction_mean);
                if off < 10.0 {
                    t *= 0.6;
                }
                if now - self.last_fight < 5.0 {
                    t *= 0.7;
                }
                self.reacquire = self.lost.is_some_and(|(l, at)| l == id && now - at < 2.0);
                if self.reacquire {
                    t *= 0.5;
                }
                self.target = Some(id);
                self.react_until = now + t;
                self.aiming = false;
                self.lost_since = None;
                self.react_note = Some((id, now));
                self.rethink = true;
            }
            Some(_) => self.lost_since = None,
            None => {
                if let Some(t) = self.target {
                    let since = *self.lost_since.get_or_insert(now);
                    let gone = self.perception.contact(t).is_none();
                    if gone || now - since > track_lost {
                        self.lost = Some((t, now));
                        self.target = None;
                        self.aiming = false;
                        self.lost_since = None;
                        self.react_note = None;
                        self.rethink = true;
                    }
                }
            }
        }
    }

    fn blocked(&self, g: &Goal, now: f32) -> bool {
        self.blocked.iter().any(|(k, until)| *k == g.kind() && now < *until)
    }

    fn block(&mut self, g: Goal, now: f32, secs: f32) {
        self.blocked.retain(|(k, until)| *k != g.kind() && *until > now);
        self.blocked.push((g.kind(), now + secs));
    }

    /// Utility goals with hysteresis and commitment, after the hard gates.
    fn decide(&mut self, ctx: &Ctx<'_, '_>, me: &Soldier, gun: &WeaponState, class: &ClassSpec, now: f32) {
        let p = ctx.profile;
        let view = ctx.view;
        self.rethink = false;
        self.next_think = now + p.think_period;
        let eye = me.eye();
        let h = me.health / me.max_health.max(1.0);
        let clip = gun.clip as f32 / class.weapon.clip.max(1) as f32;
        let visible: Vec<Contact> = self.perception.visible().copied().collect();
        let nearest = visible
            .iter()
            .filter_map(|c| c.soldier.map(|id| (id, c.pos.distance(eye))))
            .filter(|(id, _)| self.perception.awareness_of(*id) >= 1.0)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        // Under fire: shot at lately, or in danger from being shot at (not
        // from a friend's misfortune alone: that bot fights or looks).
        let under_fire = self.perception.under_fire(now, 1.5)
            || (self.perception.level == Level::Danger
                && self.perception.under_fire(now, crate::perception::PERSONAL_SECONDS));
        let shot_at = self.perception.under_fire(now, 2.0);
        // A hit, or a near miss from where nobody is seen, lifts the commitment.
        let damaged = self.perception.damaged_at.is_some_and(|t| now - t < p.think_period.max(0.3))
            || self.perception.near_misses.iter().any(|m| m.1);
        // The objective keeps its calm bonus unless the bot is in danger
        // (alert is a third of bot time in a fight: the pace).
        let calm_level = self.perception.level < Level::Danger;
        let feet = me.mover.feet;
        // Attacking a post and at it, with nothing shot at it lately, a bot
        // keeps at the post rather than hiding for its friends' sake (the
        // pace: attacks stalled when every alert sent the attackers to cover).
        // A team losing tickets (holding fewer posts) presses its attacks:
        // farther out from the post.
        let reach = if pressing(ctx, self.team) { 2.0 * POST_HOLD } else { POST_HOLD };
        let at_post = matches!(ctx.squad_order, SquadOrder::Attack(_))
            && ctx.squad_order.post().is_some_and(|post| {
                let pi = post.index();
                in_region(view.scene(), pi, feet) || flat_dist(post_centre(view.scene(), pi), feet) < reach
            });
        let unshot = !self.perception.under_fire(now, crate::perception::PERSONAL_SECONDS)
            && self.perception.personal_at.is_none_or(|t| now - t > crate::perception::PERSONAL_SECONDS);
        let keeps_post = at_post && unshot;

        // The contact reaction runs before the goals.
        if self.goal == Goal::React && self.react.is_some() {
            if let Some((t, d)) = nearest
                && d < POINT_BLANK
            {
                self.react = None;
                self.set_goal(Goal::Engage(t), now);
            }
            return;
        }
        // Hit by someone other than the target: no hysteresis for fighting on.
        let hit_elsewhere = self.perception.hit_dir.is_some_and(|(d, t)| {
            now - t < 0.5
                && self
                    .target
                    .and_then(|x| self.perception.contact(x))
                    .is_some_and(|c| angle_between(d, flat(c.pos - eye)) > 30.0)
        });
        let held_cover = self.goal == Goal::TakeCover && self.script.phase == 2;

        // Hard gates.
        let mut forced = None;
        if let Some((t, d)) = nearest
            && d < 8.0
        {
            forced = Some(Goal::Engage(t));
        }
        if gun.reload.is_some()
            && !visible.is_empty()
            && self.script.spot.is_none()
            && !self.blocked(&Goal::TakeCover, now)
        {
            forced = Some(Goal::TakeCover);
        }

        let mut options: Vec<(Goal, f32)> = Vec::new();
        // Objective.
        match ctx.squad_order {
            SquadOrder::Attack(post) => {
                let calm = if visible.is_empty() && calm_level { 0.15 } else { 0.0 };
                options.push((Goal::Capture(post), 0.45 + calm));
            }
            SquadOrder::Defend(post) => {
                let calm = if visible.is_empty() && calm_level { 0.15 } else { 0.0 };
                options.push((Goal::Defend(post), 0.45 + calm));
            }
            SquadOrder::None => {
                // No orders yet: the nearest post the team does not hold.
                let c = view.conquest();
                let pick = (0..c.posts.len()).filter(|&i| c.posts[i].owner != Some(self.team)).min_by(|&a, &b| {
                    post_centre(view.scene(), a)
                        .distance(me.mover.feet)
                        .total_cmp(&post_centre(view.scene(), b).distance(me.mover.feet))
                });
                if let Some(post) = pick {
                    options.push((Goal::Capture(PostId(post as u8)), 0.4));
                }
            }
        }
        options.push((Goal::Idle, 0.05));
        // Fighting: strong up close or under fire, weaker at range and the
        // longer a fight goes on without a result (the objective pulls back).
        // In cover hiding it from its target, the cover cycle fights (Engage
        // would strafe out into the open).
        let hiding = held_cover && self.script.spot.as_ref().is_some_and(|s| s.covered);
        if let Some((t, d)) = nearest
            && !hiding
        {
            let close = (1.0 - (d - 10.0) / 40.0).clamp(0.0, 1.0);
            let range = if d <= p.max_engage_range + 10.0 { 1.0 } else { 0.3 };
            let fire = if under_fire { 0.15 } else { 0.0 };
            let orders = if ctx.squad_order == SquadOrder::None { 0.1 } else { 0.0 };
            let long = (0.03 * (self.fight_time - 6.0)).clamp(0.0, 0.35);
            let stand = if now < self.stand_until { 0.3 } else { 0.0 };
            options.push((Goal::Engage(t), (0.35 + 0.35 * close + fire + orders + stand - long) * range));
        }
        // Once in cover, it stays for its hold time; after that only the
        // usual reasons keep it there (shot at, in danger, ordered), so a
        // bot that is no longer shot at goes back to the objective (the pace).
        if held_cover && now < self.hold_until {
            options.push((Goal::TakeCover, 0.85));
        }
        if let Some(a) = self.ally_alert.filter(|a| now < a.until)
            && visible.is_empty()
        {
            match a.role {
                AllyRole::EyesOn => options.push((Goal::EyesOn(a.point), ALLY_ALERT_SCORE)),
                AllyRole::Cover if !keeps_post => options.push((Goal::TakeCover, ALLY_ALERT_SCORE)),
                AllyRole::Cover | AllyRole::Watch => {}
            }
        }
        let threat = self.primary_threat(now, eye);
        if let Some(_t) = threat {
            let episode = self.perception.under_fire_at.unwrap_or(f32::NEG_INFINITY);
            let roll = match self.cover_roll {
                Some((e, r)) if (e - episode).abs() < 3.0 => r,
                _ => {
                    let r = self.rng.chance(p.cover_chance);
                    self.cover_roll = Some((episode, r));
                    r
                }
            };
            let exposed = !visible.is_empty() && self.script.spot.is_none();
            let ordered = matches!(ctx.order, MemberOrder::TakeCover(_));
            if under_fire && roll {
                let order = if ordered { 0.2 } else { 0.0 };
                let mut s = 0.62 + 0.2 * (1.0 - h) + order;
                // A visible enemy close by is fought, not ducked from, unless
                // hurt or just shot at.
                if nearest.is_some_and(|(_, d)| d < 25.0) && h > 0.5 && !shot_at {
                    s -= 0.3;
                }
                options.push((Goal::TakeCover, s));
            } else if ordered && !keeps_post {
                // The squad met a threat; this bot is not under fire itself.
                // Near the threat it takes cover; far from it it stays alert
                // and keeps its objective.
                let near = match ctx.order {
                    MemberOrder::TakeCover(at) => at.distance(feet) <= ALLY_ACT_RANGE,
                    _ => false,
                };
                // One that sees the enemy and is not shot at gives fire instead.
                let s = match (visible.is_empty(), near) {
                    (true, true) => 0.72,
                    (true, false) => 0.5,
                    _ if !shot_at && h > 0.5 => 0.45,
                    _ => 0.62 + 0.2 * (1.0 - h),
                };
                options.push((Goal::TakeCover, s));
            } else if exposed && roll && h < 0.8 {
                options.push((Goal::TakeCover, 0.55));
            }
        }
        if h < p.retreat_health && self.perception.under_fire(now, 3.0) {
            options.push((Goal::Retreat, 0.9));
        }
        let friends_near = view
            .team(self.team)
            .members()
            .filter(|s| s.is_alive() && s.id != self.id && s.mover.feet.distance(me.mover.feet) < 15.0)
            .count();
        if visible.len() >= 3 * (friends_near + 1) {
            options.push((Goal::Retreat, 0.8));
        }
        if clip <= 0.0 {
            options.push((Goal::Reload, 0.95));
        } else if clip < 0.3 && visible.is_empty() {
            options.push((Goal::Reload, 0.6));
        }
        // Investigate (the CS bot's rule): alert, outside the objective, a
        // recent contact within 40 m, with a chance rolled once per contact
        // that falls with distance, less for each friend nearer it.
        let inside_objective = ctx.squad_order.post().is_some_and(|post| in_region(view.scene(), post.index(), feet));
        if visible.is_empty()
            && !calm_level
            && !inside_objective
            && let Some(c) = self
                .perception
                .contacts
                .iter()
                .filter(|c| !c.visible_now && c.age(now) < 6.0 && c.predicted(now).distance(eye) < 40.0)
                .max_by(|a, b| (a.confidence - a.age(now) * 0.05).total_cmp(&(b.confidence - b.age(now) * 0.05)))
        {
            let at = c.predicted(now);
            let d = at.distance(eye);
            let roll = match self.investigate_roll {
                Some((q, r)) if q.distance(at) < 8.0 => r,
                _ => {
                    let r = self.rng.chance((1.0 - d / 50.0).max(0.0) * p.investigate);
                    self.investigate_roll = Some((at, r));
                    r
                }
            };
            if roll {
                let nearer = view
                    .team(self.team)
                    .members()
                    .filter(|s| s.is_alive() && s.id != self.id && s.mover.feet.distance(at) < d)
                    .count();
                options.push((Goal::Investigate(at), 0.5 + 0.25 * c.confidence - 0.05 * nearer as f32));
            }
        }
        // Squad orders.
        match ctx.order {
            MemberOrder::Suppress(at) => {
                let known =
                    self.perception.contacts.iter().any(|c| c.age(now) < 4.0 && c.predicted(now).distance(*at) < 6.0);
                if known && visible.is_empty() && line_of_fire(view.world(), eye, *at) {
                    options.push((Goal::Suppress(*at), 0.72));
                }
            }
            MemberOrder::Flank { contact, .. } => {
                let known = self.perception.contacts.iter().any(|c| c.predicted(now).distance(*contact) < 12.0);
                if known {
                    options.push((Goal::Flank, 0.8));
                }
            }
            MemberOrder::Regroup(at) => options.push((Goal::Regroup(*at), 0.55)),
            MemberOrder::Advance(_) => {
                if let SquadOrder::Attack(post) = ctx.squad_order {
                    options.push((Goal::Capture(post), 0.66));
                }
            }
            _ => {}
        }
        // S3 goals, one owner each.
        support::options(self, ctx, me, now, &mut options);
        arms::options(self, ctx, me, now, &mut options);
        orders::options(self, ctx, me, now, &mut options);

        let choice = forced.unwrap_or_else(|| {
            let mut best = (Goal::Idle, f32::NEG_INFINITY);
            for (g, mut s) in options.iter().copied() {
                if self.blocked(&g, now) {
                    continue;
                }
                if g.same(&self.goal) && !(hit_elsewhere && matches!(g, Goal::Engage(_))) {
                    s += HYSTERESIS;
                }
                if s > best.1 {
                    best = (g, s);
                }
            }
            best.0
        });
        let committed = now - self.goal_since < COMMITMENT && !damaged && forced.is_none();
        let still_valid = options.iter().any(|(g, _)| g.same(&self.goal));
        if committed && still_valid {
            return;
        }
        if !choice.same(&self.goal) {
            if matches!(choice, Goal::Suppress(_)) {
                self.perception.calls.push((CalloutKind::Covering, None));
            }
            self.set_goal(choice, now);
        } else {
            self.goal = choice;
        }
    }

    fn set_goal(&mut self, g: Goal, now: f32) {
        self.goal = g;
        self.goal_since = now;
        self.script = Script { since: now, ..Default::default() };
        self.claim = None;
        if !matches!(self.action, Action::Idle) {
            self.action = Action::Idle;
        }
    }

    /// The most pressing threat position: the target, else the freshest contact.
    fn primary_threat(&self, now: f32, eye: Vec3) -> Option<Vec3> {
        if let Some(c) = self.target.and_then(|t| self.perception.contact(t)) {
            return Some(c.predicted(now));
        }
        self.perception
            .contacts
            .iter()
            .filter(|c| c.age(now) < 6.0)
            .min_by(|a, b| {
                let k = |c: &Contact| c.age(now) + c.predicted(now).distance(eye) / 30.0;
                k(a).total_cmp(&k(b))
            })
            .map(|c| c.predicted(now))
    }

    /// Threat positions for cover and tactical paths, primary first.
    fn threats(&self, now: f32, eye: Vec3) -> Vec<Vec3> {
        let mut out: Vec<Vec3> = Vec::new();
        if let Some(t) = self.primary_threat(now, eye) {
            out.push(t);
        }
        // The line of the last shooter stays costly for a while.
        if let Some(q) = self.perception.shot_from(now, AVOID_SHOOTER)
            && out.iter().all(|o| o.distance(q) > 3.0)
        {
            out.push(q);
        }
        for c in self.perception.contacts.iter().filter(|c| c.age(now) < 8.0) {
            let q = c.predicted(now);
            if out.iter().all(|o| o.distance(q) > 3.0) {
                out.push(q);
            }
        }
        out.truncate(4);
        out
    }

    /// Starts walking to `dest`; tactical when threats are known.
    fn goto(&mut self, ctx: &Ctx<'_, '_>, me: &Soldier, dest: Vec3, sprint: bool, now: f32) -> bool {
        let feet = me.mover.feet;
        if self.failed_path.is_some_and(|(d, t)| d.distance(dest) < 1.0 && now - t < PATH_RETRY) {
            self.action = Action::Idle;
            return false;
        }
        let Some(goal) = walkable_goal(ctx.nav, ctx.view.world(), dest) else {
            self.notes.push(AgentNote::PathFailed { soldier: self.id, to: dest });
            self.failed_path = Some((dest, now));
            self.action = Action::Idle;
            return false;
        };
        let start_off = ctx.nav.nearest_walkable(feet, 1.0).is_none();
        // Exposure matters near the threats only: none within 60 m of
        // either end, the shortest path.
        let threats: Vec<Vec3> = self
            .threats(now, me.eye())
            .into_iter()
            .filter(|t| t.distance(feet) < TACTICAL_RANGE || t.distance(goal) < TACTICAL_RANGE)
            .collect();
        let req = PathRequest::new(feet, goal);
        let path = if ctx.profile.exposure_weight > 0.0 && !threats.is_empty() {
            self.exposure.refresh(now, &threats);
            let cost =
                Tactical::new(ctx.view.world(), ctx.nav, &threats, ctx.profile.exposure_weight, &mut self.exposure);
            ctx.nav.find_path(&req, &cost)
        } else {
            ctx.nav.find_path(&req, &Shortest)
        };
        match path {
            Ok(path) => {
                self.action = Action::Goto { follower: Follower::new(path, 0.6), dest, sprint };
                self.stuck = Stuck::default();
                self.trapped = None;
                self.escape_tried.clear();
                true
            }
            Err(e) => {
                self.notes.push(AgentNote::PathFailed { soldier: self.id, to: dest });
                self.failed_path = Some((dest, now));
                self.action = Action::Idle;
                if start_off || matches!(e, battle_nav::PathError::StartOff | battle_nav::PathError::NoRoute) {
                    self.trapped_here(ctx, feet, now);
                }
                false
            }
        }
    }

    /// One more path search failed from `feet` because of where the bot
    /// stands (a pocket the navigation data does not reach): after a few,
    /// the bot warps to the nearest walkable floor, where nobody sees it.
    fn trapped_here(&mut self, ctx: &Ctx<'_, '_>, feet: Vec3, now: f32) {
        let n = match self.trapped {
            Some((at, n)) if flat_dist(at, feet) < 1.5 => n.saturating_add(1),
            _ => 1,
        };
        self.trapped = Some((feet, n));
        if n < TRAPPED_FAILURES {
            return;
        }
        // The nearest floor, else floor near points 4 m around, not tried yet.
        let tried = &self.escape_tried;
        let candidates = std::iter::once(ctx.nav.nearest_walkable(feet, TRAPPED_RADIUS)).chain((0..8).map(|k| {
            let a = k as f32 * std::f32::consts::FRAC_PI_4;
            ctx.nav.nearest_walkable(feet + Vec3::new(a.cos(), 0.0, a.sin()) * 4.0, 3.0)
        }));
        let Some(to) = candidates
            .flatten()
            .filter(|p| p.distance(feet) > 0.3 && tried.iter().all(|t| t.distance(*p) > 1.0))
            .min_by(|a, b| a.distance(feet).total_cmp(&b.distance(feet)))
        else {
            self.escape_tried.clear();
            return;
        };
        self.notes.push(AgentNote::Stuck { soldier: self.id, stage: 4, at: feet });
        if crate::perception::hidden_from_witnesses(ctx.view, self.team, &[feet, to]) {
            self.notes.push(AgentNote::Warped { soldier: self.id, from: feet, to });
            self.warp_to = Some(to);
        } else {
            // Someone could see a warp: walk (or drop) straight to the floor.
            self.escape = Some((to, now + ESCAPE_TIME));
            self.escape_tried.push(to);
        }
        self.trapped = None;
        self.failed_path = None;
        self.rethink = true;
    }

    fn arrived(&self) -> bool {
        !matches!(self.action, Action::Goto { .. })
    }

    /// The goal's script: chooses actions.
    fn run_goal(
        &mut self,
        ctx: &Ctx<'_, '_>,
        me: &Soldier,
        gun: &WeaponState,
        class: &ClassSpec,
        now: f32,
        body: &mut Body,
    ) {
        let view = ctx.view;
        let p = ctx.profile;
        let feet = me.mover.feet;
        let eye = me.eye();
        let calm = self.perception.visible().next().is_none()
            && self.perception.contacts.is_empty()
            && self.perception.level < Level::Danger;
        match self.goal {
            Goal::React => self.run_react(ctx, me, now, body),
            Goal::EyesOn(at) => self.run_eyes_on(ctx, me, at, now, body),
            Goal::Revive(_) | Goal::Repair(_) => support::run(self, ctx, me, now, body),
            Goal::Overwatch(_) | Goal::Evade(_) | Goal::Resupply(_) => arms::run(self, ctx, me, now, body),
            Goal::Hold(_) => orders::run(self, ctx, me, now, body),
            Goal::Idle => {
                if matches!(self.action, Action::Idle) {
                    self.action = Action::Hold { until: now + 2.0, crouch: false };
                }
            }
            Goal::Capture(post) | Goal::Defend(post) => {
                let defend = matches!(self.goal, Goal::Defend(_));
                let pi = post.index();
                let centre = post_centre(view.scene(), pi);
                let inside = in_region(view.scene(), pi, feet);
                let follow = match ctx.order {
                    MemberOrder::Follow(slot) if !inside && feet.distance(centre) > 35.0 => Some(*slot),
                    MemberOrder::Advance(dest) => Some(*dest),
                    _ => None,
                };
                if let Some(slot) = follow {
                    let stale = self.script.dest.is_none_or(|d| d.distance(slot) > 4.0) || now > self.script.until;
                    if stale || self.arrived() {
                        if flat_dist(slot, feet) > 2.5 {
                            self.script.dest = Some(slot);
                            self.script.until = now + 1.5;
                            self.goto(ctx, me, slot, calm, now);
                        } else {
                            self.action = Action::Hold { until: now + 0.5, crouch: false };
                        }
                    }
                    self.script.phase = 0;
                } else if !inside && self.script.phase == 0 {
                    if self.script.dest.is_none() || self.arrived() {
                        let dest = self.region_spot(ctx, pi, defend, feet).unwrap_or(centre);
                        self.script.dest = Some(dest);
                        if !self.goto(ctx, me, dest, calm, now) {
                            self.block(self.goal, now, 3.0);
                            self.rethink = true;
                        }
                        if flat_dist(dest, feet) < 1.0 {
                            self.script.phase = 1;
                        }
                    }
                } else {
                    // Inside (or arrived): hold, then move around a little.
                    if self.script.phase == 0 {
                        self.script.phase = 1;
                        self.action = Action::Idle;
                    }
                    if self.arrived() && !matches!(self.action, Action::Hold { .. }) {
                        let crouch = !calm;
                        let dur = if defend { self.rng.range(5.0, 10.0) } else { self.rng.range(3.0, 7.0) };
                        self.action = Action::Hold { until: now + dur, crouch };
                    }
                    if let Action::Hold { until, .. } = self.action
                        && now >= until
                    {
                        let dest = self.region_spot(ctx, pi, defend, feet).unwrap_or(centre);
                        self.script.dest = Some(dest);
                        self.goto(ctx, me, dest, false, now);
                    }
                    if !inside && !defend && self.arrived() {
                        self.script.phase = 0;
                        self.script.dest = None;
                    }
                }
                body.face = self.watch_point(view, now, eye, Some(pi));
                self.claim = self.script.dest;
            }
            Goal::Engage(t) => {
                if let Some(now_target) = self.target
                    && now_target != t
                {
                    self.goal = Goal::Engage(now_target);
                }
                if self.target.is_none() {
                    self.rethink = true;
                }
                if !matches!(self.action, Action::Hold { .. }) {
                    self.action = Action::Hold { until: now + 60.0, crouch: false };
                }
                body.fight_moves = true;
            }
            Goal::TakeCover | Goal::Retreat => {
                let retreat = self.goal == Goal::Retreat;
                let threats = self.threats(now, eye);
                if threats.is_empty()
                    && now - self.script.since > 2.0
                    && (self.goal == Goal::TakeCover || me.health >= 0.9 * me.max_health)
                {
                    self.rethink = true;
                    self.block(self.goal, now, 1.0);
                    return;
                }
                // Cover is for a fight: once it pauses, back to the objective.
                // One exit rule: after the hold time, once the fight has been
                // calm for COVER_CALM (or after COVER_MAX with a calm second).
                let calm = now - self.last_fight;
                let since = now - self.script.since;
                let held = now < self.hold_until;
                if !retreat && since > 2.0 && !held && (calm > COVER_CALM || (since > COVER_MAX && calm > 1.0)) {
                    self.rethink = true;
                    self.block(Goal::TakeCover, now, 2.0);
                    return;
                }
                if self.script.phase == 0 {
                    let friends: Vec<Vec3> = view
                        .team(self.team)
                        .members()
                        .filter(|s| s.is_alive() && s.id != self.id)
                        .map(|s| s.mover.feet)
                        .collect();
                    let claims: Vec<Vec3> = ctx
                        .claims
                        .iter()
                        .filter(|(id, _)| *id != self.id)
                        .map(|(_, p)| *p)
                        .chain(self.script.avoid.iter().copied())
                        .collect();
                    let objective = match ctx.squad_order {
                        SquadOrder::Attack(post) | SquadOrder::Defend(post) => Some(post.index()),
                        SquadOrder::None => None,
                    };
                    let focus = objective.is_some_and(|o| in_region(view.scene(), o, feet));
                    // A squad's contact drill wants fire back from cover.
                    let drill = matches!(ctx.order, MemberOrder::TakeCover(_));
                    let ev = Evaluation {
                        scene: view.scene(),
                        world: view.world(),
                        nav: ctx.nav,
                        me: feet,
                        threats: &threats,
                        friends: &friends,
                        claims: &claims,
                        objective,
                        objective_focus: focus,
                        purpose: if retreat { Purpose::Retreat } else { Purpose::Cover },
                        radius: if retreat { p.cover_radius.max(20.0) } else { p.cover_radius },
                        max_candidates: p.cover_candidates as usize,
                        temperature: p.position_temperature,
                        peek_weight: if drill { 2.5 } else { Evaluation::PEEK_WEIGHT },
                        seen: false,
                        region: None,
                    };
                    self.script.last_eval = now;
                    match (threats.is_empty(), evaluate(&ev, &mut self.rng)) {
                        (false, Some(spot)) => {
                            let dest = spot.pos;
                            self.script.spot = Some(spot);
                            self.claim = Some(dest);
                            self.script.phase = 1;
                            if !self.goto(ctx, me, dest, false, now) {
                                self.block(self.goal, now, 4.0);
                                self.rethink = true;
                            }
                        }
                        _ => {
                            self.block(self.goal, now, 4.0);
                            self.rethink = true;
                            return;
                        }
                    }
                }
                if self.script.phase == 1 && self.arrived() {
                    let drill = matches!(ctx.order, MemberOrder::TakeCover(_));
                    let press = pressing(ctx, self.team);
                    self.arrive_cover(p, now, drill, press);
                }
                if self.script.phase == 2 {
                    let spot = self.script.spot.clone().expect("a spot");
                    // Flanked: a threat sees the hidden pose.
                    if let Some(&t) = threats.first()
                        && now - self.script.last_eval > 3.0
                        && matches!(self.action, Action::Duck { .. })
                        && !hides(view.world(), spot.pos, t).0
                    {
                        self.script.phase = 0;
                        self.script.spot = None;
                        return;
                    }
                    if retreat {
                        self.action = Action::Duck { until: now + 1.0 };
                        if me.health >= 0.9 * me.max_health || now - self.script.since > 15.0 {
                            self.block(Goal::Retreat, now, 5.0);
                            self.rethink = true;
                        }
                        body.reload = gun.clip < class.weapon.clip;
                    } else if !self.cover_cycle(
                        (view.world(), ctx.nav),
                        me,
                        gun,
                        class,
                        &spot,
                        threats.first().copied(),
                        now,
                        body,
                    ) {
                        // No peek sees the threat from here: stay down for the
                        // hold time (watching), then another spot.
                        if now < self.hold_until {
                            self.action = Action::Duck { until: now + 1.0 };
                            body.face = threats.first().copied();
                            return;
                        }
                        self.script.avoid.push(spot.pos);
                        self.script.phase = 0;
                        self.script.spot = None;
                        return;
                    }
                }
                body.face = threats.first().copied();
            }
            Goal::Reload => {
                body.reload = gun.reload.is_none() && gun.clip < class.weapon.clip;
                if !matches!(self.action, Action::Hold { .. }) {
                    self.action = Action::Hold { until: now + 4.0, crouch: true };
                }
                let full = gun.reload.is_none() && gun.clip as f32 >= 0.3 * class.weapon.clip as f32;
                if (full && now - self.script.since > 0.3) || now - self.script.since > 4.0 {
                    self.block(Goal::Reload, now, 1.0);
                    self.rethink = true;
                }
                body.face = self.primary_threat(now, eye);
            }
            Goal::Investigate(at) => {
                if self.script.phase == 0 {
                    let to = flat(at - feet);
                    let dest = if to.length() > 4.0 { at - to.normalize() * 3.0 } else { feet };
                    self.goto(ctx, me, dest, false, now);
                    self.script.phase = 1;
                }
                if self.script.phase == 1 && self.arrived() {
                    self.script.phase = 2;
                    self.action = Action::Hold { until: now + 2.0, crouch: false };
                }
                if self.script.phase == 2 && matches!(self.action, Action::Hold { until, .. } if now >= until) {
                    self.block(self.goal, now, 3.0);
                    self.rethink = true;
                }
                body.face = Some(at);
            }
            Goal::Flank => {
                let (route, contact) = match ctx.order {
                    MemberOrder::Flank { route, contact } => (route.clone(), *contact),
                    _ => {
                        self.rethink = true;
                        return;
                    }
                };
                if self.script.phase == 0 {
                    // The route minus the contact itself; stop short of it.
                    let mut points: Vec<Vec3> = route.iter().copied().take(route.len().saturating_sub(1)).collect();
                    while points.len() > 1 && points[0].distance(feet) < 6.0 {
                        points.remove(0);
                    }
                    let end = points.last().copied().unwrap_or(contact);
                    let mut path = battle_nav::NavPath::default();
                    let mut from = feet;
                    let mut ok = true;
                    for w in points.iter().copied() {
                        match ctx.nav.find_path(&PathRequest::new(from, w), &Shortest) {
                            Ok(seg) => {
                                let skip = usize::from(!path.points.is_empty());
                                path.points.extend(seg.points.into_iter().skip(skip));
                                path.length += seg.length;
                                from = w;
                            }
                            Err(_) => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if ok && !path.points.is_empty() {
                        self.action = Action::Goto { follower: Follower::new(path, 0.8), dest: end, sprint: true };
                        self.stuck = Stuck::default();
                    } else {
                        self.notes.push(AgentNote::PathFailed { soldier: self.id, to: end });
                        self.block(Goal::Flank, now, 10.0);
                        self.rethink = true;
                    }
                    self.script.phase = 1;
                }
                if self.script.phase == 1 && self.arrived() {
                    self.block(Goal::Flank, now, 10.0);
                    self.rethink = true;
                }
                body.face = if self.target.is_some() { None } else { Some(contact) };
            }
            Goal::Suppress(at) => {
                if !matches!(self.action, Action::Hold { .. }) {
                    self.action = Action::Hold { until: now + 6.0, crouch: me.health < me.max_health };
                }
                if line_of_fire(view.world(), eye, at) {
                    self.script.blind_since = None;
                } else if now - *self.script.blind_since.get_or_insert(now) > SUPPRESS_BLIND {
                    self.block(self.goal, now, 5.0);
                    self.rethink = true;
                }
                if now - self.script.since > 6.0 || self.target.is_some() {
                    self.block(self.goal, now, 2.0);
                    self.rethink = true;
                }
                body.face = Some(at);
            }
            Goal::Regroup(at) => {
                if self.script.phase == 0 || self.script.dest.is_none_or(|d| d.distance(at) > 6.0) {
                    self.script.dest = Some(at);
                    self.goto(ctx, me, at, calm, now);
                    self.script.phase = 1;
                }
                if self.arrived() || flat_dist(at, feet) < 3.0 {
                    self.block(self.goal, now, 4.0);
                    self.rethink = true;
                }
            }
        }
    }

    /// Duck, peek, fire, duck again: the cover cycle. Peeks only to a side
    /// whose eye point sees the threat's last known position (the bot can
    /// judge its own cover); false when no peek does.
    #[allow(clippy::too_many_arguments)]
    fn cover_cycle(
        &mut self,
        (world, nav): (&SceneWorld, &NavMesh),
        me: &Soldier,
        gun: &WeaponState,
        class: &ClassSpec,
        spot: &Spot,
        threat: Option<Vec3>,
        now: f32,
        body: &mut Body,
    ) -> bool {
        let low_clip = (gun.clip as f32) < 0.4 * class.weapon.clip as f32;
        // Suppression shortens peeks and lengthens ducks.
        let s = self.perception.suppression.min(1.0);
        let duck = 1.0 + 0.5 * s;
        let pinned = self.pinned(now);
        match self.action {
            Action::Duck { until } => {
                body.reload = low_clip && gun.reload.is_none();
                if let Some(t) = threat
                    && now >= until
                    && !pinned
                    && gun.reload.is_none()
                {
                    let peek_pos = |side: i8| match side {
                        -1 => spot.peeks.first().copied().unwrap_or(spot.pos),
                        1 => spot.peeks.get(1).copied().unwrap_or(spot.pos),
                        _ => spot.pos,
                    };
                    let all: &[i8] = if spot.high { &[-1, 1] } else { &[0] };
                    // Sides that see the estimate; when none does, the
                    // estimate is rough: a line to a point a little either
                    // side of it (or above it) will do.
                    // A side peek point must be reachable from the spot (not
                    // inside the wall the cover hugs).
                    let open =
                        |s: i8| s == 0 || world.clear_line(spot.pos + Vec3::Y * 0.5, peek_pos(s) + Vec3::Y * 0.5);
                    let sees = |s: i8, q: Vec3| open(s) && world.clear_line(peek_pos(s) + Vec3::Y * STAND_EYE, q);
                    let mut sides: Vec<i8> = all.iter().copied().filter(|&s| sees(s, t)).collect();
                    // No side sees it: a short step out of the spot that
                    // does (a corner, the end of a wall) is the peek.
                    if sides.is_empty()
                        && let Some(pos) = step_out(world, nav, spot.pos, t)
                    {
                        let hurt = me.health < 0.5 * me.max_health;
                        let exposed = self.rng.range(0.6, 1.8) * if hurt { 0.6 } else { 1.0 } * (1.0 - 0.35 * s);
                        self.script.blind_peeks = 0;
                        self.action = Action::Peek { side: STEP_OUT, until: now + exposed, pos };
                        return true;
                    }
                    if sides.is_empty() {
                        let across = flat(t - spot.pos).normalize_or(Vec3::Z).cross(Vec3::Y) * PEEK_SLACK;
                        let near_t = [t + across, t - across, t + Vec3::Y * 0.6];
                        sides = all.iter().copied().filter(|&s| near_t.iter().any(|&q| sees(s, q))).collect();
                    }
                    if sides.is_empty() {
                        if self.script.blind_peeks >= 2 {
                            return false;
                        }
                        self.script.blind_peeks += 1;
                        sides = all.to_vec();
                    } else {
                        self.script.blind_peeks = 0;
                    }
                    // Never the same side three times running.
                    let mut side = sides[self.rng.below(sides.len())];
                    if spot.high && self.script.peeks == [side, side] && sides.contains(&-side) {
                        side = -side;
                    }
                    self.script.peeks = [self.script.peeks[1], side];
                    let pos = peek_pos(side);
                    let hurt = me.health < 0.5 * me.max_health;
                    let exposed = self.rng.range(0.6, 1.8) * if hurt { 0.6 } else { 1.0 } * (1.0 - 0.35 * s);
                    self.action = Action::Peek { side, until: now + exposed, pos };
                }
            }
            Action::Peek { until, .. } => {
                body.ads = true;
                // A peek whose aim is closing on a target it sees stays up a
                // little longer for its shot (it peeked to fire back).
                let aiming = self.err_ratio < PEEK_AIM_RATIO && now < until + PEEK_GRACE;
                if now >= until && !self.trigger.in_burst && !aiming {
                    self.action = Action::Duck { until: now + self.rng.range(0.8, 2.5) * duck };
                }
            }
            Action::Goto { .. } => {}
            _ => self.action = Action::Duck { until: now + self.rng.range(0.8, 2.5) * duck },
        }
        true
    }

    /// Arrived at a cover spot: duck, with the first peek soon when in
    /// danger or on the squad's drill (pinned: not before the pin ends), and
    /// the least time to stay by the level it arrived at, shorter for each
    /// spell in the same fight, half as long for a bot that came for a
    /// friend's sake (nothing shot at it lately) and half again when its
    /// team presses an attack (`press`).
    fn arrive_cover(&mut self, p: &BotProfile, now: f32, drill: bool, press: bool) {
        self.script.phase = 2;
        let level = self.level(now);
        let peek = if level >= Level::Danger as u8 || drill {
            self.rng.range(p.first_peek[0], p.first_peek[1].max(p.first_peek[0]))
        } else {
            self.rng.range(0.8, 2.5)
        };
        let until = if level == 3 { self.pinned_until.max(now + peek) } else { now + peek };
        self.action = Action::Duck { until };
        if now - self.cover_spells.1 > FIGHT_GAP {
            self.cover_spells.0 = 0;
            self.pinned_spells = 0;
        }
        let n = self.cover_spells.0 as f32;
        self.cover_spells = (self.cover_spells.0 + 1, now);
        let range = match level {
            3 => p.hold_pinned,
            2 => p.hold_danger,
            _ => p.hold_alert,
        };
        let mut hold = self.rng.range(range[0], range[1].max(range[0])) * self.rng.range(0.75, 1.25) / (1.0 + n);
        if !self.perception.under_fire(now, crate::perception::PERSONAL_SECONDS) {
            hold *= 0.5;
        }
        if press {
            hold *= 0.5;
        }
        self.hold_until = now + hold.max(1.0);
    }

    /// The contact reaction's script: the startle (the current action goes
    /// on; the burst at a duel's shooter is finished), then the move: crouch
    /// where it stands when that already hides it, else the nearest cover
    /// that hides it from the threat (sprinting over 4 m), else fight where
    /// it stands (strafing within 15 m, crouched beyond) or, with nobody in
    /// sight, step across the threat's line. Arriving hands over to the
    /// cover goal.
    fn run_react(&mut self, ctx: &Ctx<'_, '_>, me: &Soldier, now: f32, body: &mut Body) {
        let Some(mut r) = self.react else {
            self.rethink = true;
            return;
        };
        let eye = me.eye();
        let feet = me.mover.feet;
        let p = ctx.profile;
        // The shooter in sight about where the threat seemed: follow it.
        if let Some(c) = self
            .target
            .and_then(|t| self.perception.contact(t))
            .filter(|c| c.visible_now && angle_between(flat(r.threat - eye), flat(c.pos - eye)) < 30.0)
        {
            r.threat = c.pos;
            r.known = true;
        }
        if now - r.since > REACT_MAX {
            self.end_react(now);
            return;
        }
        if !r.acted {
            // The duel rule: the burst in progress, or the next one if it
            // comes within half a second, is finished first.
            r.burst_seen |= self.trigger.in_burst;
            let duel = now < r.duel_until && (self.trigger.in_burst || (!r.burst_seen && now < r.since + DUEL_WAIT));
            let waiting = now < r.act_at || duel;
            if waiting {
                body.fight_moves = self.target.is_some();
                if self.target.is_none() {
                    body.face = Some(r.threat);
                }
                self.react = Some(r);
                return;
            }
            r.acted = true;
            self.react = Some(r);
            if !self.choose_react(ctx, me, &mut r, now) {
                return;
            }
            self.react = Some(r);
        }
        match self.action {
            Action::Goto { sprint, .. } => {
                if !sprint || now < r.sidestep_until {
                    body.face = Some(r.threat);
                }
                if r.sidestep_until > 0.0 && now >= r.sidestep_until {
                    self.end_react(now);
                }
            }
            _ => {
                // Arrived (a path that failed leaves the bot short of it: over).
                if self.script.spot.as_ref().is_some_and(|s| flat_dist(s.pos, feet) < ARRIVED) {
                    // Arrived: the cover goal takes over, ducked.
                    let spot = self.script.spot.clone();
                    self.react = None;
                    self.goal = Goal::TakeCover;
                    self.goal_since = now;
                    self.script = Script { since: now, spot, last_eval: now, ..Default::default() };
                    self.claim = self.script.spot.as_ref().map(|s| s.pos);
                    let press = pressing(ctx, self.team);
                    self.arrive_cover(p, now, false, press);
                    self.urgent = false;
                } else {
                    self.end_react(now);
                }
            }
        }
    }

    /// Picks the reaction's move; false when the reaction ended instead.
    fn choose_react(&mut self, ctx: &Ctx<'_, '_>, me: &Soldier, r: &mut ReactState, now: f32) -> bool {
        let p = ctx.profile;
        let view = ctx.view;
        let world = view.world();
        let feet = me.mover.feet;
        let eye = me.eye();
        // Already hidden where it stands: crouch here.
        let (crouch, stand) = hides_fan(world, feet, r.threat);
        if crouch {
            let to = flat(r.threat - feet).normalize_or(Vec3::Z);
            let side = Vec3::new(-to.z, 0.0, to.x);
            let peeks = if stand { vec![feet - side * 0.8, feet + side * 0.8] } else { vec![feet] };
            self.script.spot = Some(Spot { pos: feet, high: stand, peeks, covered: true, score: 0.0 });
            self.action = Action::Idle;
            return true;
        }
        let friends: Vec<Vec3> =
            view.team(self.team).members().filter(|s| s.is_alive() && s.id != self.id).map(|s| s.mover.feet).collect();
        let claims: Vec<Vec3> = ctx.claims.iter().filter(|(id, _)| *id != self.id).map(|(_, q)| *q).collect();
        let objective = ctx.squad_order.post().map(|post| post.index());
        let region = objective.filter(|&o| in_region(view.scene(), o, feet));
        let mut threats = vec![r.threat];
        threats.extend(self.threats(now, eye).into_iter().filter(|t| t.distance(r.threat) > 3.0));
        threats.truncate(4);
        let seen = self.perception.visible().any(|c| angle_between(flat(r.threat - eye), flat(c.pos - eye)) < 30.0);
        // A known shooter is fought back from cover: a spot whose peek sees it counts double.
        let peek_weight = if r.known { 2.0 * Evaluation::PEEK_WEIGHT } else { Evaluation::PEEK_WEIGHT };
        let ev = Evaluation {
            scene: view.scene(),
            world,
            nav: ctx.nav,
            me: feet,
            threats: &threats,
            friends: &friends,
            claims: &claims,
            objective,
            objective_focus: false,
            purpose: Purpose::React,
            radius: p.react_radius[usize::from(r.known)],
            max_candidates: p.cover_candidates as usize,
            temperature: 0.05,
            peek_weight,
            seen,
            region,
        };
        let spot = evaluate(&ev, &mut self.rng);
        // In a duel, cover further than a short step away is not worth
        // turning one's back on the shooter for: fight on (critique 1).
        let duel_far = r.duel && spot.as_ref().is_some_and(|s| flat(s.pos - feet).length() > DUEL_STEP);
        if let Some(spot) = spot.filter(|_| !duel_far) {
            let dest = spot.pos;
            let far = flat(dest - feet).length() > 4.0;
            self.script.spot = Some(spot);
            self.claim = Some(dest);
            self.urgent = true;
            let straight = flat(dest - feet).length();
            if self.goto(ctx, me, dest, far, now) {
                let path = match &self.action {
                    Action::Goto { follower, .. } => follower.path().length,
                    _ => 0.0,
                };
                if path <= REACT_DETOUR * straight + 3.0 {
                    if far {
                        self.perception.calls.push((CalloutKind::Moving, None));
                    }
                    return true;
                }
                self.action = Action::Idle;
            }
            self.script.spot = None;
            self.claim = None;
        }
        // No cover within reach.
        let nearest = self
            .perception
            .visible()
            .filter_map(|c| c.soldier.map(|id| (id, c.pos.distance(eye))))
            .filter(|(id, _)| self.perception.awareness_of(*id) >= 1.0)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((t, d)) = nearest {
            // Fight: strafing up close (Engage's moves), crouched beyond.
            if d > JIGGLE_RANGE {
                self.stand_until = now + 2.5;
            }
            self.react = None;
            self.set_goal(Goal::Engage(t), now);
            return false;
        }
        // Nobody in sight: across the threat's line, toward friends.
        let to = flat(r.threat - feet).normalize_or(Vec3::Z);
        let side = Vec3::new(-to.z, 0.0, to.x);
        let friend = friends.iter().min_by(|a, b| a.distance(feet).total_cmp(&b.distance(feet)));
        let sign = match friend {
            Some(f) if flat(*f - feet).dot(side) < 0.0 => -1.0,
            _ => 1.0,
        };
        for s in [sign, -sign] {
            let q = feet + side * s * 4.0;
            if ctx.nav.walkable_line(feet, q) && self.goto(ctx, me, q, false, now) {
                r.sidestep_until = now + self.rng.range(1.0, 1.5);
                return true;
            }
        }
        self.end_react(now);
        false
    }

    /// The reaction is over: the goals decide again.
    fn end_react(&mut self, now: f32) {
        self.react = None;
        self.urgent = false;
        if self.goal == Goal::React {
            self.goal = Goal::Idle;
            self.goal_since = now - COMMITMENT;
            self.script = Script { since: now, ..Default::default() };
            self.action = Action::Idle;
        }
        self.rethink = true;
    }

    /// Gets eyes on a threat estimate: watch it from here when there is a
    /// line, else step to the nearest point within 6 m that has one (to the
    /// estimate or a point 15 degrees either side of it: it is rough); hold
    /// there 2 to 3 s facing it. With no such point the bot takes cover
    /// from it instead of going back to its objective at once.
    fn run_eyes_on(&mut self, ctx: &Ctx<'_, '_>, me: &Soldier, at: Vec3, now: f32, body: &mut Body) {
        let world = ctx.view.world();
        let feet = me.mover.feet;
        let eye = me.eye();
        body.face = Some(at);
        if now - self.script.since > 6.0 {
            self.block(self.goal, now, 4.0);
            self.ally_alert = None;
            self.rethink = true;
            return;
        }
        if self.script.phase == 0 {
            self.script.phase = 1;
            let to = at - eye;
            let fan: Vec<Vec3> = [0.0f32, -15.0, 15.0]
                .iter()
                .map(|deg| {
                    let (sn, cs) = deg.to_radians().sin_cos();
                    eye + Vec3::new(to.x * cs + to.z * sn, to.y, -to.x * sn + to.z * cs)
                })
                .collect();
            if !world.clear_line(eye, at) {
                let mut best: Option<Vec3> = None;
                'rings: for r in [2.0f32, 4.0, 6.0] {
                    for k in 0..12 {
                        let a = k as f32 / 12.0 * std::f32::consts::TAU;
                        let q = feet + Vec3::new(a.cos() * r, 0.0, a.sin() * r);
                        let Some(y) = crate::util::floor_at(world, q.x, q.z, feet.y + 2.0, feet.y - 3.0) else {
                            continue;
                        };
                        let q = Vec3::new(q.x, y, q.z);
                        if ctx.nav.walkable_line(feet, q)
                            && fan.iter().any(|&f| world.clear_line(q + Vec3::Y * STAND_EYE, f))
                        {
                            best = Some(q);
                            break 'rings;
                        }
                    }
                }
                match best {
                    Some(q) if self.goto(ctx, me, q, false, now) => {}
                    _ => {
                        self.block(self.goal, now, 4.0);
                        if let Some(a) = &mut self.ally_alert {
                            a.role = AllyRole::Cover;
                        }
                        self.rethink = true;
                        return;
                    }
                }
            }
        }
        if self.script.phase == 1 && self.arrived() {
            self.script.phase = 2;
            self.action = Action::Hold { until: now + self.rng.range(2.0, 3.0), crouch: false };
        }
        if self.script.phase == 2 && matches!(self.action, Action::Hold { until, .. } if now >= until) {
            self.block(self.goal, now, 4.0);
            self.ally_alert = None;
            self.rethink = true;
        }
    }

    /// A spot inside (or for Defend, near) a post: a free cover point inside
    /// the region, else a random standing point inside.
    fn region_spot(&mut self, ctx: &Ctx<'_, '_>, post: usize, defend: bool, feet: Vec3) -> Option<Vec3> {
        let view = ctx.view;
        let scene = view.scene();
        let centre = post_centre(scene, post);
        let mut ids = Vec::new();
        ctx.nav.covers_near(centre, if defend { 25.0 } else { 20.0 }, &mut ids);
        let claimed = |p: Vec3| ctx.claims.iter().any(|(id, c)| *id != self.id && c.distance(p) < 2.0);
        let options: Vec<Vec3> = ids
            .iter()
            .map(|&i| ctx.nav.cover(i).pos)
            .filter(|&p| (defend || in_region(scene, post, p)) && !claimed(p))
            .take(8)
            .collect();
        if !options.is_empty() && self.rng.chance(0.7) {
            return Some(options[self.rng.below(options.len())]);
        }
        for _ in 0..3 {
            if let Some(p) = random_point_in_region(scene, view.world(), post, &mut self.rng)
                && !claimed(p)
            {
                return Some(p);
            }
        }
        let _ = feet;
        None
    }

    /// Where to look while holding: a friend's alert, a known threat, else
    /// toward the enemy.
    fn watch_point(&self, view: &MatchView<'_>, now: f32, eye: Vec3, post: Option<usize>) -> Option<Vec3> {
        if self.target.is_none()
            && let Some(a) = self.ally_alert.filter(|a| now < a.until)
        {
            return Some(a.point);
        }
        if let Some(t) = self.primary_threat(now, eye) {
            return Some(t);
        }
        if let Some((h, t)) = self.perception.heard
            && now - t < 3.0
        {
            return Some(h);
        }
        let c = view.conquest();
        let from = post.map_or(eye, |p| post_centre(view.scene(), p));
        (0..c.posts.len())
            .filter(|&i| c.posts[i].owner != Some(self.team))
            .map(|i| post_centre(view.scene(), i))
            .min_by(|a, b| a.distance(from).total_cmp(&b.distance(from)))
            .map(|p| p + Vec3::Y * 1.2)
    }

    /// Runs the current action: movement, stance, path following, stuck recovery.
    fn run_action(&mut self, ctx: &Ctx<'_, '_>, me: &Soldier, now: f32, dt: f32, body: &mut Body) {
        let feet = me.mover.feet;
        if let Some((to, until)) = self.escape {
            let to_go = flat(to - feet);
            if now >= until || to_go.length() < 0.4 {
                self.escape = None;
            } else {
                body.dir = to_go.normalize();
                body.speed = Some(SpeedMode::Run);
                body.jump = me.mover.grounded && flat(me.mover.velocity).length() < 1.0;
                return;
            }
        }
        match &mut self.action {
            Action::Idle => {}
            Action::Hold { until, crouch } => {
                body.crouch |= *crouch;
                if now >= *until && !matches!(self.goal, Goal::Engage(_)) {
                    // Holds end by their goal's script; Idle keeps holding.
                }
            }
            Action::Duck { .. } => {
                body.crouch = true;
                // Back behind the spot after a side peek or a step out.
                if self.goal == Goal::TakeCover
                    && self.script.phase == 2
                    && let Some(spot) = &self.script.spot
                {
                    let to = flat(spot.pos - feet);
                    if to.length() > 0.3 {
                        body.dir = to.normalize() * (to.length() / 0.6).min(1.0);
                        body.speed = Some(SpeedMode::Run);
                    }
                }
            }
            Action::Peek { side, pos, .. } => {
                // Out to the peek point, and on past it (up to PEEK_LEAN
                // times as far from the spot) until the eye sees what it
                // faces: a peek that stops short of the edge sees nothing.
                let from = self.script.spot.as_ref().map_or(feet, |s| s.pos);
                let out = flat(*pos - from);
                // Out until the chest, and a point a little behind it, are in
                // view of the threat: a clear view, not the edge of one (rays
                // cast from the threat, so a point inside a wall does not count).
                let world = ctx.view.world();
                let back = me.chest() - out.normalize_or_zero() * PEEK_CLEAR;
                let sees = body.face.is_some_and(|f| {
                    let eye = f + Vec3::Y * 0.45;
                    world.clear_line(eye, me.chest()) && world.clear_line(eye, back)
                });
                let goal = if sees || out.length() < 0.1 { *pos } else { from + out * PEEK_LEAN };
                let to = flat(goal - feet);
                if *side != 0 && !sees && to.length() > 0.1 {
                    body.dir = to.normalize();
                    body.speed = Some(SpeedMode::Run);
                }
            }
            Action::Turn { yaw, until } => {
                let d = battle_sim::soldier::view_dir(*yaw, 0.0);
                body.face = Some(me.eye() + d * 10.0);
                if now >= *until {
                    self.action = Action::Idle;
                }
            }
            // S3: kneel still (the `support` module holds interact and
            // faces the target); a throw stands still too.
            Action::Interact { .. } => body.crouch = true,
            Action::Throw { .. } => {}
            Action::Goto { follower, dest, sprint } => {
                let agent = SteerAgent {
                    feet,
                    velocity: me.mover.velocity,
                    radius: 0.35,
                    grounded: me.mover.grounded,
                    id: self.id.0,
                    speed_scale: self.speed_scale,
                };
                let near: Vec<Neighbor> = ctx
                    .view
                    .team(self.team)
                    .members()
                    .filter(|s| s.is_alive() && s.id != self.id && s.mover.feet.distance(feet) < 4.0)
                    .map(|s| Neighbor {
                        pos: s.mover.feet,
                        vel: s.mover.velocity,
                        radius: 0.35,
                        id: s.id.0,
                        moving: flat(s.mover.velocity).length() > 0.5,
                    })
                    .collect();
                let steer = follower.steer(&agent, ctx.nav, &near, dt);
                let target = follower.target().unwrap_or(*dest);
                // Sprinting to cover may start close to it.
                let sprint_from = if self.urgent { 2.5 } else { 12.0 };
                let sprint_ok = *sprint && flat_dist(*dest, feet) > sprint_from;
                body.sprint_away = sprint_ok && self.urgent;
                body.dir = steer.dir;
                body.jump |= steer.jump;
                body.crouch |= steer.crouch;
                body.speed = Some(match steer.speed {
                    SpeedMode::Run if sprint_ok => SpeedMode::Sprint,
                    s => s,
                });
                if body.face.is_none() {
                    body.face = Some(target + Vec3::Y * 1.6);
                }
                let dest = *dest;
                let mut stage = match steer.status {
                    FollowStatus::Stuck(s) => s,
                    _ => 0,
                };
                match steer.status {
                    FollowStatus::Arrived => {
                        self.action = Action::Hold { until: now + 0.5, crouch: false };
                        self.stuck = Stuck::default();
                        self.rethink |= matches!(self.goal, Goal::TakeCover | Goal::Retreat);
                        return;
                    }
                    FollowStatus::NeedRepath => {
                        self.goto(ctx, me, dest, false, now);
                        return;
                    }
                    FollowStatus::Failed => {
                        self.notes.push(AgentNote::PathFailed { soldier: self.id, to: dest });
                        self.action = Action::Idle;
                        self.block(self.goal, now, 3.0);
                        self.rethink = true;
                        return;
                    }
                    _ => {}
                }
                stage = stage.max(self.watch_progress(me, now, dt, body));
                if stage == 3 && stage > self.stuck.stage {
                    // Giving up a second goal at the same spot: the spot is
                    // the problem (a gap behind a booth the nav does not know).
                    let n = match self.stuck_spot {
                        Some((at, n)) if flat_dist(at, feet) < 1.5 => n + 1,
                        _ => 1,
                    };
                    self.stuck_spot = Some((feet, n));
                    if n >= STUCK_SPOT_GIVE_UPS {
                        stage = 4;
                    }
                }
                if stage > self.stuck.stage {
                    self.stuck.stage = stage;
                    self.notes.push(AgentNote::Stuck { soldier: self.id, stage, at: feet });
                    match stage {
                        1 => {
                            self.stuck.side = if self.rng.chance(0.5) { 1.0 } else { -1.0 };
                            self.stuck.side_until = now + 0.5;
                            body.jump = true;
                        }
                        2 => {
                            self.goto(ctx, me, dest, false, now);
                            self.stuck.stage = 2;
                        }
                        3 => {
                            self.block(self.goal, now, 10.0);
                            self.action = Action::Idle;
                            self.rethink = true;
                        }
                        _ => {
                            // Warp to the nearest walkable floor, only where no
                            // human and no enemy could see either end.
                            let to = ctx
                                .nav
                                .nearest_walkable(feet, 4.0)
                                .or_else(|| ctx.nav.nearest_walkable(feet, TRAPPED_RADIUS))
                                .filter(|p| flat_dist(*p, feet) > 0.3);
                            if let Some(to) = to
                                && crate::perception::hidden_from_witnesses(ctx.view, self.team, &[feet, to])
                            {
                                self.warp_to = Some(to);
                                self.stuck_spot = None;
                                self.notes.push(AgentNote::Warped { soldier: self.id, from: feet, to });
                            }
                            self.action = Action::Idle;
                            self.block(self.goal, now, 10.0);
                            self.rethink = true;
                        }
                    }
                }
                if now < self.stuck.side_until {
                    let side = Vec3::new(-body.dir.z, 0.0, body.dir.x) * self.stuck.side;
                    body.dir = (body.dir * 0.3 + side).normalize_or_zero();
                }
            }
        }
    }

    /// Progress along the path under 30% of the commanded speed over about
    /// a second raises stuck stages at 0.75, 2, 5 and 12 s. The speed is
    /// scaled by the class's (`speed_scale`), so a B2 walking at its full
    /// 4.2 m/s is not stuck.
    fn watch_progress(&mut self, me: &Soldier, now: f32, dt: f32, body: &Body) -> u8 {
        if now < self.halt_until + 0.25 {
            // Stopped to shoot: not stuck; measure afresh afterwards.
            self.stuck.samples.clear();
            return 0;
        }
        if body.dir.length() < 0.1 || !me.mover.grounded && me.mover.air_time < 1.0 {
            return 0;
        }
        let s = &mut self.stuck;
        if s.samples.last().is_none_or(|(t, _)| now - t >= 0.25) {
            s.samples.push((now, me.mover.feet));
            if s.samples.len() > 5 {
                s.samples.remove(0);
            }
        }
        let (t0, p0) = s.samples[0];
        let span = now - t0;
        if span >= 0.75 {
            let speed = flat_dist(me.mover.feet, p0) / span;
            if speed < 0.3 * 5.0 * self.speed_scale {
                s.time += dt;
            } else {
                s.time = (s.time - 2.0 * dt).max(0.0);
                if s.time == 0.0 {
                    s.stage = 0;
                }
            }
        }
        match s.time {
            t if t >= 12.0 => 4,
            t if t >= 5.0 => 3,
            t if t >= 2.0 => 2,
            t if t >= 0.75 => 1,
            _ => 0,
        }
    }

    /// Aim, trigger and fight movement, then the input.
    #[allow(clippy::too_many_arguments)]
    fn fight_layer(
        &mut self,
        ctx: &Ctx<'_, '_>,
        me: &Soldier,
        gun: &WeaponState,
        class: &ClassSpec,
        now: f32,
        dt: f32,
        mut body: Body,
        input: &mut SoldierInput,
    ) {
        let p = ctx.profile;
        let eye = me.eye();
        let view_angles = Vec2::new(me.aim.view_yaw(), me.aim.view_pitch());
        let mut fire = false;
        let mut desired = None;
        let mut gain = 1.0;
        let mut pursuit = Vec2::ZERO;
        // Sprinting to cover the view follows the path; the target is kept.
        let target =
            self.target.filter(|_| !body.sprint_away).and_then(|t| self.perception.contact(t).copied().map(|c| (t, c)));
        if body.sprint_away && self.target.is_some() {
            // Back on it after the sprint: a re-acquisition, not a new target.
            self.reacquire = true;
        }
        let displacing = self.displacing;
        let mut engaged = None;
        if let Some((t, c)) = target {
            if now >= self.react_until {
                // The percept as seen (perception_lag old) while visible; the
                // lead below covers the lag. Lost targets are extrapolated.
                let seen_pos = if c.visible_now { c.pos } else { c.predicted(now) };
                let d = seen_pos.distance(eye);
                if self.trigger.for_target != Some(t) {
                    let slow = flat(c.vel).length() < 2.0;
                    // The level aims at slow targets' heads; a rifle made for
                    // headshots (the A280) at any target when aiming down
                    // sights (a hip spray at a head mostly misses).
                    let rifle = &class.bots;
                    let ads = d > p.ads_min_range && self.rng.chance(p.ads_chance);
                    let level_head = slow && self.rng.chance(p.head_chance);
                    let rifle_head = ads && self.rng.chance(rifle.head_chance_bonus[self.difficulty as usize]);
                    // Only at a head worth more than the torso (after the
                    // draws, so the random streams do not move): centre mass
                    // on a B2, and always with an E-5.
                    let worth = head_worth(ctx.view, class, t) >= HEAD_WORTH_MIN;
                    // The target's own limit too (the B1's chest beyond it).
                    let head_range = rifle.head_range.min(head_aim_range(ctx.view, t));
                    self.trigger = Trigger {
                        for_target: Some(t),
                        ads,
                        head: d < head_range && (level_head || rifle_head) && worth,
                        stop: self.rng.chance(p.counter_strafe),
                        ..Default::default()
                    };
                }
                if !self.aiming {
                    self.aiming = true;
                    if self.reacquire {
                        self.aim.reacquire();
                    } else {
                        let omega = screen_omega(eye, me.mover.velocity, c.pos, c.vel);
                        let turn = angle_between(me.view_dir(), c.pos - eye);
                        self.aim.acquire(p, omega, turn, &mut self.aim_rng);
                    }
                }
                let zone = if !c.visible_now || c.visible >= 1.0 {
                    if self.trigger.head { c.head } else { c.pos }
                } else {
                    c.aim_point
                };
                let shift = zone - c.pos;
                let bolt_speed = class.bolt.speed;
                let point = aim_point(seen_pos + shift, c.vel, eye, p.perception_lag, bolt_speed, p.lead);
                let omega = screen_omega(eye, Vec3::ZERO, c.pos, c.vel).length();
                let inputs = ErrorInputs {
                    target_omega: omega,
                    self_speed: flat(me.mover.velocity).length() / class.movement.run_speed.max(0.1),
                    view_omega: self.aim.view_omega(),
                    suppression: self.perception.suppression,
                };
                self.aim.track(p, &inputs, dt, &mut self.aim_rng);
                let want = self.aim.desired(eye, point);
                desired = Some(want);
                pursuit = self.pursuit(t, angles_to(eye, point), dt);
                engaged = Some((t, c, d, point, want));
            }
        } else if let Some(at) = self.suppress_point(ctx, now) {
            // Bursts at the last known position.
            let point = self
                .perception
                .contacts
                .iter()
                .filter(|c| c.predicted(now).distance(at) < 8.0)
                .map(|c| c.predicted(now))
                .next()
                .unwrap_or(at);
            let inputs = ErrorInputs {
                target_omega: 0.0,
                self_speed: flat(me.mover.velocity).length() / class.movement.run_speed.max(0.1),
                view_omega: self.aim.view_omega(),
                suppression: self.perception.suppression,
            };
            if self.aim.tau == 0.0 || self.trigger.for_target.is_some() {
                self.trigger = Trigger::default();
                self.aim.acquire(p, Vec2::ZERO, angle_between(me.view_dir(), point - eye), &mut self.aim_rng);
            }
            self.aim.track(p, &inputs, dt, &mut self.aim_rng);
            let want = self.aim.desired(eye, point);
            desired = Some(want);
            let err = angle_delta(want, view_angles).length();
            let d = point.distance(eye);
            let gate = 2.0 * (TORSO_RADIUS / d.max(1.0)).atan().to_degrees() * p.fire_gate + 1.0;
            let world = ctx.view.world();
            if self.trigger.in_burst {
                fire = now - self.trigger.burst_started < 1.5 && line_of_fire(world, eye, eye + me.view_dir() * d);
                if !fire {
                    self.trigger.in_burst = false;
                    self.trigger.pause_until = now + self.rng.range(0.6, 1.4);
                }
            } else if now >= self.trigger.pause_until
                && err < gate
                && d < p.max_engage_range
                && line_of_fire(world, eye, eye + me.view_dir() * d)
            {
                self.trigger.in_burst = true;
                self.trigger.burst_started = now;
                fire = true;
            }
            if fire && self.blocked_by_friend(ctx, me, eye, point) {
                fire = false;
            }
        } else {
            self.aim.idle(dt);
            self.aiming = false;
        }

        if engaged.is_none() {
            self.track_rate = None;
            self.err_ratio = f32::INFINITY;
        }
        if let Some((t, c, d, point, want)) = engaged {
            let r_torso = (TORSO_RADIUS / d.max(0.5)).atan().to_degrees();
            let gate = p.fire_gate * r_torso + 0.3;
            let err = angle_delta(want, view_angles).length();
            self.err_ratio = err / gate.max(1e-3);
            let seen = c.visible_now && c.source == Source::Seen;
            let in_range = d <= p.max_engage_range;
            let wants_ads = self.trigger.ads && !matches!(body.speed, Some(SpeedMode::Sprint));
            body.ads |= wants_ads;
            // Fires once the sights are half up.
            let ads_ready = !wants_ads || gun.ads >= 0.5;
            let speed_frac = flat(me.mover.velocity).length() / class.movement.run_speed.max(0.1);
            let winput = WeaponInput {
                speed_frac,
                airborne: !me.mover.grounded,
                crouched: me.mover.crouched,
                ..Default::default()
            };
            // Stop to shoot (the moving penalty starts at a quarter of run
            // speed): hold the trigger until slowed, or until patience runs out.
            let steady = !self.trigger.stop
                || speed_frac <= class.weapon.spread.move_threshold
                || self.trigger.stop_since.is_some_and(|t0| now - t0 >= p.stop_wait);
            let mut wants = false;
            if self.trigger.in_burst {
                let spread = gun.spread(&winput, &class.weapon);
                let early = self.difficulty == Difficulty::Elite && spread > 1.5 * r_torso && gun.since_shot < 0.3;
                let lost = !seen || err > 2.5 * gate.max(1.0);
                let blocked = || !line_of_fire(ctx.view.world(), eye, eye + me.view_dir() * d);
                if self.trigger.burst_left == 0 || early || lost || gun.clip == 0 || blocked() {
                    self.trigger.in_burst = false;
                    // Wait for the weapon's own recovery: `burst_discipline`
                    // of the bloom, scaled by the rifle's `pause_scale`. (Not
                    // for the first-shot base: a bot's aim error is many
                    // times that 0.1 degree, so waiting for it only costs
                    // shots; the lab measured 13% fewer, at equal accuracy.)
                    let s = &class.weapon.spread;
                    let keep = gun.bloom * (1.0 - p.burst_discipline.clamp(0.0, 1.0));
                    let level = self.difficulty as usize;
                    let pause = gun.time_until_bloom(keep, s).min(2.0) * class.bots.pause_scale[level];
                    self.trigger.pause_until = now + pause;
                } else {
                    wants = true;
                    fire = steady;
                }
            } else if seen
                && in_range
                && now >= self.trigger.pause_until
                && err < gate
                && ads_ready
                && gun.clip > 0
                && line_of_fire(ctx.view.world(), eye, eye + me.view_dir() * d)
            {
                wants = true;
                if steady {
                    // Burst lengths by range are the rifle's: the E-11
                    // bursts, the A280 taps at range.
                    let rifle = &class.bots;
                    let [lo, hi] = match d {
                        d if d < 12.0 => rifle.close_burst,
                        d if d < 25.0 => rifle.mid_burst,
                        _ => rifle.long_burst,
                    };
                    let n = lo + self.rng.below((hi.max(lo) - lo + 1) as usize) as u32;
                    self.trigger.burst_left = n.max(1);
                    self.trigger.in_burst = true;
                    self.trigger.burst_started = now;
                    fire = true;
                }
            }
            // Stop once the sights are closing on the target (within a few
            // times the fire gate), not once they have settled: the stop
            // overlaps the last of the aim, as a player's counter-strafe does.
            let closing = err < 4.0 * gate.max(1.0);
            let ready = seen && in_range && closing && now >= self.trigger.pause_until && gun.clip > 0;
            if displacing {
                // Moving to a new position: no stop, no trigger.
                fire = false;
                self.trigger.in_burst = false;
                self.trigger.stop_since = None;
            } else if (wants || ready) && self.trigger.stop {
                self.trigger.stop_since.get_or_insert(now);
                self.halt_until = now + 0.1;
            } else {
                self.trigger.stop_since = None;
            }
            if fire && self.blocked_by_friend(ctx, me, eye, point) {
                fire = false;
                self.trigger.in_burst = false;
                // A friend in the line for a moment: step out of it.
                let since = *self.friend_block.get_or_insert(now);
                if now - since >= FRIEND_BLOCK && ctx.mode != Mode::Duel && !displacing {
                    self.unblock_until = now + self.rng.range(0.4, 0.7);
                    self.friend_block = None;
                }
            } else if !wants {
                self.friend_block = None;
            }
            if body.fight_moves || ctx.mode == Mode::Duel {
                self.fight_moves(ctx, me, t, d, now, &mut body);
            }
            // Fighting from where it stands at range: crouched and still.
            if now < self.stand_until && d > JIGGLE_RANGE && matches!(self.goal, Goal::Engage(_)) {
                body.crouch = true;
                body.dir = Vec3::ZERO;
            }
            let unblocking = now < self.unblock_until && !displacing && self.sidestep(ctx, me, eye, point, &mut body);
            if now < self.halt_until && ctx.mode != Mode::Duel && !displacing && !unblocking {
                self.stop_body(me, class, p, &mut body);
            }
        }

        if desired.is_none() {
            // Relaxed looking around turns slower, unless shot at or alerted.
            gain =
                if self.perception.under_fire(now, 1.0) || self.perception.level >= Level::Alert { 0.8 } else { 0.6 };
            desired = body.face.map(|f| {
                let a = angles_to(eye, f);
                Vec2::new(a.x, a.y.clamp(-35.0, 35.0))
            });
        }
        let want = desired.unwrap_or(view_angles);
        self.last_desired = want;
        let look = self.aim.drive(p, view_angles, want, pursuit, gain, now, dt);
        let yaw_next = view_angles.x - look.x;

        // The input.
        let mut wish = Vec2::ZERO;
        if body.dir.length() > 1e-3 {
            wish = wish_in_view(body.dir, yaw_next);
            let m = body.dir.length().min(1.0);
            wish = wish.normalize_or_zero() * m;
        }
        let speed = body.speed.unwrap_or(SpeedMode::Run);
        let sprint = speed == SpeedMode::Sprint && !fire && !body.ads && wish.y > 0.5;
        let crouch = body.crouch || speed == SpeedMode::CrouchWalk;
        // Over the default, so fields the simulation adds stay default.
        #[allow(clippy::needless_update)]
        let out = SoldierInput {
            wish,
            look,
            jump_pressed: body.jump,
            jump_held: body.jump,
            crouch,
            crouch_pressed: crouch && !self.prev_crouch,
            sprint,
            walk: speed == SpeedMode::Walk,
            fire,
            ads: body.ads && !sprint,
            reload_pressed: body.reload && !fire,
            warp: self.warp_to.take(),
            ..Default::default()
        };
        *input = out;
        // S3: hold interact for a revive or repair (`support`); slots,
        // grenades, packs and the rocket rule (`arms`).
        support::finish_input(self, ctx, me, now, input);
        arms::fire_control(self, ctx, me, now, input);
        self.prev_crouch = crouch;
        self.fire_known = fire
            && match self.goal {
                _ if self.target.is_none() => self
                    .suppress_point(ctx, now)
                    .is_some_and(|at| self.perception.contacts.iter().any(|c| c.predicted(now).distance(at) < 8.0)),
                _ => self.target.is_some_and(|t| self.perception.contact(t).is_some()),
            };
    }

    /// Where to fire without a target in sight: the suppress goal's point,
    /// or, peeking from cover on the squad's contact drill, an enemy a
    /// friend called out (or the bot saw) near the drill's threat in the
    /// last few seconds: fire back from cover at what the squad knows.
    fn suppress_point(&self, ctx: &Ctx<'_, '_>, now: f32) -> Option<Vec3> {
        match self.goal {
            Goal::Suppress(at) => Some(at),
            Goal::TakeCover if matches!(self.action, Action::Peek { .. }) && self.target.is_none() => {
                let MemberOrder::TakeCover(at) = ctx.order else { return None };
                self.perception
                    .contacts
                    .iter()
                    .filter(|c| {
                        c.soldier.is_some() && c.age(now) < PEEK_FIRE_AGE && c.predicted(now).distance(*at) < 8.0
                    })
                    .min_by(|a, b| a.age(now).total_cmp(&b.age(now)))
                    .map(|c| c.predicted(now))
            }
            _ => None,
        }
    }

    /// The aim point's angular velocity (yaw, pitch deg/s), smoothed.
    fn pursuit(&mut self, target: SoldierId, angles: Vec2, dt: f32) -> Vec2 {
        let (rate, prev) = match self.track_rate {
            Some((t, rate, prev)) if t == target => {
                let raw = angle_delta(angles, prev) / dt.max(1e-4);
                let alpha = 1.0 - (-dt / 0.05f32).exp();
                (rate + (raw - rate) * alpha, angles)
            }
            _ => (Vec2::ZERO, angles),
        };
        self.track_rate = Some((target, rate, prev));
        rate
    }

    /// Stops the body to shoot: lets go of the keys, or taps the opposite
    /// key while still moving fast (`counter_tap`, a counter-strafe), and
    /// tells the path follower it is not stuck.
    fn stop_body(&mut self, me: &Soldier, class: &ClassSpec, p: &BotProfile, body: &mut Body) {
        let v = flat(me.mover.velocity);
        let slow = 0.5 * class.weapon.spread.move_threshold * class.movement.run_speed;
        body.dir = if p.counter_tap && v.length() > slow { -v.normalize() } else { Vec3::ZERO };
        body.speed = Some(SpeedMode::Run);
        body.jump = false;
        if let Action::Goto { follower, .. } = &mut self.action {
            follower.hold(0.3);
        }
    }

    /// Strafing, crouching and jumping in a fight (the trigger stops the
    /// body for its bursts, see [`Bot::stop_body`]).
    fn fight_moves(&mut self, ctx: &Ctx<'_, '_>, me: &Soldier, t: SoldierId, d: f32, now: f32, body: &mut Body) {
        let p = ctx.profile;
        if ctx.mode == Mode::Duel {
            return;
        }
        let feet = me.mover.feet;
        if self.fight.for_target != Some(t) {
            let in_cover = self.script.spot.is_some();
            self.fight = FightMove {
                for_target: Some(t),
                sign: if self.rng.chance(0.5) { 1.0 } else { -1.0 },
                reverse_at: now + self.rng.range(0.4, 1.2),
                crouch: d > 20.0 && !in_cover && self.rng.chance(p.crouch_chance),
                next_jump: now + self.rng.range(0.5, 1.5),
            };
        }
        if self.fight.crouch && d > 20.0 {
            body.crouch = true;
            return;
        }
        if now >= self.fight.reverse_at {
            self.fight.sign = -self.fight.sign;
            self.fight.reverse_at = now + self.rng.range(0.4, 1.2);
        }
        let right = view_right(me.aim.view_yaw());
        let mut dir = right * self.fight.sign;
        let objective = match self.goal {
            Goal::Capture(p) | Goal::Defend(p) => Some(p.index()),
            _ => match ctx.squad_order {
                SquadOrder::Attack(p) | SquadOrder::Defend(p) => Some(p.index()),
                SquadOrder::None => None,
            },
        };
        let ok = |dir: Vec3| {
            let ahead = feet + dir * 1.5;
            ctx.nav.walkable_line(feet, ahead)
                && objective
                    .is_none_or(|o| !in_region(ctx.view.scene(), o, feet) || in_region(ctx.view.scene(), o, ahead))
        };
        if !ok(dir) {
            self.fight.sign = -self.fight.sign;
            dir = -dir;
            if !ok(dir) {
                return;
            }
        }
        body.dir = dir;
        body.speed = Some(SpeedMode::Run);
        let hurt = me.health < 0.5 * me.max_health;
        if p.combat_jump && hurt && d < 12.0 && now >= self.fight.next_jump {
            body.jump = true;
            self.fight.next_jump = now + self.rng.range(1.0, 2.5);
        }
    }

    /// A step across the line of fire (out of a friend's way), on the side
    /// away from the nearest friend in it when there is room; false when
    /// there is none either way.
    fn sidestep(&mut self, ctx: &Ctx<'_, '_>, me: &Soldier, eye: Vec3, point: Vec3, body: &mut Body) -> bool {
        let feet = me.mover.feet;
        let across = flat(point - eye).normalize_or(Vec3::Z).cross(Vec3::Y);
        let friend = ctx
            .view
            .team(self.team)
            .members()
            .filter(|s| s.id != me.id && s.is_alive() && s.mover.feet.distance(feet) < eye.distance(point))
            .min_by(|a, b| {
                let k = |s: &Soldier| segment_distance(eye, point, s.mover.feet, s.mover.feet + Vec3::Y * 1.6);
                k(a).total_cmp(&k(b))
            })
            .map(|s| s.mover.feet);
        let first = match friend {
            Some(f) if flat(f - feet).dot(across) > 0.0 => -1.0,
            _ => 1.0,
        };
        for sign in [first, -first] {
            let dir = across * sign;
            if ctx.nav.walkable_line(feet, feet + dir * 1.5) {
                body.dir = dir;
                body.speed = Some(SpeedMode::Run);
                return true;
            }
        }
        false
    }

    /// True when the line of fire passes within 0.5 m of a friend.
    fn blocked_by_friend(&self, ctx: &Ctx<'_, '_>, me: &Soldier, eye: Vec3, point: Vec3) -> bool {
        let d = eye.distance(point);
        ctx.view.team(self.team).members().any(|s| {
            s.id != me.id
                && s.is_alive()
                && s.mover.feet.distance(eye) < d + 2.0
                && segment_distance(eye, point, s.mover.feet + Vec3::Y * 0.3, s.mover.feet + Vec3::Y * 1.6) < 0.5 + 0.4
        })
    }

    /// The desired view of the last tick (debug).
    pub fn desired_view(&self) -> Vec2 {
        self.last_desired
    }
}

/// Whether cover at `spot` still hides a bot (crouched) from a threat
/// estimated at `threat` as seen from `eye`: hidden from the estimate
/// itself, or from most of the points 15 degrees either side of its line
/// at 10, 20 and 40 m (an estimate is a direction and a guessed range).
fn cover_holds(world: &SceneWorld, spot: Vec3, eye: Vec3, threat: Vec3) -> bool {
    if hides(world, spot, threat).0 {
        return true;
    }
    let to = threat - eye;
    let run = flat(to).length().max(1.0);
    let dir = flat(to) / run;
    let slope = to.y / run;
    let mut hidden = 0;
    for deg in [-15.0f32, 0.0, 15.0] {
        let (sn, cs) = deg.to_radians().sin_cos();
        let d2 = Vec3::new(dir.x * cs + dir.z * sn, 0.0, -dir.x * sn + dir.z * cs);
        for d in [10.0, 20.0, 40.0] {
            hidden += usize::from(hides(world, spot, eye + d2 * d + Vec3::Y * slope * d).0);
        }
    }
    hidden >= 5
}

/// The nearest point a short walk from cover `spot` whose standing eye
/// sees `threat` (12 directions at 1.2, 2.0 and 2.8 m), for a step-out peek.
fn step_out(world: &SceneWorld, nav: &NavMesh, spot: Vec3, threat: Vec3) -> Option<Vec3> {
    let to = flat(threat - spot).normalize_or(Vec3::Z);
    for r in STEP_OUT_RANGE {
        for k in 0..12 {
            // Sideways first (around the cover's edge), then back and forth.
            let deg = [90.0f32, -90.0, 60.0, -60.0, 120.0, -120.0, 30.0, -30.0, 150.0, -150.0, 0.0, 180.0][k];
            let (sn, cs) = deg.to_radians().sin_cos();
            let dir = Vec3::new(to.x * cs + to.z * sn, 0.0, -to.x * sn + to.z * cs);
            let q = spot + dir * r;
            // Nothing in the way at knee height and floor under the point
            // (cover spots hug walls and may sit just off the nav mesh).
            if world.clear_line(q + Vec3::Y * STAND_EYE, threat)
                && world.clear_line(spot + Vec3::Y * 0.5, q + Vec3::Y * 0.5)
                && nav.nearest_walkable(q, 0.5).is_some()
            {
                return Some(q);
            }
        }
    }
    None
}

/// True when a bolt from `eye` toward `point` would fly at least 85% of the
/// way before the world stops it (the bot can see its own line of fire).
fn line_of_fire(world: &SceneWorld, eye: Vec3, point: Vec3) -> bool {
    let d = point - eye;
    let len = d.length();
    len < 1e-3 || world.ray(eye, d / len, len * LINE_OF_FIRE).is_none()
}

/// True when any post changed hands in the view's last tick.
pub fn post_changed(view: &MatchView<'_>) -> bool {
    view.public_events().any(|e| matches!(e, MatchEvent::PostCaptured { .. } | MatchEvent::PostNeutralized { .. }))
}

/// A destination on the navigation data near `dest`: `dest` itself when it
/// snaps, else the walkable floor under it (a capture region's centre hangs
/// in the air), else the nearest walkable point within 8 m.
fn walkable_goal(nav: &NavMesh, world: &battle_sim::SceneWorld, dest: Vec3) -> Option<Vec3> {
    if nav.nearest_walkable(dest, 3.0).is_some() {
        return Some(dest);
    }
    if let Some(y) = crate::util::floor_at(world, dest.x, dest.z, dest.y + 0.5, dest.y - 20.0)
        && let Some(p) = nav.nearest_walkable(Vec3::new(dest.x, y, dest.z), 3.0)
    {
        return Some(p);
    }
    nav.nearest_walkable(dest, 8.0)
}

#[cfg(test)]
mod line_of_fire_tests {
    use super::*;

    #[test]
    fn a_wall_in_front_blocks_the_line_of_fire_but_cover_near_the_target_does_not() {
        let scene = battle_scene::test_arena();
        let world = SceneWorld::build(&scene);
        // The arena wall along z = 20 (x -15..15, 3 m high).
        let eye = Vec3::new(0.0, 1.8, 19.0);
        assert!(!line_of_fire(&world, eye, Vec3::new(0.0, 1.2, 40.0)), "the wall a metre ahead");
        // Shooting at a contact just behind the wall from 30 m: the bolt flies 29 m of 31.
        let far = Vec3::new(0.0, 1.8, -10.0);
        assert!(line_of_fire(&world, far, Vec3::new(0.0, 1.2, 21.0)), "suppressing cover by the target");
        assert!(line_of_fire(&world, eye, eye + Vec3::new(0.0, 0.0, -10.0)), "open ground");
    }

    /// R1 review: a bot behind the block, shot at by someone the block hides,
    /// keeps its cover although its estimate of the shooter is 12 degrees
    /// off (or 25, at a wrong range); a bot in the open does not.
    #[test]
    fn cover_holds_under_an_estimate_error() {
        let scene = battle_scene::test_arena();
        let world = SceneWorld::build(&scene);
        // The block spans x -12..-8, z -4..4, 3 m tall.
        let spot = Vec3::new(-12.6, 0.0, 1.0);
        let eye = spot + Vec3::Y * 1.75;
        let shooter = Vec3::new(10.0, 1.2, 0.0);
        let off = |deg: f32, d: f32| {
            let to = flat(shooter - eye).normalize();
            let (s, c) = deg.to_radians().sin_cos();
            eye + Vec3::new(to.x * c + to.z * s, 0.0, -to.x * s + to.z * c) * d - Vec3::Y * 0.55
        };
        assert!(hides(&world, spot, shooter).0, "the block hides the bot from the shooter");
        for (deg, d) in [(12.0, 23.0), (-12.0, 23.0), (25.0, 40.0), (12.0, 30.0)] {
            assert!(cover_holds(&world, spot, eye, off(deg, d)), "{deg} deg at {d} m");
        }
        let open = Vec3::new(-16.0, 0.0, 9.0);
        assert!(!cover_holds(&world, open, open + Vec3::Y * 1.75, shooter));
    }

    /// Droids resist suppression at half strength in cover too (CW1b
    /// review): the same near miss adds half the pinning suppression to a
    /// bot whose class takes 0.5 of it.
    #[test]
    fn cover_suppression_reaches_a_droid_at_half_strength() {
        let p = BotProfile::for_difficulty(Difficulty::Normal);
        let landed = |scale: f32| {
            let mut bot = Bot::new(SoldierId(0), TeamId::ONE, Difficulty::Normal, None, 1);
            bot.goal = Goal::TakeCover;
            bot.script.phase = 2;
            bot.perception.suppression_scale = scale;
            bot.perception.near_misses = vec![(Vec3::ZERO, false)];
            bot.perception.impacts_near = 1;
            bot.cover_state(&p, 0.0, 0.0);
            bot.cover_suppression
        };
        let (clone, droid) = (landed(1.0), landed(0.5));
        assert!(clone > 0.0 && clone < p.pinned_at, "one miss does not pin: {clone}");
        assert_eq!(droid, 0.5 * clone);
    }
}
