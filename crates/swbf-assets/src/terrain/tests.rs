//! Tests on a small synthetic terrain: a 16x16-cell grid (four patches, one
//! `HGT8` tile) whose height is the plane `units = ix + 2 * iz`.

use super::*;

const GRID: u16 = 16;
const UNIT: f32 = 2.0;
const SCALE: f32 = 0.5;

fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut v = id.to_vec();
    v.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    v.extend_from_slice(payload);
    while !v.len().is_multiple_of(4) {
        v.push(0);
    }
    v
}

fn units(ix: usize, iz: usize) -> i32 {
    (ix + 2 * iz) as i32
}

fn info(grid: u16, textures: u16) -> Vec<u8> {
    let mut v = Vec::new();
    for f in [UNIT, SCALE, 0.0, 30.0] {
        v.extend(f.to_le_bytes());
    }
    for x in [grid, 8, 16, textures, 16, 0] {
        v.extend(x.to_le_bytes());
    }
    v
}

/// Weight of layer slot 1 at a patch vertex.
fn w1(vx: usize, vz: usize) -> u8 {
    ((vx + vz) * 15) as u8
}

/// A `PTCH` at `(col, row)`; `cut` gives it an `IBUF` covering only the
/// cells with local z < 4.
fn ptch(col: usize, row: usize, layers: &[u8], cut: bool) -> Vec<u8> {
    let min = units(col * 8, row * 8);
    let max = min + 24;
    let shift: u16 = 11; // 16 - bits(24)
    let mut inf = vec![layers.len() as u8];
    inf.extend_from_slice(layers);
    inf.extend((min as i16).to_le_bytes());
    inf.extend((max as i16).to_le_bytes());
    inf.extend(shift.to_le_bytes());

    let (mut q, mut fl) = (Vec::new(), Vec::new());
    for v in [81u32, 16, 0x5122] {
        q.extend(v.to_le_bytes());
    }
    for v in [81u32, 28, 0x122] {
        fl.extend(v.to_le_bytes());
    }
    for vz in 0..9 {
        for vx in 0..9 {
            let h = units(col * 8 + vx, row * 8 + vz);
            let lat = |k: usize| ((k * 8192) as i32 - 32768).min(32767) as i16;
            let y = (((h - min) << shift) - 32768) as i16;
            let w1 = if layers.len() > 1 { w1(vx, vz) } else { 0 };
            for c in [lat(vx), y, lat(vz)] {
                q.extend(c.to_le_bytes());
            }
            q.extend([0, 0, 127, 255, 127, w1, 90, 90, 90, 255 - w1]);
            for f in [vx as f32 * UNIT, h as f32 * SCALE, vz as f32 * UNIT, 0.0, 1.0, 0.0] {
                fl.extend(f.to_le_bytes());
            }
            fl.extend([90, 90, 90, w1]);
        }
    }
    let mut body = chunk(b"INFO", &inf);
    body.extend(chunk(b"VBUF", &q));
    body.extend(chunk(b"VBUF", &fl));
    if cut {
        let mut ib = 4u32.to_le_bytes().to_vec();
        for i in [0u16, 36, 8, 44] {
            ib.extend(i.to_le_bytes());
        }
        body.extend(chunk(b"IBUF", &ib));
    }
    chunk(b"PTCH", &body)
}

/// PackBits with literal runs only.
fn pack(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for c in bytes.chunks(128) {
        out.push((c.len() - 1) as u8);
        out.extend_from_slice(c);
    }
    out
}

fn tern_bytes(cut: bool) -> Vec<u8> {
    let mut body = chunk(b"NAME", b"test\0");
    body.extend(chunk(b"INFO", &info(GRID, 2)));
    body.extend(chunk(b"LTEX", b"sand\0rock\0\0\0"));
    body.extend(chunk(b"DTEX", b"\0\0"));
    body.extend(chunk(b"DTLX", b"detail\0"));
    let scal: Vec<u8> = [8.0f32, 16.0].iter().flat_map(|f| f.to_le_bytes()).collect();
    body.extend(chunk(b"SCAL", &scal));
    body.extend(chunk(b"AXIS", &[0, 0]));
    let mut hexp = vec![0u8, 0];
    for v in [0i16, 0, 45] {
        hexp.extend(v.to_le_bytes());
    }
    body.extend(chunk(b"HEXP", &hexp));
    let hgt: Vec<u8> = (0..256).map(|j| units(j % 16, j / 16) as u8).collect();
    body.extend(chunk(b"HGT8", &pack(&hgt)));
    body.extend(chunk(b"CUTS", &chunk(b"INFO", &0u32.to_le_bytes())));
    // LUMI is x-major: byte ix * 16 + iz.
    body.extend(chunk(b"LUMI", &(0..=255).collect::<Vec<u8>>()));
    let mut pchs = Vec::new();
    for (i, layers) in [&[0u8, 1][..], &[1], &[1], &[1]].iter().enumerate() {
        pchs.extend(ptch(i % 2, i / 2, layers, cut && i == 3));
    }
    body.extend(chunk(b"PCHS", &pchs));
    chunk(b"tern", &body)
}

