# World layers, paths and the AI planning graph

Decoder: `crates/swbf-assets/src/world.rs` (`world/config.rs`, `world/path.rs`,
`world/plan.rs`, `world/props.rs`). Tool: `gctool world <lvl|folder> [--layer
con|ctf|<name>|<hash>|all] [--view x,z,radius] [--out out/world]`.

## Where things live

A map file (`tat/tat2.lvl`) holds world data at two levels:

| Where | What | Mos Eisley |
|---|---|---|
| top level `wrld` | always loaded | `tat2` (terrain, sky, 666 instances, 15 regions, 644 barriers, 316 hint nodes), `tat2_design` (jawa post, item droids, capture regions of some posts), `tat2_soundregions`, `tat2_collision` (invisible collision boxes) |
| `lvl_` sub-level `wrld` | one sub-level per mode, loaded by the mission script by name | `tat2_con`, `tat2_ctf`, `tat2_1flag` (twice: `0967c34a` and `fb419a4e`, the second name unknown), `tat2_hunt`, `tat2_tdm`; most also carry `tat2_turrets` |
| top level `path` | one chunk per layer, NAME = FNV-1a of the layer name | 21 paths, all modes |
| `plan` | top level, plus some sub-levels on other maps | 200 hubs, 242 connections |

The `lvl_` header word is the FNV-1a (`|0x20`) of the name passed to
`ReadDataFile`. Conquest: `mission.lvl` scripts `tat2g_con` and `tat2c_con`
call `ReadDataFile("TAT\\tat2.lvl", "tat2_con")` (`fnv1a("tat2_con") =
bcbe1b17`) and create command posts `cp1 cp2 cp3 cp6 cp7 cp8`, exactly the six
`com_bldg_controlzone` instances of that sub-level. Conquest therefore sees
the four top-level layers plus `tat2_con` and `tat2_turrets`.
`World::conquest_sublevel` finds `<map>_con` / `<map>_conquest`.

## Layouts

Chunks are UCFB; strings NUL-terminated; little-endian.

```text
wrld
  NAME cstr   TNAM cstr terrain   SNAM cstr sky
  INFO u32 region count, u32 instance count (checked: matches on all 398 layers)
  inst INFO{TYPE cstr class, NAME cstr, XFRM f32x12}  PROP*
  regn INFO{TYPE cstr box|sphere|cylinder, NAME cstr, XFRM, SIZE f32x3}  PROP*
  Hint INFO{TYPE cstr decimal type, NAME, XFRM}  PROP*
  BARR INFO{NAME, XFRM, SIZE f32x3 (y = 0), FLAG u32 class bits}
  anim INFO{cstr name, f32 duration, u8 loop, u8 local}  ROTK*/POSK* 41 bytes:
       f32 time, f32x3 value, u8 interpolation, f32x6 spline tangents
  anmg INFO{cstr name, u8 x2}  ANIM*{cstr animation, cstr instance}
  anmh INFO{u8 n, n cstr: root then children}
PROP  u32 FNV-1a key, cstr value
XFRM  f32x9 rotation, rows = local axes (row vectors: p*M + t), f32x3 t

path  (munged config: DATA = u32 key hash, u8 n, n words, u32 string table
       size, strings; a string value is its offset from the end of the word
       array; SCOP = children of the preceding DATA)
  NAME u32 layer hash; DATA Version = 10; DATA PathCount
  per path: DATA Path = name, SCOP { Data, PathType, 3 keys always 0, [Layer],
            [SplineType], Properties n SCOP{key = value}, Nodes n SCOP{
            Node SCOP{Position xyz, Knot, Data, Time, PauseTime,
                      Rotation w x y z, Properties n SCOP{...}}}}

plan
  INFO u16 hubs H, u16 connections C, u16 layers (always 5)
  NODE per hub: char[16] name, f32x3 position, f32 radius,
       u8[8] connection indices (0xFF unused, used first),
       u8[5] table count per layer, then sum(counts) tables of H bytes
  ARCS per connection, 26 bytes: char[16] name, u8 start, u8 end,
       u32 class flags, u32 attribute flags
```

## Field meanings

