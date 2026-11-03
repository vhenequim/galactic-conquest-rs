//! Typed views of the classes a shooter needs: soldiers, their weapons, the
//! ordnance the weapons fire and the explosions the ordnance makes.
//!
//! Every field comes from the merged view ([`Resolved`]) and is `None` when
//! no class in the chain sets it (the engine then uses a built-in default we
//! do not know). Numbers are the `.odf` values as written. Units, as far
//! as the values show: metres, seconds, metres per second, hit points for
//! health and damage; angles and spread look like degrees. Field docs give
//! the property each field reads.

use super::db::{OdfDb, Resolved};
use super::{Error, OdfKind, Result};

/// First number in a value: `"0.80"`, `".25"`, `"1e+37"`, `"1.2 FromEdge"`.
pub fn parse_f32(v: &str) -> Option<f32> {
    v.split_whitespace().next()?.parse().ok()
}

/// First number in a value as an integer (`"6"`, `"-1"`, `"5.0"`).
pub fn parse_i32(v: &str) -> Option<i32> {
    let t = v.split_whitespace().next()?;
    t.parse().ok().or_else(|| t.parse::<f32>().ok().filter(|f| f.fract() == 0.0 && f.abs() < 1e9).map(|f| f as i32))
}

/// Every number in a value, stopping at the first word that is not one.
pub fn parse_floats(v: &str) -> Vec<f32> {
    v.split_whitespace().map_while(|t| t.parse().ok()).collect()
}

/// A three-number value: `"0.0 1.8 0.0"`.
pub fn parse_vec3(v: &str) -> Option<[f32; 3]> {
    match parse_floats(v)[..] {
        [x, y, z, ..] => Some([x, y, z]),
        _ => None,
    }
}

/// An `"R G B"` or `"R G B A"` value (alpha defaults to 255).
pub fn parse_color(v: &str) -> Option<[u8; 4]> {
    let n: Vec<u8> = v.split_whitespace().map_while(|t| t.parse().ok()).collect();
    match n[..] {
        [r, g, b, a, ..] => Some([r, g, b, a]),
        [r, g, b] => Some([r, g, b, 255]),
        _ => None,
    }
}

/// A flag: `"1"` or any nonzero number is true.
pub fn parse_bool(v: &str) -> Option<bool> {
    parse_f32(v).map(|f| f != 0.0)
}

/// Accessors over a merged view, so the views read as one line per field.
struct Get<'r, 'a>(&'r Resolved<'a>);

impl Get<'_, '_> {
    fn s(&self, k: &str) -> Option<String> {
        self.0.get(k).map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
    }
    fn f(&self, k: &str) -> Option<f32> {
        self.0.get(k).and_then(parse_f32)
    }
    fn i(&self, k: &str) -> Option<i32> {
        self.0.get(k).and_then(parse_i32)
    }
    fn b(&self, k: &str) -> Option<bool> {
        self.0.get(k).and_then(parse_bool)
    }
    fn v3(&self, k: &str) -> Option<[f32; 3]> {
        self.0.get(k).and_then(parse_vec3)
    }
    fn color(&self, k: &str) -> Option<[u8; 4]> {
        self.0.get(k).and_then(parse_color)
    }
}

fn check(r: &Resolved<'_>, kinds: &[OdfKind], wanted: &'static str) -> Result<()> {
    if kinds.contains(&r.kind()) {
        Ok(())
    } else {
        Err(Error::WrongKind { class: r.name().to_owned(), kind: r.kind(), wanted })
    }
}

fn chain_names(r: &Resolved<'_>) -> Vec<String> {
    r.chain.iter().map(|c| c.name.clone()).collect()
}

/// One weapon slot of a soldier.
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponSlot {
    /// `WeaponSection`: the slot number the `.odf` gave (1-based).
    pub section: Option<i32>,
    /// `WeaponName`: the weapon class.
    pub name: String,
    /// `WeaponAmmo`: spare clips carried (0 for weapons with endless ammo
    /// such as pistols).
    pub ammo: Option<i32>,
    /// `WeaponChannel`: 0 for the primary fire button, 1 for the secondary
    /// (grenades, mines, gadgets). Defaults to 0.
    pub channel: i32,
}

/// A `CameraSection` block: the third-person camera for one posture.
#[derive(Debug, Clone, PartialEq)]
pub struct CameraSection {
    /// `CameraSection`: `STAND`, `STANDZOOM`, `CROUCH`, `PRONE`, `SPRINT`, ...
    pub name: String,
    /// `EyePointOffset`: eye position relative to the soldier's root.
    pub eye_point_offset: Option<[f32; 3]>,
    /// `TrackCenter`
    pub track_center: Option<[f32; 3]>,
    /// `TrackOffset`: camera offset from the track centre.
    pub track_offset: Option<[f32; 3]>,
    /// `TiltValue`
    pub tilt_value: Option<f32>,
    /// `CameraBlendTime`
    pub blend_time: Option<f32>,
}

/// One `ControlSpeed` line: a posture and three speed factors.
#[derive(Debug, Clone, PartialEq)]
pub struct ControlSpeed {
    /// `stand`, `crouch`, `prone`, `sprint`, `jet`, `jump`, `roll`, `tumble`.
    pub posture: String,
    /// The three factors as written (`stand 1.00 1.00 1.00`, `sprint 1.50
    /// 0.50 0.35`); read as forward speed, strafe speed and turn rate
    /// multipliers, which fits the values but is not confirmed.
    pub factors: [f32; 3],
}

/// `Energy*` properties (the stamina bar used by sprint and roll).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Energy {
    /// `EnergyBar`: capacity.
    pub bar: Option<f32>,
    /// `EnergyRestore`: per second while moving.
    pub restore: Option<f32>,
    /// `EnergyRestoreIdle`: per second while standing still.
    pub restore_idle: Option<f32>,
    /// `EnergyDrainSprint`: per second while sprinting.
    pub drain_sprint: Option<f32>,
    /// `EnergyMinSprint`: needed to start a sprint.
    pub min_sprint: Option<f32>,
    /// `EnergyCostJump`
    pub cost_jump: Option<f32>,
    /// `EnergyCostRoll`
    pub cost_roll: Option<f32>,
}

