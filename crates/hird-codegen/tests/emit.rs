// Copyright 2026 the Hird Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Erlang emission coverage: typed programs through the full pipeline
//! (parse → check → lower → emit), snapshotted as generated Erlang and — when
//! `erlc` is on the `PATH` — compiled with stock `erlc`.

use hird_ast::{AstNode, SourceFile};
use hird_codegen::{EmittedModule, emit_modules};
use hird_ir::IrModule;

/// Every fixture: `(module name, Hirð source)`. The erlc validation test
/// compiles all of them, so each snapshot is also a compile guarantee.
const PROGRAMS: &[(&str, &str)] = &[
    ("Math", MATH),
    ("Pick", PICK),
    ("Opt", OPT),
    ("Build", BUILD),
    ("Shadow", SHADOW),
    ("Funs", FUNS),
    ("Person", PERSON),
    ("Values", VALUES),
    ("Repo", REPO),
    ("Audited", AUDITED),
    ("Multi", MULTI),
    ("Deploy", DEPLOY),
    ("Eta", ETA),
    ("Boot", BOOT),
    ("Msg", MSG),
    ("Boom", BOOM),
    ("Ffi", FFI),
    ("Reserved", RESERVED),
    ("Workshop", WORKER),
    ("Clock", CLOCK),
    ("Duo", DUO),
    ("Echo", ECHO),
    ("Solo", SOLO),
    ("Tree", TREE),
    ("Fleet", FLEET),
    ("Nest", NEST),
    ("Drift", DRIFT),
    ("Idle", IDLE),
    ("Wire", WIRE),
    ("Timed", TIMED),
    ("Update", UPDATE),
    ("Generic", GENERIC),
    ("Lists", LISTS),
    ("Concat", CONCAT),
];

/// String concatenation: a chain flattens into one binary, literals splice
/// in as text, and a call, field read, or `if` operand is parenthesised.
const CONCAT: &str = "type alias Person = { first: String, last: String }\n\
     fn greet(name: String) -> String = \"hello, \" ++ name\n\
     fn full(p: Person) -> String = p.first ++ \" \" ++ p.last\n\
     fn shout(p: Person, loud: Bool) -> String =\n\
       greet(full(p)) ++ (if loud then \"!\" else \".\")\n\
     fn same(a: String, b: String) -> Bool = a ++ (b ++ \"\") == a ++ b";

/// Generic tools: shapes carry `{param, N}` in declaration order (`Pair`
/// mentions `b` first), each use passes the shapes it fixes — a predeclared
/// `Option` among them, and a `unit` slot for `Tag`'s unmentioned `a` —
/// and a tool used as a value carries its use's instantiation too.
const GENERIC: &str = "tool Echo<t> : { v: t } -> t\n\
     tool Pair<a, b> : { x: b, y: a } -> (a, b)\n\
     tool Tag<a, b> : { v: b } -> b\n\
     fn nums() -> Int ! {Tool<Echo>} = echo({ v: 1 })\n\
     fn maybe() -> Option<String> ! {Tool<Echo>} = echo({ v: Some(\"x\") })\n\
     fn swapped() -> (Int, String) ! {Tool<Pair>} = pair({ x: \"b\", y: 1 })\n\
     fn tagged() -> Int ! {Tool<Tag>} = tag({ v: 2 })\n\
     fn as_value() -> ({ v: List<Int> }) -> List<Int> ! {Tool<Echo>} = echo";

/// List patterns: empty, fixed-length, and with a rest, nested in a tuple
/// and binding only some of their variables; and list literals ending in a
/// `..tail`, over a call and over an `if`.
const LISTS: &str = "fn count(l: List<a>) -> Int = match l { [] -> 0, [_, ..rest] -> 1 + count(rest) }\n\
     fn firsts(l: List<(Int, Int)>) -> Int = match l {\n\
       [(a, _), (b, _), .._] -> a + b,\n\
       [(a, _)] -> a,\n\
       [] -> 0,\n\
     }\n\
     fn third(l: List<String>) -> String = match l { [_, _, s, .._] -> s, _ -> \"\" }\n\
     fn doubled(l: List<Int>) -> List<Int> = match l { [] -> [], [x, ..rest] -> [x * 2, ..doubled(rest)] }\n\
     fn prefixed(l: List<Int>, b: Bool) -> List<Int> = [0, 1, ..if b then l else []]";

/// Record update: a map update over a variable base and over a computed
/// base, which needs parentheses in Erlang.
const UPDATE: &str = "type alias Point = { x: Int, y: Int }\n\
     fn move_x(p: Point, dx: Int) -> Point = { x: p.x + dx, ..p }\n\
     fn origin() -> Point = { x: 0, y: 0 }\n\
     fn up() -> Point = { y: 1, ..origin() }";

