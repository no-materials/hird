# Hirð Phrasebook

> Dense reference for inclusion in LLM context windows.
> Each section shows the canonical pattern, not a tutorial explanation.

---

## Naming Rules (compiler-enforced)

```
snake_case    — values, functions, parameters, local bindings
PascalCase    — types, actors, supervisors, effects, modules, constructors
a, b, r       — type and row variables (any snake_case name in type
                position; single letters by convention)
```

The lexer enforces canonical case: a lowercase-initial name may not
contain an uppercase letter, an uppercase-initial name may not contain
`_` (so `SCREAMING_CASE` is rejected). Violations are compile errors
(surfacing as parse errors), not warnings.

---

## Unicode Operator Forms

Both forms lex identically. The canonical form is the Unicode version.

| ASCII | Unicode | Token   |
|-------|---------|---------|
| `->`  | `→`     | Arrow   |
| `=>`  | `⇒`    | FatArrow |
| `\`   | `λ`     | Lambda  |
| `&&`  | `∧`     | AmpAmp  |
| `\|\|`  | `∨`     | PipePipe |

Logical operators `&&` (`∧`) and `||` (`∨`) are left-associative and bind
looser than comparisons: `a == b && c == d` means `(a == b) && (c == d)`.

Relational operators (`==` `!=` `<` `>` `<=` `>=`) do not chain — they are
one non-associative precedence tier. Write `(a == b) == c`, never
`a == b == c`.

---

## Function Declarations

```
fn add(x: Int, y: Int) → Int ! {} = x + y

fn read_config(path: Path) → Config ! {Tool<ReadFile>, Exn<ParseError>} = ...

fn map(f: a → b ! {r}, xs: List<a>) → List<b> ! {r} = ...
```

- `! {}` is the empty effect row (pure). Elided in display.
- `! {r}` is an open row variable (effect-polymorphic).
- In a fully annotated signature a row variable is rigid, like a type
  variable: it stands for whatever row the caller supplies. A body that
  fixes it to effects, or to `{}`, or merges two row variables is C0061.
  So `! {Tool<Log>, r}` over a body that only performs `Tool<Log>` is
  rejected; declare `! {Tool<Log>}`.

```
fn tick(clock: Clock, pid: Pid<Msg>) → () ! {Tool<Log>, Schedule<Msg>} =
  log({ message: "tick" });
  schedule(clock, pid, Tick, 1000)
```

- `a; b` sequences: `a` runs for its effects and must be `()` (C0058
  otherwise), then `b` is the result. Sugar for `let _ = a in b`, which
  accepts any type. Right-associative and looser than every operator, so a
  `;` inside a `let` body, an `if` branch, or a match arm belongs to that
  body. Bodies stay single expressions — there are no statement blocks.

---

## Type Declarations (ADTs)

```
type Result<a, e> = Ok(a) | Err(e)

type Tree<a> = Node(Tree<a>, a, Tree<a>) | Leaf

type PlannerMsg =
  | PlanRepo(Path)
  | GetStatus(ReplyTo<PlannerStatus>)
  | Shutdown
```

Constructors are typed functions: `Ok : ∀a e. a → Result<a, e>`. `Option<a> =
Some(a) | None` is predeclared (like `Bool` and `Next`); a user declaration
shadows it. The built-in types (`Int`, `Float`, `String`, `List`, `Pid`,
`ReplyTo`, `Clock`) are not ADTs and cannot be redeclared (C0063).

---

## Type Aliases

```
type alias LogArgs = { level: String, message: String }
type alias Handler<a> = a → () ! {Tool<Log>}

tool Log : LogArgs → ()
fn demo_log(args: LogArgs) → () = ()
```

An alias is a name for a type, not a new type: every use expands to the
right-hand side, so `LogArgs` and `{ level: String, message: String }` are
the same type everywhere (unification, the wire check, the audit format,
the IR). Any type expression may be aliased; a parametric alias is applied
at its declared arity. An alias cannot refer to itself, directly or through
other aliases (C0059) — recursion is for ADTs — and cannot be `opaque`
(P0007): identity stays with `type`. `pub type alias` exports it; an
importer sees the expansion.

---

## Records

```
type alias HeartState = { clock: Clock, period: Int, beats: Int }

