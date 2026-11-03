//! A test arena behind a module boundary, until the real map replaces it:
//! everything outside this module only sees static colliders on the
//! [`Layer`](crate::physics::Layer)s, the [`PlayerSpawn`] resource and
//! dummies.
//!
//! From the spawn (0, 0, 20) looking along -Z: a shooting range with
//! dummies from 15 to 150 m and distance poles every 25 m, a backstop at
//! 200 m; crates and a low wall near the spawn; on the right a platform
//! with a 20 degree ramp and stairs (0.25 m steps); on the left a 1.3 m
//! block to mantle, a 2.6 m wall to jump and mantle, and a corridor with
//! a roofed part and a crawl space; a 5 cm thin wall for bolts.

use avian3d::prelude::*;
use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::light::GlobalAmbientLight;
use bevy::math::Affine2;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use crate::TuningRes;
use crate::dummy::{Behavior, DummyMeshes, setup_dummy_meshes, spawn_dummy};
use crate::physics::static_collider;
use crate::player::PlayerSpawn;

/// Where the player starts in the arena.
pub const SPAWN: Vec3 = Vec3::new(0.0, 0.0, 20.0);
/// Size of the visible ground, metres.
const GROUND: f32 = 600.0;
/// Metres covered by one repeat of the grid texture.
const GRID_TILE: f32 = 8.0;

/// Spawns the arena, its lights and dummies, and sets the spawn point.
pub struct ArenaPlugin;

impl Plugin for ArenaPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(PlayerSpawn { feet: SPAWN, yaw: 0.0 })
            .insert_resource(ClearColor(Color::srgb(0.55, 0.68, 0.86)))
            .insert_resource(GlobalAmbientLight { brightness: 250.0, ..default() })
            .add_systems(Startup, (setup_dummy_meshes, spawn_arena, spawn_dummies.after(setup_dummy_meshes)));
    }
}

/// A box with a collider: (centre, size, colour index, rotation).
type Block = (Vec3, Vec3, usize, Quat);

/// Every solid box of the arena.
pub fn blocks() -> Vec<Block> {
    let id = Quat::IDENTITY;
    let mut b: Vec<Block> = vec![
        // Crates and a low wall near the spawn.
        (Vec3::new(6.0, 0.5, 14.0), Vec3::splat(1.0), 0, id),
        (Vec3::new(7.1, 0.5, 14.3), Vec3::splat(1.0), 0, Quat::from_rotation_y(0.3)),
        (Vec3::new(6.5, 1.5, 14.1), Vec3::splat(1.0), 0, Quat::from_rotation_y(-0.2)),
        (Vec3::new(-6.0, 0.6, 12.0), Vec3::splat(1.2), 0, Quat::from_rotation_y(0.6)),
        (Vec3::new(3.0, 0.75, -12.0), Vec3::new(1.5, 1.5, 1.5), 0, id),
        (Vec3::new(-4.0, 0.55, 14.0), Vec3::new(4.0, 1.1, 0.4), 1, id),
        // Platform with a ramp and stairs.
        (Vec3::new(22.0, 1.25, 0.0), Vec3::new(6.0, 2.5, 8.0), 2, id),
        // Mantle: a 1.3 m block, a 2.6 m wall.
        (Vec3::new(-14.0, 0.65, 8.0), Vec3::new(3.0, 1.3, 2.0), 3, id),
        (Vec3::new(-14.0, 1.3, 0.0), Vec3::new(3.0, 2.6, 3.0), 3, id),
        // Corridor: two walls, a roof, a crawl space.
        (Vec3::new(-21.0, 1.5, -12.5), Vec3::new(0.4, 3.0, 15.0), 1, id),
        (Vec3::new(-18.6, 1.5, -12.5), Vec3::new(0.4, 3.0, 15.0), 1, id),
        (Vec3::new(-19.8, 3.1, -13.0), Vec3::new(2.8, 0.2, 6.0), 1, id),
        (Vec3::new(-19.8, 2.275, -18.0), Vec3::new(2.0, 1.45, 4.0), 1, id),
        // Long sight lines: cover walls, a backstop.
        (Vec3::new(10.0, 1.5, -45.0), Vec3::new(8.0, 3.0, 0.4), 1, id),
        (Vec3::new(-9.0, 1.5, -60.0), Vec3::new(0.4, 3.0, 20.0), 1, id),
        (Vec3::new(0.0, 6.0, -180.0), Vec3::new(120.0, 12.0, 1.0), 1, id),
        // A 5 cm wall.
        (Vec3::new(12.0, 1.5, 6.0), Vec3::new(0.05, 3.0, 4.0), 4, id),
    ];
    // Ramp up to the platform's +Z edge: 20 degrees, 3 m wide.
    let angle = 20f32.to_radians();
    let length = 2.5 / angle.sin();
    let t = 0.2;
    let centre = Vec3::new(22.0, 1.25 - t * 0.5 / angle.cos(), 4.0 + 0.5 * length * angle.cos());
    b.push((centre, Vec3::new(3.0, t, length), 2, Quat::from_rotation_x(angle)));
    // Stairs up to the platform's -X edge: ten 0.25 m steps, 0.35 m deep.
    for i in 0..10 {
        let top = 0.25 * (i + 1) as f32;
        let x0 = 19.0 - 0.35 * (10 - i) as f32;
        let w = 19.0 - x0;
        b.push((Vec3::new(x0 + w * 0.5, top * 0.5, 0.0), Vec3::new(w, top, 3.0), 4, id));
    }
    // Distance poles every 25 m on both sides of the range.
    for k in 1..=7 {
        let z = SPAWN.z - 25.0 * k as f32;
        for x in [-8.0, 8.0] {
            b.push((Vec3::new(x, 1.5, z), Vec3::new(0.15, 3.0, 0.15), 5 + k % 2, id));
        }
    }
    b
}

