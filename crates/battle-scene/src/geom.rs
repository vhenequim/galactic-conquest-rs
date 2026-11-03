//! Small geometry helpers over the scene's types: bounds, pose maths, and
//! point and sphere queries against colliders. These are for loading
//! checks, spawn validation and tools; a physics engine does the real
//! collision work at run time.

use crate::{Collider, Heightfield, Pose, Shape};

/// An axis-aligned box in world space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Default for Aabb {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl Aabb {
    /// The empty box (min > max), ready to [`Aabb::grow`].
    pub const EMPTY: Aabb = Aabb { min: [f32::INFINITY; 3], max: [f32::NEG_INFINITY; 3] };

    pub fn new(min: [f32; 3], max: [f32; 3]) -> Self {
        Self { min, max }
    }

    /// The box around `points`; [`Aabb::EMPTY`] when there are none.
    pub fn from_points(points: impl IntoIterator<Item = [f32; 3]>) -> Self {
        let mut b = Self::EMPTY;
        points.into_iter().for_each(|p| b.grow(p));
        b
    }

    pub fn is_empty(&self) -> bool {
        (0..3).any(|i| self.min[i] > self.max[i])
    }

    pub fn grow(&mut self, p: [f32; 3]) {
        for ((lo, hi), v) in self.min.iter_mut().zip(&mut self.max).zip(p) {
            *lo = lo.min(v);
            *hi = hi.max(v);
        }
    }

    /// The smallest box holding both.
    pub fn union(&self, other: &Aabb) -> Aabb {
        Aabb {
            min: std::array::from_fn(|i| self.min[i].min(other.min[i])),
            max: std::array::from_fn(|i| self.max[i].max(other.max[i])),
        }
    }

    /// Grown by `d` on every side.
    pub fn expanded(&self, d: f32) -> Aabb {
        Aabb { min: self.min.map(|v| v - d), max: self.max.map(|v| v + d) }
    }

    pub fn center(&self) -> [f32; 3] {
        std::array::from_fn(|i| (self.min[i] + self.max[i]) * 0.5)
    }

    /// Full size along each axis.
    pub fn size(&self) -> [f32; 3] {
        std::array::from_fn(|i| self.max[i] - self.min[i])
    }

    pub fn contains_point(&self, p: [f32; 3]) -> bool {
        (0..3).all(|i| p[i] >= self.min[i] && p[i] <= self.max[i])
    }

    pub fn intersects(&self, other: &Aabb) -> bool {
        (0..3).all(|i| self.min[i] <= other.max[i] && other.min[i] <= self.max[i])
    }

    /// True when every number is finite (an empty box is not).
    pub fn is_finite(&self) -> bool {
        self.min.iter().chain(&self.max).all(|v| v.is_finite())
    }
}

pub fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}

pub fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

pub fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    a.map(|v| v * s)
}

pub fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn length(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}

/// A world point in the pose's local frame (the rotation must be orthonormal).
pub fn inverse_apply(pose: &Pose, p: [f32; 3]) -> [f32; 3] {
    let d = sub(p, pose.translation);
    let r = &pose.rotation;
    // Transpose times d.
    std::array::from_fn(|j| r[0][j] * d[0] + r[1][j] * d[1] + r[2][j] * d[2])
}

/// Determinant of a pose's rotation.
pub fn determinant(pose: &Pose) -> f32 {
    let m = &pose.rotation;
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

/// True when the rotation is orthonormal with determinant +1 (to `tol`).
pub fn is_rigid(pose: &Pose, tol: f32) -> bool {
    let m = &pose.rotation;
    let cols_ok = (0..3).all(|a| {
        (0..3).all(|b| {
            let d: f32 = (0..3).map(|i| m[i][a] * m[i][b]).sum();
            (d - if a == b { 1.0 } else { 0.0 }).abs() <= tol
        })
    });
    cols_ok && (determinant(pose) - 1.0).abs() <= tol * 3.0
}

/// The rotation as a unit quaternion `[x, y, z, w]` (glTF and most physics
/// engines' order).
pub fn quaternion(pose: &Pose) -> [f32; 4] {
    swbf_assets::collision::quaternion(&swbf_assets::model::Transform {
        rotation: pose.rotation,
        translation: pose.translation,
    })
}

/// A pose from a unit quaternion `[x, y, z, w]` and a translation.
pub fn pose_from_quaternion(q: [f32; 4], translation: [f32; 3]) -> Pose {
    let [x, y, z, w] = q;
    let rotation = [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ];
    Pose { rotation, translation }
}

/// A turn of `yaw` radians about +Y (0 faces +Z, positive toward +X), at
/// `translation`.
pub fn pose_from_yaw(yaw: f32, translation: [f32; 3]) -> Pose {
    let (s, c) = yaw.sin_cos();
    Pose { rotation: [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]], translation }
}

