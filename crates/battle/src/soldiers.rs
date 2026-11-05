//! Every soldier of the match, drawn: its class's rig (one per class of
//! the match: the clone, the B1 and the B2 in the Clone Wars; animated by
//! the soldier crate's [`Animator`]) on a map, capsule mannequins in team
//! colours in the arena or when a class did not load. A droid that dies
//! breaks into pieces ([`crate::wrecks`]); its rig is hidden.
//!
//! Each frame a soldier's root goes between its last two fixed-step feet
//! and turns with its view. Its joints come from the match's own animator
//! ([`battle_sim::Soldier::animator`], which also poses the hitboxes) when
//! the match runs one; otherwise a draw-only animator here plays the
//! soldier's motion (walking, crouching, aiming, firing, reloading, hit
//! reactions, the death clip). The soldier the camera looks through is
//! not drawn.
//!
//! [`RigLod`] keeps 56 rigs cheap: no shadows from rigs beyond 40 m, no
//! joint posing for rigs outside the view, and distant draw-only
//! animators updated at a lower rate (drawing only: hitboxes are the
//! match's).

use battle_scene::BattleScene;
use battle_sim::events::MatchEvent;
use battle_sim::hitbox::{Hitbox, Zone, mannequin};
use battle_sim::soldier::{Life, Soldier};
use battle_sim::{SoldierId, Tick};
use bevy::light::NotShadowCaster;
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use bevy::prelude::*;
use soldier::{Animator, AnimatorConfig, HitboxRig, SoldierAsset, SoldierMotion, Xform};

use crate::TuningRes;
use crate::camera::{CameraView, WorldCamera};
use crate::fpview::AIR_DELAY;
use crate::game::{MatchRes, SimEvent};
use crate::level::Map;
use crate::rig::{self, RigMeshes};
use crate::tuning::TellsTuning;

/// Height of the standing mannequin.
const MANNEQUIN_HEIGHT: f32 = 1.9;

/// How the soldiers' drawing saves time.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct RigLod {
    pub enabled: bool,
    /// Rigs farther than this cast no shadow, metres.
    pub shadow_distance: f32,
    /// Draw-only animators farther than this update every `slow_every` frames.
    pub slow_distance: f32,
    pub slow_every: u32,
}

impl Default for RigLod {
    fn default() -> Self {
        RigLod { enabled: true, shadow_distance: 40.0, slow_distance: 50.0, slow_every: 3 }
    }
}

/// Each soldier's drawn muzzle this frame (bots' bolt streaks start there).
#[derive(Resource, Debug, Clone, Default)]
pub struct SoldierMuzzles(pub Vec<Option<Vec3>>);

/// A drawn soldier.
#[derive(Component, Debug, Clone)]
pub struct SoldierView {
    pub id: SoldierId,
    /// The draw-only animator (rigged classes), used while the match runs none.
    pub animator: Option<Animator>,
    pub last_fired: Option<Tick>,
    /// A hit to react to: the shot's direction in the soldier's frame.
    pub hit: Option<[f32; 3]>,
    /// A bot's flinch: seconds since the hit and the bolt's world direction.
    pub flinch: Option<(f32, Vec3)>,
    pub shadows: bool,
    /// Frames since the draw-only animator last updated, and the time it missed.
    pub skipped: u32,
    pub pending: f32,
}

/// The entities a soldier is drawn with.
#[derive(Component, Debug, Clone, Default)]
pub struct SoldierParts {
    /// Rig joints, in skeleton order (empty for a mannequin).
    pub joints: Vec<Entity>,
    /// Meshes that may cast shadows.
    pub meshes: Vec<Entity>,
    /// The mannequin's body (tilted when it dies).
    pub body: Option<Entity>,
}

/// The rig of each class of the match (`Soldier::class` indexes it), when
/// it loaded.
#[derive(Resource, Clone, Default)]
pub struct ClassDraw {
    pub rigs: Vec<Option<RigMeshes>>,
}

/// The class asset a soldier is drawn with.
fn class_asset<'a>(map: Option<&'a Map>, class: &str) -> Option<&'a SoldierAsset> {
    map?.0.class_asset(class)
}

