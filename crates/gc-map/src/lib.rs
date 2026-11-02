//! `gc-map`: the Galactic Conquest galaxy map, a 3D client built with Bevy.
//!
//! The rules come from the player's install (`gc_data`), the galaxy scene
//! from `gal/gal1.lvl` (`gc_scene`), and every game change goes through the
//! `gc_core` action API. When the scene cannot be loaded the map draws the
//! era's nodes as spheres on a ring, and stays fully playable.
//!
//! * [`convert`], [`layout`], [`view`], [`text`] and [`game`] are pure and
//!   unit tested without a GPU.
//! * [`scene`], [`map`], [`camera`], [`ui`], [`driver`] and [`shot`] are the
//!   Bevy systems.

pub mod camera;
pub mod convert;
pub mod driver;
pub mod game;
pub mod layout;
pub mod map;
pub mod names;
pub mod scene;
pub mod shot;
pub mod text;
pub mod ui;
pub mod view;

use std::path::PathBuf;
use std::sync::Arc;

use bevy::gizmos::config::{DefaultGizmoConfigGroup, GizmoConfigStore};
use bevy::post_process::bloom::Bloom;
use bevy::prelude::*;
use bevy::window::WindowResolution;
use bevy_egui::{EguiPlugin, EguiPrimaryContextPass};
use gc_core::{GameSetup, SetupMode};

use crate::camera::OrbitCamera;
use crate::game::Play;
use crate::scene::{BuiltFor, Galaxy, ModelCache, Rulebook};
use crate::shot::ShotPlan;
use crate::ui::{Toasts, UiCapture, UiState};

/// How the app starts.
#[derive(Debug, Clone)]
pub enum Start {
    /// The new game screen.
    Menu,
    /// A scenario at once (`rep`, `cis`, ...).
    Scenario { id: String, seed: u64 },
    /// A saved game.
    Load(PathBuf),
}

/// Everything the command line decides.
#[derive(Debug, Clone)]
pub struct Options {
    pub start: Start,
    /// Verification mode: capture after some frames and exit.
    pub screenshot: Option<ShotPlan>,
    /// Show the interface (always on outside verification mode).
    pub ui: bool,
    /// Open the purchase window at start.
    pub purchase: bool,
    pub width: u32,
    pub height: u32,
}

/// Runs the client until the window closes.
pub fn run(opts: Options) -> AppExit {
    let rules = Rulebook(gc_data::load_rules_from_install().map(Arc::new).map_err(|e| e.to_string()));
    if let Err(e) = &rules.0 {
        warn!("rules not loaded: {e}");
    }
    let galaxy = Galaxy::load();

    let mut ui = UiState { visible: opts.ui, purchase: opts.purchase, ..Default::default() };
    let play = match &opts.start {
        Start::Menu => None,
        Start::Scenario { id, seed } => {
            ui.scenario = Some(id.clone());
            let setup = GameSetup { mode: SetupMode::Scenario(id.clone()), controllers: None, seed: *seed };
            match &rules.0 {
                Ok(r) => match Play::new_game(Arc::clone(r), &setup) {
                    Ok(p) => Some(p),
                    Err(e) => {
                        ui.menu_error = Some(e);
                        None
                    }
                },
                Err(_) => None,
            }
        }
        Start::Load(path) => match &rules.0 {
            Ok(r) => match Play::load(Arc::clone(r), path) {
                Ok(p) => Some(p),
                Err(e) => {
                    ui.menu_error = Some(e);
                    None
                }
            },
            Err(_) => None,
        },
    };
    if opts.screenshot.is_some() && play.is_none() && !matches!(opts.start, Start::Menu) {
        let why = match &rules.0 {
            Err(e) => e.clone(),
            Ok(_) => ui.menu_error.clone().unwrap_or_else(|| "no game to show".into()),
        };
        error!("cannot take the screenshot: {why}");
        return AppExit::error();
    }

    let mut window = Window {
        title: "Galactic Conquest".into(),
        resolution: WindowResolution::new(opts.width, opts.height),
        ..Default::default()
    };
    if opts.screenshot.is_some() {
        window.resolution = WindowResolution::new(opts.width, opts.height).with_scale_factor_override(1.0);
    }

    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin { primary_window: Some(window), ..Default::default() }))
        .add_plugins(EguiPlugin::default())
        .insert_resource(ClearColor(Color::srgb(0.0, 0.0, 0.015)))
        .insert_resource(rules)
        .insert_resource(galaxy)
        .insert_resource(ui)
        .init_resource::<BuiltFor>()
        .init_resource::<ModelCache>()
        .init_resource::<map::Hover>()
        .init_resource::<UiCapture>()
        .init_resource::<Toasts>()
        .add_systems(Startup, setup)
        .add_systems(Update, (scene::sync_scene, map::sync_fleets).chain())
        .add_systems(
            Update,
            (
                camera::orbit_camera,
                map::pointer_input.after(camera::orbit_camera),
                driver::drive_ai.after(map::sync_fleets),
                driver::shortcuts,
                map::fly_fleets.after(map::sync_fleets),
                map::draw_map.after(map::fly_fleets),
                scene::scroll_textures,
            ),
        )
        .add_systems(EguiPrimaryContextPass, ui::ui_system);
    if let Some(p) = play {
        app.insert_resource(p);
    }
    if let Some(plan) = opts.screenshot {
        app.insert_resource(plan).add_systems(Update, shot::take_screenshot.after(scene::sync_scene));
    }
    app.run()
}

