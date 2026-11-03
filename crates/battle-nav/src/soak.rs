//! The navigation soak for `battle-lab walk`: soldiers driven by the real
//! controller and [`crate::Follower`] along random paths, counting
//! arrivals, stuck stages, warps and falls. The nav module writes it; the
//! skeleton reports that it has not run.

use battle_scene::BattleScene;
use battle_sim::SceneWorld;

use crate::NavMesh;

/// What a soak runs.
#[derive(Debug, Clone, PartialEq)]
pub struct SoakConfig {
    pub walkers: usize,
    /// Simulated minutes.
    pub minutes: f32,
    pub tick_hz: u32,
    pub seed: u64,
}

/// What a soak found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SoakReport {
    pub paths: usize,
    pub arrived: usize,
    /// Stuck events per stage (index 0 is stage 1).
    pub stuck: [usize; 4],
    pub warps: usize,
    pub falls: usize,
    /// Mean path length over straight-line distance.
    pub path_ratio: f32,
    /// Why nothing ran, when nothing did.
    pub note: Option<String>,
}

/// Runs the soak.
pub fn walk(_scene: &BattleScene, _world: &SceneWorld, _nav: &NavMesh, _cfg: &SoakConfig) -> SoakReport {
    SoakReport { note: Some("the navigation soak is not built yet".into()), ..Default::default() }
}
