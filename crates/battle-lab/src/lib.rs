//! `battle-lab`: headless Conquest matches with every soldier a bot, as
//! fast as the machine runs them, deterministic for a seed. It measures
//! the AI (kills, accuracy by difficulty and range, reaction, captures,
//! stuck events, time to first contact, ticket curves) and guards against
//! regressions with baseline files. See `docs/design/s2-bots.md`,
//! "Headless simulator".
//!
//! [`Lab`] loads a map once (no rendering) with its collision world and
//! navigation data; [`run_match`] plays one match with `battle_ai::Brains`
//! on both teams and returns a [`MatchReport`].

pub mod metrics;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::Context;
use battle_ai::{AiSettings, Brains};
use battle_nav::{NavConfig, NavMesh};
use battle_scene::{BattleScene, LoadOptions};
use battle_sim::events::EndReason;
use battle_sim::tuning::SimTuning;
use battle_sim::{Match, MatchConfig, MatchOverrides, MatchSetup, SceneWorld};
use serde::Serialize;

use crate::metrics::Metrics;

/// A map loaded for headless matches.
pub struct Lab {
    pub scene: Arc<BattleScene>,
    pub world: Arc<SceneWorld>,
    pub nav: Arc<NavMesh>,
    /// The install's `_lvl_pc` folder (`None` for the test arena).
    pub lvl_dir: Option<PathBuf>,
}

impl Lab {
    /// The synthetic test arena (no game files).
    pub fn arena() -> Lab {
        Lab::from_scene(battle_scene::test_arena(), None)
    }

    /// A mission from the install (`SWBF2_DIR` or the default Steam folder
    /// when `lvl_dir` is `None`), without render data.
    pub fn mission(mission: &str, lvl_dir: Option<PathBuf>) -> anyhow::Result<Lab> {
        let dir = match lvl_dir {
            Some(d) => d,
            None => {
                let root = swbf_assets::install::find().context("no Battlefront II install found (set SWBF2_DIR)")?;
                swbf_assets::install::lvl_dir(&root)
            }
        };
        let options = LoadOptions { render: false, textures: false };
        let scene =
            battle_scene::load_battle_with(&dir, mission, &options).with_context(|| format!("loading {mission}"))?;
        Ok(Lab::from_scene(scene, Some(dir)))
    }

    fn from_scene(scene: BattleScene, lvl_dir: Option<PathBuf>) -> Lab {
        let world = SceneWorld::build(&scene);
        let cache = lvl_dir.as_ref().map(|_| PathBuf::from("out/nav"));
        let nav = NavMesh::load_or_build(&scene, &world, &NavConfig::default(), cache.as_deref());
        Lab { scene: Arc::new(scene), world: Arc::new(world), nav: Arc::new(nav), lvl_dir }
    }
}

/// What every match of a run shares.
#[derive(Debug, Clone, Default)]
pub struct RunConfig {
    pub overrides: MatchOverrides,
    /// Simulated minutes before a match is stopped without an outcome.
    pub minutes: f32,
    pub config: MatchConfig,
    pub tuning: SimTuning,
}

/// One team's numbers at the end of a match.
#[derive(Debug, Clone, Default, Serialize)]
pub struct TeamReport {
    pub team: u8,
    pub side: String,
    pub difficulty: String,
    pub tickets_left: u32,
    pub kills: u32,
    pub deaths: u32,
    pub shots: u32,
    pub hits: u32,
    pub captures: u32,
}

/// One match.
#[derive(Debug, Clone, Default, Serialize)]
pub struct MatchReport {
    pub mission: String,
    pub seed: u64,
    /// `team 1`, `team 2` or `draw`; `none` when stopped at the time cap.
    pub winner: String,
    /// `tickets`, `posts`, `time limit` or `time cap`.
    pub reason: String,
    pub duration_s: f32,
    pub ticks: u64,
    /// The final state hash (equal for equal runs on one machine).
    pub state_hash: u64,
    pub wall_s: f64,
    /// Simulated seconds per wall-clock second.
    pub speed: f64,
    pub teams: Vec<TeamReport>,
    pub metrics: Metrics,
}

/// Plays one match on `lab` to its outcome or the time cap.
pub fn run_match(lab: &Lab, run: &RunConfig, seed: u64) -> anyhow::Result<MatchReport> {
    let start = Instant::now();
    let overrides = MatchOverrides { seed: Some(seed), ..run.overrides.clone() };
    let setup = MatchSetup::from_scene(&lab.scene, &overrides, false)?;
    let settings = AiSettings::from_setup(&setup);
    let mut m = Match::new(
        lab.scene.clone(),
        lab.world.clone(),
        run.tuning.clone(),
        setup.clone(),
        run.config.clone(),
        Vec::new(),
    );
    let mut brains = Brains::new(&m.view(), lab.nav.clone(), settings);
    let mut metrics = Metrics::new(&m);
    let cap = (run.minutes.max(0.0) * 60.0 / m.dt()).ceil() as u64;
    while m.outcome().is_none() && m.tick() < cap {
        m.step(&mut brains);
        metrics.observe(&m);
    }
    let wall_s = start.elapsed().as_secs_f64();
    let (winner, reason) = match m.outcome() {
        Some(o) => (
            o.winner.map_or("draw".to_string(), |t| format!("team {}", t.0)),
            match o.reason {
                EndReason::Tickets => "tickets",
                EndReason::Posts => "posts",
                EndReason::TimeLimit => "time limit",
            }
            .to_string(),
        ),
        None => ("none".into(), "time cap".into()),
    };
    let teams = setup
        .teams
        .iter()
        .map(|t| {
            let mut r = TeamReport {
                team: t.team.0,
                side: t.side.clone(),
                difficulty: t.difficulty.to_string(),
                tickets_left: m.conquest().tickets_of(t.team),
                ..Default::default()
            };
            for s in m.soldiers().iter().filter(|s| s.team == t.team) {
                r.kills += s.score.kills;
                r.deaths += s.score.deaths;
                r.shots += s.score.shots;
                r.hits += s.score.hits;
                r.captures += s.score.captures;
            }
            r
        })
        .collect();
    Ok(MatchReport {
        mission: setup.mission,
        seed,
        winner,
        reason,
        duration_s: m.time(),
        ticks: m.tick(),
        state_hash: m.state_hash(),
        wall_s,
        speed: f64::from(m.time()) / wall_s.max(1e-9),
        teams,
        metrics,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_arena_match_runs_and_repeats() {
        let lab = Lab::arena();
        let run = RunConfig { minutes: 0.1, ..Default::default() };
        let a = run_match(&lab, &run, 1).unwrap();
        let b = run_match(&lab, &run, 1).unwrap();
        assert_eq!(a.ticks, 720);
        assert_eq!(a.state_hash, b.state_hash);
        assert_eq!(a.reason, "time cap");
        assert_eq!(a.metrics.spawns, 8);
    }
}
