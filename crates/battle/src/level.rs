//! A battle map in the shooter: loading it from the install
//! ([`MapData::load`]) with its collision world and both teams' soldier
//! classes, the original unit numbers, and the [`MapPlugin`] that draws it.
//!
//! What the plugin does at startup: draws the map ([`crate::scenery`]) and
//! its lights, a light haze, and the sky that follows the camera. The
//! match itself ([`crate::game`]) plays on the map's
//! [`battle_sim::SceneWorld`], built here once.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use battle_scene::{BattleScene, UnitData};
use battle_sim::SceneWorld;
use bevy::pbr::{DistanceFog, FogFalloff};
use bevy::prelude::*;
use soldier::SoldierAsset;

use crate::atmosphere::Atmosphere;
use crate::camera::WorldCamera;
use crate::terrain::{TerrainMaterial, TerrainPlugin};
use crate::tuning::Tuning;

/// The side the player fights for.
pub const PLAYER_SIDE: &str = "imp";
/// The other side.
pub const ENEMY_SIDE: &str = "all";

/// Everything loaded for one map.
pub struct MapData {
    pub scene: Arc<BattleScene>,
    /// The static collision world of the match.
    pub world: Arc<SceneWorld>,
    pub atmosphere: Atmosphere,
    /// The player's soldier class (first-person arms and rifle, and the
    /// third-person rig of its team).
    pub player: Option<SoldierAsset>,
    /// The other team's soldier class.
    pub target: Option<SoldierAsset>,
    /// The game's map of the battlefield (`tat2_map`), for the HUD.
    pub minimap: Option<battle_scene::Texture>,
    /// Wall-clock load times.
    pub report: LoadReport,
}

/// How long loading took.
#[derive(Debug, Clone, Copy, Default)]
pub struct LoadReport {
    pub scene: Duration,
    pub soldiers: Duration,
    pub atmosphere: Duration,
    /// Building the collision world.
    pub world: Duration,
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
    /// A map that needs no install, for tests and the arena: its scene and
    /// collision world, a default desert light, no soldier assets.
    pub fn synthetic(scene: BattleScene) -> MapData {
        let t = Instant::now();
        let world = Arc::new(SceneWorld::build(&scene));
        let world_time = t.elapsed();
        let report = LoadReport { world: world_time, total: world_time, ..Default::default() };
        MapData {
            scene: Arc::new(scene),
            world,
            atmosphere: Atmosphere::default(),
            player: None,
            target: None,
            minimap: None,
            report,
        }
    }

    /// The loaded soldier asset of class `class`, if any.
    pub fn class_asset(&self, class: &str) -> Option<&SoldierAsset> {
        [&self.player, &self.target].into_iter().flatten().find(|a| a.class.eq_ignore_ascii_case(class))
    }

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
        let target_class = side_class(&scene, ENEMY_SIDE).unwrap_or_else(|| "all_inf_rifleman".into());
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
        let minimap = crate::minimap::load_texture(&world_file(&dir, &scene.map), &format!("{}_map", scene.map))
            .map_err(|e| warn!("no map texture: {e}"))
            .ok();
        let atmosphere_time = t.elapsed();
        let t = Instant::now();
        let world = Arc::new(SceneWorld::build(&scene));
        let report = LoadReport {
            scene: scene_time,
            soldiers,
            atmosphere: atmosphere_time,
            world: t.elapsed(),
            total: start.elapsed(),
        };
        Ok(MapData { scene: Arc::new(scene), world, atmosphere, player, target, minimap, report })
    }
}

/// The team that fights for `side` (by side key or team name).
pub fn side_team(scene: &BattleScene, side: &str) -> Option<i32> {
    let is = |s: &Option<String>| s.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(side));
    scene.teams.iter().find(|t| is(&t.side) || is(&t.name)).map(|t| t.id)
}

/// A scene heading (radians, 0 facing +Z, positive toward +X) as a view
/// yaw (degrees, 0 looking along -Z).
pub fn view_yaw_of_heading(heading: f32) -> f32 {
    (heading.to_degrees() + 180.0).rem_euclid(360.0)
}

