//! The human player's input: raw mouse and keyboard, or a script, into
//! [`PlayerIntent`], which becomes the match's [`SoldierInput`] every
//! fixed step ([`PlayerIntent::take_input`]).
//!
//! Mouse look goes straight into the match every rendered frame
//! ([`battle_sim::Match::look`]) for the lowest latency; movement and the
//! rifle step at the fixed rate and read the current view. Presses (jump,
//! crouch, reload) are latched until a fixed step consumes them, so none
//! is lost or doubled at any frame rate.

use battle_sim::events::{DeathCause, MatchEvent, Outcome};
use battle_sim::hitbox::Zone;
use battle_sim::movement::MoveState;
use battle_sim::soldier::Life;
use battle_sim::weapon::Aim;
use battle_sim::{Match, SoldierId, SoldierInput};
use bevy::ecs::system::SystemParam;
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PresentMode, PrimaryWindow};

use crate::TuningRes;
use crate::aidebug::AiDebugView;
use crate::camera::{CameraView, world_fov};
use crate::game::{
    ForcedEnd, GameCommand, GameCommands, GameFlags, HumanTrack, MatchRes, SimEvent, find_post, find_soldier, find_team,
};
use crate::script::{Action, Button, Press, ScriptRunner};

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
}

impl PlayerIntent {
    /// The input of one fixed step; the latched presses are used up.
    pub fn take_input(&mut self) -> SoldierInput {
        SoldierInput {
            wish: self.wish.clamp_length_max(1.0),
            look: Vec2::ZERO,
            jump_pressed: std::mem::take(&mut self.jump_pressed),
            jump_held: self.jump_held,
            crouch: self.crouch,
            crouch_pressed: std::mem::take(&mut self.crouch_pressed),
            sprint: self.sprint,
            walk: self.walk,
            fire: self.fire,
            ads: self.ads,
            reload_pressed: std::mem::take(&mut self.reload_pressed),
            ..Default::default()
        }
    }
}

