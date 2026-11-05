//! The Clone Wars in a match (`docs/design/clone-wars.md` 3, 4 and 11.2).
//!
//! On the CW arena (no install needed): one class per soldier from the
//! era, the B2's head taken at half, half tickets for a B1, call signs, the
//! B2 that neither sprints nor crouches, swapped posts.
//!
//! From the player's install (skipped with a note without one): the class
//! blocks over the real unit numbers of `tat2c_con` (with the B1 as an
//! extra class), their per-model rigs, and the B2's fire point against the
//! model it was measured on.

use std::sync::Arc;

use battle_scene::LoadOptions;
use battle_sim::classes::{ClassRig, ClassSpec, damage_taken};
use battle_sim::events::{EndReason, MatchEvent};
use battle_sim::hitbox::Zone;
use battle_sim::scripted::Fixed;
use battle_sim::setup::HitboxMode;
use battle_sim::soldier::yaw_pitch_of;
use battle_sim::tuning::{B2_FIRE_FORWARD, B2_FIRE_POINT, SimTuning};
use battle_sim::{Era, Match, MatchConfig, MatchOverrides, MatchSetup, SceneWorld, SoldierId, SoldierInput, TeamId};
use glam::{Vec2, Vec3};
use soldier::{HitboxRule, LoadSettings};

const CLASSES: [&str; 3] = ["rep_inf_ep3_rifleman", "cis_inf_marine", "cis_inf_rifleman"];
const CLONE: &str = "rep_inf_ep3_rifleman";
const B1: &str = "cis_inf_marine";
const B2: &str = "cis_inf_rifleman";

/// A Clone Wars match on the CW arena (mannequin hitboxes), set up from
/// the era with `o`; nobody spawns unless placed.
fn cw_arena(o: MatchOverrides) -> Match {
    let scene = Arc::new(battle_scene::test_arena_cw());
    let world = Arc::new(SceneWorld::build(&scene));
    let setup = MatchSetup::from_era(&scene, &Era::clone_wars(), &o, false).unwrap();
    let config = MatchConfig { hitboxes: HitboxMode::Mannequin, ..Default::default() };
    Match::new(scene, world, SimTuning::default(), setup, config, Vec::new())
}

/// One clone (soldier 0) and one CIS squad of 5: four B1s (ids 1 to 4)
/// and the B2 (id 5).
fn clone_and_squad() -> Match {
    cw_arena(MatchOverrides { units: "rep=1,cis=5".parse().unwrap(), ..Default::default() })
}

fn idle(m: &Match) -> Fixed {
    Fixed { inputs: vec![SoldierInput::default(); m.soldiers().len()], spawn: vec![None; m.soldiers().len()] }
}

fn class_of(m: &Match, id: SoldierId) -> &str {
    &m.classes()[m.soldier(id).unwrap().class].class
}

/// The shooter aims down sights at `aim_at` (relative to the target's
/// feet) from 8 m and fires `shots` single shots a quarter second apart;
/// the `Damaged` events (zone, amount, killed).
fn shoot(m: &mut Match, shooter: SoldierId, target: SoldierId, aim_at: Vec3, shots: usize) -> Vec<(Zone, f32, bool)> {
    let target_feet = Vec3::new(0.0, 0.0, -2.0);
    m.debug_place(target, target_feet, 0.0, 0.0);
    m.debug_place(shooter, Vec3::new(0.0, 0.0, 6.0), 0.0, 0.0);
    let mut agents = idle(m);
    agents.inputs[shooter.index()] = SoldierInput { ads: true, ..Default::default() };
    for _ in 0..60 {
        m.step(&mut agents);
    }
    let mut out = Vec::new();
    for _ in 0..shots {
        let s = m.soldier(shooter).unwrap();
        let (yaw, pitch) = yaw_pitch_of(target_feet + aim_at - s.eye());
        m.debug_place(shooter, s.mover.feet, yaw, pitch);
        for _ in 0..30 {
            m.step(&mut agents);
        }
        agents.inputs[shooter.index()] = SoldierInput { ads: true, fire: true, ..Default::default() };
        let mut events: Vec<MatchEvent> = m.step(&mut agents).to_vec();
        agents.inputs[shooter.index()] = SoldierInput { ads: true, ..Default::default() };
        for _ in 0..20 {
            events.extend(m.step(&mut agents).iter().cloned());
        }
        out.extend(events.iter().filter_map(|e| match *e {
            MatchEvent::Damaged { target: t, zone, amount, killed, .. } if t == target => Some((zone, amount, killed)),
            _ => None,
        }));
    }
    out
}

