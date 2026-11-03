//! `coll` (collision mesh) and `prim` (collision primitives) decoding, and
//! the per-model collider set built from them.
//!
//! Layout, as found in the retail PC data:
//!
//! ```text
//! coll                    one per collision mesh; NAME is the model's name
//!   NAME  cstr model name
//!   MASK  u8 collision mask (optional, see [`Mask`])
//!   NODE  cstr skel node the vertices are in the space of
//!   INFO  u32 vertex count, u32 tree node count, u32 leaf count,
//!         u32 total leaf index count, f32x6 bounds (min, max)
//!   POSI  f32x3 per vertex
//!   TREE  preorder binary tree: every NODE is followed by its two subtrees
//!     NODE  u8x6 box (min xyz, max xyz) quantized into the parent's box
//!     LEAF  u8 n, u8x6 box (as NODE), u16 x n vertex indices of one
//!           convex polygon, in order around its edge
//! prim                    every primitive of one model
//!   INFO  cstr model name, u32 primitive count
//!   then per primitive, in this order:
//!     NAME  cstr (p_..., flags between dashes in the source name: p_-so-x)
//!     MASK  u8 collision mask (optional)
//!     PRNT  cstr skel node the primitive hangs from
//!     XFRM  f32x9 rotation (for row vectors, as skel XFRM), f32x3 translation
//!     DATA  u32 kind, f32x3 size (see [`PrimitiveShape`])
//! ```
//!
//! The quantized boxes nest: the root `NODE` box is relative to the `INFO`
//! bounds, every other box to its parent's dequantized box
//! (`lo + (hi - lo) * q / 255`). Positions and transforms are in the
//! engine's left-handed space (+Y up), in the space of their skel node.
//! [`build`] resolves them through the model's skeleton and converts them to
//! the right-handed model space of [`crate::model::gltf`] (X mirrored).
//!
//! Which shapes a mover collides with comes from the masks, the defaults in
//! [`effective_masks`] when a shape has none, and the entity class's
//! `SoldierCollision`-style properties ([`ClassCollision`]).

pub mod obj;
pub mod preview;

use ucfb::Chunk;

use crate::model::gltf::to_gltf_space;
use crate::model::{Aabb, Skeleton, Transform};

