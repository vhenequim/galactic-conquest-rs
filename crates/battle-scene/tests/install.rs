//! Mos Eisley conquest (`tat2g_con`) loaded from the player's install and
//! checked. Skipped (passes with a note) when no install is found.

use std::time::Instant;

use battle_scene::{BattleScene, Blocks, LoadOptions, Owner, RegionKind, Shape, check, geom};

fn load(options: &LoadOptions) -> Option<BattleScene> {
    let Some(root) = swbf_assets::install::find() else {
        eprintln!("no Battlefront II install found; skipping");
        return None;
    };
    let dir = swbf_assets::install::lvl_dir(&root);
    let start = Instant::now();
    let scene = battle_scene::load_battle_with(&dir, "tat2g_con", options).expect("tat2g_con loads");
    let t = start.elapsed();
    eprintln!("tat2g_con loaded in {:.3} s (render {}): {:?}", t.as_secs_f64(), options.render, scene.timings);
    // Generous enough for a debug build; a release build takes about 0.1 s.
    assert!(t.as_secs_f64() < 60.0, "load took {t:?}");
    Some(scene)
}

#[test]
fn tat2_conquest_loads_and_passes_the_checks() {
    let Some(s) = load(&LoadOptions::default()) else { return };
    assert_eq!(s.map, "tat2");

    // The conquest view: the four top-level layers plus tat2_con and tat2_turrets.
    assert_eq!(s.render.instances.len(), 733);
    assert_eq!(s.barriers.len(), 644);
    assert_eq!(s.nav.hubs.len(), 200);
    assert_eq!(s.nav.links.len(), 242);
    assert_eq!(s.hints.len(), 316);
    assert_eq!(s.hints.iter().filter(|h| h.kind == battle_scene::HintKind::Cover).count(), 249);
    let names: Vec<&str> = s.command_posts.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["cp1", "cp2", "cp3", "cp6", "cp7", "cp8"]);
    assert_eq!(s.other_posts.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["jawa_cp"]);
    for cp in &s.command_posts {
        assert!(matches!(cp.team, 1 | 2), "{} team {}", cp.name, cp.team);
        assert!(cp.spawns.len() >= 9, "{} has {} spawns", cp.name, cp.spawns.len());
        assert!(cp.instance.is_some(), "{} has no instance", cp.name);
        // com_bldg_controlzone: CaptureTime 10, NeutralizeTime~ 12, and the
        // team icons its hologram shows (com_holo_controlzone names no model).
        assert_eq!((cp.capture_time, cp.neutralize_time), (Some(10.0), Some(12.0)), "{}", cp.name);
        assert_eq!(cp.holo_model, None, "{}", cp.name);
        let icon = |side: &str| cp.team_icons.iter().find(|i| i.side == side).map(|i| i.model.as_str());
        assert_eq!((icon("empire"), icon("alliance")), (Some("com_icon_imperial"), Some("com_icon_alliance")));
        for i in &cp.team_icons {
            assert!(s.render.models.contains_key(&i.model), "icon model {} loaded", i.model);
        }
    }
    assert_eq!(s.regions.iter().filter(|r| r.kind == RegionKind::Capture).count(), 6);

    // Render data.
    let terrain = s.render.terrain.as_ref().expect("terrain mesh");
    assert_eq!(terrain.weights.len(), terrain.positions.len() * terrain.layers.len());
    assert!(terrain.layers.iter().filter(|l| !l.name.is_empty()).all(|l| l.texture.is_some()));
    assert!(s.render.sky.iter().any(|m| m == "tat2_sky_dome"));
    let drawn = s.render.instances.iter().filter(|i| i.model.is_some()).count();
    assert!(drawn >= 700, "{drawn} instances with a model");
    assert!(s.render.models.len() >= 50 && s.render.textures.len() >= 50);
    for m in s.render.models.values() {
        for p in &m.parts {
            assert!(p.indices.iter().all(|&i| (i as usize) < p.positions.len()), "{}", m.name);
            if let Some(t) = &p.material.texture {
                assert!(s.render.textures.contains_key(t), "{} names {t}", m.name);
            }
        }
    }
    for t in s.render.textures.values() {
        assert_eq!(t.rgba.len(), (t.width * t.height * 4) as usize);
    }

    // Colliders: the ground first, every shape finite, mesh bulk and the
    // invisible walls that stop soldiers but not bullets.
    assert!(matches!(s.colliders[0].shape, Shape::HeightField(_)));
    assert!(s.colliders.len() > 1500, "{} colliders", s.colliders.len());
    let meshes = s.colliders.iter().filter(|c| matches!(c.shape, Shape::TriMesh { .. })).count();
    assert!(meshes > 400, "{meshes} meshes");
    let inv: Vec<_> = s
        .colliders
        .iter()
        .filter(|c| matches!(c.owner, Owner::Instance(i) if s.render.instances[i].class.starts_with("com_inv_col")))
        .collect();
    assert!(!inv.is_empty());
    assert!(inv.iter().all(|c| c.blocks.soldier && !c.blocks.bullet), "OrdnanceCollision = none is merged");
    for c in &s.colliders {
        assert!(geom::is_rigid(&c.pose, 1e-3), "{} pose {:?}", c.name, c.pose);
    }
    // A bolt fired along a street hits something within the town.
    let hit = s.raycast([-118.0, 1.2, 30.0], [0.0, 0.0, 1.0], 300.0, Blocks::BULLET);
    assert!(hit.is_some_and(|(t, _)| t < 150.0), "{hit:?}");

    // Units.
    let rifleman = s.unit("imp_inf_rifleman").expect("imp rifleman");
    assert_eq!(rifleman.team, 1);
    assert_eq!(rifleman.soldier.health, 400.0);
    assert_eq!(rifleman.soldier.run_speed, 7.0);
    assert_eq!(rifleman.soldier.strafe_speed, 5.25);
    assert_eq!(rifleman.soldier.jump_height, 1.78);
    assert_eq!([rifleman.soldier.eye_stand, rifleman.soldier.eye_crouch, rifleman.soldier.eye_prone], [1.8, 1.3, 0.5]);
    assert_eq!(rifleman.soldier.first_person_model.as_deref(), Some("imp_1st_stormtrooper"));
    let rifle = rifleman.primary().expect("rifle");
    assert_eq!(rifle.class, "imp_weap_inf_rifle");
    assert!((rifle.fire_rate - 6.0).abs() < 0.1, "{}", rifle.fire_rate);
    assert_eq!(rifle.clip_size, 50);
    assert_eq!(rifle.reload_time, 1.5);
    assert_eq!(
        [rifle.spread_yaw, rifle.spread_per_shot, rifle.spread_limit, rifle.spread_recover_rate],
        [0.225, 0.75, 1.25, 2.0]
    );
    assert_eq!(rifle.zoom_max, 2.5);
    let bolt = rifle.ordnance.as_ref().expect("bolt");
    assert_eq!((bolt.velocity, bolt.damage), (300.0, 60.0));
    let all_rifle = s.unit("all_inf_rifleman").and_then(|u| u.primary()).expect("rebel rifle");
    assert_eq!((all_rifle.fire_rate, all_rifle.damage_per_hit()), (5.0, 75.0));
    assert_eq!(s.units_of_team(1).count(), 7);
    let t1 = s.team(1).expect("team 1");
    assert_eq!((t1.units, t1.tickets), (28, 150));
    assert_eq!(s.conquest.attacking_team, 1);
    assert!((s.conquest.bleed_rate - 1.0 / 3.0).abs() < 1e-6);
    assert_eq!(s.conquest.defeat_timer_seconds, 20.0);

    // The scene checks: spawns clear and above ground, hubs clear, posts in
    // their capture regions, colliders sane.
    let report = check::check(&s);
    assert!(report.ok(), "{:#?}", report.problems());
    assert_eq!(report.spawn_points, 64);
    // Every spawn point is inside the play area and within 2 m of its post's floor.
    for cp in &s.command_posts {
        for sp in &cp.spawns {
            assert!(s.play_area.contains_point([sp.position[0], s.play_area.min[1], sp.position[2]]));
            assert!(sp.position[1] - sp.stored_y < 0.61);
        }
    }
}

#[test]
fn headless_load_has_the_same_colliders() {
    let Some(full) = load(&LoadOptions::default()) else { return };
    let Some(headless) = load(&LoadOptions { render: false, textures: false }) else { return };
    assert!(headless.render.models.is_empty() && headless.render.terrain.is_none());
    assert_eq!(headless.colliders.len(), full.colliders.len());
    assert_eq!(headless.render.instances.len(), full.render.instances.len());
    assert_eq!(check::check(&headless), check::check(&full));
    // The post class numbers do not need render data.
    for (a, b) in headless.command_posts.iter().zip(&full.command_posts) {
        assert_eq!(
            (a.capture_time, a.neutralize_time, &a.team_icons),
            (b.capture_time, b.neutralize_time, &b.team_icons)
        );
    }
}
