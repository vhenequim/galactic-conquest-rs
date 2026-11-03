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
| `crates/gc-cli` | `gc`, a terminal client to play Galactic Conquest |
| `crates/gc-map` | `gc-map`, the 3D galaxy map client (Bevy) |

## Playing

`gc` plays Galactic Conquest in a terminal, with the rules read from your
install (`SWBF2_DIR`, or the default Steam location; it tells you if it cannot
find the game). Battles are not played out yet: you report who won, or let the
engine's auto-resolve decide.

```bash
cargo run --release -p gc-cli                     # menu: pick a scenario or load a save
cargo run --release -p gc-cli -- new --scenario rep            # Republic vs the AI
cargo run --release -p gc-cli -- new --era gcw --layout fixed --victory turns:10
cargo run --release -p gc-cli -- new --scenario cw --hotseat   # two players, one keyboard
cargo run --release -p gc-cli -- new --era cw --victory turns:5 --ai-vs-ai --seed 1
cargo run --release -p gc-cli -- load my.json                  # continue a saved game
```

- Scenarios: `rep`, `cis`, `all`, `imp` (you play that side against the AI) and
  the hot-seat `cw`, `gcw`. Any of `--era cw|gcw`, `--layout random|fixed` and
  `--victory planets|turns:N|credits:N` makes a custom game instead (you are
  team 1). `gc new` alone starts `rep`.
- `--hotseat` makes both teams human, `--ai-vs-ai` both AI (the game plays
  itself and stops after 200 half-turns without a winner; `--max-turns`
  changes that). `--auto-battles` auto-resolves your battles without asking.
- `--seed N` makes a game reproducible; the seed of every new game is printed.
- `--script FILE` reads the commands from a file (one per line, `#` starts a
  comment); commands can also be piped to stdin. `--strict` stops with an error
  at the first refused command, which suits tests.
- Colours are on in a terminal; `--no-color` or `NO_COLOR` turns them off.
- `--rules FILE` plays with rules exported by `gctool rules` instead of the
  install.

After every change the board shows the turn and the side to act, credits, the
victory rule's progress, every planet (owner, fleet, and the credits it pays:
`Vic`/`Def` for winning or losing a ground battle there, `Turn` as income per
battle), fleets in deep space, units, bonus card slots, the last battles and
where the selected fleet can go. Type `help` in the game for the commands:

| Command | What it does |
| --- | --- |
| `units`, `buy <unit>` | List unit classes; buy one for the rest of the game |
| `bonuses`, `slot <bonus> <n>` | List bonus cards and their mission weights; put one in slot `n` (1-3) |
| `research <bonus>` | Research a card, when the rules do not start them researched |
| `fleets`, `build <planet>` | List fleets and the next fleet's price; build a fleet |
| `select <node>`, `move [<from>] <to>` | Show a fleet's lanes; move a fleet one lane (one move per turn) |
| `undo`, `end` | Take back this turn's move; end the turn |
| `fight`, `play <n>`, `skip` | Start a pending battle; play or skip a bonus card |
| `auto`, `win`, `lose`, `winner <team>` | Decide the battle: auto-resolve, or report the result |
| `map`, `log [n]`, `status` | Lanes of every node; event history; redraw the board |
| `save <file>`, `quit` | Save the game (JSON); leave without saving |

A save is the engine's game state as JSON, random number generator included,
so a loaded game continues exactly as it would have. The event log and battle
list start empty after loading.

Planet and node names can be shortened to any unambiguous prefix (`move kam
tat`, `build naboo`, `slot lead 1`). `win` and `lose` are from the side of the
human in the battle (the attacker when both are human). AI turns run by
themselves and each AI action is printed. English planet and side names are
built into the client for display only; the game data uses ids such as `tat`.

## Galaxy map

`gc-map` plays the same game on a 3D galaxy map. It reads the rules from your
install like `gc`, and the planets, ships and sky from `gal/gal1.lvl`. When the
galaxy scene cannot be loaded, it draws the planets as spheres and the game
stays playable. Saves are the same JSON files as `gc`'s, so either client
continues the other's games. The first build of Bevy takes several minutes;
use `--release`, the debug build is slow to render.

```bash
cargo run --release -p gc-map                          # new game screen
cargo run --release -p gc-map -- --scenario imp --seed 7
cargo run --release -p gc-map -- --load my.json
```

- Mouse: left-drag rotates, right-drag pans, the wheel zooms, a double-click
  focuses a planet. Click one of your fleets to select it: the lanes it may
  take light up (green: a move, red: a battle); click the far end to move.
- Keys: `WASD` pan, `Q`/`E` turn, `P` purchase window, `L` log, `F` focus the
  selection, `Home` overview, `Space` skips the AI's turn, `Esc` menu (save,
  load, new game, quit).
- The planet panel (hover or click a planet) shows its owner, values, fleets
  and lanes, and builds a fleet on your own planet. The battle dialog offers
  the bonus cards with their weights for the mission, then auto-resolve or
  reporting the result of a battle you played in Battlefront II.

Verification mode renders the map, saves a PNG and exits. It starts the `rep`
scenario with seed 1 unless told otherwise; `--frames` (default 300) gives the
renderer time to compile its pipelines.

```bash
cargo run --release -p gc-map -- --screenshot out/overview.png
cargo run --release -p gc-map -- --screenshot out/tat.png --focus tat --ui
cargo run --release -p gc-map -- --screenshot out/menu.png --menu
cargo run --release -p gc-map -- --load out/battle.json --screenshot out/battle.png --ui --purchase
```

## Battle