fn beat(st: HeartState) → HeartState = { beats: st.beats + 1, ..st }
```

Records are structural and closed: `{ x: 1, y: 2 }` has type `{ x: Int,
y: Int }` and nothing else. Fields are read with `st.beats`. A literal
ending in `..base` is an update: the listed fields come from the literal,
every other field from `base`, and the result has the type of `base` — so a
field the base lacks is an error (C0010), the base must be a known record
(C0009), and `{ ..base }` alone is rejected rather than treated as a copy
(C0060). One base, written last (P0008). It lowers to an Erlang map update.

---

## Lists

```
fn positives(xs: List<Int>) → List<Int> =
  match xs {
    [] → [],
    [x, ..rest] → if x > 0 then [x, ..positives(rest)] else positives(rest),
  }
```

`List<a>` is built in: `[1, 2, 3]` is a literal, and a literal ending in
`..tail` puts its elements in front of the list `tail`, which has the same
element type (`[x, ..xs]`). One tail, written last (P0008), after at least
one element. Lists are taken apart with list patterns (below) and lower to
Erlang lists.

---

## Strings

```
fn greet(name: String) → String = "hello, " ++ name
```

`++` joins two strings: `String × String → String`, nothing else (`+` is
`Int` only and there is no overloading, so `"a" + b` and `1 ++ 2` are
C0001). It binds looser than `+` `-` and tighter than the comparisons, and
is left-associative: `a ++ b ++ c == d` means `((a ++ b) ++ c) == d`.
Strings are UTF-8 binaries; a chain lowers to one Erlang binary
construction (`<<A/binary, B/binary, C/binary>>`).

---

## Pattern Matching

```
match msg {
  PlanRepo(path) → handle_plan(path, state),
  GetStatus(reply_to) → handle_status(reply_to, state),
  Shutdown → handle_shutdown(state),
}
```

- Exhaustiveness is required. Missing constructors are compile errors.
- Patterns: constructors, variables, wildcards (`_`), literals, tuples, lists,
  nested.

```
match tasks {
  [] → 0,
  [only] → 1,
  [first, second, ..rest] → 2 + count(rest),
}
```

- A list pattern without `..rest` matches exactly its length; `[]` is the
  empty list. `..rest` binds the list after the leading elements, written
  once and last (P0008), after at least one element.

```
let Config(clock, period) = config in …
let (a, b) = pair in …
let _ = compute() in …
```

- `let` binds a pattern. A plain name is generalised (let-polymorphism); a
  destructuring pattern binds its variables monomorphically, like a match
  arm, and must be irrefutable: `let Some(x) = o in …` is a compile error
  (C0057) — use `match`.

---

## Effect Declarations

```
effect Log
effect Audit<t>
effect EtsRead<t>
```

Parametric effects reference specific capabilities or message types.

Declare only user-defined effects. The bare heads `Install`, `Supervise`,
`Stand`, `Clock`, `Counter`, `Gate`, `Approval`, `Tally`, `Now` and the
parametric heads `Tool`, `Send`, `Await`, `Spawn`, `Schedule`, `Exn` are built in.
Redeclaring one warns (C0056).

---

## Tool Declarations

```
tool ReadRepo : { path: Path } → RepoState
tool CreateTicket : { title: String, body: String } → TicketId
tool Log : { level: String, message: String } → ()
tool LLMCall<t> : { prompt: Prompt, schema: Schema<t> } → t ! {Exn<ParseError>}
```

Each tool declaration creates:
1. An effect (`Tool<ReadRepo>` — one shared `Tool` effect, applied to the
   tool's marker type).
2. A callable function (`read_repo`, `create_ticket`, `llm_call`).
3. A compiler-generated invocation record type (`ReadRepoInvocation`).

A trailing `! {…}` row unions into the function's row. LLM calls are
schema-typed: the schema argument fixes the result type, and a
non-conforming response raises `Exn<ParseError>`.

```
type alias Ticket = { category: String, priority: Int }

