# Game object classes: `entc`, `wpnc`, `ordc`, `expc`

The munged form of the modding tools' `.odf` files: soldier, vehicle and prop
classes (`entc`), weapons (`wpnc`), ordnance (`ordc`) and explosions (`expc`).
Decoder: `crates/swbf-assets/src/odf.rs` (+ `odf/db.rs`, `odf/views.rs`,
`odf/names.rs`). CLI: `gctool odf`.

## Layout

| Chunk | Contents |
| --- | --- |
| `entc` / `wpnc` / `ordc` / `expc` | one class; its children are the fields below |
| `BASE` | cstr: the parent class name, or for a root class the engine class label (`soldier`, `cannon`, `bolt`, `explosion`, ...) |
| `TYPE` | cstr: the class's own name |
| `PROP` x n | u32 FNV-1a hash of the property name ([`ucfb::fnv1a`], ASCII `\| 0x20`), then the value as a cstr |

- Property names are stored only as hashes. Values are the `.odf` text as
  written: `"0.80"`, `".25"`, `"1e+37"`, `"0.0 1.8 0.0"`, `"253 43 43 100"`,
  `"IMP\impstrp;imp_1st_stormtrooper"`, sound names with a `" defer"` suffix.
- Keys repeat and order matters: list keys (`WeaponName`, `DropItemClass`,
  `ControlSpeed`, `VOSound`) and sections (`WeaponSection`, `CameraSection`
  followed by the keys that belong to them). Within one class a later scalar
  value replaces an earlier one (the retail pistol ordnance sets `BlurLength`
  twice).
- A class carries only the properties it sets. Inheritance follows `BASE`.
- Classes live inside `lvl_` sub-levels; each sub-level is self-contained, so
  the same class appears in many sub-levels and files (5463 class chunks for
  2304 distinct classes in the retail data).

Engine class labels found at the chain roots (all 61 are in
`odf::db::ENGINE_LABELS`): `entc` soldier, prop, armedbuilding,
destructablebuilding, flyer, hover, walker, commandpost, door, light, mine,
powerupitem, powerupstation, cloth, ...; `wpnc` cannon, launcher, grenade,
melee, dispenser, remote, repair, detonator, ...; `ordc` bolt, bullet,
missile, shell, sticky, beam, emitterordnance, ...; `expc` explosion. Kinds
mix: the guided rockets are `entc` classes on `flyer`, and one `ordc` class
inherits from such an `entc`.

## Inheritance and the merged view

`OdfDb` loads any number of files, keeps the first copy of each class name
(case-insensitive, like the engine) and records later copies that differ as
conflicts. Load in the game's order: `ingame.lvl` (the `com_*` bases such as
`com_inf_default`), then the side files, then the map.

- `chain(name)`: the class and its ancestors, most derived first; stops at a
  `BASE` that is not a loaded class (the engine label). Cycles and chains
  deeper than 64 are errors. `Resolved::unresolved_base()` flags a chain cut
  short by a missing class.
- `Resolved::get(key)`: the last value of the most derived class that sets
  the key. `all(key)`: every value that class gives it (lists).
- `Resolved::merged()`: every value not overridden by a more derived class,
  root first, each class's values in file order, so sections stay together.

This "the most derived class that sets a key supplies all of its values" rule
is our reading. It matches every retail chain we looked at (lists and
sections are only ever set by one class of a chain), but the engine's exact
merge of a list key set at two levels is not known.

## Property names

The dictionary (`odf/names.rs`) has 721 names: every one hashes to a value
seen in the retail files.

- `KNOWN` (518): known `.odf` keys tried one by one (including numbered
  forms such as `WeaponName3`), identifiers found in property values and in
  the Lua scripts, and small searches where a chance hit is very unlikely
  (two words from a 675-word vocabulary built from the names found: 0.08
  chance hits expected over the whole search; four words from a focused
  80-word one: 0.06). `EndLightColor` is here too: a focused search found
  it and its sibling `EndLaserGlowColor`, guessed from it, hit as well.
