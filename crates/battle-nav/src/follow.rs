//! Path following: turns a [`NavPath`] into a steering direction each
//! tick.
//!
//! * A carrot 2.0 m ahead along the path (1.2 m on stairs and near an
//!   off-mesh step), never past the take-off point of a jump, drop or
//!   mantle. Jumps and mantles press jump (in pulses) while moving at the
//!   landing; drops walk off slowly; crouch steps hold crouch.
//! * Avoidance: neighbours within 4 m whose closest approach comes within
//!   1 s and passes under 0.8 m add a sideways term weighted `1 - t*`,
//!   head-on encounters going right; within 0.35 m of another capsule
//!   they push apart and walk behind a leader going the same way; in a
//!   passage under 1.5 m wide the higher id yields for 0.4 s.
//! * Off the cells (more than 0.6 m away), it walks to the nearest
//!   walkable cell within 3 m. Off the path (3 m aside or 2 m below), it
//!   plans again from where it is.
//! * Stuck: progress along the path under 30% of the commanded speed over
//!   1 s accumulates stuck time. Stage 1 at 0.75 s (jump and a 1 m side
//!   step), stage 2 at 2 s (a new plan avoiding the cells ahead, +20 per
//!   metre for 20 s), stage 3 at 5 s (reported as [`FollowStatus::Failed`]
//!   once so the brain picks a new goal; following continues if called
//!   again), stage 4 at 12 s (reported as `Stuck(4)`: the caller decides
//!   on a warp, then calls [`Follower::reset_stuck`]). A follower made with
//!   [`Follower::resume`] keeps the stuck clock of the one it replaces.

use glam::Vec3;

use crate::{NavMesh, NavPath, PathCost, PathRequest, StepKind};

/// The following soldier this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SteerAgent {
    pub feet: Vec3,
    pub velocity: Vec3,
    pub radius: f32,
    pub grounded: bool,
    /// The soldier's id (in doorways the higher id yields).
    pub id: u16,
    /// The soldier's top speed as a share of the nominal speeds below
    /// (1; a B2, which walks at 4.2 m/s, 0.6). Scales the stuck test, so a
    /// slow class is not taken for stuck at its own full speed.
    pub speed_scale: f32,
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

impl SpeedMode {
    /// The soldier's nominal speed in this mode, metres per second.
    pub fn nominal(self) -> f32 {
        match self {
            SpeedMode::Walk => 3.2,
            SpeedMode::Run => 7.0,
            SpeedMode::Sprint => 9.1,
            SpeedMode::CrouchWalk => 3.4,
        }
    }
}

/// Where the follower is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowStatus {
    Moving,
    Arrived,
    /// The path no longer fits (blocked, left it) and planning again from
    /// here failed: plan again or pick another goal.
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
    /// Press jump this tick (a rising edge presses; hold while true).
    pub jump: bool,
    pub crouch: bool,
    pub status: FollowStatus,
}

impl Steer {
    fn stand(status: FollowStatus) -> Steer {
        Steer { dir: Vec3::ZERO, speed: SpeedMode::Run, jump: false, crouch: false, status }
    }
}

/// Stuck time at which each stage starts, seconds.
const STAGES: [f32; 4] = [0.75, 2.0, 5.0, 12.0];
/// Extra side steps while stuck between the stages, seconds of stuck time.
const EXTRA_SIDE_STEPS: [f32; 2] = [3.5, 8.0];
/// Progress under this share of the commanded speed counts as stuck.
const STUCK_SHARE: f32 = 0.3;
const CARROT: f32 = 2.0;
const CARROT_SHORT: f32 = 1.2;
/// Avoidance looks this far, metres, and this far ahead in time, seconds.
const AVOID_RANGE: f32 = 4.0;
const AVOID_TIME: f32 = 1.0;
const AVOID_MISS: f32 = 0.8;
const YIELD_TIME: f32 = 0.4;
/// Gap kept between soldiers' capsules, metres.
const PERSONAL_GAP: f32 = 0.35;
/// Passages narrower than this (walkable cell width) make the higher id yield, metres.
const NARROW: f32 = 1.5;
/// The cost and life of the cells ahead of a stage 2 stuck spot.
const PENALTY_COST: f32 = 20.0;
const PENALTY_LIFE: f32 = 20.0;
const PENALTY_RADIUS: f32 = 1.0;

