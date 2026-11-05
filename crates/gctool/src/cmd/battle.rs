//! `gctool battle`: load a mission's battle map with `battle_scene` (render
//! data, colliders, command posts, AI graph, unit stats), print a summary
//! and the load time, run the scene checks, and draw the map from above:
//! colliders by what they block, AI barriers, the AI graph, capture
//! regions, command posts and spawn points.
//!
//! `--arena` does the same for `battle_scene::test_arena`, no install needed.
//!
//! Eras (`docs/design/clone-wars.md` 9): `--era cw|gcw`, the Clone Wars by
//! default (`tat2c_con`, with the B1 the mission does not add, so
//! `--verbose` lists it). A positional mission wins: without `--era` it
//! takes the era made for it (`tat2g_con` is the GCW). `--arena` is the GCW
//! arena, or the Clone Wars one with `--era cw`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use battle_scene::{BattleScene, LoadOptions, Owner, Shape, VolumeShape, check, geom};
use battle_sim::Era;

/// The era `gctool battle` loads when nothing else says.
pub const DEFAULT_ERA: &str = "cw";

#[derive(clap::Args)]
pub struct Args {
    /// Mission script name [default: the era's: tat2c_con, or tat2g_con with --era gcw].
    pub mission: Option<String>,
    /// Era: cw (the Clone Wars) or gcw (the Galactic Civil War)
    /// [default: cw, or the era made for the mission]
    #[arg(long)]
    pub era: Option<String>,
    /// The `_lvl_pc` folder [default: the install's _lvl_pc].
    #[arg(long)]
    pub lvl_dir: Option<PathBuf>,
    /// Output folder for the top-down picture.
    #[arg(long, default_value = "out/battle")]
    pub out: PathBuf,
    /// Picture size in pixels.
    #[arg(long, default_value_t = 2048)]
    pub size: u32,
    /// Draw the whole map instead of the play area.
    #[arg(long)]
    pub full: bool,
    /// Draw only around a point, `x,z,radius` in metres; adds model
    /// wireframes and hub names.
    #[arg(long, value_parser = parse_view)]
    pub view: Option<[f32; 3]>,
    /// Skip models and textures (colliders and gameplay only).
    #[arg(long)]
    pub headless: bool,
    /// Use the synthetic test arena instead of a mission.
    #[arg(long)]
    pub arena: bool,
    /// Print every warning, every collider-owning class and every unit's numbers.
    #[arg(long)]
    pub verbose: bool,
}

/// The mission to load (`None`: the test arena) and the era it is loaded
/// in (`None`: no era, the scene as before eras).
pub fn choose(era: Option<&str>, mission: Option<&str>, arena: bool) -> Result<(Option<String>, Option<Era>)> {
    let named = era.map(|k| Era::named(k).with_context(|| format!("unknown era {k:?} (cw or gcw)"))).transpose()?;
    Ok(match (named, mission, arena) {
        (Some(e), _, true) => (None, Some(e).filter(|e| e.fits(&battle_scene::test_arena_cw()))),
        (None, _, true) => (None, None),
        (Some(e), Some(m), false) => (Some(m.to_owned()), Some(e)),
        (None, Some(m), false) => (Some(m.to_owned()), Era::for_mission(m)),
        (Some(e), None, false) => (Some(e.mission.clone()), Some(e)),
        (None, None, false) => {
            let e = Era::named(DEFAULT_ERA).context("the default era")?;
            (Some(e.mission.clone()), Some(e))
        }
    })
}

