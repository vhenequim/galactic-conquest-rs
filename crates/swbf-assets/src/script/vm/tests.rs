//! Interpreter tests: hand-assembled chunks for each opcode family, limits,
//! stubs, and (when an install is present) the real shell scripts.

use super::*;
use crate::script::lua50::{Constant, Function, Instr, MAXSTACK, OpCode, OpCode::*};

const K: u32 = MAXSTACK;

fn abc(op: OpCode, a: u32, b: u32, c: u32) -> Instr {
    Instr { op, a, b, c }
}

fn abx(op: OpCode, a: u32, bx: u32) -> Instr {
    Instr::abx(op, a, bx)
}

fn asbx(op: OpCode, a: u32, sbx: i32) -> Instr {
    Instr::asbx(op, a, sbx)
}

fn num(n: f32) -> Constant {
    Constant::Number(n)
}

fn s(x: &str) -> Constant {
    Constant::String(x.as_bytes().to_vec())
}

/// A function with the given shape. `max_stack` is the register count.
fn func(
    params: u8,
    vararg: bool,
    nups: u8,
    max_stack: u8,
    k: Vec<Constant>,
    protos: Vec<Function>,
    code: Vec<Instr>,
) -> Function {
    Function {
        source: None,
        line_defined: 0,
        nups,
        num_params: params,
        is_vararg: u8::from(vararg),
        max_stack,
        line_info: vec![],
        locvars: vec![],
        upvalue_names: vec![],
        constants: k,
        protos,
        code: code.into_iter().map(Instr::encode).collect(),
    }
}

fn main_fn(max_stack: u8, k: Vec<Constant>, protos: Vec<Function>, code: Vec<Instr>) -> Function {
    func(0, false, 0, max_stack, k, protos, code)
}

fn run(f: &Function) -> Vec<Value> {
    let mut vm = Vm::new();
    vm.exec(f, "test").unwrap()
}

fn as_num(v: &Value) -> f32 {
    v.as_number().unwrap_or_else(|| panic!("not a number: {v:?}"))
}

#[test]
fn arithmetic_concat_and_multiple_returns() {
    // local a, b = 2, 3; return a * b + 1, a .. b, -a, 2 ^ 3, 7 / 2
    let f = main_fn(
        8,
        vec![num(2.0), num(3.0), num(1.0), num(7.0)],
        vec![],
        vec![
            abx(LoadK, 0, 0),
            abx(LoadK, 1, 1),
            abc(Mul, 2, 0, 1),
            abc(Add, 2, 2, K + 2),
            abc(Concat, 3, 0, 1),
            abc(Unm, 4, 0, 0),
            abc(Pow, 5, K, K + 1),
            abc(Div, 6, K + 3, K),
            abc(Return, 2, 6, 0),
        ],
    );
    let r = run(&f);
    assert_eq!(as_num(&r[0]), 7.0);
    assert_eq!(r[1].as_str(), Some("23"));
    assert_eq!(as_num(&r[2]), -2.0);
    assert_eq!(as_num(&r[3]), 8.0);
    assert_eq!(as_num(&r[4]), 3.5);
}

#[test]
fn closure_counter_keeps_closed_upvalue() {
    // function mk() local n = 0; return function() n = n + 1; return n end end
    // local c = mk(); c(); c(); return c()
    let inner = func(
        0,
        false,
        1,
        2,
        vec![num(1.0)],
        vec![],
        vec![
            abc(GetUpval, 0, 0, 0),
            abc(Add, 0, 0, K),
            abc(SetUpval, 0, 0, 0),
            abc(GetUpval, 0, 0, 0),
            abc(Return, 0, 2, 0),
            abc(Return, 0, 1, 0),
        ],
    );
    let mk = func(
        0,
        false,
        0,
        2,
        vec![num(0.0)],
        vec![inner],
        vec![abx(LoadK, 0, 0), abx(Closure, 1, 0), abc(Move, 0, 0, 0), abc(Return, 1, 2, 0), abc(Return, 0, 1, 0)],
    );
    let f = main_fn(
        3,
        vec![],
        vec![mk],
        vec![
            abx(Closure, 0, 0),
            abc(Move, 1, 0, 0),
            abc(Call, 1, 1, 2),
            abc(Move, 2, 1, 0),
            abc(Call, 2, 1, 1),
            abc(Move, 2, 1, 0),
            abc(Call, 2, 1, 1),
            abc(Move, 2, 1, 0),
            abc(Call, 2, 1, 2),
            abc(Return, 2, 2, 0),
        ],
    );
    assert_eq!(as_num(&run(&f)[0]), 3.0);
}

