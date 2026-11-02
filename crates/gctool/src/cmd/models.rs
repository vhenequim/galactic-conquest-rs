//! `gctool models`: list, check and export models to glTF.
//!
//! Models are deduplicated by output file name ([`model::gltf::file_stem`]),
//! so two names that map to the same file count as duplicates rather than
//! overwrite each other. The first occurrence that exports is the kept one; a
//! failed export leaves the name to a later copy. The run exits with an error
//! when anything failed.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use swbf_assets::model::{self, Model, Skeleton, Transform, vbuf};
use ucfb::Chunk;

#[derive(clap::Args)]
pub struct Args {
    /// A .lvl file or a folder of them (sound/ and movies/ are skipped)
    /// [default: the install's _lvl_pc].
    pub input: Option<PathBuf>,
    /// Output folder for .gltf/.bin (and preview .png) files.
    #[arg(long, default_value = "out/models")]
    pub out: PathBuf,
    /// Only models whose name contains this (case-insensitive).
    #[arg(long)]
    pub filter: Option<String>,
    /// Print one line per model instead of exporting.
    #[arg(long)]
    pub list: bool,
    /// Also write a 256x256 software-rendered preview PNG per model.
    #[arg(long)]
    pub preview: bool,
    /// Print format verification statistics at the end.
    #[arg(long)]
    pub check: bool,
}

/// Counters for the end-of-run report.
#[derive(Default)]
struct Report {
    files: usize,
    parsed: usize,
    exported: usize,
    duplicates: usize,
    failures: Vec<String>,
    /// VBUF (flags, stride) -> count, over every buffer seen.
    vbuf_formats: BTreeMap<(u32, u32), usize>,
    /// Flags of the buffer picked per segment.
    chosen: BTreeMap<u32, usize>,
    check: Check,
}

/// Format verification numbers (`--check`).
#[derive(Default)]
struct Check {
    /// Triangles whose face normal agrees / disagrees with the vertex normals.
    winding_agree: usize,
    winding_disagree: usize,
    /// Compressed vs uncompressed buffers of the same segment.
    compared_segments: usize,
    max_pos_err: f32,
    max_normal_err: f32,
    max_uv_err: f32,
    /// Compressed positions off by more than 0.1% of the box.
    pos_over: usize,
    /// Uncompressed UVs outside the compressed range (+-16).
    uv_out_of_range: usize,
    /// Segments where most triangles disagree with the vertex normals.
    inverted_segments: usize,
    /// Max |len - 1| over normals of the picked buffers.
    max_normal_len_err: f32,
    /// Models whose posed bounds fit the INFO visibility box, per rotation
    /// convention: [as parsed, transposed]; plus how many were tested.
    bounds_fit: [usize; 2],
    bounds_tested: usize,
    bounds_misfits: Vec<String>,
    with_skel: usize,
    skinned_without_skel: usize,
    /// Rigid segments whose BNAM names no node of the skeleton.
    unresolved_bnam: usize,
    /// Segments whose decoded vertices fall outside their BBOX.
    bbox_misfits: usize,
    segments: usize,
}

