//! `path`: named paths (spawn paths, patrol and vehicle routes, ...), one
//! `path` chunk per world layer, in the config encoding of [`super::config`].
//!
//! ```text
//! path
//!   NAME  u32 FNV-1a of the layer (wrld NAME) the paths belong to
//!   DATA Version = 10.0      DATA PathCount = n
//!   n times:
//!     DATA Path = "CP1_SpawnPath" (or "type_<type> <name>", see Path::kind)
//!     SCOP
//!       DATA Data, PathType, 3 unknown keys (always 0), [Layer], [SplineType "Hermite"]
//!       DATA Properties = count     SCOP { DATA <key hash> = value ... }
//!       DATA Nodes = count          SCOP
//!         DATA Node (no values)     SCOP
//!           DATA Position = x y z   DATA Knot, Data, Time, PauseTime
//!           DATA Rotation = w x y z DATA Properties = count  SCOP { ... }
//! ```
//!
//! Unlike `wrld` transforms, paths keep the editor's frame: the stored Z is
//! the negation of the engine's (every retail spawn path lies 2 to 10 m from
//! its command post with Z negated, 60 to 200 m away without). That frame is
//! the engine's space mirrored in Z (`M = diag(1, 1, -1)`), so positions
//! convert as (x, y, z) -> (x, y, -z).
//!
//! A node faces its local +Z turned by the stored rotation `R`, in the
//! editor frame, and that facing converts like a position: forward
//! (x, y, z) -> (x, y, -z). As a rotation of engine-space models, which face
//! +Z, that is `M R M Ry(180)`; for the quaternion, stored `w x y z`, it is
//! (w, x, y, z) -> `[x, y, z, w]` = (-z, w, -x, y). A spawn node at editor
//! yaw `t` faces engine yaw `180 - t`. The data shows it: read the other way
//! (plain `M R M`, half a turn apart), about 82 of the 453 rotated conquest
//! spawns of 15 maps face more open ground, and many face a wall at arm's
//! length; read this way, 371 do. Spawn nodes, which only turn about the
//! vertical, have their second and fourth components at zero, which only the
//! `w x y z` order makes a yaw. Not yet compared with the game itself.

use ucfb::{Chunk, fnv1a};

use super::config::{self, Entry, Value};
use super::{Error, Result};

/// A stored path position in the world space of [`super`] (the engine's):
/// the editor frame with Z negated.
pub fn editor_to_world(p: [f32; 3]) -> [f32; 3] {
    [p[0], p[1], -p[2]]
}

/// A config key/value pair whose key is known only by hash.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigProperty {
    pub hash: u32,
    pub values: Vec<Value>,
}

impl ConfigProperty {
    /// The key's name when it is one [`super::props::name`] knows.
    pub fn name(&self) -> Option<&'static str> {
        super::props::name(self.hash)
    }
}

/// One node of a [`Path`].
#[derive(Debug, Clone, PartialEq)]
pub struct PathNode {
    /// Right-handed, +Y up.
    pub position: [f32; 3],
    /// Unit quaternion `[x, y, z, w]` (glTF order), in the engine's space.
    pub rotation: [f32; 4],
    pub time: f32,
    pub pause_time: f32,
    /// `Knot` (always 0 in retail data).
    pub knot: f32,
    /// `Data` (0 to 3; meaning unknown).
    pub data: f32,
    pub properties: Vec<ConfigProperty>,
}

impl PathNode {
    /// Heading about +Y in radians: 0 faces +Z, positive turns toward +X.
    pub fn yaw(&self) -> f32 {
        let f = super::quat_rotate(self.rotation, [0.0, 0.0, 1.0]);
        f[0].atan2(f[2])
    }
}

/// A named path.
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    /// The path's name, as scripts and `SpawnPath` properties refer to it.
    pub name: String,
    /// The path's `type` property (`EntityPath`, `EntityFormation`,
    /// `patrolpath`, ...). The munger drops it from the properties and
    /// stores the name as `type_<type> <name>` (the `Properties` count still
    /// includes it); this undoes that.
    pub kind: Option<String>,
    /// FNV-1a of the layer (`wrld` NAME) this path belongs to.
    pub layer_hash: u32,
    /// Hash of the `lvl_` sub-level the `path` chunk sits in.
    pub sublevel: Option<u32>,
    /// `SplineType`: "Hermite", "Catmull-Rom", "Linear" or "None"; empty when absent.
    pub spline: String,
    /// `PathType` (0, or 2 on a few paths).
    pub path_type: f32,
    /// `Data` (0 to 3).
    pub data: f32,
    /// `Layer`: editor layer index, when stored.
    pub layer: Option<f32>,
    pub properties: Vec<ConfigProperty>,
    pub nodes: Vec<PathNode>,
}

impl Path {
    /// First value of a path property by key name (matched by hash, so
    /// case-insensitively).
    pub fn property(&self, key: &str) -> Option<&Value> {
        let h = fnv1a(key);
        self.properties.iter().find(|p| p.hash == h).and_then(|p| p.values.first())
    }
}

