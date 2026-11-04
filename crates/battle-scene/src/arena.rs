//! [`test_arena`]: a small synthetic map for tests and tools that run
//! without the install, and [`test_arena_cw`], the same map with the
//! Clone Wars sides.

use std::collections::BTreeMap;

use crate::geom;
use crate::units::{ConquestRules, OrdnanceStats, SoldierStats, Team, TeamClass, UnitData, WeaponStats};
use crate::{
    Barrier, BattleScene, Blocks, Collider, CommandPost, Heightfield, HintKind, HintNode, Mask, Material, MeshPart,
    Model, NavGraph, NavHub, NavLink, Owner, PlacedInstance, Pose, Region, RegionKind, Shape, SpawnPoint, TerrainLayer,
    TerrainRender, Volume, VolumeShape,
};

/// Half the arena's side, metres.
pub const ARENA_HALF: f32 = 32.0;

/// A 64 x 64 m flat arena with the scene's every kind of data:
///
/// - ground: a flat heightfield at y = 0 (2 m cells) and its render mesh;
/// - a crate, a large block, a long wall along z = +20 (soldiers and
///   bullets), a raised platform at (12, -12) with a 15 degree ramp up its
///   +Z side, and four invisible boundary walls that stop soldiers but not
///   bullets; each solid has a box model and a placed instance;
/// - two command posts: `cp1` (team 1) at (-20, 0, -20) and `cp2` (team 2)
///   at (20, 0, 8), each with a capture box and four spawn points facing the
///   centre;
/// - a 6-hub AI graph (both posts, the centre, the platform foot and top,
///   the wall; the platform hub is stored at y = 0 and settles on top)
///   and two cover hints by the block;
/// - teams 1 (`imp`) and 2 (`all`), 8 units and 50 tickets each, with one
///   class each: `imp_inf_rifleman` (the retail numbers: 400 HP, 7 m/s,
///   rifle 6 shots/s, 50 rounds, 60 damage bolts at 300 m/s) and
///   `all_inf_rifleman` (the same soldier, rifle 5 shots/s and 75 damage).
pub fn test_arena() -> BattleScene {
    let mut scene = BattleScene { mission: "test_arena".into(), map: "arena".into(), ..Default::default() };
    ground(&mut scene);

    let grey = [150, 140, 125, 255];
    let solids: [(&str, [f32; 3], [u8; 4], Pose); 4] = [
        ("crate", [0.5, 0.5, 0.5], grey, Pose::at([5.0, 0.5, 5.0])),
        ("block", [2.0, 1.5, 4.0], grey, Pose::at([-10.0, 1.5, 0.0])),
        ("wall", [15.0, 1.5, 0.25], grey, Pose::at([0.0, 1.5, 20.0])),
        ("platform", [3.0, 1.0, 3.0], grey, Pose::at([12.0, 1.0, -12.0])),
    ];
    for (name, half, colour, pose) in solids {
        add_box(&mut scene, name, half, colour, pose, Blocks::ALL, true);
    }
    add_box(&mut scene, "ramp", [1.5, 0.1, 0.0], grey, ramp_pose(), Blocks::ALL, true);
    // Invisible boundary walls: soldiers only, like the game's com_inv_col_*.
    let h = ARENA_HALF;
    let walls = [
        ("bound_n", [h, 4.0, 0.25], Pose::at([0.0, 4.0, h])),
        ("bound_s", [h, 4.0, 0.25], Pose::at([0.0, 4.0, -h])),
        ("bound_e", [0.25, 4.0, h], Pose::at([h, 4.0, 0.0])),
        ("bound_w", [0.25, 4.0, h], Pose::at([-h, 4.0, 0.0])),
    ];
    for (name, half, pose) in walls {
        add_box(&mut scene, name, half, [255, 255, 255, 0], pose, Blocks::SOLDIER, false);
    }

    let face_centre = |p: [f32; 3]| (-p[0]).atan2(-p[2]);
    let post = |name: &str, team: u32, at: [f32; 3]| {
        let spawns = [[-3.0, -3.0], [3.0, -3.0], [-3.0, 3.0], [3.0, 3.0]]
            .map(|[dx, dz]| {
                let p = [at[0] + dx, 0.0, at[2] + dz];
                SpawnPoint { position: p, stored_y: 0.0, yaw: face_centre(p) }
            })
            .to_vec();
        CommandPost {
            name: name.into(),
            class: "com_bldg_controlzone".into(),
            label: None,
            team,
            pose: geom::pose_from_yaw(face_centre(at), at),
            capture: Some(Volume {
                name: format!("{name}_capture"),
                shape: VolumeShape::Box { half_extents: [6.0, 4.0, 6.0] },
                pose: Pose::at([at[0], 2.0, at[2]]),
            }),
            control: None,
            spawns,
            instance: None,
            capture_time: None,
            neutralize_time: None,
            holo_model: None,
            team_icons: Vec::new(),
        }
    };
    scene.command_posts = vec![post("cp1", 1, [-20.0, 0.0, -20.0]), post("cp2", 2, [20.0, 0.0, 8.0])];
    for cp in &scene.command_posts {
        if let Some(v) = &cp.capture {
            scene.regions.push(Region {
                volume: v.clone(),
                kind: RegionKind::Capture,
                label: None,
                layer: "arena".into(),
            });
        }
    }
    scene.regions.push(Region {
        volume: Volume {
            name: "deathregion".into(),
            shape: VolumeShape::Box { half_extents: [40.0, 5.0, 40.0] },
            pose: Pose::at([0.0, -20.0, 0.0]),
        },
        kind: RegionKind::Death,
        label: None,
        layer: "arena".into(),
    });

    let hub = |name: &str, p: [f32; 3], r: f32| NavHub { name: name.into(), position: p, floor: p[1], radius: r };
    let link = |name: &str, from: usize, to: usize| NavLink {
        name: name.into(),
        from,
        to,
        classes: 1,
        one_way: false,
        jump: false,
        jet_jump: false,
    };
    scene.nav = NavGraph {
        hubs: vec![
            hub("cp1", [-20.0, 0.0, -20.0], 5.0),
            hub("centre", [0.0, 0.0, 0.0], 4.0),
            hub("cp2", [20.0, 0.0, 8.0], 5.0),
            hub("ramp_foot", [12.0, 0.0, 1.0], 2.5),
            hub("wall", [0.0, 0.0, 15.0], 3.0),
            // Stored at y = 0 like the retail roof hubs; settles on the platform top.
            hub("platform_top", [12.0, 0.0, -12.0], 2.0),
        ],
        links: vec![
            link("a", 0, 1),
            link("b", 1, 2),
            link("c", 1, 3),
            link("d", 1, 4),
            link("e", 4, 2),
            link("f", 3, 5),
        ],
    };
    scene.barriers.push(barrier("platform_back", [12.0, 0.0, -16.0], [3.5, 0.6]));
    scene.hints = vec![cover("cover_block_e", [-7.5, 0.0, 0.0], 0.0), cover("cover_block_w", [-12.5, 0.0, 0.0], 0.0)];

    scene.teams = vec![team(1, "imp", "imp_inf_rifleman"), team(2, "all", "all_inf_rifleman")];
    let mut units = BTreeMap::new();
    let imp_rifle = rifle("imp_weap_inf_rifle", 0.166, 60.0);
    let all_rifle = rifle("all_weap_inf_rifle", 0.2, 75.0);
    units.insert("imp_inf_rifleman".to_owned(), unit("imp_inf_rifleman", 1, imp_rifle));
    units.insert("all_inf_rifleman".to_owned(), unit("all_inf_rifleman", 2, all_rifle));
    scene.units = units;
    scene.conquest = ConquestRules::default();
    crate::load::settle(&mut scene);
    crate::load::compute_bounds(&mut scene);
    scene
}

