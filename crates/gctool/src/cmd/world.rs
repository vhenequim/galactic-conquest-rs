//! `gctool world`: summarise a map's world layers, paths, AI planning graph
//! and command posts, and draw them top-down to a PNG.
//!
//! By default the summary and picture show what conquest loads: the
//! top-level layers plus the `<map>_con` sub-level. `--layer` picks other
//! sub-levels (by name, hash or mode suffix such as `ctf`), or `all`.
//!
//! The picture (`<out>/<file stem>.png`) is in the space of
//! [`swbf_assets::world`] (the engine's, right-handed): +X to the right, +Z
//! down (looking down from +Y), the orientation of the game's own map
//! texture (`tat2_map` for Mos Eisley).
//! Buildings are drawn as the top-down silhouette of their model (class
//! `GeometryName` from `entc`, else the class name) placed by the instance
//! pose. `--view x,z,radius` zooms in. Given a folder, every
//! `.lvl` holding world data is read and checked; the run fails when any
//! chunk fails to decode.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use swbf_assets::model;
use swbf_assets::world::{self, ClassParents, CommandPost, Layer, Pose, RegionShape, World, plan, props};
use ucfb::{Chunk, fnv1a};

#[derive(clap::Args)]
pub struct Args {
    /// A .lvl file or a folder of them [default: the install's _lvl_pc].
    pub input: Option<PathBuf>,
    /// Sub-levels to include besides the top level: a name (tat2_ctf), a mode
    /// suffix (ctf), a hash (e2ab7ac8), or `all`. Repeatable. Default: conquest.
    #[arg(long)]
    pub layer: Vec<String>,
    /// Output folder for the PNGs.
    #[arg(long, default_value = "out/world")]
    pub out: PathBuf,
    /// Picture size in pixels.
    #[arg(long, default_value_t = 1024)]
    pub size: u32,
    /// Which instances get a text label.
    #[arg(long, value_enum, default_value_t = Labels::Key)]
    pub labels: Labels,
    /// Do not write pictures.
    #[arg(long)]
    pub no_png: bool,
    /// Picture only the square centred on x,z (right-handed metres, as the
    /// summary prints them) reaching `radius` metres out, instead of the
    /// whole playable area.
    #[arg(long, value_name = "X,Z,RADIUS", value_delimiter = ',', allow_hyphen_values = true)]
    pub view: Option<Vec<f32>>,
}

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Labels {
    /// Command posts, vehicle spawns, turrets and items.
    Key,
    /// Every instance.
    All,
    /// No instance labels (command posts keep theirs).
    None,
}

/// Format checks gathered over every file.
#[derive(Default)]
struct Check {
    files: usize,
    layers: usize,
    instances: usize,
    regions: usize,
    barriers: usize,
    hints: usize,
    animations: usize,
    paths: usize,
    path_nodes: usize,
    plans: usize,
    hubs: usize,
    connections: usize,
    /// Non-zero routing bytes, and those whose slot is not a used slot.
    route_bytes: usize,
    route_bad_slot: usize,
    /// Routing bytes of a hub toward itself that are not 0.
    route_self_nonzero: usize,
    /// Hub layers whose having tables disagrees with its connections' class bits.
    layer_mismatch: usize,
    /// Hub slots naming a connection that does not touch the hub.
    slot_not_touching: usize,
    /// Paths whose layer hash names no layer of the file.
    path_layer_unresolved: usize,
    sublevels: usize,
    sublevels_named: usize,
    command_posts: usize,
    cp_by_class: usize,
    links: usize,
    links_unresolved: Vec<String>,
    /// Per command post: ground distance to the nearest node of its spawn
    /// path, and to the nearest hub of the plans it sees.
    spawn_distance: Vec<f32>,
    hub_distance: Vec<f32>,
    unknown_props: BTreeMap<u32, usize>,
    failures: Vec<String>,
}

