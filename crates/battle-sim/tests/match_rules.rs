//! The match step on the test arena: combat, separation, spawning, deaths,
//! tickets, captures and determinism. No install needed.

use std::sync::Arc;

use battle_sim::agents::Agents;
use battle_sim::events::{EndReason, MatchEvent, NoiseKind};
use battle_sim::hitbox::Zone;
use battle_sim::scripted::{Fixed, Rush};
use battle_sim::setup::HitboxMode;
use battle_sim::soldier::{Life, yaw_pitch_of};
use battle_sim::tuning::SimTuning;
use battle_sim::view::MatchView;
use battle_sim::{
    Match, MatchConfig, MatchOverrides, MatchSetup, NoAgents, PostId, SceneWorld, SoldierId, SoldierInput, TeamId,
};
use glam::{Vec2, Vec3};

const HZ: f32 = 120.0;

fn arena(overrides: MatchOverrides, config: MatchConfig) -> Match {
    let scene = Arc::new(battle_scene::test_arena());
    let world = Arc::new(SceneWorld::build(&scene));
    let setup = MatchSetup::from_scene(&scene, &overrides, false).unwrap();
    Match::new(scene, world, SimTuning::default(), setup, config, Vec::new())
}

fn mannequins() -> MatchConfig {
    MatchConfig { hitboxes: HitboxMode::Mannequin, ..Default::default() }
}

/// A match where only the soldiers placed by hand are alive (nobody spawns).
fn quiet(units: u16, config: MatchConfig) -> Match {
    let o = MatchOverrides { units: units.to_string().parse().unwrap(), ..Default::default() };
    arena(o, config)
}

/// Team 1 ids come first: soldier `n` of team 2 has id `units + n`.
fn rebel(units: u16, n: u16) -> SoldierId {
    SoldierId(units + n)
}

fn idle(m: &Match) -> Fixed {
    Fixed { inputs: vec![SoldierInput::default(); m.soldiers().len()], spawn: vec![None; m.soldiers().len()] }
}

/// Places `shooter` 8 m from `target` aiming at `point_on_target` (a
/// point relative to the target's feet), aims down sights for half a
/// second, fires one shot and returns the damage events.
fn one_shot(friendly_fire: bool, same_team: bool, aim_at: Vec3) -> Vec<MatchEvent> {
    let mut m = quiet(2, MatchConfig { friendly_fire, ..mannequins() });
    let shooter = SoldierId(0);
    let target = if same_team { SoldierId(1) } else { rebel(2, 0) };
    let target_feet = Vec3::new(0.0, 0.0, -2.0);
    // The target looks along -Z: its mannequin's local axes are the world's.
    m.debug_place(target, target_feet, 0.0, 0.0);
    let feet = Vec3::new(0.0, 0.0, 6.0);
    let eye = feet + Vec3::Y * m.classes()[0].movement.eye_stand;
    let (yaw, pitch) = yaw_pitch_of(target_feet + aim_at - eye);
    m.debug_place(shooter, feet, yaw, pitch);
    let mut agents = idle(&m);
    agents.inputs[shooter.index()] = SoldierInput { ads: true, ..Default::default() };
    for _ in 0..60 {
        m.step(&mut agents);
    }
    // Settled eye height may differ by millimetres: aim again.
    let eye = m.soldier(shooter).unwrap().eye();
    let (yaw, pitch) = yaw_pitch_of(target_feet + aim_at - eye);
    m.debug_place(shooter, m.soldier(shooter).unwrap().mover.feet, yaw, pitch);
    for _ in 0..30 {
        m.step(&mut agents);
    }
    agents.inputs[shooter.index()] = SoldierInput { ads: true, fire: true, ..Default::default() };
    let mut out: Vec<MatchEvent> = m.step(&mut agents).to_vec();
    agents.inputs[shooter.index()] = SoldierInput { ads: true, ..Default::default() };
    for _ in 0..30 {
        out.extend(m.step(&mut agents).iter().cloned());
    }
    out
}

fn damage_of(events: &[MatchEvent]) -> Vec<(Zone, f32)> {
    events
        .iter()
        .filter_map(|e| match e {
            MatchEvent::Damaged { zone, amount, .. } => Some((*zone, *amount)),
            _ => None,
        })
        .collect()
}

