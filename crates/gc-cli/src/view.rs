//! What the terminal shows: the board, the lists behind the info commands
//! and one line per [`Event`]. Everything fits in 80 columns.

use gc_core::battle::{battle_kind, slotted_cards};
use gc_core::state::VictoryKind;
use gc_core::{BattleKind, Controller, Event, FleetSlot, Owner, Phase, Team, autoresolve, fleet_cost};

use crate::names::{self, node_label, planet_name, team_name};
use crate::paint::{pad, wrap};
use crate::session::{RECENT_BATTLES, Session};

/// Text width of the board.
const WIDTH: usize = 78;

fn kind_name(kind: BattleKind) -> &'static str {
    match kind {
        BattleKind::Space => "space",
        BattleKind::Ground => "ground",
    }
}

/// A Lua hint pattern in short form: `^spa` is `spa*`, `con$` is `*con`,
/// `.*` is `other`.
fn pretty_pattern(p: &str) -> String {
    if p == ".*" {
        return "other".into();
    }
    let (start, core) = match p.strip_prefix('^') {
        Some(rest) => ("", rest),
        None => ("*", p),
    };
    let (core, end) = match core.strip_suffix('$') {
        Some(rest) => (rest, ""),
        None => (core, "*"),
    };
    format!("{start}{core}{end}")
}

fn victory_text(kind: VictoryKind) -> String {
    match kind {
        VictoryKind::Planets => "conquer every planet".into(),
        VictoryKind::BaseCapture => "capture the enemy base".into(),
        VictoryKind::Turns(n) => format!("most planets after {n} turns each"),
        VictoryKind::Credits(n) => format!("first to {n} credits"),
    }
}

