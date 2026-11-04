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
    // The BVH against the same shapes one by one (terrain tiles included):
    // the same answers. Against the untiled scene: the same surface, but
    // a capsule grazing bumpy terrain may touch a neighbouring triangle a
    // few millimetres along the sweep earlier or later.
    let same = battle_sim::collide::ShapeWorld { shapes: fast.shapes().to_vec() };
    let untiled = shape_world(&scene);
    let body = Body { radius: 0.35, height: 1.9 };
    let (lo, hi) = (Vec3::from(scene.play_area.min), Vec3::from(scene.play_area.max));
    let mut rng = SimRng::new(5);
    for i in 0..1500 {
        let p = Vec3::new(rng.range(lo.x, hi.x), rng.range(0.0, 10.0), rng.range(lo.z, hi.z));
        let dir = Vec3::new(rng.range(-1.0, 1.0), rng.range(-0.3, 0.3), rng.range(-1.0, 1.0)).normalize_or(Vec3::X);
        let (a, b) = (same.sweep(body, p, dir, 5.0), fast.sweep(body, p, dir, 5.0));
        assert_eq!(a.map(|h| h.distance), b.map(|h| h.distance), "sweep {i} from {p} along {dir}");
        let (a, b) = (untiled.sweep(body, p, dir, 5.0), fast.sweep(body, p, dir, 5.0));
        match (a, b) {
            (None, None) => {}
            (Some(a), Some(b)) => assert!((a.distance - b.distance).abs() < 1e-2, "sweep {i}: {a:?} vs {b:?}"),
            _ => panic!("sweep {i} from {p} along {dir}: {a:?} vs {b:?}"),
        }
    }
    let brute = untiled;
    let (lo, hi) = (Vec3::from(scene.play_area.min), Vec3::from(scene.play_area.max));
    let mut rng = SimRng::new(11);
    let mut hits = 0;
    for i in 0..1500 {
        let p = Vec3::new(rng.range(lo.x, hi.x), rng.range(0.0, 10.0), rng.range(lo.z, hi.z));
        let dir = Vec3::new(rng.range(-1.0, 1.0), rng.range(-0.3, 0.3), rng.range(-1.0, 1.0)).normalize_or(Vec3::X);
        let (a, b) = (brute.sweep(body, p, dir, 5.0), fast.sweep(body, p, dir, 5.0));
        match (a, b) {
            (None, None) => {}
            (Some(a), Some(b)) => assert!((a.distance - b.distance).abs() < 1e-2, "sweep {i}: {a:?} vs {b:?}"),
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

/// The retail rifleman rigs on the test arena: every soldier animates and
/// is hit through its skeleton capsules, by zone.
#[test]
fn rig_hitboxes_follow_the_animated_skeleton() {
    use std::sync::Arc;

    use battle_sim::classes::{ClassRig, ClassSpec};
    use battle_sim::events::MatchEvent;
    use battle_sim::hitbox::Zone;
    use battle_sim::scripted::Fixed;
    use battle_sim::setup::HitboxMode;
    use battle_sim::soldier::yaw_pitch_of;
    use battle_sim::tuning::SimTuning;
    use battle_sim::{Match, MatchConfig, MatchOverrides, MatchSetup, SoldierId, SoldierInput};

    let Some(root) = swbf_assets::install::find() else { return };
    let lvl = swbf_assets::install::lvl_dir(&root);
    let scene = Arc::new(battle_scene::test_arena());
    let world = Arc::new(SceneWorld::build(&scene));
    let o = MatchOverrides { units: "1".parse().unwrap(), ..Default::default() };
    let setup = MatchSetup::from_scene(&scene, &o, false).unwrap();
    let tuning = SimTuning::default();
    let classes: Vec<ClassSpec> = setup
        .teams
        .iter()
        .map(|t| {
            let a = soldier::load_soldier(&lvl, &t.class).expect("rig loads");
            let rig = Arc::new(ClassRig { rig: a.rig, hitboxes: a.hitboxes });
            ClassSpec::new(&t.class, &tuning, scene.unit(&t.class), Some(rig))
        })
        .collect();
    let shoot = |aim_zone: Zone| -> Vec<(Zone, f32)> {
        let config = MatchConfig { hitboxes: HitboxMode::Rig, ..Default::default() };
        let mut m = Match::new(scene.clone(), world.clone(), tuning.clone(), setup.clone(), config, classes.clone());
        let (shooter, target) = (SoldierId(0), SoldierId(1));
        // Face to face: from behind, the fitted upper-torso capsule (radius
        // 0.36 m, the backpack) covers the back of the head.
        m.debug_place(target, Vec3::new(0.0, 0.0, -4.0), 180.0, 0.0);
        m.debug_place(shooter, Vec3::new(0.0, 0.0, 6.0), 0.0, 0.0);
        let mut agents = Fixed { inputs: vec![SoldierInput::default(); 2], spawn: vec![None; 2] };
        agents.inputs[0] = SoldierInput { ads: true, ..Default::default() };
        for _ in 0..60 {
            m.step(&mut agents);
        }
        let t = m.soldier(target).unwrap();
        assert!(t.animator.is_some(), "a rig means an animator");
        assert!(t.hitboxes.len() > 7, "{} skeleton capsules", t.hitboxes.len());
        // The chest is half covered by the arms holding the rifle: the body
        // shot goes to the lowest torso capsule (the belly).
        let belly = t
            .hitboxes
            .iter()
            .filter(|h| h.zone == Zone::Torso)
            .map(|h| (h.a + h.b) * 0.5)
            .min_by(|a, b| a.y.total_cmp(&b.y))
            .unwrap();
        let aim = if aim_zone == Zone::Head { t.head() } else { belly };
        let s = m.soldier(shooter).unwrap();
        let (yaw, pitch) = yaw_pitch_of(aim - s.eye());
        m.debug_place(shooter, s.mover.feet, yaw, pitch);
        for _ in 0..30 {
            m.step(&mut agents);
        }
        agents.inputs[0] = SoldierInput { ads: true, fire: true, ..Default::default() };
        let mut events: Vec<MatchEvent> = m.step(&mut agents).to_vec();
        agents.inputs[0] = SoldierInput { ads: true, ..Default::default() };
        for _ in 0..20 {
            events.extend(m.step(&mut agents).iter().cloned());
        }
        events
            .iter()
            .filter_map(|e| match e {
                MatchEvent::Damaged { zone, amount, .. } => Some((*zone, *amount)),
                _ => None,
            })
            .collect()
    };
    assert_eq!(shoot(Zone::Head), [(Zone::Head, 120.0)]);
    assert_eq!(shoot(Zone::Torso), [(Zone::Torso, 60.0)]);
}
