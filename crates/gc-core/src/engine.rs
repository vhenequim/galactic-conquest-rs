//! The action API: [`legal_actions`] lists what the acting team may do now,
//! [`apply`] does one action and returns its [`Event`]s.
//!
//! Turn structure (one half-turn of the active team, `main: NextTurn` to
//! `main: NextTurn`), with the screens it follows:
//!
//! 1. [`Phase::Command`] (`ifs_freeform_fleet` and its tabs): any number of
//!    unit purchases, bonus research and slotting, and fleet builds; then
//!    either one fleet move or [`Action::EndTurn`] without moving.
//! 2. A move onto an enemy planet, an enemy fleet or a contested node leads to
//!    [`Phase::BattlePending`] (`ifs_freeform_battle`); any other move to
//!    [`Phase::Moved`] (`ifs_freeform_summary`). A human can undo the move
//!    from both (`fleet: AttemptUndo`), back to `Command`, and move again.
//! 3. [`Action::StartBattle`] picks the mission and opens the bonus cards:
//!    attacker, then defender ([`Phase::BonusCard`]). AI sides draw their
//!    card automatically; a side with no slotted card is skipped.
//! 4. [`Phase::Battle`]: the caller reports the winner
//!    ([`Action::ResolveBattle`]) or lets the engine decide
//!    ([`Action::AutoResolve`]). The result is applied as
//!    `main: ApplyBattleResult` does; a space win at an enemy planet chains
//!    into its ground battle (back to `BattlePending`, no undo), otherwise
//!    [`Phase::Summary`].
//! 5. [`Action::EndTurn`] runs the victory check, then passes the turn.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::autoresolve;
use crate::battle::{
    UnknownPlanet, ai_pick_card, apply_battle_result, battle_kind, bonus_weight, check_battle_result, slotted_cards,
};
use crate::event::Event;
use crate::rules::{Era, NodeId, Rules, Team};
use crate::state::{BattleKind, Controller, FleetSlot, GameState, MoveRecord, Owner, Phase};
use crate::victory::check_victory;

/// Something a team can do.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Action {
    /// Buy a unit class for the rest of the game (`purchase_unit`).
    BuyUnit { unit: String },
    /// Research a bonus card at its research cost. Only needed when the
    /// rules do not start every card researched (`purchase_tech`).
    ResearchBonus { bonus: String },
    /// Put a researched card in a slot at its apply cost. A card already in
    /// the slot is discarded without refund (`purchase_tech: PromptReplace`).
    /// Paying and cancelling refunds in the original (`purchase_tech: Exit`),
    /// so it is not an action here.
    SlotBonus { bonus: String, slot: usize },
    /// Build a fleet on an own planet (`fleet: BuildFleet`). Refused on an own
    /// planet that is contested, where the original charges the price for a
    /// build that changes nothing.
    BuildFleet { node: NodeId },
    /// Move a fleet one lane (`fleet: AttemptMove`) to a node without the
    /// team's own fleet; a contested node is allowed. One move per half-turn.
    MoveFleet { from: NodeId, to: NodeId },
    /// Take back this half-turn's move (`fleet: AttemptUndo`); human only.
    UndoMove,
    /// End the half-turn (`summary: Input_Accept` -> `main: NextTurn`).
    EndTurn,
    /// Accept the battle (`battle: Input_Accept`, `battle_mode`).
    StartBattle,
    /// Play the card in `slot` (`battle_card: AcceptBonus`).
    PlayBonus { slot: usize },
    /// Play no card ("skip bonus").
    SkipBonus,
    /// The battle's winner, e.g. from the real game (`ScriptCB_GetLastBattleVictory`).
    ResolveBattle { winner: Team },
    /// Let the engine's model decide the battle (see [`crate::autoresolve`]).
    AutoResolve,
}