/// Penalty zones from stuck spots as a path cost.
struct Penalties<'a>(&'a [(Vec3, f32)]);

impl PathCost for Penalties<'_> {
    fn cell(&self, at: Vec3) -> f32 {
        let hit =
            self.0.iter().any(|(p, _)| (p.x - at.x).hypot(p.z - at.z) < PENALTY_RADIUS && (p.y - at.y).abs() < 1.5);
        if hit { PENALTY_COST } else { 0.0 }
    }
}

fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

/// Follows one path.
#[derive(Debug, Clone)]
pub struct Follower {
    path: NavPath,
    /// Index of the point steered toward.
    next: usize,
    arrive_radius: f32,
    goal: Vec3,
    clock: f32,
    /// (time, progress) samples, 10 a second, the last second.
    samples: Vec<(f32, f32)>,
    stuck_time: f32,
    stage: u8,
    extra_steps: u8,
    side_until: f32,
    side_dir: Vec3,
    side_sign: f32,
    jump_until: f32,
    yield_until: f32,
    /// The soldier stands still on purpose until then (a bot stopping to
    /// shoot): no stuck time, and the progress window starts afresh.
    hold_until: f32,
    yield_ready: f32,
    penalties: Vec<(Vec3, f32)>,
    recover: Option<Vec3>,
    next_check: f32,
    next_replan: f32,
    replans: u32,
    last_speed: SpeedMode,
    arrived: bool,
}

impl Follower {
    pub fn new(path: NavPath, arrive_radius: f32) -> Follower {
        let goal = path.points.last().map_or(Vec3::ZERO, |p| p.pos);
        Follower {
            path,
            next: 0,
            arrive_radius: arrive_radius.max(0.1),
            goal,
            clock: 0.0,
            samples: Vec::with_capacity(12),
            stuck_time: 0.0,
            stage: 0,
            extra_steps: 0,
            side_until: 0.0,
            side_dir: Vec3::ZERO,
            side_sign: 1.0,
            jump_until: 0.0,
            yield_until: 0.0,
            hold_until: 0.0,
            yield_ready: 0.0,
            penalties: Vec::new(),
            recover: None,
            next_check: 0.0,
            next_replan: 0.0,
            replans: 0,
            last_speed: SpeedMode::Run,
            arrived: false,
        }
    }

    /// A follower for a new path that keeps `prev`'s stuck clock, stage and
    /// avoided spots (a new goal picked after a stage 3 failure still
    /// reaches stage 4 if the soldier stays stuck).
    pub fn resume(path: NavPath, arrive_radius: f32, prev: &Follower) -> Follower {
        let mut f = Follower::new(path, arrive_radius);
        f.clock = prev.clock;
        f.stuck_time = prev.stuck_time;
        f.stage = prev.stage;
        f.extra_steps = prev.extra_steps;
        f.side_sign = prev.side_sign;
        f.penalties = prev.penalties.clone();
        f.next_replan = prev.next_replan;
        f
    }

    pub fn path(&self) -> &NavPath {
        &self.path
    }

    /// The point steered at.
    pub fn target(&self) -> Option<Vec3> {
        self.path.points.get(self.next).map(|p| p.pos)
    }

    /// Index of the point steered at.
    pub fn next_index(&self) -> usize {
        self.next
    }

    /// Seconds of stuck time so far.
    pub fn stuck_time(&self) -> f32 {
        self.stuck_time
    }

    /// Plans made by the follower itself (off the path, stage 2).
    pub fn replans(&self) -> u32 {
        self.replans
    }

    /// The caller stops the soldier on purpose for `seconds` (to shoot):
    /// standing still then is not being stuck.
    pub fn hold(&mut self, seconds: f32) {
        self.hold_until = self.hold_until.max(self.clock + seconds.max(0.0));
    }

    /// Clears the stuck clock (after the caller warped the soldier).
    pub fn reset_stuck(&mut self) {
        self.stuck_time = 0.0;
        self.stage = 0;
        self.extra_steps = 0;
        self.samples.clear();
        self.side_until = 0.0;
    }

