//! `tern` (terrain) decoding: the heightfield, texture layers and their
//! blend weights, baked light, cut-outs (holes where buildings sit), water
//! and the foliage map.
//!
//! # Layout (verified on every `tern` in the Steam "Classic" install)
//!
//! ```text
//! tern
//!   NAME  cstr
//!   INFO  f32 grid unit (world units per cell), f32 height scale (world
//!         units per height unit), f32 height floor, f32 height ceiling,
//!         u16 grid size (cells per side), u16 patch size (8),
//!         u16 tile size (16), u16 texture count, u16 max textures (16),
//!         u16 flags
//!   LTEX  max-textures cstrs: layer texture names
//!   DTEX  max-textures cstrs: per-layer detail texture names
//!   DTLX  cstr: the terrain-wide detail texture
//!   SCAL  max-textures f32: world units per texture repeat
//!   AXIS  max-textures u8: projection axis (0 = top-down XZ)
//!   ROTN  max-textures f32: layer rotation (unit unknown)
//!   HEXP  per height tile: u8 shift, u8 flags, i16 min, i16 min, i16 max
//!   HGT8  PackBits RLE of one u8 per lattice point, tile after tile
//!   CUTS
//!     INFO  u32 cutter count
//!     CUTR  x count
//!       INFO  u32 plane count, f32 x4 (unknown)
//!       PLNS  plane count x (f32 x3 normal, f32 d)
//!   LUMI  u8 per lattice point, x-major: (R + G + B) / 3 of the vertex light
//!   PCHS
//!     COMN
//!       IBUF  u32 count, u16 strip: the triangulation of a regular patch
//!     PTCH  x (grid / patch)^2, row-major
//!       INFO  u8 n, u8 layer[n], i16 min height, i16 max height, u16 shift
//!       VBUF  (patch+1)^2 x 16 bytes, flags 0x5122 (see [`patch`])
//!       VBUF  (patch+1)^2 x 28 bytes, flags 0x122 (see [`patch`])
//!       IBUF  cut patches only: a strip over the patch's own vertices
//!       VBUF  flags 0x82, + IBUF: three-layer patches only, see [`patch`]
//!     LOWR  low-detail far patches (not decoded)
//!   DCAL  raw bytes; empty in every map but yav1 (not decoded)
//!   FOLG  u32 byte count, then 4 bits per 2x2-cell block (foliage map)
//!   WATR  water, see [`water`]
//! ```
//!
//! A few `tern`s (space maps, Kamino, Death Star...) hold only `NAME` and
//! maybe `WATR`: [`Tern::terrain`] is then `None`.
//!
//! ## The lattice and world placement
//!
//! Heights live on a `(grid + 1) x (grid + 1)` lattice of points `unit`
//! apart. Patch `i` covers cells `(i % P) * patch ..` in x and `(i / P) *
//! patch ..` in z, where `P = grid / patch`. In engine space (left-handed,
//! +Y up, see [`crate::model::gltf`]) lattice point `(ix, iz)` sits at
//!
//! ```text
//! x = -grid * unit / 2 + ix * unit
//! z = -grid * unit / 2 + unit + iz * unit      (one cell shifted in z)
//! ```
//!
//! The one-cell z shift is not a guess: in every map with cut-outs, all the
//! vertices the munger put on cut edges land on a cutter plane (to 0.05
//! units) with this placement; in hot1, dag1 and pol1, changing the shift by
//! -3..+1 cells or flipping x or z leaves at most 35 % of them on a plane.
//!
//! A height in world units is `height units * height scale`. Regular
//! patches store whole height units; vertices on cut edges are interpolated
//! and fractional.
//!
//! `HGT8` + `HEXP` hold a second, compact copy of the heights of the
//! `grid x grid` lattice points (not the last row and column): tiles of
//! `tile x tile` points, row-major, each tile's points row-major, with
//! `height = min + (byte << shift)`. It covers cut patches too, so it is
//! where the lattice heights under cut-outs come from.
//!
//! ## Texture blending
//!
//! A patch lists up to three layers (indices into the layer table); each of
//! its vertices stores one weight per listed layer, 0..255, summing to 255.
//! [`Terrain::weights`] spreads them onto the lattice, one byte per layer.

pub mod cuts;
pub mod mesh;
pub mod patch;
pub mod water;

