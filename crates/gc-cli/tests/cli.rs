//! End-to-end tests of the `gc` binary: scripted games, save and load, and
//! an AI-only game. Most use the hand-transcribed rules fixture of `gc-core`
//! (`--rules`), so they run without the game; the ones that read the
//! install skip when it is missing.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../gc-core/tests/fixtures/rules.json")
}

fn tmp(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(name)
}

/// Runs `gc` with `args`, feeding `stdin`. Colour is off (`NO_COLOR`).
fn gc(args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_gc"))
        .args(args)
        .env("NO_COLOR", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start gc");
    child.stdin.take().expect("stdin").write_all(stdin.as_bytes()).expect("write stdin");
    child.wait_with_output().expect("wait for gc")
}

/// `gc` with the fixture rules.
fn gc_fixture(args: &[&str], stdin: &str) -> Output {
    let rules = fixture();
    let mut all = vec!["--rules", rules.to_str().expect("utf-8 path")];
    all.extend_from_slice(args);
    gc(&all, stdin)
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn assert_ok(o: &Output) -> String {
    let out = stdout(o);
    assert!(o.status.success(), "gc failed: {}\n--- stdout ---\n{out}", stderr(o));
    out
}

/// Whether the player's install is there (the same places `gc` looks).
fn install_present() -> bool {
    let default = r"C:\Program Files (x86)\Steam\steamapps\common\Star Wars Battlefront II Classic";
    std::env::var_os("SWBF2_DIR")
        .map(PathBuf::from)
        .into_iter()
        .chain([PathBuf::from(default)])
        .any(|root| root.join("GameData/data/_lvl_pc/shell.lvl").is_file())
}

const HOTSEAT: [&str; 13] = [
    "new",
    "--era",
    "cw",
    "--layout",
    "fixed",
    "--victory",
    "turns:5",
    "--hotseat",
    "--seed",
    "3",
    "--no-color",
    "--max-turns",
    "40",
];

/// A whole hot-seat game to the turn limit, with purchases, a refused move,
/// a space battle reported by hand that chains into an auto-resolved
/// ground battle with bonus cards.
const FULL_GAME: &str = "\
# Republic, turn 1
build kam
slot leadership 1
move sta
move tat
end
# CIS, turn 2: attack Tatooine
build geo
slot reinf 1
move geo tat
fight
play 1
skip
skip
win
fight
play 1
play leadership
auto
end
# Republic, turn 3
buy marine
units
end
end
end
end
end
end
end
end
end
";

#[test]
fn full_scripted_game_reaches_game_over() {
    let script = tmp("full_game.txt");
    std::fs::write(&script, FULL_GAME).expect("write script");
    let mut args = HOTSEAT.to_vec();
    args.extend(["--script", script.to_str().expect("utf-8 path")]);
    let out = assert_ok(&gc_fixture(&args, ""));

    for expected in [
        "rep built a fleet at Kamino (kam) for 0 cr",
        "error: \"sta\" is ambiguous: star12, star13",
        "BATTLE at Tatooine (tat): cis attacks rep, space battle.",
        "error: the card in slot 1 has weight 0 for this mission",
        "cis won the space battle at Tatooine (tat), attacking (reported)",
        "rep fleet destroyed at Tatooine (tat)",
        "mission tat2c_con",
        "cis played reinforcement (weight 3)",
        "rep played leadership (weight 3)",
        "Auto-resolve odds: cis wins",
        "rep bought marine for 80 cr",
        "Turn 10 |",
        "GAME OVER: ",
    ] {
        assert!(out.contains(expected), "missing {expected:?} in:\n{out}");
    }
    // Every line fits an 80-column terminal.
    for line in out.lines() {
        assert!(line.len() <= 80, "line too long ({}): {line}", line.len());
    }

    // The same seed and script give the same game.
    let again = assert_ok(&gc_fixture(&args, ""));
    assert_eq!(out, again);
}

#[test]
fn save_and_load_continue_identically() {
    let part1 = "build kam\nmove tat\nend\nbuild geo\nmove geo tat\nfight\nwin\n";
    let part2 = "fight\nauto\nend\nbuy marine\nend\n";
    let straight = tmp("straight.json");
    let mid = tmp("mid.json");
    let resumed = tmp("resumed.json");
    let mut args = HOTSEAT.to_vec();
    args.push("--strict");

    // One sitting.
    let script = format!("{part1}{part2}save {}\nquit\n", straight.display());
    assert_ok(&gc_fixture(&args, &script));

    // Save in the middle of the battle, then load and finish.
    let script = format!("{part1}save {}\nquit\n", mid.display());
    let out = assert_ok(&gc_fixture(&args, &script));
    assert!(out.contains("Saved to "), "{out}");
    let mid_path = mid.to_str().expect("utf-8 path");
    let script = format!("{part2}save {}\nquit\n", resumed.display());
    let out = assert_ok(&gc_fixture(&["load", mid_path, "--strict", "--no-color"], &script));
    assert!(out.contains("Loaded "), "{out}");
    assert!(out.contains("BATTLE at Tatooine (tat): cis attacks rep, ground battle."), "{out}");

    let a = std::fs::read_to_string(&straight).expect("straight save");
    let b = std::fs::read_to_string(&resumed).expect("resumed save");
    assert_eq!(a, b, "a loaded game must continue exactly like the original");
    let state: gc_core::GameState = serde_json::from_str(&a).expect("save is a GameState");
    assert_eq!(state.turn, 4);
}

/// An AI attack stops for the human defender's card and battle result.
#[test]
fn ai_attack_waits_for_the_human_defender() {
    // Hot seat up to CIS's attack on Tatooine, then hand CIS to the AI.
    let pending = tmp("ai_attack.json");
    let script = format!(
        "build kam\nslot leadership 1\nmove tat\nend\nbuild geo\nmove geo tat\nsave {}\nquit\n",
        pending.display()
    );
    let mut args = HOTSEAT.to_vec();
    args.push("--strict");
    assert_ok(&gc_fixture(&args, &script));
    let text = std::fs::read_to_string(&pending).expect("save");
    let mut state: gc_core::GameState = serde_json::from_str(&text).expect("save is a GameState");
    state.controllers = [gc_core::Controller::Human, gc_core::Controller::Ai];
    match &mut state.phase {
        gc_core::Phase::BattlePending { undo, .. } => *undo = None,
        other => panic!("expected a pending battle, got {other:?}"),
    }
    std::fs::write(&pending, serde_json::to_string(&state).expect("serialize")).expect("write save");

    let path = pending.to_str().expect("utf-8 path");
    let out = assert_ok(&gc_fixture(&["load", path, "--strict", "--no-color"], "skip\nlose\nplay 1\nauto\nquit\n"));
    for expected in [
        "[AI] cis attacks rep at Tatooine (tat): space battle",
        "Republic (rep) (defender) may play one bonus card:",
        "rep defending> skip",
        "Report the result: win (rep wins), lose (cis wins), or auto.",
        "rep defending> lose",
        "cis won the space battle at Tatooine (tat), attacking (reported)",
        "[AI] cis attacks rep at Tatooine (tat): ground battle, mission tat2c_con",
        "rep played leadership (weight 3)",
        "Turn 3 | Republic (rep) to act (human)",
    ] {
        assert!(out.contains(expected), "missing {expected:?} in:\n{out}");
    }
}

#[test]
fn ai_vs_ai_runs_to_completion() {
    let o = gc_fixture(&["new", "--era", "cw", "--victory", "turns:5", "--ai-vs-ai", "--seed", "11", "--no-color"], "");
    let out = assert_ok(&o);
    assert!(out.contains("GAME OVER: "), "{out}");
    // A prompt is a line starting with a team code, e.g. "rep> " or "rep defending> "
    // (AI move lines such as "tat -> geo" also contain "> ").
    let prompt = out
        .lines()
        .find(|l| l.split_once("> ").is_some_and(|(head, _)| !head.contains(' ') || head.ends_with(" defending")));
    assert!(prompt.is_none(), "an AI-only game asks nothing, but printed {prompt:?}:\n{out}");
}

#[test]
fn strict_mode_fails_on_a_refused_command() {
    let o = gc_fixture(&["new", "--scenario", "rep", "--seed", "1", "--strict"], "buy lightsaber\n");
    assert!(!o.status.success());
    assert!(stdout(&o).contains("error: unknown unit \"lightsaber\""), "{}", stdout(&o));
    assert!(stderr(&o).contains("refused"), "{}", stderr(&o));
}

#[test]
fn menu_starts_a_scenario() {
    let out = assert_ok(&gc_fixture(&["--seed", "5"], "0\n4\nstatus\nquit\n"));
    assert!(out.contains("Galactic Conquest"), "{out}");
    assert!(out.contains("error: type a number from 1 to 9"), "{out}");
    assert!(out.contains("Imperial campaign (imp)"), "{out}");
    assert!(out.contains("Turn 1 | Empire (imp) to act (human)"), "{out}");
}

#[test]
fn custom_menu_and_bad_save() {
    let out = assert_ok(&gc_fixture(&["--seed", "5"], "7\ngcw\nfixed\nturns:3\nturns:8\nhuman\nquit\n"));
    assert!(out.contains("custom turn limit 3"), "{out}");
    assert!(out.contains("Galactic Civil War, custom"), "{out}");

    let bad = tmp("not_a_save.json");
    std::fs::write(&bad, "{\"hello\": 1}").expect("write");
    let o = gc_fixture(&["load", bad.to_str().expect("utf-8 path")], "");
    assert!(!o.status.success());
    assert!(stderr(&o).contains("is not a Galactic Conquest save"), "{}", stderr(&o));
}

/// A few turns of the Republic and Imperial campaigns with the real rules.
#[test]
fn real_install_rep_and_imp() {
    if !install_present() {
        eprintln!("skipped: no Battlefront II install (set SWBF2_DIR)");
        return;
    }
    let rep = assert_ok(&gc(
        &["new", "--scenario", "rep", "--seed", "7", "--no-color"],
        "units\nbuy marine\nfleets\nend\nend\nmap\nquit\n",
    ));
    assert!(rep.contains("Turn 1 | Republic (rep) to act (human) | Clone Wars, rep"), "{rep}");
    assert!(rep.contains("rep bought marine for 80 cr"), "{rep}");
    assert!(rep.contains("Turn 3 | Republic (rep) to act"), "{rep}");

    let imp = assert_ok(&gc(&["new", "--scenario", "imp", "--seed", "7", "--no-color"], "slot armor 2\nend\nquit\n"));
    assert!(imp.contains("Turn 1 | Empire (imp) to act (human) | Galactic Civil War, imp"), "{imp}");
    assert!(imp.contains("imp put advanced_armor in slot 2 for 40 cr"), "{imp}");
}