pub fn run(a: Args) -> Result<()> {
    let (mission, era) = choose(a.era.as_deref(), a.mission.as_deref(), a.arena)?;
    let scene = match &mission {
        None if era.is_some() => battle_scene::test_arena_cw(),
        None => battle_scene::test_arena(),
        Some(mission) => {
            let dir = crate::input_or_install(a.lvl_dir.clone())?;
            let options = LoadOptions { render: !a.headless, textures: !a.headless };
            // The era's extra classes (the B1) only when it has any; else
            // the mission exactly as before eras.
            let extra: Vec<&str> = era.as_ref().map(|e| e.extra_classes()).unwrap_or_default();
            battle_scene::load_battle_with_classes(&dir, mission, &options, &extra)
                .with_context(|| format!("loading {mission}"))?
        }
    };
    match &era {
        Some(e) if e.fits(&scene) => println!("era: {} (player side {})", e.name, e.player_side),
        Some(e) => println!("era: {} does not fit {} (sides {:?})", e.name, scene.mission, e.sides.keys()),
        None => println!("era: none"),
    }
    print_summary(&scene, a.verbose);
    let report = check::check(&scene);
    print_check(&report);
    std::fs::create_dir_all(&a.out).with_context(|| format!("creating {}", a.out.display()))?;
    let png = a.out.join(format!("{}.png", if a.arena { "arena" } else { scene.mission.as_str() }));
    let png = if a.arena && era.is_some() { a.out.join("arena_cw.png") } else { png };
    let view = match a.view {
        Some([x, z, r]) => geom::Aabb::new([x - r, 0.0, z - r], [x + r, 0.0, z + r]),
        None if a.full => scene.bounds,
        None => scene.play_area,
    };
    let px = render(&scene, view, a.size, a.view.is_some());
    write_png(&png, &px, a.size.max(64))?;
    println!("wrote {}", png.display());
    if !report.ok() {
        bail!("{} check problems", report.problems().len());
    }
    Ok(())
}

fn parse_view(v: &str) -> std::result::Result<[f32; 3], String> {
    let n = v.split(',').map(|t| t.trim().parse::<f32>()).collect::<std::result::Result<Vec<f32>, _>>();
    match n.map_err(|e| e.to_string())?[..] {
        [x, z, r] if r > 0.0 => Ok([x, z, r]),
        _ => Err("expected x,z,radius".into()),
    }
}

fn secs(d: std::time::Duration) -> String {
    format!("{:.3}s", d.as_secs_f64())
}

