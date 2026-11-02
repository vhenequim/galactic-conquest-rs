//! `tex_` parsing and decoding to RGBA8.
//!
//! # Layout (verified on every `tex_` in the Steam "Classic" install)
//!
//! ```text
//! tex_
//!   NAME  cstr
//!   INFO  u32 count, count x u32 D3DFORMAT   formats stored, in munger order
//!   FMT_  x count, same order as INFO
//!     INFO  u32 D3DFORMAT, u16 width, u16 height, u16 depth, u16 mip_count, u32 type
//!     FACE  x 1 (2D, volume) or 6 (cubemap)
//!       LVL_  x mip_count
//!         INFO  u32 mip index, u32 body size
//!         BODY  pixel data of that mip
//! ```
//!
//! `type` is 1 for 2D textures and 2 for cubemaps. The only volume texture in
//! the game (`attenuation_volume` in `core.lvl`, 32x32x32 A8R8G8B8) has type
//! `0x0703`; its low byte 3 matches D3D's volume resource numbering, so
//! [`Kind`] is decided by the low byte and the raw value is kept.
//!
//! Every format of one texture has the same width, height and mip count:
//! the extra formats are fallbacks for video cards without DXT support, not
//! lower-detail copies. See [`choose_best`] for which one to use.
//!
//! Pixel data is top row first, as in D3D, and multi-byte pixels are little
//! endian (`A8R8G8B8` is stored as bytes B, G, R, A).
//!
//! ## Munger quirk: short 8x2 DXT mips
//!
//! The munger sizes a block-compressed mip as `max(1, w*h/16)` blocks rather
//! than `ceil(w/4) * ceil(h/4)`. The two only differ when one side is below 4
//! and the other is at least 8; in the install that happens for 10 mips, all
//! 8x2 or 2x8, which hold one block instead of two. Such bodies are accepted
//! and the missing blocks repeat the stored ones (see [`Format::mip_size`]).

use std::borrow::Cow;
use std::fmt;

use ucfb::Chunk;

/// Errors from parsing or decoding a `tex_`.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Chunk(#[from] ucfb::Error),
    #[error("missing {0} chunk")]
    Missing(&'static str),
    #[error("INFO lists {listed} formats but there are {found} FMT_ chunks")]
    FormatCount { listed: usize, found: usize },
    #[error("FMT_ {index} holds {found} but INFO lists {listed}")]
    FormatOrder { index: usize, listed: Format, found: Format },
    #[error("{format} is {width}x{height}x{depth} with {mips} mips, which is not a valid size")]
    BadSize { format: Format, width: u16, height: u16, depth: u16, mips: u16 },
    #[error("{format} ({kind}) has {found} faces, expected {expected}")]
    FaceCount { format: Format, kind: Kind, found: usize, expected: usize },
    #[error("{format} face {face} has {found} mip levels, header says {expected}")]
    MipCount { format: Format, face: usize, found: usize, expected: usize },
    #[error("{format} face {face} mip {mip}: LVL_ INFO says it is mip {index}")]
    MipIndex { format: Format, face: usize, mip: usize, index: u32 },
    #[error("{format} face {face} mip {mip}: LVL_ INFO declares {declared} bytes but BODY has {actual}")]
    BodySize { format: Format, face: usize, mip: usize, declared: u32, actual: usize },
    #[error("{format} face {face} mip {mip} ({width}x{height}x{depth}): expected {expected} bytes, BODY has {actual}")]
    DataSize {
        format: Format,
        face: usize,
        mip: usize,
        width: u32,
        height: u32,
        depth: u32,
        expected: usize,
        actual: usize,
    },
    #[error("unsupported pixel format {0}")]
    Unsupported(Format),
    #[error("face {face} mip {mip} does not exist ({faces} faces, {mips} mips)")]
    OutOfRange { face: usize, mip: usize, faces: usize, mips: usize },
}

pub type Result<T> = std::result::Result<T, Error>;

/// A D3D9 pixel format (`D3DFORMAT`). Formats the decoder does not know keep
/// their raw value in [`Format::Unknown`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Format {
    Dxt1,
    Dxt2,
    Dxt3,
    Dxt4,
    Dxt5,
    R8G8B8,
    A8R8G8B8,
    X8R8G8B8,
    R5G6B5,
    X1R5G5B5,
    A1R5G5B5,
    A4R4G4B4,
    A8,
    L8,
    A8L8,
    A4L4,
    V8U8,
    Unknown(u32),
}

const fn fourcc(s: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*s)
}

impl Format {
    /// Every format the decoder supports.
    pub const SUPPORTED: [Format; 17] = [
        Format::Dxt1,
        Format::Dxt2,
        Format::Dxt3,
        Format::Dxt4,
        Format::Dxt5,
        Format::R8G8B8,
        Format::A8R8G8B8,
        Format::X8R8G8B8,
        Format::R5G6B5,
        Format::X1R5G5B5,
        Format::A1R5G5B5,
        Format::A4R4G4B4,
        Format::A8,
        Format::L8,
        Format::A8L8,
        Format::A4L4,
        Format::V8U8,
    ];

    /// Map a raw `D3DFORMAT` value.
    pub fn from_d3d(v: u32) -> Self {
        Self::SUPPORTED.into_iter().find(|f| f.d3d() == v).unwrap_or(Format::Unknown(v))
    }

