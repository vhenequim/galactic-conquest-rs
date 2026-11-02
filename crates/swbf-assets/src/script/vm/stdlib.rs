//! The native standard library subset (see the module docs of [`super`]).

use super::interp::less_than;
use super::pattern::{self, Capture};
use super::value::{LuaStr, TableRef, Value};
use super::{Vm, VmError, native, rt};

/// `print` keeps at most this many lines.
const MAX_PRINTED: usize = 100_000;
/// Largest string `string.rep` / `table.concat` / `string.format` and the
/// `CONCAT` opcode may build.
pub(crate) const MAX_STRING: usize = 16 << 20;
/// Most values `unpack` may return.
const MAX_UNPACK: usize = 10_000;
/// Largest table `table.sort` accepts.
const MAX_SORT: usize = 1 << 20;

type NativeResult = Result<Vec<Value>, VmError>;

fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).cloned().unwrap_or_default()
}

fn bad_arg(i: usize, f: &str, msg: &str) -> VmError {
    rt(format!("bad argument #{} to `{f}' ({msg})", i + 1))
}

fn expected(args: &[Value], i: usize, f: &str, what: &str) -> VmError {
    let got = args.get(i).map_or("no value", Value::type_name);
    bad_arg(i, f, &format!("{what} expected, got {got}"))
}

fn check_table(args: &[Value], i: usize, f: &str) -> Result<TableRef, VmError> {
    match args.get(i) {
        Some(Value::Table(t)) => Ok(t.clone()),
        _ => Err(expected(args, i, f, "table")),
    }
}

fn check_number(args: &[Value], i: usize, f: &str) -> Result<f32, VmError> {
    args.get(i).and_then(Value::to_number).ok_or_else(|| expected(args, i, f, "number"))
}

/// `luaL_checkint`: the number truncated toward zero.
fn check_int(args: &[Value], i: usize, f: &str) -> Result<i64, VmError> {
    let n = check_number(args, i, f)?;
    Ok(if n.is_finite() { n as i64 } else { 0 })
}

fn opt_int(args: &[Value], i: usize, f: &str, default: i64) -> Result<i64, VmError> {
    match args.get(i) {
        None | Some(Value::Nil) => Ok(default),
        _ => check_int(args, i, f),
    }
}

/// A string argument; numbers convert as Lua does.
fn check_bytes(args: &[Value], i: usize, f: &str) -> Result<Vec<u8>, VmError> {
    match args.get(i) {
        Some(Value::Str(s)) => Ok(s.as_bytes().to_vec()),
        Some(v @ Value::Number(_)) => Ok(v.to_display().into_bytes()),
        _ => Err(expected(args, i, f, "string")),
    }
}

/// The first stub among `args`: math on an engine value we do not have
/// gives another stub (UI layout code does `math.floor(w * 0.5)`).
fn stub_arg(args: &[Value]) -> Option<Value> {
    args.iter().find_map(|a| match a {
        Value::Stub(s) => Some(Value::Stub(s.child("(math)"))),
        _ => None,
    })
}

fn num(n: impl Into<f64>) -> Value {
    Value::Number(n.into() as f32)
}

