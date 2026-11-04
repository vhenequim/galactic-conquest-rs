//! The Conquest HUD and the match's screens, drawn with egui:
//!
//! * the top bar: both teams' tickets with a bleed arrow, a pip per post
//!   (owner colour, charge ring, flashing when contested) and the defeat
//!   timer's banner;
//! * the kill feed (five lines for five seconds: `killer [E-11] victim`,
//!   headshots, captures and neutralisations);
//! * friendly markers: a chevron over every friend within 40 m and the
//!   name of those within 25 m the camera sees;
//! * the spawn screen at the start and after death: the large map, owned
//!   posts to click (or keys 1 to 6), the countdown, Enter or Space;
//! * the end screen: the winner and why, both teams' ticket curves, the
//!   scoreboard; Enter plays again, Esc quits. Tab shows the scoreboard
//!   during the match.

use battle_scene::VolumeShape;
use battle_sim::events::{EndReason, MatchEvent};
use battle_sim::hitbox::Zone;
use battle_sim::soldier::Life;
use battle_sim::{Match, PostId, SoldierId, TeamId};
use bevy::prelude::*;
use bevy_egui::egui::{self, Align2, Color32, FontId, Pos2, Stroke};
use bevy_egui::{EguiContexts, EguiTextureHandle};

use crate::camera::{CameraView, WorldCamera};
use crate::game::{ForcedEnd, GameCommand, GameCommands, MatchRes, MatchRestarted, SimEvent, TicketCurve, team_name};
use crate::minimap::{self, MapAssets, MapPainter, TeamSight, chevron, post_icon, side_color};
use crate::player::{DebugOverlay, InputMode, ShowScores, menu_open};
use crate::posts::{side_of, viewer_team};

/// Lines the kill feed keeps, and their life in seconds.
pub const FEED_LINES: usize = 5;
pub const FEED_TIME: f32 = 5.0;

/// One line of the kill feed: coloured pieces of text.
#[derive(Debug, Clone, PartialEq)]
pub struct FeedLine {
    pub parts: Vec<(String, Color32)>,
    pub age: f32,
}

/// The kill feed.
#[derive(Resource, Debug, Clone, Default)]
pub struct KillFeed {
    pub lines: Vec<FeedLine>,
}

impl KillFeed {
    pub fn push(&mut self, parts: Vec<(String, Color32)>) {
        self.lines.push(FeedLine { parts, age: 0.0 });
        if self.lines.len() > FEED_LINES {
            self.lines.remove(0);
        }
    }

    pub fn age(&mut self, dt: f32) {
        for l in &mut self.lines {
            l.age += dt;
        }
        self.lines.retain(|l| l.age < FEED_TIME);
    }
}

const WHITE: Color32 = Color32::from_rgb(240, 240, 235);
const HEADSHOT: Color32 = Color32::from_rgb(255, 210, 60);

/// The short name of a soldier's rifle (`E-11`).
pub fn weapon_short(m: &Match, id: SoldierId) -> String {
    let name = m.soldier(id).map_or("", |s| m.classes()[s.class].weapon.name.as_str());
    name.split_whitespace().next().unwrap_or("rifle").to_string()
}

/// The kill feed's line for an event, if it makes one.
pub fn feed_line(m: &Match, e: &MatchEvent) -> Option<Vec<(String, Color32)>> {
    let viewer = viewer_team(m);
    let who = |id: SoldierId| {
        let s = m.soldier(id)?;
        Some((s.name.clone(), side_color(side_of(Some(s.team), viewer))))
    };
    let team = |t: TeamId| (team_name(m, t), side_color(side_of(Some(t), viewer)));
    let post = |p: PostId| m.scene().command_posts.get(p.index()).map_or_else(|| "a post".into(), |c| c.name.clone());
    match e {
        MatchEvent::Killed { victim, killer, zone, .. } => {
            let victim = who(*victim)?;
            let mut parts = Vec::new();
            match killer.and_then(|k| Some((k, who(k)?))) {
                Some((k, killer)) => {
                    parts.push(killer);
                    parts.push((format!(" [{}] ", weapon_short(m, k)), WHITE));
                    parts.push(victim);
                }
                None => {
                    parts.push(victim);
                    parts.push((" died".into(), WHITE));
                }
            }
            if *zone == Some(Zone::Head) {
                parts.push(("  HEADSHOT".into(), HEADSHOT));
            }
            Some(parts)
        }
        MatchEvent::PostCaptured { post: p, team: t, .. } => {
            Some(vec![team(*t), (format!(" captured {}", post(*p)), WHITE)])
        }
        MatchEvent::PostNeutralized { post: p, from, .. } => {
            Some(vec![(format!("{} neutralised by ", post(*p)), WHITE), team(from.other())])
        }
        _ => None,
    }
}

