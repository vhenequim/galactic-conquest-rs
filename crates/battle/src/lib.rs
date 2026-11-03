//! `battle`: the first-person shooter core of the battles, built with
//! Bevy. Modern movement (Source-style acceleration, sprint, slide,
//! crouch, mantle, coyote time and jump buffering), one rifle with modern
//! gunplay (ADS, a deterministic recoil pattern, bloom, first-shot
//! accuracy, swept blaster bolts, zoned damage), target dummies, a HUD
//! and a test arena. See the "Battle" section of the README.
//!
//! * Pure and unit tested without a GPU: [`tuning`], [`collide`],
//!   [`movement`], [`weapon`], [`hitbox`], [`ballistics`], [`script`],
//!   [`audio`]'s synthesis, and the math in [`camera`] and [`viewmodel`].
//! * Bevy systems: [`physics`] (avian3d behind [`collide::CollisionWorld`]),
//!   [`combat`], [`player`], [`dummy`], [`camera`], [`viewmodel`],
//!   [`effects`], [`hud`], [`shot`].
//! * [`arena`] is the test level, behind a module boundary: a real map
//!   replaces it by spawning static colliders with
//!   [`physics::static_collider`] and inserting a [`player::PlayerSpawn`].
//!
//! The simulation runs in `FixedUpdate` ([`BattlePlugin::tick_hz`],
//! 120 Hz by default) and everything drawn is interpolated between steps.

pub mod arena;
pub mod audio;
pub mod ballistics;
pub mod camera;
pub mod collide;
pub mod combat;
pub mod dummy;
pub mod effects;
pub mod hitbox;
pub mod hud;
pub mod movement;
pub mod physics;
pub mod player;
pub mod script;
pub mod shot;
pub mod tuning;
pub mod viewmodel;
pub mod weapon;

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use avian3d::prelude::PhysicsPlugins;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use bevy::window::{CursorGrabMode, CursorOptions, PresentMode, WindowResolution};
use bevy_egui::{EguiGlobalSettings, EguiPlugin, EguiPrimaryContextPass};

use crate::hud::{HudState, TuningStatus};
use crate::player::{DebugOverlay, Feel, InputMode, PlayerIntent, PlayerStatus, ScriptState, ShotRequests};
use crate::script::{Action, Script, ScriptRunner, Step};
use crate::shot::{Captures, Warmup};
use crate::tuning::Tuning;

/// The tuning in use.
#[derive(Resource, Debug, Clone, Default)]
pub struct TuningRes(pub Tuning);

/// Where the tuning came from, for hot reload.
#[derive(Resource, Debug, Clone, Default)]
pub struct TuningWatch {
    pub path: Option<PathBuf>,
    pub modified: Option<SystemTime>,
    pub timer: f32,
}

/// Seconds between checks of the tuning file.
const WATCH_PERIOD: f32 = 0.25;

/// Ordering of the fixed-step systems.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum SimSet {
    /// Script and other input into the intent.
    Input,
    /// Player, dummies and other shooters.
    Actors,
    /// Bolts and damage.
    Bolts,
    /// Health, death, respawn.
    After,
}

/// The shooter: tuning, player, dummies' systems, bolts, camera, HUD and
/// sound. Needs `DefaultPlugins`, avian's `PhysicsPlugins`, the egui
/// plugin and a level (the [`arena::ArenaPlugin`] or a real map).
pub struct BattlePlugin {
    pub tuning: Tuning,
    /// The tuning file to watch for changes, if any.
    pub tuning_path: Option<PathBuf>,
    /// An error from loading the tuning file, shown on the HUD.
    pub tuning_error: Option<String>,
    /// Simulation steps per second.
    pub tick_hz: f64,
    pub muted: bool,
    /// A script drives the player.
    pub script: Option<Script>,
    pub debug_overlay: bool,
}

impl Default for BattlePlugin {
    fn default() -> Self {
        BattlePlugin {
            tuning: Tuning::default(),
            tuning_path: None,
            tuning_error: None,
            tick_hz: 120.0,
            muted: false,
            script: None,
            debug_overlay: false,
        }
    }
}

impl Plugin for BattlePlugin {
    fn build(&self, app: &mut App) {
        let modified = self.tuning_path.as_ref().and_then(|p| std::fs::metadata(p).ok()?.modified().ok());
        app.insert_resource(TuningRes(self.tuning.clone()))
            .insert_resource(TuningWatch { path: self.tuning_path.clone(), modified, timer: 0.0 })
            .insert_resource(TuningStatus { error: self.tuning_error.clone(), notice: None })
            .insert_resource(Time::<Fixed>::from_hz(self.tick_hz.clamp(10.0, 1000.0)))
            .insert_resource(InputMode { scripted: self.script.is_some() })
            .insert_resource(DebugOverlay(self.debug_overlay))
            .init_resource::<PlayerIntent>()
            .init_resource::<Feel>()
            .init_resource::<PlayerStatus>()
            .init_resource::<ShotRequests>()
            .init_resource::<Captures>()
            .init_resource::<HudState>()
            .init_resource::<effects::FxRng>()
            .init_resource::<player::PlayerSpawn>()
            .add_message::<combat::FireBolt>()
            .add_message::<combat::Damaged>()
            .add_message::<combat::Impact>()
            .add_plugins(audio::SoundPlugin { muted: self.muted })
            .configure_sets(FixedUpdate, (SimSet::Input, SimSet::Actors, SimSet::Bolts, SimSet::After).chain())
            .add_systems(Startup, (camera::spawn_rig, player::spawn_player, effects::setup_effects))
            .add_systems(FixedUpdate, player::drive_script.in_set(SimSet::Input))
            .add_systems(FixedUpdate, (player::simulate_player, dummy::simulate_dummies).chain().in_set(SimSet::Actors))
            .add_systems(FixedUpdate, combat::step_bolts.in_set(SimSet::Bolts))
            .add_systems(FixedUpdate, player::player_health.in_set(SimSet::After))
            .add_systems(
                Update,
                (
                    watch_tuning,
                    player::read_input,
                    player::apply_vsync,
                    combat::interpolate,
                    camera::update_camera,
                    effects::draw_bolts,
                    effects::spawn_impacts,
                    effects::muzzle_lights,
                    effects::age_effects,
                    effects::sync_bolt_materials,
                    dummy::animate_dummies,
                    hud::hud_events,
                )
                    .chain(),
            )
            .add_systems(EguiPrimaryContextPass, hud::draw_hud);
        if let Some(script) = &self.script {
            app.insert_resource(ScriptState { runner: ScriptRunner::new(script.clone()), clock: 0.0, quit: false })
                .add_systems(Update, (shot::take_screenshots, shot::quit_when_done).chain().after(hud::hud_events));
        }
    }
}

