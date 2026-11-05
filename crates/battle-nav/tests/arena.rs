//! Navigation on the synthetic test arena (no install): grid paths,
//! smoothing, off-mesh links, the barrier cost, cover points, the
//! follower driving the real controller, and avoidance in a corridor.

use battle_nav::soak::steer_input;
use battle_nav::{
    CoverHeight, FollowStatus, Follower, LinkMask, NavConfig, NavMesh, NavPath, Neighbor, PathRequest, Shortest,
    SteerAgent, StepKind, sector_of,
};
use battle_scene::{BattleScene, Blocks, Collider, Mask, NavHub, NavLink, Owner, Pose, Shape};
use battle_sim::SceneWorld;
use battle_sim::movement::MoveState;
use battle_sim::tuning::MoveTuning;
use glam::Vec3;

fn build(scene: &BattleScene) -> (SceneWorld, NavMesh) {
    let world = SceneWorld::build(scene);
    let nav = NavMesh::build(scene, &world, &NavConfig::default());
    (world, nav)
}

fn arena() -> (BattleScene, SceneWorld, NavMesh) {
    let scene = battle_scene::test_arena();
    let (world, nav) = build(&scene);
    (scene, world, nav)
}

fn add_box(scene: &mut BattleScene, name: &str, centre: [f32; 3], half: [f32; 3]) {
    let shape = Shape::Cuboid { half_extents: half };
    let pose = Pose::at(centre);
    let aabb = battle_scene::geom::shape_aabb(&shape, &pose);
    scene.colliders.push(Collider {
        shape,
        pose,
        mask: Mask::ALL,
        blocks: Blocks::ALL,
        owner: Owner::Arena,
        name: name.into(),
        aabb,
    });
}

/// True when `p` is inside the block (x -12..-8, z -4..4) grown by the soldier radius.
fn in_block(p: Vec3) -> bool {
    (-12.35..=-7.65).contains(&p.x) && (-4.35..=4.35).contains(&p.z)
}

#[test]
fn grid_paths_go_round_the_block_and_are_smoothed() {
    let (_, _, nav) = arena();
    let r = nav.report();
    assert!(r.walkable_cells > 10_000, "{r:?}");
    assert_eq!(r.hubs_snapped, 6, "{:?}", r.hubs_failed);
    assert!(r.links_disabled.is_empty(), "{:?}", r.links_disabled);
    let (from, to) = (Vec3::new(-15.0, 0.0, 0.5), Vec3::new(-5.0, 0.0, -0.5));
    let path = nav.find_path(&PathRequest::new(from, to), &Shortest).expect("a path");
    assert_eq!(path.points.first().unwrap().pos, from);
    assert_eq!(path.points.last().unwrap().pos, to);
    assert!(path.length > 12.0, "around the 8 m block: {path:?}");
    for w in path.points.windows(2) {
        assert!(nav.walkable_line(w[0].pos, w[1].pos), "{w:?}");
        for k in 0..=20 {
            let p = w[0].pos.lerp(w[1].pos, k as f32 / 20.0);
            assert!(!in_block(p), "{p} in the block: {path:?}");
        }
    }
    // String pulling: two corners around the block, not a staircase of cells.
    assert!(path.points.len() <= 5, "{path:?}");
    // In the open the path is the straight line.
    let (a, b) = (Vec3::new(-25.0, 0.0, 10.0), Vec3::new(-2.0, 0.0, 14.0));
    let open = nav.find_path(&PathRequest::new(a, b), &Shortest).unwrap();
    assert_eq!(open.points.len(), 2, "{open:?}");
    assert!((open.length - a.distance(b)).abs() < 1e-3);
    // Up the ramp onto the platform (top at y = 2), a long trip through the corridor.
    let top = Vec3::new(12.0, 2.0, -12.0);
    let up = nav.find_path(&PathRequest::new(Vec3::new(-20.0, 0.0, 25.0), top), &Shortest).unwrap();
    assert!((up.points.last().unwrap().pos.y - 2.0).abs() < 0.05, "{up:?}");
    // (The ramp's side is a 1.4 m ledge: a mantle onto it is a fair shortcut.)
    assert!(up.points.iter().all(|p| p.kind != StepKind::Jump), "{up:?}");
    // Walls and the platform edge break straight lines.
    assert!(!nav.walkable_line(Vec3::new(0.0, 0.0, 18.0), Vec3::new(0.0, 0.0, 22.0)), "through the wall");
    assert!(!nav.walkable_line(top, Vec3::new(12.0, 0.0, -7.0) + Vec3::X * 4.0), "off the platform side");
    assert!(nav.walkable_line(Vec3::new(0.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0)));
}