/// Adds the match's kills and post changes to the feed and ages it.
pub fn update_feed(
    time: Res<Time>,
    game: Res<MatchRes>,
    mut events: MessageReader<SimEvent>,
    mut restarted: MessageReader<MatchRestarted>,
    mut feed: ResMut<KillFeed>,
) {
    if restarted.read().count() > 0 {
        *feed = KillFeed::default();
    }
    feed.age(time.delta_secs());
    for SimEvent(e) in events.read() {
        if let Some(parts) = feed_line(&game.0, e) {
            feed.push(parts);
        }
    }
}

/// Text with a drop shadow; returns its rectangle.
pub fn text(painter: &egui::Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) -> egui::Rect {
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

/// Coloured pieces of text in a row ending at `right` (vertical centre `y`).
fn text_row(painter: &egui::Painter, right: f32, y: f32, parts: &[(String, Color32)], size: f32, alpha: f32) {
    let galleys: Vec<_> = parts
        .iter()
        .map(|(s, c)| {
            let c = Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (255.0 * alpha) as u8);
            painter.layout_no_wrap(s.clone(), FontId::proportional(size), c)
        })
        .collect();
    let width: f32 = galleys.iter().map(|g| g.size().x).sum();
    let height = galleys.iter().map(|g| g.size().y).fold(0.0, f32::max);
    let bg = egui::Rect::from_min_size(Pos2::new(right - width, y - height * 0.5), egui::vec2(width, height));
    painter.rect_filled(
        bg.expand2(egui::vec2(6.0, 2.0)),
        3.0,
        Color32::from_rgba_unmultiplied(0, 0, 0, (110.0 * alpha) as u8),
    );
    let mut x = right - width;
    for g in galleys {
        let w = g.size().x;
        painter.galley(Pos2::new(x, y - height * 0.5), g, WHITE);
        x += w;
    }
}

/// A small triangle pointing down (a team bleeding tickets).
fn bleed_arrow(painter: &egui::Painter, at: Pos2, size: f32, color: Color32) {
    let pts =
        vec![at + egui::vec2(-size, -size * 0.6), at + egui::vec2(size, -size * 0.6), at + egui::vec2(0.0, size * 0.8)];
    painter.add(egui::Shape::convex_polygon(pts, color, Stroke::new(1.0, Color32::BLACK)));
}

