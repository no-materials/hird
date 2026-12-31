# Changelog

All notable changes to Hirð are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/), with the pre-1.0 caveat that
minor versions may break the language surface and the tooling APIs.

The tree-sitter grammar (`tree-sitter-hird/`) versions on its own
schedule and is not covered by these entries.

## [Unreleased]

### Added

- `schema(T)` derives a typed descriptor for structured tool arguments.
  Audit records preserve the descriptor for offline replay. `Schema` is now
  a reserved type name. Replace fixture declarations and hand-written
  schema values with the built-in `Schema<T>` and `schema(T)`.

## [0.5.0] — 2026-12-16

Hirð tools can now call Erlang functions. Wrap a handler to meter calls,
enforce a budget or wait for approval. Replay serves the recorded
outcomes without running the wrapper or contacting the service.

**Upgrading from 0.4.** Re-record your audit logs before using them as
replay tests. Replay now matches each process's calls separately, and
older recordings lack the process identities it needs. Pass
`--audit-file` and `--replay` to `hird run` instead of `hird build`.

### Added

- **Approval gates.** Capture a `gate()` in tool handlers and use
  `gate_ask`, `gate_take` and `gate_answer` to wait for a decision.
  The [approval demo](https://github.com/no-materials/hird/tree/v0.5.0/demo/approval)
  records both sides of a deployment review and replays them without
  calling the backend.

- **Wrap a tool handler in Hirð.** In `handle` and `install`,
  `wrap(inner, wrapper)` gives the wrapper a checked `next` function and
  the tool arguments. The same meter can wrap a mock or an Erlang extern.
  Dispatch records one outcome per program call and replay skips both
  functions.

- **State and time in tool handlers.** Capture a `counter()` or `clock()`
  in an installed or lexical handler. `tally` and `compare_and_set`
  operate on a shared signed 64-bit counter. `now` reads wall-clock
  milliseconds. `raise(e)` raises a domain error that dispatch records
  and replay rethrows. Replay skips the handler and its state changes.

- **Real tool implementations in Erlang.** Every tool had to be handled
  by a pure Hirð function, so no program could reach a real service: an
  `extern fn` named no foreign function and compiled to a stub that
  crashed. An extern now binds an Erlang function,
  `extern fn erl_read_file(args: { path: String }) → String ! {Exn<FileError>} = "files":"read"`,
  from a hand-written source the program declares,
  `extern module "files.erl"`, relative to the declaring file.
  `hird build` compiles that source with the program through the build
  cache. An extern can only be the handler of a `Tool<…>` arm, in
  `handle` or `install`, so every foreign call is recorded on the audit
  stream, and a replay serves it from the log without running the Erlang
  code. Its row may hold the one `Exn` its tool declares, which the
  Erlang side raises with `throw({hird_exn, Error})`. The new checks are
  C0064 (no or malformed binding), C0065 (a bad `extern module` path, or
  a binding to an undeclared module), C0066 (an extern called or used as
  a value), C0067 (an extern row other than one `Exn`), and C0068 (an
  `Exn` the tool does not declare). `demo/real_tool/` reads a file
  through one. The IR's extern gains `function` beside a `module` that is
  now always set, and a module lists its `extern_modules`.
- **A handler's value is checked against its tool's types.** A handler
  the checker cannot see, such as an extern or one installed from Erlang,
  could return any term, and a wrong one went on into the program, or
  failed while being recorded with an error naming neither the tool nor
  the handler. The dispatcher now crashes the caller with
  `{handler_result, Tool, Mismatch}`, or `{handler_error, Tool, Mismatch}`
  for a thrown error, before the value reaches Hirð code. A record
  missing a field, or an ADT given something no constructor builds,
  failed encoding with a bare `badkey` or `case_clause`; both are now
  `unencodable`, as the encoder's contract says.

- **List patterns.** A list could be built with a literal and arrive as
  a tool result, but no pattern could take it apart: `[` in a pattern
  was a parse error, so a tool returning a list handed the program a
  value it could not read. A pattern may now be `[]`, `[p1, …, pk]` (a
  list of exactly that length) or `[p1, …, pk, ..rest]`, where `rest`
  matches the list after the leading elements. List matches are checked
  for exhaustiveness and redundancy like any other, with missing cases
  written as lists (`[]`, `[_, _, .._]`), a refutable list `let` is
  C0057, and a misplaced `..rest` is P0008. Patterns lower to Erlang
  list patterns (`[X | Rest]`). The IR gains `IrListPat`.

- **List literals with a tail.** A list literal could only list fixed
  elements, so no function could return a list it computed: `map`,
  `filter` and the like could not be written. A literal may now end in
  `..tail` to put its elements in front of an existing list,
  `[x, ..rest]`, where `tail` has the literal's list type (C0001
  otherwise) and a misplaced tail is P0008. It lowers to Erlang's
  `[X | Rest]`; the IR's `IrList` gains an optional `tail`. A
  supervisor's `children` list must still be written out in full
  (C0046). The planner demo now carries its backlog as `List<Task>`
  instead of its own `Backlog` type, so its `ReadRepo` audit record holds
  a JSON array of tasks; a recording made before this change no longer
  replays against it.

