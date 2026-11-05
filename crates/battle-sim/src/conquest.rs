//! The Conquest rules, pure: command post ownership and capture, tickets,
//! bleeding and the defeat timer. The rules come from the original
//! `objectiveconquest` script (see `docs/formats/mission.md` and
//! `docs/design/s2-bots.md`); numbers the data does not hold are in
//! [`ConquestTuning`].
//!
//! A post's [`PostState::charge`] runs from 0 to 1. An owned post sits at
//! 1; enemies alone inside drain it to 0 over the neutralise time, and it
//! turns neutral. On a neutral post, `charge` is the progress of
//! [`PostState::charging`]'s team towards capturing it.
//!
//! * `n` soldiers of one team inside work at `m(n) = min(1 +
//!   extra_capturer_rate (n - 1), max_capture_rate)` times the one-soldier
//!   rate (our choice; the original's scaling is unknown).
//! * Both teams inside: contested, nothing changes.
//! * Enemies alone on an owned post: `charge` falls over
//!   `neutralize_time / m`; at 0 the post is neutral.
//! * One team alone on a neutral post: first drains another team's
//!   progress, then `charge` rises over `capture_time / m`; at 1 it is
//!   captured. The owner alone on a drained post restores it at the
//!   capture rate.
//! * Nobody inside: `charge` returns toward the owner's state (1 owned, 0
//!   neutral) at `idle_return_rate` per second.
//! * Tickets: one per death (a class may cost half: the B1), one per
//!   `1 / bleed_rate` seconds while the opponent holds more than half the
//!   posts' bleed value. A team at 0 loses. Tickets are kept in half
//!   tickets ([`ConquestState::halves`]); the shown, hashed and compared
//!   value ([`ConquestState::tickets`]) is that rounded up, and a
//!   `Tickets` event fires only when it changes.
//! * Defeat timer (`multiplayer_rules`): when one team owns every post,
//!   the other's tickets go to 0 after `defeat_timer_seconds`; any change
//!   of ownership cancels it.
//! * Time limit: the team with more tickets wins, equal tickets draw.

use battle_scene::{BattleScene, ConquestRules};

use crate::events::{EndReason, MatchEvent, Outcome};
use crate::ids::{PostId, SoldierId, TeamId};
use crate::setup::MatchSetup;
use crate::tuning::ConquestTuning;

/// Seconds between two `PostCharge` events of one post (4 Hz).
pub const CHARGE_EVENT_PERIOD: f32 = 0.25;

/// Per-post numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostRules {
    /// Seconds for one soldier to capture it when neutral.
    pub capture_time: f32,
    /// Seconds for one soldier to neutralise it when owned by the enemy.
    pub neutralize_time: f32,
    pub bleed_value: f32,
}

/// One command post during a match.
#[derive(Clone, Debug, PartialEq)]
pub struct PostState {
    pub owner: Option<TeamId>,
    /// 0..1: the owner's hold on an owned post, the capturing team's
    /// progress on a neutral one.
    pub charge: f32,
    /// The team whose progress `charge` is on a neutral post.
    pub charging: Option<TeamId>,
    /// Both teams are inside: nothing changes.
    pub contested: bool,
    /// Alive soldiers inside the capture region, per team slot.
    pub present: [u8; 2],
}

/// Who is inside one post's capture region this tick.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PostPresence {
    /// Per team slot.
    pub count: [u8; 2],
    /// The soldiers inside per team slot, in id order (credited with
    /// neutralising and capturing).
    pub inside: [Vec<SoldierId>; 2],
}

/// The whole Conquest state of a match.
#[derive(Clone, Debug, PartialEq)]
pub struct ConquestState {
    pub posts: Vec<PostState>,
    pub rules: Vec<PostRules>,
    /// Per team slot: the whole tickets left, half tickets rounded up (what
    /// the HUD shows and the state hash holds). Always
    /// `ceil(halves / 2)`.
    pub tickets: [u32; 2],
    /// Per team slot: half tickets left (2 per starting ticket). A B1's
    /// death costs 1, a clone's or a B2's 2, a bled ticket 2.
    pub halves: [u32; 2],
    /// Seconds accumulated towards the next bled ticket, per team slot.
    pub bleed_clock: [f32; 2],
    pub bleeding: [bool; 2],
    /// The team losing on the defeat timer, and the seconds left.
    pub defeat: Option<(TeamId, f32)>,
    pub outcome: Option<Outcome>,
    /// Seconds since the match started.
    pub time: f32,
    /// Seconds since each post last sent a `PostCharge` event.
    pub charge_clock: Vec<f32>,
    /// The match's time limit, seconds (none on tat2g_con).
    pub time_limit: Option<f32>,
}

