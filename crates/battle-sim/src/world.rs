//! [`SceneWorld`]: the static map as the simulation sees it, a
//! [`CollisionWorld`] over two BVHs (shapes that stop bodies, shapes that
//! stop bolts) built from a [`BattleScene`]'s colliders.
//!
//! The BVHs only cull: every surviving shape is tested with the same
//! per-shape calls [`ShapeWorld`] makes, in ascending shape order, so the
//! two worlds give the same answers (a parity test checks it). Shapes with
//! no finite bounds (a half-space floor in tests) are always tested.
//!
//! Also the queries navigation and perception need: [`SceneWorld::clear_line`]
//! (line of sight against bullet-blocking shapes), [`SceneWorld::fits`] (a
//! capsule overlaps nothing that stops bodies) and [`SceneWorld::floors`]
//! (every surface on a vertical, top down).

use std::cell::{Cell, RefCell};

use parry3d::bounding_volume::{Aabb, BoundingVolume};
use parry3d::math::Pose;
use parry3d::partitioning::{Bvh, BvhBuildStrategy};
use parry3d::query::{self, Ray};
use parry3d::shape::Shape;

use battle_scene::BattleScene;
use glam::Vec3;

use crate::collide::{
    Blocks, Body, CollisionWorld, Contact, ContactQuery, RayHit, ShapeWorld, StaticShape, SweepHit, SweepQuery,
    nearest, ray_shape, ray_shape_with,
};
use crate::shapes::{TERRAIN_TILE, tiled_shape_world};

/// Bounds larger than this (metres) count as unbounded.
const HUGE: f32 = 1.0e6;

