//! The map's lighting and sky settings, read from the world file's `lght`
//! (lights and global ambient) and `sky_` (sky dome and the ships that
//! cross the sky) config chunks.
//!
//! tat2 has two directional lights: the sun (white, casts shadows) and a
//! grey light shining upward (the sand's bounce light), plus a global
//! ambient with a top and a bottom colour, and two capital ships of the
//! era's side flying across the sky 2.5 km out.
//!
//! Directions come out of the game's space through [`game_to_scene`], the
//! same conversion the scene loaders apply to everything else (today a
//! mirror of X), so the sun stays consistent with the map.

use std::path::Path;

use bevy::math::{Quat, Vec3};
use swbf_assets::world::config::{Entry, read_entries};
use ucfb::Chunk;

/// A directional light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DirLight {
    /// The direction the light travels, scene space, unit.
    pub direction: Vec3,
    /// Linear-ish colour, 1 = full.
    pub color: [f32; 3],
    pub shadows: bool,
}

/// A model flying across the sky (`imp_fly_destroyer_dome`).
#[derive(Debug, Clone, PartialEq)]
pub struct SkyObject {
    /// The model name as stored.
    pub geometry: String,
    pub count: u32,
    /// Height range above the camera, metres.
    pub height: [f32; 2],
    /// Distance from the camera, metres.
    pub distance: f32,
    /// Speed range, m/s.
    pub speed: [f32; 2],
}

/// Lights and sky of a map.
#[derive(Debug, Clone, PartialEq)]
pub struct Atmosphere {
    pub sun: Option<DirLight>,
    /// Other directional lights (no shadows).
    pub fill: Vec<DirLight>,
    /// Global ambient from above and below, 0 to 1.
    pub ambient_top: [f32; 3],
    pub ambient_bottom: [f32; 3],
    pub sky_objects: Vec<SkyObject>,
    /// `FarSceneRange`: where the far scene starts and ends, metres.
    pub far_scene: Option<[f32; 2]>,
}

impl Default for Atmosphere {
    /// A desert noon for maps without light data.
    fn default() -> Self {
        Atmosphere {
            sun: Some(DirLight { direction: Vec3::new(0.43, -0.81, 0.41).normalize(), color: [1.0; 3], shadows: true }),
            fill: Vec::new(),
            ambient_top: [0.35; 3],
            ambient_bottom: [0.47; 3],
            sky_objects: Vec::new(),
            far_scene: None,
        }
    }
}

/// A game-space direction in scene space: the scene loaders' own
/// conversion (`gc_scene::mirror`).
pub fn game_to_scene(v: Vec3) -> Vec3 {
    Vec3::from(gc_scene::mirror(v.to_array()))
}

fn key(name: &str) -> u32 {
    ucfb::fnv1a(name)
}

/// Unnamed keys of the sky objects, matched by hash.
const SKY_OBJECT: u32 = 0xb7e0_c3f5;
const SKY_OBJECT_COUNT: u32 = 0x3079_26c1;
const SKY_OBJECT_SPEED: u32 = 0xb4c8_8558;

fn floats(e: &Entry) -> Vec<f32> {
    e.values.iter().filter_map(|v| v.as_f32()).collect()
}

fn rgb(e: Option<&Entry>, scale: f32) -> Option<[f32; 3]> {
    let v = floats(e?);
    (v.len() >= 3).then(|| [v[0] / scale, v[1] / scale, v[2] / scale])
}

/// The direction a light with this game-space rotation (`w, x, y, z`)
/// shines: its local +Z.
pub fn light_direction(rotation: [f32; 4]) -> Option<Vec3> {
    let [w, x, y, z] = rotation;
    let q = Quat::from_xyzw(x, y, z, w);
    if !q.is_finite() || q.length_squared() < 1e-6 {
        return None;
    }
    Some(game_to_scene(q.normalize() * Vec3::Z).normalize())
}

impl Atmosphere {
    /// From the decoded `lght` and `sky_` entries.
    pub fn from_entries(light: &[Entry], sky: &[Entry]) -> Atmosphere {
        let mut a = Atmosphere { sun: None, fill: Vec::new(), ..Atmosphere::default() };
        let mut lights = Vec::new();
        for e in light {
            if e.hash == key("Light") {
                let ty = e.child(key("Type")).and_then(Entry::f32).unwrap_or(0.0);
                let rot = e.child(key("Rotation")).map(floats).filter(|v| v.len() >= 4);
                if ty.round() as i32 != 1 {
                    continue;
                }
                let Some(direction) = rot.and_then(|r| light_direction([r[0], r[1], r[2], r[3]])) else { continue };
                let color = rgb(e.child(key("Color")), 1.0).unwrap_or([1.0; 3]);
                let shadows = e.child(key("CastShadow")).is_some();
                lights.push(DirLight { direction, color, shadows });
            } else if e.hash == key("GlobalLights") {
                if let Some(c) = rgb(e.child(key("Top")), 255.0) {
                    a.ambient_top = c;
                }
                if let Some(c) = rgb(e.child(key("Bottom")), 255.0) {
                    a.ambient_bottom = c;
                }
            }
        }
        // The sun casts shadows; without one, the brightest light shining down.
        let sun = lights.iter().position(|l| l.shadows).or_else(|| {
            (0..lights.len())
                .filter(|&i| lights[i].direction.y < 0.0)
                .max_by(|&i, &j| lights[i].color[0].total_cmp(&lights[j].color[0]))
        });
        if let Some(i) = sun {
            a.sun = Some(DirLight { shadows: true, ..lights.remove(i) });
        }
        a.fill = lights.into_iter().map(|l| DirLight { shadows: false, ..l }).collect();

        for e in sky {
            if e.hash == key("SkyInfo") {
                a.far_scene = e.child(key("FarSceneRange")).map(floats).filter(|v| v.len() >= 2).map(|v| [v[0], v[1]]);
            } else if e.hash == SKY_OBJECT {
                let Some(geometry) = e.child(key("Geometry")).and_then(|g| g.str()) else { continue };
                let pair = |h: u32, d: [f32; 2]| {
                    e.child(h).map(floats).map_or(d, |v| match v[..] {
                        [a] => [a, a],
                        [a, b, ..] => [a, b],
                        _ => d,
                    })
                };
                a.sky_objects.push(SkyObject {
                    geometry: geometry.to_owned(),
                    count: e.child(SKY_OBJECT_COUNT).and_then(Entry::f32).map_or(1, |c| c.clamp(0.0, 16.0) as u32),
                    height: pair(key("Height"), [400.0, 400.0]),
                    distance: e.child(key("Distance")).and_then(Entry::f32).unwrap_or(2500.0),
                    speed: pair(SKY_OBJECT_SPEED, [40.0, 40.0]),
                });
            }
        }
        a
    }

