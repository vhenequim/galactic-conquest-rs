//! A battle map's colliders as parry shapes, for avian (the running game)
//! and [`ShapeWorld`] (tests).
//!
//! Every [`battle_scene::Collider`] becomes one shape at its world pose:
//! triangle meshes (already in world space), boxes, balls, cylinders and
//! the terrain heightfield. Its [`battle_scene::Blocks`] decide the layers:
//! soldier-blocking shapes stop bodies ([`Layer::Body`](crate::physics::Layer)),
//! bullet-blocking shapes stop bolts. So the invisible `com_inv_col_*` walls
//! (soldiers only) stop the player and let bolts through, and vehicle-only
//! shapes are left out.
//!
//! Triangle meshes are double-sided: many building meshes are single-skin
//! open shells, and a capsule must slide along either face.

use avian3d::parry::math::Pose as ParryPose;
use avian3d::parry::shape::{HeightField, HeightFieldCellStatus, SharedShape};
use avian3d::parry::utils::Array2;
use battle_scene::{BattleScene, Collider, Heightfield, Shape};
use bevy::math::{Mat3, Quat, Vec3};

use crate::collide::{Blocks, ShapeWorld};

/// What a scene collider stops, for the shooter: bodies (soldier movement)
/// and bolts.
pub fn blocks_of(c: &Collider) -> Blocks {
    Blocks { bodies: c.blocks.soldier, bolts: c.blocks.bullet }
}

/// A scene pose as a rotation and translation. A rotation that is not
/// finite or not proper becomes the identity.
pub fn pose_parts(pose: &battle_scene::Pose) -> (Quat, Vec3) {
    let r = pose.rotation;
    // Row-major in the scene, column-major in glam.
    let m = Mat3::from_cols(
        Vec3::new(r[0][0], r[1][0], r[2][0]),
        Vec3::new(r[0][1], r[1][1], r[2][1]),
        Vec3::new(r[0][2], r[1][2], r[2][2]),
    );
    let t = Vec3::from(pose.translation);
    let t = if t.is_finite() { t } else { Vec3::ZERO };
    if !m.is_finite() || (m.determinant() - 1.0).abs() > 0.05 {
        return (Quat::IDENTITY, t);
    }
    (Quat::from_mat3(&m).normalize(), t)
}

/// A collider's parry shape and its world placement (rotation,
/// translation). `None` when the shape is empty or degenerate.
pub fn shape_of(c: &Collider) -> Option<(SharedShape, Quat, Vec3)> {
    let (rot, pos) = pose_parts(&c.pose);
    let positive = |v: f32| v.is_finite() && v > 1e-5;
    match &c.shape {
        Shape::Cuboid { half_extents: h } => {
            h.iter().all(|&v| positive(v)).then(|| (SharedShape::cuboid(h[0], h[1], h[2]), rot, pos))
        }
        Shape::Ball { radius } => positive(*radius).then(|| (SharedShape::ball(*radius), rot, pos)),
        Shape::Cylinder { half_height, radius } => (positive(*half_height) && positive(*radius))
            .then(|| (SharedShape::cylinder(*half_height, *radius), rot, pos)),
        Shape::TriMesh { vertices, triangles } => trimesh(vertices, triangles).map(|s| (s, rot, pos)),
        Shape::HeightField(h) => heightfield(h).map(|(s, centre)| (s, rot, pos + rot * centre)),
    }
}

/// A triangle mesh without out-of-range or degenerate triangles.
fn trimesh(vertices: &[[f32; 3]], triangles: &[[u32; 3]]) -> Option<SharedShape> {
    let verts: Vec<Vec3> = vertices.iter().map(|&v| Vec3::from(v)).collect();
    if verts.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let n = verts.len() as u32;
    let tris: Vec<[u32; 3]> = triangles
        .iter()
        .copied()
        .filter(|t| t.iter().all(|&i| i < n))
        .filter(|t| {
            let [a, b, c] = t.map(|i| verts[i as usize]);
            (b - a).cross(c - a).length_squared() > 1e-12
        })
        .collect();
    if tris.is_empty() {
        return None;
    }
    SharedShape::trimesh(verts, tris).ok()
}