#[test]
fn close_gives_each_iteration_its_own_upvalue() {
    // local fs = {}; for i = 1, 3 do local j = i; fs[i] = function() return j end end
    // return fs[1](), fs[3](), fs[2] ~= fs[3]
    let inner =
        func(0, false, 1, 1, vec![], vec![], vec![abc(GetUpval, 0, 0, 0), abc(Return, 0, 2, 0), abc(Return, 0, 1, 0)]);
    let f = main_fn(
        7,
        vec![num(1.0), num(3.0), num(2.0)],
        vec![inner],
        vec![
            abc(NewTable, 0, 0, 0),     // 0
            abx(LoadK, 1, 0),           // 1 i = 1
            abx(LoadK, 2, 1),           // 2 limit 3
            abx(LoadK, 3, 0),           // 3 step 1
            abc(Sub, 1, 1, 3),          // 4
            asbx(Jmp, 0, 5),            // 5 -> 11
            abc(Move, 4, 1, 0),         // 6 j = i
            abx(Closure, 5, 0),         // 7
            abc(Move, 0, 4, 0),         // 8   upvalue j
            abc(SetTable, 0, 1, 5),     // 9 fs[i] = closure
            abc(Close, 4, 0, 0),        // 10
            asbx(ForLoop, 1, -6),       // 11 -> 6
            abc(GetTable, 4, 0, K),     // 12 fs[1]
            abc(Call, 4, 1, 2),         // 13
            abc(GetTable, 5, 0, K + 1), // 14 fs[3]
            abc(Call, 5, 1, 2),         // 15
            abc(Return, 4, 3, 0),       // 16
        ],
    );
    let r = run(&f);
    assert_eq!(as_num(&r[0]), 1.0);
    assert_eq!(as_num(&r[1]), 3.0);
}

#[test]
fn numeric_for_with_negative_step() {
    // local s = 0; for i = 10, 1, -3 do s = s + i end; return s
    let f = main_fn(
        4,
        vec![num(0.0), num(10.0), num(1.0), num(-3.0)],
        vec![],
        vec![
            abx(LoadK, 0, 0),
            abx(LoadK, 1, 1),
            abx(LoadK, 2, 2),
            abx(LoadK, 3, 3),
            abc(Sub, 1, 1, 3),
            asbx(Jmp, 0, 1),
            abc(Add, 0, 0, 1),
            asbx(ForLoop, 1, -2),
            abc(Return, 0, 2, 0),
        ],
    );
    assert_eq!(as_num(&run(&f)[0]), 22.0);
}

/// `local t = {10, 20, x = 5}; local s = 0; for k, v in <iter> do s = s + v end; return s`
fn generic_for(pairs_call: bool) -> Function {
    let mut code = vec![
        abc(NewTable, 0, 2, 1),
        abx(LoadK, 1, 0),
        abx(LoadK, 2, 1),
        abc(SetTable, 0, K + 2, K + 3),
        abx(SetList, 0, 1),
        abx(LoadK, 1, 4),
    ];
    if pairs_call {
        code.extend([abx(GetGlobal, 2, 5), abc(Move, 3, 0, 0), abc(Call, 2, 2, 4)]);
    } else {
        // Lua 5.0 compatibility form: `for k, v in t do`.
        code.extend([abc(Move, 2, 0, 0), abc(LoadNil, 3, 4, 0), abc(Move, 2, 0, 0)]);
    }
    code.extend([
        asbx(TForPrep, 2, 1),
        abc(Add, 1, 1, 5),
        abc(TForLoop, 2, 0, 1),
        asbx(Jmp, 0, -3),
        abc(Return, 1, 2, 0),
    ]);
    main_fn(6, vec![num(10.0), num(20.0), s("x"), num(5.0), num(0.0), s("pairs")], vec![], code)
}

