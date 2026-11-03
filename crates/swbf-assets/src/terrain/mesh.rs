//! What a game needs from a [`Terrain`]: a render mesh and a heightfield
//! for physics, both in glTF space (right-handed, +Y up, X mirrored from the
//! engine like [`crate::model::gltf::to_gltf_space`]), so they line up with
//! exported models.
//!
//! Regular patches are triangulated like the shared `PCHS/COMN` strip, whose
//! diagonals alternate by row: a cell in an even lattice row `iz` is split
//! from `(ix, iz)` to `(ix + 1, iz + 1)`, one in an odd row from `(ix + 1,
//! iz)` to `(ix, iz + 1)` (engine indices; patches are 8 cells, so the parity
//! is the same within a patch and on the whole lattice). Cut patches use
//! their own triangles, which leave the holes open.

use super::Terrain;
use crate::model::gltf::to_gltf_space;

/// A regular grid of heights in glTF space, ready for a physics heightfield
/// collider.
#[derive(Debug, Clone, PartialEq)]
pub struct Heightfield {
    /// Points along x and along z.
    pub columns: usize,
    pub rows: usize,
    /// Distance between neighbouring points, world units.
    pub cell: f32,
    /// glTF-space x and z of point (0, 0). Column `c` is at `min[0] + c *
    /// cell`, row `r` at `min[1] + r * cell`.
    pub min: [f32; 2],
    /// `rows * columns` heights (glTF y), row-major: `heights[r * columns + c]`.
    pub heights: Vec<f32>,
    /// `(rows - 1) * (columns - 1)` cells, row-major: true where a cut-out
    /// removed the ground (remove those cells from the collider).
    pub holes: Vec<bool>,
}

impl Heightfield {
    pub fn height(&self, c: usize, r: usize) -> f32 {
        self.heights[r.min(self.rows - 1) * self.columns + c.min(self.columns - 1)]
    }

    pub fn is_hole(&self, c: usize, r: usize) -> bool {
        c + 1 < self.columns && r + 1 < self.rows && self.holes[r * (self.columns - 1) + c]
    }

    /// Size along x and z.
    pub fn size(&self) -> [f32; 2] {
        [(self.columns - 1) as f32 * self.cell, (self.rows - 1) as f32 * self.cell]
    }
}

/// A triangle mesh of the ground in glTF space.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TerrainMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// Terrain-wide coordinates, 0..1 across the lattice (u along +X, v
    /// along +Z in glTF space), for blend, light or overview maps. Layer
    /// textures repeat on their own scale: see [`super::Layer::uv`].
    pub uvs: Vec<[f32; 2]>,
    /// Layers per vertex in `weights`.
    pub layer_count: usize,
    /// Blend weights, `layer_count` bytes per vertex (0..255, sum 255).
    pub weights: Vec<u8>,
    /// Baked light per vertex, RGB (see [`Terrain::light`]).
    pub light: Vec<[u8; 3]>,
    /// Triangle list, counter-clockwise front faces.
    pub indices: Vec<u32>,
}

impl TerrainMesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

impl Terrain {
    /// The lattice as a glTF-space heightfield: columns run along +X in glTF
    /// space, which is the engine's lattice reversed (column `c` is engine
    /// `ix = grid - c`). The render mesh splits the cells of even rows from
    /// `(c + 1, r)` to `(c, r + 1)` and those of odd rows from `(c, r)` to
    /// `(c + 1, r + 1)` (glTF indices); a collider that splits them all one
    /// way differs by at most the height difference across a cell's diagonal.
    pub fn heightfield(&self) -> Heightfield {
        let (g, side) = (self.grid(), self.side());
        let [_, z0, x1, _] = self.bounds();
        let mut heights = Vec::with_capacity(side * side);
        for iz in 0..side {
            heights.extend((0..side).map(|c| self.height(g - c, iz)));
        }
        let mut holes = Vec::with_capacity(g * g);
        for cz in 0..g {
            holes.extend((0..g).map(|c| self.is_hole_cell(g - 1 - c, cz)));
        }
        Heightfield { columns: side, rows: side, cell: self.info.grid_unit, min: [-x1, z0], heights, holes }
    }

    /// Engine-space normal of lattice point `(ix, iz)` from its neighbours.
    pub fn lattice_normal(&self, ix: usize, iz: usize) -> [f32; 3] {
        let g = self.grid();
        let u = self.info.grid_unit;
        let (xa, xb) = (ix.saturating_sub(1), (ix + 1).min(g));
        let (za, zb) = (iz.saturating_sub(1), (iz + 1).min(g));
        let dx = (self.height(xb, iz) - self.height(xa, iz)) / ((xb - xa).max(1) as f32 * u);
        let dz = (self.height(ix, zb) - self.height(ix, za)) / ((zb - za).max(1) as f32 * u);
        super::normalize([-dx, 1.0, -dz])
    }

    /// The render mesh. Every lattice point becomes a vertex (index `iz *
    /// side + ix`, engine indices), shared by the regular patches; cut
    /// patches append their own vertices.
    pub fn mesh(&self) -> TerrainMesh {
        let (g, side, n) = (self.grid(), self.side(), self.layers.len());
        let ps = self.info.patch_size as usize;
        let size = g as f32 * self.info.grid_unit;
        let [x0, z0, ..] = self.bounds();
        let mut m = TerrainMesh { layer_count: n, ..TerrainMesh::default() };
        // glTF x runs from -(x0 + size) to -x0.
        let uv = |p: [f32; 3]| [(p[0] + x0 + size) / size, (p[2] - z0) / size];
        for iz in 0..side {
            for ix in 0..side {
                let p = to_gltf_space(self.lattice_point(ix, iz));
                m.positions.push(p);
                m.normals.push(to_gltf_space(self.lattice_normal(ix, iz)));
                m.uvs.push(uv(p));
                m.weights.extend_from_slice(self.weights(ix, iz));
                m.light.push(self.light(ix, iz));
            }
        }
        for p in &self.patches {
            match &p.cut {
                None => {
                    for cz in p.row * ps..(p.row + 1) * ps {
                        for cx in p.col * ps..(p.col + 1) * ps {
                            let at = |dx: usize, dz: usize| ((cz + dz) * side + cx + dx) as u32;
                            let (a, b, c, d) = (at(0, 0), at(1, 0), at(0, 1), at(1, 1));
                            // Engine triangles, reversed for the mirror.
                            if cz % 2 == 0 {
                                // (a, d, b) and (a, c, d)
                                m.indices.extend([a, b, d, a, d, c]);
                            } else {
                                // (d, b, c) and (c, b, a)
                                m.indices.extend([d, c, b, c, a, b]);
                            }
                        }
                    }
                }
                Some(cut) => {
                    let base = m.positions.len() as u32;
                    for (v, &pos) in cut.positions.iter().enumerate() {
                        let gp = to_gltf_space(pos);
                        m.positions.push(gp);
                        m.normals.push(to_gltf_space(cut.normals[v]));
                        m.uvs.push(uv(gp));
                        let start = m.weights.len();
                        m.weights.resize(start + n, 0);
                        for (&l, &w) in p.layers.iter().zip(&cut.weights[v]) {
                            let slot = &mut m.weights[start + usize::from(l)];
                            *slot = slot.saturating_add(w);
                        }
                        m.light.push(cut.light[v]);
                    }
                    for t in cut.indices.as_chunks::<3>().0 {
                        m.indices.extend([base + t[0], base + t[2], base + t[1]]);
                    }
                }
            }
        }
        m
    }
}