/// Key hashes used by paths.
mod key {
    pub const VERSION: u32 = 0x4671_ae97;
    pub const PATH_COUNT: u32 = 0x450a_b4c5;
    pub const PATH: u32 = 0x8487_4d36;
    pub const DATA: u32 = 0xd872_e2a5;
    pub const PATH_TYPE: u32 = 0x8934_8e46;
    pub const LAYER: u32 = 0x07a6_40f6;
    pub const SPLINE_TYPE: u32 = 0x8134_a814;
    pub const PROPERTIES: u32 = 0x11de_6cdc;
    pub const NODES: u32 = 0x514e_905a;
    pub const NODE: u32 = 0xb1c1_4e0d;
    pub const POSITION: u32 = 0x934f_4e0a;
    pub const ROTATION: u32 = 0x21ac_415f;
    pub const KNOT: u32 = 0x454b_c417;
    pub const TIME: u32 = 0x5d3c_9be4;
    pub const PAUSE_TIME: u32 = 0x3be5_554c;
}

/// Decode a `path` chunk into its paths. `PathCount`, `Nodes` and
/// `Properties` counts are checked against what is stored.
pub fn parse_paths(c: Chunk<'_>, sublevel: Option<u32>) -> Result<Vec<Path>> {
    if c.id != b"path" {
        return Err(Error::WrongChunk { expected: "path", got: c.id.to_string() });
    }
    let (entries, others) = config::read_entries(c)?;
    let name = others.iter().find(|o| o.id == b"NAME").ok_or(Error::Missing { what: "path NAME", offset: c.offset })?;
    let layer_hash = name.reader().u32()?;
    let invalid = |what: String| Error::Invalid { offset: c.offset, what };
    let count = entries.iter().find(|e| e.hash == key::PATH_COUNT).and_then(Entry::f32);
    let mut paths = Vec::new();
    for e in entries.iter().filter(|e| e.hash == key::PATH) {
        let name = e.str().ok_or_else(|| invalid("Path without a name".into()))?.to_owned();
        paths.push(parse_path(e, name, layer_hash, sublevel).map_err(invalid)?);
    }
    if count.is_some_and(|n| n as usize != paths.len()) {
        return Err(invalid(format!("PathCount {count:?} but {} paths stored", paths.len())));
    }
    if !entries.iter().any(|e| e.hash == key::VERSION) {
        return Err(invalid("no Version".into()));
    }
    Ok(paths)
}

/// The children of a `Properties` entry; `folded` properties are counted
/// but not stored (the path `type`, see [`Path::kind`]).
fn props(e: Option<&Entry>, folded: usize, what: &str) -> std::result::Result<Vec<ConfigProperty>, String> {
    let Some(e) = e else { return Ok(Vec::new()) };
    let out: Vec<ConfigProperty> =
        e.children.iter().map(|p| ConfigProperty { hash: p.hash, values: p.values.clone() }).collect();
    let n = e.f32().unwrap_or(0.0);
    if n as usize != out.len() + folded {
        return Err(format!("{what}: Properties says {n} but {} stored", out.len()));
    }
    Ok(out)
}

/// Split a stored path name `type_<type> <name>` into type and name.
pub fn split_kind(stored: &str) -> (Option<String>, String) {
    match stored.strip_prefix("type_").and_then(|rest| rest.split_once(' ')) {
        Some((kind, name)) => (Some(kind.to_owned()), name.to_owned()),
        None => (None, stored.to_owned()),
    }
}

fn floats<const N: usize>(e: &Entry, key: u32, what: &str) -> std::result::Result<[f32; N], String> {
    let v = e.child(key).ok_or_else(|| format!("{what}: missing key {key:#010x}"))?;
    let mut out = [0f32; N];
    if v.values.len() != N {
        return Err(format!("{what}: key {key:#010x} has {} values, expected {N}", v.values.len()));
    }
    for (o, x) in out.iter_mut().zip(&v.values) {
        *o = x.as_f32().ok_or_else(|| format!("{what}: key {key:#010x} holds a string"))?;
    }
    Ok(out)
}

