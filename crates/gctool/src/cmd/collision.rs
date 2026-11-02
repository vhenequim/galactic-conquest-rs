//! `gctool collision`: decode `coll` and `prim`, build each model's collider
//! set and export it.
//!
//! Output (`<out>` defaults to `out/collision`):
//!
//! - `<stem>.obj`: every collision shape of the model, one group per shape
//!   ([`collision::obj`]), in the glTF model space. `<stem>` is
//!   [`model::gltf::file_stem`] of the model name.
//! - `<stem>.png` with `--preview`: render mesh, collision and overlay
//!   ([`collision::preview`]).
//!
//! A model's shapes are every `coll` named after it and the `prim` whose
//! INFO names it, from the same file; its skeleton and render mesh come from
//! the same sub-level first. Entity classes (`entc`) whose `GeometryName` is
//! the model apply their `SoldierCollision`-style properties (inheritance
//! from the class's `BASE` is not followed). Models are deduplicated by
//! output stem: the first occurrence in sorted file order is kept.
//!
//! `--check` prints format verification numbers. The run exits with an error
//! when anything failed to parse.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use swbf_assets::collision::{self, ClassCollision, CollisionMesh, Mask, ModelCollision, PrimitiveSet, PrimitiveShape};
use swbf_assets::model::{self, Aabb, Model, Skeleton, Transform};
use ucfb::Chunk;

#[derive(clap::Args)]
pub struct Args {
    /// A .lvl file or a folder of them (sound/ and movies/ are skipped)
    /// [default: the install's _lvl_pc].
    pub input: Option<PathBuf>,
    /// Output folder for .obj (and preview .png) files.
    #[arg(long, default_value = "out/collision")]
    pub out: PathBuf,
    /// Only models whose name contains this (case-insensitive).
    #[arg(long)]
    pub filter: Option<String>,
    /// Print one line per model (and per shape with --verbose) instead of exporting.
    #[arg(long)]
    pub list: bool,
    /// With --list, print every shape.
    #[arg(long)]
    pub verbose: bool,
    /// Also write a preview PNG per model: render mesh, collision, overlay.
    #[arg(long)]
    pub preview: bool,
    /// Preview cell size in pixels (the image is 3x3 cells).
    #[arg(long, default_value_t = 320)]
    pub cell: u32,
    /// Print format verification statistics at the end.
    #[arg(long)]
    pub check: bool,
}

type Key = (Option<u32>, String);

