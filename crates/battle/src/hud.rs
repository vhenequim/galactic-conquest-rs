//! The soldier's HUD, drawn with egui: a crosshair whose gap is the true
//! cone of fire (red over an enemy, blue over a friend, with the name
//! after a short look), hit markers (body, head, kill), damage direction
//! indicators, a soft red vignette when hurt, health, ammo and reload,
//! and the F3 debug overlay for tuning. The Conquest HUD (tickets, posts, the kill feed, the screens)
//! is [`crate::screens`], the minimap [`crate::minimap`].

use battle_sim::events::MatchEvent;
use battle_sim::weapon::WeaponInput;
use bevy::prelude::*;
use bevy_egui::EguiContexts;
use bevy_egui::egui::{self, Align2, Color32, FontId, Pos2, Stroke};

use crate::TuningRes;
use crate::audio::{Sound, SoundKind};
use crate::camera::{CameraView, world_fov};
use crate::game::{ForcedEnd, MatchRes, MatchRestarted, SimEvent};
use crate::hitbox::Zone;
use crate::player::{DebugOverlay, InputMode, PlayerStatus, menu_open};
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
    /// The soldier under the crosshair (nothing in the way), and for how long.
    pub aim_target: Option<(battle_sim::SoldierId, f32)>,
}

/// Seconds the crosshair rests on a soldier before its name shows.
pub const TARGET_NAME_DWELL: f32 = 0.25;

