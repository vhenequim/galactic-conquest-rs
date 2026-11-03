//! Aim duels for `battle-lab duel`: one bot against a scripted target on
//! the test arena (still, strafing, running) at a set range, scored by real
//! bolts, many trials. Gives hit rate, time to kill and reaction times per
//! difficulty, to check the aim model against its bands. The combat AI
//! module writes it; the skeleton reports that it has not run.

use battle_sim::Difficulty;

/// How the target moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DuelTarget {
    Still,
    /// Left-right strafing at strafe speed, reversing every 0.6 s.
    Strafe,
    /// Running across the bot's view at run speed.
    Run,
}

/// One duel series.
#[derive(Debug, Clone, PartialEq)]
pub struct DuelConfig {
    pub difficulty: Difficulty,
    /// Metres.
    pub range: f32,
    pub target: DuelTarget,
    pub trials: u32,
    pub seed: u64,
}

/// What a series measured.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DuelReport {
    pub trials: u32,
    pub shots: u32,
    pub hits: u32,
    pub headshots: u32,
    /// Seconds from first shot to kill, median.
    pub time_to_kill: f32,
    /// Seconds from the target appearing to the first shot, median.
    pub reaction: f32,
    /// Why nothing ran, when nothing did.
    pub note: Option<String>,
}

impl DuelReport {
    pub fn accuracy(&self) -> f32 {
        if self.shots == 0 { 0.0 } else { self.hits as f32 / self.shots as f32 }
    }
}

/// Runs a duel series.
pub fn run_duel(cfg: &DuelConfig) -> DuelReport {
    DuelReport {
        trials: 0,
        note: Some(format!("aim duels are not built yet ({} bot)", cfg.difficulty)),
        ..Default::default()
    }
}
