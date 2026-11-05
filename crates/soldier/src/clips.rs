//! Animation clips in scene space, bound to a [`Skeleton`].
//!
//! A [`Clip`] is a decoded `zaa_` clip whose tracks point at skeleton joints
//! (by [`zero_crc`] hash) and whose keys are converted to scene space. Root
//! motion (the `DummyRoot` translation, the only bone that travels) is
//! measured into [`Clip::root_velocity`] and [`Clip::stride`] and then
//! removed, because the character capsule drives position; the animator
//! uses the measured speed to set the playback rate so feet do not slide.
//! Cycles also get a [`Clip::phase_offset`] (when the left foot is farthest
//! forward), so cycles of different lengths can be blended in step.

use swbf_assets::anim::{self, FPS, zero_crc};

use crate::math::{Quat, Vec3, Xform, lerp3, qnlerp};
use crate::skeleton::Skeleton;
use crate::space;

/// Index of a clip in a [`ClipLibrary`].
pub type ClipId = usize;

/// One joint's keys. Each list holds one entry per frame, or a single
/// entry when the channel is constant.
#[derive(Debug, Clone, PartialEq)]
pub struct JointTrack {
    /// Index into the skeleton.
    pub joint: usize,
    pub rotations: Vec<Quat>,
    pub translations: Vec<Vec3>,
}

/// A clip bound to a skeleton.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// The resolved name (`human_rifle_stand_runforward`), or `clip_<hash>`.
    pub name: String,
    /// [`zero_crc`] of the name.
    pub hash: u32,
    pub frame_count: u32,
    /// `MINA` bit 0: the clip is a cycle (locomotion). Cycles repeat their
    /// first pose as the last frame, so their period is `frame_count - 1`.
    pub cycle: bool,
    pub tracks: Vec<JointTrack>,
    /// Average root velocity that was removed, scene space, m/s
    /// (`human_rifle_stand_runforward`: 6.7 m/s along +Z).
    pub root_velocity: Vec3,
    /// Horizontal root travel over one period, m (0 for clips in place).
    pub stride: f32,
    /// For cycles: the phase (0..1 of the period) at which the left foot is
    /// farthest forward of the pelvis. Sampling at `phase + phase_offset`
    /// lines up the steps of different cycles.
    pub phase_offset: f32,
}

impl Clip {
    /// Seconds from the first frame to the last (the period of a cycle).
    pub fn duration(&self) -> f32 {
        self.frame_count.saturating_sub(1) as f32 / FPS
    }

    /// Horizontal root speed, m/s.
    pub fn root_speed(&self) -> f32 {
        (self.root_velocity[0].powi(2) + self.root_velocity[2].powi(2)).sqrt()
    }

    /// Write the local transform of every driven joint at `seconds` into
    /// `out` (indexed by joint; undriven joints are left as they are).
    /// Looping wraps with the clip's period; otherwise time is clamped.
    pub fn sample_into(&self, seconds: f32, looping: bool, out: &mut [Xform]) {
        let n = self.frame_count.max(1) as usize;
        let frame = if seconds.is_finite() { seconds * FPS } else { 0.0 };
        let (i0, i1, f) = if looping {
            let period = (n - 1).max(1);
            let x = frame.rem_euclid(period as f32);
            let i0 = (x.floor() as usize).min(period - 1);
            (i0, (i0 + 1).min(n - 1), x - i0 as f32)
        } else {
            let x = frame.clamp(0.0, (n - 1) as f32);
            let i0 = x.floor() as usize;
            (i0, (i0 + 1).min(n - 1), x - i0 as f32)
        };
        for t in &self.tracks {
            if let Some(o) = out.get_mut(t.joint) {
                o.rotation = qnlerp(key(&t.rotations, i0), key(&t.rotations, i1), f);
                o.translation = lerp3(key(&t.translations, i0), key(&t.translations, i1), f);
            }
        }
    }

    /// [`Clip::sample_into`] at a phase of the cycle (0..1, wraps), shifted
    /// by [`Clip::phase_offset`].
    pub fn sample_phase_into(&self, phase: f32, out: &mut [Xform]) {
        let p = (phase + self.phase_offset).rem_euclid(1.0);
        self.sample_into(p * self.duration(), true, out);
    }

    /// The pose at `seconds` on top of `base` (one transform per joint).
    pub fn pose(&self, seconds: f32, looping: bool, base: &[Xform]) -> Vec<Xform> {
        let mut out = base.to_vec();
        self.sample_into(seconds, looping, &mut out);
        out
    }

    /// Bind a decoded clip to `skeleton`: tracks of bones the skeleton lacks
    /// are dropped (as are repeated tracks of one bone), keys are converted
    /// to scene space, root motion is measured and removed.
    pub fn from_anim(c: &anim::Clip, skeleton: &Skeleton) -> Clip {
        Clip::from_anim_with(c, skeleton, Translations::All)
    }

