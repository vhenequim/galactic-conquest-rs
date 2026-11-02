//! The interface, drawn with egui: the new game screen, the HUD, the planet
//! panel, the purchase window, the battle dialog, the log, toasts, planet
//! labels and the in-game menu. Every game change goes through
//! [`Play::act`], so the buttons offer exactly what `gc_core` allows.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use bevy::color::Srgba;
use bevy::prelude::*;
use bevy_egui::egui::{self, Align2, Color32, FontId, RichText};
use bevy_egui::{EguiContexts, egui::Pos2};
use gc_core::battle::{battle_kind, slotted_cards};
use gc_core::setup::{
    CUSTOM_CREDITS_DEFAULT, CUSTOM_CREDITS_MAX, CUSTOM_CREDITS_MIN, CUSTOM_CREDITS_STEP, CUSTOM_TURNS_DEFAULT,
    CUSTOM_TURNS_MAX, CUSTOM_TURNS_MIN,
};
use gc_core::{
    Action, Controller, CustomSetup, CustomVictory, FleetSlot, GameSetup, Owner, Phase, SetupMode, Team, autoresolve,
    fleet_cost,
};

use crate::camera::OrbitCamera;
use crate::game::Play;
use crate::layout::MapLayout;
use crate::map::Hover;
use crate::names::{self, node_label, node_name, team_name};
use crate::scene::{Galaxy, Rulebook};
use crate::text::{self, pretty_pattern, team_label};
use crate::view::{self, NEUTRAL, era_team_color, kind_name};

/// Scenario ids in menu order.
pub const SCENARIOS: [&str; 6] = ["rep", "cis", "all", "imp", "cw", "gcw"];
/// Seconds a toast stays.
const TOAST_SECONDS: f32 = 4.5;
/// Toasts shown at once.
const TOAST_LIMIT: usize = 5;

/// Whether egui used the mouse or keyboard this frame (the map ignores them then).
#[derive(Resource, Default, Debug, Clone, Copy)]
pub struct UiCapture {
    pub pointer: bool,
    pub keyboard: bool,
}

/// Short messages over the map.
#[derive(Resource, Default)]
pub struct Toasts {
    items: Vec<(String, f32)>,
    /// Messages waiting for their start time.
    pending: Vec<String>,
}

impl Toasts {
    pub fn push(&mut self, text: impl Into<String>) {
        self.pending.push(text.into());
    }
}

/// The custom game choices of the new game screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VictoryChoice {
    Planets,
    Turns,
    Credits,
}

/// Which window of the purchase screen is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PurchaseTab {
    #[default]
    Units,
    Bonuses,
}

/// Everything the interface remembers between frames.
#[derive(Resource)]
pub struct UiState {
    /// Draw the interface (off for screenshots without `--ui`; the map
    /// labels stay).
    pub visible: bool,
    /// `None` = custom game.
    pub scenario: Option<String>,
    pub custom_era: String,
    pub random_layout: bool,
    pub victory: VictoryChoice,
    pub turns: u32,
    pub credits: i32,
    pub opponent_ai: bool,
    pub seed: String,
    pub load_path: String,
    pub save_path: String,
    pub menu_error: Option<String>,
    /// The in-game menu (Esc) is open.
    pub game_menu: bool,
    pub purchase: bool,
    pub purchase_tab: PurchaseTab,
    pub log: bool,
    pub help: bool,
}

impl Default for UiState {
    fn default() -> Self {
        UiState {
            visible: true,
            scenario: Some("rep".into()),
            custom_era: "cw".into(),
            random_layout: true,
            victory: VictoryChoice::Planets,
            turns: CUSTOM_TURNS_DEFAULT,
            credits: CUSTOM_CREDITS_DEFAULT,
            opponent_ai: true,
            seed: String::new(),
            load_path: "gc-save.json".into(),
            save_path: "gc-save.json".into(),
            menu_error: None,
            game_menu: false,
            purchase: false,
            purchase_tab: PurchaseTab::Units,
            log: true,
            help: false,
        }
    }
}

impl UiState {
    /// The era the new game screen would start (shown behind the menu).
    pub fn menu_era(&self) -> String {
        match self.scenario.as_deref() {
            Some("all" | "imp" | "gcw") => "gcw".into(),
            Some(_) => "cw".into(),
            None => self.custom_era.clone(),
        }
    }

    /// The setup the new game screen describes.
    pub fn setup(&self) -> Result<GameSetup, String> {
        let seed = match self.seed.trim() {
            "" => SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1),
            s => s.parse::<u64>().map_err(|_| format!("the seed must be a whole number, got {s:?}"))?,
        };
        let (mode, controllers) = match &self.scenario {
            Some(id) => (SetupMode::Scenario(id.clone()), None),
            None => {
                let victory = match self.victory {
                    VictoryChoice::Planets => CustomVictory::Planets,
                    VictoryChoice::Turns => CustomVictory::Turns(self.turns),
                    VictoryChoice::Credits => CustomVictory::Credits(self.credits),
                };
                let custom = CustomSetup { era: self.custom_era.clone(), random_layout: self.random_layout, victory };
                let opponent = if self.opponent_ai { Controller::Ai } else { Controller::Human };
                (SetupMode::Custom(custom), Some([Controller::Human, opponent]))
            }
        };
        Ok(GameSetup { mode, controllers, seed })
    }
}

