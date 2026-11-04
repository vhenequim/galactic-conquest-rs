//! Test helpers: small arena matches with scripted soldiers.

use std::sync::Arc;

use battle_sim::setup::{HitboxMode, MatchOverrides};
use battle_sim::{Agents, Match, MatchConfig, MatchSetup, MatchView, PostId, SceneWorld, SoldierId, SoldierInput};
use glam::{Vec2, Vec3};

use crate::duel::walk_to;
use crate::util::angles_to;

/// Agents whose inputs are set from outside.
#[derive(Default)]
pub struct Script {
    pub inputs: Vec<SoldierInput>,
}

impl Agents for Script {
    fn think(&mut self, _view: &MatchView<'_>, inputs: &mut [SoldierInput]) {
        for (slot, i) in inputs.iter_mut().zip(&self.inputs) {
            *slot = *i;
        }
    }

    fn spawn_choice(&mut self, view: &MatchView<'_>, soldier: SoldierId) -> Option<PostId> {
        let team = view.roster().nth(soldier.index())?.team;
        Some(PostId(team.slot() as u8))
    }
}

/// An arena match with `units` soldiers per team, every one a bot.
pub fn arena(units: u16, seed: u64) -> Match {
    let scene = Arc::new(battle_scene::test_arena());
    let world = Arc::new(SceneWorld::build(&scene));
    let o = MatchOverrides { units: units.to_string().parse().unwrap(), seed: Some(seed), ..Default::default() };
    let setup = MatchSetup::from_scene(&scene, &o, false).unwrap();
    let config = MatchConfig { hitboxes: HitboxMode::Mannequin, ..Default::default() };
    Match::new(scene, world, Default::default(), setup, config, Vec::new())
}

/// Walks soldiers along their waypoints to the last one, then turns each
/// to look at a point; true when all got there.
pub fn place(m: &mut Match, script: &mut Script, marks: &[(SoldierId, &[Vec3], Vec3)]) -> bool {
    script.inputs = vec![SoldierInput::default(); m.soldiers().len()];
    let mut next = vec![0usize; marks.len()];
    for _ in 0..(40 * 120) {
        let mut all = true;
        for (k, &(id, route, look)) in marks.iter().enumerate() {
            let Some(s) = m.soldier(id).filter(|s| s.is_alive()) else {
                all = false;
                continue;
            };
            while next[k] + 1 < route.len() && crate::util::flat_dist(s.mover.feet, route[next[k]]) < 0.8 {
                next[k] += 1;
            }
            let at = route[next[k]];
            let last = next[k] + 1 == route.len();
            let aim = if last { look } else { at + Vec3::Y * 1.8 };
            let view = angles_to(s.mover.feet + Vec3::Y * 1.8, aim);
            let (mut input, ok) = walk_to(m, id, at, Vec2::new(view.x, view.y));
            if !last {
                input.walk = false;
                input.wish = input.wish.normalize_or_zero();
            }
            script.inputs[id.index()] = input;
            all &= ok && last;
        }
        if all {
            script.inputs.iter_mut().for_each(|i| *i = SoldierInput::default());
            return true;
        }
        m.step(script);
    }
    for &(id, route, _) in marks {
        let s = m.soldier(id).unwrap();
        eprintln!("{id:?} alive {} at {} want {:?}", s.is_alive(), s.mover.feet, route.last());
    }
    false
}