/// The top bar, the defeat banner, the kill feed and the friendly markers.
#[allow(clippy::too_many_arguments)]
pub fn draw_match_hud(
    mut contexts: EguiContexts,
    time: Res<Time<Real>>,
    game: Res<MatchRes>,
    forced: Res<ForcedEnd>,
    view: Res<CameraView>,
    feed: Res<KillFeed>,
    sight: Res<TeamSight>,
    camera: Query<(&Camera, &GlobalTransform), With<WorldCamera>>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let m = &game.0;
    if forced.outcome(m).is_some() {
        // The end screen says it all.
        return Ok(());
    }
    let screen = ctx.viewport_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("conquest")));
    let viewer = viewer_team(m);
    let flash = (time.elapsed_secs() * 6.0).sin() > 0.0;
    let c = &m.conquest();

    // Top bar: friendly tickets, the posts, enemy tickets.
    let top = screen.min.y + 34.0;
    let mid = screen.center().x;
    let n = c.posts.len();
    let pip = 13.0;
    let spacing = 34.0;
    let half = spacing * (n.max(1) as f32 - 1.0) * 0.5;
    let bar = egui::Rect::from_center_size(Pos2::new(mid, top), egui::vec2(half * 2.0 + 260.0, 46.0));
    painter.rect_filled(bar, 6.0, Color32::from_rgba_unmultiplied(0, 0, 0, 120));
    for (i, p) in c.posts.iter().enumerate() {
        let at = Pos2::new(mid - half + spacing * i as f32, top);
        post_icon(&painter, at, pip, p, viewer, &(i + 1).to_string(), flash);
    }
    for (slot, x, align) in [
        (viewer.slot(), mid - half - 40.0, Align2::RIGHT_CENTER),
        (viewer.other().slot(), mid + half + 40.0, Align2::LEFT_CENTER),
    ] {
        let team = TeamId::from_slot(slot);
        let color = side_color(side_of(Some(team), viewer));
        let r = text(&painter, Pos2::new(x, top), align, &c.tickets[slot].to_string(), 28.0, color);
        text(&painter, Pos2::new(r.center().x, r.max.y + 1.0), Align2::CENTER_TOP, &team_name(m, team), 11.0, WHITE);
        if c.bleeding[slot] {
            let ax = if align == Align2::RIGHT_CENTER { r.min.x - 12.0 } else { r.max.x + 12.0 };
            bleed_arrow(&painter, Pos2::new(ax, top), 7.0, Color32::from_rgb(255, 80, 60));
        }
    }
    if let Some((loser, secs)) = c.defeat {
        let winner = team_name(m, loser.other());
        let color = side_color(side_of(Some(loser), viewer));
        let banner =
            format!("{} hold every post: {} lose in {:.0} s", winner, team_name(m, loser), secs.max(0.0).ceil());
        let at = Pos2::new(mid, bar.max.y + 18.0);
        let r = painter.layout_no_wrap(banner.clone(), FontId::proportional(18.0), WHITE).size();
        painter.rect_filled(
            egui::Rect::from_center_size(at, r + egui::vec2(24.0, 8.0)),
            4.0,
            Color32::from_rgba_unmultiplied(0, 0, 0, 160),
        );
        text(&painter, at, Align2::CENTER_CENTER, &banner, 18.0, if flash { color } else { WHITE });
    }

    // Kill feed, top right.
    for (i, l) in feed.lines.iter().enumerate() {
        let alpha = ((FEED_TIME - l.age) / 0.5).clamp(0.0, 1.0);
        text_row(&painter, screen.max.x - 24.0, screen.min.y + 30.0 + 24.0 * i as f32, &l.parts, 15.0, alpha);
    }

    // Friendly markers over heads.
    if menu_open(m, &forced) {
        return Ok(());
    }
    let Ok((cam, cam_t)) = camera.single() else { return Ok(()) };
    let eye = cam_t.translation();
    for s in m.soldiers().iter().filter(|s| s.team == viewer && s.is_alive() && Some(s.id) != view.eyes) {
        let head = s.head() + Vec3::Y * 0.55;
        let d = eye.distance(head);
        if d > 40.0 {
            continue;
        }
        let Ok(p) = cam.world_to_viewport(cam_t, head) else { continue };
        let at = Pos2::new(p.x, p.y);
        if !screen.contains(at) {
            continue;
        }
        let size = (9.0 * (12.0 / d.max(6.0))).clamp(4.0, 9.0);
        chevron(&painter, at, egui::vec2(0.0, 1.0), size, minimap::FRIENDLY);
        if d < 25.0 && sight.friend_visible.get(s.id.index()).copied().unwrap_or(false) {
            text(&painter, at - egui::vec2(0.0, size + 2.0), Align2::CENTER_BOTTOM, &s.name, 12.0, minimap::FRIENDLY);
        }
    }
    Ok(())
}

/// The post the human picked on the spawn screen.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct SpawnSelect(pub Option<PostId>);

/// The posts the human's team can spawn at now.
pub fn spawnable(m: &Match) -> Vec<PostId> {
    let Some(s) = m.human().and_then(|me| m.soldier(me)) else { return Vec::new() };
    let c = m.conquest();
    (0..c.posts.len()).map(|i| PostId(i as u8)).filter(|&p| c.can_spawn(s.team, p)).collect()
}

/// Keys 1 to 6 pick a post on the spawn screen; Enter or Space spawns there.
pub fn spawn_input(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    mut select: ResMut<SpawnSelect>,
    mut game: ResMut<MatchRes>,
) {
    let m = &mut game.0;
    let Some(me) = m.human() else { return };
    if !m.soldier(me).is_some_and(|s| matches!(s.life, Life::Waiting { .. })) {
        return;
    }
    let ok = spawnable(m);
    if select.0.is_none_or(|p| !ok.contains(&p)) {
        select.0 = ok.first().copied();
    }
    if mode.scripted {
        return;
    }
    let digits = [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4, KeyCode::Digit5, KeyCode::Digit6];
    for (i, k) in digits.iter().enumerate() {
        if keys.just_pressed(*k) && ok.contains(&PostId(i as u8)) {
            select.0 = Some(PostId(i as u8));
        }
    }
    if (keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::Space))
        && let Some(p) = select.0
        && let Err(e) = m.request_spawn(me, p)
    {
        warn!("spawn: {e}");
    }
}

