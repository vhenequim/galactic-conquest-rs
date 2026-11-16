//! S3 arms (`docs/design/s3-classes.md` sections 1.4 to 1.6 and 2): weapon
//! slots and switching, the sidearm's heat, shotgun pellets, rockets,
//! thermal detonators, the dispenser's packs, the sniper scope. Owned by
//! the **arms** module after the skeleton; the skeleton only defines the
//! types every other module reads, with defaults that change nothing: a
//! class with no [`Arms`] slots fires its own `ClassSpec::weapon`, as
//! before S3.
//!
//! Fields other modules read (the app draws them, the AI and the lab count
//! them) are fixed; the arms module may add fields and change bodies.

use battle_scene::UnitData;
use glam::Vec3;

use crate::classes::ClassSpec;
use crate::ids::{SoldierId, TeamId};
use crate::soldier::Soldier;
use crate::tuning::{BoltTuning, BotRifleTuning, DamageTuning, SimTuning, WeaponTuning};
use crate::weapon::WeaponState;

/// One soldier's weapons beyond the active one: the slot in hand, the
/// other slots' states, the switch in progress, the gadget and the
/// sidearm's heat. `Kit::default()` is a single-slot soldier with no
/// gadget (every soldier before S3, and every GCW soldier).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kit {
    /// The slot in hand (0 primary, 1 sidearm).
    pub slot: u8,
    /// The states of the slots not in hand, by slot index (the one in hand
    /// lives in `Soldier::gun`); empty for a single-slot class.
    pub holstered: Vec<WeaponState>,
    /// Seconds left of a slot switch (no fire while it runs).
    pub switch_left: f32,
    pub gadget: GadgetState,
    /// The sidearm's heat, 0..1 (it overheats at 1).
    pub heat: f32,
    /// Overheated: no fire until the heat is back under the resume mark.
    pub overheated: bool,
}

/// The offhand gadget's state: grenades or packs left, a cook in progress.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GadgetState {
    /// Grenades or packs carried.
    pub count: u8,
    /// Seconds since the pin was pulled (a grenade cooking in hand).
    pub cook: Option<f32>,
    /// Seconds before the next throw or drop.
    pub cooldown: f32,
    /// Seconds toward the next pack coming back (the dispenser's refill).
    pub refill: f32,
}

/// A class's arms: its weapon slots and its gadget. Empty slots mean "the
/// class's own `ClassSpec::weapon`, `bolt`, `damage` and `bots` in slot 0",
/// which is what every class plays before the arms module fills the table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arms {
    pub slots: Vec<ArmSpec>,
    pub gadget: Option<GadgetSpec>,
}

impl Arms {
    /// The spec of slot `i`, if the class has one.
    pub fn slot(&self, i: u8) -> Option<&ArmSpec> {
        self.slots.get(usize::from(i))
    }

    /// Weapon slots the class carries (at least 1).
    pub fn slot_count(&self) -> usize {
        self.slots.len().max(1)
    }
}

/// One weapon slot.
#[derive(Clone, Debug, PartialEq)]
pub struct ArmSpec {
    /// The weapon's display name ("DC-17 hand blaster").
    pub name: String,
    /// The original weapon class (`rep_weap_inf_pistol`).
    pub odf: String,
    pub weapon: WeaponTuning,
    pub bolt: BoltTuning,
    pub damage: DamageTuning,
    pub bots: BotRifleTuning,
    pub ordnance: Ordnance,
    /// The sidearm's heat instead of a clip.
    pub heat: Option<Heat>,
    pub scope: Option<Scope>,
    /// Seconds to bring this slot up.
    pub switch_time: f32,
}

/// What a slot fires.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Ordnance {
    /// One bolt per shot (rifles, pistols, the sniper rifle).
    #[default]
    Bolt,
    /// `count` pellets per shot inside a cone of these half-angles
    /// (degrees, yaw and pitch).
    Pellets {
        count: u8,
        cone: [f32; 2],
    },
    Rocket(RocketSpec),
}

/// A rocket: flies straight, hits for `direct`, then blasts.
#[derive(Clone, Debug, PartialEq)]
pub struct RocketSpec {
    /// m/s.
    pub speed: f32,
    /// Damage to the soldier hit (before `taken.explosive`).
    pub direct: f32,
    pub splash: Splash,
    /// Within this many metres of the muzzle a rocket does its direct hit
    /// only, no blast.
    pub arm_distance: f32,
    /// Seconds from the trigger to the rocket leaving.
    pub fire_delay: f32,
}

/// A blast: `damage` within `inner` metres, falling linearly to 0 at
/// `outer`; the shooter takes `self_scale` of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Splash {
    pub damage: f32,
    pub inner: f32,
    pub outer: f32,
    pub self_scale: f32,
}

/// Heat instead of a clip (the original pistols).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heat {
    /// Heat per shot (it overheats at 1).
    pub per_shot: f32,
    /// Heat lost per second.
    pub recover: f32,
    /// After an overheat, usable again once the heat is under this.
    pub resume: f32,
}

/// A sniper scope.
#[derive(Clone, Debug, PartialEq)]
pub struct Scope {
    /// The zoom steps (4 and 8).
    pub zoom: [f32; 2],
    /// A scoped sniper glints to viewers within this many degrees of its
    /// view direction...
    pub glint_cone: f32,
    /// ...and at least this many metres away.
    pub glint_min: f32,
    /// The overlay texture in the install (`weapon_scope3`).
    pub texture: String,
}

/// The offhand gadget.
#[derive(Clone, Debug, PartialEq)]
pub enum GadgetSpec {
    Grenade(GrenadeSpec),
    Dispenser(DispenserSpec),
}

