//! `battle-ai`: the bots' brains. See `docs/design/s2-bots.md`, "Combat AI".
//!
//! [`Brains`] implements [`battle_sim::Agents`]: each tick it turns what
//! every bot perceived into a [`battle_sim::SoldierInput`], exactly the
//! input a human produces (movement wish, mouse look in degrees, buttons),
//! so bots move, aim and shoot through the same controller, `Aim`, spread
//! and recoil as the player.
//!
//! The design's layers: [`perception`] (the only reader of true enemy
//! positions: sight with awareness, hearing, memory, squad callouts), an
//! aim model ([`aim`]: an Ornstein-Uhlenbeck error over a spring "hand",
//! reaction times, recoil compensation), burst discipline and utility
//! goals with hysteresis over a small action machine (go to, hold, peek,
//! duck, turn) in [`brain`], Killzone-style position evaluation for cover
//! ([`tactics`]), [`squad`]s and a team [`commander`]. Every difficulty
//! number is in [`profile`]; [`duel`] measures the aim.
//!
//! Spoken callouts (R1, `docs/design/reactive-bots.md` 3.6): "Taking fire"
//! and "Man down" carry the caller's own direction estimate to its squad
//! (any distance) and to team mates within 30 m (a shout, 0.2 s later),
//! after the caller's `callout_delay` times U(0.8, 1.3), and start the
//! squad's contact drill; the other lines are only heard and shown. A bot
//! speaks at most once per 3 s (urgent lines once per 2 s); the same line
//! is not shown again within 30 m for 4 s or by the same squad for 8 s.
//! A squad mate killed outright (no time to call) is still known to its
//! squad at any distance (the kill feed and the team's own positions): each
//! mate hears of it after its callout delay, with only its own idea of
//! where the shooting is (a gunshot it heard), and turns to it. (It does
//! not start the squad's drill: drills on every death at any range stalled
//! attacks on posts, captures per minute down a fifth in the lab.)
//!
//! Each tick runs squads, callouts and commanders serially, then the
//! sight pass (rays shared between the two directions of a pair), then
//! every bot in parallel: a bot reads the view and writes only its own
//! state and input slot, with its own random streams, so the result does
//! not depend on the number of threads.
//!
//! S3 (`docs/design/s3-classes.md` section 3) adds serial team passes
//! ([`passes`]: revive claims, grenade bookkeeping, the human's orders) and
//! moves squad forming to [`formation`]; each build module owns its own
//! files and this one stays as the skeleton left it.

pub mod aim;
pub mod brain;
pub mod commander;
pub mod duel;
pub mod formation;
pub mod passes;
pub mod perception;
pub mod profile;
pub mod squad;
pub mod tactics;
#[cfg(test)]
mod testkit;
mod util;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use battle_nav::NavMesh;
use battle_sim::agents::{AgentNote, CalloutKind};
use battle_sim::rng::{SimRng, tag};
use battle_sim::weapon::WeaponState;
use battle_sim::{Agents, Difficulty, MatchSetup, MatchView, PostId, SoldierId, SoldierInput, TeamId};
use glam::Vec3;
use rayon::prelude::*;

use crate::brain::{Bot, Ctx, Mode};
use crate::commander::{COMMANDER_PERIOD, CommanderInputs, KnownEnemy, PostInfo, SquadInfo};
use crate::perception::{Contact, SightCache, Viewer, sight_due};
use crate::profile::Profiles;
use crate::squad::{MemberOrder, MemberState, SQUAD_PERIOD, Squad, SquadInputs, SquadOrder};
use crate::util::post_centre;

/// How the bots of a match are set up.
#[derive(Debug, Clone, PartialEq)]
pub struct AiSettings {
    /// Per team slot.
    pub difficulty: [Difficulty; 2],
    pub seed: u64,
    /// Difficulty overrides (`assets/difficulty.ron` by default); `None`
    /// uses the built-in numbers only.
    pub profile_path: Option<PathBuf>,
}

impl AiSettings {
    /// The match's difficulties and seed, with the shipped override file.
    pub fn from_setup(setup: &MatchSetup) -> AiSettings {
        AiSettings {
            difficulty: [setup.teams[0].difficulty, setup.teams[1].difficulty],
            seed: setup.seed,
            profile_path: Some(profile::default_path()),
        }
    }
}

