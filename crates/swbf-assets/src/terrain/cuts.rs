//! `CUTS`: terrain cutters, the convex volumes that punch holes in the
//! ground where buildings, bunkers and tunnels sit.
//!
//! # Layout
//!
//! ```text
//! CUTS
//!   INFO  u32 cutter count
//!   CUTR  x count
//!     INFO  u32 plane count, f32 x4 (unknown; not a bounding sphere)
//!     PLNS  plane count x (f32 normal x, y, z, f32 d), engine space
//! ```
//!
//! A cutter is the intersection of the half-spaces `n . p + d <= 0` (checked
//! against the cells the munger removed: their centres are inside the
//! cutters, see `gctool terrain --check`). Planes with a vertical normal cap
//! the volume above and below; the others are its walls, and give its
//! footprint, [`Cutter::footprint`].
//!
//! The munger already removed the cut area from the patch meshes (see
//! [`super::patch`]), so the cutters are only needed to know where the
//! holes are without the meshes.

use ucfb::Chunk;

use super::{Error, Result};

/// One `CUTR`.
#[derive(Debug, Clone, PartialEq)]
pub struct Cutter {
    /// `INFO` floats after the plane count; meaning unknown.
    pub unknown: [f32; 4],
    /// `(normal, d)`; inside is where `n . p + d <= 0` for every plane.
    pub planes: Vec<[f32; 4]>,
}

/// Planes whose normal has a y component below this (in absolute value)
/// count as walls.
const WALL_MAX_NY: f32 = 0.5;

impl Cutter {
    /// True when the engine-space point is inside the volume.
    pub fn contains(&self, p: [f32; 3]) -> bool {
        self.planes.iter().all(|n| n[0] * p[0] + n[1] * p[1] + n[2] * p[2] + n[3] <= 0.0)
    }

    /// True when the x/z point is inside the walls (ignoring the caps).
    pub fn contains_xz(&self, x: f32, z: f32) -> bool {
        self.walls().all(|n| n[0] * x + n[2] * z + n[3] <= 0.0)
    }

    fn walls(&self) -> impl Iterator<Item = &[f32; 4]> {
        self.planes.iter().filter(|n| n[1].abs() < WALL_MAX_NY)
    }

    /// The volume seen from above: the convex polygon (engine x, z) inside
    /// every wall plane, treating walls as vertical, with its corners in the
    /// rotational order of `(-1, -1), (1, -1), (1, 1), (-1, 1)`. Empty when
    /// the walls do not enclose a bounded area.
    pub fn footprint(&self) -> Vec<[f32; 2]> {
        // Clip a huge square by each wall, in f64 so the square's size does
        // not cost precision.
        const BIG: f64 = 1.0e7;
        let mut poly = vec![[-BIG, -BIG], [BIG, -BIG], [BIG, BIG], [-BIG, BIG]];
        for n in self.walls() {
            let n = n.map(f64::from);
            // Positive inside.
            let side = |p: [f64; 2]| -(n[0] * p[0] + n[2] * p[1] + n[3]);
            let mut out = Vec::with_capacity(poly.len() + 1);
            for (i, &a) in poly.iter().enumerate() {
                let b = poly[(i + 1) % poly.len()];
                let (sa, sb) = (side(a), side(b));
                if sa >= 0.0 {
                    out.push(a);
                }
                if (sa >= 0.0) != (sb >= 0.0) {
                    let t = sa / (sa - sb);
                    out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
                }
            }
            poly = out;
            if poly.is_empty() {
                break;
            }
        }
        if poly.iter().any(|p| p[0].abs() >= BIG * 0.5 || p[1].abs() >= BIG * 0.5) {
            // Not closed by its walls.
            return Vec::new();
        }
        poly.into_iter().map(|p| p.map(|c| c as f32)).collect()
    }
}

/// Decode a `CUTS` chunk.
pub fn parse(cuts: Chunk<'_>) -> Result<Vec<Cutter>> {
    let mut out = Vec::new();
    for c in cuts.children() {
        let c = c?;
        if c.id != b"CUTR" {
            continue;
        }
        let info = c.child(b"INFO").ok_or(Error::Missing("CUTR/INFO"))?;
        let mut r = info.reader();
        let count = r.u32()? as usize;
        let unknown = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
        let plns = c.child(b"PLNS").ok_or(Error::Missing("CUTR/PLNS"))?;
        if count.checked_mul(16).is_none_or(|n| n != plns.data.len()) {
            return Err(Error::Invalid(format!("CUTR lists {count} planes but PLNS has {} bytes", plns.data.len())));
        }
        let planes = plns
            .data
            .as_chunks::<16>()
            .0
            .iter()
            .map(|b| std::array::from_fn(|i| f32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap())))
            .collect();
        out.push(Cutter { unknown, planes });
    }
    if let Some(info) = cuts.child(b"INFO") {
        let listed = info.reader().u32()? as usize;
        if listed != out.len() {
            return Err(Error::Invalid(format!("CUTS lists {listed} cutters but holds {}", out.len())));
        }
    }
    Ok(out)
}