fn c32(c: Srgba) -> Color32 {
    let u = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(u(c.red), u(c.green), u(c.blue), u(c.alpha))
}

fn team_c32(play: &Play, team: Team) -> Color32 {
    c32(era_team_color(play.era(), team))
}

/// `rep` in its colour.
fn team_text(play: &Play, team: Team) -> RichText {
    RichText::new(play.code(team)).color(team_c32(play, team)).strong()
}

fn owner_text(play: &Play, owner: Option<Owner>) -> RichText {
    match owner {
        Some(Owner::Team(t)) => RichText::new(team_label(play.era(), t)).color(team_c32(play, t)).strong(),
        Some(Owner::Neutral) => RichText::new("neutral").color(c32(NEUTRAL)),
        None => RichText::new("deep space"),
    }
}

/// A button that runs `action` when clicked, greyed out with the engine's
/// reason when the action is not allowed now.
fn action_button(ui: &mut egui::Ui, play: &Play, label: impl Into<egui::WidgetText>, action: &Action) -> bool {
    let check = play.can(action);
    let resp = ui.add_enabled(check.is_ok(), egui::Button::new(label));
    let resp = match &check {
        Err(why) => resp.on_disabled_hover_text(why.as_str()),
        Ok(()) => resp,
    };
    resp.clicked()
}

/// Something the interface asks the app to do after drawing.
enum Request {
    Act(Action),
    NewGame,
    Load(PathBuf),
    Save(PathBuf),
    ToMenu,
    Quit,
    Focus(String),
    Overview,
}

/// Draws the interface and carries out what it asked for.
#[allow(clippy::too_many_arguments)]
pub fn ui_system(
    mut contexts: EguiContexts,
    mut commands: Commands,
    mut ui: ResMut<UiState>,
    mut toasts: ResMut<Toasts>,
    mut capture: ResMut<UiCapture>,
    mut play: Option<ResMut<Play>>,
    rules: Res<Rulebook>,
    galaxy: Res<Galaxy>,
    map: Option<Res<MapLayout>>,
    hover: Res<Hover>,
    time: Res<Time>,
    mut cameras: Query<(&Camera, &GlobalTransform, &mut OrbitCamera)>,
    mut exit: MessageWriter<AppExit>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let now = time.elapsed_secs();
    if let Some(p) = play.as_deref_mut() {
        for t in p.new_toasts.drain(..) {
            toasts.push(t);
        }
        if let Some(e) = p.ai_error.clone()
            && !toasts.items.iter().any(|(t, _)| *t == e)
            && !toasts.pending.contains(&e)
        {
            toasts.push(e);
        }
    }
    let pending = std::mem::take(&mut toasts.pending);
    for t in pending {
        toasts.items.push((t, now + TOAST_SECONDS));
    }
    toasts.items.retain(|(_, until)| *until > now);
    let extra = toasts.items.len().saturating_sub(TOAST_LIMIT);
    toasts.items.drain(..extra);

    let mut requests: Vec<Request> = Vec::new();

    if let (Some(p), Some(map), Ok((camera, cam_t, _))) = (play.as_deref(), map.as_deref(), cameras.single()) {
        labels(&ctx, p, map, &hover, camera, cam_t);
    }

    if ui.visible {
        match play.as_deref() {
            None => new_game_window(&ctx, &mut ui, &rules, &galaxy, &mut requests),
            Some(p) => {
                hud(&ctx, p, &mut ui, &mut requests);
                planet_panel(&ctx, p, hover.0.as_deref(), &mut requests);
                if ui.purchase {
                    purchase_window(&ctx, p, &mut ui, &mut requests);
                }
                battle_window(&ctx, p, &mut requests);
                if ui.log {
                    log_window(&ctx, p, &mut ui);
                }
                if ui.game_menu {
                    game_menu(&ctx, &mut ui, &mut requests);
                }
                if ui.help {
                    help_window(&ctx, &mut ui);
                }
                if let Some(w) = p.state.winner() {
                    game_over(&ctx, p, w, &mut requests);
                }
                if galaxy.scene.is_none() {
                    egui::Area::new("placeholder-note".into()).anchor(Align2::LEFT_TOP, [10.0, 10.0]).show(
                        &ctx,
                        |ui| {
                            ui.label(
                                RichText::new("Placeholder map: the galaxy scene could not be loaded")
                                    .small()
                                    .color(Color32::GRAY),
                            )
                            .on_hover_text(galaxy.error.clone().unwrap_or_default());
                        },
                    );
                }
            }
        }
        show_toasts(&ctx, &toasts, now);
    }
    capture.pointer = ctx.egui_wants_pointer_input() || ctx.is_pointer_over_egui();
    capture.keyboard = ctx.egui_wants_keyboard_input();

    for r in requests {
        match r {
            Request::Act(a) => {
                if let Some(p) = play.as_deref_mut()
                    && let Err(e) = p.act(a)
                {
                    toasts.push(e);
                }
            }
            Request::NewGame => match (&rules.0, ui.setup()) {
                (Ok(rules), Ok(setup)) => match Play::new_game(Arc::clone(rules), &setup) {
                    Ok(p) => {
                        ui.menu_error = None;
                        ui.game_menu = false;
                        commands.insert_resource(p);
                        stop_spin(&mut cameras);
                    }
                    Err(e) => ui.menu_error = Some(e),
                },
                (Err(e), _) => ui.menu_error = Some(e.clone()),
                (_, Err(e)) => ui.menu_error = Some(e),
            },
            Request::Load(path) => match &rules.0 {
                Ok(rules) => match Play::load(Arc::clone(rules), &path) {
                    Ok(p) => {
                        ui.menu_error = None;
                        ui.game_menu = false;
                        commands.insert_resource(p);
                        stop_spin(&mut cameras);
                    }
                    Err(e) => {
                        toasts.push(e.clone());
                        ui.menu_error = Some(e);
                    }
                },
                Err(e) => ui.menu_error = Some(e.clone()),
            },
            Request::Save(path) => {
                if let Some(p) = play.as_deref_mut()
                    && let Err(e) = p.save(&path)
                {
                    toasts.push(e);
                }
            }
            Request::ToMenu => {
                commands.remove_resource::<Play>();
                ui.game_menu = false;
                ui.purchase = false;
            }
            Request::Quit => {
                exit.write(AppExit::Success);
            }
            Request::Focus(node) => {
                if let (Some(map), Ok((_, _, mut orbit))) = (map.as_deref(), cameras.single_mut()) {
                    orbit.focus(map, &node);
                }
            }
            Request::Overview => {
                if let (Some(map), Ok((_, _, mut orbit))) = (map.as_deref(), cameras.single_mut()) {
                    orbit.goal = Some(OrbitCamera::overview(map));
                }
            }
        }
    }
    Ok(())
}