/// The spawn screen while the human waits to spawn (and the "killed"
/// notice while its death clip plays).
#[allow(clippy::too_many_arguments)]
pub fn draw_spawn_screen(
    mut contexts: EguiContexts,
    time: Res<Time<Real>>,
    mut game: ResMut<MatchRes>,
    forced: Res<ForcedEnd>,
    assets: Option<Res<MapAssets>>,
    sight: Res<TeamSight>,
    overlay: Res<DebugOverlay>,
    mut select: ResMut<SpawnSelect>,
) -> Result {
    let Some(assets) = assets else { return Ok(()) };
    let texture = assets.image.as_ref().map(|h| contexts.add_image(EguiTextureHandle::Strong(h.clone())));
    let ctx = contexts.ctx_mut()?;
    let m = &mut game.0;
    let Some(me) = m.human() else { return Ok(()) };
    let Some(s) = m.soldier(me) else { return Ok(()) };
    if forced.outcome(m).is_some() {
        return Ok(());
    }
    let screen = ctx.viewport_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("spawn")));
    let (ready_at, choice) = match s.life {
        Life::Waiting { ready_at, choice } => (ready_at, choice),
        Life::Dead { .. } => {
            text(
                &painter,
                screen.center() - egui::vec2(0.0, 60.0),
                Align2::CENTER_CENTER,
                "YOU WERE KILLED",
                34.0,
                minimap::ENEMY,
            );
            return Ok(());
        }
        Life::Alive => return Ok(()),
    };
    painter.rect_filled(screen, 0.0, Color32::from_rgba_unmultiplied(8, 10, 14, 200));
    let side = (screen.height() - 290.0).min(screen.width() - 200.0).clamp(200.0, 700.0);
    let rect = egui::Rect::from_center_size(screen.center() + egui::vec2(0.0, 40.0), egui::vec2(side, side));
    let mp = MapPainter { rect, uv_min: Vec2::ZERO, uv_size: Vec2::ONE, frame: assets.frame };
    mp.background(&painter, texture, Color32::WHITE);
    painter.rect_stroke(rect, 3.0, Stroke::new(1.5, Color32::from_gray(180)), egui::StrokeKind::Outside);
    text(
        &painter,
        Pos2::new(rect.center().x, rect.min.y - 44.0),
        Align2::CENTER_BOTTOM,
        "CHOOSE A COMMAND POST",
        26.0,
        WHITE,
    );
    let team = team_name(m, s.team);
    text(
        &painter,
        Pos2::new(rect.center().x, rect.min.y - 16.0),
        Align2::CENTER_BOTTOM,
        &format!("{team}: {} tickets", m.conquest().tickets_of(s.team)),
        15.0,
        Color32::from_gray(210),
    );

    let viewer = s.team;
    let ok = spawnable(m);
    let flash = (time.elapsed_secs() * 6.0).sin() > 0.0;
    if overlay.0 {
        calibration(&painter, &mp, m);
    }
    minimap::draw_soldiers(&painter, &mp, m, &sight, None, 6.0);
    let (clicked, pointer) = ctx.input(|i| (i.pointer.primary_clicked(), i.pointer.interact_pos()));
    let mut double = false;
    for (i, (cp, p)) in m.scene().command_posts.iter().zip(&m.conquest().posts).enumerate() {
        let id = PostId(i as u8);
        let at = mp.to_screen(Vec3::from(cp.pose.translation));
        let usable = ok.contains(&id);
        if select.0 == Some(id) {
            painter.circle_stroke(at, 24.0, Stroke::new(3.0, Color32::from_rgb(255, 225, 90)));
        } else if usable {
            painter.circle_stroke(at, 22.0, Stroke::new(1.5, Color32::from_gray(230)));
        }
        post_icon(&painter, at, 15.0, p, viewer, &(i + 1).to_string(), flash);
        text(&painter, at + egui::vec2(0.0, 22.0), Align2::CENTER_TOP, &cp.name, 13.0, WHITE);
        if clicked && usable && pointer.is_some_and(|q| q.distance(at) < 24.0) {
            double = select.0 == Some(id);
            select.0 = Some(id);
        }
    }
    let secs = ready_at.saturating_sub(m.tick()) as f32 * m.dt();
    let status = match (choice, ok.is_empty()) {
        (_, true) => "Your team holds no post it can spawn at".to_string(),
        (Some(p), _) if secs > 0.0 => format!("Spawning at {} in {:.1} s", post_name(m, p), secs),
        (Some(p), _) => format!("Spawning at {}...", post_name(m, p)),
        (None, _) if secs > 0.0 => format!("Ready in {secs:.1} s"),
        (None, _) => "Ready".to_string(),
    };
    text(&painter, Pos2::new(rect.center().x, rect.max.y + 14.0), Align2::CENTER_TOP, &status, 20.0, WHITE);
    text(
        &painter,
        Pos2::new(rect.center().x, rect.max.y + 44.0),
        Align2::CENTER_TOP,
        "Click a post or press 1 to 6 to choose, Enter or Space to spawn (F3: map overlay)",
        14.0,
        Color32::from_gray(190),
    );
    if double && let Some(p) = select.0 {
        let _ = m.request_spawn(me, p);
    }
    Ok(())
}

