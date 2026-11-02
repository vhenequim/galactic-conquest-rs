//! A subset of Lua 5.0 patterns, enough for `string.find(mission, hint)` in
//! `battle_card: Enter` (bonus hints such as `^spa`, `con$`, `.*`).
//!
//! Supported, with the semantics of Lua 5.0's `lstrlib.c` (byte-wise, C locale):
//!
//! * anchors: `^` at the start of the pattern, `$` at its end (elsewhere
//!   they are literal characters);
//! * `.` (any byte), literal bytes, `%x` escapes of non-alphanumerics;
//! * classes `%a %c %d %l %p %s %u %w %x` and their upper-case complements;
//! * sets `[...]` and `[^...]` with ranges (`a-z`) and classes inside;
//! * quantifiers `*` (greedy), `+`, `-` (lazy) and `?` after a single item.
//!
//! Not supported (rejected by [`validate`]): captures `(` `)` and `%b`, `%f`,
//! back-references `%1`-`%9`.

use std::cell::Cell;
use std::ops::Range;

use thiserror::Error;

/// A pattern this matcher cannot run.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PatternError {
    #[error("malformed pattern: ends with '%'")]
    TrailingEscape,
    #[error("malformed pattern: missing ']'")]
    MissingBracket,
    #[error("unsupported pattern item {0:?} (captures, %b, %f and back-references are not implemented)")]
    Unsupported(String),
    /// The match recursed through more than 200 quantified items or took
    /// more than a million steps (bounds a hint from a rules file).
    #[error("pattern too complex for this subject")]
    TooComplex,
}

const ESC: u8 = b'%';
/// Nesting of quantified items (`*`, `+`, `-`, `?`) a match may recurse through.
const MAX_DEPTH: usize = 200;
/// Matching steps allowed per `find` (exponential backtracking guard).
const MAX_STEPS: u64 = 1_000_000;

/// `string.find(subject, pattern)` without captures: the byte range of the
/// first match, or `None`.
pub fn find(subject: &str, pattern: &str) -> Result<Option<Range<usize>>, PatternError> {
    validate(pattern)?;
    let m = Matcher { s: subject.as_bytes(), p: pattern.as_bytes(), steps: Cell::new(0) };
    let anchor = m.p.first() == Some(&b'^');
    let p0 = usize::from(anchor);
    let mut s1 = 0;
    loop {
        if let Some(end) = m.do_match(s1, p0, 0)? {
            return Ok(Some(s1..end));
        }
        s1 += 1;
        if anchor || s1 > m.s.len() {
            return Ok(None);
        }
    }
}

/// Whether `pattern` matches anywhere in `subject` (`string.find(...) ~= nil`).
pub fn is_match(subject: &str, pattern: &str) -> Result<bool, PatternError> {
    Ok(find(subject, pattern)?.is_some())
}

/// Checks that `pattern` is well formed and uses only the supported subset.
pub fn validate(pattern: &str) -> Result<(), PatternError> {
    let p = pattern.as_bytes();
    let mut i = usize::from(p.first() == Some(&b'^'));
    while i < p.len() {
        match p[i] {
            b'(' | b')' => return Err(PatternError::Unsupported((p[i] as char).to_string())),
            ESC => match p.get(i + 1) {
                None => return Err(PatternError::TrailingEscape),
                Some(c @ (b'b' | b'f' | b'1'..=b'9')) => {
                    return Err(PatternError::Unsupported(format!("%{}", *c as char)));
                }
                _ => {}
            },
            _ => {}
        }
        i = class_end(p, i)?;
        if matches!(p.get(i), Some(b'*' | b'+' | b'-' | b'?')) {
            i += 1;
        }
    }
    Ok(())
}

