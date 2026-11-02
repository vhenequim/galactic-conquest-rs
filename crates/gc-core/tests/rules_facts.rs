//! One test (or a few) per fact of docs/gc-rules.md that the engine
//! implements, citing the section. Maps and numbers come from the fixture.

mod common;

use std::collections::BTreeSet;

use common::*;
use gc_core::autoresolve::{BASE_DEFENCE, attacker_win_probability};
use gc_core::battle::{apply_battle_result, bonus_weight};
use gc_core::{
    Action, ActionError, BattleKind, Controller, CustomSetup, CustomVictory, Event, FleetSlot, GameSetup, Owner, Phase,
    Rng, SetupMode, Team, VictoryKind, apply, legal_actions, new_game,
};

use Team::{One, Two};

fn custom_fixed(rules: &gc_core::Rules) -> gc_core::GameState {
    let setup = GameSetup {
        mode: SetupMode::Custom(CustomSetup {
            era: "cw".into(),
            random_layout: false,
            victory: CustomVictory::Planets,
        }),
        controllers: Some(HUMANS),
        seed: 1,
    };
    new_game(rules, &setup).unwrap().0
}

fn resolved(events: &[Event]) -> (BattleKind, Team, [i32; 2], [i32; 2]) {
    events
        .iter()
        .find_map(|e| match e {
            Event::BattleResolved { kind, winner, battle_credits, planet_income, .. } => {
                Some((*kind, *winner, *battle_credits, *planet_income))
            }
            _ => None,
        })
        .expect("a BattleResolved event")
}

// ---- Section 3: economy -------------------------------------------------------

#[test]
fn ground_battle_credits_tatooine_example() {
    // Section 3: winning Tatooine (victory 50) with 7 planets incl. the base -> 50 + 6x3 + 10 = 78;
    // the loser with 6 incl. its base gets 20 + 5x3 + 10 = 45.
    let r = rules();
    let mut s = blank_cw(&r);
    set_owners(&r, &mut s, &["cor", "dag", "kam", "kas", "nab", "pol"]);
    put_fleet(&mut s, "kam", One);
    act(&r, &mut s, mv("kam", "tat"));
    assert!(matches!(&s.phase, Phase::BattlePending { node, undo: Some(_) } if node == "tat"));
    let ev = act(&r, &mut s, Action::StartBattle);
    assert!(ev.contains(&Event::BattleStarted {
        attacker: One,
        defender: Two,
        node: "tat".into(),
        kind: BattleKind::Ground,
        mission: "tat2c_con".into()
    }));
    // Neither side has a bonus slotted: straight to the battle.
    assert!(matches!(s.phase, Phase::Battle { .. }));
    let ev = act(&r, &mut s, Action::ResolveBattle { winner: One });
    assert_eq!(resolved(&ev), (BattleKind::Ground, One, [50, 20], [28, 25]));
    assert_eq!(s.credits, [100 + 78, 100 + 45]);
    assert_eq!(s.owner("tat"), Some(Owner::Team(One)));
    assert_eq!(s.phase, Phase::Summary);
}

#[test]
fn space_battle_credits_and_no_income() {
    // Section 3: space battle -> 30 / 10, no planet income. Section 6: loser fleet destroyed.
    let r = rules();
    let mut s = blank_cw(&r);
    put_fleet(&mut s, "kam", One);
    put_fleet(&mut s, "star12", Two);
    act(&r, &mut s, mv("kam", "star12"));
    assert_eq!(s.fleet("star12"), Some(FleetSlot::Contested));
    let ev = act(&r, &mut s, Action::StartBattle);
    let mission = s.launch_mission.clone().unwrap();
    assert!(r.era("cw").unwrap().space_missions.contains(&mission));
    assert!(ev.iter().any(|e| matches!(e, Event::BattleStarted { kind: BattleKind::Space, .. })));
    let ev = act(&r, &mut s, Action::ResolveBattle { winner: One });
    assert_eq!(resolved(&ev), (BattleKind::Space, One, [30, 10], [0, 0]));
    assert_eq!(s.credits, [130, 110]);
    assert_eq!(s.fleet("star12"), Some(FleetSlot::Team(One)));
    assert!(ev.contains(&Event::FleetDestroyed { team: Two, node: "star12".into() }));
    assert!(s.recent_planets.is_empty(), "star nodes are not recorded");
    assert_eq!(s.phase, Phase::Summary, "no ground battle on a star node");
}

#[test]
fn credits_are_not_earned_at_turn_start() {
    // Section 3: no script adds credits at turn start.
    let r = rules();
    let mut s = start(&r, "rep", 2, Some(HUMANS));
    for _ in 0..6 {
        act(&r, &mut s, Action::EndTurn);
    }
    assert_eq!(s.credits, [100, 100]);
    assert_eq!(s.turn, 7);
}

// ---- Section 4: purchases -----------------------------------------------------

