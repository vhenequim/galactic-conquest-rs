//! The map's ground: [`battle_scene::TerrainRender`] drawn with a small
//! extension of the standard material (`terrain.wesl`).
//!
//! * Texture layers (up to 16) go into one texture array, resized to a
//!   common size. Each layer's projection is [`TerrainLayer::uv`], passed
//!   to the shader as an affine map of the world position, so the shader
//!   follows whatever projection the scene uses.
//! * The per-vertex blend weights are laid out as a weight texture over the
//!   terrain lattice (four layers per RGBA layer of a texture array) and
//!   sampled at the vertex's terrain-wide UV, so blending is bilinear
//!   between lattice points. Vertices of cut patches use the lattice
//!   weights where they stand.
//! * The baked light goes into the vertex colour, scaled so the map's
//!   brightest value is white and mixed toward white by
//!   [`BAKED_LIGHT_MIX`]: the dynamic sun already casts the building
//!   shadows, the baked light adds the soft darkening around them.

use battle_scene::{RenderData, TerrainLayer, TerrainRender};
use bevy::asset::RenderAssetUsages;
use bevy::color::ColorToComponents;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::math::Vec4;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension,
};
use bevy::shader::ShaderRef;

use crate::scenery::mip_chain;

/// Most layers the shader blends.
pub const MAX_LAYERS: usize = 16;
/// How much of the baked light's darkening is kept (0 none, 1 all).
pub const BAKED_LIGHT_MIX: f32 = 0.5;
/// Largest side of a layer in the texture array, pixels.
const MAX_LAYER_SIZE: u32 = 512;

/// The terrain material.
pub type TerrainMaterial = ExtendedMaterial<StandardMaterial, TerrainExtension>;

/// The terrain's own shader data.
#[derive(Asset, AsBindGroup, TypePath, Debug, Clone)]
pub struct TerrainExtension {
    #[uniform(100)]
    pub params: TerrainParams,
    #[texture(101, dimension = "2d_array")]
    #[sampler(102)]
    pub layers: Handle<Image>,
    #[texture(103, dimension = "2d_array")]
    #[sampler(104)]
    pub weights: Handle<Image>,
    #[texture(105)]
    #[sampler(106)]
    pub detail: Handle<Image>,
}

/// Uniforms of `terrain.wesl`.
#[derive(ShaderType, Debug, Clone, Copy)]
pub struct TerrainParams {
    pub layer_count: u32,
    pub weight_side: f32,
    pub detail_scale: f32,
    pub detail_strength: f32,
    /// Two rows per layer: `u = row0 . (x, y, z, 1)`, `v = row1 . (x, y, z, 1)`.
    pub uv: [Vec4; 2 * MAX_LAYERS],
}

impl MaterialExtension for TerrainExtension {
    fn fragment_shader() -> ShaderRef {
        "embedded://battle/terrain.wesl".into()
    }
}

/// Registers the terrain material and its shader.
pub struct TerrainPlugin;

impl Plugin for TerrainPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "terrain.wesl");
        app.add_plugins(MaterialPlugin::<TerrainMaterial>::default());
    }
}

/// A layer's projection as two affine rows (it is linear in the world
/// position by construction).
pub fn layer_rows(layer: &TerrainLayer) -> [Vec4; 2] {
    let o = layer.uv([0.0; 3]);
    let x = layer.uv([1.0, 0.0, 0.0]);
    let y = layer.uv([0.0, 1.0, 0.0]);
    let z = layer.uv([0.0, 0.0, 1.0]);
    let row = |k: usize| Vec4::new(x[k] - o[k], y[k] - o[k], z[k] - o[k], o[k]);
    [row(0), row(1)]
}

/// Lattice points along a side: the heightfield's when given, else the
/// square root of the vertex count when it is a square.
pub fn lattice_side(t: &TerrainRender, heightfield_columns: Option<usize>) -> Option<usize> {
    if let Some(c) = heightfield_columns.filter(|&c| c >= 2 && c * c <= t.positions.len()) {
        return Some(c);
    }
    let n = t.positions.len();
    let s = (n as f64).sqrt().round() as usize;
    (s >= 2 && s * s == n).then_some(s)
}