/// Install every library function into a fresh VM.
pub(super) fn install(vm: &mut Vm) {
    let g = vm.globals().clone();
    vm.set_global("_G", Value::Table(g));
    vm.set_global("_VERSION", Value::str("Lua 5.0"));

    vm.register("next", lua_next);
    vm.register("pairs", |vm, args| {
        let next = vm.global("next");
        match args.first() {
            Some(t @ Value::Table(_)) => Ok(vec![next, t.clone(), Value::Nil]),
            // Iterating an engine object we do not have yields nothing.
            Some(Value::Stub(_)) => Ok(vec![next, Value::Table(TableRef::new()), Value::Nil]),
            _ => Err(expected(args, 0, "pairs", "table")),
        }
    });
    let ipairs_iter = native("ipairs_iterator", |_, args| {
        let t = check_table(args, 0, "ipairs")?;
        let i = check_number(args, 1, "ipairs")? + 1.0;
        let v = t.get(&Value::Number(i));
        Ok(if v.is_nil() { vec![Value::Nil] } else { vec![Value::Number(i), v] })
    });
    vm.register("ipairs", move |_, args| match args.first() {
        Some(t @ Value::Table(_)) => Ok(vec![ipairs_iter.clone(), t.clone(), Value::Number(0.0)]),
        Some(Value::Stub(_)) => Ok(vec![ipairs_iter.clone(), Value::Table(TableRef::new()), Value::Number(0.0)]),
        _ => Err(expected(args, 0, "ipairs", "table")),
    });
    vm.register("type", |_, args| {
        if args.is_empty() {
            return Err(bad_arg(0, "type", "value expected"));
        }
        Ok(vec![Value::str(arg(args, 0).type_name())])
    });
    vm.register("tostring", |_, args| Ok(vec![Value::str(arg(args, 0).to_display())]));
    vm.register("tonumber", tonumber);
    vm.register("unpack", |_, args| {
        if let Some(Value::Stub(st)) = args.first() {
            return Ok(vec![Value::Stub(st.child("[]")); 4]);
        }
        let t = check_table(args, 0, "unpack")?;
        let n = t.getn();
        if n > MAX_UNPACK {
            return Err(rt("too many results to unpack"));
        }
        Ok((1..=n).map(|i| t.get_int(i as i64)).collect())
    });
    vm.register("setmetatable", |_, args| {
        let t = check_table(args, 0, "setmetatable")?;
        match args.get(1) {
            Some(Value::Table(m)) => t.set_metatable(Some(m.clone())),
            Some(Value::Nil) => t.set_metatable(None),
            _ => return Err(bad_arg(1, "setmetatable", "nil or table expected")),
        }
        Ok(vec![Value::Table(t)])
    });
    vm.register("getmetatable", |_, args| {
        Ok(vec![match args.first() {
            Some(Value::Table(t)) => t.metatable().map(Value::Table).unwrap_or_default(),
            _ => Value::Nil,
        }])
    });
    vm.register("rawget", |_, args| Ok(vec![check_table(args, 0, "rawget")?.get(&arg(args, 1))]));
    vm.register("rawset", |_, args| {
        let t = check_table(args, 0, "rawset")?;
        t.set(arg(args, 1), arg(args, 2))?;
        Ok(vec![Value::Table(t)])
    });
    vm.register("rawequal", |_, args| Ok(vec![Value::Bool(arg(args, 0).raw_eq(&arg(args, 1)))]));
    vm.register("print", |vm, args| {
        let line = args.iter().map(Value::to_display).collect::<Vec<_>>().join("\t");
        if vm.printed.len() < MAX_PRINTED {
            vm.printed.push(line);
        }
        Ok(vec![])
    });
    vm.register("assert", |_, args| {
        if arg(args, 0).truthy() {
            return Ok(args.to_vec());
        }
        let msg = match args.get(1) {
            Some(v @ (Value::Str(_) | Value::Number(_))) => v.to_display(),
            _ => "assertion failed!".to_owned(),
        };
        Err(rt(msg))
    });
    vm.register("error", |_, args| Err(rt(arg(args, 0).to_display())));
    vm.register("DeleteEntity", |vm, args| {
        vm.deleted.push(arg(args, 0).to_display());
        Ok(vec![])
    });

    install_table(vm);
    install_string(vm);
    install_math(vm);
}

fn lua_next(_: &mut Vm, args: &[Value]) -> NativeResult {
    let t = check_table(args, 0, "next")?;
    let r = t.borrow().next(&arg(args, 1))?;
    Ok(match r {
        Some((k, v)) => vec![k, v],
        None => vec![Value::Nil],
    })
}

fn tonumber(_: &mut Vm, args: &[Value]) -> NativeResult {
    let base = opt_int(args, 1, "tonumber", 10)?;
    let v = arg(args, 0);
    if base == 10 {
        return Ok(vec![v.to_number().map(Value::Number).unwrap_or_default()]);
    }
    if !(2..=36).contains(&base) {
        return Err(bad_arg(1, "tonumber", "base out of range"));
    }
    let s = check_bytes(args, 0, "tonumber")?;
    let s = String::from_utf8_lossy(&s);
    Ok(vec![i64::from_str_radix(s.trim(), base as u32).map(|n| Value::Number(n as f32)).unwrap_or_default()])
}

fn new_lib(vm: &mut Vm, name: &str, fns: Vec<(&str, Value)>) {
    let t = TableRef::new();
    for (k, f) in fns {
        t.set_str(k, f);
    }
    vm.set_global(name, Value::Table(t));
}

