//! `battle-ai`: the bots' brains. See `docs/design/s2-bots.md`, "Combat AI".
//!
//! [`Brains`] implements [`battle_sim::Agents`]: each tick it turns what
//! every bot perceived into a [`battle_sim::SoldierInput`], exactly the
//! input a human produces (movement wish, mouse look in degrees, buttons),
//! so bots move, aim and shoot through the same controller, `Aim`, spread
//! and recoil as the player.
//!
//! The design's layers: [`perception`] (the only reader of true enemy
//! positions: sight with awareness, hearing, memory, squad callouts), an
//! aim model (an Ornstein-Uhlenbeck error over a spring "hand", reaction
//! times, recoil compensation, burst discipline), utility goals with
//! hysteresis over a small action machine (go to, hold, peek, duck,
//! turn), a fight layer that shoots on top of any action, Killzone-style
//! position evaluation for cover, squads and a team commander. Every
//! difficulty number is in [`profile`].
//!
//! Skeleton state: bots stand where they spawn and spawn at the first post
//! their team can use. [`profile`] holds the full difficulty tables.

pub mod duel;
pub mod perception;
pub mod profile;

use std::path::PathBuf;
use std::sync::Arc;

use battle_nav::NavMesh;
use battle_sim::rng::{SimRng, tag};
use battle_sim::{Agents, Difficulty, MatchSetup, MatchView, PostId, SoldierId, SoldierInput, TeamId};
use glam::Vec3;

use crate::perception::Perception;
use crate::profile::Profiles;

/// How the bots of a match are set up.
#[derive(Debug, Clone, PartialEq)]
pub struct AiSettings {
    /// Per team slot.
    pub difficulty: [Difficulty; 2],
    pub seed: u64,
    /// Difficulty overrides (`assets/difficulty.ron` by default); `None`
    /// uses the built-in numbers only.
    pub profile_path: Option<PathBuf>,
}

impl AiSettings {
    /// The match's difficulties and seed, with the shipped override file.
    pub fn from_setup(setup: &MatchSetup) -> AiSettings {
        AiSettings {
            difficulty: [setup.teams[0].difficulty, setup.teams[1].difficulty],
            seed: setup.seed,
            profile_path: Some(profile::default_path()),
        }
    }
}

/// What a bot is doing, for the debug overlay and lab dumps.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BotDebug {
    pub difficulty: Difficulty,
    /// The current goal (`capture cp3`, `take cover`...).
    pub goal: String,
    /// The current action (`goto`, `hold`, `peek left`...).
    pub action: String,
    pub target: Option<SoldierId>,
    /// Awareness of each enemy it is noticing or has noticed, 0..1.
    pub awareness: Vec<(SoldierId, f32)>,
    /// Remembered contacts: who (if known), where, seconds since seen.
    pub contacts: Vec<(Option<SoldierId>, Vec3, f32)>,
    /// The path being followed.
    pub path: Vec<Vec3>,
    pub cover: Option<Vec3>,
    /// Current aim error, degrees.
    pub aim_error: f32,
    /// Still inside the reaction time for the current target.
    pub reacting: bool,
}

/// One bot's state.
#[derive(Debug, Clone)]
struct Bot {
    id: SoldierId,
    team: TeamId,
    difficulty: Difficulty,
    perception: Perception,
    #[allow(dead_code)]
    rng: SimRng,
}

/// Every bot of a match.
pub struct Brains {
    nav: Arc<NavMesh>,
    profiles: Profiles,
    /// Per soldier slot; `None` for the human.
    bots: Vec<Option<Bot>>,
    /// Why the override file was not used, if it was not.
    profile_error: Option<String>,
}

