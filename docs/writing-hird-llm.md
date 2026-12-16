# Writing Hirð — constraints and reference for LLM agents

This document is for LLM agents generating or editing Hirð code. It
lists the constraints the compiler enforces, the tooling available to
query the compiler instead of guessing, and the mistakes the compiler
most often catches in generated code.

Include [`phrasebook.md`](../phrasebook.md) in your context window: it
is the dense canonical-pattern reference (~3k tokens) and every
snippet in it reflects the implemented compiler. A complete, working
program exercising every major construct is
[`demo/agent_planner.hird`](../demo/agent_planner.hird).

## Hard constraints (compile errors, not style)

**Naming is enforced by the lexer.** `snake_case` for values,
functions, parameters, and bindings; `PascalCase` for types,
constructors, actors, supervisors, effects, and modules. A
lowercase-initial name may not contain an uppercase letter; an
uppercase-initial name may not contain `_`. There is no escape hatch.

**One canonical operator form.** `->`, `=>`, and `\` normalise to
`→`, `⇒`, and `λ` at lex time. Emit either; expect to read the
Unicode forms in existing source and compiler output.

**Effect rows are checked for equality.** A function's declared row
(`! {…}`) must equal exactly what its body performs — not a superset,
not a subset. An omitted annotation means `! {}` (pure), so any
effectful function *must* be annotated. Effect polymorphism is
expressed with a row tail (`! {r}` or `! {Log, r}`), never by
subsumption.

**Only user effect heads need declarations.** `Tool<…>`, `Send<…>`,
`Await<…>`, `Spawn<…>`, `Schedule<…>`, `Exn<…>`, `Install`, `Supervise`,
`Stand`, `Clock`, `Counter`, `Gate`, `Approval`, `Tally` and `Now` are built in.
Declaring one with `effect` is redundant (warning C0056). A head of
your own (`Audit<t>`, `Log`) must be declared: `effect Audit<t>`.

**Expression-oriented, no blocks.** Every body is one bare expression
after `=`; sequence unit-valued effects with `a; b` (C0058 if `a` is not
`()`), and name a value with `let x = e in …`. Braces in expression
position are always record literals. `if` always has `then` and
`else`. `match` arms are comma-separated and must be exhaustive.

**No ambient state.** There is no global `now()`, `random()`,
`print()`, or logging. Non-determinism and I/O enter a function only
through capability parameters (typed opaque handles) and tool calls,
and both show up in the effect row. Time is the built-in case: `Clock`
is an opaque type, `clock()` is the only way to obtain one and carries
the effect `Clock`, and `schedule(clock, pid, msg, delay_ms)` (effect
`Schedule<Msg>`) is the only way to have a message delivered later.
Delays and `request` timeouts are plain `Int` milliseconds. Inside an
actor's `init` or handlers, `self()` is the actor's own `Pid<Msg>`; a
periodic actor schedules `Beat` to `self()` from `init` and from its
`Beat` handler. A supervised actor is handed its clock through the child
spec — `start_args: Cfg(clock(), 1000)` is the one effect `start_args`
may perform. Opaque types cannot be
constructed or destructured outside their declaring module — do not
try to work around a capability by pattern-matching it open.

**Aliases name shapes; ADTs carry identity.** `type alias Name<params> =
T` makes `Name` stand for the type expression `T` — a record, a tuple, a
function type — and every use expands to `T`. An alias has no identity:
it unifies with the shape written out and with any other alias of it, and
tools, the audit format, and codegen see only the expansion. Name a
tool's argument record once (`type alias LogArgs = { … }`, then
`tool Log : LogArgs → ()` and `fn demo_log(args: LogArgs)`). An alias
cannot refer to itself (C0059) and cannot be `opaque` (P0007); when a
type must be distinct or hidden, declare an ADT with `type`.

**Records are closed; update with `..base`.** `{ f: v, ..base }` is
`base` with `f` replaced: the result has `base`'s record type, every
listed field must exist in it (C0010), the base must be a known record
(C0009, annotate if inferred), and `{ ..base }` with no fields is an
error (C0060), not a copy. One base, last (P0008). Prefer record-shaped
actor state read as `st.field` and rebuilt as
`Continue({ field: …, ..st })` over positional constructors.

**Tools are the only I/O boundary.** `tool Name : {args} → result`
creates the `Tool<Name>` effect and a callable `name` function. Tool
signatures must be wire-representable (no function types, opaque
capabilities, or process references), and each call of a generic tool
must fix its type parameters to concrete types. A lexical `handle`
discharges the tool effect. Handler maps never cross a process boundary.
For spawned or supervised actors, use `install` from `main` or its helpers.
It populates the registry and preserves the body's effects.

**Tool handler effects.** Capture `counter()`, `clock()` or `gate()` outside
the handler. Inside, `tally(c, n)` adds and returns the new count,
`compare_and_set(c, old, new)` updates conditionally and returns `Bool`,
`now(clock)` reads wall-clock milliseconds and `raise(e)` raises the
tool's declared error. `gate_ask(g, text)` waits for a `Bool` verdict.
Use separate tools for `gate_take(g)` and `gate_answer(g, ticket, allow)`
as in the [approval demo](../demo/approval/). Replay skips the handler.

**Real implementations are Erlang externs.** `extern module "x.erl"`
declares a hand-written Erlang source next to the program, and
`extern fn erl_f(args: A) → R ! {Exn<E>} = "x":"f"` binds one of its
functions. Use the extern in a `Tool<…>` arm directly or through
`wrap(erl_f, λnext a → metered(c, next, a))`. Call `next(a)` inside
the wrapper. Calling the extern directly is C0066. Its row is at
most the one `Exn` its tool declares.

**Entry point.** `hird run` requires exactly one `fn main() → ()`
with no parameters and no residual `Tool<…>` in its row. `Install`,
`Supervise`, `Stand`, `Clock`, `Counter`, `Gate`, `Send`, `Await` may remain.
A program halts when `main` returns, supervision trees included.
End `main` with `stand()`
(effect `Stand`) to keep it up until Ctrl-C or SIGTERM, which shuts the
trees down and syncs the audit stream first. A tree that exhausts its
restart budget ends the stand too: the other trees stop and the program
exits 1.

## Querying the compiler

Do not infer types, effect rows, or actor protocols from reading
source when you can ask the compiler.

### CLI (available now)

```sh
hird check <file-or-dir>                  # full type/effect check, coded diagnostics
hird emit-ast <file> --json               # typed IR of every definition
hird emit-effect-graph <file> --json      # actors, mailboxes, handler rows, supervisors, tools, functions
hird effect-diff <baseline.json> <file>    # nonzero exit when effect reach widens (--exact: on any drift)
hird build <file>                         # + emit and compile Erlang
hird run <file>                           # + execute; audit JSON lines on stdout
```

The tight loop is: generate → `hird check` → read the diagnostic
codes → fix → repeat. Diagnostics are structured (code, message,
span) and the codes are stable; the table below maps the common ones.

### MCP server (`hird-mcp`)

The MCP server exposes the same compiler pipeline as structured tools
for agent frameworks. The `hird-mcp` binary speaks MCP over stdio
(newline-delimited JSON-RPC); point your MCP client at it with no
arguments. Errors (missing file, undefined name, parse or type errors)
come back as structured `isError` results carrying diagnostics.

Start and end every edit with `check_file`: it is the only tool that
reports warnings, and it lists every diagnostic of the program at once
where the other tools stop at the queried file's first error. Each
diagnostic carries the `file`, the stable `code` from the tables below,
`severity`, `message`, an optional `help` hint, and a 1-based character
position (`line`/`column` to an exclusive `end_line`/`end_column`).

| Tool | Returns |
|---|---|
| `check_file(file)` | `ok` and every diagnostic of the file's program, warnings included. |
| `list_definitions(file)` | Module outline: every bound name with kind, line, signature, doc, token cost; the imports. |
| `infer_type(file, line, column)` | Inferred type and effect row of an expression. |
| `lookup_definition(file, name)` | Source location, type, doc, kind of a definition. |
| `explain_effect_row(file, fn_name)` | A function's row with each effect explained. |
| `render_ir_fragment(file, name)` | IR JSON for one definition. |
| `explain_actor_protocol(file, actor_name)` | Message constructors, state type, handler signatures, effect summary. |
| `emit_actor_effect_graph(file, actor_name)` | Actor/effect graph rooted at the actor across the whole program: supervisors, transitive tool effects, each node tagged with its module. `actor_name` may be `Qualifier.name`. |
| `get_context_for_symbol(file, name, budget)` | Token-budget-aware symbol summary (type, row, callers, callees). |
| `get_context_budget(file)` | Approximate token cost of the project's types/effects/actors/tools. |

Prefer `explain_actor_protocol` / `emit_actor_effect_graph` over
reading actor source: effect rows are per-process and local by
design, so "what does this actor transitively do" is a tooling query,
not something visible in any one signature.

The server also serves this guide, the parser code index, and the
phrasebook as MCP resources (`hird://docs/writing-hird-llm`,
`hird://docs/parser-diagnostics`, `hird://phrasebook`), embedded in the
binary, so a client needs nothing handed over out of band. One prompt,
`author_supervised_module(file, purpose)`, scripts the loop below:
write a supervised actor module, then verify it through the tools
until the compiler confirms it.