/// Errors from collision decoding. Bad data never panics; it returns one of these.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Ucfb(#[from] ucfb::Error),
    #[error("expected a {expected} chunk, got {got}")]
    WrongChunk { expected: &'static str, got: String },
    #[error("missing {0} chunk")]
    Missing(&'static str),
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Collision mask: which movers collide with a shape. Bits match the flag
/// letters artists put in primitive names (`p_-so-name` is soldier and
/// ordnance), confirmed against every masked primitive in the retail data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Mask(pub u8);

impl Mask {
    pub const NONE: Mask = Mask(0);
    /// `s`: soldiers (infantry movement).
    pub const SOLDIER: Mask = Mask(0x01);
    /// `v`: ground vehicles.
    pub const VEHICLE: Mask = Mask(0x02);
    /// `b`: buildings.
    pub const BUILDING: Mask = Mask(0x04);
    /// `t`: terrain.
    pub const TERRAIN: Mask = Mask(0x08);
    /// `o`: ordnance (bolts, bullets, grenades).
    pub const ORDNANCE: Mask = Mask(0x10);
    /// `f`: flyers.
    pub const FLYER: Mask = Mask(0x20);
    pub const ALL: Mask = Mask(0x3f);

    const LETTERS: [(Mask, char); 6] = [
        (Mask::SOLDIER, 's'),
        (Mask::VEHICLE, 'v'),
        (Mask::BUILDING, 'b'),
        (Mask::TERRAIN, 't'),
        (Mask::ORDNANCE, 'o'),
        (Mask::FLYER, 'f'),
    ];

    pub fn contains(self, other: Mask) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn intersects(self, other: Mask) -> bool {
        self.0 & other.0 != 0
    }

    /// The flag letters, `svbtof` order (`"so"` for soldier + ordnance), `-`
    /// for none, with unknown bits as hex.
    pub fn letters(self) -> String {
        let mut s: String = Self::LETTERS.iter().filter(|(m, _)| self.contains(*m)).map(|(_, c)| *c).collect();
        let unknown = self.0 & !Self::ALL.0;
        if unknown != 0 {
            s.push_str(&format!("+{unknown:#x}"));
        }
        if s.is_empty() { "-".into() } else { s }
    }
}

impl std::ops::BitOr for Mask {
    type Output = Mask;
    fn bitor(self, rhs: Mask) -> Mask {
        Mask(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for Mask {
    fn bitor_assign(&mut self, rhs: Mask) {
        self.0 |= rhs.0;
    }
}

impl std::ops::Not for Mask {
    type Output = Mask;
    fn not(self) -> Mask {
        Mask(!self.0 & Mask::ALL.0)
    }
}

impl std::ops::BitAnd for Mask {
    type Output = Mask;
    fn bitand(self, rhs: Mask) -> Mask {
        Mask(self.0 & rhs.0)
    }
}

/// One item of a [`CollisionMesh`] tree, in preorder.
#[derive(Debug, Clone, PartialEq)]
pub enum TreeItem {
    /// An inner node; its two subtrees follow it.
    Node { bounds: [u8; 6] },
    /// A leaf: index into [`CollisionMesh::polygons`].
    Leaf { bounds: [u8; 6], polygon: usize },
}

/// A decoded `coll`.
#[derive(Debug, Clone, Default)]
pub struct CollisionMesh {
    /// `NAME`: the model this mesh belongs to.
    pub name: String,
    /// `MASK`, when present.
    pub mask: Option<Mask>,
    /// `NODE`: the skel node the vertices are in the space of.
    pub node: String,
    /// `INFO` bounds, in node space (engine coordinates).
    pub bounds: Aabb,
    /// `POSI`, node space (engine coordinates).
    pub positions: Vec<[f32; 3]>,
    /// Convex polygons, vertex indices in order around the edge, one per leaf.
    pub polygons: Vec<Vec<u16>>,
    /// The bounding tree in preorder (see the module docs).
    pub tree: Vec<TreeItem>,
}

impl CollisionMesh {
    /// Fan-triangulated polygons, in stored order.
    pub fn triangles(&self) -> Vec<[u32; 3]> {
        let mut out = Vec::new();
        for p in &self.polygons {
            for w in 1..p.len().saturating_sub(1) {
                out.push([u32::from(p[0]), u32::from(p[w]), u32::from(p[w + 1])]);
            }
        }
        out
    }

    /// The dequantized box of every tree item (same order as [`Self::tree`]).
    pub fn tree_bounds(&self) -> Vec<Aabb> {
        fn deq(q: &[u8; 6], parent: &Aabb) -> Aabb {
            let at = |i: usize, v: u8| parent.min[i] + (parent.max[i] - parent.min[i]) * f32::from(v) / 255.0;
            Aabb { min: std::array::from_fn(|i| at(i, q[i])), max: std::array::from_fn(|i| at(i, q[i + 3])) }
        }
        let mut out = Vec::with_capacity(self.tree.len());
        // Stack of (parent box, children still to come).
        let mut stack: Vec<(Aabb, u8)> = vec![(self.bounds, 1)];
        for item in &self.tree {
            let Some(top) = stack.last_mut() else { break };
            let parent = top.0;
            top.1 -= 1;
            if top.1 == 0 {
                stack.pop();
            }
            match item {
                TreeItem::Node { bounds } => {
                    let b = deq(bounds, &parent);
                    out.push(b);
                    stack.push((b, 2));
                }
                TreeItem::Leaf { bounds, .. } => out.push(deq(bounds, &parent)),
            }
        }
        out
    }
}

/// The shape of a [`Primitive`], from `DATA`. Sizes are in meters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PrimitiveShape {
    /// Kind 0: radius in x.
    Sphere { radius: f32 },
    /// Kind 1: three radii. Only four retail primitives use it (walker feet),
    /// all with equal radii, so it is treated as a sphere of the largest.
    Ellipsoid { radii: [f32; 3] },
    /// Kind 2: radius in x, height in y; the axis is the local Y axis.
    Cylinder { radius: f32, height: f32 },
    /// Kind 4: half extents along the local axes.
    Box { half_extents: [f32; 3] },
    /// Kind 3: every retail one has size zero; no collider is built.
    Empty,
    /// Any other kind, kept as stored.
    Unknown { kind: u32, size: [f32; 3] },
}

/// One collision primitive of a `prim`.
#[derive(Debug, Clone, PartialEq)]
pub struct Primitive {
    pub name: String,
    /// `MASK`, when present.
    pub mask: Option<Mask>,
    /// `PRNT`: the skel node this primitive hangs from.
    pub parent: String,
    /// `XFRM`: placement relative to the parent node.
    pub transform: Transform,
    pub shape: PrimitiveShape,
}

/// A decoded `prim`: every collision primitive of one model.
#[derive(Debug, Clone, Default)]
pub struct PrimitiveSet {
    /// `INFO` model name.
    pub model: String,
    pub primitives: Vec<Primitive>,
}

fn expect(c: Chunk<'_>, id: &'static str) -> Result<()> {
    if c.id.0 != id.as_bytes()[..4] {
        return Err(Error::WrongChunk { expected: id, got: c.id.to_string() });
    }
    Ok(())
}

fn cstr_prefix(data: &[u8]) -> (&[u8], &[u8]) {
    match data.iter().position(|&b| b == 0) {
        Some(n) => (&data[..n], &data[n + 1..]),
        None => (data, &[]),
    }
}

fn read_mask(c: Chunk<'_>) -> Result<Mask> {
    Ok(Mask(c.reader().u8()?))
}

fn read_aabb(r: &mut ucfb::Reader<'_>) -> Result<Aabb> {
    let mut v = [0f32; 6];
    for x in &mut v {
        *x = r.f32()?;
    }
    Ok(Aabb { min: [v[0], v[1], v[2]], max: [v[3], v[4], v[5]] })
}

/// Decode a `coll` chunk. The leaf polygons, the `INFO` counts and the tree
/// shape are all checked; any mismatch is an error.
pub fn parse_mesh(coll: Chunk<'_>) -> Result<CollisionMesh> {
    expect(coll, "coll")?;
    let mut m = CollisionMesh::default();
    let (mut info, mut posi, mut tree) = (None, None, None);
    for c in coll.children() {
        let c = c?;
        match &c.id.0 {
            b"NAME" => m.name = c.as_cstr_lossy().into_owned(),
            b"MASK" => m.mask = Some(read_mask(c)?),
            b"NODE" => m.node = c.as_cstr_lossy().into_owned(),
            b"INFO" => {
                let mut r = c.reader();
                let counts = [r.u32()?, r.u32()?, r.u32()?, r.u32()?].map(|x| x as usize);
                info = Some(counts);
                m.bounds = read_aabb(&mut r)?;
            }
            b"POSI" => posi = Some(c),
            b"TREE" => tree = Some(c),
            _ => {}
        }
    }
    let [vertices, nodes, leaves, indices] = info.ok_or(Error::Missing("coll/INFO"))?;
    let posi = posi.ok_or(Error::Missing("coll/POSI"))?;
    if Some(posi.data.len()) != vertices.checked_mul(12) {
        return Err(Error::Invalid(format!("INFO says {vertices} vertices, POSI holds {} bytes", posi.data.len())));
    }
    let mut r = posi.reader();
    m.positions = Vec::with_capacity(vertices);
    for _ in 0..vertices {
        let p = [r.f32()?, r.f32()?, r.f32()?];
        if p.iter().any(|x| !x.is_finite()) {
            return Err(Error::Invalid("non-finite vertex position".into()));
        }
        m.positions.push(p);
    }
    let tree = tree.ok_or(Error::Missing("coll/TREE"))?;
    // Children still owed to open nodes; the root counts as one.
    let mut owed: usize = 1;
    let mut index_total = 0;
    for c in tree.children() {
        let c = c?;
        if owed == 0 {
            return Err(Error::Invalid(format!("TREE has items after its last leaf (at {:#x})", c.offset)));
        }
        let mut r = c.reader();
        match &c.id.0 {
            b"NODE" => {
                let bounds: [u8; 6] = r.bytes(6)?.try_into().unwrap_or_default();
                m.tree.push(TreeItem::Node { bounds });
                owed += 1;
            }
            b"LEAF" => {
                let n = usize::from(r.u8()?);
                let bounds: [u8; 6] = r.bytes(6)?.try_into().unwrap_or_default();
                let raw = r.bytes(n * 2)?;
                let poly: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|&b| u16::from_le_bytes(b)).collect();
                if n < 3 {
                    return Err(Error::Invalid(format!("leaf polygon with {n} vertices")));
                }
                if let Some(&bad) = poly.iter().find(|&&i| usize::from(i) >= vertices) {
                    return Err(Error::Invalid(format!("leaf index {bad} out of range for {vertices} vertices")));
                }
                index_total += n;
                m.tree.push(TreeItem::Leaf { bounds, polygon: m.polygons.len() });
                m.polygons.push(poly);
                owed -= 1;
            }
            _ => return Err(Error::Invalid(format!("unexpected {} in TREE", c.id))),
        }
    }
    if owed != 0 {
        return Err(Error::Invalid(format!("TREE ends with {owed} subtrees missing")));
    }
    let got = [m.tree.len() - m.polygons.len(), m.polygons.len(), index_total];
    if got != [nodes, leaves, indices] {
        return Err(Error::Invalid(format!(
            "INFO says {nodes} nodes, {leaves} leaves, {indices} indices; TREE has {}, {}, {}",
            got[0], got[1], got[2]
        )));
    }
    Ok(m)
}

/// Fields of a primitive read so far: name, mask, parent, transform.
type PendingPrimitive = (String, Option<Mask>, Option<String>, Option<Transform>);

/// Decode a `prim` chunk.
pub fn parse_primitives(prim: Chunk<'_>) -> Result<PrimitiveSet> {
    expect(prim, "prim")?;
    let mut set = PrimitiveSet::default();
    let mut count = None;
    // The primitive being read; NAME starts a new one, DATA ends it.
    let mut cur: Option<PendingPrimitive> = None;
    for c in prim.children() {
        let c = c?;
        match &c.id.0 {
            b"INFO" => {
                let (name, rest) = cstr_prefix(c.data);
                set.model = String::from_utf8_lossy(name).into_owned();
                let n = rest.get(..4).ok_or(Error::Invalid("prim/INFO has no count".into()))?;
                count = Some(u32::from_le_bytes([n[0], n[1], n[2], n[3]]) as usize);
            }
            b"NAME" => {
                if let Some((name, ..)) = cur.take() {
                    return Err(Error::Invalid(format!("primitive {name:?} has no DATA")));
                }
                cur = Some((c.as_cstr_lossy().into_owned(), None, None, None));
            }
            b"MASK" | b"PRNT" | b"XFRM" | b"DATA" => {
                let Some(p) = cur.as_mut() else {
                    return Err(Error::Invalid(format!("{} before the first primitive NAME", c.id)));
                };
                match &c.id.0 {
                    b"MASK" => p.1 = Some(read_mask(c)?),
                    b"PRNT" => p.2 = Some(c.as_cstr_lossy().into_owned()),
                    b"XFRM" => p.3 = Some(read_xfrm(c)?),
                    _ => {
                        let (name, mask, parent, transform) = cur.take().unwrap_or_default();
                        let parent = parent.ok_or_else(|| Error::Invalid(format!("primitive {name:?} has no PRNT")))?;
                        let transform =
                            transform.ok_or_else(|| Error::Invalid(format!("primitive {name:?} has no XFRM")))?;
                        let shape = read_shape(c)?;
                        set.primitives.push(Primitive { name, mask, parent, transform, shape });
                    }
                }
            }
            _ => {}
        }
    }
    if let Some((name, ..)) = cur {
        return Err(Error::Invalid(format!("primitive {name:?} has no DATA")));
    }
    let count = count.ok_or(Error::Missing("prim/INFO"))?;
    if count != set.primitives.len() {
        return Err(Error::Invalid(format!("INFO says {count} primitives, found {}", set.primitives.len())));
    }
    Ok(set)
}

fn read_xfrm(c: Chunk<'_>) -> Result<Transform> {
    let mut r = c.reader();
    let mut v = [0f32; 12];
    for x in &mut v {
        *x = r.f32()?;
        if !x.is_finite() {
            return Err(Error::Invalid("non-finite XFRM".into()));
        }
    }
    // Stored for row vectors like skel XFRM; transpose for column vectors.
    Ok(Transform {
        rotation: [[v[0], v[3], v[6]], [v[1], v[4], v[7]], [v[2], v[5], v[8]]],
        translation: [v[9], v[10], v[11]],
    })
}

fn read_shape(c: Chunk<'_>) -> Result<PrimitiveShape> {
    let mut r = c.reader();
    let kind = r.u32()?;
    let s = [r.f32()?, r.f32()?, r.f32()?];
    if s.iter().any(|x| !x.is_finite()) {
        return Err(Error::Invalid("non-finite primitive size".into()));
    }
    Ok(match kind {
        0 => PrimitiveShape::Sphere { radius: s[0] },
        1 => PrimitiveShape::Ellipsoid { radii: s },
        2 => PrimitiveShape::Cylinder { radius: s[0], height: s[1] },
        3 => PrimitiveShape::Empty,
        4 => PrimitiveShape::Box { half_extents: s },
        kind => PrimitiveShape::Unknown { kind, size: s },
    })
}

/// A collider ready for a physics engine, in its own frame (see
/// [`CollisionShape::pose`]).
#[derive(Debug, Clone, PartialEq)]
pub enum ColliderShape {
    /// Triangles, front faces counter-clockwise seen from outside (as glTF).
    TriMesh {
        vertices: Vec<[f32; 3]>,
        triangles: Vec<[u32; 3]>,
    },
    Cuboid {
        half_extents: [f32; 3],
    },
    Ball {
        radius: f32,
    },
    /// Axis along local +Y, centered on the origin.
    Cylinder {
        half_height: f32,
        radius: f32,
    },
}

/// Where a [`CollisionShape`] came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A `coll` mesh.
    Mesh,
    /// A `prim` primitive.
    Primitive,
}

/// One collider of a model, in model space: right-handed, +Y up, X mirrored
/// from the engine as in [`crate::model::gltf`].
#[derive(Debug, Clone, PartialEq)]
pub struct CollisionShape {
    /// Primitive name, or the model name for a mesh.
    pub name: String,
    pub source: Source,
    /// Skel node the shape hangs from.
    pub node: String,
    /// The stored `MASK`, if any.
    pub stored_mask: Option<Mask>,
    /// What collides with this shape (see [`effective_masks`]).
    pub mask: Mask,
    /// Model-space placement: `p_model = pose.apply(p_shape)`. Identity for
    /// meshes, whose vertices are already in model space.
    pub pose: Transform,
    pub shape: ColliderShape,
}

/// Every collider of one model.
#[derive(Debug, Clone, Default)]
pub struct ModelCollision {
    pub model: String,
    pub shapes: Vec<CollisionShape>,
    /// Problems that did not stop the build: nodes missing from the skeleton
    /// (identity used), primitives without a collider.
    pub warnings: Vec<String>,
}

/// The rotation of `t` as a unit quaternion `[x, y, z, w]`, for physics
/// engines. Assumes a proper rotation (orthonormal, determinant +1).
pub fn quaternion(t: &Transform) -> [f32; 4] {
    {
        let m = &t.rotation;
        let trace = m[0][0] + m[1][1] + m[2][2];
        let q = if trace > 0.0 {
            let s = (trace + 1.0).sqrt() * 2.0;
            [(m[2][1] - m[1][2]) / s, (m[0][2] - m[2][0]) / s, (m[1][0] - m[0][1]) / s, 0.25 * s]
        } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
            let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt() * 2.0;
            [0.25 * s, (m[0][1] + m[1][0]) / s, (m[0][2] + m[2][0]) / s, (m[2][1] - m[1][2]) / s]
        } else if m[1][1] > m[2][2] {
            let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).sqrt() * 2.0;
            [(m[0][1] + m[1][0]) / s, 0.25 * s, (m[1][2] + m[2][1]) / s, (m[0][2] - m[2][0]) / s]
        } else {
            let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).sqrt() * 2.0;
            [(m[0][2] + m[2][0]) / s, (m[1][2] + m[2][1]) / s, 0.25 * s, (m[1][0] - m[0][1]) / s]
        };
        let len = q.iter().map(|x| x * x).sum::<f32>().sqrt();
        if len > 0.0 { q.map(|x| x / len) } else { [0.0, 0.0, 0.0, 1.0] }
    }
}

