//! A droid's wreck: the pieces it breaks into when destroyed and the
//! explosion it makes (`docs/design/clone-wars.md` 8.3), read from its
//! class's ODF: each `ChunkSection` (`ChunkGeometryName`, `ChunkNodeName`,
//! `ChunkTrailEffect`, `ChunkSpeed`, `ChunkOmega`) and `ExplosionName`
//! (its `LightColor`, `LightRadius` and `LightDuration`). The B1
//! (`cis_inf_marine`) breaks into `bdroid_chunk1` to `bdroid_chunk5` and
//! makes `cis_inf_droid_exp`.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use swbf_assets::model;
use swbf_assets::odf::OdfDb;
use swbf_assets::texture;
use ucfb::Chunk;

use crate::assets::{AssetIndex, LoadedFile, read_filtered};
use crate::{Error, Model, Result, Texture, convert};

/// One piece of a wreck.
#[derive(Debug, Clone)]
pub struct WreckChunk {
    /// `ChunkGeometryName` (`bdroid_chunk1`).
    pub geometry: String,
    /// The model, in its own space (metres, +Y up, as the scene's models).
    pub model: Model,
    /// `ChunkNodeName`: the joint it flies off from (`bone_neck`).
    pub node: Option<String>,
    /// `ChunkTrailEffect` (`com_sfx_chunksmolder`).
    pub trail: Option<String>,
    /// `ChunkSpeed`, m/s.
    pub speed: f32,
    /// `ChunkOmega`, radians per second about each axis.
    pub omega: [f32; 3],
}

/// The explosion a class makes when it dies (`ExplosionName`).
#[derive(Debug, Clone, PartialEq)]
pub struct WreckExplosion {
    /// `cis_inf_droid_exp`.
    pub name: String,
    /// `Effect`, the particle effect (not drawn: the app draws its own).
    pub effect: Option<String>,
    /// `LightColor` (RGBA, 0 to 255), `LightRadius` (m), `LightDuration` (s).
    pub light_color: Option<[u8; 4]>,
    pub light_radius: Option<f32>,
    pub light_duration: Option<f32>,
    /// `SoundProperty`.
    pub sound: Option<String>,
}

/// What a class leaves when it dies.
#[derive(Debug, Clone, Default)]
pub struct Wreck {
    /// The class (`cis_inf_marine`).
    pub class: String,
    /// In `ChunkSection` order; empty for a class with none.
    pub chunks: Vec<WreckChunk>,
    pub explosion: Option<WreckExplosion>,
    /// The chunks' textures by key, as their materials name them.
    pub textures: BTreeMap<String, Texture>,
    /// Geometry the ODF names that no file holds, and other problems.
    pub warnings: Vec<String>,
}

/// One `ChunkSection` as the ODF lists it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChunkSpec {
    pub geometry: String,
    pub node: Option<String>,
    pub trail: Option<String>,
    pub speed: Option<f32>,
    pub omega: Option<[f32; 3]>,
}

/// The ODF keys of a chunk section.
const CHUNK_KEYS: [&str; 6] =
    ["ChunkSection", "ChunkGeometryName", "ChunkNodeName", "ChunkTrailEffect", "ChunkSpeed", "ChunkOmega"];

/// The `ChunkSection`s of a class's resolved properties, in file order:
/// `(key, value)` pairs, each `ChunkSection` starting a new piece.
pub fn chunk_specs<'a>(props: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<ChunkSpec> {
    let mut out: Vec<ChunkSpec> = Vec::new();
    let mut open = false;
    for (k, v) in props {
        let v = v.trim();
        match k.to_ascii_lowercase().as_str() {
            "chunksection" => {
                out.push(ChunkSpec::default());
                open = true;
            }
            "chunkgeometryname" => {
                if !open {
                    out.push(ChunkSpec::default());
                }
                open = false;
                if let Some(c) = out.last_mut() {
                    c.geometry = v.to_ascii_lowercase();
                }
            }
            key => {
                let Some(c) = out.last_mut() else { continue };
                match key {
                    "chunknodename" => c.node = Some(v.to_owned()),
                    "chunktraileffect" => c.trail = Some(v.to_owned()),
                    "chunkspeed" => c.speed = v.parse().ok(),
                    "chunkomega" => {
                        let n: Vec<f32> = v.split_whitespace().filter_map(|t| t.parse().ok()).collect();
                        c.omega = (n.len() >= 3).then(|| [n[0], n[1], n[2]]);
                    }
                    _ => {}
                }
            }
        }
    }
    out.retain(|c| !c.geometry.is_empty());
    out
}