/// Index just past the single-character class that starts at `i`.
fn class_end(p: &[u8], mut i: usize) -> Result<usize, PatternError> {
    let c = p[i];
    i += 1;
    match c {
        ESC => {
            if i >= p.len() {
                return Err(PatternError::TrailingEscape);
            }
            Ok(i + 1)
        }
        b'[' => {
            if p.get(i) == Some(&b'^') {
                i += 1;
            }
            // Lua consumes the first character before looking for ']', so `[]]` is a set.
            loop {
                let Some(&c) = p.get(i) else { return Err(PatternError::MissingBracket) };
                i += 1;
                if c == ESC {
                    if i >= p.len() {
                        return Err(PatternError::MissingBracket);
                    }
                    i += 1;
                }
                match p.get(i) {
                    Some(b']') => return Ok(i + 1),
                    Some(_) => {}
                    None => return Err(PatternError::MissingBracket),
                }
            }
        }
        _ => Ok(i),
    }
}

fn match_class(c: u8, class: u8) -> bool {
    let res = match class.to_ascii_lowercase() {
        b'a' => c.is_ascii_alphabetic(),
        b'c' => c.is_ascii_control(),
        b'd' => c.is_ascii_digit(),
        b'l' => c.is_ascii_lowercase(),
        b'p' => c.is_ascii_punctuation(),
        b's' => c.is_ascii_whitespace() || c == 0x0b,
        b'u' => c.is_ascii_uppercase(),
        b'w' => c.is_ascii_alphanumeric(),
        b'x' => c.is_ascii_hexdigit(),
        _ => return class == c,
    };
    if class.is_ascii_uppercase() { !res } else { res }
}

/// `p[open]` is `[`, `p[close]` is the closing `]`.
fn match_bracket_class(c: u8, p: &[u8], open: usize, close: usize) -> bool {
    let mut sig = true;
    let mut i = open;
    if p[i + 1] == b'^' {
        sig = false;
        i += 1;
    }
    loop {
        i += 1;
        if i >= close {
            return !sig;
        }
        if p[i] == ESC {
            i += 1;
            if match_class(c, p[i]) {
                return sig;
            }
        } else if p.get(i + 1) == Some(&b'-') && i + 2 < close {
            i += 2;
            if p[i - 2] <= c && c <= p[i] {
                return sig;
            }
        } else if p[i] == c {
            return sig;
        }
    }
}

struct Matcher<'a> {
    s: &'a [u8],
    p: &'a [u8],
    steps: Cell<u64>,
}

