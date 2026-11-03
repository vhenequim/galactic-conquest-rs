//! Patrol routes along the AI planning graph, pure and deterministic.
//!
//! [`plan_route`] walks the graph from a hub, never straight back unless
//! at a dead end and never over jump links, and gives the hubs' walk
//! points ([`battle_scene::NavGraph::walk_point`], the floor bots stand
//! on). A [`Route`] follows them back and forth.

use battle_scene::NavGraph;
use bevy::math::Vec3;

/// A small xorshift generator (deterministic patrols).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// Uniform in `0..n` (0 when `n` is 0).
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next_u64() % n as u64) as usize }
    }
}

/// Up to `len` hubs from `start` along walkable links (no jump or jet-jump
/// links, one-way links only forwards), never visiting a hub twice: the
/// route ends early at a dead end ([`Route`] turns around there anyway).
pub fn plan_route(nav: &NavGraph, start: usize, len: usize, seed: u64) -> Vec<usize> {
    if start >= nav.hubs.len() || len == 0 {
        return Vec::new();
    }
    let mut rng = Rng(seed.max(1));
    let mut route = vec![start];
    while route.len() < len {
        let here = *route.last().expect("not empty");
        let fresh: Vec<usize> = nav
            .neighbours(here)
            .filter(|&(link, _)| !nav.links[link].jump && !nav.links[link].jet_jump)
            .map(|(_, hub)| hub)
            .filter(|h| !route.contains(h))
            .collect();
        if fresh.is_empty() {
            break;
        }
        route.push(fresh[rng.below(fresh.len())]);
    }
    route
}

/// The walk points of a route's hubs.
pub fn walk_points(nav: &NavGraph, hubs: &[usize]) -> Vec<Vec3> {
    hubs.iter().filter_map(|&h| nav.walk_point(h)).map(Vec3::from).collect()
}

/// Following a list of points back and forth.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub points: Vec<Vec3>,
    /// Index of the point being walked to.
    pub next: usize,
    /// Walking up the list (else back down it).
    pub forward: bool,
}

impl Route {
    pub fn new(points: Vec<Vec3>) -> Route {
        let next = usize::from(points.len() > 1);
        Route { points, next, forward: true }
    }

    /// The point being walked to.
    pub fn target(&self) -> Option<Vec3> {
        self.points.get(self.next).copied()
    }

    /// Moves on to the following point (turning around at the ends).
    pub fn advance(&mut self) {
        let n = self.points.len();
        if n < 2 {
            return;
        }
        if self.forward && self.next + 1 >= n {
            self.forward = false;
        } else if !self.forward && self.next == 0 {
            self.forward = true;
        }
        self.next = if self.forward { self.next + 1 } else { self.next - 1 };
    }

    /// Advances when `pos` is within `radius` of the target, horizontally
    /// (and within 1.5 m in height). Returns true when it did.
    pub fn reached(&mut self, pos: Vec3, radius: f32) -> bool {
        let Some(t) = self.target() else { return false };
        let d = t - pos;
        if d.x.hypot(d.z) <= radius && d.y.abs() < 1.5 {
            self.advance();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_follow_links_and_skip_jumps() {
        let mut scene = battle_scene::test_arena();
        // Make the centre to wall link a jump link: never walked.
        let jump = scene.nav.links.iter().position(|l| (l.from, l.to) == (1, 4)).unwrap();
        scene.nav.links[jump].jump = true;
        for seed in 1..40 {
            let r = plan_route(&scene.nav, 0, 6, seed);
            assert_eq!(r[0], 0);
            for w in r.windows(2) {
                let linked = scene.nav.neighbours(w[0]).any(|(l, h)| h == w[1] && !scene.nav.links[l].jump);
                assert!(linked, "seed {seed}: {r:?}");
            }
            let mut sorted = r.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(sorted.len(), r.len(), "no hub twice: {r:?}");
        }
        assert!(plan_route(&scene.nav, 99, 4, 1).is_empty());
        // The platform hub's walk point is on top of the platform.
        let pts = walk_points(&scene.nav, &[5]);
        assert!(pts[0].y > 1.5, "{pts:?}");
    }

    #[test]
    fn route_goes_back_and_forth() {
        let mut r = Route::new(vec![Vec3::ZERO, Vec3::X * 10.0, Vec3::X * 20.0]);
        let mut visited = Vec::new();
        let mut pos = Vec3::ZERO;
        for _ in 0..2000 {
            let t = r.target().unwrap();
            let step = (t - pos).clamp_length_max(0.1);
            pos += step;
            if r.reached(pos, 0.5) {
                visited.push(r.next);
            }
        }
        assert_eq!(&visited[..6], &[2, 1, 0, 1, 2, 1], "{visited:?}");
        // One point: stays.
        let mut one = Route::new(vec![Vec3::ONE]);
        assert!(one.reached(Vec3::ONE, 0.5));
        assert_eq!(one.target(), Some(Vec3::ONE));
        assert!(Route::new(Vec::new()).target().is_none());
    }
}
