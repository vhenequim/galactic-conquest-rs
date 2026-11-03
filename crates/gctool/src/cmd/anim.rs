//! `gctool anim`: list and check animation banks (`zaa_`) and their
//! skeletons (`zaf_`), and pose a model with a clip into preview PNGs.
//!
//! Without `--pose`, every bank in the input is decoded; `--list` prints one
//! line per clip (hash, resolved name, frames, seconds, bones, flags). The
//! end-of-run report counts banks, clips, names resolved by
//! [`NameTable::standard`], skeletons, how many clip bones each bank's own
//! `zaf_` covers, and failures; the run exits with an error when anything
//! failed.
//!
//! `--pose <model> <clip> <frames> --skel-from <lvl>` looks the clip up by
//! name or hex hash in the input's banks, the model and its `skel` in the
//! `--skel-from` file, and writes `<out>/<model>__<clip>.png`: one column per
//! frame, rows side / front / three-quarter view, all at one scale. Left
//! limbs are blue, right limbs red, so alternating legs are easy to see.
//! `<frames>` is a comma list (`0,5,10`), `all`, or `<n>x` for n frames
//! spread evenly over the clip. The input defaults to the install's
//! `ingame.lvl`. Horizontal root motion is removed so the character stays
//! in frame (`--root-motion` keeps it); each moving translation track is
//! printed with its travel and speed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use swbf_assets::anim::{self, AnimBank, AnimSkeleton, NameTable, names::zero_crc};
use swbf_assets::model::{self, Model, Skeleton, gltf::to_gltf_space};
use ucfb::Chunk;

#[derive(clap::Args)]
pub struct Args {
    /// A .lvl file or a folder of them [default: the install's _lvl_pc].
    pub input: Option<PathBuf>,
    /// Print one line per clip.
    #[arg(long)]
    pub list: bool,
    /// Only banks whose name contains this (case-insensitive).
    #[arg(long)]
    pub filter: Option<String>,
    /// Pose MODEL with CLIP (name or 0x hash) at FRAMES and write a PNG.
    #[arg(long, num_args = 3, value_names = ["MODEL", "CLIP", "FRAMES"])]
    pub pose: Option<Vec<String>>,
    /// The .lvl holding the model and its skel (for --pose).
    #[arg(long)]
    pub skel_from: Option<PathBuf>,
    /// Output folder for --pose PNGs.
    #[arg(long, default_value = "out/anim")]
    pub out: PathBuf,
    /// Keep the clip's horizontal root travel in --pose sheets (by default
    /// the character is held in place so the views stay comparable).
    #[arg(long)]
    pub root_motion: bool,
    /// Pixel size of one view in --pose sheets.
    #[arg(long, default_value_t = 200)]
    pub size: u32,
}

