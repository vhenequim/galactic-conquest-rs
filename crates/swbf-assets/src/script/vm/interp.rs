//! The bytecode interpreter: calls, frames, upvalues and every opcode.
//!
//! Lua-to-Lua calls (`CALL`, `TAILCALL`, `RETURN`) push and pop [`Frame`]s
//! on the VM's own frame stack, so script recursion never grows the Rust
//! stack; it is bounded by [`Limits::call_depth`](super::Limits). Calls
//! made from Rust ([`Vm::call_value`]: natives, `__index` functions,
//! generic-`for` iterators) start a nested run, bounded by
//! [`Limits::native_depth`](super::Limits). Registers of all active frames
//! share one value stack; a frame's registers start at its `base`, and open
//! upvalues name absolute stack slots.

use std::cell::RefCell;
use std::rc::Rc;

use super::value::{Closure, LuaFunction, Stub, TableRef, Upval, UpvalRef, Value};
use super::{Proto, Table, Vm, VmError, rt};
use crate::script::lua50::{FIELDS_PER_FLUSH, Instr, MAXSTACK, OpCode};

/// `__index` chains longer than this are an error (as in Lua's `MAXTAGLOOP`).
const MAX_TAG_LOOP: usize = 100;

/// Results returned by a call to a stub (when its first argument is not a table).
const STUB_RESULTS: usize = 4;

#[derive(Clone, Copy)]
enum Arith {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
}

fn jump(pc: usize, sbx: i32) -> usize {
    (pc as i64 + i64::from(sbx)).max(0) as usize
}

/// An active Lua call.
pub(crate) struct Frame {
    cl: Rc<Closure>,
    base: usize,
    pc: usize,
    /// End of the values produced by the last multi-result call (absolute).
    top: usize,
    /// Where a pending `CALL` of this frame wants its results: register
    /// (absolute) and `C` (0 = all results).
    ret_to: usize,
    ret_c: usize,
}

/// What an instruction asks the run loop to do next.
enum Flow {
    Next,
    /// Push a frame for a Lua closure; results go to `ra` per `c`.
    Call {
        cl: Rc<Closure>,
        args: Vec<Value>,
        ra: usize,
        c: usize,
    },
    /// Replace the current frame with a call to a Lua closure.
    TailCall {
        cl: Rc<Closure>,
        args: Vec<Value>,
    },
    Return(Vec<Value>),
}

impl Vm {
    /// Call any value: a Lua closure, a native function, a stub, or a
    /// table with a `__call` metamethod.
    pub(crate) fn call_value(&mut self, f: &Value, args: &[Value]) -> Result<Vec<Value>, VmError> {
        match f {
            Value::Function(LuaFunction::Lua(cl)) => self.run_closure(cl.clone(), args),
            Value::Function(LuaFunction::Native(nf)) => {
                self.enter()?;
                let r = self.charge(1).and_then(|()| (nf.f)(self, args));
                self.depth -= 1;
                r
            }
            Value::Stub(s) => {
                self.stub_calls += 1;
                Ok(match args.first() {
                    Some(Value::Table(t)) => vec![Value::Table(t.clone())],
                    // Several results, for `local w, h = ScriptCB_GetSafeScreenInfo()`.
                    _ => vec![Value::Stub(s.child("()")); STUB_RESULTS],
                })
            }
            Value::Table(t) => {
                let mm = t.metatable().map(|m| m.get_str("__call")).unwrap_or_default();
                if mm.is_nil() {
                    return Err(rt("attempt to call a table value"));
                }
                let mut full = Vec::with_capacity(args.len() + 1);
                full.push(f.clone());
                full.extend_from_slice(args);
                self.enter()?;
                let r = self.call_value(&mm, &full);
                self.depth -= 1;
                r
            }
            other => Err(rt(format!("attempt to call a {} value", other.type_name()))),
        }
    }

    fn enter(&mut self) -> Result<(), VmError> {
        if self.depth >= self.limits.call_depth {
            return Err(VmError::Depth(self.limits.call_depth));
        }
        self.depth += 1;
        Ok(())
    }