#[test]
fn damage_by_zone_head_twice_limbs_less() {
    // The Imperial rifle: 60 per bolt, head x2, limbs x0.84.
    let head = one_shot(false, false, Vec3::new(0.0, 1.68, 0.0));
    assert_eq!(damage_of(&head), [(Zone::Head, 120.0)], "{head:?}");
    let torso = one_shot(false, false, Vec3::new(0.0, 1.2, 0.0));
    assert_eq!(damage_of(&torso), [(Zone::Torso, 60.0)]);
    let leg = one_shot(false, false, Vec3::new(0.11, 0.45, 0.0));
    let leg = damage_of(&leg);
    assert!(leg.len() == 1 && leg[0].0 == Zone::Limb && (leg[0].1 - 50.4).abs() < 1e-3, "{leg:?}");
    // A shot event, a gunshot noise heard 100 m away, an impact on the target.
    assert!(head.iter().any(|e| matches!(e, MatchEvent::Shot { soldier: SoldierId(0), .. })));
    assert!(
        head.iter()
            .any(|e| matches!(e, MatchEvent::Noise { kind: NoiseKind::Gunshot, radius, .. } if *radius == 100.0))
    );
    assert!(head.iter().any(|e| matches!(e, MatchEvent::Impact { on_target: true, .. })));
}

#[test]
fn friendly_fire_is_off_unless_configured() {
    let off = one_shot(false, true, Vec3::new(0.0, 1.2, 0.0));
    assert!(damage_of(&off).is_empty(), "{off:?}");
    // The bolt flies through the teammate and on into the world.
    assert!(off.iter().any(|e| matches!(e, MatchEvent::Impact { on_target: false, .. })));
    let on = one_shot(true, true, Vec3::new(0.0, 1.2, 0.0));
    assert_eq!(damage_of(&on), [(Zone::Torso, 60.0)]);
}

#[test]
fn bolts_never_tunnel_through_the_wall_at_any_tick_rate() {
    for hz in [30, 120, 240] {
        let mut m = quiet(2, MatchConfig { tick_hz: hz, ..mannequins() });
        // The wall along z = 20 is 0.5 m thick and 3 m high; the target
        // stands just behind it, the shooter 15 m in front.
        let target = rebel(2, 0);
        m.debug_place(target, Vec3::new(0.0, 0.0, 21.0), 180.0, 0.0);
        let feet = Vec3::new(0.0, 0.0, 5.0);
        let eye = feet + Vec3::Y * 1.8;
        let (yaw, pitch) = yaw_pitch_of(Vec3::new(0.0, 1.2, 21.0) - eye);
        m.debug_place(SoldierId(0), feet, yaw, pitch);
        let mut agents = idle(&m);
        agents.inputs[0] = SoldierInput { fire: true, ..Default::default() };
        let mut events = Vec::new();
        for _ in 0..(hz as usize) {
            events.extend(m.step(&mut agents).iter().cloned());
        }
        let shots = events.iter().filter(|e| matches!(e, MatchEvent::Shot { .. })).count();
        assert!(shots >= 5, "{hz} Hz: {shots} shots");
        assert!(damage_of(&events).is_empty(), "{hz} Hz: a bolt went through the wall");
        let walls = events
            .iter()
            .filter(
                |e| matches!(e, MatchEvent::Impact { on_target: false, point, .. } if (point.z - 19.75).abs() < 0.01),
            )
            .count();
        assert!(walls + 1 >= shots, "{hz} Hz: {walls} wall impacts for {shots} shots");
        let t = m.soldier(target).unwrap();
        assert_eq!((t.health, t.max_health), (160.0, 160.0));
    }
}