pub fn run(args: Args) -> Result<()> {
    if let Some(pose) = &args.pose {
        return run_pose(&args, pose);
    }
    let input = crate::input_or_install(args.input.clone())?;
    let filter = args.filter.as_deref().map(str::to_ascii_lowercase);
    let mut r = Report::default();
    for path in crate::lvl_files(&input)?.iter().filter(|p| !skipped(p)) {
        let bytes = crate::read_file(path)?;
        let Ok(root) = Chunk::root(&bytes) else { continue };
        let (banks, skels, errors) = load(root, filter.as_deref());
        r.failures.extend(errors.into_iter().map(|e| format!("{}: {e}", path.display())));
        if banks.is_empty() && skels.is_empty() {
            continue;
        }
        r.files += 1;
        let families: Vec<String> = banks.iter().filter_map(|b| b.as_ref().ok()).map(|b| family(&b.name)).collect();
        let families: Vec<&str> = families.iter().map(String::as_str).collect();
        let table = NameTable::standard(&families);
        let skels: Vec<AnimSkeleton> = skels
            .into_iter()
            .filter_map(|s| s.map_err(|e| r.failures.push(format!("{}: zaf_: {e}", path.display()))).ok())
            .collect();
        for s in &skels {
            r.skeletons += 1;
            r.joints += s.joints.len();
            if s.counts.get(3).is_some_and(|&n| n as usize != s.joints.len()) {
                r.failures.push(format!("{}: zaf_ {}: EZIS joint count disagrees", path.display(), s.name));
            }
        }
        for bank in banks {
            let mut bank = match bank {
                Ok(b) => b,
                Err(e) => {
                    r.failures.push(format!("{}: zaa_: {e}", path.display()));
                    continue;
                }
            };
            let resolved = bank.resolve_names(&table);
            r.banks += 1;
            r.clips += bank.clips.len();
            r.resolved += resolved;
            // human_1..4 share human_0's skeleton.
            let skel = skels.iter().find(|s| s.name.eq_ignore_ascii_case(&bank.name)).or_else(|| {
                let fam = family(&bank.name);
                skels.iter().find(|s| family(&s.name) == fam)
            });
            r.unused_bytes += bank.unused_curve_bytes;
            for c in &bank.clips {
                r.frames += c.frame_count as usize;
                r.max_frames = r.max_frames.max(c.frame_count);
                if c.frame_count > 1 {
                    let closed = loop_closed(c);
                    let e = r.loops.entry(c.flags & 1).or_default();
                    e[usize::from(closed)] += 1;
                }
                for t in &c.tracks {
                    r.tracks += 1;
                    r.covered += usize::from(skel.is_some_and(|s| s.find(t.bone).is_some()));
                }
                *r.flags.entry(c.flags).or_default() += 1;
            }
            println!(
                "{}: zaa_ {:<24} {:>3} clips, {:>3} named, zaf_ {}",
                path.display(),
                bank.name,
                bank.clips.len(),
                resolved,
                skel.map_or("missing".to_owned(), |s| format!("{} joints", s.joints.len()))
            );
            if args.list {
                for c in &bank.clips {
                    println!(
                        "  {:08x} {:<48} {:>4} frames {:>6.2}s {:>3} bones flags {:#x}",
                        c.hash,
                        c.name.as_deref().unwrap_or("?"),
                        c.frame_count,
                        c.duration(),
                        c.tracks.len(),
                        c.flags
                    );
                }
            }
        }
    }
    r.print();
    ensure!(r.failures.is_empty(), "{} failures", r.failures.len());
    Ok(())
}

#[derive(Default)]
struct Report {
    files: usize,
    banks: usize,
    clips: usize,
    resolved: usize,
    tracks: usize,
    covered: usize,
    frames: usize,
    max_frames: u32,
    skeletons: usize,
    joints: usize,
    flags: BTreeMap<u32, usize>,
    /// By flag bit 0: [clips whose last pose differs from the first, equal].
    loops: BTreeMap<u32, [usize; 2]>,
    unused_bytes: usize,
    failures: Vec<String>,
}

impl Report {
    fn print(&self) {
        println!();
        println!(
            "{} files, {} zaa_ banks, {} clips ({} named by the grammar), {} tracks, {} frames (longest clip {})",
            self.files, self.banks, self.clips, self.resolved, self.tracks, self.frames, self.max_frames
        );
        println!(
            "{} zaf_ skeletons, {} joints; clip bones found in the bank's own zaf_: {} of {}",
            self.skeletons, self.joints, self.covered, self.tracks
        );
        let flags: Vec<String> = self.flags.iter().map(|(f, n)| format!("{f:#x}:{n}")).collect();
        println!("clip flags: {}", flags.join(" "));
        for (bit, [open, closed]) in &self.loops {
            println!("flag bit 0 = {bit}: {closed} clips end on their first pose, {open} do not");
        }
        println!("TADA bytes no curve reads: {}", self.unused_bytes);
        println!("{} failures", self.failures.len());
        for f in &self.failures {
            println!("  FAIL {f}");
        }
    }
}

type Loaded = (Vec<anim::Result<AnimBank>>, Vec<anim::Result<AnimSkeleton>>, Vec<swbf_assets::WalkError>);

/// Every `zaa_` and `zaf_` in a file (optionally only names containing `filter`).
fn load(root: Chunk<'_>, filter: Option<&str>) -> Loaded {
    let (mut banks, mut skels) = (Vec::new(), Vec::new());
    let errors = swbf_assets::for_each_asset(root, &mut |c, _| {
        if c.id != b"zaa_" && c.id != b"zaf_" {
            return;
        }
        let name = swbf_assets::asset_name(c).unwrap_or_default().to_ascii_lowercase();
        if filter.is_some_and(|f| !name.contains(f)) {
            return;
        }
        if c.id == b"zaa_" {
            banks.push(anim::parse_bank(c));
        } else {
            skels.push(anim::parse_skeleton(c));
        }
    });
    (banks, skels, errors)
}

