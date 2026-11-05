//! The test arena (`--arena`, no game files needed): battle-scene's
//! synthetic 64 x 64 m map ([`battle_scene::test_arena`]: a crate, a large
//! block, a long wall, a platform with a ramp, invisible boundary walls,
//! two command posts), played as an 8 v 8 match with capsule mannequins.
//! It is the map the lab's `--arena` runs, so a seed plays the same here.
//!
//! The ground gets a grid texture: a line every metre and a stronger one
//! every 8 m.

use bevy::light::GlobalAmbientLight;
use bevy::prelude::*;

use crate::era::EraPick;
use crate::level::MapData;

/// Pixels of the grid texture's side; it covers one 8 m terrain tile.
const GRID_PIXELS: usize = 256;
/// Metres covered by one repeat of the grid texture.
const GRID_TILE: f32 = 8.0;

/// The arena's sky and ambient light (the map is drawn by
/// [`crate::level::MapPlugin`] like any other).
pub struct ArenaPlugin;

impl Plugin for ArenaPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(ClearColor(Color::srgb(0.55, 0.68, 0.86)))
            .insert_resource(GlobalAmbientLight { brightness: 250.0, ..default() });
    }
}

/// The arena as a map: the synthetic scene with the grid on its ground.
pub fn data() -> MapData {
    with_grid(battle_scene::test_arena())
}

/// The arena for an era pick: the Clone Wars arena (`rep` against `cis`,
/// [`battle_scene::test_arena_cw`]) in the era that fits it (`--arena
/// --era cw`), else the GCW arena with no era, as before eras.
pub fn data_for(pick: &EraPick) -> MapData {
    match pick {
        EraPick::Era(e) if e.fits(&battle_scene::test_arena_cw()) => {
            with_grid(battle_scene::test_arena_cw()).with_era(Some(e.clone()))
        }
        _ => data(),
    }
}

/// A synthetic scene as a map, the grid on its ground.
fn with_grid(mut scene: battle_scene::BattleScene) -> MapData {
    if let Some(t) = scene.render.terrain.as_mut()
        && let Some(layer) = t.layers.first_mut()
    {
        layer.texture = Some("arena_grid".into());
        layer.scale = GRID_TILE;
        scene.render.textures.insert("arena_grid".into(), grid_texture());
    }
    MapData::synthetic(scene)
}

/// The ground texture: sand with a line every metre and a stronger one
/// every 8 m (the tile's edge).
pub fn grid_texture() -> battle_scene::Texture {
    let n = GRID_PIXELS;
    let px_per_m = n as f32 / GRID_TILE;
    let mut rgba = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let on = |v: usize, every: f32, width: f32| {
                let m = (v as f32 + 0.5) % every;
                m < width || m > every - width
            };
            let major = x < 2 || y < 2 || x >= n - 1 || y >= n - 1;
            let minor = on(x, px_per_m, 0.75) || on(y, px_per_m, 0.75);
            let noise = (((x * 7919 + y * 104_729) % 13) as f32 - 6.0) * 0.6;
            let (r, g, b) = if major {
                (120.0, 108.0, 92.0)
            } else if minor {
                (150.0, 138.0, 118.0)
            } else {
                (178.0 + noise, 164.0 + noise, 140.0 + noise)
            };
            let i = (y * n + x) * 4;
            rgba[i..i + 4].copy_from_slice(&[r as u8, g as u8, b as u8, 255]);
        }
    }
    battle_scene::Texture { width: n as u32, height: n as u32, rgba }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arena_is_the_synthetic_map_with_a_grid() {
        let d = data();
        assert_eq!(d.scene.command_posts.len(), 2);
        assert_eq!(d.scene.teams.len(), 2);
        let t = d.scene.render.terrain.as_ref().expect("terrain");
        assert_eq!(t.layers[0].texture.as_deref(), Some("arena_grid"));
        let g = &d.scene.render.textures["arena_grid"];
        assert_eq!(g.rgba.len(), (g.width * g.height * 4) as usize);
        assert!(d.class_assets.is_empty() && d.era.is_none(), "mannequins: no soldier assets, no era");
        assert!(data_for(&EraPick::None).era.is_none());
        let cw = data_for(&EraPick::Era(battle_sim::Era::clone_wars()));
        assert_eq!(cw.scene.mission, "test_arena_cw");
        assert_eq!(cw.era.map(|e| e.player_side), Some("rep".into()));
        assert_eq!(data_for(&EraPick::Era(battle_sim::Era::galactic_civil_war())).scene.mission, d.scene.mission);
    }
}