/// The living soldier the player's view ray hits first, if the world does
/// not stop the ray before it (hitbox capsules, 300 m).
pub fn aim_target(m: &battle_sim::Match) -> Option<battle_sim::SoldierId> {
    use battle_sim::collide::CollisionWorld;
    let me = m.soldier(m.human()?)?;
    if !me.is_alive() {
        return None;
    }
    let (eye, dir) = (me.eye(), me.view_dir());
    let reach = m.world().ray(eye, dir, 300.0).map_or(300.0, |h| h.distance);
    m.soldiers()
        .iter()
        .filter(|s| s.is_alive() && s.id != me.id)
        .filter_map(|s| s.hitboxes.iter().filter_map(|h| h.ray(eye, dir, reach)).reduce(f32::min).map(|d| (s.id, d)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

/// The tuning file's state, shown on the HUD.
#[derive(Resource, Debug, Clone, Default)]
pub struct TuningStatus {
    /// An error stays until fixed; a notice fades.
    pub error: Option<String>,
    pub notice: Option<(String, f32)>,
}

/// Turns the match's damage into hit markers, indicators and their sounds.
#[allow(clippy::too_many_arguments)]
pub fn hud_events(
    time: Res<Time>,
    tuning: Res<TuningRes>,
    game: Res<MatchRes>,
    mut hud: ResMut<HudState>,
    mut events: MessageReader<SimEvent>,
    mut restarted: MessageReader<MatchRestarted>,
    mut sounds: MessageWriter<Sound>,
    mut status: ResMut<TuningStatus>,
) {
    if restarted.read().count() > 0 {
        *hud = HudState { frame_time: hud.frame_time, ..default() };
    }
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
    let target = aim_target(&game.0);
    hud.aim_target = match (target, hud.aim_target) {
        (Some(t), Some((was, held))) if t == was => Some((t, held + dt)),
        (Some(t), _) => Some((t, 0.0)),
        (None, _) => None,
    };
    if let Some((_, age)) = &mut status.notice {
        *age += dt;
        if *age > 2.5 {
            status.notice = None;
        }
    }
    let Some(me) = game.0.human() else {
        events.clear();
        return;
    };
    let mut best: Option<HitKind> = None;
    for SimEvent(e) in events.read() {
        let MatchEvent::Damaged { target, shooter, amount, zone, from, killed, .. } = e else { continue };
        if *shooter == me && *target != me {
            let kind = if *killed {
                HitKind::Kill
            } else if *zone == Zone::Head {
                HitKind::Head
            } else {
                HitKind::Body
            };
            best = best.max(Some(kind));
            debug!(
                "t {:.3}: hit {:?} for {:.0}{}",
                time.elapsed_secs(),
                zone,
                amount,
                if *killed { ", killed" } else { "" }
            );
            hud.hits += 1;
            hud.kills += u32::from(*killed);
        }
        if *target == me {
            info!("t {:.3}: player hit for {:.0} from {:.1}", time.elapsed_secs(), amount, from);
            hud.indicators.push((*from, 0.0));
            hud.hurt = (hud.hurt + amount / 150.0).min(1.0);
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

/// The human's numbers for the HUD and the debug overlay, every frame.
pub fn human_status(game: Res<MatchRes>, tuning: Res<TuningRes>, mut status: ResMut<PlayerStatus>) {
    let m = &game.0;
    let Some(s) = m.human().and_then(|me| m.soldier(me)) else { return };
    let class = &m.classes()[s.class];
    let mv = &s.mover;
    let input = WeaponInput {
        trigger: s.input.fire,
        ads: s.input.ads,
        reload: false,
        sprinting: mv.sprinting,
        blocked: mv.is_mantling(),
        speed_frac: mv.speed() / class.movement.run_speed.max(0.1),
        airborne: !mv.grounded,
        crouched: mv.crouched,
    };
    *status = PlayerStatus {
        spread: s.gun.spread(&input, &class.weapon),
        speed: mv.speed(),
        vertical_speed: mv.velocity.y,
        state: mv.label(),
        recoil: s.aim.recoil,
        pattern_index: s.gun.pattern_index,
        bloom: s.gun.bloom_now(&class.weapon.spread),
        fov_deg: world_fov(&tuning.0, s.gun.ads).to_degrees(),
    };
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

/// Draws the soldier's HUD (and the tuning overlay and status lines,
/// which also show while spectating).
#[allow(clippy::too_many_arguments)]
pub fn draw_hud(
    mut contexts: EguiContexts,
    tuning: Res<TuningRes>,
    hud: Res<HudState>,
    status: Res<PlayerStatus>,
    tuning_status: Res<TuningStatus>,
    overlay: Res<DebugOverlay>,
    mode: Res<InputMode>,
    fixed: Res<Time<Fixed>>,
    game: Res<MatchRes>,
    view: Res<CameraView>,
    forced: Res<ForcedEnd>,
    suppression: Res<crate::feedback::Suppression>,
    cursor: Query<&bevy::window::CursorOptions, With<bevy::window::PrimaryWindow>>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let t: &Tuning = &tuning.0;
    let screen = ctx.viewport_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("hud")));
    let c = screen.center();
    let white = Color32::from_rgb(240, 240, 235);
    let shadow = Color32::from_rgba_unmultiplied(0, 0, 0, 150);
    let mt = &game.0;

    // Tuning file state, top centre (under the Conquest bar).
    if let Some(e) = &tuning_status.error {
        text(
            &painter,
            Pos2::new(c.x, screen.min.y + 84.0),
            Align2::CENTER_TOP,
            e,
            15.0,
            Color32::from_rgb(255, 90, 70),
        );
    } else if let Some((n, age)) = &tuning_status.notice {
        let a = (2.5 - age).clamp(0.0, 1.0);
        text(&painter, Pos2::new(c.x, screen.min.y + 84.0), Align2::CENTER_TOP, n, 15.0, fade(white, a));
    }
    let menu = menu_open(mt, &forced);
    if !mode.scripted && !menu && cursor.single().is_ok_and(|cur| cur.grab_mode == bevy::window::CursorGrabMode::None) {
        text(
            &painter,
            Pos2::new(c.x, c.y - 80.0),
            Align2::CENTER_CENTER,
            "click to play  (Esc frees the mouse, F3 tuning overlay, F4 AI debug, Tab scores)",
            18.0,
            white,
        );
    }
    let fps = if hud.frame_time > 0.0 { 1.0 / hud.frame_time } else { 0.0 };
    let soldier = mt.human().and_then(|me| mt.soldier(me)).filter(|_| view.is_human(mt));
    let Some(soldier) = soldier.filter(|_| !menu) else {
        if overlay.0 {
            let who = view.eyes.and_then(|id| mt.soldier(id)).map_or_else(|| "free camera".into(), |s| s.name.clone());
            let lines = [
                format!("fps {fps:5.0}   sim {:.0} Hz   t {:.1} s", 1.0 / fixed.timestep().as_secs_f32(), mt.time()),
                format!("viewing {who}   alive {}", mt.soldiers().iter().filter(|s| s.is_alive()).count()),
            ];
            overlay_box(&painter, Pos2::new(screen.min.x + 12.0, screen.min.y + 12.0), &lines.join("\n"), white);
        }
        return Ok(());
    };
    let g = &soldier.gun;
    let m = &soldier.mover;
    let aim = &soldier.aim;
    let class = &mt.classes()[soldier.class];
    let dead = !soldier.is_alive();

    // Crosshair: four lines at the cone's edge, fading out while aiming
    // (the rifle's sight takes over) and dimmed while the rifle is lowered.
    let fov = world_fov(t, g.ads);
    let gap = spread_pixels(status.spread, fov, screen.height()).max(t.hud.crosshair_min_gap);
    let lowered = m.sprinting || m.is_mantling() || g.reload.is_some();
    let alpha = (1.0 - g.ads * 1.6).clamp(0.0, 1.0) * if lowered { 0.35 } else { 1.0 };
    // Over a soldier: red for an enemy, blue for a friend (friendly fire is off).
    let under = hud.aim_target.and_then(|(id, held)| mt.soldier(id).map(|s| (s, held)));
    let cross = match under {
        Some((s, _)) if s.team == soldier.team => Color32::from_rgb(90, 160, 255),
        Some(_) => Color32::from_rgb(255, 70, 55),
        None => white,
    };
    if alpha > 0.0 && !dead {
        let len = t.hud.crosshair_length;
        for d in [egui::vec2(1.0, 0.0), egui::vec2(-1.0, 0.0), egui::vec2(0.0, 1.0), egui::vec2(0.0, -1.0)] {
            let a = c + d * gap;
            let b = c + d * (gap + len);
            painter.line_segment([a, b], Stroke::new(3.5, fade(shadow, alpha)));
            painter.line_segment([a, b], Stroke::new(1.6, fade(cross, alpha)));
        }
        painter.circle_filled(c, 1.3, fade(cross, alpha));
    }
    if let Some((s, held)) = under
        && held >= TARGET_NAME_DWELL
        && !dead
    {
        text(&painter, c + egui::vec2(0.0, 34.0), Align2::CENTER_TOP, &s.name, 14.0, cross);
    }
    if g.ads > 0.6 && !dead {
        let a = ((g.ads - 0.6) / 0.4).clamp(0.0, 1.0);
        painter.circle_filled(c, 2.6, fade(shadow, a));
        painter.circle_filled(c, 1.8, fade(Color32::from_rgb(255, 60, 40), a));
        // Aimed, the cone still shows once it opens past the sight's own
        // (moving, jumping, bloom): a faint ring at its edge.
        let ring = spread_pixels(status.spread, fov, screen.height());
        let rest = spread_pixels(class.weapon.spread.ads_base, fov, screen.height());
        let show = ((ring - rest - 3.0) / 6.0).clamp(0.0, 1.0) * a * if lowered { 0.35 } else { 1.0 };
        if show > 0.0 {
            painter.circle_stroke(c, ring, Stroke::new(2.6, fade(shadow, 0.5 * show)));
            painter.circle_stroke(c, ring, Stroke::new(1.1, fade(cross, 0.6 * show)));
        }
    }

    // Hit marker.
    if let Some((kind, age)) = hud.marker {
        let life = (1.0 - age / t.hud.hit_marker_time.max(1e-3)).clamp(0.0, 1.0);
        let (color, inner, outer, width) = match kind {
            // Corner ticks that leave the middle clear: the target's flinch
            // shows through.
            HitKind::Body => (white, 11.0, 17.0, 2.0),
            HitKind::Head => (Color32::from_rgb(255, 210, 60), 11.0, 20.0, 2.6),
            HitKind::Kill => (Color32::from_rgb(255, 50, 40), 11.0, 23.0, 3.2),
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
    let me = m.feet;
    for (from, age) in &hud.indicators {
        let life = (1.0 - age / t.hud.damage_indicator_time.max(1e-3)).clamp(0.0, 1.0);
        let theta = indicator_angle(aim.view_yaw(), me, *from);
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
    // Suppression darkens the edges (no hidden spread: the view's sway is real).
    let sup = suppression.level * t.feedback.suppression_vignette;
    if sup > 0.0 && !dead {
        painter.add(vignette(screen, Color32::from_rgba_unmultiplied(0, 0, 0, (sup * 255.0) as u8)));
    }
    if hud.hurt > 0.0 {
        painter.add(vignette(screen, Color32::from_rgba_unmultiplied(200, 0, 0, (hud.hurt * 110.0) as u8)));
    }

    // Health, bottom left.
    let frac = (soldier.health / soldier.max_health.max(1.0)).clamp(0.0, 1.0);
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
        &format!("{:.0}", soldier.health.max(0.0)),
        26.0,
        white,
    );

    // Ammo, bottom right.
    let right = Pos2::new(screen.max.x - 30.0, screen.max.y - 34.0);
    let clip_color = if g.clip == 0 {
        Color32::from_rgb(230, 60, 45)
    } else if g.clip * 5 <= class.weapon.clip {
        Color32::from_rgb(255, 200, 70)
    } else {
        white
    };
    let rect =
        text(&painter, Pos2::new(right.x - 70.0, right.y), Align2::RIGHT_BOTTOM, &g.clip.to_string(), 44.0, clip_color);
    text(&painter, Pos2::new(right.x, right.y - 6.0), Align2::RIGHT_BOTTOM, &format!("/ {}", g.reserve), 22.0, white);
    text(
        &painter,
        Pos2::new(right.x, rect.min.y - 4.0),
        Align2::RIGHT_BOTTOM,
        &class.weapon.name,
        15.0,
        fade(white, 0.8),
    );
    if let Some(r) = g.reload {
        let w = 140.0;
        let bar = egui::Rect::from_min_size(Pos2::new(c.x - w * 0.5, c.y + 46.0), egui::vec2(w, 5.0));
        painter.rect_filled(bar.expand(1.5), 2.0, shadow);
        painter.rect_filled(egui::Rect::from_min_size(bar.min, egui::vec2(w * r.progress(), 5.0)), 1.0, white);
        text(&painter, Pos2::new(c.x, bar.max.y + 4.0), Align2::CENTER_TOP, "RELOADING", 13.0, white);
    } else if g.clip == 0 && g.reserve == 0 {
        text(&painter, Pos2::new(c.x, c.y + 46.0), Align2::CENTER_TOP, "NO AMMO", 14.0, clip_color);
    }

    if overlay.0 {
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
            format!("view   yaw {:6.1} pitch {:+5.1}", aim.view_yaw(), aim.view_pitch()),
            format!(
                "hits {}  kills {}  t {:.1} s  alive {}",
                hud.hits,
                hud.kills,
                mt.time(),
                mt.soldiers().iter().filter(|s| s.is_alive()).count()
            ),
        ];
        overlay_box(&painter, Pos2::new(screen.min.x + 12.0, screen.min.y + 12.0), &lines.join("\n"), white);
    }
    Ok(())
}

/// Monospace lines on a dark box.
/// A soft vignette: `color` at the screen's edge fading to nothing a
/// quarter of the way in (one mesh, so the corners do not darken twice).
pub fn vignette(screen: egui::Rect, color: Color32) -> egui::Shape {
    let inner = screen.shrink2(screen.size() * 0.25);
    let clear = Color32::TRANSPARENT;
    let outer = [screen.left_top(), screen.right_top(), screen.right_bottom(), screen.left_bottom()];
    let inside = [inner.left_top(), inner.right_top(), inner.right_bottom(), inner.left_bottom()];
    let mut mesh = egui::Mesh::default();
    for k in 0..4 {
        mesh.colored_vertex(outer[k], color);
        mesh.colored_vertex(inside[k], clear);
    }
    for k in 0..4u32 {
        let (o0, i0, o1, i1) = (2 * k, 2 * k + 1, (2 * k + 2) % 8, (2 * k + 3) % 8);
        mesh.add_triangle(o0, o1, i1);
        mesh.add_triangle(o0, i1, i0);
    }
    egui::Shape::mesh(mesh)
}

fn overlay_box(painter: &egui::Painter, pos: Pos2, body: &str, color: Color32) {
    let galley = painter.layout_no_wrap(body.to_string(), FontId::monospace(13.0), color);
    let rect = egui::Rect::from_min_size(pos, galley.size()).expand(6.0);
    painter.rect_filled(rect, 4.0, Color32::from_rgba_unmultiplied(0, 0, 0, 170));
    painter.galley(pos, galley, color);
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
