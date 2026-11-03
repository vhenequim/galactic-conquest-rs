//! A battle map's colliders in avian (the S1 app). The conversion to parry
//! shapes lives in [`battle_sim::shapes`] and is re-exported here.

pub use battle_sim::shapes::*;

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
    use battle_scene::{BattleScene, Collider, Shape};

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
