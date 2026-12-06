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

Decided 2026-11-04: the game's focus moves from the Galactic Civil War
(Empire against Rebels) to the Clone Wars (Republic against the CIS). You
play a clone trooper on Mos Eisley (`tat2c_con`) against B1 and B2 droids;
the GCW stays as a second era behind a flag. See "Clone Wars" below and
`docs/design/clone-wars.md`.

| Milestone | What you get | Estimate | Status |
| --- | --- | --- | --- |
| M0 Importers | Read textures, models and Lua scripts from your install; `gctool` CLI | 1 day | Done 2026-11-02 |
| M1 Rules engine | The full GC turn loop with the original AI, playable in a terminal | 1 to 2 weeks | Done 2026-11-02 |
| S0 Battle data | Terrain, world, collision, navigation graph, unit and weapon stats, animations, mission setup | 1 to 2 weeks | Done 2026-11-02 |
| S1 Shooter core | Walk Mos Eisley in first person: movement, collision, one rifle with modern gunplay, targets | 2 to 3 weeks | Built 2026-11-03; tuning in play-tests |
| S2 Bots and Conquest | Bots that navigate, fight, take cover and capture command posts; spawning, tickets, win and loss | 3 to 4 weeks | Playable 2026-11-04; tuning in play-tests |
| S2.5 Tactical pass | Crisp, lethal gunplay with fair faction rifles; bots that react to fire; downed and revive; lean; careful bot movement (T1, T2, R1, T3 to T5; T6 to T8 alongside S3) | 7 to 10 weeks | T1 and T2 built 2026-11-04; R1a built and reviewed 2026-11-04 |
| CW Clone Wars | Republic clones against CIS droids by default: B1 and B2 droids, asymmetric rifles, revive against repair, droid doctrine; GCW behind `--era gcw` (CW1a, CW1b, CW2a, CW2b, interleaved with S2.5) | 6 to 7 weeks | Decided 2026-11-04; spec written |
| S3 Playable battle | Starts from the medic (T6): rifleman and engineer-medic, then sniper, rocketeer and officer; animated soldiers, HUD, sound, the result fed back into GC | 2 to 3 weeks | |
| M2 Galaxy map | 3D galaxy map with the game's planets and ships, menus for buying and moving | 2 to 3 weeks | First version 2026-11-02 |
| S4 More maps | Every GC ground map, one at a time, starting with Geonosis (`geo1c_con`) | 4 to 8 weeks | |
| S5 Vehicles and space | Ground vehicles (starting on Geonosis), then space battles | 2 to 4 months | |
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
  sparks and scorch marks, synthesized sounds (the game's own since the
  sound pass, below).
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

Review fixes (2026-11-04, `docs/design/s2-bots.md` section 12): three
reviews (code, AI, playing it) found bots hiding in the take-cover goal
60% of the time, firing 9% of their shots into the wall in front of them,
peeking at walls, sometimes trapped for minutes, and remembering enemies
already dead; and a HUD that never said you were capturing. Fixed: cover
only for a threat within 40 m that shoots at the squad or sees it, lines
of fire checked before shooting, peeks only to a side that sees the
threat, trapped bots warp or walk out, dead enemies forgotten, a commander
that defends posts under capture and attacks the front line; on the HUD
post markers in the world, a capture bar, the crosshair coloured over
enemies and friends, who killed you, bleed and defeat warnings in words,
posts numbered 1 to 6 everywhere, sound stingers for post changes.

Measured (`battle-lab run`, Mos Eisley, 28 v 28, 150 tickets, before and
after the review fixes, the same seeds):

