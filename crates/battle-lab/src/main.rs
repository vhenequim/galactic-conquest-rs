//! `battle-lab`: headless Conquest matches, aim duels, navigation soaks
//! and regression baselines. See `docs/design/s2-bots.md`.

use std::path::PathBuf;
use std::process::ExitCode;

use battle_ai::duel::{DuelConfig, DuelTarget, run_duel};
use battle_lab::{AgentKind, EraChoice, Lab, Posts, RunConfig, run_seeds, write_reports};
use battle_nav::soak::{SoakConfig, walk};
use battle_sim::setup::{Difficulty, HitboxMode, MatchConfig, MatchOverrides, TeamOverride};
use clap::{Args, Parser, Subcommand, ValueEnum};
use rayon::prelude::*;

#[derive(Parser)]
#[command(name = "battle-lab", version, about = "Headless Conquest matches with bots on both teams")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// Which map, era and post set.
#[derive(Args, Clone)]
struct MapArgs {
    /// Era: cw (the Clone Wars, tat2c_con), cw-s3 (the Clone Wars with the
    /// S3 classes) or gcw (the Galactic Civil War, tat2g_con) [default: cw,
    /// or the era made for --mission]
    #[arg(long, value_name = "ERA")]
    era: Option<String>,
    /// Mission to load from the install [default: the era's]
    #[arg(long, conflicts_with = "arena")]
    mission: Option<String>,
    /// The test arena instead (needs no game files): the GCW arena, or
    /// the Clone Wars one with --era cw
    #[arg(long)]
    arena: bool,
    /// Starting posts: each faction from its own (normal), from the
    /// other's (swapped), or both (every seed twice)
    #[arg(long, value_enum, default_value_t = PostsArg::Normal)]
    posts: PostsArg,
    /// The install's GameData/data/_lvl_pc folder [default: found from SWBF2_DIR or Steam]
    #[arg(long, value_name = "DIR")]
    lvl_dir: Option<PathBuf>,
}

impl MapArgs {
    fn choice(&self) -> anyhow::Result<EraChoice> {
        EraChoice::new(self.era.as_deref(), self.mission.as_deref(), self.arena)
    }

    fn load(&self) -> anyhow::Result<Lab> {
        self.choice()?.load(self.lvl_dir.clone())
    }