thread_local! {
    /// Candidate shape ids, reused by every query on this thread.
    static IDS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

/// Runs `f` with this thread's candidate buffer (a fresh one if a query
/// is already using it).
fn with_ids<R>(f: impl FnOnce(&mut Vec<u32>) -> R) -> R {
    IDS.with(|cell| match cell.try_borrow_mut() {
        Ok(mut ids) => f(&mut ids),
        Err(_) => f(&mut Vec::new()),
    })
}

/// One BVH over the shapes that block one kind of mover.
#[derive(Clone)]
struct Index {
    bvh: Bvh,
    /// BVH leaf index to shape index.
    leaves: Vec<u32>,
    /// Shapes without finite bounds, always tested.
    unbounded: Vec<u32>,
}

impl Index {
    fn build(shapes: &[StaticShape], keep: impl Fn(Blocks) -> bool) -> Index {
        let mut leaves = Vec::new();
        let mut boxes = Vec::new();
        let mut unbounded = Vec::new();
        for (i, s) in shapes.iter().enumerate().filter(|(_, s)| keep(s.blocks)) {
            let aabb = s.shape.compute_aabb(&s.pose);
            let finite = aabb.mins.is_finite()
                && aabb.maxs.is_finite()
                && aabb.mins.abs().max_element() < HUGE
                && aabb.maxs.abs().max_element() < HUGE;
            if finite {
                leaves.push(i as u32);
                boxes.push(aabb);
            } else {
                unbounded.push(i as u32);
            }
        }
        let bvh = Bvh::from_leaves(BvhBuildStrategy::Binned, &boxes);
        Index { bvh, leaves, unbounded }
    }

    /// Shapes whose bounds touch `aabb`, ascending.
    fn candidates(&self, aabb: &Aabb, out: &mut Vec<u32>) {
        out.clear();
        out.extend(self.bvh.intersect_aabb(aabb).map(|leaf| self.leaves[leaf as usize]));
        out.extend_from_slice(&self.unbounded);
        out.sort_unstable();
    }

    fn len(&self) -> usize {
        self.leaves.len() + self.unbounded.len()
    }
}

/// The static map: a [`CollisionWorld`] with a BVH per mover kind.
#[derive(Clone)]
pub struct SceneWorld {
    shapes: Vec<StaticShape>,
    body: Index,
    bolt: Index,
}

impl SceneWorld {
    /// Every scene collider that stops bodies or bolts (see
    /// [`crate::shapes::shape_world`]), with the terrain cut into small
    /// tiles ([`crate::shapes::tiled_shape_world`]) so a query touches only
    /// the cells near it. A few tens of milliseconds on tat2.
    pub fn build(scene: &BattleScene) -> SceneWorld {
        SceneWorld::from_shapes(tiled_shape_world(scene, TERRAIN_TILE))
    }

    /// From any list of shapes (tests).
    pub fn from_shapes(world: ShapeWorld) -> SceneWorld {
        let shapes = world.shapes;
        let body = Index::build(&shapes, |b| b.bodies);
        let bolt = Index::build(&shapes, |b| b.bolts);
        SceneWorld { shapes, body, bolt }
    }

    /// The shapes, in the order they are tested.
    pub fn shapes(&self) -> &[StaticShape] {
        &self.shapes
    }

    /// How many shapes stop bodies and how many stop bolts.
    pub fn counts(&self) -> (usize, usize) {
        (self.body.len(), self.bolt.len())
    }

    /// True when nothing that stops bolts lies on the segment from `a` to
    /// `b` (line of sight: the invisible soldier-only walls do not block it).
    pub fn clear_line(&self, a: Vec3, b: Vec3) -> bool {
        let d = b - a;
        let len = d.length();
        if len < 1e-6 {
            return true;
        }
        self.ray(a, d / len, len).is_none()
    }

    /// True when `body` standing at `feet` overlaps nothing that stops bodies.
    pub fn fits(&self, body: Body, feet: Vec3) -> bool {
        let capsule = body.capsule();
        let pose = Pose::from_translation(body.center(feet));
        let aabb = capsule.compute_aabb(&pose);
        with_ids(|ids| {
            self.body.candidates(&aabb, ids);
            ids.iter().all(|&i| {
                let s = &self.shapes[i as usize];
                !query::intersection_test(&s.pose, s.shape.as_ref(), &pose, &capsule).is_ok_and(|r| r.intersecting)
            })
        })
    }

    /// Every surface that stops bodies on the vertical through `x, z`
    /// between `y_max` and `y_min`, top down, appended to `out`: the tops
    /// of solids and floors (normal up) and the undersides met on the way
    /// out of a solid or under a deck (normal down). Normals tell floors
    /// from ceilings and steep faces.
    pub fn floors(&self, x: f32, z: f32, y_max: f32, y_min: f32, out: &mut Vec<RayHit>) {
        const STEP: f32 = 1e-3;
        let mut y = y_max;
        let aabb = Aabb::new(Vec3::new(x, y_min, z), Vec3::new(x, y_max, z));
        with_ids(|ids| {
            self.body.candidates(&aabb, ids);
            for _ in 0..64 {
                if y <= y_min {
                    break;
                }
                let ray = Ray::new(Vec3::new(x, y, z), Vec3::NEG_Y);
                let hits = ids.iter().filter_map(|&i| ray_shape_with(&self.shapes[i as usize], &ray, y - y_min, false));
                let Some(hit) = nearest(hits.filter(|h| h.distance > 0.0), |h| h.distance) else { break };
                out.push(hit);
                y = hit.point.y - STEP;
            }
        })
    }

    fn cast(&self, index: &Index, origin: Vec3, dir: Vec3, max_distance: f32) -> Option<RayHit> {
        if max_distance.is_nan() || max_distance <= 0.0 || !dir.is_finite() || !origin.is_finite() {
            return None;
        }
        let ray = Ray::new(origin, dir);
        // Nearest hit, ties to the lower shape index (the order ShapeWorld uses).
        let found: Cell<Option<(u32, RayHit)>> = Cell::new(None);
        let consider = |i: u32| {
            let h = ray_shape(&self.shapes[i as usize], &ray, max_distance)?;
            let better =
                found.get().is_none_or(|(j, b)| h.distance < b.distance || (h.distance == b.distance && i < j));
            if better {
                found.set(Some((i, h)));
            }
            Some(h.distance)
        };
        index.bvh.cast_ray(&ray, max_distance, |leaf, _| consider(index.leaves[leaf as usize]));
        for &i in &index.unbounded {
            consider(i);
        }
        found.get().map(|(_, h)| h)
    }
}

impl CollisionWorld for SceneWorld {
    fn sweep(&self, body: Body, feet: Vec3, dir: Vec3, max_distance: f32) -> Option<SweepHit> {
        let q = SweepQuery::new(body, feet, dir, max_distance);
        let capsule = body.capsule();
        let start = Pose::from_translation(body.center(feet));
        let end = Pose::from_translation(body.center(feet) + dir * max_distance.max(0.0));
        let aabb = capsule.compute_aabb(&start).merged(&capsule.compute_aabb(&end));
        with_ids(|ids| {
            self.body.candidates(&aabb, ids);
            nearest(ids.iter().filter_map(|&i| q.against(&self.shapes[i as usize])), |h| h.distance)
        })
    }

    fn contacts(&self, body: Body, feet: Vec3, margin: f32, out: &mut Vec<Contact>) {
        let q = ContactQuery::new(body, feet, margin);
        let aabb = body.capsule().compute_aabb(&Pose::from_translation(body.center(feet))).loosened(margin.max(0.0));
        with_ids(|ids| {
            self.body.candidates(&aabb, ids);
            out.extend(ids.iter().filter_map(|&i| q.against(&self.shapes[i as usize])));
        })
    }

    fn ray(&self, origin: Vec3, dir: Vec3, max_distance: f32) -> Option<RayHit> {
        self.cast(&self.bolt, origin, dir, max_distance)
    }

    fn body_ray(&self, origin: Vec3, dir: Vec3, max_distance: f32) -> Option<RayHit> {
        self.cast(&self.body, origin, dir, max_distance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::SimRng;

    const BODY: Body = Body { radius: 0.35, height: 1.9 };

    fn close(a: f32, b: f32, tol: f32) -> bool {
        (a - b).abs() <= tol
    }

    fn same_sweep(a: Option<SweepHit>, b: Option<SweepHit>) -> bool {
        match (a, b) {
            (None, None) => true,
            (Some(a), Some(b)) => close(a.distance, b.distance, 1e-3) && a.normal.abs_diff_eq(b.normal, 1e-2),
            _ => false,
        }
    }

    fn same_ray(a: Option<RayHit>, b: Option<RayHit>) -> bool {
        match (a, b) {
            (None, None) => true,
            (Some(a), Some(b)) => close(a.distance, b.distance, 1e-3) && a.normal.abs_diff_eq(b.normal, 1e-2),
            _ => false,
        }
    }

    /// Random sweeps, contacts and rays on the test arena: the BVH world and
    /// the brute-force world agree.
    #[test]
    fn parity_with_the_brute_force_world_on_the_test_arena() {
        let scene = battle_scene::test_arena();
        let fast = SceneWorld::build(&scene);
        // The same shapes (terrain tiles included), tested one by one.
        let brute = ShapeWorld { shapes: fast.shapes().to_vec() };
        assert!(fast.shapes().len() > crate::shapes::shape_world(&scene).shapes.len(), "the terrain is tiled");
        let mut rng = SimRng::new(7);
        let point = |rng: &mut SimRng| Vec3::new(rng.range(-34.0, 34.0), rng.range(-1.0, 5.0), rng.range(-34.0, 34.0));
        let (mut sweeps, mut rays) = (0, 0);
        for i in 0..10_000 {
            let p = point(&mut rng);
            let dir = Vec3::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)).normalize_or(Vec3::X);
            let dist = rng.range(0.0, 30.0);
            let (a, b) = (brute.sweep(BODY, p, dir, dist), fast.sweep(BODY, p, dir, dist));
            assert!(same_sweep(a, b), "sweep {i} from {p} along {dir}: {a:?} vs {b:?}");
            sweeps += usize::from(a.is_some());
            let (a, b) = (brute.ray(p, dir, dist * 3.0), fast.ray(p, dir, dist * 3.0));
            assert!(same_ray(a, b), "ray {i} from {p} along {dir}: {a:?} vs {b:?}");
            rays += usize::from(a.is_some());
            let (a, b) = (brute.body_ray(p, dir, dist * 3.0), fast.body_ray(p, dir, dist * 3.0));
            assert!(same_ray(a, b), "body ray {i} from {p} along {dir}: {a:?} vs {b:?}");
            let (mut ca, mut cb) = (Vec::new(), Vec::new());
            brute.contacts(BODY, p, 0.05, &mut ca);
            fast.contacts(BODY, p, 0.05, &mut cb);
            assert_eq!(ca.len(), cb.len(), "contacts {i} at {p}");
            for (x, y) in ca.iter().zip(&cb) {
                assert!(close(x.distance, y.distance, 1e-4) && x.normal.abs_diff_eq(y.normal, 1e-3), "{x:?} {y:?}");
            }
        }
        // The test exercised hits, not only misses.
        assert!(sweeps > 1000 && rays > 1000, "{sweeps} sweeps and {rays} rays hit");
    }

    #[test]
    fn line_of_sight_fit_and_floors() {
        let scene = battle_scene::test_arena();
        let w = SceneWorld::build(&scene);
        // The wall at z = 20 (3 m high) blocks a line across it, not one above it.
        assert!(!w.clear_line(Vec3::new(0.0, 1.5, 15.0), Vec3::new(0.0, 1.5, 25.0)));
        assert!(w.clear_line(Vec3::new(0.0, 4.0, 15.0), Vec3::new(0.0, 4.0, 25.0)));
        // The invisible boundary walls stop bodies, not sight.
        assert!(w.clear_line(Vec3::new(30.0, 1.5, 0.0), Vec3::new(40.0, 1.5, 0.0)));
        assert!(w.fits(BODY, Vec3::new(0.0, 0.05, 0.0)));
        assert!(!w.fits(BODY, Vec3::new(5.0, 0.05, 5.0)), "inside the crate");
        // On the platform (top at y = 2) the vertical meets its top, then the ground.
        let mut hits = Vec::new();
        w.floors(12.0, -12.0, 10.0, -5.0, &mut hits);
        assert!(hits.len() >= 2, "{hits:?}");
        assert!(close(hits[0].point.y, 2.0, 1e-3) && hits[0].normal.y > 0.99, "{hits:?}");
        assert!(hits.iter().any(|h| close(h.point.y, 0.0, 0.05) && h.normal.y > 0.99), "{hits:?}");
    }

    #[test]
    fn a_half_space_floor_is_always_tested() {
        let mut shapes = ShapeWorld::new();
        shapes.add_floor(0.0);
        let w = SceneWorld::from_shapes(shapes);
        let hit = w.sweep(BODY, Vec3::new(100.0, 1.0, -300.0), Vec3::NEG_Y, 2.0).expect("floor");
        assert!(close(hit.distance, 1.0, 1e-3));
    }
}