fn parse_path(e: &Entry, stored: String, layer_hash: u32, sublevel: Option<u32>) -> std::result::Result<Path, String> {
    let (kind, name) = split_kind(&stored);
    let f = |k: u32| e.child(k).and_then(Entry::f32);
    let nodes_entry = e.child(key::NODES).ok_or_else(|| format!("path {name:?}: no Nodes"))?;
    let mut nodes = Vec::new();
    for n in nodes_entry.children.iter().filter(|n| n.hash == key::NODE) {
        let what = format!("path {name:?} node {}", nodes.len());
        let [x, y, z] = floats::<3>(n, key::POSITION, &what)?;
        let [w, qx, qy, qz] = floats::<4>(n, key::ROTATION, &what)?;
        let g = |k: u32| n.child(k).and_then(Entry::f32).unwrap_or(0.0);
        nodes.push(PathNode {
            position: editor_to_world([x, y, z]),
            // The facing converts like a position: M R M Ry(180).
            rotation: [-qz, w, -qx, qy],
            time: g(key::TIME),
            pause_time: g(key::PAUSE_TIME),
            knot: g(key::KNOT),
            data: g(key::DATA),
            properties: props(n.child(key::PROPERTIES), 0, &what)?,
        });
    }
    let declared = nodes_entry.f32().unwrap_or(0.0);
    if declared as usize != nodes.len() {
        return Err(format!("path {name:?}: Nodes says {declared} but {} stored", nodes.len()));
    }
    Ok(Path {
        spline: e.child(key::SPLINE_TYPE).and_then(Entry::str).unwrap_or_default().to_owned(),
        path_type: f(key::PATH_TYPE).unwrap_or(0.0),
        data: f(key::DATA).unwrap_or(0.0),
        layer: f(key::LAYER),
        properties: props(e.child(key::PROPERTIES), usize::from(kind.is_some()), &format!("path {name:?}"))?,
        nodes,
        name,
        kind,
        layer_hash,
        sublevel,
    })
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

    fn floats(hash: u32, v: &[f32]) -> Vec<u8> {
        let mut p = hash.to_le_bytes().to_vec();
        p.push(v.len() as u8);
        for f in v {
            p.extend_from_slice(&f.to_le_bytes());
        }
        p.extend_from_slice(&0u32.to_le_bytes());
        chunk(b"DATA", &p)
    }

    fn string(hash: u32, s: &str) -> Vec<u8> {
        let mut p = hash.to_le_bytes().to_vec();
        p.push(1);
        p.extend_from_slice(&4u32.to_le_bytes());
        p.extend_from_slice(&(s.len() as u32 + 1).to_le_bytes());
        p.extend_from_slice(s.as_bytes());
        p.push(0);
        chunk(b"DATA", &p)
    }

    /// One path with one node; `props_count` is the stored Properties count
    /// (no property entries follow).
    fn sample(name: &str, props_count: f32) -> Vec<u8> {
        let mut node = floats(key::POSITION, &[1.0, 2.0, 3.0]);
        node.extend(floats(key::ROTATION, &[0.5f32.sqrt(), 0.0, 0.5f32.sqrt(), 0.0]));
        node.extend(floats(key::TIME, &[1.0]));
        let mut nodes = floats(key::NODE, &[]);
        nodes.extend(chunk(b"SCOP", &node));
        let mut body = string(key::SPLINE_TYPE, "Hermite");
        body.extend(floats(key::PROPERTIES, &[props_count]));
        body.extend(chunk(b"SCOP", &[]));
        body.extend(floats(key::NODES, &[1.0]));
        body.extend(chunk(b"SCOP", &nodes));
        let mut file = chunk(b"NAME", &fnv1a("tat2").to_le_bytes());
        file.extend(floats(key::VERSION, &[10.0]));
        file.extend(floats(key::PATH_COUNT, &[1.0]));
        file.extend(string(key::PATH, name));
        file.extend(chunk(b"SCOP", &body));
        chunk(b"path", &file)
    }

    #[test]
    fn decodes_a_spawn_path() {
        let file = sample("CP1_SpawnPath", 0.0);
        let c = ucfb::ChunkIter::new(&file, 0).next().unwrap().unwrap();
        let p = parse_paths(c, None).unwrap();
        assert_eq!(p.len(), 1);
        let p = &p[0];
        assert_eq!((p.name.as_str(), p.kind.as_deref(), p.spline.as_str()), ("CP1_SpawnPath", None, "Hermite"));
        assert_eq!(p.layer_hash, fnv1a("tat2"));
        assert_eq!(p.nodes[0].position, [1.0, 2.0, -3.0]);
        // A stored quarter turn about +Y faces editor +X, which is engine +X
        // too (only Z is negated): yaw 90 degrees.
        assert!((p.nodes[0].yaw() - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        let f = crate::world::quat_rotate(p.nodes[0].rotation, [0.0, 0.0, 1.0]);
        assert!((f[0] - 1.0).abs() < 1e-5 && f[1].abs() < 1e-5 && f[2].abs() < 1e-5, "{f:?}");
    }

    #[test]
    fn type_folded_into_the_name() {
        let file = sample("type_EntityPath Path 8", 1.0);
        let c = ucfb::ChunkIter::new(&file, 0).next().unwrap().unwrap();
        let p = parse_paths(c, None).unwrap();
        assert_eq!((p[0].name.as_str(), p[0].kind.as_deref()), ("Path 8", Some("EntityPath")));
        // Without the folded type, a count one too high is an error.
        let file = sample("Path 8", 1.0);
        let c = ucfb::ChunkIter::new(&file, 0).next().unwrap().unwrap();
        assert!(parse_paths(c, None).is_err());
    }
}