pub fn run(args: Args) -> Result<()> {
    ensure!(args.view.as_ref().is_none_or(|v| v.len() == 3), "--view takes three numbers: x,z,radius");
    let input = crate::input_or_install(args.input.clone())?;
    let files = crate::lvl_files(&input)?;
    let single = files.len() == 1;
    let mut check = Check::default();
    let mut shared: HashMap<PathBuf, Option<Vec<u8>>> = HashMap::new();
    if !args.no_png {
        std::fs::create_dir_all(&args.out).with_context(|| format!("creating {}", args.out.display()))?;
    }
    for path in &files {
        let bytes = crate::read_file(path)?;
        let Ok(root) = Chunk::root(&bytes) else {
            if single {
                check.failures.push(format!("{}: not a UCFB file", path.display()));
            }
            continue;
        };
        let (w, errors) = World::read(root);
        check.failures.extend(errors.iter().map(|e| format!("{}: {e}", path.display())));
        if w.layers.is_empty() && w.paths.is_empty() && w.plans.is_empty() {
            continue;
        }
        let mut classes = ClassParents::default();
        classes.add(root);
        if let Some(ingame) = shared_file(&mut shared, path, "ingame.lvl")
            && let Ok(r) = Chunk::root(ingame)
        {
            classes.add(r);
        }
        let selected = select(&w, &args.layer).with_context(|| format!("{}", path.display()))?;
        let view = w.select(&selected);
        let cps = view.command_posts(&classes);
        tally(&mut check, path, &w, &classes);
        if single {
            print_summary(path, &w, &view, &selected, &cps);
        } else {
            print_line(path, &w, &view, &cps);
        }
        if !args.no_png {
            let shapes = footprints(root, &view, &classes);
            let img = render(&view, &cps, &shapes, &args, &title(path, &w, &selected));
            let stem = path.file_stem().map_or_else(|| "world".into(), |s| s.to_string_lossy().to_ascii_lowercase());
            let out = args.out.join(format!("{stem}.png"));
            write_png(&out, &img, args.size)?;
            if single {
                println!("wrote {}", out.display());
            }
        }
    }
    print_check(&check);
    ensure!(check.failures.is_empty(), "{} failures", check.failures.len());
    Ok(())
}

/// A shared file such as `ingame.lvl`, looked for next to the map and in
/// the folders above it; read once.
fn shared_file<'a>(cache: &'a mut HashMap<PathBuf, Option<Vec<u8>>>, map: &Path, name: &str) -> Option<&'a [u8]> {
    let found = map.ancestors().skip(1).take(3).map(|d| d.join(name)).find(|p| p.is_file())?;
    cache.entry(found.clone()).or_insert_with(|| std::fs::read(&found).ok()).as_deref()
}

/// Sub-level hashes picked by `--layer` (default: conquest).
fn select(w: &World, wanted: &[String]) -> Result<Vec<u32>> {
    if wanted.is_empty() {
        return Ok(w.conquest_sublevel().into_iter().collect());
    }
    let map = w.map_name().unwrap_or_default();
    let mut out = Vec::new();
    for want in wanted {
        if want.eq_ignore_ascii_case("all") {
            out.extend(w.sublevels.iter().map(|s| s.hash));
            continue;
        }
        let hashes = [fnv1a(want), fnv1a(&format!("{map}_{want}"))];
        let hit = w.sublevels.iter().find(|s| {
            hashes.contains(&s.hash)
                || u32::from_str_radix(want, 16).is_ok_and(|h| h == s.hash)
                || w.layers.iter().any(|l| l.sublevel == Some(s.hash) && l.name.eq_ignore_ascii_case(want))
        });
        let Some(s) = hit else {
            let have: Vec<String> = w.sublevels.iter().map(|s| w.sublevel_name(s.hash)).collect();
            anyhow::bail!("no sub-level {want:?}; this file has: {}", have.join(", "));
        };
        out.push(s.hash);
    }
    Ok(out)
}

fn title(path: &Path, w: &World, selected: &[u32]) -> String {
    let file = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let subs: Vec<String> = selected.iter().map(|&h| w.sublevel_name(h)).collect();
    if subs.is_empty() { format!("{file}  top level") } else { format!("{file}  top level + {}", subs.join(" + ")) }
}

fn where_(w: &World, l: &Layer) -> String {
    l.sublevel.map_or_else(|| "top".to_owned(), |h| format!("lvl_ {}", w.sublevel_name(h)))
}

