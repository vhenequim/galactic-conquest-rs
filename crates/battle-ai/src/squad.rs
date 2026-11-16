//! Squads (design 5.7): four bots with a leader (the first one alive),
//! shared knowledge through callouts, an objective from the commander and
//! at most one squad behaviour at a time, given to members as orders the
//! brains weigh against their own goals: `GetToCover` (one suppresses,
//! the others take cover), `AdvanceCover` (leapfrog toward the objective),
//! `Flank` (an alternate corridor route that arrives from the side) and
//! `Regroup`. Out of combat, members follow the leader in loose slots.
//!
//! Only a threat makes the squad take cover: a contact within
//! [`THREAT_RANGE`] of a member that is shooting at the squad (a member
//! under fire) or has a clear line to a member. Distant callouts leave
//! the squad on its way to the objective.
//!
//! The **contact drill** (R1, `docs/design/reactive-bots.md` 3.6): a
//! member's "Taking fire" or "Man down" callout reaching the squad
//! ([`Squad::alarm`]) makes it update at once (the next tick's serial pass)
//! and take `GetToCover` from the caller's estimate for at least
//! [`DRILL_SECONDS`]: the member with the best line to it, not under fire,
//! gives cover fire, the others take cover facing it. The drill overrides
//! leapfrogging toward a post, then hands back; it keeps a running flank
//! (whose others suppress and take cover as the drill would) and, once the
//! contact has stayed put for 4 s, may still send one flanker (design 3.6).
//!
//! S3 (`docs/design/s3-classes.md` 3.2 and 3.9): after each update two
//! hooks may take over the squad's behaviour and orders: [`revive`] (the
//! cover-revive routine, t3-support) and then [`command`] (the human's
//! fireteam orders, squads-orders).

use battle_nav::NavMesh;
use battle_sim::rng::SimRng;
use battle_sim::{PostId, SoldierId, TeamId};
use glam::Vec3;

use crate::perception::{Contact, Source};
use crate::util::{angle_between, flat, jitter_disc};

pub mod command;
pub mod revive;

/// Members per squad by default (a team's `squad_size` sets it: the CIS 5).
pub const SQUAD_SIZE: usize = 4;
/// Seconds between squad updates.
pub const SQUAD_PERIOD: f32 = 0.5;
/// A contact this close to a member can make the squad take cover, metres.
pub const THREAT_RANGE: f32 = 60.0;
/// A contact drill lasts at least this long after the last alarm, seconds.
pub const DRILL_SECONDS: f32 = 4.0;
/// A known contact this close to the drill's estimate replaces it, metres.
const DRILL_MATCH: f32 = 15.0;
/// Eye height used for the squad's line-of-sight tests, metres.
const EYE: f32 = 1.6;

/// What the commander wants a squad to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SquadOrder {
    #[default]
    None,
    Attack(PostId),
    Defend(PostId),
}

impl SquadOrder {
    pub fn post(self) -> Option<PostId> {
        match self {
            SquadOrder::None => None,
            SquadOrder::Attack(p) | SquadOrder::Defend(p) => Some(p),
        }
    }
}

/// What a squad asks of one member.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum MemberOrder {
    #[default]
    None,
    /// Keep near this slot behind the leader.
    Follow(Vec3),
    /// Fire bursts at this last known position.
    Suppress(Vec3),
    /// Take cover from a threat there.
    TakeCover(Vec3),
    /// Move up to this position (leapfrogging).
    Advance(Vec3),
    /// Go round by this route and engage the contact from the side.
    Flank { route: Vec<Vec3>, contact: Vec3 },
    /// Come back to the leader.
    Regroup(Vec3),
    /// S3: hold near this point (the human's Hold order).
    Hold(Vec3),
    /// S3: revive this soldier (the human's "Revive me", the squad's
    /// cover-revive routine).
    ReviveMe(SoldierId),
}

