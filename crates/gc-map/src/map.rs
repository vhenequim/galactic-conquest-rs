//! The game drawn over the galaxy: lanes, owner rings, fleets, selection
//! and destination highlights, and the mouse picking that turns clicks on
//! planets and fleets into game actions.

use std::collections::{BTreeSet, HashMap};

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use gc_core::rules::NodeId;
use gc_core::{Phase, Team};

use crate::camera::OrbitCamera;
use crate::game::Play;
use crate::layout::MapLayout;
use crate::scene::{Galaxy, MapEntity, ModelCache, fleet_model, spawn_model_children};
use crate::ui::{Toasts, UiCapture};
use crate::view::{self, CONTESTED, Destination, LANE, LANE_ATTACK, LANE_MOVE, faded};

/// Seconds a fleet takes along a lane.
pub const HOP_SECONDS: f32 = 0.9;
/// Smallest pick radius around a node or fleet, in logical pixels.
const MIN_PICK_PX: f32 = 14.0;

/// The node under the mouse.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct Hover(pub Option<NodeId>);

/// A fleet drawn on the map.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct FleetVisual {
    pub node: NodeId,
    pub team: Team,
}

/// A fleet flying along a lane.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct FleetFlight {
    pub from: Vec3,
    pub to: Transform,
    pub elapsed: f32,
}

impl FleetFlight {
    /// Where the fleet is after `elapsed` seconds: eased along the lane,
    /// lifted a little at mid-flight.
    pub fn position(&self) -> Vec3 {
        let t = (self.elapsed / HOP_SECONDS).clamp(0.0, 1.0);
        let e = t * t * (3.0 - 2.0 * t);
        let lift = (self.to.translation - self.from).length() * 0.08 * (std::f32::consts::PI * t).sin();
        self.from.lerp(self.to.translation, e) + Vec3::Y * lift
    }

    pub fn done(&self) -> bool {
        self.elapsed >= HOP_SECONDS
    }
}

/// Whether any fleet is still flying (the AI waits for it).
pub fn flights_running(flights: &Query<&FleetFlight>) -> bool {
    !flights.is_empty()
}

/// Keeps one [`FleetVisual`] per fleet in the state; new fleets that just
/// moved start a flight from where they came from.
#[allow(clippy::too_many_arguments)]
pub fn sync_fleets(
    mut commands: Commands,
    play: Option<ResMut<Play>>,
    map: Option<Res<MapLayout>>,
    galaxy: Res<Galaxy>,
    mut cache: ResMut<ModelCache>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    visuals: Query<(Entity, &FleetVisual)>,
    mut last: Local<Option<(u64, usize)>>,
) {
    let (Some(mut play), Some(map)) = (play, map) else {
        for (e, _) in &visuals {
            commands.entity(e).try_despawn();
        }
        *last = None;
        return;
    };
    // Rebuild when the game changes or the map was rebuilt (its nodes differ).
    let key = (play.generation, map.nodes.len() ^ (map.extent.to_bits() as usize));
    if *last == Some(key) && !map.is_changed() {
        return;
    }
    *last = Some(key);
    let era = play.era().clone();
    let want: BTreeSet<(NodeId, Team)> = play
        .state
        .fleets
        .iter()
        .flat_map(|(n, s)| view::fleet_teams(Some(*s)).into_iter().map(move |t| (n.clone(), t)))
        .filter(|(n, _)| map.nodes.contains_key(n))
        .collect();
    let mut have: HashMap<(NodeId, Team), Entity> = HashMap::new();
    for (e, v) in &visuals {
        let k = (v.node.clone(), v.team);
        if want.contains(&k) && !have.contains_key(&k) && !map.is_changed() {
            have.insert(k, e);
        } else {
            commands.entity(e).try_despawn();
        }
    }
    let hops = std::mem::take(&mut play.hops);
    for (node, team) in want {
        if have.contains_key(&(node.clone(), team)) {
            continue;
        }
        let Some(to) = map.fleet_transform(&node, team) else { continue };
        let from = hops
            .iter()
            .rev()
            .find(|h| h.team == team && h.to == node)
            .and_then(|h| map.fleet_transform(&h.from, team))
            .map(|t| t.translation);
        let start = match from {
            Some(f) => Transform { translation: f, ..to },
            None => to,
        };
        let entity =
            commands.spawn((MapEntity, FleetVisual { node: node.clone(), team }, start, Visibility::default())).id();
        if let Some(f) = from {
            commands.entity(entity).insert(FleetFlight { from: f, to, elapsed: 0.0 });
        }
        let drawn = match galaxy.scene.as_deref() {
            Some(scene) => fleet_model(scene, &era, team).is_some_and(|m| {
                spawn_model_children(
                    &mut commands,
                    entity,
                    scene,
                    m,
                    &mut cache,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                )
            }),
            None => false,
        };
        if !drawn {
            // A small team-coloured ship: a cone pointing along the slot's forward.
            let r = map.nodes.get(&node).map_or(1.0, |s| s.radius) * 0.6;
            let color = view::era_team_color(&era, team);
            let mesh = meshes.add(Cone { radius: r * 0.45, height: r * 1.4 });
            let material = materials.add(StandardMaterial {
                base_color: Color::Srgba(color),
                emissive: LinearRgba::from(color) * 0.6,
                ..Default::default()
            });
            commands.entity(entity).with_children(|c| {
                c.spawn((
                    Mesh3d(mesh),
                    MeshMaterial3d(material),
                    Transform::from_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2)),
                ));
            });
        }
    }
}

