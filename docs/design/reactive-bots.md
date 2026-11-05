# R1 "Reactive bots": design

Milestone R1 of the S2.5 tactical pass, before T3 (downed and revive).
Written 2026-11-04 after your play-test of T1 and T2. Code references were
checked against `master` at `a0b3054`.

**Status (2026-11-04):** R1a is built (the critique's split: move or
shoot, the contact reaction, threat and pinning, ally events and callouts,
the squad drill, eyes-on, peeks, text callouts and the flinch) and has had
its review fixes. What was built, the departures from this text and the
measured gates are in `docs/design/s2-bots.md`, sections 14 to 14.2.
Measured after the fixes (Mos Eisley, normal, 40 seeds, against the T2
build): a hit bot's first visible move 1.54 -> 0.34 s (median), hidden
or crouched in cover by 2 s 18 -> 45%, alive at 3 s 45 -> 52%, allies
not yet fighting responding within 1.5 s 27 -> 69%, captures per minute
87% of before, objective share 75 -> 60%, Empire wins 52%. Short or
failing: the victim firing back within 3 s (56 -> 42%), allies firing at
the attacker (15 -> 10%; with a line 35 -> 28%), cover switches (1.44x),
and pace on hard and elite (captures 62% and 65% of before). R1b (push,
dangerous enemies, friends' fire, the sound list and sector heat, a radio
line, slides, 6 m flybys) is not built.

R1 was gated and blessed on the GCW mission `tat2g_con`; gate C22 of
`docs/design/clone-wars.md` re-runs G1 to G22 on `tat2c_con` (clone victims).

Your words: "It has better shooting, but the AI is still very lacking. They
are not really trying much and don't seem very reactive. When I start
shooting someone, the others around kinda don't care. And they don't look
for cover right away, they just aim and shoot."

`docs/design/tactical-brainstorm.md` section 4 (B1 to B12) is about careful
movement: wall hugging, formations, corners, crossings. It does not cover
what a bot does in the first 0.1 to 3 s after it is shot at, how the bots
around it react, or how long a bot stays down. That reactive layer is R1.
Section numbers like "s2 5.6" point into `docs/design/s2-bots.md`.

Inputs: two diagnosis probes (`out/rb/diag-perception/`,
`out/rb/diag-reaction/`, not committed) and a research brief on how shipped
games handle reactions (Arma Reforger's scripts, the Counter-Strike bot,
Halo 2's behaviour list, F.E.A.R., The Last of Us, Splinter Cell Blacklist,
Crytek, Days Gone, Rabin on reaction times, the CAEn suppression model).
Sources are listed in section 8.

---

## 1. What is wrong today (measured)

Bots notice an attack fast. On Mos Eisley a victim knows the direction of
the shot one tick (8 ms) after it lands and has usually seen the shooter
0.2 to 0.7 s later. Perception speed is not the problem, and neither is the
map: 92% of hit bots had a point within 8 m that hides them from the
attacker (60% within 4 m). The problem is what they do next.

Measured on normal, after a bot's first non-lethal hit (full bot matches on
Mos Eisley, seeds 1 to 8, 2,676 hit episodes):

| After a non-lethal first hit | normal | hard |
|---|---|---|
| Distance moved in the next 1 s (median) | 0.20 m | 0.13 m |
| Share of the next 4 s spent standing still | 74% | 82% |
| Breaks the attacker's line of sight within 4 s | 23% | 18% |
| Reaches its cover spot | 16% | 12% |
| Dies within 4 s (median time) | 59% (1.07 s) | 65% (0.93 s) |
| Hit from outside its view: dies before facing the attacker | 42% | 42% |
| Allies within 30 m who turn to the attacker within 2 s | 37% | 38% |
| Allies within 30 m who fire at the attacker within 2 s | 18% | 14% |

A scripted shooter on Mos Eisley (14 seeds) shows the "others don't care"
case directly: allies that cannot see the shooter took cover 0 times in 22,
and 2 s after the first shot all 22 were still walking to their post.

Investigate is 0.0% of bot time. While a bot's goal is TakeCover with a
target in sight, it stands still in 49% of ticks (58% on hard).

### 1.1 Root causes (ranked)

1. **The stop-to-shoot gate overrides the run to cover.** T2 made bots stop
   before every burst. The gate (`brain.rs:1722-1742`) sets `halt_until`
   whenever a visible target's aim is closing, whatever the goal, and
   `stop_body` (`brain.rs:1811-1820`) zeroes the movement and holds the
   path follower 0.3 s. A bot that decided on cover only moves between
   bursts. This is the "they just aim and shoot" you saw, and a side
   effect of T2.
2. **The goal scores let fighting or the objective beat cover**
   (`brain.rs:600-760`).
   - Shooter visible: Engage scores 0.35 + 0.35 x close + 0.15 under fire,
     plus the 0.15 hysteresis. TakeCover scores 0.62 + 0.2 x (1 - health),
     minus 0.3 when a visible enemy is within 25 m and health is above 0.5.
     One hit leaves 0.53 to 0.63 health, so that penalty always applies:
     TakeCover never wins inside 25 m.
   - Shooter unseen: Capture scores 0.45 + 0.15 (nothing visible) + 0.15
     (hysteresis) = 0.75 against TakeCover's 0.69 to 0.71. The bot keeps
     walking to its post.
   - `cover_chance` (0.7 on normal) is rolled once per under-fire episode,
     so 30% of episodes offer no cover at all.
