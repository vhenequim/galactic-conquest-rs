//! The simulation's tuning: the character controller, the rifle, bolts,
//! damage and soldier health, plus the Conquest and separation numbers S2
//! adds. Every struct is `#[serde(default)]`, so the app's tuning file
//! (`crates/battle/assets/tuning.ron`, owned by `battle::tuning::Tuning`)
//! may set only the values it changes.
//!
//! The base numbers come from the original data: `imp_inf_rifleman` (run
//! 7.0 m/s, strafe 5.25, jump 1.78 m, eye 1.8/1.3 m, 400 HP) and
//! `imp_weap_inf_rifle` (6 shots/s, clip 50, reload 1.5 s, 60 damage).
//!
//! Gunplay follows `docs/design/tactical-brainstorm.md` (T1 and T2): a
//! reliable first shot, bloom that recovers between shots, a strong
//! CS-style penalty for shooting on the move (none below a quarter of run
//! speed), and lethal rifles (160 HP riflemen). The two factions' rifles
//! differ on purpose ([`ClassTuning`], keyed by class in
//! [`SimTuning::classes`] and applied over the original unit numbers): the
//! E-11 is steady and kills fastest on the body, the A280 kicks harder and
//! kills with one headshot.
//!
//! The Clone Wars classes (`docs/design/clone-wars.md` section 3) have
//! their blocks here too: the clone's DC-15A taps heads, the B1's E-5
//! sprays and hits hard, the B2 is slow and takes four torso hits. Their
//! blocks also carry what a class changes beyond the rifle: its kill-feed
//! name, a movement patch, a fire point for a gun built into the body,
//! the damage it takes per zone, what its death costs in tickets and how
//! much suppression reaches it. CW1a only records those; the match reads
//! the name and the speeds now and the rest from CW1b on.

use std::collections::BTreeMap;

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
            kick_up_deg: 1.0,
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
    /// Added at run speed: nothing up to `move_threshold` of run speed,
    /// then linear to the full value at run speed (and on to 1.5x faster).
    pub hip_move: f32,
    /// Added while aimed, full at `ads_move_speed` of run speed.
    pub ads_move: f32,
    /// Fraction of run speed below which moving costs no accuracy (stop,
    /// or counter-strafe, and shoot).
    pub move_threshold: f32,
    /// Fraction of run speed where the aimed penalty is full: the fastest
    /// a soldier moves aimed (`MoveTuning::ads_speed_scale`), so stop or
    /// miss holds with the sights up too.
    pub ads_move_speed: f32,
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
            hip_base: 0.45,
            ads_base: 0.02,
            hip_move: 3.0,
            ads_move: 1.2,
            move_threshold: 0.25,
            ads_move_speed: 0.6,
            hip_air: 5.0,
            ads_air: 3.0,
            crouch_scale: 0.75,
            bloom_per_shot: 0.22,
            bloom_max: 1.6,
            ads_bloom_scale: 0.4,
            bloom_recover_delay: 0.12,
            bloom_recover_rate: 3.0,
            first_shot_time: 0.25,
            first_shot_scale: 0.8,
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
            vertical: 0.38,
            vertical_late: 0.18,
            climb_shots: 6,
            horizontal: 0.18,
            horizontal_period: 14.0,
            horizontal_bias: 0.02,
            jitter: 0.06,
            seed: 11,
            ads_scale: 0.8,
            crouch_scale: 0.8,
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
    /// The original data's health of a class is scaled by this (the
    /// original rifleman's 400 HP: 160). A class block's `health` wins.
    pub unit_health_scale: f32,
    /// Seconds without damage before health regenerates (0 rate: never).
    pub regen_delay: f32,
    pub regen_rate: f32,
    /// Seconds before respawning after death.
    pub respawn_time: f32,
}

