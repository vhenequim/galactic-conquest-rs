//! The player: input (raw mouse and keyboard, or a script), the fixed-step
//! simulation of the controller and the rifle, health, regeneration and
//! respawn.
//!
//! Mouse look is applied every rendered frame for the lowest latency;
//! movement and the rifle step at the fixed rate and read the current
//! view. Presses (jump, crouch, reload) are latched until a fixed step
//! consumes them, so none is lost or doubled at any frame rate.

use avian3d::character_controller::move_and_slide::MoveAndSlide;
use avian3d::prelude::SpatialQuery;
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PresentMode, PrimaryWindow};

use crate::TuningRes;
use crate::audio::{Sound, SoundKind};
use crate::camera::{view_rotation, world_fov};
use crate::combat::{BoltDamage, BoltLook, FireBolt, FollowInterp, Health, Interp, Target};
use crate::hitbox::mannequin;
use crate::movement::{MoveInput, MoveState};
use crate::physics::AvianWorld;
use crate::script::{Action, Button, Press, ScriptRunner};
use crate::viewmodel::{carry_over, muzzle_in_view};
use crate::weapon::{Aim, WeaponInput, WeaponState};

/// The player's team (bolts never hit their own team).
pub const PLAYER_TEAM: u8 = 1;

/// Marks the player entity.
#[derive(Component, Debug, Clone, Copy)]
pub struct Player;

/// The character controller's state.
#[derive(Component, Debug, Clone)]
pub struct Mover(pub MoveState);

/// The rifle's state.
#[derive(Component, Debug, Clone)]
pub struct Gun(pub WeaponState);

/// The view, and the recoil before the last fixed step (for interpolation).
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct PlayerAim {
    pub aim: Aim,
    pub recoil_prev: Vec2,
}

/// Seconds until respawn while dead.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct Respawn(pub f32);

/// Where the player starts and respawns.
#[derive(Resource, Debug, Clone, Copy)]
pub struct PlayerSpawn {
    pub feet: Vec3,
    /// Degrees; 0 looks along -Z.
    pub yaw: f32,
}

impl Default for PlayerSpawn {
    fn default() -> Self {
        PlayerSpawn { feet: Vec3::ZERO, yaw: 0.0 }
    }
}

/// What the player wants, from the keyboard and mouse or a script.
#[derive(Resource, Debug, Clone, Default)]
pub struct PlayerIntent {
    /// x right, y forward.
    pub wish: Vec2,
    pub fire: bool,
    pub ads: bool,
    pub sprint: bool,
    pub crouch: bool,
    pub walk: bool,
    pub jump_held: bool,
    /// Latched presses, cleared by the next fixed step.
    pub jump_pressed: bool,
    pub crouch_pressed: bool,
    pub reload_pressed: bool,
    pub respawn_pressed: bool,
}

/// What the fixed steps did since the last frame, for the camera's feel.
#[derive(Resource, Debug, Clone, Default)]
pub struct Feel {
    /// Strongest landing (downward speed).
    pub landed: Option<f32>,
    pub shots: u32,
    /// Mouse turn this frame, degrees (for viewmodel sway).
    pub look: Vec2,
}

/// The player's numbers for the HUD and the debug overlay.
#[derive(Resource, Debug, Clone, Default)]
pub struct PlayerStatus {
    pub spread: f32,
    pub speed: f32,
    pub vertical_speed: f32,
    pub state: &'static str,
    pub recoil: Vec2,
    pub pattern_index: u32,
    pub bloom: f32,
    pub fov_deg: f32,
}

/// Input options decided at start.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct InputMode {
    /// A script drives the player; the keyboard and mouse are ignored.
    pub scripted: bool,
}

/// The debug overlay is shown.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct DebugOverlay(pub bool);

/// The player takes no lasting damage (script `god on`).
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct GodMode(pub bool);

