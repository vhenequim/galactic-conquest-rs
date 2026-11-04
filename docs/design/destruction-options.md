# Options: destructible scenery on Mos Eisley

You wrote after the play-test: "Also, I think making destructable scenarios better". We read that as: battles would be better if parts of the map could be shot or blown apart. This page gives you options, not a plan. Nothing here is built yet.

**Short answer.** Mos Eisley in the original game has almost nothing destructible. Only 11 laser turrets, 3 barge turrets, 10 health droids and 10 ammo droids can be destroyed. The houses, walls and towers are plain scenery with no "destroyed" models. So "more destruction" mostly means things we add ourselves. The cheap and safe part is cosmetic: better hit effects and dust. Breakable light cover (tents, junk piles, droids, maybe the moisture vaporators), broken mainly by thermal detonators, fits a Star Wars blaster game well. It costs about as much as one of the larger tactical milestones, because bots must understand cover that disappears. Blasters shooting through walls and blowing holes in buildings do not fit this map or this game.

---

## 1. What the original game data offers

Everything below was read from your install with our own tools (`gctool odf`, `gctool battle --verbose`, `gctool models --list`) and a small scratch probe. Outputs are in `out/rb/destruction/` (not committed).

### 1.1 Destructible objects on Mos Eisley (Conquest)

