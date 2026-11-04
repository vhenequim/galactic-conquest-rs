//! Drawing a battle map: [`battle_scene::RenderData`] into Bevy meshes,
//! materials and images, the sky, and the map's lights.
//!
//! * Every model part becomes one mesh and one material, made once and
//!   shared by all instances of the model, so Bevy batches them. Alpha
//!   tested parts use [`AlphaMode::Mask`], blended ones
//!   [`AlphaMode::Blend`], additive ones [`AlphaMode::Add`]; double-sided
//!   parts are not culled; glowing parts are unlit.
//! * The terrain is [`crate::terrain`]'s material.
//! * The sky dome and the ships crossing the sky ([`SkyObject`]) are drawn
//!   around the camera, scaled out to [`SKY_RADIUS`], without fog or
//!   shadows, as the game draws them behind everything.
//! * Lights come from [`Atmosphere`]: the sun with cascaded shadows, the
//!   fill lights, and the global ambient (the mean of its top and bottom
//!   colours). [`LIGHT_UNIT`] maps the game's light level 1 to an
//!   illuminance under the camera's exposure.
//!
//! Bad data never panics: a part that does not convert is skipped.

use std::collections::BTreeMap;
use std::f32::consts::TAU;

use battle_scene::{Material, MeshPart, RenderData, Texture};
use bevy::asset::RenderAssetUsages;
use bevy::color::ColorToComponents;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::light::{CascadeShadowConfigBuilder, GlobalAmbientLight, NotShadowCaster, NotShadowReceiver};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, Face, TextureDimension, TextureFormat};

use crate::atmosphere::{Atmosphere, SkyObject};
use crate::camera::WorldCamera;
use crate::colliders::pose_parts;
use crate::terrain::TerrainMaterial;

/// Radius the sky dome is drawn at, metres (inside the camera's far plane).
pub const SKY_RADIUS: f32 = 5000.0;
/// Illuminance of a light of level 1, lux: about twice what makes a white
/// surface facing it reach 1.0 under the default exposure (EV100 9.7), so
/// the sun-lit sand is bright after tone mapping, as in the game.
pub const LIGHT_UNIT: f32 = 6000.0;
/// Ambient brightness of a level-1 ambient, cd/m^2, on the same scale.
pub const AMBIENT_UNIT: f32 = 2000.0;

