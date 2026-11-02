# Galactic Conquest rules, as implemented in this install

Source: the precompiled Lua 5.0 scripts in `GameData/data/_lvl_pc/shell.lvl`
(`ifs_freeform_*`, Steam "Classic" install), read with
`gctool scripts <shell.lvl>` (outputs `out/scripts/<name>.asm` and
`<name>.tables.lua`). Mission names were checked against the `scr_` assets in
`mission.lvl`.

Conventions:

* Citations are `script: function`, where the script name drops the
  `ifs_freeform_` prefix (`main: ApplyBattleResult` is
  `ifs_freeform_main.ApplyBattleResult` in `ifs_freeform_main`). Functions are
  named as the extractor recovered them; `this` is the screen table (first
  parameter).
* **C** = confirmed: read in the bytecode (constants and control flow).
  **I** = inferred: a reading of the code that was not traced end to end, or
  outside knowledge.
* Teams are numbers: `1` and `2`. The "other team" is always computed as
  `3 - team` (many functions, e.g. `main: SetActiveTeam`, `main: ApplyBattleResult`). **C**
* All values are Lua numbers (32-bit floats in this build), shown as integers.

## 1. Eras, scenarios and starting setups

Scenario entry points are `start_<x>(this)`, which call `init_cw` or
`init_gcw` with `REP/ALL = 1`, `CIS/IMP = 2`, then set `this.Start`. Every
`Start` first calls `init_common: ifs_freeform_start_common`. **C**

| Scenario | Script | Era init | Controller map (human side) | Menu entry (`pickscenario: Input_Accept`) |
|---|---|---|---|---|
| `all` | `start_all` | `init_gcw` | all controllers team 1 (Rebels) | button `"1"` |
| `cis` | `start_cis` | `init_cw` | all controllers team 2 (CIS) | button `"2"` |
| `rep` | `start_rep` | `init_cw` | all controllers team 1 (Republic) | button `"3"` |
| `imp` | `start_imp` | `init_gcw` | all controllers team 2 (Empire) | button `"4"` |
| `custom` | `start_custom` + `init_custom` | chosen era | `{[0]=1,[1]=2,[2]=1,[3]=2}`: team 1 human; team 2 human only if a second controller is bound, else AI | button `"custom"` (`customsetup`) |
| `cw` | `start_cw` | `init_cw` | same map as `custom` | none: unreachable (see below) |
| `gcw` | `start_gcw` | `init_gcw` | same map as `custom` | none: unreachable |

The controller map is the table passed to `init_common: ifs_freeform_controllers`
(e.g. `{[0]=1,[1]=1,[2]=1,[3]=1}` in `start_rep`). That function records
`controllerTeam[c] = map[c]` only for controllers where
`ScriptCB_IsControllerBound(c + 1)` is true, sets `teamController[team]` to the
lowest such `c`, then overwrites it with the secondary and finally the primary
controller (`teamController[controllerTeam[primary]] = primary`). A team with no
controller is played by the AI: `main: NextTurn` pushes `ifs_freeform_ai` when
`this.joystick` (the active team's controller) is nil. **C** So with one
controller on PC, team 2 in `custom` is AI. **I** (which controllers the engine
reports as bound)

`start_cw` / `start_gcw` (two-player hot seat) are dead code in this install.
Nothing in `shell.lvl` calls them: `shell_interface` only loads them with
`ScriptCB_DoFile` (main chunk [327], [336]), and `pickscenario: Input_Accept` /
`ifs_sp_gc_main.Input_Accept` (in script `ifs_sp_campaign`) dispatch only to
`start_all/cis/rep/imp`. The only writes of `scenario = "cw"` / `"gcw"` are inside those two functions
(`start_cw` [1]), so no save can carry them into `main: LoadState`, which calls
`_G["ifs_freeform_start_" .. scenario]`. **C**

Common start state (`init_common: ifs_freeform_start_common`): **C**

| Field | Value |
|---|---|
| `turnNumber` | 1 |
| `teamResources` (credits) | `{[1] = 100, [2] = 100}` |
| `teamItems` | `{soldier = true, pilot = true}` per team (not read by any other GC script: **I** legacy) |
| `teamVictory` | nil |

### Starting ownership (`start_*: Start`, `this.planetTeam`) **C**

| Planet | `cw` | `rep` | `cis` | `gcw` | `all` | `imp` |
|---|---|---|---|---|---|---|
| cor | 1 | 1 | 1 | 2 | 2 | 2 |
| dag | 1 | 2 | 1 | 1 | 1 | 1 |
| end | | | | 2 | 2 | 2 |
| fel | 2 | 2 | 1 | 1 | 2 | 1 |
| geo | 2 | 2 | 2 | | | |
| hot | | | | 1 | 1 | 1 |
| kam | 1 | 1 | 1 | | | |
| kas | 1 | 2 | 1 | 1 | 2 | 1 |
| mus | 2 | 2 | 2 | 2 | 2 | 2 |
| myg | 2 | 2 | 1 | 2 | 2 | 1 |
| nab | 1 | 1 | 1 | 1 | 2 | 1 |
| pol | 1 | 2 | 1 | 1 | 2 | 1 |
| tat | 1 | 2 | 1 | 2 | 2 | 1 |
| uta | 2 | 2 | 2 | 2 | 2 | 1 |
| yav | 2 | 2 | 1 | 1 | 1 | 1 |
| **team 1 / team 2** | 7 / 6 | 3 / 10 | 10 / 3 | 7 / 6 | 3 / 10 | 10 / 3 |

So the single-side scenarios start the human with 3 planets against 10.

### Starting fleets (`this.planetFleet`) **C**

* `cw`: `{kam = 1, geo = 2}`; `gcw`: `{hot = 1, cor = 2}`.
* `rep`, `cis`, `all`, `imp`: each team gets one fleet on a random planet of
  its `planetStart` list (`math.random(table.getn(list))`, `start_rep: Start`).
* `custom`: no fleets (`planetFleet = {}`, `start_custom: Start`).

### Bases and start lists (`init_cw: Setup`, `init_gcw: Setup`) **C**

| Era | `planetBase` team 1 | `planetBase` team 2 | `planetStart` team 1 | `planetStart` team 2 |
|---|---|---|---|---|
| CW | kam | geo | cor, kam, nab | geo, uta, mus |
| GCW | hot | end | hot, yav, dag | end, cor, mus |

Other per-team data set there: fleet model `gal_prp_assaultship` /
`gal_prp_fedcruiser` (CW), `gal_prp_moncalamaricruiser` /
`gal_prp_stardestroyer` (GCW); team codes `rep`/`cis`, `all`/`imp`. **C**

## 2. The map

### Planets and missions (`init_cw: Setup`, `init_gcw: Setup`) **C**

Each era hides the other era's planets with `DeleteEntity` (CW deletes
`end`, `hot`, `end_system`, `hot_system`, `kam_star`, `geo_star`, `tantive`;
GCW deletes `geo`, `kam`, `kam_system`, `geo_system`, `end_star`, `hot_star`,
`tantive`). Display names are the localization keys `planetname.<id>`.