fn print_summary(path: &Path, w: &World, view: &World, selected: &[u32], cps: &[CommandPost]) {
    println!("{}  map {}", path.display(), w.map_name().unwrap_or("?"));
    let subs: Vec<String> = w
        .sublevels
        .iter()
        .map(|s| format!("{:08x} {}", s.hash, s.name.as_deref().unwrap_or("(name unknown)")))
        .collect();
    println!("sub-levels: {}", if subs.is_empty() { "none".to_owned() } else { subs.join(", ") });
    if let Some(c) = w.conquest_sublevel() {
        println!("conquest loads sub-level {}", w.sublevel_name(c));
    }
    println!("layers ({}):", w.layers.len());
    for l in &w.layers {
        let mark = if l.sublevel.is_none_or(|h| selected.contains(&h)) { '*' } else { ' ' };
        print!(
            " {mark} {:<20} {:<18} inst {:>4}  regn {:>3}  barr {:>4}  hint {:>4}  anim {}/{}/{}",
            l.name,
            where_(w, l),
            l.instances.len(),
            l.regions.len(),
            l.barriers.len(),
            l.hints.len(),
            l.animations.len(),
            l.animation_groups.len(),
            l.animation_hierarchies.len()
        );
        if let Some(t) = &l.terrain {
            print!("  terrain {t}");
        }
        if let Some(s) = &l.sky {
            print!("  sky {s}");
        }
        println!();
    }
    println!("  (* = included in the picture and the lists below)");
    let mut by_layer: BTreeMap<String, usize> = BTreeMap::new();
    for p in &w.paths {
        let name = w.path_layer(p).map_or_else(|| format!("{:08x}", p.layer_hash), |l| l.name.clone());
        *by_layer.entry(name).or_default() += 1;
    }
    let s: Vec<String> = by_layer.iter().map(|(k, v)| format!("{k} {v}")).collect();
    println!("paths ({}): {}", w.paths.len(), s.join(", "));
    for p in &w.plans {
        let mut classes = [0usize; 6];
        let (mut one_way, mut jump) = (0, 0);
        for c in &p.connections {
            for (b, n) in classes.iter_mut().enumerate() {
                *n += usize::from(c.classes & (1 << b) != 0);
            }
            one_way += usize::from(c.attributes & plan::ATTR_ONE_WAY != 0);
            jump += usize::from(c.attributes & (plan::ATTR_JUMP | plan::ATTR_JET_JUMP) != 0);
        }
        let at = p.sublevel.map_or_else(|| "top".to_owned(), |h| format!("lvl_ {}", w.sublevel_name(h)));
        println!(
            "plan ({at}): {} hubs, {} connections; soldier {} hover {} small {} medium {} huge {} flyer {}; \
             one-way {one_way}, jump {jump}",
            p.hubs.len(),
            p.connections.len(),
            classes[0],
            classes[1],
            classes[2],
            classes[3],
            classes[4],
            classes[5]
        );
    }
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for l in &view.layers {
        for h in &l.hints {
            *kinds.entry(h.kind_name()).or_default() += 1;
        }
    }
    let s: Vec<String> = kinds.iter().map(|(k, v)| format!("{k} {v}")).collect();
    println!("hint nodes: {}", s.join(", "));
    let mut classes: BTreeMap<String, usize> = BTreeMap::new();
    for (_, i) in view.instances() {
        *classes.entry(i.class.to_ascii_lowercase()).or_default() += 1;
    }
    let mut top: Vec<(String, usize)> = classes.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let s: Vec<String> = top.iter().take(12).map(|(k, v)| format!("{k} {v}")).collect();
    println!("instance classes ({} kinds): {} ...", top.len(), s.join(", "));
    println!("command posts ({}):", cps.len());
    for cp in cps {
        let p = cp.pose.position;
        println!(
            "  {:<10} team {}  ({:7.1} {:5.1} {:7.1}) yaw {:4.0}  {:<26} layer {}",
            cp.name,
            cp.team,
            p[0],
            p[1],
            p[2],
            cp.pose.yaw().to_degrees(),
            cp.class,
            view.layers[cp.layer].name
        );
        let region = |name: &Option<String>, r: &Option<world::Region>| match (name, r) {
            (None, _) => "-".to_owned(),
            (Some(n), None) => format!("{n} (NOT FOUND)"),
            (Some(n), Some(r)) => format!("{n} ({})", shape(r)),
        };
        let spawn = match (&cp.spawn_path, &cp.spawn) {
            (None, _) => "-".to_owned(),
            (Some(n), None) => format!("{n} (NOT FOUND)"),
            (Some(n), Some(p)) => format!("{n} ({} nodes)", p.nodes.len()),
        };
        println!(
            "             capture {}  control {}  spawn {}",
            region(&cp.capture_region, &cp.capture),
            region(&cp.control_region, &cp.control),
            spawn
        );
    }
}

fn shape(r: &world::Region) -> String {
    match &r.shape {
        RegionShape::Box => format!("box {:.1}x{:.1}x{:.1}", 2.0 * r.size[0], 2.0 * r.size[1], 2.0 * r.size[2]),
        RegionShape::Sphere => format!("sphere r {:.1}", r.radius()),
        RegionShape::Cylinder => format!("cylinder r {:.1} h {:.1}", r.radius(), 2.0 * r.half_height()),
        RegionShape::Other(s) => s.clone(),
    }
}

fn print_line(path: &Path, w: &World, view: &World, cps: &[CommandPost]) {
    let count = |f: fn(&Layer) -> usize| w.layers.iter().map(f).sum::<usize>();
    println!(
        "{:<28} layers {:>2} sub {:>2} inst {:>5} regn {:>4} barr {:>4} hint {:>4} paths {:>3} plans {} hubs {:>4} | CPs {}",
        path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        w.layers.len(),
        w.sublevels.len(),
        count(|l| l.instances.len()),
        count(|l| l.regions.len()),
        count(|l| l.barriers.len()),
        count(|l| l.hints.len()),
        w.paths.len(),
        w.plans.len(),
        w.plans.iter().map(|p| p.hubs.len()).sum::<usize>(),
        if view.sublevels.is_empty() { format!("{} (top level only)", cps.len()) } else { cps.len().to_string() },
    );
}

