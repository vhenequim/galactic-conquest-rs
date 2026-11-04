//! Scripted input for reproducible runs (`battle --script FILE`): timed
//! actions in simulation seconds, one per line.
//!
//! ```text
//! # time  action        arguments
//! 0.0     tp            0 0 20 0 0      # x y z yaw pitch (degrees)
//! 0.5     move          1 0             # forward right, held until changed
//! 1.0     look          10 -2 0.25      # degrees right and up, over seconds
//! 1.0     lookat        0 5             # absolute yaw and pitch, degrees
//! 1.2     fire          on              # fire, ads, sprint, crouch, walk, jump: on/off
//! 1.3     press         jump            # one press: jump, crouch, reload
//! 2.0     shot          out/burst.png   # save a screenshot
//! 2.0     debug         on              # the tuning overlay
//! 2.0     god           on              # no lasting damage
//! 2.0     slowmo        0.05            # 1/20 of the normal time per frame (up to 8: fast forward)
//! 2.0     aim           nearest         # keep the view on a soldier's chest (name, nearest visible enemy, off)
//! 0.0     spawn         cp1             # pick a post on the spawn screen (name or 1..6)
//! 3.0     post          cp3 imp 0.4     # set a post: owner (imp, all, 1, 2, none), charge
//! 3.0     difficulty    all hard        # a team's bots: easy, normal, hard, elite
//! 3.0     bots          off             # bots stop thinking and spawning
//! 3.0     follow        ALL-03          # view through a soldier (name, id, me or none)
//! 3.0     select        ALL-03          # the soldier the AI debug view shows
//! 3.0     aidebug       on              # the F4 AI debug view
//! 3.0     kill          IMP-02 ALL-05 head  # a made-up kill feed line (killer may be none)
//! 3.0     end           imp tickets     # end the match: winner (imp, all, none), reason
//! 4.0     quit
//! ```
//!
//! Lines run in time order (ties keep file order). The runner is pure:
//! the Bevy driver in [`crate::player`] feeds it the simulation clock and
//! resolves names of posts, teams and soldiers against the match.

use std::path::PathBuf;

use battle_sim::Difficulty;
use battle_sim::events::EndReason;
use bevy::math::{Vec2, Vec3};

/// Why a script could not be read.
#[derive(Debug, thiserror::Error)]
pub enum ScriptError {
    #[error("cannot read {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("line {line}: {message}")]
    Syntax { line: usize, message: String },
}

/// A held control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Fire,
    Ads,
    Sprint,
    Crouch,
    Walk,
    Jump,
}

/// A one-off press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Jump,
    Crouch,
    Reload,
}

/// One scripted action.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Teleport {
        feet: Vec3,
        yaw: f32,
        pitch: f32,
    },
    Move {
        forward: f32,
        right: f32,
    },
    /// Turn by degrees on screen (x right, y up) over `over` seconds.
    Look {
        delta: Vec2,
        over: f32,
    },
    LookAt {
        yaw: f32,
        pitch: f32,
    },
    Hold {
        button: Button,
        on: bool,
    },
    Press(Press),
    Shot(PathBuf),
    Debug(bool),
    /// The player takes no lasting damage (verification runs).
    God(bool),
    /// Simulation seconds per rendered frame, as a fraction of the normal
    /// 1/60 s (slow motion for screenshots of fast things; above 1 it fast
    /// forwards).
    Slowmo(f32),
    /// Keep the human's view on a soldier's chest every step (a name, or
    /// `nearest` for the nearest enemy in sight); `None` stops.
    Aim(Option<String>),
    /// Request a spawn at a post (its name, or its number on the spawn screen).
    Spawn(String),
    /// Set a post's owner (a team key, or `None` for neutral) and charge.
    Post {
        post: String,
        owner: Option<String>,
        charge: f32,
    },
    /// A team's bot difficulty from now on.
    Difficulty {
        team: String,
        level: Difficulty,
    },
    /// Bots think and spawn (on) or stand (off).
    Bots(bool),
    /// View through a soldier (`None`: back to the human or the free camera).
    Follow(Option<String>),
    /// The soldier the AI debug view describes.
    Select(String),
    /// The F4 AI debug view.
    AiDebug(bool),
    /// A made-up kill for the kill feed.
    Kill {
        killer: Option<String>,
        victim: String,
        head: bool,
    },
    /// End the match now (the end screen without playing it out).
    End {
        winner: Option<String>,
        reason: EndReason,
    },
    Quit,
}

