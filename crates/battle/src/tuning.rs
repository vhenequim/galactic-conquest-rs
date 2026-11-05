//! Every number that shapes the feel of the shooter, in one RON file
//! (`crates/battle/assets/tuning.ron`) that the game reloads when it
//! changes.
//!
//! Every struct is `#[serde(default)]`: a file may set only the values it
//! wants to change, the rest keep the defaults below. [`Tuning::default`]
//! and the shipped file hold the same values (a test checks it).
//!
//! The base numbers come from the original data: `imp_inf_rifleman` (run
//! 7.0 m/s, strafe 5.25, jump 1.78 m, eye 1.8/1.3 m) and
//! `imp_weap_inf_rifle` (6 shots/s, clip 50, reload 1.5 s, 60 damage).
//! Everything else is a modern-shooter choice, explained next to the value
//! in the shipped file: the gunplay of `docs/design/tactical-brainstorm.md`
//! (T1 and T2), lethal 160 HP riflemen, and one block per faction's rifle
//! (`classes`) applied over the original unit numbers.
//!
//! Bad values never panic: [`Tuning::sanitized`] clamps every value into a
//! range the simulation can use (no zero fire rate, no negative radius).
//!
//! The simulation's own structs (movement, rifle, bolts, damage, health)
//! live in [`battle_sim::tuning`] and are re-exported here.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

pub use battle_sim::tuning::{
    BoltTuning, BotRifleTuning, ClassTuning, DamagePatch, DamageTuning, Falloff, MoveTuning, PlayerTuning, RecoilPatch,
    RecoilTuning, SimTuning, SpreadPatch, SpreadTuning, WeaponTuning,
};

/// Why a tuning file could not be used.
#[derive(Debug, thiserror::Error)]
pub enum TuningError {
    #[error("cannot read {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{path}: {message}")]
    Parse { path: PathBuf, message: String },
}

/// All tuning values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tuning {
    pub input: InputTuning,
    pub camera: CameraTuning,
    pub movement: MoveTuning,
    pub weapon: WeaponTuning,
    pub bolt: BoltTuning,
    pub damage: DamageTuning,
    pub player: PlayerTuning,
    pub hud: HudTuning,
    pub audio: AudioTuning,
    /// The real first-person rifle's sight point and pose: the default
    /// (tuned on the E-11's scope).
    pub viewmodel: ViewmodelTuning,
    /// The same per first-person weapon model (`rep_1st_weap_inf_rifle`),
    /// whole: a weapon not listed uses [`Tuning::viewmodel`].
    pub viewmodels: BTreeMap<String, ViewmodelTuning>,
    /// How bolts look in an era that colours them by the shooter's
    /// ordnance (the Clone Wars), per weapon class (`rep_weap_inf_rifle`):
    /// length and thickness over `bolt`'s, and how many streaks.
    pub bolt_shapes: BTreeMap<String, BoltShape>,
    /// Droids breaking into pieces.
    pub wrecks: WreckTuning,
    pub map: MapTuning,
    /// Being hit and shot at: the view flinch and suppression.
    pub feedback: FeedbackTuning,
    /// What bots show of their reactions: callout labels and the flinch.
    pub tells: TellsTuning,
    /// Per-class blocks (the factions' rifles) over the original unit
    /// numbers; see [`battle_sim::tuning::ClassTuning`].
    pub classes: BTreeMap<String, ClassTuning>,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            input: InputTuning::default(),
            camera: CameraTuning::default(),
            movement: MoveTuning::default(),
            weapon: WeaponTuning::default(),
            bolt: BoltTuning::default(),
            damage: DamageTuning::default(),
            player: PlayerTuning::default(),
            hud: HudTuning::default(),
            audio: AudioTuning::default(),
            viewmodel: ViewmodelTuning::default(),
            viewmodels: default_viewmodels(),
            bolt_shapes: default_bolt_shapes(),
            wrecks: WreckTuning::default(),
            map: MapTuning::default(),
            feedback: FeedbackTuning::default(),
            tells: TellsTuning::default(),
            classes: battle_sim::tuning::default_classes(),
        }
    }
}

