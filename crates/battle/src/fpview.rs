//! The real first-person viewmodel: a class's arms (the soldier crate's
//! `humanfp` rig, or a droid's own first-person bank) and high-resolution
//! rifle, animated by its [`ViewmodelAnimator`] (idle, run, sprint, air and
//! landing poses, reload, the shoot kick), drawn by the viewmodel camera.
//! It is the class of the soldier the camera looks through: yours (the
//! clone's DC-15A), or a followed soldier's, droids included (the B1's
//! `cis_1st_bdroid` with its E-5; the B2's `cis_1st_sbdroid`, arms only:
//! its gun is part of its arm). [`switch_viewmodel`] swaps the rig when the
//! class changes.
//!
//! The animator's [`ViewmodelAnimator::camera_space`] puts `hp_camera` at
//! the origin looking along +Z; the rig hangs under the viewmodel root
//! turned half a turn about Y, since Bevy cameras look along -Z.
//!
//! Aiming down sights moves the whole rig so the sight point
//! ([`ViewmodelTuning::sight`], in the rifle's model space: the rifle has
//! no sight hardpoint; one per first-person weapon,
//! [`crate::tuning::Tuning::viewmodel_for`]) sits on the screen centre at
//! [`ViewmodelTuning::eye_relief`] with the rifle pointing straight ahead,
//! worked out once from the aimed idle pose ([`ads_transform`]). The muzzle
//! flash hangs at the rifle's `hp_fire`, and [`ViewmodelMuzzle`] tells the
//! simulation where it is so bolt streaks leave from it.

use std::collections::BTreeMap;

use bevy::camera::visibility::RenderLayers;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use bevy::prelude::*;
use soldier::{SoldierAsset, ViewmodelAnimator, ViewmodelConfig, ViewmodelMotion, Xform};

use crate::TuningRes;
use crate::camera::{CameraView, ViewmodelCamera};
use crate::game::MatchRes;
use crate::level::{Map, MapData};
use crate::rig::{self, DrawOptions, RigMeshes};
use crate::tuning::{Tuning, ViewmodelTuning};
use crate::viewmodel::{MuzzleFlash, MuzzleLight, VIEWMODEL_LAYER, ViewmodelRoot, smoothstep};

/// Seconds off the ground before the arms play the jump.
pub const AIR_DELAY: f32 = 0.15;

/// The rig under the viewmodel root: turned to look along -Z.
#[derive(Component, Debug, Clone, Copy)]
pub struct FpFlip;

/// The first-person rig's state.
#[derive(Component, Debug, Clone)]
pub struct FpRig {
    /// The class whose arms these are.
    pub class: String,
    /// Shown when following a soldier of this class (the Clone Wars only:
    /// the GCW follow view has no view model).
    pub follow: bool,
    /// The first-person weapon model (`rep_1st_weap_inf_rifle`), the key of
    /// its view model tuning; `None` for arms with no gun (the B2).
    pub weapon: Option<String>,
    pub animator: ViewmodelAnimator,
    pub joints: Vec<Entity>,
    /// The root pose that lines the sight up, fully aimed.
    pub ads: Transform,
    /// `hp_weapons` and the muzzle in the rifle's space.
    pub weapon_joint: Option<usize>,
    pub muzzle: Option<Xform>,
    pub last_since_shot: f32,
}

/// The muzzle in the viewmodel camera's space after the last frame.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct ViewmodelMuzzle(pub Option<Vec3>);

/// The first-person rigs of every class that has one, built once.
#[derive(Resource, Clone, Default)]
pub struct FpAssets {
    pub rigs: BTreeMap<String, RigMeshes>,
    /// Followed soldiers show their own arms ([`MapData::follow_arms`]).
    pub follow: bool,
    pub flash_mesh: Handle<Mesh>,
    pub flash: Handle<StandardMaterial>,
    /// A class's own muzzle flash material and light colour, when bolts
    /// take their ordnance colour (the Clone Wars: the DC-15A's blue);
    /// otherwise every class flashes [`FpAssets::flash`]'s orange.
    pub flashes: BTreeMap<String, (Handle<StandardMaterial>, Color)>,
}

/// The orange of the GCW's view-model muzzle light.
const FLASH_LIGHT: Color = Color::srgb(1.0, 0.45, 0.25);

/// Half a turn about Y: the animator's camera space (looking along +Z)
/// into a Bevy camera's (looking along -Z).
pub fn flip() -> Transform {
    Transform::from_rotation(Quat::from_rotation_y(std::f32::consts::PI))
}

