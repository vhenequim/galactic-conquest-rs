//! Every number that shapes the feel of the shooter, in one RON file
//! (`crates/battle/assets/tuning.ron`) that the game reloads when it
//! changes.
//!
//! Every struct is `#[serde(default)]`: a file may set only the values it
//! wants to change, the rest keep the defaults below. [`Tuning::default`]
//! and the shipped file hold the same values (a test checks it).
//!
//! The base numbers come from the original data: `imp_inf_rifleman` (run
//! 7.0 m/s, strafe 5.25, jump 1.78 m, eye 1.8/1.3 m, 400 HP) and
//! `imp_weap_inf_rifle` (6 shots/s, clip 50, reload 1.5 s, 60 damage).
//! Everything else is a modern-shooter choice, explained next to the value
//! in the shipped file.
//!
//! Bad values never panic: [`Tuning::sanitized`] clamps every value into a
//! range the simulation can use (no zero fire rate, no negative radius).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Why a tuning file could not be used.
#[derive(Debug, thiserror::Error)]
pub enum TuningError {
    #[error("cannot read {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{path}: {message}")]
    Parse { path: PathBuf, message: String },
}

/// All tuning values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Tuning {
    pub input: InputTuning,
    pub camera: CameraTuning,
    pub movement: MoveTuning,
    pub weapon: WeaponTuning,
    pub bolt: BoltTuning,
    pub damage: DamageTuning,
    pub player: PlayerTuning,
    pub dummy: DummyTuning,
    pub hud: HudTuning,
    pub audio: AudioTuning,
    pub viewmodel: ViewmodelTuning,
    pub map: MapTuning,
}

/// Mouse, field of view and display.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InputTuning {
    /// Mouse travel for one full turn, in centimetres (the game-independent
    /// unit: the same value feels the same in every shooter).
    pub cm_per_360: f32,
    /// The mouse's resolution in counts per inch.
    pub mouse_dpi: f32,
    /// Aiming-down-sights sensitivity relative to focal-length matching
    /// (1.0: a mouse move covers the same screen distance near the
    /// crosshair as in hip fire).
    pub ads_sensitivity: f32,
    pub invert_y: bool,
    /// Vertical field of view in degrees (59 is 90 horizontal at 16:9).
    pub fov_vertical_deg: f32,
    pub vsync: bool,
    /// Crouch toggles instead of being held.
    pub crouch_toggle: bool,
}

impl Default for InputTuning {
    fn default() -> Self {
        InputTuning {
            cm_per_360: 30.0,
            mouse_dpi: 800.0,
            ads_sensitivity: 1.0,
            invert_y: false,
            fov_vertical_deg: 59.0,
            vsync: true,
            crouch_toggle: false,
        }
    }
}

impl InputTuning {
    /// Degrees of view rotation per mouse count at hip fire.
    pub fn degrees_per_count(&self) -> f32 {
        360.0 / (self.cm_per_360 / 2.54 * self.mouse_dpi)
    }
}

/// Camera and viewmodel feel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraTuning {
    /// Vertical field of view of the viewmodel camera, in degrees.
    pub viewmodel_fov_deg: f32,
    /// Zoom while aiming down sights (focal length factor).
    pub ads_zoom: f32,
    /// Vertical head bob amplitude at run speed, metres.
    pub bob_height: f32,
    /// Sideways head bob amplitude at run speed, metres.
    pub bob_side: f32,
    /// Head bob while aiming, as a fraction.
    pub ads_bob_scale: f32,
    /// Landing dip per m/s of impact speed, metres.
    pub land_dip_per_speed: f32,
    pub land_dip_max: f32,
    /// Spring rate of the landing dip's return (1/s).
    pub land_dip_return: f32,
    /// Viewmodel lag per degree of mouse turn, degrees.
    pub sway_per_degree: f32,
    pub sway_max_deg: f32,
    pub sway_return: f32,
    /// Camera punch per shot that springs back on its own, degrees.
    pub view_punch_deg: f32,
    pub view_punch_return: f32,
    /// Camera roll while sliding, degrees.
    pub slide_roll_deg: f32,
}

