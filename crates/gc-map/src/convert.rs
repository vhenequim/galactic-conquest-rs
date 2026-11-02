//! From [`gc_scene`] data to Bevy assets: poses to transforms, mesh parts to
//! meshes, textures to images, materials to [`StandardMaterial`]s.
//!
//! Bad data never panics: a part with no usable triangle or a texture whose
//! size does not match its pixels is refused with a [`ConvertError`], and
//! the caller skips it. Nothing here needs a GPU.

use bevy::asset::RenderAssetUsages;
use bevy::color::ColorToComponents;
use bevy::image::{Image, ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::math::{Affine2, Mat3, Mat4, Vec2, Vec3};
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};
use bevy::pbr::StandardMaterial;
use bevy::prelude::{AlphaMode, Color, Handle, Transform};
use bevy::render::render_resource::{Extent3d, Face, TextureDimension, TextureFormat};
use gc_scene::{Material, MeshPart, Pose, Texture};

/// Why a part or texture could not be converted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConvertError {
    #[error("mesh part has no vertices")]
    NoVertices,
    #[error("mesh part has no triangle with valid indices")]
    NoTriangles,
    #[error("texture is {width}x{height} but holds {len} bytes")]
    BadTexture { width: u32, height: u32, len: usize },
}

/// The pose's rotation as a [`Mat3`]: the contract stores it row-major
/// (`p' = rotation * p + translation`), glam stores columns.
pub fn pose_rotation(pose: &Pose) -> Mat3 {
    let r = pose.rotation;
    Mat3::from_cols(
        Vec3::new(r[0][0], r[1][0], r[2][0]),
        Vec3::new(r[0][1], r[1][1], r[2][1]),
        Vec3::new(r[0][2], r[1][2], r[2][2]),
    )
}

/// The pose as a [`Transform`] (rotation, any scale, translation). A
/// rotation that is not finite or is degenerate is dropped (identity), a
/// translation that is not finite becomes the origin.
pub fn pose_to_transform(pose: &Pose) -> Transform {
    let t = Vec3::from(pose.translation);
    let t = if t.is_finite() { t } else { Vec3::ZERO };
    let m = pose_rotation(pose);
    if !m.is_finite() || m.determinant().abs() < 1e-8 {
        return Transform::from_translation(t);
    }
    Transform::from_matrix(Mat4::from_mat3_translation(m, t))
}

/// A Bevy mesh from a part: positions, normals (computed when the part has
/// none), UVs, vertex colours (when not all black) and the triangles whose
/// three indices are in range.
pub fn mesh_from_part(part: &MeshPart) -> Result<Mesh, ConvertError> {
    let n = part.positions.len();
    if n == 0 {
        return Err(ConvertError::NoVertices);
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
        return Err(ConvertError::NoTriangles);
    }
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    if part.uvs.len() == n {
        let uvs: Vec<[f32; 2]> =
            part.uvs.iter().map(|uv| if uv.iter().all(|c| c.is_finite()) { *uv } else { [0.0; 2] }).collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    }
    if part.colors.len() == n && part.colors.iter().any(|c| c[0] != 0 || c[1] != 0 || c[2] != 0) {
        let colors: Vec<[f32; 4]> =
            part.colors.iter().map(|c| Color::srgba_u8(c[0], c[1], c[2], c[3]).to_linear().to_f32_array()).collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    }
    mesh.insert_indices(Indices::U32(indices));
    let normals_ok = part.normals.len() == n && part.normals.iter().all(|v| v.iter().all(|c| c.is_finite()));
    if normals_ok {
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, part.normals.clone());
    } else {
        mesh.compute_normals();
    }
    Ok(mesh)
}

/// Adds tangents for normal mapping; `false` when the mesh lacks UVs or
/// mikktspace fails (the caller then drops the normal map).
pub fn add_tangents(mesh: &mut Mesh) -> bool {
    mesh.attribute(Mesh::ATTRIBUTE_UV_0).is_some() && mesh.generate_tangents().is_ok()
}

/// A full mip chain of an RGBA8 image, box filtered: the number of levels
/// and every level's pixels one after the other, largest first.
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

