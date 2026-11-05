//! A battle map, independent of any renderer or physics engine.
//!
//! [`load_battle`] runs a mission script (`tat2g_con`) with
//! [`gc_data::mission::load_mission`] and loads what it reads: the world
//! file's always-loaded layers plus the mission's sub-levels (for conquest,
//! `tat2_con` and its `tat2_turrets`), `ingame.lvl` (the shared `com_*`
//! classes and models) and the side files' unit classes. The result is a
//! [`BattleScene`] with four parts:
//!
//! 1. [`RenderData`]: the terrain mesh with its layer textures, blend weights
//!    and baked light; every placed instance with the model its class names
//!    (`GeometryName`, through the `BASE` chain and LOD groups), posed with
//!    its skeleton; the sky dome; every texture those name, decoded to RGBA8.
//!    Models, materials, textures and poses are [`gc_scene`]'s types.
//! 2. [`Collider`]s in world space: the terrain heightfield, and every
//!    instance's collision meshes and primitives (`swbf_assets::collision::build`
//!    with the class's collision properties merged over its `BASE` chain),
//!    placed by the instance pose, each tagged with what it [`Blocks`]
//!    (soldier movement, bullets, vehicles). AI barriers are kept apart as
//!    [`Barrier`]s: they only steer bots.
//! 3. Gameplay: [`CommandPost`]s with their capture and control volumes and
//!    spawn points, [`Region`]s (death regions marked), the AI planning graph
//!    ([`NavGraph`], soldier connections only), [`HintNode`]s, world bounds,
//!    the conquest rules and the teams.
//! 4. [`UnitData`] for every class the mission spawns: soldier, weapon,
//!    ordnance and explosion numbers from the typed ODF views, keyed by class
//!    name, with the team.
//!
//! [`test_arena`] builds a small synthetic scene with the same types, for
//! tests and tools that run without the install.
//!
//! # Space and units
//!
//! Metres and seconds. Right-handed, +Y up: the engine's own space, kept as
//! stored, the same as `swbf_assets::model::gltf` and [`gc_scene`]. Seen from
//! above with +X to the right, +Z points down the picture, as on the game's
//! map texture (`tat2_map`). A model point `p` of an instance lands at
//! `instance.pose.apply(p)`. Headings (`yaw`) are radians about +Y, 0 facing
//! +Z and positive turning toward +X (`atan2(forward.x, forward.z)`). Models
//! face their local +Z.
//!
//! # Defaults that are inferred, not stored
//!
//! - Collision masks of shapes without a `MASK` (see
//!   `swbf_assets::collision::effective_masks`): meshes block everything,
//!   primitives everything but ordnance unless the model has no mesh.
//! - Stat fields that no class of a chain sets get a default listed in
//!   [`SoldierStats::defaulted`] / [`WeaponStats::defaulted`].
//! - Instances of the invisible collision classes (`com_inv_col_*`) are not
//!   drawn ([`PlacedInstance::visible`] is false); their models are a single
//!   untextured quad the game does not show.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use gc_scene::{Material, MeshPart, Model, Pose, Texture};
pub use swbf_assets::collision::Mask;
pub use swbf_assets::terrain::Heightfield;

mod arena;
mod assets;
pub mod check;
mod convert;
pub mod geom;
mod load;
mod units;
mod wreck;

pub use arena::{test_arena, test_arena_cw};
pub use check::CheckReport;
pub use geom::Aabb;
pub use units::{
    BoltLook, ConquestRules, ExplosionStats, OrdnanceStats, SoldierStats, Team, TeamClass, UnitData, WeaponStats,
};
pub use wreck::{ChunkSpec, Wreck, WreckChunk, WreckExplosion, chunk_specs, load_wreck};

/// Errors from loading a battle. Bad data in a single asset is a warning in
/// [`BattleScene::warnings`]; only problems that leave no usable map are errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no Battlefront II install found; set {} to the folder that holds GameData", swbf_assets::install::ENV_VAR)]
    NoInstall,
    /// The mission script could not be loaded or run.
    #[error(transparent)]
    Mission(#[from] gc_data::mission::Error),
    /// The mission reads no world (map) file.
    #[error("mission {0} loads no world file")]
    NoWorld(String),
    /// A file the mission reads is not in the install.
    #[error("{0}: not found under the install's _lvl_pc folder")]
    MissingFile(String),
    #[error("reading {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    /// The world file is not a valid munged file or holds no world layer.
    #[error("{path}: {msg}")]
    Format { path: PathBuf, msg: String },
}