fn post_name(m: &Match, p: PostId) -> String {
    m.scene().command_posts.get(p.index()).map_or_else(|| "?".into(), |c| c.name.clone())
}

/// The map calibration overlay: the AI graph's hubs (they follow the
/// streets), every capture region's outline and every spawn point.
fn calibration(painter: &egui::Painter, mp: &MapPainter, m: &Match) {
    let scene = m.scene();
    // Footprints of the buildings' colliders (tall, not huge): they should
    // cover the buildings of the map texture.
    for c in scene.colliders.iter().filter(|c| c.blocks.soldier && matches!(c.owner, battle_scene::Owner::Instance(_)))
    {
        let (lo, hi) = (c.aabb.min, c.aabb.max);
        let size = Vec2::new(hi[0] - lo[0], hi[2] - lo[2]);
        if hi[1] - lo[1] < 2.5 || size.max_element() > 60.0 || size.min_element() < 0.5 {
            continue;
        }
        let r = egui::Rect::from_two_pos(
            mp.to_screen(Vec3::new(lo[0], 0.0, lo[2])),
            mp.to_screen(Vec3::new(hi[0], 0.0, hi[2])),
        );
        painter.rect_stroke(
            r,
            0.0,
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(80, 200, 255, 160)),
            egui::StrokeKind::Middle,
        );
    }
    for i in 0..scene.nav.hubs.len() {
        if let Some(p) = scene.nav.walk_point(i) {
            painter.circle_filled(mp.to_screen(Vec3::from(p)), 2.0, Color32::from_rgb(90, 255, 120));
        }
    }
    for cp in &scene.command_posts {
        if let Some(v) = &cp.capture
            && let VolumeShape::Box { half_extents: h } = v.shape
        {
            let corners: Vec<Pos2> = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0], [-1.0, -1.0]]
                .iter()
                .map(|[a, b]| mp.to_screen(Vec3::from(v.pose.apply([a * h[0], 0.0, b * h[2]]))))
                .collect();
            painter.add(egui::Shape::line(corners, Stroke::new(1.5, Color32::from_rgb(255, 230, 80))));
        }
        for sp in &cp.spawns {
            painter.circle_filled(mp.to_screen(Vec3::from(sp.position)), 1.6, Color32::from_rgb(255, 120, 255));
        }
    }
}

