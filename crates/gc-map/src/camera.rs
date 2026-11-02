//! The orbit camera: drag to rotate, right-drag or WASD to pan, the wheel
//! to zoom; a double-clicked planet is focused, from the node's own camera
//! placement when the scene has one.

use bevy::input::mouse::{AccumulatedMouseScroll, MouseScrollUnit};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::layout::MapLayout;
use crate::ui::UiCapture;

/// Orbit state of the map camera; its [`Transform`] follows from it.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct OrbitCamera {
    pub target: Vec3,
    /// Radians around +Y.
    pub yaw: f32,
    /// Radians above the horizon (positive looks down).
    pub pitch: f32,
    pub distance: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    /// Where the camera is flying to, if anywhere.
    pub goal: Option<OrbitGoal>,
    /// Slowly turn around the map (the menu backdrop).
    pub idle_spin: bool,
}

/// A target orbit to ease into.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitGoal {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.7,
            distance: 400.0,
            min_distance: 1.0,
            max_distance: 5_000.0,
            goal: None,
            idle_spin: false,
        }
    }
}

/// Pitch limits, short of straight up and down.
const PITCH_LIMIT: f32 = 1.45;

impl OrbitCamera {
    /// Where the camera sits for the current orbit.
    pub fn eye(&self) -> Vec3 {
        orbit_eye(self.target, self.yaw, self.pitch, self.distance)
    }

    pub fn transform(&self) -> Transform {
        Transform::from_translation(self.eye()).looking_at(self.target, Vec3::Y)
    }

    /// The overview of the whole map.
    pub fn overview(map: &MapLayout) -> OrbitGoal {
        OrbitGoal { target: map.center, yaw: 0.0, pitch: 0.75, distance: map.extent * 2.1 }
    }

    /// Fits the camera to a newly built map, at once.
    pub fn frame(&mut self, map: &MapLayout) {
        self.min_distance = (map.extent * 0.004).max(0.05);
        self.max_distance = map.extent * 8.0;
        let g = Self::overview(map);
        self.apply(g);
        self.goal = None;
    }

    fn apply(&mut self, g: OrbitGoal) {
        self.target = g.target;
        self.yaw = g.yaw;
        self.pitch = g.pitch.clamp(-PITCH_LIMIT, PITCH_LIMIT);
        self.distance = g.distance.clamp(self.min_distance, self.max_distance);
    }

    /// The orbit that looks at `node` (from its scene camera if any).
    pub fn focus_goal(map: &MapLayout, node: &str) -> Option<OrbitGoal> {
        let spot = map.nodes.get(node)?;
        let from_camera = spot.camera.map(|c| c.translation).filter(|eye| (*eye - spot.pos).length() > spot.radius);
        let goal = match from_camera {
            Some(eye) => goal_from_eye(spot.pos, eye),
            None => OrbitGoal { target: spot.pos, yaw: 0.0, pitch: 0.45, distance: spot.radius * 5.0 },
        };
        Some(goal)
    }

    /// Flies to `node`.
    pub fn focus(&mut self, map: &MapLayout, node: &str) {
        if let Some(mut g) = Self::focus_goal(map, node) {
            // Keep turning the short way round.
            g.yaw = self.yaw + wrap_angle(g.yaw - self.yaw);
            self.goal = Some(g);
            self.idle_spin = false;
        }
    }

    /// Jumps to `node` without the flight (screenshots).
    pub fn focus_now(&mut self, map: &MapLayout, node: &str) -> bool {
        match Self::focus_goal(map, node) {
            Some(g) => {
                self.apply(g);
                self.goal = None;
                true
            }
            None => false,
        }
    }
}

/// The eye position of an orbit: `distance` from `target`, `yaw` around +Y
/// (0 looks along -Z), `pitch` above the horizon.
pub fn orbit_eye(target: Vec3, yaw: f32, pitch: f32, distance: f32) -> Vec3 {
    let dir = Vec3::new(yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos());
    target + dir * distance
}

/// The orbit around `target` whose eye is at `eye`.
pub fn goal_from_eye(target: Vec3, eye: Vec3) -> OrbitGoal {
    let d = eye - target;
    let distance = d.length().max(1e-3);
    let pitch = (d.y / distance).clamp(-1.0, 1.0).asin();
    let yaw = d.x.atan2(d.z);
    OrbitGoal { target, yaw, pitch, distance }
}

/// An angle in `-PI..=PI`.
pub fn wrap_angle(a: f32) -> f32 {
    let t = std::f32::consts::TAU;
    let a = a.rem_euclid(t);
    if a > std::f32::consts::PI { a - t } else { a }
}

/// Mouse and keyboard state of the camera between frames.
#[derive(Default)]
pub struct DragState {
    last: Option<Vec2>,
}

