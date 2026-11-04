//! Soldier classes: the tuning a class plays with (the original unit
//! numbers over the modern defaults, then the class's own block from
//! [`SimTuning::classes`]) and, when loaded, its animated rig for
//! skeleton-fitted hitboxes.

use std::sync::Arc;

use battle_scene::UnitData;
use soldier::{HitboxRig, ThirdPersonRig};

use crate::tuning::{
    BoltTuning, BotRifleTuning, ClassTuning, DamageTuning, MoveTuning, PlayerTuning, SimTuning, WeaponTuning,
};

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
    /// How bots fire this class's rifle.
    pub bots: BotRifleTuning,
    /// `None`: mannequin hitboxes.
    pub rig: Option<Arc<ClassRig>>,
}

impl ClassSpec {
    /// `base`'s numbers with the class's original stats applied (see
    /// [`apply_unit`]), then the class's own block (see [`apply_class`]).
    pub fn new(class: &str, base: &SimTuning, unit: Option<&UnitData>, rig: Option<Arc<ClassRig>>) -> ClassSpec {
        let name = class.to_ascii_lowercase();
        let mut c = ClassSpec {
            movement: base.movement.clone(),
            weapon: base.weapon.clone(),
            bolt: base.bolt.clone(),
            damage: base.damage.clone(),
            soldier: base.soldier.clone(),
            bots: BotRifleTuning::default(),
            rig,
            class: name,
        };
        if let Some(u) = unit {
            apply_unit(&mut c.movement, &mut c.weapon, &mut c.damage, &mut c.soldier, u);
        }
        if let Some(block) = base.classes.get(&c.class) {
            apply_class(&mut c.weapon, &mut c.damage, &mut c.soldier, block);
            c.bots = block.bots.clone();
        }
        c
    }
}

