//! Difficulty profiles: every number that makes an easy bot easy and an
//! elite bot elite, in one struct. Defaults live here (the tables of
//! `docs/design/s2-bots.md`, "Difficulty"); `assets/difficulty.ron` may
//! override any of them per level.
//!
//! No profile changes what a bot can perceive (vision range, line of
//! sight, hearing radii), its weapon, health or bolt speed: only how fast
//! and how well it processes, aims and decides.

use std::path::Path;

use battle_sim::Difficulty;
use serde::{Deserialize, Serialize};

/// One difficulty level's numbers. Angles in degrees, times in seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BotProfile {
    // Perception (processing only).
    /// Base time to notice a still, standing target at 0 m in central vision.
    pub notice_time: f32,
    /// Percepts are this old (read from the match history).
    pub perception_lag: f32,
    /// Mean reaction time from noticing to acting (log-normal, sd 0.25 x mean).
    pub reaction_mean: f32,
    /// Delay before a sighting reaches squad mates.
    pub callout_delay: f32,
    /// Seconds a seen contact is remembered.
    pub memory_seen: f32,
    /// Seconds a heard contact is remembered.
    pub memory_heard: f32,

    // Aim: an Ornstein-Uhlenbeck error over a spring "hand".
    /// Fraction of the target's motion over lag plus bolt flight that is led.
    pub lead: f32,
    /// Error floor while tracking a settled target.
    pub sigma_floor: f32,
    /// Extra error on acquiring a target, decaying with `converge_time`.
    pub sigma_acquire: f32,
    pub converge_time: f32,
    /// Error per deg/s of the target's angular speed.
    pub k_target_motion: f32,
    /// Error at the bot's own run speed.
    pub k_self_motion: f32,
    /// Error per 100 deg/s of the bot's own view turning.
    pub k_turn: f32,
    /// Error per unit of suppression (near misses).
    pub k_suppression: f32,
    /// Error kick when hit.
    pub flinch: f32,
    /// Spring natural frequency (rad/s) and damping of the view control.
    pub omega_n: f32,
    pub zeta: f32,
    /// Fastest view turn, deg/s.
    pub max_turn_rate: f32,
    /// Fraction of each recoil kick pulled back, and the delay before it.
    pub recoil_comp: f32,
    pub recoil_delay: f32,

    // Trigger.
    /// Fires when the view is within `gate` torso radii (plus 0.3 deg) of where the bot wants it.
    pub fire_gate: f32,
    /// 0..1: how long bursts pause for bloom to recover.
    pub burst_discipline: f32,
    /// Aims down sights beyond this distance, metres...
    pub ads_min_range: f32,
    /// ...with this probability per engagement.
    pub ads_chance: f32,
    /// Chance per engagement (within the rifle's `head_range`, slow target)
    /// of aiming at the head; the rifle's `head_chance_bonus` adds to it.
    pub head_chance: f32,
    /// Does not open fire beyond this, metres.
    pub max_engage_range: f32,

    // Decisions.
    /// Seconds between goal evaluations (events also trigger them).
    pub think_period: f32,
    /// Softmax temperature over the best positions (higher picks worse spots).
    pub position_temperature: f32,
    /// Cover search radius (path distance), metres, and candidates scored.
    pub cover_radius: f32,
    pub cover_candidates: u32,
    /// Chance of taking cover when under fire and cover is near.
    pub cover_chance: f32,
    /// Tactical path cost weight for cells a known threat can see.
    pub exposure_weight: f32,
    /// Chance of flanking when the squad allows it.
    pub flank_chance: f32,
    /// Health fraction below which a bot under fire retreats.
    pub retreat_health: f32,
    /// Chance of crouching in a static fight beyond 20 m out of cover.
    pub crouch_chance: f32,
    /// Chance per fight of stopping before each burst, at any range
    /// (strafing between bursts): the moving penalty starts at a quarter
    /// of run speed, so a bot that does not stop mostly misses.
    pub counter_strafe: f32,
    /// Stops by tapping the opposite key (about 0.05 s from a strafe)
    /// instead of letting go (about 0.15 s).
    pub counter_tap: bool,
    /// Longest wait for the stop before firing anyway, seconds.
    pub stop_wait: f32,
    /// May jump when hurt at close range.
    pub combat_jump: bool,

    // Reactions (docs/design/reactive-bots.md). Ranges are uniform [lo, hi].
    /// Delay between being shot at and acting on it.
    pub startle: [f32; 2],
    /// Chance of moving when shot at; the rest fight from where they stand.
    pub react_chance: f32,
    /// Path radius of the reaction's cover search for an unknown and a
    /// known shooter, metres.
    pub react_radius: [f32; 2],
    /// Delay before a friend's hit or death that a bot saw or heard alerts it.
    pub alert_reaction: [f32; 2],
    /// Multiplier on the suppression near misses add.
    pub suppress_gain: f32,
    /// The first peek after reaching cover in danger (or on a squad's contact drill).
    pub first_peek: [f32; 2],
    /// Chance that an alerted bot without a line to the threat steps out to
    /// get eyes on it; the rest take cover.
    pub eyes_on_chance: f32,
    /// Seconds an enemy seen where the last hit came from is the preferred target.
    pub revenge: f32,
    /// Target choice bonus of that enemy.
    pub revenge_bonus: f32,
    /// Multiplier on the chance to investigate a contact.
    pub investigate: f32,
    /// Threat added by a hit, a near miss, a friend hit and a friend killed
    /// (seen or within 15 m) and a team mate's callout within 40 m.
    pub threat_hit: f32,
    pub threat_near_miss: f32,
    pub threat_ally_hit: f32,
    pub threat_ally_killed: f32,
    pub threat_callout: f32,
    /// Threat added per enemy burst heard is `threat_heard / (d + 5 m)`,
    /// and hearing alone never raises threat above `threat_heard_cap`.
    pub threat_heard: f32,
    pub threat_heard_cap: f32,
    /// Share of threat kept after one second.
    pub threat_keep: f32,
    /// Threat level thresholds: alert enter and leave, danger enter and leave.
    pub alert_at: [f32; 2],
    pub danger_at: [f32; 2],
    /// Suppression landing on a bot in cover (near misses, and bolts
    /// striking beside it) that pins it, and how long.
    pub pinned_at: f32,
    pub pinned_time: [f32; 2],
    /// Least time in cover once there, by the level when it arrived (alert,
    /// danger, pinned), before the calm rule may send it back out.
    pub hold_alert: [f32; 2],
    pub hold_danger: [f32; 2],
    pub hold_pinned: [f32; 2],

    // S3 (`docs/design/s3-classes.md` 3.10), one owner each.
    /// Revive and repair (t3-support, `brain/support.rs`).
    pub support: crate::brain::support::SupportProfile,
    /// Grenades, evading, snipers (arms, `brain/arms.rs`).
    pub arms: crate::brain::arms::ArmsProfile,
}

