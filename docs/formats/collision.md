# Collision: `coll` and `prim`

Decoder: `crates/swbf-assets/src/collision.rs`. CLI: `gctool collision`.

A model's collision is made of zero or more collision meshes (`coll`) and
zero or one primitive set (`prim`). Both name their model and sit next to its
`modl`, `skel` and `gmod` in the same level or sub-level. Retail infantry
(soldier) models have neither; their hit volumes are not stored in these
chunks.

## Layout

All values are little-endian. Positions are in the engine's right-handed
space (+Y up, the same space as glTF), in the space of the named skel node.

### `coll` (one per collision mesh)

| Chunk | Contents |
| --- | --- |
| `NAME` | cstr: model name |
| `MASK` | u8 collision mask (optional; 139 of 1535 retail meshes have one) |
| `NODE` | cstr: node the vertices are in the space of |
| `INFO` | u32 vertex count, u32 tree node count, u32 leaf count, u32 total leaf index count, f32x6 bounds (min xyz, max xyz) |
| `POSI` | f32x3 per vertex |
| `TREE` | `NODE` and `LEAF` children, a binary bounding tree in preorder |
| `TREE/NODE` | u8x6 box: min xyz, max xyz, quantized |
| `TREE/LEAF` | u8 n, u8x6 box (as `NODE`), u16 x n vertex indices |

- Every inner `NODE` is followed by its two subtrees. Inner node count is
  always leaf count - 1.
- The boxes nest. The root box is relative to the `INFO` bounds, and every
  other box is relative to its parent's dequantized box:
  `lo + (hi - lo) * q / 255`. The boxes are conservative.
- A leaf is one convex, planar polygon (3 to 30 vertices in retail), with
  its vertices in order around the edge. Triangulate it as a fan from
  vertex 0.
- Winding: under a right-handed cross product, a leaf's normal points the
  opposite way to the render triangle beside it, so the stored order is
  clockwise seen from outside (every retail mesh has negative signed
  volume). `build` reverses each triangle, so its output is
  counter-clockwise seen from outside, as glTF wants.

### `prim` (every primitive of one model)

| Chunk | Contents |
| --- | --- |
| `INFO` | cstr: model name, u32 primitive count |
| then, per primitive: | |
| `NAME` | cstr, e.g. `p_collision3`, `p_-so-cube` |
| `MASK` | u8 collision mask (optional) |
| `PRNT` | cstr: skel node the primitive hangs from |
| `XFRM` | f32x9 rotation then f32x3 translation, stored for row vectors like `skel` `XFRM` (the decoder transposes the rotation) |
| `DATA` | u32 kind, f32x3 size |

| Kind | Shape | Size |
| --- | --- | --- |
| 0 | sphere | x = radius |
| 1 | "ellipsoid" (name assumed) | three radii. Only 4 retail primitives use it (walker feet), all with equal radii, so it is built as a sphere of the largest radius |
| 2 | cylinder | x = radius, y = full height. The axis is local Y, centered on the origin |
| 3 | empty | always 0,0,0 in retail (57). No collider is built |
| 4 | box | half extents x, y, z |

The pose in model space is `world(PRNT) * XFRM`.

### Collision mask

| Bit | Letter | Mover |
| --- | --- | --- |
| 0x01 | s | soldier |
| 0x02 | v | vehicle |
| 0x04 | b | building |
| 0x08 | t | terrain |
| 0x10 | o | ordnance |
| 0x20 | f | flyer |

Artists write the letters in the source name, between dashes after `p_`:
`p_-so-x` has MASK 0x11 and `p_-vbt_x` has 0x0e. Every masked retail
primitive agrees with this table.

### Defaults when there is no `MASK` (inferred, not stored)

- A mesh collides with everything.
- A primitive collides with everything except ordnance. If the model has no
  collision mesh, it collides with ordnance too.