    /// The raw `D3DFORMAT` value.
    pub const fn d3d(self) -> u32 {
        match self {
            Format::Dxt1 => fourcc(b"DXT1"),
            Format::Dxt2 => fourcc(b"DXT2"),
            Format::Dxt3 => fourcc(b"DXT3"),
            Format::Dxt4 => fourcc(b"DXT4"),
            Format::Dxt5 => fourcc(b"DXT5"),
            Format::R8G8B8 => 20,
            Format::A8R8G8B8 => 21,
            Format::X8R8G8B8 => 22,
            Format::R5G6B5 => 23,
            Format::X1R5G5B5 => 24,
            Format::A1R5G5B5 => 25,
            Format::A4R4G4B4 => 26,
            Format::A8 => 28,
            Format::L8 => 50,
            Format::A8L8 => 51,
            Format::A4L4 => 52,
            Format::V8U8 => 60,
            Format::Unknown(v) => v,
        }
    }

    /// Short stable name, used in the manifest (`DXT1`, `A8R8G8B8`, ...).
    pub fn name(self) -> String {
        let s = match self {
            Format::Dxt1 => "DXT1",
            Format::Dxt2 => "DXT2",
            Format::Dxt3 => "DXT3",
            Format::Dxt4 => "DXT4",
            Format::Dxt5 => "DXT5",
            Format::R8G8B8 => "R8G8B8",
            Format::A8R8G8B8 => "A8R8G8B8",
            Format::X8R8G8B8 => "X8R8G8B8",
            Format::R5G6B5 => "R5G6B5",
            Format::X1R5G5B5 => "X1R5G5B5",
            Format::A1R5G5B5 => "A1R5G5B5",
            Format::A4R4G4B4 => "A4R4G4B4",
            Format::A8 => "A8",
            Format::L8 => "L8",
            Format::A8L8 => "A8L8",
            Format::A4L4 => "A4L4",
            Format::V8U8 => "V8U8",
            Format::Unknown(v) => return format!("D3DFMT_{v:#x}"),
        };
        s.to_owned()
    }

    /// Bytes per 4x4 block for block-compressed formats.
    pub const fn block_bytes(self) -> Option<usize> {
        match self {
            Format::Dxt1 => Some(8),
            Format::Dxt2 | Format::Dxt3 | Format::Dxt4 | Format::Dxt5 => Some(16),
            _ => None,
        }
    }

    /// Bytes per pixel for uncompressed formats.
    pub const fn pixel_bytes(self) -> Option<usize> {
        match self {
            Format::A8R8G8B8 | Format::X8R8G8B8 => Some(4),
            Format::R8G8B8 => Some(3),
            Format::R5G6B5 | Format::X1R5G5B5 | Format::A1R5G5B5 | Format::A4R4G4B4 | Format::A8L8 | Format::V8U8 => {
                Some(2)
            }
            Format::A8 | Format::L8 | Format::A4L4 => Some(1),
            _ => None,
        }
    }

    /// Accepted body sizes for one `width x height x depth` mip: the exact
    /// size, and for block formats also the munger's short size (see the
    /// module docs). `None` for unknown formats.
    pub fn mip_size(self, width: u32, height: u32, depth: u32) -> Option<(usize, usize)> {
        let (w, h, d) = (width as usize, height as usize, depth as usize);
        if let Some(bb) = self.block_bytes() {
            let exact = w.div_ceil(4) * h.div_ceil(4) * bb * d;
            let short = (w * h / 16).max(1) * bb * d;
            Some((exact, short))
        } else {
            self.pixel_bytes().map(|bpp| (w * h * d * bpp, w * h * d * bpp))
        }
    }

    /// Fidelity rank for [`choose_best`]; higher is better. Unknown formats
    /// rank lowest because they cannot be decoded.
    pub const fn fidelity(self) -> u8 {
        match self {
            // Lossless 8 bits per channel.
            Format::A8R8G8B8 => 100,
            Format::X8R8G8B8 => 95,
            Format::R8G8B8 => 94,
            // Lossless 8-bit luminance; only stored for grey source art.
            Format::A8L8 => 90,
            Format::L8 => 85,
            // The only format bump maps are stored in.
            Format::V8U8 => 80,
            // Measured closer to A8R8G8B8 than A4R4G4B4 (see `choose_best`).
            Format::Dxt5 | Format::Dxt4 => 72,
            Format::Dxt3 | Format::Dxt2 => 70,
            // Per-pixel 16-bit, measured closer to lossless than DXT1.
            Format::R5G6B5 => 66,
            Format::A1R5G5B5 | Format::X1R5G5B5 => 64,
            Format::Dxt1 => 60,
            Format::A4R4G4B4 => 50,
            Format::A4L4 => 40,
            Format::A8 => 30,
            Format::Unknown(_) => 0,
        }
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name())
    }
}

impl fmt::Debug for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name())
    }
}

/// What kind of resource a format holds, from the low byte of its `type`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    TwoD,
    Cube,
    Volume,
    Other(u32),
}

impl Kind {
    fn from_raw(t: u32) -> Self {
        match t & 0xff {
            1 => Kind::TwoD,
            2 => Kind::Cube,
            3 => Kind::Volume,
            _ => Kind::Other(t),
        }
    }

    /// Number of `FACE` chunks this kind must have, if known.
    pub const fn faces(self) -> Option<usize> {
        match self {
            Kind::TwoD | Kind::Volume => Some(1),
            Kind::Cube => Some(6),
            Kind::Other(_) => None,
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Kind::TwoD => f.write_str("2d"),
            Kind::Cube => f.write_str("cube"),
            Kind::Volume => f.write_str("volume"),
            Kind::Other(t) => write!(f, "type{t:#x}"),
        }
    }
}

