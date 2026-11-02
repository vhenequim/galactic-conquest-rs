//! Best-effort static recovery of literal data from Lua 5.0 bytecode.
//!
//! The extractor walks each function's code once, in order, keeping a
//! symbolic value per register: constants, tables under construction, closure
//! references, and names (`global`, `global.field`, `upvalue`). It ignores
//! control flow except that values other than tables are forgotten at jump
//! targets. From that it emits Lua-like statements:
//!
//! * assignments of literal values (numbers, strings, booleans, table
//!   constructors, closures, calls with literal arguments) to globals, to
//!   fields of named tables and to upvalues;
//! * calls whose result is discarded and that pass at least one literal;
//! * literal `return` values.
//!
//! Statements that sit inside a jump span (a branch or loop body) end with
//! `--?` because they may not run, or may run many times. The output is meant
//! for reading and grepping data (planet lists, costs), not for recompiling.
//!
//! The extractor also names prototypes after where their closure is stored
//! (`ifs_freeform_main.Enter`), which the disassembler uses for headers.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use super::lua50::{Constant, FIELDS_PER_FLUSH, Function, Instr, MAXSTACK, OpCode, format_number, quote};

/// A prototype path: indices into `protos` from the main function down.
pub type ProtoPath = Vec<usize>;

/// Result of [`extract`].
#[derive(Debug, Clone, Default)]
pub struct Extraction {
    /// Lua-like text, one block per function that produced statements.
    pub text: String,
    /// Names recovered for prototypes, keyed by path (main is `[]`).
    pub names: BTreeMap<ProtoPath, String>,
    /// Number of statements emitted.
    pub statements: usize,
    /// True when `text` hit the size budget and later statements were dropped.
    pub truncated: bool,
}

/// Extract literal data from a chunk's main function and all nested ones.
pub fn extract(main: &Function) -> Extraction {
    let mut ex = Extraction::default();
    ex.names.insert(vec![], "main".into());
    let mut path = Vec::new();
    walk(main, &mut path, Vec::new(), &mut ex);
    ex
}

fn walk(f: &Function, path: &mut ProtoPath, upvals: Vec<Val>, ex: &mut Extraction) {
    let name = proto_label(path, &ex.names);
    let mut sim = Sim::new(f, path.clone(), upvals, &mut ex.names);
    sim.run();
    let mut captures = std::mem::take(&mut sim.captures);
    let stmts = sim.finish();
    if !stmts.is_empty() && !ex.truncated {
        let line = if f.line_defined > 0 { format!(" line {}", f.line_defined) } else { String::new() };
        ex.text.push_str(&format!("-- function {name} [{}]{line}\n", path_str(path)));
        for s in &stmts {
            if ex.text.len() + s.len() > MAX_TEXT_BYTES {
                ex.text.push_str(&format!("-- extraction stopped: output passed {MAX_TEXT_BYTES} bytes\n"));
                ex.truncated = true;
                break;
            }
            ex.text.push_str(s);
            ex.text.push('\n');
            ex.statements += 1;
        }
        ex.text.push('\n');
    }
    for (i, p) in f.protos.iter().enumerate() {
        path.push(i);
        walk(p, path, captures.remove(&i).unwrap_or_default(), ex);
        path.pop();
    }
}

/// `main/2/0` style path text.
pub fn path_str(path: &[usize]) -> String {
    let mut s = String::from("main");
    for i in path {
        s.push_str(&format!("/{i}"));
    }
    s
}

/// The recovered name of a prototype, or its path when none was found.
pub fn proto_label(path: &[usize], names: &BTreeMap<ProtoPath, String>) -> String {
    names.get(path).cloned().unwrap_or_else(|| path_str(path))
}

#[derive(Debug, Clone, PartialEq)]
enum Val {
    Unknown,
    Lit(Constant),
    Table(usize),
    Closure(ProtoPath),
    /// A nameable place: global, field path, upvalue, parameter.
    Name(String),
    /// A method looked up by `SELF`: base text and method name.
    Method(String, String),
    /// Any other expression; `atom` when it needs no parentheses as an operand.
    Expr {
        text: String,
        atom: bool,
    },
    /// A call result. `lit` marks calls with literal arguments; `slot` is the
    /// pending `local` statement kept while the result is unused.
    Call {
        head: String,
        args: Rc<Vec<Val>>,
        lit: bool,
        slot: Option<usize>,
    },
}

