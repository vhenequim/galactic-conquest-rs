//! `modl` (model), `skel` (node hierarchy) and `gmod` (LOD group) decoding.
//!
//! Layout, as found in the retail PC data:
//!
//! ```text
//! modl
//!   NAME  cstr
//!   VRTX  u32 (unknown)
//!   NODE  cstr
//!   INFO  u32 skinned, u32, u32 segment count, u32,
//!         f32x6 vertex box (min, max), f32x6 visibility box, u32 x2
//!   segm  (one per draw call)
//!     INFO  u32 topology (5 = strip), u32 vertex count, u32 primitive count
//!     MTRL  u32 flags, D3DCOLOR diffuse, D3DCOLOR specular,
//!           u32 specular exponent, u32 x2 params, cstr attached light
//!     RTYP  cstr render type
//!     TNAM  x4: u32 slot, cstr texture name
//!     BNAM  cstr node the segment hangs from (rigid segments)
//!     BBOX  f32x6
//!     IBUF  u32 count, u16 indices
//!     VBUF  x n (same vertices in several encodings, see [`vbuf`])
//!     SKIN, BMAP (skinned segments: bone map into the skel)
//!   SPHR  f32x4 bounding sphere
//! skel
//!   INFO  cstr model name, u32 node count
//!   NAME  cstr per node
//!   PRNT  cstr per node (parent name, empty for roots)
//!   XFRM  per node: f32x9 rotation (for row vectors, p * M), f32x3 translation
//! ```
//!
//! Positions are in the engine's left-handed space (+Y up). Rigid segments
//! are in the space of their `BNAM` node; skinned segments are in the space
//! of the bone each vertex is bound to. [`Model::posed`] resolves both into
//! model space using the skeleton.

pub mod gltf;
pub mod preview;
pub mod vbuf;

use ucfb::Chunk;

