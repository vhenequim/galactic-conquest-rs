//! World layers (`wrld`), paths (`path`) and the AI planning graph (`plan`)
//! of a map, plus the command posts that tie them together.
//!
//! Layout, as found in the retail PC data:
//!
//! ```text
//! wrld                     one per world layer
//!   NAME  cstr layer name ("tat2", "tat2_design", "tat2_con", ...)
//!   TNAM  cstr terrain, SNAM cstr sky (base layer only)
//!   INFO  u32 region count, u32 instance count
//!   regn  INFO { TYPE cstr shape (box/sphere/cylinder), NAME cstr,
//!                XFRM f32x12, SIZE f32x3 }, PROP*
//!   inst  INFO { TYPE cstr class, NAME cstr, XFRM f32x12 }, PROP*
//!   Hint  INFO { TYPE cstr decimal hint type, NAME cstr, XFRM f32x12 }, PROP*
//!   BARR  INFO { NAME cstr, XFRM f32x12, SIZE f32x3, FLAG u32 class bits }
//!   anim  INFO { cstr name, f32 duration, u8 loop, u8 local },
//!         ROTK* / POSK* (41 bytes: f32 time, f32x3 value, u8 interpolation,
//!         f32x6 spline tangents)
//!   anmg  INFO { cstr name, u8 x2 }, ANIM* { cstr animation, cstr instance }
//!   anmh  INFO { u8 count, count x cstr (root first, then its children) }
//! PROP     u32 FNV-1a key hash, cstr value (see props for known keys)
//! XFRM     f32x9 rotation (rows are the local axes, for row vectors:
//!          p_world = p_local * M + t), f32x3 translation t
//! path     see path; plan: see plan
//! entc     BASE cstr parent class, TYPE cstr class, PROP* (only BASE, TYPE
//!          and the GeometryName PROP are read here, by ClassParents)
//! ```
//!
//! A map file has layers at the top level, always loaded (for Mos Eisley:
//! `tat2` with terrain, sky, buildings, regions, barriers and hint nodes;
//! `tat2_design`; `tat2_soundregions`; `tat2_collision`), and layers inside
//! `lvl_` sub-levels, one sub-level per game mode, which a mission script
//! loads by name (`ReadDataFile("TAT\\tat2.lvl", "tat2_con")` for conquest).
//! A sub-level's hash is the FNV-1a of that name and its main layer usually
//! carries the same name. Paths are grouped per layer by the hash of the
//! layer name; plans sit at top level and in some sub-levels.
//!
//! Everything spatial is converted to the same right-handed, +Y up space as
//! the glTF export ([`crate::model::gltf::to_gltf_space`] mirrors X), so a
//! model exported there and placed with an instance's [`Pose`] lands where
//! the game puts it. `wrld` transforms and `plan` positions are engine space
//! (mirror X); `path` positions keep the editor frame, whose Z is negated
//! (see [`path`]). The XFRM row convention was checked on tat2's docking bay,
//! turned 60 degrees: only rows-as-local-axes lines its inner structure up
//! with the barriers and capture region placed around it.

pub mod config;
pub mod path;
pub mod plan;
pub mod props;

use std::collections::HashMap;

use ucfb::{Chunk, fnv1a};

pub use path::{Path, PathNode};
pub use plan::{Connection, Hub, Plan};

/// Errors from world decoding. A bad chunk never panics; it returns one of these.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Ucfb(#[from] ucfb::Error),
    #[error(transparent)]
    Walk(#[from] crate::WalkError),
    #[error("expected a {expected} chunk, got {got}")]
    WrongChunk { expected: &'static str, got: String },
    #[error("missing {what} in chunk at offset {offset:#x}")]
    Missing { what: &'static str, offset: usize },
    #[error("chunk at offset {offset:#x}: {what}")]
    Invalid { offset: usize, what: String },
    #[error("chunk at offset {offset:#x} nests too deep")]
    TooDeep { offset: usize },
}

pub type Result<T> = std::result::Result<T, Error>;

/// Engine space to the right-handed space used here (mirror X).
pub fn mirror(p: [f32; 3]) -> [f32; 3] {
    crate::model::gltf::to_gltf_space(p)
}

/// Rotate `v` by the unit quaternion `q` (`[x, y, z, w]`).
pub fn quat_rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let [x, y, z, w] = q;
    // t = 2 * cross(q.xyz, v); v' = v + w * t + cross(q.xyz, t)
    let t = [2.0 * (y * v[2] - z * v[1]), 2.0 * (z * v[0] - x * v[2]), 2.0 * (x * v[1] - y * v[0])];
    [
        v[0] + w * t[0] + (y * t[2] - z * t[1]),
        v[1] + w * t[1] + (z * t[0] - x * t[2]),
        v[2] + w * t[2] + (x * t[1] - y * t[0]),
    ]
}

/// Where an object sits: right-handed, +Y up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub position: [f32; 3],
    /// Columns are the object's local X, Y, Z axes in world space (column
    /// vectors: `world = rotation * local + position`).
    pub rotation: [[f32; 3]; 3],
}

impl Default for Pose {
    fn default() -> Self {
        Self { position: [0.0; 3], rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] }
    }
}