/// An action and when it runs.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub time: f32,
    pub line: usize,
    pub action: Action,
}

/// A parsed script, in time order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Script {
    pub steps: Vec<Step>,
}

impl Script {
    /// Reads and parses a script file.
    pub fn load(path: &std::path::Path) -> Result<Script, ScriptError> {
        let text =
            std::fs::read_to_string(path).map_err(|source| ScriptError::Io { path: path.to_path_buf(), source })?;
        // Some Windows editors start UTF-8 files with a byte order mark.
        Script::parse(text.strip_prefix('\u{feff}').unwrap_or(&text))
    }

    /// Parses script text.
    pub fn parse(text: &str) -> Result<Script, ScriptError> {
        let mut steps = Vec::new();
        for (i, raw) in text.lines().enumerate() {
            let line = i + 1;
            let content = raw.split('#').next().unwrap_or("").trim();
            if content.is_empty() {
                continue;
            }
            let words: Vec<&str> = content.split_whitespace().collect();
            let err = |message: String| ScriptError::Syntax { line, message };
            let time: f32 = words[0].parse().map_err(|_| err(format!("bad time {:?}", words[0])))?;
            if !time.is_finite() || time < 0.0 {
                return Err(err(format!("bad time {time}")));
            }
            let Some(verb) = words.get(1) else { return Err(err("missing action".into())) };
            let args = &words[2..];
            let nums = |n: usize, optional: usize| -> Result<Vec<f32>, ScriptError> {
                if args.len() < n || args.len() > n + optional {
                    return Err(err(format!("{verb} takes {n} numbers")));
                }
                args.iter()
                    .map(|a| {
                        a.parse::<f32>().ok().filter(|v| v.is_finite()).ok_or_else(|| err(format!("bad number {a:?}")))
                    })
                    .collect()
            };
            let onoff = || -> Result<bool, ScriptError> {
                match args {
                    ["on"] => Ok(true),
                    ["off"] => Ok(false),
                    _ => Err(err(format!("{verb} takes on or off"))),
                }
            };
            let action = match *verb {
                "tp" => {
                    let v = nums(5, 0)?;
                    Action::Teleport { feet: Vec3::new(v[0], v[1], v[2]), yaw: v[3], pitch: v[4] }
                }
                "move" => {
                    let v = nums(2, 0)?;
                    Action::Move { forward: v[0].clamp(-1.0, 1.0), right: v[1].clamp(-1.0, 1.0) }
                }
                "look" => {
                    let v = nums(2, 1)?;
                    Action::Look { delta: Vec2::new(v[0], v[1]), over: v.get(2).copied().unwrap_or(0.0).max(0.0) }
                }
                "lookat" => {
                    let v = nums(2, 0)?;
                    Action::LookAt { yaw: v[0], pitch: v[1] }
                }
                "fire" => Action::Hold { button: Button::Fire, on: onoff()? },
                "ads" => Action::Hold { button: Button::Ads, on: onoff()? },
                "sprint" => Action::Hold { button: Button::Sprint, on: onoff()? },
                "crouch" => Action::Hold { button: Button::Crouch, on: onoff()? },
                "walk" => Action::Hold { button: Button::Walk, on: onoff()? },
                "jump" => Action::Hold { button: Button::Jump, on: onoff()? },
                "press" => match args {
                    ["jump"] => Action::Press(Press::Jump),
                    ["crouch"] => Action::Press(Press::Crouch),
                    ["reload"] => Action::Press(Press::Reload),
                    _ => return Err(err("press takes jump, crouch or reload".into())),
                },
                "shot" => match args {
                    [path] => Action::Shot(PathBuf::from(path)),
                    _ => return Err(err("shot takes one path".into())),
                },
                "debug" => Action::Debug(onoff()?),
                "god" => Action::God(onoff()?),
                "slowmo" => {
                    let v = nums(1, 0)?;
                    Action::Slowmo(v[0].clamp(0.001, 8.0))
                }
                "spawn" => match args {
                    [post] => Action::Spawn(post.to_string()),
                    _ => return Err(err("spawn takes a post".into())),
                },
                "post" => match args {
                    [post, owner, charge] => {
                        let charge = charge
                            .parse::<f32>()
                            .ok()
                            .filter(|c| c.is_finite())
                            .ok_or_else(|| err(format!("bad charge {charge:?}")))?;
                        let owner = (!owner.eq_ignore_ascii_case("none")).then(|| owner.to_string());
                        Action::Post { post: post.to_string(), owner, charge: charge.clamp(0.0, 1.0) }
                    }
                    _ => return Err(err("post takes a post, an owner (team or none) and a charge".into())),
                },
                "difficulty" => match args {
                    [team, level] => Action::Difficulty { team: team.to_string(), level: level.parse().map_err(err)? },
                    _ => return Err(err("difficulty takes a team and a level".into())),
                },
                "bots" => Action::Bots(onoff()?),
                "follow" => match args {
                    [who] if who.eq_ignore_ascii_case("none") => Action::Follow(None),
                    [who] => Action::Follow(Some(who.to_string())),
                    _ => return Err(err("follow takes a soldier, me or none".into())),
                },
                "select" => match args {
                    [who] => Action::Select(who.to_string()),
                    _ => return Err(err("select takes a soldier".into())),
                },
                "aidebug" => Action::AiDebug(onoff()?),
                "aim" => match args {
                    [who] if who.eq_ignore_ascii_case("off") => Action::Aim(None),
                    [who] => Action::Aim(Some(who.to_string())),
                    _ => return Err(err("aim takes a soldier, nearest or off".into())),
                },
                "kill" => {
                    let head = args.get(2).is_some_and(|w| w.eq_ignore_ascii_case("head"));
                    match args {
                        [killer, victim] | [killer, victim, _] if args.len() == 2 || head => Action::Kill {
                            killer: (!killer.eq_ignore_ascii_case("none")).then(|| killer.to_string()),
                            victim: victim.to_string(),
                            head,
                        },
                        _ => return Err(err("kill takes a killer (or none), a victim and optionally head".into())),
                    }
                }
                "end" => match args {
                    [winner, reason] => {
                        let reason = match reason.to_ascii_lowercase().as_str() {
                            "tickets" => EndReason::Tickets,
                            "posts" => EndReason::Posts,
                            "timelimit" | "time" => EndReason::TimeLimit,
                            _ => return Err(err(format!("bad reason {reason:?} (tickets, posts, timelimit)"))),
                        };
                        let winner = (!winner.eq_ignore_ascii_case("none")).then(|| winner.to_string());
                        Action::End { winner, reason }
                    }
                    _ => return Err(err("end takes a winner (team or none) and a reason".into())),
                },
                "quit" => Action::Quit,
                other => return Err(err(format!("unknown action {other:?}"))),
            };
            steps.push(Step { time, line, action });
        }
        steps.sort_by(|a, b| a.time.total_cmp(&b.time));
        Ok(Script { steps })
    }