- **String concatenation.** No operator or builtin joined two strings
  (`"hello, " + name` was C0001), so a program could not assemble a
  prompt, a log line or a path from parts. `a ++ b` now joins two
  `String`s; any other operand is C0001. It binds looser than `+` `-` and
  tighter than the comparisons, and is left-associative. A chain lowers
  to one Erlang binary construction (`<<A/binary, B/binary>>`).

### Fixed

- **A supervisor restart can no longer hide a replay divergence.** A
  restarted actor could consume the rest of the log and leave the run
  exiting 0. Replay now remembers the first mismatch and exits 1 even
  if the restarted actor catches up.

- **A tool may declare at most one error type.** The checker now rejects
  distinct `Exn<…>` entries in a tool's row (C0032). The audit log has
  only one `err` shape per tool, so a tool with several error types could
  fail at run time even when its handler raised a declared error.

- **An arm can no longer drop a built-in effect from the row.** A
  `handle` arm could name any effect head, and the block subtracted it
  from the body's row. Emitted code runs only `Tool<…>` arms, so an arm
  over `Install`, `Clock`, `Spawn`, `Send` or `Exn<E>` changed nothing at
  run time: the effect still happened, and a `main` declared pure could
  install, spawn, send, or raise an error that no one caught. An arm over
  a built-in head other than `Tool`, in `handle` or `install`, is now
  C0069. An arm over a user-declared effect still checks.

- **A replay no longer turns live when its cursor dies.** If the replay
  cursor died mid-run, killed or crashing, every later tool call of a
  `--replay` run went to its live handler: the replay started calling
  real tools and its audit stream gained live records, with nothing
  reported. Once the cursor is gone a call now fails, so nothing runs
  live, and the run halts at once with status 1, printing
  `hird: replay cursor exited: <reason>` to standard error.

- **A run no longer outlives its audit sink.** If the sink died mid-run,
  killed or failing to write, the program carried on without it: every
  later record was dropped without a trace, and the run could still exit
  0 with its audit stream incomplete. The run now halts at once with
  status 1, printing `hird: audit sink exited: <reason>` to standard
  error. A standing program halts the same way, without its ordered
  shutdown. The records the sink still held are lost with it, but the
  failed run says so.

- **Generic tools and imported types crashed the audit sink.** Codegen
  recorded a generic tool's type parameters, and any type the tool's own
  module did not declare (an imported ADT, or the predeclared `Option`
  and `Next`), as `dynamic`, which the runtime cannot encode. The sink
  died on the first such record, `main` kept running, and every later
  record was dropped, so the standard `llm_call<t>` shape and any
  multi-module program with typed tool arguments could not be audited or
  replayed. Each call site now passes the types it fixes to the
  dispatcher (`hird_tool_dispatch:call/5`), every module declaring a tool
  or an ADT publishes its types in its signature table, and startup
  registers them all; replay decodes a generic tool's record when its
  call is offered. What still has no wire shape is now a compile error: a
  use of a generic tool at a type not known at compile time, such as a
  signature's type variable, is C0062, and C0032 also rejects `Pid` and
  `ReplyTo`, covers a tool's error types, and applies at each generic
  use.

- **A row variable in a signature could hide effects.** In a fully
  annotated function, type variables were rigid but row variables were
  not, so a body could fill `! {r}` with `{Tool<X>}` while the published
  scheme still read `∀r. … ! {r}`. Callers and the effect graph then saw a
  pure function, and `effect-diff` could not see the effect. The same
  hole opened through a callback's row, a returned lambda's row, a
  mutually recursive partner, a callback row fixed to `{}` under a pure
  declaration, and two row variables merged into one. Each is now C0061.
  A named tail the body leaves empty (`! {Tool<X>, r}` over a body
  performing only `Tool<X>`) is rejected too, since rows check for
  equality.

