//! Teams, conquest rules and unit numbers, flattened from the mission setup
//! and the typed ODF views into plain values a shooter can use directly.
//!
//! Every number is the `.odf` value as written (metres, seconds, m/s, hit
//! points). A field no class of the chain sets gets the default named in
//! its doc, taken from the retail base classes (`com_inf_default`,
//! `com_weap_inf_rifle`) where they set it, and its name is listed in
//! `defaulted`.

use gc_data::mission::MissionSetup;
use swbf_assets::odf::{self, OdfDb};

/// One team of the battle.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Team {
    /// Team number (1 and 2 are the armies, 3+ locals).
    pub id: i32,
    /// `SetTeamName` (`imp`).
    pub name: Option<String>,
    /// Side key from `SetupTeams` (`imp`).
    pub side: Option<String>,
    /// Soldiers on the field at once (`SetUnitCount`).
    pub units: i32,
    /// Starting tickets (`SetReinforcementCount`); -1 when unset (locals).
    pub tickets: i32,
    pub classes: Vec<TeamClass>,
    /// Hero class, if any (lowercase).
    pub hero: Option<String>,
    pub friends: Vec<i32>,
    pub enemies: Vec<i32>,
    /// `SetTeamAggressiveness`.
    pub aggressiveness: Option<f32>,
}

/// A class a team spawns.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TeamClass {
    pub class: String,
    /// Minimum (and maximum, when set) number on the field.
    pub min: i32,
    pub max: Option<i32>,
    /// Role slot from `SetupTeams` (`soldier`, `assault`, `sniper`, ...).
    pub role: Option<String>,
}

/// Conquest rules of the mission.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConquestRules {
    /// `teamATT` / `SetAttackingTeam` (1 on tat2g_con).
    pub attacking_team: i32,
    /// `teamDEF` (2).
    pub defending_team: i32,
    /// Tickets lost per second by a team holding fewer than half the posts'
    /// bleed value (`defaultBleedRate`, 1/3).
    pub bleed_rate: f32,
    /// Seconds a team must hold every post before the other loses (20).
    pub defeat_timer_seconds: f32,
    /// `multiplayerRules`: the defeat timer applies (true on every `_con`).
    pub multiplayer_rules: bool,
    /// `timeLimit` in seconds; 0 for none.
    pub time_limit: f32,
    /// `SetSpawnDelay(a, b)` (meaning of the two numbers unverified).
    pub spawn_delay: Option<(f32, f32)>,
}

impl Default for ConquestRules {
    fn default() -> Self {
        Self {
            attacking_team: 1,
            defending_team: 2,
            bleed_rate: 1.0 / 3.0,
            defeat_timer_seconds: 20.0,
            multiplayer_rules: true,
            time_limit: 0.0,
            spawn_delay: None,
        }
    }
}

/// A class's numbers and the team that spawns it.
#[derive(Debug, Clone, PartialEq)]
pub struct UnitData {
    /// Lowercase class name (`imp_inf_rifleman`).
    pub class: String,
    pub team: i32,
    /// Role slot (`soldier`, `hero`, ...).
    pub role: Option<String>,
    pub soldier: SoldierStats,
    /// Weapons in slot order (`WeaponSection`), primary channel first.
    pub weapons: Vec<WeaponStats>,
}

impl UnitData {
    /// The weapon in slot 1 of channel 0 (the main gun), if any.
    pub fn primary(&self) -> Option<&WeaponStats> {
        self.weapons.iter().find(|w| w.channel == 0)
    }

    /// How the main gun's bolts look, from its ordnance, if it has any.
    pub fn bolt_look(&self) -> Option<BoltLook> {
        let o = self.primary()?.ordnance.as_ref()?;
        Some(BoltLook {
            ordnance: o.class.clone(),
            texture: o.laser_texture.clone(),
            color: o.laser_color.or(o.light_color),
            length: o.laser_length,
            width: o.laser_width,
        })
    }
}

