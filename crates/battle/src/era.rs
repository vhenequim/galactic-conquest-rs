//! Eras in the app (`docs/design/clone-wars.md` 9): `battle --era cw|gcw`
//! loads `assets/eras/<name>.ron`, a [`battle_sim::Era`]: the mission, the
//! side you play, each side's roster, squads and bolt colours, and how
//! hitboxes are fitted. The Clone Wars (`cw`) are the default; the
//! Galactic Civil War (`gcw`) is the game before them.
//!
//! The lab and `gctool` use the same eras built into `battle-sim`
//! ([`battle_sim::Era::named`]), so a lab run needs no file; a test keeps
//! the files equal to the built-ins.
//!
//! How a run picks its era ([`choose`]): `--era` names one; `--mission`
//! without `--era` takes the era made for that mission (`tat2c_con` is the
//! Clone Wars, `tat2g_con` the GCW), else the era whose sides the mission
//! has, else none (today's code path, [`battle_sim::MatchSetup::from_scene`]).
//! `--arena` without `--era` is the GCW test arena with no era, as before;
//! `--arena --era cw` is the Clone Wars arena.

use std::path::{Path, PathBuf};

use battle_scene::BattleScene;
use battle_sim::Era;
use battle_sim::setup::{BoltColours, HitboxFit};

/// The era `battle` plays when nothing else says.
pub const DEFAULT: &str = "cw";

/// The era files shipped in `assets/eras`.
pub const SHIPPED: [&str; 3] = ["cw", "gcw", "cw_s3"];

/// Why an era file could not be used.
#[derive(Debug, thiserror::Error)]
pub enum EraError {
    #[error("unknown era {0:?} (cw, gcw or cw_s3)")]
    Unknown(String),
    #[error("cannot read {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{path}: {message}")]
    Parse { path: PathBuf, message: String },
}

/// The folder of the era files, next to this crate's sources.
pub fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("eras")
}

/// The file of era `name` (`cw`): `assets/eras/cw.ron`.
pub fn path(name: &str) -> PathBuf {
    dir().join(format!("{}.ron", name.trim().to_ascii_lowercase()))
}

/// Parses an era file's text.
pub fn from_ron(text: &str, path: &Path) -> Result<Era, EraError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    ron::from_str::<Era>(text).map_err(|e| EraError::Parse { path: path.to_path_buf(), message: e.to_string() })
}

/// Loads era `name` (`cw` or `gcw`, any case) from its file.
pub fn load(name: &str) -> Result<Era, EraError> {
    let key = name.trim().to_ascii_lowercase();
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(EraError::Unknown(name.to_owned()));
    }
    let path = path(&key);
    if !path.is_file() {
        return Err(EraError::Unknown(name.to_owned()));
    }
    let text = std::fs::read_to_string(&path).map_err(|source| EraError::Io { path: path.clone(), source })?;
    from_ron(&text, &path)
}

/// Every shipped era that loads, in [`SHIPPED`] order.
pub fn shipped() -> Vec<Era> {
    SHIPPED.iter().filter_map(|n| load(n).map_err(|e| bevy::log::warn!("{e}")).ok()).collect()
}

/// The shipped era made for `mission` (case-insensitive).
pub fn for_mission(mission: &str) -> Option<Era> {
    shipped().into_iter().find(|e| e.mission.eq_ignore_ascii_case(mission))
}

/// The first shipped era whose sides are the scene's two teams.
pub fn fitting(scene: &BattleScene) -> Option<Era> {
    shipped().into_iter().find(|e| e.fits(scene))
}

/// True when the era colours bolts by the shooter's ordnance (the Clone
/// Wars) rather than by team: any side asks for it.
pub fn ordnance_bolts(era: Option<&Era>) -> bool {
    era.is_some_and(|e| e.sides.values().any(|s| s.bolts == BoltColours::Ordnance))
}

/// True when the era fits hitboxes to each class's own model.
pub fn model_hitboxes(era: Option<&Era>) -> bool {
    era.is_some_and(|e| e.hitboxes == HitboxFit::Model)
}

/// How a run picks its era.
#[derive(Debug, Clone, PartialEq)]
pub enum EraPick {
    /// This era (`--era`, or the default).
    Era(Era),
    /// The mission's own era: the one made for it, else the one whose
    /// sides it has, else none.
    FromMission,
    /// No era: today's code path (the GCW test arena).
    None,
}

impl EraPick {
    /// The era to load `mission` with, before the scene is loaded: what
    /// decides its extra classes. `None` for a mission no era is made for
    /// (the scene decides after loading, [`EraPick::settle`]).
    pub fn before_load(&self, mission: &str) -> Option<Era> {
        match self {
            EraPick::Era(e) => Some(e.clone()),
            EraPick::FromMission => for_mission(mission),
            EraPick::None => None,
        }
    }