/// Loads class `class`'s wreck from an install's `_lvl_pc`: its ODF from
/// `ingame.lvl` and its side file (`side/cis.lvl`, only the class's own
/// sub-level), its chunk models and their textures.
pub fn load_wreck(lvl_dir: &Path, class: &str) -> Result<Wreck> {
    let class = class.to_ascii_lowercase();
    let prefix = class.split('_').next().unwrap_or(&class).to_owned();
    let side = lvl_dir.join("side").join(format!("{prefix}.lvl"));
    let ingame = lvl_dir.join("ingame.lvl");
    let keep: HashSet<u32> = [ucfb::fnv1a(&class)].into();
    let read = |path: &Path, keep: Option<&HashSet<u32>>| {
        read_filtered(path, keep).map_err(|e| Error::Io { path: path.to_path_buf(), source: e })
    };
    let files = vec![
        LoadedFile {
            name: format!("side/{prefix}.lvl"),
            path: side.clone(),
            bytes: read(&side, Some(&keep))?,
            sublevels: Some(keep.clone()),
            world: false,
            common: false,
        },
        LoadedFile {
            name: "ingame.lvl".into(),
            path: ingame.clone(),
            bytes: read(&ingame, None)?,
            sublevels: None,
            world: false,
            common: true,
        },
    ];
    let mut odf = OdfDb::new();
    let mut warnings = Vec::new();
    // The engine's order: shared classes first, the side's over them.
    for f in files.iter().rev() {
        if let Err(e) = odf.load(&f.name, &f.bytes) {
            warnings.push(format!("{}: classes: {e}", f.name));
        }
    }
    let resolved =
        odf.resolve(&class).map_err(|e| Error::Format { path: side.clone(), msg: format!("{class}: {e}") })?;
    // Properties are stored by name hash: keep the chunk keys, in order.
    let props: Vec<(&str, &str)> = resolved
        .merged()
        .into_iter()
        .filter_map(|m| CHUNK_KEYS.iter().find(|k| ucfb::fnv1a(k) == m.hash).map(|k| (*k, m.value)))
        .collect();
    let specs = chunk_specs(props);
    let explosion = resolved.get("ExplosionName").and_then(|name| {
        let e = odf.explosion(name).map_err(|e| warnings.push(format!("explosion {name}: {e}"))).ok()?;
        Some(WreckExplosion {
            name: name.to_owned(),
            effect: e.effect,
            light_color: e.light_color,
            light_radius: e.light_radius,
            light_duration: e.light_duration,
            sound: e.sound,
        })
    });
    let assets = AssetIndex::build(&files);
    let mut parsed = Vec::new();
    let mut texture_refs: BTreeSet<String> = BTreeSet::new();
    for spec in specs {
        let Some(key) = assets.resolve_model(&spec.geometry) else {
            warnings.push(format!("chunk model {} not found", spec.geometry));
            continue;
        };
        let m = match model::parse_model(assets.modls[&key]) {
            Ok(m) => m,
            Err(e) => {
                warnings.push(format!("chunk model {key}: {e}"));
                continue;
            }
        };
        let skel = assets.skels.get(&key).and_then(|c| model::parse_skeleton(*c).ok());
        for s in &m.segments {
            texture_refs.extend(s.material.textures.iter().filter(|t| !t.is_empty()).map(|t| texture::file_stem(t)));
        }
        parsed.push((spec, key, m, skel));
    }
    let mut textures = BTreeMap::new();
    for stem in texture_refs {
        let Some(c) = assets.texs.get(&stem).copied() else {
            warnings.push(format!("texture {stem} not found"));
            continue;
        };
        match decode(c) {
            Ok(t) => {
                textures.insert(stem, t);
            }
            Err(e) => warnings.push(format!("texture {stem}: {e}")),
        }
    }
    let chunks = parsed
        .into_iter()
        .map(|(spec, key, m, skel)| {
            let mut lookup = |t: &str| Some(texture::file_stem(t)).filter(|s| textures.contains_key(s));
            WreckChunk {
                model: convert::model(&key, &m, skel.as_ref(), &mut lookup),
                geometry: spec.geometry,
                node: spec.node,
                trail: spec.trail,
                speed: spec.speed.unwrap_or(8.0),
                omega: spec.omega.unwrap_or([4.0; 3]),
            }
        })
        .collect();
    Ok(Wreck { class, chunks, explosion, textures, warnings })
}