/// Dummies: (feet, yaw, behaviour).
pub fn dummies() -> Vec<(Vec3, f32, Behavior)> {
    vec![
        (Vec3::new(0.0, 0.0, 5.0), 0.0, Behavior::Stand),
        (Vec3::new(5.0, 0.0, -5.0), 0.0, Behavior::Strafe { amplitude: 3.0, speed: 5.25 }),
        (Vec3::new(-4.0, 0.0, -10.0), 0.0, Behavior::Bob { period: 3.0 }),
        (Vec3::new(0.0, 0.0, -30.0), 0.0, Behavior::Strafe { amplitude: 4.0, speed: 5.25 }),
        (Vec3::new(2.0, 0.0, -80.0), 0.0, Behavior::Stand),
        (Vec3::new(-3.0, 0.0, -130.0), 0.0, Behavior::Stand),
        (Vec3::new(28.0, 0.0, -22.0), 2.55, Behavior::Shooter),
    ]
}

fn spawn_arena(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let grid = images.add(grid_image());
    let ground = materials.add(StandardMaterial {
        base_color_texture: Some(grid),
        perceptual_roughness: 0.95,
        uv_transform: Affine2::from_scale(Vec2::splat(GROUND / GRID_TILE)),
        ..default()
    });
    commands.spawn((
        Name::new("ground"),
        Mesh3d(meshes.add(Plane3d::default().mesh().size(GROUND, GROUND))),
        MeshMaterial3d(ground),
        Transform::default(),
    ));
    // A half-space: a huge box would lose the controller's skin gap to
    // float precision.
    commands.spawn((
        Name::new("ground collider"),
        Transform::default(),
        static_collider(Collider::half_space(Vec3::Y), true, true),
    ));

    let palette = [
        Color::srgb(0.62, 0.42, 0.24),
        Color::srgb(0.58, 0.58, 0.6),
        Color::srgb(0.42, 0.5, 0.62),
        Color::srgb(0.55, 0.47, 0.4),
        Color::srgb(0.75, 0.73, 0.68),
        Color::srgb(0.85, 0.2, 0.15),
        Color::srgb(0.95, 0.95, 0.95),
    ];
    let mats: Vec<Handle<StandardMaterial>> = palette
        .iter()
        .map(|c| materials.add(StandardMaterial { base_color: *c, perceptual_roughness: 0.85, ..default() }))
        .collect();
    for (center, size, color, rot) in blocks() {
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::new(size.x, size.y, size.z))),
            MeshMaterial3d(mats[color.min(mats.len() - 1)].clone()),
            Transform::from_translation(center).with_rotation(rot),
            static_collider(Collider::cuboid(size.x, size.y, size.z), true, true),
        ));
    }

    commands.spawn((
        DirectionalLight { illuminance: 14_000.0, shadow_maps_enabled: true, ..default() },
        Transform::from_xyz(0.0, 0.0, 0.0).looking_to(Vec3::new(-0.45, -0.8, -0.35), Vec3::Y),
        bevy::camera::visibility::RenderLayers::from_layers(&[0, crate::viewmodel::VIEWMODEL_LAYER]),
    ));
}

