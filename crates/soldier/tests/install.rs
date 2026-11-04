//! The soldier rig loaded from the player's install. Every test passes with
//! a note when no install is found.

use std::sync::OnceLock;

use soldier::hitbox::{SOLDIER_PARTS, TRUNK_MAX_RADIUS};
use soldier::math::{Vec3, Xform, length, mat4_point, sub};
use soldier::{Animator, SoldierAsset, SoldierMotion, ViewmodelAnimator, ViewmodelMotion, Zone};

fn asset(class: &str) -> Option<&'static SoldierAsset> {
    static IMP: OnceLock<Option<SoldierAsset>> = OnceLock::new();
    static ALL: OnceLock<Option<SoldierAsset>> = OnceLock::new();
    let cell = if class.starts_with("imp") { &IMP } else { &ALL };
    cell.get_or_init(|| {
        swbf_assets::install::find()?;
        Some(soldier::load_soldier_from_install(class).unwrap())
    })
    .as_ref()
}

macro_rules! need {
    ($class:expr) => {
        match asset($class) {
            Some(a) => a,
            None => {
                eprintln!("no install; skipped");
                return;
            }
        }
    };
}

#[test]
fn loads_the_imperial_rifleman() {
    let a = need!("imp_inf_rifleman");
    assert!(a.warnings.is_empty(), "{:?}", a.warnings);
    let sk = &a.rig.skeleton;
    assert_eq!((sk.name.as_str(), sk.len()), ("human_0", 31));
    for (i, j) in sk.joints.iter().enumerate() {
        assert!(j.parent.is_none_or(|p| p < i));
    }
    // Every node of the model's skel is a named joint.
    for n in ["DummyRoot", "bone_root", "bone_pelvis", "bone_head", "bone_l_toe", "bone_r_hand", "hp_weapons"] {
        assert!(sk.find(n).is_some_and(|j| sk.joints[j].name.eq_ignore_ascii_case(n)), "{n}");
    }
    assert_eq!(a.model.name, "imp_inf_stormtrooper");
    assert!(a.model.hard_skinned);
    assert_eq!(a.model.vertex_count(), 1642);
    assert!(a.rig.clips.missing().is_empty());
    // Roughly 1.9-2.1 m tall, feet on the ground, facing +Z.
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for p in a.model.parts.iter().flat_map(|p| &p.mesh.positions) {
        lo = lo.min(p[1]);
        hi = hi.max(p[1]);
    }
    assert!(lo.abs() < 0.05 && (1.85..2.15).contains(&hi), "{lo} {hi}");
    let run = a.rig.library.get(a.rig.clips.run_forward.unwrap()).unwrap();
    assert!((run.root_velocity[2] - 6.69).abs() < 0.05 && run.cycle);
    let w = a.weapon.as_ref().unwrap();
    assert_eq!(w.class, "imp_weap_inf_rifle");
    assert!((w.muzzle().unwrap().translation[2] - 0.408).abs() < 1e-3);
    assert_eq!(w.attach_joint, sk.find("hp_weapons"));
    let fp = a.first_person.as_ref().unwrap();
    assert_eq!((fp.model.name.as_str(), fp.rig.skeleton.len()), ("imp_1st_stormtrooper", 8));
    assert!(fp.rig.clips.missing().is_empty() && fp.rig.camera.is_some() && fp.rig.weapon.is_some());
    assert_eq!(fp.weapon.as_ref().unwrap().model.name, "imp_1st_weap_inf_rifle");
    assert!(a.textures.contains_key("imp_inf_trooper"));
}

#[test]
fn loads_the_rebel_rifleman() {
    let a = need!("all_inf_rifleman");
    assert_eq!(a.model.name, "all_inf_soldier");
    // OverrideTexture replaces the jungle texture with the desert one.
    assert!(a.model.parts.iter().all(|p| p.mesh.material.texture.as_deref() == Some("all_inf_soldierdesert")));
    let fp = a.first_person.as_ref().unwrap();
    assert!(fp.rig.camera.is_some());
    assert!(fp.rig.skeleton.joints.iter().all(|j| !j.name.starts_with("joint_")));
}

