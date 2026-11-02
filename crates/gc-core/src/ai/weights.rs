//! The AI's map evaluation: `ai: SpreadWeightFromPlanet` (distance falloff)
//! and `ai: CalculateWeights` (the value of every node for one team).
//!
//! All arithmetic is `f64`; the original uses the build's 32-bit Lua numbers.
//! The falloffs are powers of two and the planet values small sums of
//! halves, so both are exact in either width; the threat terms and the sums
//! of many terms can differ in the last bits, which only matters for a draw
//! that lands exactly on a boundary between two candidates.

use std::collections::{BTreeMap, VecDeque};

use crate::ai::AiError;
use crate::rules::{Era, NodeId, Rules, Team};
use crate::state::{FleetSlot, GameState, Owner};

/// Index of the enemy side in [`Weights::defense`] (`defenseValue[node][false]`).
pub const ENEMY: usize = 0;
/// Index of the AI's own side in [`Weights::defense`] (`defenseValue[node][true]`).
pub const OWN: usize = 1;

/// `ai: SpreadWeightFromPlanet(start, 1)`: `1` at `start`, halved per lane
/// along the shortest path, so `2^-distance` for every reachable node.
///
/// The original walks a FIFO queue of `{node, weight}` pairs and keeps a
/// node's weight only when it beats the one already recorded (`[11]`-`[53]`);
/// this is the same walk. [`Falloff`] computes the same numbers for every
/// node at once.
pub fn spread_weight(era: &Era, start: &str) -> BTreeMap<NodeId, f64> {
    let mut weights = BTreeMap::new();
    let mut queue = VecDeque::from([(start.to_string(), 1.0f64)]);
    while let Some((node, w)) = queue.pop_front() {
        if weights.get(&node).is_some_and(|&seen| seen >= w) {
            continue;
        }
        let next = w / 2.0;
        weights.insert(node.clone(), w);
        for n in era.neighbours(&node) {
            if weights.get(n).is_none_or(|&seen: &f64| seen < next) {
                queue.push_back((n.clone(), next));
            }
        }
    }
    weights
}

/// `weightScale` for every pair of nodes of an era (`ai: Init`, run by the
/// shell on every `main: Enter`): `2^-distance`, 0 when unreachable.
#[derive(Debug, Clone, PartialEq)]
pub struct Falloff {
    nodes: Vec<NodeId>,
    index: BTreeMap<NodeId, usize>,
    /// Row-major `nodes.len()` x `nodes.len()`.
    table: Vec<f64>,
}

impl Falloff {
    /// Breadth-first distances from every node of `era.lanes`.
    pub fn new(era: &Era) -> Self {
        let nodes: Vec<NodeId> = era.lanes.keys().cloned().collect();
        let index: BTreeMap<NodeId, usize> = nodes.iter().enumerate().map(|(i, n)| (n.clone(), i)).collect();
        let adjacency: Vec<Vec<usize>> =
            nodes.iter().map(|n| era.neighbours(n).iter().filter_map(|m| index.get(m).copied()).collect()).collect();
        let n = nodes.len();
        let mut table = vec![0.0; n * n];
        let mut queue = VecDeque::new();
        for start in 0..n {
            let row = &mut table[start * n..(start + 1) * n];
            row[start] = 1.0;
            queue.push_back(start);
            while let Some(node) = queue.pop_front() {
                let next = row[node] / 2.0;
                for &m in &adjacency[node] {
                    if row[m] == 0.0 {
                        row[m] = next;
                        queue.push_back(m);
                    }
                }
            }
        }
        Falloff { nodes, index, table }
    }

    /// The node ids, in [`Era::lanes`] order.
    pub fn nodes(&self) -> &[NodeId] {
        &self.nodes
    }

    /// `weightScale[from][to]`, 0 when either node is unknown or `to`
    /// cannot be reached.
    pub fn get(&self, from: &str, to: &str) -> f64 {
        match (self.index.get(from), self.index.get(to)) {
            (Some(&f), Some(&t)) => self.table[f * self.nodes.len() + t],
            _ => 0.0,
        }
    }

    fn row(&self, from: &str) -> Option<&[f64]> {
        let n = self.nodes.len();
        self.index.get(from).map(|&f| &self.table[f * n..(f + 1) * n])
    }
}

/// The result of `ai: CalculateWeights(team)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Weights {
    /// The team the weights were computed for (`playerTeam` at `ai: Enter`).
    pub team: Team,
    /// `weightScale`.
    pub falloff: Falloff,
    /// `defenseValue[node]`, indexed by [`ENEMY`] and [`OWN`].
    pub defense: BTreeMap<NodeId, [f64; 2]>,
    /// `planetValue[node]`: `defense[ENEMY] * aggression + defense[OWN] * (1 - aggression)`.
    pub planet_value: BTreeMap<NodeId, f64>,
}

impl Weights {
    /// `planetValue[node]`, 0 for a node the era does not have.
    pub fn value(&self, node: &str) -> f64 {
        self.planet_value.get(node).copied().unwrap_or(0.0)
    }