| Id | Planet (**I**) | CW ground mission | GCW ground mission | `victory` | `defeat` | `turn` |
|---|---|---|---|---|---|---|
| cor | Coruscant | cor1c_con | cor1g_con | 60 | 20 | 3 |
| dag | Dagobah | dag1c_con | dag1g_con | CW 50, GCW 60 | 20 | 3 |
| end | Endor | | end1g_con | 100 | 35 | 10 |
| fel | Felucia | fel1c_con | fel1g_con | 50 | 20 | 3 |
| geo | Geonosis | geo1c_con | | 100 | 35 | 10 |
| hot | Hoth | | hot1g_con | 100 | 35 | 10 |
| kam | Kamino | kam1c_con | | 100 | 35 | 10 |
| kas | Kashyyyk | kas2c_con | kas2g_con | 50 | 20 | 3 |
| mus | Mustafar | mus1c_con | mus1g_con | 60 | 20 | 3 |
| myg | Mygeeto | myg1c_con | myg1g_con | 50 | 20 | 3 |
| nab | Naboo | nab2c_con | nab2g_con | CW 60, GCW 50 | 20 | 3 |
| pol | Polis Massa | pol1c_con | pol1g_con | 50 | 20 | 3 |
| tat | Tatooine | tat2c_con | tat2g_con | 50 | 20 | 3 |
| uta | Utapau | uta1c_con | uta1g_con | CW 60, GCW 50 | 20 | 3 |
| yav | Yavin 4 | yav1c_con | yav1g_con | CW 50, GCW 60 | 20 | 3 |

`victory` / `defeat` / `turn` are `this.planetValue[planet]` (credits, see
section 3). The 10/35/100 planets are exactly the four bases. Every mission
name above exists as a `scr_` in `mission.lvl`. Only the `con` (Conquest) key
is defined per planet (`planetMission[p] = {con = ...}`). **C**

Space battles: `this.spaceMission = {con = {...}}`, CW `spa3c_ass`,
`spa6c_ass`, `spa7c_ass`; GCW `spa1g_ass`, `spa8g_ass`, `spa9g_ass`. One is
picked at random: `main: SetLaunchMission` does
`launchMission = list[math.random(table.getn(list))]` when the chosen mode's
value is a table. Space value: `spaceValue = {victory = 30, defeat = 10}`. **C**

### Lanes (`this.planetDestination`) **C**

Adjacency lists; every list is symmetric. `starNN` (and GCW `kam_star`) are
deep-space nodes with no owner.

