//! `VBUF` vertex buffers.
//!
//! A `VBUF` payload is a 12-byte header (`u32` vertex count, `u32` stride,
//! `u32` flags) followed by `count * stride` bytes of vertices. The flags say
//! which attributes each vertex carries and which of them are compressed.
//! Attributes are laid out in a fixed order, in the order of their flag bits.
//!
//! Every layout below was confirmed against the retail PC data: the computed
//! stride matches the declared stride for every buffer in the install, and
//! wherever a segment carries both a compressed and an uncompressed buffer
//! the two decode to the same vertices (see `gctool models --list`).

use super::{Aabb, Error, Result};

/// Vertex position (`f32 x3`, or `i16 x4` with [`POSITION_COMPRESSED`]).
pub const POSITION: u32 = 0x2;
/// Bone indices, four `u8`. Hard-skinned meshes repeat one index four times.
pub const BONE_INDICES: u32 = 0x4;
/// Blend weights (`f32 x2`, or four `u8` with [`BONE_INFO_COMPRESSED`]).
pub const BONE_WEIGHTS: u32 = 0x8;
/// Normal (`f32 x3`, or a packed `D3DCOLOR` with [`NORMAL_COMPRESSED`]).
pub const NORMAL: u32 = 0x20;
/// Tangent and bitangent (two normals, same encoding as [`NORMAL`]).
pub const TANGENTS: u32 = 0x40;
/// Vertex color, a `D3DCOLOR` (bytes B, G, R, A).
pub const COLOR: u32 = 0x80;
/// Baked static lighting, a `D3DCOLOR`.
pub const STATIC_LIGHTING: u32 = 0x100;
/// Texture coordinates (`f32 x2`, or `i16 x2` / 2048 with [`TEXCOORD_COMPRESSED`]).
pub const TEXCOORD: u32 = 0x200;
/// Positions stored as `i16 x4`, scaled into the model's vertex box.
pub const POSITION_COMPRESSED: u32 = 0x1000;
/// Blend weights stored as four `u8`.
pub const BONE_INFO_COMPRESSED: u32 = 0x2000;
/// Normals and tangents stored as packed `D3DCOLOR`s.
pub const NORMAL_COMPRESSED: u32 = 0x4000;
/// Texture coordinates stored as `i16 x2`.
pub const TEXCOORD_COMPRESSED: u32 = 0x8000;

/// Every flag this decoder understands.
pub const KNOWN: u32 = POSITION
    | BONE_INDICES
    | BONE_WEIGHTS
    | NORMAL
    | TANGENTS
    | COLOR
    | STATIC_LIGHTING
    | TEXCOORD
    | POSITION_COMPRESSED
    | BONE_INFO_COMPRESSED
    | NORMAL_COMPRESSED
    | TEXCOORD_COMPRESSED;

/// Bits that select a compressed encoding.
pub const COMPRESSION: u32 = POSITION_COMPRESSED | BONE_INFO_COMPRESSED | NORMAL_COMPRESSED | TEXCOORD_COMPRESSED;

/// Header of one `VBUF`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VbufHeader {
    pub count: u32,
    pub stride: u32,
    pub flags: u32,
}

/// Decoded vertices. Attribute vectors are either empty or `count` long.
#[derive(Debug, Clone, Default)]
pub struct Vertices {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// Vertex colors as RGBA.
    pub colors: Vec<[u8; 4]>,
    /// Static lighting as RGBA.
    pub static_lighting: Vec<[u8; 4]>,
    /// First bone index of each vertex (an index into the segment's bone map).
    pub bone_indices: Vec<[u8; 4]>,
    /// Blend weights, when present (normalized to 0..1).
    pub bone_weights: Vec<[f32; 3]>,
}

/// Parse a `VBUF` header.
pub fn header(data: &[u8]) -> Result<VbufHeader> {
    if data.len() < 12 {
        return Err(Error::Invalid(format!("VBUF of {} bytes has no header", data.len())));
    }
    let u = |i: usize| u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
    Ok(VbufHeader { count: u(0), stride: u(4), flags: u(8) })
}

