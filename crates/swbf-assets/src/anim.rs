//! Skeletal animation: `zaa_` (animation banks) and `zaf_` (their
//! skeletons, see [`skeleton`]).
//!
//! Layout, as found in the retail PC data (ids inside `BIN_` read
//! backwards: the munger wrote them as big-endian integers, so `SMNA` is
//! "ANMS", `MINA` "ANIM", `TNJA` "AJNT", `TADA` "ADAT"):
//!
//! ```text
//! zaa_
//!   NAME  cstr bank name (human_0 ... human_4, humanfp, bdroid, ...)
//!   BIN_
//!     "SMNA" u32 0 (no size), u32 version (8), u32 track count (all
//!            clips), u32 TADA byte count, u32 clip count
//!     MINA  per clip, 16 bytes: u32 flags, u32 (always 0),
//!           u32 clip hash (zero_crc of the name), u16 frame count,
//!           u16 bone count
//!     TNJA  per clip, per bone, 48 bytes:
//!           u32 bone hash, u32 x4 rotation curve offsets (x, y, z, w),
//!           u32 x3 translation curve offsets (x, y, z),
//!           f32 x3 translation bias, f32 translation scale
//!     TADA  curve bytes (see [`codec`]); identical curves are shared
//! ```
//!
//! `TADA`'s declared size is the header's byte count rounded up to 4, and
//! may run up to 3 bytes past the end of `BIN_`; it is read up to the
//! header's count, clamped to what is there.
//!
//! Values: rotation component = step / 2047 (a quaternion x, y, z, w);
//! translation = bias + step * scale. Both are the bone's full local
//! transform relative to its parent, in the same engine space and the same
//! convention as a [`model`](crate::model) `skel` node (verified: the
//! `zaf_` bind pose equals the soldier models' `XFRM` through
//! [`quat_to_transform`]). Frames are 1/[`FPS`] s apart.
//!
//! A few retail frames carry a denormalized quaternion where the munger
//! flipped the quaternion's sign mid-curve (|q| up to 1.24, once 0);
//! decoding normalizes, and a zero quaternion takes the previous frame's.

pub mod codec;
pub mod names;
pub mod skeleton;

use ucfb::Chunk;

use crate::model::{Skeleton, Transform};
pub use names::{NameTable, zero_crc};
pub use skeleton::{AnimSkeleton, Joint, parse_skeleton};

/// Frames per second of the munged animations. Assumed: no field holds it;
/// 30 gives the soldier cycles natural speeds (a 19-frame run stride in
/// 0.63 s, a 21-frame walk in 0.7 s).
pub const FPS: f32 = 30.0;

/// Most decoded frames (over all tracks) one bank may hold, so a crafted
/// file cannot make us allocate without bound (shared curves let a tiny
/// `TADA` claim any number of frames). Retail banks stay under 0.1% of it.
pub const MAX_BANK_FRAMES: usize = 1 << 22;

/// Errors from animation decoding. Bad data never panics.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Ucfb(#[from] ucfb::Error),
    #[error("expected a {expected} chunk, got {got}")]
    WrongChunk { expected: &'static str, got: String },
    #[error("missing {0}")]
    Missing(&'static str),
    #[error("clip {clip:#010x} bone {bone:#010x}: {source}")]
    Curve { clip: u32, bone: u32, source: codec::CurveError },
    #[error("bank decodes to more than {MAX_BANK_FRAMES} track frames")]
    TooLarge,
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// One bone's keys in a clip. Each list holds one entry per frame, or a
/// single entry when the channel is constant over the clip.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// [`zero_crc`] of the bone name.
    pub bone: u32,
    /// Unit quaternions (x, y, z, w), engine space.
    pub rotations: Vec<[f32; 4]>,
    /// Engine space.
    pub translations: Vec<[f32; 3]>,
}

/// One animation of a bank.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// [`zero_crc`] of the name.
    pub hash: u32,
    /// Filled by [`AnimBank::resolve_names`].
    pub name: Option<String>,
    /// `MINA` flags. Unknown meaning; on the soldier banks locomotion cycles
    /// have 5, deaths 0x4004, most one-shots 4 or 0.
    pub flags: u32,
    pub frame_count: u32,
    pub tracks: Vec<Track>,
}

