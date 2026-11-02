//! Parser for precompiled Lua 5.0 chunks as Battlefront II stores them.
//!
//! The game's `luac` was built with 32-bit `float` numbers, so the header
//! declares `sizeof(lua_Number) == 4` and the test number is the `f32`
//! `31415926.0`. Everything else follows stock Lua 5.0 (`lundump.c`):
//!
//! ```text
//! header:   "\x1bLua" 0x50 endian sizeof(int) sizeof(size_t) sizeof(Instruction)
//!           SIZE_OP SIZE_A SIZE_B SIZE_C sizeof(lua_Number) test_number
//! function: source:string lineDefined:int nups:u8 numparams:u8 is_vararg:u8
//!           maxstacksize:u8 lineinfo:int[] locvars:{string int int}[]
//!           upvalues:string[] constants:{tag:u8 value}[] protos:function[]
//!           code:u32[]
//! string:   size:size_t bytes[size] (size counts the trailing NUL; 0 = none)
//! ```
//!
//! Constants use the 5.0 tags: `0` nil, `3` number, `4` string. Booleans are
//! never constants in 5.0 (`LOADBOOL` makes them), but tag `1` is accepted.
//!
//! Instructions are 32 bits with the 5.0 field order, low bit first:
//! `OP:6 C:9 B:9 A:8`, `Bx` = `B:C` (18 bits), `sBx = Bx - 131071`. An `RK`
//! operand at or above `MAXSTACK` names constant `x - MAXSTACK`. Stock 5.0
//! uses 250; the game's build uses 128 (verified on the shipped scripts:
//! `SETTABLE 1 131 132` in `ifs_split_map` is `t.movieIntro = nil` with
//! `K3 = "movieIntro"`, `K4 = nil`, and every RK operand of every script is
//! in range under 128, while 250 leaves many registers past `maxstacksize`).

use std::fmt;

/// Errors from parsing or validating a chunk.
#[derive(Debug, thiserror::Error)]
pub enum LuaError {
    #[error("not a Lua chunk (signature {0:02x?})")]
    BadSignature([u8; 4]),
    #[error("unsupported Lua version {0:#04x} (expected 0x50)")]
    BadVersion(u8),
    #[error("unsupported header field {field}: {got} (expected {want})")]
    BadHeader { field: &'static str, got: u8, want: u8 },
    #[error("bad test number {0} (expected 31415926)")]
    BadTestNumber(f32),
    #[error("chunk truncated at offset {0:#x}")]
    Eof(usize),
    #[error("unknown constant tag {tag} at offset {offset:#x}")]
    BadConstant { tag: u8, offset: usize },
    #[error("{what} count {count} at offset {offset:#x} is implausible")]
    BadCount { what: &'static str, count: u32, offset: usize },
    #[error("upvalue name count {names} does not match nups {nups}")]
    UpvalueMismatch { names: usize, nups: u8 },
    #[error("functions nested deeper than {0}")]
    TooDeep(usize),
    #[error("{0} trailing bytes after the main function")]
    Trailing(usize),
    #[error("function {path}: instruction {pc}: {msg}")]
    BadCode { path: String, pc: usize, msg: String },
}

pub type Result<T> = std::result::Result<T, LuaError>;

/// RK operands at or above this index constants (`MAXSTACK`; 128 in the
/// game's Lua build, 250 in stock Lua 5.0).
pub const MAXSTACK: u32 = 128;
/// `LFIELDS_PER_FLUSH` in Lua 5.0, used by `SETLIST`.
pub const FIELDS_PER_FLUSH: u32 = 32;
/// Bias of the signed `sBx` operand (`MAXARG_Bx >> 1`).
pub const SBX_BIAS: i32 = (1 << 17) - 1;

const TEST_NUMBER: f32 = 31_415_926.0;
const MAX_DEPTH: usize = 200;

/// A constant from a function's constant table.
#[derive(Debug, Clone, PartialEq)]
pub enum Constant {
    Nil,
    Bool(bool),
    Number(f32),
    /// Raw bytes; Lua strings need not be UTF-8.
    String(Vec<u8>),
}

impl Constant {
    /// The string value, if this is a string constant holding valid UTF-8.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Constant::String(s) => std::str::from_utf8(s).ok(),
            _ => None,
        }
    }
}