/// Bytes per vertex implied by `flags`, or `None` if a flag is unknown.
pub fn stride_for(flags: u32) -> Option<u32> {
    if flags & !KNOWN != 0 {
        return None;
    }
    let has = |f: u32| flags & f != 0;
    let mut s = 0;
    if has(POSITION) {
        s += if has(POSITION_COMPRESSED) { 8 } else { 12 };
    }
    if has(BONE_WEIGHTS) {
        s += if has(BONE_INFO_COMPRESSED) { 4 } else { 8 };
    }
    if has(BONE_INDICES) {
        s += 4;
    }
    let normal = if has(NORMAL_COMPRESSED) { 4 } else { 12 };
    if has(NORMAL) {
        s += normal;
    }
    if has(TANGENTS) {
        s += 2 * normal;
    }
    if has(COLOR) {
        s += 4;
    }
    if has(STATIC_LIGHTING) {
        s += 4;
    }
    if has(TEXCOORD) {
        s += if has(TEXCOORD_COMPRESSED) { 4 } else { 8 };
    }
    Some(s)
}

/// How useful a buffer with these flags is to an exporter: more attributes
/// first, then uncompressed over compressed.
pub fn richness(flags: u32) -> u32 {
    let attrs = [POSITION, NORMAL, TEXCOORD, COLOR, STATIC_LIGHTING, BONE_INDICES, BONE_WEIGHTS];
    let n = attrs.iter().filter(|&&f| flags & f != 0).count() as u32;
    let uncompressed = 4 - (flags & COMPRESSION).count_ones();
    n * 8 + uncompressed
}

/// Little-endian field reader over one vertex.
struct Cursor<'a> {
    v: &'a [u8],
    pos: usize,
}

impl Cursor<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        // The caller checked the stride, so a vertex always has these bytes.
        let mut out = [0; N];
        out.copy_from_slice(&self.v[self.pos..self.pos + N]);
        self.pos += N;
        out
    }
    fn f32(&mut self) -> f32 {
        f32::from_le_bytes(self.take())
    }
    fn i16(&mut self) -> i16 {
        i16::from_le_bytes(self.take())
    }
    fn vec3(&mut self) -> [f32; 3] {
        [self.f32(), self.f32(), self.f32()]
    }
    /// A `D3DCOLOR`-packed unit vector: bytes are z, y, x, w with 0..255
    /// mapped to -1..1.
    fn packed_normal(&mut self) -> [f32; 3] {
        let [z, y, x, _] = self.take::<4>();
        let f = |b: u8| f32::from(b) / 255.0 * 2.0 - 1.0;
        [f(x), f(y), f(z)]
    }
    /// A `D3DCOLOR` (bytes B, G, R, A) as RGBA.
    fn color(&mut self) -> [u8; 4] {
        let [b, g, r, a] = self.take::<4>();
        [r, g, b, a]
    }
}