    /// Count `n` instructions against the budget.
    pub(crate) fn charge(&mut self, n: u64) -> Result<(), VmError> {
        self.executed = self.executed.saturating_add(n);
        if self.executed > self.limits.instructions { Err(VmError::Budget(self.limits.instructions)) } else { Ok(()) }
    }

    fn ensure_stack(&mut self, len: usize) -> Result<(), VmError> {
        if len > self.limits.stack {
            return Err(VmError::Stack(self.limits.stack));
        }
        if self.stack.len() < len {
            self.stack.resize(len, Value::Nil);
        }
        Ok(())
    }

    /// Run a Lua closure called from Rust until it returns.
    fn run_closure(&mut self, cl: Rc<Closure>, args: &[Value]) -> Result<Vec<Value>, VmError> {
        if self.native_depth >= self.limits.native_depth {
            return Err(VmError::NativeDepth(self.limits.native_depth));
        }
        self.native_depth += 1;
        let entry = self.frames.len();
        let base = self.stack.len();
        let r = self.push_frame(cl, base, args).and_then(|()| self.execute(entry));
        if r.is_err() {
            // Unwind every frame this run pushed.
            self.depth -= self.frames.len() - entry;
            self.frames.truncate(entry);
            self.close_upvals(base);
            self.stack.truncate(base);
        }
        self.native_depth -= 1;
        r
    }

    /// Set up registers and push a frame for `cl` at `base`.
    fn push_frame(&mut self, cl: Rc<Closure>, base: usize, args: &[Value]) -> Result<(), VmError> {
        self.enter()?;
        let p = &cl.proto;
        if let Err(e) = self.ensure_stack(base + p.max_stack.max(p.num_params + 1)) {
            self.depth -= 1;
            return Err(e);
        }
        for i in 0..p.num_params {
            self.stack[base + i] = args.get(i).cloned().unwrap_or_default();
        }
        if p.is_vararg {
            // Lua 5.0: extra arguments go into the local table `arg`, with `n`.
            let extra = args.get(p.num_params..).unwrap_or(&[]).to_vec();
            let n = extra.len();
            let t = TableRef::from_table(Table::from_values(extra));
            t.set_str("n", Value::Number(n as f32));
            self.stack[base + p.num_params] = Value::Table(t);
        }
        self.frames.push(Frame { cl, base, pc: 0, top: base, ret_to: 0, ret_c: 0 });
        Ok(())
    }

    /// Pop the innermost frame, closing its upvalues and freeing its registers.
    fn pop_frame(&mut self) {
        if let Some(f) = self.frames.pop() {
            self.depth -= 1;
            self.close_upvals(f.base);
            self.stack.truncate(f.base);
        }
    }

    /// Run frames until the one at index `entry` returns.
    fn execute(&mut self, entry: usize) -> Result<Vec<Value>, VmError> {
        loop {
            let Some(f) = self.frames.last() else { return Ok(Vec::new()) };
            let (cl, base, mut pc, mut top) = (f.cl.clone(), f.base, f.pc, f.top);
            let p = cl.proto.clone();
            let flow = loop {
                let Some(&i) = p.code.get(pc) else { break Flow::Return(Vec::new()) };
                pc += 1;
                let at = pc;
                self.charge(1)?;
                match self.step(&cl, &p, base, &mut pc, &mut top, i) {
                    Ok(Flow::Next) => {}
                    Ok(flow) => break flow,
                    Err(e) => return Err(e.located(|| format!("{} [{at}]", p.name))),
                }
            };
            let here = || format!("{} [{pc}]", p.name);
            match flow {
                Flow::Next => {}
                Flow::Call { cl: callee, args, ra, c } => {
                    if let Some(f) = self.frames.last_mut() {
                        f.pc = pc;
                        f.top = top;
                        f.ret_to = ra;
                        f.ret_c = c;
                    }
                    let callee_base = self.stack.len();
                    self.push_frame(callee, callee_base, &args).map_err(|e| e.located(here))?;
                }
                Flow::TailCall { cl: callee, args } => {
                    self.pop_frame();
                    self.push_frame(callee, base, &args).map_err(|e| e.located(here))?;
                }
                Flow::Return(vals) => {
                    self.pop_frame();
                    if self.frames.len() <= entry {
                        return Ok(vals);
                    }
                    let (ra, c) = match self.frames.last() {
                        Some(f) => (f.ret_to, f.ret_c),
                        None => return Ok(vals),
                    };
                    let new_top = self.deliver(vals, ra, c)?;
                    if let (Some(f), Some(t)) = (self.frames.last_mut(), new_top) {
                        f.top = t;
                    }
                }
            }
        }
    }

