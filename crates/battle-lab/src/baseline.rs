//! Baselines: a run's reports boiled down to a few numbers ([`summarize`])
//! and a file of allowed bands per number (`baselines/<mission>.ron`).
//! `battle-lab compare REPORT BASELINE` fails when a number leaves its
//! band; `--bless` rewrites the file from the report (in the same commit
//! as the change that explains the new numbers). Machine-dependent costs
//! (milliseconds, speed) are reported but never banded.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::MatchReport;
use crate::metrics::median;

/// One banded number.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Band {
    /// The value when blessed.
    pub value: f32,
    pub lo: f32,
    pub hi: f32,
}

/// A baseline file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Baseline {
    pub mission: String,
    /// How the blessed run was made (seeds, minutes, agents).
    pub run: String,
    pub metrics: BTreeMap<String, Band>,
}

/// One number out of its band.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub name: String,
    pub value: Option<f32>,
    pub band: Band,
}

/// The numbers a baseline bands, from a run's reports. Missing numbers
/// (no shots, no contact) are left out.
pub fn summarize(reports: &[MatchReport]) -> BTreeMap<String, f32> {
    let mut out = BTreeMap::new();
    if reports.is_empty() {
        return out;
    }
    let n = reports.len() as f32;
    let per_match = |f: &dyn Fn(&MatchReport) -> f32| reports.iter().map(f).sum::<f32>() / n;
    out.insert("matches".into(), n);
    out.insert("finished_share".into(), reports.iter().filter(|r| r.reason != "time cap").count() as f32 / n);
    let durations: Vec<f32> = reports.iter().map(|r| r.duration_s).collect();
    out.insert("duration_s_median".into(), median(&durations).unwrap_or(0.0));
    let minutes: f32 = durations.iter().sum::<f32>() / 60.0;
    let kills: u32 = reports.iter().map(|r| r.metrics.teams.iter().map(|t| t.kills).sum::<u32>()).sum();
    out.insert("kills_per_minute".into(), kills as f32 / minutes.max(1e-3));
    for slot in 0..2 {
        let k = slot + 1;
        out.insert(format!("wins_{k}"), reports.iter().filter(|r| r.winner == format!("team {k}")).count() as f32 / n);
        out.insert(format!("kills_{k}_per_match"), per_match(&|r| r.metrics.teams[slot].kills as f32));
        out.insert(format!("captures_{k}_per_match"), per_match(&|r| r.metrics.teams[slot].captures as f32));
        out.insert(format!("bleed_s_{k}_per_match"), per_match(&|r| r.metrics.teams[slot].bleed_s));
        let (shots, hits, heads) = reports.iter().fold((0u32, 0u32, 0u32), |a, r| {
            let t = &r.metrics.teams[slot];
            (a.0 + t.shots, a.1 + t.hits, a.2 + t.headshots)
        });
        if shots > 0 {
            out.insert(format!("accuracy_{k}"), hits as f32 / shots as f32);
        }
        if hits > 0 {
            out.insert(format!("headshot_share_{k}"), heads as f32 / hits as f32);
        }
        let stopped: u32 = reports.iter().map(|r| r.metrics.teams[slot].stopped_shots).sum();
        if shots > 0 {
            out.insert(format!("stopped_share_{k}"), stopped as f32 / shots as f32);
        }
        let ttk: Vec<f32> = reports.iter().flat_map(|r| r.metrics.teams[slot].time_to_kill.iter().copied()).collect();
        if let Some(m) = median(&ttk) {
            out.insert(format!("time_to_kill_{k}_median"), m);
        }
        let react: Vec<f32> = reports.iter().flat_map(|r| r.metrics.teams[slot].reactions.iter().copied()).collect();
        if let Some(m) = median(&react) {
            out.insert(format!("reaction_{k}_median"), m);
        }
    }
    let contact: Vec<f32> = reports
        .iter()
        .filter_map(|r| r.metrics.teams.iter().filter_map(|t| t.first_contact_s).reduce(f32::min))
        .collect();
    if let Some(m) = median(&contact) {
        out.insert("first_contact_s_median".into(), m);
    }
    let damage: Vec<f32> = reports.iter().filter_map(|r| r.metrics.first_damage_s).collect();
    if let Some(m) = median(&damage) {
        out.insert("first_damage_s_median".into(), m);
    }
    out.insert("post_flips_per_10min".into(), per_match(&|r| r.metrics.post_flips_per_10min));
    out.insert("stuck_per_match".into(), per_match(&|r| r.metrics.stuck.iter().sum::<u32>() as f32));
    out.insert("warps_per_match".into(), per_match(&|r| r.metrics.warps as f32));
    out.insert("path_failures_per_match".into(), per_match(&|r| r.metrics.path_failures as f32));
    out.insert("omniscience_per_match".into(), per_match(&|r| r.metrics.omniscience_shots.len() as f32));
    out.insert("omniscience_notes_per_match".into(), per_match(&|r| r.metrics.omniscience_notes as f32));
    out.insert("teamkills_per_match".into(), per_match(&|r| r.metrics.teamkills as f32));
    out.insert("spawn_deaths_per_match".into(), per_match(&|r| r.metrics.spawn_deaths as f32));
    out.insert("overlap_s_per_match".into(), per_match(&|r| r.metrics.overlap_s));
    out.insert("kill_zone_deaths_per_match".into(), per_match(&|r| r.metrics.kill_zone_deaths as f32));
    let samples: u32 = reports.iter().map(|r| r.metrics.behaviour.samples).sum();
    if samples > 0 {
        let share = |f: &dyn Fn(&MatchReport) -> u32| reports.iter().map(f).sum::<u32>() as f32 / samples as f32;
        out.insert("take_cover_share".into(), share(&|r| r.metrics.behaviour.take_cover));
        out.insert("objective_share".into(), share(&|r| r.metrics.behaviour.objective));
    }
    let shots: u32 = reports.iter().map(|r| r.metrics.shots).sum();
    if shots > 0 {
        out.insert(
            "wall_shot_share".into(),
            reports.iter().map(|r| r.metrics.wall_shots).sum::<u32>() as f32 / shots as f32,
        );
    }
    out.insert(
        "max_path_failures_one".into(),
        reports.iter().map(|r| r.metrics.max_path_failures_one).max().unwrap_or(0) as f32,
    );
    out.insert("snaps_per_match".into(), per_match(&|r| r.metrics.snaps as f32));
    // Per class (the Clone Wars' clone, B1 and B2) when a team fields more
    // than one class: kills and deaths per match, headshot share, and the
    // first hit to death of its deaths (gate C4). The GCW's one class a
    // team is already covered by the team numbers.
    let mixed = reports.iter().any(|r| r.metrics.classes.len() > 2);
    if mixed {
        let mut names: Vec<&String> = reports.iter().flat_map(|r| r.metrics.classes.keys()).collect();
        names.sort();
        names.dedup();
        for name in names {
            let label = crate::report::class_label(name).to_ascii_lowercase();
            let of = |r: &MatchReport| r.metrics.classes.get(name).cloned().unwrap_or_default();
            out.insert(format!("kills_{label}_per_match"), per_match(&|r| of(r).kills as f32));
            out.insert(format!("deaths_{label}_per_match"), per_match(&|r| of(r).deaths as f32));
            let (hits, heads) = reports.iter().fold((0u32, 0u32), |a, r| (a.0 + of(r).hits, a.1 + of(r).headshots));
            if hits > 0 {
                out.insert(format!("headshot_share_{label}"), heads as f32 / hits as f32);
            }
            let ttd: Vec<f32> = reports.iter().flat_map(|r| of(r).first_hit_to_death).collect();
            if let Some(m) = median(&ttd) {
                out.insert(format!("first_hit_to_death_{label}_median"), m);
            }
        }
        if let Some(v) = crate::report::alive_ratio(reports) {
            out.insert("alive_ratio".into(), v);
        }
    }
    out
}