    /// `weightScale[from][to]`.
    pub fn falloff(&self, from: &str, to: &str) -> f64 {
        self.falloff.get(from, to)
    }
}

/// The value of an owned planet before any fleet or recency term
/// (`CalculateWeights` `[30]`-`[45]`):
/// `0.5 * (victory + turn * turncount) + 0.5 * (defeat - fleetscore)`.
pub fn planet_base_value(rules: &Rules, victory: f64, defeat: f64, turn: f64) -> f64 {
    let ai = &rules.ai;
    let half = 0.5;
    half * (victory + turn * f64::from(ai.turncount)) + (1.0 - half) * (defeat - f64::from(ai.fleetscore))
}

/// The value of a planet holding a fleet, from its value `v` without it
/// (`CalculateWeights` `[58]`-`[73]`):
/// `0.5 * (spaceVictory + fleetscore * enemyvaluescale + v) + 0.5 * (spaceDefeat - fleetscore)`.
pub fn fleet_value(rules: &Rules, era: &Era, v: f64) -> f64 {
    let ai = &rules.ai;
    let half = 0.5;
    let fleetscore = f64::from(ai.fleetscore);
    half * (f64::from(era.space_value.victory) + fleetscore * f64::from(ai.enemyvaluescale) + v)
        + (1.0 - half) * (f64::from(era.space_value.defeat) - fleetscore)
}

/// `ai: CalculateWeights(team)`, run once per AI half-turn by `ai: Enter`.
///
/// 1. Every planet `p` with an owner gets [`planet_base_value`]; its side
///    is "own" when `planetTeam[p] == team`. A neutral base (owner 0) gets
///    no base term.
/// 2. A fleet on `p` replaces the value with [`fleet_value`], and the side
///    becomes "own" only when `planetFleet[p] == team` (a contested node,
///    `planetFleet == 0`, is enemy).
/// 3. If `p` is in `recentPlanets` at position `i` (1 = newest), the value
///    is multiplied by `2^(i - 4)`: 1/8, 1/4, 1/2.
/// 4. A positive value is added, times the falloff from `p`, to
///    `defense[n][side]` of every node `n`.
/// 5. Every fleet, on any node: `side` = it is the team's own fleet;
///    `threat = threatscale * defense[node][not side]` (all computed before
///    any is added), then `defense[n][side] += threat * falloff(node, n)`.
/// 6. `planetValue[n] = defense[n][ENEMY] * aggression + defense[n][OWN] * (1 - aggression)`.
///
/// Steps 1 to 4 only visit planets (`pairs(planetTeam)`), so a fleet on a
/// deep-space node only acts through step 5.
pub fn calculate_weights(rules: &Rules, era: &Era, state: &GameState, team: Team) -> Result<Weights, AiError> {
    let ai = &rules.ai;
    let falloff = Falloff::new(era);
    let n = falloff.nodes.len();
    let mut defense = vec![[0.0f64; 2]; n];
    let add = |defense: &mut Vec<[f64; 2]>, from: &str, side: usize, value: f64| {
        if let Some(row) = falloff.row(from) {
            for (d, scale) in defense.iter_mut().zip(row) {
                d[side] += value * scale;
            }
        }
    };

    for (p, &owner) in &state.owners {
        let planet = era.planet(p).ok_or_else(|| AiError::UnknownPlanet(p.clone()))?;
        let mut value = 0.0;
        let mut side = ENEMY;
        if let Owner::Team(t) = owner {
            side = if t == team { OWN } else { ENEMY };
            let v = planet.value;
            value = planet_base_value(rules, f64::from(v.victory), f64::from(v.defeat), f64::from(v.turn));
        }
        if let Some(slot) = state.fleet(p) {
            side = if slot == FleetSlot::Team(team) { OWN } else { ENEMY };
            value = fleet_value(rules, era, value);
        }
        if let Some(i) = state.recent_planets.iter().position(|r| r == p) {
            // `ipairs` index i + 1; the loop breaks at the first match.
            value *= 2f64.powi(i as i32 + 1 - 4);
        }
        if value > 0.0 {
            add(&mut defense, p, side, value);
        }
    }

    // Threats: all computed from the planet terms, then added.
    let threatscale = f64::from(ai.threatscale);
    let threats: Vec<(&str, usize, f64)> = state
        .fleets
        .iter()
        .map(|(node, &slot)| {
            let side = if slot == FleetSlot::Team(team) { OWN } else { ENEMY };
            let other = falloff.index.get(node).map_or(0.0, |&i| defense[i][1 - side]);
            (node.as_str(), side, threatscale * other)
        })
        .collect();
    for (node, side, threat) in threats {
        add(&mut defense, node, side, threat);
    }

    let aggression = f64::from(ai.aggression);
    let planet_value = falloff
        .nodes
        .iter()
        .zip(&defense)
        .map(|(node, d)| (node.clone(), d[ENEMY] * aggression + d[OWN] * (1.0 - aggression)))
        .collect();
    let defense = falloff.nodes.iter().cloned().zip(defense).collect();
    Ok(Weights { team, falloff, defense, planet_value })
}
