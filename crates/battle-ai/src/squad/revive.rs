//! The squad's cover-revive routine (`docs/design/s3-classes.md` 3.2):
//! when a member claims a squadmate's body and the body is in danger, the
//! member with the best line to the threat suppresses it and the others
//! take cover facing it (`GetToCover`'s pattern). Owned by the
//! **t3-support** module; the skeleton changes nothing.

use super::{MemberOrder, Squad, SquadInputs};

/// After the squad's own update: may set `Behaviour::CoverRevive` and its
/// member orders. Skeleton: nothing.
pub fn adjust(_squad: &mut Squad, _inp: &SquadInputs<'_>, _orders: &mut [MemberOrder]) {}
