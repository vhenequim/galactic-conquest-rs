//! The AI's weights on a small hand-built map, against values worked out by
//! hand from `ai: CalculateWeights`, `CalculatePurchaseItem`,
//! `CalculateBuildFleet` and `CalculateMoveFleet` (docs/gc-rules.md section 9).
//!
//! The map is a line of five nodes, `d - a - s - b - c`:
//!
//! | node | owner | value (victory/defeat/turn) | fleet |
//! |---|---|---|---|
//! | d | team 1 | 50/20/3 | |
//! | a | team 1 (base) | 100/35/10 | team 1 |
//! | s | deep space | | team 2 |
//! | b | team 2 | 50/20/3 | |
//! | c | team 2 (base) | 60/20/3, newest in `recentPlanets` | |
//!
//! With the game's tuning (turncount 5, fleetscore 15, enemyvaluescale 0.5,
//! threatscale 0.5, aggression 1) and space value 30/10, for team 1:
//!
//! * Planet terms: `0.5 * (victory + 5 * turn) + 0.5 * (defeat - 15)`:
//!   d 35, a 85, b 35, c 40. The fleet on a makes it
//!   `0.5 * (30 + 7.5 + 85) + 0.5 * (10 - 15) = 58.75`; c, newest recent
//!   planet, is scaled by `2^(1 - 4)` to 5.
//! * Spread, halving per lane. Own side: from a (58.75) and d (35):
//!   d 64.375, a 76.25, s 38.125, b 19.0625, c 9.53125. Enemy side: from b
//!   (35) and c (5): d 4.6875, a 9.375, s 18.75, b 37.5, c 22.5.
//! * Threats: own fleet on a, `0.5 * 9.375 = 4.6875` spread on the own side;
//!   enemy fleet on s, `0.5 * 38.125 = 19.0625` spread on the enemy side.
//! * Final enemy side, the planet values: d 9.453125, a 18.90625,
//!   s 37.8125, b 47.03125, c 27.265625. Own side: d 66.71875, a 80.9375,
//!   s 40.46875, b 20.234375, c 10.1171875.

mod common;

use std::collections::BTreeMap;

use gc_core::ai::choice::{
    BuildOptions, build_options, choose_build, choose_move, choose_purchase, move_options, purchase_options,
};
use gc_core::ai::weights::{ENEMY, Falloff, OWN, fleet_value, planet_base_value};
use gc_core::ai::{calculate_weights, spread_weight};
use gc_core::rules::{BattleValue, Era, FleetSetup, Planet, PlanetValue, Scenario};
use gc_core::{Action, Controller, GameSetup, GameState, Rng, Rules, SetupMode, Team, new_game};

const EPS: f64 = 1e-9;

fn planet(id: &str, victory: i32, defeat: i32, turn: i32) -> Planet {
    Planet {
        id: id.into(),
        missions: BTreeMap::from([("con".to_string(), vec![format!("{id}1c_con")])]),
        value: PlanetValue { victory, defeat, turn },
    }
}

/// The fixture's units, bonuses, costs and tuning on the five-node line map.
fn line_rules() -> Rules {
    let mut rules = common::rules();
    let lanes: BTreeMap<String, Vec<String>> =
        [("a", vec!["d", "s"]), ("b", vec!["s", "c"]), ("c", vec!["b"]), ("d", vec!["a"]), ("s", vec!["a", "b"])]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.into_iter().map(String::from).collect()))
            .collect();
    let era = Era {
        id: "line".into(),
        team_codes: ["rep".into(), "cis".into()],
        planets: vec![planet("a", 100, 35, 10), planet("b", 50, 20, 3), planet("c", 60, 20, 3), planet("d", 50, 20, 3)],
        lanes,
        space_missions: vec!["spa1c_ass".into()],
        space_value: BattleValue { victory: 30, defeat: 10 },
        bases: ["a".into(), "c".into()],
        start_planets: [vec!["a".into()], vec!["c".into()]],
        fleet_models: ["x".into(), "y".into()],
        hidden_entities: vec![],
    };
    let scenario = Scenario {
        id: "line".into(),
        era: "line".into(),
        human_teams: vec![],
        ownership: [("a", Team::One), ("d", Team::One), ("b", Team::Two), ("c", Team::Two)]
            .into_iter()
            .map(|(p, t)| (p.to_string(), t))
            .collect(),
        fleets: FleetSetup::Fixed(BTreeMap::from([("a".to_string(), Team::One), ("s".to_string(), Team::Two)])),
    };
    rules.eras = BTreeMap::from([("line".to_string(), era)]);
    rules.scenarios = BTreeMap::from([("line".to_string(), scenario)]);
    rules
}

