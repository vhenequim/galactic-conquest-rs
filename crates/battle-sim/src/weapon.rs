//! The rifle, pure and stepped at the simulation rate: fire timing,
//! cone of fire, recoil pattern, aim-down-sights and reloads.
//!
//! * Fire timing accumulates: the cooldown may go negative inside a step
//!   and several shots can leave in one step, each with its age (how long
//!   before the end of the step it left), so the rate is exact at any step
//!   length and bolts can be advanced by their age.
//! * Spread is a cone half-angle in degrees: base (with a first-shot
//!   bonus), bloom per shot that recovers after a delay, and penalties for
//!   moving and being airborne, blended from hip to ADS values. Bloom is a
//!   function of time since the last shot, not of steps, so the cone is
//!   the same at any simulation rate; a pause recovers bloom at the tuned
//!   rate (it is not wiped). Moving costs nothing below `move_threshold`
//!   of run speed (stop, or counter-strafe, and the first shot goes where
//!   the sight is), then grows to the full penalty at the fastest speed of
//!   the stance (run speed from the hip, `ads_move_speed` aimed). Shots
//!   bunch toward the cone's centre ([`sample_cone`]): the crosshair shows
//!   the cone's edge, an honest worst case.
//! * Recoil is a fixed pattern per shot index ([`recoil_kick`]), applied to
//!   the camera through [`Aim`]: the player pulls against it, and only the
//!   part they did not compensate returns once firing stops.
//! * Random numbers come from a seeded generator inside the state, so a
//!   run is reproducible.

use std::f32::consts::TAU;

use glam::Vec2;

use crate::tuning::{RecoilTuning, SpreadTuning, WeaponTuning};

/// What the player does with the rifle in one step.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WeaponInput {
    pub trigger: bool,
    pub ads: bool,
    /// Reload went down since the last step.
    pub reload: bool,
    pub sprinting: bool,
    /// The rifle cannot be used (mantling).
    pub blocked: bool,
    /// Horizontal speed over run speed.
    pub speed_frac: f32,
    pub airborne: bool,
    pub crouched: bool,
}

/// One shot leaving the muzzle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shot {
    /// Seconds between the shot and the end of the step.
    pub age: f32,
    /// Where in the cone it went, degrees: x right, y up.
    pub spread: Vec2,
    /// Camera kick it causes, degrees: x right, y up.
    pub kick: Vec2,
    /// Index in the recoil pattern.
    pub index: u32,
}

/// What happened in one step.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WeaponEvents {
    pub shots: Vec<Shot>,
    /// The trigger was pulled on an empty rifle.
    pub dry_fire: bool,
    pub reload_started: bool,
    pub reload_done: bool,
    pub reload_cancelled: bool,
}

/// A reload in progress.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reload {
    pub elapsed: f32,
    pub duration: f32,
    /// Started from an empty clip.
    pub empty: bool,
}

impl Reload {
    pub fn progress(&self) -> f32 {
        if self.duration <= 0.0 { 1.0 } else { (self.elapsed / self.duration).clamp(0.0, 1.0) }
    }
}

/// The rifle's state.
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponState {
    pub clip: u32,
    pub reserve: u32,
    /// Seconds until the next shot may leave; negative inside a step.
    pub cooldown: f32,
    /// Spread added by recent shots, degrees, as it was right after the
    /// last shot ([`WeaponState::bloom_now`] is what is left of it).
    pub bloom: f32,
    /// Seconds since the last shot.
    pub since_shot: f32,
    /// Next index in the recoil pattern.
    pub pattern_index: u32,
    /// Aim-down-sights amount, 0 (hip) to 1 (aimed).
    pub ads: f32,
    pub reload: Option<Reload>,
    /// Seconds before firing is allowed after a sprint.
    pub sprint_block: f32,
    /// Seconds the clip has been empty.
    pub empty_time: f32,
    rng: u64,
    trigger_was_down: bool,
}

impl WeaponState {
    /// A full rifle; `seed` drives the cone of fire.
    pub fn new(t: &WeaponTuning, seed: u64) -> WeaponState {
        WeaponState {
            clip: t.clip,
            reserve: t.reserve,
            cooldown: 0.0,
            bloom: 0.0,
            since_shot: f32::INFINITY,
            pattern_index: 0,
            ads: 0.0,
            reload: None,
            sprint_block: 0.0,
            empty_time: 0.0,
            rng: seed ^ 0x9e37_79b9_7f4a_7c15,
            trigger_was_down: false,
        }
    }

    /// The bloom left now, degrees (hip; ADS scales it by
    /// `ads_bloom_scale`): nothing recovers for `bloom_recover_delay` after
    /// a shot, then `bloom_recover_rate` per second.
    pub fn bloom_now(&self, s: &SpreadTuning) -> f32 {
        recovered_bloom(self.bloom, self.since_shot, s)
    }