/// Reloads the tuning file when it changes. A bad file keeps the last
/// good tuning and shows the error until it is fixed.
pub fn watch_tuning(
    time: Res<Time<Real>>,
    mut watch: ResMut<TuningWatch>,
    mut tuning: ResMut<TuningRes>,
    mut status: ResMut<TuningStatus>,
) {
    watch.timer += time.delta_secs();
    if watch.timer < WATCH_PERIOD {
        return;
    }
    watch.timer = 0.0;
    let Some(path) = watch.path.clone() else { return };
    let modified = std::fs::metadata(&path).ok().and_then(|m| m.modified().ok());
    if modified.is_none() || modified == watch.modified {
        return;
    }
    watch.modified = modified;
    match Tuning::load(&path) {
        Ok(t) => {
            info!("tuning reloaded from {}", path.display());
            tuning.0 = t;
            status.error = None;
            status.notice = Some(("tuning reloaded".into(), 0.0));
        }
        Err(e) => {
            warn!("{e}");
            // The HUD shows the file name, not the whole path.
            let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into());
            status.error = Some(e.to_string().replace(&path.display().to_string(), &name));
        }
    }
}

/// Everything the command line decides.
#[derive(Debug, Clone)]
pub struct Options {
    /// The tuning file (watched for changes).
    pub tuning_path: PathBuf,
    /// Scripted input.
    pub script: Option<Script>,
    /// Plain verification mode: capture after `frames` frames and exit.
    pub screenshot: Option<PathBuf>,
    pub frames: u32,
    /// Frames rendered with the simulation paused before a scripted run.
    pub warmup: u32,
    pub width: u32,
    pub height: u32,
    pub muted: bool,
    pub debug_overlay: bool,
    pub tick_hz: f64,
}

/// Frame length of scripted runs: every frame advances the simulation by
/// exactly this much, whatever the real frame rate.
pub const SCRIPT_FRAME: f64 = 1.0 / 60.0;

/// Runs the shooter in the test arena until the window closes.
pub fn run(opts: Options) -> AppExit {
    let (tuning, tuning_error) = match Tuning::load(&opts.tuning_path) {
        Ok(t) => (t, None),
        Err(e) => {
            warn!("{e}; using the built-in tuning");
            (Tuning::default(), Some(e.to_string()))
        }
    };
    // A plain screenshot is a script: wait, capture, quit.
    let script = match (&opts.script, &opts.screenshot) {
        (Some(s), _) => Some(s.clone()),
        (None, Some(path)) => {
            let time = opts.frames as f32 * SCRIPT_FRAME as f32;
            Some(Script {
                steps: vec![
                    Step { time, line: 0, action: Action::Shot(path.clone()) },
                    Step { time, line: 0, action: Action::Quit },
                ],
            })
        }
        (None, None) => None,
    };
    let scripted = script.is_some();

    let mut window = Window {
        title: "Battle".into(),
        resolution: WindowResolution::new(opts.width, opts.height),
        present_mode: if tuning.input.vsync { PresentMode::AutoVsync } else { PresentMode::AutoNoVsync },
        ..default()
    };
    if scripted {
        window.resolution = WindowResolution::new(opts.width, opts.height).with_scale_factor_override(1.0);
    }
    let cursor = if scripted {
        CursorOptions::default()
    } else {
        CursorOptions { grab_mode: CursorGrabMode::Locked, visible: false, ..default() }
    };

    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(window),
        primary_cursor_options: Some(cursor),
        ..default()
    }))
    .add_plugins(PhysicsPlugins::default())
    .add_plugins(EguiPlugin::default())
    .insert_resource(EguiGlobalSettings { auto_create_primary_context: false, ..default() })
    .add_plugins(BattlePlugin {
        tuning,
        tuning_path: Some(opts.tuning_path.clone()),
        tuning_error,
        tick_hz: opts.tick_hz,
        muted: opts.muted,
        script,
        debug_overlay: opts.debug_overlay,
    })
    .add_plugins(arena::ArenaPlugin);
    if scripted {
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(SCRIPT_FRAME)))
            .insert_resource(Warmup { frames: opts.warmup.max(1), prewarmed: false })
            .add_systems(First, shot::warm_up);
    }
    app.run()
}