    /// Path length from the start to the point at fraction `t` of the
    /// segment ending at `next`.
    fn progress_at(&self, t: f32) -> f32 {
        let pts = &self.path.points;
        let mut s = 0.0;
        for k in 1..self.next.min(pts.len()) {
            s += pts[k - 1].pos.distance(pts[k].pos);
        }
        if self.next >= 1 && self.next < pts.len() {
            s += t * pts[self.next - 1].pos.distance(pts[self.next].pos);
        }
        s
    }

    /// The current segment's start (the soldier when there is none) and
    /// the projection of `feet` on it as (point, t).
    fn project(&self, feet: Vec3) -> (Vec3, Vec3, f32) {
        let pts = &self.path.points;
        let target = pts[self.next].pos;
        let base = if self.next == 0 { feet } else { pts[self.next - 1].pos };
        let seg = flat(target - base);
        let len2 = seg.length_squared();
        let t = if len2 < 1e-6 { 1.0 } else { (flat(feet - base).dot(seg) / len2).clamp(0.0, 1.0) };
        (base, base.lerp(target, t), t)
    }

    fn replan(&mut self, nav: &NavMesh, from: Vec3) -> bool {
        let now = self.clock;
        self.penalties.retain(|(_, until)| *until > now);
        let req = PathRequest::new(from, self.goal);
        match nav.find_path(&req, &Penalties(&self.penalties)) {
            Ok(p) if !p.points.is_empty() => {
                self.path = p;
                self.next = 0;
                self.samples.clear();
                self.replans += 1;
                true
            }
            _ => false,
        }
    }

    /// Starts a side step (and a jump) away from the current heading.
    fn side_step(&mut self, me: &SteerAgent, nav: &NavMesh, heading: Vec3) {
        let heading = if heading.length_squared() > 1e-6 { heading } else { Vec3::Z };
        let right = Vec3::new(-heading.z, 0.0, heading.x);
        self.side_sign = -self.side_sign;
        let mut side = right * self.side_sign;
        if !nav.walkable_line(me.feet, me.feet + side) && nav.walkable_line(me.feet, me.feet - side) {
            side = -side;
        }
        self.side_dir = (side + heading * 0.3).normalize_or_zero();
        self.side_until = self.clock + 0.45;
        self.jump_until = self.clock + 0.15;
    }

