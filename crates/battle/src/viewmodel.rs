//! The first-person rifle: a placeholder mesh drawn by its own camera
//! (render layer 1, its own field of view, its own depth buffer, so it
//! never clips into walls), and its poses: hip, aimed, sprinting,
//! reloading, mantling.
//!
//! The pose math is pure; [`muzzle_in_view`] tells the simulation where
//! the muzzle appears on screen, so bolt streaks leave from it.

use bevy::camera::visibility::RenderLayers;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::prelude::*;

/// The render layer of the viewmodel.
pub const VIEWMODEL_LAYER: usize = 1;

/// Scale for a world light `d` metres from the camera: 0 within `near`,
/// rising to 1 at `near + span`. The world's point lights also light the
/// rifle and arms, which sit at the camera, whatever their render layers
/// (tried in Bevy 0.20: an enemy post's light turned them pink and passing
/// bolts' flashes green while the world around stayed white), so lights
/// fade out near the camera instead.
pub fn near_camera_dim(d: f32, near: f32, span: f32) -> f32 {
    ((d - near) / span.max(1e-3)).clamp(0.0, 1.0)
}

/// Height of the sight line above the rifle's origin.
pub const SIGHT_Y: f32 = 0.05;
/// The muzzle in the rifle's own space (-Z forward).
pub const MUZZLE: Vec3 = Vec3::new(0.0, 0.006, -0.47);

/// Rifle pose at the hip, in the viewmodel camera's space.
pub fn hip_pose() -> Transform {
    Transform::from_xyz(0.14, -0.15, -0.44).with_rotation(Quat::from_euler(EulerRot::YXZ, 0.04, 0.01, 0.0))
}

/// Rifle pose aimed: the sight line on the screen centre.
pub fn ads_pose() -> Transform {
    Transform::from_xyz(0.0, -SIGHT_Y, -0.3)
}

/// Rifle pose while sprinting (lowered and turned in).
pub fn sprint_pose() -> Transform {
    Transform::from_xyz(0.1, -0.22, -0.36).with_rotation(Quat::from_euler(EulerRot::YXZ, 0.65, -0.35, 0.25))
}

/// Blends two poses.
pub fn blend(a: &Transform, b: &Transform, f: f32) -> Transform {
    Transform {
        translation: a.translation.lerp(b.translation, f),
        rotation: a.rotation.slerp(b.rotation, f),
        scale: a.scale.lerp(b.scale, f),
    }
}

/// Smooth 0-1 easing.
pub fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The base pose for an aim amount (0 hip, 1 aimed) and sprint amount.
pub fn base_pose(ads: f32, sprint: f32) -> Transform {
    let aimed = blend(&hip_pose(), &ads_pose(), smoothstep(ads));
    blend(&aimed, &sprint_pose(), smoothstep(sprint))
}

/// Where the muzzle appears, as a point in the world camera's space: the
/// viewmodel's muzzle with its screen position carried over from the
/// viewmodel field of view to the world's (both vertical, radians).
pub fn muzzle_in_view(ads: f32, viewmodel_fov: f32, world_fov: f32) -> Vec3 {
    carry_over(base_pose(ads, 0.0).transform_point(MUZZLE), viewmodel_fov, world_fov)
}

/// A point in the viewmodel camera's space moved so it shows at the same
/// screen position through the world camera's field of view (both
/// vertical, radians).
pub fn carry_over(p: Vec3, viewmodel_fov: f32, world_fov: f32) -> Vec3 {
    let k = (world_fov * 0.5).tan() / (viewmodel_fov * 0.5).tan().max(1e-4);
    Vec3::new(p.x * k, p.y * k, p.z)
}

/// The rifle's root; its transform is the animated pose.
#[derive(Component, Debug, Clone, Copy)]
pub struct ViewmodelRoot;

/// The muzzle flash mesh, shown for a moment after each shot.
#[derive(Component, Debug, Clone, Copy)]
pub struct MuzzleFlash;

/// A light on the viewmodel layer for the flash.
#[derive(Component, Debug, Clone, Copy)]
pub struct MuzzleLight;

