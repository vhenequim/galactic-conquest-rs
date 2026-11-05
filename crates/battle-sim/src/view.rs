//! What bots may read of a match, with the information discipline built
//! into the API.
//!
//! A [`MatchView`] gives the public state (the map, post ownership and
//! charge, tickets, the roster, the kill feed) and, per team, a
//! [`TeamView`] of that team's own soldiers and the events they took part
//! in. True enemy positions are only behind [`MatchView::sensors`], which
//! only `battle_ai::perception` may call: it turns them into what a bot
//! could have seen or heard. `battle_ai` has a source test that fails when
//! `sensors()` is called anywhere else, and the lab audits shots and view
//! tracking for knowledge a bot could not have.

use battle_scene::BattleScene;

use crate::classes::ClassSpec;
use crate::conquest::ConquestState;
use crate::events::MatchEvent;
use crate::history::History;
use crate::ids::{SoldierId, TeamId, Tick};
use crate::setup::MatchSetup;
use crate::sim::BoltFlight;
use crate::soldier::{Control, Soldier};
use crate::world::SceneWorld;

/// A match as the bots see it at the start of a tick.
#[derive(Clone, Copy)]
pub struct MatchView<'a> {
    pub(crate) tick: Tick,
    pub(crate) dt: f32,
    pub(crate) scene: &'a BattleScene,
    pub(crate) world: &'a SceneWorld,
    pub(crate) setup: &'a MatchSetup,
    pub(crate) classes: &'a [ClassSpec],
    pub(crate) conquest: &'a ConquestState,
    pub(crate) soldiers: &'a [Soldier],
    pub(crate) history: &'a History,
    /// The previous tick's events.
    pub(crate) events: &'a [MatchEvent],
    pub(crate) bolts: &'a [BoltFlight],
}

/// One line of the roster: what the scoreboard shows of a soldier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RosterEntry<'a> {
    pub id: SoldierId,
    pub team: TeamId,
    pub control: Control,
    pub name: &'a str,
    pub alive: bool,
    /// The soldier's class, an index into [`MatchView::classes`]: public,
    /// like its model (anyone who sees a B2 knows it is one).
    pub class: usize,
}

impl<'a> MatchView<'a> {
    pub fn tick(&self) -> Tick {
        self.tick
    }

    /// Seconds per tick.
    pub fn dt(&self) -> f32 {
        self.dt
    }

    /// Seconds since the match started.
    pub fn time(&self) -> f32 {
        self.tick as f32 * self.dt
    }

    /// The map: colliders, posts, AI graph, hints, barriers.
    pub fn scene(&self) -> &'a BattleScene {
        self.scene
    }

    /// The static collision world (line of sight against walls is fine:
    /// geometry is public).
    pub fn world(&self) -> &'a SceneWorld {
        self.world
    }

    pub fn setup(&self) -> &'a MatchSetup {
        self.setup
    }

    /// The classes, by `Soldier::class` (public: a soldier's class is its
    /// model). Bolt speed for leading, weapon numbers for burst control,
    /// run speed for motion error, damage taken for where to aim.
    pub fn classes(&self) -> &'a [ClassSpec] {
        self.classes
    }

    /// The class soldier `id` plays (public, as its model is), if it exists.
    pub fn class_of(&self, id: SoldierId) -> Option<&'a ClassSpec> {
        self.soldiers.get(id.index()).and_then(|s| self.classes.get(s.class))
    }

    /// Post owners and charge, tickets, bleeding, the defeat timer: all on
    /// the player's HUD too.
    pub fn conquest(&self) -> &'a ConquestState {
        self.conquest
    }

    /// Every soldier's id, team, control, name, whether they are alive and
    /// their class.
    pub fn roster(&self) -> impl Iterator<Item = RosterEntry<'a>> + 'a {
        self.soldiers.iter().map(|s| RosterEntry {
            id: s.id,
            team: s.team,
            control: s.control,
            name: &s.name,
            alive: s.is_alive(),
            class: s.class,
        })
    }

    /// The previous tick's public events: kills (the kill feed), post
    /// changes, tickets, bleeding, the defeat timer, the end.
    pub fn public_events(&self) -> impl Iterator<Item = &'a MatchEvent> + 'a {
        self.events.iter().filter(|e| {
            matches!(
                e,
                MatchEvent::Killed { .. }
                    | MatchEvent::PostCharge { .. }
                    | MatchEvent::PostContested { .. }
                    | MatchEvent::PostNeutralized { .. }
                    | MatchEvent::PostCaptured { .. }
                    | MatchEvent::Tickets { .. }
                    | MatchEvent::Bleeding { .. }
                    | MatchEvent::DefeatTimer { .. }
                    | MatchEvent::MatchOver(_)
            )
        })
    }

    /// One team's own view.
    pub fn team(&self, team: TeamId) -> TeamView<'a> {
        TeamView { team, soldiers: self.soldiers, events: self.events }
    }

    /// True positions of everyone, recent history, sounds and bolts. Only
    /// `battle_ai::perception` may call this (see the module docs).
    pub fn sensors(&self) -> Sensors<'a> {
        Sensors { soldiers: self.soldiers, history: self.history, events: self.events, bolts: self.bolts }
    }
}

