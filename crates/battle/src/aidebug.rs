//! The F4 AI debug view: what the bots think, drawn over the world.
//!
//! * Lines in the world (gizmos): the navigation's corridor nodes within
//!   40 m of the camera (crosses), cover points within 30 m (a post with
//!   its wall normal, taller for high cover), every bot's view within 60 m
//!   (a short line), and for the selected bot its path, its cover spot, a
//!   line to its target and its remembered contacts.
//! * A panel (egui) for the selected bot: difficulty, goal, action,
//!   target, aim error, reaction state and awareness bars; and every bot's
//!   goal over its head within 40 m.
//!
//! The bot nearest the crosshair is selected when the view opens; `[` and
//! `]` step through the bots; the script's `select` picks one.

use battle_ai::BotDebug;
use battle_nav::CoverHeight;
use battle_sim::{Match, SoldierId};
use bevy::prelude::*;
use bevy_egui::EguiContexts;
use bevy_egui::egui::{self, Align2, Color32, FontId, Pos2};

use crate::camera::{CameraView, WorldCamera};
use crate::game::{BrainsRes, MatchRes};
use crate::player::InputMode;

/// The AI debug view's state.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct AiDebugView {
    pub on: bool,
    pub selected: Option<SoldierId>,
}

/// The bot nearest the view's line from `eye` along `dir`, by angle,
/// within 120 m.
pub fn bot_under_crosshair(m: &Match, eye: Vec3, dir: Vec3) -> Option<SoldierId> {
    m.soldiers()
        .iter()
        .filter(|s| s.is_bot() && s.is_alive())
        .filter_map(|s| {
            let to = s.chest() - eye;
            let d = to.length();
            (d > 0.5 && d < 120.0).then(|| (s.id, to.dot(dir) / d))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

/// Picks the selected bot: the one under the crosshair when the view
/// opens, then `[` and `]` step through the bots alive.
pub fn select_bot(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    game: Res<MatchRes>,
    camera: Query<&Transform, With<WorldCamera>>,
    mut ai: ResMut<AiDebugView>,
) {
    if !ai.on {
        return;
    }
    let m = &game.0;
    if ai.selected.is_none_or(|id| m.soldier(id).is_none_or(|s| !s.is_bot()))
        && let Ok(cam) = camera.single()
    {
        ai.selected = bot_under_crosshair(m, cam.translation, cam.rotation * Vec3::NEG_Z);
    }
    if mode.scripted {
        return;
    }
    let step: i32 =
        i32::from(keys.just_pressed(KeyCode::BracketRight)) - i32::from(keys.just_pressed(KeyCode::BracketLeft));
    if step != 0 {
        let bots: Vec<SoldierId> = m.soldiers().iter().filter(|s| s.is_bot() && s.is_alive()).map(|s| s.id).collect();
        if bots.is_empty() {
            return;
        }
        let at = ai.selected.and_then(|id| bots.iter().position(|b| *b == id)).unwrap_or(0) as i32;
        ai.selected = Some(bots[(at + step).rem_euclid(bots.len() as i32) as usize]);
    }
}

fn cross(gizmos: &mut Gizmos, p: Vec3, r: f32, color: Color) {
    gizmos.line(p - Vec3::X * r, p + Vec3::X * r, color);
    gizmos.line(p - Vec3::Z * r, p + Vec3::Z * r, color);
    gizmos.line(p, p + Vec3::Y * r * 1.5, color);
}

/// The world part of the view: nodes, cover, views, the selected bot's plan.
pub fn draw_ai_gizmos(
    game: Res<MatchRes>,
    brains: Res<BrainsRes>,
    ai: Res<AiDebugView>,
    view: Res<CameraView>,
    camera: Query<&Transform, With<WorldCamera>>,
    mut gizmos: Gizmos,
) {
    if !ai.on {
        return;
    }
    let Ok(cam) = camera.single() else { return };
    let centre = cam.translation;
    let m = &game.0;
    let nav = brains.0.nav();
    for i in 0..nav.node_count() as u32 {
        let p = nav.node_pos(i);
        if p.distance(centre) < 40.0 {
            cross(&mut gizmos, p + Vec3::Y * 0.05, 0.4, Color::srgb(0.3, 1.0, 0.4));
        }
    }
    let mut ids = Vec::new();
    nav.covers_near(centre, 30.0, &mut ids);
    for id in ids {
        let c = nav.cover(id);
        let (h, color) = match c.height {
            CoverHeight::Low => (0.9, Color::srgb(0.3, 0.7, 1.0)),
            CoverHeight::High => (1.6, Color::srgb(0.2, 0.4, 1.0)),
        };
        gizmos.line(c.pos, c.pos + Vec3::Y * h, color);
        gizmos.line(c.pos + Vec3::Y * 0.3, c.pos + Vec3::Y * 0.3 + c.normal * 0.6, color);
    }
    for s in m.soldiers().iter().filter(|s| s.is_bot() && s.is_alive() && Some(s.id) != view.eyes) {
        if s.eye().distance(centre) < 60.0 {
            gizmos.line(s.eye(), s.eye() + s.view_dir() * 2.0, Color::srgb(1.0, 0.9, 0.2));
        }
    }
    let Some(id) = ai.selected else { return };
    let Some(s) = m.soldier(id) else { return };
    let Some(d) = brains.0.debug(id) else { return };
    let path: Vec<Vec3> =
        std::iter::once(s.mover.feet).chain(d.path.iter().copied()).map(|p| p + Vec3::Y * 0.1).collect();
    if path.len() >= 2 {
        gizmos.linestrip(path, Color::srgb(1.0, 0.5, 0.1));
    }
    if let Some(c) = d.cover {
        cross(&mut gizmos, c + Vec3::Y * 0.05, 0.7, Color::srgb(0.2, 0.6, 1.0));
    }
    if let Some(t) = d.target.and_then(|t| m.soldier(t)) {
        gizmos.line(s.eye(), t.chest(), Color::srgb(1.0, 0.2, 0.2));
    }
    for (_, p, _) in &d.contacts {
        cross(&mut gizmos, *p, 0.5, Color::srgb(1.0, 0.3, 0.8));
    }
    gizmos.line(s.mover.feet, s.mover.feet + Vec3::Y * 2.6, Color::WHITE);
}

/// One panel line per field of a bot's debug state.
pub fn panel_lines(m: &Match, id: SoldierId, d: &BotDebug) -> Vec<String> {
    let name = |id: SoldierId| m.soldier(id).map_or_else(|| format!("#{}", id.0), |s| s.name.clone());
    let s = m.soldier(id);
    let mut lines = vec![
        format!("{}  ({})", name(id), d.difficulty),
        format!("goal    {}", d.goal),
        format!("action  {}", d.action),
        format!("target  {}", d.target.map_or_else(|| "-".to_string(), name)),
        format!("aim err {:.2} deg{}", d.aim_error, if d.reacting { "  reacting" } else { "" }),
        format!("path    {} points  cover {}", d.path.len(), if d.cover.is_some() { "yes" } else { "no" }),
        format!("contacts {}", d.contacts.len()),
    ];
    if let Some(s) = s {
        lines.push(format!("health  {:.0}/{:.0}  clip {}", s.health, s.max_health, s.gun.clip));
    }
    lines
}

/// The panel: the selected bot's state and awareness, and goals over heads.
pub fn draw_ai_panel(
    mut contexts: EguiContexts,
    game: Res<MatchRes>,
    brains: Res<BrainsRes>,
    ai: Res<AiDebugView>,
    view: Res<CameraView>,
    camera: Query<(&Camera, &GlobalTransform), With<WorldCamera>>,
) -> Result {
    if !ai.on {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let m = &game.0;
    let screen = ctx.viewport_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("aidebug")));
    let white = Color32::from_rgb(240, 240, 235);
    if let Ok((cam, cam_t)) = camera.single() {
        let eye = cam_t.translation();
        for s in m.soldiers().iter().filter(|s| s.is_bot() && s.is_alive() && Some(s.id) != view.eyes) {
            let head = s.head() + Vec3::Y * 0.9;
            if head.distance(eye) > 40.0 {
                continue;
            }
            let Ok(p) = cam.world_to_viewport(cam_t, head) else { continue };
            let Some(d) = brains.0.debug(s.id) else { continue };
            let selected = ai.selected == Some(s.id);
            let color = if selected { Color32::from_rgb(255, 200, 60) } else { Color32::from_rgb(200, 230, 255) };
            painter.text(
                Pos2::new(p.x, p.y),
                Align2::CENTER_BOTTOM,
                format!("{} {}", s.name, d.goal),
                FontId::monospace(11.0),
                color,
            );
        }
    }
    let x = screen.min.x + 12.0;
    let mut y = screen.min.y + 250.0;
    let Some(id) = ai.selected else {
        painter.text(Pos2::new(x, y), Align2::LEFT_TOP, "AI debug: no bot selected", FontId::monospace(13.0), white);
        return Ok(());
    };
    let Some(d) = brains.0.debug(id) else { return Ok(()) };
    let lines = panel_lines(m, id, &d);
    let body = lines.join("\n");
    let galley = painter.layout_no_wrap(body, FontId::monospace(13.0), white);
    let bars = d.awareness.len().min(8) as f32 * 16.0;
    let rect = egui::Rect::from_min_size(Pos2::new(x, y), galley.size() + egui::vec2(0.0, bars + 4.0)).expand(6.0);
    painter.rect_filled(rect.with_max_x(rect.max.x.max(x + 260.0)), 4.0, Color32::from_rgba_unmultiplied(0, 0, 0, 170));
    let h = galley.size().y;
    painter.galley(Pos2::new(x, y), galley, white);
    y += h + 4.0;
    for (who, a) in d.awareness.iter().take(8) {
        let name = m.soldier(*who).map_or_else(|| format!("#{}", who.0), |s| s.name.clone());
        painter.text(Pos2::new(x, y), Align2::LEFT_TOP, &name, FontId::monospace(11.0), white);
        let bar = egui::Rect::from_min_size(Pos2::new(x + 80.0, y + 2.0), egui::vec2(150.0, 9.0));
        painter.rect_filled(bar, 2.0, Color32::from_gray(60));
        let full = a.clamp(0.0, 1.0);
        let c = if full >= 1.0 { Color32::from_rgb(255, 80, 60) } else { Color32::from_rgb(255, 200, 60) };
        painter.rect_filled(bar.with_max_x(bar.min.x + bar.width() * full), 2.0, c);
        y += 16.0;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crosshair_picks_the_bot_in_front() {
        let data = crate::level::MapData::synthetic(battle_scene::test_arena());
        let f = crate::game::MatchFactory::new(&data, Default::default(), Default::default(), false, 120);
        let (mut m, mut b) = f.build().unwrap();
        for _ in 0..(4 * 120) {
            m.step(&mut b);
        }
        // From the arena centre looking at cp2 (20, 8): a rebel there.
        let eye = Vec3::new(0.0, 1.8, 0.0);
        let dir = (Vec3::new(20.0, 1.2, 8.0) - eye).normalize();
        let id = bot_under_crosshair(&m, eye, dir).expect("a bot");
        assert_eq!(m.soldier(id).unwrap().team, battle_sim::TeamId::TWO);
        let d = b.debug(id).unwrap();
        assert!(panel_lines(&m, id, &d)[0].contains("normal"));
    }
}
