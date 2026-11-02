//! Readable disassembly of Lua 5.0 functions.
//!
//! Each function gets a header (recovered name, path, line, parameters,
//! upvalues, stack size), its constants, locals and upvalue names, then one
//! instruction per line with operands resolved and a short comment such as
//! `R0 := ifs_freeform_main`. A light register tracker names call targets
//! within straight-line code so `CALL` lines show what is being called.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use super::extract::{ProtoPath, is_ident, local_name, path_str, proto_label};
use super::lua50::{Constant, FIELDS_PER_FLUSH, Function, Instr, MAXSTACK, OpCode, is_k};

/// Disassemble `main` and every nested function. `names` labels prototypes
/// (see [`super::extract::extract`]); missing entries fall back to paths.
pub fn disassemble(main: &Function, names: &BTreeMap<ProtoPath, String>) -> String {
    let mut out = String::new();
    let mut path = Vec::new();
    function(main, &mut path, names, &mut out);
    out
}

fn function(f: &Function, path: &mut ProtoPath, names: &BTreeMap<ProtoPath, String>, out: &mut String) {
    let _ = writeln!(
        out,
        "; function {} [{}]  line {}  params {}{}  upvalues {}  maxstack {}  ({} instructions, {} constants, {} functions)",
        proto_label(path, names),
        path_str(path),
        f.line_defined,
        f.num_params,
        if f.is_vararg != 0 { " +vararg" } else { "" },
        f.nups,
        f.max_stack,
        f.code.len(),
        f.constants.len(),
        f.protos.len(),
    );
    if let Some(src) = &f.source {
        let _ = writeln!(out, ";   source {src:?}");
    }
    if !f.constants.is_empty() {
        let _ = writeln!(out, "; constants");
        for (n, k) in f.constants.iter().enumerate() {
            let _ = writeln!(out, ";   K{n:<4} {k}");
        }
    }
    if !f.locvars.is_empty() {
        let _ = writeln!(out, "; locals");
        for (n, l) in f.locvars.iter().enumerate() {
            let _ = writeln!(out, ";   L{n:<4} {:<20} pc {}..{}", l.name, l.start_pc, l.end_pc);
        }
    }
    if !f.upvalue_names.is_empty() {
        let _ = writeln!(out, "; upvalues");
        for (n, u) in f.upvalue_names.iter().enumerate() {
            let _ = writeln!(out, ";   U{n:<4} {u}");
        }
    }
    if !f.protos.is_empty() {
        let _ = writeln!(out, "; functions");
        for n in 0..f.protos.len() {
            path.push(n);
            let _ = writeln!(out, ";   F{n:<4} {}", proto_label(path, names));
            path.pop();
        }
    }

    let targets = jump_targets(f);
    let mut known: HashMap<u32, String> = HashMap::new();
    let mut pc = 0;
    while pc < f.code.len() {
        if targets.contains_key(&pc) {
            known.clear();
        }
        let word = f.code[pc];
        let line = f.line_info.get(pc).map(|l| format!("{l:>5}")).unwrap_or_else(|| "    -".into());
        let mark = if targets.contains_key(&pc) { ">" } else { " " };
        let Some(i) = Instr::decode(word) else {
            let _ = writeln!(out, "{mark}[{:>4}] {line}  ??? {word:#010x}", pc + 1);
            pc += 1;
            continue;
        };
        let ops = match i.op.mode() {
            super::lua50::Mode::ABC => format!("{} {} {}", i.a, i.b, i.c),
            super::lua50::Mode::ABx => format!("{} {}", i.a, i.bx()),
            super::lua50::Mode::AsBx => format!("{} {}", i.a, i.sbx()),
        };
        let cx = Ctx { f, pc, path, names };
        let comment = cx.comment(i, &mut known);
        let _ = writeln!(out, "{mark}[{:>4}] {line}  {:<10} {:<14} ; {comment}", pc + 1, i.op.name(), ops);
        pc += 1;
        if i.op == OpCode::Closure
            && let Some(p) = f.protos.get(i.bx() as usize)
        {
            for k in 0..usize::from(p.nups) {
                let Some(pi) = f.code.get(pc).and_then(|&w| Instr::decode(w)) else { break };
                let src = if pi.op == OpCode::Move { cx.reg(pi.b) } else { cx.upval(pi.b) };
                let _ = writeln!(
                    out,
                    " [{:>4}]        {:<10} {:<14} ; upvalue {k} = {src}",
                    pc + 1,
                    pi.op.name(),
                    format!("0 {}", pi.b)
                );
                pc += 1;
            }
        }
    }
    out.push('\n');

    for n in 0..f.protos.len() {
        path.push(n);
        function(&f.protos[n], path, names, out);
        path.pop();
    }
}