impl Session<'_> {
    /// `rep`, `cis`, `both` or `-` for a node's fleets, painted.
    fn fleet_cell(&self, node: &str, width: usize) -> String {
        let p = self.out.paint;
        match self.state.fleet(node) {
            Some(FleetSlot::Team(t)) => pad(self.code(t), width, |s| p.team(s, t)),
            Some(FleetSlot::Contested) => pad("both", width, |s| p.error(s)),
            None => pad("-", width, |s| s.to_string()),
        }
    }

    fn owner_cell(&self, node: &str, width: usize) -> String {
        let p = self.out.paint;
        match self.state.owner(node) {
            Some(Owner::Team(t)) => pad(self.code(t), width, |s| p.team(s, t)),
            Some(Owner::Neutral) => pad("none", width, |s| p.dim(s)),
            None => pad("-", width, |s| s.to_string()),
        }
    }

    fn controller_word(&self, team: Team) -> &'static str {
        match self.state.controller(team) {
            Controller::Human => "human",
            Controller::Ai => "AI",
        }
    }

    /// The whole board.
    pub(crate) fn board(&self) -> Vec<String> {
        let p = self.out.paint;
        let s = &self.state;
        let mut v = Vec::new();
        v.push(p.dim(&"=".repeat(WIDTH)));
        let actor = self.human_actor().unwrap_or(s.acting_team());
        let scenario = if s.scenario == gc_core::setup::CUSTOM_SCENARIO { "custom".into() } else { s.scenario.clone() };
        let head = format!(
            "Turn {} | {} to act ({}) | {}, {}",
            s.turn,
            self.team_label(actor),
            self.controller_word(actor),
            names::era_name(&s.era),
            scenario
        );
        v.push(p.bold(&head));
        let credits: Vec<String> = Team::BOTH
            .iter()
            .map(|&t| {
                format!(
                    "{} {} {} cr ({})",
                    self.tc(t),
                    team_name(self.code(t)),
                    s.credits_of(t),
                    self.controller_word(t)
                )
            })
            .collect();
        v.push(format!("Credits: {}", credits.join(" | ")));
        v.push(self.victory_line());

        // Planet table.
        v.push(p.dim(&format!(
            "{:<4} {:<15} {:<6} {:<6} {:>4} {:>4} {:>5}",
            "Id", "Planet", "Owner", "Fleet", "Vic", "Def", "Turn"
        )));
        for planet in &self.era.planets {
            let base = self.era.bases.contains(&planet.id);
            let name = format!("{}{}", planet_name(&planet.id).unwrap_or(&planet.id), if base { " *" } else { "" });
            v.push(format!(
                "{:<4} {:<15} {} {} {:>4} {:>4} {:>5}",
                planet.id,
                name,
                self.owner_cell(&planet.id, 6),
                self.fleet_cell(&planet.id, 6),
                planet.value.victory,
                planet.value.defeat,
                planet.value.turn
            ));
        }
        v.push(p.dim("* base. Vic/Def: credits for winning/losing a ground battle there;"));
        v.push(p.dim("  Turn: income per battle while you own it."));

        let deep: Vec<(String, String)> = s
            .fleets
            .iter()
            .filter(|(n, _)| !self.era.is_planet(n))
            .map(|(n, f)| {
                let (who, painted) = match f {
                    FleetSlot::Team(t) => (self.code(*t).to_string(), self.tc(*t)),
                    FleetSlot::Contested => ("both".to_string(), p.error("both")),
                };
                (format!("{n} {who}"), format!("{n} {painted}"))
            })
            .collect();
        if deep.is_empty() {
            v.push("Deep space: no fleets".into());
        } else {
            v.extend(wrap("Deep space: ", &deep, ", ", WIDTH));
        }

        for t in Team::BOTH {
            let units: Vec<(String, String)> = self
                .rules
                .units
                .iter()
                .filter(|u| s.units[t.index()].contains(&u.id))
                .map(|u| (u.id.clone(), u.id.clone()))
                .collect();
            let prefix = format!("Units {}: ", self.code(t));
            let mut lines = wrap(&prefix, &units, ", ", WIDTH);
            if let Some(first) = lines.first_mut() {
                *first = first.replacen(&prefix, &format!("Units {}: ", self.tc(t)), 1);
            }
            v.extend(lines);
        }
        for t in Team::BOTH {
            v.push(format!("Cards {}: {}", self.tc(t), self.slots_text(t)));
        }
        if self.battles.is_empty() {
            v.push("Battles: none yet".into());
        } else {
            v.push("Battles:".into());
            let skip = self.battles.len().saturating_sub(RECENT_BATTLES);
            for b in &self.battles[skip..] {
                v.push(format!("  {b}"));
            }
        }
        v.push(p.dim(&"-".repeat(WIDTH)));
        v.extend(self.phase_lines());
        v
    }

    fn slots_text(&self, team: Team) -> String {
        self.state.bonus_slots[team.index()]
            .iter()
            .enumerate()
            .map(|(i, b)| format!("[{}] {}", i + 1, b.as_deref().unwrap_or("-")))
            .collect::<Vec<_>>()
            .join("  ")
    }

    fn victory_line(&self) -> String {
        let s = &self.state;
        let (c1, c2) = (s.planet_count(Team::One), s.planet_count(Team::Two));
        let owned = s.owners.values().filter(|o| o.team().is_some()).count() as u32;
        let limit = s.victory.planet_limit.unwrap_or(owned);
        let planets = format!("{} {c1}/{limit}, {} {c2}/{limit} planets", self.tc(Team::One), self.tc(Team::Two));
        match s.victory.kind {
            VictoryKind::Planets => format!("Victory: hold all {limit} owned planets: {planets}"),
            VictoryKind::BaseCapture => {
                let held = |t: Team| {
                    let base = self.era.base(t);
                    let state = if s.owner(base) == Some(Owner::Team(t)) { "held" } else { "lost" };
                    format!("{} base {} {state}", self.tc(t), planet_name(base).unwrap_or(base))
                };
                format!("Victory: capture the enemy base: {}, {}", held(Team::One), held(Team::Two))
            }
            VictoryKind::Turns(n) => {
                format!("Victory: most planets at turn {} (or all): {planets}", n.saturating_mul(2))
            }
            VictoryKind::Credits(n) => format!("Victory: first to {n} cr (or all planets): {planets}"),
        }
    }

    /// What is happening now and what the player can type.
    fn phase_lines(&self) -> Vec<String> {
        let p = self.out.paint;
        let s = &self.state;
        let attacker = s.active_team;
        let defender = attacker.other();
        let human = self.human_actor();
        let mut v = Vec::new();
        match &s.phase {
            Phase::Command => {
                let team = attacker;
                if human.is_some() {
                    v.extend(self.lane_lines(team));
                    let cost = match fleet_cost(self.rules, s, team) {
                        Some(c) => format!("next fleet {c} cr"),
                        None => "no more fleets".into(),
                    };
                    v.push(p.hint(&format!(
                        "{}: buy, slot, build ({cost}), move <to>, end; help for more",
                        self.code(team)
                    )));
                } else {
                    v.push(format!("{} is planning (AI).", self.team_label(team)));
                }
            }
            Phase::Moved { last_move } => {
                v.push(format!("{} moved {} -> {}.", self.tc(attacker), last_move.from, node_label(&last_move.to)));
                if human.is_some() {
                    v.push(p.hint("end finishes the turn; undo takes the move back."));
                }
            }
            Phase::BattlePending { node, undo } => {
                let kind = battle_kind(s, node);
                v.push(p.bold(&format!(
                    "BATTLE at {}: {} attacks {}, {} battle.",
                    node_label(node),
                    self.tc(attacker),
                    self.tc(defender),
                    kind_name(kind)
                )));
                if human.is_some() {
                    let retreat = if undo.is_some() { "; undo retreats" } else { "" };
                    v.push(p.hint(&format!("fight starts it{retreat}.")));
                }
            }
            Phase::BonusCard { node, kind, mission, defending } => {
                let team = if *defending { defender } else { attacker };
                v.push(p.bold(&format!(
                    "BATTLE at {}: {} attacks {}, {} mission {mission}.",
                    node_label(node),
                    self.tc(attacker),
                    self.tc(defender),
                    kind_name(*kind)
                )));
                let role = if *defending { "defender" } else { "attacker" };
                v.push(format!("{} ({role}) may play one bonus card:", self.team_label(team)));
                for (slot, bonus, weight) in slotted_cards(self.rules, s, team, mission) {
                    let note = if weight > 0.0 { "" } else { "  (cannot be played here)" };
                    v.push(format!("  [{}] {bonus:<22} weight {weight}{note}", slot + 1));
                }
                if human.is_some() {
                    v.push(p.hint("play <slot> plays a card; skip plays none."));
                }
            }
            Phase::Battle { node, kind, mission } => {
                v.push(p.bold(&format!(
                    "BATTLE at {}: {} attacks {}, {} mission {mission}.",
                    node_label(node),
                    self.tc(attacker),
                    self.tc(defender),
                    kind_name(*kind)
                )));
                let played = |t: Team| s.active_bonus[t.index()].clone().unwrap_or_else(|| "no card".into());
                v.push(format!(
                    "Cards played: {} {}, {} {}.",
                    self.tc(attacker),
                    played(attacker),
                    self.tc(defender),
                    played(defender)
                ));
                let chance = autoresolve::attacker_win_probability(self.rules, s, node, *kind, mission);
                v.push(format!("Auto-resolve odds: {} wins {:.0}%.", self.tc(attacker), chance * 100.0));
                if human.is_some() {
                    let you = self.perspective();
                    v.push(p.hint(&format!(
                        "Report the result: win ({} wins), lose ({} wins), or auto.",
                        self.code(you),
                        self.code(you.other())
                    )));
                }
            }
            Phase::Summary => {
                v.push("The battle is over.".into());
                if human.is_some() {
                    v.push(p.hint("end finishes the turn."));
                }
            }
            Phase::GameOver { winner } => v.push(p.good(&format!("GAME OVER: {} wins.", self.team_label(*winner)))),
        }
        v
    }

    /// The selected fleet and where its lanes lead.
    pub(crate) fn lane_lines(&self, team: Team) -> Vec<String> {
        let Some(from) = self.selected.as_deref() else {
            return vec![format!("{} has no fleet that can move: build <planet> makes one.", self.code(team))];
        };
        let items: Vec<(String, String)> = self
            .era
            .neighbours(from)
            .iter()
            .map(|n| {
                let mut what = Vec::new();
                match self.state.owner(n) {
                    Some(Owner::Team(t)) => what.push(format!("{} planet", self.code(t))),
                    Some(Owner::Neutral) => what.push("neutral planet".into()),
                    None => {}
                }
                match self.state.fleet(n) {
                    Some(FleetSlot::Team(t)) => what.push(format!("{} fleet", self.code(t))),
                    Some(FleetSlot::Contested) => what.push("both fleets".into()),
                    None => {}
                }
                if what.is_empty() {
                    what.push("empty".into());
                }
                let text = format!("{n} ({})", what.join(", "));
                (text.clone(), text)
            })
            .collect();
        let mut v = wrap(&format!("Fleet at {}: lanes to ", node_label(from)), &items, ", ", WIDTH);
        let others: Vec<&str> = self
            .state
            .fleets
            .iter()
            .filter(|(n, f)| **f == FleetSlot::Team(team) && n.as_str() != from)
            .map(|(n, _)| n.as_str())
            .collect();
        if !others.is_empty() {
            v.push(format!(
                "Other {} fleets: {} (select <node> shows their lanes)",
                self.code(team),
                others.join(", ")
            ));
        }
        v
    }

    /// `map`: every node, its owner and fleets, and its lanes.
    pub(crate) fn map_lines(&self) -> Vec<String> {
        let p = self.out.paint;
        let mut v = vec![p.dim(&format!("{:<9}{:<16}{:<6}{:<6}Lanes", "Node", "Name", "Owner", "Fleet"))];
        for (node, next) in &self.era.lanes {
            let name = planet_name(node).unwrap_or("");
            let prefix = format!("{node:<9}{name:<16}{}{}", self.owner_cell(node, 6), self.fleet_cell(node, 6));
            let plain_len = 9 + 16 + 6 + 6;
            let items: Vec<(String, String)> = next.iter().map(|n| (n.clone(), n.clone())).collect();
            let lines = wrap(&" ".repeat(plain_len), &items, ", ", WIDTH);
            for (i, l) in lines.into_iter().enumerate() {
                if i == 0 { v.push(format!("{prefix}{}", &l[plain_len..])) } else { v.push(l) }
            }
        }
        v
    }

    /// `units`: classes, prices and who owns them.
    pub(crate) fn unit_lines(&self) -> Vec<String> {
        let p = self.out.paint;
        let team = self.human_actor().unwrap_or(self.state.acting_team());
        let code = self.code(team);
        let mut v = vec![p.dim(&format!(
            "{:<10}{:>5}  {:<26}{:<6}{:<6}",
            "Unit",
            "Cost",
            format!("Class ({code})"),
            self.code(Team::One),
            self.code(Team::Two)
        ))];
        for u in &self.rules.units {
            let class = u.classes.get(code).map_or("-", String::as_str);
            let owned = |t: Team| if self.state.units[t.index()].contains(&u.id) { "owned" } else { "-" };
            v.push(format!("{:<10}{:>5}  {:<26}{:<6}{:<6}", u.id, u.cost, class, owned(Team::One), owned(Team::Two)));
        }
        v.push(format!(
            "{} has {} cr. buy <unit> buys a class for the rest of the game.",
            code,
            self.state.credits_of(team)
        ));
        v
    }

    /// `bonuses`: cards, prices and their mission weights.
    pub(crate) fn bonus_lines(&self) -> Vec<String> {
        let p = self.out.paint;
        let team = self.human_actor().unwrap_or(self.state.acting_team());
        let research = !self.rules.bonuses_start_researched;
        let mut v = Vec::new();
        if research {
            v.push(p.dim(&format!("{:<22}{:>5}{:>9} {:<5}Weights by mission", "Card", "Slot", "Research", "Have")));
        } else {
            v.push(p.dim(&format!("{:<22}{:>5}  Weights by mission", "Card", "Slot")));
        }
        for b in &self.rules.bonuses {
            let hints: Vec<(String, String)> =
                b.hints.iter().map(|(pat, w)| format!("{} {w}", pretty_pattern(pat))).map(|t| (t.clone(), t)).collect();
            let prefix = if research {
                let have = if self.state.researched[team.index()].contains(&b.id) { "yes" } else { "no" };
                format!("{:<22}{:>5}{:>9} {have:<5}", b.id, b.apply_cost, b.research_cost)
            } else {
                format!("{:<22}{:>5}  ", b.id, b.apply_cost)
            };
            v.extend(wrap(&prefix, &hints, ", ", WIDTH));
        }
        v.push("Weights: spa* = missions starting spa (space), *con = conquest, other = rest.".into());
        v.push("A card with weight 0 cannot be played in that mission.".into());
        for t in Team::BOTH {
            v.push(format!("Cards {}: {}", self.tc(t), self.slots_text(t)));
        }
        let mut how = String::from("slot <bonus> <slot> puts a card in a slot (a card there is lost).");
        if research {
            how.push_str(" research <bonus> first.");
        }
        v.push(how);
        v
    }

    /// `fleets`: every fleet and where a new one can be built.
    pub(crate) fn fleet_lines(&self) -> Vec<String> {
        let s = &self.state;
        let mut v = Vec::new();
        for t in Team::BOTH {
            let nodes: Vec<(String, String)> = s
                .fleets
                .iter()
                .filter(|(_, f)| **f == FleetSlot::Team(t))
                .map(|(n, _)| node_label(n))
                .map(|n| (n.clone(), n))
                .collect();
            let prefix = format!("{} fleets: ", self.code(t));
            if nodes.is_empty() {
                v.push(format!("{prefix}none"));
            } else {
                v.extend(wrap(&prefix, &nodes, ", ", WIDTH));
            }
        }
        let contested: Vec<&str> =
            s.fleets.iter().filter(|(_, f)| **f == FleetSlot::Contested).map(|(n, _)| n.as_str()).collect();
        if !contested.is_empty() {
            v.push(format!("Contested: {}", contested.join(", ")));
        }
        let team = self.human_actor().unwrap_or(s.acting_team());
        match fleet_cost(self.rules, s, team) {
            Some(c) => {
                let spots: Vec<&str> = self
                    .era
                    .planets
                    .iter()
                    .map(|p| p.id.as_str())
                    .filter(|p| s.owner(p) == Some(Owner::Team(team)) && s.fleet(p).is_none())
                    .collect();
                let spots = if spots.is_empty() { "nowhere".to_string() } else { spots.join(", ") };
                v.push(format!("Next {} fleet: {c} cr. build <planet> at: {spots}", self.code(team)));
            }
            None => v.push(format!("{} cannot build more fleets.", self.code(team))),
        }
        v
    }

    pub(crate) fn help_lines() -> Vec<String> {
        [
            "Commands. Names may be cut to an unambiguous prefix; slots count from 1.",
            "  status             redraw the board     map               all lanes",
            "  units              units and prices     buy <unit>        buy a unit class",
            "  bonuses            bonus cards          slot <bonus> <n>  put a card in slot n",
            "  research <bonus>   research a card (only when the rules need it)",
            "  fleets             fleets and price     build <planet>    build a fleet",
            "  select <node>      show its lanes       move [<from>] <to>  move a fleet",
            "  undo               take back the move   end               end your turn",
            "Battles:",
            "  fight              start the battle     play <n> / skip   bonus card",
            "  auto               engine decides       win / lose        report the result",
            "  winner <team>      report the winner by team code",
            "Other:",
            "  log [n|all]        event history        save <file>       save the game",
            "  help               this list            quit              leave (no autosave)",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }

    /// `rep won the ground battle at Tatooine (tat), defending (auto)` for a
    /// [`Event::BattleResolved`], `None` for other events.
    pub(crate) fn battle_summary(&self, e: &Event) -> Option<String> {
        let Event::BattleResolved { node, kind, attacker, winner, auto, .. } = e else { return None };
        let how = if *auto { "auto" } else { "reported" };
        let role = if winner == attacker { "attacking" } else { "defending" };
        Some(format!(
            "{} won the {} battle at {}, {role} ({how})",
            self.tc(*winner),
            kind_name(*kind),
            node_label(node)
        ))
    }

    /// The text for an event: one line, or two joined by `\n`.
    pub(crate) fn describe(&self, e: &Event) -> String {
        let p = self.out.paint;
        match e {
            Event::GameStarted { era, scenario, first_team, victory } => format!(
                "New game: {}, {}.\n{} moves first. Victory: {}.",
                names::era_name(era),
                names::scenario_label(scenario),
                self.team_label(*first_team),
                victory_text(*victory)
            ),
            Event::FleetPlaced { team, node } => format!("{} fleet starts at {}", self.tc(*team), node_label(node)),
            Event::UnitBought { team, unit, cost } => format!("{} bought {unit} for {cost} cr", self.tc(*team)),
            Event::BonusResearched { team, bonus, cost } => {
                format!("{} researched {bonus} for {cost} cr", self.tc(*team))
            }
            Event::BonusSlotted { team, bonus, slot, cost, replaced } => {
                let lost = replaced.as_ref().map(|r| format!(", replacing {r}")).unwrap_or_default();
                format!("{} put {bonus} in slot {} for {cost} cr{lost}", self.tc(*team), slot + 1)
            }
            Event::FleetBuilt { team, node, cost, contested } => {
                let c = if *contested { " (enemy fleet there: contested)" } else { "" };
                format!("{} built a fleet at {} for {cost} cr{c}", self.tc(*team), node_label(node))
            }
            Event::FleetMoved { team, from, to } => {
                format!("{} moved a fleet {from} -> {}", self.tc(*team), node_label(to))
            }
            Event::MoveUndone { team, from, to } => format!("{} took back the move {from} -> {to}", self.tc(*team)),
            Event::BattleStarted { attacker, defender, node, kind, mission } => format!(
                "{} attacks {} at {}: {} battle, mission {mission}",
                self.tc(*attacker),
                self.tc(*defender),
                node_label(node),
                kind_name(*kind)
            ),
            Event::BonusPlayed { team, bonus, weight, .. } => {
                format!("{} played {bonus} (weight {weight})", self.tc(*team))
            }
            Event::BonusSkipped { team } => format!("{} played no card", self.tc(*team)),
            Event::BattleResolved { battle_credits, planet_income, .. } => {
                let income = if planet_income.iter().any(|&i| i != 0) {
                    format!(
                        "; planet income {} +{}, {} +{}",
                        self.code(Team::One),
                        planet_income[0],
                        self.code(Team::Two),
                        planet_income[1]
                    )
                } else {
                    String::new()
                };
                format!(
                    "{}\nBattle credits {} +{}, {} +{}{income}",
                    self.battle_summary(e).unwrap_or_default(),
                    self.code(Team::One),
                    battle_credits[0],
                    self.code(Team::Two),
                    battle_credits[1]
                )
            }
            Event::PlanetCaptured { node, from, to } => {
                let who = |o: &Owner| match o {
                    Owner::Team(t) => self.tc(*t),
                    Owner::Neutral => "nobody".to_string(),
                };
                format!("{} passes from {} to {}", node_label(node), who(from), who(to))
            }
            Event::FleetDestroyed { team, node } => {
                format!("{} fleet destroyed at {}", self.tc(*team), node_label(node))
            }
            Event::TurnStarted { team, turn } => format!(
                "Turn {turn}: {} to act ({}) | credits {} {}, {} {}",
                self.team_label(*team),
                self.controller_word(*team),
                self.code(Team::One),
                self.state.credits_of(Team::One),
                self.code(Team::Two),
                self.state.credits_of(Team::Two)
            ),
            Event::GameOver { winner } => p.good(&format!("{} wins the war!", self.team_label(*winner))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_read_short() {
        assert_eq!(pretty_pattern("^spa"), "spa*");
        assert_eq!(pretty_pattern("con$"), "*con");
        assert_eq!(pretty_pattern(".*"), "other");
        assert_eq!(pretty_pattern("geo"), "*geo*");
    }
}