/// One stored format of a texture, borrowing its pixel data from the file.
#[derive(Clone, Debug)]
pub struct TextureFormat<'a> {
    pub format: Format,
    pub width: u16,
    pub height: u16,
    /// 1 except for volume textures.
    pub depth: u16,
    pub mip_count: u16,
    pub kind: Kind,
    /// The raw `type` field of `FMT_/INFO`.
    pub raw_type: u32,
    /// `faces[face][mip]` is the `BODY` of that mip. A volume mip holds all
    /// its depth slices back to back.
    pub faces: Vec<Vec<&'a [u8]>>,
}

/// A parsed `tex_`.
#[derive(Clone, Debug)]
pub struct Texture<'a> {
    /// `NAME` as stored; non-UTF-8 names are read as Latin-1.
    pub name: Cow<'a, str>,
    /// Formats in the order the file stores them (the munger's order).
    pub formats: Vec<TextureFormat<'a>>,
}

/// An RGBA8 image, top row first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes, R, G, B, A.
    pub rgba: Vec<u8>,
}

/// The file name stem the texture exporter writes a texture under, and that
/// model materials reference: the name lowercased, with the characters
/// Windows forbids in file names (and control characters) replaced by `_`,
/// and each byte of a non-ASCII character written as `~xx` hex (so names that
/// differ only outside ASCII stay distinct on case-insensitive file systems).
/// An empty name becomes `_unnamed`.
pub fn file_stem(name: &str) -> String {
    let mut s = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => s.push('_'),
            c if c.is_control() => s.push('_'),
            c if c.is_ascii() => s.push(c.to_ascii_lowercase()),
            c => {
                let mut buf = [0u8; 4];
                for b in c.encode_utf8(&mut buf).bytes() {
                    s.push_str(&format!("~{b:02x}"));
                }
            }
        }
    }
    if s.is_empty() { "_unnamed".to_owned() } else { s }
}

/// Size of mip `mip` of a `width x height x depth` texture.
pub fn mip_dims(tf: &TextureFormat<'_>, mip: usize) -> (u32, u32, u32) {
    let shift = mip.min(31) as u32;
    let down = |v: u16| (u32::from(v) >> shift).max(1);
    let depth = if tf.kind == Kind::Volume { down(tf.depth) } else { 1 };
    (down(tf.width), down(tf.height), depth)
}

impl<'a> Texture<'a> {
    /// Parse a `tex_` chunk, validating structure and every body size.
    pub fn parse(tex: Chunk<'a>) -> Result<Self> {
        let name = tex.child(b"NAME").ok_or(Error::Missing("NAME"))?.as_cstr_lossy();
        let info = tex.child(b"INFO").ok_or(Error::Missing("INFO"))?;
        let mut r = info.reader();
        let count = r.u32()? as usize;
        // Bound by the payload so a corrupt count cannot allocate wildly.
        let mut listed = Vec::with_capacity(count.min(info.data.len() / 4));
        for _ in 0..count {
            listed.push(Format::from_d3d(r.u32()?));
        }

        let mut formats = Vec::with_capacity(listed.len());
        for c in tex.children() {
            let c = c?;
            if c.id == b"FMT_" {
                formats.push(parse_format(c)?);
            }
        }
        if formats.len() != listed.len() {
            return Err(Error::FormatCount { listed: listed.len(), found: formats.len() });
        }
        for (index, (tf, &l)) in formats.iter().zip(&listed).enumerate() {
            if tf.format != l {
                return Err(Error::FormatOrder { index, listed: l, found: tf.format });
            }
        }
        Ok(Texture { name, formats })
    }

    /// The format [`choose_best`] picks, if the texture has any.
    pub fn best(&self) -> Option<&TextureFormat<'a>> {
        choose_best(&self.formats)
    }
}

fn parse_format<'a>(fmt_chunk: Chunk<'a>) -> Result<TextureFormat<'a>> {
    let info = fmt_chunk.child(b"INFO").ok_or(Error::Missing("FMT_/INFO"))?;
    let mut r = info.reader();
    let format = Format::from_d3d(r.u32()?);
    let (width, height, depth, mip_count) = (r.u16()?, r.u16()?, r.u16()?, r.u16()?);
    let raw_type = r.u32()?;
    let kind = Kind::from_raw(raw_type);
    if width == 0 || height == 0 || depth == 0 || mip_count == 0 || mip_count > 16 {
        return Err(Error::BadSize { format, width, height, depth, mips: mip_count });
    }
    let mut tf = TextureFormat { format, width, height, depth, mip_count, kind, raw_type, faces: Vec::new() };

    for face_chunk in fmt_chunk.children() {
        let face_chunk = face_chunk?;
        if face_chunk.id != b"FACE" {
            continue;
        }
        let face = tf.faces.len();
        let mut mips = Vec::with_capacity(usize::from(mip_count));
        for lvl in face_chunk.children() {
            let lvl = lvl?;
            if lvl.id != b"LVL_" {
                continue;
            }
            let mip = mips.len();
            let li = lvl.child(b"INFO").ok_or(Error::Missing("LVL_/INFO"))?;
            let mut lr = li.reader();
            let (index, declared) = (lr.u32()?, lr.u32()?);
            let body = lvl.child(b"BODY").ok_or(Error::Missing("LVL_/BODY"))?.data;
            if index as usize != mip {
                return Err(Error::MipIndex { format, face, mip, index });
            }
            if declared as usize != body.len() {
                return Err(Error::BodySize { format, face, mip, declared, actual: body.len() });
            }
            let (w, h, d) = mip_dims(&tf, mip);
            if let Some((exact, short)) = format.mip_size(w, h, d)
                && body.len() != exact
                && body.len() != short
            {
                return Err(Error::DataSize {
                    format,
                    face,
                    mip,
                    width: w,
                    height: h,
                    depth: d,
                    expected: exact,
                    actual: body.len(),
                });
            }
            mips.push(body);
        }
        if mips.len() != usize::from(mip_count) {
            return Err(Error::MipCount { format, face, found: mips.len(), expected: usize::from(mip_count) });
        }
        tf.faces.push(mips);
    }
    if let Some(expected) = kind.faces()
        && tf.faces.len() != expected
    {
        return Err(Error::FaceCount { format, kind, found: tf.faces.len(), expected });
    }
    if tf.faces.is_empty() {
        return Err(Error::Missing("FACE"));
    }
    Ok(tf)
}