impl Default for PlayerTuning {
    fn default() -> Self {
        PlayerTuning { health: 160.0, unit_health_scale: 0.4, regen_delay: 6.0, regen_rate: 40.0, respawn_time: 2.0 }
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

/// Everything a match needs ([`crate::classes::ClassSpec`] starts from
/// these, applies the class's original stats and then its class block).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    /// Per-class blocks (the factions' rifles), by lowercase class name,
    /// applied over the original unit numbers.
    pub classes: BTreeMap<String, ClassTuning>,
}

impl Default for SimTuning {
    fn default() -> Self {
        SimTuning {
            movement: MoveTuning::default(),
            weapon: WeaponTuning::default(),
            bolt: BoltTuning::default(),
            damage: DamageTuning::default(),
            soldier: PlayerTuning::default(),
            conquest: ConquestTuning::default(),
            separation: SeparationTuning::default(),
            classes: default_classes(),
        }
    }
}

/// The two factions' rifles (`docs/design/tactical-brainstorm.md`, 2.3 to
/// 2.5 and the decisions of section 8), and the three Clone Wars classes
/// ([`clone_wars_classes`]).
pub fn default_classes() -> BTreeMap<String, ClassTuning> {
    let e11 = ClassTuning {
        health: Some(160.0),
        damage: DamagePatch {
            base: Some(60.0),
            head: Some(2.0),
            torso: Some(1.0),
            limb: Some(0.84),
            falloff: Some(Some(Falloff { start: 40.0, end: 80.0, min_scale: 0.8 })),
        },
        spread: SpreadPatch { bloom_per_shot: Some(0.22), bloom_max: Some(1.6), ..Default::default() },
        recoil: RecoilPatch {
            vertical: Some(0.38),
            vertical_late: Some(0.18),
            climb_shots: Some(6),
            horizontal: Some(0.18),
            horizontal_bias: Some(0.02),
            ..Default::default()
        },
        bots: BotRifleTuning::default(),
        ..Default::default()
    };
    let a280 = ClassTuning {
        health: Some(160.0),
        damage: DamagePatch {
            base: Some(75.0),
            head: Some(2.5),
            torso: Some(1.0),
            limb: Some(0.75),
            falloff: Some(None),
        },
        spread: SpreadPatch { bloom_per_shot: Some(0.40), bloom_max: Some(2.0), ..Default::default() },
        recoil: RecoilPatch {
            vertical: Some(0.70),
            vertical_late: Some(0.30),
            climb_shots: Some(5),
            horizontal: Some(0.30),
            horizontal_bias: Some(-0.05),
            ..Default::default()
        },
        bots: BotRifleTuning {
            close_burst: [3, 5],
            mid_burst: [2, 3],
            long_burst: [1, 2],
            head_chance_bonus: [0.3, 1.0, 1.0, 1.0],
            head_range: 80.0,
            pause_scale: [0.8, 0.6, 0.5, 0.3],
        },
        ..Default::default()
    };
    let mut classes = BTreeMap::from([("imp_inf_rifleman".to_string(), e11), ("all_inf_rifleman".to_string(), a280)]);
    classes.extend(clone_wars_classes());
    classes
}

/// The B2's health: four DC-15A torso hits (`clone-wars.md` D2, decided
/// 2026-11-04). The fallback is [`B2_HEALTH_FALLBACK`].
pub const B2_HEALTH: f32 = 265.0;

/// The B2's health if four torso hits prove too many: three hits, with a
/// head taken at x0.7 instead of x0.5.
pub const B2_HEALTH_FALLBACK: f32 = 190.0;

/// The share of suppression that reaches a droid: they resist it at half
/// strength, they are not immune (`clone-wars.md` question 6, decided
/// 2026-11-04).
pub const DROID_SUPPRESSION: f32 = 0.5;

/// The range within which bots aim at a B1's head: none. Measured with
/// `battle-lab duel --era cw --pair clone-b1` (1,000 trials, normal), a
/// clone aiming at the chest deals more damage per shot than one aiming at
/// the head at 5 to 50 m: 18.0 against 12.5 at 15 m, 12.7 against 8.9 at
/// 30 m, 8.7 against 6.0 at 50 m (elite at 10 m: 44.2 against 25.0).
pub const B1_HEAD_AIM_RANGE: f32 = 0.0;

/// A droid's flinch: none. It neither jumps its aim nor plays a hit
/// reaction when hit, and the app draws no flinch (`clone-wars.md` 7.2).
pub const DROID_FLINCH: f32 = 0.0;

/// The three Clone Wars classes (`docs/design/clone-wars.md` section 3,
/// with the decisions of 2026-11-04): the clone rifleman with the DC-15A
/// (`rep_inf_ep3_rifleman`), the B1 with the E-5 (`cis_inf_marine`) and
/// the B2 with its wrist blaster (`cis_inf_rifleman`). Values the original
/// data sets (rates, clips, the B2's 90 damage) come from the units.
pub fn clone_wars_classes() -> BTreeMap<String, ClassTuning> {
    let dc15a = ClassTuning {
        name: Some("DC-15A blaster rifle".into()),
        health: Some(160.0),
        movement: MovementPatch {
            run_speed: Some(7.0),
            strafe_speed: None,
            back_speed: None,
            sprint_speed: Some(9.1),
            can_sprint: Some(true),
            can_slide: Some(true),
            can_crouch: Some(true),
            turn_limit_deg: None,
        },
        damage: DamagePatch {
            base: Some(75.0),
            head: Some(2.5),
            torso: Some(1.0),
            limb: Some(0.75),
            falloff: Some(None),
        },
        spread: SpreadPatch { bloom_per_shot: Some(0.32), bloom_max: Some(1.8), ..Default::default() },
        recoil: RecoilPatch {
            vertical: Some(0.55),
            vertical_late: Some(0.25),
            climb_shots: Some(5),
            horizontal: Some(0.20),
            horizontal_bias: Some(0.0),
            ..Default::default()
        },
        bots: BotRifleTuning {
            close_burst: [3, 5],
            mid_burst: [2, 3],
            long_burst: [1, 2],
            head_chance_bonus: [0.3, 1.0, 1.0, 1.0],
            head_range: 80.0,
            pause_scale: [0.8, 0.6, 0.5, 0.3],
        },
        ticket_cost: Some(1.0),
        call_sign: Some(CallSign { prefix: "CT-".into(), digits: 4 }),
        role: Some(ClassRole::Rifleman),
        body: Some(BodyKind::Organic),
        regen_cap: Some(CLONE_REGEN_CAP),
        ..Default::default()
    };
    let e5 = ClassTuning {
        name: Some("E-5 blaster rifle".into()),
        health: Some(120.0),
        movement: MovementPatch {
            run_speed: Some(6.3),
            strafe_speed: None,
            back_speed: None,
            sprint_speed: Some(8.2),
            can_sprint: Some(true),
            can_slide: Some(true),
            // Until part B's screenshot check of the borrowed human crouch.
            can_crouch: Some(true),
            turn_limit_deg: None,
        },
        damage: DamagePatch {
            base: Some(85.0),
            head: Some(1.35),
            torso: Some(1.0),
            limb: Some(0.75),
            falloff: Some(Some(Falloff { start: 30.0, end: 60.0, min_scale: 0.75 })),
        },
        // The spray gun (balance step 2): a loose aimed cone, and bloom that
        // grows fast, counts in full with the sights up and caps high, so a
        // long burst sprays and a bot waits for it to settle.
        spread: SpreadPatch {
            hip_base: Some(0.9),
            ads_base: Some(0.5),
            first_shot_scale: Some(1.0),
            bloom_per_shot: Some(1.0),
            bloom_max: Some(5.0),
            ads_bloom_scale: Some(1.0),
            ..Default::default()
        },
        recoil: RecoilPatch {
            vertical: Some(0.45),
            vertical_late: Some(0.25),
            climb_shots: Some(6),
            horizontal: Some(0.35),
            horizontal_bias: Some(0.0),
            jitter: Some(0.10),
            ..Default::default()
        },
        bots: BotRifleTuning {
            // Long sprays up close (a lone B1 wins at 10 to 15 m), short
            // bursts at range (it loses there; gate C9).
            close_burst: [8, 12],
            mid_burst: [8, 12],
            long_burst: [3, 6],
            head_chance_bonus: [0.0; 4],
            head_range: 30.0,
            // Bots wait out the bloom (normal: in full).
            pause_scale: [1.0, 1.0, 0.8, 0.6],
        },
        ticket_cost: Some(0.5),
        suppression: Some(DROID_SUPPRESSION),
        flinch: Some(DROID_FLINCH),
        call_sign: Some(CallSign { prefix: "B1-".into(), digits: 3 }),
        // Clone bots aim at a B1's chest at every range: a head tap is
        // worth 2.5 torso hits, but the head is so small that the chest
        // deals more per shot (`clone-wars.md` 12.2, balance step 1).
        head_aim_range: Some(B1_HEAD_AIM_RANGE),
        role: Some(ClassRole::Rifleman),
        body: Some(BodyKind::Droid),
        regen_rate: Some(0.0),
        ..Default::default()
    };
    let b2 = ClassTuning {
        name: Some("B2 wrist blaster".into()),
        health: Some(B2_HEALTH),
        movement: MovementPatch {
            run_speed: Some(4.2),
            strafe_speed: Some(B2_SIDE_SPEED),
            back_speed: Some(B2_SIDE_SPEED),
            sprint_speed: None,
            can_sprint: Some(false),
            can_slide: Some(false),
            can_crouch: Some(false),
            turn_limit_deg: None,
        },
        damage: DamagePatch {
            base: Some(90.0),
            head: Some(1.0),
            torso: Some(1.0),
            limb: Some(0.65),
            falloff: Some(Some(Falloff { start: 30.0, end: 60.0, min_scale: 0.8 })),
        },
        spread: SpreadPatch {
            hip_base: Some(1.2),
            ads_base: Some(1.2),
            bloom_per_shot: Some(0.30),
            bloom_max: Some(1.8),
            ..Default::default()
        },
        taken: TakenPatch { head: Some(0.5), ..Default::default() },
        fire_point: Some(FirePoint { joint: "bone_r_forearm".into(), offset: B2_FIRE_POINT, forward: B2_FIRE_FORWARD }),
        ticket_cost: Some(1.0),
        suppression: Some(DROID_SUPPRESSION),
        flinch: Some(DROID_FLINCH),
        call_sign: Some(CallSign { prefix: "B2-".into(), digits: 3 }),
        role: Some(ClassRole::Armour),
        body: Some(BodyKind::Droid),
        regen_rate: Some(0.0),
        ..Default::default()
    };
    let mut classes = BTreeMap::from([
        ("rep_inf_ep3_rifleman".to_string(), dc15a),
        ("cis_inf_marine".to_string(), e5),
        ("cis_inf_rifleman".to_string(), b2),
    ]);
    classes.extend(s3_classes());
    classes
}

/// Clone regeneration stops at half health (CW2a, `s3-classes.md` 1.3).
pub const CLONE_REGEN_CAP: f32 = 0.5;

/// The six S3 classes (`docs/design/s3-classes.md` 1.4): what the class
/// block decides (health, speed, tickets, call sign, droid traits, role).
/// Every clone class has the rifleman's 160 HP and every B1-bodied class
/// the B1's 120: classes differ by kit and speed, not health (the ODF's
/// 300 and 550 would break the 2-to-3-hit rule). Their weapons are the arms
/// module's table (`crate::arms::arms_for`), not these blocks; until it
/// lands, each fires its original primary with the unit's numbers.
pub fn s3_classes() -> BTreeMap<String, ClassTuning> {
    let clone = |name: &str, run: f32, sprint: f32, role: ClassRole| ClassTuning {
        name: Some(name.into()),
        health: Some(160.0),
        movement: MovementPatch { run_speed: Some(run), sprint_speed: Some(sprint), ..Default::default() },
        ticket_cost: Some(1.0),
        call_sign: Some(CallSign { prefix: "CT-".into(), digits: 4 }),
        role: Some(role),
        body: Some(BodyKind::Organic),
        regen_cap: Some(CLONE_REGEN_CAP),
        ..Default::default()
    };
    let b1 = |name: &str, run: f32, sprint: f32, role: ClassRole| ClassTuning {
        name: Some(name.into()),
        health: Some(120.0),
        movement: MovementPatch { run_speed: Some(run), sprint_speed: Some(sprint), ..Default::default() },
        ticket_cost: Some(0.5),
        suppression: Some(DROID_SUPPRESSION),
        flinch: Some(DROID_FLINCH),
        call_sign: Some(CallSign { prefix: "B1-".into(), digits: 3 }),
        head_aim_range: Some(B1_HEAD_AIM_RANGE),
        role: Some(role),
        body: Some(BodyKind::Droid),
        regen_rate: Some(0.0),
        ..Default::default()
    };
    BTreeMap::from([
        // ODF run 7.0: the rifleman's speeds.
        ("rep_inf_ep3_engineer".to_string(), clone("Blaster shotgun", 7.0, 9.1, ClassRole::Medic)),
        // ODF run 8.0; sprint 1.3 x run, as the rifleman's.
        ("rep_inf_ep3_sniper".to_string(), clone("Sniper rifle", 8.0, 10.4, ClassRole::Sniper)),
        // ODF run 6.0.
        ("rep_inf_ep3_rocketeer".to_string(), clone("Rocket launcher", 6.0, 7.8, ClassRole::Heavy)),
        // B1 bodies run at 0.9 of the ODF (as the B1 rifleman: 6.3 of 7).
        ("cis_inf_engineer".to_string(), b1("Blaster shotgun", 6.3, 8.2, ClassRole::Engineer)),
        ("cis_inf_sniper".to_string(), b1("Sniper rifle", 7.2, 9.4, ClassRole::Sniper)),
        ("cis_inf_rocketeer".to_string(), b1("Rocket launcher", 5.4, 7.0, ClassRole::Heavy)),
    ])
}

/// The B2's strafe and backward speed, m/s: 0.75 of its 4.2 m/s walk, the
/// shared ratio (5.25 against 7), so it never moves sideways or backwards
/// faster than forwards.
pub const B2_SIDE_SPEED: f32 = 3.15;

/// Where the B2's bolts leave its wrist blaster, in the frame of
/// `bone_r_forearm` on the `sbdroid` rig (metres, scene space): the wrist
/// end of the forearm's own vertices, 0.42 m from the elbow, as the
/// `soldier` crate measures it (`soldier::firepoint`; the install test
/// `the_b2_fire_point_matches_the_model` checks the two agree).
pub const B2_FIRE_POINT: [f32; 3] = [0.424, -0.015, -0.024];

/// The B2's barrel direction in the frame of `bone_r_forearm`: along the
/// forearm, elbow to wrist (`soldier::firepoint::BodyFirePoint`'s +Z, in
/// the joint's frame).
pub const B2_FIRE_FORWARD: [f32; 3] = [1.0, 0.0, 0.0];

/// Optional values over a struct: each `Some` replaces the struct's field.
macro_rules! patch {
    ($(#[$meta:meta])* $name:ident for $target:ty { $($field:ident: $ty:ty),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
        #[serde(default)]
        pub struct $name {
            $(pub $field: Option<$ty>,)*
        }

        impl $name {
            /// Writes every value set here into `to`.
            pub fn apply(&self, to: &mut $target) {
                $(if let Some(v) = &self.$field {
                    to.$field = v.clone();
                })*
            }

            /// Every value set here, replaced by `from`'s (to write back
            /// clamped values).
            pub fn refresh(&mut self, from: &$target) {
                $(if self.$field.is_some() {
                    self.$field = Some(from.$field.clone());
                })*
            }
        }
    };
}

patch! {
    /// Spread values a class sets over the shared [`SpreadTuning`].
    SpreadPatch for SpreadTuning {
        hip_base: f32, ads_base: f32, hip_move: f32, ads_move: f32, move_threshold: f32, ads_move_speed: f32,
        hip_air: f32,
        ads_air: f32, crouch_scale: f32, bloom_per_shot: f32, bloom_max: f32, ads_bloom_scale: f32,
        bloom_recover_delay: f32, bloom_recover_rate: f32, first_shot_time: f32, first_shot_scale: f32,
    }
}

patch! {
    /// Recoil values a class sets over the shared [`RecoilTuning`].
    RecoilPatch for RecoilTuning {
        vertical: f32, vertical_late: f32, climb_shots: u32, horizontal: f32, horizontal_period: f32,
        horizontal_bias: f32, jitter: f32, seed: u64, ads_scale: f32, crouch_scale: f32, recovery_delay: f32,
        recovery_speed: f32, reset_time: f32,
    }
}

patch! {
    /// Damage values a class sets over the shared [`DamageTuning`]
    /// (`falloff: Some(None)` turns a shared falloff off).
    DamagePatch for DamageTuning {
        base: f32, head: f32, torso: f32, limb: f32, falloff: Option<Falloff>,
    }
}

/// How bots fire one class's rifle: burst lengths by range, how much more
/// often they aim at the head than their level's `head_chance`, and how
/// long they pause between bursts. Bots read only their own class.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BotRifleTuning {
    /// Shots per burst (fewest, most) within 12 m, from 12 to 25 m, and
    /// beyond 25 m.
    pub close_burst: [u32; 2],
    pub mid_burst: [u32; 2],
    pub long_burst: [u32; 2],
    /// Chance per engagement of aiming at the head when the bot aims down
    /// sights, at any target (on top of its level's `head_chance` at slow
    /// targets; a hip spray at a head mostly misses), per level: easy,
    /// normal, hard, elite. The A280's grows with skill: its one-shot
    /// headshot is the Rebels' edge, and easy bots stay forgiving.
    pub head_chance_bonus: [f32; 4],
    /// Bots aim at the head only within this range, metres.
    pub head_range: f32,
    /// Scales the pause between bursts that waits for bloom to recover,
    /// per level (easy, normal, hard, elite).
    pub pause_scale: [f32; 4],
}

impl Default for BotRifleTuning {
    /// The E-11's: sprays up close, bursts of 4 to 6 at range.
    fn default() -> Self {
        BotRifleTuning {
            close_burst: [6, 10],
            mid_burst: [4, 8],
            long_burst: [4, 6],
            head_chance_bonus: [0.0; 4],
            head_range: 30.0,
            pause_scale: [1.0; 4],
        }
    }
}

/// One class's own numbers over the shared ones: health, damage, spread,
/// recoil and how bots handle its rifle. Applied after the original unit
/// numbers, so they win over them.
///
/// The Clone Wars added the rest (`docs/design/clone-wars.md` section 3).
/// The match applies all of it from CW1b: `name`, the movement (speeds,
/// no sprint, no slide, no crouch), `taken` at the damage call,
/// `ticket_cost` in half tickets, `flinch`, the call sign; the bots read
/// `suppression` and `flinch`; `fire_point` is the app's (the sim fires
/// from the eye).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ClassTuning {
    /// The weapon's name in the kill feed and on the HUD ("DC-15A blaster
    /// rifle"); its first word is the short name.
    pub name: Option<String>,
    pub health: Option<f32>,
    pub movement: MovementPatch,
    pub damage: DamagePatch,
    /// Damage this class takes per zone, on top of the shooter's (the B2's
    /// sunk head: x0.5).
    pub taken: TakenPatch,
    pub spread: SpreadPatch,
    pub recoil: RecoilPatch,
    pub bots: BotRifleTuning,
    /// Where bolts leave a gun with no weapon model (the B2's wrist
    /// blaster).
    pub fire_point: Option<FirePoint>,
    /// Tickets the team loses when one dies (1 when unset; a B1 0.5).
    pub ticket_cost: Option<f32>,
    /// The share of suppression that reaches this class (1 when unset;
    /// droids 0.5).
    pub suppression: Option<f32>,
    /// How much a hit makes this class flinch (1 when unset; droids 0: no
    /// aim flinch, no hit reaction clip, no flinch drawn).
    pub flinch: Option<f32>,
    /// Bots aim at this class's head only within this range, metres, on
    /// top of the shooter's rifle `head_range` (unset: no limit of its own).
    /// A target-side rule: the B1's small head is worth a DC-15A tap up
    /// close, its chest beyond (`clone-wars.md` 7.1).
    pub head_aim_range: Option<f32>,
    /// The kill feed's call sign: `CT-` and 4 digits drawn from the seed
    /// (unset: the side and the soldier's number, `IMP-01`).
    pub call_sign: Option<CallSign>,
    /// S3: what the class does in a squad (unset: rifleman). Bots, class
    /// limits and the spawn screen read it.
    pub role: Option<ClassRole>,
    /// S3: flesh or metal (unset: organic). Only droids are repaired.
    pub body: Option<BodyKind>,
    /// S3: regeneration stops at this share of max health (unset: 1;
    /// clones 0.5). Read from the t3-support module on.
    pub regen_cap: Option<f32>,
    /// S3: regeneration per second over the shared one (droids 0). Read
    /// from the t3-support module on.
    pub regen_rate: Option<f32>,
}

