//! Phase 7a: bolts in flight. Owned by the **arms** module
//! (`docs/design/s3-classes.md` 9.3), which adds pellets and rockets here;
//! the skeleton moved S2's code here unchanged except that downed bodies
//! are targets (T3) and every hit goes through `Match::apply_hit`
//! (`sim/damage.rs`, the t3-support module's).

use glam::Vec3;
use rayon::prelude::*;

use super::damage::{Fall, Hit};
use super::{BoltFlight, Match, NEAR_MISS_RADIUS};
use crate::ballistics::BoltStep;
use crate::classes::damage_taken;
use crate::events::{HitCause, MatchEvent};
use crate::ids::{SoldierId, TeamId};

/// Per-bolt state only the simulation needs.
#[derive(Clone, Debug, Default)]
pub(super) struct BoltExtra {
    /// The first step's length: the shot's age inside the tick it left.
    pub(super) first_step: Option<f32>,
    /// Soldiers this bolt already passed near (reported).
    pub(super) near: Vec<SoldierId>,
    /// Soldiers it is passing near, not yet at its closest to their head:
    /// the closest point and distance so far.
    pub(super) nearing: Vec<(SoldierId, Vec3, f32)>,
}

/// A soldier as a bolt target this tick.
#[derive(Clone, Copy, Debug)]
struct Target {
    id: SoldierId,
    team: TeamId,
    centre: Vec3,
    radius: f32,
    head: Vec3,
}

/// What one bolt did this tick.
struct BoltResult {
    step: BoltStep<SoldierId>,
    near: Vec<(SoldierId, Vec3, f32)>,
}