/// A running script and its clock (simulation seconds).
#[derive(Resource, Debug, Clone)]
pub struct ScriptState {
    pub runner: ScriptRunner,
    pub clock: f32,
    pub quit: bool,
}

/// Screenshots asked for and not yet taken.
#[derive(Resource, Debug, Clone, Default)]
pub struct ShotRequests(pub Vec<std::path::PathBuf>);

/// Spawns the player at the spawn point.
pub fn spawn_player(mut commands: Commands, tuning: Res<TuningRes>, spawn: Res<PlayerSpawn>) {
    let t = &tuning.0;
    let aim = Aim { yaw: spawn.yaw, pitch: 0.0, recoil: Vec2::ZERO };
    commands.spawn((
        Player,
        Name::new("player"),
        Mover(MoveState::new(spawn.feet, &t.movement)),
        Gun(WeaponState::new(&t.weapon, 1)),
        PlayerAim { aim, recoil_prev: Vec2::ZERO },
        Interp::at(spawn.feet),
        Target { team: PLAYER_TEAM, hitboxes: Vec::new() },
        Health::new(t.player.health),
        Transform::from_translation(spawn.feet),
        FollowInterp,
    ));
}

/// Keyboard and mouse into [`PlayerIntent`]; mouse look straight into the
/// aim. Esc frees the cursor, a click captures it, F3 toggles the debug
/// overlay, F7 v-sync, K respawns.
#[allow(clippy::too_many_arguments)]
pub fn read_input(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    mut tuning: ResMut<TuningRes>,
    mut intent: ResMut<PlayerIntent>,
    mut feel: ResMut<Feel>,
    mut overlay: ResMut<DebugOverlay>,
    mut windows: Query<(&mut Window, &mut CursorOptions), With<PrimaryWindow>>,
    mut player: Query<(&mut PlayerAim, &Gun), With<Player>>,
) {
    if keys.just_pressed(KeyCode::F3) {
        overlay.0 = !overlay.0;
    }
    if keys.just_pressed(KeyCode::F7) {
        let v = !tuning.0.input.vsync;
        tuning.0.input.vsync = v;
    }
    if mode.scripted {
        return;
    }
    let Ok((window, mut cursor)) = windows.single_mut() else { return };
    // Out of focus: free the cursor and drop every input, so held buttons
    // stop and the click that brings the window back only captures it.
    if !window.focused {
        if cursor.grab_mode != CursorGrabMode::None {
            cursor.grab_mode = CursorGrabMode::None;
            cursor.visible = true;
        }
        *intent = PlayerIntent::default();
        return;
    }
    if keys.just_pressed(KeyCode::Escape) {
        cursor.grab_mode = CursorGrabMode::None;
        cursor.visible = true;
    }
    if buttons.just_pressed(MouseButton::Left) && cursor.grab_mode == CursorGrabMode::None {
        cursor.grab_mode = CursorGrabMode::Locked;
        cursor.visible = false;
        return;
    }
    let captured = cursor.grab_mode != CursorGrabMode::None;
    if !captured {
        *intent = PlayerIntent::default();
        return;
    }
    let t = &tuning.0;
    let axis = |pos: KeyCode, neg: KeyCode| f32::from(keys.pressed(pos)) - f32::from(keys.pressed(neg));
    intent.wish =
        Vec2::new(axis(KeyCode::KeyD, KeyCode::KeyA), axis(KeyCode::KeyW, KeyCode::KeyS)).clamp_length_max(1.0);
    intent.fire = buttons.pressed(MouseButton::Left);
    intent.ads = buttons.pressed(MouseButton::Right);
    intent.sprint = keys.pressed(KeyCode::ShiftLeft);
    intent.walk = keys.pressed(KeyCode::AltLeft);
    intent.jump_held = keys.pressed(KeyCode::Space);
    intent.jump_pressed |= keys.just_pressed(KeyCode::Space);
    let crouch_key = keys.just_pressed(KeyCode::ControlLeft) || keys.just_pressed(KeyCode::KeyC);
    intent.crouch_pressed |= crouch_key;
    if t.input.crouch_toggle {
        if crouch_key {
            intent.crouch = !intent.crouch;
        }
    } else {
        intent.crouch = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::KeyC);
    }
    intent.reload_pressed |= keys.just_pressed(KeyCode::KeyR);
    intent.respawn_pressed |= keys.just_pressed(KeyCode::KeyK);

    // Raw mouse counts, no smoothing; ADS scales by the zoom
    // (focal-length matching) times the ADS setting.
    if let Ok((mut aim, gun)) = player.single_mut() {
        let ads = gun.0.ads;
        let hip = (world_fov(t, 0.0) * 0.5).tan();
        let now = (world_fov(t, ads) * 0.5).tan();
        let scale = now / hip * (1.0 + (t.input.ads_sensitivity - 1.0) * ads);
        let k = t.input.degrees_per_count() * scale;
        let invert = if t.input.invert_y { -1.0 } else { 1.0 };
        let delta = Vec2::new(motion.delta.x * k, -motion.delta.y * k * invert);
        if delta != Vec2::ZERO {
            aim.aim.look(delta);
            feel.look += delta;
        }
    }
}