/// A team's own soldiers and the events they took part in.
#[derive(Clone, Copy)]
pub struct TeamView<'a> {
    team: TeamId,
    soldiers: &'a [Soldier],
    events: &'a [MatchEvent],
}

impl<'a> TeamView<'a> {
    pub fn team(&self) -> TeamId {
        self.team
    }

    /// A soldier of this team (`None` for enemies).
    pub fn get(&self, id: SoldierId) -> Option<&'a Soldier> {
        self.soldiers.get(id.index()).filter(|s| s.team == self.team)
    }

    /// Every soldier of this team, alive or not.
    pub fn members(&self) -> impl Iterator<Item = &'a Soldier> + 'a {
        let team = self.team;
        self.soldiers.iter().filter(move |s| s.team == team)
    }

    /// The previous tick's events that happened to soldier `id` of this
    /// team: damage taken (with the direction it came from, as the HUD's
    /// damage indicator shows the player) and near misses.
    pub fn events_of(&self, id: SoldierId) -> impl Iterator<Item = &'a MatchEvent> + 'a {
        let mine = self.get(id).is_some();
        self.events.iter().filter(move |e| {
            mine && match e {
                MatchEvent::Damaged { target, .. } => *target == id,
                MatchEvent::NearMiss { soldier, .. } => *soldier == id,
                _ => false,
            }
        })
    }
}

/// What happened to a soldier of the team.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllyEventKind {
    Hit,
    Killed,
}

/// A team mate hit or killed in the previous tick: who and where (the team
/// knows where its own soldiers are and who is hurt), never who shot or
/// from where.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AllyEvent {
    pub victim: SoldierId,
    /// The victim's chest.
    pub pos: glam::Vec3,
    pub kind: AllyEventKind,
}

impl<'a> TeamView<'a> {
    /// The previous tick's hits and deaths among this team's soldiers.
    pub fn ally_events(&self) -> impl Iterator<Item = AllyEvent> + 'a {
        let team = self.team;
        let soldiers = self.soldiers;
        self.events.iter().filter_map(move |e| match *e {
            MatchEvent::Damaged { target, killed, .. } => {
                let s = soldiers.get(target.index()).filter(|s| s.team == team)?;
                let kind = if killed { AllyEventKind::Killed } else { AllyEventKind::Hit };
                Some(AllyEvent { victim: target, pos: s.chest(), kind })
            }
            _ => None,
        })
    }
}

/// Ground truth for perception only.
#[derive(Clone, Copy)]
pub struct Sensors<'a> {
    soldiers: &'a [Soldier],
    history: &'a History,
    events: &'a [MatchEvent],
    bolts: &'a [BoltFlight],
}

impl<'a> Sensors<'a> {
    pub fn soldiers(&self) -> &'a [Soldier] {
        self.soldiers
    }

    /// Snapshots of the last half second, for perception lag.
    pub fn history(&self) -> &'a History {
        self.history
    }

    /// The previous tick's sounds.
    pub fn noises(&self) -> impl Iterator<Item = &'a MatchEvent> + 'a {
        self.events.iter().filter(|e| matches!(e, MatchEvent::Noise { .. }))
    }

    /// Every event of the previous tick.
    pub fn events(&self) -> &'a [MatchEvent] {
        self.events
    }

    pub fn bolts(&self) -> &'a [BoltFlight] {
        self.bolts
    }
}
