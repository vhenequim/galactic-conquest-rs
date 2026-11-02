//! A game in progress: the rules, the engine state, the selection, the
//! event log and what the map still has to animate. Every change goes
//! through [`gc_core::apply`]; nothing here knows about rendering.

use std::path::Path;
use std::sync::Arc;

use bevy::prelude::Resource;
use gc_core::rules::{Era, NodeId};
use gc_core::{Action, ActionError, Event, FleetSlot, GameSetup, GameState, Rules, Team, apply, new_game};

use crate::text;
use crate::view::{self, human_actor};

/// Most AI actions in one half-turn before the client stops the AI.
pub const AI_STEP_LIMIT: usize = 1_000;
/// Lines kept in the log.
const LOG_LIMIT: usize = 500;

/// One line of the event log.
#[derive(Debug, Clone, PartialEq)]
pub struct LogLine {
    pub turn: u32,
    pub text: String,
    /// The AI caused it.
    pub by_ai: bool,
    /// A toast should show it.
    pub toast: bool,
}

/// A fleet that just changed node: the map animates it along the lane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetHop {
    pub team: Team,
    pub from: NodeId,
    pub to: NodeId,
}

/// The game being played.
#[derive(Resource)]
pub struct Play {
    pub rules: Arc<Rules>,
    pub state: GameState,
    pub log: Vec<LogLine>,
    /// Lines not yet shown as toasts (drained by the interface).
    pub new_toasts: Vec<String>,
    /// Fleet moves not yet animated (drained by the map).
    pub hops: Vec<FleetHop>,
    /// Node of the acting human's fleet whose lanes are highlighted.
    pub selected_fleet: Option<NodeId>,
    /// Node whose panel is shown.
    pub selected_node: Option<NodeId>,
    /// Bumped on every change, so views redraw only when needed.
    pub generation: u64,
    /// AI actions taken since the last half-turn started.
    ai_steps: usize,
    /// Set when the AI stopped (refused action or step limit).
    pub ai_error: Option<String>,
}

impl Play {
    /// Starts a new game.
    pub fn new_game(rules: Arc<Rules>, setup: &GameSetup) -> Result<Self, String> {
        let (state, events) = new_game(&rules, setup).map_err(|e| format!("cannot start the game: {e}"))?;
        let mut play = Play::from_state(rules, state)?;
        play.record(&events, false);
        Ok(play)
    }

    /// Continues a saved game.
    pub fn from_state(rules: Arc<Rules>, state: GameState) -> Result<Self, String> {
        if rules.era(&state.era).is_none() {
            return Err(format!("the game uses era {:?}, unknown to the rules", state.era));
        }
        let mut play = Play {
            rules,
            state,
            log: Vec::new(),
            new_toasts: Vec::new(),
            hops: Vec::new(),
            selected_fleet: None,
            selected_node: None,
            generation: 0,
            ai_steps: 0,
            ai_error: None,
        };
        play.fix_selection();
        Ok(play)
    }

    /// Reads a save written by [`Play::save`] or by the terminal client.
    pub fn load(rules: Arc<Rules>, path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let state: GameState = serde_json::from_str(&text)
            .map_err(|e| format!("{} is not a Galactic Conquest save: {e}", path.display()))?;
        if state.format != gc_core::state::SAVE_FORMAT {
            return Err(format!(
                "{} uses save format {}; this version reads format {}",
                path.display(),
                state.format,
                gc_core::state::SAVE_FORMAT
            ));
        }
        let mut play = Play::from_state(rules, state)?;
        play.push_line(format!("Loaded {}", path.display()), false, true);
        Ok(play)
    }