/// A box-filtered mip chain of an RGBA8 image: the level count and every
/// level one after the other, largest first.
pub fn mip_chain(width: u32, height: u32, rgba: &[u8]) -> (u32, Vec<u8>) {
    let mut data = rgba.to_vec();
    let (mut w, mut h) = (width as usize, height as usize);
    let mut start = 0usize;
    let mut levels = 1u32;
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut next = Vec::with_capacity(nw * nh * 4);
        for y in 0..nh {
            for x in 0..nw {
                let xs = [(2 * x).min(w - 1), (2 * x + 1).min(w - 1)];
                let ys = [(2 * y).min(h - 1), (2 * y + 1).min(h - 1)];
                for c in 0..4 {
                    let mut sum = 0u32;
                    for yy in ys {
                        for xx in xs {
                            sum += u32::from(data[start + (yy * w + xx) * 4 + c]);
                        }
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

/// A repeating, mipmapped image from a texture; `srgb` for colour maps.
pub fn image_from_texture(tex: &Texture, srgb: bool) -> Result<Image, String> {
    let want = u64::from(tex.width) * u64::from(tex.height) * 4;
    if tex.width == 0 || tex.height == 0 || want != tex.rgba.len() as u64 {
        return Err(format!("texture is {}x{} but holds {} bytes", tex.width, tex.height, tex.rgba.len()));
    }
    let (levels, data) = mip_chain(tex.width, tex.height, &tex.rgba);
    let format = if srgb { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm };
    let size = Extent3d { width: tex.width, height: tex.height, depth_or_array_layers: 1 };
    let mut image = Image::new_uninit(size, TextureDimension::D2, format, RenderAssetUsages::RENDER_WORLD);
    image.texture_descriptor.mip_level_count = levels;
    image.data = Some(data);
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        address_mode_w: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 8,
        ..default()
    });
    Ok(image)
}

/// A 1 x 1 image of one colour.
pub fn solid_image(rgba: [u8; 4]) -> Image {
    image_from_texture(&Texture { width: 1, height: 1, rgba: rgba.to_vec() }, false).expect("1x1 image")
}

/// A mesh from a part: positions, normals (computed when missing), UVs,
/// vertex colours (unless all black or all white) and the triangles whose
/// indices are in range. `None` when nothing is left.
pub fn mesh_from_part(part: &MeshPart) -> Option<Mesh> {
    let n = part.positions.len();
    if n == 0 {
        return None;
    }
    let positions: Vec<[f32; 3]> =
        part.positions.iter().map(|p| if p.iter().all(|c| c.is_finite()) { *p } else { [0.0; 3] }).collect();
    let indices: Vec<u32> = part
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|t| t.iter().all(|&i| (i as usize) < n))
        .flatten()
        .copied()
        .collect();
    if indices.is_empty() {
        return None;
    }
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    if part.uvs.len() == n {
        let uvs: Vec<[f32; 2]> =
            part.uvs.iter().map(|uv| if uv.iter().all(|c| c.is_finite()) { *uv } else { [0.0; 2] }).collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    }
    let useful = |c: &&[u8; 4]| c[..3] != [0, 0, 0] && c[..3] != [255, 255, 255];
    if part.colors.len() == n && part.colors.iter().any(|c| useful(&c)) {
        let colors: Vec<[f32; 4]> =
            part.colors.iter().map(|c| Color::srgba_u8(c[0], c[1], c[2], c[3]).to_linear().to_f32_array()).collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    }
    mesh.insert_indices(Indices::U32(indices));
    if part.normals.len() == n && part.normals.iter().all(|v| v.iter().all(|c| c.is_finite())) {
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, part.normals.clone());
    } else {
        mesh.compute_normals();
    }
    Some(mesh)
}

/// The Bevy material for a scene material and its uploaded texture.
pub fn standard_material(m: &Material, texture: Option<Handle<Image>>) -> StandardMaterial {
    let c = if m.color == [0, 0, 0, 0] { [255; 4] } else { m.color };
    let alpha_mode = if m.additive {
        AlphaMode::Add
    } else if m.transparent {
        AlphaMode::Blend
    } else if m.alpha_mask {
        AlphaMode::Mask(0.5)
    } else {
        AlphaMode::Opaque
    };
    StandardMaterial {
        base_color: Color::srgba_u8(c[0], c[1], c[2], c[3]),
        base_color_texture: texture,
        alpha_mode,
        double_sided: m.double_sided,
        cull_mode: if m.double_sided { None } else { Some(Face::Back) },
        unlit: m.glow || m.additive,
        perceptual_roughness: 0.85,
        reflectance: 0.15,
        ..default()
    }
}

/// Uploads textures once and shares them.
#[derive(Default)]
pub struct TextureCache {
    images: BTreeMap<String, Option<Handle<Image>>>,
}

impl TextureCache {
    /// The image for a texture key of `textures`, uploaded on first use.
    pub fn get(
        &mut self,
        key: Option<&str>,
        textures: &BTreeMap<String, Texture>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let key = key?;
        self.images
            .entry(key.to_owned())
            .or_insert_with(|| {
                let tex = textures.get(key)?;
                image_from_texture(tex, true).map_err(|e| warn!("texture {key}: {e}")).ok().map(|i| images.add(i))
            })
            .clone()
    }
}

/// A model's drawable parts: one mesh and material each, and whether the
/// material is see-through (no shadow casting).
pub type ModelParts = Vec<(Handle<Mesh>, Handle<StandardMaterial>, bool)>;

/// Meshes and materials of a model set, built once per model.
pub fn build_models(
    render: &RenderData,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    cache: &mut TextureCache,
) -> BTreeMap<String, ModelParts> {
    let mut out = BTreeMap::new();
    for (name, model) in &render.models {
        let mut parts = Vec::new();
        for part in &model.parts {
            let Some(mesh) = mesh_from_part(part) else { continue };
            let tex = cache.get(part.material.texture.as_deref(), &render.textures, images);
            let mat = standard_material(&part.material, tex);
            let clear = !matches!(mat.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_));
            parts.push((meshes.add(mesh), materials.add(mat), clear));
        }
        out.insert(name.clone(), parts);
    }
    out
}

