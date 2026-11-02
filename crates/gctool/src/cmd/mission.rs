//! `gctool mission`: run a mission script from `mission.lvl` (see
//! `gc_data::mission`) and print what it sets up: data files and world
//! layers, teams and unit classes, objectives and command posts, AI and map
//! settings.
//!
//! `--all` runs every mission whose name ends with the given suffix
//! (`_con` by default), checks each against the install like `--verify`,
//! prints one line per mission and fails if any did not load cleanly.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use gc_data::mission::{self, MissionLvl, MissionSetup};

#[derive(clap::Args)]
pub struct Args {
    /// Mission script name, e.g. `tat2g_con`.
    pub name: Option<String>,
    /// The `_lvl_pc` folder [default: the install's _lvl_pc].
    #[arg(long)]
    pub lvl_dir: Option<PathBuf>,
    /// Print the setup as JSON.
    #[arg(long)]
    pub json: bool,
    /// Also print every engine call the scripts made.
    #[arg(long)]
    pub calls: bool,
    /// Check that every data file exists and holds the requested sub-levels.
    #[arg(long)]
    pub verify: bool,
    /// List the mission scripts in mission.lvl.
    #[arg(long)]
    pub list: bool,
    /// Run every mission whose name ends with this suffix and report.
    #[arg(long, num_args = 0..=1, default_missing_value = "_con")]
    pub all: Option<String>,
}

pub fn run(a: Args) -> Result<()> {
    let dir = crate::input_or_install(a.lvl_dir.clone())?;
    let lvl = MissionLvl::open(&dir).with_context(|| format!("reading {}", dir.join("mission.lvl").display()))?;
    if a.list {
        for m in lvl.missions() {
            println!("{m}");
        }
        return Ok(());
    }
    if let Some(suffix) = &a.all {
        return sweep(&lvl, &dir, suffix);
    }
    let Some(name) = a.name.as_deref() else { bail!("give a mission name (see --list), or --all") };
    let mut setup = lvl.run(name).with_context(|| format!("running mission {name}"))?;
    if a.json {
        #[derive(serde::Serialize)]
        struct Out<'a> {
            #[serde(flatten)]
            setup: &'a MissionSetup,
            #[serde(skip_serializing_if = "Option::is_none")]
            data_file_checks: Option<Vec<mission::DataFileCheck>>,
        }
        let data_file_checks = a.verify.then(|| mission::verify_data_files(&dir, &setup));
        if !a.calls {
            setup.calls.clear();
        }
        println!("{}", serde_json::to_string_pretty(&Out { setup: &setup, data_file_checks })?);
        return Ok(());
    }
    print_setup(&setup);
    if a.verify {
        println!("\nverify:");
        for c in mission::verify_data_files(&dir, &setup) {
            let status = if c.ok() { "ok".to_owned() } else { problems(&c) };
            println!("  {:<24} {status}", c.path);
        }
    }
    if a.calls {
        println!("\ncalls ({}):", setup.calls.len());
        for c in &setup.calls {
            println!("  [{:?}] {c}", c.phase);
        }
    }
    Ok(())
}

fn problems(c: &mission::DataFileCheck) -> String {
    let mut p = Vec::new();
    if let Some(e) = &c.error {
        p.push(e.clone());
    }
    if !c.missing_sublevels.is_empty() {
        p.push(format!("missing sub-levels {}", c.missing_sublevels.join(", ")));
    }
    p.join("; ")
}

fn opt<T: std::fmt::Display>(v: &Option<T>) -> String {
    v.as_ref().map_or_else(|| "-".to_owned(), T::to_string)
}