- **A crashing `main` lost its audit records.** The boot module halted
  on a runtime error without flushing the audit sink, so a run that
  crashed after a burst of tool calls kept only the records the sink
  had already written: about 2,000 of 20,000 in one measurement, to a
  file or to stdout alike. A large burst failed a normal exit too: the
  final flush gave up after gen_server's default 5 s, so a run of
  300,000 calls exited 1 with a partial log. The sink is now flushed on
  the crash path as well, and the flush waits for the whole backlog, so
  every record logged before the VM halts is written. Exit then waits as
  long as the sink takes to drain.

- **The audit sink fell behind and its queue grew without bound.** One
  process encoded and wrote every record, a write per line: about 55,000
  records a second with 16-byte arguments and 330 at 64 KiB, against a
  single caller making 300,000 calls a second. Its mailbox held the
  difference, 90,000 records and 36 MiB after a 100,000-call burst and
  129 MiB after 2,000 calls at 64 KiB, and exit waited for all of it. Each caller now
  encodes its own record and the sink only appends finished lines, a
  batch per write (64 KiB, or 10 ms after the first line). A call that
  finds 8 MiB of lines waiting at the sink waits for it, so a burst slows
  the program instead of growing the queue. On the runtime bench (file
  sink, 16-byte arguments) one caller writes 2.4 times as many records a
  second as before, measured side by side, and 16 callers 1 to 1.8
  million a second instead of about 50,000, with node memory growth under
  20 MiB instead of 32 to 36. A record that cannot be encoded, which a
  checked program never produces, now crashes the calling process
  instead of the sink.

- **A standing program outlived its own supervision tree.** A
  supervisor that exhausted its restart budget exited, but its signal
  sat unread in the standing process's mailbox, so the node stayed up
  with no tree until it was killed. A process manager saw a live
  service and never restarted it. A supervisor going down while the
  program stands now ends the stand: the other trees are stopped in
  order, the audit sink is flushed, and the program exits 1 with
  `{supervisor_down, Sup, Reason}` on stderr.

- **A wide tuple match could hang `hird check` and the LSP.** Coverage
  checking built every missing case before showing six, so cost doubled
  with each column: an exhaustive match over 18 `Bool`s took a second
  and 360 MB, and a 6-wide decision table over a 10-constructor enum
  1.7 s and 525 MB. Both now check in under a millisecond with flat
  memory, and checking grows linearly with tuple width. A C0015 or C0057
  message now writes `_` for a column no remaining arm inspects, so
  `(True, True, True, True)` alone is missing `(False, _, _, _)`, not
  eight concrete rows "and 2 more", and past six missing cases it ends
  with "and more" instead of a count.

- **A type named after a built-in replaced it.** A module could declare
  `type List<a> = Cons(a, List<a>) | Nil`, and list literals then typed
  as that ADT while still compiling to Erlang lists, so a `match` on
  `Cons`/`Nil` checked clean and failed at runtime. The same held for
  `Int`, `Float`, `String`, `Pid`, `ReplyTo`, and `Clock`, through a
  `type`, a `type alias`, a `tool`, or an actor's message type. Each is
  now C0063.

- **Replay diverged on faithful recordings of concurrent actors.** The
  log orders calls by when they completed, across every process, and
  replay matched it as one sequence while serving each call instantly.
  When one actor started a slow call and another a fast one after it,
  the log held the fast call first, the replay offered the slow one
  first, and the run crashed with a `replay_divergence`. Replay now
  matches each process's calls against that process's records, in order,
  and lets processes interleave freely. Every recorded `caller` names its
  process after `@` — `main`, `Sup/child` for a supervised actor,
  `Spawner/Actor#N` for a spawned one — as in
  `"Worker.handle_msg/Go@WorkSup/slow"`, and a divergence names the
  process. The wire format is unchanged, but a log recorded before this
  change carries no process names and no longer replays: re-record it.
  The planner golden log is re-recorded. A process's calls still depend
  on the order its messages arrive in, which replay does not fix, so a
  process fed by independent senders can still diverge.

### Changed

