//! `gctool galaxy`: load the galaxy map scene (`gc-scene`) from your
//! install, check it against the rules of both eras, and write a top-down
//! picture (`topdown.png`) and the placements (`scene.json`, no mesh data).
//!
//! The picture is a software orthographic view from above (+Y) of the
//! scene's space (the game's, right-handed): +X to the right, +Z down the
//! image. Nodes
//! are dots labelled with their ids (planets large, deep-space markers
//! small, nodes neither era uses hollow), lanes are lines (Clone Wars blue,
//! Galactic Civil War red; a lane in both eras is drawn as a pair), fleet
//! slots are small crosses (slot 1 green, slot 2 yellow).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use gc_core::Rules;
use gc_scene::{GalaxyScene, Pose};
use serde_json::{Value, json};

#[derive(clap::Args)]
pub struct Args {
    /// The `_lvl_pc` folder [default: the install's _lvl_pc].
    pub input: Option<PathBuf>,
    /// Output folder for topdown.png and scene.json.
    #[arg(long, default_value = "out/galaxy")]
    pub out: PathBuf,
}

pub fn run(a: Args) -> Result<()> {
    let lvl_dir = crate::input_or_install(a.input)?;
    let start = Instant::now();
    let scene =
        gc_scene::load_galaxy(&lvl_dir).with_context(|| format!("loading the galaxy from {}", lvl_dir.display()))?;
    let load_time = start.elapsed().as_secs_f64();
    let rules =
        gc_data::load_rules(&lvl_dir).with_context(|| format!("loading the rules from {}", lvl_dir.display()))?;

    let problems = summary(&scene, &rules, load_time);
    std::fs::create_dir_all(&a.out).with_context(|| format!("creating {}", a.out.display()))?;
    let png = a.out.join("topdown.png");
    write_png(&png, &topdown(&scene, &rules), SIZE)?;
    let json_path = a.out.join("scene.json");
    let json = serde_json::to_string_pretty(&scene_json(&scene))?;
    std::fs::write(&json_path, json + "\n").with_context(|| format!("writing {}", json_path.display()))?;
    println!("wrote {} and {}", png.display(), json_path.display());
    anyhow::ensure!(problems == 0, "{problems} problems (see above)");
    Ok(())
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

/// Print the summary and checks; returns how many checks failed.
fn summary(scene: &GalaxyScene, rules: &Rules, load_time: f64) -> usize {
    let mut problems = 0;
    let planets = scene.nodes.values().filter(|n| n.model.is_some()).count();
    let slots: usize = scene.nodes.values().map(|n| n.fleet_slots.len()).sum();
    let cameras = scene.nodes.values().filter(|n| n.camera.is_some()).count();
    let triangles: usize = scene.models.values().flat_map(|m| &m.parts).map(|p| p.indices.len() / 3).sum();
    let texels: u64 = scene.textures.values().map(|t| u64::from(t.width) * u64::from(t.height)).sum();
    println!("loaded in {:.0} ms", load_time * 1000.0);
    println!(
        "nodes: {} ({planets} with a model, {} markers), {slots} fleet slots, {cameras} cameras",
        scene.nodes.len(),
        scene.nodes.len() - planets
    );
    let prop_names: Vec<&str> = scene.props.iter().map(|p| p.name.as_str()).collect();
    println!("props: {} ({})", scene.props.len(), prop_names.join(", "));
    println!(
        "models: {} ({triangles} triangles), classes with a model: {}",
        scene.models.len(),
        scene.class_models.len()
    );
    println!("textures: {} ({:.1} Mtexels)", scene.textures.len(), texels as f64 / 1e6);
    println!("animations: {} in {} groups", scene.animations.len(), scene.animation_groups.len());
    println!("missing models: {:?}", scene.missing_models);
    println!("missing textures: {:?}", scene.missing_textures);
    for w in &scene.warnings {
        println!("warning: {w}");
    }

    // Node coverage per era.
    let mut lane_nodes = BTreeSet::new();
    for (id, era) in &rules.eras {
        let ids: BTreeSet<&str> =
            era.lanes.iter().flat_map(|(k, v)| std::iter::once(k).chain(v)).map(String::as_str).collect();
        let missing: Vec<&str> = ids.iter().copied().filter(|n| !scene.nodes.contains_key(*n)).collect();
        let no_slots: Vec<&str> =
            ids.iter().copied().filter(|n| scene.nodes.get(*n).is_some_and(|n| n.fleet_slots.is_empty())).collect();
        println!(
            "era {id}: {} lane nodes, missing from the scene: {missing:?}; without fleet slots: {no_slots:?}",
            ids.len()
        );
        problems += missing.len();
        for (team, class) in era.fleet_models.iter().enumerate() {
            match scene.model_for_class(class) {
                Some(m) => {
                    println!("  team {} fleet {class} -> model {} (radius {:.2})", team + 1, m.name, m.bounds[3])
                }
                None => {
                    println!("  team {} fleet {class}: NO MODEL", team + 1);
                    problems += 1;
                }
            }
        }
        lane_nodes.extend(ids);
    }
    let extra: Vec<&str> = scene.nodes.keys().map(String::as_str).filter(|n| !lane_nodes.contains(n)).collect();
    println!("nodes neither era uses: {extra:?}");

    // A fleet model placed by a planet's slot sits by the planet (within
    // 5 m; Endor's sit by the gas giant, 3.4 m from the moon that is the
    // node). Markers have no size; list the far slots.
    let mut worst = (0.0f32, 0.0f32, String::new());
    let mut far_markers = Vec::new();
    for n in scene.nodes.values() {
        let planet = n.model.as_ref().and_then(|m| scene.models.get(m));
        for s in &n.fleet_slots {
            let d = dist(s.translation, n.pose.translation);
            match planet {
                Some(m) if d > worst.0 => worst = (d, d / m.bounds[3].max(1e-3), n.id.clone()),
                Some(_) => {}
                None if d > 5.0 => far_markers.push(format!("{} {d:.1} m", n.id)),
                None => {}
            }
        }
    }
    far_markers.dedup_by(|a, b| a.split(' ').next() == b.split(' ').next());
    println!("fleet slots: farthest planet slot is {:.2} m ({:.1} planet radii) out ({})", worst.0, worst.1, worst.2);
    println!("marker nodes whose fleet slots sit over 5 m away: {far_markers:?}");
    if worst.0 > 5.0 {
        problems += 1;
    }

    // The sky dome is camera-centred; the galaxy backdrop spans the map.
    let farthest = |c: [f32; 3]| scene.nodes.values().map(|n| dist(n.pose.translation, c)).fold(0.0f32, f32::max);
    for p in &scene.props {
        let Some(m) = p.model.as_ref().and_then(|m| scene.models.get(m)) else { continue };
        let c = p.pose.apply([m.bounds[0], m.bounds[1], m.bounds[2]]);
        if p.class == gc_scene::SKY_DOME_CLASS {
            println!("sky dome {}: radius {:.1} m, drawn around the camera", p.name, m.bounds[3]);
        } else if m.bounds[3] > 50.0 {
            let far = farthest(c);
            let ok = far < m.bounds[3];
            println!(
                "backdrop {}: radius {:.0} m, farthest node {far:.0} m from its centre: {}",
                p.name,
                m.bounds[3],
                if ok { "encloses all nodes" } else { "DOES NOT enclose all nodes" }
            );
            problems += usize::from(!ok);
        }
    }
    problems
}

fn pose_json(p: &Pose) -> Value {
    json!({ "rotation": p.rotation, "translation": p.translation })
}

fn scene_json(s: &GalaxyScene) -> Value {
    let nodes: BTreeMap<&str, Value> = s
        .nodes
        .values()
        .map(|n| {
            let v = json!({
                "class": n.class,
                "model": n.model,
                "pose": pose_json(&n.pose),
                "fleet_slots": n.fleet_slots.iter().map(pose_json).collect::<Vec<_>>(),
                "camera": n.camera.as_ref().map(pose_json),
            });
            (n.id.as_str(), v)
        })
        .collect();
    let props: Vec<Value> = s
        .props
        .iter()
        .map(|p| json!({ "name": p.name, "class": p.class, "model": p.model, "pose": pose_json(&p.pose) }))
        .collect();
    let models: BTreeMap<&str, Value> = s
        .models
        .iter()
        .map(|(k, m)| {
            let parts: Vec<Value> = m
                .parts
                .iter()
                .map(|p| {
                    let mat = &p.material;
                    json!({
                        "vertices": p.positions.len(),
                        "triangles": p.indices.len() / 3,
                        "texture": mat.texture,
                        "normal_map": mat.normal_map,
                        "color": mat.color,
                        "transparent": mat.transparent,
                        "additive": mat.additive,
                        "alpha_mask": mat.alpha_mask,
                        "double_sided": mat.double_sided,
                        "glow": mat.glow,
                        "scroll": mat.scroll,
                    })
                })
                .collect();
            (k.as_str(), json!({ "bounds": m.bounds, "parts": parts }))
        })
        .collect();
    let textures: BTreeMap<&str, [u32; 2]> =
        s.textures.iter().map(|(k, t)| (k.as_str(), [t.width, t.height])).collect();
    let animations: BTreeMap<&str, Value> = s
        .animations
        .iter()
        .map(|(k, a)| {
            let keys = |ks: &[gc_scene::Key]| {
                ks.iter().map(|k| json!({ "time": k.time, "value": k.value })).collect::<Vec<_>>()
            };
            let v = json!({
                "duration": a.duration,
                "looping": a.looping,
                "rotation_keys": keys(&a.rotation_keys),
                "position_keys": keys(&a.position_keys),
            });
            (k.as_str(), v)
        })
        .collect();
    let groups: Vec<Value> = s
        .animation_groups
        .iter()
        .map(|g| json!({ "name": g.name, "play_at_start": g.play_at_start, "members": g.members }))
        .collect();
    json!({
        "space": "right-handed, +Y up, the game's own space",
        "nodes": nodes,
        "props": props,
        "class_models": s.class_models,
        "models": models,
        "textures": textures,
        "animations": animations,
        "animation_groups": groups,
        "missing_models": s.missing_models,
        "missing_textures": s.missing_textures,
        "warnings": s.warnings,
    })
}

const SIZE: u32 = 1024;
const BG: [u8; 3] = [8, 10, 22];
const CW: [u8; 3] = [70, 130, 255];
const GCW: [u8; 3] = [255, 70, 60];

/// An RGB canvas.
struct Canvas {
    px: Vec<u8>,
}

impl Canvas {
    fn new() -> Self {
        let mut px = Vec::with_capacity((SIZE * SIZE * 3) as usize);
        for _ in 0..SIZE * SIZE {
            px.extend(BG);
        }
        Canvas { px }
    }

    fn put(&mut self, x: i32, y: i32, c: [u8; 3]) {
        if (0..SIZE as i32).contains(&x) && (0..SIZE as i32).contains(&y) {
            let i = (y as usize * SIZE as usize + x as usize) * 3;
            self.px[i..i + 3].copy_from_slice(&c);
        }
    }

    fn disc(&mut self, cx: f32, cy: f32, r: f32, c: [u8; 3]) {
        let ri = r.ceil() as i32;
        for dy in -ri..=ri {
            for dx in -ri..=ri {
                let (x, y) = (cx.round() as i32 + dx, cy.round() as i32 + dy);
                if ((dx * dx + dy * dy) as f32) <= r * r {
                    self.put(x, y, c);
                }
            }
        }
    }

    fn ring(&mut self, cx: f32, cy: f32, r: f32, c: [u8; 3]) {
        let steps = (r * 8.0).max(16.0) as i32;
        for i in 0..steps {
            let a = i as f32 / steps as f32 * std::f32::consts::TAU;
            self.put((cx + r * a.cos()).round() as i32, (cy + r * a.sin()).round() as i32, c);
        }
    }

    fn line(&mut self, a: (f32, f32), b: (f32, f32), width: f32, c: [u8; 3]) {
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        let steps = (len * 2.0).ceil().max(1.0) as i32;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            self.disc(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, width / 2.0, c);
        }
    }

    fn cross(&mut self, x: f32, y: f32, c: [u8; 3]) {
        let (x, y) = (x.round() as i32, y.round() as i32);
        for d in -2..=2 {
            self.put(x + d, y + d, c);
            self.put(x + d, y - d, c);
        }
    }

    /// Text at 2x scale, top-left at (x, y).
    fn text(&mut self, x: i32, y: i32, s: &str, c: [u8; 3]) {
        for (i, ch) in s.chars().enumerate() {
            let g = glyph(ch);
            for (row, bits) in g.iter().enumerate() {
                for col in 0..5 {
                    if bits & (0x10 >> col) != 0 {
                        for (sx, sy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                            self.put(x + (i as i32 * 6 + col) * 2 + sx, y + row as i32 * 2 + sy, c);
                        }
                    }
                }
            }
        }
    }
}

