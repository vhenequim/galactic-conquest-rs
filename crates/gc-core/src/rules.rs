//! The static rules of Galactic Conquest: map, values, costs and starting
//! setups. Nothing here changes during a game.
//!
//! `gc-data` fills a [`Rules`] by running the original `ifs_freeform_*` Lua
//! scripts from the player's install; tests build small ones by hand. Field
//! docs name the Lua source each value comes from (see `docs/gc-rules.md`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A side: `1` or `2`. The Lua scripts compute the other side as `3 - team`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum Team {
    One = 1,
    Two = 2,
}

impl Team {
    pub const BOTH: [Team; 2] = [Team::One, Team::Two];

    pub fn other(self) -> Team {
        match self {
            Team::One => Team::Two,
            Team::Two => Team::One,
        }
    }

    /// `0` for team 1, `1` for team 2: for indexing `[T; 2]` arrays.
    pub fn index(self) -> usize {
        self as usize - 1
    }

    pub fn number(self) -> u8 {
        self as u8
    }
}

impl TryFrom<u8> for Team {
    type Error = String;

    fn try_from(v: u8) -> Result<Self, Self::Error> {
        match v {
            1 => Ok(Team::One),
            2 => Ok(Team::Two),
            _ => Err(format!("team must be 1 or 2, got {v}")),
        }
    }
}

impl From<Team> for u8 {
    fn from(t: Team) -> u8 {
        t.number()
    }
}

/// A map node id as the scripts spell it: a planet (`tat`, `kam`) or a
/// deep-space node (`star12`, `kam_star`).
pub type NodeId = String;

/// Everything static about Galactic Conquest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rules {
    /// Keyed by era id: `"cw"` (Clone Wars) and `"gcw"` (Galactic Civil War).
    pub eras: BTreeMap<String, Era>,
    /// Keyed by scenario id: `"rep"`, `"cis"`, `"all"`, `"imp"`, `"cw"`, `"gcw"`.
    /// Custom games are built at runtime from an era and the custom options.
    pub scenarios: BTreeMap<String, Scenario>,
    /// Starting credits per team (`init_common: ifs_freeform_start_common`, `teamResources`).
    pub start_credits: [i32; 2],
    /// Unit classes in the order the purchase screen lists them
    /// (`purchase_unit`, `ifs_purchase_unit_cost`).
    pub units: Vec<UnitType>,
    /// Battle bonuses in table order (`purchase_tech`, `ifs_purchase_tech_table_freeform`).
    pub bonuses: Vec<Bonus>,
    /// Bonus slots per team (`purchase_tech`, `ifs_purchase_tech_using[team]`): 3.
    pub bonus_slots: usize,
    /// Whether every bonus starts researched, so only the apply cost is ever
    /// paid (`ifs_purchase_tech_cards` starts all `true`).
    pub bonuses_start_researched: bool,
    /// `fleet_costs[n]` is the price of a new fleet when the team already
    /// has `n` fleets (`fleet`, `ifs_freeform_fleet_cost`). No fleet can be
    /// built past the end of the list.
    pub fleet_costs: Vec<i32>,
    /// AI tuning constants (`ai`, main chunk).
    pub ai: AiTuning,
}

/// One era's map and per-team data (`init_cw` / `init_gcw` and their `Setup`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Era {
    pub id: String,
    /// Team codes, `[team 1, team 2]`: `["rep", "cis"]` or `["all", "imp"]` (`teamCode`).
    pub team_codes: [String; 2],
    /// Planets that can be owned, sorted by id (`planetValue`, `planetMission`).
    pub planets: Vec<Planet>,
    /// Adjacency, every node of the era (planets and stars) as a key, the
    /// neighbours in script order (`planetDestination`). Symmetric.
    pub lanes: BTreeMap<NodeId, Vec<NodeId>>,
    /// Space battle missions; one is picked at random per space battle
    /// (`spaceMission.con`).
    pub space_missions: Vec<String>,
    /// Credits for a space battle (`spaceValue`).
    pub space_value: BattleValue,
    /// Each team's base, `[team 1, team 2]` (`planetBase`). A base lost in a
    /// ground battle turns neutral for good.
    pub bases: [NodeId; 2],
    /// Planets a team may start on (`planetStart`), `[team 1, team 2]`.
    pub start_planets: [Vec<NodeId>; 2],
    /// Galaxy-map fleet model per team (`fleetClass`), e.g. `gal_prp_assaultship`.
    pub fleet_models: [String; 2],
    /// Entities of the other era hidden on the galaxy map (`DeleteEntity` calls in `Setup`).
    pub hidden_entities: Vec<String>,
}