/// Why an action was refused. The state is unchanged when [`apply`] fails.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ActionError {
    #[error("the game is over")]
    GameOver,
    #[error("{action} is not possible during {phase}")]
    WrongPhase { action: &'static str, phase: &'static str },
    #[error("unknown unit {0:?}")]
    UnknownUnit(String),
    #[error("unknown bonus {0:?}")]
    UnknownBonus(String),
    #[error("unknown node {0:?}")]
    UnknownNode(String),
    #[error("not enough credits: need {need}, have {have}")]
    NotEnoughCredits { need: i32, have: i32 },
    #[error("unit {0:?} is already owned")]
    AlreadyOwned(String),
    #[error("bonus {0:?} is already researched")]
    AlreadyResearched(String),
    #[error("bonus {0:?} is not researched")]
    NotResearched(String),
    #[error("there is no bonus slot {0}")]
    NoSuchSlot(usize),
    #[error("bonus slot {0} is empty")]
    EmptySlot(usize),
    #[error("the card in slot {0} has weight 0 for this mission")]
    CardNotPlayable(usize),
    #[error("planet {0:?} is not owned by the acting team")]
    NotOwnPlanet(String),
    #[error("a fleet of the acting team is already at {0:?}")]
    FleetAlreadyThere(String),
    /// Building on an own contested planet (an engine deviation, see [`Action::BuildFleet`]).
    #[error("node {0:?} is contested")]
    Contested(String),
    #[error("no more fleets can be built (fleet cost list exhausted)")]
    FleetLimit,
    #[error("the acting team has no movable fleet at {0:?}")]
    NoFleet(String),
    #[error("no lane from {from:?} to {to:?}")]
    NoLane { from: String, to: String },
    #[error("there is no move to undo")]
    NothingToUndo,
    #[error("only a human player can undo a move")]
    UndoNotAllowed,
    #[error("rules data unusable: {0}")]
    BadRules(String),
}

fn phase_name(p: &Phase) -> &'static str {
    match p {
        Phase::Command => "Command",
        Phase::Moved { .. } => "Moved",
        Phase::BattlePending { .. } => "BattlePending",
        Phase::BonusCard { .. } => "BonusCard",
        Phase::Battle { .. } => "Battle",
        Phase::Summary => "Summary",
        Phase::GameOver { .. } => "GameOver",
    }
}

fn action_name(a: &Action) -> &'static str {
    match a {
        Action::BuyUnit { .. } => "BuyUnit",
        Action::ResearchBonus { .. } => "ResearchBonus",
        Action::SlotBonus { .. } => "SlotBonus",
        Action::BuildFleet { .. } => "BuildFleet",
        Action::MoveFleet { .. } => "MoveFleet",
        Action::UndoMove => "UndoMove",
        Action::EndTurn => "EndTurn",
        Action::StartBattle => "StartBattle",
        Action::PlayBonus { .. } => "PlayBonus",
        Action::SkipBonus => "SkipBonus",
        Action::ResolveBattle { .. } => "ResolveBattle",
        Action::AutoResolve => "AutoResolve",
    }
}

fn unknown_planet(e: UnknownPlanet) -> ActionError {
    ActionError::BadRules(format!("unknown planet {}", e.0))
}

fn era<'r>(rules: &'r Rules, state: &GameState) -> Result<&'r Era, ActionError> {
    rules.era(&state.era).ok_or_else(|| ActionError::BadRules(format!("unknown era {:?}", state.era)))
}

/// Price of the next fleet for `team` (`ifs_freeform_fleet_cost[n]`, `n` =
/// fleets it has outside contested nodes), `None` past the end of the list.
pub fn fleet_cost(rules: &Rules, state: &GameState, team: Team) -> Option<i32> {
    rules.fleet_costs.get(state.fleet_count(team)).copied()
}

