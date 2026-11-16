use battle_sim::Difficulty;
use battle_sim::events::NoiseKind;
use battle_sim::history::SoldierSnap;
use glam::Vec3;

use super::*;
use crate::testkit::{Script, arena, place};

fn snap(id: u16, chest: Vec3) -> SoldierSnap {
    SoldierSnap {
        id: SoldierId(id),
        team: TeamId::TWO,
        alive: true,
        feet: chest - Vec3::Y * 1.2,
        velocity: Vec3::ZERO,
        eye: chest + Vec3::Y * 0.6,
        chest,
        head: chest + Vec3::Y * 0.5,
        view_dir: Vec3::Z,
        crouched: false,
        sprinting: false,
        firing: false,
        downed: false,
        scoped: false,
        busy: false,
    }
}

/// Seconds of 10 Hz sight updates until a target is spotted.
fn time_to_spot(p: &BotProfile, r: SightResult) -> f32 {
    let mut per = Perception::default();
    let mut t = 0.0;
    while per.spotted.is_empty() && t < 20.0 {
        t += 0.1;
        per.sight(&[r], t, p);
    }
    t
}

#[test]
fn awareness_follows_the_notice_formula() {
    let p = BotProfile::for_difficulty(Difficulty::Normal);
    let r = SightResult {
        enemy: SoldierId(1),
        visible: 1.0,
        distance: 30.0,
        peripheral: false,
        snap: snap(1, Vec3::new(0.0, 1.2, 30.0)),
        point: Vec3::new(0.0, 1.2, 30.0),
    };
    // Still, standing, central, 30 m: 0.35 * (1 + 30 / 35) = 0.65 s.
    let t = time_to_spot(&p, r);
    assert!((0.6..=0.75).contains(&t), "{t}");
    // Peripheral vision is 0.35x the rate, firing 4x, crouching 1/1.3.
    let periph = time_to_spot(&p, SightResult { peripheral: true, ..r });
    assert!((1.75..=1.95).contains(&periph), "{periph}");
    let firing = time_to_spot(&p, SightResult { snap: SoldierSnap { firing: true, ..r.snap }, ..r });
    assert!((0.1..=0.25).contains(&firing), "{firing}");
    let crouched = time_to_spot(&p, SightResult { snap: SoldierSnap { crouched: true, ..r.snap }, ..r });
    assert!((0.8..=0.95).contains(&crouched), "{crouched}");
    // Half visible takes twice as long; awareness decays when hidden.
    let half = time_to_spot(&p, SightResult { visible: 0.5, ..r });
    assert!((1.25..=1.45).contains(&half), "{half}");
    let mut per = Perception::default();
    per.sight(&[SightResult { visible: 1.0, ..r }], 0.1, &p);
    per.sight(&[SightResult { visible: 1.0, ..r }], 0.2, &p);
    let a = per.awareness_of(SoldierId(1));
    per.sight(&[], 0.7, &p);
    assert!((per.awareness_of(SoldierId(1)) - (a - 0.3 * 0.25)).abs() < 1e-4);
}

#[test]
fn hearing_radii() {
    let yes = || true;
    let no = || false;
    assert!(hears(NoiseKind::Gunshot, 49.0, 0.0, no));
    assert!(hears(NoiseKind::Gunshot, 99.0, 0.0, yes));
    assert!(!hears(NoiseKind::Gunshot, 99.0, 0.0, no), "blocked gunshots carry 50 m");
    assert!(!hears(NoiseKind::Gunshot, 101.0, 0.0, yes));
    assert!(hears(NoiseKind::Land, 14.0, 0.0, no) && !hears(NoiseKind::Land, 16.0, 0.0, no));
    // Footsteps: run 18 m, sprint 28 m, walk 6 m, crouch 0 (radius from the simulation).
    assert!(hears(NoiseKind::Footstep, 17.0, 18.0, no) && !hears(NoiseKind::Footstep, 19.0, 18.0, no));
    assert!(hears(NoiseKind::Footstep, 27.0, 28.0, no) && !hears(NoiseKind::Footstep, 7.0, 6.0, no));
    assert!(!hears(NoiseKind::Footstep, 0.5, 0.0, no));
}

