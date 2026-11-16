//! Serial team passes of S3 (`docs/design/s3-classes.md` 3.9 and 9): each
//! tick `Brains::think` runs every module's `before` pass (after squads
//! and commanders, before the bots) and its `after` pass (with the claims
//! and callouts), in id order, so the result never depends on threads.
//! One owner per file: [`support`] (t3-support), [`arms`] (arms),
//! [`orders`] (squads-orders).

pub mod arms;
pub mod orders;
pub mod support;
