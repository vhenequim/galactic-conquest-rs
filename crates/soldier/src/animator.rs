//! The third-person animator: pure, deterministic logic from a
//! [`SoldierMotion`] to the local transform of every joint.
//!
//! # Layers, bottom to top
//!
//! 1. **Locomotion** (full body). Idle, walk, run and sprint cycles blended
//!    by ground speed, in two direction sets (forward and backward clips;
//!    the data has no strafe clips) and two stances (relaxed and weapon
//!    raised, "alert"), standing and crouched. Every weight of this layer is
//!    reported by [`Animator::weights`] and they sum to 1. Cycles share one
//!    phase, lined up on each clip's left-foot step
//!    ([`crate::Clip::phase_offset`]), which advances by ground speed over
//!    the blended stride: feet do not slide whatever the speed.
//! 2. **Turn in place** (lower body). Standing still, the feet stay planted
//!    while the capsule turns; past [`AnimatorConfig::turn_threshold`] (or
//!    after standing twisted for a while) a turn clip steps the legs back
//!    under the torso.
//! 3. **Air** (full body): the jump clip from takeoff, holding its last
//!    frame (which equals the fall pose), or the fall pose when leaving the
//!    ground without jumping; a soft or hard landing on touchdown.
//! 4. **Reload** (upper body override) scaled to the weapon's reload time.
//! 5. **Shoot** (upper body additive): the shoot clip's motion relative to
//!    its first frame, restarted per shot and smoothed, as recoil kick.
//! 6. **Hit reaction** (full body additive): the hit clip relative to its
//!    last frame (the rest pose), chosen by the side the shot pushes.
//! 7. **Death** (full body override), one-shot, then held. Chosen by the
//!    direction of the last hit.
//! 8. **Procedural**: the lower body (`DummyRoot`) turns so the legs face
//!    the direction of travel (backpedalling uses the backward clips with
//!    the legs turned the other way), the spine (`bone_a_spine`,
//!    `bone_b_spine`, `bone_ribcage`) turns back so the torso faces the aim,
//!    the spine and both clavicles share the aim pitch (60/40), and when
//!    the weapon is raised the clavicles correct the remaining error so
//!    the rifle points along the aim.
//!
//! Every layer change crossfades. Root motion is removed from the clips
//! (the capsule drives position); the animator never moves the root.
//!
//! # Frames
//!
//! All vectors are in the soldier's local frame, scene space: +Y up, +Z
//! forward (the capsule's facing, which should follow the aim yaw), +X the
//! soldier's local +X. Angles are radians; a positive yaw turns about +Y
//! (from +Z towards +X), a positive pitch aims up.

use crate::clips::{ClipId, ClipLibrary, ThirdPersonClips};
use crate::math::{
    QUAT_IDENTITY, Quat, Vec3, Xform, dot, length, normalize_or, qangle, qaxis_angle, qconj, qdot, qfrom_to, qmul,
    qnlerp, qnormalize, qrotate, qscale, sub, wrap_angle,
};
use crate::skeleton::Skeleton;

use std::f32::consts::{FRAC_PI_2, PI};

/// What the animator needs from gameplay each update.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SoldierMotion {
    /// Velocity in the soldier's local frame (see the module docs), m/s.
    /// Only the horizontal part drives locomotion; `velocity[1]` tells a
    /// jump (upwards at takeoff) from a fall, and the landing speed.
    pub velocity: Vec3,
    /// World yaw of the capsule, radians. Only its changes matter: standing
    /// still, the feet stay planted while it turns.
    pub body_yaw: f32,
    pub crouch: bool,
    pub sprint: bool,
    /// Not on the ground.
    pub airborne: bool,
    /// Aim pitch, radians, positive up (clamped to +-80 degrees).
    pub aim_pitch: f32,
    /// Aim yaw relative to the capsule's facing, radians (clamped to +-90
    /// degrees). Zero when the capsule follows the aim, as for players.
    pub aim_yaw: f32,
    /// Weapon raised: trigger held, aiming down sights, or recently fired.
    /// Blends to the alert stance and enables aim correction.
    pub aiming: bool,
    /// Shots fired since the previous update (each restarts the kick).
    pub shots: u32,
    /// The weapon is reloading. Rising edge starts the reload clip.
    pub reloading: bool,
    /// A hit this update: the direction the shot travelled, local frame.
    pub hit: Option<Vec3>,
    /// Dead: plays a death clip once and holds it. Going back to alive
    /// resets the animator (a respawn).
    pub dead: bool,
}

/// Tuning of the animator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimatorConfig {
    /// Seconds a reload takes (the weapon's `ReloadTime`); the reload clip
    /// is played at the rate that fits it.
    pub reload_time: f32,
    /// Largest lower-body yaw while moving, radians.
    pub max_leg_yaw: f32,
    /// Standing still, a turn in place starts when the legs are twisted
    /// further than this from the torso, radians.
    pub turn_threshold: f32,
    /// Standing twisted by more than [`AnimatorConfig::settle_angle`] for
    /// this long also starts a turn, seconds.
    pub settle_time: f32,
    pub settle_angle: f32,
    /// How much of the remaining rifle aim error the ribcage corrects while
    /// the weapon is raised (0..1).
    pub aim_correction: f32,
    /// Default crossfade, seconds.
    pub crossfade: f32,
    /// Below this ground speed the soldier counts as standing, m/s.
    pub stand_speed: f32,
    /// Landing faster than this (downwards, m/s) plays the hard landing.
    pub hard_landing_speed: f32,
}

impl Default for AnimatorConfig {
    fn default() -> Self {
        Self {
            reload_time: 1.5,
            max_leg_yaw: 100f32.to_radians(),
            turn_threshold: 70f32.to_radians(),
            settle_time: 0.6,
            settle_angle: 20f32.to_radians(),
            aim_correction: 0.85,
            crossfade: 0.2,
            stand_speed: 0.3,
            hard_landing_speed: 9.0,
        }
    }
}

/// Joints the animator drives procedurally (indices into the skeleton).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KeyJoints {
    /// `DummyRoot`: the lower-body yaw turns it.
    pub root: Option<usize>,
    /// `bone_root`, `bone_pelvis`.
    pub body: Option<usize>,
    pub pelvis: Option<usize>,
    /// `bone_a_spine`, `bone_b_spine`, `bone_ribcage`.
    pub spine: [Option<usize>; 3],
    /// `bone_l_clavicle`, `bone_r_clavicle`: they share a pivot on the
    /// ribcage, so turning both by one rotation moves the arms and the
    /// weapon rigidly (aim pitch share, aim correction).
    pub clavicles: [Option<usize>; 2],
    pub neck: Option<usize>,
    pub head: Option<usize>,
    /// `hp_weapons`: the weapon attaches here.
    pub weapon: Option<usize>,
    pub l_foot: Option<usize>,
    pub r_foot: Option<usize>,
}