| Matches | Length (median, range) | Wins Empire / Rebels | K/D Empire | Accuracy Empire / Rebels | Within 15 m | Captures per match | Take cover / objective (share of time) | Wall shots per match |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 40 normal, before | 9.6 min (6.0 to 16.4) | 14 / 26 | 1.09 | 13.2% / 10.3% | 29% | 4 | 60% / 30% | 1,325 |
| 40 normal, after | 6.3 min (4.7 to 8.1) | 18 / 22 | 1.01 | 20.1% / 15.8% | 29% | 5 | 25% / 62% | 9 |
| 10 easy, after | 6.6 min (4.8 to 9.3) | 5 / 5 | 0.94 | 15.6% / 12.9% | 20% | 6 | 24% / 59% | 10 |
| 10 hard, after | 5.7 min (4.4 to 6.7) | 4 / 6 | 1.14 | 23.3% / 18.1% | 41% | 2 | 25% / 64% | 8 |
| 10 elite, after | 4.7 min (3.3 to 5.4) | 5 / 5 | 1.01 | 28.7% / 21.6% | 55% | 3 | 23% / 66% | 6 |
| 5 hard Empire v easy Rebels, after | 3.1 min (2.9 to 4.4) | 5 / 0 | 5.88 | 28.2% / 12.7% | 33% | 3 | 18% / 66% | 4 |

Before the fixes elite bots fired 1,451 shots per match from 80 m and
beyond (now 51) and the Empire won 9 of 10 elite matches; one trapped bot
could fail over 12,000 path searches in a match (now at most 12 by one
bot); the omniscience audit flagged a median of 1 shot per match (now 0,
at most 2). Every match ended (one on posts, the rest on tickets).
Reaction from spotting to the first shot is 0.77, 0.61, 0.46 and 0.33 s
from easy to elite; first contact comes about 9 s in. A full match runs
3.5 times faster than real time with 18 matches at once (about 9 times on
one free core). The app runs at 213 fps on average over 120 s of a normal
match with all 56 soldiers (1% low 165, worst frame 9 ms; before 200, 121
and 43 ms) and 199 fps at elite (1% low 147, worst 30 ms; before 188, 114
and 94 ms), `--bench 120 --seed 3` at 1600x900 on the RTX 3050 laptop.

Left:

- Play-testing by hand: nothing of S2 has been played with a mouse and
  keyboard yet; every check so far is scripted or headless.
- Pace: with bots fighting for the posts instead of hiding, a normal match
  takes about 6 minutes and an elite one under 5 (about 200 deaths).
  Decided 2026-11-04 (S2.5): matches get longer through revives, spawn
  waves and careful bots, never through more tickets.
- Hit volumes: the capsules followed the models (the stormtrooper's
  helmet a larger target, the rebel's pack counted as chest). Equalized in
  S2.5 T2.
- Squads still spread over 30 m or more and walk in single file on the
  corridor graph; crouching makes no measured difference to the bots' hit
  rate; the first-person rifle is lit by the
  world's point lights unless they fade near the camera (a Bevy render
  layer limit, worked around).
- The sight picture of the scoped E-11 when aiming (the lens covers the
  area under the aim point), a player squad, grenades (S3).

## S2.5 Tactical pass

The design is `docs/design/tactical-brainstorm.md`, written after the S2
play-test (the blasters spread too much from the first shot; make it more
tactical without losing good gunplay), with your decisions of 2026-11-04
in its section 8: Insurgency-like lethality, a CS-strong moving penalty,
equal hitboxes, the factions' rifles like CS2's M4 and AK, headshots that
kill outright, revives by anyone (slow) and medics (fast), spawn waves,
and longer matches from those systems, never from more tickets. Each step
is playable on its own and measured in the lab before the next. Since
the same day's switch to the Clone Wars, the faction rifles are the DC-15A
and the E-5, and the CW steps sit between the T steps below.