#[test]
fn memory_decays_and_lost_contacts_extrapolate_one_second() {
    let p = BotProfile::for_difficulty(Difficulty::Normal);
    let mut per = Perception::default();
    let c = |id: Option<u16>, source: Source| Contact {
        soldier: id.map(SoldierId),
        pos: Vec3::ZERO,
        vel: Vec3::new(5.0, 0.0, 0.0),
        last: 0.0,
        source,
        confidence: 1.0,
        visible_now: false,
        head: Vec3::Y * 0.5,
        aim_point: Vec3::ZERO,
        visible: 1.0,
        crouched: false,
        downed: false,
    };
    per.insert(c(Some(1), Source::Seen));
    per.insert(c(None, Source::Heard));
    per.insert(c(Some(2), Source::Told));
    assert!((per.contacts[0].predicted(0.5).x - 2.5).abs() < 1e-5);
    assert!((per.contacts[0].predicted(10.0).x - 5.0).abs() < 1e-5, "extrapolates at most 1 s");
    per.forget(5.9, &p);
    assert_eq!(per.contacts.len(), 3);
    per.forget(6.1, &p);
    assert_eq!(per.contacts.len(), 2, "heard contacts last 6 s");
    per.forget(15.1, &p);
    assert!(per.contacts.is_empty(), "seen and told contacts last memory_seen (15 s at normal)");
    // At most eight contacts.
    for k in 0..12 {
        per.insert(Contact { last: k as f32, ..c(Some(k), Source::Seen) });
    }
    assert_eq!(per.contacts.len(), MAX_CONTACTS);
    assert!(per.contact(SoldierId(0)).is_none() && per.contact(SoldierId(11)).is_some());
}

/// A 1 v 1 arena match with the bot (0) and the target (1) on their marks.
fn duo(bot_at: Vec3, look_at: Vec3, target_route: &[Vec3]) -> (battle_sim::Match, Script) {
    let mut m = arena(1, 3);
    let mut s = Script::default();
    let bot_route = [bot_at];
    assert!(place(
        &mut m,
        &mut s,
        &[(SoldierId(0), &bot_route, look_at), (SoldierId(1), target_route, bot_at + Vec3::Y)]
    ));
    (m, s)
}

/// Seconds until the bot spots the target, up to `max`.
fn watch(m: &mut battle_sim::Match, s: &mut Script, max: f32) -> Option<f32> {
    let p = BotProfile::for_difficulty(Difficulty::Normal);
    let mut per = Perception::default();
    let start = m.time();
    while m.time() - start < max {
        m.step(s);
        per.update(SoldierId(0), &m.view(), &p);
        if !per.spotted.is_empty() {
            return Some(m.time() - start);
        }
    }
    None
}

#[test]
fn the_cone_sees_ahead_slowly_aside_and_nothing_behind() {
    let bot = Vec3::new(-24.0, 0.0, -20.0);
    let ahead = Vec3::new(1.0, 0.0, -20.0);
    let (mut m, mut s) = duo(bot, ahead + Vec3::Y * 1.2, &[ahead]);
    let t = watch(&mut m, &mut s, 3.0).expect("seen ahead");
    // 0.35 * (1 + 25 / 35) = 0.6 s, at 10 Hz plus the 0.11 s lag.
    assert!((0.5..=0.9).contains(&t), "ahead: {t}");
    // The view turned 65 degrees away: peripheral, about 2.9x slower.
    let (a, b) = (65f32.to_radians().cos(), 65f32.to_radians().sin());
    let (mut m, mut s) = duo(bot, bot + Vec3::new(10.0 * a, 1.8, 10.0 * b), &[ahead]);
    let t = watch(&mut m, &mut s, 4.0).expect("seen aside");
    assert!((1.5..=2.2).contains(&t), "peripheral: {t}");
    // 85 degrees away, and behind: never.
    let (a, b) = (85f32.to_radians().cos(), 85f32.to_radians().sin());
    let (mut m, mut s) = duo(bot, bot + Vec3::new(10.0 * a, 1.8, 10.0 * b), &[ahead]);
    assert_eq!(watch(&mut m, &mut s, 3.0), None, "outside the cone");
    let (mut m, mut s) = duo(bot, bot + Vec3::new(-10.0, 1.8, 0.0), &[ahead]);
    assert_eq!(watch(&mut m, &mut s, 3.0), None, "behind");
}