/// Everything the third-person animator reads: the skeleton, the clips and
/// the masks. Immutable and shared by every soldier of a class.
#[derive(Debug, Clone, Default)]
pub struct ThirdPersonRig {
    pub skeleton: Skeleton,
    pub library: ClipLibrary,
    pub clips: ThirdPersonClips,
    pub joints: KeyJoints,
    /// Per joint, how much the upper-body overlays (reload, shoot) replace
    /// it: 1 from `bone_ribcage` up (arms, neck, head, `hp_weapons`), 0.5 on
    /// `bone_b_spine`, 0 elsewhere (`bone_a_spine`, root, pelvis, legs).
    pub upper_mask: Vec<f32>,
    /// Per joint, 1 for `bone_pelvis` and the legs (turn-in-place steps).
    pub lower_mask: Vec<f32>,
    /// Per hit clip (front, back, left, right), the horizontal direction it
    /// pushes the body, local frame (measured: the head's largest offset
    /// from the rest pose the clip ends on).
    pub hit_push: [Option<Vec3>; 4],
    /// Per death clip (forward, backward, left, right), the horizontal
    /// direction the body falls, local frame (the head's travel).
    pub death_fall: [Option<Vec3>; 4],
    /// The weapon's forward axis in `hp_weapons` space (+Z: weapon models
    /// point their `hp_fire` along +Z and attach with no offset).
    pub weapon_forward: Vec3,
}

impl ThirdPersonRig {
    /// Resolve roles, joints and masks for a skeleton and its clips.
    pub fn new(skeleton: Skeleton, library: ClipLibrary) -> ThirdPersonRig {
        let clips = ThirdPersonClips::resolve(&library);
        ThirdPersonRig::with_clips(skeleton, library, clips)
    }

    /// [`ThirdPersonRig::new`] with roles already resolved (a droid's own
    /// bank layered over the human clips:
    /// [`ThirdPersonClips::resolve_layered`]).
    pub fn with_clips(skeleton: Skeleton, library: ClipLibrary, clips: ThirdPersonClips) -> ThirdPersonRig {
        let f = |n: &str| skeleton.find(n);
        let joints = KeyJoints {
            root: f("DummyRoot"),
            body: f("bone_root"),
            pelvis: f("bone_pelvis"),
            spine: [f("bone_a_spine"), f("bone_b_spine"), f("bone_ribcage")],
            clavicles: [f("bone_l_clavicle"), f("bone_r_clavicle")],
            neck: f("bone_neck"),
            head: f("bone_head"),
            weapon: f("hp_weapons"),
            l_foot: f("bone_l_foot"),
            r_foot: f("bone_r_foot"),
        };
        let n = skeleton.len();
        let mut upper_mask = vec![0.0; n];
        let mut lower_mask = vec![0.0; n];
        for i in 0..n {
            if joints.spine[2].is_some_and(|r| skeleton.is_descendant(i, r)) {
                upper_mask[i] = 1.0;
            } else if joints.spine[1] == Some(i) {
                upper_mask[i] = 0.5;
            }
            if joints.pelvis.is_some_and(|p| skeleton.is_descendant(i, p)) {
                lower_mask[i] = 1.0;
            }
        }
        let mut rig = ThirdPersonRig {
            skeleton,
            library,
            clips,
            joints,
            upper_mask,
            lower_mask,
            hit_push: [None; 4],
            death_fall: [None; 4],
            weapon_forward: [0.0, 0.0, 1.0],
        };
        let c = rig.clips.clone();
        let hits = [c.hit_front, c.hit_back, c.hit_left, c.hit_right];
        let deaths = [c.death_forward, c.death_backward, c.death_left, c.death_right];
        rig.hit_push = hits.map(|h| h.and_then(|id| rig.travel(id, rig.joints.head, true)));
        rig.death_fall = deaths.map(|d| d.and_then(|id| rig.travel(id, rig.joints.head, false)));
        rig
    }

    /// Horizontal unit direction a joint moves in a clip. `peak`: its
    /// largest offset from the last frame (a flinch that recovers to the
    /// rest pose); otherwise from the first frame to the last (a fall).
    fn travel(&self, id: ClipId, joint: Option<usize>, peak: bool) -> Option<Vec3> {
        let (clip, j) = (self.library.get(id)?, joint?);
        let bind = self.skeleton.bind_pose();
        let at = |t: f32| self.skeleton.model_transforms(&clip.pose(t, false, &bind))[j].translation;
        let horizontal = |d: Vec3| [d[0], 0.0, d[2]];
        let d = if peak {
            let rest = at(clip.duration());
            let n = clip.frame_count.max(2);
            (0..n)
                .map(|f| horizontal(sub(at(f as f32 / swbf_assets::anim::FPS), rest)))
                .max_by(|a, b| length(*a).total_cmp(&length(*b)))
                .unwrap_or([0.0; 3])
        } else {
            horizontal(sub(at(clip.duration()), at(0.0)))
        };
        (length(d) > 1e-3).then(|| normalize_or(d, [0.0, 0.0, 1.0]))
    }

    fn clip_duration(&self, id: Option<ClipId>) -> f32 {
        id.and_then(|i| self.library.get(i)).map_or(0.0, |c| c.duration())
    }

    fn natural_speed(&self, id: Option<ClipId>, fallback: f32) -> f32 {
        id.and_then(|i| self.library.get(i)).map(|c| c.root_speed()).filter(|&s| s > 0.1).unwrap_or(fallback)
    }
}

/// The weights of every layer after an update.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayerWeights {
    /// Locomotion clips and their weights; `None` is the bind pose (used
    /// only when a role's clip is missing). They sum to 1.
    pub base: Vec<(Option<ClipId>, f32)>,
    /// Lower-body turn in place.
    pub turn: f32,
    pub air: f32,
    pub land: f32,
    pub reload: f32,
    pub shoot: f32,
    pub hit: f32,
    pub death: f32,
}

/// A one-shot clip playing on a layer.
#[derive(Debug, Clone, Copy, PartialEq)]
struct OneShot {
    clip: Option<ClipId>,
    time: f32,
}

/// Animator state for one soldier. Holds no reference to the rig: pass the
/// same [`ThirdPersonRig`] to every [`Animator::update`].
#[derive(Debug, Clone)]
pub struct Animator {
    pub config: AnimatorConfig,
    // Locomotion.
    phase: f32,
    idle_time: f32,
    crouch_w: f32,
    alert_w: f32,
    sprint_w: f32,
    forward_w: f32,
    backward: bool,
    leg_yaw: f32,
    last_body_yaw: Option<f32>,
    twisted_time: f32,
    turn: Option<(OneShot, f32)>,
    turn_w: f32,
    rate: f32,
    // Air.
    airborne: bool,
    air_time: f32,
    jumped: bool,
    air_w: f32,
    last_vertical: f32,
    land: Option<OneShot>,
    land_w: f32,
    // Upper body.
    reloading: bool,
    reload_time: f32,
    reload_w: f32,
    shoot_time: Option<f32>,
    shoot_w: f32,
    shoot_delta: Vec<Xform>,
    // Reactions.
    hit: Option<OneShot>,
    hit_w: f32,
    last_hit_dir: Option<Vec3>,
    death: Option<OneShot>,
    death_w: f32,
    // Aim.
    aim_pitch: f32,
    aim_yaw: f32,
    // Buffers.
    local: Vec<Xform>,
    model: Vec<Xform>,
    scratch: Vec<Xform>,
    scratch2: Vec<Xform>,
    acc_rot: Vec<Quat>,
    acc_pos: Vec<Vec3>,
    weights: LayerWeights,
}

impl Default for Animator {
    fn default() -> Self {
        Self::new(AnimatorConfig::default())
    }
}

/// Move `x` towards `target` by at most `rate * dt`.
fn approach(x: f32, target: f32, rate: f32, dt: f32) -> f32 {
    let step = rate * dt;
    if (target - x).abs() <= step { target } else { x + step * (target - x).signum() }
}

fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn finite_or(x: f32, fallback: f32) -> f32 {
    if x.is_finite() { x } else { fallback }
}

/// Speed-chain weights: anchors `(clip, natural speed)`, the first at speed
/// 0. Adds `scale *` each weight into `out`.
fn chain(anchors: &[(Option<ClipId>, f32)], speed: f32, scale: f32, out: &mut Vec<(Option<ClipId>, f32)>) {
    if scale <= 0.0 {
        return;
    }
    // Roles whose clip is missing drop out; with none left, the bind pose.
    let present: Vec<(Option<ClipId>, f32)> = anchors.iter().copied().filter(|a| a.0.is_some()).collect();
    let anchors: &[(Option<ClipId>, f32)] = if present.is_empty() { &[(None, 0.0)] } else { &present };
    let mut push = |id: Option<ClipId>, w: f32| {
        if w <= 0.0 {
            return;
        }
        match out.iter_mut().find(|(k, _)| *k == id) {
            Some(e) => e.1 += w * scale,
            None => out.push((id, w * scale)),
        }
    };
    let last = anchors.len() - 1;
    if speed >= anchors[last].1 {
        push(anchors[last].0, 1.0);
        return;
    }
    for i in 0..last {
        let (a, b) = (anchors[i], anchors[i + 1]);
        if speed < b.1 {
            let t = ((speed - a.1) / (b.1 - a.1).max(1e-4)).clamp(0.0, 1.0);
            push(a.0, 1.0 - t);
            push(b.0, t);
            return;
        }
    }
    push(anchors[last].0, 1.0);
}

impl Animator {
    pub fn new(config: AnimatorConfig) -> Self {
        Animator {
            config,
            phase: 0.0,
            idle_time: 0.0,
            crouch_w: 0.0,
            alert_w: 0.0,
            sprint_w: 0.0,
            forward_w: 1.0,
            backward: false,
            leg_yaw: 0.0,
            last_body_yaw: None,
            twisted_time: 0.0,
            turn: None,
            turn_w: 0.0,
            rate: 0.0,
            airborne: false,
            air_time: 0.0,
            jumped: false,
            air_w: 0.0,
            last_vertical: 0.0,
            land: None,
            land_w: 0.0,
            reloading: false,
            reload_time: 0.0,
            reload_w: 0.0,
            shoot_time: None,
            shoot_w: 0.0,
            shoot_delta: Vec::new(),
            hit: None,
            hit_w: 0.0,
            last_hit_dir: None,
            death: None,
            death_w: 0.0,
            aim_pitch: 0.0,
            aim_yaw: 0.0,
            local: Vec::new(),
            model: Vec::new(),
            scratch: Vec::new(),
            scratch2: Vec::new(),
            acc_rot: Vec::new(),
            acc_pos: Vec::new(),
            weights: LayerWeights::default(),
        }
    }

    /// Back to the initial state (standing idle), keeping the config.
    pub fn reset(&mut self) {
        *self = Animator::new(self.config);
    }

    /// Local transforms after the last update (one per joint).
    pub fn local_pose(&self) -> &[Xform] {
        &self.local
    }

    /// Model-space transforms after the last update (relative to the
    /// capsule: origin between the feet on the ground, facing +Z).
    pub fn model_pose(&self) -> &[Xform] {
        &self.model
    }

    /// Layer weights after the last update.
    pub fn weights(&self) -> &LayerWeights {
        &self.weights
    }

    /// Current lower-body yaw relative to the capsule, radians.
    pub fn leg_yaw(&self) -> f32 {
        self.leg_yaw
    }

    /// Shared locomotion phase (0..1).
    pub fn phase(&self) -> f32 {
        self.phase
    }

    /// Locomotion cycles per second at the last update (foot sync).
    pub fn cycle_rate(&self) -> f32 {
        self.rate
    }

    /// The muzzle direction the procedural aim wants, local frame.
    pub fn aim_direction(&self) -> Vec3 {
        let (sp, cp) = self.aim_pitch.sin_cos();
        let (sy, cy) = self.aim_yaw.sin_cos();
        [sy * cp, sp, cy * cp]
    }