/// Errors from model decoding. A bad model never panics; it returns one of these.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Ucfb(#[from] ucfb::Error),
    #[error("expected a {expected} chunk, got {got}")]
    WrongChunk { expected: &'static str, got: String },
    #[error("missing {0} chunk")]
    Missing(&'static str),
    #[error("unknown VBUF flags {0:#x}")]
    UnknownVbufFlags(u32),
    #[error("no decodable VBUF (formats seen: {0})")]
    NoVbuf(String),
    #[error("index {index} out of range for {vertices} vertices")]
    IndexOutOfRange { index: u32, vertices: usize },
    #[error("unknown primitive topology {0}")]
    UnknownTopology(u32),
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Axis-aligned box.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Aabb {
    /// The empty box (min > max), ready to [`Aabb::grow`].
    pub fn empty() -> Self {
        Self { min: [f32::INFINITY; 3], max: [f32::NEG_INFINITY; 3] }
    }

    pub fn is_empty(&self) -> bool {
        (0..3).any(|i| self.min[i] > self.max[i])
    }

    pub fn grow(&mut self, p: [f32; 3]) {
        for ((lo, hi), x) in self.min.iter_mut().zip(&mut self.max).zip(p) {
            *lo = lo.min(x);
            *hi = hi.max(x);
        }
    }

    pub fn center(&self) -> [f32; 3] {
        std::array::from_fn(|i| (self.min[i] + self.max[i]) * 0.5)
    }

    pub fn half_extent(&self) -> [f32; 3] {
        std::array::from_fn(|i| (self.max[i] - self.min[i]) * 0.5)
    }

    /// True when `other` lies inside this box grown by `tol` on every side.
    pub fn contains(&self, other: &Aabb, tol: f32) -> bool {
        (0..3).all(|i| other.min[i] >= self.min[i] - tol && other.max[i] <= self.max[i] + tol)
    }

    fn read(r: &mut ucfb::Reader<'_>) -> Result<Self> {
        let mut v = [0f32; 6];
        for x in &mut v {
            *x = r.f32()?;
        }
        Ok(Self { min: [v[0], v[1], v[2]], max: [v[3], v[4], v[5]] })
    }
}

/// Material flags seen in `MTRL` (names follow the munged format's own
/// shader options; only some were confirmed by eye).
pub mod material_flags {
    pub const NORMAL: u32 = 0x1;
    pub const HARD_EDGED: u32 = 0x2;
    pub const TRANSPARENT: u32 = 0x4;
    pub const GLOSSMAP: u32 = 0x8;
    pub const GLOW: u32 = 0x10;
    pub const BUMPMAP: u32 = 0x20;
    pub const ADDITIVE: u32 = 0x40;
    pub const SPECULAR: u32 = 0x80;
    pub const ENV_MAP: u32 = 0x100;
    pub const VERTEX_LIGHTING: u32 = 0x200;
    pub const DOUBLESIDED: u32 = 0x1_0000;
    pub const SCROLLING: u32 = 0x100_0000;
}

/// A segment's material.
#[derive(Debug, Clone, Default)]
pub struct Material {
    /// See [`material_flags`].
    pub flags: u32,
    /// RGBA.
    pub diffuse: [u8; 4],
    /// RGBA.
    pub specular: [u8; 4],
    pub specular_exponent: u32,
    pub params: [u32; 2],
    pub attached_light: String,
    /// `RTYP`, e.g. `Normal`, `Refraction`, `Water`.
    pub render_type: String,
    /// `TNAM` slots 0..3 (diffuse, then normal/detail/env maps); empty when unused.
    pub textures: [String; 4],
}

/// One draw call of a model.
#[derive(Debug, Clone, Default)]
pub struct Segment {
    pub material: Material,
    /// `BNAM`: the skeleton node a rigid segment hangs from.
    pub node: Option<String>,
    pub bbox: Option<Aabb>,
    pub positions: Vec<[f32; 3]>,
    /// Empty or one per vertex.
    pub normals: Vec<[f32; 3]>,
    /// Empty or one per vertex.
    pub uvs: Vec<[f32; 2]>,
    /// Vertex colors, RGBA; empty or one per vertex.
    pub colors: Vec<[u8; 4]>,
    /// Baked lighting, RGBA; empty or one per vertex.
    pub static_lighting: Vec<[u8; 4]>,
    /// Per vertex, the skel node it is bound to (already mapped through `BMAP`).
    /// Empty for rigid segments.
    pub bones: Vec<u16>,
    /// Triangle list (three indices per triangle, degenerates removed).
    pub indices: Vec<u32>,
    /// Flags of the `VBUF` the vertices were decoded from.
    pub vbuf_flags: u32,
    /// Every `VBUF` in the segment: (flags, stride).
    pub vbuf_formats: Vec<(u32, u32)>,
    /// `INFO` topology (4 = list, 5 = strip).
    pub topology: u32,
}

impl Segment {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

/// A decoded `modl`.
#[derive(Debug, Clone, Default)]
pub struct Model {
    pub name: String,
    /// `NODE`.
    pub node: String,
    /// `INFO` word 0: nonzero for models with skinned segments.
    pub skinned: bool,
    /// `INFO` vertex box: compressed positions are scaled into it.
    pub vertex_box: Aabb,
    /// `INFO` visibility box, in model space.
    pub bounds: Aabb,
    /// `SPHR`: center and radius.
    pub sphere: Option<[f32; 4]>,
    pub segments: Vec<Segment>,
}

/// One node of a `skel`.
#[derive(Debug, Clone, PartialEq)]
pub struct SkelNode {
    pub name: String,
    /// Index of the parent node, `None` for roots.
    pub parent: Option<usize>,
    /// Name in `PRNT` (empty for roots), kept even when it names no node.
    pub parent_name: String,
    /// Local transform relative to the parent.
    pub transform: Transform,
}

/// A `skel` node hierarchy.
#[derive(Debug, Clone, Default)]
pub struct Skeleton {
    /// The model this skeleton belongs to (from `INFO`).
    pub model: String,
    pub nodes: Vec<SkelNode>,
}

/// Rigid transform: `p' = rotation * p + translation` with `rotation` in
/// row-major order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub rotation: [[f32; 3]; 3],
    pub translation: [f32; 3],
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Self =
        Self { rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], translation: [0.0; 3] };

    pub fn apply(&self, p: [f32; 3]) -> [f32; 3] {
        let r = self.rotate(p);
        std::array::from_fn(|i| r[i] + self.translation[i])
    }

    pub fn rotate(&self, p: [f32; 3]) -> [f32; 3] {
        let m = &self.rotation;
        std::array::from_fn(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2])
    }

    /// `self * other`: apply `other` first.
    pub fn then_after(&self, other: &Transform) -> Transform {
        let a = &self.rotation;
        let b = &other.rotation;
        let rotation = std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()));
        Transform { rotation, translation: self.apply(other.translation) }
    }
}