fn triage(p: Prompt) → Ticket ! {Tool<LLMCall>, Exn<ParseError>} =
  llm_call({ prompt: p, schema: schema(Ticket) })
```

`schema(Ticket)` has type `Schema<Ticket>`. It describes the record without
constructing a sample ticket. Use closed records, lists, `String`, `Int`
and predeclared `Bool` (C0072). Ordinary functions can forward schemas.
Tools can accept them only as direct argument fields declared with
`Schema<…>` (C0032).

A generic tool is recorded at the types each use fixes: every call (or
use as a value) must fix its type parameters to concrete types, so a
function generic in `t` cannot call `llm_call` (C0062).

---

## Actor Declarations

```
actor Planner {
  state: PlannerState,

  message: PlannerMsg =
    | PlanRepo(Path)
    | GetStatus(ReplyTo<PlannerStatus>)
    | Shutdown,

  init: fn(config: PlannerConfig) ! {Tool<Log>} = initial_state(config),

  handle PlanRepo(path), st
    ! {Tool<ReadRepo>, Tool<CreateTicket>, Tool<Log>} = plan_repo(path, st),

  handle GetStatus(reply_to), st
    ! {Send<PlannerStatus>} = reply_status(reply_to, st),

  handle Shutdown, _ ! {} = Stop,
} ! {Tool<ReadRepo>, Tool<CreateTicket>, Tool<Log>, Send<PlannerStatus>}
```

- Handler and `init` bodies follow the uniform bare-body rule (`= e`);
  braces never wrap a body.
- A handler binds the message payload pattern, then the current state as a
  trailing comma-separated pattern (`_` if unused). The state pattern's type
  is the declared `state` type; the binder name is the author's choice.
- A handler body produces a `Next<State>` outcome, never a bare state:
  `Continue(next)` keeps the actor running, `Stop` stops it deliberately.
  Neither a handler nor `init` writes a return type — the outcome type is
  fixed by `state:`, and a `→ …` in either position is a parse error
  (P0006).
  `Next<a> = Continue(a) | Stop` is predeclared (constructors and all, like
  `Bool`), so helpers may build and return outcomes. A deliberate stop is
  not a crash: a `transient` child stays stopped, a `permanent` one is
  restarted. `init` still returns the bare state.
- State is encapsulated — inaccessible outside handlers.
- Handlers must be exhaustive over the message type.
- Per-actor effect summary is declared and checked.

---

## Supervisor Declarations

```
supervisor PlannerSup {
  strategy: one_for_one,
  intensity: 5,
  period: 60,
  children: [
    { id: planner, actor: Planner, start_args: default_config(), restart: permanent },
  ]
}
```

- Body fields are a closed set — `strategy`, `intensity`, `period`, `children`
  — each required, each written once. `intensity` and `period` are positive
  integers, with no defaults.
- Each child names a declared `actor`, a unique lowercase `id`, a pure
  `start_args` checked against the actor's single init parameter, and a
  `restart` of `permanent`, `temporary`, or `transient`.
- The supervisor's effect row is derived (the union of its children's per-actor
  summaries), never declared — there is no trailing `! { … }`.
- `strategy` is `one_for_one`, `one_for_all`, or `rest_for_one`, with OTP's
  restart semantics.

---

## Typed References

```
Pid<PlannerMsg>         — typed process reference
ReplyTo<PlannerStatus>  — typed reply channel

spawn(Planner, config) → Pid<PlannerMsg> ! {Spawn<PlannerMsg>}
send(pid, PlanRepo(path)) → () ! {Send<PlannerMsg>}
request(pid, GetStatus) → PlannerStatus ! {Send<PlannerMsg>, Await<PlannerStatus>}
request(pid, GetStatus, 60000) → PlannerStatus ! {Send<PlannerMsg>, Await<PlannerStatus>}
reply(reply_to, status) → () ! {Send<PlannerStatus>}

supervise(PlannerSup) → () ! {Supervise}
child(PlannerSup, planner) → Pid<PlannerMsg> ! {}
stand() → () ! {Stand}

