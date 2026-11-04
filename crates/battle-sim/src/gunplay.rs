//! A deterministic gunplay test bench: one rifle fires bursts at a
//! torso-sized target and the hit chance is counted by shot number, so a
//! change to spread, bloom, recoil or the moving penalty shows what it
//! does to shot 1, shot 2 and a long spray (`battle-lab gunplay`).
//!
//! The shooter is the real controller ([`MoveState`] on a flat floor) and
//! the real rifle ([`WeaponState`]), stepped at 120 Hz. The target is a
//! circle of [`TORSO_RADIUS`] square to the line of fire; a shot hits when
//! its angle off the aim point lands inside it. The shooter pulls the
//! recoil down perfectly unless the case says otherwise (recoil is a fixed
//! pattern a player learns), so only the cone of fire decides, plus the
//! uncompensated kick in the `no pull` cases. The target stands still: the
//! bolt's flight time does not matter here.

use glam::{Vec2, Vec3};

use crate::classes::ClassSpec;
use crate::collide::ShapeWorld;
use crate::movement::{MoveInput, MoveState};
use crate::weapon::{Aim, WeaponInput, WeaponState};

/// The target's radius, metres (a torso seen from the front).
pub const TORSO_RADIUS: f32 = 0.2;

/// Simulation step, seconds.
const DT: f32 = 1.0 / 120.0;

/// How the shooter stands and moves while firing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stance {
    /// Standing still.
    Still,
    /// Crouched and still.
    Crouched,
    /// Strafing at full speed through the burst.
    Strafe,
    /// Strafing, then letting go of the keys and pulling the trigger
    /// [`REACT_SECONDS`] later (the soldier is still sliding to a stop).
    Release,
    /// Strafing, then tapping the opposite key until stopped (a
    /// counter-strafe) and pulling the trigger [`REACT_SECONDS`] after the tap.
    CounterStrafe,
}

/// Seconds from letting go (or tapping the other key) to the trigger.
pub const REACT_SECONDS: f32 = 0.08;

/// One bench case.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Case {
    pub name: &'static str,
    pub stance: Stance,
    /// Aimed down sights (raised well before the burst).
    pub ads: bool,
    /// Fraction of the recoil the shooter pulls down (1: all of it).
    pub pull: f32,
}

/// The standard cases.
pub const CASES: [Case; 9] = [
    Case { name: "standing ADS", stance: Stance::Still, ads: true, pull: 1.0 },
    Case { name: "standing hip", stance: Stance::Still, ads: false, pull: 1.0 },
    Case { name: "crouched ADS", stance: Stance::Crouched, ads: true, pull: 1.0 },
    Case { name: "strafing ADS", stance: Stance::Strafe, ads: true, pull: 1.0 },
    Case { name: "strafing hip", stance: Stance::Strafe, ads: false, pull: 1.0 },
    Case { name: "released hip", stance: Stance::Release, ads: false, pull: 1.0 },
    Case { name: "counter-strafed ADS", stance: Stance::CounterStrafe, ads: true, pull: 1.0 },
    Case { name: "counter-strafed hip", stance: Stance::CounterStrafe, ads: false, pull: 1.0 },
    Case { name: "standing ADS, no pull", stance: Stance::Still, ads: true, pull: 0.0 },
];

/// Hit chance by shot number for one rifle, case and range.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchResult {
    pub case: Case,
    pub range: f32,
    pub bursts: u32,
    /// Hit chance of shot 1, 2, ... (0..1).
    pub by_shot: Vec<f32>,
    /// Horizontal speed over run speed when the first shot left.
    pub first_speed_frac: f32,
    /// The cone half-angle of the first and the last shot, degrees.
    pub first_cone: f32,
    pub last_cone: f32,
}

impl BenchResult {
    /// Mean hit chance over the burst.
    pub fn mean(&self) -> f32 {
        self.by_shot.iter().sum::<f32>() / self.by_shot.len().max(1) as f32
    }
}