/// Moves flying fleets and lands them.
pub fn fly_fleets(
    mut commands: Commands,
    time: Res<Time>,
    mut flights: Query<(Entity, &mut FleetFlight, &mut Transform)>,
) {
    for (e, mut f, mut t) in &mut flights {
        f.elapsed += time.delta_secs();
        if f.done() {
            *t = f.to;
            commands.entity(e).remove::<FleetFlight>();
        } else {
            t.translation = f.position();
        }
    }
}

/// Lanes, rings, markers and highlights, drawn with gizmos every frame.
pub fn draw_map(
    mut gizmos: Gizmos,
    time: Res<Time>,
    play: Option<Res<Play>>,
    map: Option<Res<MapLayout>>,
    hover: Res<Hover>,
    camera: Query<&GlobalTransform, With<OrbitCamera>>,
    fleets: Query<(&FleetVisual, &Transform)>,
) {
    let (Some(play), Some(map)) = (play, map) else { return };
    let Ok(cam) = camera.single() else { return };
    let era = play.era();
    let face = cam.rotation();
    let pulse = 0.5 + 0.5 * (time.elapsed_secs() * 4.0).sin();

    let dests: HashMap<NodeId, Destination> = match &play.selected_fleet {
        Some(from) if play.human().is_some() => {
            view::destinations(&play.rules, &play.state, from).into_iter().collect()
        }
        _ => HashMap::new(),
    };
    let from = play.selected_fleet.clone().filter(|_| !dests.is_empty());

    for (a, b) in view::lane_pairs(era) {
        let (Some(pa), Some(pb)) = (map.nodes.get(&a), map.nodes.get(&b)) else { continue };
        let dir = (pb.pos - pa.pos).normalize_or_zero();
        let (start, end) = (pa.pos + dir * pa.radius * 1.15, pb.pos - dir * pb.radius * 1.15);
        let highlight = from.as_ref().and_then(|f| {
            if *f == a {
                dests.get(&b)
            } else if *f == b {
                dests.get(&a)
            } else {
                None
            }
        });
        let color = match highlight {
            Some(Destination::Move) => faded(LANE_MOVE, 0.6 + 0.4 * pulse),
            Some(Destination::Attack) => faded(LANE_ATTACK, 0.6 + 0.4 * pulse),
            None => Color::Srgba(LANE),
        };
        gizmos.line(start, end, color);
    }

    for v in view::node_views(era, &play.state) {
        let Some(spot) = map.nodes.get(&v.id) else { continue };
        let iso = Isometry3d::new(spot.pos, face);
        let r = spot.radius;
        match view::owner_color(era, &play.state, &v.id) {
            Some(c) => {
                gizmos.circle(iso, r * 1.3, Color::Srgba(c)).resolution(64);
                if v.base_of.is_some() {
                    gizmos.circle(iso, r * 1.42, Color::Srgba(c)).resolution(64);
                }
            }
            None => {
                gizmos.circle(iso, r * 1.6, faded(LANE, 0.8)).resolution(24);
            }
        }
        if v.contested {
            gizmos.circle(iso, r * (1.75 + 0.1 * pulse), faded(CONTESTED, 0.5 + 0.5 * pulse)).resolution(64);
        }
        if let Some(kind) = dests.get(&v.id) {
            let c = if *kind == Destination::Attack { LANE_ATTACK } else { LANE_MOVE };
            gizmos.circle(iso, r * (1.9 + 0.15 * pulse), faded(c, 0.9)).resolution(64);
        }
        if hover.0.as_deref() == Some(v.id.as_str()) || play.selected_node.as_deref() == Some(v.id.as_str()) {
            gizmos.circle(iso, r * 2.2, Color::srgba(1.0, 1.0, 1.0, 0.7)).resolution(64);
        }
    }

    for (f, t) in &fleets {
        let r = map.nodes.get(&f.node).map_or(1.0, |s| s.radius) * 0.45;
        let c = view::era_team_color(era, f.team);
        let iso = Isometry3d::new(t.translation, face);
        gizmos.circle(iso, r, faded(c, 0.85)).resolution(32);
        let selected = play.selected_fleet.as_deref() == Some(f.node.as_str()) && play.human() == Some(f.team);
        if selected {
            gizmos.circle(iso, r * (1.3 + 0.15 * pulse), Color::srgba(1.0, 1.0, 1.0, 0.9)).resolution(32);
        }
    }
}

