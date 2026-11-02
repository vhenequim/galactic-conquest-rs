//! Puts the galaxy into the Bevy world: the scene from the player's
//! `gal1.lvl` through [`gc_scene`] (or a placeholder with spheres when it
//! cannot be loaded), rebuilt whenever the era changes.
//!
//! Models are uploaded once and shared: every [`MeshPart`] becomes a mesh
//! and a [`StandardMaterial`]; textures become images on first use
//! (sRGB for colour, linear for normal maps). Entities hidden by the era
//! (`Era::hidden_entities`) are not drawn.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::light::{GlobalAmbientLight, NotShadowCaster};
use bevy::prelude::*;
use gc_core::rules::{Era, Rules};
use gc_scene::GalaxyScene;

use crate::camera::OrbitCamera;
use crate::convert::{
    self, add_tangents, image_from_texture, look, looks_like_normal_map, mesh_from_part, standard_material,
};
use crate::game::Play;
use crate::layout::{MapLayout, layout};
use crate::ui::UiState;

/// The galaxy as loaded at start-up.
#[derive(Resource, Clone)]
pub struct Galaxy {
    /// The scene from the install, `None` when it could not be loaded.
    pub scene: Option<Arc<GalaxyScene>>,
    /// Why not, shown in the interface.
    pub error: Option<String>,
}

impl Galaxy {
    /// Loads `gal/gal1.lvl` through [`gc_scene::load_galaxy_from_install`].
    pub fn load() -> Self {
        let started = std::time::Instant::now();
        match gc_scene::load_galaxy_from_install() {
            Ok(scene) => {
                info!(
                    "galaxy scene: {} nodes, {} props, {} models, {} textures in {:.2?}",
                    scene.nodes.len(),
                    scene.props.len(),
                    scene.models.len(),
                    scene.textures.len(),
                    started.elapsed()
                );
                Galaxy { scene: Some(Arc::new(scene)), error: None }
            }
            Err(e) => {
                warn!("galaxy scene not loaded ({e}); drawing placeholder spheres");
                Galaxy { scene: None, error: Some(e.to_string()) }
            }
        }
    }
}

/// The rules, or why they could not be loaded.
#[derive(Resource, Clone)]
pub struct Rulebook(pub Result<Arc<Rules>, String>);

/// Marks every entity of the built map, despawned on rebuild.
#[derive(Component)]
pub struct MapEntity;

/// The era the map was built for.
#[derive(Resource, Default)]
pub struct BuiltFor(pub Option<String>);

/// One uploaded part of a model.
#[derive(Clone)]
struct PartAsset {
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
}

/// Uploaded models and textures, kept across rebuilds.
#[derive(Resource, Default)]
pub struct ModelCache {
    models: HashMap<String, Vec<PartAsset>>,
    images: HashMap<(String, bool), Option<Handle<Image>>>,
    /// Materials whose texture scrolls, with their speed in UV units per second.
    scrolling: Vec<(Handle<StandardMaterial>, Vec2)>,
    placeholder: Option<PlaceholderAssets>,
}

#[derive(Clone)]
struct PlaceholderAssets {
    sphere: Handle<Mesh>,
    stars: Handle<Mesh>,
    star_material: Handle<StandardMaterial>,
    deep_space: Handle<StandardMaterial>,
}

impl ModelCache {
    fn image(
        &mut self,
        scene: &GalaxyScene,
        images: &mut Assets<Image>,
        name: &str,
        srgb: bool,
    ) -> Option<Handle<Image>> {
        let key = (name.to_ascii_lowercase(), srgb);
        if let Some(h) = self.images.get(&key) {
            return h.clone();
        }
        let handle = match scene.textures.get(&key.0) {
            Some(tex) => match image_from_texture(tex, srgb) {
                Ok(img) => Some(images.add(img)),
                Err(e) => {
                    warn!("texture {name}: {e}");
                    None
                }
            },
            None => {
                warn!("texture {name} is not in the scene");
                None
            }
        };
        self.images.insert(key, handle.clone());
        handle
    }