fn print_summary(s: &BattleScene, verbose: bool) {
    println!("battle {} on {}", s.mission, s.map);
    let t = &s.timings;
    println!(
        "load {} (mission {}, read {}, index {}, models {}, textures {}, colliders {}, gameplay {})",
        secs(t.total),
        secs(t.mission),
        secs(t.read),
        secs(t.index),
        secs(t.models),
        secs(t.textures),
        secs(t.colliders),
        secs(t.gameplay)
    );
    let r = &s.render;
    let tris: usize = r.models.values().flat_map(|m| &m.parts).map(|p| p.indices.len() / 3).sum();
    let tex_bytes: usize = r.textures.values().map(|t| t.rgba.len()).sum();
    let visible = r.instances.iter().filter(|i| i.visible).count();
    let with_model = r.instances.iter().filter(|i| i.model.is_some()).count();
    println!(
        "render: {} instances ({} with a model, {} visible), {} models ({} triangles), {} textures ({:.1} MB RGBA), sky {:?}",
        r.instances.len(),
        with_model,
        visible,
        r.models.len(),
        tris,
        r.textures.len(),
        tex_bytes as f64 / 1e6,
        r.sky
    );
    if let Some(t) = &r.terrain {
        let layers: Vec<String> = t
            .layers
            .iter()
            .filter(|l| !l.name.is_empty())
            .map(|l| format!("{}{}@{}", l.name, if l.texture.is_some() { "" } else { "(missing)" }, l.scale))
            .collect();
        println!(
            "terrain: {} vertices, {} triangles, layers {}, detail {:?}",
            t.positions.len(),
            t.indices.len() / 3,
            layers.join(" "),
            t.detail_texture
        );
    }
    if !r.missing_models.is_empty() {
        println!("missing models ({}): {}", r.missing_models.len(), join(r.missing_models.iter(), 12));
    }
    if !r.missing_textures.is_empty() {
        println!("missing textures ({}): {}", r.missing_textures.len(), join(r.missing_textures.iter(), 12));
    }

    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    let mut by_block: BTreeMap<String, usize> = BTreeMap::new();
    let mut tri_count = 0;
    for c in &s.colliders {
        let k = match &c.shape {
            Shape::TriMesh { triangles, .. } => {
                tri_count += triangles.len();
                "trimesh"
            }
            Shape::Cuboid { .. } => "cuboid",
            Shape::Ball { .. } => "ball",
            Shape::Cylinder { .. } => "cylinder",
            Shape::HeightField(_) => "heightfield",
        };
        *kinds.entry(k).or_default() += 1;
        *by_block.entry(blocks_label(c.blocks)).or_default() += 1;
    }
    println!(
        "colliders: {} ({}; {} mesh triangles); blocks: {}",
        s.colliders.len(),
        kinds.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", "),
        tri_count,
        by_block.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", ")
    );
    if verbose {
        let mut owners: BTreeMap<&str, usize> = BTreeMap::new();
        for c in &s.colliders {
            if let Owner::Instance(i) = c.owner {
                *owners.entry(s.render.instances[i].class.as_str()).or_default() += 1;
            }
        }
        for (class, n) in owners {
            println!("  {class:<36} {n}");
        }
    }
    let soldier_barriers = s.barriers.iter().filter(|b| b.blocks_soldiers()).count();
    println!("barriers: {} ({} keep soldiers out)", s.barriers.len(), soldier_barriers);
    let b = &s.bounds;
    let p = &s.play_area;
    println!(
        "bounds: x {:.0}..{:.0} y {:.1}..{:.1} z {:.0}..{:.0}; play area x {:.0}..{:.0} z {:.0}..{:.0}",
        b.min[0], b.max[0], b.min[1], b.max[1], b.min[2], b.max[2], p.min[0], p.max[0], p.min[2], p.max[2]
    );

    println!("command posts ({}):", s.command_posts.len());
    for cp in s.command_posts.iter().chain(&s.other_posts) {
        let objective = s.command_posts.iter().any(|c| std::ptr::eq(c, cp));
        let cap = cp.capture.as_ref().map_or("-".to_owned(), |v| format!("{} {}", v.name, shape_label(&v.shape)));
        println!(
            "  {:<8} team {} ({:7.1} {:5.1} {:7.1}) capture {cap}, {} spawns{}",
            cp.name,
            cp.team,
            cp.pose.translation[0],
            cp.pose.translation[1],
            cp.pose.translation[2],
            cp.spawns.len(),
            if objective { "" } else { "  (not in the objective)" }
        );
    }
    let mut region_kinds: BTreeMap<String, usize> = BTreeMap::new();
    for r in &s.regions {
        *region_kinds.entry(format!("{:?}", r.kind).to_lowercase()).or_default() += 1;
    }
    println!(
        "regions: {} ({})",
        s.regions.len(),
        region_kinds.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", ")
    );
    let jumps = s.nav.links.iter().filter(|l| l.jump || l.jet_jump).count();
    let one_way = s.nav.links.iter().filter(|l| l.one_way).count();
    println!(
        "nav: {} hubs, {} soldier connections ({} one-way, {} jump)",
        s.nav.hubs.len(),
        s.nav.links.len(),
        one_way,
        jumps
    );
    let mut hint_kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for h in &s.hints {
        *hint_kinds.entry(h.kind.name()).or_default() += 1;
    }
    println!(
        "hints: {} ({})",
        s.hints.len(),
        hint_kinds.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", ")
    );
    let c = &s.conquest;
    println!(
        "conquest: attacker {} defender {}, bleed {:.3}/s, defeat timer {} s, spawn delay {:?}",
        c.attacking_team, c.defending_team, c.bleed_rate, c.defeat_timer_seconds, c.spawn_delay
    );
    println!("teams:");
    for t in &s.teams {
        let classes: Vec<&str> = t.classes.iter().map(|c| c.class.as_str()).collect();
        println!(
            "  {} {:<6} units {:>2} tickets {:>3}  {}{}",
            t.id,
            t.name.as_deref().unwrap_or("-"),
            t.units,
            t.tickets,
            classes.join(" "),
            t.hero.as_ref().map(|h| format!(" + {h}")).unwrap_or_default()
        );
    }
    println!("units ({}):", s.units.len());
    for u in s.units.values() {
        let so = &u.soldier;
        println!(
            "  {:<24} team {} hp {:>4} run {:.2} strafe {:.2} sprint {:.2} jump {:.2} eye {:.1}/{:.1}/{:.1} model {} fp {}{}",
            u.class,
            u.team,
            so.health,
            so.run_speed,
            so.strafe_speed,
            so.sprint_speed(),
            so.jump_height,
            so.eye_stand,
            so.eye_crouch,
            so.eye_prone,
            so.model.as_deref().unwrap_or("-"),
            so.first_person_model.as_deref().unwrap_or("-"),
            if so.defaulted.is_empty() { String::new() } else { format!(" defaulted {:?}", so.defaulted) }
        );
        let weapons = if verbose { &u.weapons[..] } else { &u.weapons[..u.weapons.len().min(1)] };
        for w in weapons {
            let ord = w.ordnance.as_ref();
            println!(
                "      slot {} ch {} {:<32} {:>5.2}/s clip {:>3} reload {:.2}s spread {:.3}+{:.2} cap {:.2} rec {:.1}/s zoom {:.1} range {:.0}/{:.0} dmg {:>5} vel {:>4} grav {:.2} {}",
                w.slot,
                w.channel,
                w.class,
                w.fire_rate,
                w.clip_size,
                w.reload_time,
                w.spread_yaw,
                w.spread_per_shot,
                w.spread_limit,
                w.spread_recover_rate,
                w.zoom_max,
                w.optimal_range,
                w.max_range,
                ord.map_or(0.0, |o| o.damage),
                ord.map_or(0.0, |o| o.velocity),
                ord.map_or(0.0, |o| o.gravity),
                ord.map_or("-".to_owned(), |o| format!("{} ({})", o.class, o.label)),
            );
        }
    }
    if !s.warnings.is_empty() {
        println!("warnings ({}):", s.warnings.len());
        let n = if verbose { s.warnings.len() } else { 15 };
        for w in s.warnings.iter().take(n) {
            println!("  {w}");
        }
        if s.warnings.len() > n {
            println!("  ... {} more (--verbose)", s.warnings.len() - n);
        }
    }
}

