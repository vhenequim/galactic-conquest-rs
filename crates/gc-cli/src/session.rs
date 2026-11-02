//! A game in progress: the command loop, AI turns and the event history.
//!
//! [`Session::run`] reads one command per line, applies it through the
//! `gc-core` action API and redraws the board after every change. Whenever
//! the acting team is AI controlled it plays through
//! [`gc_core::ai::next_action`] first, printing each of its actions. A battle
//! with a human side waits for that human to report the result (`win`,
//! `lose`) or let the engine decide (`auto`), which is where the real-battle
//! bridge (M3) will plug in.

use std::io::BufRead;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use gc_core::rules::{Era, NodeId};
use gc_core::{Action, ActionError, Controller, Event, FleetSlot, GameState, Phase, Rules, Team, apply};

use crate::names;
use crate::paint::Out;

/// Most AI actions in one half-turn before the client gives up on it.
const AI_STEP_LIMIT: usize = 1_000;

/// How many battles the board lists.
pub(crate) const RECENT_BATTLES: usize = 3;

/// Lines of input: from the keyboard, a pipe or a `--script` file.
pub struct Input {
    reader: Box<dyn BufRead>,
    /// Print each line after its prompt (input that is not typed at a
    /// terminal is not echoed by it), so transcripts read like a session.
    echo: bool,
}

impl Input {
    pub fn new(reader: Box<dyn BufRead>, echo: bool) -> Self {
        Input { reader, echo }
    }

    /// Shows `prompt` and reads one trimmed line; `None` at end of input.
    pub fn read(&mut self, out: &mut Out, prompt: &str) -> Result<Option<String>> {
        out.prompt(prompt)?;
        let mut line = String::new();
        if self.reader.read_line(&mut line).context("reading input")? == 0 {
            out.line("")?;
            return Ok(None);
        }
        let line = line.trim_start_matches('\u{feff}').trim().to_string();
        if self.echo {
            out.line(&line)?;
        }
        Ok(Some(line))
    }
}

/// Behaviour switches from the command line.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// Stop with an error at the first refused command.
    pub strict: bool,
    /// Auto-resolve battles with a human side instead of asking.
    pub auto_battles: bool,
    /// Stop when the turn number passes this many half-turns.
    pub max_turns: Option<u32>,
}

/// How a session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Winner(Team),
    Quit,
    EndOfInput,
    TurnLimit(u32),
}

/// What a command did.
pub(crate) enum Reply {
    /// The game state changed: redraw the board.
    Changed,
    /// Only information was shown.
    Shown,
    Quit,
}

/// A user mistake or a refused action, shown as `error: ...`.
pub(crate) type Refusal = String;

/// The result of one command: `Err` is fatal (output failed), `Ok(Err)` a
/// refusal that leaves the game unchanged.
pub(crate) type CmdResult = Result<std::result::Result<Reply, Refusal>>;

pub struct Session<'r> {
    pub(crate) rules: &'r Rules,
    pub(crate) era: &'r Era,
    pub(crate) state: GameState,
    pub(crate) out: Out,
    opts: Options,
    /// Every event so far, `T<turn> <text>`.
    pub(crate) history: Vec<String>,
    /// Battle results, newest last.
    pub(crate) battles: Vec<String>,
    /// The fleet whose lanes the board shows.
    pub(crate) selected: Option<NodeId>,
    /// Something changed since the board was last drawn.
    stale: bool,
}

impl<'r> Session<'r> {
    pub fn new(rules: &'r Rules, state: GameState, out: Out, opts: Options) -> Result<Self> {
        let era =
            rules.era(&state.era).ok_or_else(|| anyhow!("the game uses era {:?}, unknown to the rules", state.era))?;
        let mut s = Session {
            rules,
            era,
            state,
            out,
            opts,
            history: Vec::new(),
            battles: Vec::new(),
            selected: None,
            stale: true,
        };
        s.fix_selection();
        Ok(s)
    }

    /// Prints a line as is.
    pub fn say(&mut self, text: &str) -> Result<()> {
        Ok(self.out.line(text)?)
    }

    /// Records and prints events that happened outside a command (the
    /// events of [`gc_core::new_game`]).
    pub fn announce(&mut self, events: &[Event]) -> Result<()> {
        self.record(events, false)
    }

    /// Both teams are AI: nobody is asked anything and the board is drawn
    /// at the start of every half-turn.
    fn watching(&self) -> bool {
        self.state.controllers.iter().all(|&c| c == Controller::Ai)
    }