/// An engine-space transform expressed in mirrored (glTF) space: `M T M`
/// with `M` the X mirror. Rotations stay proper rotations.
fn mirror_transform(t: &Transform) -> Transform {
    let s = [-1.0f32, 1.0, 1.0];
    Transform {
        rotation: std::array::from_fn(|i| std::array::from_fn(|j| t.rotation[i][j] * s[i] * s[j])),
        translation: to_gltf_space(t.translation),
    }
}

/// The entity class's say over collision: `SoldierCollision = "p_a"` and the
/// like. Each list, when present, replaces the default for its mover: the
/// named shapes collide with it and no others. `CollisionMesh` names every
/// mesh, `none` and `clear` name nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClassCollision {
    /// (mover bit, shape names), one entry per mover with a list.
    pub lists: Vec<(Mask, Vec<String>)>,
    /// `VehicleCollisionOnly = "p_x"` and the like: the shape collides with
    /// that mover only.
    pub only: Vec<(Mask, String)>,
    /// `TargetableCollision`: shapes the targeting reticle tests (no mask bit).
    pub targetable: Vec<String>,
}

/// Class properties that select collision shapes, as (name, mover bit).
pub const CLASS_PROPERTIES: [(&str, Mask); 6] = [
    ("SoldierCollision", Mask::SOLDIER),
    ("VehicleCollision", Mask::VEHICLE),
    ("BuildingCollision", Mask::BUILDING),
    ("TerrainCollision", Mask::TERRAIN),
    ("OrdnanceCollision", Mask::ORDNANCE),
    ("FlyerCollision", Mask::FLYER),
];

