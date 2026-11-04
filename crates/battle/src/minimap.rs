//! The game's own map of the battlefield (`tat2_map`, 512x512 L8 in
//! `tat2.lvl`) on the HUD: the minimap in the bottom right corner and the
//! large map of the spawn screen, both north-up (the texture's +Z points
//! down, as scene space seen from above with +X right).
//!
//! [`MapFrame`] says which world rectangle the texture covers
//! (`u = (x - x0) / w`, `v = (z - z0) / h`). It starts as the terrain's
//! extent; on tat2 the looked-at screenshot of the spawn screen with the F3
//! overlay (posts, capture boxes, spawn points, AI hubs and building
//! collider footprints over the texture,
//! `out/battle/minimap_calibration.png`) showed that put the posts too
//! close to the middle, and [`MapFrame::calibrated`] holds the frame that
//! lines them up.
//!
//! What the minimap shows follows the team's knowledge, never more:
//! friends always, enemies only while a friendly bot sees them (its own
//! perception, view cone included) or the player has them in view with a
//! clear line ([`TeamSight`], refreshed 5 times a second).

use std::path::Path;

use battle_scene::BattleScene;
use battle_sim::conquest::PostState;
use battle_sim::{Match, SoldierId, TeamId};
use bevy::prelude::*;
use bevy_egui::egui::{self, Color32, Pos2, Stroke};
use bevy_egui::{EguiContexts, EguiTextureHandle};

use crate::camera::CameraView;
use crate::game::{ForcedEnd, MatchRes};
use crate::level::Map;
use crate::posts::{side_of, viewer_team};

/// Colours of the viewer's side, the enemy and neutral on the HUD.
pub const FRIENDLY: Color32 = Color32::from_rgb(70, 145, 255);
pub const ENEMY: Color32 = Color32::from_rgb(235, 70, 55);
pub const NEUTRAL: Color32 = Color32::from_rgb(235, 235, 230);

/// The HUD colour of a side (see [`crate::posts::side_of`]).
pub fn side_color(side: usize) -> Color32 {
    [FRIENDLY, ENEMY, NEUTRAL][side.min(2)]
}

/// Metres across the minimap's window around the viewer.
pub const MINIMAP_SPAN: f32 = 170.0;
/// The minimap's size on screen, pixels.
pub const MINIMAP_SIZE: f32 = 220.0;
/// Farthest a friend sees an enemy for the map, metres (the bots' vision range).
pub const SIGHT_RANGE: f32 = 150.0;
/// The player's own view counts within about 50 degrees of the camera's forward.
const HUMAN_SIGHT_COS: f32 = 0.64;

/// Reads the map texture `name` from a world `.lvl` file.
pub fn load_texture(lvl: &Path, name: &str) -> Result<battle_scene::Texture, String> {
    let bytes = std::fs::read(lvl).map_err(|e| format!("{}: {e}", lvl.display()))?;
    let root = ucfb::Chunk::root(&bytes).map_err(|e| format!("{}: {e}", lvl.display()))?;
    let (texs, _) = swbf_assets::assets_of(root, b"tex_");
    for (c, _) in texs {
        if !swbf_assets::asset_name(c).is_some_and(|n| n.eq_ignore_ascii_case(name)) {
            continue;
        }
        let tex = swbf_assets::texture::Texture::parse(c).map_err(|e| format!("{name}: {e}"))?;
        let best = tex.best().ok_or_else(|| format!("{name}: no format"))?;
        let img = swbf_assets::texture::decode(best, 0, 0).map_err(|e| format!("{name}: {e}"))?;
        return Ok(battle_scene::Texture { width: img.width, height: img.height, rgba: img.rgba });
    }
    Err(format!("no texture {name} in {}", lvl.display()))
}

/// The world rectangle (x and z) a map texture covers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapFrame {
    /// World x and z of the texture's top left corner.
    pub min: Vec2,
    /// World width (x) and height (z) it covers.
    pub size: Vec2,
}

