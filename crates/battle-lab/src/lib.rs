//! `battle-lab`: headless Conquest matches with every soldier a bot, as
//! fast as the machine runs them, deterministic for a seed. It measures
//! the AI (kills, accuracy by difficulty and range, reaction, captures,
//! stuck events, time to first contact, ticket curves) and guards against
//! regressions with baseline files. See `docs/design/s2-bots.md`,
//! "Headless simulator".
//!
//! [`Lab`] loads a map once (no rendering) with its collision world,
//! navigation data and, from the install, both teams' class rigs (for
//! skeleton hitboxes); [`run_match`] plays one match and returns a
//! [`MatchReport`]; [`baseline`] summarises reports and compares them with
//! a baseline file.

pub mod baseline;
pub mod metrics;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::Context;
use battle_ai::{AiSettings, Brains};
use battle_nav::{NavConfig, NavMesh};
use battle_scene::{BattleScene, LoadOptions};
use battle_sim::agents::{AgentNote, Agents, NoAgents};
use battle_sim::classes::{ClassRig, ClassSpec};
use battle_sim::events::EndReason;
use battle_sim::scripted::{Rush, Walkers};
use battle_sim::setup::HitboxMode;
use battle_sim::tuning::SimTuning;
use battle_sim::view::MatchView;
use battle_sim::{Match, MatchConfig, MatchOverrides, MatchSetup, PostId, SceneWorld, SoldierId, SoldierInput};
use serde::{Deserialize, Serialize};

use crate::metrics::Metrics;

/// A map loaded for headless matches.
pub struct Lab {
    pub scene: Arc<BattleScene>,
    pub world: Arc<SceneWorld>,
    pub nav: Arc<NavMesh>,
    /// The install's `_lvl_pc` folder (`None` for the test arena).
    pub lvl_dir: Option<PathBuf>,
    /// Class rigs by lowercase class name (empty for the test arena, or
    /// when a class did not load).
    pub rigs: BTreeMap<String, Arc<ClassRig>>,
    /// Problems met while loading rigs.
    pub warnings: Vec<String>,
}

impl Lab {
    /// The synthetic test arena (no game files).
    pub fn arena() -> Lab {
        Lab::from_scene(battle_scene::test_arena(), None)
    }

    /// A mission from the install (`SWBF2_DIR` or the default Steam folder
    /// when `lvl_dir` is `None`), without render data, with both teams'
    /// rifleman rigs.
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
        let mut lab = Lab::from_scene(scene, Some(dir.clone()));
        lab.load_rigs(&dir);
        Ok(lab)
    }

    fn from_scene(scene: BattleScene, lvl_dir: Option<PathBuf>) -> Lab {
        let world = SceneWorld::build(&scene);
        let cache = lvl_dir.as_ref().map(|_| PathBuf::from("out/nav"));
        let nav = NavMesh::load_or_build(&scene, &world, &NavConfig::default(), cache.as_deref());
        Lab {
            scene: Arc::new(scene),
            world: Arc::new(world),
            nav: Arc::new(nav),
            lvl_dir,
            rigs: BTreeMap::new(),
            warnings: Vec::new(),
        }
    }

    /// Loads the third-person rig and hitbox rig of both teams' classes.
    fn load_rigs(&mut self, lvl_dir: &Path) {
        let Ok(setup) = MatchSetup::from_scene(&self.scene, &MatchOverrides::default(), false) else { return };
        for t in &setup.teams {
            if self.rigs.contains_key(&t.class) {
                continue;
            }
            match soldier::load_soldier(lvl_dir, &t.class) {
                Ok(a) => {
                    self.rigs.insert(t.class.clone(), Arc::new(ClassRig { rig: a.rig, hitboxes: a.hitboxes }));
                }
                Err(e) => self.warnings.push(format!("rig of {}: {e}", t.class)),
            }
        }
    }

    /// The classes of a setup, with their rigs when hitboxes follow rigs.
    pub fn classes(&self, setup: &MatchSetup, tuning: &SimTuning, mode: HitboxMode) -> Vec<ClassSpec> {
        setup
            .teams
            .iter()
            .map(|t| {
                let rig = (mode == HitboxMode::Rig).then(|| self.rigs.get(&t.class).cloned()).flatten();
                ClassSpec::new(&t.class, tuning, self.scene.unit(&t.class), rig)
            })
            .collect()
    }
}