#[test]
fn near_misses_reach_the_soldier_shot_at() {
    let mut m = quiet(2, mannequins());
    let target = rebel(2, 0);
    m.debug_place(target, Vec3::new(0.0, 0.0, -20.0), 0.0, 0.0);
    let feet = Vec3::new(0.0, 0.0, 10.0);
    // Aim 1.2 m to the side of the head.
    let (yaw, pitch) = yaw_pitch_of(Vec3::new(1.2, 1.7, -20.0) - (feet + Vec3::Y * 1.8));
    m.debug_place(SoldierId(0), feet, yaw, pitch);
    let mut agents = idle(&m);
    agents.inputs[0] = SoldierInput { fire: true, ..Default::default() };
    let mut events = Vec::new();
    for _ in 0..3 {
        events.extend(m.step(&mut agents).iter().cloned());
    }
    agents.inputs[0] = SoldierInput::default();
    for _ in 0..30 {
        events.extend(m.step(&mut agents).iter().cloned());
    }
    let near: Vec<f32> = events
        .iter()
        .filter_map(|e| match e {
            MatchEvent::NearMiss { soldier, shooter, distance, .. }
                if *soldier == target && *shooter == SoldierId(0) =>
            {
                Some(*distance)
            }
            _ => None,
        })
        .collect();
    let shots = events.iter().filter(|e| matches!(e, MatchEvent::Shot { .. })).count();
    assert!(!near.is_empty() && near.len() <= shots, "{near:?} for {shots} shots");
    assert!(near.iter().all(|d| (0.5..2.5).contains(d)), "{near:?}");
}

#[test]
fn a_near_miss_reports_the_closest_approach_at_any_tick_rate() {
    for hz in [60, 120, 240] {
        let mut m = quiet(2, MatchConfig { tick_hz: hz, ..mannequins() });
        let target = rebel(2, 0);
        m.debug_place(target, Vec3::new(0.0, 0.0, -20.0), 0.0, 0.0);
        let head = m.soldier(target).unwrap().head();
        let feet = Vec3::new(0.0, 0.0, 10.0);
        let eye = feet + Vec3::Y * m.classes()[0].movement.eye_stand;
        // Aim at a point 0.5 m beside the head, along a line square to it.
        let (yaw, pitch) = yaw_pitch_of(head + Vec3::X * 0.5 - eye);
        m.debug_place(SoldierId(0), feet, yaw, pitch);
        let mut agents = idle(&m);
        agents.inputs[0] = SoldierInput { fire: true, ..Default::default() };
        let mut events = Vec::new();
        events.extend(m.step(&mut agents).iter().cloned());
        agents.inputs[0] = SoldierInput::default();
        for _ in 0..hz {
            events.extend(m.step(&mut agents).iter().cloned());
        }
        let near: Vec<f32> = events
            .iter()
            .filter_map(|e| match e {
                MatchEvent::NearMiss { soldier, distance, .. } if *soldier == target => Some(*distance),
                _ => None,
            })
            .collect();
        assert_eq!(near.len(), 1, "{hz} Hz: {near:?}");
        // The first shot of a still rifle lands within 0.36 degrees: 0.19 m at 30 m.
        assert!((near[0] - 0.5).abs() < 0.2, "{hz} Hz: {near:?}");
    }
}

#[test]
fn soldiers_walking_into_each_other_stay_apart() {
    let mut m = quiet(2, mannequins());
    let (a, b) = (SoldierId(0), rebel(2, 0));
    // Face to face along X, 6 m apart (yaw 90 looks along -X).
    m.debug_place(a, Vec3::new(-3.0, 0.0, 0.0), 270.0, 0.0);
    m.debug_place(b, Vec3::new(3.0, 0.0, 0.0), 90.0, 0.0);
    let mut agents = idle(&m);
    let forward = SoldierInput { wish: Vec2::Y, ..Default::default() };
    agents.inputs[a.index()] = forward;
    agents.inputs[b.index()] = forward;
    let mut closest = f32::INFINITY;
    for _ in 0..(3 * 120) {
        m.step(&mut agents);
        let (pa, pb) = (m.soldier(a).unwrap().mover.feet, m.soldier(b).unwrap().mover.feet);
        closest = closest.min(Vec2::new(pa.x - pb.x, pa.z - pb.z).length());
    }
    // They hold each other off, then slide around each other (as players
    // do in shooters), never closer than the two radii.
    assert!(closest >= 0.68, "closest {closest:.3} m");
    // A runner shoves a soldier standing still out of the way.
    let mut m = quiet(2, mannequins());
    m.debug_place(a, Vec3::new(-3.0, 0.0, 0.1), 270.0, 0.0);
    m.debug_place(b, Vec3::new(0.0, 0.0, 0.0), 90.0, 0.0);
    let mut agents = idle(&m);
    agents.inputs[a.index()] = forward;
    for _ in 0..120 {
        m.step(&mut agents);
    }
    let (pa, pb) = (m.soldier(a).unwrap().mover.feet, m.soldier(b).unwrap().mover.feet);
    assert!(pa.x > 1.0, "the runner got past: {pa}");
    assert!(Vec2::new(pa.x - pb.x, pa.z - pb.z).length() >= 0.68, "{pa} {pb}");
}