fn install_table(vm: &mut Vm) {
    let fns = vec![
        ("getn", native("table.getn", |_, args| Ok(vec![num(check_table(args, 0, "getn")?.getn() as f64)]))),
        (
            "setn",
            native("table.setn", |_, args| {
                let t = check_table(args, 0, "setn")?;
                let n = check_int(args, 1, "setn")?.max(0) as usize;
                t.borrow_mut().setn(n);
                Ok(vec![])
            }),
        ),
        ("insert", native("table.insert", tinsert)),
        ("remove", native("table.remove", tremove)),
        ("concat", native("table.concat", tconcat)),
        ("sort", native("table.sort", tsort)),
    ];
    new_lib(vm, "table", fns);
}

fn tinsert(vm: &mut Vm, args: &[Value]) -> NativeResult {
    let t = check_table(args, 0, "insert")?;
    let mut n = t.getn() as i64 + 1;
    let (pos, v) = if args.len() <= 2 {
        (n, arg(args, 1))
    } else {
        let pos = check_int(args, 1, "insert")?;
        if pos > n {
            n = pos;
        }
        (pos, arg(args, 2))
    };
    t.borrow_mut().setn(n.max(0) as usize);
    let mut k = n - 1;
    while k >= pos {
        vm.charge(1)?;
        let x = t.get_int(k);
        t.set(Value::Number((k + 1) as f32), x)?;
        k -= 1;
    }
    t.set(Value::Number(pos as f32), v)?;
    Ok(vec![])
}

fn tremove(vm: &mut Vm, args: &[Value]) -> NativeResult {
    let t = check_table(args, 0, "remove")?;
    let n = t.getn() as i64;
    let mut pos = opt_int(args, 1, "remove", n)?;
    if n <= 0 {
        return Ok(vec![]);
    }
    t.borrow_mut().setn((n - 1) as usize);
    let removed = t.get_int(pos);
    while pos < n {
        vm.charge(1)?;
        let x = t.get_int(pos + 1);
        t.set(Value::Number(pos as f32), x)?;
        pos += 1;
    }
    t.set(Value::Number(n as f32), Value::Nil)?;
    Ok(vec![removed])
}

fn tconcat(vm: &mut Vm, args: &[Value]) -> NativeResult {
    let t = check_table(args, 0, "concat")?;
    let sep = match args.get(1) {
        None | Some(Value::Nil) => Vec::new(),
        _ => check_bytes(args, 1, "concat")?,
    };
    let i = opt_int(args, 2, "concat", 1)?;
    let j = opt_int(args, 3, "concat", t.getn() as i64)?;
    let mut out = Vec::new();
    let mut k = i;
    while k <= j {
        vm.charge(1)?;
        let v = t.get_int(k);
        let Some(b) = v.concat_bytes() else {
            return Err(rt("table contains non-strings"));
        };
        out.extend_from_slice(&b);
        if k < j {
            out.extend_from_slice(&sep);
        }
        if out.len() > MAX_STRING {
            return Err(rt("resulting string too large"));
        }
        k += 1;
    }
    Ok(vec![Value::str(out)])
}

fn tsort(vm: &mut Vm, args: &[Value]) -> NativeResult {
    let t = check_table(args, 0, "sort")?;
    let comp = arg(args, 1);
    if t.getn() > MAX_SORT {
        return Err(rt("table too large to sort"));
    }
    let items = t.sequence();
    let sorted = merge_sort(vm, items, &comp)?;
    for (i, v) in sorted.into_iter().enumerate() {
        t.set(Value::Number((i + 1) as f32), v)?;
    }
    Ok(vec![])
}

fn sort_less(vm: &mut Vm, comp: &Value, a: &Value, b: &Value) -> Result<bool, VmError> {
    if comp.is_nil() {
        less_than(a, b)
    } else {
        let r = vm.call_value(comp, &[a.clone(), b.clone()])?;
        Ok(r.first().is_some_and(Value::truthy))
    }
}

fn merge_sort(vm: &mut Vm, mut v: Vec<Value>, comp: &Value) -> Result<Vec<Value>, VmError> {
    if v.len() <= 1 {
        return Ok(v);
    }
    let right = v.split_off(v.len() / 2);
    let left = merge_sort(vm, v, comp)?;
    let right = merge_sort(vm, right, comp)?;
    let mut out = Vec::with_capacity(left.len() + right.len());
    let (mut l, mut r) = (left.into_iter().peekable(), right.into_iter().peekable());
    while let (Some(a), Some(b)) = (l.peek(), r.peek()) {
        vm.charge(1)?;
        if sort_less(vm, comp, b, a)? {
            out.extend(r.next());
        } else {
            out.extend(l.next());
        }
    }
    out.extend(l);
    out.extend(r);
    Ok(out)
}