impl ClassCollision {
    /// Collect the collision properties from a class's `(name hash, value)`
    /// pairs (an `entc` `PROP` is a [`ucfb::fnv1a`] hash and a string).
    /// Repeated properties add to the list.
    pub fn from_props<'a>(props: impl IntoIterator<Item = (u32, &'a str)>) -> Self {
        let mut out = ClassCollision::default();
        let targetable = ucfb::fnv1a("TargetableCollision");
        for (hash, value) in props {
            let value = value.trim();
            if hash == targetable {
                out.targetable.push(value.to_owned());
                continue;
            }
            for (name, bit) in CLASS_PROPERTIES {
                if hash == ucfb::fnv1a(name) {
                    match out.lists.iter_mut().find(|(b, _)| *b == bit) {
                        Some((_, list)) => list.push(value.to_owned()),
                        None => out.lists.push((bit, vec![value.to_owned()])),
                    }
                } else if hash == ucfb::fnv1a(&format!("{name}Only")) {
                    out.only.push((bit, value.to_owned()));
                }
            }
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.lists.is_empty() && self.only.is_empty() && self.targetable.is_empty()
    }
}

fn names_shape(list: &[String], name: &str, source: Source) -> bool {
    list.iter()
        .any(|n| n.eq_ignore_ascii_case(name) || (source == Source::Mesh && n.eq_ignore_ascii_case("CollisionMesh")))
}

