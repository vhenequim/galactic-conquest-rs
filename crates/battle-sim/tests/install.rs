//! Checks on the real Mos Eisley. Each test skips without the install.

use std::time::Instant;

use battle_scene::{BattleScene, LoadOptions};
use battle_sim::SceneWorld;
use battle_sim::collide::{Body, CollisionWorld};
use battle_sim::rng::SimRng;
use battle_sim::shapes::shape_world;
use glam::Vec3;

fn tat2() -> Option<BattleScene> {
    let Some(root) = swbf_assets::install::find() else {
        eprintln!("skipped: no Battlefront II install");
        return None;
    };
    let lvl = swbf_assets::install::lvl_dir(&root);
    let options = LoadOptions { render: false, textures: false };
    Some(battle_scene::load_battle_with(&lvl, "tat2g_con", &options).expect("tat2g_con loads"))
}

/// Random sweeps and rays in the play area: the BVH world answers like the
/// brute-force one.
#[test]
fn scene_world_matches_brute_force_on_tat2() {
    let Some(scene) = tat2() else { return };
    let t = Instant::now();
    let fast = SceneWorld::build(&scene);
    let build = t.elapsed();
    let brute = shape_world(&scene);
    let body = Body { radius: 0.35, height: 1.9 };
    let (lo, hi) = (Vec3::from(scene.play_area.min), Vec3::from(scene.play_area.max));
    let mut rng = SimRng::new(11);
    let mut hits = 0;
    for i in 0..1500 {
        let p = Vec3::new(rng.range(lo.x, hi.x), rng.range(0.0, 10.0), rng.range(lo.z, hi.z));
        let dir = Vec3::new(rng.range(-1.0, 1.0), rng.range(-0.3, 0.3), rng.range(-1.0, 1.0)).normalize_or(Vec3::X);
        let (a, b) = (brute.sweep(body, p, dir, 5.0), fast.sweep(body, p, dir, 5.0));
        match (a, b) {
            (None, None) => {}
            (Some(a), Some(b)) => assert!((a.distance - b.distance).abs() < 1e-3, "sweep {i}: {a:?} vs {b:?}"),
            _ => panic!("sweep {i} from {p} along {dir}: {a:?} vs {b:?}"),
        }
        let (a, b) = (brute.ray(p, dir, 80.0), fast.ray(p, dir, 80.0));
        match (a, b) {
            (None, None) => {}
            (Some(a), Some(b)) => {
                hits += 1;
                assert!((a.distance - b.distance).abs() < 1e-3, "ray {i}: {a:?} vs {b:?}")
            }
            _ => panic!("ray {i} from {p} along {dir}: {a:?} vs {b:?}"),
        }
    }
    assert!(hits > 300, "{hits} rays hit");
    let (bodies, bolts) = fast.counts();
    eprintln!("SceneWorld on tat2: {bodies} body shapes, {bolts} bolt shapes, built in {build:?}");
}