    /// Advance by `dt` seconds and compute the pose. Non-finite inputs are
    /// treated as zero; `dt` is clamped to 0..0.25 s.
    pub fn update(&mut self, rig: &ThirdPersonRig, dt: f32, motion: &SoldierMotion) -> &[Xform] {
        let dt = finite_or(dt, 0.0).clamp(0.0, 0.25);
        let m = sanitize(motion);
        let cfg = self.config;
        let clips = &rig.clips;
        let fade = 1.0 / cfg.crossfade.max(1e-3);

        // Death and respawn.
        if !m.dead && self.death.is_some() {
            self.reset();
        }
        if let Some(h) = m.hit {
            self.last_hit_dir = Some(h);
        }
        if m.dead && self.death.is_none() {
            let dir = self.last_hit_dir.unwrap_or([0.0, 0.0, -1.0]);
            let ids = [clips.death_forward, clips.death_backward, clips.death_left, clips.death_right];
            self.death = Some(OneShot { clip: pick_by_direction(&ids, &rig.death_fall, dir), time: 0.0 });
        }
        if let Some(d) = &mut self.death {
            d.time += dt;
            self.death_w = approach(self.death_w, 1.0, 1.0 / 0.15, dt);
        }
        let alive = self.death.is_none();

        // Aim.
        self.aim_pitch = m.aim_pitch.clamp(-80f32.to_radians(), 80f32.to_radians());
        self.aim_yaw = m.aim_yaw.clamp(-FRAC_PI_2, FRAC_PI_2);

        // Ground motion.
        let (vx, vz) = (m.velocity[0], m.velocity[2]);
        let speed = (vx * vx + vz * vz).sqrt();
        let moving = speed > cfg.stand_speed && alive;
        let theta = if moving { vx.atan2(vz) } else { 0.0 };
        if moving {
            if !self.backward && theta.abs() > 100f32.to_radians() {
                self.backward = true;
            } else if self.backward && theta.abs() < 80f32.to_radians() {
                self.backward = false;
            }
        }
        self.forward_w = approach(self.forward_w, if self.backward { 0.0 } else { 1.0 }, fade, dt);
        self.crouch_w = approach(self.crouch_w, if m.crouch { 1.0 } else { 0.0 }, 1.0 / 0.25, dt);
        let sprinting = m.sprint && moving && !self.backward && theta.abs() < 60f32.to_radians() && !m.crouch;
        self.sprint_w = approach(self.sprint_w, if sprinting && !m.airborne { 1.0 } else { 0.0 }, fade, dt);
        let alert = (m.aiming || m.shots > 0 || self.shoot_time.is_some()) && !sprinting;
        self.alert_w = approach(self.alert_w, if alert { 1.0 } else { 0.0 }, 1.0 / 0.15, dt);

        // Legs: follow the travel direction, or stay planted while standing.
        let body_delta = match self.last_body_yaw {
            Some(prev) => wrap_angle(m.body_yaw - prev),
            None => 0.0,
        };
        self.last_body_yaw = Some(m.body_yaw);
        let standing = !moving && !m.airborne && alive;
        if moving {
            self.turn = None;
            self.twisted_time = 0.0;
            let target = if self.backward { wrap_angle(theta - PI) } else { theta };
            let target = target.clamp(-cfg.max_leg_yaw, cfg.max_leg_yaw);
            // Rate limited and smoothed, so a hip flip takes ~0.25 s.
            let step = (target - self.leg_yaw) * (1.0 - (-14.0 * dt).exp());
            self.leg_yaw += step.clamp(-12.0 * dt, 12.0 * dt);
        } else if standing {
            self.leg_yaw = wrap_angle(self.leg_yaw - body_delta).clamp(-cfg.max_leg_yaw, cfg.max_leg_yaw);
            if self.leg_yaw.abs() > cfg.settle_angle {
                self.twisted_time += dt;
            } else {
                self.twisted_time = 0.0;
            }
            let start = self.leg_yaw.abs() > cfg.turn_threshold || self.twisted_time > cfg.settle_time;
            if self.turn.is_none() && start {
                let (left, right) = if self.crouch_w > 0.5 {
                    (clips.crouch_turn_left, clips.crouch_turn_right)
                } else {
                    (clips.turn_left, clips.turn_right)
                };
                // The legs turn by -leg_yaw.
                let clip = if self.leg_yaw > 0.0 { left } else { right };
                self.turn = Some((OneShot { clip, time: 0.0 }, rig.clip_duration(clip).max(0.3)));
                self.twisted_time = 0.0;
            }
        } else {
            self.leg_yaw *= (-3.0 * dt).exp();
        }
        if let Some((t, dur)) = &mut self.turn {
            let before = 1.0 - smoothstep(t.time / *dur);
            t.time += dt;
            let after = 1.0 - smoothstep(t.time / *dur);
            self.leg_yaw *= if before > 1e-4 { after / before } else { 0.0 };
            if t.time >= *dur {
                self.leg_yaw = 0.0;
                self.turn = None;
            }
        }
        self.turn_w = match &self.turn {
            Some((t, dur)) => (t.time / 0.06).min((*dur - t.time) / 0.06).clamp(0.0, 1.0),
            None => 0.0,
        };

        // Air.
        if m.airborne && !self.airborne && alive {
            self.air_time = 0.0;
            self.jumped = m.velocity[1] > 0.5;
            self.land = None;
        }
        if !m.airborne && self.airborne && alive {
            let hard = self.last_vertical < -cfg.hard_landing_speed;
            self.land = Some(OneShot { clip: if hard { clips.land_hard } else { clips.land_soft }, time: 0.0 });
            self.land_w = self.air_w.max(self.land_w);
        }
        self.airborne = m.airborne;
        if m.airborne {
            self.air_time += dt;
            self.last_vertical = m.velocity[1];
        }
        self.air_w = approach(self.air_w, if m.airborne && alive { 1.0 } else { 0.0 }, 1.0 / 0.1, dt);
        if let Some(l) = &mut self.land {
            l.time += dt;
            let dur = rig.clip_duration(l.clip);
            let end = if moving { 0.15 } else { (dur - 0.2).max(0.1) };
            if l.time > end {
                self.land_w = approach(self.land_w, 0.0, 1.0 / 0.2, dt);
            }
            if self.land_w <= 0.0 && l.time > end {
                self.land = None;
            }
        } else {
            self.land_w = 0.0;
        }

        // Reload.
        if m.reloading && !self.reloading && alive {
            self.reload_time = 0.0;
        }
        self.reloading = m.reloading && alive;
        let reload_clip_dur = rig.clip_duration(clips.reload);
        let reload_rate = if cfg.reload_time > 0.05 { reload_clip_dur / cfg.reload_time } else { 1.0 };
        if self.reloading {
            self.reload_time += dt;
            let done = self.reload_time * reload_rate >= reload_clip_dur - 0.2 * reload_rate;
            self.reload_w = approach(self.reload_w, if done { 0.0 } else { 1.0 }, 1.0 / 0.15, dt);
        } else {
            self.reload_w = approach(self.reload_w, 0.0, 1.0 / 0.2, dt);
        }

        // Shots.
        if m.shots > 0 && alive {
            self.shoot_time = Some(0.0);
        } else if let Some(t) = &mut self.shoot_time {
            *t += dt;
        }
        let shoot_dur = rig.clip_duration(clips.shoot).max(0.1);
        if self.shoot_time.is_some_and(|t| t > shoot_dur) {
            self.shoot_time = None;
        }
        self.shoot_w = approach(self.shoot_w, if self.shoot_time.is_some() { 1.0 } else { 0.0 }, 1.0 / 0.08, dt);

        // Hits.
        if let (Some(dir), true) = (m.hit, alive) {
            let ids = [clips.hit_front, clips.hit_back, clips.hit_left, clips.hit_right];
            self.hit = Some(OneShot { clip: pick_by_direction(&ids, &rig.hit_push, dir), time: 0.0 });
            self.hit_w = 1.0;
        }
        if let Some(h) = &mut self.hit {
            h.time += dt;
            let dur = rig.clip_duration(h.clip);
            if h.time > dur - 0.1 {
                self.hit_w = approach(self.hit_w, 0.0, 1.0 / 0.1, dt);
            }
            if h.time > dur || !alive {
                self.hit = None;
                self.hit_w = 0.0;
            }
        }

        // Locomotion weights and the shared phase.
        self.weights.base.clear();
        let mut base = std::mem::take(&mut self.weights.base);
        let stand = 1.0 - self.crouch_w;
        let (fw, bw) = (self.forward_w, 1.0 - self.forward_w);
        let (rx, al) = (1.0 - self.alert_w, self.alert_w);
        let sp = self.sprint_w;
        let s = if alive { speed } else { 0.0 };
        let v = |id, fb| rig.natural_speed(id, fb);
        let fwd_relaxed = [
            (clips.idle, 0.0),
            (clips.walk_forward, v(clips.walk_forward, 4.0)),
            (clips.run_forward, v(clips.run_forward, 6.7)),
        ];
        let fwd_sprint = [
            (clips.idle, 0.0),
            (clips.walk_forward, v(clips.walk_forward, 4.0)),
            (clips.run_forward, v(clips.run_forward, 6.7)),
            (clips.sprint, v(clips.sprint, 9.2)),
        ];
        let alert_idle = clips.alert_idle.or(clips.idle);
        let fwd_alert = [
            (alert_idle, 0.0),
            (clips.alert_walk_forward.or(clips.walk_forward), v(clips.alert_walk_forward, 3.9)),
            (clips.alert_run_forward.or(clips.run_forward), v(clips.alert_run_forward, 6.7)),
        ];
        let back_relaxed = [(clips.idle, 0.0), (clips.run_backward, v(clips.run_backward, 3.7))];
        let back_alert =
            [(alert_idle, 0.0), (clips.alert_run_backward.or(clips.run_backward), v(clips.alert_run_backward, 3.7))];
        let crouch_idle = clips.crouch_idle.or(clips.idle);
        let crouch_alert_idle = clips.crouch_alert_idle.or(crouch_idle);
        let cf = clips.crouch_walk_forward;
        let cb = clips.crouch_walk_backward;
        let c_fwd = [(crouch_idle, 0.0), (cf, v(cf, 2.15))];
        let c_back = [(crouch_idle, 0.0), (cb, v(cb, 2.15))];
        let c_fwd_alert = [(crouch_alert_idle, 0.0), (clips.crouch_alert_walk_forward.or(cf), v(cf, 2.15))];
        let c_back_alert = [(crouch_alert_idle, 0.0), (clips.crouch_alert_walk_backward.or(cb), v(cb, 2.15))];
        chain(&fwd_relaxed, s, stand * fw * rx * (1.0 - sp), &mut base);
        chain(&fwd_sprint, s, stand * fw * rx * sp, &mut base);
        chain(&fwd_alert, s, stand * fw * al, &mut base);
        chain(&back_relaxed, s, stand * bw * rx, &mut base);
        chain(&back_alert, s, stand * bw * al, &mut base);
        chain(&c_fwd, s, self.crouch_w * fw * rx, &mut base);
        chain(&c_back, s, self.crouch_w * bw * rx, &mut base);
        chain(&c_fwd_alert, s, self.crouch_w * fw * al, &mut base);
        chain(&c_back_alert, s, self.crouch_w * bw * al, &mut base);
        let total: f32 = base.iter().map(|e| e.1).sum();
        if total > 1e-6 {
            base.iter_mut().for_each(|e| e.1 /= total);
        } else {
            base.clear();
            base.push((clips.idle, 1.0));
        }
        // Foot sync: the phase advances by ground speed over the blended stride.
        let (mut stride_w, mut stride) = (0.0, 0.0);
        for (id, w) in &base {
            if let Some(c) = id.and_then(|i| rig.library.get(i)).filter(|c| c.cycle && c.stride > 0.05) {
                stride += w * c.stride;
                stride_w += w;
            }
        }
        self.rate = if stride_w > 1e-4 { s / (stride / stride_w) } else { 0.0 };
        self.phase = (self.phase + self.rate * dt).rem_euclid(1.0);
        self.idle_time += dt;

        // Sample the locomotion layer.
        let n = rig.skeleton.len();
        let bind = &rig.skeleton.joints;
        self.acc_rot.clear();
        self.acc_rot.resize(n, [0.0; 4]);
        self.acc_pos.clear();
        self.acc_pos.resize(n, [0.0; 3]);
        self.scratch.resize(n, Xform::IDENTITY);
        for (id, w) in &base {
            for (s, j) in self.scratch.iter_mut().zip(bind) {
                *s = j.bind;
            }
            if let Some(c) = id.and_then(|i| rig.library.get(i)) {
                if c.cycle {
                    c.sample_phase_into(self.phase, &mut self.scratch);
                } else {
                    c.sample_into(self.idle_time, true, &mut self.scratch);
                }
            }
            for (((s, j), ar), ap) in self.scratch.iter().zip(bind).zip(&mut self.acc_rot).zip(&mut self.acc_pos) {
                let sgn = if qdot(s.rotation, j.bind.rotation) < 0.0 { -w } else { *w };
                for (acc, q) in ar.iter_mut().zip(s.rotation) {
                    *acc += q * sgn;
                }
                for (acc, t) in ap.iter_mut().zip(s.translation) {
                    *acc += t * w;
                }
            }
        }
        self.local.clear();
        self.local
            .extend((0..n).map(|k| Xform { rotation: qnormalize(self.acc_rot[k]), translation: self.acc_pos[k] }));
        self.weights.base = base;

        // Turn in place (lower body).
        if let (Some((t, _)), true) = (&self.turn, self.turn_w > 0.0)
            && let Some(c) = t.clip.and_then(|i| rig.library.get(i))
        {
            self.sample_other(rig, c, t.time, false);
            blend_masked(&mut self.local, &self.scratch, &rig.lower_mask, self.turn_w);
        }

        // Air and landing (full body).
        if self.air_w > 0.0 {
            let jump_start = 0.2;
            let (clip, t) = match (self.jumped, clips.jump) {
                (true, Some(j)) => (Some(j), jump_start + self.air_time),
                _ => (clips.fall.or(clips.jump), 1e3),
            };
            if let Some(c) = clip.and_then(|i| rig.library.get(i)) {
                self.sample_other(rig, c, t, false);
                blend_all(&mut self.local, &self.scratch, self.air_w, rig.joints.root);
            }
        }
        if let (Some(l), true) = (&self.land, self.land_w > 0.0)
            && let Some(c) = l.clip.and_then(|i| rig.library.get(i))
        {
            self.sample_other(rig, c, l.time, false);
            blend_all(&mut self.local, &self.scratch, self.land_w, rig.joints.root);
        }

        // Reload (upper body override), standing and crouched versions blended.
        if self.reload_w > 0.0 {
            let t = self.reload_time * reload_rate;
            self.sample_crouch_blend(rig, clips.reload, clips.crouch_reload, t);
            blend_masked(&mut self.local, &self.scratch, &rig.upper_mask, self.reload_w);
        }

        // Shoot kick (upper body additive, relative to the clip's first frame).
        self.shoot_delta.resize(n, Xform::IDENTITY);
        let shoot_target_w = self.shoot_w * (1.0 - self.reload_w);
        if let Some(t) = self.shoot_time {
            self.sample_crouch_blend(rig, clips.shoot, clips.crouch_shoot, t);
            let cur = std::mem::take(&mut self.scratch);
            self.sample_crouch_blend(rig, clips.shoot, clips.crouch_shoot, 0.0);
            let k = 1.0 - (-35.0 * dt).exp();
            for ((d, reference), c) in self.shoot_delta.iter_mut().zip(&self.scratch).zip(&cur) {
                *d = d.lerp(&delta(reference, c), k);
            }
            self.scratch = cur;
        } else {
            let k = 1.0 - (-20.0 * dt).exp();
            for d in &mut self.shoot_delta {
                *d = d.lerp(&Xform::IDENTITY, k);
            }
        }
        for j in 0..n {
            // The smoothed delta itself decays to identity between shots.
            apply_additive(&mut self.local[j], &self.shoot_delta[j], rig.upper_mask[j] * (1.0 - self.reload_w));
        }

        // Hit reaction (full body additive, relative to the clip's rest pose).
        if let (Some(h), true) = (&self.hit, self.hit_w > 0.0)
            && let Some(c) = h.clip.and_then(|i| rig.library.get(i))
        {
            self.sample_other(rig, c, h.time, false);
            let cur = std::mem::take(&mut self.scratch);
            self.sample_other(rig, c, c.duration(), false);
            for (j, ((l, reference), c)) in self.local.iter_mut().zip(&self.scratch).zip(&cur).enumerate() {
                if Some(j) != rig.joints.root {
                    apply_additive(l, &delta(reference, c), self.hit_w);
                }
            }
            self.scratch = cur;
        }

        // Death (full body override, held).
        if let (Some(d), true) = (&self.death, self.death_w > 0.0)
            && let Some(c) = d.clip.and_then(|i| rig.library.get(i))
        {
            self.sample_other(rig, c, d.time, false);
            blend_all(&mut self.local, &self.scratch, self.death_w, None);
        }

        // Procedural legs, torso and aim.
        self.procedural(rig);

        self.weights.turn = self.turn_w;
        self.weights.air = self.air_w;
        self.weights.land = if self.land.is_some() { self.land_w } else { 0.0 };
        self.weights.reload = self.reload_w;
        self.weights.shoot = shoot_target_w;
        self.weights.hit = if self.hit.is_some() { self.hit_w } else { 0.0 };
        self.weights.death = self.death_w;
        &self.local
    }

