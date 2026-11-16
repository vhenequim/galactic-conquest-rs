//! The match's shots and hits as the app shows them: every bolt in flight
//! drawn from [`battle_sim::Match::bolts`] as a streak between its last two
//! steps, and the match's events turned into effect messages ([`Impact`],
//! [`MuzzleFlashAt`]). Their sounds: [`crate::audio::route`].
//!
//! Bolts really leave the shooter's eye (the simulation's rule); their
//! streaks start at the muzzle the viewer sees, the human's first-person
//! rifle or a bot's drawn rifle, and join the true path over
//! `bolt.converge_distance` metres.
//!
//! Their look ([`BoltLook`]): in the GCW by team ([`look_of`]); in the
//! Clone Wars by the shooter's ordnance ([`ordnance_look`]: the DC-15A
//! blue, the E-5 and the B2's wrist blaster red), with a shape per weapon
//! ([`crate::tuning::BoltShape`]: the DC-15A long and thin, the E-5 short
//! and fat, the B2's doubled). Since you are always a clone, a red bolt is
//! always enemy fire.

use std::collections::{BTreeMap, BTreeSet};

use battle_scene::UnitData;
use battle_sim::events::MatchEvent;
use battle_sim::sim::BoltFlight;
use battle_sim::{BoltId, Match, SoldierId, TeamId};
use bevy::prelude::*;

use crate::TuningRes;
use crate::camera::{CameraView, WorldCamera, view_rotation, viewmodel_fov, world_fov};
use crate::effects::EffectAssets;
use crate::fpview::ViewmodelMuzzle;
use crate::game::{MatchRes, MatchRestarted, SimEvent};
use crate::soldiers::SoldierMuzzles;
use crate::tuning::{BoltShape, Tuning};
use crate::viewmodel::{carry_over, muzzle_in_view};

/// How a bolt looks: team 1's colour (`bolt.color`, red) or team 2's
/// (`bolt.enemy_color`, green) in the GCW, or the shooter's ordnance
/// colour and its weapon's shape in the Clone Wars.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BoltLook {
    Player,
    Enemy,
    /// The start colour of the gun's ordnance (`LaserGlowColor`, sRGB; the
    /// data's end colour is never used: a fade would derive it from this)
    /// and the weapon's shape.
    Ordnance {
        colour: [u8; 3],
        shape: BoltShape,
    },
}

/// The bolt colour of a team (the GCW).
pub fn look_of(team: TeamId) -> BoltLook {
    if team == TeamId::ONE { BoltLook::Player } else { BoltLook::Enemy }
}

/// The Republic's blue and the CIS's red, for a gun whose ordnance names
/// no colour.
pub const REPUBLIC_BLUE: [u8; 3] = [92, 136, 250];
pub const CIS_RED: [u8; 3] = [253, 43, 43];

/// The look of a class's bolts by its main gun's ordnance (`unit`, the
/// scene's numbers for the class): its colour (else the side's: `rep`
/// blue, any other red) and the shape `tuning` gives its weapon.
pub fn ordnance_look(unit: Option<&UnitData>, class: &str, tuning: &Tuning) -> BoltLook {
    let side_colour = if class.to_ascii_lowercase().starts_with("rep") { REPUBLIC_BLUE } else { CIS_RED };
    let colour = unit.and_then(|u| u.bolt_look()).and_then(|b| b.color).map_or(side_colour, |c| [c[0], c[1], c[2]]);
    let weapon = unit.and_then(|u| u.primary()).map(|w| w.class.as_str());
    BoltLook::Ordnance { colour, shape: tuning.bolt_shape(weapon) }
}

/// The bolt looks of a match: by team, or by each class's ordnance.
#[derive(Resource, Debug, Clone, Default)]
pub struct BoltLooks {
    /// The era colours bolts by ordnance (the Clone Wars).
    pub ordnance: bool,
    /// Each class's look ([`Match::classes`] order), when by ordnance.
    pub by_class: Vec<BoltLook>,
    /// The streak material of each class's colour.
    pub materials: Vec<Handle<StandardMaterial>>,
}

