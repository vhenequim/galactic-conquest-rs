//! `WATR`: water planes and the map of where they show.
//!
//! # Layout (fields marked ? are unverified)
//!
//! ```text
//! WATR
//!   INFO  u32 cells per side, u32 ? (2), f32 cell size,
//!         f32 half extent x, f32 half extent z, u32 ? (1, or 4 in kas2)
//!   LAYR  cstr texture name (may be empty), u32 ? (10), f32 height,
//!         f32 x2 scroll velocity ?, f32 x2 texture repeat ?, u8 B, G, R, A
//!   WMAP  4 bits per cell, row-major (low nibble first ?), nonzero = water
//!   CPAT  raw (water patch geometry in nab2 and dea1; not decoded)
//! ```
//!
//! The map covers `[-half extent, +half extent]` in x and z (engine space);
//! `cells * cell size` is twice the half extent in every retail map.

use ucfb::Chunk;

use super::{Error, Result};

/// One `LAYR`.
#[derive(Debug, Clone, PartialEq)]
pub struct WaterLayer {
    pub texture: String,
    pub unknown: u32,
    /// Water surface height, engine space.
    pub height: f32,
    pub velocity: [f32; 2],
    pub repeat: [f32; 2],
    /// RGBA.
    pub color: [u8; 4],
}

/// A decoded `WATR`.
#[derive(Debug, Clone, PartialEq)]
pub struct Water {
    pub cells: u32,
    pub cell_size: f32,
    pub half_extent: [f32; 2],
    /// `INFO` words 1 and 5.
    pub unknown: [u32; 2],
    pub layers: Vec<WaterLayer>,
    /// One value per cell, `cells^2`, row-major (z rows).
    pub map: Vec<u8>,
}

impl Water {
    /// True when the map marks water at an engine-space x, z.
    pub fn is_water(&self, x: f32, z: f32) -> bool {
        if self.cell_size.is_nan() || self.cell_size <= 0.0 {
            return false;
        }
        let cx = (x + self.half_extent[0]) / self.cell_size;
        let cz = (z + self.half_extent[1]) / self.cell_size;
        let n = self.cells as f32;
        if !(0.0..n).contains(&cx) || !(0.0..n).contains(&cz) {
            return false;
        }
        self.map.get(cz as usize * self.cells as usize + cx as usize).is_some_and(|&v| v != 0)
    }
}

/// Largest water map accepted, per side.
const MAX_CELLS: u32 = 4096;

/// Decode a `WATR` chunk.
pub fn parse(watr: Chunk<'_>) -> Result<Water> {
    let info = watr.child(b"INFO").ok_or(Error::Missing("WATR/INFO"))?;
    let mut r = info.reader();
    let cells = r.u32()?;
    let unknown0 = r.u32()?;
    let cell_size = r.f32()?;
    let half_extent = [r.f32()?, r.f32()?];
    let unknown1 = r.u32()?;
    if cells == 0 || cells > MAX_CELLS || !cells.is_multiple_of(2) {
        return Err(Error::Invalid(format!("WATR map of {cells} cells per side")));
    }
    let mut layers = Vec::new();
    for c in watr.children() {
        let c = c?;
        if c.id != b"LAYR" {
            continue;
        }
        let name_len =
            c.data.iter().position(|&b| b == 0).ok_or_else(|| Error::Invalid("LAYR name has no NUL".into()))?;
        let rest = &c.data[name_len + 1..];
        if rest.len() != 28 {
            return Err(Error::Invalid(format!("LAYR has {} bytes after its name, expected 28", rest.len())));
        }
        let f = |i: usize| f32::from_le_bytes(rest[i..i + 4].try_into().unwrap());
        layers.push(WaterLayer {
            texture: c.as_cstr_lossy().into_owned(),
            unknown: u32::from_le_bytes(rest[0..4].try_into().unwrap()),
            height: f(4),
            velocity: [f(8), f(12)],
            repeat: [f(16), f(20)],
            color: [rest[26], rest[25], rest[24], rest[27]],
        });
    }
    let n = cells as usize * cells as usize;
    let map = match watr.child(b"WMAP") {
        Some(m) if m.data.len() * 2 == n => m.data.iter().flat_map(|&b| [b & 0xf, b >> 4]).collect(),
        Some(m) => {
            return Err(Error::Invalid(format!("WMAP has {} bytes, {cells}^2 cells need {}", m.data.len(), n / 2)));
        }
        None => vec![0; n],
    };
    Ok(Water { cells, cell_size, half_extent, unknown: [unknown0, unknown1], layers, map })
}
