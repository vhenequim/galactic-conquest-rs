//! What the map shows for a game state: owner colours, markers per node,
//! where the selected fleet may go, who must act. Pure functions of the
//! rules and the state, so they are tested without a window or GPU.

use bevy::color::{Color, Srgba};
use gc_core::battle::battle_kind;
use gc_core::rules::{Era, NodeId};
use gc_core::{Action, BattleKind, Controller, FleetSlot, GameState, Owner, Phase, Rules, Team, legal_actions};

/// Grey of neutral planets (a base lost in a ground battle).
pub const NEUTRAL: Srgba = Srgba::rgb(0.62, 0.62, 0.62);
/// Lanes nobody is looking at.
pub const LANE: Srgba = Srgba::new(0.45, 0.56, 0.78, 0.45);
/// A lane the selected fleet may take to a node without a fight.
pub const LANE_MOVE: Srgba = Srgba::rgb(0.35, 1.0, 0.45);
/// A lane the selected fleet may take into a battle.
pub const LANE_ATTACK: Srgba = Srgba::rgb(1.0, 0.35, 0.25);
/// Marker of a node where both teams' fleets are.
pub const CONTESTED: Srgba = Srgba::rgb(1.0, 0.2, 0.15);

/// The colour of a side, by team code. Unknown codes fall back to the team
/// number (team 1 blue, team 2 red), so a modded era still reads clearly.
pub fn team_color(code: &str, team: Team) -> Srgba {
    match code {
        "rep" => Srgba::rgb(0.33, 0.66, 1.0),
        "cis" => Srgba::rgb(1.0, 0.38, 0.30),
        "all" => Srgba::rgb(1.0, 0.62, 0.22),
        "imp" => Srgba::rgb(0.55, 0.75, 1.0),
        _ => match team {
            Team::One => Srgba::rgb(0.33, 0.66, 1.0),
            Team::Two => Srgba::rgb(1.0, 0.38, 0.30),
        },
    }
}

/// The colour of `team` in `era`.
pub fn era_team_color(era: &Era, team: Team) -> Srgba {
    team_color(&era.team_codes[team.index()], team)
}

/// The colour a planet's ring is drawn in: the owner's team colour, grey
/// when neutral, `None` for deep-space nodes (they have no owner).
pub fn owner_color(era: &Era, state: &GameState, node: &str) -> Option<Srgba> {
    match state.owner(node)? {
        Owner::Team(t) => Some(era_team_color(era, t)),
        Owner::Neutral => Some(NEUTRAL),
    }
}

/// `Color` from an [`Srgba`] with its alpha scaled by `alpha`.
pub fn faded(c: Srgba, alpha: f32) -> Color {
    Color::Srgba(Srgba { alpha: c.alpha * alpha, ..c })
}

/// Everything the map draws at one node of the era.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeView {
    pub id: NodeId,
    /// `None` for deep-space nodes.
    pub owner: Option<Owner>,
    /// The team whose base this planet is.
    pub base_of: Option<Team>,
    /// Teams with a fleet here, team 1 first.
    pub fleets: Vec<Team>,
    /// Both teams' fleets are here: a space battle is due.
    pub contested: bool,
}

impl NodeView {
    pub fn is_planet(&self) -> bool {
        self.owner.is_some()
    }
}

/// The teams with a fleet on a node.
pub fn fleet_teams(slot: Option<FleetSlot>) -> Vec<Team> {
    match slot {
        None => Vec::new(),
        Some(FleetSlot::Team(t)) => vec![t],
        Some(FleetSlot::Contested) => Team::BOTH.to_vec(),
    }
}

/// One [`NodeView`] per node of the era's lane map, in id order.
pub fn node_views(era: &Era, state: &GameState) -> Vec<NodeView> {
    era.lanes
        .keys()
        .map(|id| {
            let slot = state.fleet(id);
            NodeView {
                id: id.clone(),
                owner: if era.is_planet(id) { state.owner(id) } else { None },
                base_of: Team::BOTH.into_iter().find(|&t| era.base(t) == id),
                fleets: fleet_teams(slot),
                contested: slot == Some(FleetSlot::Contested),
            }
        })
        .collect()
}

/// Every lane of the era once, as `(a, b)` with `a < b`.
pub fn lane_pairs(era: &Era) -> Vec<(NodeId, NodeId)> {
    let mut pairs: Vec<(NodeId, NodeId)> = era
        .lanes
        .iter()
        .flat_map(|(a, next)| {
            next.iter().map(move |b| if a < b { (a.clone(), b.clone()) } else { (b.clone(), a.clone()) })
        })
        .collect();
    pairs.sort();
    pairs.dedup();
    pairs
}

/// What moving the selected fleet to a node leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    /// A move without a fight.
    Move,
    /// An enemy planet or fleet: the move starts a battle.
    Attack,
}