| Step | Contents | Status |
| --- | --- | --- |
| T1 Crisp blasters | Centre-weighted cone, reliable first shot, bloom that recovers between shots, stop to shoot, sight kick that matches the recoil, bot bursts and pauses | Built 2026-11-04 |
| T2 Lethal and fair | 160 HP riflemen, each faction's rifle in tuning, equal hitboxes, hit flinch, suppression on the player, A280 head aim | Built 2026-11-04 |
| R1 Reactive bots | Bots move to cover at the first hit instead of standing to trade shots, allies react to a friend being hit or killed, faster callouts, peeks, investigate and push, visible callouts and flinches (`docs/design/reactive-bots.md`) | R1a built 2026-11-04, review fixes the same day (measured in `docs/design/s2-bots.md` sections 14 to 14.2: first visible move after a hit 1.54 -> 0.34 s, hidden by 2 s 18 -> 45%, allies responding within 1.5 s 27 -> 69%, captures 87% of before on normal; return fire and pace on hard and elite short); R1b (push, friends' fire, radio line, slides) open |
| CW1a Droid models | In parallel with R1, in its own worktree: droid skeletons and animation banks, the hitbox fit, the B1 loaded as an extra class, the three Clone Wars class blocks, hits-to-kill tests | Built 2026-11-04 on branch `cw1a` and reworked after review (droid clips layered joint by joint, hitboxes sized part by part, B2 walks); merged into master 2026-11-04; GCW lab hashes unchanged; hitbox gate C21 met for body area except one B2 pose, head gates partly missed (the B2's head side-on), listed in spec 11.2, "CW1a status" |
| CW1b Republic against CIS | After R1 is committed: one class per soldier, 24 clones against 30 droids, droid deaths and wrecks, Clone Wars becomes the default era, lab runs from both post sets | Built 2026-11-05 on branch `cw1b` and fixed after review (stuck tests by class speed, the B2's first-person hand, GCW follow view as before); not merged; GCW lab hashes unchanged; `tat2c_con.ron` blessed; balanced afterwards (clone bots aim at a B1's chest, the E-5 sprays, 24 clones against 25 droids) and re-checked after review (the duel's trials made independent, B1 bursts by range): the all-bot Republic wins 48.8% on normal over 40 seeds a post set (was 1% at CIS 30), C9 63% over six seeds of 1,000 fights, `tat2c_con.ron` blessed again as a seed-locked change detector; listed in spec 11.2, "CW1b status" |
| T3 Downed and revive | Downed state, bleed-out, slow revive by anyone, basic bot revive, tickets only on a real death; per era: clones downed, droids destroyed, spawn waves 12 s and 15 s | |
| CW2a Numbers and support | The headcount the lab picks, clone engineer-medic (2 s revive) and B1 engineer repair beam, no droid regeneration, the player bonus, balance | |
| CW2b Droid doctrine | Line advance, volleys with a visible tell, B2 moving cover, fire discipline, clone flanking and target priority | |
| T4 Lean and stance | Q/E lean, eye and head in sync, bots lean-peek | |
| T5 Careful movement | Smoothed paths, cover and wall hugging, formations, watch sectors, stamina | |
| T6 Medic | Engineer as medic with the dispenser, cover-revive routine, regeneration capped at 50% | With S3 |
| T7 Corners, crossings, bounding | Bots clear corners and cross streets like soldiers | With or after S3 |
| T8 Prone | Player prone, then rare bot prone | Last |

R1 Reactive bots (added 2026-11-04, after your play-test of T1 and T2:
"better shooting, but the AI is still very lacking ... when I start shooting
someone, the others around don't care, and they don't look for cover right
away"). It comes before T3: reacting to fire matters more than revives. The
diagnosis found that T2's stop-to-shoot rule halts bots on their way to
cover (they stand still in 49% of those moves), that the goal scores let
fighting or the objective beat cover, and that nothing tells allies a
friend was hit. The design (`docs/design/reactive-bots.md`) adds a threat
level, a contact reaction that sprints to cover within 0.2 to 0.4 s, ally
hit and death events, faster callouts, a squad contact drill and visible
tells, with lab gates (victims hidden within 2 s: 60% or more, from about
15%; allies alerted within 1.5 s: 60% or more) and scripted arena tests.
Weapon numbers and tickets do not change.

R1a and its review fixes are built (2026-11-04; `docs/design/s2-bots.md`
14 to 14.2). Normal, 40 seeds, against the T2 build: a hit bot first
moves visibly 0.34 s after the hit (1.54 s), is hidden or crouched in
cover by 2 s in 45% (18%) and alive at 3 s in 52% (45%); friends not yet
fighting turn and act within 1.5 s in 69% (27%); bots stay on the
objective 60% of the time (75%), captures are 87% of before and matches
4.9 min (4.1); Empire wins 52%. Open: victims fire back less in the
first 3 s (42% against 56%), allies without a line rarely fire (allies
with a line 28%), and on hard and elite posts change hands far less
(captures 62% and 65% of before; elite one flip per 10 minutes on the
median). Faction balance over 40 seeds: Empire 42 / 52 / 78 / 88% on easy
/ normal / hard / elite, your decision.

Done (2026-11-04): T1 and T2, then a review pass (four reviewers; the
fixes are listed in `docs/design/s2-bots.md`, section 13.1).

- The rifle: shots bunch toward the cone's centre; the first shot goes
  where you aim (aimed 0.016 degrees, hip 0.36); bloom recovers with time
  (0.12 s, then 3 degrees a second), the same at any tick rate; moving
  costs nothing below a quarter of run speed, then up to 3 degrees from
  the hip and 1.2 aimed (full at the fastest aimed speed); the sight moves
  like the real recoil. Bolts stay at 600 m/s.
- Lethality and factions: riflemen have 160 HP. E-11: 60 damage, 3 body
  hits in 0.33 s (a torso and two limbs too), head x2 plus one more hit,
  losing damage from 40 m. A280: 75 damage, 3 body hits in 0.40 s, a
  one-shot headshot at any range. Each rifle is a class block in
  `tuning.ron`, applied after the original unit numbers and hot-reloaded.
- Hitboxes: every head a 0.16 m sphere, no pack in the chest, the trunk at
  most 0.22 m thick.
- Feedback: a hit jolts your aim (0.65 degrees, gone in 0.15 s) and near
  misses within 1.5 m suppress you (dark edges, a real sway, muffled
  sound), both moving the true aim so the crosshair never lies; aimed, a
  faint ring shows the cone when it opens.
- Bots fire through the same rifle, stop before they shoot at every range
  (easy 70%, normal 88%, hard 97%, elite 100% of shots fired stopped,
  against about 33% before), start the stop while their aim closes, pause
  as long as the rifle's own bloom takes to recover, and fire each rifle
  its own way (E-11 bursts of 4 to 6 beyond 25 m, A280 taps of 1 or 2 and
  more head aim).

Measured on Mos Eisley, 40-minute cap, the same seeds before (the S2
build) and after (`out/t13/`; 20 seeds a row, normal over 40):

| | before | after |
| --- | --- | --- |
| Normal: wins Empire / Rebels | 45% / 55% | 60% / 40% |
| Normal: median match | 6.9 min (seeds 1-20) | 4.1 min |
| Normal: kills per minute | 32.7 | 61.5 |
| Normal: accuracy Empire / Rebels | 20.1% / 15.8% | 18.0% / 12.8% |
| Normal: headshot share Empire / Rebels | 6.8% / 14.6% | 8.3% / 17.1% |
| Normal: first hit to death (median) | 5.05 / 4.88 s | 1.22 / 0.99 s |
| Normal: reaction (median) | 0.61 s | 0.68 s |
| Shots fired stopped, easy / normal / hard / elite | 29 / 33 / 34 / 32% | 70 / 88 / 97 / 100% |
| Empire accuracy, easy / normal / hard / elite | 15.7 / 20.1 / 23.1 / 28.4% | 13.3 / 18.0 / 22.6 / 26.9% |
| Empire wins, easy / hard / elite | 35 / 55 / 45% | 55 / 85 / 95% |
| Median match, easy / hard / elite | 7.3 / 5.9 / 5.0 min | 5.2 / 3.5 / 3.3 min |

Matches are shorter, as expected with 3-hit kills; tickets stay at the
mission's 150 (length comes back with T3's revives and the spawn waves).
On paper the E-11 hits a torso circle at 40 m with every one of its first
9 aimed shots (recoil pulled); strafing from the hip at 20 m it hits 1 in
5, and a counter-strafe gives the standing accuracy back in about 0.05 s.

Left:

- Faction balance on hard and elite: the Empire wins 85% and 95%. With the
  bots firing both rifles alike the elite Empire still wins 18 of 20 (the
  E-11 fires 6 shots a second against 5 and blooms less, and the rebel
  model is about 9% bigger); no fair bot lever closed it. It needs a
  gunplay decision (the A280's rate or bloom, or the E-11's limb rule).
  Normal sits at the edge of the 45 to 55% band.
- About a quarter of the Rebels' kills are a single bolt (the one-shot
  headshot), 19% even on easy: whether easy bots should be more forgiving
  is a decision for play-testing.
- Play-testing by hand: does shot 2 still feel random, does strafing aimed
  feel right, do fights feel decisive but fair?

## Clone Wars (decided 2026-11-04)

You asked to focus on the Clone Wars instead of the Rebellion. The spec is
`docs/design/clone-wars.md`. Your answers:

- Mos Eisley stays, with the original Clone Wars mission `tat2c_con`.
- You always play the Republic: a clone trooper with the DC-15A.
- The CIS fields B1 battle droids as riflemen, with one B2 super battle
  droid in each squad from the start.
- Full asymmetry: the DC-15A is precise and one-taps clone and B1 heads;
  the E-5 sprays and hits hard. Clones go down and are revived; droids are
  destroyed and engineers repair them. Clones fight in tight fireteams;
  droids come in greater numbers and advance in lines.
- The GCW stays behind `--era gcw`; the Clone Wars are the default in the
  battle, the lab and the galaxy map (already Clone Wars first).

Order, against the work in flight:

| Step | When | Estimate |
| --- | --- | --- |
| CW1a Droid models | Built on branch `cw1a` (2026-11-04), reworked after review; merged into master the same day | about 1 week |
| CW1b Republic against CIS | Built on branch `cw1b` (2026-11-05), fixed after review; balanced and re-checked after review (C1 48.8%, C9 63%); waiting for your merge | about 2 weeks |
| T3 Downed and revive | With the era rule and spawn waves | as planned |
| CW2a Numbers and support | After T3 | about 1.5 weeks |
| CW2b Droid doctrine | After CW2a | about 2 weeks |
| T4 to T8, S3 | After CW2b; bounding moves into T7 | as planned |

Answered 2026-11-04 (spec section 13):
- hitboxes follow each model;
- the B2 takes 4 DC-15A torso hits (265 HP);
- a B1 death costs half a ticket;
- droids resist suppression at half strength.

The defaults stand for the rest:
- the B2 keeps the moving penalty;
- extra droids when you play are set per difficulty;
- the CIS and GCW campaigns auto-resolve;
- squad orders come with S3.

### Ideas adopted 2026-11-04

Taken from an outside architecture proposal that you shared. The rest of it
we already have (three levels of AI, shared weapon code, data-driven units,
suppression) or turned down:
- starting over with a new folder layout;
- simulating distant soldiers as statistics;
- vehicles before the infantry game is done;
- weapons that hit instantly;
- Geonosis as the first map.

| Idea | What it means here | When | Size |
| --- | --- | --- | --- |
| Legions and Phase I/II as looks only | 501st, 212th, 327th and so on, and Phase I and II armour, are skins and models over the same unit and class block, picked per squad or per match in data. Sources: DEV's Side Mod legion sides, the HD Clone Pack and Clone Wars Extended (from a private review of community mods, not published). | After CW1b (needs one rig per class) | S to M |
| Asset provenance | One data file, `assets/manifest.ron`, which is committed. It lists every asset we use that is not read straight from your install: where it came from (mod, pack, original game, made by us), the source file, any conversion and the mod's credit line. The converted files live in a gitignored cache. | With the first mod asset we use | S |
| Player squad orders | You lead your fireteam: follow, hold here, attack this post, suppress there, flank, regroup, revive me. Bots run the order through their existing squad logic. | S3 | M |
| Geonosis second | `geo1c_con` (Clone Wars, open desert) is the first map after Mos Eisley: it tests the bots away from city streets, and it is where vehicles start. | S4 first map; S5 vehicles start there | as S4 and S5 |

If we go past about 60 soldiers, the first optimization is to update distant
bots less often while keeping one full simulation, so matches stay
deterministic and the lab stays honest.

### Assets

Decided 2026-11-04: this is a personal project that will not be
distributed, so copying and converting assets is fine. That covers the
game's own files, mods, Republic Commando and community models, including a
Blender-to-GLB route where it helps. If a notice ever came, the material
would simply be deleted. Two practical rules remain:
- large binaries stay out of git, to keep the repo small (a gitignored cache);
- every non-install asset gets a line in the provenance manifest, so it can
  be swapped later.

## Sound pass (built 2026-11-04 on branch `sounds`, merged into master the same day)

- `swbf-assets::sound` reads the PC sound files with seeks: sample banks
  (PCM16, `common.bnk`), IMA ADPCM streams (`global.lvl`'s voice and
  music, the map's four-channel ambience) and the `snd_` / `ffx_` configs,
  and follows a sound property name through its templates to its samples.
  `gctool sound` exports them to WAV.
- The battle plays the game's own sounds, per side or class from
  `crates/battle/assets/sounds.ron`, for both eras: the Galactic Civil War
  (E-11, A280, imperial and rebel voices) and the Clone Wars (DC-15A, E-5,
  the B2's wrist blaster, clone and droid foley, droid deaths, clone and
  droid chatter, the Republic announcer). The mission picks the era.
- Positional: Bevy's pan (lifted 2.5 dB so a sound ahead matches a
  non-positional one), the game's own falloff per sound scaled for a
  300 m map, a duller distant copy of shots, one occlusion ray per sound,
  a little quieter behind the listener (rodio's pan has no front/back).
- Bolt impacts by surface (ground or wall, from the hit's normal; the game
  itself has one impact sound for every material: its 21 variants split
  by how they measure, all played), a near miss as a short pass-by baked
  from the bolt's looping hum, the desert ambience, low battle music
  following the tickets (gapless, a missing mood falls back to the one
  before) and victory or defeat music at the end, announcer lines for
  posts, bleeding and low tickets (one officer: lines queue).
- The bots' callouts (`AgentNote::Callout`, the R1 bots) play in their
  side's voice, with a shout's falloff (10 to 90 m); `covering` uses the
  stock "defend" line and `reloading` the "need ammo" one.
- Review fixes (2026-11-04): clips with no or an absurd sample rate (a
  mod's bank) are refused at load instead of crashing the player; pain
  chance no longer applied twice; the callout gap starts only when a line
  plays; same-rifle detection by sample, not by name; neutralizing an
  enemy post plays the capture stinger lower (the "goodie" sound it used
  was a held post's idle hum); a post lost then captured rings "lost"
  once; decoded clips share their bytes.
- Not done: menu and galaxy music for `gc-map` (it has no audio yet); a
  mods folder for sound overrides (nobody has listened to the WSENF bank,
  so there is no evidence it is better); the cantina's own ambience inside
  the cantina; per-material footsteps (metal and stone foley exist); a
  stronger stereo image (rodio caps left/right at 6 dB); the posts' own
  idle hums (goodie/baddie) as positional loops at each post; nothing yet
  listened to by ear.

## S3 Playable battle

Starts from the medic (S2.5 T6): rifleman and engineer-medic first, then
sniper, rocketeer and officer. Grenades come with smoke and player squad
orders move up.

- Classes and weapons from the original data: rifleman, rocketeer, sniper,
  engineer; grenades.
- Soldiers animated with the original animations.
- HUD, minimap, kill feed, sound (the game's own: the sound pass).
- Battle setup from GC (planet, sides, units bought, bonus played) and the
  winner sent back with `ResolveBattle`.
- Player squad orders for your fireteam (follow, hold, attack post,
  suppress, flank, regroup, revive me).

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
- Menu and galaxy music from `shell.lvl` / `gal.lvl` (the format is read since the sound pass).
- Settings, controller support and a packaged build that finds the install on its own.
