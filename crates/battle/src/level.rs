//! A real battle map in the shooter: loading it from the install
//! ([`MapData::load`]), choosing spawns, kill zones, the original unit
//! numbers, and the [`MapPlugin`] that spawns everything.
//!
//! What the plugin does at startup:
//!
//! * draws the map ([`crate::scenery`]) and its lights,
//! * turns every collider into an avian static collider on the layers its
//!   [`battle_scene::Blocks`] ask for ([`crate::colliders`]),
//! * puts the player at an Empire command post spawn ([`team_spawns`]),
//!   cycling through them on every respawn,
//! * places the rebel targets ([`crate::bots`]), or capsule dummies when
//!   the rebel soldier did not load.
//!
//! Death regions and falling below the map kill the player ([`KillZones`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use avian3d::prelude::Collider as AvianCollider;
use battle_scene::{BattleScene, RegionKind, UnitData, Volume};
use bevy::pbr::{DistanceFog, FogFalloff};
use bevy::prelude::*;
use soldier::SoldierAsset;

use crate::atmosphere::Atmosphere;
use crate::camera::WorldCamera;
use crate::colliders::{blocks_of, shooter_colliders};
use crate::physics::static_collider;
use crate::player::PlayerSpawn;
use crate::terrain::{TerrainMaterial, TerrainPlugin};
use crate::tuning::Tuning;

/// The side the player fights for.
pub const PLAYER_SIDE: &str = "imp";
/// The side of the targets.
pub const TARGET_SIDE: &str = "all";
/// The player's capsule, for spawn checks (radius, height, step).
const SPAWN_BODY: (f32, f32, f32) = (0.35, 1.9, 0.45);

/// Everything loaded for one map.
pub struct MapData {
    pub scene: BattleScene,
    pub atmosphere: Atmosphere,
    /// The player's soldier class (first-person arms and rifle).
    pub player: Option<SoldierAsset>,
    /// The targets' soldier class.
    pub target: Option<SoldierAsset>,
    /// Wall-clock load times.
    pub report: LoadReport,
}

/// How long loading took.
#[derive(Debug, Clone, Copy, Default)]
pub struct LoadReport {
    pub scene: Duration,
    pub soldiers: Duration,
    pub atmosphere: Duration,
    pub total: Duration,
}

/// The loaded map, shared with systems.
#[derive(Resource, Clone)]
pub struct Map(pub Arc<MapData>);

/// The world file of a map: `<lvl_dir>/<first three letters>/<map>.lvl`.
pub fn world_file(lvl_dir: &Path, map: &str) -> PathBuf {
    let folder: String = map.chars().take(3).collect();
    lvl_dir.join(folder.to_ascii_lowercase()).join(format!("{}.lvl", map.to_ascii_lowercase()))
}

/// The first soldier class (`*_inf_*`) of the team fighting for `side`.
pub fn side_class(scene: &BattleScene, side: &str) -> Option<String> {
    let team = side_team(scene, side)?;
    scene
        .team(team)?
        .classes
        .iter()
        .map(|c| c.class.to_ascii_lowercase())
        .find(|c| c.contains("_inf_rifleman"))
        .or_else(|| scene.team(team)?.classes.first().map(|c| c.class.to_ascii_lowercase()))
}

impl MapData {
    /// The player's class numbers. `None` when the player's soldier did not
    /// load: then the tuning file's numbers are used, at start and after
    /// every reload alike.
    pub fn player_unit(&self) -> Option<&UnitData> {
        self.player.as_ref().and_then(|p| self.scene.unit(&p.class))
    }