/// Lua 5.0 `posrelat`: negative positions count from the end.
fn posrelat(pos: i64, len: usize) -> i64 {
    if pos >= 0 { pos } else { len as i64 + pos + 1 }
}

fn install_string(vm: &mut Vm) {
    let fns = vec![
        ("len", native("string.len", |_, args| Ok(vec![num(check_bytes(args, 0, "len")?.len() as f64)]))),
        (
            "sub",
            native("string.sub", |_, args| {
                let s = check_bytes(args, 0, "sub")?;
                let l = s.len();
                let start = posrelat(check_int(args, 1, "sub")?, l).max(1);
                let end = posrelat(opt_int(args, 2, "sub", -1)?, l).min(l as i64);
                Ok(vec![if start <= end { Value::str(&s[(start - 1) as usize..end as usize]) } else { Value::str("") }])
            }),
        ),
        (
            "lower",
            native("string.lower", |_, args| Ok(vec![Value::str(check_bytes(args, 0, "lower")?.to_ascii_lowercase())])),
        ),
        (
            "upper",
            native("string.upper", |_, args| Ok(vec![Value::str(check_bytes(args, 0, "upper")?.to_ascii_uppercase())])),
        ),
        (
            "rep",
            native("string.rep", |_, args| {
                let s = check_bytes(args, 0, "rep")?;
                let n = check_int(args, 1, "rep")?.max(0) as usize;
                if s.len().saturating_mul(n) > MAX_STRING {
                    return Err(rt("resulting string too large"));
                }
                Ok(vec![Value::str(s.repeat(n))])
            }),
        ),
        (
            "byte",
            native("string.byte", |_, args| {
                let s = check_bytes(args, 0, "byte")?;
                let pos = posrelat(opt_int(args, 1, "byte", 1)?, s.len());
                Ok(match usize::try_from(pos - 1).ok().and_then(|p| s.get(p)) {
                    Some(&b) => vec![num(b)],
                    None => vec![],
                })
            }),
        ),
        (
            "char",
            native("string.char", |_, args| {
                let mut out = Vec::with_capacity(args.len());
                for i in 0..args.len() {
                    let c = check_int(args, i, "char")?;
                    out.push(u8::try_from(c).map_err(|_| bad_arg(i, "char", "invalid value"))?);
                }
                Ok(vec![Value::str(out)])
            }),
        ),
        ("find", native("string.find", str_find)),
        ("format", native("string.format", str_format)),
    ];
    new_lib(vm, "string", fns);
}

fn str_find(vm: &mut Vm, args: &[Value]) -> NativeResult {
    let s = check_bytes(args, 0, "find")?;
    let p = check_bytes(args, 1, "find")?;
    let init = opt_int(args, 2, "find", 1)?;
    let plain = arg(args, 3).truthy();
    vm.charge((s.len() / 16) as u64)?;
    match pattern::find(&s, &p, init, plain).map_err(|e| rt(e.0))? {
        None => Ok(vec![Value::Nil]),
        Some(f) => {
            let mut out = vec![num(f.start as f64), num(f.end as f64)];
            out.extend(f.captures.into_iter().map(|c| match c {
                Capture::Str(b) => Value::str(b),
                Capture::Position(p) => num(p as f64),
            }));
            Ok(out)
        }
    }
}

/// Flags and sizes of one `%` conversion.
#[derive(Default)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    alt: bool,
    zero: bool,
    width: usize,
    precision: Option<usize>,
}

impl Spec {
    /// Pad `body` (with its sign part kept in front of any zero padding).
    fn pad(&self, sign: &str, body: &str, numeric: bool) -> String {
        let len = sign.len() + body.len();
        if len >= self.width {
            return format!("{sign}{body}");
        }
        let fill = self.width - len;
        if self.left {
            format!("{sign}{body}{}", " ".repeat(fill))
        } else if self.zero && numeric {
            format!("{sign}{}{body}", "0".repeat(fill))
        } else {
            format!("{}{sign}{body}", " ".repeat(fill))
        }
    }

    fn sign(&self, negative: bool) -> &'static str {
        if negative {
            "-"
        } else if self.plus {
            "+"
        } else if self.space {
            " "
        } else {
            ""
        }
    }
}