#[test]
fn one_way_links_are_a_bias_and_off_mesh_steps_carry_their_kind() {
    let mut scene = battle_scene::test_arena();
    // Link c (centre -> ramp foot) is one-way.
    scene.nav.links[2].one_way = true;
    // Two 1.2 m platforms 3 m apart: mantle up, drop down, and a jump link between hubs on them.
    add_box(&mut scene, "left", [-28.0, 0.6, 10.0], [2.0, 0.6, 2.0]);
    add_box(&mut scene, "right", [-21.0, 0.6, 10.0], [2.0, 0.6, 2.0]);
    let hub = |name: &str, x: f32| NavHub { name: name.into(), position: [x, 0.0, 10.0], floor: 1.2, radius: 1.5 };
    scene.nav.hubs.push(hub("left", -28.0));
    scene.nav.hubs.push(hub("right", -21.0));
    scene.nav.links.push(NavLink {
        name: "jump".into(),
        from: 6,
        to: 7,
        classes: 1,
        one_way: false,
        jump: true,
        jet_jump: false,
    });
    let (_, nav) = build(&scene);
    let r = nav.report();
    assert_eq!(r.hubs_snapped, 8, "{:?}", r.hubs_failed);
    assert_eq!(r.jumps, 2, "{r:?}");
    assert!(r.drops > 0 && r.mantles > 0, "{r:?}");
    // The one-way flag: both directions exist, the reverse costs more.
    let cost = |a: u32, b: u32| nav.node_edges(a).find(|&(t, _)| t == b).map(|(_, c)| c).unwrap();
    assert!((cost(3, 1) / cost(1, 3) - 1.5).abs() < 1e-3, "{} {}", cost(1, 3), cost(3, 1));

    let (a, b) = (Vec3::new(-28.0, 1.2, 10.0), Vec3::new(-21.0, 1.2, 10.0));
    let mut req = PathRequest::new(a, b);
    // Jumps only: the jump link is the one way across.
    req.links = LinkMask { jumps: true, drops: false, mantles: false };
    let jump = nav.find_path(&req, &Shortest).unwrap();
    let k = jump.points.iter().position(|p| p.kind == StepKind::Jump).unwrap_or_else(|| panic!("{jump:?}"));
    assert!((jump.points[k - 1].pos.y - 1.2).abs() < 0.05 && (jump.points[k].pos.y - 1.2).abs() < 0.05);
    req.links = LinkMask { jumps: false, ..LinkMask::default() };
    let around = nav.find_path(&req, &Shortest).unwrap();
    let kinds: Vec<StepKind> = around.points.iter().map(|p| p.kind).collect();
    assert!(!kinds.contains(&StepKind::Jump), "{around:?}");
    let drop = kinds.iter().position(|&k| k == StepKind::Drop).expect("a drop");
    let mantle = kinds.iter().position(|&k| k == StepKind::Mantle).expect("a mantle");
    assert!(drop < mantle, "{kinds:?}");
    // Smoothing never cuts across an off-mesh step: the take-off point stays on the upper floor.
    assert!((around.points[drop - 1].pos.y - 1.2).abs() < 0.05, "{around:?}");
    assert!(around.points[drop].pos.y < 0.1, "{around:?}");
    req.links = LinkMask { jumps: false, drops: false, mantles: false };
    assert!(nav.find_path(&req, &Shortest).is_err(), "no way off the platform without off-mesh steps");
}

