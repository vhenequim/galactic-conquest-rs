//! Names of animations and bones, which the munged data stores only as
//! [`zero_crc`] hashes.
//!
//! Clip names follow one grammar (recovered by hashing candidates against
//! every clip in the retail data, see `docs/formats/anim.md`):
//!
//! ```text
//! <family>[_<weapon>][_<posture>][_<action>][_<part>]
//!   family   human (third person soldiers), humanfp (first person arms),
//!            humanlz (riders), or a unit's own bank (bdroid, gam, ...)
//!   weapon   rifle pistol bazooka tool melee grenade sabre doublesabre
//!   posture  stand crouch standalert crouchalert sprint jump fall landsoft
//!            landhard diveforward jetpack thrown ...
//!   action   idle_emote runforward walkbackward turnleft shoot reload
//!            death_forward hitfront getupback attack1a block_left1 ...
//!   part     full upper lower (which half of the body the clip drives)
//! ```
//!
//! e.g. `human_rifle_stand_runforward`, `human_rifle_crouch_reload_full`,
//! `humanfp_rifle_shoot`. [`NameTable::standard`] hashes every name the
//! grammar can build; [`ClipName::parse`] splits a name back into its parts.

use std::collections::HashMap;

/// The engine's name hash (bones and animation clips): CRC-32 with the
/// polynomial 0x04C11DB7 fed most significant bit first, initial value and
/// final XOR `0xFFFFFFFF`, over the name with ASCII uppercase lowered.
/// Not the same as [`ucfb::fnv1a`], which other chunks use.
pub fn zero_crc(name: &str) -> u32 {
    zero_crc_feed(0xffff_ffff, name.as_bytes()) ^ 0xffff_ffff
}