/// The root pose that puts `sight` (rifle space) on the view axis at
/// `eye_relief` in front of the eye with the rifle pointing along -Z,
/// given the rifle's placement in the root's frame.
pub fn ads_transform(weapon: &Transform, sight: Vec3, eye_relief: f32) -> Transform {
    let s = weapon.transform_point(sight);
    let f = (weapon.rotation * Vec3::Z).normalize_or(Vec3::NEG_Z);
    let rot = Quat::from_rotation_arc(f, Vec3::NEG_Z);
    let s2 = rot * s;
    Transform { rotation: rot, translation: Vec3::new(-s2.x, -s2.y, -eye_relief - s2.z), scale: Vec3::ONE }
}

impl FpRig {
    /// The view model tuning of its weapon.
    pub fn tuning<'a>(&self, t: &'a Tuning) -> &'a ViewmodelTuning {
        t.viewmodel_for(self.weapon.as_deref())
    }

    /// The viewmodel root's pose for an aim amount (0 hip, 1 aimed).
    pub fn root_pose(&self, ads: f32, t: &ViewmodelTuning) -> Transform {
        let hip = Transform::from_translation(Vec3::from(t.hip_offset));
        crate::viewmodel::blend(&hip, &self.ads, smoothstep(ads))
    }
}

/// The first-person weapon model's name of a class
/// (`rep_1st_weap_inf_rifle`), else its weapon class.
pub fn fp_weapon(asset: &SoldierAsset) -> Option<String> {
    let w = asset.first_person.as_ref()?.weapon.as_ref()?;
    let name = if w.model.name.is_empty() { &w.class } else { &w.model.name };
    Some(name.to_ascii_lowercase())
}

/// Builds every class's first-person rig and spawns the human's under the
/// viewmodel camera (none: the box rifle stands in, from
/// [`crate::camera::spawn_rig`]).
#[allow(clippy::too_many_arguments)]
pub fn spawn_viewmodel(
    mut commands: Commands,
    map: Option<Res<Map>>,
    tuning: Res<TuningRes>,
    cams: Query<Entity, With<ViewmodelCamera>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut bindposes: ResMut<Assets<SkinnedMeshInverseBindposes>>,
) {
    let Some(map) = map else { return };
    let Ok(cam) = cams.single() else { return };
    let mut fp_assets = FpAssets {
        rigs: BTreeMap::new(),
        follow: map.0.follow_arms(),
        flash_mesh: meshes.add(Sphere::new(0.5)),
        flash: materials.add(StandardMaterial {
            base_color: Color::srgb(1.0, 0.4, 0.2),
            emissive: LinearRgba::rgb(1.0, 0.35, 0.15) * 15_000.0,
            ..default()
        }),
        flashes: BTreeMap::new(),
    };
    let ordnance = crate::era::ordnance_bolts(map.0.era.as_ref());
    for (class, asset) in &map.0.class_assets {
        let Some(fp) = asset.first_person.as_ref() else { continue };
        let rig_meshes = rig::build(
            &fp.model,
            &fp.rig.skeleton,
            fp.weapon.as_ref(),
            &asset.textures,
            &mut meshes,
            &mut materials,
            &mut images,
            &mut bindposes,
        );
        info!("first person of {class}: weapon {:?}", fp_weapon(asset));
        if ordnance
            && let crate::combat::BoltLook::Ordnance { colour: [r, g, b], .. } =
                crate::combat::ordnance_look(map.0.scene.unit(class), class, &tuning.0)
        {
            let colour = Color::srgb_u8(r, g, b);
            let flash = materials.add(StandardMaterial {
                base_color: colour,
                emissive: colour.to_linear() * 15_000.0,
                ..default()
            });
            fp_assets.flashes.insert(class.clone(), (flash, colour));
        }
        fp_assets.rigs.insert(class.clone(), rig_meshes);
    }
    if map.0.player().is_some_and(|p| p.first_person.is_some()) {
        let layer = RenderLayers::layer(VIEWMODEL_LAYER);
        let root = commands.spawn((ViewmodelRoot, Transform::default(), Visibility::default(), layer)).id();
        commands.entity(cam).add_child(root);
        spawn_fp(&mut commands, root, &map.0, &map.0.player_class, &fp_assets, &tuning.0);
    }
    commands.insert_resource(fp_assets);
}