    /// Seconds from now until the bloom has recovered to `target` degrees
    /// (0 when it already has; infinite when it never recovers).
    pub fn time_until_bloom(&self, target: f32, s: &SpreadTuning) -> f32 {
        let excess = self.bloom - target.max(0.0);
        if excess <= 0.0 {
            return 0.0;
        }
        if s.bloom_recover_rate <= 0.0 {
            return f32::INFINITY;
        }
        (s.bloom_recover_delay.max(0.0) + excess / s.bloom_recover_rate - self.since_shot).max(0.0)
    }

    /// The cone half-angle, degrees, a shot would have now.
    pub fn spread(&self, input: &WeaponInput, t: &WeaponTuning) -> f32 {
        let s = &t.spread;
        let a = self.ads.clamp(0.0, 1.0);
        let lerp = |hip: f32, ads: f32| hip + (ads - hip) * a;
        // A pause earns the first-shot base; bloom keeps recovering at its
        // own rate (a long spray is not forgiven by one short pause).
        let first = self.since_shot >= s.first_shot_time;
        let base = lerp(s.hip_base, s.ads_base) * if first { s.first_shot_scale } else { 1.0 };
        let bloom = self.bloom_now(s) * lerp(1.0, s.ads_bloom_scale);
        // Each stance's penalty is full at the fastest it moves: a full ADS
        // strafe costs as much of `ads_move` as a hip strafe of `hip_move`.
        let hip_move = s.hip_move * move_factor(input.speed_frac, s.move_threshold);
        let ads_move = s.ads_move * move_factor_to(input.speed_frac, s.move_threshold, s.ads_move_speed);
        let moving = hip_move + (ads_move - hip_move) * a;
        let air = if input.airborne { lerp(s.hip_air, s.ads_air) } else { 0.0 };
        let crouch = if input.crouched && !input.airborne { s.crouch_scale } else { 1.0 };
        (base + bloom + moving + air) * crouch
    }

    /// Whether the trigger would fire now (no reload, sprint or block).
    pub fn ready(&self, input: &WeaponInput) -> bool {
        self.reload.is_none() && self.sprint_block <= 0.0 && !input.sprinting && !input.blocked
    }

    /// Whether the rifle keeps the player from sprinting: a reload is running,
    /// or one is asked for (`reload_pressed`) and could start.
    pub fn holds_sprint(&self, reload_pressed: bool, t: &WeaponTuning) -> bool {
        self.reload.is_some() || (reload_pressed && self.clip < t.clip && self.reserve > 0)
    }

    /// Advances the rifle by `dt` seconds.
    pub fn tick(&mut self, input: &WeaponInput, t: &WeaponTuning, dt: f32) -> WeaponEvents {
        let mut ev = WeaponEvents::default();
        if dt.is_nan() || dt <= 0.0 {
            return ev;
        }
        let fresh_pull = input.trigger && !self.trigger_was_down;
        self.since_shot += dt;

        // Aiming.
        let aim = input.ads && !input.sprinting && !input.blocked;
        let rate = if t.ads_time <= 0.0 { f32::INFINITY } else { dt / t.ads_time };
        self.ads = if aim { (self.ads + rate).min(1.0) } else { (self.ads - rate).max(0.0) };

        // Sprinting lowers the rifle; raising it takes `sprint_to_fire`.
        if input.sprinting || input.blocked {
            self.sprint_block = t.sprint_to_fire;
        } else {
            self.sprint_block = (self.sprint_block - dt).max(0.0);
        }

        // Reloads: sprinting or firing a loaded rifle cancels them.
        if let Some(mut r) = self.reload {
            if input.sprinting || input.blocked || (fresh_pull && self.clip > 0) {
                self.reload = None;
                ev.reload_cancelled = true;
            } else {
                r.elapsed += dt;
                if r.elapsed >= r.duration {
                    let take = (t.clip.saturating_sub(self.clip)).min(self.reserve);
                    self.clip += take;
                    self.reserve -= take;
                    self.reload = None;
                    self.empty_time = 0.0;
                    ev.reload_done = true;
                } else {
                    self.reload = Some(r);
                }
            }
        }
        let can_start = self.reload.is_none() && self.reserve > 0 && !input.sprinting && !input.blocked;
        if can_start && input.reload && self.clip < t.clip {
            self.start_reload(t);
            ev.reload_started = true;
        }
        if self.clip == 0 && self.reload.is_none() {
            self.empty_time += dt;
            if can_start && (self.empty_time >= t.auto_reload_delay || fresh_pull) {
                self.start_reload(t);
                ev.reload_started = true;
            }
        }

        // Pattern reset (bloom recovers with time: see `bloom_now`).
        if self.since_shot > t.recoil.reset_time {
            self.pattern_index = 0;
        }

        // Firing.
        self.cooldown -= dt;
        if input.trigger && self.ready(input) && self.clip > 0 {
            if fresh_pull && self.cooldown < 0.0 {
                // A new pull fires now, not back at the start of the step.
                self.cooldown = 0.0;
            }
            let interval = 1.0 / t.rounds_per_second;
            while self.cooldown <= 0.0 && self.clip > 0 {
                let age = (-self.cooldown).min(dt);
                // The cone as it was when this shot left.
                self.since_shot -= age;
                let cone = self.spread(input, t);
                let spread = sample_cone(cone, &mut self.rng);
                let kick = recoil_kick(&t.recoil, self.pattern_index) * self.recoil_scale(input, &t.recoil);
                ev.shots.push(Shot { age, spread, kick, index: self.pattern_index });
                self.clip -= 1;
                self.pattern_index += 1;
                self.bloom = (self.bloom_now(&t.spread) + t.spread.bloom_per_shot).min(t.spread.bloom_max);
                self.since_shot = age;
                self.cooldown += interval;
            }
        } else {
            if fresh_pull && self.clip == 0 && self.reserve == 0 {
                ev.dry_fire = true;
            }
            self.cooldown = self.cooldown.max(0.0);
        }
        self.trigger_was_down = input.trigger;
        ev
    }

