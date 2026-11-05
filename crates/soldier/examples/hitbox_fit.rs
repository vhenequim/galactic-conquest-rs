//! The hitbox fit tool: loads soldier classes with the per-model fit
//! (`HitboxRule::Model`, the Clone Wars era) and with the equal hitboxes
//! (the Galactic Civil War's), and prints what each fit chose and how its
//! hitboxes cover the visible model per pose and view
//! (`docs/design/clone-wars.md` 5.3, gate C21), plus each class's
//! animation roles and fire point.
//!
//! `cargo run --release -p soldier --example hitbox_fit -- rep_inf_ep3_rifleman cis_inf_marine cis_inf_rifleman`

use soldier::measure::{CELL, measure_soldier};
use soldier::{HitboxRule, LoadSettings, RoleSource, SoldierAsset};

fn main() {
    let classes: Vec<String> = std::env::args().skip(1).collect();
    let classes = if classes.is_empty() {
        vec!["rep_inf_ep3_rifleman".to_owned(), "cis_inf_marine".to_owned(), "cis_inf_rifleman".to_owned()]
    } else {
        classes
    };
    for class in &classes {
        for rule in [HitboxRule::Model, HitboxRule::Equal] {
            let t = std::time::Instant::now();
            let a = match soldier::load_soldier_from_install_with(class, &LoadSettings { hitboxes: rule }) {
                Ok(a) => a,
                Err(e) => {
                    println!("{class}: {e}");
                    continue;
                }
            };
            println!("\n=== {class} ({:?} hitboxes), loaded in {:.0} ms", rule, t.elapsed().as_secs_f64() * 1e3);
            if rule == HitboxRule::Model {
                header(&a);
            }
            report(&a);
        }
    }
}

fn header(a: &SoldierAsset) {
    println!(
        "skeleton {} ({} joints), model {} ({} vertices), warnings {:?}",
        a.rig.skeleton.name,
        a.rig.skeleton.len(),
        a.model.name,
        a.model.vertex_count(),
        a.warnings
    );
    let mut own = Vec::new();
    let mut layered = Vec::new();
    let mut human = Vec::new();
    let mut missing = Vec::new();
    for r in &a.roles {
        match &r.source {
            RoleSource::Own(n) => own.push(format!("{}={n}", r.role)),
            RoleSource::Layered { own, .. } => layered.push(format!("{}={own}", r.role)),
            RoleSource::Human(n) => human.push(format!("{}={n}", r.role)),
            RoleSource::Missing => missing.push(r.role),
        }
    }
    println!("roles, own clips ({}): {}", own.len(), own.join(", "));
    println!("roles, own upper body over the human clip ({}): {}", layered.len(), layered.join(", "));
    println!("roles, human fallback ({}): {}", human.len(), human.join(", "));
    println!("roles missing: {missing:?}");
    if let Some(fp) = &a.first_person {
        let fp: Vec<String> = fp.roles.iter().map(|r| format!("{}={:?}", r.role, r.source)).collect();
        println!("first person {}: {}", fp.len(), fp.join(", "));
    }
    if let Some(f) = &a.body_fire_point {
        let j = &a.rig.skeleton.joints[f.joint];
        println!("body fire point on {}: offset {:?}", j.name, f.offset.translation);
    }
    if let Some(w) = &a.weapon {
        println!("weapon {} muzzle {:?}", w.class, w.muzzle().map(|m| m.translation));
    }
}

fn report(a: &SoldierAsset) {
    if let Some(f) = &a.hitbox_fit {
        println!(
            "fit: scales {:?}; means front {:.3} side {:.3} torso {:.3} limb {:.3} head {:.3} cover {:.0}% over {:?}; skipped {:?}; lateral {:?}; capped {:?}; head from trunk {}; split head {}",
            f.scales.iter().map(|(n, s)| format!("{n} {s:.2}")).collect::<Vec<_>>(),
            f.front_ratio,
            f.side_ratio,
            f.torso_ratio,
            f.limb_ratio,
            f.head_ratio,
            f.head_cover * 100.0,
            f.poses,
            f.skipped,
            f.lateral,
            f.capped,
            f.head_from_trunk,
            f.split_head
        );
    }
    for c in &a.hitboxes.capsules {
        let j = &a.rig.skeleton.joints[c.joint];
        let (p, q) = (j.bind_model.apply(c.a), j.bind_model.apply(c.b));
        let len = soldier::math::length(soldier::math::sub(p, q));
        println!(
            "  capsule {:<10} {:<5} r {:.3} len {:.3} bind centre y {:.2} z {:+.2} coverage {:.0}%",
            c.name,
            format!("{:?}", c.zone),
            c.radius,
            len,
            0.5 * (p[1] + q[1]),
            0.5 * (p[2] + q[2]),
            c.coverage * 100.0
        );
    }
    println!(
        "  {:<7} {:<5} {:>6} {:>5} {:>5} | {:>5} {:>5} {:>5} | {:>5} {:>5} {:>5} | {:>5} {:>5} {:>5} {:>5} {:>6}",
        "pose",
        "view",
        "mesh",
        "ratio",
        "holes",
        "torso",
        "limb",
        "head",
        "hT%",
        "hL%",
        "L>T%",
        "visH",
        "onH%",
        "Hbody",
        "Hair",
        "hcerr"
    );
    for m in measure_soldier(&a.rig, &a.model, &a.hitboxes, CELL) {
        for (v, x) in &m.views {
            let r = |a: f32, b: f32| if b > 0.0 { a / b } else { f32::NAN };
            println!(
                "  {:<7} {:<5} {:6.4} {:5.2} {:5.1} | {:5.2} {:5.2} {:5.2} | {:5.1} {:5.1} {:5.1} | {:5.3} {:5.0} {:5.3} {:5.3} {:>6}",
                m.pose,
                v.name(),
                x.mesh,
                x.ratio(),
                100.0 * x.hole_share(),
                r(x.torso, x.visible_torso),
                r(x.limb, x.visible_limb),
                x.head_ratio(),
                100.0 * x.torso_hole_share(),
                100.0 * x.limb_hole_share(),
                100.0 * x.limb_as_torso_share(),
                x.visible_head,
                x.head_rays_on_head * 100.0,
                x.head_on_body,
                x.head_on_air,
                m.head_centre_error.map_or("-".to_owned(), |e| format!("{e:.3}"))
            );
        }
    }
}
