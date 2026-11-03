# Mission setup (`mission.lvl` scripts)

A battle is configured by a Lua 5.0 mission script, not by a data chunk.
`gc_data::mission` runs that script the way the engine does, records every
engine call it makes, and interprets the calls into a `MissionSetup`.

```bash
cargo run --release -q -p gctool -- mission tat2g_con            # summary
cargo run --release -q -p gctool -- mission tat2g_con --verify   # + check files and sub-levels
cargo run --release -q -p gctool -- mission tat2g_con --json --calls
cargo run --release -q -p gctool -- mission --list               # every mission script
cargo run --release -q -p gctool -- mission --all                # sweep every *_con mission
cargo run --release -q -p gctool -- mission --all _ctf           # any suffix ("" = all)
```

```rust
let setup = gc_data::mission::load_mission(&lvl_dir, "tat2g_con")?;
setup.world();          // DataFile for tat/tat2.lvl, sub-levels ["tat2_con"]
setup.team(1);          // TeamSetup: imp, 28 units, 150 tickets, 6 classes + hero
setup.conquest();       // ObjectiveSetup: defaultBleedRate, defeatTimerSeconds, ...
setup.command_posts;    // cp1 cp2 cp3 cp6 cp7 cp8
```

## Layout of `mission.lvl`

| Chunk | Contents |
| --- | --- |
| `ucfb` | root |
| `  scr_` (x18, top level) | library scripts: `setup_teams`, `objective`, `objectiveconquest`, `gametype_conquest`, `gametype_capture`, `multiobjectivecontainer`, `objectivectf`, `objectiveassault`, `objectivespaceassault`, `objectivetdm`, `objectiveoneflagctf`, `objectivegoto`, `soundevent_ctf`, `linkedshields`, `linkeddestroyables`, `linkedturrets`, `ambush`, `playmoviewithtransition` |
| `  lvl_ <fnv1a(name)>` | one sub-level per mission script |
| `    scr_` | `NAME` (e.g. `tat2g_con`), `INFO` (1 byte), `BODY` (Lua 5.0 chunk) |

Mission names are `<map><era>_<mode>`: `tat2` map, `g` Galactic Civil War /
`c` Clone Wars, mode `con` (Conquest), `ctf`, `1flag`, `hunt`, `eli`, `xl`,
`ass`, `c` (campaign), `uber`. The file holds 138 `scr_` chunks: 18
libraries and 120 mission chunks with 116 distinct names (four `spa*_cmn`
chunks appear twice).

## How a mission is run

Order, as in the engine:

1. the mission chunk's main function. It calls `ScriptCB_DoFile("setup_teams")`,
   `ScriptCB_DoFile("ObjectiveConquest")` (which loads `Objective`), and
   defines `ScriptInit`, `ScriptPostLoad` (and in space maps `ScriptPreInit`);
2. `ScriptPreInit()` when defined;
3. `ScriptInit()`: `ReadDataFile`, teams, classes, memory pools, audio;
4. (the engine loads the data files here)
5. `ScriptPostLoad()`: command posts, objectives, AI goals, barriers.

`ScriptCB_DoFile(name)` runs the named library from `mission.lvl` every time
(like `dofile`; names are case-insensitive). Everything runs in one global
environment. `ScriptInit` and `ScriptPostLoad` are required.

**Engine functions.** Before each chunk runs, its bytecode is scanned for
globals that are read (`GETGLOBAL r`) and then called (`CALL r`) before the
register is overwritten or consumed as an argument. Each such name that is
still undefined gets a recording native. Undefined globals that are only read
as data are `nil`, as in the engine: `tat2g_con` reads `ATT` and `DEF`
without defining them, so `ObjectiveConquest:New{teamATT = ATT}` falls back
to the class defaults `teamATT = 1`, `teamDEF = 2`.

**Synthesized return values** (not the engine's; chosen to keep scripts on
the single-player PC path; each call keeps its `result`):