/// How a gun's bolts look (`LaserTexture`, `LaserGlowColor`,
/// `LaserLength`, `LaserWidth` of its ordnance), for colouring bolts by
/// the shooter's ordnance (the Clone Wars era: Republic blue, CIS red)
/// rather than by team.
///
/// Only the start colour is read. The ordnance's `EndLaserGlowColor` and
/// `EndLightColor` are left out on purpose: the Republic rifle inherits a
/// red end colour (160, 43, 43) from `com_weap_inf_rifle_ord`, so a bolt
/// that faded to the data's end colour would turn clone fire red, against
/// "red bolts always read as enemy fire" (`docs/design/clone-wars.md`
/// 12.3). A fade, if one comes, derives its end colour from the start.
#[derive(Debug, Clone, PartialEq)]
pub struct BoltLook {
    /// The ordnance class (`rep_weap_inf_rifle_ord`).
    pub ordnance: String,
    /// `com_sfx_laser_blue`, ...
    pub texture: Option<String>,
    /// `LaserGlowColor`, or the bolt's `LightColor` when it sets none
    /// (RGBA, 0 to 255).
    pub color: Option<[u8; 4]>,
    pub length: Option<f32>,
    pub width: Option<f32>,
}

/// A soldier class's numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct SoldierStats {
    pub class: String,
    /// The class and its ancestors, most derived first.
    pub chain: Vec<String>,
    /// `MaxHealth` (default 400).
    pub health: f32,
    /// `MaxShield` (default 0).
    pub shield: f32,
    /// `MaxSpeed`: running speed, m/s (default 7).
    pub run_speed: f32,
    /// `MaxStrafeSpeed`, m/s (default 5.25).
    pub strafe_speed: f32,
    /// `MaxTurnSpeed` as written (default 5; unit unknown).
    pub turn_speed: f32,
    /// `Acceleration`, m/s^2 (default 70).
    pub acceleration: f32,
    /// `SprintAccelerateTime`, s (default 0.35).
    pub sprint_accelerate_time: f32,
    /// `JumpHeight`, m (default 1.78).
    pub jump_height: f32,
    /// `JumpForwardSpeedFactor` (1.3), `JumpStrafeSpeedFactor` (1.0),
    /// `RollSpeedFactor` (1.5).
    pub jump_forward_factor: f32,
    pub jump_strafe_factor: f32,
    pub roll_speed_factor: f32,
    /// `ControlSpeed` lines: posture and forward / strafe / turn factors.
    pub control_speeds: Vec<(String, [f32; 3])>,
    /// `EnergyBar` (120): the sprint and roll stamina pool.
    pub energy_max: f32,
    /// `EnergyRestore` (10) per second while moving, `EnergyRestoreIdle`
    /// (15) while still.
    pub energy_restore: f32,
    pub energy_restore_idle: f32,
    /// `EnergyDrainSprint` (20) per second; sprinting needs
    /// `EnergyMinSprint` (20) to start.
    pub energy_drain_sprint: f32,
    pub energy_min_sprint: f32,
    /// `EnergyCostJump` (0), `EnergyCostRoll` (25).
    pub energy_cost_jump: f32,
    pub energy_cost_roll: f32,
    /// Eye height above the feet standing, crouched and prone, m
    /// (`EyePointOffset` y of the `STAND`, `CROUCH`, `PRONE` camera
    /// sections; defaults 1.8, 1.3, 0.5).
    pub eye_stand: f32,
    pub eye_crouch: f32,
    pub eye_prone: f32,
    /// `AimValue` (1) and the `AimFactor*` percentages: posture stand
    /// (100), crouch (140), prone (160), special (50), strafing (60),
    /// moving (70). What they scale is not known; higher looks steadier.
    pub aim_value: f32,
    pub aim_stand: f32,
    pub aim_crouch: f32,
    pub aim_prone: f32,
    pub aim_special: f32,
    pub aim_strafe: f32,
    pub aim_move: f32,
    /// `FirstPersonFOV` (70) and `ThirdPersonFOV` (65), degrees.
    pub first_person_fov: f32,
    pub third_person_fov: f32,
    /// `GeometryName`: the third-person model (`imp_inf_stormtrooper`).
    pub model: Option<String>,
    /// `OverrideTexture`: replaces the model's diffuse texture.
    pub override_texture: Option<String>,
    /// `FirstPerson` model (`imp_1st_stormtrooper`) and the level folder
    /// before the `;` (`IMP\impstrp`).
    pub first_person_model: Option<String>,
    pub first_person_lvl: Option<String>,
    /// `SkeletonName`, `AnimationName`: unset on retail soldiers (the engine
    /// uses the `human` banks).
    pub skeleton: Option<String>,
    pub animation: Option<String>,
    /// `AISizeType` (`SOLDIER`).
    pub ai_size_type: Option<String>,
    /// Fields that fell back to their default.
    pub defaulted: Vec<&'static str>,
}

