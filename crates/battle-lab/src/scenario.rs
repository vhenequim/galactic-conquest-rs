//! Scripted scenarios on the Clone Wars arena (`battle-lab scenario`,
//! `docs/design/s3-classes.md` 5.3, gate C28): the human's fireteam orders
//! (follow, hold, attack, regroup, revive me), 100 trials each. Owned by the
//! **squads-orders** module; the skeleton has none.

use crate::Lab;

/// The scenarios this lab knows, by name.
pub const SCENARIOS: &[&str] = &[];

/// Runs scenario `name` for `trials` trials from `seed`; the report as
/// text. Skeleton: every name is unknown.
pub fn run(_lab: &Lab, name: &str, _trials: u32, _seed: u64) -> anyhow::Result<String> {
    anyhow::bail!("unknown scenario {name:?} (known: {SCENARIOS:?})")
}