/// What a bot is doing, for the debug overlay and lab dumps.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BotDebug {
    pub difficulty: Difficulty,
    /// The current goal (`capture cp3`, `take cover`...).
    pub goal: String,
    /// The current action (`goto`, `hold`, `peek left`...).
    pub action: String,
    pub target: Option<SoldierId>,
    /// Awareness of each enemy it is noticing or has noticed, 0..1.
    pub awareness: Vec<(SoldierId, f32)>,
    /// Remembered contacts: who (if known), where, seconds since seen.
    pub contacts: Vec<(Option<SoldierId>, Vec3, f32)>,
    /// The path being followed.
    pub path: Vec<Vec3>,
    pub cover: Option<Vec3>,
    /// Current aim error, degrees.
    pub aim_error: f32,
    /// Still inside the reaction time for the current target.
    pub reacting: bool,
    /// The squad's behaviour and this bot's order (`suppress`, `flank`...).
    pub squad: String,
    /// Current aim error spread, degrees.
    pub sigma: f32,
    /// Suppression from near misses.
    pub suppression: f32,
    /// Whether the trigger aims at the current target's head (not its
    /// chest); `None` while it aims at nobody.
    pub aim_head: Option<bool>,
}

/// A cheap look at what a bot is doing, for the lab's per-tick metrics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BotBrief {
    /// [`brain::Goal::name`].
    pub goal: &'static str,
    /// [`brain::Action::name`].
    pub action: &'static str,
    pub target: Option<SoldierId>,
    /// The cover spot of the current cover goal.
    pub cover: Option<Vec3>,
    /// Threat level: 0 calm, 1 alert, 2 danger, 3 pinned.
    pub level: u8,
    pub squad: Option<usize>,
    /// The bot remembers an enemy (a contact under 6 s old) within 60 m.
    pub threat_near: bool,
}

/// AI cost, wall clock (never used for decisions).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AiTiming {
    pub ticks: u64,
    /// Mean milliseconds per `think`.
    pub mean_ms: f64,
    pub max_ms: f64,
    /// Line-of-sight rays cast by the sight pass, and pairs answered from the cache.
    pub rays: u64,
    pub cached: u64,
    /// Mean milliseconds per tick in squads and commanders, the sight pass, and the bots.
    pub serial_ms: f64,
    pub sight_ms: f64,
    pub bots_ms: f64,
}

/// A team mate's urgent callout on its way to one recipient.
#[derive(Debug, Clone, PartialEq)]
struct PendingCall {
    due: f32,
    to: SoldierId,
    from: SoldierId,
    kind: CalloutKind,
    pos: Vec3,
    estimate: Option<Vec3>,
}

/// A callout reaches team mates within this of the caller (a shout), metres.
pub const SHOUT_RANGE: f32 = 30.0;
/// Extra delay of a shout over the squad's radio, seconds.
const SHOUT_DELAY: f32 = 0.2;
/// Each recipient hears a callout up to this much later than the others, seconds.
const ROLE_STAGGER: f32 = 0.25;
/// A bot speaks at most once per this, and urgent lines once per
/// [`URGENT_GAP`], seconds.
const CALL_GAP: f32 = 3.0;
const URGENT_GAP: f32 = 2.0;
/// A line is not shown again within this distance and time, or by the same
/// squad within [`SQUAD_REPEAT`] seconds.
const REPEAT_RANGE: f32 = 30.0;
const REPEAT_SECONDS: f32 = 4.0;
const SQUAD_REPEAT: f32 = 8.0;
/// Squads flanking at once, per team (B10's cap).
const TEAM_FLANKERS: usize = 2;

/// A team's commander state.
#[derive(Debug, Clone, Default)]
struct Commander {
    next_plan: f32,
}

/// Every bot of a match.
pub struct Brains {
    nav: Arc<NavMesh>,
    profiles: Profiles,
    /// Per soldier slot; `None` for the human.
    bots: Vec<Option<Bot>>,
    /// Why the override file was not used, if it was not.
    profile_error: Option<String>,
    squads: Vec<Squad>,
    /// Per soldier slot.
    orders: Vec<MemberOrder>,
    commanders: [Commander; 2],
    sight: SightCache,
    claims: Vec<(SoldierId, Vec3)>,
    notes: Vec<AgentNote>,
    post_names: Vec<String>,
    /// Spawn choices recently made: (post, match seconds).
    spawn_cache: Vec<Option<(Option<PostId>, f32)>>,
    now: f32,
    pub(crate) mode: Mode,
    /// Rifle states that replace the soldiers' own (duels without weapons).
    pub(crate) guns: Vec<(SoldierId, WeaponState)>,
    timing: AiTiming,
    total_ms: f64,
    sections: [f64; 3],
    parallel: bool,
    /// Urgent callouts on their way, and squad drills to start.
    calls: Vec<PendingCall>,
    alarms: Vec<(f32, usize, Vec3)>,
    call_rng: SimRng,
    /// Per soldier: when it last spoke, and last spoke urgently.
    last_call: Vec<(f32, f32)>,
    /// Lines shown lately: when, what, where, by which squad.
    lines: Vec<(f32, CalloutKind, Vec3, Option<usize>)>,
    // S3, one owner each (`passes`).
    /// Per team slot: revive claims and the downed (t3-support).
    pub(crate) support: [passes::support::TeamSupport; 2],
    /// Per team slot: grenade bookkeeping (arms).
    pub(crate) arms: [passes::arms::TeamArms; 2],
    /// Per squad: the human's standing order (squads-orders).
    pub(crate) commands: Vec<passes::orders::SquadCommand>,
}

