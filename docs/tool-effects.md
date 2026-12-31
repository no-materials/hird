# Tool Effects

Tool effects are Hirð's primitive for auditable, structured invocations of
external operations — often non-deterministic, often LLM-mediated. This
document explains what they are, how declarations desugar, how handlers
interact with them, and it is the **normative specification** of the audit
log wire format and of replay semantics. The reference implementation is
the `wire` module of `hird-check`; the golden files under `conformance/`
are the byte-exact contract any other implementation must reproduce.
[`audit-evidence.md`](audit-evidence.md) reads the same stream from the
other side — what it guarantees, what it does not, and the policy under
which the format may change.

## Why tool effects exist

An agent system is, at its core, a program that calls tools: read a
repository, call an LLM, create a ticket, run a command. Three things go
wrong when those calls are ordinary functions:

1. **They disappear.** Nothing in a signature distinguishes a function that
   calls an external service from one that formats a string. Tool effects
   put every external invocation in the effect row, where callers and
   tooling can see it.
2. **They can't be audited.** Ad-hoc logging captures whatever the author
   remembered to log. A tool effect produces a complete, typed invocation
   record — tool name, structured arguments, structured result, timestamp,
   caller — derived by the compiler from the declaration.
3. **They can't be replaced.** Testing against live services is slow and
   flaky. Because a tool call is an effect, a `handle` block swaps its
   implementation — a mock, a recorder, a replayer — without touching the
   code under test.

## Tool declarations

```
tool ReadRepo : { path: Path } → RepoState
tool CreateTicket : { title: String, body: String } → TicketId
tool LLMCall<t> : { prompt: Prompt, schema: Schema<t> } → t ! {Exn<ParseError>}
```

A declaration names the tool (`PascalCase`), gives its input as a record
type, its output type, and optionally a trailing effect row for the other
effects an implementation may perform (typically `Exn<…>` for its failure
mode). A tool may be generic (`LLMCall<t>`); its type parameters scope over
the whole signature.

Each declaration creates three things:

1. **An effect.** `Tool<ReadRepo>` — one shared, built-in `Tool` effect
   applied to the tool's marker type, valid in any effect row and
   composing with other effects normally.
2. **A function.** The tool's name in `snake_case`, with acronym runs kept
   whole (`ReadRepo` → `read_repo`, `LLMCall` → `llm_call`):

   ```
   read_repo : { path: Path } → RepoState ! {Tool<ReadRepo>}
   llm_call : ∀t. { prompt: Prompt, schema: Schema<t> } → t
     ! {Tool<LLMCall>, Exn<ParseError>}
   ```

   Calling it performs the tool effect, so every caller must carry
   `Tool<…>` in its row (or handle it).
3. **An invocation record.** A compiler-derived record type describing one
   call, kept in the checker's side-table under the generated name
   `ReadRepoInvocation`:

   ```
   { tool: String, args: { path: Path }, result: RepoState,
     timestamp: Timestamp, caller: CallerId }
   ```

   `args` and `result` are projected from the signature; `tool`,
   `timestamp`, and `caller` are fixed schema fields injected when a
   record is produced. The record is what the audit log serialises.

### Wire-representability

A tool may declare at most one distinct `Exn<E>` (C0032). The audit log
stores the error value under `err` without identifying its type, so the
tool's signature must determine how to encode and decode it. For several
failure modes, use one sum type such as `type FileError = Missing | Denied`
and declare `Exn<FileError>`.

The audit log also needs to encode the tool's args, result, and optional
error value. The checker rejects the following types anywhere in those
positions, including inside a declared type's constructors (C0032).

- **function types** — not serialisable;
- **opaque capability types** — a capability decoded from a log would be a
  forged capability;
- **process references** (`Pid<…>`, `ReplyTo<…>`) — a process has no wire
  form.

Each use of a generic tool, whether a call or the tool function as a
value, must fix its args, result, and optional error type to known types
that obey the same rules.