impl ConquestState {
    /// The posts with their starting owners (team 1 or 2; anything else is
    /// neutral; swapped with [`MatchSetup::swap_posts`]) and both teams'
    /// tickets.
    pub fn new(scene: &BattleScene, setup: &MatchSetup, tuning: &ConquestTuning) -> ConquestState {
        let (one, two) = if setup.swap_posts { (TeamId::TWO, TeamId::ONE) } else { (TeamId::ONE, TeamId::TWO) };
        let posts = scene
            .command_posts
            .iter()
            .map(|cp| {
                let owner = match cp.team {
                    1 => Some(one),
                    2 => Some(two),
                    _ => None,
                };
                PostState {
                    owner,
                    charge: if owner.is_some() { 1.0 } else { 0.0 },
                    charging: None,
                    contested: false,
                    present: [0, 0],
                }
            })
            .collect();
        let rules = scene
            .command_posts
            .iter()
            .map(|cp| PostRules {
                capture_time: cp.capture_time.filter(|t| *t > 0.0).unwrap_or(tuning.capture_time),
                neutralize_time: cp.neutralize_time.filter(|t| *t > 0.0).unwrap_or(tuning.neutralize_time),
                bleed_value: tuning.bleed_value,
            })
            .collect();
        let tickets = [u32::from(setup.teams[0].tickets), u32::from(setup.teams[1].tickets)];
        ConquestState {
            posts,
            rules,
            tickets,
            halves: tickets.map(|t| 2 * t),
            bleed_clock: [0.0; 2],
            bleeding: [false; 2],
            defeat: None,
            outcome: None,
            time: 0.0,
            charge_clock: vec![CHARGE_EVENT_PERIOD; scene.command_posts.len()],
            time_limit: setup.time_limit.filter(|t| *t > 0.0),
        }
    }

    /// Advances the rules by `dt` seconds given how many soldiers of each
    /// team slot are inside each post (`presence[post][slot]`). Captures
    /// credit nobody; [`ConquestState::step_with`] names the capturers.
    pub fn step(
        &mut self,
        dt: f32,
        presence: &[[u8; 2]],
        rules: &ConquestRules,
        tuning: &ConquestTuning,
        out: &mut Vec<MatchEvent>,
    ) {
        let p: Vec<PostPresence> =
            presence.iter().map(|&count| PostPresence { count, inside: [Vec::new(), Vec::new()] }).collect();
        self.step_with(dt, &p, rules, tuning, out);
    }

    /// Advances the rules by `dt` seconds: posts, bleeding, the defeat
    /// timer and the time limit. Nothing changes once the match is over.
    pub fn step_with(
        &mut self,
        dt: f32,
        presence: &[PostPresence],
        rules: &ConquestRules,
        tuning: &ConquestTuning,
        out: &mut Vec<MatchEvent>,
    ) {
        if self.outcome.is_some() || dt.is_nan() || dt <= 0.0 {
            return;
        }
        self.time += dt;
        self.charge_clock.resize(self.posts.len(), CHARGE_EVENT_PERIOD);
        for i in 0..self.posts.len() {
            let empty = PostPresence::default();
            let here = presence.get(i).unwrap_or(&empty);
            self.step_post(i, dt, here, tuning, out);
        }
        self.bleed(dt, rules, out);
        self.defeat_timer(dt, rules, out);
        if let Some(limit) = self.time_limit
            && self.outcome.is_none()
            && self.time >= limit
        {
            self.sync_halves();
            let [a, b] = self.tickets;
            // Equal whole tickets: the half tickets decide.
            let winner = match a.cmp(&b).then(self.halves[0].cmp(&self.halves[1])) {
                std::cmp::Ordering::Greater => Some(TeamId::ONE),
                std::cmp::Ordering::Less => Some(TeamId::TWO),
                std::cmp::Ordering::Equal => None,
            };
            self.finish(winner, EndReason::TimeLimit, out);
        }
    }

    /// The capture rate multiplier for `n` soldiers of one team.
    pub fn capture_multiplier(n: u8, tuning: &ConquestTuning) -> f32 {
        if n == 0 {
            return 0.0;
        }
        (1.0 + tuning.extra_capturer_rate * f32::from(n - 1)).min(tuning.max_capture_rate.max(1.0))
    }

