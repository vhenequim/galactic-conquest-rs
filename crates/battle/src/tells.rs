//! What bots show of their reactions (`docs/design/reactive-bots.md` 3.8):
//! their callouts as text over the caller's head, friend or enemy, for
//! callers within `tells.callout_range` with a clear line from the camera.
//! The bots' voice hook is the same [`AgentNote::Callout`]; the flinch of a
//! hit bot is drawn in [`crate::soldiers`]. Drawing only: the match is not
//! changed.

use battle_sim::agents::{AgentNote, CalloutKind};
use battle_sim::events::MatchEvent;
use battle_sim::{Match, SoldierId, TeamId};
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use egui::{Align2, Color32, FontId, Pos2};

use crate::TuningRes;
use crate::camera::{CameraView, WorldCamera};
use crate::game::{MatchRes, MatchRestarted, SimEvent};

/// Callouts on screen: who said what, and for how long already.
#[derive(Resource, Debug, Clone, Default)]
pub struct Callouts {
    pub shown: Vec<Callout>,
}

/// One callout label.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Callout {
    pub soldier: SoldierId,
    pub kind: CalloutKind,
    pub age: f32,
}

impl Callouts {
    /// A new callout replaces the caller's last one.
    pub fn say(&mut self, soldier: SoldierId, kind: CalloutKind) {
        self.shown.retain(|c| c.soldier != soldier);
        self.shown.push(Callout { soldier, kind, age: 0.0 });
    }

    /// Ages the labels; those older than `keep` seconds go.
    pub fn age(&mut self, dt: f32, keep: f32) {
        for c in &mut self.shown {
            c.age += dt;
        }
        self.shown.retain(|c| c.age < keep);
    }
}

/// Collects the bots' callouts from the match's events.
pub fn callout_events(
    time: Res<Time>,
    tuning: Res<TuningRes>,
    mut callouts: ResMut<Callouts>,
    mut events: MessageReader<SimEvent>,
    mut restarted: MessageReader<MatchRestarted>,
) {
    if restarted.read().count() > 0 {
        callouts.shown.clear();
    }
    callouts.age(time.delta_secs(), tuning.0.tells.callout_time);
    for SimEvent(e) in events.read() {
        if let MatchEvent::Agent(AgentNote::Callout { soldier, kind }) = e {
            callouts.say(*soldier, *kind);
        }
    }
}

/// Whether a label over `soldier` is drawn for a camera at `eye`: alive,
/// within `range` and in plain sight (the head from the camera).
pub fn label_visible(m: &Match, soldier: SoldierId, eye: Vec3, range: f32) -> Option<Vec3> {
    let s = m.soldier(soldier).filter(|s| s.is_alive())?;
    let head = s.head();
    (head.distance(eye) <= range && m.world().clear_line(eye, head)).then_some(head)
}

/// Draws the callout labels.
pub fn draw_callouts(
    mut contexts: EguiContexts,
    game: Res<MatchRes>,
    tuning: Res<TuningRes>,
    callouts: Res<Callouts>,
    view: Res<CameraView>,
    camera: Query<(&Camera, &GlobalTransform), With<WorldCamera>>,
) -> Result {
    let t = &tuning.0.tells;
    if !t.callouts || callouts.shown.is_empty() {
        return Ok(());
    }
    let Ok((cam, cam_t)) = camera.single() else { return Ok(()) };
    let ctx = contexts.ctx_mut()?;
    let m = &game.0;
    let eye = cam_t.translation();
    let mine: Option<TeamId> = view.eyes.or(m.human()).and_then(|id| m.soldier(id)).map(|s| s.team);
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("callouts")));
    for c in &callouts.shown {
        if Some(c.soldier) == view.eyes {
            continue;
        }
        let Some(head) = label_visible(m, c.soldier, eye, t.callout_range) else { continue };
        let Ok(p) = cam.world_to_viewport(cam_t, head + Vec3::Y * 0.6) else { continue };
        let friend = m.soldier(c.soldier).is_some_and(|s| Some(s.team) == mine);
        // Fades over the last third of its time.
        let keep = t.callout_time.max(0.01);
        let a = (3.0 * (1.0 - c.age / keep)).clamp(0.0, 1.0);
        let (r, g, b) = if friend { (150, 210, 255) } else { (255, 170, 110) };
        let color = Color32::from_rgba_unmultiplied(r, g, b, (a * 255.0) as u8);
        let shadow = Color32::from_rgba_unmultiplied(0, 0, 0, (a * 200.0) as u8);
        let size = (21.0 - 0.15 * head.distance(eye)).clamp(14.0, 20.0);
        let at = Pos2::new(p.x, p.y);
        painter.text(
            at + egui::vec2(1.0, 1.0),
            Align2::CENTER_BOTTOM,
            c.kind.text(),
            FontId::proportional(size),
            shadow,
        );
        painter.text(at, Align2::CENTER_BOTTOM, c.kind.text(), FontId::proportional(size), color);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_callout_replaces_the_callers_last_and_old_ones_go() {
        let mut c = Callouts::default();
        c.say(SoldierId(1), CalloutKind::Contact);
        c.say(SoldierId(2), CalloutKind::ManDown);
        c.say(SoldierId(1), CalloutKind::TakingFire);
        assert_eq!(c.shown.len(), 2);
        assert_eq!(c.shown[1], Callout { soldier: SoldierId(1), kind: CalloutKind::TakingFire, age: 0.0 });
        c.age(1.0, 1.5);
        assert_eq!(c.shown.len(), 2);
        c.age(0.6, 1.5);
        assert!(c.shown.is_empty());
    }
}