/// A self-driving actor: handed a clock at init, it schedules its own next
/// beat from `init` and from a handler; `main` acquires the clock in the
/// child spec and requests with an explicit timeout.
const TIMED: &str = "type Status = Status(Int)\n\
     type Cfg = Cfg(Clock, Int)\n\
     actor Heart {\n\
       state: Cfg,\n\
       message: HeartMsg = | Beat | Get(ReplyTo<Status>),\n\
       init: fn(c: Cfg) ! {Schedule<HeartMsg>} =\n\
         match c { Cfg(clock, period) -> let first = schedule(clock, self(), Beat, period) in c },\n\
       handle Beat, Cfg(clock, period) ! {Schedule<HeartMsg>} =\n\
         let next = schedule(clock, self(), Beat, period) in Continue(Cfg(clock, period)),\n\
       handle Get(r), st ! {Send<Status>} = let sent = reply(r, Status(1)) in Continue(st),\n\
     } ! {Schedule<HeartMsg>, Send<Status>}\n\
     supervisor HeartSup {\n\
       strategy: one_for_one,\n\
       intensity: 5,\n\
       period: 60,\n\
       children: [\n\
         { id: heart, actor: Heart, start_args: Cfg(clock(), 1000), restart: permanent },\n\
       ]\n\
     }\n\
     fn patient(p: Pid<HeartMsg>) -> Status ! {Send<HeartMsg>, Await<Status>} = request(p, Get, 60000)\n\
     fn prompt(p: Pid<HeartMsg>) -> Status ! {Send<HeartMsg>, Await<Status>} = request(p, Get)\n\
     fn kick(p: Pid<HeartMsg>) ! {Clock, Schedule<HeartMsg>} = schedule(clock(), p, Beat, 10)";

const MATH: &str = "fn add(x: Int, y: Int) -> Int = x + y\n\
     fn precedence(a: Int, b: Int) -> Bool = (a + b) * 2 - 1 == b / 2\n\
     fn logic(p: Bool, q: Bool) -> Bool = p && q || p != q";

const PICK: &str = "fn pick(b: Bool) -> Int = if b then 1 else 2";

const OPT: &str = "type Option<a> = Some(a) | None\n\
     fn unwrap(opt: Option<Int>) -> Int = match opt { Some(x) -> x, None -> 0, }";

const BUILD: &str = "type List2<a> = Cons(a, List2<a>) | Nil\n\
     fn build() -> List2<Int> = Cons(1, Cons(2, Nil))";

const SHADOW: &str = "fn chain() -> Int = let x = 1 in let x = x + 1 in let y = x in x + y";

const FUNS: &str = "fn use_id() -> Int = let id = \\x -> x in id(1)\n\
     fn answer() -> Int = 42\n\
     fn get() = answer\n\
     fn immediate() -> Int = (\\x y -> x)(1, 2)";

const PERSON: &str = "fn make() = { name: \"x\", age: 1 }\n\
     fn age() -> Int = let r = { name: \"x\", age: 1 } in r.age";

const VALUES: &str = "fn triple() -> (Int, String, Bool) = (1, \"a\", True)\n\
     fn nums() -> List<Int> = [1, 2, 3]\n\
     fn nothing() = ()\n\
     fn pi() -> Float = 3.14";

const REPO: &str = "type Path = Path(String)\n\
     type St = St(Int)\n\
     tool ReadRepo : { path: Path } -> St\n\
     fn scan(p: Path) -> St ! {Tool<ReadRepo>} = read_repo({ path: p })";

const AUDITED: &str = "effect Log\n\
     tool Repo : { x: Int } -> Int\n\
     fn audited(f: Int -> Int ! {Tool<Repo>, Log}, logh: { x: Int } -> Int ! {Tally}) -> Int ! {Log} =\n\
       handle { Tool<Repo> -> logh } in f(0)";

const MULTI: &str = "effect Log\n\
     tool Repo : { x: Int } -> Int\n\
     fn run(f: Int -> Int ! {Log, Tool<Repo>}, lh: Int -> Int, th: { x: Int } -> Int) -> Int =\n\
       handle { Log -> lh, Tool<Repo> -> th } in f(0)";

const DEPLOY: &str = "effect Log\n\
     type Path = Path(String)\n\
     type St = St(Int)\n\
     tool ReadRepo : { path: Path } -> St\n\
     fn mock(args: { path: Path }) -> St = St(0)\n\
     fn unit_log(msg: String) -> St = St(1)\n\
     fn demo(run: Int -> Int ! {Tool<ReadRepo>}) -> Int ! {Install, Tool<ReadRepo>} =\n\
       install { Tool<ReadRepo> -> mock, Log -> unit_log } in run(0)";

const ETA: &str = "fn apply(g: Int -> Int ! {r}, x: Int) -> Int ! {r} = g(x)\n\
     fn call_pure(f: Int -> Int, x: Int) -> Int = f(x)\n\
     fn inc(n: Int) -> Int = n + 1\n\
     fn absorb() -> Int = apply(inc, 1)\n\
     fn supply() -> Int = let id = \\x -> x in call_pure(id, 2)";