    /// Store call results at `ra` as `CALL ... C` wants them; returns the
    /// new `top` for a multi-result call (`C == 0`).
    fn deliver(&mut self, res: Vec<Value>, ra: usize, c: usize) -> Result<Option<usize>, VmError> {
        if c == 0 {
            let n = res.len();
            self.ensure_stack(ra + n)?;
            for (k, v) in res.into_iter().enumerate() {
                self.stack[ra + k] = v;
            }
            Ok(Some(ra + n))
        } else {
            let mut res = res.into_iter();
            for k in 0..c - 1 {
                self.set_reg(ra + k, res.next().unwrap_or_default())?;
            }
            Ok(None)
        }
    }

    fn reg(&self, idx: usize) -> Value {
        self.stack.get(idx).cloned().unwrap_or_default()
    }

    fn set_reg(&mut self, idx: usize, v: Value) -> Result<(), VmError> {
        self.ensure_stack(idx + 1)?;
        self.stack[idx] = v;
        Ok(())
    }

    fn rk(&self, p: &Proto, base: usize, x: u32) -> Value {
        if x >= MAXSTACK {
            p.k.get((x - MAXSTACK) as usize).cloned().unwrap_or_default()
        } else {
            self.reg(base + x as usize)
        }
    }

    /// Execute one instruction.
    fn step(
        &mut self,
        cl: &Rc<Closure>,
        p: &Proto,
        base: usize,
        pc: &mut usize,
        top: &mut usize,
        i: Instr,
    ) -> Result<Flow, VmError> {
        let ra = base + i.a as usize;
        let b = i.b as usize;
        let c = i.c as usize;
        match i.op {
            OpCode::Move => self.set_reg(ra, self.reg(base + b))?,
            OpCode::LoadK => self.set_reg(ra, p.k.get(i.bx() as usize).cloned().unwrap_or_default())?,
            OpCode::LoadBool => {
                self.set_reg(ra, Value::Bool(b != 0))?;
                if c != 0 {
                    *pc += 1;
                }
            }
            OpCode::LoadNil => {
                for r in ra..=base + b {
                    self.set_reg(r, Value::Nil)?;
                }
            }
            OpCode::GetUpval => self.set_reg(ra, self.get_upval(cl, b))?,
            OpCode::GetGlobal => {
                let name = p.k.get(i.bx() as usize).cloned().unwrap_or_default();
                let v = self.get_global(&name);
                self.set_reg(ra, v)?;
            }
            OpCode::GetTable => {
                let t = self.reg(base + b);
                let v = self.get_index(&t, &self.rk(p, base, i.c))?;
                self.set_reg(ra, v)?;
            }
            OpCode::SetGlobal => {
                let name = p.k.get(i.bx() as usize).cloned().unwrap_or_default();
                self.set_global_value(name, self.reg(ra))?;
            }
            OpCode::SetUpval => self.set_upval(cl, b, self.reg(ra))?,
            OpCode::SetTable => {
                let t = self.reg(ra);
                self.set_index(&t, self.rk(p, base, i.b), self.rk(p, base, i.c))?;
            }
            OpCode::NewTable => self.set_reg(ra, Value::Table(TableRef::new()))?,
            OpCode::SelfOp => {
                let obj = self.reg(base + b);
                let f = self.get_index(&obj, &self.rk(p, base, i.c))?;
                self.set_reg(ra + 1, obj)?;
                self.set_reg(ra, f)?;
            }
            OpCode::Add | OpCode::Sub | OpCode::Mul | OpCode::Div | OpCode::Pow => {
                let op = match i.op {
                    OpCode::Add => Arith::Add,
                    OpCode::Sub => Arith::Sub,
                    OpCode::Mul => Arith::Mul,
                    OpCode::Div => Arith::Div,
                    _ => Arith::Pow,
                };
                let v = arith(op, &self.rk(p, base, i.b), &self.rk(p, base, i.c))?;
                self.set_reg(ra, v)?;
            }
            OpCode::Unm => {
                let x = self.reg(base + b);
                let v = match (x.to_number(), &x) {
                    (Some(n), _) => Value::Number(-n),
                    (None, Value::Stub(s)) => Value::Stub(s.child("(-)")),
                    _ => return Err(rt(format!("attempt to perform arithmetic on a {} value", x.type_name()))),
                };
                self.set_reg(ra, v)?;
            }
            OpCode::Not => self.set_reg(ra, Value::Bool(!self.reg(base + b).truthy()))?,
            OpCode::Concat => {
                let vals: Vec<Value> = (b..=c).map(|r| self.reg(base + r)).collect();
                self.set_reg(ra, concat(&vals)?)?;
            }
            OpCode::Jmp => *pc = jump(*pc, i.sbx()),
            OpCode::Eq | OpCode::Lt | OpCode::Le => {
                let (x, y) = (self.rk(p, base, i.b), self.rk(p, base, i.c));
                let res = match i.op {
                    OpCode::Eq => x.raw_eq(&y),
                    OpCode::Lt => less_than(&x, &y)?,
                    _ => less_equal(&x, &y)?,
                };
                // The next instruction is the JMP taken when the test holds.
                if res != (i.a != 0) {
                    *pc += 1;
                }
            }
            OpCode::Test => {
                let v = self.reg(base + b);
                if !v.truthy() == (c != 0) {
                    *pc += 1;
                } else {
                    self.set_reg(ra, v)?;
                }
            }
            OpCode::Call | OpCode::TailCall => {
                let f = self.reg(ra);
                let nargs = if b == 0 { top.saturating_sub(ra + 1) } else { b - 1 };
                let args: Vec<Value> = (0..nargs).map(|k| self.reg(ra + 1 + k)).collect();
                if let Value::Function(LuaFunction::Lua(cl)) = f {
                    return Ok(if i.op == OpCode::TailCall {
                        Flow::TailCall { cl, args }
                    } else {
                        Flow::Call { cl, args, ra, c }
                    });
                }
                let res = self.call_value(&f, &args)?;
                if i.op == OpCode::TailCall {
                    return Ok(Flow::Return(res));
                }
                if let Some(t) = self.deliver(res, ra, c)? {
                    *top = t;
                }
            }
            OpCode::Return => {
                let n = if b == 0 { top.saturating_sub(ra) } else { b - 1 };
                return Ok(Flow::Return((0..n).map(|k| self.reg(ra + k)).collect()));
            }
            OpCode::ForLoop => {
                let Value::Number(idx) = self.reg(ra) else {
                    return Err(rt("`for' initial value must be a number"));
                };
                let limit = self.reg(ra + 1).to_number().ok_or_else(|| rt("`for' limit must be a number"))?;
                let step = self.reg(ra + 2).to_number().ok_or_else(|| rt("`for' step must be a number"))?;
                let idx = idx + step;
                if if step > 0.0 { idx <= limit } else { idx >= limit } {
                    *pc = jump(*pc, i.sbx());
                    self.set_reg(ra, Value::Number(idx))?;
                }
            }
            OpCode::TForLoop => {
                let f = self.reg(ra);
                let res = self.call_value(&f, &[self.reg(ra + 1), self.reg(ra + 2)])?;
                let mut res = res.into_iter();
                for k in 0..=c {
                    self.set_reg(ra + 2 + k, res.next().unwrap_or_default())?;
                }
                if self.reg(ra + 2).is_nil() {
                    // Skip the JMP back: the loop is over.
                    *pc += 1;
                }
            }
            OpCode::TForPrep => {
                // Lua 5.0 compatibility: `for k, v in t do` means `in next, t`.
                if let Value::Table(_) = self.reg(ra) {
                    self.set_reg(ra + 1, self.reg(ra))?;
                    self.set_reg(ra, self.globals.get_str("next"))?;
                }
                *pc = jump(*pc, i.sbx());
            }
            OpCode::SetList | OpCode::SetListO => {
                let Value::Table(t) = self.reg(ra) else {
                    return Err(rt("SETLIST on a non-table"));
                };
                let bx = i.bx() as usize;
                let fpf = FIELDS_PER_FLUSH as usize;
                let n = if i.op == OpCode::SetList { bx % fpf + 1 } else { top.saturating_sub(ra + 1) };
                let first = bx - bx % fpf;
                for j in 1..=n {
                    t.set(Value::Number((first + j) as f32), self.reg(ra + j))?;
                }
            }
            OpCode::Close => self.close_upvals(ra),
            OpCode::Closure => {
                let sub = p.protos.get(i.bx() as usize).cloned().ok_or_else(|| rt("bad prototype index"))?;
                let mut upvals = Vec::with_capacity(sub.nups);
                for _ in 0..sub.nups {
                    let Some(&pi) = p.code.get(*pc) else {
                        return Err(rt("closure upvalue list runs off the code"));
                    };
                    *pc += 1;
                    let uv = match pi.op {
                        OpCode::Move => self.find_upval(base + pi.b as usize),
                        OpCode::GetUpval => {
                            cl.upvals.get(pi.b as usize).cloned().ok_or_else(|| rt("bad upvalue index"))?
                        }
                        op => return Err(rt(format!("bad closure pseudo-op {}", op.name()))),
                    };
                    upvals.push(uv);
                }
                self.set_reg(ra, Value::Function(LuaFunction::Lua(Rc::new(Closure { proto: sub, upvals }))))?;
            }
        }
        Ok(Flow::Next)
    }

