//! Runtime values of the interpreter.

use std::borrow::Cow;
use std::cell::{Ref, RefCell, RefMut};
use std::fmt;
use std::rc::Rc;

use super::table::Table;
use super::{Proto, Vm, VmError};
use crate::script::lua50::format_number;

/// A Lua value.
///
/// Reference types (tables, functions, stubs) compare by identity. Tables
/// are reference counted without a cycle collector: a table that refers to
/// itself is freed only when the process ends, which is fine for the short
/// script runs this interpreter is meant for.
#[derive(Clone, Default)]
pub enum Value {
    #[default]
    Nil,
    Bool(bool),
    /// The game's Lua uses 32-bit floats for every number.
    Number(f32),
    Str(LuaStr),
    Table(TableRef),
    Function(LuaFunction),
    /// A permissive stand-in for an engine value the script expects but the
    /// interpreter does not provide (see the module docs of [`super`]).
    Stub(Stub),
}

impl Value {
    /// A string value.
    pub fn str(s: impl Into<LuaStr>) -> Value {
        Value::Str(s.into())
    }

    /// Lua truthiness: everything but `nil` and `false` is true.
    pub fn truthy(&self) -> bool {
        !matches!(self, Value::Nil | Value::Bool(false))
    }

    pub fn is_nil(&self) -> bool {
        matches!(self, Value::Nil)
    }

    /// The name `type()` returns. Stubs report `"userdata"`, like the engine
    /// objects they stand in for.
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Nil => "nil",
            Value::Bool(_) => "boolean",
            Value::Number(_) => "number",
            Value::Str(_) => "string",
            Value::Table(_) => "table",
            Value::Function(_) => "function",
            Value::Stub(_) => "userdata",
        }
    }

    /// The number, without string coercion.
    pub fn as_number(&self) -> Option<f32> {
        match self {
            Value::Number(n) => Some(*n),
            _ => None,
        }
    }

    /// The number, converting numeric strings as Lua arithmetic does.
    pub fn to_number(&self) -> Option<f32> {
        match self {
            Value::Number(n) => Some(*n),
            Value::Str(s) => parse_number(s.as_bytes()),
            _ => None,
        }
    }

    /// The string as UTF-8, if this is a string holding valid UTF-8.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => s.as_str(),
            _ => None,
        }
    }

    pub fn as_table(&self) -> Option<&TableRef> {
        match self {
            Value::Table(t) => Some(t),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Raw equality (`rawequal`): numbers by value, strings by content,
    /// everything else by identity.
    pub fn raw_eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Nil, Value::Nil) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Number(a), Value::Number(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Table(a), Value::Table(b)) => a.ptr_eq(b),
            (Value::Function(a), Value::Function(b)) => a.ptr_eq(b),
            (Value::Stub(a), Value::Stub(b)) => Rc::ptr_eq(&a.0, &b.0),
            _ => false,
        }
    }

    /// What `tostring` returns. Numbers use [`format_number`]; reference
    /// types print their kind and address.
    pub fn to_display(&self) -> String {
        match self {
            Value::Nil => "nil".into(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => format_number(*n),
            Value::Str(s) => s.to_str_lossy().into_owned(),
            Value::Table(t) => format!("table: {:p}", Rc::as_ptr(&t.0)),
            Value::Function(f) => format!("function: {:p}", f.addr()),
            Value::Stub(s) => format!("stub: {}", s.name()),
        }
    }

    /// The bytes CONCAT uses for a string or number operand.
    pub(crate) fn concat_bytes(&self) -> Option<Cow<'_, [u8]>> {
        match self {
            Value::Str(s) => Some(Cow::Borrowed(s.as_bytes())),
            Value::Number(n) => Some(Cow::Owned(format_number(*n).into_bytes())),
            _ => None,
        }
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Str(s) => write!(f, "{:?}", s.to_str_lossy()),
            other => f.write_str(&other.to_display()),
        }
    }
}

