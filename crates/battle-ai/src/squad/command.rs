//! The human's orders to its fireteam (`docs/design/s3-classes.md` 1.8):
//! Follow (slots around the human, fighting from there), Hold (cover spots
//! within 6 m of the point), Attack and Defend (the post), Regroup,
//! Suppress, Flank and Revive me, turned into `Behaviour::Ordered` and
//! member orders. Runs last, so a human order wins over the squad's own
//! routines (self-defence still runs in each bot). Owned by the
//! **squads-orders** module; the skeleton changes nothing.

use super::{MemberOrder, Squad, SquadInputs};

/// After the squad's own update and the revive routine: the human's order
/// takes over. Skeleton: nothing.
pub fn adjust(_squad: &mut Squad, _inp: &SquadInputs<'_>, _orders: &mut [MemberOrder]) {}