pub type Result<T> = std::result::Result<T, Error>;

/// What [`load_battle_with`] loads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadOptions {
    /// Build [`RenderData`] (models, terrain mesh). Off for headless use
    /// (bot simulations, servers): colliders and gameplay data are the same.
    pub render: bool,
    /// Decode textures (the slowest part of a load). Ignored without `render`.
    pub textures: bool,
}

impl Default for LoadOptions {
    fn default() -> Self {
        Self { render: true, textures: true }
    }
}

/// A battle map ready to play.
#[derive(Debug, Clone, Default)]
pub struct BattleScene {
    /// Mission script name (`tat2g_con`); `test_arena` for the synthetic map.
    pub mission: String,
    /// The map's own name (`tat2`).
    pub map: String,
    pub render: RenderData,
    /// Every collider in world space. The terrain heightfield, when the map
    /// has one, comes first.
    pub colliders: Vec<Collider>,
    /// AI barriers: ground rectangles bots do not path through. They block
    /// nothing physically.
    pub barriers: Vec<Barrier>,
    /// The posts the mission's conquest objective uses (`cp1 cp2 cp3 cp6
    /// cp7 cp8` on tat2), in the mission's order. When the mission names no
    /// posts, every post of the world.
    pub command_posts: Vec<CommandPost>,
    /// Posts placed in the world that the objective does not use (tat2's
    /// `jawa_cp`, team 3).
    pub other_posts: Vec<CommandPost>,
    /// Every region of the loaded layers.
    pub regions: Vec<Region>,
    pub nav: NavGraph,
    pub hints: Vec<HintNode>,
    /// The whole map: the terrain's extent (x, z) and every collider's height
    /// range (y).
    pub bounds: Aabb,
    /// Where the fight happens: AI hubs, barriers, command posts, capture
    /// regions and spawn points, padded by 10 m. Backdrop buildings lie
    /// outside it.
    pub play_area: Aabb,
    /// Teams in the mission's order (team 1 attacks on tat2g_con).
    pub teams: Vec<Team>,
    /// Stats of every class the teams spawn (heroes and locals included),
    /// keyed by lowercase class name.
    pub units: BTreeMap<String, UnitData>,
    pub conquest: ConquestRules,
    /// How long the load took, per stage.
    pub timings: LoadTimings,
    /// Problems that did not stop the load: assets that failed to decode,
    /// classes that could not be read, links that did not resolve.
    pub warnings: Vec<String>,
}

impl BattleScene {
    /// The stats of a class (case-insensitive).
    pub fn unit(&self, class: &str) -> Option<&UnitData> {
        self.units.get(&class.to_ascii_lowercase())
    }

    /// The classes of one team, in the mission's order.
    pub fn units_of_team(&self, team: i32) -> impl Iterator<Item = &UnitData> {
        let classes: Vec<String> = self
            .teams
            .iter()
            .filter(|t| t.id == team)
            .flat_map(|t| t.classes.iter().map(|c| c.class.to_ascii_lowercase()).chain(t.hero.iter().cloned()))
            .collect();
        classes.into_iter().filter_map(move |c| self.units.get(&c.to_ascii_lowercase()))
    }

    /// A team by number.
    pub fn team(&self, id: i32) -> Option<&Team> {
        self.teams.iter().find(|t| t.id == id)
    }

    /// A command post by name (case-insensitive), among the objective's posts.
    pub fn command_post(&self, name: &str) -> Option<&CommandPost> {
        self.command_posts.iter().find(|c| c.name.eq_ignore_ascii_case(name))
    }

    /// The terrain collider's heightfield, if the map has ground.
    pub fn heightfield(&self) -> Option<&Heightfield> {
        self.colliders.iter().find_map(|c| match &c.shape {
            Shape::HeightField(h) => Some(h),
            _ => None,
        })
    }

    /// Ground height (terrain only) at world x, z; 0 without terrain. Outside
    /// the terrain the edge height is used.
    pub fn ground_height(&self, x: f32, z: f32) -> f32 {
        self.heightfield().map_or(0.0, |h| geom::heightfield_height(h, x, z))
    }

