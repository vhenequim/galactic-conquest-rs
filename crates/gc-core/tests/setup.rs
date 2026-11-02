//! The fixture and game setup: docs/gc-rules.md sections 1, 2, 4 and 8.

mod common;

use std::collections::BTreeSet;

use common::*;
use gc_core::rules::FleetSetup;
use gc_core::setup::{CUSTOM_SCENARIO, MAX_BONUS_SLOTS, random_layout};
use gc_core::{
    Controller, CustomSetup, CustomVictory, FleetSlot, GameSetup, Owner, Phase, Rng, SetupError, SetupMode, Team,
    VictoryKind, new_game,
};

const SCENARIOS: [&str; 6] = ["rep", "cis", "all", "imp", "cw", "gcw"];

#[test]
fn fixture_shape() {
    let r = rules();
    assert_eq!(r.eras.len(), 2);
    assert_eq!(r.scenarios.len(), 6);
    assert_eq!(r.start_credits, [100, 100]);
    assert_eq!(r.bonus_slots, 3);
    assert!(r.bonuses_start_researched);
    assert_eq!(r.units.len(), 8);
    assert_eq!(r.bonuses.len(), 9);
    // Section 4, fleets: 0, 100, ... 1300 for n = 0..13.
    assert_eq!(r.fleet_costs.len(), 14);
    assert_eq!(r.fleet_costs[0], 0);
    assert_eq!(r.fleet_costs[13], 1300);
    for s in r.scenarios.values() {
        gc_core::setup::validate_rules(&r, r.era(&s.era).unwrap()).unwrap();
    }
}

#[test]
fn map_matches_section_2() {
    let r = rules();
    for (era, nodes, lanes) in [("cw", 23, 33), ("gcw", 27, 38)] {
        let e = r.era(era).unwrap();
        assert_eq!(e.planets.len(), 13, "{era}: 13 planets (section 3)");
        assert_eq!(e.lanes.len(), nodes, "{era} nodes");
        let total: usize = e.lanes.values().map(Vec::len).sum();
        assert_eq!(total, 2 * lanes, "{era} lanes");
        for (a, next) in &e.lanes {
            for b in next {
                assert!(e.neighbours(b).contains(a), "{era}: lane {a}-{b} not symmetric");
            }
        }
        // 11 planets with turn 3 and the 2 bases with turn 10 (section 3).
        let bases: BTreeSet<&str> = e.bases.iter().map(String::as_str).collect();
        for p in &e.planets {
            let expect = if bases.contains(p.id.as_str()) { (100, 35, 10) } else { (p.value.victory, 20, 3) };
            assert_eq!((p.value.victory, p.value.defeat, p.value.turn), expect, "{era} {}", p.id);
            assert_eq!(p.missions["con"].len(), 1);
        }
    }
}

#[test]
fn start_state_common_to_every_scenario() {
    // Section 1, `init_common: ifs_freeform_start_common`.
    let r = rules();
    for sc in SCENARIOS {
        let s = start(&r, sc, 3, None);
        assert_eq!(s.turn, 1, "{sc}");
        assert_eq!(s.credits, [100, 100]);
        assert_eq!(s.phase, Phase::Command);
        assert_eq!(s.victory.kind, VictoryKind::Planets);
        assert_eq!(s.victory.planet_limit, None);
        assert!(s.recent_planets.is_empty());
        for t in Team::BOTH {
            let units: Vec<&str> = s.units[t.index()].iter().map(String::as_str).collect();
            assert_eq!(units, ["pilot", "soldier"]);
            assert_eq!(s.researched[t.index()].len(), 9);
            assert_eq!(s.bonus_slots[t.index()], vec![None, None, None]);
        }
    }
}

#[test]
fn starting_ownership_counts() {
    // Section 1 table: single-side scenarios start the human with 3 planets against 10.
    let r = rules();
    for (sc, counts) in
        [("cw", (7, 6)), ("rep", (3, 10)), ("cis", (10, 3)), ("gcw", (7, 6)), ("all", (3, 10)), ("imp", (10, 3))]
    {
        let s = start(&r, sc, 3, None);
        assert_eq!((s.planet_count(Team::One), s.planet_count(Team::Two)), counts, "{sc}");
        assert_eq!(s.owners.len(), 13);
        let human = r.scenarios[sc].human_teams[0];
        assert_eq!(s.planet_count(human), if sc == "cw" || sc == "gcw" { 7 } else { 3 });
    }
}