impl Brains {
    /// Brains for every bot in `view`'s roster.
    pub fn new(view: &MatchView<'_>, nav: Arc<NavMesh>, settings: AiSettings) -> Brains {
        let (profiles, profile_error) = match &settings.profile_path {
            Some(p) => match Profiles::load(p) {
                Ok(p) => (p, None),
                Err(e) => (Profiles::default(), Some(e.to_string())),
            },
            None => (Profiles::default(), None),
        };
        let roster: Vec<_> = view.roster().collect();
        let (squads, squad_of) = formation::form_squads(view, settings.seed);
        let commands = vec![passes::orders::SquadCommand::default(); squads.len()];
        let bots = roster
            .iter()
            .map(|r| {
                (r.control == battle_sim::soldier::Control::Bot).then(|| {
                    Bot::new(r.id, r.team, settings.difficulty[r.team.slot()], squad_of[r.id.index()], settings.seed)
                })
            })
            .collect();
        Brains {
            nav,
            profiles,
            bots,
            profile_error,
            squads,
            orders: vec![MemberOrder::None; roster.len()],
            commanders: [Commander { next_plan: 0.0 }, Commander { next_plan: COMMANDER_PERIOD / 2.0 }],
            sight: SightCache::default(),
            claims: Vec::new(),
            notes: Vec::new(),
            post_names: view.scene().command_posts.iter().map(|c| c.name.clone()).collect(),
            spawn_cache: vec![None; roster.len()],
            now: view.time(),
            mode: Mode::Match,
            guns: Vec::new(),
            timing: AiTiming::default(),
            total_ms: 0.0,
            sections: [0.0; 3],
            parallel: false,
            calls: Vec::new(),
            alarms: Vec::new(),
            call_rng: SimRng::stream(settings.seed, tag::SQUAD, 1 << 20),
            last_call: vec![(f32::NEG_INFINITY, f32::NEG_INFINITY); roster.len()],
            lines: Vec::new(),
            support: Default::default(),
            arms: Default::default(),
            commands,
        }
    }

    /// Who claimed downed soldier `id` for a revive and how far away it is,
    /// metres (S3: the downed HUD's "medic en route, 14 m").
    pub fn revive_claim_on(&self, id: SoldierId) -> Option<(SoldierId, f32)> {
        passes::support::claim_on(self, id)
    }

    /// The human's fireteam: its order and each bot's state (S3: the HUD's
    /// fireteam panel).
    pub fn squad_status(&self, human: SoldierId) -> Option<passes::orders::SquadStatus> {
        passes::orders::status(self, human)
    }

    pub fn nav(&self) -> &Arc<NavMesh> {
        &self.nav
    }

    pub fn profiles(&self) -> &Profiles {
        &self.profiles
    }

    /// Replaces the difficulty profiles (the app reloads `difficulty.ron`
    /// while it runs); bots use them from their next decision.
    pub fn set_profiles(&mut self, profiles: Profiles) {
        self.profiles = profiles;
        self.profile_error = None;
    }

    /// Why the difficulty override file was not used.
    pub fn profile_error(&self) -> Option<&str> {
        self.profile_error.as_deref()
    }

