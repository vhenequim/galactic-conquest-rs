//! `gctool odf`: game object classes (`entc`/`wpnc`/`ordc`/`expc`) with
//! their property names and inheritance.
//!
//! Files load in the order given and the first copy of a class wins, as in
//! the game: give `ingame.lvl` before the side files so the `com_*` base
//! classes resolve. Paths that do not exist are also tried relative to the
//! install's `_lvl_pc` folder, so `gctool odf ingame.lvl side/imp.lvl` works
//! from anywhere.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use swbf_assets::odf::{self, OdfDb, OdfKind, Resolved, names, views::WeaponPath};

#[derive(clap::Args)]
pub struct Args {
    /// .lvl files or folders, loaded in order [default: the install's _lvl_pc].
    pub inputs: Vec<PathBuf>,
    /// Print this class with every property it inherits (repeatable; a
    /// trailing `*` matches a prefix). With --check: also report coverage
    /// over these classes and the weapons, ordnance and explosions they use.
    #[arg(long)]
    pub class: Vec<String>,
    /// With --class: print each class of the chain with only its own properties.
    #[arg(long)]
    pub tree: bool,
    /// With --class: print the typed soldier / weapon / ordnance / explosion view.
    #[arg(long)]
    pub typed: bool,
    /// List every class: kind, name, base.
    #[arg(long)]
    pub list: bool,
    /// Verify: decode and resolve every class, report coverage of the name
    /// dictionary and the most frequent unnamed hashes; fails on any error.
    #[arg(long)]
    pub check: bool,
    /// With --check: how many unnamed hashes to list.
    #[arg(long, default_value_t = 20)]
    pub unknown: usize,
}

pub fn run(a: Args) -> Result<()> {
    let files = input_files(&a.inputs)?;
    let mut db = OdfDb::new();
    let mut problems = Vec::new();
    let mut files_with_classes = 0;
    let mut decoded = 0;
    for path in &files {
        let bytes = crate::read_file(path)?;
        let label = path.display().to_string();
        match db.load(&label, &bytes) {
            Ok(r) => {
                decoded += r.classes;
                files_with_classes += usize::from(r.classes > 0);
                problems.extend(r.problems.into_iter().map(|p| format!("{label}: {p}")));
            }
            Err(e) => problems.push(format!("{label}: {e}")),
        }
    }
    eprintln!(
        "{} files ({} with classes), {decoded} class chunks, {} distinct classes, {} conflicting copies",
        files.len(),
        files_with_classes,
        db.len(),
        db.conflicts().len()
    );
    for p in &problems {
        eprintln!("!! {p}");
    }
    if a.list {
        for (c, _) in db.iter() {
            println!("{} {:<48} <- {}", c.kind.chunk_id(), c.name, c.base);
        }
    }
    let classes = expand_classes(&db, &a.class)?;
    if a.check {
        check(&db, a.unknown, &problems, &classes)?;
    } else {
        for name in &classes {
            let r = db.resolve(name).with_context(|| format!("resolving {name}"))?;
            if a.tree {
                print_tree(&db, &r);
            } else {
                print_merged(&db, &r);
            }
            if a.typed {
                print_typed(&db, &r)?;
            }
            println!();
        }
    }
    if !a.check && classes.is_empty() && !a.list {
        print_kinds(&db);
    }
    ensure!(problems.is_empty(), "{} problems (marked !! above)", problems.len());
    Ok(())
}

/// Expand `--class` arguments: a trailing `*` matches every class with that
/// prefix (case-insensitive).
fn expand_classes(db: &OdfDb, args: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for a in args {
        match a.strip_suffix('*') {
            Some(prefix) => {
                let prefix = prefix.to_ascii_lowercase();
                let before = out.len();
                out.extend(
                    db.iter().map(|(c, _)| &c.name).filter(|n| n.to_ascii_lowercase().starts_with(&prefix)).cloned(),
                );
                ensure!(out.len() > before, "no class matches {a}");
            }
            None => out.push(a.clone()),
        }
    }
    Ok(out)
}

