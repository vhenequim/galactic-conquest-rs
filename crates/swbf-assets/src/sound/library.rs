//! Sound properties by name, followed to decoded audio.
//!
//! A property lives in a `snd_` config: a `SoundProperties` (bank
//! samples), `SoundStreamProperties` (voice and ambience: `Stream` names
//! the stream) or `soundstream` (music) entry, with a `Name`, the
//! template it `Inherit`s parameters from, the parameters (`Gain`,
//! `PitchDev`, `MinDistance` ...) and its `Sample` / `Segment` (hash,
//! weight) list. Bank samples are found by id in any file's banks that
//! hold data (`common.bnk` on PC); segments in the named stream.
//!
//! Footstep foley lives in `ffx_` configs: `FoleyFXSoldier` entries give
//! a foley class (`imp_inf_trooper`, the ODF's `FoleyFXClass`) its
//! footstep, jump, land and body-fall properties; `FoleyFXGroup`s say
//! which of them apply on a material (`terrain_foley`, `metal_foley`,
//! `stone_foley`).

use std::collections::HashMap;
use std::path::Path;

use super::config::Entry;
use super::{Pcm, SoundError, SoundFile, hash, keys};

/// One sound property.
#[derive(Debug, Clone, PartialEq)]
pub struct Property {
    /// `SoundProperties`, `SoundStreamProperties` or `soundstream` (hash).
    pub kind: u32,
    pub name: u32,
    /// Every field but the sample list: key and values.
    pub fields: Vec<(u32, Vec<u32>)>,
    /// Samples or segments with their weights.
    pub samples: Vec<(u32, f32)>,
}

impl Property {
    fn field(&self, key: u32) -> Option<u32> {
        self.fields.iter().find(|(k, _)| *k == key).and_then(|(_, v)| v.first().copied())
    }
}

/// A property's playback parameters, its templates' filled in; the
/// engine's defaults where neither sets one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SoundParams {
    pub gain: f32,
    pub gain_dev: f32,
    pub pitch: f32,
    pub pitch_dev: f32,
    /// Full volume up to here, metres.
    pub min_distance: f32,
    /// Silent from here.
    pub max_distance: f32,
    /// Falloff exponent between the two.
    pub roll_off: f32,
    pub looping: bool,
    /// Positional.
    pub mode_3d: bool,
    /// Chance the sound plays at all (pain lines: 0.85).
    pub probability: f32,
    /// The stream its segments are in (`None`: bank samples).
    pub stream: Option<u32>,
}

impl Default for SoundParams {
    fn default() -> Self {
        SoundParams {
            gain: 1.0,
            gain_dev: 0.0,
            pitch: 1.0,
            pitch_dev: 0.0,
            min_distance: 5.0,
            max_distance: 100.0,
            roll_off: 1.0,
            looping: false,
            mode_3d: false,
            probability: 1.0,
            stream: None,
        }
    }
}

/// A foley class's sounds on one material: property hashes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Foley {
    pub name: u32,
    pub class: u32,
    pub walk_left: u32,
    pub walk_right: u32,
    pub run_left: u32,
    pub run_right: u32,
    pub stop: u32,
    pub jump: u32,
    pub land: u32,
    pub roll: u32,
    pub squat: u32,
    pub body_fall: u32,
}

/// Properties of one sub-level (and the templates of `core.lvl`) with
/// the files that hold their audio.
pub struct SoundLibrary {
    files: Vec<SoundFile>,
    props: HashMap<u32, Property>,
    /// Foley entries in file order; a later entry of the same name
    /// replaces an earlier one (a sub-level's `cw_foley_dirt` and
    /// `gcw_foley_dirt` both name their trooper entry alike).
    foley: Vec<Foley>,
    /// Foley groups by name; groups of the same name add up.
    groups: HashMap<u32, Vec<u32>>,
    /// Which file has the data of each bank sample, by id.
    samples: HashMap<u32, usize>,
    /// Which file has each stream, by name.
    streams: HashMap<u32, usize>,
}

/// How deep `Inherit` chains are followed.
const MAX_INHERIT: usize = 8;

impl SoundLibrary {
    /// Indexes `files`. A property defined twice keeps its first copy, so
    /// give the world file before `core.lvl`.
    pub fn new(files: Vec<SoundFile>) -> SoundLibrary {
        let mut props = HashMap::new();
        let mut foley = Vec::new();
        let mut groups = HashMap::new();
        let mut samples = HashMap::new();
        let mut streams = HashMap::new();
        for (fi, f) in files.iter().enumerate() {
            for c in &f.configs {
                for top in &c.entries {
                    match top.key {
                        keys::SOUND_PROPERTIES | keys::SOUND_STREAM_PROPERTIES | keys::SOUNDSTREAM => {
                            if let Some(p) = property(top) {
                                props.entry(p.name).or_insert(p);
                            }
                        }
                        keys::FOLEY_FX_SOLDIER => {
                            let f = foley_of(top);
                            foley.retain(|x: &Foley| x.name != f.name);
                            foley.push(f);
                        }
                        keys::FOLEY_FX_GROUP => {
                            if let Some(name) = top.child_value(keys::NAME) {
                                let members = top
                                    .children
                                    .iter()
                                    .filter(|e| e.key == keys::FOLEY_FX)
                                    .filter_map(|e| e.values.first().copied());
                                groups.entry(name).or_insert_with(Vec::new).extend(members);
                            }
                        }
                        _ => {}
                    }
                }
            }
            for b in &f.banks {
                if b.data.is_some() {
                    for s in &b.samples {
                        samples.entry(s.id).or_insert(fi);
                    }
                }
            }
            for s in &f.streams {
                streams.entry(s.name).or_insert(fi);
            }
        }
        SoundLibrary { files, props, foley, groups, samples, streams }
    }