/// The original numbers of a soldier class and its primary weapon, put
/// into the tuning: fire rate, clip, reload time, damage per hit, health,
/// run and strafe speed, jump height and eye heights; then the class's own
/// block from the tuning file (`classes`), which wins. Everything else
/// (sprint, ADS, bolt speed...) stays the tuning file's modern choice.
pub fn apply_unit_stats(t: &mut Tuning, unit: &UnitData) {
    battle_sim::classes::apply_unit(&mut t.movement, &mut t.weapon, &mut t.damage, &mut t.player, unit);
    // The class's own block wins, as in the match.
    if let Some(block) = t.classes.get(&unit.class).cloned() {
        battle_sim::classes::apply_class(&mut t.weapon, &mut t.damage, &mut t.player, &block);
    }
    *t = std::mem::take(t).sanitized();
}

/// The player's class numbers, re-applied whenever the tuning reloads.
#[derive(Resource, Debug, Clone)]
pub struct UnitStats(pub UnitData);

/// Draws the map and its lights.
pub struct MapPlugin {
    pub data: Arc<MapData>,
}

impl Plugin for MapPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Map(self.data.clone()))
            .insert_resource(ClearColor(Color::srgb(0.78, 0.7, 0.58)))
            .add_plugins(TerrainPlugin)
            .add_systems(Startup, (spawn_map, map_fog.after(crate::camera::spawn_rig)))
            .add_systems(Update, crate::scenery::follow_sky.after(crate::camera::update_camera));
        if let Some(unit) = self.data.player_unit() {
            app.insert_resource(UnitStats(unit.clone()));
        }
    }
}

/// Spawns the scenery and lights.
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
    let (bodies, bolts) = data.world.counts();
    info!(
        "map {}: {} instances ({} parts, {} meshes), spawned in {:.0} ms; loaded in {:.0} ms \
         (scene {:.0}, soldiers {:.0}, lights {:.0}, collision world {:.0}: {bodies} shapes stop bodies, \
         {bolts} stop bolts)",
        scene.mission,
        stats.instances,
        stats.parts,
        stats.meshes,
        t.elapsed().as_secs_f64() * 1000.0,
        data.report.total.as_secs_f64() * 1000.0,
        data.report.scene.as_secs_f64() * 1000.0,
        data.report.soldiers.as_secs_f64() * 1000.0,
        data.report.atmosphere.as_secs_f64() * 1000.0,
        data.report.world.as_secs_f64() * 1000.0,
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
    fn sides_classes_and_headings() {
        let scene = battle_scene::test_arena();
        assert_eq!(side_team(&scene, PLAYER_SIDE), Some(1));
        assert_eq!(side_class(&scene, ENEMY_SIDE).as_deref(), Some("all_inf_rifleman"));
        // A spawn facing +X is a view yaw looking along +X.
        let yaw = view_yaw_of_heading(std::f32::consts::FRAC_PI_2).to_radians();
        assert!(Vec3::new(-yaw.sin(), 0.0, -yaw.cos()).abs_diff_eq(Vec3::X, 1e-5));
        let data = MapData::synthetic(scene);
        assert!(data.world.counts().0 > 4);
        assert!(data.class_asset("imp_inf_rifleman").is_none());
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
        // The class block wins over the original damage and health.
        assert_eq!((w.damage_per_hit(), unit.soldier.health), (75.0, 400.0));
        assert_eq!((t.damage.base, t.damage.head), (75.0, 2.5));
        assert_eq!(t.player.health, 160.0);
        assert_eq!(t.weapon.spread.bloom_per_shot, 0.40);
        // Without a block: the original damage, the health scaled.
        let mut t = Tuning { classes: Default::default(), ..Tuning::default() };
        apply_unit_stats(&mut t, unit);
        assert_eq!((t.damage.base, t.player.health), (75.0, 160.0));
        assert_eq!(t.movement.sprint_speed, sprint, "sprint stays the tuning's");
        assert_eq!(t.bolt.speed, Tuning::default().bolt.speed);
    }

    #[test]
    fn world_file_path() {
        let p = world_file(Path::new("lvl"), "tat2");
        assert_eq!(p, Path::new("lvl").join("tat").join("tat2.lvl"));
    }
}