    /// What bot `id` is doing.
    pub fn debug(&self, id: SoldierId) -> Option<BotDebug> {
        let bot = self.bots.get(id.index())?.as_ref()?;
        let now = self.now;
        let squad = bot.squad.map_or(String::new(), |s| {
            let order = match &self.orders[id.index()] {
                MemberOrder::None => "none",
                MemberOrder::Follow(_) => "follow",
                MemberOrder::Suppress(_) => "suppress",
                MemberOrder::TakeCover(_) => "take cover",
                MemberOrder::Advance(_) => "advance",
                MemberOrder::Flank { .. } => "flank",
                MemberOrder::Regroup(_) => "regroup",
                MemberOrder::Hold(_) => "hold",
                MemberOrder::ReviveMe(_) => "revive",
            };
            format!("{} ({order})", self.squads[s].behaviour.name())
        });
        Some(BotDebug {
            difficulty: bot.difficulty,
            goal: bot.goal.label(&self.post_names),
            action: bot.action.label(),
            target: bot.target,
            awareness: bot.perception.awareness.clone(),
            contacts: bot.perception.contacts.iter().map(|c| (c.soldier, c.predicted(now), c.age(now))).collect(),
            path: bot.path(),
            cover: bot.cover(),
            aim_error: bot.aim.e.length(),
            reacting: bot.reacting(now),
            squad,
            sigma: bot.aim.sigma,
            suppression: bot.perception.suppression,
            aim_head: bot.aims_at_head(),
        })
    }

    /// A cheap summary of what bot `id` is doing (the lab samples it every tick).
    pub fn brief(&self, id: SoldierId) -> Option<BotBrief> {
        let bot = self.bots.get(id.index())?.as_ref()?;
        let now = self.now;
        let eye = bot.perception.eye();
        Some(BotBrief {
            goal: bot.goal.name(),
            action: bot.action.name(),
            target: bot.target,
            cover: bot.cover(),
            level: bot.level(now),
            squad: bot.squad,
            threat_near: bot
                .perception
                .contacts
                .iter()
                .any(|c| c.age(now) < 6.0 && c.predicted(now).distance(eye) < 60.0),
        })
    }

    /// True when bot `id` has a contact of `enemy` under `secs` old (or in sight).
    pub fn knows(&self, id: SoldierId, enemy: SoldierId, secs: f32) -> bool {
        let Some(Some(bot)) = self.bots.get(id.index()) else { return false };
        bot.perception.contact(enemy).is_some_and(|c| c.visible_now || c.age(self.now) <= secs)
    }

    /// The percepts of bot `id`.
    pub fn perception(&self, id: SoldierId) -> Option<&perception::Perception> {
        Some(&self.bots.get(id.index())?.as_ref()?.perception)
    }

    /// The commander's order for each squad of a team: (members, order).
    pub fn squad_orders(&self, team: TeamId) -> Vec<(Vec<SoldierId>, SquadOrder)> {
        self.squads.iter().filter(|s| s.team == team).map(|s| (s.members.clone(), s.order)).collect()
    }

    /// Runs the bots (and the sight rays) on the rayon pool or on the
    /// calling thread; the results are the same either way. Off by
    /// default: with 55 bots on tat2 the pool's wake-ups cost more than
    /// the work it spreads (0.51 ms against 0.37 ms per tick measured).
    pub fn set_parallel(&mut self, on: bool) {
        self.parallel = on;
    }

    /// The AI's cost so far.
    pub fn timing(&self) -> AiTiming {
        let mut t = self.timing;
        t.mean_ms = if t.ticks == 0 { 0.0 } else { self.total_ms / t.ticks as f64 };
        t.rays = self.sight.rays;
        t.cached = self.sight.hits;
        let n = t.ticks.max(1) as f64;
        t.serial_ms = self.sections[0] / n;
        t.sight_ms = self.sections[1] / n;
        t.bots_ms = self.sections[2] / n;
        t
    }

    /// One bot's wish to speak: rate limits, the label note, and for the
    /// urgent lines the knowledge on its way to the squad and the shout
    /// (and with `alarm`, the squad's contact drill).
    fn say(
        &mut self,
        view: &MatchView<'_>,
        id: SoldierId,
        squad: Option<usize>,
        delay: f32,
        (kind, estimate, alarm): (CalloutKind, Option<Vec3>, bool),
        now: f32,
    ) {
        let Some(me) = view.roster().nth(id.index()).and_then(|r| view.team(r.team).get(id)) else { return };
        let team = me.team;
        let pos = me.mover.feet;
        let urgent = matches!(kind, CalloutKind::TakingFire | CalloutKind::ManDown);
        let (any, last_urgent) = self.last_call[id.index()];
        if (urgent && now - last_urgent < URGENT_GAP) || (!urgent && now - any < CALL_GAP) {
            return;
        }
        self.last_call[id.index()] = (now, if urgent { now } else { last_urgent });
        self.lines.retain(|l| now - l.0 <= SQUAD_REPEAT);
        let repeat = self.lines.iter().any(|l| {
            l.1 == kind
                && ((now - l.0 <= REPEAT_SECONDS && l.2.distance(pos) <= REPEAT_RANGE)
                    || (squad.is_some() && l.3 == squad))
        });
        if !repeat {
            self.lines.push((now, kind, pos, squad));
            self.notes.push(AgentNote::Callout { soldier: id, kind });
        }
        if !urgent {
            return;
        }
        let base = delay * self.call_rng.range(0.8, 1.3);
        let tv = view.team(team);
        let squad_members: &[SoldierId] = squad.map_or(&[], |s| &self.squads[s].members);
        for s in tv.members().filter(|s| s.is_alive() && s.id != id && s.is_bot()) {
            let mate = squad_members.contains(&s.id);
            if !mate && s.mover.feet.distance(pos) > SHOUT_RANGE {
                continue;
            }
            // Each hears it a little apart (the squad does not move in lockstep).
            let due = now + base + self.call_rng.range(0.0, ROLE_STAGGER) + if mate { 0.0 } else { SHOUT_DELAY };
            self.calls.push(PendingCall { due, to: s.id, from: id, kind, pos: me.chest(), estimate });
        }
        if let Some(s) = squad.filter(|_| alarm) {
            self.alarms.push((now + base, s, estimate.unwrap_or(pos)));
        }
    }

