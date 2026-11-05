//! Droid deaths (`docs/design/clone-wars.md` 8.3): a destroyed droid
//! breaks into the pieces its ODF names (the B1's five `bdroid_chunk`s,
//! read by [`battle_scene::load_wreck`]) with its explosion
//! (`cis_inf_droid_exp`), so a body lying whole is always a clone and a
//! wreck in pieces always a droid. A B1 killed by a headshot loses its
//! head first, popped upward; on some limb kills
//! ([`WreckTuning::arm_chance`]) its arm flies off first. The B2 has no
//! pieces of its own: it breaks into the B1's, larger
//! ([`WreckTuning::scale`]).
//!
//! Drawing only: every random number comes from a generator seeded by the
//! victim and the tick ([`draw_seed`]), never from the match's.

use battle_sim::events::MatchEvent;
use battle_sim::hitbox::Zone;
use battle_sim::soldier::Soldier;
use battle_sim::{SoldierId, Tick};
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::prelude::*;
use soldier::{SoldierAsset, Xform};

use crate::TuningRes;
use crate::effects::{EffectAssets, Flash, FxRng, Spark};
use crate::game::{MatchRes, MatchRestarted, SimEvent};
use crate::level::Map;
use crate::rig;
use crate::scenery::{TextureCache, mesh_from_part, standard_material};
use crate::tuning::WreckTuning;

/// True for a class that breaks into pieces when it dies: `HealthType`
/// `droid` (the B1, the B2).
pub fn is_droid(asset: &SoldierAsset) -> bool {
    asset.odf.health_type.as_deref().is_some_and(|h| h.eq_ignore_ascii_case("droid"))
}

/// Soldiers drawn as a wreck rather than their rig, by soldier index;
/// cleared when the soldier spawns again.
#[derive(Resource, Debug, Clone, Default)]
pub struct Wrecked(pub Vec<bool>);

/// One piece, ready to draw.
#[derive(Debug, Clone)]
pub struct PieceDraw {
    pub parts: Vec<(Handle<Mesh>, Handle<StandardMaterial>)>,
    /// The joint of the class's skeleton it flies off from.
    pub joint: Option<usize>,
    /// The ODF's `ChunkSpeed` (m/s) and `ChunkOmega` (rad/s).
    pub speed: f32,
    pub omega: Vec3,
    /// The model's centre, in its own space.
    pub centre: Vec3,
}

/// What a class leaves when it dies.
#[derive(Debug, Clone, Default)]
pub struct ClassWreck {
    pub pieces: Vec<PieceDraw>,
    /// The piece that is the head (on `bone_neck` or a head joint) and an
    /// arm (on an upper arm or forearm).
    pub head: Option<usize>,
    pub arm: Option<usize>,
    pub scale: f32,
    /// The explosion's name, for the log.
    pub explosion: Option<String>,
    /// Its light colour (linear), from `LightColor` or an orange fire.
    pub light: Color,
}

/// The wrecks by class index ([`battle_sim::Match::classes`] order).
#[derive(Resource, Debug, Clone, Default)]
pub struct WreckAssets {
    pub by_class: Vec<Option<ClassWreck>>,
    /// The explosion's smoke puff.
    pub puff_mesh: Handle<Mesh>,
    pub puff: Handle<StandardMaterial>,
}

/// A flying piece.
#[derive(Component, Debug, Clone, Copy)]
pub struct WreckPiece {
    pub velocity: Vec3,
    pub spin: Vec3,
    /// Seconds since it was made, and before it shows.
    pub age: f32,
    pub delay: f32,
    pub bounces: u8,
    pub resting: bool,
    pub scale: f32,
}

/// A smoke puff of an explosion: grows and thins.
#[derive(Component, Debug, Clone, Copy)]
pub struct Puff {
    pub age: f32,
    pub life: f32,
    pub velocity: Vec3,
    pub size: f32,
}

/// Which piece names are the head and an arm.
pub fn piece_roles(nodes: &[Option<&str>]) -> (Option<usize>, Option<usize>) {
    let has =
        |n: &Option<&str>, words: &[&str]| n.is_some_and(|n| words.iter().any(|w| n.to_ascii_lowercase().contains(w)));
    let head = nodes.iter().position(|n| has(n, &["neck", "head"]));
    let arm = nodes.iter().position(|n| has(n, &["upperarm", "forearm", "_arm"]));
    (head, arm)
}