/// What a class does in a squad (S3, `docs/design/s3-classes.md` 1.4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ClassRole {
    #[default]
    Rifleman,
    /// The clone engineer: the 2 s full revive and the dispenser.
    Medic,
    /// The B1 engineer: the repair beam.
    Engineer,
    Sniper,
    /// The rocket launcher.
    Heavy,
    /// The B2.
    Armour,
}

/// What a class's body is made of (S3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BodyKind {
    #[default]
    Organic,
    Droid,
}

/// A class's call sign: a prefix and a number of random digits (CT-5597,
/// B1-214).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallSign {
    pub prefix: String,
    pub digits: u8,
}

impl ClassTuning {
    /// How much a hit makes this class flinch (0 none, 1 a clone's).
    pub fn flinch_scale(&self) -> f32 {
        self.flinch.filter(|f| f.is_finite()).map_or(1.0, |f| f.max(0.0))
    }

    /// Half tickets a death of this class costs: `ticket_cost` x 2, rounded,
    /// at least 1 (a clone 2, a B1 1).
    pub fn ticket_halves(&self) -> u32 {
        ((self.ticket_cost() * 2.0).round() as u32).max(1)
    }

    /// Tickets a death of this class costs.
    pub fn ticket_cost(&self) -> f32 {
        self.ticket_cost.filter(|t| t.is_finite() && *t >= 0.0).unwrap_or(1.0)
    }