/// Every action [`apply`] would accept now, in a stable order. Empty only
/// when the game is over.
pub fn legal_actions(rules: &Rules, state: &GameState) -> Vec<Action> {
    let Ok(era) = era(rules, state) else { return Vec::new() };
    let team = state.acting_team();
    let mut candidates = Vec::new();
    match &state.phase {
        Phase::Command => {
            candidates.extend(rules.units.iter().map(|u| Action::BuyUnit { unit: u.id.clone() }));
            candidates.extend(rules.bonuses.iter().map(|b| Action::ResearchBonus { bonus: b.id.clone() }));
            for b in &rules.bonuses {
                for slot in 0..state.bonus_slots[team.index()].len() {
                    candidates.push(Action::SlotBonus { bonus: b.id.clone(), slot });
                }
            }
            candidates.extend(era.planets.iter().map(|p| Action::BuildFleet { node: p.id.clone() }));
            for (node, f) in &state.fleets {
                if *f == FleetSlot::Team(team) {
                    for to in era.neighbours(node) {
                        candidates.push(Action::MoveFleet { from: node.clone(), to: to.clone() });
                    }
                }
            }
            candidates.push(Action::EndTurn);
        }
        Phase::Moved { .. } => candidates.extend([Action::EndTurn, Action::UndoMove]),
        Phase::BattlePending { .. } => candidates.extend([Action::StartBattle, Action::UndoMove]),
        Phase::BonusCard { .. } => {
            for slot in 0..state.bonus_slots[team.index()].len() {
                candidates.push(Action::PlayBonus { slot });
            }
            candidates.push(Action::SkipBonus);
        }
        Phase::Battle { .. } => candidates.extend([
            Action::ResolveBattle { winner: Team::One },
            Action::ResolveBattle { winner: Team::Two },
            Action::AutoResolve,
        ]),
        Phase::Summary => candidates.push(Action::EndTurn),
        Phase::GameOver { .. } => {}
    }
    candidates.retain(|a| validate(rules, state, a).is_ok());
    candidates
}

/// Checks `action` against the current state without changing it.
pub fn validate(rules: &Rules, state: &GameState, action: &Action) -> Result<(), ActionError> {
    if state.is_over() {
        return Err(ActionError::GameOver);
    }
    let era = era(rules, state)?;
    let team = state.acting_team();
    let wrong = || ActionError::WrongPhase { action: action_name(action), phase: phase_name(&state.phase) };
    let afford = |cost: i32| {
        let have = state.credits_of(team);
        if cost <= have { Ok(()) } else { Err(ActionError::NotEnoughCredits { need: cost, have }) }
    };
    let command = || if state.phase == Phase::Command { Ok(()) } else { Err(wrong()) };

    match action {
        Action::BuyUnit { unit } => {
            command()?;
            let u = rules.unit(unit).ok_or_else(|| ActionError::UnknownUnit(unit.clone()))?;
            if state.units[team.index()].contains(unit) {
                return Err(ActionError::AlreadyOwned(unit.clone()));
            }
            afford(u.cost)
        }
        Action::ResearchBonus { bonus } => {
            command()?;
            let b = rules.bonus(bonus).ok_or_else(|| ActionError::UnknownBonus(bonus.clone()))?;
            if state.researched[team.index()].contains(bonus) {
                return Err(ActionError::AlreadyResearched(bonus.clone()));
            }
            afford(b.research_cost)
        }
        Action::SlotBonus { bonus, slot } => {
            command()?;
            let b = rules.bonus(bonus).ok_or_else(|| ActionError::UnknownBonus(bonus.clone()))?;
            if !state.researched[team.index()].contains(bonus) {
                return Err(ActionError::NotResearched(bonus.clone()));
            }
            if *slot >= state.bonus_slots[team.index()].len() {
                return Err(ActionError::NoSuchSlot(*slot));
            }
            afford(b.apply_cost)
        }
        Action::BuildFleet { node } => {
            command()?;
            if !era.is_planet(node) {
                return Err(ActionError::UnknownNode(node.clone()));
            }
            if state.owner(node) != Some(Owner::Team(team)) {
                return Err(ActionError::NotOwnPlanet(node.clone()));
            }
            match state.fleet(node) {
                Some(FleetSlot::Team(t)) if t == team => return Err(ActionError::FleetAlreadyThere(node.clone())),
                // Deviation: the original's fleet screen charges `fleetCost` here and
                // `main: CreateFleet` changes nothing (0 stays 0); refused instead.
                Some(FleetSlot::Contested) => return Err(ActionError::Contested(node.clone())),
                _ => {}
            }
            afford(fleet_cost(rules, state, team).ok_or(ActionError::FleetLimit)?)
        }
        Action::MoveFleet { from, to } => {
            command()?;
            for n in [from, to] {
                if !era.lanes.contains_key(n) {
                    return Err(ActionError::UnknownNode(n.clone()));
                }
            }
            if state.fleet(from) != Some(FleetSlot::Team(team)) {
                return Err(ActionError::NoFleet(from.clone()));
            }
            if !era.neighbours(from).contains(to) {
                return Err(ActionError::NoLane { from: from.clone(), to: to.clone() });
            }
            // `fleet: IsValidMove` refuses only `planetFleet[to] == team`: a contested
            // node (0) is a valid target, and the move starts a space battle there.
            match state.fleet(to) {
                Some(FleetSlot::Team(t)) if t == team => Err(ActionError::FleetAlreadyThere(to.clone())),
                _ => Ok(()),
            }
        }
        Action::UndoMove => {
            let last = match &state.phase {
                Phase::Moved { last_move } => last_move,
                Phase::BattlePending { undo: Some(m), .. } => m,
                Phase::BattlePending { undo: None, .. } => return Err(ActionError::NothingToUndo),
                _ => return Err(wrong()),
            };
            if state.controller(team) != Controller::Human {
                return Err(ActionError::UndoNotAllowed);
            }
            if last.turn != state.turn || last.team != team {
                return Err(ActionError::NothingToUndo);
            }
            Ok(())
        }
        Action::EndTurn => match state.phase {
            Phase::Command | Phase::Moved { .. } | Phase::Summary => Ok(()),
            _ => Err(wrong()),
        },
        Action::StartBattle => {
            let Phase::BattlePending { node, .. } = &state.phase else { return Err(wrong()) };
            battle_missions(era, state, node).map(|_| ())
        }
        Action::PlayBonus { slot } => {
            let Phase::BonusCard { mission, .. } = &state.phase else { return Err(wrong()) };
            let slots = &state.bonus_slots[team.index()];
            let id = slots.get(*slot).ok_or(ActionError::NoSuchSlot(*slot))?;
            let id = id.as_ref().ok_or(ActionError::EmptySlot(*slot))?;
            let b = rules.bonus(id).ok_or_else(|| ActionError::UnknownBonus(id.clone()))?;
            if bonus_weight(b, mission) > 0.0 { Ok(()) } else { Err(ActionError::CardNotPlayable(*slot)) }
        }
        Action::SkipBonus => match state.phase {
            Phase::BonusCard { .. } => Ok(()),
            _ => Err(wrong()),
        },
        Action::ResolveBattle { .. } | Action::AutoResolve => {
            let Phase::Battle { node, .. } = &state.phase else { return Err(wrong()) };
            check_battle_result(era, state, node).map_err(unknown_planet)
        }
    }
}