/// The terrain as a parry heightfield, and the centre it is placed at.
/// Cells are split like the render mesh (even rows from `(c, r)` to
/// `(c + 1, r + 1)`, odd rows from `(c + 1, r)` to `(c, r + 1)`) and holes are
/// removed.
pub fn heightfield(h: &Heightfield) -> Option<(SharedShape, Vec3)> {
    let (cols, rows) = (h.columns, h.rows);
    if cols < 2 || rows < 2 || h.heights.len() < cols * rows || !(h.cell.is_finite() && h.cell > 0.0) {
        return None;
    }
    // Parry: row index along z, column index along x, column-major storage.
    let mut heights = Array2::repeat(rows, cols, 0.0f32);
    for r in 0..rows {
        for c in 0..cols {
            let v = h.heights[r * cols + c];
            heights[(r, c)] = if v.is_finite() { v } else { 0.0 };
        }
    }
    let size = Vec3::new((cols - 1) as f32 * h.cell, 1.0, (rows - 1) as f32 * h.cell);
    let mut field = HeightField::new(heights, size);
    for r in 0..rows - 1 {
        for c in 0..cols - 1 {
            let hole = h.holes.get(r * (cols - 1) + c).copied().unwrap_or(false);
            // Parry's default diagonal joins (c, r + 1) and (c + 1, r); the
            // zigzag one joins (c, r) and (c + 1, r + 1).
            let mut status =
                if r % 2 == 0 { HeightFieldCellStatus::ZIGZAG_SUBDIVISION } else { HeightFieldCellStatus::empty() };
            if hole {
                status |= HeightFieldCellStatus::CELL_REMOVED;
            }
            field.set_cell_status(r, c, status);
        }
    }
    let centre = Vec3::new(h.min[0] + size.x * 0.5, 0.0, h.min[1] + size.z * 0.5);
    Some((SharedShape::new(field), centre))
}

/// The scene's colliders that stop bodies or bolts, with their shapes.
pub fn shooter_colliders(scene: &BattleScene) -> impl Iterator<Item = (&Collider, SharedShape, Quat, Vec3)> {
    scene.colliders.iter().filter(|c| c.blocks.soldier || c.blocks.bullet).filter_map(|c| {
        let (s, r, p) = shape_of(c)?;
        Some((c, s, r, p))
    })
}