    /// Colliders blocking `what` whose bounds overlap `aabb`.
    pub fn colliders_in<'a>(&'a self, aabb: &'a Aabb, what: Blocks) -> impl Iterator<Item = &'a Collider> + 'a {
        self.colliders.iter().filter(move |c| c.blocks.intersects(what) && c.aabb.intersects(aabb))
    }

    /// The first collider blocking `what` hit by the ray `origin + t * dir`
    /// with `0 <= t <= max_t`: `(t, index into colliders)`. A linear scan
    /// with bounds tests, for tools and tests; a physics engine's query is
    /// faster at run time.
    pub fn raycast(&self, origin: [f32; 3], dir: [f32; 3], max_t: f32, what: Blocks) -> Option<(f32, usize)> {
        let mut best: Option<(f32, usize)> = None;
        for (i, c) in self.colliders.iter().enumerate().filter(|(_, c)| c.blocks.intersects(what)) {
            let limit = best.map_or(max_t, |b| b.0);
            if let Some(t) = c.raycast(origin, dir, limit)
                && best.is_none_or(|b| t < b.0)
            {
                best = Some((t, i));
            }
        }
        best
    }

    /// Every floor height a soldier could stand on along the vertical line
    /// through `x, z` (ground, mesh floors, primitive tops), sorted bottom up.
    pub fn floors_at(&self, x: f32, z: f32) -> Vec<f32> {
        let mut f: Vec<f32> =
            self.colliders.iter().filter(|c| c.blocks.soldier).flat_map(|c| c.floors_at(x, z)).collect();
        f.retain(|v| v.is_finite());
        f.sort_by(f32::total_cmp);
        f.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
        f
    }

    /// The highest floor at or below `y` on the vertical through `x, z`.
    pub fn floor_below(&self, x: f32, z: f32, y: f32) -> Option<f32> {
        self.floors_at(x, z).into_iter().rev().find(|&f| f <= y)
    }

    /// True when a standing soldier (feet at `feet`, capsule `radius` and
    /// `height`, stepping over `step`) touches no soldier-blocking collider.
    pub fn is_clear(&self, feet: [f32; 3], radius: f32, height: f32, step: f32) -> bool {
        let reach = Aabb::new(
            [feet[0] - radius, feet[1], feet[2] - radius],
            [feet[0] + radius, feet[1] + height, feet[2] + radius],
        );
        self.colliders_in(&reach, Blocks::SOLDIER).all(|c| !c.overlaps_capsule(feet, radius, height, step))
    }
}

/// Wall-clock time of each load stage.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LoadTimings {
    /// Running the mission script.
    pub mission: Duration,
    /// Reading the files from disk.
    pub read: Duration,
    /// Indexing assets and classes, decoding the world layers and terrain.
    pub index: Duration,
    /// Models and terrain mesh.
    pub models: Duration,
    /// Texture decoding.
    pub textures: Duration,
    /// Collision building and placement.
    pub colliders: Duration,
    /// Command posts, regions, AI graph, hints and unit stats.
    pub gameplay: Duration,
    pub total: Duration,
}

/// Everything a renderer draws.
#[derive(Debug, Clone, Default)]
pub struct RenderData {
    pub terrain: Option<TerrainRender>,
    /// Every placed instance of the loaded layers, in layer order.
    pub instances: Vec<PlacedInstance>,
    /// Models by name (lowercase), posed into model space with their
    /// skeletons (see [`gc_scene::Model`]).
    pub models: BTreeMap<String, Model>,
    /// The sky dome model(s) (keys of [`RenderData::models`]). Draw them
    /// centred on the camera, behind everything, as the game draws sky domes.
    pub sky: Vec<String>,
    /// Textures by lowercase name without extension, RGBA8, mip 0.
    pub textures: BTreeMap<String, Texture>,
    /// Models named by a class or the sky that no loaded file holds or that
    /// failed to decode.
    pub missing_models: BTreeSet<String>,
    /// Textures named by a model or the terrain that no loaded file holds or
    /// that failed to decode.
    pub missing_textures: BTreeSet<String>,
}

impl RenderData {
    /// The model an instance draws, if any.
    pub fn model_of(&self, instance: &PlacedInstance) -> Option<&Model> {
        instance.model.as_ref().and_then(|m| self.models.get(m))
    }
}

