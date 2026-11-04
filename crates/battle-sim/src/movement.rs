//! The first-person character controller: a kinematic capsule moved by a
//! Source-style integrator, pure and stepped at a fixed rate.
//!
//! * Ground: friction then acceleration towards the wish velocity, so run
//!   speed is reached in [`time_to_speed`] seconds and stopping takes
//!   about as long. Walk, run, sprint (forward only), crouch and the ADS
//!   speed penalty only change the wish speed.
//! * Air: gravity integrated exactly for a constant acceleration (the jump
//!   apex equals [`MoveTuning::jump_height`]), weak air control that never
//!   adds speed past the take-off or wish speed, coyote time and jump
//!   buffering.
//! * Slide: crouch while fast starts a slide with a speed boost, constant
//!   deceleration, gravity along slopes and a little steering.
//! * Collision: collide-and-slide against a [`CollisionWorld`] with a skin
//!   gap, step-up onto stairs, ground snapping down steps and slopes,
//!   steep surfaces act as walls, and a mantle onto ledges up to chest
//!   height.
//!
//! Yaw is in radians around +Y; yaw 0 looks along -Z (Bevy's camera
//! convention), so forward is `(-sin yaw, 0, -cos yaw)`.

use glam::{Vec2, Vec3};

use crate::collide::{Body, CollisionWorld, Contact, SweepHit};
use crate::tuning::MoveTuning;

/// Gap kept between the capsule and every surface, metres.
pub const SKIN: f32 = 0.01;
/// How far below the feet the ground is looked for when airborne.
const GROUND_PROBE: f32 = 0.04;
/// Largest push out of geometry in one step, metres.
const MAX_DEPENETRATION: f32 = 0.5;

/// What the player asks for in one step.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MoveInput {
    /// Wanted direction in the view's frame: x right, y forward; length up to 1.
    pub wish: Vec2,
    /// View yaw in radians.
    pub yaw: f32,
    /// Jump went down since the last step.
    pub jump_pressed: bool,
    pub jump_held: bool,
    /// Wants to be crouched (hold or toggle already resolved).
    pub crouch: bool,
    /// Crouch went down since the last step (starts slides).
    pub crouch_pressed: bool,
    /// Wants to sprint (the caller cancels it for aiming or firing).
    pub sprint: bool,
    pub walk: bool,
    /// Aim-down-sights amount, 0 to 1 (slows movement).
    pub ads: f32,
}

/// The controller's mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MoveMode {
    Walk,
    Slide,
    /// Climbing onto a ledge along a fixed path.
    Mantle {
        start: Vec3,
        end: Vec3,
        elapsed: f32,
        duration: f32,
        /// Velocity once on top.
        exit: Vec3,
    },
}

/// What happened in one step (for sound, camera and effects).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MoveEvents {
    pub jumped: bool,
    /// Landed this step, with the downward speed at impact.
    pub landed: Option<f32>,
    pub footstep: bool,
    pub slide_started: bool,
    pub mantle_started: bool,
    pub stepped_up: bool,
}

/// The controller's state.
#[derive(Debug, Clone, PartialEq)]
pub struct MoveState {
    /// Lowest point of the capsule.
    pub feet: Vec3,
    pub velocity: Vec3,
    pub grounded: bool,
    pub ground_normal: Vec3,
    /// The capsule is at crouch height.
    pub crouched: bool,
    /// Eye height above the feet, smoothed between stand and crouch.
    pub eye: f32,
    pub mode: MoveMode,
    /// Sprinting this step.
    pub sprinting: bool,
    /// Seconds since the ground was left.
    pub air_time: f32,
    /// Seconds a buffered jump stays wanted.
    pub jump_buffer: f32,
    /// Coyote time still applies (false after a jump until landing).
    pub coyote_ok: bool,
    pub slide_cooldown: f32,
    /// Head bob and footstep phase: one unit per two footsteps.
    pub step_phase: f32,
    /// The last step moved without touching anything but the ground below,
    /// so the body cannot have sunk into anything and the next step skips
    /// the push out of geometry. False after [`MoveState::new`]; whoever
    /// moves `feet` by hand sets it false.
    pub clear: bool,
}

impl MoveState {
    /// Standing at `feet`, at rest; the first step finds the ground.
    pub fn new(feet: Vec3, t: &MoveTuning) -> MoveState {
        MoveState {
            feet,
            velocity: Vec3::ZERO,
            grounded: false,
            ground_normal: Vec3::Y,
            crouched: false,
            eye: t.eye_stand,
            mode: MoveMode::Walk,
            sprinting: false,
            air_time: 0.0,
            jump_buffer: 0.0,
            coyote_ok: false,
            slide_cooldown: 0.0,
            step_phase: 0.0,
            clear: false,
        }
    }

    /// The capsule at the current crouch state.
    pub fn body(&self, t: &MoveTuning) -> Body {
        Body { radius: t.radius, height: if self.crouched { t.crouch_height } else { t.stand_height } }
    }

    /// The eye's position.
    pub fn eye_position(&self) -> Vec3 {
        self.feet + Vec3::Y * self.eye
    }

    /// Horizontal speed.
    pub fn speed(&self) -> f32 {
        Vec2::new(self.velocity.x, self.velocity.z).length()
    }

    pub fn is_sliding(&self) -> bool {
        self.mode == MoveMode::Slide
    }

    pub fn is_mantling(&self) -> bool {
        matches!(self.mode, MoveMode::Mantle { .. })
    }