/// What being hit and shot at does to the player's view and ears. Near
/// misses only add a visible, honest sway (the view really moves, so the
/// crosshair still shows where bolts go): no hidden spread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FeedbackTuning {
    /// View flinch per hit taken, degrees (up, and a little sideways).
    pub flinch_deg: f32,
    /// Spring rate of its return (1/s): 40 is gone within 0.15 s.
    pub flinch_return: f32,
    /// Bolts passing within this of the head suppress, metres.
    pub suppression_radius: f32,
    /// Suppression a bolt at zero distance adds (less further out); the
    /// level is 0 to 1.
    pub suppression_per_miss: f32,
    /// Seconds after the last near miss before suppression fades...
    pub suppression_hold: f32,
    /// ...at this rate per second.
    pub suppression_decay: f32,
    /// Darkening at the screen's edge at full suppression (0 to 1).
    pub suppression_vignette: f32,
    /// View sway at full suppression, degrees, and its frequency (Hz).
    pub suppression_sway_deg: f32,
    pub suppression_sway_hz: f32,
    /// Other sounds lose this fraction of their volume at full
    /// suppression (muffled).
    pub suppression_muffle: f32,
}

impl Default for FeedbackTuning {
    fn default() -> Self {
        FeedbackTuning {
            flinch_deg: 0.65,
            flinch_return: 40.0,
            suppression_radius: 1.5,
            suppression_per_miss: 0.35,
            suppression_hold: 0.6,
            suppression_decay: 0.7,
            suppression_vignette: 0.7,
            suppression_sway_deg: 0.3,
            suppression_sway_hz: 1.1,
            suppression_muffle: 0.6,
        }
    }
}

/// What bots show of their reactions (drawing only: the match is not
/// changed). Callouts are text over the caller's head; a hit bot flinches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TellsTuning {
    /// Callout labels: on or off, seconds shown, and the farthest caller
    /// shown (with a clear line from the camera), metres.
    pub callouts: bool,
    pub callout_time: f32,
    pub callout_range: f32,
    /// A bot's flinch when hit: seconds, how far the body dips and
    /// staggers sideways across the bolt (metres), how far its shoulders
    /// roll about the bolt (seen square-on by the shooter) and how far it
    /// twists away from the hit (degrees).
    pub flinch_time: f32,
    pub flinch_dip: f32,
    pub flinch_stagger: f32,
    pub flinch_lean_deg: f32,
    pub flinch_twist_deg: f32,
}

