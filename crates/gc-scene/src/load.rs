//! Building a [`GalaxyScene`] from the chunks of a level file.

use std::collections::{BTreeMap, HashMap, HashSet};

use swbf_assets::model;
use swbf_assets::texture;
use ucfb::Chunk;

use crate::world::{self, Instance};
use crate::{Animation, AnimationGroup, GalaxyScene, MARKER_CLASS, Node, Pose, Prop, SKY_DOME_CLASS, Texture, convert};

/// What a slot instance is attached to its base instance as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Fleet(u32),
    Camera,
}

/// The base instance and slot kind when `name` is `<base>_fleet<N>`,
/// `<base>_camera` or `<base>_camera_pos` and `<base>` is an instance.
fn slot_of<'a>(name: &'a str, names: &HashSet<String>) -> Option<(&'a str, Slot)> {
    let lower = name.to_ascii_lowercase();
    let known = |base: &str| names.contains(&base.to_ascii_lowercase());
    if let Some(i) = lower.rfind("_fleet")
        && let n = &lower[i + "_fleet".len()..]
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n) = n.parse::<u32>()
        && n >= 1
        && known(&name[..i])
    {
        return Some((&name[..i], Slot::Fleet(n)));
    }
    for suffix in ["_camera_pos", "_camera"] {
        if lower.ends_with(suffix) {
            let base = &name[..name.len() - suffix.len()];
            if known(base) {
                return Some((base, Slot::Camera));
            }
        }
    }
    None
}

/// Parsed assets of one level, borrowed from its bytes.
#[derive(Default)]
struct Assets<'a> {
    classes: Vec<world::EntityClass>,
    worlds: Vec<Chunk<'a>>,
    skies: Vec<Chunk<'a>>,
    modls: HashMap<String, Chunk<'a>>,
    skels: HashMap<String, Chunk<'a>>,
    /// LOD group name to its LOD0 model name.
    lods: HashMap<String, String>,
    texs: HashMap<String, Chunk<'a>>,
    warnings: Vec<String>,
}

