//! The lab's regression tests (design section 7).
//!
//! Always: determinism on the test arena. Ignored (`cargo test --release
//! -p battle-lab -- --ignored`): the match-quality bands, which need the
//! real AI (`battle-ai`) and, for tat2, the install. With the skeleton's
//! standing bots they cannot pass; each says so in its ignore reason.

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

#[test]
#[ignore = "needs the real AI (battle-ai): the skeleton's bots stand still"]
fn arena_8v8_matches_finish_with_kills_and_captures() {
    let lab = Lab::arena();
    let run = RunConfig {
        minutes: 15.0,
        overrides: MatchOverrides { tickets: "50".parse().unwrap(), ..Default::default() },
        ..Default::default()
    };
    for r in runs(&lab, &run, 1..6) {
        let m = &r.metrics;
        assert_ne!(r.reason, "time cap", "seed {} did not finish", r.seed);
        assert!(m.kills > 0 && m.captures + m.neutralizations > 0, "seed {}", r.seed);
        assert_eq!((m.warps, m.teamkills, m.omniscience_shots.len(), m.omniscience_notes), (0, 0, 0, 0));
    }
}

fn tat2() -> Option<Lab> {
    match Lab::mission("tat2g_con", None) {
        Ok(l) => Some(l),
        Err(e) => {
            eprintln!("skipped: {e:#}");
            None
        }
    }
}

#[test]
#[ignore = "needs the install and the real AI: normal vs normal over 6 seeds"]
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
    assert!((8.0..=25.0).contains(&med), "median match {med:.1} min");
    assert!(reports.iter().all(|r| r.metrics.warps <= 2));
    let contact: Vec<f32> = reports
        .iter()
        .filter_map(|r| r.metrics.teams.iter().filter_map(|t| t.first_contact_s).reduce(f32::min))
        .collect();
    let c = median(&contact).expect("contact");
    assert!((15.0..=90.0).contains(&c), "median first contact {c:.0} s");
    for slot in 0..2 {
        let (shots, hits) =
            reports.iter().fold((0, 0), |a, r| (a.0 + r.metrics.teams[slot].shots, a.1 + r.metrics.teams[slot].hits));
        let acc = hits as f32 / shots.max(1) as f32;
        assert!((0.15..=0.40).contains(&acc), "team {} accuracy {:.0}%", slot + 1, acc * 100.0);
    }
    assert!(reports.iter().all(|r| r.metrics.omniscience_shots.is_empty() && r.metrics.teamkills == 0));
}

#[test]
#[ignore = "needs the install and the real AI: hard Empire vs easy Rebels over 5 seeds"]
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
#[ignore = "needs the install and the real AI: normal mirror over 10 seeds"]
fn tat2_mirror_is_not_one_sided() {
    let Some(lab) = tat2() else { return };
    let run = RunConfig { minutes: 40.0, ..Default::default() };
    let reports = runs(&lab, &run, 1..11);
    let wins = reports.iter().filter(|r| r.winner == "team 1").count();
    assert!((2..=8).contains(&wins), "the Empire won {wins} of 10");
}

#[test]
#[ignore = "needs the install; passes with the skeleton's bots until the AI lands, then re-bless"]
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