impl fmt::Display for Constant {
    /// Lua source syntax: `nil`, `true`, `12`, `0.5`, `"text"`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Constant::Nil => f.write_str("nil"),
            Constant::Bool(b) => write!(f, "{b}"),
            Constant::Number(n) => f.write_str(&format_number(*n)),
            Constant::String(s) => f.write_str(&quote(s)),
        }
    }
}

/// Format an `f32` the way a Lua source file would spell it: integers
/// without a fraction, others with the shortest round-tripping digits.
pub fn format_number(n: f32) -> String {
    if n.is_finite() && n.fract() == 0.0 && n.abs() < 1e9 {
        format!("{}", n as i64)
    } else if n.is_nan() {
        "(0/0)".into()
    } else if n.is_infinite() {
        if n > 0.0 { "(1/0)".into() } else { "(-1/0)".into() }
    } else if n != 0.0 && (n.abs() >= 1e9 || n.abs() < 1e-4) {
        format!("{n:e}")
    } else {
        format!("{n}")
    }
}

/// Quote bytes as a Lua string literal.
pub fn quote(s: &[u8]) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for &b in s {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x20..=0x7e => out.push(b as char),
            _ => out.push_str(&format!("\\{b:03}")),
        }
    }
    out.push('"');
    out
}

/// A local variable's debug record.
#[derive(Debug, Clone, PartialEq)]
pub struct LocVar {
    pub name: String,
    pub start_pc: u32,
    pub end_pc: u32,
}

/// One function prototype.
#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    /// Source name (`=(none)` in the shipped game: debug info is stripped).
    pub source: Option<String>,
    pub line_defined: u32,
    pub nups: u8,
    pub num_params: u8,
    pub is_vararg: u8,
    pub max_stack: u8,
    pub line_info: Vec<u32>,
    pub locvars: Vec<LocVar>,
    pub upvalue_names: Vec<String>,
    pub constants: Vec<Constant>,
    pub protos: Vec<Function>,
    pub code: Vec<u32>,
}

/// A parsed chunk (the header is fixed, so only the main function remains).
#[derive(Debug, Clone, PartialEq)]
pub struct Chunk {
    pub main: Function,
}

/// The Lua 5.0 opcodes, in `lopcodes.h` order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum OpCode {
    Move,
    LoadK,
    LoadBool,
    LoadNil,
    GetUpval,
    GetGlobal,
    GetTable,
    SetGlobal,
    SetUpval,
    SetTable,
    NewTable,
    SelfOp,
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Unm,
    Not,
    Concat,
    Jmp,
    Eq,
    Lt,
    Le,
    Test,
    Call,
    TailCall,
    Return,
    ForLoop,
    TForLoop,
    TForPrep,
    SetList,
    SetListO,
    Close,
    Closure,
}

/// Operand shape of an opcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    ABC,
    ABx,
    AsBx,
}

const OPCODES: [OpCode; 35] = [
    OpCode::Move,
    OpCode::LoadK,
    OpCode::LoadBool,
    OpCode::LoadNil,
    OpCode::GetUpval,
    OpCode::GetGlobal,
    OpCode::GetTable,
    OpCode::SetGlobal,
    OpCode::SetUpval,
    OpCode::SetTable,
    OpCode::NewTable,
    OpCode::SelfOp,
    OpCode::Add,
    OpCode::Sub,
    OpCode::Mul,
    OpCode::Div,
    OpCode::Pow,
    OpCode::Unm,
    OpCode::Not,
    OpCode::Concat,
    OpCode::Jmp,
    OpCode::Eq,
    OpCode::Lt,
    OpCode::Le,
    OpCode::Test,
    OpCode::Call,
    OpCode::TailCall,
    OpCode::Return,
    OpCode::ForLoop,
    OpCode::TForLoop,
    OpCode::TForPrep,
    OpCode::SetList,
    OpCode::SetListO,
    OpCode::Close,
    OpCode::Closure,
];

