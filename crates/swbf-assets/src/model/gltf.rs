//! glTF 2.0 export (`.gltf` JSON plus one `.bin` buffer).
//!
//! The engine's space is left-handed, +Y up, +Z forward (inferred: index
//! order agrees with the vertex normals under a right-handed cross product,
//! which renders clockwise on screen, Direct3D's default front face). glTF is
//! right-handed, +Y up, with assets facing +Z. Export mirrors X
//! ([`to_gltf_space`]) and reverses triangle winding, so front faces are
//! counter-clockwise, the model is not mirrored and still faces +Z.
//!
//! Layout: one material per segment whose base color texture points at
//! `../textures/<stem>.png`, where `<stem>` is [`crate::texture::file_stem`]
//! (the texture exporter's naming),
//! one mesh primitive per segment. With a skeleton, every `skel` node becomes
//! a glTF node and rigid segments hang from their `BNAM` node; skinned
//! segments are posed into model space and hang from the root. Skinning
//! itself (joints, weights) is not exported.

use std::collections::HashMap;
use std::fmt::Write as _;

use super::{Error, Model, Result, Segment, Skeleton, Transform, material_flags};

/// Convert a point or direction from engine space to glTF space.
pub fn to_gltf_space(p: [f32; 3]) -> [f32; 3] {
    [-p[0], p[1], p[2]]
}

/// A file name stem for a model: lowercased, other ASCII outside
/// `[a-z0-9_.-]` replaced by `_`, and each byte of a non-ASCII character
/// written as `~xx` hex so names that differ only outside ASCII stay distinct.
pub fn file_stem(name: &str) -> String {
    let mut s = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' {
            s.push(c.to_ascii_lowercase());
        } else if c.is_ascii() {
            s.push('_');
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                let _ = write!(s, "~{b:02x}");
            }
        }
    }
    if s.is_empty() { "unnamed".to_owned() } else { s }
}

/// The relative URI a material uses for a texture: the texture exporter's
/// file name ([`crate::texture::file_stem`]), percent-encoded.
pub fn texture_uri(texture: &str) -> String {
    let mut out = String::from("../textures/");
    for b in crate::texture::file_stem(texture).bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out.push_str(".png");
    out
}

const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;
const FLOAT: u32 = 5126;
const UNSIGNED_BYTE: u32 = 5121;
const UNSIGNED_SHORT: u32 = 5123;
const UNSIGNED_INT: u32 = 5125;

/// A buffer view, as written.
#[derive(Debug, Clone)]
pub struct View {
    pub offset: usize,
    pub length: usize,
    pub target: u32,
}

/// An accessor, as written.
#[derive(Debug, Clone)]
pub struct Accessor {
    pub view: usize,
    pub component: u32,
    pub normalized: bool,
    pub count: usize,
    /// `SCALAR`, `VEC2`, `VEC3` or `VEC4`.
    pub kind: &'static str,
    pub min: Vec<f64>,
    pub max: Vec<f64>,
}

impl Accessor {
    fn components(&self) -> usize {
        match self.kind {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            _ => 4,
        }
    }

    fn component_size(&self) -> usize {
        match self.component {
            UNSIGNED_BYTE => 1,
            UNSIGNED_SHORT => 2,
            _ => 4,
        }
    }
}

/// The binary side of an export: views and accessors over `bin`.
#[derive(Debug, Default)]
pub struct Buffers {
    pub bin: Vec<u8>,
    pub views: Vec<View>,
    pub accessors: Vec<Accessor>,
}

