//! Reading the files a mission loads and indexing their assets by name.
//!
//! A file with requested sub-levels (a side file asked for a few unit
//! classes, the world file asked for `tat2_con`) is read in part: its
//! top-level chunks other than `lvl_`, plus the `lvl_` chunks whose name hash
//! is one of the requested names. That is what the engine loads, and it
//! keeps the 180 MB `side/all.lvl` down to the classes the battle uses.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use swbf_assets::model;
use swbf_assets::texture;
use ucfb::Chunk;

/// One file as loaded: the kept chunks wrapped in a fresh `ucfb` root.
pub struct LoadedFile {
    /// Path relative to `_lvl_pc` (`tat/tat2.lvl`).
    pub name: String,
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    /// Sub-level hashes kept; `None` when the whole file was read.
    pub sublevels: Option<HashSet<u32>>,
    /// True for the map file.
    pub world: bool,
    /// True for files at the root of `_lvl_pc` (`ingame.lvl`).
    pub common: bool,
}

/// Most top-level chunks scanned in one file; retail files have a few hundred.
const MAX_TOP_CHUNKS: usize = 1 << 20;

/// Read `path`, keeping only the requested sub-levels (all of the file when
/// `sublevels` is `None`). The result is a valid UCFB file.
pub fn read_filtered(path: &Path, sublevels: Option<&HashSet<u32>>) -> std::io::Result<Vec<u8>> {
    let Some(wanted) = sublevels else {
        return std::fs::read(path);
    };
    let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_owned());
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    let mut head = [0u8; 8];
    f.read_exact(&mut head)?;
    if &head[..4] != b"ucfb" {
        return Err(bad("not a ucfb file"));
    }
    let end = (8 + u64::from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]))).min(len);
    let mut out = b"ucfb\0\0\0\0".to_vec();
    let mut pos = 8u64;
    for _ in 0..MAX_TOP_CHUNKS {
        if pos + 8 > end {
            break;
        }
        f.seek(SeekFrom::Start(pos))?;
        let mut h = [0u8; 12];
        let got = f.read(&mut h)?;
        if got < 8 {
            break;
        }
        let size = u64::from(u32::from_le_bytes([h[4], h[5], h[6], h[7]]));
        let padded = (size + 3) & !3;
        if pos + 8 + size > end {
            return Err(bad("chunk runs past the end of the file"));
        }
        let keep =
            &h[..4] != b"lvl_" || (got >= 12 && wanted.contains(&u32::from_le_bytes([h[8], h[9], h[10], h[11]])));
        if keep {
            let start = out.len();
            out.resize(start + 8 + padded as usize, 0);
            f.seek(SeekFrom::Start(pos))?;
            f.read_exact(&mut out[start..start + 8 + size as usize])?;
        }
        pos += 8 + padded;
    }
    let body = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&body.to_le_bytes());
    Ok(out)
}

/// Assets of every loaded file by lowercase name; the first file (in load
/// order) that holds a name wins.
#[derive(Default)]
pub struct AssetIndex<'a> {
    pub modls: HashMap<String, Chunk<'a>>,
    pub skels: HashMap<String, Chunk<'a>>,
    /// LOD group name to its most detailed model's name.
    pub lods: HashMap<String, String>,
    pub texs: HashMap<String, Chunk<'a>>,
    /// Collision meshes per model, all from the first (file, sub-level) that
    /// has any for it.
    pub colls: HashMap<String, Vec<Chunk<'a>>>,
    pub prims: HashMap<String, Vec<Chunk<'a>>>,
    /// `sky_` chunks of the world file.
    pub skies: Vec<Chunk<'a>>,
    pub warnings: Vec<String>,
}