CW, 23 nodes, 33 lanes: cor-myg, cor-star17, cor-star20, dag-nab, dag-star05,
dag-star06, fel-star13, fel-yav, geo-star07, geo-tat, kam-star12, kam-star13,
kam-tat, kas-star12, kas-star13, kas-star15, kas-star17, mus-star02,
mus-star04, mus-star05, myg-star15, myg-star17, nab-star07, nab-star12,
nab-star17, pol-star02, pol-star04, star02-star20, star04-uta, star05-uta,
star06-star07, star06-uta, star15-yav.

GCW, 27 nodes, 38 lanes: cor-star17, cor-star18, cor-star20, dag-nab,
dag-star05, dag-star06, end-star18, end-star20, fel-star13, fel-yav,
hot-star02, hot-star03, kam_star-star12, kam_star-star13, kam_star-tat,
kas-star12, kas-star13, kas-star15, kas-star17, mus-star02, mus-star04,
mus-star05, myg-star15, myg-star17, myg-star18, nab-star07, nab-star12,
nab-star17, pol-star03, pol-star04, star04-uta, star05-uta, star06-star07,
star06-uta, star07-star10, star10-star12, star10-tat, star15-yav.

## 3. Economy

* Credits live in `this.teamResources[team]`. During play they change only
  through `main: AddResources` and `SpendResources` (returns nil and spends
  nothing if the cost is nil or exceeds the balance). `GetResources` and
  `EnoughResources` are the usual reads. The AI (`ifs_freeform_ai`), the
  `CheckVictory` closures of `SetVictoryResourceLimit` and `SetVictoryTurnLimit`,
  and `main: SaveState` read `teamResources` directly; `init_common` and
  `main: LoadState` assign the whole table. **C**
* **Credits are only earned in `main: ApplyBattleResult`** (besides cheats and
  refunds): no script adds credits at turn start. **C**
* After a **ground** battle on planet `p`: winner gets
  `planetValue[p].victory`, loser gets `planetValue[p].defeat`, and each team
  additionally gets the sum of `planetValue[q].turn` over every planet `q` it
  owns (`planetTeam[q] == team`, after ownership was updated). **C**
* After a **space** battle: winner gets `spaceValue.victory` (30), loser
  `spaceValue.defeat` (10); no planet income is added
  (`planetResources[team]` stays 0 on that path). **C**
* Each era has 13 planets: 11 with `turn = 3` and the 2 bases with `turn = 10`
  (CW geo/kam, GCW end/hot; `init_cw: Setup`, `init_gcw: Setup`). **C**
* Example: a team wins a ground battle on Tatooine (`victory` 50) and afterwards
  owns 7 planets, its base among them: it gets 50 + 6 x 3 + 10 = 78. The loser
  owns the other 6, its base among them, and gets 20 + 5 x 3 + 10 = 45. **I**
  (arithmetic from the confirmed formula)
* Credits colour: `main: GetCreditsColor` returns yellow `255,255,32` when
  affordable, red `255,32,32` otherwise. **C**

## 4. Purchases

### Units (`purchase_unit`, main chunk) **C**

Bought once per team, then owned for the rest of the game
(`ifs_purchase_unit_owned[team][type] = true` in `Input_Accept`, after
`main: SpendResources`). Owned units are passed to the battle through
`ScriptCB_SaveMissionSetup({units = ..., world = ...})` (`main: SaveMissionSetup`;
`units[<team code>] = ifs_purchase_unit_owned[team]`). **C**

The mission scripts read it back with `ScriptCB_LoadMissionSetup()`
(`mission.lvl`): **C**

* `setup_teams: SetupTeams` adds each class the mission defines (soldier, pilot,
  assault, sniper, marine, engineer, officer, special) only if no setup is saved
  (`ScriptCB_IsMissionSetupSaved`), `units[<team code>]` is missing, or
  `units[<team code>][class]` is set ([12]-[72]). The hero class is added
  either way ([75]-[82]).
* Space missions read `.world` as the `spa_sky.lvl` variant
  (`spa1g_ass` [230]-[243], default `"yav"`; also `spa3c_ass` and
  `spa6c/7c/8g/9g_cmn`).

| Type | Class name key | Cost |
|---|---|---|
| soldier | rifleman | 0 (owned at start) |
| pilot | pilot | 0 (owned at start) |
| assault | rocketeer | 100 |
| sniper | sniper | 100 |
| engineer | engineer | 100 |
| marine | marine | 80 |
| officer | officer | 180 |
| special | special (Wookiee, dark trooper, ...) | 180 |

`ifs_purchase_team_table` maps each type to the real class per side (e.g.
`all.special = entity.all.inf_wookiee`, `imp.special = entity.imp.inf_dark_trooper`)
and the shell preview models from `side\<x>shell.lvl`. **C**

### Bonuses / tech (`purchase_tech`, `battle_card`)

`ifs_purchase_tech_table_freeform` (nine entries). `cost[false]` is the price
when the card is not yet owned ("research"), `cost[true]` when it is owned
("apply"); the price used is `cost[ifs_purchase_tech_cards[team][i]]`
(`purchase_tech: UpdateActionCarousel`, `Input_Accept`). **C**