/// Expand the inputs: folders become their `.lvl` files (without `sound/`
/// and `movies/`), missing paths are tried under the install's `_lvl_pc`.
fn input_files(inputs: &[PathBuf]) -> Result<Vec<PathBuf>> {
    if inputs.is_empty() {
        return lvl_files(&crate::input_or_install(None)?);
    }
    let mut out = Vec::new();
    for p in inputs {
        let path = if p.exists() {
            p.clone()
        } else {
            let root = swbf_assets::install::find()
                .with_context(|| format!("{} does not exist and no install was found", p.display()))?;
            let under = swbf_assets::install::lvl_dir(&root).join(p);
            ensure!(under.exists(), "{} does not exist (also tried {})", p.display(), under.display());
            under
        };
        out.extend(lvl_files(&path)?);
    }
    Ok(out)
}

fn lvl_files(path: &Path) -> Result<Vec<PathBuf>> {
    let skipped = |p: &PathBuf| {
        p.components().any(|c| {
            let s = c.as_os_str().to_string_lossy().to_ascii_lowercase();
            s == "sound" || s == "movies"
        })
    };
    Ok(crate::lvl_files(path)?.into_iter().filter(|p| path.is_file() || !skipped(p)).collect())
}

/// A property's display name: the dictionary name (with `~` when inferred)
/// or the raw hash.
fn key(hash: u32) -> String {
    match names::name_of(hash) {
        Some(n) if names::is_inferred(hash) => format!("{n}~"),
        Some(n) => n.to_owned(),
        None => format!("{hash:#010x}"),
    }
}

fn chain_line(r: &Resolved<'_>) -> String {
    let mut s: Vec<&str> = r.chain.iter().map(|c| c.name.as_str()).collect();
    s.push(r.label());
    s.join(" < ")
}

fn print_header(db: &OdfDb, r: &Resolved<'_>) {
    let src = db.source(r.name()).map(|s| s.file.as_str()).unwrap_or("?");
    println!("{} {}  [{}]", r.kind().chunk_id(), chain_line(r), src);
    if let Some(base) = r.unresolved_base() {
        println!("  (!) {base} is not loaded: the chain is incomplete; load the file that defines it first");
    }
}

fn print_merged(db: &OdfDb, r: &Resolved<'_>) {
    print_header(db, r);
    // Values grouped under the class they come from, root first.
    let mut current = "";
    for m in r.merged() {
        if m.from != current {
            current = m.from;
            println!("  # from {current}");
        }
        let over = if m.overridden > 0 { format!("  (overrides {})", m.overridden) } else { String::new() };
        println!("  {:<28} = {}{over}", key(m.hash), m.value);
    }
}

fn print_tree(db: &OdfDb, r: &Resolved<'_>) {
    print_header(db, r);
    for (depth, c) in r.chain.iter().enumerate() {
        let src = db.source(&c.name).map(|s| s.file.as_str()).unwrap_or("?");
        println!("{}{} {} <- {}  [{src}]", "  ".repeat(depth), c.kind.chunk_id(), c.name, c.base);
        for p in &c.props {
            println!("{}    {:<28} = {}", "  ".repeat(depth), key(p.hash), p.value);
        }
    }
}

fn o<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map_or_else(|| "-".to_owned(), |v| v.to_string())
}

