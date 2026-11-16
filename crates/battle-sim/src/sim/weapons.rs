//! Phase 6b: weapons in id order; shots become bolts (S3: and pellets,
//! rockets, grenades and packs). Owned by the **arms** module
//! (`docs/design/s3-classes.md` 9.3); the skeleton moved S2's rifle code
//! here unchanged and added the one rule the t3-support module relies on:
//! a soldier whose hands are busy (a revive or a repair) or who is still
//! getting up neither fires, aims, nor reloads.

use glam::{EulerRot, Quat, Vec3};

use super::{BoltExtra, BoltFlight, Fnv, Match};
use crate::ballistics::Bolt;
use crate::events::{MatchEvent, NoiseKind, ProjectileKind, noise};
use crate::ids::BoltId;
use crate::weapon::WeaponInput;

impl Match {
    /// Phase 6b: rifles in id order; shots become bolts.
    pub(super) fn weapons(&mut self, dt: f32) {
        for i in 0..self.soldiers.len() {
            let s = &mut self.soldiers[i];
            if !s.is_alive() {
                continue;
            }
            let class = &self.classes[s.class];
            let input = s.input;
            // S3: hands busy with a revive or repair, or still getting up.
            let held = s.busy || self.tick < s.up_until;
            let m = &s.mover;
            let winput = WeaponInput {
                trigger: input.fire && !held,
                ads: input.ads && !held,
                reload: input.reload_pressed && !held,
                sprinting: m.sprinting,
                blocked: m.is_mantling(),
                speed_frac: m.speed() / class.movement.run_speed.max(1e-3),
                airborne: !m.grounded,
                crouched: m.crouched,
            };
            let wev = s.gun.tick(&winput, &class.weapon, dt);
            let eye = s.eye();
            let slot = s.kit.slot;
            for shot in &wev.shots {
                // The shot leaves where the crosshair is, then the view kicks.
                let view = Quat::from_euler(
                    EulerRot::YXZ,
                    s.aim.view_yaw().to_radians(),
                    s.aim.view_pitch().to_radians(),
                    0.0,
                );
                let cone =
                    Quat::from_euler(EulerRot::YXZ, (-shot.spread.x).to_radians(), shot.spread.y.to_radians(), 0.0);
                let dir = view * cone * Vec3::NEG_Z;
                let id = BoltId(self.next_bolt);
                self.next_bolt = self.next_bolt.wrapping_add(1);
                let bolt = Bolt::new(eye, dir, class.bolt.speed, class.bolt.max_range);
                let dir = bolt.dir;
                self.bolts.push(BoltFlight {
                    id,
                    shooter: s.id,
                    team: s.team,
                    bolt,
                    born: self.tick,
                    kind: ProjectileKind::Bolt,
                    slot,
                });
                self.bolt_extra.push(BoltExtra { first_step: Some(shot.age), near: Vec::new(), nearing: Vec::new() });
                s.aim.kick(shot.kick);
                s.fired_at = Some(self.tick);
                s.score.shots += 1;
                self.extra[i].anim_shots += 1;
                self.events.push(MatchEvent::Shot {
                    soldier: s.id,
                    bolt: id,
                    origin: eye,
                    dir,
                    slot,
                    kind: ProjectileKind::Bolt,
                });
                self.events.push(MatchEvent::Noise {
                    source: s.id,
                    pos: eye,
                    radius: noise::GUNSHOT,
                    kind: NoiseKind::Gunshot,
                });
            }
            if wev.reload_started {
                self.events.push(MatchEvent::Reload { soldier: s.id });
            }
            if wev.dry_fire {
                self.events.push(MatchEvent::DryFire { soldier: s.id });
            }
            s.aim.recover(s.gun.since_shot, &class.weapon.recoil, dt);
        }
    }

    /// Arms state for [`Match::state_hash`], only where it differs from the
    /// default (a GCW match has none, so its hash is as before S3).
    pub(super) fn hash_arms(&self, h: &mut Fnv) {
        for s in &self.soldiers {
            if s.kit.slot != 0 || s.kit.gadget.count != 0 {
                h.u64(u64::from(s.id.0));
                h.u64(u64::from(s.kit.slot));
                h.u64(u64::from(s.kit.gadget.count));
            }
        }
        for g in &self.grenades {
            h.u64(u64::from(g.id));
            h.vec3(g.pos);
        }
        for p in &self.pickups {
            h.u64(u64::from(p.id));
            h.vec3(p.pos);
        }
    }
}
