//! Properties of the AI's actions (docs/gc-rules.md section 9): always
//! legal, in the original's order within a half-turn, reproducible, and
//! unaffected by a save and load in the middle of a half-turn.

mod common;

use common::rules;
use gc_core::ai::{next_action, plan_half_turn, try_next_action};
use gc_core::{
    Action, Controller, CustomSetup, CustomVictory, FleetSlot, GameSetup, GameState, Owner, Phase, Rng, Rules,
    SetupMode, Team, apply, legal_actions, new_game, validate,
};

fn modes() -> Vec<SetupMode> {
    let mut v: Vec<SetupMode> =
        ["rep", "cis", "all", "imp", "cw", "gcw"].into_iter().map(|s| SetupMode::Scenario(s.into())).collect();
    v.push(SetupMode::Custom(CustomSetup::default()));
    v.push(SetupMode::Custom(CustomSetup {
        era: "gcw".into(),
        random_layout: false,
        victory: CustomVictory::Turns(5),
    }));
    v.push(SetupMode::Custom(CustomSetup {
        era: "gcw".into(),
        random_layout: true,
        victory: CustomVictory::Credits(300),
    }));
    v
}

fn start(rules: &Rules, game: u64, controllers: [Controller; 2]) -> GameState {
    let modes = modes();
    let mode = modes[(game % modes.len() as u64) as usize].clone();
    new_game(rules, &GameSetup { mode, controllers: Some(controllers), seed: 0x1e6a1 + game }).unwrap().0
}

/// Asks the AI on a copy of `state` and checks its answer.
fn check_ai(rules: &Rules, state: &GameState) -> Option<Action> {
    let mut probe = state.clone();
    let action = next_action(rules, &mut probe);
    if state.is_over() {
        assert_eq!(action, None);
        return None;
    }
    let a = action.expect("an action while the game runs");
    assert!(validate(rules, &probe, &a).is_ok(), "illegal {a:?} in {:?}", state.phase);
    assert!(legal_actions(rules, &probe).contains(&a), "{a:?} not listed as legal");
    assert!(try_next_action(rules, &mut state.clone()).is_ok(), "the AI could not decide in {:?}", state.phase);
    let mut after = probe.clone();
    apply(rules, &mut after, a.clone()).unwrap();
    Some(a)
}

/// Scrambles the parts of a Command-phase state the AI reads, keeping the
/// engine's invariants (at most one fleet per team per node, neutral only
/// on bases, slots of the right length).
fn scramble(rules: &Rules, s: &mut GameState, rng: &mut Rng) {
    let era = rules.era(&s.era).unwrap().clone();
    s.phase = Phase::Command;
    s.active_team = if rng.below(2) == 0 { Team::One } else { Team::Two };
    s.credits = [rng.below(1500) as i32, rng.below(1500) as i32];
    for p in &era.planets {
        let o = match rng.below(9) {
            0 if era.bases.contains(&p.id) => Owner::Neutral,
            0..4 => Owner::Team(Team::One),
            _ => Owner::Team(Team::Two),
        };
        s.owners.insert(p.id.clone(), o);
    }
    s.fleets.clear();
    let nodes: Vec<&String> = era.lanes.keys().collect();
    for team in Team::BOTH {
        for _ in 0..rng.below(5) {
            let n = nodes[rng.index(nodes.len())].clone();
            let slot = match s.fleets.get(&n) {
                None => FleetSlot::Team(team),
                Some(FleetSlot::Team(t)) if *t != team => FleetSlot::Contested,
                Some(other) => *other,
            };
            s.fleets.insert(n, slot);
        }
    }
    for team in Team::BOTH {
        for u in &rules.units {
            if u.cost > 0 && rng.below(3) == 0 {
                s.units[team.index()].insert(u.id.clone());
            }
        }
        for slot in s.bonus_slots[team.index()].iter_mut() {
            *slot = (rng.below(2) == 0).then(|| rules.bonuses[rng.index(rules.bonuses.len())].id.clone());
        }
        if rng.below(4) == 0 {
            s.researched[team.index()].clear();
        }
    }
    s.recent_planets = (0..rng.below(4)).map(|_| era.planets[rng.index(era.planets.len())].id.clone()).collect();
    s.victory.planet_limit = None;
}