impl BotProfile {
    /// The built-in numbers of a level.
    pub fn for_difficulty(d: Difficulty) -> BotProfile {
        // easy, normal, hard, elite
        let pick = |v: [f32; 4]| v[d as usize];
        let pair = |v: [[f32; 2]; 4]| v[d as usize];
        BotProfile {
            notice_time: pick([0.50, 0.35, 0.25, 0.20]),
            perception_lag: pick([0.15, 0.11, 0.08, 0.06]),
            reaction_mean: pick([0.60, 0.40, 0.28, 0.20]),
            callout_delay: pick([1.0, 0.6, 0.45, 0.35]),
            memory_seen: pick([8.0, 15.0, 15.0, 20.0]),
            memory_heard: 6.0,
            lead: pick([0.3, 0.6, 0.8, 0.95]),
            sigma_floor: pick([1.2, 0.7, 0.45, 0.3]),
            sigma_acquire: pick([6.0, 4.0, 3.0, 2.0]),
            converge_time: pick([1.0, 0.6, 0.4, 0.3]),
            k_target_motion: pick([0.10, 0.07, 0.05, 0.035]),
            k_self_motion: pick([2.5, 1.8, 1.2, 0.8]),
            k_turn: pick([0.8, 0.6, 0.4, 0.3]),
            k_suppression: pick([2.0, 1.5, 1.0, 0.6]),
            flinch: pick([3.0, 2.5, 2.0, 1.5]),
            omega_n: pick([8.0, 12.0, 16.0, 20.0]),
            zeta: pick([0.9, 0.85, 0.85, 0.8]),
            max_turn_rate: pick([180.0, 300.0, 450.0, 600.0]),
            recoil_comp: pick([0.4, 0.6, 0.75, 0.85]),
            recoil_delay: pick([0.18, 0.14, 0.11, 0.09]),
            fire_gate: pick([3.0, 2.0, 1.5, 1.2]),
            burst_discipline: pick([0.2, 0.5, 0.8, 1.0]),
            ads_min_range: pick([25.0, 15.0, 12.0, 10.0]),
            ads_chance: pick([0.4, 1.0, 1.0, 1.0]),
            head_chance: pick([0.0, 0.05, 0.15, 0.30]),
            max_engage_range: pick([45.0, 55.0, 65.0, 75.0]),
            think_period: pick([0.6, 0.4, 0.3, 0.25]),
            position_temperature: pick([0.35, 0.2, 0.1, 0.05]),
            cover_radius: pick([8.0, 12.0, 15.0, 18.0]),
            cover_candidates: [24, 40, 56, 64][d as usize],
            cover_chance: pick([0.4, 0.7, 0.9, 1.0]),
            exposure_weight: pick([0.0, 1.5, 3.0, 3.0]),
            flank_chance: pick([0.0, 0.5, 1.0, 1.0]),
            retreat_health: pick([0.2, 0.35, 0.4, 0.45]),
            crouch_chance: pick([0.1, 0.3, 0.6, 0.6]),
            counter_strafe: pick([0.55, 0.8, 0.95, 1.0]),
            counter_tap: d >= Difficulty::Hard,
            stop_wait: pick([0.08, 0.2, 0.3, 0.4]),
            combat_jump: d == Difficulty::Elite,
            startle: pair([[0.25, 0.45], [0.12, 0.25], [0.08, 0.18], [0.06, 0.14]]),
            react_chance: pick([0.55, 0.85, 0.95, 1.0]),
            react_radius: pair([[8.0, 12.0], [10.0, 16.0], [10.0, 16.0], [12.0, 18.0]]),
            alert_reaction: pair([[0.4, 0.8], [0.2, 0.45], [0.15, 0.35], [0.12, 0.3]]),
            suppress_gain: pick([1.3, 1.0, 0.85, 0.7]),
            first_peek: pair([[1.0, 2.0], [0.4, 1.0], [0.3, 0.8], [0.25, 0.6]]),
            eyes_on_chance: 0.65,
            revenge: pick([4.0, 7.5, 7.5, 7.5]),
            revenge_bonus: 0.5,
            investigate: pick([0.5, 1.0, 1.0, 1.0]),
            threat_hit: 0.5,
            threat_near_miss: 0.25,
            threat_ally_hit: 0.3,
            threat_ally_killed: 0.4,
            threat_callout: 0.15,
            threat_heard: 1.0,
            threat_heard_cap: 0.22,
            threat_keep: 0.6,
            alert_at: [0.15, 0.08],
            danger_at: [0.40, 0.25],
            pinned_at: 0.75,
            pinned_time: [3.0, 6.0],
            hold_alert: [1.0, 2.5],
            hold_danger: [1.5, 3.5],
            hold_pinned: [3.0, 6.0],
            support: crate::brain::support::SupportProfile::for_difficulty(d),
            arms: crate::brain::arms::ArmsProfile::for_difficulty(d),
        }
    }
}

