//! Mos Eisley conquest in the Clone Wars (`tat2c_con`) loaded from the
//! player's install, with the B1 (`cis_inf_marine`) as an extra class
//! (`docs/design/clone-wars.md` 2 and 11.2). Skipped (passes with a note)
//! when no install is found.

use battle_scene::{BattleScene, LoadOptions};

const HEADLESS: LoadOptions = LoadOptions { render: false, textures: false };

fn load(extra: &[&str]) -> Option<BattleScene> {
    let Some(root) = swbf_assets::install::find() else {
        eprintln!("no Battlefront II install found; skipping");
        return None;
    };
    let dir = swbf_assets::install::lvl_dir(&root);
    Some(battle_scene::load_battle_with_classes(&dir, "tat2c_con", &HEADLESS, extra).expect("tat2c_con loads"))
}

#[test]
fn tat2c_con_loads_with_the_republic_and_the_cis() {
    let Some(s) = load(&["cis_inf_marine"]) else { return };
    assert_eq!((s.mission.as_str(), s.map.as_str()), ("tat2c_con", "tat2"));
    for w in &s.warnings {
        assert!(!w.contains("extra class"), "{w}");
    }
    let sides: Vec<(i32, Option<&str>, i32, i32)> =
        s.teams.iter().take(2).map(|t| (t.id, t.side.as_deref(), t.units, t.tickets)).collect();
    assert_eq!(sides, [(1, Some("rep"), 28, 150), (2, Some("cis"), 28, 150)]);
    for t in s.teams.iter().take(2) {
        assert_eq!(t.aggressiveness, Some(0.95), "team {}", t.id);
    }
    // The same world and posts as tat2g_con.
    let names: Vec<&str> = s.command_posts.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["cp1", "cp2", "cp3", "cp6", "cp7", "cp8"]);

    // The classes: the clone rifleman, the B2 as the CIS "rifleman", and
    // the B1 loaded as an extra class for team 2.
    let classes =
        |team: i32| -> Vec<String> { s.team(team).unwrap().classes.iter().map(|c| c.class.clone()).collect() };
    assert!(classes(1).contains(&"rep_inf_ep3_rifleman".to_owned()));
    assert!(classes(2).contains(&"cis_inf_rifleman".to_owned()));
    assert!(!classes(2).contains(&"cis_inf_marine".to_owned()), "the mission's own list stays");
    let clone = s.unit("rep_inf_ep3_rifleman").unwrap();
    let b2 = s.unit("cis_inf_rifleman").unwrap();
    let b1 = s.unit("cis_inf_marine").expect("the extra class loads");
    assert_eq!((clone.team, b2.team, b1.team), (1, 2, 2));
    assert_eq!(clone.soldier.skeleton, None);
    assert_eq!(b2.soldier.skeleton.as_deref(), Some("sbdroid"));
    assert_eq!(b1.soldier.skeleton.as_deref(), Some("bdroid"));
    assert_eq!(clone.primary().unwrap().class, "rep_weap_inf_rifle");
    assert_eq!(b1.primary().unwrap().class, "cis_weap_inf_rifle");
    assert_eq!(b2.primary().unwrap().class, "cis_weap_inf_wrist_blaster");
    // The original numbers (spec section 2): all three 400 HP and 7 m/s;
    // DC-15A and E-5 identical (5/s, 75); the wrist blaster 90 at 4/s.
    for u in [clone, b1, b2] {
        assert_eq!((u.soldier.health, u.soldier.run_speed), (400.0, 7.0), "{}", u.class);
    }
    for u in [clone, b1] {
        let w = u.primary().unwrap();
        assert!((w.fire_rate - 5.0).abs() < 0.05 && w.damage_per_hit() == 75.0, "{}", u.class);
    }
    let w = b2.primary().unwrap();
    assert!((w.fire_rate - 4.0).abs() < 0.05 && w.damage_per_hit() == 90.0, "{} {}", w.fire_rate, w.damage_per_hit());
    assert_eq!(w.fire_point, None, "the wrist blaster has no fire point of its own");

    // Bolts by ordnance: blue for the Republic, red for the CIS.
    let looks: Vec<_> = [clone, b1, b2].iter().map(|u| u.bolt_look().unwrap()).collect();
    for l in &looks {
        eprintln!("{l:?}");
    }
    assert!(looks[0].texture.as_deref().is_some_and(|t| t.contains("blue")), "{:?}", looks[0]);
    for l in &looks[1..] {
        let c = l.color.expect("a glow colour");
        assert!(c[0] > 200 && c[1] < 100 && c[2] < 100, "{l:?}");
    }
}

#[test]
fn the_b1_needs_the_extra_class() {
    let Some(s) = load(&[]) else { return };
    assert!(s.unit("cis_inf_marine").is_none(), "tat2c_con never adds the B1");
    assert!(s.unit("cis_inf_rifleman").is_some());
    // An extra class of a side the mission does not load is a warning.
    let Some(s) = load(&["imp_inf_rifleman"]) else { return };
    assert!(s.warnings.iter().any(|w| w.contains("extra class imp_inf_rifleman")), "{:?}", s.warnings);
    assert!(s.unit("imp_inf_rifleman").is_none());
}