/// An object placed in the world.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedInstance {
    /// Instance name (`cp1`, `tat2_bldg_medium1_12`...).
    pub name: String,
    /// Entity class (`com_bldg_controlzone`).
    pub class: String,
    /// The world layer it was placed by (`tat2`, `tat2_con`...).
    pub layer: String,
    pub pose: Pose,
    /// Key of [`RenderData::models`], when the class names a loaded model.
    pub model: Option<String>,
    /// False for objects the game does not draw (see the crate docs).
    pub visible: bool,
    /// `Team` property (0 neutral, 1/2 armies, 3+ locals), when set.
    pub team: Option<u32>,
}

/// The ground mesh with what its shader needs. Vertex arrays run in parallel.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TerrainRender {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// 0..1 across the whole terrain, for blend, light or overview maps.
    /// Layer textures repeat on their own scale: [`TerrainLayer::uv`].
    pub uvs: Vec<[f32; 2]>,
    /// `layers.len()` bytes per vertex: the weight of each layer, 0..255,
    /// summing to 255.
    pub weights: Vec<u8>,
    /// Baked vertex light, RGB: what the game draws the ground with
    /// (multiply the blended layer colour by it, 255 = white).
    pub light: Vec<[u8; 3]>,
    /// Triangle list, counter-clockwise front faces. Holes under cut-outs
    /// are left open.
    pub indices: Vec<u32>,
    pub layers: Vec<TerrainLayer>,
    /// The terrain-wide detail texture (key of [`RenderData::textures`]).
    pub detail_texture: Option<String>,
}

/// One texture layer of the terrain.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainLayer {
    /// The texture name as stored (`LTEX`); may be empty for unused slots.
    pub name: String,
    /// Key of [`RenderData::textures`], when loaded.
    pub texture: Option<String>,
    /// Per-layer detail texture key, when set and loaded.
    pub detail: Option<String>,
    /// World units per texture repeat.
    pub scale: f32,
}

impl TerrainLayer {
    /// Texture coordinates of a world point: a top-down projection repeating
    /// every [`TerrainLayer::scale`] metres, the game's projection
    /// (`swbf_assets::terrain::Layer::uv`).
    pub fn uv(&self, p: [f32; 3]) -> [f32; 2] {
        let s = if self.scale.is_finite() && self.scale != 0.0 { self.scale } else { 1.0 };
        [p[0] / s, p[2] / s]
    }
}

/// What a collider stops.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Blocks {
    /// Soldier movement (the character controller).
    pub soldier: bool,
    /// Bolts, bullets and grenades (hitscan traces and projectiles).
    pub bullet: bool,
    /// Ground vehicles.
    pub vehicle: bool,
}

impl Blocks {
    pub const NONE: Blocks = Blocks { soldier: false, bullet: false, vehicle: false };
    pub const SOLDIER: Blocks = Blocks { soldier: true, bullet: false, vehicle: false };
    pub const BULLET: Blocks = Blocks { soldier: false, bullet: true, vehicle: false };
    pub const VEHICLE: Blocks = Blocks { soldier: false, bullet: false, vehicle: true };
    pub const ALL: Blocks = Blocks { soldier: true, bullet: true, vehicle: true };

    /// From a collision mask: `s` soldier, `o` ordnance, `v` vehicle.
    pub fn from_mask(m: Mask) -> Self {
        Blocks {
            soldier: m.intersects(Mask::SOLDIER),
            bullet: m.intersects(Mask::ORDNANCE),
            vehicle: m.intersects(Mask::VEHICLE),
        }
    }

    /// True when any mover of `other` is blocked here.
    pub fn intersects(self, other: Blocks) -> bool {
        (self.soldier && other.soldier) || (self.bullet && other.bullet) || (self.vehicle && other.vehicle)
    }

    pub fn any(self) -> bool {
        self.soldier || self.bullet || self.vehicle
    }
}

/// A collision shape in world space.
#[derive(Debug, Clone, PartialEq)]
pub struct Collider {
    pub shape: Shape,
    /// World placement of the shape's own frame: `world = pose.apply(local)`.
    /// The identity for [`Shape::TriMesh`] and [`Shape::HeightField`], whose
    /// data is already in world space. Always a proper rotation.
    pub pose: Pose,
    /// The effective collision mask (class overrides applied).
    pub mask: Mask,
    pub blocks: Blocks,
    pub owner: Owner,
    /// Primitive name (`p_collision3`) or the model name for a mesh;
    /// `terrain` for the ground.
    pub name: String,
    /// World-space bounds.
    pub aabb: Aabb,
}