/// [`test_arena`] with the Clone Wars sides, as `tat2c_con` loads them
/// with `cis_inf_marine` as an extra class: team 1 `rep` with
/// `rep_inf_ep3_rifleman` (the clone, DC-15A: 5 shots/s, 75 damage, blue
/// bolts) and team 2 `cis` with `cis_inf_rifleman` (the B2: wrist blaster,
/// 4 shots/s, 90 damage, skeleton `sbdroid`), plus the unit
/// `cis_inf_marine` (the B1: E-5, 5 shots/s, 75 damage, skeleton
/// `bdroid`), which the team's class list does not name. Every soldier
/// has the retail 400 HP and 7 m/s. Its mission name is
/// `test_arena_cw`; the geometry, posts and graph are the GCW arena's.
pub fn test_arena_cw() -> BattleScene {
    let mut scene = test_arena();
    scene.mission = "test_arena_cw".into();
    scene.teams = vec![team(1, "rep", "rep_inf_ep3_rifleman"), team(2, "cis", "cis_inf_rifleman")];
    let blue = Some([92, 136, 250, 100]);
    let red = Some([253, 43, 43, 100]);
    let dc15a = coloured(rifle("rep_weap_inf_rifle", 0.2, 75.0), "com_sfx_laser_blue", blue);
    let e5 = coloured(rifle("cis_weap_inf_rifle", 0.2, 75.0), "com_sfx_laser_red", red);
    let mut wrist = coloured(rifle("cis_weap_inf_wrist_blaster", 0.25, 90.0), "com_sfx_laser_red", red);
    wrist.label = "cannon".into();
    let droid = |class: &str, team: i32, gun: WeaponStats, skeleton: &str| {
        let mut u = unit(class, team, gun);
        u.soldier.skeleton = Some(skeleton.into());
        u
    };
    scene.units = BTreeMap::from([
        ("rep_inf_ep3_rifleman".to_owned(), unit("rep_inf_ep3_rifleman", 1, dc15a)),
        ("cis_inf_rifleman".to_owned(), droid("cis_inf_rifleman", 2, wrist, "sbdroid")),
        ("cis_inf_marine".to_owned(), droid("cis_inf_marine", 2, e5, "bdroid")),
    ]);
    scene
}