use ucfb::Chunk;

pub use cuts::Cutter;
pub use mesh::{Heightfield, TerrainMesh};
pub use patch::{CutPatch, Patch};
pub use water::Water;

/// Errors from terrain decoding. Bad data never panics.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Chunk(#[from] ucfb::Error),
    #[error("expected a tern chunk, got {0}")]
    NotTerrain(ucfb::ChunkId),
    #[error("missing {0} chunk")]
    Missing(&'static str),
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Largest grid accepted. Retail maps go up to 512; the limit keeps a
/// corrupt `INFO` from asking for gigabytes.
pub const MAX_GRID: u32 = 2048;

/// The `INFO` chunk.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Info {
    /// World units between lattice points (4 or 8 in retail maps).
    pub grid_unit: f32,
    /// World units per height unit.
    pub height_scale: f32,
    /// Lowest and highest terrain height in world units, as the munger
    /// recorded them.
    pub height_floor: f32,
    pub height_ceiling: f32,
    /// Cells per side (64 to 512).
    pub grid_size: u32,
    /// Cells per patch side (8 in every retail map).
    pub patch_size: u32,
    /// Lattice points per `HGT8` tile side (16 in every retail map).
    pub tile_size: u32,
    /// Layers in use.
    pub texture_count: u32,
    /// Entries in the layer tables (`LTEX`, `SCAL`...), 16.
    pub max_textures: u32,
    /// Unknown; 1 in yav1, 0 elsewhere.
    pub flags: u16,
}

impl Info {
    fn parse(c: Chunk<'_>) -> Result<Self> {
        let mut r = c.reader();
        let info = Info {
            grid_unit: r.f32()?,
            height_scale: r.f32()?,
            height_floor: r.f32()?,
            height_ceiling: r.f32()?,
            grid_size: r.u16()?.into(),
            patch_size: r.u16()?.into(),
            tile_size: r.u16()?.into(),
            texture_count: r.u16()?.into(),
            max_textures: r.u16()?.into(),
            flags: r.u16()?,
        };
        let bad = |what: &str| Err(Error::Invalid(format!("INFO: {what} ({info:?})")));
        if !(info.grid_unit.is_finite() && info.grid_unit > 0.0) || !info.height_scale.is_finite() {
            return bad("grid unit or height scale is not a positive number");
        }
        if info.grid_size == 0 || info.grid_size > MAX_GRID {
            return bad("grid size out of range");
        }
        if info.patch_size == 0 || info.patch_size > 64 || !info.grid_size.is_multiple_of(info.patch_size) {
            return bad("patch size does not divide the grid");
        }
        if info.tile_size == 0 || !info.grid_size.is_multiple_of(info.tile_size) {
            return bad("tile size does not divide the grid");
        }
        if info.texture_count > info.max_textures || info.max_textures > 256 {
            return bad("more textures than table entries");
        }
        Ok(info)
    }
}

/// One texture layer.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    /// `LTEX`: the diffuse texture's name (a `tex_` in the same file).
    pub texture: String,
    /// `DTEX`: a detail texture for this layer; usually empty.
    pub detail: String,
    /// `SCAL`: world units per texture repeat.
    pub scale: f32,
    /// `AXIS`: projection axis. 0 (top-down) is the only value checked by
    /// eye; geo1 and yav1 also use 1, 3 and 5, meaning unknown.
    pub axis: u8,
    /// `ROTN`: unknown unit; 0 everywhere but one layer of dag1.
    pub rotation: f32,
}

impl Layer {
    /// Texture coordinates of an engine-space point: a planar top-down
    /// projection repeating every [`Layer::scale`] world units. Layers with
    /// another [`Layer::axis`] get the same projection.
    pub fn uv(&self, p: [f32; 3]) -> [f32; 2] {
        let s = if self.scale.is_finite() && self.scale != 0.0 { self.scale } else { 1.0 };
        [p[0] / s, p[2] / s]
    }
}

/// One `HEXP` entry: how a tile of `HGT8` bytes maps to height units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeightTile {
    pub shift: u8,
    /// Unknown, 0..15.
    pub flags: u8,
    pub min: i16,
    /// Always equal to `min` in retail data.
    pub min2: i16,
    pub max: i16,
}