/// What a collider belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Terrain,
    /// Index into [`RenderData::instances`].
    Instance(usize),
    /// Synthetic geometry ([`test_arena`]).
    Arena,
}

/// The geometry of a [`Collider`], in the collider's own frame.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// Triangles in world space, counter-clockwise seen from outside. Not
    /// necessarily closed: many building meshes are open shells.
    TriMesh {
        vertices: Vec<[f32; 3]>,
        triangles: Vec<[u32; 3]>,
    },
    /// Half extents along the local axes.
    Cuboid {
        half_extents: [f32; 3],
    },
    Ball {
        radius: f32,
    },
    /// Axis along local +Y, centred on the origin.
    Cylinder {
        half_height: f32,
        radius: f32,
    },
    /// The ground, in world space. Cells marked as holes have no ground.
    HeightField(Heightfield),
}

/// An AI barrier: a ground rectangle the classes in `classes` do not path through.
#[derive(Debug, Clone, PartialEq)]
pub struct Barrier {
    pub name: String,
    /// Centre and orientation (a proper rotation about +Y).
    pub pose: Pose,
    /// Half extents along the local X and Z axes.
    pub half_extents: [f32; 2],
    /// Plan class bits (`swbf_assets::world::plan::CLASS_*`: 1 soldier,
    /// 2 hover, 4 small, 8 medium, 16 huge, 32 flyer).
    pub classes: u32,
    /// Corners on the ground (x, z), in order around the rectangle.
    pub corners: [[f32; 2]; 4],
}

impl Barrier {
    /// True when soldiers are kept out.
    pub fn blocks_soldiers(&self) -> bool {
        self.classes & swbf_assets::world::plan::CLASS_SOLDIER != 0
    }

    /// True when the world x, z lies inside the rectangle.
    pub fn contains_xz(&self, x: f32, z: f32) -> bool {
        let l = geom::inverse_apply(&self.pose, [x, self.pose.translation[1], z]);
        l[0].abs() <= self.half_extents[0] && l[2].abs() <= self.half_extents[1]
    }
}

/// A command post.
#[derive(Debug, Clone, PartialEq)]
pub struct CommandPost {
    /// Instance name (`cp1`): what mission scripts call it.
    pub name: String,
    pub class: String,
    pub label: Option<String>,
    /// Starting owner: 0 neutral, 1 and 2 the armies, 3+ locals.
    pub team: u32,
    pub pose: Pose,
    /// The capture region: standing in it captures the post.
    pub capture: Option<Volume>,
    /// The control region (wider; meaning not verified).
    pub control: Option<Volume>,
    /// Where the post's owners spawn: the nodes of its spawn path.
    pub spawns: Vec<SpawnPoint>,
    /// Index into [`RenderData::instances`].
    pub instance: Option<usize>,
    /// Seconds for one soldier to capture it when neutral (`CaptureTime` of
    /// its class chain); `None` until read.
    pub capture_time: Option<f32>,
    /// Seconds for one soldier to neutralise it (`NeutralizeTime`, a name
    /// recovered from its hash); `None` until read.
    pub neutralize_time: Option<f32>,
    /// The hologram model its class names (`HoloOdf`'s geometry), key of
    /// [`RenderData::models`] when loaded; `None` when the hologram class
    /// names none (retail `com_holo_controlzone` has no `GeometryName`: the
    /// engine draws the team icon as the hologram).
    pub holo_model: Option<String>,
    /// The team icons its class lists (`com_icon_imperial empire`), the
    /// models the hologram shows per side; keys of [`RenderData::models`]
    /// when loaded with render data.
    pub team_icons: Vec<PostIcon>,
}

/// One team icon of a command post class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostIcon {
    /// The side word after the model name (`empire`, `alliance`), lowercase.
    pub side: String,
    /// The model (`com_icon_imperial`), lowercase.
    pub model: String,
}

/// A spawn point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpawnPoint {
    /// Feet position, on the floor: the stored path node dropped onto the
    /// highest floor at most [`SPAWN_SNAP_UP`] above it (some nodes sit at
    /// y = 0 under a raised floor, as in tat2's cantina).
    pub position: [f32; 3],
    /// The path node's height as stored.
    pub stored_y: f32,
    /// Facing (radians about +Y, 0 = +Z, positive toward +X).
    pub yaw: f32,
}

/// A volume: capture zones, death zones, sound spaces.
#[derive(Debug, Clone, PartialEq)]
pub struct Volume {
    /// The region's name (`cp1_capture`, `deathregion`...).
    pub name: String,
    pub shape: VolumeShape,
    pub pose: Pose,
}