/// A gun whose bolts have a texture and a glow colour.
fn coloured(mut gun: WeaponStats, texture: &str, color: Option<[u8; 4]>) -> WeaponStats {
    if let Some(o) = &mut gun.ordnance {
        o.laser_texture = Some(texture.into());
        o.laser_color = color;
    }
    gun
}

/// The ramp: a 0.2 m thick slab rising 2 m over 7.5 m along -Z, from the
/// ground at z = -1.5 to the platform top at z = -9.
fn ramp_pose() -> Pose {
    let (run, rise) = (7.5f32, 2.0f32);
    let len = run.hypot(rise);
    let z = [0.0, rise / len, -run / len];
    let y = [0.0, run / len, rise / len];
    let x = geom::cross(y, z);
    let top = [12.0, rise / 2.0, -9.0 + run / 2.0];
    let centre = geom::sub(top, geom::scale(y, 0.1));
    Pose { rotation: std::array::from_fn(|i| [x[i], y[i], z[i]]), translation: centre }
}

/// Length of the ramp slab (its local Z extent).
fn ramp_half_length() -> f32 {
    7.5f32.hypot(2.0) / 2.0
}

fn add_box(
    scene: &mut BattleScene,
    name: &str,
    half: [f32; 3],
    colour: [u8; 4],
    pose: Pose,
    blocks: Blocks,
    visible: bool,
) {
    let half = if name == "ramp" { [half[0], half[1], ramp_half_length()] } else { half };
    let model_name = format!("arena_{name}");
    scene.render.models.insert(model_name.clone(), cuboid_model(&model_name, half, colour));
    let index = scene.render.instances.len();
    scene.render.instances.push(PlacedInstance {
        name: name.into(),
        class: if visible { "arena_prop".into() } else { "com_inv_col_arena".into() },
        layer: "arena".into(),
        pose,
        model: Some(model_name),
        visible,
        team: None,
    });
    let shape = Shape::Cuboid { half_extents: half };
    let aabb = geom::shape_aabb(&shape, &pose);
    let mut mask = Mask::NONE;
    if blocks.soldier {
        mask |= Mask::SOLDIER;
    }
    if blocks.bullet {
        mask |= Mask::ORDNANCE;
    }
    if blocks.vehicle {
        mask |= Mask::VEHICLE;
    }
    scene.colliders.push(Collider {
        shape,
        pose,
        mask,
        blocks,
        owner: Owner::Instance(index),
        name: name.into(),
        aabb,
    });
}

