//! Mission setup: what a battle loads and how it is configured, read by
//! running the original mission scripts from `mission.lvl`.
//!
//! Layout of `mission.lvl` (see `docs/formats/mission.md`):
//!
//! ```text
//! ucfb
//!   scr_                      library scripts at the top level: setup_teams,
//!                             objective, objectiveconquest, gametype_conquest,
//!                             multiobjectivecontainer, linked*, ambush, ...
//!   lvl_ <fnv1a(mission)>     one sub-level per mission, e.g. tat2g_con
//!     scr_                    the mission script (NAME, INFO, BODY)
//! ```
//!
//! A mission script's main chunk loads its libraries with
//! `ScriptCB_DoFile` and defines `ScriptInit` and `ScriptPostLoad` (some
//! also `ScriptPreInit`). [`MissionLvl::run`] does what the engine does:
//! it runs the main chunk, then `ScriptPreInit` (when defined),
//! `ScriptInit` and `ScriptPostLoad`, in one [`Vm`](swbf_assets::script::vm::Vm)
//! global environment. `ScriptCB_DoFile(name)` runs the named script from
//! `mission.lvl` (names compare case-insensitively).
//!
//! Every engine function is replaced by a recorder, so each call the
//! scripts make is kept, in order, with its arguments ([`EngineCall`]).
//! Which globals are engine functions is decided per chunk, before it
//! runs, from its bytecode: a global that is read and then called, and that
//! is still undefined at that point. Other undefined globals read as `nil`,
//! as in the engine (stub globals are off). Recorders return what keeps the
//! scripts on their normal path; the values are synthesized, not the
//! engine's, and are listed in `docs/formats/mission.md`.
//!
//! Two script functions are wrapped to see their arguments:
//! `SetupTeams(t)` (to learn each class's role and each team's side key)
//! and `Objective.Start(self)` (to find every started objective, e.g. the
//! `ObjectiveConquest` instance, and its command posts).
//!
//! The recorded calls are then interpreted into a [`MissionSetup`]: data
//! files and sub-levels (`ReadDataFile`), teams (`SetTeamName`,
//! `SetUnitCount`, `SetReinforcementCount`, `AddUnitClass`,
//! `SetHeroClass`, `SetTeamAsFriend`, ...), objectives and command posts,
//! AI settings, map settings, audio. The raw calls stay available in
//! [`MissionSetup::calls`].

mod files;
mod run;

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde::Serialize;
use swbf_assets::script::lua50::{self, LuaError};
use swbf_assets::script::vm::VmError;

pub use files::{DataFileCheck, resolve_data_file, verify_data_files};

