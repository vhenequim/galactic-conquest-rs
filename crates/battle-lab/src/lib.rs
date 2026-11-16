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
pub mod probe;
pub mod react;
pub mod report;
pub mod scenario;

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
use battle_sim::setup::{HitboxFit, HitboxMode, SetupError};
use battle_sim::tuning::SimTuning;
use battle_sim::view::MatchView;
use battle_sim::{Era, Match, MatchConfig, MatchOverrides, MatchSetup, PostId, SceneWorld, SoldierId, SoldierInput};
use serde::{Deserialize, Serialize};

use crate::metrics::Metrics;

/// A map loaded for headless matches.
pub struct Lab {
    pub scene: Arc<BattleScene>,
    pub world: Arc<SceneWorld>,
    pub nav: Arc<NavMesh>,
    /// The install's `_lvl_pc` folder (`None` for the test arena).
    pub lvl_dir: Option<PathBuf>,
    /// The era the matches play ([`MatchSetup::from_era`]); `None`: the
    /// era-less path ([`MatchSetup::from_scene`], the GCW test arena).
    pub era: Option<Era>,
    /// Class rigs by lowercase class name (empty for the test arena, or
    /// when a class did not load).
    pub rigs: BTreeMap<String, Arc<ClassRig>>,
    /// Problems met while loading rigs.
    pub warnings: Vec<String>,
}

impl Lab {
    /// The synthetic test arena (no game files), with no era: the GCW
    /// arena exactly as before eras.
    pub fn arena() -> Lab {
        Lab::from_scene(battle_scene::test_arena(), None)
    }

    /// The Clone Wars test arena (`test_arena_cw`: clones against droids,
    /// no game files) in the Clone Wars era, with mannequin hitboxes (no
    /// rigs).
    pub fn arena_cw() -> Lab {
        Lab::arena_era(Era::clone_wars())
    }

    /// The Clone Wars test arena in `era` (`cw` or `cw-s3`; with mannequin
    /// hitboxes, no rigs).
    pub fn arena_era(era: Era) -> Lab {
        let mut lab = Lab::from_scene(battle_scene::test_arena_cw(), None);
        lab.era = Some(era).filter(|e| e.fits(&lab.scene));
        lab
    }

