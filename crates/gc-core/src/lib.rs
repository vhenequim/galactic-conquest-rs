//! Galactic Conquest rules engine.
//!
//! [`rules`] holds the static data (map, values, costs, starting setups).
//! The engine never reads game files itself; `gc-data` loads [`rules::Rules`]
//! from the player's install.

pub mod rules;

pub use rules::{Rules, Team};