impl Match {
    /// Phase 7: every bolt one step (new ones by their age), in parallel;
    /// hits merged in bolt-id order, each through [`Match::apply_hit`].
    /// Returns the falls (zero health) to resolve.
    pub(super) fn fly_bolts(&mut self, dt: f32) -> Vec<Fall> {
        if self.bolts.is_empty() {
            return Vec::new();
        }
        let targets: Vec<Target> = self
            .soldiers
            .iter()
            // S3: downed bodies are targets too (finishing them).
            .filter(|s| s.on_field() && !s.hitboxes.is_empty())
            .map(|s| {
                let n = s.hitboxes.len() as f32 * 2.0;
                let centre = s.hitboxes.iter().fold(Vec3::ZERO, |c, h| c + h.a + h.b) / n;
                let radius = s
                    .hitboxes
                    .iter()
                    .map(|h| (h.a - centre).length().max((h.b - centre).length()) + h.radius)
                    .fold(0.0, f32::max);
                Target { id: s.id, team: s.team, centre, radius, head: s.head() }
            })
            .collect();
        let soldiers = &self.soldiers;
        let world = &*self.world;
        let ff = self.config.friendly_fire;
        let fly = |b: &mut BoltFlight, ex: &mut BoltExtra| -> BoltResult {
            let step = ex.first_step.take().unwrap_or(dt);
            let start = b.bolt.pos;
            let dir = b.bolt.dir;
            let reach = b.bolt.speed * step.max(0.0);
            let hittable = |t: &&Target| t.id != b.shooter && (ff || t.team != b.team);
            let candidates = targets
                .iter()
                .filter(hittable)
                .filter(|t| segment_sphere(start, dir, reach, t.centre, t.radius))
                .map(|t| (t.id, soldiers[t.id.index()].hitboxes.as_slice()));
            let result = b.bolt.step(step, world, candidates);
            let hit = match &result {
                BoltStep::Target { target, .. } => Some(*target),
                _ => None,
            };
            let travelled = (b.bolt.pos - start).length();
            let ended = !matches!(result, BoltStep::Flying);
            let mut near = Vec::new();
            // A near miss is reported once, at the bolt's closest approach
            // to the head (not where a step happened to end), so the
            // distance is the same at any tick rate.
            for t in targets.iter().filter(hittable) {
                if Some(t.id) == hit || ex.near.contains(&t.id) {
                    continue;
                }
                let raw = (t.head - start).dot(dir);
                let point = start + dir * raw.clamp(0.0, travelled);
                let distance = point.distance(t.head);
                let slot = ex.nearing.iter().position(|n| n.0 == t.id);
                if distance < NEAR_MISS_RADIUS {
                    match slot {
                        Some(i) if ex.nearing[i].2 <= distance => {}
                        Some(i) => ex.nearing[i] = (t.id, point, distance),
                        None => ex.nearing.push((t.id, point, distance)),
                    }
                }
                // Past the closest point: report the closest seen.
                if raw <= travelled
                    && let Some(i) = ex.nearing.iter().position(|n| n.0 == t.id)
                {
                    let (id, point, distance) = ex.nearing.swap_remove(i);
                    ex.near.push(id);
                    near.push((id, point, distance));
                }
            }
            if ended {
                // The bolt stops here: whatever it was nearing, it got no closer.
                for (id, point, distance) in ex.nearing.drain(..) {
                    if Some(id) != hit && !ex.near.contains(&id) {
                        ex.near.push(id);
                        near.push((id, point, distance));
                    }
                }
            }
            BoltResult { step: result, near }
        };
        let results: Vec<BoltResult> = match &self.pool {
            Some(pool) => pool.install(|| {
                self.bolts.par_iter_mut().zip(self.bolt_extra.par_iter_mut()).map(|(b, ex)| fly(b, ex)).collect()
            }),
            None => self.bolts.iter_mut().zip(self.bolt_extra.iter_mut()).map(|(b, ex)| fly(b, ex)).collect(),
        };

        let mut falls = Vec::new();
        let mut keep = Vec::with_capacity(results.len());
        for (i, r) in results.into_iter().enumerate() {
            let b = &self.bolts[i];
            for (soldier, point, distance) in r.near {
                let dir = b.bolt.dir;
                self.events.push(MatchEvent::NearMiss { soldier, shooter: b.shooter, point, distance, dir });
            }
            match r.step {
                BoltStep::Flying => keep.push(true),
                BoltStep::Expired => keep.push(false),
                BoltStep::World(hit) => {
                    self.events.push(MatchEvent::Impact {
                        bolt: b.id,
                        shooter: b.shooter,
                        point: hit.point,
                        normal: hit.normal,
                        on_target: false,
                    });
                    keep.push(false);
                }
                BoltStep::Target { target, zone, point, distance } => {
                    let (shooter, dir, id) = (b.shooter, b.bolt.dir, b.id);
                    let from = point - dir * distance;
                    let shooter_class = self.soldiers[shooter.index()].class;
                    let target_class = &self.classes[self.soldiers[target.index()].class];
                    let amount = damage_taken(&self.classes[shooter_class].damage, &target_class.taken, zone, distance);
                    let hit = Hit {
                        target,
                        source: shooter,
                        amount,
                        zone,
                        cause: HitCause::Bolt,
                        point,
                        from,
                        dir,
                        distance,
                    };
                    self.apply_hit(hit, &mut falls);
                    self.events.push(MatchEvent::Impact { bolt: id, shooter, point, normal: -dir, on_target: true });
                    keep.push(false);
                }
            }
        }
        let mut k = keep.iter();
        self.bolts.retain(|_| *k.next().unwrap_or(&false));
        let mut k = keep.iter();
        self.bolt_extra.retain(|_| *k.next().unwrap_or(&false));
        falls
    }
}

/// True when the segment from `start` along unit `dir` for `len` metres
/// passes within `radius` of `centre`.
fn segment_sphere(start: Vec3, dir: Vec3, len: f32, centre: Vec3, radius: f32) -> bool {
    let along = (centre - start).dot(dir).clamp(0.0, len.max(0.0));
    (start + dir * along).distance_squared(centre) <= radius * radius
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_sphere_culls() {
        assert!(segment_sphere(Vec3::ZERO, Vec3::X, 10.0, Vec3::new(5.0, 0.5, 0.0), 1.0));
        assert!(!segment_sphere(Vec3::ZERO, Vec3::X, 10.0, Vec3::new(5.0, 1.5, 0.0), 1.0));
        assert!(!segment_sphere(Vec3::ZERO, Vec3::X, 3.0, Vec3::new(5.0, 0.0, 0.0), 1.0));
        assert!(segment_sphere(Vec3::ZERO, Vec3::X, 3.0, Vec3::new(-0.5, 0.0, 0.0), 1.0));
    }
}