impl Default for TellsTuning {
    fn default() -> Self {
        TellsTuning {
            callouts: true,
            callout_time: 1.5,
            callout_range: 50.0,
            flinch_time: 0.4,
            flinch_dip: 0.15,
            flinch_stagger: 0.25,
            flinch_lean_deg: 12.0,
            flinch_twist_deg: 12.0,
        }
    }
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
    /// How much less the rifle model kicks up when fully aimed (0: as at
    /// the hip, 1: not at all), so the sight moves about as much as the
    /// bolts' real recoil.
    pub ads_kick_cut: f32,
    /// Camera roll while sliding, degrees.
    pub slide_roll_deg: f32,
    /// A camera beside you instead of your eyes, to check how your class
    /// animates (`--class rep=cis_inf_marine` plays a B1): the offset from
    /// your feet in your body's frame (metres right, up, back), looking at
    /// your chest. `None` (the default): first person.
    pub third_person: Option<[f32; 3]>,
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
            view_punch_deg: 0.12,
            third_person: None,
            view_punch_return: 22.0,
            ads_kick_cut: 0.85,
            slide_roll_deg: 2.5,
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

/// Sound: the mix and how sounds fade with distance. The game's own
/// sounds bring their own gain and falloff (`MinDistance`, `MaxDistance`,
/// `RollOff` of each sound property); these numbers scale them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioTuning {
    /// Master volume.
    pub volume: f32,
    /// Weapons, impacts, footsteps and the HUD's ticks.
    pub sfx: f32,
    /// Battle and end music.
    pub music: f32,
    /// Pain, death and callout voices, and the announcer.
    pub voice: f32,
    /// The map's ambient loop.
    pub ambience: f32,
    /// Multiplies every sound's `MinDistance` and `MaxDistance`.
    pub distance_scale: f32,
    /// Multiplies every sound's `RollOff` exponent (below 1: far sounds
    /// carry further).
    pub roll_off_scale: f32,
    /// Beyond this distance (metres) a shot plays its distant version:
    /// duller (low-passed). (The game's impacts are silent from 60 m.)
    pub distant_from: f32,
    /// Cut-off of the distant and occluded versions, Hz.
    pub dull_cutoff: f32,
    /// Volume factor of a sound with a wall between it and the listener
    /// (one ray through the map's collision); it also plays dull.
    pub occluded_gain: f32,
    /// Volume factor of a sound behind the listener: a front/back cue,
    /// which the stereo pan alone does not give.
    pub behind_gain: f32,
    /// Volume factor of the player's own hurt grunt (the stock lines are
    /// mastered about 10 dB above the rifle).
    pub hurt_gain: f32,
    /// Most occlusion rays cast per frame; sounds past that are not tested.
    pub occlusion_rays: u32,
    /// Bots' footsteps are heard within this distance, metres.
    pub footstep_range: f32,
    /// Chance another soldier's wound line plays on a hit; it replaces
    /// the property's own PlayProbability (0.85, made for one soldier; 56
    /// make a chorus).
    pub pain_chance: f32,
    /// A team's tickets at or below this share of the start: the
    /// announcer's "defeat / victory imminent" (the mission's 0.1).
    pub low_tickets: f32,
}

impl Default for AudioTuning {
    fn default() -> Self {
        AudioTuning {
            volume: 0.5,
            sfx: 1.0,
            music: 0.35,
            voice: 1.0,
            ambience: 0.8,
            distance_scale: 1.0,
            roll_off_scale: 0.8,
            distant_from: 60.0,
            dull_cutoff: 1500.0,
            occluded_gain: 0.5,
            behind_gain: 0.75,
            hurt_gain: 0.5,
            occlusion_rays: 24,
            footstep_range: 35.0,
            pain_chance: 0.4,
            low_tickets: 0.1,
        }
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

/// The view model tuning of the first-person weapons that differ from the
/// default: the DC-15A's sight sits lower and nearer than the E-11's scope;
/// the E-5 (a followed B1) sits further out, so its block does not fill
/// the bottom of the view when it aims.
pub fn default_viewmodels() -> BTreeMap<String, ViewmodelTuning> {
    BTreeMap::from([
        (
            "rep_1st_weap_inf_rifle".to_owned(),
            ViewmodelTuning { sight: [0.0, 0.172, -0.14], eye_relief: 0.2, hip_offset: [0.0, 0.0, 0.0], fov_deg: 55.0 },
        ),
        (
            "cis_1st_weap_inf_rifle".to_owned(),
            ViewmodelTuning {
                sight: [0.0, 0.172, -0.14],
                eye_relief: 0.34,
                hip_offset: [0.0, 0.0, 0.0],
                fov_deg: 55.0,
            },
        ),
    ])
}

/// How a weapon's bolts are drawn in an era that colours them by ordnance.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoltShape {
    /// Times `bolt.length`.
    pub length: f32,
    /// Times `bolt.thickness`.
    pub thickness: f32,
    /// Streaks drawn side by side (the B2's doubled bolt: 2); the match
    /// still fires one bolt.
    pub streaks: u8,
    /// Between the streaks' centres, metres.
    pub spacing: f32,
}

impl Default for BoltShape {
    fn default() -> Self {
        BoltShape { length: 1.0, thickness: 1.0, streaks: 1, spacing: 0.0 }
    }
}

/// The Clone Wars rifles' bolts: the DC-15A long and thin, the E-5 short
/// and fat, the B2's wrist blaster doubled.
pub fn default_bolt_shapes() -> BTreeMap<String, BoltShape> {
    BTreeMap::from([
        ("rep_weap_inf_rifle".to_owned(), BoltShape { length: 1.4, thickness: 0.75, streaks: 1, spacing: 0.0 }),
        ("cis_weap_inf_rifle".to_owned(), BoltShape { length: 0.55, thickness: 1.8, streaks: 1, spacing: 0.0 }),
        ("cis_weap_inf_wrist_blaster".to_owned(), BoltShape { length: 0.8, thickness: 1.1, streaks: 2, spacing: 0.06 }),
    ])
}

/// A destroyed droid's pieces ([`crate::wrecks`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WreckTuning {
    /// Seconds a piece lies before it fades.
    pub life: f32,
    /// Seconds it takes to fade (it shrinks into the ground).
    pub fade: f32,
    /// How fast the pieces fly, times the ODF's `ChunkSpeed`.
    pub speed_scale: f32,
    /// Upward speed of a B1's head on a headshot kill, m/s.
    pub head_pop: f32,
    /// Seconds the other pieces wait after the head (or the arm) pops.
    pub pop_lead: f32,
    /// The share of limb kills where the arm flies off first.
    pub arm_chance: f32,
    /// Size of the pieces per class (the B2 breaks into the B1's pieces,
    /// larger); 1 when not listed.
    pub scale: BTreeMap<String, f32>,
    /// Colour the pieces' textures are multiplied by, per class (the B2's
    /// borrowed tan B1 pieces darkened to its gunmetal); white when not
    /// listed.
    pub tint: BTreeMap<String, [f32; 3]>,
}