/// Fires `bursts` bursts of `shots` shots with `class`'s rifle at a target
/// `range` metres away. Deterministic for a `seed`.
pub fn bench(class: &ClassSpec, case: Case, range: f32, shots: u32, bursts: u32, seed: u64) -> BenchResult {
    let mut world = ShapeWorld::new();
    world.add_floor(0.0);
    let t = &class.movement;
    let w = &class.weapon;
    let mut hits = vec![0u32; shots as usize];
    let (mut first_speed, mut first_cone, mut last_cone) = (0.0, 0.0, 0.0);
    for b in 0..bursts {
        let mut mover = MoveState::new(Vec3::ZERO, t);
        let mut gun = WeaponState::new(w, seed.wrapping_mul(0x9e37_79b9).wrapping_add(u64::from(b)));
        let mut aim = Aim::default();
        let crouch = case.stance == Stance::Crouched;
        let mut wish = match case.stance {
            Stance::Strafe | Stance::Release | Stance::CounterStrafe => Vec2::X,
            _ => Vec2::ZERO,
        };
        // Settle, raise the sights and get up to speed: one second.
        let mut time = 0.0f32;
        let step = |mover: &mut MoveState, gun: &mut WeaponState, wish: Vec2, trigger: bool| {
            let mi = MoveInput { wish, crouch, ads: gun.ads, ..Default::default() };
            mover.step(&mi, t, &world, DT);
            let wi = WeaponInput {
                trigger,
                ads: case.ads,
                speed_frac: mover.speed() / t.run_speed.max(1e-3),
                airborne: !mover.grounded,
                crouched: mover.crouched,
                ..Default::default()
            };
            // The cone a shot leaving in this step gets (near enough).
            let cone = gun.spread(&wi, w);
            (gun.tick(&wi, w, DT), wi, cone)
        };
        while time < 1.0 {
            step(&mut mover, &mut gun, wish, false);
            time += DT;
        }
        // Stop (or not) before the trigger.
        let strafe_dir = mover.velocity.normalize_or_zero();
        match case.stance {
            Stance::Release => wish = Vec2::ZERO,
            Stance::CounterStrafe => wish = -Vec2::X,
            _ => {}
        }
        let mut wait = if matches!(case.stance, Stance::Release | Stance::CounterStrafe) { REACT_SECONDS } else { 0.0 };
        let mut fired = 0u32;
        let mut guard = 0;
        while fired < shots && guard < 20_000 {
            guard += 1;
            // A counter-strafe lets go of the key once the soldier stops.
            if case.stance == Stance::CounterStrafe && wish != Vec2::ZERO && mover.velocity.dot(strafe_dir) <= 0.05 {
                wish = Vec2::ZERO;
            }
            let trigger = wait <= 0.0;
            let (ev, wi, cone) = step(&mut mover, &mut gun, wish, trigger);
            wait -= DT;
            for shot in &ev.shots {
                if fired >= shots {
                    break;
                }
                // Where the bolt goes relative to the aim point: the cone,
                // plus the kick the shooter has not pulled down.
                let off = shot.spread + aim.recoil;
                let miss = range * off.length().to_radians().tan();
                if miss <= TORSO_RADIUS {
                    hits[fired as usize] += 1;
                }
                if b == 0 {
                    if fired == 0 {
                        first_speed = wi.speed_frac;
                        first_cone = cone;
                    }
                    last_cone = cone;
                }
                aim.kick(shot.kick * (1.0 - case.pull));
                fired += 1;
            }
            aim.recover(gun.since_shot, &w.recoil, DT);
        }
    }
    BenchResult {
        case,
        range,
        bursts,
        by_shot: hits.iter().map(|&h| h as f32 / bursts.max(1) as f32).collect(),
        first_speed_frac: first_speed,
        first_cone,
        last_cone,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tuning::SimTuning;

    fn class() -> ClassSpec {
        ClassSpec::new("x", &SimTuning::default(), None, None)
    }

    #[test]
    fn the_bench_is_deterministic_and_counts_every_shot() {
        let c = class();
        let a = bench(&c, CASES[0], 20.0, 5, 50, 1);
        let b = bench(&c, CASES[0], 20.0, 5, 50, 1);
        assert_eq!(a, b);
        assert_eq!(a.by_shot.len(), 5);
        assert!(a.by_shot.iter().all(|h| (0.0..=1.0).contains(h)));
    }

    #[test]
    fn moving_and_range_never_help() {
        let c = class();
        let still = bench(&c, CASES[1], 20.0, 6, 300, 2);
        let strafe = bench(&c, CASES[4], 20.0, 6, 300, 2);
        let far = bench(&c, CASES[1], 40.0, 6, 300, 2);
        assert!(strafe.first_speed_frac > 0.6, "{}", strafe.first_speed_frac);
        assert!(still.mean() >= strafe.mean() && still.mean() >= far.mean());
    }

    #[test]
    fn a_counter_strafe_stops_before_the_trigger_and_letting_go_does_not() {
        let c = class();
        let counter = bench(&c, CASES[7], 20.0, 1, 4, 3);
        let release = bench(&c, CASES[5], 20.0, 1, 4, 3);
        assert!(counter.first_speed_frac < 0.05, "{}", counter.first_speed_frac);
        assert!(release.first_speed_frac > 0.25, "{}", release.first_speed_frac);
    }
}
