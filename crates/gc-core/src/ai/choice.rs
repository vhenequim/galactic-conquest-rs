//! The AI's three weighted random choices of a half-turn:
//! `ai: CalculatePurchaseItem`, `ai: CalculateBuildFleet` and
//! `ai: CalculateMoveFleet`.
//!
//! Each builds a table of candidates with weights, draws
//! `r = math.random() * scale` and walks the table with `pairs`, taking the
//! first candidate for which `r - weight` (accumulated) drops to 0 or
//! below. When `scale` equals the sum of the weights every candidate is
//! taken with probability `weight / sum`, whatever the walk order; the
//! engine walks in a fixed order (sorted ids, lane order). The purchase is
//! the exception (see [`purchase_options`]).

use crate::ai::weights::Weights;
use crate::engine::{Action, fleet_cost};
use crate::rng::Rng;
use crate::rules::{Era, NodeId, Rules, Team};
use crate::state::{FleetSlot, GameState, Owner};

/// Base of the unit scale (`CalculatePurchaseItem` `[18]`, `R6 := 100`).
pub const UNIT_SCALE_BASE: f64 = 100.0;
/// Base of the bonus scale (`CalculatePurchaseItem` `[87]`, `R8 := 40`).
pub const TECH_SCALE_BASE: f64 = 40.0;
/// Exponent factor on planet values in build and move weights
/// (`CalculateBuildFleet` `[80]`, `CalculateMoveFleet` `[34]`: `0.2`).
pub const VALUE_EXPONENT: f64 = 0.2;
/// Exponent factor on fleet pressure in build weights (`CalculateBuildFleet` `[82]`: `2`).
pub const PRESSURE_EXPONENT: f64 = 2.0;
/// Share of the fleet price kept back when deciding whether to build
/// (`CalculateBuildFleet` `[105]`: `0.75`).
pub const BUILD_RESERVE: f64 = 0.75;

/// The first candidate for which `r - weight` (accumulated) is `<= 0`, as
/// every pick loop of the original does. `None` when `r` exceeds the sum.
pub fn pick<T>(items: &[(T, f64)], r: f64) -> Option<usize> {
    let mut r = r;
    for (i, (_, w)) in items.iter().enumerate() {
        r -= w;
        if r <= 0.0 {
            return Some(i);
        }
    }
    None
}

/// The candidates of `ai: CalculatePurchaseItem` for `team`.
#[derive(Debug, Clone, PartialEq)]
pub struct PurchaseOptions {
    /// `100 +` the cost of every unit the opponent owns.
    pub unit_scale: f64,
    /// Unowned, affordable unit classes, weight `unit_scale / cost`, in
    /// [`Rules::units`] order.
    pub units: Vec<(Action, f64)>,
    /// `40 +` the apply cost of every card in the opponent's slots, or
    /// `None` when the team has no empty slot (no card is considered then).
    pub tech_scale: Option<f64>,
    /// Affordable cards, weight `tech_scale / price`, in [`Rules::bonuses`]
    /// order: slotted into the first empty slot when researched, else
    /// researched (`ai: PurchaseTech`).
    pub bonuses: Vec<(Action, f64)>,
}

impl PurchaseOptions {
    /// The scale of the draw: the sum of the **unit** weights only. The
    /// original adds the card weights to a different register (`R9`, `[142]`)
    /// than the total it draws with (`R3`, `[149]`).
    pub fn draw_scale(&self) -> f64 {
        self.units.iter().map(|u| u.1).sum()
    }
}

/// `ai: CalculatePurchaseItem` `[4]`-`[145]`, using `credits` as the funds.
///
/// * Units: every class in the purchase list the team does not own and can
///   afford, weight `unit_scale / cost`. A class costing 0 would divide by
///   zero in the original; GC owns those from the start and they are
///   skipped here.
/// * Cards, only if one of the team's slots is empty: every card whose
///   price (apply cost when researched, research cost otherwise) is
///   affordable, weight `tech_scale / price`. A card may be bought again
///   while already slotted.
pub fn purchase_options(rules: &Rules, state: &GameState, team: Team) -> PurchaseOptions {
    let ti = team.index();
    let funds = state.credits_of(team);
    let unit_cost = |id: &str| rules.unit(id).map_or(0, |u| u.cost);
    let unit_scale =
        UNIT_SCALE_BASE + state.units[team.other().index()].iter().map(|u| f64::from(unit_cost(u))).sum::<f64>();
    let units = rules
        .units
        .iter()
        .filter(|u| !state.units[ti].contains(&u.id) && u.cost <= funds && u.cost > 0)
        .map(|u| (Action::BuyUnit { unit: u.id.clone() }, unit_scale / f64::from(u.cost)))
        .collect();

    let first_empty = state.bonus_slots[ti].iter().position(Option::is_none);
    let mut tech_scale = None;
    let mut bonuses = Vec::new();
    if let Some(slot) = first_empty {
        let opponent: f64 = state.bonus_slots[team.other().index()]
            .iter()
            .flatten()
            .map(|id| f64::from(rules.bonus(id).map_or(0, |b| b.apply_cost)))
            .sum();
        let scale = TECH_SCALE_BASE + opponent;
        tech_scale = Some(scale);
        for b in &rules.bonuses {
            let researched = state.researched[ti].contains(&b.id);
            let price = if researched { b.apply_cost } else { b.research_cost };
            if price > funds || price <= 0 {
                continue;
            }
            let action = if researched {
                Action::SlotBonus { bonus: b.id.clone(), slot }
            } else {
                Action::ResearchBonus { bonus: b.id.clone() }
            };
            bonuses.push((action, scale / f64::from(price)));
        }
    }
    PurchaseOptions { unit_scale, units, tech_scale, bonuses }
}