/// Applies v-sync changes to the window.
pub fn apply_vsync(tuning: Res<TuningRes>, mut windows: Query<&mut Window, With<PrimaryWindow>>) {
    let want = if tuning.0.input.vsync { PresentMode::AutoVsync } else { PresentMode::AutoNoVsync };
    for mut w in &mut windows {
        if w.present_mode != want {
            w.present_mode = want;
        }
    }
}

/// Plays the script: runs its due actions and turns, on the simulation
/// clock.
#[allow(clippy::too_many_arguments)]
pub fn drive_script(
    mut commands: Commands,
    time: Res<Time>,
    state: Option<ResMut<ScriptState>>,
    mut intent: ResMut<PlayerIntent>,
    mut overlay: ResMut<DebugOverlay>,
    mut god: ResMut<GodMode>,
    mut shots: ResMut<ShotRequests>,
    mut feel: ResMut<Feel>,
    mut player: Query<(&mut PlayerAim, &mut Mover, &mut Interp), With<Player>>,
) {
    let Some(mut state) = state else { return };
    let dt = time.delta_secs();
    state.clock += dt;
    let clock = state.clock;
    let actions = state.runner.due(clock);
    let turn = state.runner.turn(dt);
    let Ok((mut aim, mut mover, mut interp)) = player.single_mut() else { return };
    for a in actions {
        match a {
            Action::Teleport { feet, yaw, pitch } => {
                mover.0.feet = feet;
                mover.0.velocity = Vec3::ZERO;
                interp.snap(feet);
                aim.aim = Aim { yaw, pitch, recoil: Vec2::ZERO };
                aim.recoil_prev = Vec2::ZERO;
            }
            Action::Move { forward, right } => intent.wish = Vec2::new(right, forward).clamp_length_max(1.0),
            Action::Look { delta, .. } => {
                aim.aim.look(delta);
                feel.look += delta;
            }
            Action::LookAt { yaw, pitch } => {
                aim.aim.yaw = yaw;
                aim.aim.pitch = pitch;
            }
            Action::Hold { button, on } => match button {
                Button::Fire => intent.fire = on,
                Button::Ads => intent.ads = on,
                Button::Sprint => intent.sprint = on,
                Button::Crouch => {
                    intent.crouch_pressed |= on && !intent.crouch;
                    intent.crouch = on;
                }
                Button::Walk => intent.walk = on,
                Button::Jump => {
                    intent.jump_pressed |= on && !intent.jump_held;
                    intent.jump_held = on;
                }
            },
            Action::Press(p) => match p {
                Press::Jump => intent.jump_pressed = true,
                Press::Crouch => intent.crouch_pressed = true,
                Press::Reload => intent.reload_pressed = true,
                Press::Respawn => intent.respawn_pressed = true,
            },
            Action::Shot(path) => shots.0.push(path),
            Action::Debug(on) => overlay.0 = on,
            Action::God(on) => god.0 = on,
            Action::Slowmo(f) => commands.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_secs_f64(crate::SCRIPT_FRAME * f64::from(f)),
            )),
            Action::Quit => state.quit = true,
        }
    }
    if turn != Vec2::ZERO {
        aim.aim.look(turn);
        feel.look += turn;
    }
}