fn text_width(s: &str) -> i32 {
    s.chars().count() as i32 * 12 - 2
}

/// A 5x7 bitmap glyph, one byte per row, bit 4 leftmost. Unknown
/// characters draw as a box; letters are drawn lowercase.
fn glyph(c: char) -> [u8; 7] {
    match c.to_ascii_lowercase() {
        '0' => [0x0e, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0e],
        '1' => [0x04, 0x0c, 0x04, 0x04, 0x04, 0x04, 0x0e],
        '2' => [0x0e, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1f],
        '3' => [0x1f, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0e],
        '4' => [0x02, 0x06, 0x0a, 0x12, 0x1f, 0x02, 0x02],
        '5' => [0x1f, 0x10, 0x1e, 0x01, 0x01, 0x11, 0x0e],
        '6' => [0x06, 0x08, 0x10, 0x1e, 0x11, 0x11, 0x0e],
        '7' => [0x1f, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0e, 0x11, 0x11, 0x0e, 0x11, 0x11, 0x0e],
        '9' => [0x0e, 0x11, 0x11, 0x0f, 0x01, 0x02, 0x0c],
        'a' => [0x00, 0x00, 0x0e, 0x01, 0x0f, 0x11, 0x0f],
        'b' => [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x1e],
        'c' => [0x00, 0x00, 0x0e, 0x10, 0x10, 0x11, 0x0e],
        'd' => [0x01, 0x01, 0x0d, 0x13, 0x11, 0x11, 0x0f],
        'e' => [0x00, 0x00, 0x0e, 0x11, 0x1f, 0x10, 0x0e],
        'f' => [0x06, 0x09, 0x08, 0x1c, 0x08, 0x08, 0x08],
        'g' => [0x00, 0x0f, 0x11, 0x11, 0x0f, 0x01, 0x0e],
        'h' => [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x11],
        'i' => [0x04, 0x00, 0x0c, 0x04, 0x04, 0x04, 0x0e],
        'j' => [0x02, 0x00, 0x06, 0x02, 0x02, 0x12, 0x0c],
        'k' => [0x10, 0x10, 0x12, 0x14, 0x18, 0x14, 0x12],
        'l' => [0x0c, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0e],
        'm' => [0x00, 0x00, 0x1a, 0x15, 0x15, 0x11, 0x11],
        'n' => [0x00, 0x00, 0x16, 0x19, 0x11, 0x11, 0x11],
        'o' => [0x00, 0x00, 0x0e, 0x11, 0x11, 0x11, 0x0e],
        'p' => [0x00, 0x00, 0x1e, 0x11, 0x1e, 0x10, 0x10],
        'q' => [0x00, 0x00, 0x0d, 0x13, 0x0f, 0x01, 0x01],
        'r' => [0x00, 0x00, 0x16, 0x19, 0x10, 0x10, 0x10],
        's' => [0x00, 0x00, 0x0e, 0x10, 0x0e, 0x01, 0x1e],
        't' => [0x08, 0x08, 0x1c, 0x08, 0x08, 0x09, 0x06],
        'u' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x13, 0x0d],
        'v' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x0a, 0x04],
        'w' => [0x00, 0x00, 0x11, 0x11, 0x15, 0x15, 0x0a],
        'x' => [0x00, 0x00, 0x11, 0x0a, 0x04, 0x0a, 0x11],
        'y' => [0x00, 0x00, 0x11, 0x11, 0x0f, 0x01, 0x0e],
        'z' => [0x00, 0x00, 0x1f, 0x02, 0x04, 0x08, 0x1f],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1f],
        '-' => [0x00, 0x00, 0x00, 0x1f, 0x00, 0x00, 0x00],
        '+' => [0x00, 0x04, 0x04, 0x1f, 0x04, 0x04, 0x00],
        '=' => [0x00, 0x00, 0x1f, 0x00, 0x1f, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x0c],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x0c, 0x04, 0x08],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        ' ' => [0; 7],
        _ => [0x1f, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1f],
    }
}

