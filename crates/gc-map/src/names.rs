//! English display names for ids the rules use.
//!
//! Presentation only: the game logic never reads these. The original takes
//! its names from the localization keys `planetname.<id>` and the side names
//! in `core.lvl` (M5 will read them from there); until then the map uses the
//! same small hard-coded English table as the terminal client. An id missing
//! here is shown as the bare id.

/// The planet's English name, `None` for deep-space nodes and unknown ids.
pub fn planet_name(id: &str) -> Option<&'static str> {
    Some(match id {
        "cor" => "Coruscant",
        "dag" => "Dagobah",
        "end" => "Endor",
        "fel" => "Felucia",
        "geo" => "Geonosis",
        "hot" => "Hoth",
        "kam" => "Kamino",
        "kas" => "Kashyyyk",
        "mus" => "Mustafar",
        "myg" => "Mygeeto",
        "nab" => "Naboo",
        "pol" => "Polis Massa",
        "tat" => "Tatooine",
        "uta" => "Utapau",
        "yav" => "Yavin 4",
        "kam_star" => "Kamino system",
        _ => return None,
    })
}

/// The planet's name, or the bare id for deep-space nodes (`star12`).
pub fn node_name(id: &str) -> String {
    planet_name(id).map_or_else(|| id.to_string(), str::to_string)
}

/// `Tatooine (tat)` for a named node, the bare id (`star12`) otherwise.
pub fn node_label(id: &str) -> String {
    match planet_name(id) {
        Some(name) => format!("{name} ({id})"),
        None => id.to_string(),
    }
}

/// The side's English name from its team code (`rep`, `cis`, `all`, `imp`).
pub fn team_name(code: &str) -> &str {
    match code {
        "rep" => "Republic",
        "cis" => "CIS",
        "all" => "Rebel Alliance",
        "imp" => "Empire",
        other => other,
    }
}

/// The era's English name (`cw`, `gcw`).
pub fn era_name(id: &str) -> &str {
    match id {
        "cw" => "Clone Wars",
        "gcw" => "Galactic Civil War",
        other => other,
    }
}

/// A one-line description of a scenario id for menus and headers.
pub fn scenario_label(id: &str) -> String {
    match id {
        "rep" => "Republic campaign (rep)".into(),
        "cis" => "CIS campaign (cis)".into(),
        "all" => "Rebel campaign (all)".into(),
        "imp" => "Imperial campaign (imp)".into(),
        "cw" => "Clone Wars hot seat (cw)".into(),
        "gcw" => "Galactic Civil War hot seat (gcw)".into(),
        "custom" => "Custom game".into(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(node_label("tat"), "Tatooine (tat)");
        assert_eq!(node_label("star12"), "star12");
        assert_eq!(node_name("pol"), "Polis Massa");
        assert_eq!(team_name("imp"), "Empire");
        assert_eq!(era_name("gcw"), "Galactic Civil War");
    }
}