impl Default for CameraTuning {
    fn default() -> Self {
        CameraTuning {
            viewmodel_fov_deg: 50.0,
            ads_zoom: 1.5,
            bob_height: 0.012,
            bob_side: 0.008,
            ads_bob_scale: 0.25,
            land_dip_per_speed: 0.012,
            land_dip_max: 0.12,
            land_dip_return: 9.0,
            sway_per_degree: 0.12,
            sway_max_deg: 3.0,
            sway_return: 10.0,
            view_punch_deg: 0.3,
            view_punch_return: 22.0,
            slide_roll_deg: 2.5,
        }
    }
}

/// The character controller. Speeds in m/s, accelerations in m/s^2 or
/// the Source-style factors noted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MoveTuning {
    pub run_speed: f32,
    pub strafe_speed: f32,
    pub back_speed: f32,
    pub sprint_speed: f32,
    pub walk_speed: f32,
    pub crouch_speed: f32,
    /// Speed while fully aiming down sights, as a fraction.
    pub ads_speed_scale: f32,
    /// Source-style ground acceleration (gains `accel * wish speed` m/s per s).
    pub ground_accel: f32,
    /// Source-style friction (loses `friction * max(speed, stop_speed)` m/s per s).
    pub friction: f32,
    pub stop_speed: f32,
    /// Source-style air acceleration; air speed never grows past the
    /// larger of the take-off speed and the wish speed.
    pub air_accel: f32,
    pub gravity: f32,
    pub jump_height: f32,
    /// Jumping still works this long after leaving the ground, seconds.
    pub coyote_time: f32,
    /// A jump pressed this long before landing still happens, seconds.
    pub jump_buffer: f32,
    pub radius: f32,
    pub stand_height: f32,
    pub crouch_height: f32,
    pub eye_stand: f32,
    pub eye_crouch: f32,
    /// Time constant of the eye height when crouching or standing, seconds.
    pub eye_smooth_time: f32,
    /// Highest step climbed without jumping, metres.
    pub step_height: f32,
    /// Steepest walkable slope, degrees.
    pub max_slope_deg: f32,
    /// Slower than this, crouch does not start a slide.
    pub slide_min_speed: f32,
    /// Speed added when a slide starts.
    pub slide_boost: f32,
    /// The slide's start speed never exceeds this.
    pub slide_max_speed: f32,
    /// Constant deceleration while sliding on flat ground.
    pub slide_decel: f32,
    /// The slide ends (into a crouch) below this speed.
    pub slide_exit_speed: f32,
    /// Seconds after a slide before the next one gets the boost.
    pub slide_cooldown: f32,
    /// Steering acceleration while sliding.
    pub slide_steer: f32,
    /// Highest ledge a mantle climbs, metres above the feet (chest height).
    pub mantle_max_height: f32,
    /// How far ahead a wall may be to mantle it, metres.
    pub mantle_reach: f32,
    /// Seconds a full-height mantle takes.
    pub mantle_time: f32,
    pub mantle_exit_speed: f32,
    /// Distance of one footstep at any speed, metres.
    pub stride_length: f32,
}

impl Default for MoveTuning {
    fn default() -> Self {
        MoveTuning {
            run_speed: 7.0,
            strafe_speed: 5.25,
            back_speed: 5.25,
            sprint_speed: 9.1,
            walk_speed: 3.2,
            crouch_speed: 3.4,
            ads_speed_scale: 0.6,
            ground_accel: 12.0,
            friction: 8.0,
            stop_speed: 3.0,
            air_accel: 2.5,
            gravity: 20.0,
            jump_height: 1.78,
            coyote_time: 0.12,
            jump_buffer: 0.12,
            radius: 0.35,
            stand_height: 1.9,
            crouch_height: 1.4,
            eye_stand: 1.8,
            eye_crouch: 1.3,
            eye_smooth_time: 0.06,
            step_height: 0.45,
            max_slope_deg: 46.0,
            slide_min_speed: 7.5,
            slide_boost: 1.5,
            slide_max_speed: 10.5,
            slide_decel: 6.5,
            slide_exit_speed: 4.0,
            slide_cooldown: 0.6,
            slide_steer: 2.0,
            mantle_max_height: 1.45,
            mantle_reach: 0.6,
            mantle_time: 0.38,
            mantle_exit_speed: 2.5,
            stride_length: 1.9,
        }
    }
}

impl MoveTuning {
    /// Take-off speed that reaches exactly [`MoveTuning::jump_height`].
    pub fn jump_speed(&self) -> f32 {
        (2.0 * self.gravity * self.jump_height).sqrt()
    }

