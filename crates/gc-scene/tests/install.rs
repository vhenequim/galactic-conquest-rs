//! The galaxy scene loaded from the player's install, checked against the
//! rules of both eras. Skipped (passes with a note) when no install is found.

use std::collections::BTreeSet;
use std::time::Instant;

use gc_scene::{GalaxyScene, Pose, SKY_DOME_CLASS};

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = dist(v, [0.0; 3]).max(1e-9);
    v.map(|x| x / l)
}

/// Every texture stem stored anywhere in the install.
fn all_texture_stems(lvl_dir: &std::path::Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut stack = vec![lvl_dir.to_owned()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lvl")) {
                let bytes = std::fs::read(&p).unwrap();
                let Ok(root) = ucfb::Chunk::root(&bytes) else { continue };
                swbf_assets::for_each_asset(root, &mut |c, _| {
                    if c.id == b"tex_"
                        && let Some(n) = swbf_assets::asset_name(c)
                    {
                        out.insert(swbf_assets::texture::file_stem(&n));
                    }
                });
            }
        }
    }
    out
}

fn poses(scene: &GalaxyScene) -> impl Iterator<Item = (String, &Pose)> {
    let nodes = scene.nodes.values().flat_map(|n| {
        std::iter::once((n.id.clone(), &n.pose))
            .chain(n.fleet_slots.iter().map(move |s| (format!("{}_fleet", n.id), s)))
            .chain(n.camera.iter().map(move |c| (format!("{}_camera", n.id), c)))
    });
    nodes.chain(scene.props.iter().map(|p| (p.name.clone(), &p.pose)))
}

