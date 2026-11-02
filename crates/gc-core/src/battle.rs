//! Battle rules: bonus card weights (`battle_card: Enter`), the AI's card
//! draw, and `main: ApplyBattleResult`.

use crate::event::Event;
use crate::luapat;
use crate::rules::{Bonus, Era, Rules, Team};
use crate::state::{BattleKind, FleetSlot, GameState, Owner};

/// The card's weight for `mission`: the weight of the first hint whose
/// pattern `string.find`s in the mission name, 0 when none does
/// (`battle_card: Enter`). A weight of 0 means the card cannot be played.
/// Invalid patterns (rejected by [`crate::setup::validate_rules`]) never match.
pub fn bonus_weight(bonus: &Bonus, mission: &str) -> f32 {
    bonus.hints.iter().find(|(pat, _)| luapat::is_match(mission, pat).unwrap_or(false)).map_or(0.0, |&(_, w)| w)
}

/// The slotted cards of `team` with their weights for `mission`, in slot
/// order (`useActive`): `(slot, bonus id, weight)`. Unknown ids get weight 0.
pub fn slotted_cards(rules: &Rules, state: &GameState, team: Team, mission: &str) -> Vec<(usize, String, f32)> {
    state.bonus_slots[team.index()]
        .iter()
        .enumerate()
        .filter_map(|(slot, b)| {
            let id = b.as_ref()?;
            let weight = rules.bonus(id).map_or(0.0, |bonus| bonus_weight(bonus, mission));
            Some((slot, id.clone(), weight))
        })
        .collect()
}

/// The original AI's card choice (`battle_card: Enter` [165]-[203]): with
/// `S = 2 + sum of weights`, draw `r = random() * S` and take the first card
/// for which `r - weight` (accumulated) drops to 0 or below. So card `i` is
/// played with probability `weight_i / S` and no card with `2 / S`.
/// Returns the index into `cards`.
pub fn ai_pick_card(cards: &[(usize, String, f32)], draw: f64) -> Option<usize> {
    let total: f64 = 2.0 + cards.iter().map(|c| f64::from(c.2)).sum::<f64>();
    let mut r = draw * total;
    for (i, c) in cards.iter().enumerate() {
        r -= f64::from(c.2);
        if r <= 0.0 {
            return Some(i);
        }
    }
    None
}

/// The battle type at `node`: space when both fleets are there (`planetFleet == 0`).
pub fn battle_kind(state: &GameState, node: &str) -> BattleKind {
    if state.fleet(node) == Some(FleetSlot::Contested) { BattleKind::Space } else { BattleKind::Ground }
}

/// Error from [`apply_battle_result`]: the state names a planet the rules lack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownPlanet(pub String);

/// Whether [`apply_battle_result`] can run at `node`: a ground battle needs
/// the node and every team-owned planet (the income walk) in `era`, which a
/// hand-edited save may break. A space battle reads neither.
pub fn check_battle_result(era: &Era, state: &GameState, node: &str) -> Result<(), UnknownPlanet> {
    if battle_kind(state, node) == BattleKind::Space {
        return Ok(());
    }
    let owned = state.owners.iter().filter(|(_, o)| matches!(o, Owner::Team(_))).map(|(p, _)| p.as_str());
    match std::iter::once(node).chain(owned).find(|p| !era.is_planet(p)) {
        Some(p) => Err(UnknownPlanet(p.to_string())),
        None => Ok(()),
    }
}