    /// [`Clip::from_anim`] keeping the translations `translations` says;
    /// the other joints hold their bind translation.
    pub fn from_anim_with(c: &anim::Clip, skeleton: &Skeleton, translations: Translations) -> Clip {
        let root = skeleton.find("DummyRoot");
        let body = skeleton.find("bone_root");
        let mut tracks: Vec<JointTrack> = Vec::with_capacity(c.tracks.len());
        let mut root_velocity = [0.0; 3];
        let mut stride = 0.0;
        for t in &c.tracks {
            let Some(joint) = skeleton.find_hash(t.bone) else { continue };
            if tracks.iter().any(|x| x.joint == joint) {
                continue;
            }
            let rotations: Vec<Quat> = t.rotations.iter().map(|&q| space::quat(q)).collect();
            let keep = match translations {
                Translations::All => true,
                Translations::RootsOnly => Some(joint) == root || Some(joint) == body,
                Translations::BindWrists => !skeleton.joints[joint].name.to_ascii_lowercase().ends_with("_wrist"),
            };
            let mut translations: Vec<Vec3> = if keep {
                t.translations.iter().map(|&p| space::point(p)).collect()
            } else {
                vec![skeleton.joints[joint].bind.translation]
            };
            if Some(joint) == root && translations.len() > 1 {
                let (a, b) = (translations[0], translations[translations.len() - 1]);
                let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let dur = c.duration().max(1e-6);
                root_velocity = d.map(|x| x / dur);
                stride = (d[0] * d[0] + d[2] * d[2]).sqrt();
                for p in &mut translations {
                    p[0] = a[0];
                    p[2] = a[2];
                }
            }
            tracks.push(JointTrack { joint, rotations, translations });
        }
        let name = c.name.clone().unwrap_or_else(|| format!("clip_{:08x}", c.hash));
        let mut clip = Clip {
            name,
            hash: c.hash,
            frame_count: c.frame_count,
            cycle: c.flags & 1 != 0,
            tracks,
            root_velocity,
            stride,
            phase_offset: 0.0,
        };
        if clip.cycle {
            clip.phase_offset = left_foot_phase(&clip, skeleton);
        }
        clip
    }
}

/// Which clip translations a rig plays.
///
/// Soldier clips move the root with translations and turn every other
/// joint with rotations; their other translations are the bone lengths of
/// the skeleton they were authored on. The droid banks (`bdroid`,
/// `sbdroid`) carry the human bone lengths too (a B1 clip puts the hand
/// 0.24 m from the elbow, where the `bdroid` skeleton has 0.33 m, and the
/// head 15 cm off), and so do the human clips a droid falls back on;
/// played as they are, a B1's head sinks 9 cm and a B2's arms shrink. The
/// joint frames agree with `human_0` to 0.3 degrees, so rotations carry
/// over unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Translations {
    /// Every track's translations (rigs the clips were authored on: the
    /// human soldiers).
    #[default]
    All,
    /// Only `DummyRoot` and `bone_root` (root motion, crouching, falls);
    /// every other joint keeps the skeleton's bind translation. For rigs
    /// whose bone lengths differ from the clips' (the droids).
    RootsOnly,
    /// Every translation but the wrists', which keep the bind's forearm
    /// length: the B2's first-person clips (`sbdroidfp`) stretch its
    /// forearm from the model's 0.27 m to 0.37 m, which tore its hand off
    /// the wrist blaster.
    BindWrists,
}

/// Entry `i` of a per-frame list that may hold a single constant entry.
fn key<T: Copy + Default>(list: &[T], i: usize) -> T {
    list.get(i).or(list.last()).copied().unwrap_or_default()
}

/// Phase (0..1) at which the left foot is farthest forward (+Z) of the
/// pelvis; 0 when the skeleton has no such joints.
fn left_foot_phase(clip: &Clip, skeleton: &Skeleton) -> f32 {
    let (Some(foot), Some(pelvis)) = (skeleton.find("bone_l_foot"), skeleton.find("bone_pelvis")) else {
        return 0.0;
    };
    let period = clip.frame_count.saturating_sub(1).max(1);
    let base = skeleton.bind_pose();
    let mut best = (f32::NEG_INFINITY, 0.0);
    let steps = (period * 4).max(4);
    let mut local = base.clone();
    let mut model = Vec::new();
    for k in 0..steps {
        let phase = k as f32 / steps as f32;
        local.copy_from_slice(&base);
        clip.sample_into(phase * clip.duration(), true, &mut local);
        skeleton.model_transforms_into(&local, &mut model);
        let ahead = model[foot].translation[2] - model[pelvis].translation[2];
        if ahead > best.0 {
            best = (ahead, phase);
        }
    }
    best.1
}

/// Every clip of the banks a rig uses, bound to its skeleton.
#[derive(Debug, Clone, Default)]
pub struct ClipLibrary {
    pub clips: Vec<Clip>,
}

impl ClipLibrary {
    /// The clip with this name (hashed with [`zero_crc`]).
    pub fn find(&self, name: &str) -> Option<ClipId> {
        let h = zero_crc(name);
        self.clips.iter().position(|c| c.hash == h)
    }

    pub fn get(&self, id: ClipId) -> Option<&Clip> {
        self.clips.get(id)
    }

    /// Bind every clip of `banks` (earlier banks win on duplicate hashes).
    pub fn from_banks(banks: &[&anim::AnimBank], skeleton: &Skeleton) -> ClipLibrary {
        ClipLibrary::from_banks_with(banks, skeleton, Translations::All)
    }

    /// [`ClipLibrary::from_banks`] keeping only the translations
    /// `translations` says (see [`Translations`]).
    pub fn from_banks_with(banks: &[&anim::AnimBank], skeleton: &Skeleton, translations: Translations) -> ClipLibrary {
        let mut clips: Vec<Clip> = Vec::new();
        for b in banks {
            for c in &b.clips {
                if clips.iter().any(|x| x.hash == c.hash) {
                    continue;
                }
                clips.push(Clip::from_anim_with(c, skeleton, translations));
            }
        }
        ClipLibrary { clips }
    }
}

