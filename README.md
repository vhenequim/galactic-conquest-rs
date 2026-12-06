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

`battle` (crate `crates/battle`) is the first-person shooter: a Conquest
match on Mos Eisley read from your install, with bots on both teams. By
default it plays the Clone Wars (`tat2c_con`): you are a clone trooper
with the DC-15A, 24 clones against 25 droids (in each squad of 5, four B1
battle droids with the E-5 and one B2 super battle droid), 150
reinforcement tickets a side. `--era gcw` plays the Galactic Civil War as
before (`tat2g_con`: you are a stormtrooper with the E-11, the Empire
against the Rebels, 28 a side). The match itself is
`battle_sim::Match`, the same simulation the headless lab plays (see
`docs/design/s2-bots.md`); the bots are `battle_ai`'s, moving on
`battle_nav`'s navigation. `--arena` plays an 8 v 8 match on a small
synthetic map instead (capsule mannequins, no game files needed); so does a
run that cannot find the install (it says so and falls back to the arena).

To play Mos Eisley, build in release mode and run the binary from the
repository root. The install is found the same way as everywhere else (the
`SWBF2_DIR` variable or the default Steam folder) and is only read.

```bash
cargo run --release -p battle                       # Conquest on Mos Eisley, the Clone Wars
cargo run --release -p battle -- --era gcw          # the Galactic Civil War (tat2g_con), as before
cargo run --release -p battle -- --arena            # 8 v 8 in the test arena (the GCW's)
cargo run --release -p battle -- --arena --era cw   # the Clone Wars test arena (24 v 30)
cargo run --release -p battle -- --units 12 --tickets 50 --difficulty rep=hard,cis=easy --seed 7
cargo run --release -p battle -- --spectate --seed 3  # all bots, free camera
cargo run --release -p battle -- --bots off         # alone on the map
cargo run --release -p battle -- --mission tat2g_con --lvl-dir "<install>/GameData/data/_lvl_pc"
cargo run --release -p battle -- --class rep=cis_inf_marine  # every clone a B1 (tests and screenshots)
cargo run --release -p battle -- --debug --tick-hz 240
cargo run --release -p battle -- --tuning my.ron   # another tuning file
cargo run --release -p battle -- --bench 20        # frame rates over 20 s, then exit
```

- Eras (`docs/design/clone-wars.md` section 9): `--era cw|gcw` loads
  `crates/battle/assets/eras/<name>.ron`: the mission, the side you play,
  each side's units, roster and squads, its name on the score, how bolts
  are coloured and how hitboxes are fitted. The lab and gctool play the
  same eras built into `battle-sim`; a test keeps the files equal to them.
  `--mission` still wins: without `--era` a mission plays the era made for
  it (`tat2c_con` the Clone Wars, `tat2g_con` the GCW), else the era whose
  sides it has, else today's setup. `--arena` without `--era` is the GCW
  arena. In the Clone Wars:
  - every class has its own rig and hitboxes fitted to its model (the
    clone, the B1, the B2); the B2 fires from its right wrist (its gun has
    no model);
  - bolts take the shooter's ordnance colour: the DC-15A blue, long and
    thin; the E-5 red, short and fat; the B2's wrist blaster red and
    doubled (`bolt_shapes` in the tuning file). You are always a clone, so
    a red bolt is always enemy fire. The GCW keeps its team colours, and
    the HUD and minimap stay friendly blue, enemy red in both eras;
  - a destroyed droid breaks into its ODF's pieces (`bdroid_chunk1` to 5)
    with its explosion (`cis_inf_droid_exp`; its particle effect is not
    drawn: a flash, sparks and smoke stand in): a headshot pops a B1's
    head up first, and 40% of limb kills throw an arm first. The B2 breaks
    into the B1's pieces, larger and darkened (`wrecks` in the tuning
    file). A body lying whole is a clone. Droids never flinch when hit;
  - the kill feed names soldiers by call sign (`CT-5597`, `B1-214`,
    `B2-031`, drawn from the seed) and rifle (`DC-15A`, `E-5`, `B2`); the
    score says Republic and Separatists, a B1 death costs half a ticket
    (the score shows whole tickets, rounded up);
  - following a soldier shows its first-person arms: a B1's E-5, a B2's
    arms (its gun is part of them), a clone's DC-15A (the GCW follow view
    still has none). The sight point of each first-person rifle is tuned
    on its own (`viewmodels`).