pub fn run(args: Args) -> Result<()> {
    let start = Instant::now();
    let filter = args.filter.as_deref().map(str::to_ascii_lowercase);
    let mut report = Report::default();
    // Output stems already written (or listed), with the model name.
    let mut seen: HashMap<String, String> = HashMap::new();
    let input = crate::input_or_install(args.input.clone())?;
    let files: Vec<PathBuf> = crate::lvl_files(&input)?.into_iter().filter(|p| !skipped(p)).collect();
    if !args.list {
        std::fs::create_dir_all(&args.out).with_context(|| format!("creating {}", args.out.display()))?;
    }
    for path in &files {
        let bytes = crate::read_file(path)?;
        let root = match Chunk::root(&bytes) {
            Ok(r) => r,
            Err(e) => {
                report.failures.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        report.files += 1;
        let mut skels = Skeletons::new();
        let mut modls = Vec::new();
        let walk_errors = swbf_assets::for_each_asset(root, &mut |c, lvl| {
            if c.id == b"skel" {
                match model::parse_skeleton(c) {
                    Ok(s) => {
                        skels.insert((lvl, s.model.to_ascii_lowercase()), s);
                    }
                    Err(e) => report.failures.push(format!("{} skel @{:#x}: {e}", path.display(), c.offset)),
                }
            } else if c.id == b"modl" {
                modls.push((c, lvl));
            }
        });
        report.failures.extend(walk_errors.iter().map(|e| format!("{}: {e}", path.display())));
        for (c, lvl) in modls {
            let name = swbf_assets::asset_name(c).unwrap_or_default().into_owned();
            if filter.as_ref().is_some_and(|f| !name.to_ascii_lowercase().contains(f)) {
                continue;
            }
            let m = match model::parse_model(c) {
                Ok(m) => m,
                Err(e) => {
                    report.failures.push(format!("{} {name} @{:#x}: {e}", path.display(), c.offset));
                    continue;
                }
            };
            report.parsed += 1;
            let key = m.name.to_ascii_lowercase();
            let skel = find_skeleton(&skels, lvl, &key);
            tally(&mut report, &m);
            if args.check {
                check_model(&mut report.check, c, &m, skel);
            }
            let stem = model::gltf::file_stem(&m.name);
            if let Some(kept) = seen.get(&stem) {
                if !kept.eq_ignore_ascii_case(&m.name) {
                    eprintln!(
                        "note: {:?} in {} writes the same file as {kept:?}; kept the first",
                        m.name,
                        path.display()
                    );
                }
                report.duplicates += 1;
                continue;
            }
            if args.list {
                print_line(&m, skel);
            } else if let Err(e) = export(&args, &m, skel) {
                // Not written: leave the name free for a later copy.
                report.failures.push(format!("{} {name}: export: {e:#}", path.display()));
                continue;
            } else {
                report.exported += 1;
            }
            seen.insert(stem, m.name.clone());
        }
    }
    print_report(&report, args.check, start.elapsed().as_secs_f64());
    ensure!(report.failures.is_empty(), "{} failures", report.failures.len());
    Ok(())
}

type Skeletons = HashMap<(Option<u32>, String), Skeleton>;

/// The skeleton for a model: its own (same sub-level first), else, for
/// low-detail variants (`fooLOWD`, `foo_low1`) that ship without one, the
/// full model's.
fn find_skeleton<'a>(skels: &'a Skeletons, lvl: Option<u32>, key: &str) -> Option<&'a Skeleton> {
    let lookup =
        |k: &str| skels.get(&(lvl, k.to_owned())).or_else(|| skels.iter().find(|(e, _)| e.1 == k).map(|(_, v)| v));
    lookup(key).or_else(|| {
        let base = key.strip_suffix("lowd").or_else(|| {
            let (head, tail) = key.rsplit_once("_low")?;
            tail.chars().all(|c| c.is_ascii_digit()).then_some(head)
        })?;
        lookup(base)
    })
}

fn skipped(p: &Path) -> bool {
    p.components().any(|c| {
        let s = c.as_os_str().to_string_lossy().to_ascii_lowercase();
        s == "sound" || s == "movies"
    })
}

fn tally(r: &mut Report, m: &Model) {
    for s in &m.segments {
        for &f in &s.vbuf_formats {
            *r.vbuf_formats.entry(f).or_default() += 1;
        }
        *r.chosen.entry(s.vbuf_flags).or_default() += 1;
    }
}

fn print_line(m: &Model, skel: Option<&Skeleton>) {
    let mut textures: Vec<&str> = Vec::new();
    for s in &m.segments {
        for t in s.material.textures.iter().filter(|t| !t.is_empty()) {
            if !textures.contains(&t.as_str()) {
                textures.push(t);
            }
        }
    }
    println!(
        "{:<40} segs={:<3} verts={:<6} tris={:<6} skel={:<3} tex=[{}]",
        m.name,
        m.segments.len(),
        m.vertex_count(),
        m.triangle_count(),
        skel.map_or(0, |s| s.nodes.len()),
        textures.join(", ")
    );
}

