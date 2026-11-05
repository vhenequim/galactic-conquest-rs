//! A spectated seed plays the same match as `battle-lab run` for that seed
//! (the README promises it, and the S2 screenshot scripts pick their
//! moments from `battle-lab trace`), in both eras: the GCW on `tat2g_con`
//! and the Clone Wars on `tat2c_con` (`battle-lab run --era cw`). Needs the
//! install: `cargo test --release -p battle --test lab_parity -- --ignored`.

use battle::game::{AppAgents, MatchFactory};
use battle::level::MapData;
use battle_ai::{AiSettings, Brains};
use battle_lab::{Lab, RunConfig};
use battle_sim::{Era, Match, MatchOverrides};

/// The app and the lab play `mission` (the lab in `era`, as `battle-lab
/// run` loads it) for seed 3 and 3600 ticks; their state hashes must agree
/// at every tick.
fn parity(mission: &str, era: Option<Era>) {
    let (data, lab) = match (MapData::load(mission, None), Lab::mission(mission, None, era)) {
        (Ok(d), Ok(l)) => (d, l),
        (d, l) => {
            eprintln!("skipped: {:?} {:?}", d.err(), l.err().map(|e| e.to_string()));
            return;
        }
    };
    assert_eq!(
        data.era.as_ref().map(|e| &e.name),
        lab.era.as_ref().map(|e| &e.name),
        "the app and the lab play {mission} in the same era"
    );
    let overrides = MatchOverrides { seed: Some(3), ..Default::default() };
    // The app: the tuning file's simulation numbers, its own match config
    // (several threads), the classes' rigs from the map's soldier assets.
    let tuning = battle::tuning::Tuning::load(&battle::tuning::default_path()).unwrap().sim();
    let factory = MatchFactory::new(&data, tuning, overrides.clone(), false, 120);
    let (mut app, mut app_brains) = factory.build().unwrap();
    // The lab, as `battle-lab run --seeds 3` sets it up.
    let run = RunConfig::default();
    let setup = lab.setup(&overrides, false).unwrap();
    let classes = lab.classes(&setup, &run.tuning, run.config.hitboxes);
    assert_eq!(app.setup(), &setup, "{mission}: the app and the lab set the match up alike");
    let mut m =
        Match::new(lab.scene.clone(), lab.world.clone(), run.tuning.clone(), setup.clone(), run.config, classes);
    let mut brains = Brains::new(&m.view(), lab.nav.clone(), AiSettings::from_setup(&setup));
    // 30 s: past the start wave and the first fights.
    for tick in 0..3600 {
        app.step(&mut AppAgents { brains: &mut app_brains, bots: true });
        m.step(&mut brains);
        assert_eq!(app.state_hash(), m.state_hash(), "{mission}: the matches part at tick {tick}");
    }
    assert!(m.soldiers().iter().any(|s| s.score.shots > 0), "nobody fired");
}

#[test]
#[ignore = "needs the install"]
fn a_spectated_seed_plays_the_labs_match() {
    parity("tat2g_con", Era::for_mission("tat2g_con"));
}

/// The Clone Wars twin: 24 clones against 24 B1 and 6 B2, a rig and a
/// hitbox fit per class, half tickets.
#[test]
#[ignore = "needs the install"]
fn a_spectated_clone_wars_seed_plays_the_labs_match() {
    parity("tat2c_con", Era::named("cw"));
}