    /// Cosine of the steepest walkable slope: a surface whose normal has
    /// at least this up component can be stood on.
    pub fn walkable_normal_y(&self) -> f32 {
        self.max_slope_deg.to_radians().cos()
    }
}

/// The rifle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WeaponTuning {
    /// Name on the HUD.
    pub name: String,
    pub rounds_per_second: f32,
    pub clip: u32,
    pub reserve: u32,
    /// Reload with rounds left in the clip, seconds.
    pub reload_time: f32,
    /// Reload from an empty clip, seconds.
    pub empty_reload_time: f32,
    /// Seconds after the clip runs dry before reloading on its own.
    pub auto_reload_delay: f32,
    /// Seconds from hip to fully aimed (and back).
    pub ads_time: f32,
    /// Seconds after a sprint ends before the rifle fires.
    pub sprint_to_fire: f32,
    pub spread: SpreadTuning,
    pub recoil: RecoilTuning,
    /// Viewmodel kick per shot: metres back and degrees up.
    pub kick_back: f32,
    pub kick_up_deg: f32,
    pub kick_return: f32,
}

impl Default for WeaponTuning {
    fn default() -> Self {
        WeaponTuning {
            name: "E-11 blaster rifle".into(),
            rounds_per_second: 6.0,
            clip: 50,
            reserve: 300,
            reload_time: 1.5,
            empty_reload_time: 2.0,
            auto_reload_delay: 0.25,
            ads_time: 0.22,
            sprint_to_fire: 0.18,
            spread: SpreadTuning::default(),
            recoil: RecoilTuning::default(),
            kick_back: 0.035,
            kick_up_deg: 2.2,
            kick_return: 18.0,
        }
    }
}

/// Cone of fire: the half-angle in degrees that a shot may leave the
/// crosshair by. Hip values blend into ADS values with the aim amount.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpreadTuning {
    pub hip_base: f32,
    pub ads_base: f32,
    /// Added at run speed (scales with speed).
    pub hip_move: f32,
    pub ads_move: f32,
    /// Added while airborne.
    pub hip_air: f32,
    pub ads_air: f32,
    /// Multiplier while crouched on the ground (sliding counts as moving).
    pub crouch_scale: f32,
    /// Bloom added per shot, and its cap.
    pub bloom_per_shot: f32,
    pub bloom_max: f32,
    /// Bloom counts this much while fully aimed.
    pub ads_bloom_scale: f32,
    /// Seconds after a shot before bloom starts to recover.
    pub bloom_recover_delay: f32,
    /// Bloom recovery, degrees per second.
    pub bloom_recover_rate: f32,
    /// After this long without firing, the next shot is a first shot...
    pub first_shot_time: f32,
    /// ...and its base spread is scaled by this.
    pub first_shot_scale: f32,
}

impl Default for SpreadTuning {
    fn default() -> Self {
        SpreadTuning {
            hip_base: 0.9,
            ads_base: 0.05,
            hip_move: 1.2,
            ads_move: 0.35,
            hip_air: 3.0,
            ads_air: 1.5,
            crouch_scale: 0.8,
            bloom_per_shot: 0.35,
            bloom_max: 2.5,
            ads_bloom_scale: 0.4,
            bloom_recover_delay: 0.2,
            bloom_recover_rate: 5.0,
            first_shot_time: 0.3,
            first_shot_scale: 0.3,
        }
    }
}

/// The recoil pattern: a fixed sequence of camera kicks per shot index
/// (degrees, pitch up and yaw right), the same every spray.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecoilTuning {
    /// Vertical kick of the first `climb_shots` shots.
    pub vertical: f32,
    /// Vertical kick after them (a sustained spray settles).
    pub vertical_late: f32,
    pub climb_shots: u32,
    /// Amplitude of the slow horizontal sway.
    pub horizontal: f32,
    /// Shots per full left-right sway.
    pub horizontal_period: f32,
    /// Constant drift to the right (negative: left).
    pub horizontal_bias: f32,
    /// Per-shot jitter, fixed by `seed` (the pattern stays deterministic).
    pub jitter: f32,
    pub seed: u64,
    pub ads_scale: f32,
    pub crouch_scale: f32,
    /// Seconds after the last shot before the view returns.
    pub recovery_delay: f32,
    /// Rate of the return to the aim point (1/s, exponential).
    pub recovery_speed: f32,
    /// After this long without firing the pattern starts over.
    pub reset_time: f32,
}

