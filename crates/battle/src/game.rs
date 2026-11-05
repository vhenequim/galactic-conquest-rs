//! The match in the app: one [`battle_sim::Match`] stepped in `FixedUpdate`
//! with the bots' [`battle_ai::Brains`], the human's input from
//! [`crate::player::PlayerIntent`], and every tick's events forwarded as
//! [`SimEvent`] messages (effects, sound, the kill feed, the HUD).
//!
//! [`MatchFactory`] keeps what a match is made of (the map, its collision
//! world, the classes and their rigs, the navigation, the command line's
//! settings), so the end screen can restart and scripts can change the
//! bots' difficulty. Nothing here decides gameplay: the match does.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use battle_ai::profile::{self, Profiles};
use battle_ai::{AiSettings, Brains};
use battle_nav::{NavConfig, NavMesh};
use battle_scene::BattleScene;
use battle_sim::classes::{ClassRig, ClassSpec};
use battle_sim::events::{MatchEvent, Outcome};
use battle_sim::setup::{HitboxMode, MatchConfig, MatchOverrides, MatchSetup, TeamSetup};
use battle_sim::soldier::Life;
use battle_sim::tuning::SimTuning;
use battle_sim::{
    AgentNote, Agents, Difficulty, Era, Match, MatchView, PostId, SceneWorld, SoldierId, SoldierInput, TeamId,
};
use bevy::prelude::*;

use crate::audio::{Sound, SoundKind};
use crate::hud::TuningStatus;
use crate::level::MapData;
use crate::player::{Feel, GodMode, PlayerIntent};

/// The match being played.
#[derive(Resource)]
pub struct MatchRes(pub Match);

/// The bots' brains of the match.
#[derive(Resource)]
pub struct BrainsRes(pub Brains);

/// The map's navigation (shared with the brains).
#[derive(Resource, Clone)]
pub struct NavRes(pub Arc<NavMesh>);

/// One event of the last fixed step.
#[derive(Message, Debug, Clone, PartialEq)]
pub struct SimEvent(pub MatchEvent);

/// A new match started (the end screen's restart): views and the HUD reset.
#[derive(Message, Debug, Clone, Copy)]
pub struct MatchRestarted;

/// How the app runs the match.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct GameFlags {
    /// Bots think and spawn; off, they neither think nor spawn.
    pub bots: bool,
    /// No human: a free camera watches an all-bot match.
    pub spectate: bool,
}

impl Default for GameFlags {
    fn default() -> Self {
        GameFlags { bots: true, spectate: false }
    }
}

/// The current bot difficulty per team slot (scripts change it).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct AiDifficulty(pub [Difficulty; 2]);

/// A script ended the match without playing it out: the end screen shows
/// this outcome and the match stops stepping.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct ForcedEnd(pub Option<Outcome>);

impl ForcedEnd {
    /// The match's own outcome, or the forced one.
    pub fn outcome(&self, m: &Match) -> Option<Outcome> {
        m.outcome().or(self.0)
    }
}

/// Both teams' tickets over the match, for the end screen.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct TicketCurve {
    /// Seconds into the match and tickets per team slot.
    pub samples: Vec<(f32, [u32; 2])>,
}

/// Seconds between ticket samples.
pub const TICKET_SAMPLE: f32 = 5.0;

/// What the app keeps of the human between fixed steps: the recoil before
/// the last step (the camera interpolates it) and what tells footsteps
/// and landings.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct HumanTrack {
    pub recoil_prev: Vec2,
    pub grounded: bool,
    pub vertical_speed: f32,
    pub step_phase: f32,
}

/// Changes to the match asked for by the HUD and scripts, applied in
/// `Update`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GameCommand {
    /// A new match with the same settings and the next seed.
    Restart,
    Difficulty(TeamId, Difficulty),
}

/// Pending [`GameCommand`]s.
#[derive(Resource, Debug, Clone, Default)]
pub struct GameCommands(pub Vec<GameCommand>);

