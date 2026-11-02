//! Loads [`gc_core::Rules`] from the player's install by running the
//! original Galactic Conquest scripts.
//!
//! The `ifs_freeform_*` scripts in `shell.lvl` are executed in one
//! [`Vm`] global environment, in this order: `init_common`, the era
//! scripts `init_cw` and `init_gcw`, the six scenario scripts
//! `start_rep/cis/all/imp/cw/gcw`, then `purchase_unit`, `purchase_tech`,
//! `fleet` and `ai`. The engine's UI calls are stubs (see
//! [`swbf_assets::script::vm`]). Then:
//!
//! * each era: `ifs_freeform_init_<era>(this, 1, 2)` and `this:Setup()` on a
//!   fresh stub screen table, reading `teamCode`, `planetValue`,
//!   `planetMission`, `planetDestination`, `spaceMission`, `spaceValue`,
//!   `planetBase`, `planetStart`, `fleetClass` and the `DeleteEntity` calls;
//! * each scenario: `ifs_freeform_start_<id>(this)`, `this:Setup()`,
//!   `this:Start()` (the order `ifs_freeform_main` uses: `OneTimeInit`
//!   calls `Setup`, `Enter` calls `Start`), reading `teamCode` (to find the
//!   era), `planetTeam`, `planetFleet`, `teamResources` and the controller
//!   map passed to `ifs_freeform_controllers` (replaced by a recorder, since
//!   the real one asks the engine which controllers are bound);
//! * globals: `ifs_purchase_unit_types/cost`, `ifs_purchase_team_table`,
//!   `ifs_purchase_tech_table_freeform/using/cards`,
//!   `ifs_freeform_fleet_cost` and the `ifs_freeform_ai` screen table.
//!
//! Each scenario runs twice with `math.random` forced to its lowest and its
//! highest outcome. Fleets that do not depend on it are
//! [`FleetSetup::Fixed`] (or [`FleetSetup::None`] when empty); fleets that
//! land on the first start planet of each team in the low run and the last
//! in the high run are [`FleetSetup::RandomStartPlanet`]. Anything else is
//! an error, as is any missing or malformed value: nothing falls back to
//! built-in numbers.

pub mod mission;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gc_core::rules::{
    AiTuning, BattleValue, Bonus, Era, FleetSetup, Planet, PlanetValue, Rules, Scenario, Team, UnitType,
};
use swbf_assets::script::lua50::{self, LuaError};
use swbf_assets::script::vm::{RandomSource, TableRef, Value, Vm, VmError};

/// Errors from loading the rules.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no Battlefront II install found; set {} to the folder that holds GameData", swbf_assets::install::ENV_VAR)]
    NoInstall,
    #[error("reading {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("shell.lvl is not a valid munged file: {0}")]
    Ucfb(#[from] ucfb::Error),
    #[error("script {0} not found in shell.lvl")]
    MissingScript(String),
    #[error("script {name}: {source}")]
    Parse { name: String, source: LuaError },
    #[error("running {what}: {source}")]
    Script { what: String, source: VmError },
    /// A value the rules need is absent (`path` is a Lua-like access path).
    #[error("missing value {0}")]
    Missing(String),
    /// A value is present but has the wrong type or shape.
    #[error("bad value {path}: {msg}")]
    Invalid { path: String, msg: String },
}

type Result<T> = std::result::Result<T, Error>;

/// Era ids and the scripts that define them.
const ERAS: [(&str, &str); 2] = [("cw", "ifs_freeform_init_cw"), ("gcw", "ifs_freeform_init_gcw")];
/// The fixed scenarios (`ifs_freeform_start_<id>`); custom games are not one.
const SCENARIOS: [&str; 6] = ["rep", "cis", "all", "imp", "cw", "gcw"];
const COMMON: &str = "ifs_freeform_init_common";
/// Scripts whose main chunks define the purchase, fleet and AI tables.
const DATA_SCRIPTS: [&str; 4] =
    ["ifs_freeform_purchase_unit", "ifs_freeform_purchase_tech", "ifs_freeform_fleet", "ifs_freeform_ai"];