/// A decoded `tern` chunk.
#[derive(Debug, Clone)]
pub struct Tern {
    pub name: String,
    /// The ground; `None` for the water- or name-only `tern`s.
    pub terrain: Option<Terrain>,
    pub water: Option<Water>,
}

/// The ground of a map. All positions are in engine space unless a name
/// says `gltf`; see the module docs for the lattice placement.
#[derive(Debug, Clone)]
pub struct Terrain {
    pub name: String,
    pub info: Info,
    /// `info.texture_count` layers.
    pub layers: Vec<Layer>,
    /// `DTLX`.
    pub detail_texture: String,
    /// `(grid / patch)^2` patches, row-major.
    pub patches: Vec<Patch>,
    pub cutters: Vec<Cutter>,
    /// `HEXP`, row-major tiles; empty when the map has no `HGT8`.
    pub tiles: Vec<HeightTile>,
    /// `FOLG`: one nibble per 2x2-cell block, `(grid / 2)^2` entries,
    /// read row-major, low nibble first (both orders unverified). Empty when
    /// absent. Nonzero values mark foliage; their meaning is unknown.
    pub foliage: Vec<u8>,
    /// `DCAL`, raw.
    pub decals: Vec<u8>,
    /// Lattice heights in world units, `side()^2`, row-major (z rows).
    heights: Vec<f32>,
    /// Blend weights, `side()^2 * layers.len()`.
    weights: Vec<u8>,
    /// Vertex light (RGB) of the patches, `side()^2`.
    light: Vec<[u8; 3]>,
    /// `LUMI`, `grid^2`; empty when absent.
    lumi: Vec<u8>,
    /// Per cell (`grid^2`): true where a cut-out removes the ground.
    holes: Vec<bool>,
}

/// Parse a `tern` chunk.
pub fn parse(tern: Chunk<'_>) -> Result<Tern> {
    if tern.id != b"tern" {
        return Err(Error::NotTerrain(tern.id));
    }
    let name = crate::asset_name(tern).unwrap_or_default().into_owned();
    let water = tern.child(b"WATR").map(water::parse).transpose()?;
    let terrain = match tern.child(b"INFO") {
        Some(info) => Some(parse_terrain(tern, &name, Info::parse(info)?)?),
        None => None,
    };
    Ok(Tern { name, terrain, water })
}

/// The first `tern` in a file (maps have one), parsed.
pub fn find(root: Chunk<'_>) -> Result<Option<Tern>> {
    let (found, _) = crate::assets_of(root, b"tern");
    found.first().map(|&(c, _)| parse(c)).transpose()
}

/// `count` NUL-terminated strings from the start of a payload; missing
/// entries come back empty.
fn cstrs(data: &[u8], count: usize) -> Vec<String> {
    let mut out: Vec<String> =
        data.split(|&b| b == 0).take(count).map(|s| s.iter().map(|&b| char::from(b)).collect::<String>()).collect();
    out.resize(count, String::new());
    out
}

fn f32s(c: Option<Chunk<'_>>, count: usize, default: f32) -> Vec<f32> {
    let data = c.map(|c| c.data).unwrap_or(&[]);
    (0..count)
        .map(|i| data.get(i * 4..i * 4 + 4).map_or(default, |b| f32::from_le_bytes(b.try_into().unwrap())))
        .collect()
}