#[derive(Debug, Default)]
struct Table {
    /// Array part from `SETLIST`: (index, value).
    array: Vec<(u32, Val)>,
    /// Hash part from `SETTABLE`: (key, value), in insertion order.
    hash: Vec<(Val, Val)>,
    /// Name the table was stored under, once it has one.
    declared: Option<String>,
}

struct Stmt {
    text: String,
    /// A `local rN = call(...)` kept for a call whose result is unused,
    /// rendered at the end (with final closure names) unless consumed.
    pending: Option<(u32, Val)>,
    consumed: bool,
    /// Set once the local is used as an assignment target: always printed.
    kept: bool,
}

struct Sim<'f, 'n> {
    f: &'f Function,
    path: ProtoPath,
    names: &'n mut BTreeMap<ProtoPath, String>,
    /// Values captured for this function's upvalues by the parent's `CLOSURE`.
    upvals: Vec<Val>,
    /// Upvalue values this function passes to each nested prototype.
    captures: HashMap<usize, Vec<Val>>,
    regs: Vec<Val>,
    tables: Vec<Table>,
    stmts: Vec<Stmt>,
    /// Exclusive end of the open register range left by a multi-result call.
    open_top: Option<usize>,
    jump_targets: HashSet<usize>,
    in_span: Vec<bool>,
}

const MAX_RENDER_DEPTH: usize = 24;

/// Longest symbolic place (`a.b.c`) that is extended by another field. Every
/// `GETTABLE` on a name appends to it, so without a cap a crafted chain makes
/// the output grow with the square of the code size.
const MAX_NAME_LEN: usize = 256;

/// Text budget for one script's extraction; past it, statements are dropped
/// and a note says so. Retail scripts stay far below it.
const MAX_TEXT_BYTES: usize = 16 << 20;

impl<'f, 'n> Sim<'f, 'n> {
    fn new(f: &'f Function, path: ProtoPath, upvals: Vec<Val>, names: &'n mut BTreeMap<ProtoPath, String>) -> Self {
        let n = f.code.len();
        let mut jump_targets = HashSet::new();
        let mut in_span = vec![false; n];
        for (pc, &w) in f.code.iter().enumerate() {
            let Some(i) = Instr::decode(w) else { continue };
            if matches!(i.op, OpCode::Jmp | OpCode::ForLoop | OpCode::TForPrep) {
                let t = pc as i64 + 1 + i64::from(i.sbx());
                if (0..n as i64).contains(&t) {
                    let t = t as usize;
                    jump_targets.insert(t);
                    let (lo, hi) = if t > pc { (pc + 1, t) } else { (t, pc + 1) };
                    for s in &mut in_span[lo..hi] {
                        *s = true;
                    }
                }
            }
            if matches!(i.op, OpCode::Eq | OpCode::Lt | OpCode::Le | OpCode::Test | OpCode::TForLoop)
                || (i.op == OpCode::LoadBool && i.c != 0)
            {
                jump_targets.insert(pc + 2);
            }
        }
        let mut regs = vec![Val::Unknown; usize::from(f.max_stack).max(1)];
        for (i, r) in regs.iter_mut().enumerate().take(usize::from(f.num_params)) {
            *r = Val::Name(local_name(f, i, 0).unwrap_or_else(|| format!("arg{i}")));
        }
        Self {
            f,
            path,
            names,
            upvals,
            captures: HashMap::new(),
            regs,
            tables: Vec::new(),
            stmts: Vec::new(),
            open_top: None,
            jump_targets,
            in_span,
        }
    }

    fn finish(self) -> Vec<String> {
        self.stmts
            .iter()
            .filter(|s| !s.consumed)
            .map(|s| match &s.pending {
                Some((reg, v)) => format!("local r{reg} = {}{}", self.render(v, 0), s.text),
                None => s.text.clone(),
            })
            .collect()
    }

    fn k(&self, idx: u32) -> Val {
        self.f.constants.get(idx as usize).map_or(Val::Unknown, |c| Val::Lit(c.clone()))
    }

    /// Read a register, marking a pending call result as consumed.
    fn get(&mut self, r: u32) -> Val {
        let v = self.regs.get(r as usize).cloned().unwrap_or(Val::Unknown);
        if let Val::Call { slot: Some(s), .. } = &v
            && let Some(st) = self.stmts.get_mut(*s)
            && !st.kept
        {
            st.consumed = true;
        }
        v
    }