#[test]
fn the_era_puts_one_class_on_each_soldier() {
    let m = cw_arena(MatchOverrides::default());
    assert_eq!(m.soldiers().len(), 49);
    let names: Vec<&str> = m.classes().iter().map(|c| c.class.as_str()).collect();
    assert_eq!(names, [CLONE, B1, B2]);
    let count = |c: &str| m.soldiers().iter().filter(|s| class_of(&m, s.id) == c).count();
    assert_eq!((count(CLONE), count(B1), count(B2)), (24, 20, 5));
    // The B2 last in each squad of 5, and each class's numbers.
    for n in 0..25u16 {
        let id = SoldierId(24 + n);
        assert_eq!(class_of(&m, id) == B2, n % 5 == 4, "CIS soldier {n}");
    }
    let b2 = m.soldier(SoldierId(28)).unwrap();
    assert_eq!((b2.max_health, m.soldier(SoldierId(24)).unwrap().max_health), (265.0, 120.0));
    assert_eq!(m.soldier(SoldierId(0)).unwrap().max_health, 160.0);
}

/// A DC-15A on a B2 (`clone-wars.md` 3.4): a head hit counts half (93.75),
/// a torso hit 75, and the fourth torso hit kills (265 HP).
#[test]
fn a_dc15a_headshot_does_half_on_a_b2() {
    let (clone, b2) = (SoldierId(0), SoldierId(5));
    let mut m = clone_and_squad();
    assert_eq!((class_of(&m, clone), class_of(&m, b2)), (CLONE, B2));
    assert_eq!(shoot(&mut m, clone, b2, Vec3::new(0.0, 1.68, 0.0), 1), [(Zone::Head, 93.75, false)]);
    let mut m = clone_and_squad();
    let torso = shoot(&mut m, clone, b2, Vec3::new(0.0, 1.2, 0.0), 4);
    assert_eq!(
        torso,
        [(Zone::Torso, 75.0, false), (Zone::Torso, 75.0, false), (Zone::Torso, 75.0, false), (Zone::Torso, 75.0, true)]
    );
    // On a B1 the same headshot is the full 187.5: one tap.
    let mut m = clone_and_squad();
    assert_eq!(shoot(&mut m, clone, SoldierId(1), Vec3::new(0.0, 1.68, 0.0), 1), [(Zone::Head, 187.5, true)]);
}

/// Kills one soldier through the death region under the arena; this
/// tick's events.
fn drop_dead(m: &mut Match, agents: &mut Fixed, id: SoldierId) -> Vec<MatchEvent> {
    m.debug_place(id, Vec3::new(0.0, -18.0, 0.0), 0.0, 0.0);
    let ev = m.step(agents).to_vec();
    assert!(ev.iter().any(|e| matches!(e, MatchEvent::Killed { victim, .. } if *victim == id)), "{ev:?}");
    ev
}

fn tickets_events(ev: &[MatchEvent]) -> Vec<(TeamId, u32)> {
    ev.iter()
        .filter_map(|e| match *e {
            MatchEvent::Tickets { team, left } => Some((team, left)),
            _ => None,
        })
        .collect()
}