/// `AimValue` and `AimFactor*`: the soldier's own aim by posture and
/// movement, in percent of standing (retail: crouch 140 and prone 160 aim
/// better, strafing 60 and moving 70 worse). Presumably they scale weapon
/// spread; not confirmed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AimFactors {
    /// `AimValue`
    pub value: Option<f32>,
    /// `AimFactorPostureStand`
    pub stand: Option<f32>,
    /// `AimFactorPostureCrouch`
    pub crouch: Option<f32>,
    /// `AimFactorPostureProne`
    pub prone: Option<f32>,
    /// `AimFactorPostureSpecial`
    pub special: Option<f32>,
    /// `AimFactorStrafe`
    pub strafe: Option<f32>,
    /// `AimFactorMove`
    pub moving: Option<f32>,
}

/// A soldier class (`entc` whose chain ends at `soldier`, or any entity
/// asked for as a soldier).
#[derive(Debug, Clone, PartialEq)]
pub struct SoldierClass {
    pub name: String,
    /// Engine class label, normally `soldier`.
    pub label: String,
    /// The class and its ancestors, most derived first.
    pub chain: Vec<String>,
    /// `UnitType`: `Trooper`, `Scout`, `Pilot`, ...
    pub unit_type: Option<String>,
    /// `HealthType`: `person`, `droid`, ...
    pub health_type: Option<String>,
    /// `MaxHealth`
    pub max_health: Option<f32>,
    /// `MaxShield`
    pub max_shield: Option<f32>,
    /// `MaxSpeed`: forward run speed, m/s.
    pub max_speed: Option<f32>,
    /// `MaxStrafeSpeed`, m/s.
    pub max_strafe_speed: Option<f32>,
    /// `MaxTurnSpeed`
    pub max_turn_speed: Option<f32>,
    /// `Acceleration`, m/s^2.
    pub acceleration: Option<f32>,
    /// `SprintAccelerateTime`, s.
    pub sprint_accelerate_time: Option<f32>,
    /// `JumpHeight`, m.
    pub jump_height: Option<f32>,
    /// `JumpForwardSpeedFactor`
    pub jump_forward_speed_factor: Option<f32>,
    /// `JumpStrafeSpeedFactor`
    pub jump_strafe_speed_factor: Option<f32>,
    /// `RollSpeedFactor`
    pub roll_speed_factor: Option<f32>,
    /// `ControlSpeed` lines.
    pub control_speeds: Vec<ControlSpeed>,
    pub energy: Energy,
    pub aim: AimFactors,
    /// `AISizeType`: `SOLDIER`, ...
    pub ai_size_type: Option<String>,
    /// `GeometryName`: third-person model.
    pub geometry_name: Option<String>,
    /// `GeometryLowRes`: distant LOD model.
    pub geometry_low_res: Option<String>,
    /// `SkeletonName`; retail soldiers mostly leave it unset (the engine
    /// default human skeleton).
    pub skeleton_name: Option<String>,
    /// `SkeletonLowRes`
    pub skeleton_low_res: Option<String>,
    /// `AnimationName`: animation bank, when not the default human one.
    pub animation_name: Option<String>,
    /// `FirstPerson`: `folder;model`, e.g. `IMP\impstrp;imp_1st_stormtrooper`
    /// (the first-person arms model and the folder its files sit in).
    pub first_person: Option<String>,
    /// `FirstPersonFOV`, degrees.
    pub first_person_fov: Option<f32>,
    /// `ThirdPersonFOV`, degrees.
    pub third_person_fov: Option<f32>,
    /// `CollisionScale`
    pub collision_scale: Option<[f32; 3]>,
    /// `WeaponSection` / `WeaponName` / `WeaponAmmo` / `WeaponChannel`
    /// groups, in order (heroes number them: `WeaponName1`, `WeaponAmmo1`, ...).
    pub weapons: Vec<WeaponSlot>,
    /// `CameraSection` blocks.
    pub cameras: Vec<CameraSection>,
    /// `DropItemClass` with its `DropItemProbability`, in order.
    pub drop_items: Vec<(String, Option<f32>)>,
    /// `HurtSound`
    pub hurt_sound: Option<String>,
    /// `DeathSound`
    pub death_sound: Option<String>,
    /// `FoleyFXClass`
    pub foley_fx_class: Option<String>,
}

impl SoldierClass {
    pub fn from_resolved(r: &Resolved<'_>) -> Result<Self> {
        check(r, &[OdfKind::Entity], "soldier")?;
        let g = Get(r);
        let control_speeds = r
            .all("ControlSpeed")
            .into_iter()
            .filter_map(|v| {
                let mut words = v.split_whitespace();
                let posture = words.next()?.to_owned();
                let n: Vec<f32> = words.map_while(|t| t.parse().ok()).collect();
                Some(ControlSpeed { posture, factors: [*n.first()?, *n.get(1)?, *n.get(2)?] })
            })
            .collect();
        Ok(Self {
            name: r.name().to_owned(),
            label: r.label().to_owned(),
            chain: chain_names(r),
            unit_type: g.s("UnitType"),
            health_type: g.s("HealthType"),
            max_health: g.f("MaxHealth"),
            max_shield: g.f("MaxShield"),
            max_speed: g.f("MaxSpeed"),
            max_strafe_speed: g.f("MaxStrafeSpeed"),
            max_turn_speed: g.f("MaxTurnSpeed"),
            acceleration: g.f("Acceleration"),
            sprint_accelerate_time: g.f("SprintAccelerateTime"),
            jump_height: g.f("JumpHeight"),
            jump_forward_speed_factor: g.f("JumpForwardSpeedFactor"),
            jump_strafe_speed_factor: g.f("JumpStrafeSpeedFactor"),
            roll_speed_factor: g.f("RollSpeedFactor"),
            control_speeds,
            energy: Energy {
                bar: g.f("EnergyBar"),
                restore: g.f("EnergyRestore"),
                restore_idle: g.f("EnergyRestoreIdle"),
                drain_sprint: g.f("EnergyDrainSprint"),
                min_sprint: g.f("EnergyMinSprint"),
                cost_jump: g.f("EnergyCostJump"),
                cost_roll: g.f("EnergyCostRoll"),
            },
            aim: AimFactors {
                value: g.f("AimValue"),
                stand: g.f("AimFactorPostureStand"),
                crouch: g.f("AimFactorPostureCrouch"),
                prone: g.f("AimFactorPostureProne"),
                special: g.f("AimFactorPostureSpecial"),
                strafe: g.f("AimFactorStrafe"),
                moving: g.f("AimFactorMove"),
            },
            ai_size_type: g.s("AISizeType"),
            geometry_name: g.s("GeometryName"),
            geometry_low_res: g.s("GeometryLowRes"),
            skeleton_name: g.s("SkeletonName"),
            skeleton_low_res: g.s("SkeletonLowRes"),
            animation_name: g.s("AnimationName"),
            first_person: g.s("FirstPerson"),
            first_person_fov: g.f("FirstPersonFOV"),
            third_person_fov: g.f("ThirdPersonFOV"),
            collision_scale: g.v3("CollisionScale"),
            weapons: weapon_slots(r),
            cameras: camera_sections(r),
            drop_items: drop_items(r),
            hurt_sound: g.s("HurtSound"),
            death_sound: g.s("DeathSound"),
            foley_fx_class: g.s("FoleyFXClass"),
        })
    }