impl MapFrame {
    /// The frame calibrated for the map, else the terrain's extent, else
    /// the play area's.
    pub fn for_scene(scene: &BattleScene) -> MapFrame {
        if let Some(f) = Self::calibrated(&scene.map) {
            return f;
        }
        Self::terrain(scene)
    }

    /// Frames fitted by eye on the calibration overlay (building collider
    /// footprints, posts, AI hubs over the texture). On tat2 the terrain's
    /// 512 m put every post too close to the middle (cp7 on the docking
    /// bay's rim); the texture covers a 335 m square around the town.
    pub fn calibrated(map: &str) -> Option<MapFrame> {
        match map.to_ascii_lowercase().as_str() {
            "tat2" => Some(MapFrame { min: Vec2::new(-169.0, -189.0), size: Vec2::splat(335.0) }),
            _ => None,
        }
    }

    /// The terrain's extent, or the play area's without terrain.
    pub fn terrain(scene: &BattleScene) -> MapFrame {
        if let Some(h) = scene.heightfield() {
            let size = Vec2::new((h.columns.max(2) - 1) as f32, (h.rows.max(2) - 1) as f32) * h.cell;
            return MapFrame { min: Vec2::from(h.min), size };
        }
        let a = &scene.play_area;
        if a.min[0] <= a.max[0] {
            let pad = 8.0;
            let min = Vec2::new(a.min[0], a.min[2]) - pad;
            let size = Vec2::new(a.max[0] - a.min[0], a.max[2] - a.min[2]) + 2.0 * pad;
            let side = size.max_element().max(1.0);
            // Square, centred on the play area.
            return MapFrame { min: min + (size - side) * 0.5, size: Vec2::splat(side) };
        }
        MapFrame { min: Vec2::splat(-100.0), size: Vec2::splat(200.0) }
    }

    /// Texture coordinates of a world point (0..1 inside).
    pub fn uv(&self, p: Vec3) -> Vec2 {
        (Vec2::new(p.x, p.z) - self.min) / self.size
    }
}

/// The map texture and its frame.
#[derive(Resource, Debug, Clone)]
pub struct MapAssets {
    pub image: Option<Handle<Image>>,
    pub frame: MapFrame,
}

/// Makes the map texture an image egui can draw.
pub fn setup_map_assets(
    mut commands: Commands,
    map: Option<Res<Map>>,
    game: Res<MatchRes>,
    mut images: ResMut<Assets<Image>>,
) {
    let frame = MapFrame::for_scene(game.0.scene());
    let image = map
        .and_then(|m| m.0.minimap.as_ref().and_then(|t| crate::scenery::image_from_texture(t, true).ok()))
        .map(|i| images.add(i));
    info!("map frame {frame:?}, texture {}", if image.is_some() { "loaded" } else { "missing" });
    commands.insert_resource(MapAssets { image, frame });
}

/// What the human's team knows on the map: which enemies a friend sees
/// now, and which friends the camera sees (for name tags).
#[derive(Resource, Debug, Clone, Default)]
pub struct TeamSight {
    /// Per soldier: an enemy of the viewer seen by a friend.
    pub enemy_seen: Vec<bool>,
    /// Per soldier: a friend the camera has a clear line to.
    pub friend_visible: Vec<bool>,
    pub timer: f32,
}

