//! Verification runs: a warm-up with the simulation paused (so render
//! pipelines compile before anything happens), screenshots asked for by
//! the script, and a clean exit once they are on disk.

use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk};

use crate::effects::{EffectAssets, Prewarm, spawn_prewarm};
use crate::player::{PlayerSpawn, ScriptState, ShotRequests};

/// Frames to wait for screenshots after `quit` before giving up.
const GIVE_UP_FRAMES: u32 = 600;

/// Frames left with the simulation paused.
#[derive(Resource, Debug, Clone, Copy)]
pub struct Warmup {
    pub frames: u32,
    pub prewarmed: bool,
}

/// Screenshots being written.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct Captures {
    pub pending: u32,
    pub saved: u32,
}

/// Holds the simulation still for the warm-up and shows one of every
/// effect meanwhile.
pub fn warm_up(
    mut commands: Commands,
    mut warm: ResMut<Warmup>,
    mut virt: ResMut<Time<Virtual>>,
    assets: Option<Res<EffectAssets>>,
    spawn: Res<PlayerSpawn>,
    prewarm: Query<Entity, With<Prewarm>>,
) {
    if warm.frames == 0 {
        return;
    }
    if !virt.is_paused() {
        virt.pause();
    }
    if !warm.prewarmed
        && let Some(a) = assets
    {
        let yaw = spawn.yaw.to_radians();
        let forward = Vec3::new(-yaw.sin(), 0.0, -yaw.cos());
        spawn_prewarm(&mut commands, &a, spawn.feet + Vec3::Y * 1.8, forward);
        warm.prewarmed = true;
    }
    warm.frames -= 1;
    if warm.frames == 0 {
        virt.unpause();
        for e in &prewarm {
            commands.entity(e).despawn();
        }
    }
}

/// Starts every screenshot the script asked for.
pub fn take_screenshots(mut commands: Commands, mut requests: ResMut<ShotRequests>, mut caps: ResMut<Captures>) {
    for path in requests.0.drain(..) {
        if let Some(dir) = path.parent()
            && !dir.as_os_str().is_empty()
            && let Err(e) = std::fs::create_dir_all(dir)
        {
            error!("cannot create {}: {e}", dir.display());
            continue;
        }
        info!("saving screenshot to {}", path.display());
        caps.pending += 1;
        commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path)).observe(
            |_: On<ScreenshotCaptured>, mut caps: ResMut<Captures>| {
                caps.pending = caps.pending.saturating_sub(1);
                caps.saved += 1;
            },
        );
    }
}

/// Exits once the script said `quit` and every screenshot is saved.
pub fn quit_when_done(
    state: Option<Res<ScriptState>>,
    caps: Res<Captures>,
    requests: Res<ShotRequests>,
    mut exit: MessageWriter<AppExit>,
    mut waited: Local<u32>,
) {
    let Some(state) = state else { return };
    if !state.quit {
        return;
    }
    *waited += 1;
    if caps.pending == 0 && requests.0.is_empty() && *waited > 2 {
        info!("script done, {} screenshot(s) saved", caps.saved);
        exit.write(AppExit::Success);
    } else if *waited > GIVE_UP_FRAMES {
        error!("{} screenshot(s) were not captured; giving up", caps.pending);
        exit.write(AppExit::error());
    }
}