impl SoldierStats {
    /// The forward / strafe / turn factors of a posture (`stand`, `crouch`,
    /// `prone`, `sprint`, `jump`, `roll`...); the retail `com_inf_default`
    /// values when the class has none, else 1.
    pub fn control_speed(&self, posture: &str) -> [f32; 3] {
        if let Some((_, f)) = self.control_speeds.iter().find(|(p, _)| p.eq_ignore_ascii_case(posture)) {
            return *f;
        }
        match posture.to_ascii_lowercase().as_str() {
            "crouch" => [0.7, 0.6, 1.0],
            "prone" => [0.3, 0.2, 0.5],
            "sprint" => [1.5, 0.5, 0.35],
            "jump" => [0.03, 0.03, 0.35],
            "roll" => [0.02, 0.02, 0.35],
            _ => [1.0; 3],
        }
    }

    /// Sprint speed, m/s: `run_speed` times the sprint forward factor.
    pub fn sprint_speed(&self) -> f32 {
        self.run_speed * self.control_speed("sprint")[0]
    }

    /// Initial upward speed that reaches `jump_height` under `gravity` (m/s^2).
    pub fn jump_speed(&self, gravity: f32) -> f32 {
        (2.0 * gravity.abs() * self.jump_height.max(0.0)).sqrt()
    }
}

