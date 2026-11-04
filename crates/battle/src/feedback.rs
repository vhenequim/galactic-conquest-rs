//! Being shot at: suppression from bolts passing close to the player's
//! head. It darkens the screen's edges (the HUD), muffles other sounds
//! (the audio) and sways the view a little. The sway is real view
//! movement, fed into the match as look input like the mouse, so the
//! crosshair always shows where bolts go: suppression adds no hidden
//! spread. The view flinch when hit is the camera's ([`crate::camera`]).

use battle_sim::events::MatchEvent;
use bevy::prelude::*;

use crate::game::{MatchRes, SimEvent};
use crate::player::controlled;
use crate::tuning::FeedbackTuning;
use crate::{TuningRes, camera::CameraView};

/// The player's suppression, 0 (calm) to 1.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct Suppression {
    pub level: f32,
    /// Seconds since the last near miss.
    pub since: f32,
    /// Sway phase, cycles.
    pub phase: f32,
    /// The sway already applied to the view, degrees.
    pub applied: Vec2,
}

impl Suppression {
    /// A bolt passed `distance` metres from the head.
    pub fn near_miss(&mut self, distance: f32, t: &FeedbackTuning) {
        if t.suppression_radius <= 0.0 || distance >= t.suppression_radius {
            return;
        }
        let closeness = 1.0 - (distance / t.suppression_radius).max(0.0);
        self.level = (self.level + t.suppression_per_miss * (0.5 + 0.5 * closeness)).min(1.0);
        self.since = 0.0;
    }

    /// Fades after the hold; the sway runs on.
    pub fn step(&mut self, dt: f32, t: &FeedbackTuning) {
        self.since += dt;
        if self.since > t.suppression_hold {
            self.level = (self.level - t.suppression_decay * dt).max(0.0);
        }
        self.phase = (self.phase + t.suppression_sway_hz * dt).fract();
    }

    /// Where the sway holds the view now, degrees (x right, y up): a slow
    /// figure of eight that grows with the level.
    pub fn sway(&self, t: &FeedbackTuning) -> Vec2 {
        let a = self.phase * std::f32::consts::TAU;
        Vec2::new(a.sin(), (2.0 * a).sin() * 0.5) * t.suppression_sway_deg * self.level
    }

    /// The fraction of their volume other sounds keep.
    pub fn muffle(&self, t: &FeedbackTuning) -> f32 {
        1.0 - t.suppression_muffle * self.level
    }
}

/// Fades the suppression and moves the human's view by the change in sway
/// (once the human is dead or not looked through, the sway resets).
pub fn sway_view(
    time: Res<Time>,
    tuning: Res<TuningRes>,
    mut sup: ResMut<Suppression>,
    mut game: ResMut<MatchRes>,
    view: Res<CameraView>,
    mut events: MessageReader<SimEvent>,
) {
    let t = &tuning.0.feedback;
    let human = game.0.human();
    for SimEvent(e) in events.read() {
        if let MatchEvent::NearMiss { soldier, distance, .. } = e
            && Some(*soldier) == human
        {
            sup.near_miss(*distance, t);
        }
    }
    sup.step(time.delta_secs().min(0.1), t);
    let Some(me) = controlled(&game.0, &view) else {
        *sup = Suppression::default();
        return;
    };
    let want = sup.sway(t);
    let delta = want - sup.applied;
    if delta.length() > 1e-5 {
        game.0.look(me, delta);
        sup.applied = want;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn near_misses_build_suppression_that_holds_then_fades() {
        let t = FeedbackTuning::default();
        let mut s = Suppression::default();
        s.near_miss(2.0, &t);
        assert_eq!(s.level, 0.0, "beyond the radius");
        s.near_miss(0.0, &t);
        assert!((s.level - t.suppression_per_miss).abs() < 1e-6);
        s.near_miss(1.4, &t);
        assert!(s.level < 2.0 * t.suppression_per_miss, "a wide miss adds less");
        for _ in 0..10 {
            s.near_miss(0.2, &t);
        }
        assert_eq!(s.level, 1.0);
        // Holds, then fades to nothing.
        s.step(t.suppression_hold * 0.9, &t);
        assert_eq!(s.level, 1.0);
        for _ in 0..600 {
            s.step(1.0 / 60.0, &t);
        }
        assert_eq!(s.level, 0.0);
        assert_eq!(s.sway(&t), Vec2::ZERO, "no sway when calm");
        assert_eq!(s.muffle(&t), 1.0);
    }

    #[test]
    fn the_sway_is_small_and_bounded() {
        let t = FeedbackTuning::default();
        let mut s = Suppression { level: 1.0, ..Default::default() };
        let mut most = 0.0f32;
        for _ in 0..240 {
            s.phase = (s.phase + 1.0 / 240.0).fract();
            most = most.max(s.sway(&t).length());
        }
        assert!(most <= t.suppression_sway_deg * 1.2 && most > t.suppression_sway_deg * 0.5, "{most}");
        assert!((s.muffle(&t) - (1.0 - t.suppression_muffle)).abs() < 1e-6);
    }
}