impl Default for BotProfile {
    fn default() -> Self {
        BotProfile::for_difficulty(Difficulty::Normal)
    }
}

/// The four levels' profiles.
#[derive(Debug, Clone, PartialEq)]
pub struct Profiles(pub [BotProfile; 4]);

impl Default for Profiles {
    fn default() -> Self {
        Profiles(Difficulty::ALL.map(BotProfile::for_difficulty))
    }
}

/// Why a profile file could not be used.
#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("cannot read {path}: {source}")]
    Io { path: String, source: std::io::Error },
    #[error("{path}: {message}")]
    Parse { path: String, message: String },
}

impl Profiles {
    pub fn get(&self, d: Difficulty) -> &BotProfile {
        &self.0[d as usize]
    }

    /// The built-in profiles with a RON file's overrides, for example
    /// `(hard: (reaction_mean: 0.3), elite: (lead: 1.0))`.
    pub fn from_ron(text: &str, path: &Path) -> Result<Profiles, ProfileError> {
        let err = |message: String| ProfileError::Parse { path: path.display().to_string(), message };
        let file: ron::Value = ron::from_str(text).map_err(|e| err(e.to_string()))?;
        let mut out = Profiles::default();
        let levels = match file {
            ron::Value::Unit => return Ok(out),
            ron::Value::Map(m) => m,
            _ => return Err(err("expected (easy: (...), normal: (...), ...)".into())),
        };
        for (key, over) in levels {
            let name = match &key {
                ron::Value::String(s) => s.clone(),
                other => format!("{other:?}"),
            };
            let d: Difficulty = name.parse().map_err(err)?;
            let ron::Value::Map(over) = over else {
                return Err(err(format!("{d}: expected (field: value, ...)")));
            };
            // Overlay the file's fields on the level's defaults.
            let base = ron::to_string(out.get(d)).map_err(|e| err(e.to_string()))?;
            let mut merged: ron::Value = ron::from_str(&base).map_err(|e| err(e.to_string()))?;
            if let ron::Value::Map(m) = &mut merged {
                for (k, v) in over {
                    m.insert(k, v);
                }
            }
            out.0[d as usize] = merged.into_rust().map_err(|e| err(format!("{d}: {e}")))?;
        }
        Ok(out)
    }