/// True when every bone's last-frame rotation is within ~2 degrees of its
/// first (a cycle that repeats its first pose at the end).
fn loop_closed(c: &anim::Clip) -> bool {
    c.tracks.iter().all(|t| {
        let (a, b) = (t.rotations[0], t.rotations[t.rotations.len() - 1]);
        let d: f32 = (0..4).map(|i| a[i] * b[i]).sum();
        d.abs() > 0.9998
    })
}

/// The name family of a bank: `human_0` -> `human`, `bdroidlz` stays.
fn family(bank: &str) -> String {
    let b = bank.to_ascii_lowercase();
    match b.rsplit_once('_') {
        Some((head, tail)) if tail.chars().all(|c| c.is_ascii_digit()) => head.to_owned(),
        _ => b,
    }
}

fn skipped(p: &Path) -> bool {
    p.components().any(|c| {
        let s = c.as_os_str().to_string_lossy().to_ascii_lowercase();
        s == "sound" || s == "movies"
    })
}

fn run_pose(args: &Args, pose: &[String]) -> Result<()> {
    let [model_name, clip_arg, frames_arg] = pose else { bail!("--pose takes MODEL CLIP FRAMES") };
    let skel_from = args.skel_from.as_ref().context("--pose needs --skel-from <lvl>")?;
    let input = match &args.input {
        Some(p) => p.clone(),
        None => crate::input_or_install(None)?.join("ingame.lvl"),
    };

    // The clip, from any bank of the input.
    let hash = match clip_arg.strip_prefix("0x") {
        Some(h) => u32::from_str_radix(h, 16).with_context(|| format!("bad hash {clip_arg}"))?,
        None => zero_crc(clip_arg),
    };
    let bytes = crate::read_file(&input)?;
    let (banks, _, _) = load(Chunk::root(&bytes)?, None);
    let mut found = None;
    for b in banks.into_iter().flatten() {
        if let Some(c) = b.clip(hash) {
            found = Some((b.name.clone(), c.clone()));
            break;
        }
    }
    let (bank_name, clip) = found.with_context(|| format!("no clip {clip_arg} ({hash:08x}) in {}", input.display()))?;

    // The model and its skeleton.
    let bytes = crate::read_file(skel_from)?;
    let root = Chunk::root(&bytes)?;
    let (mut modl, mut skel) = (None, None);
    swbf_assets::for_each_asset(root, &mut |c, _| {
        if c.id == b"modl"
            && modl.is_none()
            && swbf_assets::asset_name(c).is_some_and(|n| n.eq_ignore_ascii_case(model_name))
        {
            modl = Some(model::parse_model(c));
        } else if c.id == b"skel"
            && skel.is_none()
            && let Ok(s) = model::parse_skeleton(c)
            && s.model.eq_ignore_ascii_case(model_name)
        {
            skel = Some(s);
        }
    });
    let model = modl.with_context(|| format!("no model {model_name} in {}", skel_from.display()))??;
    let skel = skel.with_context(|| format!("no skel for {model_name} in {}", skel_from.display()))?;

    let frames = parse_frames(frames_arg, clip.frame_count)?;
    let driven = skel.nodes.iter().filter(|n| clip.track(zero_crc(&n.name)).is_some()).count();
    println!(
        "{model_name}: {} of {} skel nodes driven by {clip_arg} ({bank_name}, {} frames, {} tracks); frames {frames:?}",
        driven,
        skel.nodes.len(),
        clip.frame_count,
        clip.tracks.len()
    );
    ensure!(driven > 0, "the clip drives no node of {model_name}'s skeleton");
    let mut table = NameTable::standard(&[]);
    skel.nodes.iter().for_each(|n| table.insert(&n.name));
    for t in clip.tracks.iter().filter(|t| t.translations.len() > 1) {
        let (a, b) = (t.translations[0], t.translations[t.translations.len() - 1]);
        let d: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
        let span = |k: usize| {
            let (lo, hi) = t.translations.iter().fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p[k]), h.max(p[k])));
            hi - lo
        };
        println!(
            "  translation of {:<14} first->last ({:+.3}, {:+.3}, {:+.3}) m, range ({:.3}, {:.3}, {:.3}) m, {:.2} m/s horizontal",
            table.get(t.bone).map_or(format!("{:08x}", t.bone), str::to_owned),
            d[0],
            d[1],
            d[2],
            span(0),
            span(1),
            span(2),
            (d[0] * d[0] + d[2] * d[2]).sqrt() / clip.duration().max(1e-6)
        );
    }
    let in_place = |mut pose: Vec<anim::BonePose>| {
        // Keep the character centred: drop the horizontal travel of every
        // track whose translation moves (root motion).
        if !args.root_motion {
            for p in &mut pose {
                if let Some(t) = clip.track(p.bone).filter(|t| t.translations.len() > 1) {
                    p.translation[0] = t.translations[0][0];
                    p.translation[2] = t.translations[0][2];
                }
            }
        }
        pose
    };
    let poses: Vec<Skeleton> =
        frames.iter().map(|&f| anim::pose_skeleton(&skel, &in_place(clip.sample_frame(f as f32, false)))).collect();
    let img = render_sheet(&model, &poses, args.size);
    std::fs::create_dir_all(&args.out).with_context(|| format!("creating {}", args.out.display()))?;
    let path = args.out.join(format!("{}__{}.png", file_part(model_name), file_part(clip_arg)));
    write_png(&path, &img)?;
    println!("wrote {}", path.display());
    Ok(())
}