fn line_state(rules: &Rules) -> GameState {
    let setup = GameSetup { mode: SetupMode::Scenario("line".into()), controllers: Some([Controller::Ai; 2]), seed: 1 };
    let mut s = new_game(rules, &setup).unwrap().0;
    s.recent_planets = vec!["c".into()];
    s.credits = [400, 100];
    s
}

fn close(actual: f64, expected: f64, what: &str) {
    assert!((actual - expected).abs() < EPS, "{what}: {actual} != {expected}");
}

#[test]
fn spread_halves_per_lane_and_matches_the_dense_table() {
    let rules = line_rules();
    let era = rules.era("line").unwrap();
    let from_a = spread_weight(era, "a");
    let expect = [("a", 1.0), ("d", 0.5), ("s", 0.5), ("b", 0.25), ("c", 0.125)];
    assert_eq!(from_a.len(), 5);
    for (n, w) in expect {
        assert_eq!(from_a[n], w, "falloff a -> {n}");
    }
    // The original's queue walk and the engine's breadth-first table agree
    // on every pair of both real eras.
    let fixture = common::rules();
    for era in fixture.eras.values().chain([era]) {
        let table = Falloff::new(era);
        for from in era.lanes.keys() {
            let walk = spread_weight(era, from);
            for to in era.lanes.keys() {
                assert_eq!(table.get(from, to), walk.get(to).copied().unwrap_or(0.0), "{} {from}->{to}", era.id);
            }
        }
    }
}

#[test]
fn planet_and_fleet_terms() {
    let rules = line_rules();
    let era = rules.era("line").unwrap();
    close(planet_base_value(&rules, 100.0, 35.0, 10.0), 85.0, "base 100/35/10");
    close(planet_base_value(&rules, 60.0, 20.0, 3.0), 40.0, "planet 60/20/3");
    close(planet_base_value(&rules, 50.0, 20.0, 3.0), 35.0, "planet 50/20/3");
    close(fleet_value(&rules, era, 85.0), 58.75, "fleet on 85");
    close(fleet_value(&rules, era, 0.0), 16.25, "fleet on a neutral base");
}

#[test]
fn weights_for_team_one() {
    let rules = line_rules();
    let era = rules.era("line").unwrap();
    let state = line_state(&rules);
    let w = calculate_weights(&rules, era, &state, Team::One).unwrap();
    let enemy = [("d", 9.453125), ("a", 18.90625), ("s", 37.8125), ("b", 47.03125), ("c", 27.265625)];
    let own = [("d", 66.71875), ("a", 80.9375), ("s", 40.46875), ("b", 20.234375), ("c", 10.1171875)];
    for ((n, e), (_, o)) in enemy.iter().zip(own) {
        close(w.defense[*n][ENEMY], *e, &format!("enemy side at {n}"));
        close(w.defense[*n][OWN], o, &format!("own side at {n}"));
        // aggression = 1: the value is the enemy side alone.
        close(w.value(n), *e, &format!("planetValue {n}"));
    }
}

#[test]
fn weights_for_team_two_mirror_team_one() {
    // Seen from team 2 every term changes side, so its values are team 1's own side.
    let rules = line_rules();
    let era = rules.era("line").unwrap();
    let state = line_state(&rules);
    let one = calculate_weights(&rules, era, &state, Team::One).unwrap();
    let two = calculate_weights(&rules, era, &state, Team::Two).unwrap();
    for n in ["a", "b", "c", "d", "s"] {
        close(two.defense[n][ENEMY], one.defense[n][OWN], n);
        close(two.defense[n][OWN], one.defense[n][ENEMY], n);
    }
    close(two.value("a"), 80.9375, "team 2 value of a");
}

#[test]
fn aggression_mixes_the_two_sides() {
    let mut rules = line_rules();
    rules.ai.aggression = 0.25;
    let era = rules.era("line").unwrap();
    let w = calculate_weights(&rules, era, &line_state(&rules), Team::One).unwrap();
    close(w.value("b"), 0.25 * 47.03125 + 0.75 * 20.234375, "mixed value of b");
}