/// Refreshes [`TeamSight`] 5 times a second: an enemy counts as seen when
/// a friendly bot sees it now (its perception, so the map shows what the
/// team's bots know, view cones included) or when it stands in the
/// camera's view with a clear line (the player's own eyes: at most one
/// ray per enemy).
pub fn update_team_sight(
    time: Res<Time<Real>>,
    game: Res<MatchRes>,
    brains: Option<Res<crate::game::BrainsRes>>,
    view: Res<CameraView>,
    mut sight: ResMut<TeamSight>,
    camera: Query<&Transform, With<crate::camera::WorldCamera>>,
) {
    sight.timer -= time.delta_secs();
    if sight.timer > 0.0 {
        return;
    }
    sight.timer = 0.2;
    let m = &game.0;
    let n = m.soldiers().len();
    sight.enemy_seen = vec![false; n];
    sight.friend_visible = vec![false; n];
    let viewer = viewer_team(m);
    let world = m.world();
    let friends: Vec<_> = m.soldiers().iter().filter(|s| s.team == viewer && s.is_alive()).collect();
    if let Some(brains) = &brains {
        for f in &friends {
            let Some(p) = brains.0.perception(f.id) else { continue };
            for c in p.visible() {
                if let Some(slot) = c.soldier.and_then(|id| sight.enemy_seen.get_mut(id.index())) {
                    *slot = true;
                }
            }
        }
    }
    let Ok(cam) = camera.single() else { return };
    let eye = cam.translation;
    let forward = cam.forward().as_vec3();
    if view.eyes.is_some() {
        for e in m.soldiers().iter().filter(|s| s.team != viewer && s.is_alive()) {
            let chest = e.chest();
            let to = chest - eye;
            if sight.enemy_seen[e.id.index()]
                || to.length() > SIGHT_RANGE
                || to.normalize_or_zero().dot(forward) < HUMAN_SIGHT_COS
            {
                continue;
            }
            sight.enemy_seen[e.id.index()] = world.clear_line(eye, chest);
        }
    }
    for f in &friends {
        if Some(f.id) == view.eyes || f.head().distance(eye) > 40.0 {
            continue;
        }
        sight.friend_visible[f.id.index()] = world.clear_line(eye, f.head() + Vec3::Y * 0.3);
    }
}

/// Where the map texture lands on screen: `rect` shows the texture's
/// `uv_min .. uv_min + uv_size`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapPainter {
    pub rect: egui::Rect,
    pub uv_min: Vec2,
    pub uv_size: Vec2,
    pub frame: MapFrame,
}

impl MapPainter {
    /// Screen position of a world point.
    pub fn to_screen(&self, p: Vec3) -> Pos2 {
        let f = (self.frame.uv(p) - self.uv_min) / self.uv_size;
        self.rect.min + egui::vec2(f.x * self.rect.width(), f.y * self.rect.height())
    }

    /// Draws the texture (or a dark ground without one).
    pub fn background(&self, painter: &egui::Painter, texture: Option<egui::TextureId>, tint: Color32) {
        painter.rect_filled(self.rect, 3.0, Color32::from_rgba_unmultiplied(20, 22, 24, 220));
        if let Some(id) = texture {
            let uv = egui::Rect::from_min_size(
                Pos2::new(self.uv_min.x, self.uv_min.y),
                egui::vec2(self.uv_size.x, self.uv_size.y),
            );
            painter.image(id, self.rect, uv, tint);
        }
    }
}

/// A command post on a map: a disc in its owner's colour, a ring for the
/// charge in the colour of whoever holds or takes it, flashing when
/// contested, and its number.
pub fn post_icon(painter: &egui::Painter, at: Pos2, r: f32, p: &PostState, viewer: TeamId, label: &str, flash: bool) {
    let owner = side_color(side_of(p.owner, viewer));
    let alpha = if p.contested && flash { 0.35 } else { 1.0 };
    let fade = |c: Color32, a: f32| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (255.0 * a) as u8);
    painter.circle_filled(at, r + 2.0, Color32::from_rgba_unmultiplied(0, 0, 0, 170));
    painter.circle_filled(at, r, fade(owner, alpha * 0.85));
    let ring_team = if p.owner.is_some() { p.owner } else { p.charging };
    let charge = p.charge.clamp(0.0, 1.0);
    if charge < 0.999 || p.owner.is_none() {
        let ring = side_color(side_of(ring_team, viewer));
        // A wide dark outline so a ring reads on a pip of its own colour.
        painter.circle_stroke(at, r + 3.5, Stroke::new(5.0, Color32::from_rgba_unmultiplied(0, 0, 0, 200)));
        // An owned post being drained: the drained part in the other side's colour.
        if let Some(owner) = p.owner {
            let other = side_color(side_of(Some(owner.other()), viewer));
            painter.circle_stroke(at, r + 3.5, Stroke::new(2.5, other));
        }
        if charge > 0.0 {
            arc(painter, at, r + 3.5, charge, Stroke::new(2.5, ring));
        }
    }
    if !label.is_empty() {
        painter.text(
            at,
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(r * 1.2),
            Color32::from_rgb(15, 15, 15),
        );
    }
}