    fn start_reload(&mut self, t: &WeaponTuning) {
        let empty = self.clip == 0;
        let duration = if empty { t.empty_reload_time } else { t.reload_time };
        self.reload = Some(Reload { elapsed: 0.0, duration, empty });
    }

    fn recoil_scale(&self, input: &WeaponInput, r: &RecoilTuning) -> f32 {
        let ads = 1.0 + (r.ads_scale - 1.0) * self.ads.clamp(0.0, 1.0);
        let crouch = if input.crouched && !input.airborne { r.crouch_scale } else { 1.0 };
        ads * crouch
    }
}

/// How much of the moving penalty applies at `speed_frac` of run speed:
/// none up to `threshold`, then linear to 1 at run speed (and on, up to
/// 1.5 at sprint speeds and beyond).
pub fn move_factor(speed_frac: f32, threshold: f32) -> f32 {
    move_factor_to(speed_frac, threshold, 1.0)
}

/// [`move_factor`] reaching 1 at `full` of run speed instead (the fastest
/// a stance moves: aimed, `ads_move_speed`).
pub fn move_factor_to(speed_frac: f32, threshold: f32, full: f32) -> f32 {
    let t = threshold.clamp(0.0, 0.95);
    let full = full.max(t + 0.05);
    ((speed_frac - t) / (full - t)).clamp(0.0, 1.5)
}

/// What is left `since_shot` seconds after a shot of `bloom` degrees.
fn recovered_bloom(bloom: f32, since_shot: f32, s: &SpreadTuning) -> f32 {
    if bloom <= 0.0 {
        return 0.0;
    }
    let after = since_shot - s.bloom_recover_delay;
    if after <= 0.0 || s.bloom_recover_rate <= 0.0 {
        return bloom;
    }
    (bloom - s.bloom_recover_rate * after).max(0.0)
}

/// A point in the disc of radius `cone` degrees, bunched toward the centre
/// (CS-style): the distance from the centre is uniform, so half the shots
/// land within half the radius (a uniform disc puts half beyond 71%).
pub fn sample_cone(cone: f32, rng: &mut u64) -> Vec2 {
    let u = unit(splitmix(rng));
    let v = unit(splitmix(rng));
    let (s, c) = (v * TAU).sin_cos();
    Vec2::new(c, s) * (cone * u)
}

/// The recoil pattern's kick for shot `index`, degrees (x right, y up),
/// before the ADS and crouch scales. The same index always gives the same
/// kick: a slow horizontal sway, a constant drift, a vertical climb that
/// settles after `climb_shots`, and a small fixed jitter.
pub fn recoil_kick(r: &RecoilTuning, index: u32) -> Vec2 {
    let vertical = if index < r.climb_shots { r.vertical } else { r.vertical_late };
    let sway = r.horizontal * (index as f32 / r.horizontal_period * TAU).sin();
    let mut state = r.seed ^ (u64::from(index) + 1).wrapping_mul(0xd1b5_4a32_d192_ed03);
    let jx = unit(splitmix(&mut state)) * 2.0 - 1.0;
    let jy = unit(splitmix(&mut state)) * 2.0 - 1.0;
    Vec2::new(sway + r.horizontal_bias + jx * r.jitter, vertical + jy * r.jitter * 0.5)
}

