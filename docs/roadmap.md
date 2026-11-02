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
| M1 Rules engine (`gc-core`) | The full GC turn loop, played headless in a terminal, with auto-resolved battles | 1 to 2 weeks | Next |
| M2 Galaxy map client | 3D galaxy map using the game's own planet and ship models, with menus for buying and moving | 2 to 3 weeks | |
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

## M1 Rules engine

Build a `gc-core` crate that plays the game without graphics.

- Load planets, lanes, missions, costs and starting setups from the script tables at runtime, not hard-coded.
- Turns, credits, unit and bonus purchases, fleet building and movement, battle setup, results, victory rules.
- Port the AI weights from `ifs_freeform_ai`.
- Auto-resolve battles with a simple model until M3 exists.
- Save and load games.
- A terminal front end so the rules can be played and tested before any graphics.
- Tests that replay rule facts from `gc-rules.md`.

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
