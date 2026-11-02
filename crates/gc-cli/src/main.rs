//! `gc`: play Galactic Conquest in a terminal.
//!
//! The rules come from the player's install (`gc_data::load_rules_from_install`)
//! and the game is played through the `gc-core` action API. See the
//! "Playing" section of the README.

mod names;
mod paint;
mod session;
mod view;

use std::fs::File;
use std::io::{self, BufReader, BufWriter, IsTerminal};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};
use gc_core::{Controller, CustomSetup, CustomVictory, GameSetup, GameState, Rules, SetupMode, new_game};

use crate::paint::Out;
use crate::session::{Input, Options, Session};

/// Half-turn cap of `--ai-vs-ai` games unless `--max-turns` is given.
const WATCH_TURN_CAP: u32 = 200;

/// Scenario ids in menu order.
const SCENARIOS: [&str; 6] = ["rep", "cis", "all", "imp", "cw", "gcw"];

#[derive(Parser)]
#[command(name = "gc", version, about = "Play Star Wars Battlefront II Galactic Conquest in a terminal")]
#[command(after_help = "Without a command, a menu asks for the scenario. Type help in game for the commands.")]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
    #[command(flatten)]
    opts: GlobalOpts,
}

#[derive(Args)]
struct GlobalOpts {
    /// Read commands from FILE instead of the keyboard (one per line, # comments)
    #[arg(long, global = true, value_name = "FILE")]
    script: Option<PathBuf>,
    /// Seed of the game's random numbers (default: from the clock)
    #[arg(long, global = true)]
    seed: Option<u64>,
    /// Both teams are played by people taking turns
    #[arg(long, global = true, conflicts_with = "ai_vs_ai")]
    hotseat: bool,
    /// Both teams are played by the AI; watch the game
    #[arg(long, global = true)]
    ai_vs_ai: bool,
    /// Let the engine decide your battles instead of asking for the result
    #[arg(long, global = true)]
    auto_battles: bool,
    /// Stop after this many half-turns without a winner (default 200 with --ai-vs-ai)
    #[arg(long, global = true, value_name = "N")]
    max_turns: Option<u32>,
    /// Stop with an error at the first refused command (for scripts)
    #[arg(long, global = true)]
    strict: bool,
    /// Plain text output (also when NO_COLOR is set)
    #[arg(long, global = true)]
    no_color: bool,
    /// Rules JSON written by `gctool rules`, instead of reading the install
    #[arg(long, global = true, value_name = "FILE")]
    rules: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Start a new game: a scenario, or a custom game (--era, --layout, --victory)
    New(NewArgs),
    /// Continue a game saved with the in-game save command
    Load {
        /// The save file
        file: PathBuf,
    },
}

