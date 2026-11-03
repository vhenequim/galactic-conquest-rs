//! Software preview of a model's render mesh next to its collision.
//!
//! [`render`] draws a grid of square cells: one row per view (three-quarter,
//! front, top) and three columns: the render mesh (grey), the collision
//! shapes (mesh orange, soldier-blocking primitives cyan, other primitives
//! magenta) and the render mesh with the collision drawn over it as
//! wireframe. Orthographic, flat shaded, z-buffered, in model space (the
//! glTF orientation); every cell of a row shares one framing, so the columns
//! line up.

use super::{ModelCollision, Source};
use crate::model::gltf::to_gltf_space;
use crate::model::{Model, Skeleton};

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
    if l > 0.0 { a.map(|x| x / l) } else { a }
}

/// Screen right, screen up, toward the viewer.
type View = [V3; 3];

fn views() -> [View; 3] {
    let (yaw, pitch) = (35f32.to_radians(), 30f32.to_radians());
    let toward = [yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos()];
    let right = normalize(cross([0.0, 1.0, 0.0], toward));
    [
        [right, cross(toward, right), toward],
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]],
    ]
}

const BACKGROUND: [u8; 3] = [28, 30, 36];
const GREY: [f32; 3] = [0.8, 0.8, 0.78];
const MESH: [f32; 3] = [1.0, 0.6, 0.2];
const SOLDIER_PRIM: [f32; 3] = [0.3, 0.9, 1.0];
const OTHER_PRIM: [f32; 3] = [0.95, 0.35, 0.9];

struct Tri {
    p: [V3; 3],
    color: [f32; 3],
}

/// An RGB8 image, row-major, top row first.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// Render the preview grid with `cell` x `cell` pixel cells. `model` is the
/// render mesh, when there is one.
pub fn render(model: Option<(&Model, Option<&Skeleton>)>, mc: &ModelCollision, cell: u32) -> Image {
    let cell = cell.clamp(16, 2048) as usize;
    let (width, height) = (cell * 3, cell * 3);
    let mut rgb = vec![0u8; width * height * 3];
    for px in rgb.as_chunks_mut::<3>().0 {
        *px = BACKGROUND;
    }
    let mut render_tris = Vec::new();
    if let Some((m, skel)) = model {
        for (s, p) in m.segments.iter().zip(m.posed(skel)) {
            for t in s.indices.as_chunks::<3>().0 {
                let get = |i: u32| p.positions.get(i as usize).map(|&v| to_gltf_space(v));
                if let (Some(a), Some(b), Some(c)) = (get(t[0]), get(t[2]), get(t[1])) {
                    render_tris.push(Tri { p: [a, b, c], color: GREY });
                }
            }
        }
    }
    let mut coll_tris = Vec::new();
    for s in &mc.shapes {
        let color = match s.source {
            Source::Mesh => MESH,
            Source::Primitive if s.mask.contains(super::Mask::SOLDIER) => SOLDIER_PRIM,
            Source::Primitive => OTHER_PRIM,
        };
        let (v, t) = s.tessellate(16);
        for tri in t {
            if let [Some(&a), Some(&b), Some(&c)] = tri.map(|i| v.get(i as usize)) {
                coll_tris.push(Tri { p: [a, b, c], color });
            }
        }
    }
    for (row, view) in views().iter().enumerate() {
        let frame = Frame::fit(view, render_tris.iter().chain(&coll_tris), cell);
        let mut canvas = Canvas { rgb: &mut rgb, stride: width, cell, ox: 0, oy: row * cell };
        canvas.fill(&frame, view, &render_tris);
        canvas.ox = cell;
        canvas.fill(&frame, view, &coll_tris);
        canvas.ox = 2 * cell;
        canvas.fill(&frame, view, &render_tris);
        canvas.wire(&frame, view, &coll_tris);
    }
    Image { width: width as u32, height: height as u32, rgb }
}

/// Orthographic framing of one row.
struct Frame {
    center: [f32; 2],
    scale: f32,
    half: f32,
}

