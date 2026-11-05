//! `battle`: the first-person shooter of the battles, built with Bevy: a
//! Conquest match on Mos Eisley (read from the install) with bots on both
//! teams, or an 8 v 8 match in a test arena. The era ([`era`]) decides
//! who fights: the Clone Wars by default (`tat2c_con`: you are a clone
//! against B1 and B2 droids), the Galactic Civil War with `--era gcw`
//! (`tat2g_con`). See the "Battle" section of the README,
//! `docs/design/s2-bots.md` and `docs/design/clone-wars.md`.
//!
//! * The match is a [`battle_sim::Match`] ([`game`]): stepped in
//!   `FixedUpdate` (120 Hz by default) with the bots' [`battle_ai::Brains`]
//!   and the human's input ([`player`]), its events forwarded as messages.
//!   Everything drawn is interpolated between steps.
//! * Drawing it: [`soldiers`] (every soldier's rig or mannequin),
//!   [`combat`] and [`effects`] (bolts, impacts, muzzle lights), [`wrecks`]
//!   (droids breaking into pieces), [`posts`]
//!   (command posts by owner), [`camera`] and [`viewmodel`] / [`fpview`]
//!   (the first-person view, following a soldier, the free camera).
//! * The HUD: [`hud`] (crosshair, hit markers, health, ammo, F3), [`screens`]
//!   (tickets, posts, kill feed, markers, spawn and end screens),
//!   [`minimap`], [`aidebug`] (F4).
//! * Sound: [`audio`] plays the game's own sounds from the install (the
//!   table `assets/sounds.ron`), positional, with music, ambience, the
//!   announcer and the bot callout hook ([`audio::Callout`]).
//! * The map: [`level`] loads it with its collision world; [`scenery`],
//!   [`terrain`] and [`atmosphere`] draw it; [`arena`] is the synthetic
//!   map. [`rig`] draws soldier rigs.
//! * Pure and unit tested without a GPU: [`tuning`], [`script`],
//!   [`audio`]'s synthesis, falloff and sound table, and the math in [`camera`], [`combat`],
//!   [`minimap`] and [`viewmodel`]. The simulation's modules ([`collide`],
//!   [`movement`], [`weapon`], [`hitbox`], [`ballistics`]) live in
//!   `battle-sim` and are re-exported here.

pub mod aidebug;
pub mod arena;
pub mod atmosphere;
pub mod audio;
pub mod camera;
pub mod colliders;
pub mod combat;
pub mod effects;
pub mod era;
pub mod feedback;
pub mod fpview;
pub mod game;
pub mod hud;
pub mod level;
pub mod minimap;
pub mod player;
pub mod posts;
pub mod rig;
pub mod scenery;
pub mod screens;
pub mod script;
pub mod shot;
pub mod soldiers;
pub mod tells;
pub mod terrain;
pub mod tuning;
pub mod viewmodel;
pub mod wrecks;

// The pure simulation modules moved to `battle-sim` for S2; their old paths stay.
pub use battle_sim::{ballistics, collide, hitbox, movement, weapon};

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use bevy::window::{CursorGrabMode, CursorOptions, PresentMode, WindowResolution};
use bevy_egui::{EguiGlobalSettings, EguiPlugin, EguiPrimaryContextPass};

use crate::game::{
    AiDifficulty, BrainsRes, ForcedEnd, GameCommands, GameFlags, HumanTrack, MatchFactory, MatchRes, MatchRestarted,
    ProfileWatch, SimEvent, TicketCurve,
};
use crate::hud::{HudState, TuningStatus};
use crate::player::{DebugOverlay, Feel, InputMode, PlayerIntent, PlayerStatus, ScriptState, ShotRequests, ShowScores};
use crate::script::{Action, Script, ScriptRunner, Step};
use crate::shot::{Captures, Warmup};
use crate::tuning::Tuning;

/// The tuning in use (with the player's class numbers on a map).
#[derive(Resource, Debug, Clone, Default)]
pub struct TuningRes(pub Tuning);

/// Where the tuning came from, for hot reload.
#[derive(Resource, Debug, Clone, Default)]
pub struct TuningWatch {
    pub path: Option<PathBuf>,
    pub modified: Option<SystemTime>,
    pub timer: f32,
    /// The v-sync setting the file had at the last load.
    pub file_vsync: bool,
}

/// Seconds between checks of the tuning file.
const WATCH_PERIOD: f32 = 0.25;

/// Ordering of the fixed-step systems.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum SimSet {
    /// Script and other input into the intent.
    Input,
    /// The match's step.
    Step,
    /// Bookkeeping after the step (ticket curves).
    After,
}