/// Marks the drawn map (instances and terrain).
#[derive(Component, Debug, Clone, Copy)]
pub struct Scenery;

/// A drawn instance: its index in the scene's render instances (command
/// posts find their model by it).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SceneryInstance(pub usize);

/// A sky dome, centred on the camera every frame.
#[derive(Component, Debug, Clone, Copy)]
pub struct SkyDome {
    pub scale: f32,
    /// The model's centre, which is put at the camera.
    pub centre: Vec3,
}

/// A ship crossing the sky: it circles the camera at `distance`.
#[derive(Component, Debug, Clone, Copy)]
pub struct SkyShip {
    pub angle: f32,
    /// Radians per second.
    pub rate: f32,
    pub height: f32,
    pub distance: f32,
}

/// What [`spawn_scenery`] made, for the log.
#[derive(Debug, Clone, Copy, Default)]
pub struct SceneryStats {
    pub instances: usize,
    pub parts: usize,
    pub meshes: usize,
    pub materials: usize,
}

/// Spawns every visible instance, the terrain and the sky.
#[allow(clippy::too_many_arguments)]
pub fn spawn_scenery(
    commands: &mut Commands,
    render: &RenderData,
    heightfield_columns: Option<usize>,
    atmosphere: &Atmosphere,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    terrain_materials: &mut Assets<TerrainMaterial>,
    images: &mut Assets<Image>,
) -> SceneryStats {
    let mut cache = TextureCache::default();
    let models = build_models(render, meshes, materials, images, &mut cache);
    let mut stats = SceneryStats {
        meshes: models.values().map(Vec::len).sum(),
        materials: models.values().map(Vec::len).sum(),
        ..default()
    };
    for (index, inst) in render.instances.iter().enumerate().filter(|(_, i)| i.visible) {
        let Some(parts) = inst.model.as_ref().and_then(|m| models.get(m)) else { continue };
        if parts.is_empty() {
            continue;
        }
        let (rot, pos) = pose_parts(&inst.pose);
        stats.instances += 1;
        commands
            .spawn((
                Scenery,
                SceneryInstance(index),
                Name::new(inst.name.clone()),
                Transform::from_translation(pos).with_rotation(rot),
                Visibility::default(),
            ))
            .with_children(|p| {
                for (mesh, mat, clear) in parts {
                    let mut e = p.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(mat.clone())));
                    if *clear {
                        e.insert(NotShadowCaster);
                    }
                    stats.parts += 1;
                }
            });
    }

    if let Some((mesh, material)) = crate::terrain::build(render, heightfield_columns, images) {
        commands.spawn((
            Scenery,
            Name::new("terrain"),
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(terrain_materials.add(material)),
            Transform::default(),
        ));
    }

    // The sky: domes around the camera, ships circling it.
    for name in &render.sky {
        let Some(model) = render.models.get(name) else { continue };
        let is_object = atmosphere.sky_objects.iter().any(|o| o.geometry.eq_ignore_ascii_case(name));
        if is_object {
            continue;
        }
        let radius = model.bounds[3].max(0.01);
        let scale = SKY_RADIUS / radius;
        let centre = Vec3::new(model.bounds[0], model.bounds[1], model.bounds[2]);
        spawn_sky_model(commands, render, name, materials, meshes, images, &mut cache, |e| {
            e.insert((SkyDome { scale, centre }, Transform::from_scale(Vec3::splat(scale))));
        });
    }
    for (k, obj) in atmosphere.sky_objects.iter().enumerate() {
        let key = obj.geometry.to_ascii_lowercase();
        if !render.models.contains_key(&key) {
            continue;
        }
        for i in 0..obj.count {
            let f = if obj.count > 1 { i as f32 / (obj.count - 1) as f32 } else { 0.5 };
            let ship = sky_ship(obj, k, i, f);
            spawn_sky_model(commands, render, &key, materials, meshes, images, &mut cache, |e| {
                e.insert((ship, Transform::default()));
            });
        }
    }
    stats
}