fn print_check(r: &battle_scene::CheckReport) {
    let problems = r.problems();
    println!(
        "checks: {} spawn points ({} raised onto a floor), {} hubs on a floor over 1 m up, {} problems{}",
        r.spawn_points,
        r.raised_spawns,
        r.raised_hubs,
        problems.len(),
        if problems.is_empty() {
            " (spawns clear and above ground, hubs clear, posts in their capture regions, colliders sane)"
        } else {
            ":"
        }
    );
    for p in problems.iter().take(40) {
        println!("  {p}");
    }
}

fn join<'a>(it: impl Iterator<Item = &'a String>, max: usize) -> String {
    let v: Vec<&String> = it.collect();
    let mut s = v.iter().take(max).map(|s| s.as_str()).collect::<Vec<_>>().join(", ");
    if v.len() > max {
        s.push_str(&format!(", ... {} more", v.len() - max));
    }
    s
}

fn blocks_label(b: battle_scene::Blocks) -> String {
    let mut s = String::new();
    for (on, c) in [(b.soldier, 's'), (b.bullet, 'b'), (b.vehicle, 'v')] {
        if on {
            s.push(c);
        }
    }
    if s.is_empty() { "-".into() } else { s }
}

fn shape_label(s: &VolumeShape) -> String {
    match s {
        VolumeShape::Box { half_extents: h } => format!("box {:.1}x{:.1}x{:.1}", h[0] * 2.0, h[1] * 2.0, h[2] * 2.0),
        VolumeShape::Sphere { radius } => format!("sphere r {radius:.1}"),
        VolumeShape::Cylinder { radius, half_height } => format!("cylinder r {radius:.1} h {:.1}", half_height * 2.0),
    }
}

type Rgb = [u8; 3];

const BG: Rgb = [24, 22, 20];
const GROUND: Rgb = [48, 42, 34];
/// Blocks soldiers and bullets.
const SOLID: Rgb = [205, 200, 190];
/// Blocks soldiers only (invisible walls, furniture primitives).
const SOLDIER_ONLY: Rgb = [245, 150, 40];
/// Blocks bullets but not soldiers.
const BULLET_ONLY: Rgb = [60, 200, 235];
const BARRIER: Rgb = [120, 70, 150];
const HUB: Rgb = [70, 160, 85];
const LINK: Rgb = [80, 210, 100];
const LINK_JUMP: Rgb = [255, 255, 120];
const HINT: Rgb = [150, 120, 90];
const MODEL: Rgb = [90, 95, 150];
const LABEL: Rgb = [230, 230, 230];
const TEAM: [Rgb; 4] = [[225, 225, 225], [235, 75, 60], [70, 125, 245], [90, 220, 120]];

fn team_colour(team: u32) -> Rgb {
    TEAM[(team as usize).min(3)]
}

struct Canvas {
    size: i32,
    px: Vec<u8>,
    cx: f32,
    cz: f32,
    scale: f32,
}