- **Tool handlers have restricted effects.** In `handle` and `install`,
  C0051 requires a closed row containing only the tool's declared error,
  `Approval`, `Tally` and `Now`. C0070 keeps handler-only operations out
  of `main`, actors and child start arguments. C0071 rejects `Install` in actors.
  A nested tool call hidden by another `handle` now fails with
  `nested_dispatch` before either call writes an audit record.

- **An extern must be bound, and is never called directly.** An
  `extern fn` without `= "module":"function"` is C0064, and a call to one,
  or any use other than as a tool's handler, is C0066. Unbound externs
  compiled to a stub that always crashed, so no working program changes.
  A failed compile now reads "compiling the Erlang modules failed", since
  a program's own Erlang sources compile with it.
- **Builds reuse compiled modules.** Every `hird build` and `hird run`
  handed all of a program's Erlang to `erlc` (its own modules, the nine
  runtime modules, and the boot module), so an unchanged program paid
  for a full compile each time, and `hird run` booted two emulators.
  Compiled `.beam` files now go into a build cache shared by every build
  on the machine, keyed by each module's generated Erlang and the Erlang
  install that compiled it. A build compiles only the modules the cache
  lacks and copies the rest into the output directory, which still runs
  on plain `erl` without the CLI. A rebuild with no
  source change starts no emulator, the runtime compiles once per Erlang
  install, and `hird run` on a cache hit boots only the emulator that
  runs the program. Measured side by side on the README's hello
  program, `hird run` on a cache hit takes about 160 ms instead of
  840 ms, and a rebuild about 6 ms instead of 650 ms; a build that finds
  nothing cached costs what it did. The cache lives in
  `$HIRD_CACHE_DIR`, else `hird` under `$XDG_CACHE_HOME`,
  `%LOCALAPPDATA%`, or `~/.cache`, and deleting it is always safe.
  `--timings` reports `modules_compiled` and `modules_reused`.
- **`hird run` boots one emulator, even when it compiles.** A run with
  anything to compile booted an emulator for `erlc` and then another for
  the program, so every edit-and-run paid for two boots although only
  the edited module missed the build cache. A build driver in the
  runtime, `hird_build`, now compiles the missing modules inside the
  emulator that then runs the program, in parallel across schedulers,
  and stores them in the cache; `hird build` starts the same driver in
  an emulator of its own and halts. `erlc` is no longer run at all.
  Compiler warnings and errors still go to stderr, in module order,
  never into the program's stdout, and a module that fails to compile
  ends the run with status 1 before the program starts. Measured side
  by side (medians of 15 interleaved runs): an edit-and-run of the
  README's hello program takes 362 ms instead of 528 ms, and of the demo
  planner 379 ms instead of 543 ms; a run with nothing cached takes
  about 630 ms instead of 860 ms. A one-module `hird build` costs 10 to
  20 ms more than `erlc` did, the difference in how the two emulators
  are launched. `--timings` replaces the `erlc` phase with `reuse`
  (copying from the cache) and, for `hird build`, `compile`; under
  `hird run`, compiling counts toward `run`. Ctrl-C while a run is still
  compiling closes the stop channel as it does once the program runs:
  the program still starts, and a standing one stops as soon as it
  stands.
- **`hird demo` replays its three variants at once.** After recording
  the planner's run, the demo replayed the recording against each
  variant one after another, although the replays share nothing but the
  recording they read. They now run side by side, and the table still
  prints in the same order with the same text. Measured side by side
  (medians of 15 interleaved runs), the demo takes about 310 ms instead
  of 560 ms with the build cache warm, and 600 ms instead of 930 ms with
  it empty.
- **`hird build` no longer takes `--audit-file` or `--replay`.** Both
  were baked into the generated boot module, so each new path made a
  different program to compile. The boot module now reads them from
  init arguments at startup: `hird run` keeps both flags and passes
  them, and a build started on plain `erl` takes
  `-hird_audit_file <path>` and `-hird_replay <log>`.
- **Generated Erlang names its source by file name.** The banner and
  `%% file:line` comments carried the path the source was given by
  (`../../demo/counter_demo.hird`), so the same module built from
  another directory was different Erlang; they now carry the file name
  (`counter_demo.hird`), as the effect-graph text form does. Modules
  compile with `+deterministic`, so crash stack traces name a generated
  file without its directory.

## [0.4.0] — 2026-09-15

### Added

