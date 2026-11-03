//! A top-down picture of the navigation data (cells, components, corridor
//! graph, cover points, barriers) for `battle-lab nav-image`. The nav
//! module draws it; the skeleton has no picture yet.

use std::path::Path;

use battle_scene::BattleScene;

use crate::{NavError, NavMesh};

/// Writes the picture to `out` (PNG).
pub fn nav_image(_scene: &BattleScene, _nav: &NavMesh, out: &Path) -> Result<(), NavError> {
    Err(NavError::NotAvailable(format!("no navigation picture yet (would write {})", out.display())))
}