impl Frame {
    fn fit<'a>(view: &View, tris: impl Iterator<Item = &'a Tri>, cell: usize) -> Frame {
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for t in tris {
            for &p in &t.p {
                for i in 0..2 {
                    let q = dot(p, view[i]);
                    lo[i] = lo[i].min(q);
                    hi[i] = hi[i].max(q);
                }
            }
        }
        if lo[0] > hi[0] {
            return Frame { center: [0.0; 2], scale: 1.0, half: cell as f32 * 0.5 };
        }
        let span = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1e-6);
        Frame {
            center: [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5],
            scale: (cell as f32 - 8.0) / span,
            half: cell as f32 * 0.5,
        }
    }

    fn to_px(&self, view: &View, p: V3) -> V3 {
        let q = [dot(p, view[0]), dot(p, view[1]), dot(p, view[2])];
        [self.half + (q[0] - self.center[0]) * self.scale, self.half - (q[1] - self.center[1]) * self.scale, q[2]]
    }
}

struct Canvas<'a> {
    rgb: &'a mut [u8],
    stride: usize,
    cell: usize,
    ox: usize,
    oy: usize,
}

impl Canvas<'_> {
    fn put(&mut self, x: usize, y: usize, c: [u8; 3]) {
        let i = ((self.oy + y) * self.stride + self.ox + x) * 3;
        self.rgb[i..i + 3].copy_from_slice(&c);
    }

    fn fill(&mut self, frame: &Frame, view: &View, tris: &[Tri]) {
        let cell = self.cell;
        let light = normalize([0.4, 0.6, 0.7]);
        let mut depth = vec![f32::NEG_INFINITY; cell * cell];
        for t in tris {
            let [a, b, c] = t.p.map(|p| frame.to_px(view, p));
            let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            if area.abs() < 1e-9 {
                continue;
            }
            let n = normalize(cross(sub(t.p[1], t.p[0]), sub(t.p[2], t.p[0])));
            let nv = [dot(n, view[0]), dot(n, view[1]), dot(n, view[2])];
            let lit = 0.3 + 0.7 * dot(nv, light).abs();
            let color = t.color.map(|c| (c * lit * 255.0).clamp(0.0, 255.0) as u8);
            let x0 = a[0].min(b[0]).min(c[0]).floor().max(0.0) as usize;
            let x1 = (a[0].max(b[0]).max(c[0]).ceil().max(0.0) as usize).min(cell - 1);
            let y0 = a[1].min(b[1]).min(c[1]).floor().max(0.0) as usize;
            let y1 = (a[1].max(b[1]).max(c[1]).ceil().max(0.0) as usize).min(cell - 1);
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
                        self.put(x, y, color);
                    }
                }
            }
        }
    }

    fn wire(&mut self, frame: &Frame, view: &View, tris: &[Tri]) {
        for t in tris {
            let color = t.color.map(|c| (c * 255.0) as u8);
            let px = t.p.map(|p| frame.to_px(view, p));
            for (a, b) in [(px[0], px[1]), (px[1], px[2]), (px[2], px[0])] {
                self.line(a, b, color);
            }
        }
    }

    fn line(&mut self, a: V3, b: V3, color: [u8; 3]) {
        let steps = (b[0] - a[0]).abs().max((b[1] - a[1]).abs()).ceil().min(4096.0) as usize + 1;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let (x, y) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
            if x >= 0.0 && y >= 0.0 && (x as usize) < self.cell && (y as usize) < self.cell {
                self.put(x as usize, y as usize, color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{ColliderShape, CollisionShape, Mask};
    use super::*;
    use crate::model::Transform;

    #[test]
    fn draws_collision_column() {
        let shape = CollisionShape {
            name: "p".into(),
            source: Source::Primitive,
            node: String::new(),
            stored_mask: None,
            mask: Mask::SOLDIER,
            pose: Transform::IDENTITY,
            shape: ColliderShape::Cuboid { half_extents: [1.0; 3] },
        };
        let mc = ModelCollision { model: "m".into(), shapes: vec![shape], warnings: vec![] };
        let img = render(None, &mc, 64);
        assert_eq!(img.rgb.len(), 192 * 192 * 3);
        // Center of the collision cell of the first row is covered.
        let i = (32 * 192 + 64 + 32) * 3;
        assert_ne!(&img.rgb[i..i + 3], &BACKGROUND);
        // The render column stays empty without a model.
        let j = (32 * 192 + 32) * 3;
        assert_eq!(&img.rgb[j..j + 3], &BACKGROUND);
    }
}
