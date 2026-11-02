//! A small Lua 5.0 interpreter for the game's precompiled scripts.
//!
//! It runs chunks parsed by [`lua50`] (32-bit float numbers,
//! constants indexed from 128) with stock Lua 5.0 semantics for every
//! opcode: upvalues and closures (`CLOSURE` with its `MOVE`/`GETUPVAL`
//! pseudo-ops, `CLOSE`), `SELF`, `CONCAT`, comparisons, `TEST`, `FORLOOP`,
//! `TFORLOOP`/`TFORPREP`, `SETLIST`/`SETLISTO`, `TAILCALL`, and 5.0 varargs
//! (extra arguments packed into the `arg` table with field `n`).
//!
//! It exists to read data out of the shell scripts (Galactic Conquest
//! rules), not to emulate the engine, so:
//!
//! * **Unknown globals** (never assigned, not provided) read as a
//!   [`Stub`]: a permissive value that can be called, indexed, assigned
//!   into, concatenated and used in arithmetic without error. Calling a
//!   stub returns its first argument when that is a table, so constructors
//!   such as `NewIFShellScreen(t)` and `AddIFScreen(t, name)` hand the
//!   screen table back and screens keep their fields; otherwise it returns
//!   four stubs (for multiple assignment). `pairs`/`ipairs` over a stub
//!   iterate nothing; `math` functions and `unpack` given a stub return
//!   stubs. A global explicitly
//!   set to `nil` reads as `nil`. Stubs can be turned off
//!   ([`Vm::set_stub_globals`]).
//! * `DeleteEntity(name)` is recorded ([`Vm::deleted_entities`]); `print`
//!   is captured ([`Vm::printed`]).
//! * Metatables support `__index` (table or function) and `__call`; other
//!   metamethods are ignored. `^` computes `powf` directly (Lua 5.0 routes
//!   it through the global `__pow`, which the math library sets to the same
//!   thing).
//! * Numbers convert to strings with
//!   [`format_number`](super::lua50::format_number) (integers without a
//!   fraction, others with the shortest round-tripping digits).
//! * Table iteration order is documented on [`Table`].
//! * `math.random` draws from an injectable [`RandomSource`] (deterministic
//!   [`SeededRandom`] by default).
//!
//! A run is bounded by an instruction budget, a call depth limit, a limit
//! on nested native-to-Lua re-entries and a stack size limit ([`Limits`]),
//! and no string may grow past 16 MiB (`..`, `string.rep`, `string.format`,
//! `table.concat`); exceeding any is an error, never a hang, a panic or a
//! stack overflow.
//! Lua-to-Lua calls do not recurse on the Rust stack (the interpreter keeps
//! its own frame stack); only calls made from Rust (natives, `__index`
//! functions, generic `for` iterators written in Lua) re-enter it.
//!
//! The standard library subset: `pairs ipairs next type tostring tonumber
//! unpack setmetatable getmetatable rawget rawset rawequal print assert
//! error`, `table.getn setn insert remove concat sort`, `string.find sub
//! len lower upper format rep byte char`, `math.random randomseed floor
//! ceil min max abs sqrt sin cos tan asin acos atan atan2 exp log log10
//! pow mod deg rad pi`.

mod interp;
pub mod pattern;
mod stdlib;
mod table;
mod value;

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

pub use table::Table;
pub use value::{Closure, LuaFunction, LuaStr, NativeFn, NativeImpl, Stub, TableRef, Value};

use super::lua50::{self, Constant, Function, Instr, LuaError};
use value::{Upval, UpvalRef};

/// Errors from loading or running a chunk.
#[derive(Debug, thiserror::Error)]
pub enum VmError {
    /// The chunk failed validation.
    #[error("invalid chunk: {0}")]
    Chunk(#[from] LuaError),
    /// A Lua runtime error (`attempt to call a nil value`, `error(...)`).
    /// `location` names the innermost Lua function and instruction (1-based,
    /// as the disassembler numbers them).
    #[error("{message}{}", .location.as_ref().map(|l| format!(" (at {l})")).unwrap_or_default())]
    Runtime { message: String, location: Option<String> },
    #[error("instruction budget of {0} exhausted")]
    Budget(u64),
    #[error("call depth limit of {0} exceeded")]
    Depth(usize),
    #[error("native re-entry limit of {0} exceeded")]
    NativeDepth(usize),
    #[error("stack limit of {0} values exceeded")]
    Stack(usize),
}

impl VmError {
    /// Attach a location to a runtime error that has none yet.
    fn located(self, at: impl FnOnce() -> String) -> VmError {
        match self {
            VmError::Runtime { message, location: None } => VmError::Runtime { message, location: Some(at()) },
            e => e,
        }
    }
}

/// A runtime error without location.
pub(crate) fn rt(msg: impl Into<String>) -> VmError {
    VmError::Runtime { message: msg.into(), location: None }
}

/// Resource limits for a [`Vm`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Instructions (plus one per native call) allowed in total until
    /// [`Vm::set_limits`] resets the count.
    pub instructions: u64,
    /// Nested calls (Lua and native) allowed at once.
    pub call_depth: usize,
    /// Nested entries into the interpreter from Rust (a native or
    /// metamethod calling back into Lua) allowed at once. Each one uses
    /// Rust stack; plain Lua calls do not.
    pub native_depth: usize,
    /// Values allowed on the register stack at once.
    pub stack: usize,
}