- Match settings: `--units` (soldiers on the field per team, the human
  counts), `--tickets`, `--difficulty` (`easy`, `normal`, `hard`, `elite`;
  default normal) take one value for both teams or one per side
  (`rep=24,cis=30`, or team numbers `1=20,2=28`); `--seed` picks the match
  (a seed with the same settings plays the same match as `battle-lab`'s).
  `--spectate` leaves the human out: a free camera watches (WASD, Space and
  C up and down, Shift faster, the mouse to look; F follows the next
  soldier, G flies again). `--bots off` keeps the bots from thinking and
  spawning. `--no-rig-lod` draws every soldier at full cost (for
  measurements). A team needs at least one ticket and one soldier; a
  smaller value is raised to that.
- Difficulty changes how fast and how well bots notice, react, aim and
  decide, never what they can know: every level sees through the same view
  cone and walls and hears the same sounds. Easy bots notice you in about
  half a second at close range, react in 0.6 s, aim loosely and rarely
  flank; elite bots notice in a fifth of a second, react in 0.2 s, lead
  moving targets, pull their recoil down and flank whenever their squad
  can. Bots stop (counter-strafe) before they shoot, as you must: easy
  ones fire about 60% of their shots stopped, normal ones 85%, elite ones
  all. Within 15 m an easy bot hits about 20% of its shots, a normal one
  about 30% and an elite one about 50%. All numbers are in
  `crates/battle-ai/src/profile.rs` and can be overridden in
  `crates/battle-ai/assets/difficulty.ron`.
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
  | `Tab` | Scoreboard (hold) |
  | `1` to `6`, click | Choose a command post on the spawn screen |
  | `Enter` or `Space` | Spawn at it (spawn screen); play again (end screen) |
  | `F3` | Debug overlay (on the spawn screen: the map calibration overlay) |
  | `F4` | AI debug view (`[` and `]` pick another bot) |
  | `F7` | V-sync on or off (kept when the tuning file reloads) |
  | `Esc` | Free the mouse (so does switching to another window); quit on the end screen |
- Conquest, as the original's rules: standing in a post's capture region
  neutralises an enemy post and then captures it, faster with more
  soldiers inside; both teams inside contest it. A death costs a ticket;
  holding more posts makes the other team bleed tickets; holding every
  post starts a 20 s defeat timer; a team out of tickets loses. Everyone
  spawns at an owned post with no enemy inside, 5 s after dying, facing
  the most open direction when the spawn point faces a wall. Friendly fire
  is off.
- How to play a match: pick a post on the spawn screen, then go for the
  posts. The six posts are numbered 1 to 6 everywhere (pips, map, markers,
  kill feed). Stand inside an enemy post to drain it to neutral, then stay
  to capture it; more of your team inside goes faster, an enemy inside
  stops it. Holding more posts than the enemy drains their tickets; your
  team wins when the enemy runs out of tickets or holds no post for 20 s.
- The spawn screen (at the start and after every death) says who killed
  you, with what and from how far, and shows the game's own map of Mos
  Eisley with the posts on it: click a post you own (or press its number),
  then Enter or Space; the countdown shows when you can spawn. A choice of
  a post your team loses meanwhile is dropped, so pick again. Bots pick
  their post themselves.
- The HUD: both teams' tickets at the top with an arrow while a team
  bleeds and a line saying who is losing reinforcements, a pip per post
  (blue yours, red the enemy's, white neutral, a ring for the capture
  progress, flashing while contested), the defeat timer's banner (red when
  your team is about to lose); every post's pip over the post in the world
  with its number and distance (held at the screen's edge when the post is
  behind you); the capture bar while you stand in a post (capturing,
  neutralising, contested or secure, and its progress); the kill feed top
  right (`killer [E-11] victim`, headshots, captures and neutralisations,
  your own lines highlighted); a minimap bottom right (the game's map,
  north up, friends as chevrons, enemies only while a friendly bot sees
  them or you have them in view, you as the yellow arrow); a chevron over
  every friend within 40 m and the names of those within 25 m you can see;
  health, ammo and the crosshair (its gap is the true cone of fire; red
  over an enemy, blue over a friend, with the name after a quarter second;
  aimed down sights, a faint ring shows the cone whenever moving, jumping
  or bloom open it past the sight's own); hit markers, damage direction
  arcs and a red vignette when hurt; a hit jolts your aim (under a degree,
  gone in 0.15 s), and bolts passing within 1.5 m of your head suppress
  you: darker screen edges, a slight sway of the view and muffled sound
  (except enemy fire and the whiz of the bolts), fading a second after the
  last one. The jolt and the sway move your real aim and come back exactly:
  the crosshair always shows where bolts go. The end
  screen shows the winner and why, both teams' ticket curves and the
  scoreboard (kills, deaths, captures, accuracy; your row reads `You`),
  without the rifle over it.
- The posts show their owner in the world too: a coloured light column
  (growing with a capture in progress) and light over each post, and the
  post model tinted the same. The world's lights fade out right around the
  camera, because they would otherwise tint the first-person rifle.
- The F4 AI debug view draws the navigation's corridor nodes and cover
  points near you, every bot's view direction, and for the selected bot
  (the one under the crosshair) its path, cover spot, target and contacts,
  with a panel of its goal, action, aim error, reaction and awareness, and
  every nearby bot's goal over its head.
- The map: every placed model with its textures (alpha-tested, blended and
  glowing parts as the model asks), the terrain with its texture layers
  blended by the per-vertex weights, a detail texture and the baked light,
  the sky dome and the Star Destroyers crossing the sky around the camera.
  The lights come from the map's own light data: the sun (with shadows), the
  sand's upward bounce light and the global ambient. A light desert haze is
  added (the original has no fog on tat2).
- Collision is the match's `battle_sim::SceneWorld`: every collider of the
  map (meshes, boxes, balls, cylinders and the terrain heightfield) in
  BVHs. Colliders that stop soldiers stop everyone; those that stop
  ordnance stop bolts; the invisible `com_inv_col` walls stop soldiers and
  let bolts through. Building meshes are open shells: they block from both
  faces.
- In the GCW, soldiers are both teams' riflemen (`imp_inf_rifleman`,
  `all_inf_rifleman`) with the original third-person rigs, animated by the
  original clips (walking, running, crouching, aiming, firing, reloading,
  hit reactions, death), hit through capsules fitted to their skeleton:
  every head is the same 0.16 m sphere (helmet or not), gear on the back
  (the rebel's pack) is not body, and the trunk is at most 0.22 m thick.
  Rate of fire, clip, reload, run and strafe speed, jump and eye heights
  come from each class's original data; sprint, ADS, spread, recoil and the
  600 m/s bolts are modern choices from the tuning file.
- Gunplay (`docs/design/tactical-brainstorm.md`, T1 and T2): the first
  shot goes where you aim, bloom recovers between shots (a long spray
  needs a real pause, not a quick one), and moving costs accuracy hard
  from a quarter of run speed up, aimed or not (stop, or tap the opposite
  key, then shoot; an aimed strafe is no longer almost free); recoil is a
  fixed pattern you learn to pull down.
  Kills are fast: riflemen have 160 HP (the original 400 x 0.4) and
  regenerate from 6 s after the last hit. The factions' rifles differ
  like CS2's M4 and AK: the E-11 (60 damage, 6 shots/s, steady) kills in 3
  body hits (a torso and two limbs too) or a headshot and one more, losing
  a little damage beyond 40 m; the A280 (75 damage, 5 shots/s, kicks harder) kills in 3 body hits
  or one headshot at any range. To keep 56 soldiers fast, rigs
  beyond 40 m cast no shadow, rigs outside the view are not posed, and
  distant rigs are animated less often (drawing only).
- The first-person arms and E-11 are the game's own models, animated by the
  original first-person clips (idle, run, reload, the shot kick) with
  procedural sprint, air and landing poses. Aiming down sights lines the eye
  up over the top of the scope (`viewmodel` in the tuning file: the rifle has
  no sight hardpoint). The muzzle flash sits at the rifle's `hp_fire`, and
  your bolts' streaks start there.
- Every feel number lives in `crates/battle/assets/tuning.ron`: mouse
  sensitivity in cm/360 and DPI, field of view (vertical, 59 = 90 horizontal
  at 16:9), speeds, acceleration and friction, jump, slide, mantle, the
  rifle's rate, spread, recoil pattern, reload and ADS times, bolt speed and
  look, damage by zone, health, the hit flinch and suppression, HUD
  timings, volume, the first-person sight, and (`classes`) each faction's
  rifle: its health, damage, falloff, bloom and recoil over the shared
  values, and how bots fire it. The class blocks win over the original
  data. Save the
  file while the game runs and it reloads into the match; a broken file
  keeps the last good tuning and shows the error at the top of the screen.
  Values left out keep their defaults. The bots' difficulty numbers live in
  `crates/battle-ai/assets/difficulty.ron` and reload the same way.
- The simulation steps at 120 Hz and everything drawn is interpolated
  between steps.
- Sound is the game's own, read from your install at start-up (about
  0.3 s on a thread, nothing copied into the repository; `--mute`
  silences it). `crates/battle/assets/sounds.ron` says which sound each
  side or soldier class makes, by the property names the game's ODF and
  mission files use, and the mission picks the era: on `tat2g_con` the
  E-11 and the A280, imperial and rebel pain, deaths and footsteps; on the
  Clone Wars mission `tat2c_con` the clone's DC-15A, the B1's E-5 and the
  B2's wrist blaster (the game's E-5 sample, played lower), clone steps
  and droid clank, the droid breaking apart. Every faction's rifle sounds
  different, so friend and foe stay apart. Other soldiers' shots,
  footsteps, pain and deaths, bolt impacts (all 21 of the game's
  variants: five dull ones on the ground, sixteen sizzles on walls) and a
  short pass-by of the bolt's hum at a near miss come from where they
  happen: panned, faded with distance by each sound's own range, a shot
  duller beyond 60 m, any sound quieter and duller behind a wall (one ray
  through the map per sound) and a little quieter behind you. At most a
  few copies of a sound play at once, loudest first. Your side's officer
  announces posts captured and lost, the fight going for or against you
  and low tickets, one line at a time; your side's battle music plays low
  (start, middle and end by your tickets, the pieces joined without a
  gap; victory or defeat at the end) over the desert ambience. Hit ticks,
  the headshot ding and the kill confirm stay synthesized, as the game has
  none; so does anything the install lacks. The `audio` block of
  `tuning.ron` sets the master, effects, music, voice and ambience
  volumes, the falloff and a few trims (your own hurt grunt, sounds
  behind you), and reloads with the file.
  The bots' callouts (contact, taking fire, man down, moving, covering,
  reloading) play in their side's own voice where the bot stands, one per
  bot every 4 s; the droids answer "Roger roger" when they move.
  `audio::Callout` takes a few more (grenade, medic, enemy down,
  acknowledge) for later callers.