/// The draw-only seed of a death: the victim and the tick, never the
/// match's own random numbers.
pub fn draw_seed(victim: SoldierId, tick: Tick) -> u64 {
    let mut x = (u64::from(victim.0) << 40) ^ tick ^ 0x9e37_79b9_7f4a_7c15;
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    (x ^ (x >> 31)) | 1
}

/// How a death throws a piece: its velocity and the delay before it shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Throw {
    pub velocity: Vec3,
    pub spin: Vec3,
    pub delay: f32,
}

/// The throws of a death: every piece outward from the body's centre
/// (`centre`, with each piece starting at `starts`) at its speed, up a
/// little; on a headshot the head goes first and straight up
/// (`head_pop`), on a limb kill the arm goes first in `arm_chance` of
/// deaths; the rest wait `pop_lead`. `away` is the shot's direction.
#[allow(clippy::too_many_arguments)]
pub fn throws(
    t: &WreckTuning,
    rng: &mut FxRng,
    starts: &[Vec3],
    centre: Vec3,
    pieces: &[PieceDraw],
    roles: (Option<usize>, Option<usize>),
    zone: Option<Zone>,
    away: Vec3,
) -> Vec<Throw> {
    let first = match zone {
        Some(Zone::Head) => roles.0,
        Some(Zone::Limb) if rng.unit() < t.arm_chance => roles.1,
        _ => None,
    };
    starts
        .iter()
        .zip(pieces)
        .enumerate()
        .map(|(i, (p, piece))| {
            let out = Vec3::new(p.x - centre.x, 0.0, p.z - centre.z).normalize_or(Vec3::X);
            let jitter = Vec3::new(rng.unit() - 0.5, rng.unit() * 0.5, rng.unit() - 0.5);
            let speed = piece.speed * t.speed_scale * (0.7 + 0.6 * rng.unit());
            let mut v = (out + Vec3::Y * 0.6 + away * 0.4 + jitter).normalize_or(Vec3::Y) * speed;
            let spin = piece.omega * Vec3::new(rng.unit() * 2.0 - 1.0, rng.unit() * 2.0 - 1.0, rng.unit() * 2.0 - 1.0);
            let delay = match first {
                Some(f) if f == i => {
                    v = if zone == Some(Zone::Head) {
                        Vec3::new(v.x * 0.2, t.head_pop, v.z * 0.2) + away * 1.5
                    } else {
                        v + out * speed
                    };
                    0.0
                }
                Some(_) => t.pop_lead,
                None => 0.0,
            };
            Throw { velocity: v, spin, delay }
        })
        .collect()
}