### The verification loop over MCP

The loop an authoring agent runs, correcting from tool output alone:

1. Write the module, then call `check_file`. Diagnostics come back for
   every declaration at once, so one round shows the whole shape of what
   is wrong rather than the first error.
2. Fix by code and position, not by re-reading the source. A `P…` parse
   diagnostic points at the offending token and its `help` says what to
   change (`P0006`: "remove `→ …`"). A `C0030` message names the row the
   body actually performs; write that row. A `C0001` "expected
   `Next<…>`" at a handler means the outcome was not wrapped in
   `Continue(…)`; the diagnostic's `end_line` is the expression to wrap.
   A warning such as `C0056` says what to remove.
3. Expect a cascade to collapse. `C0038` (the actor summary disagrees
   with its handlers) usually follows a handler-row `C0030` and needs no
   edit of its own; re-check before touching the summary.
4. Repeat until `check_file` reports `ok: true` with no diagnostics,
   warnings included. Every call re-reads the directory, so an edit on
   disk is seen by the next call without restarting the server.
5. Clean is not the same as right. Confirm the intent with the
   introspection tools: `explain_actor_protocol` for the handlers and
   the actor's row, `emit_actor_effect_graph` for the supervisor and
   tools the actor reaches, `explain_effect_row` for `main`.

