//! Soak test: 200 seeded games of random legal actions, checking invariants
//! after every step, determinism, and that a save made mid-game continues
//! exactly like the original game.

mod common;

use common::*;
use gc_core::{
    Action, Controller, CustomSetup, CustomVictory, Event, GameSetup, GameState, Owner, Phase, Rng, Rules, SetupMode,
    Team, apply, legal_actions, new_game,
};

const GAMES: u64 = 200;
const TURN_CAP: u32 = 300;
const STEP_CAP: usize = 20_000;

fn setup_for(game: u64) -> GameSetup {
    let controllers = match game % 3 {
        0 => Some(HUMANS),
        1 => Some([Controller::Human, Controller::Ai]),
        _ => Some([Controller::Ai, Controller::Ai]),
    };
    let mode = match game % 10 {
        0 => SetupMode::Scenario("rep".into()),
        1 => SetupMode::Scenario("cis".into()),
        2 => SetupMode::Scenario("all".into()),
        3 => SetupMode::Scenario("imp".into()),
        4 => SetupMode::Scenario("cw".into()),
        5 => SetupMode::Scenario("gcw".into()),
        6 => {
            SetupMode::Custom(CustomSetup { era: "cw".into(), random_layout: true, victory: CustomVictory::Turns(10) })
        }
        7 => SetupMode::Custom(CustomSetup {
            era: "gcw".into(),
            random_layout: false,
            victory: CustomVictory::Credits(400),
        }),
        8 => SetupMode::Custom(CustomSetup { era: "gcw".into(), random_layout: true, victory: CustomVictory::Planets }),
        _ => SetupMode::Custom(CustomSetup {
            era: "cw".into(),
            random_layout: false,
            victory: CustomVictory::BaseCapture,
        }),
    };
    GameSetup { mode, controllers, seed: 0x5eed_0000 + game }
}

/// A weighted random legal action, biased towards moves and battles so
/// that games progress. With `favour`, that team wins every battle (a
/// dominant player), so planet victories happen too.
fn choose(state: &GameState, legal: &[Action], rng: &mut Rng, favour: Option<Team>) -> Action {
    if let (Some(t), Phase::Battle { .. }) = (favour, &state.phase) {
        return Action::ResolveBattle { winner: t };
    }
    let team = state.acting_team();
    let weights: Vec<f64> = legal
        .iter()
        .map(|a| match a {
            Action::MoveFleet { to, .. } => {
                let enemy_owned = state.owner(to) == Some(Owner::Team(team.other()));
                let enemy_fleet = state.fleet(to).is_some_and(|f| f.has(team.other()));
                if enemy_owned || enemy_fleet { 30.0 } else { 6.0 }
            }
            Action::StartBattle => 20.0,
            Action::AutoResolve => 4.0,
            Action::ResolveBattle { .. } => 1.0,
            Action::PlayBonus { .. } => 3.0,
            Action::SkipBonus => 1.0,
            Action::BuildFleet { .. } => 1.5,
            Action::BuyUnit { .. } => 0.5,
            Action::ResearchBonus { .. } => 0.5,
            Action::SlotBonus { .. } => 0.1,
            Action::UndoMove => 0.7,
            Action::EndTurn => match state.phase {
                Phase::Command => 2.0,
                _ => 8.0,
            },
        })
        .collect();
    let total: f64 = weights.iter().sum();
    let mut r = rng.random_f64() * total;
    for (a, w) in legal.iter().zip(&weights) {
        r -= w;
        if r < 0.0 {
            return a.clone();
        }
    }
    legal.last().unwrap().clone()
}

fn check_invariants(rules: &Rules, s: &GameState, events: &[Event]) {
    let era = rules.era(&s.era).unwrap();
    assert!(s.credits.iter().all(|&c| c >= 0), "negative credits {:?}", s.credits);
    assert_eq!(s.owners.len(), era.planets.len());
    for (p, o) in &s.owners {
        assert!(era.is_planet(p), "owner of unknown planet {p}");
        if *o == Owner::Neutral {
            assert!(era.bases.contains(p), "non-base {p} is neutral");
        }
    }
    for node in s.fleets.keys() {
        assert!(era.lanes.contains_key(node), "fleet on unknown node {node}");
    }
    for e in events {
        if let Event::FleetMoved { from, to, .. } | Event::MoveUndone { to: from, from: to, .. } = e {
            assert!(era.neighbours(from).contains(to), "move {from}->{to} off the lanes");
        }
    }
    match &s.phase {
        Phase::BattlePending { node, .. } | Phase::BonusCard { node, .. } | Phase::Battle { node, .. } => {
            assert!(era.lanes.contains_key(node));
        }
        _ => {}
    }
    for slots in &s.bonus_slots {
        assert_eq!(slots.len(), rules.bonus_slots);
    }
}