const BOOT: &str = "type St = St(Int)\n\
     actor Counter {\n\
       state: St,\n\
       message: Msg = | Inc,\n\
       init: fn(s: St) ! {} = s,\n\
       handle Inc, St(n) ! {} = Continue(St(n + 1)),\n\
     }\n\
     fn boot(s: St) -> Pid<Msg> ! {Spawn<Msg>} = spawn(Counter, s)";

const MSG: &str = "type Status = Status(Int)\n\
     type St = St(Int)\n\
     actor Counter {\n\
       state: St,\n\
       message: Msg = | Inc | Get(ReplyTo<Status>),\n\
       init: fn(s: St) ! {} = s,\n\
       handle Inc, St(n) ! {} = Continue(St(n + 1)),\n\
       handle Get(r), St(n) ! {Send<Status>} = let sent = reply(r, Status(n)) in Continue(St(n)),\n\
     } ! {Send<Status>}\n\
     fn poke(p: Pid<Msg>) ! {Send<Msg>} = send(p, Inc)\n\
     fn query(p: Pid<Msg>) -> Status ! {Send<Msg>, Await<Status>} = request(p, Get)";

const BOOM: &str = "type Option<a> = Some(a) | None\n\
     fn unwrap(o: Option<Int>) -> Int = match o { Some(x) -> x, None -> crash!(\"empty\"), }";

/// Externs: each calls its bound Erlang function with the declared
/// parameters; one with an `Exn` row takes (and drops) the handler map, as
/// its install entry passes it. A reserved-word function name is quoted.
const FFI: &str = "extern module \"ffi/files.erl\"\n\
     type Missing = Missing(String)\n\
     tool ReadFile : { path: String } -> String ! {Exn<Missing>}\n\
     tool Size : { path: String } -> Int\n\
     extern fn erl_read_file(args: { path: String }) -> String ! {Exn<Missing>}\n\
       = \"files\":\"read\"\n\
     extern fn erl_size(args: { path: String }) -> Int = \"files\":\"receive\"\n\
     fn main() -> () ! {Install} =\n\
       install { Tool<ReadFile> -> erl_read_file, Tool<Size> -> erl_size } in ()";

const RESERVED: &str = "type Marker = End | Query\n\
     fn rem(m: Marker) -> Marker = match m { End -> Query, Query -> End, }";

const WORKER: &str = "type St = St(Int)\n\
     tool Audit : { n: Int } -> Int\n\
     actor Worker {\n\
       state: St,\n\
       message: Msg = | Set(Int) | Bump,\n\
       init: fn(s: St) ! {} = s,\n\
       handle Set(x), St(_) ! {} = Continue(St(x)),\n\
       handle Bump, St(n) ! {Tool<Audit>} = Continue(St(audit({ n: n }))),\n\
     } ! {Tool<Audit>}";

const CLOCK: &str = "type St = St(Int)\n\
     fn bump(n: Int) -> Int = n + 1\n\
     actor Ticker {\n\
       state: St,\n\
       message: Msg = | Tick | Via,\n\
       init: fn(s: St) ! {} = s,\n\
       handle Tick, St(n) ! {} = Continue(St(bump(n))),\n\
       handle Via, St(n) ! {} = let f = bump in Continue(St(f(n))),\n\
     }";

const DUO: &str = "type St = St(Int)\n\
     actor Pair {\n\
       state: St,\n\
       message: Msg = | Nop,\n\
       init: fn(a: Int, b: Int) ! {} = St(a + b),\n\
       handle Nop, St(n) ! {} = Continue(St(n)),\n\
     }\n\
     fn boot() -> Pid<Msg> ! {Spawn<Msg>} = spawn(Pair, 1, 2)";

const ECHO: &str = "type Ping = Ping\n\
     type St = St(Int)\n\
     actor Responder {\n\
       state: St,\n\
       message: Msg = | Get(ReplyTo<Ping>),\n\
       init: fn(s: St) ! {} = s,\n\
       handle Get(r), St(n) ! {Send<Ping>} = let ack = reply(r, Ping) in Continue(St(n)),\n\
     } ! {Send<Ping>}";

const SOLO: &str = "type St = St(Int)\n\
     fn default_config() -> St = St(0)\n\
     actor Planner {\n\
       state: St,\n\
       message: PlannerMsg = | Nop,\n\
       init: fn(c: St) ! {} = c,\n\
       handle Nop, st ! {} = Continue(st),\n\
     }\n\
     supervisor PlannerSup {\n\
       strategy: one_for_one,\n\
       intensity: 5,\n\
       period: 60,\n\
       children: [\n\
         { id: planner, actor: Planner, start_args: default_config(), restart: permanent },\n\
       ]\n\
     }";