#[test]
fn units_are_bought_once() {
    let r = rules();
    let mut s = start(&r, "rep", 1, None);
    let legal = legal_actions(&r, &s);
    let buyable: BTreeSet<String> = legal
        .iter()
        .filter_map(|a| match a {
            Action::BuyUnit { unit } => Some(unit.clone()),
            _ => None,
        })
        .collect();
    // 100 credits: assault, sniper, engineer (100) and marine (80); not officer/special (180);
    // soldier and pilot are owned from the start.
    assert_eq!(buyable, ["assault", "engineer", "marine", "sniper"].map(String::from).into());
    let ev = act(&r, &mut s, Action::BuyUnit { unit: "assault".into() });
    assert_eq!(ev, vec![Event::UnitBought { team: One, unit: "assault".into(), cost: 100 }]);
    assert_eq!(s.credits[0], 0);
    assert!(s.units[0].contains("assault"));
    assert_eq!(
        apply(&r, &mut s, Action::BuyUnit { unit: "assault".into() }),
        Err(ActionError::AlreadyOwned("assault".into()))
    );
    assert_eq!(
        apply(&r, &mut s, Action::BuyUnit { unit: "sniper".into() }),
        Err(ActionError::NotEnoughCredits { need: 100, have: 0 })
    );
    // `SpendResources` accepts cost == credits.
    s.credits[0] = 80;
    act(&r, &mut s, Action::BuyUnit { unit: "marine".into() });
    assert_eq!(s.credits[0], 0);
}

#[test]
fn bonus_slots_and_replacement() {
    // Section 4: every card starts researched, so only the apply cost is paid; a
    // filled slot is replaced (the old card is lost).
    let r = rules();
    let mut s = start(&r, "rep", 1, None);
    let ev = act(&r, &mut s, Action::SlotBonus { bonus: "adrenaline".into(), slot: 0 });
    assert_eq!(
        ev,
        vec![Event::BonusSlotted { team: One, bonus: "adrenaline".into(), slot: 0, cost: 20, replaced: None }]
    );
    assert_eq!(s.credits[0], 80);
    let ev = act(&r, &mut s, Action::SlotBonus { bonus: "leadership".into(), slot: 0 });
    assert_eq!(
        ev,
        vec![Event::BonusSlotted {
            team: One,
            bonus: "leadership".into(),
            slot: 0,
            cost: 80,
            replaced: Some("adrenaline".into())
        }]
    );
    assert_eq!(s.credits[0], 0);
    assert_eq!(s.bonus_slots[0], vec![Some("leadership".into()), None, None]);
    assert_eq!(
        apply(&r, &mut s, Action::SlotBonus { bonus: "leadership".into(), slot: 3 }),
        Err(ActionError::NoSuchSlot(3))
    );
}

#[test]
fn research_path_when_cards_start_unresearched() {
    // Section 4: `cost[false]` (100) is the research price of a card not yet owned.
    let mut r = rules();
    r.bonuses_start_researched = false;
    let mut s = start(&r, "rep", 1, None);
    assert!(s.researched[0].is_empty());
    assert_eq!(
        apply(&r, &mut s, Action::SlotBonus { bonus: "adrenaline".into(), slot: 0 }),
        Err(ActionError::NotResearched("adrenaline".into()))
    );
    act(&r, &mut s, Action::ResearchBonus { bonus: "adrenaline".into() });
    assert_eq!(s.credits[0], 0);
    assert!(s.researched[0].contains("adrenaline"));
    assert_eq!(
        apply(&r, &mut s, Action::ResearchBonus { bonus: "adrenaline".into() }),
        Err(ActionError::AlreadyResearched("adrenaline".into()))
    );
}

#[test]
fn bonus_weight_table() {
    // Section 4, "Effective weights in GC".
    let r = rules();
    let mut ground: Vec<(String, String)> = Vec::new();
    let mut space: Vec<String> = Vec::new();
    for e in r.eras.values() {
        for p in &e.planets {
            ground.push((p.id.clone(), p.missions["con"][0].clone()));
        }
        space.extend(e.space_missions.iter().cloned());
    }
    let w = |b: &str, m: &str| bonus_weight(r.bonus(b).unwrap(), m);
    for (planet, m) in &ground {
        let p = planet.as_str();
        assert_eq!(w("adrenaline", m), if p == "pol" { 1.0 } else { 2.0 }, "adrenaline {m}");
        let supply = if ["kam", "mus", "nab", "pol"].contains(&p) { 2.0 } else { 1.0 };
        assert_eq!(w("supply_cache", m), supply, "supply_cache {m}");
        assert_eq!(w("reinforcement", m), 3.0);
        assert_eq!(w("defense_grid", m), 3.0);
        assert_eq!(w("bacta_refinery", m), 3.0);
        assert_eq!(w("advanced_armor", m), 3.0);
        let espionage = match p {
            "geo" | "hot" | "kas" | "uta" => 2.0,
            "end" | "fel" | "nab" | "yav" => 1.0,
            _ => 0.0,
        };
        assert_eq!(w("espionage", m), espionage, "espionage {m}");
        assert_eq!(w("blaster_amplification", m), 3.0);
        assert_eq!(w("leadership", m), 3.0);
    }
    for m in &space {
        let expect = [
            ("adrenaline", 1.0),
            ("supply_cache", 1.0),
            ("reinforcement", 0.0),
            ("defense_grid", 2.0),
            ("bacta_refinery", 1.0),
            ("advanced_armor", 2.0),
            ("espionage", 3.0),
            ("blaster_amplification", 2.0),
            ("leadership", 0.0),
        ];
        for (b, x) in expect {
            assert_eq!(w(b, m), x, "{b} {m}");
        }
    }
}

