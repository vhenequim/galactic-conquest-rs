//! `battle-lab`: headless Conquest matches, aim duels, navigation soaks
//! and regression baselines. See `docs/design/s2-bots.md`.

use std::path::PathBuf;
use std::process::ExitCode;

use battle_ai::duel::{DuelConfig, DuelTarget, run_duel};
use battle_lab::{Lab, RunConfig, run_match};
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
        /// Write the reports as JSON
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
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
        Command::Run { map, seeds, units, tickets, difficulty, minutes, tick_hz, threads, jobs, hitboxes, out } => {
            let seeds = parse_seeds(&seeds)?;
            let lab = map.load()?;
            let run = RunConfig {
                overrides: MatchOverrides {
                    units: units.unwrap_or_default(),
                    tickets: tickets.unwrap_or_default(),
                    difficulty: difficulty.unwrap_or_default(),
                    seed: None,
                    time_limit: None,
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
            };
            let pool = rayon::ThreadPoolBuilder::new().num_threads(jobs.max(1)).build()?;
            let reports: Vec<_> = pool.install(|| seeds.par_iter().map(|&s| run_match(&lab, &run, s)).collect());
            let reports = reports.into_iter().collect::<anyhow::Result<Vec<_>>>()?;
            for r in &reports {
                println!(
                    "seed {:>4}: {} by {} after {:.0} s ({} ticks, {:.1}x real time), hash {:016x}",
                    r.seed, r.winner, r.reason, r.duration_s, r.ticks, r.speed, r.state_hash
                );
            }
            if let Some(path) = out {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(&path, serde_json::to_string_pretty(&reports)?)?;
                println!("wrote {}", path.display());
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
        Command::Compare { report, baseline, bless } => {
            eprintln!(
                "baseline comparison is not built yet ({} against {}{})",
                report.display(),
                baseline.display(),
                if bless { ", bless" } else { "" }
            );
            Ok(ExitCode::from(2))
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
