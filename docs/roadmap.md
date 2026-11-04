# Roadmap

The core of the project is the battles: our own first-person shooter with good
gunplay and good bot AI, played on the original maps, with Galactic Conquest
around it. A first playable battle (Mos Eisley, infantry, bots playing Conquest)
is about 6 to 8 weeks away. A strong version on all Galactic Conquest maps, with
vehicles and space battles, is 6 to 12 months of part-time work.

Estimates are calendar time for working sessions like the first ones plus your
own play-testing. Gunplay feel and AI quality need many play-test rounds, so the
shooter estimates are the least certain.

Decided 2026-11-02: first-person only; a fully modern shooter (aim down sights,
recoil patterns, sprint, slide) themed by the original data; the first slice is
one map with infantry only.

| Milestone | What you get | Estimate | Status |
| --- | --- | --- | --- |
| M0 Importers | Read textures, models and Lua scripts from your install; `gctool` CLI | 1 day | Done 2026-11-02 |
| M1 Rules engine | The full GC turn loop with the original AI, playable in a terminal | 1 to 2 weeks | Done 2026-11-02 |
| S0 Battle data | Terrain, world, collision, navigation graph, unit and weapon stats, animations, mission setup | 1 to 2 weeks | Done 2026-11-02 |
| S1 Shooter core | Walk Mos Eisley in first person: movement, collision, one rifle with modern gunplay, targets | 2 to 3 weeks | Built 2026-11-03; tuning in play-tests |
| S2 Bots and Conquest | Bots that navigate, fight, take cover and capture command posts; spawning, tickets, win and loss | 3 to 4 weeks | Playable 2026-11-04; tuning in play-tests |
| S3 Playable battle | 4 classes and their weapons, animated soldiers, HUD, sound, the result fed back into GC | 2 to 3 weeks | |
| M2 Galaxy map | 3D galaxy map with the game's planets and ships, menus for buying and moving | 2 to 3 weeks | First version 2026-11-02 |
| S4 More maps | Every GC ground map, one at a time | 4 to 8 weeks | |
| S5 Vehicles and space | Ground vehicles, then space battles | 2 to 4 months | |
| M4 HD textures | Upscaled textures from the export manifest | 1 to 2 weeks | |
| M5 Polish | Localized text, music, settings, packaged build | 2 to 4 weeks | |

The old M3 (launching the original `BattlefrontII.exe` for each battle) is
dropped. Auto-resolve stays as the fallback for battles not yet playable.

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

## S0 Battle data (done)

Importers for what a battle needs, verified on Mos Eisley (`tat/tat2.lvl`) and the
unit sides (`side/*.lvl`):

- Terrain (`tern`): heights, texture layers and blend weights, cut-outs.
- World (`wrld`): placed objects, capture regions, barriers, spawn paths, and the
  AI navigation graph (`plan`).
- Collision (`coll`, `prim`): meshes and primitive shapes per model.
- Unit, weapon and ordnance stats (the munged ODF properties).
- Soldier animations (`zaa_`, `zaf_`).
- Mission setup: run `tat2g_con` in the Lua VM to get teams, classes,
  reinforcements and command posts.

Results on Mos Eisley: the terrain is flat (all relief comes from building
collision); 6 command posts with spawn paths; an AI graph of 200 hubs and 249
cover hints; the Empire rifle fires 6 shots/s for 60 damage; soldier animations
decode with root motion; the mission gives 28 units and 150 tickets per side.
Every importer runs over the whole install with 0 failures. Format notes are in
`docs/formats/`.

## S1 Shooter core (built, tuning left)

Goal: walk Mos Eisley in first person with one rifle that feels modern, and
targets to shoot. Run it with `cargo run --release -p battle` (see the README's
"Battle" section).

Done (2026-11-03):

- Bevy app with avian physics. A kinematic first-person controller: Source-style
  acceleration and friction, sprint, crouch, slide, coyote time and jump
  buffering, mantling onto ledges up to chest height, stairs and slopes.