/// Spawns `class`'s arms and rifle under the viewmodel root and puts its
/// [`FpRig`] on the root. Returns false when the class has none.
fn spawn_fp(
    commands: &mut Commands,
    root: Entity,
    data: &MapData,
    class: &str,
    fp_assets: &FpAssets,
    tuning: &Tuning,
) -> bool {
    let (Some(asset), Some(rig_meshes)) = (data.class_asset(class), fp_assets.rigs.get(class)) else { return false };
    let Some(fp) = asset.first_person.as_ref() else { return false };
    let reload = data.scene.unit(&asset.class).and_then(|u| u.primary()).map_or(1.5, |w| w.reload_time);
    let mut animator =
        ViewmodelAnimator::new(ViewmodelConfig { reload_time: reload, run_speed: tuning.movement.run_speed });
    // The aimed idle pose (no kick, no sway) gives the ADS alignment.
    animator.update(&fp.rig, 0.0, &ViewmodelMotion { aiming: true, ..default() });
    let pose = animator.camera_space(&fp.rig);
    let weapon_joint = fp.weapon.as_ref().and_then(|w| w.attach_joint);
    let weapon = fp_weapon(asset);
    let vt = tuning.viewmodel_for(weapon.as_deref());
    let ads = match weapon_joint.and_then(|j| pose.get(j)) {
        Some(w) => {
            let w = flip() * rig::transform(w);
            ads_transform(&w, Vec3::from(vt.sight), vt.eye_relief)
        }
        None => Transform::default(),
    };
    let layer = RenderLayers::layer(VIEWMODEL_LAYER);
    let flipped = commands.spawn((FpFlip, flip(), Visibility::default(), layer.clone())).id();
    commands.entity(root).add_child(flipped);
    let opts = DrawOptions { layers: Some(layer.clone()), no_shadows: true, bounds: None };
    let joints = rig::spawn(commands, flipped, rig_meshes, &pose, &opts).joints;
    let muzzle = fp.weapon.as_ref().and_then(|w| w.muzzle());
    if let (Some(&j), Some(m)) = (weapon_joint.and_then(|j| joints.get(j)), muzzle) {
        let at = Vec3::from(m.translation);
        let (flash, flash_light) =
            fp_assets.flashes.get(class).cloned().unwrap_or_else(|| (fp_assets.flash.clone(), FLASH_LIGHT));
        let fx = commands
            .spawn((
                MuzzleFlash,
                Mesh3d(fp_assets.flash_mesh.clone()),
                MeshMaterial3d(flash),
                Transform::from_translation(at + Vec3::Z * 0.04),
                Visibility::Hidden,
                layer.clone(),
                NotShadowCaster,
                NotShadowReceiver,
            ))
            .id();
        let light = commands
            .spawn((
                MuzzleLight,
                // Short range and ahead of the muzzle: it lights the barrel, not the whole rifle.
                PointLight { color: flash_light, intensity: 0.0, range: 0.5, shadow_maps_enabled: false, ..default() },
                Transform::from_translation(at + Vec3::new(0.0, 0.03, 0.15)),
                layer.clone(),
            ))
            .id();
        commands.entity(j).add_children(&[fx, light]);
    }
    commands.entity(root).insert(FpRig {
        class: class.to_owned(),
        follow: fp_assets.follow,
        weapon,
        animator,
        joints,
        ads,
        weapon_joint,
        muzzle,
        last_since_shot: f32::INFINITY,
    });
    true
}

/// The class whose arms the camera should show: the soldier it looks
/// through when `follow` (the Clone Wars), else the human's.
pub fn wanted_class(m: &battle_sim::Match, view: &CameraView, player: &str, follow: bool) -> String {
    view.eyes
        .filter(|_| follow)
        .and_then(|id| m.soldier(id))
        .map_or_else(|| player.to_owned(), |s| m.classes()[s.class].class.clone())
}

/// Swaps the arms when the camera looks through a soldier of another
/// class (following a droid, then a clone). The box rifle never swaps.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn switch_viewmodel(
    mut commands: Commands,
    map: Option<Res<Map>>,
    game: Res<MatchRes>,
    view: Res<CameraView>,
    tuning: Res<TuningRes>,
    fp_assets: Option<Res<FpAssets>>,
    roots: Query<(Entity, Option<&FpRig>, Option<&Children>), With<ViewmodelRoot>>,
    flips: Query<(), With<FpFlip>>,
) {
    let (Some(map), Some(fp_assets)) = (map, fp_assets) else { return };
    let Ok((root, Some(rig), children)) = roots.single() else { return };
    let want = wanted_class(&game.0, &view, &map.0.player_class, fp_assets.follow);
    if rig.class == want || !fp_assets.rigs.contains_key(&want) {
        return;
    }
    for e in children.into_iter().flatten().copied().filter(|e| flips.contains(*e)) {
        commands.entity(e).despawn();
    }
    commands.entity(root).remove::<FpRig>();
    spawn_fp(&mut commands, root, &map.0, &want, &fp_assets, &tuning.0);
}