#[test]
fn barriers_cost_more_but_do_not_wall_off() {
    let (scene, _, nav) = arena();
    assert!(nav.report().barrier_cells > 0);
    let barrier = &scene.barriers[0];
    // Across the platform_back barrier (x 8.5..15.5, z -16.6..-15.4): the path goes round it.
    let (a, b) = (Vec3::new(7.0, 0.0, -16.0), Vec3::new(17.0, 0.0, -16.0));
    let path = nav.find_path(&PathRequest::new(a, b), &Shortest).unwrap();
    // (Corners may clip cells whose centres lie outside: test half a cell in.)
    let deep = |p: Vec3| {
        [(-0.36, -0.36), (0.36, -0.36), (-0.36, 0.36), (0.36, 0.36)]
            .iter()
            .all(|(dx, dz)| barrier.contains_xz(p.x + dx, p.z + dz))
    };
    for w in path.points.windows(2) {
        for k in 1..20 {
            let p = w[0].pos.lerp(w[1].pos, k as f32 / 20.0);
            assert!(!deep(p), "{p} inside the barrier: {path:?}");
        }
    }
    assert!(path.length > a.distance(b) + 0.2, "a detour: {path:?}");
    // A goal inside the barrier is still reachable.
    let inside = Vec3::new(12.0, 0.0, -16.0);
    assert!(nav.find_path(&PathRequest::new(a, inside), &Shortest).is_ok());
}

#[test]
fn cover_points_line_the_block_the_wall_and_the_crate() {
    let (scene, _, nav) = arena();
    let covers = nav.covers();
    let r = nav.report();
    assert_eq!(r.cover_points, covers.len());
    assert_eq!(r.cover_hints, 2);
    assert_eq!(r.cover_hints_confirmed, 2, "both hints stand by the block");
    // The block's east face (x = -8): High, facing +X, with a side peek near the corners.
    let east: Vec<_> = covers.iter().filter(|c| (c.pos.x + 7.5).abs() < 0.4 && c.pos.z.abs() < 3.6).collect();
    assert!(east.len() >= 3, "{east:?}");
    for c in &east {
        assert_eq!(c.height, CoverHeight::High, "{c:?}");
        assert!(c.normal.dot(Vec3::X) > 0.9, "{c:?}");
        // Protected toward the wall (sector 12, -X), open the other way (sector 4).
        assert!(c.protect[1][sector_of(Vec3::NEG_X)] > 0 && c.protect[1][sector_of(Vec3::NEG_X)] <= 8, "{c:?}");
        assert_eq!(c.protect[1][sector_of(Vec3::X)], 0, "{c:?}");
    }
    assert!(east.iter().any(|c| c.peek[0].is_some() || c.peek[1].is_some()), "{east:?}");
    // The hints keep their index.
    let hinted: Vec<u16> = covers.iter().filter_map(|c| c.hint).collect();
    assert_eq!(hinted.len(), 2, "{hinted:?}");
    assert!(hinted.iter().all(|&h| scene.hints[h as usize].name.starts_with("cover_block")));
    // Both faces of the wall at z = 20 (3 m high).
    let south = covers.iter().filter(|c| (c.pos.z - 19.5).abs() < 0.4 && c.normal.z < -0.9).count();
    let north = covers.iter().filter(|c| (c.pos.z - 20.5).abs() < 0.4 && c.normal.z > 0.9).count();
    assert!(south >= 10 && north >= 10, "{south} {north}");
    // The crate (1 m high) gives Low cover that peeks over.
    let low: Vec<_> = covers.iter().filter(|c| c.pos.distance(Vec3::new(5.0, 0.0, 5.0)) < 1.5).collect();
    assert!(!low.is_empty() && low.iter().all(|c| c.height == CoverHeight::Low && c.peek[2].is_some()), "{low:?}");
    // Points never sit closer than the merge distance.
    for (i, a) in covers.iter().enumerate() {
        for b in &covers[i + 1..] {
            assert!(a.pos.distance(b.pos) >= 1.19, "{a:?} {b:?}");
        }
    }
    let mut near = Vec::new();
    nav.covers_near(Vec3::new(-7.5, 0.0, 0.0), 3.0, &mut near);
    assert!(!near.is_empty());
    let d: Vec<f32> = near.iter().map(|&id| nav.cover(id).pos.distance(Vec3::new(-7.5, 0.0, 0.0))).collect();
    assert!(d.windows(2).all(|w| w[0] <= w[1]), "nearest first: {d:?}");
}