    fn rk(&mut self, x: u32) -> Val {
        if x >= MAXSTACK { self.k(x - MAXSTACK) } else { self.get(x) }
    }

    fn set(&mut self, r: u32, v: Val) {
        if let Some(slot) = self.regs.get_mut(r as usize) {
            *slot = v;
        }
    }

    fn clear_from(&mut self, r: u32) {
        for v in self.regs.iter_mut().skip(r as usize) {
            *v = Val::Unknown;
        }
    }

    fn emit(&mut self, pc: usize, text: String) {
        let cond = if self.in_span.get(pc).copied().unwrap_or(false) { "  --?" } else { "" };
        self.stmts.push(Stmt { text: format!("{text}{cond}"), pending: None, consumed: false, kept: false });
    }

    fn run(&mut self) {
        let code = &self.f.code;
        let mut pc = 0;
        while pc < code.len() {
            if self.jump_targets.contains(&pc) {
                // Paths merge here: keep tables (they are only ever built in
                // place) and parameters (rarely reassigned), forget the rest.
                for (r, v) in self.regs.iter_mut().enumerate() {
                    if r < usize::from(self.f.num_params) {
                        *v = Val::Name(local_name(self.f, r, 0).unwrap_or_else(|| format!("arg{r}")));
                    } else if !matches!(v, Val::Table(_)) {
                        *v = Val::Unknown;
                    }
                }
                self.open_top = None;
            }
            let Some(i) = Instr::decode(code[pc]) else {
                pc += 1;
                continue;
            };
            pc += self.step(pc, i);
        }
    }

