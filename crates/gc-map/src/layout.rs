//! Where things are on the map: node positions and sizes, fleet slots and
//! focus cameras, taken from the scene for the nodes of the current era.

use std::collections::BTreeMap;

use bevy::math::{Quat, Vec3};
use bevy::prelude::{Resource, Transform};
use gc_core::Team;
use gc_core::rules::{Era, NodeId};
use gc_scene::GalaxyScene;

use crate::convert::pose_to_transform;

/// One node of the era on the map.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeSpot {
    pub pos: Vec3,
    /// Radius of what is drawn there (the planet's bounding sphere).
    pub radius: f32,
    /// Where a fleet of team 1 and of team 2 sits.
    pub fleet: [Transform; 2],
    /// The node's own camera placement, if the scene has one.
    pub camera: Option<Transform>,
    /// The scene has a model to draw here.
    pub has_model: bool,
}

/// The era's nodes on the map and the extent of the whole.
#[derive(Resource, Debug, Clone, Default)]
pub struct MapLayout {
    pub nodes: BTreeMap<NodeId, NodeSpot>,
    pub center: Vec3,
    /// Radius of a sphere around `center` holding every node.
    pub extent: f32,
}

impl MapLayout {
    pub fn pos(&self, node: &str) -> Option<Vec3> {
        self.nodes.get(node).map(|n| n.pos)
    }

    /// Where `team`'s fleet at `node` is drawn.
    pub fn fleet_transform(&self, node: &str, team: Team) -> Option<Transform> {
        self.nodes.get(node).map(|n| n.fleet[team.index()])
    }
}

/// A node read from the scene: placement, radius, whether it has a model,
/// fleet slots and camera.
type Found = (Transform, f32, bool, Vec<Transform>, Option<Transform>);

/// The world-space bounding radius of a model drawn with `t`.
fn scaled_radius(bounds: [f32; 4], t: &Transform) -> f32 {
    let r = bounds[3] * t.scale.abs().max_element();
    if r.is_finite() && r > 0.0 { r } else { 0.0 }
}

/// Lays out the era's nodes from the scene. Nodes the scene lacks (a
/// partial or placeholder scene) are put on a ring around the others so the
/// map stays playable. Missing fleet slots are offset from the node.
///
/// A scene without any model is [`gc_scene::placeholder`]: its nodes sit
/// on a circle in id order, which tangles the lanes, so they are spread out
/// along the lanes ([`relax`]) and the fleets are put beside the spheres.
pub fn layout(scene: &GalaxyScene, era: &Era) -> MapLayout {
    let placeholder = scene.models.is_empty();
    let mut found: BTreeMap<NodeId, Found> = BTreeMap::new();
    for id in era.lanes.keys() {
        let Some(node) = scene.nodes.get(id) else { continue };
        let t = pose_to_transform(&node.pose);
        let model = node.model.as_ref().and_then(|m| scene.models.get(m));
        let radius = model.map_or(0.0, |m| scaled_radius(m.bounds, &t));
        let slots = if placeholder { Vec::new() } else { node.fleet_slots.iter().map(pose_to_transform).collect() };
        let camera = node.camera.as_ref().map(pose_to_transform);
        found.insert(id.clone(), (t, radius, model.is_some(), slots, camera));
    }

    // Size of nodes without a model: a fraction of the typical planet, or
    // of the map when there is no model at all.
    let positions: Vec<Vec3> = found.values().map(|f| f.0.translation).collect();
    let (center, extent) = bounds(&positions);
    let mut radii: Vec<f32> = found.values().map(|f| f.1).filter(|&r| r > 0.0).collect();
    radii.sort_by(f32::total_cmp);
    let typical = radii.get(radii.len() / 2).copied().unwrap_or((extent / 25.0).max(1.0));

    let missing: Vec<&NodeId> = era.lanes.keys().filter(|id| !found.contains_key(*id)).collect();
    let ring = extent.max(typical * 10.0) * 1.3;
    let mut nodes = BTreeMap::new();
    for (i, id) in missing.iter().enumerate() {
        let a = i as f32 / missing.len() as f32 * std::f32::consts::TAU;
        let t = Transform::from_translation(center + Vec3::new(a.cos(), 0.0, a.sin()) * ring);
        found.insert((*id).clone(), (t, 0.0, false, Vec::new(), None));
    }
    if placeholder {
        let ids: Vec<NodeId> = found.keys().cloned().collect();
        let start: Vec<Vec3> = found.values().map(|f| f.0.translation).collect();
        let edges = era
            .lanes
            .iter()
            .flat_map(|(a, next)| next.iter().map(move |b| (a, b)))
            .filter_map(|(a, b)| Some((ids.iter().position(|i| i == a)?, ids.iter().position(|i| i == b)?)))
            .collect::<Vec<_>>();
        for (f, p) in found.values_mut().zip(relax(&start, &edges)) {
            f.0.translation = p;
        }
    }
    for (id, (t, radius, has_model, slots, camera)) in found {
        let is_planet = era.is_planet(&id);
        let radius = if radius > 0.0 {
            radius
        } else if is_planet {
            typical
        } else {
            typical * 0.35
        };
        let fleet = fleet_slots(t.translation, radius, &slots);
        nodes.insert(id, NodeSpot { pos: t.translation, radius, fleet, camera, has_model });
    }
    let all: Vec<Vec3> = nodes.values().map(|n| n.pos).collect();
    let (center, extent) = bounds(&all);
    MapLayout { nodes, center, extent: extent.max(typical * 4.0) }
}