/// A pickable thing on screen: its node, centre and radius in logical pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Pickable {
    pub node: NodeId,
    pub center: Vec2,
    pub radius: f32,
    /// Fleets are picked before planets.
    pub fleet: bool,
}

/// The thing under `cursor`: fleets first, then the closest relative to its
/// size; nothing farther than its radius.
pub fn pick(items: &[Pickable], cursor: Vec2) -> Option<&Pickable> {
    let score = |p: &Pickable| p.center.distance(cursor) / p.radius.max(MIN_PICK_PX);
    let best = |fleet: bool| {
        items.iter().filter(|p| p.fleet == fleet && score(p) <= 1.0).min_by(|a, b| score(a).total_cmp(&score(b)))
    };
    best(true).or_else(|| best(false))
}

/// Mouse handling on the map: hover, click to select or move, double-click
/// to focus.
#[allow(clippy::too_many_arguments)]
pub fn pointer_input(
    time: Res<Time>,
    buttons: Res<ButtonInput<MouseButton>>,
    capture: Res<UiCapture>,
    window: Query<&Window, With<PrimaryWindow>>,
    mut cameras: Query<(&Camera, &GlobalTransform, &mut OrbitCamera)>,
    fleets: Query<(&FleetVisual, &Transform)>,
    play: Option<ResMut<Play>>,
    map: Option<Res<MapLayout>>,
    mut hover: ResMut<Hover>,
    mut toasts: ResMut<Toasts>,
    mut press: Local<Option<Vec2>>,
    mut last_click: Local<Option<(NodeId, f32)>>,
) {
    let (Some(mut play), Some(map)) = (play, map) else {
        hover.0 = None;
        return;
    };
    let Ok((camera, cam_t, mut orbit)) = cameras.single_mut() else { return };
    let cursor = window.single().ok().and_then(Window::cursor_position);
    let Some(cursor) = cursor.filter(|_| !capture.pointer) else {
        if hover.0.is_some() {
            hover.0 = None;
        }
        *press = None;
        return;
    };
    let era_nodes: Vec<&NodeId> = play.era().lanes.keys().collect();
    let right = cam_t.right().as_vec3();
    let mut items = Vec::new();
    for id in era_nodes {
        let Some(spot) = map.nodes.get(id) else { continue };
        let (Ok(c), Ok(edge)) = (
            camera.world_to_viewport(cam_t, spot.pos),
            camera.world_to_viewport(cam_t, spot.pos + right * spot.radius),
        ) else {
            continue;
        };
        items.push(Pickable { node: id.clone(), center: c, radius: c.distance(edge) * 1.2, fleet: false });
    }
    for (f, t) in &fleets {
        if let Ok(c) = camera.world_to_viewport(cam_t, t.translation) {
            items.push(Pickable { node: f.node.clone(), center: c, radius: MIN_PICK_PX, fleet: true });
        }
    }
    let hit = pick(&items, cursor).map(|p| p.node.clone());
    if hover.0 != hit {
        hover.0 = hit.clone();
    }

    if buttons.just_pressed(MouseButton::Left) {
        *press = Some(cursor);
    }
    if buttons.just_released(MouseButton::Left) {
        let was_click = press.take().is_some_and(|p| p.distance(cursor) < 5.0);
        if !was_click {
            return;
        }
        let now = time.elapsed_secs();
        match hit {
            Some(node) => {
                let double = last_click.as_ref().is_some_and(|(n, t)| *n == node && now - t < 0.4);
                *last_click = Some((node.clone(), now));
                if double {
                    orbit.focus(&map, &node);
                    return;
                }
                if let Err(e) = play.click_node(&node) {
                    toasts.push(e);
                }
            }
            None => {
                *last_click = None;
                if matches!(play.state.phase, Phase::Command) {
                    play.selected_node = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(node: &str, x: f32, r: f32, fleet: bool) -> Pickable {
        Pickable { node: node.into(), center: Vec2::new(x, 0.0), radius: r, fleet }
    }

    #[test]
    fn picking_prefers_fleets_and_respects_radius() {
        let items = vec![item("tat", 0.0, 40.0, false), item("tat", 20.0, 10.0, true), item("geo", 100.0, 30.0, false)];
        assert_eq!(pick(&items, Vec2::new(18.0, 0.0)).map(|p| p.fleet), Some(true));
        assert_eq!(pick(&items, Vec2::new(-30.0, 0.0)).map(|p| p.node.as_str()), Some("tat"));
        assert_eq!(pick(&items, Vec2::new(90.0, 0.0)).map(|p| p.node.as_str()), Some("geo"));
        assert!(pick(&items, Vec2::new(55.0, 50.0)).is_none());
        // Tiny on-screen nodes still get the minimum radius.
        let small = vec![item("star1", 0.0, 1.0, false)];
        assert!(pick(&small, Vec2::new(10.0, 0.0)).is_some());
    }

    #[test]
    fn flights_ease_from_lane_start_to_slot() {
        let to = Transform::from_xyz(10.0, 0.0, 0.0);
        let mut f = FleetFlight { from: Vec3::ZERO, to, elapsed: 0.0 };
        assert_eq!(f.position(), Vec3::ZERO);
        f.elapsed = HOP_SECONDS / 2.0;
        let mid = f.position();
        assert!((mid.x - 5.0).abs() < 1e-4 && mid.y > 0.0);
        f.elapsed = HOP_SECONDS;
        assert!(f.done());
        assert!((f.position() - to.translation).length() < 1e-4);
    }
}