fn print_typed(db: &OdfDb, r: &Resolved<'_>) -> Result<()> {
    println!("-- typed view");
    match r.kind() {
        OdfKind::Weapon => print_weapon_path(&db.weapon_path(r.name())?, "  "),
        OdfKind::Ordnance => print_ordnance(&db.ordnance(r.name())?, "  "),
        OdfKind::Explosion => print_explosion(&db.explosion(r.name())?, "  "),
        OdfKind::Entity if r.label().eq_ignore_ascii_case("soldier") => {
            let s = db.soldier(r.name())?;
            println!(
                "  soldier {}: health {} ({}), unit {}, speed {} run / {} strafe m/s, turn {}, accel {}, jump {} m",
                s.name,
                o(s.max_health),
                o(s.health_type.as_deref()),
                o(s.unit_type.as_deref()),
                o(s.max_speed),
                o(s.max_strafe_speed),
                o(s.max_turn_speed),
                o(s.acceleration),
                o(s.jump_height)
            );
            let speeds: Vec<String> = s
                .control_speeds
                .iter()
                .map(|c| format!("{} {}/{}/{}", c.posture, c.factors[0], c.factors[1], c.factors[2]))
                .collect();
            println!("  control speeds: {}", speeds.join(", "));
            let e = &s.energy;
            println!(
                "  energy {}: +{}/s (+{}/s idle), sprint -{}/s (needs {}), roll -{}, jump -{}",
                o(e.bar),
                o(e.restore),
                o(e.restore_idle),
                o(e.drain_sprint),
                o(e.min_sprint),
                o(e.cost_roll),
                o(e.cost_jump)
            );
            let a = &s.aim;
            println!(
                "  aim factors: value {}, stand {} crouch {} prone {} special {}, strafe {} move {}; AI size {}",
                o(a.value),
                o(a.stand),
                o(a.crouch),
                o(a.prone),
                o(a.special),
                o(a.strafe),
                o(a.moving),
                o(s.ai_size_type.as_deref())
            );
            println!(
                "  model {} (low {}), skeleton {}, animation {}, first person {} (FOV {} / 3rd {})",
                o(s.geometry_name.as_deref()),
                o(s.geometry_low_res.as_deref()),
                o(s.skeleton_name.as_deref()),
                o(s.animation_name.as_deref()),
                o(s.first_person.as_deref()),
                o(s.first_person_fov),
                o(s.third_person_fov)
            );
            let eyes: Vec<String> =
                s.cameras.iter().filter_map(|c| Some(format!("{} {}", c.name, c.eye_point_offset?[1]))).collect();
            println!("  eye height: {}", eyes.join(", "));
            for w in &s.weapons {
                println!("  slot {} channel {}: {} (spare clips {})", o(w.section), w.channel, w.name, o(w.ammo));
                match db.weapon_path(&w.name) {
                    Ok(p) => print_weapon_path(&p, "      "),
                    Err(e) => println!("      (!) {e}"),
                }
            }
        }
        OdfKind::Entity => match db.ordnance(r.name()) {
            Ok(ord) if ord.velocity.is_some() => print_ordnance(&ord, "  "),
            _ => println!("  (no typed view for a {} entity)", r.label()),
        },
    }
    Ok(())
}

