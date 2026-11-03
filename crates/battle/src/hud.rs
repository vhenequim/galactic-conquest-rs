//! The HUD, drawn with egui: a crosshair whose gap is the true cone of
//! fire, hit markers (body, head, kill), damage direction indicators,
//! health, ammo and reload, and the F3 debug overlay for tuning.

use bevy::prelude::*;
use bevy_egui::EguiContexts;
use bevy_egui::egui::{self, Align2, Color32, FontId, Pos2, Stroke};

use crate::TuningRes;
use crate::audio::{Sound, SoundKind};
use crate::camera::world_fov;
use crate::combat::{Damaged, Health, Interp};
use crate::hitbox::Zone;
use crate::player::{DebugOverlay, Gun, InputMode, Mover, Player, PlayerAim, PlayerStatus, Respawn};
use crate::tuning::Tuning;

/// What a hit marker shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum HitKind {
    Body,
    Head,
    Kill,
}

/// HUD state that outlives a frame.
#[derive(Resource, Debug, Clone, Default)]
pub struct HudState {
    /// The latest hit marker and its age in seconds.
    pub marker: Option<(HitKind, f32)>,
    /// Where damage came from, and its age.
    pub indicators: Vec<(Vec3, f32)>,
    pub hurt: f32,
    pub hits: u32,
    pub kills: u32,
    /// Smoothed frame time, seconds.
    pub frame_time: f32,
}

/// The tuning file's state, shown on the HUD.
#[derive(Resource, Debug, Clone, Default)]
pub struct TuningStatus {
    /// An error stays until fixed; a notice fades.
    pub error: Option<String>,
    pub notice: Option<(String, f32)>,
}

/// Turns damage into hit markers, indicators and their sounds.
pub fn hud_events(
    time: Res<Time>,
    tuning: Res<TuningRes>,
    mut hud: ResMut<HudState>,
    mut damaged: MessageReader<Damaged>,
    mut sounds: MessageWriter<Sound>,
    mut status: ResMut<TuningStatus>,
    player: Query<Entity, With<Player>>,
) {
    let dt = time.delta_secs();
    let t = &tuning.0.hud;
    hud.frame_time = if hud.frame_time == 0.0 { dt } else { hud.frame_time + (dt - hud.frame_time) * 0.05 };
    if let Some((_, age)) = &mut hud.marker {
        *age += dt;
    }
    if hud.marker.is_some_and(|(_, a)| a > t.hit_marker_time) {
        hud.marker = None;
    }
    for (_, age) in &mut hud.indicators {
        *age += dt;
    }
    let keep = t.damage_indicator_time;
    hud.indicators.retain(|(_, a)| *a < keep);
    hud.hurt = (hud.hurt - dt * 1.5).max(0.0);
    if let Some((_, age)) = &mut status.notice {
        *age += dt;
        if *age > 2.5 {
            status.notice = None;
        }
    }
    let Ok(me) = player.single() else { return };
    let mut best: Option<HitKind> = None;
    for d in damaged.read() {
        if d.shooter == Some(me) && d.target != me {
            let kind = if d.killed {
                HitKind::Kill
            } else if d.zone == Zone::Head {
                HitKind::Head
            } else {
                HitKind::Body
            };
            best = best.max(Some(kind));
            debug!(
                "t {:.3}: hit {:?} for {:.0}{}",
                time.elapsed_secs(),
                d.zone,
                d.amount,
                if d.killed { ", killed" } else { "" }
            );
            hud.hits += 1;
            hud.kills += u32::from(d.killed);
        }
        if d.target == me {
            info!("t {:.3}: player hit for {:.0} from {:.1}", time.elapsed_secs(), d.amount, d.from);
            hud.indicators.push((d.from, 0.0));
            hud.hurt = (hud.hurt + d.amount / 150.0).min(1.0);
            sounds.write(Sound::new(SoundKind::Hurt));
        }
    }
    if let Some(kind) = best {
        hud.marker = Some((kind, 0.0));
        sounds.write(Sound::new(match kind {
            HitKind::Body => SoundKind::HitTick,
            HitKind::Head => SoundKind::Headshot,
            HitKind::Kill => SoundKind::Kill,
        }));
    }
}