    /// The `FirstPerson` model name (the part after `;`).
    pub fn first_person_model(&self) -> Option<&str> {
        let fp = self.first_person.as_deref()?;
        Some(fp.rsplit(';').next().unwrap_or(fp))
    }

    /// The camera block with this name (`STAND`, `CROUCH`, ...).
    pub fn camera(&self, name: &str) -> Option<&CameraSection> {
        self.cameras.iter().find(|c| c.name.eq_ignore_ascii_case(name))
    }
}

/// Weapon slot keys: `WeaponName`/`WeaponAmmo`/`WeaponChannel` and the
/// numbered forms the hero classes use (`WeaponName1` .. `WeaponName8`).
struct SlotKeys {
    section: u32,
    names: Vec<u32>,
    ammo: Vec<u32>,
    channels: Vec<u32>,
}

impl SlotKeys {
    fn new() -> Self {
        let keys = |base: &str| {
            std::iter::once(ucfb::fnv1a(base)).chain((1..=8).map(|i| ucfb::fnv1a(&format!("{base}{i}")))).collect()
        };
        Self {
            section: ucfb::fnv1a("WeaponSection"),
            names: keys("WeaponName"),
            ammo: keys("WeaponAmmo"),
            channels: keys("WeaponChannel"),
        }
    }
}

/// Weapon slots, read in order from the most derived class that names
/// weapons. A `WeaponSection` starts a slot; so does a second `WeaponName`
/// without one.
fn weapon_slots(r: &Resolved<'_>) -> Vec<WeaponSlot> {
    let k = SlotKeys::new();
    let Some(class) = r.chain.iter().find(|c| c.props.iter().any(|p| k.names.contains(&p.hash))) else {
        return Vec::new();
    };
    let mut slots: Vec<WeaponSlot> = Vec::new();
    let mut pending: Option<i32> = None;
    for p in &class.props {
        if p.hash == k.section {
            pending = parse_i32(&p.value);
        } else if k.names.contains(&p.hash) {
            slots.push(WeaponSlot { section: pending.take(), name: p.value.trim().to_owned(), ammo: None, channel: 0 });
        } else if let Some(slot) = slots.last_mut() {
            if k.ammo.contains(&p.hash) {
                slot.ammo = parse_i32(&p.value);
            } else if k.channels.contains(&p.hash) {
                slot.channel = parse_i32(&p.value).unwrap_or(0);
            }
        }
    }
    slots
}

fn camera_sections(r: &Resolved<'_>) -> Vec<CameraSection> {
    let [section, eye, center, offset, tilt, blend] =
        ["CameraSection", "EyePointOffset", "TrackCenter", "TrackOffset", "TiltValue", "CameraBlendTime"]
            .map(ucfb::fnv1a);
    let Some(class) = r.defining(section) else { return Vec::new() };
    let mut out: Vec<CameraSection> = Vec::new();
    for p in &class.props {
        if p.hash == section {
            out.push(CameraSection {
                name: p.value.trim().to_owned(),
                eye_point_offset: None,
                track_center: None,
                track_offset: None,
                tilt_value: None,
                blend_time: None,
            });
        } else if let Some(c) = out.last_mut() {
            match p.hash {
                h if h == eye => c.eye_point_offset = parse_vec3(&p.value),
                h if h == center => c.track_center = parse_vec3(&p.value),
                h if h == offset => c.track_offset = parse_vec3(&p.value),
                h if h == tilt => c.tilt_value = parse_f32(&p.value),
                h if h == blend => c.blend_time = parse_f32(&p.value),
                _ => {}
            }
        }
    }
    out
}

fn drop_items(r: &Resolved<'_>) -> Vec<(String, Option<f32>)> {
    let [item, probability] = ["DropItemClass", "DropItemProbability"].map(ucfb::fnv1a);
    let Some(class) = r.defining(item) else { return Vec::new() };
    let mut out: Vec<(String, Option<f32>)> = Vec::new();
    for p in &class.props {
        if p.hash == item {
            out.push((p.value.trim().to_owned(), None));
        } else if p.hash == probability
            && let Some(last) = out.last_mut()
        {
            last.1 = parse_f32(&p.value);
        }
    }
    out
}

/// Which targets a weapon locks on to / auto-aims at (`Target*`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Targets {
    pub enemy: Option<bool>,
    pub neutral: Option<bool>,
    pub friendly: Option<bool>,
    pub person: Option<bool>,
    pub animal: Option<bool>,
    pub droid: Option<bool>,
    pub vehicle: Option<bool>,
    pub building: Option<bool>,
}

/// Which targets the AI picks the weapon for (`AITarget*`; the names are
/// inferred, see [`super::names::INFERRED`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AiTargets {
    pub person: Option<bool>,
    pub animal: Option<bool>,
    pub droid: Option<bool>,
    pub vehicle: Option<bool>,
    pub building: Option<bool>,
}