const TREE: &str = "type St = St(Int)\n\
     fn default_config() -> St = St(0)\n\
     actor Planner {\n\
       state: St,\n\
       message: PlannerMsg = | Nop,\n\
       init: fn(c: St) ! {} = c,\n\
       handle Nop, st ! {} = Continue(st),\n\
     }\n\
     supervisor PlannerSup {\n\
       strategy: one_for_one,\n\
       intensity: 5,\n\
       period: 60,\n\
       children: [\n\
         { id: planner, actor: Planner, start_args: default_config(), restart: permanent },\n\
       ]\n\
     }\n\
     fn boot() ! {Supervise, Send<PlannerMsg>} =\n\
       let u = supervise(PlannerSup) in\n\
       send(child(PlannerSup, planner), Nop)\n\
     fn serve() ! {Supervise, Stand} =\n\
       let u = supervise(PlannerSup) in\n\
       stand()";

const FLEET: &str = "type St = St(Int)\n\
     fn planner_config() -> St = St(0)\n\
     actor Planner {\n\
       state: St,\n\
       message: PlannerMsg = | Plan,\n\
       init: fn(c: St) ! {} = c,\n\
       handle Plan, st ! {} = Continue(st),\n\
     }\n\
     actor Worker {\n\
       state: St,\n\
       message: WorkerMsg = | Work,\n\
       init: fn(c: St) ! {} = c,\n\
       handle Work, st ! {} = Continue(st),\n\
     }\n\
     actor Logger {\n\
       state: St,\n\
       message: LoggerMsg = | Note,\n\
       init: fn(c: St) ! {} = c,\n\
       handle Note, st ! {} = Continue(st),\n\
     }\n\
     supervisor RootSup {\n\
       strategy: one_for_one,\n\
       intensity: 3,\n\
       period: 10,\n\
       children: [\n\
         { id: planner, actor: Planner, start_args: planner_config(), restart: permanent },\n\
         { id: worker, actor: Worker, start_args: St(1), restart: transient },\n\
         { id: logger, actor: Logger, start_args: St(2), restart: temporary },\n\
       ]\n\
     }";

const NEST: &str = "type St = St(Int)\n\
     actor Planner {\n\
       state: St,\n\
       message: PlannerMsg = | Nop,\n\
       init: fn(c: St) ! {} = c,\n\
       handle Nop, st ! {} = Continue(st),\n\
     }\n\
     actor Worker {\n\
       state: St,\n\
       message: WorkerMsg = | Nap,\n\
       init: fn(c: St) ! {} = c,\n\
       handle Nap, st ! {} = Continue(st),\n\
     }\n\
     supervisor NestSup {\n\
       strategy: one_for_one,\n\
       intensity: 2,\n\
       period: 30,\n\
       children: [\n\
         { id: planner, actor: Planner, start_args: let base = 1 in St(base), restart: permanent },\n\
         { id: worker, actor: Worker, start_args: let base = 2 in St(base + 1), restart: permanent },\n\
       ]\n\
     }";

const DRIFT: &str = "type St = St(Int)\n\
     actor Planner {\n\
       state: St,\n\
       message: PlannerMsg = | Nop,\n\
       init: fn(c: St) ! {} = c,\n\
       handle Nop, st ! {} = Continue(st),\n\
     }\n\
     supervisor DriftSup {\n\
       strategy: one_for_all,\n\
       intensity: 1,\n\
       period: 5,\n\
       children: [\n\
         { id: planner, actor: Planner, start_args: St(0), restart: permanent },\n\
       ]\n\
     }";

const IDLE: &str = "supervisor IdleSup {\n\
       strategy: one_for_one,\n\
       intensity: 1,\n\
       period: 5,\n\
       children: []\n\
     }";

const WIRE: &str = "type Option<a> = Some(a) | None\n\
     type HttpError = HttpError(Int, String)\n\
     type TicketId = TicketId(String)\n\
     tool CreateTicket : { title: String, body: String } -> TicketId\n\
     tool HttpGet : { url: String } -> Option<Int> ! {Exn<HttpError>}\n\
     tool Snapshot : { tags: List<String>, pair: (Int, Bool) } -> Float\n\
     fn file(t: String) -> TicketId ! {Tool<CreateTicket>} =\n\
       create_ticket({ title: t, body: \"filed\" })";

/// Parses, checks, and lowers `source`, panicking on any parse or type error.
fn lower(source: &str, name: &str) -> IrModule {
    let parsed = hird_parse::parse(source, 0);
    assert!(
        parsed.is_ok(),
        "test source has parse errors: {:?}",
        parsed.diagnostics()
    );
    let file = SourceFile::cast(parsed.syntax().clone()).expect("root is a source file");
    let checked = hird_check::check(&file, 0);
    assert!(
        !checked.has_errors(),
        "test source has type errors: {:?}",
        checked.diagnostics
    );
    hird_ir::lower_module(&file, &checked, name)
}

/// Emits `source` as Erlang modules, with a `src/<module>.hird` source path.
fn emit_all(source: &str, name: &str) -> Vec<EmittedModule> {
    let module = lower(source, name);
    emit_modules(&module, &format!("src/{}.hird", name.to_lowercase()))
}