impl Brains {
    /// Brains for every bot in `view`'s roster.
    pub fn new(view: &MatchView<'_>, nav: Arc<NavMesh>, settings: AiSettings) -> Brains {
        let (profiles, profile_error) = match &settings.profile_path {
            Some(p) => match Profiles::load(p) {
                Ok(p) => (p, None),
                Err(e) => (Profiles::default(), Some(e.to_string())),
            },
            None => (Profiles::default(), None),
        };
        let bots = view
            .roster()
            .map(|r| {
                (r.control == battle_sim::soldier::Control::Bot).then(|| Bot {
                    id: r.id,
                    team: r.team,
                    difficulty: settings.difficulty[r.team.slot()],
                    perception: Perception::default(),
                    rng: SimRng::stream(settings.seed, tag::DECISION, u64::from(r.id.0)),
                })
            })
            .collect();
        Brains { nav, profiles, bots, profile_error }
    }

    pub fn nav(&self) -> &Arc<NavMesh> {
        &self.nav
    }

    pub fn profiles(&self) -> &Profiles {
        &self.profiles
    }

    /// Replaces the difficulty profiles (the app reloads `difficulty.ron`
    /// while it runs); bots use them from their next decision.
    pub fn set_profiles(&mut self, profiles: Profiles) {
        self.profiles = profiles;
        self.profile_error = None;
    }

    /// Why the difficulty override file was not used.
    pub fn profile_error(&self) -> Option<&str> {
        self.profile_error.as_deref()
    }

    /// What bot `id` is doing.
    pub fn debug(&self, id: SoldierId) -> Option<BotDebug> {
        let bot = self.bots.get(id.index())?.as_ref()?;
        Some(BotDebug { difficulty: bot.difficulty, goal: "idle".into(), action: "hold".into(), ..Default::default() })
    }
}

impl Agents for Brains {
    fn think(&mut self, view: &MatchView<'_>, _inputs: &mut [SoldierInput]) {
        for bot in self.bots.iter_mut().flatten() {
            let profile = self.profiles.get(bot.difficulty);
            bot.perception.update(bot.id, view, profile);
        }
    }

    fn spawn_choice(&mut self, view: &MatchView<'_>, soldier: SoldierId) -> Option<PostId> {
        let team = self.bots.get(soldier.index())?.as_ref()?.team;
        let c = view.conquest();
        c.owned_by(team).find(|&p| c.can_spawn(team, p))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use battle_sim::setup::MatchOverrides;
    use battle_sim::{Match, MatchConfig, SceneWorld};

    use super::*;

    /// Only `perception` may read true enemy positions.
    #[test]
    fn only_perception_calls_sensors() {
        let needle = concat!(".sensors", "()");
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![root.clone()];
        let mut offenders = Vec::new();
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    if path.file_name().is_some_and(|n| n != "perception") {
                        stack.push(path);
                    }
                } else if path.extension().is_some_and(|e| e == "rs")
                    && std::fs::read_to_string(&path).unwrap().contains(needle)
                {
                    offenders.push(path.strip_prefix(&root).unwrap().display().to_string());
                }
            }
        }
        assert!(offenders.is_empty(), "the sensors call outside perception: {offenders:?}");
    }

    #[test]
    fn brains_run_a_match_on_the_arena() {
        let scene = Arc::new(battle_scene::test_arena());
        let world = Arc::new(SceneWorld::build(&scene));
        let setup = MatchSetup::from_scene(&scene, &MatchOverrides::default(), false).unwrap();
        let nav = Arc::new(NavMesh::build(&scene, &world, &battle_nav::NavConfig::default()));
        let settings = AiSettings::from_setup(&setup);
        let mut m = Match::new(scene, world, Default::default(), setup, MatchConfig::default(), Vec::new());
        let mut brains = Brains::new(&m.view(), nav, settings);
        assert!(brains.profile_error().is_none(), "{:?}", brains.profile_error());
        for _ in 0..(4 * 120) {
            m.step(&mut brains);
        }
        assert!(m.soldiers().iter().filter(|s| s.is_alive()).count() >= 8);
        assert_eq!(brains.debug(SoldierId(0)).unwrap().difficulty, Difficulty::Normal);
    }
}