    fn get_upval(&self, cl: &Closure, b: usize) -> Value {
        let Some(uv) = cl.upvals.get(b) else { return Value::Nil };
        match &*uv.borrow() {
            Upval::Open(i) => self.reg(*i),
            Upval::Closed(v) => v.clone(),
        }
    }

    fn set_upval(&mut self, cl: &Closure, b: usize, v: Value) -> Result<(), VmError> {
        let Some(uv) = cl.upvals.get(b) else { return Err(rt("bad upvalue index")) };
        let open = match &*uv.borrow() {
            Upval::Open(i) => Some(*i),
            Upval::Closed(_) => None,
        };
        match open {
            Some(i) => self.set_reg(i, v)?,
            None => *uv.borrow_mut() = Upval::Closed(v),
        }
        Ok(())
    }

    fn find_upval(&mut self, idx: usize) -> UpvalRef {
        match self.open_upvals.binary_search_by_key(&idx, |(i, _)| *i) {
            Ok(j) => self.open_upvals[j].1.clone(),
            Err(j) => {
                let uv = Rc::new(RefCell::new(Upval::Open(idx)));
                self.open_upvals.insert(j, (idx, uv.clone()));
                uv
            }
        }
    }

    /// Close every open upvalue at or above stack slot `level`.
    pub(crate) fn close_upvals(&mut self, level: usize) {
        let j = self.open_upvals.partition_point(|(i, _)| *i < level);
        for (idx, uv) in self.open_upvals.drain(j..) {
            let v = self.stack.get(idx).cloned().unwrap_or_default();
            *uv.borrow_mut() = Upval::Closed(v);
        }
    }