/// A space battle at star12 (team 1 from kam, team 2 waiting), stopped at `BattlePending`.
fn space_battle_pending(r: &gc_core::Rules, controllers: [Controller; 2]) -> gc_core::GameState {
    let mut s = blank_cw(r);
    s.controllers = controllers;
    put_fleet(&mut s, "kam", One);
    put_fleet(&mut s, "star12", Two);
    act(r, &mut s, mv("kam", "star12"));
    s
}

#[test]
fn weight_zero_cards_cannot_be_played_by_a_human() {
    // Section 4: leadership has weight 0 in space; the human cannot select it.
    let r = rules();
    let mut s = space_battle_pending(&r, HUMANS);
    s.bonus_slots[0] = vec![Some("leadership".into()), Some("adrenaline".into()), None];
    act(&r, &mut s, Action::StartBattle);
    assert!(matches!(s.phase, Phase::BonusCard { defending: false, .. }));
    assert_eq!(legal_actions(&r, &s), vec![Action::PlayBonus { slot: 1 }, Action::SkipBonus]);
    assert_eq!(apply(&r, &mut s, Action::PlayBonus { slot: 0 }), Err(ActionError::CardNotPlayable(0)));
    assert_eq!(apply(&r, &mut s, Action::PlayBonus { slot: 2 }), Err(ActionError::EmptySlot(2)));
    let ev = act(&r, &mut s, Action::PlayBonus { slot: 1 });
    assert_eq!(ev[0], Event::BonusPlayed { team: One, bonus: "adrenaline".into(), slot: 1, weight: 1.0 });
    // The played card leaves its slot; the defender has none and is skipped.
    assert_eq!(s.bonus_slots[0], vec![Some("leadership".into()), None, None]);
    assert_eq!(s.active_bonus, [Some("adrenaline".into()), None]);
    assert!(ev.contains(&Event::BonusSkipped { team: Two }));
    assert!(matches!(s.phase, Phase::Battle { .. }));
    // `main: NextTurn` clears activeBonus.
    act(&r, &mut s, Action::ResolveBattle { winner: One });
    act(&r, &mut s, Action::EndTurn);
    assert_eq!(s.active_bonus, [None, None]);
    assert_eq!(s.launch_mission, None);
}

#[test]
fn attacker_then_defender_cards() {
    let r = rules();
    let mut s = space_battle_pending(&r, HUMANS);
    s.bonus_slots[0][0] = Some("espionage".into());
    s.bonus_slots[1][2] = Some("defense_grid".into());
    act(&r, &mut s, Action::StartBattle);
    assert_eq!(s.acting_team(), One);
    act(&r, &mut s, Action::SkipBonus);
    assert!(matches!(s.phase, Phase::BonusCard { defending: true, .. }));
    assert_eq!(s.acting_team(), Two);
    assert_eq!(legal_actions(&r, &s), vec![Action::PlayBonus { slot: 2 }, Action::SkipBonus]);
    act(&r, &mut s, Action::PlayBonus { slot: 2 });
    assert_eq!(s.active_bonus, [None, Some("defense_grid".into())]);
    assert_eq!(s.bonus_slots[0][0], Some("espionage".into()), "a skipped card stays slotted");
    assert!(matches!(s.phase, Phase::Battle { .. }));
}

#[test]
fn ai_card_draw_probabilities() {
    // Section 4: the AI plays card i with probability w_i / (2 + S), nothing with 2 / (2 + S).
    let r = rules();
    let base = space_battle_pending(&r, [Controller::Human, Controller::Ai]);
    let trials = 4000;
    let (mut armor, mut none) = (0, 0);
    for seed in 0..trials {
        let mut s = base.clone();
        s.rng = Rng::new(seed);
        // advanced_armor: weight 2 in space; reinforcement: weight 0 in space. S = 2.
        s.bonus_slots[1] = vec![Some("reinforcement".into()), Some("advanced_armor".into()), None];
        // The attacker has no card (skipped); the AI defender draws at once.
        let ev = act(&r, &mut s, Action::StartBattle);
        assert!(matches!(s.phase, Phase::Battle { .. }));
        match s.active_bonus[1].as_deref() {
            Some("advanced_armor") => armor += 1,
            None => {
                none += 1;
                assert!(ev.contains(&Event::BonusSkipped { team: Two }));
            }
            other => panic!("weight-0 card drawn: {other:?}"),
        }
    }
    let p = armor as f64 / trials as f64;
    assert!((p - 0.5).abs() < 0.03, "advanced_armor drawn {p}, expected 2 / (2 + 2)");
    assert_eq!(armor + none, trials);
}

