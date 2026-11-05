//! The first-person camera rig and its feel: render interpolation of the
//! eye, the aim with recoil, field of view and ADS zoom, head bob, the
//! landing dip, per-shot view punch, slide roll, and the viewmodel's
//! pose, kick, sway and muzzle flash.
//!
//! The camera looks through the human's eyes, through another soldier's
//! ([`CameraView::follow`]: spectating or the script's `follow`), or flies
//! free ([`FreeCam`]) when nobody is followed: spectating, and behind the
//! spawn screen.
//!
//! Two cameras: the world camera (layer 0) and, as its child, the
//! viewmodel camera (layer 1, drawn after it with a cleared depth buffer
//! and its own field of view). The HUD (egui) draws on the viewmodel
//! camera, so it is on top of both.

use std::f32::consts::{E, PI, TAU};

use bevy::camera::Hdr;
use bevy::camera::visibility::RenderLayers;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::pbr::{DistanceFog, FogFalloff};
use bevy::post_process::bloom::Bloom;
use bevy::prelude::*;
use bevy_egui::PrimaryEguiContext;

use battle_sim::soldier::Life;
use battle_sim::{Match, SoldierId};
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};

use crate::TuningRes;
use crate::game::{HumanTrack, MatchRes};
use crate::movement::MoveMode;
use crate::player::{Feel, InputMode};
use crate::tuning::Tuning;
use crate::viewmodel::{self, MuzzleFlash, MuzzleLight, VIEWMODEL_LAYER, ViewmodelRoot};

/// Seconds the muzzle flash shows.
const FLASH_TIME: f32 = 0.05;

/// The world camera.
#[derive(Component, Debug, Clone, Copy)]
pub struct WorldCamera;

/// The viewmodel camera.
#[derive(Component, Debug, Clone, Copy)]
pub struct ViewmodelCamera;

/// A critically damped spring towards 0, stepped exactly (stable at any
/// step length).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Spring {
    pub x: f32,
    pub v: f32,
}

impl Spring {
    /// Advances by `dt` with natural frequency `omega` (1/s).
    pub fn step(&mut self, omega: f32, dt: f32) {
        let (x0, v0) = (self.x, self.v);
        let e = (-omega * dt).exp();
        let c = v0 + omega * x0;
        self.x = (x0 + c * dt) * e;
        self.v = (v0 - omega * c * dt) * e;
        if self.x.abs() < 1e-7 && self.v.abs() < 1e-6 {
            *self = Spring::default();
        }
    }

    /// A kick whose excursion from rest peaks at `peak`.
    pub fn kick(&mut self, peak: f32, omega: f32) {
        self.v += peak * omega * E;
    }
}

/// A camera that flies free: spectating, and behind the spawn screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FreeCam {
    pub pos: Vec3,
    /// Degrees; 0 looks along -Z, growing to the left.
    pub yaw: f32,
    /// Degrees, up positive.
    pub pitch: f32,
}

impl Default for FreeCam {
    fn default() -> Self {
        FreeCam { pos: Vec3::new(0.0, 60.0, 80.0), yaw: 0.0, pitch: -35.0 }
    }
}

impl FreeCam {
    /// Turns by degrees on screen (x right, y up), as a mouse does.
    pub fn turn(&mut self, delta: Vec2) {
        self.yaw = (self.yaw - delta.x).rem_euclid(360.0);
        self.pitch = (self.pitch + delta.y).clamp(-89.0, 89.0);
    }

    pub fn rotation(&self) -> Quat {
        view_rotation(self.yaw, self.pitch, 0.0)
    }
}

/// Whose eyes the camera looks through.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct CameraView {
    /// A soldier to look through instead of the human.
    pub follow: Option<SoldierId>,
    /// The camera when it looks through nobody.
    pub free: FreeCam,
    /// Who the camera looked through this frame (that soldier's rig is
    /// not drawn).
    pub eyes: Option<SoldierId>,
}

impl CameraView {
    /// The soldier the camera looks through: the followed one, or the
    /// human, unless it waits to spawn.
    pub fn target(&self, m: &Match) -> Option<SoldierId> {
        let id = self.follow.or(m.human())?;
        let s = m.soldier(id)?;
        (!matches!(s.life, Life::Waiting { .. })).then_some(id)
    }

    /// True when the camera is the human's own first-person view.
    pub fn is_human(&self, m: &Match) -> bool {
        self.eyes.is_some() && self.eyes == m.human()
    }
}