#[test]
fn bind_pose_skinning_is_the_identity() {
    let a = need!("imp_inf_rifleman");
    let sk = &a.rig.skeleton;
    let skin = sk.skinning_matrices(&sk.model_transforms(&sk.bind_pose()));
    for m in &skin {
        let p = mat4_point(m, [0.3, 1.2, -0.4]);
        assert!(length(sub(p, [0.3, 1.2, -0.4])) < 1e-4);
    }
    let posed = a.model.skin_positions(&skin);
    for (part, pos) in a.model.parts.iter().zip(&posed) {
        for (b, p) in part.mesh.positions.iter().zip(pos) {
            assert!(length(sub(*b, *p)) < 1e-4);
        }
    }
}

#[test]
fn capsules_contain_their_vertices() {
    for class in ["imp_inf_rifleman", "all_inf_rifleman"] {
        let a = need!(class);
        let sk = &a.rig.skeleton;
        assert_eq!(a.hitboxes.capsules.len(), 15);
        let trunk = |name: &str| SOLDIER_PARTS.iter().any(|p| p.trunk && p.name == name);
        for c in &a.hitboxes.capsules {
            // Heads are a standard sphere, not fitted to their vertices; the
            // trunk is clamped thinner than loose clothes and armour.
            if trunk(&c.name) {
                assert!(c.coverage >= 0.6 && c.radius <= TRUNK_MAX_RADIUS, "{class} {}: {}", c.name, c.coverage);
            } else if c.zone != Zone::Head {
                assert!(c.coverage >= 0.95, "{class} {}: {}", c.name, c.coverage);
            }
            assert!(c.radius > 0.02 && c.radius < 0.4, "{class} {}: r {}", c.name, c.radius);
        }
        let standard = |joint: &str| {
            SOLDIER_PARTS
                .iter()
                .any(|p| (p.trunk || p.zone == Zone::Head) && p.joints.iter().any(|j| j.eq_ignore_ascii_case(joint)))
        };
        for (j, joint) in sk.joints.iter().enumerate() {
            // A helmet reaches outside the standard head, clothes outside the trunk.
            if standard(&joint.name) {
                continue;
            }
            if let Some(cov) = a.hitboxes.joint_coverage(sk, &a.model, j) {
                assert!(cov >= 0.95, "{class} {}: {cov}", joint.name);
            }
        }
        // The head capsule sits on the head: around the head joint, above the neck.
        let model = sk.model_transforms(&sk.bind_pose());
        let posed = a.hitboxes.pose(&model, &Xform::IDENTITY);
        let i = a.hitboxes.capsules.iter().position(|c| c.name == "head").unwrap();
        let head = posed.capsules[i];
        let centre = soldier::math::scale(soldier::math::add(head.a, head.b), 0.5);
        let hj = model[sk.find("bone_head").unwrap()].translation;
        let nj = model[sk.find("bone_neck").unwrap()].translation;
        assert!(length(sub(centre, hj)) < 0.12 && centre[1] > nj[1] + 0.05, "{class}: {centre:?} {hj:?}");
    }
}

/// Square metres of each zone a grid of rays (1 cm apart) hits, from in
/// front, from the side and from behind, on the idle standing pose.
fn hit_areas(a: &SoldierAsset) -> [[f32; 3]; 3] {
    let mut anim = Animator::default();
    for _ in 0..30 {
        anim.update(&a.rig, 1.0 / 60.0, &SoldierMotion::default());
    }
    let posed = a.hitboxes.pose(anim.model_pose(), &Xform::IDENTITY);
    let mut out = [[0.0; 3]; 3];
    for (k, dir) in [[0.0f32, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]].into_iter().enumerate() {
        for i in -80..80 {
            for j in 0..230 {
                let (u, y) = (i as f32 * 0.01, j as f32 * 0.01);
                let origin = if dir[2] != 0.0 { [u, y, -dir[2] * 5.0] } else { [5.0, y, u] };
                if let Some(h) = posed.raycast(origin, dir, 20.0) {
                    let z = match h.zone {
                        Zone::Head => 0,
                        Zone::Torso => 1,
                        Zone::Limb => 2,
                    };
                    out[k][z] += 1e-4;
                }
            }
        }
    }
    out
}