/// Runs the viewmodel animator and poses the arms, every rendered frame
/// (after the camera placed the root), from the soldier the camera looks
/// through.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn animate_viewmodel(
    time: Res<Time>,
    map: Option<Res<Map>>,
    game: Res<MatchRes>,
    view: Res<CameraView>,
    mut rigs: Query<(&mut FpRig, &Transform), With<ViewmodelRoot>>,
    mut transforms: Query<&mut Transform, Without<ViewmodelRoot>>,
    mut muzzle_out: ResMut<ViewmodelMuzzle>,
) {
    let Some(map) = map else { return };
    let Ok((mut rig, root)) = rigs.single_mut() else { return };
    let Some(fp) = map.0.class_asset(&rig.class).and_then(|p| p.first_person.as_ref()) else { return };
    let eyes = view.eyes.filter(|_| rig.follow);
    let Some(soldier) = eyes.or(game.0.human()).and_then(|me| game.0.soldier(me)) else { return };
    if game.0.classes()[soldier.class].class != rig.class {
        return;
    }
    let m = &soldier.mover;
    let g = &soldier.gun;
    // Aimed, the rifle sits a hand's width from the eye: the clip's kick
    // would throw it across the screen, so only the camera's own kick plays.
    let shots = u32::from(g.since_shot < rig.last_since_shot && g.ads < 0.3);
    rig.last_since_shot = g.since_shot;
    let motion = ViewmodelMotion {
        speed: m.speed(),
        sprint: m.sprinting,
        // A step down or a teleport is not a jump.
        airborne: !m.grounded && (m.air_time > AIR_DELAY || m.velocity.y > 1.0),
        aiming: g.ads > 0.5,
        shots,
        reloading: g.reload.is_some(),
    };
    rig.animator.update(&fp.rig, time.delta_secs(), &motion);
    let pose = rig.animator.camera_space(&fp.rig);
    rig::pose_joints(&rig.joints, &pose, &mut transforms);
    muzzle_out.0 = match (rig.weapon_joint.and_then(|j| pose.get(j)), rig.muzzle) {
        (Some(w), Some(mz)) => {
            let p = (*root * flip()).transform_point(Vec3::from(w.then(&mz).translation));
            p.is_finite().then_some(p)
        }
        _ => None,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ads_puts_the_sight_on_the_axis_with_the_rifle_straight() {
        let weapon =
            Transform::from_xyz(0.17, -0.19, -0.67).with_rotation(Quat::from_euler(EulerRot::YXZ, 3.0, 0.08, 0.05));
        let sight = Vec3::new(0.0, 0.09, 0.02);
        let a = ads_transform(&weapon, sight, 0.3);
        let s = a.transform_point(weapon.transform_point(sight));
        assert!(s.abs_diff_eq(Vec3::new(0.0, 0.0, -0.3), 1e-5), "{s}");
        let fwd = a.rotation * weapon.rotation * Vec3::Z;
        assert!(fwd.abs_diff_eq(Vec3::NEG_Z, 1e-5), "{fwd}");
    }

    #[test]
    fn flip_turns_camera_space_to_look_along_minus_z() {
        assert!((flip() * Vec3::Z).abs_diff_eq(Vec3::NEG_Z, 1e-6));
        assert!((flip() * Vec3::Y).abs_diff_eq(Vec3::Y, 1e-6));
    }

    /// The arms shown are the class of the soldier the camera looks
    /// through: a followed B1 shows the B1's, a B2 the B2's.
    #[test]
    fn the_arms_are_the_eyes_class() {
        let data = MapData::synthetic(battle_scene::test_arena_cw()).with_era(battle_sim::Era::named("cw"));
        let f = crate::game::MatchFactory::new(&data, Default::default(), Default::default(), true, 120);
        let (m, _) = f.build().unwrap();
        let mut view = CameraView::default();
        assert_eq!(wanted_class(&m, &view, &data.player_class, data.follow_arms()), "rep_inf_ep3_rifleman");
        // Soldier 24 is the first droid (a B1), 28 the first squad's B2.
        view.eyes = Some(battle_sim::SoldierId(24));
        assert_eq!(wanted_class(&m, &view, &data.player_class, data.follow_arms()), "cis_inf_marine");
        view.eyes = Some(battle_sim::SoldierId(28));
        assert_eq!(wanted_class(&m, &view, &data.player_class, data.follow_arms()), "cis_inf_rifleman");
        // The GCW keeps master's follow view: the human's arms, hidden.
        assert!(data.follow_arms());
        let gcw = MapData::synthetic(battle_scene::test_arena()).with_era(battle_sim::Era::named("gcw"));
        assert!(!gcw.follow_arms());
        assert!(!MapData::synthetic(battle_scene::test_arena()).follow_arms());
        assert_eq!(wanted_class(&m, &view, &data.player_class, false), "rep_inf_ep3_rifleman");
    }
}