/// A clockwise arc from the top covering `fraction` of the circle.
pub fn arc(painter: &egui::Painter, centre: Pos2, r: f32, fraction: f32, stroke: Stroke) {
    let n = (48.0 * fraction).ceil().max(2.0) as usize;
    let points: Vec<Pos2> = (0..=n)
        .map(|i| {
            let a = fraction * std::f32::consts::TAU * i as f32 / n as f32;
            centre + egui::vec2(a.sin(), -a.cos()) * r
        })
        .collect();
    painter.add(egui::Shape::line(points, stroke));
}

/// A chevron at `at` pointing along screen direction `dir` (a unit vector).
pub fn chevron(painter: &egui::Painter, at: Pos2, dir: egui::Vec2, size: f32, color: Color32) {
    let side = egui::vec2(-dir.y, dir.x);
    let tip = at + dir * size;
    let left = at - dir * size * 0.6 + side * size * 0.7;
    let right = at - dir * size * 0.6 - side * size * 0.7;
    let notch = at - dir * size * 0.15;
    let outline = Stroke::new(1.0, Color32::from_rgba_unmultiplied(0, 0, 0, 200));
    painter.add(egui::Shape::convex_polygon(vec![tip, left, notch], color, outline));
    painter.add(egui::Shape::convex_polygon(vec![tip, notch, right], color, outline));
}

/// The screen direction on a north-up map of a view yaw (degrees, 0
/// looks along -Z, which is up on the map).
pub fn map_dir(yaw_deg: f32) -> egui::Vec2 {
    let y = yaw_deg.to_radians();
    // Along -Z is up (-v); along -X (yaw 90) is left.
    egui::vec2(-y.sin(), -y.cos())
}

/// Draws soldiers on a map: friends as chevrons, enemies a friend sees as
/// red chevrons, and `me` as a larger arrow.
pub fn draw_soldiers(
    painter: &egui::Painter,
    mp: &MapPainter,
    m: &Match,
    sight: &TeamSight,
    me: Option<SoldierId>,
    size: f32,
) {
    let viewer = viewer_team(m);
    for s in m.soldiers().iter().filter(|s| s.is_alive() && Some(s.id) != me) {
        let friend = s.team == viewer;
        if !friend && !sight.enemy_seen.get(s.id.index()).copied().unwrap_or(false) {
            continue;
        }
        let at = mp.to_screen(s.mover.feet);
        if !mp.rect.expand(4.0).contains(at) {
            continue;
        }
        chevron(painter, at, map_dir(s.aim.view_yaw()), size, if friend { FRIENDLY } else { ENEMY });
    }
    if let Some(s) = me.and_then(|id| m.soldier(id)).filter(|s| s.is_alive()) {
        let at = mp.to_screen(s.mover.feet);
        chevron(painter, at, map_dir(s.aim.view_yaw()), size * 1.6, Color32::from_rgb(255, 225, 90));
    }
}