/// The base module's source for `source`.
fn emit(source: &str, name: &str) -> String {
    emit_all(source, name).swap_remove(0).source
}

/// The emitted module named `module_name` (an actor's `gen_server` or a
/// supervisor's `supervisor` behaviour module).
fn behaviour_module(source: &str, name: &str, module_name: &str) -> String {
    emit_all(source, name)
        .into_iter()
        .find(|m| m.name == module_name)
        .expect("behaviour module is emitted")
        .source
}

/// Every emitted module joined, each headed by its target file name.
fn emit_joined(source: &str, name: &str) -> String {
    let sections: Vec<String> = emit_all(source, name)
        .into_iter()
        .map(|m| format!("%%%% {}.erl\n{}", m.name, m.source))
        .collect();
    sections.join("\n")
}

/// The fixture source registered under `name`.
fn program(name: &str) -> &'static str {
    PROGRAMS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, src)| *src)
        .expect("fixture is registered")
}

// ── snapshots ────────────────────────────────────────────────────

#[test]
fn snapshot_pure_functions_and_operators() {
    insta::assert_snapshot!(emit(program("Math"), "Math"));
}

#[test]
fn snapshot_if_desugars_to_case() {
    insta::assert_snapshot!(emit(program("Pick"), "Pick"));
}

#[test]
fn snapshot_adt_match_and_constructors() {
    insta::assert_snapshot!(emit(program("Opt"), "Opt"));
}

#[test]
fn snapshot_nested_constructors() {
    insta::assert_snapshot!(emit(program("Build"), "Build"));
}

#[test]
fn snapshot_let_shadowing_freshens_variables() {
    insta::assert_snapshot!(emit(program("Shadow"), "Shadow"));
}

/// A `_` binder sequences an effect as `_ = Expr`: no invented variable, no
/// `case`.
#[test]
fn snapshot_let_wildcard_discards_value() {
    insta::assert_snapshot!(emit(
        "tool Ping : { msg: String } -> String\n\
         fn twice() -> String ! {Tool<Ping>} =\n\
           let _ = ping({ msg: \"a\" }) in\n\
           let answer = ping({ msg: \"b\" }) in\n\
           answer",
        "Discard"
    ));
}

#[test]
fn snapshot_lambdas_and_function_values() {
    insta::assert_snapshot!(emit(program("Funs"), "Funs"));
}

#[test]
fn snapshot_records_and_field_access() {
    insta::assert_snapshot!(emit(program("Person"), "Person"));
}

#[test]
fn snapshot_record_update_is_map_update() {
    insta::assert_snapshot!(emit(program("Update"), "Update"));
}

#[test]
fn snapshot_list_patterns_and_tails() {
    insta::assert_snapshot!(emit(program("Lists"), "Lists"));
}

#[test]
fn snapshot_string_concat() {
    insta::assert_snapshot!(emit(program("Concat"), "Concat"));
}

#[test]
fn snapshot_tuples_lists_unit_and_literals() {
    insta::assert_snapshot!(emit(program("Values"), "Values"));
}

/// A tool typed over an alias of its argument record lowers and emits
/// byte-for-byte the same Erlang as one written out: the audit record and
/// dispatch are built from the expanded type.
#[test]
fn alias_typed_tool_emits_identical_erlang() {
    let written = emit_joined(AUDITED, "Audited");
    let aliased = emit_joined(
        "effect Log type alias RepoArgs = { x: Int }\n\
         tool Repo : RepoArgs -> Int\n\
         fn audited(f: Int -> Int ! {Tool<Repo>, Log}, logh: RepoArgs -> Int ! {Tally}) -> Int ! {Log} =\n\
           handle { Tool<Repo> -> logh } in f(0)",
        "Audited",
    );
    assert_eq!(written, aliased);
}

#[test]
fn snapshot_effectful_function_and_tool_dispatch() {
    insta::assert_snapshot!(emit(program("Repo"), "Repo"));
}

#[test]
fn snapshot_handle_block_extends_handler_map() {
    insta::assert_snapshot!(emit(program("Audited"), "Audited"));
}

#[test]
fn snapshot_handle_multi_arm() {
    insta::assert_snapshot!(emit(program("Multi"), "Multi"));
}

#[test]
fn snapshot_install_block_wraps_with_handlers() {
    insta::assert_snapshot!(emit(program("Deploy"), "Deploy"));
}

#[test]
fn snapshot_eta_expansion_of_pure_argument() {
    insta::assert_snapshot!(emit(program("Eta"), "Eta"));
}

#[test]
fn snapshot_spawn() {
    insta::assert_snapshot!(emit(program("Boot"), "Boot"));
}

#[test]
fn snapshot_send_and_request() {
    insta::assert_snapshot!(emit(program("Msg"), "Msg"));
}

#[test]
fn snapshot_crash_in_match_arm() {
    insta::assert_snapshot!(emit(program("Boom"), "Boom"));
}

#[test]
fn snapshot_externs_call_their_bindings() {
    insta::assert_snapshot!(emit(program("Ffi"), "Ffi"));
}