/// A Bevy image from a texture, with mipmaps and a repeating, linearly
/// filtered sampler (the game's UVs leave 0..1 and scroll). `srgb` for
/// colour maps; normal maps are linear data.
pub fn image_from_texture(tex: &Texture, srgb: bool) -> Result<Image, ConvertError> {
    let bad = || ConvertError::BadTexture { width: tex.width, height: tex.height, len: tex.rgba.len() };
    let want = u64::from(tex.width) * u64::from(tex.height) * 4;
    if tex.width == 0 || tex.height == 0 || want != tex.rgba.len() as u64 {
        return Err(bad());
    }
    let (levels, data) = mip_chain(tex.width, tex.height, &tex.rgba);
    let format = if srgb { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm };
    let size = Extent3d { width: tex.width, height: tex.height, depth_or_array_layers: 1 };
    let mut image = Image::new_uninit(size, TextureDimension::D2, format, RenderAssetUsages::default());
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
        ..Default::default()
    });
    Ok(image)
}

/// Whether a "bump" texture holds tangent-space normals (mostly blue,
/// red and green around the middle) rather than a height map, which a
/// normal map slot would turn into noise.
pub fn looks_like_normal_map(tex: &Texture) -> bool {
    let px = tex.rgba.len() / 4;
    if px == 0 {
        return false;
    }
    let step = (px / 4096).max(1);
    let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
    for p in tex.rgba.as_chunks::<4>().0.iter().step_by(step) {
        r += u64::from(p[0]);
        g += u64::from(p[1]);
        b += u64::from(p[2]);
        n += 1;
    }
    let (r, g, b) = (r as f32 / n as f32, g as f32 / n as f32, b as f32 / n as f32);
    b > 170.0 && (r - 128.0).abs() < 45.0 && (g - 128.0).abs() < 45.0
}

/// UV units per second of a scrolling layer whose speed the data does not give.
pub const DEFAULT_SCROLL: [f32; 2] = [0.004, 0.0];

/// How a part looks, before any texture is uploaded.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub base_color: Color,
    pub alpha_mode: AlphaMode,
    pub double_sided: bool,
    pub unlit: bool,
    /// UV units per second, for animated layers.
    pub scroll: Option<Vec2>,
}

/// The [`Look`] of a contract material. An all-zero colour (an unfilled
/// default) is read as white.
pub fn look(m: &Material) -> Look {
    let c = if m.color == [0, 0, 0, 0] { [255; 4] } else { m.color };
    let base_color = Color::srgba_u8(c[0], c[1], c[2], c[3]);
    let alpha_mode = if m.additive {
        AlphaMode::Add
    } else if m.transparent {
        AlphaMode::Blend
    } else if m.alpha_mask {
        AlphaMode::Mask(0.5)
    } else {
        AlphaMode::Opaque
    };
    let scroll = m.scroll.map(|s| {
        let s = Vec2::from(s);
        if s == Vec2::ZERO || !s.is_finite() { Vec2::from(DEFAULT_SCROLL) } else { s }
    });
    Look { base_color, alpha_mode, double_sided: m.double_sided, unlit: m.glow, scroll }
}

/// The Bevy material for a look and its uploaded textures.
pub fn standard_material(
    look: &Look,
    texture: Option<Handle<bevy::image::Image>>,
    normal_map: Option<Handle<bevy::image::Image>>,
) -> StandardMaterial {
    StandardMaterial {
        base_color: look.base_color,
        base_color_texture: texture,
        normal_map_texture: normal_map,
        alpha_mode: look.alpha_mode,
        double_sided: look.double_sided,
        cull_mode: if look.double_sided { None } else { Some(Face::Back) },
        unlit: look.unlit,
        perceptual_roughness: 0.75,
        reflectance: 0.25,
        ..Default::default()
    }
}

/// The UV offset of a scrolling layer after `seconds`, kept in `0..1`.
pub fn scroll_offset(speed: Vec2, seconds: f32) -> Vec2 {
    let v = speed * seconds;
    Vec2::new(v.x.rem_euclid(1.0), v.y.rem_euclid(1.0))
}

/// `uv_transform` of a scrolling layer after `seconds`.
pub fn scroll_transform(speed: Vec2, seconds: f32) -> Affine2 {
    Affine2::from_translation(scroll_offset(speed, seconds))
}