/// The third-person clips the animator plays, by role. Missing roles are
/// `None` and fall back as each field says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThirdPersonClips {
    /// Relaxed standing idle (`human_rifle_stand_idle_emote_full`).
    pub idle: Option<ClipId>,
    /// Weapon raised (`human_rifle_standalert_idle_emote_full`); falls back to `idle`.
    pub alert_idle: Option<ClipId>,
    pub walk_forward: Option<ClipId>,
    pub alert_walk_forward: Option<ClipId>,
    pub run_forward: Option<ClipId>,
    pub alert_run_forward: Option<ClipId>,
    pub run_backward: Option<ClipId>,
    pub alert_run_backward: Option<ClipId>,
    /// `human_rifle_sprint_full` (bank `human_1`).
    pub sprint: Option<ClipId>,
    pub crouch_idle: Option<ClipId>,
    pub crouch_alert_idle: Option<ClipId>,
    pub crouch_walk_forward: Option<ClipId>,
    pub crouch_alert_walk_forward: Option<ClipId>,
    pub crouch_walk_backward: Option<ClipId>,
    pub crouch_alert_walk_backward: Option<ClipId>,
    pub turn_left: Option<ClipId>,
    pub turn_right: Option<ClipId>,
    pub crouch_turn_left: Option<ClipId>,
    pub crouch_turn_right: Option<ClipId>,
    pub jump: Option<ClipId>,
    pub fall: Option<ClipId>,
    pub land_soft: Option<ClipId>,
    pub land_hard: Option<ClipId>,
    pub shoot: Option<ClipId>,
    pub crouch_shoot: Option<ClipId>,
    pub reload: Option<ClipId>,
    pub crouch_reload: Option<ClipId>,
    /// Hit reactions; the animator picks by the side each clip pushes the
    /// body towards (measured from the data, see [`crate::animator`]).
    pub hit_front: Option<ClipId>,
    pub hit_back: Option<ClipId>,
    pub hit_left: Option<ClipId>,
    pub hit_right: Option<ClipId>,
    pub death_forward: Option<ClipId>,
    pub death_backward: Option<ClipId>,
    pub death_left: Option<ClipId>,
    pub death_right: Option<ClipId>,
}

/// Role name and clip name of every third-person rifle clip, in the order
/// of [`ThirdPersonClips`] fields.
pub const THIRD_PERSON_RIFLE: [(&str, &str); 35] = [
    ("idle", "human_rifle_stand_idle_emote_full"),
    ("alert_idle", "human_rifle_standalert_idle_emote_full"),
    ("walk_forward", "human_rifle_stand_walkforward"),
    ("alert_walk_forward", "human_rifle_standalert_walkforward"),
    ("run_forward", "human_rifle_stand_runforward"),
    ("alert_run_forward", "human_rifle_standalert_runforward"),
    ("run_backward", "human_rifle_stand_runbackward"),
    ("alert_run_backward", "human_rifle_standalert_runbackward"),
    ("sprint", "human_rifle_sprint_full"),
    ("crouch_idle", "human_rifle_crouch_idle_emote_full"),
    ("crouch_alert_idle", "human_rifle_crouchalert_idle_emote_full"),
    ("crouch_walk_forward", "human_rifle_crouch_walkforward"),
    ("crouch_alert_walk_forward", "human_rifle_crouchalert_walkforward"),
    ("crouch_walk_backward", "human_rifle_crouch_walkbackward"),
    ("crouch_alert_walk_backward", "human_rifle_crouchalert_walkbackward"),
    ("turn_left", "human_rifle_stand_turnleft"),
    ("turn_right", "human_rifle_stand_turnright"),
    ("crouch_turn_left", "human_rifle_crouch_turnleft"),
    ("crouch_turn_right", "human_rifle_crouch_turnright"),
    ("jump", "human_rifle_jump"),
    ("fall", "human_rifle_fall"),
    ("land_soft", "human_rifle_landsoft"),
    ("land_hard", "human_rifle_landhard"),
    ("shoot", "human_rifle_stand_shoot_full"),
    ("crouch_shoot", "human_rifle_crouch_shoot_full"),
    ("reload", "human_rifle_stand_reload_full"),
    ("crouch_reload", "human_rifle_crouch_reload_full"),
    ("hit_front", "human_rifle_stand_hitfront"),
    ("hit_back", "human_rifle_stand_hitback"),
    ("hit_left", "human_rifle_stand_hitleft"),
    ("hit_right", "human_rifle_stand_hitright"),
    ("death_forward", "human_rifle_stand_death_forward"),
    ("death_backward", "human_rifle_stand_death_backward"),
    ("death_left", "human_rifle_stand_death_left"),
    ("death_right", "human_rifle_stand_death_right"),
];

/// Where a role's clip comes from on a rig that layers its own bank over
/// the human banks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoleSource {
    /// The class's own clip (`bdroid_rifle_stand_shoot`; a human rig's
    /// human clips are its own). It animates every joint the human clip
    /// does.
    Own(String),
    /// The class's own clip for the joints it animates, and the human clip
    /// for the rest (most droid idles and runs move only the upper body:
    /// the legs, the hips and the timing come from the human clip, as the
    /// game layers a partial bank; see [`layer_clip`]).
    Layered { own: String, human: String },
    /// The human clip, played on the class's skeleton (rotations, plus
    /// root translations on a droid: see [`Translations`]).
    Human(String),
    /// Neither bank has it.
    Missing,
}