- Mos Eisley from the install: every model with its textures, the terrain with its
  blended layers, the sky and the map's own lights; every collider as a static
  collider (soldier and ordnance layers kept apart).
- One rifle (the E-11 with the Imperial rifleman's original numbers): swept
  600 m/s bolts, aim down sights, a deterministic recoil pattern, bloom and
  first-shot accuracy, zoned damage, hit and kill markers, muzzle flash, impact
  sparks and scorch marks, synthesized sounds.
- The game's own first-person arms and rifle, animated by the original clips,
  with procedural sprint, air and landing poses.
- Rebel riflemen as targets: animated by the original clips, hit through capsules
  fitted to their skeleton, standing, strafing, patrolling the AI graph, and
  shooting back at the posts.
- Every feel number in a hot-reloaded tuning file; script and screenshot modes for
  reproducible checks; a frame-rate benchmark (about 180 fps at 1600x900 on an
  RTX 3050 Laptop GPU; the map loads in under 0.3 s).
- Review fixes: the terrain collider matches the drawn ground, spawns face the way
  the game's spawn paths point, the rifle stays on screen through jumps and
  landings, reload cancels a sprint, losing focus frees the mouse, no extra speed
  from running along walls.

Left:

- Play-testing and tuning by hand: time to kill, hip and ADS spread, the shot
  kick, jump height, the sight picture (a see-through scope or a reticle), the
  framing of the first-person arms (the cut sleeve shows at the bottom left).
- A visible reload (the original clip lowers the rifle out of view).
- Darker interiors than the original's baked light.
- Not yet compared with the original game: the sun direction and spawn facing.

## S2 Bots and Conquest

The design is `docs/design/s2-bots.md`. Goal: a full Conquest match on Mos
Eisley, 28 v 28 with 150 tickets a side, bots on both teams and the player
with the Empire, plus a headless simulator that measures the AI.

Done (2026-11-03): the design and the shared skeleton.

- New crates: `battle-sim` (the pure, deterministic match: S1's movement,
  rifle, bolts and hitboxes moved there unchanged, a BVH collision world
  that matches the brute-force one on the arena and on tat2, soldiers,
  setup, classes, Conquest state, events, history, and `MatchView`, which
  keeps enemy positions away from everything but bot perception),
  `battle-nav` (the navigation API, graph-only for now), `battle-ai` (the
  bot API, the difficulty tables and a test that only perception reads
  enemy positions) and `battle-lab` (headless matches: `battle-lab run`).
- The shooter plays exactly as before; it accepts `--units`, `--tickets`,
  `--difficulty` and `--seed` for the Conquest match to come.

Done (2026-11-04): the four modules, merged and wired into one match.
`cargo run --release -p battle` plays Conquest on Mos Eisley: the spawn
screen, you as an Imperial rifleman with 27 Imperial bots against 28
Rebel bots, 150 tickets a side (`--units`, `--tickets`, `--difficulty`,
`--seed` override them), the HUD (tickets, posts with capture rings, the
game's own minimap, kill feed, friendly markers) and the end screen.

- `battle-sim`: the whole match step: rifles and 600 m/s bolts against
  skeleton hitboxes, damage, deaths, respawns, soft separation between
  soldiers, the original Conquest rules (capture by presence, contested
  posts, bleed, the defeat timer), events, deterministic for a seed on
  any thread count.
- `battle-nav`: a 0.5 m navgrid built from the collision world (cached
  in `out/nav`), the original AI graph as a corridor graph with
  auto-nodes, grid A* with smoothing, a path follower with stuck stages,
  cover points from the geometry and the 249 Cover hints.
- `battle-ai`: perception (view cone, line of sight, hearing, memory,
  callouts), reaction times, aim as an error process over a spring hand
  that fights the rifle's real recoil, bursts, ADS, strafing, cover use
  (peek, fire, duck), retreat, flanking, squads with leaders, a team
  commander, four difficulties; only perception reads enemy positions.
- `battle-lab`: headless matches (`run`), timelines (`trace`), duels,
  navigation soaks, baselines. A spectated seed in the app replays the
  lab's match exactly.

Measured (`battle-lab run`, Mos Eisley, 28 v 28, 150 tickets):

| Matches | Length (median, range) | Wins Empire / Rebels | K/D Empire | Accuracy Empire / Rebels | Captures per match | Stuck give-ups / warps per match |
| --- | --- | --- | --- | --- | --- | --- |
| 20 normal | 9.6 min (6.0 to 16.4) | 5 / 15 | 1.09 | 13.2% / 10.3% | 4 | 0.95 / 0.3 |
| 5 easy | 8.5 min (8.0 to 11.8) | 3 / 2 | 0.98 | 11.8% / 9.0% | 5 | 0.4 / 0.2 |
| 5 hard | 8.6 min (6.8 to 16.0) | 2 / 3 | 1.00 | 13.6% / 10.9% | 3 | 0.2 / 0 |
| 5 elite | 12.2 min (5.6 to 14.3) | 5 / 0 | 1.18 | 14.9% / 11.2% | 2 | 1.2 / 0.4 |
| 5 hard Empire v easy Rebels | 5.5 min (4.3 to 8.0) | 5 / 0 | 7.08 | 19.4% / 7.1% | 3 | 1.4 / 0.6 |

Every match ended on tickets. Within 15 m the bots hit 19% (easy), 29%
(normal), 41% (hard) and 53% (elite) of their shots; reaction (spotting
to first shot) is 0.73, 0.55, 0.42 and 0.31 s; first contact comes about
9 s in. A full match runs 6 to 7 times faster than real time on one
core. The app runs at 228 fps on average with all 56 soldiers on the
field (1% low 145; `--bench 20` at 1600x900 on the RTX 3050 laptop); the
map loads in 0.27 s and the navigation in 8 ms from its cache (0.4 s to
build it the first time).

Left:

- Play-testing and tuning: the Rebels win three normal matches in four
  (they hold more posts, so the Empire bleeds while out-killing them);
  accuracy over all shots is below the design's hope (15 to 40%) because
  bots fire much at range and at targets ducking away; posts change hands
  about four times a match.
- Bots briefly stuck in crowds (stage 1 and 2 recoveries, about 40 per
  match-minute over all 56 soldiers) are common; real give-ups are about
  one per match and end in a hidden warp.
- The sight picture of the scoped E-11 when aiming (the lens covers the
  aim point), a player squad, grenades (S3).

## S3 Playable battle

- Classes and weapons from the original data: rifleman, rocketeer, sniper,
  engineer; grenades.
- Soldiers animated with the original animations.
- HUD, minimap, kill feed, sound.
- Battle setup from GC (planet, sides, units bought, bonus played) and the
  winner sent back with `ResolveBattle`.

## M2 Galaxy map client (first version)

- `gc-scene` loads `gal/gal1.lvl`: 40 nodes, 26 models, 47 textures, planet spin
  animations, in about 50 ms.
- `gc-map` (Bevy 0.20, egui) draws the real galaxy with lanes, owners and fleets,
  and plays a full game with menus for buying, moving and battles.
- Known issues: planets are too small to see in the overview (they need a
  scale-up or icons); a black disc near the centre (an untextured prop, probably
  the Death Star); effects such as system halos are not loaded.

## M4 HD textures

- `manifest.csv` lists every texture with its source level and a content hash.
- You run an upscaler of your choice over `out/textures` into an override folder.
- The galaxy map client loads overrides by name.
- HD textures inside the original battles would need re-packing into `.lvl` files with the official mod tools. That is a separate, optional step.

## M5 Polish

- Localized text from `Locl` chunks in `core.lvl`.
- Sound and music from the `sound/` levels; this format has not been explored yet.
- Settings, controller support and a packaged build that finds the install on its own.