/// Spawns the rifle under `parent` (the viewmodel camera).
pub fn spawn_rifle(
    commands: &mut Commands,
    parent: Entity,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    let layer = RenderLayers::layer(VIEWMODEL_LAYER);
    let metal = materials.add(StandardMaterial {
        base_color: Color::srgb(0.07, 0.075, 0.08),
        metallic: 0.6,
        perceptual_roughness: 0.45,
        ..default()
    });
    let grip = materials.add(StandardMaterial {
        base_color: Color::srgb(0.16, 0.13, 0.11),
        perceptual_roughness: 0.8,
        ..default()
    });
    let lens = materials.add(StandardMaterial {
        base_color: Color::srgb(0.35, 0.36, 0.38),
        metallic: 0.8,
        perceptual_roughness: 0.3,
        ..default()
    });
    let flash = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.4, 0.2),
        emissive: LinearRgba::rgb(1.0, 0.35, 0.15) * 15_000.0,
        ..default()
    });
    // (size, centre, rotation about X in radians, material)
    let parts: [(Vec3, Vec3, f32, &Handle<StandardMaterial>); 10] = [
        (Vec3::new(0.046, 0.062, 0.30), Vec3::new(0.0, 0.0, -0.06), 0.0, &metal),
        (Vec3::new(0.032, 0.036, 0.20), Vec3::new(0.0, 0.006, -0.31), 0.0, &metal),
        (Vec3::new(0.022, 0.022, 0.05), Vec3::new(0.0, 0.006, -0.44), 0.0, &metal),
        (Vec3::new(0.075, 0.022, 0.032), Vec3::new(-0.058, -0.004, -0.13), 0.0, &metal),
        (Vec3::new(0.03, 0.095, 0.036), Vec3::new(0.0, -0.068, 0.035), 0.3, &grip),
        (Vec3::new(0.02, 0.026, 0.1), Vec3::new(0.0, -0.004, 0.12), 0.0, &metal),
        (Vec3::new(0.012, 0.03, 0.09), Vec3::new(-0.029, 0.03, -0.1), 0.0, &lens),
        (Vec3::new(0.0035, 0.02, 0.004), Vec3::new(0.0, 0.04, -0.38), 0.0, &metal),
        (Vec3::new(0.005, 0.024, 0.005), Vec3::new(-0.016, 0.042, -0.02), 0.0, &metal),
        (Vec3::new(0.005, 0.024, 0.005), Vec3::new(0.016, 0.042, -0.02), 0.0, &metal),
    ];
    let root = commands
        .spawn((ViewmodelRoot, hip_pose(), Visibility::default(), layer.clone()))
        .with_children(|r| {
            for (size, center, pitch, material) in parts {
                r.spawn((
                    Mesh3d(meshes.add(Cuboid::new(size.x, size.y, size.z))),
                    MeshMaterial3d(material.clone()),
                    Transform::from_translation(center).with_rotation(Quat::from_rotation_x(pitch)),
                    layer.clone(),
                    NotShadowCaster,
                    NotShadowReceiver,
                ));
            }
            r.spawn((
                MuzzleFlash,
                Mesh3d(meshes.add(Sphere::new(0.5))),
                MeshMaterial3d(flash),
                Transform::from_translation(MUZZLE + Vec3::new(0.0, 0.0, -0.04)).with_scale(Vec3::new(0.05, 0.05, 0.1)),
                Visibility::Hidden,
                layer.clone(),
                NotShadowCaster,
                NotShadowReceiver,
            ));
            r.spawn((
                MuzzleLight,
                PointLight {
                    color: Color::srgb(1.0, 0.45, 0.25),
                    intensity: 0.0,
                    range: 1.5,
                    shadow_maps_enabled: false,
                    ..default()
                },
                Transform::from_translation(MUZZLE + Vec3::new(0.0, 0.05, 0.05)),
                layer.clone(),
            ));
        })
        .id();
    commands.entity(parent).add_child(root);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aimed_sight_line_is_on_the_screen_centre() {
        let pose = ads_pose();
        let front = pose.transform_point(Vec3::new(0.0, SIGHT_Y, -0.38));
        let rear = pose.transform_point(Vec3::new(0.0, SIGHT_Y, -0.02));
        assert!(front.x.abs() < 1e-6 && front.y.abs() < 1e-6 && rear.y.abs() < 1e-6);
        assert!(front.z < rear.z && rear.z < 0.0, "in front of the eye");
    }

    #[test]
    fn muzzle_screen_position_carries_over_between_fovs() {
        let vm = 50f32.to_radians();
        let world = 59f32.to_radians();
        let hip = muzzle_in_view(0.0, vm, world);
        let p = base_pose(0.0, 0.0).transform_point(MUZZLE);
        // Same projected position: x / (-z * tan(fov / 2)) matches.
        let proj = |q: Vec3, fov: f32| q.x / (-q.z * (fov * 0.5).tan());
        assert!((proj(hip, world) - proj(p, vm)).abs() < 1e-5);
        assert!(hip.x > 0.0 && hip.y < 0.0 && hip.z < 0.0, "lower right, in front: {hip}");
        let aimed = muzzle_in_view(1.0, vm, world);
        assert!(aimed.x.abs() < 1e-3, "aimed muzzle on the centre line: {aimed}");
    }
}