/// The camera's own animation state.
#[derive(Component, Debug, Clone, Default)]
pub struct CameraFeel {
    pub dip: Spring,
    pub punch: Spring,
    pub kick_back: Spring,
    pub kick_up: Spring,
    /// Viewmodel lag, degrees (x right, y up).
    pub sway: Vec2,
    pub bob_weight: f32,
    pub roll: f32,
    pub sprint: f32,
    pub flash: f32,
}

/// The world camera's vertical field of view (radians) for an aim amount:
/// the ADS zoom divides the tangent of the half angle, blended smoothly.
pub fn world_fov(t: &Tuning, ads: f32) -> f32 {
    let hip = (t.input.fov_vertical_deg.to_radians() * 0.5).tan();
    let aimed = hip / t.camera.ads_zoom;
    let f = viewmodel::smoothstep(ads);
    2.0 * (hip + (aimed - hip) * f).atan()
}

/// The viewmodel camera's vertical field of view (radians): the real
/// rifle's (its weapon's view model tuning) or the box rifle's.
pub fn viewmodel_fov(t: &Tuning, real: Option<&crate::tuning::ViewmodelTuning>) -> f32 {
    match real {
        Some(v) => v.fov_deg.to_radians(),
        None => t.camera.viewmodel_fov_deg.to_radians(),
    }
}

/// The view rotation for yaw and pitch in degrees, roll in radians.
pub fn view_rotation(yaw_deg: f32, pitch_deg: f32, roll: f32) -> Quat {
    Quat::from_euler(EulerRot::YXZ, yaw_deg.to_radians(), pitch_deg.to_radians(), roll)
}

/// Spawns both cameras and the rifle.
pub fn spawn_rig(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    tuning: Res<TuningRes>,
    map: Option<Res<crate::level::Map>>,
) {
    let t = &tuning.0;
    let world = commands
        .spawn((
            WorldCamera,
            Camera3d::default(),
            Camera { order: 0, ..default() },
            Hdr,
            Tonemapping::TonyMcMapface,
            Bloom { intensity: 0.3, ..Bloom::NATURAL },
            Projection::Perspective(PerspectiveProjection {
                fov: world_fov(t, 0.0),
                near: 0.05,
                far: 8000.0,
                ..default()
            }),
            DistanceFog {
                color: Color::srgb(0.72, 0.78, 0.86),
                falloff: FogFalloff::from_visibility_colors(1800.0, Color::srgb(0.5, 0.55, 0.62), Color::WHITE),
                ..default()
            },
            RenderLayers::layer(0),
            Transform::from_xyz(0.0, 1.8, 0.0),
            CameraFeel::default(),
        ))
        .id();
    let vm = commands
        .spawn((
            ViewmodelCamera,
            Camera3d::default(),
            Camera { order: 1, clear_color: ClearColorConfig::None, ..default() },
            Hdr,
            Tonemapping::TonyMcMapface,
            Projection::Perspective(PerspectiveProjection {
                fov: t.camera.viewmodel_fov_deg.to_radians(),
                near: 0.01,
                far: 5.0,
                ..default()
            }),
            RenderLayers::layer(VIEWMODEL_LAYER),
            Transform::default(),
            PrimaryEguiContext,
        ))
        .id();
    commands.entity(world).add_child(vm);
    // The box rifle stands in when the player's class has no real one.
    let real = map.is_some_and(|m| m.0.player().is_some_and(|p| p.first_person.is_some()));
    if !real {
        viewmodel::spawn_rifle(&mut commands, vm, &mut meshes, &mut materials);
    }
}