#[test]
fn next_action_is_always_legal() {
    let rules = rules();
    let mut checked = 0;
    for game in 0..40u64 {
        let controllers = match game % 3 {
            0 => [Controller::Ai; 2],
            1 => [Controller::Human, Controller::Ai],
            _ => [Controller::Ai, Controller::Human],
        };
        let mut s = start(&rules, game, controllers);
        let mut chooser = Rng::new(game);
        for _ in 0..300 {
            if s.is_over() {
                break;
            }
            let ai = check_ai(&rules, &s);
            checked += 1;
            // Mostly follow the AI, sometimes a random legal action, so that
            // the AI also meets states it would not have made itself.
            let action = if chooser.below(4) == 0 {
                let legal = legal_actions(&rules, &s);
                legal[chooser.index(legal.len())].clone()
            } else {
                let a = next_action(&rules, &mut s).unwrap();
                assert_eq!(Some(&a), ai.as_ref(), "the AI must answer the same on a copy");
                a
            };
            apply(&rules, &mut s, action).unwrap();
        }
        // Scrambled Command-phase states.
        for _ in 0..30 {
            let mut t = s.clone();
            scramble(&rules, &mut t, &mut chooser);
            check_ai(&rules, &t);
            // Play the scrambled half-turn out with the AI.
            for _ in 0..12 {
                if t.is_over() {
                    break;
                }
                check_ai(&rules, &t);
                let a = next_action(&rules, &mut t).unwrap();
                apply(&rules, &mut t, a).unwrap();
                checked += 1;
            }
        }
    }
    assert!(checked > 10_000, "only {checked} states checked");
}

#[test]
fn every_phase_has_its_answer() {
    let rules = rules();
    let mut s = start(&rules, 0, [Controller::Ai; 2]);
    // Fixed answers outside the Command phase.
    let node = s.fleets.keys().next().unwrap().clone();
    s.phase = Phase::Summary;
    assert_eq!(next_action(&rules, &mut s), Some(Action::EndTurn));
    let last_move = gc_core::MoveRecord { team: s.active_team, from: node.clone(), to: node.clone(), turn: s.turn };
    s.phase = Phase::Moved { last_move };
    assert_eq!(next_action(&rules, &mut s), Some(Action::EndTurn));
    let enemy_planet =
        s.owners.iter().find(|(_, o)| **o == Owner::Team(s.active_team.other())).map(|(p, _)| p.clone()).unwrap();
    s.phase = Phase::BattlePending { node: enemy_planet.clone(), undo: None };
    assert_eq!(next_action(&rules, &mut s), Some(Action::StartBattle));
    let mission = rules.era(&s.era).unwrap().planet(&enemy_planet).unwrap().missions["con"][0].clone();
    s.phase = Phase::Battle { node: enemy_planet.clone(), kind: gc_core::BattleKind::Ground, mission: mission.clone() };
    assert_eq!(next_action(&rules, &mut s), Some(Action::AutoResolve));
    // A card screen the engine left to the AI: the original draw, always legal.
    s.bonus_slots[s.active_team.index()] = vec![Some("leadership".into()), None, Some("espionage".into())];
    let mut played = 0;
    for i in 0..200 {
        let mut t = s.clone();
        t.rng = Rng::new(i);
        t.phase = Phase::BonusCard {
            node: enemy_planet.clone(),
            kind: gc_core::BattleKind::Ground,
            mission: mission.clone(),
            defending: false,
        };
        let a = check_ai(&rules, &t).unwrap();
        played += usize::from(matches!(a, Action::PlayBonus { .. }));
    }
    assert!(played > 0 && played < 200);
    s.phase = Phase::GameOver { winner: Team::One };
    assert_eq!(next_action(&rules, &mut s), None);
}