/// The weight texture: `ceil(layers / 4)` RGBA layers of `side` x `side`
/// texels, texel `(round(u * (side - 1)), round(v * (side - 1)))` holding
/// the weights of the lattice vertex with terrain UV `(u, v)`.
pub fn weight_texels(t: &TerrainRender, side: usize) -> (usize, Vec<u8>) {
    let n = t.layers.len().clamp(1, MAX_LAYERS);
    let stride = t.layers.len().max(1);
    let pages = n.div_ceil(4);
    let mut data = vec![0u8; pages * side * side * 4];
    let lattice = (side * side).min(t.positions.len()).min(t.uvs.len());
    for v in 0..lattice {
        let uv = t.uvs[v];
        if !(uv[0].is_finite() && uv[1].is_finite()) {
            continue;
        }
        let x = (uv[0].clamp(0.0, 1.0) * (side - 1) as f32).round() as usize;
        let y = (uv[1].clamp(0.0, 1.0) * (side - 1) as f32).round() as usize;
        for l in 0..n {
            let w = t.weights.get(v * stride + l).copied().unwrap_or(if l == 0 { 255 } else { 0 });
            let (page, channel) = (l / 4, l % 4);
            data[((page * side + y) * side + x) * 4 + channel] = w;
        }
    }
    (pages, data)
}

/// Bilinear resize of an RGBA8 image.
pub fn resize(width: u32, height: u32, rgba: &[u8], to: u32) -> Vec<u8> {
    if width == to && height == to {
        return rgba.to_vec();
    }
    let (w, h) = (width as usize, height as usize);
    let n = to as usize;
    let mut out = vec![0u8; n * n * 4];
    for y in 0..n {
        let fy = ((y as f32 + 0.5) * h as f32 / n as f32 - 0.5).clamp(0.0, (h - 1) as f32);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let y1 = (y0 + 1).min(h - 1);
        for x in 0..n {
            let fx = ((x as f32 + 0.5) * w as f32 / n as f32 - 0.5).clamp(0.0, (w - 1) as f32);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let x1 = (x0 + 1).min(w - 1);
            for c in 0..4 {
                let p = |xx: usize, yy: usize| f32::from(rgba[(yy * w + xx) * 4 + c]);
                let top = p(x0, y0) * (1.0 - tx) + p(x1, y0) * tx;
                let bottom = p(x0, y1) * (1.0 - tx) + p(x1, y1) * tx;
                out[(y * n + x) * 4 + c] = (top * (1.0 - ty) + bottom * ty).round() as u8;
            }
        }
    }
    out
}

fn sampler(repeat: bool, linear_mips: bool) -> ImageSampler {
    let mode = if repeat { ImageAddressMode::Repeat } else { ImageAddressMode::ClampToEdge };
    ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: mode,
        address_mode_v: mode,
        address_mode_w: mode,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: if linear_mips { 16 } else { 1 },
        ..default()
    })
}

fn array_image(size: u32, layers: u32, mips: u32, data: Vec<u8>, srgb: bool, repeat: bool) -> Image {
    let extent = Extent3d { width: size, height: size, depth_or_array_layers: layers };
    let format = if srgb { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm };
    let mut image = Image::new_uninit(extent, TextureDimension::D2, format, RenderAssetUsages::RENDER_WORLD);
    image.texture_descriptor.mip_level_count = mips;
    image.data = Some(data);
    image.sampler = sampler(repeat, mips > 1);
    image.texture_view_descriptor =
        Some(TextureViewDescriptor { dimension: Some(TextureViewDimension::D2Array), ..default() });
    image
}

