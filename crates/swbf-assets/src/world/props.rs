//! Names for the property keys world chunks store only as FNV-1a hashes.
//!
//! The munger keeps no key strings, so names come from a list of candidates
//! (ODF and editor property names) matched by hash. A hash with no name here
//! is still kept and printed in hex.

use std::collections::HashMap;
use std::sync::OnceLock;

/// Candidate key names. Only names whose hash was seen in retail world,
/// path or class data are listed.
pub const KNOWN: &[&str] = &[
    // Instance properties.
    "Team",
    "Layer",
    "Label",
    "Name",
    "SpawnPath",
    "CaptureRegion",
    "ControlRegion",
    "ControlZone",
    "AllyPath",
    "AllyCount",
    "Radius",
    "HUDIndex",
    "HUDIndexDisplay",
    "Value_ATK_Alliance",
    "Value_ATK_CIS",
    "Value_ATK_Empire",
    "Value_ATK_Republic",
    "Value_ATK_Locals",
    "Value_DEF_Alliance",
    "Value_DEF_CIS",
    "Value_DEF_Empire",
    "Value_DEF_Republic",
    "Value_DEF_Locals",
    "VO_All_AllCapture",
    "VO_Imp_ImpLost",
    "SpawnCount",
    "SpawnTime",
    "ExpireTimeEnemy",
    "ExpireTimeField",
    "DecayTime",
    "ClassImpATK",
    "ClassCISDEF",
    "GeometryName",
    // Hint node properties.
    "Mode",
    "PrimaryStance",
    "SecondaryStance",
    // Path properties.
    "Root",
    "direction",
];

fn table() -> &'static HashMap<u32, &'static str> {
    static T: OnceLock<HashMap<u32, &'static str>> = OnceLock::new();
    T.get_or_init(|| KNOWN.iter().map(|&n| (ucfb::fnv1a(n), n)).collect())
}

/// The known name of a key hash.
pub fn name(hash: u32) -> Option<&'static str> {
    table().get(&hash).copied()
}

/// The name of a key hash, or the hash in hex.
pub fn display(hash: u32) -> String {
    name(hash).map_or_else(|| format!("{hash:#010x}"), str::to_owned)
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_match_retail_hashes() {
        // Hashes as stored in tat2.lvl.
        assert_eq!(super::name(0xa2fd_7d0c), Some("Team"));
        assert_eq!(super::name(0xc6c1_61f9), Some("CaptureRegion"));
        assert_eq!(super::name(0xdde0_b14f), Some("SpawnPath"));
        assert_eq!(super::name(0x1234_5678), None);
    }
}