/// The shooter: tuning, input, the match's step, drawing, HUD and sound.
/// Needs `DefaultPlugins`, the egui plugin, a [`level::MapPlugin`] and
/// the match's resources ([`MatchRes`], [`BrainsRes`], [`MatchFactory`],
/// [`GameFlags`]), which [`run`] inserts.
pub struct BattlePlugin {
    pub tuning: Tuning,
    /// The tuning file to watch for changes, if any.
    pub tuning_path: Option<PathBuf>,
    /// An error from loading the tuning file, shown on the HUD.
    pub tuning_error: Option<String>,
    /// Simulation steps per second.
    pub tick_hz: f64,
    pub muted: bool,
    /// The install's `_lvl_pc` folder the map came from: the game's
    /// sounds load from it (`None`: synthesized sounds only).
    pub sound_dir: Option<PathBuf>,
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
            sound_dir: None,
            script: None,
            debug_overlay: false,
        }
    }
}

impl Plugin for BattlePlugin {
    fn build(&self, app: &mut App) {
        let modified = self.tuning_path.as_ref().and_then(|p| std::fs::metadata(p).ok()?.modified().ok());
        app.insert_resource(TuningRes(self.tuning.clone()))
            .insert_resource(TuningWatch {
                path: self.tuning_path.clone(),
                modified,
                timer: 0.0,
                file_vsync: self.tuning.input.vsync,
            })
            .insert_resource(TuningStatus { error: self.tuning_error.clone(), notice: None })
            .insert_resource(Time::<Fixed>::from_hz(self.tick_hz.clamp(10.0, 1000.0)))
            .insert_resource(InputMode { scripted: self.script.is_some() })
            .insert_resource(DebugOverlay(self.debug_overlay))
            .init_resource::<PlayerIntent>()
            .init_resource::<Feel>()
            .init_resource::<PlayerStatus>()
            .init_resource::<ShotRequests>()
            .init_resource::<ShowScores>()
            .init_resource::<Captures>()
            .init_resource::<HudState>()
            .init_resource::<tells::Callouts>()
            .init_resource::<feedback::Suppression>()
            .init_resource::<feedback::Flinch>()
            .init_resource::<effects::FxRng>()
            .init_resource::<fpview::ViewmodelMuzzle>()
            .init_resource::<player::GodMode>()
            .init_resource::<ForcedEnd>()
            .init_resource::<TicketCurve>()
            .init_resource::<HumanTrack>()
            .init_resource::<GameCommands>()
            .init_resource::<ProfileWatch>()
            .init_resource::<camera::CameraView>()
            .init_resource::<combat::BoltViews>()
            .init_resource::<combat::BoltLooks>()
            .init_resource::<wrecks::Wrecked>()
            .init_resource::<soldiers::SoldierMuzzles>()
            .init_resource::<soldiers::RigLod>()
            .init_resource::<minimap::TeamSight>()
            .init_resource::<screens::KillFeed>()
            .init_resource::<screens::SpawnSelect>()
            .init_resource::<screens::LastDeathRes>()
            .init_resource::<aidebug::AiDebugView>()
            .add_message::<SimEvent>()
            .add_message::<MatchRestarted>()
            .add_message::<combat::Impact>()
            .add_message::<combat::MuzzleFlashAt>()
            .add_plugins(audio::SoundPlugin { muted: self.muted, lvl_dir: self.sound_dir.clone(), table: None })
            .configure_sets(FixedUpdate, (SimSet::Input, SimSet::Step, SimSet::After).chain())
            .add_systems(
                Startup,
                (
                    camera::spawn_rig,
                    fpview::spawn_viewmodel.after(camera::spawn_rig),
                    effects::setup_effects,
                    wrecks::setup_wrecks,
                    soldiers::spawn_soldier_views,
                    posts::spawn_posts,
                    minimap::setup_map_assets,
                    place_free_camera,
                ),
            )
            .add_systems(FixedUpdate, player::drive_script.in_set(SimSet::Input))
            .add_systems(FixedUpdate, game::step_match.in_set(SimSet::Step))
            .add_systems(FixedUpdate, game::sample_tickets.in_set(SimSet::After))
            .add_systems(
                Update,
                (
                    watch_tuning,
                    game::watch_profiles,
                    game::apply_game_commands,
                    player::read_input,
                    feedback::shake_view,
                    player::apply_vsync,
                    screens::spawn_input,
                    camera::fly_camera,
                    camera::update_camera,
                    wrecks::break_droids,
                    soldiers::draw_soldiers,
                    fpview::switch_viewmodel,
                    fpview::animate_viewmodel,
                    combat::update_bolt_looks,
                    combat::route_events,
                    combat::sync_bolts,
                )
                    .chain()
                    .in_set(FrameSet::Draw),
            )
            .add_systems(
                Update,
                (
                    effects::spawn_impacts,
                    effects::muzzle_lights,
                    effects::age_effects,
                    effects::sync_bolt_materials,
                    posts::find_post_models,
                    posts::update_posts,
                    hud::human_status,
                    hud::hud_events,
                    tells::callout_events,
                    screens::update_feed,
                    minimap::update_team_sight,
                    aidebug::select_bot,
                    aidebug::draw_ai_gizmos,
                )
                    .chain()
                    .in_set(FrameSet::Hud),
            )
            .configure_sets(Update, (FrameSet::Draw, FrameSet::Hud).chain())
            .add_systems(
                EguiPrimaryContextPass,
                (
                    screens::warm_fonts,
                    tells::draw_callouts,
                    hud::draw_hud,
                    screens::draw_match_hud,
                    minimap::draw_minimap,
                    aidebug::draw_ai_panel,
                    screens::draw_spawn_screen,
                    screens::draw_end_screen,
                )
                    .chain(),
            );
        if let Some(script) = &self.script {
            app.insert_resource(ScriptState {
                runner: ScriptRunner::new(script.clone()),
                clock: 0.0,
                quit: false,
                aim: None,
            })
            .add_systems(Update, (shot::take_screenshots, shot::quit_when_done).chain().after(FrameSet::Hud));
        }
    }
}