/// Aim spread (degrees) and how it grows and recovers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spread {
    /// `PitchSpread`: base vertical spread.
    pub pitch: Option<f32>,
    /// `YawSpread`: base horizontal spread.
    pub yaw: Option<f32>,
    /// `SpreadPerShot`: added per shot.
    pub per_shot: Option<f32>,
    /// `SpreadRecoverRate`: removed per second.
    pub recover_rate: Option<f32>,
    /// `SpreadThreshold`
    pub threshold: Option<f32>,
    /// `SpreadLimit`: cap on the added spread.
    pub limit: Option<f32>,
    /// `StandStillSpread` .. `ProneMoveSpread`: extra spread per posture and
    /// movement.
    pub stand_still: Option<f32>,
    pub stand_move: Option<f32>,
    pub crouch_still: Option<f32>,
    pub crouch_move: Option<f32>,
    pub prone_still: Option<f32>,
    pub prone_move: Option<f32>,
}

/// View kick per shot, for the light (tap) and heavy (held) trigger.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Recoil {
    /// `RecoilLengthLight` / `RecoilLengthHeavy`: seconds.
    pub length_light: Option<f32>,
    pub length_heavy: Option<f32>,
    /// `RecoilStrengthLight` / `RecoilStrengthHeavy`
    pub strength_light: Option<f32>,
    pub strength_heavy: Option<f32>,
    /// `RecoilDecayLight` / `RecoilDecayHeavy`
    pub decay_light: Option<f32>,
    pub decay_heavy: Option<f32>,
    /// `RecoilDelayHeavy`
    pub delay_heavy: Option<f32>,
    /// `KickStrength`, `KickBuildup`, `KickSpread`
    pub kick_strength: Option<f32>,
    pub kick_buildup: Option<f32>,
    pub kick_spread: Option<f32>,
}

/// Charge-up (grenades, bowcaster, mortar).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Charge {
    /// `MaxPressedTime`
    pub max_pressed_time: Option<f32>,
    /// `ChargeRateLight` / `ChargeRateHeavy`
    pub rate_light: Option<f32>,
    pub rate_heavy: Option<f32>,
    /// `MaxChargeStrengthLight` / `MaxChargeStrengthHeavy`
    pub max_strength_light: Option<f32>,
    pub max_strength_heavy: Option<f32>,
    /// `ChargeDelayLight` / `ChargeDelayHeavy`
    pub delay_light: Option<f32>,
    pub delay_heavy: Option<f32>,
}

/// Sound property names a weapon plays (keys into the sound banks).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WeaponSounds {
    /// `FireSound`
    pub fire: Option<String>,
    /// `FireEmptySound`
    pub fire_empty: Option<String>,
    /// `FireLoopSound`
    pub fire_loop: Option<String>,
    /// `ReloadSound`
    pub reload: Option<String>,
    /// `ChangeModeSound`
    pub change_mode: Option<String>,
    /// `WeaponChangeSound`
    pub weapon_change: Option<String>,
    /// `ChargeSound`
    pub charge: Option<String>,
    /// `OverheatSound`
    pub overheat: Option<String>,
    /// `JumpSound`, `LandSound`, `RollSound`, `SquatSound`, `ProneSound`:
    /// movement foley for the soldier holding it.
    pub jump: Option<String>,
    pub land: Option<String>,
    pub roll: Option<String>,
    pub squat: Option<String>,
    pub prone: Option<String>,
}

/// A weapon class (`wpnc`).
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponClass {
    pub name: String,
    /// Engine class label: `cannon`, `launcher`, `grenade`, `melee`, ...
    pub label: String,
    pub chain: Vec<String>,
    /// `GeometryName`: third-person model.
    pub geometry_name: Option<String>,
    /// `HighResGeometry`: first-person model.
    pub high_res_geometry: Option<String>,
    /// `AnimationBank`: soldier animation set (`rifle`, `pistol`, `bazooka`, `tool`, ...).
    pub animation_bank: Option<String>,
    /// `FirePointName`: model hardpoint the shots leave from.
    pub fire_point_name: Option<String>,
    /// `OrdnanceName`: what each shot fires.
    pub ordnance_name: Option<String>,
    /// `SecondaryOrdnanceName` (inferred name): extra ordnance, a visual
    /// tracer on the shotgun and chainguns.
    pub secondary_ordnance_name: Option<String>,
    /// `SecondaryOrdnancePeriod` (inferred name): every how many shots it fires.
    pub secondary_ordnance_period: Option<i32>,
    /// `ShotDelay`: seconds between shots.
    pub shot_delay: Option<f32>,
    /// `TriggerSingle`: one shot per trigger pull.
    pub trigger_single: Option<bool>,
    /// `RoundsPerClip` (-1: no clip, e.g. heat-based tools).
    pub rounds_per_clip: Option<i32>,
    /// `ReloadTime`, s.
    pub reload_time: Option<f32>,
    /// `SalvoCount`, `ShotsPerSalvo`, `SalvoDelay`, `InitialSalvoDelay`, `SalvoTime`.
    pub salvo_count: Option<i32>,
    pub shots_per_salvo: Option<i32>,
    pub salvo_delay: Option<f32>,
    pub initial_salvo_delay: Option<f32>,
    pub salvo_time: Option<f32>,
    /// `HeatPerShot`, `HeatRecoverRate`, `HeatThreshold` (fractions of the bar).
    pub heat_per_shot: Option<f32>,
    pub heat_recover_rate: Option<f32>,
    pub heat_threshold: Option<f32>,
    pub spread: Spread,
    pub recoil: Recoil,
    pub charge: Charge,
    /// `ZoomMin`, `ZoomMax` (magnification), `ZoomRate`.
    pub zoom_min: Option<f32>,
    pub zoom_max: Option<f32>,
    pub zoom_rate: Option<f32>,
    /// `ZoomFirstPerson`: zooming switches to first person.
    pub zoom_first_person: Option<bool>,
    /// `SniperScope`, `ScopeTexture`
    pub sniper_scope: Option<bool>,
    pub scope_texture: Option<String>,
    /// `MinRange`, `OptimalRange`, `MaxRange`: AI engagement ranges, m.
    pub min_range: Option<f32>,
    pub optimal_range: Option<f32>,
    pub max_range: Option<f32>,
    /// `LockOnRange` (m), `LockOnAngle`, `LockOffAngle` (degrees), `LockTime` (s).
    pub lock_on_range: Option<f32>,
    pub lock_on_angle: Option<f32>,
    pub lock_off_angle: Option<f32>,
    pub lock_time: Option<f32>,
    /// `AutoAimSize`
    pub auto_aim_size: Option<f32>,
    pub targets: Targets,
    pub ai_targets: AiTargets,
    /// `OffhandWeapon`: thrown or used without switching (grenades).
    pub offhand: Option<bool>,
    /// `MuzzleFlash`, `FlashColor`, `FlashLength`, `FlashLightColor`,
    /// `FlashLightRadius`, `FlashLightDuration`, `Discharge` (smoke effect).
    pub muzzle_flash: Option<String>,
    pub flash_color: Option<[u8; 4]>,
    pub flash_length: Option<f32>,
    pub flash_light_color: Option<[u8; 4]>,
    pub flash_light_radius: Option<f32>,
    pub flash_light_duration: Option<f32>,
    pub discharge: Option<String>,
    pub sounds: WeaponSounds,
}