impl OpCode {
    /// Decode a 6-bit opcode number.
    pub fn from_u8(n: u8) -> Option<Self> {
        OPCODES.get(usize::from(n)).copied()
    }

    /// Operand shape.
    pub fn mode(self) -> Mode {
        use OpCode::*;
        match self {
            LoadK | GetGlobal | SetGlobal | SetList | SetListO | Closure => Mode::ABx,
            Jmp | ForLoop | TForPrep => Mode::AsBx,
            _ => Mode::ABC,
        }
    }

    /// Upper-case mnemonic as `luac -l` prints it.
    pub fn name(self) -> &'static str {
        use OpCode::*;
        match self {
            Move => "MOVE",
            LoadK => "LOADK",
            LoadBool => "LOADBOOL",
            LoadNil => "LOADNIL",
            GetUpval => "GETUPVAL",
            GetGlobal => "GETGLOBAL",
            GetTable => "GETTABLE",
            SetGlobal => "SETGLOBAL",
            SetUpval => "SETUPVAL",
            SetTable => "SETTABLE",
            NewTable => "NEWTABLE",
            SelfOp => "SELF",
            Add => "ADD",
            Sub => "SUB",
            Mul => "MUL",
            Div => "DIV",
            Pow => "POW",
            Unm => "UNM",
            Not => "NOT",
            Concat => "CONCAT",
            Jmp => "JMP",
            Eq => "EQ",
            Lt => "LT",
            Le => "LE",
            Test => "TEST",
            Call => "CALL",
            TailCall => "TAILCALL",
            Return => "RETURN",
            ForLoop => "FORLOOP",
            TForLoop => "TFORLOOP",
            TForPrep => "TFORPREP",
            SetList => "SETLIST",
            SetListO => "SETLISTO",
            Close => "CLOSE",
            Closure => "CLOSURE",
        }
    }
}

/// A decoded instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instr {
    pub op: OpCode,
    pub a: u32,
    pub b: u32,
    pub c: u32,
}

impl Instr {
    /// Decode a raw instruction word; `None` for an unknown opcode.
    pub fn decode(word: u32) -> Option<Self> {
        let op = OpCode::from_u8((word & 0x3f) as u8)?;
        Some(Self { op, c: (word >> 6) & 0x1ff, b: (word >> 15) & 0x1ff, a: word >> 24 })
    }

    /// Encode back to a raw word (used by tests and assemblers).
    pub fn encode(self) -> u32 {
        (self.op as u32) | ((self.c & 0x1ff) << 6) | ((self.b & 0x1ff) << 15) | ((self.a & 0xff) << 24)
    }

    /// Build an `ABx` instruction.
    pub fn abx(op: OpCode, a: u32, bx: u32) -> Self {
        Self { op, a, b: (bx >> 9) & 0x1ff, c: bx & 0x1ff }
    }

    /// Build an `AsBx` instruction.
    pub fn asbx(op: OpCode, a: u32, sbx: i32) -> Self {
        Self::abx(op, a, (sbx + SBX_BIAS) as u32)
    }

    /// The 18-bit `Bx` operand.
    pub fn bx(self) -> u32 {
        (self.b << 9) | self.c
    }

    /// The signed `sBx` operand.
    pub fn sbx(self) -> i32 {
        self.bx() as i32 - SBX_BIAS
    }
}

/// True when an RK operand names a constant.
pub fn is_k(x: u32) -> bool {
    x >= MAXSTACK
}