impl Buffers {
    fn view(&mut self, bytes: &[u8], target: u32) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        self.views.push(View { offset: self.bin.len(), length: bytes.len(), target });
        self.bin.extend_from_slice(bytes);
        self.views.len() - 1
    }

    fn floats<const N: usize>(&mut self, data: &[[f32; N]], kind: &'static str, bounds: bool) -> usize {
        let bytes: Vec<u8> = data.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
        let view = self.view(&bytes, ARRAY_BUFFER);
        let (mut min, mut max) = (vec![f64::INFINITY; N], vec![f64::NEG_INFINITY; N]);
        if bounds {
            for v in data {
                for ((lo, hi), &x) in min.iter_mut().zip(&mut max).zip(v) {
                    *lo = lo.min(f64::from(x));
                    *hi = hi.max(f64::from(x));
                }
            }
        } else {
            (min, max) = (Vec::new(), Vec::new());
        }
        self.push(Accessor { view, component: FLOAT, normalized: false, count: data.len(), kind, min, max })
    }

    fn colors(&mut self, data: &[[u8; 4]]) -> usize {
        let bytes: Vec<u8> = data.iter().flatten().copied().collect();
        let view = self.view(&bytes, ARRAY_BUFFER);
        let a = Accessor {
            view,
            component: UNSIGNED_BYTE,
            normalized: true,
            count: data.len(),
            kind: "VEC4",
            min: Vec::new(),
            max: Vec::new(),
        };
        self.push(a)
    }

    fn indices(&mut self, data: &[u32], vertices: usize) -> usize {
        let (component, bytes): (u32, Vec<u8>) = if vertices <= usize::from(u16::MAX) {
            (UNSIGNED_SHORT, data.iter().flat_map(|&i| (i as u16).to_le_bytes()).collect())
        } else {
            (UNSIGNED_INT, data.iter().flat_map(|i| i.to_le_bytes()).collect())
        };
        let view = self.view(&bytes, ELEMENT_ARRAY_BUFFER);
        let min = data.iter().min().map(|&m| vec![f64::from(m)]).unwrap_or_default();
        let max = data.iter().max().map(|&m| vec![f64::from(m)]).unwrap_or_default();
        self.push(Accessor { view, component, normalized: false, count: data.len(), kind: "SCALAR", min, max })
    }

    fn push(&mut self, a: Accessor) -> usize {
        self.accessors.push(a);
        self.accessors.len() - 1
    }

    /// Structural checks a glTF validator would make: aligned views inside
    /// the buffer, accessors inside their views, finite and exact min/max.
    pub fn validate(&self) -> Result<()> {
        let bad = |m: String| Err(Error::Invalid(format!("glTF validation: {m}")));
        for (i, v) in self.views.iter().enumerate() {
            if !v.offset.is_multiple_of(4) {
                return bad(format!("bufferView {i} offset {} not 4-aligned", v.offset));
            }
            if v.offset + v.length > self.bin.len() || v.length == 0 {
                return bad(format!("bufferView {i} ({}+{}) outside buffer of {}", v.offset, v.length, self.bin.len()));
            }
        }
        for (i, a) in self.accessors.iter().enumerate() {
            let Some(v) = self.views.get(a.view) else { return bad(format!("accessor {i} names missing view")) };
            let elem = a.components() * a.component_size();
            if a.count == 0 || a.count * elem > v.length {
                return bad(format!("accessor {i}: {} x {elem} bytes exceed view of {}", a.count, v.length));
            }
            if a.min.len() != a.max.len() || (!a.min.is_empty() && a.min.len() != a.components()) {
                return bad(format!("accessor {i}: min/max arity"));
            }
            if a.min.iter().chain(&a.max).any(|x| !x.is_finite()) {
                return bad(format!("accessor {i}: non-finite min/max"));
            }
            if !a.min.is_empty() {
                let data = &self.bin[v.offset..v.offset + a.count * elem];
                let mut lo = vec![f64::INFINITY; a.components()];
                let mut hi = vec![f64::NEG_INFINITY; a.components()];
                for (k, c) in data.chunks_exact(a.component_size()).enumerate() {
                    let x = match a.component {
                        FLOAT => f64::from(f32::from_le_bytes([c[0], c[1], c[2], c[3]])),
                        UNSIGNED_SHORT => f64::from(u16::from_le_bytes([c[0], c[1]])),
                        UNSIGNED_INT => f64::from(u32::from_le_bytes([c[0], c[1], c[2], c[3]])),
                        _ => f64::from(c[0]),
                    };
                    let j = k % a.components();
                    lo[j] = lo[j].min(x);
                    hi[j] = hi[j].max(x);
                }
                if lo != a.min || hi != a.max {
                    return bad(format!("accessor {i}: min/max do not match data"));
                }
            }
        }
        Ok(())
    }
}

fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_num(x: f64) -> String {
    if x.is_finite() {
        // `{}` on f64 prints the shortest round-trip decimal, no exponent.
        let s = format!("{x}");
        if s.contains(['.', 'e', 'E']) { s } else { format!("{s}.0") }
    } else {
        "0.0".to_owned()
    }
}