fn print_weapon_path(p: &WeaponPath, ind: &str) {
    let w = &p.weapon;
    println!(
        "{ind}weapon {} ({}): {} shots/s (ShotDelay {}), single {}, clip {}, reload {} s, salvo {}x{}, heat {}/shot",
        w.name,
        w.label,
        o(w.rounds_per_second().map(|r| format!("{r:.2}"))),
        o(w.shot_delay),
        o(w.trigger_single),
        o(w.rounds_per_clip),
        o(w.reload_time),
        o(w.salvo_count),
        o(w.shots_per_salvo),
        o(w.heat_per_shot)
    );
    let s = &w.spread;
    println!(
        "{ind}  spread yaw {} pitch {}, +{}/shot up to {}, recovers {}/s; stand/crouch/prone still {}/{}/{} move {}/{}/{}",
        o(s.yaw),
        o(s.pitch),
        o(s.per_shot),
        o(s.limit),
        o(s.recover_rate),
        o(s.stand_still),
        o(s.crouch_still),
        o(s.prone_still),
        o(s.stand_move),
        o(s.crouch_move),
        o(s.prone_move)
    );
    let rc = &w.recoil;
    println!(
        "{ind}  recoil light {} for {} s (decay {}), heavy {} for {} s (decay {}); zoom {}..{}x; ranges {}/{}/{} m; lock {} m",
        o(rc.strength_light),
        o(rc.length_light),
        o(rc.decay_light),
        o(rc.strength_heavy),
        o(rc.length_heavy),
        o(rc.decay_heavy),
        o(w.zoom_min),
        o(w.zoom_max),
        o(w.min_range),
        o(w.optimal_range),
        o(w.max_range),
        o(w.lock_on_range)
    );
    println!(
        "{ind}  models {} / 1st {}, anim {}, fire point {}, sounds fire {} reload {}",
        o(w.geometry_name.as_deref()),
        o(w.high_res_geometry.as_deref()),
        o(w.animation_bank.as_deref()),
        o(w.fire_point_name.as_deref()),
        o(w.sounds.fire.as_deref()),
        o(w.sounds.reload.as_deref())
    );
    if let Some(ord) = &p.ordnance {
        print_ordnance(ord, &format!("{ind}  -> "));
    }
    if let Some(ord) = &p.secondary_ordnance {
        print_ordnance(ord, &format!("{ind}  -> secondary (every {} shots) ", o(w.secondary_ordnance_period)));
    }
    if let Some(e) = &p.explosion {
        print_explosion(e, &format!("{ind}     -> "));
    }
    for m in &p.missing {
        println!("{ind}  (!) missing {m}");
    }
}

fn print_ordnance(ord: &odf::OrdnanceClass, ind: &str) {
    let sc = &ord.scales;
    println!(
        "{ind}ordnance {} ({}): {} m/s for {} s (reach {} m), gravity {}, damage {} (person x{} droid x{} vehicle x{} building x{} shield x{}){}",
        ord.name,
        ord.label,
        o(ord.velocity),
        o(ord.lifespan),
        o(ord.reach().map(|r| format!("{r:.0}"))),
        o(ord.gravity),
        o(ord.max_damage),
        o(sc.person),
        o(sc.droid),
        o(sc.vehicle),
        o(sc.building),
        o(sc.shield),
        ord.explosion().map(|e| format!(", explosion {e}")).unwrap_or_default()
    );
}

fn print_explosion(e: &odf::ExplosionClass, ind: &str) {
    println!(
        "{ind}explosion {}: damage {} within {}..{} m, push {} within {}..{} m, shake {} for {} s",
        e.name,
        o(e.damage),
        o(e.damage_radius_inner),
        o(e.damage_radius_outer),
        o(e.push),
        o(e.push_radius_inner),
        o(e.push_radius_outer),
        o(e.shake),
        o(e.shake_length)
    );
}

fn print_kinds(db: &OdfDb) {
    let mut by_kind: BTreeMap<OdfKind, usize> = BTreeMap::new();
    for (c, _) in db.iter() {
        *by_kind.entry(c.kind).or_default() += 1;
    }
    for (k, n) in by_kind {
        println!("{:>6} {} classes", n, k.chunk_id());
    }
    println!("use --class NAME to print one, --list to list them, --check to verify");
}

/// Hash counts for one group of classes.
#[derive(Default)]
struct Coverage {
    classes: usize,
    /// hash -> occurrences
    hashes: HashMap<u32, usize>,
}

impl Coverage {
    fn add(&mut self, c: &odf::OdfClass) {
        self.classes += 1;
        for p in &c.props {
            *self.hashes.entry(p.hash).or_default() += 1;
        }
    }

