# Clone Wars: Republic clones against CIS droids

> **Status (2026-11-04):** final spec. CW1a is built and merged into
> master (see "CW1a status" in section 11.2): droid skeletons and
> banks, the per-model hitbox fit, the B1 as an extra class, the three
> class blocks and the hits-to-kill tests. The GCW game is unchanged; a
> `tat2c_con` match already plays the B2's health and walk. It moves the
> game from the Galactic Civil War (Empire against Rebels) to the Clone
> Wars (Republic against the CIS). Values marked
> **(ours)** are not in the original data: they are our design and must be
> checked in `battle-lab` and in play-tests. Section 1.3 lists every place
> this spec bends one of your earlier decisions; each one is also a question
> in section 13 and is not final until you answer it. The research behind
> the spec is in `out/cw/origdata/` (the original data), `out/cw/codemap/`
> (code impact) and `out/cw/asym/` (asymmetry research). Those are scratch
> folders and are not committed.

This spec adds to `docs/design/tactical-brainstorm.md` (T1 to T8) and
`docs/design/reactive-bots.md` (R1). It does not repeat them. Where it
changes one of their rules, it says so.

---

## 1. Decisions

### 1.1 Decided 2026-11-04 (your answers)

- **Map:** Mos Eisley stays. We use the original Clone Wars Conquest mission
  `tat2c_con` (sides `rep` and `cis`) instead of `tat2g_con`.
- **Player side:** you always play the Republic: a clone trooper with the
  DC-15A, the way you always played the Empire before.
- **CIS roster:** B1 battle droids as riflemen, and some B2 super battle
  droids mixed into squads from the start.
- **Full asymmetry:**
  - The rifles differ. The DC-15A is precise and rewards headshots. The E-5
    sprays and hits hard.
  - The revive rules differ. Clones go down and medics revive them. Droids
    do not go down; engineers repair them.
  - The tactics differ. Clones keep tight squads that bound and flank.
    Droids advance in greater numbers and are weaker one by one.
- **Eras:** the Galactic Civil War stays as a second era behind a flag. The
  Clone Wars become the default everywhere: battle, lab and galaxy map.

### 1.2 Earlier decisions still in force (`tactical-brainstorm.md`, section 8)

- Insurgency-like lethality: 2 to 3 torso hits.
- Headshots kill outright (no downed state, no revive).
- A strong, CS-style moving penalty (hip 3.0, aimed 1.2, none below 25% of
  run speed). **It applies to every class, the B2 included.**
- Spawn waves every 10 to 15 s.
- Longer matches come from the systems, never from more tickets (150 each).
- Anyone revives slowly (5 s, 25% health); medics revive fast (2 s, full).
- Prone comes last (T8).

### 1.3 Changes to your decisions (each one waits for your answer)

| # | Your rule | What this spec proposes | Default until you answer | Question |
|---|---|---|---|---|
| D1 | Equal hitboxes; the rifles carry the difference | Every class's hitboxes follow its own visible model by the same ratio; fairness is measured in outcomes (section 5) | Built as proposed in CW1a (there is no "equal" shape that fits a B1, a B2 and a clone); the GCW era keeps equal hitboxes | 13.1 |
| D2 | 2 to 3 torso hits | The B2 takes **4** DC-15A torso hits (265 HP) | 265 HP in tuning; the fallback is 190 HP (3 torso hits). One number either way | 13.2 |
| D3 | Never more tickets | A B1 costs the CIS 0.5 tickets, a B2 1.0 | **Decided 2026-11-04: B1 0.5, B2 1.0, clone 1.0** | 13.3 |
| D4 | A strong moving penalty for everyone | (Not proposed.) The earlier draft let the B2 fire while walking with no penalty. This spec keeps the penalty | The B2 has the shared penalty | 13.4 |

Rules that look changed but are not: "headshots kill outright" still holds
(droids are never downed, so every droid death is final anyway); revive by
anyone only exists on the clone side because droids are never downed, as
you asked; the wave intervals (12 s and 15 s) sit inside your 10 to 15 s.

---

## 2. What the original data gives us

From our own importers on the install (details in `out/cw/origdata/`).

| Fact | Value | What it means for us |
|---|---|---|
| `tat2c_con` vs `tat2g_con` | Same world (`tat2_con` layer), same 6 posts and owners, same spawn paths. 28 units and 150 tickets a side. Adds `SetTeamAggressiveness(1|2, 0.95)` and up to 3 droidekas. | The Republic takes the Empire's side of the map (team 1). `gctool battle tat2c_con` already loads with 0 problems. |
| The vanilla CIS rifleman | `cis_inf_rifleman` is the **B2** (`cis_inf_sbdroid`, skeleton `sbdroid`, wrist blaster 90 damage at 4/s). | Picking "the first `*_inf_rifleman`" (`battle-sim/src/setup.rs:182-188`) would give an all-B2 army. |
| The B1 with the E-5 | `cis_inf_marine` (`cis_inf_bdroid`, skeleton `bdroid`, `cis_weap_inf_rifle`). It is in `side/cis.lvl` but `tat2c_con` never adds it. | We load it as an extra class. Its model and texture are vanilla. No mod asset is needed. |
| Vanilla class stats | All three classes (clone, B1, B2): 400 HP, run 7 m/s, turn 5, sprint (`typed_cis_inf_*.txt`, `typed_rep_inf_ep3_rifleman.txt`). | Every health, speed and turn difference in this spec is **ours**. |
| DC-15A and E-5 | Identical in vanilla: 5 shots/s, 75 damage, clip 50, 300 m/s, same spread and recoil. | All rifle asymmetry is ours, in the class blocks. |
| Wrist blaster | No weapon model and no `FirePointName` (the E-5 fires from `hp_fire`). | The B2 needs a fire point of our own (section 3.3). |
| Droid damage | Every ordnance has `PersonScale` = `DroidScale` = 1. | Damage against droids is ours to set. |
| Droid repair | The fusion cutter has `TargetDroid 0`, `DroidHealth 0`, lock range 4 m. | "Engineers repair droids" is new. We reuse the 4 m range. |
| Voices | Clones: 197 chatter lines, with callouts for B1 (`_VOUnitNum82`), B2 (`_83`), droideka (`_81`), droid sniper (`_84`). B1: 171 lines. B2: no chatter, only 16 command lines. | Clones chatter; droids are terse. This identity is already in the data. |
| Head offsets | The original shifts droid heads per class with `CollisionHeadOffset`: B1 (0, -0.11, +0.05), B2 (0, -0.2, 0). | These correct the original's bone-based head collision. Our heads are fitted to vertices, so we **do not** apply them (section 5.3). |
| Animation banks | `bdroid` has 11 clips (no death, no hit reaction, no crouch); `sbdroid` 27; `sbdroidfp` 3. First-person arms `cis_1st_bdroid` and `cis_1st_sbdroid` exist. | Missing roles fall back to human clips (section 8.3). |
| Sound | `sound/tat.lvl;tat2cw`, `rep_`/`cis_unit_vo_*` streams, `cw_music`. | The sounds branch reads the bank name from the mission. |

---

## 3. Faction sheets

All values use the T1/T2 model: a shared `weapon` block in
`crates/battle/assets/tuning.ron`, with per-class blocks applied after the
original unit numbers (`apply_unit` in `crates/battle-sim/src/classes.rs`,
spread in `WeaponState::spread()` in `crates/battle-sim/src/weapon.rs`).
Only what differs from the shared block is listed. The shared block keeps
T1's values: hip base 0.45°, aimed base 0.02°, hip move 3.0, aimed move 1.2,
move threshold 0.25 of the class's own run speed, crouch 0.75, bloom
recovery 0.12 s then 3°/s.

**New plumbing** (all in `battle-sim`, section 11):

- **`taken`**, on the **target's** class: a multiplier per zone. Zone
  multipliers today come only from the shooter's class (`sim.rs:902` calls
  `damage(&classes[shooter_class].damage, …)`). Only the B2 uses `taken`.
  An `explosive` entry is reserved for S3's grenades and is not set now.
- **`movement`**, a patch on `ClassTuning` (`battle-sim/src/tuning.rs:636`
  has none today, and `apply_unit` sets run 7 from the ODF): run speed,
  whether the class may sprint and slide, and the player's turn limit.
  Bot turn rates live in `battle-ai/src/profile.rs` (an R1 file), so the
  B2's slow turn arrives with the droid overlay in CW2b; until then the B2
  turns like a clone.
- **`name`** on the class block (the kill feed name; `weapon_name` in
  `classes.rs:79-87` falls back to "E-11" today). `weapon_short`
  (`battle/src/screens.rs:115`) takes the first word, so it already gives
  "DC-15A", "E-5" and "B2".
- **`fire_point`** for classes without a weapon model (the B2).

**The 5% margin rule** (gate C3): no damage sum may sit within 5% of a
target's health, so one tuning tweak cannot flip a hit count. It is tested
for every shooter and target pair, at 0 m and beyond the falloff end, over
these sequences: torso hits only, head hits only, and torso hits with one
head or one limb hit. (A search over every mix of up to five zones found no
4-hit B2 health that clears all of them, so sequences with two or more
head or limb hits are not covered.) Between the falloff start and end the
count changes with range by design; the tables give that range.

### 3.1 Clone trooper rifleman, DC-15A (`rep_inf_ep3_rifleman`), the player's class

The marksman's rifle. It takes the A280's T2 role: taps, and a one-shot
headshot on a clone or a B1 at any range.

| Field | Value | Note |
|---|---|---|
| Model / skeleton | `rep_inf_ep3trooper` / human | First person: arms `rep_1st_trooper` (`fpm/rep/reptroop.lvl`), rifle `rep_1st_weap_inf_rifle`. Both already load. |
| Health | 160 | decided in T2 (ours; vanilla 400) |
| Run / sprint | 7.0 / 9.1 m/s | vanilla run; stamina comes with T5 |
| Rate, clip, reload | 5/s, 50, 1.5 s | original |
| `damage.base` | 75 | original |
| `head` / `torso` / `limb` | 2.5 / 1.0 / 0.75 | (ours) head 187.5: one tap on a clone or a B1, not on a B2 |
| `falloff` | none | (ours) precision at range is its identity |
| `bloom_per_shot` / `bloom_max` | 0.32 / 1.8 | (ours) between the E-11 (0.22) and the A280 (0.40) |
| `first_shot_scale` | 0.8 | shared |
| Recoil `vertical` / `vertical_late` / `climb_shots` | 0.55 / 0.25 / 5 | (ours) |
| Recoil `horizontal` / `horizontal_bias` | 0.20 / 0.0 | (ours) |
| Bots: bursts close / mid / long | (3, 5) / (2, 3) / (1, 2) | (ours) taps |
| Bots: `head_chance_bonus` | (0.3, 1.0, 1.0, 1.0), `head_range` 80 m | the A280's T2 values; **never against a B2**, and never against a B1 (its `head_aim_range` 0: the chest deals more per shot; section 7.1) |
| Bots: `pause_scale` | (0.8, 0.6, 0.5, 0.3) | the A280's |
| Sight point | per first-person weapon | `battle/src/tuning.rs:259-280` is tuned on the E-11 scope; key it by weapon |
| Kill feed name | "DC-15A blaster rifle" | |
| Call sign | `CT-` plus 4 digits from the seed | e.g. CT-5597 |

### 3.2 B1 battle droid rifleman, E-5 (`cis_inf_marine`)

The spray gun. Hard-hitting bolts, a loose cone, no first-shot bonus and a
small headshot reward. The droid that carries it is fragile and slow to
react.

