//! The lab's regression tests (design section 7) for the GCW era
//! (`tat2g_con`, the Empire against the Rebels); the Clone Wars have their
//! own in `regression_cw.rs`.
//!
//! Always: determinism on the test arena, and 8 v 8 arena matches that
//! finish. Ignored because they need the install (`cargo test --release -p
//! battle-lab -- --ignored`, several minutes): the tat2 match-quality bands
//! and the baseline.
//!
//! The bands are the ones measured after the S2 review fixes (2026-11-04),
//! not all of the design's first guesses: Mos Eisley's posts are close, so
//! the first contact comes about 9 s in (the design guessed 15 to 90 s),
//! and with bots that fight for the posts instead of hiding a normal match
//! took about 6 minutes (4.5 to 9 over 20 seeds). With the lethal T1/T2
//! gunplay (160 HP riflemen, `docs/design/tactical-brainstorm.md`) it takes
//! about 4.5 (3 to 5.5); the 4 minute floor of the median holds over the
//! six seeds below (4.95), and the match length is meant to grow back
//! through revives and spawn waves, not tickets. The behaviour bands
//! guard the review's findings: bots spent 60% of their time in the
//! take-cover goal, fired 9% of their shots into the wall in front of
//! them, and one trapped bot failed over 12,000 path searches in a match.

use battle_lab::baseline::{compare, read_baseline};
use battle_lab::metrics::median;
use battle_lab::{AgentKind, Lab, MatchReport, RunConfig, run_match};
use battle_sim::{MatchConfig, MatchOverrides};

fn runs(lab: &Lab, run: &RunConfig, seeds: std::ops::Range<u64>) -> Vec<MatchReport> {
    use rayon::prelude::*;
    let seeds: Vec<u64> = seeds.collect();
    seeds.par_iter().map(|&s| run_match(lab, run, s).unwrap()).collect()
}

#[test]
fn arena_runs_repeat_and_any_thread_count_agrees() {
    let lab = Lab::arena();
    for agents in [AgentKind::Brains, AgentKind::Rush] {
        let run = RunConfig { minutes: 0.5, agents, ..Default::default() };
        let a = run_match(&lab, &run, 2).unwrap();
        let b = run_match(&lab, &run, 2).unwrap();
        assert_eq!(a.state_hash, b.state_hash, "{agents:?}: two runs of a seed");
        let threaded = RunConfig { config: MatchConfig { threads: 8, ..Default::default() }, ..run };
        let c = run_match(&lab, &threaded, 2).unwrap();
        assert_eq!(a.state_hash, c.state_hash, "{agents:?}: threads 0 and 8");
    }
}

/// The audit hears gunshots but not footsteps: a shot at an enemy the
/// shooter only heard walking counts against it. This many per match are
/// tolerated.
const AUDIT_TOLERANCE: usize = 10;

#[test]
fn arena_8v8_matches_finish_with_kills() {
    let lab = Lab::arena();
    let run = RunConfig {
        minutes: 15.0,
        overrides: MatchOverrides { tickets: "50".parse().unwrap(), ..Default::default() },
        ..Default::default()
    };
    let reports = runs(&lab, &run, 1..6);
    for r in &reports {
        let m = &r.metrics;
        assert_ne!(r.reason, "time cap", "seed {} did not finish", r.seed);
        assert!(m.kills > 0, "seed {}", r.seed);
        assert_eq!((m.warps, m.teamkills, m.omniscience_notes), (0, 0, 0), "seed {}", r.seed);
        assert!(m.omniscience_shots.len() <= 2, "seed {}: {:?}", r.seed, m.omniscience_shots);
        // A bot on top of the wall once failed 736 path searches in a row.
        assert!(m.max_path_failures_one <= 50, "seed {}: {} path failures", r.seed, m.max_path_failures_one);
    }
    // The arena's two posts are each team's only spawn, 40 m apart and in
    // sight of each other. Before the lethal T2 rifles an early rush took
    // one in about one match of five; with 160 HP riflemen a push into the
    // enemy's spawn dies first (none in 10 seeds at 120 tickets), so post
    // changes are guarded by the tat2 tests (every team captures).
}

/// Mos Eisley in the GCW era (`tat2g_con`), as `battle-lab run --mission
/// tat2g_con` loads it.
fn tat2() -> Option<Lab> {
    match Lab::mission("tat2g_con", None, battle_sim::Era::for_mission("tat2g_con")) {
        Ok(l) => Some(l),
        Err(e) => {
            eprintln!("skipped: {e:#}");
            None
        }
    }
}