fn setup(mut commands: Commands, mut gizmo_config: ResMut<GizmoConfigStore>, play: Option<Res<Play>>) {
    let (config, _) = gizmo_config.config_mut::<DefaultGizmoConfigGroup>();
    config.line.width = 2.0;
    let orbit = OrbitCamera { idle_spin: play.is_none(), ..Default::default() };
    commands.spawn((
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: 45f32.to_radians(),
            near: 0.1,
            far: 100_000.0,
            ..Default::default()
        }),
        Bloom { intensity: 0.12, ..Bloom::NATURAL },
        orbit.transform(),
        orbit,
    ));
}

#[cfg(test)]
mod headless {
    //! The game systems in an app without a window or GPU: the map is built
    //! from the placeholder scene, fleets are spawned and fly, the AI plays.

    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;
    use gc_core::Controller;

    use super::*;
    use crate::map::FleetVisual;
    use crate::scene::MapEntity;
    use crate::view::tests::tiny_rules;

    fn app(rules: Arc<gc_core::Rules>, galaxy: Galaxy, play: Play) -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<Image>()
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(250)))
            .init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(Rulebook(Ok(rules)))
            .insert_resource(galaxy)
            .insert_resource(UiState::default())
            .init_resource::<BuiltFor>()
            .init_resource::<ModelCache>()
            .init_resource::<UiCapture>()
            .init_resource::<Toasts>()
            .insert_resource(play)
            .add_systems(Update, (scene::sync_scene, map::sync_fleets).chain())
            .add_systems(Update, (driver::drive_ai, map::fly_fleets, scene::scroll_textures).after(map::sync_fleets));
        app
    }

    /// A small scene shaped like the one `gc_scene::load_galaxy` returns:
    /// a textured model per planet, a scrolling cloud layer, a sky prop, a
    /// hidden prop and fleet models resolved through their classes.
    fn synthetic_scene(rules: &gc_core::Rules) -> gc_scene::GalaxyScene {
        use gc_scene::{Material, MeshPart, Model, Pose, Prop, Texture};
        let era = &rules.eras["cw"];
        let mut scene = gc_scene::placeholder(&era.lanes);
        let part = |texture: &str, scroll: Option<[f32; 2]>| MeshPart {
            positions: vec![[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 4],
            uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            colors: Vec::new(),
            indices: vec![0, 1, 2, 0, 2, 3],
            material: Material {
                texture: Some(texture.into()),
                color: [255; 4],
                transparent: scroll.is_some(),
                scroll,
                ..Default::default()
            },
        };
        let model =
            |name: &str, parts: Vec<MeshPart>, r: f32| Model { name: name.into(), parts, bounds: [0.0, 0.0, 0.0, r] };
        scene.models.insert(
            "planet".into(),
            model("planet", vec![part("ground", None), part("clouds", Some([0.01, 0.0]))], 6.0),
        );
        scene.models.insert("gal1_sky_dome".into(), model("gal1_sky_dome", vec![part("sky", None)], 5000.0));
        scene.models.insert("ship".into(), model("ship", vec![part("ground", None)], 1.0));
        scene.textures.insert("ground".into(), Texture { width: 2, height: 2, rgba: vec![128; 16] });
        scene.textures.insert("clouds".into(), Texture { width: 1, height: 1, rgba: vec![255; 4] });
        scene.textures.insert("sky".into(), Texture { width: 4, height: 2, rgba: vec![9; 7] }); // broken: skipped
        scene.class_models.insert("gal_prp_assaultship".into(), "ship".into());
        scene.class_models.insert("gal_prp_fedcruiser".into(), "ship".into());
        for (id, node) in scene.nodes.iter_mut() {
            if era.is_planet(id) {
                node.model = Some("planet".into());
            }
        }
        scene.props.push(Prop {
            name: "sky".into(),
            class: "gal_prp_sky".into(),
            model: Some("gal1_sky_dome".into()),
            pose: Pose::IDENTITY,
        });
        scene.props.push(Prop {
            name: "gal_prp_death_star".into(),
            class: "gal_prp_death_star".into(),
            model: Some("planet".into()),
            pose: Pose::at([0.0, 50.0, 0.0]),
        });
        scene
    }

    #[test]
    fn real_scene_path_spawns_models() {
        let rules = Arc::new(tiny_rules());
        let scene = synthetic_scene(&rules);
        let setup = GameSetup { mode: SetupMode::Scenario("rep".into()), controllers: None, seed: 5 };
        let play = Play::new_game(Arc::clone(&rules), &setup).unwrap();
        let galaxy = Galaxy { scene: Some(Arc::new(scene)), error: None };
        let mut app = app(Arc::clone(&rules), galaxy, play);
        for _ in 0..5 {
            app.update();
        }
        let world = app.world_mut();
        let names: Vec<String> =
            world.query_filtered::<&Name, With<MapEntity>>().iter(world).map(|n| n.as_str().to_string()).collect();
        // Three planets and the sky; the era hides the Death Star prop.
        assert_eq!(names.iter().filter(|n| ["aaa", "bbb", "ccc"].contains(&n.as_str())).count(), 3);
        assert!(names.iter().any(|n| n == "sky"));
        assert!(!names.iter().any(|n| n == "gal_prp_death_star"));
        let meshes = world.query::<&Mesh3d>().iter(world).count();
        // 3 planets x 2 parts + 1 sky part + 2 fleets x 1 ship part.
        assert_eq!(meshes, 9);
        // Ground and clouds uploaded once each; the broken sky texture is not.
        assert_eq!(world.resource::<Assets<Image>>().len(), 2);
        let mats = world.resource::<Assets<StandardMaterial>>();
        assert!(mats.iter().any(|(_, m)| m.alpha_mode == AlphaMode::Blend && m.uv_transform.translation != Vec2::ZERO));
        assert!(mats.iter().any(|(_, m)| m.unlit), "the sky is unlit");
        let map = world.resource::<layout::MapLayout>();
        assert_eq!(map.nodes["aaa"].radius, 6.0);
    }

    #[test]
    fn ai_game_runs_headless() {
        let rules = Arc::new(tiny_rules());
        let setup =
            GameSetup { mode: SetupMode::Scenario("rep".into()), controllers: Some([Controller::Ai; 2]), seed: 5 };
        let play = Play::new_game(Arc::clone(&rules), &setup).unwrap();
        let galaxy = Galaxy { scene: None, error: Some("test".into()) };
        let mut app = app(Arc::clone(&rules), galaxy, play);
        for _ in 0..240 {
            app.update();
        }
        let world = app.world_mut();
        let entities = world.query_filtered::<(), With<MapEntity>>().iter(world).count();
        let fleets = world.query::<&FleetVisual>().iter(world).count();
        let play = world.resource::<Play>();
        assert!(entities > 4, "map entities: {entities}");
        let want: usize = play.state.fleets.values().map(|f| view::fleet_teams(Some(*f)).len()).sum();
        assert_eq!(fleets, want, "fleets drawn for {:?} at turn {}", play.state.fleets, play.state.turn);
        assert!(play.state.turn > 3 || play.state.is_over(), "the AI played: turn {}", play.state.turn);
        assert!(play.ai_error.is_none(), "{:?}", play.ai_error);
        assert!(world.get_resource::<layout::MapLayout>().is_some_and(|m| m.nodes.len() == 4));
    }
}