The original engine has three classes of objects with health: `destructablebuilding` (destructible scenery), `armedbuilding` (turrets) and `powerupstation` (health and ammo droids). (`destruct` is a weapon class, the remote droid's self-destruct, not scenery.) **There is not a single `destructablebuilding` on Mos Eisley.** What can be destroyed:

| Object | Count | Health | When destroyed | Explosion |
|---|---|---|---|---|
| Laser turret (`tur_bldg_laser`) | 11 | 800 | Explodes and becomes a build zone that an engineer can rebuild (`com_prop_buildzone`). Sparks below 50% health, smoke below 30%. | `tur_bldg_laser_exp`: 30 damage in 3 m, 9 small chunks (`com_smallchunk1`) |
| Barge turret (`tur_bldg_tat_barge`) | 3 | 400 | Explodes | `com_weap_bldg_gunturret_exp` |
| Health droid (`com_item_healthrecharge`) | 10 | 200 | Swaps to a wrecked model (`com_item_healthrecharge_dst`) | `com_inf_rechargedroid_exp`: 20 damage in 2 m, 5 small chunks |
| Ammo droid / GONK (`com_item_weaponrecharge`) | 10 | 80 | Swaps to a wrecked model (`com_item_weaponrecharge_dst`) | same as the health droid |

In our game today all four are only scenery. The turrets cannot be used, and the droids do not heal or refill ammo.

### 1.2 Other props that could be made destructible (not destructible in the original)

| Prop | Count | Size (m) | What it is | Cover points behind it |
|---|---|---|---|---|
| Moisture vaporator (`tat_prop_evaporator`) | 43 | 2 x 6 x 2 | The iconic tall vaporator | 155 |
| Market tent / awning (`tat2_bldg_tent1`) | 18 | 6 x 4 x 4 | Cloth over a frame | 61 |
| Ship scrap (`tat2_prop_prop1`) | 18 | 1.3 x 3.4 x 1.8 | Wreck part | 50 |
| Crawler wheel (`tat2_prop_prop2`) | 12 | 0.5 x 5 x 3 | Standing tread piece | 1 |
| Ship scrap, large (`tat2_prop_prop3`) | 4 | 3 x 4 x 3 | Wreck part | 20 |
| Junk pile (`tat2_prop_prop4`) | 7 | 2.8 x 2.2 x 1.7 | Jawa junk | 19 |

There are no crates, market stalls or landspeeders on this map. The sail barge, the crashed ship and the Jawa junkyard are single large pieces of scenery and would make poor breakables.

For scale: our navigation finds **3,594 cover points** on Mos Eisley. Turrets and droids hold 74 of them (2%). Tents and junk add 151 (4%). The vaporators alone hold another 155 (4%). Most cover is the walls of houses (`medium1`, `small1`, `large1`), the docking bay, the cantina and the long 40 m walls.

### 1.3 What other maps would offer later

The data has real destructible scenery elsewhere, with wrecked models and flying chunks: the Kashyyyk sea-wall doors (5,000 health, 5 chunks), the Kashyyyk mechanical doors (120), the Yavin blast door, the Mygeeto shield generators, space crates and consoles. If we add those maps, a tier-2 system would load them almost for free.

### 1.4 What the original thinks blasters should do to scenery

Each projectile has a `BuildingScale`. Blaster rifles have **0.1**: a bolt does a tenth of its damage to buildings. Thermal detonators and rockets have **1.0**. So in the original, blasters barely scratch scenery and explosives break it. With our T2 rifles (60 damage per E-11 bolt, 75 per A280 bolt), a GONK would take 11 to 14 bolts, a health droid 27 to 34 and a turret 107 to 134. One thermal detonator (450 damage within 4.5 m, falling off to 6.5 m) wrecks a droid, and two kill a turret. These are the original's numbers. Using them does not change any weapon damage, spread or health from T1/T2.

---

## 2. What changing the map at run time costs in our engine

Today the whole map is fixed after loading, and several systems rely on that. We measured each one on Mos Eisley, in a release build:

| System | How it works today | What destruction needs | Cost |
|---|---|---|---|
| **Collision** (`battle-sim`, `SceneWorld`) | 1,958 shapes that stop bodies and 1,449 that stop bolts, in two parry3d BVHs, built once in 14 ms and shared read-only by the sim, the bots and the lab | Shapes that belong to a destructible object must be able to switch off. Two ways: (a) each such shape remembers its object, and queries skip objects that are destroyed (a small "still standing" list, checked only when a ray touches one of those shapes); (b) rebuild the whole world and swap it in (14 ms each time, a visible hitch, and the bots' copy must change in step). | (a) recommended: small and fast. Collider ownership is already known at load (`Owner::Instance`); it is only dropped when shapes are built. |
| **Determinism and state hash** | `Match::step` is pure; `state_hash` covers soldiers, bolts, posts and tickets | Object health and destroyed flags become match state, changed only inside `step` and added to the hash. Flying debris must stay a drawing-only effect, never physics in the sim. | Small. The only risk is debris physics, which we avoid. |
| **Navigation** (`battle-nav`) | 0.5 m grid, corridor graph and cover points, built in **486 ms on all cores** (a cached load takes 11 ms) | A destroyed prop opens ground and removes cover. Rebuilding everything per event is far too slow. Instead, build once *as if every breakable were gone*, then mark the cells under each breakable as "blocked while it stands". Tag each cover point with the object that makes it, so it switches off when that object breaks. The cache key must include the list of breakables. | Medium. All of it is done at build time; at run time it is a flag check. |
| **Bot perception** (sight rays) | `clear_line` against shapes that stop bolts | Comes free with collision (a): rays pass through destroyed objects. | Nothing extra. |
| **Bot decisions** (cover, peeks, squads) | Cover, peek spots and exposure assume walls never move | Bots must notice that their cover is gone and move at once. They must avoid cover that is about to go (a lit detonator, a tent being shredded). They may choose to blow up an enemy's cover. | **The largest part.** This is AI work of the same kind as T5/T7. |
| **Fair knowledge** (omniscience audit) | Bots know static map geometry, public post state and what they perceive | Fair rule: a bot learns that an object is destroyed only when it sees it, hears the explosion within hearing range, or gets a delayed team callout. Until then its memory may still count the old cover. The audit gets a new check: "used a destroyed state it never perceived". | Medium. It must stay at about 0 notes. |
| **Lab** (`battle-lab`) | Headless matches, metrics and baselines | Keeps working, since nothing needs rendering. New metrics: objects destroyed per match, cover points lost, deaths within 3 s of losing cover. The baselines need a new run. | Small. |
| **Drawing** (`battle` app) | Each map instance is its own entity with child meshes; impacts already spawn sparks and up to 160 scorch decals | Swap the model (droids have wrecked models) or hide it. Spawn chunks, smoke and dust (drawing only). Impact events must say which object was hit and what it is made of. The original classes carry a `FoleyFXGroup` (stone, metal, wood) we can use. | Small to medium. |

**In one line:** collision, determinism, sight and the lab are cheap if destructible objects are a small, known list switched by flags. Navigation is medium if both states are built up front. Teaching bots to live with disappearing cover is the real cost.

---

## 3. What could damage scenery

- **Blasters (today).** Following the original (10% damage to buildings), blasters should leave marks and break only flimsy things: tent cloth, a GONK. If a rifle can chew through every crate, the cover you just found is never safe, and the bots' cover logic has to account for it everywhere.
- **Thermal detonators (planned, brainstorm idea 15, "M").** These are the natural breaker. Their job is already to flush campers, and wrecking the junk pile someone hides behind is the same job, made visible. The original numbers above already give sensible results.
- **Later classes (S3).** The rocketeer's launcher (500 damage, `BuildingScale` 1.0) and the engineer's detpack, with the officer's time bomb, are in the original data. The engineer also rebuilds turrets in the original.

---

## 4. What other shooters do, and what fits us

| Game | What it does | Fit for a Star Wars blaster game on a fixed 2005 map |
|---|---|---|
| **Rainbow Six Siege** | Soft walls and floors are designed to break; bullets open sightlines; breach charges; walls can be reinforced. The core of the game. | **Poor.** Every map is built for it, with special materials and fracture art. Mos Eisley has neither, and bots would need breach tactics. |
| **Battlefield: Bad Company 2** | Pre-broken building parts; walls blow out and whole houses collapse under explosives | **Poor for buildings.** Needs fracture art per building. A good model for *explosives-only* damage, though. |
| **The Finals** | Server-side physics destruction of whole buildings | **No.** Far beyond our scope, and the physics would have to be deterministic. |
| **Teardown** | Everything is made of voxels | **No.** It would mean a different engine and a different map. |
| **Insurgency: Sandstorm** | Bullets go through thin materials (wood, sheet metal) with damage loss; little real destruction | **Partly.** "Soft cover" (it hides you but does not stop bolts) fits the tents. |
| **CS2** | Wallbangs: each gun has penetration power, each material resists differently, damage drops | **Poor.** Only 3.7% of chest-height shots on Mos Eisley hit anything 0.3 m thick or thinner, and those are mostly vaporators, tents and scrap. House walls are 0.3 to 0.6 m or solid. Blaster bolts also splash on surfaces in Star Wars; they do not drill through. |
| **Star Wars Battlefront (2005, 2015, 2017)** | Fixed maps. Only objectives, turrets, droids and a few props break. Strong impact effects. | **This is our baseline.** Add a little on top of it, chosen with care. |

---

## 5. The options, in tiers

Sizes use the brainstorm's scale (S about a few days, M about a week, L two to three weeks, XL more). They include lab checks, not your play-test time.

### Tier 1: Hit marks, dust and debris (cosmetic)

- **What you see.** Each surface reacts the way its material would. Adobe walls puff sand dust and chip. Metal scrap sparks and rings. Cloth flutters and shows burn holes. Scorch marks are bigger and last longer. Near misses kick dust on the player's screen.
- **Gameplay effect.** None directly. Gunfire reads better, though: you can see where fire is coming from and where it lands. That makes being shot at feel scarier, the "suppression" feel from the brainstorm.
- **What it touches.** The `battle` app (`effects.rs`, `combat.rs`), plus one extra field on the sim's `Impact` event (which object was hit). That field is not part of the state hash. No AI, no nav, no lab change.
- **Size.** S.
- **Risks.** Almost none. Frame time with many particles (we already cap decals at 160).

### Tier 2: The original's breakables (turrets, health and ammo droids)

- **What you see.** Droids spark and smoke, blow up and leave the original wreck. Turrets explode with chunks and leave a build zone.
- **Gameplay effect.** Small for now: none of these do anything in our game yet. It becomes meaningful when droids give health and ammo (ammo scarcity, idea 10, and the medic, T6) and when turrets can be used. Then "deny the enemy's GONK" becomes a real decision.
- **What it touches.** The sim (object health and destroyed flags in `Match`, in the hash), collision (option (a) above), 74 cover points switched off by flags, drawing. Bots mostly ignore these objects at first.
- **Size.** M, building the base system that tiers 3 and 4 reuse.
- **Risks.** Low. Few objects, all small.

### Tier 3: Breakable light cover (tents, junk, optionally vaporators)

- **What you see.** Tent cloth shreds under fire and the tent collapses. A thermal detonator scatters a junk pile into chunks. If you choose them, vaporators topple or burst with a hiss of steam.
- **Gameplay effect.** This is the real tactical change. Cover becomes temporary, so camping behind junk is risky. Grenades flush people out, and sightlines open over a match. Bots must react: "my cover is breaking, move now". That ties in with what you saw in the play-test, bots not reacting when they are shot.
- **What it touches.** Everything in section 2: sim, collision, nav built in both states, cover tags, bot decisions (leave dying cover, avoid it, maybe blow up enemy cover), the fair-knowledge audit, and lab metrics and baselines. The destroyed looks are new: the data has no wrecked tents or junk, so we build them from the original small and medium chunk models, scorch decals and hiding or squashing the model.
- **Size.** L with tents and junk (59 objects, 151 cover points). Vaporators (43 objects, 155 cover points) add little code, but they change the map's balance much more.
- **Risks.** Bot quality. If bots handle lost cover badly, the game feels worse, not better, and that is the area you just said is weakest. Match length and balance shift; we measure them in the lab and do not fix them by changing weapon numbers. Breakables come back each round only if you want that (see the questions).

### Tier 4: Bolts through thin materials, or "soft cover"

- **What you see.** Either bolts punch through thin material and lose damage (CS2, Insurgency), or the lighter version: tents and cloth *hide* you but do not *stop* bolts.
- **Gameplay effect.** Few places qualify on this map (3.7% of shots, mostly the props above). The soft-cover version adds a nice "concealment is not cover" lesson.
- **What it touches.** Collision would need a third kind of shape, "blocks sight, not bolts", which today are always the same set. Bot perception and the omniscience rules get delicate: a bot firing through cloth at a target it cannot see may only use a sound or a callout, never the true position.
- **Size.** M for soft cover. L for real penetration with material tables.
- **Risks.** Real wallbangs by bots feel like cheating to players, and they are where omniscience bugs hide. Real penetration is not recommended. Soft cover for tents is optional.

### Tier 5: Breaching walls and destroying buildings

- **What you see.** Thermal detonators blow holes in walls; houses lose walls or collapse (Siege, Bad Company).
- **Gameplay effect.** Large: new routes and sightlines, and attackers create their own doors.
- **What it touches.** Everything, plus art we do not have. No Mos Eisley building has a damaged model or chunks, and the house collision meshes are single pieces (34 `medium1` houses use 204 shapes). We would need cut meshes or new models per building type, run-time navigation rebuilds of interiors, and breach tactics for bots.
- **Size.** XL and beyond (months), with new art.
- **Risks.** Very high, and it pulls attention from the shooter and the bots. The original game did not do this either. Not recommended for Mos Eisley.

---

## 6. Recommendation

1. **Do Tier 1 now, or whenever a gap appears.** It is cheap, touches no AI, and makes gunfire read and feel better.
2. **Do not start Tiers 2 and 3 before the bots react well to being shot.** Your play-test says bots do not react, do not help each other and do not seek cover. Breakable cover makes all of that harder and more visible. Fix those first.
3. **Then build Tiers 2 and 3 together with thermal detonators**, as one milestone ("Explosives and breakable light cover", about L to XL in total):
   - Blasters only mark scenery and shred tent cloth. Explosives break junk, droids and turrets, using the original health values and the original 10% building scale for blasters.
   - Start with tents, junk and droids (about 80 objects, about 5% of cover). Add vaporators only if the lab and your play-test like the first round.
   - Bots learn: "leave cover that is breaking", "avoid a lit detonator", and later "throw a detonator at a camper's cover". All of it under the fair-knowledge rules, with the omniscience audit at about 0.
4. **Skip real wall penetration and wall breaching on Mos Eisley.** Revisit breaching only for a future map whose original data has destructible doors and walls (Kashyyyk, Yavin), where the art already exists.

## 7. Questions for you

1. **Which tier, and when?** Is "Tier 1 now, Tiers 2 and 3 with thermal detonators after the bot fixes" right for you, or do you want destruction sooner?
2. **What breaks?** Tents and junk only, or also the moisture vaporators (iconic, but they hold 155 cover points across the map)?
3. **What can blasters break?** (a) Only marks plus tent cloth, explosives for the rest (recommended, as in the original); (b) blasters can slowly break all light cover; (c) explosives only, blasters never.
4. **Do broken things come back?** (a) Never during a match; (b) after a while; (c) engineers rebuild turrets, as in the original. The rest stays broken.
5. **Should bots destroy cover on purpose** (throw a detonator at a player hiding behind junk), or only react when their own cover breaks?
6. **Soft cover for tents** (hides you, does not stop bolts): yes or no?
