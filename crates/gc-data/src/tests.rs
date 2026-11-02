//! Loader tests. The real-data test checks the loaded rules against
//! `docs/gc-rules.md`; it is skipped when no install is found.

use super::*;

fn lanes(pairs: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), v.iter().map(|s| (*s).to_owned()).collect())).collect()
}

#[test]
fn lane_checks() {
    assert!(check_lanes(&lanes(&[("a", &["b"]), ("b", &["a"])]), "d").is_ok());
    let e = check_lanes(&lanes(&[("a", &["b"]), ("b", &[])]), "d").unwrap_err();
    assert!(e.to_string().contains("not symmetric"), "{e}");
    let e = check_lanes(&lanes(&[("a", &["c"])]), "d").unwrap_err();
    assert!(e.to_string().contains("no lane list"), "{e}");
}

#[test]
fn entity_keys_to_class_names() {
    let v = |s: &str| V { v: Value::str(s), path: "x".into() };
    assert_eq!(class_from_entity_key(&v("entity.all.inf_wookiee")).unwrap(), "all_inf_wookiee");
    assert_eq!(class_from_entity_key(&v("entity.rep.inf_ep3_jettrooper")).unwrap(), "rep_inf_ep3_jettrooper");
    assert!(class_from_entity_key(&v("all_inf_wookiee")).is_err());
    assert!(class_from_entity_key(&V { v: Value::Nil, path: "x".into() }).is_err());
}

fn era_with_starts(a: &[&str], b: &[&str]) -> Era {
    let own = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    Era {
        id: "t".into(),
        team_codes: ["a".into(), "b".into()],
        planets: vec![],
        lanes: BTreeMap::new(),
        space_missions: vec![],
        space_value: BattleValue { victory: 0, defeat: 0 },
        bases: ["x".into(), "y".into()],
        start_planets: [own(a), own(b)],
        fleet_models: ["m".into(), "n".into()],
        hidden_entities: vec![],
    }
}

#[test]
fn random_start_detection() {
    let era = era_with_starts(&["p1", "p2", "p3"], &["q1", "q2"]);
    let f = |a: &str, b: &str| BTreeMap::from([(a.to_owned(), Team::One), (b.to_owned(), Team::Two)]);
    assert!(is_random_start(&f("p1", "q1"), &f("p3", "q2"), &era));
    // Not the first/last start planet, or the same in both runs.
    assert!(!is_random_start(&f("p2", "q1"), &f("p3", "q2"), &era));
    assert!(!is_random_start(&f("p1", "q1"), &f("p1", "q1"), &era));
    assert!(!is_random_start(&BTreeMap::new(), &f("p3", "q2"), &era));
}

#[test]
fn bad_inputs_are_errors() {
    assert!(matches!(load_rules_from_shell(b"not a ucfb file"), Err(Error::Ucfb(_))));
    // An empty but valid UCFB file has none of the scripts.
    let empty = [b"ucfb".as_slice(), &0u32.to_le_bytes()].concat();
    assert!(matches!(load_rules_from_shell(&empty), Err(Error::MissingScript(s)) if s == COMMON));
    let missing = std::env::temp_dir().join("gc-data-no-such-dir");
    assert!(matches!(load_rules(&missing), Err(Error::Io { .. })));
}

fn names(v: &[String]) -> Vec<&str> {
    v.iter().map(String::as_str).collect()
}

/// Undirected lanes as sorted `a-b` strings.
fn edges(era: &Era) -> Vec<String> {
    let mut out: Vec<String> = era
        .lanes
        .iter()
        .flat_map(|(a, l)| l.iter().map(move |b| if a < b { format!("{a}-{b}") } else { format!("{b}-{a}") }))
        .collect();
    out.sort();
    out.dedup();
    out
}

const CW_LANES: &str = "cor-myg, cor-star17, cor-star20, dag-nab, dag-star05, dag-star06, fel-star13, fel-yav, \
    geo-star07, geo-tat, kam-star12, kam-star13, kam-tat, kas-star12, kas-star13, kas-star15, kas-star17, \
    mus-star02, mus-star04, mus-star05, myg-star15, myg-star17, nab-star07, nab-star12, nab-star17, pol-star02, \
    pol-star04, star02-star20, star04-uta, star05-uta, star06-star07, star06-uta, star15-yav";