/// Agents driven by followers and the real controller. Returns each
/// agent's arrival time and the longest time any pair stayed overlapped.
fn run(world: &SceneWorld, nav: &NavMesh, trips: &[(Vec3, Vec3)], seconds: f32) -> (Vec<Option<f32>>, f32, usize) {
    let t = MoveTuning::default();
    let dt = 1.0 / 120.0;
    let mut movers: Vec<MoveState> = trips.iter().map(|(a, _)| MoveState::new(*a + Vec3::Y * 0.02, &t)).collect();
    let mut followers: Vec<Follower> = trips
        .iter()
        .map(|(a, b)| Follower::new(nav.find_path(&PathRequest::new(*a, *b), &Shortest).expect("a path"), 0.6))
        .collect();
    let mut yaw = vec![0.0f32; trips.len()];
    let mut jump = vec![false; trips.len()];
    let mut arrived = vec![None; trips.len()];
    let mut overlap = vec![0.0f32; trips.len() * trips.len()];
    let mut worst = 0.0f32;
    let mut late_stuck = 0;
    let steps = (seconds / dt) as usize;
    for k in 0..steps {
        let snap: Vec<Neighbor> = movers
            .iter()
            .enumerate()
            .map(|(i, m)| Neighbor { pos: m.feet, vel: m.velocity, radius: t.radius, id: i as u16, moving: true })
            .collect();
        for i in 0..trips.len() {
            if arrived[i].is_some() {
                continue;
            }
            let me = SteerAgent {
                feet: movers[i].feet,
                velocity: movers[i].velocity,
                radius: t.radius,
                grounded: movers[i].grounded,
                id: i as u16,
                speed_scale: 1.0,
            };
            let near: Vec<Neighbor> =
                snap.iter().filter(|n| n.id as usize != i && arrived[n.id as usize].is_none()).copied().collect();
            let s = followers[i].steer(&me, nav, &near, dt);
            if matches!(s.status, FollowStatus::Stuck(3..) | FollowStatus::Failed | FollowStatus::NeedRepath) {
                late_stuck += 1;
            }
            if s.status == FollowStatus::Arrived {
                arrived[i] = Some(k as f32 * dt);
                continue;
            }
            let input = steer_input(&s, yaw[i], jump[i]);
            yaw[i] = input.yaw;
            jump[i] = s.jump;
            movers[i].step(&input, &t, world, dt);
        }
        for i in 0..trips.len() {
            for j in i + 1..trips.len() {
                let (p, q) = (movers[i].feet, movers[j].feet);
                let both = arrived[i].is_none() && arrived[j].is_none();
                let o = &mut overlap[i * trips.len() + j];
                if both && (p.x - q.x).hypot(p.z - q.z) < 2.0 * t.radius {
                    *o += dt;
                    worst = worst.max(*o);
                    if std::env::var_os("NAV_TRACE").is_some() && (*o * 120.0).round() as i32 % 12 == 0 {
                        eprintln!(
                            "t {:.2} pair {i} {j} for {:.2}: {p} {q} v {} {}",
                            k as f32 * dt,
                            *o,
                            movers[i].velocity,
                            movers[j].velocity
                        );
                    }
                } else {
                    *o = 0.0;
                }
            }
        }
        if arrived.iter().all(Option::is_some) {
            break;
        }
    }
    (arrived, worst, late_stuck)
}

