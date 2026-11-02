//! Words for the interface: one line per [`Event`] for the log and the
//! toasts, the victory rule's progress, short forms of bonus hints.

use gc_core::rules::Era;
use gc_core::state::VictoryKind;
use gc_core::{Event, GameState, Owner, Team};

use crate::names::{self, node_label, planet_name, team_name};
use crate::view::kind_name;

/// A Lua hint pattern in short form: `^spa` is `spa*`, `con$` is `*con`,
/// `.*` is `other`.
pub fn pretty_pattern(p: &str) -> String {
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

/// The victory rule in a few words.
pub fn victory_text(kind: VictoryKind) -> String {
    match kind {
        VictoryKind::Planets => "conquer every planet".into(),
        VictoryKind::BaseCapture => "capture the enemy base".into(),
        VictoryKind::Turns(n) => format!("most planets after {n} turns each"),
        VictoryKind::Credits(n) => format!("first to {n} credits"),
    }
}

/// `Republic (rep)`.
pub fn team_label(era: &Era, team: Team) -> String {
    let code = &era.team_codes[team.index()];
    format!("{} ({code})", team_name(code))
}

/// The victory rule's progress, e.g. `Hold all 12 owned planets: rep 6/12, cis 6/12`.
pub fn victory_progress(era: &Era, state: &GameState) -> String {
    let code = |t: Team| era.team_codes[t.index()].as_str();
    let (c1, c2) = (state.planet_count(Team::One), state.planet_count(Team::Two));
    let owned = state.owners.values().filter(|o| o.team().is_some()).count() as u32;
    let limit = state.victory.planet_limit.unwrap_or(owned);
    let planets = format!("{} {c1}/{limit}, {} {c2}/{limit} planets", code(Team::One), code(Team::Two));
    match state.victory.kind {
        VictoryKind::Planets => format!("Hold all {limit} owned planets: {planets}"),
        VictoryKind::BaseCapture => {
            let held = |t: Team| {
                let base = era.base(t);
                let s = if state.owner(base) == Some(Owner::Team(t)) { "held" } else { "lost" };
                format!("{} base {} {s}", code(t), planet_name(base).unwrap_or(base))
            };
            format!("Capture the enemy base: {}, {}", held(Team::One), held(Team::Two))
        }
        VictoryKind::Turns(n) => format!("Most planets at turn {} (or all): {planets}", n.saturating_mul(2)),
        VictoryKind::Credits(n) => {
            format!(
                "First to {n} cr (or all planets): {} {}/{n}, {} {}/{n}",
                code(Team::One),
                state.credits_of(Team::One),
                code(Team::Two),
                state.credits_of(Team::Two)
            )
        }
    }
}

/// The text for an event, one line. `state` is the state after it.
pub fn describe(era: &Era, e: &Event) -> String {
    let code = |t: &Team| era.team_codes[t.index()].clone();
    match e {
        Event::GameStarted { era: era_id, scenario, first_team, victory } => format!(
            "New game: {}, {}. {} moves first. Victory: {}.",
            names::era_name(era_id),
            names::scenario_label(scenario),
            team_label(era, *first_team),
            victory_text(*victory)
        ),
        Event::FleetPlaced { team, node } => format!("{} fleet starts at {}", code(team), node_label(node)),
        Event::UnitBought { team, unit, cost } => format!("{} bought {unit} for {cost} cr", code(team)),
        Event::BonusResearched { team, bonus, cost } => format!("{} researched {bonus} for {cost} cr", code(team)),
        Event::BonusSlotted { team, bonus, slot, cost, replaced } => {
            let lost = replaced.as_ref().map(|r| format!(", replacing {r}")).unwrap_or_default();
            format!("{} put {bonus} in slot {} for {cost} cr{lost}", code(team), slot + 1)
        }
        Event::FleetBuilt { team, node, cost, contested } => {
            let c = if *contested { " (enemy fleet there: contested)" } else { "" };
            format!("{} built a fleet at {} for {cost} cr{c}", code(team), node_label(node))
        }
        Event::FleetMoved { team, from, to } => format!("{} moved a fleet {from} -> {}", code(team), node_label(to)),
        Event::MoveUndone { team, from, to } => format!("{} took back the move {from} -> {to}", code(team)),
        Event::BattleStarted { attacker, defender, node, kind, mission } => format!(
            "{} attacks {} at {}: {} battle, mission {mission}",
            code(attacker),
            code(defender),
            node_label(node),
            kind_name(*kind)
        ),
        Event::BonusPlayed { team, bonus, weight, .. } => format!("{} played {bonus} (weight {weight})", code(team)),
        Event::BonusSkipped { team } => format!("{} played no card", code(team)),
        Event::BattleResolved { node, kind, attacker, winner, auto, battle_credits, planet_income, .. } => {
            let how = if *auto { "auto-resolved" } else { "reported" };
            let role = if winner == attacker { "attacking" } else { "defending" };
            let income = if planet_income.iter().any(|&i| i != 0) {
                format!(
                    "; income {} +{}, {} +{}",
                    code(&Team::One),
                    planet_income[0],
                    code(&Team::Two),
                    planet_income[1]
                )
            } else {
                String::new()
            };
            format!(
                "{} won the {} battle at {}, {role} ({how}); credits {} +{}, {} +{}{income}",
                code(winner),
                kind_name(*kind),
                node_label(node),
                code(&Team::One),
                battle_credits[0],
                code(&Team::Two),
                battle_credits[1]
            )
        }
        Event::PlanetCaptured { node, from, to } => {
            let who = |o: &Owner| match o {
                Owner::Team(t) => code(t),
                Owner::Neutral => "nobody".to_string(),
            };
            format!("{} passes from {} to {}", node_label(node), who(from), who(to))
        }
        Event::FleetDestroyed { team, node } => format!("{} fleet destroyed at {}", code(team), node_label(node)),
        Event::TurnStarted { team, turn } => format!("Turn {turn}: {} to act", team_label(era, *team)),
        Event::GameOver { winner } => format!("{} wins the war!", team_label(era, *winner)),
    }
}

/// Whether an event is worth a toast (the log keeps everything).
pub fn is_toast_worthy(e: &Event) -> bool {
    matches!(
        e,
        Event::BattleStarted { .. }
            | Event::BattleResolved { .. }
            | Event::PlanetCaptured { .. }
            | Event::FleetDestroyed { .. }
            | Event::TurnStarted { .. }
            | Event::GameOver { .. }
            | Event::FleetBuilt { .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::tests::tiny_game;

    #[test]
    fn patterns_read_short() {
        assert_eq!(pretty_pattern("^spa"), "spa*");
        assert_eq!(pretty_pattern("con$"), "*con");
        assert_eq!(pretty_pattern(".*"), "other");
        assert_eq!(pretty_pattern("geo"), "*geo*");
    }

    #[test]
    fn events_and_progress_read_well() {
        let (rules, state) = tiny_game();
        let era = &rules.eras["cw"];
        let e = Event::FleetMoved { team: Team::One, from: "aaa".into(), to: "tat".into() };
        assert_eq!(describe(era, &e), "rep moved a fleet aaa -> Tatooine (tat)");
        assert_eq!(victory_progress(era, &state), "Hold all 3 owned planets: rep 1/3, cis 2/3 planets");
        assert!(is_toast_worthy(&Event::GameOver { winner: Team::Two }));
        assert!(!is_toast_worthy(&e));
    }
}
