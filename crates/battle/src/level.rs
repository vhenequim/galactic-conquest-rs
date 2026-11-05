//! A battle map in the shooter: loading it from the install
//! ([`MapData::load`]) with its collision world and both teams' soldier
//! classes, the original unit numbers, and the [`MapPlugin`] that draws it.
//!
//! What the plugin does at startup: draws the map ([`crate::scenery`]) and
//! its lights, a light haze, and the sky that follows the camera. The
//! match itself ([`crate::game`]) plays on the map's
//! [`battle_sim::SceneWorld`], built here once.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use battle_scene::{BattleScene, UnitData};
use battle_sim::{Era, SceneWorld};
use bevy::pbr::{DistanceFog, FogFalloff};
use bevy::prelude::*;
use soldier::SoldierAsset;

use crate::atmosphere::Atmosphere;
use crate::camera::WorldCamera;
use crate::era::EraPick;
use crate::terrain::{TerrainMaterial, TerrainPlugin};
use crate::tuning::Tuning;

/// The side the player fights for when no era says (the GCW's Empire).
pub const PLAYER_SIDE: &str = "imp";
/// The other side when no era says.
pub const ENEMY_SIDE: &str = "all";

/// The side the human plays: the era's player side, else [`PLAYER_SIDE`].
pub fn player_side(era: Option<&Era>) -> String {
    era.map_or_else(|| PLAYER_SIDE.to_owned(), |e| e.player_side.to_ascii_lowercase())
}

/// The other side: the era's side that is not the player's, else
/// [`ENEMY_SIDE`].
pub fn enemy_side(era: Option<&Era>) -> String {
    let player = player_side(era);
    era.and_then(|e| e.sides.keys().find(|k| !k.eq_ignore_ascii_case(&player)).map(|k| k.to_ascii_lowercase()))
        .unwrap_or_else(|| ENEMY_SIDE.to_owned())
}

/// Everything loaded for one map.
pub struct MapData {
    pub scene: Arc<BattleScene>,
    /// The static collision world of the match.
    pub world: Arc<SceneWorld>,
    pub atmosphere: Atmosphere,
    /// The era the match plays ([`crate::era`]); `None`: today's code path
    /// (`MatchSetup::from_scene`).
    pub era: Option<Era>,
    /// Every soldier class that loaded, by lowercase class name: the
    /// era's rosters (the Clone Wars: the clone, the B1 and the B2), else
    /// the player's and the other side's riflemen.
    pub class_assets: BTreeMap<String, SoldierAsset>,
    /// The class the human plays (its first-person arms and rifle, and
    /// the original numbers the tuning takes).
    pub player_class: String,
    /// The droids' wrecks (chunks and explosion) by class.
    pub wrecks: BTreeMap<String, Arc<battle_scene::Wreck>>,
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

/// The classes a map loads and the one the human plays: with an era,
/// every class of its rosters (player side first) and the player side's
/// main class; without one, the first rifleman of the player's side
/// (`imp_inf_rifleman` when it has none) and of the other side.
pub fn classes_to_load(scene: &BattleScene, era: Option<&Era>) -> (Vec<String>, String) {
    let Some(era) = era else {
        let player = side_class(scene, PLAYER_SIDE).unwrap_or_else(|| "imp_inf_rifleman".into());
        let target = side_class(scene, ENEMY_SIDE).unwrap_or_else(|| "all_inf_rifleman".into());
        return (vec![player.clone(), target], player);
    };
    let (mine, other) = (player_side(Some(era)), enemy_side(Some(era)));
    let main = |side: &str| era.side(side).and_then(|s| s.main_class()).map(str::to_ascii_lowercase);
    // Last, the side's rifleman by the game's naming (`rep_inf_rifleman`),
    // never another era's class.
    let player = main(&mine).or_else(|| side_class(scene, &mine)).unwrap_or_else(|| format!("{mine}_inf_rifleman"));
    let mut classes = vec![player.clone()];
    let sides = [mine.as_str(), other.as_str()];
    let rest = era.sides.keys().filter(|k| !sides.contains(&k.as_str())).map(String::as_str);
    for side in sides.into_iter().chain(rest) {
        for r in era.side(side).map(|s| s.roster.as_slice()).unwrap_or_default() {
            let c = r.0.to_ascii_lowercase();
            if !classes.contains(&c) {
                classes.push(c);
            }
        }
    }
    (classes, player)
}

/// Loads one soldier class (equal hitboxes exactly as before eras, or
/// fitted to its model) and, for a droid, its wreck.
fn load_class(
    dir: &Path,
    class: &str,
    settings: &soldier::LoadSettings,
) -> (Result<SoldierAsset, String>, Option<battle_scene::Wreck>) {
    let asset = if settings.hitboxes == soldier::HitboxRule::Equal {
        soldier::load_soldier(dir, class)
    } else {
        soldier::load_soldier_with(dir, class, settings)
    };
    let asset = asset.map_err(|e| format!("soldier {class}: {e}"));
    let wreck = match &asset {
        Ok(a) if crate::wrecks::is_droid(a) => battle_scene::load_wreck(dir, class)
            .map_err(|e| warn!("wreck of {class}: {e}"))
            .ok()
            .filter(|w| !w.chunks.is_empty()),
        _ => None,
    };
    (asset, wreck)
}

impl MapData {
    /// A map that needs no install, for tests and the arena: its scene and
    /// collision world, a default desert light, no soldier assets.
    pub fn synthetic(scene: BattleScene) -> MapData {
        let t = Instant::now();
        let world = Arc::new(SceneWorld::build(&scene));
        let world_time = t.elapsed();
        let report = LoadReport { world: world_time, total: world_time, ..Default::default() };
        let player_class = classes_to_load(&scene, None).1;
        MapData {
            scene: Arc::new(scene),
            world,
            atmosphere: Atmosphere::default(),
            era: None,
            class_assets: BTreeMap::new(),
            player_class,
            wrecks: BTreeMap::new(),
            minimap: None,
            report,
        }
    }

