//! Decoders for the assets inside Battlefront II `.lvl` files.
//!
//! Everything here reads from the player's own install; nothing from the game
//! is bundled with this crate.

pub mod install;
pub mod model;
pub mod script;
pub mod texture;

use ucfb::{Chunk, ChunkId};

/// Uppercase ids are fields (raw data) except these, which hold children.
const UPPERCASE_CONTAINERS: &[&[u8; 4]] = &[b"FMT_", b"FACE", b"LVL_", b"SCOP"];

/// Children of `c`, if it holds any. Lowercase ids are objects; uppercase ids
/// are fields unless listed in [`UPPERCASE_CONTAINERS`]. `lvl_` sub-levels put
/// an 8-byte header (name hash, size) before their children.
pub fn children(c: Chunk<'_>) -> Option<ucfb::ChunkIter<'_>> {
    if c.id == b"lvl_" {
        return (c.data.len() >= 8).then(|| c.children_after(8));
    }
    let lowercase = c.id.0.iter().any(u8::is_ascii_lowercase);
    let allowed = lowercase || UPPERCASE_CONTAINERS.iter().any(|id| c.id == *id);
    (allowed && c.looks_like_container()).then(|| c.children())
}

/// Name hash of a `lvl_` sub-level (FNV-1a of its lowercase name).
pub fn sublevel_hash(c: Chunk<'_>) -> Option<u32> {
    (c.id == b"lvl_" && c.data.len() >= 4).then(|| u32::from_le_bytes(c.data[..4].try_into().unwrap()))
}

/// Visit every top-level asset (`tex_`, `modl`, `scr_`, ...) in a file,
/// descending into `lvl_` sub-levels. `f` receives the asset and the hash of
/// the sub-level it sits in, if any.
pub fn for_each_asset<'a>(root: Chunk<'a>, f: &mut impl FnMut(Chunk<'a>, Option<u32>)) {
    fn go<'a>(c: Chunk<'a>, level: Option<u32>, f: &mut impl FnMut(Chunk<'a>, Option<u32>)) {
        for child in c.children().flatten() {
            if child.id == b"lvl_" {
                if let Some(it) = children(child) {
                    let hash = sublevel_hash(child);
                    for grandchild in it.flatten() {
                        if grandchild.id == b"lvl_" {
                            go(grandchild, hash, f);
                        } else {
                            f(grandchild, hash);
                        }
                    }
                }
            } else {
                f(child, level);
            }
        }
    }
    go(root, None, f);
}

/// All assets with a given id, with their sub-level hash.
pub fn assets_of<'a>(root: Chunk<'a>, id: &[u8; 4]) -> Vec<(Chunk<'a>, Option<u32>)> {
    let id = ChunkId::new(id);
    let mut out = Vec::new();
    for_each_asset(root, &mut |c, lvl| {
        if c.id == id {
            out.push((c, lvl));
        }
    });
    out
}

/// The `NAME` field of an asset, if present.
pub fn asset_name<'a>(c: Chunk<'a>) -> Option<&'a str> {
    c.child(b"NAME").map(|n| n.as_cstr())
}
