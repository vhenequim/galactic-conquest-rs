//! `gctool terrain`: decode a map's `tern`, check it, and write pictures and
//! a mesh of it.
//!
//! For one `.lvl` the outputs go straight into `<out>` (default
//! `out/terrain`); for a folder, into `<out>/<terrain name>/`:
//!
//! - `heightmap.png`: 8-bit grey, one pixel per lattice point, black = lowest.
//! - `relief.png`: top-down view of the layer textures (decoded from the same
//!   file) blended by the terrain's weights, hill-shaded and lit by `LUMI`.
//!   Cut-outs are red, water blue.
//! - `blend.png`: the weights alone, one colour per layer.
//! - `terrain.obj`: the render mesh ([`Terrain::mesh`]).
//!
//! Images are seen from above in glTF space: right is +X, down is +Z (the
//! engine's x grows to the left). `--check` only verifies (no files) and
//! prints the format checks; the run fails when any `tern` fails to parse.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use swbf_assets::terrain::{self, Tern, Terrain, patch};
use swbf_assets::texture::{self, Image, Texture};
use ucfb::Chunk;

#[derive(clap::Args)]
pub struct Args {
    /// A .lvl file or a folder of them [default: the install's _lvl_pc].
    pub input: Option<PathBuf>,
    /// Output folder.
    #[arg(long, default_value = "out/terrain")]
    pub out: PathBuf,
    /// Verify only: write nothing, print the format checks.
    #[arg(long)]
    pub check: bool,
    /// Pixels per grid cell in relief.png and blend.png [default: fit 1024].
    #[arg(long)]
    pub px: Option<u32>,
}