fn stop_spin(cameras: &mut Query<(&Camera, &GlobalTransform, &mut OrbitCamera)>) {
    for (_, _, mut o) in cameras.iter_mut() {
        o.idle_spin = false;
    }
}

/// Planet names and fleet notes painted under the windows, at the planets.
fn labels(ctx: &egui::Context, play: &Play, map: &MapLayout, hover: &Hover, camera: &Camera, cam_t: &GlobalTransform) {
    let painter = ctx.layer_painter(egui::LayerId::background());
    let era = play.era();
    let up = cam_t.up().as_vec3();
    for v in view::node_views(era, &play.state) {
        let Some(spot) = map.nodes.get(&v.id) else { continue };
        let hovered = hover.0.as_deref() == Some(v.id.as_str());
        if !v.is_planet() && v.fleets.is_empty() && !hovered {
            continue;
        }
        let Ok(p) = camera.world_to_viewport(cam_t, spot.pos - up * spot.radius * 1.6) else { continue };
        let (name, color) = match v.owner {
            Some(Owner::Team(t)) => (node_name(&v.id), team_c32(play, t)),
            Some(Owner::Neutral) => (node_name(&v.id), c32(NEUTRAL)),
            None => (v.id.clone(), Color32::from_gray(170)),
        };
        let name = if v.base_of.is_some() { format!("{name} (base)") } else { name };
        let size = if v.is_planet() { 15.0 } else { 12.0 };
        shadow_text(&painter, Pos2::new(p.x, p.y + 2.0), &name, size, color);
        let below = Pos2::new(p.x, p.y + size + 4.0);
        if v.contested {
            shadow_text(&painter, below, "CONTESTED", 12.0, c32(view::CONTESTED));
        } else if let [t] = v.fleets[..] {
            shadow_text(&painter, below, &format!("{} fleet", play.code(t)), 12.0, team_c32(play, t));
        }
    }
}

fn shadow_text(painter: &egui::Painter, pos: Pos2, text: &str, size: f32, color: Color32) {
    let font = FontId::proportional(size);
    painter.text(pos + egui::vec2(1.0, 1.0), Align2::CENTER_TOP, text, font.clone(), Color32::from_black_alpha(220));
    painter.text(pos, Align2::CENTER_TOP, text, font, color);
}

fn show_toasts(ctx: &egui::Context, toasts: &Toasts, now: f32) {
    if toasts.items.is_empty() {
        return;
    }
    egui::Area::new("toasts".into()).anchor(Align2::CENTER_TOP, [0.0, 96.0]).interactable(false).show(ctx, |ui| {
        for (text, until) in &toasts.items {
            let alpha = ((until - now) / 0.6).clamp(0.0, 1.0);
            egui::Frame::popup(&ctx.global_style()).fill(Color32::from_black_alpha((200.0 * alpha) as u8)).show(
                ui,
                |ui| {
                    ui.label(RichText::new(text).color(Color32::from_white_alpha((255.0 * alpha) as u8)));
                },
            );
        }
    });
}