/// The squad's current behaviour.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Behaviour {
    #[default]
    None,
    GetToCover {
        suppressor: SoldierId,
    },
    AdvanceCover {
        /// Which half moves.
        phase: bool,
        until: f32,
    },
    Flank {
        flankers: Vec<SoldierId>,
        route: Vec<Vec3>,
        contact: Vec3,
        until: f32,
    },
    Regroup,
    /// S3: one member revives, the one with the best line suppresses, the
    /// others cover (`revive`).
    CoverRevive {
        reviver: SoldierId,
        body: SoldierId,
        suppressor: Option<SoldierId>,
    },
    /// S3: the human's order runs the squad (`command`).
    Ordered,
}

impl Behaviour {
    pub fn name(&self) -> &'static str {
        match self {
            Behaviour::None => "none",
            Behaviour::GetToCover { .. } => "get to cover",
            Behaviour::AdvanceCover { .. } => "advance cover",
            Behaviour::Flank { .. } => "flank",
            Behaviour::Regroup => "regroup",
            Behaviour::CoverRevive { .. } => "cover revive",
            Behaviour::Ordered => "ordered",
        }
    }
}

/// A callout on its way to the squad.
#[derive(Debug, Clone, PartialEq)]
pub struct Callout {
    pub at: f32,
    pub from: SoldierId,
    pub contact: Contact,
}

/// One squad.
#[derive(Debug, Clone)]
pub struct Squad {
    pub team: TeamId,
    pub members: Vec<SoldierId>,
    pub leader: Option<SoldierId>,
    pub order: SquadOrder,
    /// When the order was given and the post's owner then.
    pub assigned_at: f32,
    pub assigned_owner: Option<TeamId>,
    pub behaviour: Behaviour,
    pub pending: Vec<Callout>,
    /// Shared knowledge: the members' latest contacts, merged.
    pub knowledge: Vec<Contact>,
    /// A contact watched for being static: who, where it was, since when.
    watch: Option<(Option<SoldierId>, Vec3, f32)>,
    /// The contact the flank chance was last rolled for.
    rolled: Option<(Option<SoldierId>, f32)>,
    pub rng: SimRng,
    pub next_update: f32,
    /// The contact drill: the threat estimate and until when.
    pub drill: Option<(Vec3, f32)>,
    /// S3: the human leading this squad, when it is in it.
    pub human: Option<SoldierId>,
}

/// One member as the squad sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MemberState {
    pub id: SoldierId,
    pub alive: bool,
    pub feet: Vec3,
    pub velocity: Vec3,
    /// Shot at or hit in the last two seconds.
    pub under_fire: bool,
}

/// What a squad update needs.
pub struct SquadInputs<'a> {
    pub now: f32,
    pub members: &'a [MemberState],
    /// Each member's contacts, same order as `members`.
    pub contacts: &'a [&'a [Contact]],
    pub nav: &'a NavMesh,
    /// Line of sight between two points (static geometry).
    pub clear: &'a dyn Fn(Vec3, Vec3) -> bool,
    /// The objective's centre, if any.
    pub objective: Option<Vec3>,
    /// Chance to flank per opportunity (the leader's profile).
    pub flank_chance: f32,
    /// S3: the team's revive claims and downed (`revive`).
    pub support: Option<&'a crate::passes::support::TeamSupport>,
    /// S3: the human's order to this squad (`command`).
    pub command: Option<&'a crate::passes::orders::SquadCommand>,
}

impl Squad {
    pub fn new(team: TeamId, members: Vec<SoldierId>, rng: SimRng, first_update: f32) -> Squad {
        Squad {
            team,
            members,
            leader: None,
            order: SquadOrder::None,
            assigned_at: f32::NEG_INFINITY,
            assigned_owner: None,
            behaviour: Behaviour::None,
            pending: Vec::new(),
            knowledge: Vec::new(),
            watch: None,
            rolled: None,
            rng,
            next_update: first_update,
            drill: None,
            human: None,
        }
    }

    /// A member's "Taking fire" or "Man down" reached the squad: the
    /// contact drill on the estimate `at`, from this tick.
    pub fn alarm(&mut self, at: Vec3, now: f32) {
        self.drill = Some((at, now + DRILL_SECONDS));
        self.next_update = self.next_update.min(now);
    }

