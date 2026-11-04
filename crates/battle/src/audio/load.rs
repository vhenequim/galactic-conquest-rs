//! Loading the game's sounds for a match, on a thread: the sound table
//! resolved for the match's classes, every property decoded once into
//! WAV bytes (with a dull, low-passed copy of the positional ones), the
//! ambient loop and the first piece of music.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use swbf_assets::sound::{Pcm, SoundLibrary, SoundParams, hash};

use super::table::{SoundTable, UnitSounds, fill, sample_id, sound_level};
use super::{CalloutKind, SoundKind};

/// Slot of the sounds that belong to no side.
pub const ANY: u8 = u8::MAX;

/// Where a bolt hit, for its impact sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Surface {
    Any,
    Ground,
    Wall,
}

/// A set of clips: a sound kind of one faction slot ([`ANY`] for shared
/// ones), a callout, or an impact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SetKey {
    Kind(SoundKind, u8),
    Callout(CalloutKind, u8),
    Impact(Surface),
}

/// How a set plays: the property's parameters, the table's pitch and
/// gain folded in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipParams {
    pub gain: f32,
    pub gain_dev: f32,
    pub pitch: f32,
    pub pitch_dev: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    pub roll_off: f32,
    pub probability: f32,
    pub positional: bool,
}

impl ClipParams {
    pub fn of(p: &SoundParams) -> ClipParams {
        ClipParams {
            gain: p.gain,
            gain_dev: p.gain_dev,
            pitch: p.pitch,
            pitch_dev: p.pitch_dev,
            min_distance: p.min_distance,
            max_distance: p.max_distance.max(p.min_distance + 0.1),
            roll_off: p.roll_off,
            probability: p.probability,
            positional: p.mode_3d,
        }
    }
}

/// One decoded clip as WAV bytes, and its dull copy.
pub struct LoadedClip {
    pub near: Vec<u8>,
    pub far: Option<Vec<u8>>,
    pub seconds: f32,
}

pub struct LoadedSet {
    pub params: ClipParams,
    pub clips: Vec<LoadedClip>,
}

/// Decodes the music on request, on a thread of its own.
pub struct MusicSource {
    pub lib: Arc<SoundLibrary>,
    /// Property hash per [`super::music::Mood`] (start, middle, end,
    /// victory, defeat), `None` where the install has none.
    pub moods: [Option<u32>; 5],
    /// Tickets shares at which the middle and the end music begin.
    pub middle_below: f32,
    pub end_below: f32,
}

impl MusicSource {
    /// Segment `index` (cycled, skipping missing ones) of mood `mood`, as
    /// WAV bytes with the property's gain.
    pub fn segment(&self, mood: usize, index: usize) -> Option<(Vec<u8>, f32, usize)> {
        let p = self.lib.property(self.moods.get(mood).copied().flatten()?)?;
        let n = p.samples.len();
        let gain = self.lib.params(p).gain;
        for k in 0..n {
            let i = (index + k) % n;
            if let Some(Ok(pcm)) = self.lib.decode(p, p.samples[i].0) {
                return Some((pcm.to_wav(), gain, i));
            }
        }
        None
    }
}

/// Everything a match needs.
#[derive(Clone)]
pub struct LoadRequest {
    pub lvl_dir: PathBuf,
    pub mission: String,
    /// Every class of the match, in `Match::classes` order.
    pub classes: Vec<String>,
    /// The class of team one and team two.
    pub team_classes: [String; 2],
    /// The team slot (0 or 1) the player listens as.
    pub viewer: usize,
    pub table: SoundTable,
    pub dull_cutoff: f32,
}

/// The result.
pub struct LoadedSounds {
    pub sets: Vec<(SetKey, LoadedSet)>,
    /// Faction slot of each class (`Match::classes` order).
    pub class_slot: Vec<u8>,
    /// Faction slot of each team.
    pub team_slot: [u8; 2],
    /// Ambient loops: WAV bytes and gain.
    pub ambience: Vec<(Vec<u8>, f32)>,
    pub music: Option<MusicSource>,
    /// The first piece of the opening music: WAV bytes, gain, segment index.
    pub first_music: Option<(Vec<u8>, f32, usize)>,
    /// Properties the table names that the install lacks.
    pub missing: Vec<String>,
    pub sub_level: String,
    pub millis: f64,
}