fn str_format(_: &mut Vm, args: &[Value]) -> NativeResult {
    let fmt = check_bytes(args, 0, "format")?;
    let mut out: Vec<u8> = Vec::new();
    let mut argi = 1;
    let mut i = 0;
    while i < fmt.len() {
        if out.len() > MAX_STRING {
            return Err(rt("resulting string too large"));
        }
        let c = fmt[i];
        i += 1;
        if c != b'%' {
            out.push(c);
            continue;
        }
        if fmt.get(i) == Some(&b'%') {
            out.push(b'%');
            i += 1;
            continue;
        }
        let mut spec = Spec::default();
        while let Some(&f) = fmt.get(i) {
            match f {
                b'-' => spec.left = true,
                b'+' => spec.plus = true,
                b' ' => spec.space = true,
                b'#' => spec.alt = true,
                b'0' => spec.zero = true,
                _ => break,
            }
            i += 1;
        }
        let digits = |i: &mut usize| -> Result<usize, VmError> {
            let start = *i;
            while fmt.get(*i).is_some_and(u8::is_ascii_digit) {
                *i += 1;
            }
            if *i - start > 2 {
                return Err(rt("invalid format (width or precision too long)"));
            }
            Ok(fmt[start..*i].iter().fold(0, |n, d| n * 10 + usize::from(d - b'0')))
        };
        spec.width = digits(&mut i)?;
        if fmt.get(i) == Some(&b'.') {
            i += 1;
            spec.precision = Some(digits(&mut i)?);
        }
        let Some(&conv) = fmt.get(i) else {
            return Err(rt("invalid option to `format'"));
        };
        i += 1;
        let ai = argi;
        argi += 1;
        let piece = match conv {
            b'c' => {
                out.push(check_int(args, ai, "format")? as u8);
                continue;
            }
            b'd' | b'i' => {
                let n = check_number(args, ai, "format")?;
                let n = if n.is_finite() { n as i64 } else { 0 };
                let mut digits = n.unsigned_abs().to_string();
                if let Some(p) = spec.precision {
                    if digits.len() < p {
                        digits = "0".repeat(p - digits.len()) + &digits;
                    }
                    spec.zero = false;
                }
                spec.pad(spec.sign(n < 0), &digits, true)
            }
            b'o' | b'u' | b'x' | b'X' => {
                let n = check_number(args, ai, "format")?;
                let n = if n.is_finite() { n as i64 as u32 } else { 0 };
                let digits = match conv {
                    b'o' => format!("{n:o}"),
                    b'u' => n.to_string(),
                    b'x' => format!("{n:x}"),
                    _ => format!("{n:X}"),
                };
                let prefix = match (spec.alt, conv) {
                    (true, b'x') if n != 0 => "0x",
                    (true, b'X') if n != 0 => "0X",
                    (true, b'o') => "0",
                    _ => "",
                };
                spec.pad(prefix, &digits, true)
            }
            b'e' | b'E' | b'f' | b'g' | b'G' => {
                let x = f64::from(check_number(args, ai, "format")?);
                let p = spec.precision.unwrap_or(6);
                let body = if !x.is_finite() {
                    if x.is_nan() { "nan".to_owned() } else { "inf".to_owned() }
                } else {
                    match conv {
                        b'f' => format!("{:.*}", p, x.abs()),
                        b'e' => fmt_e(x.abs(), p, spec.alt),
                        b'E' => fmt_e(x.abs(), p, spec.alt).to_ascii_uppercase(),
                        b'g' => fmt_g(x.abs(), p, spec.alt),
                        _ => fmt_g(x.abs(), p, spec.alt).to_ascii_uppercase(),
                    }
                };
                let numeric = x.is_finite();
                spec.pad(spec.sign(x.is_sign_negative() && !x.is_nan()), &body, numeric)
            }
            b'q' => {
                let s = check_bytes(args, ai, "format")?;
                out.push(b'"');
                for &b in &s {
                    match b {
                        b'"' | b'\\' | b'\n' => {
                            out.push(b'\\');
                            out.push(b);
                        }
                        b'\r' => out.extend_from_slice(b"\\r"),
                        0 => out.extend_from_slice(b"\\000"),
                        _ => out.push(b),
                    }
                }
                out.push(b'"');
                continue;
            }
            b's' => {
                let mut s = check_bytes(args, ai, "format")?;
                if let Some(p) = spec.precision {
                    s.truncate(p);
                }
                let fill = spec.width.saturating_sub(s.len());
                if spec.left {
                    out.extend_from_slice(&s);
                    out.extend(std::iter::repeat_n(b' ', fill));
                } else {
                    out.extend(std::iter::repeat_n(b' ', fill));
                    out.extend_from_slice(&s);
                }
                continue;
            }
            _ => {
                return Err(rt(format!("invalid option `%{}' to `format'", conv as char)));
            }
        };
        out.extend_from_slice(piece.as_bytes());
        if out.len() > MAX_STRING {
            return Err(rt("resulting string too large"));
        }
    }
    if out.len() > MAX_STRING {
        return Err(rt("resulting string too large"));
    }
    Ok(vec![Value::Str(LuaStr::from(out))])
}