    fn step_post(
        &mut self,
        i: usize,
        dt: f32,
        here: &PostPresence,
        tuning: &ConquestTuning,
        out: &mut Vec<MatchEvent>,
    ) {
        let id = PostId(i as u8);
        let rules = self.rules.get(i).copied().unwrap_or(PostRules {
            capture_time: tuning.capture_time,
            neutralize_time: tuning.neutralize_time,
            bleed_value: tuning.bleed_value,
        });
        let capture_rate = 1.0 / rules.capture_time.max(1e-3);
        let neutral_rate = 1.0 / rules.neutralize_time.max(1e-3);
        let post = &mut self.posts[i];
        post.present = here.count;
        let contested = here.count[0] > 0 && here.count[1] > 0;
        if contested != post.contested {
            post.contested = contested;
            out.push(MatchEvent::PostContested { post: id, contested });
        }
        let before = (post.owner, post.charging, post.charge);
        let alone = match here.count {
            [a, 0] if a > 0 => Some((TeamId::ONE, a)),
            [0, b] if b > 0 => Some((TeamId::TWO, b)),
            _ => None,
        };
        let by = |team: TeamId| here.inside[team.slot()].clone();
        if !contested {
            match alone {
                Some((team, n)) => {
                    let m = Self::capture_multiplier(n, tuning);
                    match post.owner {
                        Some(owner) if owner == team => {
                            post.charging = None;
                            post.charge = (post.charge + m * capture_rate * dt).min(1.0);
                        }
                        Some(owner) => {
                            post.charge -= m * neutral_rate * dt;
                            if post.charge <= 0.0 {
                                post.owner = None;
                                post.charge = 0.0;
                                post.charging = None;
                                out.push(MatchEvent::PostNeutralized { post: id, from: owner, by: by(team) });
                            }
                        }
                        None => {
                            let step = m * capture_rate * dt;
                            match post.charging {
                                Some(other) if other != team && post.charge > 0.0 => {
                                    post.charge -= step;
                                    if post.charge <= 0.0 {
                                        post.charge = 0.0;
                                        post.charging = Some(team);
                                    }
                                }
                                _ => {
                                    post.charging = Some(team);
                                    post.charge += step;
                                    if post.charge >= 1.0 {
                                        post.owner = Some(team);
                                        post.charge = 1.0;
                                        post.charging = None;
                                        out.push(MatchEvent::PostCaptured { post: id, team, by: by(team) });
                                    }
                                }
                            }
                        }
                    }
                }
                None => {
                    let step = tuning.idle_return_rate * dt;
                    if post.owner.is_some() {
                        post.charge = (post.charge + step).min(1.0);
                    } else {
                        post.charge = (post.charge - step).max(0.0);
                        if post.charge <= 0.0 {
                            post.charging = None;
                        }
                    }
                }
            }
        }
        let clock = &mut self.charge_clock[i];
        *clock += dt;
        let after = (post.owner, post.charging, post.charge);
        if after != before && *clock >= CHARGE_EVENT_PERIOD {
            *clock = 0.0;
            out.push(MatchEvent::PostCharge { post: id, team: post.owner.or(post.charging), charge: post.charge });
        }
    }

    fn bleed(&mut self, dt: f32, rules: &ConquestRules, out: &mut Vec<MatchEvent>) {
        let total: f32 = self.rules.iter().map(|r| r.bleed_value).sum();
        for slot in 0..2 {
            let team = TeamId::from_slot(slot);
            let opponent = team.other();
            let held: f32 = self
                .posts
                .iter()
                .zip(&self.rules)
                .filter(|(p, _)| p.owner == Some(opponent))
                .map(|(_, r)| r.bleed_value)
                .sum();
            let on = rules.bleed_rate > 0.0 && total > 0.0 && held > total * 0.5;
            if on != self.bleeding[slot] {
                self.bleeding[slot] = on;
                self.bleed_clock[slot] = 0.0;
                out.push(MatchEvent::Bleeding { team, on });
            }
            if on {
                let period = 1.0 / rules.bleed_rate;
                self.bleed_clock[slot] += dt;
                while self.bleed_clock[slot] >= period && self.outcome.is_none() {
                    self.bleed_clock[slot] -= period;
                    self.lose_halves(team, 2, out);
                }
            }
        }
    }