```
fn triage(p: Prompt, s: Schema<Ticket>) → Ticket
  ! {Tool<LLMCall>, Exn<ParseError>} = llm_call({ prompt: p, schema: s })

fn ask(p: Prompt, s: Schema<t>) → t
  ! {Tool<LLMCall>, Exn<ParseError>} = llm_call({ prompt: p, schema: s })
  // C0062: `t` is the caller's to choose, unknown here
```

A use at a signature's type variable, inside a let-generalised lambda, or
at a type nothing constrains (`echo({ v: [] })`) is C0062; annotate it
concretely. A use at a function, capability, or process type is C0032.

### Structural schemas

```hird
type alias Ticket = { priority: Int, category: String }
fn describe() → Schema<Ticket> = schema(Ticket)
```

The compiler expands aliases and sorts record labels. Supported types are
closed records and lists built recursively from `String`, `Int` and the
predeclared `Bool`. A shadowed or ambiguous `Bool` is rejected. The checker
tracks nominal types by name, so an imported module that redeclares `Bool`
also makes that name ambiguous for schema derivation.

`Schema<t>` has no public constructor or pattern. A generic function may
forward a schema. At a tool boundary, only a direct argument field declared
with `Schema<…>` can carry one. The checker enforces this again after
substitution. A field declared as `value: t` cannot become a schema field.
Schemas inside containers, results and errors are rejected (C0032).

The Erlang value of `schema(Ticket)` is
`{record, [{category, string}, {priority, int}]}`. The other descriptors
are `string`, `int`, `bool` and `{list, Element}`. Field atoms come from the
compiler. The extern receives the descriptor in the ordinary argument map
and owns any translation to a remote protocol and validation of the reply.

Generated bindings check descriptors against the call's instantiated
signature before the live handler runs and again on each wrapped `next`.
A mismatch crashes before the inner call, even with auditing disabled.
This checks the supplied descriptor. It cannot guarantee that a specialized
handler works for every instantiation or that trusted Erlang uses it.

## Handlers and tool effects

Tool effects are handled like any other effect, DI-style: a `handle` block
provides a function per handled effect, and calls within the block route
through it.

```
handle {
  Tool<ReadRepo> → mock_read_repo,
  Tool<CreateTicket> → mock_create_ticket,
} in planner_main(config)
```

A tool handler takes the tool's input record and returns its output
type (C0034). In `handle` and `install` its effect row must be closed.
It may be pure or carry any combination of the following (C0051).

- `Exn<E>` if the tool declares it. `raise(e)` throws the error value.
  The dispatcher records it under `err` and rethrows it. Replay rethrows
  the same error.
- `Tally` for `tally(counter, delta)` and `compare_and_set(counter, old, new)`.
- `Now` for `now(clock)`, the wall time in milliseconds since the Unix epoch.
- `Approval` for `gate_ask`, `gate_take` and `gate_answer`. The
  [approval demo](../demo/approval/) wraps a deployment with a wait
  for a verdict. An approver actor takes the request and answers it
  through two tools. Both sides replay from their own recorded calls.

