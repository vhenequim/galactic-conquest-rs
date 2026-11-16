//! Soldier classes: the tuning a class plays with (the original unit
//! numbers over the modern defaults, then the class's own block from
//! [`SimTuning::classes`]) and, when loaded, its animated rig for
//! skeleton-fitted hitboxes.

use std::sync::Arc;

use battle_scene::UnitData;
use soldier::{HitboxRig, ThirdPersonRig};

use crate::arms::{Arms, arms_for};
use crate::ballistics::damage;
use crate::hitbox::Zone;
use crate::support::{SupportSpec, spec_for};
use crate::tuning::{
    BodyKind, BoltTuning, BotRifleTuning, CallSign, ClassRole, ClassTuning, DamageTuning, FirePoint, MoveTuning,
    PlayerTuning, SimTuning, TakenPatch, WeaponTuning,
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
    /// Damage this class takes per zone, on top of the shooter's (the B2's
    /// head x0.5).
    pub taken: TakenPatch,
    /// Half tickets a death costs (a clone 2, a B1 1).
    pub ticket_halves: u32,
    /// The share of suppression that reaches this class (droids 0.5).
    pub suppression: f32,
    /// How much a hit jolts this class (droids 0: no aim flinch, no hit
    /// reaction).
    pub flinch: f32,
    /// Bots aim at this class's head only within this range, metres
    /// (infinite: only the shooter's rifle `head_range` limits it).
    pub head_aim_range: f32,
    /// May sprint and crouch (the B2 neither).
    pub can_sprint: bool,
    pub can_crouch: bool,
    /// The kill-feed call sign (`CT-` and 4 digits); `None`: `IMP-01`.
    pub call_sign: Option<CallSign>,
    /// Where a gun with no model fires from (the B2's wrist).
    pub fire_point: Option<FirePoint>,
    /// `None`: mannequin hitboxes.
    pub rig: Option<Arc<ClassRig>>,
    /// S3: what the class does in a squad (rifleman unless its block says).
    pub role: ClassRole,
    /// S3: flesh or metal (only droids are repaired).
    pub body: BodyKind,
    /// S3: revive time and health, the repair beam, the regeneration cap
    /// (`crate::support::spec_for`; the t3-support module reads it).
    pub support: SupportSpec,
    /// S3: weapon slots and the gadget (`crate::arms::arms_for`). When it
    /// has slots, `weapon`, `bolt`, `damage` and `bots` mirror slot 0.
    pub arms: Arms,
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
            taken: TakenPatch::default(),
            ticket_halves: 2,
            suppression: 1.0,
            flinch: 1.0,
            head_aim_range: f32::INFINITY,
            can_sprint: true,
            can_crouch: true,
            call_sign: None,
            fire_point: None,
            rig,
            role: ClassRole::default(),
            body: BodyKind::default(),
            support: spec_for(&name, base),
            arms: arms_for(&name, base, unit),
            class: name,
        };
        if let Some(u) = unit {
            apply_unit(&mut c.movement, &mut c.weapon, &mut c.damage, &mut c.soldier, u);
        }
        if let Some(block) = base.classes.get(&c.class) {
            apply_class(&mut c.weapon, &mut c.damage, &mut c.soldier, block);
            block.movement.apply(&mut c.movement);
            c.bots = block.bots.clone();
            c.taken = block.taken.clone();
            c.ticket_halves = block.ticket_halves();
            c.suppression = block.suppression_scale();
            c.flinch = block.flinch_scale();
            c.head_aim_range = block.head_aim_range();
            c.can_sprint = block.movement.can_sprint();
            c.can_crouch = block.movement.can_crouch();
            c.call_sign = block.call_sign.clone().filter(|s| s.digits > 0);
            c.fire_point = block.fire_point.clone();
            c.role = block.role.unwrap_or_default();
            c.body = block.body.unwrap_or_default();
        }
        // A class with arms plays slot 0 through the fields every reader
        // already uses.
        if let Some(s0) = c.arms.slots.first() {
            c.weapon = s0.weapon.clone();
            c.bolt = s0.bolt.clone();
            c.damage = s0.damage.clone();
            c.bots = s0.bots.clone();
        }
        c
    }

    /// How much more a head hit from `shooter` does on this class than a
    /// torso hit: the shooter's head over torso multiplier times this
    /// class's head over torso `taken` (a DC-15A on a clone or a B1 2.5, on
    /// a B2 1.25; an E-5 1.35). Infinite when a torso hit does nothing.
    pub fn head_worth(&self, shooter: &DamageTuning) -> f32 {
        let head = shooter.head * self.taken.of(Zone::Head);
        let torso = shooter.torso * self.taken.of(Zone::Torso);
        if torso > 0.0 { head / torso } else { f32::INFINITY }
    }
}