#[cfg(test)]
mod tests {
    use bevy::mesh::VertexAttributeValues;

    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-5
    }

    #[test]
    fn identity_pose_is_identity_transform() {
        let t = pose_to_transform(&Pose::at([1.0, 2.0, 3.0]));
        assert!(close(t.translation, Vec3::new(1.0, 2.0, 3.0)));
        assert!(close(t.scale, Vec3::ONE));
        assert!(t.rotation.angle_between(bevy::math::Quat::IDENTITY) < 1e-5);
    }

    #[test]
    fn rows_are_rows() {
        // p' = R p with R rotating +X to -Z (90 degrees about +Y), row-major.
        let pose =
            Pose { rotation: [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]], translation: [10.0, 0.0, 0.0] };
        let t = pose_to_transform(&pose);
        assert!(close(t.transform_point(Vec3::X), Vec3::new(10.0, 0.0, -1.0)));
        assert!(close(t.transform_point(Vec3::Z), Vec3::new(11.0, 0.0, 0.0)));
        // Same as applying the contract's formula by hand.
        let p = [0.3f32, -2.0, 5.0];
        let r = pose.rotation;
        let want = Vec3::new(
            r[0][0] * p[0] + r[0][1] * p[1] + r[0][2] * p[2] + 10.0,
            r[1][0] * p[0] + r[1][1] * p[1] + r[1][2] * p[2],
            r[2][0] * p[0] + r[2][1] * p[1] + r[2][2] * p[2],
        );
        assert!(close(t.transform_point(Vec3::from(p)), want));
    }

    #[test]
    fn scaled_and_broken_poses() {
        let pose = Pose { rotation: [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 2.0]], translation: [0.0; 3] };
        assert!(close(pose_to_transform(&pose).scale, Vec3::splat(2.0)));
        let nan = Pose { rotation: [[f32::NAN; 3]; 3], translation: [f32::INFINITY, 0.0, 0.0] };
        let t = pose_to_transform(&nan);
        assert_eq!(t, Transform::IDENTITY);
        let flat = Pose { rotation: [[0.0; 3]; 3], translation: [1.0, 0.0, 0.0] };
        assert_eq!(pose_to_transform(&flat), Transform::from_xyz(1.0, 0.0, 0.0));
    }

    fn quad() -> MeshPart {
        MeshPart {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 4],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            colors: vec![[255, 0, 0, 255]; 4],
            indices: vec![0, 1, 2, 0, 2, 3],
            material: Material::default(),
        }
    }

    #[test]
    fn parts_become_meshes() {
        let mesh = mesh_from_part(&quad()).unwrap();
        assert_eq!(mesh.count_vertices(), 4);
        assert_eq!(mesh.indices().map(|i| i.len()), Some(6));
        assert!(mesh.attribute(Mesh::ATTRIBUTE_NORMAL).is_some());
        assert!(mesh.attribute(Mesh::ATTRIBUTE_UV_0).is_some());
        match mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
            Some(VertexAttributeValues::Float32x4(c)) => {
                assert_eq!(c.len(), 4);
                assert!((c[0][0] - 1.0).abs() < 1e-6 && c[0][1] == 0.0);
            }
            other => panic!("colours missing: {other:?}"),
        }
    }

    #[test]
    fn bad_parts_are_cleaned_or_refused() {
        let mut p = quad();
        p.normals.pop(); // wrong count: computed instead
        p.uvs.clear();
        p.colors = vec![[0, 0, 0, 255]; 4]; // all black: dropped
        p.indices = vec![0, 1, 2, 0, 2, 9, 3]; // one bad triangle, one stray index
        let mesh = mesh_from_part(&p).unwrap();
        assert_eq!(mesh.indices().map(|i| i.len()), Some(3));
        assert!(mesh.attribute(Mesh::ATTRIBUTE_NORMAL).is_some());
        assert!(mesh.attribute(Mesh::ATTRIBUTE_UV_0).is_none());
        assert!(mesh.attribute(Mesh::ATTRIBUTE_COLOR).is_none());
        p.indices = vec![7, 8, 9];
        assert_eq!(mesh_from_part(&p).unwrap_err(), ConvertError::NoTriangles);
        assert_eq!(mesh_from_part(&MeshPart::default()).unwrap_err(), ConvertError::NoVertices);
    }

    #[test]
    fn tangents_need_uvs() {
        let mut with = mesh_from_part(&quad()).unwrap();
        assert!(add_tangents(&mut with));
        assert!(with.attribute(Mesh::ATTRIBUTE_TANGENT).is_some());
        let mut p = quad();
        p.uvs.clear();
        let mut without = mesh_from_part(&p).unwrap();
        assert!(!add_tangents(&mut without));
    }

    #[test]
    fn mips_halve_down_to_one_pixel() {
        let rgba: Vec<u8> = (0..4 * 2 * 4).map(|i| if i % 4 == 3 { 255 } else { (i * 7 % 256) as u8 }).collect();
        let (levels, data) = mip_chain(4, 2, &rgba);
        assert_eq!(levels, 3); // 4x2, 2x1, 1x1
        assert_eq!(data.len(), (8 + 2 + 1) * 4);
        assert_eq!(&data[..32], &rgba[..]);
        assert_eq!(data[data.len() - 1], 255);
        let (one, d) = mip_chain(1, 1, &[1, 2, 3, 4]);
        assert_eq!((one, d), (1, vec![1, 2, 3, 4]));
    }

    #[test]
    fn textures_become_images() {
        let tex = Texture { width: 2, height: 2, rgba: vec![200; 16] };
        let img = image_from_texture(&tex, true).unwrap();
        assert_eq!(img.texture_descriptor.format, TextureFormat::Rgba8UnormSrgb);
        assert_eq!(img.texture_descriptor.mip_level_count, 2);
        assert_eq!(img.data.as_ref().map(Vec::len), Some(20));
        let lin = image_from_texture(&tex, false).unwrap();
        assert_eq!(lin.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        let short = Texture { width: 4, height: 4, rgba: vec![0; 10] };
        assert!(matches!(image_from_texture(&short, true), Err(ConvertError::BadTexture { .. })));
        assert!(image_from_texture(&Texture::default(), true).is_err());
    }

    #[test]
    fn normal_maps_are_told_from_height_maps() {
        let normal = Texture { width: 2, height: 1, rgba: vec![128, 128, 255, 255, 120, 140, 250, 255] };
        let height = Texture { width: 2, height: 1, rgba: vec![90, 90, 90, 255, 200, 200, 200, 255] };
        assert!(looks_like_normal_map(&normal));
        assert!(!looks_like_normal_map(&height));
        assert!(!looks_like_normal_map(&Texture::default()));
    }

    #[test]
    fn materials_map_to_looks() {
        let mut m = Material { color: [255, 255, 255, 255], ..Default::default() };
        assert_eq!(look(&m).alpha_mode, AlphaMode::Opaque);
        m.transparent = true;
        assert_eq!(look(&m).alpha_mode, AlphaMode::Blend);
        m.additive = true;
        assert_eq!(look(&m).alpha_mode, AlphaMode::Add);
        let mask = Material { alpha_mask: true, double_sided: true, glow: true, ..Default::default() };
        let l = look(&mask);
        assert_eq!(l.alpha_mode, AlphaMode::Mask(0.5));
        assert!(l.double_sided && l.unlit);
        assert_eq!(l.base_color.to_srgba(), bevy::color::Srgba::WHITE);
        let sm = standard_material(&l, None, None);
        assert!(sm.unlit && sm.double_sided && sm.cull_mode.is_none());
        let scrolling = Material { scroll: Some([0.0, 0.0]), ..Default::default() };
        assert_eq!(look(&scrolling).scroll, Some(Vec2::from(DEFAULT_SCROLL)));
        let fast = Material { scroll: Some([0.5, 0.25]), ..Default::default() };
        assert_eq!(look(&fast).scroll, Some(Vec2::new(0.5, 0.25)));
    }

    #[test]
    fn scrolling_wraps() {
        let o = scroll_offset(Vec2::new(0.5, -0.25), 3.0);
        assert!((o.x - 0.5).abs() < 1e-6 && (o.y - 0.25).abs() < 1e-6);
        let t = scroll_transform(Vec2::new(0.1, 0.0), 2.0);
        assert!((t.translation.x - 0.2).abs() < 1e-6);
    }
}