fn spawn_dummies(
    mut commands: Commands,
    meshes: Res<DummyMeshes>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    tuning: Res<TuningRes>,
) {
    for (feet, yaw, behavior) in dummies() {
        spawn_dummy(&mut commands, &meshes, &mut materials, tuning.0.dummy.health, feet, yaw, behavior);
    }
}

/// The ground texture: sand with a line every metre and a stronger one
/// every 8 m, with mipmaps, repeating.
pub fn grid_image() -> Image {
    const N: usize = 256;
    let px_per_m = N as f32 / GRID_TILE;
    let mut rgba = vec![0u8; N * N * 4];
    for y in 0..N {
        for x in 0..N {
            let on = |v: usize, every: f32, width: f32| {
                let m = (v as f32 + 0.5) % every;
                m < width || m > every - width
            };
            let major = x < 2 || y < 2 || x >= N - 1 || y >= N - 1;
            let minor = on(x, px_per_m, 0.75) || on(y, px_per_m, 0.75);
            let noise = (((x * 7919 + y * 104_729) % 13) as f32 - 6.0) * 0.6;
            let (r, g, b) = if major {
                (120.0, 108.0, 92.0)
            } else if minor {
                (150.0, 138.0, 118.0)
            } else {
                (178.0 + noise, 164.0 + noise, 140.0 + noise)
            };
            let i = (y * N + x) * 4;
            rgba[i..i + 4].copy_from_slice(&[r as u8, g as u8, b as u8, 255]);
        }
    }
    let (levels, data) = mip_chain(N as u32, N as u32, &rgba);
    let size = Extent3d { width: N as u32, height: N as u32, depth_or_array_layers: 1 };
    let mut image =
        Image::new_uninit(size, TextureDimension::D2, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default());
    image.texture_descriptor.mip_level_count = levels;
    image.data = Some(data);
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 16,
        ..default()
    });
    image
}

/// A box-filtered mip chain of an RGBA8 image: the level count and every
/// level one after the other, largest first.
fn mip_chain(width: u32, height: u32, rgba: &[u8]) -> (u32, Vec<u8>) {
    let mut data = rgba.to_vec();
    let (mut w, mut h) = (width as usize, height as usize);
    let mut start = 0usize;
    let mut levels = 1u32;
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut next = Vec::with_capacity(nw * nh * 4);
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let mut sum = 0u32;
                    for (yy, xx) in [(2 * y, 2 * x), (2 * y, 2 * x + 1), (2 * y + 1, 2 * x), (2 * y + 1, 2 * x + 1)] {
                        let (yy, xx) = (yy.min(h - 1), xx.min(w - 1));
                        sum += u32::from(data[start + (yy * w + xx) * 4 + c]);
                    }
                    next.push(((sum + 2) / 4) as u8);
                }
            }
        }
        start = data.len();
        data.extend_from_slice(&next);
        (w, h) = (nw, nh);
        levels += 1;
    }
    (levels, data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collide::{CollisionWorld, ShapeWorld};

    /// The arena as a [`ShapeWorld`], to check its geometry without Bevy.
    fn world() -> ShapeWorld {
        let mut w = ShapeWorld::new();
        w.add_floor(0.0);
        for (c, s, _, r) in blocks() {
            w.add_box(c, s * 0.5, r);
        }
        w
    }

    #[test]
    fn spawn_is_clear_and_the_range_is_open() {
        let w = world();
        let body = crate::collide::Body { radius: 0.35, height: 1.9 };
        let mut contacts = Vec::new();
        w.contacts(body, SPAWN + Vec3::Y * 0.02, 0.0, &mut contacts);
        assert!(contacts.iter().all(|c| c.distance >= 0.0), "{contacts:?}");
        // Eye-level line from the spawn to the 100 m dummy is clear up to it.
        let eye = SPAWN + Vec3::Y * 1.8;
        let target = Vec3::new(2.0, 1.2, -80.0);
        let d = target - eye;
        assert!(w.ray(eye, d.normalize(), d.length()).is_none());
        // The backstop stops long shots.
        assert!(w.ray(eye, Vec3::NEG_Z, 400.0).is_some_and(|h| h.distance > 190.0));
    }

    #[test]
    fn grid_texture_has_a_full_mip_chain() {
        let img = grid_image();
        assert_eq!(img.texture_descriptor.mip_level_count, 9);
        let (levels, data) = mip_chain(4, 2, &[10; 32]);
        assert_eq!(levels, 3);
        assert_eq!(data.len(), (8 + 2 + 1) * 4);
    }
}
