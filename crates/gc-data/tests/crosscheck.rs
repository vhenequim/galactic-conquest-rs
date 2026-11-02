//! Cross-check: the rules the loader extracts by running the game's scripts
//! must equal the fixture `gc-core` transcribed by hand from
//! `docs/gc-rules.md`. Two independent derivations of the same data.
//!
//! Skipped (passes with a note) when no install is found.

use gc_core::Rules;

/// Remove differences that are only about presentation: the fixture sorts
/// lane neighbours (the doc lists lanes, not script order), lists units in
/// cost-table order, and has no unit class names (the doc does not list them).
fn normalize(mut r: Rules) -> Rules {
    for era in r.eras.values_mut() {
        for list in era.lanes.values_mut() {
            list.sort();
        }
    }
    r.units.sort_by(|a, b| a.id.cmp(&b.id));
    for u in &mut r.units {
        u.classes.clear();
    }
    r
}

#[test]
fn loaded_rules_match_hand_transcribed_fixture() {
    let Some(root) = swbf_assets::install::find() else {
        eprintln!("no install found; skipping");
        return;
    };
    let loaded = gc_data::load_rules(&swbf_assets::install::lvl_dir(&root)).expect("load rules");
    let fixture_path = concat!(env!("CARGO_MANIFEST_DIR"), "/../gc-core/tests/fixtures/rules.json");
    let fixture: Rules = serde_json::from_str(&std::fs::read_to_string(fixture_path).unwrap()).unwrap();
    let (loaded, fixture) = (normalize(loaded), normalize(fixture));

    // Compare piece by piece so a failure names the part that differs.
    assert_eq!(loaded.start_credits, fixture.start_credits, "start credits");
    assert_eq!(loaded.units, fixture.units, "units");
    assert_eq!(loaded.bonuses, fixture.bonuses, "bonuses");
    assert_eq!(loaded.bonus_slots, fixture.bonus_slots, "bonus slots");
    assert_eq!(loaded.bonuses_start_researched, fixture.bonuses_start_researched, "researched");
    assert_eq!(loaded.fleet_costs, fixture.fleet_costs, "fleet costs");
    assert_eq!(loaded.ai, fixture.ai, "AI tuning");
    assert_eq!(loaded.eras.keys().collect::<Vec<_>>(), fixture.eras.keys().collect::<Vec<_>>(), "era ids");
    for (id, era) in &loaded.eras {
        assert_eq!(era, &fixture.eras[id], "era {id}");
    }
    assert_eq!(loaded.scenarios.keys().collect::<Vec<_>>(), fixture.scenarios.keys().collect::<Vec<_>>());
    for (id, sc) in &loaded.scenarios {
        assert_eq!(sc, &fixture.scenarios[id], "scenario {id}");
    }
    assert_eq!(loaded, fixture);
}