    /// Last tick's deaths among the squads' members: each living mate
    /// hears "Man down" after its own callout delay (staggered), with its
    /// own estimate of the shooting (the gunshot it heard last, if within a
    /// second). Keyed by squad, never by side.
    fn squad_deaths(&mut self, view: &MatchView<'_>, now: f32) {
        for slot in 0..2 {
            let deaths: Vec<(SoldierId, Vec3)> = view
                .team(TeamId::from_slot(slot))
                .ally_events()
                .filter(|e| e.kind == battle_sim::view::AllyEventKind::Killed)
                .map(|e| (e.victim, e.pos))
                .collect();
            for (victim, pos) in deaths {
                let Some(k) = self.bots.get(victim.index()).and_then(|b| b.as_ref()).and_then(|b| b.squad) else {
                    continue;
                };
                for i in 0..self.squads[k].members.len() {
                    let m = self.squads[k].members[i];
                    let Some(Some(bot)) = self.bots.get(m.index()) else { continue };
                    if m == victim || !bot.alive {
                        continue;
                    }
                    let delay = self.profiles.get(bot.difficulty).callout_delay;
                    let estimate = bot.perception.last_shot_heard(now, 1.0);
                    let due = now + delay * self.call_rng.range(0.8, 1.3) + self.call_rng.range(0.0, ROLE_STAGGER);
                    self.calls.push(PendingCall {
                        due,
                        to: m,
                        from: victim,
                        kind: CalloutKind::ManDown,
                        pos,
                        estimate,
                    });
                }
            }
        }
    }

    /// Delivers callouts, updates the squads that are due.
    fn update_squads(&mut self, view: &MatchView<'_>, now: f32) {
        let alive: Vec<bool> = view.roster().map(|r| r.alive).collect();
        // Spoken callouts and squad drills whose delay is over, in order.
        let (due, wait): (Vec<_>, Vec<_>) = self.calls.drain(..).partition(|c| c.due <= now);
        self.calls = wait;
        for c in due {
            if let Some(Some(bot)) = self.bots.get_mut(c.to.index())
                && bot.alive
            {
                let p = self.profiles.get(bot.difficulty);
                bot.perception.hear_callout(c.kind, c.from, c.pos, c.estimate, now, p);
            }
        }
        let (due, wait): (Vec<_>, Vec<_>) = self.alarms.drain(..).partition(|a| a.0 <= now);
        self.alarms = wait;
        for (_, k, at) in due {
            self.squads[k].alarm(at, now);
        }
        let team_flanks = |team: TeamId, squads: &[Squad]| {
            squads.iter().filter(|s| s.team == team && matches!(s.behaviour, squad::Behaviour::Flank { .. })).count()
        };
        for s in &mut self.squads {
            for call in s.due_callouts(now) {
                // The enemy died while the callout was on its way (the kill feed).
                if call.contact.soldier.is_some_and(|id| !alive.get(id.index()).copied().unwrap_or(false)) {
                    continue;
                }
                for m in &s.members {
                    if *m != call.from
                        && let Some(Some(bot)) = self.bots.get_mut(m.index())
                        && bot.alive
                    {
                        bot.perception.tell(call.contact);
                    }
                }
            }
        }
        for k in 0..self.squads.len() {
            if now < self.squads[k].next_update {
                continue;
            }
            let squad = &self.squads[k];
            let tv = view.team(squad.team);
            let members: Vec<MemberState> = squad
                .members
                .iter()
                .map(|&id| {
                    let under_fire = self.bots[id.index()].as_ref().is_some_and(|b| b.perception.under_fire(now, 2.0));
                    match tv.get(id) {
                        Some(s) => MemberState {
                            id,
                            alive: s.is_alive(),
                            feet: s.mover.feet,
                            velocity: s.mover.velocity,
                            under_fire,
                        },
                        None => MemberState { id, alive: false, feet: Vec3::ZERO, velocity: Vec3::ZERO, under_fire },
                    }
                })
                .collect();
            let contacts: Vec<&[Contact]> = squad
                .members
                .iter()
                .map(|&id| self.bots[id.index()].as_ref().map_or(&[][..], |b| &b.perception.contacts[..]))
                .collect();
            let objective = squad.order.post().map(|p| post_centre(view.scene(), p.index()));
            let flank_chance = squad
                .members
                .first()
                .and_then(|id| self.bots[id.index()].as_ref())
                .map_or(0.0, |b| self.profiles.get(b.difficulty).flank_chance);
            let world = view.world();
            let clear = |a: Vec3, b: Vec3| world.clear_line(a, b);
            let flank_ok = team_flanks(squad.team, &self.squads) < TEAM_FLANKERS;
            let inp = SquadInputs {
                now,
                members: &members,
                contacts: &contacts,
                nav: &self.nav,
                clear: &clear,
                objective,
                flank_chance: if flank_ok { flank_chance } else { 0.0 },
                support: Some(&self.support[squad.team.slot()]),
                command: self.commands.get(k),
            };
            let mut orders = vec![MemberOrder::None; members.len()];
            let squad = &mut self.squads[k];
            squad.update(&inp, &mut orders);
            squad.next_update = now + SQUAD_PERIOD;
            for (id, o) in squad.members.iter().zip(orders) {
                self.orders[id.index()] = o;
            }
        }
    }

