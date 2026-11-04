//! Benchmarks on the real Mos Eisley, ignored by default (they need the
//! install and a release build):
//!
//! `cargo test --release -p battle-sim --test bench_tat2 -- --ignored --nocapture --test-threads 1`

use std::sync::Arc;
use std::time::Instant;

use battle_scene::{BattleScene, LoadOptions};
use battle_sim::classes::{ClassRig, ClassSpec};
use battle_sim::movement::{MoveInput, MoveState};
use battle_sim::rng::SimRng;
use battle_sim::scripted::Walkers;
use battle_sim::setup::HitboxMode;
use battle_sim::shapes::shape_world;
use battle_sim::tuning::{MoveTuning, SimTuning};
use battle_sim::{Match, MatchConfig, MatchOverrides, MatchSetup, SceneWorld};
use glam::{Vec2, Vec3};

fn tat2() -> Option<(BattleScene, std::path::PathBuf)> {
    let Some(root) = swbf_assets::install::find() else {
        eprintln!("skipped: no Battlefront II install");
        return None;
    };
    let lvl = swbf_assets::install::lvl_dir(&root);
    let options = LoadOptions { render: false, textures: false };
    Some((battle_scene::load_battle_with(&lvl, "tat2g_con", &options).expect("tat2g_con loads"), lvl))
}

/// 56 soldiers walking from the spawn points in turning circles: the mean
/// microseconds of one `MoveState::step`. `always_depenetrate` forces the
/// contact query every step (the controller before this module's change).
fn controller_us(scene: &BattleScene, world: &SceneWorld, always_depenetrate: bool) -> (f64, f64) {
    let t = MoveTuning::default();
    let spawns: Vec<Vec3> =
        scene.command_posts.iter().flat_map(|cp| cp.spawns.iter().map(|s| Vec3::from(s.position))).collect();
    let mut movers: Vec<MoveState> =
        (0..56).map(|i| MoveState::new(spawns[i % spawns.len()] + Vec3::Y * 0.05, &t)).collect();
    let dt = 1.0 / 120.0;
    let mut rng = SimRng::new(3);
    let mut yaws: Vec<f32> = (0..56).map(|_| rng.range(0.0, std::f32::consts::TAU)).collect();
    let input = |yaw: f32| MoveInput { wish: Vec2::Y, yaw, ..Default::default() };
    // Settle and start walking.
    for _ in 0..120 {
        for (m, y) in movers.iter_mut().zip(&yaws) {
            m.step(&input(*y), &t, world, dt);
        }
    }
    let ticks = 1200;
    let start = Instant::now();
    let mut grounded = 0usize;
    for k in 0..ticks {
        for (i, (m, y)) in movers.iter_mut().zip(yaws.iter_mut()).enumerate() {
            *y += 0.6 * dt * if i % 2 == 0 { 1.0 } else { -1.0 };
            if always_depenetrate {
                m.clear = false;
            }
            m.step(&input(*y), &t, world, dt);
            grounded += usize::from(m.grounded && k % 10 == 0);
        }
    }
    let us = start.elapsed().as_secs_f64() * 1e6 / (ticks * 56) as f64;
    (us, grounded as f64 / (ticks / 10 * 56) as f64)
}

#[test]
#[ignore = "benchmark: needs the install, run with --release"]
fn bench_controller_on_tat2() {
    let Some((scene, _)) = tat2() else { return };
    let untiled = SceneWorld::from_shapes(shape_world(&scene));
    let tiled = SceneWorld::build(&scene);
    let (before, g0) = controller_us(&scene, &untiled, true);
    let (tiles_only, _) = controller_us(&scene, &tiled, true);
    let (after, g1) = controller_us(&scene, &tiled, false);
    let h = scene.heightfield().expect("terrain");
    eprintln!(
        "MoveState::step on tat2, 56 walkers, 1200 ticks (terrain {}x{} cells of {} m):",
        h.columns, h.rows, h.cell
    );
    eprintln!("  whole heightfield, contact query every step: {before:.1} us (grounded {:.0}%)", g0 * 100.0);
    eprintln!("  terrain tiles, contact query every step:     {tiles_only:.1} us");
    eprintln!("  terrain tiles, contact query skipped clear:  {after:.1} us (grounded {:.0}%)", g1 * 100.0);
    for tile in [1, 2, 4, 8, 16] {
        let w = SceneWorld::from_shapes(battle_sim::shapes::tiled_shape_world(&scene, tile));
        let (us, _) = controller_us(&scene, &w, false);
        eprintln!("  tiles of {tile} cells: {us:.1} us");
    }
}

fn rigs(scene: &BattleScene, lvl: &std::path::Path, setup: &MatchSetup) -> Vec<ClassSpec> {
    let tuning = SimTuning::default();
    setup
        .teams
        .iter()
        .map(|t| {
            let rig = soldier::load_soldier(lvl, &t.class)
                .map(|a| Arc::new(ClassRig { rig: a.rig, hitboxes: a.hitboxes }))
                .map_err(|e| eprintln!("no rig for {}: {e}", t.class))
                .ok();
            ClassSpec::new(&t.class, &tuning, scene.unit(&t.class), rig)
        })
        .collect()
}

#[test]
#[ignore = "benchmark: needs the install, run with --release"]
fn bench_match_step_56_walkers_on_tat2() {
    let Some((scene, lvl)) = tat2() else { return };
    let scene = Arc::new(scene);
    let world = Arc::new(SceneWorld::build(&scene));
    let setup = MatchSetup::from_scene(&scene, &MatchOverrides::default(), false).unwrap();
    assert_eq!(setup.teams[0].units + setup.teams[1].units, 56);
    let classes = rigs(&scene, &lvl, &setup);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    eprintln!("Match::step on tat2, 56 scripted walkers, rig hitboxes, {threads} hardware threads:");
    let mut hashes = Vec::new();
    for th in [0, 8] {
        let config = MatchConfig { threads: th, hitboxes: HitboxMode::Rig, ..Default::default() };
        let mut m =
            Match::new(scene.clone(), world.clone(), SimTuning::default(), setup.clone(), config, classes.clone());
        let mut agents = Walkers;
        // Everyone spawns over the first seconds.
        for _ in 0..(30 * 120) {
            m.step(&mut agents);
        }
        let alive = m.soldiers().iter().filter(|s| s.is_alive()).count();
        let mut ms = Vec::new();
        let mut moving_sum = 0usize;
        for _ in 0..(30 * 120) {
            let t = Instant::now();
            m.step(&mut agents);
            ms.push(t.elapsed().as_secs_f64() * 1e3);
            moving_sum += m.soldiers().iter().filter(|s| s.is_alive() && s.mover.speed() > 1.0).count();
        }
        let moving = moving_sum / ms.len();
        let mean = ms.iter().sum::<f64>() / ms.len() as f64;
        ms.sort_by(f64::total_cmp);
        let p99 = ms[(ms.len() as f64 * 0.99) as usize];
        eprintln!(
            "  threads {th}: mean {mean:.3} ms, p99 {p99:.3} ms per tick ({alive} alive, {moving} moving on average), {:.1}x real time",
            (1000.0 / 120.0) / mean
        );
        hashes.push(m.state_hash());
    }
    assert_eq!(hashes[0], hashes[1], "threads 0 and 8 agree");
}