fn parse_terrain(tern: Chunk<'_>, name: &str, info: Info) -> Result<Terrain> {
    let n = info.texture_count as usize;
    let texture = cstrs(tern.child(b"LTEX").map(|c| c.data).unwrap_or(&[]), n);
    let detail = cstrs(tern.child(b"DTEX").map(|c| c.data).unwrap_or(&[]), n);
    let scale = f32s(tern.child(b"SCAL"), n, 1.0);
    let rotation = f32s(tern.child(b"ROTN"), n, 0.0);
    let axis = tern.child(b"AXIS").map(|c| c.data).unwrap_or(&[]);
    let layers = (0..n)
        .map(|i| Layer {
            texture: texture[i].clone(),
            detail: detail[i].clone(),
            scale: scale[i],
            axis: axis.get(i).copied().unwrap_or(0),
            rotation: rotation[i],
        })
        .collect();
    let detail_texture = tern.child(b"DTLX").map(|c| c.as_cstr_lossy().into_owned()).unwrap_or_default();

    let grid = info.grid_size as usize;
    let per_side = (info.grid_size / info.patch_size) as usize;
    let pchs = tern.child(b"PCHS").ok_or(Error::Missing("PCHS"))?;
    let mut patches = Vec::with_capacity(per_side * per_side);
    for c in pchs.children() {
        let c = c?;
        if c.id == b"PTCH" {
            if patches.len() == per_side * per_side {
                return Err(Error::Invalid(format!("PCHS holds more than {} patches", per_side * per_side)));
            }
            let i = patches.len();
            patches.push(patch::parse(c, &info, i % per_side, i / per_side)?);
        }
    }
    if patches.len() != per_side * per_side {
        return Err(Error::Invalid(format!(
            "PCHS holds {} patches, grid needs {}",
            patches.len(),
            per_side * per_side
        )));
    }

    let (tiles, hgt8) = match (tern.child(b"HEXP"), tern.child(b"HGT8")) {
        (Some(hexp), Some(hgt8)) => {
            let (tiles, units) = decode_hgt8(hexp, hgt8, &info)?;
            (tiles, Some(units))
        }
        _ => (Vec::new(), None),
    };
    let lumi = match tern.child(b"LUMI") {
        Some(c) if c.data.len() == grid * grid => c.data.to_vec(),
        Some(c) => return Err(Error::Invalid(format!("LUMI has {} bytes, grid needs {}", c.data.len(), grid * grid))),
        None => Vec::new(),
    };
    let cutters = match tern.child(b"CUTS") {
        Some(c) => cuts::parse(c)?,
        None => Vec::new(),
    };
    let foliage = match tern.child(b"FOLG") {
        Some(c) => decode_foliage(c, grid)?,
        None => Vec::new(),
    };
    let decals = tern.child(b"DCAL").map(|c| c.data.to_vec()).unwrap_or_default();

    let mut t = Terrain {
        name: name.to_owned(),
        info,
        layers,
        detail_texture,
        patches,
        cutters,
        tiles,
        foliage,
        decals,
        heights: Vec::new(),
        weights: Vec::new(),
        light: Vec::new(),
        lumi,
        holes: Vec::new(),
    };
    t.build_lattice(hgt8.as_deref())?;
    Ok(t)
}

/// Decode `HEXP` + `HGT8` into height units for the `grid x grid` lattice
/// points, row-major.
fn decode_hgt8(hexp: Chunk<'_>, hgt8: Chunk<'_>, info: &Info) -> Result<(Vec<HeightTile>, Vec<i32>)> {
    let grid = info.grid_size as usize;
    let tile = info.tile_size as usize;
    let per_side = grid / tile;
    let count = per_side * per_side;
    if hexp.data.len() != count * 8 {
        return Err(Error::Invalid(format!("HEXP has {} bytes, {count} tiles need {}", hexp.data.len(), count * 8)));
    }
    let tiles: Vec<HeightTile> = hexp
        .data
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| {
            let i16_at = |i: usize| i16::from_le_bytes([b[i], b[i + 1]]);
            HeightTile { shift: b[0], flags: b[1], min: i16_at(2), min2: i16_at(4), max: i16_at(6) }
        })
        .collect();
    let bytes = unpack_bits(hgt8.data, grid * grid)?;
    let mut units = vec![0i32; grid * grid];
    for (t, (ht, block)) in tiles.iter().zip(bytes.chunks_exact(tile * tile)).enumerate() {
        let (tx, tz) = (t % per_side * tile, t / per_side * tile);
        let shift = u32::from(ht.shift.min(16));
        for (j, &b) in block.iter().enumerate() {
            units[(tz + j / tile) * grid + tx + j % tile] = i32::from(ht.min) + (i32::from(b) << shift);
        }
    }
    Ok((tiles, units))
}