/// Everything a match is made of, to build it again.
#[derive(Resource, Clone)]
pub struct MatchFactory {
    pub scene: Arc<BattleScene>,
    pub world: Arc<SceneWorld>,
    pub nav: Arc<NavMesh>,
    pub tuning: SimTuning,
    /// The era the match plays ([`MatchSetup::from_era`]); `None`: today's
    /// code path ([`MatchSetup::from_scene`]).
    pub era: Option<Era>,
    /// The rig of each class of [`MatchSetup::class_names`] (team 1's
    /// classes, then team 2's), when its asset loaded.
    pub rigs: Vec<Option<Arc<ClassRig>>>,
    pub overrides: MatchOverrides,
    /// A human plays (on the era's player side: a clone, or the Empire).
    pub human: bool,
    pub config: MatchConfig,
}

impl MatchFactory {
    /// The factory of a map's match: the classes' rigs from the map's
    /// soldier assets, the navigation loaded from `out/nav` or built.
    pub fn new(
        data: &MapData,
        tuning: SimTuning,
        overrides: MatchOverrides,
        human: bool,
        tick_hz: u32,
    ) -> MatchFactory {
        let era = data.era.clone();
        let setup = match_setup(&data.scene, era.as_ref(), &overrides, human).ok();
        let rigs: Vec<Option<Arc<ClassRig>>> = setup
            .iter()
            .flat_map(|s| s.class_names())
            .map(|class| {
                let asset = data.class_asset(&class)?;
                Some(Arc::new(ClassRig { rig: asset.rig.clone(), hitboxes: asset.hitboxes.clone() }))
            })
            .collect();
        let t = std::time::Instant::now();
        let cfg = NavConfig::from_movement(&tuning.movement);
        let nav = Arc::new(NavMesh::load_or_build(&data.scene, &data.world, &cfg, Some(&PathBuf::from("out/nav"))));
        info!("navigation ready in {:.0} ms: {:?}", t.elapsed().as_secs_f64() * 1000.0, nav.report());
        let threads = std::thread::available_parallelism().map_or(0, |n| (n.get() / 2).min(4));
        let rigged = !rigs.is_empty() && rigs.iter().all(Option::is_some);
        let config = MatchConfig {
            tick_hz: tick_hz.clamp(10, 1000),
            threads,
            hitboxes: if rigged { HitboxMode::Rig } else { HitboxMode::Mannequin },
            ..Default::default()
        };
        MatchFactory {
            scene: data.scene.clone(),
            world: data.world.clone(),
            nav,
            tuning,
            era,
            rigs,
            overrides,
            human,
            config,
        }
    }

    /// A fresh match and its brains.
    pub fn build(&self) -> Result<(Match, Brains), String> {
        let setup =
            match_setup(&self.scene, self.era.as_ref(), &self.overrides, self.human).map_err(|e| e.to_string())?;
        // One spec per class, in `class_names` order, each with its rig.
        let classes = setup
            .class_names()
            .iter()
            .enumerate()
            .map(|(i, class)| {
                let rig = self.rigs.get(i).cloned().flatten();
                ClassSpec::new(class, &self.tuning, self.scene.unit(class), rig)
            })
            .collect();
        let settings = AiSettings::from_setup(&setup);
        let m = Match::new(
            self.scene.clone(),
            self.world.clone(),
            self.tuning.clone(),
            setup,
            self.config.clone(),
            classes,
        );
        let brains = Brains::new(&m.view(), self.nav.clone(), settings);
        Ok((m, brains))
    }

    /// New brains for a running match with these difficulties.
    pub fn brains(&self, m: &Match, difficulty: [Difficulty; 2]) -> Brains {
        let settings = AiSettings { difficulty, ..AiSettings::from_setup(m.setup()) };
        Brains::new(&m.view(), self.nav.clone(), settings)
    }
}

/// A match's setup: from the era when there is one
/// ([`MatchSetup::from_era`]), else from the scene as before eras.
pub fn match_setup(
    scene: &BattleScene,
    era: Option<&Era>,
    overrides: &MatchOverrides,
    human: bool,
) -> Result<MatchSetup, battle_sim::setup::SetupError> {
    match era {
        Some(e) => MatchSetup::from_era(scene, e, overrides, human),
        None => MatchSetup::from_scene(scene, overrides, human),
    }
}

