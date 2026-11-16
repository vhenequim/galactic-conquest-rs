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
    /// A bot's callout to its team (the app shows it as a text label; the
    /// voice hook plays it).
    Callout { soldier: SoldierId, kind: CalloutKind },
    /// A bot turned or reacted toward a direction it believes a threat is
    /// in: from its eye, a horizontal unit direction, where the knowledge
    /// came from, and the team mate it was about (`None`: itself). The lab
    /// compares the direction with the truth.
    Cue { soldier: SoldierId, source: CueSource, eye: Vec3, dir: Vec3, about: Option<SoldierId> },
}

/// What a callout says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CalloutKind {
    /// "Contact!": an enemy spotted.
    Contact,
    /// "Taking fire!": the caller was hit or is reacting to fire.
    TakingFire,
    /// "Man down!": a friend died near the caller.
    ManDown,
    /// "Moving!": the caller is displacing to cover.
    Moving,
    /// "Covering!": the caller gives cover fire.
    Covering,
    /// "Reloading!".
    Reloading,
    /// "Grenade!": a grenade thrown by the caller or seen coming (S3).
    Grenade,
    /// "Medic!": a downed soldier calls for a medic (S3).
    NeedMedic,
    /// "Reviving!": the caller kneels at a downed friend (S3).
    Reviving,
    /// "Yes sir" / "Roger roger": an order acknowledged (S3).
    Acknowledge,
    /// "Enemy down!": the caller's shot downed or killed an enemy (S3).
    EnemyDown,
    /// "Rocket!": a rocket seen coming (S3).
    Rocket,
}

impl CalloutKind {
    pub const ALL: [CalloutKind; 12] = [
        CalloutKind::Contact,
        CalloutKind::TakingFire,
        CalloutKind::ManDown,
        CalloutKind::Moving,
        CalloutKind::Covering,
        CalloutKind::Reloading,
        CalloutKind::Grenade,
        CalloutKind::NeedMedic,
        CalloutKind::Reviving,
        CalloutKind::Acknowledge,
        CalloutKind::EnemyDown,
        CalloutKind::Rocket,
    ];

    /// The line as shown over the bot.
    pub fn text(self) -> &'static str {
        match self {
            CalloutKind::Contact => "Contact!",
            CalloutKind::TakingFire => "Taking fire!",
            CalloutKind::ManDown => "Man down!",
            CalloutKind::Moving => "Moving!",
            CalloutKind::Covering => "Covering!",
            CalloutKind::Reloading => "Reloading!",
            CalloutKind::Grenade => "Grenade!",
            CalloutKind::NeedMedic => "Medic!",
            CalloutKind::Reviving => "Reviving!",
            CalloutKind::Acknowledge => "Copy that!",
            CalloutKind::EnemyDown => "Enemy down!",
            CalloutKind::Rocket => "Rocket!",
        }
    }
}

/// Where a bot's belief about a threat direction came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CueSource {
    /// Its own hit (damage direction, as the player's HUD shows it).
    Hit,
    /// A bolt passing close (the bolt's own line).
    NearMiss,
    /// It saw a friend hit (the bolt's line at the friend).
    SeenAllyHit,
    /// A friend hit or killed within earshot, direction from hearing.
    AllyNear,
    /// A team mate's "Taking fire" or "Man down" callout.
    Callout,
}

impl CueSource {
    pub const ALL: [CueSource; 5] =
        [CueSource::Hit, CueSource::NearMiss, CueSource::SeenAllyHit, CueSource::AllyNear, CueSource::Callout];

    pub fn name(self) -> &'static str {
        match self {
            CueSource::Hit => "hit",
            CueSource::NearMiss => "near miss",
            CueSource::SeenAllyHit => "seen ally hit",
            CueSource::AllyNear => "ally near",
            CueSource::Callout => "callout",
        }
    }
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

    /// The class a waiting bot plays from its next spawn, as an index into
    /// [`MatchView::classes`]; `None` keeps its class (S3: the era's squad
    /// slots fix each bot's class, so the default keeps it). Called with
    /// [`Agents::spawn_choice`], before the bot spawns.
    fn class_choice(&mut self, _view: &MatchView<'_>, _soldier: SoldierId) -> Option<usize> {
        None
    }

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