    fn line(&self, label: &str) -> String {
        let named = self.hashes.keys().filter(|h| names::name_of(**h).is_some()).count();
        let inferred = self.hashes.keys().filter(|h| names::is_inferred(**h)).count();
        let occ: usize = self.hashes.values().sum();
        let occ_named: usize = self.hashes.iter().filter(|(h, _)| names::name_of(**h).is_some()).map(|(_, n)| n).sum();
        let pct = |a: usize, b: usize| if b == 0 { 100.0 } else { 100.0 * a as f64 / b as f64 };
        format!(
            "{label:<12} {:>5} classes  {:>4}/{:<4} distinct hashes named ({:5.1}%, {} inferred)  {:>6}/{:<6} props named ({:5.1}%)",
            self.classes,
            named,
            self.hashes.len(),
            pct(named, self.hashes.len()),
            inferred,
            occ_named,
            occ,
            pct(occ_named, occ)
        )
    }
}

/// The classes a set of classes stands on: their chains, and for soldiers
/// and weapons the weapons, ordnance and explosions they use (and their
/// chains).
fn reachable(db: &OdfDb, roots: &[String]) -> std::collections::BTreeSet<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut todo: Vec<String> = roots.to_vec();
    while let Some(name) = todo.pop() {
        let Ok(r) = db.resolve(&name) else { continue };
        if !seen.insert(r.name().to_ascii_lowercase()) {
            continue;
        }
        for c in &r.chain[1..] {
            todo.push(c.name.clone());
        }
        match r.kind() {
            OdfKind::Entity => {
                if let Ok(s) = db.soldier(&name) {
                    todo.extend(s.weapons.into_iter().map(|w| w.name));
                }
            }
            OdfKind::Weapon => {
                if let Ok(w) = db.weapon(&name) {
                    todo.extend(w.ordnance_name.into_iter().chain(w.secondary_ordnance_name));
                }
            }
            OdfKind::Ordnance => {
                if let Ok(o) = db.ordnance(&name) {
                    todo.extend(o.explosion().map(str::to_owned));
                }
            }
            OdfKind::Explosion => {}
        }
    }
    seen
}

