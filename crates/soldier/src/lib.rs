//! The soldier rig, independent of any renderer: skinned models, the
//! animation skeleton, clips, a deterministic animator, the first-person
//! viewmodel and skeleton-fitted hitboxes.
//!
//! [`load_soldier`] reads a soldier class (`imp_inf_rifleman`) from the
//! player's install:
//!
//! - its third-person model (`GeometryName`) as a [`SkinnedModel`] in bind
//!   pose, bound to the `human_0` skeleton of `ingame.lvl` (31 joints,
//!   named through the model's `skel`, matched by [`zero_crc`] hash), or
//!   to the class's own `SkeletonName` skeleton (the droids' `bdroid` and
//!   `sbdroid`, from the side file);
//! - the third-person clips of `human_0` and `human_1` and the roles the
//!   [`Animator`] plays ([`ThirdPersonClips`]), with a droid's own bank
//!   layered over them ([`SoldierAsset::roles`] says which role plays
//!   which);
//! - its primary weapon's model with hardpoints (`hp_fire` muzzle), which
//!   hangs from the skeleton's `hp_weapons` joint;
//! - the first-person arms (`FirstPerson`, from `fpm/<side>/<file>.lvl`)
//!   bound to the `humanfp` skeleton, the `humanfp_rifle_*` clips and the
//!   weapon's `HighResGeometry` ([`FirstPersonAsset`], animated by a
//!   [`ViewmodelAnimator`]);
//! - [`HitboxRig`] capsules fitted to the third-person vertices, equal for
//!   every model or fitted to each ([`LoadSettings::hitboxes`]);
//! - for a gun built into the body (the B2's wrist blaster), its fire
//!   point ([`BodyFirePoint`]);
//! - every texture those models use.
//!
//! # Space
//!
//! Scene space, as `gc_scene`: right-handed, +Y up, metres, which is the
//! game's own space (`swbf_assets::model::gltf`). The model origin is the
//! capsule bottom (between the feet, on the ground); soldiers face +Z, so
//! their right is -X and their left +X. Transforms
//! are [`Xform`]s (unit quaternion `[x, y, z, w]` and translation);
//! [`Xform::to_pose`] gives a `gc_scene::Pose`, [`Xform::to_mat4`] a
//! column-major matrix.
//!
//! Handedness: every soldier holds its rifle in `bone_r_hand` (`hp_weapons`
//! hangs from it), and that hand sits at -X; the first-person right arm and
//! weapon also sit at -X while `hp_camera` looks along +Z. With +Y up and a
//! right-handed frame, a viewer looking along +Z has -X on their right, so
//! soldiers are right-handed and the first-person weapon is on the right of
//! the screen, as in the game. The install test `handedness` pins this.
//!
//! # Using it in a renderer
//!
//! Build one skinned mesh per [`SkinnedPart`] with its joints and weights
//! and a skin over [`Skeleton::joints`] (parents first, inverse bind
//! matrices in [`Joint::inverse_bind`]). Every frame, run
//! [`Animator::update`] and write [`Animator::local_pose`] into the joint
//! entities (they are parent-relative), or [`Animator::model_pose`] when the
//! joints are flat. The weapon is a child of the `hp_weapons` joint
//! ([`WeaponModel::attach_joint`]) with no offset; its muzzle is
//! [`WeaponModel::muzzle`]. For hits, [`HitboxRig::pose`] with the model
//! pose and the soldier's world placement, then [`PosedHitboxes::raycast`].

pub mod animator;
pub mod clips;
pub mod firepoint;
pub mod hitbox;
mod load;
pub mod math;
pub mod measure;
pub mod mesh;
pub mod skeleton;
pub mod space;
pub mod viewmodel;

use std::collections::BTreeMap;
use std::path::PathBuf;