/// The new game screen.
fn new_game_window(
    ctx: &egui::Context,
    ui_state: &mut UiState,
    rules: &Rulebook,
    galaxy: &Galaxy,
    requests: &mut Vec<Request>,
) {
    egui::Window::new("Galactic Conquest")
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .collapsible(false)
        .resizable(false)
        .min_width(420.0)
        .show(ctx, |ui| {
            let rules = match &rules.0 {
                Ok(r) => r,
                Err(e) => {
                    ui.label(
                        RichText::new("The game rules could not be loaded from your install.").color(Color32::RED),
                    );
                    ui.label(e.as_str());
                    ui.label(format!(
                        "Install Star Wars Battlefront II (2005) or set {} to the folder that holds GameData.",
                        swbf_env()
                    ));
                    ui.separator();
                    if ui.button("Quit").clicked() {
                        requests.push(Request::Quit);
                    }
                    return;
                }
            };
            ui.heading("New game");
            for id in SCENARIOS.iter().filter(|id| rules.scenarios.contains_key(**id)) {
                ui.radio_value(&mut ui_state.scenario, Some(id.to_string()), names::scenario_label(id));
            }
            ui.radio_value(&mut ui_state.scenario, None, "Custom game");
            if ui_state.scenario.is_none() {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    egui::Grid::new("custom").num_columns(2).show(ui, |ui| {
                        ui.label("Era");
                        ui.horizontal(|ui| {
                            for era in rules.eras.keys() {
                                ui.radio_value(&mut ui_state.custom_era, era.clone(), names::era_name(era));
                            }
                        });
                        ui.end_row();
                        ui.label("Layout");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut ui_state.random_layout, true, "Random");
                            ui.radio_value(&mut ui_state.random_layout, false, "Fixed");
                        });
                        ui.end_row();
                        ui.label("Victory");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut ui_state.victory, VictoryChoice::Planets, "Planets");
                            ui.radio_value(&mut ui_state.victory, VictoryChoice::Turns, "Turns");
                            ui.radio_value(&mut ui_state.victory, VictoryChoice::Credits, "Credits");
                        });
                        ui.end_row();
                        match ui_state.victory {
                            VictoryChoice::Planets => {}
                            VictoryChoice::Turns => {
                                ui.label("Turns each");
                                ui.add(
                                    egui::DragValue::new(&mut ui_state.turns)
                                        .range(CUSTOM_TURNS_MIN..=CUSTOM_TURNS_MAX),
                                );
                                ui.end_row();
                            }
                            VictoryChoice::Credits => {
                                ui.label("Credits");
                                ui.add(
                                    egui::DragValue::new(&mut ui_state.credits)
                                        .range(CUSTOM_CREDITS_MIN..=CUSTOM_CREDITS_MAX)
                                        .speed(CUSTOM_CREDITS_STEP as f64),
                                );
                                ui_state.credits = (ui_state.credits / CUSTOM_CREDITS_STEP) * CUSTOM_CREDITS_STEP;
                                ui.end_row();
                            }
                        }
                        ui.label("Opponent");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut ui_state.opponent_ai, true, "AI");
                            ui.radio_value(&mut ui_state.opponent_ai, false, "Human (hot seat)");
                        });
                        ui.end_row();
                    });
                });
            }
            ui.horizontal(|ui| {
                ui.label("Seed");
                ui.add(egui::TextEdit::singleline(&mut ui_state.seed).hint_text("random").desired_width(140.0));
            });
            ui.add_space(4.0);
            if ui.button(RichText::new("Start").strong()).clicked() {
                requests.push(Request::NewGame);
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Save file");
                ui.add(egui::TextEdit::singleline(&mut ui_state.load_path).desired_width(220.0));
                if ui.button("Load").clicked() {
                    requests.push(Request::Load(PathBuf::from(ui_state.load_path.trim())));
                }
            });
            if let Some(e) = &ui_state.menu_error {
                ui.label(RichText::new(e).color(Color32::RED));
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Quit").clicked() {
                    requests.push(Request::Quit);
                }
                if galaxy.scene.is_none() {
                    ui.label(RichText::new("(placeholder map)").small().color(Color32::GRAY))
                        .on_hover_text(galaxy.error.clone().unwrap_or_default());
                }
            });
        });
}

fn swbf_env() -> &'static str {
    "SWBF2_DIR"
}

