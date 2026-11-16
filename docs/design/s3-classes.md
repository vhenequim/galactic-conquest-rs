# S3 with revive: the plan

Status: plan, 2026-11-16. The skeleton (section 9.1) is on master; the four
build modules (9.2 to 9.5) start from it in their own worktrees. This file
merges the two architect designs (`out/s3/design-feel.md`, player and feel
first; `out/s3/design-systems.md`, systems and AI first; both gitignored) into
one set of numbers. Where they differed, this file decides, and the decision is
marked **(decided)**. Values marked **(ours)** are not in the original data.
ODF numbers were read with `gctool odf ... --typed` on the install (dumps in
`out/s3arch/`) and `gctool mission tat2c_con`.

Rules it builds on: `docs/design/clone-wars.md` sections 4.2 (tickets), 4.3
(CIS refill), 6 (revive and repair), 7.2 (droid targeting), 12 (gates);
`docs/design/tactical-brainstorm.md` section 5 (T3).

The one goal: longer, more tactical matches (median 9 to 12 min, from 7.7)
from systems (downs, revives, repair, waves, classes, grenades, orders), never
from tickets (150 stays). `battle-sim` stays pure and deterministic; the lab
and the app replay the same match; the GCW keeps working.

---

## 0. Summary

| Piece | What it adds | Era |
|---|---|---|
| T3 | `Life::Downed`, bleed-out, revive by anyone (5 s, 25%), headshots and explosive overkill kill outright, tickets only on real deaths, spawn waves (12 s Republic, 15 s CIS), the finishing rule, the downed player | both (Downed only on Downed sides) |
| Support (CW2a part) | clone engineer-medic (2 s full revive, bacta and ammo packs), B1 engineer repair beam (4 m, line of sight, 75 HP/s), no droid regeneration, clone regeneration capped at 50% | Clone Wars |
| Classes | clone rifleman, engineer-medic, sniper, heavy; B1 rifleman, B1 engineer, B1 sniper, B1 rocketeer; the B2 unchanged. Original weapons, our gunplay | Clone Wars |
| Arms | weapon slots and switching, the pistol's heat, shotgun pellets, the scoped sniper rifle with a glint, rockets with splash, thermal detonators (arc, cook, bounce, blast), packs | Clone Wars |
| Orders | the human leads Republic fireteam 1: follow, regroup, hold, attack, defend, suppress, flank, revive me | both |
| Class pick | class cards on the spawn screen with kits and limits; bots keep a fixed composition per squad | both (GCW: one class a side) |

Build order: the **skeleton** (done, hash-neutral), then **four modules in
parallel worktrees**: `t3-support`, `arms`, `squads-orders`, `app`; then
**integration** (the default era flip, the full lab, balance, one re-bless per
baseline, docs).

---

## 1. Rules with numbers

### 1.1 Downed and revive (T3)

The rule is a side setting, `ZeroHealth::Downed | Destroyed`, read from the era
(`SideRules.on_zero_health`) into `TeamSetup.zero_health`. Clone Wars: `rep`
Downed, `cis` Destroyed. GCW: both Downed (section 6). The era-less path
(`MatchSetup::from_scene`: the arenas, unit tests) is Destroyed.

| Rule | Value | Source |
|---|---|---|
| Going down | health reaches 0 from a non-head hit on a Downed side | T3 |
| Dies outright instead | (a) the final hit is a head hit; (b) explosive overkill: explosive damage minus health left ≥ 100; (c) a third zero-health in one life (`max_downs` 2); (d) kill zones; (e) a Destroyed side | user rule; brainstorm 5.1; (b) **(ours)** |
| Downed body | 100 HP (`downed_health`), apart from max health; any damage subtracts | brainstorm 5.1 |
| Finishing | the body at 0 HP, or any head hit on a body, is a real death (`DeathCause::Finished`). DC-15A 2 torso hits (150), E-5 2 (170), B2 2, pistol 2 (100), sniper 1 | brainstorm 5.1 |
| Bleed-out | 25 s on the first down of a life, 12 s on the second; paused while a revive runs | user rule; brainstorm 5.1 |
| Give up | human: hold Space 1.0 s (the app sends `give_up` after the hold). Bot: rule in 3.4. A real death credited to the downer | brainstorm 5.1 |
| Revive by anyone | hold interact (F) within 1.5 m of the body's chest horizontally and 1.2 m vertically, 5.0 s; up at 25% of max health (40 HP of 160), crouched | user rule |
| Revive by the medic | 2.0 s, up at full health | user rule |
| Getting up | 0.4 s crouched before the revived soldier may fire (`up_until`) | brainstorm 5.1 |
| While reviving | no fire, ADS, sprint or reload; moves at most 1.0 m/s | ours |
| A revive ends when | the reviver's feet move more than 0.75 m from where it started, it fires, sprints or releases interact, the body dies, or the reviver goes down | **(decided)**, feel 2.2 |
| A hit on the reviver | pauses the revive 0.5 s and keeps the progress | **(decided)**, systems; a module may add `hit_cancels` (default false) for play-tests |
| One reviver per body | the first to start holds it (ties: lower soldier id); a second hold does nothing | brainstorm 5.2 |
| The downed soldier can | look ±70° yaw and −10° to +40° pitch around its body heading (human), call a medic (F, once per 8 s; a shout heard within 30 m by everyone), give up | feel 2.1 |
| The downed soldier cannot | move, fire, capture, see for perception, block movement | brainstorm 5.1 |
| Tickets | 0 on a down. A real death: the class's `ticket_cost` (clone 1.0, every B1-bodied class 0.5, B2 1.0) in half-units as today | clone-wars 4.2 |
| Hitboxes | a body keeps lying hitboxes: the death clip held on its last frame, lifted 5 cm | brainstorm 5.1 |
| Unit cap | a downed soldier counts toward its team on the field (`Match::spawn` counts `on_field()`), so revives never put more than `units` on the field | ours |
| Score | `Score.downs` (downs dealt), `revives`, `repair_hp`; `kills` stay real deaths | ours |
| Kill credit | bleed-out and give-up credit the downer (`Life::Downed.by`); `Finished` credits the finisher | ours |

### 1.2 Spawn waves