/// Heading of a pose's local +Z about +Y (0 = +Z, positive toward +X).
pub fn yaw(pose: &Pose) -> f32 {
    let f = pose.rotate([0.0, 0.0, 1.0]);
    f[0].atan2(f[2])
}

/// World bounds of a box with half extents `h` placed by `pose`.
pub fn box_aabb(pose: &Pose, h: [f32; 3]) -> Aabb {
    let r = &pose.rotation;
    let ext: [f32; 3] = std::array::from_fn(|i| (0..3).map(|j| r[i][j].abs() * h[j]).sum());
    Aabb { min: sub(pose.translation, ext), max: add(pose.translation, ext) }
}

/// World bounds of a shape placed by `pose`.
pub fn shape_aabb(shape: &Shape, pose: &Pose) -> Aabb {
    match shape {
        Shape::TriMesh { vertices, .. } => Aabb::from_points(vertices.iter().map(|&v| pose.apply(v))),
        Shape::Cuboid { half_extents } => box_aabb(pose, *half_extents),
        Shape::Ball { radius } => {
            let c = pose.translation;
            Aabb { min: c.map(|v| v - radius), max: c.map(|v| v + radius) }
        }
        Shape::Cylinder { half_height, radius } => {
            // The exact bounds of a disc swept along the axis.
            let axis = pose.rotate([0.0, 1.0, 0.0]);
            let ext: [f32; 3] = std::array::from_fn(|i| {
                axis[i].abs() * half_height + radius * (1.0 - axis[i] * axis[i]).max(0.0).sqrt()
            });
            Aabb { min: sub(pose.translation, ext), max: add(pose.translation, ext) }
        }
        Shape::HeightField(h) => {
            let (lo, hi) = h.heights.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), &v| (a.min(v), b.max(v)));
            let size = if h.columns == 0 || h.rows == 0 { [0.0; 2] } else { h.size() };
            Aabb { min: [h.min[0], lo, h.min[1]], max: [h.min[0] + size[0], hi, h.min[1] + size[1]] }
        }
    }
}

/// Ground height of a heightfield at world x, z: bilinear between the four
/// surrounding points, clamped to the edge. 0 for an empty field.
pub fn heightfield_height(h: &Heightfield, x: f32, z: f32) -> f32 {
    if h.columns == 0 || h.rows == 0 || h.heights.len() < h.columns * h.rows || h.cell <= 0.0 {
        return 0.0;
    }
    let fc = ((x - h.min[0]) / h.cell).clamp(0.0, (h.columns - 1) as f32);
    let fr = ((z - h.min[1]) / h.cell).clamp(0.0, (h.rows - 1) as f32);
    let (fc, fr) = (if fc.is_nan() { 0.0 } else { fc }, if fr.is_nan() { 0.0 } else { fr });
    let c = (fc.floor() as usize).min(h.columns.saturating_sub(2));
    let r = (fr.floor() as usize).min(h.rows.saturating_sub(2));
    let (tx, tz) = (fc - c as f32, fr - r as f32);
    let at = |c: usize, r: usize| h.heights[r.min(h.rows - 1) * h.columns + c.min(h.columns - 1)];
    let a = at(c, r) * (1.0 - tx) + at(c + 1, r) * tx;
    let b = at(c, r + 1) * (1.0 - tx) + at(c + 1, r + 1) * tx;
    a * (1.0 - tz) + b * tz
}