fn collect(root: Chunk<'_>) -> Assets<'_> {
    let mut a = Assets::default();
    let errors = swbf_assets::for_each_asset(root, &mut |c, _| {
        let key = || swbf_assets::asset_name(c).map(|n| n.to_ascii_lowercase());
        match &c.id.0 {
            b"entc" => match world::parse_entity_class(c) {
                Ok(e) => a.classes.push(e),
                Err(e) => a.warnings.push(format!("entc at {:#x}: {e}", c.offset)),
            },
            b"wrld" => a.worlds.push(c),
            b"sky_" => a.skies.push(c),
            b"modl" => {
                if let Some(k) = key() {
                    a.modls.entry(k).or_insert(c);
                }
            }
            b"gmod" => match model::parse_lod_group(c) {
                Ok(g) => {
                    if let Some(l) = g.lods.iter().min_by_key(|l| l.level) {
                        a.lods.entry(g.name.to_ascii_lowercase()).or_insert_with(|| l.model.to_ascii_lowercase());
                    }
                }
                Err(e) => a.warnings.push(format!("gmod at {:#x}: {e}", c.offset)),
            },
            b"skel" => {
                // The skeleton is named after its model in INFO, not NAME.
                let info = c.child(b"INFO").map(|i| i.as_cstr_lossy().to_ascii_lowercase());
                if let Some(k) = info {
                    a.skels.entry(k).or_insert(c);
                }
            }
            b"tex_" => {
                if let Some(n) = swbf_assets::asset_name(c) {
                    a.texs.entry(texture::file_stem(&n)).or_insert(c);
                }
            }
            _ => {}
        }
    });
    a.warnings.extend(errors.iter().map(|e| e.to_string()));
    a
}

/// Load a level's galaxy scene. The error is a message; the caller adds the path.
pub fn load_level(bytes: &[u8]) -> std::result::Result<GalaxyScene, String> {
    let root = Chunk::root(bytes).map_err(|e| e.to_string())?;
    let mut assets = collect(root);
    let mut scene = GalaxyScene { warnings: std::mem::take(&mut assets.warnings), ..Default::default() };

    let wrld = match assets.worlds.as_slice() {
        [] => return Err("no wrld chunk".into()),
        [w, rest @ ..] => {
            if !rest.is_empty() {
                scene.warnings.push(format!("{} wrld chunks; used the first", rest.len() + 1));
            }
            *w
        }
    };
    let world = world::parse_world(wrld).map_err(|e| format!("wrld: {e}"))?;

    // Classes and the models they name.
    scene.class_models = world::resolve_class_models(&assets.classes);
    let dome_models: Vec<String> = assets.skies.iter().flat_map(|s| world::sky_dome_models(*s)).collect();
    let mut wanted: Vec<String> = scene.class_models.values().cloned().collect();
    wanted.extend(dome_models.iter().cloned());
    wanted.sort();
    wanted.dedup();
    // A GeometryName may name a LOD group rather than a model.
    let resolve = |name: &str| -> Option<String> {
        if assets.modls.contains_key(name) {
            return Some(name.to_owned());
        }
        assets.lods.get(name).filter(|m| assets.modls.contains_key(*m)).cloned()
    };
    let mut renamed = BTreeMap::new();
    let mut texture_refs: BTreeMap<String, String> = BTreeMap::new();
    let mut decoded = Vec::new();
    for name in &wanted {
        let Some(key) = resolve(name) else {
            scene.missing_models.insert(name.clone());
            continue;
        };
        if &key != name {
            renamed.insert(name.clone(), key.clone());
        }
        if scene.models.contains_key(&key) || decoded.iter().any(|(k, _, _)| k == &key) {
            continue;
        }
        let m = match model::parse_model(assets.modls[&key]) {
            Ok(m) => m,
            Err(e) => {
                scene.warnings.push(format!("model {key}: {e}"));
                scene.missing_models.insert(name.clone());
                continue;
            }
        };
        let skel = match assets.skels.get(&key).map(|c| model::parse_skeleton(*c)) {
            Some(Ok(s)) => Some(s),
            Some(Err(e)) => {
                scene.warnings.push(format!("skeleton of {key}: {e}"));
                None
            }
            None => None,
        };
        for s in &m.segments {
            for t in s.material.textures.iter().filter(|t| !t.is_empty()) {
                texture_refs.entry(texture::file_stem(t)).or_insert_with(|| t.clone());
            }
        }
        decoded.push((key, m, skel));
    }
    for v in scene.class_models.values_mut() {
        if let Some(k) = renamed.get(v) {
            v.clone_from(k);
        }
    }

    // Textures the models name, best stored format, mip 0.
    for (stem, name) in &texture_refs {
        let Some(c) = assets.texs.get(stem) else {
            scene.missing_textures.insert(name.clone());
            continue;
        };
        let image = texture::Texture::parse(*c).map_err(|e| e.to_string()).and_then(|t| {
            let best = t.best().ok_or_else(|| "no stored format".to_owned())?;
            texture::decode(best, 0, 0).map_err(|e| e.to_string())
        });
        match image {
            Ok(i) => {
                scene.textures.insert(stem.clone(), Texture { width: i.width, height: i.height, rgba: i.rgba });
            }
            Err(e) => {
                scene.warnings.push(format!("texture {name}: {e}"));
                scene.missing_textures.insert(name.clone());
            }
        }
    }
    for (key, m, skel) in decoded {
        let textures = &scene.textures;
        let mut lookup = |t: &str| Some(texture::file_stem(t)).filter(|s| textures.contains_key(s));
        let converted = convert::model(&key, &m, skel.as_ref(), &mut lookup);
        scene.models.insert(key, converted);
    }

    place_instances(&mut scene, &world.instances);
    for dome in dome_models {
        let model = renamed.get(&dome).cloned().unwrap_or(dome.clone());
        let model = scene.models.contains_key(&model).then_some(model);
        scene.props.push(Prop { name: dome, class: SKY_DOME_CLASS.to_owned(), model, pose: Pose::IDENTITY });
    }

    for a in world.animations {
        let anim = Animation {
            name: a.name.clone(),
            duration: a.duration,
            looping: a.looping,
            rotation_keys: a.rotation_keys.iter().map(|k| convert::rotation_key(k.time, k.value)).collect(),
            position_keys: a.position_keys.iter().map(|k| convert::position_key(k.time, k.value)).collect(),
        };
        scene.animations.entry(a.name).or_insert(anim);
    }
    scene.animation_groups = world
        .groups
        .into_iter()
        .map(|g| AnimationGroup { name: g.name, play_at_start: g.play_at_start, members: g.members })
        .collect();
    Ok(scene)
}

/// Sort instances into nodes (with their slots) and props.
fn place_instances(scene: &mut GalaxyScene, instances: &[Instance]) {
    let names: HashSet<String> = instances.iter().map(|i| i.name.to_ascii_lowercase()).collect();
    let mut slots: HashMap<String, Vec<(Slot, &Instance)>> = HashMap::new();
    let mut rest = Vec::new();
    for inst in instances {
        match slot_of(&inst.name, &names) {
            Some((base, slot)) => slots.entry(base.to_ascii_lowercase()).or_default().push((slot, inst)),
            None => rest.push(inst),
        }
    }
    let model_of = |class: &str| -> Option<String> {
        if class.eq_ignore_ascii_case(MARKER_CLASS) {
            return None;
        }
        scene.class_models.get(class).filter(|m| scene.models.contains_key(*m)).cloned()
    };
    let mut nodes = BTreeMap::new();
    let mut props = Vec::new();
    let mut warnings = Vec::new();
    for inst in rest {
        let key = inst.name.to_ascii_lowercase();
        let pose = convert::pose_from_game(&inst.transform);
        let own_slots = slots.remove(&key);
        let is_node = own_slots.is_some() || inst.class.eq_ignore_ascii_case(MARKER_CLASS);
        if !is_node || nodes.contains_key(&inst.name) {
            if is_node {
                warnings.push(format!("duplicate node instance {}; kept the first, the other is a prop", inst.name));
            }
            props.push(Prop { name: inst.name.clone(), class: inst.class.clone(), model: model_of(&inst.class), pose });
            continue;
        }
        let mut fleets: Vec<(u32, Pose)> = Vec::new();
        let mut camera = None;
        for (slot, s) in own_slots.unwrap_or_default() {
            let p = convert::pose_from_game(&s.transform);
            match slot {
                Slot::Fleet(n) => fleets.push((n, p)),
                Slot::Camera if camera.is_none() => camera = Some(p),
                Slot::Camera => warnings.push(format!("node {} has more than one camera; kept the first", inst.name)),
            }
        }
        fleets.sort_by_key(|f| f.0);
        if fleets.iter().enumerate().any(|(i, f)| f.0 != i as u32 + 1) {
            let ns: Vec<String> = fleets.iter().map(|f| f.0.to_string()).collect();
            warnings.push(format!("node {} has fleet slots {} (not 1..n)", inst.name, ns.join(", ")));
        }
        let node = Node {
            id: inst.name.clone(),
            pose,
            class: inst.class.clone(),
            model: model_of(&inst.class),
            fleet_slots: fleets.into_iter().map(|f| f.1).collect(),
            camera,
        };
        nodes.insert(inst.name.clone(), node);
    }
    scene.nodes = nodes;
    scene.props = props;
    scene.warnings.extend(warnings);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::tests::{chunk, entc, inst};

    fn at(x: f32, y: f32, z: f32) -> [f32; 12] {
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, x, y, z]
    }

    #[test]
    fn sorts_instances_into_nodes_slots_and_props() {
        let wrld = [
            chunk(b"NAME", b"gal1\0"),
            inst("gal_prp_tatooine", "tat", at(10.0, 0.0, 5.0)),
            inst("ship_b", "tat_fleet2", at(10.5, 0.0, 5.0)),
            inst("ship_a", "tat_fleet1", at(9.5, 0.0, 5.0)),
            inst(MARKER_CLASS, "tat_camera", at(11.0, 0.0, 5.0)),
            inst(MARKER_CLASS, "star01", at(-3.0, 1.0, 2.0)),
            inst(MARKER_CLASS, "star01_camera_pos", at(-3.0, 2.0, 2.0)),
            inst("gal_prp_system", "tat_system", at(10.0, 0.0, 5.0)),
            // Not a slot: no instance named `nobody`.
            inst("ship_a", "nobody_fleet1", at(0.0, 0.0, 0.0)),
        ]
        .concat();
        let body = [
            entc("prop", "gal_prp_tatooine", Some("gal_prp_tatooine")),
            entc("prop", MARKER_CLASS, Some("gal_prp_yavin")),
            entc("prop", "ship_a", Some("missing_model")),
            chunk(b"wrld", &wrld),
        ]
        .concat();
        let file = chunk(b"ucfb", &body);
        let scene = load_level(&file).unwrap();
        assert_eq!(scene.nodes.keys().collect::<Vec<_>>(), ["star01", "tat"]);
        let tat = &scene.nodes["tat"];
        // Placed as stored: scene space is the game's.
        assert_eq!(tat.pose.translation, [10.0, 0.0, 5.0]);
        // Slots ordered by number, not file order.
        assert_eq!(tat.fleet_slots.len(), 2);
        assert_eq!(tat.fleet_slots[0].translation, [9.5, 0.0, 5.0]);
        assert_eq!(tat.camera.unwrap().translation, [11.0, 0.0, 5.0]);
        assert_eq!(scene.nodes["star01"].camera.unwrap().translation, [-3.0, 2.0, 2.0]);
        // The marker class names a model, but markers draw nothing.
        assert_eq!(scene.class_models[MARKER_CLASS], "gal_prp_yavin");
        assert_eq!(scene.nodes["star01"].model, None);
        let props: Vec<&str> = scene.props.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(props, ["tat_system", "nobody_fleet1"]);
        // No models in this file: every named one is missing.
        assert!(scene.missing_models.contains("missing_model"));
        assert!(scene.missing_models.contains("gal_prp_tatooine"));
        assert!(scene.models.is_empty());
    }

    #[test]
    fn rejects_files_without_a_world() {
        let file = chunk(b"ucfb", &entc("prop", "a", None));
        assert!(load_level(&file).is_err());
        assert!(load_level(b"nope").is_err());
    }

    #[test]
    fn slot_names() {
        let names: HashSet<String> = ["tat", "star19"].iter().map(|s| s.to_string()).collect();
        assert_eq!(slot_of("tat_fleet12", &names), Some(("tat", Slot::Fleet(12))));
        assert_eq!(slot_of("star19_camera_pos", &names), Some(("star19", Slot::Camera)));
        assert_eq!(slot_of("tat_fleet0", &names), None);
        assert_eq!(slot_of("tat_fleet", &names), None);
        assert_eq!(slot_of("kam_fleet1", &names), None);
        assert_eq!(slot_of("tat", &names), None);
    }
}