/// Load the rules from the install found by [`swbf_assets::install::find`]
/// (`SWBF2_DIR` or the default Steam location).
pub fn load_rules_from_install() -> Result<Rules> {
    let root = swbf_assets::install::find().ok_or(Error::NoInstall)?;
    load_rules(&swbf_assets::install::lvl_dir(&root))
}

/// Load the rules from `<lvl_dir>/shell.lvl` (`lvl_dir` is
/// `GameData/data/_lvl_pc`).
pub fn load_rules(lvl_dir: &Path) -> Result<Rules> {
    let path = lvl_dir.join("shell.lvl");
    let bytes = std::fs::read(&path).map_err(|source| Error::Io { path, source })?;
    load_rules_from_shell(&bytes)
}

/// Load the rules from the bytes of `shell.lvl`.
pub fn load_rules_from_shell(shell_lvl: &[u8]) -> Result<Rules> {
    let root = ucfb::Chunk::root(shell_lvl)?;
    let (scripts, _walk_errors) = swbf_assets::script::scripts(root);
    let mut chunks: HashMap<String, lua50::Chunk> = HashMap::new();
    let wanted: Vec<String> = [COMMON]
        .into_iter()
        .map(str::to_owned)
        .chain(ERAS.iter().map(|(_, s)| (*s).to_owned()))
        .chain(SCENARIOS.iter().map(|s| format!("ifs_freeform_start_{s}")))
        .chain(DATA_SCRIPTS.iter().map(|s| (*s).to_owned()))
        .collect();
    for sc in &scripts {
        let name = sc.name.as_ref();
        if wanted.iter().any(|w| w == name) && !chunks.contains_key(name) {
            let chunk = sc.parse().map_err(|source| Error::Parse { name: name.to_owned(), source })?;
            chunks.insert(name.to_owned(), chunk);
        }
    }
    let mut loader = Loader::new();
    for name in &wanted {
        let chunk = chunks.get(name).ok_or_else(|| Error::MissingScript(name.clone()))?;
        loader.vm.exec(&chunk.main, name).map_err(|source| Error::Script { what: name.clone(), source })?;
        if name == COMMON {
            loader.hook_controllers();
        }
    }
    loader.rules()
}

/// `math.random` source with a settable outcome that counts its calls.
#[derive(Clone)]
struct ProbeRandom {
    unit: Rc<Cell<f64>>,
    calls: Rc<Cell<u32>>,
}

impl RandomSource for ProbeRandom {
    fn next_unit(&mut self) -> f64 {
        self.calls.set(self.calls.get() + 1);
        self.unit.get()
    }
}

/// Longest list the loader reads (a guard against a bogus `n` field).
const MAX_SEQUENCE: usize = 10_000;

/// The lowest and highest `math.random` outcomes.
const LOW: f64 = 0.0;
const HIGH: f64 = 1.0 - 1e-9;

struct Loader {
    vm: Vm,
    rng: ProbeRandom,
    /// The map last passed to `ifs_freeform_controllers`.
    controllers: Rc<RefCell<Option<Value>>>,
}

/// What one scenario run produced.
struct ScenarioRun {
    team_codes: [String; 2],
    ownership: BTreeMap<String, Team>,
    fleets: BTreeMap<String, Team>,
    credits: [i32; 2],
    human_teams: Vec<Team>,
    random_calls: u32,
}

impl Loader {
    fn new() -> Self {
        let mut vm = Vm::new();
        let rng = ProbeRandom { unit: Rc::new(Cell::new(LOW)), calls: Rc::new(Cell::new(0)) };
        vm.set_random(Box::new(rng.clone()));
        Loader { vm, rng, controllers: Rc::new(RefCell::new(None)) }
    }

    /// Replace `ifs_freeform_controllers(this, map)` with a recorder.
    fn hook_controllers(&mut self) {
        let slot = self.controllers.clone();
        self.vm.register("ifs_freeform_controllers", move |_, args| {
            *slot.borrow_mut() = Some(args.get(1).cloned().unwrap_or_default());
            Ok(vec![])
        });
    }