/// A thermal detonator.
#[derive(Clone, Debug, PartialEq)]
pub struct GrenadeSpec {
    pub name: String,
    /// Carried at spawn.
    pub count: u8,
    /// Seconds from the pin pull to the blast.
    pub fuse: f32,
    /// Throw speeds, m/s: overhand and underhand.
    pub speed: f32,
    pub underhand: f32,
    /// Degrees added to the view pitch: overhand, underhand.
    pub pitch_up: [f32; 2],
    /// Gravity, m/s^2.
    pub gravity: f32,
    pub restitution: f32,
    /// Rolling friction per second.
    pub friction: f32,
    /// Seconds from the key's release to the grenade leaving the hand.
    pub release: f32,
    /// Seconds between throws.
    pub cooldown: f32,
    pub splash: Splash,
}

/// The dispenser's packs (bacta and ammo; the CIS's ammo only).
#[derive(Clone, Debug, PartialEq)]
pub struct DispenserSpec {
    pub name: String,
    /// Carried at spawn (and the most carried).
    pub count: u8,
    /// Seconds between drops.
    pub cooldown: f32,
    /// Seconds for one pack to come back.
    pub refill: f32,
    /// Health a pickup gives (0: ammo only).
    pub health: f32,
    /// Clips of the primary a pickup gives.
    pub clips: u8,
    /// Grenades a pickup gives.
    pub grenades: u8,
    /// Seconds a pack lies on the ground.
    pub life: f32,
    /// A friend this close picks it up, metres.
    pub reach: f32,
    /// At most this many of one owner's packs on the ground.
    pub max_out: u8,
}

/// A grenade in flight or rolling (true positions: perception sees them
/// only through `Sensors`).
#[derive(Clone, Debug, PartialEq)]
pub struct GrenadeFlight {
    pub id: u32,
    pub owner: SoldierId,
    pub team: TeamId,
    pub pos: Vec3,
    pub vel: Vec3,
    /// Seconds of fuse left.
    pub fuse_left: f32,
    /// At rest on the floor.
    pub resting: bool,
}

/// A pack on the ground.
#[derive(Clone, Debug, PartialEq)]
pub struct Pickup {
    pub id: u32,
    pub owner: SoldierId,
    pub team: TeamId,
    pub pos: Vec3,
    /// Seconds before it disappears.
    pub life_left: f32,
    pub health: f32,
    pub clips: u8,
    pub grenades: u8,
}

/// The arms of class `class` (lowercase name). Skeleton: none, so every
/// class fires its own weapon as before. The arms module fills the table
/// of `s3-classes.md` 1.4 here (one source, one owner).
pub fn arms_for(_class: &str, _base: &SimTuning, _unit: Option<&UnitData>) -> Arms {
    Arms::default()
}

/// The kit a soldier of `class` spawns with. Skeleton: a single slot, no
/// gadget.
pub fn kit_for(_class: &ClassSpec) -> Kit {
    Kit::default()
}

/// True while `s` looks through a scope (the glint, `SoldierSnap::scoped`).
/// Skeleton: never.
pub fn scoped(_s: &Soldier, _class: &ClassSpec) -> bool {
    false
}

/// What the spawn screen lists for a class: its weapons by slot and its
/// gadget with the count carried (`s3-classes.md` 1.4). Display data only;
/// the arms module keeps it equal to [`arms_for`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Loadout {
    pub slots: &'static [&'static str],
    pub gadget: Option<(&'static str, u8)>,
    /// One line for the class card.
    pub role: &'static str,
}

/// The loadout shown for `class`, if it is an S3 class.
pub fn loadout(class: &str) -> Option<Loadout> {
    let l = |slots, gadget, role| Some(Loadout { slots, gadget, role });
    match class.to_ascii_lowercase().as_str() {
        "rep_inf_ep3_rifleman" => l(
            &["DC-15A blaster rifle", "DC-17 hand blaster"],
            Some(("Thermal detonator", 2)),
            "The backbone. Revives in 5 s.",
        ),
        "rep_inf_ep3_engineer" => {
            l(&["Blaster shotgun"], Some(("Bacta and ammo pack", 3)), "Revives in 2 s to full. Drops bacta and ammo.")
        }
        "rep_inf_ep3_sniper" => {
            l(&["Sniper rifle", "DC-17 hand blaster"], Some(("Thermal detonator", 1)), "Overwatch. Scope 4x and 8x.")
        }
        "rep_inf_ep3_rocketeer" => l(
            &["Rocket launcher", "DC-17 hand blaster"],
            Some(("Thermal detonator", 1)),
            "Kills a B2 with one rocket. Useless up close.",
        ),
        "cis_inf_marine" => l(&["E-5 blaster rifle"], Some(("Thermal detonator", 1)), "The droid line."),
        "cis_inf_rifleman" => l(&["B2 wrist blaster"], None, "Moving cover."),
        "cis_inf_engineer" => {
            l(&["Blaster shotgun", "Fusion cutter (repair beam)"], Some(("Ammo pack", 3)), "Repairs droids at 75 HP/s.")
        }
        "cis_inf_sniper" => l(&["Sniper rifle", "Blaster pistol"], Some(("Thermal detonator", 1)), "Overwatch."),
        "cis_inf_rocketeer" => l(&["Rocket launcher", "Blaster pistol"], Some(("Thermal detonator", 1)), "Anti-group."),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skeleton_arms_change_nothing() {
        let a = arms_for("rep_inf_ep3_rifleman", &SimTuning::default(), None);
        assert!(a.slots.is_empty() && a.gadget.is_none());
        assert_eq!(a.slot_count(), 1);
        assert_eq!(Kit::default().slot, 0);
        assert!(loadout("rep_inf_ep3_engineer").is_some_and(|l| l.slots == ["Blaster shotgun"]));
        assert!(loadout("imp_inf_rifleman").is_none());
    }
}