#[test]
fn a_soldier_pushed_toward_a_wall_never_enters_it() {
    let mut m = quiet(2, mannequins());
    let (a, b) = (SoldierId(0), rebel(2, 0));
    // The block spans x -12..-8; b stands against its east face, a walks
    // into b from the east.
    let r = m.classes()[0].movement.radius;
    m.debug_place(b, Vec3::new(-8.0 + r + 0.02, 0.0, 0.0), 90.0, 0.0);
    m.debug_place(a, Vec3::new(-6.0, 0.0, 0.05), 90.0, 0.0);
    let mut agents = idle(&m);
    agents.inputs[a.index()] = SoldierInput { wish: Vec2::Y, ..Default::default() };
    for _ in 0..(3 * 120) {
        m.step(&mut agents);
        let pb = m.soldier(b).unwrap().mover.feet;
        let pa = m.soldier(a).unwrap().mover.feet;
        // Only the face of the block between z -4 and 4 matters here.
        if pb.z.abs() < 3.5 {
            assert!(pb.x - r >= -8.0 - 1e-3, "pushed into the wall: {pb}");
        }
        if pa.z.abs() < 3.5 {
            assert!(pa.x - r >= -8.0 - 1e-3, "walked into the wall: {pa}");
        }
    }
    // The pinned soldier was not walked through either.
    let (pa, pb) = (m.soldier(a).unwrap().mover.feet, m.soldier(b).unwrap().mover.feet);
    assert!(Vec2::new(pa.x - pb.x, pa.z - pb.z).length() >= 0.6 && pa.x > pb.x - 0.1, "{pa} {pb}");
}

#[test]
fn deaths_cost_tickets_respawns_wait_five_seconds_and_zero_tickets_end_it() {
    let o =
        MatchOverrides { units: "2".parse().unwrap(), tickets: "imp=3,all=1".parse().unwrap(), ..Default::default() };
    let mut m = arena(o, mannequins());
    let mut agents = idle(&m);
    agents.spawn = vec![Some(PostId(0)), Some(PostId(0)), Some(PostId(1)), Some(PostId(1))];
    for _ in 0..(4 * 120) {
        m.step(&mut agents);
    }
    assert!(m.soldiers().iter().all(|s| s.is_alive()));
    // Into the death region under the arena.
    let victim = SoldierId(0);
    m.debug_place(victim, Vec3::new(0.0, -18.0, 0.0), 0.0, 0.0);
    let ev = m.step(&mut agents).to_vec();
    let died = m.tick() - 1;
    assert!(ev.iter().any(|e| matches!(e, MatchEvent::Killed { victim: SoldierId(0), killer: None, .. })), "{ev:?}");
    assert!(ev.contains(&MatchEvent::Tickets { team: TeamId::ONE, left: 2 }));
    assert_eq!(m.soldier(victim).unwrap().score.deaths, 1);
    let mut respawn = None;
    for _ in 0..(8 * 120) {
        let ev = m.step(&mut agents);
        if ev.iter().any(|e| matches!(e, MatchEvent::Spawned { soldier: SoldierId(0), .. })) {
            respawn = Some(m.tick() - 1);
            break;
        }
    }
    let waited = (respawn.expect("respawned") - died) as f32 / HZ;
    assert!((waited - 5.0).abs() <= 1.5 / HZ, "respawned after {waited} s");
    // The last Rebel ticket: the match ends, and nothing moves after it.
    m.debug_place(rebel(2, 0), Vec3::new(0.0, -18.0, 0.0), 0.0, 0.0);
    let ev = m.step(&mut agents).to_vec();
    let over = ev.iter().find_map(|e| match e {
        MatchEvent::MatchOver(o) => Some(*o),
        _ => None,
    });
    let o = over.expect("over");
    assert_eq!((o.winner, o.reason), (Some(TeamId::ONE), EndReason::Tickets));
    let hash = m.state_hash();
    assert!(m.step(&mut agents).is_empty());
    assert_eq!(m.state_hash(), hash);
}

