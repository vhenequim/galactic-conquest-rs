//! Output with optional ANSI colours.
//!
//! Colour is decided once at start-up ([`use_color`]); with it off every
//! helper returns the text unchanged, so scripted runs and tests see plain
//! text.

use std::io::{self, IsTerminal, Write};

use anstyle::{AnsiColor, Style};
use gc_core::Team;

/// Whether to colour stdout: off with `--no-color`, `NO_COLOR` or
/// `CLICOLOR=0`, or when stdout is not a terminal (unless `CLICOLOR_FORCE`).
/// On Windows it also turns on the console's ANSI processing.
pub fn use_color(no_color_flag: bool) -> bool {
    if no_color_flag || anstyle_query::no_color() {
        return false;
    }
    let forced = anstyle_query::clicolor_force();
    if !forced && (!io::stdout().is_terminal() || anstyle_query::clicolor() == Some(false)) {
        return false;
    }
    // A console that cannot take ANSI codes gets plain text, unless forced.
    let console_ok = anstyle_query::windows::enable_ansi_colors() != Some(false);
    console_ok || forced
}

/// Styles text when colour is on.
#[derive(Debug, Clone, Copy)]
pub struct Paint {
    color: bool,
}

impl Paint {
    pub fn new(color: bool) -> Self {
        Paint { color }
    }

    fn apply(self, text: &str, style: Style) -> String {
        if self.color { format!("{style}{text}{style:#}") } else { text.to_string() }
    }

    pub fn bold(self, text: &str) -> String {
        self.apply(text, Style::new().bold())
    }

    pub fn dim(self, text: &str) -> String {
        self.apply(text, Style::new().dimmed())
    }

    pub fn error(self, text: &str) -> String {
        self.apply(text, Style::new().bold().fg_color(Some(AnsiColor::BrightRed.into())))
    }

    pub fn hint(self, text: &str) -> String {
        self.apply(text, Style::new().fg_color(Some(AnsiColor::Yellow.into())))
    }

    pub fn good(self, text: &str) -> String {
        self.apply(text, Style::new().bold().fg_color(Some(AnsiColor::BrightGreen.into())))
    }

    /// Team 1 in cyan, team 2 in magenta.
    pub fn team(self, text: &str, team: Team) -> String {
        let color = match team {
            Team::One => AnsiColor::BrightCyan,
            Team::Two => AnsiColor::BrightMagenta,
        };
        self.apply(text, Style::new().fg_color(Some(color.into())))
    }
}

/// Buffered output: lines, plus prompts that are flushed at once.
pub struct Out {
    w: Box<dyn Write>,
    pub paint: Paint,
}

impl Out {
    pub fn new(w: Box<dyn Write>, color: bool) -> Self {
        Out { w, paint: Paint::new(color) }
    }

    pub fn line(&mut self, text: &str) -> io::Result<()> {
        writeln!(self.w, "{text}")
    }

    /// Writes `text` without a newline and flushes (prompts).
    pub fn prompt(&mut self, text: &str) -> io::Result<()> {
        write!(self.w, "{text}")?;
        self.w.flush()
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.w.flush()
    }
}

/// Joins `items` (plain text, painted text) after `prefix`, wrapping at
/// `width` columns of plain text; continuation lines are indented to the
/// prefix.
pub fn wrap(prefix: &str, items: &[(String, String)], sep: &str, width: usize) -> Vec<String> {
    let indent = " ".repeat(prefix.len());
    let mut lines = Vec::new();
    let mut cur = prefix.to_string();
    let mut cur_len = prefix.len();
    let mut first = true;
    for (plain, painted) in items {
        if !first && cur_len + sep.trim_end().len() + 1 + plain.len() > width {
            cur.push_str(sep.trim_end());
            lines.push(std::mem::replace(&mut cur, indent.clone()));
            cur_len = indent.len();
            first = true;
        }
        if !first {
            cur.push_str(sep);
            cur_len += sep.len();
        }
        cur.push_str(painted);
        cur_len += plain.len();
        first = false;
    }
    lines.push(cur);
    lines
}

/// Pads `plain` to `width` columns, then paints it with `f`, so ANSI codes do
/// not break table alignment.
pub fn pad(plain: &str, width: usize, f: impl Fn(&str) -> String) -> String {
    let padding = width.saturating_sub(plain.len());
    format!("{}{}", f(plain), " ".repeat(padding))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(v: &[&str]) -> Vec<(String, String)> {
        v.iter().map(|s| (s.to_string(), s.to_string())).collect()
    }

    #[test]
    fn wrap_breaks_at_width() {
        let lines = wrap("Ab: ", &items(&["one", "two", "three"]), ", ", 14);
        assert_eq!(lines, vec!["Ab: one, two,", "    three"]);
        assert_eq!(wrap("X: ", &[], ", ", 10), vec!["X: "]);
    }

    #[test]
    fn pad_counts_plain_width() {
        let p = Paint::new(true);
        let s = pad("rep", 5, |t| p.team(t, Team::One));
        assert!(s.ends_with("  "));
        assert!(s.contains("\u{1b}["));
        assert_eq!(pad("rep", 5, |t| Paint::new(false).bold(t)), "rep  ");
    }
}