/// The band blessed around a value: rates, shares and ratios within 0.1
/// (or 30%), counts and seconds within 30% (at least 2).
fn band_for(name: &str, value: f32) -> Band {
    let share = name.starts_with("accuracy") || name.contains("share") || name.starts_with("wins");
    let ratio = name.ends_with("_ratio");
    let spread = if share || ratio { (value.abs() * 0.3).max(0.1) } else { (value.abs() * 0.3).max(2.0) };
    let (mut lo, mut hi) = (value - spread, value + spread);
    if name == "matches" {
        (lo, hi) = (value, value);
    }
    if share {
        lo = lo.max(0.0);
        hi = hi.min(1.0);
    } else {
        lo = lo.max(0.0);
    }
    Band { value, lo, hi }
}

/// A baseline from a run's reports.
pub fn bless(reports: &[MatchReport], run: &str) -> Baseline {
    let mission = reports.first().map_or_else(String::new, |r| r.mission.clone());
    let metrics = summarize(reports).into_iter().map(|(k, v)| (k.clone(), band_for(&k, v))).collect();
    Baseline { mission, run: run.to_string(), metrics }
}

/// Every banded number the reports miss or put outside its band.
pub fn compare(reports: &[MatchReport], baseline: &Baseline) -> Vec<Failure> {
    let now = summarize(reports);
    baseline
        .metrics
        .iter()
        .filter_map(|(name, band)| {
            let value = now.get(name).copied();
            let ok = value.is_some_and(|v| v >= band.lo - 1e-6 && v <= band.hi + 1e-6);
            (!ok).then(|| Failure { name: name.clone(), value, band: *band })
        })
        .collect()
}