/// A weapon's numbers, with what it fires.
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponStats {
    pub class: String,
    /// Engine class label: `cannon` (blasters), `launcher`, `grenade`,
    /// `melee`, `dispenser`, `remote`, `repair`, `detonator`...
    pub label: String,
    pub chain: Vec<String>,
    /// `WeaponSection` of the soldier (1-based slot).
    pub slot: i32,
    /// `WeaponChannel`: 0 primary fire, 1 secondary (grenades, gadgets).
    pub channel: i32,
    /// `WeaponAmmo`: spare clips carried (0 = endless, as pistols).
    pub spare_clips: i32,
    /// `OffhandWeapon`.
    pub offhand: bool,
    /// `GeometryName`, `HighResGeometry` (first person), `FirePointName`.
    pub model: Option<String>,
    pub high_res_model: Option<String>,
    pub fire_point: Option<String>,
    /// `ShotDelay`, s between shots (default 0.2).
    pub shot_delay: f32,
    /// Shots per second: `1 / shot_delay`.
    pub fire_rate: f32,
    /// `TriggerSingle`: one shot per trigger pull (default false).
    pub semi_auto: bool,
    /// `RoundsPerClip` (default 50).
    pub clip_size: i32,
    /// `ReloadTime`, s (default 1.5).
    pub reload_time: f32,
    /// `SalvoCount` (1), `ShotsPerSalvo` (1), `SalvoDelay` s (0).
    pub salvo_count: i32,
    pub shots_per_salvo: i32,
    pub salvo_delay: f32,
    /// `HeatPerShot`, `HeatRecoverRate` (per s), `HeatThreshold`: overheat
    /// (all 0 when the weapon does not heat).
    pub heat_per_shot: f32,
    pub heat_recover_rate: f32,
    pub heat_threshold: f32,
    /// `PitchSpread` and `YawSpread`: base cone, degrees (default 0.225).
    pub spread_pitch: f32,
    pub spread_yaw: f32,
    /// `SpreadPerShot` (0.75) added per shot up to `SpreadLimit` (1.25),
    /// recovering `SpreadRecoverRate` (2) per second; `SpreadThreshold` (0).
    pub spread_per_shot: f32,
    pub spread_limit: f32,
    pub spread_recover_rate: f32,
    pub spread_threshold: f32,
    /// Posture and movement spread terms (`StandStillSpread`, ...; 0 unset).
    pub spread_stand_still: f32,
    pub spread_stand_move: f32,
    pub spread_crouch_still: f32,
    pub spread_crouch_move: f32,
    pub spread_prone_still: f32,
    pub spread_prone_move: f32,
    /// `RecoilLengthLight` (0.1 s), `RecoilStrengthLight` (1.0),
    /// `RecoilDecayLight` (0); the heavy variants (0.1, 0.2, 0) and
    /// `RecoilDelayHeavy` (0); `KickStrength`, `KickBuildup`, `KickSpread` (0).
    pub recoil_length_light: f32,
    pub recoil_strength_light: f32,
    pub recoil_decay_light: f32,
    pub recoil_length_heavy: f32,
    pub recoil_strength_heavy: f32,
    pub recoil_decay_heavy: f32,
    pub recoil_delay_heavy: f32,
    pub kick_strength: f32,
    pub kick_buildup: f32,
    pub kick_spread: f32,
    /// `ZoomMin` / `ZoomMax` magnification (default 1, no zoom), `ZoomRate`.
    pub zoom_min: f32,
    pub zoom_max: f32,
    pub zoom_rate: f32,
    /// `ZoomFirstPerson`, `SniperScope`.
    pub zoom_first_person: bool,
    pub sniper_scope: bool,
    /// AI engagement ranges, m: `MinRange` (0), `OptimalRange` (24),
    /// `MaxRange` (64).
    pub min_range: f32,
    pub optimal_range: f32,
    pub max_range: f32,
    /// `LockOnRange`, `LockTime` (0 for weapons without lock-on).
    pub lock_on_range: f32,
    pub lock_time: f32,
    /// `AutoAimSize` (0).
    pub auto_aim_size: f32,
    pub ordnance: Option<OrdnanceStats>,
    pub secondary_ordnance: Option<OrdnanceStats>,
    pub defaulted: Vec<&'static str>,
}

impl WeaponStats {
    /// Damage of one direct hit on a soldier: ordnance damage times its
    /// person scale; 0 without ordnance.
    pub fn damage_per_hit(&self) -> f32 {
        self.ordnance.as_ref().map_or(0.0, |o| o.damage * o.person_scale)
    }
}

/// What a weapon fires.
#[derive(Debug, Clone, PartialEq)]
pub struct OrdnanceStats {
    pub class: String,
    /// Engine label: `bolt`, `bullet`, `missile`, `shell`, `sticky`, `beam`...
    pub label: String,
    /// `Velocity`, m/s (default 300).
    pub velocity: f32,
    /// `Gravity`: multiplier on world gravity (default 0 for bolts, bullets
    /// and beams, else 1).
    pub gravity: f32,
    /// `LifeSpan`, s (default 0.8).
    pub lifespan: f32,
    /// `velocity * lifespan`: reach ignoring gravity, m.
    pub range: f32,
    /// `MaxDamage` on a direct hit (default 0).
    pub damage: f32,
    /// Damage multipliers (`PersonScale`, `DroidScale`, `AnimalScale`,
    /// `VehicleScale`, `ShieldScale`, `BuildingScale`; default 1).
    pub person_scale: f32,
    pub droid_scale: f32,
    pub animal_scale: f32,
    pub vehicle_scale: f32,
    pub shield_scale: f32,
    pub building_scale: f32,
    /// `Rebound` (0).
    pub rebound: f32,
    /// `LaserTexture`, `LaserGlowColor`, `LaserLength`, `LaserWidth`: how a
    /// bolt looks, when set.
    pub laser_texture: Option<String>,
    pub laser_color: Option<[u8; 4]>,
    pub laser_length: Option<f32>,
    pub laser_width: Option<f32>,
    /// `LightColor`, `LightRadius`: the bolt's light, when set.
    pub light_color: Option<[u8; 4]>,
    pub light_radius: Option<f32>,
    pub explosion: Option<ExplosionStats>,
    pub defaulted: Vec<&'static str>,
}