| Field | Value | Note |
|---|---|---|
| Model / skeleton | `cis_inf_bdroid` / `bdroid` | needs the loader fix (section 5.2) |
| Health | 120 (ours) | vanilla 400 |
| Run / sprint | 6.3 / 8.2 m/s (ours) | 0.9 of a clone; **no stamina ever** (Galactic Contention's droid rule) |
| Turn rate (bots) | 0.7 of a clone's (ours) | CW2b, in the droid overlay |
| Rate, clip, reload | 5/s, 50, 1.5 s | original |
| `damage.base` | 85 (ours) | "hits hard": 2 torso hits kill a clone (170) |
| `head` / `torso` / `limb` | 1.35 / 1.0 / 0.75 (ours) | head 114.75: head plus any hit, never a one-tap |
| `falloff` | start 30 m, end 60 m, min 0.75 (ours) | 2 torso hits kill to about 37 m, 3 beyond |
| `hip_base` / `ads_base` | 0.9° / 0.5° (ours; aimed was 0.12° until the balance) | twice the clone's hip cone, 25 times its aimed cone |
| `first_shot_scale` | 1.0 (ours) | no first-shot bonus |
| `bloom_per_shot` / `bloom_max` / `ads_bloom_scale` | 1.0 / 5.0 / 1.0 (ours; were 0.45 / 2.2 / shared 0.4) | the spray: bloom grows fast and the sights do not tame it |
| Recoil `vertical` / `vertical_late` / `climb_shots` | 0.45 / 0.25 / 6 (ours) | |
| Recoil `horizontal` / `horizontal_bias` / `jitter` | 0.35 / 0.0 / 0.10 (ours) | more sideways wander |
| Bots: bursts close / mid / long | (8, 12) / (8, 12) / (3, 6) (ours; mid and long were (6, 10) / (4, 8) until the review) | long sprays within 25 m, short bursts beyond (balance step 4) |
| Bots: `head_chance_bonus` | (0, 0, 0, 0); the droid overlay sets `head_chance` 0 | droids aim at centre mass |
| Bots: `pause_scale` | (1.0, 1.0, 0.8, 0.6) (ours; was 0.6, 0.5, 0.4, 0.3) | bots wait out the bloom: a long burst, then a pause |
| Target side: `head_aim_range` | 0 m (ours) | bots aim at a B1's chest at every range (balance step 1) |
| Kill feed name | "E-5 blaster rifle" | |
| Call sign | `B1-` plus 3 digits | |

The B1's aim numbers (cone, bloom, bursts) were tuned in CW1b's balance
(11.2, "CW1b status", Balance): C9 at 30 m is 63% over six seeds of
1,000 fights.

### 3.3 B2 super battle droid, wrist blaster (`cis_inf_rifleman`)

Walking cover. Slow, hard to kill, and it never ducks. Never controlled by
the player.

| Field | Value | Note |
|---|---|---|
| Model / skeleton | `cis_inf_sbdroid` / `sbdroid` | loader fix needed; the gun is part of the arm mesh |
| Health | **265 (ours, D2)**; fallback 190 | 4 DC-15A torso hits; the fallback gives 3 |
| Move | walk 4.2 m/s, strafe and back 3.15 m/s, no sprint, no slide (ours) | the `movement` patch: without sprint it sprints at its walk, without slide no slide starts; bots never crouch it (a behaviour rule; the clips exist) |
| Turn rate (bots) | 90°/s, **180°/s within 5 m** (ours) | flanking pays, but a clone cannot circle it at arm's length (gate C16) |
| Rate, clip | 4/s, 50 | original |
| `damage.base` | 90 | original: 2 torso hits kill a clone (180) |
| `head` / `torso` / `limb` | 1.0 / 1.0 / 0.65 (ours) | it does not aim; no head reward. Torso plus limb is 148.5, not a kill |
| `falloff` | start 30 m, end 60 m, min 0.8 (ours) | 2 torso hits kill to about 47 m, 3 beyond |
| `hip_base` = `ads_base` | 1.2° (ours) | it has no sights |
| `hip_move` / `ads_move` | shared (3.0 / 1.2) | your moving-penalty rule holds (D4) |
| `bloom_per_shot` / `bloom_max` | 0.30 / 1.8 (ours) | |
| `taken` (target side) | head 0.5 (fallback 190 HP: head 0.7) (ours) | a DC-15A headshot does 93.75, not 187.5 |
| `fire_point` | on `bone_r_forearm` of the `sbdroid` rig at (0.424, -0.015, -0.024), 0.42 m from the elbow and 4.4 cm past the wrist joint, barrel `forward` (1, 0, 0): along the forearm, the joint's +X | measured in CW1a from the forearm's own vertices (`soldier::firepoint`); a screenshot check in CW1b shows bolts leaving the wrist |
| Secondary (later, S3) | trishot 3 x 90, wrist rocket 100 + 250 splash | original data |
| Kill feed name | "B2 wrist blaster" | |
| Call sign | `B2-` plus 3 digits | |

### 3.4 Hits to kill, both ways (exact; unit tests, gate C3)

Every hit lands; time = (hits − 1) ÷ rate. These are exact. The duel hit
rates that turn them into real times to kill are **measured in CW1b**
(`battle-lab duel`, gate C5), not assumed.

| Shooter → target | Torso hits | On paper | Heads | Mixes |
|---|---|---|---|---|
| DC-15A → B1 (120) | 2 (150) | 0.20 s | 1 (187.5) | torso + limb 131: kills; 2 limbs 112.5: does not |
| DC-15A → B2 (265, head x0.5) | 4 (300) | 0.60 s | 3 (281) | 3 torso + limb 281: kills; 2 torso + head 244: does not; torso + 2 heads, 2 torso + 2 limbs, head + 3 limbs all 262.5: do not (pinned) |
| DC-15A → B2, fallback (190, head x0.7) | 3 (225) | 0.40 s | 2 (262) | head + torso 206: kills; head + limb and torso + 2 limbs 187.5: do not (pinned) |
| E-5 → clone (160), within 30 m | 2 (170) | 0.20 s | 2 (229.5) | head + any hit kills; torso + limb 148.75: does not |
| E-5 → clone, beyond 60 m (x0.75) | 3 (191) | 0.40 s | 2 (172) | head + torso 149.8: does not; torso + 2 limbs 159.4: does not (pinned) |
| B2 → clone, within 30 m | 2 (180) | 0.25 s | 2 | torso + limb 148.5: does not |
| B2 → clone, beyond 60 m (x0.8) | 3 (216) | 0.50 s | 3 | torso + 2 limbs 165.6: kills |

For reference, GCW today: the E-11 kills in 3 torso hits (0.33 s), the
A280 in 3 (0.40 s). Clone Wars duels are faster against B1s and slower
against B2s.

### 3.5 How the AK/M4 idea maps now

- **The DC-15A takes the A280's role** (the AK's one-tap): precise, taps at
  range, one headshot kills a clone or a B1. It loses close sprays to the
  E-5: a lone B1 wins 54% of fights at 10 m and 53% at 15 m (six seeds of
  1,000, normal). At 5 m the clone still wins 56%.