/// The battle type at `node` and the missions to pick from
/// (`battle_mode: Enter`: `spaceMission.con` or `planetMission[node].con`).
fn battle_missions<'e>(era: &'e Era, state: &GameState, node: &str) -> Result<(BattleKind, &'e [String]), ActionError> {
    let kind = battle_kind(state, node);
    let list: &[String] = match kind {
        BattleKind::Space => &era.space_missions,
        BattleKind::Ground => era
            .planet(node)
            .and_then(|p| p.missions.get("con"))
            .ok_or_else(|| ActionError::BadRules(format!("no ground mission at {node}")))?,
    };
    if list.is_empty() {
        return Err(ActionError::BadRules(format!("no mission for the battle at {node}")));
    }
    Ok((kind, list))
}

/// Does `action` for the acting team. On error nothing changes.
pub fn apply(rules: &Rules, state: &mut GameState, action: Action) -> Result<Vec<Event>, ActionError> {
    validate(rules, state, &action)?;
    let mut next = state.clone();
    let events = execute(rules, &mut next, action)?;
    *state = next;
    Ok(events)
}

fn execute(rules: &Rules, state: &mut GameState, action: Action) -> Result<Vec<Event>, ActionError> {
    let era = era(rules, state)?;
    let team = state.acting_team();
    let ti = team.index();
    let mut events = Vec::new();
    match action {
        Action::BuyUnit { unit } => {
            let cost = rules.unit(&unit).map_or(0, |u| u.cost);
            state.credits[ti] = state.credits[ti].saturating_sub(cost);
            state.units[ti].insert(unit.clone());
            events.push(Event::UnitBought { team, unit, cost });
        }
        Action::ResearchBonus { bonus } => {
            let cost = rules.bonus(&bonus).map_or(0, |b| b.research_cost);
            state.credits[ti] = state.credits[ti].saturating_sub(cost);
            state.researched[ti].insert(bonus.clone());
            events.push(Event::BonusResearched { team, bonus, cost });
        }
        Action::SlotBonus { bonus, slot } => {
            let cost = rules.bonus(&bonus).map_or(0, |b| b.apply_cost);
            state.credits[ti] = state.credits[ti].saturating_sub(cost);
            let replaced = state.bonus_slots[ti][slot].replace(bonus.clone());
            events.push(Event::BonusSlotted { team, bonus, slot, cost, replaced });
        }
        Action::BuildFleet { node } => {
            let cost = fleet_cost(rules, state, team).ok_or(ActionError::FleetLimit)?;
            state.credits[ti] = state.credits[ti].saturating_sub(cost);
            // `main: CreateFleet`: empty -> team; enemy fleet there -> contested.
            let contested = state.fleet(&node).is_some();
            let slot = if contested { FleetSlot::Contested } else { FleetSlot::Team(team) };
            state.fleets.insert(node.clone(), slot);
            events.push(Event::FleetBuilt { team, node, cost, contested });
        }
        Action::MoveFleet { from, to } => {
            move_fleet(state, team, &from, &to);
            events.push(Event::FleetMoved { team, from: from.clone(), to: to.clone() });
            let record = MoveRecord { team, from, to: to.clone(), turn: state.turn };
            // `fleet: AttemptMove`: battle if the destination is enemy-owned or now contested.
            let battle =
                state.owner(&to) == Some(Owner::Team(team.other())) || state.fleet(&to) == Some(FleetSlot::Contested);
            state.phase = if battle {
                let undo = (state.controller(team) == Controller::Human).then_some(record);
                Phase::BattlePending { node: to, undo }
            } else {
                Phase::Moved { last_move: record }
            };
        }
        Action::UndoMove => {
            let last = match &state.phase {
                Phase::Moved { last_move } => last_move.clone(),
                Phase::BattlePending { undo: Some(m), .. } => m.clone(),
                _ => return Err(ActionError::NothingToUndo),
            };
            move_fleet(state, team, &last.to, &last.from);
            state.phase = Phase::Command;
            events.push(Event::MoveUndone { team, from: last.from, to: last.to });
        }
        Action::EndTurn => next_turn(rules, state, &mut events),
        Action::StartBattle => {
            let Phase::BattlePending { node, .. } = state.phase.clone() else {
                return Err(ActionError::WrongPhase { action: "StartBattle", phase: phase_name(&state.phase) });
            };
            let (kind, list) = battle_missions(era, state, &node)?;
            // `main: SetLaunchMission`: a list is picked from with math.random.
            let mission = if list.len() > 1 { list[state.rng.index(list.len())].clone() } else { list[0].clone() };
            state.launch_mission = Some(mission.clone());
            events.push(Event::BattleStarted {
                attacker: team,
                defender: team.other(),
                node: node.clone(),
                kind,
                mission: mission.clone(),
            });
            state.phase = Phase::BonusCard { node, kind, mission, defending: false };
            advance_cards(rules, state, &mut events);
        }
        Action::PlayBonus { slot } => {
            let Phase::BonusCard { mission, .. } = &state.phase else {
                return Err(ActionError::WrongPhase { action: "PlayBonus", phase: phase_name(&state.phase) });
            };
            let card = slotted_cards(rules, state, team, mission)
                .into_iter()
                .find(|c| c.0 == slot)
                .ok_or(ActionError::EmptySlot(slot))?;
            play_card(state, team, card, &mut events);
            next_card(state);
            advance_cards(rules, state, &mut events);
        }
        Action::SkipBonus => {
            events.push(Event::BonusSkipped { team });
            next_card(state);
            advance_cards(rules, state, &mut events);
        }
        Action::ResolveBattle { winner } => resolve(rules, era, state, Some(winner), &mut events)?,
        Action::AutoResolve => resolve(rules, era, state, None, &mut events)?,
    }
    Ok(events)
}