impl LoadedSounds {
    pub fn clip_count(&self) -> usize {
        self.sets.iter().map(|(_, s)| s.clips.len()).sum()
    }
}

/// The distinct unit sound sets of `classes`, and each class's slot.
pub fn faction_slots(table: &SoundTable, classes: &[String]) -> (Vec<UnitSounds>, Vec<u8>) {
    let mut slots: Vec<UnitSounds> = Vec::new();
    let class_slot = classes
        .iter()
        .map(|c| {
            let u = table.unit(c);
            let i = slots.iter().position(|s| *s == u).unwrap_or_else(|| {
                slots.push(u);
                slots.len() - 1
            });
            i.min(usize::from(ANY) - 1) as u8
        })
        .collect();
    (slots, class_slot)
}

/// A decoded sample: WAV bytes, the dull copy, seconds.
type Decoded = (Vec<u8>, Option<Vec<u8>>, f32);

struct Loader<'a> {
    lib: &'a SoundLibrary,
    cutoff: f32,
    missing: Vec<String>,
    /// Decoded WAVs by property and sample id.
    cache: HashMap<(u32, u32), Option<Decoded>>,
}

impl Loader<'_> {
    /// The clips of property `name` (only the sample ids in `only`, when
    /// given), with its parameters.
    fn set(&mut self, name: &str, only: Option<&[u32]>) -> Option<LoadedSet> {
        self.set_by_hash(hash(name), name, only)
    }

    fn set_by_hash(&mut self, h: u32, name: &str, only: Option<&[u32]>) -> Option<LoadedSet> {
        let Some(p) = self.lib.property(h) else {
            self.missing.push(name.to_string());
            return None;
        };
        let params = ClipParams::of(&self.lib.params(p));
        let mut clips = Vec::new();
        for (id, _) in &p.samples {
            if only.is_some_and(|o| !o.contains(id)) {
                continue;
            }
            let lib = self.lib;
            let cutoff = self.cutoff;
            let entry = self.cache.entry((h, *id)).or_insert_with(|| {
                let pcm: Pcm = lib.decode(p, *id)?.ok()?;
                let far = params.positional.then(|| pcm.low_passed(cutoff, 1.0).to_wav());
                Some((pcm.to_wav(), far, pcm.seconds()))
            });
            if let Some((near, far, seconds)) = entry {
                clips.push(LoadedClip { near: near.clone(), far: far.clone(), seconds: *seconds });
            }
        }
        if clips.is_empty() {
            self.missing.push(name.to_string());
            return None;
        }
        Some(LoadedSet { params, clips })
    }

    /// Several properties as one set: the first one's parameters.
    fn merged(&mut self, names: &[String]) -> Option<LoadedSet> {
        let mut out: Option<LoadedSet> = None;
        for n in names {
            if let Some(s) = self.set(n, None) {
                match &mut out {
                    None => out = Some(s),
                    Some(o) => o.clips.extend(s.clips),
                }
            }
        }
        out
    }
}