/// The scene as a brute-force [`ShapeWorld`] (tests and small maps).
pub fn shape_world(scene: &BattleScene) -> ShapeWorld {
    let mut w = ShapeWorld::new();
    for (c, shape, rot, pos) in shooter_colliders(scene) {
        w.shapes.push(crate::collide::StaticShape {
            pose: ParryPose::from_parts(pos, rot),
            shape,
            blocks: blocks_of(c),
        });
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collide::{Body, CollisionWorld};
    use battle_scene::{Blocks as SceneBlocks, Mask, Owner, Pose};

    const BODY: Body = Body { radius: 0.35, height: 1.9 };

    fn collider(shape: Shape, pose: Pose, blocks: SceneBlocks) -> Collider {
        let aabb = battle_scene::geom::shape_aabb(&shape, &pose);
        Collider { shape, pose, mask: Mask::NONE, blocks, owner: Owner::Arena, name: "t".into(), aabb }
    }

    #[test]
    fn every_shape_kind_converts_and_lands_where_the_scene_puts_it() {
        let turned = battle_scene::geom::pose_from_yaw(0.5, [3.0, 1.0, -2.0]);
        let cases = [
            Shape::Cuboid { half_extents: [1.0, 0.5, 2.0] },
            Shape::Ball { radius: 0.75 },
            Shape::Cylinder { half_height: 1.0, radius: 0.5 },
        ];
        for shape in cases {
            let c = collider(shape.clone(), turned, SceneBlocks::ALL);
            let (s, rot, pos) = shape_of(&c).expect("converts");
            // The scene's ray test and parry's agree on where the surface is.
            let origin = [3.0, 1.0, 10.0];
            let dir = [0.0, 0.0, -1.0];
            let want = c.raycast(origin, dir, 100.0).expect("scene ray hits");
            let ray = avian3d::parry::query::Ray::new(Vec3::from(origin), Vec3::from(dir));
            let got = s.cast_ray(&ParryPose::from_parts(pos, rot), &ray, 100.0, true).expect("parry ray hits");
            assert!((got - want).abs() < 1e-3, "{shape:?}: {got} vs {want}");
        }
        // A triangle in world space, any winding, and bad data.
        let tri = Shape::TriMesh {
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            triangles: vec![[0, 1, 2]],
        };
        assert!(shape_of(&collider(tri, Pose::IDENTITY, SceneBlocks::ALL)).is_some());
        let degenerate = Shape::TriMesh { vertices: vec![[0.0; 3]; 3], triangles: vec![[0, 1, 2], [0, 1, 7]] };
        assert!(shape_of(&collider(degenerate, Pose::IDENTITY, SceneBlocks::ALL)).is_none());
        assert!(shape_of(&collider(Shape::Ball { radius: 0.0 }, Pose::IDENTITY, SceneBlocks::ALL)).is_none());
    }

    #[test]
    fn heightfield_matches_the_scene_heights_and_holes() {
        // A 4 x 3 lattice with a slope along x and one hole.
        let (cols, rows, cell) = (4usize, 3usize, 2.0f32);
        let heights: Vec<f32> = (0..rows).flat_map(|_| (0..cols).map(|c| c as f32 * 0.5)).collect();
        let mut holes = vec![false; (cols - 1) * (rows - 1)];
        holes[cols - 1 + 2] = true; // row 1, column 2
        let h = Heightfield { columns: cols, rows, cell, min: [10.0, -4.0], heights, holes };
        let c = collider(Shape::HeightField(h.clone()), Pose::IDENTITY, SceneBlocks::ALL);
        let (s, rot, pos) = shape_of(&c).unwrap();
        let pose = ParryPose::from_parts(pos, rot);
        for (x, z) in [(10.5, -3.5), (13.0, -1.0), (15.5, -3.9), (11.0, -0.5)] {
            let ray = avian3d::parry::query::Ray::new(Vec3::new(x, 50.0, z), Vec3::NEG_Y);
            let t = s.cast_ray(&pose, &ray, 100.0, true).expect("ground below");
            let want = battle_scene::geom::heightfield_height(&h, x, z);
            assert!((50.0 - t - want).abs() < 1e-3, "({x}, {z}): {} vs {want}", 50.0 - t);
        }
        // The hole: cell (column 2, row 1) covers x 14..16, z -2..0.
        let ray = avian3d::parry::query::Ray::new(Vec3::new(15.0, 50.0, -1.0), Vec3::NEG_Y);
        assert!(s.cast_ray(&pose, &ray, 100.0, true).is_none());
    }

    /// Height on the render mesh's triangles: even rows split from (c, r) to
    /// (c + 1, r + 1), odd rows from (c + 1, r) to (c, r + 1).
    fn mesh_height(h: &Heightfield, x: f32, z: f32) -> f32 {
        let (fc, fr) = ((x - h.min[0]) / h.cell, (z - h.min[1]) / h.cell);
        let (c, r) = (fc.floor() as usize, fr.floor() as usize);
        let (tx, tz) = (fc - c as f32, fr - r as f32);
        let at = |c: usize, r: usize| h.heights[r * h.columns + c];
        let (h00, h10, h01, h11) = (at(c, r), at(c + 1, r), at(c, r + 1), at(c + 1, r + 1));
        if r % 2 == 0 {
            if tx >= tz { h00 + (h10 - h00) * tx + (h11 - h10) * tz } else { h00 + (h01 - h00) * tz + (h11 - h01) * tx }
        } else if tx + tz <= 1.0 {
            h00 + (h10 - h00) * tx + (h01 - h00) * tz
        } else {
            h11 + (h01 - h11) * (1.0 - tx) + (h10 - h11) * (1.0 - tz)
        }
    }

    #[test]
    fn heightfield_splits_cells_like_the_render_mesh() {
        // One raised corner per cell, so the two diagonals give different heights.
        let (cols, rows, cell) = (3usize, 3usize, 4.0f32);
        let mut heights = vec![0.0f32; cols * rows];
        heights[cols + 1] = 3.0; // the centre point
        let h = Heightfield { columns: cols, rows, cell, min: [-6.0, 2.0], heights, holes: vec![false; 4] };
        let c = collider(Shape::HeightField(h.clone()), Pose::IDENTITY, SceneBlocks::ALL);
        let (s, rot, pos) = shape_of(&c).unwrap();
        let pose = ParryPose::from_parts(pos, rot);
        for ix in 1..16 {
            for iz in 1..16 {
                let (x, z) = (-6.0 + ix as f32 * 0.5, 2.0 + iz as f32 * 0.5);
                let ray = avian3d::parry::query::Ray::new(Vec3::new(x, 50.0, z), Vec3::NEG_Y);
                let t = s.cast_ray(&pose, &ray, 100.0, true).expect("ground below");
                let want = mesh_height(&h, x, z);
                assert!((50.0 - t - want).abs() < 1e-3, "({x}, {z}): {} vs {want}", 50.0 - t);
            }
        }
    }

    #[test]
    fn blocks_decide_what_stops_bodies_and_bolts() {
        let mut scene = BattleScene::default();
        let wall = |x: f32, blocks| {
            collider(Shape::Cuboid { half_extents: [0.25, 2.0, 5.0] }, Pose::at([x, 2.0, 0.0]), blocks)
        };
        // An invisible soldier wall, a solid wall, and a vehicle-only one.
        scene.colliders =
            vec![wall(5.0, SceneBlocks::SOLDIER), wall(10.0, SceneBlocks::ALL), wall(2.0, SceneBlocks::VEHICLE)];
        let w = shape_world(&scene);
        assert_eq!(w.shapes.len(), 2, "the vehicle-only wall is left out");
        let eye = Vec3::new(0.0, 1.5, 0.0);
        let bolt = w.ray(eye, Vec3::X, 100.0).expect("the solid wall stops bolts");
        assert!((bolt.distance - 9.75).abs() < 1e-3, "{bolt:?}");
        let body = w.sweep(BODY, Vec3::new(0.0, 0.01, 0.0), Vec3::X, 100.0).expect("the invisible wall stops bodies");
        assert!((body.distance - (4.75 - BODY.radius)).abs() < 1e-3, "{body:?}");
        assert_eq!(blocks_of(&scene.colliders[0]), Blocks { bodies: true, bolts: false });
    }

    #[test]
    fn test_arena_converts_whole() {
        let scene = battle_scene::test_arena();
        let wanted = scene.colliders.iter().filter(|c| c.blocks.soldier || c.blocks.bullet).count();
        let w = shape_world(&scene);
        assert_eq!(w.shapes.len(), wanted);
        // Standing on the heightfield at the first imperial spawn.
        let p = scene.command_posts[0].spawns[0].position;
        let down = w.sweep(BODY, Vec3::new(p[0], 1.0, p[2]), Vec3::NEG_Y, 5.0).expect("ground");
        assert!((down.distance - 1.0).abs() < 1e-3 && down.normal.y > 0.99, "{down:?}");
    }
}

#[cfg(test)]
mod headless {
    //! The colliders in avian's world, through the controller the player
    //! uses ([`crate::physics::AvianWorld`]).

    use std::time::Duration;

    use avian3d::character_controller::move_and_slide::MoveAndSlide;
    use avian3d::prelude::{Collider as AvianCollider, PhysicsPlugins, SpatialQuery};
    use bevy::ecs::system::RunSystemOnce;
    use bevy::prelude::*;
    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use crate::collide::{Body, CollisionWorld};
    use crate::movement::{MoveInput, MoveState, basis};
    use crate::physics::{AvianWorld, static_collider};
    use crate::tuning::MoveTuning;

    const DT: f32 = 1.0 / 120.0;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin, PhysicsPlugins::default()))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(1.0 / 60.0)));
        app.finish();
        app.cleanup();
        app
    }

    fn spawn_scene(app: &mut App, scene: &BattleScene) -> usize {
        let mut n = 0;
        for (c, shape, rot, pos) in shooter_colliders(scene) {
            let b = blocks_of(c);
            app.world_mut().spawn((
                Transform::from_translation(pos).with_rotation(rot),
                static_collider(AvianCollider::from(shape), b.bodies, b.bolts),
            ));
            n += 1;
        }
        for _ in 0..3 {
            app.update();
        }
        n
    }

    /// Steps a controller from `feet` for `seconds` with `input`.
    fn walk(world: &impl CollisionWorld, feet: Vec3, input: MoveInput, seconds: f32) -> MoveState {
        let t = MoveTuning::default();
        let mut s = MoveState::new(feet, &t);
        for _ in 0..(seconds / DT) as usize {
            s.step(&input, &t, world, DT);
        }
        s
    }

    fn collider(shape: Shape, pose: battle_scene::Pose) -> Collider {
        Collider {
            aabb: battle_scene::geom::shape_aabb(&shape, &pose),
            shape,
            pose,
            mask: battle_scene::Mask::ALL,
            blocks: battle_scene::Blocks::ALL,
            owner: battle_scene::Owner::Arena,
            name: "t".into(),
        }
    }

    #[test]
    fn a_single_skin_wall_stops_bodies_from_both_sides() {
        // One open quad, the kind of shell building meshes are made of:
        // a 6 x 3 m wall in the plane x = 0.
        let mut scene = BattleScene::default();
        let quad = Shape::TriMesh {
            vertices: vec![[0.0, 0.0, -3.0], [0.0, 0.0, 3.0], [0.0, 3.0, 3.0], [0.0, 3.0, -3.0]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let floor = Shape::Cuboid { half_extents: [20.0, 0.5, 20.0] };
        scene.colliders = vec![
            collider(quad, battle_scene::Pose::IDENTITY),
            collider(floor, battle_scene::Pose::at([0.0, -0.5, 0.0])),
        ];
        let mut app = app();
        spawn_scene(&mut app, &scene);
        let t = MoveTuning::default();
        let r = t.radius;
        let result = app.world_mut().run_system_once(move |spatial: SpatialQuery, mover: MoveAndSlide| {
            let world = AvianWorld { query: &spatial, mover: &mover };
            let body = Body { radius: r, height: t.stand_height };
            // Sweeps meet the wall from the front and from the back.
            let front = world.sweep(body, Vec3::new(3.0, 0.05, 0.0), Vec3::NEG_X, 10.0).map(|h| h.distance);
            let back = world.sweep(body, Vec3::new(-3.0, 0.05, 0.0), Vec3::X, 10.0).map(|h| h.distance);
            // Walking into it from either side stops at the face.
            let run = |x: f32, yaw: f32| {
                let input = MoveInput { wish: Vec2::Y, yaw, ..Default::default() };
                walk(&world, Vec3::new(x, 0.02, 0.0), input, 1.5).feet
            };
            let from_front = run(3.0, std::f32::consts::FRAC_PI_2);
            let from_back = run(-3.0, -std::f32::consts::FRAC_PI_2);
            // A capsule a little into the wall from behind is pushed back
            // out behind, not through.
            let stand = MoveInput::default();
            let pushed = walk(&world, Vec3::new(-(r - 0.1), 0.02, 0.0), stand, 0.1).feet;
            (front, back, from_front, from_back, pushed)
        });
        let (front, back, from_front, from_back, pushed) = result.expect("system ran");
        let (front, back) = (front.expect("front face"), back.expect("back face"));
        assert!((front - (3.0 - r)).abs() < 0.02 && (back - (3.0 - r)).abs() < 0.02, "{front} {back}");
        assert!(from_front.x > r - 0.05 && from_front.x < r + 0.1, "{from_front}");
        assert!(from_back.x < -(r - 0.05) && from_back.x > -(r + 0.1), "{from_back}");
        assert!(pushed.x < -(r - 0.02), "pushed out behind: {pushed}");
    }

    /// The real map in avian's world: the player stands at every Empire
    /// spawn and can walk a few metres from it. Skips without the install.
    #[test]
    fn tat2_empire_spawns_stand_and_walk() {
        let Some(root) = swbf_assets::install::find() else {
            eprintln!("skipped: no Battlefront II install");
            return;
        };
        let lvl = swbf_assets::install::lvl_dir(&root);
        let options = battle_scene::LoadOptions { render: false, textures: false };
        let scene = battle_scene::load_battle_with(&lvl, "tat2g_con", &options).expect("tat2g_con loads");
        let team = crate::level::side_team(&scene, crate::level::PLAYER_SIDE).expect("an Empire team");
        let spawns = crate::level::team_spawns(&scene, team);
        assert!(spawns.len() >= 20, "{} spawns", spawns.len());
        let mut app = app();
        let n = spawn_scene(&mut app, &scene);
        assert!(n > 1000, "{n} colliders");
        let report = app.world_mut().run_system_once(move |spatial: SpatialQuery, mover: MoveAndSlide| {
            let world = AvianWorld { query: &spatial, mover: &mover };
            let mut problems = Vec::new();
            for (i, s) in spawns.iter().enumerate() {
                let settled = walk(&world, s.feet, MoveInput::default(), 0.5);
                if !settled.grounded || (settled.feet.y - s.feet.y).abs() > 0.3 {
                    problems.push(format!("spawn {i} at {}: does not stand ({})", s.feet, settled.feet));
                    continue;
                }
                // Walk 1.5 s in the four directions; at least one gets 3 m away.
                let best = (0..4)
                    .map(|k| {
                        let yaw = s.yaw.to_radians() + k as f32 * std::f32::consts::FRAC_PI_2;
                        let input = MoveInput { wish: Vec2::Y, yaw, ..Default::default() };
                        let end = walk(&world, settled.feet, input, 1.5);
                        let (fwd, _) = basis(yaw);
                        let gone = (end.feet - settled.feet) * Vec3::new(1.0, 0.0, 1.0);
                        if end.feet.y < settled.feet.y - 3.0 { -1.0 } else { gone.dot(fwd) }
                    })
                    .fold(f32::MIN, f32::max);
                if best < 3.0 {
                    problems.push(format!("spawn {i} at {}: walks only {best:.2} m", s.feet));
                }
            }
            problems
        });
        let problems = report.expect("system ran");
        assert!(problems.is_empty(), "{problems:#?}");
    }
}
