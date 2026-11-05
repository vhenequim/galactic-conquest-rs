//! The lab's regression tests for the Clone Wars era (`tat2c_con`: 24
//! Republic clones against 30 droids, 24 B1 and 6 B2, in squads of 5);
//! the GCW era keeps its own in `regression.rs`.
//!
//! Always: determinism on the Clone Wars arena, in both post sets and for
//! any thread count. Ignored because they need the install (`cargo test
//! --release -p battle-lab --test regression_cw -- --ignored`, several
//! minutes): `tat2c_con` matches from both post sets (each faction from
//! its own starting posts and from the other's) and the baseline
//! `baselines/tat2c_con.ron`.
//!
//! The bands were set from the CW1b runs (2026-11-05, normal, seeds 1 to
//! 6 in both post sets); see `docs/design/clone-wars.md`, "CW1b status".

use battle_lab::baseline::{compare, read_baseline};
use battle_lab::metrics::median;
use battle_lab::{AgentKind, Lab, MatchReport, Posts, RunConfig, run_match, run_seeds};
use battle_sim::{Era, MatchConfig, MatchOverrides};

#[test]
fn cw_arena_runs_repeat_and_any_thread_count_agrees() {
    let lab = Lab::arena_cw();
    assert!(lab.era.is_some(), "the Clone Wars arena plays the Clone Wars");
    for swap_posts in [false, true] {
        for agents in [AgentKind::Brains, AgentKind::Rush] {
            let overrides = MatchOverrides { units: "8".parse().unwrap(), swap_posts, ..Default::default() };
            let run = RunConfig { minutes: 0.5, agents, overrides, ..Default::default() };
            let a = run_match(&lab, &run, 2).unwrap();
            let b = run_match(&lab, &run, 2).unwrap();
            assert_eq!(a.state_hash, b.state_hash, "{agents:?}, swapped {swap_posts}: two runs of a seed");
            let threaded = RunConfig { config: MatchConfig { threads: 8, ..Default::default() }, ..run };
            let c = run_match(&lab, &threaded, 2).unwrap();
            assert_eq!(a.state_hash, c.state_hash, "{agents:?}, swapped {swap_posts}: threads 0 and 8");
        }
    }
}

/// The audit hears gunshots but not footsteps (see `regression.rs`).
const AUDIT_TOLERANCE: usize = 10;

fn tat2c() -> Option<Lab> {
    match Lab::mission("tat2c_con", None, Era::named("cw")) {
        Ok(l) => Some(l),
        Err(e) => {
            eprintln!("skipped: {e:#}");
            None
        }
    }
}

fn runs(lab: &Lab, run: &RunConfig, seeds: std::ops::Range<u64>, posts: Posts) -> Vec<MatchReport> {
    let seeds: Vec<u64> = seeds.collect();
    run_seeds(lab, run, &seeds, posts).unwrap()
}

#[test]
#[ignore = "needs the install: normal, 6 seeds in both post sets"]
fn tat2c_normal_matches_have_the_right_shape() {
    let Some(lab) = tat2c() else { return };
    assert!(lab.era.is_some() && lab.model_hitboxes());
    for class in ["rep_inf_ep3_rifleman", "cis_inf_marine", "cis_inf_rifleman"] {
        assert!(lab.rigs.contains_key(class), "no rig for {class}: {:?}", lab.warnings);
    }
    let run = RunConfig { minutes: 40.0, ..Default::default() };
    let reports = runs(&lab, &run, 1..7, Posts::Both);
    assert_eq!(reports.len(), 12);
    assert!(reports.iter().all(|r| r.reason != "time cap"), "every match finishes");
    for set in ["normal", "swapped"] {
        let some: Vec<&MatchReport> = reports.iter().filter(|r| r.post_set() == set).collect();
        for slot in 0..2 {
            assert!(
                some.iter().any(|r| r.metrics.teams[slot].captures > 0),
                "team {} never captured from the {set} posts",
                slot + 1
            );
        }
    }
    let minutes: Vec<f32> = reports.iter().map(|r| r.duration_s / 60.0).collect();
    let med = median(&minutes).unwrap();
    assert!((3.0..=30.0).contains(&med), "median match {med:.1} min");
    for slot in 0..2 {
        let (shots, hits) =
            reports.iter().fold((0, 0), |a, r| (a.0 + r.metrics.teams[slot].shots, a.1 + r.metrics.teams[slot].hits));
        let acc = hits as f32 / shots.max(1) as f32;
        assert!((0.05..=0.40).contains(&acc), "team {} accuracy {:.0}%", slot + 1, acc * 100.0);
    }
    for r in &reports {
        let m = &r.metrics;
        assert_eq!((m.teamkills, m.omniscience_notes), (0, 0), "seed {} {}", r.seed, r.post_set());
        assert!(
            m.omniscience_shots.len() <= AUDIT_TOLERANCE,
            "seed {} {}: {} audit shots",
            r.seed,
            r.post_set(),
            m.omniscience_shots.len()
        );
        assert!(m.warps <= 2, "seed {} {}: {} warps", r.seed, r.post_set(), m.warps);
        assert!(m.stuck[2] + m.stuck[3] <= 5, "seed {} {}: stuck {:?}", r.seed, r.post_set(), m.stuck);
        // Every class fought: the droids' deaths cost half a ticket (B1)
        // or one (B2), the clones' one.
        for class in ["rep_inf_ep3_rifleman", "cis_inf_marine", "cis_inf_rifleman"] {
            assert!(m.classes.get(class).is_some_and(|c| c.deaths > 0), "seed {}: no {class} died", r.seed);
        }
    }
}

#[test]
#[ignore = "needs the install"]
fn tat2c_matches_the_baseline() {
    let Some(lab) = tat2c() else { return };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("baselines/tat2c_con.ron");
    let baseline = read_baseline(&path).unwrap();
    // The blessed run: seeds 1..4, 5 minutes, normal posts, brains, rig hitboxes.
    let run = RunConfig { minutes: 5.0, ..Default::default() };
    let reports = runs(&lab, &run, 1..4, Posts::Normal);
    let failures = compare(&reports, &baseline);
    assert!(failures.is_empty(), "outside the baseline: {failures:#?}");
}