#[test]
fn generic_for_with_pairs_and_tforprep_compat() {
    assert_eq!(as_num(&run(&generic_for(true))[0]), 35.0);
    assert_eq!(as_num(&run(&generic_for(false))[0]), 35.0);
}

#[test]
fn setlisto_takes_all_call_results() {
    // local function f() return 1, 2, 3 end; local t = {f()}; return table.getn(t), t[3]
    let f3 = func(
        0,
        false,
        0,
        3,
        vec![num(1.0), num(2.0), num(3.0)],
        vec![],
        vec![abx(LoadK, 0, 0), abx(LoadK, 1, 1), abx(LoadK, 2, 2), abc(Return, 0, 4, 0)],
    );
    let f = main_fn(
        5,
        vec![s("table"), s("getn"), num(3.0)],
        vec![f3],
        vec![
            abx(Closure, 0, 0),
            abc(NewTable, 1, 0, 0),
            abc(Move, 2, 0, 0),
            abc(Call, 2, 1, 0),
            abx(SetListO, 1, 0),
            abx(GetGlobal, 2, 0),
            abc(GetTable, 2, 2, K + 1),
            abc(Move, 3, 1, 0),
            abc(Call, 2, 2, 2),
            abc(GetTable, 3, 1, K + 2),
            abc(Return, 2, 3, 0),
        ],
    );
    let r = run(&f);
    assert_eq!(as_num(&r[0]), 3.0);
    assert_eq!(as_num(&r[1]), 3.0);
}

#[test]
fn self_varargs_and_tailcall() {
    // local obj = {v = 4}; function obj.get(self, ...) return self.v + arg.n end
    // return obj:get(1, 2)
    let get = func(
        1,
        true,
        0,
        4,
        vec![s("v"), s("n")],
        vec![],
        vec![abc(GetTable, 2, 0, K), abc(GetTable, 3, 1, K + 1), abc(Add, 2, 2, 3), abc(Return, 2, 2, 0)],
    );
    let f = main_fn(
        5,
        vec![s("v"), num(4.0), s("get"), num(1.0), num(2.0)],
        vec![get],
        vec![
            abc(NewTable, 0, 0, 2),
            abc(SetTable, 0, K, K + 1),
            abx(Closure, 1, 0),
            abc(SetTable, 0, K + 2, 1),
            abc(SelfOp, 1, 0, K + 2),
            abx(LoadK, 3, 3),
            abx(LoadK, 4, 4),
            abc(TailCall, 1, 4, 0),
            abc(Return, 1, 0, 0),
        ],
    );
    assert_eq!(as_num(&run(&f)[0]), 6.0);
}

#[test]
fn comparisons_test_and_loadbool() {
    // local a, b = 1, 2; local x = a < b; local y = a == b; y = y or "no"
    // local z = nil; return x, y, z, a <= b, "a" < "b"
    let f = main_fn(
        8,
        vec![num(1.0), num(2.0), s("no"), s("a"), s("b")],
        vec![],
        vec![
            abx(LoadK, 0, 0),         // 0
            abx(LoadK, 1, 1),         // 1
            abc(Lt, 1, 0, 1),         // 2
            asbx(Jmp, 0, 1),          // 3 -> 5
            abc(LoadBool, 2, 0, 1),   // 4
            abc(LoadBool, 2, 1, 0),   // 5
            abc(Eq, 1, 0, 1),         // 6
            asbx(Jmp, 0, 1),          // 7 -> 9
            abc(LoadBool, 3, 0, 1),   // 8
            abc(LoadBool, 3, 1, 0),   // 9
            abc(Test, 3, 3, 1),       // 10
            asbx(Jmp, 0, 1),          // 11 -> 13
            abx(LoadK, 3, 2),         // 12
            abc(LoadNil, 4, 4, 0),    // 13
            abc(Le, 1, 0, 1),         // 14
            asbx(Jmp, 0, 1),          // 15 -> 17
            abc(LoadBool, 5, 0, 1),   // 16
            abc(LoadBool, 5, 1, 0),   // 17
            abc(Lt, 1, K + 3, K + 4), // 18
            asbx(Jmp, 0, 1),          // 19 -> 21
            abc(LoadBool, 6, 0, 1),   // 20
            abc(LoadBool, 6, 1, 0),   // 21
            abc(Return, 2, 6, 0),     // 22
        ],
    );
    let r = run(&f);
    assert_eq!(r[0].as_bool(), Some(true));
    assert_eq!(r[1].as_str(), Some("no"));
    assert!(r[2].is_nil());
    assert_eq!(r[3].as_bool(), Some(true));
    assert_eq!(r[4].as_bool(), Some(true));
}