    /// The share of suppression that reaches this class.
    pub fn suppression_scale(&self) -> f32 {
        self.suppression.filter(|s| s.is_finite()).map_or(1.0, |s| s.clamp(0.0, 1.0))
    }

    /// The range within which bots aim at this class's head, metres
    /// (infinite when unset).
    pub fn head_aim_range(&self) -> f32 {
        self.head_aim_range.filter(|r| !r.is_nan()).map_or(f32::INFINITY, |r| r.max(0.0))
    }
}

/// A class's own movement over the shared [`MoveTuning`] (the original
/// unit numbers set run speed to 7 m/s for every class).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MovementPatch {
    /// m/s.
    pub run_speed: Option<f32>,
    pub strafe_speed: Option<f32>,
    pub back_speed: Option<f32>,
    pub sprint_speed: Option<f32>,
    /// May the class sprint, and slide (crouching from a sprint)? Unset:
    /// yes. The B2 does neither: [`MovementPatch::apply`] holds its sprint
    /// at its run speed and never lets a slide start.
    pub can_sprint: Option<bool>,
    pub can_slide: Option<bool>,
    /// May the class crouch? Unset: yes. The B2 never ducks (`clone-wars.md`
    /// 3.3); a class that cannot crouch cannot slide either.
    pub can_crouch: Option<bool>,
    /// The player's turn limit, degrees per second (unset: none). Bot turn
    /// rates live in `battle-ai`'s profiles.
    pub turn_limit_deg: Option<f32>,
}