    /// Corridor distance from a point to a post.
    fn corridor(
        nav: &NavMesh,
        view: &MatchView<'_>,
        cache: &mut HashMap<(u32, usize), f32>,
        p: Vec3,
        post: usize,
    ) -> f32 {
        let goal = post_centre(view.scene(), post);
        let (Some(a), Some(b)) = (nav.nearest_node(p), nav.nearest_node(goal)) else { return p.distance(goal) };
        let route = *cache.entry((a, post)).or_insert_with(|| {
            nav.node_route(a, b, &|_, _| 0.0).map_or(f32::INFINITY, |r| {
                r.windows(2).map(|w| nav.node_pos(w[0]).distance(nav.node_pos(w[1]))).sum::<f32>()
            })
        });
        if !route.is_finite() {
            return p.distance(goal) * 3.0;
        }
        p.distance(nav.node_pos(a)) + route + nav.node_pos(b).distance(goal)
    }

    /// Commander plans for the teams that are due.
    fn update_commanders(&mut self, view: &MatchView<'_>, now: f32) {
        let conquest = view.conquest();
        let scene = view.scene();
        let posts: Vec<PostInfo> = (0..conquest.posts.len())
            .map(|i| {
                let p = &conquest.posts[i];
                PostInfo {
                    owner: p.owner,
                    centre: post_centre(scene, i),
                    attacked: p.owner.is_some() && (p.contested || p.charge < 0.98),
                }
            })
            .collect();
        for slot in 0..2 {
            if now < self.commanders[slot].next_plan || posts.is_empty() {
                continue;
            }
            self.commanders[slot].next_plan = now + COMMANDER_PERIOD;
            let team = TeamId::from_slot(slot);
            let tv = view.team(team);
            let ks: Vec<usize> = (0..self.squads.len()).filter(|&k| self.squads[k].team == team).collect();
            if ks.is_empty() {
                continue;
            }
            // The team's knowledge: every bot's contacts, decayed.
            let mut enemies: Vec<(Option<SoldierId>, KnownEnemy)> = Vec::new();
            for bot in self.bots.iter().flatten().filter(|b| b.team == team && b.alive) {
                for c in &bot.perception.contacts {
                    let w = c.confidence * (1.0 - c.age(now) / 10.0).max(0.0);
                    if w <= 0.0 {
                        continue;
                    }
                    let k = KnownEnemy { pos: c.predicted(now), weight: w };
                    match enemies.iter_mut().find(|(id, _)| id.is_some() && *id == c.soldier) {
                        Some((_, e)) if e.weight >= w => {}
                        Some((_, e)) => *e = k,
                        None => enemies.push((c.soldier, k)),
                    }
                }
            }
            let enemies: Vec<KnownEnemy> = enemies.into_iter().map(|(_, e)| e).collect();
            let home = conquest.owned_by(team).next().map(|p| post_centre(scene, p.index()));
            let infos: Vec<SquadInfo> = ks
                .iter()
                .map(|&k| {
                    let s = &self.squads[k];
                    let pos = s
                        .members
                        .iter()
                        .filter_map(|id| tv.get(*id).filter(|x| x.is_alive()).map(|x| x.mover.feet))
                        .next()
                        .or(home)
                        .unwrap_or(Vec3::ZERO);
                    SquadInfo { pos, current: s.order, since: s.assigned_at, owner_then: s.assigned_owner }
                })
                .collect();
            let nav = self.nav.clone();
            let mut cache = HashMap::new();
            let cache = std::cell::RefCell::new(&mut cache);
            let distance = |p: Vec3, post: usize| Brains::corridor(&nav, view, &mut cache.borrow_mut(), p, post);
            let inp = CommanderInputs {
                team,
                now,
                posts: &posts,
                squads: &infos,
                enemies: &enemies,
                distance: &distance,
                aggressiveness: view.setup().team(team).aggressiveness,
            };
            let plan = commander::plan(&inp);
            for (&k, order) in ks.iter().zip(plan) {
                // S3: a human order to its squad holds over the plan.
                let order = passes::orders::override_order(&self.commands, k, order);
                let s = &mut self.squads[k];
                if s.order != order {
                    s.order = order;
                    s.assigned_at = now;
                    s.assigned_owner = order.post().and_then(|p| conquest.posts.get(p.index())).and_then(|p| p.owner);
                }
            }
        }
    }
}