/// Errors from loading or running a mission.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no Battlefront II install found; set {} to the folder that holds GameData", swbf_assets::install::ENV_VAR)]
    NoInstall,
    #[error("reading {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("mission.lvl is not a valid munged file: {0}")]
    Ucfb(#[from] ucfb::Error),
    #[error("script {0} not found in mission.lvl")]
    MissingScript(String),
    #[error("script {name}: {source}")]
    Parse { name: String, source: LuaError },
    #[error("running {what}: {source}")]
    Script { what: String, source: VmError },
    /// The mission script does not define a function the engine calls.
    #[error("{mission} does not define {function}")]
    MissingEntryPoint { mission: String, function: &'static str },
}

type Result<T> = std::result::Result<T, Error>;

/// Load `<lvl_dir>/mission.lvl` and run one mission (`"tat2g_con"`).
pub fn load_mission(lvl_dir: &Path, name: &str) -> Result<MissionSetup> {
    MissionLvl::open(lvl_dir)?.run(name)
}

/// [`load_mission`] on the install found by [`swbf_assets::install::find`].
pub fn load_mission_from_install(name: &str) -> Result<MissionSetup> {
    let root = swbf_assets::install::find().ok_or(Error::NoInstall)?;
    load_mission(&swbf_assets::install::lvl_dir(&root), name)
}

/// The scripts of `mission.lvl`, parsed once so that many missions can be
/// run from them.
pub struct MissionLvl {
    /// Parsed scripts by lowercase name (first occurrence wins).
    scripts: Rc<HashMap<String, Rc<lua50::Chunk>>>,
    /// Scripts that failed to parse, by lowercase name.
    broken: Rc<HashMap<String, String>>,
    /// Mission script names (scripts inside a `lvl_` sub-level), in file order.
    missions: Vec<String>,
}

impl MissionLvl {
    /// Read and parse `<lvl_dir>/mission.lvl`.
    pub fn open(lvl_dir: &Path) -> Result<Self> {
        let path = lvl_dir.join("mission.lvl");
        let bytes = std::fs::read(&path).map_err(|source| Error::Io { path, source })?;
        Self::from_bytes(&bytes)
    }

    /// Parse the scripts of a `mission.lvl` already in memory. Scripts that
    /// fail to parse are kept as errors and only fail the missions that
    /// run them.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let root = ucfb::Chunk::root(bytes)?;
        let (found, _walk_errors) = swbf_assets::script::scripts(root);
        let mut scripts = HashMap::new();
        let mut broken = HashMap::new();
        let mut missions = Vec::new();
        for sc in &found {
            let key = sc.name.to_ascii_lowercase();
            if key.is_empty() || scripts.contains_key(&key) || broken.contains_key(&key) {
                continue;
            }
            if sc.sublevel.is_some() {
                missions.push(sc.name.clone().into_owned());
            }
            match sc.parse() {
                Ok(chunk) => {
                    scripts.insert(key, Rc::new(chunk));
                }
                Err(e) => {
                    broken.insert(key, e.to_string());
                }
            }
        }
        Ok(MissionLvl { scripts: Rc::new(scripts), broken: Rc::new(broken), missions })
    }

    /// Names of the mission scripts (those inside sub-levels), in file
    /// order, e.g. `tat2g_con`, `tat2c_ctf`, `cor1c_c`.
    pub fn missions(&self) -> &[String] {
        &self.missions
    }

    /// Run a mission script as the engine would and interpret its calls.
    pub fn run(&self, name: &str) -> Result<MissionSetup> {
        let key = name.to_ascii_lowercase();
        if let Some(msg) = self.broken.get(&key) {
            return Err(Error::Script {
                what: name.to_owned(),
                source: VmError::Runtime { message: format!("script does not parse: {msg}"), location: None },
            });
        }
        let chunk = self.scripts.get(&key).cloned().ok_or_else(|| Error::MissingScript(name.to_owned()))?;
        let rec = run::run(name, &chunk, self.scripts.clone(), self.broken.clone())?;
        Ok(interpret(name, rec))
    }
}

/// When a call was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// The mission chunk's main function (and the scripts it loads).
    Main,
    PreInit,
    Init,
    PostLoad,
}

/// A Lua value passed to an engine function, copied out of the VM.
#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    Nil,
    Bool(bool),
    Number(f32),
    Str(String),
    /// Entries in iteration order (bounded in depth and size).
    Table(Vec<(Arg, Arg)>),
    Function,
}

impl Arg {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Arg::Str(s) => Some(s),
            _ => None,
        }
    }

    /// A number, or a string that holds one (the engine converts both).
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Arg::Number(n) => Some(*n),
            Arg::Str(s) => s.trim().parse().ok(),
            _ => None,
        }
    }

    /// An integral number.
    pub fn as_int(&self) -> Option<i32> {
        let n = self.as_f32()?;
        (n.fract() == 0.0 && n.abs() <= 16_777_216.0).then_some(n as i32)
    }

    /// A boolean the way the engine reads flags: `true`/`false`, a number
    /// (non-zero is true) or the strings `"true"`/`"false"`/`"1"`/`"0"`.
    pub fn as_flag(&self) -> Option<bool> {
        match self {
            Arg::Bool(b) => Some(*b),
            Arg::Number(n) => Some(*n != 0.0),
            Arg::Str(s) => match s.to_ascii_lowercase().as_str() {
                "true" | "1" => Some(true),
                "false" | "0" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }

    /// A table field by string key.
    pub fn field(&self, key: &str) -> Option<&Arg> {
        match self {
            Arg::Table(e) => e.iter().find(|(k, _)| k.as_str() == Some(key)).map(|(_, v)| v),
            _ => None,
        }
    }

    /// A table entry by integer key.
    pub fn index(&self, i: i32) -> Option<&Arg> {
        match self {
            Arg::Table(e) => e.iter().find(|(k, _)| k.as_int() == Some(i)).map(|(_, v)| v),
            _ => None,
        }
    }
}

impl fmt::Display for Arg {
    /// A Lua-like literal: `nil`, `true`, `0.25`, `"cp1"`, `{ 1, 2, k = v }`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Arg::Nil => f.write_str("nil"),
            Arg::Bool(b) => write!(f, "{b}"),
            Arg::Number(n) => f.write_str(&lua50::format_number(*n)),
            Arg::Str(s) => write!(f, "{s:?}"),
            Arg::Function => f.write_str("<function>"),
            Arg::Table(entries) => {
                if entries.is_empty() {
                    return f.write_str("{}");
                }
                f.write_str("{ ")?;
                for (i, (k, v)) in entries.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    match k {
                        Arg::Number(n) if *n == (i + 1) as f32 => {}
                        Arg::Str(s) if is_identifier(s) => write!(f, "{s} = ")?,
                        k => write!(f, "[{k}] = ")?,
                    }
                    write!(f, "{v}")?;
                }
                f.write_str(" }")
            }
        }
    }
}