impl From<f32> for Value {
    fn from(n: f32) -> Self {
        Value::Number(n)
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Bool(b)
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Str(s.into())
    }
}

impl From<TableRef> for Value {
    fn from(t: TableRef) -> Self {
        Value::Table(t)
    }
}

/// Parse a number the way Lua 5.0 converts strings (`strtod` plus
/// surrounding whitespace; `0x` hex integers are accepted).
pub(crate) fn parse_number(b: &[u8]) -> Option<f32> {
    let s = std::str::from_utf8(b).ok()?.trim();
    if s.is_empty() {
        return None;
    }
    let (neg, body) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    if let Some(hex) = body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
        let v = u64::from_str_radix(hex, 16).ok()? as f64;
        return Some(if neg { -v } else { v } as f32);
    }
    // Rust accepts "inf"/"nan" spellings that strtod also accepts; refuse
    // anything that does not start like a decimal number.
    if !body.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None;
    }
    s.parse::<f64>().ok().map(|v| v as f32)
}

/// An immutable Lua string (raw bytes, not necessarily UTF-8).
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LuaStr(Rc<[u8]>);

impl LuaStr {
    pub fn new(bytes: &[u8]) -> Self {
        LuaStr(Rc::from(bytes))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// The string, if it is valid UTF-8.
    pub fn as_str(&self) -> Option<&str> {
        std::str::from_utf8(&self.0).ok()
    }

    /// The string with invalid UTF-8 replaced.
    pub fn to_str_lossy(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.0)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<&str> for LuaStr {
    fn from(s: &str) -> Self {
        LuaStr::new(s.as_bytes())
    }
}

impl From<String> for LuaStr {
    fn from(s: String) -> Self {
        LuaStr(Rc::from(s.into_bytes()))
    }
}

impl From<Vec<u8>> for LuaStr {
    fn from(b: Vec<u8>) -> Self {
        LuaStr(Rc::from(b))
    }
}

impl From<&[u8]> for LuaStr {
    fn from(b: &[u8]) -> Self {
        LuaStr::new(b)
    }
}

impl fmt::Debug for LuaStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.to_str_lossy())
    }
}

/// A shared, mutable table.
#[derive(Clone, Default)]
pub struct TableRef(pub(crate) Rc<RefCell<Table>>);

impl TableRef {
    /// A new empty table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Wrap a table built in Rust.
    pub fn from_table(t: Table) -> Self {
        TableRef(Rc::new(RefCell::new(t)))
    }

    pub fn borrow(&self) -> Ref<'_, Table> {
        self.0.borrow()
    }

    pub fn borrow_mut(&self) -> RefMut<'_, Table> {
        self.0.borrow_mut()
    }

    /// Same table (identity, not contents).
    pub fn ptr_eq(&self, other: &TableRef) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// Raw read (`rawget`), no metamethods.
    pub fn get(&self, key: &Value) -> Value {
        self.0.borrow().get(key)
    }

    /// Raw read of a string key.
    pub fn get_str(&self, key: &str) -> Value {
        self.0.borrow().get(&Value::str(key))
    }

    /// Raw read of an integer key.
    pub fn get_int(&self, key: i64) -> Value {
        self.0.borrow().get(&Value::Number(key as f32))
    }

    /// Raw write (`rawset`). Fails for a `nil` or NaN key.
    pub fn set(&self, key: Value, value: Value) -> Result<(), VmError> {
        self.0.borrow_mut().set(key, value)
    }

    /// Raw write of a string key (never fails).
    pub fn set_str(&self, key: &str, value: Value) {
        // A string key is always valid.
        let _ = self.0.borrow_mut().set(Value::str(key), value);
    }

    /// `table.getn` (Lua 5.0 rules, see [`Table::getn`]).
    pub fn getn(&self) -> usize {
        self.0.borrow().getn()
    }

    /// Snapshot of every non-nil entry in `pairs` order (see [`Table::pairs`]).
    pub fn pairs(&self) -> Vec<(Value, Value)> {
        self.0.borrow().pairs()
    }

    /// `t[1] .. t[getn(t)]`.
    pub fn sequence(&self) -> Vec<Value> {
        let t = self.0.borrow();
        (1..=t.getn()).map(|i| t.get(&Value::Number(i as f32))).collect()
    }

    pub fn metatable(&self) -> Option<TableRef> {
        self.0.borrow().meta.clone()
    }

    pub fn set_metatable(&self, meta: Option<TableRef>) {
        self.0.borrow_mut().meta = meta;
    }
}