    fn call(&mut self, what: &str, f: &Value, args: &[Value]) -> Result<()> {
        if !matches!(f, Value::Function(_)) {
            return Err(Error::Missing(what.to_owned()));
        }
        self.vm.call(f, args).map_err(|source| Error::Script { what: what.to_owned(), source })?;
        Ok(())
    }

    fn call_global(&mut self, name: &str, args: &[Value]) -> Result<()> {
        let f = self.vm.global(name);
        self.call(name, &f, args)
    }

    /// `this:<method>()` with a raw lookup (the stub screen would answer
    /// any missing method with a stub).
    fn call_method(&mut self, this: &TableRef, method: &str) -> Result<()> {
        let f = this.get_str(method);
        self.call(&format!("this:{method}"), &f, &[Value::Table(this.clone())])
    }

    fn rules(mut self) -> Result<Rules> {
        let mut eras = BTreeMap::new();
        for (id, init) in ERAS {
            eras.insert(id.to_owned(), self.era(id, init)?);
        }
        let mut scenarios = BTreeMap::new();
        let mut start_credits: Option<[i32; 2]> = None;
        for id in SCENARIOS {
            let (scenario, credits) = self.scenario(id, &eras)?;
            match start_credits {
                None => start_credits = Some(credits),
                Some(c) if c != credits => {
                    return Err(Error::Invalid {
                        path: format!("ifs_freeform_start_{id}: teamResources"),
                        msg: format!("{credits:?} differs from {c:?} in an earlier scenario"),
                    });
                }
                Some(_) => {}
            }
            scenarios.insert(id.to_owned(), scenario);
        }
        let start_credits = start_credits.ok_or_else(|| Error::Missing("teamResources".into()))?;
        let mut codes: Vec<&str> = eras.values().flat_map(|e| e.team_codes.iter().map(String::as_str)).collect();
        codes.sort_unstable();
        codes.dedup();
        let units = self.units(&codes)?;
        let bonuses = self.bonuses()?;
        let bonus_slots = self.bonus_slots()?;
        let bonuses_start_researched = self.bonuses_start_researched(bonuses.len())?;
        let fleet_costs = self.fleet_costs()?;
        let ai = self.ai()?;
        Ok(Rules {
            eras,
            scenarios,
            start_credits,
            units,
            bonuses,
            bonus_slots,
            bonuses_start_researched,
            fleet_costs,
            ai,
        })
    }

    fn era(&mut self, id: &str, init: &str) -> Result<Era> {
        let this = self.vm.stub_table("this");
        self.vm.take_deleted_entities();
        self.call_global(init, &[Value::Table(this.clone()), team_value(Team::One), team_value(Team::Two)])?;
        self.call_method(&this, "Setup")?;
        let hidden_entities = self.vm.take_deleted_entities();
        let r = Obj::new(this, init);

        let team_codes = r.table("teamCode")?.team_pair(|v| v.string())?;
        let values = r.table("planetValue")?;
        let missions = r.table("planetMission")?;
        let mut planets = Vec::new();
        for (key, v) in values.entries()? {
            let v = v.table()?;
            let value = PlanetValue {
                victory: v.field("victory")?.int()?,
                defeat: v.field("defeat")?.int()?,
                turn: v.field("turn")?.int()?,
            };
            let mut by_mode = BTreeMap::new();
            for (mode, list) in missions.table(&key)?.entries()? {
                by_mode.insert(mode, list.string_list()?);
            }
            planets.push(Planet { id: key, missions: by_mode, value });
        }
        for (key, _) in missions.entries()? {
            if !planets.iter().any(|p| p.id == key) {
                return Err(Error::Missing(format!("{}.planetValue.{key} (planet has a mission)", r.path)));
            }
        }
        planets.sort_by(|a, b| a.id.cmp(&b.id));
        if planets.is_empty() {
            return Err(Error::Missing(format!("{}.planetValue entries", r.path)));
        }

        let dest = r.table("planetDestination")?;
        let mut lanes = BTreeMap::new();
        for (key, list) in dest.entries()? {
            lanes.insert(key, list.string_list()?);
        }
        check_lanes(&lanes, &dest.path)?;
        for p in &planets {
            if !lanes.contains_key(&p.id) {
                return Err(Error::Missing(format!("{}.{} (planet without lanes)", dest.path, p.id)));
            }
        }

        let space_missions = r.table("spaceMission")?.field("con")?.string_list()?;
        let sv = r.table("spaceValue")?;
        let space_value = BattleValue { victory: sv.field("victory")?.int()?, defeat: sv.field("defeat")?.int()? };
        let is_planet = |n: &str| planets.iter().any(|p| p.id == n);
        let bases = r.table("planetBase")?.team_pair(|v| v.planet(&is_planet))?;
        let start_planets = r.table("planetStart")?.team_pair(|v| {
            let list = v.string_list()?;
            for p in &list {
                if !is_planet(p) {
                    return Err(v.invalid(&format!("`{p}` is not a planet")));
                }
            }
            Ok(list)
        })?;
        let fleet_models = r.table("fleetClass")?.team_pair(|v| v.string())?;
        Ok(Era {
            id: id.to_owned(),
            team_codes,
            planets,
            lanes,
            space_missions,
            space_value,
            bases,
            start_planets,
            fleet_models,
            hidden_entities,
        })
    }

