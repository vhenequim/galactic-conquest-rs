//! The team commander (design 5.7): every 2 s, from public information
//! (post owners, and whether an owned post is being drained or contested,
//! as the HUD shows) and the team's knowledge (its bots' contacts,
//! decayed by age), it gives each squad an objective. Threatened posts
//! get a defending squad first (a post under capture counts as
//! threatened even when nobody saw the capturers), at least one squad
//! defends while the team holds three or more posts, the rest attack the
//! posts worth most: the front line (enemy posts near the team's own)
//! before distant empty ones. At most three squads per post; an
//! assignment lasts 20 s unless its post changes hands.

use battle_sim::{PostId, TeamId};
use glam::Vec3;

use crate::squad::SquadOrder;

/// Seconds between commander updates.
pub const COMMANDER_PERIOD: f32 = 2.0;
/// Seconds an assignment holds.
pub const ASSIGNMENT_TIME: f32 = 20.0;
/// Enemies within this of a post threaten it, metres.
pub const THREAT_RADIUS: f32 = 40.0;
/// Most squads sent to one post.
pub const MAX_SQUADS_PER_POST: usize = 3;

/// A post as the commander sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PostInfo {
    pub owner: Option<TeamId>,
    pub centre: Vec3,
    /// The owner's hold is draining or the post is contested (public).
    pub attacked: bool,
}

/// A squad as the commander sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SquadInfo {
    /// Where the squad is (its leader, or where it will spawn).
    pub pos: Vec3,
    /// The current order, when it was given and the post's owner then.
    pub current: SquadOrder,
    pub since: f32,
    pub owner_then: Option<TeamId>,
}

/// A known enemy, weighted by how fresh and sure the knowledge is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KnownEnemy {
    pub pos: Vec3,
    pub weight: f32,
}

/// What the commander plans with.
pub struct CommanderInputs<'a> {
    pub team: TeamId,
    pub now: f32,
    pub posts: &'a [PostInfo],
    pub squads: &'a [SquadInfo],
    pub enemies: &'a [KnownEnemy],
    /// Corridor distance from a point to a post.
    pub distance: &'a dyn Fn(Vec3, usize) -> f32,
    /// The mission's `SetTeamAggressiveness`, when set.
    pub aggressiveness: Option<f32>,
}

/// Threat on a post: the weight of known enemies within 40 m, plus 1 while
/// the post is being captured.
pub fn threat(inp: &CommanderInputs<'_>, post: usize) -> f32 {
    let p = &inp.posts[post];
    let known: f32 = inp.enemies.iter().filter(|e| e.pos.distance(p.centre) <= THREAT_RADIUS).map(|e| e.weight).sum();
    known + if p.attacked && p.owner == Some(inp.team) { 1.0 } else { 0.0 }
}

/// Known enemies near a post the team does not hold.
fn defenders(inp: &CommanderInputs<'_>, post: usize) -> f32 {
    let c = inp.posts[post].centre;
    inp.enemies.iter().filter(|e| e.pos.distance(c) <= THREAT_RADIUS).map(|e| e.weight).sum()
}

/// Defend value of an owned post: threat plus 0.5 when it is on the front
/// line (the owned post nearest to some post the team does not hold).
pub fn defend_value(inp: &CommanderInputs<'_>, post: usize) -> f32 {
    let team = inp.team;
    let frontline = inp.posts.iter().enumerate().filter(|(_, p)| p.owner != Some(team)).any(|(_, other)| {
        let nearest = inp
            .posts
            .iter()
            .enumerate()
            .filter(|(_, p)| p.owner == Some(team))
            .min_by(|a, b| a.1.centre.distance(other.centre).total_cmp(&b.1.centre.distance(other.centre)));
        nearest.is_some_and(|(i, _)| i == post)
    });
    threat(inp, post) + if frontline { 0.5 } else { 0.0 }
}

/// Attack value of a post the team does not hold, for a squad at `from`
/// with `assigned` squads already sent: more for a post that tips the
/// bleed, near the squad, and on the front line (near a post the team
/// holds); less for each squad already sent and for known defenders
/// beyond a squad's worth.
pub fn attack_value(inp: &CommanderInputs<'_>, post: usize, from: Vec3, assigned: usize) -> f32 {
    let team = inp.team;
    let held = inp.posts.iter().filter(|p| p.owner == Some(team)).count();
    let bleeds = (held + 1) as f32 > inp.posts.len() as f32 / 2.0;
    let d = (inp.distance)(from, post);
    let centre = inp.posts[post].centre;
    let own = inp
        .posts
        .iter()
        .filter(|p| p.owner == Some(team))
        .map(|p| p.centre.distance(centre))
        .fold(f32::INFINITY, f32::min);
    let front = if own.is_finite() { 1.0 / (1.0 + own / 60.0) } else { 0.5 };
    let defended = (defenders(inp, post) - 2.0).max(0.0);
    let v = 1.0 + if bleeds { 1.5 } else { 0.0 } + 1.0 / (1.0 + d / 100.0) + front
        - 0.15 * defended
        - 0.4 * assigned as f32;
    v * inp.aggressiveness.unwrap_or(1.0)
}