/// The flat ground: collider and render mesh.
fn ground(scene: &mut BattleScene) {
    let cell = 2.0f32;
    let n = (2.0 * ARENA_HALF / cell) as usize + 1;
    let hf = Heightfield {
        columns: n,
        rows: n,
        cell,
        min: [-ARENA_HALF, -ARENA_HALF],
        heights: vec![0.0; n * n],
        holes: vec![false; (n - 1) * (n - 1)],
    };
    let shape = Shape::HeightField(hf);
    let aabb = geom::shape_aabb(&shape, &Pose::IDENTITY);
    scene.colliders.push(Collider {
        shape,
        pose: Pose::IDENTITY,
        mask: Mask::ALL,
        blocks: Blocks::ALL,
        owner: Owner::Terrain,
        name: "terrain".into(),
        aabb,
    });
    let mut t = TerrainRender {
        layers: vec![TerrainLayer { name: "arena_sand".into(), texture: None, detail: None, scale: 8.0 }],
        ..Default::default()
    };
    for r in 0..n {
        for c in 0..n {
            let p = [-ARENA_HALF + c as f32 * cell, 0.0, -ARENA_HALF + r as f32 * cell];
            t.positions.push(p);
            t.normals.push([0.0, 1.0, 0.0]);
            t.uvs.push([c as f32 / (n - 1) as f32, r as f32 / (n - 1) as f32]);
            t.weights.push(255);
            t.light.push([255; 3]);
        }
    }
    for r in 0..n - 1 {
        for c in 0..n - 1 {
            let i = |c: usize, r: usize| (r * n + c) as u32;
            // Counter-clockwise seen from above (+Y): x right, z toward the viewer.
            t.indices.extend([i(c, r), i(c, r + 1), i(c + 1, r + 1), i(c, r), i(c + 1, r + 1), i(c + 1, r)]);
        }
    }
    scene.render.terrain = Some(t);
}

/// A box model with outward normals and counter-clockwise faces.
fn cuboid_model(name: &str, h: [f32; 3], colour: [u8; 4]) -> Model {
    let mut part = MeshPart {
        material: Material { color: colour, transparent: colour[3] < 255, ..Default::default() },
        ..Default::default()
    };
    // (normal axis, sign)
    for axis in 0..3 {
        for sign in [1.0f32, -1.0] {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let mut n = [0.0; 3];
            n[axis] = sign;
            let base = part.positions.len() as u32;
            for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let mut p = [0.0; 3];
                p[axis] = sign * h[axis];
                p[u] = a * h[u];
                p[v] = b * h[v];
                part.positions.push(p);
                part.normals.push(n);
                part.uvs.push([(a + 1.0) / 2.0, (b + 1.0) / 2.0]);
            }
            // u x v = axis, so (0, 1, 2) winds counter-clockwise seen from +axis.
            let quad = if sign > 0.0 { [0, 1, 2, 0, 2, 3] } else { [0, 2, 1, 0, 3, 2] };
            part.indices.extend(quad.map(|i| base + i));
        }
    }
    let bounds = [0.0, 0.0, 0.0, geom::length(h)];
    Model { name: name.into(), parts: vec![part], bounds }
}

fn barrier(name: &str, at: [f32; 3], half: [f32; 2]) -> Barrier {
    let corners = [[-half[0], -half[1]], [half[0], -half[1]], [half[0], half[1]], [-half[0], half[1]]]
        .map(|[x, z]| [at[0] + x, at[2] + z]);
    Barrier { name: name.into(), pose: Pose::at(at), half_extents: half, classes: 0x3f, corners }
}