    /// Reads a profile file.
    pub fn load(path: &Path) -> Result<Profiles, ProfileError> {
        let text = std::fs::read_to_string(path)
            .map_err(|source| ProfileError::Io { path: path.display().to_string(), source })?;
        Profiles::from_ron(text.strip_prefix('\u{feff}').unwrap_or(&text), path)
    }
}

/// The shipped override file, next to this crate's sources.
pub fn default_path() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("difficulty.ron")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harder_levels_are_never_worse() {
        let p = Profiles::default();
        for w in Difficulty::ALL.windows(2) {
            let (a, b) = (p.get(w[0]), p.get(w[1]));
            assert!(b.reaction_mean <= a.reaction_mean && b.sigma_floor <= a.sigma_floor, "{} {}", w[0], w[1]);
            assert!(b.notice_time <= a.notice_time && b.max_turn_rate >= a.max_turn_rate);
            assert!(b.recoil_comp >= a.recoil_comp && b.lead >= a.lead);
            // Harder bots react sooner and more often; every level reacts.
            assert!(b.startle[1] <= a.startle[1] && b.react_chance >= a.react_chance && a.react_chance > 0.0);
            assert!(b.alert_reaction[1] <= a.alert_reaction[1] && b.first_peek[1] <= a.first_peek[1]);
            assert!(b.callout_delay <= a.callout_delay && b.suppress_gain <= a.suppress_gain);
        }
    }

    #[test]
    fn ranges_are_ordered_and_threat_levels_have_hysteresis() {
        for d in Difficulty::ALL {
            let p = BotProfile::for_difficulty(d);
            for r in [p.startle, p.alert_reaction, p.first_peek, p.react_radius, p.pinned_time, p.hold_alert] {
                assert!(r[0] <= r[1], "{d}: {r:?}");
            }
            assert!(p.alert_at[1] < p.alert_at[0] && p.danger_at[1] < p.danger_at[0]);
            // Hearing alone stays below danger, entering or leaving it (it
            // needs a personal stimulus, and cannot hold danger up).
            assert!(p.threat_heard_cap < p.danger_at[1]);
        }
    }

    #[test]
    fn the_shipped_file_parses_and_overrides_merge() {
        let shipped = Profiles::load(&default_path()).expect("assets/difficulty.ron parses");
        assert_eq!(shipped, Profiles::default(), "the shipped file only holds overrides that match the defaults");
        let p = Profiles::from_ron("(hard: (reaction_mean: 0.5))", Path::new("x")).unwrap();
        assert_eq!(p.get(Difficulty::Hard).reaction_mean, 0.5);
        assert_eq!(p.get(Difficulty::Hard).lead, 0.8);
        assert_eq!(p.get(Difficulty::Easy), &BotProfile::for_difficulty(Difficulty::Easy));
        assert!(Profiles::from_ron("(hard: (", Path::new("x")).is_err());
    }
}