    /// Sample a clip on top of the bind pose into `scratch`.
    fn sample_other(&mut self, rig: &ThirdPersonRig, clip: &crate::Clip, t: f32, looping: bool) {
        self.scratch.clear();
        self.scratch.extend(rig.skeleton.joints.iter().map(|j| j.bind));
        clip.sample_into(t, looping, &mut self.scratch);
    }

    /// Standing and crouched versions of a one-shot blended by crouch weight, into `scratch`.
    fn sample_crouch_blend(&mut self, rig: &ThirdPersonRig, stand: Option<ClipId>, crouch: Option<ClipId>, t: f32) {
        let stand_clip = stand.and_then(|i| rig.library.get(i));
        let crouch_clip = crouch.and_then(|i| rig.library.get(i)).or(stand_clip);
        self.scratch.clear();
        self.scratch.extend(rig.skeleton.joints.iter().map(|j| j.bind));
        if let Some(c) = stand_clip {
            c.sample_into(t, false, &mut self.scratch);
        }
        if self.crouch_w > 0.0
            && let Some(c) = crouch_clip
        {
            // Same progress through the crouched clip.
            let progress = stand_clip.map_or(0.0, |s| t / s.duration().max(1e-3));
            self.scratch2.clear();
            self.scratch2.extend(rig.skeleton.joints.iter().map(|j| j.bind));
            c.sample_into(progress * c.duration(), false, &mut self.scratch2);
            for (a, b) in self.scratch.iter_mut().zip(&self.scratch2) {
                *a = a.lerp(b, self.crouch_w);
            }
        }
    }