/// Half tickets in a match (`clone-wars.md` 4.2): a B1 costs the CIS half
/// a ticket, a B2 or a clone a whole one; the count shown is rounded up.
#[test]
fn a_b1_death_costs_half_a_ticket() {
    let mut m = cw_arena(MatchOverrides {
        units: "rep=1,cis=5".parse().unwrap(),
        tickets: "150".parse().unwrap(),
        ..Default::default()
    });
    let mut agents = idle(&m);
    let ev = drop_dead(&mut m, &mut agents, SoldierId(1));
    assert_eq!((m.conquest().halves[1], m.conquest().tickets[1]), (299, 150));
    assert!(tickets_events(&ev).is_empty(), "{ev:?}");
    let hash_odd = m.state_hash();
    let ev = drop_dead(&mut m, &mut agents, SoldierId(2));
    assert_eq!((m.conquest().halves[1], m.conquest().tickets[1]), (298, 149));
    assert_eq!(tickets_events(&ev), [(TeamId::TWO, 149)]);
    assert_ne!(hash_odd, m.state_hash());
    let ev = drop_dead(&mut m, &mut agents, SoldierId(5));
    assert_eq!((m.conquest().halves[1], m.conquest().tickets[1]), (296, 148), "a B2: a whole ticket");
    assert_eq!(tickets_events(&ev), [(TeamId::TWO, 148)]);
    let ev = drop_dead(&mut m, &mut agents, SoldierId(0));
    assert_eq!((m.conquest().halves[0], m.conquest().tickets[0]), (298, 149), "a clone: a whole ticket");
    assert_eq!(tickets_events(&ev), [(TeamId::ONE, 149)]);
    // One ticket left: two B1 deaths end it.
    let mut m = cw_arena(MatchOverrides {
        units: "rep=1,cis=5".parse().unwrap(),
        tickets: "cis=1".parse().unwrap(),
        ..Default::default()
    });
    let mut agents = idle(&m);
    drop_dead(&mut m, &mut agents, SoldierId(1));
    assert!(m.outcome().is_none());
    drop_dead(&mut m, &mut agents, SoldierId(2));
    let o = m.outcome().expect("over");
    assert_eq!((o.winner, o.reason), (Some(TeamId::ONE), EndReason::Tickets));
}

fn digits(s: &str, prefix: &str, n: usize) -> bool {
    s.strip_prefix(prefix).is_some_and(|d| d.len() == n && d.bytes().all(|b| b.is_ascii_digit()))
}

/// Call signs from each class (`clone-wars.md` 8.2): CT- and 4 digits,
/// B1- and B2- and 3, unique in a match and the same for the same seed.
/// The GCW keeps IMP-01 and ALL-01.
#[test]
fn soldiers_carry_their_class_call_signs() {
    let names = |seed: u64| -> Vec<String> {
        let m = cw_arena(MatchOverrides {
            seed: Some(seed),
            units: "rep=24,cis=34".parse().unwrap(),
            ..Default::default()
        });
        m.soldiers()
            .iter()
            .map(|s| {
                let (prefix, n) = match class_of(&m, s.id) {
                    CLONE => ("CT-", 4),
                    B1 => ("B1-", 3),
                    _ => ("B2-", 3),
                };
                assert!(digits(&s.name, prefix, n), "{} plays {}", s.name, class_of(&m, s.id));
                s.name.clone()
            })
            .collect()
    };
    let one = names(1);
    let mut unique = one.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), one.len(), "{one:?}");
    assert_eq!(one, names(1));
    assert_ne!(one, names(2));
    // The GCW keeps the side and the number.
    let scene = Arc::new(battle_scene::test_arena());
    let world = Arc::new(SceneWorld::build(&scene));
    let o = MatchOverrides { units: "28".parse().unwrap(), ..Default::default() };
    let setup = MatchSetup::from_scene(&scene, &o, true).unwrap();
    let m = Match::new(scene, world, SimTuning::default(), setup, MatchConfig::default(), Vec::new());
    let gcw: Vec<&str> = m.soldiers().iter().map(|s| s.name.as_str()).collect();
    assert_eq!((gcw[0], gcw[27], gcw[28], gcw[55]), ("IMP-01", "IMP-28", "ALL-01", "ALL-28"));
}

/// The B2 walks and never ducks (`clone-wars.md` 3.3): with sprint held it
/// does not enter the sprint state and keeps its 4.2 m/s; with crouch held
/// it stands. A B1 sprints and crouches.
#[test]
fn the_b2_neither_sprints_nor_crouches() {
    let (b1, b2) = (SoldierId(1), SoldierId(5));
    let run = |id: SoldierId, input: SoldierInput| {
        let mut m = clone_and_squad();
        m.debug_place(id, Vec3::new(0.0, 0.0, 6.0), 0.0, 0.0);
        let mut agents = idle(&m);
        agents.inputs[id.index()] = input;
        let mut sprinted = false;
        for _ in 0..240 {
            m.step(&mut agents);
            sprinted |= m.soldier(id).unwrap().mover.sprinting;
        }
        let s = m.soldier(id).unwrap();
        (sprinted, Vec2::new(s.mover.velocity.x, s.mover.velocity.z).length(), s.mover.crouched)
    };
    let sprint = SoldierInput { wish: Vec2::Y, sprint: true, ..Default::default() };
    let (sprinted, speed, _) = run(b2, sprint);
    assert!(!sprinted, "the B2 never sprints");
    assert!((speed - 4.2).abs() < 0.05, "the B2 walks at {speed} m/s");
    let (sprinted, speed, _) = run(b1, sprint);
    assert!(sprinted && speed > 7.5, "the B1 sprints at {speed} m/s");
    let crouch = SoldierInput { crouch: true, crouch_pressed: true, ..Default::default() };
    assert!(!run(b2, crouch).2, "the B2 stands");
    assert!(run(b1, crouch).2, "the B1 crouches");
}