/// The rig's capsules placed for a pose: `model_pose` are the joints'
/// model-space transforms, the soldier stands at `feet` facing `heading`.
pub fn posed_hitboxes(rig: &HitboxRig, model_pose: &[Xform], feet: Vec3, heading: f32) -> Vec<Hitbox> {
    let root = rig::xform(Quat::from_rotation_y(heading), feet);
    rig.pose(model_pose, &root)
        .capsules
        .iter()
        .map(|c| {
            let zone = match c.zone {
                soldier::Zone::Head => Zone::Head,
                soldier::Zone::Torso => Zone::Torso,
                soldier::Zone::Limb => Zone::Limb,
            };
            Hitbox::new(Vec3::from(c.a), Vec3::from(c.b), c.radius, zone)
        })
        .collect()
}

/// The weapon's muzzle in the world for a pose: the weapon model's fire
/// point, or for a class whose gun is part of its body (the B2's wrist
/// blaster: no weapon model) the body's fire point on the posed skeleton
/// (`bone_r_forearm`, past the wrist). `None` when the rig has neither.
pub fn muzzle_world(asset: &SoldierAsset, model_pose: &[Xform], root: &Xform) -> Option<Vec3> {
    let p = match (asset.weapon.as_ref(), asset.body_fire_point.as_ref()) {
        (Some(w), _) => root.then(&w.placement(model_pose)).then(&w.muzzle()?).translation,
        (None, Some(fp)) => root.then(&fp.placement(model_pose)).translation,
        (None, None) => return None,
    };
    let v = Vec3::from(p);
    v.is_finite().then_some(v)
}

/// A soldier's heading (radians, 0 facing +Z) from its view (yaw 0 looks
/// along -Z).
pub fn heading(s: &Soldier) -> f32 {
    s.aim.view_yaw().to_radians() + std::f32::consts::PI
}

/// What the draw-only animator plays for a soldier this frame.
pub fn motion_of(s: &Soldier, shots: u32, hit: Option<[f32; 3]>) -> SoldierMotion {
    let h = heading(s);
    let m = &s.mover;
    let local_v = Quat::from_rotation_y(-h) * m.velocity;
    let recently = s.gun.since_shot < 1.0;
    SoldierMotion {
        velocity: local_v.to_array(),
        body_yaw: h,
        crouch: m.crouched,
        sprint: m.sprinting,
        airborne: !m.grounded && (m.air_time > AIR_DELAY || m.velocity.y > 1.0),
        aim_pitch: s.aim.view_pitch().to_radians(),
        aim_yaw: 0.0,
        aiming: s.input.fire || s.input.ads || s.gun.ads > 0.3 || recently,
        shots,
        reloading: s.gun.reload.is_some(),
        hit,
        dead: matches!(s.life, Life::Dead { .. }),
    }
}

/// One capsule of the mannequin: its mesh, its place on the body, its zone.
type MannequinPart = (Handle<Mesh>, Transform, Zone);

/// The capsule meshes of the mannequin and its two materials per team.
fn mannequin_parts(
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) -> (Vec<MannequinPart>, [[Handle<StandardMaterial>; 2]; 2]) {
    let parts = mannequin(MANNEQUIN_HEIGHT)
        .iter()
        .map(|h| {
            let axis = h.b - h.a;
            let len = axis.length();
            let mesh = meshes.add(Capsule3d::new(h.radius, len));
            let rot = if len > 1e-4 { Quat::from_rotation_arc(Vec3::Y, axis / len) } else { Quat::IDENTITY };
            (mesh, Transform::from_translation((h.a + h.b) * 0.5).with_rotation(rot), h.zone)
        })
        .collect();
    let mut mat = |c: Color| materials.add(StandardMaterial { base_color: c, perceptual_roughness: 0.7, ..default() });
    let team1 = [mat(Color::srgb(0.86, 0.86, 0.84)), mat(Color::srgb(0.2, 0.2, 0.22))];
    let team2 = [mat(Color::srgb(0.62, 0.5, 0.32)), mat(Color::srgb(0.85, 0.6, 0.42))];
    (parts, [team1, team2])
}