/// The terrain's mesh and material, or `None` without terrain.
pub fn build(
    render: &RenderData,
    heightfield_columns: Option<usize>,
    images: &mut Assets<Image>,
) -> Option<(Mesh, TerrainMaterial)> {
    let t = render.terrain.as_ref()?;
    let n = t.positions.len();
    if n == 0 || t.indices.len() < 3 {
        return None;
    }
    let side = lattice_side(t, heightfield_columns)?;

    // Mesh: positions, normals, terrain-wide UVs, baked light as colour.
    let max_light = t.light.iter().flat_map(|l| l.iter().copied()).max().unwrap_or(255).max(1) as f32;
    let colors: Vec<[f32; 4]> = (0..n)
        .map(|i| {
            let l = t.light.get(i).copied().unwrap_or([255; 3]);
            let c = l.map(|v| 1.0 + (f32::from(v) / max_light - 1.0) * BAKED_LIGHT_MIX);
            Color::srgb(c[0], c[1], c[2]).to_linear().to_f32_array()
        })
        .collect();
    let indices: Vec<u32> = t
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|tri| tri.iter().all(|&i| (i as usize) < n))
        .flatten()
        .copied()
        .collect();
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, t.positions.clone());
    let uvs: Vec<[f32; 2]> = (0..n).map(|i| t.uvs.get(i).copied().unwrap_or([0.0; 2])).collect();
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(Indices::U32(indices));
    if t.normals.len() == n {
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, t.normals.clone());
    } else {
        mesh.compute_normals();
    }

    // Layer textures, resized to the largest (at most MAX_LAYER_SIZE).
    let layers: Vec<&TerrainLayer> = t.layers.iter().take(MAX_LAYERS).collect();
    let textures: Vec<Option<&battle_scene::Texture>> = layers
        .iter()
        .map(|l| l.texture.as_ref().and_then(|k| render.textures.get(k)))
        .map(|tex| tex.filter(|t| t.width > 0 && t.height > 0 && t.rgba.len() == (t.width * t.height * 4) as usize))
        .collect();
    let size = textures
        .iter()
        .flatten()
        .map(|t| t.width.max(t.height))
        .max()
        .unwrap_or(4)
        .next_power_of_two()
        .min(MAX_LAYER_SIZE);
    let mut data = Vec::new();
    let mut mips = 1;
    for tex in textures.iter().copied().chain(std::iter::once(None)).take(layers.len().max(1)) {
        let rgba = match tex {
            Some(t) => resize(t.width, t.height, &t.rgba, size),
            // A missing layer is plain sand.
            None => [200u8, 170, 130, 255].repeat((size * size) as usize),
        };
        let (levels, chain) = mip_chain(size, size, &rgba);
        mips = levels;
        data.extend_from_slice(&chain);
    }
    let layer_count = layers.len().max(1) as u32;
    let layer_image = images.add(array_image(size, layer_count, mips, data, true, true));

    let (pages, texels) = weight_texels(t, side);
    let weight_image = images.add(array_image(side as u32, pages as u32, 1, texels, false, false));

    let detail = t.detail_texture.as_ref().and_then(|k| render.textures.get(k));
    let detail_image = match detail.and_then(|d| crate::scenery::image_from_texture(d, false).ok()) {
        Some(img) => images.add(img),
        None => images.add(crate::scenery::solid_image([128, 128, 128, 255])),
    };

    let mut uv = [Vec4::ZERO; 2 * MAX_LAYERS];
    for (i, l) in layers.iter().enumerate() {
        let [a, b] = layer_rows(l);
        uv[2 * i] = a;
        uv[2 * i + 1] = b;
    }
    let material = ExtendedMaterial {
        base: StandardMaterial { perceptual_roughness: 0.95, reflectance: 0.2, ..default() },
        extension: TerrainExtension {
            params: TerrainParams {
                layer_count: layers.len() as u32,
                weight_side: side as f32,
                detail_scale: if detail.is_some() { 2.0 } else { 0.0 },
                detail_strength: 0.35,
                uv,
            },
            layers: layer_image,
            weights: weight_image,
            detail: detail_image,
        },
    };
    Some((mesh, material))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_projection_rows_reproduce_the_scene_uv() {
        let layer = TerrainLayer { name: "a".into(), texture: None, detail: None, scale: 8.0 };
        let [a, b] = layer_rows(&layer);
        for p in [[0.0, 0.0, 0.0], [12.5, 3.0, -7.0], [-100.0, 0.0, 250.0]] {
            let want = layer.uv(p);
            let q = Vec4::new(p[0], p[1], p[2], 1.0);
            assert!((a.dot(q) - want[0]).abs() < 1e-4 && (b.dot(q) - want[1]).abs() < 1e-4, "{p:?}");
        }
    }

    #[test]
    fn weights_land_on_their_lattice_texels() {
        let scene = battle_scene::test_arena();
        let mut t = scene.render.terrain.clone().unwrap();
        // Two layers: the second weighs 255 at one vertex.
        let side = lattice_side(&t, scene.heightfield().map(|h| h.columns)).unwrap();
        assert_eq!(side * side, t.positions.len());
        t.layers.push(TerrainLayer { name: "b".into(), texture: None, detail: None, scale: 4.0 });
        t.weights = t.weights.iter().flat_map(|&w| [w, 255 - w]).collect();
        let v = 3 * side + 5;
        t.weights[2 * v] = 0;
        t.weights[2 * v + 1] = 255;
        let (pages, texels) = weight_texels(&t, side);
        assert_eq!(pages, 1);
        let uv = t.uvs[v];
        let (x, y) = ((uv[0] * (side - 1) as f32).round() as usize, (uv[1] * (side - 1) as f32).round() as usize);
        assert_eq!(&texels[(y * side + x) * 4..][..2], &[0, 255]);
        assert_eq!(&texels[0..2], &[255, 0]);
        // Weights per texel still sum to 255.
        assert!(texels.chunks(4).all(|c| u32::from(c[0]) + u32::from(c[1]) == 255));
    }

    #[test]
    fn resize_keeps_flat_colours_and_sizes() {
        let img = [10u8, 20, 30, 255].repeat(16 * 8);
        let out = resize(16, 8, &img, 32);
        assert_eq!(out.len(), 32 * 32 * 4);
        assert!(out.chunks(4).all(|c| c == [10, 20, 30, 255]));
    }
}