impl fmt::Debug for TableRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "table: {:p}", Rc::as_ptr(&self.0))
    }
}

/// A callable function: a Lua closure or a native one.
#[derive(Clone)]
pub enum LuaFunction {
    Lua(Rc<Closure>),
    Native(Rc<NativeFn>),
}

impl LuaFunction {
    pub fn ptr_eq(&self, other: &LuaFunction) -> bool {
        match (self, other) {
            (LuaFunction::Lua(a), LuaFunction::Lua(b)) => Rc::ptr_eq(a, b),
            (LuaFunction::Native(a), LuaFunction::Native(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }

    fn addr(&self) -> *const () {
        match self {
            LuaFunction::Lua(c) => Rc::as_ptr(c) as *const (),
            LuaFunction::Native(n) => Rc::as_ptr(n) as *const (),
        }
    }
}

/// A Lua closure: a prototype plus its captured upvalues.
pub struct Closure {
    pub(crate) proto: Rc<Proto>,
    pub(crate) upvals: Vec<UpvalRef>,
}

impl Closure {
    /// Name of the prototype (`<chunk>:main/0/1`, the path the
    /// disassembler prints).
    pub fn name(&self) -> &str {
        &self.proto.name
    }
}

/// Signature of a native function: arguments in, results out.
pub type NativeImpl = dyn Fn(&mut Vm, &[Value]) -> Result<Vec<Value>, VmError>;

/// A function implemented in Rust.
pub struct NativeFn {
    pub name: String,
    pub(crate) f: Box<NativeImpl>,
}

impl NativeFn {
    pub fn new(
        name: impl Into<String>,
        f: impl Fn(&mut Vm, &[Value]) -> Result<Vec<Value>, VmError> + 'static,
    ) -> Self {
        NativeFn { name: name.into(), f: Box::new(f) }
    }
}

/// An upvalue: open while the variable still lives in a register of a
/// running function (absolute stack index), closed once that function
/// returns or a `CLOSE` runs.
pub(crate) enum Upval {
    Open(usize),
    Closed(Value),
}

pub(crate) type UpvalRef = Rc<RefCell<Upval>>;

/// The permissive value returned for unknown globals.
///
/// It can be called (returning its first argument if that is a table, else
/// four stubs, so `local w, h = ScriptCB_GetSafeScreenInfo()` gets values),
/// indexed (another stub), assigned into (ignored), used in
/// arithmetic and concatenation (another stub) and compared for identity.
/// Ordering comparisons and numeric `for` loops on a stub are errors. The
/// name records how it was reached, e.g. `ScriptCB_GetFoo().bar`.
#[derive(Clone)]
pub struct Stub(pub(crate) Rc<str>);

/// Stub names stop growing past this many bytes.
const MAX_STUB_NAME: usize = 120;

impl Stub {
    pub fn new(name: &str) -> Self {
        Stub(Rc::from(name))
    }

    pub fn name(&self) -> &str {
        &self.0
    }

    /// A stub named `self` + `suffix` (capped in length).
    pub(crate) fn child(&self, suffix: &str) -> Stub {
        if self.0.len() >= MAX_STUB_NAME {
            return self.clone();
        }
        let mut s = String::with_capacity(self.0.len() + suffix.len());
        s.push_str(&self.0);
        for c in suffix.chars() {
            if s.len() >= MAX_STUB_NAME {
                break;
            }
            s.push(c);
        }
        Stub(Rc::from(s))
    }
}

impl fmt::Debug for Stub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "stub({})", self.0)
    }
}