/// A post swap: each team starts from the other's posts; team numbers and
/// classes stay.
#[test]
fn swapped_posts_on_the_cw_arena() {
    let normal = clone_and_squad();
    let swapped =
        cw_arena(MatchOverrides { units: "rep=1,cis=5".parse().unwrap(), swap_posts: true, ..Default::default() });
    let owners = |m: &Match| m.conquest().posts.iter().map(|p| p.owner).collect::<Vec<_>>();
    assert_eq!(owners(&normal), [Some(TeamId::ONE), Some(TeamId::TWO)]);
    assert_eq!(owners(&swapped), [Some(TeamId::TWO), Some(TeamId::ONE)]);
    assert!(swapped.setup().swap_posts);
    assert_eq!((class_of(&swapped, SoldierId(0)), swapped.soldier(SoldierId(0)).unwrap().team), (CLONE, TeamId::ONE));
}

#[test]
fn the_clone_wars_classes_play_their_blocks_on_tat2c_con() {
    let Some(root) = swbf_assets::install::find() else {
        eprintln!("no install; skipped");
        return;
    };
    let lvl = swbf_assets::install::lvl_dir(&root);
    let options = LoadOptions { render: false, textures: false };
    let scene = battle_scene::load_battle_with_classes(&lvl, "tat2c_con", &options, &["cis_inf_marine"]).unwrap();
    let base = SimTuning::default();
    let settings = LoadSettings { hitboxes: HitboxRule::Model };
    let mut specs = Vec::new();
    for class in CLASSES {
        let a = soldier::load_soldier_with(&lvl, class, &settings).unwrap();
        let rig = Arc::new(ClassRig { rig: a.rig, hitboxes: a.hitboxes });
        specs.push(ClassSpec::new(class, &base, scene.unit(class), Some(rig)));
    }
    let [clone, b1, b2] = [&specs[0], &specs[1], &specs[2]];
    assert_eq!((clone.soldier.health, b1.soldier.health, b2.soldier.health), (160.0, 120.0, 265.0));
    assert_eq!((clone.weapon.rounds_per_second, b1.weapon.rounds_per_second), (5.0, 5.0));
    assert!((b2.weapon.rounds_per_second - 4.0).abs() < 0.01, "{}", b2.weapon.rounds_per_second);
    assert_eq!((clone.damage.base, b1.damage.base, b2.damage.base), (75.0, 85.0, 90.0));
    assert_eq!(
        [clone, b1, b2].map(|c| c.weapon.name.as_str()),
        ["DC-15A blaster rifle", "E-5 blaster rifle", "B2 wrist blaster"]
    );
    assert_eq!([clone, b1, b2].map(|c| c.movement.run_speed), [7.0, 6.3, 4.2]);
    // Every rig has a head (the B1's skull and snout are two capsules, the
    // B2's flat dome too); the B2 takes half of a DC-15A headshot.
    for (c, heads) in [(clone, 1), (b1, 2), (b2, 2)] {
        let rig = c.rig.as_ref().unwrap();
        let n = rig.hitboxes.capsules.iter().filter(|k| k.zone == soldier::Zone::Head).count();
        assert_eq!(n, heads, "{}", c.class);
    }
    // The B2 walks: nothing faster than 4.2 m/s, and no slide.
    let m = &b2.movement;
    assert!(m.sprint_speed.max(m.strafe_speed).max(m.back_speed) <= 4.2 && m.slide_min_speed > 1e6, "{m:?}");
    let taken = &base.classes["cis_inf_rifleman"].taken;
    assert_eq!(damage_taken(&clone.damage, taken, Zone::Head, 50.0), 93.75);
}

