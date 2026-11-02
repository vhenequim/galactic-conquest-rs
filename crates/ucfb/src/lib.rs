//! Zero-copy reader for UCFB, the chunk container used by every munged
//! Battlefront II file (`.lvl`, `.mvs`, ...).
//!
//! Layout: a chunk is a 4-byte ASCII id, a little-endian `u32` payload size,
//! then the payload. Sibling chunks are padded to 4-byte alignment. The file
//! itself is one root chunk with id `ucfb`.
//!
//! The format does not mark which chunks hold children and which hold raw
//! data; callers decide by id (see [`Chunk::children`]).

use std::fmt;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not a UCFB file (magic was {0:?})")]
    BadMagic([u8; 4]),
    #[error("chunk {id} at offset {offset:#x} declares {size} bytes but only {available} remain")]
    Truncated { id: ChunkId, offset: usize, size: usize, available: usize },
    #[error("read past end of chunk {id} at offset {offset:#x}")]
    Eof { id: ChunkId, offset: usize },
}

pub type Result<T> = std::result::Result<T, Error>;

/// A four-character chunk id such as `tex_` or `NAME`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChunkId(pub [u8; 4]);

impl ChunkId {
    pub const fn new(s: &[u8; 4]) -> Self {
        Self(*s)
    }

    /// True when every byte is printable ASCII, which real chunk ids always are.
    pub fn is_printable(self) -> bool {
        self.0.iter().all(|b| (0x20..0x7f).contains(b))
    }
}

impl fmt::Display for ChunkId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for &b in &self.0 {
            if (0x20..0x7f).contains(&b) {
                write!(f, "{}", b as char)?;
            } else {
                write!(f, "\\x{b:02x}")?;
            }
        }
        Ok(())
    }
}

impl fmt::Debug for ChunkId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ChunkId({self})")
    }
}

impl PartialEq<&[u8; 4]> for ChunkId {
    fn eq(&self, other: &&[u8; 4]) -> bool {
        &self.0 == *other
    }
}

/// A borrowed chunk: its id, its payload, and where the payload starts in the file.
#[derive(Clone, Copy)]
pub struct Chunk<'a> {
    pub id: ChunkId,
    pub data: &'a [u8],
    /// Absolute file offset of `data[0]`.
    pub offset: usize,
}

impl fmt::Debug for Chunk<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Chunk({} @ {:#x}, {} bytes)", self.id, self.offset, self.data.len())
    }
}

impl<'a> Chunk<'a> {
    /// Parse the root `ucfb` chunk of a whole file.
    pub fn root(file: &'a [u8]) -> Result<Self> {
        let mut it = ChunkIter::new(file, 0);
        let root = it.next().ok_or(Error::BadMagic([0; 4]))??;
        if root.id != b"ucfb" {
            return Err(Error::BadMagic(root.id.0));
        }
        Ok(root)
    }

    /// Iterate the payload as a run of child chunks.
    pub fn children(&self) -> ChunkIter<'a> {
        ChunkIter::new(self.data, self.offset)
    }

    /// Iterate child chunks starting `skip` bytes into the payload, for
    /// containers that put a fixed header before their children.
    pub fn children_after(&self, skip: usize) -> ChunkIter<'a> {
        let skip = skip.min(self.data.len());
        ChunkIter::new(&self.data[skip..], self.offset + skip)
    }

    /// First direct child with the given id.
    pub fn child(&self, id: &[u8; 4]) -> Option<Chunk<'a>> {
        self.children().flatten().find(|c| c.id == id)
    }

    /// True when the payload parses cleanly and completely as child chunks
    /// with printable ids. A heuristic for inspection tools, not a guarantee.
    pub fn looks_like_container(&self) -> bool {
        if self.data.len() < 8 {
            return false;
        }
        let mut it = self.children();
        let mut any = false;
        for c in &mut it {
            match c {
                Ok(c) if c.id.is_printable() => any = true,
                _ => return false,
            }
        }
        any && it.pos >= self.data.len()
    }

    /// The payload as a NUL-terminated string (used by `NAME`, `TYPE`, ...).
    /// Returns "" when the bytes are not UTF-8; see [`Chunk::as_cstr_lossy`].
    pub fn as_cstr(&self) -> &'a str {
        std::str::from_utf8(self.cstr_bytes()).unwrap_or("")
    }

    /// The payload bytes before the first NUL.
    pub fn cstr_bytes(&self) -> &'a [u8] {
        let end = self.data.iter().position(|&b| b == 0).unwrap_or(self.data.len());
        &self.data[..end]
    }

    /// The payload as a NUL-terminated string that never comes back empty
    /// for non-empty bytes: UTF-8 when valid, otherwise Latin-1 (one char per
    /// byte). Latin-1 rather than U+FFFD replacement keeps names that differ
    /// only in their non-UTF-8 bytes distinct.
    pub fn as_cstr_lossy(&self) -> std::borrow::Cow<'a, str> {
        let bytes = self.cstr_bytes();
        match std::str::from_utf8(bytes) {
            Ok(s) => std::borrow::Cow::Borrowed(s),
            Err(_) => std::borrow::Cow::Owned(bytes.iter().map(|&b| char::from(b)).collect()),
        }
    }

    pub fn reader(&self) -> Reader<'a> {
        Reader { chunk: *self, pos: 0 }
    }
}