fn file_part(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c.to_ascii_lowercase() } else { '_' })
        .collect()
}

fn parse_frames(arg: &str, count: u32) -> Result<Vec<u32>> {
    let last = count.saturating_sub(1);
    if arg == "all" {
        return Ok((0..=last).collect());
    }
    if let Some(n) = arg.strip_suffix('x') {
        let n: u32 = n.parse().with_context(|| format!("bad frame count {arg}"))?;
        ensure!(n >= 1, "need at least one frame");
        return Ok((0..n).map(|i| if n == 1 { 0 } else { (i * last + (n - 1) / 2) / (n - 1) }).collect());
    }
    arg.split(',')
        .map(|f| {
            let f: u32 = f.trim().parse().with_context(|| format!("bad frame {f}"))?;
            ensure!(f <= last, "frame {f} past the clip's last frame {last}");
            Ok(f)
        })
        .collect()
}

/// An RGB image with its size.
struct Image {
    width: usize,
    height: usize,
    rgb: Vec<u8>,
}

type V3 = [f32; 3];

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalize(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l > 0.0 { a.map(|x| x / l) } else { a }
}

/// View bases in glTF space (right, up, toward the viewer): side (from the
/// model's right), front, three-quarter.
fn views() -> [[V3; 3]; 3] {
    let (yaw, pitch) = (35f32.to_radians(), 20f32.to_radians());
    let toward = [yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos()];
    let right = normalize(cross([0.0, 1.0, 0.0], toward));
    [
        [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [right, cross(toward, right), toward],
    ]
}

/// Color of a node by side: left blue, right red, else grey.
fn side_color(name: &str) -> [f32; 3] {
    let n = name.to_ascii_lowercase();
    if n.contains("_l_") || n.starts_with("l_") {
        [0.35, 0.55, 1.0]
    } else if n.contains("_r_") || n.starts_with("r_") {
        [1.0, 0.4, 0.35]
    } else {
        [0.8, 0.8, 0.75]
    }
}

/// One column per pose, one row per view, a shared scale per view.
fn render_sheet(model: &Model, poses: &[Skeleton], cell: u32) -> Image {
    let cell = cell.max(16) as usize;
    let views = views();
    let (width, height) = (cell * poses.len().max(1), cell * views.len());
    let mut img = Image { width, height, rgb: vec![0; width * height * 3] };
    for (i, px) in img.rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = (i % width, i / width);
        let edge = x % cell == 0 || y % cell == 0;
        *px = if edge { [60, 62, 70] } else { [28, 30, 36] };
    }
    // Triangles of every pose in glTF space, with a color.
    let tris: Vec<Vec<([V3; 3], [f32; 3])>> = poses
        .iter()
        .map(|skel| {
            let posed = model.posed(Some(skel));
            let mut out = Vec::new();
            for (s, p) in model.segments.iter().zip(&posed) {
                let rigid = s.node.as_deref().map_or([0.8, 0.8, 0.75], side_color);
                let color = |v: u32| match s.bones.get(v as usize) {
                    Some(&b) => skel.nodes.get(usize::from(b)).map_or(rigid, |n| side_color(&n.name)),
                    None => rigid,
                };
                for t in s.indices.as_chunks::<3>().0 {
                    let get = |i: u32| p.positions.get(i as usize).map(|&v| to_gltf_space(v));
                    if let (Some(a), Some(b), Some(c)) = (get(t[0]), get(t[2]), get(t[1])) {
                        out.push(([a, b, c], color(t[0])));
                    }
                }
            }
            out
        })
        .collect();
    for (vi, view) in views.iter().enumerate() {
        let project = |p: V3| [dot(p, view[0]), dot(p, view[1]), dot(p, view[2])];
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for t in tris.iter().flatten() {
            for &p in &t.0 {
                let q = project(p);
                for k in 0..2 {
                    lo[k] = lo[k].min(q[k]);
                    hi[k] = hi[k].max(q[k]);
                }
            }
        }
        if lo[0] > hi[0] {
            continue;
        }
        let span = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1e-6);
        let scale = (cell as f32 - 10.0) / span;
        let center = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
        for (fi, frame_tris) in tris.iter().enumerate() {
            let origin = (fi * cell, vi * cell);
            let half = cell as f32 * 0.5;
            let to_px = |q: V3| [half + (q[0] - center[0]) * scale, half - (q[1] - center[1]) * scale, q[2]];
            let mut depth = vec![f32::NEG_INFINITY; cell * cell];
            for (t, color) in frame_tris {
                let [a, b, c] = t.map(|p| to_px(project(p)));
                let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                if area.abs() < 1e-9 {
                    continue;
                }
                let n = normalize(cross(sub(t[1], t[0]), sub(t[2], t[0])));
                let lit = 0.3 + 0.7 * dot(project(n), normalize([0.3, 0.5, 0.8])).abs();
                let rgb = color.map(|c| (c * lit * 255.0).clamp(0.0, 255.0) as u8);
                fill(&mut img, &mut depth, cell, origin, [a, b, c], area, rgb);
            }
        }
    }
    img
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn fill(img: &mut Image, depth: &mut [f32], cell: usize, origin: (usize, usize), t: [V3; 3], area: f32, rgb: [u8; 3]) {
    let [a, b, c] = t;
    let x0 = a[0].min(b[0]).min(c[0]).floor().max(1.0) as usize;
    let x1 = (a[0].max(b[0]).max(c[0]).ceil().max(0.0) as usize).min(cell - 1);
    let y0 = a[1].min(b[1]).min(c[1]).floor().max(1.0) as usize;
    let y1 = (a[1].max(b[1]).max(c[1]).ceil().max(0.0) as usize).min(cell - 1);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            let w0 = ((b[0] - p[0]) * (c[1] - p[1]) - (b[1] - p[1]) * (c[0] - p[0])) / area;
            let w1 = ((c[0] - p[0]) * (a[1] - p[1]) - (c[1] - p[1]) * (a[0] - p[0])) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            let z = w0 * a[2] + w1 * b[2] + w2 * c[2];
            let d = &mut depth[y * cell + x];
            if z > *d {
                *d = z;
                let i = ((origin.1 + y) * img.width + origin.0 + x) * 3;
                img.rgb[i..i + 3].copy_from_slice(&rgb);
            }
        }
    }
}

fn write_png(path: &Path, img: &Image) -> Result<()> {
    let file = std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), img.width as u32, img.height as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&img.rgb)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_families() {
        assert_eq!(parse_frames("0,3", 5).unwrap(), vec![0, 3]);
        assert_eq!(parse_frames("all", 3).unwrap(), vec![0, 1, 2]);
        assert_eq!(parse_frames("3x", 19).unwrap(), vec![0, 9, 18]);
        assert!(parse_frames("9", 5).is_err());
        assert_eq!(family("human_0"), "human");
        assert_eq!(family("humanfp"), "humanfp");
    }
}
