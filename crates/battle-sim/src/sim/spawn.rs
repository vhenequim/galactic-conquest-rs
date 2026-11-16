//! Phase 3: spawns (`docs/design/s3-classes.md` 1.2 and 1.7). Owned by the
//! **t3-support** module, which builds the spawn waves here (with
//! `sim/life.rs`'s ready ticks) and the `Wave` events; the skeleton moved
//! S2's code here unchanged and added the class pick: a soldier's
//! `pending_class` (the spawn screen's [`Match::request_class`], a bot's
//! `Agents::class_choice`) plays from its next spawn, and downed bodies
//! count toward the team's units.

use glam::{Vec2, Vec3};
use soldier::Animator;

use super::{Match, SPAWN_SIGHT_RANGE, animator_config, open_yaw};
use crate::agents::Agents;
use crate::collide::Body;
use crate::events::MatchEvent;
use crate::ids::{PostId, SoldierId};
use crate::movement::MoveState;
use crate::rng::{SimRng, tag};
use crate::soldier::{Life, Soldier};
use crate::weapon::{Aim, WeaponState};

impl Match {
    /// Phase 3: waiting soldiers whose wait is over spawn at their chosen
    /// post (bots through `Agents::spawn_choice`), with the class they
    /// picked.
    pub(super) fn spawn_phase(&mut self, agents: &mut dyn Agents, _dt: f32) {
        let mut choices = Vec::new();
        let mut picks = Vec::new();
        {
            let view = self.view_with(&self.prev_events);
            for s in &self.soldiers {
                if let Life::Waiting { ready_at, choice } = s.life
                    && ready_at <= self.tick
                {
                    let pick = if s.is_bot() { agents.spawn_choice(&view, s.id) } else { choice };
                    if s.is_bot()
                        && let Some(c) = agents.class_choice(&view, s.id)
                    {
                        picks.push((s.id, c));
                    }
                    if let Some(post) = pick {
                        choices.push((s.id, post));
                    }
                }
            }
        }
        for (id, c) in picks {
            let team = self.soldiers[id.index()].team;
            let ok = self.classes.get(c).is_some_and(|k| self.setup.class_index_of(team, &k.class) == Some(c));
            if ok {
                self.soldiers[id.index()].pending_class = Some(c);
            }
        }
        // A post with no free point stays full for the rest of the tick.
        let mut full = vec![false; self.scene.command_posts.len()];
        for (id, post) in choices {
            if full.get(post.index()).copied().unwrap_or(true) {
                continue;
            }
            if self.spawn(id, post) == Some(false) {
                full[post.index()] = true;
            }
        }
    }

    /// Puts a soldier at a free spawn point of `post`: no soldier within
    /// the clear radius, the standing capsule fits, and preferably no
    /// enemy can see it (a rule of the game, the same for everyone).
    /// `Some(true)` when it spawned, `Some(false)` when no point is free,
    /// `None` when the team may not spawn there.
    pub(super) fn spawn(&mut self, id: SoldierId, post: PostId) -> Option<bool> {
        let team = self.soldiers[id.index()].team;
        if !self.conquest.can_spawn(team, post) {
            return None;
        }
        let units = usize::from(self.setup.team(team).units);
        // Downed bodies count: revives never put more than `units` on the field.
        if self.soldiers.iter().filter(|s| s.team == team && s.on_field()).count() >= units {
            return None;
        }
        let cp = self.scene.command_posts.get(post.index())?;
        let n = cp.spawns.len();
        if n == 0 {
            return None;
        }
        // Presence is last tick's: check for enemies inside now too.
        if let Some(v) = &cp.capture {
            let inside = |s: &Soldier| {
                let f = s.mover.feet;
                v.contains(f.to_array()) || v.contains((f + Vec3::Y * 1.2).to_array())
            };
            if self.soldiers.iter().any(|o| o.is_alive() && o.team != team && inside(o)) {
                return None;
            }
        }
        let clear = self.tuning.conquest.spawn_clear_radius;
        // S3: the class picked on the spawn screen (or by the bot's brain)
        // plays from this spawn.
        if let Some(c) = self.soldiers[id.index()].pending_class.take()
            && c < self.classes.len()
        {
            self.soldiers[id.index()].class = c;
        }
        let class = &self.classes[self.soldiers[id.index()].class];
        let body = Body { radius: class.movement.radius, height: class.movement.stand_height };
        let start = self.spawn_cursor[post.index()] % n;
        let enemies: Vec<Vec3> =
            self.soldiers.iter().filter(|o| o.is_alive() && o.team != team).map(|o| o.eye()).collect();
        let mut fallback = None;
        let mut pick = None;
        for k in (0..n).map(|k| (start + k) % n) {
            let p = Vec3::from(cp.spawns[k].position);
            let taken = self.soldiers.iter().any(|o| o.is_alive() && o.mover.feet.distance(p) < clear);
            if taken || !self.world.fits(body, p + Vec3::Y * 0.05) {
                continue;
            }
            let chest = p + Vec3::Y * 1.2;
            let seen =
                enemies.iter().any(|&e| e.distance(chest) < SPAWN_SIGHT_RANGE && self.world.clear_line(e, chest));
            if !seen {
                pick = Some(k);
                break;
            }
            fallback.get_or_insert(k);
        }
        let Some(k) = pick.or(fallback) else { return Some(false) };
        self.spawn_cursor[post.index()] = (k + 1) % n;
        let point = cp.spawns[k];
        let feet = Vec3::from(point.position) + Vec3::Y * 0.02;
        let config = animator_config(class);
        // A scene heading (0 faces +Z) as a view yaw (0 looks along -Z);
        // a spawn point facing a wall turns to the most open direction.
        let yaw = open_yaw(&self.world, feet + Vec3::Y * class.movement.eye_stand, point.yaw.to_degrees() + 180.0);
        let s = &mut self.soldiers[id.index()];
        s.mover = MoveState::new(feet, &class.movement);
        s.aim = Aim { yaw: yaw.rem_euclid(360.0), pitch: 0.0, recoil: Vec2::ZERO, shake: Vec2::ZERO };
        s.gun = WeaponState::new(
            &class.weapon,
            SimRng::stream(self.setup.seed, tag::WEAPON, self.tick ^ (u64::from(id.0) << 32)).next_u64(),
        );
        s.health = class.soldier.health;
        s.max_health = class.soldier.health;
        s.since_damage = 0.0;
        s.life = Life::Alive;
        s.feet_prev = feet;
        s.spawned_at = self.tick;
        s.fired_at = None;
        s.hitboxes.clear();
        // A new class may bring another rig.
        s.animator = class.rig.as_ref().map(|_| Animator::new(config));
        s.kit = crate::arms::kit_for(class);
        s.down_health = 0.0;
        s.downs = 0;
        s.up_until = 0;
        s.busy = false;
        let ex = &mut self.extra[id.index()];
        ex.anim_shots = 0;
        ex.anim_hit = None;
        ex.spawn_request = None;
        self.events.push(MatchEvent::Spawned { soldier: id, post, at: feet });
        Some(true)
    }
}
