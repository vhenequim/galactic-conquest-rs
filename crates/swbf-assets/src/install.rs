//! Locating the player's Battlefront II install.

use std::path::{Path, PathBuf};

/// Environment variable that overrides install discovery.
pub const ENV_VAR: &str = "SWBF2_DIR";

const STEAM_DEFAULT: &str =
    r"C:\Program Files (x86)\Steam\steamapps\common\Star Wars Battlefront II Classic";

/// The install root (the folder that holds `GameData`), from `SWBF2_DIR` or
/// the default Steam location.
pub fn find() -> Option<PathBuf> {
    let candidates = std::env::var_os(ENV_VAR).map(PathBuf::from).into_iter().chain([PathBuf::from(STEAM_DEFAULT)]);
    candidates.into_iter().find(|p| lvl_dir(p).is_dir())
}

/// `GameData/data/_lvl_pc` under an install root.
pub fn lvl_dir(root: &Path) -> PathBuf {
    root.join("GameData").join("data").join("_lvl_pc")
}