impl Default for RecoilTuning {
    fn default() -> Self {
        RecoilTuning {
            vertical: 0.55,
            vertical_late: 0.25,
            climb_shots: 8,
            horizontal: 0.28,
            horizontal_period: 14.0,
            horizontal_bias: 0.04,
            jitter: 0.06,
            seed: 11,
            ads_scale: 0.8,
            crouch_scale: 0.85,
            recovery_delay: 0.2,
            recovery_speed: 6.0,
            reset_time: 0.35,
        }
    }
}

/// Blaster bolts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoltTuning {
    /// m/s (the original bolt flies at 300).
    pub speed: f32,
    /// Bolts vanish after this distance, metres.
    pub max_range: f32,
    /// Length of the bright streak, metres.
    pub length: f32,
    pub thickness: f32,
    /// The streak starts at the viewmodel muzzle and joins the true path
    /// (eye to crosshair) over this distance, metres.
    pub converge_distance: f32,
    /// Linear RGB of the player's bolts, and their emissive brightness
    /// (cd/m^2: the arena's sun is 14,000 lux, so glowing takes thousands).
    pub color: [f32; 3],
    pub brightness: f32,
    /// Speed of the dummies' bolts (slow enough to see coming).
    pub enemy_speed: f32,
    pub enemy_color: [f32; 3],
}

impl Default for BoltTuning {
    fn default() -> Self {
        BoltTuning {
            speed: 600.0,
            max_range: 500.0,
            length: 3.0,
            thickness: 0.03,
            converge_distance: 20.0,
            color: [1.0, 0.12, 0.08],
            brightness: 12_000.0,
            enemy_speed: 150.0,
            enemy_color: [0.15, 1.0, 0.2],
        }
    }
}

/// Damage per bolt by hit zone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DamageTuning {
    pub base: f32,
    pub head: f32,
    pub torso: f32,
    pub limb: f32,
    /// Optional falloff with distance; `None` keeps full damage at any range.
    pub falloff: Option<Falloff>,
}

impl Default for DamageTuning {
    fn default() -> Self {
        DamageTuning { base: 60.0, head: 2.0, torso: 1.0, limb: 0.75, falloff: None }
    }
}

/// Full damage up to `start` metres, `min_scale` of it from `end` on,
/// linear between.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Falloff {
    pub start: f32,
    pub end: f32,
    pub min_scale: f32,
}

/// The player's health.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerTuning {
    pub health: f32,
    /// Seconds without damage before health regenerates (0 rate: never).
    pub regen_delay: f32,
    pub regen_rate: f32,
    /// Seconds before respawning after death.
    pub respawn_time: f32,
}

impl Default for PlayerTuning {
    fn default() -> Self {
        PlayerTuning { health: 400.0, regen_delay: 6.0, regen_rate: 40.0, respawn_time: 2.0 }
    }
}

/// Target dummies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DummyTuning {
    pub health: f32,
    pub respawn_time: f32,
    /// Seconds between shots of the dummies that shoot back.
    pub shooter_interval: f32,
    /// Their aim error, degrees.
    pub shooter_spread_deg: f32,
    pub shooter_damage: f32,
}

impl Default for DummyTuning {
    fn default() -> Self {
        DummyTuning {
            health: 400.0,
            respawn_time: 3.0,
            shooter_interval: 1.5,
            shooter_spread_deg: 0.5,
            shooter_damage: 40.0,
        }
    }
}

/// HUD timings and looks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HudTuning {
    /// Smallest crosshair gap in pixels (at zero spread).
    pub crosshair_min_gap: f32,
    pub crosshair_length: f32,
    pub hit_marker_time: f32,
    pub damage_indicator_time: f32,
}

impl Default for HudTuning {
    fn default() -> Self {
        HudTuning { crosshair_min_gap: 3.0, crosshair_length: 9.0, hit_marker_time: 0.3, damage_indicator_time: 1.6 }
    }
}

/// Sound.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioTuning {
    pub volume: f32,
}

impl Default for AudioTuning {
    fn default() -> Self {
        AudioTuning { volume: 0.5 }
    }
}

