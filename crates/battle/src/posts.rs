//! The command posts drawn by owner: a light column and a coloured light
//! over every post, and the post's own model tinted the same colour (blue
//! for the viewer's side, red for the enemy, white for neutral). A post
//! being captured grows its column with the capturing side's colour; a
//! contested post flashes. The game's hologram (`CommandPost::holo_model`)
//! is drawn instead of the column once battle-scene loads it. A post's
//! light fades out within 8 to 18 m of the camera, or it would tint the
//! first-person rifle (see [`crate::viewmodel::near_camera_dim`]).

use battle_sim::conquest::PostState;
use battle_sim::{Match, TeamId};
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::prelude::*;

use crate::game::MatchRes;
use crate::scenery::SceneryInstance;

/// Height of a full light column, metres.
const COLUMN_HEIGHT: f32 = 30.0;
/// Intensity of the coloured light over a post, lumens.
const POST_LIGHT: f32 = 120_000.0;

/// The colours of the viewer's side, the enemy and neutral (linear).
pub const FRIENDLY: [f32; 3] = [0.2, 0.5, 1.0];
pub const ENEMY: [f32; 3] = [1.0, 0.22, 0.15];
pub const NEUTRAL: [f32; 3] = [0.92, 0.92, 0.92];

/// Which colour a team shows for the viewer: 0 friendly, 1 enemy, 2 neutral.
pub fn side_of(team: Option<TeamId>, viewer: TeamId) -> usize {
    match team {
        Some(t) if t == viewer => 0,
        Some(_) => 1,
        None => 2,
    }
}

/// The side the viewer is on: the human's team, or team 1 while spectating.
pub fn viewer_team(m: &Match) -> TeamId {
    m.human().and_then(|me| m.soldier(me)).map_or(TeamId::ONE, |s| s.team)
}

/// What a post shows: the colour side and how much of the column (the
/// charge of its owner or of the capturing team), flashing when contested.
pub fn post_look(p: &PostState, viewer: TeamId) -> (usize, f32) {
    match p.owner {
        Some(_) => (side_of(p.owner, viewer), p.charge.clamp(0.0, 1.0)),
        None if p.charging.is_some() && p.charge > 0.0 => (side_of(p.charging, viewer), p.charge.clamp(0.0, 1.0)),
        None => (2, 1.0),
    }
}

/// A post's light column (or its hologram's part, which keeps its size).
#[derive(Component, Debug, Clone, Copy)]
pub struct PostColumn {
    pub post: usize,
    pub holo: bool,
}

/// A post's coloured light.
#[derive(Component, Debug, Clone, Copy)]
pub struct PostLight(pub usize);

/// A part of a post's model, with its tinted materials per colour side.
#[derive(Component, Debug, Clone)]
pub struct PostTint {
    pub post: usize,
    pub tints: [Handle<StandardMaterial>; 3],
}

/// The columns' materials per colour side.
#[derive(Resource, Debug, Clone)]
pub struct PostAssets {
    pub column: [Handle<StandardMaterial>; 3],
}

fn color(c: [f32; 3]) -> LinearRgba {
    LinearRgba::rgb(c[0], c[1], c[2])
}

/// The light columns and lights of every post.
pub fn spawn_posts(
    mut commands: Commands,
    game: Res<MatchRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let column = [FRIENDLY, ENEMY, NEUTRAL].map(|c| {
        materials.add(StandardMaterial {
            base_color: Color::LinearRgba(color(c).with_alpha(0.35)),
            emissive: color(c) * 6.0,
            alpha_mode: AlphaMode::Add,
            unlit: true,
            ..default()
        })
    });
    let mesh = meshes.add(Cylinder::new(0.12, 1.0));
    let scene = game.0.scene();
    for (i, cp) in scene.command_posts.iter().enumerate() {
        let at = Vec3::from(cp.pose.translation);
        commands.spawn((
            PostLight(i),
            PointLight { intensity: POST_LIGHT, range: 16.0, shadow_maps_enabled: false, ..default() },
            Transform::from_translation(at + Vec3::Y * 2.5),
        ));
        if let Some(model) = cp.holo_model.as_ref().and_then(|k| scene.render.models.get(k)) {
            let (rot, pos) = crate::colliders::pose_parts(&cp.pose);
            for part in &model.parts {
                let Some(m) = crate::scenery::mesh_from_part(part) else { continue };
                commands.spawn((
                    PostColumn { post: i, holo: true },
                    Mesh3d(meshes.add(m)),
                    MeshMaterial3d(column[2].clone()),
                    Transform::from_translation(pos).with_rotation(rot),
                    NotShadowCaster,
                    NotShadowReceiver,
                ));
            }
            continue;
        }
        commands.spawn((
            PostColumn { post: i, holo: false },
            Mesh3d(mesh.clone()),
            MeshMaterial3d(column[2].clone()),
            Transform::from_translation(at + Vec3::Y * COLUMN_HEIGHT * 0.5).with_scale(Vec3::new(
                1.0,
                COLUMN_HEIGHT,
                1.0,
            )),
            NotShadowCaster,
            NotShadowReceiver,
            Name::new(format!("{} column", cp.name)),
        ));
    }
    commands.insert_resource(PostAssets { column });
}