    /// Callouts whose delay is over, removed from the queue.
    pub fn due_callouts(&mut self, now: f32) -> Vec<Callout> {
        let (due, keep): (Vec<_>, Vec<_>) = self.pending.drain(..).partition(|c| c.at <= now);
        self.pending = keep;
        due
    }

    /// Queues a sighting for the others after `delay`, with up to 2 m of error.
    pub fn call_out(&mut self, from: SoldierId, c: &Contact, now: f32, delay: f32) {
        let pos = jitter_disc(&mut self.rng, c.pos, 2.0);
        let shift = pos - c.pos;
        let contact = Contact { pos, head: c.head + shift, aim_point: c.aim_point + shift, ..*c };
        self.pending.push(Callout { at: now + delay, from, contact });
    }

    /// One squad update: leader, knowledge, behaviour and member orders
    /// (written into `orders`, same order as `members`), then the S3 hooks.
    pub fn update(&mut self, inp: &SquadInputs<'_>, orders: &mut [MemberOrder]) {
        self.update_core(inp, orders);
        revive::adjust(self, inp, orders);
        command::adjust(self, inp, orders);
    }

    /// The update before S3's hooks.
    fn update_core(&mut self, inp: &SquadInputs<'_>, orders: &mut [MemberOrder]) {
        let now = inp.now;
        for o in orders.iter_mut() {
            *o = MemberOrder::None;
        }
        let alive: Vec<usize> = (0..inp.members.len()).filter(|&i| inp.members[i].alive).collect();
        self.leader = alive.first().map(|&i| inp.members[i].id);
        let Some(&lead) = alive.first() else {
            self.behaviour = Behaviour::None;
            return;
        };
        let leader = inp.members[lead];

        // Shared knowledge: the newest contact per soldier (and unknown ones).
        self.knowledge.clear();
        for cs in inp.contacts {
            for c in cs.iter() {
                if !matches!(c.source, Source::Seen | Source::Told) {
                    continue;
                }
                match self.knowledge.iter_mut().find(|k| k.soldier.is_some() && k.soldier == c.soldier) {
                    Some(k) if k.last >= c.last => {}
                    Some(k) => *k = *c,
                    None => self.knowledge.push(*c),
                }
            }
        }
        let contact = self
            .knowledge
            .iter()
            .filter(|c| now - c.last < 3.0)
            .min_by(|a, b| a.pos.distance(leader.feet).total_cmp(&b.pos.distance(leader.feet)))
            .copied();

        // Static contacts are flank opportunities.
        match (contact, self.watch) {
            (Some(c), Some((id, p, _))) if id == c.soldier && flat(c.pos - p).length() < 3.0 => {}
            (Some(c), _) => self.watch = Some((c.soldier, c.pos, now)),
            (None, _) => self.watch = None,
        }

        // Keep a running flank until it is done or the contact moved.
        if let Behaviour::Flank { flankers, contact: at, until, .. } = &self.behaviour {
            let moved = contact.is_none_or(|c| c.pos.distance(*at) > 10.0);
            let gone = !flankers.iter().any(|f| alive.iter().any(|&i| inp.members[i].id == *f));
            if moved || gone || now > *until {
                self.behaviour = Behaviour::None;
            }
        }

        // The contact drill overrides everything else while it lasts.
        if self.drill.is_some_and(|(_, until)| now >= until) {
            self.drill = None;
        }
        let drill_at = self.drill.map(|(at, _)| {
            self.knowledge
                .iter()
                .filter(|k| now - k.last < 3.0 && k.pos.distance(at) < DRILL_MATCH)
                .min_by(|a, b| a.pos.distance(at).total_cmp(&b.pos.distance(at)))
                .map_or(at, |k| k.pos)
        });
        let mut threat_at = contact.map(|c| c.pos);
        // A flank: a known enemy (not a guessed direction) that stayed put
        // for 4 s, three or more alive, rolled once per contact; one flanker.
        let try_flank = |squad: &mut Squad, c: &Contact| {
            let flanking = matches!(squad.behaviour, Behaviour::Flank { .. });
            let static_for = squad.watch.map_or(0.0, |(_, _, t)| now - t);
            let rolled = squad.rolled.is_some_and(|(id, t)| id == c.soldier && now - t < 15.0);
            if flanking || c.soldier.is_none() || static_for < 4.0 || alive.len() < 3 || rolled {
                return;
            }
            squad.rolled = Some((c.soldier, now));
            if squad.rng.chance(inp.flank_chance) {
                let from = leader.feet;
                let sees = |p: Vec3| (inp.clear)(c.pos + Vec3::Y * 0.4, p + Vec3::Y * 1.3);
                if let Some(route) = flank_route(inp.nav, from, c.pos, &sees) {
                    let flankers: Vec<SoldierId> = alive.iter().rev().take(1).map(|&i| inp.members[i].id).collect();
                    squad.behaviour =
                        Behaviour::Flank { flankers, route: route.points, contact: c.pos, until: now + 25.0 };
                }
            }
        };
        if let Some(at) = drill_at
            && let Some(c) = contact.filter(|c| c.pos.distance(at) < DRILL_MATCH)
        {
            try_flank(self, &c);
        }
        let flanking = matches!(self.behaviour, Behaviour::Flank { .. });
        if let Some(at) = drill_at.filter(|_| !flanking) {
            threat_at = Some(at);
            let fire_line = |i: usize| (inp.clear)(inp.members[i].feet + Vec3::Y * EYE, at);
            let suppressor = alive
                .iter()
                .copied()
                .max_by(|&a, &b| {
                    let k = |i: usize| (fire_line(i) && !inp.members[i].under_fire, !inp.members[i].under_fire);
                    k(a).cmp(&k(b)).then(b.cmp(&a))
                })
                .map_or(leader.id, |i| inp.members[i].id);
            let keep = match &self.behaviour {
                Behaviour::GetToCover { suppressor } => Some(*suppressor),
                _ => None,
            };
            self.behaviour = Behaviour::GetToCover { suppressor: keep.unwrap_or(suppressor) };
        } else if drill_at.is_some() {
            // A flank running through the drill: kept.
        } else if let Some(c) = contact
            && alive.len() >= 2
        {
            try_flank(self, &c);
            // A threat: close to a member, and shooting at the squad or in
            // its line of sight.
            let close: Vec<usize> =
                alive.iter().copied().filter(|&i| inp.members[i].feet.distance(c.pos) < THREAT_RANGE).collect();
            let shot_at = close.iter().any(|&i| inp.members[i].under_fire);
            let threat = !close.is_empty()
                && (shot_at || close.iter().any(|&i| (inp.clear)(c.pos, inp.members[i].feet + Vec3::Y * EYE)));
            if !matches!(self.behaviour, Behaviour::Flank { .. }) {
                let near_objective = inp.objective.is_some_and(|o| leader.feet.distance(o) < 50.0)
                    && inp.objective.is_some_and(|o| c.pos.distance(o) < 35.0);
                if !threat && !near_objective {
                    self.behaviour = Behaviour::None;
                } else if near_objective && alive.len() >= 3 {
                    self.advance(now);
                } else {
                    // A member with a line of fire suppresses (the one that saw
                    // the contact most recently among them).
                    let fire_line = |i: usize| (inp.clear)(inp.members[i].feet + Vec3::Y * EYE, c.pos);
                    let suppressor = (0..inp.members.len())
                        .filter(|&i| inp.members[i].alive)
                        .max_by(|&a, &b| {
                            let t = |i: usize| {
                                inp.contacts[i]
                                    .iter()
                                    .filter(|k| k.source == Source::Seen && k.soldier == c.soldier)
                                    .map(|k| k.last)
                                    .fold(f32::NEG_INFINITY, f32::max)
                            };
                            let k = |i: usize| (inp.members[i].feet.distance(c.pos) < 80.0 && fire_line(i), t(i));
                            let (x, y) = (k(a), k(b));
                            x.0.cmp(&y.0).then(x.1.total_cmp(&y.1)).then(b.cmp(&a))
                        })
                        .map_or(leader.id, |i| inp.members[i].id);
                    self.behaviour = Behaviour::GetToCover { suppressor };
                }
            }
        } else {
            let far = alive.iter().any(|&i| inp.members[i].feet.distance(leader.feet) > 25.0);
            self.behaviour = if contact.is_none() && far { Behaviour::Regroup } else { Behaviour::None };
        }

        // Orders.
        let heading = {
            let v = flat(leader.velocity);
            if v.length() > 1.0 {
                v.normalize()
            } else {
                inp.objective.map_or(Vec3::NEG_Z, |o| flat(o - leader.feet).normalize_or(Vec3::NEG_Z))
            }
        };
        let right = Vec3::new(-heading.z, 0.0, heading.x);
        let slot = |k: usize| {
            let offsets = [(-3.0, -4.0), (3.0, -4.0), (0.0, -6.5), (-5.0, -7.0)];
            let (x, z) = offsets[(k.max(1) - 1) % offsets.len()];
            leader.feet + right * x + heading * z
        };
        for (rank, &i) in alive.iter().enumerate() {
            let m = inp.members[i];
            orders[i] = match &self.behaviour {
                Behaviour::Flank { flankers, route, contact: at, .. } if flankers.contains(&m.id) => {
                    MemberOrder::Flank { route: route.clone(), contact: *at }
                }
                Behaviour::Flank { contact: at, .. } => {
                    if rank == 0 {
                        MemberOrder::Suppress(*at)
                    } else {
                        MemberOrder::TakeCover(*at)
                    }
                }
                Behaviour::GetToCover { suppressor } => {
                    let at = threat_at.unwrap_or(m.feet);
                    if *suppressor == m.id { MemberOrder::Suppress(at) } else { MemberOrder::TakeCover(at) }
                }
                Behaviour::AdvanceCover { phase, .. } => {
                    let movers = (rank % 2 == 0) == *phase;
                    let at = threat_at.unwrap_or(m.feet);
                    match (movers, inp.objective) {
                        (true, Some(o)) => {
                            let step = flat(o - m.feet);
                            let d = step.length();
                            MemberOrder::Advance(m.feet + step.normalize_or_zero() * d.min(12.0))
                        }
                        _ => MemberOrder::Suppress(at),
                    }
                }
                Behaviour::Regroup if rank > 0 && m.feet.distance(leader.feet) > 12.0 => {
                    MemberOrder::Regroup(slot(rank))
                }
                _ if rank > 0 => MemberOrder::Follow(slot(rank)),
                _ => MemberOrder::None,
            };
        }
    }
}