/// Render the top-down view: X right, Z down.
fn topdown(scene: &GalaxyScene, rules: &Rules) -> Vec<u8> {
    let mut c = Canvas::new();
    let pts: Vec<[f32; 3]> = scene.nodes.values().map(|n| n.pose.translation).collect();
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for p in &pts {
        for (k, v) in [p[0], p[2]].into_iter().enumerate() {
            lo[k] = lo[k].min(v);
            hi[k] = hi[k].max(v);
        }
    }
    if pts.is_empty() {
        (lo, hi) = ([-1.0; 2], [1.0; 2]);
    }
    let margin = 90.0;
    let span = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1e-3);
    let scale = (SIZE as f32 - 2.0 * margin) / span;
    let mid = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    let to_px = |p: [f32; 3]| -> (f32, f32) {
        (SIZE as f32 / 2.0 + (p[0] - mid[0]) * scale, SIZE as f32 / 2.0 + (p[2] - mid[1]) * scale)
    };

    // Lanes, each era once per pair, nudged apart where both eras share one.
    let mut lanes: BTreeMap<(String, String), [bool; 2]> = BTreeMap::new();
    let mut lane_nodes = BTreeSet::new();
    for (i, era) in ["cw", "gcw"].iter().enumerate() {
        let Some(era) = rules.eras.get(*era) else { continue };
        for (a, ns) in &era.lanes {
            lane_nodes.insert(a.clone());
            for b in ns {
                let key = if a < b { (a.clone(), b.clone()) } else { (b.clone(), a.clone()) };
                lanes.entry(key).or_default()[i] = true;
            }
        }
    }
    for ((a, b), eras) in &lanes {
        let (Some(na), Some(nb)) = (scene.nodes.get(a), scene.nodes.get(b)) else { continue };
        let (pa, pb) = (to_px(na.pose.translation), to_px(nb.pose.translation));
        let len = ((pb.0 - pa.0).powi(2) + (pb.1 - pa.1).powi(2)).sqrt().max(1e-3);
        let n = (-(pb.1 - pa.1) / len, (pb.0 - pa.0) / len);
        let both = eras[0] && eras[1];
        for (i, colour) in [CW, GCW].into_iter().enumerate() {
            if !eras[i] {
                continue;
            }
            let off = if both { if i == 0 { 1.5 } else { -1.5 } } else { 0.0 };
            c.line((pa.0 + n.0 * off, pa.1 + n.1 * off), (pb.0 + n.0 * off, pb.1 + n.1 * off), 2.0, colour);
        }
    }

    // Nodes, fleet slots, labels.
    let mut placed: Vec<(i32, i32, i32, i32)> = Vec::new();
    for n in scene.nodes.values() {
        let (x, y) = to_px(n.pose.translation);
        let used = lane_nodes.contains(&n.id);
        let (r, colour) = if n.model.is_some() { (5.0, [240, 240, 240]) } else { (3.0, [190, 190, 200]) };
        if used {
            c.disc(x, y, r, colour);
        } else {
            c.ring(x, y, r + 1.0, [130, 130, 140]);
        }
        for (i, s) in n.fleet_slots.iter().enumerate() {
            let (sx, sy) = to_px(s.translation);
            c.cross(sx, sy, if i == 0 { [90, 230, 90] } else { [240, 220, 60] });
        }
        // Keep labels off the dots.
        let (xi, yi) = (x.round() as i32, y.round() as i32);
        placed.push((xi - 6, yi - 6, xi + 7, yi + 7));
    }
    for n in scene.nodes.values() {
        let (x, y) = to_px(n.pose.translation);
        let (w, h) = (text_width(&n.id), 14);
        let candidates =
            [(8, -7), (-8 - w, -7), (-w / 2, 8), (-w / 2, -22), (8, 6), (-8 - w, 6), (8, -20), (-8 - w, -20)];
        let overlaps =
            |r: (i32, i32, i32, i32)| placed.iter().any(|p| r.0 < p.2 && p.0 < r.2 && r.1 < p.3 && p.1 < r.3);
        let (xi, yi) = (x.round() as i32, y.round() as i32);
        let rect = |(dx, dy): (i32, i32)| (xi + dx, yi + dy, xi + dx + w, yi + dy + h);
        let pick = candidates.iter().map(|&d| rect(d)).find(|&r| !overlaps(r)).unwrap_or_else(|| rect(candidates[0]));
        placed.push(pick);
        let colour = if lane_nodes.contains(&n.id) { [235, 235, 235] } else { [140, 140, 150] };
        c.text(pick.0, pick.1, &n.id, colour);
    }

    // Legend.
    c.text(16, 16, "galaxy map, top view from +y (x right, z down)", [200, 200, 210]);
    c.line((16.0, 44.0), (56.0, 44.0), 2.0, CW);
    c.text(64, 37, "cw lanes", CW);
    c.line((180.0, 44.0), (220.0, 44.0), 2.0, GCW);
    c.text(228, 37, "gcw lanes", GCW);
    c.cross(370.0, 44.0, [90, 230, 90]);
    c.cross(380.0, 44.0, [240, 220, 60]);
    c.text(392, 37, "fleet slots 1, 2", [200, 200, 210]);
    c.ring(600.0, 44.0, 4.0, [130, 130, 140]);
    c.text(612, 37, "node no era uses", [140, 140, 150]);
    c.text(16, SIZE as i32 - 30, &format!("1 px = {:.2} m", 1.0 / scale), [150, 150, 160]);
    c.px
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
