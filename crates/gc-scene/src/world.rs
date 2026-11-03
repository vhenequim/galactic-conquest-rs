//! `wrld` (placed instances, animations), `entc` (entity classes) and
//! `sky_` (sky dome) decoding, in the game's own space (right-handed, +Y
//! up, the scene's space too).
//!
//! Layout, as found in `gal/gal1.lvl`:
//!
//! ```text
//! wrld
//!   NAME, TNAM, SNAM  cstr (world, terrain and sky names)
//!   INFO  u32 x2
//!   inst  (one per placed object)
//!     INFO
//!       TYPE  cstr entity class
//!       NAME  cstr instance name
//!       XFRM  f32x9 rotation (for row vectors, p * M), f32x3 translation
//!     PROP  x n: u32 FNV-1a hash of the property name, cstr value
//!   regn  (regions; unused on the galaxy map)
//!   anim  (one per animation)
//!     INFO  cstr name, f32 duration (s), u8 looping, u8 local translation
//!     ROTK  x n: f32 time, f32x3 Euler angles (radians), u8 spline, f32x6
//!     POSK  x n: f32 time, f32x3 offset, u8 spline, f32x6
//!   anmg  (animation groups)
//!     INFO  cstr name, u8 play at start, u8 (unknown)
//!     ANIM  x n: cstr animation, cstr instance
//! entc  (one per entity class)
//!   BASE  cstr base class
//!   TYPE  cstr class name
//!   PROP  x n: u32 FNV-1a hash of the property name, cstr value
//! sky_
//!   NAME  4-byte hash
//!   DATA  u32 hash, u8 value count, values   (a section header when
//!   SCOP  ...                                  followed by its SCOP)
//! ```
//!
//! The trailing six floats of a key are always zero in the retail file
//! (presumably spline tangents) and are not kept. Property names are only
//! stored hashed ([`ucfb::fnv1a`]); the ones this module looks up are listed
//! as constants.

use std::collections::{BTreeMap, HashMap};

use swbf_assets::model::Transform;
use ucfb::Chunk;

/// Hash of `GeometryName`, the `entc` property naming a class's model.
pub fn geometry_name_hash() -> u32 {
    ucfb::fnv1a("GeometryName")
}

/// Errors from decoding world chunks. Bad data never panics.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Ucfb(#[from] ucfb::Error),
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// A placed object (`wrld/inst`), in game space.
#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    /// Entity class (`TYPE`).
    pub class: String,
    /// Instance name (`NAME`).
    pub name: String,
    /// Placement in the game's space.
    pub transform: Transform,
    /// `PROP` chunks: property name hash and value, in file order.
    pub props: Vec<(u32, String)>,
}

/// An entity class (`entc`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EntityClass {
    /// Class name (`TYPE`).
    pub name: String,
    /// Base class (`BASE`): another class, or a built-in one such as `prop`.
    pub base: String,
    /// `PROP` chunks: property name hash and value, in file order.
    pub props: Vec<(u32, String)>,
}

impl EntityClass {
    /// The first value of a property, by name hash.
    pub fn prop(&self, hash: u32) -> Option<&str> {
        self.props.iter().find(|(h, _)| *h == hash).map(|(_, v)| v.as_str())
    }
}

/// One animation key in game space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawKey {
    pub time: f32,
    pub value: [f32; 3],
    pub spline: u8,
}

/// A world animation (`wrld/anim`), in game space.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RawAnimation {
    pub name: String,
    pub duration: f32,
    pub looping: bool,
    pub local_translation: bool,
    /// Euler angles in radians.
    pub rotation_keys: Vec<RawKey>,
    pub position_keys: Vec<RawKey>,
}

/// An animation group (`wrld/anmg`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RawAnimationGroup {
    pub name: String,
    pub play_at_start: bool,
    /// (animation name, instance name) pairs.
    pub members: Vec<(String, String)>,
}

