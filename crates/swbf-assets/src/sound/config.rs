//! Munged config chunks (`snd_`, `mus_`, `ffx_`): a `NAME` (u32 hash),
//! then `DATA` entries, each optionally followed by a `SCOP` holding its
//! children. A `DATA` is a u32 key hash, a u8 value count, that many u32
//! values (hashes or `f32` bits), then a u32 string-table size and the
//! table. Sound configs store every name as a hash.

use ucfb::{Chunk, ChunkId};

/// One `DATA` entry and its `SCOP` children.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    pub key: u32,
    pub values: Vec<u32>,
    pub children: Vec<Entry>,
}

impl Entry {
    /// The first value of the first child with `key`.
    pub fn child_value(&self, key: u32) -> Option<u32> {
        self.children.iter().find(|e| e.key == key).and_then(|e| e.values.first().copied())
    }

    /// The first value as a float.
    pub fn float(&self) -> Option<f32> {
        self.values.first().map(|v| f32::from_bits(*v))
    }
}

/// How deep `SCOP`s nest at most; crafted files stop here.
const MAX_DEPTH: usize = 16;

/// The `NAME` hash and the entries of a config chunk's payload.
pub fn read(payload: &[u8]) -> (Option<u32>, Vec<Entry>) {
    let c = Chunk { id: ChunkId(*b"cfg_"), data: payload, offset: 0 };
    let name = c.child(b"NAME").and_then(|n| n.data.get(0..4)).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    (name, scope(c, 0))
}

fn scope(c: Chunk<'_>, depth: usize) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    if depth > MAX_DEPTH {
        return out;
    }
    for ch in c.children().flatten() {
        match &ch.id.0 {
            b"DATA" => {
                let d = ch.data;
                if d.len() < 5 {
                    continue;
                }
                let key = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
                let n = usize::from(d[4]);
                let values = (0..n)
                    .filter_map(|i| d.get(5 + 4 * i..9 + 4 * i))
                    .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                    .collect();
                out.push(Entry { key, values, children: Vec::new() });
            }
            b"SCOP" => {
                if let Some(last) = out.last_mut() {
                    last.children = scope(ch, depth + 1);
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = id.to_vec();
        v.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        v.extend_from_slice(payload);
        while !v.len().is_multiple_of(4) {
            v.push(0);
        }
        v
    }

    pub fn data(key: u32, values: &[u32]) -> Vec<u8> {
        let mut d = key.to_le_bytes().to_vec();
        d.push(values.len() as u8);
        for v in values {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.extend_from_slice(&0u32.to_le_bytes());
        chunk(b"DATA", &d)
    }

    #[test]
    fn entries_with_scopes() {
        let inner = [data(1, &[10]), data(2, &[20, 21])].concat();
        let payload =
            [chunk(b"NAME", &7u32.to_le_bytes()), data(100, &[]), chunk(b"SCOP", &inner), data(200, &[5])].concat();
        let (name, e) = read(&payload);
        assert_eq!(name, Some(7));
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].key, 100);
        assert_eq!(e[0].children.len(), 2);
        assert_eq!(e[0].child_value(2), Some(20));
        assert_eq!(e[0].children[1].values, [20, 21]);
        assert_eq!(e[1].values, [5]);
    }
}