/// Orders for every squad, same order as `inp.squads`.
pub fn plan(inp: &CommanderInputs<'_>) -> Vec<SquadOrder> {
    let team = inp.team;
    let n = inp.squads.len();
    let mut orders = vec![SquadOrder::None; n];
    let mut count = vec![0usize; inp.posts.len()];
    let mut free: Vec<usize> = Vec::new();
    for (i, s) in inp.squads.iter().enumerate() {
        let keep = s.current.post().is_some_and(|p| {
            let p = p.index();
            p < inp.posts.len() && inp.posts[p].owner == s.owner_then && inp.now - s.since < ASSIGNMENT_TIME
        });
        // An attack on a post that is now ours, or a defence of one we lost, ends.
        let stale = match s.current {
            SquadOrder::Attack(p) => inp.posts.get(p.index()).is_none_or(|x| x.owner == Some(team)),
            SquadOrder::Defend(p) => inp.posts.get(p.index()).is_none_or(|x| x.owner != Some(team)),
            SquadOrder::None => true,
        };
        if keep && !stale {
            orders[i] = s.current;
            count[s.current.post().unwrap().index()] += 1;
        } else {
            free.push(i);
        }
    }
    let owned: Vec<usize> = (0..inp.posts.len()).filter(|&p| inp.posts[p].owner == Some(team)).collect();
    let defended = |orders: &[SquadOrder], p: usize| orders.contains(&SquadOrder::Defend(PostId(p as u8)));
    let nearest = |pool: &[usize], p: usize| {
        pool.iter().copied().min_by(|&a, &b| {
            (inp.distance)(inp.squads[a].pos, p).total_cmp(&(inp.distance)(inp.squads[b].pos, p)).then(a.cmp(&b))
        })
    };

    // 1. Threatened posts first, most threatened first; may pull an attacker.
    let mut threatened: Vec<usize> = owned.iter().copied().filter(|&p| threat(inp, p) > 0.0).collect();
    threatened.sort_by(|&a, &b| defend_value(inp, b).total_cmp(&defend_value(inp, a)).then(a.cmp(&b)));
    for p in threatened {
        if defended(&orders, p) {
            continue;
        }
        let pick = nearest(&free, p).or_else(|| {
            let attackers: Vec<usize> = (0..n).filter(|&i| matches!(orders[i], SquadOrder::Attack(_))).collect();
            nearest(&attackers, p)
        });
        if let Some(s) = pick {
            if let Some(old) = orders[s].post() {
                count[old.index()] -= 1;
            }
            free.retain(|&x| x != s);
            orders[s] = SquadOrder::Defend(PostId(p as u8));
            count[p] += 1;
        }
    }

    // 2. Someone defends while we hold three or more posts.
    let any_defence = orders.iter().any(|o| matches!(o, SquadOrder::Defend(_)));
    if owned.len() >= 3 && !any_defence && n >= 2 {
        let best = owned
            .iter()
            .copied()
            .max_by(|&a, &b| defend_value(inp, a).total_cmp(&defend_value(inp, b)).then(b.cmp(&a)));
        if let Some(p) = best
            && let Some(s) = nearest(&free, p)
        {
            free.retain(|&x| x != s);
            orders[s] = SquadOrder::Defend(PostId(p as u8));
            count[p] += 1;
        }
    }

    // 3. The rest attack the best post they can.
    for s in free {
        let from = inp.squads[s].pos;
        let best = (0..inp.posts.len())
            .filter(|&p| inp.posts[p].owner != Some(team) && count[p] < MAX_SQUADS_PER_POST)
            .max_by(|&a, &b| {
                attack_value(inp, a, from, count[a]).total_cmp(&attack_value(inp, b, from, count[b])).then(b.cmp(&a))
            });
        orders[s] = match best {
            Some(p) => {
                count[p] += 1;
                SquadOrder::Attack(PostId(p as u8))
            }
            None => match owned
                .iter()
                .copied()
                .max_by(|&a, &b| defend_value(inp, a).total_cmp(&defend_value(inp, b)).then(b.cmp(&a)))
            {
                Some(p) => SquadOrder::Defend(PostId(p as u8)),
                None => SquadOrder::None,
            },
        };
    }
    orders
}

#[cfg(test)]
mod tests {
    use super::*;

