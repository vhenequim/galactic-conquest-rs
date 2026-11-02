//! What moves the game on by itself: the AI, one action at a time with a
//! pause so the player sees each move (Space skips ahead), and the keyboard
//! shortcuts.

use bevy::prelude::*;
use gc_core::Event;

use crate::camera::OrbitCamera;
use crate::game::Play;
use crate::layout::MapLayout;
use crate::map::FleetFlight;
use crate::ui::{Toasts, UiCapture, UiState};

/// Seconds to wait after an AI action before the next one.
pub fn ai_delay(events: &[Event]) -> f32 {
    let has = |f: fn(&Event) -> bool| events.iter().any(f);
    if has(|e| matches!(e, Event::BattleResolved { .. })) {
        1.4
    } else if has(|e| matches!(e, Event::FleetMoved { .. } | Event::BattleStarted { .. })) {
        1.0
    } else if has(|e| matches!(e, Event::TurnStarted { .. })) {
        0.8
    } else {
        0.45
    }
}

/// Plays the AI's actions with pauses; Space runs it until a human acts.
#[allow(clippy::too_many_arguments)]
pub fn drive_ai(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    capture: Res<UiCapture>,
    ui: Res<UiState>,
    play: Option<ResMut<Play>>,
    flights: Query<&FleetFlight>,
    mut toasts: ResMut<Toasts>,
    mut wait: Local<f32>,
) {
    let Some(mut play) = play else { return };
    if play.human().is_some() || play.state.is_over() || play.ai_error.is_some() {
        *wait = 0.6;
        return;
    }
    if !capture.keyboard && keys.just_pressed(KeyCode::Space) {
        let n = play.ai_run();
        toasts.push(format!("Skipped {n} AI actions"));
        *wait = 0.6;
        return;
    }
    if ui.game_menu || !flights.is_empty() {
        return;
    }
    *wait -= time.delta_secs();
    if *wait > 0.0 {
        return;
    }
    *wait = match play.ai_step() {
        Some(events) => ai_delay(&events),
        None => 0.6,
    };
}

/// P purchase, L log, Esc menu, F focus the selection, Home overview.
pub fn shortcuts(
    keys: Res<ButtonInput<KeyCode>>,
    capture: Res<UiCapture>,
    mut ui: ResMut<UiState>,
    play: Option<Res<Play>>,
    map: Option<Res<MapLayout>>,
    mut cameras: Query<&mut OrbitCamera>,
) {
    if capture.keyboard {
        return;
    }
    let Some(play) = play else { return };
    if keys.just_pressed(KeyCode::Escape) {
        if ui.purchase {
            ui.purchase = false;
        } else {
            ui.game_menu = !ui.game_menu;
        }
    }
    if keys.just_pressed(KeyCode::KeyP) {
        ui.purchase = !ui.purchase;
    }
    if keys.just_pressed(KeyCode::KeyL) {
        ui.log = !ui.log;
    }
    let Some(map) = map else { return };
    let Ok(mut orbit) = cameras.single_mut() else { return };
    if keys.just_pressed(KeyCode::KeyF)
        && let Some(n) = play.selected_node.as_ref().or(play.selected_fleet.as_ref())
    {
        orbit.focus(&map, n);
    }
    if keys.just_pressed(KeyCode::Home) {
        orbit.goal = Some(OrbitCamera::overview(&map));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_core::Team;

    #[test]
    fn moves_and_battles_pause_longer() {
        let moved = [Event::FleetMoved { team: Team::One, from: "a".into(), to: "b".into() }];
        let bought = [Event::UnitBought { team: Team::One, unit: "marine".into(), cost: 1 }];
        assert!(ai_delay(&moved) > ai_delay(&bought));
        assert!(ai_delay(&[]) > 0.0);
    }
}
