//! Human-like aim (design 5.4): the bot moves its view like a mouse.
//!
//! * An aim point from delayed percepts, led by the percept velocity over
//!   the perception lag plus the bolt's flight time, times `lead`.
//! * A 2D Ornstein-Uhlenbeck error (theta 0.30 s): a slow wobble whose
//!   stationary spread is `sigma`, which grows with the target's angular
//!   speed, the bot's own motion and turning, suppression, and a decaying
//!   acquisition term; on acquiring, the error starts behind a moving
//!   target and converges.
//! * A second-order spring "hand" with a turn-rate limit that writes the
//!   view turn ([`battle_sim::SoldierInput::look`]); the view includes
//!   recoil, so recoil is a disturbance the spring only partly rejects,
//!   plus a queued compensation of each kick after `recoil_delay`.

use std::collections::VecDeque;

use battle_sim::rng::SimRng;
use glam::{Vec2, Vec3};

use crate::profile::BotProfile;
use crate::util::{angle_delta, angles_to, gauss2};

/// Fastest turn while looking around without a target, deg/s (an elite's
/// 600 deg/s flicks are for fights).
pub const RELAXED_TURN_RATE: f32 = 200.0;

/// OU time constant, seconds.
pub const THETA: f32 = 0.30;
/// Vertical error is this fraction of horizontal.
pub const VERTICAL: f32 = 0.6;

/// What the error model needs to know this tick.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ErrorInputs {
    /// Target angular speed seen from the bot, deg/s.
    pub target_omega: f32,
    /// Own horizontal speed over run speed.
    pub self_speed: f32,
    /// Own view turn rate, deg/s.
    pub view_omega: f32,
    /// Suppression level.
    pub suppression: f32,
}

/// The current error spread, degrees (horizontal; vertical is 0.6x).
pub fn sigma(p: &BotProfile, tau: f32, inp: &ErrorInputs) -> f32 {
    p.sigma_floor
        + p.sigma_acquire * (-tau.max(0.0) / p.converge_time.max(1e-3)).exp()
        + p.k_target_motion * inp.target_omega
        + p.k_self_motion * inp.self_speed
        + p.k_turn * inp.view_omega / 100.0
        + p.k_suppression * inp.suppression
}

/// One Ornstein-Uhlenbeck step of the error `e` (degrees, x right, y up).
pub fn ou_step(e: Vec2, sigma: f32, dt: f32, rng: &mut SimRng) -> Vec2 {
    let n = gauss2(rng);
    let k = (2.0 * dt / THETA).sqrt();
    let s = Vec2::new(sigma, sigma * VERTICAL);
    e + (-e / THETA) * dt + s * k * n
}

/// The aim point of a target: where it was perceived, led by its velocity.
pub fn aim_point(seen: Vec3, vel: Vec3, eye: Vec3, lag: f32, bolt_speed: f32, lead: f32) -> Vec3 {
    let d = seen.distance(eye);
    seen + vel * (lag + d / bolt_speed.max(1.0)) * lead
}

/// The hand and the error of one bot.
#[derive(Debug, Clone, Default)]
pub struct AimModel {
    /// Error, degrees (x right, y up).
    pub e: Vec2,
    /// Hand velocity in (yaw, pitch) degrees per second.
    pub w: Vec2,
    /// Seconds tracking the current target.
    pub tau: f32,
    /// Current sigma, degrees.
    pub sigma: f32,
    /// Kicks waiting to be compensated: (due time, kick x right y up).
    recoil: VecDeque<(f32, Vec2)>,
}

impl AimModel {
    /// Starts tracking a new target: the error trails the target's motion
    /// (`omega` its screen-space angular velocity, deg/s, x right, y up)
    /// and grows with the turn needed.
    pub fn acquire(&mut self, p: &BotProfile, omega: Vec2, turn_needed: f32, rng: &mut SimRng) {
        self.tau = 0.0;
        let trail = omega.normalize_or_zero() * -(1.0 + 0.3 * rng.normal()).abs();
        let e0 = trail * 0.7 * p.sigma_acquire * (1.0 + turn_needed / 90.0);
        let noise = gauss2(rng) * 0.5 * p.sigma_acquire;
        self.e = e0 + Vec2::new(noise.x, noise.y * VERTICAL);
    }