    /// When the last action runs.
    pub fn end_time(&self) -> f32 {
        self.steps.last().map_or(0.0, |s| s.time)
    }
}

/// A turn in progress.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Turn {
    /// Degrees per second.
    rate: Vec2,
    left: f32,
}

/// Plays a script against a clock.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScriptRunner {
    script: Script,
    next: usize,
    turns: Vec<Turn>,
}

impl ScriptRunner {
    pub fn new(script: Script) -> ScriptRunner {
        ScriptRunner { script, next: 0, turns: Vec::new() }
    }

    /// The actions due by `now` (simulation seconds) that were not
    /// returned before. Timed turns are kept and played by
    /// [`ScriptRunner::turn`]; instant ones are returned as `Look`.
    pub fn due(&mut self, now: f32) -> Vec<Action> {
        let mut out = Vec::new();
        while let Some(step) = self.script.steps.get(self.next) {
            if step.time > now + 1e-6 {
                break;
            }
            self.next += 1;
            match step.action {
                Action::Look { delta, over } if over > 0.0 => self.turns.push(Turn { rate: delta / over, left: over }),
                ref a => out.push(a.clone()),
            }
        }
        out
    }

    /// Degrees to turn during the next `dt` seconds.
    pub fn turn(&mut self, dt: f32) -> Vec2 {
        let mut total = Vec2::ZERO;
        for t in &mut self.turns {
            let used = dt.min(t.left);
            total += t.rate * used;
            t.left -= used;
        }
        self.turns.retain(|t| t.left > 1e-7);
        total
    }