fn export(args: &Args, m: &Model, skel: Option<&Skeleton>) -> Result<()> {
    let stem = model::gltf::file_stem(&m.name);
    let bin_name = format!("{stem}.bin");
    let (json, bin) = model::gltf::export(m, skel, &bin_name)?;
    std::fs::write(args.out.join(format!("{stem}.gltf")), json)?;
    std::fs::write(args.out.join(&bin_name), bin)?;
    if args.preview {
        let img = model::preview::render(m, skel, 256);
        write_png(&args.out.join(format!("{stem}.png")), &img, 256)?;
    }
    Ok(())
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

fn check_model(c: &mut Check, modl: Chunk<'_>, m: &Model, skel: Option<&Skeleton>) {
    // Winding and normal length on the picked buffers.
    for s in &m.segments {
        c.segments += 1;
        if s.normals.len() == s.positions.len() {
            for n in &s.normals {
                let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                c.max_normal_len_err = c.max_normal_len_err.max((len - 1.0).abs());
            }
            let (mut agree, mut disagree) = (0, 0);
            for t in s.indices.as_chunks::<3>().0 {
                let [a, b, cc] = [t[0], t[1], t[2]].map(|i| s.positions[i as usize]);
                let f = cross(sub(b, a), sub(cc, a));
                let vn = [t[0], t[1], t[2]].map(|i| s.normals[i as usize]);
                let n = [0, 1, 2].map(|k| vn[0][k] + vn[1][k] + vn[2][k]);
                let d = dot(f, n);
                if d > 0.0 {
                    agree += 1;
                } else if d < 0.0 {
                    disagree += 1;
                }
            }
            c.winding_agree += agree;
            c.winding_disagree += disagree;
            c.inverted_segments += usize::from(disagree > agree);
        }
        if let Some(bb) = s.bbox {
            let mut got = model::Aabb::empty();
            s.positions.iter().for_each(|&p| got.grow(p));
            let tol = 0.01 + 0.01 * (0..3).map(|i| bb.max[i] - bb.min[i]).fold(0.0, f32::max);
            if !bb.contains(&got, tol) {
                c.bbox_misfits += 1;
            }
        }
        if s.bones.is_empty()
            && let (Some(n), Some(k)) = (&s.node, skel)
            && k.find(n).is_none()
        {
            c.unresolved_bnam += 1;
        }
    }
    if m.segments.iter().any(|s| !s.bones.is_empty()) && skel.is_none() {
        c.skinned_without_skel += 1;
    }
    // Compressed vs uncompressed encodings of the same segment.
    for segm in modl.children().flatten().filter(|s| s.id == b"segm") {
        let decoded: Vec<(u32, vbuf::Vertices)> = segm
            .children()
            .flatten()
            .filter(|v| v.id == b"VBUF")
            .filter_map(|v| Some((vbuf::header(v.data).ok()?.flags, vbuf::decode(v.data, &m.vertex_box).ok()?)))
            .collect();
        let Some((_, full)) = decoded.iter().find(|(f, _)| f & vbuf::COMPRESSION == 0) else { continue };
        let ext = (0..3).map(|i| m.vertex_box.max[i] - m.vertex_box.min[i]).fold(1e-6, f32::max);
        let mut compared = false;
        for (f, v) in decoded.iter().filter(|(f, _)| f & vbuf::COMPRESSION != 0) {
            compared = true;
            // Boxes thinner than 1 cm quantize badly in the retail data
            // itself (the munger's float error), so they are not compared.
            if f & vbuf::POSITION_COMPRESSED != 0 && ext >= 0.01 {
                for (a, b) in v.positions.iter().zip(&full.positions) {
                    let e = dist(*a, *b) / ext;
                    c.max_pos_err = c.max_pos_err.max(e);
                    c.pos_over += usize::from(e > 0.001);
                }
            }
            if f & vbuf::NORMAL_COMPRESSED != 0 {
                for (a, b) in v.normals.iter().zip(&full.normals) {
                    c.max_normal_err = c.max_normal_err.max(dist(*a, *b));
                }
            }
            if f & vbuf::TEXCOORD_COMPRESSED != 0 {
                // i16 / 2048 only reaches +-16; the munger wraps larger UVs.
                for (a, b) in v.uvs.iter().zip(&full.uvs) {
                    if b[0].abs() < 15.9 && b[1].abs() < 15.9 {
                        c.max_uv_err = c.max_uv_err.max((a[0] - b[0]).abs().max((a[1] - b[1]).abs()));
                    } else {
                        c.uv_out_of_range += 1;
                    }
                }
            }
        }
        c.compared_segments += usize::from(compared);
    }
    // Posed bounds against the INFO visibility box, both rotation conventions.
    if let Some(k) = skel {
        c.with_skel += 1;
        let size = (0..3).map(|i| m.bounds.max[i] - m.bounds.min[i]).fold(0.0, f32::max);
        let tol = 0.02 + 0.02 * size;
        let mut transposed = k.clone();
        for n in &mut transposed.nodes {
            let r = n.transform.rotation;
            n.transform =
                Transform { rotation: std::array::from_fn(|i| std::array::from_fn(|j| r[j][i])), ..n.transform };
        }
        c.bounds_tested += 1;
        let fits: [bool; 2] = [k, &transposed].map(|s| m.bounds.contains(&m.posed_bounds(Some(s)), tol));
        for (i, ok) in fits.iter().enumerate() {
            c.bounds_fit[i] += usize::from(*ok);
        }
        if !fits[0] && c.bounds_misfits.len() < 15 {
            let b = m.posed_bounds(Some(k));
            c.bounds_misfits
                .push(format!("{} posed {:?}..{:?} info {:?}..{:?}", m.name, b.min, b.max, m.bounds.min, m.bounds.max));
        }
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = sub(a, b);
    dot(d, d).sqrt()
}

fn print_report(r: &Report, check: bool, secs: f64) {
    println!();
    println!(
        "{} files, {} models parsed ({} unique, {} duplicate names), {} exported, {} failures, {secs:.1}s",
        r.files,
        r.parsed,
        r.parsed - r.duplicates,
        r.duplicates,
        r.exported,
        r.failures.len()
    );
    for f in &r.failures {
        println!("  FAIL {f}");
    }
    println!("VBUF formats seen (flags/stride: count):");
    for ((f, s), n) in &r.vbuf_formats {
        println!("  {f:#06x}/{s:<3} {n:>7}  {}", describe(*f));
    }
    println!("VBUF picked per segment:");
    for (f, n) in &r.chosen {
        println!("  {f:#06x} {n:>7}");
    }
    if check {
        let c = &r.check;
        let total = (c.winding_agree + c.winding_disagree).max(1);
        println!("check: {} segments", c.segments);
        println!(
            "  winding (raw coords, right-handed cross): {} agree / {} disagree with vertex normals ({:.1}% agree)",
            c.winding_agree,
            c.winding_disagree,
            100.0 * c.winding_agree as f64 / total as f64
        );
        println!("  max |normal length - 1|: {:.4}", c.max_normal_len_err);
        println!("  segments with mostly inverted triangles: {}", c.inverted_segments);
        println!(
            "  compressed vs uncompressed ({} segments): pos err {:.5} of box ({} vertices > 0.1%), \
             normal err {:.4}, uv err {:.5} ({} UVs beyond +-16 skipped)",
            c.compared_segments, c.max_pos_err, c.pos_over, c.max_normal_err, c.max_uv_err, c.uv_out_of_range
        );
        println!("  segments outside their BBOX: {}", c.bbox_misfits);
        println!(
            "  models with skel {}: posed bounds fit INFO box as parsed {} / with rotations transposed {} of {}",
            c.with_skel, c.bounds_fit[0], c.bounds_fit[1], c.bounds_tested
        );
        println!("  skinned models without skel: {}, BNAMs not in skel: {}", c.skinned_without_skel, c.unresolved_bnam);
        for m in &c.bounds_misfits {
            println!("    misfit {m}");
        }
    }
}

fn describe(flags: u32) -> String {
    let names = [
        (vbuf::POSITION, "pos"),
        (vbuf::BONE_INDICES, "bones"),
        (vbuf::BONE_WEIGHTS, "weights"),
        (vbuf::NORMAL, "normal"),
        (vbuf::TANGENTS, "tangents"),
        (vbuf::COLOR, "color"),
        (vbuf::STATIC_LIGHTING, "lighting"),
        (vbuf::TEXCOORD, "uv"),
        (vbuf::POSITION_COMPRESSED, "pos16"),
        (vbuf::BONE_INFO_COMPRESSED, "bones8"),
        (vbuf::NORMAL_COMPRESSED, "normal8"),
        (vbuf::TEXCOORD_COMPRESSED, "uv16"),
    ];
    let mut out: Vec<String> = names.iter().filter(|(f, _)| flags & f != 0).map(|(_, n)| (*n).to_owned()).collect();
    let unknown = flags & !vbuf::KNOWN;
    if unknown != 0 {
        out.push(format!("UNKNOWN {unknown:#x}"));
    }
    out.join(" ")
}
