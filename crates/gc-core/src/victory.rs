//! `this.CheckVictory` as installed by `main: SetVictoryPlanetLimit`,
//! `SetVictoryBaseCapture`, `SetVictoryTurnLimit` and `SetVictoryResourceLimit`.
//! It runs at the start of `main: NextTurn`.

use crate::rules::{Rules, Team};
use crate::state::{GameState, Owner, VictoryKind};

/// Runs the installed victory check, as `main: NextTurn` does, and returns
/// the winner. It may update the planet rule's closure state
/// ([`crate::state::Victory::planet_limit`]).
pub fn check_victory(rules: &Rules, state: &mut GameState) -> Option<Team> {
    match state.victory.kind {
        VictoryKind::Planets => planet_rule(state),
        VictoryKind::BaseCapture => base_capture(rules, state),
        VictoryKind::Turns(n) => {
            // `turnNumber >= 2n`: more planets, then more credits; a full tie
            // falls through to the planet rule (tail call).
            if state.turn >= n.saturating_mul(2) {
                let (c1, c2) = (state.planet_count(Team::One), state.planet_count(Team::Two));
                if c2 < c1 {
                    return Some(Team::One);
                }
                if c1 < c2 {
                    return Some(Team::Two);
                }
                let (r1, r2) = (state.credits[0], state.credits[1]);
                if r2 < r1 {
                    return Some(Team::One);
                }
                if r1 < r2 {
                    return Some(Team::Two);
                }
            }
            planet_rule(state)
        }
        VictoryKind::Credits(n) => {
            // `for team, credits in teamResources`: team 1 is checked first.
            for team in Team::BOTH {
                if state.credits_of(team) >= n {
                    return Some(team);
                }
            }
            planet_rule(state)
        }
    }
}

/// The closure of `SetVictoryPlanetLimit(nil)`.
///
/// On its first call (`limit` nil) it counts every planet with an owner into
/// `limit`; that call also requires the team that owns them all to face no
/// enemy fleet (`fleetPtr[3 - team]` empty). Later calls only need
/// `count >= limit`. The engine iterates planets in id order; the original
/// uses `pairs()` order, which cannot change the result because only one
/// team can reach the limit.
fn planet_rule(state: &mut GameState) -> Option<Team> {
    let first = state.victory.planet_limit.is_none();
    let limit = match state.victory.planet_limit {
        Some(l) => l,
        None => {
            let l = state.owners.values().filter(|o| o.team().is_some()).count() as u32;
            state.victory.planet_limit = Some(l);
            l
        }
    };
    let mut counts = [0u32; 2];
    for owner in state.owners.values() {
        let Owner::Team(team) = *owner else { continue };
        counts[team.index()] += 1;
        if limit <= counts[team.index()] {
            if first && state.has_any_fleet(team.other()) {
                return None;
            }
            return Some(team);
        }
    }
    None
}

/// `SetVictoryBaseCapture`: team 2 wins when team 1's base is not team 1's,
/// else team 1 wins when team 2's base is not team 2's.
fn base_capture(rules: &Rules, state: &GameState) -> Option<Team> {
    let era = rules.era(&state.era)?;
    if state.owner(era.base(Team::One)) != Some(Owner::Team(Team::One)) {
        return Some(Team::Two);
    }
    if state.owner(era.base(Team::Two)) != Some(Owner::Team(Team::Two)) {
        return Some(Team::One);
    }
    None
}