/// One role and where its clip comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleClip {
    pub role: &'static str,
    pub source: RoleSource,
}

/// The names a role's human clip (`human_rifle_stand_shoot_full`) has in
/// the bank `bank` (`bdroid`): the same name with `human` replaced, then
/// without the `_full` suffix (the droid banks drop it:
/// `bdroid_rifle_stand_shoot`). `humanfp_` names map the same way
/// (`sbdroidfp_rifle_idle`).
pub fn layered_names(human: &str, bank: &str) -> Vec<String> {
    let rest = human.strip_prefix("humanfp").or_else(|| human.strip_prefix("human")).unwrap_or(human);
    let own = format!("{bank}{rest}");
    let mut out = vec![own.clone()];
    if let Some(short) = own.strip_suffix("_full") {
        out.push(short.to_owned());
    }
    out
}

/// Resolve `roles` (role, human clip name) in `lib`: the clip named after
/// `bank` first (see [`layered_names`]), then the human clip. Without a
/// bank every clip found is the rig's own.
pub fn resolve_layered(
    lib: &ClipLibrary,
    roles: &[(&'static str, &'static str)],
    bank: Option<&str>,
) -> Vec<(Option<ClipId>, RoleClip)> {
    roles
        .iter()
        .map(|&(role, human)| {
            let own =
                bank.and_then(|b| layered_names(human, b).into_iter().find_map(|n| lib.find(&n).map(|id| (id, n))));
            match (own, lib.find(human)) {
                (Some((id, n)), _) => (Some(id), RoleClip { role, source: RoleSource::Own(n) }),
                (None, Some(id)) if bank.is_some() => {
                    (Some(id), RoleClip { role, source: RoleSource::Human(human.to_owned()) })
                }
                (None, Some(id)) => (Some(id), RoleClip { role, source: RoleSource::Own(human.to_owned()) }),
                (None, None) => (None, RoleClip { role, source: RoleSource::Missing }),
            }
        })
        .collect()
}

/// Whether a joint is part of a leg (thigh, calf, foot, toe).
fn is_leg(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["thigh", "calf", "foot", "toe"].iter().any(|k| n.contains(k))
}

/// The least horizontal travel over a clip (first key to last) that counts
/// as root motion, metres.
const TRAVEL_MIN: f32 = 0.05;

/// A track resampled to `frames` keys by normalized time (a constant
/// track stays one key).
fn resample(t: &JointTrack, from_frames: u32, frames: u32) -> JointTrack {
    if from_frames == frames || (t.rotations.len() <= 1 && t.translations.len() <= 1) {
        return t.clone();
    }
    let at = |i: u32| {
        let x = if frames > 1 { i as f32 / (frames - 1) as f32 * from_frames.saturating_sub(1) as f32 } else { 0.0 };
        let i0 = x.floor() as usize;
        (i0, i0 + 1, x - i0 as f32)
    };
    let rot = |list: &[Quat]| -> Vec<Quat> {
        if list.len() <= 1 {
            return list.to_vec();
        }
        (0..frames).map(at).map(|(a, b, f)| qnlerp(key(list, a), key(list, b), f)).collect()
    };
    let pos = |list: &[Vec3]| -> Vec<Vec3> {
        if list.len() <= 1 {
            return list.to_vec();
        }
        (0..frames).map(at).map(|(a, b, f)| lerp3(key(list, a), key(list, b), f)).collect()
    };
    JointTrack { joint: t.joint, rotations: rot(&t.rotations), translations: pos(&t.translations) }
}

/// A class's own clip for a role, made whole from the human clip of the
/// same role, joint by joint, the way the game layers a partial bank over
/// the human one (`docs/design/clone-wars.md` 8.3). Returns the clip and
/// whether the human clip filled anything in.
///
/// - **Partial** own clips (most droid idles, walks and runs animate only
///   the upper body: 17 tracks against the human's 25) take the human
///   clip's timing (frame count, cycle, root motion, stride), its tracks
///   for every joint the own clip lacks, and, when the own clip has no
///   legs, the human clip's `DummyRoot` and `bone_root` too: an own clip's
///   lowered hips over straight bind legs would sink the droid 15 cm. The
///   own tracks are resampled to the human clip's length.
/// - **Whole** own clips keep their tracks. For locomotion (`cycle_role`:
///   the human clip is a cycle) they become a cycle (the droid banks leave
///   the flag unset), root travel the bank put in `bone_root` (the B2's
///   walks) is measured into the root velocity and removed, with the hips
///   centred on the origin, and a clip with no travel at all takes the
///   human clip's speed so the feet keep step with the ground.
pub fn layer_clip(own: &Clip, human: &Clip, skeleton: &Skeleton) -> (Clip, bool) {
    let has = |c: &Clip, j: usize| c.tracks.iter().any(|t| t.joint == j);
    let partial = human.tracks.iter().any(|t| !has(own, t.joint));
    let is_root = |j: usize| [skeleton.find("DummyRoot"), skeleton.find("bone_root")].contains(&Some(j));
    if partial {
        let legless = human.tracks.iter().any(|t| is_leg(&skeleton.joints[t.joint].name) && !has(own, t.joint));
        let mut tracks: Vec<JointTrack> = Vec::with_capacity(human.tracks.len().max(own.tracks.len()));
        for t in &human.tracks {
            let mine = own.tracks.iter().find(|o| o.joint == t.joint).filter(|_| !(legless && is_root(t.joint)));
            tracks.push(match mine {
                Some(o) => resample(o, own.frame_count, human.frame_count),
                None => t.clone(),
            });
        }
        for o in own.tracks.iter().filter(|o| !has(human, o.joint)) {
            tracks.push(resample(o, own.frame_count, human.frame_count));
        }
        let mut clip = Clip { name: own.name.clone(), hash: own.hash, tracks, ..human.clone() };
        locomotion(&mut clip, human, skeleton);
        return (clip, true);
    }
    let mut clip = own.clone();
    locomotion(&mut clip, human, skeleton);
    (clip, false)
}

