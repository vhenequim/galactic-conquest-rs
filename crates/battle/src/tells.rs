//! What bots show of their reactions (`docs/design/reactive-bots.md` 3.8):
//! their callouts as text over the caller's head, friend or enemy, for
//! callers within `tells.callout_range` with a clear line from the camera.
//! A label stays (faded) when its caller ducks out of sight after it was
//! seen; "Man down!" stays 2.5 s. Labels sit on a dark plate (readable on
//! sand and sky), are pushed up clear of each other and of the post
//! markers, and point at their caller with a short tick. The bots' voice
//! hook is the same [`AgentNote::Callout`]; the flinch of a hit bot is drawn
//! in [`crate::soldiers`]. Drawing only: the match is not changed.

use battle_sim::agents::{AgentNote, CalloutKind};
use battle_sim::events::MatchEvent;
use battle_sim::{Match, SoldierId, TeamId};
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use egui::{Align2, Color32, FontId, Pos2, Stroke};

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
    /// The camera has seen the caller while the label was up (it then
    /// stays, faded, when the caller ducks out of sight).
    pub seen: bool,
}

/// "Man down!" is shown at least this long, seconds.
pub const MAN_DOWN_TIME: f32 = 2.5;
/// A label whose caller went out of sight is drawn at this opacity.
const HIDDEN_ALPHA: f32 = 0.55;

/// How long a label of `kind` is shown when others show `keep` seconds.
pub fn keep_time(kind: CalloutKind, keep: f32) -> f32 {
    if kind == CalloutKind::ManDown { keep.max(MAN_DOWN_TIME) } else { keep }
}

impl Callouts {
    /// A new callout replaces the caller's last one.
    pub fn say(&mut self, soldier: SoldierId, kind: CalloutKind) {
        self.shown.retain(|c| c.soldier != soldier);
        self.shown.push(Callout { soldier, kind, age: 0.0, seen: false });
    }

    /// Ages the labels; those older than their time (`keep` seconds,
    /// longer for "Man down!") go.
    pub fn age(&mut self, dt: f32, keep: f32) {
        for c in &mut self.shown {
            c.age += dt;
        }
        self.shown.retain(|c| c.age < keep_time(c.kind, keep));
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

/// Screen rectangles of the post markers on screen (as `screens` draws
/// them: the pip 3 m over the post and its distance below), which labels
/// keep clear of.
fn post_marker_rects(m: &Match, cam: &Camera, cam_t: &GlobalTransform) -> Vec<egui::Rect> {
    m.scene()
        .command_posts
        .iter()
        .filter_map(|cp| {
            let base = cp.capture.as_ref().map_or(Vec3::from(cp.pose.translation), |v| Vec3::from(v.pose.translation));
            let top = Vec3::new(base.x, Vec3::from(cp.pose.translation).y + 3.0, base.z);
            let p = cam.world_to_viewport(cam_t, top).ok()?;
            Some(egui::Rect::from_min_max(Pos2::new(p.x - 24.0, p.y - 14.0), Pos2::new(p.x + 24.0, p.y + 30.0)))
        })
        .collect()
}

/// Moves `r` up until it overlaps none of `placed` (a few tries).
fn clear_of(mut r: egui::Rect, placed: &[egui::Rect]) -> egui::Rect {
    for _ in 0..8 {
        match placed.iter().find(|p| p.intersects(r)) {
            Some(p) => r = r.translate(egui::vec2(0.0, p.top() - r.bottom() - 2.0)),
            None => break,
        }
    }
    r
}

/// One label to draw: distance, anchor over the head, the head, text,
/// colour, opacity and font size.
type Label = (f32, Pos2, Pos2, &'static str, Color32, f32, f32);

/// Draws the callout labels.
pub fn draw_callouts(
    mut contexts: EguiContexts,
    game: Res<MatchRes>,
    tuning: Res<TuningRes>,
    mut callouts: ResMut<Callouts>,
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
    // Nearest first: a nearer label keeps its place, farther ones move up.
    let mut items: Vec<Label> = Vec::new();
    for c in &mut callouts.shown {
        if Some(c.soldier) == view.eyes {
            continue;
        }
        let Some(s) = m.soldier(c.soldier).filter(|s| s.is_alive()) else { continue };
        let visible = label_visible(m, c.soldier, eye, t.callout_range).is_some();
        c.seen |= visible;
        let head = s.head();
        if !c.seen || head.distance(eye) > t.callout_range * 1.2 {
            continue;
        }
        let (Ok(p), Ok(h)) = (cam.world_to_viewport(cam_t, head + Vec3::Y * 0.6), cam.world_to_viewport(cam_t, head))
        else {
            continue;
        };
        let friend = Some(s.team) == mine;
        // Fades over the last third of its time; fainter once out of sight.
        let keep = keep_time(c.kind, t.callout_time).max(0.01);
        let a = (3.0 * (1.0 - c.age / keep)).clamp(0.0, 1.0) * if visible { 1.0 } else { HIDDEN_ALPHA };
        let (r, g, b) = if friend { (150, 210, 255) } else { (255, 175, 115) };
        let color = Color32::from_rgba_unmultiplied(r, g, b, (a * 255.0) as u8);
        let d = head.distance(eye);
        let size = (21.0 - 0.15 * d).clamp(14.0, 20.0);
        items.push((d, Pos2::new(p.x, p.y), Pos2::new(h.x, h.y), c.kind.text(), color, a, size));
    }
    items.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut placed = post_marker_rects(m, cam, cam_t);
    for (_, at, head, text, color, a, size) in items {
        let galley = painter.layout_no_wrap(text.to_string(), FontId::proportional(size), color);
        let want = Align2::CENTER_BOTTOM.anchor_size(at, galley.size()).expand2(egui::vec2(5.0, 2.0));
        let r = clear_of(want, &placed);
        placed.push(r);
        let plate = Color32::from_rgba_unmultiplied(0, 0, 0, (a * 165.0) as u8);
        // A tick from the plate down to the caller's head.
        let tick_from = Pos2::new(r.center().x, r.bottom());
        let tick_to = Pos2::new(head.x, head.y - 4.0);
        if tick_to.y - tick_from.y > 3.0 {
            painter.line_segment([tick_from, tick_to], Stroke::new(3.0, plate));
            painter.line_segment([tick_from, tick_to], Stroke::new(1.2, color));
        }
        painter.rect_filled(r, 4.0, plate);
        painter.galley(r.min + egui::vec2(5.0, 2.0), galley, color);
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
        assert_eq!(c.shown[1], Callout { soldier: SoldierId(1), kind: CalloutKind::TakingFire, age: 0.0, seen: false });
        c.age(1.0, 1.5);
        assert_eq!(c.shown.len(), 2);
        // "Man down!" stays longer than the others.
        c.age(0.6, 1.5);
        assert_eq!(c.shown.len(), 1);
        assert_eq!(c.shown[0].kind, CalloutKind::ManDown);
        c.age(1.0, 1.5);
        assert!(c.shown.is_empty());
    }
}