/// What the fixed steps did since the last frame, for the camera's feel.
#[derive(Resource, Debug, Clone, Default)]
pub struct Feel {
    /// Strongest landing (downward speed).
    pub landed: Option<f32>,
    pub shots: u32,
    /// Hits the human took (each flinches the view).
    pub hits: u32,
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

/// The scoreboard is held open (Tab).
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct ShowScores(pub bool);

/// A running script and its clock (simulation seconds).
#[derive(Resource, Debug, Clone)]
pub struct ScriptState {
    pub runner: ScriptRunner,
    pub clock: f32,
    pub quit: bool,
    /// The soldier (or `nearest`) the human's view is kept on.
    pub aim: Option<String>,
}

/// Screenshots asked for and not yet taken.
#[derive(Resource, Debug, Clone, Default)]
pub struct ShotRequests(pub Vec<std::path::PathBuf>);

/// True while a screen that needs the mouse is up: the spawn screen (the
/// human waits to spawn) or the end screen.
pub fn menu_open(m: &Match, forced: &ForcedEnd) -> bool {
    let waiting = m.human().and_then(|me| m.soldier(me)).is_some_and(|s| matches!(s.life, Life::Waiting { .. }));
    waiting || forced.outcome(m).is_some()
}

/// The human, when the camera looks through its eyes and it is alive.
pub fn controlled(m: &Match, view: &CameraView) -> Option<SoldierId> {
    let me = m.human()?;
    (view.follow.is_none_or(|f| f == me) && m.soldier(me)?.is_alive()).then_some(me)
}

/// Keyboard and mouse into [`PlayerIntent`]; mouse look straight into the
/// match. Esc frees the cursor, a click captures it, F3 toggles the debug
/// overlay, F4 the AI debug view, F7 v-sync, Tab holds the scoreboard.
/// While the spawn or end screen is up the cursor is free for clicking.
#[allow(clippy::too_many_arguments)]
pub fn read_input(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    mut tuning: ResMut<TuningRes>,
    mut intent: ResMut<PlayerIntent>,
    mut feel: ResMut<Feel>,
    mut toggles: Toggles,
    mut game: ResMut<MatchRes>,
    view: Res<CameraView>,
    forced: Res<ForcedEnd>,
    mut windows: Query<(&mut Window, &mut CursorOptions), With<PrimaryWindow>>,
    mut was_menu: Local<bool>,
) {
    if keys.just_pressed(KeyCode::F3) {
        toggles.overlay.0 = !toggles.overlay.0;
    }
    if keys.just_pressed(KeyCode::F4) {
        toggles.ai.on = !toggles.ai.on;
    }
    if keys.just_pressed(KeyCode::F7) {
        let v = !tuning.0.input.vsync;
        tuning.0.input.vsync = v;
    }
    toggles.scores.0 = keys.pressed(KeyCode::Tab);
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
    let menu = menu_open(&game.0, &forced);
    if menu {
        if cursor.grab_mode != CursorGrabMode::None {
            cursor.grab_mode = CursorGrabMode::None;
            cursor.visible = true;
        }
        *was_menu = true;
        *intent = PlayerIntent::default();
        return;
    }
    if std::mem::take(&mut *was_menu) {
        // Back from the spawn screen: play at once.
        cursor.grab_mode = CursorGrabMode::Locked;
        cursor.visible = false;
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

    // Raw mouse counts, no smoothing; ADS scales by the zoom
    // (focal-length matching) times the ADS setting.
    let Some(me) = controlled(&game.0, &view) else { return };
    let ads = game.0.soldier(me).map_or(0.0, |s| s.gun.ads);
    let hip = (world_fov(t, 0.0) * 0.5).tan();
    let now = (world_fov(t, ads) * 0.5).tan();
    let scale = now / hip * (1.0 + (t.input.ads_sensitivity - 1.0) * ads);
    let k = t.input.degrees_per_count() * scale;
    let invert = if t.input.invert_y { -1.0 } else { 1.0 };
    let delta = Vec2::new(motion.delta.x * k, -motion.delta.y * k * invert);
    if delta != Vec2::ZERO {
        game.0.look(me, delta);
        feel.look += delta;
    }
}

/// The on/off views the keys toggle.
#[derive(SystemParam)]
pub struct Toggles<'w> {
    pub overlay: ResMut<'w, DebugOverlay>,
    pub ai: ResMut<'w, AiDebugView>,
    pub scores: ResMut<'w, ShowScores>,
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

/// What a script changes besides the player's intent.
#[derive(SystemParam)]
pub struct ScriptTargets<'w> {
    pub flags: ResMut<'w, GameFlags>,
    pub forced: ResMut<'w, ForcedEnd>,
    pub commands: ResMut<'w, GameCommands>,
    pub view: ResMut<'w, CameraView>,
    pub ai: ResMut<'w, AiDebugView>,
    pub overlay: ResMut<'w, DebugOverlay>,
    pub god: ResMut<'w, GodMode>,
    pub shots: ResMut<'w, ShotRequests>,
    pub track: ResMut<'w, HumanTrack>,
}

/// Plays the script on the simulation clock: its due actions and turns,
/// before the match steps. Without a human (spectating), `tp`, `look` and
/// `lookat` move the free camera.
#[allow(clippy::too_many_arguments)]
pub fn drive_script(
    mut commands: Commands,
    time: Res<Time>,
    state: Option<ResMut<ScriptState>>,
    mut intent: ResMut<PlayerIntent>,
    mut feel: ResMut<Feel>,
    mut game: ResMut<MatchRes>,
    mut out: ScriptTargets,
    mut events: MessageWriter<SimEvent>,
) {
    let Some(mut state) = state else { return };
    let dt = time.delta_secs();
    state.clock += dt;
    let clock = state.clock;
    let actions = state.runner.due(clock);
    let turn = state.runner.turn(dt);
    let m = &mut game.0;
    let me = m.human();
    for a in actions {
        match a {
            Action::Teleport { feet, yaw, pitch } => match me {
                Some(me) => {
                    let class = m.soldier(me).map_or(0, |s| s.class);
                    let movement = m.classes()[class].movement.clone();
                    if let Some(s) = m.debug_soldier_mut(me) {
                        if !s.is_alive() {
                            warn!("script line {}: tp while not spawned (spawn first)", state.runner_line());
                        }
                        s.mover = MoveState::new(feet, &movement);
                        s.feet_prev = feet;
                        s.aim = Aim { yaw, pitch, recoil: Vec2::ZERO, shake: Vec2::ZERO };
                        out.track.recoil_prev = Vec2::ZERO;
                    }
                }
                None => {
                    out.view.free.pos = feet + Vec3::Y * 1.8;
                    out.view.free.yaw = yaw;
                    out.view.free.pitch = pitch;
                }
            },
            Action::Move { forward, right } => intent.wish = Vec2::new(right, forward).clamp_length_max(1.0),
            Action::Look { delta, .. } => look(m, me, &mut out.view, &mut feel, delta),
            Action::LookAt { yaw, pitch } => match me.and_then(|me| m.debug_soldier_mut(me)) {
                Some(s) => {
                    s.aim.yaw = yaw;
                    s.aim.pitch = pitch;
                }
                None => {
                    out.view.free.yaw = yaw;
                    out.view.free.pitch = pitch;
                }
            },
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
            },
            Action::Shot(path) => out.shots.0.push(path),
            Action::Debug(on) => out.overlay.0 = on,
            Action::God(on) => out.god.0 = on,
            Action::Slowmo(f) => commands.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_secs_f64(crate::SCRIPT_FRAME * f64::from(f)),
            )),
            Action::Spawn(post) => match (me, find_post(m.scene(), &post)) {
                (Some(me), Some(p)) => {
                    if let Err(e) = m.request_spawn(me, p) {
                        warn!("script: spawn {post}: {e}");
                    }
                }
                (None, _) => warn!("script: spawn {post}: no human plays"),
                (_, None) => warn!("script: spawn {post}: no such post"),
            },
            Action::Post { post, owner, charge } => {
                let team = owner.as_deref().map(|o| find_team(m.setup(), o));
                match (find_post(m.scene(), &post), team) {
                    (Some(p), Some(Some(t))) => m.debug_set_post(p, Some(t), charge),
                    (Some(p), None) => m.debug_set_post(p, None, charge),
                    _ => warn!("script: post {post} {owner:?}: no such post or team"),
                }
            }
            Action::Difficulty { team, level } => match find_team(m.setup(), &team) {
                Some(t) => out.commands.0.push(GameCommand::Difficulty(t, level)),
                None => warn!("script: difficulty: no team {team}"),
            },
            Action::Bots(on) => out.flags.bots = on,
            Action::Follow(who) => {
                out.view.follow = who.as_deref().and_then(|w| {
                    let id = find_soldier(m, w);
                    if id.is_none() {
                        warn!("script: follow {w}: no such soldier");
                    }
                    id
                });
            }
            Action::Select(who) => out.ai.selected = find_soldier(m, &who),
            Action::AiDebug(on) => out.ai.on = on,
            Action::Kill { killer, victim, head } => {
                let killer = killer.as_deref().and_then(|k| find_soldier(m, k));
                match find_soldier(m, &victim) {
                    Some(victim) => events.write(SimEvent(MatchEvent::Killed {
                        victim,
                        killer,
                        zone: Some(if head { Zone::Head } else { Zone::Torso }),
                        distance: 20.0,
                        cause: if head { DeathCause::Headshot } else { DeathCause::Shot },
                    })),
                    None => {
                        warn!("script: kill: no soldier {victim}");
                        continue;
                    }
                };
            }
            Action::End { winner, reason } => {
                let winner = winner.as_deref().and_then(|w| find_team(m.setup(), w));
                out.forced.0 = Some(Outcome { winner, reason, at: m.time() });
            }
            Action::Aim(who) => state.aim = who,
            Action::Quit => state.quit = true,
        }
    }
    if turn != Vec2::ZERO {
        look(m, me, &mut out.view, &mut feel, turn);
    }
    if let (Some(who), Some(me)) = (state.aim.clone(), me) {
        aim_at(m, me, &who);
    }
}