#[test]
fn ai_attacker_draws_without_waiting() {
    let r = rules();
    let mut s = space_battle_pending(&r, [Controller::Ai, Controller::Ai]);
    s.bonus_slots[0][0] = Some("espionage".into());
    act(&r, &mut s, Action::StartBattle);
    assert!(matches!(s.phase, Phase::Battle { .. }), "both card screens ran automatically");
}

#[test]
fn fleet_cost_by_count() {
    // Section 4, fleets: price = fleet_costs[n] for n fleets owned; the first is free.
    let r = rules();
    let mut s = custom_fixed(&r);
    assert!(s.fleets.is_empty());
    let ev = act(&r, &mut s, Action::BuildFleet { node: "kam".into() });
    assert_eq!(ev, vec![Event::FleetBuilt { team: One, node: "kam".into(), cost: 0, contested: false }]);
    act(&r, &mut s, Action::BuildFleet { node: "cor".into() });
    assert_eq!(s.credits[0], 0);
    assert_eq!(
        apply(&r, &mut s, Action::BuildFleet { node: "nab".into() }),
        Err(ActionError::NotEnoughCredits { need: 200, have: 0 })
    );
    s.credits[0] = 1000;
    act(&r, &mut s, Action::BuildFleet { node: "nab".into() });
    assert_eq!(s.credits[0], 800);
    // Only on own planets, and not where an own fleet already is.
    assert_eq!(
        apply(&r, &mut s, Action::BuildFleet { node: "geo".into() }),
        Err(ActionError::NotOwnPlanet("geo".into()))
    );
    assert_eq!(
        apply(&r, &mut s, Action::BuildFleet { node: "kam".into() }),
        Err(ActionError::FleetAlreadyThere("kam".into()))
    );
    assert_eq!(
        apply(&r, &mut s, Action::BuildFleet { node: "star12".into() }),
        Err(ActionError::UnknownNode("star12".into()))
    );
}

#[test]
fn fleet_cost_list_end() {
    let mut r = rules();
    r.fleet_costs = vec![0];
    let mut s = custom_fixed(&r);
    act(&r, &mut s, Action::BuildFleet { node: "kam".into() });
    assert_eq!(apply(&r, &mut s, Action::BuildFleet { node: "cor".into() }), Err(ActionError::FleetLimit));
}

#[test]
fn building_under_an_enemy_fleet_contests_the_node() {
    // Section 4: `main: CreateFleet` sets planetFleet[p] = 0 when the enemy fleet is there.
    let r = rules();
    let mut s = custom_fixed(&r);
    put_fleet(&mut s, "kam", Two);
    let ev = act(&r, &mut s, Action::BuildFleet { node: "kam".into() });
    assert_eq!(ev, vec![Event::FleetBuilt { team: One, node: "kam".into(), cost: 0, contested: true }]);
    assert_eq!(s.fleet("kam"), Some(FleetSlot::Contested));
    assert_eq!(s.phase, Phase::Command, "building starts no battle");
    // `fleet: UpdateFleetCost` does not count contested fleets.
    assert_eq!(s.fleet_count(One), 0);
    assert_eq!(gc_core::fleet_cost(&r, &s, One), Some(0));
}

// ---- Section 5: turns, fleets and movement -----------------------------------

#[test]
fn moves_follow_lanes_once_per_turn_with_undo() {
    let r = rules();
    let mut s = start(&r, "cw", 1, None);
    assert_eq!(apply(&r, &mut s, mv("kam", "geo")), Err(ActionError::NoLane { from: "kam".into(), to: "geo".into() }));
    assert_eq!(apply(&r, &mut s, mv("geo", "tat")), Err(ActionError::NoFleet("geo".into())));
    let ev = act(&r, &mut s, mv("kam", "star12"));
    assert_eq!(ev, vec![Event::FleetMoved { team: One, from: "kam".into(), to: "star12".into() }]);
    assert!(matches!(s.phase, Phase::Moved { .. }));
    // After the move only ending the turn or undoing it is left.
    assert_eq!(legal_actions(&r, &s), vec![Action::EndTurn, Action::UndoMove]);
    assert!(matches!(
        apply(&r, &mut s, Action::BuyUnit { unit: "assault".into() }),
        Err(ActionError::WrongPhase { .. })
    ));
    let ev = act(&r, &mut s, Action::UndoMove);
    assert_eq!(ev, vec![Event::MoveUndone { team: One, from: "kam".into(), to: "star12".into() }]);
    assert_eq!(s.fleet("kam"), Some(FleetSlot::Team(One)));
    assert_eq!(s.fleet("star12"), None);
    assert_eq!(s.phase, Phase::Command);
    act(&r, &mut s, mv("kam", "star13"));
    act(&r, &mut s, Action::EndTurn);
    assert_eq!((s.turn, s.active_team, &s.phase), (2, Two, &Phase::Command));
    assert_eq!(s.fleet("star13"), Some(FleetSlot::Team(One)));
}