- Instances: `TYPE` is the ODF class, `NAME` the object name scripts use.
  Command-post properties: `Team` (0 neutral, 1/2 armies, 3+ locals),
  `Label`, `CaptureRegion`, `ControlRegion`, `SpawnPath`, `AllyPath`,
  `AllyCount`, `Radius`, `HUDIndex`, `Value_ATK_*` / `Value_DEF_*` (AI goal
  weights per faction), `VO_*` voice lines. Keys are hashed; `world/props.rs`
  names the ones found by hashing candidates, the rest print as hex.
- Command posts are instances whose class descends from `commandpost` in the
  `entc` `BASE` chain (`com_bldg_controlzone`, `_ctf`, `_invisible`,
  `_untakeable`, `_major`, map-specific ones; the base classes are in
  `ingame.lvl`). `ClassParents` reads just `BASE`, `TYPE` and `GeometryName`.
- Regions: `NAME` is what posts and scripts link to (case-insensitive:
  `CaptureRegion = "CP1_Capture"` finds region `cp1_capture`); effect
  regions put the effect and its arguments there (`soundstream tat_amb_desert
  1.0`, `deathregion`). PROP `Name` is the editor label (`Region 4`). `SIZE`
  is box half extents.
- Barriers: ground rectangles (half extents x, z) that the classes in `FLAG`
  do not path through.
- Hint nodes: `TYPE` 0..9 in the editor's order (snipe, patrol, cover,
  access, jet jump, mine, land, fly, slice, vehicle cover); props `Mode`,
  `PrimaryStance`, `SecondaryStance`, `Radius`. Tat2: cover 249, mine 22,
  snipe 19, fly 18, jet jump 8.
- Plan: class bits 1 soldier, 2 hover, 4 small, 8 medium, 16 huge, 32 flyer;
  attribute bits 1, 2, 4 (taken as one-way, jump, jet jump). Routing table
  byte per destination hub: low 3 bits = slot in the hub's connection list,
  high 5 bits = weight-like value (31 on most first choices), 0 = none. The
  first table of a layer is the preferred next hop. Tat2 connections are all
  soldier+hover(+small): AI infantry may use every connection.

## Coordinates (the part that matters for the shooter)

Everything the API returns is in the engine's own space: right-handed, +Y
up, metres, models facing +Z. That is also glTF's space, so `model::gltf`
exports as stored and an exported model placed with an instance `Pose`
lands where the game puts it. Nothing is mirrored.

- `wrld` XFRM (instances, regions, hints, barriers) and `plan` hub positions
  are stored in engine space. `Pose::rotation` columns are the local axes
  (column vectors), the stored rows.
- `path` positions are **not**: they keep the editor frame, whose Z is the
  negation of the engine's. Converted as (x, y, z) -> (x, y, -z). A node's
  facing (its local +Z turned by the stored rotation `R`) converts the same
  way, so the engine rotation is `M R M Ry(180)` with `M = diag(1, 1, -1)`:
  the quaternion (w, x, y, z) -> `[x, y, z, w]` = (-z, w, -x, y), and editor
  yaw `t` becomes `180 - t`. Read as plain `M R M` (half a turn apart), most
  retail conquest spawns face a nearby wall; read this way, most face open
  ground (371 of 453 on 15 maps). Not yet compared with the game.
- Every `BARR` XFRM has determinant -1 (a mirrored local X). The rectangle is
  symmetric, so the pose is made proper (`Pose::proper`) without moving it.
- Sphere/cylinder sizes: the decoder takes radius = max(x, z) (and y for
  spheres), half height = y. Inferred from the data (most store x = z; some
  spheres put the radius in one axis), not verified.

### Why right-handed (handedness evidence)

Until S1 the project assumed a left-handed engine and mirrored X on import.
The data says otherwise, and the mirror is gone:

- Map texture. `tat2.lvl` holds `tat2_map` (512x512, L8), the in-game map
  of Mos Eisley. A top view of the decoded world with +X right and +Z down
  (`gctool battle`, `gctool world`) has the same chirality as that texture:
  the docking bay on the left, the notch in the town wall top right with the
  small CP8 yard inside it, the arc of buildings bending around the docking
  bay. Scaled onto the town wall, the texture's shapes lie on the building
  footprints. With X mirrored the picture was the texture's mirror image,
  which no rotation can undo. The texture decoder is upright (the shell's
  `gamespy_logo_256x64` reads correctly), so this compares like with like.
  The texture is also the orientation the pictures use: +X right, +Z down.
