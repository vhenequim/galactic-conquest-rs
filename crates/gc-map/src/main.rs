//! `gc-map`: play Galactic Conquest on a 3D galaxy map. See the
//! "Galaxy map" section of the README.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use bevy::app::AppExit;
use clap::{Parser, ValueEnum};
use gc_map::shot::ShotPlan;
use gc_map::{Options, Start};

#[derive(Parser)]
#[command(name = "gc-map", version, about = "Star Wars Battlefront II Galactic Conquest on a 3D galaxy map")]
#[command(after_help = "Without --scenario or --load, the new game screen opens.")]
struct Cli {
    /// Start this scenario at once: rep, cis, all, imp (you against the AI), cw, gcw (hot seat)
    #[arg(long, value_enum, conflicts_with = "load")]
    scenario: Option<ScenarioArg>,
    /// Seed of the game's random numbers (default: from the clock)
    #[arg(long)]
    seed: Option<u64>,
    /// Continue a saved game (JSON from gc-map or gc)
    #[arg(long, value_name = "FILE")]
    load: Option<PathBuf>,
    /// Verification mode: render, save a PNG screenshot to FILE and exit
    #[arg(long, value_name = "FILE")]
    screenshot: Option<PathBuf>,
    /// Frames to render before the screenshot
    #[arg(long, default_value_t = 300, requires = "screenshot")]
    frames: u32,
    /// Focus the camera on this node for the screenshot (e.g. tat)
    #[arg(long, value_name = "NODE", requires = "screenshot")]
    focus: Option<String>,
    /// Draw the interface in the screenshot too
    #[arg(long, requires = "screenshot")]
    ui: bool,
    /// Capture the new game screen instead of a game (implies --ui)
    #[arg(long, requires = "screenshot", conflicts_with_all = ["scenario", "load", "focus", "purchase"])]
    menu: bool,
    /// Open the purchase window in the screenshot (implies --ui)
    #[arg(long, requires = "screenshot")]
    purchase: bool,
    /// Window width in pixels
    #[arg(long, default_value_t = 1600)]
    width: u32,
    /// Window height in pixels
    #[arg(long, default_value_t = 900)]
    height: u32,
}

#[derive(Clone, Copy, ValueEnum)]
enum ScenarioArg {
    Rep,
    Cis,
    All,
    Imp,
    Cw,
    Gcw,
}

impl ScenarioArg {
    fn id(self) -> &'static str {
        match self {
            ScenarioArg::Rep => "rep",
            ScenarioArg::Cis => "cis",
            ScenarioArg::All => "all",
            ScenarioArg::Imp => "imp",
            ScenarioArg::Cw => "cw",
            ScenarioArg::Gcw => "gcw",
        }
    }
}

fn main() -> AppExit {
    let cli = Cli::parse();
    let seed = cli.seed.unwrap_or_else(|| {
        if cli.screenshot.is_some() {
            1
        } else {
            SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)
        }
    });
    let start = match (&cli.scenario, &cli.load) {
        (_, Some(path)) => Start::Load(path.clone()),
        (Some(s), None) => Start::Scenario { id: s.id().to_string(), seed },
        // Verification mode needs a game on screen: rep unless told otherwise.
        (None, None) if cli.screenshot.is_some() && !cli.menu => Start::Scenario { id: "rep".into(), seed },
        (None, None) => Start::Menu,
    };
    let screenshot = cli.screenshot.map(|p| ShotPlan::new(p, cli.frames, cli.focus));
    let ui = screenshot.is_none() || cli.ui || cli.purchase || cli.menu;
    gc_map::run(Options {
        start,
        screenshot,
        ui,
        purchase: cli.purchase,
        width: cli.width.max(320),
        height: cli.height.max(240),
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