#[test]
fn move_weights() {
    let rules = line_rules();
    let era = rules.era("line").unwrap();
    let state = line_state(&rules);
    let w = calculate_weights(&rules, era, &state, Team::One).unwrap();
    let moves = move_options(era, &state, Team::One, &w);
    // From a: to d (empty) and to s (enemy fleet), `2^(0.2 * (to - from))`.
    assert_eq!(moves.len(), 2);
    assert_eq!(moves[0].0, ("a".to_string(), "d".to_string()));
    close(moves[0].1, 2f64.powf(-1.890625), "a -> d");
    assert_eq!(moves[1].0, ("a".to_string(), "s".to_string()));
    close(moves[1].1, 2f64.powf(3.78125), "a -> s");

    let w2 = calculate_weights(&rules, era, &state, Team::Two).unwrap();
    let moves = move_options(era, &state, Team::Two, &w2);
    assert_eq!(moves.len(), 2);
    close(moves[0].1, 2f64.powf(0.2 * (80.9375 - 40.46875)), "s -> a");
    close(moves[1].1, 2f64.powf(0.2 * (20.234375 - 40.46875)), "s -> b");

    // The draw takes each move with probability weight / total, and some
    // move always (a bad one too).
    let w1 = calculate_weights(&rules, era, &state, Team::One).unwrap();
    let moves = move_options(era, &state, Team::One, &w1);
    let total: f64 = moves.iter().map(|m| m.1).sum();
    let mut to_d = 0;
    let mut rng = Rng::new(9);
    let n = 20_000;
    for _ in 0..n {
        let m = choose_move(&moves, &mut rng).unwrap();
        to_d += usize::from(m.1 == "d");
    }
    let p_d = moves[0].1 / total;
    assert!((to_d as f64 / n as f64 - p_d).abs() < 0.01, "a -> d taken {to_d} times, p = {p_d}");
    assert!(choose_move(&[], &mut rng).is_none());
}

#[test]
fn build_weights() {
    let rules = line_rules();
    let era = rules.era("line").unwrap();
    let state = line_state(&rules);
    let w = calculate_weights(&rules, era, &state, Team::One).unwrap();
    // Team 1: one fleet, so the next costs 100; only d has no fleet.
    // Pressure at d: 1 + 0.25 (enemy fleet on s, two lanes) - 0.5 (own fleet on a).
    let b = build_options(&rules, era, &state, Team::One, &w).unwrap();
    assert_eq!((b.cost, b.funds), (100, 400));
    assert_eq!(b.candidates.len(), 1);
    assert_eq!(b.candidates[0].0, "d");
    close(b.pressure[0], 0.75, "pressure at d");
    close(b.candidates[0].1, 2f64.powf(0.2 * 9.453125 + 2.0 * 0.75), "weight of d");
    close(b.draw_scale(), b.total() * 400.0 / 325.0, "draw scale");

    // Team 2 (100 credits, next fleet 100): b and c.
    let w2 = calculate_weights(&rules, era, &state, Team::Two).unwrap();
    let b2 = build_options(&rules, era, &state, Team::Two, &w2).unwrap();
    let names: Vec<&str> = b2.candidates.iter().map(|c| c.0.as_str()).collect();
    assert_eq!(names, ["b", "c"]);
    close(b2.pressure[0], 1.0 + 0.25 - 0.5, "pressure at b");
    close(b2.pressure[1], 1.0 + 0.125 - 0.25, "pressure at c");
    close(b2.candidates[0].1, 2f64.powf(0.2 * 20.234375 + 1.5), "weight of b");
    close(b2.candidates[1].1, 2f64.powf(0.2 * 10.1171875 + 1.75), "weight of c");
    // Build chance 1 - 0.75 * 100 / 100 = 0.25.
    close(b2.total() / b2.draw_scale(), 0.25, "build chance");

    // Too poor: no options at all.
    let mut poor = state.clone();
    poor.credits[1] = 99;
    assert!(build_options(&rules, era, &poor, Team::Two, &w2).is_none());
}