impl BoltLooks {
    /// The look of a soldier's bolts.
    pub fn of(&self, m: &Match, shooter: SoldierId, team: TeamId) -> BoltLook {
        match m.soldier(shooter) {
            Some(s) if self.ordnance => self.by_class.get(s.class).copied().unwrap_or(look_of(team)),
            _ => look_of(team),
        }
    }

    /// The streak material of a soldier's bolts, when by ordnance.
    pub fn material(&self, m: &Match, shooter: SoldierId) -> Option<Handle<StandardMaterial>> {
        let s = m.soldier(shooter).filter(|_| self.ordnance)?;
        self.materials.get(s.class).cloned()
    }
}

/// Works out the bolt looks of the match's classes at the start and when
/// the tuning changes (an era that colours bolts by team has none).
pub fn update_bolt_looks(
    game: Res<MatchRes>,
    map: Option<Res<crate::level::Map>>,
    tuning: Res<TuningRes>,
    mut looks: ResMut<BoltLooks>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let m = &game.0;
    let ordnance = crate::era::ordnance_bolts(map.as_ref().and_then(|map| map.0.era.as_ref()));
    if !tuning.is_changed() && looks.ordnance == ordnance && looks.by_class.len() == m.classes().len() {
        return;
    }
    looks.ordnance = ordnance;
    looks.by_class.clear();
    looks.materials.clear();
    if !ordnance {
        return;
    }
    let b = &tuning.0.bolt;
    for c in m.classes() {
        let look = ordnance_look(m.scene().unit(&c.class), &c.class, &tuning.0);
        looks.by_class.push(look);
        let colour = crate::effects::look_colour(look, b);
        looks.materials.push(materials.add(crate::effects::glow(colour, b.brightness)));
    }
}

/// A bolt stopped: sparks, a scorch mark and a flash of light.
#[derive(Message, Debug, Clone, Copy)]
pub struct Impact {
    pub point: Vec3,
    pub normal: Vec3,
    /// It hit a soldier, not the world.
    pub on_target: bool,
    pub look: BoltLook,
}

/// A shot left a muzzle here: a brief light.
#[derive(Message, Debug, Clone, Copy)]
pub struct MuzzleFlashAt {
    pub at: Vec3,
    pub look: BoltLook,
}

/// A drawn bolt.
#[derive(Component, Debug, Clone, Copy)]
pub struct BoltView {
    pub id: BoltId,
    /// From the true start (the eye) to where the streak starts (the muzzle).
    pub offset: Vec3,
    /// Its shape (the default for a bolt coloured by team).
    pub shape: BoltShape,
    /// The second streak of a doubled bolt (the B2's).
    pub twin: Option<Entity>,
}

/// Where a bolt's streaks sit across it: one in the middle, or two
/// `spacing` apart, side by side across its flight (horizontally).
pub fn streak_offsets(dir: Vec3, shape: &BoltShape) -> Vec<Vec3> {
    if shape.streaks <= 1 {
        return vec![Vec3::ZERO];
    }
    let side = dir.cross(Vec3::Y).try_normalize().unwrap_or(Vec3::X);
    let n = shape.streaks as usize;
    (0..n).map(|i| side * shape.spacing * (i as f32 - (n - 1) as f32 * 0.5)).collect()
}

/// The drawn bolts by id, and the muzzle offsets of shots not drawn yet.
#[derive(Resource, Debug, Clone, Default)]
pub struct BoltViews {
    pub by_id: BTreeMap<BoltId, Entity>,
    pub offsets: BTreeMap<BoltId, Vec3>,
}

