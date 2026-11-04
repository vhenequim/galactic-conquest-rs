//! Crude scripted bots for tests, benchmarks and lab smoke runs: not an
//! AI. [`Rush`] walks every bot straight at the nearest post its team does
//! not own and shoots the nearest enemy it has a clear line to, reading
//! ground truth. [`Walkers`] only walk. They exist so the simulation can be
//! exercised (movement, separation, shots, bolts, deaths, captures) without
//! `battle-ai`.

use glam::{Vec2, Vec3};

use crate::agents::Agents;
use crate::ids::{PostId, SoldierId, TeamId};
use crate::rng::{SimRng, tag};
use crate::soldier::{Control, SoldierInput, yaw_pitch_of};
use crate::view::MatchView;

/// Fastest scripted turn, degrees per tick.
const TURN: f32 = 6.0;

/// Shortest signed difference `to - from` of two angles in degrees.
pub fn angle_diff(from: f32, to: f32) -> f32 {
    (to - from + 540.0).rem_euclid(360.0) - 180.0
}

/// The `look` input that turns a view at (`yaw`, `pitch`) toward `dir` by
/// at most `max` degrees per axis.
pub fn look_toward(yaw: f32, pitch: f32, dir: Vec3, max: f32) -> Vec2 {
    let (want_yaw, want_pitch) = yaw_pitch_of(dir);
    // Yaw grows to the left; look x is to the right.
    let dx = -angle_diff(yaw, want_yaw);
    let dy = want_pitch - pitch;
    Vec2::new(dx.clamp(-max, max), dy.clamp(-max, max))
}

/// The first post `team` may spawn at, starting from a per-soldier offset
/// (so bots spread over owned posts).
pub fn spread_spawn(view: &MatchView<'_>, soldier: SoldierId) -> Option<PostId> {
    let team = view.roster().find(|r| r.id == soldier)?.team;
    let owned: Vec<PostId> = view.conquest().owned_by(team).filter(|&p| view.conquest().can_spawn(team, p)).collect();
    (!owned.is_empty()).then(|| owned[soldier.index() % owned.len()])
}

/// Bots that run at the nearest post their team does not own and shoot
/// the nearest visible enemy within `range`.
#[derive(Clone, Debug)]
pub struct Rush {
    /// Farthest target, metres.
    pub range: f32,
    /// Fire only when the view is within this many degrees of the target.
    pub fire_cone: f32,
    seed: u64,
}

impl Rush {
    pub fn new(seed: u64) -> Rush {
        Rush { range: 45.0, fire_cone: 2.0, seed }
    }
}

impl Agents for Rush {
    fn think(&mut self, view: &MatchView<'_>, inputs: &mut [SoldierInput]) {
        let sensors = view.sensors();
        let soldiers = sensors.soldiers();
        let world = view.world();
        let tick = view.tick();
        for s in soldiers.iter().filter(|s| s.is_alive() && s.control == Control::Bot) {
            let input = &mut inputs[s.id.index()];
            let eye = s.eye();
            // The nearest enemy with a clear line, checked every few ticks.
            let target = soldiers
                .iter()
                .filter(|o| o.is_alive() && o.team != s.team)
                .map(|o| (o, o.chest().distance(eye)))
                .filter(|(_, d)| *d < self.range)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .filter(|(o, _)| world.clear_line(eye, o.chest()));
            if let Some((o, _)) = target {
                let dir = o.chest() - eye;
                input.look = look_toward(s.aim.view_yaw(), s.aim.view_pitch(), dir, TURN);
                let (want_yaw, want_pitch) = yaw_pitch_of(dir);
                let off = angle_diff(s.aim.view_yaw(), want_yaw).abs().max((want_pitch - s.aim.view_pitch()).abs());
                input.fire = off < self.fire_cone;
                // Strafe a little while shooting.
                let mut rng = SimRng::stream(self.seed, tag::DECISION, u64::from(s.id.0) ^ (tick / 60) << 16);
                input.wish = Vec2::new(if rng.chance(0.5) { 1.0 } else { -1.0 }, 0.0);
                continue;
            }
            let Some(goal) = goal_post(view, s.team, s.mover.feet) else { continue };
            let dir = goal - s.mover.feet;
            let dir = Vec3::new(dir.x, 0.0, dir.z);
            if dir.length() > 1.5 {
                input.look = look_toward(s.aim.view_yaw(), s.aim.view_pitch(), dir, TURN);
                input.wish = Vec2::Y;
                // Jump when stopped against something.
                input.jump_pressed = s.mover.speed() < 0.5 && (tick + u64::from(s.id.0)).is_multiple_of(60);
            }
        }
    }

