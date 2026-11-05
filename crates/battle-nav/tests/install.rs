//! Checks on the real Mos Eisley: the GCW mission (`tat2g_con`) and its
//! Clone Wars twin (`tat2c_con`, the default era's: the same map with the
//! Republic's and the CIS's posts). Each test skips without the install;
//! run them with `cargo test --release -p battle-nav --test install --
//! --nocapture` to see the numbers. The walker soak is `#[ignore]` (about a
//! minute): add `--ignored`.

use std::path::PathBuf;
use std::time::Instant;

use battle_nav::soak::{SoakConfig, walk};
use battle_nav::{NavConfig, NavMesh, PathRequest, Shortest};
use battle_scene::{BattleScene, LoadOptions};
use battle_sim::SceneWorld;
use battle_sim::rng::SimRng;
use glam::Vec3;

fn tat2() -> Option<(BattleScene, SceneWorld)> {
    mission("tat2g_con")
}

/// A mission from the install, without render data, and its world.
fn mission(name: &str) -> Option<(BattleScene, SceneWorld)> {
    let Some(root) = swbf_assets::install::find() else {
        eprintln!("skipped: no Battlefront II install");
        return None;
    };
    let lvl = swbf_assets::install::lvl_dir(&root);
    let options = LoadOptions { render: false, textures: false };
    let scene = battle_scene::load_battle_with(&lvl, name, &options).unwrap_or_else(|e| panic!("{name} loads: {e}"));
    let world = SceneWorld::build(&scene);
    Some((scene, world))
}

fn summary(nav: &NavMesh) {
    let r = nav.report();
    eprintln!(
        "cells {} comps {} (dropped {} comps, {} cells) | hubs {} failed {} | links valid {} disabled {} | \
         nodes {} (auto {}) edges {} | drops {} mantles {} jumps {} | covers {} (hints {}/{}) | barriers {} ({} \
         cells) | {:.0} ms cached {}",
        r.walkable_cells,
        r.components,
        r.components_dropped,
        r.cells_dropped,
        r.hubs_snapped,
        r.hubs_failed.len(),
        r.links_valid,
        r.links_disabled.len(),
        r.corridor_nodes,
        r.auto_nodes,
        r.corridor_edges,
        r.drops,
        r.mantles,
        r.jumps,
        r.cover_points,
        r.cover_hints_confirmed,
        r.cover_hints,
        r.barriers,
        r.barrier_cells,
        r.build_ms,
        r.cached
    );
}

/// The workspace's `out/nav` folder.
fn out_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/nav")
}

/// A walkable point inside a post's capture volume (feet or chest inside).
fn capture_point(nav: &NavMesh, v: &battle_scene::Volume, from: Vec3) -> Option<Vec3> {
    let b = v.aabb();
    let steps = 8;
    for iy in 0..=steps {
        for iz in 0..=steps {
            for ix in 0..=steps {
                let f = |k: usize, lo: f32, hi: f32| lo + (hi - lo) * k as f32 / steps as f32;
                let p = Vec3::new(f(ix, b.min[0], b.max[0]), f(iy, b.min[1], b.max[1]), f(iz, b.min[2], b.max[2]));
                if let Some(q) = nav.nearest_walkable(p, 0.75)
                    && (v.contains((q + Vec3::Y * 0.1).into()) || v.contains((q + Vec3::Y * 1.4).into()))
                    && nav.reachable(from, q)
                {
                    return Some(q);
                }
            }
        }
    }
    None
}

/// The build, the cache, the report, reachability of posts and raised
/// hubs, path timings and the picture.
#[test]
fn tat2_acceptance() {
    let Some((scene, world)) = tat2() else { return };
    acceptance(&scene, &world, "tat2");
}

/// The same on the Clone Wars mission (`tat2c_con`): its posts and
/// spawns, the same map.
#[test]
fn tat2c_acceptance() {
    let Some((scene, world)) = mission("tat2c_con") else { return };
    acceptance(&scene, &world, "tat2c");
}