/// Parse a whole chunk and validate every function's code.
pub fn parse(bytes: &[u8]) -> Result<Chunk> {
    let mut r = Cursor { buf: bytes, pos: 0 };
    let sig: [u8; 4] = r.bytes(4)?.try_into().map_err(|_| LuaError::Eof(0))?;
    if &sig != b"\x1bLua" {
        return Err(LuaError::BadSignature(sig));
    }
    let version = r.u8()?;
    if version != 0x50 {
        return Err(LuaError::BadVersion(version));
    }
    for (field, want) in [
        ("endianness", 1u8),
        ("sizeof(int)", 4),
        ("sizeof(size_t)", 4),
        ("sizeof(Instruction)", 4),
        ("SIZE_OP", 6),
        ("SIZE_A", 8),
        ("SIZE_B", 9),
        ("SIZE_C", 9),
        ("sizeof(lua_Number)", 4),
    ] {
        let got = r.u8()?;
        if got != want {
            return Err(LuaError::BadHeader { field, got, want });
        }
    }
    let x = r.f32()?;
    if x != TEST_NUMBER {
        return Err(LuaError::BadTestNumber(x));
    }
    let main = load_function(&mut r, 0)?;
    // The munger stores the chunk NUL-terminated, so `BODY` ends with one
    // zero byte after the code; anything else after the main function is an error.
    let rest = &bytes[r.pos..];
    if rest.len() > 4 || rest.iter().any(|&b| b != 0) {
        return Err(LuaError::Trailing(rest.len()));
    }
    validate(&main, "main")?;
    Ok(Chunk { main })
}

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.buf.len()).ok_or(LuaError::Eof(self.pos))?;
        let out = &self.buf[self.pos..end];
        self.pos = end;
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }

    fn u32(&mut self) -> Result<u32> {
        let b = self.bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }

    /// A count whose elements each take at least `min_size` bytes; rejects
    /// counts that could not fit in the rest of the buffer.
    fn count(&mut self, what: &'static str, min_size: usize) -> Result<usize> {
        let offset = self.pos;
        let n = self.u32()?;
        let left = self.buf.len() - self.pos;
        if (n as usize).saturating_mul(min_size.max(1)) > left {
            return Err(LuaError::BadCount { what, count: n, offset });
        }
        Ok(n as usize)
    }

    fn string(&mut self) -> Result<Option<Vec<u8>>> {
        let n = self.count("string length", 1)?;
        if n == 0 {
            return Ok(None);
        }
        let b = self.bytes(n)?;
        // The stored size includes the terminating NUL.
        let body = if b.last() == Some(&0) { &b[..n - 1] } else { b };
        Ok(Some(body.to_vec()))
    }

    fn lossy(&mut self) -> Result<Option<String>> {
        Ok(self.string()?.map(|s| String::from_utf8_lossy(&s).into_owned()))
    }
}