/// Pixels from the screen centre of a cone half-angle in degrees.
pub fn spread_pixels(spread_deg: f32, fov_vertical: f32, screen_height: f32) -> f32 {
    spread_deg.to_radians().tan() / (fov_vertical * 0.5).tan() * screen_height * 0.5
}

/// Clockwise angle (radians) from the view's forward to `from`, seen from
/// above; yaw in degrees (Bevy convention).
pub fn indicator_angle(view_yaw_deg: f32, me: Vec3, from: Vec3) -> f32 {
    let (s, c) = view_yaw_deg.to_radians().sin_cos();
    let forward = Vec3::new(-s, 0.0, -c);
    let right = Vec3::new(c, 0.0, -s);
    let d = from - me;
    d.dot(right).atan2(d.dot(forward))
}

fn fade(c: Color32, a: f32) -> Color32 {
    let a = a.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (c.a() as f32 * a) as u8)
}

/// Draws the HUD.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn draw_hud(
    mut contexts: EguiContexts,
    tuning: Res<TuningRes>,
    hud: Res<HudState>,
    status: Res<PlayerStatus>,
    tuning_status: Res<TuningStatus>,
    overlay: Res<DebugOverlay>,
    mode: Res<InputMode>,
    fixed: Res<Time<Fixed>>,
    cursor: Query<&bevy::window::CursorOptions, With<bevy::window::PrimaryWindow>>,
    player: Query<(&Gun, &Mover, &PlayerAim, &Health, &Interp, Option<&Respawn>), With<Player>>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let Ok((gun, mover, aim, health, interp, respawn)) = player.single() else { return Ok(()) };
    let t: &Tuning = &tuning.0;
    let screen = ctx.viewport_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("hud")));
    let c = screen.center();
    let g = &gun.0;
    let m = &mover.0;
    let white = Color32::from_rgb(240, 240, 235);
    let shadow = Color32::from_rgba_unmultiplied(0, 0, 0, 150);

    // Crosshair: four lines at the cone's edge, fading out while aiming
    // (the rifle's sight takes over) and dimmed while the rifle is lowered.
    let fov = world_fov(t, g.ads);
    let gap = spread_pixels(status.spread, fov, screen.height()).max(t.hud.crosshair_min_gap);
    let lowered = m.sprinting || m.is_mantling() || g.reload.is_some();
    let alpha = (1.0 - g.ads * 1.6).clamp(0.0, 1.0) * if lowered { 0.35 } else { 1.0 };
    if alpha > 0.0 && respawn.is_none() {
        let len = t.hud.crosshair_length;
        for d in [egui::vec2(1.0, 0.0), egui::vec2(-1.0, 0.0), egui::vec2(0.0, 1.0), egui::vec2(0.0, -1.0)] {
            let a = c + d * gap;
            let b = c + d * (gap + len);
            painter.line_segment([a, b], Stroke::new(3.5, fade(shadow, alpha)));
            painter.line_segment([a, b], Stroke::new(1.6, fade(white, alpha)));
        }
        painter.circle_filled(c, 1.3, fade(white, alpha));
    }
    if g.ads > 0.6 && respawn.is_none() {
        let a = ((g.ads - 0.6) / 0.4).clamp(0.0, 1.0);
        painter.circle_filled(c, 2.6, fade(shadow, a));
        painter.circle_filled(c, 1.8, fade(Color32::from_rgb(255, 60, 40), a));
    }

    // Hit marker.
    if let Some((kind, age)) = hud.marker {
        let life = (1.0 - age / t.hud.hit_marker_time.max(1e-3)).clamp(0.0, 1.0);
        let (color, inner, outer, width) = match kind {
            HitKind::Body => (white, 7.0, 15.0, 2.0),
            HitKind::Head => (Color32::from_rgb(255, 210, 60), 7.0, 18.0, 2.6),
            HitKind::Kill => (Color32::from_rgb(255, 50, 40), 8.0, 22.0, 3.2),
        };
        let grow = 1.0 + 0.25 * (1.0 - life);
        for (sx, sy) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
            let d = egui::vec2(sx, sy).normalized();
            let a = c + d * inner * grow;
            let b = c + d * outer * grow;
            painter.line_segment([a, b], Stroke::new(width + 2.0, fade(shadow, life)));
            painter.line_segment([a, b], Stroke::new(width, fade(color, life)));
        }
    }

    // Damage direction: an arc around the centre pointing at the source.
    let me = interp.curr;
    for (from, age) in &hud.indicators {
        let life = (1.0 - age / t.hud.damage_indicator_time.max(1e-3)).clamp(0.0, 1.0);
        let theta = indicator_angle(aim.aim.view_yaw(), me, *from);
        let r = 120.0;
        let points: Vec<Pos2> = (0..=12)
            .map(|i| {
                let a = theta + (i as f32 / 12.0 - 0.5) * 0.7;
                c + egui::vec2(a.sin(), -a.cos()) * r
            })
            .collect();
        painter.add(egui::Shape::line(points.clone(), Stroke::new(9.0, fade(shadow, life))));
        painter.add(egui::Shape::line(points, Stroke::new(6.0, fade(Color32::from_rgb(230, 40, 30), life))));
    }
    if hud.hurt > 0.0 {
        let a = (hud.hurt * 90.0) as u8;
        let edge = 60.0;
        let red = Color32::from_rgba_unmultiplied(180, 0, 0, a);
        for rect in [
            egui::Rect::from_min_max(screen.min, Pos2::new(screen.max.x, screen.min.y + edge)),
            egui::Rect::from_min_max(Pos2::new(screen.min.x, screen.max.y - edge), screen.max),
            egui::Rect::from_min_max(screen.min, Pos2::new(screen.min.x + edge, screen.max.y)),
            egui::Rect::from_min_max(Pos2::new(screen.max.x - edge, screen.min.y), screen.max),
        ] {
            painter.rect_filled(rect, 0.0, red);
        }
    }

    // Health, bottom left.
    let frac = (health.current / health.max).clamp(0.0, 1.0);
    let bar = egui::Rect::from_min_size(Pos2::new(screen.min.x + 30.0, screen.max.y - 48.0), egui::vec2(240.0, 14.0));
    painter.rect_filled(bar.expand(2.0), 3.0, shadow);
    let hp_color = if frac > 0.35 { Color32::from_rgb(225, 225, 215) } else { Color32::from_rgb(230, 60, 45) };
    painter.rect_filled(
        egui::Rect::from_min_size(bar.min, egui::vec2(bar.width() * frac, bar.height())),
        2.0,
        hp_color,
    );
    text(
        &painter,
        Pos2::new(bar.min.x, bar.min.y - 6.0),
        Align2::LEFT_BOTTOM,
        &format!("{:.0}", health.current.max(0.0)),
        26.0,
        white,
    );

    // Ammo, bottom right.
    let right = Pos2::new(screen.max.x - 30.0, screen.max.y - 34.0);
    let clip_color = if g.clip == 0 {
        Color32::from_rgb(230, 60, 45)
    } else if g.clip * 5 <= t.weapon.clip {
        Color32::from_rgb(255, 200, 70)
    } else {
        white
    };
    let rect =
        text(&painter, Pos2::new(right.x - 70.0, right.y), Align2::RIGHT_BOTTOM, &g.clip.to_string(), 44.0, clip_color);
    text(&painter, Pos2::new(right.x, right.y - 6.0), Align2::RIGHT_BOTTOM, &format!("/ {}", g.reserve), 22.0, white);
    text(&painter, Pos2::new(right.x, rect.min.y - 4.0), Align2::RIGHT_BOTTOM, &t.weapon.name, 15.0, fade(white, 0.8));
    if let Some(r) = g.reload {
        let w = 140.0;
        let bar = egui::Rect::from_min_size(Pos2::new(c.x - w * 0.5, c.y + 46.0), egui::vec2(w, 5.0));
        painter.rect_filled(bar.expand(1.5), 2.0, shadow);
        painter.rect_filled(egui::Rect::from_min_size(bar.min, egui::vec2(w * r.progress(), 5.0)), 1.0, white);
        text(&painter, Pos2::new(c.x, bar.max.y + 4.0), Align2::CENTER_TOP, "RELOADING", 13.0, white);
    } else if g.clip == 0 && g.reserve == 0 {
        text(&painter, Pos2::new(c.x, c.y + 46.0), Align2::CENTER_TOP, "NO AMMO", 14.0, clip_color);
    }
    if let Some(r) = respawn {
        text(&painter, c, Align2::CENTER_CENTER, &format!("respawn in {:.1}", r.0.max(0.0)), 28.0, white);
    }

    // Tuning file state, top centre.
    if let Some(e) = &tuning_status.error {
        text(
            &painter,
            Pos2::new(c.x, screen.min.y + 12.0),
            Align2::CENTER_TOP,
            &format!("tuning: {e}"),
            15.0,
            Color32::from_rgb(255, 90, 70),
        );
    } else if let Some((n, age)) = &tuning_status.notice {
        let a = (2.5 - age).clamp(0.0, 1.0);
        text(&painter, Pos2::new(c.x, screen.min.y + 12.0), Align2::CENTER_TOP, n, 15.0, fade(white, a));
    }
    if !mode.scripted && cursor.single().is_ok_and(|cur| cur.grab_mode == bevy::window::CursorGrabMode::None) {
        text(
            &painter,
            Pos2::new(c.x, c.y - 80.0),
            Align2::CENTER_CENTER,
            "click to play  (Esc frees the mouse, F3 tuning overlay)",
            18.0,
            white,
        );
    }

    if overlay.0 {
        let fps = if hud.frame_time > 0.0 { 1.0 / hud.frame_time } else { 0.0 };
        let reload = g.reload.map_or("-".to_string(), |r| {
            format!("{:.2}/{:.2}{}", r.elapsed, r.duration, if r.empty { " empty" } else { "" })
        });
        let lines = [
            format!("fps {fps:5.0}   sim {:.0} Hz", 1.0 / fixed.timestep().as_secs_f32()),
            format!("state  {:<7} speed {:5.2} m/s  vy {:+5.2}", status.state, status.speed, status.vertical_speed),
            format!("feet   {:7.2} {:6.2} {:7.2}  eye {:.2}", m.feet.x, m.feet.y, m.feet.z, m.eye),
            format!("ground {}  air {:.2}s  slide cd {:.2}", m.grounded, m.air_time, m.slide_cooldown),
            format!(
                "spread {:5.2} deg  bloom {:4.2}  ads {:4.2}  fov {:4.1}",
                status.spread, status.bloom, g.ads, status.fov_deg
            ),
            format!(
                "recoil pitch {:+5.2} yaw {:+5.2}  shot #{}",
                status.recoil.y, status.recoil.x, status.pattern_index
            ),
            format!("ammo   {}/{}  reload {}  since shot {:.2}", g.clip, g.reserve, reload, g.since_shot.min(99.0)),
            format!("view   yaw {:6.1} pitch {:+5.1}", aim.aim.view_yaw(), aim.aim.view_pitch()),
            format!("hits {}  kills {}", hud.hits, hud.kills),
        ];
        let body = lines.join("\n");
        let pos = Pos2::new(screen.min.x + 12.0, screen.min.y + 12.0);
        let galley = painter.layout_no_wrap(body, FontId::monospace(13.0), white);
        let rect = egui::Rect::from_min_size(pos, galley.size()).expand(6.0);
        painter.rect_filled(rect, 4.0, Color32::from_rgba_unmultiplied(0, 0, 0, 170));
        painter.galley(pos, galley, white);
    }
    Ok(())
}

/// Text with a drop shadow; returns its rectangle.
fn text(painter: &egui::Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) -> egui::Rect {
    let font = FontId::proportional(size);
    painter.text(
        pos + egui::vec2(1.5, 1.5),
        align,
        s,
        font.clone(),
        Color32::from_rgba_unmultiplied(0, 0, 0, color.a() / 2 + 40),
    );
    painter.text(pos, align, s, font, color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crosshair_gap_is_the_cone_on_screen() {
        // A cone as wide as half the vertical field of view reaches the top edge.
        let fov = 60f32.to_radians();
        assert!((spread_pixels(30.0, fov, 1000.0) - 500.0).abs() < 1e-3);
        assert!(spread_pixels(1.0, fov, 1000.0) > spread_pixels(0.5, fov, 1000.0));
    }

    #[test]
    fn indicator_points_at_the_source() {
        let me = Vec3::ZERO;
        // Yaw 0 looks along -Z: a shooter at +X is to the right.
        assert!((indicator_angle(0.0, me, Vec3::X) - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!(indicator_angle(0.0, me, Vec3::NEG_Z).abs() < 1e-5);
        assert!((indicator_angle(90.0, me, Vec3::NEG_X)).abs() < 1e-5, "turned left, -X is ahead");
    }
}