/// Who drives the bots.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentKind {
    /// `battle_ai::Brains` (the real AI).
    #[default]
    Brains,
    /// [`battle_sim::scripted::Rush`]: run at posts, shoot what is visible.
    Rush,
    /// [`battle_sim::scripted::Walkers`]: walk between posts, never shoot.
    Walkers,
    /// [`NoAgents`]: stand still.
    Idle,
}

/// What every match of a run shares.
#[derive(Debug, Clone, Default)]
pub struct RunConfig {
    pub overrides: MatchOverrides,
    /// Simulated minutes before a match is stopped without an outcome.
    pub minutes: f32,
    pub config: MatchConfig,
    pub tuning: SimTuning,
    pub agents: AgentKind,
}

/// One team's numbers at the end of a match.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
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
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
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
    pub agents: String,
    pub hitboxes: String,
    pub teams: Vec<TeamReport>,
    pub metrics: Metrics,
}

/// Times the agents' share of a tick.
struct Timed<'a> {
    inner: &'a mut dyn Agents,
    ms: f64,
}

impl Agents for Timed<'_> {
    fn think(&mut self, view: &MatchView<'_>, inputs: &mut [SoldierInput]) {
        let t = Instant::now();
        self.inner.think(view, inputs);
        self.ms += t.elapsed().as_secs_f64() * 1e3;
    }

    fn spawn_choice(&mut self, view: &MatchView<'_>, soldier: SoldierId) -> Option<PostId> {
        let t = Instant::now();
        let r = self.inner.spawn_choice(view, soldier);
        self.ms += t.elapsed().as_secs_f64() * 1e3;
        r
    }

    fn drain_notes(&mut self, out: &mut Vec<AgentNote>) {
        self.inner.drain_notes(out);
    }
}

/// Plays one match on `lab` to its outcome or the time cap.
pub fn run_match(lab: &Lab, run: &RunConfig, seed: u64) -> anyhow::Result<MatchReport> {
    let start = Instant::now();
    let overrides = MatchOverrides { seed: Some(seed), ..run.overrides.clone() };
    let setup = MatchSetup::from_scene(&lab.scene, &overrides, false)?;
    let classes = lab.classes(&setup, &run.tuning, run.config.hitboxes);
    let mut m = Match::new(
        lab.scene.clone(),
        lab.world.clone(),
        run.tuning.clone(),
        setup.clone(),
        run.config.clone(),
        classes,
    );
    let mut agents: Box<dyn Agents> = match run.agents {
        AgentKind::Brains => Box::new(Brains::new(&m.view(), lab.nav.clone(), AiSettings::from_setup(&setup))),
        AgentKind::Rush => Box::new(Rush::new(seed)),
        AgentKind::Walkers => Box::new(Walkers),
        AgentKind::Idle => Box::new(NoAgents),
    };
    let mut metrics = Metrics::new(&m);
    let cap = (run.minutes.max(0.0) * 60.0 / m.dt()).ceil() as u64;
    while m.outcome().is_none() && m.tick() < cap {
        let mut timed = Timed { inner: agents.as_mut(), ms: 0.0 };
        let t = Instant::now();
        m.step(&mut timed);
        let step_ms = t.elapsed().as_secs_f64() * 1e3;
        metrics.observe_cost(step_ms, timed.ms, m.phase_times());
        metrics.observe(&m);
    }
    metrics.finish();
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
        agents: format!("{:?}", run.agents).to_ascii_lowercase(),
        hitboxes: format!("{:?}", m.config().hitboxes).to_ascii_lowercase(),
        teams,
        metrics,
    })
}