/// The mask each shape of a model collides with, given `(source, stored
/// mask, name)` per shape. A stored mask is used as is. Without one:
///
/// - a mesh collides with everything;
/// - a primitive collides with everything except ordnance, and with
///   ordnance too when the model has no collision mesh.
///
/// Then `class` overrides apply. These defaults are not stored in the data.
/// They are inferred: on Mos Eisley the unmasked meshes are the only thing
/// covering most walls (the cantina's, for one), so soldiers must collide
/// with them, while unmasked primitives are furniture, ramps over rubble
/// and stair skirts, and supports; artists add `o` to a primitive
/// (`p_-so-`) when bullets should stop on it, which suggests it is not the
/// default. Class lists such as `SoldierCollision = "CollisionMesh"` on
/// models with unmasked vehicle primitives fit the same reading.
pub fn effective_masks(shapes: &[(Source, Option<Mask>, &str)], class: &ClassCollision) -> Vec<Mask> {
    let has_mesh = shapes.iter().any(|s| s.0 == Source::Mesh);
    let mut out: Vec<Mask> = shapes
        .iter()
        .map(|&(source, stored, _)| match (stored, source) {
            (Some(m), _) => m,
            (None, Source::Primitive) if has_mesh => Mask::ALL & !Mask::ORDNANCE,
            (None, _) => Mask::ALL,
        })
        .collect();
    for (bit, list) in &class.lists {
        for (s, m) in shapes.iter().zip(&mut out) {
            *m = if names_shape(list, s.2, s.0) { *m | *bit } else { *m & !*bit };
        }
    }
    for (bit, name) in &class.only {
        for (s, m) in shapes.iter().zip(&mut out) {
            if names_shape(std::slice::from_ref(name), s.2, s.0) {
                *m = *bit;
            }
        }
    }
    out
}