    /// Plays until the game ends, the input ends or the player quits.
    pub fn run(&mut self, input: &mut Input) -> Result<Outcome> {
        let outcome = self.run_inner(input);
        self.out.flush()?;
        outcome
    }

    fn run_inner(&mut self, input: &mut Input) -> Result<Outcome> {
        self.show_board()?;
        loop {
            self.run_automatic()?;
            if self.stale {
                self.show_board()?;
            }
            if let Some(winner) = self.state.winner() {
                // The board just drawn ends with the winner.
                return Ok(Outcome::Winner(winner));
            }
            if let Some(limit) = self.turn_limit_hit() {
                self.say(&format!("Stopped after {limit} half-turns without a winner."))?;
                return Ok(Outcome::TurnLimit(limit));
            }
            let Some(team) = self.human_actor() else {
                bail!("no player can act (phase {:?})", self.state.phase);
            };
            let prompt = self.prompt(team);
            let Some(line) = input.read(&mut self.out, &prompt)? else {
                self.say("End of input; the game was not saved.")?;
                return Ok(Outcome::EndOfInput);
            };
            match self.command(&line)? {
                Ok(Reply::Changed | Reply::Shown) => {}
                Ok(Reply::Quit) => {
                    self.say("Bye. The game was not saved unless you used save.")?;
                    return Ok(Outcome::Quit);
                }
                Err(msg) => {
                    let text = format!("{} {msg}", self.out.paint.error("error:"));
                    self.say(&text)?;
                    if self.opts.strict {
                        bail!("command {line:?} refused: {msg}");
                    }
                }
            }
        }
    }

    fn prompt(&self, team: Team) -> String {
        let code = self.code(team);
        let tag = match &self.state.phase {
            Phase::BonusCard { defending: true, .. } => format!("{code} defending"),
            Phase::Battle { .. } if team != self.state.active_team => format!("{code} defending"),
            _ => code.to_string(),
        };
        format!("{}> ", self.out.paint.team(&tag, team))
    }

    fn turn_limit_hit(&self) -> Option<u32> {
        self.opts.max_turns.filter(|&m| self.state.turn > m)
    }

    /// The human who must act now, `None` when the AI acts (or the game is
    /// over). A battle waits for a human whenever either side is human.
    pub(crate) fn human_actor(&self) -> Option<Team> {
        if self.state.is_over() {
            return None;
        }
        if let Phase::Battle { .. } = self.state.phase {
            let attacker = self.state.active_team;
            return [attacker, attacker.other()].into_iter().find(|&t| self.state.controller(t) == Controller::Human);
        }
        let team = self.state.acting_team();
        (self.state.controller(team) == Controller::Human).then_some(team)
    }

    /// Lets the AI act (and auto-resolves human battles with
    /// `--auto-battles`) until a human must act or the game ends.
    fn run_automatic(&mut self) -> Result<()> {
        let mut steps = 0usize;
        loop {
            if self.state.is_over() || self.turn_limit_hit().is_some() {
                return Ok(());
            }
            let human = self.human_actor();
            let (action, by_ai) = match (&self.state.phase, human) {
                (Phase::Battle { .. }, Some(_)) if self.opts.auto_battles => (Action::AutoResolve, false),
                (_, Some(_)) => return Ok(()),
                (_, None) => match gc_core::ai::next_action(self.rules, &mut self.state) {
                    Some(a) => (a, true),
                    None => return Ok(()),
                },
            };
            steps += 1;
            if steps > AI_STEP_LIMIT {
                bail!("the AI took {AI_STEP_LIMIT} actions in one half-turn without ending it; stopping");
            }
            let events = apply(self.rules, &mut self.state, action.clone())
                .map_err(|e| anyhow!("the AI's action {action:?} was refused: {}", self.action_error(&e)))?;
            self.record(&events, by_ai)?;
            if events.iter().any(|e| matches!(e, Event::TurnStarted { .. })) {
                steps = 0;
                if self.watching() {
                    self.show_board()?;
                }
            }
        }
    }