- **The E-5 is a new role:** the hard-hitting, hard-to-control spray gun
  (PlanetSide's NC: "slow, kicks hard, hits hard"). It has a small headshot
  reward and loses at range (falloff and cone).
- **The E-11's "steady body kill" role is retired** from the Clone Wars. It
  lives on in the GCW era unchanged.
- **The difference you can read:** "tap the head" against "spray the body,
  close in". The B2's card says "head x0.5, 4 hits to the chest".

---

## 4. Numbers asymmetry

### 4.1 Headcount and squads

| | CW1 | CW2 |
|---|---|---|
| Republic | 24 clones | 24 in 6 fireteams of 4 (from CW2a: one per fireteam is the clone engineer-medic) |
| CIS | 25: 20 B1, 5 B2 (was 30: 24 B1, 6 B2) | 25 in 5 squads of 5: 1 B2 + 4 B1 (from CW2a: one B1 is the engineer) |
| Ratio CIS : Rep | 1.04 (chosen by C1 in CW1b's balance; the starting value was 1.25) | **swept, chosen by gate C1** |

- **CW1 ships 24 against 25**, not the mission's 28 against 28. The plan
  was 24 against 30 (the B1's low health and wide cone assume more
  droids), but with the balanced E-5 and the clones' chest aim on B1s the
  Republic won 27.5% at 30 and 53.8% at 25; after the review's B1 bursts
  it wins 48.8% at 25, and 26.3% at 30 even with the gentlest E-5 that
  keeps C9 (11.2, "CW1b status", Balance). Unit counts per side are already overrides
  (`MatchOverrides.units`, `battle-sim/src/setup.rs`), so the era file
  just sets them.
- **The headcount ratio is a swept setting**, not a derived one: CW1b runs
  CIS 24 / 25 / 26 / 28 / 30 against 24 Republic (1.0 to 1.25) and C1
  picks the default. The ratio is capped at 1.6: above that, mass beats
  positioning (Company of Heroes 3's lesson).
- **The B2 rule:** exactly one B2 in every CIS squad of 4 or 5, never more;
  smaller squads are all B1. At most 8 B2s alive per team. A B2's respawn
  timer starts when it is destroyed. The cap is built in CW1b with per-side
  squad sizes (today `lib.rs` splits a team with `chunks(SQUAD_SIZE)`,
  `SQUAD_SIZE` 4, so a random split can put several B2s in one squad).
- **Why more droids can be fair (illustration only):** with aimed fire,
  Lanchester's square law says strength grows with numbers squared times
  per-unit effectiveness (hit rate x rate ÷ hits needed). A droid that is
  less effective per unit needs more numbers, between the linear (alleys)
  and the square (plazas) ratio. This leaves out the B2s, the engineer,
  waves and tickets, so it only explains the direction. The number comes
  from C1.
- **When you play:** you are better than a bot, so the Republic wins more
  with you in it. The fix is **extra CIS droids when a human plays**, one
  value per difficulty, **calibrated from the probe runs of gate C2**, not
  fixed in advance. Bot skill already rises with difficulty, so the bonus
  only corrects for you, not for the level. Extra droids fill the CIS
  squads by the same rule as everyone else: a new squad of 4 or more gets
  its B2, a smaller one is all B1.

### 4.2 Tickets per death (150 each, unchanged)

| Event | Republic loses | CIS loses |
|---|---|---|
| Clone downed (after T3) | 0 | |
| Clone real death (headshot, bleed-out, give-up, finished off; before T3: any death) | 1 | |
| B1 destroyed (rifleman or engineer) | | **0.5** (D3, decided 2026-11-04) |
| B2 destroyed | | 1 |
| Droideka (later) | | 1 |

- **Decided (D3, 2026-11-04): a B1 death costs half a ticket**, a B2 or a
  clone death 1. The weight lives on each class block (`ticket_cost` in
  `tuning.rs`, CW1a), not in the era file. Tickets are `u32` today
  (`conquest.rs:83`), so CW1b counts them in half-units (300 a side, shown
  rounded up).
- **How clones really die.** B1s aim at centre mass and an E-5 headshot
  needs a second hit, so clones are rarely killed outright. After T3 most
  clone tickets come from downed clones that bleed out or are finished.
  Droids follow T3's finishing rule: they shoot a downed clone only when no
  standing enemy is visible to them. Gate C7 reports the Republic's ticket
  loss by cause (headshot, finished, bleed-out, give-up).

### 4.3 Spawn waves (built with T3)

Spawn waves are decided but not built: `conquest.respawn_wait` is still 5 s
(`battle-sim/src/tuning.rs:427`).

| | Republic | CIS |
|---|---|---|
| Wave interval | 12 s (ours) | 15 s (ours) |
| Who comes back | every dead clone, joining its fireteam at the fireteam's post | every dead droid. A droid first refills its own squad if that squad has a living member; a squad with no living member re-forms whole (a "drop") with its B2 |
| Waiting for a revive | worth it (T3) | not possible |

No droid ever waits more than one wave. The lab measures the
**alive-on-field ratio** (time-averaged alive CIS ÷ alive Republic) and
reports it (C8).

---

## 5. Fairness with droid models

### 5.1 The new rule (D1, waiting for your answer)

1. **What you see is what you hit.** Every class's hitboxes follow its
   visible model, with the same small inflation for all. No hidden padding
   (the backpack lesson from T2).
2. **Weak points must be readable.** The B1's long head is a one-tap for the
   DC-15A. The B2's sunk head counts x0.5. Both are on the class card.
3. **Fairness is measured in outcomes:** the hits-to-kill table (3.4), the
   duel targets and the win bands (section 12). A thin B1 is hard to hit per
   shot; its 120 HP and slow reactions are the price of that. A B2 is about
   as big as a clone from the front (measured below), not an easy target:
   it pays for its health with speed (4.2 m/s, no sprint), a slow turn and
   never taking cover.

### 5.2 Measured today (`out/cw/origdata/droidrig_out.txt`)

Areas in m², from 1 cm ray grids, each droid on its own skeleton, alert-idle
pose, with today's hitbox rules (`crates/soldier/src/hitbox.rs`).

| | Clone | B1 | B2 |
|---|---|---|---|
| Head hitbox, front / side | 0.068 / 0.066 | 0.042 / **0.009** | 0.059 / 0.027 |
| Body hitboxes, front / side | 0.79 / 0.91 | 0.72 / 0.67 | **1.26** / 0.87 |
| Visible mesh, front / side | 0.67 / 0.75 | **0.33** / 0.36 | 0.63 / 0.58 |
| Visible head, front / side | 0.077 / 0.081 | 0.031 / 0.027 | 0.023-0.037 / 0.028 |
| Hitboxes ÷ visible, front | 1.29 | **2.28** | **2.08** |
| Height in idle | 1.74 m | 2.02 m | 1.91 m |

In the run clip the B1's head hitbox shows only 0.005 m² from the side.

What is wrong:

- **The loader ignores `SkeletonName`.** `crates/soldier/src/load.rs:180-206`
  binds every model to `human_0`/`human_1`. On the human rig the B1's head
  sits 9 cm low, the B2's arms are short, and **the B2's head hitbox lands
  at pelvis height**. No B2 vertex is skinned to `bone_head`, so `fallback()`
  in `hitbox.rs` centres it halfway to a child joint at the origin.
- **The B1's chest swallows its head.** Fifteen backpack vertices sit
  0.15 to 0.18 m behind the ribcage joint, inside `TORSO_BACK_DEPTH` 0.18,
  and stretch the chest capsule (r 0.216) up to about 2.13 m.
- **The B1 head is a 32 cm ball** (`HEAD_RADIUS` 0.16) around a head that is
  12 cm wide and 34 cm long. Its neck (r 0.134) and feet (r 0.13) are also
  far fatter than the mesh.
- **The B2's inflation is mostly in the limbs:** 0.98 of its 1.32 m² front
  area, with upper arms at r 0.166. Its "head" is a ribcage dome.

### 5.3 The fix: a per-class hitbox fit

The patch values are **the output of a fit, not fixed numbers.** A `hitbox`
block in each class's tuning records the result, and an install test
re-runs the fit and checks it.

- **What the fit sets, per class:** the skeleton (`human`, `bdroid`,
  `sbdroid`), the head shape (sphere or capsule along the head's long axis)
  and its radius, each limb and neck radius, `back_depth`, the chest-top
  cap and `trunk_max_radius`.
- **How:** for each zone, choose the shape that covers the vertices skinned
  to that zone's bones, then scale every radius so the zone's area matches
  the visible mesh by the target ratio, over three poses (idle, run, crouch
  where the class crouches). No original `CollisionHeadOffset` is applied:
  those correct bone-based collision, and our heads are fitted to vertices,
  so applying them would correct twice.
- **Where it runs:** a `soldier` tool in CW1a writes the values to
  `tuning.ron`; the install tests read them back and check the gates.

Gates (C21), as `soldier` install tests on each Clone Wars class in its
idle, run and crouch poses (crouch only for the clone until a droid crouch
clip passes its screenshot check):

- Hitboxes ÷ visible mesh, front and side: **1.15 to 1.35**.
- Head hitbox ÷ visible head, front and side: **0.8 to 1.2**.
- Of the rays that hit the visible head, at least 90% hit the head zone.
- The B2 head hitbox centre is within 5 cm of the visible head's centre.

These gates apply to the Clone Wars classes only. The GCW classes keep T2's
equal hitboxes, and the `tat2g_con` baseline does not move; their ratios
are reported.

Expected after the fit: front areas close to 1.25 x the visible mesh, so
about 0.84 (clone), 0.41 (B1) and 0.79 (B2). The B1 is half a clone's
target; the B2 is about a clone's.

### 5.4 Silhouettes

The three shapes already differ a lot: the clone 1.74 m and human, the B1
2.02 m and stick-thin, the B2 1.91 m and top-heavy. The test is TF2's: render
every unit flat black on grey at 15, 40 and 80 m (clone, clone engineer, B1,
B1 engineer, B2). Five testers must name each correctly at least 90% of the
time. The B1 engineer passes by its orange paint (`OverrideTexture
cis_inf_battledroid_orange`); if the test fails, it gets a visible tool pack.

---

## 6. Revive and repair (CW2a)

How each side plugs into T3 (downed and revive). Both sides get their
support class in the same milestone, CW2a, so the factions are balanced
with both in place.

| | Clones | Droids |
|---|---|---|
| At 0 health | **Downed** (T3 rules: 25 s bleed-out, 100 HP downed body). A headshot kills outright. | **Destroyed.** No downed state. A wreck in pieces. |
| Second chance | Anyone revives in 5 s to 25% (T3); the clone engineer in 2 s to full (CW2a) | None |
| Healing while alive | Regeneration capped at 50% (CW2a) | No regeneration (CW2a). Repair beam (below). |
| Tickets | Only a real death | Every destruction (4.2) |
| The counter | Finish the downed clone, shoot the medic | Shoot the orange engineer, focus the B2 before it is repaired, flank it |

**The clone medic** (`rep_inf_ep3_engineer`, from CW2a): the 2 s full
revive, one per fireteam. It carries the DC-15A until S3 gives it the
dispenser; T6 keeps the dispenser and the cover-revive routine.

**The repair beam** (B1 engineer, `cis_inf_engineer`, from CW2a):

- Range 4 m (the fusion cutter's original lock range). Line of sight needed.
- **75 HP/s (ours):** a B1 from 1 HP to full in 1.6 s, a B2 in 3.5 s.
- The engineer cannot fire while repairing. Taking a hit interrupts it.
  It never repairs itself.
- The beam is visible and makes a sound, so you can see who to shoot.
- Until S3 gives it the shotgun and dispenser, the B1 engineer carries the E-5.
- Code: a new `Repair` action beside T3's `Revive`, in the same interaction
  system. The ODF has a `DroidHealth` field; we set our own value in tuning.

**T3 changes for the era:** the downed rule is a side setting
(`on_zero_health: Downed | Destroyed`), never hard-coded. The bots' Revive
goal only exists on the Downed side. The Repair goal only exists on the side
that has engineers with a repair beam.

---

## 7. Faction AI on top of R1

Everything here sits on top of R1's reactive bots and is a per-side overlay
in `battle-ai/assets/difficulty.ron` (a `sides: { "cis": (…) }` block over
`BotProfile`). **Rules for every trait:** it changes timing or choices, never
what a bot knows (the omniscience audit, R1 gate G19, stays at median 0).
Every droid strength has a counter the player can see (the Dawn of War
Necron lesson).

### 7.1 Clone doctrine

- **Fireteams of 4**, built by the existing bot squads (`squad.rs`: the
  leader is the first living bot). You are not in a bot fireteam and bots
  do not follow you; leading a fireteam comes with player squad orders in
  S3 (question 13.8).
- **Full R1 behaviour:** contact drill, cover at the first hit, callouts,
  peeks, pushes.
- **Aim by target class (CW1b):** clone bots aim at the head only at
  targets whose head is worth more than the torso. Today the A280 rule aims
  at the head whenever `head_chance_bonus` fires, whatever the target
  (`battle-ai/src/brain.rs:2379-2380`); against a B2 (head x0.5) it would
  waste shots. On a B2 they aim at centre mass. On a B1 too (balance
  step 1): its head is worth 2.5 torso hits but is so small that the chest
  deals more damage per shot at every range measured (re-checked after
  the review with each hit capped at the health left, and by time to
  kill), so the B1's class block sets `head_aim_range` 0 (a target-side limit; GCW classes have
  none).
- **Flanking (CW2b):** 1 flanker per fireteam, at most 3 per team. A flank
  starts when a droid line stays put for 4 s, or when a B2 is sighted.
- **Target priority (CW2b, all visible):** a repairing B1 engineer, then a
  B2 within 20 m, then the nearest B1.
- **Bounding:** folded into T7 (one pair covers while the other moves 6 to
  10 m, then corners and streets).
- **Callouts:** the original `rep1_inf_chatter_*` categories, including the
  per-target lines for B1 and B2.

### 7.2 Droid doctrine (CW2b; normal, scaled by R1's ladder)

| Trait | Rule | Its price |
|---|---|---|
| No fear | Suppression adds no aim error and never pins. No dive, no slide. Startle 0.05 to 0.1 s. | `react_chance` to *move* is 0.3: they mostly stand and shoot back, so they stay exposed. Target: droid exposed seconds after a hit 1.5 to 2 times a clone's (C12). |
| Advance in lines | In contact, a B1 squad walks as a line abreast (3 m apart, no sprint within 40 m), then halts and volleys for 1.5 to 2 s every 6 to 10 m. | With the moving penalty, walking shots mostly miss. The halt is the clones' window. |
| Volleys | Each droid fires only at the contact it perceives itself. A droid that is ready to fire waits up to 0.3 s for its squadmates, so the squad opens together; the volley never makes a droid fire earlier than it would alone. A tell of **at least 0.4 s** comes first: a servo whine when positional sound exists, and always a visual one (the line raises rifles together and the photoreceptors glow). The first 0.5 s of a volley uses the hip cone, aimed or not. | You see and hear the volley coming, and its first shots are loose. Gate C15. R1's gate G9 (how alerts spread) is unchanged: volleys change firing time, not alerts. |
| Fire discipline | Hold fire beyond 50 m. Volley at 15 to 45 m. **Being hit, or a squadmate destroyed, lifts the hold at any range** for that squad for 10 s. | Long range belongs to the DC-15A, but droids answer a sniper (gate C14). |
| Narrow programming | Contacts outside ±60° of the squad's advance take 1.5 times longer to notice. B1 turn rate 0.7. | Flanking pays. It changes speed, never knowledge. |
| B2 as moving cover | The B2 leads toward the threat at 3.5 m/s, firing (with the moving penalty, mostly to suppress). B1s hold "shadow slots" 2 to 3 m behind it, away from the threat. When the B2 dies, the B1s fall back to cover. B2 turn 90°/s, 180°/s within 5 m. | Slow turn, no cover. Killing the B2 visibly breaks the formation. |
| Cover by order | B1s take cover only on a squad order or after losing 2 in 5 s ("regroup on the B2"). B2s never take cover. | Predictable, so skill can exploit it. |
| Aim | `head_chance` 0 (centre mass). | |
| Finishing | A droid shoots a downed clone only when no standing enemy is visible to it (T3's rule). | |
| No flinch | R1's hit flinch is off for droids (CW1b). | |
| Cheaper brains | No lean, no revive planning, decisions per squad. | Keeps the AI budget with more bots. |

**Not dumb, not unbeatable:** droids win by numbers, volleys and the B2.
Clone bots must not pass 3:1 kills to deaths in any 5-minute window (C13);
a probe at long range cannot farm a squad (C14); a volley never deletes you
before you can react (C15).

Later (S3, with the officer classes): a squad leader whose death stops
volleys and shadow slots for 5 s (the lore's central control), and player
squad orders in the Republic Commando style.

---

## 8. Identity cues

### 8.1 Look and sound

- **Bolts (Clone Wars era only):** colour by the shooter's ordnance, from
  the data: Republic `com_sfx_laser_blue`, CIS red (`LaserGlowColor 253 43
  43`). `laser_color` is already parsed in `battle-scene/src/units.rs:479`.
  Shape too: DC-15A long and thin, E-5 short and fat, B2 doubled. Since you
  are always Republic, a red bolt past you is always enemy fire. **The GCW
  era keeps today's team look** (`battle/src/combat.rs` `look_of`), so its
  tests and baseline do not drift.
- **HUD and minimap colours stay relative to you** (`minimap.rs`: friendly
  blue, enemy red), in both eras.
- **Hits by material:** droids spark with a metallic tink; clones show an
  armour puff and a grunt.
- **Sound (the sounds branch):** bank `tat2cw`; fire sounds keyed by weapon
  (`rep_weap_inf_rifle_fire`, `cis_weap_inf_rifle_fire`,
  `cis_weap_inf_wrist_blaster_fire`); voices by side; droid foley
  `cis_inf_droid` (clanking, servos); music `cw_music`.
- **Voice:** clones chatter (197 lines). B1s speak little (171 lines, "Roger,
  roger" at most once per 8 s per squad). B2s say nothing but the 16
  command lines.

### 8.2 Names

- CT-5597, B1-214, B2-031 in the kill feed.
- "Republic" and "Separatists" on the score: the era's `display` name wins
  over `side_name` (`battle/src/game.rs:235` returns "CIS").
- The start text "the human plays for the Empire" (`battle/src/lib.rs:440`)
  comes from the era's player side.

### 8.3 Deaths, wrecks and animation roles (CW1b)

A body that lies whole is a clone (maybe downed). A wreck in pieces is a
droid. Both are seen, so information stays fair. This must hold from CW1b,
before T3, so that downed clones are never confused with droids.

- **Droid deaths:** the five `bdroid_chunk` pieces and the
  `cis_inf_droid_exp` effect, a head pop on a B1 headshot, an arm on 40% of
  limb kills. The B2 breaks into its own pieces, or the same chunks scaled
  if it has none (a screenshot check decides).
- **Animation roles:** CW1a lists, per droid bank, which roles come from
  the droid's own clips and which fall back to human clips on the droid rig
  (expected for the B1: death, hit reaction, crouch, and any of reload,
  jump and land that the 11 clips lack). Each fallback role gets a
  screenshot check in CW1b; a role that looks wrong is dropped (for
  example, droids never crouch) rather than shipped broken.
- **Spectating** follows droids too: first person uses `cis_1st_bdroid`
  and `cis_1st_sbdroid` (both in the data).

---

## 9. Eras: Clone Wars by default, GCW behind a flag

One era file per era: `crates/battle/assets/eras/cw.ron` (the default) and
`gcw.ron`. `battle`, `battle-lab` and `gctool battle` take `--era cw|gcw`;
`--mission` still wins. Sketch:

```ron
// crates/battle/assets/eras/cw.ron
(
    name: "Clone Wars",
    mission: "tat2c_con",
    player_side: "rep",
    player_bonus: (easy: 0, normal: 0, hard: 0, elite: 0), // set from gate C2
    sides: {
        "rep": (
            display: "Republic",
            units: 24,
            roster: [("rep_inf_ep3_rifleman", 1.0)],      // CW2a adds the engineer, 1 per fireteam
            squad: (size: 4, style: Fireteam),
            on_zero_health: Downed,
            wave_seconds: 12.0,
            // tickets per death: `ticket_cost` on each class block (clone 1.0)
        ),
        "cis": (
            display: "Separatists",
            units: 30,                                    // swept by C1
            roster: [("cis_inf_marine", 0.8), ("cis_inf_rifleman", 0.2)],
            extra_classes: ["cis_inf_marine"],          // not in tat2c_con's AddUnitClass
            squad: (size: 5, style: DroidLine, per_squad: { "cis_inf_rifleman": 1 }),
            on_zero_health: Destroyed,
            wave_seconds: 15.0,
            // tickets per death: `ticket_cost` on each class block (B1 0.5, B2 1.0; D3)
            bolts: Ordnance,                              // GCW: Team
        ),
    },
)
```

`gcw.ron` describes today's game: `tat2g_con`, player `imp`, one rifleman
class a side, 28 a side, `Fireteam` squads of 4, `Downed` on both sides,
equal weights, bolts by team, equal hitboxes. The GCW must keep passing its
own tests and baseline (C23).

**What stays data-driven:** the mission, the player's side, rosters and
shares, unit counts, squad size and style, the downed rule, wave intervals,
ticket weights, class blocks (weapon, health, movement, hitbox fit, `taken`,
fire point, bot fire), names and call signs, bolt colours, the bots'
per-side overlay, and the sight point per first-person weapon. Class blocks
are keyed by class name and the two eras' names never collide, so both
eras' blocks live in one `tuning.ron`.

**What is code:** the era loader, one class per soldier (today one class per
team: `[_; 2]` arrays and `class: slot`), one rig per class in the app and
lab, the droid skeleton loader, the hitbox fit, `taken`, the movement patch,
the repair beam, volleys, shadow slots and line advance.

**GCW defaults to change when the default era switches (CW1b):**

- `battle/src/main.rs:19`, `battle-lab/src/main.rs:25`,
  `gctool/src/cmd/battle.rs:51` (`tat2g_con` defaults, become the era's
  mission);
- `HUMAN_SIDE` (`battle-sim/src/setup.rs:168`) and `PLAYER_SIDE`
  (`battle/src/level.rs:26`), both `"imp"`, become the era's player side;
  the `"imp_inf_rifleman"` fallback in `level.rs:126`;
- the start text at `battle/src/lib.rs:440`;
- the tests in `battle/src/screens.rs`, `battle/tests/lab_parity.rs` and
  `battle-lab/tests/regression.rs` (hard-codes `tat2g_con`): split per
  era, so each era has its own regression run;
- the install tests that load `tat2g_con` (`battle-scene`, `battle-sim`,
  `battle-nav`) keep it and gain a `tat2c_con` twin.

---

## 10. Galactic Conquest

- **The galaxy map is already Clone Wars first.** `gc-map/src/ui.rs:107-108`
  starts with scenario `rep` and custom era `cw`; `gc-core/src/setup.rs:69`
  defaults to `cw`; `gc-map/src/main.rs:87` uses `rep` for screenshots;
  `gc-cli/src/main.rs:265, 353` likewise. No change needed.
- **The hand-off to `battle` does not exist yet.** When it is built (S3), it
  passes the era and the GC team codes as side keys. A Tatooine battle in the
  Republic campaign starts `tat2c_con` with you as the Republic.
- **Other campaigns:** the CIS campaign and the GCW campaigns keep
  auto-resolve until you decide otherwise (question 13.7).

---

## 11. Milestones

The order: **CW1a** now, in parallel with R1; **CW1b** after R1 is
committed; then **T3**; then **CW2a** and **CW2b**; then T4 to T8 and S3.

### 11.1 Who owns which files

| Area | R1 (until committed) | Sounds branch (`gc-sounds`, branch `sounds`) | CW1a |
|---|---|---|---|
| `battle-ai` | `brain.rs`, `lib.rs`, `perception/mod.rs`, `profile.rs`, `squad.rs`, `tactics.rs`, `assets/difficulty.ron`, the testkit and tests | | none |
| `battle-sim` | `events.rs`, `sim.rs`, `view.rs`, `agents.rs` | | `tuning.rs`, `classes.rs`, `setup.rs` (new types only, `TeamSetup` keeps its shape), `assets` blocks, new tests |
| `battle-lab` | `react.rs`, `report.rs`, `metrics.rs`, `lib.rs`, `main.rs`, `probe.rs` (several have uncommitted R1 changes) | | none |
| `battle` | `hud.rs`, `soldiers.rs`, `audio.rs`, `aidebug.rs` | likely `audio.rs` | `assets/tuning.ron` (new class blocks only) |
| `battle-scene` | (the arena is used by R1's A1 to A8 tests with teams `imp`/`all`) | likely mission loading (the bank name comes from the mission) | `load.rs` `LoadOptions.extra_classes`, ordnance colours, a new CW arena **beside** the GCW one (additions only) |
| `swbf-assets` | | `src/sound.rs`, `src/sound/` (new, uncommitted) | none |
| `soldier` | | | `load.rs`, `hitbox.rs`, the fit tool, install tests |

The sounds branch has no commits yet and sits on `8739aa0`, behind master,
so "no shared files" cannot be checked from here. **Confirm this table with
the branch's owner** before CW1a touches `battle-scene` mission loading.
Tell them: bank name from the mission, fire sounds by weapon, voices by
side.

### 11.2 CW1 "Republic against CIS on Mos Eisley" (about 3 weeks)

You play a clone with the DC-15A against B1s and B2s, with the right models,
animations, hitboxes, deaths, bolts, names and view model, 24 against 30.

**CW1a, now (about 1 week).** It runs in its own worktree and branch
(`cw1a`, from `d0b8e05`), with `CARGO_TARGET_DIR` set to the probe target
dir (`out/cw/target`), and touches only the CW1a column above.

| Crate | Work | Size |
|---|---|---|
| `soldier` | Read `SkeletonName`; layer the class's banks (`bdroid` 11 clips, `sbdroid` 27, `sbdroidfp` 3) over `human_0`/`human_1` (`load.rs:180-206, 324`). The hitbox fit (5.3) and its install tests (C21). The animation role list (8.3). The B2 fire point (3.3). | L |
| `battle-scene` | `extra_classes` in `LoadOptions` (`load.rs:190-202`) so `cis_inf_marine` loads. Expose each class's ordnance colour. A CW arena added beside the GCW one (the GCW arena and its `imp`/`all` teams stay as they are). Install tests for `tat2c_con`. | M |
| `battle-sim` (no R1 file) | `name`, `movement`, `fire_point` and `taken` on the class block (the `taken` type and its tests only; wiring it into the damage call waits for CW1b); the three CW class blocks; era and roster types in `setup.rs` as new types; hits-to-kill and 5% margin tests (C3). | M |

#### CW1a status (built 2026-11-04, branch `cw1a`, reworked after review)

What was built, and what it measured. The GCW game is unchanged: the
lab's state hashes on `tat2g_con` (seeds 1 to 6) are the same before and
after, and every GCW test passes. A `tat2c_con` match does change: it
already plays the CIS rifleman (the B2) with its class block's health and
movement (see `battle-sim` below).

**`soldier`.** `load_soldier_with` takes `LoadSettings { hitboxes }`;
`load_soldier` is unchanged (equal hitboxes).

- *Skeletons.* A class whose `SkeletonName` is not human is bound to that
  skeleton's `zaf_` from its side file: the B1 to `bdroid` (27 joints),
  the B2 to `sbdroid` (27). The clone stays on `human_0` (31).
- *Banks, joint by joint.* The class's own bank is layered over `human_0`
  and `human_1`: a role plays the bank's clip named like the human one
  (`human` replaced by the bank, with or without `_full`), else the human
  clip. Most droid idles, walks and runs animate only the upper body (17
  tracks against the human clip's 25: no pelvis, legs or feet), so such a
  clip is made whole from the role's human clip (`clips::layer_clip`):
  the droid's tracks for the joints it animates, resampled to the human
  clip's length; the human clip's tracks for the rest, and its `DummyRoot`
  and `bone_root` when the droid clip has no legs (the droid clip's
  lowered hips over straight bind legs sank the droids 15 to 25 cm); and
  the human clip's timing (cycle flag, stride, root velocity). A whole
  droid locomotion clip becomes a cycle (the banks leave the flag unset);
  travel the bank put in `bone_root` (the B2's walks, up to 1.3 m) moves
  into the root velocity with the hips centred over the soldier; a cycle
  with no travel takes the human clip's speed. The droid banks and the
  human clips both carry human bone lengths, and the joint frames match
  `human_0` to 0.3 degrees, so on a droid skeleton clips keep their
  rotations and only the root translations; every other joint keeps its
  bind length. Human rigs are unchanged.
- *Animation roles* (35 third-person roles; none missing):

  | Class | Own clip, whole | Own upper body over the human clip | Human clip |
  |---|---|---|---|
  | B1 (`bdroid`, 11 clips) | 3: sprint, shoot, reload | 6: idle, alert idle, walk, alert walk, run, alert run | 26: run backward (both), all 6 crouch moves and idles, crouch shoot and reload, 4 turns, jump, fall, both landings, 4 hit reactions, 4 deaths |
  | B2 (`sbdroid`, 27 clips) | 14: walk, run backward, sprint, crouch idle and alert idle, crouch walk forward and backward, jump, both landings, shoot, crouch shoot, reload, crouch reload | 8: idle, alert idle, alert walk, run, alert run, alert run backward, crouch alert walk forward and backward | 13: 4 turns, fall, 4 hit reactions, 4 deaths |
  | B2 first person (`sbdroidfp` over `humanfp`) | idle, run, shoot | | reload, jump, jump land, flail |

  The B1's first person (`cis_1st_bdroid`) plays `humanfp`. Install tests:
  every joint a role's human clip animates is animated in what the droid
  plays; every class stands with its feet within 2 cm of their bind height
  and its lowest point within 3 cm of the ground (idle, aim, crouch); in
  walk, run, alert run and crouch walk the cycle advances, the thighs
  swing (more than 12 degrees walking, 20 running) and the hips stay
  within 15 cm of the soldier. The fallback roles still need their CW1b
  screenshot check in the game.
- *Hitbox fit* (`HitboxRule::Model`, `HitboxRig::fit_model`, run at load:
  about 0.3 to 0.6 s per class in a release build). The same rules for
  every class:
  - each part's vertices get a capsule (97% of them inside); the head
    takes the smallest capsule along its main direction or a body axis,
    and a head more than 1.8 times as long as it is thick is two capsules
    (the B1's skull and snout); a trunk part stands upright or lies
    across the body;
  - a model with its own neck vertices (the B1's rod) keeps every head
    vertex as head (its snout hangs below the head joint); the human
    models, whose collars are skinned to the head, keep the old split;
  - a model with no head vertices (the B2) takes as its head the chest
    vertices above its shoulders and no more than 8 cm behind the chest
    joint: its dome, not the top of its back plate;
  - trunk vertices more than 6 cm above the shoulders are gear (the B1's
    antenna); a part with no vertices gets no capsule (the B2's neck); a
    capsule moves with the joint its vertices are skinned to;
  - then **each part is sized to itself**: over idle, aim, two run
    instants and (the clone only) crouch, front and side, its radius
    scale is the least that covers 95% of the part's own area (the cells
    of its own triangles, whatever is in front of them), held at 1.6
    times that area (the head at 1.2). There is no shared torso or limb
    scale any more, so no balance limit: an arm's hitbox is the arm, a
    B1's thin calf a thin capsule;
  - the trunk is held below the head's lowest vertex and 6 cm above the
    shoulders (its ends lowered, its radius kept), and at
    `TRUNK_MAX_RADIUS` (0.22 m) unless its vertices need more, so the
    clone's hips no longer swallow its hands.

  The values are an output of the fit, recomputed at load; the install
  tests (`crates/soldier/tests/clone_wars.rs`) pin them and
  `cargo run --release -p soldier --example hitbox_fit` prints them. No
  `hitbox` block was added to `tuning.ron` (see the deviations below).
- *Measured.* What a viewer sees is measured on 1 cm cells from the front,
  45 degrees, the side, 135 degrees and the back: the zone a ray meets
  first against the zone of the nearest triangle. The visible head is
  every triangle skinned to the head joint (raw skinning, not the fit's
  own split), or the B2's dome. *Holes*: model no ray hits. *Cover*: the
  share of the visible head whose ray meets the head zone first. Ranges
  over idle, aim and the two run instants (and crouch for the clone):

  | Class, view | Hitboxes ÷ model | Holes | Limb seen as torso | Head zone ÷ visible head | Cover |
  |---|---|---|---|---|---|
  | Clone front | 1.18 to 1.25 | 1 to 2% | 2 to 6% | 0.97 to 1.12 | 80 to 93% |
  | Clone 45° | 1.20 to 1.29 | 1 to 4% | 1 to 5% | 1.23 to 1.26 | 96 to 97% |
  | Clone side | 1.21 to 1.26 | 2 to 3% | 5 to 7% | 1.21 to 1.24 | 95 to 97% |
  | Clone 135° / back | 1.18 to 1.25 | 1 to 2% | 4 to 10% | 1.15 to 1.25 | 90 to 94% |
  | B1 front | 1.18 to 1.31 | 5 to 7% | 2 to 4% | 0.86 to 0.90 | 85 to 88% |
  | B1 45° | 1.15 to 1.19 | 7 to 8% | 1 to 3% | 0.95 to 1.02 | 81 to 82% |
  | B1 side | 1.18 to 1.21 | 7 to 8% | 3 to 5% | 1.46 to 1.61 | 77 to 78% |
  | B1 135° / back | 1.16 to 1.31 | 5 to 7% | 3 to 8% | 0.81 to 1.14 | 73 to 85% |
  | B2 front | 1.22 to 1.34 | 1 to 2% | 3 to 4% | 1.03 to 1.31 | 85 to 89% |
  | B2 45° | 1.12 to 1.18 | 3 to 5% | 3 to 6% | 1.06 to 1.21 | 63 to 75% |
  | B2 side | 1.15 to 1.21 | 4 to 5% | 3 to 6% | 0.69 to 0.81 | 10 to 39% |
  | B2 135° / back | 1.22 to 1.40 | 1 to 2% | 6 to 9% | (next to no head seen) | |

  From behind, the B2's head zone lies on at most 0.003 m² of its back
  (0.008 at 135 degrees), against 0.018 to 0.025 m² before the review:
  its upper back is no longer a hidden weak spot. Front areas (hitboxes):
  the clone 0.74 to 0.90 m², the B1 0.46 to 0.49 (0.55 to 0.62 of a
  clone), the B2 0.86 to 1.03. Head capsule centres sit 1.6 to 3.2 cm from
  the visible head's centre for the clone, 4.5 cm for the B1 (the mean of
  its two capsules), 5.5 to 7.4 cm for the B2. The GCW's equal hitboxes
  are unchanged (the stormtrooper 1.23 to 1.34 from every side).
- *Gate C21 as worded* (front and side; the `#[ignore]`d install tests
  `gate_c21_body_ratio` and `gate_c21_heads` list every miss):
  - body ratio 1.15 to 1.35: **met** by the clone and the B1; the B2
    misses once (second run instant, side, 1.149);
  - head ratio 0.8 to 1.2: the clone misses narrowly from the side (1.21
    to 1.24); the B1 meets it from the front (0.86 to 0.90) and misses
    from the side (1.46 to 1.61: its snout seen side-on is thin); the B2
    misses aiming from the front (1.31) and from the side (0.69 to 0.76);
  - head cover 90%: the clone meets it from the side and misses from the
    front when running and crouched (80%); the B1 reaches 85 to 88% from
    the front, 77 to 78% from the side; the B2 85 to 89% from the front,
    10 to 39% from the side (its chest and shoulders, wider than its flat
    dome, hide it side-on: a side shot on the dome counts as torso, 75
    instead of 93.75);
  - head centre within 5 cm: the clone and the B1 meet it; the B2 misses
    (5.5 to 7.4 cm).

  The review's own stricter checks (`gate_review_holes_and_zones`,
  ignored): holes at most 5%, missed by the B1 (5 to 8%: its thin limbs
  and gear); limb seen as torso at most 8%, missed from behind by the
  clone (up to 10%) and the B2 (up to 9.5%). What every class passes now
  (`what_you_see_is_what_you_hit`): holes at most 10% and visible limb
  holes at most 8% from every side; the B1's head is head to at least 80%
  of rays from the front and 60% from any side, so a DC-15A headshot
  one-taps it from anywhere; the B2's head zone lies on at most 0.004 m²
  of its back. `pinned_extremes` and `pinned_fit_report` hold today's
  numbers to 0.02 to 0.03.
- *B2 fire point:* on `bone_r_forearm`, at (0.424, -0.015, -0.024) in
  its frame: the far end of the forearm's own vertices, 0.42 m from the
  elbow and 4.4 cm past the wrist joint (not "0.12 m along" as 3.3 first
  guessed), with the barrel along the forearm (the joint's +X).
  `tuning.ron` records both the point and the barrel (`forward`); a
  `battle-sim` install test checks them against the model (2 mm, 2
  degrees). `gctool soldier --hitboxes model` draws it.

**`battle-scene`.** `load_battle_with_classes(lvl, mission, options,
&["cis_inf_marine"])` adds the class to its side file's sublevels and
puts it in `scene.units` for that side's team (the mission's class lists
stay as they are). `UnitData::bolt_look()` gives the main gun's ordnance
texture and start glow: DC-15A `com_sfx_laser_blue` (92, 136, 250), E-5
and wrist blaster `com_sfx_laser_red` (253, 43, 43). The data's end
colours are left out on purpose: the Republic rifle inherits a red end
colour (160, 43, 43), so a fade must derive its end from the start.
`test_arena_cw()` is the test arena with teams `rep` and `cis` (the
clone, the B2, and the B1 as an extra unit); `test_arena()` is
unchanged. Install tests: `tat2c_con` loads with sides `rep` and `cis`,
28 units and 150 tickets each, the same six posts, the three classes
with their skeletons, weapons and original numbers.

**`battle-sim`.** The class block gains `name`, `movement` (run, strafe,
back and sprint speeds, may sprint, may slide, turn limit), `taken` (per
zone, with `explosive` reserved), `fire_point` (joint, point, barrel),
`ticket_cost` and `suppression`. The match applies the name and the
movement: a class that may not sprint sprints at its run speed, one that
may not slide never starts a slide. The rest is data for CW1b and later.
The three blocks follow section 3 with the decisions of 13: B2 265 HP,
walk 4.2 m/s, strafe and back 3.15, head x0.5 taken (constants for the
190 HP fallback), ticket costs clone 1.0, B1 0.5, B2 1.0, droid
suppression 0.5. So a `tat2c_con` match today (every CIS rifleman is a
B2 until the roster lands) plays B2s with 265 HP that walk; `taken` is
not wired yet, so two DC-15A headshots (375) still kill one there. The
B2 has no bot fire block of its own (the shared bursts), since section
3.3 sets none. `Era`, `SideRules`, `RosterEntry` and `SquadRules` are
new types in `setup.rs` (`TeamSetup` keeps its shape):
`Era::clone_wars()` (24 against 30, one B2 per CIS squad of 4 or 5, at
most 8) and `Era::galactic_civil_war()`. Gate C3: every row of the table
in 3.4 is a unit test, the 5% margin rule holds for the DC-15A on a
clone, a B1, a B2 and the fallback B2, the E-5 on a clone and the wrist
blaster on a clone, at 0 m and beyond each falloff, and the near misses
outside the rule (262.5 on a B2, 187.5 on the fallback, 159.4 from a far
E-5) are pinned.

**Deviations from this spec, and why.**

- `extra_classes` is an argument of `load_battle_with_classes`, not a
  `LoadOptions` field: the R1 files (`battle-lab/src/lib.rs`,
  `battle-ai/src/tests.rs`) and `battle-nav` build `LoadOptions` with
  two-field literals, and a new field would have meant editing them.
- No `hitbox` block in `tuning.ron`: the fit is deterministic and runs at
  load, so a stored copy could only drift from the model. The install
  tests and the `hitbox_fit` example record the values instead.
- The fit sizes each part to its own area (95% cover, at most 1.6 times
  its area; the head 95% and 1.2) instead of 5.3's single radius scale,
  adds the chest-top cap and the trunk radius cap, and splits a long
  head: one scale left the B1 at 1.36 front and 1.13 side, a shared torso
  and limb scale left droid limbs at half their width (a fifth of a B1
  side-on could not be hit), and the B2's chest swallowed its head.
- No era files yet (`crates/battle/assets/eras/*.ron`): the types exist
  with built-in values; CW1b adds the files with `--era`.
- `MatchSetup::from_scene` on `tat2c_con` or `test_arena_cw` still picks
  the CIS's first `*_inf_rifleman`, the B2: the roster replaces it in
  CW1b.

**Left for CW1b, or for your call.** The B2's head from the side (10 to
39% cover: a flatter or two-capsule head, or accept that side hits on
its dome count as torso, the smaller reward); the head-ratio and cover
gates as worded (change the gate to what the clone measures, or keep
fitting); the B1's 5 to 8% holes (thin limbs and gear); limb seen as
torso from behind up to 10%. Already on master and not changed here: the
human `crouch_walkbackward` clip puts the hips 1.3 m ahead of the
soldier's origin (its first key is not at the origin), on every class
that plays it.

**CW1b, right after R1 is committed and its baseline blessed on
`tat2g_con` (about 2 weeks):**

| Crate | Work | Size |
|---|---|---|
| `battle-sim` | One class per soldier from the roster (`sim.rs:245-290`); wire `taken` at the damage call (`sim.rs:902`); the movement patch (applied since CW1a: speeds, no sprint, no slide; the sprint state and its animation still to be kept off for a B2); call signs; a side swap so either faction can start from either post set. | M |
| `battle-ai` | Per-side squad size and the one-B2-per-squad rule; aim by target class (centre mass on a B2); R1's flinch off for droids. | S |
| `battle` | `--era`; `class_assets` map (`level.rs`); one rig per class (`game.rs`, `soldiers.rs`); bolt colours from the ordnance in the CW era only; droid deaths, chunks and `cis_inf_droid_exp`; fallback animation roles with screenshot checks; the B2 fire point; sight point per first-person weapon; names and start text from the era; spectating droids; rewrite the scripts in `scripts/` (keep GCW copies). | M to L |
| `battle-lab`, `gctool`, `battle-ai/duel.rs` | `--era`; rigs from the roster; team numbers in probes, rename the `"all"` report bucket; pick duel classes by team; the Republic probe shooter for C2, C14 and C15. | S to M |
| Defaults | Switch the default era to `cw` (every place in section 9); split the regression tests per era. | S |
| Lab | Runs from both opening post sets; the headcount sweep (4.1); duel hit rates per pair (C5); bless `baselines/tat2c_con.ron`, keep `tat2g_con.ron`. | M |

#### CW1b status (built 2026-11-05, branch `cw1b`)

Built in three parts on `cw1b` (from master `d4ac8ce`); nothing is merged.
`battle`, `battle-lab` and `gctool battle` play the Clone Wars by default:
`tat2c_con`, 24 clones (DC-15A) against 25 droids (20 B1 and 5 B2, in
squads of 4 B1 and a B2; 30 until the balance below), each class with its
own rig and hitbox fit. The GCW plays exactly as before with `--era gcw`
or `--mission tat2g_con`.

- **A, sim and AI.** One class per soldier (`MatchSetup::from_era`),
  `taken` at the damage call (a B2 head hit x0.5), half tickets (300 a
  side, shown rounded up; a B1 costs 1 half, a B2 or a clone 2), the side
  swap (`swap_posts`), call signs (CT-dddd, B1-ddd, B2-ddd, their own
  random stream), squads of the side's size, aim at the head only when it
  is worth 1.5 times the torso, no flinch for droids, suppression at half
  strength on droids, no sprint and no crouch for the B2, and the B2's
  head from the side (two dome capsules and a back cap).
- **B, the app.** `--era`, era files (`assets/eras/cw.ron`, `gcw.ron`,
  pinned to `Era::named` by a test), a rig per class, bolt colours and
  shapes by weapon (Clone Wars only), droid wrecks and pops, the B2's wrist
  muzzle, view models per weapon, names and score from the era, scripts
  rewritten for the Clone Wars (GCW copies in `scripts/gcw/`).
- **C, lab, gctool and defaults.** `--era cw|gcw` (default `cw`) and
  `--posts normal|swapped|both` on every lab map command; `--mission`
  wins (without `--era` it takes the era made for it); `--arena` alone
  stays the GCW arena, `--arena --era cw` is `test_arena_cw`. The lab
  loads the era's extra classes and fits every roster class's hitboxes to
  its model (the GCW still calls `load_battle_with` and `load_soldier`).
  Reports carry the post set and the half tickets. Probes count teams by
  number (the CIS squad is 5: 4 B1 and a B2) and gain `--range 60..80`
  and `--open 30`; `run --probe` plays the probe shooter in your slot for
  whole matches. The probe summary's `all` bucket is now `every`, as are
  the reaction tables' rows. `duel --era cw --pair` duels a class against
  a class on the Clone Wars arena with the real hitboxes. Metrics add per
  class kills, deaths, headshots (per target class) and first hit to
  death (C4), the alive-on-field ratio (C8), the ticket loss per minute,
  and summaries per post set and reaction tables per victim team.
  `gctool battle` takes `--era`. Tests are split per era
  (`regression.rs` GCW, `regression_cw.rs` Clone Wars), and `lab_parity`
  and the `battle-nav` install test have `tat2c_con` twins. The new
  baseline `crates/battle-lab/baselines/tat2c_con.ron` is blessed;
  `tat2g_con.ron` is unchanged.
- **Review fixes** (three reviews: code and gates, numbers, the screen).
  - *Stuck tests by class speed.* The follower's stuck test (30% of the
    nominal speed) and the brain's (1.5 m/s) took a B2 at its full
    4.2 m/s for stuck. Both now scale with the class's run speed as a
    share of 7 m/s, at most 1 (`SteerAgent::speed_scale`): a clone and
    every GCW class keep exactly 1. This changes Clone Wars play, so
    `tat2c_con.ron` was blessed again; the GCW hashes did not move.
  - *The B2's first-person hand.* Its own clips (`sbdroidfp`) put the
    wrist 0.37 m from the elbow, the model is built for 0.27 m, and the
    hand floated beside the wrist blaster as a flat plate. A droid's own
    first-person bank now keeps the wrists at their bind length.
  - *The GCW follow view* is master's again: following a soldier shows
    its first-person arms in the Clone Wars only.
  - *Smaller ones.* The E-5 has its own view-model entry (a followed,
    aiming B1 no longer fills the bottom third of the view); the
    view-model muzzle flash takes the ordnance colour in the Clone Wars
    (the DC-15A flashes blue); the start line names the class you really
    play (`--class`); the era path never falls back to a GCW class name;
    tests for the cover suppression that pins droids at half strength and
    for a B2 shooter's centre-mass aim.
  - *Docs.* G22 reads as a miss on its survival clause, the duels show
    their kill counts, C14 is split by post set, the sweep shows its
    noise, the B2's head rows and the 45-degree body ratio are below.

**Measured** (2026-11-05, this machine, 20 threads, release `battle-lab`;
normal, 40-minute cap, CIS 30, both post sets, unless noted). Every
number below was measured again after the review fixes (commit
`0806b3b`; the stuck tests now scale with the class's speed, which
changes Clone Wars play), except the AI cost and the C2, C15 and 20 to
40 m probes, which are from part C's runs before the fixes. The duels
came out identical before and after.

*GCW invariance (C23).* `battle-lab run --mission tat2g_con --seeds 1..7
--jobs 6` prints master's hashes for seeds 1 to 6 (e63335099c08ddf8,
5ace0b467bbc5d79, 331a2493bc946e40, e99303b362fdea1a, 074f13811e13988f,
5190ea98981386e8), and `tat2g_con.ron` passes, after the last commit.

*Determinism (C20).* Seeds 1 and 2 twice and with `--threads 8`, both
post sets: all three runs equal (seed 1: normal posts `1adc52e52215de69`,
swapped `389892745c0ee7df`).

*Cost.* One `tat2c_con` match alone: 373 s simulated in 41 s wall (9.4x
real time). 12 at once: 3 to 4x; the 80 CIS-30 matches took 565 s at 12
jobs (7 s a match), so 400 seeds in each post set (800 matches) fit in
about 1.6 hours: one night is plenty. AI cost (G18, C19), 2 seeds with
`--jobs 2`, before the fixes: CIS 30 normal, AI p99 2.72 ms, step p99
4.23 ms; CIS 34 elite, 2.58 and 4.07 ms. Both inside 4.5 ms.

*Headcount sweep (4.1) and C1 (reported; gated in CW2a).* 24 Republic
against CIS N: Republic wins out of matches (with the binomial standard
error). Seeds 1..21 in each post set (CIS 30: 1..41):

| CIS | ratio | normal posts | swapped posts | mean | median match | tickets lost per minute, Republic / CIS | alive on the field, Republic / CIS (ratio) |
|---|---|---|---|---|---|---|---|
| 24 | 1.00 | 6/20, 30% (±10) | 2/20, 10% (±7) | 8/40, 20% (±6) | 6.4 min | 24.4 / 13.6 | 22.2 / 22.6 (1.02) |
| 28 | 1.17 | 0/20 | 0/20 | 0/40 | 5.5 min | 28.9 / 11.3 | 21.8 / 26.5 (1.21) |
| 30 | 1.25 | 0/40 | 1/40, 2.5% (±2.5) | 1/80, 1% (±1) | 5.3 min | 30.1 / 10.8 | 21.8 / 28.6 (1.31) |
| 34 | 1.42 | 0/20 | 0/20 | 0/40 | 4.4 min | 34.6 / 10.5 | 21.6 / 32.4 (1.50) |

No headcount comes near the 35 to 65% guard: the CIS wins almost every
match even at 24 against 24. The point nearest 50% is CIS 24 (20%), and
it is outside the guard, so the data does not favour any swept ratio. The
default stays 30. The CIS-24 split between post sets (6 of 20 against 2
of 20) is within noise (Fisher exact p about 0.24). With 20 seeds a post
set the error is about ±10 points; spec 12.1's ±7.9 assumes 40. Other
levels at CIS 30 (seeds 1..11, both post sets): the Republic wins 0 of 20
on easy, hard and elite alike. Why, from the numbers: clone bots hit
10.4% of their shots, droids 16.2% (B1 16.4%, B2 14.9%); each match,
clones die 126 times, B1s 70 and B2s 13, and a B1 costs half a ticket, so
the Republic loses tickets three times as fast. The duels below show the
same: a clone hits a B1 at 30 m 10.6% of the time, a B1 hits a clone
24.9%. This is the first lever of 12.2 (the B1's aim overlay) and the
headcount, both for CW2a; CW1b changes neither.

*Duels (C5).* `battle-lab duel --era cw --pair ... --trials 1000`, normal,
rig hitboxes, seed 1. Hit rate (head share of the hits; kills out of
1,000 trials; median time to kill over the trials that killed within the
10 s trial limit, so it reads low where many trials do not kill):

| pair | 15 m still | 30 m still | 50 m still | 30 m strafing |
|---|---|---|---|---|
| clone -> B1 | 13.1% (49.5%; 1000; 2.00 s) | 10.6% (28.8%; 978; 2.90 s) | 7.8% (16.7%; 850; 3.81 s) | 5.2% (18.6%; 657; 4.27 s) |
| clone -> B2 | 50.5% (3.0%; 999; 1.62 s) | 36.9% (3.9%; 999; 2.46 s) | 26.5% (5.0%; 999; 3.58 s) | 26.9% (4.3%; 999; 3.43 s) |
| B1 -> clone | 35.1% (6.2%; 999; 1.36 s) | 24.9% (7.4%; 999; 2.09 s) | 18.5% (10.4%; 994; 3.33 s) | 14.0% (8.6%; 972; 3.69 s) |
| B2 -> clone | 38.1% (5.2%; 999; 1.53 s) | 26.5% (7.6%; 999; 2.38 s) | 19.1% (9.9%; 985; 3.88 s) | 13.6% (9.2%; 906; 4.35 s) |

Reaction (spot to first shot, median): 0.42 to 0.43 s at 15 m, 0.47 to
0.48 s at 30 m, 0.53 s at 50 m, 0.48 to 0.50 s strafing. These are the
hit rates CW2a holds within 2 points. The clone aims at a B1's head (the
DC-15A's head is worth 2.5 torsos) and at a B2's chest.

*First hit to death (C4).* Median seconds from a victim's first damage in
that life to its death, CIS 30, normal posts (40 matches): clone killed
2.28 s (4,649 deaths), B1 killed 1.44 s (2,637), B2 killed 7.63 s (497).
Swapped posts: 2.59, 1.26 and 8.71 s.

*R1 gates on clone victims (C22).* From the 80 CIS-30 matches (both post
sets); G22 from the easy, hard and elite runs. Rows marked "every bot"
are not kept per team.

| Gate | Clone victims on `tat2c_con` | Target | |
|---|---|---|---|
| G1 change of motion (median) / within 0.6 s | 0.37 s / 60% (first move 0.16 s) | <= 0.40 s / 80% | median pass, share miss |
| G2 moved in 1 s | 0.78 m | >= 2.5 m | miss |
| G3 hidden or in cover by 2 s | 43% (at its spot 54%) | >= 60% | miss |
| G4 exposed in 3 s | 1.06 s | <= 0.6 s | miss |
| G5 alive at 3 s | 48% | >= 60% | miss |
| G6 fire back within 3 s / first shot after cover | 42% / 0.58 s | >= 51% / <= 1.2 s | miss / pass |
| G7 allies not yet fighting: median / within 1.5 s | 0.89 s / 70% | <= 0.9 s / >= 60% | pass |
| G8 allies firing at the attacker (with a line) | 9% (26%) | >= 30% | miss |
| G9 squad spread / same-tick pairs | 0.18 s / 3% | >= 0.1 s / <= 10% | pass |
| G10 moving to cover with a target, still (every bot) | 12% | <= 15% | pass |
| G11 frozen cover episodes (every bot) | 0% | < 10% | pass |
| G12 cover switches per bot-minute (every bot) | 1.06 | <= 0.92 (1.2 x 0.77) | miss |
| G13 investigate share (every bot) | 0% (react 3%, eyes on 3%) | >= 1% | miss |
| G14 captures per minute | 0.47 | >= 0.52 (85% of 0.61) | miss |
| G15 objective share (every bot) | 60% (part C's run, before the fixes) | >= 55% | pass |
| G16 median match / every match ends | 5.3 min / yes | >= 4.1 min | pass |
| G17 shots fired stopped (clones) | 91.5% | >= 80% | pass |
| G18 AI p99 / step p99 (2 jobs, before the fixes) | 2.72 / 4.23 ms | <= 4.5 ms | pass |
| G19 omniscience notes / audit shots | 0 / 0.2 a match (median 0; 77 of 80 matches 0, one match 8) | about 0 | pass on the median; the match with 8 is worth a look |
| G20 determinism | same hash twice and with 8 threads, both post sets | | pass |
| G21 Republic wins | 1% | 40 to 60% | miss |
| G22 ladder easy / normal / hard / elite | change of motion 0.43 / 0.37 / 0.28 / 0.22 s; G7 1.13 / 0.89 / 0.81 / 0.70 s; alive at 3 s 53 / 48 / 45 / 44% | G1, G7 and alive at 3 s monotone from easy to elite; easy change of motion >= 0.45 s | G1 and G7 monotone: pass; easy 0.43 s: miss (0.46 s before the fixes); alive at 3 s falls with the level: miss |

G2 to G6, G8, G12 and G13 also missed on `tat2g_con` after R1's review
(s2-bots.md 14.2: 0.95 m, 45%, 1.16 s, 52%, 42%, 10%, 1.11, 0.4%); the
clone numbers are close to those. New misses on `tat2c_con`: G14 (0.47
captures a minute, as matches end sooner), G21 (the balance above) and
G22's survival clause: on clone victims, alive at 3 s falls as the level
rises, because the droids' aim improves with the level as much as the
clones' reactions do. How G22 should read in a two-faction match is
your call. The misses are reported, not fixed, in CW1b.

*Stuck recoveries.* Stage 1 and 2 stuck events (a sidestep and jump, a
new path) per soldier per match, seeds 1 to 3, both post sets: clone 4.0,
B1 3.9, B2 19.1 (seed 1, normal posts: B2 24.7 before the fixes, 18.0
after). None reach stage 3 or 4. Over the 80 CIS-30 matches, 259 stuck
events a match (274 before).

*Probes (first readings).* The Republic probe shooter against a CIS squad
of 5, seeds 1..15, three sides, both post sets. At 20 to 40 m (87 trials,
before the fixes): victim hidden by 2 s 38%, alive at 3 s 30%, the
squad's first return shot 1.02 s (median), return fire within 2 s 78%.
At 60 to 80 m (C14): only 38 of the 90 planned trials found a spot, so
this is under-sampled; the squad's first return shot is 1.52 s (median,
20 trials) from the normal posts and 3.37 s (18 trials) from the swapped
posts, 2.70 s pooled; return fire within 2 s 15% and 6%. More seeds
before CW2b gates it. In the open at 30 m (C15, normal posts, only 9
trials found an open spot): first return shot 0.85 s. `run --probe` (C2),
seeds 1..6, CIS 30, normal posts: the Republic won 0 of 6. None of these
is a gate yet.

*The B2's head (part A).* The B2 rows of the CW1a table, after CW1b (the
clone's and the B1's rows are unchanged, bit for bit):

| Class, view | Hitboxes ÷ model | Holes | Limb seen as torso | Head zone ÷ visible head | Cover |
|---|---|---|---|---|---|
| B2 front | 1.21 to 1.34 | 1 to 3% | 3 to 4% | 1.19 to 1.57 | 85 to 87% |
| B2 45° | 1.12 to 1.18 | 4 to 5% | 4 to 8% | 1.20 to 1.40 | 83 to 87% |
| B2 side | 1.15 to 1.21 | 3 to 5% | 5 to 8% | 0.95 to 1.20 | 69 to 73% |
| B2 135° / back | 1.21 to 1.37 | 1 to 3% | 6 to 10% | (next to no head seen) | |

Side cover went from 10 to 39% to 69 to 73% (target 60%), the side head
ratio from 0.69 to 0.81 to 0.95 to 1.20 (target 0.8 to 1.2), front cover
stays 85 to 87% (floor 85%), the head zone on the back fell from 0.0026
to 0.0003 m² (0.0020 m² at 135 degrees), and the head centre sits 5.3 to
7.3 cm from the visible head's (was 5.5 to 7.4). The fit holds the chest,
the upper arms and a new back-top capsule under the dome, and fits the
dome with two capsules lying across the body, sized to at most 1.08 times
its area (`TRUNK_HEAD_AREA_MAX`). That limit was found by measuring the
B2: 1.1 put the side head ratio at 1.20, 1.05 dropped front cover to 83%,
so it is in effect a B2 tuning value with thin margins (front cover
85.4%, side ratio up to 1.197); `the_b2_head_is_hit_from_the_side` and the
pins catch any later drift. The cost: the front head ratio rose to 1.57
(was 1.31) and limb seen as torso from 135 degrees to 10.4% (was 9.5%).
The body ratio gate covers front and side, as C21 words it (1.15 to 1.34
now: met by every class); at 45 degrees the B2 stays at 1.12 to 1.18, as
before CW1b. The B2's front "on body" head area (0.0045 to 0.0099 m²) is
not gated. Hits to kill are unchanged from 3.4 and pinned by tests: a
DC-15A head hit on a B2 does 93.75, a torso hit 75, the fourth torso hit
kills; a B1 dies to one DC-15A head hit (187.5) or two torso hits.

**Deviations from the plan, and why.**

- `DuelConfig`'s new class fields are `shooter_class` and `target_class`:
  `target` already names how the target moves.
- A Clone Wars duel whose bot plays team 2 (B1 or B2 shooting) swaps the
  posts, so the bot stands on its own post. Otherwise it captured team 1's
  only arena post, the match ended, time stopped and the series hung.
  Clone Wars duels also refill the bot's rifle every trial (over 1,000
  trials the reserve ran out) and put a soldier killed by a late bolt
  back on its mark (it respawned behind a wall). The GCW duel keeps its
  old behaviour.
- The duel command accepts lists (`--pair`, `--range`, `--target`) and
  `--jobs`, so the 16 C5 series run in one call (46 s wall at 12 jobs).
- The baseline was blessed from seeds 1 to 3 (`--seeds 1..4`), as
  `tat2g_con.ron`; it adds per-class numbers and the alive ratio, which
  the summary only computes when a team fields more than one class.
- The reaction tables are filtered by victim team for the hit and ally
  episodes only. G9 is per team; G10 to G13, the threat levels and the
  cost stay "every bot", because `react.rs` keeps them as match totals.
- `gctool` gains a dependency on `battle-sim` (for `Era`).

**Balance (2026-11-05, after the review).** The task: put the all-bot
Republic win rate on normal inside C1's guard (35 to 65%, the mean of
both post sets, 40 seeds each), near 50%, without touching hits to kill,
health, damage, the B2's numbers, ticket weights, the droids' half
suppression or the DC-15A. Three steps, in the order of 12.2 as
re-ordered for this task (aim first, headcount last), each measured and
committed. Every win rate below is wins out of matches with its binomial
standard error; "mean" is the mean of the two post sets.

*Step 1: clone bots aim at a B1's chest.* A class block may set
`head_aim_range` (target side): bots aim at that class's head only
within it, on top of the shooter rifle's `head_range`. The B1 sets 0: a
DC-15A head tap is worth 2.5 torso hits, but a B1's head is so small
that the chest deals more per shot at every range measured
(`battle-lab duel --era cw --pair clone-b1`, 1,000 trials, normal;
damage per shot = hit chance x damage, each hit capped at 120):

| range | head aim: hit rate, head share, damage per shot | chest aim |
|---|---|---|
| 5 m | 52.8%, 3.7%, 36.5 | 54.5%, 2.7%, 37.6 |
| 10 m | 31.7%, 6.6%, 22.3 | 32.5%, 5.1%, 22.7 |
| 15 m | 13.1%, 49.5%, 12.5 | 26.5%, 3.5%, 18.0 |
| 30 m | 10.6%, 28.8%, 8.9 | 18.6%, 4.5%, 12.7 |
| 50 m | 7.8%, 16.7%, 6.0 | 12.6%, 7.0%, 8.7 |
| elite 10 m | 21.7%, 90.2%, 25.0 | 64.7%, 1.9%, 44.2 |

(At normal, bots below 15 m fire from the hip and rarely aim at a head
anyway.) No range rule beats "never", so none is used. GCW classes set
nothing and keep their aim exactly. C1 after step 1, CIS 30: 2 of 40
(5%, ±3.4) from the normal posts, 0 of 40 swapped; mean 2.5%.

*Why the B1 still won.* A new fight duel (`duel --target fight`: the
target is a bot that shoots back) put the clone's win against a lone B1
at 30 m at 19.9% (199 of 1,000) after step 1. In the fight the clone's
hit rate fell from 18.6% (still target) to 7.6%; the B1's only from
25.1% to 20.7%. Diagnostics (not shipped): with the clone's flinch off,
C9 stayed at 16%; with its suppression off, it rose to 47%. The E-5's
volume of fire (every miss within 2.5 m is a near miss) suppressed the
clone, and the bots' own aim error (0.7 degrees at normal) dwarfed the
E-5's 0.12-degree aimed cone, so cone changes alone barely moved its hit
rate.

*Step 2: the E-5 sprays.* Tried on the B1 alone, 500 trials each (B1 hit
rate on a still clone at 30 m; C9 at 30 m): aimed cone 0.5: 23.6%, 17.2%;
aimed cone 1.0: 22.6%, 18.8%; recoil doubled: 25.3%, 19.2%; bloom 0.8 to
3.5: 23.5%, 23.0%; shorter bursts with full pauses: 26.8%, 17.8%; aimed
cone 0.5 and bloom 1.0 to 5.0 with full pauses: 22.7%, 42.4%; the same
with the bloom counted in full when aimed: 14.5%, 65.0% (kept); the same
with slower bloom recovery (2.0 degrees a second): 14.0%, 82.0% (too
far); the kept bloom with the old cone and pauses: 13.3%, 50.2% (the
pauses cut the suppressing volume). Kept: aimed
cone 0.5 degrees (was 0.12), bloom 1.0 a shot to 5.0 (was 0.45 to 2.2),
`ads_bloom_scale` 1.0 on the E-5 only (shared 0.4), and B1 bots wait out
the bloom (`pause_scale` 1.0, 1.0, 0.8, 0.6; was 0.6, 0.5, 0.4, 0.3). C9
at 30 m: 652 of 1,000 (65.2%; one seed with correlated trials: 58.3%
over six seeds with the fixed duel, see "After the review"). C1 at CIS 30: 8 of 40 (20%, ±6.3)
from the normal posts, 14 of 40 (35%, ±7.5) swapped; mean 27.5% (±4.9).

*Why step 2 is not enough.* At C9's upper edge (bloom recovery 2.8
degrees a second: C9 695 of 1,000, 69.5%) C1 at CIS 30 is 9 of 40
(22.5%) and 17 of 40 (42.5%), mean 32.5% (±5.1): still under 35%, and
any gentler E-5 breaks C9. So the headcount moves (step 3). (The review
found these C9 figures came from one seed with correlated trials; the
re-check below confirms the headcount step on six seeds.)

*Step 3: the headcount.* The sweep with step 2's E-5, 24 clones against
CIS N, 40 seeds a post set:

| CIS | ratio | normal posts | swapped posts | mean | median match | tickets lost per minute, Republic / CIS | alive-on-field ratio |
|---|---|---|---|---|---|---|---|
| 30 | 1.25 | 8/40, 20% (±6.3) | 14/40, 35% (±7.5) | 27.5% (±4.9) | 6.9 min | 21.3 / 16.7 | 1.25 |
| 28 | 1.17 | 9/40, 22.5% (±6.6) | 24/40, 60% (±7.7) | 41.3% (±5.1) | 7.0 min | 19.8 / 17.2 | 1.16 |
| 26 | 1.08 | 13/40, 32.5% (±7.4) | 19/40, 47.5% (±7.9) | 40.0% (±5.4) | 7.1 min | 19.1 / 17.5 | 1.07 |
| **25** | **1.04** | **19/40, 47.5% (±7.9)** | **24/40, 60% (±7.7)** | **53.8% (±5.5)** | **7.5 min** | **17.1 / 18.1** | **1.02** |
| 24 | 1.00 | 21/40, 52.5% (±7.9) | 23/40, 57.5% (±7.8) | 55.0% (±5.6) | 7.5 min | 17.6 / 18.0 | 0.98 |

The default is now **CIS 25**: the nearest to 50% that still fields more
droids than clones, five whole squads of 4 B1 and a B2 (20 B1, 5 B2).
26 and 28 sit inside the guard too, but near its floor and with the post
sets 15 to 38 points apart.

*Final numbers before the review (CIS 25, normal; superseded below).*

- C1: 19 of 40 (47.5%, ±7.9) from the normal posts, 24 of 40 (60%,
  ±7.7) swapped; mean 53.8% (±5.5). Inside the guard.
- C7: tickets lost per minute, Republic 17.1, CIS 18.1 (5.8% apart;
  were 30.1 and 10.8). Normal posts 17.4 / 18.1, swapped 16.9 / 18.2.
- C8: alive on the field 22.8 clones, 23.3 droids (ratio 1.02).
- C18: median match 7.5 min (7.4 normal posts, 7.7 swapped; was 5.3).
- C4 (median first hit to death, normal / swapped posts): clone killed
  4.80 / 5.34 s (4,238 / 4,734 deaths; were 2.28 / 2.59), B1 killed 1.40
  / 1.38 s (5,195 / 5,536; were 1.44 / 1.26), B2 killed 7.49 / 7.14 s
  (980 / 1,055; were 7.63 / 8.71). Clones now live twice as long under
  fire: the E-5 sprays and misses more. B1s die as fast as before.
- C6 misses: clone bots' headshot share on B1s 7.9% (7.4% normal, 8.4%
  swapped), the B1s' on clones 12.5%: 0.63 times, against a target of
  1.6 times or more. This is the price of step 1: a head aim on a B1
  deals about 30% less per shot than a chest aim at 15 to 50 m, so the
  gate and the damage pull opposite ways. The B1's 12.5% comes from its
  spray (it aims at the chest). C6 is a CW2a gate; your call whether it
  stays.
- C9 (clone against a lone B1 in the open, 1,000 trials): 15 m 578 won,
  420 lost (57.8%); 30 m 652 won, 306 lost, 42 drawn (65.2%); 50 m 794
  won, 86 lost, 120 drawn (79.4%). The gate is 30 m: inside 60 to 70%.
  Up close the spray still wins 42% of duels; at range a lone B1 is weak.
- C5 (hit rate; head share; kills of 1,000; median time to kill). Pairs
  with a B2 are unchanged:

| pair | 15 m still | 30 m still | 50 m still | 30 m strafing |
|---|---|---|---|---|
| clone -> B1 | 26.5% (3.5%; 1000; 1.43 s) | 18.6% (4.5%; 1000; 2.28 s) | 12.6% (7.0%; 983; 3.20 s) | 9.3% (5.3%; 883; 4.01 s) |
| clone -> B2 | 50.5% (3.0%; 999; 1.62 s) | 36.9% (3.9%; 999; 2.46 s) | 26.5% (5.0%; 999; 3.58 s) | 26.9% (4.3%; 999; 3.43 s) |
| B1 -> clone | 27.2% (8.6%; 999; 2.39 s) | 14.0% (9.2%; 807; 4.59 s) | 6.9% (9.0%; 264; 5.90 s) | 9.1% (10.3%; 494; 5.27 s) |
| B2 -> clone | 38.1% (5.2%; 999; 1.53 s) | 26.5% (7.6%; 999; 2.38 s) | 19.1% (9.9%; 985; 3.88 s) | 13.6% (9.2%; 906; 4.35 s) |

  Clone on B1 rose from 13.1 / 10.6 / 7.8 / 5.2% (the chest is a bigger
  target); B1 on clone fell from 35.1 / 24.9 / 18.5 / 14.0% (the spray).
- Other levels (reported, not gated; seeds 1..21 in each post set):
  easy 7 of 20 and 7 of 20 (35%, ±7.5); hard 18 of 20 and 15 of 20
  (82.5%, ±6.0); elite 19 of 20 and 17 of 20 (90%, ±4.7). The clones'
  chest aim and the E-5's spray both reward better aim, so the Republic
  pulls ahead as the level rises; per-team difficulty is the lever if a
  level needs one (12.1).
- The 24-against-24 reference point (same code, `--units rep=24,cis=24`):
  21 of 40 and 23 of 40, mean 55.0% (was 20%).
- C23: `battle-lab run --mission tat2g_con --seeds 1..7 --jobs 6` prints
  master's six hashes, and `tat2g_con.ron` passes (`regression --ignored
  tat2_matches_the_baseline`). `tat2c_con.ron` is blessed again for the
  balanced match (its note says what changed).
- New lab tools: `duel --target fight` (C9) and damage per shot on every
  duel line.

*After the review (2026-11-05).* Two reviewers re-ran the balance. C1
held on fresh seeds (seeds 41 to 80: 43 of 80, the same as seeds 1 to
40), but three findings changed numbers:

- **The duel's trials were not independent.** A soldier put back on its
  mark after a death got the same weapon seed every time
  (`Match::debug_place`), so each trial's loser replayed one spread
  sequence. Over six seeds, C9 at 30 m ranged from 54.0% to 74.9%: a
  spread of 6.7 points, against 1.5 for independent trials. The Clone
  Wars duel now gives both soldiers a fresh rifle from its own stream
  every trial; the spread over six seeds is now 1.1 to 2.0 points. The
  GCW duel is unchanged. Every duel figure above this paragraph is from
  one seed with correlated trials; the figures below replace them.
- **Damage per shot was biased to torso hits.** It capped each hit at the
  target's full health, so a two-hit torso kill counted 150 against a B1
  and a head tap 120. It now caps each hit at the health left.
- **C9 with the fixed duel was 58.3%** (3,496 of 6,000) for step 2's E-5,
  under the gate. The step 2 "upper edge" (bloom recovery 2.8 degrees a
  second) re-measured 60.6% (3,637 of 6,000), and 2.0 degrees a second
  74.9% (4,495 of 6,000). So the edge was not where step 2 put it.

*Step 4: B1 bursts by range.* Beyond 25 m a B1 fires 3 to 6 shots a burst
(was 4 to 8); between 12 and 25 m, 8 to 12 (was 6 to 10). Long sprays
suppress, and short bursts keep the bloom down, so the B1 is stronger
in mid-range sprays and weaker at range. Close bursts, cone, bloom,
damage and health are unchanged. Tried, six seeds of 1,000 fights, C9
at 30 m: long bursts 6 to 10: 51.9%; 8 to 12: 46.9%; 2 to 4: 66.4%; 3 to
5: 64.0%; **3 to 6: 63.0% (kept)**; aimed cone 0.7: 59.9%. At 15 m,
mid bursts 8 to 12 move the clone's fight win from 51.0% to 46.8%
(close bursts 12 to 16 changed 5 m and 10 m by about 1 point, so they
stay 8 to 12).

*Was the headcount step needed?* With step 4's bursts the gentlest E-5
inside C9 is bloom recovery 2.7 degrees a second (C9 68.2%, 4,090 of
6,000; 2.6 gives 70.8%). C1 at CIS 30 with it: 7 of 40 from the normal
posts and 14 of 40 swapped, mean 26.3% (±4.9). So CIS 30 stays out of
reach, and CIS 25 stays.

*Head aim on B1s, re-checked* (six seeds of 1,000, fair damage). A
`head_aim_range` of 10 m changes only 5 m shots (at 10 m the eye is just
over 10 m away). At 5 m head aim loses a little: normal, damage per shot
29.9 against 30.4 and fights won 54.7% against 55.9%; elite, 43.5
against 46.0 and 59.2% against 61.8%. Time to kill is the same (0.42 s
normal, 0.22 s elite). So the B1 keeps `head_aim_range` 0, and C6 stays
your call.

*Final numbers after the review (CIS 25, normal).*

- C1: 18 of 40 (45.0%, ±7.9) from the normal posts, 21 of 40 (52.5%,
  ±7.9) swapped (seeds 1 to 40); mean 48.8% (±5.6). Inside the guard.
- C7: tickets lost per minute, Republic 17.5, CIS 17.3 (1% apart).
  Normal posts 17.8 / 16.9; swapped 17.2 / 17.7.
- C8: alive on the field 22.9 clones, 23.4 droids (ratio 1.02).
- C18: median match 7.7 min (7.9 normal posts, 7.6 swapped).
- C4 (median first hit to death, normal / swapped posts): clone killed
  4.63 / 5.89 s (4,532 / 4,555 deaths), B1 killed 1.45 / 1.39 s (5,527 /
  5,422), B2 killed 6.26 / 7.22 s (1,038 / 1,035).
- C6 misses: clone bots' headshot share on B1s 8.0% (7.7% normal, 8.4%
  swapped), the B1s' on clones 13.0%: 0.62 times, against 1.6 or more.
- C9 (clone against a lone B1, six seeds of 1,000 fights): 30 m 3,780
  won, 2,020 lost, 200 drawn (63.0%; seeds 61.1 to 64.2%). Inside 60 to
  70%. Also 5 m 55.9% (3,354 won, 2,646 lost), 10 m 46.1% (2,769 won,
  3,230 lost), 15 m 46.8% (2,810 won, 3,187 lost), 50 m 78.2% (4,691 won,
  605 lost, 704 drawn).
- C5 (six seeds of 1,000 trials; hit rate, head share, kills of 6,000,
  median time to kill):

| pair | 15 m still | 30 m still | 50 m still | 30 m strafing |
|---|---|---|---|---|
| clone -> B1 | 26.8% (4.1%; 6000; 1.43 s) | 18.6% (4.2%; 6000; 2.22 s) | 13.1% (6.3%; 5917; 3.17 s) | 9.2% (5.6%; 5259; 4.01 s) |
| clone -> B2 | 50.9% (3.2%; 5994; 1.62 s) | 36.9% (3.5%; 5994; 2.46 s) | 26.8% (4.9%; 5984; 3.51 s) | 26.8% (4.3%; 5989; 3.45 s) |
| B1 -> clone | 27.4% (10.1%; 5994; 1.83 s) | 15.5% (9.1%; 4924; 4.25 s) | 7.7% (10.5%; 1620; 5.76 s) | 9.7% (10.2%; 2937; 4.98 s) |
| B2 -> clone | 38.4% (5.9%; 5994; 1.53 s) | 26.5% (7.2%; 5994; 2.43 s) | 19.0% (9.5%; 5892; 3.84 s) | 14.0% (8.4%; 5523; 4.35 s) |

- Other levels (reported, not gated; seeds 1 to 20 in each post set):
  easy 3 of 20 and 7 of 20 (25%, ±6.8); hard 14 of 20 and 13 of 20
  (67.5%, ±7.4); elite 19 of 20 and 17 of 20 (90%, ±4.7).
- C23: `battle-lab run --mission tat2g_con --seeds 1..7 --jobs 6` prints
  master's six hashes; `tat2g_con.ron` passes. `tat2c_con.ron` is blessed
  again from the same run (seeds 1 to 3, 5 minutes); its note now says
  it is a seed-locked change detector, not a balance check (fresh seeds
  fall outside its bands, and a match that ends inside 5 minutes fails
  the wins and finished-share bands).

**Left for CW2a or your call.** The balance above is inside C1's guard
(48.8% over 40 seeds a post set); the 45 to 55% band needs the 400-seed
run (about 1.6 hours). C6 misses by design of step 1 (above). Hard and
elite lean to the Republic (67.5% and 90%), easy to the CIS (25%). The
player bonus (C2) is not
calibrated yet. The measurements before the balance (CIS 30, above) are
kept for the record. C14 and C15 have first readings only; the volley
tell does not exist yet (CW2b). Also open:

- How G22 should read with two factions (alive at 3 s falls as both
  sides improve), and the easy level's change of motion (0.43 s against
  0.45 s).
- The B2 still sets off 5 times as many stage 1 and 2 stuck recoveries as
  a clone (19 against 4 a match): most come while it stops to shoot and
  starts again at about 0.2 m/s. Nav cells that need a crouch are not
  blocked for a class that cannot crouch; none of these events reached
  stage 3 or 4, so that is unconfirmed.
- With the DC-15A aimed, its front sight post (about 0.4 m wide at 10 m)
  hides a B1's torso at 10 m: a feel question for CW2a (a thinner post or
  a sight point above it). `cw1b_sight.txt` fires at a wall that is not
  there on `tat2c_con`.
- The baseline is blessed with a 5-minute cap that ends all three of its
  matches by time, and it holds no ticket-loss rate; `regression_cw`
  checks neither wins nor ticket rates per post set. It is a seed-locked
  change detector (its note says so); C1 is the balance check.
- At 5 m a lone clone still beats a lone B1 (55.9%); at 10 and 15 m the
  B1 wins (53.8% and 53.1%). Section 3.5's "loses close sprays" holds
  from 10 m out; no gate covers 5 m.
- `Match::debug_place` gives a soldier the same weapon seed every time it
  revives one (scripts and tests use it). The duel no longer depends on
  it; matches spawn with a per-tick seed and are not affected.
- The GCW duel has the long-series ammo and respawn problems the CW duel
  fixed (refill every trial, put the target back on its mark); its tests
  run 200 trials, where they do not show.
- HUD text sometimes misses a frame (an empty callout plate, a missing
  ammo digit), on master too: egui likely adds a glyph size to its atlas
  one frame late.

### 11.3 T3 "Downed and revive", with the era rule

As planned, plus: the downed rule from the era (clones downed, droids
destroyed), spawn waves with per-side intervals (12 s and 15 s, the CIS
refill rule of 4.3), tickets only on a real death, droids finishing downed
clones only when no standing enemy is visible.

### 11.4 CW2a "Numbers, support classes and balance" (about 1.5 weeks)

| Area | Work | Size |
|---|---|---|
| Numbers | The headcount C1 chose; the B2 alive cap; the player bonus calibrated by C2; half-unit tickets for the decided weights (B1 0.5; D3) | S |
| Support | Clone engineer with the 2 s full revive, one per fireteam; B1 engineer with the repair beam, one per squad; no droid regeneration; clone regeneration capped at 50% | M |
| Lab | C1, C2, C7 to C10; bless `tat2c_con.ron` again | M |

### 11.5 CW2b "Droid doctrine" (about 2 weeks)

| Area | Work | Size |
|---|---|---|
| Droid AI | The side overlay in `difficulty.ron`; line advance, halts and volleys with their tell; shadow slots behind the B2; fire discipline and its lift; narrow notice; cover by order; B2 turn rates; cheaper brains | L |
| Clone AI | Flanker cap 1 per fireteam and 3 per team; target priority | S |
| Feedback | Droid sparks, volley whine (when the sounds branch has landed) | S |
| Lab | C11 to C16; squad scenario tests; bless `tat2c_con.ron` again | M |

### 11.6 After

T4 lean (clones only; droids never lean), T5 careful movement (clones;
droids have their formations), T6 medic (the dispenser and cover-revive
routine; the clone engineer already revives from CW2a), T7 corners,
crossings and bounding (clones), T8 prone (clones only).

**Docs along the way:** `README.md`; `docs/design/s2-bots.md` section 13;
`docs/design/reactive-bots.md` (its gates say "Mos Eisley" without naming
`tat2g_con` or `tat2c_con`: R1 is gated on `tat2g_con`, and C22 re-runs
them on `tat2c_con`).

---

## 12. Lab gates and play-test

### 12.1 Gates

Normal difficulty, Mos Eisley `tat2c_con`, 40-minute cap, unless noted.

**Lab noise and budget.**

- A win rate over 40 seeds has a standard error of about ±7.9 points.
  Daily runs (40 seeds) use a **35 to 65%** guard (about ±1.9 standard
  errors, so a true 50% fails about 6% of the time).
- The 45 to 55% bands are checked with 400 seeds (±2.5 points), **on normal
  only**, overnight. CW1b measures the wall time of one match (54 bots,
  120 Hz in `battle-sim/src/conquest.rs:424`, 9 to 12 minute matches after
  T3); if 400 seeds do not fit in one night (8 hours), use 200 seeds and
  treat the band as a guard.
- Hard, elite and easy are reported, not gated. Head-aiming rifles scale
  with skill, so the same ladder on both sides is not expected to stay
  even. Per-team difficulty (`AiSettings.difficulty: [Difficulty; 2]`)
  is a lever if a level needs it.
- Duels and squad scenarios (C9 to C11) are short: 1,000 trials each
  (about ±1.5 points; true since CW1b's review made the duel's trials
  independent). C9 is reported pooled over six seeds (6,000 fights)
  with the spread between seeds.
- **Map side is separated from faction.** In the GCW, team 1 wins 60% on
  normal, 85% on hard and 95% on elite, and the Republic inherits team 1's
  side. Every win-rate gate runs both factions from both opening post sets
  (from CW1b) and reports each; the gate uses their mean.

| # | Gate | Target | From |
|---|---|---|---|
| C1 | All-bot Republic win rate | normal: 45 to 55% (400 seeds), guard 35 to 65% (40 seeds); other levels reported | CW2a (CW1b reports it and runs the headcount sweep) |
| C2 | Republic probe shooter in your slot, player bonus on | normal: 45 to 55%; each level's bonus is set from these runs | CW2a |
| C3 | Hits to kill (3.4) and the 5% margin rule | exact, in unit tests | CW1a |
| C4 | Median first hit to death, clone killed / droid killed | report, then hold within ±20% of the CW2a baseline | CW1b |
| C5 | Duel hit rate per pair (clone→B1, clone→B2, B1→clone, B2→clone) | measured with `battle-lab duel` in CW1b; then held within ±2 points | CW1b, held from CW2a |
| C6 | Clone bot headshot share on B1s | at least 1.6 times the B1's on clones | CW2a |
| C7 | Ticket loss per minute, each side; Republic loss by cause | within 10% between sides; causes reported | CW2a |
| C8 | Alive-on-field ratio | report | CW2a |
| C9 | Duel, 30 m, open ground: clone beats a lone B1 | 60 to 70% (1,000 trials) | CW2a |
| C10 | Clone against a lone B2: head-on / from the flank | 30 to 40% / 65% or more (1,000 trials) | CW2a |
| C11 | 4 clones against 5 droids (4 B1 + 1 B2), plaza and alley | 45 to 55% each, within 15 points (1,000 trials) | CW2b |
| C12 | Droid exposed seconds after a hit | 1.5 to 2 times a clone's | CW2b |
| C13 | Clone bots' kills to deaths, any 5-minute window | at most 3:1 | CW2b |
| C14 | Long-range farming: probe shooter at 60 to 80 m against a droid squad | the squad returns fire within 3 s of its first hit (median); the probe's kills to deaths over 2 minutes at most 3:1 | CW2b |
| C15 | Volleys: probe standing in the open at 30 m against 5 B1s | the tell shows at least 0.4 s before the first shot; median time from the first volley hit to the probe's death at least 0.6 s | CW2b |
| C16 | Circle-strafing: probe circling a lone B2 at 3 m, 7 m/s | the probe wins at most 75% | CW2b |
| C17 | Revives, repair HP, B2 median lifetime per match | report | T3, CW2a |
| C18 | Median match length | report; trend toward 9 to 12 min after T3 and CW2; never by tickets | all |
| C19 | AI cost per tick, p99 | ≤ 4.5 ms with 54 bots; ≤ 5 ms at the largest elite headcount with the bonus | CW2b |
| C20 | Omniscience audit; determinism | as R1 (G19, G20) | all |
| C21 | Hitbox fit (5.3) | in the `soldier` install tests, Clone Wars classes | CW1a |
| C22 | R1 gates G1 to G22 on clones | still pass on `tat2c_con` | CW1b |
| C23 | GCW era | its tests and `tat2g_con.ron` baseline still pass | all |

### 12.2 Tuning order

The settings are coupled, so they are tuned one at a time, in this order,
each with its own blessed run before the next:

1. Headcount ratio (the sweep, C1).
2. The B1 aim overlay (cone, bloom, bursts; C5, C9).
3. Ticket weights (B1 0.5 as decided in D3, checked by C7) and wave intervals (C7, C8).
4. The player bonus per level (C2).

CW1b's balance ran the aim levers before the headcount: no headcount
reached C1's guard while the clones aimed at B1 heads and the E-5 hit
like a rifle (CIS 24 gave 20%), so it went clone aim on B1s, then the B1
aim overlay held by C9, then the headcount sweep (11.2, "CW1b status",
Balance).

### 12.3 Play-test checklist

- Does a clone feel like the same crisp rifle you liked in T2, now tuned for
  taps? Does a B1 head pop on one shot?
- Do B1s feel dangerous in a group and weak alone? Do you ever feel farmed
  by a droid you could not see? Can you farm them from far away?
- Is the B2 a squad problem, not a sponge? Does flanking it feel worth it?
- Can you tell clone, B1, B1 engineer and B2 apart at a glance, at 15, 40
  and 80 m?
- Do red bolts always read as enemy fire? Do you see a volley coming?
- Does the droid line advance read as droids, not as dumb bots?
- Does killing the engineer or the B2 feel like a turning point?
- Does the match feel longer and closer than the GCW one, without tickets
  dragging it out?
- Does the GCW era still play as it did with `--era gcw`?

---

## 13. Open questions (defaults in bold)

**Decided 2026-11-04 by the user:**
- Q1: hitboxes follow each model, with fairness measured in outcomes.
- Q2: the B2 takes 4 DC-15A torso hits (265 HP).
- Q3: **a B1 death costs half a ticket**, a B2 death costs 1, a clone death costs 1. This replaces the 1.0 default in D3; the weights are `ticket_cost` on the class blocks.
- Q6: droids **resist** suppression at half strength; they are not immune. The class blocks' `suppression` 0.5 scales the suppression that reaches a droid, and so the aim error it causes, by half.

Questions 4, 5, 7 and 8 keep their defaults until the user says otherwise.

1. **(D1) Hitboxes follow each model** at the same ratio, with fairness
   measured in outcomes? Or keep the literal old rule: clone-shaped
   hitboxes on every body (you would hit air around a B1)?
2. **(D2) The B2 takes 4 DC-15A torso hits** (265 HP)? Or keep your 2 to 3
   rule for it too (190 HP, 3 torso hits)?
3. **(D3) Decided: a B1 death costs half a ticket**, a B2 or a clone death
   1 (Q3 above). The question as first asked was: every death costs 1
   ticket, or B1 deaths cost half a ticket to pay for their numbers?
4. **(D4) The B2 has the same moving penalty as everyone.** Or may it fire
   while walking without one, as moving cover?
5. **Extra droids when you play, one value per difficulty, set from the
   probe runs?** Or keep the headcount fixed and let bot skill alone set
   the difficulty?
6. **Decided: droids resist suppression at half strength** (Q6 above).
   The question as first asked was: immune, paid for by staying exposed
   and slow notice, or only resistant (half the aim error)?
7. **The CIS and GCW campaigns in Galactic Conquest auto-resolve their
   battles** for now, since you always play the Republic? Or should you
   play the Empire's side there, as in the GCW era?
8. **Player squad orders (Republic Commando style) come with S3**, not with
   CW2?

---

## Review notes

A critic reviewed the draft. Every required change was applied, with these
choices and limits:

- **Kill-threshold margins (item 14), applied in a narrower form.** A
  search over every mix of up to five head, torso and limb hits found no
  B2 health that needs 4 torso hits and clears 5% on every mix. The rule
  (section 3) covers torso-only, head-only, and torso with one head or limb
  hit, at 0 m and beyond the falloff end. To pass it, the B2's `taken` head
  went from 0.6 to 0.5 and its health from 300 to 265, the E-5 head from
  1.5 to 1.35, and the B2's own head bonus from 1.25 to 1.0 with limb 0.65.
- **B2 moving penalty (item 1):** instead of asking you to approve an
  exemption, the spec keeps your rule and asks whether you want one.
- **Explosives (item 2):** removed as a B2 counter rather than adding a
  clone thermal detonator now; grenades stay in S3. `taken.explosive` is
  reserved.
- **CW1 numbers (item 7):** 24 against 30 from the start, rather than
  interim B1 values.
- **Lab noise (item 11):** a 35 to 65% guard at 40 seeds rather than 100
  seeds a day; 400-seed runs on normal only, with a 200-seed fallback if
  the measured budget does not fit a night.
- **Animation roles (item 15):** the B1 bank has no crouch clip. Droids
  stop crouching if the human fallback fails its screenshot check, rather
  than gating a crouch hitbox on a clip that does not exist.
- **Hitbox gates for the GCW (item 19):** they apply to the Clone Wars
  classes only, so the `tat2g_con` baseline does not move.
- **CW2b clone work (item 23):** flanking and target priority stay in CW2b
  with the droid doctrine (they are its counters); bounding moved to T7.