#[test]
fn no_move_onto_an_own_fleet() {
    let r = rules();
    let mut s = blank_cw(&r);
    put_fleet(&mut s, "kam", One);
    put_fleet(&mut s, "star12", One);
    assert_eq!(apply(&r, &mut s, mv("kam", "star12")), Err(ActionError::FleetAlreadyThere("star12".into())));
}

#[test]
fn moving_into_a_contested_node_starts_a_space_battle() {
    // Section 5: `fleet: IsValidMove` refuses only `planetFleet[to] == team`, so a
    // contested node (0) is a valid target; `main: MoveFleet` leaves it at 0 and
    // `fleet: AttemptMove` opens the battle screen. The AI offers the move too
    // (section 9, `ai: CalculateMoveFleet`).
    let r = rules();
    let mut s = blank_cw(&r);
    put_fleet(&mut s, "kam", One);
    s.fleets.insert("star12".into(), FleetSlot::Contested);
    let move_in = mv("kam", "star12");
    assert!(legal_actions(&r, &s).contains(&move_in));
    let era = r.era("cw").unwrap();
    let w = gc_core::ai::calculate_weights(&r, era, &s, One).unwrap();
    let options = gc_core::ai::choice::move_options(era, &s, One, &w);
    assert!(options.iter().any(|((from, to), _)| from == "kam" && to == "star12"), "{options:?}");
    act(&r, &mut s, move_in);
    assert_eq!(s.fleet("kam"), None);
    assert_eq!(s.fleet("star12"), Some(FleetSlot::Contested));
    assert!(matches!(&s.phase, Phase::BattlePending { node, .. } if node == "star12"));
    let ev = act(&r, &mut s, Action::StartBattle);
    assert!(ev.iter().any(|e| matches!(e, Event::BattleStarted { kind: BattleKind::Space, .. })));
}

#[test]
fn no_build_on_an_own_contested_planet() {
    // Engine deviation (section 4): the original's fleet screen charges the fleet price
    // for a build that changes nothing here (`main: CreateFleet` leaves 0 at 0); the
    // engine refuses it.
    let r = rules();
    let mut s = custom_fixed(&r);
    s.credits = [500, 500];
    s.fleets.insert("kam".into(), FleetSlot::Contested);
    assert_eq!(apply(&r, &mut s, Action::BuildFleet { node: "kam".into() }), Err(ActionError::Contested("kam".into())));
    assert!(!legal_actions(&r, &s).contains(&Action::BuildFleet { node: "kam".into() }));
}

#[test]
fn the_ai_cannot_undo() {
    let r = rules();
    let mut s = start(&r, "cw", 1, Some([Controller::Ai, Controller::Human]));
    act(&r, &mut s, mv("kam", "star12"));
    assert_eq!(legal_actions(&r, &s), vec![Action::EndTurn]);
    assert_eq!(apply(&r, &mut s, Action::UndoMove), Err(ActionError::UndoNotAllowed));
    // No back from the battle screen either (`battle: Enter`, allowBack needs a controller).
    let mut s = blank_cw(&r);
    s.controllers = [Controller::Ai, Controller::Human];
    s.owners.insert("tat".into(), Owner::Team(Two));
    put_fleet(&mut s, "kam", One);
    act(&r, &mut s, mv("kam", "tat"));
    assert_eq!(s.phase, Phase::BattlePending { node: "tat".into(), undo: None });
}

#[test]
fn battle_triggers() {
    // Section 5: a battle follows a move onto an enemy-owned node or into an enemy fleet.
    let r = rules();
    // Enemy planet without fleet: ground battle, which a human can back out of.
    let mut s = blank_cw(&r);
    s.owners.insert("tat".into(), Owner::Team(Two));
    put_fleet(&mut s, "kam", One);
    act(&r, &mut s, mv("kam", "tat"));
    assert!(matches!(&s.phase, Phase::BattlePending { node, undo: Some(_) } if node == "tat"));
    act(&r, &mut s, Action::UndoMove);
    assert_eq!(s.fleet("kam"), Some(FleetSlot::Team(One)));
    assert_eq!(s.fleet("tat"), None);
    // Own planet holding an enemy fleet: contested, space battle; undo restores the enemy alone.
    s.owners.insert("tat".into(), Owner::Team(One));
    put_fleet(&mut s, "tat", Two);
    act(&r, &mut s, mv("kam", "tat"));
    assert_eq!(s.fleet("tat"), Some(FleetSlot::Contested));
    act(&r, &mut s, Action::UndoMove);
    assert_eq!(s.fleet("tat"), Some(FleetSlot::Team(Two)));
    // Neutral planet (lost base): no battle.
    let mut s = blank_cw(&r);
    s.owners.insert("geo".into(), Owner::Neutral);
    put_fleet(&mut s, "tat", One);
    act(&r, &mut s, mv("tat", "geo"));
    assert!(matches!(s.phase, Phase::Moved { .. }));
}

// ---- Section 6: battles and results -------------------------------------------