impl Skeleton {
    /// Index of the node with this name (case-insensitive, as the engine is).
    pub fn find(&self, name: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.name.eq_ignore_ascii_case(name))
    }

    /// Model-space transform of every node. Cycles in bad data are cut.
    pub fn world_transforms(&self) -> Vec<Transform> {
        let mut out: Vec<Option<Transform>> = vec![None; self.nodes.len()];
        for i in 0..self.nodes.len() {
            let mut chain = Vec::new();
            let mut cur = Some(i);
            while let Some(c) = cur {
                if out[c].is_some() || chain.contains(&c) || chain.len() > self.nodes.len() {
                    break;
                }
                chain.push(c);
                cur = self.nodes[c].parent;
            }
            for &c in chain.iter().rev() {
                let parent = self.nodes[c].parent.and_then(|p| out[p]).unwrap_or(Transform::IDENTITY);
                out[c] = Some(parent.then_after(&self.nodes[c].transform));
            }
        }
        out.into_iter().map(|t| t.unwrap_or(Transform::IDENTITY)).collect()
    }
}

/// One LOD of a `gmod`.
#[derive(Debug, Clone, PartialEq)]
pub struct Lod {
    /// The number in the chunk id (`LOD0` is 0).
    pub level: u8,
    pub model: String,
    /// The `u32` after the name (looks like a triangle budget).
    pub value: u32,
}

/// A decoded `gmod` LOD group.
#[derive(Debug, Clone, Default)]
pub struct LodGroup {
    pub name: String,
    pub lods: Vec<Lod>,
}

fn expect(c: Chunk<'_>, id: &'static str) -> Result<()> {
    if c.id.0 != id.as_bytes()[..4] {
        return Err(Error::WrongChunk { expected: id, got: c.id.to_string() });
    }
    Ok(())
}

/// Split a run of NUL-terminated strings.
fn cstrs(data: &[u8]) -> Vec<String> {
    let data = data.strip_suffix(&[0]).unwrap_or(data);
    if data.is_empty() {
        return Vec::new();
    }
    data.split(|&b| b == 0).map(|s| String::from_utf8_lossy(s).into_owned()).collect()
}

fn cstr_prefix(data: &[u8]) -> (&[u8], &[u8]) {
    match data.iter().position(|&b| b == 0) {
        Some(n) => (&data[..n], &data[n + 1..]),
        None => (data, &[]),
    }
}

fn d3dcolor(v: u32) -> [u8; 4] {
    let [b, g, r, a] = v.to_le_bytes();
    [r, g, b, a]
}

/// Decode a `modl` chunk.
pub fn parse_model(modl: Chunk<'_>) -> Result<Model> {
    expect(modl, "modl")?;
    let mut m = Model { vertex_box: Aabb::empty(), bounds: Aabb::empty(), ..Default::default() };
    let mut segments = Vec::new();
    for c in modl.children() {
        let c = c?;
        match &c.id.0 {
            b"NAME" => m.name = c.as_cstr().to_owned(),
            b"NODE" => m.node = c.as_cstr().to_owned(),
            b"INFO" => {
                let mut r = c.reader();
                m.skinned = r.u32()? != 0;
                r.bytes(12)?;
                m.vertex_box = Aabb::read(&mut r)?;
                m.bounds = Aabb::read(&mut r)?;
            }
            b"SPHR" => {
                let mut r = c.reader();
                m.sphere = Some([r.f32()?, r.f32()?, r.f32()?, r.f32()?]);
            }
            b"segm" => segments.push(c),
            _ => {}
        }
    }
    if m.vertex_box.is_empty() {
        return Err(Error::Missing("modl/INFO"));
    }
    for (i, s) in segments.into_iter().enumerate() {
        let seg = parse_segment(s, &m.vertex_box).map_err(|e| Error::Invalid(format!("segment {i}: {e}")))?;
        m.segments.push(seg);
    }
    Ok(m)
}