impl Pose {
    /// From a munged `XFRM` (engine space, row-vector rotation). With the
    /// mirror S = diag(-1, 1, 1) the right-handed rotation is S R^T S, so
    /// column `j` is row `j` mirrored and, for `j = 0`, negated.
    pub fn from_xfrm(m: &[f32; 12]) -> Self {
        let row = |j: usize| [m[3 * j], m[3 * j + 1], m[3 * j + 2]];
        let flip = |v: [f32; 3], s: f32| {
            let v = mirror(v);
            [v[0] * s, v[1] * s, v[2] * s]
        };
        Self {
            position: mirror([m[9], m[10], m[11]]),
            rotation: [flip(row(0), -1.0), flip(row(1), 1.0), flip(row(2), 1.0)],
        }
    }

    /// Determinant of the rotation: +1 for a proper rotation, -1 when it
    /// also mirrors (every retail `BARR` matrix does).
    pub fn determinant(&self) -> f32 {
        let [a, b, c] = self.rotation;
        a[0] * (b[1] * c[2] - b[2] * c[1]) - b[0] * (a[1] * c[2] - a[2] * c[1]) + c[0] * (a[1] * b[2] - a[2] * b[1])
    }

    /// The same pose with a mirroring rotation made proper by flipping the
    /// local X axis. Shapes symmetric in local X (barrier rectangles) are
    /// unchanged by this.
    pub fn proper(mut self) -> Self {
        if self.determinant() < 0.0 {
            self.rotation[0] = self.rotation[0].map(|v| -v);
        }
        self
    }

    /// A local point (right-handed model space, as glTF exports it) in world space.
    pub fn transform_point(&self, p: [f32; 3]) -> [f32; 3] {
        let r = &self.rotation;
        std::array::from_fn(|i| r[0][i] * p[0] + r[1][i] * p[1] + r[2][i] * p[2] + self.position[i])
    }

    /// A world point in local space (the rotation is orthonormal).
    pub fn inverse_transform_point(&self, p: [f32; 3]) -> [f32; 3] {
        let d = [p[0] - self.position[0], p[1] - self.position[1], p[2] - self.position[2]];
        self.rotation.map(|c| c[0] * d[0] + c[1] * d[1] + c[2] * d[2])
    }

    /// The local +Z axis in world space (where models face).
    pub fn forward(&self) -> [f32; 3] {
        self.rotation[2]
    }

    /// Heading about +Y in radians: 0 faces +Z, positive turns toward +X.
    pub fn yaw(&self) -> f32 {
        let f = self.forward();
        f[0].atan2(f[2])
    }

    /// The rotation as a unit quaternion `[x, y, z, w]` (glTF order).
    pub fn quaternion(&self) -> [f32; 4] {
        let [c0, c1, c2] = self.rotation;
        // m[row][col] = rotation[col][row]
        let (m00, m11, m22) = (c0[0], c1[1], c2[2]);
        let tr = m00 + m11 + m22;
        let q = if tr > 0.0 {
            let s = (tr + 1.0).sqrt() * 2.0;
            [(c1[2] - c2[1]) / s, (c2[0] - c0[2]) / s, (c0[1] - c1[0]) / s, 0.25 * s]
        } else if m00 > m11 && m00 > m22 {
            let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
            [0.25 * s, (c1[0] + c0[1]) / s, (c2[0] + c0[2]) / s, (c1[2] - c2[1]) / s]
        } else if m11 > m22 {
            let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
            [(c1[0] + c0[1]) / s, 0.25 * s, (c2[1] + c1[2]) / s, (c2[0] - c0[2]) / s]
        } else {
            let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
            [(c2[0] + c0[2]) / s, (c2[1] + c1[2]) / s, 0.25 * s, (c0[1] - c1[0]) / s]
        };
        let n = q.iter().map(|x| x * x).sum::<f32>().sqrt();
        if n > 0.0 { q.map(|x| x / n) } else { [0.0, 0.0, 0.0, 1.0] }
    }
}

/// A `PROP`: key hash and string value.
#[derive(Debug, Clone, PartialEq)]
pub struct Property {
    pub hash: u32,
    pub value: String,
}

impl Property {
    /// The key's name when [`props`] knows it.
    pub fn name(&self) -> Option<&'static str> {
        props::name(self.hash)
    }
}

/// First value of the property named `key` (matched by hash, so case-insensitively).
fn find_prop<'a>(props: &'a [Property], key: &str) -> Option<&'a str> {
    let h = fnv1a(key);
    props.iter().find(|p| p.hash == h).map(|p| p.value.as_str())
}

/// An object placed in the world: a building, a prop, a command post, a
/// vehicle spawn, a turret...
#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    /// ODF class (`TYPE`), such as `com_bldg_controlzone`.
    pub class: String,
    /// Instance name (`NAME`); scripts refer to objects by it.
    pub name: String,
    pub pose: Pose,
    pub properties: Vec<Property>,
}

impl Instance {
    /// Value of the property named `key`.
    pub fn prop(&self, key: &str) -> Option<&str> {
        find_prop(&self.properties, key)
    }

