//! The sound table (`assets/sounds.ron`): which of the game's sound
//! properties each side or soldier class, each event and each callout
//! plays, and which install files hold them for a mission.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::CalloutKind;

/// One side's or class's sounds; a class entry's set fields win over its
/// side's.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnitSounds {
    /// The rifle's fire.
    pub fire: Option<String>,
    /// Played faster (higher) or slower (lower) than recorded.
    pub fire_pitch: Option<f32>,
    pub fire_gain: Option<f32>,
    /// Wound and death lines.
    pub hurt: Option<String>,
    pub death: Option<String>,
    /// The foley class (`FoleyFXClass`): footsteps and landings.
    pub foley: Option<String>,
    /// Voice prefix (`imp`): announcer, callouts and music.
    pub voice: Option<String>,
}

impl UnitSounds {
    /// `self` with `base`'s fields where `self` has none.
    fn over(&self, base: &UnitSounds) -> UnitSounds {
        UnitSounds {
            fire: self.fire.clone().or_else(|| base.fire.clone()),
            fire_pitch: self.fire_pitch.or(base.fire_pitch),
            fire_gain: self.fire_gain.or(base.fire_gain),
            hurt: self.hurt.clone().or_else(|| base.hurt.clone()),
            death: self.death.clone().or_else(|| base.death.clone()),
            foley: self.foley.clone().or_else(|| base.foley.clone()),
            voice: self.voice.clone().or_else(|| base.voice.clone()),
        }
    }
}

/// Sounds that belong to no side.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Effects {
    pub impact: Option<String>,
    pub whiz: Option<String>,
    pub reload: Option<String>,
    pub dry_fire: Option<String>,
    pub captured: Option<String>,
    pub lost: Option<String>,
    pub neutralized: Option<String>,
    /// Pitch of the neutralized stinger (it reuses the capture one).
    pub neutralized_pitch: Option<f32>,
    pub alarm: Option<String>,
}

/// A falloff that replaces a property's own: full to `min` metres, silent
/// from `max`, `roll_off` the exponent between.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Falloff {
    pub min: f32,
    pub max: f32,
    pub roll_off: f32,
}

/// The player's side's announcer lines.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Announcer {
    pub captured: Option<String>,
    pub lost: Option<String>,
    pub enemy_captured: Option<String>,
    pub us_bleeding: Option<String>,
    pub enemy_bleeding: Option<String>,
    pub defeat_near: Option<String>,
    pub victory_near: Option<String>,
}

/// The battle music of the player's side.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Music {
    pub start: Option<String>,
    pub middle: Option<String>,
    pub end: Option<String>,
    pub victory: Option<String>,
    pub defeat: Option<String>,
    pub middle_below: f32,
    pub end_below: f32,
}

impl Default for Music {
    fn default() -> Self {
        Music { start: None, middle: None, end: None, victory: None, defeat: None, middle_below: 0.8, end_below: 0.2 }
    }
}

/// The whole table.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SoundTable {
    pub units: BTreeMap<String, UnitSounds>,
    pub same_fire_enemy_pitch: f32,
    pub effects: Effects,
    /// Sample ids (hex) of the impact variants for the ground and walls.
    pub impact_ground: Vec<String>,
    pub impact_wall: Vec<String>,
    pub announcer: Announcer,
    /// Callout name (`contact`) to properties.
    pub callouts: BTreeMap<String, Vec<String>>,
    /// The callouts' falloff (`None`: the first line's property's). The
    /// stock squad-command lines carry at full volume to 64 m.
    pub callout_falloff: Option<Falloff>,
    /// Per voice prefix, callouts that replace the shared ones.
    pub voice_callouts: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    pub music: Music,
    pub ambience: Vec<String>,
}

/// The shipped table, built in: the app plays it when the file is missing.
pub const SHIPPED: &str = include_str!("../../assets/sounds.ron");

/// The shipped table's path, next to this crate's sources.
pub fn default_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("sounds.ron")
}

impl SoundTable {
    pub fn from_ron(text: &str) -> Result<SoundTable, String> {
        ron::from_str(text.strip_prefix('\u{feff}').unwrap_or(text)).map_err(|e| e.to_string())
    }

    /// The table at `path`, or the built-in one (with the reason) when it
    /// cannot be read.
    pub fn load_or_shipped(path: &Path) -> (SoundTable, Option<String>) {
        let read = std::fs::read_to_string(path)
            .map_err(|e| format!("{}: {e}", path.display()))
            .and_then(|t| SoundTable::from_ron(&t).map_err(|e| format!("{}: {e}", path.display())));
        match read {
            Ok(t) => (t, None),
            Err(e) => (SoundTable::from_ron(SHIPPED).unwrap_or_default(), Some(e)),
        }
    }

    /// The sounds of soldier class `class`: its own entry over its side's
    /// (the class name's first part), the side's voice prefix defaulting
    /// to the side.
    pub fn unit(&self, class: &str) -> UnitSounds {
        let class = class.to_ascii_lowercase();
        let side = class.split('_').next().unwrap_or("").to_string();
        let own = self.units.get(&class).cloned().unwrap_or_default();
        let base = self.units.get(&side).cloned().unwrap_or_default();
        let mut u = own.over(&base);
        u.voice.get_or_insert(side);
        u
    }

