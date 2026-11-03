//! Small vector, quaternion and rigid-transform helpers.
//!
//! Quaternions are `[x, y, z, w]` (the glTF and Bevy order), Hamilton
//! product, rotating column vectors (`v' = q v q*`), the same convention as
//! `swbf_assets::anim::quat_to_transform`. Matrices are column-major
//! `[[f32; 4]; 4]` (`m[column][row]`), the layout of glTF inverse bind
//! matrices and of Bevy's `Mat4::from_cols_array_2d`.

/// A 3D vector.
pub type Vec3 = [f32; 3];
/// A unit quaternion `[x, y, z, w]`.
pub type Quat = [f32; 4];
/// A column-major 4x4 matrix (`m[column][row]`).
pub type Mat4 = [[f32; 4]; 4];

/// The identity rotation.
pub const QUAT_IDENTITY: Quat = [0.0, 0.0, 0.0, 1.0];

pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn scale(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn length(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}

pub fn lerp3(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// `a` scaled to unit length, or `fallback` when it is (nearly) zero or not finite.
pub fn normalize_or(a: Vec3, fallback: Vec3) -> Vec3 {
    let l = length(a);
    if l > 1e-9 && l.is_finite() { scale(a, 1.0 / l) } else { fallback }
}

pub fn finite3(a: Vec3) -> bool {
    a.iter().all(|x| x.is_finite())
}

/// Hamilton product `a * b` (apply `b` first, then `a`).
pub fn qmul(a: Quat, b: Quat) -> Quat {
    let [ax, ay, az, aw] = a;
    let [bx, by, bz, bw] = b;
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

/// The inverse of a unit quaternion.
pub fn qconj(q: Quat) -> Quat {
    [-q[0], -q[1], -q[2], q[3]]
}

/// Rotate a vector by a unit quaternion.
pub fn qrotate(q: Quat, v: Vec3) -> Vec3 {
    let u = [q[0], q[1], q[2]];
    let t = scale(cross(u, v), 2.0);
    add(add(v, scale(t, q[3])), cross(u, t))
}

/// `q` scaled to unit length; the identity when it is degenerate.
pub fn qnormalize(q: Quat) -> Quat {
    let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if l > 1e-6 && l.is_finite() { q.map(|x| x / l) } else { QUAT_IDENTITY }
}

pub fn qdot(a: Quat, b: Quat) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]
}

/// Normalized linear blend along the shorter arc.
pub fn qnlerp(a: Quat, b: Quat, t: f32) -> Quat {
    let s = if qdot(a, b) < 0.0 { -1.0 } else { 1.0 };
    qnormalize(std::array::from_fn(|i| a[i] + (s * b[i] - a[i]) * t))
}

/// Rotation of `angle` radians about a unit `axis`.
pub fn qaxis_angle(axis: Vec3, angle: f32) -> Quat {
    let (s, c) = (angle * 0.5).sin_cos();
    [axis[0] * s, axis[1] * s, axis[2] * s, c]
}

/// The shortest rotation taking unit vector `from` to unit vector `to`.
pub fn qfrom_to(from: Vec3, to: Vec3) -> Quat {
    let d = dot(from, to);
    if d < -0.999_999 {
        // Opposite: any perpendicular axis.
        let axis = normalize_or(cross([1.0, 0.0, 0.0], from), [0.0, 0.0, 1.0]);
        let axis = if length(cross([1.0, 0.0, 0.0], from)) < 1e-3 {
            normalize_or(cross([0.0, 1.0, 0.0], from), [0.0, 0.0, 1.0])
        } else {
            axis
        };
        return qaxis_angle(axis, std::f32::consts::PI);
    }
    let c = cross(from, to);
    qnormalize([c[0], c[1], c[2], 1.0 + d])
}

/// The rotation angle of a unit quaternion, in `[0, pi]`.
pub fn qangle(q: Quat) -> f32 {
    2.0 * q[3].abs().clamp(0.0, 1.0).acos()
}

/// `q` raised to the power `t` (a fraction of its rotation), shorter arc.
pub fn qscale(q: Quat, t: f32) -> Quat {
    qnlerp(QUAT_IDENTITY, q, t)
}

/// Rotation matrix rows (`p' = R p`) of a unit quaternion.
pub fn qto_rows(q: Quat) -> [[f32; 3]; 3] {
    let [x, y, z, w] = q;
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ]
}

/// A unit quaternion from rotation matrix rows (`p' = R p`).
pub fn qfrom_rows(m: [[f32; 3]; 3]) -> Quat {
    let tr = m[0][0] + m[1][1] + m[2][2];
    let q = if tr > 0.0 {
        let s = (tr + 1.0).sqrt() * 2.0;
        [(m[2][1] - m[1][2]) / s, (m[0][2] - m[2][0]) / s, (m[1][0] - m[0][1]) / s, 0.25 * s]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).max(0.0).sqrt() * 2.0;
        [0.25 * s, (m[0][1] + m[1][0]) / s, (m[0][2] + m[2][0]) / s, (m[2][1] - m[1][2]) / s]
    } else if m[1][1] > m[2][2] {
        let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).max(0.0).sqrt() * 2.0;
        [(m[0][1] + m[1][0]) / s, 0.25 * s, (m[1][2] + m[2][1]) / s, (m[0][2] - m[2][0]) / s]
    } else {
        let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).max(0.0).sqrt() * 2.0;
        [(m[0][2] + m[2][0]) / s, (m[1][2] + m[2][1]) / s, 0.25 * s, (m[1][0] - m[0][1]) / s]
    };
    qnormalize(q)
}