/// Spawns a drawn soldier for everyone in the match: the class rig of its
/// team, or a mannequin.
#[allow(clippy::too_many_arguments)]
pub fn spawn_soldier_views(
    mut commands: Commands,
    game: Res<MatchRes>,
    map: Option<Res<Map>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut bindposes: ResMut<Assets<SkinnedMeshInverseBindposes>>,
) {
    let m = &game.0;
    let map = map.as_deref();
    let mut draw = ClassDraw { rigs: vec![None; m.classes().len()] };
    for (i, class) in m.classes().iter().enumerate() {
        if let Some(asset) = class_asset(map, &class.class) {
            draw.rigs[i] = Some(rig::build(
                &asset.model,
                &asset.rig.skeleton,
                asset.weapon.as_ref(),
                &asset.textures,
                &mut meshes,
                &mut materials,
                &mut images,
                &mut bindposes,
            ));
        }
    }
    let (parts, mats) = mannequin_parts(&mut meshes, &mut materials);
    let opts = rig::DrawOptions { bounds: Some(rig::soldier_bounds()), ..default() };
    for s in m.soldiers() {
        let class = &m.classes()[s.class];
        let asset = class_asset(map, &class.class);
        let root = commands
            .spawn((Name::new(s.name.clone()), Transform::from_translation(s.mover.feet), Visibility::Hidden))
            .id();
        let mut view_parts = SoldierParts::default();
        let mut animator = None;
        match (asset, draw.rigs.get(s.class).and_then(Option::as_ref)) {
            (Some(asset), Some(rig_meshes)) => {
                let bind: Vec<Xform> = asset.rig.skeleton.joints.iter().map(|j| j.bind_model).collect();
                let e = rig::spawn(&mut commands, root, rig_meshes, &bind, &opts);
                view_parts.joints = e.joints;
                view_parts.meshes = e.meshes;
                let reload = reload_time(m.scene(), &asset.class);
                animator = Some(Animator::new(AnimatorConfig { reload_time: reload, ..default() }));
            }
            _ => {
                let body = commands.spawn((Transform::default(), Visibility::default())).id();
                commands.entity(root).add_child(body);
                let team = &mats[s.team.slot()];
                for (mesh, t, zone) in &parts {
                    let mat = if *zone == Zone::Head { team[1].clone() } else { team[0].clone() };
                    let e = commands.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(mat), *t)).id();
                    commands.entity(body).add_child(e);
                    view_parts.meshes.push(e);
                }
                view_parts.body = Some(body);
            }
        }
        commands.entity(root).insert((
            SoldierView {
                id: s.id,
                animator,
                last_fired: None,
                hit: None,
                flinch: None,
                shadows: true,
                skipped: 0,
                pending: 0.0,
            },
            view_parts,
        ));
    }
    commands.insert_resource(draw);
    commands.insert_resource(SoldierMuzzles(vec![None; m.soldiers().len()]));
}

/// The class's reload time for its reload clip.
fn reload_time(scene: &BattleScene, class: &str) -> f32 {
    scene.unit(class).and_then(|u| u.primary()).map_or(1.5, |w| w.reload_time)
}

/// A soldier this close to the camera (horizontally, at body height) is
/// not drawn, metres.
pub const LENS_CLEARANCE: f32 = 0.55;

/// True when a soldier standing at `feet` (eye at `top`) is within
/// [`LENS_CLEARANCE`] of the camera at `eye`.
pub fn near_lens(eye: Vec3, feet: Vec3, top: Vec3) -> bool {
    let flat = Vec2::new(eye.x - feet.x, eye.z - feet.z).length();
    flat < LENS_CLEARANCE && eye.y > feet.y - 0.2 && eye.y < top.y + 0.4
}

/// A bot's flinch `age` seconds after a bolt travelling along `dir` hit it
/// (the drawn body facing `heading`): how far the body moves (a dip and a
/// stagger across the bolt) and its tilt (the shoulders rolling about the
/// bolt's line, a twist away from the hit), rising and falling over
/// `flinch_time`; `None` once over. Everything moves across the shooter's
/// line of sight, so the one who fired sees it.
pub fn flinch_offset(t: &TellsTuning, age: f32, dir: Vec3, heading: f32) -> Option<(Vec3, Quat)> {
    if age >= t.flinch_time || t.flinch_time <= 0.0 {
        return None;
    }
    let k = (std::f32::consts::PI * age / t.flinch_time).sin();
    let along = Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero();
    // Which side of the body the bolt struck (as the body faces).
    let facing = Vec3::new(heading.sin(), 0.0, heading.cos());
    let side = if facing.cross(along).y >= 0.0 { 1.0 } else { -1.0 };
    // Across the bolt, to the side away from the shoulder hit.
    let across = Vec3::Y.cross(along).normalize_or_zero() * -side;
    let shift = across * (t.flinch_stagger * k) - Vec3::Y * (t.flinch_dip * k);
    // Roll about the bolt: the head drops toward the stagger.
    let roll = if along == Vec3::ZERO {
        Quat::IDENTITY
    } else {
        Quat::from_axis_angle(along, side * (t.flinch_lean_deg * k).to_radians())
    };
    // Twist away: the shoulder hit turns with the bolt.
    let twist = Quat::from_rotation_y(-side * (t.flinch_twist_deg * k).to_radians());
    Some((shift, roll * twist))
}