fn tally(c: &mut Check, path: &Path, w: &World, classes: &ClassParents) {
    let file = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    c.files += 1;
    c.layers += w.layers.len();
    for l in &w.layers {
        c.instances += l.instances.len();
        c.regions += l.regions.len();
        c.barriers += l.barriers.len();
        c.hints += l.hints.len();
        c.animations += l.animations.len();
        let props = l
            .instances
            .iter()
            .flat_map(|i| &i.properties)
            .chain(l.regions.iter().flat_map(|r| &r.properties))
            .chain(l.hints.iter().flat_map(|h| &h.properties));
        for p in props.filter(|p| p.name().is_none()) {
            *c.unknown_props.entry(p.hash).or_default() += 1;
        }
    }
    c.paths += w.paths.len();
    c.path_nodes += w.paths.iter().map(|p| p.nodes.len()).sum::<usize>();
    c.path_layer_unresolved += w.paths.iter().filter(|p| w.path_layer(p).is_none()).count();
    c.sublevels += w.sublevels.len();
    c.sublevels_named += w.sublevels.iter().filter(|s| s.name.is_some()).count();
    for p in &w.plans {
        c.plans += 1;
        c.hubs += p.hubs.len();
        c.connections += p.connections.len();
        let n = p.hubs.len();
        for (i, h) in p.hubs.iter().enumerate() {
            let mut bits = 0u32;
            for &s in &h.connections {
                let a = &p.connections[usize::from(s)];
                bits |= a.classes;
                c.slot_not_touching += usize::from(usize::from(a.start) != i && usize::from(a.end) != i);
            }
            for (layer, &count) in h.table_counts.iter().enumerate() {
                c.layer_mismatch += usize::from((count > 0) != (bits & (1 << layer) != 0));
            }
            for (k, &b) in h.tables.iter().enumerate() {
                if k % n == i {
                    c.route_self_nonzero += usize::from(b != 0);
                } else if b != 0 {
                    c.route_bytes += 1;
                    c.route_bad_slot += usize::from(usize::from(b & 7) >= h.connections.len());
                }
            }
        }
    }
    // Command posts of every sub-level, each seen with its own sub-level.
    let mut views: Vec<Vec<u32>> = vec![Vec::new()];
    views.extend(w.sublevels.iter().map(|s| vec![s.hash]));
    let mut seen = std::collections::HashSet::new();
    for sel in views {
        let v = w.select(&sel);
        for cp in v.command_posts(classes) {
            if !seen.insert((v.layers[cp.layer].sublevel, v.layers[cp.layer].name.clone(), cp.name.clone())) {
                continue;
            }
            c.command_posts += 1;
            c.cp_by_class += usize::from(cp.by_class);
            let p = cp.pose.position;
            let dist = |q: [f32; 3]| (q[0] - p[0]).hypot(q[2] - p[2]);
            if let Some(s) = &cp.spawn {
                c.spawn_distance.extend(s.nodes.iter().map(|n| dist(n.position)).reduce(f32::min));
            }
            let hubs = v.plans.iter().flat_map(|pl| pl.hubs.iter().map(|h| dist(h.position)));
            c.hub_distance.extend(hubs.reduce(f32::min));
            let links = [
                ("capture", &cp.capture_region, cp.capture.is_some()),
                ("control", &cp.control_region, cp.control.is_some()),
                ("spawn", &cp.spawn_path, cp.spawn.is_some()),
            ];
            for (what, name, ok) in links {
                if let Some(n) = name {
                    c.links += 1;
                    if !ok {
                        c.links_unresolved.push(format!("{file} {}: {what} {n:?}", cp.name));
                    }
                }
            }
        }
    }
}

fn print_check(c: &Check) {
    println!();
    println!(
        "{} files with world data: {} layers, {} instances, {} regions, {} barriers, {} hint nodes, {} animations",
        c.files, c.layers, c.instances, c.regions, c.barriers, c.hints, c.animations
    );
    println!(
        "  {} paths ({} nodes; {} with a layer hash naming no layer), {} plans ({} hubs, {} connections)",
        c.paths, c.path_nodes, c.path_layer_unresolved, c.plans, c.hubs, c.connections
    );
    println!(
        "  routing tables: {} entries, {} with a slot past the hub's connections, {} non-zero self entries",
        c.route_bytes, c.route_bad_slot, c.route_self_nonzero
    );
    println!(
        "  hub layers with tables but no connection of that class (or the reverse): {}; hub slots not touching the hub: {}",
        c.layer_mismatch, c.slot_not_touching
    );
    println!("  sub-levels named: {} of {}", c.sublevels_named, c.sublevels);
    println!(
        "  command posts: {} ({} through entc ancestry), links {} of which unresolved {}",
        c.command_posts,
        c.cp_by_class,
        c.links,
        c.links_unresolved.len()
    );
    for l in c.links_unresolved.iter().take(20) {
        println!("    unresolved {l}");
    }
    for (what, d) in [("spawn path node", &c.spawn_distance), ("AI hub", &c.hub_distance)] {
        let mut d = d.clone();
        d.sort_by(f32::total_cmp);
        if let Some(m) = d.get(d.len() / 2) {
            println!(
                "  post to nearest {what}: median {m:.1} m, 90th percentile {:.1} m, over 25 m {} of {}",
                d[d.len() * 9 / 10],
                d.iter().filter(|&&x| x > 25.0).count(),
                d.len()
            );
        }
    }
    let mut unknown: Vec<(&u32, &usize)> = c.unknown_props.iter().collect();
    unknown.sort_by(|a, b| b.1.cmp(a.1));
    let s: Vec<String> = unknown.iter().take(10).map(|(h, n)| format!("{} x{n}", props::display(**h))).collect();
    println!("  property keys without a name: {} kinds (most used: {})", unknown.len(), s.join(", "));
    println!("{} failures", c.failures.len());
    for f in &c.failures {
        println!("  FAIL {f}");
    }
}

