//! The simulation's tuning: the character controller, the rifle, bolts,
//! damage and soldier health, plus the Conquest and separation numbers S2
//! adds. Every struct is `#[serde(default)]`, so the app's tuning file
//! (`crates/battle/assets/tuning.ron`, owned by `battle::tuning::Tuning`)
//! may set only the values it changes.
//!
//! The base numbers come from the original data: `imp_inf_rifleman` (run
//! 7.0 m/s, strafe 5.25, jump 1.78 m, eye 1.8/1.3 m, 400 HP) and
//! `imp_weap_inf_rifle` (6 shots/s, clip 50, reload 1.5 s, 60 damage).

use serde::{Deserialize, Serialize};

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

/// Conquest numbers that are not in the scene data. The post class times
/// (`CaptureTime 10`, `NeutralizeTime 12` on `com_bldg_controlzone`) are
/// the defaults for posts whose class does not set them; the rest are our
/// choices, not the original's (the original scaling with capturers, idle
/// behaviour and bleed values are unknown).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConquestTuning {
    /// Seconds for one soldier to capture a neutral post.
    pub capture_time: f32,
    /// Seconds for one soldier to neutralise an enemy post.
    pub neutralize_time: f32,
    /// Capture rate multiplier per capturer beyond the first...
    pub extra_capturer_rate: f32,
    /// ...up to this multiplier.
    pub max_capture_rate: f32,
    /// With nobody inside, the charge returns towards the owner's state at
    /// this fraction per second.
    pub idle_return_rate: f32,
    /// Every post's bleed value (the engine's `GetCommandPostBleedValue` is
    /// not in the data).
    pub bleed_value: f32,
    /// Seconds from death until a soldier may spawn again (player and bots).
    pub respawn_wait: f32,
    /// A spawn point is free when no soldier stands within this, metres.
    pub spawn_clear_radius: f32,
    /// At the start, soldiers spawn in waves spread over this many seconds.
    pub start_wave_seconds: f32,
}

impl Default for ConquestTuning {
    fn default() -> Self {
        ConquestTuning {
            capture_time: 10.0,
            neutralize_time: 12.0,
            extra_capturer_rate: 0.5,
            max_capture_rate: 3.0,
            idle_return_rate: 0.1,
            bleed_value: 1.0,
            respawn_wait: 5.0,
            spawn_clear_radius: 1.0,
            start_wave_seconds: 3.0,
        }
    }
}

/// Soft separation between soldiers: overlapping capsules push apart,
/// through collide-and-slide so nobody is pushed into a wall.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SeparationTuning {
    /// Push speed per metre of overlap, 1/s.
    pub gain: f32,
    /// Fastest push, m/s.
    pub max_speed: f32,
}

impl Default for SeparationTuning {
    fn default() -> Self {
        SeparationTuning { gain: 6.0, max_speed: 2.0 }
    }
}

/// Everything a match needs, apart from per-class numbers
/// ([`crate::classes::ClassSpec`] starts from these and applies the
/// class's original stats).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SimTuning {
    pub movement: MoveTuning,
    pub weapon: WeaponTuning,
    pub bolt: BoltTuning,
    pub damage: DamageTuning,
    /// Health, regeneration and respawn of every soldier (the S1 player's).
    pub soldier: PlayerTuning,
    pub conquest: ConquestTuning,
    pub separation: SeparationTuning,
}