/// Pick the highest-fidelity format of a texture.
///
/// The munger's storage order is not a quality order: it puts `L8`/`A8L8`
/// first, then DXT, then 16-bit fallbacks, and `A8R8G8B8` last. So the pick
/// uses [`Format::fidelity`], which comes from decoding every multi-format
/// texture in the install and comparing mip 0 of each format (mean absolute
/// error per channel, 0..255):
///
/// 1. `A8R8G8B8` (688 formats) is lossless and wins whenever present.
/// 2. `A8L8` (354) and `L8` (154) only occur for grey source art: the DXT
///    copies of those textures have a max chroma of 2 to 4, and where a
///    texture has both `A8L8` and `A8R8G8B8` (142) they decode bit-identical.
///    They share size and mip count with the DXT copy, so they are a
///    lossless format, not a low-detail fallback.
/// 3. `V8U8` (96, all 128x128 bump maps) is always the only format.
/// 4. `DXT3` beats `A4R4G4B4`: against `A8R8G8B8` (484 textures with all
///    three) DXT3 errs 2.6 on RGB and 2.5 on alpha, A4R4G4B4 5.8 and 3.9.
/// 5. `R5G6B5` and `A1R5G5B5` beat `DXT1`. The 16-bit copies are quantised
///    from the source, not from the DXT1 data (76% of R5G6B5 4x4 blocks hold
///    more than 4 colours), and against the lossless `L8` of the same
///    texture R5G6B5 errs 1.7 vs DXT1's 2.0 (124 textures), A1R5G5B5 2.6
///    vs DXT1's 4.3 (8 textures).
///
/// A texture never stores the same format twice, so there are no ties; the
/// first stored would win. Unknown formats are never chosen while a known
/// one exists.
pub fn choose_best<'t, 'a>(formats: &'t [TextureFormat<'a>]) -> Option<&'t TextureFormat<'a>> {
    let mut best: Option<&TextureFormat<'a>> = None;
    for tf in formats {
        if best.is_none_or(|b| tf.format.fidelity() > b.format.fidelity()) {
            best = Some(tf);
        }
    }
    best
}

/// Decode one face and mip of a stored format to RGBA8. Volume mips come back
/// as their depth slices stacked top to bottom (`height * depth` rows).
pub fn decode(tf: &TextureFormat<'_>, face: usize, mip: usize) -> Result<Image> {
    let body = tf.faces.get(face).and_then(|f| f.get(mip)).ok_or(Error::OutOfRange {
        face,
        mip,
        faces: tf.faces.len(),
        mips: usize::from(tf.mip_count),
    })?;
    let (w, h, d) = mip_dims(tf, mip);
    let size_err = |e| match e {
        Error::DataSize { expected, actual, .. } => {
            Error::DataSize { format: tf.format, face, mip, width: w, height: h, depth: d, expected, actual }
        }
        e => e,
    };
    if d == 1 {
        let rgba = decode_pixels(tf.format, w, h, body).map_err(size_err)?;
        return Ok(Image { width: w, height: h, rgba });
    }
    // Volume mips store each depth slice on its own (block formats never
    // share a 4x4 block between slices), so decode them one at a time.
    let (exact, short) = tf.format.mip_size(w, h, 1).ok_or(Error::Unsupported(tf.format))?;
    let slice = if body.len() == exact * d as usize { exact } else { short };
    if slice == 0 || body.len() != slice * d as usize {
        return Err(Error::DataSize {
            format: tf.format,
            face,
            mip,
            width: w,
            height: h,
            depth: d,
            expected: exact * d as usize,
            actual: body.len(),
        });
    }
    let mut rgba = Vec::with_capacity(w as usize * h as usize * d as usize * 4);
    for s in body.chunks_exact(slice) {
        rgba.extend(decode_pixels(tf.format, w, h, s).map_err(size_err)?);
    }
    Ok(Image { width: w, height: h * d, rgba })
}