/// Turn, side to act, credits, victory progress and the main buttons.
fn hud(ctx: &egui::Context, play: &Play, ui_state: &mut UiState, requests: &mut Vec<Request>) {
    let s = &play.state;
    let era = play.era();
    egui::Area::new("hud".into()).anchor(Align2::CENTER_TOP, [0.0, 8.0]).show(ctx, |ui| {
        egui::Frame::window(&ctx.global_style()).show(ui, |ui| {
            let actor = play.human().unwrap_or(s.acting_team());
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Turn {}", s.turn)).strong());
                ui.separator();
                ui.label(RichText::new(team_label(era, actor)).color(team_c32(play, actor)).strong());
                let who = match s.controller(actor) {
                    Controller::Human => "to act",
                    Controller::Ai => "is thinking (AI)",
                };
                ui.label(who);
                ui.separator();
                let scenario = if s.scenario == gc_core::setup::CUSTOM_SCENARIO {
                    "custom".to_string()
                } else {
                    s.scenario.clone()
                };
                ui.label(format!("{}, {scenario}", names::era_name(&s.era)));
            });
            ui.horizontal(|ui| {
                for t in Team::BOTH {
                    ui.label(team_text(play, t));
                    ui.label(format!(
                        "{} cr, {} planets ({})",
                        s.credits_of(t),
                        s.planet_count(t),
                        match s.controller(t) {
                            Controller::Human => "human",
                            Controller::Ai => "AI",
                        }
                    ));
                    if t == Team::One {
                        ui.separator();
                    }
                }
            });
            ui.label(RichText::new(text::victory_progress(era, s)).small());
        });
    });

    egui::Area::new("actions".into()).anchor(Align2::RIGHT_BOTTOM, [-10.0, -10.0]).show(ctx, |ui| {
        egui::Frame::window(&ctx.global_style()).show(ui, |ui| {
            if play.human().is_some() {
                let team = play.human().unwrap_or(s.acting_team());
                if matches!(s.phase, Phase::Command) {
                    let hint = match &play.selected_fleet {
                        Some(n) => format!("Fleet at {} selected: click a lit lane's end to move.", node_name(n)),
                        None if view::movable_fleets(&play.rules, s).is_empty() => {
                            "No fleet can move. Build one on a planet you own.".to_string()
                        }
                        None => "Click one of your fleets to select it.".to_string(),
                    };
                    ui.label(RichText::new(hint).small());
                    let cost = match fleet_cost(&play.rules, s, team) {
                        Some(c) => format!("Next fleet: {c} cr"),
                        None => "No more fleets can be built".into(),
                    };
                    ui.label(RichText::new(cost).small());
                }
                if let Phase::Moved { last_move } = &s.phase {
                    ui.label(format!("Moved {} -> {}.", node_name(&last_move.from), node_name(&last_move.to)));
                }
                if matches!(s.phase, Phase::Summary) {
                    ui.label("The battle is over.");
                }
            } else if !s.is_over() {
                ui.label(RichText::new("AI turn. Space skips ahead.").small());
            }
            ui.horizontal(|ui| {
                if ui.button("Purchase (P)").clicked() {
                    ui_state.purchase = !ui_state.purchase;
                }
                if play.human().is_some() {
                    if action_button(ui, play, "Undo", &Action::UndoMove) {
                        requests.push(Request::Act(Action::UndoMove));
                    }
                    if action_button(ui, play, RichText::new("End turn").strong(), &Action::EndTurn) {
                        requests.push(Request::Act(Action::EndTurn));
                    }
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Overview").clicked() {
                    requests.push(Request::Overview);
                }
                if ui.button("Log (L)").clicked() {
                    ui_state.log = !ui_state.log;
                }
                if ui.button("Help").clicked() {
                    ui_state.help = !ui_state.help;
                }
                if ui.button("Menu (Esc)").clicked() {
                    ui_state.game_menu = !ui_state.game_menu;
                }
            });
        });
    });
}

/// Name, owner, values, fleets and lanes of the hovered or selected node.
fn planet_panel(ctx: &egui::Context, play: &Play, hover: Option<&str>, requests: &mut Vec<Request>) {
    let Some(node) = hover.or(play.selected_node.as_deref()) else { return };
    let era = play.era();
    if !era.lanes.contains_key(node) {
        return;
    }
    let s = &play.state;
    egui::Window::new(node_label(node))
        .id(egui::Id::new("planet-panel"))
        .anchor(Align2::RIGHT_TOP, [-10.0, 10.0])
        .collapsible(false)
        .resizable(false)
        .default_width(280.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Owner:");
                ui.label(owner_text(play, s.owner(node)));
                if let Some(t) = Team::BOTH.into_iter().find(|&t| era.base(t) == node) {
                    ui.label(RichText::new(format!("{} base", play.code(t))).italics());
                }
            });
            if let Some(p) = era.planet(node) {
                ui.label(format!(
                    "Ground battle: winner +{} cr, loser +{} cr. Income per battle while owned: {} cr.",
                    p.value.victory, p.value.defeat, p.value.turn
                ));
                if let Some(missions) = p.missions.get("con") {
                    ui.label(RichText::new(format!("Mission: {}", missions.join(", "))).small());
                }
            } else {
                ui.label(format!(
                    "Deep space: space battles pay +{} / +{} cr.",
                    era.space_value.victory, era.space_value.defeat
                ));
            }
            ui.horizontal(|ui| {
                ui.label("Fleet:");
                match s.fleet(node) {
                    None => {
                        ui.label("none");
                    }
                    Some(FleetSlot::Team(t)) => {
                        ui.label(team_text(play, t));
                    }
                    Some(FleetSlot::Contested) => {
                        ui.label(team_text(play, Team::One));
                        ui.label("and");
                        ui.label(team_text(play, Team::Two));
                        ui.label(RichText::new("contested").color(c32(view::CONTESTED)));
                    }
                }
            });
            ui.separator();
            ui.label("Lanes:");
            let dests =
                play.selected_fleet.as_deref().map(|f| view::destinations(&play.rules, s, f)).unwrap_or_default();
            for n in era.neighbours(node) {
                ui.horizontal(|ui| {
                    ui.label(format!("  {}", node_label(n)));
                    match s.owner(n) {
                        Some(Owner::Team(t)) => {
                            ui.label(team_text(play, t));
                        }
                        Some(Owner::Neutral) => {
                            ui.label(RichText::new("neutral").color(c32(NEUTRAL)));
                        }
                        None => {}
                    }
                    if let Some(f) = s.fleet(n) {
                        for t in view::fleet_teams(Some(f)) {
                            ui.label(RichText::new(format!("{} fleet", play.code(t))).color(team_c32(play, t)));
                        }
                    }
                    if play.selected_fleet.as_deref() == Some(node)
                        && let Some((_, kind)) = dests.iter().find(|(d, _)| d == n)
                    {
                        let (txt, col) = match kind {
                            view::Destination::Move => ("move", c32(view::LANE_MOVE)),
                            view::Destination::Attack => ("attack", c32(view::LANE_ATTACK)),
                        };
                        let action = Action::MoveFleet { from: node.to_string(), to: n.clone() };
                        if action_button(ui, play, RichText::new(txt).color(col), &action) {
                            requests.push(Request::Act(action));
                        }
                    }
                });
            }
            if let Some(team) = play.human()
                && era.is_planet(node)
                && s.owner(node) == Some(Owner::Team(team))
                && matches!(s.phase, Phase::Command)
            {
                ui.separator();
                let action = Action::BuildFleet { node: node.to_string() };
                let label = match fleet_cost(&play.rules, s, team) {
                    Some(c) => format!("Build fleet here ({c} cr)"),
                    None => "Build fleet here".to_string(),
                };
                if action_button(ui, play, label, &action) {
                    requests.push(Request::Act(action));
                }
            }
            ui.horizontal(|ui| {
                if ui.small_button("Focus").clicked() {
                    requests.push(Request::Focus(node.to_string()));
                }
            });
        });
}