#[test]
fn snapshot_reserved_words_are_quoted() {
    insta::assert_snapshot!(emit(program("Reserved"), "Reserved"));
}

#[test]
fn snapshot_actor_gen_server_cast_only() {
    insta::assert_snapshot!(behaviour_module(program("Boot"), "Boot", "hird_counter"));
}

#[test]
fn snapshot_actor_gen_server_call_and_reply() {
    insta::assert_snapshot!(behaviour_module(program("Msg"), "Msg", "hird_counter"));
}

#[test]
fn snapshot_actor_payload_and_tool_dispatch() {
    insta::assert_snapshot!(behaviour_module(
        program("Workshop"),
        "Workshop",
        "hird_worker"
    ));
}

#[test]
fn snapshot_actor_qualifies_module_functions() {
    insta::assert_snapshot!(behaviour_module(program("Clock"), "Clock", "hird_ticker"));
}

#[test]
fn snapshot_actor_multi_param_init() {
    insta::assert_snapshot!(emit_joined(program("Duo"), "Duo"));
}

#[test]
fn snapshot_actor_call_only_cast_fallback() {
    insta::assert_snapshot!(behaviour_module(program("Echo"), "Echo", "hird_responder"));
}

#[test]
fn snapshot_supervisor_single_child() {
    insta::assert_snapshot!(behaviour_module(
        program("Solo"),
        "Solo",
        "hird_planner_sup"
    ));
}

#[test]
fn snapshot_supervise_and_child_lookup() {
    insta::assert_snapshot!(emit(program("Tree"), "Tree"));
}

/// `clock()` is `hird_clock:real()`, `schedule` a `hird_clock:schedule` call,
/// and a `request` timeout replaces the 5000 ms default.
#[test]
fn snapshot_clock_schedule_and_request_timeout() {
    insta::assert_snapshot!(emit(program("Timed"), "Timed"));
}

/// Inside the actor module, `self()` is the process's own pid, in `init` and
/// in a cast clause alike.
#[test]
fn snapshot_actor_schedules_itself() {
    insta::assert_snapshot!(behaviour_module(program("Timed"), "Timed", "hird_heart"));
}

/// A child spec acquiring the clock renders the acquisition inline in the
/// start argument.
#[test]
fn snapshot_supervisor_start_args_acquire_clock() {
    insta::assert_snapshot!(behaviour_module(
        program("Timed"),
        "Timed",
        "hird_heart_sup"
    ));
}

#[test]
fn snapshot_supervisor_multi_child_restart_dispositions() {
    insta::assert_snapshot!(behaviour_module(program("Fleet"), "Fleet", "hird_root_sup"));
}

#[test]
fn snapshot_supervisor_start_args_share_one_variable_scope() {
    insta::assert_snapshot!(behaviour_module(program("Nest"), "Nest", "hird_nest_sup"));
}

#[test]
fn snapshot_supervisor_strategy_emitted_verbatim() {
    insta::assert_snapshot!(behaviour_module(
        program("Drift"),
        "Drift",
        "hird_drift_sup"
    ));
}

#[test]
fn snapshot_supervisor_empty_children() {
    insta::assert_snapshot!(behaviour_module(program("Idle"), "Idle", "hird_idle_sup"));
}

#[test]
fn snapshot_tool_signature_table() {
    insta::assert_snapshot!(emit(program("Wire"), "Wire"));
}

#[test]
fn snapshot_generic_tool_type_arguments() {
    insta::assert_snapshot!(emit(program("Generic"), "Generic"));
}

// ── erlc validation ──────────────────────────────────────────────

/// Whether `erlc` is on `PATH`, looked up rather than spawned: any `erlc`
/// run boots an emulator. Skipping callers note it, unless
/// `HIRD_REQUIRE_BEAM` is set — where Erlang is meant to be installed, a
/// missing toolchain is a failure, not a quiet pass.
fn erlang_available() -> bool {
    let erlc = format!("erlc{}", std::env::consts::EXE_SUFFIX);
    let on_path = std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(&erlc).is_file()));
    if on_path {
        return true;
    }
    assert!(
        std::env::var_os("HIRD_REQUIRE_BEAM").is_none(),
        "HIRD_REQUIRE_BEAM is set but erlc is not on PATH"
    );
    false
}

/// Compiles `modules` in `dir` with stock `erlc`, requiring success and no
/// unused-variable warnings — those fire per effect-only `let` and would
/// drown a real run's stderr.
fn assert_erlc_clean(dir: &std::path::Path, modules: &[EmittedModule]) {
    for module in modules {
        let path = dir.join(format!("{}.erl", module.name));
        std::fs::write(&path, &module.source).expect("write generated module");
        let output = std::process::Command::new("erlc")
            .arg("-o")
            .arg(dir)
            .arg(&path)
            .output()
            .expect("run erlc");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && !stderr.contains("is unused"),
            "erlc complained about {}:\n{}{}\n--- generated ---\n{}",
            module.name,
            String::from_utf8_lossy(&output.stdout),
            stderr,
            module.source,
        );
    }
}