/// PackBits: a control byte `c < 0x80` copies the next `c + 1` bytes, `c >=
/// 0x80` repeats the next byte `(c & 0x7f) + 1` times. The output must come
/// to exactly `len` bytes.
pub fn unpack_bits(data: &[u8], len: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(len);
    let mut i = 0;
    while i < data.len() {
        let c = data[i];
        i += 1;
        let n = usize::from(c & 0x7f) + 1;
        if out.len() + n > len {
            return Err(Error::Invalid(format!("HGT8 decodes past {len} bytes")));
        }
        if c & 0x80 != 0 {
            let &b = data.get(i).ok_or_else(|| Error::Invalid("HGT8 ends inside a run".into()))?;
            out.resize(out.len() + n, b);
            i += 1;
        } else {
            let lit = data.get(i..i + n).ok_or_else(|| Error::Invalid("HGT8 ends inside a literal".into()))?;
            out.extend_from_slice(lit);
            i += n;
        }
    }
    if out.len() != len {
        return Err(Error::Invalid(format!("HGT8 decodes to {} bytes, grid needs {len}", out.len())));
    }
    Ok(out)
}

fn decode_foliage(c: Chunk<'_>, grid: usize) -> Result<Vec<u8>> {
    let cells = (grid / 2) * (grid / 2);
    let body = c.data.get(4..).unwrap_or(&[]);
    if body.len() * 2 != cells {
        return Err(Error::Invalid(format!("FOLG has {} map bytes, grid needs {}", body.len(), cells / 2)));
    }
    Ok(body.iter().flat_map(|&b| [b & 0xf, b >> 4]).collect())
}

impl Terrain {
    /// Cells per side.
    pub fn grid(&self) -> usize {
        self.info.grid_size as usize
    }

    /// Lattice points per side (`grid + 1`).
    pub fn side(&self) -> usize {
        self.grid() + 1
    }

    /// Engine-space x and z of lattice point (0, 0).
    pub fn origin(&self) -> [f32; 2] {
        let half = self.grid() as f32 * self.info.grid_unit / 2.0;
        [-half, -half + self.info.grid_unit]
    }

    /// Engine-space position of lattice point `(ix, iz)` (clamped to the lattice).
    pub fn lattice_point(&self, ix: usize, iz: usize) -> [f32; 3] {
        let (ix, iz) = (ix.min(self.grid()), iz.min(self.grid()));
        let [x0, z0] = self.origin();
        let u = self.info.grid_unit;
        [x0 + ix as f32 * u, self.height(ix, iz), z0 + iz as f32 * u]
    }

    /// Height of lattice point `(ix, iz)` in world units (clamped to the lattice).
    pub fn height(&self, ix: usize, iz: usize) -> f32 {
        let s = self.side();
        self.heights[iz.min(s - 1) * s + ix.min(s - 1)]
    }

    /// Every lattice height, `side()^2`, row-major with z rows.
    pub fn heights(&self) -> &[f32] {
        &self.heights
    }

    /// The blend weights of lattice point `(ix, iz)`, one byte per layer
    /// (0..255, summing to 255).
    pub fn weights(&self, ix: usize, iz: usize) -> &[u8] {
        let (s, n) = (self.side(), self.layers.len());
        let i = iz.min(s - 1) * s + ix.min(s - 1);
        &self.weights[i * n..(i + 1) * n]
    }

    /// Baked light (RGB) of lattice point `(ix, iz)`, as the patches' vertex
    /// colours store it: what the game draws the ground with.
    pub fn light(&self, ix: usize, iz: usize) -> [u8; 3] {
        let s = self.side();
        self.light[iz.min(s - 1) * s + ix.min(s - 1)]
    }

    /// `LUMI` value of lattice point `(ix, iz)`, or `None` when the map has
    /// no `LUMI` (the last row and column repeat their neighbours). `LUMI`
    /// is stored x-major (`ix * grid + iz`) and equals `(R + G + B) / 3`
    /// (rounded down) of [`Terrain::light`] at every regular lattice point in
    /// the install; the engine may use it to light units standing on the
    /// ground (unverified).
    pub fn lumi(&self, ix: usize, iz: usize) -> Option<u8> {
        let g = self.grid();
        self.lumi.get(ix.min(g - 1) * g + iz.min(g - 1)).copied()
    }

    /// True when cell `(cx, cz)` (between lattice points `cx..cx+1`,
    /// `cz..cz+1`) is removed by a cut-out.
    pub fn is_hole_cell(&self, cx: usize, cz: usize) -> bool {
        let g = self.grid();
        cx < g && cz < g && self.holes[cz * g + cx]
    }