/// Build the collider set of `model` from its collision meshes and
/// primitives, resolving nodes through `skel`. A node the skeleton lacks
/// counts as identity. For meshes that is silent: a mesh `NODE` is often the
/// source mesh's name rather than a skel node (641 retail meshes), and those
/// meshes line up with the render mesh as stored. For primitives it adds a
/// warning.
pub fn build(
    model: &str,
    meshes: &[&CollisionMesh],
    prims: Option<&PrimitiveSet>,
    skel: Option<&Skeleton>,
    class: &ClassCollision,
) -> ModelCollision {
    let mut out = ModelCollision { model: model.to_owned(), ..Default::default() };
    let world = skel.map(Skeleton::world_transforms).unwrap_or_default();
    let node_xf = |node: &str| skel.and_then(|k| k.find(node)).and_then(|i| world.get(i).copied());
    for mesh in meshes {
        let xf = node_xf(&mesh.node).unwrap_or(Transform::IDENTITY);
        let vertices = mesh.positions.iter().map(|&p| to_gltf_space(xf.apply(p))).collect();
        // Leaf polygons face inward under a right-handed cross product in
        // engine space (every retail mesh has negative signed volume, the
        // opposite of render meshes). Mirroring X flips that, so the stored
        // order is counter-clockwise seen from outside, as glTF wants.
        let triangles = mesh.triangles();
        out.shapes.push(CollisionShape {
            name: mesh.name.clone(),
            source: Source::Mesh,
            node: mesh.node.clone(),
            stored_mask: mesh.mask,
            mask: Mask::NONE,
            pose: Transform::IDENTITY,
            shape: ColliderShape::TriMesh { vertices, triangles },
        });
    }
    for p in prims.map(|s| s.primitives.as_slice()).unwrap_or_default() {
        let shape = match p.shape {
            PrimitiveShape::Sphere { radius } => ColliderShape::Ball { radius },
            PrimitiveShape::Ellipsoid { radii } => {
                ColliderShape::Ball { radius: radii.into_iter().fold(0.0, f32::max) }
            }
            PrimitiveShape::Cylinder { radius, height } => {
                ColliderShape::Cylinder { half_height: height * 0.5, radius }
            }
            PrimitiveShape::Box { half_extents } => ColliderShape::Cuboid { half_extents },
            PrimitiveShape::Empty => continue,
            PrimitiveShape::Unknown { kind, .. } => {
                out.warnings.push(format!("primitive {:?} has unknown kind {kind}; skipped", p.name));
                continue;
            }
        };
        let xf = node_xf(&p.parent).unwrap_or_else(|| {
            let msg = format!("primitive {:?}: node {:?} not in skeleton; identity used", p.name, p.parent);
            out.warnings.push(msg);
            Transform::IDENTITY
        });
        out.shapes.push(CollisionShape {
            name: p.name.clone(),
            source: Source::Primitive,
            node: p.parent.clone(),
            stored_mask: p.mask,
            mask: Mask::NONE,
            pose: mirror_transform(&xf.then_after(&p.transform)),
            shape,
        });
    }
    let keys: Vec<(Source, Option<Mask>, &str)> =
        out.shapes.iter().map(|s| (s.source, s.stored_mask, s.name.as_str())).collect();
    let masks = effective_masks(&keys, class);
    for (s, m) in out.shapes.iter_mut().zip(masks) {
        s.mask = m;
    }
    out
}