/// True when a heightfield has a hole (no ground) at world x, z.
pub fn heightfield_hole(h: &Heightfield, x: f32, z: f32) -> bool {
    if h.cell <= 0.0 || h.columns < 2 || h.rows < 2 {
        return false;
    }
    let (fc, fr) = ((x - h.min[0]) / h.cell, (z - h.min[1]) / h.cell);
    if !(fc >= 0.0 && fr >= 0.0) {
        return false;
    }
    let (c, r) = (fc as usize, fr as usize);
    c + 1 < h.columns && r + 1 < h.rows && h.holes.get(r * (h.columns - 1) + c).copied().unwrap_or(false)
}

/// The point of triangle `abc` nearest to `p` (Ericson, Real-Time Collision
/// Detection, 5.1.5).
pub fn closest_point_on_triangle(p: [f32; 3], a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> [f32; 3] {
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return add(a, scale(ab, v));
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return add(a, scale(ac, w));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return add(b, scale(sub(c, b), w));
    }
    let denom = va + vb + vc;
    if denom.abs() < 1e-20 {
        return a;
    }
    let (v, w) = (vb / denom, vc / denom);
    add(a, add(scale(ab, v), scale(ac, w)))
}

impl Collider {
    /// True when the world point `p` is inside the solid. Primitives are
    /// solid; a heightfield's solid is everything below the ground outside
    /// holes. Triangle meshes have no inside (as in physics engines): the
    /// retail building meshes are single-surface shells with rooms that
    /// soldiers walk through, so "inside the shell" says nothing about being
    /// stuck. Test meshes with [`Collider::overlaps_sphere`].
    pub fn contains_point(&self, p: [f32; 3]) -> bool {
        if !self.aabb.contains_point(p) && !matches!(self.shape, Shape::HeightField(_)) {
            return false;
        }
        let l = inverse_apply(&self.pose, p);
        match &self.shape {
            Shape::Cuboid { half_extents: h } => (0..3).all(|i| l[i].abs() <= h[i]),
            Shape::Ball { radius } => dot(l, l) <= radius * radius,
            Shape::Cylinder { half_height, radius } => l[0].hypot(l[2]) <= *radius && l[1].abs() <= *half_height,
            Shape::HeightField(h) => !heightfield_hole(h, p[0], p[2]) && p[1] < heightfield_height(h, p[0], p[2]),
            Shape::TriMesh { .. } => false,
        }
    }

    /// True when a sphere at world `centre` touches the collider's surface or
    /// lies inside a primitive. Triangle meshes test the surface only (see
    /// [`Collider::contains_point`] for their inside); a heightfield counts
    /// when the sphere dips below the ground.
    pub fn overlaps_sphere(&self, centre: [f32; 3], radius: f32) -> bool {
        if !matches!(self.shape, Shape::HeightField(_)) && !self.aabb.expanded(radius).contains_point(centre) {
            return false;
        }
        let l = inverse_apply(&self.pose, centre);
        match &self.shape {
            Shape::Cuboid { half_extents: h } => {
                let q: [f32; 3] = std::array::from_fn(|i| l[i].clamp(-h[i], h[i]));
                length(sub(l, q)) <= radius
            }
            Shape::Ball { radius: r } => length(l) <= r + radius,
            Shape::Cylinder { half_height, radius: r } => {
                let rad = l[0].hypot(l[2]);
                let dr = (rad - r).max(0.0);
                let dy = (l[1].abs() - half_height).max(0.0);
                dr.hypot(dy) <= radius
            }
            Shape::HeightField(h) => {
                !heightfield_hole(h, centre[0], centre[2])
                    && centre[1] - radius < heightfield_height(h, centre[0], centre[2])
            }
            Shape::TriMesh { vertices, triangles } => {
                let r2 = radius * radius;
                triangles.iter().any(|t| {
                    let (Some(&a), Some(&b), Some(&c)) =
                        (vertices.get(t[0] as usize), vertices.get(t[1] as usize), vertices.get(t[2] as usize))
                    else {
                        return false;
                    };
                    let q = closest_point_on_triangle(l, a, b, c);
                    let d = sub(l, q);
                    dot(d, d) <= r2
                })
            }
        }
    }