fn parse_segment(segm: Chunk<'_>, vertex_box: &Aabb) -> Result<Segment> {
    let mut s = Segment::default();
    let mut info = None;
    let mut ibuf = None;
    let mut vbufs = Vec::new();
    let mut bmap: Option<Vec<u16>> = None;
    for c in segm.children() {
        let c = c?;
        match &c.id.0 {
            b"INFO" => {
                let mut r = c.reader();
                info = Some((r.u32()?, r.u32()?, r.u32()?));
            }
            b"MTRL" => {
                let mut r = c.reader();
                let mat = &mut s.material;
                mat.flags = r.u32()?;
                mat.diffuse = d3dcolor(r.u32()?);
                mat.specular = d3dcolor(r.u32()?);
                mat.specular_exponent = r.u32()?;
                mat.params = [r.u32()?, r.u32()?];
                mat.attached_light = String::from_utf8_lossy(cstr_prefix(r.remaining()).0).into_owned();
            }
            b"RTYP" => s.material.render_type = c.as_cstr().to_owned(),
            b"TNAM" => {
                let mut r = c.reader();
                let slot = r.u32()? as usize;
                let name = String::from_utf8_lossy(cstr_prefix(r.remaining()).0).into_owned();
                let Some(t) = s.material.textures.get_mut(slot) else {
                    return Err(Error::Invalid(format!("TNAM slot {slot} out of range")));
                };
                *t = name;
            }
            b"BNAM" => s.node = Some(c.as_cstr().to_owned()).filter(|n| !n.is_empty()),
            b"BBOX" => s.bbox = Some(Aabb::read(&mut c.reader())?),
            b"IBUF" => ibuf = Some(c),
            b"VBUF" => vbufs.push(c),
            b"BMAP" => {
                let mut r = c.reader();
                let n = r.u32()? as usize;
                let bytes = r.bytes(n)?;
                bmap = Some(bytes.iter().map(|&b| u16::from(b)).collect());
            }
            _ => {}
        }
    }
    let (topology, vertex_count, _prims) = info.ok_or(Error::Missing("segm/INFO"))?;
    s.topology = topology;

    // Pick the richest buffer that decodes.
    let mut candidates = Vec::new();
    for v in &vbufs {
        let h = vbuf::header(v.data)?;
        s.vbuf_formats.push((h.flags, h.stride));
        candidates.push((vbuf::richness(h.flags), h.flags, *v));
    }
    candidates.sort_by_key(|c| std::cmp::Reverse(c.0));
    let mut last_err = None;
    let mut verts = None;
    for (_, flags, v) in candidates {
        if flags & vbuf::POSITION == 0 {
            continue;
        }
        match vbuf::decode(v.data, vertex_box) {
            Ok(d) => {
                s.vbuf_flags = flags;
                verts = Some(d);
                break;
            }
            Err(e) => last_err = Some(e),
        }
    }
    let Some(verts) = verts else {
        let formats: Vec<String> = s.vbuf_formats.iter().map(|(f, st)| format!("{f:#x}/{st}")).collect();
        return Err(last_err.unwrap_or_else(|| Error::NoVbuf(formats.join(", "))));
    };
    if verts.positions.len() != vertex_count as usize {
        return Err(Error::Invalid(format!(
            "INFO says {vertex_count} vertices, VBUF has {}",
            verts.positions.len()
        )));
    }
    if verts.positions.iter().flatten().any(|x| !x.is_finite()) {
        return Err(Error::Invalid("non-finite vertex position".into()));
    }
    s.positions = verts.positions;
    s.normals = verts.normals;
    for n in &mut s.normals {
        if n.iter().any(|x| !x.is_finite()) {
            *n = [0.0, 1.0, 0.0];
        }
    }
    // Some untextured meshes (collision, effects) carry uninitialized UVs in
    // their uncompressed buffer: NaN or 1e30-style garbage. Zero those.
    s.uvs = verts.uvs;
    for uv in s.uvs.iter_mut().flatten() {
        if !uv.is_finite() || uv.abs() > 1e6 {
            *uv = 0.0;
        }
    }
    s.colors = verts.colors;
    s.static_lighting = verts.static_lighting;
    if !verts.bone_indices.is_empty() {
        let map = bmap.unwrap_or_default();
        let mut bones = Vec::with_capacity(verts.bone_indices.len());
        for b in &verts.bone_indices {
            let local = b[0];
            let node = if map.is_empty() {
                u16::from(local)
            } else {
                *map.get(usize::from(local)).ok_or_else(|| {
                    Error::Invalid(format!("bone index {local} outside BMAP of {}", map.len()))
                })?
            };
            bones.push(node);
        }
        s.bones = bones;
    }

    let ibuf = ibuf.ok_or(Error::Missing("segm/IBUF"))?;
    let mut r = ibuf.reader();
    let n = r.u32()? as usize;
    let raw = r.bytes(n.checked_mul(2).ok_or(Error::Invalid("IBUF count overflows".into()))?)?;
    let idx: Vec<u32> = raw.as_chunks::<2>().0.iter().map(|&b| u32::from(u16::from_le_bytes(b))).collect();
    s.indices = triangle_list(topology, &idx)?;
    let nv = s.positions.len();
    if let Some(&bad) = s.indices.iter().find(|&&i| i as usize >= nv) {
        return Err(Error::IndexOutOfRange { index: bad, vertices: nv });
    }
    Ok(s)
}