/// The shape of a [`Volume`] in its own frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VolumeShape {
    Box {
        half_extents: [f32; 3],
    },
    Sphere {
        radius: f32,
    },
    /// Axis along local +Y.
    Cylinder {
        radius: f32,
        half_height: f32,
    },
}

impl Volume {
    /// True when the world point `p` is inside.
    pub fn contains(&self, p: [f32; 3]) -> bool {
        let l = geom::inverse_apply(&self.pose, p);
        match self.shape {
            VolumeShape::Box { half_extents: h } => (0..3).all(|i| l[i].abs() <= h[i]),
            VolumeShape::Sphere { radius } => geom::dot(l, l) <= radius * radius,
            VolumeShape::Cylinder { radius, half_height } => l[0].hypot(l[2]) <= radius && l[1].abs() <= half_height,
        }
    }

    /// World-space bounds.
    pub fn aabb(&self) -> Aabb {
        let h = match self.shape {
            VolumeShape::Box { half_extents } => half_extents,
            VolumeShape::Sphere { radius } => [radius; 3],
            VolumeShape::Cylinder { radius, half_height } => [radius, half_height, radius],
        };
        geom::box_aabb(&self.pose, h)
    }
}

/// What a region is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionKind {
    /// A command post's capture region.
    Capture,
    /// A command post's control region.
    Control,
    /// Entering it kills (`AddDeathRegion` in the mission, or a region
    /// named `deathregion`).
    Death,
    /// Ambient sound spaces and streams.
    Sound,
    Other,
}

/// A region of the world.
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    pub volume: Volume,
    pub kind: RegionKind,
    /// The editor label (`Region 4`).
    pub label: Option<String>,
    /// The layer it comes from.
    pub layer: String,
}

/// The AI planning graph: hubs (circles bots walk between) and the
/// connections soldiers may use.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NavGraph {
    pub hubs: Vec<NavHub>,
    /// Soldier-usable connections only.
    pub links: Vec<NavLink>,
}

/// How far above a spawn path node the loader looks for the floor to put
/// the spawn point on, metres.
pub const SPAWN_SNAP_UP: f32 = 0.6;

/// A hub of the planning graph.
#[derive(Debug, Clone, PartialEq)]
pub struct NavHub {
    pub name: String,
    /// As stored. The plan's heights are mostly about 0 even for hubs on
    /// roofs, walkways and decks: use [`NavHub::floor`] for where bots walk.
    pub position: [f32; 3],
    /// The height bots stand at: the lowest floor at or above the stored
    /// height (less half a metre) where a soldier fits (tested with a thin
    /// probe, see `check::HUB_PROBE`); the ground when none fits.
    pub floor: f32,
    /// Metres; a bot is "at" the hub anywhere inside.
    pub radius: f32,
}

/// A connection between two hubs.
#[derive(Debug, Clone, PartialEq)]
pub struct NavLink {
    pub name: String,
    /// Hub indices.
    pub from: usize,
    pub to: usize,
    /// Plan class bits (all the movers that may use it).
    pub classes: u32,
    /// Only from `from` to `to` (editor flag, not verified in game).
    pub one_way: bool,
    /// Needs a jump (editor flag, not verified in game).
    pub jump: bool,
    /// Needs a jet pack (editor flag, not verified in game).
    pub jet_jump: bool,
}

impl NavGraph {
    /// Hubs reachable from `hub` in one step, with the link index.
    pub fn neighbours(&self, hub: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.links.iter().enumerate().filter_map(move |(i, l)| {
            if l.from == hub {
                Some((i, l.to))
            } else if l.to == hub && !l.one_way {
                Some((i, l.from))
            } else {
                None
            }
        })
    }

    /// Where bots walk through hub `i`: its x, z at its floor height.
    pub fn walk_point(&self, i: usize) -> Option<[f32; 3]> {
        self.hubs.get(i).map(|h| [h.position[0], h.floor, h.position[2]])
    }

    /// The hub whose centre is nearest to `p` (horizontal distance).
    pub fn nearest_hub(&self, p: [f32; 3]) -> Option<usize> {
        let d = |h: &NavHub| (h.position[0] - p[0]).hypot(h.position[2] - p[2]);
        (0..self.hubs.len()).min_by(|&a, &b| d(&self.hubs[a]).total_cmp(&d(&self.hubs[b])))
    }
}