/// A class's own block over its numbers: health, damage, spread and
/// recoil. Applied after [`apply_unit`], so a block wins over the original
/// data (the lethality and the factions' rifles are modern choices).
pub fn apply_class(weapon: &mut WeaponTuning, damage: &mut DamageTuning, soldier: &mut PlayerTuning, b: &ClassTuning) {
    if let Some(h) = b.health.filter(|h| h.is_finite() && *h > 0.0) {
        soldier.health = h;
    }
    b.damage.apply(damage);
    b.spread.apply(&mut weapon.spread);
    b.recoil.apply(&mut weapon.recoil);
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
/// rate, clip, reload time, damage per hit, health (scaled by
/// `unit_health_scale`), run and strafe speed, jump height and eye
/// heights. Everything else (sprint, ADS, recoil, spread, bolt speed...)
/// keeps the modern choice. Values that are missing or not positive are
/// skipped; the caller sanitises afterwards.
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
    if ok(s.health) && ok(soldier.unit_health_scale) {
        soldier.health = s.health * soldier.unit_health_scale;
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

    use crate::ballistics::damage;
    use crate::hitbox::Zone;
    use crate::tuning::{DamagePatch, Falloff};

    /// Bolts of `class` at `distance` that kill a full-health soldier of
    /// `victim`, hitting `zones` in turn (repeating the last).
    fn hits_to_kill(class: &ClassSpec, victim: &ClassSpec, zones: &[Zone], distance: f32) -> usize {
        let mut health = victim.soldier.health;
        for i in 0..100 {
            health -= damage(&class.damage, zones[i.min(zones.len() - 1)], distance);
            // Kills check `health <= 0`, so an exact sum kills.
            if health <= 0.0 {
                return i + 1;
            }
        }
        usize::MAX
    }

    fn riflemen() -> (ClassSpec, ClassSpec) {
        // The arena's units carry the original numbers (400 HP, 60 and 75
        // damage), which the class blocks must beat.
        let scene = battle_scene::test_arena();
        let base = SimTuning::default();
        let e11 = ClassSpec::new("imp_inf_rifleman", &base, scene.unit("imp_inf_rifleman"), None);
        let a280 = ClassSpec::new("all_inf_rifleman", &base, scene.unit("all_inf_rifleman"), None);
        (e11, a280)
    }

    #[test]
    fn the_arena_classes_take_their_unit_numbers() {
        let scene = battle_scene::test_arena();
        let base = SimTuning { classes: Default::default(), ..SimTuning::default() };
        let rebel = ClassSpec::new("all_inf_rifleman", &base, scene.unit("all_inf_rifleman"), None);
        // The arena's rebel rifle: 5 shots/s, 75 damage; 400 HP scaled by 0.4.
        assert_eq!(rebel.weapon.rounds_per_second, 5.0);
        assert_eq!(rebel.damage.base, 75.0);
        assert_eq!(scene.unit("all_inf_rifleman").unwrap().soldier.health, 400.0);
        assert_eq!(rebel.soldier.health, 160.0);
        let plain = ClassSpec::new("x", &base, None, None);
        assert_eq!(plain.weapon, base.weapon);
        assert_eq!(plain.soldier.health, 160.0);
    }

    #[test]
    fn the_class_blocks_beat_the_unit_stats() {
        let (e11, a280) = riflemen();
        assert_eq!((e11.soldier.health, a280.soldier.health), (160.0, 160.0));
        assert_eq!((e11.damage.base, e11.damage.head, e11.damage.limb), (60.0, 2.0, 0.84));
        assert_eq!((a280.damage.base, a280.damage.head, a280.damage.limb), (75.0, 2.5, 0.75));
        assert!(e11.damage.falloff.is_some() && a280.damage.falloff.is_none());
        assert_eq!((e11.weapon.spread.bloom_per_shot, e11.weapon.spread.bloom_max), (0.22, 1.6));
        assert_eq!((a280.weapon.spread.bloom_per_shot, a280.weapon.spread.bloom_max), (0.40, 2.0));
        assert_eq!((e11.weapon.recoil.vertical, e11.weapon.recoil.climb_shots), (0.38, 6));
        assert_eq!((a280.weapon.recoil.vertical, a280.weapon.recoil.climb_shots), (0.70, 5));
        assert_eq!(a280.weapon.recoil.horizontal_bias, -0.05);
        // The original numbers a block does not set stay: rate of fire.
        assert!((e11.weapon.rounds_per_second - 6.0).abs() < 0.05 && a280.weapon.rounds_per_second == 5.0);
        // A block with odd values: a bad health is ignored; Some(None) clears a falloff.
        let mut base = SimTuning::default();
        let block = base.classes.get_mut("imp_inf_rifleman").unwrap();
        block.health = Some(f32::NAN);
        block.damage = DamagePatch { falloff: Some(None), ..Default::default() };
        let scene = battle_scene::test_arena();
        let odd = ClassSpec::new("IMP_inf_rifleman", &base, scene.unit("imp_inf_rifleman"), None);
        assert_eq!(odd.soldier.health, 160.0, "the unit's 400 HP x 0.4");
        assert_eq!(odd.damage.falloff, None);
        assert_eq!(odd.damage.base, 60.0, "the unit's damage");
    }

    #[test]
    fn e11_kills_with_three_body_hits_and_head_plus_any_hit() {
        let (e11, a280) = riflemen();
        let r = 20.0;
        assert_eq!(hits_to_kill(&e11, &a280, &[Zone::Torso], r), 3);
        // A headshot alone does not kill (120 of 160)...
        assert!(damage(&e11.damage, Zone::Head, r) < a280.soldier.health);
        // ...the head and any other hit do, a limb included (120 + 50.4).
        for z in [Zone::Head, Zone::Torso, Zone::Limb] {
            assert_eq!(hits_to_kill(&e11, &a280, &[Zone::Head, z], r), 2, "head then {z:?}");
            assert_eq!(hits_to_kill(&e11, &a280, &[z, Zone::Head], r), 2, "{z:?} then head");
        }
        // Limbs only: 4 (50.4 each), at any range.
        for d in [r, 60.0, 200.0] {
            assert_eq!(hits_to_kill(&e11, &a280, &[Zone::Limb], d), 4, "{d} m");
        }
        // Bots hit limbs about half the time: a torso and two limbs still
        // kill in three (160.8), so the E-11 keeps the fastest body kill
        // (the A280's three hits take 0.40 s, any zones).
        for zones in [[Zone::Torso, Zone::Limb, Zone::Limb], [Zone::Limb, Zone::Limb, Zone::Torso]] {
            assert_eq!(hits_to_kill(&e11, &a280, &zones, 10.0), 3, "{zones:?}");
            assert_eq!(hits_to_kill(&e11, &a280, &zones, 40.0), 3, "{zones:?}");
            // Any falloff at all adds a hit.
            assert_eq!(hits_to_kill(&e11, &a280, &zones, 45.0), 4, "{zones:?}");
        }
        // Three body hits at 6 shots/s: 0.33 s from the first.
        let interval = 1.0 / e11.weapon.rounds_per_second;
        assert!((2.0 * interval - 0.333).abs() < 0.01);
    }

    #[test]
    fn a280_one_taps_heads_and_kills_with_three_body_hits() {
        let (e11, a280) = riflemen();
        for r in [5.0, 40.0, 80.0, 150.0] {
            assert_eq!(damage(&a280.damage, Zone::Head, r), 187.5, "no falloff at {r} m");
            assert_eq!(hits_to_kill(&a280, &e11, &[Zone::Head], r), 1);
            assert_eq!(hits_to_kill(&a280, &e11, &[Zone::Torso], r), 3);
            // Limbs only: 3 (56.25 each).
            assert_eq!(hits_to_kill(&a280, &e11, &[Zone::Limb], r), 3);
        }
        let interval = 1.0 / a280.weapon.rounds_per_second;
        assert!((2.0 * interval - 0.40).abs() < 1e-6);
    }

    #[test]
    fn the_e11_falloff_steps() {
        let (e11, a280) = riflemen();
        let f = e11.damage.falloff.unwrap();
        assert_eq!(f, Falloff { start: 40.0, end: 80.0, min_scale: 0.8 });
        let body = |d: f32| damage(&e11.damage, Zone::Torso, d);
        assert_eq!(body(40.0), 60.0);
        assert!((body(60.0) - 54.0).abs() < 1e-4);
        assert!((body(80.0) - 48.0).abs() < 1e-4 && (body(200.0) - 48.0).abs() < 1e-4);
        // Three body hits kill to about 62 m (53.3 each), four beyond.
        assert_eq!(hits_to_kill(&e11, &a280, &[Zone::Torso], 62.0), 3);
        assert_eq!(hits_to_kill(&e11, &a280, &[Zone::Torso], 63.0), 4);
        // Head plus a body hit kills to about 62 m too (at 80 m: 96 + 48 = 144).
        assert_eq!(hits_to_kill(&e11, &a280, &[Zone::Head, Zone::Torso], 60.0), 2);
        assert_eq!(hits_to_kill(&e11, &a280, &[Zone::Head, Zone::Torso], 80.0), 3);
        // Head plus a limb (170.4) stops killing at about 52 m.
        assert_eq!(hits_to_kill(&e11, &a280, &[Zone::Head, Zone::Limb], 50.0), 2);
        assert_eq!(hits_to_kill(&e11, &a280, &[Zone::Head, Zone::Limb], 55.0), 3);
    }
}