    fn scenario_run(&mut self, id: &str, unit: f64) -> Result<ScenarioRun> {
        let script = format!("ifs_freeform_start_{id}");
        self.rng.unit.set(unit);
        self.rng.calls.set(0);
        *self.controllers.borrow_mut() = None;
        let this = self.vm.stub_table("this");
        self.call_global(&script, &[Value::Table(this.clone())])?;
        self.call_method(&this, "Setup")?;
        // Only `Start` decides fleets; count its random calls alone.
        self.rng.calls.set(0);
        self.call_method(&this, "Start")?;
        let random_calls = self.rng.calls.get();
        self.vm.take_deleted_entities();
        let r = Obj::new(this, &script);
        let team_codes = r.table("teamCode")?.team_pair(|v| v.string())?;
        let mut ownership = BTreeMap::new();
        for (planet, team) in r.table("planetTeam")?.entries()? {
            let n = team.int()?;
            if n == 0 {
                continue; // neutral
            }
            ownership.insert(planet, team.team()?);
        }
        let mut fleets = BTreeMap::new();
        for (node, team) in r.table("planetFleet")?.entries()? {
            fleets.insert(node, team.team()?);
        }
        let credits = r.table("teamResources")?.team_pair(|v| v.int())?;
        let map = self
            .controllers
            .borrow()
            .clone()
            .ok_or_else(|| Error::Missing(format!("{script}: call to ifs_freeform_controllers")))?;
        let map = V { v: map, path: format!("{script}: ifs_freeform_controllers map") }.table()?;
        let mut human: BTreeSet<Team> = BTreeSet::new();
        for (_, team) in map.entries_any()? {
            human.insert(team.team()?);
        }
        if human.is_empty() {
            return Err(Error::Invalid { path: map.path, msg: "no controller is mapped to a team".into() });
        }
        Ok(ScenarioRun {
            team_codes,
            ownership,
            fleets,
            credits,
            human_teams: human.into_iter().collect(),
            random_calls,
        })
    }

    fn scenario(&mut self, id: &str, eras: &BTreeMap<String, Era>) -> Result<(Scenario, [i32; 2])> {
        let path = format!("ifs_freeform_start_{id}");
        let low = self.scenario_run(id, LOW)?;
        let high = self.scenario_run(id, HIGH)?;
        let era = eras.values().find(|e| e.team_codes == low.team_codes).ok_or_else(|| Error::Invalid {
            path: format!("{path}: teamCode"),
            msg: format!("{:?} matches no era", low.team_codes),
        })?;
        for planet in low.ownership.keys() {
            if !era.is_planet(planet) {
                return Err(Error::Invalid {
                    path: format!("{path}: planetTeam.{planet}"),
                    msg: format!("not a planet of era {}", era.id),
                });
            }
        }
        if low.ownership != high.ownership || low.human_teams != high.human_teams || low.credits != high.credits {
            return Err(Error::Invalid { path: path.clone(), msg: "starting ownership depends on math.random".into() });
        }
        let fleets = if low.random_calls == 0 && high.random_calls == 0 {
            if low.fleets != high.fleets {
                return Err(Error::Invalid { path, msg: "fleets differ between runs without math.random".into() });
            }
            for node in low.fleets.keys() {
                if !era.lanes.contains_key(node) {
                    return Err(Error::Invalid {
                        path: format!("{path}: planetFleet.{node}"),
                        msg: format!("not a node of era {}", era.id),
                    });
                }
            }
            if low.fleets.is_empty() { FleetSetup::None } else { FleetSetup::Fixed(low.fleets) }
        } else if is_random_start(&low.fleets, &high.fleets, era) {
            FleetSetup::RandomStartPlanet
        } else {
            return Err(Error::Invalid {
                path,
                msg: format!(
                    "fleets depend on math.random in an unrecognised way (low {:?}, high {:?})",
                    low.fleets, high.fleets
                ),
            });
        };
        let scenario = Scenario {
            id: id.to_owned(),
            era: era.id.clone(),
            human_teams: low.human_teams,
            ownership: low.ownership,
            fleets,
        };
        Ok((scenario, low.credits))
    }