    /// Loads mission `mission` from `lvl_dir` (the install's `_lvl_pc` when
    /// `None`): the battle scene, its lights and sky, and the two soldier
    /// classes, the soldiers on other threads.
    pub fn load(mission: &str, lvl_dir: Option<PathBuf>) -> Result<MapData, String> {
        let start = Instant::now();
        let dir = match lvl_dir {
            Some(d) => d,
            None => {
                let root = swbf_assets::install::find().ok_or_else(|| battle_scene::Error::NoInstall.to_string())?;
                swbf_assets::install::lvl_dir(&root)
            }
        };
        let t = Instant::now();
        let scene = battle_scene::load_battle(&dir, mission).map_err(|e| format!("loading {mission}: {e}"))?;
        let scene_time = t.elapsed();
        let player_class = side_class(&scene, PLAYER_SIDE).unwrap_or_else(|| "imp_inf_rifleman".into());
        let target_class = side_class(&scene, TARGET_SIDE).unwrap_or_else(|| "all_inf_rifleman".into());
        let t = Instant::now();
        let (player, target) = std::thread::scope(|s| {
            let load = |class: String| {
                let dir = dir.clone();
                s.spawn(move || soldier::load_soldier(&dir, &class).map_err(|e| format!("soldier {class}: {e}")))
            };
            let (a, b) = (load(player_class), load(target_class));
            let join = |h: std::thread::ScopedJoinHandle<'_, Result<SoldierAsset, String>>| {
                h.join().unwrap_or_else(|_| Err("soldier loader panicked".into())).map_err(|e| warn!("{e}")).ok()
            };
            (join(a), join(b))
        });
        let soldiers = t.elapsed();
        let t = Instant::now();
        let atmosphere = Atmosphere::load(&world_file(&dir, &scene.map)).unwrap_or_else(|e| {
            warn!("no light data ({e}); using a default desert noon");
            Atmosphere::default()
        });
        let report = LoadReport { scene: scene_time, soldiers, atmosphere: t.elapsed(), total: start.elapsed() };
        Ok(MapData { scene, atmosphere, player, target, report })
    }
}

/// The team that fights for `side` (by side key or team name).
pub fn side_team(scene: &BattleScene, side: &str) -> Option<i32> {
    let is = |s: &Option<String>| s.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(side));
    scene.teams.iter().find(|t| is(&t.side) || is(&t.name)).map(|t| t.id)
}

/// A scene heading (radians, 0 facing +Z, positive toward +X) as the
/// player's view yaw (degrees, 0 looking along -Z).
pub fn view_yaw_of_heading(heading: f32) -> f32 {
    (heading.to_degrees() + 180.0).rem_euclid(360.0)
}

/// The spawn points of every command post `team` starts with, where a
/// standing soldier fits, in post order.
pub fn team_spawns(scene: &BattleScene, team: i32) -> Vec<PlayerSpawn> {
    let (r, h, step) = SPAWN_BODY;
    scene
        .command_posts
        .iter()
        .filter(|cp| i64::from(cp.team) == i64::from(team))
        .flat_map(|cp| cp.spawns.iter())
        .filter(|s| s.position.iter().all(|v| v.is_finite()))
        // Lifted a little so the capsule clears the floor it stands on.
        .filter(|s| scene.is_clear([s.position[0], s.position[1] + 0.05, s.position[2]], r, h, step))
        .map(|s| PlayerSpawn { feet: Vec3::from(s.position) + Vec3::Y * 0.02, yaw: view_yaw_of_heading(s.yaw) })
        .collect()
}

/// Where the player spawns, taken in turn.
#[derive(Resource, Debug, Clone, Default)]
pub struct SpawnCycle {
    pub spawns: Vec<PlayerSpawn>,
    pub next: usize,
}

impl SpawnCycle {
    /// The next spawn, or `None` without spawns.
    pub fn take(&mut self) -> Option<PlayerSpawn> {
        if self.spawns.is_empty() {
            return None;
        }
        let s = self.spawns[self.next % self.spawns.len()];
        self.next = (self.next + 1) % self.spawns.len();
        Some(s)
    }
}

/// Places that kill the player: death regions and the void under the map.
#[derive(Resource, Debug, Clone, Default)]
pub struct KillZones {
    pub volumes: Vec<Volume>,
    /// Feet below this height die.
    pub floor: f32,
}

impl KillZones {
    pub fn from_scene(scene: &BattleScene) -> KillZones {
        let volumes = scene.regions.iter().filter(|r| r.kind == RegionKind::Death).map(|r| r.volume.clone()).collect();
        let floor = if scene.bounds.is_empty() { -100.0 } else { scene.bounds.min[1] - 20.0 };
        KillZones { volumes, floor }
    }

    /// True when feet at `p` are in a kill zone.
    pub fn kills(&self, p: Vec3) -> bool {
        p.y < self.floor || self.volumes.iter().any(|v| v.contains(p.to_array()))
    }
}