- Soldiers. Every soldier holds its rifle in `bone_r_hand` (`hp_weapons`
  hangs from it), and in the bind pose that hand is at -X while the model
  faces +Z. A viewer facing +Z with +Y up has -X on the right only in a
  right-handed frame. In first person the arms and weapon sit at -X while
  `hp_camera` looks along +Z, so the weapon is on the right of the screen,
  as in the game. The `soldier` install test `handedness` pins this.
- Models. Index order agrees with the vertex normals under a right-handed
  cross product: counter-clockwise front faces in a right-handed frame,
  glTF's convention, with no re-winding. Collision leaves are the opposite
  (inward), which `collision::build` reverses.
- The galaxy map now puts Yavin, Felucia, Kashyyyk, Kamino and Tatooine on
  the +X side, which is the east of the usual Star Wars galaxy map (weak
  evidence: the game need not follow it).

## What was verified, and how

- Every `.lvl` in the install (30 hold world data): 398 layers, 10678
  instances, 1781 regions, 7950 barriers, 4958 hint nodes, 200 animations,
  1205 paths (7738 nodes), 50 plans (4013 hubs, 5164 connections) decode with
  0 failures. Counts checked against `INFO`, `PathCount`, `Nodes` and
  `Properties`.
- `Properties` counts one more than stored on 33 paths, all named
  `type_<type> <name>`: the munger moves the `type` property into the name.
  `Path::kind` / `Path::name` undo it.
- Plan structure: hub records are variable length, `45 + sum(counts) * H`,
  and tile `NODE` exactly in all 50 plans. Every hub slot names a connection
  touching that hub; all 1,040,062 non-zero routing bytes have a slot below
  the hub's used connection count; a hub has tables in layer k exactly when
  one of its connections has class bit k (3 exceptions in the install).
- XFRM row-vector convention: the docking bay in tat2 is turned 60 degrees.
  With rows as local axes its inner structure runs along the same diagonal
  as the AI barriers and CP7's capture box; with the matrix transposed it
  does not (`gctool world tat2.lvl --view=-73,21,55`; rendering both ways was
  a one-off experiment). This is also the convention `model` uses for `skel`.
- Path Z flip: each conquest post's spawn path lies 1.8 to 5.6 m from the
  post with Z negated, 16 to 158 m without. Install-wide, post to spawn path
  nearest node has a median of 9.9 m (78 of 444 over 25 m: team bases,
  invisible posts, hunt spawns, a path called `junk`); post to nearest hub,
  6.9 m.
- Looked at: `out/world/tat2.png` reads as Mos Eisley and matches the map
  texture `tat2_map`: a walled town, the round docking bay with CP7 inside
  on the left (-X), streets carrying the AI graph, CP1 and CP8 on the right
  (+X), CP3 at the bottom (+Z), CP2 top right, CP6 top left, team 1 posts
  red, team 2 blue. A zoom on CP1 shows the post, its capture box and its spawn path
  in a street with hubs and connections running along it. `nab2.png` shows
  Theed's radial plaza with CP2 at the fountain and CP4 in the palace dome.
- Command posts: 484 (each sub-level viewed on its own), all found through
  the entc chain; 839 links, 2 unresolved (pol1 flag stands name spawn paths
  that do not exist in the file).

## Unknown or unverified

- Names of 49 property key hashes (mostly per-faction VO and value keys;
  the hex is kept).
- Path keys `67f79061`, `d7bdf66f`, `9259cd79` (always 0), `Data`,
  `PathType`, node `Knot` (always 0) and `Data`.
- The routing byte's high 5 bits; why some layers have 2 or more tables;
  7 non-zero self entries.
- Attribute bits 1/2/4 as one-way/jump/jet jump: names from the editor, not
  checked in game. Flyer-only connections exist but flyers do not route.
- Path node facing sign: the quaternion conversion follows from the position
  frame, but no in-game check was done.
- `anmg` INFO trailing two bytes; `anim` flags beyond loop/local.
- 8 of 104 sub-level hashes (e.g. tat2 `fb419a4e`, a second `tat2_1flag`).
- 114 paths name a layer that no `wrld` of their file has.