pub use animator::{Animator, AnimatorConfig, KeyJoints, LayerWeights, SoldierMotion, ThirdPersonRig};
pub use clips::{
    Clip, ClipId, ClipLibrary, FirstPersonClips, JointTrack, RoleClip, RoleSource, ThirdPersonClips, Translations,
};
pub use firepoint::BodyFirePoint;
pub use hitbox::{
    Capsule, FitReport, HitboxRig, HitboxRule, PosedHitboxes, RayHit, WorldCapsule, Zone, ZoneMultipliers, ray_capsule,
};
pub use load::{
    LoadSettings, SourceFiles, first_person_file, load_soldier, load_soldier_from, load_soldier_from_install,
    load_soldier_from_install_with, load_soldier_from_with, load_soldier_with, side_file,
};
pub use math::Xform;
pub use mesh::{SkinnedModel, SkinnedPart};
pub use skeleton::{Joint, Skeleton};
pub use swbf_assets::anim::zero_crc;
pub use viewmodel::{FirstPersonRig, ViewmodelAnimator, ViewmodelConfig, ViewmodelMotion};

/// Errors from loading a soldier. Bad data never panics.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no Battlefront II install found; set {} to the folder that holds GameData", swbf_assets::install::ENV_VAR)]
    NoInstall,
    #[error("reading {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    /// A level file or an asset in it does not decode.
    #[error("{0}")]
    Format(String),
    /// The class is unknown or not a soldier.
    #[error("class {0}: {1}")]
    Class(String, String),
    /// Something the soldier needs is not in its files.
    #[error("missing {0}")]
    Missing(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// A point on a weapon model (`hp_fire`, `hp_active`, ...).
#[derive(Debug, Clone, PartialEq)]
pub struct Hardpoint {
    pub name: String,
    /// In the weapon's model space.
    pub transform: Xform,
}

/// A weapon model and its hardpoints.
#[derive(Debug, Clone)]
pub struct WeaponModel {
    /// The weapon class (`imp_weap_inf_rifle`).
    pub class: String,
    /// Rigid parts in the weapon's model space (forward +Z).
    pub model: gc_scene::Model,
    pub hardpoints: Vec<Hardpoint>,
    /// Index in [`WeaponModel::hardpoints`] of the weapon's `FirePointName`
    /// (default `hp_fire`).
    pub fire_point: Option<usize>,
    /// The joint of the skeleton it is drawn with (`hp_weapons`) that it
    /// hangs from, with no offset.
    pub attach_joint: Option<usize>,
}

/// The first-person viewmodel: arms, their rig, and the high-resolution weapon.
#[derive(Debug, Clone)]
pub struct FirstPersonAsset {
    /// The arms, bound to [`FirstPersonRig::skeleton`] (rigid segments:
    /// one joint per vertex).
    pub model: SkinnedModel,
    pub rig: FirstPersonRig,
    /// The weapon's `HighResGeometry`, hanging from the rig's `hp_weapons`.
    pub weapon: Option<WeaponModel>,
    /// Where each first-person role's clip comes from (a droid's own
    /// first-person bank or `humanfp`).
    pub roles: Vec<RoleClip>,
}

/// Everything needed to draw, animate and hit one soldier class.
#[derive(Debug, Clone)]
pub struct SoldierAsset {
    /// The class name (`imp_inf_rifleman`).
    pub class: String,
    /// The class's properties (health, speeds, weapons, cameras).
    pub odf: swbf_assets::odf::SoldierClass,
    /// The third-person model, bound to [`ThirdPersonRig::skeleton`].
    pub model: SkinnedModel,
    pub rig: ThirdPersonRig,
    /// Where each third-person role's clip comes from: the class's own
    /// bank, or a human clip it falls back on (droids, see
    /// [`load_soldier_from_with`]).
    pub roles: Vec<RoleClip>,
    pub hitboxes: HitboxRig,
    /// What the per-model hitbox fit chose and measured
    /// ([`HitboxRule::Model`]; `None` for equal hitboxes).
    pub hitbox_fit: Option<FitReport>,
    /// The primary weapon's third-person model.
    pub weapon: Option<WeaponModel>,
    /// For a class whose gun is part of its body (no weapon model: the
    /// B2's wrist blaster), the point its bolts leave from.
    pub body_fire_point: Option<BodyFirePoint>,
    pub first_person: Option<FirstPersonAsset>,
    /// Textures by key (the lowercased file stem), as the materials name them.
    pub textures: BTreeMap<String, gc_scene::Texture>,
    /// Problems that did not stop the load.
    pub warnings: Vec<String>,
}
