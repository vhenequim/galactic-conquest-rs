//! Building a [`BattleScene`] from a mission setup and the install.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use gc_data::mission::{DataKind, MissionSetup, resolve_data_file};
use swbf_assets::collision::{self, ClassCollision, ColliderShape, CollisionMesh, ModelCollision, PrimitiveSet};
use swbf_assets::model;
use swbf_assets::odf::OdfDb;
use swbf_assets::terrain;
use swbf_assets::texture;
use swbf_assets::world::{self, ClassParents, RegionShape, World, plan};
use ucfb::Chunk;

use crate::assets::{AssetIndex, LoadedFile, read_filtered};
use crate::convert::{self, pose_from_transform, pose_from_world};
use crate::geom::{self, Aabb};
use crate::{
    Barrier, BattleScene, Blocks, Collider, CommandPost, Error, HintKind, HintNode, LoadOptions, Mask, NavGraph,
    NavHub, NavLink, Owner, PlacedInstance, Pose, PostIcon, Region, RegionKind, Result, Shape, SpawnPoint,
    TerrainLayer, TerrainRender, Texture, Volume, VolumeShape, units,
};

/// Class name prefix of the invisible collision boxes, which the game does
/// not draw.
const INVISIBLE_PREFIX: &str = "com_inv_";

/// Instance rotations must be orthonormal to this tolerance for primitives
/// to be placed exactly.
const RIGID_TOL: f32 = 1e-3;

/// The side file a soldier class lives in, as the mission names its data
/// files: `side\cis.lvl` for `cis_inf_marine` (matched without regard to
/// case or slash direction).
fn is_side_file_of(path: &str, class: &str) -> bool {
    let prefix = class.split('_').next().unwrap_or(class).to_ascii_lowercase();
    let p = path.replace('\\', "/").to_ascii_lowercase();
    p == format!("side/{prefix}.lvl") || p.ends_with(&format!("/side/{prefix}.lvl"))
}