/// The nodes the fleet at `from` may move to now, as the engine allows
/// (only legal [`Action::MoveFleet`]s), with what each leads to.
pub fn destinations(rules: &Rules, state: &GameState, from: &str) -> Vec<(NodeId, Destination)> {
    let team = state.acting_team();
    legal_actions(rules, state)
        .into_iter()
        .filter_map(|a| match a {
            Action::MoveFleet { from: f, to } if f == from => {
                let enemy_planet = state.owner(&to) == Some(Owner::Team(team.other()));
                let enemy_fleet = state.fleet(&to).is_some_and(|s| s.has(team.other()));
                let kind = if enemy_planet || enemy_fleet { Destination::Attack } else { Destination::Move };
                Some((to, kind))
            }
            _ => None,
        })
        .collect()
}

/// Nodes where the acting team has a fleet that can move now.
pub fn movable_fleets(rules: &Rules, state: &GameState) -> Vec<NodeId> {
    let mut v: Vec<NodeId> = legal_actions(rules, state)
        .into_iter()
        .filter_map(|a| match a {
            Action::MoveFleet { from, .. } => Some(from),
            _ => None,
        })
        .collect();
    v.dedup();
    v
}

/// The human who must act now, `None` when the AI acts (or the game is
/// over). A battle waits for a human whenever either side is human, as the
/// result is reported by a person (or auto-resolved at their request).
pub fn human_actor(state: &GameState) -> Option<Team> {
    if state.is_over() {
        return None;
    }
    if let Phase::Battle { .. } = state.phase {
        let attacker = state.active_team;
        return [attacker, attacker.other()].into_iter().find(|&t| state.controller(t) == Controller::Human);
    }
    let team = state.acting_team();
    (state.controller(team) == Controller::Human).then_some(team)
}

/// The side "won" and "lost" refer to in a battle: the human in it, or the
/// attacker when both (or neither) are human.
pub fn perspective(state: &GameState) -> Team {
    let attacker = state.active_team;
    let defender = attacker.other();
    if state.controller(attacker) != Controller::Human && state.controller(defender) == Controller::Human {
        defender
    } else {
        attacker
    }
}

/// The battle being fought or about to be: node and kind.
pub fn current_battle(state: &GameState) -> Option<(NodeId, BattleKind)> {
    match &state.phase {
        Phase::BattlePending { node, .. } => Some((node.clone(), battle_kind(state, node))),
        Phase::BonusCard { node, kind, .. } | Phase::Battle { node, kind, .. } => Some((node.clone(), *kind)),
        _ => None,
    }
}

