//! Readable tables of a run's reports (`battle-lab summary`): who wins,
//! how long matches last, how fast soldiers die, and per team the accuracy
//! by range, the headshot share, the time from the first hit to death, the
//! share of kills by a single bolt, the reaction time and how often its bots
//! stood still when they fired. Markdown, so a run can be pasted into notes
//! as it is.

use battle_sim::classes::ClassSpec;
use battle_sim::gunplay::{CASES, REACT_SECONDS, TORSO_RADIUS, bench};

use crate::MatchReport;
use crate::metrics::{BAND_NAMES, median};

fn pct(v: Option<f32>) -> String {
    v.map_or("-".into(), |x| format!("{:.1}%", x * 100.0))
}

/// The summary of one run (several seeds of one setting).
pub fn summary(title: &str, reports: &[MatchReport]) -> String {
    let mut out = format!("### {title}\n\n");
    if reports.is_empty() {
        out.push_str("no matches\n");
        return out;
    }
    let n = reports.len() as f32;
    let wins = |k: u8| reports.iter().filter(|r| r.winner == format!("team {k}")).count();
    let durations: Vec<f32> = reports.iter().map(|r| r.duration_s / 60.0).collect();
    let minutes: f32 = durations.iter().sum();
    let kills: u32 = reports.iter().map(|r| r.metrics.teams.iter().map(|t| t.kills).sum::<u32>()).sum();
    let audit: Vec<usize> = reports.iter().map(|r| r.metrics.omniscience_shots.len()).collect();
    let notes: u32 = reports.iter().map(|r| r.metrics.omniscience_notes).sum();
    let captures: u32 = reports.iter().map(|r| r.metrics.captures).sum();
    let side = |slot: usize| reports[0].teams.get(slot).map_or(format!("team {}", slot + 1), |t| t.side.clone());
    out.push_str(&format!(
        "{} matches; wins {} {:.0}%, {} {:.0}%, other {:.0}%; median match {:.1} min (mean {:.1}); \
         {:.1} kills per minute; captures {:.1} per match ({:.2} per minute); omniscience audit {:.1} shots \
         per match (most {}), notes {}\n\n",
        reports.len(),
        side(0),
        100.0 * wins(1) as f32 / n,
        side(1),
        100.0 * wins(2) as f32 / n,
        100.0 * (reports.len() - wins(1) - wins(2)) as f32 / n,
        median(&durations).unwrap_or(0.0),
        minutes / n,
        kills as f32 / minutes.max(1e-3),
        captures as f32 / n,
        captures as f32 / minutes.max(1e-3),
        audit.iter().sum::<usize>() as f32 / n,
        audit.iter().max().copied().unwrap_or(0),
        notes,
    ));
    out.push_str("| team | level | kills/match | K/D | accuracy |");
    for b in BAND_NAMES {
        out.push_str(&format!(" acc {b} m |"));
    }
    out.push_str(" headshots | first hit to death (median) | one-bolt kills | reaction (median) | stopped |");
    for b in BAND_NAMES {
        out.push_str(&format!(" stopped {b} m |"));
    }
    out.push('\n');
    out.push_str(&"|---".repeat(5 + 2 * BAND_NAMES.len() + 5));
    out.push_str("|\n");
    for slot in 0..2 {
        let teams = reports.iter().map(|r| &r.metrics.teams[slot]);
        let sum = |f: &dyn Fn(&crate::metrics::TeamMetrics) -> u32| teams.clone().map(f).sum::<u32>();
        let (shots, hits, heads) = (sum(&|t| t.shots), sum(&|t| t.hits), sum(&|t| t.headshots));
        let (k, d) = (sum(&|t| t.kills), sum(&|t| t.deaths));
        let ratio = |a: u32, b: u32| (b > 0).then(|| a as f32 / b as f32);
        let ttk: Vec<f32> = teams.clone().flat_map(|t| t.time_to_kill.iter().copied()).collect();
        // Kills whose first hit (since full health) was the killing one.
        let one_bolt = ttk.iter().filter(|&&s| s <= 1e-4).count();
        let reactions: Vec<f32> = teams.clone().flat_map(|t| t.reactions.iter().copied()).collect();
        out.push_str(&format!(
            "| {} | {} | {:.1} | {:.2} | {} |",
            side(slot),
            reports[0].teams.get(slot).map_or("?", |t| t.difficulty.as_str()),
            k as f32 / n,
            k as f32 / d.max(1) as f32,
            pct(ratio(hits, shots)),
        ));
        for b in 0..BAND_NAMES.len() {
            let (s, h) = (sum(&|t| t.bands[b].shots), sum(&|t| t.bands[b].hits));
            out.push_str(&format!(" {} |", pct(ratio(h, s))));
        }
        out.push_str(&format!(
            " {} | {} | {} | {} | {} |",
            pct(ratio(heads, hits)),
            median(&ttk).map_or("-".into(), |m| format!("{m:.2} s")),
            pct((!ttk.is_empty()).then(|| one_bolt as f32 / ttk.len() as f32)),
            median(&reactions).map_or("-".into(), |m| format!("{m:.2} s")),
            pct(ratio(sum(&|t| t.stopped_shots), shots)),
        ));
        for b in 0..BAND_NAMES.len() {
            let (s, st) = (sum(&|t| t.bands[b].shots), sum(&|t| t.stopped_bands[b]));
            out.push_str(&format!(" {} |", pct(ratio(st, s))));
        }
        out.push('\n');
    }
    out
}