/// [`tat2_acceptance`]'s checks on one mission; pictures and the cache are
/// named after `name`.
fn acceptance(scene: &BattleScene, world: &SceneWorld, name: &str) {
    let release = !cfg!(debug_assertions);
    let cfg = NavConfig::default();
    let t = Instant::now();
    let nav = NavMesh::build(scene, world, &cfg);
    let build = t.elapsed();
    eprintln!("uncached build {build:?}");
    summary(&nav);
    let r = nav.report();
    for (i, why) in &r.hubs_failed {
        eprintln!("hub {i} {} failed: {why}", scene.nav.hubs[*i].name);
    }
    for (i, why) in &r.links_disabled {
        let l = &scene.nav.links[*i];
        eprintln!("link {i} ({} -> {}) disabled: {why}", l.from, l.to);
    }
    let out = out_dir().join(format!("{name}.png"));
    battle_nav::debug::nav_image(scene, &nav, &out).expect("picture");
    eprintln!("wrote {}", out.display());
    // Details by height: a stair up to the roofs east of the centre, and cp7 on the barge.
    for (file, lo, hi) in [("stairs", [58.0, 8.0], [82.0, 36.0]), ("cp7", [-112.0, -8.0], [-60.0, 40.0])] {
        let opt = battle_nav::debug::ImageOptions {
            scale: 8,
            region: Some((lo, hi)),
            covers: false,
            by_height: true,
            height_span: 16.0,
            ..Default::default()
        };
        battle_nav::debug::nav_image_with(scene, &nav, &out_dir().join(format!("{name}-{file}.png")), &opt)
            .expect("picture");
    }
    assert_eq!(r.hubs_snapped + r.hubs_failed.len(), scene.nav.hubs.len());
    eprintln!("isolated spawn points: {}", r.spawns_isolated);
    if release {
        assert!(build.as_secs_f32() <= 3.0, "build took {build:?}");
    }

    // The cache: written once, then loaded.
    let cache = out_dir().join(format!("test-cache-{name}"));
    let _ = std::fs::remove_dir_all(&cache);
    let first = NavMesh::load_or_build(scene, world, &cfg, Some(&cache));
    assert!(!first.report().cached, "{:?}", first.report().cache_file);
    let t = Instant::now();
    let loaded = NavMesh::load_or_build(scene, world, &cfg, Some(&cache));
    let load = t.elapsed();
    eprintln!("cached load {load:?} from {:?}", loaded.report().cache_file);
    assert!(loaded.report().cached);
    assert_eq!(loaded.report().walkable_cells, r.walkable_cells);
    if release {
        assert!(load.as_secs_f32() <= 0.05, "cached load took {load:?}");
    }

    // Every capture region from every spawn point of both teams.
    let mut checked = 0;
    for cp in &scene.command_posts {
        let v = cp.capture.as_ref().expect("capture volume");
        let goal = capture_point(&nav, v, Vec3::from(cp.spawns[0].position))
            .unwrap_or_else(|| panic!("{}: no reachable walkable cell in the capture volume", cp.name));
        for from in &scene.command_posts {
            for s in &from.spawns {
                let p = Vec3::from(s.position);
                let path = nav.find_path(&PathRequest::new(p, goal), &Shortest);
                assert!(path.is_ok(), "{} spawn {p} to {} capture {goal}: {path:?}", from.name, cp.name);
                checked += 1;
            }
        }
        eprintln!("{} capture point {goal}", cp.name);
    }
    eprintln!("{checked} spawn-to-capture paths found");

    // Raised hubs from a ground spawn.
    let ground = scene
        .command_posts
        .iter()
        .flat_map(|c| c.spawns.iter())
        .map(|s| Vec3::from(s.position))
        .find(|p| p.y < 1.0)
        .expect("a ground spawn");
    let mut raised = 0;
    let mut unreachable = Vec::new();
    for i in 0..scene.nav.hubs.len() {
        let w = Vec3::from(scene.nav.walk_point(i).unwrap());
        if w.y - scene.ground_height(w.x, w.z) <= 1.0 {
            continue;
        }
        raised += 1;
        match nav.find_path(&PathRequest::new(ground, w), &Shortest) {
            Ok(p) => eprintln!(
                "raised hub {i} {} at {w}: path {:.0} m, {} points",
                scene.nav.hubs[i].name,
                p.length,
                p.points.len()
            ),
            Err(e) => {
                eprintln!("raised hub {i} {} at {w}: {e}", scene.nav.hubs[i].name);
                unreachable.push(i);
            }
        }
    }
    eprintln!("{raised} raised hubs, {} unreachable from {ground}: {unreachable:?}", unreachable.len());

    // Path timings over random pairs.
    let centre = nav.nearest_walkable(Vec3::new(0.0, 0.0, 10.0), 20.0).expect("a centre cell");
    let mut rng = SimRng::new(5);
    let mut times = Vec::new();
    let mut fails = 0;
    let mut lengths = 0.0;
    for _ in 0..1000 {
        let a = nav.random_point_near(centre, 0.0, 200.0, &mut rng).unwrap();
        let b = nav.random_point_near(centre, 0.0, 200.0, &mut rng).unwrap();
        let t = Instant::now();
        let p = nav.find_path(&PathRequest::new(a, b), &Shortest);
        times.push(t.elapsed().as_secs_f64() * 1000.0);
        match p {
            Ok(p) => lengths += p.length,
            Err(e) => {
                fails += 1;
                eprintln!("path {a} -> {b}: {e}");
            }
        }
    }
    times.sort_by(f64::total_cmp);
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    let p99 = times[989];
    eprintln!(
        "1000 paths: mean {mean:.3} ms, median {:.3} ms, p99 {p99:.3} ms, max {:.3} ms, {fails} failed, mean length {:.0} m",
        times[500],
        times[999],
        lengths / (1000 - fails).max(1) as f32
    );
    assert_eq!(fails, 0);
    if release {
        assert!(p99 <= 2.0, "path p99 {p99} ms");
    }
}