/// The match's agents as the app runs them: the brains, or nothing when
/// bots are off.
pub struct AppAgents<'a> {
    pub brains: &'a mut Brains,
    pub bots: bool,
}

impl Agents for AppAgents<'_> {
    fn think(&mut self, view: &MatchView<'_>, inputs: &mut [SoldierInput]) {
        if self.bots {
            self.brains.think(view, inputs);
        }
    }

    fn spawn_choice(&mut self, view: &MatchView<'_>, soldier: SoldierId) -> Option<PostId> {
        if !self.bots {
            return None;
        }
        self.brains.spawn_choice(view, soldier)
    }

    fn drain_notes(&mut self, out: &mut Vec<AgentNote>) {
        self.brains.drain_notes(out);
    }
}

/// The display name of a side key.
pub fn side_name(side: &str) -> String {
    match side.to_ascii_lowercase().as_str() {
        "imp" => "Empire".into(),
        "all" => "Rebels".into(),
        "rep" => "Republic".into(),
        "cis" => "CIS".into(),
        other => other.to_ascii_uppercase(),
    }
}

/// A team's name on the score: the era's (`Republic`, `Separatists`),
/// else its side's ([`side_name`]).
pub fn display_name(t: &TeamSetup) -> String {
    t.display.clone().filter(|d| !d.trim().is_empty()).unwrap_or_else(|| side_name(&t.side))
}

/// A team's display name in a match.
pub fn team_name(m: &Match, team: TeamId) -> String {
    display_name(m.setup().team(team))
}

/// A soldier by `me` (the human), id number or name (any case).
pub fn find_soldier(m: &Match, who: &str) -> Option<SoldierId> {
    if who.eq_ignore_ascii_case("me") {
        return m.human();
    }
    if let Ok(n) = who.parse::<u16>() {
        return m.soldier(SoldierId(n)).map(|s| s.id);
    }
    m.soldiers().iter().find(|s| s.name.eq_ignore_ascii_case(who)).map(|s| s.id)
}

/// A post by name (`cp3`) or its 1-based number on the spawn screen.
pub fn find_post(scene: &BattleScene, who: &str) -> Option<PostId> {
    if let Some(i) = scene.command_posts.iter().position(|cp| cp.name.eq_ignore_ascii_case(who)) {
        return Some(PostId(i as u8));
    }
    let n = who.parse::<usize>().ok()?;
    (1..=scene.command_posts.len()).contains(&n).then(|| PostId((n - 1) as u8))
}

/// A team by side key (`imp`), team number or display name.
pub fn find_team(setup: &MatchSetup, who: &str) -> Option<TeamId> {
    setup
        .teams
        .iter()
        .find(|t| {
            t.side.eq_ignore_ascii_case(who)
                || t.team.0.to_string() == who
                || t.name.eq_ignore_ascii_case(who)
                || side_name(&t.side).eq_ignore_ascii_case(who)
                || display_name(t).eq_ignore_ascii_case(who)
        })
        .map(|t| t.team)
}

/// Health god mode adds over full for each step.
const GOD_CUSHION: f32 = 100_000.0;