fn is_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

impl Serialize for Arg {
    /// `nil` as null, a table as an array when its keys are `1..n`, as an
    /// object when they are all strings, otherwise as `[key, value]` pairs;
    /// a function as the string `"<function>"`.
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::{SerializeMap, SerializeSeq};
        match self {
            Arg::Nil => s.serialize_none(),
            Arg::Bool(b) => s.serialize_bool(*b),
            Arg::Number(n) => s.serialize_f32(*n),
            Arg::Str(v) => s.serialize_str(v),
            Arg::Function => s.serialize_str("<function>"),
            Arg::Table(entries) => {
                let is_seq = entries.iter().enumerate().all(|(i, (k, _))| *k == Arg::Number((i + 1) as f32));
                if is_seq {
                    let mut seq = s.serialize_seq(Some(entries.len()))?;
                    for (_, v) in entries {
                        seq.serialize_element(v)?;
                    }
                    seq.end()
                } else if entries.iter().all(|(k, _)| matches!(k, Arg::Str(_))) {
                    let mut map = s.serialize_map(Some(entries.len()))?;
                    for (k, v) in entries {
                        map.serialize_entry(k.as_str().unwrap_or_default(), v)?;
                    }
                    map.end()
                } else {
                    let mut seq = s.serialize_seq(Some(entries.len()))?;
                    for (k, v) in entries {
                        seq.serialize_element(&(k, v))?;
                    }
                    seq.end()
                }
            }
        }
    }
}

/// One call from a script to an engine function.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EngineCall {
    pub name: String,
    pub args: Vec<Arg>,
    pub phase: Phase,
    /// What the recorder returned to the script (synthesized, see the
    /// module docs); `None` for no value.
    pub result: Option<Arg>,
}

impl EngineCall {
    fn arg(&self, i: usize) -> &Arg {
        self.args.get(i).unwrap_or(&Arg::Nil)
    }
    fn str(&self, i: usize) -> Option<String> {
        self.arg(i).as_str().map(str::to_owned)
    }
    fn int(&self, i: usize) -> Option<i32> {
        self.arg(i).as_int()
    }
    fn num(&self, i: usize) -> Option<f32> {
        self.arg(i).as_f32()
    }
    /// An object, region or arc name: a string, or a number (some arcs
    /// and objects are given by index or handle).
    fn name(&self, i: usize) -> Option<String> {
        match self.arg(i) {
            Arg::Str(s) => Some(s.clone()),
            Arg::Number(n) => Some(lua50::format_number(*n)),
            _ => None,
        }
    }
}

impl fmt::Display for EngineCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}(", self.name)?;
        for (i, a) in self.args.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            write!(f, "{a}")?;
        }
        f.write_str(")")
    }
}

/// What kind of file a `ReadDataFile` loads, from its folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DataKind {
    /// A map folder (`tat\tat2.lvl`): terrain, world layers, props.
    World,
    /// `side\*.lvl`: unit classes, weapons, vehicles, turrets.
    Side,
    /// `sound\*.lvl`: sound banks.
    Sound,
    /// A file at the root of `_lvl_pc` (`ingame.lvl`).
    Common,
}