clock() → Clock ! {Clock}
schedule(clock, pid, Tick, 1000) → () ! {Schedule<PlannerMsg>}
self() → Pid<PlannerMsg> ! {}          — inside Planner's init/handlers only
```

- `Pid<t>` and `ReplyTo<t>` are built-in type constructors (like `List<t>`);
  `ReplyTo<t>` is a distinct type, not an alias of `Pid<t>`.
- `spawn` is a keyword form: its first argument is an actor name, resolved in
  the actor namespace. Actor names are not first-class values.
- `send`, `request`, and `reply` are keyword forms as well. `reply` is the
  only operation on `ReplyTo<t>` — it is not an overload of `send`.
- `request` blocks for its timeout — an optional trailing `Int` of
  milliseconds, 5000 when omitted; a timeout exits the caller (no `Exn` in
  the row — crash handling belongs to supervision). The timeout is not an
  effect: the row is the same with or without it.
- `Spawn<t>`, `Send<t>`, `Await<t>`, `Schedule<t>` are built-in effect heads
  (no declaration needed) whose semantics the checker knows, like `Tool<t>`.
- `supervise` starts a declared supervisor's tree: the name resolves in the
  supervisor namespace (supervisor names are not values either). One running
  instance per declaration — a second `supervise` of the same name crashes.
  Its bare `Supervise` effect is checker-known (like `Install`): no
  declaration needed.
- `child` is typed child lookup: the id must be one of the supervisor's
  declared children, and the result is `Pid<Msg>` for the child actor's
  message type. Effect-free; a missing or restarting child crashes
  (`{no_child, id}`) — tree health is supervision's concern, never a
  caller-recoverable error.
- `stand` keeps the program up: it blocks the caller until the program is
  asked to stop (Ctrl-C under `hird run` on any platform; SIGTERM to the
  node where the platform has it), then shuts down every
  supervisor the caller started and returns, so `main` finishes and the
  audit stream is synced before the halt. Without it a program halts when
  `main` returns, trees included. Its bare `Stand` effect is checker-known
  (like `Supervise`). Not allowed inside an actor's `init` or handlers
  (C0054) — it would park the actor's process.
- Time is a capability. `Clock` is a built-in opaque type; `clock()` is the
  one way to obtain one and carries the checker-known bare effect `Clock`,
  so a function or actor that reaches for real time — rather than being
  handed a clock — says so in its row. `clock` is contextual: only
  `clock()` is the form, so `clock: Clock` is a fine parameter name.
- `schedule(clock, pid, msg, delay_ms)` delivers `msg` to `pid` after
  `delay_ms` milliseconds (an `Int`; no duration type) through the clock;
  its effect is `Schedule<Msg>`, a head of its own, so the row tells a
  self-driving actor from one that merely sends. The timer is not returned
  and cannot be cancelled; a message aimed at an exited pid is dropped, so a
  restarted actor schedules its first tick again in `init`.
- `self()` is the enclosing actor's own `Pid<Msg>`, effect-free; only
  inside an actor's `init` or handler body (C0055 elsewhere). Schedule to
  `self()` for a periodic tick.
- A supervisor child's `start_args` must be pure except for acquiring the
  clock (`start_args: HeartConfig(clock(), 1000)`) — the child spec is where
  a supervised actor is handed its capabilities — and the supervisor's
  derived row records the `Clock`.

---

## Handle Blocks (DI-style)

```
handle {
  Tool<ReadRepo> → mock_read_repo,
  Tool<CreateTicket> → mock_create_ticket,
  Tool<Log> → unit_log,
} in planner_main(config)
```

Handlers replace effect implementations within the block scope.
Use for: mocking, dry-runs, log redirection, audit interception.
Declare logging as a tool (`Tool<Log>`): bare effects have no
compiler-known operation in v0.1, so a bare-effect arm type-checks and
threads but is never invoked by emitted code.

An arm names a `Tool<…>` or a user-declared effect. Any other built-in
head (`Clock`, `Install`, `Supervise`, `Stand`, `Spawn`, `Send`, `Await`,
`Schedule`, `Exn`, `Counter`, `Gate`, `Approval`, `Tally`, `Now`) is an error
(C0069).
No handler runs for it, so the effect would still happen while the arm
dropped it from the row. An `Exn<E>` arm would catch nothing.

---

## Install Blocks (registry defaults)

```
install {
  Tool<ReadRepo> → demo_read_repo,
  Tool<CreateTicket> → demo_create_ticket,
} in run_demo(config)
```

Installs default handlers in the runtime registry for the dynamic extent of
the body, then restores the previous entries (crash included). Handler maps
never cross `spawn`, so this is how spawned actors' tool calls resolve.
Use for: supplying deployment/demo handlers, test-harness mocks for actors.

- Arms are `handle`'s: same grammar, same checking (including tool operation
  signatures, and C0069 for a built-in head other than `Tool`).
- Install from `main` or a helper it calls. An actor's `init` or handler
  cannot perform `Install`, even through a helper (C0071).
- Tool handlers obey the same effect rules as in `handle`. Installed
  handlers for user-declared effects must be pure.
- The expression's row is the body's row plus `Install`, a checker-known bare
  effect head (pre-declared, like `Supervise` — no user declaration needed).
- Unlike `handle`, `install` does not discharge the body's `Tool<…>` effects
  from the row — the handlers run later, in whatever process dispatches them.
- Entries are visible to all processes while the body runs. Nested
  installs restore the previous entries when their scope ends.

---

## Tool handler effects

```
counter() → Counter ! {Counter}
tally(c, delta) → Int ! {Tally}
compare_and_set(c, old, new) → Bool ! {Tally}
now(clock) → Int ! {Now}
gate() → Gate ! {Gate}
gate_ask(g, payload) → Bool ! {Approval}
gate_take(g) → { ticket: Int, payload: String } ! {Approval}
gate_answer(g, ticket, allow) → Bool ! {Approval}
raise(error) → a ! {Exn<E>}
```

These names are contextual. In both `handle` and `install` a tool
handler's row must be closed and may contain only `Approval`, `Tally`, `Now`
and the tool's declared `Exn<E>` (C0051). The handler adds none of these
to the block's row. Calling the tool still carries its declared error.
Evaluating the expression that supplies the handler has its usual effects.

```
tool Llm : { tokens: Int } → Int
tool Usage : { id: Int } → Int