/// Wrap an angle to `(-pi, pi]`.
pub fn wrap_angle(a: f32) -> f32 {
    if !a.is_finite() {
        return 0.0;
    }
    let tau = std::f32::consts::TAU;
    let mut x = a.rem_euclid(tau);
    if x > std::f32::consts::PI {
        x -= tau;
    }
    x
}

/// A rigid transform: rotate, then translate (`p' = R p + t`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Xform {
    pub rotation: Quat,
    pub translation: Vec3,
}

impl Default for Xform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Xform {
    pub const IDENTITY: Self = Self { rotation: QUAT_IDENTITY, translation: [0.0; 3] };

    pub fn new(rotation: Quat, translation: Vec3) -> Self {
        Self { rotation, translation }
    }

    pub fn apply(&self, p: Vec3) -> Vec3 {
        add(qrotate(self.rotation, p), self.translation)
    }

    pub fn rotate(&self, v: Vec3) -> Vec3 {
        qrotate(self.rotation, v)
    }

    /// `self * local`: `local` first, then `self` (a child inside this frame).
    pub fn then(&self, local: &Xform) -> Xform {
        Xform { rotation: qnormalize(qmul(self.rotation, local.rotation)), translation: self.apply(local.translation) }
    }

    pub fn inverse(&self) -> Xform {
        let r = qconj(self.rotation);
        Xform { rotation: r, translation: qrotate(r, scale(self.translation, -1.0)) }
    }

    /// Blend towards `other` by `t` (nlerp rotation, lerp translation).
    pub fn lerp(&self, other: &Xform, t: f32) -> Xform {
        Xform {
            rotation: qnlerp(self.rotation, other.rotation, t),
            translation: lerp3(self.translation, other.translation, t),
        }
    }

    pub fn is_finite(&self) -> bool {
        self.rotation.iter().all(|x| x.is_finite()) && finite3(self.translation)
    }

    /// As a column-major matrix.
    pub fn to_mat4(&self) -> Mat4 {
        let r = qto_rows(self.rotation);
        let t = self.translation;
        [
            [r[0][0], r[1][0], r[2][0], 0.0],
            [r[0][1], r[1][1], r[2][1], 0.0],
            [r[0][2], r[1][2], r[2][2], 0.0],
            [t[0], t[1], t[2], 1.0],
        ]
    }

    /// As a [`gc_scene::Pose`] (row-major rotation).
    pub fn to_pose(&self) -> gc_scene::Pose {
        gc_scene::Pose { rotation: qto_rows(self.rotation), translation: self.translation }
    }

    /// From a [`gc_scene::Pose`]; the rotation is re-orthonormalized through a quaternion.
    pub fn from_pose(p: &gc_scene::Pose) -> Xform {
        Xform { rotation: qfrom_rows(p.rotation), translation: p.translation }
    }
}

/// `a * b` for column-major matrices.
pub fn mat4_mul(a: &Mat4, b: &Mat4) -> Mat4 {
    std::array::from_fn(|c| std::array::from_fn(|r| (0..4).map(|k| a[k][r] * b[c][k]).sum()))
}

/// Transform a point by a column-major matrix (w = 1).
pub fn mat4_point(m: &Mat4, p: Vec3) -> Vec3 {
    std::array::from_fn(|r| m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5)
    }

    #[test]
    fn quaternion_basics() {
        let q = qaxis_angle([0.0, 1.0, 0.0], std::f32::consts::FRAC_PI_2);
        // +90 degrees about +Y takes +Z to +X.
        assert!(close(qrotate(q, [0.0, 0.0, 1.0]), [1.0, 0.0, 0.0]));
        let rows = qto_rows(q);
        assert!(close(qrotate(qfrom_rows(rows), [0.3, -0.2, 0.9]), qrotate(q, [0.3, -0.2, 0.9])));
        let r = qfrom_to([1.0, 0.0, 0.0], [0.0, 0.0, -1.0]);
        assert!(close(qrotate(r, [1.0, 0.0, 0.0]), [0.0, 0.0, -1.0]));
        let r = qfrom_to([1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]);
        assert!(close(qrotate(r, [1.0, 0.0, 0.0]), [-1.0, 0.0, 0.0]));
        assert!((wrap_angle(3.0 * std::f32::consts::PI) - std::f32::consts::PI).abs() < 1e-5);
    }

    #[test]
    fn transforms_compose_and_invert() {
        let a = Xform::new(qaxis_angle([0.0, 0.0, 1.0], 0.7), [1.0, 2.0, 3.0]);
        let b = Xform::new(qaxis_angle([1.0, 0.0, 0.0], -0.4), [-0.5, 0.0, 0.25]);
        let p = [0.3, 0.1, -0.7];
        assert!(close(a.then(&b).apply(p), a.apply(b.apply(p))));
        assert!(close(a.inverse().apply(a.apply(p)), p));
        let m = mat4_mul(&a.to_mat4(), &b.to_mat4());
        assert!(close(mat4_point(&m, p), a.apply(b.apply(p))));
        let pose = a.to_pose();
        assert!(close(pose.apply(p), a.apply(p)));
        assert!(close(Xform::from_pose(&pose).apply(p), a.apply(p)));
    }
}