/// A bone's local transform at one instant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BonePose {
    pub bone: u32,
    /// Unit quaternion (x, y, z, w), engine space.
    pub rotation: [f32; 4],
    pub translation: [f32; 3],
}

impl BonePose {
    /// As a [`Transform`], the convention of `skel` nodes.
    pub fn transform(&self) -> Transform {
        quat_to_transform(self.rotation, self.translation)
    }
}

/// A decoded `zaa_`.
#[derive(Debug, Clone, Default)]
pub struct AnimBank {
    pub name: String,
    pub version: u32,
    pub clips: Vec<Clip>,
    /// Bytes of `TADA` that no curve reads. 0 on every retail bank: the
    /// curves tile the data exactly, which is how the codec was verified.
    pub unused_curve_bytes: usize,
}

impl AnimBank {
    /// The clip with this hash.
    pub fn clip(&self, hash: u32) -> Option<&Clip> {
        self.clips.iter().find(|c| c.hash == hash)
    }

    /// The clip with this name (hashed with [`zero_crc`]).
    pub fn clip_named(&self, name: &str) -> Option<&Clip> {
        self.clip(zero_crc(name))
    }

    /// Fill [`Clip::name`] from a table; returns how many resolved.
    pub fn resolve_names(&mut self, table: &NameTable) -> usize {
        let mut n = 0;
        for c in &mut self.clips {
            c.name = table.get(c.hash).map(str::to_owned);
            n += usize::from(c.name.is_some());
        }
        n
    }
}

impl Clip {
    /// Seconds from the first frame to the last.
    pub fn duration(&self) -> f32 {
        self.frame_count.saturating_sub(1) as f32 / FPS
    }

    /// How far a bone's translation moves from the first frame to the last.
    /// On the soldier clips root motion is on `DummyRoot`: e.g. +4.01 m
    /// along Z over `human_rifle_stand_runforward`'s 0.6 s (6.7 m/s).
    pub fn translation_delta(&self, bone: u32) -> Option<[f32; 3]> {
        let t = self.track(bone)?;
        let (a, b) = (t.translations.first()?, t.translations.last()?);
        Some(std::array::from_fn(|i| b[i] - a[i]))
    }

    /// The track for a bone hash.
    pub fn track(&self, bone: u32) -> Option<&Track> {
        self.tracks.iter().find(|t| t.bone == bone)
    }

    /// Every bone's local transform at `seconds`. Looping wraps time with a
    /// period of [`Clip::duration`]: the retail cycles end on a copy of their
    /// first pose (and root motion continues from there, see
    /// [`Clip::translation_delta`]). Otherwise time is clamped to the clip.
    pub fn sample(&self, seconds: f32, looping: bool) -> Vec<BonePose> {
        self.sample_frame(seconds * FPS, looping)
    }

    /// As [`Clip::sample`], with time in (fractional) frames.
    pub fn sample_frame(&self, frame: f32, looping: bool) -> Vec<BonePose> {
        let n = self.frame_count.max(1) as usize;
        let frame = if frame.is_finite() { frame } else { 0.0 };
        let (i0, i1, f) = if looping {
            // Retail cycles repeat their first pose as the last frame, so
            // the period is one frame short of the frame count.
            let period = (n - 1).max(1);
            let x = frame.rem_euclid(period as f32);
            let i0 = (x.floor() as usize).min(period - 1);
            (i0, (i0 + 1).min(n - 1), x - i0 as f32)
        } else {
            let x = frame.clamp(0.0, (n - 1) as f32);
            let i0 = x.floor() as usize;
            (i0, (i0 + 1).min(n - 1), x - i0 as f32)
        };
        self.tracks
            .iter()
            .map(|t| BonePose {
                bone: t.bone,
                rotation: nlerp(key(&t.rotations, i0), key(&t.rotations, i1), f),
                translation: lerp3(key(&t.translations, i0), key(&t.translations, i1), f),
            })
            .collect()
    }
}

/// Entry `i` of a per-frame list that may hold a single constant entry.
fn key<T: Copy + Default>(list: &[T], i: usize) -> T {
    list.get(i).or(list.last()).copied().unwrap_or_default()
}

fn lerp3(a: [f32; 3], b: [f32; 3], f: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * f)
}