    /// Lower-body yaw, torso counter-yaw, aim pitch and aim correction; then
    /// the model-space transforms.
    fn procedural(&mut self, rig: &ThirdPersonRig) {
        let k = &rig.joints;
        let alive_w = 1.0 - self.death_w;
        let leg_yaw = self.leg_yaw * alive_w;
        if let Some(r) = k.root {
            let q = qaxis_angle([0.0, 1.0, 0.0], leg_yaw);
            self.local[r].rotation = qnormalize(qmul(q, self.local[r].rotation));
        }
        let yaw_total = (self.aim_yaw - leg_yaw) * alive_w;
        let pitch_total = self.aim_pitch * alive_w;
        let lateral = qrotate(qaxis_angle([0.0, 1.0, 0.0], self.aim_yaw), [1.0, 0.0, 0.0]);
        // The torso takes all of the yaw and part of the pitch; the arms
        // (both clavicles, which share a pivot, so the hands stay together
        // on the weapon) take the rest of the pitch, keeping the back
        // straighter at steep angles.
        const YAW_SHARE: [f32; 3] = [0.3, 0.3, 0.4];
        const PITCH_SHARE: [f32; 3] = [0.15, 0.2, 0.25];
        const ARM_PITCH_SHARE: f32 = 0.4;
        let mut deltas: [(Option<usize>, Quat); 5] = [(None, QUAT_IDENTITY); 5];
        for (i, j) in k.spine.iter().enumerate() {
            let yaw = qaxis_angle([0.0, 1.0, 0.0], yaw_total * YAW_SHARE[i]);
            let pitch = qaxis_angle(lateral, -pitch_total * PITCH_SHARE[i]);
            deltas[i] = (*j, qmul(pitch, yaw));
        }
        let arms = if k.clavicles.iter().all(Option::is_some) { ARM_PITCH_SHARE } else { 0.0 };
        if arms == 0.0 {
            // No arms to share with: the spine takes it all.
            for (i, d) in deltas.iter_mut().take(3).enumerate() {
                let extra = qaxis_angle(lateral, -pitch_total * PITCH_SHARE[i] / 0.6 * 0.4);
                d.1 = qmul(extra, d.1);
            }
        }
        for (i, c) in k.clavicles.iter().enumerate() {
            deltas[3 + i] = (*c, qaxis_angle(lateral, -pitch_total * arms));
        }
        self.fk_with(rig, &deltas);

        // Aim correction: turn both arms (about their shared pivot) so the
        // weapon points along the aim.
        let w = self.config.aim_correction * self.alert_w * (1.0 - self.reload_w) * (1.0 - self.sprint_w) * alive_w;
        let pivots: Vec<usize> = match k.clavicles {
            [Some(l), Some(r)] => vec![l, r],
            _ => k.spine[2].into_iter().collect(),
        };
        if let (Some(wj), false, true) = (k.weapon, pivots.is_empty(), w > 1e-3) {
            let want = self.aim_direction();
            for _ in 0..2 {
                let have = normalize_or(self.model[wj].rotate(rig.weapon_forward), want);
                let mut c = qfrom_to(have, want);
                let angle = qangle(c);
                let limit = 35f32.to_radians();
                if angle > limit {
                    c = qscale(c, limit / angle);
                }
                let c = qscale(c, w);
                let corr: Vec<(Option<usize>, Quat)> = pivots.iter().map(|&p| (Some(p), c)).collect();
                self.fk_with(rig, &corr);
            }
        }
    }

    /// Apply model-space rotations at some joints (about their own origin,
    /// in joint order) to `local`, and recompute `model`.
    fn fk_with(&mut self, rig: &ThirdPersonRig, deltas: &[(Option<usize>, Quat)]) {
        let joints = &rig.skeleton.joints;
        self.model.clear();
        for (i, j) in joints.iter().enumerate() {
            let parent = j.parent.filter(|&p| p < self.model.len()).map(|p| self.model[p]);
            if let Some((_, d)) = deltas.iter().find(|(jj, _)| *jj == Some(i)) {
                let p = parent.map_or(QUAT_IDENTITY, |p| p.rotation);
                let l = &mut self.local[i];
                l.rotation = qnormalize(qmul(qconj(p), qmul(*d, qmul(p, l.rotation))));
            }
            let l = self.local[i];
            self.model.push(match parent {
                Some(p) => p.then(&l),
                None => l,
            });
        }
    }
}

/// The input with non-finite numbers zeroed.
fn sanitize(m: &SoldierMotion) -> SoldierMotion {
    let v = |x: Vec3| x.map(|c| finite_or(c, 0.0));
    SoldierMotion {
        velocity: v(m.velocity),
        body_yaw: finite_or(m.body_yaw, 0.0),
        aim_pitch: finite_or(m.aim_pitch, 0.0),
        aim_yaw: finite_or(m.aim_yaw, 0.0),
        hit: m.hit.map(v),
        ..*m
    }
}

/// The clip whose measured direction best matches `dir` (horizontal);
/// falls back to the first present clip.
fn pick_by_direction(ids: &[Option<ClipId>; 4], dirs: &[Option<Vec3>; 4], dir: Vec3) -> Option<ClipId> {
    let d = normalize_or([dir[0], 0.0, dir[2]], [0.0, 0.0, -1.0]);
    let mut best: Option<(f32, ClipId)> = None;
    for (id, v) in ids.iter().zip(dirs) {
        if let (Some(id), Some(v)) = (id, v) {
            let s = dot(*v, d);
            if best.is_none_or(|b| s > b.0) {
                best = Some((s, *id));
            }
        }
    }
    best.map(|b| b.1).or_else(|| ids.iter().flatten().next().copied())
}

/// Additive delta of `cur` relative to `reference`: `inverse(ref) * cur`
/// for rotations (in the joint's own frame), `cur - ref` for translations.
fn delta(reference: &Xform, cur: &Xform) -> Xform {
    Xform {
        rotation: qnormalize(qmul(qconj(reference.rotation), cur.rotation)),
        translation: sub(cur.translation, reference.translation),
    }
}