/// The gunplay bench ([`battle_sim::gunplay`]) for every class: per rifle
/// and range, the hit chance on a torso by shot number for each case.
pub fn gunplay(classes: &[ClassSpec], ranges: &[f32], shots: u32, bursts: u32, seed: u64) -> String {
    let mut out = format!(
        "Hit chance on a {:.2} m torso circle by shot number, {bursts} bursts of {shots} per case, recoil \
         pulled down perfectly unless 'no pull'; 'released' and 'counter-strafed' fire {:.2} s after letting \
         go or tapping the other key from a full strafe.\n\n",
        TORSO_RADIUS, REACT_SECONDS
    );
    for class in classes {
        let w = &class.weapon;
        out.push_str(&format!(
            "## {} ({}, {:.1} shots/s, {:.0} damage, head x{:.2}, limbs x{:.2})\n\n",
            w.name, class.class, w.rounds_per_second, class.damage.base, class.damage.head, class.damage.limb
        ));
        for &range in ranges {
            out.push_str(&format!("### {range:.0} m\n\n| case | speed at shot 1 | cone 1 / {shots} |"));
            for i in 1..=shots {
                out.push_str(&format!(" {i} |"));
            }
            out.push_str(" mean |\n");
            out.push_str(&"|---".repeat(shots as usize + 4));
            out.push_str("|\n");
            for case in CASES {
                let r = bench(class, case, range, shots, bursts, seed);
                out.push_str(&format!(
                    "| {} | {:.0}% | {:.2} / {:.2} deg |",
                    case.name,
                    r.first_speed_frac * 100.0,
                    r.first_cone,
                    r.last_cone
                ));
                for h in &r.by_shot {
                    out.push_str(&format!(" {:.0} |", h * 100.0));
                }
                out.push_str(&format!(" {:.0} |\n", r.mean() * 100.0));
            }
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TeamReport;

    #[test]
    fn a_summary_names_the_sides_and_counts_wins() {
        let mut r = MatchReport { winner: "team 2".into(), duration_s: 300.0, ..Default::default() };
        r.teams = vec![
            TeamReport { side: "imp".into(), difficulty: "normal".into(), ..Default::default() },
            TeamReport { side: "all".into(), difficulty: "normal".into(), ..Default::default() },
        ];
        r.metrics.teams[0].kills = 50;
        r.metrics.teams[0].shots = 200;
        r.metrics.teams[0].hits = 40;
        r.metrics.teams[0].stopped_shots = 100;
        r.metrics.teams[0].time_to_kill = vec![0.0, 0.5, 1.0, 0.0];
        r.metrics.captures = 3;
        let s = summary("normal", &[r]);
        assert!(s.contains("| 50.0% | - | 50.0% |"), "half the kills by one bolt: {s}");
        assert!(s.contains("captures 3.0 per match (0.60 per minute)"), "{s}");
        assert!(s.contains("wins imp 0%, all 100%"), "{s}");
        assert!(s.contains("median match 5.0 min") && s.contains("10.0 kills per minute"), "{s}");
        assert!(s.contains("| imp | normal | 50.0 |") && s.contains("| 20.0% |") && s.contains("| 50.0% |"), "{s}");
    }
}