#[test]
fn space_mission_is_picked_at_random() {
    // Section 2: one of the era's three space missions per space battle.
    let r = rules();
    let base = space_battle_pending(&r, HUMANS);
    let mut seen = BTreeSet::new();
    for seed in 0..60 {
        let mut s = base.clone();
        s.rng = Rng::new(seed);
        act(&r, &mut s, Action::StartBattle);
        seen.insert(s.launch_mission.clone().unwrap());
    }
    let all: BTreeSet<String> = r.era("cw").unwrap().space_missions.iter().cloned().collect();
    assert_eq!(seen, all);
}

#[test]
fn space_win_at_an_enemy_planet_chains_into_the_ground_battle() {
    // Section 6: `result: Input_Accept` pushes `ifs_freeform_battle` again; no back.
    let r = rules();
    let mut s = blank_cw(&r);
    s.owners.insert("tat".into(), Owner::Team(Two));
    put_fleet(&mut s, "tat", Two);
    put_fleet(&mut s, "kam", One);
    act(&r, &mut s, mv("kam", "tat"));
    act(&r, &mut s, Action::StartBattle);
    assert!(matches!(s.phase, Phase::Battle { kind: BattleKind::Space, .. }));
    act(&r, &mut s, Action::ResolveBattle { winner: One });
    assert_eq!(s.phase, Phase::BattlePending { node: "tat".into(), undo: None });
    assert_eq!(apply(&r, &mut s, Action::UndoMove), Err(ActionError::NothingToUndo));
    assert_eq!(legal_actions(&r, &s), vec![Action::StartBattle]);
    act(&r, &mut s, Action::StartBattle);
    assert_eq!(s.launch_mission.as_deref(), Some("tat2c_con"));
    act(&r, &mut s, Action::ResolveBattle { winner: One });
    assert_eq!(s.owner("tat"), Some(Owner::Team(One)));
    assert_eq!(s.phase, Phase::Summary);
}

#[test]
fn space_loss_ends_the_turn() {
    let r = rules();
    let mut s = blank_cw(&r);
    s.owners.insert("tat".into(), Owner::Team(Two));
    put_fleet(&mut s, "tat", Two);
    put_fleet(&mut s, "kam", One);
    act(&r, &mut s, mv("kam", "tat"));
    act(&r, &mut s, Action::StartBattle);
    let ev = act(&r, &mut s, Action::ResolveBattle { winner: Two });
    assert!(ev.contains(&Event::FleetDestroyed { team: One, node: "tat".into() }));
    assert_eq!(s.fleet("tat"), Some(FleetSlot::Team(Two)));
    assert_eq!(s.phase, Phase::Summary);
    assert_eq!(s.credits, [110, 130]);
}

#[test]
fn failed_invasion_destroys_the_attacking_fleet() {
    // Section 6: the loser's fleet at the node is destroyed, the attacker's too.
    let r = rules();
    let mut s = blank_cw(&r);
    s.owners.insert("tat".into(), Owner::Team(Two));
    put_fleet(&mut s, "kam", One);
    act(&r, &mut s, mv("kam", "tat"));
    act(&r, &mut s, Action::StartBattle);
    let ev = act(&r, &mut s, Action::ResolveBattle { winner: Two });
    assert!(ev.contains(&Event::FleetDestroyed { team: One, node: "tat".into() }));
    assert_eq!(s.fleet("tat"), None);
    assert_eq!(s.owner("tat"), Some(Owner::Team(Two)));
    assert!(!ev.iter().any(|e| matches!(e, Event::PlanetCaptured { .. })));
}

#[test]
fn captured_base_turns_neutral_for_good() {
    // Section 6: the loser's base becomes 0 (neutral) and nobody can own it again.
    let r = rules();
    let mut s = blank_cw(&r);
    put_fleet(&mut s, "tat", One);
    assert_eq!(s.owner("geo"), Some(Owner::Team(Two)));
    act(&r, &mut s, mv("tat", "geo"));
    act(&r, &mut s, Action::StartBattle);
    let ev = act(&r, &mut s, Action::ResolveBattle { winner: One });
    assert!(ev.contains(&Event::PlanetCaptured { node: "geo".into(), from: Owner::Team(Two), to: Owner::Neutral }));
    assert_eq!(s.owner("geo"), Some(Owner::Neutral));
    assert!(s.recent_planets.is_empty(), "a base that just turned neutral is not recorded");
    // Income: team 2 lost its 10-credit base; geo counts for nobody.
    let (_, _, battle, income) = resolved(&ev);
    assert_eq!(battle, [100, 35]);
    assert_eq!(income, [6 * 3 + 10, 5 * 3], "team 2 no longer earns from geo");
    act(&r, &mut s, Action::EndTurn);
    // Team 2 cannot build there and moving onto it starts no battle.
    assert_eq!(
        apply(&r, &mut s, Action::BuildFleet { node: "geo".into() }),
        Err(ActionError::NotOwnPlanet("geo".into()))
    );
    act(&r, &mut s, Action::EndTurn);
    assert_eq!(
        apply(&r, &mut s, Action::BuildFleet { node: "geo".into() }),
        Err(ActionError::NotOwnPlanet("geo".into()))
    );
}