/// One fixed step of the player: controller, rifle, shots, hitboxes.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn simulate_player(
    time: Res<Time>,
    tuning: Res<TuningRes>,
    spatial: SpatialQuery,
    mover_query: MoveAndSlide,
    mut intent: ResMut<PlayerIntent>,
    mut feel: ResMut<Feel>,
    mut status: ResMut<PlayerStatus>,
    mut fire: MessageWriter<FireBolt>,
    mut sounds: MessageWriter<Sound>,
    vm_muzzle: Res<crate::fpview::ViewmodelMuzzle>,
    mut player: Query<
        (Entity, &mut Mover, &mut Gun, &mut PlayerAim, &mut Interp, &mut Target, &Health),
        (With<Player>, Without<Respawn>),
    >,
) {
    let Ok((entity, mut mover, mut gun, mut aim, mut interp, mut target, health)) = player.single_mut() else {
        return;
    };
    let t = &tuning.0;
    let dt = time.delta_secs();
    let world = AvianWorld { query: &spatial, mover: &mover_query };
    aim.recoil_prev = aim.aim.recoil;
    if health.is_dead() {
        return;
    }

    let jump_pressed = std::mem::take(&mut intent.jump_pressed);
    let crouch_pressed = std::mem::take(&mut intent.crouch_pressed);
    let reload_pressed = std::mem::take(&mut intent.reload_pressed);
    // Aiming, firing or reloading cancels a sprint.
    let sprint = intent.sprint && !intent.fire && !intent.ads && !gun.0.holds_sprint(reload_pressed, &t.weapon);
    let input = MoveInput {
        wish: intent.wish,
        yaw: aim.aim.view_yaw().to_radians(),
        jump_pressed,
        jump_held: intent.jump_held,
        crouch: intent.crouch,
        crouch_pressed,
        sprint,
        walk: intent.walk,
        ads: gun.0.ads,
    };
    let m = &mut mover.0;
    let ev = m.step(&input, &t.movement, &world, dt);
    if ev.footstep && m.grounded {
        let v = (m.speed() / t.movement.run_speed).clamp(0.3, 1.2);
        sounds.write(Sound { kind: SoundKind::Footstep, volume: 0.5 * v });
    }
    if let Some(speed) = ev.landed {
        feel.landed = Some(feel.landed.map_or(speed, |s: f32| s.max(speed)));
        if speed > 4.0 {
            sounds.write(Sound { kind: SoundKind::Land, volume: (speed / 10.0).min(1.0) });
        }
    }

    let winput = WeaponInput {
        trigger: intent.fire,
        ads: intent.ads,
        reload: reload_pressed,
        sprinting: m.sprinting,
        blocked: m.is_mantling(),
        speed_frac: m.speed() / t.movement.run_speed,
        airborne: !m.grounded,
        crouched: m.crouched,
    };
    let wev = gun.0.tick(&winput, &t.weapon, dt);
    let eye = m.eye_position();
    for shot in &wev.shots {
        // The shot leaves where the crosshair is, then the view kicks.
        let view = view_rotation(aim.aim.view_yaw(), aim.aim.view_pitch(), 0.0);
        let cone = Quat::from_euler(EulerRot::YXZ, (-shot.spread.x).to_radians(), shot.spread.y.to_radians(), 0.0);
        let dir = view * cone * Vec3::NEG_Z;
        let fov = world_fov(t, gun.0.ads);
        let offset = match vm_muzzle.0 {
            Some(p) => carry_over(p, crate::camera::viewmodel_fov(t, true), fov),
            None => muzzle_in_view(gun.0.ads, crate::camera::viewmodel_fov(t, false), fov),
        };
        let muzzle = eye + view * offset;
        fire.write(FireBolt {
            origin: eye,
            dir,
            muzzle: Some(muzzle),
            speed: t.bolt.speed,
            age: shot.age,
            team: PLAYER_TEAM,
            shooter: Some(entity),
            damage: BoltDamage::Rifle,
            look: BoltLook::Player,
        });
        aim.aim.kick(shot.kick);
        sounds.write(Sound::new(SoundKind::Blaster));
        feel.shots += 1;
    }
    if wev.dry_fire {
        sounds.write(Sound::new(SoundKind::DryFire));
    }
    if wev.reload_started {
        sounds.write(Sound::new(SoundKind::Reload));
    }
    let since = gun.0.since_shot;
    aim.aim.recover(since, &t.weapon.recoil, dt);

    interp.push(m.feet);
    let height = if m.crouched { t.movement.crouch_height } else { t.movement.stand_height };
    let yaw = aim.aim.view_yaw().to_radians();
    target.hitboxes = mannequin(height).iter().map(|h| h.placed(m.feet, yaw)).collect();

    *status = PlayerStatus {
        spread: gun.0.spread(&winput, &t.weapon),
        speed: m.speed(),
        vertical_speed: m.velocity.y,
        state: m.label(),
        recoil: aim.aim.recoil,
        pattern_index: gun.0.pattern_index,
        bloom: gun.0.bloom,
        fov_deg: world_fov(t, gun.0.ads).to_degrees(),
    };
}

