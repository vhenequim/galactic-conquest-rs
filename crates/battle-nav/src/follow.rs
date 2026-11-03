//! Path following: turns a [`NavPath`] into a steering direction each
//! tick, with avoidance between soldiers and stuck recovery (the nav
//! module's work). Skeleton: steers straight at the next point and
//! reports arrival.

use glam::Vec3;

use crate::{NavMesh, NavPath, StepKind};

/// The following soldier this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SteerAgent {
    pub feet: Vec3,
    pub velocity: Vec3,
    pub radius: f32,
    pub grounded: bool,
    /// The soldier's id (in doorways the higher id yields).
    pub id: u16,
}

/// Another soldier nearby.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Neighbor {
    pub pos: Vec3,
    pub vel: Vec3,
    pub radius: f32,
    pub id: u16,
    pub moving: bool,
}

/// How fast to go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeedMode {
    Walk,
    Run,
    Sprint,
    CrouchWalk,
}

/// Where the follower is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowStatus {
    Moving,
    Arrived,
    /// The path no longer fits (blocked, left it): plan again.
    NeedRepath,
    /// Stuck recovery at this stage (1 jump and side step, 2 replan, 3 new goal, 4 warp).
    Stuck(u8),
    Failed,
}

/// What to do this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Steer {
    /// Horizontal unit direction to move in, world space (zero to stand).
    pub dir: Vec3,
    pub speed: SpeedMode,
    pub jump: bool,
    pub crouch: bool,
    pub status: FollowStatus,
}

/// Follows one path.
#[derive(Debug, Clone)]
pub struct Follower {
    path: NavPath,
    next: usize,
    arrive_radius: f32,
}

impl Follower {
    pub fn new(path: NavPath, arrive_radius: f32) -> Follower {
        Follower { path, next: 0, arrive_radius: arrive_radius.max(0.1) }
    }

    pub fn path(&self) -> &NavPath {
        &self.path
    }

    /// The point steered at.
    pub fn target(&self) -> Option<Vec3> {
        self.path.points.get(self.next).map(|p| p.pos)
    }

    /// One tick of steering.
    pub fn steer(&mut self, me: &SteerAgent, _nav: &NavMesh, _near: &[Neighbor], _dt: f32) -> Steer {
        let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z);
        while let Some(p) = self.path.points.get(self.next) {
            let last = self.next + 1 == self.path.points.len();
            let reach = if last { self.arrive_radius } else { self.arrive_radius.max(0.8) };
            if flat(p.pos - me.feet).length() > reach {
                break;
            }
            self.next += 1;
        }
        let Some(p) = self.path.points.get(self.next) else {
            return Steer {
                dir: Vec3::ZERO,
                speed: SpeedMode::Run,
                jump: false,
                crouch: false,
                status: FollowStatus::Arrived,
            };
        };
        Steer {
            dir: flat(p.pos - me.feet).normalize_or_zero(),
            speed: SpeedMode::Run,
            jump: matches!(p.kind, StepKind::Jump | StepKind::Mantle),
            crouch: p.kind == StepKind::Crouch,
            status: FollowStatus::Moving,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PathPoint;

    #[test]
    fn steers_point_to_point_and_arrives() {
        let pts = [Vec3::ZERO, Vec3::new(5.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 5.0)];
        let path =
            NavPath { points: pts.iter().map(|&pos| PathPoint { pos, kind: StepKind::Walk }).collect(), length: 10.0 };
        let scene = battle_scene::test_arena();
        let nav = NavMesh::build(&scene, &battle_sim::SceneWorld::build(&scene), &Default::default());
        let mut f = Follower::new(path, 0.5);
        let mut me = SteerAgent { feet: Vec3::ZERO, velocity: Vec3::ZERO, radius: 0.35, grounded: true, id: 0 };
        let s = f.steer(&me, &nav, &[], 0.01);
        assert!(s.dir.abs_diff_eq(Vec3::X, 1e-5) && s.status == FollowStatus::Moving);
        me.feet = Vec3::new(4.9, 0.0, 0.3);
        assert!(f.steer(&me, &nav, &[], 0.01).dir.abs_diff_eq(Vec3::new(0.1, 0.0, 4.7).normalize(), 1e-4));
        me.feet = Vec3::new(5.0, 0.0, 4.8);
        assert_eq!(f.steer(&me, &nav, &[], 0.01).status, FollowStatus::Arrived);
    }
}
