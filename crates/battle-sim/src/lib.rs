//! `battle-sim`: the battle simulation, with no renderer and no engine.
//! Everything that decides gameplay lives here, so the headless lab
//! (`battle-lab`) and the Bevy app (`battle`) step the same [`sim::Match`]
//! and a seed plays out the same in both. See `docs/design/s2-bots.md`.
//!
//! * From S1, unchanged: [`collide`] (the collision queries behind one
//!   trait), [`movement`] (the Source-style controller), [`weapon`] (fire
//!   timing, cone, recoil, ADS, reloads, [`weapon::Aim`]), [`ballistics`]
//!   (swept bolts, damage by zone), [`hitbox`], and the simulation's half
//!   of [`tuning`]. The app re-exports them under their old paths.
//! * The map: [`shapes`] turns scene colliders into parry shapes and
//!   [`world::SceneWorld`] answers collision queries from BVHs over them.
//! * A match: [`setup`] (teams, units, tickets, difficulty, the command
//!   line's overrides), [`classes`], [`soldier`] (one model for the human
//!   and the bots), [`sim::Match`] (the fixed step), [`conquest`] (posts,
//!   tickets, bleed, defeat timer), [`events`], [`history`].
//! * The bot seam: [`agents::Agents`] (implemented by `battle_ai::Brains`)
//!   and [`view`], which gives bots only what they may know.
//!   [`scripted`] has crude ground-truth bots for tests and benchmarks.
//!
//! Space: right-handed, +Y up, metres; scene headings face +Z; view yaw 0
//! looks along -Z (see [`movement`] and [`weapon::Aim`]).

pub mod agents;
pub mod ballistics;
pub mod classes;
pub mod collide;
pub mod conquest;
pub mod events;
pub mod gunplay;
pub mod history;
pub mod hitbox;
pub mod ids;
pub mod movement;
pub mod rng;
pub mod scripted;
pub mod setup;
pub mod shapes;
pub mod sim;
pub mod soldier;
pub mod tuning;
pub mod view;
pub mod weapon;
pub mod world;

pub use agents::{AgentNote, Agents, NoAgents};
pub use ids::{BoltId, PostId, SoldierId, TeamId, Tick};
pub use setup::{Difficulty, Era, MatchConfig, MatchOverrides, MatchSetup};
pub use sim::Match;
pub use soldier::{Soldier, SoldierInput};
pub use view::{MatchView, TeamView};
pub use world::SceneWorld;