    /// A mission from the install (`SWBF2_DIR` or the default Steam folder
    /// when `lvl_dir` is `None`), without render data, in `era` when its
    /// sides are the mission's (else with no era: the GCW path). The scene
    /// is loaded with the era's extra classes (the B1) only when it has
    /// any, else exactly as before eras; then every class of the setup and
    /// of the era's rosters gets its rig (hitboxes fitted to each model
    /// when the era says so, else equal, as before eras).
    pub fn mission(mission: &str, lvl_dir: Option<PathBuf>, era: Option<Era>) -> anyhow::Result<Lab> {
        let dir = match lvl_dir {
            Some(d) => d,
            None => {
                let root = swbf_assets::install::find().context("no Battlefront II install found (set SWBF2_DIR)")?;
                swbf_assets::install::lvl_dir(&root)
            }
        };
        let options = LoadOptions { render: false, textures: false };
        let extra: Vec<&str> = era.as_ref().map(|e| e.extra_classes()).unwrap_or_default();
        let scene = if extra.is_empty() {
            battle_scene::load_battle_with(&dir, mission, &options)
        } else {
            battle_scene::load_battle_with_classes(&dir, mission, &options, &extra)
        }
        .with_context(|| format!("loading {mission}"))?;
        let mut lab = Lab::from_scene(scene, Some(dir.clone()));
        match era {
            Some(e) if e.fits(&lab.scene) => lab.era = Some(e),
            Some(e) => lab.warnings.push(format!(
                "era {} does not fit {mission} (sides {:?}): played with no era",
                e.name,
                e.sides.keys().collect::<Vec<_>>()
            )),
            None => {}
        }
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
            era: None,
            rigs: BTreeMap::new(),
            warnings: Vec::new(),
        }
    }

    /// The setup of a match on this lab: from the era when it has one
    /// ([`MatchSetup::from_era`]), else from the scene as before eras.
    pub fn setup(&self, overrides: &MatchOverrides, human: bool) -> Result<MatchSetup, SetupError> {
        match &self.era {
            Some(e) => MatchSetup::from_era(&self.scene, e, overrides, human),
            None => MatchSetup::from_scene(&self.scene, overrides, human),
        }
    }

    /// True when the era fits hitboxes to each class's own model.
    pub fn model_hitboxes(&self) -> bool {
        self.era.as_ref().is_some_and(|e| e.hitboxes == HitboxFit::Model)
    }

    /// Loads the third-person rig and hitbox rig of every class a match
    /// plays and, with an era, of every class of its rosters. With no era
    /// or the GCW era: the two teams' riflemen with equal hitboxes, as
    /// before eras.
    fn load_rigs(&mut self, lvl_dir: &Path) {
        let Ok(setup) = self.setup(&MatchOverrides::default(), false) else { return };
        let mut classes = setup.class_names();
        if let Some(era) = &self.era {
            classes.extend(era.sides.values().flat_map(|s| s.roster.iter().map(|r| r.0.to_ascii_lowercase())));
        }
        let model = self.model_hitboxes();
        let settings = soldier::LoadSettings { hitboxes: soldier::HitboxRule::Model };
        for class in classes {
            if self.rigs.contains_key(&class) {
                continue;
            }
            let asset = if model {
                soldier::load_soldier_with(lvl_dir, &class, &settings)
            } else {
                soldier::load_soldier(lvl_dir, &class)
            };
            match asset {
                Ok(a) => {
                    self.rigs.insert(class, Arc::new(ClassRig { rig: a.rig, hitboxes: a.hitboxes }));
                }
                Err(e) => self.warnings.push(format!("rig of {class}: {e}")),
            }
        }
    }

    /// The classes of a setup ([`MatchSetup::class_names`]: team 1's, then
    /// team 2's), with their rigs when hitboxes follow rigs.
    pub fn classes(&self, setup: &MatchSetup, tuning: &SimTuning, mode: HitboxMode) -> Vec<ClassSpec> {
        setup.class_names().iter().map(|class| self.class_spec(class, tuning, mode)).collect()
    }

    /// One class's spec: the scene's unit numbers, the tuning's class
    /// block and, when hitboxes follow rigs, its rig.
    pub fn class_spec(&self, class: &str, tuning: &SimTuning, mode: HitboxMode) -> ClassSpec {
        let class = class.to_ascii_lowercase();
        let rig = (mode == HitboxMode::Rig).then(|| self.rigs.get(&class).cloned()).flatten();
        ClassSpec::new(&class, tuning, self.scene.unit(&class), rig)
    }
}

/// Which post sets a run plays: each faction from its own starting posts
/// (`normal`), from the other's (`swapped`, [`MatchOverrides::swap_posts`]),
/// or both (every seed twice).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Posts {
    #[default]
    Normal,
    Swapped,
    Both,
}

impl Posts {
    /// The `swap_posts` values to run, in order.
    pub fn swaps(self) -> &'static [bool] {
        match self {
            Posts::Normal => &[false],
            Posts::Swapped => &[true],
            Posts::Both => &[false, true],
        }
    }

    /// A report's label for one post set.
    pub fn label(swap: bool) -> &'static str {
        if swap { "swapped" } else { "normal" }
    }
}