    /// `Team` (0 = neutral) when present and numeric.
    pub fn team(&self) -> Option<u32> {
        self.prop("Team")?.trim().parse().ok()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RegionShape {
    Box,
    Sphere,
    Cylinder,
    Other(String),
}

/// A volume in the world: capture and control zones, death zones, sound
/// spaces, map bounds...
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    pub shape: RegionShape,
    /// `INFO` `NAME`: what instances and scripts refer to the region by
    /// (`CaptureRegion = "CP1_Capture"`, matched case-insensitively). For
    /// effect regions it holds the effect and its parameters, such as
    /// `soundstream tat_amb_desert 1.0` or `deathregion`.
    pub name: String,
    pub pose: Pose,
    /// `SIZE`: box half extents along the local axes. Spheres and cylinders
    /// reuse it, see [`Region::radius`] and [`Region::half_height`].
    pub size: [f32; 3],
    pub properties: Vec<Property>,
}

impl Region {
    /// The editor label (`Name` property, e.g. "Region 4").
    pub fn label(&self) -> Option<&str> {
        find_prop(&self.properties, "Name")
    }

    /// Radius of a sphere or cylinder. The munged size of these shapes is
    /// not fully understood (most store equal x and z, some spheres put the
    /// radius in one axis and ~0 in the others); this takes the largest of
    /// x and z (and y for spheres). Inferred from the data, not verified.
    pub fn radius(&self) -> f32 {
        let [x, y, z] = self.size;
        match self.shape {
            RegionShape::Sphere => x.max(y).max(z),
            _ => x.max(z),
        }
    }

    /// Half height of a cylinder (`SIZE` y). Inferred, not verified.
    pub fn half_height(&self) -> f32 {
        self.size[1]
    }

    /// True when `p` (world space) is inside the region.
    pub fn contains(&self, p: [f32; 3]) -> bool {
        let l = self.pose.inverse_transform_point(p);
        let [sx, sy, sz] = self.size;
        match self.shape {
            RegionShape::Sphere => l.iter().map(|v| v * v).sum::<f32>() <= self.radius().powi(2),
            RegionShape::Cylinder => l[0].hypot(l[2]) <= self.radius() && l[1].abs() <= self.half_height(),
            _ => l[0].abs() <= sx && l[1].abs() <= sy && l[2].abs() <= sz,
        }
    }
}

/// An AI barrier: a rectangle on the ground that the classes in `flags` will
/// not path through.
#[derive(Debug, Clone, PartialEq)]
pub struct Barrier {
    pub name: String,
    /// The stored matrices all mirror local X (determinant -1); this pose is
    /// made proper with [`Pose::proper`], which leaves the rectangle as is.
    pub pose: Pose,
    /// `SIZE`: half extents; y is always 0.
    pub size: [f32; 3],
    /// Class bits, the same as [`plan::CLASS_SOLDIER`] and friends.
    pub flags: u32,
}

impl Barrier {
    /// Corners on the ground (x, z), in order around the rectangle.
    pub fn corners(&self) -> [[f32; 2]; 4] {
        let [sx, _, sz] = self.size;
        [[-sx, -sz], [sx, -sz], [sx, sz], [-sx, sz]].map(|[x, z]| {
            let p = self.pose.transform_point([x, 0.0, z]);
            [p[0], p[2]]
        })
    }
}

/// A hint node: a spot that tells bots where to snipe, take cover, mine...
#[derive(Debug, Clone, PartialEq)]
pub struct HintNode {
    /// `TYPE` parsed as a number (see [`HintNode::kind_name`]).
    pub kind: Option<u32>,
    pub name: String,
    pub pose: Pose,
    pub properties: Vec<Property>,
}

impl HintNode {
    /// The type's name in the editor's hint list (0 snipe, 1 patrol, 2 cover,
    /// 3 access, 4 jet jump, 5 mine, 6 land, 7 fly, 8 slice, 9 vehicle cover).
    /// Taken from the mod tools; retail data only uses 0, 2 and 4 to 8, and
    /// type 2 dominates infantry maps as cover would. Not verified in game.
    pub fn kind_name(&self) -> &'static str {
        const NAMES: [&str; 10] =
            ["snipe", "patrol", "cover", "access", "jetjump", "mine", "land", "fly", "slice", "vehiclecover"];
        self.kind.and_then(|k| NAMES.get(k as usize).copied()).unwrap_or("unknown")
    }
}

/// One `ROTK` or `POSK` key of a world animation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimKey {
    pub time: f32,
    /// Engine-space value as stored (rotation keys look like radians).
    pub value: [f32; 3],
    pub interpolation: u8,
    pub spline: [f32; 6],
}

/// A world animation (`anim`): keyed motion for doors, lifts, ships.
#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    pub name: String,
    pub duration: f32,
    pub looping: bool,
    pub local: bool,
    pub rotation_keys: Vec<AnimKey>,
    pub position_keys: Vec<AnimKey>,
}

/// An animation group (`anmg`): animations bound to instances, played together.
#[derive(Debug, Clone, PartialEq)]
pub struct AnimationGroup {
    pub name: String,
    /// The two `INFO` bytes after the name (meaning unknown).
    pub flags: [u8; 2],
    /// `(animation, instance)` pairs.
    pub members: Vec<(String, String)>,
}

/// An animation hierarchy (`anmh`): instances that move with a root.
#[derive(Debug, Clone, PartialEq)]
pub struct AnimationHierarchy {
    pub root: String,
    pub children: Vec<String>,
}

