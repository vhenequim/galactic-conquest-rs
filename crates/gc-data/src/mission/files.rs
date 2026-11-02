//! Finding the files a mission loads and checking their sub-levels.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::{DataFile, MissionSetup};

/// Most top-level chunks scanned in one file (retail files have a few hundred).
const MAX_TOP_CHUNKS: usize = 1 << 20;

/// The file a [`DataFile`] names, under `lvl_dir` (`GameData/data/_lvl_pc`),
/// matching each path component case-insensitively. `None` for add-on
/// (`dc:`) files and files that do not exist.
pub fn resolve_data_file(lvl_dir: &Path, file: &DataFile) -> Option<PathBuf> {
    if file.addon {
        return None;
    }
    let mut cur = lvl_dir.to_path_buf();
    for part in file.path.split('/').filter(|p| !p.is_empty()) {
        if part == ".." {
            return None;
        }
        let direct = cur.join(part);
        cur = if direct.exists() {
            direct
        } else {
            std::fs::read_dir(&cur)
                .ok()?
                .flatten()
                .find(|e| e.file_name().to_str().is_some_and(|n| n.eq_ignore_ascii_case(part)))?
                .path()
        };
    }
    cur.is_file().then_some(cur)
}

/// Result of checking one [`DataFile`] against the install.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DataFileCheck {
    /// [`DataFile::path`].
    pub path: String,
    pub resolved: Option<PathBuf>,
    /// Requested sub-levels with no `lvl_` chunk of that name hash at the
    /// top level of the file.
    pub missing_sublevels: Vec<String>,
    /// Why the file could not be read or scanned.
    pub error: Option<String>,
}

impl DataFileCheck {
    pub fn ok(&self) -> bool {
        self.resolved.is_some() && self.missing_sublevels.is_empty() && self.error.is_none()
    }
}

/// Check that every data file of `setup` exists and holds the sub-levels it
/// asks for (a `lvl_` chunk whose name hash is [`ucfb::fnv1a`] of the
/// name). Only chunk headers are read.
pub fn verify_data_files(lvl_dir: &Path, setup: &MissionSetup) -> Vec<DataFileCheck> {
    setup
        .data_files
        .iter()
        .map(|d| {
            let resolved = resolve_data_file(lvl_dir, d);
            let mut check = DataFileCheck {
                path: d.path.clone(),
                resolved: resolved.clone(),
                missing_sublevels: vec![],
                error: None,
            };
            match resolved {
                None => check.error = Some(if d.addon { "add-on file".into() } else { "file not found".into() }),
                Some(p) if !d.sublevels.is_empty() => match sublevel_hashes(&p) {
                    Ok(hashes) => {
                        check.missing_sublevels =
                            d.sublevels.iter().filter(|s| !hashes.contains(&ucfb::fnv1a(s))).cloned().collect();
                    }
                    Err(e) => check.error = Some(e),
                },
                Some(_) => {}
            }
            check
        })
        .collect()
}

/// Name hashes of the top-level `lvl_` chunks of a munged file, reading
/// only chunk headers.
pub fn sublevel_hashes(path: &Path) -> Result<Vec<u32>, String> {
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut f = File::open(path).map_err(err)?;
    let len = f.metadata().map_err(err)?.len();
    let mut head = [0u8; 8];
    f.read_exact(&mut head).map_err(err)?;
    if &head[..4] != b"ucfb" {
        return Err(format!("{}: not a UCFB file", path.display()));
    }
    let end = (8 + u64::from(u32::from_le_bytes(head[4..].try_into().unwrap_or_default()))).min(len);
    let mut pos = 8u64;
    let mut out = Vec::new();
    for _ in 0..MAX_TOP_CHUNKS {
        if pos + 8 > end {
            return Ok(out);
        }
        f.seek(SeekFrom::Start(pos)).map_err(err)?;
        let mut h = [0u8; 12];
        let n = if pos + 12 <= end { 12 } else { 8 };
        f.read_exact(&mut h[..n]).map_err(err)?;
        let size = u64::from(u32::from_le_bytes([h[4], h[5], h[6], h[7]]));
        if pos + 8 + size > end {
            return Err(format!("{}: chunk at {pos:#x} runs past the end of the file", path.display()));
        }
        if &h[..4] == b"lvl_" && size >= 4 && n == 12 {
            out.push(u32::from_le_bytes([h[8], h[9], h[10], h[11]]));
        }
        pos += (8 + size).next_multiple_of(4);
    }
    Err(format!("{}: more than {MAX_TOP_CHUNKS} top-level chunks", path.display()))
}