impl Default for WreckTuning {
    fn default() -> Self {
        WreckTuning {
            life: 8.0,
            fade: 1.0,
            speed_scale: 0.5,
            head_pop: 6.5,
            pop_lead: 0.08,
            arm_chance: 0.4,
            scale: BTreeMap::from([("cis_inf_rifleman".to_owned(), 1.3)]),
            tint: BTreeMap::from([("cis_inf_rifleman".to_owned(), [0.3, 0.33, 0.4])]),
        }
    }
}

impl Tuning {
    /// The view model tuning of a first-person weapon model (`None`: the
    /// default).
    pub fn viewmodel_for(&self, weapon: Option<&str>) -> &ViewmodelTuning {
        weapon.and_then(|w| self.viewmodels.get(&w.to_ascii_lowercase())).unwrap_or(&self.viewmodel)
    }

    /// How a weapon's bolts are drawn by ordnance.
    pub fn bolt_shape(&self, weapon: Option<&str>) -> BoltShape {
        weapon.and_then(|w| self.bolt_shapes.get(&w.to_ascii_lowercase()).copied()).unwrap_or_default()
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
    /// The match's tuning: this file's controller, rifle, bolts, damage
    /// and health, with the Conquest and separation defaults. The match
    /// applies each class's original numbers on top.
    pub fn sim(&self) -> SimTuning {
        SimTuning {
            movement: self.movement.clone(),
            weapon: self.weapon.clone(),
            bolt: self.bolt.clone(),
            damage: self.damage.clone(),
            soldier: self.player.clone(),
            classes: self.classes.clone(),
            ..Default::default()
        }
    }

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
        c(&mut cam.ads_kick_cut, 0.0, 1.0);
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

        sanitize_weapon(&mut self.weapon);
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

        sanitize_damage(&mut self.damage);
        let p = &mut self.player;
        c(&mut p.health, 1.0, 1_000_000.0);
        c(&mut p.unit_health_scale, 0.01, 100.0);
        c(&mut p.regen_delay, 0.0, 1000.0);
        c(&mut p.regen_rate, 0.0, 1_000_000.0);
        c(&mut p.respawn_time, 0.0, 1000.0);
        let h = &mut self.hud;
        c(&mut h.crosshair_min_gap, 0.0, 200.0);
        c(&mut h.crosshair_length, 0.0, 200.0);
        c(&mut h.hit_marker_time, 0.0, 10.0);
        c(&mut h.damage_indicator_time, 0.0, 10.0);
        let a = &mut self.audio;
        c(&mut a.volume, 0.0, 4.0);
        for v in [&mut a.sfx, &mut a.music, &mut a.voice, &mut a.ambience] {
            c(v, 0.0, 4.0);
        }
        c(&mut a.distance_scale, 0.05, 20.0);
        c(&mut a.roll_off_scale, 0.0, 10.0);
        c(&mut a.distant_from, 0.0, 10_000.0);
        c(&mut a.dull_cutoff, 100.0, 20_000.0);
        c(&mut a.occluded_gain, 0.0, 1.0);
        a.occlusion_rays = a.occlusion_rays.min(1000);
        c(&mut a.footstep_range, 0.0, 1000.0);
        c(&mut a.pain_chance, 0.0, 1.0);
        c(&mut a.low_tickets, 0.0, 1.0);
        for v in std::iter::once(&mut self.viewmodel).chain(self.viewmodels.values_mut()) {
            for x in v.sight.iter_mut().chain(v.hip_offset.iter_mut()) {
                c(x, -2.0, 2.0);
            }
            c(&mut v.eye_relief, 0.0, 2.0);
            c(&mut v.fov_deg, 20.0, 120.0);
        }
        for s in self.bolt_shapes.values_mut() {
            c(&mut s.length, 0.01, 20.0);
            c(&mut s.thickness, 0.01, 20.0);
            s.streaks = s.streaks.clamp(1, 4);
            c(&mut s.spacing, 0.0, 1.0);
        }
        let w = &mut self.wrecks;
        c(&mut w.life, 0.0, 600.0);
        c(&mut w.fade, 0.01, 60.0);
        c(&mut w.speed_scale, 0.0, 10.0);
        c(&mut w.head_pop, 0.0, 50.0);
        c(&mut w.pop_lead, 0.0, 2.0);
        c(&mut w.arm_chance, 0.0, 1.0);
        for s in w.scale.values_mut() {
            c(s, 0.1, 10.0);
        }
        for t in w.tint.values_mut().flat_map(|t| t.iter_mut()) {
            c(t, 0.0, 4.0);
        }
        let f = &mut self.feedback;
        c(&mut f.flinch_deg, 0.0, 10.0);
        c(&mut f.flinch_return, 0.1, 500.0);
        c(&mut f.suppression_radius, 0.0, 10.0);
        c(&mut f.suppression_per_miss, 0.0, 1.0);
        c(&mut f.suppression_hold, 0.0, 10.0);
        c(&mut f.suppression_decay, 0.0, 100.0);
        c(&mut f.suppression_vignette, 0.0, 1.0);
        c(&mut f.suppression_sway_deg, 0.0, 5.0);
        c(&mut f.suppression_sway_hz, 0.0, 10.0);
        c(&mut f.suppression_muffle, 0.0, 1.0);
        let t = &mut self.tells;
        c(&mut t.callout_time, 0.0, 10.0);
        c(&mut t.callout_range, 0.0, 200.0);
        c(&mut t.flinch_time, 0.0, 2.0);
        c(&mut t.flinch_dip, 0.0, 0.5);
        c(&mut t.flinch_stagger, 0.0, 1.0);
        c(&mut t.flinch_lean_deg, 0.0, 45.0);
        c(&mut t.flinch_twist_deg, 0.0, 45.0);
        // Class blocks: their values clamped as the shared ones are.
        for b in self.classes.values_mut() {
            if let Some(h) = &mut b.health {
                c(h, 1.0, 1_000_000.0);
            }
            let mut w = self.weapon.clone();
            b.spread.apply(&mut w.spread);
            b.recoil.apply(&mut w.recoil);
            sanitize_weapon(&mut w);
            b.spread.refresh(&w.spread);
            b.recoil.refresh(&w.recoil);
            let mut d = self.damage.clone();
            b.damage.apply(&mut d);
            sanitize_damage(&mut d);
            b.damage.refresh(&d);
            let r = &mut b.bots;
            for burst in [&mut r.close_burst, &mut r.mid_burst, &mut r.long_burst] {
                burst[0] = burst[0].clamp(1, 100);
                burst[1] = burst[1].clamp(burst[0], 100);
            }
            for level in 0..4 {
                c(&mut r.head_chance_bonus[level], 0.0, 1.0);
                c(&mut r.pause_scale[level], 0.0, 10.0);
            }
            c(&mut r.head_range, 0.0, 1000.0);
        }
        self
    }
}