fn meter(c: Counter, a: { tokens: Int }) → Int ! {Tally} =
  tally(c, a.tokens)

fn main() → () ! {Counter} =
  let c = counter() in
  handle {
    Tool<Llm> → λa → meter(c, a),
    Tool<Usage> → λa → tally(c, 0)
  } in
  let _ = llm({ tokens: 7 }) in
  let total = usage({ id: 1 }) in ()
```

- A `Counter` starts at zero and wraps at signed 64-bit limits. `tally`
  atomically adds the delta and returns the new count. Zero reads it.
  `compare_and_set` stores `new` only if the count equals `old` and
  returns whether it succeeded.
- `now(clock)` reads wall-clock milliseconds since the Unix epoch.
  Acquire the clock and counter outside the handler and capture them.
- Create a `Gate` in `main` and capture it in tool handlers. `gate_ask`
  submits a `String` and waits for a verdict. `gate_take` waits for the
  oldest pending request and returns its ticket and payload.
  `gate_answer` delivers a `Bool` verdict. Its return value reports
  whether it answered an outstanding ticket, so a denial can succeed.
  A duplicate or unknown ticket returns `False`.
- `Approval`, `Tally` and `Now` cannot reach `main`, actor init or handlers,
  or child `start_args` (C0070). Replay serves recorded results and skips
  handlers. See the [approval demo](demo/approval/).
- A tool handler cannot call a tool. A nested call hidden by a local
  `handle` fails at run time with `{nested_dispatch, Outer, Inner}`.

---

## Externs (real tool implementations)

```
extern module "files.erl"

tool ReadFile : { path: String } → String ! {Exn<FileError>}

extern fn erl_read_file(args: { path: String }) → String ! {Exn<FileError>}
  = "files":"read"

fn main() → () ! {Exn<FileError>} =
  handle { Tool<ReadFile> → erl_read_file } in recite("poem.txt")