impl Agents for Brains {
    fn think(&mut self, view: &MatchView<'_>, inputs: &mut [SoldierInput]) {
        let start = Instant::now();
        let now = view.time();
        self.now = now;
        self.update_squads(view, now);
        self.update_commanders(view, now);
        // S3 team passes before the bots think.
        passes::support::before(self, view, now);
        passes::arms::before(self, view, now);
        passes::orders::before(self, view, now);
        let t1 = Instant::now();

        // Sight: the bots due this tick, rays shared by pairs.
        let viewers: Vec<Viewer> = self
            .bots
            .iter()
            .flatten()
            .filter(|b| sight_due(view, b.id))
            .filter_map(|b| Viewer::of(b.id, view, self.profiles.get(b.difficulty)))
            .collect();
        self.sight.parallel = self.parallel;
        let results = self.sight.look_all(view, &viewers);
        let mut sight_of: Vec<Option<usize>> = vec![None; self.bots.len()];
        for (k, v) in viewers.iter().enumerate() {
            sight_of[v.id.index()] = Some(k);
        }

        let t2 = Instant::now();
        let post_event = brain::post_changed(view);
        let nav = &*self.nav;
        let profiles = &self.profiles;
        let squads = &self.squads;
        let orders = &self.orders;
        let claims = &self.claims;
        let guns = &self.guns;
        let mode = self.mode;
        let support = &self.support;
        let arms = &self.arms;
        let commands = &self.commands;
        let run = |(i, (slot, input)): (usize, (&mut Option<Bot>, &mut SoldierInput))| {
            let Some(bot) = slot else { return };
            let squad = bot.squad.map(|s| &squads[s]);
            let ctx = Ctx {
                view,
                nav,
                profile: profiles.get(bot.difficulty),
                squad_order: squad.map_or(SquadOrder::None, |s| s.order),
                order: &orders[i],
                leader: squad.and_then(|s| s.leader),
                claims,
                mode,
                gun: guns.iter().find(|(id, _)| *id == bot.id).map(|(_, g)| g),
                post_event,
                support: &support[bot.team.slot()],
                arms: &arms[bot.team.slot()],
                command: bot.squad.and_then(|s| commands.get(s)),
            };
            bot.think(&ctx, sight_of[i].map(|k| results[k].as_slice()), input);
        };
        if self.parallel {
            self.bots.par_iter_mut().zip(inputs.par_iter_mut()).enumerate().for_each(run);
        } else {
            self.bots.iter_mut().zip(inputs.iter_mut()).enumerate().for_each(run);
        }

        let t3 = Instant::now();
        // Serially, in id order: claims, callouts, notes.
        self.claims.clear();
        let mut said = Vec::new();
        for bot in self.bots.iter_mut().flatten() {
            if let Some(c) = bot.claim.filter(|_| bot.alive) {
                self.claims.push((bot.id, c));
            }
            let delay = self.profiles.get(bot.difficulty).callout_delay;
            if let Some(s) = bot.squad
                && bot.alive
            {
                for c in &bot.perception.sightings {
                    self.squads[s].call_out(bot.id, c, now, delay);
                }
            }
            let calls = std::mem::take(&mut bot.perception.calls);
            if bot.alive {
                // A squad drills on a member's hit or a friend's death, not on near misses.
                let hit = bot.perception.damaged_at.is_some_and(|t| now - t < 0.5);
                said.extend(calls.into_iter().map(|(kind, est)| {
                    let alarm = kind == CalloutKind::ManDown || (kind == CalloutKind::TakingFire && hit);
                    (bot.id, bot.squad, delay, kind, est, alarm)
                }));
            }
            self.notes.append(&mut bot.notes);
        }
        for (id, squad, delay, kind, est, alarm) in said {
            self.say(view, id, squad, delay, (kind, est, alarm), now);
        }
        self.squad_deaths(view, now);
        // S3 team passes after the bots thought.
        passes::support::after(self, view, now);
        passes::arms::after(self, view, now);
        passes::orders::after(self, view, now);
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        self.sections[0] += (t1 - start).as_secs_f64() * 1000.0 + t3.elapsed().as_secs_f64() * 1000.0;
        self.sections[1] += (t2 - t1).as_secs_f64() * 1000.0;
        self.sections[2] += (t3 - t2).as_secs_f64() * 1000.0;
        self.timing.ticks += 1;
        self.total_ms += ms;
        self.timing.max_ms = self.timing.max_ms.max(ms);
    }