    /// Uploads a model's parts once; parts that cannot be converted are skipped.
    fn model(
        &mut self,
        scene: &GalaxyScene,
        name: &str,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Vec<PartAsset> {
        if let Some(parts) = self.models.get(name) {
            return parts.clone();
        }
        let mut parts = Vec::new();
        if let Some(model) = scene.models.get(name) {
            for (i, part) in model.parts.iter().enumerate() {
                let mut mesh = match mesh_from_part(part) {
                    Ok(m) => m,
                    Err(e) => {
                        warn!("model {name} part {i}: {e}");
                        continue;
                    }
                };
                let l = look(&part.material);
                let texture = part.material.texture.as_deref().and_then(|t| self.image(scene, images, t, true));
                let normal = part
                    .material
                    .normal_map
                    .as_deref()
                    .filter(|t| scene.textures.get(&t.to_ascii_lowercase()).is_some_and(looks_like_normal_map))
                    .filter(|_| add_tangents(&mut mesh))
                    .and_then(|t| self.image(scene, images, t, false));
                let material = materials.add(standard_material(&l, texture, normal));
                if let Some(speed) = l.scroll {
                    self.scrolling.push((material.clone(), speed));
                }
                parts.push(PartAsset { mesh: meshes.add(mesh), material });
            }
        } else {
            warn!("model {name} is not in the scene");
        }
        self.models.insert(name.to_string(), parts.clone());
        parts
    }

    fn placeholder(
        &mut self,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
    ) -> PlaceholderAssets {
        self.placeholder
            .get_or_insert_with(|| PlaceholderAssets {
                sphere: meshes.add(Sphere::new(1.0).mesh().uv(48, 24)),
                stars: meshes.add(star_points(2500, 7)),
                star_material: materials.add(StandardMaterial {
                    base_color: Color::WHITE,
                    unlit: true,
                    ..Default::default()
                }),
                deep_space: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.5, 0.6, 0.8),
                    emissive: LinearRgba::rgb(0.15, 0.2, 0.35),
                    ..Default::default()
                }),
            })
            .clone()
    }
}

/// Points on a unit sphere for the placeholder sky (a small fixed
/// generator, so every run shows the same stars).
fn star_points(n: usize, seed: u64) -> Mesh {
    let mut s = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    let mut next = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 11) as f32 / (1u64 << 53) as f32
    };
    let mut positions = Vec::with_capacity(n);
    let mut colors = Vec::with_capacity(n);
    for _ in 0..n {
        let z = next() * 2.0 - 1.0;
        let a = next() * std::f32::consts::TAU;
        let r = (1.0 - z * z).max(0.0).sqrt();
        positions.push([r * a.cos(), z, r * a.sin()]);
        let b = 0.25 + next() * next() * 0.75;
        colors.push([b, b, b * (0.9 + next() * 0.2), 1.0]);
    }
    Mesh::new(bevy::mesh::PrimitiveTopology::PointList, bevy::asset::RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
}

/// A muted planet colour from its id, for the placeholder spheres.
fn placeholder_planet_color(id: &str) -> Color {
    let h = id.bytes().fold(2166136261u32, |h, b| (h ^ u32::from(b)).wrapping_mul(16777619));
    Color::hsl((h % 360) as f32, 0.35, 0.45)
}

/// The era whose map should be on screen: the game's, or the menu's choice.
fn wanted_era(play: Option<&Play>, ui: &UiState, rules: &Rulebook) -> Option<String> {
    if let Some(p) = play {
        return Some(p.state.era.clone());
    }
    let rules = rules.0.as_ref().ok()?;
    let era = ui.menu_era();
    if rules.eras.contains_key(&era) { Some(era) } else { rules.eras.keys().next().cloned() }
}