#[derive(Default)]
struct Report {
    files: usize,
    files_with: usize,
    meshes: usize,
    prim_sets: usize,
    primitives: usize,
    models: usize,
    exported: usize,
    duplicates: usize,
    failures: Vec<String>,
    warnings: usize,
    warning_samples: Vec<String>,
    kinds: BTreeMap<&'static str, usize>,
    stored_masks: BTreeMap<(&'static str, String), usize>,
    effective_masks: BTreeMap<(&'static str, String), usize>,
    with_class: usize,
    check: Check,
}

#[derive(Default)]
struct Check {
    /// coll / prim whose model has a `modl` of that name in the file.
    mesh_with_model: usize,
    prims_with_model: usize,
    orphans: Vec<String>,
    /// Nodes found / missing in the model's skeleton (and models with none).
    nodes_found: usize,
    nodes_missing: usize,
    no_skel: usize,
    /// Leaf polygons inside their dequantized box; total.
    leaves_inside: usize,
    leaves: usize,
    /// Fan-ordered leaf polygons that are convex and planar (1 cm); total
    /// with 4+ vertices.
    convex: usize,
    planar: usize,
    polys4: usize,
    /// Signed volume of each mesh in engine space (right-handed cross):
    /// positive = outward winding under that convention.
    volume_pos: usize,
    volume_neg: usize,
    /// Leaf normals (right-handed cross, engine space) against the nearest
    /// render triangle facing the same plane: agree / disagree.
    leaf_vs_render: [usize; 2],
    /// Collision bounds vs render bounds, per hypothesis: ratios of the
    /// largest extents (collision / render), for the median.
    mesh_ratio: Vec<f32>,
    prim_only_ratio: [Vec<f32>; 3],
    /// Primitives whose box fits the render bounds, as parsed / transposed.
    xfrm_fit: [usize; 2],
    xfrm_tested: usize,
    /// Meshes whose posed box matches the render box (2%), [node found,
    /// node missing]: (matching, total).
    mesh_box_match: [[usize; 2]; 2],
    /// Lone-cylinder models: length / render extent, height as full / half.
    lone_cylinder: Vec<[f32; 2]>,
    /// Meshes whose node transform is not identity: inside the render box
    /// with the transform, without it, total.
    moved_mesh_fit: [usize; 3],
    /// The same for primitives whose parent node moves them.
    moved_prim_fit: [usize; 3],
}

pub fn run(args: Args) -> Result<()> {
    let start = Instant::now();
    let filter = args.filter.as_deref().map(str::to_ascii_lowercase);
    let input = crate::input_or_install(args.input.clone())?;
    let files: Vec<PathBuf> = crate::lvl_files(&input)?.into_iter().filter(|p| !skipped(p)).collect();
    if !args.list {
        std::fs::create_dir_all(&args.out).with_context(|| format!("creating {}", args.out.display()))?;
    }
    let mut report = Report::default();
    let mut seen: HashMap<String, String> = HashMap::new();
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
        process_file(&args, path, root, filter.as_deref(), &mut seen, &mut report);
    }
    print_report(&report, args.check, start.elapsed().as_secs_f64());
    ensure!(report.failures.is_empty(), "{} failures", report.failures.len());
    Ok(())
}

fn skipped(p: &Path) -> bool {
    p.components().any(|c| {
        let s = c.as_os_str().to_string_lossy().to_ascii_lowercase();
        s == "sound" || s == "movies"
    })
}

/// Every asset of one file this command uses.
#[derive(Default)]
struct FileAssets<'a> {
    skels: HashMap<Key, Skeleton>,
    modls: HashMap<Key, Chunk<'a>>,
    meshes: BTreeMap<Key, Vec<CollisionMesh>>,
    prims: BTreeMap<Key, PrimitiveSet>,
    classes: HashMap<String, ClassCollision>,
}