fn check(db: &OdfDb, unknown: usize, problems: &[String], roots: &[String]) -> Result<()> {
    let mut all = Coverage::default();
    let mut groups: BTreeMap<&str, Coverage> = BTreeMap::new();
    let mut resolve_errors = Vec::new();
    let mut unresolved: BTreeMap<String, usize> = BTreeMap::new();
    let mut labels: BTreeMap<(OdfKind, String), usize> = BTreeMap::new();
    let mut typed_errors = Vec::new();
    // References to classes that are not loaded (weapon -> ordnance, ...).
    let mut dangling: Vec<String> = Vec::new();
    let mut longest = (0, String::new());
    // hash -> (sample value, sample class)
    let mut samples: HashMap<u32, (String, String)> = HashMap::new();
    for (c, _) in db.iter() {
        all.add(c);
        for p in &c.props {
            samples.entry(p.hash).or_insert_with(|| (p.value.clone(), c.name.clone()));
        }
        let r = match db.resolve(&c.name) {
            Ok(r) => r,
            Err(e) => {
                resolve_errors.push(e.to_string());
                continue;
            }
        };
        if let Some(base) = r.unresolved_base() {
            *unresolved.entry(base.to_owned()).or_default() += 1;
        }
        *labels.entry((c.kind, r.label().to_ascii_lowercase())).or_default() += 1;
        let soldier = c.kind == OdfKind::Entity && r.label().eq_ignore_ascii_case("soldier");
        let group = match c.kind {
            OdfKind::Entity if soldier => "soldiers",
            OdfKind::Entity => "other entc",
            OdfKind::Weapon => "weapons",
            OdfKind::Ordnance => "ordnance",
            OdfKind::Explosion => "explosions",
        };
        groups.entry(group).or_default().add(c);
        if r.chain.len() > longest.0 {
            longest = (r.chain.len(), chain_line(&r));
        }
        // Every class must also read into its typed view; references to
        // other classes (weapons, ordnance, explosions) are followed.
        let typed = match c.kind {
            OdfKind::Entity if soldier => db.soldier(&c.name).map(|s| {
                dangling.extend(
                    s.weapons.iter().filter(|w| db.get(&w.name).is_none()).map(|w| format!("{}: {}", c.name, w.name)),
                )
            }),
            OdfKind::Entity => Ok(()),
            OdfKind::Weapon => db.weapon_path(&c.name).map(|p| dangling.extend(p.missing)),
            OdfKind::Ordnance => db.ordnance(&c.name).map(|o| {
                dangling.extend(o.explosion().filter(|e| db.get(e).is_none()).map(|e| format!("{}: {e}", c.name)))
            }),
            OdfKind::Explosion => db.explosion(&c.name).map(drop),
        };
        if let Err(e) = typed {
            typed_errors.push(format!("{}: {e}", c.name));
        }
    }
    dangling.sort();
    dangling.dedup();
    println!("{}", all.line("all"));
    for (label, cov) in &groups {
        println!("{}", cov.line(label));
    }
    if !roots.is_empty() {
        let mut cov = Coverage::default();
        let set = reachable(db, roots);
        for name in &set {
            if let Some(c) = db.get(name) {
                cov.add(c);
            }
        }
        println!("{}", cov.line("--class set"));
        let mut top: Vec<(u32, usize)> =
            cov.hashes.iter().filter(|(h, _)| names::name_of(**h).is_none()).map(|(h, n)| (*h, *n)).collect();
        top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        for (h, n) in top.iter().take(unknown) {
            let (v, c) = &samples[h];
            println!("  unnamed {h:#010x} x{n:<5} e.g. {c} = {v}");
        }
    }
    println!("dictionary: {} names ({} inferred)", names::len(), names::INFERRED.len());
    println!("longest chain ({} classes): {}", longest.0, longest.1);
    println!("{} references to classes not loaded", dangling.len());
    for d in dangling.iter().take(10) {
        println!("  {d}");
    }
    println!("engine class labels at the chain roots:");
    for ((kind, label), n) in &labels {
        println!("  {:>5} {} {label}", n, kind.chunk_id());
    }
    if !db.conflicts().is_empty() {
        let mut per: BTreeMap<&str, usize> = BTreeMap::new();
        for c in db.conflicts() {
            *per.entry(c.class.as_str()).or_default() += 1;
        }
        println!("{} conflicting copies over {} classes (first copy kept), e.g.:", db.conflicts().len(), per.len());
        let src = |s: &odf::db::Source| {
            let file = Path::new(&s.file).file_name().map_or(s.file.clone(), |f| f.to_string_lossy().into_owned());
            match s.sublevel {
                Some(h) => format!("{file} lvl_ {h:08x}"),
                None => file,
            }
        };
        for c in db.conflicts().iter().take(20) {
            println!("  {}: kept {}, ignored {}", c.class, src(&c.kept), src(&c.ignored));
        }
    }
    for (label, cov) in &groups {
        let mut top: Vec<(u32, usize)> =
            cov.hashes.iter().filter(|(h, _)| names::name_of(**h).is_none()).map(|(h, n)| (*h, *n)).collect();
        top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        if unknown > 0 && !top.is_empty() {
            println!("most frequent unnamed hashes in {label}:");
            for (h, n) in top.iter().take(unknown) {
                let (v, c) = &samples[h];
                println!("  {h:#010x} x{n:<5} e.g. {c} = {v}");
            }
        }
    }
    for (base, n) in &unresolved {
        println!("unresolved base {base}: {n} classes");
    }
    for e in resolve_errors.iter().chain(&typed_errors) {
        eprintln!("!! {e}");
    }
    let failures = problems.len() + resolve_errors.len() + typed_errors.len();
    println!(
        "check: {} classes, {} decode/walk problems, {} resolve errors, {} typed-view errors, {} unresolved bases",
        db.len(),
        problems.len(),
        resolve_errors.len(),
        typed_errors.len(),
        unresolved.values().sum::<usize>()
    );
    if failures > 0 {
        bail!("{failures} failures");
    }
    Ok(())
}
