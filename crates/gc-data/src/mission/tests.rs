//! Mission loader tests. The real-data tests run `tat2g_con` and every
//! `*_con` mission of the install; they are skipped when no install is
//! found.

use std::collections::BTreeSet;

use swbf_assets::script::lua50::{Constant, Function, Instr, OpCode};

use super::run::{Recording, called_globals};
use super::*;

fn function(constants: &[&str], code: &[Instr], protos: Vec<Function>) -> Function {
    Function {
        source: None,
        line_defined: 0,
        nups: 0,
        num_params: 0,
        is_vararg: 0,
        max_stack: 8,
        line_info: vec![],
        locvars: vec![],
        upvalue_names: vec![],
        constants: constants.iter().map(|s| Constant::String(s.as_bytes().to_vec())).collect(),
        protos,
        code: code.iter().map(|i| i.encode()).collect(),
    }
}

fn abc(op: OpCode, a: u32, b: u32, c: u32) -> Instr {
    Instr { op, a, b, c }
}

fn names(f: &Function) -> Vec<String> {
    let mut out = BTreeSet::new();
    called_globals(f, &mut out);
    out.into_iter().collect()
}

#[test]
fn called_globals_follow_registers() {
    use OpCode::*;
    let mut inner = function(&[], &[abc(Return, 0, 1, 0)], vec![]);
    inner.nups = 1;
    let f = function(
        &["Called", "Data", "AsArgument", "WithClosure", "Method", "New"],
        &[
            // Called(Data) -- Data is an argument, Called is called.
            Instr::abx(GetGlobal, 0, 0),
            Instr::abx(GetGlobal, 1, 1),
            abc(Call, 0, 2, 1),
            // print(AsArgument): R0 = some local, AsArgument in R1 consumed by the call at R0.
            abc(Move, 0, 3, 0),
            Instr::abx(GetGlobal, 1, 2),
            abc(Call, 0, 2, 1),
            // WithClosure(function() ... end): the pseudo MOVE 0 0 is skipped.
            Instr::abx(GetGlobal, 0, 3),
            Instr::abx(Closure, 1, 0),
            abc(Move, 0, 0, 0),
            abc(Call, 0, 2, 1),
            // Method:New() -- SELF replaces the register: not a call of `Method`.
            Instr::abx(GetGlobal, 0, 4),
            abc(SelfOp, 0, 0, 256 + 5),
            abc(Call, 0, 2, 1),
            abc(Return, 0, 1, 0),
        ],
        vec![inner],
    );
    assert_eq!(names(&f), ["Called", "WithClosure"]);
}

#[test]
fn data_file_parsing() {
    let d = DataFile::parse("sound\\tat.lvl;tat2gcw", &[], Phase::Init);
    assert_eq!((d.path.as_str(), d.kind, d.addon), ("sound/tat.lvl", DataKind::Sound, false));
    assert_eq!(d.sublevels, ["tat2gcw"]);
    let d = DataFile::parse("dc:TAT\\tat2.lvl;tat2_con", &["extra".into()], Phase::Init);
    assert_eq!((d.path.as_str(), d.kind, d.addon), ("tat/tat2.lvl", DataKind::World, true));
    assert_eq!(d.sublevels, ["tat2_con", "extra"]);
    let d = DataFile::parse("SIDE\\imp.lvl", &["imp_inf_rifleman".into()], Phase::Init);
    assert_eq!(d.kind, DataKind::Side);
    assert!(d.has_sublevel("IMP_INF_RIFLEMAN"));
    assert_eq!(DataFile::parse("ingame.lvl", &[], Phase::Init).kind, DataKind::Common);
}