/// Builds every class's wreck meshes from the map's loaded wrecks.
pub fn setup_wrecks(
    mut commands: Commands,
    game: Res<MatchRes>,
    map: Option<Res<Map>>,
    tuning: Res<TuningRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let m = &game.0;
    let mut out = WreckAssets {
        by_class: vec![None; m.classes().len()],
        puff_mesh: meshes.add(Sphere::new(0.5).mesh().ico(2).unwrap_or_else(|_| Sphere::new(0.5).mesh().build())),
        puff: materials.add(StandardMaterial {
            base_color: Color::srgba(0.16, 0.15, 0.14, 0.55),
            alpha_mode: AlphaMode::Blend,
            perceptual_roughness: 1.0,
            ..default()
        }),
    };
    if let Some(map) = map.as_deref() {
        let data = &map.0;
        for (i, class) in m.classes().iter().enumerate() {
            let (Some(w), Some(asset)) = (data.wrecks.get(&class.class), data.class_asset(&class.class)) else {
                continue;
            };
            let mut cache = TextureCache::default();
            let tint = tuning.0.wrecks.tint.get(&class.class).copied();
            let pieces: Vec<PieceDraw> = w
                .chunks
                .iter()
                .map(|c| {
                    let parts = c
                        .model
                        .parts
                        .iter()
                        .filter_map(|p| {
                            let mesh = mesh_from_part(p)?;
                            let tex = cache.get(p.material.texture.as_deref(), &w.textures, &mut images);
                            let mut mat = standard_material(&p.material, tex);
                            if let Some([r, g, b]) = tint {
                                let c = mat.base_color.to_linear();
                                mat.base_color = Color::linear_rgba(c.red * r, c.green * g, c.blue * b, c.alpha);
                            }
                            Some((meshes.add(mesh), materials.add(mat)))
                        })
                        .collect();
                    let b = c.model.bounds;
                    PieceDraw {
                        parts,
                        joint: c.node.as_deref().and_then(|n| asset.rig.skeleton.find(n)),
                        speed: c.speed,
                        omega: Vec3::from(c.omega),
                        centre: Vec3::new(b[0], b[1], b[2]),
                    }
                })
                .collect();
            let nodes: Vec<Option<&str>> = w.chunks.iter().map(|c| c.node.as_deref()).collect();
            let (head, arm) = piece_roles(&nodes);
            let light = w
                .explosion
                .as_ref()
                .and_then(|e| e.light_color)
                .map_or(Color::srgb(1.0, 0.62, 0.3), |c| Color::srgb_u8(c[0], c[1], c[2]));
            let scale = tuning.0.wrecks.scale.get(&class.class).copied().unwrap_or(1.0);
            info!(
                "wreck of {}: {} pieces x{scale}, explosion {:?}{}",
                class.class,
                pieces.len(),
                w.explosion.as_ref().map(|e| (&e.name, &e.effect)),
                if w.warnings.is_empty() { String::new() } else { format!(", {:?}", w.warnings) }
            );
            out.by_class[i] = Some(ClassWreck {
                pieces,
                head,
                arm,
                scale,
                explosion: w.explosion.as_ref().map(|e| e.name.clone()),
                light,
            });
        }
    }
    commands.insert_resource(out);
    commands.insert_resource(Wrecked(vec![false; m.soldiers().len()]));
}

/// The joints of a soldier's current pose in the world, if it is rigged.
fn joint_world(s: &Soldier, joint: Option<usize>, root: &Xform) -> Option<Vec3> {
    let pose = s.animator.as_ref()?.model_pose();
    let p = root.then(pose.get(joint?)?).translation;
    let v = Vec3::from(p);
    v.is_finite().then_some(v)
}