impl Matcher<'_> {
    /// Does the single item `p[pi..ep]` match subject byte `si`?
    fn single_match(&self, si: usize, pi: usize, ep: usize) -> bool {
        let Some(&c) = self.s.get(si) else { return false };
        match self.p[pi] {
            b'.' => true,
            ESC => match_class(c, self.p[pi + 1]),
            b'[' => match_bracket_class(c, self.p, pi, ep - 1),
            lit => lit == c,
        }
    }

    /// Lua's `match`: the end of a match of `p[pi..]` starting at `s[si]`.
    fn do_match(&self, mut si: usize, mut pi: usize, depth: usize) -> Result<Option<usize>, PatternError> {
        if depth > MAX_DEPTH {
            return Err(PatternError::TooComplex);
        }
        let (s, p) = (self.s, self.p);
        loop {
            self.steps.set(self.steps.get() + 1);
            if self.steps.get() > MAX_STEPS {
                return Err(PatternError::TooComplex);
            }
            if pi >= p.len() {
                return Ok(Some(si));
            }
            if p[pi] == b'$' && pi + 1 == p.len() {
                return Ok((si == s.len()).then_some(si));
            }
            let ep = class_end(p, pi)?;
            let m = self.single_match(si, pi, ep);
            match p.get(ep) {
                Some(b'?') => {
                    if m && let Some(r) = self.do_match(si + 1, ep + 1, depth + 1)? {
                        return Ok(Some(r));
                    }
                    pi = ep + 1;
                }
                Some(b'*') => return self.max_expand(si, pi, ep, depth),
                Some(b'+') => return if m { self.max_expand(si + 1, pi, ep, depth) } else { Ok(None) },
                Some(b'-') => return self.min_expand(si, pi, ep, depth),
                _ => {
                    if !m {
                        return Ok(None);
                    }
                    // Lua's `goto init`: a plain item does not recurse.
                    si += 1;
                    pi = ep;
                }
            }
        }
    }

    fn max_expand(&self, si: usize, pi: usize, ep: usize, depth: usize) -> Result<Option<usize>, PatternError> {
        let mut i = 0;
        while self.single_match(si + i, pi, ep) {
            i += 1;
        }
        loop {
            if let Some(r) = self.do_match(si + i, ep + 1, depth + 1)? {
                return Ok(Some(r));
            }
            if i == 0 {
                return Ok(None);
            }
            i -= 1;
        }
    }

    fn min_expand(&self, mut si: usize, pi: usize, ep: usize, depth: usize) -> Result<Option<usize>, PatternError> {
        loop {
            if let Some(r) = self.do_match(si, ep + 1, depth + 1)? {
                return Ok(Some(r));
            }
            if self.single_match(si, pi, ep) {
                si += 1;
            } else {
                return Ok(None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(s: &str, p: &str) -> Option<Range<usize>> {
        find(s, p).unwrap()
    }

    #[test]
    fn anchors() {
        assert_eq!(f("spa3c_ass", "^spa"), Some(0..3));
        assert_eq!(f("tat2c_con", "^spa"), None);
        assert_eq!(f("tat2c_con", "con$"), Some(6..9));
        assert_eq!(f("tat2c_con_x", "con$"), None);
        assert_eq!(f("abc", "^abc$"), Some(0..3));
        assert_eq!(f("xabc", "^abc"), None);
        // ^ and $ are literals away from the ends.
        assert_eq!(f("a^b", "a^b"), Some(0..3));
        assert_eq!(f("a$b", "a$b"), Some(0..3));
        // Empty subject.
        assert_eq!(f("", "^$"), Some(0..0));
        assert_eq!(f("", ".*"), Some(0..0));
    }

    #[test]
    fn unanchored_search_scans_forward() {
        assert_eq!(f("kas2c_con", "2c"), Some(3..5));
        assert_eq!(f("hello", "l+"), Some(2..4));
        assert_eq!(f("hello", "z"), None);
    }

    #[test]
    fn quantifiers() {
        assert_eq!(f("aaab", "a*"), Some(0..3));
        assert_eq!(f("baaa", "a*"), Some(0..0));
        assert_eq!(f("aaab", "a+b"), Some(0..4));
        assert_eq!(f("b", "a+b"), None);
        assert_eq!(f("aaab", "a-b"), Some(0..4));
        assert_eq!(f("<x><y>", "<.->"), Some(0..3));
        assert_eq!(f("<x><y>", "<.*>"), Some(0..6));
        assert_eq!(f("color", "colou?r"), Some(0..5));
        assert_eq!(f("colour", "colou?r"), Some(0..6));
        assert_eq!(f("anything", ".*"), Some(0..8));
    }

    #[test]
    fn classes() {
        assert_eq!(f("abc123", "%d+"), Some(3..6));
        assert_eq!(f("abc123", "%a+"), Some(0..3));
        assert_eq!(f("ABCdef", "%l+"), Some(3..6));
        assert_eq!(f("abcDEF", "%u+"), Some(3..6));
        assert_eq!(f("ab cd", "%s"), Some(2..3));
        assert_eq!(f("a_b", "%w%p%w"), Some(0..3));
        assert_eq!(f("abc123", "%D+"), Some(0..3));
        assert_eq!(f("ff0x", "%x+"), Some(0..3));
        assert_eq!(f("a.b", "%."), Some(1..2));
        assert_eq!(f("100%", "%%"), Some(3..4));
    }

    #[test]
    fn sets() {
        assert_eq!(f("tat2c_con", "[0-9]"), Some(3..4));
        assert_eq!(f("tat2c_con", "[^a-z]"), Some(3..4));
        assert_eq!(f("x-y", "[%-]"), Some(1..2));
        assert_eq!(f("a]b", "[]]"), Some(1..2));
        assert_eq!(f("abc", "[%d]"), None);
        assert_eq!(f("abc9", "[%d]"), Some(3..4));
        assert_eq!(f("cab", "^[abc]+$"), Some(0..3));
        assert_eq!(f("a-", "[a-]+"), Some(0..2));
    }

    #[test]
    fn bonus_hints_from_the_game() {
        // docs/gc-rules.md section 4: ground missions end in `_con`, space missions start with `spa`.
        assert!(is_match("geo1c_con", "^geo").unwrap());
        assert!(is_match("geo1c_con", "con$").unwrap());
        assert!(!is_match("geo1c_con", "ctf$").unwrap());
        assert!(is_match("spa9g_ass", "^spa").unwrap());
        assert!(!is_match("spa9g_ass", "con$").unwrap());
        assert!(is_match("spa9g_ass", ".*").unwrap());
    }

    #[test]
    fn malformed_and_unsupported() {
        assert_eq!(find("a", "abc%"), Err(PatternError::TrailingEscape));
        assert_eq!(find("a", "[abc"), Err(PatternError::MissingBracket));
        assert_eq!(find("a", "[a%"), Err(PatternError::MissingBracket));
        assert!(matches!(find("a", "(a)"), Err(PatternError::Unsupported(_))));
        assert!(matches!(find("a", "%b()"), Err(PatternError::Unsupported(_))));
        assert!(validate("^spa").is_ok());
        assert!(validate("[%a_]-x?$").is_ok());
    }

    #[test]
    fn long_subjects_do_not_overflow() {
        let s = "a".repeat(5000);
        assert_eq!(find(&s, "a*").unwrap(), Some(0..5000));
        assert_eq!(find(&s, "b"), Ok(None));
        assert_eq!(find(&s, "^aa*b"), Ok(None));
        // A literal walk does not recurse (Lua's `goto init`), so any length matches.
        let p = "a".repeat(MAX_DEPTH + 10);
        assert_eq!(find(&s, &p), Ok(Some(0..MAX_DEPTH + 10)));
        let p = ".".repeat(4999) + "a$";
        assert_eq!(find(&s, &p), Ok(Some(0..5000)));
        // Nested quantifiers deeper than the limit report TooComplex instead of crashing.
        let p = "a?".repeat(MAX_DEPTH + 10);
        assert_eq!(find(&s, &p), Err(PatternError::TooComplex));
    }

    #[test]
    fn long_literal_patterns_fit_a_small_stack() {
        // The Windows main thread has 1 MiB of stack; gc runs the engine there.
        let h = std::thread::Builder::new()
            .stack_size(1 << 20)
            .spawn(|| {
                let s = "a".repeat(1999);
                (find(&s, &".".repeat(1999)), find(&s, &"a?".repeat(MAX_DEPTH)))
            })
            .unwrap();
        let (dots, optional) = h.join().expect("no stack overflow");
        assert_eq!(dots, Ok(Some(0..1999)));
        assert_eq!(optional, Ok(Some(0..MAX_DEPTH)));
    }

    #[test]
    fn backtracking_is_bounded() {
        // `.-.-...X` against a mission name backtracks exponentially without a step limit.
        let t = std::time::Instant::now();
        let p = ".-".repeat(14) + "X";
        assert_eq!(find("tat2c_con_abcdefgh", &p), Err(PatternError::TooComplex));
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
        // An ordinary hint still matches.
        assert_eq!(find("tat2c_con_abcdefgh", ".-.-c_.-$"), Ok(Some(0..18)));
    }
}