/// One `wrld`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layer {
    pub name: String,
    /// Hash of the `lvl_` sub-level the layer sits in (`None` at top level).
    pub sublevel: Option<u32>,
    /// `TNAM` and `SNAM`.
    pub terrain: Option<String>,
    pub sky: Option<String>,
    pub instances: Vec<Instance>,
    pub regions: Vec<Region>,
    pub barriers: Vec<Barrier>,
    pub hints: Vec<HintNode>,
    pub animations: Vec<Animation>,
    pub animation_groups: Vec<AnimationGroup>,
    pub animation_hierarchies: Vec<AnimationHierarchy>,
}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    let b = &b[..end];
    std::str::from_utf8(b).map_or_else(|_| b.iter().map(|&c| char::from(c)).collect(), str::to_owned)
}

/// Split NUL-terminated strings off the front of `b`.
fn cstrs(mut b: &[u8], n: usize) -> Option<(Vec<String>, &[u8])> {
    let mut out = Vec::new();
    for _ in 0..n {
        let end = b.iter().position(|&c| c == 0)?;
        out.push(cstr(&b[..end]));
        b = &b[end + 1..];
    }
    Some((out, b))
}

fn read_xfrm(c: Chunk<'_>) -> Result<Pose> {
    let mut r = c.reader();
    let mut m = [0f32; 12];
    for v in &mut m {
        *v = r.f32()?;
    }
    Ok(Pose::from_xfrm(&m))
}

fn read_f32x3(c: Chunk<'_>) -> Result<[f32; 3]> {
    let mut r = c.reader();
    Ok([r.f32()?, r.f32()?, r.f32()?])
}

fn read_prop(c: Chunk<'_>) -> Result<Property> {
    let mut r = c.reader();
    let hash = r.u32()?;
    Ok(Property { hash, value: cstr(r.remaining()) })
}

/// The `INFO` fields of an object (`TYPE`, `NAME`, `XFRM`, `SIZE`, `FLAG`)
/// and its `PROP`s.
#[derive(Default)]
struct Fields {
    kind: Option<String>,
    name: Option<String>,
    pose: Option<Pose>,
    size: Option<[f32; 3]>,
    flag: Option<u32>,
    props: Vec<Property>,
}

fn read_fields(obj: Chunk<'_>) -> Result<Fields> {
    let mut f = Fields::default();
    for c in obj.children() {
        let c = c?;
        if c.id == b"PROP" {
            f.props.push(read_prop(c)?);
        } else if c.id == b"INFO" {
            for i in c.children() {
                let i = i?;
                match &i.id.0 {
                    b"TYPE" => f.kind = Some(cstr(i.data)),
                    b"NAME" => f.name = Some(cstr(i.data)),
                    b"XFRM" => f.pose = Some(read_xfrm(i)?),
                    b"SIZE" => f.size = Some(read_f32x3(i)?),
                    b"FLAG" => f.flag = Some(i.reader().u32()?),
                    _ => return Err(Error::Invalid { offset: i.offset, what: format!("unknown {} in INFO", i.id) }),
                }
            }
        } else {
            return Err(Error::Invalid { offset: c.offset, what: format!("unknown {} in {}", c.id, obj.id) });
        }
    }
    Ok(f)
}

fn anim_key(c: Chunk<'_>) -> Result<AnimKey> {
    let mut r = c.reader();
    let time = r.f32()?;
    let value = [r.f32()?, r.f32()?, r.f32()?];
    let interpolation = r.u8()?;
    let mut spline = [0f32; 6];
    for s in &mut spline {
        *s = r.f32()?;
    }
    Ok(AnimKey { time, value, interpolation, spline })
}

fn parse_anim(c: Chunk<'_>) -> Result<Animation> {
    let info = c.child(b"INFO").ok_or(Error::Missing { what: "anim INFO", offset: c.offset })?;
    let bad = || Error::Invalid { offset: info.offset, what: "anim INFO too short".into() };
    let (name, rest) = cstrs(info.data, 1).ok_or_else(bad)?;
    if rest.len() < 6 {
        return Err(bad());
    }
    let mut a = Animation {
        name: name.into_iter().next().unwrap_or_default(),
        duration: f32::from_le_bytes(rest[..4].try_into().unwrap()),
        looping: rest[4] != 0,
        local: rest[5] != 0,
        rotation_keys: Vec::new(),
        position_keys: Vec::new(),
    };
    for k in c.children() {
        let k = k?;
        match &k.id.0 {
            b"ROTK" => a.rotation_keys.push(anim_key(k)?),
            b"POSK" => a.position_keys.push(anim_key(k)?),
            b"INFO" => {}
            _ => return Err(Error::Invalid { offset: k.offset, what: format!("unknown {} in anim", k.id) }),
        }
    }
    Ok(a)
}

fn parse_anmg(c: Chunk<'_>) -> Result<AnimationGroup> {
    let mut g = AnimationGroup { name: String::new(), flags: [0; 2], members: Vec::new() };
    for k in c.children() {
        let k = k?;
        let bad = |what: &str| Error::Invalid { offset: k.offset, what: what.into() };
        match &k.id.0 {
            b"INFO" => {
                let (n, rest) = cstrs(k.data, 1).ok_or_else(|| bad("anmg INFO without a name"))?;
                g.name = n.into_iter().next().unwrap_or_default();
                g.flags = [rest.first().copied().unwrap_or(0), rest.get(1).copied().unwrap_or(0)];
            }
            b"ANIM" => {
                let (s, _) = cstrs(k.data, 2).ok_or_else(|| bad("ANIM needs two strings"))?;
                g.members.push((s[0].clone(), s[1].clone()));
            }
            _ => return Err(bad(&format!("unknown {} in anmg", k.id))),
        }
    }
    Ok(g)
}

