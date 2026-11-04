//! A spectated seed plays the same match as `battle-lab run` for that seed
//! (the README promises it, and the S2 screenshot scripts pick their
//! moments from `battle-lab trace`). Needs the install: `cargo test
//! --release -p battle --test lab_parity -- --ignored`.

use battle::game::{AppAgents, MatchFactory};
use battle::level::MapData;
use battle_ai::{AiSettings, Brains};
use battle_lab::{Lab, RunConfig};
use battle_sim::{Match, MatchOverrides, MatchSetup};

#[test]
#[ignore = "needs the install"]
fn a_spectated_seed_plays_the_labs_match() {
    let (data, lab) = match (MapData::load("tat2g_con", None), Lab::mission("tat2g_con", None)) {
        (Ok(d), Ok(l)) => (d, l),
        (d, l) => {
            eprintln!("skipped: {:?} {:?}", d.err(), l.err().map(|e| e.to_string()));
            return;
        }
    };
    let overrides = MatchOverrides { seed: Some(3), ..Default::default() };
    // The app: the tuning file's simulation numbers, its own match config
    // (several threads), the classes' rigs from the map's soldier assets.
    let tuning = battle::tuning::Tuning::load(&battle::tuning::default_path()).unwrap().sim();
    let factory = MatchFactory::new(&data, tuning, overrides.clone(), false, 120);
    let (mut app, mut app_brains) = factory.build().unwrap();
    // The lab, as `battle-lab run --seeds 3` sets it up.
    let run = RunConfig::default();
    let setup = MatchSetup::from_scene(&lab.scene, &overrides, false).unwrap();
    let classes = lab.classes(&setup, &run.tuning, run.config.hitboxes);
    let mut m =
        Match::new(lab.scene.clone(), lab.world.clone(), run.tuning.clone(), setup.clone(), run.config, classes);
    let mut brains = Brains::new(&m.view(), lab.nav.clone(), AiSettings::from_setup(&setup));
    // 30 s: past the start wave and the first fights.
    for tick in 0..3600 {
        app.step(&mut AppAgents { brains: &mut app_brains, bots: true });
        m.step(&mut brains);
        assert_eq!(app.state_hash(), m.state_hash(), "the matches part at tick {tick}");
    }
    assert!(m.soldiers().iter().any(|s| s.score.shots > 0), "nobody fired");
}