/// The purchase draw (`[146]`-`[166]`): `r = random() * draw_scale`, then a walk
/// over **all** candidates in `pairs` order.
///
/// The original keys its candidate table by fresh closures, so `pairs`
/// visits them in an order set by their memory addresses: unknowable and
/// different on every call. The engine models it as a uniformly random
/// order (a Fisher-Yates shuffle drawn from `rng`). Because the draw scale
/// counts only units, a card can still be bought when it comes early in
/// that order, and when no unit is affordable (`r = 0`) the first card in
/// the order is bought. Exactly one item is bought whenever there is any.
pub fn choose_purchase(options: &PurchaseOptions, rng: &mut Rng) -> Option<Action> {
    let r = rng.random_f64() * options.draw_scale();
    let mut items: Vec<(Action, f64)> = options.units.iter().chain(&options.bonuses).cloned().collect();
    for i in (1..items.len()).rev() {
        let j = rng.index(i + 1);
        items.swap(i, j);
    }
    pick(&items, r).map(|i| items[i].0.clone())
}

/// The candidates of `ai: CalculateBuildFleet` for `team`.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildOptions {
    /// `ifs_freeform_fleet.fleetCost`: the price of the next fleet.
    pub cost: i32,
    /// The team's credits.
    pub funds: i32,
    /// Own planets with no fleet at all, in era order, with weight
    /// `2^(0.2 * planetValue[p] + 2 * pressure[p])`.
    pub candidates: Vec<(NodeId, f64)>,
    /// `pressure[p] = 1 + sum(falloff from enemy or contested fleets) - sum(falloff from own fleets)`,
    /// same order as `candidates`.
    pub pressure: Vec<f64>,
}

impl BuildOptions {
    /// Sum of the candidate weights.
    pub fn total(&self) -> f64 {
        self.candidates.iter().map(|c| c.1).sum()
    }

    /// The draw scale (`[100]`-`[107]`): the total when the fleet is free, else
    /// `total * funds / (funds - 0.75 * cost)`. So a fleet is built with
    /// probability `1 - 0.75 * cost / funds`.
    pub fn draw_scale(&self) -> f64 {
        let total = self.total();
        if self.cost == 0 {
            total
        } else {
            let funds = f64::from(self.funds);
            total * funds / (funds - f64::from(self.cost) * BUILD_RESERVE)
        }
    }
}

/// `ai: CalculateBuildFleet` `[4]`-`[99]`. `None` when the team cannot build:
/// the fleet list is exhausted (`fleetCost` nil) or the price is above its
/// credits. The original only builds on own planets with no fleet at all;
/// it never builds into an enemy fleet (contesting it), though the rules
/// allow that.
pub fn build_options(
    rules: &Rules,
    era: &Era,
    state: &GameState,
    team: Team,
    weights: &Weights,
) -> Option<BuildOptions> {
    let cost = fleet_cost(rules, state, team)?;
    let funds = state.credits_of(team);
    if cost > funds {
        return None;
    }
    let mut candidates = Vec::new();
    let mut pressure = Vec::new();
    for p in &era.planets {
        if state.owner(&p.id) != Some(Owner::Team(team)) || state.fleet(&p.id).is_some() {
            continue;
        }
        let mut c = 1.0;
        for (node, &slot) in &state.fleets {
            let sign = if slot == FleetSlot::Team(team) { -1.0 } else { 1.0 };
            c += sign * weights.falloff(node, &p.id);
        }
        let w = 2f64.powf(VALUE_EXPONENT * weights.value(&p.id) + PRESSURE_EXPONENT * c);
        candidates.push((p.id.clone(), w));
        pressure.push(c);
    }
    Some(BuildOptions { cost, funds, candidates, pressure })
}

/// The build draw (`[108]`-`[138]`): `r = random() * draw_scale`; no build when
/// `r` is past the total.
pub fn choose_build(options: &BuildOptions, rng: &mut Rng) -> Option<NodeId> {
    let r = rng.random_f64() * options.draw_scale();
    pick(&options.candidates, r).map(|i| options.candidates[i].0.clone())
}

/// `ai: CalculateMoveFleet` `[4]`-`[50]`: for every node holding the team's
/// fleet (alone, not contested), every lane to a node where `planetFleet`
/// is not the team (`[26]`), weight
/// `2^(0.2 * (planetValue[to] - planetValue[from]))`.
///
/// So a contested node (`planetFleet == 0`) is a target, as `fleet:
/// IsValidMove` allows; the move starts a space battle there. Contested
/// nodes only last into a half-turn when a human builds a fleet under an
/// enemy fleet on an own planet, which normal play does not produce.
pub fn move_options(era: &Era, state: &GameState, team: Team, weights: &Weights) -> Vec<((NodeId, NodeId), f64)> {
    let mut moves = Vec::new();
    for (node, &slot) in &state.fleets {
        if slot != FleetSlot::Team(team) {
            continue;
        }
        let from = weights.value(node);
        for to in era.neighbours(node) {
            if state.fleet(to) == Some(FleetSlot::Team(team)) {
                continue;
            }
            let w = 2f64.powf(VALUE_EXPONENT * (weights.value(to) - from));
            moves.push(((node.clone(), to.clone()), w));
        }
    }
    moves
}

/// The move draw (`[51]`-`[76]`): `r = random() * total`. Some move is always
/// taken when there is one, however bad; with none the turn ends without a
/// move (`ai: UpdateDone`).
pub fn choose_move(moves: &[((NodeId, NodeId), f64)], rng: &mut Rng) -> Option<(NodeId, NodeId)> {
    let total: f64 = moves.iter().map(|m| m.1).sum();
    let r = rng.random_f64() * total;
    pick(moves, r).map(|i| moves[i].0.clone())
}
