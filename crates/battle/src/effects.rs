//! Visual effects: the bolt streaks' look, impact sparks and scorch
//! decals, and the short lights of muzzle flashes and impacts. Everything
//! here only draws; [`crate::combat`] turns the match's events into the
//! messages read here and places the streaks.

use bevy::color::LinearRgba;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::prelude::*;

use crate::TuningRes;
use crate::combat::{BoltLook, Impact, MuzzleFlashAt};

/// Decals kept at once; the oldest go first.
const MAX_DECALS: usize = 160;

/// Meshes and materials of the effects.
#[derive(Resource, Clone)]
pub struct EffectAssets {
    pub bolt_mesh: Handle<Mesh>,
    pub player_bolt: Handle<StandardMaterial>,
    pub enemy_bolt: Handle<StandardMaterial>,
    pub spark_mesh: Handle<Mesh>,
    pub spark: Handle<StandardMaterial>,
    pub hit_spark: Handle<StandardMaterial>,
    pub decal_mesh: Handle<Mesh>,
    pub decal: Handle<StandardMaterial>,
}

impl EffectAssets {
    /// The drawing components of a bolt: the team's material, or for a
    /// bolt coloured by ordnance its class's (`material`).
    pub fn bolt_bundle(&self, look: BoltLook, material: Option<Handle<StandardMaterial>>) -> impl Bundle {
        let material = match (look, material) {
            (BoltLook::Ordnance { .. }, Some(m)) => m,
            (BoltLook::Player, _) => self.player_bolt.clone(),
            (BoltLook::Enemy | BoltLook::Ordnance { .. }, _) => self.enemy_bolt.clone(),
        };
        (Mesh3d(self.bolt_mesh.clone()), MeshMaterial3d(material), NotShadowCaster, NotShadowReceiver)
    }
}

/// A bolt's streak colour (linear): the tuning's team colours, or the
/// ordnance's sRGB colour in linear light.
pub fn look_colour(look: BoltLook, b: &crate::tuning::BoltTuning) -> [f32; 3] {
    match look {
        BoltLook::Player => b.color,
        BoltLook::Enemy => b.enemy_color,
        BoltLook::Ordnance { colour: [r, g, bl], .. } => {
            let c = Color::srgb_u8(r, g, bl).to_linear();
            [c.red, c.green, c.blue]
        }
    }
}

/// The light of an impact of a bolt with this look.
pub fn impact_light(look: BoltLook) -> Color {
    match look {
        BoltLook::Player => Color::srgb(1.0, 0.35, 0.2),
        BoltLook::Enemy => Color::srgb(0.3, 1.0, 0.35),
        BoltLook::Ordnance { colour: [r, g, b], .. } => Color::srgb_u8(r, g, b),
    }
}

/// The light of a muzzle firing a bolt with this look.
pub fn muzzle_light(look: BoltLook) -> Color {
    match look {
        BoltLook::Player => Color::srgb(1.0, 0.4, 0.25),
        BoltLook::Enemy => Color::srgb(0.35, 1.0, 0.4),
        BoltLook::Ordnance { colour: [r, g, b], .. } => Color::srgb_u8(r, g, b),
    }
}

/// A spark flying off an impact.
#[derive(Component, Debug, Clone, Copy)]
pub struct Spark {
    pub velocity: Vec3,
    pub life: f32,
    pub max_life: f32,
}

/// A scorch mark; `order` sorts them by age.
#[derive(Component, Debug, Clone, Copy)]
pub struct Decal {
    pub order: u64,
}

/// A light that lives for a moment.
#[derive(Component, Debug, Clone, Copy)]
pub struct Flash {
    pub life: f32,
    pub max_life: f32,
    pub intensity: f32,
}

/// Effects made during warm-up so their pipelines compile before a
/// scripted run starts; removed when it starts.
#[derive(Component, Debug, Clone, Copy)]
pub struct Prewarm;

/// Random numbers for effects only.
#[derive(Resource, Debug, Clone)]
pub struct FxRng(pub u64);

impl Default for FxRng {
    fn default() -> Self {
        FxRng(0x853c_49e6_748f_ea9b)
    }
}

impl FxRng {
    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    /// A random unit vector in the hemisphere around `n`.
    pub fn hemisphere(&mut self, n: Vec3) -> Vec3 {
        loop {
            let v = Vec3::new(self.unit() * 2.0 - 1.0, self.unit() * 2.0 - 1.0, self.unit() * 2.0 - 1.0);
            let l = v.length_squared();
            if l > 1e-4 && l <= 1.0 {
                let v = v / l.sqrt();
                return if v.dot(n) < 0.0 { -v } else { v };
            }
        }
    }
}