/// Top-down silhouette triangles (x, z) of every instance with a model in
/// the file: the class's `GeometryName` (else the class name) posed with its
/// skeleton and placed by the instance.
fn footprints(root: Chunk<'_>, w: &World, classes: &ClassParents) -> Vec<[[f32; 2]; 3]> {
    let mut models: HashMap<String, Chunk<'_>> = HashMap::new();
    let mut skels: HashMap<String, model::Skeleton> = HashMap::new();
    swbf_assets::for_each_asset(root, &mut |c, _| {
        if c.id == b"modl"
            && let Some(n) = swbf_assets::asset_name(c)
        {
            models.entry(n.to_ascii_lowercase()).or_insert(c);
        } else if c.id == b"skel"
            && let Ok(s) = model::parse_skeleton(c)
        {
            skels.entry(s.model.to_ascii_lowercase()).or_insert(s);
        }
    });
    // Model-space triangles per geometry name.
    let mut shapes: HashMap<String, Vec<[[f32; 3]; 3]>> = HashMap::new();
    let mut out = Vec::new();
    for (_, inst) in w.instances() {
        let geo = classes.geometry(&inst.class).unwrap_or(&inst.class).to_ascii_lowercase();
        let tris = shapes.entry(geo.clone()).or_insert_with(|| {
            let Some(m) = models.get(&geo).and_then(|c| model::parse_model(*c).ok()) else { return Vec::new() };
            let mut tris = Vec::new();
            for (seg, posed) in m.segments.iter().zip(m.posed(skels.get(&geo))) {
                for t in seg.indices.as_chunks::<3>().0 {
                    let v = t.map(|i| posed.positions.get(i as usize).copied());
                    if let [Some(a), Some(b), Some(c)] = v {
                        tris.push([a, b, c]);
                    }
                }
            }
            tris
        });
        for t in tris.iter() {
            out.push(t.map(|p| {
                let q = inst.pose.transform_point(p);
                [q[0], q[2]]
            }));
        }
    }
    out
}

fn ground(p: &Pose, x: f32, z: f32) -> [f32; 2] {
    let q = p.transform_point([x, 0.0, z]);
    [q[0], q[2]]
}

// ---------------------------------------------------------------- drawing

type Rgb = [u8; 3];

const BG: Rgb = [18, 18, 22];
const FOOTPRINT: Rgb = [58, 56, 64];
const FOOTPRINT_EDGE: Rgb = [92, 88, 100];
const BARRIER: Rgb = [235, 140, 40];
const REGION: Rgb = [130, 90, 170];
const CAPTURE: Rgb = [250, 220, 60];
const CONTROL: Rgb = [60, 200, 220];
const HUB: Rgb = [60, 120, 70];
const ARC_SOLDIER: Rgb = [80, 210, 100];
const ARC_MIXED: Rgb = [80, 150, 245];
const ARC_VEHICLE: Rgb = [200, 120, 245];
const ARC_FLYER: Rgb = [245, 90, 200];
const ARC_JUMP: Rgb = [255, 255, 120];
const PATH: Rgb = [110, 175, 255];
const INSTANCE: Rgb = [165, 165, 165];
const LABEL: Rgb = [205, 205, 205];
const TEAM: [Rgb; 4] = [[225, 225, 225], [235, 75, 60], [70, 125, 245], [90, 220, 120]];

fn team_colour(team: u32) -> Rgb {
    TEAM[(team as usize).min(3)]
}

fn lighten(c: Rgb) -> Rgb {
    c.map(|v| v / 2 + 128)
}

struct Canvas {
    size: i32,
    px: Vec<u8>,
    /// World centre and pixels per metre.
    cx: f32,
    cz: f32,
    scale: f32,
}

impl Canvas {
    fn new(size: u32, min: [f32; 2], max: [f32; 2]) -> Self {
        let size = size.max(64) as i32;
        let ext = (max[0] - min[0]).max(max[1] - min[1]).max(1.0) * 1.08;
        let px = BG.repeat((size * size) as usize);
        Self { size, px, cx: (min[0] + max[0]) / 2.0, cz: (min[1] + max[1]) / 2.0, scale: size as f32 / ext }
    }