    /// The same map played in `era` when its sides are the scene's (the
    /// Clone Wars arena); the human plays the era's main class.
    pub fn with_era(mut self, era: Option<Era>) -> MapData {
        self.era = era.filter(|e| e.fits(&self.scene));
        self.player_class = classes_to_load(&self.scene, self.era.as_ref()).1;
        self
    }

    /// The loaded soldier asset of class `class`, if any.
    pub fn class_asset(&self, class: &str) -> Option<&SoldierAsset> {
        self.class_assets.get(&class.to_ascii_lowercase())
    }

    /// The human's class asset (first-person arms and rifle), if it loaded.
    pub fn player(&self) -> Option<&SoldierAsset> {
        self.class_asset(&self.player_class)
    }

    /// Whether following a soldier shows its first-person arms and rifle:
    /// in an era other than the GCW (the Clone Wars). The GCW, and the
    /// path with no era, keep master's follow view, with no view model.
    pub fn follow_arms(&self) -> bool {
        let gcw = Era::named("gcw").map(|e| e.name);
        self.era.as_ref().is_some_and(|e| Some(&e.name) != gcw.as_ref())
    }

    /// The player's class numbers. `None` when the player's soldier did not
    /// load: then the tuning file's numbers are used, at start and after
    /// every reload alike.
    pub fn player_unit(&self) -> Option<&UnitData> {
        self.player().and_then(|p| self.scene.unit(&p.class))
    }

    /// Loads mission `mission` from `lvl_dir` (the install's `_lvl_pc` when
    /// `None`) in the mission's own era ([`EraPick::FromMission`]:
    /// `tat2g_con` is the GCW, `tat2c_con` the Clone Wars).
    pub fn load(mission: &str, lvl_dir: Option<PathBuf>) -> Result<MapData, String> {
        MapData::load_with(mission, lvl_dir, &EraPick::FromMission)
    }

