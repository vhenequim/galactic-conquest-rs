//! Tiny software rasterizer for eyeballing decoded geometry.
//!
//! [`render`] draws a model four times into a square RGB image: front (top
//! left), right side (top right), top (bottom left) and a three-quarter view
//! (bottom right). Orthographic, flat shaded, z-buffered, in glTF space (the
//! same orientation a glTF viewer shows). Each segment gets its own tint;
//! back faces are drawn red, so inverted winding stands out.

use super::{Model, Skeleton};

type V3 = [f32; 3];

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn normalize(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l > 0.0 { [a[0] / l, a[1] / l, a[2] / l] } else { a }
}

/// A view basis: screen right, screen up, toward the viewer.
struct View {
    right: V3,
    up: V3,
    toward: V3,
}

fn views() -> [View; 4] {
    let (yaw, pitch) = (35f32.to_radians(), 25f32.to_radians());
    // Three-quarter: orbit the camera around +Y, then raise it.
    let toward = [yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos()];
    let right = normalize(cross([0.0, 1.0, 0.0], toward));
    let up = cross(toward, right);
    [
        View { right: [1.0, 0.0, 0.0], up: [0.0, 1.0, 0.0], toward: [0.0, 0.0, 1.0] },
        // From the model's right (-X, as it faces +Z), so it faces screen right.
        View { right: [0.0, 0.0, 1.0], up: [0.0, 1.0, 0.0], toward: [-1.0, 0.0, 0.0] },
        View { right: [1.0, 0.0, 0.0], up: [0.0, 0.0, -1.0], toward: [0.0, 1.0, 0.0] },
        View { right, up, toward },
    ]
}

const PALETTE: [[f32; 3]; 6] = [
    [0.85, 0.85, 0.80],
    [0.55, 0.75, 0.95],
    [0.60, 0.90, 0.60],
    [0.95, 0.80, 0.45],
    [0.80, 0.60, 0.95],
    [0.50, 0.90, 0.90],
];

/// Render `size` x `size` RGB8 pixels (row-major, top row first).
pub fn render(model: &Model, skel: Option<&Skeleton>, size: u32) -> Vec<u8> {
    let size = size.max(2) as usize;
    let mut rgb = vec![0u8; size * size * 3];
    for px in rgb.as_chunks_mut::<3>().0 {
        *px = [28, 30, 36];
    }
    let posed = model.posed(skel);
    let tris: Vec<(usize, [V3; 3])> = model
        .segments
        .iter()
        .zip(&posed)
        .enumerate()
        .flat_map(|(si, (s, p))| {
            s.indices.as_chunks::<3>().0.iter().filter_map(move |t| {
                let get = |i: u32| p.positions.get(i as usize).copied();
                // Stored winding, as the exporter writes it.
                Some((si, [get(t[0])?, get(t[1])?, get(t[2])?]))
            })
        })
        .collect();
    let cell = size / 2;
    for (vi, view) in views().iter().enumerate() {
        let (ox, oy) = ((vi % 2) * cell, (vi / 2) * cell);
        draw_view(&mut rgb, size, ox, oy, cell, view, &tris);
    }
    rgb
}

fn draw_view(rgb: &mut [u8], stride: usize, ox: usize, oy: usize, cell: usize, view: &View, tris: &[(usize, [V3; 3])]) {
    let project = |p: V3| [dot(p, view.right), dot(p, view.up), dot(p, view.toward)];
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for (_, t) in tris {
        for &p in t {
            let q = project(p);
            for i in 0..2 {
                lo[i] = lo[i].min(q[i]);
                hi[i] = hi[i].max(q[i]);
            }
        }
    }
    if lo[0] > hi[0] {
        return;
    }
    let span = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1e-6);
    let scale = (cell as f32 - 8.0) / span;
    let center = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
    let half = cell as f32 * 0.5;
    let to_px = |q: V3| [half + (q[0] - center[0]) * scale, half - (q[1] - center[1]) * scale, q[2]];
    let light = normalize([0.4, 0.6, 0.7]);
    let mut depth = vec![f32::NEG_INFINITY; cell * cell];
    for &(si, t) in tris {
        let [a, b, c] = t.map(|p| to_px(project(p)));
        // Signed area in screen space (y down): negative = counter-clockwise
        // on screen = front facing.
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if area.abs() < 1e-9 {
            continue;
        }
        let front = area < 0.0;
        let n = normalize(cross(sub(t[1], t[0]), sub(t[2], t[0])));
        let nv = [dot(n, view.right), dot(n, view.up), dot(n, view.toward)];
        let lit = 0.25 + 0.75 * dot(nv, light).abs();
        let base = if front { PALETTE[si % PALETTE.len()] } else { [0.9, 0.2, 0.2] };
        let color = base.map(|c| (c * lit * 255.0).clamp(0.0, 255.0) as u8);
        let x0 = a[0].min(b[0]).min(c[0]).floor().max(0.0) as usize;
        let x1 = (a[0].max(b[0]).max(c[0]).ceil() as usize).min(cell - 1);
        let y0 = a[1].min(b[1]).min(c[1]).floor().max(0.0) as usize;
        let y1 = (a[1].max(b[1]).max(c[1]).ceil() as usize).min(cell - 1);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                let w0 = ((b[0] - p[0]) * (c[1] - p[1]) - (b[1] - p[1]) * (c[0] - p[0])) / area;
                let w1 = ((c[0] - p[0]) * (a[1] - p[1]) - (c[1] - p[1]) * (a[0] - p[0])) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let z = w0 * a[2] + w1 * b[2] + w2 * c[2];
                let d = &mut depth[y * cell + x];
                if z > *d {
                    *d = z;
                    let i = ((oy + y) * stride + ox + x) * 3;
                    rgb[i..i + 3].copy_from_slice(&color);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Segment;
    use super::*;

    #[test]
    fn draws_something() {
        let seg = Segment {
            positions: vec![[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            ..Default::default()
        };
        let m = Model { segments: vec![seg], ..Default::default() };
        let img = render(&m, None, 64);
        assert_eq!(img.len(), 64 * 64 * 3);
        // Center of the front view is covered by the triangle.
        let i = (16 * 64 + 16) * 3;
        assert_ne!(&img[i..i + 3], &[28, 30, 36]);
    }
}