/// C `%e` of a non-negative finite number.
fn fmt_e(x: f64, prec: usize, alt: bool) -> String {
    let s = format!("{:.*e}", prec, x);
    let (mant, exp) = s.split_once('e').unwrap_or((&s, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let mut mant = mant.to_owned();
    if alt && prec == 0 {
        mant.push('.');
    }
    format!("{mant}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs())
}

/// C `%g` of a non-negative finite number.
fn fmt_g(x: f64, prec: usize, alt: bool) -> String {
    let p = prec.max(1);
    let e_form = format!("{:.*e}", p - 1, x);
    let exp: i32 = e_form.split_once('e').and_then(|(_, e)| e.parse().ok()).unwrap_or(0);
    let mut s = if exp < -4 || exp >= p as i32 {
        fmt_e(x, p - 1, alt)
    } else {
        format!("{:.*}", (p as i32 - 1 - exp).max(0) as usize, x)
    };
    if !alt {
        // Strip trailing zeros of the fraction (and a bare point).
        let (num, exp_part) = match s.find('e') {
            Some(k) => (s[..k].to_owned(), s[k..].to_owned()),
            None => (s.clone(), String::new()),
        };
        let num = if num.contains('.') { num.trim_end_matches('0').trim_end_matches('.').to_owned() } else { num };
        s = num + &exp_part;
    }
    s
}

fn install_math(vm: &mut Vm) {
    fn unary(name: &'static str, f: fn(f64) -> f64) -> (&'static str, Value) {
        (
            name,
            native(name, move |_, args| {
                if let Some(st) = stub_arg(&args[..args.len().min(1)]) {
                    return Ok(vec![st]);
                }
                let x = check_number(args, 0, name)?;
                Ok(vec![num(f(f64::from(x)))])
            }),
        )
    }
    let fns = vec![
        unary("floor", f64::floor),
        unary("ceil", f64::ceil),
        unary("abs", f64::abs),
        unary("sqrt", f64::sqrt),
        unary("sin", f64::sin),
        unary("cos", f64::cos),
        unary("tan", f64::tan),
        unary("asin", f64::asin),
        unary("acos", f64::acos),
        unary("atan", f64::atan),
        unary("exp", f64::exp),
        unary("log", f64::ln),
        unary("log10", f64::log10),
        unary("deg", f64::to_degrees),
        unary("rad", f64::to_radians),
        (
            "atan2",
            native("math.atan2", |_, args| {
                let (y, x) = (check_number(args, 0, "atan2")?, check_number(args, 1, "atan2")?);
                Ok(vec![num(f64::from(y).atan2(f64::from(x)))])
            }),
        ),
        (
            "pow",
            native("math.pow", |_, args| {
                let (x, y) = (check_number(args, 0, "pow")?, check_number(args, 1, "pow")?);
                Ok(vec![num(f64::from(x).powf(f64::from(y)))])
            }),
        ),
        (
            "mod",
            native("math.mod", |_, args| {
                let (x, y) = (check_number(args, 0, "mod")?, check_number(args, 1, "mod")?);
                Ok(vec![num(f64::from(x) % f64::from(y))])
            }),
        ),
        ("min", native("math.min", |_, args| min_max(args, "min", |a, b| a < b))),
        ("max", native("math.max", |_, args| min_max(args, "max", |a, b| a > b))),
        ("random", native("math.random", math_random)),
        (
            "randomseed",
            native("math.randomseed", |vm, args| {
                let s = check_number(args, 0, "randomseed")?;
                vm.rng().seed(f64::from(s));
                Ok(vec![])
            }),
        ),
        ("pi", Value::Number(std::f32::consts::PI)),
    ];
    new_lib(vm, "math", fns);
}

fn min_max(args: &[Value], name: &str, better: fn(f32, f32) -> bool) -> NativeResult {
    if let Some(st) = stub_arg(args) {
        return Ok(vec![st]);
    }
    let mut best = check_number(args, 0, name)?;
    for i in 1..args.len() {
        let x = check_number(args, i, name)?;
        if better(x, best) {
            best = x;
        }
    }
    Ok(vec![Value::Number(best)])
}

/// Lua 5.0 `math.random`: `()` in `[0, 1)`, `(m)` in `[1, m]`, `(m, n)` in `[m, n]`.
fn math_random(vm: &mut Vm, args: &[Value]) -> NativeResult {
    let r = vm.rng().next_unit().clamp(0.0, 1.0 - f64::EPSILON);
    match args.len() {
        0 => Ok(vec![num(r)]),
        1 => {
            let u = check_int(args, 0, "random")?;
            if u < 1 {
                return Err(bad_arg(0, "random", "interval is empty"));
            }
            Ok(vec![num(((r * u as f64).floor() as i64 + 1) as f64)])
        }
        2 => {
            let l = check_int(args, 0, "random")?;
            let u = check_int(args, 1, "random")?;
            if l > u {
                return Err(bad_arg(1, "random", "interval is empty"));
            }
            Ok(vec![num((r * (u as f64 - l as f64 + 1.0)).floor() + l as f64)])
        }
        _ => Err(rt("wrong number of arguments")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(args: Vec<Value>) -> String {
        let mut vm = Vm::new();
        let r = str_format(&mut vm, &args).unwrap();
        r[0].as_str().unwrap().to_owned()
    }

    fn n(x: f32) -> Value {
        Value::Number(x)
    }

    fn s(x: &str) -> Value {
        Value::str(x)
    }

    #[test]
    fn format_conversions() {
        assert_eq!(fmt(vec![s("%d|%5d|%-4d|%03d"), n(7.0), n(42.0), n(3.0), n(5.0)]), "7|   42|3   |005");
        assert_eq!(fmt(vec![s("%s-%s"), s("a"), n(12.0)]), "a-12");
        assert_eq!(fmt(vec![s("%.2f %5.1f"), n(3.25), n(-2.26)]), "3.25  -2.3");
        assert_eq!(fmt(vec![s("%x %X %o"), n(255.0), n(255.0), n(8.0)]), "ff FF 10");
        assert_eq!(fmt(vec![s("%g %g %g"), n(0.5), n(100000.0), n(1e20)]), "0.5 100000 1e+20");
        assert_eq!(fmt(vec![s("%e"), n(1234.5)]), "1.234500e+03");
        assert_eq!(
            fmt(vec![s("%q"), s("a\"b\n")]),
            r#""a\"b\
""#
        );
        assert_eq!(fmt(vec![s("100%% %.3s"), s("abcdef")]), "100% abc");
    }

    #[test]
    fn format_errors() {
        let mut vm = Vm::new();
        assert!(str_format(&mut vm, &[s("%d")]).is_err());
        assert!(str_format(&mut vm, &[s("%y"), n(1.0)]).is_err());
        assert!(str_format(&mut vm, &[s("%123d"), n(1.0)]).is_err());
    }

    #[test]
    fn format_respects_the_string_limit() {
        // %s, %q and %c write straight into the result, which is still bounded.
        let mut vm = Vm::new();
        let big = Value::str("a".repeat(MAX_STRING / 2 + 1));
        for f in ["%s%s", "%q%q"] {
            let Err(e) = str_format(&mut vm, &[s(f), big.clone(), big.clone()]) else { panic!("{f} accepted") };
            assert!(e.to_string().contains("too large"), "{f}: {e}");
        }
        let mut args = vec![Value::str(format!("%s{}", "%c".repeat(4)))];
        args.push(Value::str("a".repeat(MAX_STRING - 1)));
        args.extend((0..4).map(|_| n(65.0)));
        let Err(e) = str_format(&mut vm, &args) else { panic!("%c accepted") };
        assert!(e.to_string().contains("too large"), "{e}");
        // Exactly at the limit is still allowed.
        let r = str_format(&mut vm, &[s("%s"), Value::str("a".repeat(MAX_STRING))]).unwrap();
        assert_eq!(r[0].as_str().unwrap().len(), MAX_STRING);
    }
}