/// `main: ApplyBattleResult(planet, winner)`. Returns the events; the state
/// is untouched when it fails.
///
/// * Space battle (node contested): winner gets `spaceValue.victory`, loser
///   `spaceValue.defeat`; no ownership change and no planet income.
/// * Ground battle: the planet goes to the winner, except the loser's base,
///   which turns neutral. Winner gets `planetValue.victory`, loser
///   `planetValue.defeat`, and each team the sum of `planetValue.turn` of
///   the planets it owns afterwards.
/// * The loser's fleet at the node is destroyed.
/// * The node is pushed to the front of `recentPlanets` (kept to three) if
///   it is owned afterwards.
pub fn apply_battle_result(
    era: &Era,
    state: &mut GameState,
    node: &str,
    winner: Team,
    auto: bool,
) -> Result<Vec<Event>, UnknownPlanet> {
    let loser = winner.other();
    let kind = battle_kind(state, node);
    let mut battle = [0i32; 2];
    let mut income = [0i32; 2];
    let mut owner_after = None;
    let mut events = Vec::new();

    match kind {
        BattleKind::Space => {
            battle[winner.index()] = era.space_value.victory;
            battle[loser.index()] = era.space_value.defeat;
        }
        BattleKind::Ground => {
            let planet = era.planet(node).ok_or_else(|| UnknownPlanet(node.to_string()))?;
            let new_owner = if node == era.base(loser) { Owner::Neutral } else { Owner::Team(winner) };
            // Compute income on the post-battle ownership before touching the state.
            let mut income_calc = [0i32; 2];
            for (p, &o) in &state.owners {
                let o = if p == node { new_owner } else { o };
                if let Owner::Team(t) = o {
                    let turn = era.planet(p).ok_or_else(|| UnknownPlanet(p.clone()))?.value.turn;
                    income_calc[t.index()] = income_calc[t.index()].saturating_add(turn);
                }
            }
            if !state.owners.contains_key(node) {
                // A planet without an owner entry still gets one, as `planetTeam[p] = ...` would.
                if let Owner::Team(t) = new_owner {
                    income_calc[t.index()] = income_calc[t.index()].saturating_add(planet.value.turn);
                }
            }
            income = income_calc;
            battle[winner.index()] = planet.value.victory;
            battle[loser.index()] = planet.value.defeat;
            let before = state.owners.insert(node.to_string(), new_owner);
            if let Some(from) = before
                && from != new_owner
            {
                events.push(Event::PlanetCaptured { node: node.to_string(), from, to: new_owner });
            }
            owner_after = Some(new_owner);
        }
    }

    for t in Team::BOTH {
        let gain = battle[t.index()].saturating_add(income[t.index()]);
        state.credits[t.index()] = state.credits[t.index()].saturating_add(gain);
    }

    // DestroyFleet(loser, planet).
    match state.fleet(node) {
        Some(FleetSlot::Contested) => {
            state.fleets.insert(node.to_string(), FleetSlot::Team(winner));
            events.push(Event::FleetDestroyed { team: loser, node: node.to_string() });
        }
        Some(FleetSlot::Team(t)) if t == loser => {
            state.fleets.remove(node);
            events.push(Event::FleetDestroyed { team: loser, node: node.to_string() });
        }
        _ => {}
    }

    if matches!(state.owner(node), Some(Owner::Team(_))) {
        state.recent_planets.truncate(2);
        state.recent_planets.insert(0, node.to_string());
    }

    events.insert(
        0,
        Event::BattleResolved {
            node: node.to_string(),
            kind,
            attacker: state.active_team,
            winner,
            auto,
            battle_credits: battle,
            planet_income: income,
            owner_after,
        },
    );
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bonus(hints: &[(&str, f32)]) -> Bonus {
        Bonus {
            id: "x".into(),
            effect: "x".into(),
            research_cost: 100,
            apply_cost: 20,
            hints: hints.iter().map(|&(p, w)| (p.to_string(), w)).collect(),
        }
    }

    #[test]
    fn first_matching_hint_wins() {
        // leadership: `^spa` 0, `con$` 3, `.*` 2 (docs/gc-rules.md section 4).
        let b = bonus(&[("^spa", 0.0), ("con$", 3.0), (".*", 2.0)]);
        assert_eq!(bonus_weight(&b, "spa3c_ass"), 0.0);
        assert_eq!(bonus_weight(&b, "tat2c_con"), 3.0);
        assert_eq!(bonus_weight(&b, "tat2c_ctf"), 2.0);
        assert_eq!(bonus_weight(&bonus(&[("^zzz", 1.0)]), "tat2c_con"), 0.0);
    }

    #[test]
    fn ai_pick_follows_the_cumulative_draw() {
        let cards = vec![(0, "a".to_string(), 3.0), (2, "b".to_string(), 1.0)];
        // S = 2 + 4 = 6.
        assert_eq!(ai_pick_card(&cards, 0.0), Some(0));
        assert_eq!(ai_pick_card(&cards, 0.49), Some(0)); // r = 2.94
        assert_eq!(ai_pick_card(&cards, 0.5), Some(0)); // r = 3.0 -> 0 after card a
        assert_eq!(ai_pick_card(&cards, 0.6), Some(1)); // r = 3.6
        assert_eq!(ai_pick_card(&cards, 0.67), None); // r = 4.02
        assert_eq!(ai_pick_card(&[], 0.0), None);
        // A weight-0 card is never drawn unless the draw is exactly 0.
        let zero = vec![(0, "z".to_string(), 0.0)];
        assert_eq!(ai_pick_card(&zero, 0.1), None);
    }
}