    fn global(&self, name: &str) -> V {
        V { v: self.vm.global(name), path: name.to_owned() }
    }

    fn units(&self, codes: &[&str]) -> Result<Vec<UnitType>> {
        let types = self.global("ifs_purchase_unit_types").string_list()?;
        let costs = self.global("ifs_purchase_unit_cost").table()?;
        let team_table = self.global("ifs_purchase_team_table");
        let team_table = team_table.v.as_table().map(|_| team_table.table()).transpose()?;
        let mut units = Vec::new();
        for ty in types {
            let cost = costs.field(&ty)?.int()?;
            let mut classes = BTreeMap::new();
            if let Some(tt) = &team_table {
                for &code in codes {
                    let Some(entry) = tt.opt_table(code)? else { continue };
                    let Some(cls) = entry.opt_table("classes")? else { continue };
                    let Some(unit) = cls.opt_table(&ty)? else { continue };
                    let name = unit.field("name")?;
                    classes.insert(code.to_owned(), class_from_entity_key(&name)?);
                }
            }
            units.push(UnitType { id: ty, cost, classes });
        }
        if units.is_empty() {
            return Err(Error::Missing("ifs_purchase_unit_types entries".into()));
        }
        Ok(units)
    }

    fn bonuses(&self) -> Result<Vec<Bonus>> {
        let list = self.global("ifs_purchase_tech_table_freeform").table()?;
        let mut out = Vec::new();
        for card in list.sequence()? {
            let card = card.table()?;
            let cost = card.table("cost")?;
            let mut hints = Vec::new();
            for h in card.table("hints")?.sequence()? {
                let h = h.table()?;
                hints.push((h.index(1)?.string()?, h.index(2)?.number()?));
            }
            out.push(Bonus {
                id: card.field("name")?.string()?,
                effect: card.field("bonus")?.string()?,
                research_cost: cost.key(&Value::Bool(false), "[false]")?.int()?,
                apply_cost: cost.key(&Value::Bool(true), "[true]")?.int()?,
                hints,
            });
        }
        if out.is_empty() {
            return Err(Error::Missing("ifs_purchase_tech_table_freeform entries".into()));
        }
        Ok(out)
    }

    fn bonus_slots(&self) -> Result<usize> {
        let using = self.global("ifs_purchase_tech_using").table()?;
        let [a, b] = using.team_pair(|v| Ok(v.table()?.sequence()?.len()))?;
        if a != b {
            return Err(Error::Invalid { path: using.path, msg: format!("teams have {a} and {b} slots") });
        }
        if a == 0 {
            return Err(Error::Missing(format!("{}[1] slots", using.path)));
        }
        Ok(a)
    }

    fn bonuses_start_researched(&self, n: usize) -> Result<bool> {
        let cards = self.global("ifs_purchase_tech_cards").table()?;
        let per_team = cards.team_pair(|v| {
            let t = v.table()?;
            (1..=n).try_fold(true, |all, i| Ok(all && t.index(i)?.v.as_bool() == Some(true)))
        })?;
        Ok(per_team.iter().all(|&b| b))
    }