/// `space` or `ground`.
pub fn kind_name(kind: BattleKind) -> &'static str {
    match kind {
        BattleKind::Space => "space",
        BattleKind::Ground => "ground",
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;

    use gc_core::rules::{
        AiTuning, BattleValue, Bonus, Era, FleetSetup, Planet, PlanetValue, Rules, Scenario, UnitType,
    };
    use gc_core::{GameSetup, SetupMode, new_game};

    use super::*;

    /// A four-node era: planets `aaa` (team 1 base), `bbb` (team 2 base),
    /// `ccc`, and the deep-space node `star1`, lanes a-star1-b, a-c, c-b.
    pub(crate) fn tiny_rules() -> Rules {
        let planet = |id: &str| Planet {
            id: id.into(),
            missions: BTreeMap::from([("con".to_string(), vec![format!("{id}1c_con")])]),
            value: PlanetValue { victory: 20, defeat: 10, turn: 5 },
        };
        let lanes: BTreeMap<String, Vec<String>> = [
            ("aaa", vec!["star1", "ccc"]),
            ("bbb", vec!["star1", "ccc"]),
            ("ccc", vec!["aaa", "bbb"]),
            ("star1", vec!["aaa", "bbb"]),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.into_iter().map(String::from).collect()))
        .collect();
        let era = Era {
            id: "cw".into(),
            team_codes: ["rep".into(), "cis".into()],
            planets: vec![planet("aaa"), planet("bbb"), planet("ccc")],
            lanes,
            space_missions: vec!["spa1g_ass".into()],
            space_value: BattleValue { victory: 30, defeat: 10 },
            bases: ["aaa".into(), "bbb".into()],
            start_planets: [vec!["aaa".into()], vec!["bbb".into()]],
            fleet_models: ["gal_prp_assaultship".into(), "gal_prp_fedcruiser".into()],
            hidden_entities: vec!["gal_prp_death_star".into()],
        };
        let scenario = Scenario {
            id: "rep".into(),
            era: "cw".into(),
            human_teams: vec![Team::One],
            ownership: BTreeMap::from([
                ("aaa".to_string(), Team::One),
                ("bbb".to_string(), Team::Two),
                ("ccc".to_string(), Team::Two),
            ]),
            fleets: FleetSetup::Fixed(BTreeMap::from([("aaa".to_string(), Team::One), ("bbb".to_string(), Team::Two)])),
        };
        Rules {
            eras: BTreeMap::from([("cw".to_string(), era)]),
            scenarios: BTreeMap::from([("rep".to_string(), scenario)]),
            start_credits: [100, 100],
            units: vec![UnitType { id: "marine".into(), cost: 40, classes: BTreeMap::new() }],
            bonuses: vec![Bonus {
                id: "leadership".into(),
                effect: "leadership".into(),
                research_cost: 0,
                apply_cost: 20,
                hints: vec![("^spa".into(), 0.0), (".*".into(), 1.0)],
            }],
            bonus_slots: 3,
            bonuses_start_researched: true,
            fleet_costs: vec![50, 100, 150],
            ai: AiTuning { turncount: 1.0, fleetscore: 1.0, enemyvaluescale: 1.0, threatscale: 1.0, aggression: 1.0 },
        }
    }

    pub(crate) fn tiny_game() -> (Rules, GameState) {
        let rules = tiny_rules();
        let setup = GameSetup { mode: SetupMode::Scenario("rep".into()), controllers: None, seed: 3 };
        let (state, _) = new_game(&rules, &setup).expect("tiny rules set up");
        (rules, state)
    }

    #[test]
    fn owners_have_team_colours_and_neutral_is_grey() {
        let (rules, mut state) = tiny_game();
        let era = &rules.eras["cw"];
        assert_eq!(owner_color(era, &state, "aaa"), Some(team_color("rep", Team::One)));
        assert_eq!(owner_color(era, &state, "bbb"), Some(team_color("cis", Team::Two)));
        assert_eq!(owner_color(era, &state, "star1"), None);
        state.owners.insert("ccc".into(), Owner::Neutral);
        assert_eq!(owner_color(era, &state, "ccc"), Some(NEUTRAL));
        assert_ne!(team_color("rep", Team::One), team_color("cis", Team::Two));
        assert_ne!(team_color("all", Team::One), team_color("imp", Team::Two));
        assert_eq!(team_color("zzz", Team::Two), team_color("cis", Team::Two));
    }

    #[test]
    fn node_views_mark_bases_fleets_and_contests() {
        let (rules, mut state) = tiny_game();
        let era = &rules.eras["cw"];
        state.fleets.insert("star1".into(), FleetSlot::Contested);
        let views = node_views(era, &state);
        let ids: Vec<&str> = views.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, ["aaa", "bbb", "ccc", "star1"]);
        assert_eq!(views[0].base_of, Some(Team::One));
        assert_eq!(views[0].fleets, vec![Team::One]);
        assert!(views[0].is_planet());
        assert_eq!(views[2].base_of, None);
        assert!(views[2].fleets.is_empty());
        assert!(!views[3].is_planet());
        assert!(views[3].contested);
        assert_eq!(views[3].fleets, vec![Team::One, Team::Two]);
    }

    #[test]
    fn lanes_are_listed_once() {
        let rules = tiny_rules();
        let pairs = lane_pairs(&rules.eras["cw"]);
        let want: Vec<(String, String)> = [("aaa", "ccc"), ("aaa", "star1"), ("bbb", "ccc"), ("bbb", "star1")]
            .into_iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        assert_eq!(pairs, want);
    }

    #[test]
    fn destinations_follow_the_engine() {
        let (rules, mut state) = tiny_game();
        // Team 1 acts first in the tiny scenario.
        assert_eq!(state.acting_team(), Team::One);
        let mut d = destinations(&rules, &state, "aaa");
        d.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(d, vec![("ccc".to_string(), Destination::Attack), ("star1".to_string(), Destination::Move)]);
        // No fleet of the acting team at bbb: nothing to highlight.
        assert!(destinations(&rules, &state, "bbb").is_empty());
        assert_eq!(movable_fleets(&rules, &state), vec!["aaa".to_string()]);
        // An enemy fleet in deep space turns the move into an attack.
        state.fleets.insert("star1".into(), FleetSlot::Team(Team::Two));
        let d = destinations(&rules, &state, "aaa");
        assert!(d.contains(&("star1".to_string(), Destination::Attack)));
        // After the move nothing is movable any more.
        gc_core::apply(&rules, &mut state, Action::MoveFleet { from: "aaa".into(), to: "star1".into() }).unwrap();
        assert!(destinations(&rules, &state, "star1").is_empty());
        assert!(movable_fleets(&rules, &state).is_empty());
    }

    #[test]
    fn humans_act_and_battles_wait_for_them() {
        let (_rules, mut state) = tiny_game();
        assert_eq!(human_actor(&state), Some(Team::One));
        state.active_team = Team::Two;
        assert_eq!(human_actor(&state), None);
        state.phase = Phase::Battle { node: "aaa".into(), kind: BattleKind::Ground, mission: "aaa1c_con".into() };
        // Team 2 (AI) attacks; the human defender reports the result.
        assert_eq!(human_actor(&state), Some(Team::One));
        assert_eq!(perspective(&state), Team::One);
        assert_eq!(current_battle(&state), Some(("aaa".to_string(), BattleKind::Ground)));
        state.controllers = [Controller::Ai; 2];
        assert_eq!(human_actor(&state), None);
    }
}
