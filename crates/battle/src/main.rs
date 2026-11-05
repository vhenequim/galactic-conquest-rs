//! `battle`: the first-person shooter, a Conquest match on Mos Eisley
//! (read from the install) with bots on both teams, or in a test arena.
//! See the "Battle" section of the README.

use std::path::PathBuf;

use battle_sim::setup::{Difficulty, MatchOverrides, TeamOverride};
use bevy::app::AppExit;
use clap::Parser;

#[derive(Parser)]
#[command(
    name = "battle",
    version,
    about = "First-person shooter: a Conquest match on Mos Eisley from your install, or in a test arena"
)]
struct Cli {
    /// Era: cw (the Clone Wars: you are a clone against B1 and B2 droids)
    /// or gcw (the Galactic Civil War: a stormtrooper against the Rebels);
    /// read from crates/battle/assets/eras [default: cw, or the mission's era]
    #[arg(long, value_name = "cw|gcw")]
    era: Option<String>,
    /// Mission to play, read from the install [default: the era's: tat2c_con, or tat2g_con with --era gcw]
    #[arg(long, conflicts_with = "arena")]
    mission: Option<String>,
    /// The test arena instead of a map (needs no game files); the GCW
    /// arena, or the Clone Wars one with --era cw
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
    /// Soldiers per team (the human counts), "30" or "rep=24,cis=30" [default: the era's, else the mission's]
    #[arg(long, value_name = "N|SIDE=N,..")]
    units: Option<TeamOverride<u16>>,
    /// Starting tickets per team, "150" or "rep=150,cis=100" [default: the mission's]
    #[arg(long, value_name = "N|SIDE=N,..")]
    tickets: Option<TeamOverride<u16>>,
    /// Bot difficulty (easy, normal, hard, elite), or "rep=hard,cis=normal"
    #[arg(long, value_name = "LEVEL|SIDE=LEVEL,..")]
    difficulty: Option<TeamOverride<Difficulty>>,
    /// Every soldier of a side plays this class, "rep=cis_inf_marine"
    /// (tests and screenshots: you as a B1, to check its animations)
    #[arg(long, value_name = "SIDE=CLASS,..")]
    class: Option<TeamOverride<String>>,
    /// Match seed (a seed plays the same match as the lab's)
    #[arg(long)]
    seed: Option<u64>,
    /// No human: watch an all-bot match with a free camera (F follows a soldier, G flies)
    #[arg(long)]
    spectate: bool,
    /// Bots think and spawn (on), or neither (off: only the human plays)
    #[arg(long, value_name = "on|off", default_value = "on", value_parser = parse_onoff, action = clap::ArgAction::Set)]
    bots: bool,
    /// Draw every soldier's rig at full cost (no shadow cut-off, no culled
    /// or slowed posing), to measure what the shortcuts save
    #[arg(long)]
    no_rig_lod: bool,
}

fn parse_onoff(s: &str) -> Result<bool, String> {
    match s.to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" => Ok(true),
        "off" | "false" | "no" => Ok(false),
        _ => Err(format!("{s:?}: on or off")),
    }
}

fn main() -> AppExit {
    let cli = Cli::parse();
    let (mission, era) = match battle::era::choose(cli.era.as_deref(), cli.mission.as_deref(), cli.arena) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("error: {e}");
            return AppExit::error();
        }
    };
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
        mission,
        era,
        lvl_dir: cli.lvl_dir,
        bench: cli.bench,
        conquest: MatchOverrides {
            units: cli.units.unwrap_or_default(),
            tickets: cli.tickets.unwrap_or_default(),
            difficulty: cli.difficulty.unwrap_or_default(),
            class: cli.class.unwrap_or_default(),
            seed: cli.seed,
            ..Default::default()
        },
        spectate: cli.spectate,
        bots: cli.bots,
        rig_lod: !cli.no_rig_lod,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_is_consistent() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
        let cli = Cli::parse_from(["battle", "--spectate", "--bots", "off", "--units", "imp=20", "--seed", "4"]);
        assert!(cli.spectate && !cli.bots);
        assert_eq!(cli.units.unwrap().get("imp", battle_sim::TeamId::ONE), Some(20));
        assert!(Cli::parse_from(["battle"]).bots);
        assert!(Cli::try_parse_from(["battle", "--bots", "maybe"]).is_err());
    }

    /// `--era` picks the era; `--mission` still wins; the arena stays GCW
    /// unless the Clone Wars are named.
    #[test]
    fn the_era_flag() {
        use battle::era::{EraPick, choose};
        let pick = |args: &[&str]| {
            let cli = Cli::parse_from(args);
            choose(cli.era.as_deref(), cli.mission.as_deref(), cli.arena).unwrap()
        };
        let (mission, era) = pick(&["battle"]);
        assert_eq!(mission.as_deref(), Some("tat2c_con"));
        assert!(matches!(era, EraPick::Era(e) if e.player_side == "rep"));
        let (mission, era) = pick(&["battle", "--era", "gcw"]);
        assert_eq!(mission.as_deref(), Some("tat2g_con"));
        assert!(matches!(era, EraPick::Era(e) if e.player_side == "imp"));
        assert_eq!(pick(&["battle", "--mission", "tat2g_con"]), (Some("tat2g_con".into()), EraPick::FromMission));
        let (mission, era) = pick(&["battle", "--era", "cw", "--mission", "tat2c_con"]);
        assert_eq!(mission.as_deref(), Some("tat2c_con"));
        assert!(matches!(era, EraPick::Era(e) if e.name == "Clone Wars"));
        assert_eq!(pick(&["battle", "--arena"]), (None, EraPick::None));
        assert!(matches!(pick(&["battle", "--arena", "--era", "cw"]), (None, EraPick::Era(_))));
        assert!(Cli::try_parse_from(["battle", "--arena", "--mission", "tat2c_con"]).is_err());
        let cli = Cli::parse_from(["battle", "--era", "ww2"]);
        assert!(choose(cli.era.as_deref(), None, false).is_err());
    }
}