/// Units and bonus cards: prices, what is owned, slots and mission weights.
fn purchase_window(ctx: &egui::Context, play: &Play, ui_state: &mut UiState, requests: &mut Vec<Request>) {
    let s = &play.state;
    let team = play.human().unwrap_or(s.acting_team());
    let code = play.code(team).to_string();
    let mut open = true;
    egui::Window::new(format!("Purchase: {} ({} cr)", team_name(&code), s.credits_of(team)))
        .id(egui::Id::new("purchase"))
        .open(&mut open)
        .default_width(560.0)
        .default_pos([60.0, 120.0])
        .show(ctx, |ui| {
            if play.human().is_none() || !matches!(s.phase, Phase::Command) {
                ui.label(RichText::new("Purchases are made at the start of your turn, before you move.").italics());
            }
            ui.horizontal(|ui| {
                ui.selectable_value(&mut ui_state.purchase_tab, PurchaseTab::Units, "Units");
                ui.selectable_value(&mut ui_state.purchase_tab, PurchaseTab::Bonuses, "Bonus cards");
            });
            ui.separator();
            match ui_state.purchase_tab {
                PurchaseTab::Units => {
                    ui.label("A unit class bought is yours for the rest of the game, in every battle.");
                    egui::Grid::new("units").striped(true).num_columns(5).show(ui, |ui| {
                        ui.strong("Unit");
                        ui.strong(format!("Class ({code})"));
                        ui.strong("Cost");
                        ui.strong("Owned");
                        ui.label("");
                        ui.end_row();
                        for u in &play.rules.units {
                            ui.label(&u.id);
                            ui.label(u.classes.get(&code).map_or("-", String::as_str));
                            ui.label(if u.cost == 0 { "free".to_string() } else { format!("{} cr", u.cost) });
                            let owned: Vec<&str> = Team::BOTH
                                .into_iter()
                                .filter(|t| s.units[t.index()].contains(&u.id))
                                .map(|t| play.code(t))
                                .collect();
                            ui.label(if owned.is_empty() { "-".to_string() } else { owned.join(", ") });
                            let action = Action::BuyUnit { unit: u.id.clone() };
                            if s.units[team.index()].contains(&u.id) {
                                ui.label("owned");
                            } else if action_button(ui, play, "Buy", &action) {
                                requests.push(Request::Act(action));
                            }
                            ui.end_row();
                        }
                    });
                }
                PurchaseTab::Bonuses => {
                    ui.label(
                        "A card in a slot can be played once in a battle. Putting a card in a slot costs its price; \
                         a card already there is lost without refund.",
                    );
                    ui.label(
                        "Weights: how well a card suits a mission, by the mission's name (spa* = space missions \
                         starting spa, *con = conquest, other = the rest). The computer player draws cards in \
                         proportion to them; a card with weight 0 cannot be played in that mission.",
                    );
                    ui.horizontal(|ui| {
                        ui.label("Your slots:");
                        for (i, b) in s.bonus_slots[team.index()].iter().enumerate() {
                            ui.label(format!("[{}] {}", i + 1, b.as_deref().unwrap_or("empty")));
                        }
                    });
                    let research = !play.rules.bonuses_start_researched;
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        egui::Grid::new("bonuses").striped(true).num_columns(4).show(ui, |ui| {
                            ui.strong("Card");
                            ui.strong("Price");
                            ui.strong("Weights");
                            ui.strong("Put in slot");
                            ui.end_row();
                            for b in &play.rules.bonuses {
                                ui.label(&b.id).on_hover_text(format!("Effect in battle: {}", b.effect));
                                if research {
                                    ui.label(format!("{} cr (research {} cr)", b.apply_cost, b.research_cost));
                                } else {
                                    ui.label(format!("{} cr", b.apply_cost));
                                }
                                let hints: Vec<String> =
                                    b.hints.iter().map(|(p, w)| format!("{} {w}", pretty_pattern(p))).collect();
                                ui.label(RichText::new(hints.join(", ")).small());
                                ui.horizontal(|ui| {
                                    if research && !s.researched[team.index()].contains(&b.id) {
                                        let action = Action::ResearchBonus { bonus: b.id.clone() };
                                        if action_button(ui, play, "Research", &action) {
                                            requests.push(Request::Act(action));
                                        }
                                    }
                                    for slot in 0..s.bonus_slots[team.index()].len() {
                                        let action = Action::SlotBonus { bonus: b.id.clone(), slot };
                                        let check = play.can(&action);
                                        let resp = ui.add_enabled(
                                            check.is_ok(),
                                            egui::Button::new(format!("{}", slot + 1)).small(),
                                        );
                                        let resp = match (&check, &s.bonus_slots[team.index()][slot]) {
                                            (Err(why), _) => resp.on_disabled_hover_text(why.as_str()),
                                            (Ok(()), Some(old)) => {
                                                resp.on_hover_text(format!("Replaces {old} (no refund)"))
                                            }
                                            (Ok(()), None) => resp.on_hover_text(format!("Slot {} is empty", slot + 1)),
                                        };
                                        if resp.clicked() {
                                            requests.push(Request::Act(action));
                                        }
                                    }
                                });
                                ui.end_row();
                            }
                        });
                    });
                }
            }
        });
    if !open {
        ui_state.purchase = false;
    }
}