/// The real first-person rifle (on a map): where its sight is and how
/// far it sits in front of the eye when aimed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewmodelTuning {
    /// The point the eye looks through when aiming, in the rifle's model
    /// space (metres; +Z along the barrel, +Y up). The rifle model has no
    /// sight hardpoint, so this is tuned by eye.
    pub sight: [f32; 3],
    /// Distance from the eye to the sight point when aimed, metres.
    pub eye_relief: f32,
    /// Offset of the whole viewmodel at the hip, viewmodel camera space
    /// (x right, y up, -z ahead), metres.
    pub hip_offset: [f32; 3],
    /// Vertical field of view of the viewmodel camera for the real rifle,
    /// degrees (the box rifle uses `camera.viewmodel_fov_deg`).
    pub fov_deg: f32,
}

impl Default for ViewmodelTuning {
    fn default() -> Self {
        ViewmodelTuning { sight: [0.0, 0.172, -0.14], eye_relief: 0.2, hip_offset: [0.0, 0.0, 0.0], fov_deg: 55.0 }
    }
}

/// Real maps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MapTuning {
    /// Take the player's rate of fire, clip, reload time, damage, health,
    /// run and strafe speeds, jump and eye heights from the class's
    /// original data (the values above are then overridden); false keeps
    /// this file's values.
    pub unit_stats: bool,
}

impl Default for MapTuning {
    fn default() -> Self {
        MapTuning { unit_stats: true }
    }
}

/// The shipped tuning file, next to this crate's sources.
pub fn default_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("tuning.ron")
}

impl Tuning {
    /// Parses RON text; missing fields keep their defaults. The result is
    /// [sanitized](Tuning::sanitized).
    pub fn from_ron(text: &str, path: &Path) -> Result<Tuning, TuningError> {
        ron::from_str::<Tuning>(text)
            .map(Tuning::sanitized)
            .map_err(|e| TuningError::Parse { path: path.to_path_buf(), message: e.to_string() })
    }

    /// Reads and parses a tuning file.
    pub fn load(path: &Path) -> Result<Tuning, TuningError> {
        let text =
            std::fs::read_to_string(path).map_err(|source| TuningError::Io { path: path.to_path_buf(), source })?;
        // Some Windows editors start UTF-8 files with a byte order mark.
        Tuning::from_ron(text.strip_prefix('\u{feff}').unwrap_or(&text), path)
    }

