# galactic-conquest-rs

A Rust remake of the Galactic Conquest mode from Star Wars Battlefront II (2005).
It reads its art, models and rules from your own installed copy of the game.
No game files are included in this repository, and none may be committed.

## Layout

| Crate | What it does |
| --- | --- |
| `crates/ucfb` | Zero-copy reader for UCFB, the chunk format of every munged `.lvl` file |
| `crates/swbf-assets` | Decoders for textures (`tex_`), models (`modl`) and Lua 5.0 scripts (`scr_`) |
| `crates/gctool` | CLI to inspect and extract assets from your install |

## Using gctool

`textures`, `scripts` and `models` take a `.lvl` file or a folder of them. Without
one they read the whole `GameData/data/_lvl_pc` folder of your install, found
through `SWBF2_DIR` (the folder that holds `GameData`) or else the default Steam
location. `tree` and `stats` always need a file. Extracted files go under `out/`,
which git ignores. A command exits with an error if any file or asset failed;
the failures are listed at the end of its report.

```bash
cargo run --release -p gctool -- textures        # every texture in the install
cargo run -p gctool -- tree "<install>/GameData/data/_lvl_pc/gal/gal1.lvl" --depth 3
cargo run -p gctool -- textures "<install>/GameData/data/_lvl_pc/gal/gal1.lvl"
cargo run -p gctool -- scripts "<install>/GameData/data/_lvl_pc/shell.lvl" --filter freeform
cargo run -p gctool -- models "<install>/GameData/data/_lvl_pc/gal/gal1.lvl"
```

## Format notes

- Files are UCFB: a chunk is a 4-byte id, a `u32` size and a payload, padded to 4 bytes.
- `lvl_` sub-levels start with an 8-byte header: the FNV-1a hash of the name, then a size.
- The name hash ORs each byte with `0x20` before hashing (so `_` hashes as `0x7f`).
  This was checked against the sub-level names in `mission.lvl`.
- Scripts are Lua 5.0 bytecode with 32-bit float numbers.
- Galactic Conquest itself is the `ifs_freeform_*` scripts in `shell.lvl`; the galaxy
  map art is `gal/gal1.lvl`.
