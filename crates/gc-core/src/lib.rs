//! Galactic Conquest rules engine: a deterministic, headless replay of the
//! original `ifs_freeform_*` scripts (see `docs/gc-rules.md`).
//!
//! * [`rules`] holds the static data (map, values, costs, starting setups).
//!   The engine never reads game files itself; `gc-data` loads
//!   [`rules::Rules`] from the player's install.
//! * [`new_game`] sets up a [`GameState`] from a scenario or custom options.
//! * [`legal_actions`] lists what the acting team may do; [`apply`] does one
//!   [`Action`] and returns [`Event`]s.
//! * All randomness comes from the seeded [`Rng`] inside the state, so a
//!   game is reproducible from its seed and a saved state (serde) continues
//!   exactly.
//!
//! ```no_run
//! use gc_core::{Action, GameSetup, SetupMode, apply, legal_actions, new_game};
//! # fn rules() -> gc_core::Rules { unimplemented!() }
//! let rules = rules();
//! let setup = GameSetup { mode: SetupMode::Scenario("rep".into()), controllers: None, seed: 7 };
//! let (mut state, _events) = new_game(&rules, &setup).unwrap();
//! while !state.is_over() {
//!     let legal = legal_actions(&rules, &state);
//!     // Let the engine decide battles; otherwise take the first legal action.
//!     let action = if legal.contains(&Action::AutoResolve) { Action::AutoResolve } else { legal[0].clone() };
//!     let events = apply(&rules, &mut state, action).unwrap();
//!     println!("{events:?}");
//! }
//! ```

pub mod ai;
pub mod autoresolve;
pub mod battle;
pub mod engine;
pub mod event;
pub mod luapat;
pub mod rng;
pub mod rules;
pub mod setup;
pub mod state;
pub mod victory;

pub use engine::{Action, ActionError, apply, fleet_cost, legal_actions, validate};
pub use event::Event;
pub use rng::Rng;
pub use rules::{Rules, Team};
pub use setup::{CustomSetup, CustomVictory, GameSetup, SetupError, SetupMode, new_game};
pub use state::{AiPlan, BattleKind, Controller, FleetSlot, GameState, MoveRecord, Owner, Phase, Victory, VictoryKind};
pub use victory::check_victory;