    /// Adds events to the history and prints them, marked `[AI]` when the
    /// AI caused them.
    fn record(&mut self, events: &[Event], by_ai: bool) -> Result<()> {
        for e in events {
            let text = self.describe(e);
            let turn = match e {
                Event::TurnStarted { turn, .. } => *turn,
                _ => self.state.turn,
            };
            let tag = format!("T{turn} ");
            for (i, part) in text.lines().enumerate() {
                let lead = if i == 0 { tag.clone() } else { " ".repeat(tag.len() + 2) };
                self.history.push(format!("{lead}{part}"));
            }
            if let Some(summary) = self.battle_summary(e) {
                self.battles.push(format!("{tag}{summary}"));
            }
            let (first, more) = match e {
                Event::TurnStarted { .. } | Event::GameOver { .. } => ("-- ", "     "),
                _ if by_ai => ("   [AI] ", "          "),
                _ => ("   ", "     "),
            };
            for (i, part) in text.lines().enumerate() {
                let line = format!("{}{part}", if i == 0 { first } else { more });
                let line = match e {
                    Event::TurnStarted { .. } | Event::GameOver { .. } => self.out.paint.bold(&line),
                    _ if by_ai => self.out.paint.dim(&line),
                    _ => line,
                };
                self.say(&line)?;
            }
        }
        if !events.is_empty() {
            self.stale = true;
            self.fix_selection();
        }
        Ok(())
    }

    pub(crate) fn show_board(&mut self) -> Result<()> {
        for line in self.board() {
            self.out.line(&line)?;
        }
        self.stale = false;
        Ok(())
    }

    /// Keeps the selection on a movable fleet of the team to act: the last
    /// moved fleet, else the first one.
    fn fix_selection(&mut self) {
        let team = self.human_actor().unwrap_or(self.state.acting_team());
        let own = |n: &str| self.state.fleet(n) == Some(FleetSlot::Team(team));
        if self.selected.as_deref().is_some_and(own) {
            return;
        }
        let moved = match &self.state.phase {
            Phase::Moved { last_move } => Some(last_move.to.clone()),
            _ => None,
        };
        self.selected = moved
            .filter(|n| own(n))
            .or_else(|| self.state.fleets.iter().find(|(_, f)| **f == FleetSlot::Team(team)).map(|(n, _)| n.clone()));
    }