    fn defeat_timer(&mut self, dt: f32, rules: &ConquestRules, out: &mut Vec<MatchEvent>) {
        if self.outcome.is_some() {
            return;
        }
        let first = self.posts.first().and_then(|p| p.owner);
        let sole = first.filter(|&t| self.posts.iter().all(|p| p.owner == Some(t)));
        let holds = rules.multiplayer_rules && rules.defeat_timer_seconds > 0.0 && sole.is_some();
        match (self.defeat, holds) {
            (Some((loser, _)), false) => {
                self.defeat = None;
                out.push(MatchEvent::DefeatTimer { loser, seconds_left: None });
            }
            (Some((loser, left)), true) => {
                let left = left - dt;
                // Half a tick of slack for the rounding of many f32 steps.
                if left <= dt * 0.5 {
                    self.defeat = None;
                    out.push(MatchEvent::DefeatTimer { loser, seconds_left: Some(0.0) });
                    let slot = loser.slot();
                    self.halves[slot] = 0;
                    if self.tickets[slot] > 0 {
                        self.tickets[slot] = 0;
                        out.push(MatchEvent::Tickets { team: loser, left: 0 });
                    }
                    self.finish(Some(loser.other()), EndReason::Posts, out);
                } else {
                    self.defeat = Some((loser, left));
                }
            }
            (None, true) => self.start_defeat(sole, rules, out),
            (None, false) => {}
        }
    }

    fn start_defeat(&mut self, sole: Option<TeamId>, rules: &ConquestRules, out: &mut Vec<MatchEvent>) {
        if let Some(winner) = sole {
            let loser = winner.other();
            self.defeat = Some((loser, rules.defeat_timer_seconds));
            out.push(MatchEvent::DefeatTimer { loser, seconds_left: Some(rules.defeat_timer_seconds) });
        }
    }

    /// A soldier of `team` died: one ticket less while any are left. A team
    /// at 0 tickets loses.
    pub fn on_death(&mut self, team: TeamId, out: &mut Vec<MatchEvent>) {
        self.lose_halves(team, 2, out);
    }

    /// A soldier of `team` whose death costs `halves` half tickets died (a
    /// B1 1, anyone else 2).
    pub fn on_death_cost(&mut self, team: TeamId, halves: u32, out: &mut Vec<MatchEvent>) {
        self.lose_halves(team, halves, out);
    }

    /// `team` loses `n` half tickets while any are left; a `Tickets` event
    /// only when the whole tickets shown change. A team at 0 half tickets
    /// loses.
    pub fn lose_halves(&mut self, team: TeamId, n: u32, out: &mut Vec<MatchEvent>) {
        self.sync_halves();
        let slot = team.slot();
        if self.halves[slot] > 0 {
            self.halves[slot] = self.halves[slot].saturating_sub(n);
            let whole = self.halves[slot].div_ceil(2);
            if whole != self.tickets[slot] {
                self.tickets[slot] = whole;
                out.push(MatchEvent::Tickets { team, left: whole });
            }
        }
        if self.halves[slot] == 0 {
            self.finish(Some(team.other()), EndReason::Tickets, out);
        }
    }

    /// Half tickets follow a whole value set from outside (debug tools and
    /// tests write [`ConquestState::tickets`]).
    fn sync_halves(&mut self) {
        for slot in 0..2 {
            if self.halves[slot].div_ceil(2) != self.tickets[slot] {
                self.halves[slot] = 2 * self.tickets[slot];
            }
        }
    }

    /// Ends the match once.
    fn finish(&mut self, winner: Option<TeamId>, reason: EndReason, out: &mut Vec<MatchEvent>) {
        if self.outcome.is_none() {
            let o = Outcome { winner, reason, at: self.time };
            self.outcome = Some(o);
            out.push(MatchEvent::MatchOver(o));
        }
    }

    /// True when `team` may spawn at `post`: it owns it and no enemy is inside.
    pub fn can_spawn(&self, team: TeamId, post: PostId) -> bool {
        self.posts.get(post.index()).is_some_and(|p| p.owner == Some(team) && p.present[team.other().slot()] == 0)
    }

    /// The posts `team` owns.
    pub fn owned_by(&self, team: TeamId) -> impl Iterator<Item = PostId> + '_ {
        self.posts.iter().enumerate().filter(move |(_, p)| p.owner == Some(team)).map(|(i, _)| PostId(i as u8))
    }

    pub fn tickets_of(&self, team: TeamId) -> u32 {
        self.tickets[team.slot()]
    }
}

