//! A battle map's colliders as parry shapes. The conversion lives in
//! [`battle_sim::shapes`] and is re-exported here; the match's
//! [`battle_sim::SceneWorld`] is built from it (its parity tests against
//! the brute-force world replace the S1 avian tests).

pub use battle_sim::shapes::*;