/// Iterator over sibling chunks in a byte range.
pub struct ChunkIter<'a> {
    buf: &'a [u8],
    base: usize,
    pos: usize,
    failed: bool,
}

impl<'a> ChunkIter<'a> {
    pub fn new(buf: &'a [u8], base: usize) -> Self {
        Self { buf, base, pos: 0, failed: false }
    }
}

impl<'a> Iterator for ChunkIter<'a> {
    type Item = Result<Chunk<'a>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed || self.pos + 8 > self.buf.len() {
            return None;
        }
        let id = ChunkId(self.buf[self.pos..self.pos + 4].try_into().unwrap());
        let size = u32::from_le_bytes(self.buf[self.pos + 4..self.pos + 8].try_into().unwrap()) as usize;
        let start = self.pos + 8;
        let available = self.buf.len() - start;
        if size > available {
            self.failed = true;
            return Some(Err(Error::Truncated { id, offset: self.base + self.pos, size, available }));
        }
        self.pos = (start + size + 3) & !3;
        Some(Ok(Chunk { id, data: &self.buf[start..start + size], offset: self.base + start }))
    }
}

/// Little-endian cursor over a chunk payload.
pub struct Reader<'a> {
    chunk: Chunk<'a>,
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn remaining(&self) -> &'a [u8] {
        &self.chunk.data[self.pos..]
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.chunk.data.len());
        let end = end.ok_or(Error::Eof { id: self.chunk.id, offset: self.chunk.offset + self.pos })?;
        let out = &self.chunk.data[self.pos..end];
        self.pos = end;
        Ok(out)
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }

    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.bytes(2)?.try_into().unwrap()))
    }

    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }

    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
}

/// The 32-bit FNV-1a hash Battlefront II uses for names it stores only as
/// hashes. The engine lowercases ASCII before hashing.
pub fn fnv1a(name: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in name.bytes() {
        h ^= u32::from(b | 0x20);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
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

    #[test]
    fn parses_nested_and_aligned() {
        let mut inner = chunk(b"NAME", b"abc\0x"); // 5 bytes, padded to 8
        inner.extend(chunk(b"BODY", &[1, 2, 3, 4]));
        let file = chunk(b"ucfb", &chunk(b"scr_", &inner));
        let root = Chunk::root(&file).unwrap();
        let scr = root.child(b"scr_").unwrap();
        assert!(scr.looks_like_container());
        let kids: Vec<_> = scr.children().map(|c| c.unwrap()).collect();
        assert_eq!(kids.len(), 2);
        assert_eq!(kids[0].as_cstr(), "abc");
        assert_eq!(kids[1].id, b"BODY");
        assert_eq!(kids[1].data, &[1, 2, 3, 4]);
        assert_eq!(&file[kids[1].offset..kids[1].offset + 4], &[1, 2, 3, 4]);
    }

    #[test]
    fn rejects_truncated() {
        let mut file = chunk(b"ucfb", &chunk(b"tex_", &[0; 8]));
        file.truncate(file.len() - 4);
        let root_size = (file.len() - 8) as u32;
        file[4..8].copy_from_slice(&root_size.to_le_bytes());
        let root = Chunk::root(&file).unwrap();
        assert!(matches!(root.children().next(), Some(Err(Error::Truncated { .. }))));
    }

    #[test]
    fn lossy_cstr_keeps_non_utf8_names() {
        let a = chunk(b"NAME", b"\xe9t\xe9\0");
        let b = chunk(b"NAME", b"\xe0\0");
        let a = ChunkIter::new(&a, 0).next().unwrap().unwrap();
        let b = ChunkIter::new(&b, 0).next().unwrap().unwrap();
        assert_eq!(a.as_cstr(), "");
        assert_eq!(a.as_cstr_lossy(), "\u{e9}t\u{e9}");
        assert_eq!(b.as_cstr_lossy(), "\u{e0}");
        let c = chunk(b"NAME", b"plain\0junk");
        assert_eq!(ChunkIter::new(&c, 0).next().unwrap().unwrap().as_cstr_lossy(), "plain");
    }

    #[test]
    fn fnv_is_case_insensitive() {
        assert_eq!(fnv1a("Tat2"), fnv1a("tat2"));
        assert_eq!(fnv1a(""), 0x811c_9dc5);
    }
}