#[test]
fn galaxy_scene_from_install() {
    let Some(root) = swbf_assets::install::find() else {
        eprintln!("no install found; skipping");
        return;
    };
    let lvl_dir = swbf_assets::install::lvl_dir(&root);
    let start = Instant::now();
    let scene = gc_scene::load_galaxy(&lvl_dir).expect("load the galaxy");
    let secs = start.elapsed().as_secs_f64();
    eprintln!("loaded gal1.lvl in {:.0} ms", secs * 1000.0);
    let limit = if cfg!(debug_assertions) { 60.0 } else { 3.0 };
    assert!(secs < limit, "load took {secs:.2} s");
    assert!(scene.warnings.is_empty(), "{:?}", scene.warnings);

    // Every lane node of both eras is a node.
    let rules = gc_data::load_rules(&lvl_dir).expect("load the rules");
    let mut used = BTreeSet::new();
    for (id, era) in &rules.eras {
        for (k, ns) in &era.lanes {
            for n in std::iter::once(k).chain(ns) {
                assert!(scene.nodes.contains_key(n), "era {id}: lane node {n} is not a scene node");
                used.insert(n.as_str());
            }
        }
    }
    let extra: Vec<&str> = scene.nodes.keys().map(String::as_str).filter(|n| !used.contains(n)).collect();
    assert_eq!(
        extra,
        [
            "dea", "end_star", "geo_star", "hot_star", "star01", "star08", "star09", "star11", "star14", "star16",
            "star19"
        ]
    );
    // Planets have models and both fleet slots; markers draw nothing.
    for n in scene.nodes.values() {
        if n.class == gc_scene::MARKER_CLASS {
            assert!(n.model.is_none(), "{}", n.id);
        } else {
            assert!(n.model.is_some(), "{} ({}) has no model", n.id, n.class);
            assert_eq!(n.fleet_slots.len(), 2, "{}", n.id);
        }
    }

    // Models: nothing missing, every reference resolves, posed meshes finite.
    assert!(scene.missing_models.is_empty(), "{:?}", scene.missing_models);
    for (class, m) in &scene.class_models {
        assert!(scene.models.contains_key(m), "class {class}: model {m} not loaded");
    }
    let referenced = scene
        .nodes
        .values()
        .filter_map(|n| n.model.as_ref())
        .chain(scene.props.iter().filter_map(|p| p.model.as_ref()));
    for m in referenced {
        assert!(scene.models.contains_key(m), "{m}");
    }
    for m in scene.models.values() {
        assert!(!m.parts.is_empty(), "{} has no parts", m.name);
        assert!(m.bounds.iter().all(|x| x.is_finite()) && m.bounds[3] > 0.0, "{}", m.name);
        for p in &m.parts {
            assert!(p.positions.iter().flatten().all(|x| x.is_finite()), "{}", m.name);
            assert!(p.indices.len().is_multiple_of(3) && p.indices.iter().all(|&i| (i as usize) < p.positions.len()));
            assert!(p.normals.is_empty() || p.normals.len() == p.positions.len());
            assert!(p.uvs.is_empty() || p.uvs.len() == p.positions.len());
            for t in [&p.material.texture, &p.material.normal_map].into_iter().flatten() {
                assert!(scene.textures.contains_key(t), "{}: texture {t} not loaded", m.name);
            }
        }
    }
    // Fleet models of both eras.
    for (id, era) in &rules.eras {
        for class in &era.fleet_models {
            let m = scene.model_for_class(class).unwrap_or_else(|| panic!("era {id}: no model for fleet {class}"));
            assert!(m.parts.iter().any(|p| !p.indices.is_empty()));
        }
    }

    // Textures: decoded, and the only missing ones are in no level at all.
    for (k, t) in &scene.textures {
        assert_eq!(t.rgba.len(), t.width as usize * t.height as usize * 4, "{k}");
        assert!(t.width > 0 && t.height > 0);
    }
    let everywhere = all_texture_stems(&lvl_dir);
    for t in &scene.missing_textures {
        let stem = swbf_assets::texture::file_stem(t);
        assert!(!everywhere.contains(&stem), "texture {t} is missing from gal1.lvl but exists elsewhere");
    }
    eprintln!("missing textures (in no level): {:?}", scene.missing_textures);

    // Finite poses.
    for (name, p) in poses(&scene) {
        assert!(p.is_finite(), "{name}");
    }

    // Handedness: placing a fleet model with a planet's slot puts it next
    // to the planet, outside it; a node camera's +Z looks at its node.
    let fleet = scene.model_for_class("gal_prp_stardestroyer").unwrap();
    let mut min_dot = 1.0f32;
    for n in scene.nodes.values() {
        let Some(planet) = n.model.as_ref().and_then(|m| scene.models.get(m)) else { continue };
        // The body is the smallest layer (Geonosis's asteroid ring is wider).
        let centre = [planet.bounds[0], planet.bounds[1], planet.bounds[2]];
        let radius = planet
            .parts
            .iter()
            .map(|p| p.positions.iter().map(|&q| dist(q, centre)).fold(0.0f32, f32::max))
            .fold(f32::INFINITY, f32::min);
        for s in &n.fleet_slots {
            let c = s.apply([fleet.bounds[0], fleet.bounds[1], fleet.bounds[2]]);
            let d = dist(c, n.pose.translation);
            assert!(d < 5.0 && d > radius, "{}: fleet {d:.2} m from a planet of radius {radius}", n.id);
        }
        if let Some(cam) = &n.camera {
            let fwd = cam.rotate([0.0, 0.0, 1.0]);
            let to = normalize(std::array::from_fn(|i| n.pose.translation[i] - cam.translation[i]));
            min_dot = min_dot.min((0..3).map(|i| fwd[i] * to[i]).sum());
        }
    }
    eprintln!("planet cameras: worst cos(angle) between +Z and the planet: {min_dot:.3}");
    assert!(min_dot > 0.9, "{min_dot}");

    // The sky dome is the camera-centred sky; the galaxy backdrop spans the map.
    let sky = scene.props.iter().find(|p| p.class == SKY_DOME_CLASS).expect("sky dome prop");
    assert_eq!(sky.model.as_deref(), Some("gal1_sky_dome"));
    let backdrop = scene.props.iter().find(|p| p.name == "gal_prp_galaxy").expect("galaxy backdrop");
    let bm = &scene.models[backdrop.model.as_ref().unwrap()];
    let centre = backdrop.pose.apply([bm.bounds[0], bm.bounds[1], bm.bounds[2]]);
    for n in scene.nodes.values() {
        assert!(dist(n.pose.translation, centre) < bm.bounds[3], "{} outside the galaxy backdrop", n.id);
    }

    // Planet spin: `rotate` turns a full circle over its duration.
    let (spin, starts) = scene.animations_of("tat").next().expect("tat spins");
    assert!(starts && spin.looping && spin.duration > 0.0);
    let half = spin.sample(spin.duration / 2.0);
    assert!(half.is_finite() && half.rotation[0][0] < -0.9, "{:?}", half.rotation);
}