/// What a hint node tells bots (type names from the editor, not verified in game).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintKind {
    Snipe,
    Patrol,
    Cover,
    Access,
    JetJump,
    Mine,
    Land,
    Fly,
    Slice,
    VehicleCover,
    Unknown(u32),
}

impl HintKind {
    /// From the stored type number (0 snipe ... 9 vehicle cover).
    pub fn from_type(t: Option<u32>) -> Self {
        use HintKind::*;
        match t {
            Some(0) => Snipe,
            Some(1) => Patrol,
            Some(2) => Cover,
            Some(3) => Access,
            Some(4) => JetJump,
            Some(5) => Mine,
            Some(6) => Land,
            Some(7) => Fly,
            Some(8) => Slice,
            Some(9) => VehicleCover,
            Some(n) => Unknown(n),
            None => Unknown(u32::MAX),
        }
    }

    pub fn name(self) -> &'static str {
        use HintKind::*;
        match self {
            Snipe => "snipe",
            Patrol => "patrol",
            Cover => "cover",
            Access => "access",
            JetJump => "jetjump",
            Mine => "mine",
            Land => "land",
            Fly => "fly",
            Slice => "slice",
            VehicleCover => "vehiclecover",
            Unknown(_) => "unknown",
        }
    }
}

/// A hint node: a spot that tells bots where to take cover, snipe, ...
#[derive(Debug, Clone, PartialEq)]
pub struct HintNode {
    pub name: String,
    pub kind: HintKind,
    /// Position and facing (local +Z).
    pub pose: Pose,
    /// `Radius` property, when set.
    pub radius: Option<f32>,
    /// `Mode`, `PrimaryStance`, `SecondaryStance` properties as stored.
    pub mode: Option<String>,
    pub primary_stance: Option<String>,
    pub secondary_stance: Option<String>,
}

/// Load the battle of mission `mission` (`"tat2g_con"`) from `lvl_dir`
/// (`GameData/data/_lvl_pc`), with everything ([`LoadOptions::default`]).
pub fn load_battle(lvl_dir: &Path, mission: &str) -> Result<BattleScene> {
    load_battle_with(lvl_dir, mission, &LoadOptions::default())
}

/// [`load_battle`] with options.
pub fn load_battle_with(lvl_dir: &Path, mission: &str, options: &LoadOptions) -> Result<BattleScene> {
    load_battle_with_classes(lvl_dir, mission, options, &[])
}

/// [`load_battle_with`] plus soldier classes the mission does not add
/// (`cis_inf_marine`, the B1 with the E-5, on `tat2c_con`). Each class is
/// read from its side's file (`side/cis.lvl` for `cis_*`), which the
/// mission must load, and lands in [`BattleScene::units`] for the team of
/// that side; the teams' own class lists stay the mission's. A class that
/// cannot be placed is a warning. With no classes this is
/// [`load_battle_with`].
///
/// The extra classes are an argument rather than a [`LoadOptions`] field
/// so that the options keep their two-field literals in the crates that
/// build them.
pub fn load_battle_with_classes(
    lvl_dir: &Path,
    mission: &str,
    options: &LoadOptions,
    extra_classes: &[&str],
) -> Result<BattleScene> {
    let start = std::time::Instant::now();
    let setup = gc_data::mission::load_mission(lvl_dir, mission)?;
    let mission_time = start.elapsed();
    let mut scene = load::load(lvl_dir, &setup, options, extra_classes)?;
    scene.timings.mission = mission_time;
    scene.timings.total = start.elapsed();
    Ok(scene)
}

/// Load a battle from a mission that has already been run.
pub fn load_battle_from_setup(
    lvl_dir: &Path,
    setup: &gc_data::mission::MissionSetup,
    options: &LoadOptions,
) -> Result<BattleScene> {
    let start = std::time::Instant::now();
    let mut scene = load::load(lvl_dir, setup, options, &[])?;
    scene.timings.total = start.elapsed();
    Ok(scene)
}

/// [`load_battle`] on the install found by `swbf_assets::install::find`
/// (`SWBF2_DIR` or the default Steam location).
pub fn load_battle_from_install(mission: &str) -> Result<BattleScene> {
    let root = swbf_assets::install::find().ok_or(Error::NoInstall)?;
    load_battle(&swbf_assets::install::lvl_dir(&root), mission)
}