    /// Writes the engine state as JSON, the format of the terminal client.
    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_string_pretty(&self.state).map_err(|e| format!("cannot serialize the game: {e}"))?;
        std::fs::write(path, json + "\n").map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        self.push_line(format!("Saved to {}", path.display()), false, true);
        Ok(())
    }

    pub fn era(&self) -> &Era {
        // `from_state` checked the era exists; the rules never change.
        self.rules.era(&self.state.era).expect("era checked when the game was created")
    }

    /// The team code (`rep`).
    pub fn code(&self, team: Team) -> &str {
        &self.era().team_codes[team.index()]
    }

    /// The human who must act now, if any.
    pub fn human(&self) -> Option<Team> {
        human_actor(&self.state)
    }

    /// Whether `action` would be accepted now.
    pub fn can(&self, action: &Action) -> Result<(), String> {
        gc_core::validate(&self.rules, &self.state, action).map_err(|e| action_error(&e))
    }

    /// Does a player's action; a refusal comes back as text and changes nothing.
    pub fn act(&mut self, action: Action) -> Result<Vec<Event>, String> {
        let events = apply(&self.rules, &mut self.state, action).map_err(|e| action_error(&e))?;
        self.record(&events, false);
        Ok(events)
    }

    /// One AI action, when no human must act. `None` when a human acts, the
    /// game is over or the AI stopped.
    pub fn ai_step(&mut self) -> Option<Vec<Event>> {
        if self.human().is_some() || self.state.is_over() || self.ai_error.is_some() {
            return None;
        }
        self.ai_steps += 1;
        if self.ai_steps > AI_STEP_LIMIT {
            self.ai_error = Some(format!("the AI took {AI_STEP_LIMIT} actions in one half-turn; it was stopped"));
            return None;
        }
        let action = gc_core::ai::next_action(&self.rules, &mut self.state)?;
        match apply(&self.rules, &mut self.state, action.clone()) {
            Ok(events) => {
                self.record(&events, true);
                Some(events)
            }
            Err(e) => {
                self.ai_error = Some(format!("the AI's action {action:?} was refused: {}", action_error(&e)));
                None
            }
        }
    }

    /// Runs the AI until a human must act or the game ends; returns how
    /// many actions it took. Pending animations are dropped.
    pub fn ai_run(&mut self) -> usize {
        let mut n = 0;
        while self.ai_step().is_some() {
            n += 1;
        }
        self.hops.clear();
        n
    }

    /// Adds events to the log and queues their animations.
    fn record(&mut self, events: &[Event], by_ai: bool) {
        for e in events {
            match e {
                Event::FleetMoved { team, from, to } => {
                    self.hops.push(FleetHop { team: *team, from: from.clone(), to: to.clone() })
                }
                Event::MoveUndone { team, from, to } => {
                    self.hops.push(FleetHop { team: *team, from: to.clone(), to: from.clone() })
                }
                Event::TurnStarted { .. } => self.ai_steps = 0,
                _ => {}
            }
            let line = text::describe(self.era(), e);
            self.push_line(line, by_ai, text::is_toast_worthy(e));
        }
        if !events.is_empty() {
            self.generation += 1;
            self.fix_selection();
        }
    }

    /// Adds a line to the log (and the toasts).
    pub fn push_line(&mut self, text: String, by_ai: bool, toast: bool) {
        if toast {
            self.new_toasts.push(text.clone());
        }
        self.log.push(LogLine { turn: self.state.turn, text, by_ai, toast });
        if self.log.len() > LOG_LIMIT {
            let extra = self.log.len() - LOG_LIMIT;
            self.log.drain(..extra);
        }
        self.generation += 1;
    }

    /// Keeps the fleet selection on a fleet the acting human can move: the
    /// current one, else the only one; clears it otherwise.
    pub fn fix_selection(&mut self) {
        let movable = if self.human().is_some() { view::movable_fleets(&self.rules, &self.state) } else { Vec::new() };
        if self.selected_fleet.as_ref().is_some_and(|s| movable.contains(s)) {
            return;
        }
        self.selected_fleet = if movable.len() == 1 { movable.into_iter().next() } else { None };
    }

    /// Selects the fleet at `node` if the acting human can move it.
    pub fn select_fleet(&mut self, node: &str) -> bool {
        let ok = self.human().is_some() && view::movable_fleets(&self.rules, &self.state).iter().any(|n| n == node);
        if ok {
            self.selected_fleet = Some(node.to_string());
            self.generation += 1;
        }
        ok
    }

    /// A click on `node` on the map: select an own movable fleet there, move
    /// the selected fleet there when that is legal, and show its panel.
    /// Returns the events of a move.
    pub fn click_node(&mut self, node: &str) -> Result<Vec<Event>, String> {
        self.selected_node = Some(node.to_string());
        self.generation += 1;
        if let Some(from) = self.selected_fleet.clone()
            && from != node
            && view::destinations(&self.rules, &self.state, &from).iter().any(|(n, _)| n == node)
        {
            return self.act(Action::MoveFleet { from, to: node.to_string() });
        }
        self.select_fleet(node);
        Ok(Vec::new())
    }

    /// Whether `team` has a fleet at `node` (alone or contested).
    pub fn has_fleet(&self, node: &str, team: Team) -> bool {
        self.state.fleet(node).is_some_and(|f: FleetSlot| f.has(team))
    }
}