`crates/hird-mcp/tests/verification_loop.rs` scripts exactly this loop
against a draft with five typical mistakes and pins it as a test.

## Common generated-code mistakes and how the compiler catches them

| Mistake | Caught by |
|---|---|
| Effectful body with `! {}` or no annotation | C0030 — declared row ≠ inferred row, anchored at the introducing call |
| Declaring an effect the body never performs | C0030 (equality cuts both ways) |
| `! {r}` over a body that performs concrete effects, or none | C0061 — a signature row variable is the caller's row; name the effects instead |
| `f(x); g()` where `f(x)` is not `()` | C0058 — bind the value with `let`, or drop it with `let _ = f(x) in` |
| Naming a user effect head (`Audit<t>`) in a row without declaring it | C0027 unknown effect |
| Declaring a built-in head (`effect Tool<t>`) | C0056 redundant declaration (warning) |
| Non-exhaustive `match` over a sum type | C0015, listing the missing constructors |
| Matching `Cons`/`Nil` on a `List` (built-in `List` carries no constructors: match `[]` and `[x, ..rest]`; `Option` with `Some`/`None` is predeclared) | C0007 unknown constructor |
| Declaring a type named after a built-in (`type List<a> = Cons(a, List<a>) \| Nil`, an alias `String`, a tool `Clock`) | C0063 — `Int`, `Float`, `String`, `List`, `Pid`, `ReplyTo`, `Clock` are taken; pick another name |
| Constructing or destructuring an opaque capability outside its module | C0022 / C0021 |
| `Tool<X>` arm where `X` is not a declared tool | C0033 |
| Handler whose type does not match the tool's signature | C0034 (non-function handler: C0031) |
| Open or forbidden tool handler row | C0051 — only `Approval`, `Tally`, `Now` and the tool's declared `Exn<E>` are allowed |
| `Approval`, `Tally` or `Now` reaches `main`, an actor or child start arguments | C0070 — move the operation into a tool handler |
| `Install` reaches an actor | C0071 — install from `main` |
| A `handle` or `install` arm over `Clock`, `Send`, `Exn<E>`, or another built-in head but `Tool` | C0069 — no handler runs for it; arms name a `Tool<…>` or a user-declared effect |
| An extern without `= "module":"function"`, or with a function name that is not a plain atom | C0064 |
| A binding to a module no `extern module` in the file declares, or a bad `extern module` path | C0065 — a relative `.erl` path whose file name is a plain, non-`hird_` module |
| Calling an extern, binding it with `let`, or passing it to a function | C0066 — install it as a tool's handler instead |
| An extern row with anything but one `Exn<…>` | C0067 |
| An extern's `Exn<E>` that its tool does not declare | C0068 — add it to the tool's row |
| `stand()` inside an actor's `init` or handler | C0054 — it would park the actor's process; stand from `main` |
| `self()` outside an actor's `init` or handler | C0055 — only an actor has an own pid |
| Effectful `start_args` other than `clock()` | C0049 — start arguments run in the supervisor; acquiring the clock is the one exception |
| Function, capability, `Pid`, or `ReplyTo` types in a tool signature, or a generic tool used at one | C0032 — not wire-representable |
| A generic tool called at a type variable (`llm_call` inside a function generic in `t`), or at a type nothing fixes | C0062 — each use is recorded at concrete types; fix them |
| Recursive `type alias` (`type alias L = List<L>`) | C0059 — recursion is for ADTs; declare a `type` |
| `pub opaque type alias` | P0007 — an alias has no constructors to hide; use `pub type alias` |
| `{ ..st }` as a copy | C0060 — use `st` itself; an update lists at least one field |
| `{ z: 1, ..p }` where `p` has no `z` | C0010 — records are closed; an update cannot add fields |
| `f { a: 1 }` instead of `f({ a: 1 })` | parse error — `{` never starts an application argument |
| Chained comparisons `a == b == c` | P0005 — relational operators do not associate |
| `"id: " + name` to join strings | C0001 — `+` is `Int` only; join strings with `++` |
| Missing comma between `match`/`handle` arms | P0001 |
| camelCase / SCREAMING_CASE identifiers | lexer rejection, surfacing as P0001/P0002 parse errors |
| Statement-block bodies `fn f() = { let x = 1; x }` | parse/check errors — `{…}` is a record; use `let … in` |

Two semantic traps that type-check but behave unexpectedly:

- `install` does not discharge the body's `Tool<…>` effects; only
  `handle` does. A `main` that calls tools directly needs `handle`.
- `request` blocks for its timeout (an optional third `Int` argument in
  milliseconds, 5000 by default) and a timeout *crashes the caller* (no
  `Exn` in the row); dropped or double `reply` also surfaces as a
  timeout. Crash handling belongs to supervisors, never to the caller.
- A scheduled message cannot be cancelled, and one aimed at a process
  that has exited is dropped: a restarted actor's pending ticks are
  gone, so schedule the first tick in `init`, not only in a handler.

## Checklist before emitting a program

1. Every user effect head used in a row is declared (`effect Audit<t>`, …);
   built-in heads (`Tool`, `Send`, …) are not redeclared.
2. Every function's row equals its body's effects exactly.
3. Every `match` covers every constructor (or has `_`).
4. Actor handler rows are per-handler, and the actor's trailing
   summary equals their union; handlers cover the whole message type.
5. Tool calls resolve: `handle` in-process, `install` for actors.
6. `main` is `fn main() → ()`, no params, no residual `Tool<…>`.
7. Run `hird check` and iterate on the codes — it is cheaper than
   being clever.
