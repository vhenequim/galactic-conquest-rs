//! Lua 5.0 pattern matching (`string.find`), ported from `lstrlib.c`.
//!
//! Supported: `.`, `%a %c %d %l %p %s %u %w %x %z` and their upper-case
//! complements, `%` escapes, sets `[...]` with ranges and `^`, the
//! quantifiers `* + - ?`, anchors `^` and `$`, captures `(...)` and `()`,
//! back-references `%1`-`%9`, `%bxy` and `%f[set]`. As in C Lua, a NUL byte
//! in the pattern ends it. Character classes use the ASCII ("C" locale)
//! definitions.

use std::fmt;

/// Errors from a malformed pattern or a runaway match.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct PatternError(pub String);

/// A capture produced by a match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Capture {
    /// Bytes of a `(...)` capture.
    Str(Vec<u8>),
    /// A `()` position capture (1-based).
    Position(usize),
}

impl fmt::Display for Capture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Capture::Str(s) => f.write_str(&String::from_utf8_lossy(s)),
            Capture::Position(p) => write!(f, "{p}"),
        }
    }
}

/// A successful `find`: 1-based inclusive start and end, plus captures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub start: usize,
    pub end: usize,
    pub captures: Vec<Capture>,
}

const SPECIALS: &[u8] = b"^$*+?.([%-";
const MAX_CAPTURES: usize = 32;
const MAX_DEPTH: usize = 200;
/// Matching steps allowed per `find` call (guards against exponential
/// backtracking on hostile patterns).
const MAX_STEPS: u64 = 10_000_000;
const CAP_UNFINISHED: isize = -1;
const CAP_POSITION: isize = -2;

/// `string.find(s, pattern, init, plain)`: `init` is 1-based and may be
/// negative (counted from the end), as in Lua.
pub fn find(s: &[u8], pattern: &[u8], init: i64, plain: bool) -> Result<Option<Found>, PatternError> {
    let len = s.len() as i64;
    let mut init = if init < 0 { len + init + 1 } else { init } - 1;
    init = init.clamp(0, len);
    let init = init as usize;
    // The C code sees the pattern as a C string.
    let pattern = pattern.split(|&b| b == 0).next().unwrap_or(&[]);
    if plain || !pattern.iter().any(|b| SPECIALS.contains(b)) {
        if pattern.is_empty() {
            return Ok(Some(Found { start: init + 1, end: init, captures: vec![] }));
        }
        let hay = &s[init..];
        return Ok(hay.windows(pattern.len()).position(|w| w == pattern).map(|p| Found {
            start: init + p + 1,
            end: init + p + pattern.len(),
            captures: vec![],
        }));
    }
    let (anchor, p) = match pattern.first() {
        Some(b'^') => (true, &pattern[1..]),
        _ => (false, pattern),
    };
    let mut ms = MatchState { src: s, pat: p, level: 0, capture: [(0, 0); MAX_CAPTURES], depth: 0, steps: 0 };
    let mut s1 = init;
    loop {
        ms.level = 0;
        if let Some(e) = ms.do_match(s1, 0)? {
            let captures = ms.captures()?;
            return Ok(Some(Found { start: s1 + 1, end: e, captures }));
        }
        s1 += 1;
        if anchor || s1 > s.len() {
            return Ok(None);
        }
    }
}

struct MatchState<'a> {
    src: &'a [u8],
    pat: &'a [u8],
    level: usize,
    /// `(start, len)`; `len` may be `CAP_UNFINISHED` or `CAP_POSITION`.
    capture: [(usize, isize); MAX_CAPTURES],
    depth: usize,
    steps: u64,
}

fn err<T>(msg: &str) -> Result<T, PatternError> {
    Err(PatternError(msg.to_owned()))
}

fn match_class(c: u8, cl: u8) -> bool {
    let res = match cl.to_ascii_lowercase() {
        b'a' => c.is_ascii_alphabetic(),
        b'c' => c.is_ascii_control(),
        b'd' => c.is_ascii_digit(),
        b'l' => c.is_ascii_lowercase(),
        b'p' => c.is_ascii_punctuation(),
        b's' => matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c),
        b'u' => c.is_ascii_uppercase(),
        b'w' => c.is_ascii_alphanumeric(),
        b'x' => c.is_ascii_hexdigit(),
        b'z' => c == 0,
        _ => return cl == c,
    };
    if cl.is_ascii_lowercase() { res } else { !res }
}