/// One fixed step: the human's input, god mode, the match with the
/// brains, the events out as messages, the human's footsteps and landings.
#[allow(clippy::too_many_arguments)]
pub fn step_match(
    mut game: ResMut<MatchRes>,
    mut brains: ResMut<BrainsRes>,
    flags: Res<GameFlags>,
    god: Res<GodMode>,
    forced: Res<ForcedEnd>,
    mut intent: ResMut<PlayerIntent>,
    mut track: ResMut<HumanTrack>,
    mut feel: ResMut<Feel>,
    mut out: MessageWriter<SimEvent>,
    mut sounds: MessageWriter<Sound>,
) {
    if forced.0.is_some() {
        return;
    }
    let m = &mut game.0;
    let human = m.human();
    if let Some(me) = human {
        let input = intent.take_input();
        m.set_input(me, input);
        // God mode: a cushion over full health for this step, so no
        // single bolt kills (an A280 headshot does 187.5 to a 160 HP soldier).
        if god.0
            && let Some(s) = m.debug_soldier_mut(me)
            && s.is_alive()
        {
            s.health = s.max_health + GOD_CUSHION;
        }
        if let Some(s) = m.soldier(me) {
            track.recoil_prev = s.aim.recoil;
        }
    }
    let mut agents = AppAgents { brains: &mut brains.0, bots: flags.bots };
    for e in m.step(&mut agents) {
        match e {
            MatchEvent::Shot { soldier, .. } if Some(*soldier) == human => feel.shots += 1,
            MatchEvent::Damaged { target, .. } if Some(*target) == human => feel.hits += 1,
            _ => {}
        }
        out.write(SimEvent(e.clone()));
    }
    if god.0
        && let Some(s) = human.and_then(|me| m.debug_soldier_mut(me))
        && s.is_alive()
    {
        s.health = s.health.min(s.max_health);
    }
    // Footsteps and landings of the human, from its controller.
    let Some(s) = human.and_then(|me| m.soldier(me)) else { return };
    let mv = &s.mover;
    if s.is_alive() {
        if mv.grounded && !track.grounded && track.vertical_speed < -1.0 {
            let speed = -track.vertical_speed;
            feel.landed = Some(feel.landed.map_or(speed, |v: f32| v.max(speed)));
            if speed > 4.0 {
                sounds.write(Sound::new(SoundKind::Land).volume((speed / 10.0).min(1.0)));
            }
        }
        if mv.grounded && (track.step_phase * 2.0).floor() != (mv.step_phase * 2.0).floor() && mv.speed() > 0.5 {
            let run = m.classes()[s.class].movement.run_speed.max(0.1);
            let v = (mv.speed() / run).clamp(0.3, 1.2);
            sounds.write(Sound::new(SoundKind::Footstep).volume(0.5 * v));
        }
    }
    track.grounded = mv.grounded;
    track.vertical_speed = mv.velocity.y;
    track.step_phase = mv.step_phase;
}

/// Samples both teams' tickets every [`TICKET_SAMPLE`] seconds and at the end.
pub fn sample_tickets(game: Res<MatchRes>, forced: Res<ForcedEnd>, mut curve: ResMut<TicketCurve>) {
    let m = &game.0;
    let t = m.time();
    let over = forced.outcome(m).is_some();
    let push = match curve.samples.last() {
        None => true,
        Some(&(at, _)) => t - at >= TICKET_SAMPLE - 1e-4 || (over && at < t),
    };
    if push {
        curve.samples.push((t, m.conquest().tickets));
    }
}

/// Applies restarts and difficulty changes.
#[allow(clippy::too_many_arguments)]
pub fn apply_game_commands(
    mut commands: ResMut<GameCommands>,
    mut factory: ResMut<MatchFactory>,
    mut game: ResMut<MatchRes>,
    mut brains: ResMut<BrainsRes>,
    mut ai: ResMut<AiDifficulty>,
    mut forced: ResMut<ForcedEnd>,
    mut curve: ResMut<TicketCurve>,
    mut track: ResMut<HumanTrack>,
    mut status: ResMut<TuningStatus>,
    mut restarted: MessageWriter<MatchRestarted>,
) {
    for c in std::mem::take(&mut commands.0) {
        match c {
            GameCommand::Restart => {
                factory.overrides.seed = Some(game.0.setup().seed.wrapping_add(1));
                match factory.build() {
                    Ok((m, b)) => {
                        info!("new match, seed {}", m.setup().seed);
                        game.0 = m;
                        brains.0 = b;
                        if ai.0 != [game.0.setup().teams[0].difficulty, game.0.setup().teams[1].difficulty] {
                            brains.0 = factory.brains(&game.0, ai.0);
                        }
                        forced.0 = None;
                        *curve = TicketCurve::default();
                        *track = HumanTrack::default();
                        restarted.write(MatchRestarted);
                    }
                    Err(e) => status.error = Some(format!("restart: {e}")),
                }
            }
            GameCommand::Difficulty(team, level) => {
                ai.0[team.slot()] = level;
                let side = game.0.setup().team(team).side.clone();
                factory.overrides.difficulty.sides.insert(side, level);
                brains.0 = factory.brains(&game.0, ai.0);
                status.notice = Some((format!("{} bots: {level}", team_name(&game.0, team)), 0.0));
            }
        }
    }
}

