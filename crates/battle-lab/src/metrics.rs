//! Match metrics, gathered from the events of every tick. The skeleton
//! counts the basics; the sim-core module adds the full list of the design
//! (accuracy by range band and difficulty, reaction times, time to first
//! contact, cover time, ticket curves, post timelines, stuck positions,
//! the omniscience audit, cost per tick).

use battle_sim::Match;
use battle_sim::events::MatchEvent;
use serde::Serialize;

/// Counters over one match.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Metrics {
    pub spawns: u32,
    pub shots: u32,
    pub kills: u32,
    pub captures: u32,
    pub neutralizations: u32,
    /// Stuck events per stage (index 0 is stage 1).
    pub stuck: [u32; 4],
    /// Seconds into the match of the first damage, if any.
    pub first_damage_s: Option<f32>,
    /// (seconds, team 1 tickets, team 2 tickets) every 5 s.
    pub tickets: Vec<(f32, u32, u32)>,
}

impl Metrics {
    pub fn new(_m: &Match) -> Metrics {
        Metrics::default()
    }

    /// Reads the tick `m` just stepped.
    pub fn observe(&mut self, m: &Match) {
        for e in m.events() {
            match e {
                MatchEvent::Spawned { .. } => self.spawns += 1,
                MatchEvent::Shot { .. } => self.shots += 1,
                MatchEvent::Killed { .. } => self.kills += 1,
                MatchEvent::PostCaptured { .. } => self.captures += 1,
                MatchEvent::PostNeutralized { .. } => self.neutralizations += 1,
                MatchEvent::Damaged { .. } if self.first_damage_s.is_none() => self.first_damage_s = Some(m.time()),
                MatchEvent::Stuck { stage, .. } => {
                    let i = usize::from(stage.saturating_sub(1)).min(3);
                    self.stuck[i] += 1;
                }
                _ => {}
            }
        }
        let every = (5.0 / m.dt()).round().max(1.0) as u64;
        if m.tick().is_multiple_of(every) {
            let c = m.conquest();
            self.tickets.push((m.time(), c.tickets[0], c.tickets[1]));
        }
    }
}
