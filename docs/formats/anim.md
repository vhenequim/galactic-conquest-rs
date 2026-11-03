# Skeletal animation: `zaa_` and `zaf_`

Decoder: `crates/swbf-assets/src/anim.rs` (+ `anim/codec.rs`, `anim/skeleton.rs`,
`anim/names.rs`). CLI: `gctool anim`.

## Where the soldier animations live

| File | Banks |
| --- | --- |
| `ingame.lvl` | `zaa_` `human_0`..`human_4` (third person), `humanfp` (first person arms), `humanlz` (riders); `zaf_` `human_0`, `humanfp`, `humanlz` |
| `inshell.lvl` | `human_0`..`human_4` again (menus) |
| `side/*.lvl` | hero and unit banks (`human_sabre`, `bdroid`, `sbdroid`, `grevious`, ...) and vehicle/prop banks |
| `tat/tat2.lvl` | none: Mos Eisley holds no animation, soldiers come from `ingame.lvl` + the side files |

`human_1`..`human_4` have no `zaf_` of their own; they use `human_0`'s
skeleton. The soldier models (`imp_inf_stormtrooper`, `rep_inf_ep3trooper`,
...) are in the side files with a `skel` whose node names hash to the
`human_0` joints.

## Layout

All ids inside `BIN_` read backwards (the munger wrote them as big-endian
integers): `SMNA` = ANMS, `MINA` = ANIM, `TNJA` = AJNT, `TADA` = ADAT,
`FFAZ` = ZAFF, `LEKS` = SKEL, `TNOJ` = JONT.

### `zaa_` (animation bank)