/// The minimap: a window of the map around the viewer, north-up.
#[allow(clippy::too_many_arguments)]
pub fn draw_minimap(
    mut contexts: EguiContexts,
    time: Res<Time<Real>>,
    game: Res<MatchRes>,
    view: Res<CameraView>,
    forced: Res<ForcedEnd>,
    assets: Option<Res<MapAssets>>,
    sight: Res<TeamSight>,
    camera: Query<&Transform, With<crate::camera::WorldCamera>>,
) -> Result {
    let Some(assets) = assets else { return Ok(()) };
    let m = &game.0;
    if crate::player::menu_open(m, &forced) {
        return Ok(());
    }
    let texture = assets.image.as_ref().map(|h| contexts.add_image(EguiTextureHandle::Strong(h.clone())));
    let ctx = contexts.ctx_mut()?;
    let screen = ctx.viewport_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("minimap")));
    let rect = egui::Rect::from_min_size(
        Pos2::new(screen.max.x - MINIMAP_SIZE - 24.0, screen.max.y - MINIMAP_SIZE - 110.0),
        egui::vec2(MINIMAP_SIZE, MINIMAP_SIZE),
    );
    let centre = match view.eyes.and_then(|id| m.soldier(id)) {
        Some(s) => s.mover.feet,
        None => camera.single().map_or(Vec3::ZERO, |c| c.translation),
    };
    let frame = assets.frame;
    let span = Vec2::splat(MINIMAP_SPAN) / frame.size;
    let mp = MapPainter { rect, uv_min: frame.uv(centre) - span * 0.5, uv_size: span, frame };
    let clipped = painter.with_clip_rect(rect);
    mp.background(&clipped, texture, Color32::from_gray(200));
    let viewer = viewer_team(m);
    let flash = (time.elapsed_secs() * 6.0).sin() > 0.0;
    for (i, (cp, p)) in m.scene().command_posts.iter().zip(&m.conquest().posts).enumerate() {
        let at = mp.to_screen(Vec3::from(cp.pose.translation));
        post_icon(&clipped, at, 7.0, p, viewer, &(i + 1).to_string(), flash);
    }
    draw_soldiers(&clipped, &mp, m, &sight, view.eyes.filter(|id| Some(*id) == m.human()).or(m.human()), 5.0);
    painter.rect_stroke(rect, 3.0, Stroke::new(1.5, Color32::from_gray(200)), egui::StrokeKind::Outside);
    painter.text(
        Pos2::new(rect.center().x, rect.min.y - 3.0),
        egui::Align2::CENTER_BOTTOM,
        "N",
        egui::FontId::proportional(13.0),
        Color32::from_gray(230),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_maps_the_terrain_onto_the_texture() {
        let scene = battle_scene::test_arena();
        let f = MapFrame::for_scene(&scene);
        // The arena's 64 m terrain from -32 to 32.
        assert_eq!(f.min, Vec2::splat(-32.0));
        assert_eq!(f.size, Vec2::splat(64.0));
        assert!(f.uv(Vec3::new(-32.0, 5.0, -32.0)).abs_diff_eq(Vec2::ZERO, 1e-6));
        // +Z is down the texture, +X right.
        assert!(f.uv(Vec3::new(32.0, 0.0, 0.0)).abs_diff_eq(Vec2::new(1.0, 0.5), 1e-6));
        let mp = MapPainter {
            rect: egui::Rect::from_min_size(Pos2::new(100.0, 50.0), egui::vec2(200.0, 200.0)),
            uv_min: Vec2::ZERO,
            uv_size: Vec2::ONE,
            frame: f,
        };
        assert_eq!(mp.to_screen(Vec3::new(0.0, 0.0, 32.0)), Pos2::new(200.0, 250.0));
    }

    #[test]
    fn view_directions_on_a_north_up_map() {
        assert!((map_dir(0.0) - egui::vec2(0.0, -1.0)).length() < 1e-6, "along -Z is up");
        assert!((map_dir(90.0) - egui::vec2(-1.0, 0.0)).length() < 1e-6, "along -X is left");
        assert!((map_dir(270.0) - egui::vec2(1.0, 0.0)).length() < 1e-5);
    }

    /// The real map texture: tat2_map is a 512x512 grey image. Skips
    /// without the install.
    #[test]
    fn tat2_map_loads() {
        let Some(root) = swbf_assets::install::find() else {
            eprintln!("skipped: no Battlefront II install");
            return;
        };
        let lvl = crate::level::world_file(&swbf_assets::install::lvl_dir(&root), "tat2");
        let t = load_texture(&lvl, "tat2_map").expect("tat2_map");
        assert_eq!((t.width, t.height), (512, 512));
        assert_eq!(t.rgba.len(), 512 * 512 * 4);
    }
}