- **`hird effect-diff`, a gate on effect reach.** A new `hird-policy`
  crate diffs a committed effect graph against a freshly emitted one
  under the graph's identity contract and classifies every change: a row
  gaining an effect or opening, a protocol constructor added, removed, or
  reshaped, and a new actor or tool *widen*; a removal *narrows*; a
  signature change, a supervision change, and a pure addition are
  neutral. `hird effect-diff <baseline> <input>` re-emits the graph,
  prints the report as text or `--json`, and exits nonzero when reach
  widened, so a change cannot quietly grant a program more than its
  baseline allowed. `--exact` exits nonzero on any drift, so a narrowing
  cannot leave the baseline over-granting either. A baseline written
  under another `schema_version` is refused; fields added after schema 1
  default when absent.
- **The approved-baseline workflow, dogfooded.** `demo/effect-baselines/`
  holds one committed graph per demo program, `demo/effect-baselines.sh`
  checks or regenerates them, a CI job runs the check, and a test guards
  them locally, so a change that moves a graph must update its baseline
  in the same reviewable diff. `docs/effect-graph.md` states the JSON
  shape, the identity contract — which fields a diff compares, and which
  (every `line`, and source order) it ignores — and the copyable recipe.
- **Functions in the effect graph.** The graph gains a `functions`
  section: name, line, parameters, result, and the declared row, so a
  reviewer reads off the graph that a plain function is honestly
  `! {Tool<X>}` and nothing more. The text form prints one `fn` line per
  declaration. Additive under schema version 1.
- **`pub` tools, actors, and supervisors cross module boundaries.** A
  `pub tool` exports its marker — for `Tool<Name>` rows and `handle`
  arms — and its generated function; a `pub actor` exports the actor
  entry for `spawn` and child specs and its message type transparently,
  so another module names `Pid<Msg>` and builds messages; a `pub
  supervisor` exports the name for `supervise` and `child`. Each imports
  selectively by name, and a qualifier import reaches the tool function.
  Supervisor children carry their actor's message type, so `child()` on
  an imported supervisor types without importing the actor. The IR
  records an imported tool under the qualified spelling its calls carry,
  and codegen routes those calls through the tool dispatcher rather than
  emitting a remote call into a function the declaring module never
  emits.
- **`docs/context-packing.md`.** Real `get_context_for_symbol`
  transcripts for the demo `Planner` actor at 50 and 400 tokens, what
  each budget dropped and why, with a README pointer.
- **MCP resources and an authoring prompt.** `hird-mcp` advertises
  `resources` and `prompts` alongside `tools`. Three resources serve the
  documents an agent otherwise had to be handed out of band, embedded in
  the binary: `hird://docs/writing-hird-llm` (the agent-facing guide),
  `hird://docs/parser-diagnostics` (the `P…` code index), and
  `hird://phrasebook`. One prompt, `author_supervised_module(file,
  purpose)`, scripts the authoring loop: write a supervised actor module,
  then verify it with `check_file` and the introspection tools until the
  compiler confirms it.
- **`list_definitions` MCP tool.** `hird-mcp` gains a module outline:
  every name a file's top-level declarations bind, in source order, with
  kind, line, a one-line signature, doc, and the signature's approximate
  token cost, plus the file's imports (module, defining file, qualifier or
  selected members). A type lists its constructors, a tool its generated
  function, an actor its message type and constructors. Until now a
  module's names were discoverable only by failing a lookup and reading
  `error.data.available`, and `get_context_budget` names no symbols; the
  per-entry cost sizes a `get_context_for_symbol` budget that keeps the
  signature whole.
- **`check_file` MCP tool.** `hird-mcp` gains a ninth tool that checks a
  file's whole program and returns every diagnostic as a result, warnings
  included, with `ok` saying whether any is an error. Until now diagnostics
  only surfaced when another tool failed on the queried file, so a warning
  such as C0056 on a clean module was invisible and an agent had to probe
  tool by tool to find the first error. Each diagnostic names its `file`,
  so a sibling that fails to parse is reported under its own path.

### Fixed

- **`explain_effect_row` rejected names it listed as available.** A tool
  name (`ReadRepo`) was `not_found` although `lookup_definition` accepted
  it; it now explains the tool's generated function, `Tool<ReadRepo>`
  included, and reports that function as `name`. A defined name that is not
  a function (a type, an alias, an actor) is `not_a_function` rather than
  `not_found`.
- **`get_context_for_symbol` declared `budget` required.** The tool's
  input schema listed every property as required, so a strict MCP client
  could not omit `budget` although the server defaults it to 400. The
  property now carries `"default": 400` and is optional; an input property
  is required exactly when it declares no default.