impl MatchState<'_> {
    /// Pattern byte at `i`, `0` past the end (the C terminator).
    fn p(&self, i: usize) -> u8 {
        self.pat.get(i).copied().unwrap_or(0)
    }

    fn class_end(&self, mut p: usize) -> Result<usize, PatternError> {
        let c = self.p(p);
        p += 1;
        match c {
            b'%' => {
                if self.p(p) == 0 {
                    return err("malformed pattern (ends with `%')");
                }
                Ok(p + 1)
            }
            b'[' => {
                if self.p(p) == b'^' {
                    p += 1;
                }
                loop {
                    if self.p(p) == 0 {
                        return err("malformed pattern (missing `]')");
                    }
                    let c = self.p(p);
                    p += 1;
                    if c == b'%' && self.p(p) != 0 {
                        p += 1;
                    }
                    if self.p(p) == b']' {
                        break;
                    }
                }
                Ok(p + 1)
            }
            _ => Ok(p),
        }
    }

    /// `p` points at `[`, `ec` at the closing `]`.
    fn match_bracket_class(&self, c: u8, mut p: usize, ec: usize) -> bool {
        let mut sig = true;
        if self.p(p + 1) == b'^' {
            sig = false;
            p += 1;
        }
        loop {
            p += 1;
            if p >= ec {
                break;
            }
            if self.p(p) == b'%' {
                p += 1;
                if match_class(c, self.p(p)) {
                    return sig;
                }
            } else if self.p(p + 1) == b'-' && p + 2 < ec {
                p += 2;
                if self.p(p - 2) <= c && c <= self.p(p) {
                    return sig;
                }
            } else if self.p(p) == c {
                return sig;
            }
        }
        !sig
    }

    fn single_match(&self, c: u8, p: usize, ep: usize) -> bool {
        match self.p(p) {
            b'.' => true,
            b'%' => match_class(c, self.p(p + 1)),
            b'[' => self.match_bracket_class(c, p, ep - 1),
            pc => pc == c,
        }
    }

    fn step(&mut self) -> Result<(), PatternError> {
        self.steps += 1;
        if self.steps > MAX_STEPS { err("pattern too complex") } else { Ok(()) }
    }

    fn do_match(&mut self, s: usize, p: usize) -> Result<Option<usize>, PatternError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.depth -= 1;
            return err("pattern too complex (recursion)");
        }
        let r = self.match_inner(s, p);
        self.depth -= 1;
        r
    }

    fn match_inner(&mut self, mut s: usize, mut p: usize) -> Result<Option<usize>, PatternError> {
        loop {
            self.step()?;
            match self.p(p) {
                b'(' => {
                    return if self.p(p + 1) == b')' {
                        self.start_capture(s, p + 2, CAP_POSITION)
                    } else {
                        self.start_capture(s, p + 1, CAP_UNFINISHED)
                    };
                }
                b')' => return self.end_capture(s, p + 1),
                0 => return Ok(Some(s)),
                b'$' if self.p(p + 1) == 0 => return Ok((s == self.src.len()).then_some(s)),
                b'%' if self.p(p + 1) == b'b' => {
                    match self.match_balance(s, p + 2)? {
                        Some(e) => s = e,
                        None => return Ok(None),
                    }
                    p += 4;
                    continue;
                }
                b'%' if self.p(p + 1) == b'f' => {
                    p += 2;
                    if self.p(p) != b'[' {
                        return err("missing `[' after `%f' in pattern");
                    }
                    let ep = self.class_end(p)?;
                    let prev = if s == 0 { 0 } else { self.src[s - 1] };
                    let cur = self.src.get(s).copied().unwrap_or(0);
                    if self.match_bracket_class(prev, p, ep - 1) || !self.match_bracket_class(cur, p, ep - 1) {
                        return Ok(None);
                    }
                    p = ep;
                    continue;
                }
                b'%' if self.p(p + 1).is_ascii_digit() => {
                    match self.match_capture(s, self.p(p + 1))? {
                        Some(e) => s = e,
                        None => return Ok(None),
                    }
                    p += 2;
                    continue;
                }
                _ => {}
            }
            // A single-character class, possibly quantified.
            let ep = self.class_end(p)?;
            let m = s < self.src.len() && self.single_match(self.src[s], p, ep);
            match self.p(ep) {
                b'?' => {
                    if m && let Some(r) = self.do_match(s + 1, ep + 1)? {
                        return Ok(Some(r));
                    }
                    p = ep + 1;
                }
                b'*' => return self.max_expand(s, p, ep),
                b'+' => return if m { self.max_expand(s + 1, p, ep) } else { Ok(None) },
                b'-' => return self.min_expand(s, p, ep),
                _ => {
                    if !m {
                        return Ok(None);
                    }
                    s += 1;
                    p = ep;
                }
            }
        }
    }

    fn max_expand(&mut self, s: usize, p: usize, ep: usize) -> Result<Option<usize>, PatternError> {
        let mut i = 0;
        while s + i < self.src.len() && self.single_match(self.src[s + i], p, ep) {
            i += 1;
        }
        loop {
            if let Some(r) = self.do_match(s + i, ep + 1)? {
                return Ok(Some(r));
            }
            if i == 0 {
                return Ok(None);
            }
            i -= 1;
        }
    }

    fn min_expand(&mut self, mut s: usize, p: usize, ep: usize) -> Result<Option<usize>, PatternError> {
        loop {
            if let Some(r) = self.do_match(s, ep + 1)? {
                return Ok(Some(r));
            }
            if s < self.src.len() && self.single_match(self.src[s], p, ep) {
                s += 1;
            } else {
                return Ok(None);
            }
        }
    }

    fn start_capture(&mut self, s: usize, p: usize, what: isize) -> Result<Option<usize>, PatternError> {
        if self.level >= MAX_CAPTURES {
            return err("too many captures");
        }
        self.capture[self.level] = (s, what);
        self.level += 1;
        let r = self.do_match(s, p)?;
        if r.is_none() {
            self.level -= 1;
        }
        Ok(r)
    }

    fn end_capture(&mut self, s: usize, p: usize) -> Result<Option<usize>, PatternError> {
        let Some(l) = (0..self.level).rev().find(|&l| self.capture[l].1 == CAP_UNFINISHED) else {
            return err("invalid pattern capture");
        };
        self.capture[l].1 = (s - self.capture[l].0) as isize;
        let r = self.do_match(s, p)?;
        if r.is_none() {
            self.capture[l].1 = CAP_UNFINISHED;
        }
        Ok(r)
    }

    fn match_capture(&self, s: usize, l: u8) -> Result<Option<usize>, PatternError> {
        let l = l.wrapping_sub(b'1') as usize;
        if l >= self.level || self.capture[l].1 == CAP_UNFINISHED {
            return err("invalid capture index");
        }
        let (start, len) = self.capture[l];
        let len = len.max(0) as usize;
        let cap = &self.src[start..start + len];
        Ok((self.src.len() - s >= len && &self.src[s..s + len] == cap).then_some(s + len))
    }

    fn match_balance(&self, s: usize, p: usize) -> Result<Option<usize>, PatternError> {
        if self.p(p) == 0 || self.p(p + 1) == 0 {
            return err("unbalanced pattern");
        }
        if self.src.get(s) != Some(&self.p(p)) {
            return Ok(None);
        }
        let (b, e) = (self.p(p), self.p(p + 1));
        let mut cont = 1;
        let mut i = s + 1;
        while i < self.src.len() {
            let c = self.src[i];
            if c == e {
                cont -= 1;
                if cont == 0 {
                    return Ok(Some(i + 1));
                }
            } else if c == b {
                cont += 1;
            }
            i += 1;
        }
        Ok(None)
    }

    fn captures(&self) -> Result<Vec<Capture>, PatternError> {
        (0..self.level)
            .map(|l| match self.capture[l] {
                (start, CAP_POSITION) => Ok(Capture::Position(start + 1)),
                (_, CAP_UNFINISHED) => err("unfinished capture"),
                (start, len) => Ok(Capture::Str(self.src[start..start + len as usize].to_vec())),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(s: &str, p: &str) -> Option<(usize, usize)> {
        find(s.as_bytes(), p.as_bytes(), 1, false).unwrap().map(|f| (f.start, f.end))
    }

    #[test]
    fn hint_patterns() {
        assert_eq!(span("tat2c_con", "con$"), Some((7, 9)));
        assert_eq!(span("tat2c_con", "ctf$"), None);
        assert_eq!(span("spa3c_ass", "^spa"), Some((1, 3)));
        assert_eq!(span("tat2c_con", "^spa"), None);
        assert_eq!(span("anything", ".*"), Some((1, 8)));
        assert_eq!(span("", ".*"), Some((1, 0)));
    }

    #[test]
    fn classes_sets_quantifiers() {
        assert_eq!(span("abc123def", "%d+"), Some((4, 6)));
        assert_eq!(span("abc123def", "[%a]+$"), Some((7, 9)));
        assert_eq!(span("key = value", "%s*=%s*"), Some((4, 6)));
        assert_eq!(span("aaab", "a-b"), Some((1, 4)));
        assert_eq!(span("color colour", "colou?r"), Some((1, 5)));
        assert_eq!(span("x [a[b]c] y", "%b[]"), Some((3, 9)));
        assert_eq!(span("THE (quick) fox", "%f[%a]%a+"), Some((1, 3)));
        assert_eq!(span("a.b", "."), Some((1, 1)));
        assert_eq!(span("a.b", "%."), Some((2, 2)));
        assert_eq!(span("x-y", "[a-z]-[a-z]"), Some((1, 1)));
    }

    #[test]
    fn captures_and_plain() {
        let f = find(b"hello world", b"(o)(%s*)()w", 1, false).unwrap().unwrap();
        assert_eq!(f.captures, vec![Capture::Str(b"o".to_vec()), Capture::Str(b" ".to_vec()), Capture::Position(7)]);
        let f = find(b"abab", b"(ab)%1", 1, false).unwrap().unwrap();
        assert_eq!((f.start, f.end), (1, 4));
        assert_eq!(find(b"a.b.c", b".", 3, true).unwrap().unwrap().start, 4);
        assert_eq!(find(b"abc", b"c", -1, false).unwrap().unwrap().start, 3);
        assert!(find(b"abc", b"[a", 1, false).is_err());
        assert!(find(b"abc", b"%", 1, false).is_err());
        assert!(find(b"abc", b"(a", 1, false).is_err());
    }

    #[test]
    fn hostile_pattern_is_bounded() {
        let s = "a".repeat(40);
        let p = "a*".repeat(30) + "b";
        assert!(find(s.as_bytes(), p.as_bytes(), 1, false).is_err());
    }
}