    fn to_px(&self, [x, z]: [f32; 2]) -> (f32, f32) {
        let h = self.size as f32 / 2.0;
        ((x - self.cx) * self.scale + h, (z - self.cz) * self.scale + h)
    }

    fn put(&mut self, x: i32, y: i32, c: Rgb) {
        if (0..self.size).contains(&x) && (0..self.size).contains(&y) {
            let i = ((y * self.size + x) * 3) as usize;
            self.px[i..i + 3].copy_from_slice(&c);
        }
    }

    fn dot(&mut self, (x, y): (f32, f32), r: i32, c: Rgb) {
        let (x, y) = (x.round() as i32, y.round() as i32);
        for dy in -r..=r {
            for dx in -r..=r {
                if dx * dx + dy * dy <= r * r + r / 2 {
                    self.put(x + dx, y + dy, c);
                }
            }
        }
    }

    fn line(&mut self, a: (f32, f32), b: (f32, f32), c: Rgb) {
        let n = (b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil().clamp(1.0, 8192.0) as i32;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            self.put((a.0 + (b.0 - a.0) * t).round() as i32, (a.1 + (b.1 - a.1) * t).round() as i32, c);
        }
    }

    fn wline(&mut self, a: [f32; 2], b: [f32; 2], c: Rgb) {
        let (a, b) = (self.to_px(a), self.to_px(b));
        self.line(a, b, c);
    }

    fn poly(&mut self, pts: &[[f32; 2]], c: Rgb) {
        for i in 0..pts.len() {
            self.wline(pts[i], pts[(i + 1) % pts.len()], c);
        }
    }

    /// Fill a convex polygon given in world coordinates.
    fn fill(&mut self, pts: &[[f32; 2]], c: Rgb) {
        let p: Vec<(f32, f32)> = pts.iter().map(|&q| self.to_px(q)).collect();
        let y0 = p.iter().map(|q| q.1).fold(f32::INFINITY, f32::min).floor().max(0.0) as i32;
        let y1 = p.iter().map(|q| q.1).fold(f32::NEG_INFINITY, f32::max).ceil().min(self.size as f32 - 1.0) as i32;
        for y in y0..=y1 {
            let yc = y as f32 + 0.5;
            let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
            for i in 0..p.len() {
                let (a, b) = (p[i], p[(i + 1) % p.len()]);
                if (a.1 <= yc) != (b.1 <= yc) {
                    let x = a.0 + (yc - a.1) / (b.1 - a.1) * (b.0 - a.0);
                    lo = lo.min(x);
                    hi = hi.max(x);
                }
            }
            if lo <= hi {
                for x in lo.round() as i32..=hi.round() as i32 {
                    self.put(x, y, c);
                }
            }
        }
    }

    fn circle(&mut self, centre: [f32; 2], radius: f32, c: Rgb) {
        let n = ((radius * self.scale) as usize).clamp(12, 256);
        let pts: Vec<[f32; 2]> = (0..n)
            .map(|i| {
                let t = i as f32 / n as f32 * std::f32::consts::TAU;
                [centre[0] + radius * t.cos(), centre[1] + radius * t.sin()]
            })
            .collect();
        self.poly(&pts, c);
    }

    fn text(&mut self, x: i32, y: i32, s: &str, scale: i32, c: Rgb) {
        for (pass, col, off) in [(0, [0, 0, 0], 1), (1, c, 0)] {
            let _ = pass;
            let mut cx = x + off;
            for ch in s.chars() {
                let g = glyph(ch);
                for (row, bits) in g.iter().enumerate() {
                    for bit in 0..5 {
                        if bits & (0x10 >> bit) != 0 {
                            for sy in 0..scale {
                                for sx in 0..scale {
                                    self.put(cx + bit * scale + sx, y + off + row as i32 * scale + sy, col);
                                }
                            }
                        }
                    }
                }
                cx += 6 * scale;
            }
        }
    }
}

fn arc_colour(c: &plan::Connection) -> Rgb {
    let vehicles = plan::CLASS_HOVER | plan::CLASS_SMALL | plan::CLASS_MEDIUM | plan::CLASS_HUGE;
    if c.attributes & (plan::ATTR_JUMP | plan::ATTR_JET_JUMP) != 0 {
        ARC_JUMP
    } else if c.classes == plan::CLASS_FLYER {
        ARC_FLYER
    } else if c.classes & plan::CLASS_SOLDIER == 0 {
        ARC_VEHICLE
    } else if c.classes & vehicles != 0 {
        ARC_MIXED
    } else {
        ARC_SOLDIER
    }
}

fn key_class(class: &str) -> bool {
    let c = class.to_ascii_lowercase();
    ["vehicle_spawn", "tur_", "turret", "com_item", "controlzone", "ctfbase", "flag"].iter().any(|k| c.contains(k))
}

