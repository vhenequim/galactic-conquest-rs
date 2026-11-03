//! `battle`: the first-person shooter on Mos Eisley (read from the
//! install), or in a test arena. See the "Battle" section of the README.

use std::path::PathBuf;

use battle_sim::setup::{Difficulty, MatchOverrides, TeamOverride};
use bevy::app::AppExit;
use clap::Parser;

#[derive(Parser)]
#[command(name = "battle", version, about = "First-person shooter: Mos Eisley from your install, or a test arena")]
struct Cli {
    /// Mission to play, read from the install
    #[arg(long, default_value = "tat2g_con", conflicts_with = "arena")]
    mission: String,
    /// The test arena instead of a map (needs no game files)
    #[arg(long)]
    arena: bool,
    /// The install's GameData/data/_lvl_pc folder [default: found from SWBF2_DIR or Steam]
    #[arg(long, value_name = "DIR")]
    lvl_dir: Option<PathBuf>,
    /// Tuning file (RON), reloaded when it changes
    #[arg(long, value_name = "FILE")]
    tuning: Option<PathBuf>,
    /// Scripted input: timed actions, one per line (see the README)
    #[arg(long, value_name = "FILE")]
    script: Option<PathBuf>,
    /// Verification mode: render, save a PNG screenshot to FILE and exit
    #[arg(long, value_name = "FILE", conflicts_with = "script")]
    screenshot: Option<PathBuf>,
    /// Frames to simulate before the screenshot
    #[arg(long, default_value_t = 30, requires = "screenshot")]
    frames: u32,
    /// Frames rendered with the simulation paused before a scripted run
    #[arg(long, default_value_t = 120)]
    warmup: u32,
    /// Show the debug overlay from the start (F3 toggles it)
    #[arg(long)]
    debug: bool,
    /// No sound
    #[arg(long)]
    mute: bool,
    /// Simulation steps per second
    #[arg(long, default_value_t = 120.0)]
    tick_hz: f64,
    /// Benchmark: run SECONDS in real time without v-sync, turning on the
    /// spot, print the frame rates and exit
    #[arg(long, value_name = "SECONDS", conflicts_with_all = ["script", "screenshot"])]
    bench: Option<f32>,
    /// Window width in pixels
    #[arg(long, default_value_t = 1600)]
    width: u32,
    /// Window height in pixels
    #[arg(long, default_value_t = 900)]
    height: u32,
    /// Conquest (S2, not played yet): soldiers per team, "28" or "imp=20,all=28"
    #[arg(long, value_name = "N|SIDE=N,..")]
    units: Option<TeamOverride<u16>>,
    /// Conquest (S2, not played yet): starting tickets per team, "150" or "imp=150,all=100"
    #[arg(long, value_name = "N|SIDE=N,..")]
    tickets: Option<TeamOverride<u16>>,
    /// Conquest (S2, not played yet): bot difficulty (easy, normal, hard, elite), or "imp=hard,all=normal"
    #[arg(long, value_name = "LEVEL|SIDE=LEVEL,..")]
    difficulty: Option<TeamOverride<Difficulty>>,
    /// Conquest (S2, not played yet): match seed
    #[arg(long)]
    seed: Option<u64>,
}

fn main() -> AppExit {
    let cli = Cli::parse();
    let script = match &cli.script {
        Some(path) => match battle::script::Script::load(path) {
            Ok(s) => Some(s),
            Err(e) => {
                eprintln!("error: {e}");
                return AppExit::error();
            }
        },
        None => None,
    };
    battle::run(battle::Options {
        tuning_path: cli.tuning.unwrap_or_else(battle::tuning::default_path),
        script,
        screenshot: cli.screenshot,
        frames: cli.frames,
        warmup: cli.warmup,
        width: cli.width.max(320),
        height: cli.height.max(240),
        muted: cli.mute,
        debug_overlay: cli.debug,
        tick_hz: cli.tick_hz,
        mission: (!cli.arena).then_some(cli.mission),
        lvl_dir: cli.lvl_dir,
        bench: cli.bench,
        conquest: MatchOverrides {
            units: cli.units.unwrap_or_default(),
            tickets: cli.tickets.unwrap_or_default(),
            difficulty: cli.difficulty.unwrap_or_default(),
            seed: cli.seed,
            ..Default::default()
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_is_consistent() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }
}