/// Decode a whole `VBUF`. `vertex_box` is the model's vertex box, which
/// compressed positions are scaled into.
pub fn decode(data: &[u8], vertex_box: &Aabb) -> Result<Vertices> {
    let h = header(data)?;
    let expected = stride_for(h.flags).ok_or(Error::UnknownVbufFlags(h.flags))?;
    if expected != h.stride {
        return Err(Error::Invalid(format!(
            "VBUF flags {:#x} imply stride {expected}, header says {}",
            h.flags, h.stride
        )));
    }
    let count = h.count as usize;
    let stride = h.stride as usize;
    let body = &data[12..];
    if count.checked_mul(stride).is_none_or(|n| n > body.len()) {
        return Err(Error::Invalid(format!(
            "VBUF of {count} x {stride} bytes overruns its {} byte payload",
            body.len()
        )));
    }
    let has = |f: u32| h.flags & f != 0;
    let mut out = Vertices::default();
    let center = vertex_box.center();
    let half = vertex_box.half_extent();
    for v in body.chunks_exact(stride.max(1)).take(count) {
        let mut c = Cursor { v, pos: 0 };
        if has(POSITION) {
            let p = if has(POSITION_COMPRESSED) {
                let q = [c.i16(), c.i16(), c.i16()];
                let _w = c.i16();
                std::array::from_fn(|i| center[i] + half[i] * f32::from(q[i]) / 32767.0)
            } else {
                c.vec3()
            };
            out.positions.push(p);
        }
        if has(BONE_WEIGHTS) {
            let w = if has(BONE_INFO_COMPRESSED) {
                let b = c.take::<4>();
                [f32::from(b[2]) / 255.0, f32::from(b[1]) / 255.0, f32::from(b[0]) / 255.0]
            } else {
                let (a, b) = (c.f32(), c.f32());
                [a, b, 1.0 - a - b]
            };
            out.bone_weights.push(w);
        }
        if has(BONE_INDICES) {
            out.bone_indices.push(c.take::<4>());
        }
        let normal = |c: &mut Cursor<'_>| if has(NORMAL_COMPRESSED) { c.packed_normal() } else { c.vec3() };
        if has(NORMAL) {
            let n = normal(&mut c);
            out.normals.push(n);
        }
        if has(TANGENTS) {
            normal(&mut c);
            normal(&mut c);
        }
        if has(COLOR) {
            out.colors.push(c.color());
        }
        if has(STATIC_LIGHTING) {
            out.static_lighting.push(c.color());
        }
        if has(TEXCOORD) {
            let uv = if has(TEXCOORD_COMPRESSED) {
                [f32::from(c.i16()) / 2048.0, f32::from(c.i16()) / 2048.0]
            } else {
                [c.f32(), c.f32()]
            };
            out.uvs.push(uv);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vbuf(flags: u32, stride: u32, verts: &[&[u8]]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend((verts.len() as u32).to_le_bytes());
        v.extend(stride.to_le_bytes());
        v.extend(flags.to_le_bytes());
        for x in verts {
            v.extend_from_slice(x);
        }
        v
    }

    fn f(xs: &[f32]) -> Vec<u8> {
        xs.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    #[test]
    fn strides_match_retail_layouts() {
        assert_eq!(stride_for(0x222), Some(32));
        assert_eq!(stride_for(0x262), Some(56));
        assert_eq!(stride_for(0xd222), Some(16));
        assert_eq!(stride_for(0xd262), Some(24));
        assert_eq!(stride_for(0x226), Some(36));
        assert_eq!(stride_for(0xf226), Some(20));
        assert_eq!(stride_for(0x1_0000), None);
    }

    #[test]
    fn decodes_uncompressed() {
        let v = [f(&[1.0, 2.0, 3.0]), f(&[0.0, 1.0, 0.0]), f(&[0.5, 0.25])].concat();
        let data = vbuf(POSITION | NORMAL | TEXCOORD, 32, &[&v]);
        let out = decode(&data, &Aabb::default()).unwrap();
        assert_eq!(out.positions, vec![[1.0, 2.0, 3.0]]);
        assert_eq!(out.normals, vec![[0.0, 1.0, 0.0]]);
        assert_eq!(out.uvs, vec![[0.5, 0.25]]);
    }

    #[test]
    fn decodes_compressed() {
        let bx = Aabb { min: [-2.0, 0.0, -1.0], max: [2.0, 4.0, 1.0] };
        let mut v = Vec::new();
        for q in [32767i16, -32767, 0, 0] {
            v.extend(q.to_le_bytes());
        }
        v.extend([0x7f, 0x00, 0xff, 0x00]); // z=~0, y=-1, x=1
        v.extend([0x10, 0x20, 0x30, 0x40]); // color BGRA
        v.extend(1024i16.to_le_bytes());
        v.extend((-2048i16).to_le_bytes());
        let flags =
            POSITION | NORMAL | COLOR | TEXCOORD | POSITION_COMPRESSED | NORMAL_COMPRESSED | TEXCOORD_COMPRESSED;
        let data = vbuf(flags, 20, &[&v]);
        let out = decode(&data, &bx).unwrap();
        assert_eq!(out.positions, vec![[2.0, 0.0, 0.0]]);
        let n = out.normals[0];
        assert!((n[0] - 1.0).abs() < 1e-6 && (n[1] + 1.0).abs() < 1e-6 && n[2].abs() < 0.01);
        assert_eq!(out.colors, vec![[0x30, 0x20, 0x10, 0x40]]);
        assert_eq!(out.uvs, vec![[0.5, -1.0]]);
    }

    #[test]
    fn rejects_bad_stride_and_overrun() {
        let data = vbuf(POSITION, 16, &[&[0; 16]]);
        assert!(decode(&data, &Aabb::default()).is_err());
        let mut data = vbuf(POSITION, 12, &[&[0; 12]]);
        data[0] = 2; // claims two vertices
        assert!(decode(&data, &Aabb::default()).is_err());
    }
}
