//! Being shot at: suppression from bolts passing close to the player's
//! head, and the flinch when hit. Suppression darkens the screen's edges
//! (the HUD), muffles other sounds (the audio) and sways the view a
//! little; a hit jolts the view (a spring back within 0.15 s). Both are
//! real view movement: the match's [`battle_sim::weapon::Aim::shake`],
//! set whole every frame, which bolts follow like the crosshair and which
//! never spends recoil, so the view comes back exactly where the player
//! aimed. Neither adds hidden spread.

use battle_sim::events::MatchEvent;
use bevy::prelude::*;

use crate::camera::Spring;
use crate::game::{MatchRes, SimEvent};
use crate::player::{Feel, controlled};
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

/// The view's flinch when hit, degrees.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct Flinch {
    pub up: Spring,
    pub side: Spring,
    /// Hits flinched so far (alternates the sideways jolt).
    pub count: u32,
}

impl Flinch {
    /// A hit: up, and a little to alternating sides.
    pub fn hit(&mut self, t: &FeedbackTuning) {
        self.up.kick(t.flinch_deg, t.flinch_return);
        let side = if self.count.is_multiple_of(2) { 0.5 } else { -0.5 };
        self.side.kick(t.flinch_deg * side, t.flinch_return);
        self.count = self.count.wrapping_add(1);
    }

    pub fn step(&mut self, dt: f32, t: &FeedbackTuning) {
        self.up.step(t.flinch_return, dt);
        self.side.step(t.flinch_return, dt);
    }

    /// The jolt now, degrees (x right, y up).
    pub fn offset(&self) -> Vec2 {
        Vec2::new(self.side.x, self.up.x)
    }
}

/// Steps the suppression and the flinch, and sets the human's view jolt
/// to their sum (zero once the human is dead or not looked through).
#[allow(clippy::too_many_arguments)]
pub fn shake_view(
    time: Res<Time>,
    tuning: Res<TuningRes>,
    feel: Res<Feel>,
    mut sup: ResMut<Suppression>,
    mut flinch: ResMut<Flinch>,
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
    // The camera takes `feel` later this frame.
    for _ in 0..feel.hits {
        flinch.hit(t);
    }
    let dt = time.delta_secs().min(0.1);
    sup.step(dt, t);
    flinch.step(dt, t);
    let Some(me) = controlled(&game.0, &view) else {
        *sup = Suppression::default();
        *flinch = Flinch::default();
        if let Some(me) = human {
            game.0.set_shake(me, Vec2::ZERO);
        }
        return;
    };
    game.0.set_shake(me, sup.sway(t) + flinch.offset());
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

    #[test]
    fn a_hit_moves_the_aim_and_it_comes_back() {
        use battle_sim::weapon::Aim;
        let t = FeedbackTuning::default();
        let mut f = Flinch::default();
        let mut aim = Aim { yaw: 10.0, pitch: 1.0, ..Default::default() };
        f.hit(&t);
        let mut peak = 0.0f32;
        let mut time = 0.0;
        while time < 0.15 {
            f.step(1.0 / 240.0, &t);
            time += 1.0 / 240.0;
            aim.shake = f.offset();
            peak = peak.max(aim.view_pitch() - 1.0);
        }
        // The real aim (where bolts go) jolts by the tuned amount...
        assert!(peak > 0.5 && peak <= t.flinch_deg * 1.01, "{peak}");
        // ...and is nearly back after 0.15 s.
        assert!(f.offset().length() < 0.05 * t.flinch_deg, "{:?}", f.offset());
        assert_eq!(aim.yaw, 10.0);
    }
}