/// Rebuilds the map when the era to show changes.
#[allow(clippy::too_many_arguments)]
pub fn sync_scene(
    mut commands: Commands,
    play: Option<Res<Play>>,
    ui: Res<UiState>,
    rules: Res<Rulebook>,
    galaxy: Res<Galaxy>,
    mut built: ResMut<BuiltFor>,
    mut cache: ResMut<ModelCache>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    old: Query<Entity, With<MapEntity>>,
    mut cameras: Query<(&mut OrbitCamera, &mut Projection)>,
) {
    let Some(era_id) = wanted_era(play.as_deref(), &ui, &rules) else { return };
    if built.0.as_deref() == Some(era_id.as_str()) {
        return;
    }
    let Ok(rules) = rules.0.as_ref() else { return };
    let Some(era) = rules.era(&era_id) else { return };
    for e in &old {
        commands.entity(e).try_despawn();
    }
    let placeholder;
    let scene: &GalaxyScene = match &galaxy.scene {
        Some(s) => s,
        None => {
            placeholder = gc_scene::placeholder(&era.lanes);
            &placeholder
        }
    };
    let map = layout(scene, era);
    let mut far = map.extent * 30.0;
    if galaxy.scene.is_some() {
        far = far.max(spawn_real(&mut commands, scene, era, &mut cache, &mut meshes, &mut materials, &mut images));
    } else {
        spawn_placeholder(&mut commands, &map, era, &mut cache, &mut meshes, &mut materials);
    }
    for (mut orbit, mut projection) in &mut cameras {
        orbit.frame(&map);
        if let Projection::Perspective(p) = &mut *projection {
            p.near = (map.extent * 0.0005).clamp(0.01, 10.0);
            p.far = far;
        }
    }
    commands.insert_resource(map);
    built.0 = Some(era_id);
}

