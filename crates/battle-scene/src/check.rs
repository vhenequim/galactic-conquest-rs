//! Sanity checks on a loaded scene: what a game would trip over if the
//! loader got a convention wrong (spawns inside walls, hubs inside
//! buildings, capture regions away from their posts, broken colliders).

use crate::{BattleScene, Owner, Shape};

/// Soldier capsule used to test spawn points: radius, height and the step
/// height a character controller climbs, metres.
pub const SOLDIER_RADIUS: f32 = 0.4;
pub const SOLDIER_HEIGHT: f32 = 1.8;
pub const SOLDIER_STEP: f32 = 0.3;

/// Radius of the soldier-height capsule tested at a hub centre on its floor.
pub const HUB_PROBE: f32 = 0.2;

/// Largest collider extent accepted as sane, metres.
pub const MAX_EXTENT: f32 = 2000.0;

/// What [`check`] found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CheckReport {
    pub spawn_points: usize,
    /// Spawn points whose soldier capsule touches a soldier-blocking
    /// collider (terrain excluded): `(post, spawn index, collider name)`.
    pub blocked_spawns: Vec<(String, usize, String)>,
    /// Spawn points below the ground by more than 10 cm.
    pub buried_spawns: Vec<(String, usize)>,
    /// Spawn points the loader moved up onto a floor (not a problem).
    pub raised_spawns: usize,
    /// Hubs where no soldier fits: a thin capsule ([`HUB_PROBE`]) standing on
    /// the hub's floor ([`crate::NavHub::floor`]) at its centre touches a
    /// soldier-blocking collider, or starts inside a primitive:
    /// `(hub, collider name)`.
    pub buried_hubs: Vec<(String, String)>,
    /// Hubs whose floor is more than 1 m above their stored height (roofs,
    /// walkways, decks; not a problem).
    pub raised_hubs: usize,
    /// Objective posts outside their own capture region.
    pub posts_outside_capture: Vec<String>,
    /// Objective posts without a capture region or without spawn points.
    pub incomplete_posts: Vec<String>,
    /// Colliders with non-finite numbers, empty meshes, or sizes that are
    /// zero, negative or over [`MAX_EXTENT`].
    pub bad_colliders: Vec<String>,
}

impl CheckReport {
    /// True when nothing was found.
    pub fn ok(&self) -> bool {
        self.problems().is_empty()
    }

    /// One line per problem.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        out.extend(self.blocked_spawns.iter().map(|(p, i, c)| format!("spawn {p}#{i} overlaps collider {c}")));
        out.extend(self.buried_spawns.iter().map(|(p, i)| format!("spawn {p}#{i} is below the ground")));
        out.extend(self.buried_hubs.iter().map(|(h, c)| format!("hub {h} is inside collider {c}")));
        out.extend(self.posts_outside_capture.iter().map(|p| format!("post {p} is outside its capture region")));
        out.extend(self.incomplete_posts.iter().map(|p| format!("post {p} has no capture region or no spawns")));
        out.extend(self.bad_colliders.iter().cloned());
        out
    }
}

fn instance_name(scene: &BattleScene, owner: Owner) -> String {
    match owner {
        Owner::Instance(i) => scene.render.instances.get(i).map_or_else(|| format!("#{i}"), |x| x.name.clone()),
        Owner::Terrain => "terrain".into(),
        Owner::Arena => "arena".into(),
    }
}

/// Run every check.
pub fn check(scene: &BattleScene) -> CheckReport {
    let mut r = CheckReport::default();
    let solids: Vec<_> = scene.colliders.iter().filter(|c| c.blocks.soldier && c.owner != Owner::Terrain).collect();
    for cp in &scene.command_posts {
        match &cp.capture {
            Some(v) if !v.contains(cp.pose.translation) => r.posts_outside_capture.push(cp.name.clone()),
            Some(_) if !cp.spawns.is_empty() => {}
            _ => r.incomplete_posts.push(cp.name.clone()),
        }
        for (i, sp) in cp.spawns.iter().enumerate() {
            r.spawn_points += 1;
            let p = sp.position;
            r.raised_spawns += usize::from(p[1] > sp.stored_y + 0.01);
            if p[1] < scene.ground_height(p[0], p[2]) - 0.1 {
                r.buried_spawns.push((cp.name.clone(), i));
            }
            if let Some(c) = solids.iter().find(|c| c.overlaps_capsule(p, SOLDIER_RADIUS, SOLDIER_HEIGHT, SOLDIER_STEP))
            {
                let name = format!("{} ({})", c.name, instance_name(scene, c.owner));
                r.blocked_spawns.push((cp.name.clone(), i, name));
            }
        }
    }
    for h in &scene.nav.hubs {
        let [x, y, z] = h.position;
        r.raised_hubs += usize::from(h.floor > y + 1.0);
        let feet = [x, h.floor, z];
        if let Some(c) = solids.iter().find(|c| c.overlaps_capsule(feet, HUB_PROBE, SOLDIER_HEIGHT, SOLDIER_STEP)) {
            r.buried_hubs.push((h.name.clone(), format!("{} ({})", c.name, instance_name(scene, c.owner))));
        }
    }
    for (i, c) in scene.colliders.iter().enumerate() {
        let who = || format!("collider {i} {} ({})", c.name, instance_name(scene, c.owner));
        let size = c.aabb.size();
        if !c.aabb.is_finite() || !c.pose.is_finite() || size.iter().any(|&s| !(0.0..=MAX_EXTENT).contains(&s)) {
            r.bad_colliders.push(format!("{} has bounds {:?}", who(), c.aabb));
            continue;
        }
        let bad = match &c.shape {
            Shape::TriMesh { vertices, triangles } => {
                triangles.is_empty() || triangles.iter().flatten().any(|&k| k as usize >= vertices.len())
            }
            Shape::Cuboid { half_extents } => half_extents.iter().any(|h| !(0.0..=MAX_EXTENT).contains(h)),
            Shape::Ball { radius } => !(*radius > 0.0 && *radius <= MAX_EXTENT),
            Shape::Cylinder { half_height, radius } => {
                !(*radius > 0.0 && *radius <= MAX_EXTENT && *half_height >= 0.0 && *half_height <= MAX_EXTENT)
            }
            Shape::HeightField(h) => {
                h.columns < 2 || h.rows < 2 || h.heights.len() != h.columns * h.rows || h.cell.is_nan() || h.cell <= 0.0
            }
        };
        if bad {
            r.bad_colliders.push(format!("{} has a degenerate shape", who()));
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arena_passes_and_a_moved_spawn_fails() {
        let mut s = crate::test_arena();
        let r = check(&s);
        assert!(r.ok(), "{:?}", r.problems());
        assert_eq!(r.spawn_points, 8);
        // Put a spawn inside the block and a hub inside the crate.
        s.command_posts[0].spawns[0].position = [-10.0, 0.0, 0.0];
        s.nav.hubs[1].position = [5.0, 0.0, 5.0];
        let r = check(&s);
        assert_eq!(r.blocked_spawns.len(), 1, "{:?}", r.problems());
        assert_eq!(r.buried_hubs.len(), 1, "{:?}", r.problems());
    }
}
