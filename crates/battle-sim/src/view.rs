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

use crate::arms::{GrenadeFlight, Pickup};
use crate::classes::ClassSpec;
use crate::conquest::ConquestState;
use crate::events::MatchEvent;
use crate::history::History;
use crate::ids::{SoldierId, TeamId, Tick};
use crate::setup::MatchSetup;
use crate::sim::BoltFlight;
use crate::soldier::{Control, Life, Soldier};
use crate::support::Interaction;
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
    // S3.
    pub(crate) interactions: &'a [Interaction],
    pub(crate) grenades: &'a [GrenadeFlight],
    pub(crate) pickups: &'a [Pickup],
}

/// One line of the roster: what the scoreboard shows of a soldier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RosterEntry<'a> {
    pub id: SoldierId,
    pub team: TeamId,
    pub control: Control,
    pub name: &'a str,
    /// On the field: standing or downed (S3: a down is never public, so a
    /// downed soldier shows as alive here).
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

    /// Every soldier's id, team, control, name, whether they are on the
    /// field (alive or downed: a down is not public) and their class.
    pub fn roster(&self) -> impl Iterator<Item = RosterEntry<'a>> + 'a {
        self.soldiers.iter().map(|s| RosterEntry {
            id: s.id,
            team: s.team,
            control: s.control,
            name: &s.name,
            alive: s.on_field(),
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
        TeamView {
            team,
            soldiers: self.soldiers,
            events: self.events,
            interactions: self.interactions,
            pickups: self.pickups,
        }
    }

    /// True positions of everyone, recent history, sounds, bolts (rockets
    /// included) and grenades. Only `battle_ai::perception` may call this
    /// (see the module docs).
    pub fn sensors(&self) -> Sensors<'a> {
        Sensors {
            soldiers: self.soldiers,
            history: self.history,
            events: self.events,
            bolts: self.bolts,
            grenades: self.grenades,
        }
    }

    /// Seconds until `team`'s next spawn wave (S3; `None`: individual
    /// respawns). Public, as on the spawn screen.
    pub fn next_wave(&self, team: TeamId) -> Option<f32> {
        let at = self.setup.team(team).respawn.wave_at_or_after(self.tick, self.dt)?;
        Some(at.saturating_sub(self.tick) as f32 * self.dt)
    }
}

/// A team's own soldiers and the events they took part in.
#[derive(Clone, Copy)]
pub struct TeamView<'a> {
    team: TeamId,
    soldiers: &'a [Soldier],
    events: &'a [MatchEvent],
    interactions: &'a [Interaction],
    pickups: &'a [Pickup],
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

    /// The previous tick's hits that soldier `id` of this team dealt (S3:
    /// its own `Damaged`, with `downed`, tells a shooter it downed its
    /// target; nobody else learns it).
    pub fn shots_of(&self, id: SoldierId) -> impl Iterator<Item = &'a MatchEvent> + 'a {
        let mine = self.get(id).is_some();
        self.events.iter().filter(move |e| mine && matches!(e, MatchEvent::Damaged { shooter, .. } if *shooter == id))
    }

    /// This team's downed soldiers (T3): the team knows where its own lie.
    /// The bleed left is `Life::Downed::bleed_left` ticks.
    pub fn downed(&self) -> impl Iterator<Item = &'a Soldier> + 'a {
        let team = self.team;
        self.soldiers.iter().filter(move |s| s.team == team && matches!(s.life, Life::Downed { .. }))
    }

    /// Revives and repairs by this team's soldiers (S3).
    pub fn interactions(&self) -> impl Iterator<Item = &'a Interaction> + 'a {
        let (team, soldiers) = (self.team, self.soldiers);
        self.interactions.iter().filter(move |i| soldiers.get(i.actor.index()).is_some_and(|s| s.team == team))
    }

    /// This team's packs on the ground (S3: friends see their own).
    pub fn pickups(&self) -> impl Iterator<Item = &'a Pickup> + 'a {
        let team = self.team;
        self.pickups.iter().filter(move |p| p.team == team)
    }

    /// The previous tick's team-only S3 events among this team's soldiers:
    /// downs, revives, interactions, heals, medic calls, packs and the
    /// human's orders.
    pub fn team_events(&self) -> impl Iterator<Item = &'a MatchEvent> + 'a {
        let (team, soldiers) = (self.team, self.soldiers);
        let ours = move |id: &SoldierId| soldiers.get(id.index()).is_some_and(|s| s.team == team);
        self.events.iter().filter(move |e| match e {
            MatchEvent::Downed { victim, .. } => ours(victim),
            MatchEvent::Revived { soldier, .. } => ours(soldier),
            MatchEvent::Interaction { actor, .. } => ours(actor),
            MatchEvent::Healed { target, .. } => ours(target),
            MatchEvent::MedicCall { soldier, .. } => ours(soldier),
            MatchEvent::PickupDropped { owner, .. } => ours(owner),
            MatchEvent::PickedUp { soldier, .. } => ours(soldier),
            MatchEvent::Order { from, .. } => ours(from),
            _ => false,
        })
    }

    /// The previous tick's orders from this team's human (S3).
    pub fn orders(&self) -> impl Iterator<Item = (SoldierId, crate::soldier::PlayerOrder)> + 'a {
        self.team_events().filter_map(|e| match e {
            MatchEvent::Order { from, order } => Some((*from, *order)),
            _ => None,
        })
    }
}

/// What happened to a soldier of the team.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllyEventKind {
    Hit,
    Killed,
    /// Went down (T3): known to its own team.
    Downed,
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
            MatchEvent::Damaged { target, killed, downed, .. } => {
                let s = soldiers.get(target.index()).filter(|s| s.team == team)?;
                let kind = if killed {
                    AllyEventKind::Killed
                } else if downed {
                    AllyEventKind::Downed
                } else {
                    AllyEventKind::Hit
                };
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
    grenades: &'a [GrenadeFlight],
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

    /// Grenades in flight or rolling (S3): perception turns them into what
    /// a bot could see or hear.
    pub fn grenades(&self) -> &'a [GrenadeFlight] {
        self.grenades
    }
}
