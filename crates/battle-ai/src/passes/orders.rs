//! The human's fireteam (`docs/design/s3-classes.md` 1.8 and 3.9): reads
//! `TeamView::orders()`, keeps one [`SquadCommand`] per squad, overrides the
//! commander's order while a human order holds, picks spawn posts (the CIS
//! refill and drop rule of `clone-wars.md` 4.3), bots' classes at respawn,
//! and the status the HUD's fireteam panel shows. Owned by the
//! **squads-orders** module; the skeleton keeps today's behaviour.

use battle_sim::soldier::PlayerOrder;
use battle_sim::{MatchView, PostId, SoldierId};

use crate::Brains;
use crate::squad::SquadOrder;

/// The human's standing order to one squad.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SquadCommand {
    /// The order and when it was given (match seconds); `None`: none.
    pub order: Option<(PlayerOrder, f32)>,
    /// When it lapses (Attack 120 s, Regroup 10 s, Suppress 8 s).
    pub until: f32,
}

/// What the HUD's fireteam panel shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SquadStatus {
    pub order: Option<PlayerOrder>,
    /// Each bot of the fireteam and a state verb ("following", "holding",
    /// "reviving you", "down 12 s").
    pub members: Vec<(SoldierId, &'static str)>,
}

/// Before the bots think: new orders become squad commands. Skeleton:
/// nothing.
pub fn before(_brains: &mut Brains, _view: &MatchView<'_>, _now: f32) {}

/// After the bots thought. Skeleton: nothing.
pub fn after(_brains: &mut Brains, _view: &MatchView<'_>, _now: f32) {}

/// The commander's plan for squad `squad`, after the human's command.
/// Skeleton: the commander's.
pub fn override_order(_commands: &[SquadCommand], _squad: usize, order: SquadOrder) -> SquadOrder {
    order
}

/// A spawn post for waiting bot `soldier` (`Some(choice)` replaces the
/// default rule). Skeleton: the default rule.
pub fn spawn_post(_brains: &mut Brains, _view: &MatchView<'_>, _soldier: SoldierId) -> Option<Option<PostId>> {
    None
}

/// The class waiting bot `soldier` plays from its next spawn
/// (`Agents::class_choice`). Skeleton: keep its class.
pub fn class_choice(_brains: &mut Brains, _view: &MatchView<'_>, _soldier: SoldierId) -> Option<usize> {
    None
}

/// The human's fireteam for the HUD. Skeleton: none.
pub fn status(_brains: &Brains, _human: SoldierId) -> Option<SquadStatus> {
    None
}