/// Damage of one bolt from a shooter with `shooter` damage on a target
/// that takes `taken` per zone (the B2's head x0.5), `distance` metres
/// away: what the match deals. For a class with no `taken` the factor is
/// exactly 1, so the damage is the shooter's alone, bit for bit.
pub fn damage_taken(shooter: &DamageTuning, taken: &TakenPatch, zone: Zone, distance: f32) -> f32 {
    damage(shooter, zone, distance) * taken.of(zone)
}

/// A class's own block over its numbers: health, damage, spread and
/// recoil. Applied after [`apply_unit`], so a block wins over the original
/// data (the lethality and the factions' rifles are modern choices).
pub fn apply_class(weapon: &mut WeaponTuning, damage: &mut DamageTuning, soldier: &mut PlayerTuning, b: &ClassTuning) {
    if let Some(h) = b.health.filter(|h| h.is_finite() && *h > 0.0) {
        soldier.health = h;
    }
    if let Some(name) = b.name.as_ref().filter(|n| !n.trim().is_empty()) {
        weapon.name = name.clone();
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

/// Gate C3 (`docs/design/clone-wars.md` 3.4 and the 5% margin rule): the
/// Clone Wars classes on the Clone Wars arena (the original unit numbers:
/// 400 HP, DC-15A and E-5 at 5/s, wrist blaster 90 at 4/s), with their
/// blocks.
#[cfg(test)]
mod clone_wars_tests {
    use super::*;

    use crate::tuning::{B2_HEALTH, B2_HEALTH_FALLBACK, DROID_SUPPRESSION, Falloff};

    const CLONE: &str = "rep_inf_ep3_rifleman";
    const B1: &str = "cis_inf_marine";
    const B2: &str = "cis_inf_rifleman";

    /// A class and the damage it takes per zone.
    struct Fighter {
        spec: ClassSpec,
        taken: TakenPatch,
    }

    fn fighter(class: &str) -> Fighter {
        let scene = battle_scene::test_arena_cw();
        let base = SimTuning::default();
        Fighter {
            spec: ClassSpec::new(class, &base, scene.unit(class), None),
            taken: base.classes[class].taken.clone(),
        }
    }

    /// The B2 with the fallback health and head.
    fn b2_fallback() -> Fighter {
        let mut b2 = fighter(B2);
        b2.spec.soldier.health = B2_HEALTH_FALLBACK;
        b2.taken.head = Some(0.7);
        b2
    }

    fn hit(shooter: &Fighter, target: &Fighter, zone: Zone, d: f32) -> f32 {
        damage_taken(&shooter.spec.damage, &target.taken, zone, d)
    }

    /// Hits from `shooter` that kill `target` at `d` metres, hitting `zones`
    /// in turn (repeating the last). Kills check `health <= 0`.
    fn hits(shooter: &Fighter, target: &Fighter, zones: &[Zone], d: f32) -> usize {
        let mut health = target.spec.soldier.health;
        for i in 0..100 {
            health -= hit(shooter, target, zones[i.min(zones.len() - 1)], d);
            if health <= 0.0 {
                return i + 1;
            }
        }
        usize::MAX
    }

    /// Seconds from the first hit to the killing one, every bolt landing.
    fn seconds(shooter: &Fighter, n: usize) -> f32 {
        (n - 1) as f32 / shooter.spec.weapon.rounds_per_second
    }

    use Zone::{Head, Limb, Torso};

    #[test]
    fn the_blocks_take_the_spec_numbers() {
        let (clone, b1, b2) = (fighter(CLONE), fighter(B1), fighter(B2));
        assert_eq!(
            (clone.spec.soldier.health, b1.spec.soldier.health, b2.spec.soldier.health),
            (160.0, 120.0, B2_HEALTH)
        );
        assert_eq!(B2_HEALTH, 265.0);
        assert_eq!(clone.spec.weapon.name, "DC-15A blaster rifle");
        assert_eq!(b1.spec.weapon.name, "E-5 blaster rifle");
        assert_eq!(b2.spec.weapon.name, "B2 wrist blaster");
        // Rates and the B2's 90 damage come from the units.
        assert_eq!(clone.spec.weapon.rounds_per_second, 5.0);
        assert_eq!(b1.spec.weapon.rounds_per_second, 5.0);
        assert_eq!(b2.spec.weapon.rounds_per_second, 4.0);
        assert_eq!((clone.spec.damage.base, b1.spec.damage.base, b2.spec.damage.base), (75.0, 85.0, 90.0));
        assert_eq!(b1.spec.damage.falloff, Some(Falloff { start: 30.0, end: 60.0, min_scale: 0.75 }));
        assert_eq!(b2.spec.damage.falloff, Some(Falloff { start: 30.0, end: 60.0, min_scale: 0.8 }));
        assert_eq!(clone.spec.damage.falloff, None);
        // Speeds: the clone runs 7, the B1 6.3, the B2 walks 4.2.
        assert_eq!(
            (clone.spec.movement.run_speed, b1.spec.movement.run_speed, b2.spec.movement.run_speed),
            (7.0, 6.3, 4.2)
        );
        assert_eq!(b1.spec.movement.sprint_speed, 8.2);
        // The B2 walks: no direction and no sprint is faster than 4.2 m/s,
        // and it never starts a slide. The others keep sprint and slide.
        let m = &b2.spec.movement;
        assert!(m.sprint_speed.max(m.strafe_speed).max(m.back_speed) <= m.run_speed, "{m:?}");
        assert_eq!((m.strafe_speed, m.back_speed, m.sprint_speed), (3.15, 3.15, 4.2));
        assert!(m.slide_min_speed > 1e6);
        assert!(b1.spec.movement.slide_min_speed < 100.0 && clone.spec.movement.slide_min_speed < 100.0);
        // Aim: the E-5's loose cone, no first-shot bonus and its spray
        // (bloom 1.0 a shot to 5.0, in full with the sights up; balance
        // step 2), the B2's sightless 1.2 degrees, the shared moving
        // penalty for all (D4).
        let e5 = &b1.spec.weapon.spread;
        assert_eq!((e5.hip_base, e5.ads_base, e5.first_shot_scale), (0.9, 0.5, 1.0));
        assert_eq!((e5.bloom_per_shot, e5.bloom_max, e5.ads_bloom_scale), (1.0, 5.0, 1.0));
        assert_eq!(clone.spec.weapon.spread.ads_bloom_scale, 0.4, "the DC-15A keeps the shared value");
        assert_eq!(b1.spec.bots.pause_scale, [1.0, 1.0, 0.8, 0.6]);
        assert_eq!((b2.spec.weapon.spread.hip_base, b2.spec.weapon.spread.ads_base), (1.2, 1.2));
        for f in [&clone, &b1, &b2] {
            assert_eq!((f.spec.weapon.spread.hip_move, f.spec.weapon.spread.ads_move), (3.0, 1.2));
        }
        // The B2 takes half damage to the head, nothing else changed.
        assert_eq!((b2.taken.of(Head), b2.taken.of(Torso), b2.taken.of(Limb)), (0.5, 1.0, 1.0));
        assert_eq!(clone.taken.of(Head), 1.0);
        // Data for later milestones.
        let classes = SimTuning::default().classes;
        let (c, e, w) = (&classes[CLONE], &classes[B1], &classes[B2]);
        assert_eq!((c.ticket_cost(), e.ticket_cost(), w.ticket_cost()), (1.0, 0.5, 1.0));
        assert_eq!((c.suppression_scale(), e.suppression_scale(), w.suppression_scale()), (1.0, 0.5, 0.5));
        assert_eq!(DROID_SUPPRESSION, 0.5);
        assert!(!w.movement.can_sprint() && !w.movement.can_slide());
        assert!(c.movement.can_sprint() && e.movement.can_slide());
        let fp = w.fire_point.as_ref().unwrap();
        assert_eq!(fp.joint, "bone_r_forearm");
        // The GCW classes keep their blocks and gain nothing.
        let e11 = &classes["imp_inf_rifleman"];
        assert_eq!((e11.name.as_ref(), e11.ticket_cost(), e11.suppression_scale()), (None, 1.0, 1.0));
        assert_eq!(e11.taken, TakenPatch::default());
        assert_eq!((e11.flinch, e11.call_sign.as_ref(), e11.movement.can_crouch), (None, None, None));
        // What the match plays (CW1b): half tickets, the droids' half
        // suppression and no flinch, the B2 that neither sprints nor
        // crouches, the call signs and the B2's fire point.
        let spec = |f: &Fighter| {
            let s = &f.spec;
            (s.ticket_halves, s.suppression, s.flinch, s.can_sprint, s.can_crouch)
        };
        assert_eq!(spec(&clone), (2, 1.0, 1.0, true, true));
        assert_eq!(spec(&b1), (1, 0.5, 0.0, true, true));
        assert_eq!(spec(&b2), (2, 0.5, 0.0, false, false));
        let sign = |f: &Fighter| f.spec.call_sign.as_ref().map(|c| (c.prefix.clone(), c.digits));
        assert_eq!(sign(&clone), Some(("CT-".into(), 4)));
        assert_eq!(sign(&b1), Some(("B1-".into(), 3)));
        assert_eq!(sign(&b2), Some(("B2-".into(), 3)));
        assert_eq!(b2.spec.taken.of(Head), 0.5);
        assert_eq!(b2.spec.fire_point.as_ref().map(|f| f.joint.as_str()), Some("bone_r_forearm"));
        assert!(!w.movement.can_crouch() && !w.movement.can_slide() && e.movement.can_crouch());
        let gcw = ClassSpec::new("imp_inf_rifleman", &SimTuning::default(), None, None);
        assert_eq!((gcw.ticket_halves, gcw.suppression, gcw.flinch), (2, 1.0, 1.0));
        assert!(gcw.can_sprint && gcw.can_crouch && gcw.call_sign.is_none() && gcw.fire_point.is_none());
        assert_eq!(gcw.taken, TakenPatch::default());
        // Where a head is worth aiming at: x1.5 a torso hit or more.
        assert_eq!(clone.spec.head_worth(&clone.spec.damage), 2.5);
        assert_eq!(b1.spec.head_worth(&clone.spec.damage), 2.5);
        assert_eq!(b2.spec.head_worth(&clone.spec.damage), 1.25);
        assert_eq!(clone.spec.head_worth(&b1.spec.damage), 1.35);
        assert_eq!(clone.spec.head_worth(&b2.spec.damage), 1.0);
        // Bots aim at a B1's chest at every range; every other class keeps
        // no limit of its own (the GCW's too).
        assert_eq!(b1.spec.head_aim_range, 0.0);
        for s in [&clone.spec, &b2.spec, &gcw] {
            assert_eq!(s.head_aim_range, f32::INFINITY, "{}", s.class);
        }
    }

    #[test]
    fn dc15a_on_a_b1() {
        let (clone, b1) = (fighter(CLONE), fighter(B1));
        for d in [0.0, 40.0, 150.0] {
            assert_eq!(hits(&clone, &b1, &[Torso], d), 2, "{d} m");
            assert_eq!(hits(&clone, &b1, &[Head], d), 1, "{d} m: 187.5, a one-tap");
            // Torso and limb (131.25) kill; two limbs (112.5) do not.
            assert_eq!(hits(&clone, &b1, &[Torso, Limb], d), 2);
            assert_eq!(hits(&clone, &b1, &[Limb], d), 3);
        }
        assert!((seconds(&clone, 2) - 0.2).abs() < 1e-6);
    }

    #[test]
    fn dc15a_on_a_b2() {
        let (clone, b2) = (fighter(CLONE), fighter(B2));
        for d in [0.0, 150.0] {
            assert_eq!(hits(&clone, &b2, &[Torso], d), 4, "300 of 265");
            assert_eq!(hit(&clone, &b2, Head, d), 93.75, "the head counts half");
            assert_eq!(hits(&clone, &b2, &[Head], d), 3, "281.25");
            // Three torso hits and a limb (281.25) kill; two torso hits and
            // a head (243.75) do not.
            assert_eq!(hits(&clone, &b2, &[Torso, Torso, Torso, Limb], d), 4);
            assert_eq!(hits(&clone, &b2, &[Torso, Torso, Head, Limb], d), 4);
            assert!(2.0 * 75.0 + 93.75 < b2.spec.soldier.health);
        }
        assert!((seconds(&clone, 4) - 0.6).abs() < 1e-6);
        // The fallback (190 HP, head x0.7): three torso hits, two heads, and
        // a head and a torso hit (206.25) kill.
        let fb = b2_fallback();
        assert_eq!(hits(&clone, &fb, &[Torso], 0.0), 3);
        assert_eq!(hits(&clone, &fb, &[Head], 0.0), 2);
        assert_eq!(hits(&clone, &fb, &[Head, Torso], 0.0), 2);
        assert!((seconds(&clone, 3) - 0.4).abs() < 1e-6);
    }

    #[test]
    fn dc15a_on_a_clone() {
        let clone = fighter(CLONE);
        assert_eq!(hits(&clone, &clone, &[Torso], 0.0), 3);
        assert_eq!(hits(&clone, &clone, &[Head], 120.0), 1);
    }

    #[test]
    fn e5_on_a_clone() {
        let (b1, clone) = (fighter(B1), fighter(CLONE));
        // Within 30 m: two torso hits (170); a head alone (114.75) does
        // not kill, a head and any hit do; torso and limb (148.75) do not.
        for d in [0.0, 30.0] {
            assert_eq!(hits(&b1, &clone, &[Torso], d), 2);
            assert_eq!(hits(&b1, &clone, &[Head], d), 2);
            assert!(hit(&b1, &clone, Head, d) < clone.spec.soldier.health);
            for z in [Head, Torso, Limb] {
                assert_eq!(hits(&b1, &clone, &[Head, z], d), 2, "head then {z:?}");
            }
            assert_eq!(hits(&b1, &clone, &[Torso, Limb], d), 3);
        }
        assert!((seconds(&b1, 2) - 0.2).abs() < 1e-6);
        // Two torso hits kill to about 37 m, three beyond.
        assert_eq!(hits(&b1, &clone, &[Torso], 37.0), 2);
        assert_eq!(hits(&b1, &clone, &[Torso], 37.5), 3);
        // Beyond 60 m (x0.75): three torso hits (191.25), two heads
        // (172.1); a head and a torso hit (149.8) do not kill.
        for d in [60.0, 150.0] {
            assert_eq!(hits(&b1, &clone, &[Torso], d), 3);
            assert_eq!(hits(&b1, &clone, &[Head], d), 2);
            assert_eq!(hits(&b1, &clone, &[Head, Torso], d), 3);
        }
        assert!((seconds(&b1, 3) - 0.4).abs() < 1e-6);
    }

    #[test]
    fn wrist_blaster_on_a_clone() {
        let (b2, clone) = (fighter(B2), fighter(CLONE));
        for d in [0.0, 30.0] {
            assert_eq!(hits(&b2, &clone, &[Torso], d), 2, "180");
            assert_eq!(hits(&b2, &clone, &[Head], d), 2, "no head reward");
            assert_eq!(hits(&b2, &clone, &[Torso, Limb], d), 3, "148.5");
        }
        assert!((seconds(&b2, 2) - 0.25).abs() < 1e-6);
        // Two torso hits kill to about 47 m, three beyond.
        assert_eq!(hits(&b2, &clone, &[Torso], 46.5), 2);
        assert_eq!(hits(&b2, &clone, &[Torso], 47.0), 3);
        for d in [60.0, 150.0] {
            assert_eq!(hits(&b2, &clone, &[Torso], d), 3, "216");
            assert_eq!(hits(&b2, &clone, &[Head], d), 3);
        }
        assert!((seconds(&b2, 3) - 0.5).abs() < 1e-6);
    }

    /// The 5% margin rule (gate C3): no damage sum sits within 5% of the
    /// target's health, for torso hits only, head hits only, and torso
    /// hits with one head or one limb hit, at 0 m and beyond the falloff
    /// end, for every shooter and target pair that meets in battle.
    #[test]
    fn no_damage_sum_sits_within_five_percent_of_a_health() {
        let (clone, b1, b2) = (fighter(CLONE), fighter(B1), fighter(B2));
        let fallback = b2_fallback();
        let pairs: [(&str, &Fighter, &Fighter); 6] = [
            ("DC-15A on a clone", &clone, &clone),
            ("DC-15A on a B1", &clone, &b1),
            ("DC-15A on a B2", &clone, &b2),
            ("DC-15A on a B2 (fallback)", &clone, &fallback),
            ("E-5 on a clone", &b1, &clone),
            ("wrist blaster on a clone", &b2, &clone),
        ];
        let mut checked = 0;
        for (name, shooter, target) in pairs {
            let health = target.spec.soldier.health;
            let far = shooter.spec.damage.falloff.map_or(100.0, |f| f.end + 10.0);
            for d in [0.0, far] {
                let (t, h, l) =
                    (hit(shooter, target, Torso, d), hit(shooter, target, Head, d), hit(shooter, target, Limb, d));
                let mut sums = Vec::new();
                for k in 0..=12 {
                    let k = k as f32;
                    sums.extend([k * t, k * h, k * t + h, k * t + l]);
                }
                for s in sums.into_iter().filter(|&s| s > 0.0 && s < 3.0 * health) {
                    checked += 1;
                    assert!(
                        (s - health).abs() >= 0.05 * health,
                        "{name} at {d} m: a sum of {s} sits within 5% of {health}"
                    );
                }
            }
        }
        assert!(checked > 100, "{checked}");
    }

    /// Mixes outside the 5% rule (two or more head or limb hits) that sit
    /// within about 4% of a kill (CW1a review): allowed, and pinned so a
    /// tuning change that flips one shows.
    #[test]
    fn near_misses_outside_the_rule_stay_misses() {
        let (clone, b1, b2) = (fighter(CLONE), fighter(B1), fighter(B2));
        let fallback = b2_fallback();
        let sum =
            |s: &Fighter, t: &Fighter, zones: &[Zone], d: f32| zones.iter().map(|&z| hit(s, t, z, d)).sum::<f32>();
        // DC-15A on a B2 (265): 262.5, one point short, three ways.
        for zones in [&[Torso, Head, Head][..], &[Torso, Torso, Limb, Limb], &[Head, Limb, Limb, Limb]] {
            assert_eq!(sum(&clone, &b2, zones, 0.0), 262.5, "{zones:?}");
            assert_eq!(hits(&clone, &b2, zones, 0.0), zones.len() + 1, "{zones:?} does not kill");
        }
        // The fallback B2 (190): a head and a limb, or a torso and two
        // limbs, make 187.5.
        assert_eq!(sum(&clone, &fallback, &[Head, Limb], 0.0), 187.5);
        assert_eq!(sum(&clone, &fallback, &[Torso, Limb, Limb], 0.0), 187.5);
        assert_eq!(hits(&clone, &fallback, &[Head, Limb], 0.0), 3);
        // The E-5 beyond 60 m on a clone (160): a torso and two limbs make
        // 159.375 and do not kill.
        assert_eq!(sum(&b1, &clone, &[Torso, Limb, Limb], 100.0), 159.375);
        assert_eq!(hits(&b1, &clone, &[Torso, Limb, Limb], 100.0), 4);
        // The wrist blaster beyond 60 m: a torso and two limbs (165.6) kill.
        assert!(sum(&b2, &clone, &[Torso, Limb, Limb], 100.0) > 160.0);
        assert_eq!(hits(&b2, &clone, &[Torso, Limb, Limb], 100.0), 3);
    }
}