/// An explosion's numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct ExplosionStats {
    pub class: String,
    /// `Damage` at the centre (0).
    pub damage: f32,
    /// `DamageRadiusInner` (full damage) and `DamageRadiusOuter` (none), m.
    pub radius_inner: f32,
    pub radius_outer: f32,
    /// `Push` and its radii (0).
    pub push: f32,
    pub push_radius_inner: f32,
    pub push_radius_outer: f32,
    /// `Shake`, `ShakeLength` (camera shake; 0).
    pub shake: f32,
    pub shake_length: f32,
    /// `PersonScale`, `VehicleScale`, `BuildingScale` (1).
    pub person_scale: f32,
    pub vehicle_scale: f32,
    pub building_scale: f32,
}

/// `v`, or `default` with `name` recorded as defaulted.
fn or(v: Option<f32>, default: f32, name: &'static str, d: &mut Vec<&'static str>) -> f32 {
    match v.filter(|x| x.is_finite()) {
        Some(x) => x,
        None => {
            d.push(name);
            default
        }
    }
}

fn ori(v: Option<i32>, default: i32, name: &'static str, d: &mut Vec<&'static str>) -> i32 {
    v.unwrap_or_else(|| {
        d.push(name);
        default
    })
}

/// The soldier numbers of `class`.
pub fn soldier_stats(db: &OdfDb, class: &str) -> odf::Result<SoldierStats> {
    let s = db.soldier(class)?;
    let resolved = db.resolve(class)?;
    let mut d = Vec::new();
    let eye = |name: &str| s.camera(name).and_then(|c| c.eye_point_offset).map(|v| v[1]);
    let fp = s.first_person.clone();
    let first_person_lvl = fp.as_deref().and_then(|f| f.rsplit_once(';')).map(|(l, _)| l.to_owned());
    Ok(SoldierStats {
        class: s.name.to_ascii_lowercase(),
        chain: s.chain.clone(),
        health: or(s.max_health, 400.0, "health", &mut d),
        shield: or(s.max_shield, 0.0, "shield", &mut d),
        run_speed: or(s.max_speed, 7.0, "run_speed", &mut d),
        strafe_speed: or(s.max_strafe_speed, 5.25, "strafe_speed", &mut d),
        turn_speed: or(s.max_turn_speed, 5.0, "turn_speed", &mut d),
        acceleration: or(s.acceleration, 70.0, "acceleration", &mut d),
        sprint_accelerate_time: or(s.sprint_accelerate_time, 0.35, "sprint_accelerate_time", &mut d),
        jump_height: or(s.jump_height, 1.78, "jump_height", &mut d),
        jump_forward_factor: or(s.jump_forward_speed_factor, 1.3, "jump_forward_factor", &mut d),
        jump_strafe_factor: or(s.jump_strafe_speed_factor, 1.0, "jump_strafe_factor", &mut d),
        roll_speed_factor: or(s.roll_speed_factor, 1.5, "roll_speed_factor", &mut d),
        control_speeds: s.control_speeds.iter().map(|c| (c.posture.to_ascii_lowercase(), c.factors)).collect(),
        energy_max: or(s.energy.bar, 120.0, "energy_max", &mut d),
        energy_restore: or(s.energy.restore, 10.0, "energy_restore", &mut d),
        energy_restore_idle: or(s.energy.restore_idle, 15.0, "energy_restore_idle", &mut d),
        energy_drain_sprint: or(s.energy.drain_sprint, 20.0, "energy_drain_sprint", &mut d),
        energy_min_sprint: or(s.energy.min_sprint, 20.0, "energy_min_sprint", &mut d),
        energy_cost_jump: or(s.energy.cost_jump, 0.0, "energy_cost_jump", &mut d),
        energy_cost_roll: or(s.energy.cost_roll, 25.0, "energy_cost_roll", &mut d),
        eye_stand: or(eye("STAND"), 1.8, "eye_stand", &mut d),
        eye_crouch: or(eye("CROUCH"), 1.3, "eye_crouch", &mut d),
        eye_prone: or(eye("PRONE"), 0.5, "eye_prone", &mut d),
        aim_value: or(s.aim.value, 1.0, "aim_value", &mut d),
        aim_stand: or(s.aim.stand, 100.0, "aim_stand", &mut d),
        aim_crouch: or(s.aim.crouch, 140.0, "aim_crouch", &mut d),
        aim_prone: or(s.aim.prone, 160.0, "aim_prone", &mut d),
        aim_special: or(s.aim.special, 50.0, "aim_special", &mut d),
        aim_strafe: or(s.aim.strafe, 60.0, "aim_strafe", &mut d),
        aim_move: or(s.aim.moving, 70.0, "aim_move", &mut d),
        first_person_fov: or(s.first_person_fov, 70.0, "first_person_fov", &mut d),
        third_person_fov: or(s.third_person_fov, 65.0, "third_person_fov", &mut d),
        model: s.geometry_name.clone(),
        override_texture: resolved.get("OverrideTexture").map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()),
        first_person_model: s.first_person_model().map(str::to_owned),
        first_person_lvl,
        skeleton: s.skeleton_name.clone(),
        animation: s.animation_name.clone(),
        ai_size_type: s.ai_size_type.clone(),
        defaulted: d,
    })
}