const fn crc_table() -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = (i as u32) << 24;
        let mut k = 0;
        while k < 8 {
            c = if c & 0x8000_0000 != 0 { (c << 1) ^ 0x04C1_1DB7 } else { c << 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

static CRC_TABLE: [u32; 256] = crc_table();

/// Continue a [`zero_crc`] over more bytes (state before the final XOR).
fn zero_crc_feed(mut state: u32, bytes: &[u8]) -> u32 {
    for &b in bytes {
        let b = b.to_ascii_lowercase();
        state = (state << 8) ^ CRC_TABLE[usize::from((state >> 24) as u8 ^ b)];
    }
    state
}

/// Name families of the soldier banks (`human_0`..`human_4` all use `human`).
pub const FAMILIES: &[&str] = &["human", "humanfp", "humanlz"];

/// Weapon classes, as the soldier animation sets name them.
pub const WEAPONS: &[&str] = &["rifle", "pistol", "bazooka", "tool", "melee", "grenade", "sabre", "doublesabre"];

/// Postures (the soldier state a clip belongs to).
pub const POSTURES: &[&str] = &[
    "stand",
    "crouch",
    "prone",
    "standalert",
    "crouchalert",
    "pronealert",
    "sprint",
    "jump",
    "fall",
    "landsoft",
    "landhard",
    "diveforward",
    "jetpack",
    "thrown",
    "choking",
    "roll",
    "jet",
];

/// Actions within a posture. Multi-word actions are single entries.
pub const ACTIONS: &[&str] = &[
    "idle",
    "idle_emote",
    "idle_checkweapon",
    "idle_lookaround",
    "idle_takeknee",
    "walkforward",
    "walkbackward",
    "walkleft",
    "walkright",
    "runforward",
    "runbackward",
    "runleft",
    "runright",
    "turnleft",
    "turnright",
    "shoot",
    "shoot2",
    "shoot_secondary",
    "shoot_secondary2",
    "reload",
    "charge",
    "repair",
    "hover",
    "flail",
    "run",
    "jump",
    "jump_land",
    "land",
    "handsdown",
    "forward",
    "backward",
    "left",
    "right",
    "death_forward",
    "death_backward",
    "death_left",
    "death_right",
    "deadhero",
    "getupback",
    "getupfront",
    "hitfront",
    "hitback",
    "hitleft",
    "hitright",
    "attack1a",
    "attack1b",
    "attack1c",
    "attack2a",
    "attack2b",
    "attack2c",
    "attack3a",
    "attack3b",
    "attack3c",
    "attack1a_end",
    "attack1b_end",
    "attack1c_end",
    "attack2a_end",
    "attack2b_end",
    "attack2c_end",
    "attack3a_end",
    "attack3b_end",
    "attack3c_end",
    "block_front1",
    "block_front2",
    "block_left1",
    "block_left2",
    "block_right1",
    "block_right2",
    "block_rear1",
    "block_rear2",
    "bouncebacksoft",
    "bouncefrontsoft",
    "flyingback",
    "flyingfront",
    "flyingleft",
    "flyingright",
    "landbacksoft",
    "landfrontsoft",
    "restbacksoft",
    "restfrontsoft",
    "tumbleback",
    "tumblefront",
];

/// Body parts a clip may be restricted to.
pub const PARTS: &[&str] = &["full", "upper", "lower"];

/// A clip name split into its grammar parts. Fields are empty when absent.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClipName {
    pub family: String,
    pub weapon: String,
    pub posture: String,
    pub action: String,
    pub part: String,
}

impl ClipName {
    /// Split a name built by the grammar. The family is everything before
    /// the first known weapon or posture word; returns `None` when nothing
    /// after the family is recognized.
    pub fn parse(name: &str) -> Option<Self> {
        let lower = name.to_ascii_lowercase();
        let words: Vec<&str> = lower.split('_').collect();
        let is_weapon = |w: &str| WEAPONS.contains(&w);
        let is_posture = |w: &str| POSTURES.contains(&w);
        let start = (1..words.len()).find(|&i| is_weapon(words[i]) || is_posture(words[i]))?;
        let mut out = ClipName { family: words[..start].join("_"), ..Default::default() };
        let mut rest = &words[start..];
        if let Some((w, r)) = rest.split_first()
            && is_weapon(w)
        {
            out.weapon = (*w).to_owned();
            rest = r;
        }
        if let Some((w, r)) = rest.split_first()
            && is_posture(w)
        {
            out.posture = (*w).to_owned();
            rest = r;
        }
        if let Some((w, r)) = rest.split_last()
            && PARTS.contains(w)
        {
            out.part = (*w).to_owned();
            rest = r;
        }
        out.action = rest.join("_");
        Some(out)
    }
}

/// Hash to name lookup for clips and bones.
#[derive(Debug, Clone, Default)]
pub struct NameTable {
    names: HashMap<u32, String>,
}

impl NameTable {
    /// Every clip name the grammar builds for the soldier families plus
    /// `extra_families` (bank names such as `bdroid` or `gam`), and the
    /// standard soldier bone names.
    pub fn standard(extra_families: &[&str]) -> Self {
        let mut t = NameTable::default();
        let mut families: Vec<&str> = FAMILIES.to_vec();
        families.extend(extra_families.iter().copied().filter(|f| !FAMILIES.contains(f)));
        for family in families {
            t.add_grammar(family);
        }
        for bone in BONES {
            t.insert(bone);
        }
        t
    }

    /// Add one name.
    pub fn insert(&mut self, name: &str) {
        self.names.entry(zero_crc(name)).or_insert_with(|| name.to_owned());
    }

    /// The name with this hash, if known.
    pub fn get(&self, hash: u32) -> Option<&str> {
        self.names.get(&hash).map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Hash every `family[_weapon][_posture][_action][_part]` combination.
    /// Hashing is incremental (CRC state is carried word to word), so the
    /// ~200k names per family cost a few milliseconds.
    fn add_grammar(&mut self, family: &str) {
        let opt = |list: &'static [&'static str]| std::iter::once("").chain(list.iter().copied());
        let s0 = zero_crc_feed(0xffff_ffff, family.as_bytes());
        for weapon in opt(WEAPONS) {
            let s1 = append(s0, weapon);
            for posture in opt(POSTURES) {
                let s2 = append(s1, posture);
                for action in opt(ACTIONS) {
                    let s3 = append(s2, action);
                    for part in opt(PARTS) {
                        let hash = append(s3, part) ^ 0xffff_ffff;
                        if let std::collections::hash_map::Entry::Vacant(e) = self.names.entry(hash) {
                            let words = [family, weapon, posture, action, part];
                            e.insert(words.iter().filter(|w| !w.is_empty()).copied().collect::<Vec<_>>().join("_"));
                        }
                    }
                }
            }
        }
    }
}

/// `state` fed with `_word`, or unchanged for an empty word.
fn append(state: u32, word: &str) -> u32 {
    if word.is_empty() { state } else { zero_crc_feed(zero_crc_feed(state, b"_"), word.as_bytes()) }
}

/// Bone names of the soldier skeleton (`zaf_` `human_0`) and its first
/// person (`humanfp`) and rider (`humanlz`) variants, each confirmed against
/// a retail joint hash. Six `human_0` joints (three extra children of
/// `DummyRoot`, one under each hand and one under the head) are unnamed.
pub const BONES: &[&str] = &[
    "DummyRoot",
    "bone_root",
    "bone_pelvis",
    "bone_a_spine",
    "bone_b_spine",
    "bone_ribcage",
    "bone_neck",
    "bone_head",
    "bone_l_clavicle",
    "bone_l_upperarm",
    "bone_l_forearm",
    "bone_l_hand",
    "bone_r_clavicle",
    "bone_r_upperarm",
    "bone_r_forearm",
    "bone_r_hand",
    "bone_l_thigh",
    "bone_l_calf",
    "bone_l_foot",
    "bone_l_toe",
    "bone_r_thigh",
    "bone_r_calf",
    "bone_r_foot",
    "bone_r_toe",
    "hp_weapons",
    "hp_active",
    "hp_camera",
    "bone_shoulders",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_matches_retail_hashes() {
        // Hashes read from the retail human_0 skeleton.
        assert_eq!(zero_crc("bone_root"), 0x16e2_7226);
        assert_eq!(zero_crc("DummyRoot"), 0x4446_e9b8);
        assert_eq!(zero_crc("dummyroot"), 0x4446_e9b8);
        assert_eq!(zero_crc("bone_pelvis"), 0xe6e4_7876);
        // A retail clip hash (human_0).
        assert_eq!(zero_crc("human_rifle_stand_runforward"), 0x0f0f_4e11);
    }

    #[test]
    fn grammar_names_resolve() {
        let t = NameTable::standard(&[]);
        assert_eq!(t.get(0x0f0f_4e11), Some("human_rifle_stand_runforward"));
        assert_eq!(t.get(zero_crc("human_rifle_crouch_reload_full")), Some("human_rifle_crouch_reload_full"));
        assert_eq!(t.get(zero_crc("humanfp_rifle_shoot")), Some("humanfp_rifle_shoot"));
        assert_eq!(t.get(zero_crc("bone_l_calf")), Some("bone_l_calf"));
    }

    #[test]
    fn parses_names() {
        let n = ClipName::parse("human_rifle_stand_idle_emote_full").unwrap();
        assert_eq!((n.family.as_str(), n.weapon.as_str()), ("human", "rifle"));
        assert_eq!((n.posture.as_str(), n.action.as_str(), n.part.as_str()), ("stand", "idle_emote", "full"));
        let n = ClipName::parse("human_bazooka_sprint").unwrap();
        assert_eq!((n.posture.as_str(), n.action.as_str()), ("sprint", ""));
        let n = ClipName::parse("humanfp_tool_jump_land").unwrap();
        assert_eq!((n.family.as_str(), n.posture.as_str(), n.action.as_str()), ("humanfp", "jump", "land"));
        assert!(ClipName::parse("door_open").is_none());
    }
}