/// For a locomotion role (the human clip is a cycle): make `clip` a cycle,
/// move root travel in its `bone_root` track into its root velocity (hips
/// centred over the origin, as the capsule carries them), give a clip that
/// still has no travel the human clip's speed, and set its phase offset.
fn locomotion(clip: &mut Clip, human: &Clip, skeleton: &Skeleton) {
    if !human.cycle {
        return;
    }
    clip.cycle = true;
    let dur = clip.duration().max(1e-6);
    if let Some(body) = skeleton.find("bone_root")
        && let Some(t) = clip.tracks.iter_mut().find(|t| t.joint == body)
        && t.translations.len() > 1
    {
        let n = t.translations.len();
        let (a, b) = (t.translations[0], t.translations[n - 1]);
        let d = [b[0] - a[0], 0.0, b[2] - a[2]];
        let travel = (d[0] * d[0] + d[2] * d[2]).sqrt();
        if travel >= TRAVEL_MIN {
            for (i, p) in t.translations.iter_mut().enumerate() {
                let s = i as f32 / (n - 1) as f32;
                p[0] -= d[0] * s;
                p[2] -= d[2] * s;
            }
            let m = n as f32;
            let mean = t.translations.iter().fold([0.0f32; 2], |s, p| [s[0] + p[0] / m, s[1] + p[2] / m]);
            let bind = skeleton.joints[body].bind.translation;
            for p in &mut t.translations {
                p[0] -= mean[0] - bind[0];
                p[2] -= mean[1] - bind[2];
            }
            if clip.stride < TRAVEL_MIN {
                clip.root_velocity = d.map(|x| x / dur);
                clip.stride = travel;
            }
        }
    }
    if clip.stride < TRAVEL_MIN && human.stride >= TRAVEL_MIN {
        clip.root_velocity = human.root_velocity;
        clip.stride = human.root_speed() * dur;
    }
    clip.phase_offset = left_foot_phase(clip, skeleton);
}

/// [`resolve_layered`], then every role that plays the class's own clip
/// gets it made whole from the role's human clip ([`layer_clip`], in
/// place in `lib`); such roles report [`RoleSource::Layered`] when the
/// human clip filled in joints. Without a bank this is
/// [`resolve_layered`].
pub fn layer_roles(
    lib: &mut ClipLibrary,
    skeleton: &Skeleton,
    roles: &[(&'static str, &'static str)],
    bank: Option<&str>,
) -> Vec<(Option<ClipId>, RoleClip)> {
    let mut found = resolve_layered(lib, roles, bank);
    if bank.is_none() {
        return found;
    }
    let mut done: Vec<(ClipId, ClipId)> = Vec::new();
    // The bank's clips as loaded: a clip two roles share is layered from
    // its original each time, not from the first role's result.
    let original: Vec<(ClipId, Clip)> = found
        .iter()
        .filter(|f| matches!(f.1.source, RoleSource::Own(_)))
        .filter_map(|f| f.0)
        .map(|k| (k, lib.clips[k].clone()))
        .collect();
    for (i, (id, rc)) in found.iter_mut().enumerate() {
        let (Some(own), RoleSource::Own(name)) = (*id, &rc.source) else { continue };
        let Some(human) = lib.find(roles[i].1) else { continue };
        let Some((_, own_clip)) = original.iter().find(|o| o.0 == own) else { continue };
        let (clip, filled) = layer_clip(own_clip, &lib.clips[human], skeleton);
        if filled {
            rc.source = RoleSource::Layered { own: name.clone(), human: roles[i].1.to_owned() };
        }
        // An own clip shared by two roles is layered once per human clip.
        match done.iter().find(|d| d.0 == own) {
            None => {
                lib.clips[own] = clip;
                done.push((own, human));
            }
            Some(&(_, h)) if h == human => {}
            Some(_) => {
                lib.clips.push(clip);
                *id = Some(lib.clips.len() - 1);
            }
        }
    }
    found
}

impl ThirdPersonClips {
    /// [`ThirdPersonClips::resolve`] with the class's own bank (`bdroid`)
    /// over the human clips, and where each role came from.
    pub fn resolve_layered(lib: &ClipLibrary, bank: Option<&str>) -> (ThirdPersonClips, Vec<RoleClip>) {
        let found = resolve_layered(lib, &THIRD_PERSON_RIFLE, bank);
        let ids: Vec<Option<ClipId>> = found.iter().map(|f| f.0).collect();
        (ThirdPersonClips::from_ids(&ids), found.into_iter().map(|f| f.1).collect())
    }