fn explosion_stats(e: &odf::ExplosionClass) -> ExplosionStats {
    let f = |v: Option<f32>, def: f32| v.filter(|x| x.is_finite()).unwrap_or(def);
    ExplosionStats {
        class: e.name.to_ascii_lowercase(),
        damage: f(e.damage, 0.0),
        radius_inner: f(e.damage_radius_inner, 0.0),
        radius_outer: f(e.damage_radius_outer, 0.0),
        push: f(e.push, 0.0),
        push_radius_inner: f(e.push_radius_inner, 0.0),
        push_radius_outer: f(e.push_radius_outer, 0.0),
        shake: f(e.shake, 0.0),
        shake_length: f(e.shake_length, 0.0),
        person_scale: f(e.scales.person, 1.0),
        vehicle_scale: f(e.scales.vehicle, 1.0),
        building_scale: f(e.scales.building, 1.0),
    }
}

fn ordnance_stats(db: &OdfDb, o: &odf::OrdnanceClass) -> OrdnanceStats {
    let mut d = Vec::new();
    let ballistic = !matches!(o.label.to_ascii_lowercase().as_str(), "bolt" | "bullet" | "beam");
    let velocity = or(o.velocity, 300.0, "velocity", &mut d);
    let lifespan = or(o.lifespan, 0.8, "lifespan", &mut d);
    let explosion = o.explosion().and_then(|n| db.explosion(n).ok()).map(|e| explosion_stats(&e));
    OrdnanceStats {
        class: o.name.to_ascii_lowercase(),
        label: o.label.clone(),
        velocity,
        gravity: or(o.gravity, if ballistic { 1.0 } else { 0.0 }, "gravity", &mut d),
        lifespan,
        range: velocity * lifespan,
        damage: or(o.max_damage, 0.0, "damage", &mut d),
        person_scale: or(o.scales.person, 1.0, "person_scale", &mut d),
        droid_scale: or(o.scales.droid, 1.0, "droid_scale", &mut d),
        animal_scale: or(o.scales.animal, 1.0, "animal_scale", &mut d),
        vehicle_scale: or(o.scales.vehicle, 1.0, "vehicle_scale", &mut d),
        shield_scale: or(o.scales.shield, 1.0, "shield_scale", &mut d),
        building_scale: or(o.scales.building, 1.0, "building_scale", &mut d),
        rebound: or(o.rebound, 0.0, "rebound", &mut d),
        laser_texture: o.laser_texture.clone(),
        laser_color: o.laser_glow_color,
        laser_length: o.laser_length,
        laser_width: o.laser_width,
        light_color: o.light_color,
        light_radius: o.light_radius,
        explosion,
        defaulted: d,
    }
}