- **Type aliases were half-visible to the MCP tools.** `lookup_definition`
  on an alias answered kind `type alias` with no type, while
  `get_context_for_symbol` and `render_ir_fragment` on the same name said
  `not_found` and listed it under the available names. The checker now
  records each module's aliases as the types they expand to
  (`CheckedFile::aliases`, a parametric alias quantified), so
  `lookup_definition` reports the expansion, `get_context_for_symbol`
  summarizes the alias as its signature and doc, `get_context_budget`
  counts aliases under `types`, and `render_ir_fragment` fails with `no_ir`
  and the expansion in `error.data.expansion` — aliases are erased before
  lowering, so there is no IR to render. The descriptor's kind list names
  `type alias`.

### Changed

- **`emit-effect-graph --json` is keyed by module.** The flag emitted a
  single module's graph; it now emits one document for a file and a
  directory alike — `schema_version` plus `modules`, the program's module
  graphs keyed by module name and sorted by it, each still carrying its
  own `schema_version` and `module` so one graph stays self-describing
  when consumed alone. A consumer of the 0.3 shape now reads through
  `modules`. The text form locates declarations by the module's own file
  name (`agent_fleet.hird:12`), never a checkout path, so it is stable
  across machines.
- **MCP actor tools follow imports.** `explain_actor_protocol` and
  `emit_actor_effect_graph` take `actor_name` as the file would write it:
  local, selectively imported, `Qualifier.name` through a `use`, or
  `Module.name` for any module in the program. Actor reach is now built
  program-wide, resolving each row's type names through the naming
  module's own scope so same-named declarations in two modules stay
  distinct, and every emitted node carries a module tag.
- **MCP diagnostics carry codes, hints, and positions.** Parse diagnostics
  in `error.data.diagnostics` now include their `P…` code and `help` hint
  (they carried message and line only); parse and check diagnostics alike
  gain a 1-based character `column` and an exclusive `end_line`/
  `end_column`, and check diagnostics list their same-file `related`
  locations. `check_file` returns the same shape.
- **MCP tool descriptors disclose more.** Every `hird-mcp` tool now carries
  MCP annotations (`readOnlyHint`, `idempotentHint`, no destructive or
  open-world behaviour), a `title`, and an `outputSchema` matching its
  `structuredContent`. Descriptions state the result fields, the error codes
  a call can fail with, and which sibling tool to prefer for related
  questions; parameter descriptions spell out path resolution, character
  columns, actor-name scope, and how `budget` drops sections.

## [0.3.0] — 2026-09-03

### Added

- **Record update.** A record literal may end in `..base`:
  `{ beats: st.beats + 1, ..st }` takes the listed fields from the literal
  and every other field from `st`, and has `st`'s type, so an update can
  neither add (C0010) nor remove fields. `{ ..base }` alone is an error
  (C0060), not a copy; the base is written once, last (P0008). Lowers to
  an Erlang map update. The demos' actor states are now record aliases
  read by field and rebuilt with `..st`.
- **Type aliases.** `type alias Name<params> = T` names a type expression
  — a record, a tuple, a function type — and every use expands to it, so
  an alias has no identity: it is transparent to unification, the wire
  check, the audit format, the IR, and codegen. A tool's argument record
  and the handlers that implement it now name the shape once (the demos
  do: `LogArgs` and friends). A recursive alias is C0059 and `opaque` on
  an alias is P0007; `pub type alias` exports it and an importer sees the
  expansion.
- **Sequencing with `;`.** `a; b` runs `a` for its effects and evaluates
  to `b`; it is sugar for `let _ = a in b`, except that `a` must be `()`
  (C0058 otherwise), so a result is never dropped by accident. Right-
  associative and looser than every operator; bodies remain single
  expressions. The demos and guides use it for effect sequencing.
- **`Option` is predeclared.** `Option<a> = Some(a) | None` is seeded like
  `Next`, so `Some(1)` and a `match` over `Some`/`None` need no declaration;
  a user `type Option<a> = …` still shadows it. `List` stays a bare type
  name until list literals and patterns exist.