/// Normalized linear quaternion blend along the shorter arc.
fn nlerp(a: [f32; 4], b: [f32; 4], f: f32) -> [f32; 4] {
    let d: f32 = (0..4).map(|i| a[i] * b[i]).sum();
    let s = if d < 0.0 { -1.0 } else { 1.0 };
    normalize4(std::array::from_fn(|i| a[i] + (s * b[i] - a[i]) * f)).unwrap_or(a)
}

fn normalize4(q: [f32; 4]) -> Option<[f32; 4]> {
    let len = q.iter().map(|x| x * x).sum::<f32>().sqrt();
    (len > 1e-3 && len.is_finite()).then(|| q.map(|x| x / len))
}

/// A quaternion (x, y, z, w) and translation as a [`Transform`]
/// (`p' = R p + t`, column vectors, row-major `R`), matching how
/// [`crate::model::parse_skeleton`] reads `XFRM`.
pub fn quat_to_transform(q: [f32; 4], translation: [f32; 3]) -> Transform {
    let [x, y, z, w] = q;
    Transform {
        rotation: [
            [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
            [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
            [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
        ],
        translation,
    }
}

/// An engine-space quaternion in glTF space (X mirrored, as
/// [`crate::model::gltf::to_gltf_space`] does for points): `S R S` with
/// `S = diag(-1, 1, 1)` is the rotation by (x, -y, -z, w).
pub fn quat_to_gltf(q: [f32; 4]) -> [f32; 4] {
    [q[0], -q[1], -q[2], q[3]]
}

/// A copy of `skel` with the local transform of every node that has a
/// bone in `pose` (matched by [`zero_crc`] of the node name) replaced.
/// Nodes the clip does not drive keep their bind transform, so the result
/// feeds [`crate::model::Model::posed`] directly.
pub fn pose_skeleton(skel: &Skeleton, pose: &[BonePose]) -> Skeleton {
    let mut out = skel.clone();
    for node in &mut out.nodes {
        let h = zero_crc(&node.name);
        if let Some(p) = pose.iter().find(|p| p.bone == h) {
            node.transform = p.transform();
        }
    }
    out
}

/// The `BIN_` child of a `zaa_` or `zaf_`.
pub(crate) fn bin_of(c: Chunk<'_>) -> Result<Chunk<'_>> {
    c.child(b"BIN_").ok_or(Error::Missing("BIN_"))
}

/// Bytes of one `TNJA` record.
const BONE_RECORD: usize = 48;
/// Bytes of one `MINA` record.
const CLIP_RECORD: usize = 16;
/// Rotation steps per unit.
const ROTATION_SCALE: f32 = 1.0 / 2047.0;

/// The `SMNA` sections, read without requiring the last one to fit (see
/// the module docs). Sizes are clamped to the bytes present.
fn sections(data: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut p = 24;
    while p + 8 <= data.len() {
        let id = [data[p], data[p + 1], data[p + 2], data[p + 3]];
        let size = u32::from_le_bytes([data[p + 4], data[p + 5], data[p + 6], data[p + 7]]) as usize;
        let start = p + 8;
        let end = start.saturating_add(size).min(data.len());
        out.push((id, &data[start..end]));
        p = start.saturating_add(size);
    }
    out
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Decode a `zaa_` chunk.
pub fn parse_bank(zaa: Chunk<'_>) -> Result<AnimBank> {
    if zaa.id != b"zaa_" {
        return Err(Error::WrongChunk { expected: "zaa_", got: zaa.id.to_string() });
    }
    let name = crate::asset_name(zaa).unwrap_or_default().into_owned();
    let bin = bin_of(zaa)?.data;
    if bin.len() < 24 || &bin[..4] != b"SMNA" {
        return Err(Error::Missing("zaa_/BIN_/SMNA"));
    }
    let (version, track_count, data_size, clip_count) =
        (u32_at(bin, 8), u32_at(bin, 12) as usize, u32_at(bin, 16) as usize, u32_at(bin, 20) as usize);
    let (mut mina, mut tnja, mut tada) = (None, None, None);
    for (id, body) in sections(bin) {
        match &id {
            b"MINA" => mina = Some(body),
            b"TNJA" => tnja = Some(body),
            b"TADA" => tada = Some(body),
            _ => {}
        }
    }
    let mina = mina.ok_or(Error::Missing("SMNA/MINA"))?;
    let tnja = tnja.ok_or(Error::Missing("SMNA/TNJA"))?;
    let tada = tada.ok_or(Error::Missing("SMNA/TADA"))?;
    let tada = &tada[..data_size.min(tada.len())];
    if clip_count.checked_mul(CLIP_RECORD).is_none_or(|n| n > mina.len()) {
        return Err(Error::Invalid(format!("{clip_count} clips do not fit MINA of {} bytes", mina.len())));
    }
    if track_count.checked_mul(BONE_RECORD).is_none_or(|n| n > tnja.len()) {
        return Err(Error::Invalid(format!("{track_count} tracks do not fit TNJA of {} bytes", tnja.len())));
    }
    let headers: Vec<(u32, u32, usize, usize)> = mina[..clip_count * CLIP_RECORD]
        .as_chunks::<CLIP_RECORD>()
        .0
        .iter()
        .map(|r| {
            let frames = u16::from_le_bytes([r[12], r[13]]);
            let bones = u16::from_le_bytes([r[14], r[15]]);
            (u32_at(r, 0), u32_at(r, 8), usize::from(frames), usize::from(bones))
        })
        .collect();
    let bones_total: usize = headers.iter().map(|h| h.3).sum();
    if bones_total != track_count {
        return Err(Error::Invalid(format!("clips have {bones_total} bones in all, header says {track_count}")));
    }
    let frames_total: usize = headers.iter().map(|h| h.2 * h.3).sum();
    if frames_total > MAX_BANK_FRAMES {
        return Err(Error::TooLarge);
    }
    let mut records = tnja.as_chunks::<BONE_RECORD>().0.iter();
    let mut spans: Vec<(usize, usize)> = Vec::with_capacity(track_count * 7);
    let mut clips = Vec::with_capacity(clip_count);
    for (flags, hash, frames, bones) in headers {
        let mut tracks = Vec::with_capacity(bones);
        for r in records.by_ref().take(bones) {
            let bone = u32_at(r, 0);
            let mut curve = |k: usize| {
                let off = u32_at(r, 4 + 4 * k) as usize;
                let (v, end) =
                    codec::decode(tada, off, frames).map_err(|source| Error::Curve { clip: hash, bone, source })?;
                spans.push((off, end));
                Ok(v)
            };
            let f32_at = |at: usize| f32::from_le_bytes([r[at], r[at + 1], r[at + 2], r[at + 3]]);
            let rot: Vec<Vec<i16>> = (0..4).map(&mut curve).collect::<Result<_>>()?;
            let loc: Vec<Vec<i16>> = (4..7).map(&mut curve).collect::<Result<_>>()?;
            let bias = [f32_at(32), f32_at(36), f32_at(40)];
            let scale = f32_at(44);
            if bias.iter().any(|x| !x.is_finite()) || !scale.is_finite() {
                return Err(Error::Invalid(format!("clip {hash:#010x} bone {bone:#010x}: non-finite parameters")));
            }
            let mut rotations: Vec<[f32; 4]> = Vec::with_capacity(frames.max(1));
            let mut prev = [0.0, 0.0, 0.0, 1.0];
            for (((x, y), z), w) in rot[0].iter().zip(&rot[1]).zip(&rot[2]).zip(&rot[3]) {
                let q = [*x, *y, *z, *w].map(|v| f32::from(v) * ROTATION_SCALE);
                prev = normalize4(q).unwrap_or(prev);
                rotations.push(prev);
            }
            let mut translations: Vec<[f32; 3]> = (loc[0].iter().zip(&loc[1]).zip(&loc[2]))
                .map(|((x, y), z)| [*x, *y, *z].map(f32::from))
                .map(|v| std::array::from_fn(|k| bias[k] + v[k] * scale))
                .collect();
            collapse(&mut rotations);
            collapse(&mut translations);
            // A zero-frame clip still gets one (bind-like) key per channel.
            if rotations.is_empty() {
                rotations.push(prev);
                translations.push(bias);
            }
            tracks.push(Track { bone, rotations, translations });
        }
        clips.push(Clip { hash, name: None, flags, frame_count: frames as u32, tracks });
    }
    Ok(AnimBank { name, version, clips, unused_curve_bytes: unused_bytes(spans, tada.len()) })
}

/// Bytes of `0..len` outside every `(start, end)` span.
fn unused_bytes(mut spans: Vec<(usize, usize)>, len: usize) -> usize {
    spans.sort_unstable();
    let (mut covered, mut reach) = (0, 0);
    for (a, b) in spans {
        let (a, b) = (a.max(reach), b.min(len));
        if b > a {
            covered += b - a;
        }
        reach = reach.max(b);
    }
    len - covered
}

/// Shrink a per-frame list whose entries are all equal to one entry.
fn collapse<T: PartialEq>(v: &mut Vec<T>) {
    if v.len() > 1 && v.iter().all(|x| *x == v[0]) {
        v.truncate(1);
        v.shrink_to_fit();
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

    /// One clip of 3 frames, one bone: rotation about Y going 0 -> 90
    /// degrees in jumps, translation x = 1 + step * 0.5.
    fn bank_bytes(tada_size: u32) -> Vec<u8> {
        let s = (2047.0 * std::f32::consts::FRAC_1_SQRT_2) as i16;
        let mut tada = vec![0x00, 0x00, 0x80, 0x02]; // 0: zero, held
        let y = tada.len() as u32;
        tada.extend([0x00, 0x00, 0x81]);
        tada.extend((s / 2).to_le_bytes());
        tada.push(0x81);
        tada.extend(s.to_le_bytes());
        let w = tada.len() as u32;
        tada.extend(2047i16.to_le_bytes());
        tada.push(0x81);
        tada.extend(((2047.0 * 0.924) as i16).to_le_bytes());
        tada.push(0x81);
        tada.extend(s.to_le_bytes());
        let x = tada.len() as u32;
        tada.extend([0x00, 0x00, 0x01, 0x01]); // 0, 1, 2
        let mina = [u32s(&[5, 0, zero_crc("clip")]), vec![3, 0, 1, 0]].concat();
        let mut tnja = u32s(&[zero_crc("bone_root"), 0, y, 0, w, x, 0, 0]);
        tnja.extend([1.0f32, 0.0, 0.0, 0.5].iter().flat_map(|f| f.to_le_bytes()));
        let mut bin = b"SMNA".to_vec();
        bin.extend(u32s(&[0, 8, 1, tada.len() as u32, 1]));
        bin.extend(chunk(b"MINA", &mina));
        bin.extend(chunk(b"TNJA", &tnja));
        bin.extend(b"TADA");
        bin.extend(tada_size.to_le_bytes());
        bin.extend(&tada);
        let zaa = [chunk(b"NAME", b"test\0"), chunk(b"BIN_", &bin)].concat();
        chunk(b"ucfb", &chunk(b"zaa_", &zaa))
    }

    fn parse(bytes: &[u8]) -> Result<AnimBank> {
        let root = Chunk::root(bytes)?;
        parse_bank(root.children().next().ok_or(Error::Missing("test"))??)
    }

    #[test]
    fn decodes_and_samples() {
        let bytes = bank_bytes(24);
        let bank = parse(&bytes).unwrap();
        assert_eq!(bank.name, "test");
        assert_eq!(bank.unused_curve_bytes, 0);
        let clip = bank.clip_named("clip").unwrap();
        assert_eq!((clip.frame_count, clip.flags), (3, 5));
        let t = &clip.tracks[0];
        assert_eq!(t.bone, zero_crc("bone_root"));
        assert_eq!(t.rotations.len(), 3);
        assert_eq!(t.translations, vec![[1.0, 0.0, 0.0], [1.5, 0.0, 0.0], [2.0, 0.0, 0.0]]);
        // Last frame: 90 degrees about Y maps +X to -Z.
        let p = clip.sample_frame(2.0, false)[0].transform().apply([1.0, 0.0, 0.0]);
        assert!((p[0] - 2.0).abs() < 1e-2 && (p[2] + 1.0).abs() < 1e-2, "{p:?}");
        // Halfway between frames 0 and 1 interpolates the translation.
        let mid = clip.sample(0.5 / FPS, false)[0];
        assert!((mid.translation[0] - 1.25).abs() < 1e-5);
        // Looping: the period is two frames (the last repeats the first).
        assert_eq!(clip.sample_frame(2.0, true)[0].translation, [1.0, 0.0, 0.0]);
        assert_eq!(clip.sample_frame(3.0, true)[0].translation, [1.5, 0.0, 0.0]);
        assert_eq!(clip.translation_delta(zero_crc("bone_root")), Some([1.0, 0.0, 0.0]));
    }

    #[test]
    fn tolerates_tada_running_past_bin() {
        // Declared size larger than what is there: clamped, still decodes.
        let bytes = bank_bytes(27);
        assert!(parse(&bytes).is_ok());
    }

    #[test]
    fn bad_offsets_are_errors() {
        let mut bytes = bank_bytes(24);
        // Point the first rotation curve far outside TADA.
        let pos = bytes.windows(4).position(|w| w == b"TNJA").unwrap() + 12;
        bytes[pos..pos + 4].copy_from_slice(&0x10_0000u32.to_le_bytes());
        assert!(matches!(parse(&bytes), Err(Error::Curve { .. })));
    }

    #[test]
    fn corrupt_bytes_never_panic() {
        let good = bank_bytes(24);
        for i in 0..good.len() {
            for v in [0x00, 0x7f, 0x80, 0x81, 0xff] {
                let mut b = good.clone();
                b[i] = v;
                let _ = parse(&b);
            }
        }
        for len in 0..good.len() {
            let _ = parse(&good[..len]);
        }
    }

    /// The soldier bank and skeleton from the install, when there is one.
    #[test]
    fn retail_soldier_animations() {
        let Some(root) = crate::install::find() else {
            eprintln!("no install; skipped");
            return;
        };
        let bytes = std::fs::read(crate::install::lvl_dir(&root).join("ingame.lvl")).unwrap();
        let file = Chunk::root(&bytes).unwrap();
        let (banks, errors) = crate::assets_of(file, b"zaa_");
        assert!(errors.is_empty());
        let banks: Vec<AnimBank> = banks.into_iter().map(|(c, _)| parse_bank(c).unwrap()).collect();
        let human0 = banks.iter().find(|b| b.name == "human_0").unwrap();
        assert_eq!(human0.unused_curve_bytes, 0);
        let run = human0.clip_named("human_rifle_stand_runforward").unwrap();
        assert_eq!((run.frame_count, run.tracks.len()), (19, 26));
        // Root motion: about 4 m forward (+Z) per cycle.
        let d = run.translation_delta(zero_crc("DummyRoot")).unwrap();
        assert!((d[2] - 4.01).abs() < 0.02 && d[0].abs() < 1e-3, "{d:?}");
        // The thighs swing in opposite directions half a cycle apart.
        let pitch = |frame: f32, bone: &str| {
            let p = run.sample_frame(frame, true).into_iter().find(|p| p.bone == zero_crc(bone)).unwrap();
            p.transform().rotate([1.0, 0.0, 0.0])
        };
        let (l0, r0) = (pitch(4.0, "bone_l_thigh"), pitch(4.0, "bone_r_thigh"));
        let (l1, r1) = (pitch(13.0, "bone_l_thigh"), pitch(13.0, "bone_r_thigh"));
        assert!((l0[2] - l1[2]).abs() > 0.3 && (r0[2] - r1[2]).abs() > 0.3, "{l0:?} {l1:?} {r0:?} {r1:?}");
        // The zaf_ bind pose of human_0 holds every bone the clips drive.
        let (zafs, _) = crate::assets_of(file, b"zaf_");
        let skel = zafs.into_iter().map(|(c, _)| parse_skeleton(c).unwrap()).find(|s| s.name == "human_0").unwrap();
        assert_eq!(skel.joints.len(), 31);
        assert!(run.tracks.iter().all(|t| skel.find(t.bone).is_some()));
    }

    #[test]
    fn quaternion_matches_skel_convention() {
        // 90 degrees about Z: +X goes to +Y (column vectors).
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let t = quat_to_transform([0.0, 0.0, s, s], [0.0; 3]);
        let p = t.apply([1.0, 0.0, 0.0]);
        assert!(p[0].abs() < 1e-6 && (p[1] - 1.0).abs() < 1e-6);
        assert_eq!(quat_to_gltf([0.1, 0.2, 0.3, 0.9]), [0.1, -0.2, -0.3, 0.9]);
    }
}