/// Fleet placements for team 1 and team 2: the scene's slots in order, or
/// beside the node (team 1 on one side, team 2 on the other) when missing.
pub fn fleet_slots(pos: Vec3, radius: f32, slots: &[Transform]) -> [Transform; 2] {
    let beside = |side: f32| {
        Transform::from_translation(pos + Vec3::new(side * radius * 1.6, radius * 0.9, 0.0))
            .with_rotation(Quat::from_rotation_y(side * std::f32::consts::FRAC_PI_2))
    };
    match slots {
        [] => [beside(-1.0), beside(1.0)],
        [one] => {
            // The second fleet mirrors the first through the node.
            let mut two = *one;
            two.translation =
                pos + (pos - one.translation).reject_from(Vec3::Y) + Vec3::Y * (one.translation.y - pos.y);
            if (two.translation - one.translation).length() < radius * 0.5 {
                two = beside(1.0);
            }
            [*one, two]
        }
        [one, two, ..] => [*one, *two],
    }
}

/// Spreads nodes in the XZ plane so that linked nodes are close and the
/// others apart (Fruchterman-Reingold, fixed iteration count, so the
/// result only depends on the input). Keeps the centre and the extent.
pub fn relax(start: &[Vec3], edges: &[(usize, usize)]) -> Vec<Vec3> {
    let n = start.len();
    if n < 3 {
        return start.to_vec();
    }
    let (center, extent) = bounds(start);
    let mut p: Vec<bevy::math::Vec2> =
        start.iter().map(|v| bevy::math::Vec2::new(v.x - center.x, v.z - center.z) / extent).collect();
    let k = (std::f32::consts::PI / n as f32).sqrt() * 0.9;
    let mut temp = 0.1f32;
    for _ in 0..400 {
        let mut d = vec![bevy::math::Vec2::ZERO; n];
        for i in 0..n {
            for j in (i + 1)..n {
                let delta = p[i] - p[j];
                let dist = delta.length().max(1e-3);
                let f = delta / dist * (k * k / dist);
                d[i] += f;
                d[j] -= f;
            }
        }
        for &(a, b) in edges {
            if a == b {
                continue;
            }
            let delta = p[a] - p[b];
            let dist = delta.length().max(1e-3);
            let f = delta / dist * (dist * dist / k) * 0.5;
            d[a] -= f;
            d[b] += f;
        }
        for i in 0..n {
            // A weak pull to the centre keeps loose parts on the map.
            let pull = -p[i] * 0.05;
            let step = d[i] + pull;
            let len = step.length();
            if len > 0.0 {
                p[i] += step / len * len.min(temp);
            }
        }
        temp = (temp * 0.985).max(0.002);
    }
    let reach = p.iter().map(|v| v.length()).fold(1e-3f32, f32::max);
    p.iter()
        .zip(start)
        .map(|(v, s)| Vec3::new(center.x + v.x / reach * extent, s.y, center.z + v.y / reach * extent))
        .collect()
}