    /// [`ThirdPersonClips::resolve_layered`] with every own clip made
    /// whole from its human clip ([`layer_roles`]): what a droid plays.
    pub fn layer(lib: &mut ClipLibrary, skeleton: &Skeleton, bank: Option<&str>) -> (ThirdPersonClips, Vec<RoleClip>) {
        let found = layer_roles(lib, skeleton, &THIRD_PERSON_RIFLE, bank);
        let ids: Vec<Option<ClipId>> = found.iter().map(|f| f.0).collect();
        (ThirdPersonClips::from_ids(&ids), found.into_iter().map(|f| f.1).collect())
    }

    /// Look up every role of [`THIRD_PERSON_RIFLE`] in `lib`.
    pub fn resolve(lib: &ClipLibrary) -> ThirdPersonClips {
        let f = |role: &str| THIRD_PERSON_RIFLE.iter().find(|(r, _)| *r == role).and_then(|(_, name)| lib.find(name));
        ThirdPersonClips {
            idle: f("idle"),
            alert_idle: f("alert_idle"),
            walk_forward: f("walk_forward"),
            alert_walk_forward: f("alert_walk_forward"),
            run_forward: f("run_forward"),
            alert_run_forward: f("alert_run_forward"),
            run_backward: f("run_backward"),
            alert_run_backward: f("alert_run_backward"),
            sprint: f("sprint"),
            crouch_idle: f("crouch_idle"),
            crouch_alert_idle: f("crouch_alert_idle"),
            crouch_walk_forward: f("crouch_walk_forward"),
            crouch_alert_walk_forward: f("crouch_alert_walk_forward"),
            crouch_walk_backward: f("crouch_walk_backward"),
            crouch_alert_walk_backward: f("crouch_alert_walk_backward"),
            turn_left: f("turn_left"),
            turn_right: f("turn_right"),
            crouch_turn_left: f("crouch_turn_left"),
            crouch_turn_right: f("crouch_turn_right"),
            jump: f("jump"),
            fall: f("fall"),
            land_soft: f("land_soft"),
            land_hard: f("land_hard"),
            shoot: f("shoot"),
            crouch_shoot: f("crouch_shoot"),
            reload: f("reload"),
            crouch_reload: f("crouch_reload"),
            hit_front: f("hit_front"),
            hit_back: f("hit_back"),
            hit_left: f("hit_left"),
            hit_right: f("hit_right"),
            death_forward: f("death_forward"),
            death_backward: f("death_backward"),
            death_left: f("death_left"),
            death_right: f("death_right"),
        }
    }

    /// The roles from clip ids in [`THIRD_PERSON_RIFLE`] order (missing
    /// entries are `None`).
    pub fn from_ids(ids: &[Option<ClipId>]) -> ThirdPersonClips {
        let f = |i: usize| ids.get(i).copied().flatten();
        ThirdPersonClips {
            idle: f(0),
            alert_idle: f(1),
            walk_forward: f(2),
            alert_walk_forward: f(3),
            run_forward: f(4),
            alert_run_forward: f(5),
            run_backward: f(6),
            alert_run_backward: f(7),
            sprint: f(8),
            crouch_idle: f(9),
            crouch_alert_idle: f(10),
            crouch_walk_forward: f(11),
            crouch_alert_walk_forward: f(12),
            crouch_walk_backward: f(13),
            crouch_alert_walk_backward: f(14),
            turn_left: f(15),
            turn_right: f(16),
            crouch_turn_left: f(17),
            crouch_turn_right: f(18),
            jump: f(19),
            fall: f(20),
            land_soft: f(21),
            land_hard: f(22),
            shoot: f(23),
            crouch_shoot: f(24),
            reload: f(25),
            crouch_reload: f(26),
            hit_front: f(27),
            hit_back: f(28),
            hit_left: f(29),
            hit_right: f(30),
            death_forward: f(31),
            death_backward: f(32),
            death_left: f(33),
            death_right: f(34),
        }
    }

    /// Roles of [`THIRD_PERSON_RIFLE`] the library lacks.
    pub fn missing(&self) -> Vec<&'static str> {
        let ids = self.ids();
        THIRD_PERSON_RIFLE.iter().zip(ids).filter(|(_, id)| id.is_none()).map(|((r, _), _)| *r).collect()
    }

    /// Every role's clip, in [`THIRD_PERSON_RIFLE`] order.
    pub fn ids(&self) -> [Option<ClipId>; 35] {
        [
            self.idle,
            self.alert_idle,
            self.walk_forward,
            self.alert_walk_forward,
            self.run_forward,
            self.alert_run_forward,
            self.run_backward,
            self.alert_run_backward,
            self.sprint,
            self.crouch_idle,
            self.crouch_alert_idle,
            self.crouch_walk_forward,
            self.crouch_alert_walk_forward,
            self.crouch_walk_backward,
            self.crouch_alert_walk_backward,
            self.turn_left,
            self.turn_right,
            self.crouch_turn_left,
            self.crouch_turn_right,
            self.jump,
            self.fall,
            self.land_soft,
            self.land_hard,
            self.shoot,
            self.crouch_shoot,
            self.reload,
            self.crouch_reload,
            self.hit_front,
            self.hit_back,
            self.hit_left,
            self.hit_right,
            self.death_forward,
            self.death_backward,
            self.death_left,
            self.death_right,
        ]
    }
}

/// The first-person rifle clips (`humanfp` bank), by role.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FirstPersonClips {
    pub idle: Option<ClipId>,
    pub run: Option<ClipId>,
    pub shoot: Option<ClipId>,
    pub reload: Option<ClipId>,
    pub jump: Option<ClipId>,
    pub jump_land: Option<ClipId>,
    /// Arms flailing while thrown.
    pub flail: Option<ClipId>,
}