impl WeaponClass {
    pub fn from_resolved(r: &Resolved<'_>) -> Result<Self> {
        check(r, &[OdfKind::Weapon], "weapon")?;
        let g = Get(r);
        Ok(Self {
            name: r.name().to_owned(),
            label: r.label().to_owned(),
            chain: chain_names(r),
            geometry_name: g.s("GeometryName"),
            high_res_geometry: g.s("HighResGeometry"),
            animation_bank: g.s("AnimationBank"),
            fire_point_name: g.s("FirePointName"),
            ordnance_name: g.s("OrdnanceName"),
            secondary_ordnance_name: g.s("SecondaryOrdnanceName"),
            secondary_ordnance_period: g.i("SecondaryOrdnancePeriod"),
            shot_delay: g.f("ShotDelay"),
            trigger_single: g.b("TriggerSingle"),
            rounds_per_clip: g.i("RoundsPerClip"),
            reload_time: g.f("ReloadTime"),
            salvo_count: g.i("SalvoCount"),
            shots_per_salvo: g.i("ShotsPerSalvo"),
            salvo_delay: g.f("SalvoDelay"),
            initial_salvo_delay: g.f("InitialSalvoDelay"),
            salvo_time: g.f("SalvoTime"),
            heat_per_shot: g.f("HeatPerShot"),
            heat_recover_rate: g.f("HeatRecoverRate"),
            heat_threshold: g.f("HeatThreshold"),
            spread: Spread {
                pitch: g.f("PitchSpread"),
                yaw: g.f("YawSpread"),
                per_shot: g.f("SpreadPerShot"),
                recover_rate: g.f("SpreadRecoverRate"),
                threshold: g.f("SpreadThreshold"),
                limit: g.f("SpreadLimit"),
                stand_still: g.f("StandStillSpread"),
                stand_move: g.f("StandMoveSpread"),
                crouch_still: g.f("CrouchStillSpread"),
                crouch_move: g.f("CrouchMoveSpread"),
                prone_still: g.f("ProneStillSpread"),
                prone_move: g.f("ProneMoveSpread"),
            },
            recoil: Recoil {
                length_light: g.f("RecoilLengthLight"),
                length_heavy: g.f("RecoilLengthHeavy"),
                strength_light: g.f("RecoilStrengthLight"),
                strength_heavy: g.f("RecoilStrengthHeavy"),
                decay_light: g.f("RecoilDecayLight"),
                decay_heavy: g.f("RecoilDecayHeavy"),
                delay_heavy: g.f("RecoilDelayHeavy"),
                kick_strength: g.f("KickStrength"),
                kick_buildup: g.f("KickBuildup"),
                kick_spread: g.f("KickSpread"),
            },
            charge: Charge {
                max_pressed_time: g.f("MaxPressedTime"),
                rate_light: g.f("ChargeRateLight"),
                rate_heavy: g.f("ChargeRateHeavy"),
                max_strength_light: g.f("MaxChargeStrengthLight"),
                max_strength_heavy: g.f("MaxChargeStrengthHeavy"),
                delay_light: g.f("ChargeDelayLight"),
                delay_heavy: g.f("ChargeDelayHeavy"),
            },
            zoom_min: g.f("ZoomMin"),
            zoom_max: g.f("ZoomMax"),
            zoom_rate: g.f("ZoomRate"),
            zoom_first_person: g.b("ZoomFirstPerson"),
            sniper_scope: g.b("SniperScope"),
            scope_texture: g.s("ScopeTexture"),
            min_range: g.f("MinRange"),
            optimal_range: g.f("OptimalRange"),
            max_range: g.f("MaxRange"),
            lock_on_range: g.f("LockOnRange"),
            lock_on_angle: g.f("LockOnAngle"),
            lock_off_angle: g.f("LockOffAngle"),
            lock_time: g.f("LockTime"),
            auto_aim_size: g.f("AutoAimSize"),
            targets: Targets {
                enemy: g.b("TargetEnemy"),
                neutral: g.b("TargetNeutral"),
                friendly: g.b("TargetFriendly"),
                person: g.b("TargetPerson"),
                animal: g.b("TargetAnimal"),
                droid: g.b("TargetDroid"),
                vehicle: g.b("TargetVehicle"),
                building: g.b("TargetBuilding"),
            },
            ai_targets: AiTargets {
                person: g.b("AITargetPerson"),
                animal: g.b("AITargetAnimal"),
                droid: g.b("AITargetDroid"),
                vehicle: g.b("AITargetVehicle"),
                building: g.b("AITargetBuilding"),
            },
            offhand: g.b("OffhandWeapon"),
            muzzle_flash: g.s("MuzzleFlash"),
            flash_color: g.color("FlashColor"),
            flash_length: g.f("FlashLength"),
            flash_light_color: g.color("FlashLightColor"),
            flash_light_radius: g.f("FlashLightRadius"),
            flash_light_duration: g.f("FlashLightDuration"),
            discharge: g.s("Discharge"),
            sounds: WeaponSounds {
                fire: g.s("FireSound"),
                fire_empty: g.s("FireEmptySound"),
                fire_loop: g.s("FireLoopSound"),
                reload: g.s("ReloadSound"),
                change_mode: g.s("ChangeModeSound"),
                weapon_change: g.s("WeaponChangeSound"),
                charge: g.s("ChargeSound"),
                overheat: g.s("OverheatSound"),
                jump: g.s("JumpSound"),
                land: g.s("LandSound"),
                roll: g.s("RollSound"),
                squat: g.s("SquatSound"),
                prone: g.s("ProneSound"),
            },
        })
    }