/// `main: MoveFleet(team, from, to)`.
fn move_fleet(state: &mut GameState, team: Team, from: &str, to: &str) {
    match state.fleet(from) {
        Some(FleetSlot::Contested) => {
            state.fleets.insert(from.to_string(), FleetSlot::Team(team.other()));
        }
        Some(FleetSlot::Team(t)) if t == team => {
            state.fleets.remove(from);
        }
        _ => {}
    }
    match state.fleet(to) {
        None => {
            state.fleets.insert(to.to_string(), FleetSlot::Team(team));
        }
        Some(FleetSlot::Team(t)) if t != team => {
            state.fleets.insert(to.to_string(), FleetSlot::Contested);
        }
        _ => {}
    }
}

/// `main: NextTurn`: victory check, then the other team's half-turn.
fn next_turn(rules: &Rules, state: &mut GameState, events: &mut Vec<Event>) {
    if let Some(winner) = check_victory(rules, state) {
        state.phase = Phase::GameOver { winner };
        events.push(Event::GameOver { winner });
        return;
    }
    state.turn = state.turn.saturating_add(1);
    state.active_team = state.active_team.other();
    state.launch_mission = None;
    state.ai_plan = None;
    state.active_bonus = [None, None];
    state.phase = Phase::Command;
    events.push(Event::TurnStarted { team: state.active_team, turn: state.turn });
}