/// Loads every sound of the request. `Err` when the install's sound
/// files cannot be read at all.
pub fn load(req: &LoadRequest) -> Result<LoadedSounds, String> {
    let start = Instant::now();
    let (world, sub) = sound_level(&req.mission).ok_or_else(|| format!("no sound level for {}", req.mission))?;
    let lib = Arc::new(SoundLibrary::open_world(&req.lvl_dir, &world, &sub).map_err(|e| format!("sounds: {e}"))?);
    let t = &req.table;
    let (slots, class_slot) = faction_slots(t, &req.classes);
    let team_slot = req.team_classes.clone().map(|c| {
        let u = t.unit(&c);
        slots.iter().position(|s| *s == u).map_or(ANY, |i| i as u8)
    });
    let mut l = Loader { lib: &lib, cutoff: req.dull_cutoff, missing: Vec::new(), cache: HashMap::new() };
    let mut sets = Vec::new();
    let mut fires: Vec<(u8, String)> = Vec::new();
    for (i, u) in slots.iter().enumerate() {
        let slot = i as u8;
        if let Some(fire) = &u.fire
            && let Some(mut s) = l.set(fire, None)
        {
            s.params.pitch *= u.fire_pitch.unwrap_or(1.0);
            s.params.gain *= u.fire_gain.unwrap_or(1.0);
            fires.push((slot, fire.clone()));
            sets.push((SetKey::Kind(SoundKind::Blaster, slot), s));
        }
        for (kind, name) in [(SoundKind::Hurt, &u.hurt), (SoundKind::Death, &u.death)] {
            if let Some(name) = name
                && let Some(s) = l.set(name, None)
            {
                sets.push((SetKey::Kind(kind, slot), s));
            }
        }
        if let Some(foley) = &u.foley {
            match lib.foley(hash(foley), hash("terrain_foley")).copied() {
                Some(f) => {
                    for (kind, props) in [
                        (SoundKind::Footstep, vec![f.run_left, f.run_right]),
                        (SoundKind::Walk, vec![f.walk_left, f.walk_right]),
                        (SoundKind::Land, vec![f.land]),
                    ] {
                        let mut set: Option<LoadedSet> = None;
                        for p in props {
                            if let Some(s) = l.set_by_hash(p, &format!("{foley} #{p:08x}"), None) {
                                match &mut set {
                                    None => set = Some(s),
                                    Some(o) => o.clips.extend(s.clips),
                                }
                            }
                        }
                        if let Some(s) = set {
                            sets.push((SetKey::Kind(kind, slot), s));
                        }
                    }
                }
                None => l.missing.push(format!("foley {foley}")),
            }
        }
        let voice = u.voice.clone().unwrap_or_default();
        for k in CalloutKind::ALL {
            if let Some(s) = l.merged(&t.callout(&voice, k)) {
                sets.push((SetKey::Callout(k, slot), s));
            }
        }
    }
    // Both teams firing one sample: the enemy's (of the viewer) plays lower.
    let fire_of = |slot: u8| fires.iter().find(|(s, _)| *s == slot).map(|(_, f)| f.clone());
    let enemy = team_slot[1 - req.viewer.min(1)];
    if team_slot[0] != team_slot[1]
        && fire_of(team_slot[0]).is_some()
        && fire_of(team_slot[0]) == fire_of(team_slot[1])
        && let Some((_, s)) = sets.iter_mut().find(|(k, _)| *k == SetKey::Kind(SoundKind::Blaster, enemy))
    {
        s.params.pitch *= t.same_fire_enemy_pitch;
    }
    // The announcer of each team.
    let a = &t.announcer;
    for slot in team_slot.into_iter().filter(|s| *s != ANY) {
        let voice = slots[usize::from(slot)].voice.clone().unwrap_or_default();
        for (kind, name) in [
            (SoundKind::AnnounceCaptured, &a.captured),
            (SoundKind::AnnounceLost, &a.lost),
            (SoundKind::AnnounceEnemyCaptured, &a.enemy_captured),
            (SoundKind::AnnounceUsBleeding, &a.us_bleeding),
            (SoundKind::AnnounceEnemyBleeding, &a.enemy_bleeding),
            (SoundKind::AnnounceDefeatNear, &a.defeat_near),
            (SoundKind::AnnounceVictoryNear, &a.victory_near),
        ] {
            if let Some(name) = name
                && !sets.iter().any(|(k, _)| *k == SetKey::Kind(kind, slot))
                && let Some(s) = l.set(&fill(name, &voice, &world), None)
            {
                sets.push((SetKey::Kind(kind, slot), s));
            }
        }
    }
    let e = &t.effects;
    for (kind, name) in [
        (SoundKind::Whiz, &e.whiz),
        (SoundKind::Reload, &e.reload),
        (SoundKind::DryFire, &e.dry_fire),
        (SoundKind::Captured, &e.captured),
        (SoundKind::Lost, &e.lost),
        (SoundKind::Neutralized, &e.neutralized),
        (SoundKind::Alarm, &e.alarm),
    ] {
        if let Some(name) = name
            && let Some(s) = l.set(name, None)
        {
            sets.push((SetKey::Kind(kind, ANY), s));
        }
    }
    if let Some(impact) = &e.impact {
        for (surface, ids) in
            [(Surface::Any, &Vec::new()), (Surface::Ground, &t.impact_ground), (Surface::Wall, &t.impact_wall)]
        {
            let ids: Vec<u32> = ids.iter().filter_map(|h| sample_id(h)).collect();
            if surface != Surface::Any && ids.is_empty() {
                continue;
            }
            let only = (surface != Surface::Any).then_some(ids.as_slice());
            if let Some(s) = l.set(impact, only) {
                sets.push((SetKey::Impact(surface), s));
            }
        }
    }
    let mut ambience = Vec::new();
    for name in &t.ambience {
        if let Some(p) = lib.property(hash(name)) {
            let gain = lib.params(p).gain;
            if let Some(Ok(pcm)) = p.samples.first().and_then(|(id, _)| lib.decode(p, *id)) {
                ambience.push((pcm.fold_to_stereo(0.7).to_wav(), gain));
                continue;
            }
        }
        l.missing.push(name.clone());
    }
    let viewer_voice =
        slots.get(usize::from(team_slot[req.viewer.min(1)])).and_then(|u| u.voice.clone()).unwrap_or_default();
    let m = &t.music;
    let moods = [&m.start, &m.middle, &m.end, &m.victory, &m.defeat].map(|n| {
        let h = hash(&fill(n.as_deref()?, &viewer_voice, &world));
        lib.property(h).map(|_| h)
    });
    let missing = l.missing;
    let music = MusicSource { lib: lib.clone(), moods, middle_below: m.middle_below, end_below: m.end_below };
    let first_music = music.segment(0, 0);
    Ok(LoadedSounds {
        sets,
        class_slot,
        team_slot,
        ambience,
        music: Some(music),
        first_music,
        missing,
        sub_level: sub,
        millis: start.elapsed().as_secs_f64() * 1000.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::table::SHIPPED;

    #[test]
    fn classes_share_slots_by_their_sounds() {
        let t = SoundTable::from_ron(SHIPPED).unwrap();
        let classes: Vec<String> =
            ["rep_inf_ep3_rifleman", "cis_inf_marine", "cis_inf_rifleman", "cis_inf_sniper", "rep_inf_ep3_sniper"]
                .map(String::from)
                .to_vec();
        let (slots, of) = faction_slots(&t, &classes);
        // Clones share one set; the B1s share one; the B2 has its own.
        assert_eq!(slots.len(), 3);
        assert_eq!(of, [0, 1, 2, 1, 0]);
    }

    /// Loads the Clone Wars and Galactic Civil War sets from the install
    /// (skipped without one).
    #[test]
    fn both_eras_load_from_the_install() {
        let Some(root) = swbf_assets::install::find() else {
            eprintln!("no Battlefront II install found; skipping");
            return;
        };
        let table = SoundTable::from_ron(SHIPPED).unwrap();
        for (mission, a, b) in [
            ("tat2g_con", "imp_inf_rifleman", "all_inf_rifleman"),
            ("tat2c_con", "rep_inf_ep3_rifleman", "cis_inf_marine"),
        ] {
            let req = LoadRequest {
                lvl_dir: swbf_assets::install::lvl_dir(&root),
                mission: mission.into(),
                classes: vec![a.into(), b.into()],
                team_classes: [a.into(), b.into()],
                viewer: 0,
                table: table.clone(),
                dull_cutoff: 1500.0,
            };
            let s = load(&req).expect("loads");
            eprintln!(
                "{mission}: {} sets, {} clips in {:.0} ms; missing {:?}",
                s.sets.len(),
                s.clip_count(),
                s.millis,
                s.missing
            );
            let has = |k: SetKey| s.sets.iter().any(|(x, _)| *x == k);
            for slot in [0, 1] {
                for kind in
                    [SoundKind::Blaster, SoundKind::Hurt, SoundKind::Death, SoundKind::Footstep, SoundKind::Land]
                {
                    assert!(has(SetKey::Kind(kind, slot)), "{mission} {kind:?} {slot}");
                }
                assert!(has(SetKey::Callout(CalloutKind::Contact, slot)), "{mission} contact {slot}");
                assert!(has(SetKey::Kind(SoundKind::AnnounceCaptured, slot)), "{mission} announcer {slot}");
            }
            for kind in [SoundKind::Whiz, SoundKind::Reload, SoundKind::DryFire, SoundKind::Captured, SoundKind::Lost] {
                assert!(has(SetKey::Kind(kind, ANY)), "{mission} {kind:?}");
            }
            assert!(has(SetKey::Impact(Surface::Any)) && has(SetKey::Impact(Surface::Ground)));
            assert_eq!(s.ambience.len(), 1);
            assert!(s.first_music.is_some(), "{mission} music");
            assert!(s.missing.is_empty(), "{mission}: {:?}", s.missing);
        }
    }
}