#[test]
fn instruction_budget_stops_infinite_loop() {
    let f = main_fn(1, vec![], vec![], vec![asbx(Jmp, 0, -1), abc(Return, 0, 1, 0)]);
    let mut vm = Vm::new();
    vm.set_limits(Limits { instructions: 10_000, ..Limits::default() });
    assert!(matches!(vm.exec(&f, "loop"), Err(VmError::Budget(10_000))));
    assert!(vm.instructions_executed() > 10_000);
}

#[test]
fn concat_respects_the_string_limit() {
    // local s = "aaaaaaaa"; s = s .. s (22 times, unrolled): 32 MiB, past the limit.
    // A loop doing this would double the string every few instructions, faster
    // than the instruction budget can stop it.
    let mut code = vec![abx(LoadK, 0, 0)];
    for _ in 0..22 {
        code.extend([abc(Move, 1, 0, 0), abc(Move, 2, 0, 0), abc(Concat, 0, 1, 2)]);
    }
    code.push(abc(Return, 0, 2, 0));
    let f = main_fn(3, vec![s("aaaaaaaa")], vec![], code);
    let Err(e) = Vm::new().exec(&f, "concat") else { panic!("32 MiB string accepted") };
    assert!(e.to_string().contains("too large"), "{e}");
    // 21 doublings (16 MiB) are still allowed.
    let mut code = vec![abx(LoadK, 0, 0)];
    for _ in 0..21 {
        code.extend([abc(Move, 1, 0, 0), abc(Move, 2, 0, 0), abc(Concat, 0, 1, 2)]);
    }
    code.push(abc(Return, 0, 2, 0));
    let f = main_fn(3, vec![s("aaaaaaaa")], vec![], code);
    let r = run(&f);
    assert_eq!(r[0].as_str().map(str::len), Some(16 << 20));
}

#[test]
fn call_depth_limit_stops_recursion() {
    // function rec() rec() end; rec()
    let rec = func(
        0,
        false,
        0,
        1,
        vec![s("rec")],
        vec![],
        vec![abx(GetGlobal, 0, 0), abc(Call, 0, 1, 1), abc(Return, 0, 1, 0)],
    );
    let f = main_fn(
        1,
        vec![s("rec")],
        vec![rec],
        vec![abx(Closure, 0, 0), abx(SetGlobal, 0, 0), abx(GetGlobal, 0, 0), abc(Call, 0, 1, 1), abc(Return, 0, 1, 0)],
    );
    let mut vm = Vm::new();
    assert!(matches!(vm.exec(&f, "rec"), Err(VmError::Depth(_))));
    // The VM is still usable afterwards.
    assert!(vm.stack.is_empty() && vm.depth == 0);
    vm.set_limits(Limits { call_depth: 10, ..Limits::default() });
    assert!(matches!(vm.call_global("rec", &[]), Err(VmError::Depth(10))));
}