| | Republic | CIS | GCW (both) | Era-less (`from_scene`) |
|---|---|---|---|---|
| Rule | `Respawn::Waves { seconds: 12.0 }` | `Waves { 15.0 }` | `Waves { 12.0 }` | `Respawn::Individual` (today's `conquest.respawn_wait`, 5 s) |

- Wave k of a side is at tick `round(k * W / dt)` from the match start (k ≥ 1;
  `Respawn::wave_at_or_after`). The start wave (`start_wave_seconds` 3.0) is
  unchanged.
- `ready_at` = the first wave tick at or after `death_tick + clip`, with
  `clip` = 1.5 s for a soldier killed outright and 0 for one who dies from the
  downed state. The wait runs from the moment you go down; giving up never
  costs extra time. No droid waits more than 15 s plus the clip, no clone more
  than 12 s plus the clip.
- CIS refill (clone-wars 4.3), AI side: a dead droid returns to its own squad;
  a squad with a living member spawns its dead at the owned post nearest that
  member; a wiped squad re-forms whole at the commander's post for it. The B2
  keeps its alive cap (8).
- The spawn screen shows "Next wave in N s" (`Match::next_wave`).

### 1.3 Support: medic, repair, regeneration

| Rule | Value | Source |
|---|---|---|
| Clone engineer-medic | `rep_inf_ep3_engineer`, one per fireteam; revive 2 s to full | user rule |
| Repair beam | B1 engineer `cis_inf_engineer`. Eye to target chest ≤ 4.0 m (fusion cutter `LockOnRange 4`), clear line (`SceneWorld::clear_line`), 75 HP/s, only friendly `BodyKind::Droid` classes below max health, never itself. B1 1 → 120 HP in 1.6 s, B2 1 → 265 in 3.5 s | user rule; ODF (`DroidHealth 0`, so the rate is ours) |
| While repairing | no fire (fire input ends the beam), moves at most 1.0 m/s. Any hit on the engineer ends the beam and blocks a restart for 0.5 s **(ours)** | user rule |
| Visible and audible | `Match::interactions()` exposes the beam; the app draws a 2 cm orange-white beam from the engineer's `hp_fire` to the target chest, `com_sfx_repair` sparks, the `com_weap_inf_fusioncutter_fire` loop within 40 m, a faint orange shimmer on the target | user rule; ODF names |
| Regeneration | clones: delay 6 s, 40 HP/s (today), capped at 50% of max (80 HP), `regen_cap: 0.5`. Every droid class: `regen_rate: 0`. GCW: unchanged (to full) | user rule |
| Clone packs | the medic's `rep_weap_inf_powerup_dispenser` drops `com_item_powerup_dual` (ODF `SoldierHealth 200`, `SoldierAmmo 2`, `LifeSpan 30`, dispenser `MaxItems 4`). Thrown 3 m forward (0.3 s, `com_weap_throw`). A friend within 1.2 m who needs health, ammo or grenades picks it up: +80 HP at once (200 × 0.4), past the regen cap; +2 primary clips; +1 grenade. Lies 30 s. Carried 3; one returns every 30 s; 8 s between drops; at most 4 of one medic's on the ground | ODF; counts, cooldown, refill **(ours)** |
| CIS packs | `cis_weap_inf_powerup_dispenser`: ammo and grenades only, no health (droids heal only by the beam) | **(decided)** |

### 1.4 Classes and loadouts

`tat2c_con` really fields (`SetupTeams`): `rep_inf_ep3_rifleman` (min 9, max
25), `rep_inf_ep3_rocketeer`, `_sniper`, `_engineer`, `_officer`,
`_jettrooper` (1 to 4 each); `cis_inf_rifleman` (the B2, 9 to 25),
`cis_inf_rocketeer`, `_sniper`, `_engineer`, `_officer`, `cis_inf_droideka`.
Our B1 rifleman `cis_inf_marine` stays an extra class (CW1a). S3 takes the
rifleman, engineer, sniper and rocketeer of each side. Not in S3: officers, jet
troopers, droidekas, heroes, detpacks, mines, autoturrets, the clones' fusion
cutter, the B2's trishot and wrist rocket, award weapons, smoke.

**Health (decided, feel 4):** every clone class 160, every B1-bodied class
120, the B2 265. Classes differ by kit and speed, not health (the ODF's 300 and
550 would break the 2-to-3-hit rule). The class blocks are in
`tuning::s3_classes()` and `crates/battle/assets/tuning.ron` (skeleton).

| Class | Model | Run / sprint m/s | Slot 1 | Slot 2 | Gadget (G) | Role |
|---|---|---|---|---|---|---|
| Clone rifleman `rep_inf_ep3_rifleman` | `rep_inf_ep3trooper` | 7.0 / 9.1 | DC-15A (unchanged) | DC-17 hand blaster | 2 thermal detonators (ODF 4) | `Rifleman` |
| Clone engineer-medic `rep_inf_ep3_engineer` | `rep_inf_ep3armoredpilot` | 7.0 / 9.1 | blaster shotgun | none | 3 bacta and ammo packs | `Medic`: 2 s full revive |
| Clone sharpshooter `rep_inf_ep3_sniper` | `rep_inf_ep3sniper` | 8.0 / 10.4 (ODF run 8) | sniper rifle | DC-17 hand blaster | 1 thermal detonator (ODF 2) | `Sniper` |
| Clone heavy `rep_inf_ep3_rocketeer` | `rep_inf_ep3heavytrooper` | 6.0 / 7.8 (ODF run 6) | rocket launcher | DC-17 hand blaster | 1 thermal detonator (ODF 2) | `Heavy` |
| B1 rifleman `cis_inf_marine` | `cis_inf_bdroid` | 6.3 / 8.2 | E-5 (unchanged) | none (the ODF's launcher is dropped) | 1 thermal detonator (ODF 2) | `Rifleman` |
| B1 engineer `cis_inf_engineer` | `cis_inf_bdroid` | 6.3 / 8.2 | blaster shotgun | (the beam on interact) | 3 ammo packs | `Engineer`: repair beam |
| B1 sniper `cis_inf_sniper` | `cis_inf_bdroid` | 7.2 / 9.4 (0.9 × 8) | sniper rifle | blaster pistol | 1 thermal detonator | `Sniper` |
| B1 rocketeer `cis_inf_rocketeer` | `cis_inf_bdroid` | 5.4 / 7.0 (0.9 × 6) | rocket launcher | blaster pistol | 1 thermal detonator | `Heavy` |
| B2 `cis_inf_rifleman` | unchanged | 4.2 | wrist blaster | none | none | `Armour`, unchanged |

Every B1-bodied class has the B1's droid traits: `ticket_cost` 0.5,
`suppression` 0.5, `flinch` 0, `head_aim_range` 0, `BodyKind::Droid`,
`regen_rate` 0, call sign `B1-ddd`. Clone classes: `BodyKind::Organic`,
`regen_cap` 0.5, call sign `CT-dddd`. `taken.explosive` is 1.0 on every class.

**Weapons** (vanilla CIS weapons equal the Republic's). The arms module owns
the table (`arms::arms_for`, one source in Rust; `arms::loadout` is the
display copy and must stay equal to it).

| Weapon (ODF) | ODF as read | S3 values |
|---|---|---|
| `rep/cis_weap_inf_pistol` | 5/s semi (`ShotDelay 0.2`), 45 damage, 200 m/s, `HeatPerShot 0.175`, `HeatRecoverRate 0.3`, `HeatThreshold 0.25`, clip 0 | base **50**, head 2.0, limb 0.75, **no falloff** (decided: a falloff to 0.6 puts the B1 at exactly 4 hits, inside the 5% margin); 5/s semi; heat per ODF: overheats after 6 shots (1.05), usable again under 0.25 (about 2.5 s); bolt at the DC-15A's speed; hip 0.6°, aimed 0.15°; overheat sound `com_weap_energy_depleted` pitch 0.5; switch to it 0.35 s |
| `rep/cis_weap_inf_shotgun` | 1/s, 8 pellets a shot, `RoundsPerClip 40` (5 shells), reload 1.75 s, 65 a pellet, spread yaw 4.5 pitch 3 | 8 pellets × **25**, head 1.5, limb 0.75, falloff 8 → 24 m down to 0.4; cone half-angles 3.0° yaw × 2.0° pitch, uniform; 1.0 shot/s; clip 5 shells, 25 spare **(ours)**; reload 1.75 s. 200 on a torso at ≤ 8 m: downs a clone, destroys a B1, a B2 needs 2 |
| `rep/cis_weap_inf_sniper_rifle` | `ShotDelay 0.8`, single, clip 8, reload 2 s, 300 damage, 2000 m/s, `ZoomMin 2 ZoomMax 8`, `SniperScope 1`, `ScopeTexture weapon_scope3` | base **140**, head 2.0, torso 1.0, limb 0.75, no falloff; 1.25/s semi; clip 8 + 24 spare; reload 2.0 s; bolt 2000 m/s; hip cone 4°, no hip crosshair; scoped 0° still, 2.0° moving, crouch × 0.75; scope-in 0.30 s; zoom 4× and 8× |
| `rep/cis_weap_inf_rocket_launcher` | clip 1, reload 4 s, `InitialSalvoDelay 0.25`; missile 100 m/s, gravity 0, 500 direct; explosion 400 inner 1 outer 3 m, shake 0.5 for 0.6 s | direct **200**, splash **180** inner 1.0 outer 3.0 m (decided: 160 would equal a clone's health); 100 m/s straight, gravity 0, no lock-on; **arms at 5 m** (before that: direct only, no blast); fire delay 0.25 s; 1 loaded + 3 spare; reload 4.0 s; ADS 2× in 0.45 s; hip 3°, aimed 0.2° still, moving × 3 |
| `rep/cis_weap_inf_thermaldetonator` | `ShotDelay 1.3`; ordnance 25 m/s, `Gravity 1.25`, `Rebound 0.2`, `Friction 2.0`, `LifeSpan 0.6`; explosion 450 inner 4.5 outer 6.5 m, shake 0.5 for 0.75 s; ranges 12/18/24 | section 1.5 |
| `*_weap_inf_powerup_dispenser` | drops `com_item_powerup_dual` | section 1.3 |
| `cis_weap_inf_fusioncutter` | `LockOnRange 4` | the repair beam (1.3) |

Slot switch: 0.6 s to a primary, 0.35 s to the sidearm (`ArmSpec.switch_time`).
Bots and the human both switch with `SoldierInput.slot`.

### 1.5 Ordnance: rockets, grenades, splash

**Splash** (one function, `arms::splash_damage`): `D` for `d ≤ inner`,
`D·(outer − d)/(outer − inner)` to `outer`, 0 beyond; times the target's
`taken.explosive`. **Cover:** two rays from the blast point (lifted 0.3 m) to
the target's chest and head; either clear gives full damage, both blocked none.
**Self-damage** 0.5 (`Splash.self_scale`, decided). Friendly damage follows
`MatchConfig::friendly_fire` (off). Splash hits downed bodies (finishes them).
An explosion is a `NoiseKind::Explosion` heard within 150 m.

**Rocket:** a bolt with `ProjectileKind::Rocket`, swept like bolts against the
world and hitboxes. On impact past 5 m: direct 200 to the soldier hit (no zone
multiplier), then the 180 / 1.0 / 3.0 blast at the impact point. Direct plus
splash 380 destroys a B2 (265) and kills a clone outright (380 − 160 ≥ 100);
splash alone (180) downs a full clone and destroys a B1 within 1.67 m.

**Thermal detonator** (`GrenadeFlight`):

| Field | Value |
|---|---|
| Input | G pressed pulls the pin and starts the fuse; release throws (0.25 s release). Right mouse held at release lobs underhand |
| Fuse | **3.0 s** from the pin pull **(ours)**; the ODF's `LifeSpan 0.6` is a flight time. Held past 3.0 s it blows in hand |
| Throw | overhand 16 m/s at view pitch + 10°, underhand 8 m/s at + 5° **(decided, systems: the ODF's 25 m/s would throw 51 m)**; from eye + 0.3 m forward + 0.2 m right. Lands 12.4 m out at view pitch 0 on flat ground, about 22 m at best (the ODF's `MaxRange 24`) |
| Gravity | 1.25 × 9.81 = 12.26 m/s² (ODF) |
| Bounce | restitution 0.3 **(ours; ODF 0.2)**, rolling friction 2.0 per s (ODF), at rest under 0.5 m/s on a floor (normal y > 0.7); sticks to nothing; passes through soldiers |
| Cooldown | 1.3 s between throws (ODF `ShotDelay`) |
| Damage | **180** (450 × 0.4), inner **2.0 m (decided; ODF 4.5)**, outer 6.5 m (ODF). Lethal on a full clone within 2.5 m (downs it), a B1 within 3.5 m; a B2 survives one at any range (180 < 265); overkill kills a clone with ≤ 80 HP left inside 2 m outright |
| Tells | red light (`com_sfx_weap_grenade_red`, 252 67 67) blinking 2 → 8 Hz over the fuse; bounce sound `com_weap_inf_grenade_bounce` heard within 15 m; "Grenade!" callout |
| Carried | rifleman 2; sniper, heavy, B1 rifleman, B1 sniper, B1 rocketeer 1; engineers and the B2 none. Refilled at spawn; +1 from a pack |

### 1.6 Sniper scope and glint

- Scope (app): right mouse, 0.30 s; a full-screen `weapon_scope3` mask, field
  of view ÷ 4 or ÷ 8 (mouse wheel), sensitivity scaled by the zoom. The sim
  sees `gun.ads` and the aim (sway goes through `Aim::shake`, which the sim
  already reads, so it replays).
- Sway: ±0.12° at 0.35 Hz still, × 3 moving. Shift holds the breath: 3 s at
  ±0.02°, then 3 s at × 1.5 while it recovers (app, human only).
- **Glint:** a soldier whose active slot has a `Scope` and whose `gun.ads ≥ 0.9`
  glints to any viewer within 30° of its view direction and at least 30 m away
  **(ours)**. `SoldierSnap.scoped` carries it (public, like the model). Bots
  notice a glinting sniper 2× faster (`perception::ordnance::awareness_scale`);
  the player sees the same glint (6 px at 100 m), so the omniscience audit
  stays fair. Sniper bots settle 1.2 / 0.9 / 0.7 / 0.5 s (easy to elite) before
  the first shot at a new target, so the glint is a warning.
- Sniper bolts draw a bright streak for 0.35 s.

### 1.7 Class pick, limits, squad composition

Composition is era data (`SquadRules.slots`, `crates/battle/assets/eras/cw_s3.ron`
and `Era::clone_wars_s3()`); bots respawn as their slot's class.

- **Republic 24** = 6 fireteams of 4: `[rifleman, rifleman, engineer-medic, X]`,
  X = sniper in fireteams 0 and 3, heavy in 1, 2 and 4, rifleman in 5. Totals:
  13 riflemen, 6 medics, 2 snipers, 3 heavies.
- **CIS 25** = 5 squads of 5: `[B1, B1, B1 engineer, X, B2]`, X = rocketeer in
  squads 0, 2 and 4, sniper in 1 and 3. Totals: 10 B1, 5 engineers, 3
  rocketeers, 2 snipers, 5 B2.

Limits (`SideRules.menu` → `TeamSetup.menu`) = composition + 1, so the human
can always take any class and no bot changes class **(decided, systems)**:
Republic engineer 7, sniper 3, heavy 4, rifleman unlimited; CIS engineer 6,
rocketeer 4, sniper 3, B1 rifleman unlimited, B2 0 (bots only). A pick applies
at the next spawn (`Match::request_class`), is kept between lives, and is
refused over its limit (counting soldiers on the field and waiting, the
requester excluded). Before the first spawn the screen is the same, so the
human can start as a medic.

### 1.8 Player squad orders and keys

The human leads Republic fireteam 0 (setup slots 0 to 3: the human and three
bots, medic and X by the composition). Default order: Follow. Orders go into
`SoldierInput.order` (`PlayerOrder`), so they replay.

| Key (decided, feel 8) | Order | What the bots do (through `squad.rs`) | Lasts |
|---|---|---|---|
| (default) | Follow | slots around the human; fight freely inside a 25 m leash; no posts | until replaced |
| X tap | Follow me | as above; voice `rep_command_follow`, a bot answers `rep_response_follow` 0.4 to 0.9 s later | until replaced |
| X double tap (≤ 0.4 s) | Regroup | sprint to within 8 m of the human, break contact, then Follow | 10 s |
| T tap, crosshair on a post (ray ≤ 150 m) | Attack (enemy or neutral post) / Defend (own post) | `SquadOrder::Attack(post)` / `Defend(post)` as the commander gives them | Attack 120 s or captured, then Follow |
| T tap, on the ground | Hold there | cover spots within 6 m of the point (≤ 60 m away, else the human's feet), facing the human's view yaw; chase ≤ 15 m | until replaced |
| T tap, on an enemy or within 6 m of a known contact | Suppress there | the 2 members with a line fire at the point; the others hold | 8 s |
| T hold 0.25 s | order wheel: Follow, Hold here, Hold there, Attack/Defend, Regroup, Suppress, Flank, Cancel | Flank: `Behaviour::Flank` with `flank_route` for 2 members | until the flank ends |
| F while downed | Revive me (with the medic call) | the squad's medic if alive and within 45 m, else the nearest squadmate, takes `Goal::Revive(human)` at score 1.0; the others cover | until revived or dead |

Keys taken elsewhere: W/A/S/D, Space (jump; give up while downed), C and Ctrl
(crouch), Shift (sprint; breath while scoped), Alt (walk), F (interact),
G (gadget), R (reload), Tab, 1 to 6 (posts on the spawn screen, slots 1/2 in
play), F3/F4/F7, Q/E (T4 lean, later). Today `camera.rs` uses F (spectating)
and G (a camera toggle): the app module moves those. When the human is dead or
waiting, Hold and Attack orders stand; Follow falls back to the commander's
order and resumes on spawn.

### 1.9 The 5% margin rule for the new weapons (gate C3, extended)

With the equal health of 1.4 the rule only meets three healths: 160, 120, 265
(B2 head × 0.5). It applies to torso-only and head-only hit counts at 0 m and
beyond each falloff end for the sniper rifle and the pistol against every
class; shotguns and explosives are exempt (pinned by tests at 3, 10 and 20 m
and by the splash tests). Checked:

| Shooter → target | Torso | Head | Margin |
|---|---|---|---|
| Sniper 140 → clone 160 | 2 (280); 1 is 140 (−12.5%) | 1 (280) kills outright | ok |
| Sniper 140 → B1 120 | 1 (+16.7%) | 1 | ok |
| Sniper 140 → B2 265 | 2 (280, +5.7%) | head counts as torso | ok |
| Pistol 50 → clone 160 | 4 (200); 3 is 150 (−6.3%) | 2 (200) | ok |
| Pistol 50 → B1 120 | 3 (150); 2 is 100 (−16.7%) | 2 (200); 1 is 100 | ok |
| Pistol 50 → B2 265 | 6 (300); 5 is 250 (−5.7%) | as torso | ok |
| Rocket 200 + 180 → B2 / clone | 380: destroyed / killed outright | | exempt |
| TD 180 → clone / B1 / B2 | downed within 2.5 m / destroyed within 3.5 m / survives | | exempt |

---

## 2. Simulation (`battle-sim`)

### 2.1 Life state machine

```rust
pub enum Life {
    Alive,
    Downed { at: Tick, by: Option<SoldierId>, bleed_left: u32, body: f32, .. },
    Dead { at: Tick, cause: DeathCause },
    Waiting { ready_at: Tick, choice: Option<PostId> },
}
// Soldier::is_alive (standing), is_downed, on_field (Alive | Downed)
```

Transitions: `Alive → Downed` (zero health on a Downed side, not head, not
overkill, downs this life < 2) · `Alive → Dead` (head, overkill, third down,
Destroyed side, kill zone) · `Downed → Alive` (revive done: health =
`to_health × max`, `up_until = now + 0.4 s`, downs kept) · `Downed → Dead`
(body 0 or a head hit: `Finished`; bleed 0: `BledOut`; `give_up`: `GaveUp`) ·
`Dead → Waiting` (after the clip; 0 s from Downed) · `Waiting → Alive` (a wave
tick; downs, slot and gadget counts reset; class from the pending pick).
`DeathCause { Headshot, Outright, Explosive, Finished, BledOut, GaveUp, KillZone }`
rides on `MatchEvent::Killed`.

### 2.2 Step order (`Match::step`) and files

| # | Phase | File (owner) |
|---|---|---|
| 1 | history snapshot (`downed`, `scoped`) | `sim.rs` (frozen) |
| 2 | bots think | `sim.rs` |
| 3 | spawns at wave ticks; pending class | `sim/spawn.rs` (t3-support) |
| 4 | movement: bodies still; reviving and repairing ≤ 1.0 m/s; `up_until` crouches | `sim.rs` + `sim/life.rs` (t3-support) |
| 5 | pose: `on_field()` soldiers keep hitboxes; bodies in the held death pose | `sim.rs` |
| 6a | interactions: revives start, continue, cancel, complete; repair 75 × dt a tick | `sim/interact.rs` (t3-support) |
| 6b | arms: slot switch, gadgets (cook, throw, drop), the active slot's weapon (blocked while interacting, downed, switching, throwing or before `up_until`) | `sim/weapons.rs` (arms) |
| 7a | bolts and rockets swept; hits to `damage::apply_hit`; rocket impacts queue blasts | `sim/bolts.rs` (arms) |
| 7b | grenades (physics, bounce, fuse), blasts (through `apply_hit`), packs (expire, pick up) | `sim/ordnance.rs` (arms) |
| 8 | falls in soldier-id order (down or death), kill zones, bleed, give-up, regeneration with the cap, `Dead → Waiting` with waves | `sim/life.rs` (t3-support) |
| 9 | conquest: presence counts `is_alive()` only | `sim.rs` |

One damage entry point: `sim/damage.rs::apply_hit(Hit)` (t3-support owns it;
arms calls it with `HitCause::{Pellet, Rocket, Splash, Grenade}`). A target
with a fall pending this tick ignores further hits.

### 2.3 Types (in the skeleton)

- `SoldierInput` (all default off; the input log records them): `interact`,
  `gadget`, `lob` (underhand), `slot: Option<u8>`, `give_up`, `call_medic`,
  `order: Option<PlayerOrder>`.
- `PlayerOrder { Follow, Regroup, Hold { at, facing }, Attack { post },
  Defend { post }, Suppress { at }, Flank { at }, ReviveMe, Cancel }`.
- `Soldier`: `downs_this_life`, `up_until`, `kit: arms::Kit` (slot, holstered
  states, switch, gadget, heat), pending class; `Score`: `downs`, `revives`,
  `repair_hp`.
- `MatchEvent`: `Downed`, `Revived`, `Interaction` (Revive or Repair; Start,
  Done, Cancelled), `Healed`, `MedicCall`, `WeaponSwitch`, `Thrown`, `Bounce`,
  `Explosion`, `PickupDropped`, `PickedUp`, `Order`; `Killed` + `cause`;
  `Damaged` + `downed`, `cause: HitCause`; `Shot` + `slot`, `kind`.
- `Match`: `interactions()`, `grenades()`, `pickups()`,
  `request_class(id, &str)`, `interact_candidate(id)` (pure, for the HUD),
  `next_wave(team)`, `debug_down(id)`.
- `TeamSetup`: `zero_health`, `respawn`, `menu`. `class_names` appends menu
  classes after today's, so old indices never move.
- `ClassSpec`: `role: ClassRole { Rifleman, Medic, Engineer, Sniper, Heavy,
  Armour }`, `body: BodyKind { Organic, Droid }`, `support: SupportSpec`,
  `arms: Arms`. `ClassSpec.weapon/bolt/damage/bots` stay and mean slot 0.
- `support.rs`: `T3Tuning` (1.1 numbers), `SupportSpec`, `ReviveSpec`,
  `RepairSpec`, `Interaction`. `arms.rs`: `Kit`, `GadgetState`, `Arms`,
  `ArmSpec`, `Ordnance { Bolt, Pellets, Rocket }`, `RocketSpec`, `Splash`,
  `Heat`, `Scope`, `GadgetSpec { Grenade, Dispenser }`, `GrenadeSpec`,
  `DispenserSpec`, `GrenadeFlight`, `Pickup`, `Loadout`.
- `CalloutKind::{Grenade, NeedMedic, Acknowledge, EnemyDown}`;
  `NoiseKind::{Explosion, Voice, Bounce}`.

The skeleton defaults change nothing: `arms_for` returns no slots (each class
fires its own `ClassSpec::weapon`), `kit_for` one slot and no gadget,
`scoped` false; the sim never reads `zero_health` or `respawn` yet; per-class
`regen_cap` and `regen_rate` are not read yet.

### 2.4 Information discipline

- `RosterEntry.alive` = `on_field()`: a downed soldier shows alive on every
  public channel. `public_events()` gets no `Downed`, `Revived`, `Explosion` or
  `Order`; `Killed` stays real deaths only.
- Enemies learn a down by **seeing** the body (`SoldierSnap.downed` copied into
  a visible `Contact.downed`) or by **their own hit** (`Damaged.downed`). A
  shooter's "Enemy down" callout shares it with its squad.
- `TeamView` gives the team its downs, revives, medic calls, orders and
  interactions; `AllyEventKind::Downed` fires R1's "Man down" reactions.
- Grenades and rockets in flight are true positions: only `perception` reads
  them (`Sensors::grenades()`), within sight (view cone, clear line, ≤ 40 m) or
  hearing (a bounce within 15 m, a squadmate's "Grenade!" within 15 m).
- The omniscience audit gains a rule: a shot at a downed enemy, or a throw at a
  spot, with no contact for it counts as an audit hit.

### 2.5 Determinism and hashing

- New collections are `Vec`s in id order; phases 6a, 6b, 7b and 8 run
  serially in id order; bolts and rockets stay in the parallel sweep with the
  merge in bolt-id order. Pellets draw from the shooter's weapon stream. Grenade
  physics has no randomness. Reserved `rng::tag` constants for any new stream.
- `state_hash` hashes new state only when it exists (a downed life, a kit with
  more than one slot or a gadget, interactions, grenades, packs). A match
  without them hashes exactly as before: the skeleton is hash-neutral, and
  `arms`, `squads-orders` and `app` leave the GCW hash as `t3-support` sets it.
- The app sends only `SoldierInput`s; every rule is in the sim. `lab_parity`
  (both eras, install) passes after every module.

---

## 3. Bots (`battle-ai`)

### 3.1 Goals and scores

Existing scores: Capture/Defend 0.45 (+0.15 calm), Engage 0.35 to 1.0,
TakeCover 0.55 to 0.85, squad Suppress 0.72, Flank 0.8, Regroup 0.55, Retreat
0.8 to 0.9, Reload 0.6 to 0.95, hysteresis 0.15.

| New goal | Score | Exists only when |
|---|---|---|
| `Revive(id)` | base 0.6 (medic 0.85) + 0.40 when the body is the bot's human leader + 0.10 the human otherwise + 0.05 squadmate + 0.05 medic called − 0.45 × danger − path m / 60; ordered (`ReviveMe`) 1.0 | own side Downed; gates in 3.2 |
| `Repair(id)` | 0.6 (B1) / 0.75 (B2) + 0.2 × (1 − target health share) − 0.4 × danger − path m / 50 | class has `RepairSpec` |
| `Hold(point)` | 0.75 | the human's Hold |
| `Overwatch(point)` | 0.62 | sniper class, squad has an objective |
| `Evade(point)` | hard layer before React | a perceived live grenade within 6.5 m |
| `Resupply(pack)` | 0.5 + 0.3 × (1 − health share) | a friendly pack within 15 m, health < 50% or clip + reserve < 30%, no visible enemy |

Actions: `Action::Interact { target }` (hold interact, face the chest),
`Action::Throw { pitch, yaw, cook_until, release_at }`.

### 3.2 Revive (t3-support)

- **Candidates:** squadmates at any range; other teammates within 30 m of path
  (45 m for a medic); the human at any range for its own fireteam. Reachable
  in time: ETA (sprint to 3 m, crouch the last 3 m) + revive time ≤ bleed
  left − 1.0 s.
- **Danger** of a body: Σ over the bot's contacts younger than 3 s with a clear
  line to the body's chest point (0.4 m up), weight = confidence × (1 within
  60 m, else 0.5), capped at 1. Perceived contacts only.
- **Gates:** a chance rolled once per (bot, body), anyone 0.3 / 0.6 / 0.8 / 0.9,
  medic 0.6 / 0.85 / 0.95 / 1.0 (easy to elite); danger ≤ 0.8 / 0.5 / 0.35 /
  0.25; no visible standing enemy within 20 m; the bot's health ≥ 40%.
- **Claims:** one per body, team-wide, resolved in `passes/support.rs`; best
  (priority, then ETA, then id) wins. A medic within 45 m takes over when its
  ETA + 2 s beats the holder's ETA + 5 s left. `Brains::revive_claim_on` gives
  the HUD the claimer and its distance.
- **Abort:** hit with health < 50%; a new perceived enemy within 20 m with a
  line; the body finished, revived or claimed by a better reviver.
- **Squad routine** (`squad/revive.rs`): when a member claims a squadmate and
  danger > 0, `Behaviour::CoverRevive { reviver, body, suppressor }`: the
  member with the best line to the threat suppresses, the others take cover
  facing it. The medic keeps the rear follow slot.
- **Callouts:** "Man down!" on a squadmate's down; "Medic!" (`NeedMedic`) from a
  downed bot; "Covering!" while reviving.

### 3.3 Repair (t3-support, B1 engineer)

Chance 0.5 / 0.8 / 0.9 / 1.0; target ≤ 75% health within 20 m of path;
danger ≤ 0.6; B2 before B1, then the lower health share. Stands 2.5 m behind
the target from the main threat, faces the chest, holds interact until full.
Interrupted: React as usual, then retry after the 0.5 s block if it still
scores. A B2 being repaired holds position (firing) for up to 3.5 s.

### 3.4 Downed bots (t3-support)

A downed bot holds still, calls "Medic!" at once and every 8 s while
unclaimed, and gives up (`give_up`) at the first wave tick of its side at least
4 s after it went down unless a claim on it exists or a friendly bot not in
combat is within 30 m of path; then it waits for the next wave. It also gives
up when bleed < 3 s and no reviver is within 10 m.

### 3.5 Finishing rule (t3-support)

`brain/support.rs::targetable` in `select_target`: a downed enemy is a target
only when no standing enemy is visible to the bot (droids, clone-wars 7.2; the
GCW, both sides). Downed contacts never count as threats for cover,
under-fire or danger. With no standing enemy in sight a B1 walks up and fires
at the body.

### 3.6 Weapons, rockets, snipers (arms)

- **Slot choice** (`brain/arms.rs`): primary by default; heavies switch to the
  pistol when no rocket target qualifies and an enemy is within 20 m; snipers
  under 15 m; anyone on an empty clip with an enemy within 15 m. No switch for
  a contact older than 1 s.
- **Rocket rule:** fire only at (a) a B2 (or, for droids, a target of health ≥
  200: none in S3), chest, 8 to 100 m; (b) ≥ 2 enemies whose chests lie within
  3 m of one point, 10 to 80 m, at the feet of their centroid + 0.3 m; (c) a
  static contact in cover (no line to its chest, a line to a wall point within
  1.5 m of it, unmoved ≥ 2 s), 15 to 60 m. Never under 8 m, never a lone
  standing rifleman in the open, never with a friend within 5 m of the line or
  the point. The bot stops to fire. Lead at 100 m/s.
- **Overwatch:** `tactics::Purpose::Overwatch` spots 40 to 120 m from the
  squad objective's approaches, in cover, height preferred, re-picked every
  30 s or after 2 shots once shot at. Scopes at ≥ 30 m, settles 1.2 / 0.9 /
  0.7 / 0.5 s, fires when the aim error is under half the zone radius; head on
  clones, chest on B1-bodied classes and the B2; reaction × 1.5 / 1.3 / 1.2 /
  1.1 while scoped.
- **Shotgun:** engineers fight at ≤ 15 m and hold behind the squad.

### 3.7 Grenades (arms)

- **Throw when** a contact (age < 3 s) is behind cover from the bot, 8 to 22 m
  away, an arc lands within 2.5 m of it, no friend within 7 m of the landing
  point, and either ≥ 2 contacts within 4 m of the landing or one contact
  static ≥ 2 s. Chance per opportunity 0.3 / 0.5 / 0.7 / 0.85; 12 s per bot;
  one grenade per squad in flight, at most 3 per team.
- **Arc solver** (`arms::solve_arc` in battle-sim, pure): the sim's own
  grenade integrator in the static world for pitches +10°, +25°, +40°; at most
  one solve per bot per second, only when the trigger holds.
- **Cook:** hard and elite cook to land with 0.8 to 1.2 s of fuse left; easy
  and normal never cook. "Grenade!" on the throw.
- **Evade** (hard layer before React): a perceived live grenade within 6.5 m:
  after 0.5 / 0.4 / 0.3 / 0.2 s (easy to elite; droids + 0.6 s), sprint to a
  point ≥ 7 m from it or hidden from it, shout "Grenade!". A rocket seen on a
  line within 3 m: sidestep.

### 3.8 Packs (arms)

A medic drops a pack when ≥ 1 squadmate within 8 m is under 60% health or 30%
ammo, it sees no enemy and its cooldown is over; at most 1 per 10 s. B1
engineers drop ammo packs on the ammo rule. Bots use `Resupply`.

### 3.9 Orders and squads (squads-orders)

- **Formation** (`formation.rs`): squads are chunks of **setup slots** per team
  (`squad_size`), the human included in Republic squad 0, so the era's
  composition holds with or without a human. All-bot runs form exactly
  today's squads. `Squad.human` is the human while `on_field()` and not downed;
  otherwise the first living bot leads (today's rule).
- **Orders:** `passes/orders.rs` reads `TeamView::orders()` and keeps one
  `SquadCommand { order, until }` per squad; `override_order` replaces the
  commander's plan while it holds; `squad/command.rs::adjust` turns it into
  `Behaviour::Ordered` and member orders (1.8); `brain/orders.rs` scores
  `Hold` and the follow slot. Self-defence (React, cover, engaging inside the
  leash) always runs.
- **Spawn post** (`passes/orders.rs::spawn_post`): the refill and drop rule of
  1.2. **Class at respawn** (`class_choice`): keep the slot class.
- **Status:** `Brains::squad_status(human)` for the fireteam panel (order,
  each bot and a state verb: following, holding, moving, engaging,
  suppressing, flanking, reviving you, down 12 s, wave 6 s).

### 3.10 Difficulty ladder

| Field | Easy | Normal | Hard | Elite |
|---|---|---|---|---|
| revive chance anyone / medic | 0.3 / 0.6 | 0.6 / 0.85 | 0.8 / 0.95 | 0.9 / 1.0 |
| revive max danger | 0.8 | 0.5 | 0.35 | 0.25 |
| repair chance | 0.5 | 0.8 | 0.9 | 1.0 |
| grenade chance | 0.3 | 0.5 | 0.7 | 0.85 |
| grenade cook | no | no | yes | yes |
| evade startle, s (droids + 0.6) | 0.5 | 0.4 | 0.3 | 0.2 |
| sniper settle, s | 1.2 | 0.9 | 0.7 | 0.5 |
| sniper scoped reaction scale | 1.5 | 1.3 | 1.2 | 1.1 |

Sub-profiles live in the owners' files (`brain/support.rs::SupportProfile`,
`brain/arms.rs::ArmsProfile`), wired into `profile.rs` by the skeleton.
`difficulty.ron` overrides come at integration only.

### 3.11 Droids

Droids never revive (no Downed side), repair with engineers, evade grenades
0.6 s slower, and keep CW2b's doctrine out of S3.

---

## 4. App (`battle`, module `app`)

- **Spawn screen** (`screens::draw_spawn_screen`): left, "CHOOSE A CLASS": a
  card per menu class (name, role line, kit lines from `arms::loadout`, count
  and limit "Sniper 2/3", full classes greyed); W/S, arrows or a click pick
  (`Match::request_class`). Centre: the map and posts 1 to 6 as today. Right:
  "FIRETEAM" with the three bots, classes and state. Bottom: "Next wave in 9 s",
  Enter or Space deploys.
- **Downed view:** the camera drops from 1.8 to 0.35 m over 0.6 s with a 12°
  roll; 25% colour, red vignette, world sound −8 dB; heartbeat 70 bpm (110 in
  the last 8 s); "DOWN" with a bleed ring (25 s, or 12 s red); "[F] Call medic
  [Hold SPACE] Give up, next wave in 7 s"; the claim line ("CT-4412 (medic),
  18 m, coming" / "No medic nearby") refreshed every 0.5 s from
  `revive_claim_on`; "CT-2234 is reviving you" with a second ring; "REVIVED by
  ..." for 2 s; the death screen names the cause.
- **Revive and repair:** white crosses on downed friends with a bleed ring and
  distance (within 50 m, 75 m as the medic; squadmates green; pulsing after a
  medic call); the prompt "[Hold F] Revive CT-5597 (5 s)" within 3 m and 25° of
  the crosshair, "Move closer" outside 1.5 m; a ring around the crosshair, the
  view model dips, red flash with the reason on a cancel; the repair beam,
  sparks, loop sound and shimmer of 1.3.
- **Weapons:** view models per slot (`rep_1st_weap_inf_sniperrifle`,
  `rep_1st_weap_inf_launcher`, `rep_1st_weap_inf_pistol`, the shotgun on the
  rifle model as the ODF does, `com_1st_weap_inf_grenadethermal`); switch
  animation; ammo per slot, heat bar for the pistol, gadget count; cooking arc
  and beep.
- **Scope and glint:** section 1.6.
- **Ordnance:** rocket with trail (`com_sfx_weap_rockettrail_blue`, CIS red),
  hum, flash; grenade body with its blinking light and bounces; blasts with
  light, sound and shake (rocket 0.5 for 0.6 s, TD 0.5 for 0.75 s within 8 to
  15 m); shotgun tracers.
- **Sounds** (`sounds.ron`): the weapons' fire sounds from their ODFs,
  `com_weap_throw`, `com_weap_inf_grenade_bounce`,
  `com_weap_thermaldetonator_exp`, `com_weap_rocket_small_exp`,
  `com_weap_powerup_pickup`, `com_weap_inf_fusioncutter_fire`,
  `rep1_inf_pc_com_bacta` (medic call), `rep1_inf_chatter_GivePowerup`,
  `rep1_inf_chatter_MissileIncoming`, order lines `rep_command_*` /
  `rep_response_*`; missing names fall back to synthesis as today.
- **HUD:** "DOWNED CT-..." to the shooter only (the kill feed stays real
  deaths); the fireteam panel (bottom left, 3 rows: name, class glyph, health,
  state; header with the order and the call sign Aurek, Besh, Cresh, Dorn, Esk,
  Forn); world markers (hold diamond, attack ring, suppress point); green
  chevrons on squadmates within 100 m.
- **Input:** the keys of 1.8; 1/2 slots and the wheel (zoom while scoped); G
  gadget (hold cooks; right mouse lobs); F interact; Space held 1.0 s gives up
  while downed. Orders compute the crosshair point with one world ray
  (≤ 150 m) in the app.
- **Rigs:** the new clone models with hitbox fits per model; the B1 classes on
  the B1 mesh. The sim animator stays on the rifle bank for every weapon in S3
  (hitboxes do not follow the held weapon: a documented simplification).

---

## 5. Lab: metrics, gates, protocol

### 5.1 Before numbers (master `80417b6`, CW1b final)

C1 48.8% (normal, 40 seeds a post set; normal posts 45.0%, swapped 52.5%), C7
17.5 / 17.3 tickets a minute, C8 1.02, C18 median 7.7 min, C9 63.0% (six seeds
of 1,000), easy 25%, hard 67.5%, elite 90%. A fresh 220-match run on master
(2026-11-16) agrees: Republic 49% of 80 normal matches, median 7.7 min.

### 5.2 New metrics (each module's own file, summed by the skeleton's hooks)

- `metrics/support.rs` (t3-support): downs per match by side; downs ending in
  revive (anyone / medic), bleed-out, give-up, finished; revive starts,
  successes, cancels by reason; reviver deaths within 3 s of a start; median
  time downed; median time to the first claim; repair episodes, HP, interrupts;
  B2 median lifetime; ticket loss by `DeathCause`.
- `metrics/arms.rs` (arms): grenades per bot-minute; kills + downs per throw;
  share of throws at covered contacts; landing distance to the nearest known
  enemy; self-harm per 100 throws; evade success and time; rockets by target
  kind (B2, group, cover, single) and under 8 m; damage per rocket; sniper
  share of kills, kill distance median, K/D; packs dropped and picked up.
- `metrics/orders.rs` and `scenario.rs` (squads-orders): the scripted order
  scenarios of C28.

### 5.3 Gates

| Gate | Target | Checked by |
|---|---|---|
| C1 all-bot Republic win rate | guard 35 to 65% (40 seeds a post set, normal); 45 to 55% on 400 seeds at integration | every module reports its delta; integration |
| C3 hits to kill and margins | 1.9's table in unit tests; CW1a's rifle table unchanged | arms |
| C5 duel hit rates | DC-15A, E-5, B2 pairs within ±2 points | t3-support, integration |
| C7 ticket loss per minute | within 10% between sides after balance; causes reported | t3-support, integration |
| C8 alive on field | report, downed counted apart | t3-support, integration |
| **C9** clone beats a lone B1 at 30 m | 60 to 70% (six seeds of 1,000; a down ends the fight) | t3-support, arms, integration |
| **C17** revives, repair HP, B2 lifetime | report; share of clone downs revived 30 to 45%; reviver deaths per attempt < 25%; revive starts finished ≥ 70% | t3-support, integration |
| **C18** median match length | report; trending to 9 to 12 min; tickets 150 untouched | every module, integration |
| C19 AI cost p99 | ≤ 4.5 ms (49 bots) | t3-support, arms, squads-orders |
| C20 determinism and audit | same hash twice and with 8 threads, both post sets, both eras; omniscience audit with the downed rule | every module |
| C22 R1 gates on clones | none newly missed | integration |
| C23 GCW | tests pass; `tat2g_con.ron` re-blessed once (section 6) | t3-support, integration |
| C24 grenades | kills + downs per throw 0.4 to 1.0; ≥ 70% of throws at covered contacts; ≥ 50% land within 5 m of a known enemy; self-harm ≤ 3 per 100; evade success ≥ 50% on normal | arms |
| C25 rockets | ≥ 80% at a B2, a group or a target in cover; 0 at targets under 8 m; a lone B1 at 5 m draws the pistol in 100% of scripted trials | arms |
| C26 snipers | median sniper kill distance ≥ 40 m; sniper share of kills ≤ 20% per side; glint changes notice time only for scoped, facing snipers (unit test) | arms |
| C27 composition | every squad's classes match the era slots at every spawn (400 seeds' setups) | squads-orders |
| C28 orders (100 scripted trials each, CW arena) | Follow: bots within 12 m of the walking human ≥ 90% of 60 s; Hold: all within 6 m of the point within 15 s and ≥ 90% of 60 s; Attack: inside the post region within path time + 20 s in ≥ 90%; Regroup: within 8 m in 10 s ≥ 90%; Revive me: a squadmate starts within 6 s with no enemy line, completes ≥ 90% | squads-orders |

### 5.4 Protocol

```sh
export CARGO_TARGET_DIR=<repo>/target
OUT=<repo>/out/s3/<module>   # the main checkout's out/, shared by all worktrees
cp $CARGO_TARGET_DIR/release/battle-lab.exe $OUT/battle-lab.exe   # a private copy: other modules rebuild the shared one
L=$OUT/battle-lab.exe
# normal, 40 seeds a post set (C1, C7, C8, C17, C18, C24 to C26)
$L run --era cw-s3 --seeds 1..41 --posts both --minutes 40 --jobs 12 --out $OUT/normal
# easy, hard, elite: 10 seeds a post set each
for d in easy hard elite; do $L run --era cw-s3 --seeds 1..11 --posts both --minutes 40 --difficulty $d --jobs 12 --out $OUT/$d; done
# C9: six seeds of 1,000
for s in 1 2 3 4 5 6; do $L duel --era cw --pair clone-b1 --target fight --range 30 --trials 1000 --seed $s; done
# C20
$L run --era cw-s3 --seeds 1..3 --posts both --threads 8
# C23 (GCW)
$L run --era gcw --seeds 1..7 --jobs 6
```

Same seeds before and after. Each module measures against the skeleton commit
on `cw` and `cw-s3`. Run long work as one background command writing a log;
read the summary lines. Keep lab output under `out/s3/<module>/`.

### 5.5 Balance (integration)

Only clones revive, so T3 moves C1 toward the Republic (estimate: 35% of clone
downs revived cuts the Republic's loss from 17.5 to about 11.4 tickets a
minute). Levers in clone-wars 12.2 order, each with its own run: (1) CIS
headcount 25 → 27 / 29 / 31; (2) the B1 aim overlay only if C9 drifts; (3) wave
intervals (Republic 12 → 15 s before the CIS goes under 15 s); (4) the player
bonus. Tickets stay 150 and are never a lever. Then the 400-seed night run.

### 5.6 Baselines

No module edits `crates/battle-lab/baselines/*.ron` or the regression bands.
Integration re-blesses `tat2c_con.ron` once (note: "S3: T3 downed and revive,
12 s and 15 s waves, medic and repair, eight classes with their original
weapons, grenades, rockets, snipers; default era flipped to the S3 rosters; C1
x% over 40 seeds a post set") and `tat2g_con.ron` once ("T3 on the GCW: both
sides downed, 12 s waves, anyone revives; no classes, grenades or regen cap").

---

## 6. GCW

**Decided (systems 6):** the GCW gets **T3 only**, as `eras/gcw.ron` and
`Era::galactic_civil_war()` already declare (`on_zero_health: Downed`,
`wave_seconds: 12.0` on both sides): downs and bleed-out, anyone revives in 5 s
to 25%, headshots kill outright, 12 s waves, tickets on real deaths, the
finishing rule, and the player's squad orders. It gets no medic, repair, regen
cap, classes, grenades, rockets or snipers: its class blocks have no `arms` or
`role`, and it has no menu, so the arms code is inert there.

- The era-less path (`from_scene`: the GCW arena, `--arena`, unit tests) keeps
  Destroyed and the individual 5 s respawn: its hashes never move.
- The skeleton is hash-neutral for `tat2g_con`. `t3-support` changes GCW play
  on purpose and records its new hashes for seeds 1 to 6 in
  `docs/design/s3/t3-support.md`; `arms`, `squads-orders` and `app` keep them.
- To freeze the GCW instead: `on_zero_health: Destroyed` and `wave_seconds: 0`
  in `gcw.ron` and the built-in (a data change at integration).

---

## 7. Performance

Per tick: interactions ≤ 24, grenades ≤ 11, rockets ≤ 6, packs ≤ 24; a blast
filters up to 49 soldiers by a sphere, 2 rays each. AI per bot: revive
candidates ≤ 24 (the team's downed), one path query per decision with a
candidate at most once a second; danger rays once a second; the arc solver ≤
3 × ~40 rays once a second only when a covered contact is in range. Target:
C19 p99 ≤ 4.5 ms and step p99 ≤ 5 ms with 49 soldiers.

---

## 8. Risks

1. **Balance swings to the Republic** (only clones revive). Mitigation: 5.5's
   levers, reported per post set; about 2 to 3 days of balance at integration.
2. **Downed information leaks** (roster, events, contacts). Mitigation: roster
   = `on_field`, a test walking `public_events()`, the extended audit.
3. **Downed hitboxes** from the held death clip may sink or block nothing.
   Mitigation: lift 5 cm; the lab counts shots at bodies against finishes.
4. **Revive under fire** too easy (pause rule) or too hard. Mitigation: C17's
   targets; the `hit_cancels` flag for play-tests.
5. **Grenade spam and self-kills**; arc solver cost. Mitigation: 2.0 m inner
   radius, counts 2/1, cooldowns, one per squad in flight, C24, C19.
6. **Rockets dominating** or splashing through walls. Mitigation: the rocket
   rule, 8 m minimum for bots, 5 m arming, cover rays, C25.
7. **Elite snipers too accurate.** Mitigation: 2 a side, settle times, scoped
   reaction scale, C26.
8. **The human as squad leader** breaks code that assumes a bot leader.
   Mitigation: squads-orders audits `inp.members` uses; the first bot leads
   while the human is downed or waiting.
9. **Waves with downed bodies** may stall (unit cap). Mitigation: C8 with
   downed counted apart; bots give up at waves.
10. **Assets:** no get-up clip (blend 0.4 s from the death pose), heartbeat and
    throw animation unknown. Mitigation: the app searches the install and lists
    any non-install asset in `assets/manifest.ron`.
11. **Merge drift.** Mitigation: the ownership table (9.6); a module that needs
    a frozen file asks the integrator for a small follow-up on master, which
    every module merges (never rebases).
12. **Disk** (about 7 GB free): one shared target dir, lab JSON per module
    under `out/s3/`, no per-tick dumps.

---

## 9. Work split

### 9.1 Skeleton (done)

One commit on master: every shared type, enum variant, field with a default,
module file with a stub, and hook call of sections 2 and 3, so the four modules
never edit the same file. It moved S2's `sim.rs` bodies into `sim/spawn.rs`,
`sim/life.rs`, `sim/damage.rs` (`apply_hit`), `sim/weapons.rs`,
`sim/bolts.rs`, with empty `sim/interact.rs` and `sim/ordnance.rs` phases; the
battle-ai hooks (`brain/{support,arms,orders}.rs`, `passes/{support,arms,orders}.rs`,
`squad/{revive,command}.rs`, `formation.rs`, `perception/ordnance.rs`); the
lab hooks (`metrics/{support,arms,orders}.rs`, `scenario.rs`, `--era cw-s3`,
the S3 duel pairs `sniper-b1`, `heavy-b2`, `medic-b1`, `b1sniper-clone`,
`b1heavy-clone`); the era `cw-s3` (`Era::clone_wars_s3`, `eras/cw_s3.ron`); the
six class blocks. A human's `order` input that changes to `Some` becomes one
`MatchEvent::Order` (the app holds it a few frames). `tactics::Purpose::{Overwatch,
Hold}` exist, scored as `Cover` until arms and squads-orders score them. The
skeleton's lab hashes are in `<repo>/out/s3/bin/hash-skel.log`;
`.../out/s3/bin/hashes.sh <battle-lab exe> <log>` (same folder) reproduces that set (cw seeds 1
to 3 both post sets, gcw 1 to 4, both arenas, the probe, elite) and
`.../out/s3/bin/checks.sh <repo> <log>` runs the four checks and the install tests. Acceptance: build, test, clippy 0 warnings, fmt; lab hashes
of `cw` and `gcw` (and both arenas) equal master `80417b6`'s.

### 9.2 Module `t3-support`

Rules 1.1 to 1.3, the sim side of 2.1 and 2.2 phases 3, 4 (limits), 6a, 8;
bots 3.2 to 3.5; metrics 5.2 (support). See the brief.

### 9.3 Module `arms`

Rules 1.4 to 1.6 and 1.9, phases 6b, 7a, 7b; bots 3.6 to 3.8; metrics 5.2
(arms).

### 9.4 Module `app`

Section 4 and the key mapping of 1.8.

### 9.5 Module `squads-orders`

Rules 1.2 (spawn post), 1.7 (composition, class choice), 1.8; bots 3.9;
scenarios C27, C28.

### 9.6 Ownership after the skeleton

| Path | t3-support | arms | squads-orders | app | frozen |
|---|---|---|---|---|---|
| battle-sim `sim.rs`, `soldier.rs`, `events.rs`, `view.rs`, `history.rs`, `setup.rs`, `classes.rs`, `tuning.rs`, `lib.rs`, `agents.rs`, `conquest.rs`, `rng.rs` | | | | | yes |
| battle-sim `support.rs`, `sim/{spawn,life,damage,interact}.rs`, `tests/match_rules.rs`, new `tests/s3_t3.rs` | yes | | | | |
| battle-sim `arms.rs`, `sim/{weapons,bolts,ordnance}.rs`, `ballistics.rs`, `weapon.rs`, `gunplay.rs`, `tests/clone_wars.rs`, new `tests/s3_arms.rs` | | yes | | | |
| battle-ai `brain.rs`, `squad.rs`, `lib.rs`, `perception/mod.rs`, `profile.rs`, `tests.rs`, `testkit.rs`, `assets/difficulty.ron` | | | | | yes |
| battle-ai `brain/support.rs`, `squad/revive.rs`, `passes/support.rs`, `duel.rs`, `tests_support.rs` | yes | | | | |
| battle-ai `brain/arms.rs`, `passes/arms.rs`, `perception/ordnance.rs`, `tactics.rs`, `aim.rs`, `tests_arms.rs` | | yes | | | |
| battle-ai `formation.rs`, `squad/command.rs`, `passes/orders.rs`, `brain/orders.rs`, `commander.rs`, `tests_orders.rs` | | | yes | | |
| battle-lab `main.rs`, `lib.rs`, `metrics.rs`, `report.rs`, `baseline.rs`, `baselines/*`, `tests/regression*.rs` | | | | | yes |
| battle-lab `metrics/support.rs`, new `tests/s3_support.rs` | yes | | | | |
| battle-lab `metrics/arms.rs`, new `tests/s3_arms.rs` | | yes | | | |
| battle-lab `scenario.rs`, `metrics/orders.rs`, `probe.rs`, new `tests/s3_orders.rs` | | | yes | | |
| `crates/battle/src/**`, `crates/battle/assets/sounds.ron`, `crates/battle/scripts/**`, `crates/soldier/**`, `crates/battle-scene/src/**`, `assets/manifest.ron` | | | | yes | |
| `crates/battle/assets/tuning.ron`, `eras/*.ron`, `crates/battle/tests/lab_parity.rs`, `README.md`, `docs/roadmap.md`, `docs/design/clone-wars.md`, this file | | | | | yes |
| `docs/design/s3/<module>.md` (status, numbers, hashes) | own | own | own | own | |

Each module works in its worktree `../gc-s3-<key>` on
branch `s3-<key>` from the skeleton commit, with the shared `CARGO_TARGET_DIR`.
README controls are written at integration from the app module's status file.

### 9.7 Integration (3 to 5 days)

Merge t3-support, arms, squads-orders, then app (no file overlaps). Flip the
default: `Era::clone_wars()` and `cw.ron` take the S3 rosters (`cw-s3` stays an
alias). Run 5.4 in full; balance per 5.5; re-bless both baselines (5.6);
update the regression bands; install-gated tests everywhere; the docs
(clone-wars.md section 11, roadmap, README); all four checks; never push.

---

## 10. Decisions taken (were open questions)

1. GCW gets T3 only (section 6); freezing it is a data change.
2. A hit pauses a revive 0.5 s (progress kept); `hit_cancels` for play-tests.
3. Equal health per side (160 / 120 / 265); classes differ by kit and speed.
4. Thermal detonator inner radius 2.0 m (ODF 4.5), throw 16 m/s (ODF 25).
5. Grenade counts 2 for the rifleman, 1 elsewhere (ODF 4 / 2).
6. Limits = composition + 1.
7. CIS packs ammo only.
8. Every B1-bodied class costs half a ticket.
9. Own explosives hurt at 0.5.
10. Order keys T (context, hold for the wheel) and X (follow, double tap
    regroup).
11. The sim animator stays on the rifle bank in S3.
12. No smoke grenades in S3 (the original clones have none).