#[test]
#[ignore = "needs the install: normal vs normal over 6 seeds"]
fn tat2_normal_matches_have_the_right_shape() {
    let Some(lab) = tat2() else { return };
    let run = RunConfig { minutes: 40.0, ..Default::default() };
    let reports = runs(&lab, &run, 1..7);
    assert!(reports.iter().all(|r| r.reason != "time cap"), "every match finishes");
    for slot in 0..2 {
        assert!(reports.iter().any(|r| r.metrics.teams[slot].captures > 0), "team {} never captured", slot + 1);
    }
    let minutes: Vec<f32> = reports.iter().map(|r| r.duration_s / 60.0).collect();
    let med = median(&minutes).unwrap();
    assert!((4.0..=25.0).contains(&med), "median match {med:.1} min");
    assert!(reports.iter().all(|r| r.metrics.warps <= 2));
    let contact: Vec<f32> = reports
        .iter()
        .filter_map(|r| r.metrics.teams.iter().filter_map(|t| t.first_contact_s).reduce(f32::min))
        .collect();
    let c = median(&contact).expect("contact");
    assert!((5.0..=90.0).contains(&c), "median first contact {c:.0} s");
    for slot in 0..2 {
        let (shots, hits) =
            reports.iter().fold((0, 0), |a, r| (a.0 + r.metrics.teams[slot].shots, a.1 + r.metrics.teams[slot].hits));
        let acc = hits as f32 / shots.max(1) as f32;
        assert!((0.08..=0.40).contains(&acc), "team {} accuracy {:.0}%", slot + 1, acc * 100.0);
    }
    for r in &reports {
        let m = &r.metrics;
        assert_eq!((m.teamkills, m.omniscience_notes), (0, 0), "seed {}", r.seed);
        assert!(
            m.omniscience_shots.len() <= AUDIT_TOLERANCE,
            "seed {}: {} audit shots",
            r.seed,
            m.omniscience_shots.len()
        );
        assert!(m.stuck[2] + m.stuck[3] <= 5, "seed {}: stuck {:?}", r.seed, m.stuck);
        assert!(
            m.max_path_failures_one <= 50,
            "seed {}: one bot failed {} path searches",
            r.seed,
            m.max_path_failures_one
        );
        assert!(m.wall_shots * 100 <= m.shots, "seed {}: {} of {} shots into a wall", r.seed, m.wall_shots, m.shots);
    }
    let b = reports.iter().fold(battle_lab::metrics::Behaviour::default(), |mut a, r| {
        let x = &r.metrics.behaviour;
        a.samples += x.samples;
        a.take_cover += x.take_cover;
        a.objective += x.objective;
        a.side_peeks += x.side_peeks;
        a.side_peeks_with_target += x.side_peeks_with_target;
        a
    });
    let cover = b.share(b.take_cover);
    assert!((0.10..=0.35).contains(&cover), "take cover {:.0}% of the time", cover * 100.0);
    assert!(b.share(b.objective) >= 0.4, "objective {:.0}% of the time", b.share(b.objective) * 100.0);
    let peeks = b.side_peeks_with_target as f32 / b.side_peeks.max(1) as f32;
    assert!(peeks >= 0.5, "{:.0}% of side peeks see a target", peeks * 100.0);
}

#[test]
#[ignore = "needs the install: hard Empire vs easy Rebels over 5 seeds"]
fn tat2_hard_beats_easy() {
    let Some(lab) = tat2() else { return };
    let run = RunConfig {
        minutes: 40.0,
        overrides: MatchOverrides { difficulty: "imp=hard,all=easy".parse().unwrap(), ..Default::default() },
        ..Default::default()
    };
    let reports = runs(&lab, &run, 1..6);
    let wins = reports.iter().filter(|r| r.winner == "team 1").count();
    assert!(wins >= 4, "the hard Empire won {wins} of 5");
    let (k, d) = reports.iter().fold((0, 0), |a, r| (a.0 + r.metrics.teams[0].kills, a.1 + r.metrics.teams[0].deaths));
    assert!(k as f32 / d.max(1) as f32 >= 1.5, "K/D {k}/{d}");
}

#[test]
#[ignore = "needs the install: normal mirror over 10 seeds"]
fn tat2_mirror_is_not_one_sided() {
    let Some(lab) = tat2() else { return };
    let run = RunConfig { minutes: 40.0, ..Default::default() };
    let reports = runs(&lab, &run, 1..11);
    let wins = reports.iter().filter(|r| r.winner == "team 1").count();
    assert!((2..=8).contains(&wins), "the Empire won {wins} of 10");
}

#[test]
#[ignore = "needs the install"]
fn tat2_matches_the_baseline() {
    let Some(lab) = tat2() else { return };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines/tat2g_con.ron");
    let baseline = read_baseline(&path).unwrap();
    // The blessed run: seeds 1..4, 5 minutes, brains, rig hitboxes.
    let run = RunConfig { minutes: 5.0, ..Default::default() };
    let reports = runs(&lab, &run, 1..4);
    let failures = compare(&reports, &baseline);
    assert!(failures.is_empty(), "outside the baseline: {failures:#?}");
}