3. **Allies have no stimulus.** `TeamView::events_of` (`view.rs:164`) gives a
   bot only its own hits and near misses. Nothing says "a friend near me
   was hit or killed". Callouts carry only sightings, after `callout_delay`
   (0.7 s on normal), to the 4 squad mates only (`lib.rs:541-547`).
   Squad knowledge drops Hit and Heard contacts (`squad.rs:211`). An
   ordered TakeCover for a member that sees nothing scores 0.5, below the
   objective (`brain.rs:681-684`).
4. **"Under fire" is only hits and near misses in the last 1.5 s**
   (`brain.rs:607`). Gunfire the bot hears never counts, so the cover
   option vanishes mid-fight and the bot walks back to its objective.
5. **A near miss does not trigger a decision.** Only hits do
   (`brain.rs:453-456`); after a near miss the bot waits up to its think
   period and the 0.8 s commitment.
6. **Squad gating is narrow and slow.** Updates every 0.5 s
   (`SQUAD_PERIOD`), counts a threat only within 40 m of a member
   (`THREAT_RANGE`, while the median hit distance is 34 to 40 m), and the
   cover order lapses once the victim dies. The suppressor is usually the
   member being shot, whose suppress goal needs no enemy visible
   (`squad.rs:288-306`, `brain.rs:717-723`), so it just engages.
7. **Hearing and facing gaps.** Only the latest heard noise is kept
   (`perception/mod.rs:576`) while 1.9 enemy shots per second arrive within
   50 m. Teammates' fire is ignored (`mod.rs:563`). A hit contact sits at a
   fixed 30 m (`mod.rs:606`). Idle never faces anything; Engage never turns
   to a second shooter (`select_target`, `brain.rs:526`). Only 11% of
   victims shot from behind ever see the shooter.
8. **Nothing is visible.** No shout, no dive, no stagger. Even the
   reactions that happen do not read on screen.

The time budget explains why moving is the only answer: a victim dies 0.8
to 1.4 s after the first hit. Spotting (0.2 to 0.7 s), reacting, aiming and
stopping add up to 0.8 to 1.8 s before it fires back. A bot that starts
moving at the first stimulus survives; a bot that trades shots from the
open usually does not.

---

## 2. Rules R1 must keep

- **Fair knowledge only.** A bot may use its own perception (sight,
  hearing, being hit, near misses, its own hit markers), team callouts with
  delay and error, the state of its own team (where friends are, who was
  hit or killed), the public kill feed and post state, and static map
  geometry. Never a true enemy position. The omniscience audit stays at
  about 0 notes (median 0 per match, at most 2).
- **Determinism.** Every random draw comes from the bot's seeded stream
  (`SimRng`). Same seed, same `state_hash`; `--threads 0` equals
  `--threads 8`.
- **No weapon numbers.** Damage, spread, recoil, health and tickets stay as
  decided in T1 and T2 (brainstorm section 8). Faction balance on hard and
  elite is your open decision: R1 measures and reports it, it does not fix
  it.
- **The pace stays.** Bots still capture posts. Careful does not mean
  passive (section 3.9).
- **Line endings.** Some files are CRLF (`weapon.rs`, `audio.rs`,
  `effects.rs`); keep each file's own.

---

## 3. The design

Four layers change: perception gets a **threat level** and **ally events**;
the brain gets a **contact reaction** that runs before the utility goals
and a clear rule for **moving versus shooting**; squads get a **contact
drill**; the app shows **tells**. Each part answers one of your complaints:

| Your complaint | Answer | Section |
|---|---|---|
| "They don't look for cover right away, they just aim and shoot" | Contact reaction: sprint to cover that blocks the threat within 0.2 to 0.4 s; never stop to shoot while displacing | 3.2, 3.3 |
| "When I start shooting someone, the others don't care" | Ally hit and death events, faster callouts, gunfire that raises alert, a squad contact drill | 3.5, 3.6 |
| "Not really trying much" | Fast peeks from cover, revenge on the shooter, investigate and push, one flanker | 3.7 |
| "Don't seem very reactive" | Flinch, turns, slides into cover, text callouts | 3.8 |

### 3.1 Threat level and suppression (perception)

Each bot keeps a **threat** value in [0, 1] (new, `perception/mod.rs`) beside
today's **suppression** `s` (0 to 3). Threat says how dangerous the bot's
surroundings are; suppression says how much fire is landing on it.

Threat increments:

