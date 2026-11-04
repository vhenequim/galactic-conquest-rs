//! A top-down picture of the navigation data for `battle-lab nav-image`:
//! two pixels per cell, +X to the right and +Z down (as the game's map
//! texture).
//!
//! * Cells: the top floor of each column, hue by component, brighter when
//!   higher; crouch-only cells darker. Columns with no cell are black.
//! * Off-mesh links: drops orange, mantles cyan, jumps magenta.
//! * Barriers: purple outlines.
//! * Corridor: edges thin green, AI links that failed validation red,
//!   hub nodes white, auto-nodes yellow.
//! * Cover points: High dark blue, Low light blue, with a tick along the
//!   normal.
//! * Posts: capture boxes outlined in the owner's colour (team 1 blue,
//!   team 2 red, neutral white), spawn points green.

use std::path::Path;

use battle_scene::{BattleScene, Pose, VolumeShape};
use glam::Vec3;

use crate::grid::NONE;
use crate::{CoverHeight, NavError, NavMesh, StepKind};

/// What [`nav_image_with`] draws.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageOptions {
    /// Pixels per cell.
    pub scale: usize,
    /// World (x, z) corners of the area drawn; the whole grid when `None`.
    pub region: Option<([f32; 2], [f32; 2])>,
    pub barriers: bool,
    pub offmesh: bool,
    pub corridor: bool,
    pub covers: bool,
    pub posts: bool,
    /// Colour cells by height (blue low to red at `height_span` metres up,
    /// stripes every metre) instead of by component.
    pub by_height: bool,
    pub height_span: f32,
}

impl Default for ImageOptions {
    fn default() -> Self {
        ImageOptions {
            scale: 2,
            region: None,
            barriers: true,
            offmesh: true,
            corridor: true,
            covers: true,
            posts: true,
            by_height: false,
            height_span: 16.0,
        }
    }
}

struct Canvas {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

impl Canvas {
    fn set(&mut self, x: i32, y: i32, c: [u8; 3]) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            let i = (y as usize * self.w + x as usize) * 3;
            self.px[i..i + 3].copy_from_slice(&c);
        }
    }

    fn line(&mut self, a: (f32, f32), b: (f32, f32), c: [u8; 3]) {
        let n = (b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil().max(1.0) as i32;
        for k in 0..=n {
            let t = k as f32 / n as f32;
            self.set((a.0 + (b.0 - a.0) * t).round() as i32, (a.1 + (b.1 - a.1) * t).round() as i32, c);
        }
    }

    fn disc(&mut self, p: (f32, f32), r: f32, c: [u8; 3]) {
        let ri = r.ceil() as i32;
        let (cx, cy) = (p.0.round() as i32, p.1.round() as i32);
        for dy in -ri..=ri {
            for dx in -ri..=ri {
                if ((dx * dx + dy * dy) as f32) <= r * r + 0.5 {
                    self.set(cx + dx, cy + dy, c);
                }
            }
        }
    }
}

fn hsv(h: f32, s: f32, v: f32) -> [u8; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let i = h.floor() as i32;
    let f = h - i as f32;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let (r, g, b) = match i {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8]
}

fn apply(pose: &Pose, l: [f32; 3]) -> Vec3 {
    let r = pose.rotation;
    let t = pose.translation;
    Vec3::new(
        r[0][0] * l[0] + r[0][1] * l[1] + r[0][2] * l[2] + t[0],
        r[1][0] * l[0] + r[1][1] * l[1] + r[1][2] * l[2] + t[1],
        r[2][0] * l[0] + r[2][1] * l[1] + r[2][2] * l[2] + t[2],
    )
}

/// Writes the picture to `out` (PNG), creating its folder.
pub fn nav_image(scene: &BattleScene, nav: &NavMesh, out: &Path) -> Result<(), NavError> {
    nav_image_with(scene, nav, out, &ImageOptions::default())
}