/// Where the streak of a bolt is drawn: its head (between the last two
/// steps, `alpha` of the way), its direction and length. `travelled` is
/// the true distance flown at the last step, `step` the distance of one
/// step.
pub fn streak(
    b: &battle_sim::ballistics::Bolt,
    offset: Vec3,
    step: f32,
    alpha: f32,
    converge: f32,
    length: f32,
) -> (Vec3, f32) {
    let back = (step * (1.0 - alpha)).min(b.travelled).max(0.0);
    let flown = b.travelled - back;
    let f = if converge > 0.0 { (1.0 - flown / converge).clamp(0.0, 1.0) } else { 0.0 };
    let head = b.pos - b.dir * back + offset * f;
    (head, length.min(flown + 0.05).max(0.05))
}

/// Turns the match's events into effect messages, and keeps where each
/// new bolt's streak starts.
#[allow(clippy::too_many_arguments)]
pub fn route_events(
    mut events: MessageReader<SimEvent>,
    game: Res<MatchRes>,
    view: Res<CameraView>,
    tuning: Res<TuningRes>,
    muzzles: Res<SoldierMuzzles>,
    vm: Res<ViewmodelMuzzle>,
    looks: Res<BoltLooks>,
    mut bolts: ResMut<BoltViews>,
    mut impacts: MessageWriter<Impact>,
    mut flashes: MessageWriter<MuzzleFlashAt>,
    real: Query<&crate::fpview::FpRig>,
) {
    let m = &game.0;
    let t = &tuning.0;
    let me = m.human();
    let first_person = view.is_human(m);
    let team_of = |id| m.soldier(id).map_or(TeamId::ONE, |s| s.team);
    let real = real.single().ok().map(|f| f.tuning(t));
    for SimEvent(e) in events.read() {
        match e {
            MatchEvent::Shot { soldier, bolt, origin, dir, .. } => {
                let Some(s) = m.soldier(*soldier) else { continue };
                // A followed soldier's bolts leave its first-person rifle
                // when it has one (the B2's arms have none).
                let followed = view.eyes == Some(*soldier) && !first_person && vm.0.is_some();
                let muzzle = if Some(*soldier) == me && first_person || followed {
                    let fov = world_fov(t, s.gun.ads);
                    let offset = match vm.0 {
                        Some(p) => carry_over(p, viewmodel_fov(t, real), fov),
                        None => muzzle_in_view(s.gun.ads, viewmodel_fov(t, None), fov),
                    };
                    *origin + view_rotation(s.aim.view_yaw(), s.aim.view_pitch(), 0.0) * offset
                } else {
                    muzzles.0.get(soldier.index()).copied().flatten().unwrap_or(*origin + *dir * 0.5)
                };
                bolts.offsets.insert(*bolt, muzzle - *origin);
                let look = looks.of(m, *soldier, s.team);
                flashes.write(MuzzleFlashAt { at: muzzle + *dir * 0.3, look });
            }
            MatchEvent::Impact { shooter, point, normal, on_target, .. } => {
                impacts.write(Impact {
                    point: *point,
                    normal: *normal,
                    on_target: *on_target,
                    look: looks.of(m, *shooter, team_of(*shooter)),
                });
            }
            _ => {}
        }
    }
}

/// Narrowest a bolt is drawn, as an angle from the camera (radians): far
/// bolts stay a couple of pixels wide.
pub const MIN_BOLT_ANGLE: f32 = 0.0022;