/// One `ReadDataFile` call.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DataFile {
    /// The path as the script wrote it, sub-levels after `;` included
    /// (`"sound\\tat.lvl;tat2gcw"`).
    pub arg: String,
    /// The file relative to `_lvl_pc`, lowercase with `/` separators
    /// (`"tat/tat2.lvl"`).
    pub path: String,
    /// `dc:` prefix: the file lives in the add-on folder, not `_lvl_pc`.
    pub addon: bool,
    /// Sub-levels to load from the file (`lvl_` chunks named by FNV-1a
    /// hash), from `;` suffixes then the extra arguments. Empty: the
    /// whole file. For side files these are unit and vehicle classes.
    pub sublevels: Vec<String>,
    pub kind: DataKind,
    pub phase: Phase,
}

impl DataFile {
    /// Parse `ReadDataFile(path, sublevel...)` arguments.
    pub fn parse(arg: &str, extra: &[String], phase: Phase) -> DataFile {
        let (addon, rest) = match arg.get(..3) {
            Some(p) if p.eq_ignore_ascii_case("dc:") => (true, &arg[3..]),
            _ => (false, arg),
        };
        let mut parts = rest.split(';');
        let file = parts.next().unwrap_or_default();
        let path = file.trim().replace('\\', "/").trim_start_matches('/').to_ascii_lowercase();
        let sublevels = parts.map(str::to_owned).chain(extra.iter().cloned()).filter(|s| !s.is_empty()).collect();
        let kind = match path.split_once('/') {
            None => DataKind::Common,
            Some(("side", _)) => DataKind::Side,
            Some(("sound", _)) => DataKind::Sound,
            Some(_) => DataKind::World,
        };
        DataFile { arg: arg.to_owned(), path, addon, sublevels, kind, phase }
    }

    /// Whether `class` is one of the sub-levels (case-insensitive).
    pub fn has_sublevel(&self, class: &str) -> bool {
        self.sublevels.iter().any(|s| s.eq_ignore_ascii_case(class))
    }
}

/// A unit class a team spawns (`AddUnitClass(team, class, min, max)`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UnitClass {
    pub class: String,
    /// Minimum number of this class on the field.
    pub min: i32,
    /// Maximum number on the field (absent: no cap given).
    pub max: Option<i32>,
    /// The `SetupTeams` slot it came from: `soldier`, `assault`,
    /// `engineer`, `sniper`, `officer`, `special`, `pilot`, `marine`.
    pub role: Option<String>,
    /// The side file whose sub-level defines it (`"side/imp.lvl"`).
    pub lvl: Option<String>,
}

/// One team of the battle.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct TeamSetup {
    /// Engine team number: 1 and 2 are the armies, 3+ locals (Jawas, ...).
    pub team: i32,
    /// `SetTeamName` (`"imp"`, `"all"`, `"locals"`).
    pub name: Option<String>,
    /// The `SetupTeams` key of the team (`"imp"`).
    pub side: Option<String>,
    /// `SetTeamIcon` icon texture.
    pub icon: Option<String>,
    /// `SetUnitCount`: AI and player units on the field at once.
    pub unit_count: Option<i32>,
    /// `SetReinforcementCount`: tickets.
    pub reinforcements: Option<i32>,
    pub classes: Vec<UnitClass>,
    /// `SetHeroClass` / `AddHeroClass`.
    pub hero: Option<String>,
    pub hero_lvl: Option<String>,
    /// Teams this team treats as friends (`SetTeamAsFriend(this, other)`).
    pub friends: Vec<i32>,
    /// `SetTeamAsEnemy(this, other)`.
    pub enemies: Vec<i32>,
    /// `SetTeamAggressiveness`.
    pub aggressiveness: Option<f32>,
}

/// One bleed threshold (`objective:AddBleedThreshold(team, posts, rate)`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BleedThreshold {
    pub team: Arg,
    pub threshold: Arg,
    pub rate: Arg,
}

