//! The first-person viewmodel: the `humanfp` arms skeleton, its clips, and
//! an animator for them.
//!
//! The first-person arms model (`FirstPerson`, e.g. `imp_1st_stormtrooper`
//! in `fpm/imp/impstrp.lvl`) is rigid segments hanging from the 8 joints of
//! the `humanfp` skeleton (`dummyroot`, `bone_shoulders`, both forearms and
//! wrists, `hp_weapons`, `hp_camera`); [`crate::SkinnedModel`] gives each
//! vertex its segment's joint. The weapon's `HighResGeometry` attaches at
//! `hp_weapons`. `hp_camera` is where the eye is: draw the viewmodel with
//! [`ViewmodelAnimator::camera_space`] transforms under the camera (they put
//! `hp_camera` at the origin looking along +Z, +Y up).
//!
//! Layers: idle and run blended by speed (the run's rate follows speed;
//! aiming steadies both), reload (override, scaled to the weapon's reload
//! time), shoot (additive kick relative to the clip's first frame,
//! restarted per shot), and procedural poses that move the arms as one
//! piece about the shoulders: sprint (weapon lowered and canted), air (a
//! slight lift) and a short landing dip. The jump and landing clips are not
//! played: they swing the rifle off the screen for most of a second and
//! pop between their last and first frames.

use crate::clips::{ClipLibrary, FirstPersonClips};
use crate::math::{QUAT_IDENTITY, Vec3, Xform, add, qaxis_angle, qconj, qmul, qnlerp, qnormalize, sub};
use crate::skeleton::Skeleton;

/// What the viewmodel animator needs each update.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ViewmodelMotion {
    /// Horizontal ground speed, m/s.
    pub speed: f32,
    pub sprint: bool,
    pub airborne: bool,
    /// Aiming down sights: steadies the arms (less sway and bob).
    pub aiming: bool,
    /// Shots fired since the previous update.
    pub shots: u32,
    /// The weapon is reloading; the rising edge starts the clip.
    pub reloading: bool,
}

/// Tuning of the viewmodel animator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewmodelConfig {
    /// The weapon's `ReloadTime`, seconds.
    pub reload_time: f32,
    /// Ground speed at which the run clip plays at its own rate, m/s.
    pub run_speed: f32,
}

impl Default for ViewmodelConfig {
    fn default() -> Self {
        Self { reload_time: 1.5, run_speed: 7.0 }
    }
}

/// Skeleton and clips of the first-person arms.
#[derive(Debug, Clone, Default)]
pub struct FirstPersonRig {
    pub skeleton: Skeleton,
    pub library: ClipLibrary,
    pub clips: FirstPersonClips,
    /// `hp_camera`, `hp_weapons`, `bone_shoulders`.
    pub camera: Option<usize>,
    pub weapon: Option<usize>,
    pub shoulders: Option<usize>,
}

impl FirstPersonRig {
    pub fn new(skeleton: Skeleton, library: ClipLibrary) -> FirstPersonRig {
        let clips = FirstPersonClips::resolve(&library);
        FirstPersonRig::with_clips(skeleton, library, clips)
    }

    /// [`FirstPersonRig::new`] with roles already resolved (a droid's own
    /// first-person bank over `humanfp`: [`FirstPersonClips::resolve_layered`]).
    pub fn with_clips(skeleton: Skeleton, library: ClipLibrary, clips: FirstPersonClips) -> FirstPersonRig {
        FirstPersonRig {
            camera: skeleton.find("hp_camera"),
            weapon: skeleton.find("hp_weapons"),
            shoulders: skeleton.find("bone_shoulders"),
            skeleton,
            library,
            clips,
        }
    }

    fn duration(&self, id: Option<usize>) -> f32 {
        id.and_then(|i| self.library.get(i)).map_or(0.0, |c| c.duration())
    }
}

/// Viewmodel animator state.
#[derive(Debug, Clone, Default)]
pub struct ViewmodelAnimator {
    pub config: ViewmodelConfig,
    idle_time: f32,
    run_phase: f32,
    run_w: f32,
    aim_w: f32,
    sprint_w: f32,
    airborne: bool,
    land_time: Option<f32>,
    air_w: f32,
    reloading: bool,
    reload_time: f32,
    reload_w: f32,
    shoot_time: Option<f32>,
    shoot_delta: Vec<Xform>,
    local: Vec<Xform>,
    scratch: Vec<Xform>,
    model: Vec<Xform>,
}