fn parse_anmh(c: Chunk<'_>) -> Result<AnimationHierarchy> {
    let info = c.child(b"INFO").ok_or(Error::Missing { what: "anmh INFO", offset: c.offset })?;
    let bad = || Error::Invalid { offset: info.offset, what: "anmh INFO malformed".into() };
    let (&n, rest) = info.data.split_first().ok_or_else(bad)?;
    let (mut names, _) = cstrs(rest, usize::from(n)).ok_or_else(bad)?;
    if names.is_empty() {
        return Err(bad());
    }
    let root = names.remove(0);
    Ok(AnimationHierarchy { root, children: names })
}

/// Decode one `wrld`. The `INFO` region and instance counts are checked
/// against what is stored.
pub fn parse_wrld(c: Chunk<'_>, sublevel: Option<u32>) -> Result<Layer> {
    if c.id != b"wrld" {
        return Err(Error::WrongChunk { expected: "wrld", got: c.id.to_string() });
    }
    let mut l = Layer { sublevel, ..Layer::default() };
    let mut counts = None;
    for k in c.children() {
        let k = k?;
        let missing = |what| Error::Missing { what, offset: k.offset };
        match &k.id.0 {
            b"NAME" => l.name = cstr(k.data),
            b"TNAM" => l.terrain = Some(cstr(k.data)),
            b"SNAM" => l.sky = Some(cstr(k.data)),
            b"INFO" => {
                let mut r = k.reader();
                counts = Some((r.u32()? as usize, r.u32()? as usize));
            }
            b"inst" => {
                let f = read_fields(k)?;
                l.instances.push(Instance {
                    class: f.kind.ok_or(missing("inst TYPE"))?,
                    name: f.name.ok_or(missing("inst NAME"))?,
                    pose: f.pose.ok_or(missing("inst XFRM"))?,
                    properties: f.props,
                });
            }
            b"regn" => {
                let f = read_fields(k)?;
                let shape = match f.kind.ok_or(missing("regn TYPE"))?.to_ascii_lowercase().as_str() {
                    "box" => RegionShape::Box,
                    "sphere" => RegionShape::Sphere,
                    "cylinder" => RegionShape::Cylinder,
                    other => RegionShape::Other(other.to_owned()),
                };
                l.regions.push(Region {
                    shape,
                    name: f.name.ok_or(missing("regn NAME"))?,
                    pose: f.pose.ok_or(missing("regn XFRM"))?,
                    size: f.size.ok_or(missing("regn SIZE"))?,
                    properties: f.props,
                });
            }
            b"Hint" => {
                let f = read_fields(k)?;
                l.hints.push(HintNode {
                    kind: f.kind.ok_or(missing("Hint TYPE"))?.trim().parse().ok(),
                    name: f.name.ok_or(missing("Hint NAME"))?,
                    pose: f.pose.ok_or(missing("Hint XFRM"))?,
                    properties: f.props,
                });
            }
            b"BARR" => {
                let f = read_fields(k)?;
                l.barriers.push(Barrier {
                    name: f.name.ok_or(missing("BARR NAME"))?,
                    pose: f.pose.ok_or(missing("BARR XFRM"))?.proper(),
                    size: f.size.ok_or(missing("BARR SIZE"))?,
                    flags: f.flag.ok_or(missing("BARR FLAG"))?,
                });
            }
            b"anim" => l.animations.push(parse_anim(k)?),
            b"anmg" => l.animation_groups.push(parse_anmg(k)?),
            b"anmh" => l.animation_hierarchies.push(parse_anmh(k)?),
            _ => return Err(Error::Invalid { offset: k.offset, what: format!("unknown {} in wrld", k.id) }),
        }
    }
    match counts {
        Some((r, i)) if (r, i) != (l.regions.len(), l.instances.len()) => Err(Error::Invalid {
            offset: c.offset,
            what: format!(
                "INFO says {r} regions and {i} instances, found {} and {}",
                l.regions.len(),
                l.instances.len()
            ),
        }),
        Some(_) => Ok(l),
        None => Err(Error::Missing { what: "wrld INFO", offset: c.offset }),
    }
}

/// A `lvl_` sub-level holding world data.
#[derive(Debug, Clone, PartialEq)]
pub struct SubLevel {
    pub hash: u32,
    /// The name whose FNV-1a is `hash`, when one was found among the names
    /// of its layers and `<map>_<mode>` candidates.
    pub name: Option<String>,
}

/// Mode suffixes tried when naming sub-levels (`<map>_<suffix>`).
pub const MODE_SUFFIXES: &[&str] = &[
    "con", "conquest", "ctf", "1flag", "2flag", "hunt", "tdm", "eli", "xl", "assault", "hero", "heroes", "c_con",
    "g_con", "ass", "cw", "gcw", "space", "campaign", "c", "g", "common", "cmn",
];

/// Everything world-related in one `.lvl` file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct World {
    pub layers: Vec<Layer>,
    pub paths: Vec<Path>,
    pub plans: Vec<Plan>,
    pub sublevels: Vec<SubLevel>,
}