/// Turns input into orbit changes and updates the camera transform.
#[allow(clippy::too_many_arguments)]
pub fn orbit_camera(
    time: Res<Time>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    scroll: Res<AccumulatedMouseScroll>,
    capture: Res<UiCapture>,
    window: Query<&Window, With<PrimaryWindow>>,
    mut cameras: Query<(&mut OrbitCamera, &mut Transform)>,
    mut drag: Local<DragState>,
) {
    let dt = time.delta_secs().min(0.1);
    let cursor = window.single().ok().and_then(Window::cursor_position);
    let height = window.single().map_or(800.0, |w| w.height().max(1.0));
    for (mut orbit, mut transform) in &mut cameras {
        let mut moved = false;
        let delta = match (cursor, drag.last) {
            (Some(c), Some(l)) => c - l,
            _ => Vec2::ZERO,
        };
        let pointer_free = !capture.pointer;
        if pointer_free && buttons.pressed(MouseButton::Left) && delta != Vec2::ZERO {
            orbit.yaw -= delta.x * 0.006;
            orbit.pitch = (orbit.pitch + delta.y * 0.006).clamp(-PITCH_LIMIT, PITCH_LIMIT);
            moved = true;
        }
        let right = transform.right().as_vec3();
        let forward_flat = Vec3::new(-orbit.yaw.sin(), 0.0, -orbit.yaw.cos());
        let mut pan = Vec3::ZERO;
        if pointer_free
            && (buttons.pressed(MouseButton::Right) || buttons.pressed(MouseButton::Middle))
            && delta != Vec2::ZERO
        {
            let per_px = orbit.distance * 1.2 / height;
            pan += -right * delta.x * per_px + forward_flat * delta.y * per_px;
        }
        if !capture.keyboard {
            let mut k = Vec3::ZERO;
            if keys.pressed(KeyCode::KeyW) || keys.pressed(KeyCode::ArrowUp) {
                k += forward_flat;
            }
            if keys.pressed(KeyCode::KeyS) || keys.pressed(KeyCode::ArrowDown) {
                k -= forward_flat;
            }
            if keys.pressed(KeyCode::KeyD) || keys.pressed(KeyCode::ArrowRight) {
                k += right;
            }
            if keys.pressed(KeyCode::KeyA) || keys.pressed(KeyCode::ArrowLeft) {
                k -= right;
            }
            if keys.pressed(KeyCode::KeyQ) {
                orbit.yaw += dt * 1.2;
                moved = true;
            }
            if keys.pressed(KeyCode::KeyE) {
                orbit.yaw -= dt * 1.2;
                moved = true;
            }
            pan += k.normalize_or_zero() * orbit.distance * 0.8 * dt;
        }
        if pan != Vec3::ZERO {
            orbit.target += pan;
            moved = true;
        }
        if pointer_free && scroll.delta.y != 0.0 {
            let lines = match scroll.unit {
                MouseScrollUnit::Line => scroll.delta.y,
                MouseScrollUnit::Pixel => scroll.delta.y / 40.0,
            };
            let (lo, hi) = (orbit.min_distance, orbit.max_distance);
            orbit.distance = (orbit.distance * 0.88f32.powf(lines)).clamp(lo, hi);
            moved = true;
        }
        if moved {
            orbit.goal = None;
            orbit.idle_spin = false;
        }
        if let Some(g) = orbit.goal {
            let k = 1.0 - (-dt * 4.0).exp();
            orbit.target = orbit.target.lerp(g.target, k);
            orbit.yaw += (g.yaw - orbit.yaw) * k;
            orbit.pitch += (g.pitch - orbit.pitch) * k;
            orbit.distance += (g.distance - orbit.distance) * k;
            if (orbit.target - g.target).length() < g.distance * 0.002 && (orbit.distance - g.distance).abs() < 0.01 {
                orbit.goal = None;
            }
        } else if orbit.idle_spin {
            orbit.yaw += dt * 0.04;
        }
        *transform = orbit.transform();
    }
    drag.last = cursor;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::NodeSpot;

    #[test]
    fn eye_and_goal_agree() {
        let target = Vec3::new(5.0, 1.0, -3.0);
        let eye = orbit_eye(target, 0.8, 0.3, 50.0);
        assert!(((eye - target).length() - 50.0).abs() < 1e-3);
        let g = goal_from_eye(target, eye);
        assert!((g.yaw - 0.8).abs() < 1e-4 && (g.pitch - 0.3).abs() < 1e-4 && (g.distance - 50.0).abs() < 1e-3);
        // Yaw 0 looks along -Z: the eye is on +Z.
        assert!(orbit_eye(Vec3::ZERO, 0.0, 0.0, 1.0).distance(Vec3::Z) < 1e-6);
    }

    #[test]
    fn angles_wrap_the_short_way() {
        assert!((wrap_angle(3.0 * std::f32::consts::PI) - std::f32::consts::PI).abs() < 1e-4);
        assert!((wrap_angle(-0.5) + 0.5).abs() < 1e-6);
    }

    #[test]
    fn focus_uses_the_node_camera() {
        let mut map = MapLayout::default();
        let spot = |camera| NodeSpot {
            pos: Vec3::new(10.0, 0.0, 0.0),
            radius: 2.0,
            fleet: [Transform::IDENTITY; 2],
            camera,
            has_model: true,
        };
        map.nodes.insert("tat".into(), spot(Some(Transform::from_xyz(10.0, 0.0, 30.0))));
        map.nodes.insert("kam".into(), spot(None));
        let g = OrbitCamera::focus_goal(&map, "tat").unwrap();
        assert!((g.distance - 30.0).abs() < 1e-4 && g.yaw.abs() < 1e-4 && g.pitch.abs() < 1e-4);
        let g = OrbitCamera::focus_goal(&map, "kam").unwrap();
        assert_eq!(g.distance, 10.0);
        assert!(OrbitCamera::focus_goal(&map, "nowhere").is_none());
        let mut cam = OrbitCamera { max_distance: 1e4, ..Default::default() };
        assert!(cam.focus_now(&map, "tat"));
        assert!((cam.eye() - Vec3::new(10.0, 0.0, 30.0)).length() < 1e-3);
    }
}