    pub(crate) fn code(&self, team: Team) -> &'r str {
        &self.era.team_codes[team.index()]
    }

    /// `rep` painted in its team colour.
    pub(crate) fn tc(&self, team: Team) -> String {
        self.out.paint.team(self.code(team), team)
    }

    /// `Republic (rep)`.
    pub(crate) fn team_label(&self, team: Team) -> String {
        let code = self.code(team);
        format!("{} ({code})", names::team_name(code))
    }

    /// An engine refusal in player terms (slots counted from 1).
    pub(crate) fn action_error(&self, e: &ActionError) -> String {
        match e {
            ActionError::NoSuchSlot(s) => format!("there is no bonus slot {}", s + 1),
            ActionError::EmptySlot(s) => format!("bonus slot {} is empty", s + 1),
            ActionError::CardNotPlayable(s) => format!("the card in slot {} has weight 0 for this mission", s + 1),
            ActionError::WrongPhase { .. } => format!("{e} (status shows what you can do now)"),
            _ => e.to_string(),
        }
    }

    /// Applies a player's action; a refusal is returned as text.
    fn act(&mut self, action: Action) -> CmdResult {
        match apply(self.rules, &mut self.state, action) {
            Ok(events) => {
                self.record(&events, false)?;
                Ok(Ok(Reply::Changed))
            }
            Err(e) => Ok(Err(self.action_error(&e))),
        }
    }

    /// Runs one command line.
    pub(crate) fn command(&mut self, line: &str) -> CmdResult {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return Ok(Ok(Reply::Shown));
        }
        let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        let args: Vec<&str> = rest.split_whitespace().collect();
        let word = word.to_ascii_lowercase();
        let usage = |u: &str| Ok(Err(format!("usage: {u}")));
        match word.as_str() {
            "help" | "?" | "h" => self.show(Self::help_lines()),
            "status" | "board" | "show" => {
                self.show_board()?;
                Ok(Ok(Reply::Shown))
            }
            "map" => {
                let lines = self.map_lines();
                self.show(lines)
            }
            "units" => {
                let lines = self.unit_lines();
                self.show(lines)
            }
            "bonuses" | "cards" => {
                let lines = self.bonus_lines();
                self.show(lines)
            }
            "fleets" => {
                let lines = self.fleet_lines();
                self.show(lines)
            }
            "log" => {
                let n = match args.first() {
                    None => 20,
                    Some(&"all") => usize::MAX,
                    Some(a) => match a.parse() {
                        Ok(n) => n,
                        Err(_) => return usage("log [count|all]"),
                    },
                };
                let skip = self.history.len().saturating_sub(n);
                let lines: Vec<String> = self.history[skip..].to_vec();
                if lines.is_empty() { self.show(vec!["No events yet.".into()]) } else { self.show(lines) }
            }
            "buy" => {
                let [q] = args[..] else { return usage("buy <unit>") };
                let ids: Vec<(String, Vec<String>)> = self.rules.units.iter().map(|u| (u.id.clone(), vec![])).collect();
                match resolve("unit", q, &ids) {
                    Ok(unit) => self.act(Action::BuyUnit { unit }),
                    Err(e) => Ok(Err(e)),
                }
            }
            "research" => {
                let [q] = args[..] else { return usage("research <bonus>") };
                match self.find_bonus(q) {
                    Ok(bonus) => self.act(Action::ResearchBonus { bonus }),
                    Err(e) => Ok(Err(e)),
                }
            }
            "slot" => {
                let (q, n) = match args[..] {
                    [a, b] if a.parse::<usize>().is_ok() => (b, a),
                    [a, b] => (a, b),
                    _ => return usage("slot <bonus> <slot>"),
                };
                let slot = match self.parse_slot(n) {
                    Ok(s) => s,
                    Err(e) => return Ok(Err(e)),
                };
                match self.find_bonus(q) {
                    Ok(bonus) => self.act(Action::SlotBonus { bonus, slot }),
                    Err(e) => Ok(Err(e)),
                }
            }
            "build" => {
                let [q] = args[..] else { return usage("build <planet>") };
                let planets: Vec<NodeId> = self.era.planets.iter().map(|p| p.id.clone()).collect();
                match resolve("planet", q, &with_names(&planets)) {
                    Ok(node) => self.act(Action::BuildFleet { node }),
                    Err(e) => Ok(Err(e)),
                }
            }
            "select" => {
                let [q] = args[..] else { return usage("select <node>") };
                let nodes: Vec<NodeId> = self.era.lanes.keys().cloned().collect();
                match resolve("node", q, &with_names(&nodes)) {
                    Ok(node) => {
                        let team = self.human_actor().unwrap_or(self.state.acting_team());
                        if self.state.fleet(&node) != Some(FleetSlot::Team(team)) {
                            return Ok(Err(format!(
                                "{} has no movable {} fleet",
                                names::node_label(&node),
                                self.code(team)
                            )));
                        }
                        self.selected = Some(node);
                        let lines = self.lane_lines(team);
                        self.show(lines)
                    }
                    Err(e) => Ok(Err(e)),
                }
            }
            "move" | "mv" => match self.parse_move(&args) {
                Ok((from, to)) => self.act(Action::MoveFleet { from, to }),
                Err(e) => Ok(Err(e)),
            },
            "undo" => self.act(Action::UndoMove),
            "end" | "done" => self.act(Action::EndTurn),
            "fight" | "attack" | "battle" => self.act(Action::StartBattle),
            "play" => {
                let [q] = args[..] else { return usage("play <slot>") };
                match self.parse_play(q) {
                    Ok(slot) => self.act(Action::PlayBonus { slot }),
                    Err(e) => Ok(Err(e)),
                }
            }
            "skip" => self.act(Action::SkipBonus),
            "auto" => self.act(Action::AutoResolve),
            "win" | "lose" => {
                let you = self.perspective();
                let winner = if word == "win" { you } else { you.other() };
                self.act(Action::ResolveBattle { winner })
            }
            "winner" => {
                let [q] = args[..] else { return usage("winner <team code>") };
                let q = q.to_ascii_lowercase();
                let winner = Team::BOTH.into_iter().find(|&t| self.code(t) == q || t.number().to_string() == q);
                match winner {
                    Some(winner) => self.act(Action::ResolveBattle { winner }),
                    None => Ok(Err(format!("no team {q:?}; use {} or {}", self.code(Team::One), self.code(Team::Two)))),
                }
            }
            "save" => {
                if rest.is_empty() {
                    return usage("save <file>");
                }
                self.save(Path::new(rest))
            }
            "quit" | "exit" | "q" => Ok(Ok(Reply::Quit)),
            _ => Ok(Err(format!("unknown command {word:?}; type help for the list"))),
        }
    }

    fn show(&mut self, lines: Vec<String>) -> CmdResult {
        for l in lines {
            self.out.line(&l)?;
        }
        Ok(Ok(Reply::Shown))
    }

    fn save(&mut self, path: &Path) -> CmdResult {
        let json = serde_json::to_string_pretty(&self.state).context("serializing the game")?;
        if let Err(e) = std::fs::write(path, json + "\n") {
            return Ok(Err(format!("cannot write {}: {e}", path.display())));
        }
        self.say(&format!("Saved to {}. Continue with: gc load {}", path.display(), path.display()))?;
        Ok(Ok(Reply::Shown))
    }

    /// The side `win` and `lose` refer to: the human in the battle, or the
    /// attacker when both are human.
    pub(crate) fn perspective(&self) -> Team {
        let attacker = self.state.active_team;
        let defender = attacker.other();
        if self.state.controller(attacker) != Controller::Human && self.state.controller(defender) == Controller::Human
        {
            defender
        } else {
            attacker
        }
    }

    fn find_bonus(&self, q: &str) -> std::result::Result<String, Refusal> {
        let ids: Vec<(String, Vec<String>)> =
            self.rules.bonuses.iter().map(|b| (b.id.clone(), vec![b.effect.clone()])).collect();
        resolve("bonus", q, &ids)
    }

    /// A 1-based slot number to the engine's index.
    fn parse_slot(&self, n: &str) -> std::result::Result<usize, Refusal> {
        let count = self.rules.bonus_slots;
        match n.parse::<usize>() {
            Ok(s) if (1..=count).contains(&s) => Ok(s - 1),
            _ => Err(format!("slot must be a number from 1 to {count}, got {n:?}")),
        }
    }

    /// `play 2` or `play leadership` (a slotted card).
    fn parse_play(&self, q: &str) -> std::result::Result<usize, Refusal> {
        if q.chars().all(|c| c.is_ascii_digit()) {
            return self.parse_slot(q);
        }
        let team = self.state.acting_team();
        let bonus = self.find_bonus(q)?;
        self.state.bonus_slots[team.index()]
            .iter()
            .position(|b| b.as_deref() == Some(bonus.as_str()))
            .ok_or_else(|| format!("{bonus} is not in any of your slots"))
    }

    /// `move <from> <to>`, or `move <to>` for the selected fleet (or the only
    /// fleet with a lane there). Names may be unambiguous prefixes; the
    /// destination is first looked up among the lanes of `from`.
    fn parse_move(&self, args: &[&str]) -> std::result::Result<(NodeId, NodeId), Refusal> {
        let team = self.state.acting_team();
        let all: Vec<NodeId> = self.era.lanes.keys().cloned().collect();
        let own: Vec<NodeId> =
            self.state.fleets.iter().filter(|(_, f)| **f == FleetSlot::Team(team)).map(|(n, _)| n.clone()).collect();
        let dest = |from: &str, q: &str| -> std::result::Result<NodeId, Refusal> {
            let next = self.era.neighbours(from).to_vec();
            match resolve("destination", q, &with_names(&next)) {
                Ok(n) => Ok(n),
                Err(_) if !next.iter().any(|n| matches_prefix(n, q)) => resolve("node", q, &with_names(&all)),
                Err(e) => Err(e),
            }
        };
        match args {
            [from, to] => {
                let from = match resolve("fleet", from, &with_names(&own)) {
                    Ok(n) => n,
                    Err(_) => resolve("node", from, &with_names(&all))?,
                };
                Ok((from.clone(), dest(&from, to)?))
            }
            [to] => {
                if own.is_empty() {
                    return Err(format!("{} has no fleet that can move; build one first", self.code(team)));
                }
                // The selected fleet first: a lane of it that matches decides,
                // and so does an ambiguity among its lanes.
                if let Some(sel) = self.selected.as_ref().filter(|s| own.contains(s)) {
                    let near = self.era.neighbours(sel).iter().any(|n| matches_prefix(n, to));
                    match dest(sel, to) {
                        Ok(d) if self.era.neighbours(sel).contains(&d) => return Ok((sel.clone(), d)),
                        Err(e) if near => return Err(e),
                        _ => {}
                    }
                }
                // Otherwise the only fleet with a lane to a matching node.
                let mut options: Vec<(NodeId, NodeId)> =
                    own.iter().filter_map(|f| dest(f, to).ok().map(|d| (f.clone(), d))).collect();
                options.retain(|(f, d)| self.era.neighbours(f).contains(d));
                match options.len() {
                    1 => Ok(options.remove(0)),
                    0 => {
                        let target = resolve("node", to, &with_names(&all))?;
                        Err(format!("no {} fleet has a lane to {}", self.code(team), names::node_label(&target)))
                    }
                    _ => Err(format!(
                        "several fleets can reach {to:?} (from {}); use move <from> <to>",
                        options.iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>().join(", ")
                    )),
                }
            }
            _ => Err("usage: move <from> <to>, or move <to> for the selected fleet".into()),
        }
    }
}