    /// Reads a world file (`tat/tat2.lvl`); the default atmosphere when it
    /// has no light data.
    pub fn load(world_file: &Path) -> Result<Atmosphere, String> {
        let bytes = std::fs::read(world_file).map_err(|e| format!("{}: {e}", world_file.display()))?;
        Atmosphere::parse(&bytes)
    }

    /// From the bytes of a world file.
    pub fn parse(bytes: &[u8]) -> Result<Atmosphere, String> {
        let root = Chunk::root(bytes).map_err(|e| e.to_string())?;
        let (mut light, mut sky) = (None, None);
        for c in root.children() {
            let c = c.map_err(|e| e.to_string())?;
            if c.id == b"lght" && light.is_none() {
                light = Some(read_entries(c).map_err(|e| e.to_string())?.0);
            } else if c.id == b"sky_" && sky.is_none() {
                sky = Some(read_entries(c).map_err(|e| e.to_string())?.0);
            }
        }
        if light.is_none() && sky.is_none() {
            return Ok(Atmosphere::default());
        }
        let mut a = Atmosphere::from_entries(light.as_deref().unwrap_or(&[]), sky.as_deref().unwrap_or(&[]));
        if a.sun.is_none() {
            a.sun = Atmosphere::default().sun;
        }
        Ok(a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swbf_assets::world::config::Value;

    fn entry(name: &str, values: &[f32], children: Vec<Entry>) -> Entry {
        Entry {
            hash: key(name),
            values: values.iter().map(|&v| Value::Float(v)).collect(),
            has_scope: !children.is_empty(),
            children,
        }
    }

    #[test]
    fn lights_and_sky_objects_are_read() {
        let sun = entry(
            "Light",
            &[],
            vec![
                entry("Rotation", &[0.672421, 0.53874, 0.083629, -0.500614], vec![]),
                entry("Type", &[1.0], vec![]),
                entry("Color", &[1.0, 1.0, 1.0], vec![]),
                entry("CastShadow", &[], vec![]),
            ],
        );
        let bounce = entry(
            "Light",
            &[],
            vec![
                entry("Rotation", &[-0.479907, 0.56509, -0.659547, -0.123937], vec![]),
                entry("Type", &[1.0], vec![]),
                entry("Color", &[0.78, 0.78, 0.78], vec![]),
            ],
        );
        let global = entry(
            "GlobalLights",
            &[],
            vec![entry("Top", &[90.0, 90.0, 90.0], vec![]), entry("Bottom", &[120.0, 120.0, 120.0], vec![])],
        );
        let mut ship = entry("Height", &[], vec![]);
        ship.hash = SKY_OBJECT;
        ship.children = vec![
            Entry {
                hash: key("Geometry"),
                values: vec![Value::Str("imp_fly_destroyer_DOME".into())],
                ..Default::default()
            },
            Entry { hash: SKY_OBJECT_COUNT, values: vec![Value::Float(2.0)], ..Default::default() },
            entry("Height", &[350.0, 500.0], vec![]),
            entry("Distance", &[2500.0], vec![]),
        ];
        let a = Atmosphere::from_entries(&[bounce, sun, global], &[ship]);
        let s = a.sun.expect("the shadow caster is the sun");
        // The tat2 sun shines down at about 54 degrees.
        assert!(s.direction.y < -0.75 && s.direction.y > -0.85, "{s:?}");
        assert!((s.direction.length() - 1.0).abs() < 1e-4);
        assert_eq!(a.fill.len(), 1);
        assert!(a.fill[0].direction.y > 0.5, "the bounce light shines up");
        assert!((a.ambient_bottom[0] - 120.0 / 255.0).abs() < 1e-5);
        assert_eq!(a.sky_objects.len(), 1);
        assert_eq!(a.sky_objects[0].count, 2);
        assert_eq!(a.sky_objects[0].height, [350.0, 500.0]);
        assert_eq!(a.sky_objects[0].speed, [40.0, 40.0], "default speed");
    }

    #[test]
    fn a_light_shines_along_its_local_z() {
        let d = light_direction([1.0, 0.0, 0.0, 0.0]).unwrap();
        assert!(d.abs_diff_eq(game_to_scene(Vec3::Z), 1e-6));
        assert!(light_direction([0.0; 4]).is_none());
    }
}