    fn posts() -> Vec<PostInfo> {
        // Three of ours in the west, three of theirs in the east.
        let at = |x: f32, z: f32, owner: u8| PostInfo {
            owner: Some(TeamId(owner)),
            centre: Vec3::new(x, 0.0, z),
            attacked: false,
        };
        vec![
            at(-100.0, 0.0, 1),
            at(-60.0, 50.0, 1),
            at(-60.0, -50.0, 1),
            at(60.0, 50.0, 2),
            at(60.0, -50.0, 2),
            at(100.0, 0.0, 2),
        ]
    }

    fn squads(n: usize) -> Vec<SquadInfo> {
        (0..n)
            .map(|i| SquadInfo {
                pos: Vec3::new(-80.0, 0.0, -30.0 + 10.0 * i as f32),
                current: SquadOrder::None,
                since: 0.0,
                owner_then: None,
            })
            .collect()
    }

    #[test]
    fn threatened_posts_get_a_squad_and_the_rest_attack() {
        let posts = posts();
        let squads = squads(7);
        let enemies = [KnownEnemy { pos: Vec3::new(-55.0, 0.0, 45.0), weight: 1.0 }];
        let dist = |p: Vec3, post: usize| p.distance(posts[post].centre);
        let inp = CommanderInputs {
            team: TeamId::ONE,
            now: 10.0,
            posts: &posts,
            squads: &squads,
            enemies: &enemies,
            distance: &dist,
            aggressiveness: None,
        };
        let orders = plan(&inp);
        assert_eq!(orders.iter().filter(|o| **o == SquadOrder::Defend(PostId(1))).count(), 1, "{orders:?}");
        let attacks = orders.iter().filter(|o| matches!(o, SquadOrder::Attack(_))).count();
        assert!(attacks >= 5, "{orders:?}");
        for p in 3..6 {
            let n = orders.iter().filter(|o| **o == SquadOrder::Attack(PostId(p))).count();
            assert!(n <= MAX_SQUADS_PER_POST);
        }
        // With no threat, one squad still defends (we hold three posts).
        let calm = CommanderInputs { enemies: &[], ..inp };
        let orders = plan(&calm);
        assert_eq!(orders.iter().filter(|o| matches!(o, SquadOrder::Defend(_))).count(), 1, "{orders:?}");
    }

    #[test]
    fn assignments_hold_for_twenty_seconds_unless_the_post_changes_hands() {
        let mut posts = posts();
        let mut squads = squads(2);
        // Squad 0 attacks the far post 5 although post 3 is nearer.
        squads[0].current = SquadOrder::Attack(PostId(5));
        squads[0].owner_then = Some(TeamId(2));
        let run = |posts: &[PostInfo], squads: &[SquadInfo], now: f32| {
            let dist = |p: Vec3, post: usize| p.distance(posts[post].centre);
            let inp = CommanderInputs {
                team: TeamId::ONE,
                now,
                posts,
                squads,
                enemies: &[],
                distance: &dist,
                aggressiveness: None,
            };
            plan(&inp)
        };
        assert_eq!(run(&posts, &squads, 10.0)[0], SquadOrder::Attack(PostId(5)), "kept for 20 s");
        assert_ne!(run(&posts, &squads, 25.0)[0], SquadOrder::Attack(PostId(5)), "re-planned after 20 s");
        posts[5].owner = Some(TeamId::ONE);
        assert_ne!(run(&posts, &squads, 10.0)[0], SquadOrder::Attack(PostId(5)), "the post changed hands");
    }

    #[test]
    fn a_post_under_capture_is_defended_and_front_posts_come_first() {
        let mut posts = posts();
        // Post 2 (ours, far west) is being drained by enemies nobody saw.
        posts[2].attacked = true;
        let squads = squads(7);
        let dist = |p: Vec3, post: usize| p.distance(posts[post].centre);
        let inp = CommanderInputs {
            team: TeamId::ONE,
            now: 10.0,
            posts: &posts,
            squads: &squads,
            enemies: &[],
            distance: &dist,
            aggressiveness: None,
        };
        let orders = plan(&inp);
        assert!(orders.contains(&SquadOrder::Defend(PostId(2))), "{orders:?}");
        // A front post (near ours) is worth more than an equally far rear one.
        let mut line = posts.clone();
        line[3].centre = Vec3::new(-20.0, 0.0, 50.0);
        line[4].centre = Vec3::new(100.0, 0.0, 50.0);
        let from = Vec3::new(40.0, 0.0, 50.0);
        let flat = |p: Vec3, post: usize| p.distance(line[post].centre).min(60.0);
        let inp = CommanderInputs { posts: &line, distance: &flat, ..inp };
        assert!(attack_value(&inp, 3, from, 0) > attack_value(&inp, 4, from, 0));
    }
}