/// Pairs node ids with their display names for [`resolve`].
fn with_names(ids: &[NodeId]) -> Vec<(String, Vec<String>)> {
    ids.iter().map(|id| (id.clone(), names::planet_name(id).map(str::to_string).into_iter().collect())).collect()
}

/// Lower case without spaces, so `Polis Massa`, `polis` and `polismassa` compare.
fn norm(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect()
}

fn matches_prefix(id: &str, q: &str) -> bool {
    let q = norm(q);
    !q.is_empty() && (norm(id).starts_with(&q) || names::planet_name(id).is_some_and(|n| norm(n).starts_with(&q)))
}

/// Finds the id `q` names among `candidates` (`(id, other names)`): an exact
/// id or name, else the only id or name starting with `q` (case and spaces
/// ignored).
pub(crate) fn resolve(
    kind: &str,
    q: &str,
    candidates: &[(String, Vec<String>)],
) -> std::result::Result<String, Refusal> {
    let nq = norm(q);
    if nq.is_empty() {
        return Err(format!("missing {kind}"));
    }
    if let Some((id, _)) = candidates.iter().find(|(id, alt)| norm(id) == nq || alt.iter().any(|a| norm(a) == nq)) {
        return Ok(id.clone());
    }
    let find = |test: &dyn Fn(&str) -> bool| -> Vec<&String> {
        candidates
            .iter()
            .filter(|(id, alt)| test(&norm(id)) || alt.iter().any(|a| test(&norm(a))))
            .map(|(id, _)| id)
            .collect()
    };
    let mut hits = find(&|s| s.starts_with(&nq));
    if hits.is_empty() {
        // `armor` for `advanced_armor`.
        hits = find(&|s| s.contains(&nq));
    }
    match hits[..] {
        [one] => Ok(one.clone()),
        [] => {
            let all: Vec<&str> = candidates.iter().map(|(id, _)| id.as_str()).collect();
            if all.is_empty() {
                Err(format!("unknown {kind} {q:?}"))
            } else {
                Err(format!("unknown {kind} {q:?} (choose from: {})", all.join(", ")))
            }
        }
        _ => Err(format!("{q:?} is ambiguous: {}", hits.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(ids: &[&str]) -> Vec<(String, Vec<String>)> {
        with_names(&ids.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn resolve_prefixes_and_names() {
        let nodes = c(&["kam", "kas", "pol", "star12", "star13", "tat"]);
        assert_eq!(resolve("node", "tat", &nodes), Ok("tat".into()));
        assert_eq!(resolve("node", "Tatooine", &nodes), Ok("tat".into()));
        assert_eq!(resolve("node", "t", &nodes), Ok("tat".into()));
        assert_eq!(resolve("node", "polis massa", &nodes), Ok("pol".into()));
        assert_eq!(resolve("node", "star12", &nodes), Ok("star12".into()));
        assert_eq!(resolve("node", "kash", &nodes), Ok("kas".into()));
        assert!(resolve("node", "ka", &nodes).unwrap_err().contains("ambiguous: kam, kas"));
        assert!(resolve("node", "sta", &nodes).unwrap_err().contains("ambiguous"));
        assert!(resolve("node", "zzz", &nodes).unwrap_err().contains("unknown node"));
        let cards = vec![("advanced_armor".to_string(), vec![]), ("blaster_amplification".to_string(), vec![])];
        assert_eq!(resolve("bonus", "armor", &cards), Ok("advanced_armor".into()));
        assert!(resolve("bonus", "r", &cards).unwrap_err().contains("ambiguous"));
    }

    #[test]
    fn prefix_helper() {
        assert!(matches_prefix("yav", "yavin"));
        assert!(!matches_prefix("yav", "x"));
        assert!(!matches_prefix("yav", ""));
    }
}