/// Role name and clip name of every first-person rifle clip.
pub const FIRST_PERSON_RIFLE: [(&str, &str); 7] = [
    ("idle", "humanfp_rifle_idle"),
    ("run", "humanfp_rifle_run"),
    ("shoot", "humanfp_rifle_shoot"),
    ("reload", "humanfp_rifle_reload"),
    ("jump", "humanfp_rifle_jump"),
    ("jump_land", "humanfp_rifle_jump_land"),
    ("flail", "humanfp_rifle_flail"),
];

impl FirstPersonClips {
    /// [`FirstPersonClips::resolve`] with the class's own first-person
    /// bank (`sbdroidfp`) over the `humanfp` clips, and where each role
    /// came from.
    pub fn resolve_layered(lib: &ClipLibrary, bank: Option<&str>) -> (FirstPersonClips, Vec<RoleClip>) {
        let found = resolve_layered(lib, &FIRST_PERSON_RIFLE, bank);
        let f = |i: usize| found[i].0;
        let clips = FirstPersonClips {
            idle: f(0),
            run: f(1),
            shoot: f(2),
            reload: f(3),
            jump: f(4),
            jump_land: f(5),
            flail: f(6),
        };
        (clips, found.into_iter().map(|f| f.1).collect())
    }

    /// Look up every role of [`FIRST_PERSON_RIFLE`] in `lib`.
    pub fn resolve(lib: &ClipLibrary) -> FirstPersonClips {
        let f = |i: usize| lib.find(FIRST_PERSON_RIFLE[i].1);
        FirstPersonClips { idle: f(0), run: f(1), shoot: f(2), reload: f(3), jump: f(4), jump_land: f(5), flail: f(6) }
    }

    /// Roles the library lacks.
    pub fn missing(&self) -> Vec<&'static str> {
        let ids = [self.idle, self.run, self.shoot, self.reload, self.jump, self.jump_land, self.flail];
        FIRST_PERSON_RIFLE.iter().zip(ids).filter(|(_, id)| id.is_none()).map(|((r, _), _)| *r).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn droid_names_follow_the_human_ones() {
        assert_eq!(
            layered_names("human_rifle_stand_shoot_full", "bdroid"),
            ["bdroid_rifle_stand_shoot_full", "bdroid_rifle_stand_shoot"]
        );
        assert_eq!(layered_names("human_rifle_stand_runforward", "sbdroid"), ["sbdroid_rifle_stand_runforward"]);
        assert_eq!(layered_names("humanfp_rifle_idle", "sbdroidfp"), ["sbdroidfp_rifle_idle"]);
    }

    fn clip(name: &str) -> Clip {
        Clip {
            name: name.into(),
            hash: zero_crc(name),
            frame_count: 2,
            cycle: false,
            tracks: Vec::new(),
            root_velocity: [0.0; 3],
            stride: 0.0,
            phase_offset: 0.0,
        }
    }

    #[test]
    fn own_clips_win_and_human_clips_fill_in() {
        let lib = ClipLibrary {
            clips: vec![
                clip("human_rifle_stand_shoot_full"),
                clip("bdroid_rifle_stand_shoot"),
                clip("human_rifle_stand_death_forward"),
            ],
        };
        let (c, roles) = ThirdPersonClips::resolve_layered(&lib, Some("bdroid"));
        assert_eq!((c.shoot, c.death_forward, c.idle), (Some(1), Some(2), None));
        let source = |role: &str| roles.iter().find(|r| r.role == role).unwrap().source.clone();
        assert_eq!(source("shoot"), RoleSource::Own("bdroid_rifle_stand_shoot".into()));
        assert_eq!(source("death_forward"), RoleSource::Human("human_rifle_stand_death_forward".into()));
        assert_eq!(source("idle"), RoleSource::Missing);
        // Without a bank: the plain lookup, every clip the rig's own.
        let (plain, roles) = ThirdPersonClips::resolve_layered(&lib, None);
        assert_eq!(plain, ThirdPersonClips::resolve(&lib));
        assert!(roles.iter().all(|r| !matches!(r.source, RoleSource::Human(_))));
    }

    /// Every role maps to its own clip, whatever the order of the table:
    /// the positional [`ThirdPersonClips::from_ids`] agrees with the
    /// by-name [`ThirdPersonClips::resolve`] on a library holding every
    /// clip (shuffled, so ids differ from table positions).
    #[test]
    fn every_role_resolves_by_name_and_by_position() {
        let mut names: Vec<&str> = THIRD_PERSON_RIFLE.iter().map(|r| r.1).collect();
        names.extend(FIRST_PERSON_RIFLE.iter().map(|r| r.1));
        names.reverse();
        let lib = ClipLibrary { clips: names.iter().map(|n| clip(n)).collect() };
        let (layered, _) = ThirdPersonClips::resolve_layered(&lib, None);
        let plain = ThirdPersonClips::resolve(&lib);
        assert_eq!(layered, plain);
        assert!(plain.missing().is_empty());
        for ((_, name), id) in THIRD_PERSON_RIFLE.iter().zip(plain.ids()) {
            assert_eq!(lib.clips[id.unwrap()].name, *name);
        }
        let (fp_layered, _) = FirstPersonClips::resolve_layered(&lib, None);
        let fp = FirstPersonClips::resolve(&lib);
        assert_eq!(fp_layered, fp);
        assert!(fp.missing().is_empty());
        assert_eq!(lib.clips[fp.flail.unwrap()].name, "humanfp_rifle_flail");
    }