    /// Indexes the sound files of one world sub-level from an install's
    /// `_lvl_pc` folder: `sound/<world>.lvl` (only sub-level `sublevel`,
    /// `tat2gcw`), `sound/global.lvl` (voice and music streams),
    /// `sound/common.bnk` (the samples) and `core.lvl` (the templates).
    /// Files that are missing are skipped; `None` when none could be read.
    pub fn open_world(lvl_dir: &Path, world: &str, sublevel: &str) -> Result<SoundLibrary, SoundError> {
        let sub = hash(sublevel);
        let sound = lvl_dir.join("sound");
        let paths = [
            (sound.join(format!("{}.lvl", world.to_ascii_lowercase())), Some(sub)),
            (sound.join("global.lvl"), None),
            (sound.join("common.bnk"), None),
            (lvl_dir.join("core.lvl"), Some(sub)),
        ];
        let mut files = Vec::new();
        let mut first_err = None;
        for (p, want) in paths {
            match SoundFile::open(&p, want) {
                Ok(f) => files.push(f),
                Err(e) => {
                    first_err.get_or_insert(e);
                }
            }
        }
        if files.is_empty() {
            return Err(first_err.unwrap_or(SoundError::NotUcfb));
        }
        Ok(SoundLibrary::new(files))
    }

    /// The files indexed.
    pub fn files(&self) -> &[SoundFile] {
        &self.files
    }

    /// How many properties are known.
    pub fn len(&self) -> usize {
        self.props.len()
    }

    pub fn is_empty(&self) -> bool {
        self.props.is_empty()
    }

    /// The property named `name` (hash).
    pub fn property(&self, name: u32) -> Option<&Property> {
        self.props.get(&name)
    }

    /// A field of a property, from its own fields or its templates'.
    pub fn field(&self, p: &Property, key: u32) -> Option<u32> {
        let mut cur = p;
        for _ in 0..MAX_INHERIT {
            if let Some(v) = cur.field(key) {
                return Some(v);
            }
            cur = self.props.get(&cur.field(keys::INHERIT)?)?;
        }
        None
    }

    /// The playback parameters of a property.
    pub fn params(&self, p: &Property) -> SoundParams {
        let d = SoundParams::default();
        let f = |key: u32, default: f32| {
            self.field(p, key).map(f32::from_bits).filter(|v| v.is_finite()).unwrap_or(default)
        };
        let max = f(keys::MAX_DISTANCE, f(keys::MUTE_DISTANCE, d.max_distance));
        SoundParams {
            gain: f(keys::GAIN, d.gain),
            gain_dev: f(keys::GAIN_DEV, d.gain_dev),
            pitch: f(keys::PITCH, d.pitch),
            pitch_dev: f(keys::PITCH_DEV, d.pitch_dev),
            min_distance: f(keys::MIN_DISTANCE, d.min_distance),
            max_distance: max,
            roll_off: f(keys::ROLL_OFF, d.roll_off),
            looping: f(keys::LOOPING, 0.0) != 0.0,
            mode_3d: f(keys::MODE_3D, 0.0) != 0.0,
            probability: f(keys::PLAY_PROBABILITY, d.probability),
            stream: self.field(p, keys::STREAM_FIELD),
        }
    }

    /// Decodes sample (or segment) `id` of property `p`.
    pub fn decode(&self, p: &Property, id: u32) -> Option<Result<Pcm, SoundError>> {
        match self.field(p, keys::STREAM_FIELD) {
            Some(stream) => {
                let f = &self.files[*self.streams.get(&stream)?];
                f.stream_segment(f.stream(stream)?, id)
            }
            None => self.files[*self.samples.get(&id)?].bank_sample(id),
        }
    }

    /// Decodes every sample of the property named `name`: the property
    /// and the samples found (missing samples are left out).
    pub fn decode_all(&self, name: &str) -> Option<(&Property, Vec<Pcm>)> {
        let p = self.property(hash(name))?;
        let pcm = p.samples.iter().filter_map(|(id, _)| self.decode(p, *id)?.ok()).collect();
        Some((p, pcm))
    }

    /// The foley of class `class` (hash of the ODF's `FoleyFXClass`) in
    /// group `group` (`terrain_foley`): the first member of the group of
    /// that class; else the class's last entry.
    pub fn foley(&self, class: u32, group: u32) -> Option<&Foley> {
        let by_name = |n: u32| self.foley.iter().find(|f| f.name == n && f.class == class);
        let members = self.groups.get(&group).map(Vec::as_slice).unwrap_or_default();
        members.iter().find_map(|m| by_name(*m)).or_else(|| self.foley.iter().rev().find(|f| f.class == class))
    }
}