pub fn run(args: Args) -> Result<()> {
    let input = crate::input_or_install(args.input.clone())?;
    let single = input.is_file();
    let files: Vec<PathBuf> = crate::lvl_files(&input)?.into_iter().filter(|p| !skipped(p)).collect();
    let mut failures = Vec::new();
    let mut total = Checks::default();
    let (mut found, mut grounds) = (0, 0);
    for path in &files {
        let bytes = crate::read_file(path)?;
        let root = match Chunk::root(&bytes) {
            Ok(r) => r,
            Err(e) => {
                failures.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        let (terns, errors) = swbf_assets::assets_of(root, b"tern");
        failures.extend(errors.iter().map(|e| format!("{}: {e}", path.display())));
        for (c, _) in terns {
            found += 1;
            let rel = path.strip_prefix(&input).unwrap_or(path).display().to_string();
            let tern = match terrain::parse(c) {
                Ok(t) => t,
                Err(e) => {
                    failures.push(format!("{rel} tern @{:#x}: {e}", c.offset));
                    continue;
                }
            };
            print_summary(&rel, &tern);
            let Some(t) = &tern.terrain else { continue };
            grounds += 1;
            let mut ck = Checks::default();
            check(&mut ck, t, c);
            ck.print("  ");
            if let Some(w) = &tern.water {
                check_water(w, t);
            }
            total.add(&ck);
            if !args.check {
                let out = if single { args.out.clone() } else { args.out.join(texture::file_stem(&tern.name)) };
                write_outputs(&args, &out, root, &tern, t).with_context(|| format!("writing {}", out.display()))?;
                println!("  wrote {}", out.display());
            }
        }
    }
    println!("\n{} files, {found} tern chunks, {grounds} with ground, {} failures", files.len(), failures.len());
    if grounds > 1 {
        println!("totals:");
        total.print("  ");
    }
    for f in &failures {
        eprintln!("FAILED {f}");
    }
    if !failures.is_empty() {
        bail!("{} failures", failures.len());
    }
    Ok(())
}

fn skipped(p: &Path) -> bool {
    p.components().any(|c| {
        let s = c.as_os_str().to_string_lossy().to_ascii_lowercase();
        s == "sound" || s == "movies"
    })
}

fn print_summary(rel: &str, tern: &Tern) {
    let mut s = format!("{rel}: tern {:?}", tern.name);
    if let Some(w) = &tern.water {
        let cells = w.map.iter().filter(|&&v| v != 0).count();
        let _ = write!(s, ", water {}x{} cells of {} ({cells} wet)", w.cells, w.cells, w.cell_size);
        for l in &w.layers {
            let _ = write!(s, " [{:?} at y {}]", l.texture, l.height);
        }
    }
    let Some(t) = &tern.terrain else {
        println!("{s}, no ground");
        return;
    };
    let i = &t.info;
    let (lo, hi) = t.heights().iter().fold((f32::MAX, f32::MIN), |(a, b), &h| (a.min(h), b.max(h)));
    let [x0, z0, x1, z1] = t.bounds();
    println!(
        "{s}\n  grid {g}x{g} cells of {u} ({size} units), x {x0}..{x1}, z {z0}..{z1}; height scale {hs}, \
         heights {lo:.2}..{hi:.2} (INFO floor {f}, ceiling {c}), flags {fl}",
        g = i.grid_size,
        u = i.grid_unit,
        size = i.grid_size as f32 * i.grid_unit,
        hs = i.height_scale,
        f = i.height_floor,
        c = i.height_ceiling,
        fl = i.flags
    );
    for (k, l) in t.layers.iter().enumerate() {
        println!(
            "  layer {k}: {:?} scale {} axis {} rotation {} detail {:?}",
            l.texture, l.scale, l.axis, l.rotation, l.detail
        );
    }
    let cut = t.patches.iter().filter(|p| p.cut.is_some()).count();
    let holes =
        (0..t.grid()).flat_map(|z| (0..t.grid()).map(move |x| (x, z))).filter(|&(x, z)| t.is_hole_cell(x, z)).count();
    println!(
        "  detail {:?}; {} patches ({cut} cut), {} cutters, {holes} hole cells, foliage {} cells, DCAL {} bytes",
        t.detail_texture,
        t.patches.len(),
        t.cutters.len(),
        t.foliage.iter().filter(|&&v| v != 0).count(),
        t.decals.len()
    );
}

/// Format checks; every counter named `bad_*` or `*_mismatch` should be 0.
#[derive(Default)]
struct Checks {
    patches: usize,
    cut_patches: usize,
    regular_vertices: usize,
    /// Compressed height (units * scale) vs the float buffer, regular patches.
    max_float_height_diff: f32,
    /// Lattice points where two neighbouring regular patches disagree.
    edge_height_mismatch: usize,
    edge_weight_mismatch: usize,
    /// Vertices whose weights do not sum to 255, or use a slot past the
    /// patch's layer count.
    bad_weight_sum: usize,
    bad_weight_slot: usize,
    /// Cut-patch vertices whose weights do not sum to 255, and the largest
    /// difference from 255.
    cut_weight_sum_off: usize,
    cut_weight_sum_max_dev: u32,
    /// HGT8 + HEXP vs regular patch heights.
    hgt8_compared: usize,
    hgt8_mismatch: usize,
    hexp_min2_mismatch: usize,
    /// HEXP flag bits vs the cut patches of the tile (bit = 2x2 patch index).
    hexp_flags_match_cuts: usize,
    hexp_flags_differ: usize,
    /// LUMI vs the vertex light (R + G + B) / 3, regular patches.
    lumi_compared: usize,
    lumi_mismatch: usize,
    /// Lattice points whose vertex light is not grey (R, G, B differ).
    light_not_grey: usize,
    /// COMN strip triangles vs the triangulation `mesh()` uses.
    comn_triangle_mismatch: usize,
    /// COMN triangles whose right-handed face normal points down.
    comn_bad_winding: usize,
    /// Cut-edge vertices (off the lattice) on a cutter plane / not.
    cut_vertices_on_plane: usize,
    cut_vertices_off_plane: usize,
    /// Hole cell centres inside a cutter footprint / outside every cutter.
    holes_in_cutter: usize,
    holes_outside: usize,
    /// Regular (non-hole) cell centres inside some cutter's walls.
    ground_in_cutter: usize,
    /// Cut-patch triangles whose face normal points down.
    cut_bad_winding: usize,
}

impl Checks {
    fn add(&mut self, o: &Checks) {
        self.patches += o.patches;
        self.cut_patches += o.cut_patches;
        self.regular_vertices += o.regular_vertices;
        self.max_float_height_diff = self.max_float_height_diff.max(o.max_float_height_diff);
        self.edge_height_mismatch += o.edge_height_mismatch;
        self.edge_weight_mismatch += o.edge_weight_mismatch;
        self.bad_weight_sum += o.bad_weight_sum;
        self.bad_weight_slot += o.bad_weight_slot;
        self.cut_weight_sum_off += o.cut_weight_sum_off;
        self.cut_weight_sum_max_dev = self.cut_weight_sum_max_dev.max(o.cut_weight_sum_max_dev);
        self.hgt8_compared += o.hgt8_compared;
        self.hgt8_mismatch += o.hgt8_mismatch;
        self.hexp_min2_mismatch += o.hexp_min2_mismatch;
        self.hexp_flags_match_cuts += o.hexp_flags_match_cuts;
        self.hexp_flags_differ += o.hexp_flags_differ;
        self.lumi_compared += o.lumi_compared;
        self.lumi_mismatch += o.lumi_mismatch;
        self.light_not_grey += o.light_not_grey;
        self.comn_triangle_mismatch += o.comn_triangle_mismatch;
        self.comn_bad_winding += o.comn_bad_winding;
        self.cut_vertices_on_plane += o.cut_vertices_on_plane;
        self.cut_vertices_off_plane += o.cut_vertices_off_plane;
        self.holes_in_cutter += o.holes_in_cutter;
        self.holes_outside += o.holes_outside;
        self.ground_in_cutter += o.ground_in_cutter;
        self.cut_bad_winding += o.cut_bad_winding;
    }

    fn print(&self, pad: &str) {
        println!(
            "{pad}check: {} patches ({} cut), {} regular vertices; float vs compressed height max diff {:.5}",
            self.patches, self.cut_patches, self.regular_vertices, self.max_float_height_diff
        );
        println!(
            "{pad}  edges: height mismatch {}, weight mismatch {}; weights: bad sum {}, bad slot {}; \
             cut vertices off 255 {} (max by {})",
            self.edge_height_mismatch,
            self.edge_weight_mismatch,
            self.bad_weight_sum,
            self.bad_weight_slot,
            self.cut_weight_sum_off,
            self.cut_weight_sum_max_dev
        );
        println!(
            "{pad}  HGT8: {} compared, {} mismatch; HEXP min2 mismatch {}, flags = cut patches {} / differ {}",
            self.hgt8_compared,
            self.hgt8_mismatch,
            self.hexp_min2_mismatch,
            self.hexp_flags_match_cuts,
            self.hexp_flags_differ
        );
        println!(
            "{pad}  LUMI: {} compared, {} differ from the vertex light; vertex light not grey {}",
            self.lumi_compared, self.lumi_mismatch, self.light_not_grey
        );
        println!(
            "{pad}  COMN: triangle mismatch {}, bad winding {}; cut patch triangles facing down {}",
            self.comn_triangle_mismatch, self.comn_bad_winding, self.cut_bad_winding
        );
        println!(
            "{pad}  cuts: edge vertices on a plane {} / off {}; hole cells in a cutter {} / outside {}; ground in a cutter {}",
            self.cut_vertices_on_plane,
            self.cut_vertices_off_plane,
            self.holes_in_cutter,
            self.holes_outside,
            self.ground_in_cutter
        );
    }
}

fn face_up(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> f32 {
    let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
    // y of the right-handed cross product.
    u[2] * v[0] - u[0] * v[2]
}

/// How well the water map agrees with "the ground is below the water" under
/// each way of reading it: cells (z-major as decoded, or x-major) and
/// nibbles (low first as decoded, or high first).
fn check_water(w: &terrain::Water, t: &Terrain) {
    let Some(layer) = w.layers.first() else { return };
    let n = w.cells as usize;
    let below = |cx: usize, cz: usize| {
        let x = -w.half_extent[0] + (cx as f32 + 0.5) * w.cell_size;
        let z = -w.half_extent[1] + (cz as f32 + 0.5) * w.cell_size;
        let [x0, z0, x1, z1] = t.bounds();
        (x0..x1).contains(&x) && (z0..z1).contains(&z) && t.height_at(x, z) < layer.height
    };
    let mut agree = [0usize; 4];
    let mut wet = 0;
    for cz in 0..n {
        for cx in 0..n {
            let b = below(cx, cz);
            wet += usize::from(w.map[cz * n + cx] != 0);
            for (k, a) in agree.iter_mut().enumerate() {
                let i = if k & 1 == 0 { cz * n + cx } else { cx * n + cz };
                // Swap nibbles within a byte for the high-first reading.
                let i = if k & 2 == 0 { i } else { i ^ 1 };
                *a += usize::from((w.map[i] != 0) == b);
            }
        }
    }
    println!(
        "  water map vs ground below the water ({wet} wet cells of {}): agree z-major {}, x-major {}, \
         z-major nibbles swapped {}, x-major nibbles swapped {}",
        n * n,
        agree[0],
        agree[1],
        agree[2],
        agree[3]
    );
}

fn check(ck: &mut Checks, t: &Terrain, tern: Chunk<'_>) {
    let ps = t.info.patch_size as usize;
    let pv = ps + 1;
    let per_side = t.grid() / ps;
    let scale = t.info.height_scale;
    ck.patches = t.patches.len();
    ck.cut_patches = t.patches.iter().filter(|p| p.cut.is_some()).count();

    // Weights, float vs compressed, edges.
    let sum_ok =
        |w: &[u8; 3], n: usize| (w.iter().map(|&x| u32::from(x)).sum::<u32>() == 255, w[n..].iter().all(|&x| x == 0));
    for p in &t.patches {
        let n = p.layers.len();
        for v in &p.lattice {
            ck.regular_vertices += 1;
            ck.max_float_height_diff = ck.max_float_height_diff.max((v.units as f32 * scale - v.float_height).abs());
            let (s, slot) = sum_ok(&v.weights, n);
            ck.bad_weight_sum += usize::from(!s);
            ck.bad_weight_slot += usize::from(!slot);
        }
        if let Some(cut) = &p.cut {
            let used: HashSet<u32> = cut.indices.iter().copied().collect();
            for &i in &used {
                let w = &cut.weights[i as usize];
                let (s, slot) = sum_ok(w, n);
                ck.cut_weight_sum_off += usize::from(!s);
                let sum = w.iter().map(|&x| u32::from(x)).sum::<u32>();
                ck.cut_weight_sum_max_dev = ck.cut_weight_sum_max_dev.max(sum.abs_diff(255));
                ck.bad_weight_slot += usize::from(!slot);
            }
            for tri in cut.indices.as_chunks::<3>().0 {
                let [a, b, c] = tri.map(|i| cut.positions[i as usize]);
                // Degenerate slivers along cut edges have no meaningful up.
                if face_up(a, b, c) < -1e-3 {
                    ck.cut_bad_winding += 1;
                }
            }
        }
    }
    let full_weights = |p: &patch::Patch, v: usize| {
        let mut w = vec![0u16; t.layers.len()];
        for (&l, &x) in p.layers.iter().zip(&p.lattice[v].weights) {
            w[usize::from(l)] += u16::from(x);
        }
        w
    };
    for p in t.patches.iter().filter(|p| p.cut.is_none()) {
        let right = (p.col + 1 < per_side).then(|| &t.patches[p.row * per_side + p.col + 1]);
        let down = (p.row + 1 < per_side).then(|| &t.patches[(p.row + 1) * per_side + p.col]);
        for k in 0..pv {
            let pairs = [
                right.filter(|q| q.cut.is_none()).map(|q| (q, k * pv + ps, k * pv)),
                down.filter(|q| q.cut.is_none()).map(|q| (q, ps * pv + k, k)),
            ];
            for (q, a, b) in pairs.into_iter().flatten() {
                ck.edge_height_mismatch += usize::from(p.lattice[a].units != q.lattice[b].units);
                ck.edge_weight_mismatch += usize::from(full_weights(p, a) != full_weights(q, b));
            }
        }
    }

    // HGT8 against regular patches, HEXP fields.
    let g = t.grid();
    let tile = t.info.tile_size as usize;
    let tiles_side = g / tile;
    if !t.tiles.is_empty() {
        let hgt8 = tern.child(b"HGT8").and_then(|c| terrain::unpack_bits(c.data, g * g).ok());
        for (ti, ht) in t.tiles.iter().enumerate() {
            ck.hexp_min2_mismatch += usize::from(ht.min != ht.min2);
            let (tx, tz) = (ti % tiles_side * tile, ti / tiles_side * tile);
            if tile == 2 * ps {
                let mut mask = 0u8;
                for k in 0..4 {
                    let (pc, pr) = (tx / ps + k % 2, tz / ps + k / 2);
                    if t.patches[pr * per_side + pc].cut.is_some() {
                        mask |= 1 << k;
                    }
                }
                if mask == ht.flags {
                    ck.hexp_flags_match_cuts += 1;
                } else {
                    ck.hexp_flags_differ += 1;
                }
            }
            let Some(bytes) = &hgt8 else { continue };
            for j in 0..tile * tile {
                let (ix, iz) = (tx + j % tile, tz + j / tile);
                let p = &t.patches[(iz / ps) * per_side + ix / ps];
                if p.cut.is_some() {
                    continue;
                }
                let v = &p.lattice[(iz % ps) * pv + ix % ps];
                let units = i32::from(ht.min) + (i32::from(bytes[ti * tile * tile + j]) << ht.shift.min(16));
                ck.hgt8_compared += 1;
                ck.hgt8_mismatch += usize::from(units != v.units);
            }
        }
    }

    // LUMI against the vertex light.
    for iz in 0..=g {
        for ix in 0..=g {
            let [r, gg, b] = t.light(ix, iz);
            ck.light_not_grey += usize::from(r != gg || gg != b);
        }
    }
    for p in t.patches.iter().filter(|p| p.cut.is_none()) {
        for (v, lv) in p.lattice.iter().enumerate() {
            let (ix, iz) = (p.col * ps + v % pv, p.row * ps + v / pv);
            if ix < g
                && iz < g
                && let Some(l) = t.lumi(ix, iz)
            {
                ck.lumi_compared += 1;
                let avg = lv.light.iter().map(|&c| u32::from(c)).sum::<u32>() / 3;
                ck.lumi_mismatch += usize::from(u32::from(l) != avg);
            }
        }
    }

    // COMN triangulation and winding.
    if let Some(Ok(Some(tris))) = tern.child(b"PCHS").map(patch::common_triangles) {
        let norm = |t: &[u32]| {
            let mut s = [t[0], t[1], t[2]];
            s.sort_unstable();
            s
        };
        let comn: HashSet<[u32; 3]> = tris.as_chunks::<3>().0.iter().map(|t| norm(t)).collect();
        let mut mine = HashSet::new();
        for cz in 0..ps as u32 {
            for cx in 0..ps as u32 {
                let at = |dx: u32, dz: u32| (cz + dz) * pv as u32 + cx + dx;
                if cz % 2 == 0 {
                    mine.insert(norm(&[at(0, 0), at(1, 1), at(1, 0)]));
                    mine.insert(norm(&[at(0, 0), at(0, 1), at(1, 1)]));
                } else {
                    mine.insert(norm(&[at(1, 1), at(1, 0), at(0, 1)]));
                    mine.insert(norm(&[at(0, 1), at(1, 0), at(0, 0)]));
                }
            }
        }
        ck.comn_triangle_mismatch += comn.symmetric_difference(&mine).count();
        let flat = |v: u32| [(v as usize % pv) as f32, 0.0, (v as usize / pv) as f32];
        for tri in tris.as_chunks::<3>().0 {
            if face_up(flat(tri[0]), flat(tri[1]), flat(tri[2])) <= 0.0 {
                ck.comn_bad_winding += 1;
            }
        }
    }

    // Cut-outs against the cutters.
    let u = t.info.grid_unit;
    let [x0, z0, ..] = t.bounds();
    for p in &t.patches {
        let Some(cut) = &p.cut else { continue };
        let used: HashSet<u32> = cut.indices.iter().copied().collect();
        for &i in &used {
            let q = cut.positions[i as usize];
            let (fx, fz) = ((q[0] - x0) / u, (q[2] - z0) / u);
            if (fx - fx.round()).abs() < 0.01 && (fz - fz.round()).abs() < 0.01 {
                continue;
            }
            let near = t
                .cutters
                .iter()
                .flat_map(|c| &c.planes)
                .any(|n| (n[0] * q[0] + n[1] * q[1] + n[2] * q[2] + n[3]).abs() < 0.05);
            if near {
                ck.cut_vertices_on_plane += 1;
            } else {
                ck.cut_vertices_off_plane += 1;
            }
        }
    }
    for cz in 0..g {
        for cx in 0..g {
            let (x, z) = (x0 + (cx as f32 + 0.5) * u, z0 + (cz as f32 + 0.5) * u);
            let inside = t.cutters.iter().any(|c| c.contains_xz(x, z));
            let in_cut_patch = t.patches[(cz / ps) * per_side + cx / ps].cut.is_some();
            if t.is_hole_cell(cx, cz) {
                if inside {
                    ck.holes_in_cutter += 1;
                } else {
                    ck.holes_outside += 1;
                }
            } else if inside && !in_cut_patch {
                ck.ground_in_cutter += 1;
            }
        }
    }
}

fn write_outputs(args: &Args, out: &Path, root: Chunk<'_>, tern: &Tern, t: &Terrain) -> Result<()> {
    std::fs::create_dir_all(out)?;
    let (g, side) = (t.grid(), t.side());
    let (lo, hi) = t.heights().iter().fold((f32::MAX, f32::MIN), |(a, b), &h| (a.min(h), b.max(h)));
    let range = (hi - lo).max(1e-6);
    // Heightmap: right = +X glTF = decreasing engine ix.
    let mut grey = Vec::with_capacity(side * side);
    for iz in 0..side {
        grey.extend((0..side).map(|c| ((t.height(g - c, iz) - lo) / range * 255.0).round() as u8));
    }
    write_png(&out.join("heightmap.png"), &grey, side as u32, side as u32, png::ColorType::Grayscale)?;

    let px = args.px.unwrap_or_else(|| (1024 / g as u32).max(1));
    let size = g as u32 * px;
    let textures = layer_textures(root, t, px as f32 / t.info.grid_unit);
    for (l, img) in t.layers.iter().zip(&textures) {
        if img.is_none() {
            eprintln!("  note: layer texture {:?} not found or not decodable; drawn grey", l.texture);
        }
    }
    let side_pts = (0..side).flat_map(|z| (0..side).map(move |x| (x, z)));
    let max_light = side_pts.map(|(x, z)| t.light(x, z).into_iter().max().unwrap_or(0)).max().unwrap_or(255).max(1);
    let sun = normalize3([-0.6, 1.0, -0.4]);
    let palette: [[f32; 3]; 8] = [
        [230.0, 80.0, 60.0],
        [70.0, 170.0, 70.0],
        [60.0, 110.0, 230.0],
        [230.0, 200.0, 60.0],
        [190.0, 80.0, 200.0],
        [60.0, 200.0, 200.0],
        [240.0, 140.0, 40.0],
        [150.0, 150.0, 150.0],
    ];
    let [x0, z0, x1, _] = t.bounds();
    let mut relief = vec![0u8; (size * size * 3) as usize];
    let mut blend = vec![0u8; (size * size * 3) as usize];
    for py in 0..size {
        for pxi in 0..size {
            // glTF x grows to the right: engine x = x1 - ...
            let x = x1 - (pxi as f32 + 0.5) / size as f32 * (x1 - x0);
            let z = z0 + (py as f32 + 0.5) / size as f32 * (x1 - x0);
            let mut col = [0f32; 3];
            let mut bcol = [0f32; 3];
            for (k, layer) in t.layers.iter().enumerate() {
                let w = t.weight_at(x, z, k);
                if w <= 0.0 {
                    continue;
                }
                let c = textures[k].as_ref().map_or([128.0; 3], |img| sample(img, layer.uv([x, 0.0, z])));
                for i in 0..3 {
                    col[i] += c[i] * w;
                    bcol[i] += palette[k % palette.len()][i] * w;
                }
            }
            let n = t.normal_at(x, z);
            let n = [-n[0], n[1], n[2]];
            let lambert = (n[0] * sun[0] + n[1] * sun[1] + n[2] * sun[2]).max(0.0);
            let light = t.light_at(x, z).map(|l| l / f32::from(max_light));
            let shade = 0.35 + 0.75 * lambert;
            let mut rgb: [f32; 3] = std::array::from_fn(|i| col[i] * shade * (0.4 + 0.6 * light[i]));
            if let Some(w) = &tern.water
                && w.is_water(x, z)
                && w.layers.first().is_some_and(|l| t.height_at(x, z) < l.height)
            {
                rgb = [rgb[0] * 0.4 + 20.0, rgb[1] * 0.5 + 60.0, rgb[2] * 0.5 + 120.0];
            }
            if t.is_hole(x, z) {
                rgb = [200.0, 30.0, 30.0];
                bcol = [0.0; 3];
            }
            let o = ((py * size + pxi) * 3) as usize;
            for i in 0..3 {
                relief[o + i] = rgb[i].clamp(0.0, 255.0) as u8;
                blend[o + i] = bcol[i].clamp(0.0, 255.0) as u8;
            }
        }
    }
    write_png(&out.join("relief.png"), &relief, size, size, png::ColorType::Rgb)?;
    write_png(&out.join("blend.png"), &blend, size, size, png::ColorType::Rgb)?;
    write_obj(&out.join("terrain.obj"), &t.mesh())?;
    Ok(())
}

/// Decode each layer's texture from the file at the mip closest to the
/// relief's resolution (`px_per_unit` pixels per world unit).
fn layer_textures(root: Chunk<'_>, t: &Terrain, px_per_unit: f32) -> Vec<Option<Image>> {
    let (texs, _) = swbf_assets::assets_of(root, b"tex_");
    let mut by_name: HashMap<String, Chunk<'_>> = HashMap::new();
    for (c, _) in texs {
        if let Some(n) = swbf_assets::asset_name(c) {
            by_name.entry(n.to_ascii_lowercase()).or_insert(c);
        }
    }
    let mut cache: BTreeMap<(String, u32), Option<Image>> = BTreeMap::new();
    t.layers
        .iter()
        .map(|l| {
            let want = (l.scale * px_per_unit).max(1.0) as u32;
            cache
                .entry((l.texture.to_ascii_lowercase(), want))
                .or_insert_with(|| {
                    let c = by_name.get(&l.texture.to_ascii_lowercase())?;
                    let tex = Texture::parse(*c).ok()?;
                    let tf = tex.best()?;
                    let mut mip = 0;
                    while mip + 1 < tf.mip_count as usize && texture::mip_dims(tf, mip + 1).0 >= want {
                        mip += 1;
                    }
                    texture::decode(tf, 0, mip).ok()
                })
                .clone()
        })
        .collect()
}

/// Bilinear, wrapping sample of an image at texture coordinates.
fn sample(img: &Image, uv: [f32; 2]) -> [f32; 3] {
    let (w, h) = (img.width as f32, img.height as f32);
    let fx = (uv[0] * w - 0.5).rem_euclid(w);
    let fy = (uv[1] * h - 0.5).rem_euclid(h);
    let (x0, y0) = (fx.floor() as u32 % img.width, fy.floor() as u32 % img.height);
    let (x1, y1) = ((x0 + 1) % img.width, (y0 + 1) % img.height);
    let (tx, ty) = (fx.fract(), fy.fract());
    let px = |x: u32, y: u32| {
        let o = ((y * img.width + x) * 4) as usize;
        [f32::from(img.rgba[o]), f32::from(img.rgba[o + 1]), f32::from(img.rgba[o + 2])]
    };
    let (a, b, c, d) = (px(x0, y0), px(x1, y0), px(x0, y1), px(x1, y1));
    std::array::from_fn(|i| (a[i] * (1.0 - tx) + b[i] * tx) * (1.0 - ty) + (c[i] * (1.0 - tx) + d[i] * tx) * ty)
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / l, v[1] / l, v[2] / l]
}

fn write_png(path: &Path, data: &[u8], w: u32, h: u32, color: png::ColorType) -> Result<()> {
    let file = std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?;
    let mut enc = png::Encoder::new(BufWriter::new(file), w, h);
    enc.set_color(color);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header()?;
    wr.write_image_data(data)?;
    Ok(())
}

fn write_obj(path: &Path, m: &terrain::TerrainMesh) -> Result<()> {
    let file = std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?;
    let mut w = BufWriter::new(file);
    writeln!(w, "# terrain mesh, glTF space (right-handed, +Y up), written by gctool terrain")?;
    for p in &m.positions {
        writeln!(w, "v {} {} {}", p[0], p[1], p[2])?;
    }
    for t in &m.uvs {
        writeln!(w, "vt {} {}", t[0], 1.0 - t[1])?;
    }
    for n in &m.normals {
        writeln!(w, "vn {} {} {}", n[0], n[1], n[2])?;
    }
    for t in m.indices.as_chunks::<3>().0 {
        let [a, b, c] = t.map(|i| i + 1);
        writeln!(w, "f {a}/{a}/{a} {b}/{b}/{b} {c}/{c}/{c}")?;
    }
    w.flush()?;
    Ok(())
}