    /// The same target again after a short loss: half the tracking time.
    pub fn reacquire(&mut self) {
        self.tau *= 0.5;
    }

    /// Hit: the aim jumps.
    pub fn flinch(&mut self, p: &BotProfile, rng: &mut SimRng) {
        let a = rng.range(0.0, std::f32::consts::TAU);
        self.e += Vec2::new(a.cos(), a.sin()) * p.flinch;
        self.tau = (self.tau - 0.3).max(0.0);
    }

    /// Advances the error by `dt` while tracking.
    pub fn track(&mut self, p: &BotProfile, inp: &ErrorInputs, dt: f32, rng: &mut SimRng) {
        self.tau += dt;
        self.sigma = sigma(p, self.tau, inp);
        self.e = ou_step(self.e, self.sigma, dt, rng);
    }

    /// Relaxes the error while not aiming at anyone.
    pub fn idle(&mut self, dt: f32) {
        self.e *= (-dt / THETA).exp();
        self.sigma = 0.0;
    }

    /// Queues a recoil kick for compensation.
    pub fn kicked(&mut self, now: f32, kick: Vec2, p: &BotProfile) {
        self.recoil.push_back((now + p.recoil_delay, kick));
    }

    /// Drops pending compensation (on death or a new life).
    pub fn reset(&mut self) {
        *self = AimModel::default();
    }

    /// The view turn this tick (degrees on screen, x right, y up) that
    /// moves the view (yaw, pitch, recoil included) toward `desired`
    /// (yaw, pitch), through the spring. `pursuit` is the aim point's own
    /// angular velocity (yaw, pitch deg/s): the spring damps the hand's
    /// speed relative to it, so a tracked target is followed without a
    /// steady lag (smooth pursuit). Kicks queued for compensation count
    /// as already pulled back, so the spring only fights the rest. `gain`
    /// scales the spring's frequency (1 when aiming, lower for relaxed
    /// looking around).
    #[allow(clippy::too_many_arguments)]
    pub fn drive(
        &mut self,
        p: &BotProfile,
        view: Vec2,
        desired: Vec2,
        pursuit: Vec2,
        gain: f32,
        now: f32,
        dt: f32,
    ) -> Vec2 {
        let pending: Vec2 = self.recoil.iter().map(|(_, k)| Vec2::new(-k.x, k.y)).sum();
        let err = angle_delta(desired, view) + pending * p.recoil_comp;
        let wn = p.omega_n * gain;
        let a = err * wn * wn + (pursuit - self.w) * (2.0 * p.zeta * wn);
        self.w += a * dt;
        // Relaxed looking around (no target) turns at most this fast.
        let max = if gain < 0.7 { p.max_turn_rate.min(RELAXED_TURN_RATE) } else { p.max_turn_rate };
        if self.w.length() > max {
            self.w = self.w.normalize() * max;
        }
        let step = self.w * dt;
        // Screen x right is yaw decreasing.
        let mut look = Vec2::new(-step.x, step.y);
        while let Some(&(due, kick)) = self.recoil.front() {
            if due > now {
                break;
            }
            self.recoil.pop_front();
            look -= kick * p.recoil_comp;
        }
        look
    }

    /// Desired view angles for an aim point: its direction plus the error.
    pub fn desired(&self, eye: Vec3, point: Vec3) -> Vec2 {
        let a = angles_to(eye, point);
        // Error x is to the right: yaw decreases.
        Vec2::new(a.x - self.e.x, a.y + self.e.y)
    }

    /// The hand's turn rate, deg/s.
    pub fn view_omega(&self) -> f32 {
        self.w.length()
    }
}