/// Places, turns and poses every drawn soldier, every rendered frame.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn draw_soldiers(
    mut commands: Commands,
    time: Res<Time>,
    fixed: Res<Time<Fixed>>,
    game: Res<MatchRes>,
    map: Option<Res<Map>>,
    view: Res<CameraView>,
    lod: Res<RigLod>,
    tuning: Res<TuningRes>,
    mut events: MessageReader<SimEvent>,
    mut muzzles: ResMut<SoldierMuzzles>,
    wrecked: Res<crate::wrecks::Wrecked>,
    camera: Query<&Transform, (With<WorldCamera>, Without<SoldierView>)>,
    mut views: Query<(&mut SoldierView, &SoldierParts, &mut Transform, &mut Visibility), Without<WorldCamera>>,
    seen: Query<&ViewVisibility>,
    mut transforms: Query<&mut Transform, (Without<SoldierView>, Without<WorldCamera>)>,
) {
    let m = &game.0;
    let map = map.as_deref();
    let dt = time.delta_secs();
    let tells = tuning.0.tells.clone();
    let alpha = fixed.overstep_fraction();
    let eye = camera.single().map(|c| c.translation).unwrap_or(Vec3::ZERO);
    let hits: Vec<(SoldierId, Vec3)> = events
        .read()
        .filter_map(|SimEvent(e)| match e {
            MatchEvent::Damaged { target, point, from, .. } => Some((*target, (*point - *from).normalize_or_zero())),
            _ => None,
        })
        .collect();
    if muzzles.0.len() != m.soldiers().len() {
        muzzles.0 = vec![None; m.soldiers().len()];
    }
    let eyes_team = view.eyes.and_then(|id| m.soldier(id)).map(|s| s.team);
    for (mut v, parts, mut root, mut vis) in &mut views {
        let id = v.id;
        let Some(s) = m.soldier(id) else { continue };
        let waiting = matches!(s.life, Life::Waiting { .. });
        // A friend right against the first-person camera fills the screen
        // with armour (or passes through the lens): not drawn. Enemies
        // always are.
        let at_lens = eyes_team == Some(s.team) && s.is_alive() && near_lens(eye, s.mover.feet, s.eye());
        // A droid in pieces: its wreck is drawn instead.
        let wrecked = wrecked.0.get(id.index()).copied().unwrap_or(false);
        let hidden = waiting || view.eyes == Some(v.id) || at_lens || wrecked;
        let want = if hidden { Visibility::Hidden } else { Visibility::Inherited };
        if *vis != want {
            *vis = want;
        }
        if waiting {
            muzzles.0[v.id.index()] = None;
            v.last_fired = s.fired_at;
            continue;
        }
        let feet = s.feet_prev.lerp(s.mover.feet, alpha);
        let h = heading(s);
        root.translation = feet;
        root.rotation = Quat::from_rotation_y(h);
        let root_x = rig::xform(root.rotation, feet);
        let dist = eye.distance(feet);
        // Droids (flinch 0) neither play a hit reaction nor flinch, as in
        // the match: they look as steady as they aim.
        let flinches = m.classes()[s.class].flinch > 0.0;
        for (_, dir) in hits.iter().filter(|(who, _)| *who == id) {
            if flinches {
                v.hit = Some((Quat::from_rotation_y(-h) * *dir).to_array());
            }
            if s.is_bot() && s.is_alive() && flinches {
                v.flinch = Some((0.0, *dir));
            }
        }
        // A hit bot dips, leans along the bolt and twists away from it.
        if let Some((age, dir)) = &mut v.flinch {
            *age += dt;
            match flinch_offset(&tells, *age, *dir, h) {
                Some((shift, tilt)) if s.is_alive() => {
                    root.translation += shift;
                    root.rotation = tilt * root.rotation;
                }
                _ => v.flinch = None,
            }
        }
        let shots = u32::from(s.fired_at.is_some() && s.fired_at != v.last_fired);
        v.last_fired = s.fired_at;

        // Shadows only from near rigs.
        if lod.enabled {
            let want = if v.shadows { dist < lod.shadow_distance + 2.0 } else { dist < lod.shadow_distance - 2.0 };
            if want != v.shadows {
                v.shadows = want;
                for &e in &parts.meshes {
                    if want {
                        commands.entity(e).remove::<NotShadowCaster>();
                    } else {
                        commands.entity(e).insert(NotShadowCaster);
                    }
                }
            }
        }

        let class = &m.classes()[s.class];
        let asset = class_asset(map, &class.class).filter(|_| !parts.joints.is_empty());
        let Some(asset) = asset else {
            // A mannequin: crouches by scaling, falls over when dead.
            if let Some(body) = parts.body
                && let Ok(mut t) = transforms.get_mut(body)
            {
                let mv = &class.movement;
                let crouch = if s.mover.crouched { mv.crouch_height / mv.stand_height.max(0.1) } else { 1.0 };
                let fall = match s.life {
                    Life::Dead { at } => ((m.tick().saturating_sub(at)) as f32 * m.dt() / 0.5).min(1.0),
                    _ => 0.0,
                };
                t.scale = Vec3::new(1.0, crouch, 1.0);
                t.rotation = Quat::from_rotation_x(-fall * std::f32::consts::FRAC_PI_2);
            }
            let forward = root.rotation * Vec3::Z;
            muzzles.0[v.id.index()] = Some(feet + Vec3::Y * 1.45 + forward * 0.5);
            continue;
        };

        let culled = lod.enabled && !parts.meshes.iter().any(|&e| seen.get(e).is_ok_and(|vv| vv.get()));
        let pose: Option<&[Xform]> = match &s.animator {
            Some(a) => Some(a.model_pose()),
            None => {
                let v = &mut *v;
                v.pending += dt;
                v.skipped += 1;
                let slow = lod.enabled && dist > lod.slow_distance && v.skipped < lod.slow_every;
                let hit = v.hit;
                match v.animator.as_mut() {
                    Some(a) if !culled && !slow && !hidden => {
                        let step = v.pending.min(0.25);
                        v.pending = 0.0;
                        v.skipped = 0;
                        v.hit = None;
                        a.update(&asset.rig, step, &motion_of(s, shots, hit));
                        Some(a.model_pose())
                    }
                    // Skipped this frame: the last pose (a hit waits for the next update).
                    Some(a) => Some(a.model_pose()),
                    None => None,
                }
            }
        };
        let Some(pose) = pose else { continue };
        muzzles.0[id.index()] = muzzle_world(asset, pose, &root_x).or(Some(feet + Vec3::Y * 1.45));
        if !culled && !hidden {
            rig::pose_joints(&parts.joints, pose, &mut transforms);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use soldier::{Capsule, Joint, Skeleton};

    #[test]
    fn a_hit_bot_flinches_across_the_bolt_and_recovers() {
        let t = TellsTuning::default();
        // Facing +Z, a bolt travelling +X (from its left).
        let (shift, tilt) = flinch_offset(&t, t.flinch_time / 2.0, Vec3::X, 0.0).unwrap();
        assert!((shift.y + t.flinch_dip).abs() < 1e-4, "{shift}");
        // The body staggers and the head drops across the bolt's line (the
        // shooter, looking along +X, sees both), not along it.
        assert!(shift.x.abs() < 1e-4 && (shift.z.abs() - t.flinch_stagger).abs() < 1e-4, "{shift}");
        let head = tilt * Vec3::Y;
        assert!(head.z.abs() > 0.1 && head.z.signum() == shift.z.signum(), "{head} {shift}");
        assert!(flinch_offset(&t, 0.0, Vec3::X, 0.0).unwrap().0.length() < 1e-6);
        assert!(flinch_offset(&t, t.flinch_time, Vec3::X, 0.0).is_none());
    }

    /// A two-joint skeleton: a root and a head joint 1.6 m up.
    fn skeleton() -> Skeleton {
        let joint = |name: &str, parent: Option<usize>, t: [f32; 3]| {
            let bind = Xform { rotation: [0.0, 0.0, 0.0, 1.0], translation: t };
            let model = if parent.is_some() { Xform { translation: [0.0, 1.6, 0.0], ..bind } } else { bind };
            Joint {
                name: name.into(),
                hash: soldier::zero_crc(name),
                parent,
                bind,
                bind_model: model,
                inverse_bind: model.inverse().to_mat4(),
            }
        };
        Skeleton {
            name: "t".into(),
            joints: vec![joint("DummyRoot", None, [0.0; 3]), joint("bone_head", Some(0), [0.0, 1.6, 0.0])],
        }
    }

    #[test]
    fn hitboxes_follow_the_animated_skeleton() {
        let sk = skeleton();
        let rig = HitboxRig {
            capsules: vec![Capsule {
                name: "head".into(),
                joint: 1,
                a: [0.0, 0.0, 0.05],
                b: [0.0, 0.2, 0.05],
                radius: 0.15,
                zone: soldier::Zone::Head,
                damage_multiplier: 2.0,
                fitted_to: vec![],
                coverage: 1.0,
            }],
        };
        // The head joint nods forward 90 degrees about X in the pose.
        let mut pose: Vec<Xform> = sk.joints.iter().map(|j| j.bind_model).collect();
        let nod = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        pose[1].rotation = nod.to_array();
        let feet = Vec3::new(10.0, 2.0, -5.0);
        let heading = std::f32::consts::FRAC_PI_2;
        let boxes = posed_hitboxes(&rig, &pose, feet, heading);
        assert_eq!(boxes.len(), 1);
        assert_eq!(boxes[0].zone, Zone::Head);
        // By hand: joint frame, then the root's turn and position.
        let place = |p: Vec3| feet + Quat::from_rotation_y(heading) * (Vec3::new(0.0, 1.6, 0.0) + nod * p);
        assert!(boxes[0].a.abs_diff_eq(place(Vec3::new(0.0, 0.0, 0.05)), 1e-5), "{:?}", boxes[0]);
        assert!(boxes[0].b.abs_diff_eq(place(Vec3::new(0.0, 0.2, 0.05)), 1e-5));
        let own = rig.pose(&pose, &rig::xform(Quat::from_rotation_y(heading), feet));
        assert!(boxes[0].b.abs_diff_eq(Vec3::from(own.capsules[0].b), 1e-6));
    }

    /// The B2 has no weapon model: its bolts leave its right wrist, the
    /// fire point on its posed forearm. Skips without the install.
    #[test]
    fn the_b2_fires_from_its_right_wrist() {
        let Some(root) = swbf_assets::install::find() else {
            eprintln!("skipped: no Battlefront II install");
            return;
        };
        let asset = soldier::load_soldier(&swbf_assets::install::lvl_dir(&root), "cis_inf_rifleman").expect("loads");
        assert!(asset.weapon.is_none());
        let fp = asset.body_fire_point.as_ref().expect("a body fire point");
        let mut anim = Animator::default();
        let motion = SoldierMotion { aiming: true, ..Default::default() };
        for _ in 0..60 {
            anim.update(&asset.rig, 1.0 / 120.0, &motion);
        }
        let pose = anim.model_pose();
        let (feet, heading) = (Vec3::new(3.0, 1.0, -2.0), 0.6);
        let root_x = rig::xform(Quat::from_rotation_y(heading), feet);
        let muzzle = muzzle_world(&asset, pose, &root_x).expect("a muzzle");
        let wrist = asset.rig.skeleton.find("bone_r_hand").or(asset.rig.skeleton.find("bone_r_forearm")).unwrap();
        let wrist = Vec3::from(root_x.then(&pose[wrist]).translation);
        let forearm = Vec3::from(root_x.then(&pose[fp.joint]).translation);
        assert!(muzzle.distance(wrist) < 0.2, "muzzle {muzzle} wrist {wrist}");
        assert!(muzzle.distance(forearm) > 0.3, "past the elbow: {muzzle} {forearm}");
        assert!(muzzle.y > feet.y + 0.8, "{muzzle}");
    }

    #[test]
    fn a_soldier_faces_its_view_and_moves_in_its_own_frame() {
        let data = crate::level::MapData::synthetic(battle_scene::test_arena());
        let f = crate::game::MatchFactory::new(&data, Default::default(), Default::default(), true, 120);
        let (mut m, _) = f.build().unwrap();
        let me = m.human().unwrap();
        m.request_spawn(me, battle_sim::PostId(0)).unwrap();
        m.step(&mut battle_sim::NoAgents);
        let s = m.debug_soldier_mut(me).unwrap();
        // View yaw 90 looks along -X: the soldier faces -X.
        s.aim.yaw = 90.0;
        s.aim.recoil = Vec2::ZERO;
        s.mover.velocity = Vec3::new(-3.0, 0.0, 0.0);
        let s = m.soldier(me).unwrap();
        let facing = Quat::from_rotation_y(heading(s)) * Vec3::Z;
        assert!(facing.abs_diff_eq(Vec3::NEG_X, 1e-5), "{facing}");
        // Moving the way it faces is forward in its frame.
        let motion = motion_of(s, 0, None);
        assert!(Vec3::from(motion.velocity).abs_diff_eq(Vec3::new(0.0, 0.0, 3.0), 1e-4), "{:?}", motion.velocity);
        assert!(!motion.dead);
    }

    /// The rebel rig walking: every capsule still wraps the skinned
    /// vertices it was fitted to (the pack on his back is not body, and
    /// the head is the standard sphere). Skips without the install.
    #[test]
    fn rebel_hitboxes_wrap_the_animated_mesh() {
        let Some(root) = swbf_assets::install::find() else {
            eprintln!("skipped: no Battlefront II install");
            return;
        };
        let asset = soldier::load_soldier(&swbf_assets::install::lvl_dir(&root), "all_inf_rifleman").expect("loads");
        let mut anim = Animator::default();
        let motion = SoldierMotion { velocity: [0.0, 0.0, 3.0], aiming: true, aim_pitch: 0.2, ..Default::default() };
        for _ in 0..90 {
            anim.update(&asset.rig, 1.0 / 120.0, &motion);
        }
        let (feet, heading) = (Vec3::new(5.0, 1.0, -3.0), 0.8);
        let boxes = posed_hitboxes(&asset.hitboxes, anim.model_pose(), feet, heading);
        assert_eq!(boxes.len(), asset.hitboxes.capsules.len());
        let skin = asset.rig.skeleton.skinning_matrices(anim.model_pose());
        let skinned = asset.model.skin_positions(&skin);
        let place = |p: [f32; 3]| feet + Quat::from_rotation_y(heading) * Vec3::from(p);
        let sk = &asset.rig.skeleton;
        let forward = soldier::hitbox::body_forward(sk);
        for (cap, b) in asset.hitboxes.capsules.iter().zip(&boxes) {
            if cap.zone == soldier::Zone::Head {
                continue;
            }
            let joint_at = sk.joints[cap.joint].bind_model.translation;
            let gear = |bind: [f32; 3]| {
                cap.zone == soldier::Zone::Torso && soldier::hitbox::is_back_gear(bind, joint_at, forward)
            };
            let mut inside = 0;
            let mut total = 0;
            for (part, verts) in asset.model.parts.iter().zip(&skinned) {
                for ((j, v), bind) in part.joints.iter().zip(verts).zip(&part.mesh.positions) {
                    if cap.fitted_to.contains(&usize::from(j[0])) && !gear(*bind) {
                        total += 1;
                        let p = place(*v);
                        let ab = b.b - b.a;
                        let t = ((p - b.a).dot(ab) / ab.length_squared().max(1e-9)).clamp(0.0, 1.0);
                        inside += usize::from((p - (b.a + ab * t)).length() <= b.radius * 1.05);
                    }
                }
            }
            if total > 0 {
                // The trunk is clamped thinner than loose clothes.
                let trunk = soldier::hitbox::SOLDIER_PARTS.iter().any(|p| p.trunk && p.name == cap.name);
                let share = inside as f32 / total as f32;
                let want = if trunk { 0.7 } else { 0.85 };
                assert!(share > want, "{}: {share:.2} of {total} vertices inside", cap.name);
            }
        }
    }
}