| Part | Content |
| --- | --- |
| `NAME` | bank name |
| `BIN_` + 0 | `"SMNA"`, u32 0 (no size: not a real chunk) |
| `BIN_` + 8 | u32 version (8), u32 track count (sum of every clip's bones), u32 `TADA` byte count, u32 clip count |
| `MINA` | per clip, 16 bytes: u32 flags, u32 0, u32 clip hash, u16 frames, u16 bones |
| `TNJA` | per clip, per bone, 48 bytes: u32 bone hash, u32 x4 rotation curve offsets (x, y, z, w), u32 x3 translation curve offsets (x, y, z), f32 x3 translation bias, f32 translation scale |
| `TADA` | curve bytes. Declared size = byte count rounded up to 4, and may run up to 3 bytes past the end of `BIN_`; read up to the header's count |

Curve (one channel, one value per frame), raw `i16` steps:

| Bytes | Meaning |
| --- | --- |
| `i16 v` | first frame |
| `0x80, u8 n` | hold the current value for n more frames |
| `0x81, i16 v` | next frame is v |
| any other byte `d` | next frame is current + `d` as `i8` |

Rotation component = step / 2047 (quaternion x, y, z, w). Translation =
bias + step * scale. Identical curves are stored once and shared by offset.

### `zaf_` (skeleton)

| Part | Content |
| --- | --- |
| `NAME` | bank name |
| `BIN_/FFAZ/SREV` | u32 version (8) |
| `BIN_/FFAZ/EZIS` | u32 x9; word 3 = joint count, the rest unknown |
| `BIN_/FFAZ/SLTM`, `STSJ`, `SNKS` | `LTAM`, `TESJ`, `NIKS` records: not decoded (look like collision/skin volumes) |
| `BIN_/FFAZ/LEKS` | `TNOJ` records, 44 bytes: u32 bone hash, f32 x4 rotation (x, y, z, w), f32 x3 translation, u32 parent / first child / next sibling hash (0 = none) |
| `BIN_/FFAZ/SYXP`, `SDHS` | empty in retail data |

## Conventions

- Hash: CRC-32, polynomial 0x04C11DB7 MSB first, init and final XOR
  `0xFFFFFFFF`, ASCII lowercased (`anim::zero_crc`). Not the FNV-1a of other
  chunks. `zero_crc("bone_root") = 0x16e27226`.
- Every track is the bone's full local transform relative to its parent
  (not a delta from the bind pose), in the engine's left-handed space, the
  same as a `skel` node: `anim::quat_to_transform` gives the
  `model::Transform` convention (`p' = R p + t`). `anim::quat_to_gltf` maps a
  quaternion to glTF space (X mirrored, as `model::gltf::to_gltf_space`).
- Root motion is on `DummyRoot`: `human_rifle_stand_runforward` moves it
  +4.01 m along +Z (forward) over the clip. `bone_root` bobs (up to 9 cm).
- Frame rate: 30 fps (assumed: no field holds it). It gives the run 6.7 m/s
  and a 0.6 s stride, which look right.
- Cycles end on a copy of their first pose, so a looping clip's period is
  `frame_count - 1` frames (`Clip::sample(t, true)` does this).

## Clip names

The data stores only hashes. Names were recovered by hashing candidates
(words from the game's own identifier strings) and keeping those that match
retail hashes, which shows one grammar:

`<family>[_<weapon>][_<posture>][_<action>][_full|_upper|_lower]`

e.g. `human_rifle_stand_runforward`, `human_rifle_crouch_reload_full`,
`human_rifle_stand_death_forward`, `humanfp_rifle_shoot`. `anim::names`
holds the word lists, `NameTable::standard` hashes every combination and
`ClipName::parse` splits a name into family / weapon / posture / action / part.

Soldier states in `human_0` (rifle): `stand` and `crouch` idles
(`idle_emote_full`, `idle_checkweapon_full`, `idle_lookaround_full`,
`idle_takeknee_lower`), `walkforward`, `walkbackward`, `runforward`,
`runbackward`, `turnleft`/`turnright`, `shoot_full`, `shoot_secondary*`,
`reload_full`, `hit{front,back,left,right}`, `death_{forward,backward,left,right}`,
`getup{back,front}`, `deadhero_full`; `standalert`/`crouchalert` variants.
`human_1`: `sprint_full`, `jump`, `fall`, `landsoft`, `landhard`,
`diveforward`, `jetpack_hover`, `thrown_*`. `human_2`: bazooka. `human_3`:
pistol and tool. `human_4`: melee (`attack1a`, `block_*`) and unnamed
clips. Bazooka/pistol clips often drive only 17 of the 26 bones.

## Verification

- `gctool anim` over every `.lvl` in the install: 32 files, 151 banks, 2016
  clips (637 unique hashes), 48951 tracks, 184 skeletons, 0 failures. In every
  bank the curves read by the tracks tile `TADA` exactly (0 bytes unread),
  each curve ending where the next begins: strong evidence for the
  codec. Every track's bone is a joint of the bank's (or family's) `zaf_`;
  `EZIS` word 3 equals the joint count in all 184.
- 134,609 of 134,645 decoded quaternions in `ingame.lvl` are unit length
  within 1%; the rest sit where the munger flipped a quaternion's sign
  mid-curve (|q| up to 1.24, one zero). Decoding normalizes, and a zero
  quaternion takes the previous frame's.
- The `zaf_` `human_0` bind pose equals the `XFRM` of `imp_inf_stormtrooper`'s
  `skel` (rotations within 0.005 through the standard quaternion matrix; the
  transposed matrix is off by up to 1.8), which fixes the quaternion
  convention.
- Names: 477 of the 637 unique clip hashes resolve with the grammar; all 41
  of `human_0`, all of `human_1`, `humanfp`, and all but one of `human_2` and
  `human_3`. No name resolves in a bank of another family. Unnamed: vehicle,
  prop and creature banks, 17 `human_4` clips, a few hero clips.
- Images: `gctool anim ingame.lvl --pose imp_inf_stormtrooper
  human_rifle_stand_runforward 8x --skel-from side/imp.lvl` (and
  `rep_inf_ep3trooper` from `side/rep.lvl`): the legs alternate (left leg
  forward at frame 13, right at frame 3), the arms hold a rifle, frame 18
  repeats frame 0. The idle sways slightly; `death_forward` falls forward
  onto the ground.

## Unknown

- `MINA` flags (soldier locomotion cycles 5, deaths 0x4004, most one-shots 4
  or 0; vehicle banks use high bits) and the always-zero second word.
- `EZIS` words other than 3; `SLTM`/`STSJ`/`SNKS` contents.
- How the engine blends `_upper`/`_lower` clips and the 17-bone clips with
  the rest of the body (presumably upper-body overlays on a full-body base).
- Names of 160 clip hashes and of six `human_0` joints.