/// Jump target pcs (0-based), each with how many jumps land there.
fn jump_targets(f: &Function) -> HashMap<usize, usize> {
    let mut t = HashMap::new();
    for (pc, &w) in f.code.iter().enumerate() {
        if let Some(i) = Instr::decode(w)
            && matches!(i.op, OpCode::Jmp | OpCode::ForLoop | OpCode::TForPrep)
        {
            let dest = pc as i64 + 1 + i64::from(i.sbx());
            if dest >= 0 {
                *t.entry(dest as usize).or_insert(0) += 1;
            }
        }
    }
    t
}

struct Ctx<'a> {
    f: &'a Function,
    pc: usize,
    path: &'a [usize],
    names: &'a BTreeMap<ProtoPath, String>,
}

impl Ctx<'_> {
    fn reg(&self, r: u32) -> String {
        match local_name(self.f, r as usize, self.pc as u32) {
            Some(n) => format!("R{r}({n})"),
            None => format!("R{r}"),
        }
    }

    fn upval(&self, b: u32) -> String {
        match self.f.upvalue_names.get(b as usize) {
            Some(n) if !n.is_empty() => format!("U{b}({n})"),
            _ => format!("U{b}"),
        }
    }

    fn k(&self, idx: u32) -> String {
        self.f.constants.get(idx as usize).map_or_else(|| format!("K{idx}?"), Constant::to_string)
    }

    fn rk(&self, x: u32) -> String {
        if is_k(x) { self.k(x - MAXSTACK) } else { self.reg(x) }
    }

    /// The global name in constant `idx`, bare when it is an identifier.
    fn global(&self, idx: u32) -> String {
        match self.f.constants.get(idx as usize) {
            Some(Constant::String(s)) if is_ident(s) => String::from_utf8_lossy(s).into_owned(),
            _ => format!("_G[{}]", self.k(idx)),
        }
    }

    /// `base.key` or `base[key]` for an RK key operand.
    fn index(&self, base: &str, key: u32) -> String {
        if is_k(key)
            && let Some(Constant::String(s)) = self.f.constants.get((key - MAXSTACK) as usize)
            && is_ident(s)
        {
            return format!("{base}.{}", String::from_utf8_lossy(s));
        }
        format!("{base}[{}]", self.rk(key))
    }

    fn jump(&self, sbx: i32) -> String {
        format!("to [{}]", self.pc as i64 + 2 + i64::from(sbx))
    }

    fn range(&self, from: u32, to_incl: i64) -> String {
        if to_incl < i64::from(from) {
            return String::new();
        }
        (from..=to_incl as u32).map(|r| self.reg(r)).collect::<Vec<_>>().join(", ")
    }

    /// Comment for one instruction; `known` maps registers to the names
    /// they were loaded from, for labelling calls. Names that mention a
    /// register this instruction overwrites are dropped, so a label never
    /// refers to a stale register.
    fn comment(&self, i: Instr, known: &mut HashMap<u32, String>) -> String {
        let before = known.clone();
        let text = self.comment_inner(i, known);
        if let Some((lo, hi)) = written(i) {
            known.retain(|r, v| {
                let fresh = (lo..=hi).contains(r) && before.get(r) != Some(v);
                ((lo..=hi).contains(r) == fresh) && !mentions(v, lo, hi)
            });
        }
        text
    }

    fn comment_inner(&self, i: Instr, known: &mut HashMap<u32, String>) -> String {
        use OpCode::*;
        let (a, b, c) = (i.a, i.b, i.c);
        let ra = self.reg(a);
        let named = |known: &HashMap<u32, String>, r: u32| known.get(&r).cloned().unwrap_or_else(|| self.reg(r));
        let text = match i.op {
            Move => {
                match known.get(&b).cloned() {
                    Some(n) => known.insert(a, n),
                    None => known.remove(&a),
                };
                return format!("{ra} := {}", self.reg(b));
            }
            LoadK => format!("{ra} := {}", self.k(i.bx())),
            LoadBool => format!("{ra} := {}{}", b != 0, if c != 0 { "; skip next" } else { "" }),
            LoadNil => format!("{} := nil", self.range(a, i64::from(b))),
            GetUpval => {
                known.insert(a, self.upval(b));
                return format!("{ra} := {}", self.upval(b));
            }
            GetGlobal => {
                let g = self.global(i.bx());
                known.insert(a, g.clone());
                return format!("{ra} := {g}");
            }
            GetTable => {
                let s = self.index(&named(known, b), c);
                known.insert(a, s.clone());
                return format!("{ra} := {s}");
            }
            SetGlobal => format!("{} := {ra}", self.global(i.bx())),
            SetUpval => format!("{} := {ra}", self.upval(b)),
            SetTable => format!("{} := {}", self.index(&named(known, a), b), self.rk(c)),
            NewTable => {
                // Lua 5.0's fb2int: B is 9 bits, so the shift reaches 63.
                // u128 holds the exact size (at most 7 << 63) without overflow.
                let arr = u128::from(b & 7) << (b >> 3);
                let hash = if c == 0 { 0 } else { 1u32 << (c - 1).min(30) };
                format!("{ra} := {{}}  (array {arr}, hash {hash})")
            }
            SelfOp => {
                let base = named(known, b);
                let m = self.index(&base, c);
                known.remove(&(a + 1));
                let method = match m.strip_prefix(&format!("{base}.")) {
                    Some(name) => format!("{base}:{name}"),
                    None => m.clone(),
                };
                known.insert(a, method);
                return format!("{} := {}; {ra} := {m}", self.reg(a + 1), self.reg(b));
            }
            Add | Sub | Mul | Div | Pow => {
                let op = match i.op {
                    Add => "+",
                    Sub => "-",
                    Mul => "*",
                    Div => "/",
                    _ => "^",
                };
                format!("{ra} := {} {op} {}", self.rk(b), self.rk(c))
            }
            Unm => format!("{ra} := -{}", self.reg(b)),
            Not => format!("{ra} := not {}", self.reg(b)),
            Concat => format!("{ra} := {}", (b..=c).map(|r| self.reg(r)).collect::<Vec<_>>().join(" .. ")),
            Jmp => return self.jump(i.sbx()),
            Eq | Lt | Le => {
                let op = match (i.op, a != 0) {
                    (Eq, false) => "==",
                    (Eq, true) => "~=",
                    (Lt, false) => "<",
                    (Lt, true) => ">=",
                    (_, false) => "<=",
                    (_, true) => ">",
                };
                return format!("if {} {op} {} then skip next", self.rk(b), self.rk(c));
            }
            Test => {
                let cond = if c != 0 { "not " } else { "" };
                format!("if {cond}{} then skip next else {ra} := {}", self.reg(b), self.reg(b))
            }
            Call | TailCall => {
                let callee = named(known, a);
                let args = if b == 0 {
                    format!("{} ...", self.reg(a + 1))
                } else {
                    self.range(a + 1, i64::from(a) + i64::from(b) - 1)
                };
                let call = format!("{callee}({args})");
                for r in a..a + c.max(1) {
                    known.remove(&r);
                }
                known.retain(|&r, _| r < a);
                return if i.op == TailCall {
                    format!("return {call}")
                } else if c == 0 {
                    format!("{ra} ... := {call}")
                } else if c == 1 {
                    call
                } else {
                    format!("{} := {call}", self.range(a, i64::from(a) + i64::from(c) - 2))
                };
            }
            Return => {
                return if b == 0 {
                    format!("return {ra} ...")
                } else {
                    format!("return {}", self.range(a, i64::from(a) + i64::from(b) - 2))
                };
            }
            ForLoop => {
                return format!(
                    "{ra} += {}; if {ra} <= {} then {}",
                    self.reg(a + 2),
                    self.reg(a + 1),
                    self.jump(i.sbx())
                );
            }
            TForLoop => format!(
                "{} := {}({}, {}); if {} == nil then skip next",
                self.range(a + 2, i64::from(a) + 2 + i64::from(c)),
                self.reg(a),
                self.reg(a + 1),
                self.reg(a + 2),
                self.reg(a + 2)
            ),
            TForPrep => return format!("prepare generic for {ra}; {}", self.jump(i.sbx())),
            SetList | SetListO => {
                let bx = i.bx();
                let base = bx - bx % FIELDS_PER_FLUSH;
                if i.op == SetList {
                    let n = bx % FIELDS_PER_FLUSH + 1;
                    format!("{ra}[{}..{}] := {}", base + 1, base + n, self.range(a + 1, i64::from(a + n)))
                } else {
                    format!("{ra}[{}..] := {} ...", base + 1, self.reg(a + 1))
                }
            }
            Close => format!("close upvalues >= {ra}"),
            Closure => {
                let mut p = self.path.to_vec();
                p.push(i.bx() as usize);
                format!("{ra} := closure F{} {}", i.bx(), proto_label(&p, self.names))
            }
        };
        known.remove(&a);
        text
    }
}