    /// Execute one instruction symbolically; returns how many words it used.
    fn step(&mut self, pc: usize, i: Instr) -> usize {
        use OpCode::*;
        match i.op {
            Move => {
                let v = self.get(i.b);
                self.set(i.a, v);
            }
            LoadK => {
                let v = self.k(i.bx());
                self.set(i.a, v);
            }
            LoadBool => self.set(i.a, Val::Lit(Constant::Bool(i.b != 0))),
            LoadNil => {
                for r in i.a..=i.b {
                    self.set(r, Val::Lit(Constant::Nil));
                }
            }
            GetUpval => {
                let v = match self.upvals.get(i.b as usize) {
                    Some(v @ (Val::Lit(_) | Val::Name(_))) => v.clone(),
                    _ => Val::Name(self.upval_name(i.b)),
                };
                self.set(i.a, v);
            }
            GetGlobal => {
                let v = match self.k(i.bx()) {
                    Val::Lit(Constant::String(s)) => Val::Name(String::from_utf8_lossy(&s).into_owned()),
                    _ => Val::Unknown,
                };
                self.set(i.a, v);
            }
            GetTable => {
                let base = self.get(i.b);
                let key = self.rk(i.c);
                let v = self.index(&base, &key);
                self.set(i.a, v);
            }
            SetGlobal => {
                if let Val::Lit(Constant::String(s)) = self.k(i.bx()) {
                    let name = String::from_utf8_lossy(&s).into_owned();
                    let v = self.get(i.a);
                    self.assign(pc, name, v);
                }
            }
            SetUpval => {
                let name = self.upval_name(i.b);
                let v = self.get(i.a);
                self.assign(pc, name, v);
            }
            SetTable => {
                let target = self.get(i.a);
                let key = self.rk(i.b);
                let v = self.rk(i.c);
                self.set_field(pc, i.a, target, key, v);
            }
            NewTable => {
                self.tables.push(Table::default());
                self.set(i.a, Val::Table(self.tables.len() - 1));
            }
            SelfOp => {
                let base = self.get(i.b);
                let key = self.rk(i.c);
                let base_text = self.render(&base, 0);
                let m = match &key {
                    Val::Lit(Constant::String(s)) => Val::Method(base_text, String::from_utf8_lossy(s).into_owned()),
                    _ => Val::Unknown,
                };
                self.set(i.a + 1, base);
                self.set(i.a, m);
            }
            Add | Sub | Mul | Div | Pow => {
                let a = self.rk(i.b);
                let b = self.rk(i.c);
                let v = match (&a, &b) {
                    (Val::Lit(Constant::Number(x)), Val::Lit(Constant::Number(y))) => {
                        Val::Lit(Constant::Number(match i.op {
                            Add => x + y,
                            Sub => x - y,
                            Mul => x * y,
                            Div => x / y,
                            _ => x.powf(*y),
                        }))
                    }
                    _ => {
                        let op = match i.op {
                            Add => "+",
                            Sub => "-",
                            Mul => "*",
                            Div => "/",
                            _ => "^",
                        };
                        let text = format!("{} {op} {}", self.operand(&a), self.operand(&b));
                        Val::Expr { text, atom: false }
                    }
                };
                self.set(i.a, v);
            }
            Unm => {
                let a = self.get(i.b);
                let v = match a {
                    Val::Lit(Constant::Number(x)) => Val::Lit(Constant::Number(-x)),
                    other => Val::Expr { text: format!("-{}", self.operand(&other)), atom: false },
                };
                self.set(i.a, v);
            }
            Not => {
                let a = self.get(i.b);
                let text = format!("not {}", self.operand(&a));
                self.set(i.a, Val::Expr { text, atom: false });
            }
            Concat => {
                let parts: Vec<Val> = (i.b..=i.c).map(|r| self.get(r)).collect();
                let mut folded = Vec::new();
                let all_lit = parts.iter().all(|p| match p {
                    Val::Lit(Constant::String(s)) => {
                        folded.extend_from_slice(s);
                        true
                    }
                    Val::Lit(Constant::Number(n)) => {
                        folded.extend_from_slice(format_number(*n).as_bytes());
                        true
                    }
                    _ => false,
                });
                let v = if all_lit {
                    Val::Lit(Constant::String(folded))
                } else {
                    let text = parts.iter().map(|p| self.operand(p)).collect::<Vec<_>>().join(" .. ");
                    Val::Expr { text, atom: false }
                };
                self.set(i.a, v);
            }
            Jmp | Eq | Lt | Le | Close => {}
            Test => {
                let v = self.get(i.b);
                self.set(i.a, v);
            }
            Call | TailCall => self.call(pc, i),
            Return => {
                let end = if i.b == 0 { self.open_top.map_or(i.a, |t| t as u32) } else { i.a + i.b - 1 };
                self.open_top = None;
                let vals: Vec<Val> = (i.a..end.max(i.a)).map(|r| self.get(r)).collect();
                if vals.iter().any(is_literal) {
                    let text = vals.iter().map(|v| self.render(v, 0)).collect::<Vec<_>>().join(", ");
                    self.record_names(&vals, "return");
                    self.emit(pc, format!("return {text}"));
                }
            }
            ForLoop => {
                for r in i.a..i.a + 4 {
                    self.set(r, Val::Unknown);
                }
            }
            TForLoop => {
                for r in i.a + 2..=i.a + 2 + i.c {
                    self.set(r, Val::Unknown);
                }
            }
            TForPrep => {
                self.set(i.a, Val::Unknown);
                self.set(i.a + 1, Val::Unknown);
            }
            SetList | SetListO => {
                let bx = i.bx();
                let base = bx - bx % FIELDS_PER_FLUSH;
                let n = if i.op == SetList {
                    bx % FIELDS_PER_FLUSH + 1
                } else {
                    self.open_top.map_or(0, |t| (t as u32).saturating_sub(i.a + 1))
                };
                let vals: Vec<Val> = (1..=n).map(|k| self.get(i.a + k)).collect();
                if let Val::Table(t) = self.get(i.a) {
                    for (k, v) in vals.into_iter().enumerate() {
                        let idx = base + k as u32 + 1;
                        let arr = &mut self.tables[t].array;
                        match arr.iter_mut().find(|(j, _)| *j == idx) {
                            Some(slot) => slot.1 = v,
                            None => arr.push((idx, v)),
                        }
                    }
                }
                self.open_top = None;
            }
            Closure => {
                let mut p = self.path.clone();
                p.push(i.bx() as usize);
                self.set(i.a, Val::Closure(p));
                let nups = self.f.protos.get(i.bx() as usize).map_or(0, |p| usize::from(p.nups));
                let mut caught = Vec::with_capacity(nups);
                for k in 0..nups {
                    let v = match self.f.code.get(pc + 1 + k).and_then(|&w| Instr::decode(w)) {
                        Some(pi) if pi.op == Move => self.regs.get(pi.b as usize).cloned().unwrap_or(Val::Unknown),
                        Some(pi) => match self.upvals.get(pi.b as usize) {
                            Some(v @ (Val::Lit(_) | Val::Name(_))) => v.clone(),
                            _ => Val::Name(self.upval_name(pi.b)),
                        },
                        None => Val::Unknown,
                    };
                    caught.push(self.capture(v));
                }
                self.captures.insert(i.bx() as usize, caught);
                return 1 + nups;
            }
        }
        1
    }