/// The original numbers of a soldier class and its primary weapon, put
/// into the tuning: fire rate, clip, reload time, damage per hit, health,
/// run and strafe speed, jump height and eye heights. Everything else
/// (sprint, ADS, recoil, spread, bolt speed...) stays the tuning file's
/// modern choice.
pub fn apply_unit_stats(t: &mut Tuning, unit: &UnitData) {
    let s = &unit.soldier;
    let ok = |v: f32| v.is_finite() && v > 0.0;
    if let Some(w) = unit.primary() {
        if ok(w.fire_rate) {
            t.weapon.rounds_per_second = w.fire_rate;
        }
        if w.clip_size > 0 {
            t.weapon.clip = w.clip_size as u32;
        }
        if ok(w.reload_time) {
            let empty = t.weapon.empty_reload_time / t.weapon.reload_time.max(1e-3);
            t.weapon.reload_time = w.reload_time;
            t.weapon.empty_reload_time = w.reload_time * empty;
        }
        if ok(w.damage_per_hit()) {
            t.damage.base = w.damage_per_hit();
        }
    }
    if ok(s.health) {
        t.player.health = s.health;
    }
    if ok(s.run_speed) {
        t.movement.run_speed = s.run_speed;
    }
    if ok(s.strafe_speed) {
        t.movement.strafe_speed = s.strafe_speed;
    }
    if ok(s.jump_height) {
        t.movement.jump_height = s.jump_height;
    }
    if ok(s.eye_stand) && ok(s.eye_crouch) {
        t.movement.eye_stand = s.eye_stand;
        t.movement.eye_crouch = s.eye_crouch;
    }
    *t = std::mem::take(t).sanitized();
}

/// The player's class numbers, re-applied whenever the tuning reloads.
#[derive(Resource, Debug, Clone)]
pub struct UnitStats(pub UnitData);

/// Draws the map, makes its colliders, places the player and the targets.
pub struct MapPlugin {
    pub data: Arc<MapData>,
}

impl Plugin for MapPlugin {
    fn build(&self, app: &mut App) {
        let scene = &self.data.scene;
        let team = side_team(scene, PLAYER_SIDE).unwrap_or(1);
        let mut cycle = SpawnCycle { spawns: team_spawns(scene, team), next: 0 };
        let first = cycle.take().unwrap_or_else(|| {
            warn!("no clear spawn for team {team}; starting at the map centre");
            let c = scene.play_area.center();
            PlayerSpawn { feet: Vec3::new(c[0], scene.ground_height(c[0], c[2]) + 0.5, c[2]), yaw: 0.0 }
        });
        info!("player spawns at {:.1} facing {:.0} ({} spawns)", first.feet, first.yaw, cycle.spawns.len());
        app.insert_resource(Map(self.data.clone()))
            .insert_resource(first)
            .insert_resource(cycle)
            .insert_resource(KillZones::from_scene(scene))
            .insert_resource(ClearColor(Color::srgb(0.78, 0.7, 0.58)))
            .add_plugins(TerrainPlugin)
            .add_systems(Startup, (spawn_map, map_fog.after(crate::camera::spawn_rig)))
            .add_systems(Update, crate::scenery::follow_sky.after(crate::camera::update_camera));
        if let Some(unit) = self.data.player_unit() {
            app.insert_resource(UnitStats(unit.clone()));
        }
        crate::bots::add_targets(app, &self.data);
    }
}

/// Spawns the scenery, lights and colliders.
fn spawn_map(
    mut commands: Commands,
    map: Res<Map>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut terrain: ResMut<Assets<TerrainMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let t = Instant::now();
    let data = &map.0;
    let scene = &data.scene;
    let stats = crate::scenery::spawn_scenery(
        &mut commands,
        &scene.render,
        scene.heightfield().map(|h| h.columns),
        &data.atmosphere,
        &mut meshes,
        &mut materials,
        &mut terrain,
        &mut images,
    );
    crate::scenery::spawn_lights(&mut commands, &data.atmosphere);
    let mut colliders = 0;
    for (c, shape, rot, pos) in shooter_colliders(scene) {
        let b = blocks_of(c);
        commands.spawn((
            Name::new(format!("collider {}", c.name)),
            Transform::from_translation(pos).with_rotation(rot),
            static_collider(AvianCollider::from(shape), b.bodies, b.bolts),
        ));
        colliders += 1;
    }
    info!(
        "map {}: {} instances ({} parts, {} meshes), {} colliders, spawned in {:.0} ms; loaded in {:.0} ms \
         (scene {:.0}, soldiers {:.0}, lights {:.0})",
        scene.mission,
        stats.instances,
        stats.parts,
        stats.meshes,
        colliders,
        t.elapsed().as_secs_f64() * 1000.0,
        data.report.total.as_secs_f64() * 1000.0,
        data.report.scene.as_secs_f64() * 1000.0,
        data.report.soldiers.as_secs_f64() * 1000.0,
        data.report.atmosphere.as_secs_f64() * 1000.0,
    );
}