impl<'a> AssetIndex<'a> {
    /// Index the files, in order.
    pub fn build(files: &'a [LoadedFile]) -> Self {
        let mut a = AssetIndex::default();
        // (file, sub-level) a model's collision came from.
        let mut coll_src: HashMap<String, (usize, Option<u32>)> = HashMap::new();
        let mut prim_src: HashMap<String, (usize, Option<u32>)> = HashMap::new();
        for (fi, file) in files.iter().enumerate() {
            let root = match Chunk::root(&file.bytes) {
                Ok(r) => r,
                Err(e) => {
                    a.warnings.push(format!("{}: {e}", file.name));
                    continue;
                }
            };
            let errors = swbf_assets::for_each_asset(root, &mut |c, lvl| {
                if let (Some(h), Some(keep)) = (lvl, &file.sublevels)
                    && !keep.contains(&h)
                {
                    return;
                }
                let name = || swbf_assets::asset_name(c).map(|n| n.to_ascii_lowercase());
                match &c.id.0 {
                    b"modl" => {
                        if let Some(k) = name() {
                            a.modls.entry(k).or_insert(c);
                        }
                    }
                    b"skel" => {
                        // Named after its model in INFO, not NAME.
                        if let Some(k) = c.child(b"INFO").map(|i| i.as_cstr_lossy().to_ascii_lowercase()) {
                            a.skels.entry(k).or_insert(c);
                        }
                    }
                    b"gmod" => match model::parse_lod_group(c) {
                        Ok(g) => {
                            if let Some(l) = g.lods.iter().min_by_key(|l| l.level) {
                                a.lods
                                    .entry(g.name.to_ascii_lowercase())
                                    .or_insert_with(|| l.model.to_ascii_lowercase());
                            }
                        }
                        Err(e) => a.warnings.push(format!("{}: gmod at {:#x}: {e}", file.name, c.offset)),
                    },
                    b"tex_" => {
                        if let Some(n) = swbf_assets::asset_name(c) {
                            a.texs.entry(texture::file_stem(&n)).or_insert(c);
                        }
                    }
                    b"coll" => {
                        if let Some(k) = name() {
                            let src = *coll_src.entry(k.clone()).or_insert((fi, lvl));
                            if src == (fi, lvl) {
                                a.colls.entry(k).or_default().push(c);
                            }
                        }
                    }
                    b"prim" => {
                        let k = c.child(b"INFO").map(|i| i.as_cstr_lossy().to_ascii_lowercase());
                        if let Some(k) = k {
                            let src = *prim_src.entry(k.clone()).or_insert((fi, lvl));
                            if src == (fi, lvl) {
                                a.prims.entry(k).or_default().push(c);
                            }
                        }
                    }
                    b"sky_" if file.world => a.skies.push(c),
                    _ => {}
                }
            });
            a.warnings.extend(errors.iter().map(|e| format!("{}: {e}", file.name)));
        }
        a
    }

    /// The `modl` name a `GeometryName` stands for: itself, or the most
    /// detailed model of the LOD group of that name.
    pub fn resolve_model(&self, geometry: &str) -> Option<String> {
        let g = geometry.to_ascii_lowercase();
        if self.modls.contains_key(&g) {
            return Some(g);
        }
        self.lods.get(&g).filter(|m| self.modls.contains_key(*m)).cloned()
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

    fn lvl(name: &str, inner: &[u8]) -> Vec<u8> {
        let mut p = ucfb::fnv1a(name).to_le_bytes().to_vec();
        p.extend_from_slice(&(inner.len() as u32).to_le_bytes());
        p.extend_from_slice(inner);
        chunk(b"lvl_", &p)
    }

    #[test]
    fn filtered_read_keeps_wanted_sublevels() {
        let tex = |n: &str| chunk(b"tex_", &chunk(b"NAME", format!("{n}\0").as_bytes()));
        let body = [tex("top"), lvl("a", &tex("in_a")), lvl("b", &tex("in_b"))].concat();
        let file = chunk(b"ucfb", &body);
        let dir = std::env::temp_dir().join(format!("battle-scene-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("f.lvl");
        std::fs::write(&path, &file).unwrap();
        let keep: HashSet<u32> = [ucfb::fnv1a("b")].into();
        let bytes = read_filtered(&path, Some(&keep)).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        let files =
            vec![LoadedFile { name: "f.lvl".into(), path, bytes, sublevels: Some(keep), world: false, common: false }];
        let idx = AssetIndex::build(&files);
        let mut names: Vec<&String> = idx.texs.keys().collect();
        names.sort();
        assert_eq!(names, ["in_b", "top"]);
        assert!(idx.warnings.is_empty(), "{:?}", idx.warnings);
    }
}