| Function | Returns |
| --- | --- |
| `Is*`, `Can*`, `ScriptCB_Is*`, `ScriptCB_In*` (`ScriptCB_InMultiplayer`, `ScriptCB_IsMissionSetupSaved`, `IsCampaign`) | `false` |
| `GetReinforcementCount(t)` | the last `SetReinforcementCount` plus `AddReinforcements` |
| `ScriptCB_GetPlatform` | `"PC"` |
| `Get*Name`, `Get*Filename` | `""` |
| other `Get*`, `ScriptCB_Get*` (`GetCommandPostBleedValue`, `GetObjectTeam`, `ScriptCB_GetCONNumBots`) | `0` |
| `CreateTimer(name)` | `name`; `FindTimer` returns nothing |
| other `Add*`, `Create*`, `Open*`, `On*`, `Spawn*` | a fresh number handle |
| anything else | nothing |

Callbacks registered with `On*` are never run.

**Watched script functions.** `SetupTeams(t)` is wrapped to read `t` (the
side key and the role slot of each class); `Objective.Start(self)` is wrapped
to collect every started objective (all `Objective` subclasses call it from
their own `Start`).

## Interpreted calls

| Call | `MissionSetup` field |
| --- | --- |
| `ReadDataFile(path[;sub...], sub...)` | `data_files`: path relative to `_lvl_pc` (lowercase, `/`), `dc:` = add-on, sub-levels from `;` and extra args, kind by folder (`side`, `sound`, root = common, else world). `world()` is the last world file; `world_layers()` its sub-levels |
| `SetTeamName`, `SetTeamIcon`, `SetUnitCount`, `SetReinforcementCount` | `teams[].name/icon/unit_count/reinforcements` |
| `AddUnitClass(team, class, min[, max])` | `teams[].classes` (+ `role` from the `SetupTeams` slot, `lvl` = side file whose sub-levels list the class) |
| `SetHeroClass(team, class)`, `AddHeroClass(class)` | `teams[].hero`, `hero_lvl` |
| `SetTeamAsFriend(a, b)`, `SetTeamAsEnemy(a, b)` | `teams[a].friends/enemies` |
| `SetTeamAggressiveness(team, x)` | `teams[].aggressiveness` |
| `SetAttackingTeam(t)` | `attacking_team` |
| `Objective.Start(self)` | `objectives[]`: class (global whose table is the metatable), scalar fields own-over-inherited, `commandPosts` keys, `bleedRates` |
| `AddAIGoal(team, goal, weight, ...)`, `ClearAIGoals(team)`, `DeleteAIGoal(handle)` | `ai.goals` (net result) |
| `SetDenseEnvironment` | `ai.dense_environment` |
| `DisableBarriers`/`EnableBarriers`, `BlockPlanningGraphArcs`/`Unblock...` | `ai.disabled_barriers`, `ai.blocked_arcs` (net result; names or numbers) |
| any name containing `AI`, `SetDefenderSnipeRange`, `SetStayInTurrets`, `AddWalkerType`, `ClearWalkers`, ... | `ai.settings` (verbatim) |
| `SetSpawnDelay(a, b)` | `spawn_delay` |
| `SetMaxFlyHeight`, `SetMaxPlayerFlyHeight`, `SetMinFlyHeight` | fly heights |
| `AddDeathRegion(region)` | `death_regions` |
| `SetMemoryPoolSize(pool, n)` | `memory_pools` (engine allocation hints; pool sizes give rough entity counts, e.g. `PathNode=384`, `Obstacle=664`) |
| `AddCameraShot(qw, qx, qy, qz, x, y, z)` | `camera_shots` |
| `SetProperty(object, property, value)` | `properties` (`FDL-2.IsLocked = 1` on tat2) |
| `OpenAudioStream`, `AudioStreamAppendSegments`, `Set{Ambient,Victory,Defeat}Music` | `audio` |
| everything | `calls` (name, Lua-like args, phase, result) |

Arguments of the wrong shape are listed in `warnings`.

## Conquest rules (from `objectiveconquest` bytecode)

`ObjectiveConquest = Objective:New{icon = "hud_objective_icon_circle",
defaultBleedRate = 1/3, defeatTimerSeconds = 20}`; `Objective` defaults:
`teamATT = 1`, `teamDEF = 2`, `multiplayerRules = false`, `timeLimit = 0`,
`AIGoalWeight = 1`. All 33 `*_con` missions pass `multiplayerRules = true`.

- `AddCommandPost(cp)` lowercases `cp.name`, stores it, and adds
  `GetCommandPostBleedValue(name, team)` to `totalBleedValue[team]` for both teams.