struct Outcome {
    state: GameState,
    log: Vec<Event>,
    steps: usize,
}

/// Plays from `state` until the game ends or a cap is hit. When
/// `snapshot_at` is reached, returns the saved JSON, the chooser and the log
/// length at that point too.
fn play(
    rules: &Rules,
    mut state: GameState,
    favour: Option<Team>,
    mut chooser: Rng,
    mut steps: usize,
    snapshot_at: Option<usize>,
) -> (Outcome, Option<(String, Rng, usize)>) {
    let mut log = Vec::new();
    let mut snapshot = None;
    while !state.is_over() && state.turn <= TURN_CAP && steps < STEP_CAP {
        if Some(steps) == snapshot_at {
            snapshot = Some((serde_json::to_string(&state).unwrap(), chooser.clone(), log.len()));
        }
        let legal = legal_actions(rules, &state);
        assert!(!legal.is_empty(), "no legal action in {:?}", state.phase);
        // An illegal action is refused and changes nothing.
        let before = state.clone();
        assert!(apply(rules, &mut state, Action::BuyUnit { unit: "no-such-unit".into() }).is_err());
        assert_eq!(state, before);
        let action = choose(&state, &legal, &mut chooser, favour);
        let events = match apply(rules, &mut state, action.clone()) {
            Ok(e) => e,
            Err(e) => panic!("legal action {action:?} refused: {e}"),
        };
        check_invariants(rules, &state, &events);
        log.extend(events);
        steps += 1;
    }
    if state.is_over() {
        assert!(legal_actions(rules, &state).is_empty());
    }
    (Outcome { state, log, steps }, snapshot)
}

#[test]
fn soak_random_games() {
    let rules = rules();
    let (mut ended, mut planet_wins, mut battles, mut wins) = (0, 0, 0, [0, 0]);
    let mut total_steps = 0;
    for game in 0..GAMES {
        let setup = setup_for(game);
        let (state, start_events) = new_game(&rules, &setup).unwrap();
        check_invariants(&rules, &state, &start_events);
        let favour = match game % 4 {
            0 => Some(Team::One),
            2 => Some(Team::Two),
            _ => None,
        };
        let mut chooser = Rng::new(game ^ 0xabcdef);
        let split = 20 + chooser.below(400) as usize;
        let (a, snap) = play(&rules, state.clone(), favour, chooser.clone(), 0, Some(split));
        total_steps += a.steps;

        // Same seed and choices: the same game.
        if game % 20 == 0 {
            let (b, _) = play(&rules, state.clone(), favour, chooser.clone(), 0, None);
            assert_eq!(b.state, a.state, "game {game} not deterministic");
            assert_eq!(b.log, a.log);
        }

        // A save made mid-game continues identically.
        if let Some((json, chooser_at, log_len)) = snap {
            let restored: GameState = serde_json::from_str(&json).unwrap();
            let (c, _) = play(&rules, restored, favour, chooser_at, split, None);
            assert_eq!(c.state, a.state, "game {game}: save/load at step {split} diverged");
            assert_eq!(c.log, a.log[log_len..], "game {game}: events after reload differ");
        }

        battles += a.log.iter().filter(|e| matches!(e, Event::BattleResolved { .. })).count();
        if let Some(w) = a.state.winner() {
            ended += 1;
            wins[w.index()] += 1;
            if a.state.victory.kind == gc_core::VictoryKind::Planets {
                planet_wins += 1;
            }
        } else {
            assert!(a.state.turn > TURN_CAP || a.steps >= STEP_CAP);
        }
    }
    eprintln!(
        "soak: {GAMES} games, {ended} ended (team 1 {}, team 2 {}; {planet_wins} by the planet rule), {battles} battles, {total_steps} actions",
        wins[0], wins[1]
    );
    assert!(ended > GAMES as usize / 4, "too few games reached a victory: {ended}");
    assert!(planet_wins > 0, "no game ended by the planet rule");
}