#[test]
fn both_factions_have_the_same_head_and_no_pack_in_the_chest() {
    let imp = need!("imp_inf_rifleman");
    let all = need!("all_inf_rifleman");
    for a in [imp, all] {
        let head = a.hitboxes.find("head").unwrap();
        assert_eq!((head.radius, head.a), (soldier::hitbox::HEAD_RADIUS, head.b));
    }
    let (i, r) = (hit_areas(imp), hit_areas(all));
    // The heads take the same hits from the front and the side (the
    // stormtrooper's helmet was a 0.21 m sphere against the rebel's 0.15
    // m head: 0.135 against 0.083 m2 from the front). From behind the
    // trooper's collar covers more of his.
    for (view, tolerance) in [(0, 0.15), (1, 0.15), (2, 0.45)] {
        let (hi, hr) = (i[view][0], r[view][0]);
        assert!((hi - hr).abs() <= tolerance * hi.max(hr), "view {view}: head {hi:.3} vs {hr:.3} m2");
    }
    // The rebel's pack no longer counts as chest, and the trunk is no
    // thicker than 0.22 m on either: from behind his torso was 0.63 m2
    // against the trooper's 0.36. (Loose clothes still make his limbs a
    // little bigger: about 0.72 against 0.65 m2 from the front.)
    for view in 0..3 {
        let (ti, tr) = (i[view][1], r[view][1]);
        assert!(tr <= 1.2 * ti, "view {view}: torso {ti:.3} vs {tr:.3} m2");
    }
    let total = |a: &[[f32; 3]; 3], v: usize| a[v].iter().sum::<f32>();
    for view in 0..3 {
        assert!(
            total(&r, view) <= 1.15 * total(&i, view),
            "view {view}: {:.3} vs {:.3} m2",
            total(&i, view),
            total(&r, view)
        );
    }
}

#[test]
fn rays_hit_the_right_zones() {
    let a = need!("imp_inf_rifleman");
    let mut anim = Animator::default();
    for _ in 0..30 {
        anim.update(&a.rig, 1.0 / 60.0, &SoldierMotion::default());
    }
    let root = Xform::new(soldier::math::QUAT_IDENTITY, [10.0, 0.0, -5.0]);
    let posed = a.hitboxes.pose(anim.model_pose(), &root);
    let sk = &a.rig.skeleton;
    let world = |j: &str| root.then(&anim.model_pose()[sk.find(j).unwrap()]).translation;
    // From in front (travelling -Z) or from behind (+Z).
    let shoot = |target: Vec3, dir: f32| {
        let origin = [target[0], target[1], target[2] - 20.0 * dir];
        posed.raycast(origin, [0.0, 0.0, dir], 100.0)
    };
    let head = world("bone_head");
    let hit = shoot([head[0], head[1] + 0.05, head[2]], -1.0).unwrap();
    assert_eq!(hit.zone, Zone::Head);
    assert!((hit.distance - 20.0).abs() < 0.5, "{}", hit.distance);
    // The rifle and arms are in front of the belly; from behind it is torso.
    assert_eq!(shoot(world("bone_b_spine"), -1.0).unwrap().zone, Zone::Limb);
    assert_eq!(shoot(world("bone_b_spine"), 1.0).unwrap().zone, Zone::Torso);
    assert_eq!(shoot(world("bone_l_calf"), -1.0).unwrap().zone, Zone::Limb);
    assert!(shoot([head[0], head[1] + 0.6, head[2]], -1.0).is_none());
    assert!(shoot([head[0] + 1.5, 1.0, head[2]], -1.0).is_none());
}

fn lcg(seed: &mut u64) -> f32 {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    ((*seed >> 33) as f32) / (1u64 << 31) as f32
}