/// The numbers of weapon `class` held in `slot`.
pub fn weapon_stats(db: &OdfDb, slot: &odf::views::WeaponSlot, index: usize) -> odf::Result<WeaponStats> {
    let path = db.weapon_path(&slot.name)?;
    let w = &path.weapon;
    let mut d = Vec::new();
    let shot_delay = or(w.shot_delay, 0.2, "shot_delay", &mut d).max(1e-3);
    let sp = &w.spread;
    let rc = &w.recoil;
    let ord = |o: &Option<odf::OrdnanceClass>| o.as_ref().map(|o| ordnance_stats(db, o));
    Ok(WeaponStats {
        class: w.name.to_ascii_lowercase(),
        label: w.label.clone(),
        chain: w.chain.clone(),
        slot: slot.section.unwrap_or(index as i32 + 1),
        channel: slot.channel,
        spare_clips: slot.ammo.unwrap_or(0),
        offhand: w.offhand.unwrap_or(false),
        model: w.geometry_name.clone(),
        high_res_model: w.high_res_geometry.clone(),
        fire_point: w.fire_point_name.clone(),
        shot_delay,
        fire_rate: 1.0 / shot_delay,
        semi_auto: w.trigger_single.unwrap_or(false),
        clip_size: ori(w.rounds_per_clip, 50, "clip_size", &mut d),
        reload_time: or(w.reload_time, 1.5, "reload_time", &mut d),
        salvo_count: ori(w.salvo_count, 1, "salvo_count", &mut d),
        shots_per_salvo: ori(w.shots_per_salvo, 1, "shots_per_salvo", &mut d),
        salvo_delay: or(w.salvo_delay, 0.0, "salvo_delay", &mut d),
        heat_per_shot: or(w.heat_per_shot, 0.0, "heat_per_shot", &mut d),
        heat_recover_rate: or(w.heat_recover_rate, 0.0, "heat_recover_rate", &mut d),
        heat_threshold: or(w.heat_threshold, 0.0, "heat_threshold", &mut d),
        spread_pitch: or(sp.pitch, 0.225, "spread_pitch", &mut d),
        spread_yaw: or(sp.yaw, 0.225, "spread_yaw", &mut d),
        spread_per_shot: or(sp.per_shot, 0.75, "spread_per_shot", &mut d),
        spread_limit: or(sp.limit, 1.25, "spread_limit", &mut d),
        spread_recover_rate: or(sp.recover_rate, 2.0, "spread_recover_rate", &mut d),
        spread_threshold: or(sp.threshold, 0.0, "spread_threshold", &mut d),
        spread_stand_still: or(sp.stand_still, 0.0, "spread_stand_still", &mut d),
        spread_stand_move: or(sp.stand_move, 0.0, "spread_stand_move", &mut d),
        spread_crouch_still: or(sp.crouch_still, 0.0, "spread_crouch_still", &mut d),
        spread_crouch_move: or(sp.crouch_move, 0.0, "spread_crouch_move", &mut d),
        spread_prone_still: or(sp.prone_still, 0.0, "spread_prone_still", &mut d),
        spread_prone_move: or(sp.prone_move, 0.0, "spread_prone_move", &mut d),
        recoil_length_light: or(rc.length_light, 0.1, "recoil_length_light", &mut d),
        recoil_strength_light: or(rc.strength_light, 1.0, "recoil_strength_light", &mut d),
        recoil_decay_light: or(rc.decay_light, 0.0, "recoil_decay_light", &mut d),
        recoil_length_heavy: or(rc.length_heavy, 0.1, "recoil_length_heavy", &mut d),
        recoil_strength_heavy: or(rc.strength_heavy, 0.2, "recoil_strength_heavy", &mut d),
        recoil_decay_heavy: or(rc.decay_heavy, 0.0, "recoil_decay_heavy", &mut d),
        recoil_delay_heavy: or(rc.delay_heavy, 0.0, "recoil_delay_heavy", &mut d),
        kick_strength: or(rc.kick_strength, 0.0, "kick_strength", &mut d),
        kick_buildup: or(rc.kick_buildup, 0.0, "kick_buildup", &mut d),
        kick_spread: or(rc.kick_spread, 0.0, "kick_spread", &mut d),
        zoom_min: or(w.zoom_min, 1.0, "zoom_min", &mut d),
        zoom_max: or(w.zoom_max, 1.0, "zoom_max", &mut d),
        zoom_rate: or(w.zoom_rate, 0.0, "zoom_rate", &mut d),
        zoom_first_person: w.zoom_first_person.unwrap_or(false),
        sniper_scope: w.sniper_scope.unwrap_or(false),
        min_range: or(w.min_range, 0.0, "min_range", &mut d),
        optimal_range: or(w.optimal_range, 24.0, "optimal_range", &mut d),
        max_range: or(w.max_range, 64.0, "max_range", &mut d),
        lock_on_range: or(w.lock_on_range, 0.0, "lock_on_range", &mut d),
        lock_time: or(w.lock_time, 0.0, "lock_time", &mut d),
        auto_aim_size: or(w.auto_aim_size, 0.0, "auto_aim_size", &mut d),
        ordnance: ord(&path.ordnance),
        secondary_ordnance: ord(&path.secondary_ordnance),
        defaulted: d,
    })
}