impl Squad {
    /// Leapfrogging: keeps the moving half for 4 s, then swaps.
    fn advance(&mut self, now: f32) {
        let (phase, until) = match self.behaviour {
            Behaviour::AdvanceCover { phase, until } if now < until => (phase, until),
            Behaviour::AdvanceCover { phase, .. } => (!phase, now + 4.0),
            _ => (false, now + 4.0),
        };
        self.behaviour = Behaviour::AdvanceCover { phase, until };
    }
}

/// An alternate approach to a contact.
#[derive(Debug, Clone, PartialEq)]
pub struct FlankRoute {
    /// Corridor node positions, start to the contact's area, then the contact.
    pub points: Vec<Vec3>,
    /// Degrees between the final approach and the direct line.
    pub angle: f32,
    pub length: f32,
    pub direct_length: f32,
}

/// Corridor nodes farther than this from a flanked contact are not tested
/// for its sight, metres.
const FLANK_SIGHT_RANGE: f32 = 60.0;

/// Length of a node route.
fn route_length(nav: &NavMesh, route: &[u32]) -> f32 {
    route.windows(2).map(|w| nav.node_pos(w[0]).distance(nav.node_pos(w[1]))).sum()
}

/// A flanking route from `from` to a contact at `contact` (design 5.7):
/// the primary corridor route, then A* again with its edges and the edges
/// in front of the contact at 4x cost, and edges with a node the contact
/// can see (`sees`) at 3x. Accepted when the
/// final approach is at least 60 degrees off the direct line and at most
/// twice as long as the primary route.
pub fn flank_route(nav: &NavMesh, from: Vec3, contact: Vec3, sees: &dyn Fn(Vec3) -> bool) -> Option<FlankRoute> {
    let a = nav.nearest_node(from)?;
    let b = nav.nearest_node(contact)?;
    if a == b {
        return None;
    }
    let primary = nav.node_route(a, b, &|_, _| 0.0)?;
    let on_primary = |u: u32, v: u32| primary.windows(2).any(|w| (w[0] == u && w[1] == v) || (w[0] == v && w[1] == u));
    // Only nodes near the contact can matter for the approach: no rays for the rest.
    let seen: Vec<bool> = (0..nav.node_count() as u32)
        .map(|n| nav.node_pos(n).distance(contact) <= FLANK_SIGHT_RANGE && sees(nav.node_pos(n)))
        .collect();
    // Edges in front of the contact (an end or the middle within 45 degrees
    // of the squad's bearing, on the contact's half of the way): a dense
    // corridor graph offers routes beside the primary one that still come
    // at the contact head on.
    let front_dir = flat(from - contact);
    let front = |p: Vec3| {
        let d = p.distance(contact);
        d > 3.0 && d < p.distance(from) && angle_between(flat(p - contact), front_dir) < 45.0
    };
    let extra = |u: u32, v: u32| {
        let (pu, pv) = (nav.node_pos(u), nav.node_pos(v));
        let len = pu.distance(pv);
        let mut mult = 1.0;
        if on_primary(u, v) || front(pu) || front(pv) || front(pu.lerp(pv, 0.5)) {
            mult *= 4.0;
        }
        if seen[u as usize] || seen[v as usize] {
            mult *= 3.0;
        }
        len * (mult - 1.0)
    };
    let alt = nav.node_route(a, b, &extra)?;
    if alt == primary || alt.len() < 2 {
        return None;
    }
    let direct_length =
        from.distance(nav.node_pos(a)) + route_length(nav, &primary) + nav.node_pos(b).distance(contact);
    let length = from.distance(nav.node_pos(a)) + route_length(nav, &alt) + nav.node_pos(b).distance(contact);
    // The final approach: from the last node before the contact's node (or
    // that node itself when the contact stands away from it).
    let last = nav.node_pos(alt[alt.len() - 1]);
    let approach_from = if last.distance(contact) > 4.0 { last } else { nav.node_pos(alt[alt.len() - 2]) };
    let angle = angle_between(flat(contact - approach_from), flat(contact - from));
    if angle < 60.0 || length > 2.0 * direct_length {
        return None;
    }
    let mut points: Vec<Vec3> = alt.iter().map(|&n| nav.node_pos(n)).collect();
    points.push(contact);
    Some(FlankRoute { points, angle, length, direct_length })
}