/// Ordering of the per-frame systems: input, the camera and the world
/// drawn, then the HUD's state.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum FrameSet {
    Draw,
    Hud,
}

/// Puts the free camera over the viewer's first post, looking down at it.
fn place_free_camera(game: Res<MatchRes>, mut view: ResMut<camera::CameraView>) {
    let m = &game.0;
    let team = posts::viewer_team(m);
    let post = m.conquest().owned_by(team).next().and_then(|p| m.scene().command_posts.get(p.index()));
    let at = post.map_or(Vec3::ZERO, |cp| Vec3::from(cp.pose.translation));
    view.free = camera::FreeCam { pos: at + Vec3::new(0.0, 40.0, 45.0), yaw: 0.0, pitch: -40.0 };
}

/// Reloads the tuning file when it changes. A bad file keeps the last
/// good tuning and shows the error until it is fixed.
/// The match is retuned with the file's numbers (each class's original
/// numbers on top, as at the start).
pub fn watch_tuning(
    time: Res<Time<Real>>,
    mut watch: ResMut<TuningWatch>,
    mut tuning: ResMut<TuningRes>,
    mut status: ResMut<TuningStatus>,
    mut game: ResMut<MatchRes>,
    unit: Option<Res<level::UnitStats>>,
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
        Ok(mut t) => {
            info!("tuning reloaded from {}", path.display());
            game.0.retune(t.sim());
            if let Some(u) = &unit
                && t.map.unit_stats
            {
                level::apply_unit_stats(&mut t, &u.0);
            }
            let file_vsync = t.input.vsync;
            keep_runtime_settings(&mut t, &tuning.0, watch.file_vsync);
            watch.file_vsync = file_vsync;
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

/// Keeps the settings changed while playing (F7's v-sync) in a freshly
/// loaded tuning `new`, unless the file itself changed them since the last
/// load (`file_vsync` is the file's v-sync then).
pub fn keep_runtime_settings(new: &mut Tuning, old: &Tuning, file_vsync: bool) {
    if new.input.vsync == file_vsync {
        new.input.vsync = old.input.vsync;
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
    /// The mission to play (`tat2c_con`); `None` for the test arena.
    pub mission: Option<String>,
    /// How the era is picked ([`era::choose`]).
    pub era: era::EraPick,
    /// The install's `_lvl_pc` folder; found automatically when `None`.
    pub lvl_dir: Option<PathBuf>,
    /// Benchmark mode: run this many seconds without v-sync, print the
    /// frame rates and exit.
    pub bench: Option<f32>,
    /// Conquest match settings from the command line (units, tickets, bot
    /// difficulty, seed).
    pub conquest: battle_sim::MatchOverrides,
    /// No human: a free camera watches an all-bot match.
    pub spectate: bool,
    /// Bots think and spawn.
    pub bots: bool,
    /// The soldiers' drawing shortcuts ([`soldiers::RigLod`]).
    pub rig_lod: bool,
}

/// The start line: each team's side, classes with their counts (`cis 24
/// cis_inf_marine + 6 cis_inf_rifleman`; one class shows alone, as
/// before eras), units, tickets and difficulty, the seed, and the teams'
/// names with the human's first: `the human plays for Republic against
/// Separatists`.
pub fn match_line(s: &battle_sim::MatchSetup, spectate: bool) -> String {
    let team = |t: &battle_sim::setup::TeamSetup| {
        let mut counts: Vec<(&str, usize)> = Vec::new();
        for n in 0..usize::from(t.units) {
            let c = s.class_of(t.team, n);
            match counts.iter_mut().find(|(k, _)| *k == c) {
                Some((_, k)) => *k += 1,
                None => counts.push((c, 1)),
            }
        }
        let classes = match counts.as_slice() {
            [(c, _)] => (*c).to_owned(),
            _ => counts.iter().map(|(c, n)| format!("{n} {c}")).collect::<Vec<_>>().join(" + "),
        };
        format!("{} {classes} ({} units, {} tickets, {})", t.side, t.units, t.tickets, t.difficulty)
    };
    let names = |first: usize| {
        let (a, b) = (&s.teams[first], &s.teams[1 - first]);
        format!("{} against {}", game::display_name(a), game::display_name(b))
    };
    format!(
        "match: {} vs {}, seed {}, {}",
        team(&s.teams[0]),
        team(&s.teams[1]),
        s.seed,
        match s.human {
            Some(t) if !spectate => format!("the human plays for {}", names(t.slot())),
            _ => format!("spectating {}", names(0)),
        }
    )
}

/// Frame length of scripted runs: every frame advances the simulation by
/// exactly this much, whatever the real frame rate.
pub const SCRIPT_FRAME: f64 = 1.0 / 60.0;

/// Least wall-clock warm-up of a scripted run on a map, seconds.
pub const MAP_WARMUP_SECONDS: f32 = 6.0;

/// Runs the shooter on a map (or in the test arena) until the window
/// closes. A map that cannot be loaded falls back to the arena.
pub fn run(opts: Options) -> AppExit {
    let (mut tuning, tuning_error) = match Tuning::load(&opts.tuning_path) {
        Ok(t) => (t, None),
        Err(e) => {
            warn!("{e}; using the built-in tuning");
            (Tuning::default(), Some(e.to_string()))
        }
    };
    let loaded =
        opts.mission.as_deref().and_then(|m| match level::MapData::load_with(m, opts.lvl_dir.clone(), &opts.era) {
            Ok(d) => {
                eprintln!(
                    "loaded {m} in {:.0} ms (scene {:.0} ms, soldiers {:.0} ms, lights {:.0} ms, collision {:.0} ms)",
                    d.report.total.as_secs_f64() * 1000.0,
                    d.report.scene.as_secs_f64() * 1000.0,
                    d.report.soldiers.as_secs_f64() * 1000.0,
                    d.report.atmosphere.as_secs_f64() * 1000.0,
                    d.report.world.as_secs_f64() * 1000.0
                );
                Some(d)
            }
            Err(e) => {
                eprintln!("warning: {e}; playing the test arena instead");
                None
            }
        });
    let is_map = loaded.is_some();
    // The game's sounds come from the same install as the map.
    let sound_dir = is_map
        .then(|| {
            opts.lvl_dir.clone().or_else(|| swbf_assets::install::find().map(|r| swbf_assets::install::lvl_dir(&r)))
        })
        .flatten();
    let data = std::sync::Arc::new(loaded.unwrap_or_else(|| arena::data_for(&opts.era)));
    // The match plays the file's numbers with each class's own on top.
    let sim_tuning = tuning.sim();
    if tuning.map.unit_stats
        && let Some(unit) = data.player_unit()
    {
        level::apply_unit_stats(&mut tuning, unit);
    }
    let t = std::time::Instant::now();
    let factory =
        MatchFactory::new(&data, sim_tuning, opts.conquest.clone(), !opts.spectate, opts.tick_hz.round() as u32);
    eprintln!(
        "navigation ready in {:.0} ms (built once, then loaded from out/nav)",
        t.elapsed().as_secs_f64() * 1000.0
    );
    let (game, brains) = match factory.build() {
        Ok(x) => x,
        Err(e) => {
            eprintln!("error: cannot set up the match: {e}");
            return AppExit::error();
        }
    };
    {
        let s = game.setup();
        if let Some(e) = &data.era {
            // The class the human really plays (`--class` may change it).
            let you = s.human.map_or(data.player_class.as_str(), |t| s.class_of(t, 0));
            eprintln!("era: {} ({}), you play {you}", e.name, data.scene.mission);
        }
        eprintln!("{}", match_line(s, opts.spectate));
        if let Some(e) = brains.profile_error() {
            eprintln!("warning: bot profiles: {e}");
        }
    }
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

    let bench = opts.bench.filter(|_| !scripted);
    if bench.is_some() {
        tuning.input.vsync = false;
    }
    let mut window = Window {
        title: "Battle".into(),
        resolution: WindowResolution::new(opts.width, opts.height),
        present_mode: if tuning.input.vsync { PresentMode::AutoVsync } else { PresentMode::AutoNoVsync },
        ..default()
    };
    if scripted || bench.is_some() {
        window.resolution = WindowResolution::new(opts.width, opts.height).with_scale_factor_override(1.0);
    }
    let cursor = if scripted || bench.is_some() {
        CursorOptions::default()
    } else {
        CursorOptions { grab_mode: CursorGrabMode::Locked, visible: false, ..default() }
    };

    let ai = AiDifficulty([game.setup().teams[0].difficulty, game.setup().teams[1].difficulty]);
    let flags = GameFlags { bots: opts.bots, spectate: opts.spectate };
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(window),
        primary_cursor_options: Some(cursor),
        ..default()
    }))
    .add_plugins(EguiPlugin::default())
    .insert_resource(MatchRes(game))
    .insert_resource(BrainsRes(brains))
    .insert_resource(game::NavRes(factory.nav.clone()))
    .insert_resource(factory)
    .insert_resource(ai)
    .insert_resource(flags)
    .insert_resource(soldiers::RigLod { enabled: opts.rig_lod, ..default() })
    .insert_resource(EguiGlobalSettings { auto_create_primary_context: false, ..default() })
    .add_plugins(BattlePlugin {
        tuning,
        // A benchmark ignores edits to the file, so its numbers stay comparable.
        tuning_path: bench.is_none().then(|| opts.tuning_path.clone()),
        tuning_error,
        tick_hz: opts.tick_hz,
        muted: opts.muted,
        sound_dir,
        script,
        debug_overlay: opts.debug_overlay,
    });
    // A map compiles many pipelines: give them a few seconds.
    let min_seconds = if is_map { MAP_WARMUP_SECONDS } else { 0.0 };
    app.add_plugins(level::MapPlugin { data });
    if !is_map {
        app.add_plugins(arena::ArenaPlugin);
    }
    if let Some(seconds) = bench {
        app.insert_resource(InputMode { scripted: true })
            .insert_resource(shot::Bench { seconds: seconds.max(1.0), settle: min_seconds.max(2.0), ..default() })
            .add_systems(Update, (game::auto_spawn, shot::run_bench).before(FrameSet::Draw));
    }
    if scripted {
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(SCRIPT_FRAME)))
            .insert_resource(Warmup { frames: opts.warmup.max(1), prewarmed: false, min_seconds, started: None })
            .add_systems(First, shot::warm_up);
    }
    app.run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reload_keeps_the_v_sync_toggle_unless_the_file_changed_it() {
        let mut old = Tuning::default();
        old.input.vsync = false; // F7 turned it off; the file says on.
        let mut new = Tuning::default();
        new.input.vsync = true;
        keep_runtime_settings(&mut new, &old, true);
        assert!(!new.input.vsync);
        // The file now says off where it said on: the file wins.
        old.input.vsync = true;
        let mut new = Tuning::default();
        new.input.vsync = false;
        keep_runtime_settings(&mut new, &old, true);
        assert!(!new.input.vsync);
    }

    #[test]
    fn the_start_line_names_classes_and_teams() {
        let cw = battle_sim::Era::clone_wars();
        let scene = battle_scene::test_arena_cw();
        let o = battle_sim::MatchOverrides { seed: Some(2), ..Default::default() };
        let setup = battle_sim::MatchSetup::from_era(&scene, &cw, &o, true).unwrap();
        assert_eq!(
            match_line(&setup, false),
            "match: rep rep_inf_ep3_rifleman (24 units, 50 tickets, normal) vs cis 24 cis_inf_marine + \
             6 cis_inf_rifleman (30 units, 50 tickets, normal), seed 2, the human plays for Republic against \
             Separatists"
        );
        let gcw = battle_sim::MatchSetup::from_scene(&battle_scene::test_arena(), &o, false).unwrap();
        assert_eq!(
            match_line(&gcw, true),
            "match: imp imp_inf_rifleman (8 units, 50 tickets, normal) vs all all_inf_rifleman \
             (8 units, 50 tickets, normal), seed 2, spectating Empire against Rebels"
        );
    }
}