    /// True when a standing soldier capsule (feet at `feet`, `radius` wide,
    /// `height` tall) touches the collider, tested with spheres along its
    /// axis, or when its axis starts inside the solid. The lowest sphere
    /// sits `step` above the feet, so the floor under the feet and kerbs a
    /// character controller steps onto do not count.
    pub fn overlaps_capsule(&self, feet: [f32; 3], radius: f32, height: f32, step: f32) -> bool {
        let lo = feet[1] + step.max(0.0) + radius;
        let hi = (feet[1] + height - radius).max(lo);
        let steps = (((hi - lo) / radius).ceil() as usize).clamp(1, 16);
        (0..=steps).any(|i| {
            let y = lo + (hi - lo) * i as f32 / steps as f32;
            self.overlaps_sphere([feet[0], y, feet[2]], radius)
        }) || self.contains_point([feet[0], lo, feet[2]])
    }

    /// The first hit of the ray `origin + t * dir` with `0 <= t <= max_t`,
    /// as `t` (in units of `dir`'s length). A ray that starts inside a
    /// primitive or below the ground hits at 0. Mesh triangles count from
    /// both sides.
    pub fn raycast(&self, origin: [f32; 3], dir: [f32; 3], max_t: f32) -> Option<f32> {
        if max_t.is_nan() || max_t < 0.0 || dot(dir, dir) == 0.0 {
            return None;
        }
        if !matches!(self.shape, Shape::HeightField(_)) && !ray_hits_aabb(&self.aabb, origin, dir, max_t) {
            return None;
        }
        match &self.shape {
            Shape::TriMesh { vertices, triangles } => triangles
                .iter()
                .filter_map(|t| {
                    let v = |i: u32| vertices.get(i as usize).copied();
                    ray_triangle(origin, dir, v(t[0])?, v(t[1])?, v(t[2])?)
                })
                .filter(|&t| t <= max_t)
                .min_by(f32::total_cmp),
            Shape::HeightField(h) => ray_heightfield(h, origin, dir, max_t),
            _ => {
                let (enter, exit) = self.ray_interval(origin, dir)?;
                (exit >= 0.0 && enter <= max_t).then_some(enter.max(0.0))
            }
        }
    }

    /// For primitives: the `t` interval the line `origin + t * dir` spends
    /// inside the solid. `None` for meshes, heightfields and misses.
    pub fn ray_interval(&self, origin: [f32; 3], dir: [f32; 3]) -> Option<(f32, f32)> {
        let o = inverse_apply(&self.pose, origin);
        let r = &self.pose.rotation;
        let d: [f32; 3] = std::array::from_fn(|j| r[0][j] * dir[0] + r[1][j] * dir[1] + r[2][j] * dir[2]);
        // The interval of one axis slab |o + t d| <= h.
        let slab = |o: f32, d: f32, h: f32| -> Option<(f32, f32)> {
            if d.abs() < 1e-12 {
                return (o.abs() <= h).then_some((f32::NEG_INFINITY, f32::INFINITY));
            }
            let (a, b) = ((-h - o) / d, (h - o) / d);
            Some((a.min(b), a.max(b)))
        };
        let both = |a: (f32, f32), b: (f32, f32)| {
            let (lo, hi) = (a.0.max(b.0), a.1.min(b.1));
            (lo <= hi).then_some((lo, hi))
        };
        // The interval inside a sphere or an infinite cylinder: |o + t d|^2 <= r^2.
        let quadric = |o: [f32; 3], d: [f32; 3], r: f32| -> Option<(f32, f32)> {
            let a = dot(d, d);
            let (b, c) = (dot(o, d), dot(o, o) - r * r);
            if a < 1e-12 {
                return (c <= 0.0).then_some((f32::NEG_INFINITY, f32::INFINITY));
            }
            let disc = b * b - a * c;
            if disc < 0.0 {
                return None;
            }
            let s = disc.sqrt();
            Some(((-b - s) / a, (-b + s) / a))
        };
        match &self.shape {
            Shape::Cuboid { half_extents: h } => {
                let x = slab(o[0], d[0], h[0])?;
                let y = slab(o[1], d[1], h[1])?;
                let z = slab(o[2], d[2], h[2])?;
                both(both(x, y)?, z)
            }
            Shape::Ball { radius } => quadric(o, d, *radius),
            Shape::Cylinder { half_height, radius } => {
                let radial = quadric([o[0], 0.0, o[2]], [d[0], 0.0, d[2]], *radius)?;
                both(radial, slab(o[1], d[1], *half_height)?)
            }
            Shape::TriMesh { .. } | Shape::HeightField(_) => None,
        }
    }

