//! Shared helpers for the integration tests.
#![allow(dead_code)]

use gc_core::{Action, Controller, Event, GameSetup, GameState, Owner, Rules, SetupMode, Team, apply, new_game};

/// The hand-transcribed fixture (`tests/fixtures/rules.json`).
pub fn rules() -> Rules {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rules.json");
    let text = std::fs::read_to_string(path).expect("read fixture");
    serde_json::from_str(&text).expect("parse fixture")
}

pub const HUMANS: [Controller; 2] = [Controller::Human, Controller::Human];

pub fn start(rules: &Rules, scenario: &str, seed: u64, controllers: Option<[Controller; 2]>) -> GameState {
    let setup = GameSetup { mode: SetupMode::Scenario(scenario.into()), controllers, seed };
    new_game(rules, &setup).expect("new game").0
}

/// A `cw` hot-seat game (both human, team 1 to move) with every fleet removed.
pub fn blank_cw(rules: &Rules) -> GameState {
    let mut s = start(rules, "cw", 1, Some(HUMANS));
    s.fleets.clear();
    s
}

/// Gives `team1` to team 1 and every other planet of the era to team 2.
pub fn set_owners(rules: &Rules, s: &mut GameState, team1: &[&str]) {
    let era = rules.era(&s.era).unwrap();
    s.owners.clear();
    for p in &era.planets {
        let t = if team1.contains(&p.id.as_str()) { Team::One } else { Team::Two };
        s.owners.insert(p.id.clone(), Owner::Team(t));
    }
}

pub fn put_fleet(s: &mut GameState, node: &str, team: Team) {
    s.fleets.insert(node.to_string(), gc_core::FleetSlot::Team(team));
}

pub fn act(rules: &Rules, s: &mut GameState, a: Action) -> Vec<Event> {
    match apply(rules, s, a.clone()) {
        Ok(e) => e,
        Err(e) => panic!("{a:?} refused: {e} (phase {:?})", s.phase),
    }
}

pub fn mv(from: &str, to: &str) -> Action {
    Action::MoveFleet { from: from.into(), to: to.into() }
}
