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
//! 1.3     press         jump            # one press: jump, crouch, reload, respawn
//! 2.0     shot          out/burst.png   # save a screenshot
//! 2.0     debug         on              # the tuning overlay
//! 2.0     god           on              # no lasting damage
//! 2.0     slowmo        0.05            # 1/20 of the normal time per frame
//! 4.0     quit
//! ```
//!
//! Lines run in time order (ties keep file order). The runner is pure:
//! the Bevy driver in [`crate::player`] feeds it the simulation clock.

use std::path::PathBuf;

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
    /// Respawn at the next spawn point.
    Respawn,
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
    /// 1/60 s (slow motion for screenshots of fast things).
    Slowmo(f32),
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
                    ["respawn"] => Action::Press(Press::Respawn),
                    _ => return Err(err("press takes jump, crouch, reload or respawn".into())),
                },
                "shot" => match args {
                    [path] => Action::Shot(PathBuf::from(path)),
                    _ => return Err(err("shot takes one path".into())),
                },
                "debug" => Action::Debug(onoff()?),
                "god" => Action::God(onoff()?),
                "slowmo" => {
                    let v = nums(1, 0)?;
                    Action::Slowmo(v[0].clamp(0.001, 1.0))
                }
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