| # | Name | Battle bonus (`team_bonus_<x>`) | Research `cost[false]` | Apply `cost[true]` |
|---|---|---|---|---|
| 1 | adrenaline | energy_boost | 100 | 20 |
| 2 | supply_cache | supplies | 100 | 20 |
| 3 | reinforcement | garrison | 100 | 20 |
| 4 | defense_grid | autoturrets | 100 | 40 |
| 5 | bacta_refinery | bacta_tanks | 100 | 40 |
| 6 | advanced_armor | combat_shielding | 100 | 40 |
| 7 | espionage | sabotage | 100 | 60 |
| 8 | blaster_amplification | advanced_blasters | 100 | 60 |
| 9 | leadership | leader | 100 | 80 |

* `ifs_purchase_tech_cards` starts as ten `true` per team (main chunk of
  `purchase_tech`) and nothing in GC sets it to false, so in practice every
  bonus is already "researched" and costs only `cost[true]`. **C** (the
  research path is live code only for saves or the campaign: **I**)
* Each team has three bonus slots, `ifs_purchase_tech_using[team] = {0,0,0}`
  (0 = empty). Leaving the screen while a bonus is still on the cursor refunds
  `cost[true]` (`purchase_tech: Exit`). **C**
* Before a battle each side may play one slotted bonus: `battle_card: AcceptBonus`
  sets `activeBonus[team]`, calls `ActivateBonus(team, "team_bonus_" .. bonus)`
  and empties that slot (`using[team][slot] = 0`). The attacker picks first,
  then the defender (`battle_card: Next`, `defending` flag). `main: NextTurn`
  clears `activeBonus`. **C**
* Each bonus has `hints = {{pattern, weight}, ...}`. The first pattern that
  matches `launchMission` (the bare mission name, e.g. `tat2c_con`,
  `spa3c_ass`; `main: SetLaunchMission`) with `string.find` gives the card's
  weight for that battle (`battle_card: Enter`). **C**
* A weight-0 bonus cannot be played in that battle by either side. The human
  cannot select it: the default selection is the first card with weight > 0,
  `Input_GeneralLeft/Right` skip it, `HandleMouse` drops it as rollover, and it
  is drawn at alpha 0.125 instead of 0.5 (`battle_card: Enter`). **C**
* The AI side does not rank: with `S` = sum of slotted weights it picks card `i`
  with probability `weight_i / (2 + S)` and plays nothing with probability
  `2 / (2 + S)` (`battle_card: Enter` [166]-[197]); with no selection
  `AcceptBonus` only sets `displayTimer = 0.5`. **C**
* Effective weights in GC (ground missions all end in `_con`, space missions
  start with `spa`; `purchase_tech` main chunk [61]-[331]): **C**

| Bonus | Hints (in order) | Ground | Space |
|---|---|---|---|
| adrenaline | `ctf$` 3, `^dea` 1, `^pol` 1, `^spa` 1, `^tan` 1, `.*` 2 | 2 (pol 1) | 1 |
| supply_cache | `^tan`, `^pol`, `^dea`, `^kam`, `^mus`, `^nab` 2, `.*` 1 | 1 (kam, mus, nab, pol 2) | 1 |
| reinforcement | `con$` 3, `.*` 0 | 3 | **0** |
| defense_grid | `con$` 3, `^dea`, `^pol`, `^spa`, `^tan` 2, `.*` 1 | 3 | 2 |
| bacta_refinery | `^spa` 1, `con$` 3, `.*` 2 | 3 | 1 |
| advanced_armor | `^spa` 2, `.*` 3 | 3 | 2 |
| espionage | `^spa` 3, `^geo`, `^hot`, `^kas`, `^uta` 2, `^fel`, `^end`, `^nab`, `^yav` 1, `.*` 0 | geo, hot, kas, uta 2; end, fel, nab, yav 1; cor, dag, kam, mus, myg, pol, tat **0** | 3 |
| blaster_amplification | `^spa` 2, `.*` 3 | 3 | 2 |
| leadership | `^spa` 0, `con$` 3, `.*` 2 | 3 | **0** |

So reinforcement and leadership can never be played in space battles, and
espionage never on cor, dag, kam, mus, myg, pol or tat.

### Fleets (`fleet`) **C**

* A fleet can be built on any planet the team owns (`fleet: IsValidBuild`:
  `planetTeam[p] == team`).
* Price = `ifs_freeform_fleet_cost[n]` where `n` is the number of fleets the
  team already has (`fleet: UpdateFleetCost` counts `planetFleet` entries equal to
  `playerTeam`): 0, 100, 200, ... 1300 for `n` = 0..13. The first fleet is free.
* Building where an enemy fleet sits marks the node contested
  (`main: CreateFleet` sets `planetFleet[p] = 0`).
