//! The galaxy map scene, independent of any renderer.
//!
//! [`load_galaxy`] reads `gal/gal1.lvl` from the player's install: the world
//! instances (planets, deep-space nodes, fleet slots, cameras, decorations),
//! the entity classes that map an instance type to a model, the models and
//! the textures they use. A renderer turns a [`GalaxyScene`] into its own
//! meshes and images; nothing here depends on one.
//!
//! # Space
//!
//! Everything is right-handed with +Y up, the convention of glTF and Bevy.
//! The game's own space is left-handed; the loader mirrors X in positions,
//! normals and transforms (and reverses triangle winding), the same
//! conversion as `swbf_assets::model::gltf`. Units are the game's (meters).

use std::collections::BTreeMap;
use std::path::Path;

/// Errors from loading the scene.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no Battlefront II install found; set {} to the folder that holds GameData", swbf_assets::install::ENV_VAR)]
    NoInstall,
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// A rigid placement: `p' = rotation * p + translation`, `rotation` row-major.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub rotation: [[f32; 3]; 3],
    pub translation: [f32; 3],
}

impl Pose {
    pub const IDENTITY: Self = Pose { rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], translation: [0.0; 3] };

    pub fn at(translation: [f32; 3]) -> Self {
        Pose { translation, ..Self::IDENTITY }
    }
}

/// The whole galaxy map.
#[derive(Debug, Clone, Default)]
pub struct GalaxyScene {
    /// Map nodes keyed by the rules' node id (`tat`, `kam`, `star12`, ...):
    /// every planet and deep-space node of both eras that the world places.
    pub nodes: BTreeMap<String, Node>,
    /// Everything else drawn on the map: the sky dome, decorations such as
    /// `end_giant`, systems (`tat_system`), the Death Star. Hidden per era
    /// by name (see `gc_core::rules::Era::hidden_entities`).
    pub props: Vec<Prop>,
    /// Models by name, already posed into model space (see [`Model`]).
    pub models: BTreeMap<String, Model>,
    /// Entity class name (an instance's type, e.g. `gal_prp_fedcruiser`) to
    /// model name (e.g. `cis_cap_fedcruiser_dome`), resolved through the
    /// classes' `GeometryName` and their base classes.
    pub class_models: BTreeMap<String, String>,
    /// Textures by name (lowercased), decoded to RGBA8.
    pub textures: BTreeMap<String, Texture>,
}

impl GalaxyScene {
    /// The model drawn for an entity class, if any.
    pub fn model_for_class(&self, class: &str) -> Option<&Model> {
        self.class_models.get(class).and_then(|m| self.models.get(m))
    }
}

/// A map node.
#[derive(Debug, Clone)]
pub struct Node {
    pub id: String,
    /// Where the node sits (the instance named like the node).
    pub pose: Pose,
    /// Entity class of that instance (`gal_prp_tatooine`, or a marker class
    /// such as `gal_prp_camera_pos` for deep-space nodes).
    pub class: String,
    /// Model drawn at the node, if the class has one (planets do; deep-space
    /// markers usually do not).
    pub model: Option<String>,
    /// Fleet positions at this node, in instance order (`<id>_fleet1`, ...).
    pub fleet_slots: Vec<Pose>,
    /// Camera placement for focusing this node (`<id>_camera`), if any.
    pub camera: Option<Pose>,
}

/// A placed model that is not a map node.
#[derive(Debug, Clone)]
pub struct Prop {
    /// Instance name (`end_giant`, `tat_system`, ...).
    pub name: String,
    pub class: String,
    pub model: Option<String>,
    pub pose: Pose,
}

/// A model as a list of drawable parts in model space (right-handed).
#[derive(Debug, Clone, Default)]
pub struct Model {
    pub name: String,
    pub parts: Vec<MeshPart>,
    /// Bounding sphere `[center x, y, z, radius]` in model space.
    pub bounds: [f32; 4],
}

/// One draw call: triangles plus material.
#[derive(Debug, Clone, Default)]
pub struct MeshPart {
    pub positions: Vec<[f32; 3]>,
    /// Empty or one per vertex.
    pub normals: Vec<[f32; 3]>,
    /// Empty or one per vertex.
    pub uvs: Vec<[f32; 2]>,
    /// Vertex colours RGBA; empty or one per vertex.
    pub colors: Vec<[u8; 4]>,
    /// Triangle list, counter-clockwise front faces.
    pub indices: Vec<u32>,
    pub material: Material,
}

/// What a renderer needs to know about a part's look.
#[derive(Debug, Clone, Default)]
pub struct Material {
    /// Diffuse texture name (a key of [`GalaxyScene::textures`]).
    pub texture: Option<String>,
    /// Normal or bump map texture name, if any.
    pub normal_map: Option<String>,
    /// Diffuse colour RGBA multiplied with the texture.
    pub color: [u8; 4],
    /// Alpha-blended (clouds, atmospheres).
    pub transparent: bool,
    /// Additive blending (glows, engine trails).
    pub additive: bool,
    /// Cut-out alpha (hard edged).
    pub alpha_mask: bool,
    pub double_sided: bool,
    /// Self-lit.
    pub glow: bool,
    /// The texture scrolls (animated cloud layers); speed if known.
    pub scroll: Option<[f32; 2]>,
}

/// An RGBA8 image, top row first.
#[derive(Debug, Clone, Default)]
pub struct Texture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Load the galaxy map from `<lvl_dir>/gal/gal1.lvl`.
pub fn load_galaxy(_lvl_dir: &Path) -> Result<GalaxyScene> {
    Err(Error::Other("not implemented yet".into()))
}

/// Load the galaxy map from the install found by `swbf_assets::install::find`.
pub fn load_galaxy_from_install() -> Result<GalaxyScene> {
    let root = swbf_assets::install::find().ok_or(Error::NoInstall)?;
    load_galaxy(&swbf_assets::install::lvl_dir(&root))
}

/// A scene with no models: every node of `lanes` placed on a circle, so a
/// renderer can run without the install (tests, CI). Positions only.
pub fn placeholder(lanes: &BTreeMap<String, Vec<String>>) -> GalaxyScene {
    let n = lanes.len().max(1) as f32;
    let nodes = lanes
        .keys()
        .enumerate()
        .map(|(i, id)| {
            let a = i as f32 / n * std::f32::consts::TAU;
            let pose = Pose::at([a.cos() * 150.0, 0.0, a.sin() * 150.0]);
            let node = Node {
                id: id.clone(),
                pose,
                class: String::new(),
                model: None,
                fleet_slots: vec![Pose::at([pose.translation[0], 8.0, pose.translation[2]])],
                camera: None,
            };
            (id.clone(), node)
        })
        .collect();
    GalaxyScene { nodes, ..Default::default() }
}