/// Bolt material from a linear colour and brightness.
pub fn glow(color: [f32; 3], brightness: f32) -> StandardMaterial {
    let c = LinearRgba::rgb(color[0], color[1], color[2]);
    StandardMaterial {
        base_color: Color::LinearRgba(c),
        emissive: c * brightness,
        unlit: false,
        perceptual_roughness: 1.0,
        ..default()
    }
}

/// Creates the effect assets.
pub fn setup_effects(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    tuning: Res<TuningRes>,
) {
    let b = &tuning.0.bolt;
    let scorch = crate::scenery::image_from_texture(&scorch_texture(64), true).ok().map(|i| images.add(i));
    let assets = EffectAssets {
        bolt_mesh: meshes.add(Capsule3d::new(0.5, 1.0).mesh().rings(1).longitudes(10).latitudes(6)),
        player_bolt: materials.add(glow(b.color, b.brightness)),
        enemy_bolt: materials.add(glow(b.enemy_color, b.brightness)),
        spark_mesh: meshes.add(Cuboid::new(0.02, 0.02, 0.02)),
        spark: materials.add(glow([1.0, 0.55, 0.2], 6000.0)),
        hit_spark: materials.add(glow([1.0, 0.25, 0.15], 8000.0)),
        decal_mesh: meshes.add(Rectangle::new(0.24, 0.24)),
        decal: materials.add(StandardMaterial {
            base_color: Color::srgba(0.02, 0.02, 0.02, 0.85),
            base_color_texture: scorch,
            alpha_mode: AlphaMode::Blend,
            perceptual_roughness: 1.0,
            ..default()
        }),
    };
    commands.insert_resource(assets);
}

/// A round scorch mark: white, opaque in the middle, fading to clear at
/// the rim with a little ragged noise (the material darkens it).
pub fn scorch_texture(size: u32) -> battle_scene::Texture {
    let n = size.max(2) as usize;
    let mut rgba = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let (u, v) = ((x as f32 + 0.5) / n as f32 * 2.0 - 1.0, (y as f32 + 0.5) / n as f32 * 2.0 - 1.0);
            let r = (u * u + v * v).sqrt();
            let angle = v.atan2(u);
            let rim = 0.8 + 0.12 * (angle * 5.0).sin() * (angle * 3.0 + 1.0).cos();
            let a = (1.0 - (r / rim).clamp(0.0, 1.0)).powf(0.3);
            let i = (y * n + x) * 4;
            rgba[i..i + 4].copy_from_slice(&[255, 255, 255, (a * 255.0) as u8]);
        }
    }
    battle_scene::Texture { width: n as u32, height: n as u32, rgba }
}

/// Keeps the bolt materials in step with hot-reloaded tuning.
pub fn sync_bolt_materials(
    tuning: Res<TuningRes>,
    assets: Res<EffectAssets>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if !tuning.is_changed() {
        return;
    }
    let b = &tuning.0.bolt;
    if let Some(mut m) = materials.get_mut(&assets.player_bolt) {
        *m = glow(b.color, b.brightness);
    }
    if let Some(mut m) = materials.get_mut(&assets.enemy_bolt) {
        *m = glow(b.enemy_color, b.brightness);
    }
}

