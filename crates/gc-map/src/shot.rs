//! Verification mode: render the map for a number of frames, save a
//! screenshot and exit (`gc-map --screenshot out.png`).

use std::path::PathBuf;

use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk};

use crate::camera::OrbitCamera;
use crate::game::Play;
use crate::layout::MapLayout;
use crate::scene::Rulebook;

static EMPTY: MapLayout = MapLayout { nodes: std::collections::BTreeMap::new(), center: Vec3::ZERO, extent: 1.0 };

/// Frames to wait for the screenshot after giving up on it.
const GIVE_UP_FRAMES: u32 = 600;

/// What to capture and when.
#[derive(Resource, Debug, Clone)]
pub struct ShotPlan {
    pub path: PathBuf,
    /// Frames rendered with the map in place before the capture.
    pub frames: u32,
    /// Node to focus the camera on.
    pub focus: Option<String>,
    counter: u32,
    prepared: bool,
}

impl ShotPlan {
    pub fn new(path: PathBuf, frames: u32, focus: Option<String>) -> Self {
        ShotPlan { path, frames: frames.max(1), focus, counter: 0, prepared: false }
    }
}

/// Counts frames once the map is built (the game's, or the new game
/// screen's backdrop), places the camera, captures, exits.
pub fn take_screenshot(
    mut commands: Commands,
    mut plan: ResMut<ShotPlan>,
    play: Option<ResMut<Play>>,
    map: Option<Res<MapLayout>>,
    rules: Res<Rulebook>,
    mut cameras: Query<&mut OrbitCamera>,
    mut exit: MessageWriter<AppExit>,
) {
    // Without rules there is no map to wait for: the screen shows the error.
    let Some(map) = map.as_deref().or(rules.0.is_err().then_some(&EMPTY)) else { return };
    if !plan.prepared {
        plan.prepared = true;
        for mut orbit in &mut cameras {
            orbit.idle_spin = false;
            if let Some(node) = &plan.focus
                && !orbit.focus_now(map, node)
            {
                error!("--focus {node}: no such node on this map");
                exit.write(AppExit::error());
            }
        }
        if let (Some(node), Some(mut play)) = (&plan.focus, play) {
            // A focused planet is also selected, so its panel shows.
            play.selected_node = Some(node.clone());
        }
    }
    plan.counter += 1;
    if plan.counter == plan.frames {
        let path = plan.path.clone();
        info!("saving screenshot to {}", path.display());
        commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path)).observe(
            |_: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
                exit.write(AppExit::Success);
            },
        );
    } else if plan.counter > plan.frames + GIVE_UP_FRAMES {
        error!("the screenshot was not captured; giving up");
        exit.write(AppExit::error());
    }
}