Verification runs render with a fixed 1/60 s per frame after a warm-up (at
least 6 s of wall-clock time on a map, while its pipelines compile), so they
are reproducible, and write screenshots under `out/battle/`.
`--screenshot FILE` captures the first view (the spawn screen); `--script
FILE` plays timed actions (one per line: `time action args`, `#` comments)
and can take many screenshots. Actions: `tp x y z yaw pitch`, `move forward
right`, `look right up [seconds]`, `lookat yaw pitch`,
`fire|ads|sprint|crouch|walk|jump on|off`, `press jump|crouch|reload`,
`shot FILE`, `debug on|off`, `god on|off` (no lasting damage),
`slowmo FRACTION` (simulated time per frame, for screenshots of fast
bolts; up to 8 fast-forwards), `aim SOLDIER|nearest|off` (keep the view on
a soldier's chest, or on the nearest enemy in clear sight: a script aid,
spread and kick still apply), `spawn POST` (a name like `cp1` or the spawn screen's number),
`post POST rep|cis|none CHARGE`, `difficulty rep|cis LEVEL`,
`bots on|off`, `follow SOLDIER|me|none` (look through a soldier, by name
like `CT-5597` or id), `select SOLDIER` and `aidebug on|off` (the F4 view),
`kill KILLER|none VICTIM [head]` (a made-up kill feed line),
`end rep|cis|none tickets|posts|timelimit` (the end screen now), `quit`
(sides by key: `imp` and `all` in the GCW). Scripts start on the spawn
screen: `spawn` first. Without a human (`--spectate`), `tp`, `look` and
`lookat` move the free camera. Map positions are scene space (metres, yaw
0 looks along -Z). Call signs change with the seed, so the Clone Wars
scripts name soldiers by id (0 to 23 the clones, 0 being you; 24 to 48
the droids, a B2 last in each squad of 5). The scripts below play the
Clone Wars; `crates/battle/scripts/gcw/` keeps the GCW versions (run them
with `--era gcw`; the arena ones with plain `--arena`). The tuning file's
`camera.third_person` puts the camera beside you, to see your class
animate (`--class rep=cis_inf_marine` plays a B1).

```bash
cargo run --release -p battle -- --screenshot out/battle/spawn.png
cargo run --release -p battle -- --spectate --seed 3 --script crates/battle/scripts/s2_spectate.txt --mute
cargo run --release -p battle -- --seed 3 --script crates/battle/scripts/s2_player.txt --mute
cargo run --release -p battle -- --script crates/battle/scripts/conquest.txt --mute
cargo run --release -p battle -- --script crates/battle/scripts/mos_eisley.txt --mute
cargo run --release -p battle -- --arena --era cw --script crates/battle/scripts/showcase.txt --mute
cargo run --release -p battle -- --arena --era cw --script crates/battle/scripts/movement.txt --mute
cargo run --release -p battle -- --bots off --script crates/battle/scripts/t12_scorch.txt --mute
cargo run --release -p battle -- --seed 3 --script crates/battle/scripts/t12_suppression.txt --mute
cargo run --release -p battle -- --seed 3 --script crates/battle/scripts/rb_reaction.txt --mute
cargo run --release -p battle -- --seed 3 --script crates/battle/scripts/rb_reaction_dbg.txt --mute
cargo run --release -p battle -- --seed 1 --script crates/battle/scripts/cw1b_droids.txt --mute
cargo run --release -p battle -- --seed 3 --script crates/battle/scripts/cw1b_bolts.txt --mute
cargo run --release -p battle -- --spectate --seed 3 --script crates/battle/scripts/cw1b_bolts_side.txt --mute
cargo run --release -p battle -- --spectate --seed 1 --script crates/battle/scripts/cw1b_spectate.txt --mute
cargo run --release -p battle -- --bots off --script crates/battle/scripts/cw1b_sight.txt --mute
cargo run --release -p battle -- --era gcw --script crates/battle/scripts/gcw/conquest.txt --mute
```

The `cw1b_*` scripts (screenshots in `out/cw1b/`) check the Clone Wars
look: droids breaking apart, a B1's head popping, a B2's death, the
bolts, the kill feed with call signs, spectating droids in first person
and the DC-15A's sight. `cw1b_roles.txt`, `cw1b_hit_roles.txt` and
`cw1b_b2_wrist.txt` play a droid with the side camera (their headers say
how) to check the animation roles droids borrow from human clips and
where the B2's bolts leave.

`s2_spectate.txt` and `s2_player.txt` (screenshots in `out/s2/`) show real
play: bots in the streets, a firefight, cover, a capture, the end of the
match, and you shooting droids. A spectated seed plays exactly the match
`battle-lab` plays for that seed, so `battle-lab trace --seed 3` (kills,
captures and the bots in cover, with times and positions) is how to find
moments to film. `t12_scorch.txt` fires 10-shot bursts at a wall 20 m away
(standing aimed, standing from the hip, strafing) and photographs the
scorch patterns; `t12_suppression.txt` stands in a firefight to show the
hit flinch and suppression (screenshots in `out/t12/`). `rb_reaction.txt`
opens fire on droids coming up a street and photographs the next 4 s: the
bot hit flinching and running for cover, its friends turning, taking
cover or firing back, and their callouts (screenshots in
`out/rb/final/shots/`); `rb_reaction_dbg.txt` takes the same frames with
the AI debug overlay, so each bot's goal is on screen. God mode keeps the
player alive even through a one-shot headshot.

Bots show their reactions: their callouts ("Taking fire!", "Man down!",
"Moving!", "Covering!", "Contact!", "Reloading!") appear over the
caller's head for 1.5 s ("Man down!" 2.5 s), friends in blue and enemies
in orange on a dark plate, when the caller is within 50 m and was in plain
sight (a label stays, faded, when its caller ducks behind cover); labels
move up clear of each other and of the post markers. A hit bot flinches
across the bolt, so the one who shot sees it: it dips, staggers sideways,
its shoulders roll and it twists away. The `tells` block of `tuning.ron`
sets both (drawing only).

The headless match simulator, `battle-lab`, plays the same matches without
rendering, every soldier a bot, deterministic for a seed, to measure the
bots over many seeds (`docs/design/s2-bots.md`, "Headless lab"). Like
`battle`, it plays the Clone Wars by default (`tat2c_con`: 24 clones
against 20 B1 and 5 B2, each class with its own rig and hitboxes);
`--era gcw` (or `--mission tat2g_con`) plays the GCW match exactly as
before. `--mission` wins: without `--era` a mission takes the era made for
it. `--arena` alone is the GCW test arena; `--arena --era cw` the Clone
Wars one. `--posts both` plays every seed twice, each faction from its own
starting posts and from the other's (`normal`, `swapped`), so map side and
faction can be told apart. A Clone Wars match on Mos Eisley runs about 9
times faster than real time alone, 3 to 4 times with 12 at once
(`--jobs`).

```bash
cargo run --release -p battle-lab -- run --seeds 1..21 --jobs 7          # 20 Clone Wars matches, normal
cargo run --release -p battle-lab -- run --posts both --units rep=24,cis=34 --seeds 1..21 --jobs 12
cargo run --release -p battle-lab -- run --era gcw --seeds 1..6 --difficulty imp=hard,all=easy
cargo run --release -p battle-lab -- run --probe --seeds 1..7 --jobs 6   # the probe shooter in your slot
cargo run --release -p battle-lab -- run --arena --seeds 1..6 --tickets 50
cargo run --release -p battle-lab -- trace --seed 3 --minutes 4           # what happens when
cargo run --release -p battle-lab -- duel --difficulty hard --target strafe   # the GCW duel
cargo run --release -p battle-lab -- duel --era cw --pair clone-b1,b1-clone --range 15,30,50 --trials 1000 --jobs 6
cargo run --release -p battle-lab -- walk --walkers 56 --minutes 10      # navigation soak
cargo run --release -p battle-lab -- nav-image --out out/nav/tat2.png
cargo run --release -p battle-lab -- compare out/lab/run.json crates/battle-lab/baselines/tat2c_con.ron
cargo run --release -p battle-lab -- summary out/lab/run.json             # Markdown tables
cargo run --release -p battle-lab -- gunplay --ranges 20,40 --shots 10    # hit chance by shot number
cargo run --release -p battle-lab -- probe --seeds 1..31 --jobs 12        # a shooter opens fire on a squad
cargo run --release -p battle-lab -- probe --range 60..80 --posts both    # the same from 60 to 80 m
```

`run` prints one line per match (winner, reason, duration, tickets, kills,
accuracy, captures, stuck events, the omniscience audit, cost per tick, and
what the bots were doing: the share of time in the take-cover goal and on
the objective, side peeks that saw a target, shots into a wall within 2 m,
the most path failures of one bot) and writes `out/lab/run.json` with
everything (ticket curves, the post timeline, accuracy by range band,
reaction times, time to kill from the first hit since full health, first
contact, stuck and path-failure positions, view snaps, and how many shots
were fired standing still, by range) plus CSV files beside it. `summary`
prints a run's wins, match length, kills and captures per minute and per
team the accuracy by range, headshot share, time from the first hit to
death, the share of kills by a single bolt, the median reaction and shots
fired stopped; the ticket loss per minute and the alive-on-field ratio
(time-averaged soldiers alive, team 2 over team 1); per class (clone, B1,
B2) kills, deaths, headshots by target class and the median seconds from
a soldier's first damage in a life to its death; with both post sets, the
same again per post set. Then the R1 reaction tables
(`docs/design/reactive-bots.md`), for every victim and per victim team:
what a bot does after a non-lethal hit (split by whether it knew the
shooter), what its friends within 30 m do, cover use, threat levels,
callouts and how far each direction cue was from the truth. `probe` is the
player-shaped check: a shooter on your side that cannot die (a clone with
the DC-15A; the Empire's E-11 in the GCW) opens fire on an enemy squad (4
B1 and a B2; four rebels in the GCW) from 20 to 40 m (`--range 60..80`,
or `--open 30` for a spot with no cover between it and the squad) in
front, beside or behind, and reports whether the bot hit hides and lives,
how soon its friends respond and when the squad fires back
(`GC_PROBE_TRACE=1` prints each trial every 0.05 s). `run --probe` plays
the same shooter in your slot for whole matches. `duel --era cw --pair`
duels one class against another (clone-b1, clone-b2, b1-clone, b2-clone)
on the Clone Wars arena with the classes' real hitboxes and prints the
hit rate, head share, damage per shot (each hit capped at the health
the target had left), time to kill and reaction (each trial starts with a
fresh rifle); `--target fight` makes the target a
bot that fights back from its mark and counts who wins (gate C9: `duel
--era cw --pair clone-b1 --range 30 --target fight --trials 1000`). `gunplay` fires bursts with each team's rifle at a
torso-sized target at each range (standing, crouched, aimed, from the
hip, strafing, after letting go of the keys, after a counter-strafe) and
prints the hit chance by shot number.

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
# A battle map, checked and drawn from above (the Clone Wars' tat2c_con by default;
# --era gcw or a mission name such as tat2g_con; --verbose lists every class, the B1 too):
cargo run --release -p gctool -- battle --headless --verbose
# A sound property's parameters and samples, written as WAVs to listen to:
cargo run --release -p gctool -- sound rep_weap_inf_rifle_fire cis_response_follow --sub tat2cw --out out/sound
```

## Format notes

- Files are UCFB: a chunk is a 4-byte id, a `u32` size and a payload, padded to 4 bytes.
- `lvl_` sub-levels start with an 8-byte header: the FNV-1a hash of the name, then a size.
- The name hash ORs each byte with `0x20` before hashing (so `_` hashes as `0x7f`).
  This was checked against the sub-level names in `mission.lvl`.
- Scripts are Lua 5.0 bytecode with 32-bit float numbers.
- Galactic Conquest itself is the `ifs_freeform_*` scripts in `shell.lvl`; the galaxy
  map art is `gal/gal1.lvl`.

## License and trademarks

The code in this repository is licensed under either of [MIT](LICENSE-MIT) or
[Apache License 2.0](LICENSE-APACHE), at your option. The license covers only the
original code and documentation written for this project, not any game data, art,
sound or script read from an installed copy.

Star Wars, Battlefront and related names are trademarks of their respective
owners. This is an unofficial fan project for study and interoperability; it is
not affiliated with or endorsed by Lucasfilm, Disney, Electronic Arts, LucasArts,
Pandemic Studios or Aspyr. You need your own legitimate copy of the game to use it.