impl Default for Limits {
    /// 50 million instructions, call depth 200, 30 native re-entries, one
    /// million stack values.
    fn default() -> Self {
        Limits { instructions: 50_000_000, call_depth: 200, native_depth: 30, stack: 1 << 20 }
    }
}

/// Source of `math.random` numbers.
pub trait RandomSource {
    /// A number in `[0, 1)`.
    fn next_unit(&mut self) -> f64;
    /// `math.randomseed(seed)`; ignored by default.
    fn seed(&mut self, _seed: f64) {}
}

/// Deterministic default [`RandomSource`] (SplitMix64).
#[derive(Debug, Clone)]
pub struct SeededRandom(u64);

impl SeededRandom {
    pub fn new(seed: u64) -> Self {
        SeededRandom(seed)
    }
}

impl Default for SeededRandom {
    fn default() -> Self {
        SeededRandom(0x5eed_1234_abcd_0001)
    }
}

impl RandomSource for SeededRandom {
    fn next_unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }

    fn seed(&mut self, seed: f64) {
        self.0 = seed.to_bits();
    }
}

/// A function prototype prepared for execution.
pub(crate) struct Proto {
    /// `<chunk>:main/0/1`, the path the disassembler prints.
    pub(crate) name: String,
    pub(crate) code: Vec<Instr>,
    pub(crate) k: Vec<Value>,
    pub(crate) protos: Vec<Rc<Proto>>,
    pub(crate) nups: usize,
    pub(crate) num_params: usize,
    pub(crate) is_vararg: bool,
    pub(crate) max_stack: usize,
}

impl Proto {
    fn build(f: &Function, name: String) -> Result<Proto, VmError> {
        let code = f
            .code
            .iter()
            .enumerate()
            .map(|(pc, &w)| {
                Instr::decode(w).ok_or_else(|| {
                    VmError::Chunk(LuaError::BadCode {
                        path: name.clone(),
                        pc,
                        msg: format!("unknown opcode {}", w & 0x3f),
                    })
                })
            })
            .collect::<Result<_, _>>()?;
        let k = f
            .constants
            .iter()
            .map(|c| match c {
                Constant::Nil => Value::Nil,
                Constant::Bool(b) => Value::Bool(*b),
                Constant::Number(n) => Value::Number(*n),
                Constant::String(s) => Value::Str(LuaStr::new(s)),
            })
            .collect();
        let protos = f
            .protos
            .iter()
            .enumerate()
            .map(|(i, p)| Proto::build(p, format!("{name}/{i}")).map(Rc::new))
            .collect::<Result<_, _>>()?;
        Ok(Proto {
            name,
            code,
            k,
            protos,
            nups: usize::from(f.nups),
            num_params: usize::from(f.num_params),
            is_vararg: f.is_vararg != 0,
            max_stack: usize::from(f.max_stack),
        })
    }
}

/// A Lua 5.0 virtual machine with one global environment.
pub struct Vm {
    globals: TableRef,
    pub(crate) stack: Vec<Value>,
    /// Open upvalues sorted by stack index.
    pub(crate) open_upvals: Vec<(usize, UpvalRef)>,
    /// Active Lua frames, innermost last.
    pub(crate) frames: Vec<interp::Frame>,
    pub(crate) depth: usize,
    pub(crate) native_depth: usize,
    limits: Limits,
    pub(crate) executed: u64,
    rng: Box<dyn RandomSource>,
    printed: Vec<String>,
    deleted: Vec<String>,
    stub_globals: bool,
    assigned: HashSet<LuaStr>,
    stub_calls: u64,
}

impl Default for Vm {
    fn default() -> Self {
        Self::new()
    }
}

impl Vm {
    /// A VM with the standard library subset, `DeleteEntity`, stub globals
    /// on, default [`Limits`] and a [`SeededRandom`].
    pub fn new() -> Self {
        let mut vm = Vm {
            globals: TableRef::new(),
            stack: Vec::new(),
            open_upvals: Vec::new(),
            frames: Vec::new(),
            depth: 0,
            native_depth: 0,
            limits: Limits::default(),
            executed: 0,
            rng: Box::new(SeededRandom::default()),
            printed: Vec::new(),
            deleted: Vec::new(),
            stub_globals: true,
            assigned: HashSet::new(),
            stub_calls: 0,
        };
        stdlib::install(&mut vm);
        vm
    }