- **Irrefutable patterns in `let`.** The binder is a pattern:
  `let Config(clock, period) = config in …`, `let (a, b) = pair in …`, and
  `let _ = e in …` all work, replacing the one-arm `match` idiom; a `_`
  binder emits `_ = Expr` in Erlang, so sequencing an effect no longer
  needs an invented name. A plain
  name still generalises; a destructuring pattern binds monomorphically and
  must cover every value of the bound type — a refutable one (`Some(x)`, a
  literal) is a compile error (C0057). Lowers to a one-arm match, so the IR
  and codegen are unchanged.

### Changed

- **Actor handlers and `init` no longer carry return types.** A handler's
  outcome is always `Next<State>` and `init` always returns the state, both
  fixed by the actor's `state:` field, so the grammar drops the slot:
  `handle Tick, st ! {…} = …` and `init: fn(c: Cfg) ! {…} = …`. Writing a
  `→ …` there is now a parse error (P0006) with a removal hint. The IR
  pretty-printer prints the new form; demos, fixtures, and docs follow.
- **Built-in effect heads need no declaration.** `Tool`, `Send`, `Await`,
  `Spawn`, `Schedule`, and `Exn` are pre-declared like `Install`,
  `Supervise`, `Stand`, and `Clock`, so a module no longer opens with
  `effect Tool<t>` before its rows may name a tool call or a message send.
  A declaration of a built-in head is accepted with a warning (C0056) and
  otherwise ignored; user heads (`effect Audit<t>`) are declared as before.
  The IR pretty-printer no longer synthesises declarations for built-in
  heads. The demos, fixtures, and docs drop the redundant lines.

## [0.2.0] — 2026-09-01

### Added

- **Time as a capability.** `Clock` is a built-in opaque type; `clock()`
  acquires the runtime clock with the checker-known bare effect `Clock`,
  and `schedule(clock, pid, msg, delay_ms)` delivers a message to a typed
  reference after a delay (an `Int` of milliseconds) with the effect
  `Schedule<Msg>` — a head of its own, so the row tells a self-driving
  actor from one that merely sends. `self()` is the enclosing actor's own
  `Pid<Msg>` (C0055 outside actor bodies), so an actor can schedule its
  own next tick. A supervisor child's `start_args` may acquire the clock
  — the one effect it is allowed — and the supervisor's derived row
  records it. Scheduled messages cannot be cancelled. `clock` is
  contextual (only `clock()` is the form); `schedule` and `self` are
  reserved. Lowers through the new `hird_clock` runtime module.
  `demo/heartbeat.hird` is a standing actor that beats once a second.
- **Request timeouts.** `request(pid, Ctor, timeout_ms)` overrides the
  5000 ms default with an `Int` of milliseconds; the row is unchanged, a
  timeout still exits the caller.
- **Standing programs.** The `stand()` keyword form keeps a program up
  after `main`'s setup: it blocks until the program is asked to stop, then
  shuts down every supervisor the caller started (OTP parent shutdown,
  reverse start order) and returns, so the audit stream is synced before
  the halt. It carries the checker-known bare effect `Stand`. Two stop
  triggers exist: SIGTERM, where the platform has it, and end of file on
  the emulator's stdin when the launcher owns that pipe — which `hird run`
  does on every platform, closing it on Ctrl-C or termination, so a
  standing program ends cleanly from the terminal on Windows as well as
  Unix. Without `stand()` a program halts when `main` returns, as before.
- **Actor stop path.** A message handler returns the built-in
  `Next<State>` sum — seeded as if `type Next<a> = Continue(a) | Stop`
  were declared — instead of a bare state, so an actor can stop itself
  deliberately. `Stop` exits with reason `normal`: a `transient` child
  stays stopped, a `permanent` one is restarted, by stock OTP semantics.
  `init` still returns the bare state. Every handler body changes:
  wrap a continuing state in `Continue(…)`.
- **Group restart strategies.** `one_for_all` and `rest_for_one` now
  lower to their OTP supervisor strategies instead of warning as
  unimplemented (C0050 is retired): a crash restarts the whole group, or
  the crashed child and every child after it, under the declared
  `intensity`/`period` budget.
- **The standing-fleet demo.** `demo/agent_fleet/` is the flagship
  standing program: three supervised actors with typed protocols —
  a clock-driven planner, an executor, an auditor — under one
  `rest_for_one` tree, with a deliberate crash whose restart is visible
  on the audit stream. Its source spans two modules joined by `use`,
  compiled as one program by `hird build <dir>`.

### Fixed