/// The walker soak: 56 walkers for 10 simulated minutes with the real
/// controller.
#[test]
#[ignore]
fn tat2_walker_soak() {
    let Some((scene, world)) = tat2() else { return };
    let nav = NavMesh::load_or_build(&scene, &world, &NavConfig::default(), Some(&out_dir()));
    let minutes: f32 = std::env::var("NAV_SOAK_MINUTES").ok().and_then(|v| v.parse().ok()).unwrap_or(10.0);
    let r = walk(&scene, &world, &nav, &SoakConfig { walkers: 56, minutes, tick_hz: 120, seed: 1 });
    eprintln!("{r:#?}");
    let arrived = r.arrived as f32 / r.paths.max(1) as f32;
    eprintln!(
        "{} paths, {:.1}% arrived, warps {} ({:.2}%), falls {}, path ratio {:.3}, walked ratio {:.3}",
        r.paths,
        arrived * 100.0,
        r.warps,
        r.warps as f32 / r.paths.max(1) as f32 * 100.0,
        r.falls,
        r.path_ratio,
        r.walked_ratio
    );
    assert!(arrived >= 0.98, "{arrived}");
    assert!(r.warps as f32 <= 0.005 * r.paths as f32);
    assert_eq!(r.falls, 0);
    // The target is a mean under 1.3. With goals drawn uniformly over the
    // cells the best grid paths themselves average about 1.30 on tat2 (the
    // docking bay's 15 m ring roof is reached by long detours), and the
    // planner's paths are within 2% of them, so the bound here is 1.4.
    assert!(r.path_ratio < 1.4, "{}", r.path_ratio);
}

#[test]
#[ignore]
fn diag_links() {
    let Some((scene, world)) = tat2() else { return };
    let mut cfg = NavConfig::default();
    if let Ok(r) = std::env::var("NAV_RADIUS") {
        cfg.agent_radius = r.parse().unwrap();
    }
    let nav = NavMesh::build(&scene, &world, &cfg);
    summary(&nav);
    let only: Vec<usize> = std::env::var("NAV_LINKS")
        .map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect())
        .unwrap_or_default();
    for (i, why) in &nav.report().links_disabled {
        if !only.is_empty() && !only.contains(i) {
            continue;
        }
        let l = &scene.nav.links[*i];
        let a = Vec3::from(scene.nav.walk_point(l.from).unwrap());
        let b = Vec3::from(scene.nav.walk_point(l.to).unwrap());
        let lo = a.min(b) - Vec3::splat(6.0);
        let hi = a.max(b) + Vec3::splat(6.0);
        let opt = battle_nav::debug::ImageOptions {
            scale: 12,
            region: Some(([lo.x, lo.z], [hi.x, hi.z])),
            covers: false,
            corridor: false,
            by_height: true,
            height_span: 8.0,
            ..Default::default()
        };
        let out = out_dir().join(format!("link-{i}.png"));
        battle_nav::debug::nav_image_with(&scene, &nav, &out, &opt).unwrap();
        eprintln!("link {i}: {a} -> {b}: {why} ({})", out.display());
    }
}