/// Finds each post's model among the drawn scenery (once it exists) and
/// gives its parts tinted copies of their materials.
pub fn find_post_models(
    mut commands: Commands,
    game: Res<MatchRes>,
    instances: Query<(&SceneryInstance, &Children)>,
    parts: Query<&MeshMaterial3d<StandardMaterial>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut done: Local<bool>,
) {
    if *done || instances.is_empty() {
        return;
    }
    *done = true;
    for (post, cp) in game.0.scene().command_posts.iter().enumerate() {
        let Some(index) = cp.instance else { continue };
        for (inst, children) in &instances {
            if inst.0 != index {
                continue;
            }
            for &child in children {
                let Ok(mat) = parts.get(child) else { continue };
                let Some(base) = materials.get(&mat.0).cloned() else { continue };
                let tints = [FRIENDLY, ENEMY, NEUTRAL].map(|c| {
                    let mut m = base.clone();
                    let tint = color(c);
                    m.base_color = Color::LinearRgba(base.base_color.to_linear() * 0.5 + tint * 0.5);
                    m.emissive = base.emissive + tint * 0.35;
                    materials.add(m)
                });
                commands.entity(child).insert(PostTint { post, tints });
            }
        }
    }
}

/// Colours the columns, lights and models by owner every frame.
#[allow(clippy::type_complexity)]
pub fn update_posts(
    time: Res<Time<Real>>,
    game: Res<MatchRes>,
    assets: Option<Res<PostAssets>>,
    mut columns: Query<(&PostColumn, &mut MeshMaterial3d<StandardMaterial>, &mut Transform), Without<PostTint>>,
    mut lights: Query<(&PostLight, &mut PointLight, &Transform), (Without<PostColumn>, Without<PostTint>)>,
    mut tints: Query<(&PostTint, &mut MeshMaterial3d<StandardMaterial>), Without<PostColumn>>,
    camera: Query<&GlobalTransform, With<crate::camera::WorldCamera>>,
) {
    let eye = camera.single().map(|c| c.translation()).ok();
    let Some(assets) = assets else { return };
    let m = &game.0;
    let viewer = viewer_team(m);
    let posts = &m.conquest().posts;
    let flash = (time.elapsed_secs() * 6.0).sin() > 0.0;
    let look = |i: usize| -> Option<(usize, f32)> {
        let p = posts.get(i)?;
        let (side, fill) = post_look(p, viewer);
        // Contested: flash to white.
        Some((if p.contested && flash { 2 } else { side }, fill))
    };
    for (c, mut mat, mut t) in &mut columns {
        let Some((side, fill)) = look(c.post) else { continue };
        if mat.0 != assets.column[side] {
            mat.0 = assets.column[side].clone();
        }
        if c.holo {
            continue;
        }
        let base = t.translation.y - t.scale.y * 0.5;
        let h = (COLUMN_HEIGHT * fill).max(0.5);
        t.scale.y = h;
        t.translation.y = base + h * 0.5;
    }
    for (l, mut light, t) in &mut lights {
        let Some((side, _)) = look(l.0) else { continue };
        let c = [FRIENDLY, ENEMY, NEUTRAL][side];
        light.color = Color::LinearRgba(color(c));
        // Faded out around the camera, which carries the rifle and arms.
        let dim = eye.map_or(1.0, |e| crate::viewmodel::near_camera_dim(e.distance(t.translation), 8.0, 10.0));
        light.intensity = POST_LIGHT * dim;
    }
    for (tint, mut mat) in &mut tints {
        let Some((side, _)) = look(tint.post) else { continue };
        if mat.0 != tint.tints[side] {
            mat.0 = tint.tints[side].clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posts_show_their_owner_or_the_capturing_side() {
        let me = TeamId::ONE;
        let mut p =
            PostState { owner: Some(TeamId::TWO), charge: 0.6, charging: None, contested: false, present: [0; 2] };
        assert_eq!(post_look(&p, me), (1, 0.6));
        p.owner = None;
        p.charging = Some(TeamId::ONE);
        p.charge = 0.3;
        assert_eq!(post_look(&p, me), (0, 0.3));
        p.charging = None;
        assert_eq!(post_look(&p, me), (2, 1.0));
        assert_eq!(side_of(Some(TeamId::TWO), TeamId::TWO), 0);
    }
}