    /// The properties of a callout in voice `voice`.
    pub fn callout(&self, voice: &str, kind: CalloutKind) -> Vec<String> {
        let key = kind.key();
        let lines = self.voice_callouts.get(voice).and_then(|m| m.get(key)).or_else(|| self.callouts.get(key));
        lines.map(|l| l.iter().map(|n| fill(n, voice, "")).collect()).unwrap_or_default()
    }
}

/// `name` with `{v}` replaced by the voice prefix and `{world}` by the
/// map's sound file.
pub fn fill(name: &str, voice: &str, world: &str) -> String {
    name.replace("{v}", voice).replace("{world}", world)
}

/// The sound files of a mission: the world (`tat`) and the sub-level of
/// its era (`tat2g_con` -> `tat2gcw`, `tat2c_con` -> `tat2cw`). The era
/// is the letter after the map name: `g` the Galactic Civil War, `c` the
/// Clone Wars.
pub fn sound_level(mission: &str) -> Option<(String, String)> {
    let head = mission.split('_').next()?.to_ascii_lowercase();
    let (map, era) = head.split_at(head.len().checked_sub(1)?);
    let era = match era {
        "g" => "gcw",
        "c" => "cw",
        _ => return None,
    };
    let world: String = map.chars().take(3).collect();
    (world.len() == 3 && map.len() > 3).then(|| (world, format!("{map}{era}")))
}

/// A sample id written in hex.
pub fn sample_id(hex: &str) -> Option<u32> {
    u32::from_str_radix(hex.trim().trim_start_matches('#').trim_start_matches("0x"), 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_table_parses_and_covers_both_eras() {
        let t = SoundTable::from_ron(SHIPPED).expect("assets/sounds.ron parses");
        let file = std::fs::read_to_string(default_path()).unwrap();
        assert_eq!(SoundTable::from_ron(&file).unwrap(), t);
        for side in ["imp", "all", "rep", "cis"] {
            let u = t.unit(&format!("{side}_inf_rifleman_x"));
            assert!(u.fire.is_some() && u.hurt.is_some() && u.death.is_some() && u.foley.is_some(), "{side}");
            assert_eq!(u.voice.as_deref(), Some(side));
        }
        // Every faction's rifle is its own sound.
        let fires: Vec<_> = ["imp_inf_rifleman", "all_inf_rifleman", "rep_inf_ep3_rifleman", "cis_inf_marine"]
            .iter()
            .map(|c| t.unit(c).fire.unwrap())
            .collect();
        let mut unique = fires.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), fires.len());
        // The B2 overrides the side's rifle and foley, keeps its voice and death.
        let b2 = t.unit("cis_inf_rifleman");
        assert_eq!(b2.fire.as_deref(), Some("cis_weap_inf_wrist_blaster_fire"));
        assert_eq!(b2.foley.as_deref(), Some("cis_inf_sbdroid"));
        assert_eq!(b2.death.as_deref(), Some("droid_death"));
        assert!(b2.fire_pitch.unwrap() < 1.0);
        // A class of an unknown side: no sounds, its side as the voice.
        assert_eq!(t.unit("xyz_inf_a").fire, None);
        // Callouts: shared lines, and the droids' own.
        assert_eq!(t.callout("rep", CalloutKind::Grenade), ["rep1_inf_chatter_Grenade"]);
        assert_eq!(t.callout("cis", CalloutKind::Moving)[0], "cis_response_follow");
        for voice in ["imp", "all", "rep", "cis"] {
            for k in CalloutKind::ALL {
                assert!(!t.callout(voice, k).is_empty(), "{voice} {k:?}");
            }
            // Every callout the bots make has a line.
            for k in battle_sim::agents::CalloutKind::ALL {
                assert!(!t.callout(voice, k.into()).is_empty(), "{voice} {k:?}");
            }
        }
        assert!(t.callout_falloff.is_some_and(|f| f.min < f.max));
        assert_eq!(fill(t.music.start.as_deref().unwrap(), "rep", "tat"), "rep_tat_amb_start");
        assert!(t.impact_ground.iter().chain(&t.impact_wall).all(|h| sample_id(h).is_some()));
    }

    #[test]
    fn missions_name_their_sound_level() {
        assert_eq!(sound_level("tat2g_con"), Some(("tat".into(), "tat2gcw".into())));
        assert_eq!(sound_level("tat2c_con"), Some(("tat".into(), "tat2cw".into())));
        assert_eq!(sound_level("TAT3C_ctf"), Some(("tat".into(), "tat3cw".into())));
        assert_eq!(sound_level("test_arena"), None);
        assert_eq!(sound_level("g"), None);
        assert_eq!(sample_id("50e063d9"), Some(0x50e0_63d9));
    }

    #[test]
    fn a_missing_file_plays_the_shipped_table() {
        let (t, err) = SoundTable::load_or_shipped(Path::new("no/such/sounds.ron"));
        assert!(err.is_some());
        assert!(!t.units.is_empty());
    }
}