#[test]
fn the_follower_arrives_with_the_real_controller() {
    let (_, world, nav) = arena();
    let trips = [
        // cp1 spawn to cp2 round the block and the crate.
        (Vec3::new(-23.0, 0.0, -23.0), Vec3::new(20.0, 0.0, 8.0)),
        // Up the ramp onto the platform.
        (Vec3::new(-5.0, 0.0, 10.0), Vec3::new(12.0, 2.0, -12.5)),
        // Off the platform's side: a drop.
        (Vec3::new(12.0, 2.0, -12.0), Vec3::new(5.0, 0.0, -12.0)),
        // Behind the wall.
        (Vec3::new(0.0, 0.0, 15.0), Vec3::new(0.0, 0.0, 25.0)),
    ];
    for (a, b) in trips {
        let path = nav.find_path(&PathRequest::new(a, b), &Shortest).unwrap();
        let (arrived, _, stuck) = run(&world, &nav, &[(a, b)], 30.0);
        let t = arrived[0].unwrap_or_else(|| panic!("{a} -> {b} did not arrive: {path:?}"));
        assert_eq!(stuck, 0, "{a} -> {b}");
        // About run speed.
        assert!(t < path.length / 7.0 * 1.6 + 1.0, "{a} -> {b}: {t} s for {} m", path.length);
    }
    let drop = nav.find_path(&PathRequest::new(trips[2].0, trips[2].1), &Shortest).unwrap();
    assert!(drop.points.iter().any(|p| p.kind == StepKind::Drop), "{drop:?}");
}

#[test]
fn ten_agents_cross_in_a_corridor() {
    let mut scene = battle_scene::test_arena();
    // A 3 m wide corridor along x from -30 to 4 at z -27.5 .. -24.5.
    add_box(&mut scene, "corridor_s", [-13.0, 1.5, -27.75], [17.0, 1.5, 0.25]);
    add_box(&mut scene, "corridor_n", [-13.0, 1.5, -24.25], [17.0, 1.5, 0.25]);
    let (world, nav) = build(&scene);
    let z = -26.0;
    let mut trips = Vec::new();
    for k in 0..5 {
        let dz = if k % 2 == 0 { -0.4 } else { 0.4 };
        trips.push((Vec3::new(-29.0 + 1.5 * k as f32, 0.0, z + dz), Vec3::new(2.5, 0.0, z)));
        trips.push((Vec3::new(3.0 - 1.5 * k as f32, 0.0, z - dz), Vec3::new(-28.5, 0.0, z)));
    }
    // Free time: each trip alone.
    let free: Vec<f32> = trips.iter().map(|&t| run(&world, &nav, &[t], 30.0).0[0].expect("alone it arrives")).collect();
    let (arrived, worst, stuck) = run(&world, &nav, &trips, 60.0);
    for (i, a) in arrived.iter().enumerate() {
        let t = a.unwrap_or_else(|| panic!("agent {i} did not arrive"));
        assert!(t <= 2.0 * free[i], "agent {i}: {t} s, alone {} s", free[i]);
    }
    assert!(worst < 0.5, "a pair overlapped for {worst} s");
    eprintln!("corridor: free {free:?}, together {arrived:?}, worst overlap {worst:.2} s, late stuck {stuck}");
}

#[test]
fn random_points_stay_in_their_ring_and_are_reachable() {
    let (_, _, nav) = arena();
    let mut rng = battle_sim::rng::SimRng::new(3);
    let centre = Vec3::new(0.0, 0.0, 0.0);
    for _ in 0..100 {
        let p = nav.random_point_near(centre, 5.0, 12.0, &mut rng).expect("a point");
        let d = (p.x - centre.x).hypot(p.z - centre.z);
        assert!((5.0..=12.0).contains(&d), "{p}");
        assert!(nav.reachable(centre, p));
    }
    // Next hops follow the corridor.
    let n = nav.node_count() as u32;
    for a in 0..n {
        for b in 0..n {
            if a == b {
                continue;
            }
            let route = nav.node_route(a, b, &|_, _| 0.0).expect("a route");
            let cost: f32 = route.windows(2).map(|w| nav.node_edges(w[0]).find(|e| e.0 == w[1]).unwrap().1).sum();
            assert!((nav.node_distance(a, b) - cost).abs() < 1e-2, "{a} -> {b}: {route:?}");
            // The first hop starts a cheapest route.
            let hop = nav.next_node(a, b).expect("a hop");
            let first = nav.node_edges(a).find(|e| e.0 == hop).expect("an edge").1;
            let rest = if hop == b { 0.0 } else { nav.node_distance(hop, b) };
            assert!((first + rest - cost).abs() < 1e-2, "{a} -> {b} via {hop}");
        }
    }
    let path: NavPath = nav.find_path(&PathRequest::new(centre, Vec3::new(20.0, 0.0, 8.0)), &Shortest).unwrap();
    assert!(path.length > 0.0);
}
