# S2 "Bots and Conquest": design

Goal: a real Conquest match on Mos Eisley (`tat2g_con`). Two teams of 28
(Empire `imp_inf_rifleman`, the player's team by default; Rebels
`all_inf_rifleman`) with 150 tickets each, bots on both teams, the player
fighting next to Imperial bots, and bots that move, see, aim and decide like
people rather than aimbots. Plus a headless match simulator that measures
the AI over many seeded matches.

This document merges two independent proposals ("AI quality first" and
"systems first"). It is the contract for four modules built in parallel
(section 8). The skeleton described here is committed: every type and
signature named in `code font` below exists in the tree, compiles and is
tested; the parts marked "skeleton" are stubs the modules replace.

Written 2026-11-03.

## 1. Decisions

Both proposals agree on the core: one pure, deterministic simulation crate
that the headless lab and the Bevy app both step; the parry BVH as the one
collision backend; bots driving the same controller, `Aim`, spread and
recoil as the player through a mouse-like input; an Ornstein-Uhlenbeck aim
error over a spring "hand"; utility goals with hysteresis; squads and a
team commander; information discipline through the API. This design keeps
all of that and settles where they differ:

| Question | A (AI first) | B (systems first) | Decision and reason |
| --- | --- | --- | --- |
| Crate layout | `battle-sim`, `battle-nav`, `battle-ai`, `battle-headless` | everything in `battle-sim` (`nav/`, `ai/` modules), `battle-lab` | **A's split**, B's lab name and subcommands. Separate crates give each module its own `Cargo.toml` and directory (no shared files), and make the AI unable to touch match internals: it only gets a `MatchView`. |
| Navmesh | in-house 2.5D navgrid on `SceneWorld` | `rerecast 0.5` (Recast port), in-house queries | **Navgrid.** It is built from the same queries and capsule the controller uses, so "walkable" means "the controller can stand there". Mos Eisley is flat ground plus building collision, which suits a grid. rerecast was not tried on our open-shell meshes and adds a dependency; the nav module may evaluate it later behind the same API. |
| Collision in the app | `SceneWorld`, drop avian after a parity test | the same | **Both agree.** The parity test is in the skeleton and passes (section 2.3). The app switches in M4 (the Bevy module). |
| Tick API | `step(dt, agents)` | `step(human_command)`, fixed dt inside | **Fixed dt inside** (`MatchConfig::tick_hz`): one step length, no way to feed a different dt by mistake. The agents are passed in (A), so the app and the lab choose their brains. |
| Input presses | derived from the previous input | explicit pressed flags | **Explicit** (`jump_pressed`, `crouch_pressed`, `reload_pressed`): they map 1:1 onto `MoveInput` and the S1 player's latched intents. |
| Perception lag | "position at t - L" | a history ring buffer | **History** (`battle_sim::history`, 0.5 s): lag becomes a lookup, and over- and undershoot on direction changes falls out without a special term. |
| Suppression | not modelled | near misses raise aim error | **Adopted** (`k_suppression`, `NearMiss` events). |
| View cone by difficulty | fixed (information is the same at every level) | widens with difficulty | **Fixed.** Difficulty changes processing, never what can be perceived. |
| Respawn wait | 5 s | 8 s | **5 s** (`ConquestTuning::respawn_wait`). `SetSpawnDelay(10, 0.25)` stays unexplained data. |
| The player and squads | free agent | leads a squad of 3 bots | **Free agent** for S2 (27 Imperial bots: six squads of 4 and one of 3). A player squad is a later choice. |
| Capture presence | feet or chest inside | feet inside | **Feet or chest** (raised boxes like cp7's at y 8.3 m). |
| Reaction, lag, think period numbers | A's tables | B's tables | Merged per row in section 5.8, keeping A's structure. |

## 2. What exists (checked against the code and the data)

### 2.1 The data (`gctool battle --headless`, `gctool odf`, run 2026-11-03)

- Play area x -158..152, z -112..130 (310 x 242 m). 1714 colliders (480
  trimeshes, 38,073 triangles, 1111 cuboids, 49 balls, 73 cylinders, the
  heightfield). `SceneWorld` keeps 1703 shapes that stop bodies and 1194 that
  stop bolts.
- 644 barriers, all keeping soldiers out. AI graph: 200 hubs, 242 soldier
  links (2 one-way, 2 jump). 16 hubs on floors over 1 m up.
- 316 hints: 249 cover, 19 snipe, 22 mine, 18 fly, 8 jetjump.
- Posts, in the mission's order (team 1 = Empire):

  | Post | Owner | Centre | Capture box | Spawns |
  | --- | --- | --- | --- | --- |
  | cp1 | 1 | (118.4, 0, 39.6) | 12.6 x 9.6 x 25.6 | 9 |
  | cp2 | 1 | (32.8, 0, -80.1) | 25.3 x 9.0 x 32.5 | 10 |
  | cp3 | 2 | (37.3, 0.5, 71.7) | 27.9 x 13.3 x 23.3 | 10 |
  | cp6 | 2 | (-112.0, 0, -71.0) | 15.4 x 3.7 x 31.0 | 11 |
  | cp7 | 2 | (-84.6, 8.3, 15.9) | 5.7 x 6.5 x 16.9 | 11 |
  | cp8 | 1 | (88.4, 0, -45.4) | 33.3 x 20.0 x 15.7 | 13 |

- Teams: 28 units and 150 tickets each. Conquest: bleed 1/3 ticket/s,
  defeat timer 20 s, `multiplayerRules`, no time limit.
- `imp_inf_rifleman`: 400 HP, run 7.0, strafe 5.25, jump 1.78 m, rifle
  6.02 shots/s, clip 50, reload 1.5 s, 60 damage. `all_inf_rifleman`: the
  same soldier, rifle 5 shots/s and 75 damage. The classes differ, so a
  match has one `ClassSpec` per team.
- `com_bldg_controlzone`: `CaptureTime 10.0`, `NeutralizeTime~ 12.0` (the
  `~` marks a name recovered from its hash), `HoloOdf~ com_holo_controlzone`,
  team icons `com_icon_imperial` / `com_icon_alliance`, `MapTexture
  hud_flag_icon`.

### 2.2 Conquest rules from the original script (`docs/formats/mission.md`)

- Every death costs the dead soldier's team one ticket while it has any; a
  team at 0 tickets loses.
- Bleed: `held` is the bleed value of the posts the opponent owns; a team
  bleeds `defaultBleedRate` (one ticket per 3 s) when `held >
  totalBleedValue / 2`. Post bleed values are engine data we do not have:
  every post counts 1, so on tat2 the opponent must hold 4 or more of 6.
- When every post belongs to one team (none neutral) and `multiplayerRules`
  is set, a 20 s defeat timer runs, then sets the loser's tickets to 0.
- Not in the data, so our choices (all in `ConquestTuning`, marked there):
  capture scaling with the number of capturers, what happens to an empty
  post's progress, bleed value 1.

### 2.3 The code

- Pure and engine-free already in S1, now in `crates/battle-sim` (moved with
  `git mv`, only `bevy::math` changed to `glam` and `avian3d::parry` to
  `parry3d`; `battle` re-exports them under their old paths):
  `collide` (`CollisionWorld`, `ShapeWorld`), `movement` (`MoveState::step`
  takes any dt and any world), `weapon` (`WeaponState`, `Aim`; `Aim::look`
  uses up recoil first; yaw in degrees, 0 looks along -Z, grows left),
  `ballistics` (swept `Bolt`, `damage` by zone: head x2, torso x1, limb
  x0.75), `hitbox` (`mannequin`, torso radius 0.2 m), and the simulation's
  tuning structs. glam 0.33 is the same type as `bevy::math`, and parry3d
  0.31 is the crate avian 0.8 re-exports, so nothing converts.
- `battle_scene` is renderer-free (`LoadOptions { render: false }` loads
  tat2 in about 0.2 s) and has posts with capture volumes and spawns, the
  `NavGraph` (use `walk_point`/`floor`, never the stored y), barriers
  (`Barrier::contains_xz`), hints, `ConquestRules`, teams and unit stats.
- `soldier`: `Animator` and `HitboxRig` are pure and deterministic, so the
  simulation can pose real skeleton hitboxes for everyone, headless.
- S1's step order is spread over `SimSet::{Input, Actors, Bolts, After}` and
  `player.rs`, `bots.rs`, `dummy.rs`, `combat.rs`; bots are placeholder
  targets (150 m/s bolts, 40 flat damage). S2 replaces all of that with one
  `Match::step`.

### 2.4 Measured

- `SceneWorld` (skeleton, real): builds in 29 ms on tat2. Parity with the
  brute-force `ShapeWorld`: 10,000 random sweeps, rays, body rays and
  contact queries on the test arena agree (distance 1e-3 m, normal 1e-2),
  and 1500 sweeps and rays on tat2 agree (`crates/battle-sim/tests/install.rs`).
- From proposal B (one throwaway benchmark on this laptop, not repeated
  here): `MoveState::step` against a parry BVH over tat2 costs 89 to 96 us
  per soldier-step while walking (3.8 sweeps and 1 contact query; a
  heightfield sweep 13.5 us, a trimesh sweep 9.7 us); a line-of-sight ray
  about 5.5 us; `Animator::update` plus `HitboxRig::pose` about 20 us.
  Movement alone for 56 soldiers at 120 Hz is then 600 to 645 ms of one core
  per simulated second, so the movement phase must run in parallel and the
  controller must get cheaper (section 3.6).
- The skeleton's lab with 56 bots standing at their posts (movement only):
  14x real time per match with two matches at once (`battle-lab run
  --minutes 1 --seeds 1..3 --jobs 2`). Standing soldiers are cheap; this is
  not a measure of a real match.

## 3. Architecture

### 3.1 Crates

```
battle-scene   map data (exists; gains post class times and hologram names)
soldier        rig, animator, hitbox rig (exists)
battle-sim     NEW, pure: collision (SceneWorld), movement, rifle, bolts, hitboxes,
               tuning, setup, classes, Soldier, Match, Conquest, events, history,
               the Agents seam and MatchView
battle-nav     NEW, pure: navgrid, corridor graph, paths, Follower, cover points
battle-ai      NEW, pure: perception, aim, goals, cover use, squads, commander, profiles
battle-lab     NEW: headless matches, duels, soaks, baselines (binary `battle-lab`)
battle         the Bevy app: input, camera, rigs, effects, HUD, spawn and end screens
```

Dependencies point down only: `battle`/`battle-lab` -> `battle-ai` ->
`battle-nav` -> `battle-sim` -> `battle-scene`, `soldier`. Workspace
dependencies `glam = 0.33` (feature `serde`), `parry3d = 0.31`, `rayon`,
`ron` are declared once in the root `Cargo.toml`; every new crate's
dependencies are already in its manifest.

### 3.2 The match (`battle_sim::sim::Match`)

All gameplay state lives in a `Match`. The app feeds the human's input,
steps it in `FixedUpdate` and draws it; the lab steps it in a loop.

```rust
Match::new(scene: Arc<BattleScene>, world: Arc<SceneWorld>, tuning: SimTuning,
           setup: MatchSetup, config: MatchConfig, classes: Vec<ClassSpec>) -> Match
Match::step(&mut self, agents: &mut dyn Agents) -> &[MatchEvent]   // one tick of config.dt()
Match::set_input(id, SoldierInput)        // the human, kept until replaced
Match::look(id, Vec2)                     // the human's mouse, every rendered frame
Match::request_spawn(id, PostId) -> Result<(), SpawnError>
Match::view() -> MatchView                // what bots see
Match::soldiers() / soldier(id) / bolts() / conquest() / events() / outcome()
Match::human() / tick() / time() / dt() / scene() / world() / setup() / classes()
Match::debug_set_post(post, owner, charge)
Match::retune(SimTuning)                 // hot-reloaded tuning: classes rebuilt, rigs kept
Match::state_hash() -> u64                // FNV over quantised state
```

`MatchSetup::from_scene(scene, &MatchOverrides, human)` reads teams 1 and
2 (first `_inf_rifleman` class, units, tickets) and applies the command
line: `--units 28` or `--units imp=20,all=28` (side key or team number),
the same for `--tickets` and `--difficulty`, plus `--seed`. `MatchConfig`
holds `tick_hz` (120), `threads` (0 inline), `hitboxes` (`Rig` or
`Mannequin`), `anim_every` (1), `friendly_fire` (false), `record_inputs`.
`ClassSpec::new(class, &SimTuning, unit, rig)` applies the class's
original numbers (`classes::apply_unit`, also used by the S1 app) and
optionally carries an `Arc<ClassRig>` (third-person rig plus hitbox rig).

The soldier model is shared by the human and the bots
(`battle_sim::soldier::Soldier`): `id`, `team`, `class`, `name`,
`control` (`Human` or `Bot`), `life` (`Alive`, `Dead { at }`, `Waiting {
ready_at, choice }`), `mover: MoveState`, `aim: Aim`, `gun: WeaponState`,
`health`, `since_damage`, `hitboxes`, `animator: Option<Animator>`,
`feet_prev`, `input`, `fired_at`, `spawned_at`, `score`. A bot is a
soldier whose `SoldierInput` comes from `battle_ai`:

```rust
pub struct SoldierInput {
    pub wish: Vec2,   // view frame: x right, y forward, |wish| <= 1
    pub look: Vec2,   // degrees this tick, x right, y up, applied with Aim::look
    pub jump_pressed: bool, pub jump_held: bool, pub crouch: bool, pub crouch_pressed: bool,
    pub sprint: bool, pub walk: bool, pub fire: bool, pub ads: bool, pub reload_pressed: bool,
}
```

### 3.3 The tick

The full order. "Skeleton" marks what runs today; everything else is
module M1's (section 8).

1. Push a `Snapshot` of every soldier into the `History` (skeleton).
2. Bot inputs reset to default; `Agents::think(&view, &mut inputs)` fills
   them from the previous tick's state and events (skeleton). The AI may
   run its bots in parallel inside `think`.
3. Waiting soldiers whose wait is over spawn: bots at
   `Agents::spawn_choice`, the human at its `request_spawn` choice
   (skeleton: free spawn point, `SceneWorld::fits` check).
4. Movement, parallel per soldier (read last tick, write own slot): bots'
   `look` through `Aim::look`, sprint cancelled by fire, ADS and reload as
   for the S1 player, `MoveState::step`, `Aim::recover` (skeleton,
   sequential). Then soft separation (section 4.6). Footsteps and landings
   become `Noise` events.
5. Weapons in id order: `WeaponState::tick`; each shot leaves the **eye**
   along the view rotated by the shot's cone offset (exactly
   `player::simulate_player`'s rule), the kick goes into `aim`, a `Shot`
   and a gunshot `Noise` event. All rifles fire 600 m/s bolts
   (`BoltTuning::speed`); `enemy_speed` is retired with the dummies.
6. Bolts, parallel per bolt: swept against `world.ray` and the hitboxes of
   every soldier not on the shooter's team (friendly fire off), sphere
   broadphase first; hits in bolt-id order become `Damaged`; a bolt passing
   within 2.5 m of a head without hitting is a `NearMiss`.
7. Deaths (`Killed`, `ConquestState::on_death`), kill zones (death regions,
   20 m under the map bounds: `level::KillZones` moves here), regeneration
   for everyone (6 s delay, 40 HP/s, `PlayerTuning`), `Dead` to `Waiting`
   after the death clip, `ready_at = death + respawn_wait`.
8. Conquest: presence (alive soldiers with feet or chest inside a capture
   volume, skeleton), capture, bleed, defeat timer, outcome (section 6).
9. Animation and hitboxes, parallel per soldier, every `anim_every` ticks:
   `Animator::update` with a `SoldierMotion` built from the mover, aim and
   gun, then `HitboxRig::pose`; mannequin capsules without a rig
   (skeleton: mannequin only).
10. `Agents::drain_notes`; `Stuck` notes become events (skeleton).

Determinism (enforced by tests): every random draw comes from
`SimRng::stream(seed, tag, id)` (splitmix64; tags in `rng::tag`); parallel
phases write only their own slot and merge in id order; no `HashMap`
iteration and no wall clock in anything that decides; `state_hash` equal
for two runs and for `threads = 0` and `threads = 8`. Cross-machine float
equality is not promised (baselines use bands).

### 3.4 Information discipline (`battle_sim::view`)

`MatchView` gives what any player could know: the map and `SceneWorld`
(geometry is public), the setup and classes, post owners and charge,
tickets, the roster (id, team, control, name, alive) and the public
events of the last tick (kills, post changes, tickets, bleeding, defeat
timer). `MatchView::team(team)` gives a `TeamView` of that team's own
soldiers (`get(id)` returns `None` for enemies) and the damage and near
misses each took. True positions of enemies are only behind
`MatchView::sensors()` (soldiers, history, noises, bolts), which only
`battle_ai::perception` may call. Enforced three ways:

- `battle_ai`'s test `only_perception_calls_sensors` fails if `.sensors()`
  appears in any source file outside `src/perception/` (in the skeleton).
- The lab's omniscience audit (section 7): no shot at, and no view held
  within 5 degrees of, an enemy the bot has no contact for.
- Code review of anything perception exports.

Helpers that need ground truth for fairness rather than decisions (for
example "can any human or enemy see this warp point") live in
`perception` too.

### 3.5 The Bevy app (module M4)

- Resources `MatchRes(Match)`, `BrainsRes(Brains)`, `NavRes(Arc<NavMesh>)`.
- `FixedUpdate`: build the human's `SoldierInput` from `PlayerIntent`
  (presses latched as today), `set_input`, `step(&mut brains)`, forward the
  events as Bevy messages (effects, sound, HUD, kill feed).
- `Update`: `match.look(human, mouse delta)` every frame (S1's latency);
  the camera at `lerp(feet_prev, feet, overstep) + eye`; every soldier's rig
  posed from `soldier.animator`, root interpolated; bolts drawn from
  `Match::bolts()`, the human's streak from the viewmodel muzzle, bots' from
  `bots::muzzle_world`.
- Replaced: `simulate_player`, `player_health`, `step_bolts`,
  `simulate_bots`, the dummies on maps. Kept: input, camera, viewmodel,
  effects, audio, HUD (extended), scripts, the arena.
- avian leaves the app once the app runs on `SceneWorld`; the
  `colliders.rs` headless tests that compare avian with the controller go
  with it (the parity tests in `battle-sim` replace them).
- The player's third-person rig is animated (not drawn) so bots hit the
  same skeleton capsules the player hits.

### 3.6 Performance plan (56 soldiers, well over 100 fps)

Per simulated second on one core, from B's measurements: movement 600 ms,
animation and hitboxes 136 ms, bolts about 66 ms (100 live), perception 30
ms (55 bots x 10 candidates x 10 Hz x 5.5 us), decisions about 20 ms:
about 850 ms. Plan, in order:

1. Parallel movement, animation and bolt phases with rayon (M1). With 8
   workers that is about 1 ms of wall time per tick.
2. Cheaper controller (M1, movement tests unchanged): tile the heightfield
   into small leaves (half the sweeps touch it at 13.5 us each), skip
   `depenetrate`'s contact query when the last step ended clear of contact,
   reuse candidate buffers in `SceneWorld`. Target 45 us per walking step.
3. AI below 120 Hz: perception at 10 Hz staggered (`tick % 12`), decisions
   at 2 to 4 Hz staggered plus events, squads 2 Hz, commander 0.5 Hz; only
   aim, trigger and steering run every tick (arithmetic). AI target under
   0.5 ms per tick on average.
4. Last resort, behind a flag with a divergence test: a navmesh "fast
   path" for bots walking on open cells far from edges. Never a cheaper
   controller for a bot in a fight.
5. Rendering 56 skinned rigs plus shadows is unmeasured: M4's first task is
   `battle --bench 20` with 56 soldiers before any HUD work. Ready
   fallbacks: no shadows from rigs beyond 40 m, no joint posing for culled
   rigs, distant rigs animated at a lower rate (drawing only; hitboxes stay
   at the simulation rate).
6. The lab runs one match per core (`--jobs`), each inline, or one match
   on many threads (`--threads`); same result either way.

## 4. Navigation (`battle-nav`)

### 4.1 Layers

1. **Navgrid** (primary for local movement): 0.5 m columns over the play
   area padded by 2 m (about 620 x 484 columns), up to 4 floors each,
   found with `SceneWorld::floors` (top-down surfaces with normals; it
   passes through solids). A floor is kept when `normal.y >=
   cos(max_slope)`.
   - Clearance: `Stand` when `SceneWorld::fits(Body { radius: 0.37, height:
     1.9 - 0.45 }, floor + 0.45 Y)`, else `Crouch` when the crouched capsule
     fits, else blocked. This erodes walls by the soldier radius.
   - Excluded: soldier barriers (`blocks_soldiers() && contains_xz`),
     death regions, anything outside the play area.
   - Neighbours: 8-connected when the height step is at most 0.45 m
     (stairs and ramps up to roofs); diagonals need both orthogonal
     neighbours.
   - Off-mesh links: drops (one way, 0.45 to 3.5 m down, landing within
     1.5 m beyond the ledge), mantles (one way up, ledge at most 1.45 m),
     graph `jump` links between their hubs' cells. Graph `one_way` flags are
     a direction bias in the corridor graph, not hard rules (unverified
     editor flags).
   - Components: flood fill; keep those holding a hub walk point, a spawn
     point or a capture-region floor (drops sealed interiors and closed
     roofs).
   - Storage about 2 MB (`y` in cm as i16, flags, component). Cached at
     `out/nav/<mission>-<hash>.bin` (hash over colliders, config and
     generator version; `out/` is gitignored). Build under 3 s in release
     (rayon over rows), cache load under 50 ms.
2. **Corridor graph** (long trips and flanking): every `NavHub` snapped to
   the nearest walkable cell to `walk_point(i)` within its radius (failures
   reported); each soldier link validated by a bounded grid A* (at most 3x
   the straight distance; failures disabled and reported); auto-nodes by
   farthest-point sampling where no node is within 10 m (rooms, roofs, the
   docking-bay ring), connected to nodes within 25 m by validated grid
   paths. About 400 nodes; all-pairs next hops for O(1) "next node toward".
3. **Cover points** (section 4.5).

### 4.2 API (fixed in the skeleton, `battle_nav`)

```rust
NavConfig::from_movement(&MoveTuning) -> NavConfig   // cell 0.5, radius, heights, step, slope, drop 3.5, mantle
NavMesh::build(scene, world, cfg) / load_or_build(scene, world, cfg, cache_dir: Option<&Path>)
NavMesh::report() -> &NavReport            // cells, components, hubs snapped/failed, links, auto-nodes, covers, ms
NavMesh::find_path(&PathRequest, &dyn PathCost) -> Result<NavPath, PathError>
NavMesh::nearest_walkable(p, max_dist) / walkable_line(a, b)
NavMesh::node_count / node_pos / node_hub / nearest_node / node_route(from, to, extra: &dyn Fn(u32, u32) -> f32)
NavMesh::covers / cover(id) / covers_near(p, radius, &mut Vec<CoverId>)
NavMesh::random_point_near(centre, r0, r1, &mut SimRng)
PathRequest { from, to, links: LinkMask, max_expand }; PathCost { cell(at), node_edge(a, b) }; Shortest
NavPath { points: Vec<PathPoint { pos, kind: StepKind::{Walk, Crouch, Jump, Drop, Mantle} }>, length }
Follower::new(path, arrive_radius).steer(&SteerAgent, &NavMesh, &[Neighbor], dt) -> Steer
Steer { dir (world, horizontal), speed: SpeedMode, jump, crouch, status: FollowStatus }
FollowStatus::{Moving, Arrived, NeedRepath, Stuck(stage), Failed}
CoverPoint { pos, normal, height: CoverHeight::{Low, High}, peek: [Option<Vec3>; 3], protect: [[u8; 16]; 2], hint }
debug::nav_image(scene, nav, out) ; soak::walk(scene, world, nav, &SoakConfig) -> SoakReport
```

Skeleton: graph-only (one node per hub at its walk point, links as edges,
A* over hubs, straight-line follower, Cover hints untested, barrier-only
`walkable_line`, `nav_image` and `walk` report "not built yet").

### 4.3 Paths

- Long trips (over 40 m): corridor next hops, then grid A* in a window from
  the soldier to the second node ahead, re-planned as the soldier advances.
- Local and tactical trips (40 m or less): grid A*, octile heuristic, plus
  `PathCost::cell` (threat exposure), at most 6k expansions.
- Smoothing: greedy string pulling with `walkable_line` (a supercover line
  over cells with step checks); never across off-mesh steps.
- Budget: at most 6 A* searches per tick over all bots, queued; p99 under
  2 ms. Paths are deterministic (ties by cell index).

### 4.4 Following, stuck recovery, avoidance

- Carrot 2.0 m ahead (1.2 m on stairs and near off-mesh steps). Jump and
  mantle steps: arrive within 0.6 m, face, jump plus forward. Drops: walk
  off. Crouch steps: hold crouch.
- Stuck: progress along the path under 30% of the commanded speed over
  1 s raises stages: 1 at 0.75 s (jump plus a 1 m side step), 2 at 2 s
  (re-plan with +20 cost on the cells ahead for 20 s), 3 at 5 s (give up the
  goal), 4 at 12 s (warp to the last walkable path point, only out of every
  human's and enemy's sight and out of a fight; reported). Off the grid:
  path to the nearest walkable cell within 3 m.
- Avoidance (steering): neighbours within 4 m with time to closest approach
  under 1 s and miss distance under 0.8 m add a lateral term weighted `(1 -
  t*)`, preferring the right; in doorways the higher id yields for 0.4 s;
  idle friends in the path get a "make way" request. Cover claims (section
  5.6) stop clumping at the source.
- The physical layer is the simulation's soft separation (4.6).

### 4.5 Cover points

- Generation: cells next to a bullet-blocking surface, 16 short rays (1 m)
  at 0.9 m and 1.4 m above the floor: Low when blocked at 0.9 only, High
  when blocked at both. Peeks: a High point whose 0.7 m sideways offset is
  open; Low points peek over. Points within 1.2 m merge.
- The 249 Cover hints seed points (stances where present) and survive only
  if the geometry confirms them. Snipe hints become long-range hold spots.
- `protect`: per stance and 16 sectors (`cover::sector_of`: 0 along +Z,
  4 along +X), distance to the first bullet blocker in dm up to 3 m (the
  Killzone polar table): a cheap filter before the exact ray.
- Expected 2k to 4k points on tat2.

### 4.6 Soft separation (in the simulation, module M1)

For every pair of alive soldiers closer than `r_a + r_b` (0.7 m), found
with a spatial hash: push speed `min(gain * overlap, max_speed)` (6 /s, 2
m/s, `SeparationTuning`) along the horizontal axis between them, split
by speed (the faster mover yields less), applied as one extra
collide-and-slide move so nobody is pushed into a wall. Friends, enemies
and the player alike.

## 5. Combat AI (`battle-ai`)

### 5.1 Architecture

Layers, from Orkin's "move and play animations" observation (F.E.A.R.),
Isla's lesson on keeping deciders few and event-driven (Halo 2), and
Killzone's position evaluation:

- **Perception** (10 Hz staggered): the only `sensors()` caller; produces
  contacts and awareness (5.2).
- **Brain** (utility goals, every `think_period` plus events): goals score
  as products of response curves times a weight; the current goal gets
  +0.15 and a 0.8 s minimum commitment unless damaged. Damage, a new
  sighting, a post change or arriving re-score at once. A few hard gates
  first (enemy visible under 8 m: engage; reloading in the open with an
  enemy visible: take cover).
- **Action machine** (5 states): `Goto` (Follower), `Hold` (stance,
  facing, duration), `Peek(side)`, `Duck`, `Turn`.
- **Fight layer** (every tick, on top of any action): aim (5.4), trigger
  (5.5), fight movement (5.6).
- **Squads** (2 Hz) and the **team commander** (0.5 Hz) give orders the
  brain weighs against its own goals (5.7).

Goals:

| Goal | Scored from | Script |
| --- | --- | --- |
| `Capture(post)` | order, path distance, not under fire, post not ours | path to the region, hold the best cover point inside |
| `Defend(post)` | order, threat near the post | hold a cover facing the likely approach; patrol hubs and hints within 25 m |
| `Engage(target)` | target visible, health, ammo, range | stay, strafe, crouch at range; the fight layer shoots |
| `TakeCover` | under fire or exposed, cover within R | pick a position (5.6), tactical path, peek-fire-duck cycle |
| `Retreat` | health under `retreat_health` and under fire, or outnumbered 3:1 | break line of sight toward friends, wait for regeneration (6 s), return |
| `Reload` | clip under 30% and no target visible, or empty | duck or step out of sight, reload |
| `Investigate(contact)` | heard or told, nothing visible | walk to the last known position pre-aimed at it, check corners |
| `Flank(contact)` | squad order | alternate route (5.7), engage from the side |
| `Suppress(contact)` | squad order, seen within 4 s | bursts at the last known position, at most 1.5 s each |
| `Regroup` | over 25 m from the leader, no contact | path to the leader's slot |

### 5.2 Perception

- **Vision**: range 150 m at every level. Cone: half-angle 50 degrees at
  full rate, 50 to 80 degrees at 0.35x, nothing beyond, centred on the
  bot's view. Line of sight: rays from the eye to the target's chest, then
  head and pelvis if blocked, against bullet-blocking shapes
  (`SceneWorld::clear_line`; the invisible soldier-only walls do not block
  sight); `visible` = fraction of the three points. Culling before rays:
  distance, cone, a symmetric per-pair cache for 0.1 s.
- **Awareness** per target `a` in [0, 1]: `da/dt = 1 / t_notice` while
  visible, -0.3/s while not. At 1 the target is spotted: a contact and the
  reaction timer start.

  ```
  t_notice = notice_time * (1 + d / 35) * f_periph * f_stance * f_motion / visible
  f_periph = 1 inside 50 deg, 1 / 0.35 from 50 to 80 deg
  f_stance = 1.3 crouched, 1.0 standing
  f_motion = 0.7 moving over 2 m/s, 0.5 sprinting, 0.25 fired within 0.5 s, else 1
  ```

  A still, standing player at 30 m in central vision takes a normal bot
  0.35 x 1.86 = 0.65 s to notice; firing, 0.16 s.
- **Percepts are old**: positions come from the `History` snapshot
  `perception_lag` ago; velocity is an EMA (tau 0.15 s) of finite
  differences of those percepts.
- **Hearing** (previous tick's `Noise` events): gunshots 100 m with a clear
  straight line, 50 m blocked; footsteps run 18 m, sprint 28 m, walk 6 m,
  crouch 0; landings 15 m. Position error sigma `0.15 d + 2 m`, confidence
  0.5. A heard contact turns the head toward it; sight confirms.
- **Near misses** (`TeamView::events_of`): under fire, shooter direction
  +-10 degrees, suppression `s += 0.25` (decays 0.5/s). **Damage**:
  direction +-15 degrees (the HUD indicator's information), distance
  assumed 30 m.
- **Memory**: up to 8 contacts (`perception::Contact { soldier, pos, vel,
  last, source: Seen | Heard | Told | Hit, confidence, visible_now }`).
  Seen contacts kept `memory_seen`, heard 6 s; a lost contact extrapolates
  for at most 1 s.
- **Squad sharing**: sightings reach squad mates as `Told` after
  `callout_delay` with +-2 m error. The commander gets a decayed union.

### 5.3 Reaction

On spotting, `t_react ~ LogNormal(mean reaction_mean, sd 0.25 mean)`;
x0.6 when pre-aimed (target within 10 degrees of the view), x0.7 when in a
fight within 5 s, x0.5 re-acquiring the same target lost under 2 s ago.
During the reaction the bot keeps doing what it did; turning to a target
behind costs real view time on top (5.4c).

### 5.4 Aim: human-like, never better than the percepts

The bot moves `Aim` like a mouse, through `SoldierInput::look`.

**(a) Aim point**, from delayed percepts only:

```
P_aim = p_seen + v_est * (perception_lag + d / bolt_speed) * lead + zone_offset
```

Chest by default; head on head-aim engagements (`head_chance`, under 30 m,
target under 2 m/s); the visible sample point when the chest is hidden.
`bolt_speed` from `MatchView::classes()`.

**(b) Error** `e` (2D, degrees), an Ornstein-Uhlenbeck process per axis
(slow wobble, not jitter), theta = 0.30 s:

```
e += (-e / theta) dt + sigma(t) sqrt(2 dt / theta) N(0, 1)
sigma = sigma_floor + sigma_acquire * exp(-tau / converge_time)
      + k_target_motion * |omega_target|          deg/s, from percepts
      + k_self_motion * |v_self| / run_speed
      + k_turn * |omega_view| / 100
      + k_suppression * s
sigma_vertical = 0.6 sigma
```

`tau` is the time tracking this target (reset on a switch, halved on a
short loss). On acquiring: `e0 = -unit(omega_target) * |N(1, 0.3)| * 0.7 *
sigma_acquire * (1 + turn_needed / 90) + N(0, 0.5 sigma_acquire)`: bots
start trailing a moving target and converge. When hit: `e += random_unit *
flinch`, `tau -= 0.3 s`.

**(c) The hand**, a second-order spring with a speed limit:

```
desired = angles(P_aim - eye) + e
err = wrap(desired - view)          view includes recoil: recoil is a disturbance
a   = omega_n^2 err - 2 zeta omega_n w
w   = clamp(w + a dt, |w| <= max_turn_rate)
look = w dt                         (SoldierInput::look, through Aim::look)
recoil: each shot's kick is queued; after recoil_delay, look -= recoil_comp * kick
```

Flicks overshoot a little and settle, big turns take real time, and long
sprays climb because the spring only partly rejects sustained recoil.

**(d) Sanity check** (60 damage, 400 HP: 7 torso hits; torso radius 0.2 m
is 0.46 degrees at 25 m): a normal bot (sigma 0.7) on a still target at 25
m lands about half its shots, about 3 s to kill with bursts; on a target
strafing at 5.25 m/s (12 deg/s, sigma about 1.5) about 30%; elite on a
still target (sigma 0.3) about 85%. These are targets for the duel bands
(section 7), not results.

### 5.5 Trigger

- Only at Seen contacts after the reaction time. Suppression (an order)
  may fire at a last known position seen within 4 s, at most 1.5 s per
  burst, never at a contact the bot has not seen, heard or been told of.
- Gate on what the bot believes (it does not know `e`): fire when
  `|desired - view| < fire_gate * r_torso + 0.3 deg` (`r_torso` the torso's
  angular radius), and only within `max_engage_range`.
- Bursts by distance: under 12 m 8 to 16 shots, 12 to 30 m 4 to 8, 30 to
  60 m 2 to 5, over 60 m 1 to 3. Pause `bloom_recover_delay +
  burst_discipline * bloom / bloom_recover_rate`; elite ends a burst early
  once the current spread exceeds 1.5 `r_torso`.
- ADS beyond `ads_min_range` and not sprinting, with `ads_chance` per
  engagement; the player's `ads_time` and movement penalty apply.
- Never fire when the line passes within 0.5 m of a friend's capsule.

### 5.6 Fight movement and cover

- Strafe in the open, reversing every `U(0.4, 1.2)` s, checked with
  `walkable_line` 1.5 m ahead (never off a roof). `counter_strafe` levels
  stand still during bursts beyond 20 m (the weapon's `hip_move` spread
  makes moving shots worse, for bots as for the player).
- Crouch in a static fight beyond 20 m out of cover with `crouch_chance`.
  Jump only for `combat_jump` (elite, hurt, close).
- **Position evaluation** (Killzone): candidates are cover points within
  `cover_radius` by path distance (at most `cover_candidates`) plus 12 ring
  samples; points claimed by friends are removed (a claim lasts while the
  claimant holds it).

  ```
  score = 3.0 cover_from_primary(stance)   protect-table filter, then one ray
        + 1.5 fire_from_peek               a peek pose sees the primary threat
        + 1.0 in_range(15..40 m)           1 inside, to 0 at 5 m and 70 m
        + 1.0 cover_from_others            fraction of other known threats
        + 1.0 (1 - path_dist / R)
        + 2.0 inside_objective             Capture and Defend only
        + 0.5 spacing                      3 m or more from friends
        + 0.5 outside_friendly_fire_lines
        + w_flank flank_angle              Flank only
  ```

  The pick is a softmax over the top 5 with `position_temperature`. If the
  best has no cover term, the bot does not run to an open spot.
- Tactical path cost: `PathCost::cell = exposure_weight * exposed(p)`,
  exposed meaning a remembered threat has line of sight to the chest at p
  (lazy, cached per cell and threat for 0.5 s, only in the local window).
- Fight from cover: `Goto(cover)`, hold crouched; `Peek(side)` (stand up for
  Low, side-step for High), ADS, 1 to 3 bursts, exposed `U(0.6, 1.8)` s
  (shorter when hurt), sides and heights at random, never the same three
  times running; `Duck` for `U(0.8, 2.5)` s, reload under 40%. Leave when a
  threat can see the hidden pose (flanked), when hurt below
  `retreat_health`, on an Advance or Flank order, or when the objective
  needs the bot inside a region.
- `cover_chance`: the chance of taking cover at all when under fire.

### 5.7 Squads, commander, objectives

- Squads of 4 (Empire with the player: six of 4 and one of 3; Rebels seven
  of 4). A leader (rotates on death), shared memory, an order
  (`Attack(post)`, `Defend(post)`, `Regroup(pos)`), at most one squad
  behaviour. Out of combat, members follow the leader's path in loose slots
  3 to 6 m behind and aside.
- Squad behaviours (F.E.A.R.'s, as orders the bots weigh, 2 Hz):
  `GetToCover` (one suppresses, the others move), `AdvanceCover`
  (leapfrog toward the objective), `Flank` (contact static 4 s or more,
  3 or more alive), `Regroup`.
- Flanking route: the primary corridor route to the contact's area; A*
  again with that route's edges x4 and edges whose nodes the contact can
  see x3 (`NavMesh::node_route` with `extra`); accept when the final
  approach is at least 60 degrees off the direct line and the length at
  most 2x. One or two flankers take it with the tactical cost on; abort if
  the contact moves over 10 m. `flank_chance` per opportunity.
- Commander (per team, 2 s, public plus team knowledge):
  attack value of a post we do not hold `1.0 + 1.5 * (capturing makes the
  enemy bleed) + 1 / (1 + path_dist / 100 m) - 0.3 * known_defenders - 0.4 *
  squads_assigned`, times the mission's `aggressiveness` when set; defend
  value of an owned post `threat (known enemies within 40 m) + 0.5 *
  frontline`. Greedy: one squad per threatened post first, the rest attack;
  at most 3 squads per post; at least one squad defends while we hold 3 or
  more posts; assignments last 20 s unless the post changes hands.
- Objective focus: inside a capture region with enemies around, cover
  inside the region scores x2, so posts change hands instead of being
  abandoned for kills.
- Spawn choice: owned, uncontested posts (`ConquestState::can_spawn`)
  nearest to the squad's objective by corridor distance; ties by the bot's
  stream.

### 5.8 Difficulty (`battle_ai::profile::BotProfile`)

One struct per level; built-in numbers in `BotProfile::for_difficulty`,
overrides in `crates/battle-ai/assets/difficulty.ron` (only changed
fields, per level). Default normal; per team `--difficulty
imp=hard,all=normal`. No level changes vision range, line of sight,
hearing radii, the weapon, health or bolt speed.

| Field | easy | normal | hard | elite |
| --- | --- | --- | --- | --- |
| `notice_time` (s) | 0.50 | 0.35 | 0.25 | 0.20 |
| `perception_lag` (s) | 0.15 | 0.11 | 0.08 | 0.06 |
| `reaction_mean` (s) | 0.60 | 0.40 | 0.28 | 0.20 |
| `callout_delay` (s) | 1.2 | 0.7 | 0.5 | 0.4 |
| `memory_seen` / `memory_heard` (s) | 8 / 6 | 15 / 6 | 15 / 6 | 20 / 6 |
| `lead` | 0.3 | 0.6 | 0.8 | 0.95 |
| `sigma_floor` (deg) | 1.2 | 0.7 | 0.45 | 0.3 |
| `sigma_acquire` (deg) | 6.0 | 4.0 | 3.0 | 2.0 |
| `converge_time` (s) | 1.0 | 0.6 | 0.4 | 0.3 |
| `k_target_motion` (deg per deg/s) | 0.10 | 0.07 | 0.05 | 0.035 |
| `k_self_motion` (deg at run speed) | 2.5 | 1.8 | 1.2 | 0.8 |
| `k_turn` (deg per 100 deg/s) | 0.8 | 0.6 | 0.4 | 0.3 |
| `k_suppression` (deg per unit) | 2.0 | 1.5 | 1.0 | 0.6 |
| `flinch` (deg) | 3.0 | 2.5 | 2.0 | 1.5 |
| `omega_n` (rad/s) / `zeta` | 8 / 0.9 | 12 / 0.85 | 16 / 0.85 | 20 / 0.8 |
| `max_turn_rate` (deg/s) | 180 | 300 | 450 | 600 |
| `recoil_comp` / `recoil_delay` (s) | 0.4 / 0.18 | 0.6 / 0.14 | 0.75 / 0.11 | 0.85 / 0.09 |
| `fire_gate` (torso radii) | 3.0 | 2.0 | 1.5 | 1.2 |
| `burst_discipline` | 0.2 | 0.5 | 0.8 | 1.0 |
| `ads_min_range` (m) / `ads_chance` | 25 / 0.4 | 15 / 1 | 12 / 1 | 10 / 1 |
| `head_chance` | 0 | 0.05 | 0.15 | 0.30 |
| `max_engage_range` (m) | 45 | 60 | 80 | 100 |
| `think_period` (s) | 0.6 | 0.4 | 0.3 | 0.25 |
| `position_temperature` | 0.35 | 0.2 | 0.1 | 0.05 |
| `cover_radius` (m) / `cover_candidates` | 8 / 24 | 12 / 40 | 15 / 56 | 18 / 64 |
| `cover_chance` | 0.4 | 0.7 | 0.9 | 1.0 |
| `exposure_weight` | 0 | 1.5 | 3 | 3 |
| `flank_chance` | 0 | 0.5 | 1 | 1 |
| `retreat_health` | 0.2 | 0.35 | 0.4 | 0.45 |
| `crouch_chance` | 0.1 | 0.3 | 0.6 | 0.6 |
| `counter_strafe` / `combat_jump` | no / no | no / no | yes / no | yes / yes |

For scale (B's source, a modified community copy of a CS:GO
`botprofile.db`, not stock): reaction 0.7 / 0.5 / 0.3 / 0.2 s and initial
aim spread 20 / 6 / 2.2 / 1.2 degrees for easy to expert. Starting points;
the lab tunes them.

### 5.9 Public API (fixed in the skeleton)

```rust
AiSettings { difficulty: [Difficulty; 2], seed, profile_path: Option<PathBuf> }; AiSettings::from_setup(&MatchSetup)
Brains::new(&MatchView, Arc<NavMesh>, AiSettings) -> Brains        // impl battle_sim::Agents
Brains::debug(id) -> Option<BotDebug>   // difficulty, goal, action, target, awareness, contacts, path, cover, aim_error, reacting
Brains::profiles() / set_profiles(Profiles) / nav() / profile_error()
profile::{BotProfile, Profiles}; perception::{Perception, Contact, Source}
duel::{DuelConfig, DuelTarget, DuelReport, run_duel}
```

Skeleton: bots stand where they spawn and spawn at the first usable post;
the profile tables, the override file and the source test are real.

## 6. Conquest, spawning, HUD

### 6.1 Rules (`battle_sim::conquest`, module M1)

`ConquestState { posts: Vec<PostState>, rules: Vec<PostRules>, tickets: [u32;
2], bleed_clock, bleeding, defeat: Option<(TeamId, f32)>, outcome, time }`;
`PostState { owner, charge, charging, contested, present: [u8; 2] }`;
`PostRules { capture_time, neutralize_time, bleed_value }` (from
`CommandPost::capture_time`/`neutralize_time` when read, else
`ConquestTuning`: 10 s and 12 s).

- Capture multiplier with `n` capturers: `m(n) = min(1 + 0.5 (n - 1), 3)`
  (`extra_capturer_rate`, `max_capture_rate`; our choice).
- Both teams inside: contested, nothing changes (`PostContested`).
- Enemies alone on an owned post: `charge` falls from 1 over
  `neutralize_time / m`; at 0 the post is neutral (`PostNeutralized`).
- One team alone on a neutral post: first drains another team's progress,
  then `charge` rises over `capture_time / m`; at 1 captured
  (`PostCaptured`, `score.captures` for those inside).
- The owner alone on a partly drained post restores it at the capture rate.
- Nobody inside: `charge` returns toward the owner's state (1 if owned, 0
  if neutral) at `idle_return_rate` (0.1/s).
- `PostCharge` at most 4 times a second per post while it changes.
- Tickets: -1 per death while above 0; 0 loses (skeleton: real).
- Bleed: when the opponent's held bleed value exceeds half the total, one
  ticket every `1 / bleed_rate` s (3 s); `Bleeding` on change.
- Defeat timer: with `multiplayer_rules`, when every post belongs to one
  team, `defeat_timer_seconds` (20 s) then the loser's tickets go to 0;
  cancelled when any post changes (`DefeatTimer`).
- Time limit (none on tat2): the team with more tickets wins, equal is a draw.
- `MatchOver(Outcome { winner, reason: Tickets | Posts | TimeLimit, at })`;
  after it `step` does nothing.

### 6.2 Spawning

- A soldier may spawn at a post its team owns with no enemy inside
  (`can_spawn`), at a spawn point with no soldier within 1 m where the
  standing capsule fits. The bot picks the post (`Agents::spawn_choice`),
  the simulation picks the point: round-robin per post in the skeleton;
  M1 makes it prefer points no enemy can see (a spawn rule of the game,
  the same for the human, not bot knowledge).
- At most `units` alive per team; the match starts with bots spawning in
  waves over 3 s (`start_wave_seconds`), round-robin over owned posts.
- Respawn wait 5 s for everyone. A team without posts cannot spawn but
  fights on with whoever is alive.

### 6.3 HUD and flow (module M4, egui)

- Top bar: both teams' tickets with a bleed arrow; six post pips (blue
  friendly, red enemy, white neutral, a ring for charge, flashing when
  contested); the defeat timer banner.
- Minimap, bottom right, 220 px: the `tat2_map` texture (512x512 L8 in
  `tat2.lvl`, read with `swbf_assets` in `battle`), north-up. The mapping
  starts as terrain extent to uv (`u = (x - x0) / w`, `v = (z - z0) / h`,
  +Z down as the texture) and is only called right after a screenshot with
  post icons drawn over the texture lines them up with the posts' real
  positions. Friendlies as chevrons; enemies only while some friendly sees
  them (the team knowledge bots have); posts with charge rings; the player
  as an arrow.
- Friendly markers: chevron within 40 m, name within 25 m with line of
  sight (one ray per friend at 5 Hz).
- Kill feed: 5 lines for 5 s, `killer [E-11] victim`, headshot mark,
  capture and neutralise lines.
- Spawn screen at the start and after death: the large map, owned posts
  clickable (keys 1 to 6), countdown, Enter or Space to spawn
  (`request_spawn`).
- End screen: winner and reason, ticket curves, scoreboard (kills, deaths,
  captures, accuracy), Enter to restart, Esc to quit.
- Posts: tint the post model and add a coloured light and beam; the
  hologram (`CommandPost::holo_model`) once battle-scene loads it, else the
  light column.
- F3 tuning overlay as today; F4 AI debug: paths, cover points, the navgrid
  near the player, the selected bot's goal, awareness bars, sigma, reaction.
- Friendly fire off.
- Command line (parsed in the skeleton): `--units`, `--tickets`,
  `--difficulty`, `--seed`; M4 adds `--spectate` (free camera, no human,
  identical to a lab match for the same seed) and `--bots off`.
- Script actions to add: `spawn <post>`, `post <cp> <team> <charge>`,
  `difficulty <team> <level>`, `bots on|off`, `follow <soldier>`.

## 7. Headless lab (`battle-lab`)

```
battle-lab run [--arena | --mission tat2g_con] [--lvl-dir DIR] --seeds 1..16 --jobs 8 [--threads 0]
               [--units 28] [--tickets 150] [--difficulty imp=normal,all=normal]
               [--minutes 30] [--tick-hz 120] [--hitboxes rig|mannequin] [--out out/lab/run.json]
battle-lab duel --difficulty hard --range 25 --target still|strafe|run --trials 200 --seed 1
battle-lab walk [--arena | --mission ..] --walkers 56 --minutes 10 --seed 1
battle-lab compare REPORT BASELINE [--bless]
battle-lab nav-image [--arena | --mission ..] --out out/nav/tat2.png
```

`Lab::arena()` / `Lab::mission(name, lvl_dir)` load once (no render data)
with `SceneWorld` and `NavMesh`; `run_match(&Lab, &RunConfig, seed) ->
MatchReport` plays to the outcome or the time cap. `duel` lives in
`battle_ai::duel`, `walk` in `battle_nav::soak`, `nav-image` in
`battle_nav::debug`; the lab only dispatches. In the skeleton `run` works
(bots stand), the others say "not built yet" and exit with code 2.

Metrics per match, aggregated by team and difficulty (`metrics::Metrics`;
the skeleton counts spawns, shots, kills, captures, stuck stages, first
damage and 5 s ticket samples):

| Area | Metrics |
| --- | --- |
| Outcome | winner, reason, duration, ticket curves, post ownership timeline, captures and neutralisations per team, bleed seconds, defeat timer starts, post flips per 10 min |
| Combat | kills, deaths, K/D by difficulty; shots, hits, accuracy by range band (0-15, 15-40, 40-80, 80+ m) and target motion; headshot share; time to kill; reaction (`AgentNote::Reacted`); time to first contact and first damage; engagement length; damage taken in cover vs exposed; share of fight time in cover; suppression shots; teamkills (0) |
| Fairness | omniscience audit: ticks where a bot's view stays within 5 degrees of an enemy it has no contact for, held over 0.5 s (target 0); shots at enemies never perceived (0) |
| Navigation | stuck events by stage and position, warps, path failures, path length over straight distance, overlap seconds between soldiers, kill-zone deaths |
| Spawning | deaths within 3 s of spawning, spawns per post |
| Cost | sim ms per tick (mean, p99), AI ms per tick, rays per second, A* expansions per second, speed (x real time) |

Regression tests:

1. Always (test arena, no install): two runs of a seed give the same
   `state_hash` sequence; `threads 0` equals `threads 8`; 8 v 8 with 50
   tickets over 5 seeds all finish within 15 min of game time with kills
   and captures; warps, teamkills and omniscience 0; every rule test of
   section 6.1.
2. Install-gated (`#[ignore]`, `cargo test --release -p battle-lab --
   --ignored`), tat2: normal vs normal over 6 seeds all finish; each team
   captures at least once over the seeds; median match 8 to 25 min; at most
   2 warps per match; median first contact 15 to 90 s; normal accuracy 15
   to 40%. Hard Empire vs easy Rebels over 5 seeds: Empire wins at least 4
   with K/D at least 1.5. Mirror over 10 seeds: each side wins 20 to 80%
   (the map is asymmetric).
3. Baselines: `crates/battle-lab/baselines/tat2g_con.ron` (numbers only)
   with bands; `compare` fails outside them; `--bless` rewrites it, in the
   same commit as the change that explains it.
4. Duel bands (accuracy, static 25 m / strafing 25 m, +-7 points):
   easy 25% / 12%, normal 45% / 28%, hard 65% / 40%, elite 80% / 50%;
   median reaction within `reaction_mean` +- 0.1 s; monotone across levels.
   These bands predate T2 (section 13): a duel trial ends at the kill, so
   with 160 HP riflemen (3 hits) a larger share of its shots fall in the
   aim's acquisition. Measured after T2 at 25 m against a still target:
   normal 30.7%, elite 49.6% (before T2: 45.3%, 66.8%); reaction is
   unchanged. Comparable bands need a fixed window of shots or a target
   that cannot die.

## 8. Work split

The skeleton is on master. Four modules then work in parallel worktrees,
each owning whole directories, merged in the order M1, M2, M3, M4 (each
rebased on the previous), followed by an integration and tuning pass.

| Module | Owns | Must not edit |
| --- | --- | --- |
| M1 `sim-core` | `crates/battle-sim/**`, `crates/battle-scene/**`, `crates/battle-lab/**` | `battle-nav`, `battle-ai`, `battle`, `docs/`, README |
| M2 `navigation` | `crates/battle-nav/**` | everything else |
| M3 `combat-ai` | `crates/battle-ai/**` | everything else |
| M4 `game-hud` | `crates/battle/**` (sources, assets, scripts, manifest), the README "Battle" section | everything else |

Interface rules (so nobody needs to talk):

- The public items of the skeleton are frozen: no module changes or
  removes a public item another module uses. Additions inside your own
  crate are fine.
- Code outside `battle-sim` builds `battle-sim` structs with `..Default::default()`
  where a `Default` exists (`SoldierInput`, `MatchOverrides`, `MatchConfig`,
  `SimTuning` and its parts) and matches `MatchEvent` with a wildcard arm,
  so M1 may add fields and variants.
- Behaviour not yet built by another module is consumed through the
  skeleton's stubs: M3 and M4 run against graph-only navigation and a
  match without bolts until M1 and M2 merge. Tests that need the real
  thing are written against the frozen API and marked `#[ignore]` until
  the integration pass if they cannot pass on the stubs.
- `docs/` belongs to the integration pass; modules report numbers in their
  final message instead.

## 9. Risks

| Risk | Mitigation |
| --- | --- |
| Controller cost (89 to 96 us per walking step measured by B) | Parallel phases, controller optimisations with unchanged movement tests, AI below 120 Hz; a nav fast path behind a flag as the last resort; measured in the lab every run. |
| Rendering 56 skinned rigs plus shadows (unmeasured) | M4's first milestone is the 56-soldier bench; distance shadow cut-off, culled-rig pose skipping, lower animation rate for distant rigs (drawing only). |
| `SceneWorld` differs from avian | Parity with `ShapeWorld` passes on the arena and tat2; the app keeps `AvianWorld` behind `CollisionWorld` if M4's play-test finds a difference. |
| Navgrid mistakes (roofs, sealed interiors, steep stairs) | Component pruning, hub and link reports, the walker soak with the real controller, the looked-at picture. |
| Unverified original flags (one-way, jump, hint types) | Treated as hints, validated by grid paths and the soak. |
| Bots feel like aimbots or like targets | Percepts from history, OU error, the spring hand and partial recoil compensation through the player's own weapon rules; duel bands; play-test checklist below; `difficulty.ron` reloads. |
| Bots cheat | `TeamView` vs `Sensors`, the source test, the omniscience audit on every lab run. |
| Stalemates or passive teams | Commander pressure and objective weights; post flips and match length bands in the tests. |
| Spawn camping | Posts unusable with enemies inside, points out of known enemies' sight, spawn-death metric. |
| Determinism breaks | Per-soldier streams, id-order merges, no hash-map order, hash tests on every run. |
| Conquest numbers partly assumed | All in `ConquestTuning`, marked as our choices; compared with the original game later. |
| Merge conflicts | Whole-directory ownership, frozen API, additive-only rules, docs by the integration pass. |

Play-test checklist ("feels human"), checked against a metric where one
exists:

1. First shots trail a moving target, then converge.
2. Bots miss more while you strafe and while they run.
3. Sprays climb and are only partly corrected.
4. A bot surprised from the side takes visible time to turn and react.
5. Hurt bots break line of sight and come back later.
6. Bots peek from different sides of cover.
7. Squads push posts together, one suppressing while others move.
8. Flanks go around buildings, never through walls.
9. No bot tracks you through a wall you have not been heard behind.
10. Bots stand inside capture zones, so posts change hands.

## 10. Sources

Read by the proposals' authors:

- J. Orkin, "Three States and a Plan: The A.I. of F.E.A.R.", GDC 2006.
- D. Isla, "Handling Complexity in the Halo 2 AI", GDC 2005.
- R. Straatman, W. van der Sterren, A. Beij, "Killzone's AI: dynamic
  procedural combat tactics", 2005 (read by A; B could not open it).
- A modified community copy of a CS:GO `botprofile.db` (B).
- crates.io and docs.rs pages for landmass, bevy_landmass,
  oxidized_navigation and rerecast; parry 0.31's `Bvh` source.

Booth's Counter-Strike bot talk (GDC 2004) could not be read by either;
nothing here relies on it.

## 11. Integration (2026-11-04)

The four modules merged in order (sim-core, navigation, combat AI, game
and HUD); one conflict (`Match::debug_place` and `debug_soldier_mut`,
both kept). What changed while wiring them into one match:

- **Paths to points in the air.** A capture region's centre hangs at half
  the box's height (6.5 m over cp3's floor), and squad slots can fall off
  the navgrid: about 10,000 failed path searches per match, one per tick
  per bot retrying. `goto` now snaps the destination (itself, else the
  floor under it, else the nearest walkable point within 8 m) and does not
  search the same failed destination again for 1 s: about 10 failures per
  match, and the AI's share of a tick fell by a quarter.
- **Stage 4 stuck recovery (warp).** `SoldierInput::warp` (bots only, only
  where the standing capsule fits). A bot that gives up a second goal at
  the same spot (stage 3 twice within 1.5 m) warps to the nearest walkable
  point when no human and no enemy could see either end
  (`perception::hidden_from_witnesses`). Before it, bots wedged behind the
  cantina's booths (x 23 to 37, z 59) stayed there for minutes, giving up a
  goal every 10 s; now about 0.3 warps per match.
- **Flanking on a dense corridor graph.** With the real corridor graph
  (hubs plus auto-nodes, edges up to 25 m) the alternative route beside
  the primary one still came at the contact head on. Edges in front of
  the contact (an end or the middle within 45 degrees of the squad's
  bearing, on the contact's half of the way) now cost 4x as well.
- **The omniscience note** is decided when the trigger is pulled (the
  contact of a target killed by that shot is gone a tick later). The
  lab's independent audit now accepts sight from team mates (callouts),
  pelvis and both directions of a line (as perception does), gunshots the
  shooter could hear, and any known enemy near the shot's line, over the
  longest memory (20 s): a median of 1 flagged shot per match remains (at
  most 6 over 20 matches; for example shots at enemies only heard
  walking, which the audit does not model).
- **Tests written against the stubs**: bots now walk off their spawn
  points (every soldier spawns), the duel puts a soldier the last trial
  killed back on its mark, and the arena tests expect what a real fight
  on a tiny map gives (posts rarely fall there; captures are measured on
  tat2).
- **The app**: the benchmark spawns with the real brains (the stub-era
  round-robin spawning is gone); scripts gained `aim` and fast-forward
  `slowmo` (up to 8); `battle-lab trace` lists a seed's kills, captures
  and bots in cover, which a spectated seed replays exactly (tested by
  `battle/tests/lab_parity.rs`).

Measured on Mos Eisley, normal against normal, against the design's
guesses (section 7): first contact about 9 s (guessed 15 to 90 s: the
posts are close), median match about 9 to 10 minutes (8 to 25), accuracy
of all shots 10 to 14% (hoped 15 to 40%; 29% within 15 m, 20% at 15 to
40 m), fighting bots at their cover spot about 64% of the time (30% or
more). The lab's tat2 bands were set to the measured numbers. The
Rebels win about three matches in four: they hold more posts, so the
Empire bleeds, although the Empire kills more.

## 12. Review fixes (2026-11-04)

Three reviews (code, AI behaviour, playing it) found the bots hiding,
shooting walls and sometimes trapped, and the HUD leaving the player to
guess. What changed, and where the build now differs from sections 4 to 7:

- **Cover only for a real threat (5.6, 5.7).** A squad ordered
  `GetToCover` for any contact under 3 s old at any distance, so with 56
  soldiers some squad was always in cover: bots spent 60% of their time
  in the take-cover goal, ducking and peeking at nothing. Now only a
  threat does it: a contact within 40 m of a member that is shooting at
  the squad (a member under fire) or has a clear line to a member. A bot
  not under fire itself weighs the squad's cover order below its
  objective, a visible enemy within 25 m is fought rather than ducked
  from (unless the bot is hurt), and the take-cover goal ends after 3 s
  without a visible enemy, a near miss or a shot of its own (12 s at
  most). Take cover is now about 25% of the time and the objective 62%
  (was 30%).
- **Lines of fire (5.5).** Before each burst and each shot of a burst a
  bot casts one ray along its own aim and holds fire when the world stops
  it within 85% of the distance (it sees its own line). Suppression needs
  that line to the suppressed spot too, the squad picks a suppressor with
  a line, and a suppressor without one gives up after 1 s. Shots into a
  wall within 2 m of the muzzle fell from 9% of all shots (1,325 per
  match, mostly suppression from behind cover) to 0.1%.
- **Peeks that see (5.6).** A spot's peek poses are now the same ones its
  score was given for (the cover point's left and right poses when it has
  both), and a bot peeks only to a side whose standing eye has a clear line
  to the threat's last known position; with none it picks another spot.
  Side peeks with a target: 10% before, 91% now.
- **Trapped bots (4.4).** A bot standing off the navigation data (under
  cp7's deck, on a roof, on the arena wall) failed every path search, went
  idle and never reached the stuck stages, which only run while walking:
  one bot failed 12,323 searches in one match. After three failures from
  the same spot it now warps to the nearest walkable floor within 12 m
  where nobody sees either end, or else walks (drops) straight there. The
  most failures by one bot in a match: 12.
- **Ghost contacts (5.2).** A callout still on its way when its enemy died,
  or a sighting from the lagged snapshot of the moment before the death,
  brought dead enemies back as contacts for up to 20 s (300 bot-and-ghost
  pairs in 4 minutes). Perception now drops every contact whose soldier the
  public roster shows dead, every tick, and sight skips enemies dead now.
- **Noticing (5.2, 5.3).** Within 15 m an enemy at least half visible is
  noticed within `notice_time x (1 + d / 15)` wherever it is in the cone,
  and enemies near the direction the last hit or near miss came from are
  noticed 3x faster for 2 s. The snapshot's `firing` flag lasts 0.25 s
  whatever the tick rate (it counted ticks).
- **Turning (5.4).** Looking around without a target turns at most
  200 deg/s (elite bots flicked 600 deg/s at sounds and waypoints); fights
  keep the profile's rate.
- **Fight movement (5.6, 5.8).** `counter_strafe` is now a chance per fight
  (0.3, 0.6, 0.85, 1.0 from easy to elite) of stopping to shoot beyond
  12 m, and `max_engage_range` is 45, 55, 65 and 75 m (was up to 100 m:
  elite bots fought at range and captured half as much).
- **Commander (5.7).** An owned post that is being drained or contested
  (public: the HUD shows it) counts as threatened even when nobody saw the
  capturers, so back-capping draws a defender; an enemy post near the
  team's own (the front line) is worth more than a distant empty one, and
  known defenders count only beyond a squad's worth.
- **Cost.** Tactical paths only weigh threats within 60 m of either end,
  and one search casts at most 400 exposure rays. Without that the more
  mobile bots raised the AI's share of a tick by 40% and the step's 99th
  percentile from 4 to 6 ms; with it both are back where they were.
- **Rules.** A human's spawn choice of a post the team can no longer spawn
  at is dropped (the spawn screen said "Spawning at cp1..." forever and
  the benchmark's auto-spawn stalled). Tickets of 0 are raised to 1. A
  spawn point facing a wall within 3 m turns to the most open of 16
  headings.
- **HUD (6.3).** Posts are "Post 1" to "Post 6" everywhere; markers over
  the posts in the world (pip, number, distance, held at the screen's
  edge); a capture bar while standing in a post; the bleed and defeat
  messages in words, red when your team is losing; the crosshair red over
  an enemy and blue over a friend, with the name after a quarter second;
  who killed you on the death and spawn screens; your feed lines
  highlighted; friendly names nearest first without overlap; a soft hurt
  vignette; the minimap's enemies from the friendly bots' own perception
  plus the player's view (no more up to 784 rays in one frame); no rifle
  over the end screen; friends right against the camera not drawn; the
  font atlas warmed at start; rebel kills show the A280. The world's point
  lights fade out near the camera: they lit the first-person rifle pink at
  an enemy post and green in firefights whatever their render layers.
- **Sound.** Friends' and enemies' rifles sound different, bolts passing
  close whiz, posts captured, lost or neutralised and the defeat timer
  have stingers, and at most ten other rifles play at once.

The lab measures what the reviews measured: `Metrics::behaviour` samples
every bot's goal and action twice a second, `wall_shots`, `snaps` (view
turns over 120 degrees in 0.25 s) and `max_path_failures_one` are counted,
and time to kill now counts from the first hit since full health (it
counted from the first hit since spawning: about 30 s). The tat2 regression
test bands take cover to 10 to 35% of the time, the objective to at least
40%, side peeks to at least half with a target, wall shots to 1% and path
failures by one bot to 50 per match.

Not changed, by decision: the hitbox capsules. They follow the models (95%
of each part's vertices inside), so the stormtrooper's helmet is a 0.21 m
sphere against the rebel's 0.15 m head and the rebel's chest capsule
covers his backpack. The Rebels land about twice the Empire's headshot
share and the Empire about 4 points more accuracy with the same AI. Evening
them out is a gunplay decision for play-testing.

## 13. Tactical gunplay, T1 and T2 (2026-11-04)

`docs/design/tactical-brainstorm.md` (milestones T1 "crisp blasters" and T2
"lethal and fair", with the decisions of its section 8) changed the rifle
both bots and players fire, so the bots changed with it. Where the build
now differs from sections 5 and 7:

- **The weapon (`battle_sim::weapon`, `tuning`).** Shots bunch toward the
  cone's centre; base spread hip 0.45 / ADS 0.02 degrees, first shot x0.8
  after 0.25 s; bloom recovers between shots (0.12 s, 3 deg/s) as a
  function of the time since the last shot, so the cone is the same at
  any tick rate, and a pause recovers it at that rate (it is not wiped);
  moving costs nothing below a quarter of run speed, then up to 3.0
  degrees from the hip at run speed and 1.2 aimed at the fastest aimed
  speed (`ads_move_speed`, 0.6 of run speed). Riflemen have 160 HP. Each faction's rifle
  is a class block over the shared numbers (`SimTuning::classes`, applied
  after the original unit numbers): the E-11 60 damage, head x2, falloff
  from 40 m to x0.8 at 80 m, light bloom and recoil; the A280 75 damage,
  head x2.5 (a one-shot headshot), heavier bloom and recoil.
- **Hitboxes (`soldier::hitbox`).** Every head is a 0.16 m sphere; torso
  vertices more than 0.18 m behind their joint are gear (the rebel's pack)
  and left out; the trunk stands upright and is at most 0.22 m thick. From
  the front the rebel is now 9% bigger than the trooper (was 26%).
- **Stopping to shoot (5.5, 5.6).** `counter_strafe` is now a chance per
  fight (0.55, 0.8, 0.95, 1.0) of stopping before every burst at any range,
  not only beyond 12 m: the trigger holds until the bot is under a quarter
  of run speed, or for `stop_wait` (0.08, 0.2, 0.3, 0.4 s) at most. Hard
  and elite bots tap the opposite key (`counter_tap`), the others let go.
  The stop starts once the sights are within four fire gates of the
  target, so it overlaps the end of the aim as a player's counter-strafe
  does. A stop also stops a bot walking to its objective; the path
  follower is told (`Follower::hold`) and neither stuck watch counts it.
- **Bursts and head aim by rifle (`BotRifleTuning`, the class block's
  `bots`).** Burst lengths within 12 m, 12 to 25 m and beyond 25 m: E-11
  6-10, 4-8, 4-6; A280 3-5, 2-3, 1-2 (taps). The pause after a burst is
  the weapon's own time to recover `burst_discipline` of the bloom
  (`WeaponState::time_until_bloom`), times the rifle's per-level
  `pause_scale` (E-11 1.0; A280 0.8, 0.6, 0.5, 0.3 from easy to elite).
  A280 bots aim at the head in a per-level share of their aimed-down-
  sights engagements within 80 m (`head_chance_bonus` 0.3, 1.0, 1.0, 1.0;
  on top of the level's `head_chance` at slow targets).
- **The lab.** `metrics` counts shots fired stopped (under a quarter of
  run speed) by range band; `battle-lab summary` prints a run as tables;
  `battle-lab gunplay` (`battle_sim::gunplay`) fires bursts at a torso
  circle and prints the hit chance by shot number.

Measured on Mos Eisley, 40 minutes cap (`out/t12/`, seeds 1 to 20 on
normal, 1 to 5 on easy and elite):

| | before | after |
|---|---|---|
| normal: Empire / Rebel wins | 40% / 60% | 45% / 55% (seeds 21 to 40: 65% / 35%) |
| normal: median match | 6.9 min | 4.5 min |
| normal: kills per minute | 32.7 | 55.5 |
| normal: accuracy Empire / Rebels | 20.1% / 15.8% | 19.0% / 14.8% |
| normal: headshot share Empire / Rebels | 6.8% / 14.6% | 8.0% / 13.2% |
| normal: first hit to death (median) | 5.05 / 4.88 s | 1.20 / 0.98 s |
| shots fired stopped, easy / normal / elite | 29% / 33% / 32% | 61% / 85% / 100% |
| accuracy, easy / normal / elite (Empire) | 15.6% / 20.1% / 28.5% | 13.6% / 19.0% / 26.8% |

The bot tuning was tested over 40 seeds on normal (55% Empire wins).
Elite Rebels lose four matches in five (5 seeds): elite Empire bots land
the E-11's 3-hit kills more often than elite A280 bots land headshots.

### 13.1 Review fixes (2026-11-04)

Four reviews (code, gunplay, bots, feel) checked T1 and T2. What changed:

- **Bloom by time.** Recovery was counted per tick: an A280 spray bloomed
  about a third differently at 60 and 120 Hz, and a 0.25 s pause wiped any
  spray. `WeaponState::bloom` is now the bloom right after the last shot
  and `bloom_now` what is left of it; a test fires the same spray and taps
  at 60, 120 and 240 Hz. The E-11's aimed shot 10 is 0.32 degrees (the
  design's 0.30; the old code gave 0.23).
- **Aimed moving penalty.** It is full at the fastest aimed speed, so a
  full ADS strafe costs 0.69 degrees (was 0.32): E-11 shot 1 at 40 m
  strafing aimed hits a torso 37% of the time (was 84%), at 20 m 80% (was
  100%).
- **E-11 limbs x0.84** (50.4): a torso and two limbs kill. Bots hit limbs
  about half the time, so with x0.75 most E-11 kills took 4 hits and the
  A280 killed faster. Hits per kill 4.1 -> 3.7.
- **The flinch and the suppression sway are in the aim.** `Aim::shake`,
  set whole by the app each frame, moves the view and the bolts together
  and spends no recoil (the sway through `look` used to leave the aim 1.4
  degrees high after a spray).
- **Near misses at the closest approach**, not at the end of a step (the
  reported distance no longer depends on the tick rate).
- **Bots:** the stop starts while the aim closes (median reaction 0.68 s
  on normal, against 0.82 s in the first T2 build and 0.61 s in S2); the
  pause between bursts comes from the weapon model; the A280 rules are per
  level. Waiting for the first-shot base between taps was tried and
  dropped: the A280 bots fired 13% fewer shots at the same accuracy (a
  bot's aim error is many times the 0.1 degree it saves).
- **The lab summary** adds captures per minute, the share of kills by a
  single bolt and the median reaction.

Measured on Mos Eisley, 40 minutes cap, 20 seeds a row (before: the S2
build, `out/t13/before`; after: `out/t13/final`):

| | wins Empire | median match | kills / min | accuracy E / R | headshots E / R | K/D Empire | one-bolt kills (Rebels) | shots stopped | captures / min |
|---|---|---|---|---|---|---|---|---|---|
| easy, before | 35% | 7.3 min | 25.6 | 15.7 / 12.7% | 7.1 / 15.3% | 0.99 | 0% | 29% | 0.86 |
| easy, after | 55% | 5.2 min | 48.4 | 13.3 / 11.9% | 9.1 / 11.6% | 1.05 | 19% | 70% | 0.63 |
| normal 1-20, before | 40% | 6.9 min | 32.7 | 20.1 / 15.8% | 6.8 / 14.6% | 1.01 | 0% | 33% | 0.63 |
| normal 1-20, after | 50% | 4.1 min | 61.5 | 18.0 / 12.8% | 8.3 / 17.1% | 1.10 | 24% | 88% | 0.53 |
| normal 21-40, before | 50% | 5.5 min | 32.3 | 20.1 / 15.8% | 6.7 / 14.4% | 1.02 | 0% | 33% | 0.84 |
| normal 21-40, after | 70% | 4.0 min | 60.2 | 18.3 / 12.6% | 7.7 / 17.0% | 1.11 | 24% | 88% | 0.68 |
| hard, before | 55% | 5.9 min | 39.8 | 23.1 / 18.0% | 6.8 / 14.9% | 1.17 | 0% | 34% | 0.56 |
| hard, after | 85% | 3.5 min | 74.5 | 22.6 / 14.9% | 8.0 / 20.3% | 1.23 | 27% | 97% | 0.41 |
| elite, before | 45% | 5.0 min | 47.2 | 28.4 / 21.4% | 6.4 / 14.3% | 1.04 | 0% | 32% | 0.43 |
| elite, after | 95% | 3.3 min | 82.3 | 26.9 / 17.6% | 8.0 / 23.2% | 1.17 | 32% | 100% | 0.17 |

**Open: the factions are not balanced on hard and elite.** With the bots
firing both rifles exactly alike (the E-11's bursts and pauses, no extra
head aim), the elite Empire wins 18 of 20 with K/D 1.42 and 30.2 against
23.7% accuracy: the E-11 fires 6 shots a second against 5, blooms less,
and the rebel is still about 9% bigger from the front (loose clothes). The
A280's edge, the one-shot headshot, pays only as far as the bots land
heads; every fair lever tried (more head aim, at longer range, shorter
pauses, shorter or longer bursts, holding still through the pauses) left
elite at K/D 1.17 to 1.3. Normal is at the band's edge (60% over 40
seeds; the first T2 build was 55%), easy inside it. Closing hard and
elite needs a gunplay decision (for example the A280's rate of fire, its
bloom, or the E-11's limb rule), not more bot tuning.

## 14. Reactive bots, R1a (2026-11-04)

Your play-test of T1 and T2: "they are not really trying much ... when I
start shooting someone, the others around kinda don't care, and they
don't look for cover right away". The design is
`docs/design/reactive-bots.md`; what was built is its first half (R1a, the
critique's split). Every feel number is in `BotProfile` (`profile.rs`,
overridable per level in `assets/difficulty.ron`) or in the app's
`tuning.ron` (`tells`).

**Being shot at.** Perception keeps a threat value (0 to 1, keeps
`threat_keep` 0.6 of itself per second) with levels calm, alert
(`alert_at` 0.15 / 0.08) and danger (`danger_at` 0.40 / 0.25). A hit adds
`threat_hit` 0.5, a near miss `threat_near_miss` 0.25, a friend hit or
killed in sight or within 15 m 0.3 / 0.4, a team mate's callout within
40 m 0.15, and each enemy burst heard `threat_heard / (d + 5 m)`, capped
at `threat_heard_cap` 0.3: hearing alone makes a bot alert, never in
danger, which needs a personal stimulus. A near miss takes its direction
from the bolt's own line (+-12 degrees), a hit from the damage direction
(+-15); the distance is a gunshot heard from about there in the last
second, else 30 m. Hits do not add suppression (aim error).

**The contact reaction** (`Goal::React`, before the utility goals): on a
hit, two near misses within a second, a near miss from where it sees
nobody, or a rise to danger. After a per-bot `startle` (normal 0.12 to
0.25 s; the burst at the shooter is finished first when the bot was
already in a duel with it: its target, aim within 2 fire gates) it rolls
`react_chance` (normal 0.85; the rest fight where they stand), then:
crouches where it stands if that already hides it from the estimate and
15 degrees either side; else sprints to the nearest spot within
`react_radius` (normal 10 m, 16 m for a known shooter) that hides it the
same way (`Purpose::React`: never running at the threat, the line must
break within 5 m when the shooter sees it, exposure along the path costs,
spots inside the post when inside a post, nearest first and the search
stops once nothing further can win); in a duel only a spot within 4 m
counts, else it fights on, crouched beyond 15 m; with nobody in sight it
steps across the threat's line. Displacing bots neither stop to shoot nor
fire, and keep their target as a re-acquisition. Arriving hands over to
the cover goal.

**Cover.** A bot stays for a hold time by the level it arrived at
(`hold_alert` 1 to 2.5 s, `hold_danger` 1.5 to 3.5, `hold_pinned` 3 to 6,
each x U(0.75, 1.25) and shorter for each repeat in the same fight);
after it, only being shot at (a hit or near miss in the last 1.5 s, or
danger) or its squad's order keeps it there, and the cover goal ends
anyway after `COVER_CALM` 2.5 s without a fight or `COVER_MAX` 7 s. (The
first measured build also stayed while it could see the fight: 50% of bot
time on the objective against 75% before, captures per minute down a
quarter.) Pinned
(`pinned_at` 1.0 suppression from near misses landing in cover, for
`pinned_time` 3 to 6 s, shorter each time) means no peeking. The first
peek comes after `first_peek` (normal 0.4 to 1.0 s) at danger or on a
squad's drill. Peeks: a side peek point must be reachable (not inside the
wall), sides that see the threat estimate come first; when none does, a
short step out of the spot (1.2 to 2.8 m, sideways first) that sees it is
the peek; a peek moves on (up to 1.6 times its distance) until the chest
is in clear view of what it faces, stays up to 0.8 s longer while the aim
is closing, and a duck walks back behind the spot. Engage no longer pulls
a bot out of cover that hides it from its target.

**Friends.** `TeamView::ally_events` gives the previous tick's hits and
deaths in the bot's own team (who and where, never who shot). A bot that
saw a friend hit (its cone, a clear line) gets a cue along the bolt (+-20
degrees), one within 15 m the gunshot it heard; after its
`alert_reaction` (normal 0.2 to 0.45 s) it turns to the estimate and,
within 30 m, gets eyes on it (`eyes_on_chance` 0.65: steps to a point
with a line and watches) or takes cover. "Taking fire" and "Man down"
callouts reach the squad at any range and team mates within 30 m (a
shout), after `callout_delay` (normal 0.6 s) x U(0.8, 1.3) plus a stagger,
and set the alert direction (faster spotting). A member hit in the last
0.5 s or a friend's death starts the squad's contact drill: the member
with the best line gives cover fire, the others take cover whose peeks see
the threat (peek weight 2.5) and peek first after `first_peek`; it
overrides advancing on a post and flanking for 4 s. One flanker per squad,
two per team.

**What you see.** Callouts as text over the caller's head (1.5 s, friend
blue, enemy orange, within 35 m and in plain sight), a flinch when a bot
is hit (it dips 6 cm, leans along the bolt and twists away over 0.3 s),
the bots' turns (their aim), sprints to cover, crouches and peeks. The
numbers are the `tells` block of `tuning.ron`. `AgentNote::Callout` is the
hook for voice lines later.

Not built (R1b): investigate and push on fair cues beyond today's
investigate, dangerous enemies from the kill feed, friends' fire, the
sound list and sector heat, a radio line in the HUD, slides into cover,
and flybys between 2.5 and 6 m (the near-miss radius stays 2.5 m, so the
event stream and the player's whiz sounds are unchanged).

### 14.1 Measured (Mos Eisley, 40-minute cap)

Before: the T2 build with the R1 metrics (`8739aa0`), after: `a3dfba0`,
the same seeds and commands (`out/rb/before`, `out/rb/after`, `run.sh` in
each). Gates from `docs/design/reactive-bots.md` 4.2 with the critique's
changes; normal seeds 1 to 20 / 21 to 40.

| Gate | Before | After | Target | |
|---|---|---|---|---|
| G1 victim first move (median) | 1.87 / 1.82 s | 0.13 / 0.13 s | <= 0.40 s | pass |
| G1 moving within 0.6 s | 34 / 36% | 64 / 66% | 80% | short |
| G2 moved in 1 s (median) | 0.22 / 0.22 m | 0.90 / 0.93 m | >= 2.5 m | short |
| G3 hidden or crouched in cover by 2 s | 18 / 19% | 45 / 44% (at its spot: 56 / 55%) | >= 60% | short |
| G4 exposed in 3 s (median) | 1.52 / 1.49 s | 1.16 / 1.18 s | <= 0.6 s | short |
| G5 alive at 3 s | 45 / 46% | 54 / 54% | >= 60% | short |
| G6 fire back within 3 s (all / shooter unknown / known) | 56 / 20 / 59% | 42 / 17 / 45% | >= 51% | fails |
| G6 first shot after reaching cover (median) | 0.80 s | 0.75 s | <= 1.2 s | pass |
| G7 allies not yet fighting: response (median) / within 1.5 s | (all allies: 26% within 1.5 s) | 0.73 s / 72% (all allies 52%) | <= 0.9 s / >= 60% | pass |
| G8 allies firing at the attacker in 3 s | 15 / 14% | 9 / 9% | >= 30% | fails |
| G9 squad spread (median sd) / same-tick pairs | 0.32 s / 4% | 0.13 s / 8% | / <= 10% | pass |
| G10 moving to cover with a target, still | 48 / 47% | 7 / 7% | <= 15% | pass |
| G11 frozen cover episodes | 0% | 0% | < 10% | pass |
| G12 cover switches per bot-minute | 0.77 / 0.79 | 1.50 / 1.48 | <= 1.2x | fails |
| G13 investigate share | 0% | 2% | >= 1% | pass (push not built) |
| G14 captures per minute (40 seeds) | 0.60 | 0.49 (82%) | >= 85% | just short |
| G15 objective share of bot time | 75% | 55% | >= 65% | fails |
| G16 median match | 4.1 / 4.0 min | 5.5 / 5.2 min | 4.1 to 5.7 min, all end | pass |
| G17 shots fired stopped | 88% | 92% | >= 80% | pass |
| G18 AI p99 / step p99, both builds 6 seeds at once | 6.31 / 8.01 ms | 6.95 / 9.05 ms | step +15% | pass |
| G19 omniscience notes / audit shots per match | 0 / 0.1 | 0 / 0.3 (most 2) | about 0 | notes pass, shots up |
| G20 determinism | | thread and repeat tests pass | | pass |
| G21 Empire wins, normal 40 seeds (ticket lead) | 60% (+9.4) | 52% (+3.0) | 40 to 60% | pass |
| G22 ladder: G1 median easy / normal / hard / elite | 1.77 / 1.87 / 1.79 / 1.77 s | 0.42 / 0.13 / 0.08 / 0.02 s | monotone, easy >= 0.45 | monotone, easy 0.42 |

The player-shaped probe (an Empire shooter that cannot die taps one rebel
of a squad of four every 0.45 s from 20 to 40 m; normal, 86 trials):

| | victim hidden by 2 s | alive at 3 s | first move | allies' first response | allies responding within 1.5 s | allies in cover by 2 s | squad's first / second return shot | return fire within 2 s |
|---|---|---|---|---|---|---|---|---|
| before | 35% | 19% | 0.39 s | 0.38 s | 52% | 75% | 0.90 / 1.15 s | 72% |
| after | 48% | 31% | 0.07 s | 0.36 s | 81% | 70% | 1.17 / 1.43 s | 58% |

On hard and elite the same probe: allies responding within 1.5 s 62 ->
93% and 46 -> 90%, victims hidden by 2 s 22 -> 49% and 24 -> 51%.

The usual columns (Empire / Rebels where split):

| | wins Empire | median match | kills / min | K/D Empire | accuracy | headshots | captures / min | stopped | reaction |
|---|---|---|---|---|---|---|---|---|---|
| easy, before | 55% | 5.2 min | 48.4 | 1.05 | 13.3 / 11.9% | 9.1 / 11.6% | 0.63 | 70% | 0.85 s |
| easy, after | 30% | 6.0 min | 38.5 | 1.08 | 13.0 / 11.8% | 11.1 / 11.2% | 0.59 | 78% | 0.86 s |
| normal 1-20, before | 50% | 4.1 min | 61.5 | 1.10 | 18.0 / 12.8% | 8.3 / 17.1% | 0.53 | 88% | 0.68 s |
| normal 1-20, after | 45% | 5.5 min | 44.5 | 1.13 | 17.7 / 13.2% | 9.0 / 17.6% | 0.54 | 92% | 0.68 s |
| normal 21-40, before | 70% | 4.0 min | 60.2 | 1.11 | 18.3 / 12.6% | 7.7 / 17.0% | 0.68 | 87% | 0.68 s |
| normal 21-40, after | 60% | 5.2 min | 45.9 | 1.12 | 17.5 / 12.7% | 9.1 / 18.8% | 0.44 | 92% | 0.68 s |
| hard, before | 85% | 3.5 min | 74.5 | 1.23 | 22.6 / 14.9% | 8.0 / 20.3% | 0.41 | 97% | 0.47 s |
| hard, after | 80% | 5.1 min | 49.6 | 1.21 | 21.2 / 14.7% | 9.1 / 21.2% | 0.38 | 98% | 0.50 s |
| elite, before | 95% | 3.3 min | 82.3 | 1.17 | 26.9 / 17.6% | 8.0 / 23.2% | 0.17 | 100% | 0.34 s |
| elite, after | 55% | 4.7 min | 56.8 | 1.04 | 24.5 / 18.1% | 8.9 / 24.8% | 0.17 | 100% | 0.35 s |

What it means:

- **Being shot at:** bots now move at the first hit (median 0.13 s) and
  reach a spot that hides them twice as often; survival at 3 s rose 9
  points. They still move only about a metre in the first second: the
  nearest hiding point is usually 2 to 4 m away, and in a duel they only
  take a step (critique 1).
- **Friends:** the squad and anyone within 30 m now turn and act within
  0.7 s on the median (before most never did within 2 s), and the
  player-shaped probe has 81% of allies responding within 1.5 s (52%).
- **Return fire fell** (G6 56 -> 42%, allies 15 -> 9%, the probe's return
  fire within 2 s 72 -> 58%): bots that run or duck do not shoot in that
  time. The duel rule and the peek fixes recovered a few points; the rest
  is the trade the design made between hiding and trading shots. The
  next levers are allies with a line engaging instead of taking cover,
  and peeks chosen for a line to the shooter (critique 10).
- **Pace:** matches are 30% longer and bots spend 55% of their time on
  the objective (75%), with captures 82% of before on 40 seeds. The
  first measured build kept bots in cover as long as they could see a
  fight (50%, captures 0.39 and 0.32 per minute); leaving after the hold
  unless still shot at brought most of it back.
- **Faction balance** (corrected by the review, 40 seeds a level: 20
  seeds swing 20 to 40 points): Empire wins easy 50 -> 40%, normal 60 ->
  52%, hard 78 -> 78%, elite 80 -> 70%. Hard and elite still favour the
  Empire about 3 to 1; the seeds 1 to 20 figures above (elite 95 -> 55%)
  were mostly seed noise. Still your decision.
- **Cost:** AI p99 per tick +10% and the step p99 +13% with both builds
  run the same way; the 4.5 ms absolute target was already missed before
  on this machine.

### 14.2 Review fixes (2026-11-04)

Four reviewers looked at R1a (correctness, your complaint, what the player
sees, pace and balance). What changed, each checked against the code and
the lab first:

**Reactions.**
- The duel rule now works for a bot hit while walking. A reaction counted
  as "displacing" from its first tick, so a bot walking to its post (half
  of all reactions) stopped firing at the shooter on the hit tick; now it
  displaces only once its own move starts.
- A friend hit beside a bot raises it to danger but no longer starts a
  reaction of its own: the friend's cue does (eyes on with a line,
  otherwise cover).
- In cover, the spot counts as hiding when it hides from the estimate or
  from most points 15 degrees either side of it at 10, 20 and 40 m. A
  ducked bot stays unless hit where it ducks, or shot at from a new side.
  (17% of reactions left a spot that hid them from the true shooter.)
- "Taking fire!" after a near miss is said only when the bot moves.
- The reaction also tries a step behind whatever stands beside the bot
  (1.5 to 3.5 m on the far side, round the crate or pillar); a path over
  twice the straight distance (plus 3 m) is refused; it hands over to the
  cover goal only within 1.5 m of the spot. A cover spot where a friend
  stands is taken (no stacks in one doorway).
- An enemy in sight within 8 m is fought even while displacing.
- A friend in the line of fire for 0.3 s: the bot steps across the line.
- Eyes on looks for a line to the estimate's 15-degree fan; with none,
  the bot takes cover instead of going straight back to its post.
- Pinning reads near misses and enemy bolts striking within 1.5 m of the
  chest (`pinned_at` 0.75, decaying 0.5/s); it was unreachable (0%).
- On the squad's drill, a peek fires at a named contact a friend called
  out (or the bot saw) near the threat in the last 2.5 s.
- A squad mate killed outright is known to the squad at any distance: each
  mate hears "Man down" after its callout delay with its own estimate (a
  gunshot it heard), and turns to it. It does not start the drill (drills
  on every death stalled attacks: captures down a fifth).
- The drill keeps a running flank and may still send one flanker.
- A hit or near-miss estimate keeps the bolt's slope (+-3 degrees).

**Threat and pace.**
- Danger needs a personal stimulus within 6 s to last;
  `threat_heard_cap` 0.3 -> 0.22, below danger's leave threshold. Heard
  gunfire and friends seen hit raise threat only within 40 m.
- The objective keeps its calm bonus and its sprint below danger (they
  needed calm, a third of bot time).
- An attacker at its post (within 20 m, 40 m while its team bleeds) that
  nothing shot at keeps the post rather than hiding for a friend. Cover
  holds are halved for a bot not shot at, and halved again while its team
  bleeds and attacks.

**What you see.** Callout labels on a dark plate (they had about 1.5:1
contrast on the sand), pushed clear of each other and of the post
markers, with a tick to the caller; a label stays (faded) when its caller
ducks after you saw it; "Man down!" stays 2.5 s; `callout_range` 50 m.
The flinch now moves across the bolt (a 15 cm dip, a 25 cm stagger, the
shoulders rolling about the bolt, 0.4 s), so the shooter sees it; the hit
marker leaves the chest clear. `rb_reaction_dbg.txt` takes the
screenshots with the AI debug overlay.

**Lab.** G1 is also measured as the first visible change of motion (over
2 m/s on a heading 45 degrees off the motion at the hit or from standing,
a crouch, or hidden): the old G1 counted a bot already running to its
post as reacting at once. Flanking has its own share. The audit clears a
shot when an enemy the shooter knew of is within 5 m of its line, and
counts footsteps heard.

**Tried and dropped** (measured on 16 to 20 seeds): firing from a peek at
a target that just ducked (captures 0.48 against 0.38 per minute without
it, no gain in G6), a drill on every squad death (0.50 against 0.38),
keeping the leapfrog onto a post through a drill, and reaction cover only
toward the post being attacked (hard: no change), and bots stepping off
their own spawn points (it stalled the arena's pushes).

Measured (`out/rb/final/`, `run.sh`; before is `8739aa0` rebuilt with
this lab, which reproduces its state hashes; R1a is `a3dfba0`). Normal
over 40 seeds unless noted:

| Gate | Before | R1a | Now | Target | |
|---|---|---|---|---|---|
| G1 first change of motion (median) / within 0.6 s | 1.54 s / 34% | | 0.34 s / 62% | <= 0.40 s / 80% | median passes, share short |
| G1 old measure (goal switch) | 1.87 s | 0.13 s | 0.14 s | | |
| G2 moved in 1 s (median) | 0.22 m | 0.90 m | 0.95 m | >= 2.5 m | short |
| G3 hidden or crouched in cover by 2 s | 18% | 45% | 45% (at its spot 55%) | >= 60% | short |
| G4 exposed in 3 s (median) | 1.52 s | 1.16 s | 1.16 s | <= 0.6 s | short |
| G5 alive at 3 s | 45% | 54% | 52% | >= 60% | short |
| G6 fire back within 3 s (all / unknown / known shooter) | 56 / 20 / 59% | 42 / 17 / 45% | 42 / 17 / 46% | >= 51% | fails |
| G6 first shot after reaching cover | 0.80 s | 0.75 s | 0.71 s | <= 1.2 s | pass |
| G7 allies not yet fighting: median / within 1.5 s | 27% | 0.73 s / 72% | 0.89 s / 69% | <= 0.9 s / >= 60% | pass |
| G8 allies firing at the attacker in 3 s (with a line) | 15% (35%) | 9% (27%) | 10% (28%) | >= 30% | fails |
| G9 squad spread / same-tick pairs | 0.30 s / 1% | 0.13 s / 8% | 0.14 s / 3% | / <= 10% | pass |
| G10 moving to cover with a target, still | 48% | 7% | 8% | <= 15% | pass |
| G11 frozen cover episodes | 0% | 0% | 0% (pinned 1% of bot time) | < 10% | pass |
| G12 cover switches per bot-minute | 0.77 | 1.50 | 1.11 (1.44x) | <= 1.2x | fails, closer |
| G13 investigate / react / eyes on / flank share | 0 / 0 / 0 / 1% | 2 / 3 / 2 / - | 0.4 / 2.8 / 3.5 / 0% | >= 1% investigate | fails |
| G14 captures per minute | 0.61 | 0.49 (80%) | 0.53 (87%) | >= 85% | pass |
| G15 objective share | 75% | 55% | 60% | >= 55% (spec) | pass (65% in 14.1: fails) |
| G16 median match | 4.05 min | 5.29 min | 4.89 min, all end | | pass |
| G17 shots fired stopped | 88% | 92% | 91% | >= 80% | pass |
| G18 AI p99 / step p99, both builds seeds 1..7 at once | 6.38 / 7.93 ms | | 6.26 / 7.95 ms | step +15% | pass |
| G19 omniscience notes / audit shots in 40 matches | 0 / 3 | 0 / 11 | 0 / 0 | about 0 | pass |
| G20 determinism | | | thread and repeat tests pass | | pass |
| G21 Empire wins (ticket lead) | 60% (+9.4) | 52% (+3.0) | 52% (+0.0) | 40 to 60% | pass |
| G22 ladder easy / normal / hard / elite: change of motion | 0.67 / 1.54 / 1.90 / 2.82 s | | 0.40 / 0.34 / 0.26 / 0.21 s | monotone, easy >= 0.45 | monotone, easy 0.40 |
| G22 G7 median | | 0.95 / 0.73 / 0.62 / 0.56 s | 1.17 / 0.89 / 0.78 / 0.70 s | monotone | pass |

Pace and balance over 40 seeds a level (before -> now):

| | Empire wins (lead) | median match | kills / min | captures / min | post flips per 10 min | objective / cover share |
|---|---|---|---|---|---|---|
| easy | 50% (+1.2) -> 42% (-2.2) | 5.16 -> 5.63 min | 48.3 -> 40.7 | 0.72 -> 0.63 (88%) | 14.4 -> 12.6 | 70 / 17 -> 60 / 23% |
| normal | 60% (+9.4) -> 52% (+0.0) | 4.05 -> 4.89 min | 60.9 -> 46.8 | 0.61 -> 0.53 (87%) | 13.2 -> 11.6 | 75 / 15 -> 60 / 27% |
| hard | 78% (+18.6) -> 78% (+23.3) | 3.60 -> 4.81 min | 73.5 -> 52.6 | 0.42 -> 0.26 (62%) | 10.0 -> 4.8 | 76 / 15 -> 58 / 29% |
| elite | 80% (+20.8) -> 88% (+23.3) | 3.28 -> 4.46 min | 82.0 -> 59.5 | 0.26 -> 0.17 (65%) | 5.6 -> 1.0 | 77 / 14 -> 56 / 31% |

The player-shaped probe (normal, 86 trials; before -> R1a -> now): victim
hidden by 2 s 35 -> 48 -> 48%, alive at 3 s 19 -> 31 -> 27%, allies
responding within 1.5 s 52 -> 81 -> 79%, allies in cover by 2 s 75 -> 70
-> 52% (more of them fight or get eyes on), the squad's first return shot
0.90 -> 1.17 -> 1.10 s, return fire within 2 s 72 -> 58 -> 60%.

The user-ask reviewer's scenarios (a scripted shooter that cannot die
against a squad of four; before -> R1a -> now): squad mates with a line
firing within 3 s: hit 71 -> 68 -> 74%, kill 80 -> 80 -> 90%, elevated
93 -> 73 -> 93%, suppress 85 -> 73 -> 82%, two shooters 89 -> 69 -> 86%;
squad mates with no response in 3 s after a one-bolt kill 45 -> 22 ->
12%; squads all reacting on one tick in the kill scenario 22 -> 50 ->
23%; the victim firing back within 3 s after a hit 34 -> 26 -> 28%.

What it means:
- **Being shot at:** the visible first move now comes 0.34 s after the
  hit on the median (1.54 s before); the old 0.13 s counted bots already
  running. Hiding and survival stay where R1a put them.
- **Friends:** allies with a line now fire back as often as before R1a or
  more; allies without one still rarely do in 3 s (G8 counts all allies
  within 30 m, 88% of them have no line).
- **Pace:** normal and easy are back within the gates (captures 87 and
  88% of before, objective 60%, matches about 20% longer). Hard and elite
  are not: captures 62 and 65% of before, and elite posts barely change
  hands (median 1 flip per 10 minutes, 22 of 40 matches without a
  capture). Better bots defend better from cover; no fair lever tried
  moved it.
- **Balance** (40 seeds; 20-seed win rates swing 20 to 40 points): normal
  is even (52%, mean ticket lead 0). Hard and elite still favour the
  Empire (78% and 88%); easy leans Rebel (42%). Still your decision.