impl Era {
    pub fn planet(&self, id: &str) -> Option<&Planet> {
        self.planets.iter().find(|p| p.id == id)
    }

    pub fn is_planet(&self, id: &str) -> bool {
        self.planet(id).is_some()
    }

    pub fn neighbours(&self, id: &str) -> &[NodeId] {
        self.lanes.get(id).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn base(&self, team: Team) -> &str {
        &self.bases[team.index()]
    }
}

/// A planet of an era.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Planet {
    pub id: NodeId,
    /// Ground missions by game mode; GC only defines `"con"` (Conquest),
    /// e.g. `{"con": ["tat2c_con"]}` (`planetMission[p]`; a list when the
    /// script gives several to pick from at random).
    pub missions: BTreeMap<String, Vec<String>>,
    /// Credits for a ground battle here and per-battle income for owning it
    /// (`planetValue[p]`).
    pub value: PlanetValue,
}

/// `planetValue[p]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanetValue {
    /// Paid to the winner of a ground battle on this planet.
    pub victory: i32,
    /// Paid to the loser of a ground battle on this planet.
    pub defeat: i32,
    /// Paid to the owner after every ground battle anywhere.
    pub turn: i32,
}

/// `spaceValue`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BattleValue {
    pub victory: i32,
    pub defeat: i32,
}

/// A fixed starting setup (`start_<id>: Start`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scenario {
    pub id: String,
    /// Era id, a key of [`Rules::eras`].
    pub era: String,
    /// Teams the human plays; the rest are AI. `rep`/`all`: `[One]`,
    /// `cis`/`imp`: `[Two]`, `cw`/`gcw`: `[One, Two]` (hot seat, unreachable
    /// from the original PC menu).
    pub human_teams: Vec<Team>,
    /// Starting owner of every planet (`planetTeam`).
    pub ownership: BTreeMap<NodeId, Team>,
    pub fleets: FleetSetup,
}

/// How starting fleets are placed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FleetSetup {
    /// Fixed nodes (`cw`: kam 1, geo 2).
    Fixed(BTreeMap<NodeId, Team>),
    /// One fleet per team on a random planet of its [`Era::start_planets`]
    /// (`rep`, `cis`, `all`, `imp`).
    RandomStartPlanet,
    /// No fleets (custom games).
    None,
}

/// A purchasable unit class.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnitType {
    /// Purchase key: `soldier`, `pilot`, `assault`, `sniper`, `engineer`,
    /// `marine`, `officer`, `special`.
    pub id: String,
    /// Credits (0 means owned from the start).
    pub cost: i32,
    /// Real class per team code, e.g. `{"all": "all_inf_wookiee"}`
    /// (`ifs_purchase_team_table`); may be empty if not loaded.
    pub classes: BTreeMap<String, String>,
}

/// A battle bonus card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bonus {
    /// `adrenaline`, `supply_cache`, ...
    pub id: String,
    /// The engine bonus activated in battle, without the `team_bonus_`
    /// prefix: `energy_boost`, `supplies`, ...
    pub effect: String,
    /// Price to research (`cost[false]`).
    pub research_cost: i32,
    /// Price to put the card in a slot (`cost[true]`).
    pub apply_cost: i32,
    /// `(lua pattern, weight)` in order; the first pattern found in the
    /// mission name gives the card's weight for that battle. Weight 0 means
    /// it cannot be played there.
    pub hints: Vec<(String, f32)>,
}

/// `ifs_freeform_ai` tuning constants.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AiTuning {
    pub turncount: f32,
    pub fleetscore: f32,
    pub enemyvaluescale: f32,
    pub threatscale: f32,
    pub aggression: f32,
}

impl Rules {
    pub fn era(&self, id: &str) -> Option<&Era> {
        self.eras.get(id)
    }

    pub fn unit(&self, id: &str) -> Option<&UnitType> {
        self.units.iter().find(|u| u.id == id)
    }

    pub fn bonus(&self, id: &str) -> Option<&Bonus> {
        self.bonuses.iter().find(|b| b.id == id)
    }
}
