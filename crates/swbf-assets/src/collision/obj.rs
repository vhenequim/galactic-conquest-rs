//! Wavefront OBJ export of a [`ModelCollision`].
//!
//! One `g` group per shape, named `<source>_<name>_<mask letters>` (for
//! example `prim_p_-so-cube_so`), in model space (right-handed, +Y up, as
//! the glTF export). Primitives are tessellated; spheres and cylinders with
//! 16 segments around.

use std::fmt::Write as _;

use super::{ModelCollision, Source};

/// The OBJ text for every shape of `mc`.
pub fn export(mc: &ModelCollision) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# collision of {} ({} shapes), right-handed +Y up", mc.model, mc.shapes.len());
    let mut base = 1usize;
    for s in &mc.shapes {
        let (verts, tris) = s.tessellate(16);
        let source = match s.source {
            Source::Mesh => "mesh",
            Source::Primitive => "prim",
        };
        let name: String = s.name.chars().map(|c| if c.is_ascii_graphic() && c != '#' { c } else { '_' }).collect();
        let _ = writeln!(out, "g {source}_{name}_{}", s.mask.letters());
        for p in &verts {
            let _ = writeln!(out, "v {} {} {}", p[0], p[1], p[2]);
        }
        for t in &tris {
            let [a, b, c] = t.map(|i| base + i as usize);
            let _ = writeln!(out, "f {a} {b} {c}");
        }
        base += verts.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::{ColliderShape, CollisionShape, Mask};
    use super::*;
    use crate::model::Transform;

    #[test]
    fn writes_groups_and_one_based_faces() {
        let shape = CollisionShape {
            name: "p_box".into(),
            source: Source::Primitive,
            node: "root".into(),
            stored_mask: None,
            mask: Mask::SOLDIER,
            pose: Transform::IDENTITY,
            shape: ColliderShape::Cuboid { half_extents: [1.0, 2.0, 3.0] },
        };
        let mc = ModelCollision { model: "m".into(), shapes: vec![shape.clone(), shape], warnings: vec![] };
        let text = export(&mc);
        assert_eq!(text.matches("\ng prim_p_box_s\n").count(), 2);
        assert_eq!(text.lines().filter(|l| l.starts_with("v ")).count(), 16);
        assert!(text.contains("\nf 9 "), "second box indices start at 9");
        assert!(!text.contains("f 0 "));
    }
}
