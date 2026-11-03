//! `PTCH`: one `patch x patch`-cell square of terrain.
//!
//! # Layout
//!
//! ```text
//! PTCH
//!   INFO  u8 n (1..3), u8 layer[n], i16 min height, i16 max height, u16 shift
//!   VBUF  u32 count, u32 stride 16, u32 flags 0x5122, then per vertex:
//!           i16 x, i16 y, i16 z   x, z: -32768..32767 across the patch
//!                                 y: (height units - min) << shift, - 32768
//!           u8 weight 2, u8 0
//!           u8 normal z, y, x (0..255 = -1..1), u8 weight 1
//!           u8 light B, G, R, u8 weight 0
//!   VBUF  u32 count, u32 stride 28, u32 flags 0x122, then per vertex:
//!           f32 x, y, z           patch-local, world units (x, z: 0..patch*unit)
//!           f32 normal x, y, z
//!           u8 light B, G, R, u8 weight 1
//!   IBUF  u32 count, u16 strip    cut patches only (see below)
//!   VBUF  u32 count, 16, 0x82     three-layer patches only: f32 x3 position,
//!   IBUF                          u8 B, G, R, weight 2; a strip covering
//!                                 where layer 2 shows (a fallback pass)
//! ```
//!
//! Weight `k` belongs to layer `layer[k]`; the weights of a vertex sum to
//! 255 and slots past `n` are 0. The 28-byte buffer and the `0x82` pass look
//! like the fixed-function fallback: layer 0 drawn opaque, layer 1 blended
//! by the 28-byte buffer's alpha (equal to weight 1), layer 2 by the extra
//! pass's alpha (equal to weight 2).
//!
//! `shift` is `16 - bits(max - min)`, so `y` uses the whole i16 range.
//!
//! A regular patch has `(patch + 1)^2` vertices in lattice order (row-major,
//! z rows) and is drawn with the shared strip in `PCHS/COMN`. A patch a
//! cut-out crosses is re-triangulated by the munger: it has its own vertex
//! count (81 to 108 in retail data), vertices sit anywhere (those on the cut
//! edges have fractional heights and weights that may sum to 255 +- 2), and
//! its own `IBUF` strip leaves out the cut area. Unreferenced vertices can
//! hold garbage (NaN in nab2).

use ucfb::Chunk;

use super::{Error, Info, Result};

/// VBUF flags of the two per-vertex buffers and the fallback pass.
pub const COMPRESSED_FLAGS: u32 = 0x5122;
pub const FLOAT_FLAGS: u32 = 0x122;
pub const FALLBACK_FLAGS: u32 = 0x82;

/// A vertex of a regular patch, at its lattice point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LatticeVertex {
    /// Height in height units, from the compressed buffer.
    pub units: i32,
    /// Height in world units, from the float buffer.
    pub float_height: f32,
    /// Blend weights for the patch's `layers`, slot by slot.
    pub weights: [u8; 3],
    /// Baked light RGB.
    pub light: [u8; 3],
}

/// The re-triangulated mesh of a patch a cut-out crosses. Engine space,
/// world coordinates.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CutPatch {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// Blend weights for the patch's `layers`, slot by slot.
    pub weights: Vec<[u8; 3]>,
    pub light: Vec<[u8; 3]>,
    /// Triangle list; front faces wind like the engine's models (see
    /// [`crate::model::gltf`]).
    pub indices: Vec<u32>,
}

impl CutPatch {
    /// True when the x/z point lies on one of the triangles (seen from above).
    pub fn covers(&self, p: [f32; 2]) -> bool {
        self.indices.as_chunks::<3>().0.iter().any(|t| {
            let [a, b, c] = t.map(|i| {
                let v = self.positions[i as usize];
                [v[0], v[2]]
            });
            point_in_triangle(p, a, b, c)
        })
    }

    /// The vertex nearest to an x/z point, among those the triangles use.
    pub fn nearest_vertex(&self, x: f32, z: f32) -> Option<usize> {
        let mut best: Option<(f32, usize)> = None;
        for &i in &self.indices {
            let v = self.positions[i as usize];
            let d = (v[0] - x).powi(2) + (v[2] - z).powi(2);
            if best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, i as usize));
            }
        }
        best.map(|(_, i)| i)
    }
}