fn json_nums(xs: impl IntoIterator<Item = f64>) -> String {
    let v: Vec<String> = xs.into_iter().map(json_num).collect();
    format!("[{}]", v.join(","))
}

/// A column-major glTF matrix for a node transform, converted to glTF space.
fn node_matrix(t: &Transform) -> [f64; 16] {
    // S R S with S = diag(-1, 1, 1); translation S t.
    let s = [-1.0f32, 1.0, 1.0];
    let r = &t.rotation;
    let tr = to_gltf_space(t.translation);
    let mut m = [0f64; 16];
    for col in 0..3 {
        for row in 0..3 {
            m[col * 4 + row] = f64::from(s[row] * r[row][col] * s[col]);
        }
    }
    m[12] = f64::from(tr[0]);
    m[13] = f64::from(tr[1]);
    m[14] = f64::from(tr[2]);
    m[15] = 1.0;
    m
}

fn is_identity(m: &[f64; 16]) -> bool {
    const ID: [f64; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    m.iter().zip(ID).all(|(a, b)| (a - b).abs() < 1e-7)
}

/// Export a model. Returns the `.gltf` JSON and the `.bin` contents; the
/// JSON refers to the buffer as `bin_uri`.
pub fn export(model: &Model, skel: Option<&Skeleton>, bin_uri: &str) -> Result<(String, Vec<u8>)> {
    let posed = model.posed(skel);
    let mut buf = Buffers::default();

    // glTF node 0 is the model root; skel nodes follow at 1 + index.
    let node_of = |s: &Segment| -> Option<usize> {
        if !s.bones.is_empty() {
            return None;
        }
        let k = skel?;
        k.find(s.node.as_deref()?)
    };

    // Primitives grouped by the node they hang from (None = root).
    let mut groups: Vec<(Option<usize>, Vec<String>)> = Vec::new();
    let mut materials = Vec::new();
    let mut textures: Vec<String> = Vec::new();
    let mut texture_index: HashMap<String, usize> = HashMap::new();
    for (i, s) in model.segments.iter().enumerate() {
        if s.indices.is_empty() || s.positions.is_empty() {
            continue;
        }
        let attach = node_of(s);
        // Rigid segments on a node keep node-local coordinates; everything
        // else uses the posed (model-space) vertices.
        let (pos, nrm) = match attach {
            Some(_) => (&s.positions, &s.normals),
            None => (&posed[i].positions, &posed[i].normals),
        };
        let pos: Vec<[f32; 3]> = pos.iter().map(|&p| to_gltf_space(p)).collect();
        let mut attrs = vec![format!("\"POSITION\":{}", buf.floats(&pos, "VEC3", true))];
        if nrm.len() == pos.len() {
            let nrm: Vec<[f32; 3]> = nrm.iter().map(|&n| to_gltf_space(n)).collect();
            attrs.push(format!("\"NORMAL\":{}", buf.floats(&nrm, "VEC3", false)));
        }
        if s.uvs.len() == pos.len() {
            attrs.push(format!("\"TEXCOORD_0\":{}", buf.floats(&s.uvs, "VEC2", false)));
        }
        if s.colors.len() == pos.len() {
            attrs.push(format!("\"COLOR_0\":{}", buf.colors(&s.colors)));
        }
        // Mirroring Z flips handedness, so reverse each triangle.
        let tris: Vec<u32> = s.indices.as_chunks::<3>().0.iter().flat_map(|t| [t[0], t[2], t[1]]).collect();
        let idx = buf.indices(&tris, pos.len());

        let mat = &s.material;
        let diffuse = mat.textures[0].as_str();
        let mut pbr = format!(
            "\"baseColorFactor\":{},\"metallicFactor\":0.0,\"roughnessFactor\":1.0",
            json_nums(mat.diffuse.map(|c| f64::from(c) / 255.0))
        );
        if !diffuse.is_empty() {
            let next = textures.len();
            let t = *texture_index.entry(diffuse.to_ascii_lowercase()).or_insert(next);
            if t == next {
                textures.push(diffuse.to_owned());
            }
            let _ = write!(pbr, ",\"baseColorTexture\":{{\"index\":{t}}}");
        }
        let mut m = format!(
            "{{\"name\":{},\"pbrMetallicRoughness\":{{{pbr}}}",
            json_str(&format!("{}_seg{i}_{}", model.name, if diffuse.is_empty() { "untextured" } else { diffuse }))
        );
        if mat.flags & (material_flags::TRANSPARENT | material_flags::ADDITIVE) != 0 {
            m.push_str(",\"alphaMode\":\"BLEND\"");
        } else if mat.flags & material_flags::HARD_EDGED != 0 {
            m.push_str(",\"alphaMode\":\"MASK\",\"alphaCutoff\":0.5");
        }
        if mat.flags & material_flags::DOUBLESIDED != 0 {
            m.push_str(",\"doubleSided\":true");
        }
        if mat.flags & material_flags::GLOW != 0 {
            m.push_str(",\"emissiveFactor\":[1.0,1.0,1.0]");
            if let Some(&t) = texture_index.get(&diffuse.to_ascii_lowercase()) {
                let _ = write!(m, ",\"emissiveTexture\":{{\"index\":{t}}}");
            }
        }
        m.push('}');
        materials.push(m);
        let prim = format!(
            "{{\"attributes\":{{{}}},\"indices\":{idx},\"material\":{},\"mode\":4}}",
            attrs.join(","),
            materials.len() - 1
        );
        match groups.iter_mut().find(|g| g.0 == attach) {
            Some(g) => g.1.push(prim),
            None => groups.push((attach, vec![prim])),
        }
    }
    if groups.is_empty() {
        return Err(Error::Invalid(format!("model {} has no triangles", model.name)));
    }
    buf.validate()?;

    // Nodes.
    let skel_nodes = skel.map_or(0, |k| k.nodes.len());
    let mut node_mesh: Vec<Option<usize>> = vec![None; 1 + skel_nodes];
    let mut meshes = Vec::new();
    for (attach, prims) in &groups {
        let node = attach.map_or(0, |a| a + 1);
        let name = match attach {
            Some(a) => skel.map_or(model.name.as_str(), |k| k.nodes[*a].name.as_str()),
            None => model.name.as_str(),
        };
        meshes.push(format!("{{\"name\":{},\"primitives\":[{}]}}", json_str(name), prims.join(",")));
        node_mesh[node] = Some(meshes.len() - 1);
    }
    let mut nodes = Vec::new();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); 1 + skel_nodes];
    if let Some(k) = skel {
        for (i, n) in k.nodes.iter().enumerate() {
            children[n.parent.map_or(0, |p| p + 1)].push(i + 1);
        }
    }
    let node_json = |name: &str, mesh: Option<usize>, kids: &[usize], matrix: Option<[f64; 16]>| {
        let mut s = format!("{{\"name\":{}", json_str(name));
        if let Some(m) = mesh {
            let _ = write!(s, ",\"mesh\":{m}");
        }
        if !kids.is_empty() {
            let k: Vec<String> = kids.iter().map(usize::to_string).collect();
            let _ = write!(s, ",\"children\":[{}]", k.join(","));
        }
        if let Some(m) = matrix.filter(|m| !is_identity(m)) {
            let _ = write!(s, ",\"matrix\":{}", json_nums(m));
        }
        s.push('}');
        s
    };
    nodes.push(node_json(&model.name, node_mesh[0], &children[0], None));
    if let Some(k) = skel {
        for (i, n) in k.nodes.iter().enumerate() {
            nodes.push(node_json(&n.name, node_mesh[i + 1], &children[i + 1], Some(node_matrix(&n.transform))));
        }
    }

    // Assemble.
    let mut j = String::new();
    j.push_str("{\"asset\":{\"version\":\"2.0\",\"generator\":\"galactic-conquest-rs gctool\"},");
    j.push_str("\"scene\":0,\"scenes\":[{\"nodes\":[0]}],");
    let _ = write!(j, "\"nodes\":[{}],", nodes.join(","));
    let _ = write!(j, "\"meshes\":[{}],", meshes.join(","));
    let _ = write!(j, "\"materials\":[{}],", materials.join(","));
    if !textures.is_empty() {
        let images: Vec<String> =
            textures.iter().map(|t| format!("{{\"uri\":{}}}", json_str(&texture_uri(t)))).collect();
        let tex: Vec<String> = (0..textures.len()).map(|i| format!("{{\"source\":{i},\"sampler\":0}}")).collect();
        let _ = write!(j, "\"images\":[{}],\"textures\":[{}],", images.join(","), tex.join(","));
        j.push_str("\"samplers\":[{\"magFilter\":9729,\"minFilter\":9987,\"wrapS\":10497,\"wrapT\":10497}],");
    }
    let accessors: Vec<String> = buf
        .accessors
        .iter()
        .map(|a| {
            let mut s = format!(
                "{{\"bufferView\":{},\"componentType\":{},\"count\":{},\"type\":\"{}\"",
                a.view, a.component, a.count, a.kind
            );
            if a.normalized {
                s.push_str(",\"normalized\":true");
            }
            if !a.min.is_empty() {
                let _ = write!(
                    s,
                    ",\"min\":{},\"max\":{}",
                    json_nums(a.min.iter().copied()),
                    json_nums(a.max.iter().copied())
                );
            }
            s.push('}');
            s
        })
        .collect();
    let _ = write!(j, "\"accessors\":[{}],", accessors.join(","));
    let views: Vec<String> = buf
        .views
        .iter()
        .map(|v| {
            format!("{{\"buffer\":0,\"byteOffset\":{},\"byteLength\":{},\"target\":{}}}", v.offset, v.length, v.target)
        })
        .collect();
    let _ = write!(j, "\"bufferViews\":[{}],", views.join(","));
    let _ = write!(j, "\"buffers\":[{{\"byteLength\":{},\"uri\":{}}}]}}", buf.bin.len(), json_str(bin_uri));
    Ok((j, buf.bin))
}