/// A started objective (an `Objective` subclass instance).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ObjectiveSetup {
    /// The global class it was made from (`"ObjectiveConquest"`).
    pub class: Option<String>,
    /// Its scalar fields, own fields over class defaults
    /// (`teamATT`, `teamDEF`, `defaultBleedRate`, `defeatTimerSeconds`,
    /// `multiplayerRules`, `AIGoalWeight`, `timeLimit`, `textATT`, ...).
    pub fields: BTreeMap<String, Arg>,
    /// Command post names (lowercased by `AddCommandPost`), in the order added.
    pub command_posts: Vec<String>,
    pub bleed_thresholds: Vec<BleedThreshold>,
}

impl ObjectiveSetup {
    pub fn field(&self, name: &str) -> Option<&Arg> {
        self.fields.get(name)
    }
}

/// A command post added to an objective.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CommandPostSetup {
    /// The world object name (`"cp1"`).
    pub name: String,
    /// Index into [`MissionSetup::objectives`].
    pub objective: usize,
    /// Other fields given to `CommandPost:New` (rare).
    pub fields: BTreeMap<String, Arg>,
}

/// `AddAIGoal(team, goal, weight, ...)`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AiGoal {
    pub team: Option<i32>,
    /// `"Conquest"`, `"Deathmatch"`, `"Defend"`, `"Destroy"`, ...
    pub goal: String,
    pub weight: Option<f32>,
    /// Further arguments (a target for `Defend`/`Destroy`/`Follow`).
    pub extra: Vec<Arg>,
    pub phase: Phase,
}

/// AI-related settings.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct AiSetup {
    pub goals: Vec<AiGoal>,
    /// `SetDenseEnvironment`: the map is dense (affects AI pathing).
    pub dense_environment: Option<bool>,
    /// Barriers (world `BARR`) disabled for AI pathing at the end of setup
    /// (`DisableBarriers` minus later `EnableBarriers`).
    pub disabled_barriers: Vec<String>,
    /// Planning graph arcs blocked at the end of setup
    /// (`BlockPlanningGraphArcs` minus later `UnblockPlanningGraphArcs`).
    pub blocked_arcs: Vec<String>,
    /// Every other AI-related call, in order (`SetAIDamageThreshold`,
    /// `AISnipeSuitabilityDist`, `SetAIViewMultiplier`, `AICanCaptureCP`,
    /// `SetDefenderSnipeRange`, `EnableAIAutoBalance`, `SetStayInTurrets`, ...).
    pub settings: Vec<EngineCall>,
}

/// `SetAmbientMusic`, `SetVictoryMusic`, `SetDefeatMusic`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MusicCue {
    pub team: Option<i32>,
    /// `ambient`, `victory` or `defeat`.
    pub event: &'static str,
    pub name: String,
    /// For ambient music: the reinforcement fraction it starts at.
    pub threshold: Option<f32>,
}

/// Audio setup.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct AudioSetup {
    /// `(file, segment)` from `OpenAudioStream` and `AudioStreamAppendSegments`.
    pub streams: Vec<(String, String)>,
    pub music: Vec<MusicCue>,
}

/// `SetProperty(object, property, value)`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PropertySet {
    pub object: String,
    pub property: String,
    pub value: Arg,
}

/// Everything a mission script sets up.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MissionSetup {
    /// The mission script name (`"tat2g_con"`).
    pub name: String,
    /// `ReadDataFile` calls in order.
    pub data_files: Vec<DataFile>,
    /// Teams by number.
    pub teams: Vec<TeamSetup>,
    /// `SetAttackingTeam`.
    pub attacking_team: Option<i32>,
    pub objectives: Vec<ObjectiveSetup>,
    pub command_posts: Vec<CommandPostSetup>,
    pub ai: AiSetup,
    /// `SetSpawnDelay(a, b)`.
    pub spawn_delay: Option<(f32, f32)>,
    /// `SetMaxFlyHeight`, `SetMaxPlayerFlyHeight`, `SetMinFlyHeight`.
    pub max_fly_height: Option<f32>,
    pub max_player_fly_height: Option<f32>,
    pub min_fly_height: Option<f32>,
    /// `AddDeathRegion` region names.
    pub death_regions: Vec<String>,
    /// `SetMemoryPoolSize(pool, n)`, last value per pool, in first-call order.
    pub memory_pools: Vec<(String, i32)>,
    /// `AddCameraShot(qw, qx, qy, qz, x, y, z)`: spectator/intro cameras.
    pub camera_shots: Vec<[f32; 7]>,
    pub properties: Vec<PropertySet>,
    pub audio: AudioSetup,
    /// Every engine call, in order.
    pub calls: Vec<EngineCall>,
    /// Lines the scripts printed.
    pub printed: Vec<String>,
    /// Calls whose arguments did not have the expected shape.
    pub warnings: Vec<String>,
}