/// Sparks, scorch marks and a flash of light where bolts stop.
#[allow(clippy::too_many_arguments)]
pub fn spawn_impacts(
    mut commands: Commands,
    mut impacts: MessageReader<Impact>,
    assets: Res<EffectAssets>,
    mut rng: ResMut<FxRng>,
    decals: Query<(Entity, &Decal)>,
    camera: Query<&Transform, With<crate::camera::WorldCamera>>,
    mut order: Local<u64>,
) {
    let mut new_decals = 0usize;
    let eye = camera.single().ok().map(|t| t.translation);
    for imp in impacts.read() {
        // Hits on the soldier the camera looks through (or anything at the
        // eye) would spray sparks into the lens; the flinch, damage arc
        // and vignette already say it.
        if eye.is_some_and(|e| e.distance(imp.point) < 1.0) {
            continue;
        }
        let n = imp.normal.try_normalize().unwrap_or(Vec3::Y);
        let material = if imp.on_target { assets.hit_spark.clone() } else { assets.spark.clone() };
        let count = if imp.on_target { 6 } else { 9 };
        for _ in 0..count {
            let dir = (rng.hemisphere(n) + n * 0.6).normalize_or_zero();
            let speed = 2.5 + rng.unit() * 5.0;
            let life = 0.15 + rng.unit() * 0.2;
            commands.spawn((
                Spark { velocity: dir * speed, life, max_life: life },
                Mesh3d(assets.spark_mesh.clone()),
                MeshMaterial3d(material.clone()),
                Transform::from_translation(imp.point + n * 0.02),
                NotShadowCaster,
            ));
        }
        let color = impact_light(imp.look);
        commands.spawn((
            Flash { life: 0.06, max_life: 0.06, intensity: 40_000.0 },
            PointLight { color, intensity: 40_000.0, range: 5.0, shadow_maps_enabled: false, ..default() },
            Transform::from_translation(imp.point + n * 0.15),
        ));
        if !imp.on_target {
            *order += 1;
            new_decals += 1;
            let up = if n.y.abs() < 0.99 { Vec3::Y } else { Vec3::X };
            let roll = rng.unit() * std::f32::consts::TAU;
            let scale = 0.7 + rng.unit() * 0.6;
            commands.spawn((
                Decal { order: *order },
                Mesh3d(assets.decal_mesh.clone()),
                MeshMaterial3d(assets.decal.clone()),
                Transform::from_translation(imp.point + n * 0.004)
                    .looking_to(-n, up)
                    .with_rotation(Transform::default().looking_to(-n, up).rotation * Quat::from_rotation_z(roll))
                    .with_scale(Vec3::splat(scale)),
                NotShadowCaster,
            ));
        }
    }
    // Drop the oldest decals over the limit.
    let total = decals.iter().count() + new_decals;
    if total > MAX_DECALS {
        let mut all: Vec<(Entity, u64)> = decals.iter().map(|(e, d)| (e, d.order)).collect();
        all.sort_by_key(|(_, o)| *o);
        for (e, _) in all.into_iter().take(total - MAX_DECALS) {
            commands.entity(e).despawn();
        }
    }
}

/// A brief light at the muzzle of every bolt fired.
pub fn muzzle_lights(mut commands: Commands, mut fire: MessageReader<MuzzleFlashAt>) {
    for f in fire.read() {
        let color = muzzle_light(f.look);
        commands.spawn((
            Flash { life: 0.045, max_life: 0.045, intensity: 60_000.0 },
            PointLight { color, intensity: 60_000.0, range: 7.0, shadow_maps_enabled: false, ..default() },
            Transform::from_translation(f.at),
        ));
    }
}

/// Moves sparks and fades flashes; removes them when done.
pub fn age_effects(
    mut commands: Commands,
    time: Res<Time>,
    mut sparks: Query<(Entity, &mut Spark, &mut Transform)>,
    mut flashes: Query<(Entity, &mut Flash, &mut PointLight, &GlobalTransform)>,
    camera: Query<&GlobalTransform, With<crate::camera::WorldCamera>>,
) {
    let dt = time.delta_secs();
    let eye = camera.single().map(|c| c.translation()).ok();
    for (e, mut s, mut t) in &mut sparks {
        s.life -= dt;
        if s.life <= 0.0 {
            commands.entity(e).despawn();
            continue;
        }
        s.velocity.y -= 9.81 * dt;
        t.translation += s.velocity * dt;
        t.scale = Vec3::splat((s.life / s.max_life).clamp(0.05, 1.0));
    }
    for (e, mut f, mut light, t) in &mut flashes {
        f.life -= dt;
        if f.life <= 0.0 {
            commands.entity(e).despawn();
            continue;
        }
        let dim = eye.map_or(1.0, |c| crate::viewmodel::near_camera_dim(c.distance(t.translation()), 1.5, 3.0));
        light.intensity = f.intensity * (f.life / f.max_life) * dim;
    }
}

/// Puts one of every effect in front of `eye` (looking along `forward`).
pub fn spawn_prewarm(commands: &mut Commands, assets: &EffectAssets, eye: Vec3, forward: Vec3) {
    let at = eye + forward * 4.0;
    for (i, look) in [BoltLook::Player, BoltLook::Enemy].into_iter().enumerate() {
        commands.spawn((
            Prewarm,
            assets.bolt_bundle(look, None),
            Transform::from_translation(at + Vec3::X * (i as f32 * 0.3)).with_scale(Vec3::new(0.03, 0.03, 1.0)),
        ));
    }
    for m in [assets.spark.clone(), assets.hit_spark.clone()] {
        commands.spawn((
            Prewarm,
            Mesh3d(assets.spark_mesh.clone()),
            MeshMaterial3d(m),
            Transform::from_translation(at),
        ));
    }
    commands.spawn((
        Prewarm,
        Mesh3d(assets.decal_mesh.clone()),
        MeshMaterial3d(assets.decal.clone()),
        Transform::from_translation(at).looking_to(forward, Vec3::Y),
    ));
    commands.spawn((
        Prewarm,
        PointLight { intensity: 1.0, range: 1.0, shadow_maps_enabled: false, ..default() },
        Transform::from_translation(at),
    ));
}