#[cfg(test)]
mod tests {
    use super::super::{Aabb, Material, SkelNode};
    use super::*;

    fn tri_model() -> Model {
        let seg = Segment {
            material: Material {
                textures: ["Some Tex".into(), String::new(), String::new(), String::new()],
                ..Default::default()
            },
            node: Some("child".into()),
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 1.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            indices: vec![0, 1, 2],
            ..Default::default()
        };
        Model { name: "tri\"q".into(), segments: vec![seg], vertex_box: Aabb::default(), ..Default::default() }
    }

    #[test]
    fn exports_valid_buffers() {
        let skel = Skeleton {
            model: "tri".into(),
            nodes: vec![
                SkelNode {
                    name: "root".into(),
                    parent: None,
                    parent_name: String::new(),
                    transform: Transform::IDENTITY,
                },
                SkelNode {
                    name: "child".into(),
                    parent: Some(0),
                    parent_name: "root".into(),
                    transform: Transform { translation: [2.0, 0.0, 0.0], ..Transform::IDENTITY },
                },
            ],
        };
        let (json, bin) = export(&tri_model(), Some(&skel), "tri.bin").unwrap();
        assert!(json.contains("\"uri\":\"../textures/some%20tex.png\""));
        assert!(json.contains("\"name\":\"tri\\\"q\""));
        assert!(json.contains(&format!("\"byteLength\":{}", bin.len())));
        // Child translation mirrored into glTF space.
        assert!(json.contains("-2.0,0.0,0.0,1.0]"), "{json}");
        // Winding reversed: indices 0, 2, 1.
        let idx_at = bin.len() - 6;
        assert_eq!(&bin[idx_at..idx_at + 6], &[0, 0, 2, 0, 1, 0]);
    }