    fn spawn_choice(&mut self, view: &MatchView<'_>, soldier: SoldierId) -> Option<PostId> {
        spread_spawn(view, soldier)
    }
}

/// The capture centre of the nearest post `team` does not own (its own
/// first post when it owns them all).
fn goal_post(view: &MatchView<'_>, team: TeamId, from: Vec3) -> Option<Vec3> {
    let posts = &view.scene().command_posts;
    let centre = |i: usize| {
        let cp = &posts[i];
        cp.capture.as_ref().map_or(Vec3::from(cp.pose.translation), |v| Vec3::from(v.pose.translation))
    };
    let c = view.conquest();
    (0..posts.len())
        .filter(|&i| c.posts[i].owner != Some(team))
        .map(&centre)
        .min_by(|a, b| a.distance(from).total_cmp(&b.distance(from)))
        .or_else(|| (!posts.is_empty()).then(|| centre(0)))
}

/// Bots that walk back and forth between two posts' spawn points and
/// never shoot: movement load for benchmarks.
#[derive(Clone, Debug, Default)]
pub struct Walkers;

impl Agents for Walkers {
    fn think(&mut self, view: &MatchView<'_>, inputs: &mut [SoldierInput]) {
        let posts = &view.scene().command_posts;
        if posts.is_empty() {
            return;
        }
        for s in view.sensors().soldiers().iter().filter(|s| s.is_alive() && s.control == Control::Bot) {
            // Each soldier heads for a post picked by its id, changing every 20 s.
            let k = (s.id.index() + (view.tick() / 2400) as usize) % posts.len();
            let cp = &posts[k];
            let spot = cp.spawns.get(s.id.index() % cp.spawns.len().max(1)).map_or(cp.pose.translation, |p| p.position);
            let dir = Vec3::from(spot) - s.mover.feet;
            let dir = Vec3::new(dir.x, 0.0, dir.z);
            let input = &mut inputs[s.id.index()];
            if dir.length() > 1.0 {
                input.look = look_toward(s.aim.view_yaw(), s.aim.view_pitch(), dir, TURN);
                input.wish = Vec2::Y;
                // Blocked: turn away and walk along the obstacle for a while.
                let blocked = s.mover.speed() < 1.0 && view.tick() > s.spawned_at + 60;
                let phase = (view.tick() + u64::from(s.id.0) * 37) % 240;
                if blocked || phase < 60 && s.mover.speed() < 3.0 {
                    input.look = Vec2::new(if s.id.0 % 2 == 0 { TURN } else { -TURN }, 0.0);
                }
                input.jump_pressed = s.mover.speed() < 0.5 && (view.tick() + u64::from(s.id.0)).is_multiple_of(60);
            }
        }
    }

    fn spawn_choice(&mut self, view: &MatchView<'_>, soldier: SoldierId) -> Option<PostId> {
        spread_spawn(view, soldier)
    }
}

/// Fixed inputs per soldier, for tests.
#[derive(Clone, Debug, Default)]
pub struct Fixed {
    pub inputs: Vec<SoldierInput>,
    /// Where each waiting bot spawns (by id), if anywhere.
    pub spawn: Vec<Option<PostId>>,
}

impl Agents for Fixed {
    fn think(&mut self, _view: &MatchView<'_>, inputs: &mut [SoldierInput]) {
        for (slot, input) in inputs.iter_mut().zip(&self.inputs) {
            *slot = *input;
        }
    }

    fn spawn_choice(&mut self, _view: &MatchView<'_>, soldier: SoldierId) -> Option<PostId> {
        self.spawn.get(soldier.index()).copied().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::soldier::view_dir;

    #[test]
    fn look_toward_turns_the_short_way() {
        assert_eq!(angle_diff(350.0, 10.0), 20.0);
        assert_eq!(angle_diff(10.0, 350.0), -20.0);
        // Looking along -Z (yaw 0), a target along -X is 90 degrees left:
        // look x is negative (left), capped by `max`.
        let l = look_toward(0.0, 0.0, Vec3::NEG_X, 5.0);
        assert_eq!(l, Vec2::new(-5.0, 0.0));
        let l = look_toward(0.0, 0.0, view_dir(3.0, 2.0), 10.0);
        assert!((l - Vec2::new(-3.0, 2.0)).length() < 1e-3, "{l}");
    }
}
