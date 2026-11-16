//! T3 and support (`docs/design/s3-classes.md` sections 1.1 to 1.3): the
//! downed state, revives, the repair beam, the regeneration cap. Owned by
//! the **t3-support** module after the skeleton; the skeleton only defines
//! the types and numbers other modules read. Nothing here acts until that
//! module builds the phases in `sim/life.rs`, `sim/damage.rs`,
//! `sim/interact.rs` and `sim/spawn.rs`.
//!
//! Fields other modules read (the app draws interactions, the AI reads
//! the numbers) are fixed; the module may add fields and change bodies.

use glam::Vec3;

use crate::events::InteractKind;
use crate::ids::{SoldierId, Tick};
use crate::tuning::SimTuning;

/// The T3 numbers (`s3-classes.md` 1.1). Ours unless the design says ODF.
#[derive(Clone, Debug, PartialEq)]
pub struct T3Tuning {
    /// The downed body's health.
    pub downed_health: f32,
    /// Bleed-out seconds on the first and second down of a life.
    pub bleed: [f32; 2],
    /// Downs in one life; the next zero-health kills (2: the third kills).
    pub max_downs: u8,
    /// Explosive damage this far past the health left kills outright.
    pub overkill: f32,
    /// A reviver holds within this of the body's chest (horizontal), metres.
    pub revive_range: f32,
    /// ... and within this vertically.
    pub revive_height: f32,
    /// A revive is cancelled when the reviver's feet move this far from
    /// where it started, metres.
    pub revive_drift: f32,
    /// A reviver moves at most this fast, m/s (crouched).
    pub revive_speed: f32,
    /// A hit on a reviver pauses the revive for this long, keeping the
    /// progress, seconds.
    pub hit_pause: f32,
    /// A revived soldier may not fire for this long (crouched), seconds.
    pub up_time: f32,
    /// A downed soldier may call for a medic once per this, seconds.
    pub medic_call_gap: f32,
    /// The human holds Space this long to give up (the app's), seconds.
    pub give_up_hold: f32,
}

impl Default for T3Tuning {
    fn default() -> Self {
        T3Tuning {
            downed_health: 100.0,
            bleed: [25.0, 12.0],
            max_downs: 2,
            overkill: 100.0,
            revive_range: 1.5,
            revive_height: 1.2,
            revive_drift: 0.75,
            revive_speed: 1.0,
            hit_pause: 0.5,
            up_time: 0.4,
            medic_call_gap: 8.0,
            give_up_hold: 1.0,
        }
    }
}

/// How a class revives and repairs, and how far it regenerates.
#[derive(Clone, Debug, PartialEq)]
pub struct SupportSpec {
    pub revive: ReviveSpec,
    pub repair: Option<RepairSpec>,
    /// A share of max health regeneration stops at (clones 0.5; 1 before
    /// S3 and in the GCW).
    pub regen_cap: f32,
    /// Regeneration per second (droids 0; the class's `regen_rate` otherwise).
    pub regen_rate: f32,
}

/// A revive by this class.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReviveSpec {
    /// Seconds to revive (anyone 5, the medic 2).
    pub seconds: f32,
    /// Health after it, a share of max (anyone 0.25, the medic 1).
    pub to_health: f32,
    /// The medic's revive (the HUD and the lab count them apart).
    pub medic: bool,
}

/// The repair beam (the B1 engineer's fusion cutter).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RepairSpec {
    /// Eye to the target's chest, metres (ODF `LockOnRange 4`).
    pub range: f32,
    /// HP per second (ours).
    pub rate: f32,
    /// After a hit ends the beam, no restart for this long, seconds.
    pub restart_block: f32,
}

/// The medic class (2 s full revive, one per fireteam).
pub const MEDIC_CLASS: &str = "rep_inf_ep3_engineer";
/// The repair class (the beam).
pub const REPAIR_CLASS: &str = "cis_inf_engineer";

/// The support spec of class `class` (lowercase name), from its own block's
/// regeneration in `base` and the table of `s3-classes.md` 1.3.
pub fn spec_for(class: &str, base: &SimTuning) -> SupportSpec {
    let block = base.classes.get(class);
    let regen_rate = block.and_then(|b| b.regen_rate).unwrap_or(base.soldier.regen_rate);
    let regen_cap = block.and_then(|b| b.regen_cap).filter(|c| c.is_finite()).map_or(1.0, |c| c.clamp(0.0, 1.0));
    let medic = class == MEDIC_CLASS;
    SupportSpec {
        revive: if medic {
            ReviveSpec { seconds: 2.0, to_health: 1.0, medic: true }
        } else {
            ReviveSpec { seconds: 5.0, to_health: 0.25, medic: false }
        },
        repair: (class == REPAIR_CLASS).then_some(RepairSpec { range: 4.0, rate: 75.0, restart_block: 0.5 }),
        regen_cap,
        regen_rate,
    }
}

/// A revive or repair in progress (one per actor; one reviver per body).
#[derive(Clone, Debug, PartialEq)]
pub struct Interaction {
    pub actor: SoldierId,
    pub target: SoldierId,
    pub kind: InteractKind,
    pub started: Tick,
    /// 0..1 for a revive (the HUD's ring); health repaired so far for a repair.
    pub progress: f32,
    /// Paused (a hit on the reviver) until this tick.
    pub paused_until: Tick,
    /// The actor's feet when it started (the drift rule).
    pub origin: Vec3,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_support_table_has_the_designed_numbers() {
        let t = SimTuning::default();
        let medic = spec_for(MEDIC_CLASS, &t);
        assert_eq!((medic.revive.seconds, medic.revive.to_health, medic.revive.medic), (2.0, 1.0, true));
        let anyone = spec_for("rep_inf_ep3_rifleman", &t);
        assert_eq!((anyone.revive.seconds, anyone.revive.to_health), (5.0, 0.25));
        assert_eq!(anyone.regen_cap, 0.5);
        let eng = spec_for(REPAIR_CLASS, &t);
        assert_eq!(eng.repair, Some(RepairSpec { range: 4.0, rate: 75.0, restart_block: 0.5 }));
        assert_eq!((eng.regen_rate, eng.regen_cap), (0.0, 1.0));
        let gcw = spec_for("imp_inf_rifleman", &t);
        assert_eq!((gcw.regen_cap, gcw.regen_rate), (1.0, 40.0));
        let d = T3Tuning::default();
        assert_eq!((d.downed_health, d.bleed, d.max_downs), (100.0, [25.0, 12.0], 2));
    }
}