    fn spawn_choice(&mut self, view: &MatchView<'_>, soldier: SoldierId) -> Option<PostId> {
        // S3: the CIS refill and drop rule, squads by the human (`passes::orders`).
        if let Some(choice) = passes::orders::spawn_post(self, view, soldier) {
            return choice;
        }
        let now = view.time();
        let team = self.bots.get(soldier.index())?.as_ref()?.team;
        if let Some(Some((choice, at))) = self.spawn_cache.get(soldier.index())
            && now - at < 0.5
            && choice.is_none_or(|p| view.conquest().can_spawn(team, p))
        {
            return *choice;
        }
        let bot = self.bots.get_mut(soldier.index())?.as_mut()?;
        let team = bot.team;
        let c = view.conquest();
        let options: Vec<PostId> = c.owned_by(team).filter(|&p| c.can_spawn(team, p)).collect();
        let objective = bot.squad.and_then(|s| self.squads[s].order.post());
        // Without an objective yet: the post nearest a post we do not hold.
        let goal = objective.map(|p| p.index()).or_else(|| {
            let ours: Vec<usize> = c.owned_by(team).map(|p| p.index()).collect();
            (0..c.posts.len()).filter(|i| !ours.contains(i)).min_by(|&a, &b| {
                let d = |x: usize| {
                    ours.iter()
                        .map(|&o| post_centre(view.scene(), o).distance(post_centre(view.scene(), x)))
                        .fold(f32::INFINITY, f32::min)
                };
                d(a).total_cmp(&d(b))
            })
        });
        let mut cache = HashMap::new();
        let pick = match goal {
            Some(g) => {
                let scored: Vec<(PostId, f32)> = options
                    .iter()
                    .map(|&p| {
                        let from = post_centre(view.scene(), p.index());
                        let d =
                            if p.index() == g { 0.0 } else { Brains::corridor(&self.nav, view, &mut cache, from, g) };
                        (p, d)
                    })
                    .collect();
                let best = scored.iter().map(|s| s.1).fold(f32::INFINITY, f32::min);
                let ties: Vec<PostId> = scored.iter().filter(|s| s.1 <= best + 1.0).map(|s| s.0).collect();
                let bot = self.bots[soldier.index()].as_mut()?;
                (!ties.is_empty()).then(|| ties[bot.spawn_pick(ties.len())])
            }
            None => options.first().copied(),
        };
        self.spawn_cache[soldier.index()] = Some((pick, now));
        pick
    }

    fn class_choice(&mut self, view: &MatchView<'_>, soldier: SoldierId) -> Option<usize> {
        passes::orders::class_choice(self, view, soldier)
    }

    fn drain_notes(&mut self, out: &mut Vec<AgentNote>) {
        out.append(&mut self.notes);
    }
}

#[cfg(test)]
mod tests;

// S3 build modules: each owns one test file (`docs/design/s3-classes.md` 9.6).
#[cfg(test)]
mod tests_arms;
#[cfg(test)]
mod tests_orders;
#[cfg(test)]
mod tests_support;