/// [`nav_image`] with a choice of area, scale and layers.
pub fn nav_image_with(scene: &BattleScene, nav: &NavMesh, out: &Path, opt: &ImageOptions) -> Result<(), NavError> {
    let g = nav.grid();
    let scale = opt.scale.clamp(1, 32);
    let (lo_x, lo_z, hi_x, hi_z) = match opt.region {
        Some((a, b)) => (a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])),
        None => (g.x0, g.z0, g.x0 + g.nx as f32 * g.cell, g.z0 + g.nz as f32 * g.cell),
    };
    let (w, h) = (
        (((hi_x - lo_x) / g.cell).ceil().max(1.0) as usize) * scale,
        (((hi_z - lo_z) / g.cell).ceil().max(1.0) as usize) * scale,
    );
    let mut cv = Canvas { w, h, px: vec![0; w * h * 3] };
    let to_px = |p: Vec3| ((p.x - lo_x) / g.cell * scale as f32, (p.z - lo_z) / g.cell * scale as f32);

    // Cells.
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for &y in &g.y {
        lo = lo.min(y);
        hi = hi.max(y);
    }
    let span = (hi - lo).max(1.0);
    for col in 0..g.nx * g.nz {
        let Some(top) = g.layers(col).max_by(|&a, &b| g.y[a as usize].total_cmp(&g.y[b as usize])) else {
            continue;
        };
        let comp = g.comp[top as usize] as f32;
        let height = (g.y[top as usize] - lo) / span;
        let edge = g.nbr[top as usize][..4].contains(&NONE);
        let mut v = 0.35 + 0.65 * height.sqrt();
        if g.crouch_only(top) {
            v *= 0.55;
        }
        if edge {
            v *= 0.75;
        }
        let s = if comp == 0.0 { 0.35 } else { 0.8 };
        let c = if opt.by_height {
            let y = g.y[top as usize];
            let band = if y.rem_euclid(1.0) < 0.12 { 0.6 } else { 1.0 };
            hsv(
                0.66 * (1.0 - (y / opt.height_span.max(0.1)).clamp(0.0, 1.0)),
                0.85,
                band * if edge { 0.7 } else { 1.0 },
            )
        } else {
            hsv(0.08 + comp * 0.618_034, s, v.min(1.0))
        };
        let (cx, cz) = g.col_centre(col);
        let (px, pz) = to_px(Vec3::new(cx - g.cell * 0.5, 0.0, cz - g.cell * 0.5));
        let (px, pz) = (px.round() as i32, pz.round() as i32);
        for dy in 0..scale as i32 {
            for dx in 0..scale as i32 {
                cv.set(px + dx, pz + dy, c);
            }
        }
    }

    // Barriers.
    for b in scene.barriers.iter().filter(|b| opt.barriers && b.blocks_soldiers()) {
        for k in 0..4 {
            let (p, q) = (b.corners[k], b.corners[(k + 1) % 4]);
            cv.line(to_px(Vec3::new(p[0], 0.0, p[1])), to_px(Vec3::new(q[0], 0.0, q[1])), [150, 60, 200]);
        }
    }

    // Off-mesh links.
    for l in g.off.iter().filter(|_| opt.offmesh) {
        let c = match l.kind {
            StepKind::Drop => [255, 140, 0],
            StepKind::Mantle => [0, 230, 230],
            _ => [255, 0, 255],
        };
        cv.line(to_px(g.pos(l.from)), to_px(g.pos(l.to)), c);
    }

    // Corridor edges, then failed AI links.
    for a in (0..nav.node_count() as u32).filter(|_| opt.corridor) {
        for (b, _) in nav.node_edges(a) {
            cv.line(to_px(nav.node_pos(a)), to_px(nav.node_pos(b)), [60, 200, 90]);
        }
    }
    for (i, _) in nav.report().links_disabled.iter().filter(|_| opt.corridor) {
        let l = &scene.nav.links[*i];
        if let (Some(a), Some(b)) = (scene.nav.walk_point(l.from), scene.nav.walk_point(l.to)) {
            cv.line(to_px(Vec3::from(a)), to_px(Vec3::from(b)), [255, 30, 30]);
        }
    }

    // Cover points.
    for c in nav.covers().iter().filter(|_| opt.covers) {
        let col = if c.height == CoverHeight::High { [30, 60, 255] } else { [120, 190, 255] };
        let p = to_px(c.pos);
        cv.line(p, to_px(c.pos + c.normal * 0.8), col);
        cv.disc(p, 1.0, col);
    }

    // Posts and spawns.
    for cp in scene.command_posts.iter().filter(|_| opt.posts) {
        let col = match cp.team {
            1 => [80, 140, 255],
            2 => [255, 70, 60],
            _ => [255, 255, 255],
        };
        if let Some(v) = &cp.capture
            && let VolumeShape::Box { half_extents: e } = v.shape
        {
            let corners = [[-e[0], 0.0, -e[2]], [e[0], 0.0, -e[2]], [e[0], 0.0, e[2]], [-e[0], 0.0, e[2]]]
                .map(|l| to_px(apply(&v.pose, l)));
            for k in 0..4 {
                cv.line(corners[k], corners[(k + 1) % 4], col);
            }
        }
        let c = to_px(Vec3::from(cp.pose.translation));
        cv.line((c.0 - 6.0, c.1), (c.0 + 6.0, c.1), col);
        cv.line((c.0, c.1 - 6.0), (c.0, c.1 + 6.0), col);
        for s in &cp.spawns {
            cv.disc(to_px(Vec3::from(s.position)), 1.5, [40, 255, 60]);
        }
    }

    // Nodes on top.
    for n in (0..nav.node_count() as u32).filter(|_| opt.corridor) {
        let col = if nav.node_hub(n).is_some() { [255, 255, 255] } else { [255, 230, 0] };
        cv.disc(to_px(nav.node_pos(n)), 2.0, col);
    }

    if let Some(dir) = out.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir).map_err(|e| NavError::Io { path: dir.display().to_string(), source: e })?;
    }
    let io = |e: std::io::Error| NavError::Io { path: out.display().to_string(), source: e };
    let file = std::fs::File::create(out).map_err(io)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let png_err =
        |e: png::EncodingError| NavError::Io { path: out.display().to_string(), source: std::io::Error::other(e) };
    let mut writer = enc.write_header().map_err(png_err)?;
    writer.write_image_data(&cv.px).map_err(png_err)?;
    writer.finish().map_err(png_err)?;
    Ok(())
}