    /// How a value captured as an upvalue reads inside the child function:
    /// literals stay literal, the parent's parameters become `up.argN`,
    /// named tables keep their name, anything else is unknown.
    fn capture(&self, v: Val) -> Val {
        match v {
            Val::Lit(_) => v,
            Val::Name(n) if is_param_name(&n) || n.starts_with("up.") => Val::Name(format!("up.{n}")),
            Val::Name(_) => v,
            Val::Table(t) => self.tables[t].declared.clone().map_or(Val::Unknown, Val::Name),
            _ => Val::Unknown,
        }
    }

    fn upval_name(&self, b: u32) -> String {
        if let Some(Val::Name(n)) = self.upvals.get(b as usize) {
            return n.clone();
        }
        match self.f.upvalue_names.get(b as usize) {
            Some(n) if !n.is_empty() => n.clone(),
            _ => format!("upval{b}"),
        }
    }

    fn call(&mut self, pc: usize, i: Instr) {
        let callee = self.get(i.a);
        let mut args = if i.b == 0 {
            let end = self.open_top.map_or(i.a + 1, |t| t as u32);
            self.open_top = None;
            (i.a + 1..end.max(i.a + 1)).map(|r| self.get(r)).collect::<Vec<_>>()
        } else {
            (i.a + 1..i.a + i.b).map(|r| self.get(r)).collect()
        };
        let head = match &callee {
            Val::Name(n) => Some(n.clone()),
            Val::Method(base, m) => {
                if !args.is_empty() {
                    args.remove(0);
                }
                Some(format!("{base}:{m}"))
            }
            _ => None,
        };
        let lit = head.is_some() && args.iter().any(is_literal);
        let head = head.unwrap_or_else(|| format!("({})", self.render(&callee, 0)));
        let args = Rc::new(args);
        self.clear_from(i.a);
        if i.op == OpCode::TailCall || i.c == 1 {
            if lit {
                let call = Val::Call { head: head.clone(), args, lit, slot: None };
                self.record_names(std::slice::from_ref(&call), &format!("{head}()"));
                let text = self.render(&call, 0);
                let ret = if i.op == OpCode::TailCall { "return " } else { "" };
                self.emit(pc, format!("{ret}{text}"));
            }
            return;
        }
        let slot = lit.then(|| {
            let cond = if self.in_span.get(pc).copied().unwrap_or(false) { "  --?" } else { "" };
            let pending = Val::Call { head: head.clone(), args: args.clone(), lit, slot: None };
            self.stmts.push(Stmt { text: cond.into(), pending: Some((i.a, pending)), consumed: false, kept: false });
            self.stmts.len() - 1
        });
        self.set(i.a, Val::Call { head, args, lit, slot });
        if i.c == 0 {
            self.open_top = Some(i.a as usize + 1);
        }
    }

    fn index(&self, base: &Val, key: &Val) -> Val {
        if let Val::Table(t) = base
            && let Some(t) = self.tables.get(*t)
        {
            if let Some((_, v)) = t.hash.iter().rev().find(|(k, _)| k == key) {
                return v.clone();
            }
            if let Val::Lit(Constant::Number(n)) = key
                && let Some((_, v)) = t.array.iter().find(|(j, _)| *j as f32 == *n)
            {
                return v.clone();
            }
        }
        match base {
            Val::Name(n) if n.len() <= MAX_NAME_LEN => Val::Name(field_path(n, &self.render(key, 0), key)),
            Val::Name(_) | Val::Unknown => Val::Unknown,
            other => {
                let text = field_path(&self.operand(other), &self.render(key, 0), key);
                Val::Expr { text, atom: true }
            }
        }
    }

    fn assign(&mut self, pc: usize, name: String, v: Val) {
        if !is_literal(&v) {
            return;
        }
        self.record_names(std::slice::from_ref(&v), &name);
        let text = self.render(&v, 0);
        if let Val::Table(t) = v
            && self.tables[t].declared.is_none()
        {
            self.tables[t].declared = Some(name.clone());
        }
        self.emit(pc, format!("{name} = {text}"));
    }