#[test]
fn animator_on_the_real_rig_is_deterministic_and_finite() {
    let a = need!("imp_inf_rifleman");
    let (mut x, mut y) = (Animator::default(), Animator::default());
    let mut seed = 99u64;
    let mut m = SoldierMotion::default();
    for step in 0..6000 {
        if lcg(&mut seed) < 0.03 {
            let ang = lcg(&mut seed) * std::f32::consts::TAU;
            let s = lcg(&mut seed) * 11.0;
            m.velocity = [ang.sin() * s, 0.0, ang.cos() * s];
        }
        m.body_yaw += (lcg(&mut seed) - 0.5) * 0.2;
        m.aim_pitch = (lcg(&mut seed) - 0.5) * 2.5;
        m.crouch ^= lcg(&mut seed) < 0.01;
        m.sprint ^= lcg(&mut seed) < 0.01;
        m.aiming ^= lcg(&mut seed) < 0.02;
        m.shots = u32::from(lcg(&mut seed) < 0.15);
        m.reloading ^= lcg(&mut seed) < 0.005;
        if lcg(&mut seed) < 0.005 {
            m.airborne = !m.airborne;
            m.velocity[1] = if m.airborne { 4.0 } else { -10.0 };
        }
        m.hit = (lcg(&mut seed) < 0.01).then(|| [lcg(&mut seed) - 0.5, 0.0, lcg(&mut seed) - 0.5]);
        m.dead ^= lcg(&mut seed) < 0.002;
        let px = x.update(&a.rig, 1.0 / 60.0, &m).to_vec();
        let py = y.update(&a.rig, 1.0 / 60.0, &m).to_vec();
        assert_eq!(px, py, "step {step}");
        assert!(px.iter().all(Xform::is_finite), "step {step}");
        let sum: f32 = x.weights().base.iter().map(|e| e.1).sum();
        assert!((sum - 1.0).abs() < 1e-4, "step {step}: {sum}");
    }
}

#[test]
fn feet_do_not_slide_when_running() {
    let a = need!("imp_inf_rifleman");
    let sk = &a.rig.skeleton;
    let foot = sk.find("bone_l_toe").unwrap();
    for speed in [4.0f32, 7.0] {
        let mut anim = Animator::default();
        let m = SoldierMotion { velocity: [0.0, 0.0, speed], ..Default::default() };
        let dt = 1.0 / 120.0;
        let mut prev: Option<Vec3> = None;
        let mut planted = Vec::new();
        for step in 0..360 {
            anim.update(&a.rig, dt, &m);
            let p = anim.model_pose()[foot].translation;
            if let (Some(q), true) = (prev, step > 120) {
                // The foot near the ground is the planted one: in the
                // capsule's frame it moves back at ground speed.
                if p[1] < 0.12 {
                    planted.push((p[2] - q[2]) / dt);
                }
            }
            prev = Some(p);
        }
        planted.sort_by(f32::total_cmp);
        let median = planted[planted.len() / 2];
        assert!((median + speed).abs() < 0.3 * speed, "speed {speed}: planted foot moves {median} m/s");
    }
}

#[test]
fn viewmodel_animator_runs() {
    let a = need!("imp_inf_rifleman");
    let fp = a.first_person.as_ref().unwrap();
    let mut vm = ViewmodelAnimator::default();
    let mut seed = 5u64;
    let mut m = ViewmodelMotion::default();
    for _ in 0..3000 {
        m.speed = lcg(&mut seed) * 10.0;
        m.sprint ^= lcg(&mut seed) < 0.02;
        m.airborne ^= lcg(&mut seed) < 0.01;
        m.aiming ^= lcg(&mut seed) < 0.02;
        m.shots = u32::from(lcg(&mut seed) < 0.15);
        m.reloading ^= lcg(&mut seed) < 0.005;
        assert!(vm.update(&fp.rig, 1.0 / 60.0, &m).iter().all(Xform::is_finite));
        let cam = vm.camera_space(&fp.rig);
        let c = cam[fp.rig.camera.unwrap()];
        assert!(length(c.translation) < 1e-4);
        // The weapon is in front of the eye.
        assert!(cam[fp.rig.weapon.unwrap()].translation[2] > 0.0);
    }
}