#[test]
fn build_chance_is_one_minus_three_quarters_of_the_price_share() {
    let options = BuildOptions {
        cost: 300,
        funds: 600,
        candidates: vec![("x".into(), 3.0), ("y".into(), 1.0)],
        pressure: vec![1.0, 1.0],
    };
    let mut rng = Rng::new(77);
    let (mut built, mut x) = (0, 0);
    let n = 20_000;
    for _ in 0..n {
        if let Some(p) = choose_build(&options, &mut rng) {
            built += 1;
            x += usize::from(p == "x");
        }
    }
    // 1 - 0.75 * 300 / 600 = 0.625; x gets 3/4 of those.
    let rate = built as f64 / n as f64;
    assert!((rate - 0.625).abs() < 0.015, "build rate {rate}");
    let share = x as f64 / built as f64;
    assert!((share - 0.75).abs() < 0.015, "x share {share}");
    // A free fleet is always built when there is a candidate.
    let free = BuildOptions { cost: 0, ..options };
    assert!((0..100).all(|_| choose_build(&free, &mut rng).is_some()));
}

#[test]
fn purchase_weights() {
    let rules = line_rules();
    let mut state = line_state(&rules);
    // Opponent owns a marine (80) and slotted leadership (80); team 1 owns an officer.
    state.units[1].insert("marine".into());
    state.bonus_slots[1][0] = Some("leadership".into());
    state.units[0].insert("officer".into());
    state.bonus_slots[0][1] = Some("adrenaline".into());
    let p = purchase_options(&rules, &state, Team::One);
    close(p.unit_scale, 180.0, "unit scale");
    let units: Vec<(String, f64)> = p
        .units
        .iter()
        .map(|(a, w)| match a {
            Action::BuyUnit { unit } => (unit.clone(), *w),
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    let expect = [("assault", 1.8), ("sniper", 1.8), ("engineer", 1.8), ("marine", 2.25), ("special", 1.0)];
    assert_eq!(units.len(), expect.len());
    for ((u, w), (eu, ew)) in units.iter().zip(expect) {
        assert_eq!(u, eu);
        close(*w, ew, u);
    }
    close(p.draw_scale(), 8.65, "draw scale counts units only");

    close(p.tech_scale.unwrap(), 120.0, "tech scale");
    assert_eq!(p.bonuses.len(), 9);
    for (a, w) in &p.bonuses {
        let Action::SlotBonus { bonus, slot } = a else { panic!("unexpected {a:?}") };
        assert_eq!(*slot, 0, "first empty slot");
        let price = rules.bonus(bonus).unwrap().apply_cost;
        close(*w, 120.0 / f64::from(price), bonus);
    }
}

#[test]
fn purchase_without_affordable_units_takes_the_first_card_of_the_order() {
    let rules = line_rules();
    let mut state = line_state(&rules);
    state.credits[0] = 50;
    let p = purchase_options(&rules, &state, Team::One);
    assert!(p.units.is_empty());
    assert_eq!(p.draw_scale(), 0.0);
    // Cards costing 20 or 40: six of them, each taken in about 1/6 of draws.
    assert_eq!(p.bonuses.len(), 6);
    let mut counts: BTreeMap<String, u32> = BTreeMap::new();
    let mut rng = Rng::new(3);
    for _ in 0..6000 {
        match choose_purchase(&p, &mut rng) {
            Some(Action::SlotBonus { bonus, slot: 0 }) => *counts.entry(bonus).or_default() += 1,
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(counts.len(), 6);
    for (b, c) in counts {
        assert!((800..1200).contains(&c), "{b} taken {c} times");
    }
}

#[test]
fn no_cards_without_an_empty_slot_and_nothing_when_broke() {
    let rules = line_rules();
    let mut state = line_state(&rules);
    state.bonus_slots[0] = vec![Some("adrenaline".into()); 3];
    let p = purchase_options(&rules, &state, Team::One);
    assert_eq!(p.tech_scale, None);
    assert!(p.bonuses.is_empty());
    assert!(!p.units.is_empty());
    state.credits[0] = 10;
    let p = purchase_options(&rules, &state, Team::One);
    assert!(choose_purchase(&p, &mut Rng::new(1)).is_none());
}

#[test]
fn research_is_bought_when_cards_start_unresearched() {
    let rules = line_rules();
    let mut state = line_state(&rules);
    state.researched[0].clear();
    let p = purchase_options(&rules, &state, Team::One);
    assert_eq!(p.bonuses.len(), 9);
    for (a, w) in &p.bonuses {
        assert!(matches!(a, Action::ResearchBonus { .. }), "{a:?}");
        close(*w, 40.0 / 100.0, "research weight");
    }
}