    /// Floor heights on the vertical line through world `x, z`: where the
    /// line enters a primitive from above, crosses an upward-facing mesh
    /// triangle (normal within about 78 degrees of +Y), or meets the ground
    /// outside holes. Unsorted.
    pub fn floors_at(&self, x: f32, z: f32) -> Vec<f32> {
        if !matches!(self.shape, Shape::HeightField(_))
            && !(x >= self.aabb.min[0] && x <= self.aabb.max[0] && z >= self.aabb.min[2] && z <= self.aabb.max[2])
        {
            return Vec::new();
        }
        let top = self.aabb.max[1] + 1.0;
        match &self.shape {
            Shape::HeightField(h) => {
                if heightfield_hole(h, x, z) {
                    Vec::new()
                } else {
                    vec![heightfield_height(h, x, z)]
                }
            }
            Shape::TriMesh { vertices, triangles } => triangles
                .iter()
                .filter_map(|t| {
                    let v = |i: u32| vertices.get(i as usize).copied();
                    let (a, b, c) = (v(t[0])?, v(t[1])?, v(t[2])?);
                    let n = cross(sub(b, a), sub(c, a));
                    let len = length(n);
                    if len.is_nan() || len <= 0.0 || n[1].abs() / len < 0.2 {
                        return None;
                    }
                    ray_triangle([x, top, z], [0.0, -1.0, 0.0], a, b, c).map(|t| top - t)
                })
                .collect(),
            _ => self.ray_interval([x, top, z], [0.0, -1.0, 0.0]).map(|(enter, _)| top - enter).into_iter().collect(),
        }
    }
}

/// Does the segment `origin + t * dir`, `0 <= t <= max_t`, touch the box?
fn ray_hits_aabb(b: &Aabb, origin: [f32; 3], dir: [f32; 3], max_t: f32) -> bool {
    let (mut lo, mut hi) = (0.0f32, max_t);
    for i in 0..3 {
        if dir[i].abs() < 1e-12 {
            if origin[i] < b.min[i] || origin[i] > b.max[i] {
                return false;
            }
            continue;
        }
        let (a, c) = ((b.min[i] - origin[i]) / dir[i], (b.max[i] - origin[i]) / dir[i]);
        lo = lo.max(a.min(c));
        hi = hi.min(a.max(c));
        if lo > hi {
            return false;
        }
    }
    true
}