const GCW_LANES: &str = "cor-star17, cor-star18, cor-star20, dag-nab, dag-star05, dag-star06, end-star18, \
    end-star20, fel-star13, fel-yav, hot-star02, hot-star03, kam_star-star12, kam_star-star13, kam_star-tat, \
    kas-star12, kas-star13, kas-star15, kas-star17, mus-star02, mus-star04, mus-star05, myg-star15, myg-star17, \
    myg-star18, nab-star07, nab-star12, nab-star17, pol-star03, pol-star04, star04-uta, star05-uta, \
    star06-star07, star06-uta, star07-star10, star10-star12, star10-tat, star15-yav";

/// Starting ownership from `docs/gc-rules.md` section 1: planet, then the
/// owner in cw, rep, cis, gcw, all, imp (0 = not in that era).
const OWNERSHIP: [(&str, [u8; 6]); 15] = [
    ("cor", [1, 1, 1, 2, 2, 2]),
    ("dag", [1, 2, 1, 1, 1, 1]),
    ("end", [0, 0, 0, 2, 2, 2]),
    ("fel", [2, 2, 1, 1, 2, 1]),
    ("geo", [2, 2, 2, 0, 0, 0]),
    ("hot", [0, 0, 0, 1, 1, 1]),
    ("kam", [1, 1, 1, 0, 0, 0]),
    ("kas", [1, 2, 1, 1, 2, 1]),
    ("mus", [2, 2, 2, 2, 2, 2]),
    ("myg", [2, 2, 1, 2, 2, 1]),
    ("nab", [1, 1, 1, 1, 2, 1]),
    ("pol", [1, 2, 1, 1, 2, 1]),
    ("tat", [1, 2, 1, 2, 2, 1]),
    ("uta", [2, 2, 2, 2, 2, 1]),
    ("yav", [2, 2, 1, 1, 1, 1]),
];