#[test]
fn battle_results_listed_only_when_apply_accepts_them() {
    // A hand-edited save: an owner entry for a planet the era lacks. A ground
    // result walks every owned planet (income), so apply refuses it; legal_actions
    // must not list it. A space result does not read the owners.
    let rules = rules();
    let mut s = new_game(
        &rules,
        &GameSetup { mode: SetupMode::Scenario("cw".into()), controllers: Some([Controller::Human; 2]), seed: 1 },
    )
    .unwrap()
    .0;
    let enemy = Owner::Team(s.active_team.other());
    let node = s.owners.iter().find(|(_, o)| **o == enemy).map(|(p, _)| p.clone()).unwrap();
    let mission = rules.era(&s.era).unwrap().planet(&node).unwrap().missions["con"][0].clone();
    s.phase = Phase::Battle { node: node.clone(), kind: gc_core::BattleKind::Ground, mission };
    let applies = |s: &GameState, a: &Action| apply(&rules, &mut s.clone(), a.clone()).is_ok();
    // A neutral entry is not counted for income: still fine.
    s.owners.insert("zzz".into(), Owner::Neutral);
    let legal = legal_actions(&rules, &s);
    assert_eq!(legal.len(), 3, "{legal:?}");
    assert!(legal.iter().all(|a| applies(&s, a)));
    s.owners.insert("zzz".into(), enemy);
    let legal = legal_actions(&rules, &s);
    assert!(legal.is_empty(), "{legal:?}");
    assert!(!applies(&s, &Action::AutoResolve));
    assert!(validate(&rules, &s, &Action::ResolveBattle { winner: Team::One }).is_err());
    // A ground battle on a node that is not a planet.
    let star = rules.era(&s.era).unwrap().lanes.keys().find(|n| n.starts_with("star")).unwrap().clone();
    s.owners.remove("zzz");
    s.phase = Phase::Battle { node: star.clone(), kind: gc_core::BattleKind::Ground, mission: "x".into() };
    assert!(!applies(&s, &Action::AutoResolve));
    assert_eq!(legal_actions(&rules, &s), vec![]);
    // A space battle there is fine.
    s.owners.insert("zzz".into(), enemy);
    s.fleets.insert(star.clone(), FleetSlot::Contested);
    s.phase = Phase::Battle { node: star, kind: gc_core::BattleKind::Space, mission: "x".into() };
    let legal = legal_actions(&rules, &s);
    assert_eq!(legal.len(), 3, "{legal:?}");
    assert!(legal.iter().all(|a| applies(&s, a)));
}

/// One AI half-turn's actions, from its Command phase to `EndTurn`.
fn half_turn(rules: &Rules, s: &mut GameState) -> Vec<Action> {
    let team = s.active_team;
    let mut out = Vec::new();
    while !s.is_over() && s.active_team == team {
        let a = next_action(rules, s).unwrap();
        apply(rules, s, a.clone()).unwrap();
        out.push(a);
    }
    out
}

fn is_purchase(a: &Action) -> bool {
    matches!(a, Action::BuyUnit { .. } | Action::SlotBonus { .. } | Action::ResearchBonus { .. })
}

#[test]
fn half_turn_follows_the_original_order() {
    let rules = rules();
    let (mut turns, mut purchases, mut builds, mut moves, mut battles) = (0, 0, 0, 0, 0);
    for game in 0..24u64 {
        let mut s = start(&rules, game, [Controller::Ai; 2]);
        for _ in 0..60 {
            if s.is_over() {
                break;
            }
            let before = s.clone();
            let team = before.active_team;
            // What the original would do at `ai: Enter`, with the same draws.
            let plan = plan_half_turn(&rules, &before, &mut before.rng.clone()).unwrap();
            let actions = half_turn(&rules, &mut s);
            turns += 1;

            // The Command-phase part is exactly the plan, in its order:
            // at most one purchase, then at most one build, then the move or the end.
            let planned = plan.actions();
            assert_eq!(&actions[..planned.len()], &planned[..], "game {game} turn {}", before.turn);
            let mut rest = actions[planned.len()..].iter();
            match planned.last().unwrap() {
                Action::EndTurn => assert_eq!(rest.next(), None),
                Action::MoveFleet { .. } => {
                    moves += 1;
                    // Then the battle screens (always accepted) or the summary.
                    for a in rest.by_ref() {
                        assert!(
                            matches!(a, Action::StartBattle | Action::AutoResolve | Action::EndTurn),
                            "unexpected {a:?} after the move"
                        );
                        battles += usize::from(*a == Action::StartBattle);
                    }
                }
                other => panic!("plan ends with {other:?}"),
            }
            purchases += planned.iter().filter(|a| is_purchase(a)).count();
            builds += planned.iter().filter(|a| matches!(a, Action::BuildFleet { .. })).count();

            // A purchase whenever anything is affordable.
            let options = gc_core::ai::choice::purchase_options(&rules, &before, team);
            assert_eq!(plan.purchase.is_some(), !options.units.is_empty() || !options.bonuses.is_empty());
            // A move whenever the team has one once its purchase and build are done.
            let mut built = before.clone();
            for a in &planned[..planned.len() - 1] {
                apply(&rules, &mut built, a.clone()).unwrap();
            }
            let has_move = legal_actions(&rules, &built).iter().any(|a| matches!(a, Action::MoveFleet { .. }));
            assert_eq!(plan.finish.is_some(), has_move, "game {game} turn {}", before.turn);
        }
    }
    eprintln!("{turns} AI half-turns: {purchases} purchases, {builds} builds, {moves} moves, {battles} battles");
    assert!(purchases > 0 && builds > 0 && moves > 0 && battles > 0);
}