    /// The era a loaded scene plays: the picked one when its sides are the
    /// scene's (a named era that does not fit falls back to the mission's,
    /// with a warning), for [`EraPick::FromMission`] the era made for the
    /// mission or the first that fits, else none.
    pub fn settle(&self, scene: &BattleScene) -> Option<Era> {
        let own = || for_mission(&scene.mission).filter(|e| e.fits(scene)).or_else(|| fitting(scene));
        match self {
            EraPick::Era(e) if e.fits(scene) => Some(e.clone()),
            EraPick::Era(e) => {
                bevy::log::warn!("era {} does not fit {} (sides {:?})", e.name, scene.mission, e.sides.keys());
                own()
            }
            EraPick::FromMission => own(),
            EraPick::None => None,
        }
    }
}

/// What the command line asks for (`--era`, `--mission`, `--arena`): the
/// mission to load (`None`: the test arena) and how its era is picked.
pub fn choose(era: Option<&str>, mission: Option<&str>, arena: bool) -> Result<(Option<String>, EraPick), EraError> {
    let named = era.map(load).transpose()?;
    Ok(match (named, mission, arena) {
        // The arena: no era unless one is named that fits the CW arena.
        (Some(e), _, true) if e.fits(&battle_scene::test_arena_cw()) => (None, EraPick::Era(e)),
        (_, _, true) => (None, EraPick::None),
        (Some(e), Some(m), false) => (Some(m.to_owned()), EraPick::Era(e)),
        (None, Some(m), false) => (Some(m.to_owned()), EraPick::FromMission),
        (Some(e), None, false) => (Some(e.mission.clone()), EraPick::Era(e)),
        (None, None, false) => {
            let e = load(DEFAULT)?;
            (Some(e.mission.clone()), EraPick::Era(e))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The files are what the lab plays: `Era::named`'s built-ins.
    #[test]
    fn the_era_files_equal_the_built_ins() {
        for name in SHIPPED {
            let file = load(name).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(Some(file), Era::named(name), "assets/eras/{name}.ron and Era::named({name:?}) differ");
        }
        assert_eq!(load("CW").unwrap().name, "Clone Wars");
        assert!(matches!(load("ww2"), Err(EraError::Unknown(_))));
        assert!(matches!(load("../tuning"), Err(EraError::Unknown(_))));
        assert!(matches!(from_ron("(name: ", Path::new("x")), Err(EraError::Parse { .. })));
    }

    #[test]
    fn eras_by_mission_and_by_sides() {
        assert_eq!(for_mission("TAT2C_CON").map(|e| e.player_side), Some("rep".into()));
        assert_eq!(for_mission("tat2g_con").map(|e| e.player_side), Some("imp".into()));
        assert_eq!(for_mission("kas2c_con"), None);
        assert_eq!(fitting(&battle_scene::test_arena()).map(|e| e.name), Some("Galactic Civil War".into()));
        assert_eq!(fitting(&battle_scene::test_arena_cw()).map(|e| e.name), Some("Clone Wars".into()));
        // A mission made for no era takes the one its sides fit.
        let mut scene = battle_scene::test_arena_cw();
        scene.mission = "kas2c_con".into();
        assert_eq!(EraPick::FromMission.settle(&scene).map(|e| e.mission), Some("tat2c_con".into()));
        assert_eq!(EraPick::None.settle(&scene), None);
        // A named era that does not fit falls back to the scene's own.
        let gcw = load("gcw").unwrap();
        assert_eq!(EraPick::Era(gcw).settle(&scene).map(|e| e.player_side), Some("rep".into()));
        assert!(ordnance_bolts(Era::named("cw").as_ref()) && !ordnance_bolts(Era::named("gcw").as_ref()));
        assert!(model_hitboxes(Era::named("cw").as_ref()) && !model_hitboxes(None));
    }

    #[test]
    fn the_command_line_picks_the_era() {
        let cw = load("cw").unwrap();
        let gcw = load("gcw").unwrap();
        // Nothing said: the Clone Wars on tat2c_con.
        assert_eq!(choose(None, None, false).unwrap(), (Some("tat2c_con".into()), EraPick::Era(cw.clone())));
        // --era gcw: its own mission.
        assert_eq!(choose(Some("gcw"), None, false).unwrap(), (Some("tat2g_con".into()), EraPick::Era(gcw.clone())));
        // --mission wins; without --era the mission's era decides.
        assert_eq!(choose(None, Some("tat2g_con"), false).unwrap(), (Some("tat2g_con".into()), EraPick::FromMission));
        assert_eq!(EraPick::FromMission.before_load("tat2g_con"), Some(gcw.clone()));
        assert_eq!(EraPick::FromMission.before_load("tat2c_con"), Some(cw.clone()));
        assert_eq!(choose(Some("cw"), Some("tat2c_con"), false).unwrap().1, EraPick::Era(cw.clone()));
        // The arena: no era unless the Clone Wars are named.
        assert_eq!(choose(None, None, true).unwrap(), (None, EraPick::None));
        assert_eq!(choose(Some("gcw"), None, true).unwrap(), (None, EraPick::None));
        assert_eq!(choose(Some("cw"), None, true).unwrap(), (None, EraPick::Era(cw)));
        assert!(choose(Some("nope"), None, false).is_err());
    }
}