/// The unit data of `class` for `team`. Weapons that fail to read are
/// skipped with a warning.
pub fn unit_data(
    db: &OdfDb,
    class: &str,
    team: i32,
    role: Option<String>,
    warnings: &mut Vec<String>,
) -> Option<UnitData> {
    let soldier = match soldier_stats(db, class) {
        Ok(s) => s,
        Err(e) => {
            warnings.push(format!("unit class {class}: {e}"));
            return None;
        }
    };
    let slots = db.soldier(class).map(|s| s.weapons).unwrap_or_default();
    let mut weapons = Vec::new();
    for (i, slot) in slots.iter().enumerate() {
        match weapon_stats(db, slot, i) {
            Ok(w) => weapons.push(w),
            Err(e) => warnings.push(format!("unit class {class}: weapon {}: {e}", slot.name)),
        }
    }
    weapons.sort_by_key(|w| (w.channel, w.slot));
    Some(UnitData { class: class.to_ascii_lowercase(), team, role, soldier, weapons })
}

/// Teams from the mission setup.
pub fn teams(setup: &MissionSetup) -> Vec<Team> {
    setup
        .teams
        .iter()
        .map(|t| Team {
            id: t.team,
            name: t.name.clone(),
            side: t.side.clone(),
            units: t.unit_count.unwrap_or(0),
            tickets: t.reinforcements.unwrap_or(-1),
            classes: t
                .classes
                .iter()
                .map(|c| TeamClass {
                    class: c.class.to_ascii_lowercase(),
                    min: c.min,
                    max: c.max,
                    role: c.role.clone(),
                })
                .collect(),
            hero: t.hero.as_ref().map(|h| h.to_ascii_lowercase()),
            friends: t.friends.clone(),
            enemies: t.enemies.clone(),
            aggressiveness: t.aggressiveness,
        })
        .collect()
}

/// Conquest rules from the mission's conquest objective.
pub fn conquest_rules(setup: &MissionSetup) -> ConquestRules {
    let mut r = ConquestRules { spawn_delay: setup.spawn_delay, ..ConquestRules::default() };
    if let Some(o) = setup.conquest() {
        let f = |k: &str| o.field(k).and_then(|a| a.as_f32()).filter(|v| v.is_finite());
        if let Some(v) = f("teamATT") {
            r.attacking_team = v as i32;
        }
        if let Some(v) = f("teamDEF") {
            r.defending_team = v as i32;
        }
        if let Some(v) = f("defaultBleedRate") {
            r.bleed_rate = v;
        }
        if let Some(v) = f("defeatTimerSeconds") {
            r.defeat_timer_seconds = v;
        }
        if let Some(v) = f("timeLimit") {
            r.time_limit = v;
        }
        if let Some(v) = o.field("multiplayerRules").and_then(|a| a.as_flag()) {
            r.multiplayer_rules = v;
        }
    }
    if let Some(t) = setup.attacking_team {
        r.attacking_team = t;
    }
    r
}