/// The view's angles, with the recoil the player has not compensated kept
/// apart so it can return on its own. Degrees; yaw grows to the left
/// (Bevy's convention), pitch grows upwards.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Aim {
    /// Where the player aims.
    pub yaw: f32,
    pub pitch: f32,
    /// Recoil on top: x right, y up.
    pub recoil: Vec2,
    /// A brief jolt on top (the human's flinch when hit and suppression
    /// sway), degrees, x right, y up. Set whole each frame and never spent
    /// by [`Aim::look`], so it returns exactly; bolts follow it like the
    /// view, so the crosshair always shows where they go.
    pub shake: Vec2,
}

/// Highest and lowest view pitch, degrees.
pub const PITCH_LIMIT: f32 = 89.0;

impl Aim {
    /// The view's yaw, recoil included.
    pub fn view_yaw(&self) -> f32 {
        self.yaw - self.recoil.x - self.shake.x
    }

    /// The view's pitch, recoil included.
    pub fn view_pitch(&self) -> f32 {
        self.pitch + self.recoil.y + self.shake.y
    }

    /// Turns the view by a mouse move (degrees on screen: x right, y up).
    /// Moving against the recoil uses it up first, so the aim point the
    /// view returns to is where the player compensated to.
    pub fn look(&mut self, delta: Vec2) {
        let mut d = delta;
        for axis in 0..2 {
            let (r, m) = (self.recoil[axis], d[axis]);
            if r * m < 0.0 {
                let used = m.signum() * m.abs().min(r.abs());
                self.recoil[axis] += used;
                d[axis] -= used;
            }
        }
        self.yaw -= d.x;
        self.pitch += d.y;
        self.clamp();
    }

    /// Adds a recoil kick.
    pub fn kick(&mut self, kick: Vec2) {
        self.recoil += kick;
        self.clamp();
    }

    /// Returns the recoil towards the aim point once `since_shot` passes
    /// the recovery delay.
    pub fn recover(&mut self, since_shot: f32, r: &RecoilTuning, dt: f32) {
        if since_shot > r.recovery_delay {
            self.recoil *= (-r.recovery_speed * dt).exp();
            if self.recoil.length() < 1e-4 {
                self.recoil = Vec2::ZERO;
            }
        }
    }

    fn clamp(&mut self) {
        self.pitch = self.pitch.clamp(-PITCH_LIMIT, PITCH_LIMIT);
        self.recoil.y = self.recoil.y.clamp(-PITCH_LIMIT - self.pitch, PITCH_LIMIT - self.pitch);
        self.yaw = self.yaw.rem_euclid(360.0);
    }
}

fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A uniform number in [0, 1).
fn unit(x: u64) -> f32 {
    (x >> 40) as f32 / (1u64 << 24) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tuning() -> WeaponTuning {
        WeaponTuning::default()
    }

    fn hold() -> WeaponInput {
        WeaponInput { trigger: true, ..Default::default() }
    }

    /// Uneven step lengths between 2 and 50 ms.
    fn uneven_steps(n: usize) -> Vec<f32> {
        let mut s = 7u64;
        (0..n).map(|_| 0.002 + unit(splitmix(&mut s)) * 0.048).collect()
    }

    #[test]
    fn fire_rate_is_exact_over_long_holds_at_uneven_steps() {
        let t = WeaponTuning { clip: 100_000, ..tuning() };
        let mut w = WeaponState::new(&t, 1);
        let mut now = 0.0f64;
        let mut times = Vec::new();
        for dt in uneven_steps(2000) {
            now += f64::from(dt);
            for shot in w.tick(&hold(), &t, dt).shots {
                assert!(shot.age >= 0.0 && shot.age <= dt + 1e-6);
                times.push(now - f64::from(shot.age));
            }
        }
        let interval = 1.0 / f64::from(t.rounds_per_second);
        let first = times[0];
        let want = 1 + ((now - first) / interval + 1e-6).floor() as usize;
        assert_eq!(times.len(), want, "{} s held", now);
        for pair in times.windows(2) {
            assert!(((pair[1] - pair[0]) - interval).abs() < 1e-4, "{pair:?}");
        }
        assert!(now > 40.0 && times.len() > 240);
    }

    #[test]
    fn many_shots_in_one_long_step_keep_their_ages() {
        let t = WeaponTuning { clip: 100, ..tuning() };
        let mut w = WeaponState::new(&t, 1);
        w.tick(&hold(), &t, 0.01);
        let ev = w.tick(&hold(), &t, 0.55);
        // 0.55 s at 6/s after the first shot: three more, 1/6 s apart.
        assert_eq!(ev.shots.len(), 3);
        let ages: Vec<f32> = ev.shots.iter().map(|s| s.age).collect();
        assert!((ages[0] - ages[1] - 1.0 / 6.0).abs() < 1e-5, "{ages:?}");
    }

    #[test]
    fn recoil_pattern_is_deterministic() {
        let r = RecoilTuning::default();
        let a: Vec<Vec2> = (0..50).map(|i| recoil_kick(&r, i)).collect();
        let b: Vec<Vec2> = (0..50).map(|i| recoil_kick(&r, i)).collect();
        assert_eq!(a, b);
        let other = RecoilTuning { seed: 12, ..r.clone() };
        assert_ne!(a[3], recoil_kick(&other, 3), "the seed changes the jitter");
        // It climbs harder first, then settles.
        let n = r.climb_shots as usize;
        let early: f32 = a[..n].iter().map(|k| k.y).sum::<f32>() / n as f32;
        let late: f32 = a[n..].iter().map(|k| k.y).sum::<f32>() / (50 - n) as f32;
        assert!((early - r.vertical).abs() < r.jitter && (late - r.vertical_late).abs() < r.jitter);
        // Two sprays from two rifles kick the same.
        let t = tuning();
        let spray = |seed| {
            let mut w = WeaponState::new(&t, seed);
            let mut kicks = Vec::new();
            for _ in 0..120 {
                kicks.extend(w.tick(&hold(), &t, 1.0 / 120.0).shots.iter().map(|s| s.kick));
            }
            kicks
        };
        assert_eq!(spray(1), spray(99));
        assert_eq!(spray(1).len(), 6);
    }

    #[test]
    fn bloom_grows_per_shot_and_recovers() {
        let t = tuning();
        let s = &t.spread;
        let mut w = WeaponState::new(&t, 3);
        let dt = 1.0 / 120.0;
        let still = WeaponInput::default();
        let first = w.spread(&still, &t);
        assert!((first - s.hip_base * s.first_shot_scale).abs() < 1e-6, "first-shot accuracy");
        // Bloom recovers a little between shots (the delay is shorter than
        // the shot interval) and still builds in a spray, up to its cap.
        let interval = 1.0 / t.rounds_per_second;
        let net = s.bloom_per_shot - s.bloom_recover_rate * (interval - s.bloom_recover_delay);
        assert!(net > 0.0 && net < s.bloom_per_shot, "{net}");
        let mut blooms = Vec::new();
        let mut cones = Vec::new();
        while blooms.len() < 5 {
            if !w.tick(&hold(), &t, dt).shots.is_empty() {
                blooms.push(w.bloom);
                cones.push(w.spread(&still, &t));
            }
        }
        assert!((blooms[0] - s.bloom_per_shot).abs() < 1e-6);
        for (b, c) in blooms.windows(2).zip(cones.windows(2)) {
            assert!((b[1] - b[0] - net).abs() < 1e-4, "{blooms:?}");
            assert!((c[1] - c[0] - (b[1] - b[0])).abs() < 1e-5, "the hip cone grows by the bloom");
        }
        let mut spray = w.clone();
        for _ in 0..600 {
            spray.tick(&hold(), &t, dt);
        }
        assert_eq!(spray.bloom, s.bloom_max);
        // Recovery: nothing during the delay, then a steady rate.
        let peak = w.bloom;
        while w.since_shot + dt <= s.bloom_recover_delay {
            w.tick(&still, &t, dt);
        }
        assert!((w.bloom_now(s) - peak).abs() < 1e-6);
        for _ in 0..8 {
            w.tick(&still, &t, dt);
        }
        let want = peak - s.bloom_recover_rate * (w.since_shot - s.bloom_recover_delay);
        assert!((w.bloom_now(s) - want).abs() < 1e-5, "{} vs {want}", w.bloom_now(s));
        let left = w.time_until_bloom(0.0, s);
        assert!((left - want / s.bloom_recover_rate).abs() < 1e-5, "{left}");
        for _ in 0..120 {
            w.tick(&still, &t, dt);
        }
        assert_eq!(w.bloom_now(s), 0.0);
        assert_eq!(w.time_until_bloom(0.0, s), 0.0);
        // Moving and jumping widen the cone, aiming narrows it.
        w.since_shot = 0.0;
        w.bloom = 0.0;
        let base = w.spread(&still, &t);
        let moving = w.spread(&WeaponInput { speed_frac: 1.0, ..still }, &t);
        let air = w.spread(&WeaponInput { airborne: true, ..still }, &t);
        assert!((moving - base - s.hip_move).abs() < 1e-5 && (air - base - s.hip_air).abs() < 1e-5);
        w.ads = 1.0;
        assert!((w.spread(&still, &t) - s.ads_base).abs() < 1e-6);
    }

    #[test]
    fn moving_costs_nothing_below_the_threshold_then_ramps_to_run_speed() {
        let t = tuning();
        let s = &t.spread;
        assert_eq!(s.move_threshold, 0.25);
        let mut w = WeaponState::new(&t, 3);
        w.since_shot = 0.0;
        let at = |w: &WeaponState, f: f32| w.spread(&WeaponInput { speed_frac: f, ..Default::default() }, &t);
        let still = at(&w, 0.0);
        // A walk, an ADS shuffle or the last of a counter-strafe: free.
        for f in [0.1, 0.2, 0.249] {
            assert_eq!(at(&w, f), still, "{f}");
        }
        // Then linear: half the penalty halfway to run speed, all of it at run speed.
        let half = 0.25 + 0.75 * 0.5;
        assert!((at(&w, half) - still - 0.5 * s.hip_move).abs() < 1e-5);
        assert!((at(&w, 1.0) - still - s.hip_move).abs() < 1e-5);
        // Strafing (75% of run speed) costs two thirds of it from the hip.
        assert!((at(&w, 0.75) - still - s.hip_move * 2.0 / 3.0).abs() < 1e-5);
        // Aimed, the penalty is full at the fastest aimed speed: an ADS
        // strafe (0.6 x 0.75 of run speed) costs two thirds of it, like a
        // hip strafe of the hip penalty.
        w.ads = 1.0;
        assert_eq!(at(&w, 0.249), at(&w, 0.0));
        assert!((at(&w, s.ads_move_speed) - at(&w, 0.0) - s.ads_move).abs() < 1e-5);
        let ads_strafe = s.ads_move_speed * 0.75;
        let want = s.ads_move * (ads_strafe - 0.25) / (s.ads_move_speed - 0.25);
        assert!((at(&w, ads_strafe) - at(&w, 0.0) - want).abs() < 1e-5);
        assert!(want > 0.5 * s.ads_move, "{want}");
        assert_eq!(move_factor(5.0, 0.25), 1.5, "capped beyond sprint speed");
        assert_eq!(move_factor(0.3, 0.0), 0.3, "a zero threshold is the old linear penalty");
    }

    #[test]
    fn cone_samples_bunch_toward_the_centre() {
        let mut rng = 42u64;
        let n = 20_000;
        let r: Vec<f32> = (0..n).map(|_| sample_cone(1.0, &mut rng).length()).collect();
        assert!(r.iter().all(|&x| (0.0..=1.0).contains(&x)));
        // The radius is uniform: half within 0.5 (a uniform disc: 25%),
        // a quarter within 0.25 (6%).
        let within = |q: f32| r.iter().filter(|&&x| x <= q).count() as f32 / n as f32;
        assert!((within(0.5) - 0.5).abs() < 0.02, "{}", within(0.5));
        assert!((within(0.25) - 0.25).abs() < 0.02, "{}", within(0.25));
        let mean = r.iter().sum::<f32>() / n as f32;
        assert!((mean - 0.5).abs() < 0.01, "{mean}");
        // Every direction alike.
        let mut rng = 7u64;
        let right = (0..n).filter(|_| sample_cone(1.0, &mut rng).x > 0.0).count() as f32 / n as f32;
        assert!((right - 0.5).abs() < 0.02, "{right}");
    }

    /// The cones of a 10-shot spray, then of taps every `tap` seconds,
    /// stepped at `hz`.
    fn cones_at(hz: f32, tap: f32, spread: SpreadTuning) -> Vec<f32> {
        let t = WeaponTuning { clip: 1000, spread, ..tuning() };
        let mut w = WeaponState::new(&t, 9);
        let dt = 1.0 / hz;
        let mut cones = Vec::new();
        let mut time = 0.0f64;
        let aimed = WeaponInput { ads: true, ..Default::default() };
        // Sights up first.
        while w.ads < 1.0 {
            w.tick(&aimed, &t, dt);
        }
        let mut next_tap = f64::INFINITY;
        while cones.len() < 20 {
            time += f64::from(dt);
            let spraying = cones.len() < 10;
            let trigger = spraying || time >= next_tap;
            let before = w.clone();
            let ev = w.tick(&WeaponInput { trigger, ..aimed }, &t, dt);
            for shot in &ev.shots {
                // The cone the shot had: the state before the step, aged to the shot.
                let mut at = before.clone();
                at.since_shot += dt - shot.age;
                cones.push(at.spread(&aimed, &t));
                if cones.len() == 10 {
                    next_tap = time + f64::from(tap);
                } else if cones.len() > 10 {
                    next_tap += f64::from(tap);
                }
            }
        }
        cones
    }

    #[test]
    fn bloom_is_the_same_at_any_step_rate() {
        // The A280's bloom (its spray grows fastest) and the E-11's.
        for spread in
            [SpreadTuning { bloom_per_shot: 0.40, bloom_max: 2.0, ..SpreadTuning::default() }, SpreadTuning::default()]
        {
            for tap in [0.2, 0.3] {
                let want = cones_at(240.0, tap, spread.clone());
                for hz in [60.0, 120.0] {
                    let got = cones_at(hz, tap, spread.clone());
                    for (i, (a, b)) in got.iter().zip(&want).enumerate() {
                        // One step of timing slack on the taps (they leave on step boundaries).
                        let slack =
                            if i < 10 { 1e-3 } else { spread.bloom_recover_rate * spread.ads_bloom_scale / hz + 1e-3 };
                        assert!((a - b).abs() <= slack, "{hz} Hz shot {i}: {a} vs {b} ({got:?} vs {want:?})");
                    }
                }
            }
        }
        // The designed E-11 spray: shot 10 near 0.30 degrees aimed.
        let e11 = cones_at(120.0, 0.3, SpreadTuning::default());
        assert!((e11[9] - 0.308).abs() < 0.01, "{e11:?}");
    }

    #[test]
    fn a_short_pause_does_not_forgive_a_long_spray() {
        let t = WeaponTuning { clip: 1000, ..tuning() };
        let s = &t.spread;
        let mut w = WeaponState::new(&t, 4);
        let dt = 1.0 / 120.0;
        let still = WeaponInput::default();
        let mut shots = 0;
        while shots < 10 {
            shots += w.tick(&hold(), &t, dt).shots.len();
        }
        let first_shot_cone = s.hip_base * s.first_shot_scale;
        while w.since_shot < s.first_shot_time {
            w.tick(&still, &t, dt);
        }
        // The first-shot base is earned, the bloom is still recovering.
        let cone = w.spread(&still, &t);
        assert!(cone > first_shot_cone + 0.3, "{cone} vs {first_shot_cone}");
        assert!((cone - first_shot_cone - w.bloom_now(s)).abs() < 1e-6);
        // Once it has, the next shot is a first shot again.
        let wait = w.time_until_bloom(0.0, s);
        let mut waited = 0.0;
        while waited < wait {
            w.tick(&still, &t, dt);
            waited += dt;
        }
        assert!((w.spread(&still, &t) - first_shot_cone).abs() < 1e-6);
        // A single tap recovers before the first-shot window ends.
        let mut tap = WeaponState::new(&t, 4);
        tap.tick(&hold(), &t, dt);
        assert!(tap.time_until_bloom(0.0, s) < s.first_shot_time);
    }

    #[test]
    fn shots_stay_inside_the_cone() {
        let t = WeaponTuning { clip: 1000, ..tuning() };
        let mut w = WeaponState::new(&t, 5);
        for _ in 0..600 {
            let cone = w.spread(&hold(), &t) + t.spread.bloom_per_shot;
            for shot in w.tick(&hold(), &t, 1.0 / 60.0).shots {
                assert!(shot.spread.length() <= cone + 1e-4);
            }
        }
    }

    fn run_until_reloaded(w: &mut WeaponState, t: &WeaponTuning, input: WeaponInput) -> f32 {
        let dt = 1.0 / 120.0;
        let mut time = 0.0;
        let mut started = None;
        loop {
            let ev = w.tick(&input, t, dt);
            time += dt;
            if ev.reload_started {
                started = Some(time);
            }
            if ev.reload_done {
                return time - started.unwrap_or(0.0);
            }
            assert!(time < 10.0);
        }
    }

    #[test]
    fn reload_timing() {
        let t = tuning();
        // Tactical: 1.5 s, the clip fills from the reserve.
        let mut w = WeaponState::new(&t, 1);
        w.clip = 20;
        w.tick(&WeaponInput { reload: true, ..Default::default() }, &t, 1.0 / 120.0);
        assert!(w.reload.is_some());
        let took = run_until_reloaded(&mut w, &t, WeaponInput::default()) + 1.0 / 120.0;
        assert!((took - t.reload_time).abs() < 0.02, "{took}");
        assert_eq!((w.clip, w.reserve), (50, 270));
        // Empty: reloads on its own after the delay and takes 2 s.
        w.clip = 0;
        let took = run_until_reloaded(&mut w, &t, WeaponInput::default());
        assert!((took - t.empty_reload_time).abs() < 0.02, "{took}");
        assert_eq!((w.clip, w.reserve), (50, 220));
        // Sprinting cancels a reload; nothing is lost.
        w.clip = 10;
        w.tick(&WeaponInput { reload: true, ..Default::default() }, &t, 0.5);
        let ev = w.tick(&WeaponInput { sprinting: true, ..Default::default() }, &t, 0.01);
        assert!(ev.reload_cancelled && w.reload.is_none());
        assert_eq!((w.clip, w.reserve), (10, 220));
        // So does pulling the trigger with rounds left (after the sprint-to-fire delay).
        w.tick(&WeaponInput { reload: true, ..Default::default() }, &t, 0.3);
        let ev = w.tick(&hold(), &t, 0.01);
        assert!(ev.reload_cancelled);
        // An empty rifle with no reserve clicks.
        w.clip = 0;
        w.reserve = 0;
        w.tick(&WeaponInput::default(), &t, 0.01);
        assert!(w.tick(&hold(), &t, 0.01).dry_fire);
    }

    #[test]
    fn sprint_blocks_fire_until_the_delay_passes() {
        let t = tuning();
        let mut w = WeaponState::new(&t, 1);
        let dt = 1.0 / 120.0;
        assert!(w.tick(&WeaponInput { sprinting: true, ..hold() }, &t, dt).shots.is_empty());
        let mut time = 0.0;
        loop {
            time += dt;
            if !w.tick(&hold(), &t, dt).shots.is_empty() {
                break;
            }
        }
        assert!((time - t.sprint_to_fire).abs() <= dt * 1.5, "{time}");
    }

    #[test]
    fn a_reload_request_holds_the_sprint_until_it_is_done() {
        let t = tuning();
        let mut w = WeaponState::new(&t, 1);
        let dt = 1.0 / 120.0;
        // A full rifle does not stop a sprint.
        assert!(!w.holds_sprint(true, &t));
        w.clip = 3;
        assert!(!w.holds_sprint(false, &t));
        assert!(w.holds_sprint(true, &t));
        // The player then stops sprinting, as simulate_player does.
        let sprinting = !w.holds_sprint(true, &t);
        let ev = w.tick(&WeaponInput { reload: true, sprinting, ..Default::default() }, &t, dt);
        assert!(ev.reload_started);
        let mut time = dt;
        while w.reload.is_some() {
            let sprinting = !w.holds_sprint(false, &t);
            assert!(!sprinting);
            w.tick(&WeaponInput { sprinting, ..Default::default() }, &t, dt);
            time += dt;
            assert!(time < 10.0);
        }
        assert_eq!(w.clip, t.clip);
        assert!(!w.holds_sprint(false, &t));
    }

    #[test]
    fn ads_takes_the_tuned_time() {
        let t = tuning();
        let mut w = WeaponState::new(&t, 1);
        let dt = 1.0 / 120.0;
        let mut time = 0.0;
        while w.ads < 1.0 {
            w.tick(&WeaponInput { ads: true, ..Default::default() }, &t, dt);
            time += dt;
        }
        assert!((time - t.ads_time).abs() <= dt, "{time}");
    }

    #[test]
    fn compensated_recoil_does_not_come_back() {
        let r = RecoilTuning::default();
        let mut aim = Aim { yaw: 10.0, pitch: 0.0, ..Default::default() };
        aim.kick(Vec2::new(0.0, 3.0));
        assert!((aim.view_pitch() - 3.0).abs() < 1e-6);
        // The player pulls down 2 degrees: the view follows the mouse...
        aim.look(Vec2::new(0.0, -2.0));
        assert!((aim.view_pitch() - 1.0).abs() < 1e-6);
        // ...and only the last degree returns.
        for _ in 0..240 {
            aim.recover(1.0, &r, 1.0 / 120.0);
        }
        assert!(aim.view_pitch().abs() < 1e-3 && aim.pitch.abs() < 1e-6);
        // Over-compensating moves the aim itself.
        aim.kick(Vec2::new(0.5, 1.0));
        aim.look(Vec2::new(-1.0, -3.0));
        assert_eq!(aim.recoil, Vec2::ZERO);
        assert!((aim.pitch + 2.0).abs() < 1e-5 && (aim.yaw - 10.5).abs() < 1e-5);
        // Nothing returns during the delay.
        aim.kick(Vec2::new(0.0, 1.0));
        aim.recover(0.0, &r, 0.1);
        assert_eq!(aim.recoil.y, 1.0);
    }

    #[test]
    fn a_shake_moves_the_view_and_returns_exactly() {
        let r = RecoilTuning::default();
        let mut aim = Aim { yaw: 30.0, pitch: 2.0, ..Default::default() };
        aim.kick(Vec2::new(0.2, 1.5));
        let (yaw, pitch) = (aim.view_yaw(), aim.view_pitch());
        // A sway cycle while the recoil is up, the mouse still.
        for i in 0..=48 {
            let a = i as f32 / 48.0 * TAU;
            aim.shake = Vec2::new(a.sin(), (2.0 * a).sin() * 0.5) * 0.3;
            assert!((aim.view_pitch() - pitch - aim.shake.y).abs() < 1e-5, "the view (and bolts) move");
        }
        aim.shake = Vec2::ZERO;
        assert!((aim.view_yaw() - yaw).abs() < 1e-4 && (aim.view_pitch() - pitch).abs() < 1e-4);
        assert_eq!(aim.recoil, Vec2::new(0.2, 1.5), "the shake spends no recoil");
        for _ in 0..240 {
            aim.recover(1.0, &r, 1.0 / 120.0);
        }
        assert!((aim.view_pitch() - 2.0).abs() < 1e-3 && (aim.view_yaw() - 30.0).abs() < 1e-3);
    }
}