/// Health regeneration, death (also in kill zones), and respawn after a
/// delay or at once on request, at the next spawn point of the cycle.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn player_health(
    mut commands: Commands,
    time: Res<Time>,
    tuning: Res<TuningRes>,
    mut spawn: ResMut<PlayerSpawn>,
    mut intent: ResMut<PlayerIntent>,
    god: Res<GodMode>,
    zones: Option<Res<crate::level::KillZones>>,
    cycle: Option<ResMut<crate::level::SpawnCycle>>,
    mut player: Query<
        (Entity, &mut Health, &mut Mover, &mut Gun, &mut PlayerAim, &mut Interp, &mut Target, Option<&mut Respawn>),
        With<Player>,
    >,
) {
    let Ok((e, mut health, mut mover, mut gun, mut aim, mut interp, mut target, respawn)) = player.single_mut() else {
        return;
    };
    let t = &tuning.0;
    let dt = time.delta_secs();
    health.since_damage += dt;
    if god.0 && respawn.is_none() {
        health.current = health.max;
    }
    if respawn.is_none() && zones.is_some_and(|z| z.kills(mover.0.feet)) {
        health.current = 0.0;
    }
    let respawn_now = std::mem::take(&mut intent.respawn_pressed);
    if respawn_now && respawn.is_none() {
        commands.entity(e).insert(Respawn(0.0));
        target.hitboxes.clear();
        return;
    }
    match respawn {
        None if health.is_dead() => {
            commands.entity(e).insert(Respawn(t.player.respawn_time));
            target.hitboxes.clear();
        }
        None => {
            if t.player.regen_rate > 0.0 && health.since_damage >= t.player.regen_delay {
                health.current = (health.current + t.player.regen_rate * dt).min(health.max);
            }
        }
        Some(mut r) => {
            if respawn_now {
                r.0 = 0.0;
            }
            r.0 -= dt;
            if r.0 <= 0.0 {
                if let Some(next) = cycle.and_then(|mut c| c.take()) {
                    *spawn = next;
                }
                commands.entity(e).remove::<Respawn>();
                *health = Health::new(t.player.health);
                mover.0 = MoveState::new(spawn.feet, &t.movement);
                gun.0 = WeaponState::new(&t.weapon, 1);
                *aim =
                    PlayerAim { aim: Aim { yaw: spawn.yaw, pitch: 0.0, recoil: Vec2::ZERO }, recoil_prev: Vec2::ZERO };
                interp.snap(spawn.feet);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;

    fn input_world(focused: bool) -> World {
        let mut world = World::new();
        world.insert_resource(InputMode::default());
        world.insert_resource(ButtonInput::<KeyCode>::default());
        world.insert_resource(ButtonInput::<MouseButton>::default());
        world.insert_resource(AccumulatedMouseMotion::default());
        world.insert_resource(TuningRes::default());
        world.insert_resource(PlayerIntent { fire: true, ..default() });
        world.insert_resource(Feel::default());
        world.insert_resource(DebugOverlay::default());
        world.spawn((
            Window { focused, ..default() },
            CursorOptions { grab_mode: CursorGrabMode::Locked, visible: false, ..default() },
            PrimaryWindow,
        ));
        world
    }

    fn cursor(world: &mut World) -> CursorGrabMode {
        world.query::<&CursorOptions>().single(world).unwrap().grab_mode
    }

    #[test]
    fn losing_focus_frees_the_cursor_and_the_click_back_does_not_fire() {
        let mut world = input_world(false);
        world.resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
        world.run_system_once(read_input).unwrap();
        assert_eq!(cursor(&mut world), CursorGrabMode::None);
        assert!(!world.resource::<PlayerIntent>().fire, "a held button stops firing");
        // Focus comes back with a click: it captures the cursor only.
        let mut q = world.query::<&mut Window>();
        q.single_mut(&mut world).unwrap().focused = true;
        let mut buttons = world.resource_mut::<ButtonInput<MouseButton>>();
        buttons.release(MouseButton::Left);
        buttons.clear();
        buttons.press(MouseButton::Left);
        world.run_system_once(read_input).unwrap();
        assert_eq!(cursor(&mut world), CursorGrabMode::Locked);
        assert!(!world.resource::<PlayerIntent>().fire);
        // The next frame with the button held fires.
        world.resource_mut::<ButtonInput<MouseButton>>().clear();
        world.run_system_once(read_input).unwrap();
        assert!(world.resource::<PlayerIntent>().fire);
    }

    fn dead_player(world: &mut World, respawn_pressed: bool) -> Entity {
        let t = Tuning::default();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(TuningRes(t.clone()));
        world.insert_resource(PlayerSpawn { feet: Vec3::new(5.0, 0.0, 5.0), yaw: 90.0 });
        world.insert_resource(PlayerIntent { respawn_pressed, ..default() });
        world.insert_resource(GodMode(false));
        let mut health = Health::new(t.player.health);
        health.current = 0.0;
        world
            .spawn((
                Player,
                health,
                Mover(MoveState::new(Vec3::ZERO, &t.movement)),
                Gun(WeaponState::new(&t.weapon, 1)),
                PlayerAim::default(),
                Interp::at(Vec3::ZERO),
                Target { team: PLAYER_TEAM, hitboxes: Vec::new() },
                Respawn(t.player.respawn_time.max(1.0)),
            ))
            .id()
    }

    use crate::tuning::Tuning;

    #[test]
    fn k_respawns_at_once_while_dead() {
        let mut world = World::new();
        let e = dead_player(&mut world, false);
        world.run_system_once(player_health).unwrap();
        assert!(world.get::<Respawn>(e).is_some(), "waits without K");
        let mut world = World::new();
        let e = dead_player(&mut world, true);
        world.run_system_once(player_health).unwrap();
        assert!(world.get::<Respawn>(e).is_none(), "K skips the wait");
        assert!(!world.get::<Health>(e).unwrap().is_dead());
        assert!(world.get::<Mover>(e).unwrap().0.feet.abs_diff_eq(Vec3::new(5.0, 0.0, 5.0), 1e-4));
    }
}