/// Where the difficulty profiles come from, for hot reload.
#[derive(Resource, Debug, Clone)]
pub struct ProfileWatch {
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    pub timer: f32,
}

impl Default for ProfileWatch {
    fn default() -> Self {
        let path = profile::default_path();
        let modified = std::fs::metadata(&path).ok().and_then(|m| m.modified().ok());
        ProfileWatch { path, modified, timer: 0.0 }
    }
}

/// Reloads `difficulty.ron` when it changes; a bad file keeps the last
/// good profiles and shows the error.
pub fn watch_profiles(
    time: Res<Time<Real>>,
    mut watch: ResMut<ProfileWatch>,
    mut brains: ResMut<BrainsRes>,
    mut status: ResMut<TuningStatus>,
) {
    watch.timer += time.delta_secs();
    if watch.timer < 0.25 {
        return;
    }
    watch.timer = 0.0;
    let modified = std::fs::metadata(&watch.path).ok().and_then(|m| m.modified().ok());
    if modified.is_none() || modified == watch.modified {
        return;
    }
    watch.modified = modified;
    match Profiles::load(&watch.path) {
        Ok(p) => {
            info!("bot profiles reloaded from {}", watch.path.display());
            brains.0.set_profiles(p);
            status.notice = Some(("difficulty reloaded".into(), 0.0));
        }
        Err(e) => {
            warn!("{e}");
            status.error = Some(format!("difficulty: {e}"));
        }
    }
}