    fn get_global(&self, name: &Value) -> Value {
        let v = self.globals.get(name);
        if v.is_nil()
            && self.stub_globals
            && let Value::Str(s) = name
            && !self.assigned.contains(s)
        {
            return Value::Stub(Stub::new(&s.to_str_lossy()));
        }
        v
    }

    fn set_global_value(&mut self, name: Value, v: Value) -> Result<(), VmError> {
        if let Value::Str(s) = &name {
            self.assigned.insert(s.clone());
        }
        self.globals.set(name, v)
    }

    /// `obj[key]`: raw get, then `__index` (table or function); stubs
    /// index to stubs.
    pub(crate) fn get_index(&mut self, obj: &Value, key: &Value) -> Result<Value, VmError> {
        let mut obj = obj.clone();
        for _ in 0..MAX_TAG_LOOP {
            match &obj {
                Value::Table(t) => {
                    let v = t.get(key);
                    if !v.is_nil() {
                        return Ok(v);
                    }
                    let h = t.metatable().map(|m| m.get_str("__index")).unwrap_or_default();
                    match h {
                        Value::Nil => return Ok(Value::Nil),
                        Value::Function(_) => {
                            let r = self.call_value(&h, &[obj.clone(), key.clone()])?;
                            return Ok(r.into_iter().next().unwrap_or_default());
                        }
                        next => obj = next,
                    }
                }
                Value::Stub(s) => {
                    let suffix = match key {
                        Value::Str(k) => format!(".{}", k.to_str_lossy()),
                        k => format!("[{}]", k.to_display()),
                    };
                    return Ok(Value::Stub(s.child(&suffix)));
                }
                other => {
                    return Err(rt(format!("attempt to index a {} value", other.type_name())));
                }
            }
        }
        Err(rt("loop in gettable"))
    }