/// Decode a raw pixel buffer of `width x height` in `format` to RGBA8.
///
/// Block formats accept the exact size or the munger's short size (missing
/// blocks repeat the stored ones). Anything else is a [`Error::DataSize`].
pub fn decode_pixels(format: Format, width: u32, height: u32, data: &[u8]) -> Result<Vec<u8>> {
    let size_err =
        |expected| Error::DataSize { format, face: 0, mip: 0, width, height, depth: 1, expected, actual: data.len() };
    let (exact, short) = format.mip_size(width, height, 1).ok_or(Error::Unsupported(format))?;
    if width == 0 || height == 0 {
        // An empty image; also keeps the bytes-per-pixel division below safe.
        return if data.is_empty() { Ok(Vec::new()) } else { Err(size_err(0)) };
    }
    let (w, h) = (width as usize, height as usize);
    let mut out = vec![0u8; w * h * 4];

    if let Some(bb) = format.block_bytes() {
        if data.len() != exact && data.len() != short {
            return Err(size_err(exact));
        }
        let blocks = data.len() / bb;
        let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
        let mut px = [[0u8; 4]; 16];
        for by in 0..bh {
            for bx in 0..bw {
                let i = (by * bw + bx) % blocks;
                let block = &data[i * bb..(i + 1) * bb];
                match format {
                    Format::Dxt1 => decode_dxt1_block(block, &mut px),
                    Format::Dxt2 | Format::Dxt3 => decode_dxt3_block(block, &mut px),
                    _ => decode_dxt5_block(block, &mut px),
                }
                for (j, p) in px.iter().enumerate() {
                    let (x, y) = (bx * 4 + j % 4, by * 4 + j / 4);
                    if x < w && y < h {
                        let o = (y * w + x) * 4;
                        out[o..o + 4].copy_from_slice(p);
                    }
                }
            }
        }
        return Ok(out);
    }

    if data.len() != exact {
        return Err(size_err(exact));
    }
    let bpp = format.pixel_bytes().ok_or(Error::Unsupported(format))?;
    for (src, dst) in data.chunks_exact(bpp).zip(out.as_chunks_mut::<4>().0) {
        *dst = decode_pixel(format, src);
    }
    Ok(out)
}

/// Expand an `n`-bit channel value to 8 bits by bit replication.
fn expand(v: u16, bits: u32) -> u8 {
    let v = u32::from(v) & ((1 << bits) - 1);
    ((v * 255 + ((1 << bits) - 1) / 2) / ((1 << bits) - 1)) as u8
}

fn rgb565(c: u16) -> [u8; 4] {
    [expand(c >> 11, 5), expand(c >> 5, 6), expand(c, 5), 255]
}

fn decode_pixel(format: Format, s: &[u8]) -> [u8; 4] {
    let u16le = || u16::from_le_bytes([s[0], s[1]]);
    match format {
        Format::A8R8G8B8 => [s[2], s[1], s[0], s[3]],
        Format::X8R8G8B8 | Format::R8G8B8 => [s[2], s[1], s[0], 255],
        Format::R5G6B5 => rgb565(u16le()),
        Format::X1R5G5B5 | Format::A1R5G5B5 => {
            let c = u16le();
            let a = if format == Format::X1R5G5B5 || c & 0x8000 != 0 { 255 } else { 0 };
            [expand(c >> 10, 5), expand(c >> 5, 5), expand(c, 5), a]
        }
        Format::A4R4G4B4 => {
            let c = u16le();
            [expand(c >> 8, 4), expand(c >> 4, 4), expand(c, 4), expand(c >> 12, 4)]
        }
        Format::A8 => [255, 255, 255, s[0]],
        Format::L8 => [s[0], s[0], s[0], 255],
        Format::A8L8 => [s[0], s[0], s[0], s[1]],
        Format::A4L4 => {
            let l = expand(u16::from(s[0]), 4);
            [l, l, l, expand(u16::from(s[0] >> 4), 4)]
        }
        Format::V8U8 => {
            // Signed U (byte 0) and V (byte 1) of a tangent-space normal;
            // rebuild Z and write a conventional 0..255 normal map.
            let (u, v) = (f32::from(s[0] as i8) / 127.0, f32::from(s[1] as i8) / 127.0);
            let z = (1.0 - u * u - v * v).max(0.0).sqrt();
            let n = |x: f32| ((x.clamp(-1.0, 1.0) * 0.5 + 0.5) * 255.0).round() as u8;
            [n(u), n(v), n(z), 255]
        }
        // Block and unknown formats never reach here.
        _ => [0, 0, 0, 0],
    }
}

/// The 4-entry palette of a DXT colour block. `four` forces 4-colour mode
/// (DXT2-5 always use it); DXT1 picks it when `c0 > c1`, otherwise index 3
/// is transparent black.
fn dxt_palette(c0: u16, c1: u16, four: bool) -> [[u8; 4]; 4] {
    let (a, b) = (rgb565(c0), rgb565(c1));
    let mix = |wa: u16, wb: u16, d: u16| -> [u8; 4] {
        let ch = |i: usize| ((u16::from(a[i]) * wa + u16::from(b[i]) * wb + d / 2) / d) as u8;
        [ch(0), ch(1), ch(2), 255]
    };
    if four || c0 > c1 { [a, b, mix(2, 1, 3), mix(1, 2, 3)] } else { [a, b, mix(1, 1, 2), [0, 0, 0, 0]] }
}

fn decode_color_block(block: &[u8], four: bool, out: &mut [[u8; 4]; 16]) {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let pal = dxt_palette(c0, c1, four);
    let idx = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    for (i, p) in out.iter_mut().enumerate() {
        *p = pal[((idx >> (2 * i)) & 3) as usize];
    }
}

/// Decode an 8-byte DXT1 block into 16 RGBA pixels, row-major.
pub fn decode_dxt1_block(block: &[u8], out: &mut [[u8; 4]; 16]) {
    decode_color_block(block, false, out);
}