/// Points the human's view (recoil included) at a soldier's chest: `who`
/// names it, or `nearest` picks the nearest alive enemy in clear sight.
fn aim_at(m: &mut Match, me: SoldierId, who: &str) {
    let Some(s) = m.soldier(me).filter(|s| s.is_alive()) else { return };
    let (eye, team) = (s.eye(), s.team);
    let target = if who.eq_ignore_ascii_case("nearest") {
        m.soldiers()
            .iter()
            .filter(|o| o.is_alive() && o.team != team && m.world().clear_line(eye, o.chest()))
            .min_by(|a, b| a.chest().distance(eye).total_cmp(&b.chest().distance(eye)))
            .map(|o| o.chest())
    } else {
        find_soldier(m, who).and_then(|id| m.soldier(id)).filter(|o| o.is_alive()).map(|o| o.chest())
    };
    let Some(at) = target else { return };
    let d = at - eye;
    let yaw = (-d.x).atan2(-d.z).to_degrees();
    let pitch = d.y.atan2(d.x.hypot(d.z)).to_degrees();
    if let Some(s) = m.debug_soldier_mut(me) {
        s.aim.yaw = (yaw + s.aim.recoil.x).rem_euclid(360.0);
        s.aim.pitch = pitch - s.aim.recoil.y;
    }
}