    /// Shots per second from `ShotDelay`, when it is positive.
    pub fn rounds_per_second(&self) -> Option<f32> {
        self.shot_delay.filter(|&d| d > 0.0).map(|d| 1.0 / d)
    }
}

/// Damage multipliers by target type (`*Scale`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DamageScales {
    /// `PersonScale`
    pub person: Option<f32>,
    /// `DroidScale`
    pub droid: Option<f32>,
    /// `AnimalScale`
    pub animal: Option<f32>,
    /// `VehicleScale`
    pub vehicle: Option<f32>,
    /// `ShieldScale`
    pub shield: Option<f32>,
    /// `BuildingScale`
    pub building: Option<f32>,
}

impl DamageScales {
    fn read(g: &Get<'_, '_>) -> Self {
        Self {
            person: g.f("PersonScale"),
            droid: g.f("DroidScale"),
            animal: g.f("AnimalScale"),
            vehicle: g.f("VehicleScale"),
            shield: g.f("ShieldScale"),
            building: g.f("BuildingScale"),
        }
    }
}

/// An ordnance class: what a weapon fires (`ordc`, or an `entc` for the
/// flyer-based guided rockets).
#[derive(Debug, Clone, PartialEq)]
pub struct OrdnanceClass {
    pub name: String,
    pub kind: OdfKind,
    /// Engine class label: `bolt`, `bullet`, `missile`, `shell`, `sticky`, `beam`, ...
    pub label: String,
    pub chain: Vec<String>,
    /// `GeometryName`
    pub geometry_name: Option<String>,
    /// `Velocity`, m/s.
    pub velocity: Option<f32>,
    /// `Gravity`: multiplier on world gravity.
    pub gravity: Option<f32>,
    /// `LifeSpan`, s.
    pub lifespan: Option<f32>,
    /// `Rebound`: bounciness.
    pub rebound: Option<f32>,
    /// `MinSpeed`, `Acceleration`, `TurnRate`: missiles.
    pub min_speed: Option<f32>,
    pub acceleration: Option<f32>,
    pub turn_rate: Option<f32>,
    /// `MaxDamage`: damage on a direct hit.
    pub max_damage: Option<f32>,
    pub scales: DamageScales,
    /// `ExplosionName`, `ExplosionImpact`, `ExplosionExpire`: explosion classes.
    pub explosion_name: Option<String>,
    pub explosion_impact: Option<String>,
    pub explosion_expire: Option<String>,
    /// `LaserTexture`, `LaserGlowColor`, `LaserLength`, `LaserWidth`, `GlowLength`.
    pub laser_texture: Option<String>,
    pub laser_glow_color: Option<[u8; 4]>,
    pub laser_length: Option<f32>,
    pub laser_width: Option<f32>,
    pub glow_length: Option<f32>,
    /// `LightColor`, `LightRadius`: the bolt's dynamic light.
    pub light_color: Option<[u8; 4]>,
    pub light_radius: Option<f32>,
    /// `ImpactEffectSoft`/`Rigid`/`Static`/`Terrain`/`Water`/`Shield` and
    /// the catch-all `ImpactEffect`.
    pub impact_effect: Option<String>,
    pub impact_effect_soft: Option<String>,
    pub impact_effect_rigid: Option<String>,
    pub impact_effect_static: Option<String>,
    pub impact_effect_terrain: Option<String>,
    pub impact_effect_water: Option<String>,
    pub impact_effect_shield: Option<String>,
    /// `ExpireEffect`, `TrailEffect`
    pub expire_effect: Option<String>,
    pub trail_effect: Option<String>,
    /// `OrdnanceSound` (in flight), `CollisionSound` (on impact).
    pub ordnance_sound: Option<String>,
    pub collision_sound: Option<String>,
    /// `Stick*`: what a sticky ordnance sticks to.
    pub stick_person: Option<bool>,
    pub stick_vehicle: Option<bool>,
    pub stick_building: Option<bool>,
    pub stick_terrain: Option<bool>,
}

impl OrdnanceClass {
    pub fn from_resolved(r: &Resolved<'_>) -> Result<Self> {
        check(r, &[OdfKind::Ordnance, OdfKind::Entity], "ordnance")?;
        let g = Get(r);
        Ok(Self {
            name: r.name().to_owned(),
            kind: r.kind(),
            label: r.label().to_owned(),
            chain: chain_names(r),
            geometry_name: g.s("GeometryName"),
            velocity: g.f("Velocity"),
            gravity: g.f("Gravity"),
            lifespan: g.f("LifeSpan"),
            rebound: g.f("Rebound"),
            min_speed: g.f("MinSpeed"),
            acceleration: g.f("Acceleration"),
            turn_rate: g.f("TurnRate"),
            max_damage: g.f("MaxDamage"),
            scales: DamageScales::read(&g),
            explosion_name: g.s("ExplosionName"),
            explosion_impact: g.s("ExplosionImpact"),
            explosion_expire: g.s("ExplosionExpire"),
            laser_texture: g.s("LaserTexture"),
            laser_glow_color: g.color("LaserGlowColor"),
            laser_length: g.f("LaserLength"),
            laser_width: g.f("LaserWidth"),
            glow_length: g.f("GlowLength"),
            light_color: g.color("LightColor"),
            light_radius: g.f("LightRadius"),
            impact_effect: g.s("ImpactEffect"),
            impact_effect_soft: g.s("ImpactEffectSoft"),
            impact_effect_rigid: g.s("ImpactEffectRigid"),
            impact_effect_static: g.s("ImpactEffectStatic"),
            impact_effect_terrain: g.s("ImpactEffectTerrain"),
            impact_effect_water: g.s("ImpactEffectWater"),
            impact_effect_shield: g.s("ImpactEffectShield"),
            expire_effect: g.s("ExpireEffect"),
            trail_effect: g.s("TrailEffect"),
            ordnance_sound: g.s("OrdnanceSound"),
            collision_sound: g.s("CollisionSound"),
            stick_person: g.b("StickPerson"),
            stick_vehicle: g.b("StickVehicle"),
            stick_building: g.b("StickBuilding"),
            stick_terrain: g.b("StickTerrain"),
        })
    }

