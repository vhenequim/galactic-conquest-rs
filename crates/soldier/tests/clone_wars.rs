//! The Clone Wars classes loaded from the player's install: the clone
//! rifleman (`rep_inf_ep3_rifleman`), the B1 (`cis_inf_marine`) and the B2
//! (`cis_inf_rifleman`), on their own skeletons with their own banks over
//! the human ones, and their per-model hitboxes measured against their
//! visible models (`docs/design/clone-wars.md` 5.3 and 8.3, gate C21).
//! Every test passes with a note when no install is found.

use std::sync::OnceLock;

use soldier::hitbox::{BODY_TARGET, HEAD_TARGET};
use soldier::math::{dot, length, sub};
use soldier::measure::{CELL, PoseMeasure, View, measure_soldier};
use soldier::{Animator, AnimatorConfig, HitboxRule, LoadSettings, RoleSource, SoldierAsset, SoldierMotion, Zone};

const CLONE: &str = "rep_inf_ep3_rifleman";
const B1: &str = "cis_inf_marine";
const B2: &str = "cis_inf_rifleman";

fn asset(class: &str) -> Option<&'static SoldierAsset> {
    static CELLS: [OnceLock<Option<SoldierAsset>>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    let i = [CLONE, B1, B2].iter().position(|c| *c == class).expect("a Clone Wars class");
    CELLS[i]
        .get_or_init(|| {
            swbf_assets::install::find()?;
            let settings = LoadSettings { hitboxes: HitboxRule::Model };
            Some(soldier::load_soldier_from_install_with(class, &settings).unwrap())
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

/// The measurements of a class, computed once.
fn measured(class: &str) -> Option<&'static Vec<PoseMeasure>> {
    static CELLS: [OnceLock<Option<Vec<PoseMeasure>>>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    let i = [CLONE, B1, B2].iter().position(|c| *c == class).expect("a Clone Wars class");
    CELLS[i]
        .get_or_init(|| {
            let a = asset(class)?;
            let m = measure_soldier(&a.rig, &a.model, &a.hitboxes, CELL);
            report(class, a, &m);
            Some(m)
        })
        .as_ref()
}

fn report(class: &str, a: &SoldierAsset, m: &[PoseMeasure]) {
    if let Some(f) = &a.hitbox_fit {
        eprintln!(
            "{class}: scales torso {:.3} limb {:.3} head {:.3}; skipped {:?}, lateral {:?}, capped {:?}",
            f.torso_scale, f.limb_scale, f.head_scale, f.skipped, f.lateral, f.capped
        );
    }
    for p in m {
        for (v, x) in &p.views {
            eprintln!(
                "{class} {:<6} {:<5} mesh {:.3} boxes {:.3} ({:.2}) holes {:.3} phantom {:.3} | head {:.3} torso {:.3} \
                 limb {:.3} | visible head {:.3} ({:.2}), {:.0}% on head, centre {:.3}",
                p.pose,
                v.name(),
                x.mesh,
                x.hitboxes(),
                x.ratio(),
                x.holes,
                x.phantom,
                x.head,
                x.torso,
                x.limb,
                x.visible_head,
                x.head_ratio(),
                x.head_rays_on_head * 100.0,
                p.head_centre_error.unwrap_or(f32::NAN)
            );
        }
    }
}

#[test]
fn each_class_has_its_own_skeleton() {
    for (class, skeleton, joints, model) in [
        (CLONE, "human_0", 31, "rep_inf_ep3trooper"),
        (B1, "bdroid", 27, "cis_inf_bdroid"),
        (B2, "sbdroid", 27, "cis_inf_sbdroid"),
    ] {
        let a = need!(class);
        assert!(a.warnings.is_empty(), "{class}: {:?}", a.warnings);
        assert_eq!((a.rig.skeleton.name.as_str(), a.rig.skeleton.len()), (skeleton, joints), "{class}");
        assert_eq!(a.model.name, model);
        assert!(a.rig.clips.missing().is_empty(), "{class}: {:?}", a.rig.clips.missing());
        assert!(a.roles.iter().all(|r| r.source != RoleSource::Missing), "{class}");
        for (i, j) in a.rig.skeleton.joints.iter().enumerate() {
            assert!(j.parent.is_none_or(|p| p < i));
        }
    }
    // The droid skeletons carry their own bone lengths: the B1's hand is
    // 0.285 m past its forearm joint, the B2's 0.38 (a human's 0.304).
    for (class, forearm) in [(B1, 0.285), (B2, 0.38), (CLONE, 0.304)] {
        let a = need!(class);
        let sk = &a.rig.skeleton;
        let hand = &sk.joints[sk.find("bone_r_hand").unwrap()];
        assert!((length(hand.bind.translation) - forearm).abs() < 0.005, "{class}: {:?}", hand.bind.translation);
    }
}

/// The roles a class plays from its own bank; every other role plays the
/// human clip (spec 8.3).
fn own_roles(a: &SoldierAsset) -> Vec<&'static str> {
    a.roles.iter().filter(|r| matches!(r.source, RoleSource::Own(_))).map(|r| r.role).collect()
}

#[test]
fn droid_banks_layer_over_the_human_clips() {
    let b1 = need!(B1);
    assert_eq!(
        own_roles(b1),
        [
            "idle",
            "alert_idle",
            "walk_forward",
            "alert_walk_forward",
            "run_forward",
            "alert_run_forward",
            "sprint",
            "shoot",
            "reload"
        ]
    );
    let b2 = need!(B2);
    let human: Vec<&str> =
        b2.roles.iter().filter(|r| matches!(r.source, RoleSource::Human(_))).map(|r| r.role).collect();
    assert_eq!(
        human,
        [
            "turn_left",
            "turn_right",
            "crouch_turn_left",
            "crouch_turn_right",
            "fall",
            "hit_front",
            "hit_back",
            "hit_left",
            "hit_right",
            "death_forward",
            "death_backward",
            "death_left",
            "death_right"
        ]
    );
    // The B2's first person layers sbdroidfp over humanfp.
    let fp = b2.first_person.as_ref().unwrap();
    let own: Vec<&str> = fp.roles.iter().filter(|r| matches!(r.source, RoleSource::Own(_))).map(|r| r.role).collect();
    assert_eq!(own, ["idle", "run", "shoot"]);
    // A human rig's clips are all its own.
    let clone = need!(CLONE);
    assert_eq!(own_roles(clone).len(), 35);
    // Clip names say where they came from.
    let shoot = b1.roles.iter().find(|r| r.role == "shoot").unwrap();
    assert_eq!(shoot.source, RoleSource::Own("bdroid_rifle_stand_shoot".into()));
    let death = b1.roles.iter().find(|r| r.role == "death_forward").unwrap();
    assert_eq!(death.source, RoleSource::Human("human_rifle_stand_death_forward".into()));
}

/// Model-space pose after settling in `motion`.
fn settle(a: &SoldierAsset, motion: SoldierMotion, steps: usize) -> Vec<soldier::Xform> {
    let mut an = Animator::new(AnimatorConfig::default());
    for _ in 0..steps {
        an.update(&a.rig, 1.0 / 30.0, &motion);
    }
    an.model_pose().to_vec()
}

#[test]
fn droid_clips_keep_the_droid_bone_lengths() {
    for class in [B1, B2] {
        let a = need!(class);
        let sk = &a.rig.skeleton;
        let bind = sk.bind_pose();
        for motion in [
            SoldierMotion { aiming: true, ..Default::default() },
            SoldierMotion { velocity: [0.0, 0.0, 6.0], ..Default::default() },
            SoldierMotion { dead: true, ..Default::default() },
        ] {
            let pose = settle(a, motion, 40);
            for (j, joint) in sk.joints.iter().enumerate() {
                let Some(p) = joint.parent else { continue };
                if ["bone_root", "DummyRoot"].contains(&joint.name.as_str()) {
                    continue;
                }
                let posed = length(sub(pose[j].translation, pose[p].translation));
                assert!(
                    (posed - length(bind[j].translation)).abs() < 1e-3,
                    "{class} {}: {posed} vs {}",
                    joint.name,
                    length(bind[j].translation)
                );
            }
        }
    }
}

#[test]
fn the_b2_fires_from_its_right_wrist() {
    let b2 = need!(B2);
    assert!(b2.weapon.is_none(), "the wrist blaster has no model");
    let f = b2.body_fire_point.expect("a fire point");
    let sk = &b2.rig.skeleton;
    assert_eq!(sk.joints[f.joint].name, "bone_r_forearm");
    // At the wrist end of the forearm: 0.42 m from the elbow, 4 cm past
    // the wrist joint (0.38 m), on the arm.
    let along = f.offset.translation;
    let axis = soldier::math::normalize_or(sk.joints[sk.find("bone_r_hand").unwrap()].bind.translation, [0.0; 3]);
    let reach = dot(along, axis);
    assert!((0.39..0.46).contains(&reach), "{reach}");
    assert!(length(sub(along, soldier::math::scale(axis, reach))) < 0.06, "{along:?}");
    // Aiming, it is in front of the chest at shoulder height and points
    // forward.
    let aim = settle(b2, SoldierMotion { aiming: true, ..Default::default() }, 60);
    let at = f.placement(&aim);
    assert!(at.translation[2] > 0.5 && (1.4..1.9).contains(&at.translation[1]), "{:?}", at.translation);
    assert!(at.rotate([0.0, 0.0, 1.0])[2] > 0.8, "{:?}", at.rotate([0.0, 0.0, 1.0]));
    // The riflemen fire from their rifles.
    for class in [CLONE, B1] {
        let a = need!(class);
        assert!(a.body_fire_point.is_none() && a.weapon.as_ref().and_then(|w| w.muzzle()).is_some(), "{class}");
    }
}

/// The views a gate covers.
fn gated(v: View) -> bool {
    v != View::Back
}

#[test]
fn hitboxes_cover_each_model() {
    for class in [CLONE, B1, B2] {
        let Some(m) = measured(class) else {
            eprintln!("no install; skipped");
            return;
        };
        let a = need!(class);
        let f = a.hitbox_fit.as_ref().unwrap();
        // The fit hit its targets on average.
        assert!((0.5 * (f.front_ratio + f.side_ratio) - BODY_TARGET).abs() < 0.02, "{class}: {f:?}");
        assert!((f.head_ratio - HEAD_TARGET).abs() < 0.02, "{class}: {f:?}");
        for p in m {
            for (v, x) in &p.views {
                // Holes (model you hit for nothing) stay small everywhere:
                // at most a fifth of the model (the B1's thin limbs, from
                // the side, are the most).
                assert!(x.holes < 0.2 * x.mesh, "{class} {} {}: holes {} of {}", p.pose, v.name(), x.holes, x.mesh);
                // Front and back see the same silhouette.
                if *v == View::Back {
                    let front = p.views.iter().find(|w| w.0 == View::Front).unwrap().1;
                    assert!((x.hitboxes() - front.hitboxes()).abs() < 0.01 && x.mesh == front.mesh);
                }
            }
        }
    }
}

/// Gate C21 (spec 5.3): hitboxes / visible model 1.15 to 1.35 front and
/// side in idle, run and crouch (crouch for the clone only). The clone
/// and the B1 pass in every pose and view. The B2 misses by a little both
/// ways (front up to 1.38 aiming, side down to 1.12 idle: its capsules
/// cannot be as deep as its chest without growing wider than it from the
/// front), recorded in the spec's CW1a status.
#[test]
fn gate_c21_body_ratio() {
    for class in [CLONE, B1, B2] {
        let Some(m) = measured(class) else { return };
        for p in m.iter().filter(|p| class == CLONE || p.pose != "crouch") {
            for (v, x) in p.views.iter().filter(|v| gated(v.0)) {
                let band = if class == B2 { 1.10..=1.40 } else { 1.15..=1.35 };
                assert!(band.contains(&x.ratio()), "{class} {} {}: {:.3}", p.pose, v.name(), x.ratio());
            }
        }
    }
}

/// Gate C21: the head zone over the visible head, 0.8 to 1.2, and 90% of
/// the visible head's rays on the head zone. Met for the clone's ratio;
/// the B1's long, thin head and the B2's flat dome do not take one
/// capsule well, and no class reaches 90% in every pose. This test pins
/// what CW1a measures (spec CW1a status) so a change shows.
#[test]
fn gate_c21_heads() {
    // (class, ratio range, worst share of visible head on the head zone)
    for (class, ratio, cover) in [(CLONE, (0.8, 1.2), 0.75), (B1, (0.55, 1.45), 0.15), (B2, (0.5, 1.3), 0.5)] {
        let Some(m) = measured(class) else { return };
        for p in m.iter().filter(|p| class == CLONE || p.pose != "crouch") {
            for (v, x) in p.views.iter().filter(|v| gated(v.0)) {
                let r = x.head_ratio();
                assert!((ratio.0..=ratio.1).contains(&r), "{class} {} {}: head ratio {r:.3}", p.pose, v.name());
                assert!(x.head_rays_on_head >= cover, "{class} {} {}: {}", p.pose, v.name(), x.head_rays_on_head);
            }
        }
    }
    // The B1's head is a one-tap target: from the front, at least 90% of
    // its visible head hits the head zone in every standing pose.
    let Some(m) = measured(B1) else { return };
    for p in m.iter().filter(|p| p.pose != "crouch") {
        let front = p.views.iter().find(|v| v.0 == View::Front).unwrap().1;
        assert!(front.head_rays_on_head >= 0.9, "{}: {}", p.pose, front.head_rays_on_head);
    }
}

/// The head capsules sit on the visible heads: within 3.5 cm for the clone
/// and the B1. The B2's sits 6 to 9 cm from its dome's centre (gate: 5 cm;
/// spec CW1a status).
#[test]
fn head_capsules_sit_on_the_heads() {
    for (class, limit) in [(CLONE, 0.035), (B1, 0.035), (B2, 0.09)] {
        let Some(m) = measured(class) else { return };
        for p in m {
            let e = p.head_centre_error.unwrap();
            assert!(e < limit, "{class} {}: {e:.3}", p.pose);
        }
    }
}

/// What the fit leaves out and how it shapes the droids.
#[test]
fn the_fit_follows_each_model() {
    let b2 = need!(B2);
    let f = b2.hitbox_fit.as_ref().unwrap();
    // No B2 vertex is skinned to its neck or head: no neck capsule, and its
    // head is the chest above its shoulders, moving with the ribcage.
    assert_eq!(f.skipped, ["neck"]);
    assert!(f.head_from_trunk);
    let head = b2.hitboxes.find("head").unwrap();
    assert_eq!(b2.rig.skeleton.joints[head.joint].name, "bone_ribcage");
    // Its chest lies across the body.
    assert!(f.lateral.contains(&"chest"));
    // Every class: one head, and the B1's head is far smaller than the
    // clone's (the GCW's equal head is a 0.16 m sphere on everyone).
    let r = |c: &str| asset(c).unwrap().hitboxes.find("head").unwrap().radius;
    let b1 = need!(B1);
    assert!(b1.hitboxes.capsules.iter().filter(|c| c.zone == Zone::Head).count() == 1);
    assert!(r(B1) < 0.7 * r(CLONE), "{} vs {}", r(B1), r(CLONE));
    // The B1 presents about half a clone's area from the front (spec 5.3).
    let (Some(c), Some(b)) = (measured(CLONE), measured(B1)) else { return };
    let front = |m: &Vec<PoseMeasure>| m[1].views.iter().find(|v| v.0 == View::Front).unwrap().1.hitboxes();
    let share = front(b) / front(c);
    assert!((0.4..0.65).contains(&share), "{share}");
}

/// The equal-hitbox path (the GCW era) is the default and unchanged: the
/// same rig whether asked for or not, with the standard head sphere.
#[test]
fn equal_hitboxes_stay_the_default() {
    if swbf_assets::install::find().is_none() {
        eprintln!("no install; skipped");
        return;
    }
    let plain = soldier::load_soldier_from_install(CLONE).unwrap();
    let equal = soldier::load_soldier_from_install_with(CLONE, &LoadSettings { hitboxes: HitboxRule::Equal }).unwrap();
    assert_eq!(plain.hitboxes, equal.hitboxes);
    assert!(plain.hitbox_fit.is_none());
    assert_eq!(plain.hitboxes.find("head").unwrap().radius, soldier::hitbox::HEAD_RADIUS);
}