/// A property entry: its name, fields and sample list.
fn property(top: &Entry) -> Option<Property> {
    let name = top.child_value(keys::NAME)?;
    let mut samples = Vec::new();
    fn collect(e: &[Entry], out: &mut Vec<(u32, f32)>) {
        for x in e {
            if (x.key == keys::SAMPLE || x.key == keys::SEGMENT)
                && let Some(v) = x.values.first()
            {
                out.push((*v, x.values.get(1).map_or(1.0, |w| f32::from_bits(*w))));
            }
            collect(&x.children, out);
        }
    }
    collect(&top.children, &mut samples);
    let fields = top
        .children
        .iter()
        .filter(|e| e.key != keys::SAMPLE && e.key != keys::SEGMENT)
        .map(|e| (e.key, e.values.clone()))
        .collect();
    Some(Property { kind: top.key, name, fields, samples })
}

fn foley_of(top: &Entry) -> Foley {
    let v = |k: &str| top.child_value(hash(k)).unwrap_or(0);
    Foley {
        name: v("Name"),
        class: v("Class"),
        walk_left: v("FootstepLeftWalk"),
        walk_right: v("FootstepRightWalk"),
        run_left: v("FootstepLeftRun"),
        run_right: v("FootstepRightRun"),
        stop: v("FootstepLeftStop"),
        jump: v("Jump"),
        land: v("Land"),
        roll: v("Roll"),
        squat: v("Squat"),
        body_fall: v("BodyFall"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sound::config::tests::{chunk, data};
    use crate::sound::file::tests::bank_file;

    fn scop(children: &[Vec<u8>]) -> Vec<u8> {
        chunk(b"SCOP", &children.concat())
    }

    /// A config: template `tmpl` (gain 0.7, MinDistance 5) and property
    /// `fire` inheriting it with two samples, plus foley.
    fn config_file() -> Vec<u8> {
        let f = |x: f32| x.to_bits();
        let snd = chunk(
            b"snd_",
            &[
                chunk(b"NAME", &1u32.to_le_bytes()),
                data(keys::SOUND_PROPERTIES, &[]),
                scop(&[
                    data(keys::NAME, &[hash("tmpl")]),
                    data(keys::GAIN, &[f(0.7)]),
                    data(keys::MIN_DISTANCE, &[f(5.0)]),
                    data(keys::MODE_3D, &[f(1.0)]),
                ]),
                data(keys::SOUND_PROPERTIES, &[]),
                scop(&[
                    data(keys::NAME, &[hash("fire")]),
                    data(keys::INHERIT, &[hash("tmpl")]),
                    data(keys::PITCH_DEV, &[f(0.05)]),
                    data(hash("SampleList"), &[]),
                    scop(&[data(keys::SAMPLE, &[0xaa, f(0.5)]), data(keys::SAMPLE, &[0xcc, f(0.5)])]),
                ]),
            ]
            .concat(),
        );
        let ffx = chunk(
            b"ffx_",
            &[
                chunk(b"NAME", &2u32.to_le_bytes()),
                data(keys::FOLEY_FX_SOLDIER, &[]),
                scop(&[
                    data(keys::NAME, &[0x10]),
                    data(keys::CLASS, &[hash("imp_inf_trooper")]),
                    data(hash("FootstepLeftRun"), &[hash("fire")]),
                ]),
                data(keys::FOLEY_FX_GROUP, &[]),
                scop(&[data(keys::NAME, &[hash("terrain_foley")]), data(keys::FOLEY_FX, &[0x10])]),
            ]
            .concat(),
        );
        chunk(b"ucfb", &[snd, ffx].concat())
    }

    #[test]
    fn properties_inherit_and_decode_their_samples() {
        let lib = SoundLibrary::new(vec![
            SoundFile::read(Box::new(config_file()), None).unwrap(),
            SoundFile::read(Box::new(bank_file()), None).unwrap(),
        ]);
        assert_eq!(lib.len(), 2);
        let p = lib.property(hash("fire")).unwrap();
        let params = lib.params(p);
        assert_eq!((params.gain, params.min_distance, params.pitch_dev), (0.7, 5.0, 0.05));
        assert!(params.mode_3d && !params.looping && params.stream.is_none());
        assert_eq!(params.max_distance, SoundParams::default().max_distance);
        let (_, pcm) = lib.decode_all("fire").unwrap();
        assert_eq!(pcm.len(), 2);
        assert_eq!(pcm[0].samples, [1, 2, 3, 4]);
        assert_eq!(pcm[1].rate, 11025);
        let foley = lib.foley(hash("imp_inf_trooper"), hash("terrain_foley")).unwrap();
        assert_eq!(foley.run_left, hash("fire"));
        assert!(lib.foley(hash("all_inf_soldier"), hash("terrain_foley")).is_none());
        assert!(lib.decode_all("missing").is_none());
    }
}
