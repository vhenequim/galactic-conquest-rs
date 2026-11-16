//! Bots and the human's fireteam orders (`docs/design/s3-classes.md` 1.8
//! and 3.9): the Hold goal, following the human, scores for ordered goals.
//! Owned by the **squads-orders** module; the skeleton's hooks do nothing.

use battle_sim::Soldier;

use super::{Body, Bot, Ctx, Goal};

/// One bot's order state (reset with each life).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OrderState {
    /// The order this bot last acknowledged (the "Copy that" callout).
    pub acknowledged: Option<f32>,
}

/// Options from the human's order for `decide`. Skeleton: none.
pub(super) fn options(_bot: &mut Bot, _ctx: &Ctx<'_, '_>, _me: &Soldier, _now: f32, _options: &mut Vec<(Goal, f32)>) {}

/// Runs `Goal::Hold`. Skeleton: nothing.
pub(super) fn run(_bot: &mut Bot, _ctx: &Ctx<'_, '_>, _me: &Soldier, _now: f32, _body: &mut Body) {}
