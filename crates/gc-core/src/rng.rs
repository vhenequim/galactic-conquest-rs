//! The engine's only source of randomness: a seeded SplitMix64 generator.
//!
//! Every random choice the original scripts make with `math.random` (start
//! fleets, the custom layout shuffle, the space mission pick, the AI bonus
//! card) and the engine's own auto-resolve go through one [`Rng`] stored in
//! [`crate::GameState`]. Its whole state is one `u64`, saved with the game, so
//! a loaded save continues exactly as the original would have.
//!
//! SplitMix64 (Steele, Lea, Flood 2014; the seeding generator of xoshiro) is
//! 64 bits of state, passes BigCrush and is a few lines long. It is not the
//! C library `rand()` the game's Lua calls, so the engine reproduces the
//! original's *rules*, not its exact random draws.

use serde::{Deserialize, Serialize};

const GOLDEN_GAMMA: u64 = 0x9e37_79b9_7f4a_7c15;

/// A SplitMix64 generator. Serializes as `{"state": <u64>}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rng {
    state: u64,
}

impl Rng {
    /// A generator seeded with `seed`. Equal seeds give equal sequences.
    pub fn new(seed: u64) -> Self {
        Rng { state: seed }
    }

    /// The raw state, for display or debugging.
    pub fn state(&self) -> u64 {
        self.state
    }

    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(GOLDEN_GAMMA);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n`, without modulo bias. Returns 0 when `n` is 0.
    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 {
            return 0;
        }
        // Reject the lowest `2^64 mod n` values so every residue is equally likely.
        let threshold = n.wrapping_neg() % n;
        loop {
            let x = self.next_u64();
            if x >= threshold {
                return x % n;
            }
        }
    }

    /// Lua's `math.random(n)`: uniform in `1..=n`. Returns 1 when `n` is 0
    /// (Lua would raise an error; callers never pass 0).
    pub fn random_int(&mut self, n: usize) -> usize {
        self.below(n as u64) as usize + 1
    }

    /// A uniform index into a slice of length `len`: `random_int(len) - 1`.
    pub fn index(&mut self, len: usize) -> usize {
        self.random_int(len) - 1
    }

    /// Lua's `math.random()`: uniform in `[0, 1)`, 53 bits of precision.
    pub fn random_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_same_sequence() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        for _ in 0..100 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
        assert_ne!(Rng::new(1).next_u64(), Rng::new(2).next_u64());
    }

    #[test]
    fn known_splitmix64_values() {
        // Reference values of SplitMix64 seeded with 0.
        let mut r = Rng::new(0);
        assert_eq!(r.next_u64(), 0xe220_a839_7b1d_cdaf);
        assert_eq!(r.next_u64(), 0x6e78_9e6a_a1b9_65f4);
    }

    #[test]
    fn ranges() {
        let mut r = Rng::new(7);
        let mut seen = [false; 3];
        for _ in 0..1000 {
            let i = r.random_int(3);
            assert!((1..=3).contains(&i));
            seen[i - 1] = true;
            let f = r.random_f64();
            assert!((0.0..1.0).contains(&f));
            assert!(r.below(10) < 10);
        }
        assert!(seen.iter().all(|&s| s));
        assert_eq!(r.below(0), 0);
        assert_eq!(r.random_int(1), 1);
    }

    #[test]
    fn serde_round_trip_continues_the_sequence() {
        let mut r = Rng::new(u64::MAX - 3);
        r.next_u64();
        let json = serde_json::to_string(&r).unwrap();
        let mut back: Rng = serde_json::from_str(&json).unwrap();
        assert_eq!(back, r);
        assert_eq!(back.next_u64(), r.next_u64());
    }
}