fn load_function(r: &mut Cursor<'_>, depth: usize) -> Result<Function> {
    if depth > MAX_DEPTH {
        return Err(LuaError::TooDeep(MAX_DEPTH));
    }
    let source = r.lossy()?;
    let line_defined = r.u32()?;
    let nups = r.u8()?;
    let num_params = r.u8()?;
    let is_vararg = r.u8()?;
    let max_stack = r.u8()?;

    let n = r.count("lineinfo", 4)?;
    let line_info = (0..n).map(|_| r.u32()).collect::<Result<_>>()?;

    let n = r.count("locvars", 12)?;
    let mut locvars = Vec::with_capacity(n);
    for _ in 0..n {
        let name = r.lossy()?.unwrap_or_default();
        let start_pc = r.u32()?;
        let end_pc = r.u32()?;
        locvars.push(LocVar { name, start_pc, end_pc });
    }

    let n = r.count("upvalues", 4)?;
    if n != 0 && n != usize::from(nups) {
        return Err(LuaError::UpvalueMismatch { names: n, nups });
    }
    let upvalue_names = (0..n).map(|_| Ok(r.lossy()?.unwrap_or_default())).collect::<Result<_>>()?;

    let n = r.count("constants", 1)?;
    let mut constants = Vec::with_capacity(n);
    for _ in 0..n {
        let offset = r.pos;
        let tag = r.u8()?;
        constants.push(match tag {
            0 => Constant::Nil,
            1 => Constant::Bool(r.u8()? != 0),
            3 => Constant::Number(r.f32()?),
            4 => Constant::String(r.string()?.unwrap_or_default()),
            _ => return Err(LuaError::BadConstant { tag, offset }),
        });
    }

    let n = r.count("protos", 18)?;
    let protos = (0..n).map(|_| load_function(r, depth + 1)).collect::<Result<_>>()?;

    let n = r.count("code", 4)?;
    let code = (0..n).map(|_| r.u32()).collect::<Result<_>>()?;

    Ok(Function {
        source,
        line_defined,
        nups,
        num_params,
        is_vararg,
        max_stack,
        line_info,
        locvars,
        upvalue_names,
        constants,
        protos,
        code,
    })
}