/// Decode a 16-byte DXT2/DXT3 block (explicit 4-bit alpha).
pub fn decode_dxt3_block(block: &[u8], out: &mut [[u8; 4]; 16]) {
    decode_color_block(&block[8..16], true, out);
    let alpha = u64::from_le_bytes([block[0], block[1], block[2], block[3], block[4], block[5], block[6], block[7]]);
    for (i, p) in out.iter_mut().enumerate() {
        p[3] = expand(((alpha >> (4 * i)) & 0xf) as u16, 4);
    }
}

/// Decode a 16-byte DXT4/DXT5 block (interpolated alpha).
pub fn decode_dxt5_block(block: &[u8], out: &mut [[u8; 4]; 16]) {
    decode_color_block(&block[8..16], true, out);
    let (a0, a1) = (u16::from(block[0]), u16::from(block[1]));
    let mut pal = [0u8; 8];
    pal[0] = a0 as u8;
    pal[1] = a1 as u8;
    if a0 > a1 {
        for i in 1..7u16 {
            pal[usize::from(i) + 1] = (((7 - i) * a0 + i * a1 + 3) / 7) as u8;
        }
    } else {
        for i in 1..5u16 {
            pal[usize::from(i) + 1] = (((5 - i) * a0 + i * a1 + 2) / 5) as u8;
        }
        pal[6] = 0;
        pal[7] = 255;
    }
    let mut bits = 0u64;
    for (k, &b) in block[2..8].iter().enumerate() {
        bits |= u64::from(b) << (8 * k);
    }
    for (i, p) in out.iter_mut().enumerate() {
        p[3] = pal[((bits >> (3 * i)) & 7) as usize];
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

    /// Build a `tex_` with one format whose faces hold the given mip bodies.
    fn build_tex(name: &str, fmt: u32, w: u16, h: u16, ty: u32, faces: &[Vec<Vec<u8>>]) -> Vec<u8> {
        let mips = faces[0].len() as u16;
        let mut fmt_payload = Vec::new();
        let mut info = fmt.to_le_bytes().to_vec();
        for v in [w, h, 1, mips] {
            info.extend_from_slice(&v.to_le_bytes());
        }
        info.extend_from_slice(&ty.to_le_bytes());
        fmt_payload.extend(chunk(b"INFO", &info));
        for face in faces {
            let mut fp = Vec::new();
            for (i, body) in face.iter().enumerate() {
                let mut li = (i as u32).to_le_bytes().to_vec();
                li.extend_from_slice(&(body.len() as u32).to_le_bytes());
                let mut lvl = chunk(b"INFO", &li);
                lvl.extend(chunk(b"BODY", body));
                fp.extend(chunk(b"LVL_", &lvl));
            }
            fmt_payload.extend(chunk(b"FACE", &fp));
        }
        let mut tex = chunk(b"NAME", format!("{name}\0").as_bytes());
        let mut ti = 1u32.to_le_bytes().to_vec();
        ti.extend_from_slice(&fmt.to_le_bytes());
        tex.extend(chunk(b"INFO", &ti));
        tex.extend(chunk(b"FMT_", &fmt_payload));
        chunk(b"tex_", &tex)
    }

    fn parse(bytes: &[u8]) -> Result<Texture<'_>> {
        let c = ucfb::ChunkIter::new(bytes, 0).next().unwrap().unwrap();
        Texture::parse(c)
    }

    #[test]
    fn dxt1_four_color_mode() {
        // c0 = pure red (0xF800) > c1 = pure blue (0x001F): opaque 4-colour.
        let mut b = [0u8; 8];
        b[0..2].copy_from_slice(&0xF800u16.to_le_bytes());
        b[2..4].copy_from_slice(&0x001Fu16.to_le_bytes());
        // Pixel 0 -> idx 0, pixel 1 -> 1, pixel 2 -> 2, pixel 3 -> 3, rest 0.
        b[4] = 0b11_10_01_00;
        let mut px = [[0; 4]; 16];
        decode_dxt1_block(&b, &mut px);
        assert_eq!(px[0], [255, 0, 0, 255]);
        assert_eq!(px[1], [0, 0, 255, 255]);
        assert_eq!(px[2], [170, 0, 85, 255]);
        assert_eq!(px[3], [85, 0, 170, 255]);
        assert_eq!(px[15], [255, 0, 0, 255]);
    }

    #[test]
    fn dxt1_one_bit_alpha_mode() {
        // c0 <= c1 selects 3 colours + transparent black.
        let mut b = [0u8; 8];
        b[0..2].copy_from_slice(&0x001Fu16.to_le_bytes());
        b[2..4].copy_from_slice(&0xF800u16.to_le_bytes());
        b[4] = 0b11_10_01_00;
        let mut px = [[0; 4]; 16];
        decode_dxt1_block(&b, &mut px);
        assert_eq!(px[0], [0, 0, 255, 255]);
        assert_eq!(px[1], [255, 0, 0, 255]);
        assert_eq!(px[2], [128, 0, 128, 255]);
        assert_eq!(px[3], [0, 0, 0, 0]);
    }

    #[test]
    fn dxt3_explicit_alpha() {
        let mut b = [0u8; 16];
        // Alpha nibbles 0, 1, ..., 15 in pixel order.
        for (i, byte) in b.iter_mut().take(8).enumerate() {
            *byte = (2 * i as u8) | ((2 * i as u8 + 1) << 4);
        }
        // Colour: white/black with c0 < c1; DXT3 must still use 4-colour mode.
        b[8..10].copy_from_slice(&0x0000u16.to_le_bytes());
        b[10..12].copy_from_slice(&0xFFFFu16.to_le_bytes());
        b[12] = 0b11_10_01_00;
        let mut px = [[0; 4]; 16];
        decode_dxt3_block(&b, &mut px);
        for (i, p) in px.iter().enumerate() {
            assert_eq!(p[3], (i * 17) as u8);
        }
        assert_eq!(&px[0][..3], &[0, 0, 0]);
        assert_eq!(&px[1][..3], &[255, 255, 255]);
        assert_eq!(&px[2][..3], &[85, 85, 85]);
        assert_eq!(&px[3][..3], &[170, 170, 170]);
    }

    #[test]
    fn dxt5_alpha_modes() {
        let mut b = [0u8; 16];
        b[10..12].copy_from_slice(&0xFFFFu16.to_le_bytes());
        // 8-alpha mode: a0=210 > a1=0; pixel i gets index i % 8.
        b[0] = 210;
        b[1] = 0;
        let mut bits = 0u64;
        for i in 0..16u64 {
            bits |= (i % 8) << (3 * i);
        }
        b[2..8].copy_from_slice(&bits.to_le_bytes()[..6]);
        let mut px = [[0; 4]; 16];
        decode_dxt5_block(&b, &mut px);
        let want = [210, 0, 180, 150, 120, 90, 60, 30];
        for (i, p) in px.iter().enumerate() {
            assert_eq!(p[3], want[i % 8], "pixel {i}");
        }
        // 6-alpha mode: a0=0 <= a1=100; indices 6 and 7 are 0 and 255.
        b[0] = 0;
        b[1] = 100;
        decode_dxt5_block(&b, &mut px);
        let want = [0, 100, 20, 40, 60, 80, 0, 255];
        for (i, p) in px.iter().enumerate() {
            assert_eq!(p[3], want[i % 8], "pixel {i}");
        }
    }

    #[test]
    fn pixel_formats() {
        let one = |f: Format, s: &[u8]| decode_pixels(f, 1, 1, s).unwrap();
        assert_eq!(one(Format::A8R8G8B8, &[1, 2, 3, 4]), [3, 2, 1, 4]);
        assert_eq!(one(Format::X8R8G8B8, &[1, 2, 3, 4]), [3, 2, 1, 255]);
        assert_eq!(one(Format::R8G8B8, &[1, 2, 3]), [3, 2, 1, 255]);
        assert_eq!(one(Format::R5G6B5, &0xF800u16.to_le_bytes()), [255, 0, 0, 255]);
        assert_eq!(one(Format::R5G6B5, &0x07E0u16.to_le_bytes()), [0, 255, 0, 255]);
        assert_eq!(one(Format::A1R5G5B5, &0x7C00u16.to_le_bytes()), [255, 0, 0, 0]);
        assert_eq!(one(Format::A1R5G5B5, &0x801Fu16.to_le_bytes()), [0, 0, 255, 255]);
        assert_eq!(one(Format::X1R5G5B5, &0x03E0u16.to_le_bytes()), [0, 255, 0, 255]);
        assert_eq!(one(Format::A4R4G4B4, &0x8F21u16.to_le_bytes()), [255, 34, 17, 136]);
        assert_eq!(one(Format::A8, &[7]), [255, 255, 255, 7]);
        assert_eq!(one(Format::L8, &[9]), [9, 9, 9, 255]);
        assert_eq!(one(Format::A8L8, &[9, 200]), [9, 9, 9, 200]);
        assert_eq!(one(Format::A4L4, &[0xF3]), [51, 51, 51, 255]);
        // Flat normal: U = V = 0 -> (128, 128, 255).
        assert_eq!(one(Format::V8U8, &[0, 0]), [128, 128, 255, 255]);
        // Full +U: (255, 128, 128).
        assert_eq!(one(Format::V8U8, &[127, 0]), [255, 128, 128, 255]);
    }

    #[test]
    fn rejects_bad_sizes() {
        assert!(matches!(decode_pixels(Format::L8, 2, 2, &[0; 3]), Err(Error::DataSize { expected: 4, .. })));
        assert!(matches!(decode_pixels(Format::Dxt1, 8, 8, &[0; 24]), Err(Error::DataSize { expected: 32, .. })));
        assert!(matches!(decode_pixels(Format::Unknown(99), 1, 1, &[0]), Err(Error::Unsupported(_))));
    }

    #[test]
    fn zero_size_images_do_not_panic() {
        assert_eq!(decode_pixels(Format::L8, 0, 4, &[]).unwrap(), Vec::<u8>::new());
        assert_eq!(decode_pixels(Format::A8R8G8B8, 4, 0, &[]).unwrap(), Vec::<u8>::new());
        assert_eq!(decode_pixels(Format::Dxt1, 0, 0, &[]).unwrap(), Vec::<u8>::new());
        assert!(matches!(decode_pixels(Format::L8, 0, 4, &[1]), Err(Error::DataSize { .. })));
    }

    fn volume(format: Format, w: u16, h: u16, d: u16, body: &[u8]) -> TextureFormat<'_> {
        TextureFormat {
            format,
            width: w,
            height: h,
            depth: d,
            mip_count: 1,
            kind: Kind::Volume,
            raw_type: 3,
            faces: vec![vec![body]],
        }
    }

    #[test]
    fn volume_slices_decode_separately() {
        // DXT1 4x2x2: one block per slice. Decoded as one 4x4 image this
        // wanted a single block and failed.
        let mut body = vec![0xff, 0xff, 0, 0, 0, 0, 0, 0]; // white
        body.extend([0, 0, 0, 0, 0, 0, 0, 0]); // black (3-colour mode, index 0)
        let img = decode(&volume(Format::Dxt1, 4, 2, 2, &body), 0, 0).unwrap();
        assert_eq!((img.width, img.height), (4, 4));
        let (top, bottom) = img.rgba.split_at(4 * 2 * 4);
        assert!(top.iter().all(|&v| v == 255), "{top:?}");
        assert!(bottom.as_chunks::<4>().0.iter().all(|p| *p == [0, 0, 0, 255]), "{bottom:?}");
        // Uncompressed slices stack top to bottom.
        let img = decode(&volume(Format::L8, 2, 1, 3, &[1, 2, 3, 4, 5, 6]), 0, 0).unwrap();
        assert_eq!((img.width, img.height), (2, 3));
        assert_eq!(img.rgba.iter().step_by(4).copied().collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6]);
        // A body that is not a whole number of slices is a size error.
        assert!(matches!(
            decode(&volume(Format::Dxt1, 4, 2, 2, &body[..12]), 0, 0),
            Err(Error::DataSize { expected: 16, actual: 12, .. })
        ));
    }

    #[test]
    fn file_stems_are_lowercase_and_safe() {
        assert_eq!(file_stem("Gal_Prp_Tatooine"), "gal_prp_tatooine");
        assert_eq!(file_stem("a:b/c*d"), "a_b_c_d");
        assert_eq!(file_stem("probe droid"), "probe droid");
        assert_eq!(file_stem(""), "_unnamed");
        // Latin-1 names read from non-UTF-8 bytes stay distinct.
        assert_eq!(file_stem("\u{e9}t\u{e9}"), "~c3~a9t~c3~a9");
        assert_ne!(file_stem("\u{e9}"), file_stem("\u{e0}"));
    }

    #[test]
    fn non_multiple_of_four_and_short_mip() {
        // 2x1 DXT1 uses one block and is clipped.
        let img = decode_pixels(Format::Dxt1, 2, 1, &[0xff, 0xff, 0, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(img, [255; 8]);
        // 8x2 DXT3 with the munger's single block: the block repeats.
        let mut b = [0xffu8; 16];
        b[12..16].fill(0);
        let img = decode_pixels(Format::Dxt3, 8, 2, &b).unwrap();
        assert_eq!(img.len(), 8 * 2 * 4);
        assert!(img.iter().all(|&v| v == 255));
    }

    #[test]
    fn parses_and_decodes_tex() {
        let bodies = vec![vec![vec![10, 20, 30, 40], vec![50]]];
        let bytes = build_tex("Grey", 50, 2, 2, 1, &bodies);
        let t = parse(&bytes).unwrap();
        assert_eq!(t.name, "Grey");
        let tf = t.best().unwrap();
        assert_eq!((tf.format, tf.width, tf.height, tf.mip_count, tf.kind), (Format::L8, 2, 2, 2, Kind::TwoD));
        let img = decode(tf, 0, 1).unwrap();
        assert_eq!((img.width, img.height, img.rgba.as_slice()), (1, 1, &[50, 50, 50, 255][..]));
        assert!(matches!(decode(tf, 0, 2), Err(Error::OutOfRange { .. })));
    }

    #[test]
    fn parse_rejects_bad_body_and_faces() {
        let bytes = build_tex("x", 50, 2, 2, 1, &[vec![vec![0; 3]]]);
        assert!(matches!(parse(&bytes), Err(Error::DataSize { expected: 4, actual: 3, .. })));
        // Cubemap type with a single face.
        let bytes = build_tex("x", 50, 1, 1, 2, &[vec![vec![0]]]);
        assert!(matches!(parse(&bytes), Err(Error::FaceCount { expected: 6, found: 1, .. })));
        let faces: Vec<_> = (0..6).map(|i| vec![vec![i as u8]]).collect();
        let bytes = build_tex("x", 50, 1, 1, 2, &faces);
        let t = parse(&bytes).unwrap();
        assert_eq!(t.formats[0].kind, Kind::Cube);
        assert_eq!(decode(&t.formats[0], 5, 0).unwrap().rgba, [5, 5, 5, 255]);
    }

    #[test]
    fn best_prefers_fidelity_over_order() {
        let mk = |format| TextureFormat {
            format,
            width: 1,
            height: 1,
            depth: 1,
            mip_count: 1,
            kind: Kind::TwoD,
            raw_type: 1,
            faces: vec![],
        };
        let set = [mk(Format::Dxt3), mk(Format::A4R4G4B4), mk(Format::A8R8G8B8)];
        assert_eq!(choose_best(&set).unwrap().format, Format::A8R8G8B8);
        let set = [mk(Format::Dxt1), mk(Format::R5G6B5)];
        assert_eq!(choose_best(&set).unwrap().format, Format::R5G6B5);
        let set = [mk(Format::A8L8), mk(Format::Dxt3), mk(Format::A4R4G4B4)];
        assert_eq!(choose_best(&set).unwrap().format, Format::A8L8);
        let set = [mk(Format::Unknown(7)), mk(Format::A8)];
        assert_eq!(choose_best(&set).unwrap().format, Format::A8);
    }

    #[test]
    fn format_roundtrip() {
        for f in Format::SUPPORTED {
            assert_eq!(Format::from_d3d(f.d3d()), f);
        }
        assert_eq!(Format::from_d3d(0x3154_5844), Format::Dxt1);
        assert_eq!(Format::from_d3d(1234).name(), "D3DFMT_0x4d2");
    }
}