#[test]
fn first_team_and_controllers() {
    // Section 1: the start controller's team moves first (`main: Enter`).
    let r = rules();
    let cases = [
        ("rep", Team::One, [Controller::Human, Controller::Ai]),
        ("all", Team::One, [Controller::Human, Controller::Ai]),
        ("cis", Team::Two, [Controller::Ai, Controller::Human]),
        ("imp", Team::Two, [Controller::Ai, Controller::Human]),
        ("cw", Team::One, HUMANS),
        ("gcw", Team::One, HUMANS),
    ];
    for (sc, first, ctl) in cases {
        let s = start(&r, sc, 1, None);
        assert_eq!(s.active_team, first, "{sc}");
        assert_eq!(s.controllers, ctl, "{sc}");
    }
    let setup = GameSetup { mode: SetupMode::Custom(CustomSetup::default()), controllers: None, seed: 1 };
    let s = new_game(&r, &setup).unwrap().0;
    assert_eq!(s.active_team, Team::One);
    assert_eq!(s.controllers, [Controller::Human, Controller::Ai]);
    assert_eq!(s.scenario, CUSTOM_SCENARIO);
}

#[test]
fn fixed_start_fleets() {
    // Section 1: `cw`: {kam = 1, geo = 2}; `gcw`: {hot = 1, cor = 2}.
    let r = rules();
    let s = start(&r, "cw", 1, None);
    assert_eq!(s.fleets.len(), 2);
    assert_eq!(s.fleet("kam"), Some(FleetSlot::Team(Team::One)));
    assert_eq!(s.fleet("geo"), Some(FleetSlot::Team(Team::Two)));
    let s = start(&r, "gcw", 1, None);
    assert_eq!(s.fleet("hot"), Some(FleetSlot::Team(Team::One)));
    assert_eq!(s.fleet("cor"), Some(FleetSlot::Team(Team::Two)));
}

#[test]
fn random_start_fleets() {
    // Section 1: one fleet per team on a random planet of its `planetStart` list.
    let r = rules();
    for sc in ["rep", "cis", "all", "imp"] {
        assert_eq!(r.scenarios[sc].fleets, FleetSetup::RandomStartPlanet);
        let era = r.era(&r.scenarios[sc].era).unwrap();
        let mut seen = [BTreeSet::new(), BTreeSet::new()];
        for seed in 0..60 {
            let s = start(&r, sc, seed, None);
            assert_eq!(s.fleets.len(), 2, "{sc} seed {seed}");
            for (node, f) in &s.fleets {
                let FleetSlot::Team(t) = *f else { panic!("contested start") };
                assert!(era.start_planets[t.index()].contains(node), "{sc}: {node} not a start planet of {t:?}");
                seen[t.index()].insert(node.clone());
            }
            // Same seed, same game.
            assert_eq!(start(&r, sc, seed, None), s);
        }
        assert_eq!(seen[0].len(), 3, "{sc}: all three start planets drawn for team 1");
        assert_eq!(seen[1].len(), 3, "{sc}: all three start planets drawn for team 2");
    }
}

fn custom(era: &str, random: bool, victory: CustomVictory, seed: u64) -> Result<gc_core::GameState, SetupError> {
    let r = rules();
    let setup = GameSetup {
        mode: SetupMode::Custom(CustomSetup { era: era.into(), random_layout: random, victory }),
        controllers: None,
        seed,
    };
    new_game(&r, &setup).map(|g| g.0)
}

#[test]
fn custom_random_layout() {
    // Section 8: start planets kept, the other 7 shuffled and split ceil(2i/n): 3 to team 1, 4 to team 2.
    let r = rules();
    for era in ["cw", "gcw"] {
        let e = r.era(era).unwrap();
        let mut layouts = BTreeSet::new();
        for seed in 0..40 {
            let s = custom(era, true, CustomVictory::Planets, seed).unwrap();
            assert!(s.fleets.is_empty(), "no starting fleets in custom games");
            assert_eq!(s.owners.len(), 13);
            for t in Team::BOTH {
                for p in &e.start_planets[t.index()] {
                    assert_eq!(s.owner(p), Some(Owner::Team(t)));
                }
            }
            assert_eq!((s.planet_count(Team::One), s.planet_count(Team::Two)), (6, 7));
            layouts.insert(format!("{:?}", s.owners));
        }
        assert!(layouts.len() > 20, "{era}: the shuffle varies with the seed");
    }
    // The split itself, on a known RNG.
    let e = r.era("cw").unwrap();
    assert_eq!(random_layout(e, &mut Rng::new(5)), random_layout(e, &mut Rng::new(5)));
}

