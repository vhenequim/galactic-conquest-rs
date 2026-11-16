//! Every hit's one entry point (`docs/design/s3-classes.md` 2.2): bolts,
//! pellets, rockets and blasts all call [`Match::apply_hit`]. Owned by the
//! **t3-support** module, which adds the downed body's own health, the
//! headshot and overkill rules and `Damaged { downed }`; the skeleton moved
//! S2's damage code here unchanged (a hit on a standing soldier at zero
//! health leaves a [`Fall`], resolved in `sim/life.rs`).
//!
//! The arms module builds [`Hit`]s (its fields are fixed); the t3-support
//! module may add fields to [`Fall`].

use glam::Vec3;

use super::Match;
use crate::events::{HitCause, MatchEvent};
use crate::hitbox::Zone;
use crate::ids::SoldierId;

/// One hit to apply.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Hit {
    pub target: SoldierId,
    pub source: SoldierId,
    /// Damage after the target's `taken` multipliers (the caller applies
    /// them: `damage_taken` for a bolt, `taken.explosive` for a blast).
    pub amount: f32,
    /// The zone hit (a blast: `Torso`).
    pub zone: Zone,
    pub cause: HitCause,
    pub point: Vec3,
    /// Where it came from (the HUD's damage direction).
    pub from: Vec3,
    /// Its unit direction (the hit reaction clip).
    pub dir: Vec3,
    /// Metres from the source.
    pub distance: f32,
}

/// A soldier at zero health this tick, to resolve in phase 8 (down or
/// death, `sim/life.rs`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fall {
    pub victim: SoldierId,
    pub killer: Option<SoldierId>,
    pub zone: Option<Zone>,
    pub distance: f32,
    pub cause: HitCause,
    /// Damage past the health left (the overkill rule: explosive damage
    /// 100 past it kills outright).
    pub overkill: f32,
}

impl Match {
    /// Applies a hit: health, `Damaged`, the shooter's score, the hit
    /// reaction; a [`Fall`] into `falls` when it takes the target to zero.
    /// A target already at zero this tick takes nothing more.
    pub(crate) fn apply_hit(&mut self, hit: Hit, falls: &mut Vec<Fall>) {
        let Hit { target, source: shooter, amount, zone, cause, point, from, dir, distance } = hit;
        let target_class = &self.classes[self.soldiers[target.index()].class];
        let flinches = target_class.flinch > 0.0;
        let enemy = self.soldiers[shooter.index()].team != self.soldiers[target.index()].team;
        let t = &mut self.soldiers[target.index()];
        if t.is_alive() && t.health > 0.0 {
            let dealt = amount.min(t.health);
            let overkill = amount - t.health;
            t.health -= amount;
            t.since_damage = 0.0;
            let killed = t.health <= 0.0;
            // Droids (flinch 0) play no hit reaction.
            if flinches {
                self.extra[target.index()].anim_hit = Some(dir);
            }
            self.events.push(MatchEvent::Damaged {
                target,
                shooter,
                amount,
                zone,
                point,
                from,
                killed,
                downed: false,
                cause,
            });
            if enemy {
                let sc = &mut self.soldiers[shooter.index()].score;
                sc.hits += 1;
                sc.headshots += u32::from(zone == Zone::Head);
                sc.damage += dealt;
            }
            if killed {
                falls.push(Fall { victim: target, killer: Some(shooter), zone: Some(zone), distance, cause, overkill });
            }
        }
    }
}