impl World {
    /// Read every `wrld`, `path` and `plan` of a file, descending into
    /// sub-levels. Returns what decoded plus one error per chunk that did not.
    pub fn read(root: Chunk<'_>) -> (World, Vec<Error>) {
        let mut w = World::default();
        let mut errors: Vec<Error> = Vec::new();
        let mut order: Vec<u32> = Vec::new();
        let walk = crate::for_each_asset(root, &mut |c, lvl| {
            let res = match &c.id.0 {
                b"wrld" => parse_wrld(c, lvl).map(|l| w.layers.push(l)),
                b"path" => path::parse_paths(c, lvl).map(|p| w.paths.extend(p)),
                b"plan" => plan::parse_plan(c, lvl).map(|p| w.plans.push(p)),
                _ => return,
            };
            if let Some(h) = lvl.filter(|h| !order.contains(h)) {
                order.push(h);
            }
            if let Err(e) = res {
                errors.push(e);
            }
        });
        errors.extend(walk.into_iter().map(Error::from));
        w.sublevels = order.into_iter().map(|hash| SubLevel { hash, name: w.guess_sublevel_name(hash) }).collect();
        (w, errors)
    }

    /// The map's own name: the top-level layer with a terrain, else the first
    /// top-level layer.
    pub fn map_name(&self) -> Option<&str> {
        let top = || self.layers.iter().filter(|l| l.sublevel.is_none());
        top().find(|l| l.terrain.is_some()).or_else(|| top().next()).map(|l| l.name.as_str())
    }

    fn guess_sublevel_name(&self, hash: u32) -> Option<String> {
        let mut candidates: Vec<String> = self.layers.iter().map(|l| l.name.clone()).collect();
        if let Some(map) = self.map_name() {
            candidates.extend(MODE_SUFFIXES.iter().map(|s| format!("{map}_{s}")));
        }
        candidates.into_iter().find(|c| fnv1a(c) == hash)
    }

    /// Display name of a sub-level: its name, or the hash in hex.
    pub fn sublevel_name(&self, hash: u32) -> String {
        self.sublevels
            .iter()
            .find(|s| s.hash == hash)
            .and_then(|s| s.name.clone())
            .unwrap_or_else(|| format!("{hash:08x}"))
    }

    /// The sub-level conquest loads: the one named `<map>_con` or
    /// `<map>_conquest` (mission scripts load `tat2_con` for both eras).
    pub fn conquest_sublevel(&self) -> Option<u32> {
        let map = self.map_name()?;
        let want = [fnv1a(&format!("{map}_con")), fnv1a(&format!("{map}_conquest"))];
        self.sublevels.iter().map(|s| s.hash).find(|h| want.contains(h))
    }

    /// The world a mode sees: top-level layers, paths and plans plus those of
    /// the given sub-levels. Retail paths all sit in top-level chunks, so
    /// every mode sees every path (of any layer), as the game does: posts in
    /// one mode use spawn paths filed under another mode's layer.
    pub fn select(&self, sublevels: &[u32]) -> World {
        let keep = |s: Option<u32>| s.is_none_or(|h| sublevels.contains(&h));
        World {
            layers: self.layers.iter().filter(|l| keep(l.sublevel)).cloned().collect(),
            paths: self.paths.iter().filter(|p| keep(p.sublevel)).cloned().collect(),
            plans: self.plans.iter().filter(|p| keep(p.sublevel)).cloned().collect(),
            sublevels: self.sublevels.iter().filter(|s| sublevels.contains(&s.hash)).cloned().collect(),
        }
    }

    /// Every instance with the index of its layer.
    pub fn instances(&self) -> impl Iterator<Item = (usize, &Instance)> {
        self.layers.iter().enumerate().flat_map(|(i, l)| l.instances.iter().map(move |x| (i, x)))
    }

    /// Layer indices ordered for looking a name up from `layer`: itself, then
    /// layers of the same sub-level, then top-level layers, then the rest.
    fn lookup_order(&self, layer: usize) -> Vec<usize> {
        let sub = self.layers.get(layer).and_then(|l| l.sublevel);
        let mut order: Vec<usize> = (0..self.layers.len()).collect();
        order.sort_by_key(|&i| {
            let s = self.layers[i].sublevel;
            (i != layer, s != sub, s.is_some())
        });
        order
    }

    /// A region by name (case-insensitive), searched from `layer` outward.
    pub fn find_region(&self, name: &str, layer: usize) -> Option<&Region> {
        self.lookup_order(layer)
            .into_iter()
            .find_map(|i| self.layers[i].regions.iter().find(|r| r.name.eq_ignore_ascii_case(name)))
    }

    /// A path by name (case-insensitive), preferring paths of `layer`'s
    /// sub-level, then of top-level layers.
    pub fn find_path(&self, name: &str, layer: usize) -> Option<&Path> {
        let sub = self.layers.get(layer).and_then(|l| l.sublevel);
        let mut hits: Vec<&Path> = self.paths.iter().filter(|p| p.name.eq_ignore_ascii_case(name)).collect();
        hits.sort_by_key(|p| (p.sublevel != sub, p.sublevel.is_some()));
        hits.into_iter().next()
    }

    /// The layer a path belongs to (by the hash of the layer name).
    pub fn path_layer(&self, p: &Path) -> Option<&Layer> {
        self.layers.iter().find(|l| fnv1a(&l.name) == p.layer_hash)
    }