#[test]
fn stubs_constructors_and_delete_entity() {
    // local s = NewIFShellScreen({a = 1}); DeleteEntity("tat")
    // local w = ScriptCB_Foo().bar.baz .. "x"; ScriptCB_Bar.x = 5; gone = nil
    // return s.a, w, gone, type(w)
    let f = main_fn(
        7,
        vec![
            s("NewIFShellScreen"),
            s("a"),
            num(1.0),
            s("DeleteEntity"),
            s("tat"),
            s("ScriptCB_Foo"),
            s("bar"),
            s("baz"),
            s("x"),
            s("ScriptCB_Bar"),
            num(5.0),
            s("gone"),
            s("type"),
        ],
        vec![],
        vec![
            abx(GetGlobal, 0, 0),
            abc(NewTable, 1, 0, 1),
            abc(SetTable, 1, K + 1, K + 2),
            abc(Call, 0, 2, 2),
            abx(GetGlobal, 1, 3),
            abx(LoadK, 2, 4),
            abc(Call, 1, 2, 1),
            abx(GetGlobal, 1, 5),
            abc(Call, 1, 1, 2),
            abc(GetTable, 1, 1, K + 6),
            abc(GetTable, 1, 1, K + 7),
            abx(LoadK, 2, 8),
            abc(Concat, 1, 1, 2),
            abx(GetGlobal, 2, 9),
            abc(SetTable, 2, K + 8, K + 10),
            abc(LoadNil, 2, 2, 0),
            abx(SetGlobal, 2, 11),
            abc(GetTable, 2, 0, K + 1),
            abc(Move, 3, 1, 0),
            abx(GetGlobal, 4, 11),
            abx(GetGlobal, 5, 12),
            abc(Move, 6, 1, 0),
            abc(Call, 5, 2, 2),
            abc(Return, 2, 5, 0),
        ],
    );
    let mut vm = Vm::new();
    let r = vm.exec(&f, "stubs").unwrap();
    assert_eq!(as_num(&r[0]), 1.0);
    match &r[1] {
        Value::Stub(s) => assert!(s.name().starts_with("ScriptCB_Foo().bar.baz"), "{}", s.name()),
        v => panic!("expected a stub, got {v:?}"),
    }
    assert!(r[2].is_nil());
    assert_eq!(r[3].as_str(), Some("userdata"));
    assert_eq!(vm.deleted_entities(), ["tat"]);
    assert_eq!(vm.stub_calls(), 2);

    // With stubs off, the unknown global is nil and calling it fails.
    let mut vm = Vm::new();
    vm.set_stub_globals(false);
    let e = vm.exec(&f, "nostubs").unwrap_err();
    assert!(e.to_string().contains("attempt to call a nil value"), "{e}");
}

#[test]
fn runtime_errors_carry_location() {
    let f = main_fn(1, vec![], vec![], vec![abc(LoadNil, 0, 0, 0), abc(Call, 0, 1, 1), abc(Return, 0, 1, 0)]);
    let e = Vm::new().exec(&f, "chunk").unwrap_err();
    assert_eq!(e.to_string(), "attempt to call a nil value (at chunk:main [2])");
    // Indexing a number, comparing mixed types, bad arithmetic.
    for code in [
        vec![abx(LoadK, 0, 0), abc(GetTable, 0, 0, K), abc(Return, 0, 1, 0)],
        vec![abc(Lt, 1, K, K + 1), asbx(Jmp, 0, 0), abc(Return, 0, 1, 0)],
        vec![abc(Add, 0, K, K + 1), abc(Return, 0, 1, 0)],
    ] {
        let f = main_fn(1, vec![num(1.0), s("x")], vec![], code);
        assert!(matches!(Vm::new().exec(&f, "e"), Err(VmError::Runtime { location: Some(_), .. })));
    }
}

#[test]
fn invalid_chunk_is_rejected_at_load() {
    let f = main_fn(1, vec![], vec![], vec![abx(LoadK, 0, 5), abc(Return, 0, 1, 0)]);
    assert!(matches!(Vm::new().load(&f, "bad"), Err(VmError::Chunk(_))));
    let f = main_fn(1, vec![], vec![], vec![abc(Move, 9, 0, 0), abc(Return, 0, 1, 0)]);
    assert!(matches!(Vm::new().load(&f, "bad"), Err(VmError::Chunk(_))));
}

struct Fixed(f64);

impl RandomSource for Fixed {
    fn next_unit(&mut self) -> f64 {
        self.0
    }
}