impl Canvas {
    fn new(size: u32, min: [f32; 2], max: [f32; 2]) -> Self {
        let size = size.max(64) as i32;
        let ext = (max[0] - min[0]).max(max[1] - min[1]).max(1.0) * 1.04;
        Self {
            size,
            px: BG.repeat((size * size) as usize),
            cx: (min[0] + max[0]) / 2.0,
            cz: (min[1] + max[1]) / 2.0,
            scale: size as f32 / ext,
        }
    }

    /// World x, z to pixels: +X right, +Z down.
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

    fn dot(&mut self, p: [f32; 2], r: i32, c: Rgb) {
        let (x, y) = self.to_px(p);
        let (x, y) = (x.round() as i32, y.round() as i32);
        for dy in -r..=r {
            for dx in -r..=r {
                if dx * dx + dy * dy <= r * r + r / 2 {
                    self.put(x + dx, y + dy, c);
                }
            }
        }
    }

    fn line(&mut self, a: [f32; 2], b: [f32; 2], c: Rgb) {
        let (a, b) = (self.to_px(a), self.to_px(b));
        if !(a.0.is_finite() && a.1.is_finite() && b.0.is_finite() && b.1.is_finite()) {
            return;
        }
        let n = (b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil().clamp(1.0, 8192.0) as i32;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            self.put((a.0 + (b.0 - a.0) * t).round() as i32, (a.1 + (b.1 - a.1) * t).round() as i32, c);
        }
    }

    fn poly(&mut self, pts: &[[f32; 2]], c: Rgb) {
        for i in 0..pts.len() {
            self.line(pts[i], pts[(i + 1) % pts.len()], c);
        }
    }