    /// The file line of the last action returned (0 before any).
    pub fn last_line(&self) -> usize {
        self.next.checked_sub(1).and_then(|i| self.script.steps.get(i)).map_or(0, |s| s.line)
    }

    /// Every action has run and no turn is left.
    pub fn finished(&self) -> bool {
        self.next >= self.script.steps.len() && self.turns.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "
        # a comment
        0.0 tp 0 0 20 0 0
        0.5 move 1 0     # forward
        1.0 look 10 -2 0.5
        0.5 fire on
        2.0 shot out/a.png
        2.0 press reload
        3 quit
    ";

    #[test]
    fn parses_in_time_order() {
        let s = Script::parse(TEXT).unwrap();
        let kinds: Vec<usize> = s.steps.iter().map(|s| s.line).collect();
        assert_eq!(kinds, vec![3, 4, 6, 5, 7, 8, 9]);
        assert_eq!(s.steps[0].action, Action::Teleport { feet: Vec3::new(0.0, 0.0, 20.0), yaw: 0.0, pitch: 0.0 });
        assert_eq!(s.steps[2].action, Action::Hold { button: Button::Fire, on: true });
        assert_eq!(s.end_time(), 3.0);
    }

    #[test]
    fn errors_name_the_line() {
        for (text, line) in [("0 fly", 1), ("\n0 move 1", 2), ("x quit", 1), ("0 fire maybe", 1), ("-1 quit", 1)] {
            match Script::parse(text) {
                Err(ScriptError::Syntax { line: l, .. }) => assert_eq!(l, line, "{text}"),
                other => panic!("{text}: {other:?}"),
            }
        }
    }

    #[test]
    fn match_actions_parse() {
        let s = Script::parse(
            "0 spawn cp1\n1 post cp3 all 0.25\n1 post 2 none 0\n2 difficulty imp elite\n3 bots off\n\
             4 follow ALL-03\n4 follow none\n5 kill IMP-01 ALL-02 head\n5 kill none ALL-02\n6 end imp tickets\n\
             6 select 3\n6 aidebug on",
        )
        .unwrap();
        let a: Vec<&Action> = s.steps.iter().map(|s| &s.action).collect();
        assert_eq!(a[0], &Action::Spawn("cp1".into()));
        assert_eq!(a[1], &Action::Post { post: "cp3".into(), owner: Some("all".into()), charge: 0.25 });
        assert_eq!(a[2], &Action::Post { post: "2".into(), owner: None, charge: 0.0 });
        assert_eq!(a[3], &Action::Difficulty { team: "imp".into(), level: Difficulty::Elite });
        assert_eq!(a[4], &Action::Bots(false));
        assert_eq!(a[5], &Action::Follow(Some("ALL-03".into())));
        assert_eq!(a[6], &Action::Follow(None));
        assert_eq!(a[7], &Action::Kill { killer: Some("IMP-01".into()), victim: "ALL-02".into(), head: true });
        assert_eq!(a[8], &Action::Kill { killer: None, victim: "ALL-02".into(), head: false });
        assert_eq!(a[9], &Action::End { winner: Some("imp".into()), reason: EndReason::Tickets });
        assert_eq!(a[10], &Action::Select("3".into()));
        assert_eq!(a[11], &Action::AiDebug(true));
        for bad in ["0 post cp1 imp", "0 difficulty imp expert", "0 end imp sometime", "0 kill a b c", "0 spawn"] {
            assert!(Script::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn runner_plays_actions_and_spreads_turns() {
        let mut r = ScriptRunner::new(Script::parse(TEXT).unwrap());
        assert_eq!(r.due(0.0).len(), 1);
        assert_eq!(r.due(0.5).len(), 2);
        assert!(r.due(0.9).is_empty());
        assert!(r.due(1.0).is_empty(), "the timed look becomes a turn");
        let mut turned = Vec2::ZERO;
        for _ in 0..60 {
            turned += r.turn(1.0 / 60.0);
        }
        assert!(turned.abs_diff_eq(Vec2::new(10.0, -2.0), 1e-4), "{turned}");
        assert_eq!(r.due(10.0).len(), 3);
        assert!(r.finished());
    }
}