impl MovementPatch {
    /// Write the speeds set here into `to`. A class that may not sprint
    /// sprints at its run speed, and one that may not slide never starts a
    /// slide (its slide threshold is out of reach).
    pub fn apply(&self, to: &mut MoveTuning) {
        let ok = |v: &Option<f32>| v.filter(|v| v.is_finite() && *v > 0.0);
        if let Some(v) = ok(&self.run_speed) {
            to.run_speed = v;
        }
        if let Some(v) = ok(&self.strafe_speed) {
            to.strafe_speed = v;
        }
        if let Some(v) = ok(&self.back_speed) {
            to.back_speed = v;
        }
        if let Some(v) = ok(&self.sprint_speed) {
            to.sprint_speed = v;
        }
        if !self.can_sprint() {
            to.sprint_speed = to.run_speed;
        }
        if !self.can_slide() {
            to.slide_min_speed = f32::MAX;
        }
    }

    pub fn can_sprint(&self) -> bool {
        self.can_sprint.unwrap_or(true)
    }

    pub fn can_slide(&self) -> bool {
        self.can_slide.unwrap_or(true) && self.can_sprint() && self.can_crouch()
    }

    pub fn can_crouch(&self) -> bool {
        self.can_crouch.unwrap_or(true)
    }
}

/// The damage a class takes per zone, as multipliers on whatever hits it
/// (the target's side; [`DamageTuning`] is the shooter's). Unset zones
/// take x1.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TakenPatch {
    pub head: Option<f32>,
    pub torso: Option<f32>,
    pub limb: Option<f32>,
    /// Reserved for S3's grenades; unset.
    pub explosive: Option<f32>,
}

impl TakenPatch {
    /// The multiplier on a bolt that hits `zone`.
    pub fn of(&self, zone: crate::hitbox::Zone) -> f32 {
        let v = match zone {
            crate::hitbox::Zone::Head => self.head,
            crate::hitbox::Zone::Torso => self.torso,
            crate::hitbox::Zone::Limb => self.limb,
        };
        v.filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(1.0)
    }
}

/// A point on the class's skeleton that bolts leave from: a joint, the
/// point in the joint's frame and the barrel's direction in that frame
/// (metres, scene space). The B2's barrel runs along its forearm, which is
/// the forearm joint's +X, not its +Z: bolts fire along `forward`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FirePoint {
    pub joint: String,
    pub offset: [f32; 3],
    /// Unit vector along the barrel, in the joint's frame.
    pub forward: [f32; 3],
}