/// Places the camera and animates the viewmodel, every rendered frame.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn update_camera(
    time: Res<Time>,
    fixed: Res<Time<Fixed>>,
    tuning: Res<TuningRes>,
    mut feel_in: ResMut<Feel>,
    game: Res<MatchRes>,
    track: Res<HumanTrack>,
    mut view: ResMut<CameraView>,
    mut cams: Query<(&mut Transform, &mut Projection, &mut CameraFeel), (With<WorldCamera>, Without<ViewmodelRoot>)>,
    mut vm_proj: Query<&mut Projection, (With<ViewmodelCamera>, Without<WorldCamera>)>,
    mut vm_root: Query<(&mut Transform, &mut Visibility), (With<ViewmodelRoot>, Without<WorldCamera>)>,
    mut flash: Query<
        (&mut Visibility, &mut Transform),
        (With<MuzzleFlash>, Without<ViewmodelRoot>, Without<WorldCamera>),
    >,
    mut light: Query<&mut PointLight, With<MuzzleLight>>,
    real: Query<&crate::fpview::FpRig>,
    forced: Res<crate::game::ForcedEnd>,
) {
    let Ok((mut cam_t, mut proj, mut feel)) = cams.single_mut() else { return };
    let t = &tuning.0;
    let c = &t.camera;
    let dt = time.delta_secs().min(0.1);
    let alpha = fixed.overstep_fraction();
    let events = std::mem::take(&mut *feel_in);
    let m = &game.0;
    let target = view.target(m);
    view.eyes = target;
    let human_view = target.is_some() && target == m.human();
    // The real arms follow the soldier looked through (a followed droid's
    // too) once they are its class's; the box rifle is the human's only.
    let fp = real.single().ok();
    let arms_fit = |s: &battle_sim::soldier::Soldier| fp.is_some_and(|f| m.classes()[s.class].class == f.class);
    // A followed soldier's arms: the Clone Wars only (the GCW follow view
    // has none, as before eras).
    let follow_fit = |s: &battle_sim::soldier::Soldier| fp.is_some_and(|f| f.follow) && arms_fit(s);
    if let Ok((_, mut vis)) = vm_root.single_mut() {
        let eyes = target.and_then(|id| m.soldier(id));
        let alive = eyes.is_some_and(|s| s.is_alive());
        let shown = if human_view { fp.is_none() || eyes.is_some_and(arms_fit) } else { eyes.is_some_and(follow_fit) };
        // No rifle over the end screen.
        let over = forced.outcome(m).is_some();
        let want = if shown && alive && !over { Visibility::Inherited } else { Visibility::Hidden };
        if *vis != want {
            *vis = want;
        }
    }
    // A camera beside the human (`camera.third_person`): its rig is drawn.
    if let (Some(o), true, Some(s)) = (c.third_person, human_view, target.and_then(|id| m.soldier(id))) {
        let feet = s.feet_prev.lerp(s.mover.feet, alpha);
        let body = Quat::from_rotation_y(s.aim.view_yaw().to_radians());
        let eye = feet + body * Vec3::from(o);
        *cam_t = Transform::from_translation(eye).looking_at(feet + Vec3::Y * 1.0, Vec3::Y);
        if let Projection::Perspective(p) = &mut *proj {
            p.fov = world_fov(t, 0.0);
        }
        if let Ok((_, mut vis)) = vm_root.single_mut() {
            *vis = Visibility::Hidden;
        }
        view.eyes = None;
        return;
    }
    let Some(s) = target.and_then(|id| m.soldier(id)) else {
        // Nobody to look through: the free camera.
        *cam_t = Transform::from_translation(view.free.pos).with_rotation(view.free.rotation());
        if let Projection::Perspective(p) = &mut *proj {
            p.fov = world_fov(t, 0.0);
        }
        return;
    };
    let feet = s.feet_prev.lerp(s.mover.feet, alpha);
    let dead = !s.is_alive();
    if !human_view {
        // Another soldier's eyes: its view, no feel.
        let (eye_h, roll) = if dead { (0.35, 0.5) } else { (s.mover.eye, 0.0) };
        let rot = view_rotation(s.aim.view_yaw(), s.aim.view_pitch(), roll);
        *cam_t = Transform::from_translation(feet + Vec3::Y * eye_h).with_rotation(rot);
        if let Projection::Perspective(p) = &mut *proj {
            p.fov = world_fov(t, s.gun.ads);
        }
        // Its arms and rifle, aimed as it aims; no sway or kick.
        if let Some(f) = fp.filter(|_| follow_fit(s)) {
            let vt = f.tuning(t);
            if let Ok((mut root, _)) = vm_root.single_mut() {
                *root = f.root_pose(s.gun.ads, vt);
            }
            if let Ok(mut vp) = vm_proj.single_mut()
                && let Projection::Perspective(p) = &mut *vp
            {
                p.fov = viewmodel_fov(t, Some(vt));
            }
        }
        keep_free_cam(&mut view.free, &cam_t, s.aim.view_yaw(), s.aim.view_pitch());
        return;
    }
    let m = &s.mover;
    let g = &s.gun;
    let run_speed = game.0.classes()[s.class].movement.run_speed.max(0.1);

    // Springs and smoothed weights.
    if let Some(speed) = events.landed {
        let peak = (speed * c.land_dip_per_speed).min(c.land_dip_max);
        feel.dip.kick(-peak, c.land_dip_return);
    }
    for _ in 0..events.shots {
        feel.punch.kick(c.view_punch_deg, c.view_punch_return);
        feel.kick_back.kick(t.weapon.kick_back, t.weapon.kick_return);
        feel.kick_up.kick(t.weapon.kick_up_deg, t.weapon.kick_return);
        feel.flash = FLASH_TIME;
    }
    feel.dip.step(c.land_dip_return, dt);
    feel.punch.step(c.view_punch_return, dt);
    feel.kick_back.step(t.weapon.kick_return, dt);
    feel.kick_up.step(t.weapon.kick_return, dt);
    let approach = |v: &mut f32, target: f32, rate: f32| *v += (target - *v) * (1.0 - (-rate * dt).exp());
    let walking = m.grounded && m.mode == MoveMode::Walk;
    let bob_target = if walking { (m.speed() / run_speed).min(1.4) } else { 0.0 };
    approach(&mut feel.bob_weight, bob_target, 10.0);
    approach(&mut feel.roll, if m.is_sliding() { c.slide_roll_deg.to_radians() } else { 0.0 }, 8.0);
    approach(&mut feel.sprint, if m.sprinting || m.is_mantling() { 1.0 } else { 0.0 }, 10.0);
    let sway_max = c.sway_max_deg;
    feel.sway = (feel.sway - events.look * c.sway_per_degree).clamp(Vec2::splat(-sway_max), Vec2::splat(sway_max));
    feel.sway *= (-c.sway_return * dt).exp();
    feel.flash = (feel.flash - dt).max(0.0);

    // The eye.
    let ads = g.ads;
    let bob_scale = feel.bob_weight * (1.0 + (c.ads_bob_scale - 1.0) * ads);
    let phase = m.step_phase * TAU;
    let bob = Vec2::new((phase).sin() * c.bob_side, (phase * 2.0).sin() * c.bob_height) * bob_scale;
    let recoil = track.recoil_prev.lerp(s.aim.recoil, alpha);
    // The flinch and suppression sway are in the aim (`shake`): bolts follow them.
    let yaw = s.aim.yaw - recoil.x - s.aim.shake.x;
    let mut pitch = s.aim.pitch + recoil.y + s.aim.shake.y + feel.punch.x;
    let mut roll = feel.roll + bob.x * 0.5;
    let mut eye_h = m.eye;
    if dead {
        eye_h = 0.35;
        roll = 0.5;
        pitch = pitch.min(10.0);
    }
    let rot = view_rotation(yaw, pitch, roll);
    let eye = feet + Vec3::Y * (eye_h + feel.dip.x) + rot * Vec3::new(bob.x, bob.y, 0.0);
    *cam_t = Transform::from_translation(eye).with_rotation(rot);
    keep_free_cam(&mut view.free, &cam_t, yaw, pitch);
    if let Projection::Perspective(p) = &mut *proj {
        p.fov = world_fov(t, ads);
    }
    if let Ok(mut vp) = vm_proj.single_mut()
        && let Projection::Perspective(p) = &mut *vp
    {
        p.fov = viewmodel_fov(t, fp.map(|f| f.tuning(t)));
    }

    // The rifle.
    if let Ok((mut root, _)) = vm_root.single_mut() {
        // The real rifle animates its own sprint, reload and kick; the
        // camera adds only the aim, a lighter kick, sway and bob.
        let kick_scale = if fp.is_some() { 0.5 } else { 1.0 };
        let mut pose = match fp {
            Some(f) => f.root_pose(ads, f.tuning(t)),
            None => viewmodel::base_pose(ads, feel.sprint),
        };
        if let Some(r) = g.reload
            && fp.is_none()
        {
            let k = (r.progress() * PI).sin();
            pose.translation += Vec3::new(-0.02, -0.07, 0.03) * k;
            pose.rotation *= Quat::from_euler(EulerRot::YXZ, 0.2 * k, 0.35 * k, 0.5 * k);
        }
        if dead {
            pose.translation.y -= 0.4;
        }
        let aim_damp = 1.0 - 0.6 * ads;
        pose.translation += Vec3::new(0.0, 0.0, feel.kick_back.x) * (1.0 - 0.4 * ads) * kick_scale;
        pose.translation += Vec3::new(bob.x * 0.6, bob.y * 0.6, 0.0) * aim_damp;
        pose.rotation = Quat::from_euler(
            EulerRot::YXZ,
            (feel.sway.x * aim_damp).to_radians(),
            ((feel.sway.y * aim_damp) + feel.kick_up.x * (1.0 - c.ads_kick_cut * ads) * kick_scale).to_radians(),
            0.0,
        ) * pose.rotation;
        *root = pose;
    }
    let on = feel.flash > 0.0;
    for (mut vis, mut ft) in &mut flash {
        *vis = if on { Visibility::Visible } else { Visibility::Hidden };
        // Smaller when aimed, so it does not hide the target.
        let s = (0.8 + 0.4 * ((time.elapsed_secs() * 97.0).sin() * 0.5 + 0.5)) * (1.0 - 0.75 * ads);
        ft.scale = Vec3::new(0.035 * s, 0.035 * s, 0.09 * s);
        ft.rotation = Quat::from_rotation_z(time.elapsed_secs() * 37.0);
    }
    for mut l in &mut light {
        l.intensity = if on { 2500.0 * feel.flash / FLASH_TIME } else { 0.0 };
    }
}

