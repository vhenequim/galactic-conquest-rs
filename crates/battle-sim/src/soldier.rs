//! One soldier model for the human and the bots: the same controller,
//! rifle, aim (with recoil), health, hitboxes and respawn rules. A bot is
//! a soldier whose [`SoldierInput`] comes from `battle_ai` instead of the
//! keyboard and mouse.

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use soldier::Animator;

use crate::hitbox::{Hitbox, Zone};
use crate::ids::{PostId, SoldierId, TeamId, Tick};
use crate::movement::MoveState;
use crate::weapon::{Aim, WeaponState};

/// What a soldier asks for in one tick: the human's keys or a bot's
/// decision, applied the same way. Presses are explicit, as in
/// [`crate::movement::MoveInput`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SoldierInput {
    /// Wanted direction in the view's frame: x right, y forward, length up to 1.
    pub wish: Vec2,
    /// View turn this tick, degrees on screen (x right, y up), applied with
    /// [`Aim::look`] (so pulling against recoil uses it up first). The
    /// human's mouse goes through [`crate::sim::Match::look`] every frame
    /// instead and leaves this zero.
    pub look: Vec2,
    pub jump_pressed: bool,
    pub jump_held: bool,
    /// Wants to be crouched.
    pub crouch: bool,
    /// Crouch went down this tick (starts slides).
    pub crouch_pressed: bool,
    /// Firing, aiming and reloading cancel it, as for the S1 player.
    pub sprint: bool,
    pub walk: bool,
    pub fire: bool,
    pub ads: bool,
    pub reload_pressed: bool,
    /// A bot's last resort when stuck (design 4.4, stage 4): stand at this
    /// point instead of moving this tick. Only bots, only where the standing
    /// capsule fits; the AI checks that nobody who could notice sees either
    /// end. The human's is ignored.
    pub warp: Option<Vec3>,
    // S3 (`docs/design/s3-classes.md` 2.3). All default off, all recorded
    // in the input log, so replays and lab parity hold.
    /// F held: revive the downed friend in front (anyone), or repair the
    /// droid in front (a class with a repair beam).
    pub interact: bool,
    /// G held: cook a grenade (thrown on release) or ready a pack (dropped
    /// on release).
    pub gadget: bool,
    /// With `gadget`: the release throws underhand (right mouse held).
    pub lob: bool,
    /// Pressed: switch to this weapon slot (0 primary, 1 sidearm).
    pub slot: Option<u8>,
    /// While downed: die now (the app sends it after Space is held 1 s).
    pub give_up: bool,
    /// While downed, pressed: call for a medic.
    pub call_medic: bool,
    /// Pressed: an order to the human's fireteam.
    pub order: Option<PlayerOrder>,
}

/// An order the human gives its fireteam (S3, `s3-classes.md` 1.8). Points
/// come from the app's crosshair ray.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum PlayerOrder {
    /// Follow me (the default).
    Follow,
    /// Regroup on me (sprint back, then follow).
    Regroup,
    /// Hold at this point, facing this view yaw (degrees).
    Hold { at: Vec3, facing: f32 },
    /// Attack (capture) this post.
    Attack { post: PostId },
    /// Defend this post.
    Defend { post: PostId },
    /// Two members suppress this point for 8 s.
    Suppress { at: Vec3 },
    /// One or two members flank toward this point.
    Flank { at: Vec3 },
    /// Revive me (sent with the medic call while downed).
    ReviveMe,
    /// Drop the order: back to Follow.
    Cancel,
}

/// Who drives a soldier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Control {
    Human,
    Bot,
}

/// Where a soldier is in the death and spawn cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Life {
    Alive,
    /// Down at zero health and revivable (T3, a side whose rule is
    /// `ZeroHealth::Downed`): lies in its death clip with hitboxes, cannot
    /// move, fire or capture. `bleed_left` ticks until it bleeds out (the
    /// count pauses while a revive runs); `by` downed it.
    Downed {
        at: Tick,
        by: Option<SoldierId>,
        bleed_left: u32,
    },
    /// Died at this tick; becomes [`Life::Waiting`] when the death clip is over.
    Dead {
        at: Tick,
    },
    /// May spawn from `ready_at` on, at an owned post (the human picks it on
    /// the spawn screen, bots through `Agents::spawn_choice`).
    Waiting {
        ready_at: Tick,
        choice: Option<PostId>,
    },
}

/// A soldier's match statistics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Score {
    pub kills: u32,
    pub deaths: u32,
    pub captures: u32,
    pub shots: u32,
    pub hits: u32,
    pub headshots: u32,
    pub damage: f32,
    /// Enemies this soldier downed (S3; kills stay real deaths).
    pub downs: u32,
    /// Friends it revived.
    pub revives: u32,
    /// Health it repaired with the beam.
    pub repair_hp: f32,
}