/// The battle dialog: who fights where, the bonus cards, and the result.
fn battle_window(ctx: &egui::Context, play: &Play, requests: &mut Vec<Request>) {
    let s = &play.state;
    let Some((node, kind)) = view::current_battle(s) else { return };
    let attacker = s.active_team;
    let defender = attacker.other();
    let human = play.human();
    egui::Window::new(format!("Battle at {}", node_name(&node)))
        .id(egui::Id::new("battle"))
        .anchor(Align2::CENTER_BOTTOM, [0.0, -24.0])
        .collapsible(false)
        .resizable(false)
        .min_width(380.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(team_text(play, attacker));
                ui.label("attacks");
                ui.label(team_text(play, defender));
                ui.label(format!("in a {} battle.", kind_name(kind)));
            });
            match &s.phase {
                Phase::BattlePending { undo, .. } => {
                    let kind = battle_kind(s, &node);
                    ui.label(match kind {
                        gc_core::BattleKind::Space => "Both fleets meet: a space battle comes first.",
                        gc_core::BattleKind::Ground => "The fleet lands: a ground battle for the planet.",
                    });
                    if human.is_some() {
                        ui.horizontal(|ui| {
                            if action_button(ui, play, RichText::new("Fight").strong(), &Action::StartBattle) {
                                requests.push(Request::Act(Action::StartBattle));
                            }
                            if undo.is_some() && action_button(ui, play, "Retreat (undo the move)", &Action::UndoMove) {
                                requests.push(Request::Act(Action::UndoMove));
                            }
                        });
                    } else {
                        ui.label(RichText::new("The AI prepares the battle...").italics());
                    }
                }
                Phase::BonusCard { mission, defending, .. } => {
                    let team = if *defending { defender } else { attacker };
                    ui.label(format!("Mission: {mission}"));
                    ui.horizontal(|ui| {
                        ui.label(team_text(play, team));
                        ui.label(if *defending {
                            "(defender) may play one bonus card:"
                        } else {
                            "(attacker) may play one bonus card:"
                        });
                    });
                    let cards = slotted_cards(&play.rules, s, team, mission);
                    for (slot, bonus, weight) in &cards {
                        let action = Action::PlayBonus { slot: *slot };
                        let label = format!("[{}] {bonus}  (weight {weight})", slot + 1);
                        if human.is_some() {
                            if action_button(ui, play, label, &action) {
                                requests.push(Request::Act(action));
                            }
                        } else {
                            ui.label(label);
                        }
                    }
                    ui.label(
                        RichText::new("Weight: how well the card suits this mission; weight 0 cannot be played here.")
                            .small(),
                    );
                    if human.is_some() && action_button(ui, play, "Play no card", &Action::SkipBonus) {
                        requests.push(Request::Act(Action::SkipBonus));
                    }
                }
                Phase::Battle { mission, kind, .. } => {
                    ui.label(format!("Mission: {mission}"));
                    let played = |t: Team| s.active_bonus[t.index()].clone().unwrap_or_else(|| "no card".into());
                    ui.horizontal(|ui| {
                        ui.label("Cards:");
                        ui.label(team_text(play, attacker));
                        ui.label(played(attacker));
                        ui.label(team_text(play, defender));
                        ui.label(played(defender));
                    });
                    let chance = autoresolve::attacker_win_probability(&play.rules, s, &node, *kind, mission);
                    ui.label(format!("Auto-resolve: {} wins {:.0}% of the time.", play.code(attacker), chance * 100.0));
                    if human.is_some() {
                        ui.label(
                            RichText::new(
                                "Play the mission in Battlefront II and report the result, or let the engine decide.",
                            )
                            .small(),
                        );
                        let you = view::perspective(s);
                        ui.horizontal(|ui| {
                            if action_button(ui, play, RichText::new("Auto-resolve").strong(), &Action::AutoResolve) {
                                requests.push(Request::Act(Action::AutoResolve));
                            }
                            let won = Action::ResolveBattle { winner: you };
                            if action_button(ui, play, format!("{} won", play.code(you)), &won) {
                                requests.push(Request::Act(won));
                            }
                            let lost = Action::ResolveBattle { winner: you.other() };
                            if action_button(ui, play, format!("{} lost", play.code(you)), &lost) {
                                requests.push(Request::Act(lost));
                            }
                        });
                    } else {
                        ui.label(RichText::new("The battle is fought...").italics());
                    }
                }
                _ => {}
            }
        });
}