- `INFERRED` (203): hits from larger searches (two words from 6,900 tokens
  taken from values and scripts, three words from 730 tokens). With a 32-bit
  hash those searches produce chance hits (about 6, 9 and 33 expected), so
  every hit was kept only when the name fits the values and the class (a
  family such as `HoloLightRadius`/`HoloRotateRate`/... on the hologram
  classes, `DeathShakeRadius`/`...Delay`/`...Force` on the AT-AT), and
  rejected otherwise (`PoopSendHeader`, `RubbleSimon`, `DogCollidible`, ...).
  `gctool odf` marks these names with `~`. Treat them as likely.

Coverage (`gctool odf --check`, kept classes, distinct hashes / property
values):

| Classes | Distinct hashes named | Values named |
| --- | --- | --- |
| whole install, all 2304 classes | 721 / 1084 (66.5%) | 40007 / 43465 (92.0%) |
| soldiers (162) | 124 / 189 (65.6%) | 96.8% |
| weapons (327) | 201 / 239 (84.1%) | 96.3% |
| ordnance (251) | 89 / 117 (76.1%) | 90.9% |
| explosions (211) | 51 / 52 (98.1%) | 98.6% |
| other entities: vehicles, props, lights, ... (1353) | 416 / 662 (62.8%) | 88.8% |
| Mos Eisley load set (`ingame`, `side/imp`, `side/all`, `tat/tat2`), 590 classes | 602 / 826 (72.9%) | 91.4% |
| its soldiers (73) | 105 / 120 (87.5%) | 98.7% |
| its `imp_inf_*` / `all_inf_*` classes and every weapon, ordnance and explosion they use (238) | 401 / 496 (80.8%) | 96.6% |

What is left unnamed is mostly vehicle handling (flyer and hover tuning),
hero voice cues, and the per-line chatter of a few creatures.

## Typed views

`odf::views` reads the merged view into `SoldierClass`, `WeaponClass`,
`OrdnanceClass` and `ExplosionClass`; `OdfDb::weapon_path` follows weapon →
`OrdnanceName` (and `SecondaryOrdnanceName`) → `ExplosionName` /
`ExplosionImpact` / `ExplosionExpire`. Fields are `Option`s: `None` means no
class in the chain sets the key and the engine uses a built-in default we do
not know.

Retail numbers (`gctool odf ingame.lvl side/imp.lvl side/all.lvl --class
imp_inf_rifleman --class all_inf_rifleman --typed`):

| | `imp_inf_rifleman` | `all_inf_rifleman` |
| --- | --- | --- |
| chain | `< imp_inf_default_rifleman < imp_inf_default < com_inf_default < soldier` | same shape, `all_*` |
| health, run / strafe speed, jump | 400, 7.0 / 5.25 m/s, 1.78 m (`com_inf_default`) | same |
| sprint | `ControlSpeed sprint 1.50 0.50 0.35`; energy 120, sprint drains 20/s, roll costs 25 | same |
| eye height stand / crouch / prone | 1.8 / 1.3 / 0.5 m (`CameraSection` blocks) | same |
| models | `imp_inf_stormtrooper`, 1st person `IMP\impstrp;imp_1st_stormtrooper` | `all_inf_soldier` + `OverrideTexture all_inf_soldierdesert`, `all\alltroop;all_1st_trooper` |
| slots | 1 `imp_weap_inf_rifle` (5 spare clips), 2 pistol, 3 thermal detonator (channel 1, 4), 4/5 award rifle and pistol | 1 `all_weap_inf_rifle` (6), 2 pistol, 3 thermal detonator (channel 1, 4), 4/5 award pistol and rifle |
| primary weapon | `ShotDelay 0.166` (6.0 shots/s), 50 rounds, reload 1.5 s | `ShotDelay 0.2` (5 shots/s), 50 rounds, reload 1.5 s |
| spread | yaw/pitch 0.225, +0.75 per shot up to 1.25, recovers 2.0/s (`com_weap_inf_rifle`) | same |
| recoil, zoom, AI ranges | light 1.0 / heavy 0.2 for 0.1 s; zoom 2.5x; min/optimal/max 0/24/64 m | same |
| ordnance | `imp_weap_inf_rifle_ord` bolt: 300 m/s, 0.8 s life, 60 damage, vehicles x0.1 | `all_weap_inf_rifle_ord`: 300 m/s, 0.8 s, 75 damage |