    /// One tick of steering.
    pub fn steer(&mut self, me: &SteerAgent, nav: &NavMesh, near: &[Neighbor], dt: f32) -> Steer {
        self.clock += dt.max(0.0);
        if self.arrived {
            return Steer::stand(FollowStatus::Arrived);
        }
        if self.path.points.is_empty() {
            return Steer::stand(FollowStatus::Failed);
        }
        let grid = nav.grid();
        let feet = me.feet;
        let mut status = FollowStatus::Moving;

        // Advance past reached points.
        while self.next < self.path.points.len() {
            let p = self.path.points[self.next];
            let last = self.next + 1 == self.path.points.len();
            let hd = flat(p.pos - feet).length();
            let dy = feet.y - p.pos.y;
            let reached = if last {
                hd <= self.arrive_radius && dy.abs() < 1.5
            } else {
                match p.kind {
                    StepKind::Walk | StepKind::Crouch => {
                        (hd <= 0.6 && dy.abs() < 1.5) || (self.next > 0 && self.passed(feet, nav))
                    }
                    StepKind::Drop => {
                        let from_y = self.path.points[self.next.saturating_sub(1)].pos.y;
                        me.grounded && hd <= 1.8 && feet.y < from_y - 0.3 && dy.abs() < 0.8
                    }
                    StepKind::Jump | StepKind::Mantle => me.grounded && hd <= 1.0 && dy.abs() < 0.6,
                }
            };
            if !reached {
                break;
            }
            self.next += 1;
            self.samples.clear();
        }
        if self.next >= self.path.points.len() {
            self.arrived = true;
            return Steer::stand(FollowStatus::Arrived);
        }

        // Off the cells: walk back onto them.
        if self.clock >= self.next_check {
            self.next_check = self.clock + 0.25;
            if me.grounded && grid.nearest_cell(feet, 0.6).is_none() {
                self.recover = nav.nearest_walkable(feet, 3.0);
            } else {
                self.recover = None;
            }
            // Off the path: plan again from here.
            let (_, proj, _) = self.project(feet);
            let aside = flat(feet - proj).length();
            let below = proj.y - feet.y;
            let target_kind = self.path.points[self.next].kind;
            if me.grounded
                && self.recover.is_none()
                && !target_kind.is_offmesh()
                && (aside > 3.0 || below > 2.0)
                && self.clock >= self.next_replan
            {
                self.next_replan = self.clock + 1.0;
                if !self.replan(nav, feet) {
                    status = FollowStatus::NeedRepath;
                }
            }
        }
        if let Some(r) = self.recover {
            if flat(r - feet).length() < 0.2 {
                self.recover = None;
            } else {
                return Steer {
                    dir: flat(r - feet).normalize_or_zero(),
                    speed: SpeedMode::Walk,
                    jump: false,
                    crouch: grid.cell_at(r, 0.5, 0.5).is_some_and(|c| grid.crouch_only(c)),
                    status,
                };
            }
        }

        // The carrot.
        let pts = &self.path.points;
        let target = pts[self.next];
        let (base, proj, t) = self.project(feet);
        let seg_h = flat(target.pos - base).length();
        let steep = seg_h > 0.1 && (target.pos.y - base.y).abs() / seg_h > 0.25;
        let mut dir;
        let mut speed = SpeedMode::Run;
        let mut jump = false;
        let in_offmesh = target.kind.is_offmesh() && self.next > 0;
        if in_offmesh {
            dir = flat(target.pos - feet).normalize_or_zero();
            let takeoff = pts[self.next - 1].pos;
            let near_takeoff = flat(takeoff - feet).length() < 1.0;
            match target.kind {
                StepKind::Jump => jump = me.grounded && (near_takeoff || t > 0.1),
                StepKind::Mantle => jump = flat(target.pos - feet).length() < 1.8 && (self.clock % 0.5) < 0.3,
                _ => speed = SpeedMode::Walk,
            }
        } else {
            // Shorter on stairs and when an off-mesh step is close.
            let offmesh_soon = pts[self.next..].iter().take(3).any(|p| p.kind.is_offmesh())
                && pts[self.next..]
                    .iter()
                    .position(|p| p.kind.is_offmesh())
                    .is_some_and(|k| flat(pts[(self.next + k).saturating_sub(1)].pos - feet).length() < 3.0);
            let mut left = if steep || offmesh_soon { CARROT_SHORT } else { CARROT };
            let mut from = proj;
            let mut carrot;
            let mut k = self.next;
            loop {
                let to = pts[k].pos;
                let d = from.distance(to);
                if d >= left {
                    carrot = from + (to - from) * (left / d);
                    break;
                }
                left -= d;
                carrot = to;
                from = to;
                k += 1;
                if k >= pts.len() || pts[k].kind.is_offmesh() {
                    break;
                }
            }
            dir = flat(carrot - feet);
            if dir.length_squared() < 0.0025 {
                dir = flat(target.pos - feet);
            }
            dir = dir.normalize_or_zero();
            let next_drop = pts.get(self.next + 1).is_some_and(|p| p.kind == StepKind::Drop);
            if next_drop && flat(target.pos - feet).length() < 2.0 {
                speed = SpeedMode::Walk;
            }
            let last = self.next + 1 == pts.len();
            if last && self.arrive_radius < 1.0 && flat(target.pos - feet).length() < 1.5 {
                speed = SpeedMode::Walk;
            }
        }
        let crouch =
            target.kind == StepKind::Crouch || grid.cell_at(feet, 0.6, 0.6).is_some_and(|c| grid.crouch_only(c));
        if crouch {
            speed = SpeedMode::CrouchWalk;
        }
        let heading = dir;

        // Stuck tracking.
        let yielding = self.clock < self.yield_until;
        if self.clock < self.hold_until {
            self.samples.clear();
        }
        let progress = self.progress_at(t);
        if self.samples.last().is_none_or(|&(at, _)| self.clock - at >= 0.1) {
            self.samples.push((self.clock, progress));
            let now = self.clock;
            self.samples.retain(|&(at, _)| now - at <= 1.05);
        }
        if let Some(&(t0, p0)) = self.samples.first()
            && self.clock - t0 >= 0.95
            && !yielding
        {
            let rate = (progress - p0) / (self.clock - t0);
            if rate < STUCK_SHARE * self.last_speed.nominal() * me.speed_scale {
                self.stuck_time += dt;
            } else {
                self.stuck_time = 0.0;
                self.stage = 0;
                self.extra_steps = 0;
            }
        }
        let stage_due = STAGES.iter().take_while(|&&s| self.stuck_time >= s).count() as u8;
        if stage_due > self.stage {
            self.stage = stage_due;
            match stage_due {
                1 => {
                    self.side_step(me, nav, heading);
                    status = FollowStatus::Stuck(1);
                }
                2 => {
                    self.penalties.push((feet + heading * 1.0, self.clock + PENALTY_LIFE));
                    self.penalties.push((feet, self.clock + PENALTY_LIFE));
                    self.replan(nav, feet);
                    self.side_step(me, nav, heading);
                    status = FollowStatus::Stuck(2);
                }
                3 => {
                    self.side_step(me, nav, heading);
                    status = FollowStatus::Failed;
                }
                _ => {
                    status = FollowStatus::Stuck(4);
                    self.reset_stuck();
                }
            }
        } else if (self.extra_steps as usize) < EXTRA_SIDE_STEPS.len()
            && self.stuck_time >= EXTRA_SIDE_STEPS[self.extra_steps as usize]
        {
            self.extra_steps += 1;
            self.side_step(me, nav, heading);
        }
        if self.clock < self.jump_until {
            jump = true;
        }
        if self.clock < self.side_until {
            self.last_speed = speed;
            return Steer { dir: self.side_dir, speed, jump, crouch, status };
        }

        // Avoidance and yielding.
        if !in_offmesh && dir.length_squared() > 0.0 {
            if yielding {
                self.last_speed = SpeedMode::Walk;
                return Steer { dir: Vec3::ZERO, speed: SpeedMode::Walk, jump, crouch, status };
            }
            let right = Vec3::new(-dir.z, 0.0, dir.x);
            let mine = dir * speed.nominal();
            let mut avoid = Vec3::ZERO;
            let mut oncoming_lower = false;
            let mut close_leader = false;
            for n in near {
                if n.id == me.id {
                    continue;
                }
                let p = flat(n.pos - feet);
                let dist = p.length();
                if dist > AVOID_RANGE || (n.pos.y - feet.y).abs() > 1.5 {
                    continue;
                }
                let rsum = me.radius + n.radius;
                // Personal space: push apart, and walk behind a close leader going the same way.
                let personal = rsum + PERSONAL_GAP;
                if dist < personal {
                    let away = if dist > 1e-3 { -p / dist } else { right };
                    avoid += away * 2.0 * (1.0 - dist / personal).max(0.15);
                    if p.dot(dir) > 0.2 * dist && flat(n.vel).dot(dir) > 1.0 {
                        close_leader = true;
                    }
                }
                let v = flat(n.vel) - mine;
                let vv = v.length_squared();
                if vv < 1e-4 {
                    continue;
                }
                let ts = -p.dot(v) / vv;
                if ts <= 0.0 || ts >= AVOID_TIME {
                    continue;
                }
                let miss = p + v * ts;
                let m = miss.length();
                let limit = AVOID_MISS.max(rsum + 0.15);
                if m >= limit {
                    continue;
                }
                let mut lateral = if m > 0.05 { -miss / m } else { right };
                lateral -= dir * lateral.dot(dir);
                lateral = lateral.normalize_or(right);
                let head_on = flat(n.vel).dot(dir) < -0.5;
                if head_on && m < 0.35 {
                    lateral = right;
                }
                avoid += lateral * 2.0 * (1.0 - ts / AVOID_TIME) * (1.0 - 0.5 * m / limit);
                if head_on && n.id < me.id && p.dot(dir) > 0.0 && dist < 2.5 {
                    oncoming_lower = true;
                }
            }
            if oncoming_lower && self.clock >= self.yield_ready && narrow(nav, feet, right) {
                self.yield_until = self.clock + YIELD_TIME;
                self.yield_ready = self.clock + 1.5;
                self.last_speed = SpeedMode::Walk;
                return Steer { dir: Vec3::ZERO, speed: SpeedMode::Walk, jump, crouch, status };
            }
            if close_leader && speed == SpeedMode::Run {
                speed = SpeedMode::Walk;
            }
            if avoid.length_squared() > 1e-6 {
                let avoid = avoid.clamp_length_max(1.8);
                let turned = (dir + avoid).normalize_or_zero();
                if turned.length_squared() > 0.0 && nav.walkable_line(feet, feet + turned * 0.8) {
                    dir = turned;
                } else {
                    // Only sideways along the path's side that stays walkable.
                    let side = flat(avoid - dir * avoid.dot(dir));
                    let alt = (dir + side).normalize_or_zero();
                    if alt.length_squared() > 0.0 && nav.walkable_line(feet, feet + alt * 0.8) {
                        dir = alt;
                    }
                }
            }
        }
        self.last_speed = speed;
        Steer { dir, speed, jump, crouch, status }
    }