/// Centre and radius of the smallest axis-aligned box's bounding sphere.
fn bounds(points: &[Vec3]) -> (Vec3, f32) {
    let Some(first) = points.first() else { return (Vec3::ZERO, 100.0) };
    let (mut lo, mut hi) = (*first, *first);
    for p in points {
        lo = lo.min(*p);
        hi = hi.max(*p);
    }
    let center = (lo + hi) * 0.5;
    (center, ((hi - lo) * 0.5).length().max(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::tests::tiny_rules;
    use gc_scene::{Model, Node, Pose};

    #[test]
    fn placeholder_scene_lays_out_every_node() {
        let rules = tiny_rules();
        let era = &rules.eras["cw"];
        let scene = gc_scene::placeholder(&era.lanes);
        let l = layout(&scene, era);
        assert_eq!(l.nodes.len(), 4);
        let a = &l.nodes["aaa"];
        let s = &l.nodes["star1"];
        assert!(a.radius > s.radius, "planets are bigger than deep-space markers");
        // Placeholder fleets sit beside the sphere, one team on each side.
        assert!((a.fleet[0].translation - a.pos).length() > a.radius);
        assert!((a.fleet[1].translation - a.fleet[0].translation).length() > a.radius);
        assert!(l.extent >= 100.0);
        // Linked nodes end up closer than the average pair.
        let d = |x: &str, y: &str| l.nodes[x].pos.distance(l.nodes[y].pos);
        assert!(d("aaa", "ccc") < d("aaa", "bbb") + d("bbb", "ccc"));
    }

    #[test]
    fn models_give_sizes_and_missing_nodes_still_appear() {
        let rules = tiny_rules();
        let era = &rules.eras["cw"];
        let mut scene = GalaxyScene::default();
        scene.models.insert("p".into(), Model { name: "p".into(), parts: vec![], bounds: [0.0, 0.0, 0.0, 5.0] });
        let pose =
            Pose { rotation: [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 2.0]], translation: [100.0, 0.0, 0.0] };
        scene.nodes.insert(
            "aaa".into(),
            Node {
                id: "aaa".into(),
                pose,
                class: "gal_prp_a".into(),
                model: Some("p".into()),
                fleet_slots: vec![Pose::at([110.0, 0.0, 0.0]), Pose::at([90.0, 0.0, 0.0])],
                camera: Some(Pose::at([100.0, 50.0, 50.0])),
            },
        );
        let l = layout(&scene, era);
        let a = &l.nodes["aaa"];
        assert_eq!(a.radius, 10.0);
        assert!(a.has_model);
        assert_eq!(a.fleet[1].translation, Vec3::new(90.0, 0.0, 0.0));
        assert_eq!(a.camera.map(|c| c.translation), Some(Vec3::new(100.0, 50.0, 50.0)));
        assert_eq!(l.nodes.len(), 4, "nodes missing from the scene are placed anyway");
        assert!(l.nodes.values().all(|n| n.pos.is_finite()));
    }

    #[test]
    fn relaxing_untangles_and_keeps_size() {
        // Six nodes on a circle with a chain that zigzags across it.
        let start: Vec<Vec3> = (0..6)
            .map(|i| {
                let a = i as f32 * std::f32::consts::TAU / 6.0 + i as f32 * 0.05;
                Vec3::new(a.cos(), 0.5, a.sin()) * 10.0
            })
            .collect();
        let edges = [(0, 3), (3, 1), (1, 4), (4, 2), (2, 5)];
        let length = |p: &[Vec3]| edges.iter().map(|&(a, b)| p[a].distance(p[b])).sum::<f32>();
        let p = relax(&start, &edges);
        assert_eq!(p.len(), 6);
        assert!(p.iter().all(|v| v.is_finite() && v.y == 5.0));
        assert!(length(&p) < 0.8 * length(&start), "{} vs {}", length(&p), length(&start));
        let (c0, e0) = bounds(&start);
        let reach = p.iter().map(|v| Vec3::new(v.x - c0.x, 0.0, v.z - c0.z).length()).fold(0.0, f32::max);
        assert!((reach - e0).abs() < 1e-3);
        assert_eq!(relax(&start[..2], &[]), start[..2].to_vec());
    }

    #[test]
    fn missing_slots_are_offset() {
        let [a, b] = fleet_slots(Vec3::ZERO, 2.0, &[]);
        assert!(a.translation.x < 0.0 && b.translation.x > 0.0);
        let one = Transform::from_xyz(3.0, 1.0, 0.0);
        let [a, b] = fleet_slots(Vec3::ZERO, 2.0, &[one]);
        assert_eq!(a, one);
        assert!((b.translation - Vec3::new(-3.0, 1.0, 0.0)).length() < 1e-5);
    }
}