impl MissionSetup {
    /// The world file: the last map-folder `ReadDataFile`.
    pub fn world(&self) -> Option<&DataFile> {
        self.data_files.iter().rev().find(|d| d.kind == DataKind::World)
    }

    /// The world layers loaded from the world file (`["tat2_con"]`).
    pub fn world_layers(&self) -> &[String] {
        self.world().map(|d| d.sublevels.as_slice()).unwrap_or(&[])
    }

    pub fn team(&self, team: i32) -> Option<&TeamSetup> {
        self.teams.iter().find(|t| t.team == team)
    }

    /// The first started objective of class `ObjectiveConquest`.
    pub fn conquest(&self) -> Option<&ObjectiveSetup> {
        self.objectives.iter().find(|o| o.class.as_deref() == Some("ObjectiveConquest"))
    }

    /// Every call to `name`.
    pub fn calls_to<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a EngineCall> + 'a {
        self.calls.iter().filter(move |c| c.name == name)
    }
}

/// Engine calls that tune the AI, besides goals, barriers and arcs.
const AI_CALLS: &[&str] = &[
    "SetTeamAggressiveness",
    "SetDefenderSnipeRange",
    "SetStayInTurrets",
    "SetAllowBlindJetJumps",
    "SetGroundFlyerMap",
    "AddWalkerType",
    "ClearWalkers",
];

fn is_ai_call(name: &str) -> bool {
    name.contains("AI") || AI_CALLS.contains(&name)
}