#[test]
fn arg_display_and_json() {
    let t = Arg::Table(vec![
        (Arg::Number(1.0), Arg::Str("a".into())),
        (Arg::Number(2.0), Arg::Number(0.25)),
        (Arg::Str("team".into()), Arg::Number(2.0)),
        (Arg::Str("two words".into()), Arg::Bool(true)),
    ]);
    assert_eq!(t.to_string(), r#"{ "a", 0.25, team = 2, ["two words"] = true }"#);
    let seq = Arg::Table(vec![(Arg::Number(1.0), Arg::Nil), (Arg::Number(2.0), Arg::Function)]);
    assert_eq!(serde_json::to_string(&seq).unwrap(), r#"[null,"<function>"]"#);
    let map = Arg::Table(vec![(Arg::Str("k".into()), Arg::Number(1.0))]);
    assert_eq!(serde_json::to_string(&map).unwrap(), r#"{"k":1.0}"#);
    assert_eq!(Arg::Str("false".into()).as_flag(), Some(false));
    assert_eq!(Arg::Number(2.5).as_int(), None);
}

fn call(name: &str, args: Vec<Arg>, phase: Phase) -> EngineCall {
    EngineCall { name: name.into(), args, phase, result: None }
}

fn n(v: f32) -> Arg {
    Arg::Number(v)
}

fn s(v: &str) -> Arg {
    Arg::Str(v.into())
}

#[test]
fn interpretation() {
    let i = Phase::Init;
    let mut goal = call("AddAIGoal", vec![n(1.0), s("Conquest"), n(100.0)], Phase::PostLoad);
    goal.result = Some(n(7.0));
    let calls = vec![
        call("ReadDataFile", vec![s("SIDE\\imp.lvl"), s("imp_inf_rifleman"), s("imp_hero_bobafett")], i),
        call("ReadDataFile", vec![s("TAT\\tat2.lvl"), s("tat2_con")], i),
        call("SetTeamName", vec![n(1.0), s("imp")], i),
        call("SetUnitCount", vec![n(1.0), n(28.0)], i),
        call("SetReinforcementCount", vec![n(1.0), n(150.0)], i),
        call("AddUnitClass", vec![n(1.0), s("imp_inf_rifleman"), n(9.0), n(25.0)], i),
        call("AddHeroClass", vec![s("imp_hero_bobafett")], i),
        call("SetTeamAsFriend", vec![n(3.0), n(1.0)], i),
        call("SetAttackingTeam", vec![n(1.0)], i),
        call("SetSpawnDelay", vec![n(10.0), n(0.25)], i),
        call("SetDenseEnvironment", vec![s("false")], i),
        call("DisableBarriers", vec![s("b1")], i),
        call("DisableBarriers", vec![s("b2")], i),
        call("EnableBarriers", vec![s("b1")], i),
        call("BlockPlanningGraphArcs", vec![n(4.0)], i),
        call("AddAIGoal", vec![n(2.0), s("Conquest"), n(100.0)], Phase::PostLoad),
        goal,
        call("DeleteAIGoal", vec![n(7.0)], Phase::PostLoad),
        call("AISnipeSuitabilityDist", vec![n(30.0)], i),
        call("SetUnitCount", vec![s("bad")], i),
    ];
    let setup_teams = vec![Arg::Table(vec![(
        s("imp"),
        Arg::Table(vec![
            (s("team"), n(1.0)),
            (s("soldier"), Arg::Table(vec![(n(1.0), s("imp_inf_rifleman")), (n(2.0), n(9.0)), (n(3.0), n(25.0))])),
        ]),
    )])];
    let rec = Recording {
        calls,
        objectives: vec![ObjectiveSetup {
            class: Some("ObjectiveConquest".into()),
            fields: BTreeMap::from([("defaultBleedRate".to_owned(), n(0.5))]),
            command_posts: vec!["cp1".into(), "cp2".into()],
            bleed_thresholds: vec![],
        }],
        command_post_fields: HashMap::new(),
        setup_teams,
        printed: vec![],
    };
    let m = interpret("test", rec);
    assert_eq!(m.world().map(|w| w.path.as_str()), Some("tat/tat2.lvl"));
    assert_eq!(m.world_layers(), ["tat2_con"]);
    let t1 = m.team(1).unwrap();
    assert_eq!((t1.name.as_deref(), t1.side.as_deref()), (Some("imp"), Some("imp")));
    assert_eq!((t1.unit_count, t1.reinforcements), (Some(28), Some(150)));
    assert_eq!(
        t1.classes,
        [UnitClass {
            class: "imp_inf_rifleman".into(),
            min: 9,
            max: Some(25),
            role: Some("soldier".into()),
            lvl: Some("side/imp.lvl".into()),
        }]
    );
    assert_eq!(t1.hero.as_deref(), Some("imp_hero_bobafett"));
    assert_eq!(t1.hero_lvl.as_deref(), Some("side/imp.lvl"));
    assert_eq!(m.team(3).unwrap().friends, [1]);
    assert_eq!(m.attacking_team, Some(1));
    assert_eq!(m.spawn_delay, Some((10.0, 0.25)));
    assert_eq!(m.ai.dense_environment, Some(false));
    assert_eq!(m.ai.disabled_barriers, ["b2"]);
    assert_eq!(m.ai.blocked_arcs, ["4"]);
    // The goal returned as handle 7 was deleted again.
    assert_eq!(m.ai.goals.len(), 1);
    assert_eq!(m.ai.goals[0].team, Some(2));
    assert!(m.ai.settings.iter().any(|c| c.name == "AISnipeSuitabilityDist"));
    assert_eq!(m.conquest().unwrap().field("defaultBleedRate"), Some(&n(0.5)));
    let cps: Vec<&str> = m.command_posts.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(cps, ["cp1", "cp2"]);
    assert_eq!(m.warnings.len(), 1, "{:?}", m.warnings);
}

/// A UCFB file whose top level holds `lvl_` chunks named `names`.
fn lvl_file(names: &[&str]) -> Vec<u8> {
    let mut body = Vec::new();
    for name in names {
        body.extend_from_slice(b"lvl_");
        body.extend_from_slice(&9u32.to_le_bytes());
        body.extend_from_slice(&ucfb::fnv1a(name).to_le_bytes());
        body.extend_from_slice(&[0, 0, 0, 0, 0xaa, 0, 0, 0]); // size field, 1 payload byte, padding
    }
    body.extend_from_slice(b"NAME");
    body.extend_from_slice(&2u32.to_le_bytes());
    body.extend_from_slice(b"x\0\0\0");
    let mut file = b"ucfb".to_vec();
    file.extend_from_slice(&(body.len() as u32).to_le_bytes());
    file.extend_from_slice(&body);
    file
}

#[test]
fn sublevel_scan_and_verify() {
    let dir = std::env::temp_dir().join(format!("gc-data-mission-test-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("Side")).unwrap();
    std::fs::write(dir.join("Side").join("imp.lvl"), lvl_file(&["imp_inf_rifleman", "imp_hero_bobafett"])).unwrap();
    std::fs::write(dir.join("broken.lvl"), b"ucfb\xff\x00\x00\x00lvl_\xff\xff\x00\x00").unwrap();
    let hashes = files::sublevel_hashes(&dir.join("Side").join("imp.lvl")).unwrap();
    assert_eq!(hashes, [ucfb::fnv1a("imp_inf_rifleman"), ucfb::fnv1a("imp_hero_bobafett")]);
    assert!(files::sublevel_hashes(&dir.join("broken.lvl")).is_err());

    let mut m = interpret(
        "t",
        Recording {
            calls: vec![
                call(
                    "ReadDataFile",
                    vec![s("SIDE\\imp.lvl"), s("IMP_inf_rifleman"), s("imp_inf_missing")],
                    Phase::Init,
                ),
                call("ReadDataFile", vec![s("nothere.lvl")], Phase::Init),
                call("ReadDataFile", vec![s("broken.lvl"), s("x")], Phase::Init),
            ],
            objectives: vec![],
            command_post_fields: HashMap::new(),
            setup_teams: vec![],
            printed: vec![],
        },
    );
    let checks = verify_data_files(&dir, &m);
    assert_eq!(checks[0].missing_sublevels, ["imp_inf_missing"]);
    assert!(checks[0].resolved.is_some() && checks[0].error.is_none());
    assert!(checks[1].resolved.is_none() && !checks[1].ok());
    assert!(checks[2].error.is_some());
    m.data_files[0].sublevels.pop();
    assert!(verify_data_files(&dir, &m)[0].ok());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn bad_mission_lvl() {
    assert!(matches!(MissionLvl::from_bytes(b"not ucfb"), Err(Error::Ucfb(_))));
    let empty = [b"ucfb".as_slice(), &0u32.to_le_bytes()].concat();
    let lvl = MissionLvl::from_bytes(&empty).unwrap();
    assert!(lvl.missions().is_empty());
    assert!(matches!(lvl.run("tat2g_con"), Err(Error::MissingScript(_))));
}

fn install_lvl_dir() -> Option<PathBuf> {
    swbf_assets::install::find().map(|r| swbf_assets::install::lvl_dir(&r))
}

#[test]
fn tat2g_con_from_install() {
    let Some(dir) = install_lvl_dir() else {
        eprintln!("no install found; skipping");
        return;
    };
    let m = load_mission(&dir, "tat2g_con").unwrap();
    assert_eq!(m.world().unwrap().path, "tat/tat2.lvl");
    assert_eq!(m.world_layers(), ["tat2_con"]);
    assert_eq!(m.attacking_team, Some(1));
    let imp = m.team(1).unwrap();
    assert_eq!((imp.name.as_deref(), imp.unit_count, imp.reinforcements), (Some("imp"), Some(28), Some(150)));
    assert_eq!(imp.classes.len(), 6);
    assert_eq!(imp.classes[0].class, "imp_inf_rifleman");
    assert_eq!((imp.classes[0].min, imp.classes[0].max), (9, Some(25)));
    assert_eq!(imp.hero.as_deref(), Some("imp_hero_bobafett"));
    let all = m.team(2).unwrap();
    assert_eq!(all.hero.as_deref(), Some("all_hero_hansolo_tat"));
    assert!(all.classes.iter().all(|c| c.lvl.as_deref() == Some("side/all.lvl") && c.role.is_some()));
    let locals = m.team(3).unwrap();
    assert_eq!(locals.classes[0].class, "tat_inf_jawa");
    assert_eq!(locals.friends, [1, 2]);
    let con = m.conquest().unwrap();
    assert_eq!(con.field("defaultBleedRate").and_then(Arg::as_f32), Some(1.0 / 3.0));
    assert_eq!(con.field("defeatTimerSeconds").and_then(Arg::as_int), Some(20));
    assert_eq!(con.field("multiplayerRules"), Some(&Arg::Bool(true)));
    let cps: Vec<&str> = m.command_posts.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(cps, ["cp1", "cp2", "cp3", "cp6", "cp7", "cp8"]);
    assert_eq!(m.spawn_delay, Some((10.0, 0.25)));
    assert_eq!(m.ai.dense_environment, Some(false));
    assert!(m.warnings.is_empty(), "{:?}", m.warnings);
    assert!(verify_data_files(&dir, &m).iter().all(DataFileCheck::ok));
}

#[test]
fn every_conquest_mission_from_install() {
    let Some(dir) = install_lvl_dir() else {
        eprintln!("no install found; skipping");
        return;
    };
    let lvl = MissionLvl::open(&dir).unwrap();
    let names: Vec<&String> = lvl.missions().iter().filter(|m| m.ends_with("_con")).collect();
    assert!(names.len() >= 30, "{} conquest missions", names.len());
    for name in names {
        let m = lvl.run(name).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(m.world().is_some(), "{name}: no world");
        assert!(m.team(1).is_some_and(|t| !t.classes.is_empty()), "{name}: team 1");
        assert!(m.team(2).is_some_and(|t| !t.classes.is_empty()), "{name}: team 2");
        assert!(m.conquest().is_some_and(|c| !c.command_posts.is_empty()), "{name}: conquest");
        assert!(m.warnings.is_empty(), "{name}: {:?}", m.warnings);
        for c in verify_data_files(&dir, &m) {
            assert!(c.ok(), "{name}: {c:?}");
        }
    }
}