pub fn read_reports(path: &Path) -> anyhow::Result<Vec<MatchReport>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

pub fn read_baseline(path: &Path) -> anyhow::Result<Baseline> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    ron::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

pub fn write_baseline(path: &Path, b: &Baseline) -> anyhow::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    // LF on every platform (ron's default is CRLF on Windows).
    let pretty = ron::ser::PrettyConfig::new().depth_limit(3).new_line("\n");
    let mut text = ron::ser::to_string_pretty(b, pretty)?;
    text.push('\n');
    std::fs::write(path, text)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::Metrics;

    fn report(seed: u64, duration: f32, kills: u32) -> MatchReport {
        let mut metrics = Metrics::default();
        metrics.teams[0].kills = kills;
        metrics.teams[0].shots = 100;
        metrics.teams[0].hits = 30;
        MatchReport {
            mission: "test_arena".into(),
            seed,
            winner: "team 1".into(),
            reason: "tickets".into(),
            duration_s: duration,
            metrics,
            ..Default::default()
        }
    }

    #[test]
    fn bless_then_compare_passes_and_catches_a_change() {
        let base = vec![report(1, 600.0, 20), report(2, 700.0, 22)];
        let b = bless(&base, "test");
        assert_eq!(b.metrics["matches"].value, 2.0);
        assert!((b.metrics["accuracy_1"].value - 0.3).abs() < 1e-6);
        assert!(compare(&base, &b).is_empty());
        // Twice the kills: out of band.
        let worse = vec![report(1, 600.0, 60), report(2, 700.0, 66)];
        let f = compare(&worse, &b);
        assert_eq!(f.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["kills_1_per_match", "kills_per_minute"]);
        // A round trip through the file format.
        let dir = std::env::temp_dir().join(format!("battle-lab-baseline-{}", std::process::id()));
        let path = dir.join("b.ron");
        write_baseline(&path, &b).unwrap();
        assert_eq!(read_baseline(&path).unwrap(), b);
        assert!(!std::fs::read_to_string(&path).unwrap().contains('\r'), "LF line endings");
        let _ = std::fs::remove_dir_all(dir);
    }
}