- Bleed, recomputed for each team T on capture, neutralize, CP respawn and
  kill: `held` = sum of `GetCommandPostBleedValue(cp, owner)` over posts owned
  by T's opponent. With `bleedRates[T]` set (`AddBleedThreshold(T, posts,
  rate)`; no stock `_con` mission uses it) the rate is that of the largest
  threshold <= `held`; otherwise `defaultBleedRate` when `held >
  totalBleedValue[T] / 2`, else 0. A bleeding team loses one ticket each
  `1 / rate` seconds (timer value 1, timer rate = rate): 1 ticket per 3 s.
- Victory: when every live post belongs to one team (none neutral), with
  `multiplayerRules` a 20 s defeat timer starts and then sets the loser's
  tickets to 0; without it the objective completes at once. Without
  `multiplayerRules` (`disallowDefensiveVictory`) the defender cannot win
  by holding every post.
- AI: `ClearAIGoals` for both teams, then `AddAIGoal(team, "Conquest", 100 *
  AIGoalWeight)`; tat2 adds `AddAIGoal(1..3, "conquest", 1000)` in
  `ScriptPostLoad`.
- `Objective.Start` also handles tickets: every death costs the dead
  character's team one ticket while it has any (`OnCharacterDeath`), and a
  team whose tickets reach 0 loses (`OnTicketCountChange` ->
  `MissionDefeat(team)`).

## Mos Eisley (`tat2g_con`)

- Files: `ingame.lvl`; `sound/tat.lvl` (`tat2gcw`); `side/all.lvl`,
  `side/imp.lvl`, `side/des.lvl` (`tat_inf_jawa`), `side/tur.lvl`
  (`tur_bldg_tat_barge`, `tur_bldg_laser`); world `tat/tat2.lvl` layer `tat2_con`.
- Team 1 `imp` (attacker), team 2 `all`: 28 units on the field, 150 tickets;
  soldier 9-25, assault/engineer/sniper/officer/special 1-4 each; heroes
  `imp_hero_bobafett`, `all_hero_hansolo_tat`. Team 3 `locals`: 7
  `tat_inf_jawa`, friends with both armies both ways.
- Conquest: posts `cp1 cp2 cp3 cp6 cp7 cp8`; bleed 1/3, defeat timer 20 s.
- `SetSpawnDelay(10, 0.25)`, `SetDenseEnvironment("false")`, fly height 40,
  walkers 0, `FDL-2` locked, 5 camera shots.

`tat2c_con` (Clone Wars) uses the same world layer with `rep`/`cis`.

## Verification

- `gctool mission tat2g_con --verify`: every file resolves under `_lvl_pc`
  and every requested sub-level exists. `verify_data_files` reads only the
  top-level chunk headers of each file and compares the `lvl_` name hashes
  with `fnv1a(sub-level)`.
- `gctool mission --all`: 33 of 33 `*_con` missions run without error or
  warning, have a world file, two armies with classes and a conquest
  objective with command posts, and every data file and sub-level resolves.
- `gctool mission --all ""`: 111 of 116 scripts run. The 5 that do not are
  not standalone missions: `spa6c_cmn`, `spa7c_cmn`, `spa8g_cmn`,
  `spa9g_cmn` (shared code that space missions `ScriptCB_DoFile`) and `gal1`
  (an old test mission on `gametype_conquest` with no `ScriptPostLoad`).
- Unit tests: the call analysis on hand-built bytecode, path parsing,
  interpretation of synthetic calls, sub-level scanning on synthetic files,
  and (with an install) `tat2g_con` values and the `*_con` sweep.

## Unknown

- Initial owner of each command post, and `GetCommandPostBleedValue`: engine
  data from the world layer (`tat2_con` instances and the command post
  class), not the script. The objective fields that depend on them
  (`totalBleedValue`, `winningTeam`, bleed timer state) are only the result
  of the synthesized `0`s.
- Exact meaning of `SetSpawnDelay`'s two numbers and of `AddWalkerType`.
- Game options the engine supplies (`ScriptCB_GetCONNumBots`,
  `ScriptCB_GetCONMaxTimeLimit`): the recorded values are synthesized.
- Hash-order dependence: the VM iterates tables in insertion order, stock
  Lua in hash order. No interpreted value depends on it.