    /// The explosion this ordnance makes, if any: `ExplosionName`, else
    /// `ExplosionImpact`, else `ExplosionExpire`.
    pub fn explosion(&self) -> Option<&str> {
        self.explosion_name.as_deref().or(self.explosion_impact.as_deref()).or(self.explosion_expire.as_deref())
    }

    /// How far it flies before expiring, ignoring gravity and acceleration:
    /// `Velocity * LifeSpan`, m.
    pub fn reach(&self) -> Option<f32> {
        Some(self.velocity? * self.lifespan?)
    }
}

/// An explosion class (`expc`).
#[derive(Debug, Clone, PartialEq)]
pub struct ExplosionClass {
    pub name: String,
    pub label: String,
    pub chain: Vec<String>,
    /// `Damage` at the centre.
    pub damage: Option<f32>,
    /// `DamageRadiusInner` (full damage) and `DamageRadiusOuter` (none), m.
    pub damage_radius_inner: Option<f32>,
    pub damage_radius_outer: Option<f32>,
    /// `Push`, `PushRadiusInner`, `PushRadiusOuter`
    pub push: Option<f32>,
    pub push_radius_inner: Option<f32>,
    pub push_radius_outer: Option<f32>,
    /// `Shake`, `ShakeLength`, `ShakeRadiusInner`, `ShakeRadiusOuter`: camera shake.
    pub shake: Option<f32>,
    pub shake_length: Option<f32>,
    pub shake_radius_inner: Option<f32>,
    pub shake_radius_outer: Option<f32>,
    pub scales: DamageScales,
    /// `Effect`, `WaterEffect`, `Decal`
    pub effect: Option<String>,
    pub water_effect: Option<String>,
    pub decal: Option<String>,
    /// `LightColor`, `LightRadius`, `LightDuration`
    pub light_color: Option<[u8; 4]>,
    pub light_radius: Option<f32>,
    pub light_duration: Option<f32>,
    /// `SoundProperty`
    pub sound: Option<String>,
}

impl ExplosionClass {
    pub fn from_resolved(r: &Resolved<'_>) -> Result<Self> {
        check(r, &[OdfKind::Explosion], "explosion")?;
        let g = Get(r);
        Ok(Self {
            name: r.name().to_owned(),
            label: r.label().to_owned(),
            chain: chain_names(r),
            damage: g.f("Damage"),
            damage_radius_inner: g.f("DamageRadiusInner"),
            damage_radius_outer: g.f("DamageRadiusOuter"),
            push: g.f("Push"),
            push_radius_inner: g.f("PushRadiusInner"),
            push_radius_outer: g.f("PushRadiusOuter"),
            shake: g.f("Shake"),
            shake_length: g.f("ShakeLength"),
            shake_radius_inner: g.f("ShakeRadiusInner"),
            shake_radius_outer: g.f("ShakeRadiusOuter"),
            scales: DamageScales::read(&g),
            effect: g.s("Effect"),
            water_effect: g.s("WaterEffect"),
            decal: g.s("Decal"),
            light_color: g.color("LightColor"),
            light_radius: g.f("LightRadius"),
            light_duration: g.f("LightDuration"),
            sound: g.s("SoundProperty"),
        })
    }
}

/// A weapon with the ordnance it fires and the explosion that makes: the
/// whole damage path.
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponPath {
    pub weapon: WeaponClass,
    pub ordnance: Option<OrdnanceClass>,
    pub secondary_ordnance: Option<OrdnanceClass>,
    pub explosion: Option<ExplosionClass>,
    /// Classes the weapon names that are not loaded or not readable.
    pub missing: Vec<String>,
}

impl OdfDb {
    pub fn soldier(&self, name: &str) -> Result<SoldierClass> {
        SoldierClass::from_resolved(&self.resolve(name)?)
    }

    pub fn weapon(&self, name: &str) -> Result<WeaponClass> {
        WeaponClass::from_resolved(&self.resolve(name)?)
    }

    pub fn ordnance(&self, name: &str) -> Result<OrdnanceClass> {
        OrdnanceClass::from_resolved(&self.resolve(name)?)
    }

    pub fn explosion(&self, name: &str) -> Result<ExplosionClass> {
        ExplosionClass::from_resolved(&self.resolve(name)?)
    }