#[test]
fn natives_from_lua_and_injected_random() {
    // return math.random(3), string.find("tat2c_con", "con$"), string.format("%s=%d", "x", 4)
    let f = main_fn(
        8,
        vec![s("math"), s("random"), num(3.0), s("string"), s("find"), s("tat2c_con"), s("con$"), s("format")],
        vec![],
        vec![
            abx(GetGlobal, 0, 0),
            abc(GetTable, 0, 0, K + 1),
            abx(LoadK, 1, 2),
            abc(Call, 0, 2, 2),
            abx(GetGlobal, 1, 3),
            abc(GetTable, 1, 1, K + 4),
            abx(LoadK, 2, 5),
            abx(LoadK, 3, 6),
            abc(Call, 1, 3, 0),
            abc(Return, 0, 0, 0),
        ],
    );
    let mut vm = Vm::new();
    vm.set_random(Box::new(Fixed(0.999)));
    let r = vm.exec(&f, "natives").unwrap();
    assert_eq!(r.iter().map(as_num).collect::<Vec<_>>(), [3.0, 7.0, 9.0]);
    vm.set_random(Box::new(Fixed(0.0)));
    assert_eq!(as_num(&vm.exec(&f, "natives").unwrap()[0]), 1.0);
}

#[test]
fn seeded_random_is_deterministic() {
    let mut a = SeededRandom::new(7);
    let mut b = SeededRandom::new(7);
    for _ in 0..100 {
        let x = a.next_unit();
        assert_eq!(x, b.next_unit());
        assert!((0.0..1.0).contains(&x));
    }
}

#[test]
fn table_library() {
    let mut vm = Vm::new();
    let t = TableRef::new();
    let tv = Value::Table(t.clone());
    let table = vm.global("table");
    let insert = vm.index(&table, &Value::str("insert")).unwrap();
    let remove = vm.index(&table, &Value::str("remove")).unwrap();
    for x in [1.0, 2.0, 3.0] {
        vm.call(&insert, &[tv.clone(), Value::Number(x)]).unwrap();
    }
    vm.call(&insert, &[tv.clone(), Value::Number(1.0), Value::str("first")]).unwrap();
    assert_eq!(t.getn(), 4);
    assert_eq!(t.get_int(1).as_str(), Some("first"));
    let r = vm.call(&remove, std::slice::from_ref(&tv)).unwrap();
    assert_eq!(as_num(&r[0]), 3.0);
    assert_eq!(t.getn(), 3);
    let sort = vm.index(&table, &Value::str("sort")).unwrap();
    let u = TableRef::from_table(Table::from_values(vec![Value::Number(3.0), Value::Number(1.0), Value::Number(2.0)]));
    vm.call(&sort, &[Value::Table(u.clone())]).unwrap();
    assert_eq!(u.sequence().iter().map(as_num).collect::<Vec<_>>(), [1.0, 2.0, 3.0]);
    // A huge insert position is bounded by the instruction budget.
    vm.set_limits(Limits { instructions: 1_000, ..Limits::default() });
    let r = vm.call(&insert, &[tv.clone(), Value::Number(-1e30), Value::Nil]);
    assert!(matches!(r, Err(VmError::Budget(_))));
}

#[test]
fn lua_iterator_in_generic_for() {
    // local sum = 0; for i in function(s, i) if i < 3 then return i + 1 end end, nil, 0 do
    // sum = sum + i end; return sum
    let iter = func(
        2,
        false,
        0,
        3,
        vec![num(3.0), num(1.0)],
        vec![],
        vec![abc(Lt, 0, 1, K), asbx(Jmp, 0, 2), abc(Add, 2, 1, K + 1), abc(Return, 2, 2, 0), abc(Return, 0, 1, 0)],
    );
    let f = main_fn(
        5,
        vec![num(0.0)],
        vec![iter],
        vec![
            abx(LoadK, 0, 0),
            abx(Closure, 1, 0),
            abc(LoadNil, 2, 2, 0),
            abx(LoadK, 3, 0),
            asbx(TForPrep, 1, 1),
            abc(Add, 0, 0, 3),
            abc(TForLoop, 1, 0, 0),
            asbx(Jmp, 0, -3),
            abc(Return, 0, 2, 0),
        ],
    );
    assert_eq!(as_num(&run(&f)[0]), 6.0);
}