/// A texture's best stored format, mip 0, as RGBA8.
fn decode(c: Chunk<'_>) -> std::result::Result<Texture, String> {
    let t = texture::Texture::parse(c).map_err(|e| e.to_string())?;
    let best = t.best().ok_or_else(|| "no stored format".to_owned())?;
    let image = texture::decode(best, 0, 0).map_err(|e| e.to_string())?;
    Ok(Texture { width: image.width, height: image.height, rgba: image.rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_sections_are_read_in_order() {
        let props = [
            ("ExplosionName", "cis_inf_droid_exp"),
            ("ChunkSection", "CHUNK1"),
            ("ChunkGeometryName", "bdroid_chunk1"),
            ("ChunkNodeName", "bone_neck"),
            ("ChunkTrailEffect", "com_sfx_chunksmolder"),
            ("ChunkOmega", "4.0 4.0 4.0"),
            ("ChunkSpeed", "8.0"),
            ("ChunkSection", "CHUNK2"),
            ("ChunkGeometryName", "BDROID_CHUNK2"),
            ("ChunkNodeName", "bone_l_upperarm"),
            // A section with no geometry is dropped.
            ("ChunkSection", "CHUNK3"),
            ("ChunkSpeed", "3.0"),
        ];
        let specs = chunk_specs(props);
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].geometry, "bdroid_chunk1");
        assert_eq!(specs[0].node.as_deref(), Some("bone_neck"));
        assert_eq!(specs[0].trail.as_deref(), Some("com_sfx_chunksmolder"));
        assert_eq!((specs[0].speed, specs[0].omega), (Some(8.0), Some([4.0; 3])));
        assert_eq!((specs[1].geometry.as_str(), specs[1].node.as_deref()), ("bdroid_chunk2", Some("bone_l_upperarm")));
        assert_eq!(specs[1].speed, None);
    }

    /// The B1's five pieces and its explosion, from the install (skipped
    /// without one).
    #[test]
    fn the_b1_breaks_into_five_pieces() {
        let Some(root) = swbf_assets::install::find() else {
            eprintln!("skipped: no Battlefront II install");
            return;
        };
        let w = load_wreck(&swbf_assets::install::lvl_dir(&root), "cis_inf_marine").expect("loads");
        let names: Vec<&str> = w.chunks.iter().map(|c| c.geometry.as_str()).collect();
        assert_eq!(names, ["bdroid_chunk1", "bdroid_chunk2", "bdroid_chunk3", "bdroid_chunk4", "bdroid_chunk5"]);
        assert_eq!(w.chunks[0].node.as_deref(), Some("bone_neck"));
        assert!(w.chunks.iter().all(|c| !c.model.parts.is_empty()), "{:?}", w.warnings);
        assert_eq!(w.explosion.as_ref().map(|e| e.name.as_str()), Some("cis_inf_droid_exp"));
        eprintln!("B1 wreck: {:?}; warnings {:?}", w.explosion, w.warnings);
    }
}