#[test]
fn defending_a_base_keeps_it() {
    let r = rules();
    let mut s = blank_cw(&r);
    put_fleet(&mut s, "tat", One);
    act(&r, &mut s, mv("tat", "geo"));
    act(&r, &mut s, Action::StartBattle);
    act(&r, &mut s, Action::ResolveBattle { winner: Two });
    assert_eq!(s.owner("geo"), Some(Owner::Team(Two)));
    assert_eq!(s.recent_planets, vec!["geo".to_string()]);
}

#[test]
fn recent_planets_keeps_the_last_three_owned() {
    // Section 6: newest first, at most three, duplicates allowed, only owned nodes.
    let r = rules();
    let era = r.era("cw").unwrap();
    let mut s = blank_cw(&r);
    for p in ["tat", "kas", "nab", "pol", "pol"] {
        s.owners.insert(p.into(), Owner::Team(Two));
        put_fleet(&mut s, p, One);
        apply_battle_result(era, &mut s, p, One, false).unwrap();
    }
    assert_eq!(s.recent_planets, ["pol", "pol", "nab"]);
    s.fleets.insert("star05".into(), FleetSlot::Contested);
    apply_battle_result(era, &mut s, "star05", Two, false).unwrap();
    assert_eq!(s.recent_planets, ["pol", "pol", "nab"]);
}

#[test]
fn turn_change_resets_battle_state() {
    // Section 5: NextTurn: turnNumber + 1, other team, launchMission and activeBonus cleared.
    let r = rules();
    let mut s = space_battle_pending(&r, HUMANS);
    s.bonus_slots[0][0] = Some("espionage".into());
    act(&r, &mut s, Action::StartBattle);
    act(&r, &mut s, Action::PlayBonus { slot: 0 });
    act(&r, &mut s, Action::AutoResolve);
    assert!(s.launch_mission.is_some());
    act(&r, &mut s, Action::EndTurn);
    assert_eq!((s.turn, s.active_team), (2, Two));
    assert_eq!(s.launch_mission, None);
    assert_eq!(s.active_bonus, [None, None]);
}

// ---- Section 7: victory ----------------------------------------------------------

#[test]
fn planet_rule_first_check_needs_the_enemy_fleets_gone() {
    // Section 7: the first check counts the owned planets and also tests enemy fleets;
    // later checks only need count >= limit.
    let r = rules();
    let mut s = blank_cw(&r);
    set_owners(
        &r,
        &mut s,
        &["cor", "dag", "fel", "geo", "kam", "kas", "mus", "myg", "nab", "pol", "tat", "uta", "yav"],
    );
    put_fleet(&mut s, "star02", Two);
    act(&r, &mut s, Action::EndTurn);
    assert_eq!(s.victory.planet_limit, Some(13));
    assert_eq!(s.winner(), None, "team 2 still has a fleet");
    let ev = act(&r, &mut s, Action::EndTurn);
    assert_eq!(ev, vec![Event::GameOver { winner: One }]);
    assert_eq!(s.winner(), Some(One));
    assert!(legal_actions(&r, &s).is_empty());
    assert_eq!(apply(&r, &mut s, Action::EndTurn), Err(ActionError::GameOver));
}

#[test]
fn planet_rule_wins_at_once_without_enemy_fleets() {
    let r = rules();
    let mut s = blank_cw(&r);
    set_owners(
        &r,
        &mut s,
        &["cor", "dag", "fel", "geo", "kam", "kas", "mus", "myg", "nab", "pol", "tat", "uta", "yav"],
    );
    act(&r, &mut s, Action::EndTurn);
    assert_eq!(s.winner(), Some(One));
    assert_eq!(s.turn, 1, "no turn increment on victory");
}

#[test]
fn a_battle_reloads_the_victory_closure() {
    // Section 7: a fresh closure (limit nil) after every battle return.
    let r = rules();
    let mut s = space_battle_pending(&r, HUMANS);
    s.victory.planet_limit = Some(13);
    act(&r, &mut s, Action::StartBattle);
    act(&r, &mut s, Action::ResolveBattle { winner: Two });
    assert_eq!(s.victory.planet_limit, None);
}

#[test]
fn neutral_base_drops_out_of_the_planet_count() {
    let r = rules();
    let mut s = blank_cw(&r);
    set_owners(&r, &mut s, &["cor", "dag", "fel", "kam", "kas", "mus", "myg", "nab", "pol", "tat", "uta", "yav"]);
    s.owners.insert("geo".into(), Owner::Neutral);
    act(&r, &mut s, Action::EndTurn);
    assert_eq!(s.victory.planet_limit, Some(12));
    assert_eq!(s.winner(), Some(One));
}

#[test]
fn no_planet_win_while_the_enemy_owns_one() {
    let r = rules();
    let mut s = blank_cw(&r);
    set_owners(&r, &mut s, &["cor", "dag", "fel", "kam", "kas", "mus", "myg", "nab", "pol", "tat", "uta", "yav"]);
    for _ in 0..4 {
        act(&r, &mut s, Action::EndTurn);
    }
    assert_eq!(s.winner(), None);
}

