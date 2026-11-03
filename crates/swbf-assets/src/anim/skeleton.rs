//! `zaf_`: the skeleton an animation bank was authored against.
//!
//! Layout (ids inside `BIN_` read backwards, because the munger wrote them
//! as big-endian integers: `FFAZ` is "ZAFF", `LEKS` is "SKEL"):
//!
//! ```text
//! zaf_
//!   NAME  cstr bank name (matches the zaa_ it goes with, e.g. human_0)
//!   BIN_
//!     FFAZ
//!       SREV  u32 version (8)
//!       EZIS  u32 x9 counts; word 3 is the joint count, the rest unknown
//!       SLTM  LTAM records (unknown, likely collision materials)
//!       STSJ  TESJ records (unknown)
//!       SNKS  NIKS records (unknown: compressed vectors and colors)
//!       LEKS  TNOJ records, 44 bytes each:
//!               u32 bone hash (zero_crc of the name)
//!               f32x4 rotation quaternion (x, y, z, w), local to the parent
//!               f32x3 translation, local to the parent
//!               u32 parent hash, u32 first child hash, u32 next sibling
//!               hash (0 = none)
//!       SYXP, SDHS  (empty in retail data)
//! ```
//!
//! The joint transforms are the bind pose and equal the `skel` `XFRM` of
//! the models animated with the bank (checked on the soldier models), so
//! [`quat_to_transform`](super::quat_to_transform) of a joint gives the same
//! [`Transform`](crate::model::Transform) as the matching `skel` node.

use ucfb::Chunk;

use super::{Error, Result, bin_of};

/// One joint of a [`AnimSkeleton`].
#[derive(Debug, Clone, PartialEq)]
pub struct Joint {
    /// [`zero_crc`](super::names::zero_crc) of the bone name.
    pub bone: u32,
    /// Bind rotation, quaternion (x, y, z, w), engine space.
    pub rotation: [f32; 4],
    /// Bind translation, engine space.
    pub translation: [f32; 3],
    /// Parent's hash; `None` for roots.
    pub parent_bone: Option<u32>,
    /// Index of the parent in [`AnimSkeleton::joints`].
    pub parent: Option<usize>,
    pub first_child: Option<u32>,
    pub next_sibling: Option<u32>,
}

/// A decoded `zaf_`.
#[derive(Debug, Clone, Default)]
pub struct AnimSkeleton {
    pub name: String,
    /// `SREV`.
    pub version: u32,
    /// `EZIS` words.
    pub counts: Vec<u32>,
    pub joints: Vec<Joint>,
    /// Byte sizes of the sections not decoded (id as stored, size).
    pub other_sections: Vec<(String, usize)>,
}

impl AnimSkeleton {
    /// Index of the joint for a bone hash.
    pub fn find(&self, bone: u32) -> Option<usize> {
        self.joints.iter().position(|j| j.bone == bone)
    }
}

/// Joint record size in `LEKS`.
const JOINT_SIZE: usize = 44;

/// Decode a `zaf_` chunk.
pub fn parse_skeleton(zaf: Chunk<'_>) -> Result<AnimSkeleton> {
    if zaf.id != b"zaf_" {
        return Err(Error::WrongChunk { expected: "zaf_", got: zaf.id.to_string() });
    }
    let mut sk = AnimSkeleton { name: crate::asset_name(zaf).unwrap_or_default().into_owned(), ..Default::default() };
    let bin = bin_of(zaf)?;
    let ffaz = bin.children().next().ok_or(Error::Missing("zaf_/BIN_/FFAZ"))??;
    if ffaz.id != b"FFAZ" {
        return Err(Error::WrongChunk { expected: "FFAZ", got: ffaz.id.to_string() });
    }
    let mut leks = None;
    for c in ffaz.children() {
        let c = c?;
        match &c.id.0 {
            b"SREV" => sk.version = c.reader().u32()?,
            b"EZIS" => sk.counts = c.data.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect(),
            b"LEKS" => leks = Some(c),
            _ => sk.other_sections.push((c.id.to_string(), c.data.len())),
        }
    }
    let leks = leks.ok_or(Error::Missing("zaf_/LEKS"))?;
    for j in leks.children() {
        let j = j?;
        if j.id != b"TNOJ" {
            return Err(Error::WrongChunk { expected: "TNOJ", got: j.id.to_string() });
        }
        if j.data.len() < JOINT_SIZE {
            return Err(Error::Invalid(format!("joint record of {} bytes, expected {JOINT_SIZE}", j.data.len())));
        }
        let mut r = j.reader();
        let bone = r.u32()?;
        let rotation = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
        let translation = [r.f32()?, r.f32()?, r.f32()?];
        let opt = |h: u32| (h != 0).then_some(h);
        let (parent_bone, first_child, next_sibling) = (opt(r.u32()?), opt(r.u32()?), opt(r.u32()?));
        if rotation.iter().chain(&translation).any(|x| !x.is_finite()) {
            return Err(Error::Invalid(format!("joint {bone:#010x} has a non-finite transform")));
        }
        sk.joints.push(Joint { bone, rotation, translation, parent_bone, parent: None, first_child, next_sibling });
    }
    for i in 0..sk.joints.len() {
        if let Some(p) = sk.joints[i].parent_bone {
            sk.joints[i].parent = sk.find(p).filter(|&k| k != i);
        }
    }
    Ok(sk)
}
