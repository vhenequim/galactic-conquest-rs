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
}

impl BotProfile {
    /// The built-in numbers of a level.
    pub fn for_difficulty(d: Difficulty) -> BotProfile {
        // easy, normal, hard, elite
        let pick = |v: [f32; 4]| v[d as usize];
        BotProfile {
            notice_time: pick([0.50, 0.35, 0.25, 0.20]),
            perception_lag: pick([0.15, 0.11, 0.08, 0.06]),
            reaction_mean: pick([0.60, 0.40, 0.28, 0.20]),
            callout_delay: pick([1.2, 0.7, 0.5, 0.4]),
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