/// The end screen and its keys: Enter plays again, Esc quits.
#[allow(clippy::too_many_arguments)]
pub fn draw_end_screen(
    mut contexts: EguiContexts,
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    game: Res<MatchRes>,
    forced: Res<ForcedEnd>,
    curve: Res<TicketCurve>,
    scores: Res<ShowScores>,
    mut commands: ResMut<GameCommands>,
    mut exit: MessageWriter<AppExit>,
) -> Result {
    let m = &game.0;
    let outcome = forced.outcome(m);
    if outcome.is_none() && !scores.0 {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let screen = ctx.viewport_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("end")));
    let viewer = viewer_team(m);
    let Some(o) = outcome else {
        // Tab during the match: the scoreboard alone.
        painter.rect_filled(screen, 0.0, Color32::from_rgba_unmultiplied(0, 0, 0, 120));
        scoreboard(&painter, m, Pos2::new(screen.center().x, screen.min.y + 100.0), viewer);
        return Ok(());
    };
    painter.rect_filled(screen, 0.0, Color32::from_rgba_unmultiplied(6, 8, 12, 215));
    let cx = screen.center().x;
    let (title, color) = match o.winner {
        Some(w) => (format!("{} WIN", team_name(m, w).to_uppercase()), side_color(side_of(Some(w), viewer))),
        None => ("DRAW".to_string(), WHITE),
    };
    text(&painter, Pos2::new(cx, screen.min.y + 40.0), Align2::CENTER_TOP, &title, 46.0, color);
    let loser = o.winner.map(TeamId::other);
    let reason = match (o.reason, loser) {
        (EndReason::Tickets, Some(l)) => format!("{} ran out of reinforcements", team_name(m, l)),
        (EndReason::Posts, Some(l)) => format!("{} held every command post", team_name(m, l.other())),
        (EndReason::TimeLimit, _) => "Time ran out".to_string(),
        _ => "The match is over".to_string(),
    };
    let mins = (o.at / 60.0).floor();
    let secs = o.at - mins * 60.0;
    text(
        &painter,
        Pos2::new(cx, screen.min.y + 96.0),
        Align2::CENTER_TOP,
        &format!("{reason}, after {mins:.0}:{secs:02.0}"),
        18.0,
        WHITE,
    );

    // Ticket curves.
    let chart = egui::Rect::from_center_size(Pos2::new(cx, screen.min.y + 225.0), egui::vec2(560.0, 170.0));
    ticket_chart(&painter, chart, m, &curve, viewer);
    scoreboard(&painter, m, Pos2::new(cx, chart.max.y + 30.0), viewer);
    text(
        &painter,
        Pos2::new(cx, screen.max.y - 30.0),
        Align2::CENTER_BOTTOM,
        "Enter: play again    Esc: quit",
        17.0,
        Color32::from_gray(210),
    );
    if !mode.scripted {
        if keys.just_pressed(KeyCode::Enter) {
            commands.0.push(GameCommand::Restart);
        }
        if keys.just_pressed(KeyCode::Escape) {
            exit.write(AppExit::Success);
        }
    }
    Ok(())
}

/// Both teams' tickets over the match.
fn ticket_chart(painter: &egui::Painter, rect: egui::Rect, m: &Match, curve: &TicketCurve, viewer: TeamId) {
    painter.rect_filled(rect, 4.0, Color32::from_rgba_unmultiplied(255, 255, 255, 14));
    painter.rect_stroke(rect, 4.0, Stroke::new(1.0, Color32::from_gray(120)), egui::StrokeKind::Inside);
    let start = [m.setup().teams[0].tickets, m.setup().teams[1].tickets].map(u32::from);
    let top = curve.samples.iter().flat_map(|(_, k)| *k).chain(start).max().unwrap_or(1).max(1) as f32;
    let end = curve.samples.last().map_or(1.0, |(t, _)| *t).max(1.0);
    text(
        painter,
        rect.left_top() + egui::vec2(6.0, 4.0),
        Align2::LEFT_TOP,
        &format!("{top:.0}"),
        11.0,
        Color32::from_gray(170),
    );
    text(painter, rect.left_bottom() + egui::vec2(6.0, -4.0), Align2::LEFT_BOTTOM, "0", 11.0, Color32::from_gray(170));
    text(
        painter,
        rect.right_bottom() + egui::vec2(-6.0, -4.0),
        Align2::RIGHT_BOTTOM,
        &format!("{:.0} s", end),
        11.0,
        Color32::from_gray(170),
    );
    for slot in 0..2 {
        let team = TeamId::from_slot(slot);
        let points: Vec<Pos2> = curve
            .samples
            .iter()
            .map(|(t, k)| {
                Pos2::new(rect.min.x + rect.width() * t / end, rect.max.y - rect.height() * k[slot] as f32 / top)
            })
            .collect();
        let color = side_color(side_of(Some(team), viewer));
        if points.len() >= 2 {
            painter.add(egui::Shape::line(points, Stroke::new(2.5, color)));
        }
    }
}