/// Everything decoded from one `wrld`.
#[derive(Debug, Clone, Default)]
pub struct World {
    pub name: String,
    pub instances: Vec<Instance>,
    pub animations: Vec<RawAnimation>,
    pub groups: Vec<RawAnimationGroup>,
}

/// Read a stored 12-float transform (row-vector rotation, then
/// translation) as a column-vector [`Transform`], like a `skel` `XFRM`.
pub fn transform_from_row_major(v: &[f32; 12]) -> Transform {
    Transform {
        rotation: [[v[0], v[3], v[6]], [v[1], v[4], v[7]], [v[2], v[5], v[8]]],
        translation: [v[9], v[10], v[11]],
    }
}

fn read_f32s<const N: usize>(r: &mut ucfb::Reader<'_>) -> Result<[f32; N]> {
    let mut out = [0f32; N];
    for x in &mut out {
        *x = r.f32()?;
    }
    Ok(out)
}

/// A `PROP` payload: `u32` hash then a NUL-terminated value.
fn parse_prop(c: Chunk<'_>) -> Result<(u32, String)> {
    let mut r = c.reader();
    let hash = r.u32()?;
    let rest = r.remaining();
    let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
    Ok((hash, String::from_utf8_lossy(&rest[..end]).into_owned()))
}

/// Split a payload into its leading C string and the bytes after the NUL.
fn split_cstr(data: &[u8]) -> (String, &[u8]) {
    match data.iter().position(|&b| b == 0) {
        Some(n) => (String::from_utf8_lossy(&data[..n]).into_owned(), &data[n + 1..]),
        None => (String::from_utf8_lossy(data).into_owned(), &[]),
    }
}

/// Decode one `inst` chunk.
pub fn parse_instance(inst: Chunk<'_>) -> Result<Instance> {
    let mut class = None;
    let mut name = None;
    let mut transform = None;
    let mut props = Vec::new();
    for c in inst.children() {
        let c = c?;
        match &c.id.0 {
            b"INFO" => {
                for f in c.children() {
                    let f = f?;
                    match &f.id.0 {
                        b"TYPE" => class = Some(f.as_cstr_lossy().into_owned()),
                        b"NAME" => name = Some(f.as_cstr_lossy().into_owned()),
                        b"XFRM" => transform = Some(transform_from_row_major(&read_f32s::<12>(&mut f.reader())?)),
                        _ => {}
                    }
                }
            }
            b"PROP" => props.push(parse_prop(c)?),
            _ => {}
        }
    }
    let name = name.ok_or_else(|| Error::Invalid(format!("inst at {:#x} has no NAME", inst.offset)))?;
    let class = class.ok_or_else(|| Error::Invalid(format!("inst {name} has no TYPE")))?;
    let transform = transform.ok_or_else(|| Error::Invalid(format!("inst {name} has no XFRM")))?;
    if transform.rotation.iter().flatten().chain(&transform.translation).any(|x| !x.is_finite()) {
        return Err(Error::Invalid(format!("inst {name} has a non-finite XFRM")));
    }
    Ok(Instance { class, name, transform, props })
}

/// Decode one `entc` chunk.
pub fn parse_entity_class(entc: Chunk<'_>) -> Result<EntityClass> {
    let mut class = EntityClass::default();
    let mut has_type = false;
    for c in entc.children() {
        let c = c?;
        match &c.id.0 {
            b"BASE" => class.base = c.as_cstr_lossy().into_owned(),
            b"TYPE" => {
                class.name = c.as_cstr_lossy().into_owned();
                has_type = true;
            }
            b"PROP" => class.props.push(parse_prop(c)?),
            _ => {}
        }
    }
    if !has_type || class.name.is_empty() {
        return Err(Error::Invalid(format!("entc at {:#x} has no TYPE", entc.offset)));
    }
    Ok(class)
}

