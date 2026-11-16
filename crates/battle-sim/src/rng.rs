//! The simulation's random numbers: splitmix64, the generator
//! `crate::weapon` already uses, with independent streams.
//!
//! Every consumer draws from its own stream, derived from the match seed,
//! a subsystem tag and usually a soldier id ([`SimRng::stream`]), so the
//! order in which systems or soldiers draw never changes what another
//! draws. That keeps matches reproducible for a seed, at any thread count.

/// Subsystem tags for [`SimRng::stream`].
pub mod tag {
    pub const MATCH: u64 = 1;
    pub const WEAPON: u64 = 2;
    pub const SPAWN: u64 = 3;
    /// Call signs (`CT-5597`): drawn at the start of a match, never by
    /// gameplay.
    pub const NAME: u64 = 4;
    /// S3, reserved for the arms module: shotgun pellets (if it does not
    /// draw them from the shooter's weapon stream), ordnance.
    pub const PELLET: u64 = 5;
    pub const ORDNANCE: u64 = 6;
    /// S3, reserved: class choices.
    pub const CLASS: u64 = 7;
    pub const AIM: u64 = 16;
    pub const PERCEPTION: u64 = 17;
    pub const DECISION: u64 = 18;
    pub const SQUAD: u64 = 19;
    pub const NAV: u64 = 32;
}

/// A splitmix64 generator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SimRng(pub u64);

impl SimRng {
    pub fn new(seed: u64) -> SimRng {
        SimRng(seed)
    }

    /// An independent stream for `(seed, tag, id)`.
    pub fn stream(seed: u64, tag: u64, id: u64) -> SimRng {
        let mut s = SimRng(seed ^ tag.wrapping_mul(0xa076_1d64_78bd_642f));
        let a = s.next_u64();
        let mut t = SimRng(a ^ id.wrapping_mul(0xe703_7ed1_a0b4_28db));
        SimRng(t.next_u64())
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1).
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Uniform in [lo, hi).
    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }

    /// Uniform in 0..n (0 when n is 0).
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next_u64() % n as u64) as usize }
    }

    /// True with probability `p`.
    pub fn chance(&mut self, p: f32) -> bool {
        self.next_f32() < p
    }

    /// A standard normal number (Box-Muller).
    pub fn normal(&mut self) -> f32 {
        let u1 = self.next_f32().max(1e-7);
        let u2 = self.next_f32();
        (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_are_reproducible_and_independent() {
        let a: Vec<u64> = (0..4).map(|_| SimRng::stream(1, tag::AIM, 3).next_u64()).collect();
        assert!(a.windows(2).all(|w| w[0] == w[1]));
        let mut x = SimRng::stream(1, tag::AIM, 3);
        let mut y = SimRng::stream(1, tag::AIM, 4);
        let mut z = SimRng::stream(1, tag::DECISION, 3);
        let (x, y, z) = (x.next_u64(), y.next_u64(), z.next_u64());
        assert!(x != y && x != z && y != z);
    }

    #[test]
    fn ranges_and_normals_look_right() {
        let mut r = SimRng::new(42);
        let n = 20_000;
        let (mut sum, mut sq) = (0.0f64, 0.0f64);
        for _ in 0..n {
            let u = r.range(2.0, 3.0);
            assert!((2.0..3.0).contains(&u));
            let g = r.normal() as f64;
            sum += g;
            sq += g * g;
        }
        let mean = sum / n as f64;
        let var = sq / n as f64 - mean * mean;
        assert!(mean.abs() < 0.03 && (var - 1.0).abs() < 0.05, "{mean} {var}");
        assert_eq!(r.below(0), 0);
    }
}
