//! Running a mission script with recording engine functions.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use swbf_assets::script::lua50::{self, Constant, Function, Instr, OpCode};
use swbf_assets::script::vm::{LuaFunction, TableRef, Value, Vm, VmError, native};

use super::{Arg, BleedThreshold, EngineCall, Error, ObjectiveSetup, Phase, Result};

/// How deep and how wide tables are copied into an [`Arg`].
const MAX_ARG_DEPTH: usize = 6;
const MAX_ARG_ENTRIES: usize = 512;
/// How far the call analysis scans forward from a `GETGLOBAL`.
const MAX_SCAN: usize = 512;
/// How long an `__index` chain is followed.
const MAX_CLASS_DEPTH: usize = 16;

/// What a run produced, before interpretation.
pub(super) struct Recording {
    pub calls: Vec<EngineCall>,
    pub objectives: Vec<ObjectiveSetup>,
    /// Extra `CommandPost:New` fields by (objective index, post name).
    pub command_post_fields: HashMap<(usize, String), BTreeMap<String, Arg>>,
    /// Arguments of every `SetupTeams` call.
    pub setup_teams: Vec<Arg>,
    pub printed: Vec<String>,
}

/// Mutable state shared by the recording natives.
struct State {
    calls: Vec<EngineCall>,
    phase: Phase,
    /// Last handle returned by a synthesized `Add*`/`Create*`/`On*` call.
    handles: u32,
    /// Tickets per team, for `GetReinforcementCount`.
    tickets: BTreeMap<i32, f32>,
    /// `self` of every `Objective.Start` call.
    objectives: Vec<TableRef>,
    setup_teams: Vec<Arg>,
}

fn runtime(msg: impl Into<String>) -> VmError {
    VmError::Runtime { message: msg.into(), location: None }
}

/// Run `chunk` (the mission `name`) as the engine does.
pub(super) fn run(
    name: &str,
    chunk: &lua50::Chunk,
    scripts: Rc<HashMap<String, Rc<lua50::Chunk>>>,
    broken: Rc<HashMap<String, String>>,
) -> Result<Recording> {
    let mut vm = Vm::new();
    vm.set_stub_globals(false);
    // The VM's own DeleteEntity only collects names; record it like any
    // other engine call instead.
    vm.set_global("DeleteEntity", Value::Nil);
    let st = Rc::new(RefCell::new(State {
        calls: Vec::new(),
        phase: Phase::Main,
        handles: 0,
        tickets: BTreeMap::new(),
        objectives: Vec::new(),
        setup_teams: Vec::new(),
    }));
    {
        let st = st.clone();
        vm.register("ScriptCB_DoFile", move |vm, args| {
            st.borrow_mut().record("ScriptCB_DoFile", args, None);
            let file = args
                .first()
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase)
                .ok_or_else(|| runtime("ScriptCB_DoFile: expected a script name"))?;
            if let Some(msg) = broken.get(&file) {
                return Err(runtime(format!("script {file} does not parse: {msg}")));
            }
            let chunk = scripts
                .get(&file)
                .cloned()
                .ok_or_else(|| runtime(format!("script {file} not found in mission.lvl")))?;
            run_chunk(vm, &st, &chunk.main, &file)?;
            Ok(vec![])
        });
    }
    run_chunk(&mut vm, &st, &chunk.main, name).map_err(|source| Error::Script { what: name.to_owned(), source })?;
    let entry_points = [
        (Phase::PreInit, "ScriptPreInit", false),
        (Phase::Init, "ScriptInit", true),
        (Phase::PostLoad, "ScriptPostLoad", true),
    ];
    for (phase, function, required) in entry_points {
        let f = vm.global(function);
        if !matches!(f, Value::Function(_)) {
            if required {
                return Err(Error::MissingEntryPoint { mission: name.to_owned(), function });
            }
            continue;
        }
        st.borrow_mut().phase = phase;
        vm.call(&f, &[]).map_err(|source| Error::Script { what: format!("{name}: {function}"), source })?;
    }

    let mut s = st.borrow_mut();
    let mut command_post_fields = HashMap::new();
    let objectives =
        s.objectives.iter().enumerate().map(|(i, t)| objective_setup(&vm, t, i, &mut command_post_fields)).collect();
    Ok(Recording {
        calls: std::mem::take(&mut s.calls),
        objectives,
        command_post_fields,
        setup_teams: std::mem::take(&mut s.setup_teams),
        printed: vm.printed().to_vec(),
    })
}

/// Give every engine function `f` calls a recorder (unless the name is
/// already defined), run it, then wrap the script functions we watch.
fn run_chunk(vm: &mut Vm, st: &Rc<RefCell<State>>, f: &Function, name: &str) -> std::result::Result<(), VmError> {
    let mut names = BTreeSet::new();
    called_globals(f, &mut names);
    for n in names {
        if vm.global(&n).is_nil() {
            let st = st.clone();
            let id = n.clone();
            vm.register(&n, move |_, args| {
                let mut s = st.borrow_mut();
                let result = s.synth_return(&id, args);
                s.record(&id, args, result.first());
                Ok(result)
            });
        }
    }
    vm.exec(f, name)?;
    install_hooks(vm, st);
    Ok(())
}