/// Screen-space angular velocity (deg/s, x right, y up) of a point at
/// `pos` moving at `vel`, seen from `eye` moving at `self_vel`.
pub fn screen_omega(eye: Vec3, self_vel: Vec3, pos: Vec3, vel: Vec3) -> Vec2 {
    let dt = 0.05;
    let a = angles_to(eye, pos);
    let b = angles_to(eye + self_vel * dt, pos + vel * dt);
    let d = angle_delta(b, a) / dt;
    Vec2::new(-d.x, d.y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use battle_sim::Difficulty;

    #[test]
    fn ou_stationary_sigma_matches_the_formula() {
        let p = BotProfile::for_difficulty(Difficulty::Normal);
        let mut rng = SimRng::new(7);
        let dt = 1.0 / 120.0;
        for s in [0.3f32, 0.7, 2.0] {
            let mut e = Vec2::ZERO;
            let (mut sx, mut sy, mut n) = (0.0f64, 0.0f64, 0u32);
            for i in 0..400_000 {
                e = ou_step(e, s, dt, &mut rng);
                if i > 1000 {
                    sx += f64::from(e.x * e.x);
                    sy += f64::from(e.y * e.y);
                    n += 1;
                }
            }
            let (rx, ry) = ((sx / f64::from(n)).sqrt() as f32, (sy / f64::from(n)).sqrt() as f32);
            assert!((rx / s - 1.0).abs() < 0.1, "sigma {s}: measured {rx}");
            assert!((ry / (s * VERTICAL) - 1.0).abs() < 0.1, "vertical {s}: measured {ry}");
        }
        // The formula's terms add up.
        let inp = ErrorInputs { target_omega: 10.0, self_speed: 1.0, view_omega: 100.0, suppression: 1.0 };
        let want = 0.7 + 4.0 + 0.7 + 1.8 + 0.6 + 1.5;
        assert!((sigma(&p, 0.0, &inp) - want).abs() < 1e-4);
        assert!((sigma(&p, 100.0, &ErrorInputs::default()) - 0.7).abs() < 1e-4);
    }

    #[test]
    fn the_error_converges_after_acquisition() {
        // Mean |e| over many runs falls from the acquisition offset toward the
        // settled level, in about converge_time * ln(sigma_acquire / sigma_floor).
        let dt = 1.0 / 120.0;
        let mut times = Vec::new();
        for d in Difficulty::ALL {
            let p = BotProfile::for_difficulty(d);
            let runs = 400;
            let mut curve = vec![0.0f32; 481];
            for r in 0..runs {
                let mut rng = SimRng::new(100 + r);
                let mut aim = AimModel::default();
                aim.acquire(&p, Vec2::new(10.0, 0.0), 30.0, &mut rng);
                for c in curve.iter_mut() {
                    *c += aim.e.length() / runs as f32;
                    aim.track(&p, &ErrorInputs::default(), dt, &mut rng);
                }
            }
            let settled = curve[360..].iter().sum::<f32>() / 121.0;
            let t = curve.iter().position(|&m| m < 2.0 * settled).unwrap_or(999) as f32 * dt;
            let predicted = p.converge_time * (p.sigma_acquire / p.sigma_floor).ln();
            println!(
                "{d}: |e| {:.2} -> {settled:.2} deg, converged in {t:.2} s (predicted {predicted:.2} s)",
                curve[0]
            );
            assert!(curve[0] > 2.5 * settled, "{d}: starts off target");
            assert!(t > 0.5 * predicted && t < predicted + 2.0 * THETA, "{d}: {t:.2} s vs {predicted:.2} s");
            times.push(t);
        }
        assert!(times.windows(2).all(|w| w[1] < w[0]), "harder levels converge faster: {times:?}");
    }

    #[test]
    fn the_hand_turns_with_a_speed_limit_and_settles() {
        let p = BotProfile::for_difficulty(Difficulty::Normal);
        let mut aim = AimModel::default();
        let mut view = Vec2::new(0.0, 0.0);
        let desired = Vec2::new(90.0, 0.0);
        let dt = 1.0 / 120.0;
        let mut peak = 0.0f32;
        let mut t = 0.0;
        let mut settled = None;
        for i in 0..240 {
            let look = aim.drive(&p, view, desired, Vec2::ZERO, 1.0, t, dt);
            view.x -= look.x;
            view.y += look.y;
            peak = peak.max(aim.w.length());
            t += dt;
            if settled.is_none() && (view.x - 90.0).abs() < 1.0 && aim.w.length() < 5.0 {
                settled = Some(i as f32 * dt);
            }
        }
        assert!(peak <= p.max_turn_rate + 1e-3);
        let s = settled.expect("settles");
        // 90 degrees at 300 deg/s takes at least 0.3 s.
        assert!(s > 0.3 && s < 0.9, "{s}");
    }
}