    fn set_field(&mut self, pc: usize, reg: u32, target: Val, key: Val, v: Val) {
        let key_text = self.render(&key, 0);
        match target {
            Val::Table(t) => {
                if let Val::Table(c) = v
                    && self.tables[c].declared.is_none()
                    && let Some(parent) = self.tables[t].declared.clone()
                    && parent.len() <= MAX_NAME_LEN
                {
                    self.tables[c].declared = Some(field_path(&parent, &key_text, &key));
                }
                let hash = &mut self.tables[t].hash;
                match hash.iter_mut().find(|(k, _)| *k == key) {
                    Some(slot) => slot.1 = v.clone(),
                    None => hash.push((key.clone(), v.clone())),
                }
                if let Some(parent) = self.tables[t].declared.clone()
                    && parent.len() <= MAX_NAME_LEN
                {
                    self.assign(pc, field_path(&parent, &key_text, &key), v);
                }
            }
            Val::Name(n) if n.len() <= MAX_NAME_LEN => self.assign(pc, field_path(&n, &key_text, &key), v),
            Val::Call { slot: Some(s), .. } => {
                // Assigning into a call result: keep its `local` and use it.
                if let Some(st) = self.stmts.get_mut(s) {
                    st.consumed = false;
                    st.kept = true;
                }
                self.assign(pc, field_path(&format!("r{reg}"), &key_text, &key), v);
            }
            other @ (Val::Call { .. } | Val::Expr { .. }) => {
                let base = format!("({})", self.render(&other, 0));
                self.assign(pc, field_path(&base, &key_text, &key), v);
            }
            _ => {}
        }
    }

    /// Name every closure reachable from `vals` after the place it is stored.
    fn record_names(&mut self, vals: &[Val], place: &str) {
        let mut seen = HashSet::new();
        for v in vals {
            self.name_val(v, place, &mut seen, 0);
        }
    }

    /// Recurses once per nested table, so it stops at the render depth cap
    /// (a crafted chain of tables would otherwise overflow the stack).
    fn name_val(&mut self, v: &Val, place: &str, seen: &mut HashSet<usize>, depth: usize) {
        if depth > MAX_RENDER_DEPTH {
            return;
        }
        match v {
            Val::Closure(p) => {
                self.names.entry(p.clone()).or_insert_with(|| place.to_owned());
            }
            Val::Call { args, .. } => {
                for a in args.iter() {
                    self.name_val(a, place, seen, depth + 1);
                }
            }
            Val::Table(t) => {
                if !seen.insert(*t) {
                    return;
                }
                let entries: Vec<(Val, Val)> = self.tables[*t].hash.clone();
                for (k, v) in entries {
                    let kt = self.render(&k, 0);
                    self.name_val(&v, &field_path(place, &kt, &k), seen, depth + 1);
                }
                let arr: Vec<(u32, Val)> = self.tables[*t].array.clone();
                for (j, v) in arr {
                    self.name_val(&v, &format!("{place}[{j}]"), seen, depth + 1);
                }
            }
            _ => {}
        }
    }

    /// Render as an operand of a binary operator, parenthesized if needed.
    fn operand(&self, v: &Val) -> String {
        match v {
            Val::Expr { text, atom: false } => format!("({text})"),
            Val::Lit(Constant::Number(n)) if *n < 0.0 => format!("({})", format_number(*n)),
            other => self.render(other, 0),
        }
    }

    fn render(&self, v: &Val, depth: usize) -> String {
        let mut stack = Vec::new();
        self.render_in(v, depth, &mut stack)
    }