    /// Fill a convex polygon given in world coordinates.
    fn fill(&mut self, pts: &[[f32; 2]], c: Rgb) {
        let p: Vec<(f32, f32)> = pts.iter().map(|&q| self.to_px(q)).collect();
        if p.iter().any(|q| !(q.0.is_finite() && q.1.is_finite())) {
            return;
        }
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
                for x in lo.round().max(-1.0) as i32..=hi.round().min(self.size as f32) as i32 {
                    self.put(x, y, c);
                }
            }
        }
    }

    fn text(&mut self, x: i32, y: i32, s: &str, scale: i32, c: Rgb) {
        for (col, off) in [([0, 0, 0], 1), (c, 0)] {
            let mut cx = x + off;
            for ch in s.chars() {
                for (row, bits) in glyph(ch).iter().enumerate() {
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

/// Convex hull (x, z) of points, counter-clockwise (monotone chain).
fn hull(mut pts: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    pts.retain(|p| p[0].is_finite() && p[1].is_finite());
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut out: Vec<[f32; 2]> = Vec::new();
    for pass in 0..2 {
        let start = out.len();
        let iter: Box<dyn Iterator<Item = &[f32; 2]>> =
            if pass == 0 { Box::new(pts.iter()) } else { Box::new(pts.iter().rev()) };
        for &p in iter {
            while out.len() >= start + 2 && cross(out[out.len() - 2], out[out.len() - 1], p) <= 0.0 {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
    }
    out
}

/// The ground footprint of a collider: one convex polygon per primitive,
/// one per triangle for meshes.
fn footprints(shape: &Shape, pose: &battle_scene::Pose) -> Vec<Vec<[f32; 2]>> {
    let xz = |p: [f32; 3]| [p[0], p[2]];
    let box_pts = |h: [f32; 3]| {
        let mut v = Vec::new();
        for i in 0..8 {
            let s = |b: usize| if i & b != 0 { 1.0 } else { -1.0 };
            v.push(xz(pose.apply([s(1) * h[0], s(2) * h[1], s(4) * h[2]])));
        }
        v
    };
    match shape {
        Shape::Cuboid { half_extents } => vec![hull(box_pts(*half_extents))],
        Shape::Ball { radius } => {
            let c = pose.translation;
            vec![
                (0..24)
                    .map(|i| {
                        let t = i as f32 / 24.0 * std::f32::consts::TAU;
                        [c[0] + radius * t.cos(), c[2] + radius * t.sin()]
                    })
                    .collect(),
            ]
        }
        Shape::Cylinder { half_height, radius } => {
            let mut v = Vec::new();
            for y in [-half_height, *half_height] {
                for i in 0..24 {
                    let t = i as f32 / 24.0 * std::f32::consts::TAU;
                    v.push(xz(pose.apply([radius * t.cos(), y, radius * t.sin()])));
                }
            }
            vec![hull(v)]
        }
        Shape::TriMesh { vertices, triangles } => triangles
            .iter()
            .filter_map(|t| {
                let v = |i: u32| vertices.get(i as usize).map(|&p| xz(pose.apply(p)));
                Some(vec![v(t[0])?, v(t[1])?, v(t[2])?])
            })
            .collect(),
        Shape::HeightField(_) => vec![],
    }
}

fn render(s: &BattleScene, view: geom::Aabb, size: u32, detail: bool) -> Vec<u8> {
    let mut cv = Canvas::new(size, [view.min[0], view.min[2]], [view.max[0], view.max[2]]);
    if let Some(h) = s.heightfield() {
        let [w, d] = h.size();
        let (x0, z0) = (h.min[0], h.min[1]);
        cv.fill(&[[x0, z0], [x0 + w, z0], [x0 + w, z0 + d], [x0, z0 + d]], GROUND);
    }
    for b in &s.barriers {
        cv.poly(&b.corners, BARRIER);
    }
    // Colliders: lowest first so roofs and tall walls end up on top; solid
    // last so it is not hidden by the single-purpose ones.
    let mut order: Vec<&battle_scene::Collider> = s.colliders.iter().filter(|c| c.owner != Owner::Terrain).collect();
    order.sort_by(|a, b| {
        let rank = |c: &battle_scene::Collider| u8::from(c.blocks.soldier && c.blocks.bullet);
        rank(a).cmp(&rank(b)).then(a.aabb.max[1].total_cmp(&b.aabb.max[1]))
    });
    for c in order {
        let colour = match (c.blocks.soldier, c.blocks.bullet) {
            (true, true) => SOLID,
            (true, false) => SOLDIER_ONLY,
            (false, true) => BULLET_ONLY,
            (false, false) => continue,
        };
        let edge = colour.map(|v| (v as f32 * 0.6) as u8);
        for f in footprints(&c.shape, &c.pose) {
            cv.fill(&f, colour);
            if matches!(c.shape, Shape::TriMesh { .. }) {
                // Walls project to slivers; their edges keep them visible.
                cv.poly(&f, colour);
            } else {
                cv.poly(&f, edge);
            }
        }
    }
    if detail {
        // Model wireframes: what the game draws, to compare with the colliders.
        for inst in s.render.instances.iter().filter(|i| i.visible) {
            let Some(m) = s.render.model_of(inst) else { continue };
            let c = inst.pose.translation;
            let r = m.bounds[3] + geom::length([m.bounds[0], m.bounds[1], m.bounds[2]]);
            if c[0] + r < view.min[0] || c[0] - r > view.max[0] || c[2] + r < view.min[2] || c[2] - r > view.max[2] {
                continue;
            }
            for part in &m.parts {
                for t in part.indices.as_chunks::<3>().0 {
                    let v: Vec<[f32; 2]> = t
                        .iter()
                        .filter_map(|&i| part.positions.get(i as usize))
                        .map(|&p| {
                            let w = inst.pose.apply(p);
                            [w[0], w[2]]
                        })
                        .collect();
                    if v.len() == 3 {
                        cv.poly(&v, MODEL);
                    }
                }
            }
        }
    }
    let px_m = cv.scale;
    for l in &s.nav.links {
        let (a, b) = (&s.nav.hubs[l.from].position, &s.nav.hubs[l.to].position);
        cv.line([a[0], a[2]], [b[0], b[2]], if l.jump || l.jet_jump { LINK_JUMP } else { LINK });
    }
    for h in &s.nav.hubs {
        let n = 20;
        let pts: Vec<[f32; 2]> = (0..n)
            .map(|i| {
                let t = i as f32 / n as f32 * std::f32::consts::TAU;
                [h.position[0] + h.radius * t.cos(), h.position[2] + h.radius * t.sin()]
            })
            .collect();
        cv.poly(&pts, HUB);
        if detail {
            let (x, y) = cv.to_px([h.position[0], h.position[2]]);
            cv.text(x as i32 + 4, y as i32 + 4, &h.name, 1, HUB);
        }
    }
    for h in &s.hints {
        cv.dot([h.pose.translation[0], h.pose.translation[2]], 1, HINT);
    }
    for cp in s.command_posts.iter().chain(&s.other_posts) {
        let colour = team_colour(cp.team);
        if let Some(v) = &cp.capture {
            let h = match v.shape {
                VolumeShape::Box { half_extents } => half_extents,
                VolumeShape::Sphere { radius } => [radius; 3],
                VolumeShape::Cylinder { radius, half_height } => [radius, half_height, radius],
            };
            let corners = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(|[a, b]| {
                let p = v.pose.apply([a * h[0], 0.0, b * h[2]]);
                [p[0], p[2]]
            });
            cv.poly(&corners, colour);
        }
        for sp in &cp.spawns {
            let p = [sp.position[0], sp.position[2]];
            cv.dot(p, 3, colour);
            let tip = [p[0] + sp.yaw.sin() * 1.6, p[1] + sp.yaw.cos() * 1.6];
            cv.line(p, tip, [255, 255, 255]);
        }
        let p = [cp.pose.translation[0], cp.pose.translation[2]];
        cv.dot(p, 7, colour);
        cv.dot(p, 3, [0, 0, 0]);
        let (x, y) = cv.to_px(p);
        cv.text(x as i32 + 10, y as i32 - 8, &cp.name, 2, LABEL);
    }
    // Legend and scale.
    let legend: [(Rgb, &str); 8] = [
        (SOLID, "BLOCKS SOLDIERS AND BULLETS"),
        (SOLDIER_ONLY, "BLOCKS SOLDIERS ONLY"),
        (BULLET_ONLY, "BLOCKS BULLETS ONLY"),
        (BARRIER, "AI BARRIER"),
        (LINK, "AI GRAPH (HUB CIRCLES)"),
        (TEAM[1], "TEAM 1 POST, CAPTURE, SPAWNS"),
        (TEAM[2], "TEAM 2 POST, CAPTURE, SPAWNS"),
        (HINT, "HINT NODES"),
    ];
    let mut y = 12;
    cv.text(12, y, &format!("{} {}", s.mission, s.map), 2, LABEL);
    y += 22;
    for (c, label) in legend {
        for dy in 0..10 {
            for dx in 0..18 {
                cv.put(12 + dx, y + dy, c);
            }
        }
        cv.text(36, y + 1, label, 1, LABEL);
        y += 14;
    }
    let len = (20.0 * px_m).round() as i32;
    let yb = cv.size - 20;
    for dx in 0..=len {
        cv.put(12 + dx, yb, [255, 255, 255]);
        cv.put(12 + dx, yb + 1, [255, 255, 255]);
    }
    cv.text(18 + len, yb - 4, "20 M   +X RIGHT, +Z DOWN", 1, LABEL);
    cv.px
}

fn write_png(path: &Path, rgb: &[u8], size: u32) -> Result<()> {
    let file = std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), size, size);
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
        _ => [0x1F, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1F],
    }
}

#[cfg(test)]
mod era_tests {
    use super::*;

    /// The Clone Wars by default; the positional mission wins; the arena
    /// stays GCW unless the Clone Wars are named.
    #[test]
    fn the_era_flag() {
        let name = |c: (Option<String>, Option<Era>)| (c.0, c.1.map(|e| e.name));
        let cw = Some("Clone Wars".to_string());
        let gcw = Some("Galactic Civil War".to_string());
        assert_eq!(name(choose(None, None, false).unwrap()), (Some("tat2c_con".into()), cw.clone()));
        assert_eq!(name(choose(Some("gcw"), None, false).unwrap()), (Some("tat2g_con".into()), gcw.clone()));
        assert_eq!(name(choose(None, Some("tat2g_con"), false).unwrap()), (Some("tat2g_con".into()), gcw));
        assert_eq!(name(choose(Some("cw"), Some("tat2c_con"), false).unwrap()), (Some("tat2c_con".into()), cw.clone()));
        assert_eq!(name(choose(None, Some("kas2c_con"), false).unwrap()), (Some("kas2c_con".into()), None));
        assert_eq!(name(choose(None, None, true).unwrap()), (None, None));
        assert_eq!(name(choose(Some("gcw"), None, true).unwrap()), (None, None));
        assert_eq!(name(choose(Some("cw"), None, true).unwrap()), (None, cw));
        assert!(choose(Some("ww2"), None, false).is_err());
    }
}