/// The `t >= 0` at which the ray `origin + t * dir` crosses triangle `abc`,
/// from either side (Moller-Trumbore).
pub fn ray_triangle(origin: [f32; 3], dir: [f32; 3], a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> Option<f32> {
    let (e1, e2) = (sub(b, a), sub(c, a));
    let p = cross(dir, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(origin, a);
    let u = dot(s, p) * inv;
    if !(-1e-6..=1.0 + 1e-6).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(dir, q) * inv;
    if v < -1e-6 || u + v > 1.0 + 1e-6 {
        return None;
    }
    let t = dot(e2, q) * inv;
    (t >= 0.0).then_some(t)
}

/// First `t` where the ray goes below a heightfield's ground (outside
/// holes): marched in quarter cells, then refined by bisection.
fn ray_heightfield(h: &Heightfield, origin: [f32; 3], dir: [f32; 3], max_t: f32) -> Option<f32> {
    let below = |t: f32| {
        let p = add(origin, scale(dir, t));
        !heightfield_hole(h, p[0], p[2]) && p[1] <= heightfield_height(h, p[0], p[2])
    };
    if below(0.0) {
        return Some(0.0);
    }
    let step = (h.cell.max(0.01) * 0.25) / length(dir).max(1e-6);
    let mut t0 = 0.0;
    let n = ((max_t / step).ceil() as usize).min(1 << 20);
    for i in 1..=n {
        let t1 = (i as f32 * step).min(max_t);
        if below(t1) {
            let (mut lo, mut hi) = (t0, t1);
            for _ in 0..24 {
                let mid = (lo + hi) / 2.0;
                if below(mid) { hi = mid } else { lo = mid }
            }
            return Some(hi);
        }
        t0 = t1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Blocks, Mask, Owner};

    fn collider(shape: Shape, pose: Pose) -> Collider {
        let aabb = shape_aabb(&shape, &pose);
        Collider { shape, pose, mask: Mask::ALL, blocks: Blocks::ALL, owner: Owner::Arena, name: "t".into(), aabb }
    }

    #[test]
    fn rotated_box_queries() {
        let pose = pose_from_yaw(std::f32::consts::FRAC_PI_4, [10.0, 1.0, 0.0]);
        let c = collider(Shape::Cuboid { half_extents: [2.0, 1.0, 0.5] }, pose);
        assert!(c.contains_point([10.0, 1.0, 0.0]));
        // Along the box's local X (turned 45 degrees toward -Z... see pose_from_yaw).
        let along_x = pose.apply([1.9, 0.0, 0.0]);
        assert!(c.contains_point(along_x));
        assert!(!c.contains_point(pose.apply([0.0, 0.0, 0.7])));
        assert!(c.overlaps_sphere(pose.apply([0.0, 0.0, 0.9]), 0.5));
        assert!(!c.overlaps_sphere(pose.apply([0.0, 0.0, 1.1]), 0.5));
        let a = c.aabb;
        let e = (2.0 + 0.5) * std::f32::consts::FRAC_1_SQRT_2;
        assert!((a.max[0] - 10.0 - e).abs() < 1e-4, "{a:?}");
    }

    #[test]
    fn mesh_surface_queries() {
        // A unit cube as 12 triangles.
        let v: Vec<[f32; 3]> = (0..8).map(|i| [(i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32]).collect();
        let quads = [[0, 1, 3, 2], [4, 6, 7, 5], [0, 4, 5, 1], [2, 3, 7, 6], [0, 2, 6, 4], [1, 5, 7, 3]];
        let tris: Vec<[u32; 3]> = quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
        let closed = collider(Shape::TriMesh { vertices: v.clone(), triangles: tris.clone() }, Pose::IDENTITY);
        // Meshes are surfaces: the middle of the cube is not "inside".
        assert!(!closed.contains_point([0.5, 0.5, 0.5]));
        assert!(!closed.overlaps_sphere([0.5, 0.5, 0.5], 0.3));
        assert!(closed.overlaps_sphere([0.5, 0.5, 0.5], 0.55));
        assert!(closed.overlaps_sphere([1.3, 0.5, 0.5], 0.35));
        assert!(!closed.overlaps_sphere([1.5, 0.5, 0.5], 0.35));
        // Standing on the cube's top face: the floor under the feet does not count.
        assert!(!closed.overlaps_capsule([0.5, 1.0, 0.5], 0.3, 1.8, 0.3));
        assert!(closed.overlaps_capsule([0.5, 0.9, 0.5], 0.3, 1.8, 0.0));
        let _ = tris;
    }

    #[test]
    fn cylinder_and_heightfield() {
        let cyl = collider(Shape::Cylinder { half_height: 1.0, radius: 0.5 }, Pose::at([0.0, 1.0, 0.0]));
        assert!(cyl.contains_point([0.4, 1.9, 0.0]));
        assert!(!cyl.contains_point([0.6, 1.0, 0.0]));
        assert!(cyl.overlaps_capsule([0.0, 0.0, 0.8], 0.4, 1.8, 0.3));
        assert!(!cyl.overlaps_capsule([0.0, 0.0, 1.0], 0.4, 1.8, 0.3));
        let hf = Heightfield {
            columns: 3,
            rows: 3,
            cell: 1.0,
            min: [0.0, 0.0],
            heights: vec![0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0],
            holes: vec![false; 4],
        };
        assert!((heightfield_height(&hf, 1.0, 1.0) - 1.0).abs() < 1e-6);
        assert!((heightfield_height(&hf, 0.5, 1.0) - 0.5).abs() < 1e-6);
        let ground = collider(Shape::HeightField(hf), Pose::IDENTITY);
        assert!(ground.contains_point([1.0, 0.5, 1.0]));
        assert!(!ground.contains_point([1.0, 1.5, 1.0]));
    }

    #[test]
    fn raycasts_and_floors() {
        // A box turned 45 degrees about Z: its top is a ridge at 1 + sqrt(2) * 0.5.
        let (s, c) = std::f32::consts::FRAC_PI_4.sin_cos();
        let pose = Pose { rotation: [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]], translation: [0.0, 1.0, 0.0] };
        let b = collider(Shape::Cuboid { half_extents: [0.5, 0.5, 2.0] }, pose);
        let ridge = 1.0 + std::f32::consts::SQRT_2 * 0.5;
        let f = b.floors_at(0.0, 0.0);
        assert_eq!(f.len(), 1);
        assert!((f[0] - ridge).abs() < 1e-4, "{f:?}");
        let t = b.raycast([-5.0, 1.0, 0.0], [1.0, 0.0, 0.0], 10.0).unwrap();
        assert!((t - (5.0 - std::f32::consts::SQRT_2 * 0.5)).abs() < 1e-4, "{t}");
        assert_eq!(b.raycast([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], 10.0), Some(0.0));
        assert_eq!(b.raycast([-5.0, 1.0, 0.0], [-1.0, 0.0, 0.0], 10.0), None);
        let ball = collider(Shape::Ball { radius: 1.0 }, Pose::at([0.0, 5.0, 0.0]));
        assert!((ball.raycast([0.0, 10.0, 0.0], [0.0, -1.0, 0.0], 20.0).unwrap() - 4.0).abs() < 1e-5);
        let cyl = collider(Shape::Cylinder { half_height: 1.0, radius: 0.5 }, Pose::at([3.0, 1.0, 0.0]));
        assert!((cyl.raycast([0.0, 0.5, 0.0], [1.0, 0.0, 0.0], 9.0).unwrap() - 2.5).abs() < 1e-5);
        assert!((cyl.floors_at(3.2, 0.1)[0] - 2.0).abs() < 1e-5);
        // A floor quad of a mesh at y = 0.5, and a wall it ignores.
        let v = vec![
            [-1.0, 0.5, -1.0],
            [1.0, 0.5, -1.0],
            [1.0, 0.5, 1.0],
            [-1.0, 0.5, 1.0],
            [0.0, 0.0, 0.0],
            [0.0, 2.0, 0.0],
        ];
        let m =
            collider(Shape::TriMesh { vertices: v, triangles: vec![[0, 2, 1], [0, 3, 2], [4, 5, 1]] }, Pose::IDENTITY);
        assert_eq!(m.floors_at(0.2, 0.3), vec![0.5]);
        assert!((m.raycast([0.2, 3.0, 0.3], [0.0, -1.0, 0.0], 5.0).unwrap() - 2.5).abs() < 1e-5);
        // Ground.
        let hf = Heightfield {
            columns: 2,
            rows: 2,
            cell: 10.0,
            min: [-5.0, -5.0],
            heights: vec![1.0; 4],
            holes: vec![false],
        };
        let g = collider(Shape::HeightField(hf), Pose::IDENTITY);
        let t = g.raycast([0.0, 3.0, 0.0], [0.6, -0.8, 0.0], 10.0).unwrap();
        assert!((t - 2.5).abs() < 1e-3, "{t}");
        assert_eq!(g.floors_at(1.0, 1.0), vec![1.0]);
    }

    #[test]
    fn quaternion_round_trip() {
        let p = pose_from_yaw(0.8, [1.0, 2.0, 3.0]);
        let q = quaternion(&p);
        let back = pose_from_quaternion(q, p.translation);
        for i in 0..3 {
            for j in 0..3 {
                assert!((back.rotation[i][j] - p.rotation[i][j]).abs() < 1e-5);
            }
        }
        assert!((yaw(&p) - 0.8).abs() < 1e-5);
        assert!(is_rigid(&p, 1e-4));
    }
}