fn print_setup(s: &MissionSetup) {
    println!("mission {}", s.name);
    if let Some(w) = s.world() {
        println!("world: {} layers [{}]", w.path, w.sublevels.join(", "));
    }
    println!("\ndata files:");
    for d in &s.data_files {
        let subs = if d.sublevels.is_empty() { String::new() } else { format!(": {}", d.sublevels.join(", ")) };
        println!("  {:<7} {}{subs}", format!("{:?}", d.kind).to_lowercase(), d.path);
    }
    println!("\nteams (attacking: {}):", opt(&s.attacking_team));
    for t in &s.teams {
        println!(
            "  team {} {} side {} units {} reinforcements {} friends {:?}",
            t.team,
            opt(&t.name),
            opt(&t.side),
            opt(&t.unit_count),
            opt(&t.reinforcements),
            t.friends
        );
        for u in &t.classes {
            println!("    {:<26} {:<9} min {:<2} max {:<3} {}", u.class, opt(&u.role), u.min, opt(&u.max), opt(&u.lvl));
        }
        if let Some(h) = &t.hero {
            println!("    {h:<26} hero                    {}", opt(&t.hero_lvl));
        }
    }
    println!("\nobjectives:");
    for (i, o) in s.objectives.iter().enumerate() {
        println!("  [{i}] {}", opt(&o.class));
        for (k, v) in &o.fields {
            println!("      {k} = {v}");
        }
        for b in &o.bleed_thresholds {
            println!("      bleed threshold team {} posts {} rate {}", b.team, b.threshold, b.rate);
        }
    }
    let cps: Vec<&str> = s.command_posts.iter().map(|c| c.name.as_str()).collect();
    println!("command posts: {}", cps.join(" "));
    println!("\nai:");
    for g in &s.ai.goals {
        println!("  goal team {} {} weight {} [{:?}]", opt(&g.team), g.goal, opt(&g.weight), g.phase);
    }
    println!("  dense environment: {}", opt(&s.ai.dense_environment));
    if !s.ai.disabled_barriers.is_empty() {
        println!("  disabled barriers: {}", s.ai.disabled_barriers.join(" "));
    }
    if !s.ai.blocked_arcs.is_empty() {
        println!("  blocked arcs: {}", s.ai.blocked_arcs.join(" "));
    }
    for c in &s.ai.settings {
        println!("  {c}");
    }
    println!("\nmap:");
    if let Some((a, b)) = s.spawn_delay {
        println!("  spawn delay: {a} {b}");
    }
    println!(
        "  fly height: max {} player max {} min {}",
        opt(&s.max_fly_height),
        opt(&s.max_player_fly_height),
        opt(&s.min_fly_height)
    );
    if !s.death_regions.is_empty() {
        println!("  death regions: {}", s.death_regions.join(" "));
    }
    for p in &s.properties {
        println!("  property {}.{} = {}", p.object, p.property, p.value);
    }
    println!("  camera shots: {}", s.camera_shots.len());
    let pools: Vec<String> = s.memory_pools.iter().map(|(p, n)| format!("{p}={n}")).collect();
    println!("  memory pools: {}", pools.join(" "));
    println!("\naudio: {} streams, {} music cues", s.audio.streams.len(), s.audio.music.len());
    for line in &s.printed {
        println!("printed: {line}");
    }
    for w in &s.warnings {
        println!("warning: {w}");
    }
}

/// Run every mission ending in `suffix`; one line each, error if any fails.
fn sweep(lvl: &MissionLvl, dir: &Path, suffix: &str) -> Result<()> {
    let names: Vec<&String> = lvl.missions().iter().filter(|m| m.ends_with(suffix)).collect();
    let mut failed = Vec::new();
    for name in &names {
        let issues = match lvl.run(name) {
            Err(e) => vec![format!("{e:#}")],
            Ok(s) => {
                let mut issues: Vec<String> = mission::verify_data_files(dir, &s)
                    .iter()
                    .filter(|c| !c.ok())
                    .map(|c| format!("{}: {}", c.path, problems(c)))
                    .collect();
                issues.extend(s.warnings.iter().cloned());
                if s.world().is_none() {
                    issues.push("no world file".into());
                }
                let classes: usize = s.teams.iter().map(|t| t.classes.len()).sum();
                let cps = s.command_posts.len();
                if issues.is_empty() {
                    println!(
                        "ok    {name:<14} world {:<14} layers [{}] teams {} classes {classes} cps {cps} calls {}",
                        s.world().map_or("-", |w| w.path.as_str()),
                        s.world_layers().join(","),
                        s.teams.len(),
                        s.calls.len()
                    );
                }
                issues
            }
        };
        if !issues.is_empty() {
            println!("FAIL  {name:<14} {}", issues.join("; "));
            failed.push(name.as_str());
        }
    }
    println!(
        "{} missions ending in {suffix:?}: {} ok, {} failed",
        names.len(),
        names.len() - failed.len(),
        failed.len()
    );
    if !failed.is_empty() {
        bail!("{} missions failed: {}", failed.len(), failed.join(" "));
    }
    Ok(())
}