fn cover(name: &str, at: [f32; 3], yaw: f32) -> HintNode {
    HintNode {
        name: name.into(),
        kind: HintKind::Cover,
        pose: geom::pose_from_yaw(yaw, at),
        radius: Some(1.5),
        mode: None,
        primary_stance: Some("crouch".into()),
        secondary_stance: None,
    }
}

fn team(id: i32, side: &str, class: &str) -> Team {
    Team {
        id,
        name: Some(side.into()),
        side: Some(side.into()),
        units: 8,
        tickets: 50,
        classes: vec![TeamClass { class: class.into(), min: 8, max: None, role: Some("soldier".into()) }],
        hero: None,
        friends: vec![],
        enemies: vec![3 - id],
        aggressiveness: None,
    }
}

fn unit(class: &str, team: i32, rifle: WeaponStats) -> UnitData {
    UnitData { class: class.into(), team, role: Some("soldier".into()), soldier: soldier(class), weapons: vec![rifle] }
}

/// The retail `com_inf_default` numbers.
fn soldier(class: &str) -> SoldierStats {
    let cs = |p: &str, f: [f32; 3]| (p.to_owned(), f);
    SoldierStats {
        class: class.into(),
        chain: vec![class.into(), "com_inf_default".into()],
        health: 400.0,
        shield: 0.0,
        run_speed: 7.0,
        strafe_speed: 5.25,
        turn_speed: 5.0,
        acceleration: 70.0,
        sprint_accelerate_time: 0.35,
        jump_height: 1.78,
        jump_forward_factor: 1.3,
        jump_strafe_factor: 1.0,
        roll_speed_factor: 1.5,
        control_speeds: vec![
            cs("stand", [1.0, 1.0, 1.0]),
            cs("crouch", [0.7, 0.6, 1.0]),
            cs("prone", [0.3, 0.2, 0.5]),
            cs("sprint", [1.5, 0.5, 0.35]),
            cs("jump", [0.03, 0.03, 0.35]),
            cs("roll", [0.02, 0.02, 0.35]),
        ],
        energy_max: 120.0,
        energy_restore: 10.0,
        energy_restore_idle: 15.0,
        energy_drain_sprint: 20.0,
        energy_min_sprint: 20.0,
        energy_cost_jump: 0.0,
        energy_cost_roll: 25.0,
        eye_stand: 1.8,
        eye_crouch: 1.3,
        eye_prone: 0.5,
        aim_value: 1.0,
        aim_stand: 100.0,
        aim_crouch: 140.0,
        aim_prone: 160.0,
        aim_special: 50.0,
        aim_strafe: 60.0,
        aim_move: 70.0,
        first_person_fov: 70.0,
        third_person_fov: 65.0,
        model: None,
        override_texture: None,
        first_person_model: None,
        first_person_lvl: None,
        skeleton: None,
        animation: None,
        ai_size_type: Some("SOLDIER".into()),
        defaulted: vec![],
    }
}