    /// Lattice coordinates (fractional) of an engine-space x, z.
    fn to_lattice(&self, x: f32, z: f32) -> (f32, f32) {
        let [x0, z0] = self.origin();
        let u = self.info.grid_unit;
        ((x - x0) / u, (z - z0) / u)
    }

    /// Bilinear interpolation of a per-lattice-point value, clamped at the
    /// edges.
    fn bilinear(&self, x: f32, z: f32, f: impl Fn(usize, usize) -> f32) -> f32 {
        let g = self.grid() as f32;
        let (gx, gz) = self.to_lattice(x, z);
        let (gx, gz) =
            (if gx.is_nan() { 0.0 } else { gx.clamp(0.0, g) }, if gz.is_nan() { 0.0 } else { gz.clamp(0.0, g) });
        let (ix, iz) = ((gx.floor() as usize).min(self.grid() - 1), (gz.floor() as usize).min(self.grid() - 1));
        let (fx, fz) = (gx - ix as f32, gz - iz as f32);
        let a = f(ix, iz) * (1.0 - fx) + f(ix + 1, iz) * fx;
        let b = f(ix, iz + 1) * (1.0 - fx) + f(ix + 1, iz + 1) * fx;
        a * (1.0 - fz) + b * fz
    }

    /// Ground height at an engine-space x, z: bilinear between the four
    /// surrounding lattice points, clamped to the terrain's edge. Under a
    /// cut-out it is the (hidden) ground the cut removed; see
    /// [`Terrain::is_hole`].
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        self.bilinear(x, z, |ix, iz| self.height(ix, iz))
    }

    /// Ground height on the triangles of [`Terrain::mesh`] (regular patches;
    /// see [`mesh`] for how cells are split). It differs from
    /// [`Terrain::height_at`] inside cells that are not planar.
    pub fn surface_height_at(&self, x: f32, z: f32) -> f32 {
        let g = self.grid() as f32;
        let (gx, gz) = self.to_lattice(x, z);
        let (gx, gz) =
            (if gx.is_nan() { 0.0 } else { gx.clamp(0.0, g) }, if gz.is_nan() { 0.0 } else { gz.clamp(0.0, g) });
        let (ix, iz) = ((gx.floor() as usize).min(self.grid() - 1), (gz.floor() as usize).min(self.grid() - 1));
        let (fx, fz) = (gx - ix as f32, gz - iz as f32);
        let h = |dx: usize, dz: usize| self.height(ix + dx, iz + dz);
        if iz % 2 == 0 {
            // Split from (0, 0) to (1, 1).
            if fx >= fz {
                h(0, 0) + (h(1, 0) - h(0, 0)) * fx + (h(1, 1) - h(1, 0)) * fz
            } else {
                h(0, 0) + (h(0, 1) - h(0, 0)) * fz + (h(1, 1) - h(0, 1)) * fx
            }
        } else if fx + fz <= 1.0 {
            h(0, 0) + (h(1, 0) - h(0, 0)) * fx + (h(0, 1) - h(0, 0)) * fz
        } else {
            h(1, 1) + (h(0, 1) - h(1, 1)) * (1.0 - fx) + (h(1, 0) - h(1, 1)) * (1.0 - fz)
        }
    }

    /// Unit ground normal (engine space) at x, z, from the slope of
    /// [`Terrain::height_at`] over one cell either side.
    pub fn normal_at(&self, x: f32, z: f32) -> [f32; 3] {
        let u = self.info.grid_unit;
        let dx = (self.height_at(x + u, z) - self.height_at(x - u, z)) / (2.0 * u);
        let dz = (self.height_at(x, z + u) - self.height_at(x, z - u)) / (2.0 * u);
        normalize([-dx, 1.0, -dz])
    }

    /// True when x, z (engine space) falls in a cell removed by a cut-out.
    pub fn is_hole(&self, x: f32, z: f32) -> bool {
        let (gx, gz) = self.to_lattice(x, z);
        gx >= 0.0 && gz >= 0.0 && self.is_hole_cell(gx as usize, gz as usize)
    }

    /// Blend weight (0..1) of `layer` at x, z, bilinear.
    pub fn weight_at(&self, x: f32, z: f32, layer: usize) -> f32 {
        if layer >= self.layers.len() {
            return 0.0;
        }
        self.bilinear(x, z, |ix, iz| f32::from(self.weights(ix, iz)[layer]) / 255.0)
    }

    /// Baked light (RGB, 0..255) at x, z, bilinear.
    pub fn light_at(&self, x: f32, z: f32) -> [f32; 3] {
        std::array::from_fn(|i| self.bilinear(x, z, |ix, iz| f32::from(self.light(ix, iz)[i])))
    }

    /// [`Terrain::height_at`] for a glTF-space x, z (X mirrored, see
    /// [`crate::model::gltf::to_gltf_space`]).
    pub fn height_at_gltf(&self, x: f32, z: f32) -> f32 {
        self.height_at(-x, z)
    }

    /// [`Terrain::normal_at`] for a glTF-space x, z, as a glTF-space normal.
    pub fn normal_at_gltf(&self, x: f32, z: f32) -> [f32; 3] {
        crate::model::gltf::to_gltf_space(self.normal_at(-x, z))
    }

    /// Engine-space x/z bounds of the lattice: `[min_x, min_z, max_x, max_z]`.
    pub fn bounds(&self) -> [f32; 4] {
        let [x0, z0] = self.origin();
        let size = self.grid() as f32 * self.info.grid_unit;
        [x0, z0, x0 + size, z0 + size]
    }

    /// Fill heights, weights and holes on the lattice from the patches,
    /// using `HGT8` (or the nearest patch vertex) under cut patches.
    fn build_lattice(&mut self, hgt8: Option<&[i32]>) -> Result<()> {
        let (grid, side, n) = (self.grid(), self.side(), self.layers.len());
        let ps = self.info.patch_size as usize;
        let scale = self.info.height_scale;
        let mut heights = vec![0f32; side * side];
        let mut weights = vec![0u8; side * side * n];
        let mut light = vec![[0u8; 3]; side * side];
        let mut holes = vec![false; grid * grid];
        for p in &self.patches {
            for &l in &p.layers {
                if usize::from(l) >= n {
                    return Err(Error::Invalid(format!("patch ({}, {}) uses layer {l} of {n}", p.col, p.row)));
                }
            }
            let (bx, bz) = (p.col * ps, p.row * ps);
            for vz in 0..=ps {
                for vx in 0..=ps {
                    let (ix, iz) = (bx + vx, bz + vz);
                    let li = iz * side + ix;
                    let (h, w, l) = match &p.cut {
                        None => {
                            let v = &p.lattice[vz * (ps + 1) + vx];
                            (v.units as f32 * scale, v.weights, v.light)
                        }
                        Some(cut) => {
                            let [x0, z0] = self.origin();
                            let u = self.info.grid_unit;
                            let nearest = cut.nearest_vertex(x0 + ix as f32 * u, z0 + iz as f32 * u);
                            let h = match hgt8 {
                                Some(units) => units[iz.min(grid - 1) * grid + ix.min(grid - 1)] as f32 * scale,
                                None => nearest.map_or(0.0, |v| cut.positions[v][1]),
                            };
                            let w = nearest.map_or([255, 0, 0], |v| cut.weights[v]);
                            (h, w, nearest.map_or([255; 3], |v| cut.light[v]))
                        }
                    };
                    heights[li] = h;
                    light[li] = l;
                    let out = &mut weights[li * n..(li + 1) * n];
                    out.fill(0);
                    for (&l, &w) in p.layers.iter().zip(&w) {
                        out[usize::from(l)] = out[usize::from(l)].saturating_add(w);
                    }
                }
            }
            if let Some(cut) = &p.cut {
                let [x0, z0] = self.origin();
                let u = self.info.grid_unit;
                for cz in 0..ps {
                    for cx in 0..ps {
                        let (ix, iz) = (bx + cx, bz + cz);
                        let centre = [x0 + (ix as f32 + 0.5) * u, z0 + (iz as f32 + 0.5) * u];
                        holes[iz * grid + ix] = !cut.covers(centre);
                    }
                }
            }
        }
        self.heights = heights;
        self.weights = weights;
        self.light = light;
        self.holes = holes;
        Ok(())
    }
}

pub(crate) fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 0.0 && len.is_finite() { [v[0] / len, v[1] / len, v[2] / len] } else { [0.0, 1.0, 0.0] }
}

#[cfg(test)]
mod tests;
