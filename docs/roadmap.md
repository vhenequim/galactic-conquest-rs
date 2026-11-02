# Roadmap

A playable Galactic Conquest strategy layer with auto-resolved battles is about
3 to 5 weeks away. The full version, with real battles in the original game and
HD textures, is about 2 to 3 months of part-time work. The biggest unknown is the
battle bridge (M3).

Estimates assume working sessions like the first one plus your own play-testing.
They are calendar time, not effort.

| Milestone | What you get | Estimate | Status |
| --- | --- | --- | --- |
| M0 Importers | Read textures, models and Lua scripts from your install; `gctool` CLI | 1 day | Done 2026-11-02 |
| M1 Rules engine (`gc-core`) | The full GC turn loop, played headless in a terminal, with auto-resolved battles | 1 to 2 weeks | Done 2026-11-02 |
| M2 Galaxy map client | 3D galaxy map using the game's own planet and ship models, with menus for buying and moving | 2 to 3 weeks | Next |
| M3 Battle bridge | Each battle runs in the original `BattlefrontII.exe` and its result comes back | 1 to 3 weeks | Highest risk |
| M4 HD textures | Upscaled textures from the export manifest, loaded in place of the originals | 1 to 2 weeks | |
| M5 Polish | Localized text, sound and music, settings, a packaged build | 2 to 4 weeks | |

## M0 Importers (done)

- `ucfb`: the chunk reader for every `.lvl` file.
- Textures: all 9 stored formats decode. 4,073 textures, 0 failures. Writes PNG plus `manifest.csv`.
- Scripts: a full Lua 5.0 parser and disassembler. 287 scripts, 0 failures.
  The game's build indexes constants from 128, not stock Lua's 250.
- Models: geometry, materials and skeletons, exported to glTF. 4,122 models, 0 failures.
- `docs/gc-rules.md`: the GC rules, read from the `ifs_freeform_*` bytecode.

## M1 Rules engine (done)

- `gc-data` loads the rules by running the original setup scripts in a small Lua 5.0
  interpreter. A test checks the loaded rules against a fixture transcribed by hand
  from `docs/gc-rules.md`; they match field for field.
- `gc-core` plays the game: scenarios and custom games, purchases, fleets, battles,
  the original victory rules (including the quirks), seeded randomness, and saves
  that continue exactly.
- `gc_core::ai` is a port of the original `ifs_freeform_ai`. It beats a random
  player in 198 of 200 games. 500 AI-vs-AI games all finish.
- `gc` (crate `gc-cli`) is the terminal client.
- Auto-resolve is not in the original game. It is a simple model in
  `gc_core::autoresolve`, close to a coin flip, so AI-vs-AI games run long
  (median 442 half-turns). Tune it once there is a graphical client to play with.

## M2 Galaxy map client

- Bevy app that reads `gal/gal1.lvl` directly. It does not depend on the `out/` exports.
- Planet positions come from the `wrld` instances in `gal1.lvl`.
- Orbit camera, planet and fleet selection, lanes drawn between planets.
- Screens for buying units, bonuses and fleets, and for the battle summary.

## M3 Battle bridge (highest risk)

The original game has no documented way to start a single mission from outside and report who won.

- First, find how the shell starts a mission (the `ifs_freeform_battle*` scripts) and what it reads back (`ApplyBattleResult`).
- Then pick a bridge: launch arguments, a save file, or a small mod script.
- The auto-resolve from M1 stays as the fallback, so the game is playable even if this fails.

## M4 HD textures

- `manifest.csv` lists every texture with its source level and a content hash.
- You run an upscaler of your choice over `out/textures` into an override folder.
- The galaxy map client loads overrides by name.
- HD textures inside the original battles would need re-packing into `.lvl` files with the official mod tools. That is a separate, optional step.

## M5 Polish

- Localized text from `Locl` chunks in `core.lvl`.
- Sound and music from the `sound/` levels; this format has not been explored yet.
- Settings, controller support and a packaged build that finds the install on its own.