```

An extern binds an Erlang function for use as a tool handler.

- `extern module "path.erl"` declares a hand-written Erlang source,
  relative to the declaring file; `hird build` compiles it with the
  program. The file name is the Erlang module (`files`); `hird_` names are
  reserved.
- `= "module":"function"` is required and names a module this file
  declares.
- Use an extern only as a `Tool<…>` handler, directly or as the inner
  handler of `wrap`. Calling it yourself, binding it to a variable or
  passing it to a function is C0066.
- Its row is at most one `Exn<E>`, which the tool must declare. Erlang
  raises it with `throw({hird_exn, Error})`.
- Name it after the tool function with an `erl_` prefix (`erl_read_file`
  for `ReadFile`); the tool already takes `read_file`.
- The Erlang side sees Hirð values as generated code does: records are
  maps, strings UTF-8 binaries, `()` is `ok`, constructors are tagged
  tuples (`Missing(p)` is `{missing, P}`).

---

## Wrapping a tool handler

```
extern module "service.erl"
type Failure = Denied
type alias Args = { n: Int }
type alias Reply = { tokens: Int }
tool Llm : Args → Reply ! {Exn<Failure>}
extern fn erl_llm(a: Args) → Reply ! {Exn<Failure>} = "service":"llm"
fn mock(a: Args) → Reply = { tokens: a.n }

fn metered(c: Counter, next: Args → Reply ! {r}, a: Args) → Reply ! {Tally, r} =
  let out = next(a) in
  let _ = tally(c, out.tokens) in out

fn run(c: Counter) → Reply ! {Install, Tool<Llm>, Exn<Failure>} =
  install { Tool<Llm> → wrap(erl_llm, λnext a → metered(c, next, a)) } in
  llm({ n: 3 })
```

- `wrap(inner, wrapper)` must fill a whole tool arm in `handle` or
  `install`. For a tool `A → R`, the wrapper takes two arguments,
  `next: A → R ! {r}` and `a: A`, and returns `R` (C0034).
- The row tail `r` takes the inner handler's effects. Replace `erl_llm`
  with `mock` to use the same meter over a pure function. Both handlers
  must obey the tool's effect bound (C0051).
- `next` checks an extern's result before returning it to the wrapper.
  It can run zero or more times. Dispatch records one result or declared
  error per program call. Replay skips the wrapper and its inner handler.

---

## Capability Discipline

No ambient state. Every non-deterministic or external operation requires a
capability parameter:

```
fn lookup(t: Table<UserId, User, Read>, key: UserId) → Option<User>
  ! {EtsRead<t>}