/// Wrap `Objective.Start` and `SetupTeams` (once each) to see their
/// arguments.
fn install_hooks(vm: &mut Vm, st: &Rc<RefCell<State>>) {
    if let Value::Table(objective) = vm.global("Objective") {
        let start = objective.get_str("Start");
        if matches!(start, Value::Function(LuaFunction::Lua(_))) {
            let st = st.clone();
            objective.set_str(
                "Start",
                native("Objective.Start", move |vm, args| {
                    if let Some(Value::Table(t)) = args.first() {
                        let mut s = st.borrow_mut();
                        if !s.objectives.iter().any(|o| o.ptr_eq(t)) {
                            s.objectives.push(t.clone());
                        }
                    }
                    vm.call(&start, args)
                }),
            );
        }
    }
    let setup = vm.global("SetupTeams");
    if matches!(setup, Value::Function(LuaFunction::Lua(_))) {
        let st = st.clone();
        vm.register("SetupTeams", move |vm, args| {
            st.borrow_mut().setup_teams.push(to_arg(args.first().unwrap_or(&Value::Nil), 0));
            vm.call(&setup, args)
        });
    }
}

/// `name` starts with `prefix` followed by an uppercase letter
/// (`IsCampaign` for `Is`, not `Issue`).
fn starts_with_word(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix).is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()))
}

impl State {
    fn record(&mut self, name: &str, args: &[Value], result: Option<&Value>) {
        self.calls.push(EngineCall {
            name: name.to_owned(),
            args: args.iter().map(|a| to_arg(a, 0)).collect(),
            phase: self.phase,
            result: result.map(|r| to_arg(r, 0)),
        });
    }

    /// The value a recorded engine function returns. Synthesized so that
    /// scripts take their normal (single-player, PC, fresh mission) path.
    fn synth_return(&mut self, name: &str, args: &[Value]) -> Vec<Value> {
        let num = |i: usize| args.get(i).and_then(Value::to_number);
        let team = num(0).map(|n| n as i32);
        match name {
            "SetReinforcementCount" => {
                if let (Some(t), Some(n)) = (team, num(1)) {
                    self.tickets.insert(t, n);
                }
                vec![]
            }
            "AddReinforcements" => {
                if let (Some(t), Some(n)) = (team, num(1)) {
                    *self.tickets.entry(t).or_insert(0.0) += n;
                }
                vec![]
            }
            "GetReinforcementCount" => {
                vec![Value::Number(team.and_then(|t| self.tickets.get(&t).copied()).unwrap_or(0.0))]
            }
            "ScriptCB_GetPlatform" => vec![Value::str("PC")],
            "FindTimer" => vec![],
            "CreateTimer" => vec![args.first().cloned().unwrap_or_else(|| Value::str("timer"))],
            _ if ["Is", "Can", "ScriptCB_Is", "ScriptCB_In"].iter().any(|p| starts_with_word(name, p)) => {
                vec![Value::Bool(false)]
            }
            _ if (starts_with_word(name, "Get") || starts_with_word(name, "ScriptCB_Get"))
                && (name.ends_with("Name") || name.ends_with("Filename")) =>
            {
                vec![Value::str("")]
            }
            _ if starts_with_word(name, "Get") || starts_with_word(name, "ScriptCB_Get") => vec![Value::Number(0.0)],
            _ if ["Add", "Create", "Open", "On", "Spawn"].iter().any(|p| starts_with_word(name, p)) => {
                self.handles += 1;
                vec![Value::Number(self.handles as f32)]
            }
            _ => vec![],
        }
    }
}

/// Copy a VM value out (tables to [`MAX_ARG_DEPTH`] levels and
/// [`MAX_ARG_ENTRIES`] entries).
pub(super) fn to_arg(v: &Value, depth: usize) -> Arg {
    match v {
        Value::Nil => Arg::Nil,
        Value::Bool(b) => Arg::Bool(*b),
        Value::Number(n) => Arg::Number(*n),
        Value::Str(s) => Arg::Str(s.to_str_lossy().into_owned()),
        Value::Function(_) => Arg::Function,
        Value::Table(t) if depth < MAX_ARG_DEPTH => Arg::Table(
            t.pairs().iter().take(MAX_ARG_ENTRIES).map(|(k, v)| (to_arg(k, depth + 1), to_arg(v, depth + 1))).collect(),
        ),
        Value::Table(_) => Arg::Str("<table>".into()),
        other => Arg::Str(format!("<{}>", other.to_display())),
    }
}

/// A scalar (boolean, number, string) as an [`Arg`].
fn scalar(v: &Value) -> Option<Arg> {
    matches!(v, Value::Bool(_) | Value::Number(_) | Value::Str(_)).then(|| to_arg(v, 0))
}