#[test]
fn base_capture_rule() {
    let r = rules();
    let mut s = blank_cw(&r);
    s.victory.kind = VictoryKind::BaseCapture;
    act(&r, &mut s, Action::EndTurn);
    assert_eq!(s.winner(), None);
    let mut t = s.clone();
    t.owners.insert("kam".into(), Owner::Neutral);
    act(&r, &mut t, Action::EndTurn);
    assert_eq!(t.winner(), Some(Two), "team 1's base not held by team 1");
    s.owners.insert("geo".into(), Owner::Team(One));
    act(&r, &mut s, Action::EndTurn);
    assert_eq!(s.winner(), Some(One));
}

#[test]
fn turn_limit_rule() {
    // Section 7: once turnNumber >= 2n: more planets, then more credits, then the planet rule.
    let r = rules();
    let mut s = blank_cw(&r);
    s.victory.kind = VictoryKind::Turns(5);
    s.turn = 9;
    act(&r, &mut s, Action::EndTurn);
    assert_eq!(s.winner(), None);
    assert_eq!(s.turn, 10);
    let mut planets = s.clone();
    act(&r, &mut planets, Action::EndTurn);
    assert_eq!(planets.winner(), Some(One), "7 planets against 6");
    // Equal planets: credits decide.
    s.owners.insert("cor".into(), Owner::Neutral);
    assert_eq!((s.planet_count(One), s.planet_count(Two)), (6, 6));
    let mut credits = s.clone();
    credits.credits = [100, 150];
    act(&r, &mut credits, Action::EndTurn);
    assert_eq!(credits.winner(), Some(Two));
    // Full tie: the planet rule, which nobody meets.
    act(&r, &mut s, Action::EndTurn);
    assert_eq!(s.winner(), None);
}

#[test]
fn credit_limit_rule() {
    // Section 7: the first team (team 1 first) with credits >= n wins.
    let r = rules();
    let mut s = blank_cw(&r);
    s.victory.kind = VictoryKind::Credits(200);
    s.credits = [199, 199];
    act(&r, &mut s, Action::EndTurn);
    assert_eq!(s.winner(), None);
    let mut both = s.clone();
    both.credits = [200, 300];
    act(&r, &mut both, Action::EndTurn);
    assert_eq!(both.winner(), Some(One));
    s.credits = [100, 250];
    act(&r, &mut s, Action::EndTurn);
    assert_eq!(s.winner(), Some(Two));
}

// ---- Auto-resolve (engine model, not in the original) -------------------------

#[test]
fn auto_resolve_model() {
    let r = rules();
    let mut s = space_battle_pending(&r, HUMANS);
    assert_eq!(attacker_win_probability(&r, &s, "star12", BattleKind::Space, "spa3c_ass"), 0.5);
    s.active_bonus[0] = Some("espionage".into()); // weight 3 in space
    assert!((attacker_win_probability(&r, &s, "star12", BattleKind::Space, "spa3c_ass") - 0.62).abs() < 1e-9);
    s.active_bonus[1] = Some("adrenaline".into()); // weight 1
    assert!((attacker_win_probability(&r, &s, "star12", BattleKind::Space, "spa3c_ass") - 0.58).abs() < 1e-9);
    // Units count only on the ground; defending a base helps the defender.
    let mut g = blank_cw(&r);
    g.units[0].extend(["assault", "sniper", "engineer"].map(String::from));
    assert!((attacker_win_probability(&r, &g, "tat", BattleKind::Ground, "tat2c_con") - 0.56).abs() < 1e-9);
    assert!((attacker_win_probability(&r, &g, "tat", BattleKind::Space, "spa3c_ass") - 0.5).abs() < 1e-9);
    let p = attacker_win_probability(&r, &g, "geo", BattleKind::Ground, "geo1c_con");
    assert!((p - (0.56 - BASE_DEFENCE)).abs() < 1e-9);
    // The worst case for the attacker: no units against six, a weight-3 card against none, a base.
    // 0.5 - 0.12 - 0.12 - 0.10 = 0.16, inside the [0.1, 0.9] guard.
    g.units[1].extend(["assault", "sniper", "engineer", "marine", "officer", "special"].map(String::from));
    g.units[0].clear();
    g.active_bonus[1] = Some("leadership".into());
    assert!((attacker_win_probability(&r, &g, "geo", BattleKind::Ground, "geo1c_con") - 0.16).abs() < 1e-9);
}

#[test]
fn auto_resolve_is_seeded() {
    let r = rules();
    let base = space_battle_pending(&r, HUMANS);
    let mut wins = 0;
    for seed in 0..400 {
        let mut a = base.clone();
        a.rng = Rng::new(seed);
        act(&r, &mut a, Action::StartBattle);
        let mut b = a.clone();
        let ea = act(&r, &mut a, Action::AutoResolve);
        let eb = act(&r, &mut b, Action::AutoResolve);
        assert_eq!(ea, eb);
        assert!(matches!(ea[0], Event::BattleResolved { auto: true, .. }));
        if a.fleet("star12") == Some(FleetSlot::Team(One)) {
            wins += 1;
        }
    }
    assert!((150..250).contains(&wins), "coin flip: {wins} / 400");
}