pub fn load(
    lvl_dir: &Path,
    setup: &MissionSetup,
    options: &LoadOptions,
    extra_classes: &[&str],
) -> Result<BattleScene> {
    let t0 = Instant::now();
    let mut scene = BattleScene { mission: setup.name.clone(), ..Default::default() };
    let world_file = setup.world().ok_or_else(|| Error::NoWorld(setup.name.clone()))?;

    // Files in the mission's order, merged per path; sound banks skipped.
    let mut wanted: Vec<(String, bool, bool, Option<HashSet<u32>>)> = Vec::new();
    for d in &setup.data_files {
        if d.kind == DataKind::Sound {
            continue;
        }
        let is_world = d.kind == DataKind::World && d.path == world_file.path;
        let subs: Option<HashSet<u32>> =
            (!d.sublevels.is_empty()).then(|| d.sublevels.iter().map(|s| ucfb::fnv1a(s)).collect());
        match wanted.iter_mut().find(|w| w.0 == d.path) {
            Some(w) => match (&mut w.3, subs) {
                (Some(have), Some(more)) => have.extend(more),
                (have, _) => *have = None,
            },
            None => wanted.push((d.path.clone(), is_world, d.kind == DataKind::Common, subs)),
        }
    }
    // Extra soldier classes: their side file loads their sublevel too.
    for class in extra_classes {
        let class = class.to_ascii_lowercase();
        match wanted.iter_mut().find(|w| is_side_file_of(&w.0, &class)) {
            Some(w) => {
                if let Some(subs) = &mut w.3 {
                    subs.insert(ucfb::fnv1a(&class));
                }
            }
            None => scene.warnings.push(format!("extra class {class}: the mission loads no side file for it")),
        }
    }
    let mut files = Vec::new();
    for (name, is_world, common, subs) in wanted {
        let path = setup.data_files.iter().find(|d| d.path == name).and_then(|d| resolve_data_file(lvl_dir, d));
        let Some(path) = path else {
            if is_world {
                return Err(Error::MissingFile(name));
            }
            scene.warnings.push(format!("{name}: not found; skipped"));
            continue;
        };
        let bytes = match read_filtered(&path, subs.as_ref()) {
            Ok(b) => b,
            Err(source) if is_world => return Err(Error::Io { path, source }),
            Err(e) => {
                scene.warnings.push(format!("{name}: {e}; skipped"));
                continue;
            }
        };
        files.push(LoadedFile { name, path, bytes, sublevels: subs, world: is_world, common });
    }
    // The map file first, so its own models and textures win over shared ones.
    files.sort_by_key(|f| !f.world);
    scene.timings.read = t0.elapsed();

    let t1 = Instant::now();
    let Some(wf) = files.iter().find(|f| f.world) else {
        return Err(Error::MissingFile(world_file.path.clone()));
    };
    let world_root = Chunk::root(&wf.bytes).map_err(|e| Error::Format { path: wf.path.clone(), msg: e.to_string() })?;
    let (full, errors) = World::read(world_root);
    scene.warnings.extend(errors.iter().map(|e| format!("{}: world: {e}", wf.name)));
    let layer_hashes: Vec<u32> = setup.world_layers().iter().map(|s| ucfb::fnv1a(s)).collect();
    let view = full.select(&layer_hashes);
    if view.layers.is_empty() {
        return Err(Error::Format { path: wf.path.clone(), msg: "no world layer".into() });
    }
    scene.map = view.map_name().unwrap_or_default().to_owned();

    // Classes: the shared files first (the engine's order), then the map.
    let mut odf = OdfDb::new();
    let mut parents = ClassParents::default();
    for f in files.iter().filter(|f| !f.world).chain(std::iter::once(wf)) {
        match odf.load(&f.name, &f.bytes) {
            Ok(r) => scene.warnings.extend(r.problems.iter().map(|p| format!("{}: {p}", f.name))),
            Err(e) => scene.warnings.push(format!("{}: classes: {e}", f.name)),
        }
    }
    for f in std::iter::once(wf).chain(files.iter().filter(|f| f.common)) {
        if let Ok(root) = Chunk::root(&f.bytes) {
            parents.add(root);
        }
    }
    let assets = AssetIndex::build(&files);
    scene.warnings.extend(assets.warnings.iter().cloned());
    let tern = match terrain::find(world_root) {
        Ok(t) => t.and_then(|t| t.terrain),
        Err(e) => {
            scene.warnings.push(format!("{}: terrain: {e}", wf.name));
            None
        }
    };
    scene.timings.index = t1.elapsed();

    // Instances and the models their classes name.
    let mut geometry_of: HashMap<String, Option<String>> = HashMap::new();
    let mut geometry = |class: &str| -> Option<String> {
        let key = class.to_ascii_lowercase();
        geometry_of
            .entry(key)
            .or_insert_with(|| {
                let from_odf = odf.resolve(class).ok().and_then(|r| r.get("GeometryName").map(str::to_owned));
                from_odf
                    .or_else(|| parents.geometry(class).map(str::to_owned))
                    .map(|g| g.trim().to_ascii_lowercase())
                    .filter(|g| !g.is_empty())
            })
            .clone()
    };
    let mut instance_geometry = Vec::new();
    for layer in &view.layers {
        for inst in &layer.instances {
            let geo = geometry(&inst.class);
            let model = geo.as_deref().and_then(|g| assets.resolve_model(g));
            if let (Some(g), None) = (&geo, &model) {
                scene.render.missing_models.insert(g.clone());
            }
            scene.render.instances.push(PlacedInstance {
                name: inst.name.clone(),
                class: inst.class.clone(),
                layer: layer.name.clone(),
                pose: pose_from_world(&inst.pose),
                model,
                visible: !inst.class.to_ascii_lowercase().starts_with(INVISIBLE_PREFIX),
                team: inst.team(),
            });
            instance_geometry.push(geo);
        }
    }

    // Command post classes: capture and neutralise times, hologram, team icons.
    let post_class_names: BTreeSet<String> =
        view.command_posts(&parents).iter().map(|cp| cp.class.to_ascii_lowercase()).collect();
    let post_classes: BTreeMap<String, PostClass> =
        post_class_names.into_iter().map(|c| (c.clone(), post_class(&odf, &assets, &c))).collect();
    let extra_models: BTreeSet<String> = post_classes
        .values()
        .flat_map(|p| p.holo_model.iter().chain(p.icons.iter().map(|i| &i.model)))
        .filter(|m| assets.modls.contains_key(*m))
        .cloned()
        .collect();

    if options.render {
        let t = Instant::now();
        build_render(&mut scene, &assets, tern.as_ref(), options, &extra_models);
        scene.timings.models = t.elapsed() - scene.timings.textures;
    } else {
        // Without render data no model is loaded; keep the names only.
        scene.render.missing_models.clear();
    }

    let t = Instant::now();
    build_colliders(&mut scene, &assets, &odf, tern.as_ref(), &instance_geometry);
    scene.timings.colliders = t.elapsed();

    let t = Instant::now();
    build_gameplay(&mut scene, &view, &parents, setup);
    for cp in scene.command_posts.iter_mut().chain(scene.other_posts.iter_mut()) {
        if let Some(pc) = post_classes.get(&cp.class.to_ascii_lowercase()) {
            cp.capture_time = pc.capture_time;
            cp.neutralize_time = pc.neutralize_time;
            cp.holo_model = pc.holo_model.clone();
            cp.team_icons = pc.icons.clone();
        }
    }
    scene.teams = units::teams(setup);
    scene.conquest = units::conquest_rules(setup);
    let mut warnings = Vec::new();
    for team in &scene.teams {
        let classes = team.classes.iter().map(|c| (c.class.clone(), c.role.clone()));
        let hero = team.hero.iter().map(|h| (h.clone(), Some("hero".to_owned())));
        for (class, role) in classes.chain(hero) {
            if scene.units.contains_key(&class) {
                continue;
            }
            if let Some(u) = units::unit_data(&odf, &class, team.id, role, &mut warnings) {
                scene.units.insert(class, u);
            }
        }
    }
    for class in extra_classes {
        let class = class.to_ascii_lowercase();
        if scene.units.contains_key(&class) {
            continue;
        }
        let prefix = class.split('_').next().unwrap_or_default().to_owned();
        let side_of = |t: &units::Team| t.side.as_deref().or(t.name.as_deref()).map(str::to_ascii_lowercase);
        let Some(team) = scene.teams.iter().find(|t| side_of(t).as_deref() == Some(prefix.as_str())) else {
            warnings.push(format!("extra class {class}: no team plays side {prefix}"));
            continue;
        };
        if let Some(u) = units::unit_data(&odf, &class, team.id, Some("soldier".to_owned()), &mut warnings) {
            scene.units.insert(class, u);
        }
    }
    scene.warnings.extend(warnings);
    settle(&mut scene);
    compute_bounds(&mut scene);
    scene.timings.gameplay = t.elapsed();
    Ok(scene)
}