    /// A skeleton DummyRoot - bone_root - (bone_pelvis - bone_l_thigh,
    /// bone_ribcage).
    fn rig() -> Skeleton {
        use crate::math::{QUAT_IDENTITY, Xform};
        // (name, parent, model-space position)
        let joints: [(&str, Option<usize>, Vec3); 5] = [
            ("DummyRoot", None, [0.0; 3]),
            ("bone_root", Some(0), [0.0, 1.0, 0.0]),
            ("bone_pelvis", Some(1), [0.0, 1.0, 0.0]),
            ("bone_l_thigh", Some(2), [0.1, 0.9, 0.0]),
            ("bone_ribcage", Some(1), [0.0, 1.3, 0.0]),
        ];
        let joints = joints
            .iter()
            .map(|&(name, parent, at)| {
                let from: Vec3 = parent.map_or([0.0; 3], |p: usize| joints[p].2);
                crate::skeleton::Joint {
                    name: name.into(),
                    hash: zero_crc(name),
                    parent,
                    bind: Xform::new(QUAT_IDENTITY, [at[0] - from[0], at[1] - from[1], at[2] - from[2]]),
                    bind_model: Xform::new(QUAT_IDENTITY, at),
                    inverse_bind: Xform::new(QUAT_IDENTITY, [-at[0], -at[1], -at[2]]).to_mat4(),
                }
            })
            .collect();
        Skeleton { name: "test".into(), joints }
    }

    fn track(joint: usize, n: usize, f: impl Fn(usize) -> Vec3) -> JointTrack {
        JointTrack { joint, rotations: vec![crate::math::QUAT_IDENTITY], translations: (0..n).map(f).collect() }
    }

    #[test]
    fn a_partial_own_clip_takes_legs_hips_and_timing_from_the_human_clip() {
        let sk = rig();
        let mut human = clip("human_rifle_stand_runforward");
        human.frame_count = 11;
        human.cycle = true;
        human.stride = 4.0;
        human.root_velocity = [0.0, 0.0, 12.0];
        human.tracks = vec![
            track(0, 1, |_| [0.0; 3]),
            track(1, 11, |_| [0.0, 1.0, 0.0]),
            track(2, 1, |_| [0.0; 3]),
            track(3, 11, |i| [0.1, -0.1, i as f32 * 0.01]),
            track(4, 1, |_| [0.0, 0.3, 0.0]),
        ];
        // The droid's upper body only, with its hips 15 cm lower.
        let mut own = clip("bdroid_rifle_stand_runforward");
        own.frame_count = 6;
        own.tracks =
            vec![track(0, 1, |_| [0.0; 3]), track(1, 6, |_| [0.0, 0.85, 0.0]), track(4, 6, |i| [0.0, 0.3, i as f32])];
        let (c, filled) = layer_clip(&own, &human, &sk);
        assert!(filled);
        assert_eq!(
            (c.name.as_str(), c.frame_count, c.cycle, c.stride),
            ("bdroid_rifle_stand_runforward", 11, true, 4.0)
        );
        let of = |j: usize| c.tracks.iter().find(|t| t.joint == j).unwrap();
        assert_eq!(of(1).translations[3], [0.0, 1.0, 0.0], "the human hips");
        assert_eq!(of(3), &human.tracks[3], "the human legs");
        // The droid's chest, resampled from 6 to 11 frames.
        assert_eq!(of(4).translations.len(), 11);
        assert!((of(4).translations[10][2] - 5.0).abs() < 1e-5 && (of(4).translations[1][2] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_whole_own_cycle_moves_hip_travel_into_root_motion() {
        let sk = rig();
        let mut human = clip("human_rifle_stand_walkforward");
        human.frame_count = 21;
        human.cycle = true;
        human.stride = 2.6;
        human.root_velocity = [0.0, 0.0, 3.9];
        human.tracks = vec![track(1, 21, |_| [0.0, 1.0, 0.0]), track(3, 21, |_| [0.1, -0.1, 0.0])];
        // The B2's walk: whole, not flagged a cycle, its 2.66 m of travel
        // in bone_root from an offset start.
        let mut own = clip("sbdroid_rifle_stand_walkforward");
        own.frame_count = 21;
        own.tracks =
            vec![track(1, 21, |i| [0.0, 1.0, 0.44 + 2.66 * i as f32 / 20.0]), track(3, 21, |_| [0.1, -0.1, 0.0])];
        let (c, filled) = layer_clip(&own, &human, &sk);
        assert!(!filled && c.cycle);
        assert!((c.stride - 2.66).abs() < 1e-4 && (c.root_velocity[2] - 2.66 / (20.0 / FPS)).abs() < 1e-3);
        for p in &c.tracks[0].translations {
            assert!(p[2].abs() < 1e-4, "hips over the origin: {p:?}");
        }
        // A whole cycle with no travel at all takes the human speed.
        own.tracks[0] = track(1, 21, |_| [0.0, 1.0, 0.1]);
        let (c, _) = layer_clip(&own, &human, &sk);
        assert_eq!(c.root_velocity, human.root_velocity);
        assert!((c.stride - 3.9 * 20.0 / FPS).abs() < 1e-4);
        // Not a locomotion role: kept as it is.
        human.cycle = false;
        let (c, _) = layer_clip(&own, &human, &sk);
        assert_eq!(c, own);
    }
}