fn parse_key(c: Chunk<'_>) -> Result<RawKey> {
    let mut r = c.reader();
    let time = r.f32()?;
    let value = read_f32s::<3>(&mut r)?;
    let spline = r.u8()?;
    if !time.is_finite() || value.iter().any(|x| !x.is_finite()) {
        return Err(Error::Invalid(format!("{} key at {:#x} is not finite", c.id, c.offset)));
    }
    Ok(RawKey { time, value, spline })
}

/// Decode one `anim` chunk.
pub fn parse_animation(anim: Chunk<'_>) -> Result<RawAnimation> {
    let mut a = RawAnimation::default();
    for c in anim.children() {
        let c = c?;
        match &c.id.0 {
            b"INFO" => {
                let (name, rest) = split_cstr(c.data);
                a.name = name;
                if rest.len() >= 4 {
                    let d = f32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]);
                    a.duration = if d.is_finite() { d } else { 0.0 };
                }
                a.looping = rest.get(4).is_some_and(|&b| b != 0);
                a.local_translation = rest.get(5).is_some_and(|&b| b != 0);
            }
            b"ROTK" => a.rotation_keys.push(parse_key(c)?),
            b"POSK" => a.position_keys.push(parse_key(c)?),
            _ => {}
        }
    }
    a.rotation_keys.sort_by(|x, y| x.time.total_cmp(&y.time));
    a.position_keys.sort_by(|x, y| x.time.total_cmp(&y.time));
    Ok(a)
}

/// Decode one `anmg` chunk.
pub fn parse_animation_group(anmg: Chunk<'_>) -> Result<RawAnimationGroup> {
    let mut g = RawAnimationGroup::default();
    for c in anmg.children() {
        let c = c?;
        match &c.id.0 {
            b"INFO" => {
                let (name, rest) = split_cstr(c.data);
                g.name = name;
                g.play_at_start = rest.first().is_some_and(|&b| b != 0);
            }
            b"ANIM" => {
                let (anim, rest) = split_cstr(c.data);
                let (instance, _) = split_cstr(rest);
                g.members.push((anim, instance));
            }
            _ => {}
        }
    }
    Ok(g)
}

/// Decode a `wrld` chunk.
pub fn parse_world(wrld: Chunk<'_>) -> Result<World> {
    let mut w = World::default();
    for c in wrld.children() {
        let c = c?;
        match &c.id.0 {
            b"NAME" => w.name = c.as_cstr_lossy().into_owned(),
            b"inst" => w.instances.push(parse_instance(c)?),
            b"anim" => w.animations.push(parse_animation(c)?),
            b"anmg" => w.groups.push(parse_animation_group(c)?),
            _ => {}
        }
    }
    Ok(w)
}

/// The model of every class, following `BASE` links until a class sets
/// `GeometryName`. Classes whose chain sets none are left out. Cycles in
/// bad data are cut. Model names are lowercased.
pub fn resolve_class_models(classes: &[EntityClass]) -> BTreeMap<String, String> {
    let by_name: HashMap<String, &EntityClass> = classes.iter().map(|c| (c.name.to_ascii_lowercase(), c)).collect();
    let geometry = geometry_name_hash();
    let mut out = BTreeMap::new();
    for class in classes {
        let mut cur = Some(class);
        let mut seen = 0;
        while let Some(c) = cur {
            if let Some(g) = c.prop(geometry).filter(|g| !g.is_empty()) {
                out.insert(class.name.clone(), g.to_ascii_lowercase());
                break;
            }
            seen += 1;
            if seen > classes.len() {
                break;
            }
            cur = by_name.get(&c.base.to_ascii_lowercase()).copied();
        }
    }
    out
}