/// Requests a spawn for a waiting human at the first post it can use (the
/// benchmark, which has nobody to press a key).
pub fn auto_spawn(mut game: ResMut<MatchRes>) {
    let m = &mut game.0;
    let Some(me) = m.human() else { return };
    let Some(s) = m.soldier(me) else { return };
    if !matches!(s.life, Life::Waiting { choice: None, .. }) {
        return;
    }
    let team = s.team;
    let post = m.conquest().owned_by(team).find(|&p| m.conquest().can_spawn(team, p));
    if let Some(p) = post {
        let _ = m.request_spawn(me, p);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::ecs::message::Messages;
    use bevy::time::TimeUpdateStrategy;

    use super::*;

    fn factory(human: bool) -> MatchFactory {
        let data = MapData::synthetic(battle_scene::test_arena());
        MatchFactory::new(&data, SimTuning::default(), MatchOverrides::default(), human, 120)
    }

    #[test]
    fn names_of_soldiers_posts_and_teams() {
        let (m, _) = factory(true).build().unwrap();
        assert_eq!(find_soldier(&m, "me"), Some(SoldierId(0)));
        assert_eq!(find_soldier(&m, "3"), Some(SoldierId(3)));
        assert_eq!(find_soldier(&m, "all-02"), Some(SoldierId(9)));
        assert_eq!(find_soldier(&m, "nobody"), None);
        assert_eq!(find_post(m.scene(), "CP2"), Some(PostId(1)));
        assert_eq!(find_post(m.scene(), "1"), Some(PostId(0)));
        assert_eq!(find_post(m.scene(), "3"), None);
        assert_eq!(find_team(m.setup(), "imp"), Some(TeamId::ONE));
        assert_eq!(find_team(m.setup(), "2"), Some(TeamId::TWO));
        assert_eq!(find_team(m.setup(), "rebels"), Some(TeamId::TWO));
        assert_eq!(team_name(&m, TeamId::ONE), "Empire");
        assert_eq!(team_name(&m, TeamId::TWO), "Rebels");
    }

    /// The Clone Wars arena: the era's names on the score, one rig slot per
    /// class (clone, B1, B2), call signs in place of IMP-01.
    #[test]
    fn the_clone_wars_names_its_teams_and_classes() {
        let data = MapData::synthetic(battle_scene::test_arena_cw()).with_era(Era::named("cw"));
        let f = MatchFactory::new(&data, SimTuning::default(), MatchOverrides::default(), true, 120);
        assert_eq!(f.rigs.len(), 3, "every class index gets a rig slot");
        let (m, _) = f.build().unwrap();
        assert_eq!(team_name(&m, TeamId::ONE), "Republic");
        assert_eq!(team_name(&m, TeamId::TWO), "Separatists");
        assert_eq!(find_team(m.setup(), "separatists"), Some(TeamId::TWO));
        let names: Vec<&str> = m.classes().iter().map(|c| c.class.as_str()).collect();
        assert_eq!(names, ["rep_inf_ep3_rifleman", "cis_inf_marine", "cis_inf_rifleman"]);
        let me = m.soldier(m.human().unwrap()).unwrap();
        assert_eq!(me.class, 0);
        assert!(me.name.starts_with("CT-"), "{}", me.name);
        // The GCW still says Empire.
        let gcw = MapData::synthetic(battle_scene::test_arena()).with_era(Era::named("gcw"));
        let (m, _) =
            MatchFactory::new(&gcw, SimTuning::default(), MatchOverrides::default(), true, 120).build().unwrap();
        assert_eq!((team_name(&m, TeamId::ONE), team_name(&m, TeamId::TWO)), ("Empire".into(), "Rebels".into()));
    }

    /// The fixed step in an app without a window: the human spawns where
    /// it asked and walks, bots spawn, events arrive as messages; with bots
    /// off nobody else spawns.
    #[test]
    fn the_app_steps_the_match() {
        let run = |bots: bool| {
            let f = factory(true);
            let (m, b) = f.build().unwrap();
            let mut app = App::new();
            app.add_plugins(MinimalPlugins)
                .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(1.0 / 60.0)))
                .insert_resource(Time::<Fixed>::from_hz(120.0))
                .insert_resource(MatchRes(m))
                .insert_resource(BrainsRes(b))
                .insert_resource(GameFlags { bots, ..Default::default() })
                // The bots now shoot the human walking at them in the open.
                .insert_resource(GodMode(true))
                .init_resource::<ForcedEnd>()
                .init_resource::<PlayerIntent>()
                .init_resource::<HumanTrack>()
                .init_resource::<Feel>()
                .add_message::<SimEvent>()
                .add_message::<Sound>()
                .add_systems(FixedUpdate, step_match);
            let me = app.world().resource::<MatchRes>().0.human().unwrap();
            app.world_mut().resource_mut::<MatchRes>().0.request_spawn(me, PostId(0)).unwrap();
            app.world_mut().resource_mut::<PlayerIntent>().wish = Vec2::Y;
            let mut spawned = 0;
            for _ in 0..(4 * 60) {
                app.update();
                let events = app.world().resource::<Messages<SimEvent>>();
                spawned +=
                    events.iter_current_update_messages().filter(|e| matches!(e.0, MatchEvent::Spawned { .. })).count();
            }
            let m = &app.world().resource::<MatchRes>().0;
            let s = m.soldier(me).unwrap();
            let post = Vec3::new(-20.0, 0.0, -20.0);
            assert!(s.is_alive(), "bots {bots}: {:?} deaths {}", s.life, s.score.deaths);
            assert!(s.mover.feet.distance(post) > 8.0, "the human walked: {}", s.mover.feet);
            (spawned, m.soldiers().iter().filter(|s| s.is_alive()).count())
        };
        let (events, alive) = run(true);
        // Every soldier spawned; with 160 HP riflemen a bot may already
        // have died (respawns take 5 s).
        assert!(alive >= 8 && (alive..=16).contains(&events), "{events} spawn events, {alive} alive");
        assert_eq!(run(false), (1, 1), "only the human");
    }
}