    fn render_in(&self, v: &Val, depth: usize, stack: &mut Vec<usize>) -> String {
        match v {
            Val::Unknown => "?".into(),
            Val::Lit(c) => c.to_string(),
            Val::Closure(p) => match self.names.get(p) {
                Some(n) => format!("function() --[[ {n} ]] end"),
                None => format!("function() --[[ {} ]] end", path_str(p)),
            },
            Val::Name(n) => n.clone(),
            Val::Method(b, m) => format!("{b}:{m}"),
            Val::Expr { text, .. } => text.clone(),
            Val::Call { head, args, .. } => {
                let args = args.iter().map(|a| self.render_in(a, depth, stack)).collect::<Vec<_>>().join(", ");
                format!("{head}({args})")
            }
            Val::Table(t) => {
                if stack.contains(t) || depth > MAX_RENDER_DEPTH {
                    return "{ --[[ recursive ]] }".into();
                }
                let Some(tab) = self.tables.get(*t) else { return "{}".into() };
                stack.push(*t);
                let mut items = Vec::new();
                let mut arr = tab.array.clone();
                arr.sort_by_key(|(j, _)| *j);
                let mut next = 1;
                for (j, v) in &arr {
                    let body = self.render_in(v, depth + 1, stack);
                    if *j == next {
                        items.push(body);
                        next += 1;
                    } else {
                        items.push(format!("[{j}] = {body}"));
                    }
                }
                for (k, v) in &tab.hash {
                    let body = self.render_in(v, depth + 1, stack);
                    let key = match k {
                        Val::Lit(Constant::String(s)) if is_ident(s) => String::from_utf8_lossy(s).into_owned(),
                        other => format!("[{}]", self.render_in(other, depth + 1, stack)),
                    };
                    items.push(format!("{key} = {body}"));
                }
                stack.pop();
                if items.is_empty() {
                    return "{}".into();
                }
                let one_line = format!("{{ {} }}", items.join(", "));
                if one_line.len() <= 100 && !one_line.contains('\n') {
                    return one_line;
                }
                let pad = "    ".repeat(depth + 1);
                let close = "    ".repeat(depth);
                let mut s = String::from("{\n");
                for it in items {
                    s.push_str(&pad);
                    s.push_str(&it);
                    s.push_str(",\n");
                }
                s.push_str(&close);
                s.push('}');
                s
            }
        }
    }
}

