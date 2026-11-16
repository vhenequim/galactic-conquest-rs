//! How a team's soldiers form squads (`docs/design/s3-classes.md` 3.9).
//! Owned by the **squads-orders** module, which forms squads from setup
//! slots with the human in Republic squad 0 (all-bot matches form exactly
//! the same squads). The skeleton moved today's rule here unchanged:
//! squads of the team's `squad_size`, bots in id order, the human a free
//! agent.

use battle_sim::rng::{SimRng, tag};
use battle_sim::{MatchView, TeamId};

use crate::squad::{SQUAD_PERIOD, Squad};

/// The squads of a match and each soldier's squad (by soldier index).
pub fn form_squads(view: &MatchView<'_>, seed: u64) -> (Vec<Squad>, Vec<Option<usize>>) {
    let roster: Vec<_> = view.roster().collect();
    // Squads per team of the team's squad size (4; the CIS 5), bots in id
    // order (the human is a free agent). A CIS team is laid out
    // [B1, B1, B1, B1, B2] per squad, so each chunk of 5 holds one B2,
    // also when the human takes soldier 0.
    let mut squads = Vec::new();
    let mut squad_of = vec![None; roster.len()];
    for team in [TeamId::ONE, TeamId::TWO] {
        let members: Vec<_> = roster
            .iter()
            .filter(|r| r.team == team && r.control == battle_sim::soldier::Control::Bot)
            .map(|r| r.id)
            .collect();
        let size = usize::from(view.setup().team(team).squad_size.max(1));
        for chunk in members.chunks(size) {
            let k = squads.len();
            for id in chunk {
                squad_of[id.index()] = Some(k);
            }
            let rng = SimRng::stream(seed, tag::SQUAD, k as u64);
            squads.push(Squad::new(team, chunk.to_vec(), rng, k as f32 * SQUAD_PERIOD / 8.0));
        }
    }
    (squads, squad_of)
}