/// Where a sky ship starts and how fast it goes: spread around the sky,
/// heights and speeds across their ranges.
pub fn sky_ship(obj: &SkyObject, kind: usize, index: u32, f: f32) -> SkyShip {
    let height = obj.height[0] + (obj.height[1] - obj.height[0]) * f;
    let speed = obj.speed[0] + (obj.speed[1] - obj.speed[0]) * (1.0 - f);
    let distance = obj.distance.max(100.0);
    SkyShip { angle: (kind as f32 * 1.7 + index as f32 * 2.4) % TAU, rate: speed / distance, height, distance }
}

#[allow(clippy::too_many_arguments)]
fn spawn_sky_model(
    commands: &mut Commands,
    render: &RenderData,
    name: &str,
    materials: &mut Assets<StandardMaterial>,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
    cache: &mut TextureCache,
    extra: impl FnOnce(&mut EntityCommands),
) {
    let Some(model) = render.models.get(name) else { return };
    let mut e = commands.spawn((Name::new(format!("sky {name}")), Visibility::default()));
    extra(&mut e);
    e.with_children(|p| {
        for part in &model.parts {
            let Some(mesh) = mesh_from_part(part) else { continue };
            let tex = cache.get(part.material.texture.as_deref(), &render.textures, images);
            let mut mat = standard_material(&part.material, tex);
            mat.unlit = true;
            mat.fog_enabled = false;
            mat.cull_mode = None;
            p.spawn((Mesh3d(meshes.add(mesh)), MeshMaterial3d(materials.add(mat)), NotShadowCaster, NotShadowReceiver));
        }
    });
}

/// Keeps the sky around the camera and moves the ships.
#[allow(clippy::type_complexity)]
pub fn follow_sky(
    time: Res<Time>,
    camera: Query<&Transform, (With<WorldCamera>, Without<SkyDome>, Without<SkyShip>)>,
    mut domes: Query<(&SkyDome, &mut Transform), Without<SkyShip>>,
    mut ships: Query<(&mut SkyShip, &mut Transform), Without<SkyDome>>,
) {
    let Ok(cam) = camera.single() else { return };
    let eye = cam.translation;
    for (d, mut t) in &mut domes {
        t.translation = eye - d.centre * d.scale;
    }
    let dt = time.delta_secs();
    for (mut s, mut t) in &mut ships {
        s.angle = (s.angle + s.rate * dt) % TAU;
        let (sin, cos) = s.angle.sin_cos();
        let offset = Vec3::new(cos * s.distance, s.height, sin * s.distance);
        // Flying along the circle: forward is its tangent.
        let forward = Vec3::new(-sin, 0.0, cos) * s.rate.signum();
        *t = Transform::from_translation(eye + offset).looking_to(-forward, Vec3::Y);
    }
}