#[test]
fn the_b2_fire_point_matches_the_model() {
    if swbf_assets::install::find().is_none() {
        eprintln!("no install; skipped");
        return;
    }
    let a = soldier::load_soldier_from_install("cis_inf_rifleman").unwrap();
    let measured = a.body_fire_point.expect("the B2 has a body fire point");
    let joint = &a.rig.skeleton.joints[measured.joint].name;
    let tuned = SimTuning::default().classes["cis_inf_rifleman"].fire_point.clone().unwrap();
    assert_eq!(&tuned.joint, joint);
    for k in 0..3 {
        assert!(
            (tuned.offset[k] - measured.offset.translation[k]).abs() < 0.002,
            "tuning {:?} against the model's {:?}",
            tuned.offset,
            measured.offset.translation
        );
    }
    assert_eq!(B2_FIRE_POINT, tuned.offset);
    // The barrel: the model's +Z of the fire point, in the joint's frame.
    let along = measured.offset.rotate([0.0, 0.0, 1.0]);
    let cos = (0..3).map(|k| along[k] * tuned.forward[k]).sum::<f32>();
    assert!(cos > 2.0f32.to_radians().cos(), "tuning {:?} against the model's {along:?}", tuned.forward);
    assert_eq!(B2_FIRE_FORWARD, tuned.forward);
}

/// The aim point on a head (`clone-wars.md` 7.1): one head capsule gives
/// its centre exactly as before; the B1's two (skull and snout) their mean.
#[test]
fn a_head_of_two_capsules_is_aimed_at_their_mean() {
    use battle_sim::hitbox::Hitbox;
    let mut m = clone_and_squad();
    m.debug_place(SoldierId(1), Vec3::ZERO, 0.0, 0.0);
    let torso = Hitbox::new(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 1.4, 0.0), 0.2, Zone::Torso);
    let skull = Hitbox::new(Vec3::new(0.013, 1.61, 0.07), Vec3::new(0.011, 1.67, 0.03), 0.07, Zone::Head);
    let snout = Hitbox::new(Vec3::new(0.01, 1.55, 0.21), Vec3::new(0.012, 1.58, 0.13), 0.05, Zone::Head);
    let s = m.debug_soldier_mut(SoldierId(1)).unwrap();
    s.hitboxes = vec![torso, skull];
    assert_eq!(s.head(), (skull.a + skull.b) * 0.5, "one capsule: its centre, bit for bit");
    s.hitboxes = vec![torso, skull, snout];
    let mean = ((skull.a + skull.b) * 0.5 + (snout.a + snout.b) * 0.5) / 2.0;
    assert_eq!(s.head(), mean);
    s.hitboxes.clear();
    assert_eq!(s.head(), s.eye() - Vec3::Y * 0.1, "no hitboxes: below the eye");
}

/// Determinism with the Clone Wars rules (half tickets, call signs, a class
/// per soldier, swapped posts): 12 clones against 15 droids of scripted
/// rushers for 40 s give the same hashes twice and at threads 0 and 8, in
/// both post sets.
#[test]
fn clone_wars_matches_repeat_at_any_thread_count() {
    use battle_sim::scripted::Rush;
    let hashes = |threads: usize, swap_posts: bool| -> Vec<u64> {
        let scene = Arc::new(battle_scene::test_arena_cw());
        let world = Arc::new(SceneWorld::build(&scene));
        let o =
            MatchOverrides { seed: Some(4), units: "rep=12,cis=15".parse().unwrap(), swap_posts, ..Default::default() };
        let setup = MatchSetup::from_era(&scene, &Era::clone_wars(), &o, false).unwrap();
        let config = MatchConfig { threads, ..Default::default() };
        let mut m = Match::new(scene, world, SimTuning::default(), setup, config, Vec::new());
        let mut agents = Rush::new(4);
        (0..(40 * 120))
            .map(|_| {
                m.step(&mut agents);
                m.state_hash()
            })
            .collect()
    };
    for swap in [false, true] {
        let a = hashes(0, swap);
        assert_eq!(a, hashes(0, swap), "two runs (swapped {swap})");
        let c = hashes(8, swap);
        let first = a.iter().zip(&c).position(|(x, y)| x != y);
        assert_eq!(first, None, "threads 0 and 8 differ from tick {first:?} (swapped {swap})");
    }
}