fn parse_bytes(bytes: &[u8]) -> Result<Tern> {
    parse(ucfb::ChunkIter::new(bytes, 0).next().unwrap().unwrap())
}

fn terrain(cut: bool) -> Terrain {
    parse_bytes(&tern_bytes(cut)).unwrap().terrain.unwrap()
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn decodes_lattice_layers_and_placement() {
    let t = terrain(false);
    assert_eq!(t.name, "test");
    assert_eq!(t.side(), 17);
    assert_eq!(t.layers.len(), 2);
    assert_eq!((t.layers[0].texture.as_str(), t.layers[1].scale), ("sand", 16.0));
    assert_eq!(t.detail_texture, "detail");
    for (ix, iz) in [(0, 0), (16, 16), (8, 3), (15, 9)] {
        assert!(close(t.height(ix, iz), units(ix, iz) as f32 * SCALE), "{ix},{iz}");
    }
    // Lattice (0, 0) at x = -16, z = -16 + one cell.
    assert_eq!(t.origin(), [-16.0, -14.0]);
    assert_eq!(t.lattice_point(1, 2), [-14.0, 2.5, -10.0]);
    assert_eq!(t.bounds(), [-16.0, -14.0, 16.0, 18.0]);
    // Weights: slot 0 -> layer 0, slot 1 -> layer 1 in patch 0; patch 1 is all layer 1.
    assert_eq!(t.weights(2, 3), &[255 - w1(2, 3), w1(2, 3)]);
    assert_eq!(t.weights(12, 3), &[0, 255]);
    assert_eq!(t.light(4, 4), [90, 90, 90]);
    assert_eq!(t.lumi(3, 5), Some(3 * 16 + 5));
    assert_eq!(t.lumi(16, 16), Some(255));
    assert!(t.patches.iter().all(|p| p.cut.is_none()));
    assert!(!t.is_hole(0.0, 0.0));
}

#[test]
fn samples_heights_and_normals() {
    let t = terrain(false);
    // Plane: h = 0.5 * (ix + 2 iz), ix = (x + 16) / 2, iz = (z + 14) / 2.
    let h = |x: f32, z: f32| 0.5 * ((x + 16.0) / 2.0 + 2.0 * (z + 14.0) / 2.0);
    for (x, z) in [(0.3, 0.7), (-15.0, 17.5), (5.5, -3.25)] {
        assert!(close(t.height_at(x, z), h(x, z)), "{x},{z}");
        assert!(close(t.surface_height_at(x, z), h(x, z)), "{x},{z}");
    }
    // Clamped outside the lattice.
    assert!(close(t.height_at(-100.0, -100.0), 0.0));
    assert!(t.height_at(f32::NAN, 0.0).is_finite());
    // dh/dx = 0.25, dh/dz = 0.5.
    let n = t.normal_at(0.0, 0.0);
    let e = normalize([-0.25, 1.0, -0.5]);
    assert!((0..3).all(|i| close(n[i], e[i])), "{n:?}");
    assert!(close(t.weight_at(-16.0, -14.0, 0), 1.0));
}

#[test]
fn mesh_and_heightfield_line_up_with_the_lattice() {
    let t = terrain(false);
    let m = t.mesh();
    assert_eq!(m.positions.len(), 17 * 17);
    assert_eq!(m.triangle_count(), 16 * 16 * 2);
    assert_eq!(m.weights.len(), m.positions.len() * 2);
    for tri in m.indices.as_chunks::<3>().0 {
        let [a, b, c] = tri.map(|i| m.positions[i as usize]);
        let (u, v) = ([b[0] - a[0], b[2] - a[2]], [c[0] - a[0], c[2] - a[2]]);
        // Right-handed, +Y up: counter-clockwise seen from above means
        // cross(b - a, c - a).y > 0.
        assert!(u[1] * v[0] - u[0] * v[1] > 0.0, "{a:?} {b:?} {c:?}");
        for p in [a, b, c] {
            assert!(close(p[1], t.height_at(p[0], p[2])));
        }
    }
    assert!(m.uvs.iter().all(|uv| (0.0..=1.0).contains(&uv[0]) && (0.0..=1.0).contains(&uv[1])));
    // Lattice point (ix, iz) is vertex iz * 17 + ix, at uv (ix, iz) / 16.
    assert_eq!(m.positions[17 + 3], t.lattice_point(3, 1));
    assert!(close(m.uvs[17 + 3][0], 3.0 / 16.0) && close(m.uvs[17 + 3][1], 1.0 / 16.0));
    let hf = t.heightfield();
    assert_eq!((hf.columns, hf.rows, hf.cell), (17, 17, UNIT));
    assert_eq!(hf.min, [-16.0, -14.0]);
    for (c, r) in [(0, 0), (16, 3), (5, 11)] {
        let (x, z) = (hf.min[0] + c as f32 * hf.cell, hf.min[1] + r as f32 * hf.cell);
        assert!(close(hf.height(c, r), t.height_at(x, z)), "{c},{r}");
        assert_eq!(hf.height(c, r), t.height(c, r));
    }
    assert!(hf.holes.iter().all(|&h| !h));
}

#[test]
fn surface_height_follows_the_mesh_triangles() {
    let mut t = terrain(false);
    // Bumps make cells non-planar in rows of both parities.
    for (ix, iz) in [(3, 4), (7, 7), (10, 1), (12, 12)] {
        t.heights[iz * 17 + ix] += 3.0;
    }
    let m = t.mesh();
    let tris: Vec<[[f32; 3]; 3]> =
        m.indices.as_chunks::<3>().0.iter().map(|t| t.map(|i| m.positions[i as usize])).collect();
    for k in 0..400 {
        let (x, z) = (-15.9 + (k % 20) as f32 * 1.59, -13.9 + (k / 20) as f32 * 1.59);
        let (gx, gz) = (x, z);
        let hit = tris.iter().find_map(|[a, b, c]| {
            let d = (b[2] - c[2]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[2] - c[2]);
            let l1 = ((b[2] - c[2]) * (gx - c[0]) + (c[0] - b[0]) * (gz - c[2])) / d;
            let l2 = ((c[2] - a[2]) * (gx - c[0]) + (a[0] - c[0]) * (gz - c[2])) / d;
            let l3 = 1.0 - l1 - l2;
            (l1 >= -1e-5 && l2 >= -1e-5 && l3 >= -1e-5).then(|| l1 * a[1] + l2 * b[1] + l3 * c[1])
        });
        let h = hit.expect("point on the mesh");
        assert!(close(t.surface_height_at(x, z), h), "{x},{z}: {} vs {h}", t.surface_height_at(x, z));
    }
}

#[test]
fn cut_patch_leaves_holes_and_uses_hgt8() {
    let t = terrain(true);
    let cut = t.patches[3].cut.as_ref().unwrap();
    assert_eq!(cut.indices.len(), 6);
    // Patch (1, 1) covers cells 8..16; only local z < 4 is kept.
    assert!(!t.is_hole_cell(9, 9) && t.is_hole_cell(9, 13) && t.is_hole_cell(15, 15));
    let holes = (0..16).flat_map(|z| (0..16).map(move |x| (x, z))).filter(|&(x, z)| t.is_hole_cell(x, z)).count();
    assert_eq!(holes, 32);
    assert!(close(t.height(12, 14), units(12, 14) as f32 * SCALE));
    let m = t.mesh();
    assert_eq!(m.triangle_count(), 3 * 64 * 2 + 2);
    let hf = t.heightfield();
    // Heightfield cells are lattice cells: (9, 13) is cut away, (6, 13) in a
    // regular patch is not.
    assert!(hf.is_hole(9, 13) && !hf.is_hole(6, 13));
}

#[test]
fn name_only_tern_has_no_ground() {
    let bytes = chunk(b"tern", &chunk(b"NAME", b"spa1\0"));
    let t = parse_bytes(&bytes).unwrap();
    assert_eq!(t.name, "spa1");
    assert!(t.terrain.is_none() && t.water.is_none());
}

#[test]
fn parses_water() {
    let mut inf = Vec::new();
    inf.extend(4u32.to_le_bytes());
    inf.extend(2u32.to_le_bytes());
    for f in [8.0f32, 16.0, 16.0] {
        inf.extend(f.to_le_bytes());
    }
    inf.extend(1u32.to_le_bytes());
    let mut layr = b"wet\0".to_vec();
    layr.extend(10u32.to_le_bytes());
    for f in [-2.5f32, 0.1, 0.0, 2.0, 2.0] {
        layr.extend(f.to_le_bytes());
    }
    layr.extend([1, 2, 3, 4]);
    let mut body = chunk(b"INFO", &inf);
    body.extend(chunk(b"LAYR", &layr));
    body.extend(chunk(b"WMAP", &[0x10, 0, 0, 0, 0, 0, 0, 0]));
    let bytes = chunk(b"tern", &[chunk(b"NAME", b"w\0"), chunk(b"WATR", &body)].concat());
    let w = parse_bytes(&bytes).unwrap().water.unwrap();
    assert_eq!((w.cells, w.cell_size, w.half_extent), (4, 8.0, [16.0, 16.0]));
    assert_eq!(w.layers[0].texture, "wet");
    assert_eq!(w.layers[0].height, -2.5);
    assert_eq!(w.layers[0].color, [3, 2, 1, 4]);
    // Cell (1, 0) holds the high nibble of byte 0.
    assert!(w.is_water(-4.0, -12.0) && !w.is_water(-12.0, -12.0) && !w.is_water(100.0, 0.0));
}

#[test]
fn cutter_footprint_and_containment() {
    // The box -1 <= x <= 3, -2 <= z <= 2, y <= 5: planes n . p + d <= 0 inside.
    let c = Cutter {
        unknown: [0.0; 4],
        planes: vec![
            [1.0, 0.0, 0.0, -3.0],
            [-1.0, 0.0, 0.0, -1.0],
            [0.0, 0.0, 1.0, -2.0],
            [0.0, 0.0, -1.0, -2.0],
            [0.0, 1.0, 0.0, -5.0],
        ],
    };
    assert!(c.contains([0.0, 0.0, 0.0]) && !c.contains([0.0, 6.0, 0.0]) && !c.contains([4.0, 0.0, 0.0]));
    assert!(c.contains_xz(2.9, -1.9) && !c.contains_xz(-1.1, 0.0));
    let poly = c.footprint();
    assert_eq!(poly.len(), 4);
    for p in &poly {
        assert!(close(p[0], -1.0) || close(p[0], 3.0));
        assert!(close(p[1], -2.0) || close(p[1], 2.0));
    }
    let open = Cutter { unknown: [0.0; 4], planes: vec![[1.0, 0.0, 0.0, 0.0]] };
    assert!(open.footprint().is_empty());
}

#[test]
fn unpack_bits_runs_and_literals() {
    assert_eq!(unpack_bits(&[0x82, 7, 1, 1, 2], 5).unwrap(), vec![7, 7, 7, 1, 2]);
    assert!(unpack_bits(&[0x82, 7], 2).is_err()); // too long
    assert!(unpack_bits(&[0x82], 3).is_err()); // run without its byte
    assert!(unpack_bits(&[3, 1], 4).is_err()); // short literal
    assert!(unpack_bits(&[0x80, 1], 2).is_err()); // too short
}

#[test]
fn bad_data_is_an_error_not_a_panic() {
    let good = tern_bytes(true);
    // Every truncation of the payload (with the size fixed up).
    for cut in (8..good.len()).step_by(7) {
        let mut b = good[..cut].to_vec();
        let n = (b.len() - 8) as u32;
        b[4..8].copy_from_slice(&n.to_le_bytes());
        let _ = parse_bytes(&b);
    }
    // Every byte flipped, a few at a time.
    for i in (8..good.len()).step_by(3) {
        let mut b = good.clone();
        b[i] ^= 0xa5;
        let _ = parse_bytes(&b);
    }
    // Specific bad values.
    let with_info = |info: Vec<u8>| {
        let mut body = chunk(b"NAME", b"x\0");
        body.extend(chunk(b"INFO", &info));
        chunk(b"tern", &body)
    };
    assert!(parse_bytes(&with_info(info(0, 1))).is_err());
    assert!(parse_bytes(&with_info(info(65535, 1))).is_err());
    assert!(parse_bytes(&with_info(info(16, 1))).is_err()); // no PCHS
    let missing_patch = {
        let mut b = tern_bytes(false);
        // Rename one PTCH so the grid comes up a patch short.
        let at = b.windows(4).position(|w| w == b"PTCH").unwrap();
        b[at..at + 4].copy_from_slice(b"XXXX");
        b
    };
    assert!(matches!(parse_bytes(&missing_patch), Err(Error::Invalid(_))));
    assert!(matches!(parse_bytes(&chunk(b"modl", &[])), Err(Error::NotTerrain(_))));
}