/// A light desert haze instead of the arena's blue fog (the game has no
/// fog on tat2; this only softens the far buildings).
fn map_fog(mut cams: Query<&mut DistanceFog, With<WorldCamera>>) {
    for mut fog in &mut cams {
        fog.color = Color::srgb(0.8, 0.72, 0.6);
        fog.falloff = FogFalloff::from_visibility_colors(7000.0, Color::srgb(0.72, 0.66, 0.56), Color::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empire_spawns_come_from_its_posts_and_face_their_heading() {
        let scene = battle_scene::test_arena();
        let team = side_team(&scene, PLAYER_SIDE).expect("the arena has an imperial team");
        assert_eq!(team, 1);
        let spawns = team_spawns(&scene, team);
        assert_eq!(spawns.len(), 4, "cp1's four spawns");
        let cp = &scene.command_posts[0];
        for (s, p) in spawns.iter().zip(&cp.spawns) {
            assert!((s.feet.x - p.position[0]).abs() < 1e-4 && (s.feet.z - p.position[2]).abs() < 1e-4);
            // The view looks where the spawn faces.
            let yaw = s.yaw.to_radians();
            let view = Vec3::new(-yaw.sin(), 0.0, -yaw.cos());
            let facing = Vec3::new(p.yaw.sin(), 0.0, p.yaw.cos());
            assert!(view.abs_diff_eq(facing, 1e-4), "{view} vs {facing}");
        }
        let mut cycle = SpawnCycle { spawns, next: 0 };
        let order: Vec<Vec3> = (0..5).map(|_| cycle.take().unwrap().feet).collect();
        assert_eq!(order[0], order[4], "the cycle wraps");
        assert_ne!(order[0], order[1]);
        assert!(SpawnCycle::default().take().is_none());
        assert_eq!(side_class(&scene, TARGET_SIDE).as_deref(), Some("all_inf_rifleman"));
    }

    #[test]
    fn a_blocked_spawn_is_skipped() {
        let mut scene = battle_scene::test_arena();
        let p = scene.command_posts[0].spawns[0].position;
        let shape = battle_scene::Shape::Cuboid { half_extents: [1.0, 1.0, 1.0] };
        let pose = battle_scene::Pose::at([p[0], 1.0, p[2]]);
        let aabb = battle_scene::geom::shape_aabb(&shape, &pose);
        scene.colliders.push(battle_scene::Collider {
            shape,
            pose,
            mask: battle_scene::Mask::ALL,
            blocks: battle_scene::Blocks::ALL,
            owner: battle_scene::Owner::Arena,
            name: "crate".into(),
            aabb,
        });
        assert_eq!(team_spawns(&scene, 1).len(), 3);
    }

    #[test]
    fn kill_zones() {
        let scene = battle_scene::test_arena();
        let k = KillZones::from_scene(&scene);
        assert_eq!(k.volumes.len(), 1);
        assert!(k.kills(Vec3::new(0.0, -20.0, 0.0)), "inside the death region");
        assert!(!k.kills(Vec3::new(0.0, 0.0, 0.0)));
        assert!(k.kills(Vec3::new(500.0, k.floor - 1.0, 500.0)), "under the map");
    }

    #[test]
    fn unit_stats_set_the_original_numbers_and_keep_modern_ones() {
        let scene = battle_scene::test_arena();
        let unit = scene.unit("all_inf_rifleman").unwrap();
        let mut t = Tuning::default();
        let sprint = t.movement.sprint_speed;
        apply_unit_stats(&mut t, unit);
        let w = unit.primary().unwrap();
        assert!((t.weapon.rounds_per_second - w.fire_rate).abs() < 1e-4);
        assert_eq!(t.damage.base, w.damage_per_hit());
        assert_eq!(t.player.health, unit.soldier.health);
        assert_eq!(t.movement.sprint_speed, sprint, "sprint stays the tuning's");
        assert_eq!(t.bolt.speed, Tuning::default().bolt.speed);
    }

    #[test]
    fn world_file_path() {
        let p = world_file(Path::new("lvl"), "tat2");
        assert_eq!(p, Path::new("lvl").join("tat").join("tat2.lvl"));
    }
}
