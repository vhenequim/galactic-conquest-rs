//! AI soak and benchmark (docs/gc-rules.md section 9).
//!
//! * `ai_vs_ai_*`: the AI plays both sides over every scenario and custom
//!   variant; every game must end within [`TURN_CAP`] half-turns.
//! * `ai_vs_random_*`: the AI against a player that takes a uniformly random
//!   legal action (battles always auto-resolved); the AI must win clearly
//!   more than half.
//!
//! The quick versions run with `cargo test`. The full ones (500 and 200
//! games) are ignored by default:
//!
//! ```text
//! cargo test --release -p gc-core --test ai_soak -- --ignored --nocapture
//! ```

mod common;

use std::collections::BTreeMap;

use common::rules;
use gc_core::ai::next_action;
use gc_core::{
    Action, Controller, CustomSetup, CustomVictory, Event, GameSetup, GameState, Phase, Rng, Rules, SetupMode, Team,
    apply, legal_actions, new_game, validate,
};

/// Half-turns after which a game counts as stuck.
const TURN_CAP: u32 = 20_000;

const AI: [Controller; 2] = [Controller::Ai, Controller::Ai];

/// The setups the soak cycles through: the six scenarios and six custom variants.
fn variants() -> Vec<(&'static str, SetupMode)> {
    let custom = |era: &str, random_layout: bool, victory: CustomVictory| {
        SetupMode::Custom(CustomSetup { era: era.into(), random_layout, victory })
    };
    vec![
        ("rep", SetupMode::Scenario("rep".into())),
        ("cis", SetupMode::Scenario("cis".into())),
        ("all", SetupMode::Scenario("all".into())),
        ("imp", SetupMode::Scenario("imp".into())),
        ("cw", SetupMode::Scenario("cw".into())),
        ("gcw", SetupMode::Scenario("gcw".into())),
        ("custom cw random planets", custom("cw", true, CustomVictory::Planets)),
        ("custom gcw fixed planets", custom("gcw", false, CustomVictory::Planets)),
        ("custom cw random turns 10", custom("cw", true, CustomVictory::Turns(10))),
        ("custom gcw random credits 400", custom("gcw", true, CustomVictory::Credits(400))),
        ("custom gcw fixed base capture", custom("gcw", false, CustomVictory::BaseCapture)),
        ("custom cw random credits 1000", custom("cw", true, CustomVictory::Credits(1000))),
    ]
}

#[derive(Default)]
struct GameStats {
    half_turns: u32,
    battles: usize,
    winner: Option<Team>,
}

/// Plays one game to its end. `random_team` is played by a uniformly random
/// legal action; everything else by the AI. Every AI action must be legal.
fn play(rules: &Rules, mut state: GameState, random_team: Option<Team>, chooser: &mut Rng) -> GameStats {
    let mut battles = 0;
    while !state.is_over() && state.turn <= TURN_CAP {
        let team = state.acting_team();
        let action = if Some(team) == random_team {
            random_action(rules, &state, chooser)
        } else {
            let a = next_action(rules, &mut state).expect("game not over");
            assert!(validate(rules, &state, &a).is_ok(), "AI chose illegal {a:?} in {:?}", state.phase);
            a
        };
        let events = apply(rules, &mut state, action.clone()).unwrap_or_else(|e| panic!("{action:?} refused: {e}"));
        battles += events.iter().filter(|e| matches!(e, Event::BattleResolved { .. })).count();
    }
    GameStats { half_turns: state.turn, battles, winner: state.winner() }
}

/// A uniformly random legal action, except that battles are always
/// auto-resolved (reporting a winner is not a decision of the player).
fn random_action(rules: &Rules, state: &GameState, chooser: &mut Rng) -> Action {
    if matches!(state.phase, Phase::Battle { .. }) {
        return Action::AutoResolve;
    }
    let legal = legal_actions(rules, state);
    legal[chooser.index(legal.len())].clone()
}

fn percentile(sorted: &[u32], p: f64) -> u32 {
    if sorted.is_empty() {
        return 0;
    }
    let i = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[i]
}