#[test]
fn walls_hide_targets() {
    // The wall along z = 20 (x -15..15, 3 m high); the target walks round its east end.
    let behind_wall = [Vec3::new(18.0, 0.0, 23.0), Vec3::new(0.0, 0.0, 26.0)];
    let (mut m, mut s) = duo(Vec3::new(0.0, 0.0, 14.0), Vec3::new(0.0, 1.2, 26.0), &behind_wall);
    assert_eq!(watch(&mut m, &mut s, 3.0), None, "through the wall");
    // The block at x = -10 (x -12..-8, z -4..4).
    let east = [Vec3::new(-2.0, 0.0, 0.0)];
    let (mut m, mut s) = duo(Vec3::new(-20.0, 0.0, 0.0), Vec3::new(-2.0, 1.2, 0.0), &east);
    assert_eq!(watch(&mut m, &mut s, 3.0), None, "through the block");
    // Step out from behind the block: seen.
    let (mut m, mut s) = duo(Vec3::new(-20.0, 0.0, 14.0), Vec3::new(-2.0, 1.2, 0.0), &east);
    assert!(watch(&mut m, &mut s, 3.0).is_some(), "past the block");
}

#[test]
fn dead_enemies_stay_forgotten() {
    // The bot (0) sees the target (1) 12 m ahead and spots it.
    let bot = Vec3::new(-24.0, 0.0, -20.0);
    let ahead = Vec3::new(-12.0, 0.0, -20.0);
    let (mut m, mut s) = duo(bot, ahead + Vec3::Y * 1.2, &[ahead]);
    let p = BotProfile::for_difficulty(Difficulty::Elite);
    let mut per = Perception::default();
    for _ in 0..120 {
        m.step(&mut s);
        per.update(SoldierId(0), &m.view(), &p);
    }
    let seen = *per.contact(SoldierId(1)).expect("spotted");
    // The target dies: the lagged snapshots still show it alive for a while.
    m.debug_soldier_mut(SoldierId(1)).unwrap().life = battle_sim::soldier::Life::Dead { at: m.tick() };
    for _ in 0..60 {
        m.step(&mut s);
        per.update(SoldierId(0), &m.view(), &p);
        assert!(per.contact(SoldierId(1)).is_none(), "re-spotted from the lagged snapshot");
        assert_eq!(per.awareness_of(SoldierId(1)), 0.0);
    }
    // A squad mate's callout from before the death arrives late.
    per.tell(Contact { last: m.time() - 0.5, ..seen });
    m.step(&mut s);
    per.update(SoldierId(0), &m.view(), &p);
    assert!(per.contact(SoldierId(1)).is_none(), "a late callout brought a dead enemy back");
}