Create resources with `counter()`, `clock()` and `gate()` outside the
handler and capture them in a lambda. A counter starts at zero. Adding
zero reads it.
The [phrasebook](../phrasebook.md#tool-handler-effects) shows a meter.

`handle` removes the handled `Tool<…>` from the body row. `install` adds
`Install` and leaves the body's effects intact. In both cases the tool
call still carries its declared error. Evaluating a handler expression
counts toward the enclosing row, but running that handler contributes
no extra effects. Only a tool handler can observe counter state, read
time or operate a gate. These operations cannot reach `main`, actor callbacks
or child start arguments (C0070). Only `main` and its helpers may install
handlers (C0071 in actor callbacks).

Replay skips the handler entirely. To keep the stream replayable, a
dispatch inside a running handler fails with
`{nested_dispatch, Outer, Inner}` before lookup or recording. This also
covers calls hidden behind another `handle` in the same process.

### Real tools: Erlang-bound externs

An extern binds an Erlang function for use as a tool handler.

```
extern module "files.erl"

type FileError = Missing(String) | Unreadable(String)
tool ReadFile : { path: String } → String ! {Exn<FileError>}

extern fn erl_read_file(args: { path: String }) → String ! {Exn<FileError>}
  = "files":"read"

fn main() → () ! {Exn<FileError>} =
  handle { Tool<ReadFile> → erl_read_file } in recite("poem.txt")
```

- `extern module "files.erl"` declares the Erlang source, relative to the
  declaring `.hird` file. `hird build` compiles it with the program,
  through the build cache. The file name is the Erlang module; names
  starting with `hird_` are reserved (C0065). A missing file is a build
  error, not a check error: the checker reads no files.
- `= "files":"read"` binds the function (C0064), from a module the same
  file declares (C0065).
- Use an extern as the handler of a `Tool<…>` arm in `handle` or
  `install`, directly or as the inner handler of `wrap`. Calling it,
  binding it or passing it as a function argument is C0066.
- An extern's row is at most one `Exn<E>` (C0067), and the tool must
  declare it (C0068).

The Erlang function takes the tool's argument value and returns its
result, in the generated code's value mapping. Records are maps with atom
keys, strings are UTF-8 binaries, `()` is `ok`, `Bool` is `true` or
`false`, lists are lists, and constructors are tagged tuples
(`Missing(p)` is `{missing, P}`; a nullary one is a bare atom). A
declared error is raised with `throw({hird_exn, Error})`. Any other
exception is a crash.

```erlang
-module(files).
-export([read/1]).

read(#{path := Path}) ->
    case file:read_file(Path) of
        {ok, Text} -> Text;
        {error, enoent} -> throw({hird_exn, {missing, Path}});
        {error, Reason} ->
            throw({hird_exn, {unreadable, atom_to_binary(Reason)}})
    end.
```

The checker cannot read Erlang, so the declared type is a promise, and
the invocation record checks it. A result or error that the tool's types
cannot encode crashes the caller with `{handler_result, Tool, Mismatch}`
or `{handler_error, Tool, Mismatch}` before the value reaches Hirð code,
and no record is written. The same check covers handlers installed from
Erlang with `hird_handlers:install_handler/2`. `demo/real_tool/` is a
complete example.

### Wrapping a handler

A [wrapper](../phrasebook.md#wrapping-a-tool-handler) receives `next`
and the tool arguments. Calling `next` invokes the inner handler directly.
While an audit sink runs, `next` checks an extern's result against the
tool's result shape at the call site's type arguments. A mismatch raises
`{handler_result, Tool, Mismatch}` before the wrapper sees the value.
A thrown domain error reaches the dispatcher unchanged.

Only the outer dispatch records the program's arguments and final result
or error. Replay skips both the wrapper and the inner handler.

### The audit sink is a capability

The runtime records each dispatch automatically. A program that also
emits its own audit events can take an explicit sink and emit before
calling the tool. Both effects stay visible in the caller's row.

```
fn audited_read(
  sink: AuditSink,
  emit: { sink: AuditSink, line: String } → () ! {Audit<sink>},
  args: { path: Path }
) → RepoState ! {Audit<sink>, Tool<ReadRepo>} =
  let logged = emit({ sink: sink, line: "ReadRepo" }) in read_repo(args)

fn plan_audited(sink: AuditSink, emit: …, p: Path)
  → RepoState ! {Audit<sink>, Tool<ReadRepo>} =
  audited_read(sink, emit, { path: p })
```

`Audit<sink>` is a capability effect: it carries the sink parameter's
type, so the row records that this function emits audit records and what
it emits them through. Omit the `sink` parameter and the program does not
type-check — there is no ambient sink to reach for. The default sink
serialises records as JSON lines, one record per line, in the canonical
form below.

## Audit log format (normative)

The audit log is JSON lines: one record per tool invocation, one
invocation per line, `\n`-terminated. This section is the specification;
`conformance/v1/` holds golden files that any producer must reproduce byte
for byte.

### Envelope

Fields appear in exactly this order:

| field            | type            | notes                                    |
|------------------|-----------------|------------------------------------------|
| `schema_version` | integer         | required; this document specifies `1`    |
| `tool`           | string          | the tool's declared name                 |
| `args`           | value           | the input record, encoded as below       |
| `result`         | tagged object   | `{"ok":…}` or `{"err":…}`                |
| `timestamp`      | string          | RFC 3339 UTC, millisecond precision      |
| `caller`         | string          | `"Module.function@process"`              |
| `meta`           | object          | optional; omitted entirely when absent   |

```json
{"schema_version":1,"tool":"ReadRepo","args":{"path":"/home/user/repo"},"result":{"ok":{"files":[],"status":"clean"}},"timestamp":"2026-05-22T12:00:00.000Z","caller":"Planner.plan_repo@main","meta":{"duration_ms":42}}
```

- **`result` is tagged.** Failed invocations are first-class:
  `{"err":<value>}` carries the error value from the tool's declared
  `Exn<…>` row. A log replays failures as faithfully as successes.
- **`timestamp` and `caller` are injected.** There is no ambient clock;
  the recording handler supplies both. The timestamp form is exactly
  `2026-05-22T12:00:00.000Z` (millisecond precision, `Z` offset). The
  caller names the call site, `Module.function`, or the actor form inside
  generated actor callbacks (`"Planner.init"`,
  `"Planner.handle_msg/PlanRepo"`), followed by `@` and the identity of
  the process that made the call:
  `"Planner.handle_msg/PlanRepo@PlannerSup/planner"`. An identity names a
  process by how the program started it, so it is the same in every run:
  `main` for the process running `main`, `Sup/child` for a supervised
  child (kept across restarts), and `Spawner/Actor#N` for the N-th
  `spawn` of `Actor` by the process `Spawner`. A process no Hirð code
  started — a test harness's — has no identity, and its records carry
  the call site alone. Decoders treat `caller` as an opaque string; only
  replay reads the identity, to match each process's calls separately.
- **`meta` is observer-populated.** Transport metadata (`duration_ms`,
  retries, trace ids) belongs to whoever recorded the invocation, not to
  the compiler-derived record, whose five fields are `tool`, `args`,
  `result`, `timestamp`, `caller`. `meta` values are plain JSON
  (self-describing), keys sorted.

### Value encoding

Encoding is canonical — for a given value there is exactly one byte
sequence: no whitespace, deterministic ordering. It is injective *per
type*; decoding is type-directed against the tool's signature and
validates shape, labels, constructor names, and arities.

| Hirð value        | JSON                                                  |
|-------------------|-------------------------------------------------------|
| unit `()`         | `null`                                                |
| `Int`             | integer, exact within `i64`                           |
| `Float`           | shortest round-trip decimal, plain notation, finite   |
| `String`          | JSON string (`"` `\` and controls escaped, rest verbatim) |
| list              | array                                                 |
| tuple             | array of fixed arity                                  |
| record            | object, keys in sorted label order                    |
| ADT value         | `{"ctor":"Name","args":[…]}`, fields in that order    |

- `Bool` is an ADT like any other: `{"ctor":"True","args":[]}`. No special
  case.
- NaN and the infinities are **not wire-representable**; encoding them is
  an error.
- Float canonical form is the shortest decimal string that round-trips,
  written in plain (non-exponent) notation; integral floats print without
  a fractional part (`1`, not `1.0`).

A schema argument uses the existing constructor encoding. The leaf tags
`String`, `Int` and `Bool` have no arguments. `List` takes one descriptor.
`Record` takes one list of `[label, descriptor]` pairs in sorted label order.
For example, `schema(List<Int>)` encodes as
`{"ctor":"List","args":[{"ctor":"Int","args":[]}]}`. The decoder checks
every tag, label and child against the concrete signature. Changing a field
type changes the replay argument even if the recorded outcome was a timeout.
Alias names and declaration order have no effect.

### Upgrade path

v0.1 provides structured, deterministic, diffable logs — no
tamper-proofing. `schema_version` is required on every record precisely so
later versions can add content addressing, record chaining, or signatures
without ambiguity. A decoder for version 1 must reject other versions.
Which changes require a bump and which do not is the stability policy in
[`audit-evidence.md`](audit-evidence.md#wire-format-stability-policy).

## Replay semantics

A log contains full arguments and tagged results for every invocation —
enough to re-run a program without its tools. Replay is not a language
mode; it is a handler choice:

- a **live handler** calls the real tool;
- a **replay handler** reads the log and returns logged values.

The core of replay is a pure function:

```
(log, position, tool, args) → Result<result, Divergence>
```

Matching is **strict sequential per process**. A log holds one stream per
process: the records whose caller names that process, in log order
(records naming no process form one anonymous stream). A call is matched
against the next record of its own process's stream, at that record's
`position` in the log: the record must have the same tool and
byte-identical arguments as the request, and its logged result — `ok` or
`err` — is returned; the stream advances by one. Any mismatch is a hard
error carrying a structured `Divergence` value: the process's stream is
exhausted, the tool differs, or the args differ.

How the streams interleave is not matched. The log orders records by
when calls *completed*, across every process; a replay serves each call
at once, so concurrent processes reach the cursor in whatever order the
scheduler runs them, which is rarely that one. Within one process the
order is the program's own: given the same tool results and the same
messages in the same order, a process makes the same calls. That is the
determinism replay relies on, and it does not extend across processes —
see what a replay does not fix, below.

Keyed matching (find a record by tool and args anywhere in the log) and
live fall-through (execute for real on a miss) are deliberately excluded:
both reintroduce the nondeterminism replay exists to remove. The process
selects a stream, never a record. If a program diverges from its log, the
honest answer is an error, not a guess. The same holds if the replay
cursor itself is lost: a run whose cursor exits mid-replay fails every
later call rather than running it live, and halts with status 1.

*What a replay does not fix.* The log records tool calls, not messages.
A process whose calls depend on the order messages from *independent*
senders arrive in — two workers reporting to one collector, say — may
receive them in another order under replay, and then diverges: honestly,
since its calls did change, but on a faithful recording. Messages from
one sender, or from senders in one causal chain, arrive in the same order
every run, and those programs replay exactly.

*Provisional*: the shape of divergence reporting (what context a
`Divergence` carries and how it renders) may be refined after experience
with real runs; strict-sequential matching within a process is settled.

### Recording and replaying a run

The CLI is the workflow. Recording routes the audit stream — emitted
unconditionally, whatever handlers are installed — to a file:

```sh
hird run demo/agent_planner.hird --audit-file demo/agent_planner.golden.jsonl
```

The sink opens the file for append — an audit log is evidence, not a
scratch buffer — so re-recording over an existing log means removing it
first.

Replaying feeds that file back as the tool implementation:

```sh
hird run demo/agent_planner.hird --replay demo/agent_planner.golden.jsonl
```

The replay cursor is consulted ahead of handler resolution, so the log
wins over every `handle` and `install` block in the program: no tool runs,
no service is contacted, and each call receives its logged result —
`err`-tagged records rethrow the failure the recorded handler raised. A
replayed run audits the same stream it consumed (fresh timestamps), so
`--replay` and `--audit-file` combine into a round trip (each process's
records in the same order; across processes, in the order the replay ran
them). Two conditions fail the run: a call its process's stream does not
match, which crashes with a `replay_divergence` naming the process, the
log position its stream expected, the recorded call, and the offered
one; and a log the run did not read to the end, since a truncated replay
is not a faithful one. The cursor remembers the first divergence. Even
if a supervisor restarts the actor and it consumes the rest of its
stream, the run still fails with that divergence.

The log loads before `main` runs: a line of another `schema_version`, or
one naming a tool the program does not declare, fails the load, as does a
record that does not decode against the tool's signature. A generic
tool's record is the exception, because its shapes depend on the types
its call fixes: it decodes when that call is offered, at those types, and
a record that does not decode there is an `args_mismatch` — the program
calls the tool at other types than the recorded run did.

### Recorded runs as regression evidence

A checked-in recording is a behavioral test with no oracle to maintain:
replay it in CI, and the build fails the moment the program's decisions
drift from the recorded ones. `demo/agent_planner.golden.jsonl` is one
run of the planner demo, replayed by the demo test suite.

Because matching is on tool and arguments — never on results — a golden
log pins *what the agent decided to do*, not what the world answered.
Widening the demo's actionability rule from `priority > 0` to
`priority >= 0` files a ticket for a task the recorded run analyzed away,
and the fifth call diverges:

```
{replay_divergence, #{kind => args_mismatch, process => <<"PlannerSup/planner">>,
  position => 4, log_size => 7,
  expected => #{tool => create_ticket, args => #{title => <<"Fuzz the parser">>, …}},
  offered  => #{tool => create_ticket, args => #{title => <<"Tidy whitespace">>, …}}}}
```

Re-record deliberately, as its own reviewable change: the diff of a
golden log is the diff of the agent's behavior. Timestamps are the one
field a replay cannot reproduce (each run stamps its own), so compare a
recorded stream to its golden with the timestamp values blanked.

### Record once, fan out

Because replay serves every tool result from the log, a recording is a
*fixed environment*. Replay one recorded episode against several
variants of a program and every arm meets a byte-identical world, so
whatever the arms do differently is attributable to the programs alone.

Strict-sequential matching then puts every arm on one axis — the
recording's own positions. An arm that replays green made exactly the
recorded decisions. In the planner, every call is made by one process,
so an arm that crashes at position K made the episode's first K calls,
in order, with the same arguments, and then offered something else. That
makes arms comparable with each other and not only with the recording:
two arms that part at different positions agree with each other up to
the earlier of the two. In a recording of several processes the axis is
per process: a divergence at position K says the process it names made
its own recorded calls before K, and says nothing about how far the
others had got.

Fan the planner recording out over the demo and two variants of it, each
one edit away: an *eager* arm that files a ticket for every task
(`priority > 0` widened to `priority >= 0`), and an *announce-first* arm
that announces a ticket before filing it rather than after (the
`create_ticket` and `log` lines of `file_tickets` swapped).

```sh
# One directory per arm, each holding an agent_planner.hird — the module
# name is checked against the file name, so every arm keeps the demo's.
for arm in arms/*; do
  hird run "$arm/agent_planner.hird" --replay demo/agent_planner.golden.jsonl
done
```

Each arm exits green or crashes with a `replay_divergence`; collected,
that is the evaluation:

```
baseline        agreed with all 7 calls
announce-first  parted at call 2 (tool_mismatch)
eager           parted at call 4 (args_mismatch)
```

Read across: both variants make the episode's first two calls. At call 2
the episode files a ticket — which the eager arm still matches, and the
announce-first arm does not, logging instead. The baseline is the
control: it is the program the episode was recorded from, so it replays
green, and every departure below it belongs to an edit rather than to the
harness.

This is a pattern, not a product. There is no evaluation subcommand: an
exit status and a divergence report per arm are the whole harness, and a
shell loop is the fan-out. The demo test suite runs the example above.

Two limits are worth stating plainly. Matching is on calls and never on
results, so a fan-out compares *decisions*, not outcomes — an arm is not
better or worse, only earlier or later to leave the episode. And replay
stops at the first departure: to see what a variant does after it parts,
record that variant live with `--audit-file` and diff the two recordings.

## Tool effects vs regular effects

| | regular effect | tool effect |
|---|---|---|
| declared by | `effect Log`, `effect Audit<t>` | `tool ReadRepo : …` |
| carries | a name and type arguments | a full operation signature |
| generates | nothing | function + invocation record |
| in a row | `{Log}` | `{Tool<ReadRepo>}` — one shared `Tool` effect per marker |
| handled by | DI-style `handle` | same, uniformly |
| audit | nothing intrinsic | structured invocation record, wire format |
| signature constraint | none | args/result must be wire-representable |

A tool effect *is* an effect — same row algebra, same handlers, same
polymorphism. What the `tool` declaration adds is structure: a typed
operation signature the compiler can derive records from, and a wire
format those records serialise to.

## Declaring tools for LLM-mediated operations

LLM calls are schema-typed. The standard tool is:

```
tool LLMCall<t> : { prompt: Prompt, schema: Schema<t> } → t ! {Exn<ParseError>}
```

Guidance:

- **Let the schema fix the type.** The `Schema<t>` argument ties the
  result type to the call site through ordinary unification:
  `llm_call({ prompt: p, schema: schema(Ticket) })` has type `Ticket`.
  Each call must fix `t` concretely, since the call is recorded at it: a
  helper generic in `t` that calls `llm_call` is rejected (C0062). Do
  not declare LLM tools returning raw `String` and parse downstream — that
  discards the typing story and hides the failure mode.
- **Declare the failure mode.** A response that does not conform to the
  schema raises `Exn<ParseError>`. Callers see it in the row and must
  handle it or carry it.
- **Keep args wire-representable and meaningful.** The invocation record
  is your audit trail of what the model was asked and what it answered;
  structure prompts and schemas as declared types, not opaque blobs.
- **Mock in tests, replay in audits.** A handler substitutes a canned
  response for `Tool<LLMCall>` in tests; a replay handler re-serves a
  recorded interaction deterministically, failures included.

## Example: the planner demo's tools

```
tool ReadRepo : { path: String } → { files: List<String>, status: String }
tool CreateTicket : { title: String, body: String } → TicketId
```

`read_repo` performs `Tool<ReadRepo>`; `create_ticket` performs
`Tool<CreateTicket>`. Both effects share the `Tool` head in a row:

```
fn plan(p: String) → TicketId ! {Tool<ReadRepo>, Tool<CreateTicket>} =
  let state = read_repo({ path: p }) in
  create_ticket({ title: "Flaky CI", body: "Investigate flaky CI on main" })
```

A run of the planner under a recording handler produces the demo's
headline output, one line per invocation (this is
`conformance/v1/planner_log.jsonl`):

```json
{"schema_version":1,"tool":"ReadRepo","args":{"path":"/home/user/repo"},"result":{"ok":{"files":[],"status":"clean"}},"timestamp":"2026-05-22T12:00:00.000Z","caller":"Planner.plan_repo@main","meta":{"duration_ms":42}}
{"schema_version":1,"tool":"CreateTicket","args":{"body":"Investigate flaky CI on main","title":"Flaky CI"},"result":{"ok":{"ctor":"TicketId","args":["TCK-42"]}},"timestamp":"2026-05-22T12:00:01.250Z","caller":"Planner.plan_repo"}
{"schema_version":1,"tool":"HttpGet","args":{"url":"https://ci.example/status"},"result":{"err":{"ctor":"HttpError","args":[503,"service unavailable"]}},"timestamp":"2026-05-22T12:00:02.000Z","caller":"Planner.check_ci","meta":{"duration_ms":1200}}
```

Reading it back through the replay handler re-runs the planner
deterministically: the same repository state, the same ticket id, and the
same HTTP failure, with no repository, ticket system, or network anywhere
in sight.

## v0.1 limitations

- The standard tools (`llm_call`, `http_get`, `http_post`, `read_file`,
  `write_file`, `shell`) are proven by type-checked fixtures but are not
  importable by user programs until standard-library resolution lands.
- Replay is whole-log: a run replays one recorded log from its first call
  to its last. There is no partial replay (a prefix from the log, the
  rest live) and no per-tool selection.
- The audit log has no tamper-proofing (content addressing, chaining,
  signatures); the `schema_version` field reserves the upgrade path.
- A generic tool is recorded at the types each use fixes, so no function
  generic in the tool's parameters can call it (C0062). Passing a
  `Schema<t>` through a helper still requires a concrete type at dispatch.
- Types are identified across modules by name, as the checker identifies
  them: two modules declaring different ADTs of one name share one entry
  in the runtime's merged signature tables.
- Erlang code behind an extern runs unsandboxed in the program's
  emulator. Rows bound what the Hirð side does, not what the Erlang side
  does, and Erlang that messages the program's processes or calls its
  generated functions leaves no record.
- The build supports Erlang libraries from OTP only.
