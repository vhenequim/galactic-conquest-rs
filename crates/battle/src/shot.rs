//! Verification runs: a warm-up with the simulation paused (so render
//! pipelines compile before anything happens), screenshots asked for by
//! the script, a clean exit once they are on disk, and the frame-rate
//! benchmark ([`Bench`]).

use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk};

use crate::camera::{CameraView, WorldCamera};
use crate::effects::{EffectAssets, Prewarm, spawn_prewarm};
use crate::game::MatchRes;
use crate::player::{ScriptState, ShotRequests};

/// Frames to wait for screenshots after `quit` before giving up.
const GIVE_UP_FRAMES: u32 = 600;

/// Frames left with the simulation paused, and the least wall-clock time
/// to wait (a map's many pipelines compile in the background).
#[derive(Resource, Debug, Clone, Copy)]
pub struct Warmup {
    pub frames: u32,
    pub prewarmed: bool,
    pub min_seconds: f32,
    pub started: Option<std::time::Instant>,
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
    camera: Query<&Transform, With<WorldCamera>>,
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
        && let Ok(cam) = camera.single()
    {
        spawn_prewarm(&mut commands, &a, cam.translation, cam.rotation * Vec3::NEG_Z);
        warm.prewarmed = true;
    }
    let started = *warm.started.get_or_insert_with(std::time::Instant::now);
    let waited = started.elapsed().as_secs_f32() >= warm.min_seconds;
    if warm.frames > 1 || waited {
        warm.frames -= 1;
    }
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

/// A timed run in real time (`battle --bench SECONDS`): the player (or the
/// free camera, without one) turns slowly on the spot while frames are
/// counted, then the frame rates are printed and the app exits.
#[derive(Resource, Debug, Clone, Default)]
pub struct Bench {
    pub seconds: f32,
    /// Seconds before counting starts (pipelines compile).
    pub settle: f32,
    pub started: Option<std::time::Instant>,
    pub counting: Option<std::time::Instant>,
    pub frame_times: Vec<f32>,
    /// Most soldiers alive at once during the run.
    pub alive: usize,
}

/// What a benchmark measured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BenchResult {
    pub frames: usize,
    pub seconds: f32,
    pub mean_fps: f32,
    /// The frame rate of the slowest 1% of frames.
    pub low_fps: f32,
    pub worst_ms: f32,
    /// When the worst frame ended, seconds after counting started.
    pub worst_at: f32,
}

/// Frame rates from frame times (seconds).
pub fn bench_result(frame_times: &[f32]) -> Option<BenchResult> {
    if frame_times.is_empty() {
        return None;
    }
    let seconds: f32 = frame_times.iter().sum();
    let worst = (0..frame_times.len()).max_by(|&a, &b| frame_times[a].total_cmp(&frame_times[b])).unwrap_or(0);
    let mut sorted = frame_times.to_vec();
    sorted.sort_by(|a, b| b.total_cmp(a));
    let n = (sorted.len() / 100).max(1);
    let slow: f32 = sorted[..n].iter().sum::<f32>() / n as f32;
    Some(BenchResult {
        frames: frame_times.len(),
        seconds,
        mean_fps: frame_times.len() as f32 / seconds.max(1e-6),
        low_fps: 1.0 / slow.max(1e-6),
        worst_ms: sorted[0] * 1000.0,
        worst_at: frame_times[..=worst].iter().sum(),
    })
}

/// Counts frames, turns the view, and exits with the result (with the
/// GPU, present mode and soldiers on the field, since a laptop's power
/// state changes the numbers).
#[allow(clippy::too_many_arguments)]
pub fn run_bench(
    time: Res<Time<Real>>,
    adapter: Option<Res<bevy::render::renderer::RenderAdapterInfo>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut bench: ResMut<Bench>,
    mut game: ResMut<MatchRes>,
    mut view: ResMut<CameraView>,
    mut exit: MessageWriter<AppExit>,
) {
    let now = std::time::Instant::now();
    let started = *bench.started.get_or_insert(now);
    let turn = Vec2::new(30.0 * time.delta_secs(), 0.0);
    match game.0.human().filter(|&me| game.0.soldier(me).is_some_and(|s| s.is_alive())) {
        Some(me) => game.0.look(me, turn),
        None => view.free.turn(turn),
    }
    let alive = game.0.soldiers().iter().filter(|s| s.is_alive()).count();
    bench.alive = bench.alive.max(alive);
    if bench.counting.is_none() {
        if started.elapsed().as_secs_f32() >= bench.settle {
            bench.counting = Some(now);
        }
        return;
    }
    let dt = time.delta_secs();
    bench.frame_times.push(dt);
    if bench.counting.is_some_and(|c| c.elapsed().as_secs_f32() >= bench.seconds)
        && let Some(r) = bench_result(&bench.frame_times)
    {
        let gpu = adapter.map_or_else(|| "unknown GPU".into(), |a| format!("{} ({:?})", a.name, a.backend));
        let present = windows.single().map_or_else(|_| "unknown".into(), |w| format!("{:?}", w.present_mode));
        let size = windows.single().map_or_else(|_| "?".into(), |w| format!("{}x{}", w.width(), w.height()));
        println!(
            "bench: {} frames in {:.1} s: mean {:.0} fps, 1% low {:.0} fps, worst frame {:.1} ms at {:.1} s; \
             {} soldiers alive (most), {size}; {gpu}, present mode {present}",
            r.frames, r.seconds, r.mean_fps, r.low_fps, r.worst_ms, r.worst_at, bench.alive
        );
        exit.write(AppExit::Success);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bench_rates() {
        let mut t = vec![0.01f32; 99];
        t.push(0.05);
        let r = bench_result(&t).unwrap();
        assert_eq!(r.frames, 100);
        assert!((r.seconds - 1.04).abs() < 1e-4);
        assert!((r.low_fps - 20.0).abs() < 1e-3 && (r.worst_ms - 50.0).abs() < 1e-3);
        assert!((r.worst_at - 1.04).abs() < 1e-4);
        assert!(bench_result(&[]).is_none());
    }
}