/// Both teams' soldiers with their kills, deaths, captures and accuracy,
/// best first, the viewer's team on the left.
fn scoreboard(painter: &egui::Painter, m: &Match, top_centre: Pos2, viewer: TeamId) {
    let col = 330.0;
    for (k, team) in [viewer, viewer.other()].into_iter().enumerate() {
        let x0 = top_centre.x - col - 10.0 + k as f32 * (col + 20.0);
        let color = side_color(side_of(Some(team), viewer));
        text(
            painter,
            Pos2::new(x0, top_centre.y),
            Align2::LEFT_TOP,
            &format!("{}  {}", team_name(m, team), m.conquest().tickets_of(team)),
            17.0,
            color,
        );
        let header = Pos2::new(x0, top_centre.y + 24.0);
        let cols = [("K", 160.0), ("D", 200.0), ("Caps", 240.0), ("Acc", 300.0)];
        text(painter, header, Align2::LEFT_TOP, "Soldier", 12.0, Color32::from_gray(170));
        for (h, x) in cols {
            text(painter, header + egui::vec2(x, 0.0), Align2::RIGHT_TOP, h, 12.0, Color32::from_gray(170));
        }
        let mut members: Vec<_> = m.soldiers().iter().filter(|s| s.team == team).collect();
        members.sort_by(|a, b| {
            b.score.kills.cmp(&a.score.kills).then(a.score.deaths.cmp(&b.score.deaths)).then(a.id.cmp(&b.id))
        });
        for (row, s) in members.iter().enumerate() {
            let y = header.y + 18.0 + row as f32 * 15.0;
            let me = Some(s.id) == m.human();
            let c = if me { Color32::from_rgb(255, 225, 90) } else { WHITE };
            let acc = if s.score.shots > 0 {
                format!("{:.0}%", 100.0 * s.score.hits as f32 / s.score.shots as f32)
            } else {
                "-".into()
            };
            text(painter, Pos2::new(x0, y), Align2::LEFT_TOP, &s.name, 12.0, c);
            let vals = [s.score.kills.to_string(), s.score.deaths.to_string(), s.score.captures.to_string(), acc];
            for ((_, x), v) in cols.iter().zip(vals) {
                text(painter, Pos2::new(x0 + x, y), Align2::RIGHT_TOP, &v, 12.0, c);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::MatchFactory;
    use crate::level::MapData;

    fn arena() -> Match {
        let data = MapData::synthetic(battle_scene::test_arena());
        MatchFactory::new(&data, Default::default(), Default::default(), true, 120).build().unwrap().0
    }

    #[test]
    fn feed_lines_name_killer_weapon_and_victim() {
        let m = arena();
        let e = MatchEvent::Killed {
            victim: SoldierId(9),
            killer: Some(SoldierId(0)),
            zone: Some(Zone::Head),
            distance: 20.0,
        };
        let line: Vec<String> = feed_line(&m, &e).unwrap().into_iter().map(|(s, _)| s).collect();
        assert_eq!(line, ["IMP-01", " [E-11] ", "ALL-02", "  HEADSHOT"]);
        let e = MatchEvent::PostCaptured { post: PostId(1), team: TeamId::ONE, by: vec![] };
        let line: String = feed_line(&m, &e).unwrap().into_iter().map(|(s, _)| s).collect();
        assert_eq!(line, "Empire captured cp2");
        let e = MatchEvent::PostNeutralized { post: PostId(0), from: TeamId::ONE, by: vec![] };
        let line: String = feed_line(&m, &e).unwrap().into_iter().map(|(s, _)| s).collect();
        assert_eq!(line, "cp1 neutralised by Rebels");
        assert!(feed_line(&m, &MatchEvent::Reload { soldier: SoldierId(0) }).is_none());
    }

    #[test]
    fn the_feed_keeps_five_lines_for_five_seconds() {
        let mut f = KillFeed::default();
        for i in 0..7 {
            f.push(vec![(i.to_string(), WHITE)]);
        }
        assert_eq!(f.lines.len(), FEED_LINES);
        assert_eq!(f.lines[0].parts[0].0, "2");
        f.age(4.0);
        f.push(vec![("new".into(), WHITE)]);
        f.age(1.5);
        assert_eq!(f.lines.len(), 1);
        assert_eq!(f.lines[0].parts[0].0, "new");
    }

    #[test]
    fn the_human_spawns_at_owned_posts_only() {
        let m = arena();
        assert_eq!(spawnable(&m), vec![PostId(0)]);
    }
}
