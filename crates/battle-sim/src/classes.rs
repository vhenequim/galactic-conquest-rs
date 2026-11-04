//! Soldier classes: the tuning a class plays with (the original unit
//! numbers over the modern defaults) and, when loaded, its animated rig
//! for skeleton-fitted hitboxes.

use std::sync::Arc;

use battle_scene::UnitData;
use soldier::{HitboxRig, ThirdPersonRig};

use crate::tuning::{BoltTuning, DamageTuning, MoveTuning, PlayerTuning, SimTuning, WeaponTuning};

/// The animation rig and hitbox capsules of a class (from
/// `soldier::load_soldier`), shared by every soldier of the class.
#[derive(Debug)]
pub struct ClassRig {
    pub rig: ThirdPersonRig,
    pub hitboxes: HitboxRig,
}

/// One playable class.
#[derive(Debug, Clone)]
pub struct ClassSpec {
    /// `imp_inf_rifleman`.
    pub class: String,
    pub movement: MoveTuning,
    pub weapon: WeaponTuning,
    pub bolt: BoltTuning,
    pub damage: DamageTuning,
    /// Health and regeneration.
    pub soldier: PlayerTuning,
    /// `None`: mannequin hitboxes.
    pub rig: Option<Arc<ClassRig>>,
}

impl ClassSpec {
    /// `base`'s numbers with the class's original stats applied (see
    /// [`apply_unit`]).
    pub fn new(class: &str, base: &SimTuning, unit: Option<&UnitData>, rig: Option<Arc<ClassRig>>) -> ClassSpec {
        let mut c = ClassSpec {
            class: class.to_ascii_lowercase(),
            movement: base.movement.clone(),
            weapon: base.weapon.clone(),
            bolt: base.bolt.clone(),
            damage: base.damage.clone(),
            soldier: base.soldier.clone(),
            rig,
        };
        if let Some(u) = unit {
            apply_unit(&mut c.movement, &mut c.weapon, &mut c.damage, &mut c.soldier, u);
        }
        c
    }
}

/// The display name of an original rifle class (the game's own names
/// live in its localisation data, which is not read yet).
pub fn weapon_name(class: &str) -> Option<&'static str> {
    Some(match class.to_ascii_lowercase().as_str() {
        "imp_weap_inf_rifle" => "E-11 blaster rifle",
        "all_weap_inf_rifle" => "A280 blaster rifle",
        "rep_weap_inf_rifle" => "DC-15A blaster rifle",
        "cis_weap_inf_rifle" => "E-5 blaster rifle",
        _ => return None,
    })
}

/// The original numbers of a soldier class and its primary weapon: fire
/// rate, clip, reload time, damage per hit, health, run and strafe speed,
/// jump height and eye heights. Everything else (sprint, ADS, recoil,
/// spread, bolt speed...) keeps the modern choice. Values that are missing
/// or not positive are skipped; the caller sanitises afterwards.
pub fn apply_unit(
    movement: &mut MoveTuning,
    weapon: &mut WeaponTuning,
    damage: &mut DamageTuning,
    soldier: &mut PlayerTuning,
    unit: &UnitData,
) {
    let s = &unit.soldier;
    let ok = |v: f32| v.is_finite() && v > 0.0;
    if let Some(w) = unit.primary() {
        if let Some(name) = weapon_name(&w.class) {
            weapon.name = name.to_string();
        }
        if ok(w.fire_rate) {
            weapon.rounds_per_second = w.fire_rate;
        }
        if w.clip_size > 0 {
            weapon.clip = w.clip_size as u32;
        }
        if ok(w.reload_time) {
            let empty = weapon.empty_reload_time / weapon.reload_time.max(1e-3);
            weapon.reload_time = w.reload_time;
            weapon.empty_reload_time = w.reload_time * empty;
        }
        if ok(w.damage_per_hit()) {
            damage.base = w.damage_per_hit();
        }
    }
    if ok(s.health) {
        soldier.health = s.health;
    }
    if ok(s.run_speed) {
        movement.run_speed = s.run_speed;
    }
    if ok(s.strafe_speed) {
        movement.strafe_speed = s.strafe_speed;
    }
    if ok(s.jump_height) {
        movement.jump_height = s.jump_height;
    }
    if ok(s.eye_stand) && ok(s.eye_crouch) {
        movement.eye_stand = s.eye_stand;
        movement.eye_crouch = s.eye_crouch;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arena_classes_take_their_unit_numbers() {
        let scene = battle_scene::test_arena();
        let base = SimTuning::default();
        let rebel = ClassSpec::new("all_inf_rifleman", &base, scene.unit("all_inf_rifleman"), None);
        // The arena's rebel rifle: 5 shots/s, 75 damage.
        assert_eq!(rebel.weapon.rounds_per_second, 5.0);
        assert_eq!(rebel.damage.base, 75.0);
        assert_eq!(rebel.soldier.health, 400.0);
        let plain = ClassSpec::new("x", &base, None, None);
        assert_eq!(plain.weapon, base.weapon);
    }
}