#[test]
fn index_metamethod_recursion_hits_native_limit() {
    // __index = function(t, k) return t[k] end, recursing through Rust.
    let index = func(2, false, 0, 3, vec![], vec![], vec![abc(GetTable, 2, 0, 1), abc(Return, 2, 2, 0)]);
    let mut vm = Vm::new();
    let f = vm.load(&index, "idx").unwrap();
    let t = TableRef::new();
    let meta = TableRef::new();
    meta.set_str("__index", f);
    t.set_metatable(Some(meta));
    let r = vm.index(&Value::Table(t), &Value::str("x"));
    assert!(matches!(r, Err(VmError::NativeDepth(_))), "{r:?}");
    assert!(vm.stack.is_empty() && vm.frames.is_empty() && vm.depth == 0 && vm.native_depth == 0);
    // A stub table answers missing fields with named stubs.
    let this = vm.stub_table("this");
    match vm.index(&Value::Table(this), &Value::str("Foo")).unwrap() {
        Value::Stub(s) => assert_eq!(s.name(), "this.Foo"),
        v => panic!("{v:?}"),
    }
}

/// Random instruction words that pass validation run to completion or
/// fail with an error, never a panic or a hang.
#[test]
fn random_bytecode_never_panics() {
    let mut x: u64 = 0x1234_5678;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let mut ran = 0;
    for _ in 0..80_000 {
        let n = 2 + (next() % 12) as usize;
        let mut code: Vec<Instr> = (0..n)
            .map(|_| {
                let w = next() as u32;
                let op = OpCode::from_u8((w % 35) as u8).unwrap();
                let (a, b, c) =
                    (((w >> 6) % 8), ((w >> 10) % 8 + (w >> 30) * 128), ((w >> 16) % 8 + ((w >> 29) & 1) * 128));
                match op.mode() {
                    lua50::Mode::ABC => abc(op, a, b % 136, c % 136),
                    lua50::Mode::ABx => abx(op, a, (w >> 20) % 4),
                    lua50::Mode::AsBx => asbx(op, a, ((w >> 20) % 7) as i32 - 3),
                }
            })
            .collect();
        code.push(abc(Return, 0, 1, 0));
        let inner = func(1, true, 0, 8, vec![num(2.0)], vec![], vec![abc(Return, 0, 0, 0)]);
        let f = func(
            0,
            false,
            0,
            8,
            vec![num(1.0), s("x"), Constant::Nil, s("print"), num(0.5), s("t"), num(-1.0), s("math")],
            vec![inner],
            code,
        );
        if lua50::validate(&f, "fuzz").is_err() {
            continue;
        }
        let mut vm = Vm::new();
        vm.set_limits(Limits { instructions: 2_000, ..Limits::default() });
        let _ = vm.exec(&f, "fuzz");
        assert!(vm.frames.is_empty() && vm.depth == 0 && vm.native_depth == 0);
        ran += 1;
    }
    assert!(ran > 1_000, "only {ran} random functions validated");
}

/// Every `ifs_freeform_*` main chunk of the real `shell.lvl` runs in one
/// environment without error. Skipped when no install is found.
#[test]
fn real_freeform_main_chunks_run() {
    let Some(root) = crate::install::find() else {
        eprintln!("no install found; skipping");
        return;
    };
    let path = crate::install::lvl_dir(&root).join("shell.lvl");
    let bytes = std::fs::read(&path).unwrap();
    let chunk = ucfb::Chunk::root(&bytes).unwrap();
    let (scripts, _) = crate::script::scripts(chunk);
    let mut vm = Vm::new();
    let mut ran = 0;
    let mut names: Vec<_> = scripts.iter().filter(|s| s.name.starts_with("ifs_freeform")).collect();
    names.sort_by(|a, b| a.name.cmp(&b.name));
    for sc in names {
        let f = sc.parse().unwrap();
        vm.exec(&f.main, &sc.name).unwrap_or_else(|e| panic!("{}: {e}", sc.name));
        ran += 1;
    }
    assert!(ran >= 30, "only {ran} scripts");
    let ai = vm.global("ifs_freeform_ai");
    let ai = ai.as_table().expect("ifs_freeform_ai is a table");
    assert_eq!(ai.get_str("turncount").as_number(), Some(5.0));
    let costs = vm.global("ifs_purchase_unit_cost");
    assert_eq!(costs.as_table().unwrap().get_str("officer").as_number(), Some(180.0));
}
