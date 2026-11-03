# Terrain (`tern`)

Decoder: `crates/swbf-assets/src/terrain.rs` (+ `terrain/patch.rs`, `cuts.rs`,
`water.rs`, `mesh.rs`). Tool: `gctool terrain <lvl|folder> [--out out/terrain] [--check]`.

A map `.lvl` holds one `tern` at top level. Its ground is a square heightfield
of `grid x grid` cells (`(grid + 1)^2` lattice points), cut into 8x8-cell
patches, with up to 16 texture layers blended per vertex, baked vertex light,
and convex "cutters" that punch holes where bunkers and buildings sit.

## Layout

| Chunk | Contents |
|---|---|
| `NAME` | cstr |
| `INFO` (28 B) | f32 grid unit (world units per cell), f32 height scale (world units per height unit), f32 height floor, f32 height ceiling (world units), u16 grid size, u16 patch size (8), u16 tile size (16), u16 texture count, u16 max textures (16), u16 flags (1 in yav1, else 0; unknown) |
| `LTEX` | max-textures cstrs: layer diffuse texture names (`tex_` in the same file) |
| `DTEX` | max-textures cstrs: per-layer detail texture (mostly empty) |
| `DTLX` | cstr: terrain-wide detail texture |
| `SCAL` | max-textures f32: world units per texture repeat |
| `AXIS` | max-textures u8: projection axis; 0 = top-down |
| `ROTN` | max-textures f32: rotation (unit unknown; 0 except dag1 layer 0 = 1.0) |
| `HEXP` | per 16x16-point tile: u8 shift, u8 flags, i16 min, i16 min (copy), i16 max |
| `HGT8` | PackBits RLE (c < 0x80: c+1 literals; else (c&0x7f)+1 repeats) of `grid^2` bytes; tile after tile (row-major), each tile row-major; height units = min + (byte << shift) |
| `CUTS` | `INFO` u32 count, then `CUTR` x count: `INFO` u32 plane count + 4 f32 (unknown), `PLNS` planes as (nx, ny, nz, d) |
| `LUMI` | `grid^2` u8, **x-major** (`ix * grid + iz`): (R + G + B) / 3 of the vertex light |
| `PCHS` | `COMN/IBUF` (u32 count, u16 strip: triangulation of a regular patch), then `PTCH` x (grid/8)^2 row-major, then `LOWR` (low-detail far patches, not decoded) |
| `DCAL` | raw, 24 bytes in yav1, empty elsewhere (not decoded) |
| `FOLG` | u32 byte count, then 4 bits per 2x2-cell block (foliage; values unknown) |
| `WATR` | `INFO` u32 cells, u32 ?, f32 cell size, f32 half extent x, z, u32 ?; `LAYR` cstr texture, u32 ? (10), f32 height, f32x2 velocity?, f32x2 repeat?, BGRA; `WMAP` 4 bits per cell; `CPAT` raw |

### `PTCH`

| Chunk | Contents |
|---|---|
| `INFO` | u8 n (1..3), u8 layer[n], i16 min height, i16 max height (height units), u16 shift = 16 - bits(max - min) |
| `VBUF` 0x5122, stride 16 | i16 x, y, z (x, z: -32768..32767 across the patch; y = ((h - min) << shift) - 32768), u8 weight2, u8 0, u8 normal z, y, x, u8 weight1, u8 light B, G, R, u8 weight0 |
| `VBUF` 0x122, stride 28 | f32 x, y, z patch-local world units, f32 normal, BGRA light (A = weight1) |
| `IBUF` | cut patches only: u32 count, u16 strip over the patch's own vertices |
| `VBUF` 0x82 + `IBUF` | three-layer patches only: f32 position + BGRA (A = weight2), a strip where layer 2 shows |

Weight k belongs to `layer[k]`; the three weights sum to 255. Regular patches
have 81 vertices in lattice order (z rows) and use the `COMN` strip; patches
a cutter crosses are re-triangulated by the munger (81 to 108 vertices
anywhere in the patch, their own strip, the cut area left out). The 28-byte
buffer and the 0x82 pass look like a fixed-function fallback (layer 0
opaque, layer 1 by its alpha, layer 2 by the extra pass).

## Placement

Engine space is right-handed, +Y up (see `docs/formats/world.md`). Lattice
point `(ix, iz)` is at

    x = -grid * unit / 2 + ix * unit
    z = -grid * unit / 2 + unit + iz * unit     (one cell shifted in z)
    y = height units * height scale

Patch `i` covers lattice `(i % P) * 8 ..` in x and `(i / P) * 8 ..` in z, `P = grid / 8`.
The API uses engine space as is: it is also the glTF space of
`model::gltf`, so the mesh and heightfield line up with exported models.

Regular patches split cells along alternating diagonals (from the `COMN`
strip): even lattice rows from `(ix, iz)` to `(ix+1, iz+1)`, odd rows from
`(ix+1, iz)` to `(ix, iz+1)`. Front faces wind like models (right-handed
cross product points up), which is counter-clockwise seen from above.

## Verified (all `.lvl` in the Steam Classic install, `gctool terrain --check`)

30 `tern` chunks in 166 files, 0 failures: 12 with ground (dag1, end1, fel1,
geo1, hot1, kas2, nab2, pol1, rhn2, tat2, test1, yav1), the other 18 hold only
`NAME` (+ `WATR` in dea1, kam1, tat3). 11328 patches, 74 cut.

- Compressed height (min + (y + 32768) >> shift) times the scale equals the
  float buffer's y on all 911574 regular vertices; neighbouring patches agree
  on every shared edge height.
- `HGT8` + `HEXP` equal the patch heights at all 720256 regular lattice
  points; `HEXP` min2 == min everywhere. `HEXP` flags equal the mask of cut
  patches in the tile (bit k = patch (k % 2, k / 2)) in 2817 of 2832 tiles.
- Regular vertex weights always sum to 255 and never use a slot past n;
  cut-edge vertices are off by at most 2 (440 vertices). 3 shared-edge
  weight differences (yav1, pol1).
- `LUMI` = floor((R + G + B) / 3) of the vertex light at all 905682 regular
  lattice points, read x-major (row-major matches 27 % in kas2).
- `COMN` triangles equal the alternating-diagonal triangulation; all face up.
- Placement: all 1833 cut-edge vertices of cut patches lie within 0.05 of a
  cutter plane with the formula above (at most 35 % do with the z shift
  changed by -3..+1 cells, or with x or z flipped; checked in hot1, dag1, pol1).
- Cutters: inside is `n . p + d <= 0`; 508 of 509 hole cells (cells of cut
  patches whose centre no triangle covers) lie inside a cutter's walls.
- Water: z-major cell order matches "ground below the water height" better
  than x-major (nab2 4078 vs 3866, kas2 1015 vs 975 cells agree).
- Images looked at: tat2 (flat sand, 0 to 0.06 high; layer splotches and
  baked shadows in the city centre), hot1 (snow relief, Echo Base bowl, holes
  at trenches), nab2 (water basin, round cut).

## Unknown

`INFO` flags, `AXIS` values other than 0 (1, 3, 5 in geo1 and yav1), `ROTN`
unit, cutter `INFO` floats, `HEXP` flags in the 15 tiles where they differ from
the cut mask, `FOLG` values and nibble order, `WMAP` nibble order and values
(1, 16, 17...), `WATR` INFO words 1 and 5, `LAYR` u32 and the meaning of the
velocity/repeat floats, `DCAL`, `LOWR`, `CPAT`.