/// Writes reports as JSON at `path`, plus `<stem>.csv` (one row per
/// match) and `<stem>_tickets.csv` (the ticket curves) beside it.
pub fn write_reports(path: &Path, reports: &[MatchReport]) -> anyhow::Result<Vec<PathBuf>> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(reports)?)?;
    let stem = path.with_extension("");
    let csv = PathBuf::from(format!("{}.csv", stem.display()));
    let tickets = PathBuf::from(format!("{}_tickets.csv", stem.display()));
    let opt = |v: Option<f32>| v.map_or(String::new(), |x| format!("{x:.4}"));
    let mut rows = String::from(
        "seed,winner,reason,duration_s,tickets_1,tickets_2,kills_1,kills_2,accuracy_1,accuracy_2,headshots_1,\
         headshots_2,captures,neutralizations,bleed_s_1,bleed_s_2,first_contact_s,first_damage_s,stuck,warps,\
         path_failures,omniscience_shots,omniscience_notes,overlap_s,spawn_deaths,step_ms_mean,step_ms_p99,\
         ai_ms_mean,speed,state_hash\n",
    );
    for r in reports {
        let m = &r.metrics;
        let [a, b] = &m.teams;
        let contact = [a.first_contact_s, b.first_contact_s].into_iter().flatten().reduce(f32::min);
        rows.push_str(&format!(
            "{},{},{},{:.1},{},{},{},{},{},{},{},{},{},{},{:.1},{:.1},{},{},{},{},{},{},{},{:.2},{},{:.4},{:.4},{:.4},{:.2},{:016x}\n",
            r.seed,
            r.winner,
            r.reason,
            r.duration_s,
            a.tickets_left,
            b.tickets_left,
            a.kills,
            b.kills,
            opt(a.accuracy()),
            opt(b.accuracy()),
            a.headshots,
            b.headshots,
            m.captures,
            m.neutralizations,
            a.bleed_s,
            b.bleed_s,
            opt(contact),
            opt(m.first_damage_s),
            m.stuck.iter().sum::<u32>(),
            m.warps,
            m.path_failures,
            m.omniscience_shots.len(),
            m.omniscience_notes,
            m.overlap_s,
            m.spawn_deaths,
            m.step_ms_mean,
            m.step_ms_p99,
            m.ai_ms_mean,
            r.speed,
            r.state_hash,
        ));
    }
    std::fs::write(&csv, rows)?;
    let mut t = String::from("seed,t,tickets_1,tickets_2\n");
    for r in reports {
        for (s, a, b) in &r.metrics.tickets {
            t.push_str(&format!("{},{s:.0},{a},{b}\n", r.seed));
        }
    }
    std::fs::write(&tickets, t)?;
    Ok(vec![path.to_path_buf(), csv, tickets])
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

    #[test]
    fn rushers_fill_the_metrics() {
        let lab = Lab::arena();
        let run = RunConfig {
            minutes: 4.0,
            agents: AgentKind::Rush,
            overrides: MatchOverrides { tickets: "40".parse().unwrap(), ..Default::default() },
            ..Default::default()
        };
        let r = run_match(&lab, &run, 3).unwrap();
        let m = &r.metrics;
        assert!(m.kills > 0 && m.shots > 0, "{} kills {} shots", m.kills, m.shots);
        let hits: u32 = m.teams.iter().map(|t| t.hits).sum();
        let band_hits: u32 = m.teams.iter().flat_map(|t| t.bands.iter()).map(|b| b.hits).sum();
        assert_eq!(hits, band_hits, "every hit has a band");
        assert!(m.teams.iter().any(|t| !t.time_to_kill.is_empty()));
        assert!(m.step_ms_mean > 0.0 && m.step_ms_p99 >= m.step_ms_mean * 0.5);
        assert_eq!(m.teamkills, 0);
        // Scripted bots read ground truth but only shoot what they can see.
        assert!(m.omniscience_shots.len() <= 2, "{:?}", m.omniscience_shots);
        let dir = std::env::temp_dir().join(format!("battle-lab-test-{}", std::process::id()));
        let files = write_reports(&dir.join("run.json"), &[r]).unwrap();
        assert_eq!(files.len(), 3);
        let csv = std::fs::read_to_string(&files[1]).unwrap();
        assert_eq!(csv.lines().count(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }
}