    /// Loads mission `mission` in the era `pick` gives: the battle scene
    /// (with the era's extra classes, such as the B1, when it has any;
    /// otherwise exactly as before eras), its lights and sky, every soldier
    /// class on its own thread (hitboxes fitted to each model when the era
    /// says so, else equal) and the droids' wrecks.
    pub fn load_with(mission: &str, lvl_dir: Option<PathBuf>, pick: &EraPick) -> Result<MapData, String> {
        let start = Instant::now();
        let dir = match lvl_dir {
            Some(d) => d,
            None => {
                let root = swbf_assets::install::find().ok_or_else(|| battle_scene::Error::NoInstall.to_string())?;
                swbf_assets::install::lvl_dir(&root)
            }
        };
        let t = Instant::now();
        let planned = pick.before_load(mission);
        let extra: Vec<&str> = planned.as_ref().map(|e| e.extra_classes()).unwrap_or_default();
        let scene = if extra.is_empty() {
            battle_scene::load_battle(&dir, mission)
        } else {
            battle_scene::load_battle_with_classes(&dir, mission, &battle_scene::LoadOptions::default(), &extra)
        }
        .map_err(|e| format!("loading {mission}: {e}"))?;
        let era = pick.settle(&scene);
        if let Some(e) = &era
            && !e.extra_classes().is_empty()
            && Some(e.extra_classes()) != planned.as_ref().map(|p| p.extra_classes())
        {
            warn!("{mission} plays the {} without its extra classes", e.name);
        }
        let scene_time = t.elapsed();
        let (classes, player_class) = classes_to_load(&scene, era.as_ref());
        let hitboxes = if crate::era::model_hitboxes(era.as_ref()) {
            soldier::HitboxRule::Model
        } else {
            soldier::HitboxRule::Equal
        };
        let settings = soldier::LoadSettings { hitboxes };
        let t = Instant::now();
        let mut class_assets = BTreeMap::new();
        let mut wrecks = BTreeMap::new();
        std::thread::scope(|s| {
            let handles: Vec<_> = classes
                .iter()
                .map(|class| {
                    let (dir, settings) = (&dir, &settings);
                    (class, s.spawn(move || load_class(dir, class, settings)))
                })
                .collect();
            for (class, h) in handles {
                match h.join() {
                    Ok((Ok(a), wreck)) => {
                        if let Some(w) = wreck {
                            wrecks.insert(class.clone(), Arc::new(w));
                        }
                        class_assets.insert(class.clone(), a);
                    }
                    Ok((Err(e), _)) => warn!("{e}"),
                    Err(_) => warn!("soldier loader panicked"),
                }
            }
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
        Ok(MapData {
            scene: Arc::new(scene),
            world,
            atmosphere,
            era,
            class_assets,
            player_class,
            wrecks,
            minimap,
            report,
        })
    }
}

// The team that fights for `side` (by side key or team name).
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
        assert_eq!(data.player_class, "imp_inf_rifleman");
    }

    #[test]
    fn an_era_loads_every_class_of_its_rosters() {
        let cw = Era::clone_wars();
        assert_eq!((player_side(Some(&cw)), enemy_side(Some(&cw))), ("rep".to_owned(), "cis".to_owned()));
        assert_eq!((player_side(None), enemy_side(None)), ("imp".to_owned(), "all".to_owned()));
        let scene = battle_scene::test_arena_cw();
        let (classes, player) = classes_to_load(&scene, Some(&cw));
        assert_eq!(classes, ["rep_inf_ep3_rifleman", "cis_inf_marine", "cis_inf_rifleman"]);
        assert_eq!(player, "rep_inf_ep3_rifleman");
        // Without an era: the two riflemen, as before.
        let (classes, player) = classes_to_load(&battle_scene::test_arena(), None);
        assert_eq!(classes, ["imp_inf_rifleman", "all_inf_rifleman"]);
        assert_eq!(player, "imp_inf_rifleman");
        let data = MapData::synthetic(scene).with_era(Some(cw));
        assert_eq!(data.player_class, "rep_inf_ep3_rifleman");
        assert!(data.era.is_some());
        // The GCW era does not fit the Clone Wars arena.
        let data = MapData::synthetic(battle_scene::test_arena_cw()).with_era(Era::named("gcw"));
        assert!(data.era.is_none());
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
