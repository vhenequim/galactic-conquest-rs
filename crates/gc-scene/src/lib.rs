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
//!
//! # What becomes a node
//!
//! An instance is a *slot* when its name is `<other>_fleet<N>`,
//! `<other>_camera` or `<other>_camera_pos` for another instance named
//! `<other>`; it is attached to that instance. An instance that is not a
//! slot is a [`Node`] when it has slots or its class is [`MARKER_CLASS`]
//! (`gal_prp_camera_pos`, the deep-space markers). Everything else is a
//! [`Prop`]. In the retail `gal1.lvl` this makes every lane node of both
//! eras a node, plus a few nodes neither era uses: `dea` (the Death Star,
//! which has fleet slots and a camera) and some deep-space markers. So a
//! renderer should draw every node's model whether or not the era uses the
//! node, unless the era hides it by name (`Era::hidden_entities`, which
//! also names nodes such as `end` or `kam`).
//!
//! Fleet slots are ordered by their number `N`. In the retail world every
//! planet has `_fleet1` and `_fleet2`, placed with a team 1 and a team 2
//! ship class respectively. Some data quirks a renderer has to live with:
//! `kam_star` (a Galactic Civil War lane node) has no slots and no camera;
//! the markers `star17`, `star12`, `star15` and `star10` sit 37, 14, 10 and
//! 7 m from their own fleet slots and camera (which agree with each other);
//! Endor's slots sit by the gas giant `end_giant`, 3.5 m from the moon `end`.
//!
//! The marker class's `GeometryName` is `gal_prp_yavin`, but the game does
//! not draw markers (the node cameras share that class and would sit inside
//! a planet), so nodes and props of [`MARKER_CLASS`] get no model.
//!
//! # Cameras
//!
//! A camera pose looks along its local +Z (in the game and, after the
//! mirror, here too): `tat_camera`'s +Z points at Tatooine. Renderers whose
//! cameras look along -Z (Bevy) turn it half a turn about local Y.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

mod convert;
mod load;
pub mod world;

pub use convert::{mirror, pose_from_game};

/// Entity class of the deep-space markers and node cameras. It names a
/// model the game never draws for it (see the crate docs).
pub const MARKER_CLASS: &str = "gal_prp_camera_pos";

/// [`Prop::class`] of the sky dome, which is not a world instance but the
/// level's `sky_` `DomeModel`. The dome (`gal1_sky_dome`, radius about 8 m
/// while the nodes spread over about 450 m) is drawn centred on the camera
/// and behind everything, as the game draws sky domes; its pose is the
/// identity. The sky's `DomeInfo` also sets an `Angle` of -90 that is not
/// applied (its meaning is unconfirmed). The prop that spans the map is the
/// galaxy backdrop `gal_prp_galaxy` (radius about 400 m, slowly turning).
pub const SKY_DOME_CLASS: &str = "sky_dome";

/// Errors from loading the scene.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no Battlefront II install found; set {} to the folder that holds GameData", swbf_assets::install::ENV_VAR)]
    NoInstall,
    #[error("{0}")]
    Other(String),
    #[error("reading {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    /// The level file is not valid (bad chunks, no `wrld`, a malformed instance).
    #[error("{path}: {msg}")]
    Format { path: PathBuf, msg: String },
}

pub type Result<T> = std::result::Result<T, Error>;

/// A rigid placement: `p' = rotation * p + translation`, `rotation` row-major.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub rotation: [[f32; 3]; 3],
    pub translation: [f32; 3],
}

impl Pose {
    pub const IDENTITY: Self =
        Pose { rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], translation: [0.0; 3] };

    pub fn at(translation: [f32; 3]) -> Self {
        Pose { translation, ..Self::IDENTITY }
    }

    /// `rotation * p`.
    pub fn rotate(&self, p: [f32; 3]) -> [f32; 3] {
        let m = &self.rotation;
        std::array::from_fn(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2])
    }

    /// `rotation * p + translation`.
    pub fn apply(&self, p: [f32; 3]) -> [f32; 3] {
        let r = self.rotate(p);
        std::array::from_fn(|i| r[i] + self.translation[i])
    }

    /// `self * local`: `local` first, then `self` (a child pose inside this one).
    pub fn then(&self, local: &Pose) -> Pose {
        let (a, b) = (&self.rotation, &local.rotation);
        let rotation = std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()));
        Pose { rotation, translation: self.apply(local.translation) }
    }

    /// True when every number is finite.
    pub fn is_finite(&self) -> bool {
        self.rotation.iter().flatten().chain(&self.translation).all(|x| x.is_finite())
    }
}