* Accepting on an own planet that is already contested still builds:
  `fleet: Input_Accept` tries `SelectFleet` (needs `planetFleet[p] == team`,
  so it fails), then `IsValidBuild` (only `planetTeam[p] == team`), then
  `BuildFleet`, which calls `SpendResources(team, fleetCost)` and
  `main: CreateFleet`, which leaves 0 at 0. The player pays the fleet price
  for nothing. **C** `gc_core` refuses this build instead
  (`ActionError::Contested`). Normal play cannot reach it: a contested node
  lasts past a battle only after such a build under an enemy fleet on an
  own planet, and no move leaves an enemy fleet on an own planet without a
  battle. **I**

## 5. Turns, fleets and movement

* `planetFleet[node]` is `1`, `2`, nil (empty) or `0` (both teams' fleets are
  there: contested). Moving or building into a node held by the enemy fleet
  sets 0; leaving a contested node gives it back to the enemy
  (`main: MoveFleet`, `CreateFleet`, `DestroyFleet`). **C**
* A move is valid only along a lane (`to` in `planetDestination[from]`) and is
  refused only onto a node whose `planetFleet` equals the team
  (`fleet: IsValidMove` [18]-[25]). So at most one fleet per team per node,
  except that a contested node (0) is accepted: `main: MoveFleet` leaves it
  at 0 (the moving fleet merges with the team's fleet there) and the move
  starts a space battle (next point). **C** `gc_core` allows it too.
* After a move (`fleet: AttemptMove`): if the destination is owned by the
  enemy, or is now contested (`planetFleet == 0`), the next screen is
  `ifs_freeform_battle`; otherwise `ifs_freeform_summary`, which ends the turn
  (`summary: Input_Accept` calls `main: NextTurn`). **C** One move per turn: **I**
  (the screen flow after a move always leads to the end of the turn).
* A move can be undone within the same turn (`fleet: AttemptUndo`, checks
  `turnNumber`). **C**
* `main: NextTurn`: checks victory, then `turnNumber += 1`, switches the active
  team (`3 - playerTeam`), clears `launchMission` and `activeBonus`, and opens
  the fleet screen (human) or `ifs_freeform_ai`. `turnNumber` counts half-turns
  (one per side). **C**

## 6. Battles and results

* Battle type (`battle_mode: Enter`): if `planetFleet[planet] == 0` the
  available modes are `spaceMission` (space battle), else
  `planetMission[planet]` (ground). Moving onto an empty `starNN` node with an
  enemy fleet gives a space battle; `main: SaveMissionSetup` sends
  `world = planet` if `planetTeam[planet]` is set (0 included: 0 is truthy in
  Lua), else `"spa"`. **C**
* Launch (`battle_card: Next`): the first call shows the defender's card
  (`defending = true`, `SetActiveTeam(3 - playerTeam)`, pushes a second
  `ifs_freeform_battle_card`). The second call clears `defending`, switches the
  team back, calls `ScriptCB_SetSplitscreen(wasSplit)`, `main: SaveState` and
  `main: SaveMissionSetup`, then `ScriptCB_EnterMission()`
  (`ScriptCB_LaunchDemo(launchMission)` in `soakMode`). **C**
* On return, the shell reads the winner with `ScriptCB_GetLastBattleVictory()`
  (team number; 0 or less means no result) and calls
  `ApplyBattleResult(planetNext, winner)`, then shows `ifs_freeform_result`
  (`main: Enter`). In `soakMode` the winner is `math.random(2)`. **C**
* `main: ApplyBattleResult(planet, winner)`, loser = `3 - winner`: **C**
  * `fleetBattle = (planetFleet[planet] == 0)`.
  * Ground battle: `planetTeam[planet] = winner`, **except** when the planet is
    the loser's base (`planetBase[loser]`), which becomes `0` (neutral, and
    nobody can own it again). No ground battle is triggered there, because
    `fleet: AttemptMove` (and the AI's `UpdateMoveFleet`) only fight on an
    enemy-owned or contested node. A space battle still happens if both
    fleets meet on it, and changes no ownership. Only the debug cheat menu
    (`cheat: Input_Accept`, "Set as Player/Enemy Planet") can reassign it.
  * Credits as in section 3.
  * The loser's fleet at that node is destroyed (`DestroyFleet(loser, planet)`).
  * `recentPlanets` keeps the last three battle locations that are owned
    (`planetTeam > 0`) after the result, newest first, duplicates allowed
    ([113]-[128]). Space battles on unowned star nodes and a base that just
    turned neutral are not recorded. Read by the AI.
* Space win at an enemy planet chains into the ground battle: if after the
  result the attacker's fleet holds the node and the planet is still enemy
  owned, `result: Input_Accept` pushes `ifs_freeform_battle` again instead of
  ending the turn. **C**

## 7. Victory and end

`this.CheckVictory` is installed by one of four setters in `main`; it runs at
the start of `main: NextTurn` and a non-nil result opens `ifs_freeform_end`. **C**

| Setter | Used by | Rule |
|---|---|---|
| `SetVictoryPlanetLimit(limit)` | all fixed scenarios (`init_cw`/`init_gcw` call it with nil), custom type 1 | see below **C** |
| `SetVictoryBaseCapture()` | custom type 2 (unreachable: `customsetup: fnAdjustValue` steps over type 2 and nothing else sets it) | team 2 wins if `planetTeam[planetBase[1]] ~= 1`, team 1 wins if `planetTeam[planetBase[2]] ~= 2` **C** |
| `SetVictoryTurnLimit(n)` (n = `iVictoryTurn`; fallback 10) | custom type 3 | once `turnNumber >= 2n`: more planets wins, a tie goes to more credits, then the planet rule. Before that turn only the planet rule applies (tail-called every check), so a conquest win is possible on any turn **C** |
| `SetVictoryResourceLimit(n)` (n = `iVictoryCredits`, default 200; the function's own fallback of 1000 is never used) | custom type 4 | first team with raw `teamResources >= n` wins, else the planet rule **C** |

Planet rule (`main: SetVictoryPlanetLimit`, closure `CheckVictory`) with
`limit = nil`: on its first call it counts the planets with an owner
(`planetTeam > 0`) into `limit` and that call requires a team to own all of
them **and** the enemy to have no fleet left (`fleetPtr[3 - team]` empty). The
counted `limit` is kept in the upvalue, so later calls only require
`count >= limit`, with no fleet test. **C** A fresh closure is installed only
when the shell is re-entered forward with a saved state (after a battle):
`main: Enter` returns at once on a non-forward entry ([5]-[6]), and
`OneTimeInit` calls `LoadState` only when `ScriptCB_IsMetagameStateSaved()`;
`LoadState` re-runs `ifs_freeform_start_<scenario>` and so
`SetVictoryPlanetLimit(nil)`. **C** The effective rule is therefore: own every
planet that still has an owner. Enemy fleets only block the first victory check
after each battle reload; if the next half-turn has no battle, the following
check passes without the fleet test. **I** A captured base turns neutral and
drops out of that count.

## 8. Custom setup (`customsetup`, `init_custom`, `start_custom`) **C**

| Option | Field | Default | Range / values |
|---|---|---|---|
| Era | `iEra` | 1 (CW) | 1 CW, 2 GCW (toggled with `3 - iEra`) |
| Layout | `bRandomLayout` | true | true / false |
| Victory type | `iVictoryType` | 1 | 1 planets, 3 turns, 4 credits; type 2 (base capture) is skipped when cycling (`fnAdjustValue`) |
| Turn limit | `iVictoryTurn` | 10 | 5..100, step 1 or 10 |
| Credit limit | `iVictoryCredits` | 200 | 40..1000, step 10 (x10 with the triggers) |

* Fixed layout: ownership identical to `cw` / `gcw` above. Random layout:
  each team gets its three `planetStart` planets, the other planets (3-letter
  ids without an owner) are shuffled with 100 random swaps and split in half,
  `team = math.ceil(i * 2 / n)` (`start_custom: Start`).
* No starting fleets in custom games.

## 9. AI (`ifs_freeform_ai`)

Read in full from `out/scripts/ifs_freeform_ai.asm` (all 17 functions) and
the screens it hands over to. Ported in `gc_core::ai` (see the end of this
section).

Tuning constants (main chunk): `turncount = 5`, `fleetscore = 15`,
`enemyvaluescale = 0.5`, `threatscale = 0.5`, `aggression = 1`,
`autoaccept = true`, `showvalues = false` (debug display of the weights,
`DrawPlanetWeights`), `displayTime = 0`. **C** Constants written into the
functions themselves: `0.2` and `2` (exponents), `0.75` (build reserve),
`100` and `40` (purchase scales), `2^(i - 4)` (recent battles). **C**

### When the AI plays

* `main: NextTurn` pushes `ifs_freeform_ai` when the new active team has no
  controller (`joystick` nil), else `ifs_freeform_fleet`. **C**
* `main: Enter` calls `ai: Init` on every entry ([215]-[217]): it fills
  `weightScale[node] = SpreadWeightFromPlanet(node, 1)` for every node of
  `planetDestination`. When the shell is entered with a saved state and no
  saved battle or result screen applies, it pushes `ifs_freeform_ai` again
  for an AI team ([203]-[212]), so a game loaded during the AI's half-turn
  restarts that half-turn. **C**

### One half-turn (`ai: Enter` and the `Update` chain) **C**

`Enter` runs `CalculateWeights(playerTeam)` once and sets
`this.Update = CalculatePurchaseItem`. Every `Calculate*` step first points
`Update` at the next step, then calls `self:Update(dt)` at its end, so the
three decisions are all taken in the first frame, from the same weights,
each exactly once per `Enter`:

1. `CalculatePurchaseItem`: at most one purchase, then `CalculateBuildFleet`.
2. `CalculateBuildFleet`: either `UpdateBuildFleet` (after `displayTime` 2 s
   it calls `ifs_freeform_fleet:BuildFleet(team, planet)`, waits 1 s, then
   `CalculateMoveFleet`) or straight to `CalculateMoveFleet`.
3. `CalculateMoveFleet`: either `UpdateMoveFleet` (after 2 s
   `main: MoveFleet`, then 1 s with `autoaccept`, else until
   `Input_Accept` sets `displayTime = 0`; then it pushes
   `ifs_freeform_battle` if `planetTeam[next]` is the enemy or
   `planetFleet[next] == 0`, else `ifs_freeform_summary`), or `UpdateDone`,
   which pushes the summary.
4. `summary: Enter` calls `main: NextTurn` at once when `joystick` is nil.

So per half-turn: one purchase (if anything is affordable), at most one new
fleet, at most one move, and the turn ends. The build and the move read the
credits and fleets as left by the earlier steps, but `planetValue` from
`Enter`.

### Weights (`CalculateWeights(team)`, `SpreadWeightFromPlanet`) **C**

* `SpreadWeightFromPlanet(start, 1)` walks a FIFO queue and keeps the best
  weight per node, halving per lane: `weightScale[a][b] = 2^-distance(a, b)`.
* Pass over `pairs(planetTeam)` (planets only). Base value of an owned
  planet `p` (owner `> 0`): `0.5 * (victory + turn * turncount) + 0.5 * (defeat - fleetscore)`,
  e.g. 40 for Coruscant (60/20/3), 85 for a base (100/35/10). Its side is
  "own" when `planetTeam[p] == team`. A neutral base gets no base term.
* A fleet on `p` (any value of `planetFleet[p]`, 0 included) replaces it
  with `0.5 * (spaceVictory + fleetscore * enemyvaluescale + v) + 0.5 * (spaceDefeat - fleetscore)`
  (`16.25 + v / 2` with the GC numbers) and the side becomes "own" only when
  `planetFleet[p] == team` (contested counts as enemy).
* A planet at position `i` of `recentPlanets` (1 = newest; first match
  only) is scaled by `2^(i - 4)`: 1/8, 1/4, 1/2. Recent battlegrounds are
  worth less.
* Only positive values spread: `defenseValue[n][side] += value * weightScale[p][n]`
  for every node `n`.
* Then every fleet, on any node, the AI's own included: `side` is whether
  it is the team's fleet (contested: enemy); `threat = threatscale * defenseValue[node][not side]`,
  all computed before any is added ([109]-[131]), then
  `defenseValue[n][side] += threat * weightScale[node][n]`. A fleet on a
  deep-space node acts only through this step.
* `planetValue[n] = defenseValue[n][false] * aggression + defenseValue[n][true] * (1 - aggression)`;
  with `aggression = 1` only enemy-side value counts: the AI is drawn
  towards valuable enemy planets and enemy fleets that sit near its own
  value.
* `CalculateWeights` writes the global `fleet` (an undeclared local in the
  original source).

### Purchase (`CalculatePurchaseItem`, `PurchaseUnit`, `PurchaseTech`)

* `funds = teamResources[playerTeam]`. **C**
* Unit scale `= 100 +` the cost of every unit class the opponent owns
  (`pairs(ifs_purchase_unit_owned[3 - team])`, true entries). Every class of
  `ifs_purchase_unit_types` the team does not own with `cost <= funds` gets
  weight `scale / cost` (assault 1.0 against an opponent with only the free
  classes). **C**
* Only if one of the team's three slots is empty (`using == 0`): tech
  scale `= 40 +` the apply cost (`cost[true]`) of every card in the
  opponent's slots; every card with `cost[cards[team][i]] <= funds` gets
  weight `scale / price` (adrenaline 2.0 against empty enemy slots). A
  card may be bought while the same card is already slotted. **C**
* The draw is `r = math.random() * S` where `S` is the sum of the **unit**
  weights only: the card weights are added to another register (`R9`,
  [142]) than the total the draw uses (`R3`, [149]). The candidates are then
  walked with `pairs` and the first for which `r - weight` (accumulated)
  drops to `<= 0` is bought. **C** Consequences:
  * Exactly one item is bought whenever any is affordable (the sum of all
    weights is at least `S > r`). **C**
  * With no affordable unit, `r = 0` and the first card of the walk is
    bought. **C**
  * The table is keyed by fresh closures, so the `pairs` order follows
    their memory addresses: not knowable, and new on every call. Whether a
    card or a unit is bought depends on that order. **I** (the engine draws
    a uniformly random order).
* `PurchaseUnit(team, type)`: `owned = true`, `SpendResources(cost)`.
  `PurchaseTech(team, i)`: if the card is not researched, it is researched
  for `cost[false]` and **not** slotted; otherwise it goes into the first
  empty slot for `cost[true]`. **C**

### Fleet build (`CalculateBuildFleet`, `UpdateBuildFleet`) **C**

* Price from `ifs_freeform_fleet:UpdateFleetCost` (section 4). No build if
  it is nil (list exhausted) or above `funds`.
* Candidates: own planets with `planetFleet[p]` nil. The AI never builds
  under an enemy fleet.
* Pressure `c[p] = 1 + sum over fleets (+1 for enemy or contested, -1 for
  own) * weightScale[fleetNode][p]`; weight `2^(0.2 * planetValue[p] + 2 * c[p])`.
* Draw `r = random() * total * funds / (funds - 0.75 * cost)` (just
  `total` when the fleet is free); no build when `r` passes the total. So a
  fleet is built with probability `1 - 0.75 * cost / funds`, always when it
  is free (the first fleet). **C** (formula), **I** (arithmetic)

### Move (`CalculateMoveFleet`, `UpdateMoveFleet`) **C**

* Candidates: every node with `planetFleet == playerTeam` (the new fleet
  included; not contested ones), every neighbour with
  `planetFleet ~= playerTeam` (`[26]`; a contested neighbour passes, as in
  `fleet: IsValidMove`), weight
  `2^(0.2 * (planetValue[to] - planetValue[from]))`.
* `r = random() * total`: a move is **always** made when one exists, a bad
  one only less often. The AI has no "hold" option; it ends its turn
  without moving only when it has no fleet or every lane is blocked by its
  own fleets. **C** (code), **I** (wording)
* It never backs out of a battle: `battle: Enter` sets
  `allowBack = joystick and ScriptCB_IsScreenInStack("ifs_freeform_fleet")`,
  nil for the AI, and names the accept button "next". Its bonus card is
  drawn in `battle_card: Enter` (section 4). The battle and result screens
  only advance on their own (`displayTimer = 5`) in `soakMode`. **C**

### The human's suggested move

`fleet: SelectFleet` sets the cursor's default destination with
`fleet: GetSuggestedMove`: `CalculateWeights` for the human's team, then a
random pick among neighbours without the team's own fleet with weight
`2^(planetValue[to] - planetValue[from])` (no `0.2` factor). **C** It only
moves the cursor and is not part of the AI.

### Port (`gc_core::ai`)

`next_action` plans the half-turn on its first call in the Command phase
(`plan_half_turn`: weights, purchase, build, move, on the state left by
each step) and returns it one action at a time: `BuyUnit` / `SlotBonus` /
`ResearchBonus`, `BuildFleet`, then `MoveFleet` or `EndTurn`; then
`StartBattle`, `AutoResolve` and `EndTurn`. The rest of the plan is kept in
`GameState::ai_plan`, so it survives a save and load. Differences, all documented in the module: `f64` instead of 32-bit
floats and the engine's RNG instead of `rand()`; the purchase walk order is
a random shuffle; a unit class costing 0 is never offered; the screen
timers are not modelled.

Measured with the fixture rules and auto-resolved battles
(`cargo test --release -p gc-core --test ai_soak -- --ignored --nocapture`):

* AI against AI, 500 games over the six scenarios and six custom variants:
  every game ended. Half-turns: median 428, 90th percentile 1794, maximum
  5053. Battles per game: median 236, maximum 2747. Wins: team 1 227,
  team 2 273. Two equal AIs with coin-flip battles trade planets back and
  forth, and the planet rule also needs the loser to have no fleet after a
  battle (section 7), hence the long tail. Turn-limit games end at their
  limit and team 2, which plays the last half-turn before the check, won
  34 of 41 of them; base capture ended within 125 half-turns.
* AI against a player choosing uniformly random legal actions, 200 games,
  sides alternating: the AI won 198 (99.0 %).

## 10. Other findings

* Cheat menu (`ifs_freeform_cheat`): buttons labelled "+100/+1000/+10000
  Credits" actually add 10, 100 and 1000 (`cheat: Input_Accept`). **C**
* `main: SpendResources` returns nil without spending when funds are short. **C**
* `init_common: ifs_freeform_init_common` defines `cameraOffset` for a `neb`
  planet that no era uses. **C**

## Open questions

1. How the engine applies `team_bonus_*` inside a mission: `ActivateBonus` is
   an engine callback, and none of the 134 `mission.lvl` scripts references it
   or `team_bonus_`. (Purchased units are applied by script: see section 4,
   Units.)
2. Exact reload sequence after a battle (`main: Enter` -> `LoadState`) was read
   but not traced for every branch (`curScreen` values like `battle_card_1`).
3. Answered (section 9): the AI buys exactly one item per half-turn when
   anything is affordable, drawing over the unit weights only, and builds
   a fleet with probability `1 - 0.75 * cost / credits`. Still open: the
   `pairs` order of the purchase table (closure addresses), which decides
   between cards and units; the port draws a random order.
4. Whether the "research" price (`cost[false] = 100`) can ever apply in GC.
5. What `ifs_freeform_sides` changes for the fixed scenarios (it is pushed when
   `setupSides` is set).
