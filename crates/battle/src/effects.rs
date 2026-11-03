//! Visual effects: bolt streaks, impact sparks and scorch decals, and the
//! short lights of muzzle flashes and impacts. Everything here only
//! draws; the simulation lives in [`crate::combat`].

use bevy::color::LinearRgba;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::prelude::*;

use crate::TuningRes;
use crate::combat::{BoltFlight, BoltLook, FireBolt, Impact};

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
    /// The drawing components of a bolt.
    pub fn bolt_bundle(&self, look: BoltLook) -> impl Bundle {
        let material = match look {
            BoltLook::Player => self.player_bolt.clone(),
            BoltLook::Enemy => self.enemy_bolt.clone(),
        };
        (Mesh3d(self.bolt_mesh.clone()), MeshMaterial3d(material), NotShadowCaster, NotShadowReceiver)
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

/// Narrowest a bolt is drawn, as an angle from the camera (radians): far
/// bolts stay a couple of pixels wide.
pub const MIN_BOLT_ANGLE: f32 = 0.0022;

/// Draws each bolt as a streak whose head sits between its last two
/// fixed-step positions, never thinner than [`MIN_BOLT_ANGLE`].
pub fn draw_bolts(
    fixed: Res<Time<Fixed>>,
    tuning: Res<TuningRes>,
    camera: Query<&Transform, (With<crate::camera::WorldCamera>, Without<BoltFlight>)>,
    mut q: Query<(&BoltFlight, &mut Transform, &mut Visibility)>,
) {
    let alpha = fixed.overstep_fraction();
    let b = &tuning.0.bolt;
    let eye = camera.single().map(|c| c.translation).ok();
    for (f, mut t, mut vis) in &mut q {
        let head = f.drawn_prev.lerp(f.drawn_curr, alpha);
        let flown = (f.bolt.travelled - f.bolt.speed * fixed.delta_secs() * (1.0 - alpha)).max(0.0);
        let len = b.length.min(flown + 0.05).max(0.05);
        let dir = f.bolt.dir;
        // The capsule mesh is 2 long on Y; stretched, its caps taper the streak.
        let centre = head - dir * (len * 0.5);
        let thickness = eye.map_or(b.thickness, |e| b.thickness.max(e.distance(centre) * MIN_BOLT_ANGLE));
        *t = Transform::from_translation(centre)
            .with_rotation(Quat::from_rotation_arc(Vec3::Y, dir))
            .with_scale(Vec3::new(thickness, len * 0.5, thickness));
        *vis = Visibility::Visible;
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
    mut order: Local<u64>,
) {
    let mut new_decals = 0usize;
    for imp in impacts.read() {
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
        let color = match imp.look {
            BoltLook::Player => Color::srgb(1.0, 0.35, 0.2),
            BoltLook::Enemy => Color::srgb(0.3, 1.0, 0.35),
        };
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
pub fn muzzle_lights(mut commands: Commands, mut fire: MessageReader<FireBolt>) {
    for f in fire.read() {
        let (color, at) = match f.look {
            BoltLook::Player => (Color::srgb(1.0, 0.4, 0.25), f.muzzle.unwrap_or(f.origin) + f.dir * 0.3),
            BoltLook::Enemy => (Color::srgb(0.35, 1.0, 0.4), f.origin + f.dir * 0.5),
        };
        commands.spawn((
            Flash { life: 0.045, max_life: 0.045, intensity: 60_000.0 },
            PointLight { color, intensity: 60_000.0, range: 7.0, shadow_maps_enabled: false, ..default() },
            Transform::from_translation(at),
        ));
    }
}

/// Moves sparks and fades flashes; removes them when done.
pub fn age_effects(
    mut commands: Commands,
    time: Res<Time>,
    mut sparks: Query<(Entity, &mut Spark, &mut Transform)>,
    mut flashes: Query<(Entity, &mut Flash, &mut PointLight)>,
) {
    let dt = time.delta_secs();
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
    for (e, mut f, mut light) in &mut flashes {
        f.life -= dt;
        if f.life <= 0.0 {
            commands.entity(e).despawn();
            continue;
        }
        light.intensity = f.intensity * (f.life / f.max_life);
    }
}

/// Puts one of every effect in front of `eye` (looking along `forward`).
pub fn spawn_prewarm(commands: &mut Commands, assets: &EffectAssets, eye: Vec3, forward: Vec3) {
    let at = eye + forward * 4.0;
    for (i, look) in [BoltLook::Player, BoltLook::Enemy].into_iter().enumerate() {
        commands.spawn((
            Prewarm,
            assets.bolt_bundle(look),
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
