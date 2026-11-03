//! Decoders for the assets inside Battlefront II `.lvl` files.
//!
//! Everything here reads from the player's own install; nothing from the game
//! is bundled with this crate.

pub mod collision;
pub mod anim;
pub mod install;
pub mod model;
pub mod odf;
pub mod script;
pub mod terrain;
pub mod texture;
pub mod world;

use std::borrow::Cow;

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

/// How many `lvl_` sub-levels deep [`for_each_asset`] descends. Retail files
/// nest at most two deep; the limit keeps crafted files from overflowing the
/// stack.
pub const MAX_LVL_DEPTH: usize = 64;

/// A problem met while walking a file's assets. The walk keeps going past
/// it where it can, so callers get every asset before the problem.
#[derive(Debug, thiserror::Error)]
pub enum WalkError {
    /// A chunk list ended in a chunk that runs past its parent.
    #[error(transparent)]
    Chunk(#[from] ucfb::Error),
    /// A `lvl_` nested deeper than [`MAX_LVL_DEPTH`]; its contents are skipped.
    #[error("lvl_ at offset {offset:#x} is nested more than {MAX_LVL_DEPTH} sub-levels deep; skipped")]
    TooDeep { offset: usize },
}

/// Visit every top-level asset (`tex_`, `modl`, `scr_`, ...) in a file,
/// descending into `lvl_` sub-levels up to [`MAX_LVL_DEPTH`]. `f` receives
/// the asset and the hash of the sub-level it sits in, if any. Returns the
/// problems met on the way (a truncated chunk list, a too-deep sub-level);
/// assets before a problem are still visited.
pub fn for_each_asset<'a>(root: Chunk<'a>, f: &mut impl FnMut(Chunk<'a>, Option<u32>)) -> Vec<WalkError> {
    fn go<'a>(
        it: ucfb::ChunkIter<'a>,
        level: Option<u32>,
        depth: usize,
        f: &mut impl FnMut(Chunk<'a>, Option<u32>),
        errors: &mut Vec<WalkError>,
    ) {
        for child in it {
            let child = match child {
                Ok(c) => c,
                Err(e) => {
                    errors.push(e.into());
                    continue;
                }
            };
            if child.id == b"lvl_" {
                if depth >= MAX_LVL_DEPTH {
                    errors.push(WalkError::TooDeep { offset: child.offset });
                } else if let Some(inner) = children(child) {
                    go(inner, sublevel_hash(child), depth + 1, f, errors);
                }
            } else {
                f(child, level);
            }
        }
    }
    let mut errors = Vec::new();
    go(root.children(), None, 0, f, &mut errors);
    errors
}

/// All assets with a given id, with their sub-level hash, plus the problems
/// [`for_each_asset`] met.
pub fn assets_of<'a>(root: Chunk<'a>, id: &[u8; 4]) -> (Vec<(Chunk<'a>, Option<u32>)>, Vec<WalkError>) {
    let id = ChunkId::new(id);
    let mut out = Vec::new();
    let errors = for_each_asset(root, &mut |c, lvl| {
        if c.id == id {
            out.push((c, lvl));
        }
    });
    (out, errors)
}

/// The `NAME` field of an asset, if present. Names that are not UTF-8 are
/// read as Latin-1 rather than dropped (see [`Chunk::as_cstr_lossy`]).
pub fn asset_name<'a>(c: Chunk<'a>) -> Option<Cow<'a, str>> {
    c.child(b"NAME").map(|n| n.as_cstr_lossy())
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

    /// `depth` nested `lvl_` chunks around one `tex_`.
    fn nested(depth: usize) -> Vec<u8> {
        let inner = chunk(b"tex_", &chunk(b"NAME", b"t\0"));
        // Headers outermost first: each level is the 8-byte chunk header plus
        // the 8-byte sub-level header, then the next level.
        let mut file = Vec::with_capacity(8 + 16 * depth + inner.len());
        file.extend_from_slice(b"ucfb");
        file.extend_from_slice(&((16 * depth + inner.len()) as u32).to_le_bytes());
        for level in 0..depth {
            let payload = (16 * (depth - level) - 8 + inner.len()) as u32;
            file.extend_from_slice(b"lvl_");
            file.extend_from_slice(&payload.to_le_bytes());
            file.extend_from_slice(&0u32.to_le_bytes());
            file.extend_from_slice(&(payload - 8).to_le_bytes());
        }
        file.extend(inner);
        file
    }

    #[test]
    fn walks_nested_sublevels_within_limit() {
        let file = nested(MAX_LVL_DEPTH);
        let (found, errors) = assets_of(Chunk::root(&file).unwrap(), b"tex_");
        assert_eq!(found.len(), 1);
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn deep_nesting_is_an_error_not_a_stack_overflow() {
        // 100k levels used to recurse once per level and abort the process.
        let file = nested(100_000);
        let (found, errors) = assets_of(Chunk::root(&file).unwrap(), b"tex_");
        assert!(found.is_empty());
        assert!(matches!(errors.as_slice(), [WalkError::TooDeep { .. }]), "{errors:?}");
    }

    #[test]
    fn truncated_chunk_list_is_reported() {
        let mut body = chunk(b"tex_", &chunk(b"NAME", b"a\0"));
        body.extend(chunk(b"tex_", &[0; 16]));
        body.truncate(body.len() - 4);
        let file = chunk(b"ucfb", &body);
        let (found, errors) = assets_of(Chunk::root(&file).unwrap(), b"tex_");
        assert_eq!(found.len(), 1);
        assert!(matches!(errors.as_slice(), [WalkError::Chunk(ucfb::Error::Truncated { .. })]), "{errors:?}");
    }
}
