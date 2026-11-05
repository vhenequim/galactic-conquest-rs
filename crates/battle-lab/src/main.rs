//! `battle-lab`: headless Conquest matches, aim duels, navigation soaks
//! and regression baselines. See `docs/design/s2-bots.md`.

use std::path::PathBuf;
use std::process::ExitCode;

use battle_ai::duel::{DuelConfig, DuelTarget, run_duel};
use battle_lab::{AgentKind, Lab, RunConfig, run_match, write_reports};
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

/// Which map.
#[derive(Args, Clone)]
struct MapArgs {
    /// Mission to load from the install
    #[arg(long, default_value = "tat2g_con", conflicts_with = "arena")]
    mission: String,
    /// The test arena instead (needs no game files)
    #[arg(long)]
    arena: bool,
    /// The install's GameData/data/_lvl_pc folder [default: found from SWBF2_DIR or Steam]
    #[arg(long, value_name = "DIR")]
    lvl_dir: Option<PathBuf>,
}

impl MapArgs {
    fn load(&self) -> anyhow::Result<Lab> {
        if self.arena { Ok(Lab::arena()) } else { Lab::mission(&self.mission, self.lvl_dir.clone()) }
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

#[derive(Clone, Copy, ValueEnum)]
enum Target {
    Still,
    Strafe,
    Run,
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
        /// Soldiers per team, "28" or "imp=20,all=28" [default: the mission's]
        #[arg(long)]
        units: Option<TeamOverride<u16>>,
        /// Starting tickets per team, "150" or "imp=150,all=100" [default: the mission's]
        #[arg(long)]
        tickets: Option<TeamOverride<u16>>,
        /// Bot difficulty, "normal" or "imp=hard,all=easy"
        #[arg(long)]
        difficulty: Option<TeamOverride<Difficulty>>,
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
    /// Aim duels: one bot against a scripted target, many trials
    Duel {
        #[arg(long, default_value = "normal")]
        difficulty: Difficulty,
        /// Metres
        #[arg(long, default_value_t = 25.0)]
        range: f32,
        #[arg(long, value_enum, default_value_t = Target::Still)]
        target: Target,
        #[arg(long, default_value_t = 200)]
        trials: u32,
        #[arg(long, default_value_t = 1)]
        seed: u64,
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
        /// Soldiers per team [default: the mission's]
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
    /// The player-shaped probe: a scripted shooter that cannot die opens
    /// fire on a squad of four from in front, beside and behind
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
        /// Write the trials as JSON
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Draw the navigation data from above
    NavImage {
        #[command(flatten)]
        map: MapArgs,
        #[arg(long, default_value = "out/nav/nav.png")]
        out: PathBuf,
    },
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
            };
            let pool = rayon::ThreadPoolBuilder::new().num_threads(jobs.max(1)).build()?;
            let reports: Vec<_> = pool.install(|| seeds.par_iter().map(|&s| run_match(&lab, &run, s)).collect());
            let reports = reports.into_iter().collect::<anyhow::Result<Vec<_>>>()?;
            for r in &reports {
                let m = &r.metrics;
                let acc = |t: usize| m.teams[t].accuracy().map_or("-".to_string(), |a| format!("{:.0}%", a * 100.0));
                println!(
                    "seed {:>4}: {} by {} after {:.0} s, tickets {}/{}, kills {}/{}, accuracy {}/{}, captures {}, \
                     stuck {}, warps {}, audit {}, step {:.3} ms (p99 {:.3}), {:.1}x real time, hash {:016x}",
                    r.seed,
                    r.winner,
                    r.reason,
                    r.duration_s,
                    m.teams[0].tickets_left,
                    m.teams[1].tickets_left,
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
        Command::Duel { difficulty, range, target, trials, seed } => {
            let target = match target {
                Target::Still => DuelTarget::Still,
                Target::Strafe => DuelTarget::Strafe,
                Target::Run => DuelTarget::Run,
            };
            let r = run_duel(&DuelConfig { difficulty, range, target, trials, seed });
            if let Some(note) = &r.note {
                eprintln!("{note}");
                return Ok(ExitCode::from(2));
            }
            println!(
                "{difficulty} at {range} m: {} trials, accuracy {:.1}%, time to kill {:.2} s, reaction {:.2} s",
                r.trials,
                r.accuracy() * 100.0,
                r.time_to_kill,
                r.reaction
            );
            Ok(ExitCode::SUCCESS)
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
                println!("{}", battle_lab::report::summary(&path.display().to_string(), &r));
                println!("{}", battle_lab::report::reactions(&path.display().to_string(), &r));
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Gunplay { map, ranges, shots, bursts, seed, out } => {
            let lab = map.load()?;
            let setup = battle_sim::MatchSetup::from_scene(&lab.scene, &MatchOverrides::default(), false)?;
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
        Command::Probe { map, seeds, difficulty, jobs, out } => {
            use battle_lab::probe::{Side, probe_summary, run_probe};
            let seeds = parse_seeds(&seeds)?;
            let lab = map.load()?;
            let cases: Vec<(u64, Side)> = Side::ALL.iter().flat_map(|&s| seeds.iter().map(move |&x| (x, s))).collect();
            let pool = rayon::ThreadPoolBuilder::new().num_threads(jobs.max(1)).build()?;
            let trials: Vec<_> = pool
                .install(|| cases.par_iter().map(|&(seed, side)| run_probe(&lab, difficulty, seed, side)).collect());
            let trials: Vec<_> =
                trials.into_iter().collect::<anyhow::Result<Vec<_>>>()?.into_iter().flatten().collect();
            print!("{}", probe_summary(&format!("probe, {difficulty}"), &trials));
            if let Some(out) = out {
                if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(&out, serde_json::to_string_pretty(&trials)?)?;
                println!("wrote {}", out.display());
            }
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

    #[test]
    fn seeds_parse() {
        assert_eq!(parse_seeds("7").unwrap(), vec![7]);
        assert_eq!(parse_seeds("1..4").unwrap(), vec![1, 2, 3]);
        assert!(parse_seeds("4..4").is_err());
    }
}