/// R1: threat alone (heard battle noise) can make a bot alert, never put
/// it in danger: that needs a personal stimulus (a hit, a near miss, a
/// friend hit beside it). Levels keep their hysteresis.
#[test]
fn danger_needs_a_personal_stimulus_and_levels_have_hysteresis() {
    let p = BotProfile::for_difficulty(Difficulty::Normal);
    let mut per = Perception { threat: 1.0, ..Default::default() };
    per.update_level(10.0, &p);
    assert_eq!(per.level, Level::Alert, "threat without a personal stimulus");
    per.personal_at = Some(9.8);
    per.update_level(10.0, &p);
    assert_eq!(per.level, Level::Danger);
    // Between the leave and enter thresholds the level holds while the
    // personal stimulus is fairly recent...
    per.personal_at = Some(15.0);
    per.threat = 0.5 * (p.danger_at[0] + p.danger_at[1]);
    per.update_level(20.0, &p);
    assert_eq!(per.level, Level::Danger);
    // ...and falls to alert once it is not, whatever the threat.
    per.update_level(15.0 + 2.0 * PERSONAL_SECONDS + 0.1, &p);
    assert_eq!(per.level, Level::Alert, "danger without a personal stimulus for {} s", 2.0 * PERSONAL_SECONDS);
    per.level = Level::Danger;
    per.personal_at = Some(20.5);
    per.threat = 0.5 * (p.alert_at[1] + p.danger_at[1]);
    per.update_level(21.0, &p);
    assert_eq!(per.level, Level::Alert);
    per.threat = 0.5 * (p.alert_at[0] + p.alert_at[1]);
    per.update_level(22.0, &p);
    assert_eq!(per.level, Level::Alert);
    per.threat = 0.5 * p.alert_at[1];
    per.update_level(23.0, &p);
    assert_eq!(per.level, Level::Calm);
    // The hearing cap sits below danger's leave threshold on every level.
    for d in [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard, Difficulty::Elite] {
        let q = BotProfile::for_difficulty(d);
        assert!(q.threat_heard_cap < q.danger_at[1], "{d:?}");
    }
}

/// R1 review: under steady gunfire heard nearby, a bot shot at once falls
/// from danger to alert within about 6 s of the shot (hearing alone never
/// holds danger up), and stays alert while the noise goes on.
#[test]
fn danger_fades_under_steady_heard_fire() {
    let p = BotProfile::for_difficulty(Difficulty::Normal);
    let mut per = Perception { personal_at: Some(0.0), threat: 0.6, ..Default::default() };
    let dt = 1.0 / 60.0;
    let mut t = 0.0;
    let mut left = None;
    while t < 12.0 {
        t += dt;
        per.threat *= p.threat_keep.powf(dt);
        // A burst heard from 15 m every half second, as `hear` adds it.
        if (t / 0.5).fract() < dt / 0.5 && per.threat < p.threat_heard_cap {
            per.threat = (per.threat + p.threat_heard / 20.0).min(p.threat_heard_cap);
        }
        per.update_level(t, &p);
        if per.level < Level::Danger && left.is_none() {
            left = Some(t);
        }
    }
    let left = left.expect("left danger");
    assert!(left <= 2.0 * PERSONAL_SECONDS + 0.1, "danger held {left} s after the shot");
    assert_eq!(per.level, Level::Alert, "steady fire nearby keeps it alert");
}

/// R1 (design A8): a team mate's callout gives the caller's estimate as an
/// anonymous told contact (never who shot), points the bot's alert at it,
/// and reaches the brain as a cue after the bot's own alert delay.
#[test]
fn a_callout_gives_an_anonymous_told_contact_and_a_late_cue() {
    let p = BotProfile::for_difficulty(Difficulty::Normal);
    let mut per = Perception::default();
    let estimate = Vec3::new(20.0, 1.2, 0.0);
    per.hear_callout(CalloutKind::TakingFire, SoldierId(3), Vec3::new(5.0, 1.2, 0.0), Some(estimate), 1.0, &p);
    let told: Vec<&Contact> = per.contacts.iter().filter(|c| c.source == Source::Told).collect();
    assert_eq!(told.len(), 1, "{:?}", per.contacts);
    assert_eq!(told[0].soldier, None, "a callout never says who");
    assert!(told[0].pos.distance(estimate) < 1e-3);
    let dir = per.alert_dir(1.0, 0.5).expect("alerted");
    assert!(dir.dot(Vec3::X) > 0.99, "{dir}");
    assert!(per.cues.is_empty(), "the cue waits for the alert delay");
    assert_eq!(per.pending.len(), 1);
    let (_, cue) = per.pending[0];
    assert_eq!((cue.about, cue.estimate, cue.killed), (SoldierId(3), Some(estimate), false));
    // A callout from far away tells, but adds no threat.
    let mut far = Perception::default();
    far.hear_callout(CalloutKind::ManDown, SoldierId(4), Vec3::new(200.0, 1.2, 0.0), None, 1.0, &p);
    assert_eq!(far.threat, 0.0);
    assert!(far.contacts.is_empty());
}