| Stimulus | Threat | Suppression | Notes |
|---|---|---|---|
| Hit | +0.5 | +0.5 | Today: flinch and rethink only |
| Near miss (bolt within 2.5 m of the head) | +0.25 | +0.25 (today's value) | Now also triggers a rethink |
| Flyby (bolt within 6 m) or impact within 3 m | +0.08 | 0 | New: the sim emits `NearMiss` up to 6 m (`sim.rs:78`); perception splits by `distance`. The player's screen effect keeps its 1.5 m filter |
| Enemy gunshot heard at distance d | +1.0 / (d + 5) | 0 | 10 m: 0.067; 20 m: 0.04; 40 m: 0.022. Blocked line: x0.6 |
| Ally hit, seen or within 15 m | +0.3 | 0 | Section 3.5 |
| Ally killed, seen or within 15 m | +0.4 | 0 | Section 3.5 |
| "Taking fire" or "Man down" callout, caller within 40 m | +0.15 | 0 | Section 3.6 |

- **Gain in cover.** All increments x0.3 while the bot is hidden from the
  threat direction (behind cover that faces within 60 degrees of it) or
  crouched behind Low cover. From the CAEn model (x0.1 there; our fights
  are faster). A bot in good cover recovers and fights again instead of
  staying pinned.
- **Decay.** Threat: x0.6 per second (half-life 1.4 s). With the average of
  1.9 heard shots per second at about 35 m, background battle noise settles
  near 0.09, below Alert, while a 5-shot burst at 20 m (+0.2) reaches it.
  Suppression keeps 0.5/s in the open and decays at 1.0/s in cover.
- **Levels**, with hysteresis (enter / leave):

  | Level | Enter | Leave | Meaning |
  |---|---|---|---|
  | Calm | | | Today's behaviour, sprint, shortest paths |
  | Alert | 0.15 | 0.08 | Fight nearby: face it, no sprint within 40 m of it, weapon ready |
  | Danger | 0.40 | 0.25 | Being shot at: the contact reaction (3.2) |
  | Pinned | suppression >= 1.0, or a second hit within 3 s | suppression < 0.5 | Stay hidden 3 to 6 s, then peek elsewhere |

- **What suppression does.** Today it only widens aim error
  (`k_suppression`). Now also: peek exposure x(1 - 0.35 min(s, 1)), duck
  time x(1 + 0.5 min(s, 1)), and no peeking while Pinned. Pinned ends at the
  latest after its 3 to 6 s; each new Pinned spell in the same fight is
  shorter (x1 / (1 + n), at least 1.5 s), so bots never freeze.
- **Under fire.** `under_fire` (`brain.rs:607`) becomes "a hit or near miss
  within 1.5 s, or threat at Danger". The cover option no longer vanishes
  while the shooter keeps firing and missing by 4 m.
- **Heard sounds.** Keep up to 4 heard sounds (merged within 8 m, 6 s
  memory) instead of the latest one, and a per-sector heat (8 sectors of 45
  degrees) of heard enemy fire. The hottest sector within 40 m is the Alert
  direction. Ranges stay (gunfire 100 m with a clear line, 50 m blocked);
  a blocked sound gets x1.5 the position error and confidence 0.35 instead
  of 0.5. The CS bot's 20% distance error is close to our 0.15 d + 2 m, so
  the error stays.
- **Hit contacts.** The hit contact sits at the distance of a gunshot heard
  from within 20 degrees of the hit direction in the last 1 s (with its
  error) when there is one, else at 30 m as today. Direction error stays
  +-15 degrees.

### 3.2 The contact reaction ("cover right away")

A hard reaction that runs before the utility goals, as in Halo 2's danger
cover impulse, Reforger's `HideFromUnknownFire` and F.E.A.R.'s Get-to-Cover.
It is a new goal `Goal::React` with its own script in `brain.rs`, entered
from the hard gates (`brain.rs:610`), not one more scored option.

**Trigger** (any of):
- a hit;
- 2 or more near misses within 1 s;
- one near miss from a direction where the bot has no Seen contact;
- threat reaching Danger.

Not when the bot is already in cover hidden from that direction (it ducks
instead, see below), and at most once per 1.5 s unless a new hit comes from
a sector more than 60 degrees away or its cover is flanked.

**Startle**, then move. The bot keeps its current action for a startle
delay drawn per bot (normal 0.12 to 0.25 s, table in 3.10), then acts. With
the next tick of movement that puts the first step at 0.2 to 0.4 s after
the shot, inside the 0.8 to 1.4 s time to kill. A `react_chance` roll
(normal 0.85) decides whether the bot reacts by moving at all; the bots that
fail it fight from where they stand, so not everyone bolts. This replaces
`cover_chance`'s "whether" with a smaller share; `cover_chance` keeps its
role for cover when merely exposed.

**What it does**, in order:

1. **Enemy visible within 8 m:** fight (today's forced Engage), with T2's
   stop.
2. **Already in cover that hides it from the threat direction:** if
   peeking, duck now (Halo 2's cover-peek rule: duck at once when hit), then
   the normal duck time.
3. **Cover within reach:** search with `tactics::evaluate` and a new
   `Purpose::React`:
   - radius 10 m for an unknown shooter, 16 m for a known one (by path,
     Reforger's numbers), within the bot's `cover_candidates`;
   - "hides" is tested against three rays, the threat direction estimate
     and +-15 degrees, at the estimated distance, so the direction error
     does not pick a spot that only hides from the guess;
   - reject a spot whose path runs toward the threat for more than 2 m
     (any segment with a component toward the threat above cos 60 degrees):
     The Last of Us' fix for NPCs that "rush forward to take cover";
   - for a known shooter, prefer the backward cone (135 degrees each side of
     "away from the threat", Reforger's close-range rule);
   - score: 3.0 hides + 2.0 (1 - path / radius) + 1.0 can fire from a peek +
     0.5 inside the objective + 0.5 spacing from friends; temperature 0.05
     (the nearest good spot nearly always wins). Today the chosen spot is a
     median 4.6 m away while the nearest hiding point is 3.05 m; distance
     now weighs twice as much.
   - **Move:** sprint when the path is longer than 4 m and the bot can face
     along it; on shorter moves run while aiming at the threat (backpedal or
     strafe). End crouched behind Low cover, standing behind High cover.
   - **Slide in** (the "dive"): sprinting and the spot 4 to 10 m away with a
     straight last 3 m, crouch 2 m before the spot. The sim's movement
     already slides when crouching at speed. Chance per difficulty (3.10).
4. **No cover, but a hiding point within 6 m:** ring samples at 2, 4 and 6 m
   in 12 directions (`evaluate` already samples rings); step there to break
   the line of sight.
5. **No cover at all:**
   - shooter visible within 15 m: fight with a jiggle (strafe 0.3 to 0.6 s,
     stop, burst, strafe the other way);
   - shooter visible beyond 15 m: crouch and fight (`crouch_chance` becomes
     certain here);
   - shooter unseen: move across the threat direction toward the nearest
     friend or cover beyond 16 m, facing the threat estimate.

The React episode ends on arrival, after 4 s, or when it is no longer valid
(the bot died, the spot is flanked). On arrival the TakeCover goal takes
over with its cover cycle (`cover_cycle`, `brain.rs:1223-1278`) and the
timings of 3.4.

### 3.3 When to move and when to stand and shoot

This settles the conflict with T2's stop-to-shoot rule. Under the CS-strong
moving penalty, shots fired while running mostly miss, so a bot either moves
or shoots, never both.

**Displacing** is a new flag on the action: `Goto` for React, TakeCover
phase 1, Retreat, a Flank traverse and a Push dash (3.7). While displacing:

- the stop gate does not run (`brain.rs:1726`): no `halt_until`, no
  `stop_body`, no `follower.hold`;
- the trigger does not fire; the aim keeps tracking the threat whenever the
  bot is not sprinting, so it is on target when it stops;
- exception: an enemy that becomes visible within 8 m ends the move (forced
  Engage, with the stop).

**Stand and shoot** (T2's stop, unchanged) when:
- in Engage with no React trigger, or the `react_chance` roll failed;
- at a peek from cover;
- holding a post (Capture or Defend inside the region);
- suppressing;
- the bot has the drop: it sees the enemy, is not under fire, and the enemy
  is not facing it (facing is visible, so fair).

Expected result: shots fired stopped stay at about 88% on normal (bots that
displace do not fire), and the "standing still in a cover move with a
target" share falls from 49% to under 15% (gate G10).

### 3.4 Goal score fixes (`brain.rs:600-760`)

The React layer takes the first second. These changes keep the next
seconds consistent with it:

- The "close visible enemy" penalty on TakeCover (-0.3 within 25 m, health
  above 0.5) applies only when the bot was not hit or near-missed in the
  last 2 s.
- The objective's "calm" bonus (+0.15 when nothing is visible) applies only
  at threat level Calm. An unseen hit no longer leaves Capture at 0.75.
- Near misses trigger a rethink, as hits do; any hit or a near miss from a
  new direction lifts the 0.8 s commitment.
- Engage's 0.15 hysteresis does not apply on a tick when the bot was hit by
  someone other than its target.
- An ordered TakeCover for a member that sees nothing scores 0.72 within
  30 m of the threat estimate (was 0.5); beyond that the member goes Alert
  and keeps its objective.
- Cover hold times: Alert 1.5 to 4 s, Danger 2 to 5 s, Pinned 3 to 6 s, each
  x U(0.75, 1.25) and each repeat in the same fight x1 / (1 + n), at least
  1 s (Reforger's observe rule, scaled from its 7 to 16 s for our 1 s time
  to kill). `COVER_CALM` 3.0 -> 2.5 s and `COVER_MAX` 12 -> 10 s.

### 3.5 Allies who care: ally events (perception)

**New team stimulus.** `TeamView::ally_events()` (`battle-sim/src/view.rs`)
gives a bot the previous tick's events that happened to its own team:
`AllyEvent { victim, pos, kind: Hit | Killed | NearMiss }`. It carries the
victim and its position (team knowledge: the team knows where its own
soldiers are and who is hurt), never `shooter` or `from`.

**Who learns it, and when:**

| Bot | Learns | Delay |
|---|---|---|
| Sees the victim (line of sight, inside its 80 degree view cone) or is within 15 m | at once | its own `alert_reaction` (normal 0.2 to 0.45 s) |
| Squad mate of the victim, any distance | through the victim's "Taking fire" callout (3.6) | `callout_delay` |
| Other teammates within 30 m of the victim | through the same callout, as a shout | `callout_delay` + 0.2 s |

**What it gives:** a threat increment (3.1) and a direction. A bot that saw
or heard the hit gets the direction from its own senses: the hearing of the
shot (existing) or, for a hit it saw, a cue along the bolt (the victim's
position and the direction the bolt came from, +-20 degrees, distance
unknown, confidence 0.3). Through a callout it gets the victim's own
estimate (+-15 degrees from the victim, plus the callout's error).

**What it does:** the bot turns toward the threat estimate, enters Alert,
and acts by role (3.6). A friend's death also marks a danger area of 13 m
radius around the body for 10 s (the CS bot's 500 units), added to the
path exposure cost of the whole team: paths avoid the spot where a friend
just died.

**Friends' fire.** A teammate within 20 m that a bot can see (or hear within
15 m) firing at its target gives the bot a cue along the teammate's aim, at
the teammate's own contact distance +-25%, confidence 0.35, after 0.3 to
0.6 s. It is the teammate's knowledge passed on, like a callout without
words. It creates a `Told` contact, so the audit sees a contact behind any
look along it.

### 3.6 Allies who care: callouts and the squad contact drill

**Callouts** (`lib.rs:541-547`, `squad.rs`):

| Callout | From | Content | Rate limit |
|---|---|---|---|
| Contact | a bot spotting an enemy (today) | the contact, +-2 m | once per second per enemy (today) |
| Taking fire | a bot hit or reacting | its own direction estimate (+-15 degrees) and distance guess | once per 2 s per bot |
| Man down | a bot that saw or is within 15 m of a friend's death | the body's position and its direction estimate if any | once per death |
| He's hit | a bot whose shot hit a known enemy (its own hit marker) | the contact, marked hurt | once per 2 s per enemy |
| Reloading, Moving, Covering | the bot itself | nothing about enemies | 3 s per bot |

- Recipients: the squad at any distance, plus teammates within 30 m of the
  caller (a shout). Today only the squad.
- Faster: `callout_delay` 1.2 / 0.7 / 0.5 / 0.4 -> 1.0 / 0.6 / 0.45 / 0.35 s,
  each call x U(0.8, 1.3) so a squad does not hear it in lockstep.
- Squad knowledge keeps Hit and Heard contacts and Taking-fire directions
  (`squad.rs:211`), as a "threat sector" next to the contacts.

**Squad contact drill** (`squad.rs`, F.E.A.R.'s Get-to-Cover triggered by
contact rather than by the 2 Hz timer):

- A squad updates at once (not at the next 0.5 s) when a member reacts or a
  Taking-fire or Man-down callout arrives.
- `THREAT_RANGE` 40 -> 60 m, and the threat may be a sector, not only a
  Seen or Told contact.
- Roles, with a random 0.2 to 0.4 s stagger each:
  - the victim: React (3.2);
  - the member with the best line to the threat estimate, not hit in the
    last 2 s: **cover fire**: Engage if it sees the shooter, else Suppress
    the last known position (seen or told within 4 s). The suppress goal is
    allowed when something is visible, as long as it is the threat;
  - the others: TakeCover facing the threat (3.4's 0.72);
  - at most one flanker per squad and two per team (B10's cap; today a
    squad can send two), when the contact stays put 4 s and 3 or more are
    alive.
- Roles last at least 3 s. The drill lasts 4 s after the victim dies (it
  lapses today the moment the victim dies).
- Teammates of other squads within 30 m: Alert, turn, and TakeCover if
  exposed to the threat sector.

### 3.7 Trying harder

- **Return fire from cover.** The first peek after reaching cover comes after
  0.4 to 1.0 s at Danger (normal; 3.10), not after a full duck. While ducked,
  the bot faces the threat so the peek starts on target. Peek sides and
  heights stay random, never the same three times running (s2 5.6).
- **Revenge.** The enemy that hit the bot becomes its priority target for
  7.5 s (Crytek's stick pulse): +0.5 in `select_target` (`brain.rs:526`)
  once it is noticed. A hit from more than 30 degrees off the current
  target makes the bot check that direction (turn for 0.6 s) unless its
  current target is within 15 m.
- **Investigate works.** It is 0.0% of bot time today because it can never
  beat the objective. New score: 0.5 + 0.25 confidence for a contact under
  6 s old within 40 m while Alert and not inside a capture region, with a
  chance of 1 - d / 50 m, minus 0.05 per alive friend nearer the contact
  (the CS bot's rule). The bot walks (not sprints) to the last known
  position, aiming at it.
- **Push a wounded or reloading enemy.** Fair cues only: the bot's own hits
  or a squad mate's "He's hit" callout (2 hits in 5 s marks a contact hurt;
  regeneration resets it after 6 s), and an enemy reload that is heard
  within 12 m or seen (`MatchEvent::Reload`, unused today). Push when the
  contact is within 25 m, the bot has at least 0.5 health, and a friend
  covers it (cover fire role or a friend with a line): dash to the nearest
  spot with a line to the last known position, at most 3 s, then fight.
  `push_chance` per difficulty (3.10).
- **Dangerous enemies.** A known enemy that killed 2 or more of our team in
  30 s (the public kill feed gives the killer, not its position) gets +0.3
  in target choice and in the squad's threat ranking. Positions still come
  only from perception and callouts. The same rule applies to a player and
  to a bot, so the player who opens fire gets the pressure honestly.

### 3.8 Visible to the player

F.E.A.R.'s rule: if the player cannot see or hear it, it did not happen.

- **Text callouts.** A world-space label over the bot for 1.5 s ("Taking
  fire!", "Contact left!", "Man down!", "Moving!", "Covering!", "He's
  hit!", "Reloading!"), drawn only for bots within 35 m with a line from the
  camera, friend or enemy (an enemy shout within 35 m is something you would
  hear). Your own team's callouts within 50 m also go to a radio line in the
  HUD (at most 3 lines, 4 s each). Directions are said as left, right,
  front, behind relative to the caller, or as a post name when within 25 m
  of one ("at post 3").
- **Voice hook.** Each callout is an `AgentNote::Callout { soldier, kind,
  dir }` (`battle-sim/src/agents.rs`); the app already drains notes
  (`battle/src/game.rs:224`). `audio.rs` plays a placeholder blip per kind
  now; real lines come later (M5 sound).
- **Anti-repetition.** A bot calls at most once per 3 s; the same line is not
  repeated within 30 m for 4 s or by the same squad for 8 s; specific lines
  fall back to generic ones ("Taking fire!") when a specific one was heard
  in the last 20 s.
- **Flinch.** The animator's additive hit layer exists (`soldier/src/
  animator.rs`, layer 6). For bots, raise its weight, add a 0.15 s upper
  body twist away from the hit and a 6 cm dip. Drawing only: the sim is not
  slowed.
- **Turning.** Alerted bots turn their whole body to the threat (they do
  today only through `watch_point`); the gain while alerted is 0.8, as when
  shot at today.
- **Diving.** The sprint and crouch-slide of 3.2.
- **Spectator debug** (`aidebug.rs`): a ring under each bot coloured by
  threat level, the React spot, and the threat sector.

### 3.9 Keeping the pace

- Alert and Danger exist only within 40 m of a perceived threat. Elsewhere
  bots stay Calm: sprint, shortest paths, the objective first.
- Inside a capture region cover still scores x2 (s2 5.7): reacting bots
  stay on the post.
- Cover holds are short (3.4) and shrink with each repeat.
- React lasts at most 4 s; then the cover goal's calm timers send the bot
  back to the objective (`COVER_CALM` 2.5 s).
- Expected: kills per minute drop (61.5 on normal today), matches get a
  little longer (today 4.1 min on normal). That is welcome under your
  decision that length comes from the systems. Gates in section 4 keep
  captures and objective time from collapsing.

### 3.10 Difficulty ladder

New fields in `BotProfile` (`profile.rs`, overridable in
`assets/difficulty.ron`). No level changes vision, hearing ranges, the
rifle, health or bolt speed.

| Field | easy | normal | hard | elite |
|---|---|---|---|---|
| `startle` (s, uniform range) | 0.25-0.45 | 0.12-0.25 | 0.08-0.18 | 0.06-0.14 |
| `react_chance` | 0.55 | 0.85 | 0.95 | 1.0 |
| `react_radius` unknown / known (m) | 8 / 12 | 10 / 16 | 10 / 16 | 12 / 18 |
| `alert_reaction` (s, range) | 0.4-0.8 | 0.2-0.45 | 0.15-0.35 | 0.12-0.3 |
| `callout_delay` (s) | 1.0 | 0.6 | 0.45 | 0.35 |
| `suppress_gain` (x on suppression) | 1.3 | 1.0 | 0.85 | 0.7 |
| `first_peek` (s, range at Danger) | 1.0-2.0 | 0.4-1.0 | 0.3-0.8 | 0.25-0.6 |
| `slide_chance` | 0 | 0.3 | 0.6 | 0.8 |
| `push_chance` | 0 | 0.3 | 0.6 | 0.8 |
| `investigate` (x on the chance) | 0.5 | 1.0 | 1.0 | 1.0 |
| `revenge` (s) | 4 | 7.5 | 7.5 | 7.5 |
| `cover_chance` (exposed only) | 0.4 | 0.7 | 0.9 | 1.0 (unchanged) |

Easy bots still react, later and less often, so they read as soldiers, not
statues. The Halo play-test finding applies: players rate tougher enemies
as smarter, so the gap between levels should show in timing, not in whether
the behaviour exists.

### 3.11 Randomness and hysteresis

- Every delay (startle, alert, callout, role stagger, peek) is drawn per bot
  from its own stream. No two squad members react on the same tick more than
  10% of the time (gate G9).
- Reactions are mixed by role (3.6) and by `react_chance`: some move, some
  shoot.
- Threat levels have enter and leave thresholds (3.1). React re-triggers at
  most once per 1.5 s (3.2). A bot switches cover only when its cover is
  flanked or a new spot scores 25% higher after at least 2 s at the old one.
  The goal hysteresis stays 0.15. Roles last at least 3 s.

### 3.12 Code map

| File | Change |
|---|---|
| `battle-sim/src/sim.rs` | Emit `NearMiss` up to 6 m (the `distance` field already tells them apart) |
| `battle-sim/src/view.rs` | `TeamView::ally_events()`; `TeamView::my_hits(id)` (the bot's own hit markers: target and zone, no position) |
| `battle-sim/src/agents.rs` | `AgentNote::Callout`, `AgentNote::Reaction { soldier, cause, delay }` for the lab |
| `battle-ai/src/perception/mod.rs` | Threat level, flyby split, sound list and sector heat, ally events, friends' fire, hit-contact distance, hurt and reloading marks |
| `battle-ai/src/brain.rs` | `Goal::React`, the displacing flag and the stop-gate rule, score fixes, revenge, investigate, push, cover hold times, slide |
| `battle-ai/src/tactics.rs` | `Purpose::React`: radius, three-ray hiding, no path toward the threat, backward cone, distance weight |
| `battle-ai/src/squad.rs` | Event-driven update, threat sectors, `THREAT_RANGE` 60 m, contact drill roles, flanker cap, drill persistence |
| `battle-ai/src/lib.rs` | Callout kinds and recipients, shouts to teammates within 30 m, team flanker count, danger areas |
| `battle-ai/src/profile.rs`, `assets/difficulty.ron` | The fields of 3.10 |
| `battle-ai/src/lib.rs` (`AiSettings`) | Per-team feature flag `reactive: [bool; 2]` for A/B runs |
| `battle-lab/src/metrics.rs`, `lib.rs`, `main.rs` | Section 4 metrics, `summary` tables, `ai_ms_p99` |
| `battle/src/hud.rs`, `soldiers.rs`, `audio.rs`, `aidebug.rs` | Callout labels and radio lines, bot flinch, voice hook, debug ring |

---

## 4. Measurement

### 4.1 New `battle-lab` metrics

The lab may use ground truth to measure (never the bots). Episodes as in
the diagnosis: a **hit episode** starts at a non-lethal hit on a bot with no
damage in the previous 5 s and runs until death or 4 s. **Hidden** means
the attacker's eye has no clear line to the victim's chest and head. An
**ally** is a living teammate within 30 m of the victim at the hit, not
already targeting the attacker.

| Metric | Definition |
|---|---|
| Victim first move | Time from the hit to the first tick moving over 2 m/s away from the hit spot, or to hidden |
| Moved in 1 s | Distance moved in the 1 s after the hit |
| Hidden or crouched-in-cover by 2 s | Share of episodes hidden, or crouched within 1.5 m of a cover spot, at +2 s (or before death) |
| Exposed seconds | Seconds visible to the attacker while alive, in the 3 s after the hit |
| Survive 3 s | Share of episodes alive at +3 s |
| Return fire | Share of victims that fire at the attacker within 3 s, and the median time; the first shot after reaching cover |
| Ally alert | Time until an ally faces within 30 degrees of the attacker, or leaves its objective goal, whichever first; median and share within 1.5 s |
| Ally fire | Share of allies firing at the attacker within 3 s |
| Squad spread | Standard deviation of the alert times within one squad for one event |
| Displacing still | Share of displacing ticks spent under 0.5 m/s with a target |
| Frozen | Cover episodes over 8 s with no shot and no move while a known threat is within 60 m |
| Cover switches | Cover spot changes per bot-minute |
| Goal shares | React, TakeCover, Investigate, Push, Suppress, objective (today's `Behaviour` plus the new goals) |
| Callouts | Per kind per minute; repeats of the same line within 30 m in 4 s (should be 0) |
| Cost | `ai_ms_p99` per tick (new) beside `step_ms_p99` |

`battle-lab summary` prints them per difficulty and team. A per-team A/B
(`reactive` on for one team, off for the other, 20 seeds each way so the
map's asymmetry cancels) is the main check of each step.

### 4.2 Gates

Normal difficulty, Mos Eisley, 40 seeds, 40-minute cap, unless noted. "Today"
is the T2 build (`a0b3054`), from the diagnosis runs or the T2 tables in
`docs/roadmap.md`.

| # | Gate | Today | Target |
|---|---|---|---|
| G1 | Victim first move after a non-lethal hit (median) | about never in 1 s | <= 0.40 s; 80% within 0.6 s |
| G2 | Moved in the 1 s after the hit (median) | 0.20 m | >= 2.5 m |
| G3 | Hidden or crouched in cover by 2 s | about 15% (16% reach their spot, 23% hidden by 4 s) | >= 60% (stretch 70%) |
| G4 | Exposed seconds in the 3 s after the hit (median, alive time) | about 1.1 s | <= 0.6 s |
| G5 | Survive 3 s after a non-lethal first hit | about 45% | >= 60% |
| G6 | Victims returning fire within 3 s | measure first | not below today - 5 points; first shot from cover <= 1.2 s after arrival (median) |
| G7 | Ally alert within 30 m: median / share within 1.5 s | 37% turn within 2 s | <= 0.9 s / >= 60% |
| G8 | Allies within 30 m firing at the attacker within 3 s | 18% within 2 s | >= 30% |
| G9 | Squad alert spread (standard deviation) / same-tick pairs | | >= 0.1 s / <= 10% |
| G10 | Displacing still with a target | 49% of cover moves | <= 15% |
| G11 | Frozen cover episodes | | < 10% |
| G12 | Cover switches per bot-minute | measure first | <= 1.2x today |
| G13 | Investigate share of bot time / pushes per match | 0.0% / none | >= 1% / >= 5 |
| G14 | Captures per minute | 0.53 (seeds 1-20), 0.60 (40 seeds) | >= 85% of today |
| G15 | Objective share of bot time | 74% | >= 55% |
| G16 | Median match length | 4.1 min | >= 4.1 min; every match ends |
| G17 | Shots fired stopped | 88% | >= 80% |
| G18 | AI cost per tick, p99 | about 4 ms | <= 4.5 ms; `step_ms_p99` within +15% |
| G19 | Omniscience audit | median 0, max 2 | the same; omniscience shots 0 |
| G20 | Determinism | | same seed, same hash; threads 0 = threads 8 |
| G21 | Win rate, normal (40 seeds) | 60% Empire | report; must stay within 40 to 60% |
| G22 | Ladder | | G1, G7 and survive-3 s monotone from easy to elite; easy G1 median >= 0.45 s |

Hard and elite win rates (85% and 95% Empire today) are reported, not gated.
Reacting bots may change them; the faction decision stays yours.

### 4.3 Scripted scenario tests (test arena)

In `battle-ai/src/tests.rs`, on `testkit::arena` with the T2 class blocks
applied (160 HP, the factions' rifles) so time to kill matches Mos Eisley.
The shooter is a `testkit::Script` agent with perfect aim that cannot die
(a test-only health override); bots are placed with `testkit::place`. Ten
seeds each; a pass needs the stated share. These run without the install,
so they guard every later change.

| # | Scenario | Pass |
|---|---|---|
| A1 | Squad of 4 walking to `cp2` in the open; the shooter appears 30 m to the side and taps bot A every 0.45 s | A starts moving to cover within 0.5 s in >= 8/10; >= 3 of 4 face within 30 degrees of the shooter by 1.5 s (median); >= 2 of the 3 allies leave the objective walk within 2 s; an ally fires at the shooter within 3 s in >= 7/10; alert times not identical (spread >= 0.1 s) |
| A2 | The same, shooter behind the squad | A turns or moves within 0.5 s in >= 8/10; A is hidden or breaks the line within 2.5 s in >= 6/10; allies face the shooter within 1.5 s in >= 60% |
| A3 | A lone bot, the block's cover 6 m away, shooter 30 m in front and to the side | Hidden within 2.0 s in >= 8/10; first move <= 0.4 s (median); still for at most 0.3 s in total during the move; peeks and fires within 2.5 s of arriving |
| A4 | A lone bot in the open, no cover within 16 m | Not standing still at +0.5 s (crouched, strafing or moving across the line) in >= 9/10; returns fire within 1.5 s in >= 7/10; never moves toward the shooter for more than 2 m |
| A5 | Near misses only, from behind (bursts 1.6 m beside the head) | Faces the shooter or moves to cover within 1 s in >= 8/10; walking to the objective at full speed at +1.5 s in 0/10 |
| A6 | Allies fight 25 m away behind the long wall (no line) | Bot reaches Alert and faces within 45 degrees of the fight within 1.0 s in >= 8/10; stops sprinting; its contacts are never nearer the truth than the hearing error allows |
| A7 | Fairness: shooter silent and unseen hits a wall 10 m from the bot | No React, no turn toward the shooter's true position |
| A8 | Unit test: contacts from ally events and callouts | Never carry `shooter` or `from`; error never smaller than the victim's +-15 degrees at the estimated distance |

App scripts for screenshots (`crates/battle/scripts/r1_contact.txt`,
`r1_ally.txt`; shots under `out/r1/`): the player opens fire on a squad at
30 m on Mos Eisley and shoots at 0.2, 0.5, 1, 2 and 3 s, then the same from
behind a squad.

---

## 5. Out of scope (later milestones)

- Lean and lean-peeking bots (T4), prone (T8), downed and revive (T3), the
  medic (T6).
- Careful movement: sight table (B2), wall hugging and always-on exposure
  (B3), formations (B4), Safe/Alert/Combat travel states beyond R1's
  reactive Alert (B5), watch sectors (B6), corners (B7), crossings (B8),
  bounding (B9). R1's Alert is the reactive part of B5; T5 builds the rest
  on it.
- Grenades and smoke, flushing with explosives, shooting an enemy's
  destructible cover (Halo 2's "presearch"); destructible scenery
  (`docs/design/destruction-options.md`, tiers 2 and 3 come after R1).
- Voice lines (a hook only), morale (Days Gone's confidence levels), player
  squad orders, positional sound for the player.
- Any weapon, health or ticket change; fixing faction balance.

---

## 6. Order of work inside R1

Each step is measured (A/B, 20 seeds each way, plus the scenario tests)
before the next. About 2 to 3 weeks with your play-tests.

| Step | Contents | Check |
|---|---|---|
| R1.0 Baseline | Lab metrics of 4.1, scenario harness (A1 to A8, failing where expected), `reactive` flag, `ai_ms_p99`, a baseline run of today's build at every difficulty | Today's numbers recorded in this document |
| R1.1 Move or shoot | Displacing flag, stop gate rule (3.3), score fixes (3.4), near-miss rethink | G10, G2; a quick win on its own |
| R1.2 Contact reaction | Threat and suppression (3.1), `Goal::React`, `Purpose::React`, cover hold times | G1 to G5, A3 to A5, A7 |
| R1.3 Allies | Ally events, friends' fire, callouts and shouts, squad drill, danger areas, sound list | G7 to G9, A1, A2, A6, A8 |
| R1.4 Trying harder | First peek, revenge, investigate, push, flanker cap, dangerous enemies | G6, G13 |
| R1.5 Tells | Labels, radio lines, voice hook, flinch, slide, debug ring | App scripts; your play-test |
| R1.6 Ladder and pace | Difficulty tuning, randomness, all gates at every level, baselines blessed, docs | G11 to G22 |

## 7. Questions for your play-test

- Do bots now read as soldiers under fire: do they scatter to cover, shout,
  and come back shooting?
- Is the pressure right when you open fire on a squad: too much (every bot
  turns on you at once) or still too little?
- Are the text callouts useful or noise? Should enemy callouts show?
- Easy: should easy bots react this much, or stay clumsier?
- Return fire against hiding: bots now hide more and shoot back less in
  the first 3 s (section 14 of `s2-bots.md`). Which way should it lean?
- Hard and elite: posts now rarely change hands (elite: one flip per 10
  minutes on the median). Is a static, defensive hard and elite fine, or
  should better bots attack harder?
- Are the callout labels readable now (dark plate, pushed clear of the
  post markers), and does the flinch read when you hit a bot at 25 m?
- Destruction (`docs/design/destruction-options.md`): which tier first,
  now that bots lean on cover?

---

## 8. Sources

- Ocio Barriales, *You had me at AAAAHHH: on the importance of reactions in
  game AI*, Game AI Pro Online 2021, ch. 11.
- Rabin, *Agent Reaction Time: How Fast Should an AI React?*, GAIP2 ch. 5.
- Orkin, *Combat Dialogue in FEAR: The Illusion of Communication*, GAIP2
  ch. 2; *Three States and a Plan: The AI of F.E.A.R.*, GDC 2006.
- Welsh, *Crytek's Target Tracks Perception System*, GAIP1 ch. 31.
- Walsh, *Modeling Perception and Awareness in Splinter Cell Blacklist*,
  GAIP2 ch. 28.
- Wetzel and Anderson, *What You See Is Not What You Get: Player Perception
  of AI Opponents*, GAIP3 ch. 4.
- McIntosh, *Human Enemy AI in The Last of Us*, GAIP2 ch. 34.
- Karlsson, *Squad Coordination in Days Gone*, GAIP Online 2021 ch. 12.
- Butcher and Griesemer, *The Illusion of Intelligence*, GDC 2002 (Halo).
- Beij and Straatman, *Killzone's AI: Dynamic Procedural Tactics*, GDCE 2005.
- Millikan et al., *Suppression of Dismounted Soldiers*, MODSIM 2013 (CAEn).
- Halo 2 AI Behavior List (Microsoft Learn, MCC modding docs).
- ReGameDLL_CS (the CS 1.6 / Condition Zero bot): `cs_bot.cpp`,
  `cs_bot.h`, `cs_bot_event.cpp`, `cs_bot_listen.cpp`, `bot_util.cpp`.
- Arma Reforger scripts 1.1.0.42: `SCR_AIThreatSystem`,
  `SCR_AIDangerReaction_WeaponFired`, `SCR_AIDangerReaction_DamageTaken`,
  `SCR_AICombatMoveLogic_HideFromUnknownFire`,
  `SCR_AICombatMoveLogic_HideFromThreatSystem`,
  `SCR_AIObserveThreatSystemBehavior`, `SCR_AIGetCoverIdleDuration`,
  `SCR_AIGroupPerception`.