/// The free camera takes over from the last view, a little above it.
fn keep_free_cam(free: &mut FreeCam, cam: &Transform, yaw: f32, pitch: f32) {
    *free = FreeCam { pos: cam.translation + Vec3::Y * 1.5, yaw, pitch: pitch.min(-10.0) };
}

/// Flies the free camera (WASD, Space and C up and down, Shift faster,
/// the mouse to look) while it looks through nobody; F follows the next
/// soldier alive, G goes back to flying.
#[allow(clippy::too_many_arguments)]
pub fn fly_camera(
    time: Res<Time<Real>>,
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    motion: Res<AccumulatedMouseMotion>,
    tuning: Res<TuningRes>,
    game: Res<MatchRes>,
    mut view: ResMut<CameraView>,
    cursor: Query<&CursorOptions, With<PrimaryWindow>>,
) {
    if mode.scripted {
        return;
    }
    let m = &game.0;
    let spectating = m.human().is_none();
    if spectating && keys.just_pressed(KeyCode::KeyF) {
        let alive: Vec<SoldierId> = m.soldiers().iter().filter(|s| s.is_alive()).map(|s| s.id).collect();
        let next = match view.follow {
            Some(f) => alive.iter().copied().find(|id| id.0 > f.0).or(alive.first().copied()),
            None => alive.first().copied(),
        };
        view.follow = next;
    }
    if keys.just_pressed(KeyCode::KeyG) {
        view.follow = None;
    }
    if view.target(m).is_some() || !spectating {
        return;
    }
    let dt = time.delta_secs().min(0.1);
    if cursor.single().is_ok_and(|c| c.grab_mode != CursorGrabMode::None) {
        let k = tuning.0.input.degrees_per_count();
        view.free.turn(Vec2::new(motion.delta.x * k, -motion.delta.y * k));
    }
    let axis = |pos: KeyCode, neg: KeyCode| f32::from(keys.pressed(pos)) - f32::from(keys.pressed(neg));
    let rot = view.free.rotation();
    let wish = rot * Vec3::new(axis(KeyCode::KeyD, KeyCode::KeyA), 0.0, -axis(KeyCode::KeyW, KeyCode::KeyS))
        + Vec3::Y * axis(KeyCode::Space, KeyCode::KeyC);
    let speed = if keys.pressed(KeyCode::ShiftLeft) { 60.0 } else { 18.0 };
    view.free.pos += wish.normalize_or_zero() * speed * dt;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_kick_peaks_and_settles() {
        let mut s = Spring::default();
        s.kick(1.0, 10.0);
        let mut peak = 0.0f32;
        for _ in 0..600 {
            s.step(10.0, 1.0 / 600.0);
            peak = peak.max(s.x);
        }
        assert!((peak - 1.0).abs() < 0.01, "{peak}");
        assert!(s.x.abs() < 0.01);
        // Stable at long steps.
        let mut s = Spring { x: 1.0, v: 0.0 };
        for _ in 0..50 {
            s.step(50.0, 0.1);
        }
        assert!(s.x.abs() < 1e-3 && s.x.is_finite());
    }

    #[test]
    fn the_free_camera_turns_like_a_mouse_view() {
        let mut f = FreeCam { pos: Vec3::ZERO, yaw: 0.0, pitch: 0.0 };
        f.turn(Vec2::new(90.0, 0.0));
        // Turned right by 90 degrees: looking along +X.
        assert!((f.rotation() * Vec3::NEG_Z).abs_diff_eq(Vec3::X, 1e-5));
        f.turn(Vec2::new(0.0, 200.0));
        assert_eq!(f.pitch, 89.0);
    }

    #[test]
    fn ads_narrows_the_field_of_view_by_the_zoom() {
        let t = Tuning::default();
        let hip = world_fov(&t, 0.0);
        assert!((hip.to_degrees() - t.input.fov_vertical_deg).abs() < 1e-3);
        let aimed = world_fov(&t, 1.0);
        let ratio = (hip * 0.5).tan() / (aimed * 0.5).tan();
        assert!((ratio - t.camera.ads_zoom).abs() < 1e-4);
    }
}