#[test]
fn ai_games_are_reproducible_and_survive_save_load() {
    let rules = rules();
    for game in 0..6u64 {
        let initial = start(&rules, game, [Controller::Ai; 2]);
        let run = |mut s: GameState, steps: usize| {
            let mut log = Vec::new();
            for _ in 0..steps {
                if s.is_over() {
                    break;
                }
                let a = next_action(&rules, &mut s).unwrap();
                apply(&rules, &mut s, a.clone()).unwrap();
                log.push(a);
            }
            (s, log)
        };
        const STEPS: usize = 300;
        let (a, log_a) = run(initial.clone(), STEPS);
        let (b, log_b) = run(initial.clone(), STEPS);
        assert_eq!(a, b, "game {game} not reproducible");
        assert_eq!(log_a, log_b);

        // Save after each of the first 80 actions and continue from the
        // loaded copy: the same game, also in the middle of a half-turn plan.
        let mut s = initial.clone();
        for step in 0..80 {
            if s.is_over() {
                break;
            }
            let json = serde_json::to_string(&s).unwrap();
            let loaded: GameState = serde_json::from_str(&json).unwrap();
            let (c, log_c) = run(loaded, STEPS - step);
            assert_eq!(c, a, "game {game}: reload at step {step} diverged");
            assert_eq!(log_c, log_a[step..], "game {game}: actions after reload at step {step}");
            let act = next_action(&rules, &mut s).unwrap();
            apply(&rules, &mut s, act).unwrap();
        }
    }
}

#[test]
fn the_stored_plan_continues_unless_stale() {
    let rules = rules();
    let mut found = 0;
    for game in 0..40u64 {
        let mut s = start(&rules, game, [Controller::Ai; 2]);
        for _ in 0..200 {
            if s.is_over() || s.phase != Phase::Command {
                let Some(a) = next_action(&rules, &mut s) else { break };
                apply(&rules, &mut s, a).unwrap();
                continue;
            }
            let a = next_action(&rules, &mut s).unwrap();
            apply(&rules, &mut s, a.clone()).unwrap();
            if is_purchase(&a) && s.phase == Phase::Command {
                found += 1;
                // Mid-plan: the next action is the stored one.
                let plan = s.ai_plan.clone().expect("a purchase leaves the build or move pending");
                assert_eq!(plan.turn, s.turn);
                assert_eq!(check_ai(&rules, &s).unwrap(), plan.remaining[0], "the plan continues");

                // A plan left over from another half-turn is ignored and the AI plans afresh.
                let mut stale = s.clone();
                stale.ai_plan.as_mut().unwrap().turn -= 1;
                let mut fresh = stale.clone();
                fresh.ai_plan = None;
                let expect = plan_half_turn(&rules, &fresh, &mut fresh.rng.clone()).unwrap().actions()[0].clone();
                assert_eq!(check_ai(&rules, &stale).unwrap(), expect, "a stale plan is replaced");
            }
        }
    }
    assert!(found > 10, "only {found} mid-plan states");
}
