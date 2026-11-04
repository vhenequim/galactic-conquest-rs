# Brainstorm: a more tactical Battlefront that keeps sharp gunplay

> **Status (2026-11-04):** T1 "crisp blasters" and T2 "lethal and fair" are
> built, with the decisions of section 8, and reviewed. The measured results
> (before and after, every difficulty) are in `docs/roadmap.md`, "S2.5
> Tactical pass", and the details in `docs/design/s2-bots.md`, sections 13
> and 13.1. Open: the factions are balanced on easy (Empire 55%), at the
> band's edge on normal (60% over 40 seeds) and not on hard and elite (85%
> and 95%), which needs a gunplay decision. T3 (downed and revive) is next. The text below is the proposal
> as it was written.

*Written after your S2 play-test. Everything here is a proposal, and no code has been changed. Where this document describes our code, the claim was checked against the repo. Numbers marked "estimate" still have to be measured in the headless lab (`battle-lab`). Numbers that come from a lab run not yet written into `docs/` are marked "(unrecorded run)".*

---

## 1. What we heard from your play-test

- You liked it overall, and you think the gunplay has potential.
- **The blasters spread too much, even on the first shots.** You want something between Wardogs and CS:GO: shooting that rewards skill and that you can read, not dice rolls.
- **Make it more tactical without losing good gunplay.**
- **Lean with Q/E, and add prone (lying down).**
- **Smarter bots.** They should stay near walls and cover, cross open ground carefully, and not show more of themselves than they need to.
- **Faster kills, then a downed state.** When you "die", you lie unconscious until a teammate picks you up, and medics do it faster. This is the start of real classes.
- **Faction balance like CS2's AK and M4.** Stormtroopers land hits a bit more easily, and Rebels get more headshots.
- And: *what else could we add?*

---

## 2. Gunplay

### 2.1 Why the blasters spread too much today