#[cfg(test)]
mod tests {
    use super::*;
    use battle_sim::SceneWorld;

    #[test]
    fn flank_routes_come_from_the_side_on_the_arena() {
        let scene = battle_scene::test_arena();
        let world = SceneWorld::build(&scene);
        let nav = NavMesh::build(&scene, &world, &Default::default());
        // A squad at cp2 and a contact holding the centre.
        let from = Vec3::new(20.0, 0.0, 8.0);
        let contact = Vec3::new(0.5, 1.2, 0.5);
        let sees = |p: Vec3| world.clear_line(contact + Vec3::Y * 0.4, p + Vec3::Y * 1.3);
        let r = flank_route(&nav, from, contact, &sees).expect("a flanking route");
        assert!(r.angle >= 60.0, "approach {:.1} deg off the direct line", r.angle);
        assert!(r.length <= 2.0 * r.direct_length);
        // Round by the wall hub (0, 0, 15).
        assert!(r.points.iter().any(|p| p.distance(Vec3::new(0.0, 0.0, 15.0)) < 0.5), "{:?}", r.points);
    }

    fn contact_at(id: u16, pos: Vec3, last: f32) -> Contact {
        Contact {
            soldier: Some(SoldierId(id)),
            pos,
            vel: Vec3::ZERO,
            last,
            source: Source::Seen,
            confidence: 1.0,
            visible_now: true,
            head: pos + Vec3::Y * 0.5,
            aim_point: pos,
            visible: 1.0,
            crouched: false,
            downed: false,
        }
    }