/// Check every operand of every instruction against the function's tables:
/// opcodes known, constant indices in range, jump targets inside the code,
/// upvalue and prototype indices valid, registers below `maxstacksize`.
/// Recurses into nested prototypes; `path` names the function in errors.
pub fn validate(f: &Function, path: &str) -> Result<()> {
    let bad = |pc: usize, msg: String| LuaError::BadCode { path: path.to_owned(), pc, msg };
    let nk = f.constants.len() as u32;
    let ncode = f.code.len() as i64;
    let stack = u32::from(f.max_stack);
    if !f.line_info.is_empty() && f.line_info.len() != f.code.len() {
        return Err(bad(0, format!("{} line entries for {} instructions", f.line_info.len(), f.code.len())));
    }
    if stack > MAXSTACK {
        return Err(bad(0, format!("maxstacksize {stack} exceeds MAXSTACK {MAXSTACK}")));
    }
    if f.code.is_empty() {
        return Err(bad(0, "empty code".into()));
    }
    let reg =
        |pc: usize, r: u32| if r < stack { Ok(()) } else { Err(bad(pc, format!("register {r} >= maxstack {stack}"))) };
    let rk = |pc: usize, x: u32| {
        if is_k(x) {
            if x - MAXSTACK < nk {
                Ok(())
            } else {
                Err(bad(pc, format!("constant K{} out of range ({nk})", x - MAXSTACK)))
            }
        } else {
            reg(pc, x)
        }
    };
    let kx =
        |pc: usize, k: u32| if k < nk { Ok(()) } else { Err(bad(pc, format!("constant K{k} out of range ({nk})"))) };
    let jump = |pc: usize, off: i64| {
        let t = pc as i64 + 1 + off;
        if (0..ncode).contains(&t) { Ok(()) } else { Err(bad(pc, format!("jump target {t} outside code"))) }
    };

    let mut pc = 0;
    while pc < f.code.len() {
        let word = f.code[pc];
        let Some(i) = Instr::decode(word) else {
            return Err(bad(pc, format!("unknown opcode {}", word & 0x3f)));
        };
        use OpCode::*;
        match i.op {
            Move | Unm | Not => {
                reg(pc, i.a)?;
                reg(pc, i.b)?;
            }
            LoadK | GetGlobal | SetGlobal => {
                reg(pc, i.a)?;
                kx(pc, i.bx())?;
            }
            LoadBool => reg(pc, i.a)?,
            LoadNil => {
                reg(pc, i.a)?;
                reg(pc, i.b)?;
            }
            GetUpval | SetUpval => {
                reg(pc, i.a)?;
                if i.b >= u32::from(f.nups) {
                    return Err(bad(pc, format!("upvalue {} >= nups {}", i.b, f.nups)));
                }
            }
            GetTable => {
                reg(pc, i.a)?;
                reg(pc, i.b)?;
                rk(pc, i.c)?;
            }
            SetTable => {
                reg(pc, i.a)?;
                rk(pc, i.b)?;
                rk(pc, i.c)?;
            }
            NewTable => reg(pc, i.a)?,
            SelfOp => {
                reg(pc, i.a + 1)?;
                reg(pc, i.b)?;
                rk(pc, i.c)?;
            }
            Add | Sub | Mul | Div | Pow => {
                reg(pc, i.a)?;
                rk(pc, i.b)?;
                rk(pc, i.c)?;
            }
            Concat => {
                reg(pc, i.a)?;
                reg(pc, i.c)?;
                if i.b > i.c {
                    return Err(bad(pc, format!("CONCAT range {}..{}", i.b, i.c)));
                }
            }
            Jmp => jump(pc, i64::from(i.sbx()))?,
            Eq | Lt | Le => {
                rk(pc, i.b)?;
                rk(pc, i.c)?;
                // Always followed by a JMP.
                next_is_jmp(f, pc).map_err(|m| bad(pc, m))?;
            }
            Test => {
                reg(pc, i.a)?;
                reg(pc, i.b)?;
                next_is_jmp(f, pc).map_err(|m| bad(pc, m))?;
            }
            Call | TailCall => {
                reg(pc, i.a)?;
                if i.b > 0 {
                    reg(pc, i.a + i.b - 1)?;
                }
            }
            Return => {
                if i.b > 1 {
                    reg(pc, i.a + i.b - 2)?;
                }
            }
            ForLoop => {
                reg(pc, i.a + 2)?;
                jump(pc, i64::from(i.sbx()))?;
            }
            TForLoop => {
                reg(pc, i.a + 2 + i.c)?;
                next_is_jmp(f, pc).map_err(|m| bad(pc, m))?;
            }
            TForPrep => {
                reg(pc, i.a + 1)?;
                jump(pc, i64::from(i.sbx()))?;
            }
            SetList | SetListO => {
                reg(pc, i.a)?;
                if i.op == SetList {
                    reg(pc, i.a + i.bx() % FIELDS_PER_FLUSH + 1)?;
                }
            }
            Close => reg(pc, i.a)?,
            Closure => {
                reg(pc, i.a)?;
                let Some(p) = f.protos.get(i.bx() as usize) else {
                    return Err(bad(pc, format!("prototype {} out of range ({})", i.bx(), f.protos.len())));
                };
                // nups pseudo-instructions follow: MOVE 0 B or GETUPVAL 0 B.
                for k in 0..usize::from(p.nups) {
                    let Some(pi) = f.code.get(pc + 1 + k).and_then(|&w| Instr::decode(w)) else {
                        return Err(bad(pc, "closure upvalue list runs off the code".into()));
                    };
                    match pi.op {
                        Move => reg(pc + 1 + k, pi.b)?,
                        GetUpval if pi.b < u32::from(f.nups) => {}
                        _ => return Err(bad(pc + 1 + k, format!("bad closure upvalue pseudo-op {}", pi.op.name()))),
                    }
                }
                pc += usize::from(p.nups);
            }
        }
        pc += 1;
    }
    for (n, p) in f.protos.iter().enumerate() {
        validate(p, &format!("{path}/{n}"))?;
    }
    Ok(())
}