/// Turn the recorded run into a [`MissionSetup`].
fn interpret(name: &str, rec: run::Recording) -> MissionSetup {
    let mut s = MissionSetup {
        name: name.to_owned(),
        data_files: Vec::new(),
        teams: Vec::new(),
        attacking_team: None,
        objectives: rec.objectives,
        command_posts: Vec::new(),
        ai: AiSetup::default(),
        spawn_delay: None,
        max_fly_height: None,
        max_player_fly_height: None,
        min_fly_height: None,
        death_regions: Vec::new(),
        memory_pools: Vec::new(),
        camera_shots: Vec::new(),
        properties: Vec::new(),
        audio: AudioSetup::default(),
        calls: Vec::new(),
        printed: rec.printed,
        warnings: Vec::new(),
    };
    let mut teams: BTreeMap<i32, TeamSetup> = BTreeMap::new();
    fn warn(c: &EngineCall, warnings: &mut Vec<String>) {
        warnings.push(format!("unexpected arguments: {c}"));
    }
    // The handle each goal in `s.ai.goals` was returned under.
    let mut goal_handles: Vec<Option<Arg>> = Vec::new();

    for c in &rec.calls {
        match c.name.as_str() {
            "ReadDataFile" => match c.str(0) {
                Some(p) => {
                    let extra: Vec<String> = c.args[1..].iter().filter_map(|a| a.as_str().map(str::to_owned)).collect();
                    s.data_files.push(DataFile::parse(&p, &extra, c.phase));
                }
                None => warn(c, &mut s.warnings),
            },
            "SetTeamName"
            | "SetTeamIcon"
            | "SetUnitCount"
            | "SetReinforcementCount"
            | "SetHeroClass"
            | "SetTeamAggressiveness" => {
                let Some(t) = c.int(0) else {
                    warn(c, &mut s.warnings);
                    continue;
                };
                let team = teams.entry(t).or_insert_with(|| TeamSetup { team: t, ..TeamSetup::default() });
                let ok = match c.name.as_str() {
                    "SetTeamName" => c.str(1).map(|v| team.name = Some(v)),
                    "SetTeamIcon" => c.str(1).map(|v| team.icon = Some(v)),
                    "SetUnitCount" => c.int(1).map(|v| team.unit_count = Some(v)),
                    "SetReinforcementCount" => c.int(1).map(|v| team.reinforcements = Some(v)),
                    "SetHeroClass" => c.str(1).map(|v| team.hero = Some(v)),
                    _ => c.num(1).map(|v| team.aggressiveness = Some(v)),
                };
                if ok.is_none() {
                    warn(c, &mut s.warnings);
                }
                if c.name == "SetTeamAggressiveness" {
                    s.ai.settings.push(c.clone());
                }
            }
            "AddUnitClass" => match (c.int(0), c.str(1)) {
                (Some(t), Some(class)) => {
                    let team = teams.entry(t).or_insert_with(|| TeamSetup { team: t, ..TeamSetup::default() });
                    let min = c.int(2).unwrap_or(0);
                    let max = c.int(3);
                    team.classes.push(UnitClass { class, min, max, role: None, lvl: None });
                }
                _ => warn(c, &mut s.warnings),
            },
            "SetTeamAsFriend" | "SetTeamAsEnemy" => match (c.int(0), c.int(1)) {
                (Some(a), Some(b)) => {
                    let team = teams.entry(a).or_insert_with(|| TeamSetup { team: a, ..TeamSetup::default() });
                    let list = if c.name == "SetTeamAsFriend" { &mut team.friends } else { &mut team.enemies };
                    if !list.contains(&b) {
                        list.push(b);
                    }
                }
                _ => warn(c, &mut s.warnings),
            },
            "SetAttackingTeam" => match c.int(0) {
                Some(t) => s.attacking_team = Some(t),
                None => warn(c, &mut s.warnings),
            },
            "AddAIGoal" => match c.str(1) {
                Some(goal) => {
                    s.ai.goals.push(AiGoal {
                        team: c.int(0),
                        goal,
                        weight: c.num(2),
                        extra: c.args.iter().skip(3).cloned().collect(),
                        phase: c.phase,
                    });
                    goal_handles.push(c.result.clone());
                }
                None => warn(c, &mut s.warnings),
            },
            "ClearAIGoals" | "DeleteAIGoal" => {
                let keep: Vec<bool> = if c.name == "ClearAIGoals" {
                    let team = c.int(0);
                    s.ai.goals.iter().map(|g| team.is_some() && g.team != team).collect()
                } else {
                    goal_handles.iter().map(|h| h.as_ref() != Some(c.arg(0))).collect()
                };
                let mut k = keep.iter();
                s.ai.goals.retain(|_| *k.next().unwrap_or(&true));
                let mut k = keep.iter();
                goal_handles.retain(|_| *k.next().unwrap_or(&true));
                s.ai.settings.push(c.clone());
            }
            "SetDenseEnvironment" => match c.arg(0).as_flag() {
                Some(b) => s.ai.dense_environment = Some(b),
                None => warn(c, &mut s.warnings),
            },
            "DisableBarriers" | "EnableBarriers" => match c.name(0) {
                Some(b) => {
                    s.ai.disabled_barriers.retain(|x| *x != b);
                    if c.name == "DisableBarriers" {
                        s.ai.disabled_barriers.push(b);
                    }
                }
                None => warn(c, &mut s.warnings),
            },
            "BlockPlanningGraphArcs" | "UnblockPlanningGraphArcs" => match c.name(0) {
                Some(b) => {
                    s.ai.blocked_arcs.retain(|x| *x != b);
                    if c.name == "BlockPlanningGraphArcs" {
                        s.ai.blocked_arcs.push(b);
                    }
                }
                None => warn(c, &mut s.warnings),
            },
            "SetSpawnDelay" => match (c.num(0), c.num(1)) {
                (Some(a), Some(b)) => s.spawn_delay = Some((a, b)),
                _ => warn(c, &mut s.warnings),
            },
            "SetMaxFlyHeight" => s.max_fly_height = c.num(0),
            "SetMaxPlayerFlyHeight" => s.max_player_fly_height = c.num(0),
            "SetMinFlyHeight" => s.min_fly_height = c.num(0),
            "AddDeathRegion" => match c.name(0) {
                Some(r) => s.death_regions.push(r),
                None => warn(c, &mut s.warnings),
            },
            "SetMemoryPoolSize" => match (c.str(0), c.int(1)) {
                (Some(pool), Some(n)) => match s.memory_pools.iter_mut().find(|(p, _)| *p == pool) {
                    Some(e) => e.1 = n,
                    None => s.memory_pools.push((pool, n)),
                },
                _ => warn(c, &mut s.warnings),
            },
            "AddCameraShot" => {
                let v: Vec<f32> = c.args.iter().filter_map(Arg::as_f32).collect();
                match <[f32; 7]>::try_from(v.as_slice()) {
                    Ok(shot) if c.args.len() == 7 => s.camera_shots.push(shot),
                    _ => warn(c, &mut s.warnings),
                }
            }
            "SetProperty" => match (c.name(0), c.str(1)) {
                (Some(object), Some(property)) => {
                    s.properties.push(PropertySet { object, property, value: c.arg(2).clone() })
                }
                _ => warn(c, &mut s.warnings),
            },
            "OpenAudioStream" | "AudioStreamAppendSegments" => match (c.str(0), c.str(1)) {
                (Some(file), Some(seg)) => s.audio.streams.push((file, seg)),
                _ => warn(c, &mut s.warnings),
            },
            "SetAmbientMusic" => match c.str(2) {
                Some(name) => {
                    s.audio.music.push(MusicCue { team: c.int(0), event: "ambient", name, threshold: c.num(1) })
                }
                None => warn(c, &mut s.warnings),
            },
            "SetVictoryMusic" | "SetDefeatMusic" => match c.str(1) {
                Some(name) => s.audio.music.push(MusicCue {
                    team: c.int(0),
                    event: if c.name == "SetVictoryMusic" { "victory" } else { "defeat" },
                    name,
                    threshold: None,
                }),
                None => warn(c, &mut s.warnings),
            },
            n if is_ai_call(n) => s.ai.settings.push(c.clone()),
            _ => {}
        }
    }
    // `AddHeroClass(class)` (from SetupTeams' `hero` slot) names no team;
    // the side file it comes from tells which team owns it.
    for c in rec.calls.iter().filter(|c| c.name == "AddHeroClass") {
        if let Some(class) = c.str(0) {
            let owner =
                teams.values_mut().find(|t| t.hero.is_none() && t.classes.iter().any(|u| same_side(&u.class, &class)));
            match owner {
                Some(t) => t.hero = Some(class),
                None => s.warnings.push(format!("no team for {c}")),
            }
        }
    }

    // Roles and side keys from the SetupTeams tables.
    for arg in &rec.setup_teams {
        let Arg::Table(sides) = arg else { continue };
        for (key, side) in sides {
            let (Some(key), Some(t)) = (key.as_str(), side.field("team").and_then(Arg::as_int)) else { continue };
            let Some(team) = teams.get_mut(&t) else { continue };
            team.side = Some(key.to_owned());
            let Arg::Table(slots) = side else { continue };
            for (slot, entry) in slots {
                let (Some(role), Some(class)) = (slot.as_str(), entry.index(1).and_then(Arg::as_str)) else {
                    continue;
                };
                for u in team.classes.iter_mut().filter(|u| u.class.eq_ignore_ascii_case(class)) {
                    u.role.get_or_insert_with(|| role.to_owned());
                }
            }
        }
    }

    // Which side file defines each class.
    let lvl_of = |class: &str| {
        s.data_files.iter().rev().find(|d| d.kind == DataKind::Side && d.has_sublevel(class)).map(|d| d.path.clone())
    };
    for team in teams.values_mut() {
        for u in &mut team.classes {
            u.lvl = lvl_of(&u.class);
        }
        team.hero_lvl = team.hero.as_deref().and_then(lvl_of);
    }
    s.teams = teams.into_values().collect();

    // Command posts of the started objectives.
    for (i, o) in s.objectives.iter().enumerate() {
        for name in &o.command_posts {
            let fields = rec.command_post_fields.get(&(i, name.clone())).cloned().unwrap_or_default();
            s.command_posts.push(CommandPostSetup { name: name.clone(), objective: i, fields });
        }
    }
    s.calls = rec.calls;
    s
}

/// Whether two class names share their side prefix (`imp_` in
/// `imp_inf_rifleman` and `imp_hero_bobafett`).
fn same_side(a: &str, b: &str) -> bool {
    match (a.split_once('_'), b.split_once('_')) {
        (Some((x, _)), Some((y, _))) => x.eq_ignore_ascii_case(y),
        _ => false,
    }
}

#[cfg(test)]
mod tests;