#[test]
fn health_regenerates_after_six_quiet_seconds() {
    let mut m = quiet(2, mannequins());
    let target = rebel(2, 0);
    let shots = one_shot(false, false, Vec3::new(0.0, 1.2, 0.0));
    assert_eq!(damage_of(&shots).len(), 1);
    // Directly: damage then wait.
    m.debug_place(target, Vec3::new(0.0, 0.0, -2.0), 0.0, 0.0);
    let feet = Vec3::new(0.0, 0.0, 6.0);
    let (yaw, pitch) = yaw_pitch_of(Vec3::new(0.0, 1.2, -2.0) - (feet + Vec3::Y * 1.8));
    m.debug_place(SoldierId(0), feet, yaw, pitch);
    let mut agents = idle(&m);
    agents.inputs[0] = SoldierInput { fire: true, ..Default::default() };
    m.step(&mut agents);
    agents.inputs[0] = SoldierInput::default();
    for _ in 0..30 {
        m.step(&mut agents);
    }
    let hurt = m.soldier(target).unwrap().health;
    assert!(hurt < 160.0, "{hurt}");
    for _ in 0..(5 * 120) {
        m.step(&mut agents);
    }
    assert_eq!(m.soldier(target).unwrap().health, hurt, "no regeneration before 6 s");
    for _ in 0..(3 * 120) {
        m.step(&mut agents);
    }
    assert_eq!(m.soldier(target).unwrap().health, 160.0, "back to the rifleman's full 160 HP");
}

#[test]
fn nobody_spawns_at_an_enemy_or_contested_post() {
    let o = MatchOverrides { units: "2".parse().unwrap(), ..Default::default() };
    let mut m = arena(o, mannequins());
    let mut agents = idle(&m);
    // Team 1 asks for the Rebel post: never.
    agents.spawn = vec![Some(PostId(1)), Some(PostId(0)), None, None];
    for _ in 0..(4 * 120) {
        m.step(&mut agents);
    }
    assert!(!m.soldier(SoldierId(0)).unwrap().is_alive());
    assert!(m.soldier(SoldierId(1)).unwrap().is_alive());
    // A Rebel walks into the Imperial post: contested, nobody spawns there.
    m.debug_place(rebel(2, 0), Vec3::new(-20.0, 0.0, -20.0), 0.0, 0.0);
    agents.spawn = vec![Some(PostId(0)); 4];
    for _ in 0..(3 * 120) {
        m.step(&mut agents);
    }
    assert!(m.conquest().posts[0].contested || m.conquest().posts[0].present[1] > 0);
    assert!(!m.soldier(SoldierId(0)).unwrap().is_alive(), "spawned at a post with an enemy inside");
    assert!(!m.conquest().can_spawn(TeamId::ONE, PostId(0)));
}