/// The whole galaxy map.
#[derive(Debug, Clone, Default)]
pub struct GalaxyScene {
    /// Map nodes keyed by the rules' node id (`tat`, `kam`, `star12`, ...):
    /// every planet and deep-space node of both eras that the world places.
    pub nodes: BTreeMap<String, Node>,
    /// Everything else drawn on the map: the sky dome (class
    /// [`SKY_DOME_CLASS`]), the galaxy backdrop, decorations such as
    /// `end_giant`, systems (`tat_system`), the Tantive IV. Hidden per era
    /// by name (see `gc_core::rules::Era::hidden_entities`). The Death Star
    /// (`dea`) is a node, see the crate docs.
    pub props: Vec<Prop>,
    /// Models by name, already posed into model space (see [`Model`]).
    pub models: BTreeMap<String, Model>,
    /// Entity class name (an instance's type, e.g. `gal_prp_fedcruiser`) to
    /// model name (e.g. `cis_cap_fedcruiser_dome`), resolved through the
    /// classes' `GeometryName` and their base classes.
    pub class_models: BTreeMap<String, String>,
    /// Textures by name (lowercased), decoded to RGBA8.
    pub textures: BTreeMap<String, Texture>,
    /// World animations by name (`rotate`, `tilt`, `gal_rotate`, ...):
    /// planet spin and tilt, the galaxy backdrop's slow turn.
    pub animations: BTreeMap<String, Animation>,
    /// Which animation plays on which instance (`wrld/anmg`).
    pub animation_groups: Vec<AnimationGroup>,
    /// Models named by a class (or the sky) that the level does not hold
    /// or that failed to decode. Their classes draw nothing.
    pub missing_models: BTreeSet<String>,
    /// Textures named by a loaded model that the level does not hold or
    /// that failed to decode. The materials that use them have no texture
    /// there. In the retail data these are the planets' `*_nm` normal maps,
    /// which no level of the install contains.
    pub missing_textures: BTreeSet<String>,
    /// Problems that did not stop the load (an asset that failed to decode,
    /// a gap in a node's fleet slots, a duplicate instance name).
    pub warnings: Vec<String>,
}

impl GalaxyScene {
    /// The model drawn for an entity class, if any.
    pub fn model_for_class(&self, class: &str) -> Option<&Model> {
        self.class_models.get(class).and_then(|m| self.models.get(m))
    }

    /// The animations that play on an instance (node or prop name), with
    /// whether their group starts playing on its own.
    pub fn animations_of<'a>(&'a self, instance: &'a str) -> impl Iterator<Item = (&'a Animation, bool)> + 'a {
        self.animation_groups.iter().flat_map(move |g| {
            g.members
                .iter()
                .filter(move |(_, i)| i.eq_ignore_ascii_case(instance))
                .filter_map(move |(a, _)| self.animations.get(a).map(|a| (a, g.play_at_start)))
        })
    }
}

/// A world animation, already converted to this crate's space. Its pose at
/// a time is relative to the instance: draw at `instance_pose.then(&anim.sample(t))`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Animation {
    pub name: String,
    /// Seconds.
    pub duration: f32,
    pub looping: bool,
    /// Rotation keys: Euler angles in radians, applied as
    /// `Rx(x) * Ry(y) * Rz(z)` (column vectors, so Z turns first). The
    /// order is an assumption: every retail key turns about X and Y only,
    /// a fixed tilt about X and a spin about Y, so this spins a body about
    /// its tilted axis.
    pub rotation_keys: Vec<Key>,
    /// Offset keys (all zero in the retail data).
    pub position_keys: Vec<Key>,
}

/// One animation key.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Key {
    /// Seconds from the start.
    pub time: f32,
    pub value: [f32; 3],
}

impl Animation {
    /// The pose at `t` seconds, keys interpolated linearly. A looping
    /// animation wraps; others hold their first and last keys.
    pub fn sample(&self, t: f32) -> Pose {
        let t = if self.looping && self.duration > 0.0 { t.rem_euclid(self.duration) } else { t };
        let [x, y, z] = sample_keys(&self.rotation_keys, t);
        let (sx, cx) = x.sin_cos();
        let (sy, cy) = y.sin_cos();
        let (sz, cz) = z.sin_cos();
        let rx = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
        let ry = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
        let rz = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
        let r = |m| Pose { rotation: m, translation: [0.0; 3] };
        let rot = r(rx).then(&r(ry)).then(&r(rz));
        Pose { rotation: rot.rotation, translation: sample_keys(&self.position_keys, t) }
    }
}

fn sample_keys(keys: &[Key], t: f32) -> [f32; 3] {
    let (Some(first), Some(last)) = (keys.first(), keys.last()) else { return [0.0; 3] };
    if t <= first.time {
        return first.value;
    }
    if t >= last.time {
        return last.value;
    }
    for w in keys.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if t <= b.time {
            let span = b.time - a.time;
            let f = if span > 0.0 { (t - a.time) / span } else { 1.0 };
            return std::array::from_fn(|i| a.value[i] + (b.value[i] - a.value[i]) * f);
        }
    }
    last.value
}

/// A set of animations started together.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnimationGroup {
    pub name: String,
    /// The group plays from the start of the level.
    pub play_at_start: bool,
    /// (animation name, instance name). Some instances named here are not
    /// placed in the retail world (`ald`, `bes`, ...).
    pub members: Vec<(String, String)>,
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
///
/// Every model named by an entity class of the level (so the fleet models
/// of both eras, which no instance uses) or by its sky is loaded, posed
/// with its skeleton, plus every texture those models name (best stored
/// format, mip 0). Missing assets are listed in the scene, not errors.
pub fn load_galaxy(lvl_dir: &Path) -> Result<GalaxyScene> {
    let path = lvl_dir.join("gal").join("gal1.lvl");
    let bytes = std::fs::read(&path).map_err(|source| Error::Io { path: path.clone(), source })?;
    load::load_level(&bytes).map_err(|msg| Error::Format { path, msg })
}

/// Load a galaxy scene from the bytes of a level file shaped like `gal1.lvl`.
pub fn load_galaxy_from_bytes(bytes: &[u8]) -> Result<GalaxyScene> {
    load::load_level(bytes).map_err(|msg| Error::Format { path: PathBuf::from("<bytes>"), msg })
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