    /// The global table.
    pub fn globals(&self) -> &TableRef {
        &self.globals
    }

    /// Read a global (raw: no stub for unknown names).
    pub fn global(&self, name: &str) -> Value {
        self.globals.get_str(name)
    }

    /// Set a global. Setting `nil` marks the name as assigned, so it no
    /// longer reads as a stub.
    pub fn set_global(&mut self, name: &str, v: Value) {
        self.assigned.insert(LuaStr::from(name));
        self.globals.set_str(name, v);
    }

    /// Register a native function as a global.
    pub fn register(&mut self, name: &str, f: impl Fn(&mut Vm, &[Value]) -> Result<Vec<Value>, VmError> + 'static) {
        let v = native(name, f);
        self.set_global(name, v);
    }

    /// Whether unknown globals read as stubs (default) or as `nil`.
    pub fn set_stub_globals(&mut self, on: bool) {
        self.stub_globals = on;
    }

    /// Replace the limits and reset the instruction count.
    pub fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
        self.executed = 0;
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Instructions executed since the last [`Vm::set_limits`].
    pub fn instructions_executed(&self) -> u64 {
        self.executed
    }

    /// Replace the `math.random` source.
    pub fn set_random(&mut self, rng: Box<dyn RandomSource>) {
        self.rng = rng;
    }

    /// Lines written by `print`, in order.
    pub fn printed(&self) -> &[String] {
        &self.printed
    }

    /// Arguments of every `DeleteEntity` call, in order.
    pub fn deleted_entities(&self) -> &[String] {
        &self.deleted
    }

    /// Return and clear the recorded `DeleteEntity` calls.
    pub fn take_deleted_entities(&mut self) -> Vec<String> {
        std::mem::take(&mut self.deleted)
    }

    /// Number of calls made to stub values.
    pub fn stub_calls(&self) -> u64 {
        self.stub_calls
    }

    /// Validate a parsed function and wrap it as a closure without
    /// upvalues (a chunk's main function has none). `chunk` names it in
    /// errors.
    pub fn load(&mut self, f: &Function, chunk: &str) -> Result<Value, VmError> {
        lua50::validate(f, chunk)?;
        let proto = Rc::new(Proto::build(f, format!("{chunk}:main"))?);
        let upvals = (0..proto.nups).map(|_| Rc::new(RefCell::new(Upval::Closed(Value::Nil)))).collect();
        Ok(Value::Function(LuaFunction::Lua(Rc::new(Closure { proto, upvals }))))
    }

    /// Load and run a chunk's main function; returns its results.
    pub fn exec(&mut self, f: &Function, chunk: &str) -> Result<Vec<Value>, VmError> {
        let main = self.load(f, chunk)?;
        self.call(&main, &[])
    }

    /// Call any value with arguments.
    pub fn call(&mut self, f: &Value, args: &[Value]) -> Result<Vec<Value>, VmError> {
        self.call_value(f, args)
    }

    /// Call the function stored in global `name`.
    pub fn call_global(&mut self, name: &str, args: &[Value]) -> Result<Vec<Value>, VmError> {
        let f = self.global(name);
        if f.is_nil() {
            return Err(rt(format!("global `{name}' is not defined")));
        }
        self.call_value(&f, args)
    }

    /// `obj[key]` with `__index` and stub semantics.
    pub fn index(&mut self, obj: &Value, key: &Value) -> Result<Value, VmError> {
        self.get_index(obj, key)
    }

    /// A new table whose missing fields read as stubs named
    /// `<name>.<field>`: a stand-in for an engine screen table (`this`).
    pub fn stub_table(&mut self, name: &str) -> TableRef {
        let t = TableRef::new();
        let meta = TableRef::new();
        let prefix = name.to_owned();
        meta.set_str(
            "__index",
            native("__index", move |_, args| {
                let key = args.get(1).map(Value::to_display).unwrap_or_default();
                Ok(vec![Value::Stub(Stub::new(&format!("{prefix}.{key}")))])
            }),
        );
        t.set_metatable(Some(meta));
        t
    }

    /// The `math.random` source.
    pub(crate) fn rng(&mut self) -> &mut dyn RandomSource {
        self.rng.as_mut()
    }
}

/// Wrap a Rust closure as a function value.
pub fn native(name: &str, f: impl Fn(&mut Vm, &[Value]) -> Result<Vec<Value>, VmError> + 'static) -> Value {
    Value::Function(LuaFunction::Native(Rc::new(NativeFn::new(name, f))))
}

#[cfg(test)]
mod tests;