impl CollisionShape {
    /// Triangles approximating the shape in model space (meshes exactly;
    /// spheres and cylinders with `segments` around), front faces
    /// counter-clockwise. For export and previews, not for physics.
    pub fn tessellate(&self, segments: usize) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
        let segments = segments.clamp(3, 256);
        let (verts, tris) = match &self.shape {
            ColliderShape::TriMesh { vertices, triangles } => return (vertices.clone(), triangles.clone()),
            ColliderShape::Cuboid { half_extents: h } => {
                let v: Vec<[f32; 3]> = (0..8)
                    .map(|i| {
                        [
                            if i & 1 != 0 { h[0] } else { -h[0] },
                            if i & 2 != 0 { h[1] } else { -h[1] },
                            if i & 4 != 0 { h[2] } else { -h[2] },
                        ]
                    })
                    .collect();
                let quads = [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]];
                let t = quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
                (v, t)
            }
            ColliderShape::Ball { radius } => {
                let rings = segments / 2 + 1;
                let mut v = Vec::new();
                for i in 0..=rings {
                    let theta = std::f32::consts::PI * i as f32 / rings as f32;
                    for j in 0..segments {
                        let phi = std::f32::consts::TAU * j as f32 / segments as f32;
                        v.push([
                            radius * theta.sin() * phi.cos(),
                            radius * theta.cos(),
                            radius * theta.sin() * phi.sin(),
                        ]);
                    }
                }
                let mut t = Vec::new();
                for i in 0..rings {
                    for j in 0..segments {
                        let a = (i * segments + j) as u32;
                        let b = (i * segments + (j + 1) % segments) as u32;
                        let c = a + segments as u32;
                        let d = b + segments as u32;
                        t.push([a, b, d]);
                        t.push([a, d, c]);
                    }
                }
                (v, t)
            }
            ColliderShape::Cylinder { half_height, radius } => {
                let mut v = Vec::new();
                for y in [-half_height, *half_height] {
                    for j in 0..segments {
                        let phi = std::f32::consts::TAU * j as f32 / segments as f32;
                        v.push([radius * phi.cos(), y, radius * phi.sin()]);
                    }
                }
                let n = segments as u32;
                v.push([0.0, -half_height, 0.0]);
                v.push([0.0, *half_height, 0.0]);
                let mut t = Vec::new();
                for j in 0..n {
                    let k = (j + 1) % n;
                    t.push([j, k, n + k]);
                    t.push([j, n + k, n + j]);
                    t.push([2 * n, k, j]);
                    t.push([2 * n + 1, n + j, n + k]);
                }
                (v, t)
            }
        };
        (verts.into_iter().map(|p| self.pose.apply(p)).collect(), tris)
    }

    /// Model-space bounds.
    pub fn aabb(&self) -> Aabb {
        let mut b = Aabb::empty();
        self.tessellate(16).0.into_iter().for_each(|p| b.grow(p));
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

    fn leaf(q: [u8; 6], idx: &[u16]) -> Vec<u8> {
        let mut v = vec![idx.len() as u8];
        v.extend(q);
        v.extend(idx.iter().flat_map(|i| i.to_le_bytes()));
        chunk(b"LEAF", &v)
    }

    /// A unit square split into two triangles under one node.
    fn square_coll(index_count: u32, extra_leaf: bool) -> Vec<u8> {
        let mut info = u32s(&[4, 1, 2, index_count]);
        info.extend(f32s(&[0.0, 0.0, 0.0, 2.0, 0.0, 2.0]));
        let posi = f32s(&[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 2.0, 0.0, 2.0, 0.0, 0.0, 2.0]);
        let mut tree = chunk(b"NODE", &[0, 0, 0, 255, 255, 255]);
        tree.extend(leaf([0, 0, 0, 255, 0, 255], &[0, 1, 2]));
        tree.extend(leaf([0, 0, 0, 255, 0, 128], &[0, 2, 3]));
        if extra_leaf {
            tree.extend(leaf([0; 6], &[0, 1, 2]));
        }
        let coll = [
            chunk(b"NAME", b"sq\0"),
            chunk(b"MASK", &[0x11]),
            chunk(b"NODE", b"root\0"),
            chunk(b"INFO", &info),
            chunk(b"POSI", &posi),
            chunk(b"TREE", &tree),
        ]
        .concat();
        chunk(b"ucfb", &chunk(b"coll", &coll))
    }

    fn first(bytes: &[u8]) -> Chunk<'_> {
        Chunk::root(bytes).unwrap().children().next().unwrap().unwrap()
    }

    #[test]
    fn parses_mesh_and_tree() {
        let bytes = square_coll(6, false);
        let m = parse_mesh(first(&bytes)).unwrap();
        assert_eq!(m.name, "sq");
        assert_eq!(m.mask, Some(Mask(0x11)));
        assert_eq!(m.mask.unwrap().letters(), "so");
        assert_eq!(m.triangles(), vec![[0, 1, 2], [0, 2, 3]]);
        let b = m.tree_bounds();
        assert_eq!(b.len(), 3);
        // Second leaf: z quantized to 128/255 of the parent's 0..2.
        assert!((b[2].max[2] - 2.0 * 128.0 / 255.0).abs() < 1e-6);
    }

    #[test]
    fn rejects_bad_counts_and_trees() {
        assert!(parse_mesh(first(&square_coll(7, false))).is_err());
        assert!(parse_mesh(first(&square_coll(6, true))).is_err());
    }

    #[test]
    fn corrupt_bytes_never_panic() {
        for bytes in [square_coll(6, false), prim_bytes(1, true)] {
            for i in 16..bytes.len() {
                for v in [0x00, 0x7f, 0xff] {
                    let mut b = bytes.clone();
                    b[i] = v;
                    let Ok(root) = Chunk::root(&b) else { continue };
                    let Some(Ok(c)) = root.children().next() else { continue };
                    if let Ok(m) = parse_mesh(c) {
                        let _ = (m.triangles(), m.tree_bounds());
                    }
                    if let Ok(s) = parse_primitives(c) {
                        let mc = build("m", &[], Some(&s), None, &ClassCollision::default());
                        mc.shapes.iter().for_each(|s| drop(s.tessellate(8)));
                    }
                }
            }
        }
    }

    fn prim_bytes(count: u32, with_data: bool) -> Vec<u8> {
        let mut info = b"model\0".to_vec();
        info.extend(u32s(&[count]));
        // 90 degrees about Y, stored for row vectors; then +1 in X.
        let xfrm = f32s(&[0.0, 0.0, -1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        let mut data = u32s(&[2]);
        data.extend(f32s(&[0.5, 2.0, 0.0]));
        let mut parts = vec![
            chunk(b"INFO", &info),
            chunk(b"NAME", b"p_-so-cyl\0"),
            chunk(b"MASK", &[0x11]),
            chunk(b"PRNT", b"root\0"),
            chunk(b"XFRM", &xfrm),
        ];
        if with_data {
            parts.push(chunk(b"DATA", &data));
        }
        chunk(b"ucfb", &chunk(b"prim", &parts.concat()))
    }

    #[test]
    fn parses_primitives() {
        let bytes = prim_bytes(1, true);
        let s = parse_primitives(first(&bytes)).unwrap();
        assert_eq!(s.model, "model");
        let p = &s.primitives[0];
        assert_eq!(p.mask, Some(Mask::SOLDIER | Mask::ORDNANCE));
        assert_eq!(p.shape, PrimitiveShape::Cylinder { radius: 0.5, height: 2.0 });
        let x = p.transform.apply([1.0, 0.0, 0.0]);
        // Row vector times the stored matrix: (1,0,0) -> row 0 = (0,0,-1), then +1 X.
        assert!((x[0] - 1.0).abs() < 1e-6 && (x[2] + 1.0).abs() < 1e-6, "{x:?}");
        assert!(parse_primitives(first(&prim_bytes(2, true))).is_err());
        assert!(parse_primitives(first(&prim_bytes(1, false))).is_err());
    }

    #[test]
    fn builds_mirrored_colliders() {
        let bytes = prim_bytes(1, true);
        let set = parse_primitives(first(&bytes)).unwrap();
        let mc = build("model", &[], Some(&set), None, &ClassCollision::default());
        let s = &mc.shapes[0];
        assert_eq!(s.shape, ColliderShape::Cylinder { half_height: 1.0, radius: 0.5 });
        // Engine translation +1 X becomes -1 X.
        assert_eq!(s.pose.translation, [-1.0, 0.0, 0.0]);
        let q = quaternion(&s.pose);
        assert!((q.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 1e-5);
        let b = s.aabb();
        assert!((b.max[1] - 1.0).abs() < 1e-5 && (b.min[1] + 1.0).abs() < 1e-5, "{b:?}");
    }

    #[test]
    fn default_and_class_masks() {
        let shapes = [(Source::Mesh, None, "m"), (Source::Primitive, None, "p_a"), (Source::Primitive, None, "p_b")];
        let m = effective_masks(&shapes, &ClassCollision::default());
        assert_eq!(m[0], Mask::ALL);
        assert_eq!(m[1], Mask::ALL & !Mask::ORDNANCE);
        // Primitives alone also stop ordnance.
        assert_eq!(effective_masks(&shapes[1..], &ClassCollision::default())[0], Mask::ALL);
        let props = [
            (ucfb::fnv1a("SoldierCollision"), "CollisionMesh"),
            (ucfb::fnv1a("OrdnanceCollision"), "p_b"),
            (ucfb::fnv1a("VehicleCollisionOnly"), "p_a"),
        ];
        let class = ClassCollision::from_props(props);
        let m = effective_masks(&shapes, &class);
        assert!(m[0].contains(Mask::SOLDIER) && !m[0].contains(Mask::ORDNANCE));
        assert_eq!(m[1], Mask::VEHICLE);
        assert!(m[2].contains(Mask::ORDNANCE) && !m[2].contains(Mask::SOLDIER));
    }
}