/// Compiles every fixture's generated Erlang with stock `erlc`, warning-free.
/// Skipped (with a note) when `erlc` is not on the `PATH`.
#[test]
fn generated_erlang_compiles_with_erlc() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("erlc");
    std::fs::create_dir_all(&dir).expect("create erlc scratch dir");
    for (name, source) in PROGRAMS {
        assert_erlc_clean(&dir, &emit_all(source, name));
    }
}

/// Compiles every checked-in demo program's generated Erlang with stock
/// `erlc`, warning-free. Skipped (with a note) when `erlc` is not on the
/// `PATH`.
#[test]
fn demo_programs_compile_with_erlc_without_warnings() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("erlc_demo");
    std::fs::create_dir_all(&dir).expect("create erlc scratch dir");
    let demos = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../demo");
    let mut seen = 0;
    for entry in std::fs::read_dir(&demos).expect("read the demo directory") {
        let path = entry.expect("read a demo directory entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("hird") {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .expect("a utf-8 demo file stem");
        // The CLI's module-name rule: capitalize each `_`-separated segment.
        let name: String = stem
            .split('_')
            .map(|segment| {
                let mut chars = segment.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
                    None => String::new(),
                }
            })
            .collect();
        let source = std::fs::read_to_string(&path).expect("read a demo program");
        assert_erlc_clean(&dir, &emit_all(&source, &name));
        seen += 1;
    }
    assert!(seen > 0, "no demo programs found in {}", demos.display());
}

// ── tools called across modules ─────────────────────────────────

/// Parses, checks, and lowers a whole program, returning the module named
/// `name`.
fn lower_program(sources: &[(&str, &str)], name: &str) -> IrModule {
    use hird_check::ModuleName;

    let program: Vec<(ModuleName, SourceFile)> = sources
        .iter()
        .map(|(module, src)| {
            let parsed = hird_parse::parse(src, 0);
            assert!(
                parsed.is_ok(),
                "module `{module}` has parse errors: {:?}",
                parsed.diagnostics()
            );
            (
                ModuleName::new(*module),
                SourceFile::cast(parsed.syntax().clone()).expect("root is a source file"),
            )
        })
        .collect();
    let mut checked = hird_check::check_program(&program);
    let module = checked
        .modules
        .remove(&ModuleName::new(name))
        .expect("module was checked");
    assert!(
        !module.has_errors(),
        "type errors: {:?}",
        module.diagnostics
    );
    let (_, file) = program
        .iter()
        .find(|(m, _)| m.as_str() == name)
        .expect("module is in the program");
    hird_ir::lower_module(file, &module, name)
}

#[test]
fn aliased_functions_use_the_defining_module() {
    let sources = [
        (
            "Worker",
            "module Worker\npub fn double(x: Int) -> Int = x + x",
        ),
        (
            "App",
            "module App\nuse Worker as W\n\
             pub fn direct() -> Int = W.double(21)\n\
             pub fn value() -> (Int) -> Int = W.double",
        ),
    ];
    let modules = emit_modules(&lower_program(&sources, "App"), "src/app.hird");
    let app = &modules[0].source;
    assert!(app.contains("hird_worker:double(21)"), "{app}");
    assert!(app.contains("fun hird_worker:double/1"), "{app}");
    if erlang_available() {
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("erlc-alias");
        std::fs::create_dir_all(&dir).expect("create erlc scratch dir");
        assert_erlc_clean(&dir, &modules);
    }
}

/// A worker module exporting a tool and an actor, and an app that calls the
/// tool by its imported name, through a qualifier, and as a value, and
/// spawns the imported actor.
const CROSS_MODULE: &[(&str, &str)] = &[
    (
        "Worker",
        "module Worker\n\
         pub tool Run : { job: String } -> ()\n\
         pub actor Runner {\n\
           state: Int,\n\
           message: WorkerMsg = | Do(String),\n\
           init: fn(n: Int) ! {} = n,\n\
           handle Do(s), n ! {Tool<Run>} = match run({ job: s }) { _ -> Continue(n + 1) },\n\
         } ! {Tool<Run>}",
    ),
    (
        "App",
        "module App\n\
         use Worker.{Run, Runner, WorkerMsg, Do}\n\
         use Worker as W\n\
         pub fn go(j: String) -> () ! {Tool<Run>} = run({ job: j })\n\
         pub fn again(j: String) -> () ! {Tool<Run>} = W.run({ job: j })\n\
         pub fn as_value() -> ({ job: String }) -> () ! {Tool<Run>} = W.run\n\
         pub fn dry(j: String) -> () = handle { Tool<Run> -> \\a -> () } in go(j)\n\
         pub fn start(j: String) -> () ! {Spawn<WorkerMsg>, Send<WorkerMsg>} =\n\
           let p = spawn(Runner, 0) in send(p, Do(j))",
    ),
];

