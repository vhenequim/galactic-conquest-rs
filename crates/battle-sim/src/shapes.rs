//! A battle map's colliders as parry shapes, for [`crate::world::SceneWorld`]
//! (the simulation), avian (the S1 app) and [`ShapeWorld`] (tests).
//!
//! Every [`battle_scene::Collider`] becomes one shape at its world pose:
//! triangle meshes (already in world space), boxes, balls, cylinders and
//! the terrain heightfield. Its [`battle_scene::Blocks`] decide the layers:
//! soldier-blocking shapes stop bodies,
//! bullet-blocking shapes stop bolts. So the invisible `com_inv_col_*` walls
//! (soldiers only) stop the player and let bolts through, and vehicle-only
//! shapes are left out.
//!
//! Triangle meshes are double-sided: many building meshes are single-skin
//! open shells, and a capsule must slide along either face.

use battle_scene::{BattleScene, Collider, Heightfield, Shape};
use glam::{Mat3, Quat, Vec3};
use parry3d::math::Pose as ParryPose;
use parry3d::shape::{HeightField, HeightFieldCellStatus, SharedShape};
use parry3d::utils::Array2;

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

/// The terrain as square tiles of at most `tile` cells a side, each its own
/// heightfield with its centre: the same surface as [`heightfield`] (cell
/// diagonals and holes follow the whole field's rows), but a BVH over the
/// tiles hands a query only the few cells near it. Tiles whose cells are
/// all holes are left out.
pub fn heightfield_tiles(h: &Heightfield, tile: usize) -> Vec<(SharedShape, Vec3)> {
    let (cols, rows) = (h.columns, h.rows);
    if cols < 2 || rows < 2 || h.heights.len() < cols * rows || !(h.cell.is_finite() && h.cell > 0.0) {
        return Vec::new();
    }
    let tile = tile.max(1);
    let mut out = Vec::new();
    for r0 in (0..rows - 1).step_by(tile) {
        for c0 in (0..cols - 1).step_by(tile) {
            let (tr, tc) = ((rows - 1 - r0).min(tile), (cols - 1 - c0).min(tile));
            let hole = |r: usize, c: usize| h.holes.get(r * (cols - 1) + c).copied().unwrap_or(false);
            if (0..tr).all(|r| (0..tc).all(|c| hole(r0 + r, c0 + c))) {
                continue;
            }
            let mut heights = Array2::repeat(tr + 1, tc + 1, 0.0f32);
            for r in 0..=tr {
                for c in 0..=tc {
                    let v = h.heights[(r0 + r) * cols + c0 + c];
                    heights[(r, c)] = if v.is_finite() { v } else { 0.0 };
                }
            }
            let size = Vec3::new(tc as f32 * h.cell, 1.0, tr as f32 * h.cell);
            let mut field = HeightField::new(heights, size);
            for r in 0..tr {
                for c in 0..tc {
                    let mut status = if (r0 + r) % 2 == 0 {
                        HeightFieldCellStatus::ZIGZAG_SUBDIVISION
                    } else {
                        HeightFieldCellStatus::empty()
                    };
                    if hole(r0 + r, c0 + c) {
                        status |= HeightFieldCellStatus::CELL_REMOVED;
                    }
                    field.set_cell_status(r, c, status);
                }
            }
            let x0 = h.min[0] + c0 as f32 * h.cell;
            let z0 = h.min[1] + r0 as f32 * h.cell;
            out.push((SharedShape::new(field), Vec3::new(x0 + size.x * 0.5, 0.0, z0 + size.z * 0.5)));
        }
    }
    out
}

/// Terrain tile size of [`tiled_shape_world`], in cells.
pub const TERRAIN_TILE: usize = 4;

