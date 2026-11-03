//! The munged "config" encoding: a tree of hashed keys with float or string
//! values, used by `path` (and by other config chunks such as `fx__` or
//! `sky_`, which this crate does not decode).
//!
//! Layout:
//!
//! ```text
//! DATA  u32 key hash (FNV-1a of the key, see ucfb::fnv1a),
//!       u8 value count n, u32 x n values,
//!       u32 string table size, string table (NUL-terminated strings)
//! SCOP  children (DATA and SCOP) belonging to the DATA just before it
//! ```
//!
//! A value is either an `f32` or, for strings, the byte offset of the string
//! counted from the end of the value array (so the first string of a table
//! sits at offset 4, just past the table size). The munger keeps no type tag:
//! a value is read as a string when the table is not empty and the word is an
//! offset that lands on a string start inside it, otherwise as a float. Floats
//! that look like such offsets are denormals around 1e-44, which retail data
//! never holds where a string table exists.

use ucfb::Chunk;

use super::{Error, Result};

/// How deep `SCOP` may nest. Retail paths nest four deep; the limit keeps
/// crafted files from overflowing the stack.
pub const MAX_DEPTH: usize = 32;

/// One value of a `DATA` entry.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Float(f32),
    Str(String),
}

impl Value {
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Value::Float(f) => Some(*f),
            Value::Str(_) => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            Value::Float(_) => None,
        }
    }
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Float(v) => write!(f, "{v}"),
            Value::Str(s) => write!(f, "{s:?}"),
        }
    }
}

/// A decoded `DATA` with the `SCOP` that follows it, if any.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Entry {
    pub hash: u32,
    pub values: Vec<Value>,
    /// Children from the `SCOP` right after this `DATA` (empty without one).
    pub children: Vec<Entry>,
    /// True when a `SCOP` followed, even an empty one.
    pub has_scope: bool,
}

impl Entry {
    /// First value as a float.
    pub fn f32(&self) -> Option<f32> {
        self.values.first().and_then(Value::as_f32)
    }

    /// First value as a string.
    pub fn str(&self) -> Option<&str> {
        self.values.first().and_then(Value::as_str)
    }

    /// First child with this key hash.
    pub fn child(&self, hash: u32) -> Option<&Entry> {
        self.children.iter().find(|e| e.hash == hash)
    }
}

/// Decode one `DATA` payload.
pub fn read_data(c: Chunk<'_>) -> Result<Entry> {
    let mut r = c.reader();
    let hash = r.u32()?;
    let n = usize::from(r.u8()?);
    let raw = r.bytes(4 * n)?;
    let table_size = r.u32()? as usize;
    let table = r.bytes(table_size).map_err(|_| Error::Invalid {
        offset: c.offset,
        what: format!("DATA string table of {table_size} bytes overruns the chunk"),
    })?;
    let values = raw
        .as_chunks::<4>()
        .0
        .iter()
        .map(|w| {
            let word = u32::from_le_bytes(*w);
            string_at(table, word).map_or_else(|| Value::Float(f32::from_bits(word)), Value::Str)
        })
        .collect();
    Ok(Entry { hash, values, children: Vec::new(), has_scope: false })
}

/// The string a value word points at, if it is a valid offset (counted from
/// the table size field) to a string start in `table`.
fn string_at(table: &[u8], word: u32) -> Option<String> {
    let off = (word as usize).checked_sub(4)?;
    if table.is_empty() || off >= table.len() || (off > 0 && table[off - 1] != 0) {
        return None;
    }
    let s = &table[off..];
    let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    let bytes = &s[..end];
    Some(match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    })
}

/// Decode the `DATA`/`SCOP` children of a config chunk. Other child ids are
/// returned separately (with their chunk) for the caller to handle, such as
/// the `NAME` of a `path`.
pub fn read_entries<'a>(parent: Chunk<'a>) -> Result<(Vec<Entry>, Vec<Chunk<'a>>)> {
    let mut others = Vec::new();
    let entries = read_scope(parent, 0, &mut others)?;
    Ok((entries, others))
}

fn read_scope<'a>(parent: Chunk<'a>, depth: usize, others: &mut Vec<Chunk<'a>>) -> Result<Vec<Entry>> {
    if depth > MAX_DEPTH {
        return Err(Error::TooDeep { offset: parent.offset });
    }
    let mut out: Vec<Entry> = Vec::new();
    for c in parent.children() {
        let c = c?;
        if c.id == b"DATA" {
            out.push(read_data(c)?);
        } else if c.id == b"SCOP" {
            let children = read_scope(c, depth + 1, &mut Vec::new())?;
            match out.last_mut() {
                Some(last) if !last.has_scope => {
                    last.children = children;
                    last.has_scope = true;
                }
                _ => return Err(Error::Invalid { offset: c.offset, what: "SCOP without a DATA before it".into() }),
            }
        } else if depth == 0 {
            others.push(c);
        } else {
            return Err(Error::Invalid { offset: c.offset, what: format!("unexpected {} inside SCOP", c.id) });
        }
    }
    Ok(out)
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

    fn data(hash: u32, words: &[u32], table: &[u8]) -> Vec<u8> {
        let mut p = hash.to_le_bytes().to_vec();
        p.push(words.len() as u8);
        for w in words {
            p.extend_from_slice(&w.to_le_bytes());
        }
        p.extend_from_slice(&(table.len() as u32).to_le_bytes());
        p.extend_from_slice(table);
        chunk(b"DATA", &p)
    }

    #[test]
    fn floats_strings_and_scopes() {
        let mut body = data(1, &[10f32.to_bits()], b"");
        body.extend(data(2, &[4, 8], b"abc\0de\0"));
        let mut inner = data(3, &[1f32.to_bits(), 2f32.to_bits(), 3f32.to_bits()], b"");
        inner.extend(chunk(b"SCOP", &[]));
        body.extend(chunk(b"SCOP", &inner));
        body.extend(chunk(b"NAME", &7u32.to_le_bytes()));
        let file = chunk(b"path", &body);
        let c = ucfb::ChunkIter::new(&file, 0).next().unwrap().unwrap();
        let (e, others) = read_entries(c).unwrap();
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].f32(), Some(10.0));
        assert_eq!(e[1].values, vec![Value::Str("abc".into()), Value::Str("de".into())]);
        assert!(e[1].has_scope);
        assert_eq!(e[1].children[0].values.len(), 3);
        assert!(e[1].children[0].has_scope && e[1].children[0].children.is_empty());
        assert_eq!(others.len(), 1);
    }

    #[test]
    fn bad_table_size_is_an_error() {
        let mut p = 1u32.to_le_bytes().to_vec();
        p.push(0);
        p.extend_from_slice(&1000u32.to_le_bytes());
        let file = chunk(b"DATA", &p);
        let c = ucfb::ChunkIter::new(&file, 0).next().unwrap().unwrap();
        assert!(read_data(c).is_err());
    }

    #[test]
    fn orphan_scope_is_an_error() {
        let file = chunk(b"path", &chunk(b"SCOP", &[]));
        let c = ucfb::ChunkIter::new(&file, 0).next().unwrap().unwrap();
        assert!(read_entries(c).is_err());
    }
}