/// Clamps `v` into `lo..=hi`; NaN becomes `lo`.
fn c(v: &mut f32, lo: f32, hi: f32) {
    *v = if v.is_nan() { lo } else { v.clamp(lo, hi) };
}

/// The rifle's values clamped into a range the simulation can use.
fn sanitize_weapon(w: &mut WeaponTuning) {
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
    c(&mut s.move_threshold, 0.0, 0.95);
    c(&mut s.ads_move_speed, 0.05, 4.0);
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
}

/// Damage values clamped into a range the simulation can use.
fn sanitize_damage(d: &mut DamageTuning) {
    for v in [&mut d.base, &mut d.head, &mut d.torso, &mut d.limb] {
        c(v, 0.0, 100_000.0);
    }
    if let Some(f) = &mut d.falloff {
        c(&mut f.start, 0.0, 100_000.0);
        c(&mut f.end, f.start, 100_000.0);
        c(&mut f.min_scale, 0.0, 1.0);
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
    fn class_blocks_parse_partially_and_are_clamped() {
        let t = Tuning::from_ron(
            "#![enable(implicit_some)]\n(classes: {\"imp_inf_rifleman\": (health: 200.0, \
             damage: (head: 3.0, falloff: None), spread: (bloom_max: 99.0), bots: (long_burst: (5, 2)))})",
            Path::new("x"),
        )
        .unwrap();
        let b = &t.classes["imp_inf_rifleman"];
        assert_eq!(b.health, Some(200.0));
        assert_eq!((b.damage.head, b.damage.base), (Some(3.0), None));
        assert_eq!(b.damage.falloff, None, "None keeps the shared falloff");
        assert_eq!(b.spread.bloom_max, Some(45.0), "clamped like the shared value");
        assert_eq!(b.bots.long_burst, [5, 5]);
        assert!(!t.classes.contains_key("all_inf_rifleman"), "a file's map replaces the default blocks");
        // Some(None) turns a falloff off; implicit Some reads a bare value.
        let t = Tuning::from_ron(
            "#![enable(implicit_some)]\n(classes: {\"x\": (damage: (falloff: Some(None)))})",
            Path::new("x"),
        )
        .unwrap();
        assert_eq!(t.classes["x"].damage.falloff, Some(None));
    }

    #[test]
    fn the_file_defaults_are_the_simulation_defaults() {
        // So a match in the app plays like the lab's for the same seed.
        assert_eq!(Tuning::default().sim(), SimTuning::default());
        // The aimed moving penalty is full at the fastest aimed speed.
        let t = Tuning::default();
        assert_eq!(t.weapon.spread.ads_move_speed, t.movement.ads_speed_scale);
    }

    #[test]
    fn view_models_and_bolt_shapes_by_weapon() {
        let t = Tuning::default();
        // The E-11 (not listed) keeps the default, today's values.
        assert_eq!(t.viewmodel_for(Some("imp_1st_weap_inf_rifle")), &t.viewmodel);
        assert_eq!(t.viewmodel_for(None), &t.viewmodel);
        assert_eq!(t.viewmodel, ViewmodelTuning::default());
        assert!(t.viewmodels.contains_key("rep_1st_weap_inf_rifle"));
        let (dc15, e5, b2) = (
            t.bolt_shape(Some("rep_weap_inf_rifle")),
            t.bolt_shape(Some("CIS_WEAP_INF_RIFLE")),
            t.bolt_shape(Some("cis_weap_inf_wrist_blaster")),
        );
        assert!(dc15.length > e5.length && dc15.thickness < e5.thickness, "long and thin against short and fat");
        assert_eq!((b2.streaks, dc15.streaks), (2, 1));
        assert!((b2.spacing - 0.06).abs() < 1e-6);
        assert_eq!(t.bolt_shape(Some("imp_weap_inf_rifle")), BoltShape::default());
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