fn process_file(
    args: &Args,
    path: &Path,
    root: Chunk<'_>,
    filter: Option<&str>,
    seen: &mut HashMap<String, String>,
    report: &mut Report,
) {
    let mut a = FileAssets::default();
    let walk_errors = swbf_assets::for_each_asset(root, &mut |c, lvl| match &c.id.0 {
        b"skel" => {
            if let Ok(s) = model::parse_skeleton(c) {
                a.skels.entry((lvl, s.model.to_ascii_lowercase())).or_insert(s);
            }
        }
        b"modl" => {
            if let Some(n) = swbf_assets::asset_name(c) {
                a.modls.entry((lvl, n.to_ascii_lowercase())).or_insert(c);
            }
        }
        b"coll" => match collision::parse_mesh(c) {
            Ok(m) => {
                report.meshes += 1;
                a.meshes.entry((lvl, m.name.to_ascii_lowercase())).or_default().push(m);
            }
            Err(e) => report.failures.push(format!("{} coll @{:#x}: {e}", path.display(), c.offset)),
        },
        b"prim" => match collision::parse_primitives(c) {
            Ok(p) => {
                report.prim_sets += 1;
                report.primitives += p.primitives.len();
                for q in &p.primitives {
                    *report.kinds.entry(kind_name(&q.shape)).or_default() += 1;
                    *report.stored_masks.entry(("prim", q.mask.map_or("none".into(), Mask::letters))).or_default() += 1;
                }
                let key = (lvl, p.model.to_ascii_lowercase());
                if let Some(old) = a.prims.get_mut(&key) {
                    old.primitives.extend(p.primitives);
                } else {
                    a.prims.insert(key, p);
                }
            }
            Err(e) => report.failures.push(format!("{} prim @{:#x}: {e}", path.display(), c.offset)),
        },
        b"entc" => {
            let (geometry, class) = class_collision(c);
            if let Some(g) = geometry.filter(|_| !class.is_empty()) {
                a.classes.entry(g.to_ascii_lowercase()).or_insert(class);
            }
        }
        _ => {}
    });
    report.failures.extend(walk_errors.iter().map(|e| format!("{}: {e}", path.display())));
    for m in a.meshes.values().flatten() {
        *report.stored_masks.entry(("mesh", m.mask.map_or("none".into(), Mask::letters))).or_default() += 1;
    }
    let mut keys: Vec<&Key> = a.meshes.keys().chain(a.prims.keys()).collect();
    keys.sort();
    keys.dedup();
    if !keys.is_empty() {
        report.files_with += 1;
    }
    for key in keys {
        let meshes: Vec<&CollisionMesh> = a.meshes.get(key).map(|v| v.iter().collect()).unwrap_or_default();
        let prims = a.prims.get(key);
        let name =
            meshes.first().map(|m| m.name.clone()).or_else(|| prims.map(|p| p.model.clone())).unwrap_or_default();
        if filter.is_some_and(|f| !name.to_ascii_lowercase().contains(f)) {
            continue;
        }
        report.models += 1;
        let skel = lookup(&a.skels, key);
        let modl = lookup(&a.modls, key).copied();
        let class = a.classes.get(&key.1);
        report.with_class += usize::from(class.is_some());
        let mc = collision::build(&name, &meshes, prims, skel, class.unwrap_or(&ClassCollision::default()));
        report.warnings += mc.warnings.len();
        for w in &mc.warnings {
            if report.warning_samples.len() < 12 {
                report.warning_samples.push(format!("{} {name}: {w}", path.display()));
            }
        }
        for s in &mc.shapes {
            let src = if s.source == collision::Source::Mesh { "mesh" } else { "prim" };
            *report.effective_masks.entry((src, s.mask.letters())).or_default() += 1;
        }
        let render = modl.and_then(|c| model::parse_model(c).ok());
        if args.check {
            check_model(&mut report.check, &name, &meshes, prims, skel, render.as_ref(), modl.is_some());
        }
        let stem = model::gltf::file_stem(&name);
        if seen.contains_key(&stem) {
            report.duplicates += 1;
            continue;
        }
        seen.insert(stem.clone(), name.clone());
        if args.list {
            print_model(&mc, args.verbose);
            continue;
        }
        if let Err(e) = export(args, &stem, &mc, render.as_ref().map(|m| (m, skel))) {
            report.failures.push(format!("{} {name}: export: {e:#}", path.display()));
            seen.remove(&stem);
            continue;
        }
        report.exported += 1;
    }
}

/// The entry for `key`, else one of the same name in another sub-level.
fn lookup<'m, T>(map: &'m HashMap<Key, T>, key: &Key) -> Option<&'m T> {
    map.get(key).or_else(|| map.iter().find(|(k, _)| k.1 == key.1).map(|(_, v)| v))
}

/// An `entc`'s `GeometryName` and collision properties. A `PROP` is a
/// `u32` FNV-1a name hash and a NUL-terminated value.
fn class_collision(entc: Chunk<'_>) -> (Option<String>, ClassCollision) {
    let geometry_hash = ucfb::fnv1a("GeometryName");
    let mut geometry = None;
    let mut props = Vec::new();
    for c in entc.children().flatten().filter(|c| c.id == b"PROP" && c.data.len() >= 4) {
        let hash = u32::from_le_bytes([c.data[0], c.data[1], c.data[2], c.data[3]]);
        let rest = &c.data[4..];
        let value = String::from_utf8_lossy(&rest[..rest.iter().position(|&b| b == 0).unwrap_or(rest.len())]);
        if hash == geometry_hash && geometry.is_none() {
            geometry = Some(value.into_owned());
        } else {
            props.push((hash, value.into_owned()));
        }
    }
    (geometry, ClassCollision::from_props(props.iter().map(|(h, v)| (*h, v.as_str()))))
}

fn kind_name(s: &PrimitiveShape) -> &'static str {
    match s {
        PrimitiveShape::Sphere { .. } => "sphere (0)",
        PrimitiveShape::Ellipsoid { .. } => "ellipsoid (1)",
        PrimitiveShape::Cylinder { .. } => "cylinder (2)",
        PrimitiveShape::Empty => "empty (3)",
        PrimitiveShape::Box { .. } => "box (4)",
        PrimitiveShape::Unknown { .. } => "unknown",
    }
}