    #[test]
    fn validator_catches_bad_minmax() {
        let mut b = Buffers::default();
        b.floats(&[[1.0f32, 2.0, 3.0]], "VEC3", true);
        assert!(b.validate().is_ok());
        b.accessors[0].max[0] = 5.0;
        assert!(b.validate().is_err());
    }

    #[test]
    fn stems_and_uris() {
        assert_eq!(file_stem("Gal_Prp Yavin"), "gal_prp_yavin");
        assert_eq!(texture_uri("gal_prp_Yavin_clouds"), "../textures/gal_prp_yavin_clouds.png");
        assert_ne!(file_stem("\u{e9}"), file_stem("\u{e0}"));
    }

    fn percent_decode(s: &str) -> String {
        let b = s.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%' {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
                i += 3;
            } else {
                out.push(b[i]);
                i += 1;
            }
        }
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn texture_uris_point_at_the_texture_exporters_files() {
        for name in ["a:b", "A B", "", "Sky:Dome", "x<y>|z?*\"", "probe droid", "\u{e9}t\u{e9}"] {
            let uri = texture_uri(name);
            let file = uri.strip_prefix("../textures/").unwrap();
            assert_eq!(percent_decode(file), format!("{}.png", crate::texture::file_stem(name)), "{name:?} -> {uri}");
        }
    }
}