#[derive(Args)]
struct NewArgs {
    /// rep, cis, all, imp: play that side against the AI; cw, gcw: hot seat
    #[arg(long, value_enum, conflicts_with_all = ["era", "layout", "victory"])]
    scenario: Option<ScenarioArg>,
    /// Custom game era [default: cw]
    #[arg(long, value_enum)]
    era: Option<EraArg>,
    /// Custom game planet layout [default: random]
    #[arg(long, value_enum)]
    layout: Option<LayoutArg>,
    /// Custom game victory: planets, turns:N (5-100) or credits:N (40-1000) [default: planets]
    #[arg(long, value_parser = parse_victory, value_name = "RULE")]
    victory: Option<CustomVictory>,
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

#[derive(Clone, Copy, ValueEnum)]
enum EraArg {
    Cw,
    Gcw,
}

#[derive(Clone, Copy, ValueEnum)]
enum LayoutArg {
    Random,
    Fixed,
}

/// `planets`, `turns:N`, `credits:N` (and `base`, which the original menu
/// never offers), with the limits the original menu allows.
fn parse_victory(s: &str) -> std::result::Result<CustomVictory, String> {
    use gc_core::setup::{
        CUSTOM_CREDITS_MAX, CUSTOM_CREDITS_MIN, CUSTOM_CREDITS_STEP, CUSTOM_TURNS_MAX, CUSTOM_TURNS_MIN,
    };
    let s = s.trim().to_ascii_lowercase();
    let bad = |n: &str| format!("{n:?} is not a number");
    match s.split_once(':') {
        None if s == "planets" => Ok(CustomVictory::Planets),
        None if s == "base" => Ok(CustomVictory::BaseCapture),
        Some(("turns", n)) => {
            let n: u32 = n.trim().parse().map_err(|_| bad(n))?;
            if !(CUSTOM_TURNS_MIN..=CUSTOM_TURNS_MAX).contains(&n) {
                return Err(format!("custom turn limit {n} outside {CUSTOM_TURNS_MIN}..={CUSTOM_TURNS_MAX}"));
            }
            Ok(CustomVictory::Turns(n))
        }
        Some(("credits", n)) => {
            let n: i32 = n.trim().parse().map_err(|_| bad(n))?;
            if !(CUSTOM_CREDITS_MIN..=CUSTOM_CREDITS_MAX).contains(&n) || n % CUSTOM_CREDITS_STEP != 0 {
                return Err(format!(
                    "custom credit limit {n} outside {CUSTOM_CREDITS_MIN}..={CUSTOM_CREDITS_MAX} \
                     or not a multiple of {CUSTOM_CREDITS_STEP}"
                ));
            }
            Ok(CustomVictory::Credits(n))
        }
        _ => Err("expected planets, turns:N or credits:N".into()),
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let o = &cli.opts;
    let color = paint::use_color(o.no_color);
    let mut out = Out::new(Box::new(BufWriter::new(io::stdout())), color);
    let mut input = match &o.script {
        Some(path) => {
            let file = File::open(path).with_context(|| format!("opening script {}", path.display()))?;
            Input::new(Box::new(BufReader::new(file)), true)
        }
        None => {
            let stdin = io::stdin();
            let echo = !stdin.is_terminal();
            Input::new(Box::new(stdin.lock()), echo)
        }
    };
    let rules = load_rules(o.rules.as_deref())?;

    let start = match &cli.command {
        Some(Cmd::New(args)) => Start::New(setup_from_args(args, o)),
        Some(Cmd::Load { file }) => Start::Load(file.clone()),
        None => match menu(&rules, &mut input, &mut out, o)? {
            Some(s) => s,
            None => {
                out.flush()?;
                return Ok(());
            }
        },
    };
    let mut intro = Vec::new();
    let (state, events) = match start {
        Start::New(setup) => {
            let seed = setup.seed;
            let (state, events) = new_game(&rules, &setup).context("cannot start the game")?;
            intro.push(format!("Seed {seed} (gc new ... --seed {seed} replays this game)."));
            (state, events)
        }
        Start::Load(file) => {
            let state = load_save(&file, controllers(o))?;
            intro.push(format!("Loaded {}.", file.display()));
            (state, Vec::new())
        }
    };
    let watching = state.controllers.iter().all(|&c| c == Controller::Ai);
    let opts = Options {
        strict: o.strict,
        auto_battles: o.auto_battles,
        max_turns: o.max_turns.or(watching.then_some(WATCH_TURN_CAP)),
    };
    let mut session = Session::new(&rules, state, out, opts)?;
    for line in &intro {
        session.say(line)?;
    }
    session.announce(&events)?;
    if !watching {
        session.say("Type help for the commands.")?;
    }
    session.run(&mut input)?;
    Ok(())
}

/// How the game starts.
enum Start {
    New(GameSetup),
    Load(PathBuf),
}

fn controllers(o: &GlobalOpts) -> Option<[Controller; 2]> {
    if o.hotseat {
        Some([Controller::Human; 2])
    } else if o.ai_vs_ai {
        Some([Controller::Ai; 2])
    } else {
        None
    }
}

fn seed(o: &GlobalOpts) -> u64 {
    o.seed.unwrap_or_else(|| {
        // Any clock value will do; a clock before 1970 just gives seed 0.
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0)
    })
}

/// A scenario, or a custom game when any custom option is given; `gc new`
/// alone starts the Republic campaign.
fn setup_from_args(a: &NewArgs, o: &GlobalOpts) -> GameSetup {
    let custom = a.era.is_some() || a.layout.is_some() || a.victory.is_some();
    let mode = if custom {
        let defaults = CustomSetup::default();
        SetupMode::Custom(CustomSetup {
            era: match a.era {
                Some(EraArg::Gcw) => "gcw".into(),
                Some(EraArg::Cw) => "cw".into(),
                None => defaults.era,
            },
            random_layout: a.layout.map_or(defaults.random_layout, |l| matches!(l, LayoutArg::Random)),
            victory: a.victory.unwrap_or(defaults.victory),
        })
    } else {
        SetupMode::Scenario(a.scenario.map_or("rep", ScenarioArg::id).into())
    };
    GameSetup { mode, controllers: controllers(o), seed: seed(o) }
}

fn load_rules(path: Option<&Path>) -> Result<Rules> {
    if let Some(path) = path {
        let text = std::fs::read_to_string(path).with_context(|| format!("reading rules {}", path.display()))?;
        return serde_json::from_str(&text).with_context(|| format!("{} is not a rules JSON file", path.display()));
    }
    gc_data::load_rules_from_install().map_err(|e| match e {
        gc_data::Error::NoInstall => anyhow!(
            "Star Wars Battlefront II (2005) was not found.\n\
             Set the SWBF2_DIR environment variable to the install folder that holds GameData,\n\
             e.g. SWBF2_DIR=\"C:\\Program Files (x86)\\Steam\\steamapps\\common\\Star Wars Battlefront II Classic\""
        ),
        other => anyhow!(other).context("loading the Galactic Conquest rules from your install"),
    })
}

/// Reads a save (a serialized [`GameState`]); `controllers` overrides who
/// plays each team.
fn load_save(path: &Path, controllers: Option<[Controller; 2]>) -> Result<GameState> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut state: GameState =
        serde_json::from_str(&text).with_context(|| format!("{} is not a Galactic Conquest save", path.display()))?;
    if state.format != gc_core::state::SAVE_FORMAT {
        bail!(
            "{} uses save format {}; this version reads format {}",
            path.display(),
            state.format,
            gc_core::state::SAVE_FORMAT
        );
    }
    if let Some(c) = controllers {
        state.controllers = c;
    }
    Ok(state)
}