/// Draws every bolt in flight, spawning and removing streaks as bolts
/// come and go.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn sync_bolts(
    mut commands: Commands,
    game: Res<MatchRes>,
    fixed: Res<Time<Fixed>>,
    tuning: Res<TuningRes>,
    assets: Option<Res<EffectAssets>>,
    looks: Res<BoltLooks>,
    mut views: ResMut<BoltViews>,
    mut restarted: MessageReader<MatchRestarted>,
    camera: Query<&Transform, (With<WorldCamera>, Without<BoltView>)>,
    mut q: Query<(&BoltView, &mut Transform, &mut Visibility)>,
    mut twins: Query<&mut Transform, (Without<BoltView>, Without<WorldCamera>)>,
) {
    let m = &game.0;
    let flights: &[BoltFlight] = m.bolts();
    if restarted.read().count() > 0 {
        views.offsets.clear();
    }
    let live: BTreeSet<BoltId> = flights.iter().map(|f| f.id).collect();
    views.by_id.retain(|id, e| {
        let keep = live.contains(id);
        if !keep {
            if let Ok((v, ..)) = q.get(*e)
                && let Some(t) = v.twin
            {
                commands.entity(t).despawn();
            }
            commands.entity(*e).despawn();
        }
        keep
    });
    let b = &tuning.0.bolt;
    let alpha = fixed.overstep_fraction();
    let eye = camera.single().map(|c| c.translation).ok();
    let place =
        |f: &BoltFlight, offset: Vec3, shape: &BoltShape, across: Vec3| {
            let step = f.bolt.speed * m.dt();
            let length = b.length * shape.length;
            let (head, len) = streak(&f.bolt, offset, step, alpha, b.converge_distance, length);
            let dir = f.bolt.dir;
            // The capsule mesh is 2 long on Y; stretched, its caps taper the streak.
            let centre = head - dir * (len * 0.5) + across;
            let thick = b.thickness * shape.thickness;
            let thickness = eye.map_or(thick, |e| thick.max(e.distance(centre) * MIN_BOLT_ANGLE));
            Transform::from_translation(centre)
                .with_rotation(Quat::from_rotation_arc(Vec3::Y, dir))
                .with_scale(Vec3::new(thickness, len * 0.5, thickness))
        };
    for f in flights {
        match views.by_id.get(&f.id) {
            Some(&e) => {
                if let Ok((v, mut t, mut vis)) = q.get_mut(e) {
                    let across = streak_offsets(f.bolt.dir, &v.shape);
                    *t = place(f, v.offset, &v.shape, across[0]);
                    *vis = Visibility::Visible;
                    if let (Some(twin), Some(a)) = (v.twin, across.get(1))
                        && let Ok(mut tt) = twins.get_mut(twin)
                    {
                        *tt = place(f, v.offset, &v.shape, *a);
                    }
                }
            }
            None => {
                let offset = views.offsets.remove(&f.id).unwrap_or(Vec3::ZERO);
                let look = looks.of(m, f.shooter, f.team);
                let shape = match look {
                    BoltLook::Ordnance { shape, .. } => shape,
                    _ => BoltShape::default(),
                };
                let material = looks.material(m, f.shooter);
                let across = streak_offsets(f.bolt.dir, &shape);
                let twin = across.get(1).map(|a| {
                    let mut t = commands.spawn((place(f, offset, &shape, *a), Visibility::Visible));
                    if let Some(assets) = &assets {
                        t.insert(assets.bolt_bundle(look, material.clone()));
                    }
                    t.id()
                });
                let mut e = commands.spawn((
                    BoltView { id: f.id, offset, shape, twin },
                    place(f, offset, &shape, across[0]),
                    Visibility::Visible,
                ));
                if let Some(a) = &assets {
                    e.insert(a.bolt_bundle(look, material));
                }
                let id = e.id();
                views.by_id.insert(f.id, id);
            }
        }
    }
    // Offsets of shots whose bolt never showed (stopped within the step).
    if views.offsets.len() > 256 {
        let cut = views.offsets.len() - 256;
        let old: Vec<BoltId> = views.offsets.keys().take(cut).copied().collect();
        for id in old {
            views.offsets.remove(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use battle_sim::ballistics::Bolt;

    #[test]
    fn streaks_trail_one_step_and_join_the_true_path() {
        let mut b = Bolt::new(Vec3::ZERO, Vec3::NEG_Z, 600.0, 500.0);
        let step = 5.0;
        b.pos = Vec3::new(0.0, 0.0, -10.0);
        b.travelled = 10.0;
        let offset = Vec3::new(0.2, -0.1, 0.0);
        // At the start of the frame the head is one step back, half joined.
        let (head, len) = streak(&b, offset, step, 0.0, 10.0, 3.0);
        assert!(head.abs_diff_eq(Vec3::new(0.1, -0.05, -5.0), 1e-5), "{head}");
        assert_eq!(len, 3.0);
        // At the end of it, on the true path.
        let (head, _) = streak(&b, offset, step, 1.0, 10.0, 3.0);
        assert!(head.abs_diff_eq(Vec3::new(0.0, 0.0, -10.0), 1e-5));
        // A new bolt never draws behind its start, and starts short.
        b.pos = Vec3::new(0.0, 0.0, -1.0);
        b.travelled = 1.0;
        let (head, len) = streak(&b, offset, step, 0.0, 10.0, 3.0);
        assert!(head.abs_diff_eq(offset, 1e-5), "{head}");
        assert!((len - 0.05).abs() < 1e-6);
        assert_eq!(look_of(TeamId::TWO), BoltLook::Enemy);
        assert_eq!(look_of(TeamId::ONE), BoltLook::Player);
    }

    /// The Clone Wars colour bolts by the shooter's ordnance: the DC-15A
    /// blue, the E-5 and the wrist blaster red; each weapon its shape.
    #[test]
    fn ordnance_looks_are_blue_for_the_republic_and_red_for_the_cis() {
        let scene = battle_scene::test_arena_cw();
        let t = Tuning::default();
        let look = |class: &str| ordnance_look(scene.unit(class), class, &t);
        let colour = |l: BoltLook| match l {
            BoltLook::Ordnance { colour, .. } => colour,
            other => panic!("{other:?}"),
        };
        let (clone, b1, b2) = (look("rep_inf_ep3_rifleman"), look("cis_inf_marine"), look("cis_inf_rifleman"));
        assert_eq!(colour(clone), REPUBLIC_BLUE);
        assert_eq!((colour(b1), colour(b2)), (CIS_RED, CIS_RED));
        let shape = |l: BoltLook| match l {
            BoltLook::Ordnance { shape, .. } => shape,
            _ => unreachable!(),
        };
        assert!(shape(clone).length > shape(b1).length && shape(clone).thickness < shape(b1).thickness);
        assert_eq!(shape(b2).streaks, 2);
        // No unit: the side's colour.
        assert_eq!(colour(ordnance_look(None, "rep_inf_x", &t)), REPUBLIC_BLUE);
        assert_eq!(colour(ordnance_look(None, "cis_inf_x", &t)), CIS_RED);
        // Two streaks of a doubled bolt, 6 cm apart across its flight.
        let o = streak_offsets(Vec3::NEG_Z, &shape(b2));
        assert_eq!(o.len(), 2);
        assert!(((o[0] - o[1]).length() - 0.06).abs() < 1e-5 && o[0].y == 0.0 && o[0].z.abs() < 1e-6);
        assert_eq!(streak_offsets(Vec3::NEG_Z, &BoltShape::default()), vec![Vec3::ZERO]);
    }

    /// In the GCW the look is the team's, whatever the class.
    #[test]
    fn team_looks_without_an_era() {
        let data = crate::level::MapData::synthetic(battle_scene::test_arena());
        let f = crate::game::MatchFactory::new(&data, Default::default(), Default::default(), true, 120);
        let (m, _) = f.build().unwrap();
        let looks = BoltLooks::default();
        assert_eq!(looks.of(&m, SoldierId(0), TeamId::ONE), BoltLook::Player);
        assert_eq!(looks.of(&m, SoldierId(9), TeamId::TWO), BoltLook::Enemy);
        assert!(looks.material(&m, SoldierId(0)).is_none());
    }
}