fn approach(x: f32, target: f32, rate: f32, dt: f32) -> f32 {
    let step = rate * dt;
    if (target - x).abs() <= step { target } else { x + step * (target - x).signum() }
}

impl ViewmodelAnimator {
    pub fn new(config: ViewmodelConfig) -> Self {
        Self { config, ..Default::default() }
    }

    /// Local transforms after the last update.
    pub fn local_pose(&self) -> &[Xform] {
        &self.local
    }

    /// Model-space transforms after the last update.
    pub fn model_pose(&self) -> &[Xform] {
        &self.model
    }

    /// Transforms relative to `hp_camera` (the eye at the origin, looking
    /// along +Z): place the viewmodel's joints at `camera * camera_space[j]`.
    pub fn camera_space(&self, rig: &FirstPersonRig) -> Vec<Xform> {
        let cam = rig.camera.and_then(|c| self.model.get(c)).copied().unwrap_or_default().inverse();
        self.model.iter().map(|m| cam.then(m)).collect()
    }

    /// Advance by `dt` seconds (clamped to 0..0.25) and compute the pose.
    pub fn update(&mut self, rig: &FirstPersonRig, dt: f32, m: &ViewmodelMotion) -> &[Xform] {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.25) } else { 0.0 };
        let speed = if m.speed.is_finite() { m.speed.max(0.0) } else { 0.0 };
        let c = &rig.clips;
        let n = rig.skeleton.len();
        self.idle_time += dt;
        let grounded_move = if m.airborne { 0.0 } else { (speed / 3.0).clamp(0.0, 1.0) };
        self.run_w = approach(self.run_w, grounded_move, 1.0 / 0.2, dt);
        self.aim_w = approach(self.aim_w, if m.aiming { 1.0 } else { 0.0 }, 1.0 / 0.15, dt);
        let sprinting = m.sprint && speed > 1.0 && !m.airborne && !m.aiming && m.shots == 0;
        self.sprint_w = approach(self.sprint_w, if sprinting { 1.0 } else { 0.0 }, 1.0 / 0.2, dt);
        let run_dur = rig.duration(c.run).max(0.1);
        let rate = (speed / self.config.run_speed.max(0.1)).max(0.4) * if sprinting { 1.15 } else { 1.0 };
        self.run_phase = (self.run_phase + dt * rate / run_dur).rem_euclid(1.0);

        // Air.
        if m.airborne {
            self.land_time = None;
        } else if self.airborne {
            self.land_time = Some(0.0);
        }
        self.airborne = m.airborne;
        self.air_w = approach(self.air_w, if m.airborne { 1.0 } else { 0.0 }, 1.0 / 0.15, dt);
        if let Some(t) = &mut self.land_time {
            *t += dt;
            if *t > LAND_TIME {
                self.land_time = None;
            }
        }

        // Reload.
        if m.reloading && !self.reloading {
            self.reload_time = 0.0;
        }
        self.reloading = m.reloading;
        let reload_dur = rig.duration(c.reload);
        let reload_rate = if self.config.reload_time > 0.05 { reload_dur / self.config.reload_time } else { 1.0 };
        if self.reloading {
            self.reload_time += dt;
            let done = self.reload_time * reload_rate >= reload_dur - 0.15 * reload_rate;
            self.reload_w = approach(self.reload_w, if done { 0.0 } else { 1.0 }, 1.0 / 0.12, dt);
        } else {
            self.reload_w = approach(self.reload_w, 0.0, 1.0 / 0.15, dt);
        }

        // Base: idle and run.
        let bind = |s: &mut Vec<Xform>| {
            s.clear();
            s.extend(rig.skeleton.joints.iter().map(|j| j.bind));
        };
        bind(&mut self.local);
        if let Some(idle) = c.idle.and_then(|i| rig.library.get(i)) {
            // Aiming freezes the idle sway on its first frame.
            idle.sample_into(self.idle_time * (1.0 - self.aim_w), true, &mut self.local);
        }
        if let Some(run) = c.run.and_then(|i| rig.library.get(i)) {
            let w = self.run_w * (1.0 - 0.75 * self.aim_w);
            if w > 0.0 {
                bind(&mut self.scratch);
                run.sample_into(self.run_phase * run.duration(), true, &mut self.scratch);
                lerp_all(&mut self.local, &self.scratch, w);
            }
        }
        if self.reload_w > 0.0
            && let Some(reload) = c.reload.and_then(|i| rig.library.get(i))
        {
            bind(&mut self.scratch);
            reload.sample_into(self.reload_time * reload_rate, false, &mut self.scratch);
            lerp_all(&mut self.local, &self.scratch, self.reload_w);
        }

        // Shoot kick: additive relative to the clip's first frame, smoothed.
        if m.shots > 0 {
            self.shoot_time = Some(0.0);
        } else if let Some(t) = &mut self.shoot_time {
            *t += dt;
        }
        self.shoot_delta.resize(n, Xform::IDENTITY);
        let shoot = c.shoot.and_then(|i| rig.library.get(i));
        if self.shoot_time.is_some_and(|t| t > shoot.map_or(0.0, |s| s.duration())) {
            self.shoot_time = None;
        }
        match (self.shoot_time, shoot) {
            (Some(t), Some(clip)) => {
                bind(&mut self.scratch);
                let reference = clip.pose(0.0, false, &self.scratch);
                clip.sample_into(t, false, &mut self.scratch);
                let k = 1.0 - (-40.0 * dt).exp();
                for ((delta, r), s) in self.shoot_delta.iter_mut().zip(&reference).zip(&self.scratch) {
                    let d = Xform {
                        rotation: qnormalize(qmul(qconj(r.rotation), s.rotation)),
                        translation: sub(s.translation, r.translation),
                    };
                    *delta = delta.lerp(&d, k);
                }
            }
            _ => {
                let k = 1.0 - (-20.0 * dt).exp();
                self.shoot_delta.iter_mut().for_each(|d| *d = d.lerp(&Xform::IDENTITY, k));
            }
        }
        let kick = 1.0 - self.reload_w;
        for (l, d) in self.local.iter_mut().zip(&self.shoot_delta) {
            l.rotation = qnormalize(qmul(l.rotation, qnlerp(QUAT_IDENTITY, d.rotation, kick)));
            for a in 0..3 {
                l.translation[a] += d.translation[a] * kick;
            }
        }

        // Sprint lowers and cants the weapon, air lifts it a little, a
        // landing dips it (all about the shoulders; +X pitch lowers the muzzle).
        let land = self.land_time.map_or(0.0, land_dip);
        if let Some(s) = rig.shoulders
            && (self.sprint_w > 0.0 || self.air_w > 0.0 || land > 0.0)
        {
            let (w, air) = (self.sprint_w, self.air_w);
            let pitch = qaxis_angle([1.0, 0.0, 0.0], 0.25 * w - 0.04 * air + 0.07 * land);
            let roll = qaxis_angle([0.0, 0.0, 1.0], -0.25 * w);
            let l = &mut self.local[s];
            l.rotation = qnormalize(qmul(qmul(roll, pitch), l.rotation));
            let drop: Vec3 = [0.0, -0.04 * w - 0.01 * air - 0.04 * land, -0.03 * w - 0.015 * land];
            l.translation = add(l.translation, drop);
        }
        rig.skeleton.model_transforms_into(&self.local, &mut self.model);
        &self.local
    }
}

/// Seconds the landing dip lasts.
const LAND_TIME: f32 = 0.45;

/// The landing dip `t` seconds after touchdown: 0 at touchdown, 1 at its
/// deepest after 0.07 s, then easing back (about 3% left at the end).
fn land_dip(t: f32) -> f32 {
    let x = t / 0.07;
    (x * (1.0 - x).exp()).clamp(0.0, 1.0)
}

fn lerp_all(dst: &mut [Xform], src: &[Xform], w: f32) {
    let w = w.clamp(0.0, 1.0);
    if w <= 0.0 {
        return;
    }
    for (d, s) in dst.iter_mut().zip(src) {
        *d = d.lerp(s, w);
    }
}