    #[test]
    fn squads_suppress_and_take_cover_then_flank_a_static_contact() {
        let scene = battle_scene::test_arena();
        let world = SceneWorld::build(&scene);
        let nav = NavMesh::build(&scene, &world, &Default::default());
        let ids: Vec<SoldierId> = (0..4).map(SoldierId).collect();
        let mut squad = Squad::new(TeamId::ONE, ids.clone(), SimRng::new(1), 0.0);
        let members: Vec<MemberState> = ids
            .iter()
            .enumerate()
            .map(|(k, &id)| MemberState {
                id,
                alive: true,
                feet: Vec3::new(20.0 + k as f32, 0.0, 8.0),
                velocity: Vec3::ZERO,
                under_fire: k == 0,
            })
            .collect();
        let clear = |a: Vec3, b: Vec3| world.clear_line(a, b);
        let mut orders = vec![MemberOrder::None; 4];
        let mut t = 0.0;
        let mut flanked = false;
        while t < 8.0 {
            let c = [contact_at(9, Vec3::new(0.5, 1.2, 0.5), t)];
            let seen: Vec<&[Contact]> = vec![&c, &[], &[], &[]];
            let inp = SquadInputs {
                now: t,
                members: &members,
                contacts: &seen,
                nav: &nav,
                clear: &clear,
                objective: None,
                flank_chance: 1.0,
                support: None,
                command: None,
            };
            squad.update(&inp, &mut orders);
            if t < 3.0 {
                assert_eq!(orders[0], MemberOrder::Suppress(c[0].pos), "the spotter suppresses");
                assert!(matches!(orders[1], MemberOrder::TakeCover(_)));
            }
            flanked |= orders.iter().any(|o| matches!(o, MemberOrder::Flank { .. }));
            t += SQUAD_PERIOD;
        }
        assert!(flanked, "a contact static for 4 s is flanked");
        assert_eq!(squad.leader, Some(SoldierId(0)));
    }