The evidence, checked by eye on Mos Eisley: unmasked meshes are the only thing
covering most walls (the cantina's, for one), so soldiers must collide with
them. Unmasked primitives sit on top of the mesh: furniture, 45-degree boxes
over the rubble skirts of houses, supports. Artists add `o` (`p_-so-`) when
ordnance should stop on a primitive, which suggests ordnance is not the
default.

### Entity class overrides (`entc` `PROP`)

`SoldierCollision`, `VehicleCollision`, `BuildingCollision`,
`TerrainCollision`, `OrdnanceCollision` (and `FlyerCollision`, not seen in
retail) list shape names. `CollisionMesh` names every mesh, and `none` or
`clear` name nothing. When a class lists shapes for a mover, only those
shapes collide with it. `VehicleCollisionOnly = p_x` makes that shape collide
with vehicles only. `TargetableCollision` names the shapes used for targeting,
without changing any mask. The caller must merge a class with its `BASE`
classes first; `gctool` does not. On Mos Eisley no class has any of these
properties. Retail classes also have `BuildingCollisionPrim` and
`VehicleCollisionPrim`, which define primitives inline in the class
(`name kind parent x y z r h`). Those are not decoded.

## API

`parse_mesh(coll)` returns a `CollisionMesh`; `parse_primitives(prim)`
returns a `PrimitiveSet`. Then
`build(model, &meshes, prims, skel, &class)` returns a `ModelCollision`: a
list of `CollisionShape`s in model space. Model space is the engine's:
right-handed, +Y up, the same as `model::gltf`. Each shape has:

- `shape`: a `ColliderShape`, ready for a physics engine:
  - `TriMesh { vertices, triangles }`: vertices already in model space.
  - `Cuboid { half_extents }`
  - `Ball { radius }`
  - `Cylinder { half_height, radius }`: the axis is local +Y.
- `pose`: a `Transform`; `collision::quaternion(&pose)` gives `[x, y, z, w]`.
- `mask`: the effective mask; `stored_mask` is the raw `MASK`.
- `name`, `node`, `source` (`Mesh` or `Primitive`).

`tessellate()` and `aabb()` are for previews and debugging.
`ClassCollision::from_props` takes an entity class's `(fnv1a hash, value)`
pairs.

A mesh `NODE` the skeleton lacks is treated as identity, with no warning.
641 retail meshes name a source-mesh name (often truncated) rather than a
skel node, and those line up with the render mesh as stored. Every mesh
node that does resolve has an identity world transform. A primitive whose
`PRNT` is missing gets identity and a warning; there are none in retail.

## Verification

Run `gctool collision --check` over the whole install (166 files, 50 of
them with collision): 1535 `coll` and 1383 `prim` (8270 primitives) gave
0 failures. That is 2438 models, 1487 unique.

- `INFO` counts match the tree for every mesh, and every tree is a valid
  preorder binary tree.
- All 232,296 leaf polygons lie inside their dequantized nested box.
- Of 60,954 polygons with 4 or more vertices, 60,950 are convex in fan
  order and 58,537 are planar to within 1 cm. Strip order is never convex.
- 1528 of 1535 meshes have a `modl` of the same name. The other 7 are
  `spa3_sky_explosions`. Every `prim` has its model.
- Winding: 137,656 leaves face opposite to the nearest coplanar render
  triangle, against 2,466 that face the same way.
- Mesh extent / render extent: median 1.000.
- Box sizes are half extents. For models with primitives only, collision
  extent / render extent has a median of 0.912; read as full sizes, it
  would be 0.526.
- Cylinder height is the full height. For 102 models made of one long
  cylinder, length / render extent is 0.837 read as full height and 1.675
  read as half height. On the crashed spaceship the tilted engine cylinders
  match the render engines.
- `XFRM` is stored for row vectors. On the crashed spaceship and the
  arch, tilted cylinders and boxes line up with the render mesh only when
  the rotation is transposed. 7520 vs 7446 primitives fit the render bounds.
- `PRNT` node transforms apply. Of 648 primitives on a node that moves
  them, 594 fit the render bounds with the node transform and 413 without.
  The legs of the one-man AT-ST follow the posed legs.

Mos Eisley (`tat/tat2.lvl`): 37 `coll` and 21 `prim` (132 primitives: 112
boxes, 15 cylinders, 5 spheres) make 47 models, with 0 failures and no
masks. These previews were checked by eye (`gctool collision tat2.lvl
--preview`): the cantina, medium1, crashed spaceship, docking bay 01, shop1,
arch1 and stair1. Each shows the render mesh, the collision, and the
overlay. The meshes match the buildings. The stair's collision is a smooth
ramp.

## Unknown

- The ellipsoid and empty kinds (1 and 3): their names and use are assumed.
- The default masks are inferred, as described above.
- What the leaf box buys over the polygon's own bounds; it is only a
  broad-phase aid.
- Collision for soldiers and other skinned characters, which is not in
  these chunks.