/// On a droid's death: hides its rig, throws its pieces and plays its
/// explosion. Pieces fly, bounce on the floor, lie, then sink away.
#[allow(clippy::too_many_arguments)]
pub fn break_droids(
    mut commands: Commands,
    time: Res<Time>,
    game: Res<MatchRes>,
    tuning: Res<TuningRes>,
    assets: Option<Res<WreckAssets>>,
    effects: Option<Res<EffectAssets>>,
    mut wrecked: ResMut<Wrecked>,
    mut events: MessageReader<SimEvent>,
    mut restarted: MessageReader<MatchRestarted>,
    mut pieces: Query<(Entity, &mut WreckPiece, &mut Transform, &mut Visibility), Without<Puff>>,
    mut puffs: Query<(Entity, &mut Puff, &mut Transform), Without<WreckPiece>>,
) {
    let Some(assets) = assets else { return };
    let m = &game.0;
    let t = &tuning.0.wrecks;
    if wrecked.0.len() != m.soldiers().len() {
        wrecked.0 = vec![false; m.soldiers().len()];
    }
    if restarted.read().count() > 0 {
        wrecked.0.fill(false);
        for (e, ..) in &pieces {
            commands.entity(e).despawn();
        }
        for (e, ..) in &puffs {
            commands.entity(e).despawn();
        }
    }
    for SimEvent(e) in events.read() {
        match e {
            MatchEvent::Spawned { soldier, .. } => {
                if let Some(w) = wrecked.0.get_mut(soldier.index()) {
                    *w = false;
                }
            }
            MatchEvent::Killed { victim, zone, .. } => {
                let Some(s) = m.soldier(*victim) else { continue };
                let Some(Some(w)) = assets.by_class.get(s.class) else { continue };
                if wrecked.0.get(victim.index()).copied().unwrap_or(true) {
                    continue;
                }
                wrecked.0[victim.index()] = true;
                let heading = crate::soldiers::heading(s);
                let rot = Quat::from_rotation_y(heading);
                let root = rig::xform(rot, s.mover.feet);
                let centre = s.mover.feet + Vec3::Y * 1.0;
                let starts: Vec<Vec3> =
                    w.pieces.iter().map(|p| joint_world(s, p.joint, &root).unwrap_or(centre)).collect();
                // The shot came from the killer, if any.
                let away = match e {
                    MatchEvent::Killed { killer: Some(k), .. } => m
                        .soldier(*k)
                        .map(|k| (s.mover.feet - k.mover.feet).with_y(0.0).normalize_or_zero())
                        .unwrap_or_default(),
                    _ => Vec3::ZERO,
                };
                let mut rng = FxRng(draw_seed(*victim, m.tick()));
                let ts = throws(t, &mut rng, &starts, centre, &w.pieces, (w.head, w.arm), *zone, away);
                for ((piece, start), th) in w.pieces.iter().zip(&starts).zip(ts) {
                    let at = Transform::from_translation(*start).with_rotation(rot).with_scale(Vec3::splat(w.scale));
                    let root_e = commands
                        .spawn((
                            WreckPiece {
                                velocity: th.velocity,
                                spin: th.spin,
                                age: 0.0,
                                delay: th.delay,
                                bounces: 0,
                                resting: false,
                                scale: w.scale,
                            },
                            at,
                            if th.delay > 0.0 { Visibility::Hidden } else { Visibility::Visible },
                        ))
                        .id();
                    for (mesh, mat) in &piece.parts {
                        let child = commands
                            .spawn((
                                Mesh3d(mesh.clone()),
                                MeshMaterial3d(mat.clone()),
                                // The piece turns about its own centre.
                                Transform::from_translation(-piece.centre),
                            ))
                            .id();
                        commands.entity(root_e).add_child(child);
                    }
                }
                explode(
                    &mut commands,
                    &assets,
                    effects.as_deref(),
                    w,
                    centre,
                    &mut FxRng(draw_seed(*victim, !m.tick())),
                );
            }
            _ => {}
        }
    }
    let dt = time.delta_secs().min(0.1);
    let g = 9.81;
    for (e, mut p, mut tf, mut vis) in &mut pieces {
        p.age += dt;
        if p.age < p.delay {
            continue;
        }
        if *vis == Visibility::Hidden {
            *vis = Visibility::Visible;
        }
        let life = p.age - p.delay;
        if life > t.life + t.fade {
            commands.entity(e).despawn();
            continue;
        }
        if life > t.life {
            // Sinks and shrinks away.
            let k = ((life - t.life) / t.fade).clamp(0.0, 1.0);
            tf.scale = Vec3::splat(p.scale * (1.0 - k).max(0.02));
            tf.translation.y -= 0.15 * dt;
            continue;
        }
        if p.resting {
            continue;
        }
        p.velocity.y -= g * dt;
        let next = tf.translation + p.velocity * dt;
        let floor = m.scene().floor_below(next.x, next.z, tf.translation.y + 0.05);
        let rest_at = floor.map(|f| f + 0.06 * p.scale);
        match rest_at {
            Some(f) if next.y <= f && p.velocity.y < 0.0 => {
                tf.translation = next.with_y(f);
                p.bounces += 1;
                p.velocity = Vec3::new(p.velocity.x * 0.5, -p.velocity.y * 0.3, p.velocity.z * 0.5);
                p.spin *= 0.5;
                if p.bounces >= 3 || p.velocity.y < 0.6 {
                    p.resting = true;
                }
            }
            _ => tf.translation = next,
        }
        let spin = p.spin * dt;
        tf.rotation = Quat::from_euler(EulerRot::XYZ, spin.x, spin.y, spin.z) * tf.rotation;
    }
    for (e, mut p, mut tf) in &mut puffs {
        p.age += dt;
        if p.age >= p.life {
            commands.entity(e).despawn();
            continue;
        }
        let k = p.age / p.life;
        tf.translation += p.velocity * dt;
        tf.scale = Vec3::splat(p.size * (0.4 + 1.2 * k.sqrt()) * (1.0 - k * k).max(0.05));
    }
}