    /// True when the soldier has gone past the point steered at and can
    /// walk straight on to the one after.
    fn passed(&self, feet: Vec3, nav: &NavMesh) -> bool {
        let pts = &self.path.points;
        let (a, b) = (pts[self.next - 1].pos, pts[self.next].pos);
        let seg = flat(b - a);
        let len2 = seg.length_squared();
        if len2 < 1e-6 {
            return true;
        }
        let t = flat(feet - a).dot(seg) / len2;
        if t < 1.0 {
            return false;
        }
        let Some(after) = pts.get(self.next + 1) else { return false };
        !after.kind.is_offmesh() && nav.walkable_line(feet, after.pos)
    }
}

/// True when the walkable cells across `right` through `feet` span at
/// most [`NARROW`] (a doorway, not a corridor).
fn narrow(nav: &NavMesh, feet: Vec3, right: Vec3) -> bool {
    let g = nav.grid();
    let step = g.cell * 0.5;
    let open = |o: f32| g.cell_at(feet + right * o, 0.5, 0.5).is_some();
    let reach = |sign: f32| {
        let mut k = 1;
        while (k as f32) * step <= NARROW && open(sign * k as f32 * step) {
            k += 1;
        }
        (k - 1) as f32 * step
    };
    reach(1.0) + reach(-1.0) < NARROW
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PathPoint;

    #[test]
    fn steers_point_to_point_and_arrives() {
        // Open ground between the crate and the wall.
        let o = Vec3::new(0.0, 0.0, 8.0);
        let pts = [o, o + Vec3::new(5.0, 0.0, 0.0), o + Vec3::new(5.0, 0.0, 5.0)];
        let path =
            NavPath { points: pts.iter().map(|&pos| PathPoint { pos, kind: StepKind::Walk }).collect(), length: 10.0 };
        let scene = battle_scene::test_arena();
        let nav = NavMesh::build(&scene, &battle_sim::SceneWorld::build(&scene), &Default::default());
        let mut f = Follower::new(path, 0.5);
        let mut me =
            SteerAgent { feet: o, velocity: Vec3::ZERO, radius: 0.35, grounded: true, id: 0, speed_scale: 1.0 };
        let s = f.steer(&me, &nav, &[], 0.01);
        assert!(s.dir.abs_diff_eq(Vec3::X, 1e-5) && s.status == FollowStatus::Moving, "{s:?}");
        // Near the corner the carrot is already round it.
        me.feet = o + Vec3::new(4.0, 0.0, 0.0);
        let s = f.steer(&me, &nav, &[], 0.01);
        assert!(s.dir.x > 0.0 && s.dir.z > 0.0, "{s:?}");
        me.feet = o + Vec3::new(5.0, 0.0, 4.8);
        assert_eq!(f.steer(&me, &nav, &[], 0.01).status, FollowStatus::Arrived);
        assert_eq!(f.steer(&me, &nav, &[], 0.01).status, FollowStatus::Arrived, "stays arrived");
    }
}