fn play_card(state: &mut GameState, team: Team, card: (usize, String, f32), events: &mut Vec<Event>) {
    let (slot, bonus, weight) = card;
    state.active_bonus[team.index()] = Some(bonus.clone());
    state.bonus_slots[team.index()][slot] = None;
    events.push(Event::BonusPlayed { team, bonus, slot, weight });
}

/// `battle_card: Next`: from the attacker's card to the defender's, then to the battle.
fn next_card(state: &mut GameState) {
    if let Phase::BonusCard { node, kind, mission, defending } = state.phase.clone() {
        state.phase = if defending {
            Phase::Battle { node, kind, mission }
        } else {
            Phase::BonusCard { node, kind, mission, defending: true }
        };
    }
}

/// Runs the card screens that need no human: a side with no slotted card
/// is skipped (`battle_card: Enter` calls `Next` at once), and an AI side
/// draws its card (`ai_pick_card`). Stops at a human's card or the battle.
fn advance_cards(rules: &Rules, state: &mut GameState, events: &mut Vec<Event>) {
    while let Phase::BonusCard { mission, defending, .. } = &state.phase {
        let team = if *defending { state.active_team.other() } else { state.active_team };
        let cards = slotted_cards(rules, state, team, mission);
        if cards.is_empty() {
            events.push(Event::BonusSkipped { team });
        } else if state.controller(team) == Controller::Ai {
            let draw = state.rng.random_f64();
            match ai_pick_card(&cards, draw) {
                Some(i) => play_card(state, team, cards[i].clone(), events),
                None => events.push(Event::BonusSkipped { team }),
            }
        } else {
            return;
        }
        next_card(state);
    }
}

/// The battle's end: `ScriptCB_GetLastBattleVictory` (or auto-resolve), the
/// shell reload, `main: ApplyBattleResult` and `result: Input_Accept`.
fn resolve(
    rules: &Rules,
    era: &Era,
    state: &mut GameState,
    winner: Option<Team>,
    events: &mut Vec<Event>,
) -> Result<(), ActionError> {
    let Phase::Battle { node, kind, mission } = state.phase.clone() else {
        return Err(ActionError::WrongPhase { action: "ResolveBattle", phase: phase_name(&state.phase) });
    };
    let attacker = state.active_team;
    let (winner, auto) = match winner {
        Some(w) => (w, false),
        None => {
            let p = autoresolve::attacker_win_probability(rules, state, &node, kind, &mission);
            (autoresolve::roll(attacker, p, &mut state.rng), true)
        }
    };
    // The shell reloads its saved state after every mission, which installs a
    // fresh victory closure (`main: LoadState` -> `start_<scenario>`).
    state.mark_reloaded();
    let applied = apply_battle_result(era, state, &node, winner, auto).map_err(unknown_planet)?;
    events.extend(applied);
    // `result: Input_Accept`: the attacker holds the node and it is still
    // enemy-owned -> the ground battle follows.
    let chain = state.fleet(&node) == Some(FleetSlot::Team(attacker))
        && state.owner(&node) == Some(Owner::Team(attacker.other()));
    state.phase = if chain { Phase::BattlePending { node, undo: None } } else { Phase::Summary };
    Ok(())
}