fn rand(rng: Random) → Float ! {RandomRead<rng>}
fn info(log: Log, msg: String) → () ! {LogWrite<log>}
```

`Clock`, `Counter` and `Gate` are built-in opaque capabilities. They
cannot cross a tool boundary (C0032).

---

## Errors vs Crashes

- **Domain errors**: `Exn<ParseError>`, `Exn<HttpError>` — values in effect rows.
  `raise(e)` takes a value of type `E` and fits any result position.
  A tool handler's declared error is recorded as `err` and rethrown on
  replay. No Hirð arm catches it (C0069), so it ends the process.
  Return a sum type for failures the caller should match locally.
- **Crashes**: `crash!("msg")` (alias `panic!`) — divergent, reaches
  supervisor. For truly unrecoverable situations. Cannot be caught in normal
  code. Typed `∀a. (String) → a`, so it fits any result position; not an
  effect, so it never appears in the row.

---

## Common Pitfalls

- **Non-exhaustive match** (C0015): cover every constructor or add a `_`
  arm. Arms are comma-separated; omitting the comma is a parse error.
- **Effect rows check for equality** (C0030), not subset: an omitted row is
  `! {}`, so an effectful body with no annotation fails — and so does
  declaring an effect the body never performs. Effect-polymorphic code
  names a row tail (`! {Log, r}`) instead of relying on subsumption.
- **Opaque types outside their module**: constructing (C0022) or
  destructuring (C0021) an opaque type outside its declaring module is a
  compile error — that is the capability discipline doing its job.
- **Undeclared effect heads** (C0027): only user heads (`Audit<t>`,
  `EtsRead<t>`, …) need an `effect` declaration before a row names them.
  `Tool`, `Send`, `Await`, `Spawn`, `Schedule`, `Exn`, `Install`,
  `Supervise`, `Stand`, `Clock`, `Counter`, `Gate`, `Approval`, `Tally` and `Now`
  are built in. Redeclaring one warns (C0056).
- **Milliseconds are bare `Int`s**: `request(p, Get, 60000)` and
  `schedule(c, p, Tick, 1000)` take millisecond counts; there is no
  duration type or literal.
- **Tool arms**: `Tool<X>` requires `X` to be a declared tool (C0033); the
  handler must match the tool's operation signature (C0034) and satisfy
  the tool handler effect rules (C0051). An arm over any other
  built-in head (`Clock`, `Send`, `Exn`, …) is C0069.
- **Externs are tool handlers only**: bind every extern
  (`= "module":"function"`, C0064) to a module an `extern module` in the
  same file declares (C0065); never call or pass one (C0066). Its row is at
  most one `Exn<E>` (C0067), which the handled tool declares (C0068).
- **Tool signatures must be wire-representable** (C0032): no function
  types, no opaque capability types, no process references (`Pid`,
  `ReplyTo`) in args, result, or error types. A tool may declare at most
  one distinct `Exn<E>`. Use a sum type for multiple failure modes.
- **Generic tool uses need concrete types** (C0062): `llm_call` inside
  `fn ask(s: Schema<t>) → t` leaves `t` unknown, and `echo({ v: [] })`
  leaves the element type unknown; fix the types (annotate a `let`). Fixed
  to a function, capability, or process type, the use is C0032.
- **Record arguments need parens**: `f({ title: t })`, never `f { title: t }`
  (a `{` never starts an application argument).
- **Relational operators do not chain**: `a == b == c` is a parse error
  (P0005); write `(a == b) == c`.
- **`+` does not join strings** (C0001): `"id: " + name` is a type error;
  write `"id: " ++ name`.
- **`;` needs a `()` left operand** (C0058): `f(x); g()` requires `f(x)` to
  return `()`. To drop a value on purpose, write `let _ = f(x) in g()`.
- **`Cons`/`Nil` are not predefined**: `List` is built in with no named
  constructors; match it with `[]` and `[x, ..rest]`. `Option` (with
  `Some`/`None`), `Next` (with `Continue`/`Stop`), and `Bool` are
  predeclared, so they need no declaration.
- **Built-in type names are taken** (C0063): no `type`, `type alias`,
  `tool`, or actor message type may be named `Int`, `Float`, `String`,
  `List`, `Schema`, `Pid`, `ReplyTo`, `Clock`, `Counter` or `Gate`. A list-shaped
  ADT needs its own name (`type Seq<a> = Cons(a, Seq<a>) | Nil`).
- **Handlers return `Next<State>`, not `State`**: `= st` in a handler is a
  type error — write `= Continue(st)`; stop with `= Stop`.
- **Handler maps never cross `spawn`/`supervise`**: a `handle` block around
  a spawn does nothing for the spawned actor's tool calls — use `install`.

---

## Modules

```
module Planner

use Ets.{Table, lookup}
use Log as L

pub fn plan(config: PlannerConfig) → Plan ! {Tool<ReadRepo>, Tool<Log>} = ...
```

- `pub` for exports; `pub opaque type` exports the name but keeps
  constructors module-private. Unprefixed is module-private.
- `pub tool` exports the tool: its marker (for `Tool<Name>` rows and
  `handle` arms) and its generated function. `pub actor` exports the actor
  name for `spawn` and child specs, and its message type transparently, so
  another module can name `Pid<Msg>` and construct messages. `pub supervisor`
  exports the name for `supervise` and `child`. Each is imported by its own
  name (`use Worker.{Run, Runner, WorkerMsg, RunnerSup}`); a qualifier import
  reaches the tool function (`Worker.run`) and the constructors only.
- `use Mod` and `use Mod as M` bind a qualifier for `Mod.member` / `M.member`.
  `use Mod.{a, b}` binds `a` and `b` unqualified — and only that: it does not
  also bind the `Mod` qualifier.
- One module per file; the module name is derived from the file path, and a
  `module` declaration must match it.