/// Bounding rectangle of finite, sane points.
fn extent(points: impl Iterator<Item = [f32; 2]>) -> Option<([f32; 2], [f32; 2])> {
    let (mut min, mut max) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for p in points.filter(|p| p.iter().all(|v| v.is_finite() && v.abs() < 1e5)) {
        for i in 0..2 {
            min[i] = min[i].min(p[i]);
            max[i] = max[i].max(p[i]);
        }
    }
    min[0].is_finite().then_some((min, max))
}

fn render(w: &World, cps: &[CommandPost], footprints: &[[[f32; 2]; 3]], args: &Args, title: &str) -> Vec<u8> {
    // Extent: the playable area (AI hubs, barriers, command posts). Backdrop
    // buildings and flyer paths reach far beyond it, so they only count
    // when there is nothing else.
    let xz = |p: &[f32; 3]| [p[0], p[2]];
    let playable = w
        .layers
        .iter()
        .flat_map(|l| l.barriers.iter().flat_map(|b| b.corners()))
        .chain(w.plans.iter().flat_map(|p| p.hubs.iter().map(|h| xz(&h.position))))
        .chain(cps.iter().map(|c| xz(&c.pose.position)));
    let anything = w
        .paths
        .iter()
        .flat_map(|p| p.nodes.iter().map(|n| xz(&n.position)))
        .chain(w.instances().map(|(_, i)| xz(&i.pose.position)));
    let (min, max) = extent(playable).or_else(|| extent(anything)).unwrap_or(([-100.0; 2], [100.0; 2]));
    let (min, max) = match args.view.as_deref() {
        Some(&[x, z, r]) => ([x - r, z - r], [x + r, z + r]),
        _ => (min, max),
    };
    let mut cv = Canvas::new(args.size, min, max);

    for f in footprints {
        cv.fill(f, FOOTPRINT);
    }
    let linked: Vec<String> = cps
        .iter()
        .flat_map(|c| [&c.capture_region, &c.control_region])
        .flatten()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    for l in &w.layers {
        for r in &l.regions {
            let lname = r.name.to_ascii_lowercase();
            // Big effect volumes (sound, shadows, map bounds) only clutter the map.
            if !linked.contains(&lname)
                && (r.radius() > 60.0 || lname.starts_with("sound") || lname.starts_with("shadow"))
            {
                continue;
            }
            let colour = if linked.contains(&lname) && lname.contains("cap") {
                CAPTURE
            } else if linked.contains(&lname) {
                CONTROL
            } else {
                REGION
            };
            let c = [r.pose.position[0], r.pose.position[2]];
            match r.shape {
                RegionShape::Sphere | RegionShape::Cylinder => cv.circle(c, r.radius(), colour),
                _ => {
                    let [sx, _, sz] = r.size;
                    let pts = [[-sx, -sz], [sx, -sz], [sx, sz], [-sx, sz]].map(|[x, z]| ground(&r.pose, x, z));
                    cv.poly(&pts, colour);
                }
            }
        }
    }
    for l in &w.layers {
        for b in &l.barriers {
            cv.poly(&b.corners(), BARRIER);
        }
    }
    for p in &w.plans {
        for h in &p.hubs {
            cv.circle([h.position[0], h.position[2]], h.radius, HUB);
        }
        for c in &p.connections {
            let (a, b) = (&p.hubs[usize::from(c.start)].position, &p.hubs[usize::from(c.end)].position);
            let (pa, pb) = (cv.to_px([a[0], a[2]]), cv.to_px([b[0], b[2]]));
            let col = arc_colour(c);
            cv.line(pa, pb, col);
            if c.one_way() {
                // Arrowhead at the end.
                let (dx, dy) = (pb.0 - pa.0, pb.1 - pa.1);
                let len = (dx * dx + dy * dy).sqrt().max(1e-3);
                let (ux, uy) = (dx / len * 7.0, dy / len * 7.0);
                cv.line(pb, (pb.0 - ux - uy * 0.6, pb.1 - uy + ux * 0.6), col);
                cv.line(pb, (pb.0 - ux + uy * 0.6, pb.1 - uy - ux * 0.6), col);
            }
        }
        for h in &p.hubs {
            let at = cv.to_px([h.position[0], h.position[2]]);
            cv.dot(at, 1, ARC_SOLDIER);
        }
    }
    let spawn_team: HashMap<String, u32> =
        cps.iter().filter_map(|c| Some((c.spawn_path.as_ref()?.to_ascii_lowercase(), c.team))).collect();
    // Every mode sees every path; draw the shown layers' own paths and the
    // spawn paths of the shown posts, not other modes' routes.
    let shown: Vec<u32> = w.layers.iter().map(|l| fnv1a(&l.name)).collect();
    for p in &w.paths {
        let team = spawn_team.get(&p.name.to_ascii_lowercase()).copied();
        if team.is_none() && !shown.contains(&p.layer_hash) {
            continue;
        }
        let colour = team.map_or(PATH, |t| lighten(team_colour(t)));
        let pts: Vec<[f32; 2]> = p.nodes.iter().map(|n| [n.position[0], n.position[2]]).collect();
        for s in pts.windows(2) {
            cv.wline(s[0], s[1], colour);
        }
        for n in &p.nodes {
            let at = cv.to_px([n.position[0], n.position[2]]);
            cv.dot(at, 1, colour);
            if team.is_some() {
                // Facing tick.
                let yaw = n.yaw();
                let tip = cv.to_px([n.position[0] + 2.5 * yaw.sin(), n.position[2] + 2.5 * yaw.cos()]);
                cv.line(at, tip, colour);
            }
        }
    }
    let cp_names: Vec<String> = cps.iter().map(|c| c.name.to_ascii_lowercase()).collect();
    let mut labels: Vec<((f32, f32), String)> = Vec::new();
    for (_, i) in w.instances() {
        let at = cv.to_px([i.pose.position[0], i.pose.position[2]]);
        cv.dot(at, 1, INSTANCE);
        let want = match args.labels {
            Labels::All => true,
            Labels::Key => key_class(&i.class),
            Labels::None => false,
        };
        if want && !cp_names.contains(&i.name.to_ascii_lowercase()) {
            let short =
                ["com_item_", "com_bldg_", "tur_bldg_"].iter().find_map(|p| i.name.strip_prefix(p)).unwrap_or(&i.name);
            labels.push((at, short.to_owned()));
        }
    }
    for (at, s) in &labels {
        cv.text(at.0 as i32 + 3, at.1 as i32 - 3, s, 1, LABEL);
    }
    for cp in cps {
        let p = cp.pose.position;
        let col = team_colour(cp.team);
        let at = cv.to_px([p[0], p[2]]);
        cv.dot(at, 6, [0, 0, 0]);
        cv.dot(at, 5, col);
        let s = cp.name.to_ascii_uppercase();
        cv.text(at.0 as i32 + 8, at.1 as i32 - 7, &s, 2, col);
    }

    // Legend.
    cv.text(10, 10, title, 2, [255, 255, 255]);
    let legend: [(Rgb, &str); 14] = [
        (TEAM[1], "COMMAND POST TEAM 1"),
        (TEAM[2], "COMMAND POST TEAM 2"),
        (TEAM[0], "COMMAND POST NEUTRAL"),
        (TEAM[3], "COMMAND POST TEAM 3+ (LOCALS)"),
        (CAPTURE, "CAPTURE REGION"),
        (CONTROL, "CONTROL REGION"),
        (lighten(TEAM[1]), "SPAWN PATH, POST COLOUR (TICK = FACING)"),
        (PATH, "OTHER PATH"),
        (ARC_SOLDIER, "AI CONNECTION: INFANTRY"),
        (ARC_MIXED, "AI CONNECTION: INFANTRY + VEHICLES"),
        (ARC_VEHICLE, "AI CONNECTION: VEHICLES / FLYERS"),
        (HUB, "AI HUB (RADIUS)"),
        (BARRIER, "AI BARRIER"),
        (FOOTPRINT_EDGE, "MODEL FOOTPRINT / GREY DOT: INSTANCE"),
    ];
    for (k, (c, s)) in legend.iter().enumerate() {
        let y = 34 + k as i32 * 10;
        for dy in 0..7 {
            for dx in 0..7 {
                cv.put(10 + dx, y + dy, *c);
            }
        }
        cv.text(20, y, s, 1, LABEL);
    }
    let metres = 20.0;
    let len = (metres * cv.scale) as i32;
    let y = cv.size - 16;
    cv.line((10.0, y as f32), ((10 + len) as f32, y as f32), [255, 255, 255]);
    cv.text(14 + len, y - 3, "20 M   +X RIGHT, +Z DOWN", 1, LABEL);
    cv.px
}

fn write_png(path: &Path, rgb: &[u8], size: u32) -> Result<()> {
    let file = std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), size.max(64), size.max(64));
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header()?;
    w.write_image_data(rgb)?;
    Ok(())
}

/// 5x7 bitmap glyphs (rows top to bottom, bit 4 = leftmost column).
/// Lowercase draws as uppercase; anything unknown as a box.
fn glyph(c: char) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        ' ' => [0; 7],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        'A' => [0x0E, 0x11, 0x11, 0x11, 0x1F, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x11, 0x0A, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '_' => [0, 0, 0, 0, 0, 0, 0x1F],
        '-' => [0, 0, 0, 0x1F, 0, 0, 0],
        '+' => [0, 0x04, 0x04, 0x1F, 0x04, 0x04, 0],
        '.' => [0, 0, 0, 0, 0, 0x0C, 0x0C],
        ',' => [0, 0, 0, 0, 0x0C, 0x04, 0x08],
        ':' => [0, 0x0C, 0x0C, 0, 0x0C, 0x0C, 0],
        '/' => [0, 0x01, 0x02, 0x04, 0x08, 0x10, 0],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '=' => [0, 0, 0x1F, 0, 0x1F, 0, 0],
        _ => [0x1F, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1F],
    }
}