fn print_model(mc: &ModelCollision, verbose: bool) {
    let meshes = mc.shapes.iter().filter(|s| s.source == collision::Source::Mesh).count();
    let tris: usize = mc
        .shapes
        .iter()
        .map(|s| match &s.shape {
            collision::ColliderShape::TriMesh { triangles, .. } => triangles.len(),
            _ => 0,
        })
        .sum();
    println!("{:<44} meshes={meshes:<2} tris={tris:<6} prims={:<3}", mc.model, mc.shapes.len() - meshes);
    if verbose {
        for s in &mc.shapes {
            let b = s.aabb();
            println!(
                "    {:<5} {:<32} mask={:<6} node={:<24} {:?} min {:.2?} max {:.2?}",
                if s.source == collision::Source::Mesh { "mesh" } else { "prim" },
                s.name,
                s.mask.letters(),
                s.node,
                shape_summary(&s.shape),
                b.min,
                b.max
            );
        }
    }
}

fn shape_summary(s: &collision::ColliderShape) -> String {
    match s {
        collision::ColliderShape::TriMesh { vertices, triangles } => {
            format!("trimesh {}v {}t", vertices.len(), triangles.len())
        }
        collision::ColliderShape::Cuboid { half_extents: h } => format!("cuboid {:.2}x{:.2}x{:.2}", h[0], h[1], h[2]),
        collision::ColliderShape::Ball { radius } => format!("ball r{radius:.2}"),
        collision::ColliderShape::Cylinder { half_height, radius } => {
            format!("cylinder r{radius:.2} hh{half_height:.2}")
        }
    }
}

fn export(args: &Args, stem: &str, mc: &ModelCollision, render: Option<(&Model, Option<&Skeleton>)>) -> Result<()> {
    std::fs::write(args.out.join(format!("{stem}.obj")), collision::obj::export(mc))?;
    if args.preview {
        let img = collision::preview::render(render, mc, args.cell);
        let path = args.out.join(format!("{stem}.png"));
        let file = std::fs::File::create(&path).with_context(|| format!("creating {}", path.display()))?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), img.width, img.height);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&img.rgb)?;
    }
    Ok(())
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
fn extent(b: &Aabb) -> f32 {
    (0..3).map(|i| b.max[i] - b.min[i]).fold(0.0, f32::max)
}