fn point_in_triangle(p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> bool {
    let cross = |o: [f32; 2], u: [f32; 2], v: [f32; 2]| (u[0] - o[0]) * (v[1] - o[1]) - (u[1] - o[1]) * (v[0] - o[0]);
    let (d1, d2, d3) = (cross(a, b, p), cross(b, c, p), cross(c, a, p));
    let eps = 1e-4;
    let neg = d1 < -eps || d2 < -eps || d3 < -eps;
    let pos = d1 > eps || d2 > eps || d3 > eps;
    !(neg && pos)
}

/// One decoded `PTCH`.
#[derive(Debug, Clone, PartialEq)]
pub struct Patch {
    /// Position in the patch grid (x, z).
    pub col: usize,
    pub row: usize,
    /// Layer indices the patch blends, 1..3 of them.
    pub layers: Vec<u8>,
    /// Height range in height units, and the compression shift.
    pub min_height: i16,
    pub max_height: i16,
    pub shift: u16,
    /// Regular patches: `(patch + 1)^2` vertices in lattice order. Empty
    /// for cut patches.
    pub lattice: Vec<LatticeVertex>,
    /// Cut patches: their own mesh.
    pub cut: Option<CutPatch>,
    /// True when the patch carries the `0x82` fallback pass (three-layer
    /// patches).
    pub fallback_pass: bool,
}

struct Vbuf<'a> {
    count: usize,
    stride: usize,
    body: &'a [u8],
}

fn vbuf(c: Chunk<'_>) -> Result<(u32, Vbuf<'_>)> {
    let mut r = c.reader();
    let (count, stride, flags) = (r.u32()? as usize, r.u32()? as usize, r.u32()?);
    let body = r.remaining();
    if count.checked_mul(stride).is_none_or(|n| n > body.len()) {
        return Err(Error::Invalid(format!("VBUF of {count} x {stride} bytes overruns its {} bytes", body.len())));
    }
    Ok((flags, Vbuf { count, stride, body }))
}

fn ibuf(c: Chunk<'_>) -> Result<Vec<u32>> {
    let mut r = c.reader();
    let count = r.u32()? as usize;
    if count.checked_mul(2).is_none_or(|n| n > r.remaining().len()) {
        return Err(Error::Invalid(format!("IBUF of {count} indices overruns its payload")));
    }
    (0..count).map(|_| Ok(u32::from(r.u16()?))).collect()
}

/// The shared strip of `PCHS/COMN` as a triangle list over lattice-order
/// vertices, or `None` when the chunk is missing.
pub fn common_triangles(pchs: Chunk<'_>) -> Result<Option<Vec<u32>>> {
    let Some(ib) = pchs.child(b"COMN").and_then(|c| c.child(b"IBUF")) else {
        return Ok(None);
    };
    let strip = ibuf(ib)?;
    crate::model::triangle_list(5, &strip).map(Some).map_err(|e| Error::Invalid(e.to_string()))
}