fn ai_vs_ai(games: u64) {
    let rules = rules();
    let variants = variants();
    let mut lengths = Vec::new();
    let mut battles = Vec::new();
    let mut by_variant: BTreeMap<&str, (u32, [u32; 2], u32)> = BTreeMap::new();
    for game in 0..games {
        let (name, mode) = &variants[(game % variants.len() as u64) as usize];
        let setup = GameSetup { mode: mode.clone(), controllers: Some(AI), seed: 0xa1_0000 + game };
        let (state, _) = new_game(&rules, &setup).unwrap();
        let stats = play(&rules, state, None, &mut Rng::new(game));
        let winner =
            stats.winner.unwrap_or_else(|| panic!("game {game} ({name}) did not end in {TURN_CAP} half-turns"));
        lengths.push(stats.half_turns);
        battles.push(stats.battles as u32);
        let entry = by_variant.entry(name).or_default();
        entry.0 += 1;
        entry.1[winner.index()] += 1;
        entry.2 = entry.2.max(stats.half_turns);
    }
    lengths.sort_unstable();
    battles.sort_unstable();
    let mean = |v: &[u32]| v.iter().map(|&x| f64::from(x)).sum::<f64>() / v.len() as f64;
    eprintln!("AI vs AI: {games} games, all ended");
    eprintln!(
        "  half-turns: min {} median {} p90 {} max {} mean {:.1}",
        lengths[0],
        percentile(&lengths, 0.5),
        percentile(&lengths, 0.9),
        lengths[lengths.len() - 1],
        mean(&lengths)
    );
    eprintln!(
        "  battles per game: min {} median {} p90 {} max {} mean {:.1}",
        battles[0],
        percentile(&battles, 0.5),
        percentile(&battles, 0.9),
        battles[battles.len() - 1],
        mean(&battles)
    );
    for (name, (n, wins, longest)) in &by_variant {
        eprintln!("  {name:32} {n:4} games: team 1 {:4}, team 2 {:4}; longest {longest}", wins[0], wins[1]);
    }
}

fn ai_vs_random(games: u64) -> f64 {
    let rules = rules();
    let variants = variants();
    let mut ai_wins = 0u64;
    let mut by_variant: BTreeMap<&str, (u32, u32)> = BTreeMap::new();
    let mut lengths = Vec::new();
    for game in 0..games {
        let (name, mode) = &variants[(game % variants.len() as u64) as usize];
        // Alternate which side the AI plays.
        let ai_team = if (game / variants.len() as u64).is_multiple_of(2) { Team::One } else { Team::Two };
        let setup = GameSetup { mode: mode.clone(), controllers: Some(AI), seed: 0xbe_0000 + game };
        let (state, _) = new_game(&rules, &setup).unwrap();
        let stats = play(&rules, state, Some(ai_team.other()), &mut Rng::new(0x5eed ^ game));
        lengths.push(stats.half_turns);
        let entry = by_variant.entry(name).or_default();
        entry.0 += 1;
        if stats.winner == Some(ai_team) {
            ai_wins += 1;
            entry.1 += 1;
        }
    }
    lengths.sort_unstable();
    let rate = ai_wins as f64 / games as f64;
    eprintln!(
        "AI vs random: {games} games, AI won {ai_wins} ({:.1}%); half-turns median {} max {}",
        100.0 * rate,
        percentile(&lengths, 0.5),
        lengths[lengths.len() - 1]
    );
    for (name, (n, w)) in &by_variant {
        eprintln!("  {name:32} {w:3} / {n:3}");
    }
    rate
}

#[test]
fn ai_vs_ai_quick() {
    ai_vs_ai(24);
}

#[test]
#[ignore = "500 games; run with --release --ignored"]
fn ai_vs_ai_500() {
    ai_vs_ai(500);
}

#[test]
fn ai_vs_random_quick() {
    let rate = ai_vs_random(24);
    assert!(rate > 0.6, "AI win rate {rate}");
}

#[test]
#[ignore = "200 games; run with --release --ignored"]
fn ai_vs_random_200() {
    let rate = ai_vs_random(200);
    assert!(rate > 0.6, "AI win rate {rate}");
}