/// The map's lights.
pub fn spawn_lights(commands: &mut Commands, a: &Atmosphere) {
    if let Some(sun) = a.sun {
        let c = sun.color;
        commands.spawn((
            Name::new("sun"),
            DirectionalLight {
                color: Color::linear_rgb(c[0], c[1], c[2]).with_luminance(1.0),
                illuminance: LIGHT_UNIT * c.iter().copied().fold(0.0, f32::max),
                shadow_maps_enabled: true,
                ..default()
            },
            CascadeShadowConfigBuilder {
                num_cascades: 4,
                minimum_distance: 0.1,
                first_cascade_far_bound: 12.0,
                maximum_distance: 220.0,
                overlap_proportion: 0.2,
            }
            .build(),
            Transform::default().looking_to(sun.direction, Vec3::Y),
            bevy::camera::visibility::RenderLayers::from_layers(&[0, crate::viewmodel::VIEWMODEL_LAYER]),
        ));
    }
    for (i, l) in a.fill.iter().enumerate() {
        let c = l.color;
        let up = if l.direction.y.abs() > 0.99 { Vec3::X } else { Vec3::Y };
        commands.spawn((
            Name::new(format!("fill light {i}")),
            DirectionalLight {
                color: Color::linear_rgb(c[0], c[1], c[2]).with_luminance(1.0),
                illuminance: LIGHT_UNIT * c.iter().copied().fold(0.0, f32::max),
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::default().looking_to(l.direction, up),
            bevy::camera::visibility::RenderLayers::from_layers(&[0, crate::viewmodel::VIEWMODEL_LAYER]),
        ));
    }
    let amb: Vec<f32> = (0..3).map(|i| (a.ambient_top[i] + a.ambient_bottom[i]) * 0.5).collect();
    let level = amb.iter().copied().fold(0.0, f32::max).max(1e-3);
    commands.insert_resource(GlobalAmbientLight {
        color: Color::linear_rgb(amb[0] / level, amb[1] / level, amb[2] / level),
        brightness: AMBIENT_UNIT * level,
        ..default()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_convert_and_bad_ones_are_refused() {
        let part = MeshPart {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 2, 0, 1, 9],
            ..Default::default()
        };
        let m = mesh_from_part(&part).expect("one good triangle");
        assert_eq!(m.indices().unwrap().len(), 3);
        assert!(m.attribute(Mesh::ATTRIBUTE_NORMAL).is_some());
        assert!(mesh_from_part(&MeshPart { indices: vec![0, 1, 5], ..part.clone() }).is_none());
        assert!(image_from_texture(&Texture { width: 2, height: 2, rgba: vec![0; 3] }, true).is_err());
        let (levels, data) = mip_chain(4, 2, &[10; 32]);
        assert_eq!((levels, data.len()), (3, (8 + 2 + 1) * 4));
    }

    #[test]
    fn material_flags_pick_the_alpha_mode() {
        let base = Material { color: [255; 4], ..Default::default() };
        assert_eq!(standard_material(&base, None).alpha_mode, AlphaMode::Opaque);
        let masked = standard_material(&Material { alpha_mask: true, double_sided: true, ..base.clone() }, None);
        assert_eq!(masked.alpha_mode, AlphaMode::Mask(0.5));
        assert!(masked.cull_mode.is_none());
        assert_eq!(
            standard_material(&Material { transparent: true, ..base.clone() }, None).alpha_mode,
            AlphaMode::Blend
        );
        assert_eq!(standard_material(&Material { additive: true, ..base }, None).alpha_mode, AlphaMode::Add);
    }

    #[test]
    fn sky_ships_spread_over_their_ranges() {
        let obj =
            SkyObject { geometry: "s".into(), count: 2, height: [350.0, 500.0], distance: 2500.0, speed: [30.0, 50.0] };
        let a = sky_ship(&obj, 0, 0, 0.0);
        let b = sky_ship(&obj, 0, 1, 1.0);
        assert_eq!((a.height, b.height), (350.0, 500.0));
        assert!((a.rate - 50.0 / 2500.0).abs() < 1e-6 && a.angle != b.angle);
    }
}