/// Asks a question; an empty answer gives `default`, end of input `None`.
fn ask(input: &mut Input, out: &mut Out, question: &str, default: &str) -> Result<Option<String>> {
    let prompt = if default.is_empty() { format!("{question}: ") } else { format!("{question} [{default}]: ") };
    Ok(input.read(out, &prompt)?.map(|a| if a.is_empty() { default.to_string() } else { a }))
}

/// Asks until `parse` accepts the answer.
fn ask_parsed<T>(
    input: &mut Input,
    out: &mut Out,
    question: &str,
    default: &str,
    parse: impl Fn(&str) -> std::result::Result<T, String>,
) -> Result<Option<T>> {
    loop {
        let Some(answer) = ask(input, out, question, default)? else { return Ok(None) };
        match parse(&answer) {
            Ok(v) => return Ok(Some(v)),
            Err(e) => out.line(&format!("{} {e}", out.paint.error("error:")))?,
        }
    }
}

/// The start menu: a scenario, a custom game or a save.
fn menu(rules: &Rules, input: &mut Input, out: &mut Out, o: &GlobalOpts) -> Result<Option<Start>> {
    out.line(&out.paint.bold("Galactic Conquest"))?;
    let scenarios: Vec<&str> = SCENARIOS.into_iter().filter(|id| rules.scenarios.contains_key(*id)).collect();
    let mut items: Vec<String> = scenarios.iter().map(|id| names::scenario_label(id)).collect();
    items.extend(["Custom game".to_string(), "Load a saved game".to_string(), "Quit".to_string()]);
    for (i, item) in items.iter().enumerate() {
        out.line(&format!("  {}  {item}", i + 1))?;
    }
    let n = items.len();
    let Some(choice) = ask_parsed(input, out, &format!("Choose 1-{n}"), "1", |a| match a.parse::<usize>() {
        Ok(c) if (1..=n).contains(&c) => Ok(c),
        _ => Err(format!("type a number from 1 to {n}")),
    })?
    else {
        return Ok(None);
    };
    let controllers = controllers(o);
    if choice <= scenarios.len() {
        let mode = SetupMode::Scenario(scenarios[choice - 1].to_string());
        return Ok(Some(Start::New(GameSetup { mode, controllers, seed: seed(o) })));
    }
    match choice - scenarios.len() {
        1 => {
            let Some(era) =
                ask_parsed(input, out, "Era: cw (Clone Wars) or gcw (Galactic Civil War)", "cw", |a| {
                    match a.to_ascii_lowercase().as_str() {
                        e @ ("cw" | "gcw") => Ok(e.to_string()),
                        _ => Err("type cw or gcw".into()),
                    }
                })?
            else {
                return Ok(None);
            };
            let Some(random_layout) = ask_parsed(input, out, "Layout: random or fixed", "random", |a| {
                match a.to_ascii_lowercase().as_str() {
                    "random" | "r" => Ok(true),
                    "fixed" | "f" => Ok(false),
                    _ => Err("type random or fixed".into()),
                }
            })?
            else {
                return Ok(None);
            };
            let Some(victory) = ask_parsed(
                input,
                out,
                "Victory: planets, turns:N (5-100) or credits:N (40-1000)",
                "planets",
                parse_victory,
            )?
            else {
                return Ok(None);
            };
            let controllers = match controllers {
                Some(c) => Some(c),
                None => {
                    let Some(c) = ask_parsed(input, out, "Opponent: ai or human", "ai", |a| {
                        match a.to_ascii_lowercase().as_str() {
                            "ai" => Ok([Controller::Human, Controller::Ai]),
                            "human" | "hotseat" => Ok([Controller::Human; 2]),
                            _ => Err("type ai or human".into()),
                        }
                    })?
                    else {
                        return Ok(None);
                    };
                    Some(c)
                }
            };
            let mode = SetupMode::Custom(CustomSetup { era, random_layout, victory });
            Ok(Some(Start::New(GameSetup { mode, controllers, seed: seed(o) })))
        }
        2 => {
            let Some(path) = ask_parsed(input, out, "Save file", "", |a| {
                if a.is_empty() { Err("type the path of a save file".into()) } else { Ok(PathBuf::from(a)) }
            })?
            else {
                return Ok(None);
            };
            Ok(Some(Start::Load(path)))
        }
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn victory_values() {
        assert_eq!(parse_victory("planets"), Ok(CustomVictory::Planets));
        assert_eq!(parse_victory("Turns:12"), Ok(CustomVictory::Turns(12)));
        assert_eq!(parse_victory("credits:400"), Ok(CustomVictory::Credits(400)));
        assert!(parse_victory("turns:x").is_err());
        assert!(parse_victory("gold").is_err());
    }

    #[test]
    fn cli_is_consistent() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }
}