/// Registers an instruction writes, as an inclusive range.
fn written(i: Instr) -> Option<(u32, u32)> {
    use OpCode::*;
    let a = i.a;
    match i.op {
        SetGlobal | SetUpval | SetTable | Jmp | Eq | Lt | Le | Return | SetList | SetListO | Close => None,
        LoadNil => Some((a, i.b.max(a))),
        SelfOp | TForPrep => Some((a, a + 1)),
        ForLoop => Some((a, a + 3)),
        TForLoop => Some((a + 2, a + 2 + i.c)),
        Call | TailCall => Some((a, u32::MAX)),
        _ => Some((a, a)),
    }
}

/// True when `text` names a register `Rn` with `lo <= n <= hi`.
fn mentions(text: &str, lo: u32, hi: u32) -> bool {
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'R' && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_')) {
            let start = i + 1;
            let mut end = start;
            while end < b.len() && b[end].is_ascii_digit() {
                end += 1;
            }
            let ends_word = end >= b.len() || !(b[end].is_ascii_alphanumeric() || b[end] == b'_');
            if end > start
                && ends_word
                && let Ok(n) = text[start..end].parse::<u32>()
                && (lo..=hi).contains(&n)
            {
                return true;
            }
            i = end.max(i + 1);
        } else {
            i += 1;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::super::extract::extract;
    use super::super::lua50::tests::sample;
    use super::*;

    #[test]
    fn disassembles_sample() {
        let f = sample();
        let ex = extract(&f);
        let text = disassemble(&f, &ex.names);
        assert!(text.contains("; function main [main]"), "{text}");
        assert!(text.contains("K0    \"planets\""), "{text}");
        assert!(text.contains("SETTABLE   0 131 132      ; R0.cost := 500"), "{text}");
        assert!(text.contains("SETLIST    0 1            ; R0[1..2] := R1, R2"), "{text}");
        assert!(text.contains("SETGLOBAL  0 0            ; planets := R0"), "{text}");
        assert!(text.contains("closure F0 f"), "{text}");
        assert!(text.contains("; function f [main/0]"), "{text}");
        assert!(text.contains("R0(x)"), "{text}");
    }

    #[test]
    fn newtable_with_largest_size_field() {
        use super::super::lua50::{Instr, OpCode};
        // B = 511 shifted a u32 by 63, which panicked in debug builds.
        let mut f = sample();
        f.protos.clear();
        f.code = vec![
            Instr { op: OpCode::NewTable, a: 0, b: 511, c: 511 }.encode(),
            Instr { op: OpCode::Return, a: 0, b: 1, c: 0 }.encode(),
        ];
        let text = disassemble(&f, &BTreeMap::new());
        assert!(text.contains("(array 64563604257983430656, hash 1073741824)"), "{text}");
    }

    #[test]
    fn register_mentions() {
        assert!(mentions("t[R3]", 3, 3));
        assert!(!mentions("t[R30]", 3, 3));
        assert!(!mentions("FOO_R3", 3, 3));
        assert!(mentions("R1.x[R7]", 5, u32::MAX));
        assert!(!mentions("ifs_freeform_main.Rx", 0, u32::MAX));
    }
}