    /// A short name of the state for the debug overlay.
    pub fn label(&self) -> &'static str {
        match self.mode {
            MoveMode::Mantle { .. } => "mantle",
            MoveMode::Slide => "slide",
            MoveMode::Walk if !self.grounded => "air",
            MoveMode::Walk if self.sprinting => "sprint",
            MoveMode::Walk if self.crouched => "crouch",
            MoveMode::Walk => "ground",
        }
    }

    /// Advances the controller by `dt` seconds.
    pub fn step(&mut self, input: &MoveInput, t: &MoveTuning, world: &impl CollisionWorld, dt: f32) -> MoveEvents {
        let mut ev = MoveEvents::default();
        if dt.is_nan() || dt <= 0.0 {
            return ev;
        }
        let walk_y = t.walkable_normal_y();
        let (fwd, right) = basis(input.yaw);
        self.slide_cooldown = (self.slide_cooldown - dt).max(0.0);
        self.jump_buffer = (self.jump_buffer - dt).max(0.0);
        if input.jump_pressed {
            self.jump_buffer = t.jump_buffer.max(1e-6);
        }

        if self.is_mantling() {
            self.clear = false;
            self.step_mantle(dt, world, t, walk_y);
            self.smooth_eye(t, dt);
            return ev;
        }

        if !self.clear {
            self.depenetrate(world, t);
        }
        self.clear = false;
        let mut touched = false;

        // Crouch: shrinking is always possible, standing needs headroom.
        let want_crouch = input.crouch || self.is_sliding();
        if want_crouch {
            self.crouched = true;
        } else if self.crouched && self.can_stand(world, t) {
            self.crouched = false;
        }

        let hvel = Vec3::new(self.velocity.x, 0.0, self.velocity.z);
        self.sprinting = input.sprint && input.wish.y > 0.3 && !self.crouched && !self.is_sliding();

        // Slide start.
        if input.crouch_pressed && self.grounded && self.mode == MoveMode::Walk && hvel.length() >= t.slide_min_speed {
            self.start_slide(t);
            ev.slide_started = true;
        }

        // Jump, vault or mantle.
        let can_coyote = !self.grounded && self.coyote_ok && self.air_time <= t.coyote_time;
        let wants_forward = input.wish.y > 0.5;
        if self.jump_buffer > 0.0 && (self.grounded || can_coyote) {
            if wants_forward && let Some((end, height)) = self.find_mantle(world, t, fwd, walk_y) {
                self.start_mantle(end, height, fwd, t);
                ev.mantle_started = true;
                self.smooth_eye(t, dt);
                return ev;
            }
            self.velocity.y = t.jump_speed();
            self.grounded = false;
            self.coyote_ok = false;
            self.jump_buffer = 0.0;
            if self.is_sliding() {
                self.mode = MoveMode::Walk;
            }
            ev.jumped = true;
        } else if !self.grounded
            && wants_forward
            && (input.jump_held || self.jump_buffer > 0.0)
            && let Some((end, height)) = self.find_mantle(world, t, fwd, walk_y)
        {
            self.start_mantle(end, height, fwd, t);
            ev.mantle_started = true;
            self.smooth_eye(t, dt);
            return ev;
        }

        // Velocity.
        let mut hvel = Vec3::new(self.velocity.x, 0.0, self.velocity.z);
        let wish_dir_local = input.wish.clamp_length_max(1.0);
        let (wish_dir, wish_speed) = self.wish(input, wish_dir_local, fwd, right, t);
        if self.grounded {
            if self.is_sliding() {
                hvel = self.slide_velocity(hvel, wish_dir, t, dt);
                if hvel.length() < t.slide_exit_speed || !input.crouch {
                    self.mode = MoveMode::Walk;
                    self.slide_cooldown = t.slide_cooldown;
                }
            } else {
                // Accelerating never takes the speed past the wish speed or
                // what it already was: running into a wall at an angle, or
                // turning, gains nothing.
                let before = hvel.length();
                hvel = friction(hvel, t.friction, t.stop_speed, dt);
                hvel = accelerate(hvel, wish_dir, wish_speed, t.ground_accel, dt);
                let (cap, after) = (before.max(wish_speed), hvel.length());
                if after > cap && after > 0.0 {
                    hvel *= cap / after;
                }
            }
        } else {
            let before = hvel.length();
            hvel = accelerate(hvel, wish_dir, wish_speed, t.air_accel, dt);
            let cap = before.max(wish_speed);
            let after = hvel.length();
            if after > cap && after > 0.0 {
                hvel *= cap / after;
            }
        }

        // Move.
        let was_grounded = self.grounded;
        let start = self.feet;
        let mut fall_speed = 0.0;
        if self.grounded {
            let n = self.ground_normal;
            let mut delta = hvel * dt;
            if n.y > 1e-3 {
                delta.y = -(n.x * delta.x + n.z * delta.z) / n.y;
            }
            self.velocity = hvel;
            let body = self.body(t);
            let (a, va, steep, hit) = slide_move(world, body, self.feet, delta, self.velocity, true, walk_y);
            touched |= hit;
            self.feet = a;
            self.velocity = va;
            if steep && t.step_height > 0.0 {
                let flat = Vec3::new(delta.x, 0.0, delta.z);
                if let Some((b, vb)) = self.try_step_up(world, body, start, flat, hvel, t, walk_y)
                    && horizontal(b - start).length() > horizontal(a - start).length() + 1e-4
                {
                    ev.stepped_up = b.y - start.y > 0.05;
                    self.feet = b;
                    self.velocity = vb;
                }
            }
            self.velocity.y = 0.0;
        } else {
            let g = Vec3::new(0.0, -t.gravity, 0.0);
            let mut vel = Vec3::new(hvel.x, self.velocity.y, hvel.z);
            let delta = vel * dt + 0.5 * g * dt * dt;
            vel += g * dt;
            fall_speed = (-vel.y).max(0.0);
            let (p, v, _, hit) = slide_move(world, self.body(t), self.feet, delta, vel, false, walk_y);
            touched |= hit;
            self.feet = p;
            self.velocity = v;
        }

        // Ground.
        let probe = if was_grounded && !ev.jumped { t.step_height + SKIN } else { GROUND_PROBE };
        let mut on_ground = None;
        if self.velocity.y <= 1e-3
            && let Some(hit) = world.sweep(self.body(t), self.feet, Vec3::NEG_Y, probe)
            && let Some((normal, _)) = ground_normal(world, &hit, walk_y)
        {
            on_ground = Some((hit, normal));
        }
        // Resting closer to the ground than half the skin needs the push out.
        touched |= on_ground.is_some_and(|(hit, _)| hit.distance < SKIN * 0.5);
        if let Some((hit, normal)) = on_ground {
            self.feet.y -= (hit.distance - SKIN).max(0.0);
            self.ground_normal = normal;
            self.velocity.y = 0.0;
            if !self.grounded {
                ev.landed = Some(fall_speed);
                ev.footstep = true;
                self.coyote_ok = true;
                // Landing fast with crouch held goes straight into a slide.
                if input.crouch && self.speed() >= t.slide_min_speed && !self.is_sliding() {
                    self.start_slide(t);
                    ev.slide_started = true;
                }
            }
            self.grounded = true;
            self.air_time = 0.0;
        } else {
            if self.grounded {
                self.air_time = 0.0;
            } else {
                self.air_time += dt;
            }
            self.grounded = false;
            self.ground_normal = Vec3::Y;
            if self.is_sliding() {
                self.mode = MoveMode::Walk;
            }
        }

        // Footsteps and head bob.
        if self.grounded && self.mode == MoveMode::Walk {
            let before = self.step_phase;
            self.step_phase += self.speed() * dt / (2.0 * t.stride_length);
            if (before * 2.0).floor() != (self.step_phase * 2.0).floor() {
                ev.footstep = true;
            }
            self.step_phase %= 1000.0;
        }
        self.smooth_eye(t, dt);
        self.clear = !touched;
        ev
    }

    /// Pushes the body by `delta` (horizontal; soft separation between
    /// soldiers) with collide-and-slide, so it never goes into a wall. A
    /// grounded body follows the ground's slope and stays on the ground.
    /// The velocity is kept.
    pub fn nudge(&mut self, delta: Vec3, t: &MoveTuning, world: &impl CollisionWorld) {
        let mut delta = Vec3::new(delta.x, 0.0, delta.z);
        if delta.length_squared() < 1e-12 || self.is_mantling() {
            return;
        }
        let walk_y = t.walkable_normal_y();
        let body = self.body(t);
        if self.grounded {
            let n = self.ground_normal;
            if n.y > 1e-3 {
                delta.y = -(n.x * delta.x + n.z * delta.z) / n.y;
            }
        }
        let (p, _, _, hit) = slide_move(world, body, self.feet, delta, Vec3::ZERO, self.grounded, walk_y);
        self.feet = p;
        if hit {
            self.clear = false;
        }
        if self.grounded
            && let Some(down) = world.sweep(body, self.feet, Vec3::NEG_Y, t.step_height + SKIN)
            && let Some((normal, _)) = ground_normal(world, &down, walk_y)
        {
            self.feet.y -= (down.distance - SKIN).max(0.0);
            self.ground_normal = normal;
            if down.distance < SKIN * 0.5 {
                self.clear = false;
            }
        }
    }

    /// Wish direction (world, unit or zero) and speed for this step.
    fn wish(&self, input: &MoveInput, local: Vec2, fwd: Vec3, right: Vec3, t: &MoveTuning) -> (Vec3, f32) {
        if local.length_squared() < 1e-6 {
            return (Vec3::ZERO, 0.0);
        }
        // Speeds form an ellipse: forward, back and strafe can differ.
        let forward_speed =
            if local.y >= 0.0 { if self.sprinting { t.sprint_speed } else { t.run_speed } } else { t.back_speed };
        let scaled = Vec2::new(local.x * t.strafe_speed, local.y * forward_speed);
        let mut speed = scaled.length();
        let dir_local = scaled / speed;
        if self.crouched {
            speed = speed.min(t.crouch_speed * local.length());
        } else if input.walk {
            speed = speed.min(t.walk_speed * local.length());
        }
        let ads = input.ads.clamp(0.0, 1.0);
        speed *= 1.0 + (t.ads_speed_scale - 1.0) * ads;
        let dir = (right * dir_local.x + fwd * dir_local.y).normalize_or_zero();
        (dir, speed)
    }

    fn start_slide(&mut self, t: &MoveTuning) {
        let h = Vec3::new(self.velocity.x, 0.0, self.velocity.z);
        let speed = h.length();
        let boosted = if self.slide_cooldown <= 0.0 { (speed + t.slide_boost).min(t.slide_max_speed) } else { speed };
        let new_speed = boosted.max(speed);
        if speed > 1e-4 {
            let v = h / speed * new_speed;
            self.velocity.x = v.x;
            self.velocity.z = v.z;
        }
        self.mode = MoveMode::Slide;
        self.crouched = true;
        self.sprinting = false;
    }

    fn slide_velocity(&self, hvel: Vec3, wish_dir: Vec3, t: &MoveTuning, dt: f32) -> Vec3 {
        // Gravity along the slope: g * n.y * (n.x, 0, n.z) is the
        // horizontal part of gravity projected on the ground plane.
        let n = self.ground_normal;
        let slope = Vec3::new(n.x, 0.0, n.z) * (t.gravity * n.y);
        let mut v = hvel + slope * dt;
        let speed = v.length();
        if speed < 1e-4 {
            return Vec3::ZERO;
        }
        let new_speed = (speed - t.slide_decel * dt).max(0.0);
        // Steering turns the slide without adding speed.
        v += wish_dir * (t.slide_steer * dt);
        v.normalize_or_zero() * new_speed
    }

    fn smooth_eye(&mut self, t: &MoveTuning, dt: f32) {
        let target = if self.crouched { t.eye_crouch } else { t.eye_stand };
        let k = if t.eye_smooth_time <= 0.0 { 1.0 } else { 1.0 - (-dt / t.eye_smooth_time).exp() };
        self.eye += (target - self.eye) * k;
    }

    /// Pushes the capsule out of anything it sinks into.
    fn depenetrate(&mut self, world: &impl CollisionWorld, t: &MoveTuning) {
        let mut contacts: Vec<Contact> = Vec::new();
        world.contacts(self.body(t), self.feet, SKIN, &mut contacts);
        let mut fix = Vec3::ZERO;
        for _ in 0..4 {
            let mut error = 0.0;
            for c in &contacts {
                let want = SKIN - c.distance;
                let e = (want - fix.dot(c.normal)).max(0.0);
                if e > 0.0 && want < MAX_DEPENETRATION {
                    fix += c.normal * e;
                    error += e;
                }
            }
            if error < 1e-5 {
                break;
            }
        }
        if fix.length() > MAX_DEPENETRATION {
            fix = fix.normalize() * MAX_DEPENETRATION;
        }
        self.feet += fix;
    }

    /// Whether the standing capsule fits.
    fn can_stand(&self, world: &impl CollisionWorld, t: &MoveTuning) -> bool {
        let crouch = Body { radius: t.radius, height: t.crouch_height };
        let rise = t.stand_height - t.crouch_height;
        world.sweep(crouch, self.feet, Vec3::Y, rise + SKIN).is_none()
    }

    /// Up by the step height, across, and back down onto walkable ground.
    #[allow(clippy::too_many_arguments)]
    fn try_step_up(
        &self,
        world: &impl CollisionWorld,
        body: Body,
        start: Vec3,
        flat: Vec3,
        vel: Vec3,
        t: &MoveTuning,
        walk_y: f32,
    ) -> Option<(Vec3, Vec3)> {
        let up = match world.sweep(body, start, Vec3::Y, t.step_height + SKIN) {
            Some(h) => (h.distance - SKIN).max(0.0),
            None => t.step_height,
        };
        if up < 0.02 {
            return None;
        }
        let raised = start + Vec3::Y * up;
        let (across, v, _, _) = slide_move(world, body, raised, flat, vel, true, walk_y);
        let down = world.sweep(body, across, Vec3::NEG_Y, up + SKIN * 2.0)?;
        let (_, surface) = ground_normal(world, &down, walk_y)?;
        // The round bottom can rest on the edge of something too tall.
        if surface - start.y > t.step_height + SKIN {
            return None;
        }
        Some((across - Vec3::Y * (down.distance - SKIN).max(0.0), v))
    }

    /// A ledge to climb ahead: the end position on top and its height
    /// above the feet.
    fn find_mantle(&self, world: &impl CollisionWorld, t: &MoveTuning, fwd: Vec3, walk_y: f32) -> Option<(Vec3, f32)> {
        if t.mantle_max_height <= t.step_height {
            return None;
        }
        let body = self.body(t);
        let wall = world.sweep(body, self.feet, fwd, t.mantle_reach + SKIN)?;
        if wall.normal.y >= walk_y || -horizontal(wall.normal).normalize_or_zero().dot(fwd) < 0.5 {
            return None;
        }
        // Drop a ball onto the top, a capsule width past the wall face.
        let r = t.radius;
        let target = self.feet + fwd * (wall.distance + 2.0 * r + 0.05);
        let ball = Body { radius: r, height: 2.0 * r };
        let top = self.feet.y + t.mantle_max_height + SKIN * 2.0;
        let from = Vec3::new(target.x, top, target.z);
        let mut contacts = Vec::new();
        world.contacts(ball, from, 0.0, &mut contacts);
        if contacts.iter().any(|c| c.distance < 0.0) {
            return None;
        }
        let drop = top - (self.feet.y + t.step_height);
        let ground = world.sweep(ball, from, Vec3::NEG_Y, drop)?;
        if ground.normal.y < walk_y || ground.distance <= 0.0 {
            return None;
        }
        let ledge = from.y - ground.distance;
        let height = ledge - self.feet.y;
        if height <= t.step_height || height > t.mantle_max_height + SKIN * 2.0 {
            return None;
        }
        // Room on top (crouched) and a clear path: straight up, then across.
        let crouch = Body { radius: r, height: t.crouch_height };
        let end = Vec3::new(target.x, ledge + SKIN, target.z);
        contacts.clear();
        world.contacts(crouch, end, 0.0, &mut contacts);
        if contacts.iter().any(|c| c.distance < -1e-3) {
            return None;
        }
        if world.sweep(crouch, self.feet, Vec3::Y, height + SKIN * 2.0).is_some() {
            return None;
        }
        let raised = Vec3::new(self.feet.x, end.y, self.feet.z);
        let across = end - raised;
        let len = across.length();
        if len > 1e-4
            && let Some(h) = world.sweep(crouch, raised, across / len, len)
            && h.distance < len - SKIN
        {
            return None;
        }
        Some((end, height))
    }

    fn start_mantle(&mut self, end: Vec3, height: f32, fwd: Vec3, t: &MoveTuning) {
        let duration = t.mantle_time * (0.5 + 0.5 * (height / t.mantle_max_height).clamp(0.0, 1.0));
        self.mode = MoveMode::Mantle { start: self.feet, end, elapsed: 0.0, duration, exit: fwd * t.mantle_exit_speed };
        self.crouched = true;
        self.sprinting = false;
        self.jump_buffer = 0.0;
        self.coyote_ok = false;
    }

    fn step_mantle(&mut self, dt: f32, world: &impl CollisionWorld, t: &MoveTuning, walk_y: f32) {
        let MoveMode::Mantle { start, end, elapsed, duration, exit } = self.mode else { return };
        let elapsed = elapsed + dt;
        let f = (elapsed / duration).clamp(0.0, 1.0);
        let before = self.feet;
        self.feet = mantle_path(start, end, f);
        self.velocity = (self.feet - before) / dt;
        if f >= 1.0 {
            self.mode = MoveMode::Walk;
            self.velocity = exit;
            self.grounded = false;
            if let Some(hit) = world.sweep(self.body(t), self.feet, Vec3::NEG_Y, GROUND_PROBE)
                && let Some((normal, _)) = ground_normal(world, &hit, walk_y)
            {
                self.feet.y -= (hit.distance - SKIN).max(0.0);
                self.grounded = true;
                self.ground_normal = normal;
                self.coyote_ok = true;
                self.air_time = 0.0;
            }
        } else {
            self.mode = MoveMode::Mantle { start, end, elapsed, duration, exit };
        }
    }
}