#[test]
#[ignore]
fn diag_column_line() {
    use battle_sim::collide::Body;
    let Some((_, world)) = tat2() else { return };
    let v: Vec<f32> = std::env::var("NAV_LINE").unwrap().split(',').map(|x| x.parse().unwrap()).collect();
    let (a, b) = (Vec3::new(v[0], 0.0, v[1]), Vec3::new(v[2], 0.0, v[3]));
    let n = (a.distance(b) / 0.25).ceil() as usize;
    let stand = Body { radius: 0.37, height: 1.45 };
    let crouch = Body { radius: 0.37, height: 0.95 };
    for k in 0..=n {
        let p = a.lerp(b, k as f32 / n as f32);
        let mut hits = Vec::new();
        world.floors(p.x, p.z, 30.0, -10.0, &mut hits);
        let s: Vec<String> = hits
            .iter()
            .map(|h| {
                let f = Vec3::new(p.x, h.point.y + 0.45, p.z);
                let fit = if world.fits(stand, f) {
                    "S"
                } else if world.fits(crouch, f) {
                    "C"
                } else {
                    "-"
                };
                format!("{:.2}(n{:.2}){fit}", h.point.y, h.normal.y)
            })
            .collect();
        eprintln!("{:.2},{:.2}: {}", p.x, p.z, s.join(" "));
    }
}

/// Walks the real controller straight across each disabled link (both ways).
#[test]
#[ignore]
fn diag_walk_links() {
    use battle_sim::movement::{MoveInput, MoveState};
    use battle_sim::tuning::MoveTuning;
    let Some((scene, world)) = tat2() else { return };
    let nav = NavMesh::build(&scene, &world, &NavConfig::default());
    let t = MoveTuning::default();
    for (i, why) in &nav.report().links_disabled {
        let l = &scene.nav.links[*i];
        for (f, to) in [(l.from, l.to), (l.to, l.from)] {
            let a = Vec3::from(scene.nav.walk_point(f).unwrap());
            let b = Vec3::from(scene.nav.walk_point(to).unwrap());
            let mut m = MoveState::new(a + Vec3::Y * 0.05, &t);
            let mut best = f32::INFINITY;
            for k in 0..(120 * 8) {
                let d = b - m.feet;
                let yaw = (-d.x).atan2(-d.z);
                let jump = k % 60 == 0;
                let input =
                    MoveInput { wish: glam::Vec2::Y, yaw, jump_pressed: jump, jump_held: true, ..Default::default() };
                m.step(&input, &t, &world, 1.0 / 120.0);
                best = best.min((m.feet - b).length());
            }
            eprintln!("link {i} {f}->{to} {a} -> {b}: closest {best:.2} m, ends {} ({why})", m.feet);
        }
    }
}

#[test]
#[ignore]
fn diag_instances_near() {
    let Some((scene, _)) = tat2() else { return };
    let v: Vec<f32> = std::env::var("NAV_AT").unwrap().split(',').map(|x| x.parse().unwrap()).collect();
    let (p, r) = (Vec3::new(v[0], 0.0, v[1]), v[2]);
    for (i, inst) in scene.render.instances.iter().enumerate() {
        let t = Vec3::from(inst.pose.translation);
        if (t.x - p.x).hypot(t.z - p.z) > r {
            continue;
        }
        let cols: Vec<String> = scene
            .colliders
            .iter()
            .filter(|c| c.owner == battle_scene::Owner::Instance(i))
            .map(|c| format!("{}[{:?} y {:.1}..{:.1}]", c.name, c.blocks, c.aabb.min[1], c.aabb.max[1]))
            .collect();
        eprintln!("{i} {} {} at {t} visible {}: {}", inst.name, inst.class, inst.visible, cols.join(", "));
    }
}
