//! The Clone Wars classes from the player's install: their class blocks
//! over the real unit numbers of `tat2c_con` (with the B1 as an extra
//! class), their per-model rigs, and the B2's fire point against the
//! model it was measured on (`docs/design/clone-wars.md` 3 and 11.2).
//! Skipped (passes with a note) when no install is found.

use std::sync::Arc;

use battle_scene::LoadOptions;
use battle_sim::classes::{ClassRig, ClassSpec, damage_taken};
use battle_sim::hitbox::Zone;
use battle_sim::tuning::{B2_FIRE_FORWARD, B2_FIRE_POINT, SimTuning};
use soldier::{HitboxRule, LoadSettings};

const CLASSES: [&str; 3] = ["rep_inf_ep3_rifleman", "cis_inf_marine", "cis_inf_rifleman"];

#[test]
fn the_clone_wars_classes_play_their_blocks_on_tat2c_con() {
    let Some(root) = swbf_assets::install::find() else {
        eprintln!("no install; skipped");
        return;
    };
    let lvl = swbf_assets::install::lvl_dir(&root);
    let options = LoadOptions { render: false, textures: false };
    let scene = battle_scene::load_battle_with_classes(&lvl, "tat2c_con", &options, &["cis_inf_marine"]).unwrap();
    let base = SimTuning::default();
    let settings = LoadSettings { hitboxes: HitboxRule::Model };
    let mut specs = Vec::new();
    for class in CLASSES {
        let a = soldier::load_soldier_with(&lvl, class, &settings).unwrap();
        let rig = Arc::new(ClassRig { rig: a.rig, hitboxes: a.hitboxes });
        specs.push(ClassSpec::new(class, &base, scene.unit(class), Some(rig)));
    }
    let [clone, b1, b2] = [&specs[0], &specs[1], &specs[2]];
    assert_eq!((clone.soldier.health, b1.soldier.health, b2.soldier.health), (160.0, 120.0, 265.0));
    assert_eq!((clone.weapon.rounds_per_second, b1.weapon.rounds_per_second), (5.0, 5.0));
    assert!((b2.weapon.rounds_per_second - 4.0).abs() < 0.01, "{}", b2.weapon.rounds_per_second);
    assert_eq!((clone.damage.base, b1.damage.base, b2.damage.base), (75.0, 85.0, 90.0));
    assert_eq!(
        [clone, b1, b2].map(|c| c.weapon.name.as_str()),
        ["DC-15A blaster rifle", "E-5 blaster rifle", "B2 wrist blaster"]
    );
    assert_eq!([clone, b1, b2].map(|c| c.movement.run_speed), [7.0, 6.3, 4.2]);
    // Every rig has a head (the B1's skull and snout are two capsules);
    // the B2 takes half of a DC-15A headshot.
    for (c, heads) in [(clone, 1), (b1, 2), (b2, 1)] {
        let rig = c.rig.as_ref().unwrap();
        let n = rig.hitboxes.capsules.iter().filter(|k| k.zone == soldier::Zone::Head).count();
        assert_eq!(n, heads, "{}", c.class);
    }
    // The B2 walks: nothing faster than 4.2 m/s, and no slide.
    let m = &b2.movement;
    assert!(m.sprint_speed.max(m.strafe_speed).max(m.back_speed) <= 4.2 && m.slide_min_speed > 1e6, "{m:?}");
    let taken = &base.classes["cis_inf_rifleman"].taken;
    assert_eq!(damage_taken(&clone.damage, taken, Zone::Head, 50.0), 93.75);
}

#[test]
fn the_b2_fire_point_matches_the_model() {
    if swbf_assets::install::find().is_none() {
        eprintln!("no install; skipped");
        return;
    }
    let a = soldier::load_soldier_from_install("cis_inf_rifleman").unwrap();
    let measured = a.body_fire_point.expect("the B2 has a body fire point");
    let joint = &a.rig.skeleton.joints[measured.joint].name;
    let tuned = SimTuning::default().classes["cis_inf_rifleman"].fire_point.clone().unwrap();
    assert_eq!(&tuned.joint, joint);
    for k in 0..3 {
        assert!(
            (tuned.offset[k] - measured.offset.translation[k]).abs() < 0.002,
            "tuning {:?} against the model's {:?}",
            tuned.offset,
            measured.offset.translation
        );
    }
    assert_eq!(B2_FIRE_POINT, tuned.offset);
    // The barrel: the model's +Z of the fire point, in the joint's frame.
    let along = measured.offset.rotate([0.0, 0.0, 1.0]);
    let cos = (0..3).map(|k| along[k] * tuned.forward[k]).sum::<f32>();
    assert!(cos > 2.0f32.to_radians().cos(), "tuning {:?} against the model's {along:?}", tuned.forward);
    assert_eq!(B2_FIRE_FORWARD, tuned.forward);
}