#[test]
fn rushers_fight_and_footsteps_are_heard() {
    let o = MatchOverrides { tickets: "60".parse().unwrap(), seed: Some(4), ..Default::default() };
    let mut m = arena(o, mannequins());
    let mut agents = Rush::new(4);
    let (mut kills, mut caps, mut neutral, mut steps, mut damage) = (0, 0, 0, 0, 0);
    for _ in 0..(6 * 60 * 120) {
        for e in m.step(&mut agents) {
            match e {
                MatchEvent::Killed { killer: Some(_), .. } => kills += 1,
                MatchEvent::PostCaptured { .. } => caps += 1,
                MatchEvent::PostNeutralized { .. } => neutral += 1,
                MatchEvent::Noise { kind: NoiseKind::Footstep, .. } => steps += 1,
                MatchEvent::Damaged { .. } => damage += 1,
                _ => {}
            }
        }
        if m.outcome().is_some() {
            break;
        }
    }
    assert!(kills > 5 && damage > kills, "{kills} kills, {damage} hits");
    eprintln!("rushers: {kills} kills, {neutral} neutralised, {caps} captured, outcome {:?}", m.outcome());
    assert!(steps > 100, "{steps} footsteps");
    let score: u32 = m.soldiers().iter().map(|s| s.score.kills).sum();
    assert_eq!(score, kills);
    let deaths: u32 = m.soldiers().iter().map(|s| s.score.deaths).sum();
    assert!(deaths >= kills);
    // Rig-free arena: every alive soldier has the 7 mannequin capsules.
    for s in m.soldiers().iter().filter(|s| s.is_alive()) {
        assert_eq!(s.hitboxes.len(), 7);
    }
    assert!(m.soldiers().iter().all(|s| !matches!(s.life, Life::Alive) || s.health > 0.0));
}

/// Rushers on team 1 only: team 2 never spawns.
struct EmpireOnly(Rush);

impl Agents for EmpireOnly {
    fn think(&mut self, view: &MatchView<'_>, inputs: &mut [SoldierInput]) {
        self.0.think(view, inputs);
    }

    fn spawn_choice(&mut self, view: &MatchView<'_>, soldier: SoldierId) -> Option<PostId> {
        if view.roster().find(|r| r.id == soldier)?.team == TeamId::ONE {
            self.0.spawn_choice(view, soldier)
        } else {
            None
        }
    }
}

#[test]
fn an_unopposed_team_captures_everything_and_wins_on_the_defeat_timer() {
    let o = MatchOverrides { units: "3".parse().unwrap(), seed: Some(2), ..Default::default() };
    let mut m = arena(o, mannequins());
    let mut agents = EmpireOnly(Rush::new(2));
    let mut log = Vec::new();
    for _ in 0..(120 * 120) {
        let now = m.time() + m.dt();
        for e in m.step(&mut agents) {
            match e {
                MatchEvent::PostNeutralized { post, by, .. } => log.push((now, "neutralised", post.0, by.len())),
                MatchEvent::PostCaptured { post, by, .. } => log.push((now, "captured", post.0, by.len())),
                MatchEvent::DefeatTimer { seconds_left: Some(s), .. } if *s > 1.0 => {
                    log.push((now, "defeat timer", 0, 0))
                }
                _ => {}
            }
        }
        if m.outcome().is_some() {
            break;
        }
    }
    let o = m.outcome().unwrap_or_else(|| panic!("no outcome: {log:?}"));
    assert_eq!((o.winner, o.reason), (Some(TeamId::ONE), EndReason::Posts), "{log:?}");
    let kinds: Vec<&str> = log.iter().map(|l| l.1).collect();
    assert_eq!(kinds, ["neutralised", "captured", "defeat timer"], "{log:?}");
    // Neutralising then capturing with up to three inside took 6.7 to 22 s.
    let took = log[1].0 - log[0].0;
    assert!((10.0 / 3.0..=10.5).contains(&took), "{log:?}");
    assert!((o.at - log[2].0 - 20.0).abs() < 0.05, "{log:?}");
    let captures: u32 = m.soldiers().iter().map(|s| s.score.captures).sum();
    assert_eq!(captures as usize, log[1].3);
}

fn hashes(threads: usize, seed: u64, ticks: usize) -> Vec<u64> {
    let o = MatchOverrides { seed: Some(seed), ..Default::default() };
    let mut m = arena(o, MatchConfig { threads, ..Default::default() });
    let mut agents = Rush::new(seed);
    (0..ticks)
        .map(|_| {
            m.step(&mut agents);
            m.state_hash()
        })
        .collect()
}

#[test]
fn equal_seeds_and_any_thread_count_give_equal_hashes() {
    // 8 v 8 scripted soldiers that move and shoot, 40 s.
    let ticks = 40 * 120;
    let a = hashes(0, 9, ticks);
    let b = hashes(0, 9, ticks);
    assert_eq!(a, b, "two runs of a seed");
    let c = hashes(8, 9, ticks);
    let first = a.iter().zip(&c).position(|(x, y)| x != y);
    assert_eq!(first, None, "threads 0 and 8 differ from tick {first:?}");
    assert_ne!(hashes(0, 10, 600), a[..600].to_vec(), "another seed plays differently");
}