    /// Command posts: instances whose class descends from `commandpost` in
    /// `classes`. Instances of classes `classes` does not know count when
    /// they look like one (class name containing `controlzone`, or a
    /// `CaptureRegion` / `ControlRegion` property).
    pub fn command_posts(&self, classes: &ClassParents) -> Vec<CommandPost> {
        let mut out = Vec::new();
        for (li, layer) in self.layers.iter().enumerate() {
            for inst in &layer.instances {
                let by_class = classes.is_a(&inst.class, "commandpost");
                let looks = !classes.knows(&inst.class)
                    && (inst.class.to_ascii_lowercase().contains("controlzone")
                        || inst.prop("CaptureRegion").is_some()
                        || inst.prop("ControlRegion").is_some());
                if !by_class && !looks {
                    continue;
                }
                let capture_region = inst.prop("CaptureRegion").map(str::to_owned);
                let control_region = inst.prop("ControlRegion").map(str::to_owned);
                let spawn_path = inst.prop("SpawnPath").map(str::to_owned);
                out.push(CommandPost {
                    layer: li,
                    name: inst.name.clone(),
                    class: inst.class.clone(),
                    pose: inst.pose,
                    team: inst.team().unwrap_or(0),
                    label: inst.prop("Label").map(str::to_owned),
                    capture: capture_region.as_deref().and_then(|n| self.find_region(n, li)).cloned(),
                    control: control_region.as_deref().and_then(|n| self.find_region(n, li)).cloned(),
                    spawn: spawn_path.as_deref().and_then(|n| self.find_path(n, li)).cloned(),
                    capture_region,
                    control_region,
                    spawn_path,
                    by_class,
                });
            }
        }
        out
    }
}

/// A command post with its links resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct CommandPost {
    /// Index of the layer in the [`World`] it was found in.
    pub layer: usize,
    /// Instance name (`cp1`); mission scripts create posts by it.
    pub name: String,
    pub class: String,
    pub pose: Pose,
    /// Starting owner: 0 neutral, 1 and 2 the two armies (the mission
    /// script decides which side is which).
    pub team: u32,
    pub label: Option<String>,
    /// The linked names as stored, and what they resolved to.
    pub capture_region: Option<String>,
    pub control_region: Option<String>,
    pub spawn_path: Option<String>,
    pub capture: Option<Region>,
    pub control: Option<Region>,
    pub spawn: Option<Path>,
    /// True when found through the class table rather than by looks.
    pub by_class: bool,
}

/// Class ancestry from `entc`/`ordc`/`wpnc`/`expc` chunks: just each class's
/// `BASE` and `GeometryName`, enough to tell command posts apart and find a
/// class's model. Feed it the map file first and the shared files
/// (`ingame.lvl`) after; the first definition of a class wins.
#[derive(Debug, Clone, Default)]
pub struct ClassParents {
    base: HashMap<String, String>,
    geometry: HashMap<String, String>,
}

impl ClassParents {
    /// Add the classes of a file. Returns walk problems, as [`crate::for_each_asset`].
    pub fn add(&mut self, root: Chunk<'_>) -> Vec<crate::WalkError> {
        let geometry_hash = fnv1a("GeometryName");
        crate::for_each_asset(root, &mut |c, _| {
            if !matches!(&c.id.0, b"entc" | b"ordc" | b"wpnc" | b"expc") {
                return;
            }
            let (mut ty, mut base, mut geo) = (None, None, None);
            for k in c.children().flatten() {
                match &k.id.0 {
                    b"TYPE" => ty = Some(cstr(k.data).to_ascii_lowercase()),
                    b"BASE" => base = Some(cstr(k.data).to_ascii_lowercase()),
                    b"PROP" if k.data.len() >= 4 && k.data[..4] == geometry_hash.to_le_bytes() => {
                        geo = Some(cstr(&k.data[4..]));
                    }
                    _ => {}
                }
            }
            let Some(ty) = ty else { return };
            if let Some(g) = geo {
                self.geometry.entry(ty.clone()).or_insert(g);
            }
            self.base.entry(ty).or_insert_with(|| base.unwrap_or_default());
        })
    }

    pub fn knows(&self, class: &str) -> bool {
        self.base.contains_key(&class.to_ascii_lowercase())
    }

    pub fn base(&self, class: &str) -> Option<&str> {
        self.base.get(&class.to_ascii_lowercase()).map(String::as_str)
    }

    /// The `GeometryName` of a class, inherited from its ancestors.
    pub fn geometry(&self, class: &str) -> Option<&str> {
        let mut c = class.to_ascii_lowercase();
        for _ in 0..16 {
            if let Some(g) = self.geometry.get(&c) {
                return Some(g);
            }
            c = self.base.get(&c)?.clone();
        }
        None
    }