    /// `obj[key] = v`: raw set on tables (no `__newindex`); ignored on stubs.
    pub(crate) fn set_index(&mut self, obj: &Value, key: Value, v: Value) -> Result<(), VmError> {
        match obj {
            Value::Table(t) => t.set(key, v),
            Value::Stub(_) => Ok(()),
            other => Err(rt(format!("attempt to index a {} value", other.type_name()))),
        }
    }
}

fn arith(op: Arith, x: &Value, y: &Value) -> Result<Value, VmError> {
    match (x.to_number(), y.to_number()) {
        (Some(a), Some(b)) => Ok(Value::Number(match op {
            Arith::Add => a + b,
            Arith::Sub => a - b,
            Arith::Mul => a * b,
            Arith::Div => a / b,
            Arith::Pow => f64::from(a).powf(f64::from(b)) as f32,
        })),
        _ => {
            if let Value::Stub(s) = x {
                return Ok(Value::Stub(s.child("(arith)")));
            }
            if let Value::Stub(s) = y {
                return Ok(Value::Stub(s.child("(arith)")));
            }
            let bad = if x.to_number().is_none() { x } else { y };
            Err(rt(format!("attempt to perform arithmetic on a {} value", bad.type_name())))
        }
    }
}

/// `CONCAT` of strings and numbers; any stub operand gives a stub.
pub(crate) fn concat(vals: &[Value]) -> Result<Value, VmError> {
    if let Some(Value::Stub(s)) = vals.iter().find(|v| matches!(v, Value::Stub(_))) {
        return Ok(Value::Stub(s.child("(..)")));
    }
    let mut out = Vec::new();
    for v in vals {
        match v.concat_bytes() {
            Some(b) => out.extend_from_slice(&b),
            None => return Err(rt(format!("attempt to concatenate a {} value", v.type_name()))),
        }
        if out.len() > super::stdlib::MAX_STRING {
            return Err(rt("resulting string too large"));
        }
    }
    Ok(Value::str(out))
}

fn compare_error(x: &Value, y: &Value) -> VmError {
    let (a, b) = (x.type_name(), y.type_name());
    if a == b {
        rt(format!("attempt to compare two {a} values"))
    } else {
        rt(format!("attempt to compare {a} with {b}"))
    }
}

/// `x < y` for two numbers or two strings (byte order).
pub(crate) fn less_than(x: &Value, y: &Value) -> Result<bool, VmError> {
    match (x, y) {
        (Value::Number(a), Value::Number(b)) => Ok(a < b),
        (Value::Str(a), Value::Str(b)) => Ok(a.as_bytes() < b.as_bytes()),
        _ => Err(compare_error(x, y)),
    }
}

fn less_equal(x: &Value, y: &Value) -> Result<bool, VmError> {
    match (x, y) {
        (Value::Number(a), Value::Number(b)) => Ok(a <= b),
        (Value::Str(a), Value::Str(b)) => Ok(a.as_bytes() <= b.as_bytes()),
        _ => Err(compare_error(x, y)),
    }
}