#[test]
fn no_agents_still_stand_and_the_human_is_not_a_bot() {
    let scene = Arc::new(battle_scene::test_arena());
    let world = Arc::new(SceneWorld::build(&scene));
    let o = MatchOverrides { units: "2".parse().unwrap(), ..Default::default() };
    let setup = MatchSetup::from_scene(&scene, &o, true).unwrap();
    let mut m = Match::new(scene, world, SimTuning::default(), setup, MatchConfig::default(), Vec::new());
    let me = m.human().unwrap();
    m.request_spawn(me, PostId(0)).unwrap();
    for _ in 0..240 {
        m.step(&mut NoAgents);
    }
    assert!(m.soldier(me).unwrap().is_alive());
    // Requests while dead are kept for the respawn.
    m.debug_place(me, Vec3::new(0.0, -18.0, 0.0), 0.0, 0.0);
    m.step(&mut NoAgents);
    assert!(matches!(m.soldier(me).unwrap().life, Life::Dead { .. }));
    m.request_spawn(me, PostId(0)).unwrap();
    for _ in 0..(6 * 120) {
        m.step(&mut NoAgents);
    }
    assert!(m.soldier(me).unwrap().is_alive(), "respawned on the request made while dead");
}

/// Stage-4 stuck recovery: a bot's warp moves it where the standing capsule
/// fits, and a warp into a solid is ignored (the bot moves as usual).
#[test]
fn a_bot_warps_only_where_it_fits() {
    let mut m = quiet(2, mannequins());
    let bot = SoldierId(0);
    m.debug_place(bot, Vec3::new(0.0, 0.0, 6.0), 0.0, 0.0);
    let mut agents = idle(&m);
    let to = Vec3::new(3.0, 0.0, 4.0);
    agents.inputs[bot.index()] = SoldierInput { warp: Some(to), ..Default::default() };
    m.step(&mut agents);
    let s = m.soldier(bot).unwrap();
    assert!(s.mover.feet.distance(to) < 0.05, "warped to {}", s.mover.feet);
    assert_eq!(s.feet_prev, s.mover.feet, "no streak to draw between the two places");
    // Inside the long wall along z = +20: refused.
    agents.inputs[bot.index()] = SoldierInput { warp: Some(Vec3::new(0.0, 0.0, 20.0)), ..Default::default() };
    m.step(&mut agents);
    assert!(m.soldier(bot).unwrap().mover.feet.distance(to) < 0.1);
}

#[test]
fn a_human_choice_of_a_post_lost_meanwhile_is_dropped() {
    let o = MatchOverrides { units: "2".parse().unwrap(), ..Default::default() };
    let scene = Arc::new(battle_scene::test_arena());
    let world = Arc::new(SceneWorld::build(&scene));
    let setup = MatchSetup::from_scene(&scene, &o, true).unwrap();
    let mut m = Match::new(scene, world, Default::default(), setup, mannequins(), Vec::new());
    let me = m.human().expect("a human");
    let mut agents = idle(&m);
    m.step(&mut agents);
    m.request_spawn(me, PostId(0)).expect("the team owns post 0");
    // The post is neutralised before the wait is over.
    m.debug_set_post(PostId(0), None, 0.0);
    m.step(&mut agents);
    assert!(
        matches!(m.soldier(me).unwrap().life, battle_sim::soldier::Life::Waiting { choice: None, .. }),
        "the choice of a post the team lost stays"
    );
    assert!(m.request_spawn(me, PostId(0)).is_err());
}

#[test]
fn zero_tickets_are_raised_to_one() {
    let o = MatchOverrides { tickets: "all=0".parse().unwrap(), ..Default::default() };
    let scene = battle_scene::test_arena();
    let setup = MatchSetup::from_scene(&scene, &o, false).unwrap();
    assert_eq!(setup.teams[1].tickets, 1);
}