fn check_model(
    c: &mut Check,
    name: &str,
    meshes: &[&CollisionMesh],
    prims: Option<&PrimitiveSet>,
    skel: Option<&Skeleton>,
    render: Option<&Model>,
    has_modl: bool,
) {
    if has_modl {
        c.mesh_with_model += meshes.len();
        c.prims_with_model += usize::from(prims.is_some());
    } else if c.orphans.len() < 20 {
        c.orphans.push(name.to_owned());
    }
    let mut nodes: Vec<&str> = meshes.iter().map(|m| m.node.as_str()).collect();
    nodes.extend(prims.iter().flat_map(|p| p.primitives.iter().map(|q| q.parent.as_str())));
    match skel {
        Some(k) => {
            for n in nodes {
                if k.find(n).is_some() {
                    c.nodes_found += 1;
                } else {
                    c.nodes_missing += 1;
                }
            }
        }
        None => c.no_skel += 1,
    }
    let world = skel.map(Skeleton::world_transforms).unwrap_or_default();
    let node_xf =
        |n: &str| skel.and_then(|k| k.find(n)).and_then(|i| world.get(i).copied()).unwrap_or(Transform::IDENTITY);
    let render_tris: Vec<([f32; 3], [f32; 3])> = render
        .map(|m| {
            m.segments
                .iter()
                .zip(m.posed(skel))
                .flat_map(|(s, p)| {
                    s.indices
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .map(|t| {
                            let [a, b, cc] = t.map(|i| p.positions[i as usize]);
                            let n = cross(sub(b, a), sub(cc, a));
                            ([(a[0] + b[0] + cc[0]) / 3.0, (a[1] + b[1] + cc[1]) / 3.0, (a[2] + b[2] + cc[2]) / 3.0], n)
                        })
                        .collect::<Vec<_>>()
                })
                .collect()
        })
        .unwrap_or_default();
    for m in meshes {
        let boxes = m.tree_bounds();
        let tol = 1e-4 * extent(&m.bounds).max(1e-3);
        for (item, b) in m.tree.iter().zip(&boxes) {
            let collision::TreeItem::Leaf { polygon, .. } = item else { continue };
            let poly = &m.polygons[*polygon];
            c.leaves += 1;
            let inside = poly.iter().all(|&i| {
                let p = m.positions[usize::from(i)];
                (0..3).all(|k| p[k] >= b.min[k] - tol && p[k] <= b.max[k] + tol)
            });
            c.leaves_inside += usize::from(inside);
            if poly.len() >= 4 {
                c.polys4 += 1;
                let pts: Vec<[f32; 3]> = poly.iter().map(|&i| m.positions[usize::from(i)]).collect();
                let n = pts.len();
                let edges: Vec<[f32; 3]> = (0..n)
                    .map(|i| cross(sub(pts[(i + 1) % n], pts[i]), sub(pts[(i + 2) % n], pts[(i + 1) % n])))
                    .collect();
                let reference =
                    edges.iter().copied().fold([0.0; 3], |acc, e| [acc[0] + e[0], acc[1] + e[1], acc[2] + e[2]]);
                let len2 = dot(reference, reference);
                c.convex += usize::from(edges.iter().all(|e| dot(*e, reference) >= -1e-6 * len2));
                if len2 > 0.0 {
                    let unit = reference.map(|x| x / len2.sqrt());
                    c.planar += usize::from(pts.iter().all(|p| dot(sub(*p, pts[0]), unit).abs() < 0.01));
                }
            }
        }
        // Signed volume and leaf-vs-render normal agreement, in engine space.
        let xf = node_xf(&m.node);
        let pos: Vec<[f32; 3]> = m.positions.iter().map(|&p| xf.apply(p)).collect();
        let mut vol = 0.0f64;
        for t in m.triangles() {
            let [a, b, cc] = t.map(|i| pos[i as usize]);
            vol += f64::from(dot(a, cross(b, cc)));
        }
        if vol > 0.0 {
            c.volume_pos += 1;
        } else if vol < 0.0 {
            c.volume_neg += 1;
        }
        if !render_tris.is_empty() {
            for poly in m.polygons.iter().take(400) {
                let pts: Vec<[f32; 3]> = poly.iter().map(|&i| pos[usize::from(i)]).collect();
                let n = cross(sub(pts[1], pts[0]), sub(pts[2], pts[0]));
                let nl = dot(n, n).sqrt();
                if nl < 1e-6 {
                    continue;
                }
                let n = n.map(|x| x / nl);
                let center = pts
                    .iter()
                    .fold([0.0; 3], |a, p| [a[0] + p[0], a[1] + p[1], a[2] + p[2]])
                    .map(|x| x / pts.len() as f32);
                // Nearest render triangle lying in (nearly) the same plane.
                let best = render_tris
                    .iter()
                    .filter_map(|(rc, rn)| {
                        let l = dot(*rn, *rn).sqrt();
                        if l < 1e-9 {
                            return None;
                        }
                        let rn = rn.map(|x| x / l);
                        let d = sub(*rc, center);
                        (dot(rn, n).abs() > 0.95 && dot(d, n).abs() < 0.1).then(|| (dot(d, d), dot(rn, n)))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                if let Some((d2, agree)) = best
                    && d2 < 4.0
                {
                    c.leaf_vs_render[usize::from(agree < 0.0)] += 1;
                }
            }
        }
    }
    let Some(render) = render else { return };
    let rb = render.posed_bounds(skel);
    if rb.is_empty() || extent(&rb) < 1e-3 {
        return;
    }
    if !meshes.is_empty() {
        let mut mb = Aabb::empty();
        for m in meshes {
            let xf = node_xf(&m.node);
            m.positions.iter().for_each(|&p| mb.grow(xf.apply(p)));
        }
        c.mesh_ratio.push(extent(&mb) / extent(&rb));
        let tol = 0.02 * extent(&rb);
        let same = (0..3).all(|i| (mb.min[i] - rb.min[i]).abs() <= tol && (mb.max[i] - rb.max[i]).abs() <= tol);
        let missing = skel.is_some_and(|k| meshes.iter().any(|m| k.find(&m.node).is_none()));
        let slot = &mut c.mesh_box_match[usize::from(missing)];
        slot[0] += usize::from(same);
        slot[1] += 1;
        // Meshes on a node that moves them: does the node transform help?
        for m in meshes {
            let xf = node_xf(&m.node);
            if is_identity(&xf) {
                continue;
            }
            let fits = |f: &dyn Fn([f32; 3]) -> [f32; 3]| {
                let mut b = Aabb::empty();
                m.positions.iter().for_each(|&p| b.grow(f(p)));
                rb.contains(&b, tol)
            };
            c.moved_mesh_fit[0] += usize::from(fits(&|p| xf.apply(p)));
            c.moved_mesh_fit[1] += usize::from(fits(&|p| p));
            c.moved_mesh_fit[2] += 1;
        }
    }
    let Some(prims) = prims else { return };
    // Union of primitive boxes in engine space under three readings:
    // as parsed (box half extents, cylinder full height), box sizes as full
    // extents, cylinder height as half height.
    let mut unions = [Aabb::empty(), Aabb::empty(), Aabb::empty()];
    let tol = 0.05 + 0.05 * extent(&rb);
    for p in &prims.primitives {
        let world_xf = node_xf(&p.parent).then_after(&p.transform);
        let mut transposed = p.transform;
        transposed.rotation = std::array::from_fn(|i| std::array::from_fn(|j| p.transform.rotation[j][i]));
        let world_t = node_xf(&p.parent).then_after(&transposed);
        for (h, u) in unions.iter_mut().enumerate() {
            let Some(half) = half_extents(&p.shape, h) else { continue };
            corners(half).into_iter().for_each(|q| u.grow(world_xf.apply(q)));
        }
        if let Some(half) = half_extents(&p.shape, 0)
            && extent(&rb) > 0.0
        {
            c.xfrm_tested += 1;
            for (k, xf) in [world_xf, world_t].iter().enumerate() {
                let mut b = Aabb::empty();
                corners(half).into_iter().for_each(|q| b.grow(xf.apply(q)));
                c.xfrm_fit[k] += usize::from(rb.contains(&b, tol));
            }
            let parent = node_xf(&p.parent);
            if !is_identity(&parent) {
                for (k, xf) in [world_xf, p.transform].iter().enumerate() {
                    let mut b = Aabb::empty();
                    corners(half).into_iter().for_each(|q| b.grow(xf.apply(q)));
                    c.moved_prim_fit[k] += usize::from(rb.contains(&b, tol));
                }
                c.moved_prim_fit[2] += 1;
            }
        }
    }
    if meshes.is_empty()
        && let [p] = prims.primitives.as_slice()
        && let PrimitiveShape::Cylinder { radius, height } = p.shape
        && radius < height
    {
        // A lone cylinder longer than wide: its length against the render
        // mesh's largest extent, reading the height as full / half.
        c.lone_cylinder.push([height / extent(&rb), 2.0 * height / extent(&rb)]);
    }
    if meshes.is_empty() && !unions[0].is_empty() {
        for (h, u) in unions.iter().enumerate() {
            c.prim_only_ratio[h].push(extent(u) / extent(&rb));
        }
    }
}

/// Local half extents of a primitive's bounding box under reading `h` (see
/// [`check_model`]).
fn half_extents(s: &PrimitiveShape, h: usize) -> Option<[f32; 3]> {
    Some(match *s {
        PrimitiveShape::Sphere { radius } => [radius; 3],
        PrimitiveShape::Ellipsoid { radii } => radii,
        PrimitiveShape::Cylinder { radius, height } => {
            let hh = if h == 2 { height } else { height * 0.5 };
            [radius, hh, radius]
        }
        PrimitiveShape::Box { half_extents: e } => {
            if h == 1 {
                e.map(|x| x * 0.5)
            } else {
                e
            }
        }
        PrimitiveShape::Empty | PrimitiveShape::Unknown { .. } => return None,
    })
}

fn corners(h: [f32; 3]) -> [[f32; 3]; 8] {
    std::array::from_fn(|i| {
        [
            if i & 1 != 0 { h[0] } else { -h[0] },
            if i & 2 != 0 { h[1] } else { -h[1] },
            if i & 4 != 0 { h[2] } else { -h[2] },
        ]
    })
}

fn is_identity(t: &Transform) -> bool {
    let i = Transform::IDENTITY;
    let close = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3);
    close(&t.translation, &i.translation) && close(t.rotation.as_flattened(), i.rotation.as_flattened())
}

fn median(v: &[f32]) -> f32 {
    let mut v = v.to_vec();
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f32::NAN)
}