/// The retail `com_weap_inf_rifle` numbers with a fire rate and damage.
fn rifle(class: &str, shot_delay: f32, damage: f32) -> WeaponStats {
    WeaponStats {
        class: class.into(),
        label: "cannon".into(),
        chain: vec![class.into(), "com_weap_inf_rifle".into()],
        slot: 1,
        channel: 0,
        spare_clips: 5,
        offhand: false,
        model: None,
        high_res_model: None,
        fire_point: None,
        shot_delay,
        fire_rate: 1.0 / shot_delay,
        semi_auto: false,
        clip_size: 50,
        reload_time: 1.5,
        salvo_count: 1,
        shots_per_salvo: 1,
        salvo_delay: 0.0,
        heat_per_shot: 0.0,
        heat_recover_rate: 0.0,
        heat_threshold: 0.0,
        spread_pitch: 0.225,
        spread_yaw: 0.225,
        spread_per_shot: 0.75,
        spread_limit: 1.25,
        spread_recover_rate: 2.0,
        spread_threshold: 0.0,
        spread_stand_still: 0.0,
        spread_stand_move: 0.0,
        spread_crouch_still: 0.0,
        spread_crouch_move: 0.0,
        spread_prone_still: 0.0,
        spread_prone_move: 0.0,
        recoil_length_light: 0.1,
        recoil_strength_light: 1.0,
        recoil_decay_light: 0.0,
        recoil_length_heavy: 0.1,
        recoil_strength_heavy: 0.2,
        recoil_decay_heavy: 0.0,
        recoil_delay_heavy: 0.0,
        kick_strength: 0.0,
        kick_buildup: 0.0,
        kick_spread: 0.0,
        zoom_min: 2.5,
        zoom_max: 2.5,
        zoom_rate: 0.0,
        zoom_first_person: true,
        sniper_scope: false,
        min_range: 0.0,
        optimal_range: 24.0,
        max_range: 64.0,
        lock_on_range: 0.0,
        lock_time: 0.0,
        auto_aim_size: 0.0,
        ordnance: Some(OrdnanceStats {
            class: format!("{class}_ord"),
            label: "bolt".into(),
            velocity: 300.0,
            gravity: 0.0,
            lifespan: 0.8,
            range: 240.0,
            damage,
            person_scale: 1.0,
            droid_scale: 1.0,
            animal_scale: 1.0,
            vehicle_scale: 0.1,
            shield_scale: 1.0,
            building_scale: 1.0,
            rebound: 0.0,
            laser_texture: None,
            laser_color: None,
            laser_length: None,
            laser_width: None,
            light_color: None,
            light_radius: None,
            explosion: None,
            defaulted: vec![],
        }),
        secondary_ordnance: None,
        defaulted: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arena_is_consistent() {
        let s = test_arena();
        assert_eq!(s.command_posts.len(), 2);
        assert!(s.heightfield().is_some());
        assert_eq!(s.ground_height(3.0, -7.0), 0.0);
        // Every spawn is clear of every solid and inside its post's capture box.
        for cp in &s.command_posts {
            let cap = cp.capture.as_ref().unwrap();
            assert!(cap.contains(cp.pose.translation), "{}", cp.name);
            for sp in &cp.spawns {
                assert!(cap.contains(sp.position));
                for c in s.colliders.iter().filter(|c| c.blocks.soldier && c.owner != Owner::Terrain) {
                    assert!(!c.overlaps_capsule(sp.position, 0.4, 1.8, 0.3), "{} spawn vs {}", cp.name, c.name);
                }
            }
        }
        // Hubs have room to stand; the platform hub settled on the platform.
        for (i, h) in s.nav.hubs.iter().enumerate() {
            assert!(s.is_clear(s.nav.walk_point(i).unwrap(), 0.3, 1.8, 0.3), "{}", h.name);
        }
        let top = s.nav.hubs.iter().find(|h| h.name == "platform_top").unwrap();
        assert!((top.floor - 2.0).abs() < 1e-4, "{}", top.floor);
        assert_eq!(s.floors_at(12.0, -12.0), vec![0.0, 2.0]);
        let (t, i) = s.raycast([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], 100.0, Blocks::BULLET).unwrap();
        assert!((t - 19.75).abs() < 1e-4 && s.colliders[i].name == "wall", "{t} {}", s.colliders[i].name);
        // Bullets pass the invisible boundary; soldiers do not.
        let east = [1.0, 0.0, 0.0];
        assert!(s.raycast([20.0, 1.0, -25.0], east, 50.0, Blocks::BULLET).is_none());
        assert!(s.raycast([20.0, 1.0, -25.0], east, 50.0, Blocks::SOLDIER).is_some());
        // The ramp meets the ground at its foot and the platform top at its head.
        let ramp = s.colliders.iter().find(|c| c.name == "ramp").unwrap();
        let foot = ramp.pose.apply([0.0, 0.1, -ramp_half_length()]);
        let head = ramp.pose.apply([0.0, 0.1, ramp_half_length()]);
        assert!(foot[1].abs() < 1e-4 && (foot[2] + 1.5).abs() < 1e-4, "{foot:?}");
        assert!((head[1] - 2.0).abs() < 1e-4 && (head[2] + 9.0).abs() < 1e-4, "{head:?}");
        assert!(geom::is_rigid(&ramp.pose, 1e-4));
        // Boundary walls stop soldiers only.
        let bound = s.colliders.iter().find(|c| c.name == "bound_n").unwrap();
        assert!(bound.blocks.soldier && !bound.blocks.bullet);
        assert!(
            !s.render.instances[match bound.owner {
                Owner::Instance(i) => i,
                _ => unreachable!(),
            }]
            .visible
        );
        // Units.
        let imp = s.unit("IMP_INF_RIFLEMAN").unwrap();
        assert_eq!(imp.soldier.health, 400.0);
        assert!((imp.primary().unwrap().fire_rate - 6.02).abs() < 0.05);
        assert_eq!(s.unit("all_inf_rifleman").unwrap().primary().unwrap().damage_per_hit(), 75.0);
        assert_eq!(s.units_of_team(2).count(), 1);
        assert!(s.play_area.contains_point([0.0, 0.0, 0.0]));
        assert!(s.bounds.is_finite());
        assert_eq!(s.nav.neighbours(1).count(), 4);
        assert_eq!(s.nav.nearest_hub([19.0, 0.0, 9.0]), Some(2));
    }

    #[test]
    fn the_clone_wars_arena_is_the_same_map_with_rep_and_cis() {
        let (gcw, cw) = (test_arena(), test_arena_cw());
        assert_eq!(cw.mission, "test_arena_cw");
        assert_eq!(cw.colliders.len(), gcw.colliders.len());
        assert_eq!(cw.command_posts.len(), gcw.command_posts.len());
        assert_eq!(cw.nav.hubs.len(), gcw.nav.hubs.len());
        let sides: Vec<_> = cw.teams.iter().map(|t| t.side.clone().unwrap()).collect();
        assert_eq!(sides, ["rep", "cis"]);
        // The B1 is a unit of team 2 that the class list does not name.
        assert_eq!(cw.team(2).unwrap().classes.len(), 1);
        assert_eq!(cw.units_of_team(2).count(), 1);
        assert_eq!(cw.units.values().filter(|u| u.team == 2).count(), 2);
        let b1 = cw.unit("cis_inf_marine").unwrap();
        assert_eq!(b1.soldier.skeleton.as_deref(), Some("bdroid"));
        let b2 = cw.unit("cis_inf_rifleman").unwrap();
        assert_eq!(b2.primary().unwrap().damage_per_hit(), 90.0);
        assert!((b2.primary().unwrap().fire_rate - 4.0).abs() < 1e-4);
        // Bolts by ordnance: blue for the Republic, red for the CIS.
        let clone = cw.unit("rep_inf_ep3_rifleman").unwrap();
        assert_eq!(clone.bolt_look().unwrap().texture.as_deref(), Some("com_sfx_laser_blue"));
        assert_eq!(b1.bolt_look().unwrap().color, Some([253, 43, 43, 100]));
        assert_eq!(b2.bolt_look().unwrap().color, Some([253, 43, 43, 100]));
        // The GCW arena keeps its teams, units and colourless bolts.
        assert_eq!(gcw.mission, "test_arena");
        assert_eq!(gcw.teams[0].side.as_deref(), Some("imp"));
        assert!(gcw.unit("imp_inf_rifleman").unwrap().bolt_look().unwrap().color.is_none());
    }

    #[test]
    fn arena_models_face_outward() {
        let s = test_arena();
        for m in s.render.models.values() {
            for p in &m.parts {
                for t in p.indices.as_chunks::<3>().0 {
                    let [a, b, c] = t.map(|i| p.positions[i as usize]);
                    let n = geom::cross(geom::sub(b, a), geom::sub(c, a));
                    let centre = geom::scale(geom::add(geom::add(a, b), c), 1.0 / 3.0);
                    assert!(geom::dot(n, centre) > 0.0, "{}", m.name);
                }
            }
        }
        let t = s.render.terrain.as_ref().unwrap();
        let [a, b, c] = [0, 1, 2].map(|k| t.positions[t.indices[k] as usize]);
        assert!(geom::cross(geom::sub(b, a), geom::sub(c, a))[1] > 0.0);
    }
}