    fn fleet_costs(&self) -> Result<Vec<i32>> {
        let t = self.global("ifs_freeform_fleet_cost").table()?;
        let mut out = Vec::new();
        // Keys 0, 1, 2, ... up to the first missing one.
        while let Some(v) = t.index_opt(out.len()) {
            if out.len() >= MAX_SEQUENCE {
                return Err(v.invalid("implausibly many fleet costs"));
            }
            out.push(v.int()?);
        }
        if out.is_empty() {
            return Err(Error::Missing(format!("{}[0]", t.path)));
        }
        Ok(out)
    }

    fn ai(&self) -> Result<AiTuning> {
        let ai = self.global("ifs_freeform_ai").table()?;
        Ok(AiTuning {
            turncount: ai.field("turncount")?.number()?,
            fleetscore: ai.field("fleetscore")?.number()?,
            enemyvaluescale: ai.field("enemyvaluescale")?.number()?,
            threatscale: ai.field("threatscale")?.number()?,
            aggression: ai.field("aggression")?.number()?,
        })
    }
}

fn team_value(t: Team) -> Value {
    Value::Number(f32::from(t.number()))
}

/// One fleet per team, on the first start planet in the low run and the
/// last in the high run.
fn is_random_start(low: &BTreeMap<String, Team>, high: &BTreeMap<String, Team>, era: &Era) -> bool {
    let check = |fleets: &BTreeMap<String, Team>, pick: fn(&[String]) -> Option<&String>| {
        fleets.len() == 2
            && Team::BOTH.iter().all(|&t| {
                let want = pick(&era.start_planets[t.index()]);
                want.is_some_and(|w| fleets.get(w) == Some(&t))
            })
    };
    check(low, |l| l.first()) && check(high, |l| l.last())
}

/// Lanes must name known nodes and be symmetric.
fn check_lanes(lanes: &BTreeMap<String, Vec<String>>, path: &str) -> Result<()> {
    for (from, list) in lanes {
        for to in list {
            match lanes.get(to) {
                None => {
                    return Err(Error::Invalid {
                        path: format!("{path}.{from}"),
                        msg: format!("neighbour `{to}` has no lane list"),
                    });
                }
                Some(back) if !back.contains(from) => {
                    return Err(Error::Invalid {
                        path: format!("{path}.{from}"),
                        msg: format!("lane to `{to}` is not symmetric"),
                    });
                }
                Some(_) => {}
            }
        }
    }
    Ok(())
}

/// `entity.all.inf_wookiee` (the unit's localization key) to the class
/// name `all_inf_wookiee`.
fn class_from_entity_key(v: &V) -> Result<String> {
    let s = v.string()?;
    let rest = s.strip_prefix("entity.").ok_or_else(|| v.invalid("expected `entity.<side>.<class>`"))?;
    let (side, class) = rest.split_once('.').ok_or_else(|| v.invalid("expected `entity.<side>.<class>`"))?;
    Ok(format!("{side}_{class}"))
}

/// A Lua value with the access path it was read from (for errors).
struct V {
    v: Value,
    path: String,
}

impl V {
    fn invalid(&self, msg: &str) -> Error {
        Error::Invalid { path: self.path.clone(), msg: msg.to_owned() }
    }

    fn table(&self) -> Result<Obj> {
        match &self.v {
            Value::Table(t) => Ok(Obj { t: t.clone(), path: self.path.clone() }),
            Value::Nil => Err(Error::Missing(self.path.clone())),
            v => Err(self.invalid(&format!("expected a table, got {}", v.type_name()))),
        }
    }

    fn number(&self) -> Result<f32> {
        match &self.v {
            Value::Number(n) if n.is_finite() => Ok(*n),
            Value::Nil => Err(Error::Missing(self.path.clone())),
            v => Err(self.invalid(&format!("expected a number, got {v:?}"))),
        }
    }

    fn int(&self) -> Result<i32> {
        let n = self.number()?;
        if n.fract() != 0.0 || n.abs() > i32::MAX as f32 {
            return Err(self.invalid(&format!("expected an integer, got {n}")));
        }
        Ok(n as i32)
    }