fn print_report(r: &Report, check: bool, secs: f64) {
    println!();
    println!(
        "{} files ({} with collision), {} coll, {} prim ({} primitives), {} models ({} unique, {} duplicate), \
         {} exported, {} with class overrides, {} failures, {secs:.1}s",
        r.files,
        r.files_with,
        r.meshes,
        r.prim_sets,
        r.primitives,
        r.models,
        r.models - r.duplicates,
        r.duplicates,
        r.exported,
        r.with_class,
        r.failures.len()
    );
    for f in &r.failures {
        println!("  FAIL {f}");
    }
    println!("primitive kinds: {:?}", r.kinds);
    println!("stored masks: {:?}", r.stored_masks);
    println!("effective masks: {:?}", r.effective_masks);
    println!("build warnings: {}", r.warnings);
    for w in &r.warning_samples {
        println!("  {w}");
    }
    if !check {
        return;
    }
    let c = &r.check;
    println!("check:");
    println!(
        "  coll with a modl of that name: {} of {}; prim sets: {} of {}",
        c.mesh_with_model, r.meshes, c.prims_with_model, r.prim_sets
    );
    if !c.orphans.is_empty() {
        println!("  models without modl (first 20): {}", c.orphans.join(", "));
    }
    println!(
        "  nodes in skeleton: {} found, {} missing; models without skel: {}",
        c.nodes_found, c.nodes_missing, c.no_skel
    );
    println!("  leaf polygons inside their dequantized box: {} of {}", c.leaves_inside, c.leaves);
    println!("  4+ vertex polygons in fan order: convex {} planar(1cm) {} of {}", c.convex, c.planar, c.polys4);
    println!("  mesh signed volume (engine space, RH cross): {} positive, {} negative", c.volume_pos, c.volume_neg);
    println!(
        "  leaf normal (engine, RH cross) vs nearest coplanar render triangle: {} agree, {} opposite",
        c.leaf_vs_render[0], c.leaf_vs_render[1]
    );
    println!("  mesh extent / render extent: median {:.3} over {}", median(&c.mesh_ratio), c.mesh_ratio.len());
    println!(
        "  primitive-only models, union extent / render extent: as parsed {:.3}, boxes as full size {:.3}, \
         cylinder height as half {:.3} (over {})",
        median(&c.prim_only_ratio[0]),
        median(&c.prim_only_ratio[1]),
        median(&c.prim_only_ratio[2]),
        c.prim_only_ratio[0].len()
    );
    println!(
        "  mesh box = render box (2%): node in skel {} of {}, node not in skel (identity) {} of {}",
        c.mesh_box_match[0][0], c.mesh_box_match[0][1], c.mesh_box_match[1][0], c.mesh_box_match[1][1]
    );
    println!(
        "  meshes on a moving node, inside render box: with node transform {}, without {}, of {}",
        c.moved_mesh_fit[0], c.moved_mesh_fit[1], c.moved_mesh_fit[2]
    );
    println!(
        "  primitives on a moving node, inside render box: with node transform {}, without {}, of {}",
        c.moved_prim_fit[0], c.moved_prim_fit[1], c.moved_prim_fit[2]
    );
    let full: Vec<f32> = c.lone_cylinder.iter().map(|r| r[0]).collect();
    let half: Vec<f32> = c.lone_cylinder.iter().map(|r| r[1]).collect();
    println!(
        "  lone-cylinder models, length / render extent: height as full {:.3}, as half {:.3} (over {})",
        median(&full),
        median(&half),
        full.len()
    );
    println!(
        "  primitives inside render bounds: XFRM as skel (transposed) {} / as stored {} of {}",
        c.xfrm_fit[0], c.xfrm_fit[1], c.xfrm_tested
    );
}