/// An imported tool's calls route through the dispatcher under the tool's
/// bare name, never as a remote call into the declaring module (which emits
/// no function for a tool); the spawn of an imported actor names the
/// actor's own module.
#[test]
fn imported_tool_calls_dispatch_like_local_ones() {
    let module = lower_program(CROSS_MODULE, "App");
    let app = emit_modules(&module, "src/app.hird").swap_remove(0).source;
    assert_eq!(
        app.matches("hird_tool_dispatch:call(run, ").count(),
        3,
        "{app}"
    );
    assert!(!app.contains("hird_worker:run"), "{app}");
    assert!(!app.contains("hird_w:run"), "{app}");
    assert!(!app.contains("hird_tools@"), "{app}");
    assert!(
        app.contains("hird_runner:start_link(Process@2, 0)"),
        "{app}"
    );
    insta::assert_snapshot!(app);
}

/// Both modules of the cross-module program compile with stock `erlc`.
#[test]
fn cross_module_program_compiles_with_erlc() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("erlc");
    std::fs::create_dir_all(&dir).expect("create erlc scratch dir");
    for (name, _) in CROSS_MODULE {
        let module = lower_program(CROSS_MODULE, name);
        let modules = emit_modules(&module, &format!("src/{}.hird", name.to_lowercase()));
        assert_erlc_clean(&dir, &modules);
    }
}

// ── wire shapes across modules ──────────────────────────────────

/// A module declaring types (one private, reached through a public one)
/// and a generic tool, and a shop whose own tool takes the imported type
/// and which calls the imported tool at it.
const SHAPES: &[(&str, &str)] = &[
    (
        "Shapes",
        "module Shapes\n\
         type Item = Item(String)\n\
         pub type Order = Order(Item, Int)\n\
         pub fn mk(s: String, n: Int) -> Order = Order(Item(s), n)\n\
         pub tool Echo<t> : { v: t } -> t",
    ),
    (
        "Shop",
        "module Shop\n\
         use Shapes.{Order, Echo, mk}\n\
         use Shapes as S\n\
         tool Place : { order: Order } -> Int\n\
         pub fn place_one() -> Int ! {Tool<Place>} = place({ order: mk(\"x\", 1) })\n\
         pub fn echo_order() -> Order ! {Tool<Echo>} = S.echo({ v: mk(\"y\", 2) })\n\
         pub fn echo_int() -> Int ! {Tool<Echo>} = echo({ v: 3 })",
    ),
];

/// A type is described once, by the table of the module declaring it —
/// private ones included — and referenced by name from any other module's
/// tool shapes; an imported generic tool's calls pass the shapes they fix.
#[test]
fn types_resolve_through_the_declaring_module_s_table() {
    let shapes = emit_modules(&lower_program(SHAPES, "Shapes"), "src/shapes.hird")
        .swap_remove(0)
        .source;
    assert!(
        shapes.contains("item => [{item, <<\"Item\"/utf8>>, [string]}]"),
        "{shapes}"
    );
    assert!(
        shapes.contains("order => [{order, <<\"Order\"/utf8>>, [{adt, item, []}, int]}]"),
        "{shapes}"
    );
    assert!(shapes.contains("params => 1,"), "{shapes}");
    assert!(
        shapes.contains("args => {record, [{v, {param, 0}}]}"),
        "{shapes}"
    );

    let shop = emit_modules(&lower_program(SHAPES, "Shop"), "src/shop.hird")
        .swap_remove(0)
        .source;
    assert!(
        shop.contains("args => {record, [{order, {adt, order, []}}]}"),
        "{shop}"
    );
    assert!(shop.contains("types => #{}"), "{shop}");
    assert!(
        shop.contains("hird_tool_dispatch:call(echo, [{adt, order, []}], "),
        "{shop}"
    );
    assert!(
        shop.contains("hird_tool_dispatch:call(echo, [int], "),
        "{shop}"
    );
}

/// Only a module declaring a tool or an ADT has a signature table.
#[test]
fn signature_tables_follow_tool_and_type_declarations() {
    assert!(hird_codegen::has_signature_table(&lower_program(
        SHAPES, "Shapes"
    )));
    assert!(hird_codegen::has_signature_table(&lower_program(
        SHAPES, "Shop"
    )));
    assert!(!hird_codegen::has_signature_table(&lower_program(
        CROSS_MODULE,
        "App"
    )));
}

/// Both modules of the shapes program compile with stock `erlc`.
#[test]
fn shapes_program_compiles_with_erlc() {
    if !erlang_available() {
        eprintln!("skipping: erlc not found on PATH");
        return;
    }
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("erlc_shapes");
    std::fs::create_dir_all(&dir).expect("create erlc scratch dir");
    for (name, _) in SHAPES {
        let module = lower_program(SHAPES, name);
        let modules = emit_modules(&module, &format!("src/{}.hird", name.to_lowercase()));
        assert_erlc_clean(&dir, &modules);
    }
}