/// One soldier.
#[derive(Clone, Debug)]
pub struct Soldier {
    pub id: SoldierId,
    pub team: TeamId,
    /// Index into the match's classes ([`crate::setup::MatchSetup::class_names`]:
    /// team 1's, then team 2's; one per team in the GCW era).
    pub class: usize,
    /// `TK-421`, for name tags and the kill feed.
    pub name: String,
    pub control: Control,
    pub life: Life,
    pub mover: MoveState,
    pub aim: Aim,
    pub gun: WeaponState,
    pub health: f32,
    pub max_health: f32,
    /// Seconds since the last damage (regeneration waits for it).
    pub since_damage: f32,
    /// Hit volumes posed this tick (empty while not alive).
    pub hitboxes: Vec<Hitbox>,
    /// The third-person animator, when the class has a rig.
    pub animator: Option<Animator>,
    /// Feet at the previous tick, for drawing between ticks.
    pub feet_prev: Vec3,
    /// The input applied this tick.
    pub input: SoldierInput,
    /// The tick of the last shot fired (muzzle flash, hearing).
    pub fired_at: Option<Tick>,
    pub spawned_at: Tick,
    pub score: Score,
    // S3 (`docs/design/s3-classes.md` 2.3).
    /// The downed body's own health (T3: 100), separate from `health`.
    pub down_health: f32,
    /// Times this soldier went down in this life (a third zero-health kills).
    pub downs: u8,
    /// Just revived: may not fire before this tick (the 0.4 s get-up).
    pub up_until: Tick,
    /// An interaction (revive, repair) holds the hands this tick: no fire,
    /// ADS, reload, slot switch or throw. Set by the interaction phase,
    /// read by the weapons phase.
    pub busy: bool,
    /// Weapon slots, the sidearm's state and the gadget (the active slot's
    /// state stays in `gun`, so every reader of `gun` keeps working).
    pub kit: crate::arms::Kit,
    /// The class to play from the next spawn (the spawn screen's pick,
    /// [`crate::sim::Match::request_class`]).
    pub pending_class: Option<usize>,
    /// Why the soldier last died (`None` before its first death).
    pub cause: Option<crate::events::DeathCause>,
}

impl Soldier {
    /// Standing and acting (not downed, dead or waiting).
    pub fn is_alive(&self) -> bool {
        self.life == Life::Alive
    }

    /// Down and revivable (T3).
    pub fn is_downed(&self) -> bool {
        matches!(self.life, Life::Downed { .. })
    }

    /// On the field: standing or downed. A downed body can be hit, counts
    /// toward the team's units and shows as alive on every public channel.
    pub fn on_field(&self) -> bool {
        matches!(self.life, Life::Alive | Life::Downed { .. })
    }

    pub fn is_bot(&self) -> bool {
        self.control == Control::Bot
    }

    /// The eye, where shots leave and sight starts.
    pub fn eye(&self) -> Vec3 {
        self.mover.eye_position()
    }

    /// Unit view direction, recoil included.
    pub fn view_dir(&self) -> Vec3 {
        view_dir(self.aim.view_yaw(), self.aim.view_pitch())
    }

    /// The centre of the torso hitbox at chest height (or 1.2 m above the
    /// feet without one): the default aim point. A skeleton rig has several
    /// torso capsules (neck, upper back, chest, belly); the one whose centre
    /// is nearest 70% of the head's height above the feet is the chest.
    pub fn chest(&self) -> Vec3 {
        let feet = self.mover.feet;
        let want = feet.y + 0.7 * (self.head().y - feet.y);
        self.hitboxes
            .iter()
            .filter(|h| h.zone == Zone::Torso)
            .map(|h| (h.a + h.b) * 0.5)
            .min_by(|a, b| (a.y - want).abs().total_cmp(&(b.y - want).abs()))
            .unwrap_or(feet + Vec3::Y * 1.2)
    }

    /// The centre of the head hitbox (or just below the eye without one).
    /// A head of several capsules (the B1's skull and snout) gives the mean
    /// of their centres; one capsule gives its own centre, computed as
    /// before (no sum), so it is the same to the bit.
    pub fn head(&self) -> Vec3 {
        let mut heads = self.hitboxes.iter().filter(|h| h.zone == Zone::Head);
        let Some(first) = heads.next() else { return self.eye() - Vec3::Y * 0.1 };
        let centre = |h: &Hitbox| (h.a + h.b) * 0.5;
        match heads.next() {
            None => centre(first),
            Some(second) => {
                let (sum, n) =
                    heads.fold((centre(first) + centre(second), 2.0f32), |(s, n), h| (s + centre(h), n + 1.0));
                sum / n
            }
        }
    }
}

/// The view direction of yaw and pitch in degrees (yaw 0 looks along -Z
/// and grows to the left, pitch grows upwards), as the camera uses.
pub fn view_dir(yaw_deg: f32, pitch_deg: f32) -> Vec3 {
    let (y, p) = (yaw_deg.to_radians(), pitch_deg.to_radians());
    Vec3::new(-y.sin() * p.cos(), p.sin(), -y.cos() * p.cos())
}

/// Yaw and pitch in degrees that look along `dir` (the inverse of [`view_dir`]).
pub fn yaw_pitch_of(dir: Vec3) -> (f32, f32) {
    let d = dir.normalize_or(Vec3::NEG_Z);
    let yaw = (-d.x).atan2(-d.z).to_degrees().rem_euclid(360.0);
    let pitch = d.y.clamp(-1.0, 1.0).asin().to_degrees();
    (yaw, pitch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_directions_round_trip() {
        assert!(view_dir(0.0, 0.0).abs_diff_eq(Vec3::NEG_Z, 1e-6));
        assert!(view_dir(90.0, 0.0).abs_diff_eq(Vec3::NEG_X, 1e-6), "yaw grows to the left");
        assert!(view_dir(0.0, 90.0).abs_diff_eq(Vec3::Y, 1e-6));
        for (y, p) in [(10.0, 5.0), (200.0, -30.0), (359.0, 80.0)] {
            let (y2, p2) = yaw_pitch_of(view_dir(y, p));
            assert!((y2 - y).abs() < 1e-3 && (p2 - p).abs() < 1e-3, "{y} {p}: {y2} {p2}");
        }
    }
}