/// Decode one `PTCH` at patch-grid position `(col, row)`.
pub fn parse(ptch: Chunk<'_>, info: &Info, col: usize, row: usize) -> Result<Patch> {
    let ps = info.patch_size as usize;
    let n_verts = (ps + 1) * (ps + 1);
    let at = |what: String| Error::Invalid(format!("patch ({col}, {row}): {what}"));

    let info_c = ptch.child(b"INFO").ok_or(Error::Missing("PTCH/INFO"))?;
    let mut r = info_c.reader();
    let n = usize::from(r.u8()?);
    if !(1..=3).contains(&n) {
        return Err(at(format!("{n} layers")));
    }
    let layers = r.bytes(n)?.to_vec();
    let (min_height, max_height) = (r.u16()? as i16, r.u16()? as i16);
    let shift = r.u16()?;
    if shift > 16 {
        return Err(at(format!("height shift {shift}")));
    }

    let (mut compressed, mut float, mut own, mut fallback_pass) = (None, None, None, false);
    for c in ptch.children() {
        let c = c?;
        if c.id == b"VBUF" {
            let (flags, vb) = vbuf(c)?;
            match flags {
                COMPRESSED_FLAGS if vb.stride == 16 => compressed = Some(vb),
                FLOAT_FLAGS if vb.stride == 28 => float = Some(vb),
                FALLBACK_FLAGS => fallback_pass = true,
                _ => return Err(at(format!("unexpected VBUF flags {flags:#x}, stride {}", vb.stride))),
            }
        } else if c.id == b"IBUF" && !fallback_pass {
            own = Some(ibuf(c)?);
        }
    }
    let compressed = compressed.ok_or(Error::Missing("PTCH/VBUF 0x5122"))?;
    let float = float.ok_or(Error::Missing("PTCH/VBUF 0x122"))?;
    if compressed.count != float.count || (own.is_none() && compressed.count != n_verts) {
        return Err(at(format!("{} and {} vertices, expected {n_verts}", compressed.count, float.count)));
    }
    let n_verts = compressed.count;

    let unit = info.grid_unit;
    let patch_world = ps as f32 * unit;
    let mut lattice = Vec::with_capacity(if own.is_none() { n_verts } else { 0 });
    let mut cut = CutPatch::default();
    let half = info.grid_size as f32 * unit / 2.0;
    let base = [-half + col as f32 * patch_world, -half + unit + row as f32 * patch_world];

    for v in 0..n_verts {
        let q = &compressed.body[v * 16..v * 16 + 16];
        let fv = &float.body[v * 28..v * 28 + 28];
        let i16_at = |i: usize| i16::from_le_bytes([q[i], q[i + 1]]);
        let f32_at = |i: usize| f32::from_le_bytes(fv[i..i + 4].try_into().unwrap());
        let (qx, qy, qz) = (i16_at(0), i16_at(2), i16_at(4));
        let units = i32::from(min_height) + ((i32::from(qy) + 32768) >> shift);
        let weights = [q[15], q[11], q[6]];
        let light = [q[14], q[13], q[12]];
        if own.is_none() {
            let (vx, vz) = (v % (ps + 1), v / (ps + 1));
            let expect = |k: usize| ((k * 65536 / ps) as i32 - 32768).min(32767);
            if (i32::from(qx) - expect(vx)).abs() > 1 || (i32::from(qz) - expect(vz)).abs() > 1 {
                return Err(at(format!("vertex {v} at ({qx}, {qz}) is off the lattice but the patch has no IBUF")));
            }
            lattice.push(LatticeVertex { units, float_height: f32_at(4), weights, light });
        } else {
            let p = [f32_at(0), f32_at(4), f32_at(8)];
            let local = if p.iter().all(|c| c.is_finite() && c.abs() < 1e6) {
                p
            } else {
                let lx = (f32::from(qx) + 32768.0) / 65536.0 * patch_world;
                let lz = (f32::from(qz) + 32768.0) / 65536.0 * patch_world;
                [lx, units as f32 * info.height_scale, lz]
            };
            let nrm = [f32_at(12), f32_at(16), f32_at(20)];
            cut.positions.push([base[0] + local[0], local[1], base[1] + local[2]]);
            cut.normals.push(if nrm.iter().all(|c| c.is_finite()) { super::normalize(nrm) } else { [0.0, 1.0, 0.0] });
            cut.weights.push(weights);
            cut.light.push(light);
        }
    }
    let cut = match own {
        None => None,
        Some(strip) => {
            if let Some(&bad) = strip.iter().find(|&&i| i as usize >= n_verts) {
                return Err(at(format!("IBUF index {bad} out of range for {n_verts} vertices")));
            }
            cut.indices = crate::model::triangle_list(5, &strip).map_err(|e| at(e.to_string()))?;
            Some(cut)
        }
    };
    Ok(Patch { col, row, layers, min_height, max_height, shift, lattice, cut, fallback_pass })
}
