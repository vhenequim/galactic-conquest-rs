//! The real first-person viewmodel: the player class's arms (the soldier
//! crate's `humanfp` rig) and high-resolution rifle, animated by its
//! [`ViewmodelAnimator`] (idle, run, sprint, air and landing poses,
//! reload, the shoot kick), drawn by the viewmodel camera.
//!
//! The animator's [`ViewmodelAnimator::camera_space`] puts `hp_camera` at
//! the origin looking along +Z; the rig hangs under the viewmodel root
//! turned half a turn about Y, since Bevy cameras look along -Z.
//!
//! Aiming down sights moves the whole rig so the sight point
//! ([`ViewmodelTuning::sight`](crate::tuning::ViewmodelTuning), in the
//! rifle's model space: the rifle has no sight hardpoint) sits on the
//! screen centre at [`ViewmodelTuning::eye_relief`](crate::tuning::ViewmodelTuning)
//! with the rifle pointing straight ahead, worked out once from the aimed
//! idle pose ([`ads_transform`]). The muzzle flash hangs at the rifle's
//! `hp_fire`, and [`ViewmodelMuzzle`] tells the simulation where it is so
//! bolt streaks leave from it.

use bevy::camera::visibility::RenderLayers;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use bevy::prelude::*;
use soldier::{ViewmodelAnimator, ViewmodelConfig, ViewmodelMotion, Xform};

use crate::TuningRes;
use crate::camera::ViewmodelCamera;
use crate::game::MatchRes;
use crate::level::Map;
use crate::rig::{self, DrawOptions};
use crate::tuning::ViewmodelTuning;
use crate::viewmodel::{MuzzleFlash, MuzzleLight, VIEWMODEL_LAYER, ViewmodelRoot, smoothstep};

/// Seconds off the ground before the arms play the jump.
pub const AIR_DELAY: f32 = 0.15;

/// The rig under the viewmodel root: turned to look along -Z.
#[derive(Component, Debug, Clone, Copy)]
pub struct FpFlip;

/// The first-person rig's state.
#[derive(Component, Debug, Clone)]
pub struct FpRig {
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
    /// The viewmodel root's pose for an aim amount (0 hip, 1 aimed).
    pub fn root_pose(&self, ads: f32, t: &ViewmodelTuning) -> Transform {
        let hip = Transform::from_translation(Vec3::from(t.hip_offset));
        crate::viewmodel::blend(&hip, &self.ads, smoothstep(ads))
    }
}

/// Spawns the real viewmodel under the viewmodel camera when the player's
/// class has first-person arms.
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
    let Some(asset) = map.0.player.as_ref() else { return };
    let Some(fp) = asset.first_person.as_ref() else { return };
    let Ok(cam) = cams.single() else { return };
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
    let reload = map.0.scene.unit(&asset.class).and_then(|u| u.primary()).map_or(1.5, |w| w.reload_time);
    let mut animator =
        ViewmodelAnimator::new(ViewmodelConfig { reload_time: reload, run_speed: tuning.0.movement.run_speed });
    // The aimed idle pose (no kick, no sway) gives the ADS alignment.
    animator.update(&fp.rig, 0.0, &ViewmodelMotion { aiming: true, ..default() });
    let pose = animator.camera_space(&fp.rig);
    let weapon_joint = fp.weapon.as_ref().and_then(|w| w.attach_joint);
    let vt = &tuning.0.viewmodel;
    let ads = match weapon_joint.and_then(|j| pose.get(j)) {
        Some(w) => {
            let w = flip() * rig::transform(w);
            ads_transform(&w, Vec3::from(vt.sight), vt.eye_relief)
        }
        None => Transform::default(),
    };
    let layer = RenderLayers::layer(VIEWMODEL_LAYER);
    let root = commands.spawn((ViewmodelRoot, Transform::default(), Visibility::default(), layer.clone())).id();
    commands.entity(cam).add_child(root);
    let flipped = commands.spawn((FpFlip, flip(), Visibility::default(), layer.clone())).id();
    commands.entity(root).add_child(flipped);
    let opts = DrawOptions { layers: Some(layer.clone()), no_shadows: true, bounds: None };
    let joints = rig::spawn(&mut commands, flipped, &rig_meshes, &pose, &opts).joints;
    let muzzle = fp.weapon.as_ref().and_then(|w| w.muzzle());
    if let (Some(&j), Some(m)) = (weapon_joint.and_then(|j| joints.get(j)), muzzle) {
        let at = Vec3::from(m.translation);
        let flash = materials.add(StandardMaterial {
            base_color: Color::srgb(1.0, 0.4, 0.2),
            emissive: LinearRgba::rgb(1.0, 0.35, 0.15) * 15_000.0,
            ..default()
        });
        let fx = commands
            .spawn((
                MuzzleFlash,
                Mesh3d(meshes.add(Sphere::new(0.5))),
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
                PointLight {
                    color: Color::srgb(1.0, 0.45, 0.25),
                    intensity: 0.0,
                    range: 0.5,
                    shadow_maps_enabled: false,
                    ..default()
                },
                Transform::from_translation(at + Vec3::new(0.0, 0.03, 0.15)),
                layer.clone(),
            ))
            .id();
        commands.entity(j).add_children(&[fx, light]);
    }
    commands.entity(root).insert(FpRig { animator, joints, ads, weapon_joint, muzzle, last_since_shot: f32::INFINITY });
}

/// Runs the viewmodel animator and poses the arms, every rendered frame
/// (after the camera placed the root).
#[allow(clippy::type_complexity)]
pub fn animate_viewmodel(
    time: Res<Time>,
    map: Option<Res<Map>>,
    game: Res<MatchRes>,
    mut rigs: Query<(&mut FpRig, &Transform), With<ViewmodelRoot>>,
    mut transforms: Query<&mut Transform, Without<ViewmodelRoot>>,
    mut muzzle_out: ResMut<ViewmodelMuzzle>,
) {
    let Some(map) = map else { return };
    let Some(fp) = map.0.player.as_ref().and_then(|p| p.first_person.as_ref()) else { return };
    let Some(soldier) = game.0.human().and_then(|me| game.0.soldier(me)) else { return };
    let Ok((mut rig, root)) = rigs.single_mut() else { return };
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
}