/// Read a started objective: class, effective scalar fields, command
/// posts, bleed thresholds.
fn objective_setup(
    vm: &Vm,
    t: &TableRef,
    index: usize,
    cp_fields: &mut HashMap<(usize, String), BTreeMap<String, Arg>>,
) -> ObjectiveSetup {
    let class = t.metatable().and_then(|m| {
        vm.globals().pairs().into_iter().find_map(|(k, v)| match (k, v) {
            (Value::Str(k), Value::Table(v)) if v.ptr_eq(&m) => Some(k.to_str_lossy().into_owned()),
            _ => None,
        })
    });
    let mut fields = BTreeMap::new();
    let mut cur = Some(t.clone());
    for _ in 0..MAX_CLASS_DEPTH {
        let Some(c) = cur.take() else { break };
        for (k, v) in c.pairs() {
            if let (Value::Str(k), Some(v)) = (&k, scalar(&v)) {
                fields.entry(k.to_str_lossy().into_owned()).or_insert(v);
            }
        }
        cur = c.metatable().and_then(|m| m.get_str("__index").as_table().cloned()).filter(|n| !n.ptr_eq(&c));
    }
    let mut command_posts = Vec::new();
    if let Value::Table(cps) = t.get_str("commandPosts") {
        for (k, v) in cps.pairs() {
            let Some(name) = k.as_str().map(str::to_owned) else { continue };
            if let Value::Table(cp) = v {
                let extra: BTreeMap<String, Arg> = cp
                    .pairs()
                    .iter()
                    .filter_map(|(k, v)| Some((k.as_str()?.to_owned(), scalar(v)?)))
                    .filter(|(k, _)| k != "name")
                    .collect();
                if !extra.is_empty() {
                    cp_fields.insert((index, name.clone()), extra);
                }
            }
            command_posts.push(name);
        }
    }
    let mut bleed_thresholds = Vec::new();
    if let Value::Table(rates) = t.get_str("bleedRates") {
        for (team, per) in rates.pairs() {
            let Value::Table(per) = per else { continue };
            for (threshold, rate) in per.pairs() {
                bleed_thresholds.push(BleedThreshold {
                    team: to_arg(&team, 0),
                    threshold: to_arg(&threshold, 0),
                    rate: to_arg(&rate, 0),
                });
            }
        }
    }
    ObjectiveSetup { class, fields, command_posts, bleed_thresholds }
}

/// Names of the globals `f` (and its nested functions) reads and then
/// calls: `GETGLOBAL r, name` whose register is next used as the function
/// of a `CALL`/`TAILCALL`, before anything else overwrites or consumes it.
pub(super) fn called_globals(f: &Function, out: &mut BTreeSet<String>) {
    let code: Vec<Option<Instr>> = f.code.iter().map(|&w| Instr::decode(w)).collect();
    for (pc, i) in code.iter().enumerate() {
        let Some(i) = i else { continue };
        if i.op != OpCode::GetGlobal {
            continue;
        }
        let Some(Constant::String(name)) = f.constants.get(i.bx() as usize) else { continue };
        let Ok(name) = std::str::from_utf8(name) else { continue };
        if is_called(f, &code, pc, i.a) {
            out.insert(name.to_owned());
        }
    }
    for p in &f.protos {
        called_globals(p, out);
    }
}

/// Whether register `r`, loaded at `pc`, is called before it is replaced.
fn is_called(f: &Function, code: &[Option<Instr>], pc: usize, r: u32) -> bool {
    let mut j = pc + 1;
    let end = code.len().min(pc + 1 + MAX_SCAN);
    while j < end {
        let Some(i) = code[j] else { return false };
        j += 1;
        let verdict = match i.op {
            OpCode::Call | OpCode::TailCall if i.a == r => Some(true),
            // `r` was an argument of an enclosing call.
            OpCode::Call | OpCode::TailCall if i.a < r => Some(false),
            OpCode::Closure if i.a == r => Some(false),
            OpCode::Closure => {
                // Skip the MOVE/GETUPVAL pseudo-instructions that name the
                // closure's upvalues; they are not executed.
                j += f.protos.get(i.bx() as usize).map_or(0, |p| usize::from(p.nups));
                None
            }
            OpCode::Return => Some(false),
            OpCode::LoadNil if (i.a..=i.b).contains(&r) => Some(false),
            OpCode::SelfOp if i.a == r || i.a + 1 == r => Some(false),
            OpCode::TForLoop if i.a <= r => Some(false),
            OpCode::Move
            | OpCode::LoadK
            | OpCode::LoadBool
            | OpCode::GetUpval
            | OpCode::GetGlobal
            | OpCode::GetTable
            | OpCode::NewTable
            | OpCode::Add
            | OpCode::Sub
            | OpCode::Mul
            | OpCode::Div
            | OpCode::Pow
            | OpCode::Unm
            | OpCode::Not
            | OpCode::Concat
            | OpCode::Test
            | OpCode::ForLoop
                if i.a == r =>
            {
                Some(false)
            }
            // Nothing written to `r` (SETGLOBAL, SETUPVAL, SETTABLE, JMP,
            // EQ/LT/LE, SETLIST(O), CLOSE, TFORPREP, or another register).
            _ => None,
        };
        if let Some(v) = verdict {
            return v;
        }
    }
    false
}