/// How a command line picks its era (`--era`, `--mission`, `--arena`),
/// as `battle` does (`crates/battle/src/era.rs`): `--era` names one;
/// `--mission` without `--era` takes the era made for that mission
/// (`tat2c_con` the Clone Wars, `tat2g_con` the GCW), else the era whose
/// sides it has (decided after loading), else none; with neither, the
/// default era (`cw`) and its mission. `--arena` without `--era` is the
/// GCW test arena with no era; `--arena --era cw` the Clone Wars arena.
#[derive(Debug, Clone, PartialEq)]
pub struct EraChoice {
    /// The mission to load (`None`: the test arena).
    pub mission: Option<String>,
    /// The era to load it in (`None`: decided by the scene's sides, or none).
    pub era: Option<Era>,
}

/// The era a command line plays when it names none.
pub const DEFAULT_ERA: &str = "cw";

impl EraChoice {
    pub fn new(era: Option<&str>, mission: Option<&str>, arena: bool) -> anyhow::Result<EraChoice> {
        let named = era
            .map(|k| Era::named(k).ok_or_else(|| anyhow::anyhow!("unknown era {k:?} (cw, cw-s3 or gcw)")))
            .transpose()?;
        Ok(match (named, mission, arena) {
            (Some(e), _, true) => {
                EraChoice { mission: None, era: Some(e).filter(|e| e.fits(&battle_scene::test_arena_cw())) }
            }
            (None, _, true) => EraChoice { mission: None, era: None },
            (Some(e), Some(m), false) => EraChoice { mission: Some(m.to_owned()), era: Some(e) },
            (None, Some(m), false) => EraChoice { mission: Some(m.to_owned()), era: Era::for_mission(m) },
            (Some(e), None, false) => EraChoice { mission: Some(e.mission.clone()), era: Some(e) },
            (None, None, false) => {
                let e = Era::named(DEFAULT_ERA).expect("the default era is built in");
                EraChoice { mission: Some(e.mission.clone()), era: Some(e) }
            }
        })
    }