    #[test]
    fn distant_callouts_leave_the_squad_on_its_way() {
        let scene = battle_scene::test_arena();
        let world = SceneWorld::build(&scene);
        let nav = NavMesh::build(&scene, &world, &Default::default());
        let ids: Vec<SoldierId> = (0..4).map(SoldierId).collect();
        let members: Vec<MemberState> = ids
            .iter()
            .enumerate()
            .map(|(k, &id)| MemberState {
                id,
                alive: true,
                feet: Vec3::new(-20.0 + k as f32, 0.0, -20.0),
                velocity: Vec3::ZERO,
                under_fire: false,
            })
            .collect();
        let clear = |a: Vec3, b: Vec3| world.clear_line(a, b);
        let run = |contact: Vec3, under_fire: bool| {
            let mut squad = Squad::new(TeamId::ONE, ids.clone(), SimRng::new(1), 0.0);
            let mut members = members.clone();
            members[0].under_fire = under_fire;
            let c = [contact_at(9, contact, 0.0)];
            let seen: Vec<&[Contact]> = vec![&c, &[], &[], &[]];
            let inp = SquadInputs {
                now: 0.5,
                members: &members,
                contacts: &seen,
                nav: &nav,
                clear: &clear,
                objective: None,
                flank_chance: 0.0,
                support: None,
                command: None,
            };
            let mut orders = vec![MemberOrder::None; 4];
            squad.update(&inp, &mut orders);
            orders
        };
        // Over 70 m away across the arena: the squad keeps following its leader.
        let far = run(Vec3::new(30.0, 1.2, 35.0), false);
        assert!(far.iter().all(|o| !matches!(o, MemberOrder::TakeCover(_))), "{far:?}");
        // 20 m away and shooting at the squad: cover.
        let near = run(Vec3::new(-5.0, 1.2, -8.0), true);
        assert!(near.iter().any(|o| matches!(o, MemberOrder::TakeCover(_))), "{near:?}");
    }

