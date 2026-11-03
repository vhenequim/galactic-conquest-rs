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
//! Skeleton state: [`ConquestState::new`] (initial owners and tickets),
//! [`ConquestState::on_death`] and [`ConquestState::can_spawn`] work;
//! [`ConquestState::step`] only records who is inside each post. Capture,
//! bleed and the defeat timer are the sim-core module's work.

use battle_scene::{BattleScene, ConquestRules};

use crate::events::{EndReason, MatchEvent, Outcome};
use crate::ids::{PostId, TeamId};
use crate::setup::MatchSetup;
use crate::tuning::ConquestTuning;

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

/// The whole Conquest state of a match.
#[derive(Clone, Debug, PartialEq)]
pub struct ConquestState {
    pub posts: Vec<PostState>,
    pub rules: Vec<PostRules>,
    /// Per team slot.
    pub tickets: [u32; 2],
    /// Seconds accumulated towards the next bled ticket, per team slot.
    pub bleed_clock: [f32; 2],
    pub bleeding: [bool; 2],
    /// The team losing on the defeat timer, and the seconds left.
    pub defeat: Option<(TeamId, f32)>,
    pub outcome: Option<Outcome>,
    /// Seconds since the match started.
    pub time: f32,
}

impl ConquestState {
    /// The posts with their starting owners (team 1 or 2; anything else is
    /// neutral) and both teams' tickets.
    pub fn new(scene: &BattleScene, setup: &MatchSetup, tuning: &ConquestTuning) -> ConquestState {
        let posts = scene
            .command_posts
            .iter()
            .map(|cp| {
                let owner = match cp.team {
                    1 => Some(TeamId::ONE),
                    2 => Some(TeamId::TWO),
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
        ConquestState {
            posts,
            rules,
            tickets: [u32::from(setup.teams[0].tickets), u32::from(setup.teams[1].tickets)],
            bleed_clock: [0.0; 2],
            bleeding: [false; 2],
            defeat: None,
            outcome: None,
            time: 0.0,
        }
    }

    /// Advances the posts by `dt` seconds given who is inside each
    /// (`presence[post][team slot]`). Skeleton: records presence and
    /// contest only.
    pub fn step(
        &mut self,
        dt: f32,
        presence: &[[u8; 2]],
        _rules: &ConquestRules,
        _tuning: &ConquestTuning,
        out: &mut Vec<MatchEvent>,
    ) {
        self.time += dt;
        for (i, (post, p)) in self.posts.iter_mut().zip(presence).enumerate() {
            post.present = *p;
            let contested = p[0] > 0 && p[1] > 0;
            if contested != post.contested {
                post.contested = contested;
                out.push(MatchEvent::PostContested { post: PostId(i as u8), contested });
            }
        }
    }

    /// A soldier of `team` died: one ticket less while any are left. A team
    /// at 0 tickets loses.
    pub fn on_death(&mut self, team: TeamId, out: &mut Vec<MatchEvent>) {
        let left = &mut self.tickets[team.slot()];
        if *left > 0 {
            *left -= 1;
            out.push(MatchEvent::Tickets { team, left: *left });
        }
        if *left == 0 && self.outcome.is_none() {
            let o = Outcome { winner: Some(team.other()), reason: EndReason::Tickets, at: self.time };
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::MatchOverrides;

    #[test]
    fn starts_with_the_mission_owners_and_tickets() {
        let scene = battle_scene::test_arena();
        let setup = MatchSetup::from_scene(&scene, &MatchOverrides::default(), false).unwrap();
        let c = ConquestState::new(&scene, &setup, &ConquestTuning::default());
        assert_eq!(c.posts.len(), 2);
        assert_eq!(c.posts[0].owner, Some(TeamId::ONE));
        assert_eq!(c.posts[1].owner, Some(TeamId::TWO));
        assert_eq!(c.tickets, [50, 50]);
        assert!(c.can_spawn(TeamId::ONE, PostId(0)));
        assert!(!c.can_spawn(TeamId::ONE, PostId(1)));
    }

    #[test]
    fn a_death_costs_a_ticket_and_zero_tickets_lose() {
        let scene = battle_scene::test_arena();
        let o = MatchOverrides { tickets: "2".parse().unwrap(), ..Default::default() };
        let setup = MatchSetup::from_scene(&scene, &o, false).unwrap();
        let mut c = ConquestState::new(&scene, &setup, &ConquestTuning::default());
        let mut ev = Vec::new();
        c.on_death(TeamId::TWO, &mut ev);
        assert_eq!(c.tickets, [2, 1]);
        assert!(c.outcome.is_none());
        c.on_death(TeamId::TWO, &mut ev);
        let o = c.outcome.expect("over");
        assert_eq!((o.winner, o.reason), (Some(TeamId::ONE), EndReason::Tickets));
        assert!(matches!(ev.last(), Some(MatchEvent::MatchOver(_))));
    }
}