/// The mantle's path at `f` (0 to 1): rise first (ease out), then move
/// over the ledge.
pub fn mantle_path(start: Vec3, end: Vec3, f: f32) -> Vec3 {
    let rise = (f / 0.65).clamp(0.0, 1.0);
    let rise = 1.0 - (1.0 - rise) * (1.0 - rise);
    let across = ((f - 0.45) / 0.55).clamp(0.0, 1.0);
    let across = across * across * (3.0 - 2.0 * across);
    Vec3::new(
        start.x + (end.x - start.x) * across,
        start.y + (end.y - start.y) * rise,
        start.z + (end.z - start.z) * across,
    )
}

/// The walkable ground normal under a downward sweep's hit, if any. The
/// capsule's round bottom touching an edge reports a slanted normal, so
/// then the surface just past the edge is read with a ray.
/// Also returns the height of the surface found.
fn ground_normal(world: &impl CollisionWorld, hit: &SweepHit, walk_y: f32) -> Option<(Vec3, f32)> {
    if hit.normal.y >= walk_y {
        return Some((hit.normal, hit.point.y));
    }
    if hit.normal.y <= 0.0 {
        return None;
    }
    let inward = -horizontal(hit.normal).normalize_or_zero();
    let origin = hit.point + inward * 0.02 + Vec3::Y * 0.05;
    let under = world.body_ray(origin, Vec3::NEG_Y, 0.1)?;
    (under.normal.y >= walk_y).then_some((under.normal, under.point.y))
}