/// Jumping and landing keep the rifle on the screen: `hp_weapons` stays
/// within a few degrees of where it sits at idle (about 21 degrees off the
/// view axis), and moves smoothly.
#[test]
fn viewmodel_keeps_the_rifle_in_view_through_a_jump() {
    let a = need!("imp_inf_rifleman");
    let fp = a.first_person.as_ref().unwrap();
    let mut vm = ViewmodelAnimator::default();
    let weapon = |vm: &ViewmodelAnimator| vm.camera_space(&fp.rig)[fp.rig.weapon.unwrap()].translation;
    let off_axis = |p: Vec3| (p[0].hypot(p[1])).atan2(p[2]).to_degrees();
    let dt = 1.0 / 60.0;
    vm.update(&fp.rig, dt, &ViewmodelMotion::default());
    let idle = off_axis(weapon(&vm));
    let mut last = weapon(&vm);
    // 0.8 s in the air, then 1.2 s on the ground.
    for frame in 0..120 {
        let m = ViewmodelMotion { airborne: frame < 48, ..Default::default() };
        vm.update(&fp.rig, dt, &m);
        let p = weapon(&vm);
        assert!(p[2] > 0.4, "frame {frame}: {p:?}");
        assert!((off_axis(p) - idle).abs() < 6.0, "frame {frame}: {:.1} vs idle {idle:.1}", off_axis(p));
        assert!(length(sub(p, last)) < 0.05, "frame {frame}: jumps from {last:?} to {p:?}");
        last = p;
    }
}

/// Handedness pinned with real data. Scene space is right-handed with +Y
/// up and soldiers face +Z, so a soldier's right is forward x up =
/// (0, 0, 1) x (0, 1, 0) = (-1, 0, 0). In first person the eye looks along
/// +Z with +Y up, so the right of the screen is -X as well. A mirrored
/// import (X negated) would put the rifle hand at +X and the viewmodel on
/// the left of the screen, which is not how the game looks.
#[test]
fn handedness() {
    let a = need!("imp_inf_rifleman");
    let sk = &a.rig.skeleton;
    let at = |n: &str| sk.joints[sk.find(n).unwrap()].bind_model.translation;
    // Bind pose: the right hand (which holds the rifle) at -X, the left at +X.
    let (r, l) = (at("bone_r_hand"), at("bone_l_hand"));
    assert!(r[0] < -0.1 && l[0] > 0.1, "right hand {r:?}, left hand {l:?}");
    // `hp_weapons` hangs from the right hand, so it is on that side too.
    let w = at("hp_weapons");
    assert!(w[0] < -0.1, "hp_weapons {w:?}");
    // The soldier faces +Z: the toes are in front of the ankles.
    assert!(at("bone_r_toe")[2] > at("bone_r_foot")[2]);

    // First person, after a second of idle: the weapon is in front of the
    // eye, below it and on the right of the screen (camera-space -X).
    let fp = a.first_person.as_ref().unwrap();
    let mut vm = ViewmodelAnimator::default();
    for _ in 0..60 {
        vm.update(&fp.rig, 1.0 / 60.0, &ViewmodelMotion::default());
    }
    let cam = vm.camera_space(&fp.rig);
    let weapon = cam[fp.rig.weapon.unwrap()].translation;
    assert!(weapon[2] > 0.0 && weapon[1] < 0.0 && weapon[0] < -0.02, "weapon {weapon:?}");
    // The muzzle of the high-resolution weapon too.
    let gun = fp.weapon.as_ref().unwrap();
    let muzzle = cam[fp.rig.weapon.unwrap()].then(&gun.muzzle().unwrap()).translation;
    assert!(muzzle[2] > weapon[2] && muzzle[0] < 0.0, "muzzle {muzzle:?}");
}