- **Unqualified imported functions miscompiled to the importing
  module.** A selective import (`use Lib.{f}`) used bare compiled to a
  call on the importing module and crashed at runtime with
  `function not exported`; such uses now resolve to the defining module,
  in call and value position alike, with local shadows respected.
  Qualified calls (`Lib.f(…)`) were always correct.
- **erlc unused-variable warnings on emitted code.** Effect-only
  bindings (`let logged = log(…) in …`) emitted binders erlc flagged as
  unused — dozens of stderr lines drowning the audit stream on `hird
  run`. Unreferenced binders now emit `_`-prefixed, and the erlc
  validation suite rejects the warning class.

### Changed

- **MCP callees resolve to their defining module.**
  `get_context_for_symbol` reports an imported callee as `Lib.f` whether
  the body writes it qualified or bare.

## [0.1.1] — 2026-08-27

### Added

- **Audit-log record and replay.** `hird build` and `hird run` gain
  `--audit-file <path>` to route the audit stream to an append-only file
  (stdout stays the default) and `--replay <log.jsonl>` to run a program
  against a recorded log: the runtime's replay cursor answers every tool
  call from the log, matches strict-sequentially, crashes with a
  structured `replay_divergence` naming the position and mismatch, and
  requires the log fully consumed by the end of the run.
- **Erlang-side log decoding.** The runtime decodes audit logs as a strict
  mirror of the Rust reference decoder; the conformance goldens round-trip
  byte-exactly through decode and re-encode.
- **Err-tagged audit records.** A handler that throws a domain failure is
  recorded with an `err` result and rethrown unchanged; any other
  exception class is a crash, propagated untouched and unrecorded.
- **Replay as a regression golden.** `demo/agent_planner.golden.jsonl` is
  one recorded run of the planner demo; the demo test suite replays it
  and asserts a drifted variant diverges at a named position.
- **`hird demo`.** Writes the embedded planner and two edited variants,
  records one run of the control arm, replays that recording against all
  three, and reports where each arm parts from it.
- **Tree-sitter grammar** with highlights, indents and folds queries,
  exposed as a flake package alongside `hird-lsp`, plus documentation of
  the non-nix route to it.
- **Docs.** `docs/audit-evidence.md` states what the audit stream
  guarantees, what it deliberately does not, and when the wire format may
  change; `CONTRIBUTING.md` describes the dev shell, what CI enforces, and
  how outside contributions reach the in-repo tracker.
- **CI** now installs OTP and runs the Erlang runtime suites and every
  BEAM-dependent test, with `HIRD_REQUIRE_BEAM` turning their self-skip
  into a failure.

### Changed

- **Cross-module analysis in the LSP and MCP servers.** Both servers used
  to compile each file as a single-module program, so `use` imports never
  resolved. They now compile the queried or open file's directory as one
  program, naming modules from file stems as the CLI does.
  - `hird-lsp`: diagnostics no longer flag resolvable imports; hover and
    go-to-definition resolve names imported selectively or as
    `Qualifier.member`, with locations in the defining file whether or not
    it is open; open buffers stand in for their files on disk; a save
    republishes every open document of the directory.
  - `hird-mcp`: the cache is one entry per directory, invalidated when any
    member's text changes. `lookup_definition`, `infer_type`,
    `render_ir_fragment`, `explain_effect_row` and `get_context_for_symbol`
    resolve symbol arguments as the file's source would and name the
    defining `file` in their responses; callers in
    `get_context_for_symbol` are found program-wide. A sibling that fails
    to parse is left out of the program (and listed under
    `siblings_with_parse_errors` when the importer then fails); one with
    type errors stays checked but has no IR.
- Package versions derive from one manifest each: crates inherit the
  workspace version, and the flake reads the numbers it stamps from
  `Cargo.toml` and `tree-sitter.json`.
- Issue tracking moved from `.tickets/` to Beads (`bd`), preserving ids.

### Fixed

- `hird-mcp` returned no `doc` for `pub` declarations: the leading comment
  sits inside the visibility node, which doc extraction never entered.

## [0.1.0] — 2026-07-30

The v0.1 milestone: a typed language for agent systems on BEAM with
effect-row tracking, auditable tool effects, typed actors, and OTP
supervision, plus LSP and MCP servers over the same compiler pipeline.

[0.5.0]: https://github.com/no-materials/hird/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/no-materials/hird/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/no-materials/hird/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/no-materials/hird/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/no-materials/hird/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/no-materials/hird/releases/tag/v0.1.0