/// Convert an index buffer to a triangle list, dropping degenerate triangles.
/// Strips alternate winding: odd triangles are emitted as (b, a, c) so every
/// triangle keeps the first one's winding.
pub fn triangle_list(topology: u32, idx: &[u32]) -> Result<Vec<u32>> {
    let mut out = Vec::with_capacity(idx.len() * 3);
    let mut push = |a: u32, b: u32, c: u32| {
        if a != b && b != c && a != c {
            out.extend([a, b, c]);
        }
    };
    match topology {
        4 => idx.as_chunks::<3>().0.iter().for_each(|t| push(t[0], t[1], t[2])),
        5 => {
            for (i, w) in idx.windows(3).enumerate() {
                if i % 2 == 0 {
                    push(w[0], w[1], w[2]);
                } else {
                    push(w[1], w[0], w[2]);
                }
            }
        }
        6 => {
            if let Some((&first, rest)) = idx.split_first() {
                rest.windows(2).for_each(|w| push(first, w[0], w[1]));
            }
        }
        t => return Err(Error::UnknownTopology(t)),
    }
    Ok(out)
}

/// Decode a `skel` chunk.
pub fn parse_skeleton(skel: Chunk<'_>) -> Result<Skeleton> {
    expect(skel, "skel")?;
    let mut sk = Skeleton::default();
    let (mut names, mut parents, mut xfrm, mut count) = (None, None, None, None);
    for c in skel.children() {
        let c = c?;
        match &c.id.0 {
            b"INFO" => {
                let (name, rest) = cstr_prefix(c.data);
                sk.model = String::from_utf8_lossy(name).into_owned();
                if rest.len() >= 4 {
                    count = Some(u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize);
                }
            }
            b"NAME" => names = Some(cstrs(c.data)),
            b"PRNT" => parents = Some(cstrs(c.data)),
            b"XFRM" => xfrm = Some(c),
            _ => {}
        }
    }
    let names = names.ok_or(Error::Missing("skel/NAME"))?;
    let n = count.unwrap_or(names.len());
    if names.len() != n {
        return Err(Error::Invalid(format!("skel says {n} nodes, NAME has {}", names.len())));
    }
    let mut parents = parents.unwrap_or_default();
    parents.resize(n, String::new());
    let xfrm = xfrm.ok_or(Error::Missing("skel/XFRM"))?;
    if xfrm.data.len() < n * 48 {
        return Err(Error::Invalid(format!("XFRM holds {} bytes, {n} nodes need {}", xfrm.data.len(), n * 48)));
    }
    let mut r = xfrm.reader();
    for (name, parent_name) in names.into_iter().zip(parents) {
        let mut v = [0f32; 12];
        for x in &mut v {
            *x = r.f32()?;
        }
        // Stored for row vectors (`p' = p * M`, Direct3D style), so the
        // column-vector matrix is the transpose.
        let transform = Transform {
            rotation: [[v[0], v[3], v[6]], [v[1], v[4], v[7]], [v[2], v[5], v[8]]],
            translation: [v[9], v[10], v[11]],
        };
        sk.nodes.push(SkelNode { name, parent: None, parent_name, transform });
    }
    for i in 0..sk.nodes.len() {
        let p = &sk.nodes[i].parent_name;
        if !p.is_empty() {
            sk.nodes[i].parent = sk.find(p).filter(|&j| j != i);
        }
    }
    Ok(sk)
}