/// Spawns the real scene: every node and prop with a model, except the
/// era's hidden entities. Returns the far plane distance the sky needs.
fn spawn_real(
    commands: &mut Commands,
    scene: &GalaxyScene,
    era: &Era,
    cache: &mut ModelCache,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> f32 {
    let hidden: HashSet<String> = era.hidden_entities.iter().map(|s| s.to_ascii_lowercase()).collect();
    let mut far: f32 = 0.0;
    let mut place = |commands: &mut Commands, name: &str, model: &str, pose: &gc_scene::Pose| {
        let t = convert::pose_to_transform(pose);
        let sky = model.contains("sky");
        if let Some(m) = scene.models.get(model) {
            let reach = t.translation.length() + m.bounds[3] * t.scale.abs().max_element();
            if reach.is_finite() {
                far = far.max(reach * 2.5);
            }
        }
        let parts = cache.model(scene, model, meshes, materials, images);
        if parts.is_empty() {
            return;
        }
        commands.spawn((MapEntity, Name::new(name.to_string()), t, Visibility::default())).with_children(|c| {
            for p in parts {
                let mut e = c.spawn((Mesh3d(p.mesh), MeshMaterial3d(p.material), NotShadowCaster));
                if sky {
                    e.insert(bevy::camera::visibility::NoFrustumCulling);
                }
            }
        });
    };
    for node in scene.nodes.values() {
        if hidden.contains(&node.id.to_ascii_lowercase()) {
            continue;
        }
        if let Some(model) = &node.model {
            place(commands, &node.id, model, &node.pose);
        }
    }
    for prop in &scene.props {
        if hidden.contains(&prop.name.to_ascii_lowercase()) || hidden.contains(&prop.class.to_ascii_lowercase()) {
            continue;
        }
        if let Some(model) = &prop.model {
            place(commands, &prop.name, model, &prop.pose);
        }
    }
    // Sky models are self-lit art; make sure they are not shaded.
    for (name, parts) in &cache.models {
        if name.contains("sky") {
            for p in parts {
                if let Some(mut m) = materials.get_mut(&p.material) {
                    m.unlit = true;
                    m.cull_mode = None;
                    m.fog_enabled = false;
                }
            }
        }
    }
    spawn_lights(commands);
    far
}

/// Spheres for planets, small markers for deep space and a field of stars.
fn spawn_placeholder(
    commands: &mut Commands,
    map: &MapLayout,
    era: &Era,
    cache: &mut ModelCache,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    let assets = cache.placeholder(meshes, materials);
    for (id, spot) in &map.nodes {
        let material = if era.is_planet(id) {
            materials.add(StandardMaterial {
                base_color: placeholder_planet_color(id),
                perceptual_roughness: 0.8,
                ..Default::default()
            })
        } else {
            assets.deep_space.clone()
        };
        commands.spawn((
            MapEntity,
            Name::new(id.clone()),
            Mesh3d(assets.sphere.clone()),
            MeshMaterial3d(material),
            Transform::from_translation(spot.pos).with_scale(Vec3::splat(spot.radius)),
            NotShadowCaster,
        ));
    }
    commands.spawn((
        MapEntity,
        Name::new("stars"),
        Mesh3d(assets.stars.clone()),
        MeshMaterial3d(assets.star_material.clone()),
        Transform::from_translation(map.center).with_scale(Vec3::splat(map.extent * 12.0)),
        bevy::camera::visibility::NoFrustumCulling,
        NotShadowCaster,
    ));
    spawn_lights(commands);
}

fn spawn_lights(commands: &mut Commands) {
    commands.spawn((
        MapEntity,
        DirectionalLight { illuminance: 9_000.0, ..Default::default() },
        Transform::from_xyz(1.0, 0.8, 0.6).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.insert_resource(GlobalAmbientLight { brightness: 140.0, ..Default::default() });
}

/// Moves the scrolling cloud layers.
pub fn scroll_textures(time: Res<Time>, cache: Res<ModelCache>, mut materials: ResMut<Assets<StandardMaterial>>) {
    let t = time.elapsed_secs();
    for (handle, speed) in &cache.scrolling {
        if let Some(mut m) = materials.get_mut(handle) {
            m.uv_transform = convert::scroll_transform(*speed, t);
        }
    }
}

/// Model to draw a fleet of `team`: the era's fleet class resolved through
/// the scene's classes, else a model of that name.
pub fn fleet_model<'s>(scene: &'s GalaxyScene, era: &'s Era, team: gc_core::Team) -> Option<&'s str> {
    let class = &era.fleet_models[team.index()];
    scene
        .class_models
        .get(class)
        .filter(|m| scene.models.contains_key(*m))
        .map(String::as_str)
        .or_else(|| scene.models.contains_key(class).then_some(class.as_str()))
}

/// Spawns the meshes of `model` as children of `parent`; `false` when the
/// model has no drawable part.
#[allow(clippy::too_many_arguments)]
pub fn spawn_model_children(
    commands: &mut Commands,
    parent: Entity,
    scene: &GalaxyScene,
    model: &str,
    cache: &mut ModelCache,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> bool {
    let parts = cache.model(scene, model, meshes, materials, images);
    if parts.is_empty() {
        return false;
    }
    commands.entity(parent).with_children(|c| {
        for p in parts {
            c.spawn((Mesh3d(p.mesh), MeshMaterial3d(p.material), NotShadowCaster));
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::tests::tiny_rules;
    use gc_core::Team;

    #[test]
    fn fleet_models_resolve_by_class_then_name() {
        let rules = tiny_rules();
        let era = &rules.eras["cw"];
        let mut scene = GalaxyScene::default();
        assert_eq!(fleet_model(&scene, era, Team::One), None);
        scene.models.insert("gal_prp_assaultship".into(), gc_scene::Model::default());
        assert_eq!(fleet_model(&scene, era, Team::One), Some("gal_prp_assaultship"));
        scene.models.insert("cis_cap_fedcruiser_dome".into(), gc_scene::Model::default());
        scene.class_models.insert("gal_prp_fedcruiser".into(), "cis_cap_fedcruiser_dome".into());
        assert_eq!(fleet_model(&scene, era, Team::Two), Some("cis_cap_fedcruiser_dome"));
    }

    #[test]
    fn star_field_is_on_the_unit_sphere() {
        let mesh = star_points(100, 1);
        assert_eq!(mesh.count_vertices(), 100);
        if let Some(bevy::mesh::VertexAttributeValues::Float32x3(p)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
            assert!(p.iter().all(|v| (Vec3::from(*v).length() - 1.0).abs() < 1e-3));
        } else {
            panic!("no positions");
        }
    }
}