#[test]
fn custom_fixed_layout_is_the_hot_seat_layout() {
    let r = rules();
    for era in ["cw", "gcw"] {
        let s = custom(era, false, CustomVictory::Planets, 9).unwrap();
        let expect: Vec<(String, Owner)> =
            r.scenarios[era].ownership.iter().map(|(p, &t)| (p.clone(), Owner::Team(t))).collect();
        let got: Vec<(String, Owner)> = s.owners.clone().into_iter().collect();
        assert_eq!(got, expect, "{era}");
    }
}

#[test]
fn custom_victory_options_and_ranges() {
    // Section 8: turns 5..100 (default 10), credits 40..1000 step 10 (default 200).
    assert_eq!(gc_core::setup::CUSTOM_TURNS_DEFAULT, 10);
    assert_eq!(gc_core::setup::CUSTOM_CREDITS_DEFAULT, 200);
    assert_eq!(
        CustomSetup::default(),
        CustomSetup { era: "cw".into(), random_layout: true, victory: CustomVictory::Planets }
    );
    let kind = |v| custom("cw", false, v, 1).map(|s| s.victory.kind);
    assert_eq!(kind(CustomVictory::Planets), Ok(VictoryKind::Planets));
    assert_eq!(kind(CustomVictory::BaseCapture), Ok(VictoryKind::BaseCapture));
    assert_eq!(kind(CustomVictory::Turns(5)), Ok(VictoryKind::Turns(5)));
    assert_eq!(kind(CustomVictory::Turns(100)), Ok(VictoryKind::Turns(100)));
    assert_eq!(kind(CustomVictory::Turns(4)), Err(SetupError::TurnLimitOutOfRange(4)));
    assert_eq!(kind(CustomVictory::Turns(101)), Err(SetupError::TurnLimitOutOfRange(101)));
    assert_eq!(kind(CustomVictory::Credits(40)), Ok(VictoryKind::Credits(40)));
    assert_eq!(kind(CustomVictory::Credits(1000)), Ok(VictoryKind::Credits(1000)));
    assert_eq!(kind(CustomVictory::Credits(30)), Err(SetupError::CreditLimitOutOfRange(30)));
    assert_eq!(kind(CustomVictory::Credits(1010)), Err(SetupError::CreditLimitOutOfRange(1010)));
    assert_eq!(kind(CustomVictory::Credits(45)), Err(SetupError::CreditLimitOutOfRange(45)));
}

#[test]
fn setup_errors() {
    let r = rules();
    let bad = |mode| new_game(&r, &GameSetup { mode, controllers: None, seed: 0 }).map(|_| ());
    assert_eq!(bad(SetupMode::Scenario("custom".into())), Err(SetupError::UnknownScenario("custom".into())));
    assert_eq!(
        bad(SetupMode::Custom(CustomSetup { era: "xyz".into(), ..CustomSetup::default() })),
        Err(SetupError::UnknownEra("xyz".into()))
    );
    let mut broken = r.clone();
    broken.bonuses[0].hints[0].0 = "[abc".into();
    assert!(matches!(
        new_game(&broken, &GameSetup { mode: SetupMode::Scenario("rep".into()), controllers: None, seed: 0 }),
        Err(SetupError::BadRules(_))
    ));
}

#[test]
fn bonus_slot_count_is_bounded() {
    // `bonus_slots` comes from a user-editable rules JSON: a huge value is refused,
    // not a capacity-overflow panic or billions of slots to walk.
    let r = rules();
    let rep = GameSetup { mode: SetupMode::Scenario("rep".into()), controllers: None, seed: 0 };
    for n in [MAX_BONUS_SLOTS + 1, 1_000_000_000, usize::MAX] {
        let mut big = r.clone();
        big.bonus_slots = n;
        let json = serde_json::to_string(&big).unwrap();
        let big: gc_core::Rules = serde_json::from_str(&json).unwrap();
        let res = std::panic::catch_unwind(|| new_game(&big, &rep).map(|_| ()));
        assert!(matches!(res, Ok(Err(SetupError::BadRules(_)))), "{n} slots: {res:?}");
    }
    let mut most = r.clone();
    most.bonus_slots = MAX_BONUS_SLOTS;
    let s = new_game(&most, &rep).unwrap().0;
    assert_eq!(s.bonus_slots[0].len(), MAX_BONUS_SLOTS);
}

#[test]
fn state_round_trips_through_json() {
    let r = rules();
    let s = start(&r, "imp", 11, None);
    let json = serde_json::to_string(&s).unwrap();
    let back: gc_core::GameState = serde_json::from_str(&json).unwrap();
    assert_eq!(back, s);
}