    /// Loads the lab: the arena (the Clone Wars one with that era), or the
    /// mission in its era; a mission no era is made for takes the first
    /// built-in era whose sides it has.
    pub fn load(&self, lvl_dir: Option<PathBuf>) -> anyhow::Result<Lab> {
        let Some(mission) = &self.mission else {
            return Ok(match &self.era {
                Some(e) => Lab::arena_era(e.clone()),
                None => Lab::arena(),
            });
        };
        let lab = Lab::mission(mission, lvl_dir.clone(), self.era.clone())?;
        if self.era.is_none()
            && let Some(e) = [Era::clone_wars(), Era::galactic_civil_war()].into_iter().find(|e| e.fits(&lab.scene))
        {
            return Lab::mission(mission, lvl_dir, Some(e));
        }
        Ok(lab)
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
    /// The probe shooter ([`probe::MatchProbe`]) plays the human's slot on
    /// the era's player side (soldier 0) for the whole match (gate C2).
    pub probe: bool,
}

/// One team's numbers at the end of a match.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TeamReport {
    pub team: u8,
    pub side: String,
    pub difficulty: String,
    /// Soldiers on the field at once.
    pub units: u16,
    pub tickets_start: u32,
    /// Whole tickets, as shown (half tickets rounded up).
    pub tickets_left: u32,
    /// Half tickets left (a B1 death costs one; the Clone Wars).
    pub tickets_left_halves: u32,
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
    /// The era's name ("Clone Wars"); empty with no era.
    #[serde(default)]
    pub era: String,
    pub seed: u64,
    /// The post set: `normal`, or `swapped` (each faction from the other's
    /// starting posts).
    #[serde(default = "normal_posts")]
    pub posts: String,
    /// The probe shooter played the human's slot.
    #[serde(default)]
    pub probe: bool,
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

/// Seconds between samples of the bots' behaviour.
const BEHAVIOUR_SECONDS: f32 = 0.5;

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

fn normal_posts() -> String {
    Posts::label(false).to_owned()
}

impl MatchReport {
    /// The post set (`normal` when the report has none).
    pub fn post_set(&self) -> &str {
        if self.posts.is_empty() { "normal" } else { &self.posts }
    }
}

/// Plays every seed in each post set `posts` asks for (both: every seed
/// twice, normal first), in parallel on the current rayon pool; each
/// report is labelled with its post set ([`MatchReport::posts`]).
pub fn run_seeds(lab: &Lab, run: &RunConfig, seeds: &[u64], posts: Posts) -> anyhow::Result<Vec<MatchReport>> {
    use rayon::prelude::*;
    let cases: Vec<(bool, u64)> = posts.swaps().iter().flat_map(|&p| seeds.iter().map(move |&s| (p, s))).collect();
    cases
        .par_iter()
        .map(|&(swap, s)| {
            let run =
                RunConfig { overrides: MatchOverrides { swap_posts: swap, ..run.overrides.clone() }, ..run.clone() };
            run_match(lab, &run, s)
        })
        .collect()
}

/// Plays one match on `lab` to its outcome or the time cap, from the
/// post set `run.overrides.swap_posts` names.
pub fn run_match(lab: &Lab, run: &RunConfig, seed: u64) -> anyhow::Result<MatchReport> {
    let start = Instant::now();
    let overrides = MatchOverrides { seed: Some(seed), ..run.overrides.clone() };
    let setup = lab.setup(&overrides, run.probe)?;
    let classes = lab.classes(&setup, &run.tuning, run.config.hitboxes);
    let mut m = Match::new(
        lab.scene.clone(),
        lab.world.clone(),
        run.tuning.clone(),
        setup.clone(),
        run.config.clone(),
        classes,
    );
    let mut brains = (run.agents == AgentKind::Brains)
        .then(|| Brains::new(&m.view(), lab.nav.clone(), AiSettings::from_setup(&setup)));
    let mut scripted: Box<dyn Agents> = match run.agents {
        AgentKind::Rush => Box::new(Rush::new(seed)),
        AgentKind::Walkers => Box::new(Walkers),
        AgentKind::Brains | AgentKind::Idle => Box::new(NoAgents),
    };
    let mut metrics = Metrics::new(&m);
    let mut probe = if run.probe { m.human().map(|h| probe::MatchProbe::new(&m, h)) } else { None };
    let cap = (run.minutes.max(0.0) * 60.0 / m.dt()).ceil() as u64;
    let behaviour_every = ((BEHAVIOUR_SECONDS / m.dt()).round() as u64).max(1);
    while m.outcome().is_none() && m.tick() < cap {
        if let Some(p) = probe.as_mut() {
            p.drive(&mut m);
        }
        let agents: &mut dyn Agents = match brains.as_mut() {
            Some(b) => b,
            None => scripted.as_mut(),
        };
        let mut timed = Timed { inner: agents, ms: 0.0 };
        let t = Instant::now();
        m.step(&mut timed);
        let step_ms = t.elapsed().as_secs_f64() * 1e3;
        metrics.observe_cost(step_ms, timed.ms, m.phase_times());
        metrics.observe(&m);
        if let Some(b) = &brains {
            metrics.react.observe(&m, |id| b.brief(id), |id, e| b.knows(id, e, 1.0));
            if m.tick().is_multiple_of(behaviour_every) {
                metrics.observe_bots(&m, |id| b.debug(id));
            }
        }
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
                units: t.units,
                tickets_start: u32::from(t.tickets),
                tickets_left: m.conquest().tickets_of(t.team),
                tickets_left_halves: m.conquest().halves[t.team.slot()],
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
        era: setup.era.clone().unwrap_or_default(),
        seed,
        posts: Posts::label(setup.swap_posts).to_owned(),
        probe: probe.is_some(),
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

/// A readable timeline of one match with the real AI, for finding moments
/// to watch with `battle --spectate --seed N` (the same match): kills with
/// their positions, captures and neutralisations, and every `every`
/// seconds the bots holding cover or fighting, and at the end the share of
/// those samples with the bot at its cover spot. Stops after `run.minutes`.
pub fn trace_match(lab: &Lab, run: &RunConfig, seed: u64, every: f32) -> anyhow::Result<Vec<String>> {
    use battle_sim::events::MatchEvent;
    let overrides = MatchOverrides { seed: Some(seed), ..run.overrides.clone() };
    let setup = lab.setup(&overrides, false)?;
    let classes = lab.classes(&setup, &run.tuning, run.config.hitboxes);
    let mut m = Match::new(
        lab.scene.clone(),
        lab.world.clone(),
        run.tuning.clone(),
        setup.clone(),
        run.config.clone(),
        classes,
    );
    let mut brains = Brains::new(&m.view(), lab.nav.clone(), AiSettings::from_setup(&setup));
    let cap = (run.minutes.max(0.0) * 60.0 / m.dt()).ceil() as u64;
    let every = ((every.max(0.1) / m.dt()).round() as u64).max(1);
    let post_name =
        |m: &Match, p: PostId| m.scene().command_posts.get(p.index()).map_or("?".into(), |c| c.name.clone());
    let name = |m: &Match, id: SoldierId| m.soldier(id).map_or("?".into(), |s| s.name.clone());
    let at = |v: glam::Vec3| format!("({:.0}, {:.1}, {:.0})", v.x, v.y, v.z);
    let names = |m: &Match, ids: &[SoldierId]| ids.iter().map(|&i| name(m, i)).collect::<Vec<_>>().join(" ");
    let mut out = Vec::new();
    // Bots fighting (a target, or taking cover) and those of them at their cover spot.
    let (mut fight_samples, mut cover_samples) = (0u32, 0u32);
    while m.outcome().is_none() && m.tick() < cap {
        m.step(&mut brains);
        let t = m.time();
        for e in m.events() {
            match e {
                MatchEvent::Killed { victim, killer, zone, distance, .. } => {
                    let pos = m.soldier(*victim).map_or(glam::Vec3::ZERO, |s| s.mover.feet);
                    let killer = killer.map_or("world".into(), |k| name(&m, k));
                    let head = if *zone == Some(battle_sim::hitbox::Zone::Head) { " head" } else { "" };
                    out.push(format!(
                        "{t:7.2}  kill      {killer} -> {}{head}, {distance:.0} m, at {}",
                        name(&m, *victim),
                        at(pos)
                    ));
                }
                MatchEvent::PostCaptured { post, team, by } => out.push(format!(
                    "{t:7.2}  captured  {} by team {} ({})",
                    post_name(&m, *post),
                    team.0,
                    names(&m, by)
                )),
                MatchEvent::PostNeutralized { post, from, by } => out.push(format!(
                    "{t:7.2}  neutral   {} from team {} ({})",
                    post_name(&m, *post),
                    from.0,
                    names(&m, by)
                )),
                MatchEvent::MatchOver(o) => {
                    out.push(format!("{t:7.2}  over      winner {:?} by {:?}", o.winner.map(|w| w.0), o.reason))
                }
                _ => {}
            }
        }
        if m.tick().is_multiple_of(every) {
            for s in m.soldiers().iter().filter(|s| s.is_alive()) {
                let Some(d) = brains.debug(s.id) else { continue };
                let fighting = d.target.is_some();
                let cover = d.goal.contains("cover");
                if fighting || cover {
                    fight_samples += 1;
                    cover_samples += u32::from(d.cover.is_some_and(|c| c.distance(s.mover.feet) < 1.5));
                }
                if fighting || cover {
                    out.push(format!(
                        "{t:7.2}  bot       {} at {} goal {}, action {}{}",
                        s.name,
                        at(s.mover.feet),
                        d.goal,
                        d.action,
                        d.target.map_or(String::new(), |x| format!(", target {}", name(&m, x)))
                    ));
                }
            }
        }
    }
    out.push(format!(
        "{:7.2}  summary   {} bot samples fighting, {:.0}% of them at their cover spot",
        m.time(),
        fight_samples,
        100.0 * cover_samples as f32 / fight_samples.max(1) as f32
    ));
    Ok(out)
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
         ai_ms_mean,speed,state_hash,posts,halves_1,halves_2\n",
    );
    for r in reports {
        let m = &r.metrics;
        let [a, b] = &m.teams;
        let contact = [a.first_contact_s, b.first_contact_s].into_iter().flatten().reduce(f32::min);
        rows.push_str(&format!(
            "{},{},{},{:.1},{},{},{},{},{},{},{},{},{},{},{:.1},{:.1},{},{},{},{},{},{},{},{:.2},{},{:.4},{:.4},{:.4},{:.2},{:016x},{},{},{}\n",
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
            r.post_set(),
            r.teams.first().map_or(0, |t| t.tickets_left_halves),
            r.teams.get(1).map_or(0, |t| t.tickets_left_halves),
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
        // On this small arena the fight starts at the posts within the 6 s:
        // a bot fighting from its post may still stand on one of its four
        // spawn points (the simulation's own test checks the free-point rule).
        assert!(a.metrics.spawns >= 15, "soldiers spawn once bots walk off their spawn points: {}", a.metrics.spawns);
    }

    /// `--posts both` plays every seed twice and labels each report with
    /// its post set; the Clone Wars arena reports its era, half tickets and
    /// per-class numbers.
    #[test]
    fn both_post_sets_give_two_reports_per_seed() {
        let lab = Lab::arena_cw();
        assert_eq!(lab.era.as_ref().map(|e| e.name.as_str()), Some("Clone Wars"));
        let run = RunConfig { minutes: 0.1, ..Default::default() };
        let reports = run_seeds(&lab, &run, &[1, 2], Posts::Both).unwrap();
        let labels: Vec<(u64, &str)> = reports.iter().map(|r| (r.seed, r.post_set())).collect();
        assert_eq!(labels, [(1, "normal"), (2, "normal"), (1, "swapped"), (2, "swapped")]);
        assert_ne!(reports[0].state_hash, reports[2].state_hash, "the swapped posts play another match");
        let r = &reports[0];
        assert_eq!(r.era, "Clone Wars");
        assert_eq!((r.teams[0].side.as_str(), r.teams[1].side.as_str()), ("rep", "cis"));
        for t in &r.teams {
            assert!(t.tickets_left_halves <= 2 * t.tickets_start && t.tickets_start > 0);
            assert_eq!(t.tickets_left, t.tickets_left_halves.div_ceil(2), "shown: the halves rounded up");
        }
        let classes: Vec<&str> = r.metrics.classes.keys().map(String::as_str).collect();
        assert_eq!(classes, ["cis_inf_marine", "cis_inf_rifleman", "rep_inf_ep3_rifleman"]);
        assert_eq!(r.metrics.classes["cis_inf_rifleman"].team, 2);
        assert!(r.metrics.alive_s[0] > 0.0 && r.metrics.alive_s[1] > 0.0);
        // The GCW arena keeps no era and one class per team.
        let gcw = run_seeds(&Lab::arena(), &run, &[1], Posts::Normal).unwrap();
        assert_eq!((gcw.len(), gcw[0].era.as_str(), gcw[0].post_set()), (1, "", "normal"));
        assert_eq!(gcw[0].metrics.classes.len(), 2);
    }

    /// The probe shooter plays the human's slot for a whole match and the
    /// match still repeats.
    #[test]
    fn the_match_probe_plays_the_human_slot() {
        let lab = Lab::arena_cw();
        let run = RunConfig { minutes: 0.5, probe: true, ..Default::default() };
        let a = run_match(&lab, &run, 4).unwrap();
        let b = run_match(&lab, &run, 4).unwrap();
        assert!(a.probe);
        assert_eq!(a.state_hash, b.state_hash);
        assert!(a.metrics.classes["rep_inf_ep3_rifleman"].shots > 0, "the probe and the clones fire");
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