/// True when a soldier standing at `feet` counts as inside `post`'s
/// capture region: its feet or its chest (1.2 m up) inside, the test the
/// match uses for presence.
pub fn in_capture_region(scene: &BattleScene, post: PostId, feet: glam::Vec3) -> bool {
    scene
        .command_posts
        .get(post.index())
        .and_then(|c| c.capture.as_ref())
        .is_some_and(|v| v.contains(feet.to_array()) || v.contains((feet + glam::Vec3::Y * 1.2).to_array()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::MatchOverrides;

    const HZ: f32 = 120.0;
    const DT: f32 = 1.0 / HZ;

    fn arena_state(tickets: &str) -> ConquestState {
        let scene = battle_scene::test_arena();
        let o = MatchOverrides { tickets: tickets.parse().unwrap(), ..Default::default() };
        let setup = MatchSetup::from_scene(&scene, &o, false).unwrap();
        ConquestState::new(&scene, &setup, &ConquestTuning::default())
    }

    /// Six posts as on tat2g_con: team 1 owns 0, 1 and 5, team 2 owns 2, 3 and 4.
    fn tat2_layout() -> ConquestState {
        let mut c = arena_state("150");
        let owners = [1, 1, 2, 2, 2, 1];
        c.posts = owners
            .iter()
            .map(|&o| PostState {
                owner: Some(TeamId(o)),
                charge: 1.0,
                charging: None,
                contested: false,
                present: [0, 0],
            })
            .collect();
        c.rules = vec![PostRules { capture_time: 10.0, neutralize_time: 12.0, bleed_value: 1.0 }; 6];
        c.charge_clock = vec![CHARGE_EVENT_PERIOD; 6];
        c
    }

    fn presence(posts: usize, at: usize, count: [u8; 2]) -> Vec<PostPresence> {
        let mut p = vec![PostPresence::default(); posts];
        let slot = usize::from(count[0] == 0);
        let mut inside = [Vec::new(), Vec::new()];
        inside[slot].push(SoldierId(3));
        p[at] = PostPresence { count, inside };
        p
    }

    /// Steps until `done` holds; returns the ticks taken.
    fn run_until(
        c: &mut ConquestState,
        p: &[PostPresence],
        ev: &mut Vec<MatchEvent>,
        max: u32,
        done: impl Fn(&ConquestState) -> bool,
    ) -> u32 {
        let rules = ConquestRules::default();
        let t = ConquestTuning::default();
        for n in 1..=max {
            c.step_with(DT, p, &rules, &t, ev);
            if done(c) {
                return n;
            }
        }
        panic!("not done after {max} ticks: {:?}", c.posts);
    }

    #[test]
    fn starts_with_the_mission_owners_and_tickets() {
        let c = arena_state("50");
        assert_eq!(c.posts.len(), 2);
        assert_eq!(c.posts[0].owner, Some(TeamId::ONE));
        assert_eq!(c.posts[1].owner, Some(TeamId::TWO));
        assert_eq!(c.tickets, [50, 50]);
        assert!(c.can_spawn(TeamId::ONE, PostId(0)));
        assert!(!c.can_spawn(TeamId::ONE, PostId(1)));
    }

    #[test]
    fn a_death_costs_a_ticket_and_zero_tickets_lose() {
        let mut c = arena_state("2");
        let mut ev = Vec::new();
        c.on_death(TeamId::TWO, &mut ev);
        assert_eq!(c.tickets, [2, 1]);
        assert!(c.outcome.is_none());
        c.on_death(TeamId::TWO, &mut ev);
        let o = c.outcome.expect("over");
        assert_eq!((o.winner, o.reason), (Some(TeamId::ONE), EndReason::Tickets));
        assert!(matches!(ev.last(), Some(MatchEvent::MatchOver(_))));
        // Once only, and nothing moves after it.
        c.on_death(TeamId::ONE, &mut ev);
        c.on_death(TeamId::TWO, &mut ev);
        assert_eq!(ev.iter().filter(|e| matches!(e, MatchEvent::MatchOver(_))).count(), 1);
        let before = c.clone();
        c.step_with(DT, &presence(2, 1, [3, 0]), &ConquestRules::default(), &ConquestTuning::default(), &mut ev);
        assert_eq!(c, before);
    }

    #[test]
    fn one_capturer_neutralises_in_12_s_then_captures_in_10_s() {
        let mut c = arena_state("50");
        let mut ev = Vec::new();
        // One Imperial alone on the Rebel post.
        let p = presence(2, 1, [1, 0]);
        let n = run_until(&mut c, &p, &mut ev, 3000, |c| c.posts[1].owner.is_none());
        assert!((n as i64 - 1440).abs() <= 1, "neutralised after {n} ticks");
        assert!(ev.iter().any(|e| matches!(
            e,
            MatchEvent::PostNeutralized { post: PostId(1), from: TeamId::TWO, by } if by == &[SoldierId(3)]
        )));
        let n = run_until(&mut c, &p, &mut ev, 3000, |c| c.posts[1].owner == Some(TeamId::ONE));
        assert!((n as i64 - 1200).abs() <= 1, "captured after {n} ticks");
        assert!(ev.iter().any(|e| matches!(e, MatchEvent::PostCaptured { post: PostId(1), team: TeamId::ONE, .. })));
        assert_eq!(c.posts[1].charge, 1.0);
        // PostCharge at most 4 times a second while it moved (22 s).
        let charges = ev.iter().filter(|e| matches!(e, MatchEvent::PostCharge { post: PostId(1), .. })).count();
        assert!((80..=89).contains(&charges), "{charges} charge events");
    }

    #[test]
    fn two_capturers_work_one_and_a_half_times_as_fast() {
        let mut c = arena_state("50");
        let mut ev = Vec::new();
        let p = presence(2, 1, [2, 0]);
        let n = run_until(&mut c, &p, &mut ev, 3000, |c| c.posts[1].owner.is_none());
        assert!((n as i64 - 960).abs() <= 1, "neutralised after {n} ticks");
        let n = run_until(&mut c, &p, &mut ev, 3000, |c| c.posts[1].owner == Some(TeamId::ONE));
        assert!((n as i64 - 800).abs() <= 1, "captured after {n} ticks");
        let t = ConquestTuning::default();
        assert_eq!(ConquestState::capture_multiplier(1, &t), 1.0);
        assert_eq!(ConquestState::capture_multiplier(3, &t), 2.0);
        assert_eq!(ConquestState::capture_multiplier(9, &t), 3.0, "capped");
    }

    #[test]
    fn contested_posts_freeze_and_empty_posts_drift_back() {
        let mut c = arena_state("50");
        let mut ev = Vec::new();
        let rules = ConquestRules::default();
        let t = ConquestTuning::default();
        // Half drained by one Imperial.
        run_until(&mut c, &presence(2, 1, [1, 0]), &mut ev, 3000, |c| c.posts[1].charge <= 0.5);
        let half = c.posts[1].charge;
        // A Rebel walks in: contested, frozen.
        ev.clear();
        for _ in 0..600 {
            c.step_with(DT, &presence(2, 1, [1, 1]), &rules, &t, &mut ev);
        }
        assert_eq!(c.posts[1].charge, half);
        assert!(c.posts[1].contested);
        assert!(ev.contains(&MatchEvent::PostContested { post: PostId(1), contested: true }));
        // Everyone leaves: the charge returns to the owner at 0.1/s.
        for _ in 0..120 {
            c.step_with(DT, &presence(2, 0, [0, 0]), &rules, &t, &mut ev);
        }
        assert!(!c.posts[1].contested);
        assert!((c.posts[1].charge - (half + 0.1)).abs() < 1e-3, "{} from {half}", c.posts[1].charge);
        // The owner alone restores at the capture rate (1/10 per second).
        let before = c.posts[1].charge;
        for _ in 0..120 {
            c.step_with(DT, &presence(2, 1, [0, 1]), &rules, &t, &mut ev);
        }
        assert!((c.posts[1].charge - (before + 0.1)).abs() < 1e-3);
        // A neutral post's partial capture drains away when left alone.
        let mut c = arena_state("50");
        c.posts[1] =
            PostState { owner: None, charge: 0.3, charging: Some(TeamId::ONE), contested: false, present: [0, 0] };
        for _ in 0..(3 * 120 + 2) {
            c.step_with(DT, &presence(2, 0, [0, 0]), &rules, &t, &mut ev);
        }
        assert_eq!((c.posts[1].charge, c.posts[1].charging), (0.0, None));
        // Another team's progress is drained before its own starts.
        c.posts[1] =
            PostState { owner: None, charge: 0.5, charging: Some(TeamId::ONE), contested: false, present: [0, 0] };
        let n = run_until(&mut c, &presence(2, 1, [0, 1]), &mut ev, 3000, |c| c.posts[1].owner == Some(TeamId::TWO));
        assert!((n as i64 - 1800).abs() <= 2, "{n} ticks to drain half and capture");
    }

    #[test]
    fn bleeding_starts_at_four_of_six_posts() {
        let mut c = tat2_layout();
        let rules = ConquestRules::default();
        let t = ConquestTuning::default();
        let mut ev = Vec::new();
        let none = vec![PostPresence::default(); 6];
        // Three each: nobody bleeds.
        for _ in 0..1200 {
            c.step_with(DT, &none, &rules, &t, &mut ev);
        }
        assert_eq!(c.tickets, [150, 150]);
        assert_eq!(c.bleeding, [false, false]);
        // Team 1 takes a fourth post: team 2 bleeds one ticket per 3 s.
        c.posts[2].owner = Some(TeamId::ONE);
        c.step_with(DT, &none, &rules, &t, &mut ev);
        assert!(ev.contains(&MatchEvent::Bleeding { team: TeamId::TWO, on: true }));
        assert_eq!(c.bleeding, [false, true]);
        for _ in 0..(30 * 120) {
            c.step_with(DT, &none, &rules, &t, &mut ev);
        }
        assert_eq!(c.tickets, [150, 140], "30 s of bleeding");
        // Back to three: it stops.
        c.posts[2].owner = None;
        c.step_with(DT, &none, &rules, &t, &mut ev);
        assert!(ev.contains(&MatchEvent::Bleeding { team: TeamId::TWO, on: false }));
        for _ in 0..1200 {
            c.step_with(DT, &none, &rules, &t, &mut ev);
        }
        assert_eq!(c.tickets, [150, 140]);
    }

    #[test]
    fn the_defeat_timer_zeroes_tickets_after_20_s_and_cancels_on_a_change() {
        let mut c = tat2_layout();
        let rules = ConquestRules::default();
        let t = ConquestTuning::default();
        let mut ev = Vec::new();
        let none = vec![PostPresence::default(); 6];
        for p in &mut c.posts {
            p.owner = Some(TeamId::ONE);
        }
        c.step_with(DT, &none, &rules, &t, &mut ev);
        assert_eq!(c.defeat.map(|d| d.0), Some(TeamId::TWO));
        assert!(ev.contains(&MatchEvent::DefeatTimer { loser: TeamId::TWO, seconds_left: Some(20.0) }));
        // Ten seconds in, team 2 neutralises a post: cancelled.
        for _ in 0..1200 {
            c.step_with(DT, &none, &rules, &t, &mut ev);
        }
        c.posts[4].owner = None;
        c.posts[4].charge = 0.0;
        c.step_with(DT, &none, &rules, &t, &mut ev);
        assert_eq!(c.defeat, None);
        assert!(ev.contains(&MatchEvent::DefeatTimer { loser: TeamId::TWO, seconds_left: None }));
        // Team 1 takes it again: a fresh 20 s, then team 2's tickets go to 0.
        c.posts[4].owner = Some(TeamId::ONE);
        c.posts[4].charge = 1.0;
        let n = run_until(&mut c, &none, &mut ev, 5000, |c| c.outcome.is_some());
        assert!((n as i64 - 2400).abs() <= 1, "defeat after {n} ticks");
        assert_eq!(c.tickets[1], 0);
        let o = c.outcome.unwrap();
        assert_eq!((o.winner, o.reason), (Some(TeamId::ONE), EndReason::Posts));
        assert_eq!(ev.iter().filter(|e| matches!(e, MatchEvent::MatchOver(_))).count(), 1);
    }

    #[test]
    fn the_time_limit_gives_the_win_to_more_tickets() {
        let mut c = arena_state("50");
        c.time_limit = Some(1.0);
        c.tickets = [10, 12];
        let mut ev = Vec::new();
        run_until(&mut c, &presence(2, 0, [0, 0]), &mut ev, 200, |c| c.outcome.is_some());
        let o = c.outcome.unwrap();
        assert_eq!((o.winner, o.reason), (Some(TeamId::TWO), EndReason::TimeLimit));
        let mut c = arena_state("50");
        c.time_limit = Some(1.0);
        run_until(&mut c, &presence(2, 0, [0, 0]), &mut ev, 200, |c| c.outcome.is_some());
        assert_eq!(c.outcome.unwrap().winner, None, "equal tickets draw");
    }

    fn tickets_events(ev: &[MatchEvent]) -> Vec<(TeamId, u32)> {
        ev.iter()
            .filter_map(|e| match *e {
                MatchEvent::Tickets { team, left } => Some((team, left)),
                _ => None,
            })
            .collect()
    }

    /// Half tickets (`clone-wars.md` 4.2, D3): a B1 costs one half, a clone
    /// or a B2 two; the shown value is the halves rounded up and its event
    /// fires only when it changes.
    #[test]
    fn a_b1_costs_half_a_ticket() {
        let mut c = arena_state("150");
        assert_eq!((c.halves, c.tickets), ([300, 300], [150, 150]));
        let mut ev = Vec::new();
        c.on_death_cost(TeamId::TWO, 1, &mut ev);
        assert_eq!((c.halves[1], c.tickets[1]), (299, 150));
        assert!(ev.is_empty(), "no change shown: {ev:?}");
        c.on_death_cost(TeamId::TWO, 1, &mut ev);
        assert_eq!((c.halves[1], c.tickets[1]), (298, 149));
        assert_eq!(tickets_events(&ev), [(TeamId::TWO, 149)]);
        // A clone or a B2: a whole ticket, one event.
        ev.clear();
        c.on_death_cost(TeamId::ONE, 2, &mut ev);
        c.on_death_cost(TeamId::TWO, 2, &mut ev);
        assert_eq!((c.halves, c.tickets), ([298, 296], [149, 148]));
        assert_eq!(tickets_events(&ev), [(TeamId::ONE, 149), (TeamId::TWO, 148)]);
        // From an odd count a whole ticket shows one less too.
        ev.clear();
        c.on_death_cost(TeamId::TWO, 1, &mut ev);
        c.on_death_cost(TeamId::TWO, 2, &mut ev);
        assert_eq!((c.halves[1], c.tickets[1]), (293, 147));
        assert_eq!(tickets_events(&ev), [(TeamId::TWO, 147)]);
        assert!(c.outcome.is_none());
    }

    #[test]
    fn a_team_at_one_half_ticket_that_loses_a_b1_loses() {
        let mut c = arena_state("1");
        let mut ev = Vec::new();
        c.on_death_cost(TeamId::TWO, 1, &mut ev);
        assert_eq!((c.halves[1], c.tickets[1], c.outcome), (1, 1, None));
        c.on_death_cost(TeamId::TWO, 1, &mut ev);
        assert_eq!((c.halves[1], c.tickets[1]), (0, 0));
        let o = c.outcome.expect("over");
        assert_eq!((o.winner, o.reason), (Some(TeamId::ONE), EndReason::Tickets));
        assert_eq!(tickets_events(&ev), [(TeamId::TWO, 0)]);
        // A clone's death at one half also ends it.
        let mut c = arena_state("1");
        c.on_death_cost(TeamId::ONE, 1, &mut ev);
        c.on_death_cost(TeamId::ONE, 2, &mut ev);
        assert_eq!((c.halves[0], c.outcome.map(|o| o.winner)), (0, Some(Some(TeamId::TWO))));
    }

    #[test]
    fn bleeding_costs_a_whole_ticket_from_an_odd_count_too() {
        let mut c = tat2_layout();
        let rules = ConquestRules::default();
        let t = ConquestTuning::default();
        let mut ev = Vec::new();
        let none = vec![PostPresence::default(); 6];
        c.on_death_cost(TeamId::TWO, 1, &mut ev);
        assert_eq!((c.halves[1], c.tickets[1]), (299, 150));
        c.posts[2].owner = Some(TeamId::ONE);
        for _ in 0..(3 * 120 + 1) {
            c.step_with(DT, &none, &rules, &t, &mut ev);
        }
        assert_eq!((c.halves[1], c.tickets[1]), (297, 149), "one bled ticket: two halves");
        assert_eq!(tickets_events(&ev), [(TeamId::TWO, 149)]);
        // The defeat timer takes every half.
        for p in &mut c.posts {
            p.owner = Some(TeamId::ONE);
        }
        run_until(&mut c, &none, &mut ev, 5000, |c| c.outcome.is_some());
        assert_eq!((c.halves[1], c.tickets[1]), (0, 0));
    }

    /// A post set swap: every post team 1 starts with goes to team 2 and
    /// the reverse; neutral posts stay neutral.
    #[test]
    fn swapped_posts_start_with_the_other_team() {
        let mut scene = battle_scene::test_arena();
        let o = MatchOverrides { swap_posts: true, ..Default::default() };
        let setup = MatchSetup::from_scene(&scene, &o, false).unwrap();
        let c = ConquestState::new(&scene, &setup, &ConquestTuning::default());
        assert_eq!((c.posts[0].owner, c.posts[1].owner), (Some(TeamId::TWO), Some(TeamId::ONE)));
        assert_eq!(c.posts[0].charge, 1.0);
        // The tat2 layout (posts 0, 1 and 5 team 1's, 2 to 4 team 2's) and a
        // neutral seventh.
        let cp = scene.command_posts[0].clone();
        scene.command_posts =
            [1, 1, 2, 2, 2, 1, 0].into_iter().map(|team| battle_scene::CommandPost { team, ..cp.clone() }).collect();
        let owners = |swap: bool| {
            let setup = MatchSetup { swap_posts: swap, ..setup.clone() };
            ConquestState::new(&scene, &setup, &ConquestTuning::default())
                .posts
                .iter()
                .map(|p| p.owner.map_or(0, |t| t.0))
                .collect::<Vec<u8>>()
        };
        assert_eq!(owners(false), [1, 1, 2, 2, 2, 1, 0]);
        assert_eq!(owners(true), [2, 2, 1, 1, 1, 2, 0]);
    }
}