The numbers live in `crates/battle/assets/tuning.ron`. The spread code is `WeaponState::spread()` in `crates/battle-sim/src/weapon.rs`. Spread is a cone of fire: its size is a half-angle in degrees, and every bolt lands somewhere inside it. **Bots fire through this same code** (`brain.rs` builds a `WeaponInput` with the bot's real speed, crouch and airborne state), so every change below affects them too, not just you.

1. **The second shot falls off a cliff.** Your first shot is accurate only if you waited `first_shot_time` (0.3 s) since the last one. Both rifles fire faster than that: the E-11 every 0.167 s and the A280 every 0.2 s. So shot 2 of any burst gets the full base spread plus bloom (bloom is the extra spread each shot adds):
   - Hip fire goes from 0.27° to **1.25°** (4.6 times wider).
   - Aiming down sights (ADS) goes from 0.015° to 0.19°.
   - The hip crosshair jumps from about 4 px to about 21 px. That is the "it sprays from the start" feeling.
2. **Bloom never recovers during a burst.** `bloom_recover_delay` (0.2 s) is longer than the E-11's time between shots, and equal to the A280's. So raw bloom grows by 0.35° every shot, up to 2.5°. In ADS bloom is scaled by `ads_bloom_scale` 0.4, so the ADS cone grows 0.14° per shot, up to about 1.05°. At 40 m, standing still with perfect recoil control, and treating the torso as a 0.2 m circle, the chance of hitting the torso by shot number is about 100, 100, 75, 37, 22, 15, 10 and 8%.
3. **Bolts are spread evenly over the cone.** `sample_cone` uses `u.sqrt()`, which is uniform over the disc, so half of all bolts land in the outer 29% of the cone's radius. CS-style sampling bunches them toward the centre.
4. **Moving costs less than firing.** The moving penalty (`hip_move` 1.2) grows evenly from zero speed. A full run adds only 1.2° on top of the 0.9° base. There is no "stop and you're accurate" moment, so stopping before you shoot (counter-strafing: tapping the opposite key to stop dead) gains you nothing. Crouching only scales spread by 0.8. For bots the larger factor is their own aim error (normal `sigma_floor` 0.7°), which probably explains why crouching makes no measured difference to their hit rate.
5. **What you see doesn't match where the bolts go.** In ADS the crosshair fades out (`hud.rs`, around line 281: it is fully gone at 62% ADS), so you can't see the bloom growing. The rifle model's kick (2.2°, scaled by `1 − 0.5·ADS` in `camera.rs`, around line 369) moves the sight more than the real recoil moves the bolts. Misses look random. *This last point is a hypothesis from reading the code and needs a check in play.*
6. **At range, misses come from travel time as much as from spread.** A 600 m/s bolt takes 0.067 s to reach 40 m. In that time a strafing soldier (5.25 m/s) moves 0.35 m, which is more than the torso's half-width. At 80 m the drift is 0.7 m. If you aim at the centre of a strafing target, these misses look exactly like spread.
7. **Kills take a long time, so spread gets many chances to hurt you.** On paper it takes 7 E-11 body hits (or 6 A280 hits) to take 400 HP, about 1.0 s. In the lab (unrecorded run), the median time from the first hit to death is about 5.1 s for the Empire and 4.5 s for the Rebels. Bots hit 16 to 20% of their shots (`docs/roadmap.md`: 20.1% and 15.8% on normal). Health regenerates at 40 HP/s, starting 6 s after the last hit and going all the way to full, so anyone who breaks contact resets. You have to land a lot of bolts, so every miss is felt.

### 2.2 What the best shooters do (short version)

- **CS2:** the first bullet goes where you aim when you stand still. Moving is the big penalty: the AK is about 27 times less accurate moving than standing. Spray patterns are fixed and learnable. Tap at long range, burst at mid range, spray up close.
- **Battlefield V (DICE):** DICE turned hidden spread into visible recoil, so you can see when you lose control. The first shots matter most. Time to kill (TTK) is roughly 0.2 to 0.4 s.
- **Insurgency: Sandstorm:** one or two shots kill, so position is everything.
- **Wardogs** (as our research found it: by BULKHEAD, published by Team17, in Steam Early Access since September 2026). It is a large tactical shooter, "balanced for gameplay rather than simulation". Reviewers say kills are fast, recoil control matters, blind spraying rarely works, and hit feedback is excellent. Dying is expensive: you lose your bought gear and respawn far away, so **waiting for a revive is often the right call**. We found no published recoil or TTK numbers. **What Wardogs gives us is the structure, not the numbers:** lethal guns you can read, plus a real cost to dying. That combination makes position and revives matter.

The shared principles:
- The first shot is reliable.
- Visible recoil beats hidden dice rolls.
- Movement is the main penalty.
- Kills are fast enough that position wins.
- Hits are clearly confirmed.

### 2.3 The proposed model: "tap reliable, spray harder, stop to shoot"

**Code changes (small):**
- `sample_cone`: change `u.sqrt()` to `u`, so bolts bunch toward the centre. The median bolt then lands at half the cone's radius instead of 71%. The HUD crosshair stays at the cone's edge, which is an honest worst case. The weapon tests that assume uniform sampling have to change.
- `spread()`: no moving penalty below 25% of run speed, then a linear ramp up to full at run speed. Stopping becomes a skill.
- `camera.rs`: change `(1 − 0.5·ads)` to `(1 − 0.85·ads)`, so in ADS the sight moves about as much as the real recoil.
- A **per-faction weapon block** in tuning (spread, recoil, damage zones and falloff), applied *after* `apply_unit`. Today `apply_unit` (`classes.rs`) copies the original data's rate, clip, reload, damage per hit and health, plus run and strafe speed, jump height and eye heights. It copies no spread or recoil, so both rifles share the same spread and recoil. Also, with `map.unit_stats: true`, the original data **overwrites** `damage.base` and `health` on Mos Eisley. Any lethality change needs this override, or it will be silently ignored. Zone multipliers already come from the *shooter's* class (`sim.rs` calls `damage(&classes[shooter_class].damage, …)`), so a per-rifle head multiplier works without further changes.
- **Bot trigger logic:** the bots' pause between bursts is computed from `bloom_recover_delay` and `bloom / bloom_recover_rate` (`brain.rs`). Changing those numbers changes bot fire rhythm, so T1 must re-run the bot accuracy bands.

**Proposed numbers** (current → proposed; `ads_bloom_scale` stays 0.4):

| Setting | Now (both rifles) | E-11 (steady) | A280 (hard-hitting) |
|---|---|---|---|
| Hip / ADS base spread | 0.9° / 0.05° | 0.45° / 0.02° | same |
| First-shot scale / window | 0.3 / 0.3 s | 0.8 / 0.25 s (a small step, because the base is small) | same |
| Bloom per shot / max | 0.35° / 2.5° | 0.22° / 1.6° | 0.40° / 2.0° |
| Bloom recovery delay / rate | 0.2 s / 5°/s | 0.12 s / 3°/s (recovers between shots) | same |
| Moving penalty, hip / ADS | 1.2 / 0.35, from zero speed | **moderate: 2.5 / 0.8**, none below 25% of run speed (strong, CS-like: 3.0 / 1.2; see decision 2) | same |
| In the air, hip / ADS | 3.0 / 1.5 | 5.0 / 3.0 | same |
| Crouch, spread / recoil | 0.8 / 0.85 | 0.75 / 0.8 | same |
| Prone (new), spread / recoil | n/a | 0.6 / 0.7 | same |
| Recoil climb, first / later shots | 0.55 / 0.25 (8 shots) | 0.38 / 0.18 (6) | 0.70 / 0.30 (5) |
| Recoil sideways / drift | 0.28 / 0.04 | 0.18 / 0.02 | 0.30 / −0.05 |
| Rifle-model kick / camera punch | 2.2° / 0.3° | 1.0° / 0.12° | same |
| Health (all classes) | 400 (rifleman) | **×0.6 → 240** | same |
| Health regeneration | to full, from 6 s after the last hit | unchanged until a health source exists (T6), then **only up to 50%**, from 5 s | same |
| Head multiplier | ×2.0 | ×2.0 | **×2.5** |
| Limb multiplier | ×0.75 | ×0.75 | ×0.75 |
| Damage falloff | none | from 40 m, down to ×0.8 at 80 m | none |
| Bolt speed | 600 m/s | 600 m/s (try 750 to 900 if strafing misses still read as spread) | same |

Why the hip base is 0.45° and not lower: at 0.30° a standing hip shot hits as well as ADS out to about 25 m, and ADS stops mattering. At 0.45°, ADS is clearly better beyond about 20 m.

What this feels like (cone half-angle per shot, standing, ADS):
- **E-11:** 0.016, 0.05, 0.08, 0.12 … about 0.30° by shot 10, settling near 0.6° in a long spray. Hold the recoil, and the first ten or so shots almost all hit a torso at 40 m. From the hip at 20 m, the first 2 or 3 shots almost always hit.
- **A280:** 0.016, 0.08, 0.15, 0.21, 0.27, 0.34 … about 0.59° by shot 10, settling near 0.72°. Together with its heavier climb, a spray at 40 m falls off after about shot 5, so this rifle wants taps.
- **Stopping now matters.** Our Source-style friction (`friction` 8, `stop_speed` 3) means that letting go of the keys at full run takes about 0.16 s to drop under 25% speed. Tapping the opposite key takes about 0.045 s.
- **Moving, with the moderate setting:** ADS strafing (45% of run speed) adds 0.21°. ADS walking forward (60%) adds 0.37°. A full hip run adds 2.5°. Today those values are 0.16°, 0.21° and 1.2°.
- **Bots:** within 12 m bots never stop to shoot. Beyond 12 m they stop with a chance of 0.3, 0.6, 0.85 or 1.0 from easy to elite (`counter_strafe`). The new moving penalty therefore makes close-range bot fights noticeably less accurate. That has to be measured and re-tuned in T1, not assumed.

**Why scale health instead of raising damage?** One number (0.6) makes every class more lethal and keeps the original ratios between classes. The other classes' original health values (rocketeer, sniper, the specials) still have to be read with `gctool odf` before we quote them. Kill checks use `health <= 0` (`sim.rs`), so exact sums such as 4 × 60 = 240 do kill.

### 2.4 Time to kill

The table assumes every hit lands. Time is counted from the first hit, so it equals (hits − 1) divided by the fire rate.

| Rifle | Range | Body | Head | How it plays |
|---|---|---|---|---|
| **Now**, E-11 vs 400 HP | any | 7 hits, 1.00 s | 4 hits, 0.50 s | lab median about 5.1 s (unrecorded run) |
| **Now**, A280 vs 400 HP | any | 6 hits, 1.00 s | 3 hits, 0.40 s | lab median about 4.5 s (unrecorded run) |
| E-11 vs 240 HP | up to 40 m | **4 hits, 0.50 s** | 2 hits, 0.17 s | spray wins |
| E-11 vs 240 HP | beyond 40 m (falloff) | 5 hits, 0.67 s | 3 hits, 0.33 s | any falloff at all adds a hit, so 40 m is a hard step |
| A280 vs 240 HP | any range | **4 hits, 0.60 s** | **head plus any other hit: 2 hits, 0.20 s** | slower on bodies, deadly to the head |
| A280, mid range, tapping | 40 m | 4 hits, about 0.8 to 1.0 s | head plus any hit | the spray drifts after shot 5; tap the head |
| Limbs only, 240 HP | up to 40 m | E-11 6 hits (0.83 s), A280 5 hits (0.80 s) | | |

Notes:
- Head plus a limb for the A280 is 187.5 + 56.25 = 243.75, which is only just over 240. Any later change to limb damage or health breaks the rule, so a test should pin it.
- Two E-11 head hits are exactly 240. Any falloff breaks that, which is intended.
- The original data has an undecoded per-ordnance value that is 40 on the Imperial rifle and 50 on the Rebel rifle (`out/s0-report.txt`). It may be a falloff distance. If decoding confirms it, take the E-11's falloff start from it.

This sits between Battlefield and CS: lethal enough that position wins, and still long enough to react to.

### 2.5 The Empire/Rebel counter-balance (your AK/M4 idea)

- **E-11 = the M4.** Faster, steadier, lands more bolts, and wins sprays up close. It loses a little beyond 40 m. Its rule: *fastest body kill*.
- **A280 = the AK (or Valorant's Vandal).** Kicks harder, but *a headshot plus any other hit kills*, at every range. Its rule: *the head is deadly*.
- **Where today's difference comes from.** The hitbox capsules follow the models (95% of each part's vertices inside). The stormtrooper's helmet is therefore a 0.21 m sphere, against 0.15 m for the rebel's head, and the rebel's chest capsule also covers his backpack. With the same AI, that is why the Empire hits 20% of its shots against 16% for the Rebels, and why Rebels land 14.5% headshots against 6.7%. The helmet *is* visibly bigger, so that part can be read on screen. The backpack counting as chest cannot be seen, and it is the less fair of the two.
- **What changes if the hitboxes are made equal.** A head multiplier changes how much a headshot is worth, not how often heads get hit. Bots on normal aim at the head only 5% of the time (`head_chance` 0, 0.05, 0.15, 0.30 from easy to elite). With equal hitboxes, the Rebels' higher headshot share would mostly disappear unless A280 bots aim at heads more often. That is a fair lever, because it is a choice of aim point and not information the bot shouldn't have.
- **Recommendation** (decision 4): drop the backpack from the chest capsule, and make the heads equal (about 0.16 m) or shrink the helmet only partway. The weapons then carry the difference on purpose. Lab targets: each side wins 45 to 55% of matches, Empire accuracy about 3 to 4 points higher, and a Rebel headshot share about 1.6 to 2 times higher, which will need a higher `head_chance` for A280 bots.
- **Make it readable:** one line per rifle on the class card. The headshot marker, the headshot ding and "HEADSHOT" in the kill feed already exist (`hud.rs`, `audio.rs`, `screens.rs`).

### 2.6 Hit feedback (part of "good gunplay")

- **Already in:** separate body, head and kill hit markers; a headshot ding and kill sound; "HEADSHOT" in the kill feed; bolts that whiz past; a soft hurt vignette.
- **New:** a distinct "downed" confirmation (section 5), separate from "killed".
- **New:** a small view flinch when you are hit: 0.5 to 0.8°, gone within 0.15 s.
- **New: suppression on you.** Bolts passing within about 1.5 m add vignette, a little sway and muffled sound, with no hidden spread. `MatchEvent::NearMiss` already reaches the client. It fires within 2.5 m of the head (`NEAR_MISS_RADIUS`) and carries the distance, so the client can filter it. Bots already model suppression.
- **Bot rifle rules:** E-11 bots fire bursts of 4 to 6 beyond 25 m. A280 bots tap 1 or 2 shots and aim at the head more often. Both stop before shooting more often. Bot accuracy comes from their aim error *and* the weapon cone, and the new moving penalty makes the cone matter more for them. Bot accuracy therefore gets its own lab tuning after T1 and again after T2.

---

## 3. Tactical movement: lean and prone

Q, E and Z are free today. Ctrl or C is crouch, Shift is sprint, Alt is walk (`crates/battle/src/player.rs`). F and G are used only while spectating (follow next soldier, free camera) in `camera.rs`. Middle mouse is free.

### 3.1 Lean (Q/E), size M

- **Hold** by default, with a toggle option. Pressing both keys cancels it. Sprint, slide, mantle, jumping and prone also cancel it.
- **Shape:** the upper body tilts around the hips. At full lean the eye moves **0.40 m sideways** standing (0.35 m crouched) and drops about 0.10 m. The camera rolls about 9°, a third of the body's tilt. Full lean takes **0.20 s**.
- **While leaning:** you can move at walking speed (3.2 m/s) and aim down sights.
- **Gunplay:** a steady lean costs nothing except recoil ×1.1. Lean spam (wiggling left and right) is treated as movement in the spread model, and switching sides within 0.5 s adds one shot's worth of bloom.
- **The golden rule (from Rainbow Six Siege):** *you can never see without being seen.* The eye, the point the bolts leave from, and the head hitbox must move together. Siege had to move its lean camera to the centre of the head to fix this. Our hitboxes are fitted to the animated skeleton, so the lean has to be a spine bend in the *simulation's* animator pose, not only in the camera. A test will check that the eye stays within 5 cm of the head hitbox at any lean.
- **Walls:** before leaning, a short sweep limits the lean to the free space, so you can't lean your head through a wall.
- **Fix first:** today the eye and the head hitbox move at different speeds when you crouch or stand. The eye eases with a 0.06 s time constant (`eye_smooth_time`, about 95% of the way after 0.18 s). The animator blends the body linearly over 0.25 s (`crouch_w` in `soldier/src/animator.rs`). Popping up from low cover, you see about 0.1 s before your head can be hit. That is small, but it is the same problem, and lean would make it bigger.

### 3.2 Prone (Z), size L to XL

- The original data parses prone values: eye height 0.5 m, prone speed factors 0.3 forward and 0.2 sideways (2.1 and 1.4 m/s for a rifleman), and `AimFactorProne` 160. These may be the parser's defaults rather than per-class values, and what the aim factors scale is not known. **There are no prone or lean animations** in the original rifle bank. That makes prone the biggest job in this document.
- **Transitions** can't be cancelled, and the rifle is lowered during them: stand to prone 0.8 s, crouch to prone 0.6 s, prone to crouch 0.7 s, prone to stand 1.0 s. After any transition you can't change stance again for 0.5 s (Hell Let Loose's fix for "dolphin diving").
- **Crawl** at 1.2 m/s forward and 0.8 m/s sideways, slower than the original data on purpose. You can't fire while crawling.
- **Gunplay when still:** spread ×0.6, recoil ×0.7. Prone wins at long range and loses up close, because it is slow to get in and out of.
- **Body:** the controller is a vertical capsule today. Prone needs a lying collision shape, turning limited by walls, and no prone on slopes over 25° (you drop to crouch, like PUBG). Bots would also need prone-aware navigation. This is why prone is L to XL rather than L.
- **Animation:** play the existing "get up from face-down" clip backwards to go prone, and forwards to get up. Aim comes from procedural spine bending. The same lying pose and hitboxes can be reused for **downed** soldiers (section 5).
- **Sprint-dive into prone:** possible (0.6 s, no firing for 0.8 s after landing), but I suggest leaving it out at first.

### 3.3 Stamina (small, from the original data)

The original data has a stamina bar for sprinting and rolling: 120 points, sprinting drains 20/s (about 6 s), sprinting needs 20 points to start, and it restores 10/s while moving and 15/s standing still. Jumps cost nothing in the original; rolls cost 25. I suggest about 10 s of sprint (a drain of 12/s), since our 28 v 28 map is bigger. I also suggest a new cost of 10 for jumps and mantles. Below 25% stamina, spread is ×1.25 and aiming in takes longer. This makes "do I sprint across this street?" a real choice for players and bots.

### 3.4 How this ties to bots

- **Bots lean instead of stepping out.** Today a peeking bot steps its whole body 0.7, 1.0 or 1.3 m sideways (`PEEK_OFFSETS` in `battle-nav/src/cover.rs`). A lean shows only head and shoulder.
- **How perception scores a lean today.** Perception checks the chest first, and **a clear chest counts as fully visible**. Only when the chest is blocked does it count the head and pelvis as a third each (`perception/mod.rs`). A lean that hides the chest point therefore reads as one-third visible and takes about three times longer to notice. That is "not exposing too much". But it also switches off the close-range rule, which needs an enemy at least half visible within 15 m.
- **Watch out:** humans leaning against bots get the same advantage, and up close it could become an exploit. Proposal: add a shoulder point to the visibility test, and give a lower limit on notice time within 15 m for any visible head.
- **What already balances this:** for 2 s after a hit or near miss, bots notice enemies near the direction it came from three times faster. Nothing else gives bots an expected angle today. "Pre-aimed angles" come only with corner slicing (B7).
- **Bots go prone rarely:** only when holding far from the enemy (35 m or more) behind low cover, or when heavily suppressed with no cover nearby, and never with a known enemy within 15 to 20 m. Otherwise the risk is 56 bots lying down and the pace dying.

---

## 4. Tactical bots

### 4.1 What's wrong today (checked in code)

- **Careful paths only near fresh contacts.** A path avoids exposed ground only when the bot knows a threat (up to 4 contacts under 8 s old) within 60 m of *either end* of the path (`TACTICAL_RANGE`, `brain.rs`). Otherwise bots take the shortest route. Easy bots never do it (`exposure_weight` is 0 on easy, 1.5 on normal, 3 on hard and elite).
- **Path smoothing may undo the care.** The string-pulling in `battle-nav/src/search.rs` straightens paths up to 60 m (`MAX_PULL`) and checks only walkability, not cost. A path that skirts a plaza could be pulled straight back across it. *(Found by reading the code, not yet tested.)*
- **Corners at full speed.** Bots follow a point 2 m ahead on the path (`CARROT`), on a grid that keeps them about a body radius off walls, at run or sprint speed.
- **Single file.** Squad slots sit behind the leader at (−3, −4), (3, −4), (0, −6.5) and (−5, −7) m (`squad.rs`), but each follower finds its own path, and the paths overlap. Killzone 2's testers called this "ant-like". The lab also measures squads spread over 30 m.
- **The "advance" is blind.** `AdvanceCover` swaps halves every 4 s on a timer, and each mover's goal is a straight step of up to 12 m toward the objective, with no cover check (`squad.rs`).

### 4.2 Proposals (from Killzone, F.E.A.R., The Last of Us, Days Gone and military doctrine)

Every rule below uses only what the team knows: perceived contacts, callouts, public post state and static map geometry. None of it uses true enemy positions.

| # | Idea | What bots do | Size |
|---|---|---|---|
| B1 | **Smoothing that respects cost** | Straighten a path only when that doesn't make it more exposed. Without this, every other fix is partly undone. | S |
| B2 | **Sight table** | Precompute, per 2 m tile and 16 directions, how far you can see (Killzone's trick), plus the distance to the nearest wall. Mos Eisley's play area is about 310 × 242 m, so that is about 0.3 MB per floor and stance at one byte per direction. It is built once with the nav cache. It *approximates* exposure without rays, but is weaker on roofs and multiple floors, so keep the 400-ray budget per search as a fallback. | M |
| B3 | **Always-on exposure cost and wall hugging** | Paths avoid ground seen by known or likely enemies, using team knowledge only: seen contacts, enemy-held posts, and where friends died. In alert areas, open ground far from walls costs extra, so bots keep to the edges. Expect paths 5 to 15% longer. Decide whether easy bots get a small weight or stay at 0. | M |
| B4 | **Formation rewrite** | Followers trace the leader's route, offset into lanes, instead of finding their own paths. A wedge in the open (±4 m sideways, 5 and 10 m deep) and a staggered file in alleys (5 m apart). The leader slows down when the squad lags and regroups on the move. Inside a post, each member gets a lane across the enemy direction. | L |
| B5 | **Safe / Alert / Combat** | Safe (far from known or likely enemies): sprint, shortest paths. Alert (near enemy-held or contested posts, or recent contacts): no sprint, weapon ready, careful paths, formation. Combat: today's cover cycle. Being careful only where it matters keeps the pace. | S–M |
| B6 | **Watch sectors** | In Alert, the leader looks ahead, member 2 left, member 3 right, and member 4 sometimes behind. Each picks the longest sight line on its side (from B2). | S |
| B7 | **Corner slicing** | 6 m before a blind corner: walk, aim, swing wide to 2 to 2.5 m from the corner, and aim where an enemy would first appear (geometry only). A 90° slice takes about 1.2 to 1.5 s. One member stacks behind. At most once per 10 s, and skipped when our post is being drained. | M |
| B8 | **Careful crossings with overwatch** | Before an open street: stop at the last cover, two members watch the open sides, one watches the rear. Cross one at a time, sprinting, with a random 0.8 to 1.5 s gap. Each crosser then guards the far side. On contact, switch to Combat and suppress. | M–L |
| B9 | **Bounding overwatch** (replaces the 4 s timer) | Pairs: one runs 6 to 15 m to real cover ahead while the other covers, then they swap when the mover arrives. Never both moving at once. | M |
| B10 | **Roles** (from The Last of Us) | At least one member is shooting whenever anyone can, and movers move only while someone shoots. At most 1 flanker per squad and 2 per team (today a squad of 4 sends 2 flankers). | S |
| B11 | **Callouts** | "Moving!", "Covering!", "Crossing!", "Contact left!" as text, later voice. F.E.A.R.'s lesson: teamwork the player can't see doesn't count. | S–M |
| B12 | **Lean and prone use** | See section 3.4. | M |

Two rules apply across all of these. **Randomise** gaps and orders, so the bots don't look robotic. Add **hysteresis**: switch spots only if the new one is 15% better, so bots don't flip back and forth.

A crossing in numbers (estimate), for a 10 m street:
- **One sprinter** is visible for about 1.2 s. After a normal bot's notice and reaction time, that leaves an enemy about 0.4 s to fire.
- **Today's 4-man column at run speed**, about 4 m apart, is visible for about 3.1 s, with 2 or 3 bots in sight at once. That leaves an enemy about 2.4 s to fire.

### 4.3 How we measure it in the headless lab

New `battle-lab` metrics, sampled at 2 Hz:

| Behaviour | Metric | Target |
|---|---|---|
| Formation | squad spread, median / 90th percentile | 8–14 m / under 25 m (today 30 m or more) |
| Formation | share of time in single file | under 30% |
| Wall hugging, careful paths | exposed metres per minute of travel | 30% lower or better, with captures at least 90% of today |
| Crossings | most members visible at once | at most 1 in at least 80% of crossings |
| Corners | deaths within 3 s of rounding a corner | 25% lower |
| Corners | first enemy within 10° of the pre-aim | at least 40% |
| Watch sectors | which side noticed first | Alert squads first in at least 55% |
| Cost | AI time per tick (99th percentile), path searches per second | stays near today's 4 ms |
| Pace | median match length, captures | see section 5 |

Also needed:
- **Per-team feature flags:** new AI against old AI, 20 seeds each way, so the map's own imbalance cancels out.
- **Fixed scenario tests** on the test arena: a 12 m street, an L-corner, a plaza.
- **Fairness checks:** bots may use only team or public knowledge. The omniscience audit must accept a correct pre-aim that comes from the sight table (geometry), and must still flag one that comes from a true enemy position.

---

## 5. Lethality and the downed/revive loop

### 5.1 The rules

| Rule | Proposal |
|---|---|
| Going down | Health reaches 0 → you are **downed**, not dead. |
| Dying outright | A third down in one life, explosive overkill, being finished off, or bleeding out. |
| Bleed-out | **25 s** on the first down, **12 s** on the second. Bleeding pauses while someone is reviving you. |
| Downed health | 100 HP that enemies can shoot to "confirm" (2 rifle hits). Spending bolts on a downed enemy instead of a live one is a real choice. |
| Revive by anyone | Hold the interact key **5 s** within 1.5 m. You get up crouched at **25% health**. |
| Revive by a medic | **2 s**, back to **full health** (BF V, Hell Let Loose and BF2042 all use about 2 s). |
| While reviving | The reviver can't fire. Moving away or firing cancels the revive. The revived soldier needs 0.4 s to get up before shooting. |
| Respawn wait | Today it is 5 s from death (`conquest.respawn_wait`). Proposal: it runs from the moment you go down, so giving up never costs extra time. Note the trade-off: with only 5 s, almost every human will give up at once, and waiting for a revive only saves a ticket and your position. Wardogs makes waiting worthwhile by making death expensive. See decision 8. |
| Downed player | Low camera over the body, desaturated colour, heartbeat, a timer bar. **Press F to call for bacta** (the original game's "need medic" voice line), and your team sees a marker. Shows "medic en route, 14 m". Hold Space for 1 s to give up. |
| Tickets | **Lost only on a real death**, never on a down. Revives therefore make matches longer directly. |
| Regeneration | Today it starts 6 s after the last hit at 40 HP/s and goes to full (up to 6 more seconds at 240 HP). Proposal: only up to 50%, so medics and health packs matter, **but only once health packs or medics exist (T6)**. Before that, a 50% cap with 4-hit kills would leave most survivors two hits from a down. |
| Body | Today death clears the hitboxes (`Match::kill`). A downed soldier keeps lying hitboxes: the death clip held on its last frame, or the prone pose (shared with prone). Bodies don't block movement. |
| Information | Enemies learn that someone is downed only by seeing it, or because their own shot downed them (the shooter's `Damaged` event). Perception drops contacts the public roster shows *dead*. A downed soldier must not show up as dead or as downed on any public channel, or bots would learn it for free. |

**Key clash:** lean takes E, so revive and interact go on **F** (hold), and spotting goes on middle mouse. F's current job (follow the next soldier) only applies while spectating, so it doesn't clash.

### 5.2 Bot behaviour

- **New goal "Revive"**, with a squad routine: one member suppresses, the medic goes in. This is modelled on our existing `GetToCover`.
- **Who tries:** a downed friend within 30 m by path (45 m for medics), and only if the bot can get there and finish before the bleed-out ends.
- **Utility:** medics weigh revives more. Priority runs human > squad leader > squadmate > others; Left 4 Dead's survivor bots favour humans for the same reason. The score drops with danger (how many *known* recent contacts have a line to the body) and with distance.
- **On the way:** a careful path, crouching for the last 3 m. Abort if hit hard, or if a newly *perceived* enemy appears within 20 m.
- **One claim per body,** so five bots don't run to the same body.
- **Difficulty:** revive chance 0.3 / 0.6 / 0.8 / 0.9, and maximum accepted danger 0.8 / 0.5 / 0.35 / 0.25, from easy to elite.
- **Downed bots** give up when their respawn is ready if nobody has claimed them.
- **Finishing enemies:** bots shoot downed enemies only when no live enemy is visible.
- **Lab metrics:** revives per match, success rate, reviver deaths per attempt (target under 25%), time spent downed.

**Important for ordering:** 55 of the 56 soldiers are bots. Without bot revivers, you would be the only person who ever revives anyone. So a **basic bot revive** ships with the downed state (T3): the nearest free squadmate, a careful path, one claim per body. The cover-revive routine and the medic come later (T6).

### 5.3 The first classes it leads to

The original Mos Eisley mission has 9 to 25 riflemen and 1 to 4 each of rocketeer, sniper, engineer, officer and special (dark trooper or Wookiee).

| Class | Role | Notes |
|---|---|---|
| **Rifleman** | the backbone | Slow 5 s revive only. Reserve ammo 300 → 200 (300 is our choice, not original data). |
| **Engineer → medic/support (first)** | 2 s full revive | In the original game the engineer carries a health and ammo dispenser (check the count and stats with `gctool odf`), so this is the natural medic. Keeps the shotgun. |
| Officer | squad leader | The original buffs, plus a squad rally point to spawn on (at least 30 m from known enemies, switched off while an enemy is within 15 m). |
| Sniper | long range | Health and rifle damage from the original data ×0.6 (read first). Tune body damage so it stays "one to the head, two to the body". With the downed state, "one to the head" means one *down*. |
| Rocketeer | anti-armour later | Splash damage against cover for now. Health from the original data ×0.6. |

Per squad of 4: one engineer, one sniper or rocketeer, and an optional officer as leader. The bot commander picks the squad mix.

### 5.4 Effect on tickets and match length (estimates)

- Today: median 6.3 min on normal (40 matches, `docs/roadmap.md`). An elite match runs under 5 min with about 200 deaths. On normal that is roughly 15 deaths per team per minute (estimate).
- Cutting body hits from 7 to 4 (1.75 times fewer hits) and removing most regeneration resets should raise the kill rate about **1.4 to 2 times**. On its own, that drops a normal match to roughly **3.5 to 5 minutes**.
- If 30 to 40% of downs are revived, ticket loss lands back near today's rate.
- Careful bots (section 4) slow things further.
- For a **9 to 12 minute** match we will probably also need more tickets. Starting tickets come from the mission script (`SetReinforcementCount`, 150 here). Both the app and the lab already accept `--tickets` (per team), so the lab can test this today. Making it the default needs a small `ticket_scale` (or an explicit count) in tuning. Try 1.5 to 2 (225 to 300 tickets), start at 250, and measure.

---

## 6. More ideas, ranked by fun per effort

| # | Idea | Why it's fun | Size |
|---|---|---|---|
| 1 | Gunplay retune + per-faction rifles + fair hitboxes | Biggest feel change per hour of work | S–M |
| 2 | Flinch, suppression on the player, "downed" confirmation | Hits feel confirmed; being shot at feels scary | S |
| 3 | Downed and revive (sim, HUD, basic bot revive) | Your centrepiece; "save him" moments; the base for classes | L |
| 4 | **Player squad orders** (follow, hold here, attack post, revive me) | You lead 3 bots; with 27 bot teammates this is the most direct way to make *your* play tactical. The roadmap already lists "a player squad" as missing. | M |
| 5 | Sprint stamina (original values) | Crossings become a choice | S |
| 6 | Lean (Q/E), with bots leaning | Peeking without exposure; clearly tactical | M |
| 7 | Positional sound | Footsteps and shots tell you where enemies are (Insurgency's core); the roadmap lists it as missing | M |
| 8 | Spotting/ping (middle mouse) | Team play; the original game has a "spotted" voice line | S–M |
| 9 | Medic/engineer with health and ammo dispenser | First real class; supports revives; allows the regeneration cap | M |
| 10 | Ammo scarcity and pickups (original 25% ammo drops) | Makes the support role and pickups matter | S–M |
| 11 | **Spawn waves** (respawn in groups every 10 to 15 s instead of one by one) | Reinforcements arrive as squads, and revives become worth waiting for (Hell Let Loose, Squad) | S |
| 12 | Bot callouts (text first, voice later) | Makes bot teamwork visible | S–M |
| 13 | **Sidearm** (the original classes carry pistols), quick swap instead of reloading under fire | A CS and Wardogs staple; rewards clip management | M |
| 14 | Squad rally points (officer) | Shorter walks back; fights stay near the posts | M |
| 15 | Thermal detonators with cooking, then smoke | Flushes campers; smoke makes revives and crossings safe for players and bots | M (each) |
| 16 | Limited-HUD / hardcore option (no enemy minimap dots, no kill feed, friendly fire on) | Tension for players who want it. Friendly fire already exists as a match setting (`friendly_fire`, off by default). | S |
| 17 | Prone, with bots using it rarely | Long-range holds; slow on purpose | L–XL |
| 18 | Limb injuries (a leg hit slows you, an arm hit adds sway) | Flavour | M |
| 19 | Faction tactics: Empire tighter formations and bounding, Rebels flanking and bolder crossings | The AK/M4 asymmetry carried into behaviour | M |

---

## 7. Suggested order of work

Each milestone is playable on its own and checked in the lab before the next one starts.

| Milestone | Contents | Playable check | Lab check |
|---|---|---|---|
| **T1 Crisp blasters** (S–M) | Section 2.3 shared numbers, centre-weighted cone, stop-to-shoot threshold, ADS sight-kick match, smaller visual kick; bot burst and pause re-tune | Does shot 2 still feel random? Does strafing in ADS still feel OK? | Hit rate by shot number at 20 and 40 m; bot accuracy by range and motion, against today's bands |
| **T2 Lethal and fair** (M) | Health ×0.6 (regeneration still to full), per-faction override block, hitbox fix, faction rifle rules, flinch, suppression on the player, bot bursts and taps, A280 bot head aim | Do fights feel decisive but fair? | Win rate 45–55%; accuracy and headshot gaps as designed; match length (expect a drop to about 3.5–5 min) |
| **T3 Downed and revive** (L) | Downed state, lying hitboxes, bleed-out, slow revive by anyone, **basic bot revive**, F to call, ticket only on real death, ticket default knob, fair information rules | Do revive moments happen? | Revives per match; match length back toward 9–12 min |
| **T4 Lean and stance fix** (M) | Eye/head sync fix, Q/E lean, shoulder point in perception, bots lean-peek | Does peeking feel fair both ways? | Bot notice times against leaning humans; deaths while peeking |
| **T5 Careful movement** (L) | B1 smoothing, B2 sight table, B3 exposure and wall hugging, B4 formation, B5 states, B6 watch sectors, stamina | Do squads look like squads? | Spread, single file, exposed metres, AI cost |
| **T6 Medic** (M) | Cover-revive routine, engineer as medic with dispenser, **regeneration cap at 50%** | Do bots save you and each other? | Success rate; reviver deaths under 25% |
| **T7 Corners, crossings, bounding** (M–L) | B7, B8, B9, B10, B11 | Do bots cross streets like soldiers? | Crossing exposure, corner deaths, match length |
| **T8 Prone** (L–XL) | Player prone, then rare bot prone | Does prone help at range without slowing the game? | Pace; time bots spend prone |

**How this reshapes S3 in `docs/roadmap.md`.** S3 today is "4 classes and their weapons, animated soldiers, HUD, sound, the result fed back into GC".

- Add an **"S2.5 Tactical pass"** (T1 to T5) before S3, because it changes the feel of every class S3 would add. On the roadmap's scale (calendar time including your play-tests), this is about **5 to 7 weeks**, not 3 to 4. T3 and T5 are the large items.
- S3 then **starts from the medic** (T6): rifleman and engineer-medic first, then sniper, rocketeer and officer.
- Grenades come with **smoke**. Positional sound and player squad orders move up, because tactical play depends on them.
- Corners, crossings and bounding (T7) and prone (T8) can run alongside the S3 class work or slip to just after it.
- T2 and T3 answer the roadmap's open "pace" and "hit volumes" items.

---

## 8. Decisions for you

**Decided 2026-11-04** (these override the recommendations below and in sections 2 to 7):

- **Lethality: Insurgency-like.** 2 to 3 body hits. Working numbers: health 160 for riflemen. E-11: 3 body hits (0.33 s), head ×2, so head plus one hit. A280: 3 body hits (0.40 s), head ×2.5 = 187.5, so a one-tap headshot. The E-11 wins body sprays; the A280 one-taps heads (CS2's M4 against the AK).
- **Moving penalty: strong, like CS.** Stop or miss: hip 3.0, ADS 1.2, none below 25% of run speed. Bots must learn to stop before shooting at every range, not only beyond 12 m.
- **Cost of dying: spawn waves every 10 to 15 s.**
- **Match length: longer, but it must come from the systems, not from extra tickets.** Keep the mission's 150 tickets. The levers are revives (a ticket is lost only on a real death), spawn waves, careful bot movement and real cover use. Measure the length after each milestone; raising tickets is not a lever.
- **Headshots kill outright.** Any kill by a headshot is a real death, with no downed state and no revive. Every other kill downs first. The Rebels' one-tap therefore also costs the Empire tickets; balance it in the lab (A280 bot head aim, win rate 45 to 55%).
- **Hitboxes: equalize.** Remove the backpack from the rebel chest and make both heads equal; the rifles carry the faction difference.
- **Revive: anyone slowly, medics fast.** Anyone: 5 s, back up at 25% health. Medic (the engineer): 2 s, full health.
- **Prone comes last (T8),** after lean and revive. Bots use it rarely.

**Changed 2026-11-04 (later the same day): the factions are now the Republic against the CIS.** You asked to focus the game on the Clone Wars instead of the Rebellion. The spec is `docs/design/clone-wars.md`; the GCW stays as a second era behind `--era gcw`, with everything above unchanged for it. For the Clone Wars default, it supersedes these GCW-specific items:

- **The E-11 and A280 working numbers** (lethality bullet above, and section 2.5's Empire/Rebel counter-balance): replaced by the DC-15A (precise, one-taps clone and B1 heads, no falloff), the E-5 (sprays, hits hard, 2 torso hits on a clone up close) and the B2's wrist blaster. See `clone-wars.md` section 3.
- **"Hitboxes: equalize"**: it was written for two human models and cannot hold for a B1 and a B2. The proposal is hitboxes fitted to each model at the same ratio, with fairness measured in outcomes; it waits for your answer (`clone-wars.md` sections 1.3 and 5).
- **"The Rebels' one-tap also costs the Empire tickets"**: the one-tap is now the Republic's DC-15A, and droids are never downed, so every droid death costs a ticket (1 each by default).
- **"Who is the medic"**: still the engineer, now the clone engineer, and its 2 s revive comes in CW2a, alongside the B1 engineer's repair beam, ahead of the rest of T6.

Still in force for both eras: 2 to 3 torso hits (the B2 at 4 is a proposal waiting for your answer), headshots kill outright, the strong moving penalty (the B2 included), spawn waves every 10 to 15 s, 150 tickets and length from the systems, revive by anyone slowly and medics fast (clones only, since droids are never downed), prone last.

1. **How lethal?**
   - (a) **4 body hits, 0.5 to 0.6 s** (recommended: the Battlefield/CS middle ground, with room to react).
   - (b) 3 body hits.
   - (c) Insurgency-like, 2 to 3 hits.
2. **How hard should moving hurt accuracy?**
   - (a) **Moderate: stopping makes you clearly better, but ADS strafing still works at mid range** (recommended to start; closer to Battlefield and Wardogs).
   - (b) Strong, like CS: stop or miss. This makes play more tactical, but it changes bot fights more and makes the game feel slower.
3. **Rebel headshot rule?**
   - (a) **Head plus any other hit kills** (recommended to start: safer with bots, and still clearly the "AK").
   - (b) A true one-tap (head ×3.4, the full AK/Vandal). This makes elite bots very deadly.
4. **Hitboxes?**
   - (a) **Remove the backpack from the rebel chest and make the heads equal; the weapons carry the difference** (recommended).
   - (b) Remove only the backpack and keep the true, bigger stormtrooper helmet as a visible weakness. Closest to what you saw and liked, but it stacks with the A280's head rule.
   - (c) Change nothing.
5. **Does a headshot skip the downed state?**
   - (a) **No, every kill downs at first; measure, then decide** (recommended).
   - (b) Yes, headshots kill outright. This makes the Rebel rule even stronger.
   - (c) Only a one-tap headshot kills outright.
6. **Who can revive?**
   - (a) **Anyone slowly (5 s, 25% health), medics fast (2 s, full health)** (recommended).
   - (b) Only squadmates, with medics able to revive anyone (BF V).
   - (c) Medics only.
7. **Target match length on normal?**
   - (a) **9 to 12 minutes** (recommended: needs revives plus about 225 to 300 tickets).
   - (b) Keep about 6 to 7 minutes.
   - (c) 15 minutes or more.
8. **How expensive is dying?** This decides whether people wait for revives.
   - (a) **Spawn waves every 10 to 15 s** (recommended: waiting a few seconds for a revive is often worth it, and squads arrive together).
   - (b) Keep the 5 s individual respawn (revives matter mainly for tickets).
   - (c) A longer respawn (10 s or more).
9. **Who is the medic?**
   - (a) **The engineer, who already has the dispenser in the original data** (recommended).
   - (b) A new medic class.
10. **When does prone come?**
    - (a) **Last (T8), after lean, revive and careful bots; bots use it rarely** (recommended).
    - (b) Now, together with lean.
    - (c) Player-only for a long time, never for bots.

*(Smaller ones, with my default: lean is hold with a toggle option; sprint lasts about 10 s; the E-11 loses damage beyond 40 m; voice callouts wait for assets, text first; easy bots stay careless on paths.)*

---

## Sources (pages the researchers actually read)

**Gunplay and feel**
- https://store.steampowered.com/app/1867240
- https://www.gameswelt.de/wardogs/test/test-die-mit-abstand-groesste-multiplayer-shooter-hoffnung-seit-langem-335046
- https://www.cgmagonline.com/articles/previews/wardogs-devourer-of-weekends/
- https://csdb.gg/compare/ak-47-vs-m4a1-s/
- https://csdb.gg/crouch-when-shooting/
- https://metabot.gg/en/cs2/guides/cs2-counter-strafing-movement-accuracy
- https://counterstrikewiki.com/Spray_Patterns_and_Recoil_Control
- https://cs2damage-com.pages.dev/weapon/m4a4
- https://www.vice.com/en/article/why-video-game-guns-feel-good
- https://www.ea.com/en-gb/games/battlefield/news/gunplay-weapons-improvements-features-battlefield-5
- https://mp1st.com/news/battlefield-5-gunplay-discussed-in-detail-by-dice-tips-from-the-devs-listed
- https://www.ea.com/en/games/battlefield/battlefield-6/news/support-class
- https://news.xbox.com/en-us/2021/09/13/creating-immersion-and-intensity-in-insurgency-sandstorm/
- https://prosettings.net/blog/phantom-vs-vandal/

**Movement, lean, prone**
- https://www.ubisoft.com/en-us/game/rainbow-six/siege/news-updates/7H0nLhI9TijO1oa9t2I1PA/y4s1-burnt-horizon-patch-notes-addendum
- https://www.kitguru.net/gaming/damien-cox/ubisoft-finally-addresses-lean-and-crouch-spamming-in-rainbow-six-siege/
- https://www.psu.com/news/pubg-update-1-38-patch-notes-confirmed-for-ps4/
- https://pubg.com/en/news/8476
- https://www.dexerto.com/pubg/pubg-update-xbox-6-ps4-3-patch-notes-528954
- https://pubg.wiki.gg/wiki/Early_Access_Month_1_Update
- https://www.riotgames.com/en/news/peeking-valorants-netcode
- https://mp1st.com/news/hell-let-loose-update-1-019-released-this-june-22
- https://www.dsogaming.com/news/insurgency-sandstorm-update-1-5-brings-major-performance-improvements-new-domination-mode-more/
- https://www.dsogaming.com/news/unreal-engine-4-powered-squad-gets-2-new-game-modes-new-inventory-system-dozens-of-new-features/
- https://dev.arma3.com/post/sitrep-00094
- https://robertsspaceindustries.com/comm-link/engineering/14653-FPS-Stances-Breathing
- https://opsive.com/support/documentation/ultimate-character-controller/character/abilities/included-abilities/first-person-lean/
- https://playcaliber.com/en/news/741/bots-will-be-even-smarter/
- https://csdb.gg/guides/movement-guide/
- https://counterstrikewiki.com/Movement_Mechanics

**Bot AI**
- https://www.guerrilla-games.com/media/News/Files/gdce05_killzone_ai.pdf
- https://www.cp.eng.chula.ac.th/~vishnu/gameResearch/AI/KillzoneAI_Worapoj.pdf
- https://pages.cs.wisc.edu/~dyer/cs540/handouts/gdc2006_orkin_jeff_fear.pdf
- https://www.guerrilla-games.com/media/News/Files/VUA07_Verweij_Hierarchically-Layered-MP-Bot_System.pdf
- http://www.gameaipro.com/GameAIPro/GameAIPro_Chapter29_Hierarchical_AI_for_Multiplayer_Bots_in_Killzone_3.pdf
- http://www.gameaipro.com/GameAIPro/GameAIPro_Chapter27_Tactical_Pathfinding_on_a_NavMesh.pdf
- http://www.gameaipro.com/GameAIPro/GameAIPro_Chapter26_Tactical_Position_Selection.pdf (skimmed)
- http://www.gameaipro.com/GameAIPro2/GameAIPro2_Chapter34_Human_Enemy_AI_in_The_Last_of_Us.pdf
- https://www.gamedeveloper.com/design/endure-and-survive-the-ai-of-the-last-of-us
- http://www.gameaipro.com/GameAIProOnlineEdition2021/GameAIProOnlineEdition2021_Chapter12_Squad_Coordination_in_Days_Gone.pdf
- http://www.gameaipro.com/GameAIProOnlineEdition2021/GameAIProOnlineEdition2021_Chapter05_Taming_Spatial_Queries_Tips_for_Natural_Position_Selection.pdf
- https://unitedtaskforce.net/handbook/group/233/crossing-danger-areas
- https://ufpro.com/blog/itcqb-one-man-room-clearing-tactics
- https://cdn.fastly.steamstatic.com/apps/valve/2009/ai_systems_of_l4d_mike_booth.pdf
- https://visitrockaycity.com/?p=1647
- https://reforger.armaplatform.com/workshop/D32BE2A990BB7FEB-TacticalCommandAI

**Downed, revive, classes**
- https://flounders.github.io/squad_tutorials/posts/2021-12-01-medic.html
- https://pbsgameteam.com/?p=127469
- https://devtrackers.gg/hell-let-loose/p/157d7843-dev-brief-205-patch-17-1-changelog-qol-changes
- https://www.dexerto.com/wikis/wardogs/roles/combat-role/medic/
- https://gameshorizon.com/guides/how-to-heal-a-teammate-in-wardogs/
- https://www.pcgamesn.com/wardogs/impressions
- https://mein-mmo.de/en/if-i-didnt-already-love-wardogs-a-single-round-would-have-made-me-a-fan,1587870/
- https://www.ea.com/games/battlefield/amp/news/battlefield-5-deep-dive-gameplay-changes-and-additions
- https://screenrant.com/battlefield-v-medics-squad-reviving-explained/
- https://mp1st.com/news/battlefield-5-medic-class-and-combat-roles-detailed
- https://mp1st.com/news/battlefield-5-upcoming-changes-included-in-next-weeks-patch-previewed-by-dice-ttk-ttd-addressed
- https://apexlegends.wiki.gg/wiki/Health
- https://pubg.wiki.gg/wiki/DBNO
- https://www.fkgaming.eu/guides/official-guides/medical-guides/medical-tech-data-guide
- https://en.wikipedia.org/wiki/Star_Wars_Battlefront_II_(2017_video_game)

---

## What the review changed

- **Bots share the player's weapon code.** The draft said weapon changes "mostly affect you". In fact bots fire through the same `WeaponState` cone, with their real speed, and their pause between bursts is computed from the bloom settings. T1 and T2 now include bot re-tuning, and section 2.3 explains how the moving penalty hits bots at close range.
- **Recomputed cone numbers.** The ADS bloom in today's model is ×0.4 (max about 1.05°). The proposed E-11 cone reaches about 0.30° by shot 10 and about 0.6° in a long spray, not 0.30° overall. The A280 cone reaches about 0.59° by shot 10 and about 0.72° at most. "Hits a torso at 40 m with every shot" became "the first ten or so".
- **Fixed the TTK table.** Any falloff past 40 m adds a hit to the E-11 (5 body, 3 head), so the draft's "mid" and "long" rows were merged into "beyond 40 m". The A280's head-plus-limb kill is only just lethal (243.75 against 240) and needs a test.
- **Changed gunplay numbers.** Hip base is 0.45° instead of 0.30°, so ADS still matters. The CS-strength moving penalty is now a user decision (new decision 2), with a moderate default. Travel time is added as a cause of misses at range (0.35 m of drift at 40 m).
- **Corrected code facts.** `apply_unit` also copies movement and eye values. Regeneration starts 6 s after the last hit; it does not "refill in 10 s". Tactical paths apply to threats within 60 m of either end of the path, and never on easy. `--tickets` already exists in the app and the lab. Headshot markers, the ding, "HEADSHOT" in the feed and the bolt whiz already exist. `NEAR_MISS_RADIUS` is 2.5 m. F and G are used only in spectator mode. Friendly fire already exists as a setting. The prone and stamina values may be parser defaults, `AimFactorProne` has an unknown meaning, and original jumps cost no stamina.
- **Corrected the perception claim.** A clear chest counts as fully visible, so a lean is "one-third visible" only when the chest point is hidden. A lean also disables the close-range notice rule, which is a possible human exploit, so a shoulder point is proposed. The "bots expect angles" claim was narrowed to the existing 2 s direction boost after a hit or near miss.
- **Hitboxes.** The bigger helmet is visible; the backpack counting as chest is the unfair part. With equal hitboxes, the Rebels' headshot advantage needs a higher A280 bot `head_chance`. A head multiplier alone does not create it.
- **Fairness.** Downed state must not leak through the public roster. Revive danger and abort checks use known or perceived contacts only. Pre-aim must come from geometry.
- **Ordering fixes.** The 50% regeneration cap waits for a health source (T6). A basic bot revive moves into T3, because 55 of 56 soldiers are bots. T3 grew to L, B4 to L and prone to L–XL. S2.5 is now about 5 to 7 weeks.
- **Unverified numbers are marked.** These are the 5.1 s and 4.5 s TTK and the 7.1 min run (marked "unrecorded run"), the other classes' original health and the dispenser details ("read with `gctool odf`"), and a plausible original falloff hint (40 against 50). Match-length and ticket ranges were widened (3.5 to 5 min; 225 to 300 tickets). The sight table size is now about 0.3 MB per floor and stance.
- **New ideas and decisions.** New ideas: player squad orders, spawn waves, a sidearm, thermal detonators. New decisions: the moving penalty, the cost of dying (respawn waits and waves), and a hitbox option closer to what you liked.