    fn posts(&self) -> Posts {
        match self.posts {
            PostsArg::Normal => Posts::Normal,
            PostsArg::Swapped => Posts::Swapped,
            PostsArg::Both => Posts::Both,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum PostsArg {
    Normal,
    Swapped,
    Both,
}

/// A duel pair: shooter, then target.
#[derive(Clone, Copy, Debug, ValueEnum)]
enum Pair {
    /// A clone (DC-15A) against a B1
    CloneB1,
    /// A clone against a B2
    CloneB2,
    /// A B1 (E-5) against a clone
    B1Clone,
    /// A B2 (wrist blaster) against a clone
    B2Clone,
    /// S3 (--era cw-s3): a clone sharpshooter (sniper rifle) against a B1
    SniperB1,
    /// S3: a clone heavy (rocket launcher) against a B2
    HeavyB2,
    /// S3: a clone engineer-medic (shotgun) against a B1
    MedicB1,
    /// S3: a B1 sniper against a clone
    B1sniperClone,
    /// S3: a B1 rocketeer against a clone
    B1heavyClone,
}

impl Pair {
    /// The shooter's and the target's classes.
    fn classes(self) -> (&'static str, &'static str) {
        const CLONE: &str = "rep_inf_ep3_rifleman";
        const B1: &str = "cis_inf_marine";
        const B2: &str = "cis_inf_rifleman";
        match self {
            Pair::CloneB1 => (CLONE, B1),
            Pair::CloneB2 => (CLONE, B2),
            Pair::B1Clone => (B1, CLONE),
            Pair::B2Clone => (B2, CLONE),
            Pair::SniperB1 => ("rep_inf_ep3_sniper", B1),
            Pair::HeavyB2 => ("rep_inf_ep3_rocketeer", B2),
            Pair::MedicB1 => ("rep_inf_ep3_engineer", B1),
            Pair::B1sniperClone => ("cis_inf_sniper", CLONE),
            Pair::B1heavyClone => ("cis_inf_rocketeer", CLONE),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Pair::CloneB1 => "clone->B1",
            Pair::CloneB2 => "clone->B2",
            Pair::B1Clone => "B1->clone",
            Pair::B2Clone => "B2->clone",
            Pair::SniperB1 => "sniper->B1",
            Pair::HeavyB2 => "heavy->B2",
            Pair::MedicB1 => "medic->B1",
            Pair::B1sniperClone => "B1 sniper->clone",
            Pair::B1heavyClone => "B1 heavy->clone",
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Hitboxes {
    Rig,
    Mannequin,
}

#[derive(Clone, Copy, ValueEnum)]
enum Agents {
    /// The real AI (battle-ai)
    Brains,
    /// Scripted: run at posts, shoot whatever is visible (ground truth)
    Rush,
    /// Scripted: walk between posts, never shoot
    Walkers,
    /// Stand still
    Idle,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Target {
    Still,
    Strafe,
    Run,
    /// The target is a bot too and fights back (gate C9; --era cw)
    Fight,
}

#[derive(Subcommand)]
enum Command {
    /// Play matches to their end (or the time cap) and report
    Run {
        #[command(flatten)]
        map: MapArgs,
        /// Seeds: "7" or a range "1..16" (end exclusive)
        #[arg(long, default_value = "1..2")]
        seeds: String,
        /// Soldiers per team, "30" or "rep=24,cis=30" (by side key or team
        /// number) [default: the era's, else the mission's]
        #[arg(long)]
        units: Option<TeamOverride<u16>>,
        /// Starting tickets per team, "150" or "rep=150,cis=100" [default: the mission's]
        #[arg(long)]
        tickets: Option<TeamOverride<u16>>,
        /// Bot difficulty, "normal" or "rep=hard,cis=easy"
        #[arg(long)]
        difficulty: Option<TeamOverride<Difficulty>>,
        /// The probe shooter plays the human's slot (the era's player
        /// side, soldier 0) for the whole match
        #[arg(long)]
        probe: bool,
        /// Simulated minutes before a match is stopped
        #[arg(long, default_value_t = 30.0)]
        minutes: f32,
        /// Simulation steps per second
        #[arg(long, default_value_t = 120)]
        tick_hz: u32,
        /// Worker threads inside each match (0: inline; same result for any value)
        #[arg(long, default_value_t = 0)]
        threads: usize,
        /// Matches run at once
        #[arg(long, default_value_t = 1)]
        jobs: usize,
        #[arg(long, value_enum, default_value_t = Hitboxes::Rig)]
        hitboxes: Hitboxes,
        /// Who drives the bots
        #[arg(long, value_enum, default_value_t = Agents::Brains)]
        agents: Agents,
        /// Write the reports as JSON (plus .csv and _tickets.csv beside it)
        #[arg(long, value_name = "FILE", default_value = "out/lab/run.json")]
        out: PathBuf,
    },
    /// Aim duels: one bot against a scripted target, many trials. With
    /// --era cw the shooter and target classes come from --pair, on the
    /// Clone Wars arena with the classes' real hitboxes
    Duel {
        /// cw: duels by --pair on the Clone Wars arena; none: the GCW duel
        /// (the arena's riflemen, mannequin hitboxes)
        #[arg(long, value_name = "ERA")]
        era: Option<String>,
        /// Shooter and target, one series each (comma-separated)
        #[arg(long, value_enum, value_delimiter = ',', default_value = "clone-b1")]
        pair: Vec<Pair>,
        #[arg(long, default_value = "normal")]
        difficulty: Difficulty,
        /// Metres, one series each (comma-separated)
        #[arg(long, value_delimiter = ',', default_value = "25")]
        range: Vec<f32>,
        /// still, strafe, run or fight, one series each (comma-separated)
        #[arg(long, value_enum, value_delimiter = ',', default_value = "still")]
        target: Vec<Target>,
        #[arg(long, default_value_t = 200)]
        trials: u32,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Series run at once
        #[arg(long, default_value_t = 1)]
        jobs: usize,
        /// With --era cw: the classes' rig hitboxes (from the install) or the mannequin
        #[arg(long, value_enum, default_value_t = Hitboxes::Rig)]
        hitboxes: Hitboxes,
        /// The install's GameData/data/_lvl_pc folder [default: found from SWBF2_DIR or Steam]
        #[arg(long, value_name = "DIR")]
        lvl_dir: Option<PathBuf>,
    },
    /// Navigation soak: walkers on random paths, no shooting
    Walk {
        #[command(flatten)]
        map: MapArgs,
        #[arg(long, default_value_t = 56)]
        walkers: usize,
        #[arg(long, default_value_t = 10.0)]
        minutes: f32,
        #[arg(long, default_value_t = 1)]
        seed: u64,
    },
    /// Compare a run's report with a baseline file (fails outside its bands)
    Compare {
        report: PathBuf,
        baseline: PathBuf,
        /// Rewrite the baseline from the report
        #[arg(long)]
        bless: bool,
        /// With --bless: how the report was made, kept in the file
        #[arg(long, default_value = "")]
        note: String,
    },
    /// Print one match's timeline (kills, captures, bots in cover or
    /// fighting) to find moments to watch with `battle --spectate --seed`
    Trace {
        #[command(flatten)]
        map: MapArgs,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Simulated minutes to trace
        #[arg(long, default_value_t = 3.0)]
        minutes: f32,
        /// Seconds between listings of the bots in cover or fighting
        #[arg(long, default_value_t = 5.0)]
        every: f32,
        /// Soldiers per team [default: the era's, else the mission's]
        #[arg(long)]
        units: Option<TeamOverride<u16>>,
        /// Starting tickets per team [default: the mission's]
        #[arg(long)]
        tickets: Option<TeamOverride<u16>>,
        #[arg(long)]
        difficulty: Option<TeamOverride<Difficulty>>,
    },
    /// Summarise run reports as Markdown tables (wins, match length, kills
    /// per minute, accuracy by range, headshots, time to kill, stopped shots)
    Summary {
        /// Run reports (`out/lab/run.json`), each summarised on its own
        reports: Vec<PathBuf>,
    },
    /// Fire bursts at a torso-sized target with each team's rifle and
    /// print the hit chance by shot number (standing, ADS, hip, strafing,
    /// counter-strafed)
    Gunplay {
        #[command(flatten)]
        map: MapArgs,
        /// Metres; one table per range
        #[arg(long, value_delimiter = ',', default_value = "20,40")]
        ranges: Vec<f32>,
        #[arg(long, default_value_t = 10)]
        shots: u32,
        #[arg(long, default_value_t = 2000)]
        bursts: u32,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Also write the tables to this file
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// The player-shaped probe: a scripted shooter on the era's player
    /// side that cannot die opens fire on an enemy squad (4 Rebels; 4 B1
    /// and a B2) from in front, beside and behind
    Probe {
        #[command(flatten)]
        map: MapArgs,
        /// Seeds: "7" or a range "1..16" (end exclusive)
        #[arg(long, default_value = "1..15")]
        seeds: String,
        #[arg(long, default_value = "normal")]
        difficulty: Difficulty,
        /// Probes run at once
        #[arg(long, default_value_t = 1)]
        jobs: usize,
        /// Where the shooter appears, metres from the victim
        #[arg(long, default_value = "20..40", conflicts_with = "open")]
        range: battle_lab::probe::ProbeRange,
        /// In the open about this many metres away: a clear line to every
        /// member of the squad
        #[arg(long, value_name = "METRES")]
        open: Option<f32>,
        /// Write the trials as JSON
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Scripted scenarios on the Clone Wars arena (S3: the human's fireteam
    /// orders, gate C28), many trials each
    Scenario {
        #[command(flatten)]
        map: MapArgs,
        /// The scenario's name
        name: String,
        #[arg(long, default_value_t = 100)]
        trials: u32,
        #[arg(long, default_value_t = 1)]
        seed: u64,
    },
    /// Draw the navigation data from above
    NavImage {
        #[command(flatten)]
        map: MapArgs,
        #[arg(long, default_value = "out/nav/nav.png")]
        out: PathBuf,
    },
}

/// One line naming the lab's map, era and classes.
fn describe(lab: &Lab) -> String {
    let era = lab.era.as_ref().map_or("no era".to_string(), |e| e.name.clone());
    let classes = lab
        .setup(&MatchOverrides::default(), false)
        .map(|s| s.class_names().join(", "))
        .unwrap_or_else(|e| format!("({e})"));
    format!("{} in {era}: classes {classes}", lab.scene.mission)
}

/// Half tickets as shown: "120", or "119.5" for an odd count.
fn halves(h: u32) -> String {
    if h.is_multiple_of(2) { format!("{}", h / 2) } else { format!("{}.5", h / 2) }
}

/// "7" or "1..16".
fn parse_seeds(s: &str) -> anyhow::Result<Vec<u64>> {
    match s.split_once("..") {
        Some((a, b)) => {
            let (a, b): (u64, u64) = (a.trim().parse()?, b.trim().parse()?);
            anyhow::ensure!(a < b, "empty seed range {s}");
            Ok((a..b).collect())
        }
        None => Ok(vec![s.trim().parse()?]),
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    match cli.command {
        Command::Run {
            map,
            seeds,
            units,
            tickets,
            difficulty,
            probe,
            minutes,
            tick_hz,
            threads,
            jobs,
            hitboxes,
            agents,
            out,
        } => {
            let seeds = parse_seeds(&seeds)?;
            let lab = map.load()?;
            for w in &lab.warnings {
                eprintln!("warning: {w}");
            }
            println!("{}", describe(&lab));
            if !map.arena {
                let rigs: Vec<&str> = lab.rigs.keys().map(String::as_str).collect();
                println!(
                    "rigs: {}",
                    if rigs.is_empty() { "none (mannequin hitboxes)".into() } else { rigs.join(", ") }
                );
            }
            let run = RunConfig {
                overrides: MatchOverrides {
                    units: units.unwrap_or_default(),
                    tickets: tickets.unwrap_or_default(),
                    difficulty: difficulty.unwrap_or_default(),
                    seed: None,
                    time_limit: None,
                    ..MatchOverrides::default()
                },
                minutes,
                config: MatchConfig {
                    tick_hz,
                    threads,
                    hitboxes: match hitboxes {
                        Hitboxes::Rig => HitboxMode::Rig,
                        Hitboxes::Mannequin => HitboxMode::Mannequin,
                    },
                    ..MatchConfig::default()
                },
                tuning: Default::default(),
                agents: match agents {
                    Agents::Brains => AgentKind::Brains,
                    Agents::Rush => AgentKind::Rush,
                    Agents::Walkers => AgentKind::Walkers,
                    Agents::Idle => AgentKind::Idle,
                },
                probe,
            };
            let pool = rayon::ThreadPoolBuilder::new().num_threads(jobs.max(1)).build()?;
            let reports = pool.install(|| run_seeds(&lab, &run, &seeds, map.posts()))?;
            for r in &reports {
                let m = &r.metrics;
                let acc = |t: usize| m.teams[t].accuracy().map_or("-".to_string(), |a| format!("{:.0}%", a * 100.0));
                let tickets = |t: usize| r.teams.get(t).map_or("-".to_string(), |t| halves(t.tickets_left_halves));
                println!(
                    "seed {:>4}{}: {} by {} after {:.0} s, tickets {}/{}, kills {}/{}, accuracy {}/{}, captures {}, \
                     stuck {}, warps {}, audit {}, step {:.3} ms (p99 {:.3}), {:.1}x real time, hash {:016x}",
                    r.seed,
                    if r.post_set() == "normal" { String::new() } else { format!(" ({})", r.post_set()) },
                    r.winner,
                    r.reason,
                    r.duration_s,
                    tickets(0),
                    tickets(1),
                    m.teams[0].kills,
                    m.teams[1].kills,
                    acc(0),
                    acc(1),
                    m.captures,
                    m.stuck.iter().sum::<u32>(),
                    m.warps,
                    m.omniscience_shots.len(),
                    m.step_ms_mean,
                    m.step_ms_p99,
                    r.speed,
                    r.state_hash
                );
                let p = &m.phase_ms_mean;
                println!(
                    "           ms per tick: think {:.3}, spawn {:.3}, movement {:.3}, separation {:.3}, pose {:.3}, \
                     weapons {:.3}, bolts {:.3}, rules {:.3}",
                    p.think, p.spawn, p.movement, p.separation, p.pose, p.weapons, p.bolts, p.rules
                );
                let b = &m.behaviour;
                if b.samples > 0 {
                    println!(
                        "           bots: take cover {:.0}%, objective {:.0}%, engage {:.0}%, suppress {:.0}%, with a \
                         target {:.0}%, side peeks with a target {:.0}%; wall shots {}, most path failures of one {}",
                        100.0 * b.share(b.take_cover),
                        100.0 * b.share(b.objective),
                        100.0 * b.share(b.engage),
                        100.0 * b.share(b.suppress),
                        100.0 * b.share(b.with_target),
                        100.0 * b.side_peeks_with_target as f32 / b.side_peeks.max(1) as f32,
                        m.wall_shots,
                        m.max_path_failures_one
                    );
                }
            }
            for path in write_reports(&out, &reports)? {
                println!("wrote {}", path.display());
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Trace { map, seed, minutes, every, units, tickets, difficulty } => {
            let lab = map.load()?;
            let run = RunConfig {
                overrides: MatchOverrides {
                    units: units.unwrap_or_default(),
                    tickets: tickets.unwrap_or_default(),
                    difficulty: difficulty.unwrap_or_default(),
                    swap_posts: map.posts() == Posts::Swapped,
                    ..Default::default()
                },
                minutes,
                ..Default::default()
            };
            for line in battle_lab::trace_match(&lab, &run, seed, every)? {
                println!("{line}");
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Duel { era, pair, difficulty, range, target, trials, seed, jobs, hitboxes, lvl_dir } => {
            let era = era
                .as_deref()
                .map(|k| {
                    battle_sim::Era::named(k).ok_or_else(|| anyhow::anyhow!("unknown era {k:?} (cw, cw-s3 or gcw)"))
                })
                .transpose()?
                .filter(|e| e.fits(&battle_scene::test_arena_cw()));
            // The Clone Wars duel: the classes as the mission plays them
            // (its unit numbers, the tuning's class blocks, the rigs).
            let classes = match &era {
                Some(e) => {
                    let lab = Lab::mission(&e.mission, lvl_dir, Some(e.clone()))?;
                    for w in &lab.warnings {
                        eprintln!("warning: {w}");
                    }
                    let mode = match hitboxes {
                        Hitboxes::Rig => HitboxMode::Rig,
                        Hitboxes::Mannequin => HitboxMode::Mannequin,
                    };
                    let names: Vec<&str> = pair.iter().flat_map(|p| [p.classes().0, p.classes().1]).collect();
                    let mut specs: Vec<battle_sim::classes::ClassSpec> = Vec::new();
                    for n in names {
                        if !specs.iter().any(|c| c.class == n) {
                            specs.push(lab.class_spec(n, &Default::default(), mode));
                        }
                    }
                    specs
                }
                None => Vec::new(),
            };
            let pairs: Vec<Option<Pair>> =
                if era.is_some() { pair.iter().copied().map(Some).collect() } else { vec![None] };
            let mut series = Vec::new();
            for p in &pairs {
                for &t in &target {
                    for &r in &range {
                        series.push((*p, t, r));
                    }
                }
            }
            let pool = rayon::ThreadPoolBuilder::new().num_threads(jobs.max(1)).build()?;
            let results: Vec<_> = pool.install(|| {
                series
                    .par_iter()
                    .map(|&(p, t, r)| {
                        let cfg = DuelConfig {
                            difficulty,
                            range: r,
                            target: match t {
                                Target::Still => DuelTarget::Still,
                                Target::Strafe => DuelTarget::Strafe,
                                Target::Run => DuelTarget::Run,
                                Target::Fight => DuelTarget::Fight,
                            },
                            trials,
                            seed,
                            era: p.and(era.clone()),
                            shooter_class: p.map(|p| p.classes().0.to_owned()),
                            target_class: p.map(|p| p.classes().1.to_owned()),
                            classes: classes.clone(),
                        };
                        run_duel(&cfg)
                    })
                    .collect()
            });
            let mut failed = false;
            for ((p, t, range), r) in series.iter().zip(&results) {
                if let Some(note) = &r.note {
                    eprintln!("{note}");
                    failed = true;
                    continue;
                }
                println!(
                    "{}{difficulty} at {range} m, {} target: {} trials, hit rate {:.1}% ({}/{}), head share {:.1}%, \
                     damage per shot {:.1}, kills {}, time to kill {:.2} s, reaction {:.2} s, first shot {:.2} s{}{}",
                    p.map_or(String::new(), |p| format!("{} ", p.name())),
                    format!("{t:?}").to_ascii_lowercase(),
                    r.trials,
                    r.accuracy() * 100.0,
                    r.hits,
                    r.shots,
                    100.0 * r.headshots as f32 / r.hits.max(1) as f32,
                    r.damage_per_shot(),
                    r.kills,
                    r.time_to_kill,
                    r.reaction,
                    r.first_shot,
                    if r.rig_hitboxes { ", rig hitboxes" } else { ", mannequin hitboxes" },
                    if matches!(t, Target::Fight) {
                        format!(
                            ", won {} lost {} drawn {} ({:.1}% won)",
                            r.kills,
                            r.losses,
                            r.trials - r.kills - r.losses,
                            100.0 * r.kills as f32 / r.trials.max(1) as f32
                        )
                    } else {
                        String::new()
                    },
                );
            }
            Ok(if failed { ExitCode::from(2) } else { ExitCode::SUCCESS })
        }
        Command::Walk { map, walkers, minutes, seed } => {
            let lab = map.load()?;
            let r = walk(&lab.scene, &lab.world, &lab.nav, &SoakConfig { walkers, minutes, tick_hz: 120, seed });
            if let Some(note) = &r.note {
                eprintln!("{note}");
                return Ok(ExitCode::from(2));
            }
            println!(
                "{} paths, {} arrived, stuck {:?}, {} warps, {} falls, path ratio {:.2}",
                r.paths, r.arrived, r.stuck, r.warps, r.falls, r.path_ratio
            );
            Ok(ExitCode::SUCCESS)
        }
        Command::Compare { report, baseline: path, bless, note } => {
            let reports = battle_lab::baseline::read_reports(&report)?;
            if bless {
                let b = battle_lab::baseline::bless(&reports, &note);
                battle_lab::baseline::write_baseline(&path, &b)?;
                println!("blessed {} from {} ({} numbers)", path.display(), report.display(), b.metrics.len());
                return Ok(ExitCode::SUCCESS);
            }
            let b = battle_lab::baseline::read_baseline(&path)?;
            let failures = battle_lab::baseline::compare(&reports, &b);
            let now = battle_lab::baseline::summarize(&reports);
            for (name, band) in &b.metrics {
                let v = now.get(name).map_or("missing".to_string(), |v| format!("{v:.3}"));
                let bad = failures.iter().any(|f| &f.name == name);
                println!(
                    "{} {name:<30} {v:>10}  band {:.3}..{:.3} (blessed {:.3})",
                    if bad { "FAIL" } else { "ok  " },
                    band.lo,
                    band.hi,
                    band.value
                );
            }
            if failures.is_empty() {
                println!("{} numbers within their bands", b.metrics.len());
                Ok(ExitCode::SUCCESS)
            } else {
                println!("{} of {} numbers outside their bands", failures.len(), b.metrics.len());
                Ok(ExitCode::FAILURE)
            }
        }
        Command::Summary { reports } => {
            for path in reports {
                let r = battle_lab::baseline::read_reports(&path)?;
                let title = path.display().to_string();
                println!("{}", battle_lab::report::summary_by_posts(&title, &r));
                println!("{}", battle_lab::report::reactions(&title, &r));
                // Per victim team (gate C22 reads the Republic's rows).
                for slot in 0..2u8 {
                    println!("{}", battle_lab::report::reactions_for(&title, &r, Some(slot)));
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Gunplay { map, ranges, shots, bursts, seed, out } => {
            let lab = map.load()?;
            let setup = lab.setup(&MatchOverrides::default(), false)?;
            let classes = lab.classes(&setup, &Default::default(), HitboxMode::Mannequin);
            let text = battle_lab::report::gunplay(&classes, &ranges, shots, bursts, seed);
            print!("{text}");
            if let Some(out) = out {
                if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(&out, &text)?;
                println!("wrote {}", out.display());
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Probe { map, seeds, difficulty, jobs, range, open, out } => {
            use battle_lab::probe::{ProbeRange, Side, probe_summary, run_probe, squad_size};
            let seeds = parse_seeds(&seeds)?;
            let lab = map.load()?;
            println!("{}", describe(&lab));
            let range = open.map_or(range, ProbeRange::Open);
            let mut cases: Vec<(bool, u64, Side)> = Vec::new();
            for &swap in map.posts().swaps() {
                for &side in &Side::ALL {
                    cases.extend(seeds.iter().map(|&x| (swap, x, side)));
                }
            }
            let pool = rayon::ThreadPoolBuilder::new().num_threads(jobs.max(1)).build()?;
            let trials: Vec<_> = pool.install(|| {
                cases
                    .par_iter()
                    .map(|&(swap, seed, side)| run_probe(&lab, difficulty, seed, side, range, swap))
                    .collect()
            });
            let trials: Vec<_> =
                trials.into_iter().collect::<anyhow::Result<Vec<_>>>()?.into_iter().flatten().collect();
            let title = format!("probe, {difficulty}, {}, squad of {}", range.label(), squad_size(&lab));
            print!("{}", probe_summary(&title, &trials));
            if map.posts() == Posts::Both {
                for swap in [false, true] {
                    let set: Vec<_> = trials.iter().filter(|t| t.posts == Posts::label(swap)).cloned().collect();
                    print!("{}", probe_summary(&format!("{title}, {} posts", Posts::label(swap)), &set));
                }
            }
            if let Some(out) = out {
                if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(&out, serde_json::to_string_pretty(&trials)?)?;
                println!("wrote {}", out.display());
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Scenario { map, name, trials, seed } => {
            let lab = map.load()?;
            println!("{}", describe(&lab));
            print!("{}", battle_lab::scenario::run(&lab, &name, trials, seed)?);
            Ok(ExitCode::SUCCESS)
        }
        Command::NavImage { map, out } => {
            let lab = map.load()?;
            battle_nav::debug::nav_image(&lab.scene, &lab.nav, &out)?;
            println!("wrote {}", out.display());
            Ok(ExitCode::SUCCESS)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_is_consistent() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }

    /// --era, --mission, --arena and --posts: the Clone Wars by default,
    /// the mission wins, the arena stays GCW unless the Clone Wars are named.
    #[test]
    fn the_era_flags() {
        let map = |args: &[&str]| {
            let mut all = vec!["battle-lab", "run"];
            all.extend(args);
            match Cli::parse_from(all).command {
                Command::Run { map, .. } => map,
                _ => unreachable!(),
            }
        };
        let pick = |args: &[&str]| map(args).choice().unwrap();
        let c = pick(&[]);
        assert_eq!(c.mission.as_deref(), Some("tat2c_con"));
        assert_eq!(c.era.map(|e| e.player_side), Some("rep".into()));
        let c = pick(&["--era", "gcw"]);
        assert_eq!((c.mission.as_deref(), c.era.map(|e| e.player_side)), (Some("tat2g_con"), Some("imp".into())));
        // The GCW invariance gate is run as --mission tat2g_con.
        let c = pick(&["--mission", "tat2g_con"]);
        assert_eq!(c.era.map(|e| e.name), Some("Galactic Civil War".into()));
        let c = pick(&["--mission", "tat2c_con"]);
        assert_eq!(c.era.map(|e| e.name), Some("Clone Wars".into()));
        assert_eq!(pick(&["--mission", "kas2c_con"]).era, None, "decided by the scene");
        assert_eq!(pick(&["--arena"]).era, None);
        assert_eq!(pick(&["--arena", "--era", "gcw"]).era, None);
        assert_eq!(pick(&["--arena", "--era", "cw"]).era.map(|e| e.mission), Some("tat2c_con".into()));
        assert!(map(&["--era", "ww2"]).choice().is_err());
        assert_eq!(map(&[]).posts(), Posts::Normal);
        assert_eq!(map(&["--posts", "both"]).posts().swaps(), [false, true]);
        assert_eq!(map(&["--posts", "swapped"]).posts().swaps(), [true]);
        assert_eq!(halves(241), "120.5");
        assert_eq!(halves(300), "150");
    }

    #[test]
    fn seeds_parse() {
        assert_eq!(parse_seeds("7").unwrap(), vec![7]);
        assert_eq!(parse_seeds("1..4").unwrap(), vec![1, 2, 3]);
        assert!(parse_seeds("4..4").is_err());
    }
}