    /// True when `class` is `ancestor` or descends from it (case-insensitive;
    /// at most 16 levels, which also stops cycles).
    pub fn is_a(&self, class: &str, ancestor: &str) -> bool {
        let mut c = class.to_ascii_lowercase();
        for _ in 0..16 {
            if c.eq_ignore_ascii_case(ancestor) {
                return true;
            }
            match self.base.get(&c) {
                Some(b) if !b.is_empty() => c = b.clone(),
                _ => return false,
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = id.to_vec();
        v.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        v.extend_from_slice(payload);
        while !v.len().is_multiple_of(4) {
            v.push(0);
        }
        v
    }

    fn xfrm(rows: [[f32; 3]; 3], t: [f32; 3]) -> Vec<u8> {
        let mut v = Vec::new();
        for f in rows.iter().flatten().chain(&t) {
            v.extend_from_slice(&f.to_le_bytes());
        }
        chunk(b"XFRM", &v)
    }

    fn prop(key: &str, value: &str) -> Vec<u8> {
        let mut v = fnv1a(key).to_le_bytes().to_vec();
        v.extend_from_slice(value.as_bytes());
        v.push(0);
        chunk(b"PROP", &v)
    }

    const ID: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    fn sample() -> Vec<u8> {
        let mut info = chunk(b"TYPE", b"com_bldg_controlzone\0");
        info.extend(chunk(b"NAME", b"cp1\0"));
        info.extend(xfrm(ID, [10.0, 0.0, 5.0]));
        let mut inst = chunk(b"INFO", &info);
        inst.extend(prop("Team", "1"));
        inst.extend(prop("CaptureRegion", "CP1_Capture"));
        let mut rinfo = chunk(b"TYPE", b"box\0");
        rinfo.extend(chunk(b"NAME", b"cp1_capture\0"));
        rinfo.extend(xfrm(ID, [10.0, 0.0, 5.0]));
        rinfo.extend(chunk(b"SIZE", &[4f32, 2.0, 3.0].map(f32::to_le_bytes).concat()));
        let mut binfo = chunk(b"NAME", b"b0\0");
        binfo.extend(xfrm(ID, [0.0; 3]));
        binfo.extend(chunk(b"SIZE", &[1f32, 0.0, 2.0].map(f32::to_le_bytes).concat()));
        binfo.extend(chunk(b"FLAG", &31u32.to_le_bytes()));
        let mut w = chunk(b"NAME", b"tat2\0");
        w.extend(chunk(b"INFO", &[1u32, 1].map(u32::to_le_bytes).concat()));
        w.extend(chunk(b"regn", &chunk(b"INFO", &rinfo)));
        w.extend(chunk(b"inst", &inst));
        w.extend(chunk(b"BARR", &chunk(b"INFO", &binfo)));
        chunk(b"ucfb", &chunk(b"wrld", &w))
    }

    #[test]
    fn reads_layer_and_links_command_post() {
        let file = sample();
        let (w, errors) = World::read(Chunk::root(&file).unwrap());
        assert!(errors.is_empty(), "{errors:?}");
        let l = &w.layers[0];
        assert_eq!(l.instances[0].pose.position, [-10.0, 0.0, 5.0]);
        assert_eq!(l.barriers[0].flags, 31);
        let cps = w.command_posts(&ClassParents::default());
        assert_eq!(cps.len(), 1);
        assert_eq!(cps[0].team, 1);
        let cap = cps[0].capture.as_ref().expect("capture region resolved");
        assert!(cap.contains([-12.0, 1.0, 7.0]));
        assert!(!cap.contains([-15.0, 0.0, 5.0]));
    }

    #[test]
    fn wrong_info_count_is_an_error() {
        let mut file = sample();
        // INFO instance count 1 -> 2.
        let at = file.windows(8).position(|w| w == b"INFO\x08\0\0\0").unwrap();
        file[at + 12] = 2;
        let (_, errors) = World::read(Chunk::root(&file).unwrap());
        assert_eq!(errors.len(), 1);
    }

    #[test]
    fn pose_mirrors_and_keeps_handedness() {
        // 90 degrees about +Y in engine space, row-vector convention:
        // local +Z maps to engine +X (row 2 = (1, 0, 0)).
        let p = Pose::from_xfrm(&[0.0, 0.0, -1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 2.0, 3.0]);
        assert_eq!(p.position, [-1.0, 2.0, 3.0]);
        // Engine +X is right-handed -X.
        assert_eq!(p.forward(), [-1.0, 0.0, 0.0]);
        assert!((p.determinant() - 1.0).abs() < 1e-6);
        // A mirroring matrix (as BARR stores) is made proper without moving its rectangle.
        let m = Pose::from_xfrm(&[-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
        assert!((m.determinant() + 1.0).abs() < 1e-6);
        assert!((m.proper().determinant() - 1.0).abs() < 1e-6);
        let q = p.quaternion();
        let f = quat_rotate(q, [0.0, 0.0, 1.0]);
        assert!(f.iter().zip(p.forward()).all(|(x, y)| (x - y).abs() < 1e-5), "{f:?}");
        let back = p.inverse_transform_point(p.transform_point([1.0, 2.0, 3.0]));
        assert!(back.iter().zip([1.0, 2.0, 3.0]).all(|(x, y)| (x - y).abs() < 1e-5));
    }

    #[test]
    fn class_ancestry() {
        let mut e = chunk(b"BASE", b"commandpost\0");
        e.extend(chunk(b"TYPE", b"com_bldg_controlzone\0"));
        let mut e2 = chunk(b"BASE", b"com_bldg_controlzone\0");
        e2.extend(chunk(b"TYPE", b"my_cp\0"));
        let mut body = chunk(b"entc", &e);
        body.extend(chunk(b"entc", &e2));
        let file = chunk(b"ucfb", &body);
        let mut c = ClassParents::default();
        assert!(c.add(Chunk::root(&file).unwrap()).is_empty());
        assert!(c.is_a("MY_CP", "commandpost"));
        assert!(!c.is_a("prop", "commandpost"));
    }
}