/// Decode a `gmod` chunk.
pub fn parse_lod_group(gmod: Chunk<'_>) -> Result<LodGroup> {
    expect(gmod, "gmod")?;
    let mut g = LodGroup::default();
    for c in gmod.children() {
        let c = c?;
        if c.id == b"NAME" {
            g.name = c.as_cstr().to_owned();
        } else if c.id.0[..3] == *b"LOD" && c.id.0[3].is_ascii_digit() {
            let (name, rest) = cstr_prefix(c.data);
            let value = rest.get(..4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            g.lods.push(Lod { level: c.id.0[3] - b'0', model: String::from_utf8_lossy(name).into_owned(), value });
        }
    }
    Ok(g)
}

/// A segment resolved into model space.
#[derive(Debug, Clone, Default)]
pub struct PosedSegment {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
}

impl Model {
    pub fn vertex_count(&self) -> usize {
        self.segments.iter().map(|s| s.positions.len()).sum()
    }

    pub fn triangle_count(&self) -> usize {
        self.segments.iter().map(Segment::triangle_count).sum()
    }

    /// Every segment's vertices in model space: rigid segments moved by their
    /// `BNAM` node, skinned vertices by their bone. Without a skeleton the
    /// vertices are returned as stored.
    pub fn posed(&self, skel: Option<&Skeleton>) -> Vec<PosedSegment> {
        let world = skel.map(Skeleton::world_transforms).unwrap_or_default();
        let node_xf = |i: usize| world.get(i).copied().unwrap_or(Transform::IDENTITY);
        self.segments
            .iter()
            .map(|s| {
                let rigid = s
                    .node
                    .as_deref()
                    .and_then(|n| skel.and_then(|k| k.find(n)))
                    .map(node_xf)
                    .unwrap_or(Transform::IDENTITY);
                let xf = |v: usize| match s.bones.get(v) {
                    Some(&b) if skel.is_some() => node_xf(usize::from(b)),
                    _ => rigid,
                };
                PosedSegment {
                    positions: s.positions.iter().enumerate().map(|(i, &p)| xf(i).apply(p)).collect(),
                    normals: s.normals.iter().enumerate().map(|(i, &n)| xf(i).rotate(n)).collect(),
                }
            })
            .collect()
    }

    /// Model-space bounds of the posed vertices.
    pub fn posed_bounds(&self, skel: Option<&Skeleton>) -> Aabb {
        let mut b = Aabb::empty();
        for s in self.posed(skel) {
            s.positions.iter().for_each(|&p| b.grow(p));
        }
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = id.to_vec();
        v.extend((payload.len() as u32).to_le_bytes());
        v.extend_from_slice(payload);
        while !v.len().is_multiple_of(4) {
            v.push(0);
        }
        v
    }

    fn u32s(xs: &[u32]) -> Vec<u8> {
        xs.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn f32s(xs: &[f32]) -> Vec<u8> {
        xs.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn parse(bytes: &[u8], f: impl Fn(Chunk<'_>) -> Result<Model>) -> Result<Model> {
        let root = Chunk::root(bytes)?;
        f(root.children().next().ok_or(Error::Missing("test"))??)
    }

    /// A one-quad model: four vertices, a 4-index strip.
    fn quad_model(indices: &[u16], index_count: u32) -> Vec<u8> {
        let mut info = u32s(&[0, 0, 1, 0]);
        info.extend(f32s(&[0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0]));
        info.extend(u32s(&[1, 2]));
        let mut vb = u32s(&[4, 12, vbuf::POSITION]);
        vb.extend(f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0]));
        let mut ib = index_count.to_le_bytes().to_vec();
        ib.extend(indices.iter().flat_map(|i| i.to_le_bytes()));
        let mut mtrl = u32s(&[0x1, 0xff80_4020, 0xff00_0000, 50, 0, 0]);
        mtrl.push(0);
        let mut tnam = u32s(&[0]);
        tnam.extend(b"My_Tex\0");
        let segm = [
            chunk(b"INFO", &u32s(&[5, 4, 2])),
            chunk(b"MTRL", &mtrl),
            chunk(b"RTYP", b"Normal\0"),
            chunk(b"TNAM", &tnam),
            chunk(b"BNAM", b"root\0"),
            chunk(b"IBUF", &ib),
            chunk(b"VBUF", &vb),
        ]
        .concat();
        let modl = [chunk(b"NAME", b"quad\0"), chunk(b"INFO", &info), chunk(b"segm", &segm)].concat();
        chunk(b"ucfb", &chunk(b"modl", &modl))
    }

    #[test]
    fn parses_quad() {
        let bytes = quad_model(&[0, 1, 2, 3], 4);
        let m = parse(&bytes, parse_model).unwrap();
        assert_eq!(m.name, "quad");
        let s = &m.segments[0];
        assert_eq!(s.positions.len(), 4);
        assert_eq!(s.indices, vec![0, 1, 2, 2, 1, 3]);
        assert_eq!(s.material.textures[0], "My_Tex");
        assert_eq!(s.material.diffuse, [0x80, 0x40, 0x20, 0xff]);
        assert_eq!(s.node.as_deref(), Some("root"));
    }

    #[test]
    fn rejects_out_of_range_index_and_short_ibuf() {
        let bytes = quad_model(&[0, 1, 2, 9], 4);
        assert!(parse(&bytes, parse_model).is_err());
        let bytes = quad_model(&[0, 1, 2, 3], 400);
        assert!(parse(&bytes, parse_model).is_err());
    }

    #[test]
    fn strip_drops_degenerates_and_keeps_winding() {
        let t = triangle_list(5, &[0, 1, 2, 3, 3, 4, 4, 5, 6]).unwrap();
        // (0,1,2) (2,1,3) | degenerates | (4,5,6) at an even position.
        assert_eq!(t, vec![0, 1, 2, 2, 1, 3, 4, 5, 6]);
        assert!(triangle_list(9, &[0, 1, 2]).is_err());
    }

    #[test]
    fn parses_skeleton_and_composes() {
        let mut info = b"quad\0".to_vec();
        info.extend(2u32.to_le_bytes());
        let mut x = f32s(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0]);
        // 90 degrees about Z (stored for row vectors), then move +1 in X.
        x.extend(f32s(&[0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0]));
        let skel = [
            chunk(b"INFO", &info),
            chunk(b"NAME", b"root\0child\0"),
            chunk(b"PRNT", b"\0root\0"),
            chunk(b"XFRM", &x),
        ]
        .concat();
        let bytes = chunk(b"ucfb", &chunk(b"skel", &skel));
        let root = Chunk::root(&bytes).unwrap();
        let sk = parse_skeleton(root.children().next().unwrap().unwrap()).unwrap();
        assert_eq!(sk.model, "quad");
        assert_eq!(sk.nodes[1].parent, Some(0));
        let w = sk.world_transforms();
        let p = w[1].apply([1.0, 0.0, 0.0]);
        assert!((p[0] - 1.0).abs() < 1e-6 && (p[1] - 2.0).abs() < 1e-6, "{p:?}");
    }
}