/// The scene as a [`ShapeWorld`] with the terrain cut into
/// [`heightfield_tiles`] of `tile` cells (listed where the whole field
/// would be, in tile order): what [`crate::world::SceneWorld::build`] uses.
pub fn tiled_shape_world(scene: &BattleScene, tile: usize) -> ShapeWorld {
    let mut w = ShapeWorld::new();
    for c in scene.colliders.iter().filter(|c| c.blocks.soldier || c.blocks.bullet) {
        if let Shape::HeightField(h) = &c.shape {
            let (rot, pos) = pose_parts(&c.pose);
            for (shape, centre) in heightfield_tiles(h, tile) {
                w.shapes.push(crate::collide::StaticShape {
                    pose: ParryPose::from_parts(pos + rot * centre, rot),
                    shape,
                    blocks: blocks_of(c),
                });
            }
            continue;
        }
        if let Some((shape, rot, pos)) = shape_of(c) {
            w.shapes.push(crate::collide::StaticShape {
                pose: ParryPose::from_parts(pos, rot),
                shape,
                blocks: blocks_of(c),
            });
        }
    }
    w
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
            let ray = parry3d::query::Ray::new(Vec3::from(origin), Vec3::from(dir));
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
            let ray = parry3d::query::Ray::new(Vec3::new(x, 50.0, z), Vec3::NEG_Y);
            let t = s.cast_ray(&pose, &ray, 100.0, true).expect("ground below");
            let want = battle_scene::geom::heightfield_height(&h, x, z);
            assert!((50.0 - t - want).abs() < 1e-3, "({x}, {z}): {} vs {want}", 50.0 - t);
        }
        // The hole: cell (column 2, row 1) covers x 14..16, z -2..0.
        let ray = parry3d::query::Ray::new(Vec3::new(15.0, 50.0, -1.0), Vec3::NEG_Y);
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
                let ray = parry3d::query::Ray::new(Vec3::new(x, 50.0, z), Vec3::NEG_Y);
                let t = s.cast_ray(&pose, &ray, 100.0, true).expect("ground below");
                let want = mesh_height(&h, x, z);
                assert!((50.0 - t - want).abs() < 1e-3, "({x}, {z}): {} vs {want}", 50.0 - t);
            }
        }
    }

    #[test]
    fn terrain_tiles_are_the_same_surface() {
        // A bumpy 13 x 9 lattice with two holes.
        let (cols, rows, cell) = (13usize, 9usize, 2.0f32);
        let heights: Vec<f32> =
            (0..rows).flat_map(|r| (0..cols).map(move |c| ((c * 7 + r * 3) % 5) as f32 * 0.4 - 0.5)).collect();
        let mut holes = vec![false; (cols - 1) * (rows - 1)];
        holes[3 * (cols - 1) + 4] = true;
        holes[6 * (cols - 1) + 10] = true;
        let h = Heightfield { columns: cols, rows, cell, min: [-5.0, 3.0], heights, holes };
        let (whole, centre) = heightfield(&h).unwrap();
        let mut one = ShapeWorld::new();
        one.add(whole, centre, Quat::IDENTITY, Blocks::ALL);
        for tile in [1, 3, 4, 8] {
            let mut tiled = ShapeWorld::new();
            for (s, c) in heightfield_tiles(&h, tile) {
                tiled.add(s, c, Quat::IDENTITY, Blocks::ALL);
            }
            assert_eq!(
                tiled.shapes.len(),
                (12usize.div_ceil(tile)) * (8usize.div_ceil(tile)) - usize::from(tile == 1) * 2
            );
            for ix in 0..48 {
                for iz in 0..32 {
                    let (x, z) = (-5.0 + 0.25 + ix as f32 * 0.5, 3.0 + 0.25 + iz as f32 * 0.5);
                    let (a, b) = (
                        one.ray(Vec3::new(x, 20.0, z), Vec3::NEG_Y, 50.0),
                        tiled.ray(Vec3::new(x, 20.0, z), Vec3::NEG_Y, 50.0),
                    );
                    assert_eq!(a.is_some(), b.is_some(), "tile {tile} at ({x}, {z})");
                    if let (Some(a), Some(b)) = (a, b) {
                        assert!((a.distance - b.distance).abs() < 1e-4, "tile {tile} at ({x}, {z})");
                    }
                }
            }
            // Capsules dropped and swept sideways over the bumps.
            for i in 0..60 {
                let p = Vec3::new(-4.0 + (i % 12) as f32 * 1.9, 2.5, 4.0 + (i / 12) as f32 * 2.7);
                for dir in [Vec3::NEG_Y, Vec3::new(1.0, -0.3, 0.2).normalize(), Vec3::new(-0.4, -0.2, 1.0).normalize()]
                {
                    let (a, b) = (one.sweep(BODY, p, dir, 6.0), tiled.sweep(BODY, p, dir, 6.0));
                    assert_eq!(a.is_some(), b.is_some(), "tile {tile} sweep {i}");
                    if let (Some(a), Some(b)) = (a, b) {
                        assert!((a.distance - b.distance).abs() < 1e-3, "tile {tile} sweep {i}: {a:?} {b:?}");
                    }
                }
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