/// A script's turn: the human's view, or the free camera's.
fn look(m: &mut Match, me: Option<SoldierId>, view: &mut CameraView, feel: &mut Feel, delta: Vec2) {
    match me {
        Some(me) => {
            m.look(me, delta);
            feel.look += delta;
        }
        None => view.free.turn(delta),
    }
}

impl ScriptState {
    /// The line of the last action run, for warnings.
    fn runner_line(&self) -> usize {
        self.runner.last_line()
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;
    use crate::game::MatchFactory;
    use crate::level::MapData;

    fn input_world(focused: bool) -> World {
        let data = MapData::synthetic(battle_scene::test_arena());
        let f = MatchFactory::new(&data, Default::default(), Default::default(), true, 120);
        let (mut m, _) = f.build().unwrap();
        let me = m.human().unwrap();
        m.request_spawn(me, battle_sim::PostId(0)).unwrap();
        m.step(&mut battle_sim::NoAgents);
        let mut world = World::new();
        world.insert_resource(InputMode::default());
        world.insert_resource(ButtonInput::<KeyCode>::default());
        world.insert_resource(ButtonInput::<MouseButton>::default());
        world.insert_resource(AccumulatedMouseMotion::default());
        world.insert_resource(TuningRes::default());
        world.insert_resource(PlayerIntent { fire: true, ..default() });
        world.insert_resource(Feel::default());
        world.insert_resource(DebugOverlay::default());
        world.insert_resource(AiDebugView::default());
        world.insert_resource(ShowScores::default());
        world.insert_resource(MatchRes(m));
        world.insert_resource(CameraView::default());
        world.insert_resource(ForcedEnd::default());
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

    #[test]
    fn mouse_look_turns_the_human_in_the_match() {
        let mut world = input_world(true);
        let yaw = |w: &World| w.resource::<MatchRes>().0.soldiers()[0].aim.yaw;
        let before = yaw(&world);
        world.resource_mut::<AccumulatedMouseMotion>().delta = Vec2::new(100.0, 0.0);
        world.run_system_once(read_input).unwrap();
        let after = yaw(&world);
        // Moving the mouse right turns right: yaw grows to the left.
        let turned = (before - after).rem_euclid(360.0);
        assert!(turned > 0.5 && turned < 10.0, "{before} -> {after}");
    }

    #[test]
    fn presses_last_one_step() {
        let mut i = PlayerIntent { jump_pressed: true, jump_held: true, wish: Vec2::new(3.0, 0.0), ..default() };
        let a = i.take_input();
        assert!(a.jump_pressed && a.jump_held && (a.wish.length() - 1.0).abs() < 1e-6);
        let b = i.take_input();
        assert!(!b.jump_pressed && b.jump_held);
    }
}