`battle` (crate `crates/battle`) is the first-person shooter: Mos Eisley
(`tat2g_con`) read from your install, modern movement, one rifle with modern
gunplay, and animated rebel soldiers to shoot. `--arena` plays a test arena
instead, which needs no game files; so does a run that cannot find the
install (it says so and falls back to the arena).

To play Mos Eisley, build in release mode and run the binary from the
repository root. The install is found the same way as everywhere else (the
`SWBF2_DIR` variable or the default Steam folder) and is only read. Click in
the window to capture the mouse.

```bash
cargo run --release -p battle                       # Mos Eisley (click to capture the mouse)
cargo run --release -p battle -- --arena            # the test arena
cargo run --release -p battle -- --mission tat2g_con --lvl-dir "<install>/GameData/data/_lvl_pc"
cargo run --release -p battle -- --debug --tick-hz 240
cargo run --release -p battle -- --tuning my.ron   # another tuning file
cargo run --release -p battle -- --bench 20        # frame rates over 20 s, then exit
```

- Controls:

  | Input | Action |
  | --- | --- |
  | `W` `A` `S` `D` | Move |
  | Mouse | Look (raw counts, no smoothing) |
  | Left button | Fire (the first click only captures the mouse) |
  | Right button | Aim down sights (hold) |
  | `Shift` | Sprint (hold; firing, aiming or reloading stops it) |
  | `Ctrl` or `C` | Crouch; slide when pressed while running fast |
  | `Space` | Jump; hold forward to mantle a ledge up to chest height |
  | `Alt` | Walk |
  | `R` | Reload |
  | `K` | Respawn at the next spawn (also skips the wait after dying) |
  | `F3` | Debug overlay |
  | `F7` | V-sync on or off (kept when the tuning file reloads) |
  | `Esc` | Free the mouse (so does switching to another window) |
- The map: every placed model with its textures (alpha-tested, blended and
  glowing parts as the model asks), the terrain with its texture layers
  blended by the per-vertex weights, a detail texture and the baked light,
  the sky dome and the Star Destroyers crossing the sky around the camera.
  The lights come from the map's own light data: the sun (with shadows), the
  sand's upward bounce light and the global ambient. A light desert haze is
  added (the original has no fog on tat2).
- Collision: every collider of the map (meshes, boxes, balls, cylinders and
  the terrain heightfield) as avian static colliders. Colliders that stop
  soldiers stop the player; those that stop ordnance stop bolts; the
  invisible `com_inv_col` walls stop the player and let bolts through.
  Building meshes are open shells: they block from both faces.
- You play an Imperial rifleman (`imp_inf_rifleman`): you start at an Empire
  command post spawn, facing the way its spawn path points, and every
  respawn takes the next one. Death regions and
  falling under the map kill you. The rifle's rate, clip, reload and damage,
  your health, run and strafe speed, jump and eye heights come from the
  class's original data (`map: (unit_stats: true)` in the tuning file);
  sprint, ADS, spread, recoil and the 600 m/s bolts stay modern choices.
- The first-person arms and E-11 are the game's own models, animated by the
  original first-person clips (idle, run, reload, the shot kick) with
  procedural sprint, air and landing poses (the original jump and landing
  clips swing the rifle off the screen, so they are not played). Aiming down sights lines the eye up over the top of
  the scope (`viewmodel` in the tuning file: the rifle has no sight
  hardpoint). The muzzle flash sits at the rifle's `hp_fire`.
- Targets are rebel riflemen (`all_inf_rifleman`) animated by the original
  third-person clips, hit through capsules fitted to their skeleton (head x2,
  torso x1, limbs x0.75): at every rebel command post one shoots back, one
  stands guard and one strafes; three more stand, strafe and walk in sight
  of your spawn; six patrol the AI graph, walking or running. They play hit
  reactions and death clips, and come back at their post 3 s after dying.
- Every feel number lives in `crates/battle/assets/tuning.ron`: mouse
  sensitivity in cm/360 and DPI, field of view (vertical, 59 = 90 horizontal
  at 16:9), speeds, acceleration and friction, jump, slide, mantle, the
  rifle's rate, spread, recoil pattern, reload and ADS times, bolt speed and
  look, damage by zone, HUD timings, volume, the first-person sight. Save the
  file while the game runs and it reloads; a broken file keeps the last good
  tuning and shows the error at the top of the screen. Values left out keep
  their defaults.
- The simulation steps at 120 Hz and everything drawn is interpolated
  between steps. Sounds are synthesized placeholders (`--mute` silences
  them).

Verification runs render with a fixed 1/60 s per frame after a warm-up (at
least 6 s of wall-clock time on a map, while its pipelines compile), so they
are reproducible, and write screenshots under `out/battle/`.
`--screenshot FILE` captures the spawn view; `--script FILE` plays timed
actions (one per line: `time action args`, `#` comments) and can take many
screenshots. Actions: `tp x y z yaw pitch`, `move forward right`,
`look right up [seconds]`, `lookat yaw pitch`, `fire|ads|sprint|crouch|walk|jump on|off`,
`press jump|crouch|reload|respawn`, `shot FILE`, `debug on|off`,
`god on|off` (no lasting damage), `slowmo FRACTION` (simulated time per
frame, for screenshots of fast bolts), `quit`. Map positions are scene space
(metres, yaw 0 looks along -Z).

```bash
cargo run --release -p battle -- --screenshot out/battle/spawn.png
cargo run --release -p battle -- --script crates/battle/scripts/mos_eisley.txt --mute
cargo run --release -p battle -- --arena --script crates/battle/scripts/showcase.txt --mute
cargo run --release -p battle -- --arena --script crates/battle/scripts/movement.txt --mute
```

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