    /// A CIS squad of 5 (`clone-wars.md` 4.1): out of contact the four
    /// behind the leader each get a follow slot of their own; under fire one
    /// suppresses and the other four take cover; the drill orders all five.
    #[test]
    fn a_squad_of_five_orders_every_member() {
        let scene = battle_scene::test_arena();
        let world = SceneWorld::build(&scene);
        let nav = NavMesh::build(&scene, &world, &Default::default());
        let ids: Vec<SoldierId> = (0..5).map(SoldierId).collect();
        let members: Vec<MemberState> = ids
            .iter()
            .enumerate()
            .map(|(k, &id)| MemberState {
                id,
                alive: true,
                feet: Vec3::new(-20.0 + k as f32, 0.0, -20.0),
                velocity: Vec3::ZERO,
                under_fire: false,
            })
            .collect();
        let clear = |a: Vec3, b: Vec3| world.clear_line(a, b);
        let inputs = |members: &'_ [MemberState], seen: &'_ [&'_ [Contact]]| -> Vec<MemberOrder> {
            let mut squad = Squad::new(TeamId::TWO, ids.clone(), SimRng::new(3), 0.0);
            let inp = SquadInputs {
                now: 0.5,
                members,
                contacts: seen,
                nav: &nav,
                clear: &clear,
                objective: None,
                flank_chance: 0.0,
                support: None,
                command: None,
            };
            let mut orders = vec![MemberOrder::None; 5];
            squad.update(&inp, &mut orders);
            assert_eq!(squad.leader, Some(SoldierId(0)));
            orders
        };
        // Following: the leader has no order, the four others distinct slots.
        let none: Vec<&[Contact]> = vec![&[]; 5];
        let orders = inputs(&members, &none);
        assert_eq!(orders[0], MemberOrder::None);
        let slots: Vec<Vec3> = orders[1..]
            .iter()
            .map(|o| match o {
                MemberOrder::Follow(p) => *p,
                other => panic!("{other:?}"),
            })
            .collect();
        for (i, a) in slots.iter().enumerate() {
            for b in &slots[i + 1..] {
                assert!(a.distance(*b) > 2.0, "slots {slots:?}");
            }
        }
        // Shot at from 20 m: one suppresses, four take cover.
        let mut shot = members.clone();
        shot[4].under_fire = true;
        let c = [contact_at(9, Vec3::new(-5.0, 1.2, -8.0), 0.5)];
        let seen: Vec<&[Contact]> = vec![&c, &[], &[], &[], &[]];
        let orders = inputs(&shot, &seen);
        let suppress = orders.iter().filter(|o| matches!(o, MemberOrder::Suppress(_))).count();
        let cover = orders.iter().filter(|o| matches!(o, MemberOrder::TakeCover(_))).count();
        assert_eq!((suppress, cover), (1, 4), "{orders:?}");
        // The contact drill from a callout: every member ordered.
        let mut squad = Squad::new(TeamId::TWO, ids.clone(), SimRng::new(3), 0.0);
        squad.alarm(Vec3::new(-5.0, 1.2, -8.0), 0.5);
        let inp = SquadInputs {
            now: 0.5,
            members: &members,
            contacts: &none,
            nav: &nav,
            clear: &clear,
            objective: None,
            flank_chance: 0.0,
            support: None,
            command: None,
        };
        let mut orders = vec![MemberOrder::None; 5];
        squad.update(&inp, &mut orders);
        assert!(orders.iter().all(|o| matches!(o, MemberOrder::Suppress(_) | MemberOrder::TakeCover(_))), "{orders:?}");
    }
}