/// Forward and right unit vectors for a yaw.
pub fn basis(yaw: f32) -> (Vec3, Vec3) {
    let (s, c) = yaw.sin_cos();
    (Vec3::new(-s, 0.0, -c), Vec3::new(c, 0.0, -s))
}

fn horizontal(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

/// Source-style friction.
fn friction(v: Vec3, friction: f32, stop_speed: f32, dt: f32) -> Vec3 {
    let speed = v.length();
    if speed < 1e-4 {
        return Vec3::ZERO;
    }
    let drop = speed.max(stop_speed) * friction * dt;
    v * ((speed - drop).max(0.0) / speed)
}

/// Source-style acceleration: adds up to `accel * wish_speed * dt` along
/// `dir`, never past `wish_speed` along it.
fn accelerate(v: Vec3, dir: Vec3, wish_speed: f32, accel: f32, dt: f32) -> Vec3 {
    if wish_speed <= 0.0 {
        return v;
    }
    let current = v.dot(dir);
    let add = wish_speed - current;
    if add <= 0.0 {
        return v;
    }
    v + dir * (accel * wish_speed * dt).min(add)
}

/// The velocity with its component into the plane `n` removed.
fn clip(v: Vec3, n: Vec3) -> Vec3 {
    let d = v.dot(n);
    if d < 0.0 { v - n * d } else { v }
}

/// Collide and slide: moves `feet` by `delta`, sliding along what it hits.
/// Returns the new feet, the clipped velocity, whether a steep
/// (unwalkable) surface blocked the move and whether anything was hit.
/// When `grounded`, steep surfaces count as vertical walls, so they never
/// lift the body.
fn slide_move(
    world: &impl CollisionWorld,
    body: Body,
    feet: Vec3,
    delta: Vec3,
    velocity: Vec3,
    grounded: bool,
    walk_y: f32,
) -> (Vec3, Vec3, bool, bool) {
    let mut pos = feet;
    let mut remaining = delta;
    let mut vel = velocity;
    let mut planes = [Vec3::ZERO; 4];
    let mut count = 0;
    let mut steep = false;
    let mut touched = false;
    for _ in 0..4 {
        let len = remaining.length();
        if len < 1e-6 {
            break;
        }
        let dir = remaining / len;
        let Some(hit) = world.sweep(body, pos, dir, len + SKIN) else {
            pos += remaining;
            break;
        };
        touched = true;
        let travel = (hit.distance - SKIN).clamp(0.0, len);
        pos += dir * travel;
        remaining = dir * (len - travel);
        let mut n = hit.normal;
        if n.y < walk_y {
            steep = true;
            if grounded {
                n = horizontal(n).try_normalize().unwrap_or(n);
            }
        }
        planes[count] = n;
        count += 1;
        remaining = clip(remaining, n);
        vel = clip(vel, n);
        // Two planes: slide along their crease; three: stop.
        let mut violated = planes[..count - 1].iter().copied().filter(|p| remaining.dot(*p) < -1e-6);
        if let Some(p) = violated.next() {
            if violated.next().is_some() || count > 3 {
                vel = Vec3::ZERO;
                break;
            }
            let crease = p.cross(n).normalize_or_zero();
            remaining = crease * crease.dot(remaining);
            vel = crease * crease.dot(vel);
        }
    }
    (pos, vel, steep, touched)
}

/// Seconds the ground integrator takes from rest to `wish_speed`, from
/// the continuous form of friction plus acceleration: below `stop_speed`
/// friction is constant, above it proportional to speed. `None` when
/// friction wins and the speed is never reached.
pub fn time_to_speed(t: &MoveTuning, wish_speed: f32) -> Option<f32> {
    let gain = t.ground_accel * wish_speed;
    let (f, s) = (t.friction, t.stop_speed);
    let v1 = s.min(wish_speed);
    let rate1 = gain - f * s;
    if rate1 <= 0.0 {
        return None;
    }
    let t1 = v1 / rate1;
    if wish_speed <= s {
        return Some(t1);
    }
    if f <= 0.0 {
        return Some(t1 + (wish_speed - v1) / gain);
    }
    let limit = gain / f;
    if limit <= wish_speed {
        return None;
    }
    Some(t1 + ((limit - v1) / (limit - wish_speed)).ln() / f)
}

#[cfg(test)]
mod tests {
    use glam::Quat;

    use super::*;
    use crate::collide::ShapeWorld;

    const DT: f32 = 1.0 / 120.0;
    /// Yaw that looks along +X.
    const YAW_X: f32 = -std::f32::consts::FRAC_PI_2;

    fn floor() -> ShapeWorld {
        let mut w = ShapeWorld::new();
        w.add_floor(0.0);
        w
    }

    fn settle(w: &ShapeWorld, t: &MoveTuning, feet: Vec3) -> MoveState {
        let mut s = MoveState::new(feet, t);
        let input = MoveInput { yaw: YAW_X, ..Default::default() };
        for _ in 0..240 {
            s.step(&input, t, w, DT);
        }
        assert!(s.grounded, "settled on the ground: {s:?}");
        s
    }

    fn forward(sprint: bool) -> MoveInput {
        MoveInput { wish: Vec2::Y, yaw: YAW_X, sprint, ..Default::default() }
    }

    #[test]
    fn reaches_run_speed_in_the_intended_time() {
        let t = MoveTuning::default();
        let w = floor();
        let mut s = settle(&w, &t, Vec3::new(0.0, 0.5, 0.0));
        let want = time_to_speed(&t, t.run_speed).unwrap();
        // About 0.145 s with the defaults: snappy but not instant.
        assert!((0.1..0.2).contains(&want), "{want}");
        let mut time = 0.0;
        while s.speed() < t.run_speed - 1e-3 {
            s.step(&forward(false), &t, &w, DT);
            time += DT;
            assert!(time < 1.0, "never reached run speed: {}", s.speed());
        }
        assert!((time - want).abs() <= 2.0 * DT, "took {time}, intended {want}");
        // Holding on: exactly run speed, along +X, still on the ground.
        for _ in 0..60 {
            s.step(&forward(false), &t, &w, DT);
        }
        assert!((s.speed() - t.run_speed).abs() < 1e-3, "{}", s.speed());
        assert!(s.velocity.x > 6.9 && s.grounded);
        // Letting go stops within a quarter of a second or so.
        let mut stop = 0.0;
        while s.speed() > 0.0 {
            s.step(&MoveInput { yaw: YAW_X, ..Default::default() }, &t, &w, DT);
            stop += DT;
        }
        assert!((0.15..0.3).contains(&stop), "{stop}");
        // Sprint and strafe speeds.
        for _ in 0..120 {
            s.step(&forward(true), &t, &w, DT);
        }
        assert!((s.speed() - t.sprint_speed).abs() < 1e-3 && s.sprinting);
        let strafe = MoveInput { wish: Vec2::X, yaw: YAW_X, ..Default::default() };
        for _ in 0..240 {
            s.step(&strafe, &t, &w, DT);
        }
        assert!((s.speed() - t.strafe_speed).abs() < 1e-3, "{}", s.speed());
        assert!(s.velocity.z > 5.0, "right of +X is +Z: {:?}", s.velocity);
    }

    #[test]
    fn jump_apex_equals_the_tuned_height() {
        let t = MoveTuning::default();
        let w = floor();
        let mut s = settle(&w, &t, Vec3::new(0.0, 0.2, 0.0));
        let ground = s.feet.y;
        let ev =
            s.step(&MoveInput { jump_pressed: true, jump_held: true, yaw: YAW_X, ..Default::default() }, &t, &w, DT);
        assert!(ev.jumped);
        let mut apex = s.feet.y;
        let mut landed = None;
        for _ in 0..240 {
            let ev = s.step(&MoveInput { yaw: YAW_X, ..Default::default() }, &t, &w, DT);
            apex = apex.max(s.feet.y);
            if let Some(v) = ev.landed {
                landed = Some(v);
                break;
            }
        }
        assert!((apex - ground - t.jump_height).abs() < 0.005, "apex {}", apex - ground);
        let impact = landed.expect("landed again");
        assert!((impact - t.jump_speed()).abs() < 0.3, "impact {impact}");
    }

    #[test]
    fn slide_covers_the_intended_distance() {
        let t = MoveTuning::default();
        let w = floor();
        let mut s = settle(&w, &t, Vec3::new(0.0, 0.1, 0.0));
        for _ in 0..120 {
            s.step(&forward(true), &t, &w, DT);
        }
        assert!((s.speed() - t.sprint_speed).abs() < 1e-3);
        let start = s.feet;
        let ev = s.step(&MoveInput { crouch: true, crouch_pressed: true, ..forward(true) }, &t, &w, DT);
        assert!(ev.slide_started && s.is_sliding());
        let v0 = (t.sprint_speed + t.slide_boost).min(t.slide_max_speed);
        let mut time = DT;
        while s.is_sliding() {
            s.step(&MoveInput { crouch: true, ..forward(true) }, &t, &w, DT);
            time += DT;
            assert!(time < 5.0);
        }
        let dist = (s.feet - start).length();
        let want = (v0 * v0 - t.slide_exit_speed * t.slide_exit_speed) / (2.0 * t.slide_decel);
        assert!((dist - want).abs() < 0.15, "slid {dist} m, intended {want}");
        assert!((time - (v0 - t.slide_exit_speed) / t.slide_decel).abs() < 0.05, "{time}");
        assert!(s.crouched, "a slide ends in a crouch while crouch is held");
        // No second boost straight away.
        assert!(s.slide_cooldown > 0.0);
    }

    /// A floor that ends at x = 2: walking off it starts the coyote clock.
    fn ledge_world() -> ShapeWorld {
        let mut w = ShapeWorld::new();
        w.add_box(Vec3::new(-8.0, -1.0, 0.0), Vec3::new(10.0, 1.0, 10.0), Quat::IDENTITY);
        w.add_floor(-20.0);
        w
    }

    fn jump_after_leaving_ledge(delay: f32) -> bool {
        let t = MoveTuning::default();
        let w = ledge_world();
        let mut s = settle(&w, &t, Vec3::new(0.0, 0.1, 0.0));
        let walk = forward(false);
        while s.grounded {
            s.step(&walk, &t, &w, DT);
        }
        let mut waited = 0.0;
        while waited + DT * 0.5 < delay {
            s.step(&walk, &t, &w, DT);
            waited += DT;
        }
        s.step(&MoveInput { jump_pressed: true, jump_held: true, ..walk }, &t, &w, DT).jumped
    }

    #[test]
    fn coyote_window() {
        let t = MoveTuning::default();
        assert!(jump_after_leaving_ledge(0.0));
        assert!(jump_after_leaving_ledge(t.coyote_time - 0.02));
        assert!(!jump_after_leaving_ledge(t.coyote_time + 0.03));
    }

    fn jump_buffered(early: f32) -> bool {
        let t = MoveTuning::default();
        let w = floor();
        let mut s = MoveState::new(Vec3::new(0.0, 6.0, 0.0), &t);
        let idle = MoveInput { yaw: YAW_X, ..Default::default() };
        // Fall from 6 m: find the landing time first on a copy.
        let mut probe = s.clone();
        let mut ticks_to_land = 0;
        while !probe.step(&idle, &t, &w, DT).landed.is_some() {
            ticks_to_land += 1;
        }
        let press_at = ticks_to_land - (early / DT).round() as i32;
        let mut jumped = false;
        for i in 0..ticks_to_land + 3 {
            let input = MoveInput { jump_pressed: i == press_at, ..idle };
            jumped |= s.step(&input, &t, &w, DT).jumped;
        }
        jumped
    }

    #[test]
    fn jump_buffer_window() {
        let t = MoveTuning::default();
        assert!(jump_buffered(0.05));
        assert!(jump_buffered(t.jump_buffer - 0.02));
        assert!(!jump_buffered(t.jump_buffer + 0.04));
    }

    #[test]
    fn climbs_stairs_but_not_walls() {
        let t = MoveTuning::default();
        let mut w = floor();
        // Eight steps of 0.25 m, 0.35 m deep, starting at x = 3.
        for i in 0..8 {
            let top = 0.25 * (i + 1) as f32;
            w.add_box(
                Vec3::new(3.0 + 0.35 * i as f32 + 2.0, top * 0.5, 0.0),
                Vec3::new(2.0, top * 0.5, 2.0),
                Quat::IDENTITY,
            );
        }
        let mut s = settle(&w, &t, Vec3::new(0.0, 0.1, 0.0));
        let mut steps = 0;
        for _ in 0..240 {
            steps += usize::from(s.step(&forward(false), &t, &w, DT).stepped_up);
            if s.feet.x > 8.0 {
                break;
            }
        }
        assert!(s.feet.y > 1.95 && s.grounded, "on top of the stairs: {:?}", s.feet);
        assert!(steps >= 4, "{steps} step-ups");

        // A 0.7 m box is a wall.
        let mut w = floor();
        w.add_box(Vec3::new(4.0, 0.35, 0.0), Vec3::new(1.0, 0.35, 3.0), Quat::IDENTITY);
        let mut s = settle(&w, &t, Vec3::new(0.0, 0.1, 0.0));
        for _ in 0..240 {
            s.step(&forward(false), &t, &w, DT);
        }
        assert!(s.feet.y < 0.05, "{:?}", s.feet);
        assert!((s.feet.x - (3.0 - t.radius - SKIN)).abs() < 0.02, "stopped at the face: {:?}", s.feet);
    }

    fn ramp_world(deg: f32) -> ShapeWorld {
        let mut w = floor();
        let a = deg.to_radians();
        // A long thin slab tilted about Z, rising along +X from x = 2.
        let half = Vec3::new(6.0, 0.1, 3.0);
        let center = Vec3::new(2.0 + half.x * a.cos(), half.x * a.sin() - 0.1 / a.cos(), 0.0);
        w.add_box(center, half, Quat::from_rotation_z(a));
        w
    }

    #[test]
    fn walks_up_gentle_slopes_only() {
        let t = MoveTuning::default();
        let w = ramp_world(30.0);
        let mut s = settle(&w, &t, Vec3::new(0.0, 0.1, 0.0));
        for _ in 0..120 {
            s.step(&forward(false), &t, &w, DT);
        }
        assert!(s.feet.y > 2.0 && s.grounded, "walked up: {:?}", s.feet);
        let w = ramp_world(60.0);
        let mut s = settle(&w, &t, Vec3::new(0.0, 0.1, 0.0));
        for _ in 0..240 {
            s.step(&forward(false), &t, &w, DT);
        }
        assert!(s.feet.y < 0.5, "too steep: {:?}", s.feet);
    }

    fn ledge(height: f32) -> ShapeWorld {
        let mut w = floor();
        w.add_box(Vec3::new(4.0, height * 0.5, 0.0), Vec3::new(1.0, height * 0.5, 3.0), Quat::IDENTITY);
        w
    }

    fn try_mantle(height: f32) -> MoveState {
        let t = MoveTuning::default();
        let w = ledge(height);
        let mut s = settle(&w, &t, Vec3::new(2.4, 0.1, 0.0));
        let jump = MoveInput { jump_pressed: true, jump_held: true, ..forward(false) };
        let mut mantled = s.step(&jump, &t, &w, DT).mantle_started;
        for _ in 0..120 {
            // Let go of forward once the mantle starts, to stay on the box.
            let input = if mantled { MoveInput { yaw: YAW_X, ..Default::default() } } else { forward(false) };
            mantled |= s.step(&MoveInput { jump_held: true, ..input }, &t, &w, DT).mantle_started;
        }
        s
    }

    #[test]
    fn mantles_onto_chest_high_ledges() {
        let s = try_mantle(1.4);
        assert!(s.feet.y > 1.39 && s.feet.x > 3.0, "on top: {:?}", s.feet);
        // Jump height plus chest height (3.2 m) is the reach.
        let s = try_mantle(3.0);
        assert!(s.feet.y > 2.99, "{:?}", s.feet);
        let s = try_mantle(3.5);
        assert!(s.feet.y < 0.1 && s.feet.x < 3.0, "{:?}", s.feet);
    }

    #[test]
    fn running_along_a_wall_is_no_faster_than_running_free() {
        let t = MoveTuning::default();
        let mut w = floor();
        // A long wall whose face is the plane z = 1.
        w.add_box(Vec3::new(0.0, 2.0, 2.0), Vec3::new(50.0, 2.0, 1.0), Quat::IDENTITY);
        for (deg, sprint) in [(15.0f32, false), (30.0, false), (60.0, false), (30.0, true)] {
            let mut s = settle(&w, &t, Vec3::new(-20.0, 0.1, 0.0));
            // Forward turned `deg` from +X toward +Z, into the wall.
            let input = MoveInput { yaw: YAW_X - deg.to_radians(), ..forward(sprint) };
            let mut top: f32 = 0.0;
            for _ in 0..360 {
                s.step(&input, &t, &w, DT);
                top = top.max(s.speed());
            }
            let cap = if sprint { t.sprint_speed } else { t.run_speed };
            assert!(s.feet.z > 1.0 - t.radius - 0.05, "{deg}: along the wall: {:?}", s.feet);
            assert!(top <= cap + 1e-3, "{deg} degrees, sprint {sprint}: {top} m/s");
        }
    }

    #[test]
    fn crouch_waits_for_headroom() {
        let t = MoveTuning::default();
        let mut w = floor();
        // A ceiling at 1.6 m over x in [2, 6].
        w.add_box(Vec3::new(4.0, 1.85, 0.0), Vec3::new(2.0, 0.25, 3.0), Quat::IDENTITY);
        let mut s = settle(&w, &t, Vec3::new(0.0, 0.1, 0.0));
        // Standing, the ceiling is a wall; crouched, the body fits under it.
        for _ in 0..120 {
            s.step(&forward(false), &t, &w, DT);
        }
        assert!(s.feet.x < 2.0 - t.radius + 0.02, "{:?}", s.feet);
        let crouch = MoveInput { crouch: true, ..forward(false) };
        for _ in 0..80 {
            s.step(&crouch, &t, &w, DT);
        }
        assert!(s.feet.x > 3.0 && s.feet.x < 6.0, "{:?}", s.feet);
        // Letting go of crouch under the ceiling keeps the crouch.
        s.step(&MoveInput { yaw: YAW_X, ..Default::default() }, &t, &w, DT);
        assert!(s.crouched, "no room to stand");
        // Walk out and the body stands; the eye follows smoothly.
        for _ in 0..150 {
            s.step(&forward(false), &t, &w, DT);
        }
        for _ in 0..60 {
            s.step(&MoveInput { yaw: YAW_X, ..Default::default() }, &t, &w, DT);
        }
        assert!(!s.crouched && s.feet.x > 6.0, "{s:?}");
        assert!((s.eye - t.eye_stand).abs() < 0.01);
    }
}