/// The explosion of a droid's death (the data's `cis_inf_droid_exp` names
/// a particle effect, `cis_sfx_droid_explosion`, that is not drawn): a
/// flash of light, sparks and a few puffs of smoke.
fn explode(
    commands: &mut Commands,
    assets: &WreckAssets,
    effects: Option<&EffectAssets>,
    w: &ClassWreck,
    at: Vec3,
    rng: &mut FxRng,
) {
    commands.spawn((
        Flash { life: 0.3, max_life: 0.3, intensity: 400_000.0 },
        PointLight { color: w.light, intensity: 400_000.0, range: 9.0, shadow_maps_enabled: false, ..default() },
        Transform::from_translation(at),
    ));
    if let Some(fx) = effects {
        for _ in 0..18 {
            let dir = (rng.hemisphere(Vec3::Y) + Vec3::Y * 0.3).normalize_or_zero();
            let speed = 3.0 + rng.unit() * 6.0;
            let life = 0.25 + rng.unit() * 0.35;
            commands.spawn((
                Spark { velocity: dir * speed, life, max_life: life },
                Mesh3d(fx.spark_mesh.clone()),
                MeshMaterial3d(fx.spark.clone()),
                Transform::from_translation(at).with_scale(Vec3::splat(1.5)),
                NotShadowCaster,
            ));
        }
    }
    for _ in 0..4 {
        let off = Vec3::new(rng.unit() - 0.5, rng.unit() * 0.4, rng.unit() - 0.5) * 0.6;
        let size = (0.5 + rng.unit() * 0.4) * w.scale;
        commands.spawn((
            Puff { age: 0.0, life: 1.4 + rng.unit() * 0.6, velocity: Vec3::Y * 0.5 + off, size },
            Mesh3d(assets.puff_mesh.clone()),
            MeshMaterial3d(assets.puff.clone()),
            Transform::from_translation(at + off).with_scale(Vec3::splat(size * 0.4)),
            NotShadowCaster,
            NotShadowReceiver,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece() -> PieceDraw {
        PieceDraw { parts: vec![], joint: None, speed: 8.0, omega: Vec3::splat(4.0), centre: Vec3::ZERO }
    }

    #[test]
    fn pieces_are_named_by_their_joint() {
        let nodes = [
            Some("bone_neck"),
            Some("bone_l_upperarm"),
            Some("bone_l_calf"),
            Some("bone_r_thigh"),
            Some("bone_a_spine"),
        ];
        assert_eq!(piece_roles(&nodes), (Some(0), Some(1)));
        assert_eq!(piece_roles(&[None, Some("bone_pelvis")]), (None, None));
    }

    #[test]
    fn a_headshot_pops_the_head_up_first() {
        let t = WreckTuning::default();
        let pieces = vec![piece(); 5];
        let starts = [Vec3::new(0.0, 1.6, 0.0), Vec3::new(-0.3, 1.3, 0.0), Vec3::ZERO, Vec3::X, Vec3::Y];
        let mut rng = FxRng(draw_seed(SoldierId(7), 1200));
        let th = throws(&t, &mut rng, &starts, Vec3::Y, &pieces, (Some(0), Some(1)), Some(Zone::Head), Vec3::X);
        assert_eq!(th.len(), 5);
        assert_eq!(th[0].delay, 0.0);
        assert!(th[0].velocity.y >= t.head_pop, "{:?}", th[0]);
        assert!(th[1..].iter().all(|x| x.delay == t.pop_lead));
        // A body shot: everything at once.
        let th = throws(&t, &mut rng, &starts, Vec3::Y, &pieces, (Some(0), Some(1)), Some(Zone::Torso), Vec3::X);
        assert!(th.iter().all(|x| x.delay == 0.0));
    }

    /// The arm flies off first on about 40% of limb kills, the same for
    /// the same victim and tick.
    #[test]
    fn the_arm_goes_first_on_some_limb_kills() {
        let t = WreckTuning::default();
        let pieces = vec![piece(); 5];
        let starts = [Vec3::ZERO; 5];
        let first = |victim: u16, tick: Tick| {
            let mut rng = FxRng(draw_seed(SoldierId(victim), tick));
            throws(&t, &mut rng, &starts, Vec3::Y, &pieces, (Some(0), Some(1)), Some(Zone::Limb), Vec3::Z)[2].delay
                > 0.0
        };
        let n: u32 = 2000;
        let arms = (0..n).filter(|&i: &u32| first((i % 60) as u16, u64::from(i) * 37)).count();
        let share = arms as f32 / n as f32;
        assert!((share - 0.4).abs() < 0.05, "{share}");
        assert_eq!(first(12, 999), first(12, 999), "draw-only and repeatable");
        assert_ne!(draw_seed(SoldierId(1), 2), draw_seed(SoldierId(2), 1));
    }
}