    fn team(&self) -> Result<Team> {
        let n = self.int()?;
        u8::try_from(n)
            .ok()
            .and_then(|n| Team::try_from(n).ok())
            .ok_or_else(|| self.invalid(&format!("expected team 1 or 2, got {n}")))
    }

    fn string(&self) -> Result<String> {
        match &self.v {
            Value::Str(s) => s.as_str().map(str::to_owned).ok_or_else(|| self.invalid("string is not UTF-8")),
            Value::Nil => Err(Error::Missing(self.path.clone())),
            v => Err(self.invalid(&format!("expected a string, got {}", v.type_name()))),
        }
    }

    /// A string, or a list of strings (`t[1..n]`).
    fn string_list(&self) -> Result<Vec<String>> {
        if let Value::Str(_) = self.v {
            return Ok(vec![self.string()?]);
        }
        let list = self.table()?.sequence()?.iter().map(V::string).collect::<Result<Vec<_>>>()?;
        if list.is_empty() {
            return Err(Error::Missing(format!("{}[1]", self.path)));
        }
        Ok(list)
    }

    /// A planet id accepted by `is_planet`.
    fn planet(&self, is_planet: &dyn Fn(&str) -> bool) -> Result<String> {
        let s = self.string()?;
        if !is_planet(&s) {
            return Err(self.invalid(&format!("`{s}` is not a planet")));
        }
        Ok(s)
    }
}

/// A Lua table with its access path. Reads are raw (no `__index`).
struct Obj {
    t: TableRef,
    path: String,
}

impl Obj {
    fn new(t: TableRef, path: &str) -> Self {
        Obj { t, path: path.to_owned() }
    }

    fn key(&self, key: &Value, shown: &str) -> Result<V> {
        let v = V { v: self.t.get(key), path: format!("{}{shown}", self.path) };
        if v.v.is_nil() { Err(Error::Missing(v.path)) } else { Ok(v) }
    }

    /// A required string field.
    fn field(&self, name: &str) -> Result<V> {
        self.key(&Value::str(name), &format!(".{name}"))
    }

    fn table(&self, name: &str) -> Result<Obj> {
        self.field(name)?.table()
    }

    /// An optional table field (missing: `None`; present but not a table: error).
    fn opt_table(&self, name: &str) -> Result<Option<Obj>> {
        match self.t.get_str(name) {
            Value::Nil => Ok(None),
            v => V { v, path: format!("{}.{name}", self.path) }.table().map(Some),
        }
    }

    /// A required integer key.
    fn index(&self, i: usize) -> Result<V> {
        self.key(&Value::Number(i as f32), &format!("[{i}]"))
    }

    fn index_opt(&self, i: usize) -> Option<V> {
        let v = self.t.get(&Value::Number(i as f32));
        (!v.is_nil()).then(|| V { v, path: format!("{}[{i}]", self.path) })
    }

    /// `[team 1, team 2]` from `t[1]` and `t[2]`.
    fn team_pair<T>(&self, f: impl Fn(&V) -> Result<T>) -> Result<[T; 2]> {
        Ok([f(&self.index(1)?)?, f(&self.index(2)?)?])
    }

    /// `t[1..getn(t)]`.
    fn sequence(&self) -> Result<Vec<V>> {
        let n = self.t.getn();
        if n > MAX_SEQUENCE {
            return Err(Error::Invalid { path: self.path.clone(), msg: format!("list of {n} entries is implausible") });
        }
        (1..=n).map(|i| self.index(i)).collect()
    }

    /// Every entry; keys must be strings.
    fn entries(&self) -> Result<Vec<(String, V)>> {
        self.t
            .pairs()
            .into_iter()
            .map(|(k, v)| {
                let key = V { v: k, path: format!("{} key", self.path) }.string()?;
                let path = format!("{}.{key}", self.path);
                Ok((key, V { v, path }))
            })
            .collect()
    }

    /// Every entry, any key type.
    fn entries_any(&self) -> Result<Vec<(Value, V)>> {
        Ok(self
            .t
            .pairs()
            .into_iter()
            .map(|(k, v)| {
                let path = format!("{}[{}]", self.path, k.to_display());
                (k, V { v, path })
            })
            .collect())
    }
}

#[cfg(test)]
mod tests;