fn apply_additive(x: &mut Xform, d: &Xform, w: f32) {
    if w <= 0.0 {
        return;
    }
    x.rotation = qnormalize(qmul(x.rotation, qnlerp(QUAT_IDENTITY, d.rotation, w)));
    for a in 0..3 {
        x.translation[a] += d.translation[a] * w;
    }
}

fn blend_masked(dst: &mut [Xform], src: &[Xform], mask: &[f32], w: f32) {
    for ((d, s), m) in dst.iter_mut().zip(src).zip(mask) {
        let t = (m * w).clamp(0.0, 1.0);
        if t > 0.0 {
            *d = d.lerp(s, t);
        }
    }
}

/// Blend every joint, except `keep` (the root, whose transform the
/// locomotion layer owns).
fn blend_all(dst: &mut [Xform], src: &[Xform], w: f32, keep: Option<usize>) {
    let w = w.clamp(0.0, 1.0);
    for (i, (d, s)) in dst.iter_mut().zip(src).enumerate() {
        if Some(i) != keep {
            *d = d.lerp(s, w);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::clips::{Clip, JointTrack};
    use crate::math::Mat4;
    use crate::skeleton::Joint;
    use swbf_assets::anim::zero_crc;

    /// A small humanoid skeleton with the joint names the rig looks for.
    pub fn test_skeleton() -> Skeleton {
        let spec: &[(&str, Option<usize>, Vec3)] = &[
            ("DummyRoot", None, [0.0, 0.0, 0.0]),
            ("bone_root", Some(0), [0.0, 1.0, 0.0]),
            ("bone_pelvis", Some(1), [0.0, 0.0, 0.0]),
            ("bone_l_thigh", Some(2), [0.1, -0.1, 0.0]),
            ("bone_l_calf", Some(3), [0.0, -0.45, 0.0]),
            ("bone_l_foot", Some(4), [0.0, -0.4, 0.0]),
            ("bone_r_thigh", Some(2), [-0.1, -0.1, 0.0]),
            ("bone_r_calf", Some(6), [0.0, -0.45, 0.0]),
            ("bone_r_foot", Some(7), [0.0, -0.4, 0.0]),
            ("bone_a_spine", Some(1), [0.0, 0.0, 0.0]),
            ("bone_b_spine", Some(9), [0.0, 0.15, 0.0]),
            ("bone_ribcage", Some(10), [0.0, 0.15, 0.0]),
            ("bone_neck", Some(11), [0.0, 0.25, 0.0]),
            ("bone_head", Some(12), [0.0, 0.12, 0.0]),
            ("bone_r_upperarm", Some(11), [-0.2, 0.2, 0.0]),
            ("bone_r_hand", Some(14), [0.0, -0.1, 0.4]),
            ("hp_weapons", Some(15), [0.0, 0.0, 0.1]),
        ];
        let mut joints: Vec<Joint> = Vec::new();
        for (name, parent, t) in spec {
            let bind = Xform::new(QUAT_IDENTITY, *t);
            let bind_model = match parent {
                Some(p) => joints[*p].bind_model.then(&bind),
                None => bind,
            };
            let inverse_bind: Mat4 = bind_model.inverse().to_mat4();
            joints.push(Joint {
                name: (*name).into(),
                hash: zero_crc(name),
                parent: *parent,
                bind,
                bind_model,
                inverse_bind,
            });
        }
        Skeleton { name: "test".into(), joints }
    }

    /// A clip that swings the thighs and bobs the root.
    fn cycle(name: &str, frames: u32, stride: f32, swing: f32) -> Clip {
        let rot = |a: f32| qaxis_angle([1.0, 0.0, 0.0], a);
        let n = frames as usize;
        let ph = |i: usize| i as f32 / (n - 1) as f32 * std::f32::consts::TAU;
        Clip {
            name: name.into(),
            hash: zero_crc(name),
            frame_count: frames,
            cycle: true,
            tracks: vec![
                JointTrack {
                    joint: 3,
                    rotations: (0..n).map(|i| rot(swing * ph(i).sin())).collect(),
                    translations: vec![[0.1, -0.1, 0.0]],
                },
                JointTrack {
                    joint: 6,
                    rotations: (0..n).map(|i| rot(-swing * ph(i).sin())).collect(),
                    translations: vec![[-0.1, -0.1, 0.0]],
                },
                JointTrack {
                    joint: 1,
                    rotations: vec![QUAT_IDENTITY],
                    translations: (0..n).map(|i| [0.0, 1.0 + 0.03 * (2.0 * ph(i)).cos(), 0.0]).collect(),
                },
            ],
            root_velocity: [0.0, 0.0, stride / ((frames - 1) as f32 / 30.0)],
            stride,
            phase_offset: 0.0,
        }
    }

    fn oneshot(name: &str, frames: u32, joint: usize, angle: f32) -> Clip {
        let n = frames as usize;
        Clip {
            name: name.into(),
            hash: zero_crc(name),
            frame_count: frames,
            cycle: false,
            tracks: vec![JointTrack {
                joint,
                rotations: (0..n)
                    .map(|i| qaxis_angle([1.0, 0.0, 0.0], angle * (1.0 - i as f32 / (n - 1).max(1) as f32)))
                    .collect(),
                translations: vec![test_skeleton().joints[joint].bind.translation],
            }],
            root_velocity: [0.0; 3],
            stride: 0.0,
            phase_offset: 0.0,
        }
    }

    pub fn test_rig() -> ThirdPersonRig {
        let skeleton = test_skeleton();
        let mut clips = vec![
            oneshot("human_rifle_stand_idle_emote_full", 71, 11, 0.05),
            cycle("human_rifle_stand_walkforward", 21, 2.66, 0.4),
            cycle("human_rifle_stand_runforward", 19, 4.01, 0.7),
            cycle("human_rifle_stand_runbackward", 26, 3.1, 0.5),
            cycle("human_rifle_sprint_full", 15, 4.28, 0.9),
            oneshot("human_rifle_crouch_idle_emote_full", 71, 2, 0.3),
            cycle("human_rifle_crouch_walkforward", 28, 1.94, 0.3),
            cycle("human_rifle_crouch_walkbackward", 28, 1.94, 0.3),
            oneshot("human_rifle_stand_turnleft", 10, 3, 0.2),
            oneshot("human_rifle_stand_turnright", 10, 6, 0.2),
            oneshot("human_rifle_jump", 31, 3, 0.8),
            oneshot("human_rifle_fall", 1, 3, 0.5),
            oneshot("human_rifle_landsoft", 23, 2, 0.4),
            oneshot("human_rifle_stand_shoot_full", 16, 15, 0.3),
            oneshot("human_rifle_stand_reload_full", 75, 14, 0.9),
            oneshot("human_rifle_stand_hitfront", 16, 9, 0.4),
            oneshot("human_rifle_stand_hitback", 16, 9, -0.4),
            oneshot("human_rifle_stand_death_forward", 40, 1, 1.4),
            oneshot("human_rifle_stand_death_backward", 35, 1, -1.4),
        ];
        // The alert idle raises the weapon.
        clips.push(oneshot("human_rifle_standalert_idle_emote_full", 16, 14, -0.6));
        ThirdPersonRig::new(skeleton, ClipLibrary { clips })
    }

    fn lcg(seed: &mut u64) -> f32 {
        *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((*seed >> 33) as f32) / (1u64 << 31) as f32
    }

    pub fn random_motion(seed: &mut u64, prev: &SoldierMotion) -> SoldierMotion {
        let mut m = *prev;
        let r = |s: &mut u64| lcg(s);
        if r(seed) < 0.05 {
            let a = r(seed) * std::f32::consts::TAU;
            let s = r(seed) * 11.0;
            m.velocity = [a.sin() * s, 0.0, a.cos() * s];
        }
        m.body_yaw += (r(seed) - 0.5) * 0.3;
        if r(seed) < 0.02 {
            m.crouch = !m.crouch;
        }
        if r(seed) < 0.02 {
            m.sprint = !m.sprint;
        }
        if r(seed) < 0.01 {
            m.airborne = !m.airborne;
            m.velocity[1] = if m.airborne { 4.0 } else { -12.0 * r(seed) };
        }
        m.aim_pitch = (r(seed) - 0.5) * 3.0;
        m.aim_yaw = (r(seed) - 0.5) * 0.4;
        m.aiming = r(seed) < 0.5;
        m.shots = u32::from(r(seed) < 0.2);
        if r(seed) < 0.01 {
            m.reloading = !m.reloading;
        }
        m.hit = (r(seed) < 0.02).then(|| [r(seed) - 0.5, 0.0, r(seed) - 0.5]);
        if r(seed) < 0.003 {
            m.dead = !m.dead;
        }
        m
    }

    #[test]
    fn deterministic_and_finite_over_long_random_runs() {
        let rig = test_rig();
        let (mut a, mut b) = (Animator::default(), Animator::default());
        let (mut seed, mut m) = (7u64, SoldierMotion::default());
        for step in 0..20_000 {
            m = random_motion(&mut seed, &m);
            let dt = if step % 997 == 0 {
                0.0
            } else if step % 1009 == 0 {
                5.0
            } else {
                1.0 / 60.0
            };
            let pa = a.update(&rig, dt, &m).to_vec();
            let pb = b.update(&rig, dt, &m).to_vec();
            assert_eq!(pa, pb, "step {step}");
            assert!(pa.iter().all(Xform::is_finite), "step {step}");
            assert!(a.model_pose().iter().all(Xform::is_finite));
            let sum: f32 = a.weights().base.iter().map(|e| e.1).sum();
            assert!((sum - 1.0).abs() < 1e-4, "step {step}: weights sum {sum}");
            assert!(a.weights().base.iter().all(|e| e.1 >= 0.0));
        }
    }

    #[test]
    fn nan_inputs_are_ignored() {
        let rig = test_rig();
        let mut a = Animator::default();
        let m = SoldierMotion {
            velocity: [f32::NAN, f32::INFINITY, 1.0],
            body_yaw: f32::NAN,
            aim_pitch: f32::INFINITY,
            hit: Some([f32::NAN; 3]),
            ..Default::default()
        };
        for _ in 0..100 {
            assert!(a.update(&rig, f32::NAN, &m).iter().all(Xform::is_finite));
            assert!(a.update(&rig, 1.0 / 60.0, &m).iter().all(Xform::is_finite));
        }
    }

    #[test]
    fn locomotion_blends_by_speed_and_syncs_feet() {
        let rig = test_rig();
        let mut a = Animator::default();
        let run = rig.clips.run_forward;
        let m = SoldierMotion { velocity: [0.0, 0.0, 6.69], ..Default::default() };
        for _ in 0..60 {
            a.update(&rig, 1.0 / 60.0, &m);
        }
        let w = &a.weights().base;
        assert_eq!(w.len(), 1, "{w:?}");
        assert_eq!(w[0].0, run);
        // One run cycle covers 4.01 m: 6.69 m/s is 1.67 cycles per second.
        assert!((a.cycle_rate() - 6.69 / 4.01).abs() < 1e-3);
        // Halfway between walk and run speed blends the two.
        let m = SoldierMotion { velocity: [0.0, 0.0, 0.5 * (3.99 + 6.69)], ..Default::default() };
        a.update(&rig, 1.0 / 60.0, &m);
        let w = &a.weights().base;
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(w.iter().all(|e| (e.1 - 0.5).abs() < 0.02), "{w:?}");
        // Standing still: the idle alone.
        let mut a = Animator::default();
        a.update(&rig, 1.0 / 60.0, &SoldierMotion::default());
        assert_eq!(a.weights().base, vec![(rig.clips.idle, 1.0)]);
    }

    #[test]
    fn legs_face_travel_and_torso_faces_aim() {
        let rig = test_rig();
        let mut a = Animator::default();
        // Diagonal forward-left (45 degrees towards +X).
        let d = std::f32::consts::FRAC_1_SQRT_2 * 6.0;
        let m = SoldierMotion { velocity: [d, 0.0, d], ..Default::default() };
        for _ in 0..120 {
            a.update(&rig, 1.0 / 60.0, &m);
        }
        assert!((a.leg_yaw() - std::f32::consts::FRAC_PI_4).abs() < 0.01, "{}", a.leg_yaw());
        let model = a.model_pose();
        let pelvis_fwd = model[2].rotate([0.0, 0.0, 1.0]);
        let chest_fwd = model[11].rotate([0.0, 0.0, 1.0]);
        assert!((pelvis_fwd[0].atan2(pelvis_fwd[2]) - std::f32::consts::FRAC_PI_4).abs() < 0.02);
        assert!(chest_fwd[0].atan2(chest_fwd[2]).abs() < 0.02, "{chest_fwd:?}");
        // Backpedal: backward clips, legs straight.
        let m = SoldierMotion { velocity: [0.0, 0.0, -3.0], ..Default::default() };
        for _ in 0..120 {
            a.update(&rig, 1.0 / 60.0, &m);
        }
        assert!(a.leg_yaw().abs() < 0.01);
        assert!(a.weights().base.iter().any(|e| e.0 == rig.clips.run_backward && e.1 > 0.5));
    }

    #[test]
    fn aim_pitch_turns_the_weapon() {
        let rig = test_rig();
        let mut a = Animator::default();
        let m = SoldierMotion { aim_pitch: 0.5, aiming: true, ..Default::default() };
        for _ in 0..60 {
            a.update(&rig, 1.0 / 60.0, &m);
        }
        let w = a.model_pose()[16].rotate([0.0, 0.0, 1.0]);
        let pitch = w[1].atan2((w[0] * w[0] + w[2] * w[2]).sqrt());
        assert!((pitch - 0.5).abs() < 0.05, "weapon pitch {pitch}");
    }

    #[test]
    fn death_plays_once_and_holds() {
        let rig = test_rig();
        let mut a = Animator::default();
        let m = SoldierMotion { hit: Some([0.0, 0.0, -1.0]), dead: true, ..Default::default() };
        a.update(&rig, 1.0 / 60.0, &m);
        let m = SoldierMotion { dead: true, ..Default::default() };
        for _ in 0..300 {
            a.update(&rig, 1.0 / 60.0, &m);
        }
        let held = a.local_pose().to_vec();
        a.update(&rig, 1.0 / 60.0, &m);
        assert_eq!(held, a.local_pose());
        assert_eq!(a.weights().death, 1.0);
        // Respawn resets.
        a.update(&rig, 1.0 / 60.0, &SoldierMotion::default());
        assert_eq!(a.weights().death, 0.0);
    }
}