/// The rules loaded from the real install match `docs/gc-rules.md`.
#[test]
fn real_rules_match_the_doc() {
    let Some(root) = swbf_assets::install::find() else {
        eprintln!("no install found; skipping");
        return;
    };
    let r = load_rules(&swbf_assets::install::lvl_dir(&root)).unwrap();

    // Section 2: planets, values, missions.
    let cw = r.era("cw").unwrap();
    let gcw = r.era("gcw").unwrap();
    assert_eq!(cw.team_codes, ["rep", "cis"]);
    assert_eq!(gcw.team_codes, ["all", "imp"]);
    let ids = |e: &Era| e.planets.iter().map(|p| p.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(cw), ["cor", "dag", "fel", "geo", "kam", "kas", "mus", "myg", "nab", "pol", "tat", "uta", "yav"]);
    assert_eq!(ids(gcw), ["cor", "dag", "end", "fel", "hot", "kas", "mus", "myg", "nab", "pol", "tat", "uta", "yav"]);
    let victory = |e: &Era, p: &str| e.planet(p).unwrap().value.victory;
    for (p, c, g) in [
        ("cor", 60, 60),
        ("dag", 50, 60),
        ("fel", 50, 50),
        ("kas", 50, 50),
        ("mus", 60, 60),
        ("myg", 50, 50),
        ("nab", 60, 50),
        ("pol", 50, 50),
        ("tat", 50, 50),
        ("uta", 60, 50),
        ("yav", 50, 60),
    ] {
        assert_eq!((victory(cw, p), victory(gcw, p)), (c, g), "{p}");
        for e in [cw, gcw] {
            let v = e.planet(p).unwrap().value;
            assert_eq!((v.defeat, v.turn), (20, 3), "{p}");
        }
    }
    for (e, p) in [(cw, "geo"), (cw, "kam"), (gcw, "end"), (gcw, "hot")] {
        assert_eq!(e.planet(p).unwrap().value, PlanetValue { victory: 100, defeat: 35, turn: 10 }, "{p}");
    }
    for e in [cw, gcw] {
        let tag = if e.id == "cw" { 'c' } else { 'g' };
        for p in &e.planets {
            let n = if ["kas", "nab", "tat"].contains(&p.id.as_str()) { 2 } else { 1 };
            assert_eq!(p.missions, BTreeMap::from([("con".to_owned(), vec![format!("{}{n}{tag}_con", p.id)])]));
        }
        // 11 planets with turn 3, the 2 bases with turn 10.
        assert_eq!(e.planets.iter().filter(|p| p.value.turn == 3).count(), 11);
        let tens: Vec<&str> = e.planets.iter().filter(|p| p.value.turn == 10).map(|p| p.id.as_str()).collect();
        let mut bases = names(&e.bases);
        bases.sort_unstable();
        assert_eq!(tens, bases);
        assert_eq!(e.space_value, BattleValue { victory: 30, defeat: 10 });
    }
    assert_eq!(cw.space_missions, ["spa3c_ass", "spa6c_ass", "spa7c_ass"]);
    assert_eq!(gcw.space_missions, ["spa1g_ass", "spa8g_ass", "spa9g_ass"]);
    assert_eq!(cw.hidden_entities, ["end", "hot", "end_system", "hot_system", "kam_star", "geo_star", "tantive"]);
    assert_eq!(gcw.hidden_entities, ["geo", "kam", "kam_system", "geo_system", "end_star", "hot_star", "tantive"]);

    // Lanes: counts, exact lists, symmetry (also checked by the loader).
    assert_eq!((cw.lanes.len(), edges(cw).len()), (23, 33));
    assert_eq!((gcw.lanes.len(), edges(gcw).len()), (27, 38));
    assert_eq!(edges(cw).join(", "), CW_LANES);
    assert_eq!(edges(gcw).join(", "), GCW_LANES);
    for e in [cw, gcw] {
        for (a, l) in &e.lanes {
            for b in l {
                assert!(e.neighbours(b).contains(a), "{a}-{b} not symmetric");
            }
        }
    }

    // Section 1: bases, start lists, fleet models.
    assert_eq!(cw.bases, ["kam", "geo"]);
    assert_eq!(gcw.bases, ["hot", "end"]);
    assert_eq!(cw.start_planets, [vec!["cor", "kam", "nab"], vec!["geo", "uta", "mus"]]);
    assert_eq!(gcw.start_planets, [vec!["hot", "yav", "dag"], vec!["end", "cor", "mus"]]);
    assert_eq!(cw.fleet_models, ["gal_prp_assaultship", "gal_prp_fedcruiser"]);
    assert_eq!(gcw.fleet_models, ["gal_prp_moncalamaricruiser", "gal_prp_stardestroyer"]);

    // Scenarios: era, human side, ownership, fleets.
    let order = ["cw", "rep", "cis", "gcw", "all", "imp"];
    for (col, id) in order.iter().enumerate() {
        let s = &r.scenarios[*id];
        let expected: BTreeMap<String, Team> = OWNERSHIP
            .iter()
            .filter(|(_, o)| o[col] != 0)
            .map(|(p, o)| ((*p).to_owned(), Team::try_from(o[col]).unwrap()))
            .collect();
        assert_eq!(s.ownership, expected, "{id}");
        let count = |t: Team| s.ownership.values().filter(|&&o| o == t).count();
        let want = match *id {
            "cw" | "gcw" => (7, 6),
            "rep" | "all" => (3, 10),
            _ => (10, 3),
        };
        assert_eq!((count(Team::One), count(Team::Two)), want, "{id}");
    }
    let human = |id: &str| r.scenarios[id].human_teams.clone();
    assert_eq!(human("rep"), [Team::One]);
    assert_eq!(human("all"), [Team::One]);
    assert_eq!(human("cis"), [Team::Two]);
    assert_eq!(human("imp"), [Team::Two]);
    assert_eq!(human("cw"), [Team::One, Team::Two]);
    assert_eq!(human("gcw"), [Team::One, Team::Two]);
    for (id, era) in [("rep", "cw"), ("cis", "cw"), ("cw", "cw"), ("all", "gcw"), ("imp", "gcw"), ("gcw", "gcw")] {
        assert_eq!(r.scenarios[id].era, era, "{id}");
    }
    let fixed =
        |pairs: [(&str, Team); 2]| FleetSetup::Fixed(pairs.iter().map(|(n, t)| ((*n).to_owned(), *t)).collect());
    assert_eq!(r.scenarios["cw"].fleets, fixed([("kam", Team::One), ("geo", Team::Two)]));
    assert_eq!(r.scenarios["gcw"].fleets, fixed([("hot", Team::One), ("cor", Team::Two)]));
    for id in ["rep", "cis", "all", "imp"] {
        assert_eq!(r.scenarios[id].fleets, FleetSetup::RandomStartPlanet, "{id}");
    }
    assert_eq!(r.start_credits, [100, 100]);

    // Section 4: units, bonuses, fleets.
    let units: Vec<(&str, i32)> = r.units.iter().map(|u| (u.id.as_str(), u.cost)).collect();
    assert_eq!(
        units,
        [
            ("soldier", 0),
            ("assault", 100),
            ("sniper", 100),
            ("engineer", 100),
            ("officer", 180),
            ("special", 180),
            ("pilot", 0),
            ("marine", 80)
        ]
    );
    let special = &r.unit("special").unwrap().classes;
    assert_eq!(special["all"], "all_inf_wookiee");
    assert_eq!(special["imp"], "imp_inf_dark_trooper");
    assert_eq!(special.len(), 4);
    let bonuses: Vec<(&str, &str, i32, i32)> =
        r.bonuses.iter().map(|b| (b.id.as_str(), b.effect.as_str(), b.research_cost, b.apply_cost)).collect();
    assert_eq!(
        bonuses,
        [
            ("adrenaline", "energy_boost", 100, 20),
            ("supply_cache", "supplies", 100, 20),
            ("reinforcement", "garrison", 100, 20),
            ("defense_grid", "autoturrets", 100, 40),
            ("bacta_refinery", "bacta_tanks", 100, 40),
            ("advanced_armor", "combat_shielding", 100, 40),
            ("espionage", "sabotage", 100, 60),
            ("blaster_amplification", "advanced_blasters", 100, 60),
            ("leadership", "leader", 100, 80),
        ]
    );
    let hints =
        |id: &str| r.bonus(id).unwrap().hints.iter().map(|(p, w)| format!("{p} {w}")).collect::<Vec<_>>().join(", ");
    assert_eq!(hints("adrenaline"), "ctf$ 3, ^dea 1, ^pol 1, ^spa 1, ^tan 1, .* 2");
    assert_eq!(hints("supply_cache"), "^tan 2, ^pol 2, ^dea 2, ^kam 2, ^mus 2, ^nab 2, .* 1");
    assert_eq!(hints("reinforcement"), "con$ 3, .* 0");
    assert_eq!(hints("defense_grid"), "con$ 3, ^dea 2, ^pol 2, ^spa 2, ^tan 2, .* 1");
    assert_eq!(hints("bacta_refinery"), "^spa 1, con$ 3, .* 2");
    assert_eq!(hints("advanced_armor"), "^spa 2, .* 3");
    assert_eq!(hints("espionage"), "^spa 3, ^geo 2, ^hot 2, ^kas 2, ^uta 2, ^fel 1, ^end 1, ^nab 1, ^yav 1, .* 0");
    assert_eq!(hints("blaster_amplification"), "^spa 2, .* 3");
    assert_eq!(hints("leadership"), "^spa 0, con$ 3, .* 2");
    assert_eq!(r.bonus_slots, 3);
    assert!(r.bonuses_start_researched);
    assert_eq!(r.fleet_costs, (0..=13).map(|n| n * 100).collect::<Vec<_>>());

    // Section 9: AI tuning.
    assert_eq!(
        r.ai,
        AiTuning { turncount: 5.0, fleetscore: 15.0, enemyvaluescale: 0.5, threatscale: 0.5, aggression: 1.0 }
    );

    // The rules survive a JSON round trip.
    let json = serde_json::to_string(&r).unwrap();
    assert_eq!(serde_json::from_str::<Rules>(&json).unwrap(), r);
}
