//! Phase 8: falls (zero health), kill zones, regeneration, respawn waits
//! (`docs/design/s3-classes.md` 1.1 to 1.3, 2.1). Owned by the
//! **t3-support** module, which builds T3 here: down or death per the side's
//! `ZeroHealth`, the bleed-out, giving up, the medic call, the regeneration
//! cap and the waves. The skeleton moved S2's code here unchanged (every
//! fall is a death; regeneration to full; the individual respawn wait).

use std::f32::consts::FRAC_PI_2;

use glam::{Quat, Vec3};

use super::damage::Fall;
use super::{DEATH_CLIP_SECONDS, Fnv, Match};
use crate::classes::ClassSpec;
use crate::events::{DeathCause, HitCause, MatchEvent};
use crate::hitbox::{Hitbox, mannequin};
use crate::ids::{SoldierId, Tick};
use crate::soldier::{Life, Soldier};

/// How a soldier may move this tick (phase 4 reads it for every standing
/// soldier): a reviver or repairer slowly and crouched, a soldier getting
/// up crouched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MoveLimits {
    /// Scales the movement wish (1: free).
    pub wish_scale: f32,
    /// Forced crouch.
    pub crouch: bool,
    pub sprint: bool,
    pub jump: bool,
}

/// The movement limits of `s` at `tick`. Skeleton: none.
pub(super) fn move_limits(_s: &Soldier, _class: &ClassSpec, _tick: Tick) -> MoveLimits {
    MoveLimits { wish_scale: 1.0, crouch: false, sprint: true, jump: true }
}

/// A downed mannequin (no rig): the standing layout laid on its back along
/// `yaw` (radians, 0 looks along -Z), head first, 0.15 m off the floor.
pub(super) fn downed_mannequin(feet: Vec3, yaw: f32) -> Vec<Hitbox> {
    let lie = Quat::from_rotation_x(-FRAC_PI_2);
    let lift = Vec3::Y * 0.15;
    mannequin(1.9).iter().map(|h| Hitbox { a: lie * h.a + lift, b: lie * h.b + lift, ..*h }.placed(feet, yaw)).collect()
}

impl Match {
    /// Phase 8: kill zones, then every fall in order, then regeneration
    /// and the respawn waits.
    pub(super) fn resolve_falls(&mut self, mut falls: Vec<Fall>, dt: f32) {
        for s in self.soldiers.iter().filter(|s| s.is_alive()) {
            if self.kill_zones.kills(s.mover.feet) && !falls.iter().any(|d| d.victim == s.id) {
                falls.push(Fall {
                    victim: s.id,
                    killer: None,
                    zone: None,
                    distance: 0.0,
                    cause: HitCause::Bolt,
                    overkill: 0.0,
                });
            }
        }
        for f in falls {
            self.fall(f);
        }
        self.life(dt);
    }

    /// A soldier at zero health. Skeleton: it dies (the death clip starts,
    /// its class's ticket cost goes: a B1 half a ticket).
    fn fall(&mut self, d: Fall) {
        let s = &mut self.soldiers[d.victim.index()];
        if !s.is_alive() {
            return;
        }
        let cause = if d.killer.is_none() && d.zone.is_none() { DeathCause::KillZone } else { DeathCause::Shot };
        s.life = Life::Dead { at: self.tick };
        s.cause = Some(cause);
        s.health = s.health.min(0.0);
        s.hitboxes.clear();
        s.score.deaths += 1;
        let (team, halves) = (s.team, self.classes[s.class].ticket_halves);
        if let Some(k) = d.killer
            && k != d.victim
            && self.soldiers[k.index()].team != team
        {
            self.soldiers[k.index()].score.kills += 1;
        }
        self.events.push(MatchEvent::Killed {
            victim: d.victim,
            killer: d.killer,
            zone: d.zone,
            distance: d.distance,
            cause,
        });
        self.conquest.on_death_cost(team, halves, &mut self.events);
    }

    /// Regeneration and the respawn wait.
    fn life(&mut self, dt: f32) {
        let clip = (DEATH_CLIP_SECONDS / dt).round() as Tick;
        let wait = (self.tuning.conquest.respawn_wait / dt).round() as Tick;
        for (s, ex) in self.soldiers.iter_mut().zip(&mut self.extra) {
            match s.life {
                Life::Alive => {
                    let t = &self.classes[s.class].soldier;
                    s.since_damage += dt;
                    if t.regen_rate > 0.0 && s.since_damage >= t.regen_delay && s.health < s.max_health {
                        s.health = (s.health + t.regen_rate * dt).min(s.max_health);
                    }
                }
                Life::Dead { at } if self.tick >= at + clip => {
                    s.life = Life::Waiting { ready_at: at + wait, choice: ex.spawn_request.take() };
                }
                _ => {}
            }
        }
    }

    /// T3 state for [`Match::state_hash`], only where it differs from the
    /// default (a match with nobody downed hashes as before S3).
    pub(super) fn hash_t3(&self, h: &mut Fnv) {
        for s in &self.soldiers {
            if let Life::Downed { bleed_left, .. } = s.life {
                h.u64(u64::from(s.id.0));
                h.u64(u64::from(bleed_left));
                h.f32(s.down_health);
            }
        }
        for i in &self.interactions {
            h.u64(u64::from(i.actor.0));
            h.u64(u64::from(i.target.0));
            h.f32(i.progress);
        }
    }

    /// Downs a standing soldier now, as a hit would on a `Downed` side
    /// (scripts and tests: the downed view, revive scenes). Skeleton: does
    /// nothing and returns false; the t3-support module builds it.
    pub fn debug_down(&mut self, _id: SoldierId) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_downed_mannequin_lies_along_its_heading() {
        let boxes = downed_mannequin(Vec3::ZERO, 0.0);
        assert_eq!(boxes.len(), 7);
        let head = boxes[0];
        assert!(head.a.y < 0.5 && head.a.z < -1.4, "head ahead along -Z, low: {:?}", head.a);
        assert!(boxes.iter().all(|b| b.a.y > 0.0 && b.b.y > 0.0 && b.a.y < 0.6), "everything near the floor");
    }
}