fn log_window(ctx: &egui::Context, play: &Play, ui_state: &mut UiState) {
    let mut open = true;
    egui::Window::new("Log")
        .id(egui::Id::new("log"))
        .open(&mut open)
        .anchor(Align2::LEFT_BOTTOM, [10.0, -10.0])
        .default_width(460.0)
        .resizable(false)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(160.0).stick_to_bottom(true).auto_shrink([false, true]).show(
                ui,
                |ui| {
                    for l in &play.log {
                        let mut t = RichText::new(format!("T{} {}", l.turn, l.text)).small();
                        if l.by_ai {
                            t = t.color(Color32::from_gray(150));
                        }
                        ui.label(t);
                    }
                },
            );
        });
    if !open {
        ui_state.log = false;
    }
}

fn game_menu(ctx: &egui::Context, ui_state: &mut UiState, requests: &mut Vec<Request>) {
    egui::Window::new("Menu")
        .id(egui::Id::new("game-menu"))
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            if ui.button("Resume").clicked() {
                ui_state.game_menu = false;
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut ui_state.save_path).desired_width(220.0));
                if ui.button("Save").clicked() {
                    requests.push(Request::Save(PathBuf::from(ui_state.save_path.trim())));
                }
                if ui.button("Load").clicked() {
                    requests.push(Request::Load(PathBuf::from(ui_state.save_path.trim())));
                }
            });
            if let Some(e) = &ui_state.menu_error {
                ui.label(RichText::new(e).color(Color32::RED));
            }
            ui.separator();
            if ui.button("New game...").clicked() {
                requests.push(Request::ToMenu);
            }
            if ui.button("Quit").clicked() {
                requests.push(Request::Quit);
            }
        });
}

fn help_window(ctx: &egui::Context, ui_state: &mut UiState) {
    let mut open = true;
    egui::Window::new("Help").open(&mut open).default_width(360.0).show(ctx, |ui| {
        for (k, v) in [
            ("Left drag", "rotate the view"),
            ("Right drag, WASD", "pan"),
            ("Q / E", "turn"),
            ("Wheel", "zoom"),
            ("Double-click", "focus a planet"),
            ("Click own fleet", "select it; its lanes light up"),
            ("Click a lit node", "move there (red: battle)"),
            ("P", "purchase window"),
            ("L", "log"),
            ("Space", "skip the AI's turn"),
            ("F / Home", "focus the selection / overview"),
            ("Esc", "menu: save, load, quit"),
        ] {
            ui.horizontal(|ui| {
                ui.strong(k);
                ui.label(v);
            });
        }
    });
    if !open {
        ui_state.help = false;
    }
}

fn game_over(ctx: &egui::Context, play: &Play, winner: Team, requests: &mut Vec<Request>) {
    egui::Window::new("Game over")
        .anchor(Align2::CENTER_CENTER, [0.0, -60.0])
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.heading(
                RichText::new(format!("{} wins the war!", team_label(play.era(), winner)))
                    .color(team_c32(play, winner)),
            );
            ui.horizontal(|ui| {
                if ui.button("New game").clicked() {
                    requests.push(Request::ToMenu);
                }
                if ui.button("Quit").clicked() {
                    requests.push(Request::Quit);
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_builds_setups() {
        let mut ui = UiState { seed: "42".into(), ..Default::default() };
        let s = ui.setup().unwrap();
        assert_eq!(s.seed, 42);
        assert_eq!(s.mode, SetupMode::Scenario("rep".into()));
        assert_eq!(ui.menu_era(), "cw");
        ui.scenario = None;
        ui.custom_era = "gcw".into();
        ui.victory = VictoryChoice::Turns;
        ui.turns = 12;
        ui.opponent_ai = false;
        let s = ui.setup().unwrap();
        assert_eq!(s.controllers, Some([Controller::Human; 2]));
        match s.mode {
            SetupMode::Custom(c) => {
                assert_eq!(c.era, "gcw");
                assert_eq!(c.victory, CustomVictory::Turns(12));
            }
            other => panic!("not custom: {other:?}"),
        }
        assert_eq!(ui.menu_era(), "gcw");
        ui.seed = "x".into();
        assert!(ui.setup().is_err());
    }

    #[test]
    fn colours_convert() {
        assert_eq!(c32(Srgba::rgb(1.0, 0.0, 0.0)), Color32::from_rgb(255, 0, 0));
    }
}