The thermal detonator: `com_weap_inf_thermaldetonator` (grenade, offhand,
`ShotDelay 1.3`) fires `imp_weap_inf_thermaldetonator_ord` (sticky, 25 m/s,
gravity 1.25, rebound 0.2) whose `ExplosionExpire` is
`imp_weap_inf_thermaldetonator_exp`: 450 damage, full within 4.5 m, none past
6.5 m, push 10.

## Verification

- `gctool odf --check` over every `.lvl` of the install (166 files outside
  `sound/` and `movies/`; 45 hold classes): 5463 class chunks decoded, 0
  decode or walk problems, every class resolves (0 cycles, 0 unresolved
  bases, longest chain 4 classes), every class reads into its typed view, 0
  references to missing classes (soldier weapons, weapon ordnance, ordnance
  explosions). 8 later copies over 5 classes differ from the first copy
  (lights and props on several maps; none in the side files).
- The same check on the Mos Eisley load set (`ingame.lvl`, `side/imp.lvl`,
  `side/all.lvl`, `tat/tat2.lvl`): 1819 chunks, 590 classes, 0 problems, 0
  conflicts, 0 dangling references.
- Retail chunks never hold anything but `BASE`, `TYPE` and `PROP`; the
  decoder rejects other fields, so the clean sweep confirms the layout.
- Unit tests build classes by hand (repeats, missing `TYPE`, short `PROP`,
  non-UTF-8 values, cycles, deep chains, duplicates and conflicts, weapon
  slots, camera sections, the weapon → ordnance → explosion path). One test
  reads the real riflemen from the install when it is present.

## Unknown

- Three keys set next to `MaxDamage` on most infantry ordnance, overridden
  together with it: `0x955f71e9` (rebel rifle 50, imperial rifle 40, pistol
  40, shotgun 15, rocket launcher 1500, bombs 4000, sniper rifle and tracers
  -1), `0xa74561b2` (0.2, 0.4, 0.4, 0.0, 0.0, 0.75, 0) and `0xee08d1ba` (0.1,
  0.2, 0.2, 0.1, 0.5, 10.0, 0). They look like a damage-over-distance rule (a
  distance and two factors, disabled with -1) but no name was found.
- `0x97481656`: 0.25 on infantry ordnance, 0.5 on the award (elite)
  weapons' ordnance.
- `0x01a333e4` (0 on every cannon), `0x91454d44` (1 on shotguns and sniper
  rifles only) and `0xe60cd1c3` (shotgun 1.25, sniper 0.6, turrets 0.1-0.6).
- `0x7241c3bb`: a second choke sound on soldiers (`impmalechoke`, next to
  `ChokeSound impmaleforcechoke`).
- Meanings, as opposed to names: the three `ControlSpeed` factors (read as
  forward / strafe / turn), what the `AimFactor*` percentages scale, the unit
  of spread (looks like degrees), and the engine defaults for keys a chain
  leaves unset (no soldier sets `SkeletonName`; `all_weap_inf_rifle` sets no
  `FirePointName`).
- Which sub-levels the game actually loads: the mission scripts read only
  some sub-levels of each side file (`ReadDataFile("SIDE\\imp.lvl",
  "imp_inf_rifleman", ...)`); `OdfDb` loads all of them. Since the copies
  agree, this changes which classes exist, not their values.