/// The property listing a post class's team icons (`com_icon_imperial
/// empire`, one value per side); its name is not in the dictionary.
const TEAM_ICON_HASH: u32 = 0xb642_10d2;

/// What a command post's class chain says about it.
#[derive(Debug, Clone, Default)]
struct PostClass {
    capture_time: Option<f32>,
    neutralize_time: Option<f32>,
    holo_model: Option<String>,
    icons: Vec<PostIcon>,
}

/// `CaptureTime`, `NeutralizeTime` (gctool prints it `NeutralizeTime~`: a
/// name recovered from its hash; the lookup is by hash either way), the
/// geometry of the `HoloOdf~` class and the team icons of a post class.
/// Model names are resolved to model keys where a loaded file holds them.
fn post_class(odf: &OdfDb, assets: &AssetIndex<'_>, class: &str) -> PostClass {
    let Ok(r) = odf.resolve(class) else { return PostClass::default() };
    let seconds =
        |key: &str| r.get(key).and_then(swbf_assets::odf::views::parse_f32).filter(|v| v.is_finite() && *v > 0.0);
    let model = |name: &str| {
        let g = name.trim().to_ascii_lowercase();
        assets.resolve_model(&g).unwrap_or(g)
    };
    let holo_model = r
        .get("HoloOdf")
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .and_then(|h| odf.resolve(h).ok())
        .and_then(|h| h.get("GeometryName").map(str::trim).filter(|g| !g.is_empty()).map(model));
    let icons = r
        .defining(TEAM_ICON_HASH)
        .map(|c| {
            c.props
                .iter()
                .filter(|p| p.hash == TEAM_ICON_HASH)
                .filter_map(|p| {
                    let mut words = p.value.split_whitespace();
                    let name = words.next()?;
                    let side = words.next().unwrap_or_default().to_ascii_lowercase();
                    Some(PostIcon { side, model: model(name) })
                })
                .collect()
        })
        .unwrap_or_default();
    PostClass { capture_time: seconds("CaptureTime"), neutralize_time: seconds("NeutralizeTime"), holo_model, icons }
}