fn next_is_jmp(f: &Function, pc: usize) -> std::result::Result<(), String> {
    match f.code.get(pc + 1).and_then(|&w| Instr::decode(w)) {
        Some(n) if n.op == OpCode::Jmp => Ok(()),
        _ => Err("conditional not followed by JMP".into()),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Serialize a function in the game's dump format (for tests).
    pub(crate) fn dump(f: &Function) -> Vec<u8> {
        let mut out = b"\x1bLua\x50\x01\x04\x04\x04\x06\x08\x09\x09\x04".to_vec();
        out.extend_from_slice(&TEST_NUMBER.to_le_bytes());
        dump_fn(f, &mut out);
        out
    }

    fn dump_str(s: Option<&[u8]>, out: &mut Vec<u8>) {
        match s {
            None => out.extend_from_slice(&0u32.to_le_bytes()),
            Some(s) => {
                out.extend_from_slice(&(s.len() as u32 + 1).to_le_bytes());
                out.extend_from_slice(s);
                out.push(0);
            }
        }
    }

    fn dump_fn(f: &Function, out: &mut Vec<u8>) {
        dump_str(f.source.as_deref().map(str::as_bytes), out);
        out.extend_from_slice(&f.line_defined.to_le_bytes());
        out.extend_from_slice(&[f.nups, f.num_params, f.is_vararg, f.max_stack]);
        out.extend_from_slice(&(f.line_info.len() as u32).to_le_bytes());
        for l in &f.line_info {
            out.extend_from_slice(&l.to_le_bytes());
        }
        out.extend_from_slice(&(f.locvars.len() as u32).to_le_bytes());
        for l in &f.locvars {
            dump_str(Some(l.name.as_bytes()), out);
            out.extend_from_slice(&l.start_pc.to_le_bytes());
            out.extend_from_slice(&l.end_pc.to_le_bytes());
        }
        out.extend_from_slice(&(f.upvalue_names.len() as u32).to_le_bytes());
        for u in &f.upvalue_names {
            dump_str(Some(u.as_bytes()), out);
        }
        out.extend_from_slice(&(f.constants.len() as u32).to_le_bytes());
        for k in &f.constants {
            match k {
                Constant::Nil => out.push(0),
                Constant::Bool(b) => out.extend_from_slice(&[1, u8::from(*b)]),
                Constant::Number(n) => {
                    out.push(3);
                    out.extend_from_slice(&n.to_le_bytes());
                }
                Constant::String(s) => {
                    out.push(4);
                    dump_str(Some(s), out);
                }
            }
        }
        out.extend_from_slice(&(f.protos.len() as u32).to_le_bytes());
        for p in &f.protos {
            dump_fn(p, out);
        }
        out.extend_from_slice(&(f.code.len() as u32).to_le_bytes());
        for c in &f.code {
            out.extend_from_slice(&c.to_le_bytes());
        }
    }

    fn s(x: &str) -> Constant {
        Constant::String(x.as_bytes().to_vec())
    }

    /// `planets = { "tat", "nab", cost = 500 }  function f(x) return x end`
    pub(crate) fn sample() -> Function {
        use OpCode::*;
        let inner = Function {
            source: None,
            line_defined: 3,
            nups: 0,
            num_params: 1,
            is_vararg: 0,
            max_stack: 2,
            line_info: vec![3, 3],
            locvars: vec![LocVar { name: "x".into(), start_pc: 0, end_pc: 2 }],
            upvalue_names: vec![],
            constants: vec![],
            protos: vec![],
            code: vec![
                Instr { op: Return, a: 0, b: 2, c: 0 }.encode(),
                Instr { op: Return, a: 0, b: 1, c: 0 }.encode(),
            ],
        };
        Function {
            source: Some("=(none)".into()),
            line_defined: 0,
            nups: 0,
            num_params: 0,
            is_vararg: 0,
            max_stack: 3,
            line_info: vec![],
            locvars: vec![],
            upvalue_names: vec![],
            constants: vec![s("planets"), s("tat"), s("nab"), s("cost"), Constant::Number(500.0), s("f")],
            protos: vec![inner],
            code: vec![
                Instr { op: NewTable, a: 0, b: 2, c: 1 }.encode(),
                Instr::abx(LoadK, 1, 1).encode(),
                Instr::abx(LoadK, 2, 2).encode(),
                Instr { op: SetTable, a: 0, b: MAXSTACK + 3, c: MAXSTACK + 4 }.encode(),
                Instr::abx(SetList, 0, 1).encode(),
                Instr::abx(SetGlobal, 0, 0).encode(),
                Instr::abx(Closure, 0, 0).encode(),
                Instr::abx(SetGlobal, 0, 5).encode(),
                Instr { op: Return, a: 0, b: 1, c: 0 }.encode(),
            ],
        }
    }

    #[test]
    fn round_trips_sample() {
        let f = sample();
        let bytes = dump(&f);
        let chunk = parse(&bytes).unwrap();
        assert_eq!(chunk.main, f);
        assert_eq!(chunk.main.protos[0].locvars[0].name, "x");
    }

    #[test]
    fn number_formatting() {
        assert_eq!(format_number(500.0), "500");
        assert_eq!(format_number(-1.0), "-1");
        assert_eq!(format_number(0.3), "0.3");
        assert_eq!(format_number(1e38), "1e38");
        assert_eq!(format_number(f32::INFINITY), "(1/0)");
        assert_eq!(quote(b"a\"b\n\x01"), r#""a\"b\n\001""#);
    }

    #[test]
    fn instruction_fields() {
        // GETGLOBAL 7 300: A in the top byte, Bx across B:C.
        let i = Instr::abx(OpCode::GetGlobal, 7, 300);
        let w = i.encode();
        assert_eq!(w & 0x3f, 5);
        assert_eq!(w >> 24, 7);
        assert_eq!((w >> 6) & 0x3ffff, 300);
        assert_eq!(Instr::decode(w).unwrap().bx(), 300);
        let j = Instr::asbx(OpCode::Jmp, 0, -3);
        assert_eq!(Instr::decode(j.encode()).unwrap().sbx(), -3);
    }

    #[test]
    fn real_header_bytes() {
        let mut b = b"\x1bLua\x50\x01\x04\x04\x04\x06\x08\x09\x09\x04\x3b\xaf\xef\x4b".to_vec();
        assert_eq!(f32::from_le_bytes([0x3b, 0xaf, 0xef, 0x4b]), TEST_NUMBER);
        b.extend_from_slice(&dump(&sample())[18..]);
        assert!(parse(&b).is_ok());
    }

    #[test]
    fn rejects_bad_input_without_panicking() {
        let good = dump(&sample());
        for n in 0..good.len() {
            assert!(parse(&good[..n]).is_err(), "prefix {n} parsed");
        }
        let mut padded = good.clone();
        padded.push(0);
        assert!(parse(&padded).is_ok(), "NUL terminator rejected");
        padded.push(7);
        assert!(matches!(parse(&padded), Err(LuaError::Trailing(2))));
        let mut bad = good.clone();
        bad[4] = 0x51;
        assert!(matches!(parse(&bad), Err(LuaError::BadVersion(0x51))));

        // Constant index out of range.
        let mut f = sample();
        f.code[1] = Instr::abx(OpCode::LoadK, 1, 99).encode();
        assert!(matches!(parse(&dump(&f)), Err(LuaError::BadCode { .. })));
        // Jump outside the code.
        let mut f = sample();
        f.code[1] = Instr::asbx(OpCode::Jmp, 0, 100).encode();
        assert!(matches!(parse(&dump(&f)), Err(LuaError::BadCode { .. })));
        // Unknown opcode.
        let mut f = sample();
        f.code[1] = 63;
        assert!(matches!(parse(&dump(&f)), Err(LuaError::BadCode { .. })));
        // Random garbage after a valid header never panics.
        let mut x: u32 = 12345;
        for _ in 0..200 {
            let mut g = good.clone();
            for b in g.iter_mut().skip(18) {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                if x >> 28 == 0 {
                    *b = (x >> 16) as u8;
                }
            }
            let _ = parse(&g);
        }
    }
}