    /// Every value clamped into a range the simulation can use. NaN
    /// becomes the range's lower end.
    pub fn sanitized(mut self) -> Tuning {
        fn c(v: &mut f32, lo: f32, hi: f32) {
            *v = if v.is_nan() { lo } else { v.clamp(lo, hi) };
        }
        let i = &mut self.input;
        c(&mut i.cm_per_360, 1.0, 1000.0);
        c(&mut i.mouse_dpi, 50.0, 64000.0);
        c(&mut i.ads_sensitivity, 0.05, 10.0);
        c(&mut i.fov_vertical_deg, 30.0, 120.0);

        let cam = &mut self.camera;
        c(&mut cam.viewmodel_fov_deg, 20.0, 120.0);
        c(&mut cam.ads_zoom, 1.0, 8.0);
        for v in [&mut cam.bob_height, &mut cam.bob_side, &mut cam.land_dip_per_speed, &mut cam.land_dip_max] {
            c(v, 0.0, 1.0);
        }
        c(&mut cam.ads_bob_scale, 0.0, 1.0);
        c(&mut cam.sway_per_degree, 0.0, 2.0);
        c(&mut cam.sway_max_deg, 0.0, 30.0);
        c(&mut cam.view_punch_deg, 0.0, 10.0);
        c(&mut cam.slide_roll_deg, -30.0, 30.0);
        for v in [&mut cam.land_dip_return, &mut cam.sway_return, &mut cam.view_punch_return] {
            c(v, 0.1, 200.0);
        }

        let m = &mut self.movement;
        for v in [
            &mut m.run_speed,
            &mut m.strafe_speed,
            &mut m.back_speed,
            &mut m.sprint_speed,
            &mut m.walk_speed,
            &mut m.crouch_speed,
        ] {
            c(v, 0.1, 100.0);
        }
        c(&mut m.ads_speed_scale, 0.05, 1.0);
        c(&mut m.ground_accel, 0.1, 1000.0);
        c(&mut m.friction, 0.0, 1000.0);
        c(&mut m.stop_speed, 0.0, 100.0);
        c(&mut m.air_accel, 0.0, 1000.0);
        c(&mut m.gravity, 0.1, 200.0);
        c(&mut m.jump_height, 0.0, 20.0);
        c(&mut m.coyote_time, 0.0, 2.0);
        c(&mut m.jump_buffer, 0.0, 2.0);
        c(&mut m.radius, 0.05, 2.0);
        c(&mut m.stand_height, 2.0 * m.radius + 0.01, 10.0);
        c(&mut m.crouch_height, 2.0 * m.radius + 0.01, m.stand_height);
        c(&mut m.eye_stand, 0.1, m.stand_height);
        c(&mut m.eye_crouch, 0.1, m.crouch_height);
        c(&mut m.eye_smooth_time, 0.0, 2.0);
        c(&mut m.step_height, 0.0, m.crouch_height * 0.5);
        c(&mut m.max_slope_deg, 1.0, 89.0);
        c(&mut m.slide_min_speed, 0.0, 100.0);
        c(&mut m.slide_boost, 0.0, 100.0);
        c(&mut m.slide_max_speed, 0.1, 100.0);
        c(&mut m.slide_decel, 0.1, 1000.0);
        c(&mut m.slide_exit_speed, 0.0, 100.0);
        c(&mut m.slide_cooldown, 0.0, 10.0);
        c(&mut m.slide_steer, 0.0, 100.0);
        c(&mut m.mantle_max_height, 0.0, 5.0);
        c(&mut m.mantle_reach, 0.05, 3.0);
        c(&mut m.mantle_time, 0.01, 5.0);
        c(&mut m.mantle_exit_speed, 0.0, 50.0);
        c(&mut m.stride_length, 0.1, 10.0);

        let w = &mut self.weapon;
        c(&mut w.rounds_per_second, 0.1, 100.0);
        w.clip = w.clip.max(1);
        c(&mut w.reload_time, 0.0, 30.0);
        c(&mut w.empty_reload_time, 0.0, 30.0);
        c(&mut w.auto_reload_delay, 0.0, 10.0);
        c(&mut w.ads_time, 0.0, 5.0);
        c(&mut w.sprint_to_fire, 0.0, 5.0);
        c(&mut w.kick_back, 0.0, 1.0);
        c(&mut w.kick_up_deg, 0.0, 45.0);
        c(&mut w.kick_return, 0.1, 200.0);
        let s = &mut w.spread;
        for v in [
            &mut s.hip_base,
            &mut s.ads_base,
            &mut s.hip_move,
            &mut s.ads_move,
            &mut s.hip_air,
            &mut s.ads_air,
            &mut s.bloom_per_shot,
            &mut s.bloom_max,
        ] {
            c(v, 0.0, 45.0);
        }
        c(&mut s.crouch_scale, 0.0, 4.0);
        c(&mut s.ads_bloom_scale, 0.0, 4.0);
        c(&mut s.bloom_recover_delay, 0.0, 10.0);
        c(&mut s.bloom_recover_rate, 0.0, 1000.0);
        c(&mut s.first_shot_time, 0.0, 10.0);
        c(&mut s.first_shot_scale, 0.0, 4.0);
        let r = &mut w.recoil;
        c(&mut r.vertical, -20.0, 20.0);
        c(&mut r.vertical_late, -20.0, 20.0);
        c(&mut r.horizontal, -20.0, 20.0);
        c(&mut r.horizontal_period, 1.0, 1000.0);
        c(&mut r.horizontal_bias, -20.0, 20.0);
        c(&mut r.jitter, 0.0, 20.0);
        c(&mut r.ads_scale, 0.0, 4.0);
        c(&mut r.crouch_scale, 0.0, 4.0);
        c(&mut r.recovery_delay, 0.0, 10.0);
        c(&mut r.recovery_speed, 0.0, 1000.0);
        c(&mut r.reset_time, 0.0, 10.0);

        let b = &mut self.bolt;
        c(&mut b.speed, 1.0, 100_000.0);
        c(&mut b.max_range, 1.0, 100_000.0);
        c(&mut b.length, 0.0, 100.0);
        c(&mut b.thickness, 0.001, 1.0);
        c(&mut b.converge_distance, 0.0, 1000.0);
        c(&mut b.brightness, 0.0, 1_000_000.0);
        c(&mut b.enemy_speed, 1.0, 100_000.0);
        for v in b.color.iter_mut().chain(b.enemy_color.iter_mut()) {
            c(v, 0.0, 1.0);
        }

        let d = &mut self.damage;
        for v in [&mut d.base, &mut d.head, &mut d.torso, &mut d.limb] {
            c(v, 0.0, 100_000.0);
        }
        if let Some(f) = &mut d.falloff {
            c(&mut f.start, 0.0, 100_000.0);
            c(&mut f.end, f.start, 100_000.0);
            c(&mut f.min_scale, 0.0, 1.0);
        }

        let p = &mut self.player;
        c(&mut p.health, 1.0, 1_000_000.0);
        c(&mut p.regen_delay, 0.0, 1000.0);
        c(&mut p.regen_rate, 0.0, 1_000_000.0);
        c(&mut p.respawn_time, 0.0, 1000.0);
        let du = &mut self.dummy;
        c(&mut du.health, 1.0, 1_000_000.0);
        c(&mut du.respawn_time, 0.0, 1000.0);
        c(&mut du.shooter_interval, 0.05, 1000.0);
        c(&mut du.shooter_spread_deg, 0.0, 45.0);
        c(&mut du.shooter_damage, 0.0, 1_000_000.0);
        let h = &mut self.hud;
        c(&mut h.crosshair_min_gap, 0.0, 200.0);
        c(&mut h.crosshair_length, 0.0, 200.0);
        c(&mut h.hit_marker_time, 0.0, 10.0);
        c(&mut h.damage_indicator_time, 0.0, 10.0);
        c(&mut self.audio.volume, 0.0, 4.0);
        let v = &mut self.viewmodel;
        for x in v.sight.iter_mut().chain(v.hip_offset.iter_mut()) {
            c(x, -2.0, 2.0);
        }
        c(&mut v.eye_relief, 0.0, 2.0);
        c(&mut v.fov_deg, 20.0, 120.0);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_file_matches_defaults() {
        let path = default_path();
        let loaded = Tuning::load(&path).expect("the shipped tuning file parses");
        assert_eq!(loaded, Tuning::default(), "assets/tuning.ron and Tuning::default() differ");
        assert_eq!(Tuning::default().sanitized(), Tuning::default(), "the defaults are inside the clamps");
    }

    #[test]
    fn partial_file_keeps_defaults() {
        let t = Tuning::from_ron("(weapon: (rounds_per_second: 10.0))", Path::new("x.ron")).unwrap();
        assert_eq!(t.weapon.rounds_per_second, 10.0);
        assert_eq!(t.weapon.clip, 50);
        assert_eq!(t.movement, MoveTuning::default());
    }

    #[test]
    fn bad_values_are_clamped_and_bad_text_is_an_error() {
        let t =
            Tuning::from_ron("(weapon: (rounds_per_second: 0.0, clip: 0), movement: (radius: -1.0))", Path::new("x"))
                .unwrap();
        assert!(t.weapon.rounds_per_second > 0.0);
        assert_eq!(t.weapon.clip, 1);
        assert!(t.movement.radius > 0.0);
        assert!(matches!(Tuning::from_ron("(weapon: (", Path::new("x")), Err(TuningError::Parse { .. })));
        assert!(matches!(Tuning::load(Path::new("no/such/file.ron")), Err(TuningError::Io { .. })));
    }

    #[test]
    fn byte_order_mark_is_ignored() {
        let path = std::env::temp_dir().join(format!("battle-tuning-bom-{}.ron", std::process::id()));
        std::fs::write(&path, "\u{feff}(weapon: (clip: 30))").unwrap();
        let loaded = Tuning::load(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded.unwrap().weapon.clip, 30);
    }

    #[test]
    fn derived_values() {
        let i = InputTuning::default();
        // 30 cm at 800 counts per inch is 9449 counts per turn.
        assert!((i.degrees_per_count() * 9448.8 - 360.0).abs() < 0.1);
        let m = MoveTuning::default();
        assert!((m.jump_speed() - (2.0f32 * 20.0 * 1.78).sqrt()).abs() < 1e-5);
    }
}