fn is_param_name(n: &str) -> bool {
    n.strip_prefix("arg").is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

fn is_literal(v: &Val) -> bool {
    matches!(v, Val::Lit(_) | Val::Table(_) | Val::Closure(_) | Val::Call { lit: true, .. })
}

/// The register's local variable name at `pc`, from debug info (absent in
/// the shipped game, where locals are stripped).
pub fn local_name(f: &Function, reg: usize, pc: u32) -> Option<String> {
    f.locvars
        .iter()
        .filter(|l| l.start_pc <= pc && pc < l.end_pc)
        .nth(reg)
        .map(|l| l.name.clone())
        .filter(|n| !n.is_empty())
}

/// True for strings that can be written as bare Lua identifiers.
pub fn is_ident(s: &[u8]) -> bool {
    const KEYWORDS: &[&[u8]] = &[
        b"and",
        b"break",
        b"do",
        b"else",
        b"elseif",
        b"end",
        b"false",
        b"for",
        b"function",
        b"if",
        b"in",
        b"local",
        b"nil",
        b"not",
        b"or",
        b"repeat",
        b"return",
        b"then",
        b"true",
        b"until",
        b"while",
    ];
    !s.is_empty()
        && !s[0].is_ascii_digit()
        && s.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_')
        && !KEYWORDS.contains(&s)
}

/// `base.key` for identifier string keys, `base[key]` otherwise.
fn field_path(base: &str, key_text: &str, key: &Val) -> String {
    match key {
        Val::Lit(Constant::String(s)) if is_ident(s) => format!("{base}.{}", String::from_utf8_lossy(s)),
        Val::Lit(Constant::String(s)) => format!("{base}[{}]", quote(s)),
        _ => format!("{base}[{key_text}]"),
    }
}

#[cfg(test)]
mod tests {
    use super::super::lua50::tests::sample;
    use super::super::lua50::{Instr, OpCode};
    use super::*;

    #[test]
    fn recovers_constructor_and_names() {
        let ex = extract(&sample());
        assert!(ex.text.contains(r#"planets = { "tat", "nab", cost = 500 }"#), "{}", ex.text);
        assert!(ex.text.contains("f = function() --[[ f ]] end"), "{}", ex.text);
        assert_eq!(ex.names.get(&vec![0]).map(String::as_str), Some("f"));
    }

    #[test]
    fn nested_tables_calls_and_conditionals() {
        use OpCode::*;
        let s = |x: &str| Constant::String(x.as_bytes().to_vec());
        // gc = { tat = { cost = 2 } }  gc.tat.bonus = -1
        // AddPlanet("nab", 3)          if x then y = 1 end
        let mut f = sample();
        f.protos.clear();
        f.max_stack = 6;
        f.constants = vec![
            s("gc"),
            s("tat"),
            s("cost"),
            Constant::Number(2.0),
            s("bonus"),
            Constant::Number(-1.0),
            s("AddPlanet"),
            s("nab"),
            Constant::Number(3.0),
            s("x"),
            s("y"),
            Constant::Number(1.0),
        ];
        let k = |n: u32| MAXSTACK + n;
        f.code = vec![
            Instr { op: NewTable, a: 0, b: 0, c: 1 }.encode(),
            Instr { op: NewTable, a: 1, b: 0, c: 1 }.encode(),
            Instr { op: SetTable, a: 1, b: k(2), c: k(3) }.encode(),
            Instr { op: SetTable, a: 0, b: k(1), c: 1 }.encode(),
            Instr::abx(SetGlobal, 0, 0).encode(),
            Instr::abx(GetGlobal, 0, 0).encode(),
            Instr { op: GetTable, a: 0, b: 0, c: k(1) }.encode(),
            Instr { op: SetTable, a: 0, b: k(4), c: k(5) }.encode(),
            Instr::abx(GetGlobal, 0, 6).encode(),
            Instr::abx(LoadK, 1, 7).encode(),
            Instr::abx(LoadK, 2, 8).encode(),
            Instr { op: Call, a: 0, b: 3, c: 1 }.encode(),
            Instr::abx(GetGlobal, 0, 9).encode(),
            Instr { op: Test, a: 0, b: 0, c: 0 }.encode(),
            Instr::asbx(Jmp, 0, 2).encode(),
            Instr::abx(LoadK, 0, 11).encode(),
            Instr::abx(SetGlobal, 0, 10).encode(),
            Instr { op: Return, a: 0, b: 1, c: 0 }.encode(),
        ];
        let chunk = super::super::lua50::parse(&super::super::lua50::tests::dump(&f)).unwrap();
        let ex = extract(&chunk.main);
        assert!(ex.text.contains("gc = { tat = { cost = 2 } }"), "{}", ex.text);
        assert!(ex.text.contains("gc.tat.bonus = -1\n"), "{}", ex.text);
        assert!(ex.text.contains("AddPlanet(\"nab\", 3)\n"), "{}", ex.text);
        assert!(ex.text.contains("y = 1  --?"), "{}", ex.text);
    }

    fn chunk_of(constants: &[&str], max_stack: u8, code: Vec<u32>) -> super::super::lua50::Chunk {
        let mut f = sample();
        f.protos.clear();
        f.max_stack = max_stack;
        f.constants = constants.iter().map(|x| Constant::String(x.as_bytes().to_vec())).collect();
        f.code = code;
        super::super::lua50::parse(&super::super::lua50::tests::dump(&f)).unwrap()
    }

    #[test]
    fn long_table_chain_does_not_overflow_the_stack() {
        use OpCode::*;
        // t0.k = t1, t1.k = t2, ... then g = t0: naming closures used to
        // recurse once per link.
        let k = |n: u32| MAXSTACK + n;
        let mut code =
            vec![Instr { op: NewTable, a: 0, b: 0, c: 0 }.encode(), Instr { op: Move, a: 2, b: 0, c: 0 }.encode()];
        for _ in 0..20_000 {
            code.push(Instr { op: NewTable, a: 1, b: 0, c: 0 }.encode());
            code.push(Instr { op: SetTable, a: 0, b: k(0), c: 1 }.encode());
            code.push(Instr { op: Move, a: 0, b: 1, c: 0 }.encode());
        }
        code.push(Instr::abx(SetGlobal, 2, 1).encode());
        code.push(Instr { op: Return, a: 0, b: 1, c: 0 }.encode());
        let ex = extract(&chunk_of(&["k", "g"], 3, code).main);
        assert!(ex.text.contains("g = "), "{}", ex.text);
    }

    #[test]
    fn field_paths_stop_growing() {
        use OpCode::*;
        // g.k = "v"; r = g.k; r.k = "v"; r = r.k; ... used to write a path
        // one `.k` longer per step (output quadratic in code size).
        let k = |n: u32| MAXSTACK + n;
        let mut code = vec![Instr::abx(GetGlobal, 0, 0).encode()];
        for _ in 0..2000 {
            code.push(Instr { op: SetTable, a: 0, b: k(1), c: k(2) }.encode());
            code.push(Instr { op: GetTable, a: 0, b: 0, c: k(1) }.encode());
        }
        code.push(Instr { op: Return, a: 0, b: 1, c: 0 }.encode());
        let ex = extract(&chunk_of(&["g", "k", "v"], 2, code).main);
        assert!(ex.text.contains("g.k = \"v\"\n"), "{}", ex.text);
        assert!(ex.text.lines().all(|l| l.len() <= MAX_NAME_LEN + 16), "a line is too long");
        assert!(ex.text.len() < 1 << 20, "{} bytes", ex.text.len());
    }
}