/// An engine refusal in player terms (slots counted from 1).
pub fn action_error(e: &ActionError) -> String {
    match e {
        ActionError::NoSuchSlot(s) => format!("there is no bonus slot {}", s + 1),
        ActionError::EmptySlot(s) => format!("bonus slot {} is empty", s + 1),
        ActionError::CardNotPlayable(s) => format!("the card in slot {} has weight 0 for this mission", s + 1),
        _ => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::tests::tiny_rules;
    use gc_core::{Controller, Phase, SetupMode};

    fn play() -> Play {
        let setup = GameSetup { mode: SetupMode::Scenario("rep".into()), controllers: None, seed: 3 };
        Play::new_game(Arc::new(tiny_rules()), &setup).unwrap()
    }

    #[test]
    fn clicking_selects_then_moves() {
        let mut p = play();
        // The only movable fleet is selected from the start.
        assert_eq!(p.selected_fleet.as_deref(), Some("aaa"));
        // A click on a node that is not a destination only shows it.
        assert!(p.click_node("bbb").unwrap().is_empty());
        assert_eq!(p.selected_node.as_deref(), Some("bbb"));
        let events = p.click_node("star1").unwrap();
        assert!(matches!(events[0], Event::FleetMoved { .. }));
        assert_eq!(p.hops, vec![FleetHop { team: Team::One, from: "aaa".into(), to: "star1".into() }]);
        assert!(matches!(p.state.phase, Phase::Moved { .. }));
        assert_eq!(p.selected_fleet, None);
        p.act(Action::UndoMove).unwrap();
        assert_eq!(p.hops.last(), Some(&FleetHop { team: Team::One, from: "star1".into(), to: "aaa".into() }));
        assert_eq!(p.selected_fleet.as_deref(), Some("aaa"));
    }

    #[test]
    fn refusals_change_nothing() {
        let mut p = play();
        let before = p.state.clone();
        assert!(p.act(Action::BuildFleet { node: "bbb".into() }).is_err());
        assert!(p.can(&Action::EndTurn).is_ok());
        assert_eq!(p.state, before);
    }

    #[test]
    fn ai_plays_until_the_human_acts() {
        let mut p = play();
        assert!(p.ai_step().is_none(), "the human acts first");
        p.act(Action::EndTurn).unwrap();
        assert_eq!(p.human(), None);
        let n = p.ai_run();
        assert!(n >= 1);
        assert!(p.state.is_over() || p.human() == Some(Team::One) || p.state.controller(Team::One) == Controller::Ai);
        assert!(p.ai_error.is_none());
        assert!(p.log.iter().any(|l| l.by_ai));
    }

    #[test]
    fn saves_round_trip() {
        let mut p = play();
        let dir = std::env::temp_dir().join(format!("gc-map-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("save.json");
        p.save(&path).unwrap();
        let q = Play::load(p.rules.clone(), &path).unwrap();
        assert_eq!(q.state, p.state);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
