//! The seam between the simulation and the bots. [`crate::sim::Match::step`]
//! asks an [`Agents`] for every bot's input each tick; `battle_ai::Brains`
//! is the real one, [`NoAgents`] leaves bots idle.

use glam::Vec3;

use crate::ids::{PostId, SoldierId};
use crate::soldier::SoldierInput;
use crate::view::MatchView;

/// Telemetry from the bots, for the lab's metrics.
#[derive(Clone, Debug, PartialEq)]
pub enum AgentNote {
    /// Stuck recovery reached `stage` (1 jump and side step, 2 replan,
    /// 3 new goal, 4 warp).
    Stuck { soldier: SoldierId, stage: u8, at: Vec3 },
    /// A warp (stage 4), only where no human could see it.
    Warped { soldier: SoldierId, from: Vec3, to: Vec3 },
    /// A path query failed.
    PathFailed { soldier: SoldierId, to: Vec3 },
    /// A bot noticed an enemy (awareness reached 1).
    Spotted { soldier: SoldierId, target: SoldierId, distance: f32 },
    /// Seconds from spotting to the first shot.
    Reacted { soldier: SoldierId, target: SoldierId, seconds: f32 },
    /// A bot acted on an enemy it had no contact for (must never happen).
    Omniscience { soldier: SoldierId, target: SoldierId },
}

/// Bot brains, called by the match every tick.
pub trait Agents {
    /// Fill `inputs[i]` for every bot soldier `i` (index = `SoldierId`).
    /// Each slot starts the tick at `SoldierInput::default()`; the human's
    /// and dead soldiers' slots are ignored.
    fn think(&mut self, view: &MatchView<'_>, inputs: &mut [SoldierInput]);

    /// Where a waiting bot wants to spawn; `None` to wait. Called for bots
    /// whose respawn wait is over, every tick until they spawn.
    fn spawn_choice(&mut self, view: &MatchView<'_>, soldier: SoldierId) -> Option<PostId>;

    /// Hands over the telemetry gathered since the last call.
    fn drain_notes(&mut self, _out: &mut Vec<AgentNote>) {}
}

/// Bots that stand still, and spawn at the first post their team owns.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoAgents;

impl Agents for NoAgents {
    fn think(&mut self, _view: &MatchView<'_>, _inputs: &mut [SoldierInput]) {}

    fn spawn_choice(&mut self, view: &MatchView<'_>, soldier: SoldierId) -> Option<PostId> {
        let team = view.roster().find(|r| r.id == soldier)?.team;
        view.conquest().owned_by(team).find(|&p| view.conquest().can_spawn(team, p))
    }
}