/// The dome model named by a `sky_` chunk (`DomeInfo` / `DomeModel` /
/// `Geometry`), if any. Values that are strings are stored as
/// `u8 count, u32 tag, u32 length, bytes`.
pub fn sky_dome_models(sky: Chunk<'_>) -> Vec<String> {
    let geometry = ucfb::fnv1a("Geometry");
    let mut out = Vec::new();
    fn walk(c: Chunk<'_>, geometry: u32, out: &mut Vec<String>, depth: usize) {
        if depth > 16 {
            return;
        }
        for child in c.children().flatten() {
            match &child.id.0 {
                b"SCOP" => walk(child, geometry, out, depth + 1),
                b"DATA" => {
                    let d = child.data;
                    if d.len() < 13 || u32::from_le_bytes([d[0], d[1], d[2], d[3]]) != geometry {
                        continue;
                    }
                    let len = u32::from_le_bytes([d[9], d[10], d[11], d[12]]) as usize;
                    let bytes = &d[13..d.len().min(13usize.saturating_add(len))];
                    let (name, _) = split_cstr(bytes);
                    if !name.is_empty() {
                        out.push(name.to_ascii_lowercase());
                    }
                }
                _ => {}
            }
        }
    }
    walk(sky, geometry, &mut out, 0);
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = id.to_vec();
        v.extend((payload.len() as u32).to_le_bytes());
        v.extend_from_slice(payload);
        while !v.len().is_multiple_of(4) {
            v.push(0);
        }
        v
    }

    pub fn prop(name: &str, value: &str) -> Vec<u8> {
        let mut p = ucfb::fnv1a(name).to_le_bytes().to_vec();
        p.extend(value.as_bytes());
        p.push(0);
        chunk(b"PROP", &p)
    }

    pub fn inst(class: &str, name: &str, xfrm: [f32; 12]) -> Vec<u8> {
        let x: Vec<u8> = xfrm.iter().flat_map(|f| f.to_le_bytes()).collect();
        let info = [
            chunk(b"TYPE", format!("{class}\0").as_bytes()),
            chunk(b"NAME", format!("{name}\0").as_bytes()),
            chunk(b"XFRM", &x),
        ]
        .concat();
        chunk(b"inst", &[chunk(b"INFO", &info), prop("Team", "0")].concat())
    }

    pub fn entc(base: &str, name: &str, geometry: Option<&str>) -> Vec<u8> {
        let mut body =
            [chunk(b"BASE", format!("{base}\0").as_bytes()), chunk(b"TYPE", format!("{name}\0").as_bytes())].concat();
        if let Some(g) = geometry {
            body.extend(prop("GeometryName", g));
        }
        chunk(b"entc", &body)
    }

    fn first(bytes: &[u8]) -> Chunk<'_> {
        ucfb::ChunkIter::new(bytes, 0).next().unwrap().unwrap()
    }

    /// 90 degrees about Y for row vectors (rows are the images of the axes),
    /// then a move to (1, 2, 3).
    const TURN_Y: [f32; 12] = [0.0, 0.0, -1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 2.0, 3.0];

    #[test]
    fn parses_instance() {
        let bytes = inst("gal_prp_tatooine", "tat", TURN_Y);
        let i = parse_instance(first(&bytes)).unwrap();
        assert_eq!(i.class, "gal_prp_tatooine");
        assert_eq!(i.name, "tat");
        assert_eq!(i.props, vec![(ucfb::fnv1a("Team"), "0".to_owned())]);
        // Row 0 is the image of +X: (0, 0, -1).
        let x = i.transform.rotate([1.0, 0.0, 0.0]);
        assert!((x[2] + 1.0).abs() < 1e-6 && x[0].abs() < 1e-6, "{x:?}");
        assert_eq!(i.transform.translation, [1.0, 2.0, 3.0]);
    }

    #[test]
    fn rejects_bad_instances() {
        let no_name = chunk(b"inst", &chunk(b"INFO", &chunk(b"TYPE", b"x\0")));
        assert!(parse_instance(first(&no_name)).is_err());
        let mut nan = TURN_Y;
        nan[9] = f32::NAN;
        assert!(parse_instance(first(&inst("c", "n", nan))).is_err());
        let short = chunk(
            b"inst",
            &chunk(b"INFO", &[chunk(b"TYPE", b"c\0"), chunk(b"NAME", b"n\0"), chunk(b"XFRM", &[0; 8])].concat()),
        );
        assert!(parse_instance(first(&short)).is_err());
    }

    #[test]
    fn parses_world_and_animations() {
        let mut info = b"rotate\0".to_vec();
        info.extend(240f32.to_le_bytes());
        info.extend([1, 0]);
        let key = |t: f32, y: f32| {
            let mut k: Vec<u8> = [t, 0.1, y, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect();
            k.push(1);
            k.extend([0; 24]);
            chunk(b"ROTK", &k)
        };
        let anim = chunk(b"anim", &[chunk(b"INFO", &info), key(240.0, 6.0), key(0.0, 0.0)].concat());
        let mut ginfo = b"rotation\0".to_vec();
        ginfo.extend([1, 0]);
        let anmg = chunk(b"anmg", &[chunk(b"INFO", &ginfo), chunk(b"ANIM", b"rotate\0tat\0")].concat());
        let wrld =
            chunk(b"wrld", &[chunk(b"NAME", b"gal1\0"), inst("gal_prp_tatooine", "tat", TURN_Y), anim, anmg].concat());
        let w = parse_world(first(&wrld)).unwrap();
        assert_eq!(w.name, "gal1");
        assert_eq!(w.instances.len(), 1);
        let a = &w.animations[0];
        assert_eq!((a.name.as_str(), a.duration, a.looping), ("rotate", 240.0, true));
        // Keys come back sorted by time.
        assert_eq!(a.rotation_keys[0].time, 0.0);
        assert_eq!(a.rotation_keys[1].value, [0.1, 6.0, 0.0]);
        let g = &w.groups[0];
        assert!(g.play_at_start);
        assert_eq!(g.members, vec![("rotate".to_owned(), "tat".to_owned())]);
    }

    #[test]
    fn parses_classes_and_inherits_geometry() {
        let classes: Vec<EntityClass> = [
            entc("prop", "base_ship", Some("Ship_Model")),
            entc("base_ship", "my_ship", None),
            entc("my_ship", "my_ship2", None),
            entc("prop", "own", Some("own_model")),
            entc("prop", "bare", None),
            // A cycle must not hang.
            entc("loop_b", "loop_a", None),
            entc("loop_a", "loop_b", None),
        ]
        .iter()
        .map(|b| parse_entity_class(first(b)).unwrap())
        .collect();
        assert_eq!(classes[0].base, "prop");
        assert_eq!(classes[0].prop(geometry_name_hash()), Some("Ship_Model"));
        let m = resolve_class_models(&classes);
        assert_eq!(m.get("my_ship2").map(String::as_str), Some("ship_model"));
        assert_eq!(m.get("my_ship").map(String::as_str), Some("ship_model"));
        assert_eq!(m.get("own").map(String::as_str), Some("own_model"));
        assert!(!m.contains_key("bare") && !m.contains_key("loop_a"));
        assert!(parse_entity_class(first(&chunk(b"entc", &chunk(b"BASE", b"prop\0")))).is_err());
    }

    #[test]
    fn finds_sky_dome() {
        let mut d = ucfb::fnv1a("Geometry").to_le_bytes().to_vec();
        d.push(1);
        d.extend(4u32.to_le_bytes());
        d.extend(14u32.to_le_bytes());
        d.extend(b"gal1_sky_dome\0");
        let mut hdr = ucfb::fnv1a("DomeModel").to_le_bytes().to_vec();
        hdr.extend([0; 5]);
        let scop = chunk(b"SCOP", &chunk(b"DATA", &d));
        let sky = chunk(b"sky_", &[chunk(b"NAME", &[1, 2, 3, 4]), chunk(b"DATA", &hdr), scop].concat());
        assert_eq!(sky_dome_models(first(&sky)), vec!["gal1_sky_dome".to_owned()]);
    }
}