/// Models, textures, the terrain mesh and the sky. `extra` names models
/// no instance uses that are wanted anyway (post holograms and icons).
fn build_render(
    scene: &mut BattleScene,
    assets: &AssetIndex<'_>,
    tern: Option<&terrain::Terrain>,
    options: &LoadOptions,
    extra: &BTreeSet<String>,
) {
    let render = &mut scene.render;
    let mut wanted: BTreeSet<String> = render.instances.iter().filter_map(|i| i.model.clone()).collect();
    wanted.extend(extra.iter().cloned());
    let sky_geometry: Vec<String> = assets.skies.iter().flat_map(|s| gc_scene::world::sky_dome_models(*s)).collect();
    for g in &sky_geometry {
        match assets.resolve_model(g) {
            Some(m) => {
                if !render.sky.contains(&m) {
                    render.sky.push(m.clone());
                }
                wanted.insert(m);
            }
            None => {
                render.missing_models.insert(g.clone());
            }
        }
    }

    let mut decoded = Vec::new();
    let mut texture_refs: BTreeMap<String, String> = BTreeMap::new();
    for key in &wanted {
        let m = match model::parse_model(assets.modls[key]) {
            Ok(m) => m,
            Err(e) => {
                scene.warnings.push(format!("model {key}: {e}"));
                render.missing_models.insert(key.clone());
                continue;
            }
        };
        let skel = match assets.skels.get(key).map(|c| model::parse_skeleton(*c)) {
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
        decoded.push((key.clone(), m, skel));
    }
    if let Some(t) = tern {
        let names = t.layers.iter().flat_map(|l| [&l.texture, &l.detail]).chain(std::iter::once(&t.detail_texture));
        for n in names.filter(|n| !n.trim().is_empty()) {
            texture_refs.entry(texture::file_stem(n)).or_insert_with(|| n.clone());
        }
    }

    if options.textures {
        let t = Instant::now();
        let jobs: Vec<(&String, &String, Option<Chunk<'_>>)> =
            texture_refs.iter().map(|(stem, name)| (stem, name, assets.texs.get(stem).copied())).collect();
        let results = decode_textures(&jobs);
        for ((stem, name, _), result) in jobs.iter().zip(results) {
            match result {
                Some(Ok(tex)) => {
                    render.textures.insert((*stem).clone(), tex);
                }
                Some(Err(e)) => {
                    scene.warnings.push(format!("texture {name}: {e}"));
                    render.missing_textures.insert((*name).clone());
                }
                None => {
                    render.missing_textures.insert((*name).clone());
                }
            }
        }
        scene.timings.textures = t.elapsed();
    }

    // Materials name textures by key only when the scene holds them; without
    // decoding, by stem anyway, so a renderer can still tell parts apart.
    let decode = options.textures;
    for (key, m, skel) in decoded {
        let textures = &render.textures;
        let mut lookup = |t: &str| Some(texture::file_stem(t)).filter(|s| !decode || textures.contains_key(s));
        render.models.insert(key.clone(), convert::model(&key, &m, skel.as_ref(), &mut lookup));
    }

    if let Some(t) = tern {
        let mesh = t.mesh();
        let key = |n: &str| {
            let s = texture::file_stem(n);
            (!n.trim().is_empty() && (!decode || render.textures.contains_key(&s))).then_some(s)
        };
        let layers = t
            .layers
            .iter()
            .map(|l| TerrainLayer {
                name: l.texture.clone(),
                texture: key(&l.texture),
                detail: key(&l.detail),
                scale: l.scale,
            })
            .collect();
        render.terrain = Some(TerrainRender {
            positions: mesh.positions,
            normals: mesh.normals,
            uvs: mesh.uvs,
            weights: mesh.weights,
            light: mesh.light,
            indices: mesh.indices,
            layers,
            detail_texture: key(&t.detail_texture),
        });
    }
}

/// Decode textures (best stored format, mip 0) on all cores. `None` for a
/// texture no file holds.
fn decode_textures(
    jobs: &[(&String, &String, Option<Chunk<'_>>)],
) -> Vec<Option<std::result::Result<Texture, String>>> {
    let decode_one = |c: Chunk<'_>| -> std::result::Result<Texture, String> {
        let t = texture::Texture::parse(c).map_err(|e| e.to_string())?;
        let best = t.best().ok_or_else(|| "no stored format".to_owned())?;
        let image = texture::decode(best, 0, 0).map_err(|e| e.to_string())?;
        Ok(Texture { width: image.width, height: image.height, rgba: image.rgba })
    };
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
    let per = jobs.len().div_ceil(threads).max(1);
    let mut out: Vec<Option<std::result::Result<Texture, String>>> = Vec::with_capacity(jobs.len());
    std::thread::scope(|s| {
        let handles: Vec<_> = jobs
            .chunks(per)
            .map(|batch| s.spawn(move || batch.iter().map(|j| j.2.map(decode_one)).collect::<Vec<_>>()))
            .collect();
        for h in handles {
            match h.join() {
                Ok(v) => out.extend(v),
                Err(_) => out.extend((0..per).map(|_| Some(Err("decoder panicked".to_owned())))),
            }
        }
    });
    out.truncate(jobs.len());
    out
}

/// The terrain heightfield and every instance's collision shapes, placed in
/// world space.
/// A model's decoded collision: meshes, primitives and the skeleton they
/// hang from.
type ParsedCollision = (Vec<CollisionMesh>, Option<PrimitiveSet>, Option<model::Skeleton>);

fn build_colliders(
    scene: &mut BattleScene,
    assets: &AssetIndex<'_>,
    odf: &OdfDb,
    tern: Option<&terrain::Terrain>,
    instance_geometry: &[Option<String>],
) {
    if let Some(t) = tern {
        let shape = Shape::HeightField(t.heightfield());
        let aabb = geom::shape_aabb(&shape, &Pose::IDENTITY);
        scene.colliders.push(Collider {
            shape,
            pose: Pose::IDENTITY,
            mask: Mask::ALL,
            blocks: Blocks::ALL,
            owner: Owner::Terrain,
            name: "terrain".into(),
            aabb,
        });
    }
    // Parsed collision per model, and built collision per (model, class).
    let mut parsed: HashMap<String, ParsedCollision> = HashMap::new();
    let mut built: HashMap<(String, String), ModelCollision> = HashMap::new();
    let mut warned_scale = BTreeSet::new();
    let mut warnings = Vec::new();
    let mut colliders = Vec::new();
    for (index, geo) in instance_geometry.iter().enumerate() {
        let Some(geo) = geo else { continue };
        let Some(inst) = scene.render.instances.get(index) else { continue };
        let key = assets.resolve_model(geo).unwrap_or_else(|| geo.clone());
        let entry = parsed.entry(key.clone()).or_insert_with(|| {
            let mut meshes = Vec::new();
            for c in assets.colls.get(&key).or_else(|| assets.colls.get(geo)).into_iter().flatten() {
                match collision::parse_mesh(*c) {
                    Ok(m) => meshes.push(m),
                    Err(e) => warnings.push(format!("collision mesh of {key}: {e}")),
                }
            }
            let mut prims: Option<PrimitiveSet> = None;
            for c in assets.prims.get(&key).or_else(|| assets.prims.get(geo)).into_iter().flatten() {
                match collision::parse_primitives(*c) {
                    Ok(p) => match &mut prims {
                        Some(have) => have.primitives.extend(p.primitives),
                        None => prims = Some(p),
                    },
                    Err(e) => warnings.push(format!("collision primitives of {key}: {e}")),
                }
            }
            let skel = if meshes.is_empty() && prims.is_none() {
                None
            } else {
                assets.skels.get(&key).and_then(|c| model::parse_skeleton(*c).ok())
            };
            (meshes, prims, skel)
        });
        if entry.0.is_empty() && entry.1.is_none() {
            continue;
        }
        let class_key = inst.class.to_ascii_lowercase();
        let mc = built.entry((key.clone(), class_key)).or_insert_with(|| {
            let class = odf
                .resolve(&inst.class)
                .map(|r| {
                    let merged = r.merged();
                    ClassCollision::from_props(merged.iter().map(|m| (m.hash, m.value)))
                })
                .unwrap_or_default();
            let meshes: Vec<&CollisionMesh> = entry.0.iter().collect();
            collision::build(&key, &meshes, entry.1.as_ref(), entry.2.as_ref(), &class)
        });
        for w in mc.warnings.drain(..) {
            warnings.push(format!("collision of {key}: {w}"));
        }
        let rigid = geom::is_rigid(&inst.pose, RIGID_TOL);
        if !rigid && warned_scale.insert(inst.class.clone()) {
            warnings.push(format!(
                "instance {} ({}) has a scaled or mirrored rotation; primitives placed without the scale",
                inst.name, inst.class
            ));
        }
        for s in &mc.shapes {
            let blocks = Blocks::from_mask(s.mask);
            if !blocks.any() {
                continue;
            }
            let (shape, pose) = match &s.shape {
                ColliderShape::TriMesh { vertices, triangles } => {
                    let to_world = inst.pose.then(&pose_from_transform(&s.pose));
                    let vertices = vertices.iter().map(|&v| to_world.apply(v)).collect();
                    // A mirroring pose would turn the faces inside out.
                    let triangles = if geom::determinant(&to_world) < 0.0 {
                        triangles.iter().map(|t| [t[0], t[2], t[1]]).collect()
                    } else {
                        triangles.clone()
                    };
                    (Shape::TriMesh { vertices, triangles }, Pose::IDENTITY)
                }
                other => {
                    let pose = orthonormalize(&inst.pose.then(&pose_from_transform(&s.pose)));
                    let shape = match *other {
                        ColliderShape::Cuboid { half_extents } => Shape::Cuboid { half_extents },
                        ColliderShape::Ball { radius } => Shape::Ball { radius },
                        ColliderShape::Cylinder { half_height, radius } => Shape::Cylinder { half_height, radius },
                        ColliderShape::TriMesh { .. } => unreachable!("handled above"),
                    };
                    (shape, pose)
                }
            };
            let aabb = geom::shape_aabb(&shape, &pose);
            if !aabb.is_finite() {
                warnings.push(format!("collider {} of {} is not finite; skipped", s.name, inst.name));
                continue;
            }
            colliders.push(Collider {
                shape,
                pose,
                mask: s.mask,
                blocks,
                owner: Owner::Instance(index),
                name: s.name.clone(),
                aabb,
            });
        }
    }
    scene.colliders.extend(colliders);
    scene.warnings.extend(warnings);
}

/// The nearest proper rotation (Gram-Schmidt on the columns, X re-derived
/// as Y x Z), so primitives always get a rigid pose.
fn orthonormalize(p: &Pose) -> Pose {
    let col = |j: usize| [p.rotation[0][j], p.rotation[1][j], p.rotation[2][j]];
    let norm = |v: [f32; 3]| {
        let l = geom::length(v);
        if l > 1e-12 { geom::scale(v, 1.0 / l) } else { v }
    };
    let y = norm(col(1));
    let z = norm(geom::sub(col(2), geom::scale(y, geom::dot(col(2), y))));
    let x = geom::cross(y, z);
    if geom::length(x).is_nan() || geom::length(x) <= 0.5 {
        return Pose { translation: p.translation, ..Pose::IDENTITY };
    }
    Pose { rotation: std::array::from_fn(|i| [x[i], y[i], z[i]]), translation: p.translation }
}

fn volume(r: &world::Region) -> Volume {
    let shape = match r.shape {
        RegionShape::Sphere => VolumeShape::Sphere { radius: r.radius() },
        RegionShape::Cylinder => VolumeShape::Cylinder { radius: r.radius(), half_height: r.half_height() },
        _ => VolumeShape::Box { half_extents: r.size.map(f32::abs) },
    };
    Volume { name: r.name.clone(), shape, pose: orthonormalize(&pose_from_world(&r.pose)) }
}

/// Command posts, regions, the AI graph, hint nodes and barriers.
fn build_gameplay(scene: &mut BattleScene, view: &World, parents: &ClassParents, setup: &MissionSetup) {
    let instance_of = |layer: &str, name: &str| {
        scene.render.instances.iter().position(|i| i.layer == layer && i.name.eq_ignore_ascii_case(name))
    };
    let mut posts: Vec<CommandPost> = view
        .command_posts(parents)
        .into_iter()
        .map(|cp| {
            let layer = view.layers.get(cp.layer).map(|l| l.name.as_str()).unwrap_or_default();
            if cp.capture_region.is_some() && cp.capture.is_none() {
                scene.warnings.push(format!("post {}: capture region {:?} not found", cp.name, cp.capture_region));
            }
            if cp.spawn_path.is_some() && cp.spawn.is_none() {
                scene.warnings.push(format!("post {}: spawn path {:?} not found", cp.name, cp.spawn_path));
            }
            CommandPost {
                instance: instance_of(layer, &cp.name),
                capture_time: None,
                neutralize_time: None,
                holo_model: None,
                team_icons: Vec::new(),
                name: cp.name.clone(),
                class: cp.class.clone(),
                label: cp.label.clone(),
                team: cp.team,
                pose: pose_from_world(&cp.pose),
                capture: cp.capture.as_ref().map(volume),
                control: cp.control.as_ref().map(volume),
                spawns: cp
                    .spawn
                    .iter()
                    .flat_map(|p| &p.nodes)
                    .map(|n| SpawnPoint { position: n.position, stored_y: n.position[1], yaw: n.yaw() })
                    .collect(),
            }
        })
        .collect();
    let objective: Vec<String> = setup.command_posts.iter().map(|c| c.name.to_ascii_lowercase()).collect();
    if objective.is_empty() {
        scene.command_posts = posts;
    } else {
        for name in &objective {
            match posts.iter().position(|p| p.name.eq_ignore_ascii_case(name)) {
                Some(i) => scene.command_posts.push(posts.remove(i)),
                None => scene.warnings.push(format!("the mission's post {name} is not in the world")),
            }
        }
        scene.other_posts = posts;
    }

    let all_posts = || scene.command_posts.iter().chain(&scene.other_posts);
    let capture: HashSet<String> =
        all_posts().filter_map(|p| p.capture.as_ref()).map(|v| v.name.to_ascii_lowercase()).collect();
    let control: HashSet<String> =
        all_posts().filter_map(|p| p.control.as_ref()).map(|v| v.name.to_ascii_lowercase()).collect();
    let deaths: HashSet<String> = setup.death_regions.iter().map(|d| d.to_ascii_lowercase()).collect();
    for layer in &view.layers {
        for r in &layer.regions {
            let n = r.name.to_ascii_lowercase();
            let kind = if deaths.contains(&n) || n.starts_with("deathregion") {
                RegionKind::Death
            } else if capture.contains(&n) {
                RegionKind::Capture
            } else if control.contains(&n) {
                RegionKind::Control
            } else if n.starts_with("sound") {
                RegionKind::Sound
            } else {
                RegionKind::Other
            };
            scene.regions.push(Region {
                volume: volume(r),
                kind,
                label: r.label().map(str::to_owned),
                layer: layer.name.clone(),
            });
        }
        for b in &layer.barriers {
            let pose = pose_from_world(&b.pose);
            scene.barriers.push(Barrier {
                name: b.name.clone(),
                pose,
                half_extents: [b.size[0].abs(), b.size[2].abs()],
                classes: b.flags,
                corners: b.corners(),
            });
        }
        for h in &layer.hints {
            let prop = |k: &str| {
                let hash = ucfb::fnv1a(k);
                h.properties.iter().find(|p| p.hash == hash).map(|p| p.value.trim().to_owned())
            };
            scene.hints.push(HintNode {
                name: h.name.clone(),
                kind: HintKind::from_type(h.kind),
                pose: pose_from_world(&h.pose),
                radius: prop("Radius").and_then(|r| r.trim().parse().ok()),
                mode: prop("Mode"),
                primary_stance: prop("PrimaryStance"),
                secondary_stance: prop("SecondaryStance"),
            });
        }
    }
    for d in &setup.death_regions {
        if !scene.regions.iter().any(|r| r.volume.name.eq_ignore_ascii_case(d)) {
            scene.warnings.push(format!("death region {d} is not in the world"));
        }
    }

    let plans: Vec<&plan::Plan> = view.plans.iter().collect();
    if plans.len() > 1 {
        scene.warnings.push(format!("{} AI plans; used the first", plans.len()));
    }
    if let Some(p) = plans.first() {
        scene.nav = NavGraph {
            hubs: p
                .hubs
                .iter()
                .map(|h| NavHub { name: h.name.clone(), position: h.position, floor: h.position[1], radius: h.radius })
                .collect(),
            links: p
                .connections
                .iter()
                .filter(|c| c.allows(plan::CLASS_SOLDIER))
                .filter(|c| usize::from(c.start) < p.hubs.len() && usize::from(c.end) < p.hubs.len())
                .map(|c| NavLink {
                    name: c.name.clone(),
                    from: usize::from(c.start),
                    to: usize::from(c.end),
                    classes: c.classes,
                    one_way: c.attributes & plan::ATTR_ONE_WAY != 0,
                    jump: c.attributes & plan::ATTR_JUMP != 0,
                    jet_jump: c.attributes & plan::ATTR_JET_JUMP != 0,
                })
                .collect(),
        };
    }
}

/// Put spawn points on their floor ([`crate::SPAWN_SNAP_UP`]) and give
/// hubs their walking height ([`NavHub::floor`]). Needs the colliders.
pub fn settle(scene: &mut BattleScene) {
    use crate::check::{HUB_PROBE, SOLDIER_HEIGHT, SOLDIER_STEP};
    let mut spawns = Vec::new();
    for (pi, cp) in scene.command_posts.iter().chain(&scene.other_posts).enumerate() {
        for (si, sp) in cp.spawns.iter().enumerate() {
            let [x, _, z] = sp.position;
            let y = sp.stored_y;
            let floor = scene.floor_below(x, z, y + crate::SPAWN_SNAP_UP).filter(|&f| f >= y - 2.0);
            spawns.push((pi, si, floor.unwrap_or(y)));
        }
    }
    let n = scene.command_posts.len();
    for (pi, si, y) in spawns {
        let cp = if pi < n { &mut scene.command_posts[pi] } else { &mut scene.other_posts[pi - n] };
        cp.spawns[si].position[1] = y;
    }
    let floors: Vec<f32> = scene
        .nav
        .hubs
        .iter()
        .map(|h| {
            let [x, y, z] = h.position;
            let ground = scene.ground_height(x, z);
            scene
                .floors_at(x, z)
                .into_iter()
                .filter(|&f| f >= y - 0.5)
                .find(|&f| scene.is_clear([x, f, z], HUB_PROBE, SOLDIER_HEIGHT, SOLDIER_STEP))
                .unwrap_or(y.max(ground))
        })
        .collect();
    for (h, f) in scene.nav.hubs.iter_mut().zip(floors) {
        h.floor = f;
    }
}

/// [`BattleScene::bounds`] and [`BattleScene::play_area`].
pub fn compute_bounds(scene: &mut BattleScene) {
    let mut bounds = Aabb::EMPTY;
    for c in &scene.colliders {
        bounds = bounds.union(&c.aabb);
    }
    if let Some(h) = scene.heightfield() {
        let t = geom::shape_aabb(&Shape::HeightField(h.clone()), &Pose::IDENTITY);
        bounds.min[0] = t.min[0];
        bounds.min[2] = t.min[2];
        bounds.max[0] = t.max[0];
        bounds.max[2] = t.max[2];
    }
    scene.bounds = bounds;
    let mut play = Aabb::EMPTY;
    for h in &scene.nav.hubs {
        play.grow(h.position);
    }
    for b in &scene.barriers {
        for c in b.corners {
            play.grow([c[0], b.pose.translation[1], c[1]]);
        }
    }
    for p in &scene.command_posts {
        play.grow(p.pose.translation);
        if let Some(v) = &p.capture {
            play = play.union(&v.aabb());
        }
        for s in &p.spawns {
            play.grow(s.position);
        }
    }
    scene.play_area = if play.is_empty() { bounds } else { play.expanded(10.0) };
}