    /// A weapon and everything its shots are made of. Fails only when the
    /// weapon itself cannot be read; missing ordnance or explosions are
    /// listed in [`WeaponPath::missing`].
    pub fn weapon_path(&self, name: &str) -> Result<WeaponPath> {
        let weapon = self.weapon(name)?;
        let mut missing = Vec::new();
        let mut ordnance_of = |n: &Option<String>| {
            let n = n.as_deref()?;
            self.ordnance(n).map_err(|e| missing.push(format!("{n}: {e}"))).ok()
        };
        let ordnance = ordnance_of(&weapon.ordnance_name);
        let secondary_ordnance = ordnance_of(&weapon.secondary_ordnance_name);
        let explosion = ordnance
            .as_ref()
            .and_then(|o| o.explosion())
            .and_then(|n| self.explosion(n).map_err(|e| missing.push(format!("{n}: {e}"))).ok());
        Ok(WeaponPath { weapon, ordnance, secondary_ordnance, explosion, missing })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{class, file};
    use super::*;

    #[test]
    fn value_parsing() {
        assert_eq!(parse_f32(".25"), Some(0.25));
        assert_eq!(parse_f32("1e+37"), Some(1e37));
        assert_eq!(parse_f32("1.2 FromEdge"), Some(1.2));
        assert_eq!(parse_f32("rifle"), None);
        assert_eq!(parse_i32("5.0"), Some(5));
        assert_eq!(parse_i32("-1"), Some(-1));
        assert_eq!(parse_i32("0.5"), None);
        assert_eq!(parse_vec3("0.0 1.8 0.0"), Some([0.0, 1.8, 0.0]));
        assert_eq!(parse_vec3("1 2"), None);
        assert_eq!(parse_color("255 198 62"), Some([255, 198, 62, 255]));
        assert_eq!(parse_color("253 43 43 100"), Some([253, 43, 43, 100]));
        assert_eq!(parse_bool("0"), Some(false));
        assert_eq!(parse_bool("1"), Some(true));
    }

    #[test]
    fn soldier_weapon_path() {
        let bytes = file(&[
            class(b"expc", "exp", "explosion", &[("Damage", "450.0"), ("DamageRadiusOuter", "6.5")]),
            class(b"ordc", "ord", "sticky", &[("Velocity", "25.0"), ("LifeSpan", "0.6"), ("ExplosionExpire", "exp")]),
            class(b"wpnc", "gren", "grenade", &[("OrdnanceName", "ord"), ("ShotDelay", "1.3"), ("OffhandWeapon", "1")]),
            class(b"wpnc", "rifle", "cannon", &[("OrdnanceName", "missing_ord"), ("ShotDelay", "0.2")]),
            class(
                b"entc",
                "trooper",
                "soldier",
                &[
                    ("MaxHealth", "400.0"),
                    ("ControlSpeed", "stand  1.00 1.00 1.00"),
                    ("ControlSpeed", "sprint 1.50 0.50 0.35"),
                    ("WeaponSection", "1"),
                    ("WeaponName", "rifle"),
                    ("WeaponAmmo", "5"),
                    ("WeaponSection", "2"),
                    ("WeaponName", "gren"),
                    ("WeaponAmmo", "4"),
                    ("WeaponChannel", "1"),
                    ("CameraSection", "STAND"),
                    ("EyePointOffset", "0.0 1.8 0.0"),
                    ("CameraSection", "CROUCH"),
                    ("EyePointOffset", "0.0 1.3 0.0"),
                    ("FirstPerson", "IMP\\impstrp;imp_1st_stormtrooper"),
                ],
            ),
        ]);
        let mut db = OdfDb::new();
        db.load("t.lvl", &bytes).unwrap();
        let s = db.soldier("trooper").unwrap();
        assert_eq!(s.max_health, Some(400.0));
        assert_eq!(s.control_speeds[1], ControlSpeed { posture: "sprint".into(), factors: [1.5, 0.5, 0.35] });
        assert_eq!(s.weapons.len(), 2);
        assert_eq!(s.weapons[1], WeaponSlot { section: Some(2), name: "gren".into(), ammo: Some(4), channel: 1 });
        assert_eq!(s.camera("crouch").unwrap().eye_point_offset, Some([0.0, 1.3, 0.0]));
        assert_eq!(s.first_person_model(), Some("imp_1st_stormtrooper"));

        let p = db.weapon_path("gren").unwrap();
        assert_eq!(p.weapon.offhand, Some(true));
        let o = p.ordnance.unwrap();
        assert!((o.reach().unwrap() - 15.0).abs() < 1e-4);
        assert_eq!(p.explosion.unwrap().damage, Some(450.0));
        assert!(p.missing.is_empty());

        let p = db.weapon_path("rifle").unwrap();
        assert_eq!(p.weapon.rounds_per_second(), Some(5.0));
        assert!(p.ordnance.is_none());
        assert_eq!(p.missing.len(), 1);
        assert!(matches!(db.weapon("trooper"), Err(Error::WrongKind { .. })));
    }

    /// The Mos Eisley riflemen read from the real files, in the game's load
    /// order. Skipped when no install is found.
    #[test]
    fn real_riflemen() {
        let Some(root) = crate::install::find() else {
            eprintln!("no install found; skipping");
            return;
        };
        let dir = crate::install::lvl_dir(&root);
        let mut db = OdfDb::new();
        for f in ["ingame.lvl", "side/imp.lvl", "side/all.lvl"] {
            let report = db.load(f, &std::fs::read(dir.join(f)).unwrap()).unwrap();
            assert!(report.problems.is_empty(), "{f}: {:?}", report.problems);
        }
        let imp = db.soldier("imp_inf_rifleman").unwrap();
        assert_eq!(imp.label, "soldier");
        assert_eq!(imp.chain.last().map(String::as_str), Some("com_inf_default"));
        assert_eq!((imp.max_health, imp.max_speed, imp.jump_height), (Some(400.0), Some(7.0), Some(1.78)));
        assert_eq!(imp.camera("STAND").unwrap().eye_point_offset, Some([0.0, 1.8, 0.0]));
        let slot = &imp.weapons[0];
        assert_eq!((slot.name.as_str(), slot.ammo, slot.channel), ("imp_weap_inf_rifle", Some(5), 0));
        assert!(imp.weapons.iter().any(|w| w.channel == 1 && w.name == "imp_weap_inf_thermaldetonator"));

        let e11 = db.weapon_path("imp_weap_inf_rifle").unwrap();
        assert_eq!((e11.weapon.shot_delay, e11.weapon.rounds_per_clip), (Some(0.166), Some(50)));
        assert_eq!(e11.weapon.spread.per_shot, Some(0.75));
        let bolt = e11.ordnance.unwrap();
        assert_eq!((bolt.label.as_str(), bolt.velocity, bolt.max_damage), ("bolt", Some(300.0), Some(60.0)));
        assert_eq!(bolt.scales.vehicle, Some(0.1));

        let a280 = db.weapon_path(&db.soldier("all_inf_rifleman").unwrap().weapons[0].name).unwrap();
        assert_eq!(a280.weapon.name, "all_weap_inf_rifle");
        assert_eq!(a280.weapon.shot_delay, Some(0.2));
        assert_eq!(a280.ordnance.unwrap().max_damage, Some(75.0));

        let det = db.weapon_path("imp_weap_inf_thermaldetonator").unwrap();
        let exp = det.explosion.unwrap();
        assert_eq!((exp.damage, exp.damage_radius_inner, exp.damage_radius_outer), (Some(450.0), Some(4.5), Some(6.5)));
    }
}
