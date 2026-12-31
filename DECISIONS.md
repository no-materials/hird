# Architecture Decision Records

Decisions are immutable once accepted. To change a decision, add a new
entry that supersedes it.

---

## ADR-001: Rust compiler, not self-hosted

**Date**: 2026-05-22
**Status**: Accepted

### Context

Hirð needs a compiler. The three viable host languages are Rust, Erlang/Elixir
(compile on BEAM itself), or Hirð itself (self-hosting). Gleam has demonstrated
that a Rust-hosted compiler targeting BEAM is a proven, productive architecture.

### Decision

The Hirð compiler is written in Rust. Self-hosting is a long-term aspiration,
not a near-term milestone.

### Consequences

- A Rust-proficient engineer can be productive on the full stack from day one.
- The Rust ecosystem provides high-quality parsing, diagnostics, and testing
  crates (`chumsky`, `rowan`, `miette`, `insta`).
- The compiler binary is a single native executable — no BEAM required to
  compile (only to run compiled programs).
- No circular dependency between the language and its compiler.

---

## ADR-002: Staged backend — Erlang source first

**Date**: 2026-05-22
**Status**: Accepted

### Context

BEAM languages can target Erlang source, Erlang abstract forms
(`compile:forms/2`), Core Erlang (`cerl` module), or BEAM bytecode directly.
Each level trades debuggability for codegen power.

### Decision

- **v0.1**: emit Erlang source (`.erl` files). Maximum debuggability. Generated
  code is human-inspectable and works with stock `erlc`.
- **v0.2**: emit Erlang abstract forms via `compile:forms/2`. Better for
  incremental compilation and source-span preservation.
- **v0.3+**: may target Core Erlang if the value is clear. The `cerl` API is
  internal and unstable between OTP releases — don't depend on it prematurely.
- **Never**: emit BEAM bytecode directly. The Erlang compiler does that better.

### Consequences

- v0.1 has the fastest path to a working end-to-end demo.
- Generated Erlang is inspectable for debugging.
- Each backend upgrade is an internal change — the language surface is unchanged.
- Core Erlang dependency (if ever adopted) carries maintenance cost per OTP release.

---

## ADR-003: OTP supervision, not a custom runtime

**Date**: 2026-05-22
**Status**: Accepted

### Context

Hirð actors run on BEAM. Supervision could be implemented as a custom runtime
layer or by targeting OTP's existing supervisor behaviors.

### Decision

Use OTP supervision directly. Actors compile to `gen_server` behaviors.
Supervisors compile to `supervisor` behaviors. The Hirð runtime support library
is a thin Erlang wrapper, not a replacement for OTP.

### Consequences

- Hirð programs interoperate with existing OTP applications.
- Battle-tested supervision semantics — decades of production use.
- Constrained by OTP's supervision model (restart strategies, child specs).
- No novel supervision features beyond what OTP provides (v0.1).

---

## ADR-004: DI-style effect handlers in v0.1

**Date**: 2026-05-22
**Status**: Accepted (v0.1 handler-checking scope and lowering strategy refined
by ADR-013)

### Context

Algebraic effect handlers in the Koka/OCaml 5 tradition require CPS
transformation or delimited control — non-trivial compiler infrastructure with
real performance implications. BEAM does not have native support for delimited
continuations.

### Decision

v0.1 effect handlers are dependency-injection-style: a `handle` block provides
function implementations for declared effects, and the compiler routes calls
through them. No resumable continuations, no CPS transformation.

Koka-style handlers are deferred to v0.2+ and may not be needed if DI-style
proves sufficient for the agent-system use case.

### Consequences

- Simpler compiler: no CPS pass, no continuation capture.
- Handlers can mock, dry-run, redirect, and audit — sufficient for v0.1 use cases.
- Handlers cannot resume computations or interleave effects.
- Surface syntax for `handle` blocks must be conservative enough to lower to
  ordinary Erlang function dispatch.

---

## ADR-005: Per-process effect semantics

**Date**: 2026-05-22
**Status**: Accepted

### Context

Effect rows could be transitive (a function's effects include what its callees'
message recipients do) or local (a function's effects describe what the current
process does directly).

### Decision

Effects are per-process and local. A function's effect row describes what the
current process does. Sending a message has a `Send<Msg>` effect. The receiving
actor has its own independent effect summary. The sender's effect row does NOT
transitively include the receiver's effects.

Transitive effect closure is a tooling query (MCP server, effect-graph
analysis), not a type-system feature.

### Consequences

- Type system stays tractable on a runtime where recipients can outlive senders,
  be restarted by supervisors, run on different nodes, and process messages
  asynchronously.
- Effect rows are useful locally (the function's own side effects are visible).
- Whole-system effect analysis requires tooling, not just type checking.

---

## ADR-006: Opaque-capability discipline for stateful resources

**Date**: 2026-05-22
**Status**: Accepted

### Context

BEAM has shared-state escape hatches (ETS, process dictionary,
`persistent_term`). Treating these as ambient effects (`{Mut}`, `{Global}`)
makes too much code "side-effecting" in a way too coarse to be meaningful.

### Decision

Stateful resources are opaque capabilities, not ambient effects. Each resource
has a typed handle with associated permissions, and operations are typed against
the specific capability:

```
type Table<K, V, Perm>
effect EtsRead<Table<K, V>>
fn lookup(t: Table<K, V, Read>, key: K) -> Option<V> ! {EtsRead<t>}
```

The capability must be passed in. The effect references the specific instance.
The same pattern applies to: `Db<Schema>`, `Http<Client>`, `Tool<Name>`,
`Clock`, `Random`, `Log`.

### Consequences

- No ambient `now()`, `random()`, or `log()` — every source of non-determinism
  requires a capability the caller provides.
- Audit graphs show exactly which resources a function touches.
- More function parameters (capabilities must be threaded).
- Standard library design is constrained by this discipline.

---

## ADR-007: Unicode canonicalization at the lexer

**Date**: 2026-05-22
**Status**: Accepted

### Context

A sibling project normalizes ASCII operator sequences to Unicode canonical forms at
save time. This produces one form per operator across the codebase, eliminating
ambiguity for both human and LLM readers.

### Decision

The Hirð lexer normalizes at lex time: `->` normalizes to `→`, `=>` to `⇒`,
`\` to `λ`. Both forms produce identical token streams. The canonical form is
the Unicode version. This is a save-time normalization inherited from
that project.

### Consequences

- One canonical form per operator — unambiguous in generated and analyzed code.
- LLMs see consistent syntax regardless of how the code was authored.
- Developers must configure their editors for Unicode input or rely on
  auto-formatting.
- The lexer must handle both forms transparently.

---

## ADR-008: MSRV tracks recent stable, edition 2024

**Date**: 2026-05-22 (amended 2026-07-30)
**Status**: Accepted

### Context

The workspace was scaffolded with Rust edition 2024 and MSRV 1.92. Pre-1.0,
nothing is published and no downstream user depends on an old toolchain, so
the MSRV has since been bumped alongside the pinned stable toolchain (1.97
as of the amendment).

### Decision

The MSRV is whatever the workspace `Cargo.toml` `rust-version` says; treat
bumps as routine. A bump updates `Cargo.toml`, `rust-toolchain.toml`, CI's
`RUST_MIN_VER`/`RUST_STABLE_VER`, README.md, and AGENTS.md in lockstep.

### Consequences

- Access to edition 2024 features (e.g., `use<>` in return-position `impl Trait`).
- Contributors need a recent stable toolchain; `rust-toolchain.toml` pins the
  exact version so toolchain drift is not a contributor-facing problem.
- A real (conservative) MSRV policy is deferred until crates are published.

---

## ADR-009: Expression bodies are bare; no block expressions in v0.1

**Date**: 2026-05-31
**Status**: Accepted

### Context

Many constructs have a body: `fn`, `let … in`, `if … then … else`,
`match` arms, and `handle … in`. The surface syntax could brace-delimit
those bodies (a block form) or treat each as a single bare expression.

Brace-delimited bodies in expression position collide with record
literals (`{ name: expr }`), forcing lookahead to tell a block from a
record. That cost only buys something if the language has block
expressions (statement sequences), which v0.1 does not.

### Decision

v0.1 is expression-oriented. Every expression body is a single bare
expression introduced by the construct's own keyword or symbol:
`fn … = e`, `let … in e`, `if … then e else e`, `match … → e`, and
`handle … in e`. There are no block expressions.

Braces `{ }` are reserved for non-expression positions: effect rows
(`! { … }`), record literals and record types, and the member lists of
`handle` and of declaration forms (`actor`, `supervisor`). They never
wrap an expression body, so a `{` where an expression is expected is
unambiguously a record literal. Sequencing within a body uses nested
`let … in`, not statement blocks.

### Consequences

- One uniform rule for bodies; no per-construct bracing exceptions.
- No block-vs-record lookahead is needed in the parser.
- The actor/supervisor handler-body grammar (not yet implemented) follows
  the same bare-body rule.
- If block expressions are ever wanted, they are introduced uniformly
  across all body positions in a single change that supersedes this ADR.
- `a; b` is sequencing sugar for `let _ = a in b` (with `a` required to be
  `()`), not a block: a body remains one expression tree.

---

## ADR-010: Module and visibility system

**Date**: 2026-06-18
**Status**: Accepted

### Context

Hirð needs a module system: a unit of namespacing, a visibility boundary, and
the mechanism behind the opaque-capability discipline (ADR-006). The design
space spans first-class modules and functors (ML), path-based modules with
`use` imports (Rust, Gleam), and header/implementation splits (C). A sibling
project already commits to the same `use`/export conventions, and parity
keeps the two languages legible to the same readers and tools.

### Decision

The module system is path-based and intentionally small. No first-class
modules, no functors, no module-level abstraction beyond opaque types.

- **One module per file.** A module's name is derived from its file path and is
  authoritative; a file's `module` declaration, if present, must match it.
- **Imports** take three forms, with `.` as the separator:
  `use Mod` (binds the trailing segment as a qualifier),
  `use Mod as M` (binds `M` as the qualifier), and
  `use Mod.{a, b}` (binds `a` and `b` unqualified). Whole-module and aliased
  imports are for qualified access; only selective imports bind names
  unqualified.
- **Qualified access** is `Mod.member`. It is disambiguated from record field
  access (`point.x`) by the receiver: a bare `PascalCase` name that resolves in
  the module namespace is a qualifier; otherwise it is field access on a value.
  The naming convention (ADR naming rules) guarantees the two never overlap.
- **Three type-visibility levels:** `type T` is private (module-only),
  `pub type T` is transparent (name and constructors exported), and
  `pub opaque type T` exports the name but keeps constructors module-private.
  Functions export with `pub fn`. Unprefixed declarations are private.
- **Separate namespaces for types and values**, so `type Email = Email(String)`
  (a type and a like-named constructor) is legal. Duplicate detection runs per
  namespace.
- **Circular imports are detected and rejected** by condensing the import graph
  into strongly connected components.

Opaque types are the mechanism behind capability types (ADR-006): a
capability's constructor is private to its declaring module, so no other code
can mint or forge one. Construction and destructuring of an opaque type outside
its module are compile errors.

Standard-library resolution is deferred: for v0.1, imports resolve only to
modules supplied to the checker, behind a seam that a library search path can
later fill.

### Consequences

- The module system is easy to teach and to read: three import forms, one
  visibility keyword plus an `opaque` modifier, file-based module identity.
- Opaque capabilities (ADR-006) need no separate mechanism; they are ordinary
  opaque types.
- No qualified type paths (`Mod.Type`) in v0.1 — another module's type is named
  by importing it selectively. The casing convention makes the qualified-name
  vs field-access split unambiguous without lookahead.
- Whole-program checking must order modules by dependency and reject cycles,
  rather than checking files independently.

---

## ADR-011: Effect-row representation and crate boundaries

**Date**: 2026-06-24
**Status**: Accepted (§1 crate-placement clause superseded in part by ADR-012
and the remainder by ADR-014, which removes `hird-effects`; the representation,
row union-find, and set-semantics decisions stand)

### Context

Phase 5 adds effect rows to the type system. Function types must carry an
effect row, and the substitution table must allocate and solve row variables
for row polymorphism. The Phase-5 tickets nominally place `EffectRow` and
`Effect` in `hird-effects`, but `hird-effects` depends on `hird-types`, while
`TyFn` (in `hird-types`) must embed an effect row and `Subst` (in `hird-types`)
must manage row variables — a dependency cycle. Row unification is also mutually
recursive with type unification, because parametric effects carry types. Two
further questions follow: how row variables live in the union-find, and how an
effect row is represented so that unification stays sound.

### Decision

1. **The representation lives in `hird-types`.** `Effect`, `EffectRow`, row
   variables, and row unification are defined in `hird-types` alongside `Type`,
   `Subst`, and `unify`; `TyFn` carries an `EffectRow`. `hird-effects` is the
   home for *effect inference* and *handler lowering*, built on top of
   `hird-types` — not for the data types. `hird-ir` uses the `hird-types`
   representation in place of its placeholder.

2. **Row variables use a separate union-find within `Subst`.** Row variables
   are a distinct kind from type variables: they are allocated from a separate
   row-slot table, indexed by a distinct `RowVar` newtype, and share the single
   binding-`level` counter with type variables. Cross-kind binding (solving a
   type variable to a row, or vice versa) is unrepresentable — the kind
   separation is enforced by the Rust type system, not by runtime assertions.
   Generalisation and instantiation quantify and refresh row variables as well
   as type variables; quantified variables record their kind.

   *Rejected*: a single union-find over a `Type`-or-`Row` term with kind-tagged
   slots. It is more compact and avoids duplicated union-find code, but trades
   compile-time kind safety for runtime assertions and perturbs the tested
   type-slot core. The duplicated machinery is small and bounded, and the shared
   level counter means there is no dual-counter coherence cost.

3. **An effect row is an idempotent set with an optional tail, keyed by effect
   head.** `EffectRow` is a single struct: a collection of effects keyed by
   effect-constructor name (`BTreeMap<Name, Vec<Effect>>`, so several effects
   may share one head — `Tool<ReadRepo>` and `Tool<CreateTicket>` coexist) plus
   an `Option<RowVar>` tail. The empty/closed/open distinction is encoded by the
   tail (`None` closed, `Some` open, empty map + `None` the empty row), not by
   separate variants. Rows are idempotent sets (`{Log, Log} = {Log}`).

   The outer key is the effect-constructor name, which is stable under
   substitution, so ordering never depends on unsolved type-variable identities
   (a structural `Ord` over effects would corrupt as variables solve). Row
   unification matches effects by head and unifies the type arguments of
   same-head effects through the ordinary type `unify`; the open/open case
   splits the residual into a fresh tail row variable. Effect equality and
   de-duplication compare *resolved* arguments, never raw variable ids.

4. **Set semantics are a v0.1 commitment.** Idempotent set semantics match
   ADR-004 (DI-style handlers; Koka-style resumable handlers deferred to v0.2+).
   Scoped or duplicated labels and effect ordering — which Koka-style handlers
   may require — are out of scope; if ever adopted they supersede this decision
   with a multiset/ordered representation.

### Consequences

- The foundational type crate owns the effect-row representation; effects build
  on types with no dependency cycle.
- Kind confusion between type and row variables is a compile error.
- Binding soundness obligation: level-lowering and the occurs-check must cross
  from type-space into row-space — through every `TyFn` row and through the type
  arguments of parametric effects — or generalisation over-quantifies a row
  variable and an effect can escape its handler.
- Row unification must be shown to terminate (a decreasing measure on the
  residual rows, plus an occurs-check on row tails), not merely be "idempotent".
- Effect-graph tooling gets a head-keyed index for free.

---

## ADR-012: Effect-inference placement and capability-effect representation

**Date**: 2026-06-29
**Status**: Accepted (supersedes the crate-placement clause of ADR-011 §1;
refines the capability-effect linkage of ADR-006; its `hird-effects` placement
superseded by ADR-014)

### Context

Phase 5's effect-inference work — infer effect rows for function bodies, check
them against declared annotations, and link effects to capabilities — surfaced
two questions that earlier decisions had over-committed or left open.

First, ADR-011 §1 placed effect *inference* in `hird-effects`. But the
inference machinery — the substitution table (with its row variables), the type
environment, the constructor/effect registry, instantiation and row resolution,
expression inference, and the per-node type side-table — is all private to
`hird-check`, and effect inference is inseparable from type inference: an
application's effects are read off the callee's *resolved* function-type row.
Honouring the original placement would force `hird-effects` to depend on
`hird-check` and either re-walk a fully typed tree or expose almost all of the
checker's internals.

Second, ADR-006 and the Phase-5 task call for capability effects that reference
"the specific capability value" (`EtsRead<t>` for a parameter `t`), so an audit
graph can show exactly which resources a function touches. But the effect
representation carries *types*, not values, and the type representation has no
value or singleton form: two parameters of the same type are structurally
identical. Distinguishing them inside the type layer would need per-binding
singleton identities — which fight generalisation, because a non-generalisable
identity that still flows through instantiation and row-argument unification is
either unsound under polymorphism (two call sites collapse to one resource node)
or is a value-substitution dimension in disguise — or it would need to extend
the row with a value dimension, perturbing the just-stabilised idempotent-set
row unification of ADR-011. A static type system cannot, even in principle, name
the runtime value a capability binds to; the most it can know statically is the
binding site.

### Decision

1. **Effect inference lives in `hird-check`, interleaved with type inference.**
   An effect accumulator is threaded through the body walk: an application unions
   its callee's resolved effect row into the enclosing function's row;
   `let`, sequencing, and `match` union their parts; a lambda's body effects
   attach to the lambda's *function-type* row, not the enclosing row (the
   accumulator resets at each lambda boundary). `hird-effects` remains the home
   for handler lowering and any later pure effect-algebra helpers; it does not
   host body inference. This supersedes only the crate-placement clause of
   ADR-011 §1; the representation, row union-find, and set-semantics decisions of
   ADR-011 stand.

2. **Capability effects are represented at the type level; binding-site identity
   is carried as provenance, outside the type system.** `EtsRead<t>` elaborates
   with the capability parameter's *type* as the effect argument
   (`EtsRead<Table<UserId, User, Read>>`); call sites instantiate it through
   ordinary type unification, with no new machinery. Which capability *binding*
   introduced an effect, and the source span of the introducing call, are
   recorded in a provenance side-table during inference, separate from the
   effect row. The type system proves *what kind* of resource is touched; the
   provenance map records *from where*. Audit-graph tooling renders resource
   edges from provenance, not from row identity.

   Effects of the same head and same resolved type arguments are one element of
   the idempotent-set row (ADR-011), so two capabilities of the *same* type are
   not distinguished *within the row*. This is faithful for v0.1: the planner's
   capabilities are distinctly typed, so no same-typed collision arises. True
   per-value distinctness — singleton capability identities, or value-indexed
   effect arguments — is deferred to v0.2+. It is additive: it only refines an
   effect argument from the capability's type to a finer per-binding identity,
   forcing no row-representation change.

   This refines ADR-006's "the effect references the specific instance": for
   v0.1 the static guarantee is the capability's *type* plus binding-site
   provenance, not runtime-value identity (which is dynamic and not statically
   knowable).

### Consequences

- Effect inference reuses the checker's substitution, environment, and the row
  generalisation/occurs-check/level-lowering already established; no cross-crate
  exposure of checker internals, and no second tree walk.
- `hird-effects` is thinner than ADR-011 envisioned — handler lowering and
  helpers only. Acceptable: the row representation and unification it would have
  shared already live in `hird-types`.
- The provenance side-table is shared infrastructure: one map drives both the
  annotation-mismatch diagnostic (offending effect, span at the introducing
  call) and capability-to-resource linkage. Capability linkage is therefore not
  extra scope — the diagnostic needs the map regardless.
- The audit graph is precise on resource *kind* and on *binding site*, but
  conflates two same-typed capabilities bound to different runtime values. A
  documented limitation; no v0.1 demo exercises it.
- The upgrade path to value-precise effects stays open and additive; the type
  layer is never contaminated with value identity, so adopting singletons later
  supersedes only this clause.

---

## ADR-013: v0.1 effect-handler checking scope and lowering

**Date**: 2026-06-30
**Status**: Accepted (refines ADR-004; `hird-effects` lowering placement
superseded by ADR-014)

### Context

ADR-004 commits v0.1 to DI-style `handle` blocks. Implementing them surfaces two
questions, each gated by machinery that does not exist yet.

First, a handle arm `Effect → impl` would ideally be type-checked by matching
`impl` against the effect's operation signature — `Tool<ReadRepo> → mock_read`
should verify `mock_read` accepts `{ path: Path }` and returns `RepoState`. But
v0.1 effects are bare labels: an `effect` declaration records only a name and a
type-parameter arity. The operation signature a handler would be checked against
is introduced by `tool` declarations (Phase 6), which depend on this phase. So
there is nothing to check a handler signature against yet.

Second, a handler must eventually reroute effectful calls in generated Erlang —
by threading handler implementations as parameters, or by process-dictionary
lookup. But there is no Erlang backend yet: `hird-codegen` is a stub and ADR-002
stages source emission as later work, so no lowering strategy can be exercised
end to end.

### Decision

1. **v0.1 handler checking is structural, not signature-directed.** A handle arm
   type-checks iff its head names a declared effect applied at the correct arity
   and its handler expression has a function type. Validating handler argument
   and result types against the effect's operation signature is deferred until
   `tool` declarations introduce those signatures. Unknown effect, wrong effect
   arity, and a non-function handler are the handler-shape errors v0.1 reports.

2. **v0.1 handlers lower to IR only; the chosen Erlang strategy is parameter
   threading.** A handle block lowers to a dedicated IR node carrying the handler
   bindings and the handled body; no Erlang is emitted in this phase. When the
   backend is built, a handler lowers by threading its implementation as an
   explicit parameter through the handled scope, and an effectful call resolves
   to the threaded handler.

   *Rejected*: storing handlers in the process dictionary and looking them up at
   the call site. It needs less plumbing and no arity growth, but introduces
   per-process hidden mutable state, contradicting ADR-005's explicit per-process
   semantics and the explicit-over-implicit tenet. Parameter threading keeps
   handler routing visible in the IR and in any code generated from it.

### Consequences

- v0.1 accepts a handler whose shape is wrong for the effect in ways only an
  operation signature could catch (e.g. wrong argument types); the structural
  check still rejects unknown effects, wrong arity, and non-function handlers.
  The gap closes when tool-declaration signatures land.
- The handled effect row — body effects minus handled effects plus handler
  effects — is computed in `hird-effects` per ADR-011/012; the structural arm
  check and that row computation are what gate a `handle` block in v0.1.
- The IR gains a handler node now; the backend consumes it later with no IR
  change forced by the chosen strategy.
- Parameter threading grows function arity in generated code — acceptable for
  the explicitness, and invisible until the backend exists.

---

## ADR-014: The handler-row helper lives in `hird-types`; `hird-effects` is removed

**Date**: 2026-06-30
**Status**: Accepted (supersedes the crate-placement clauses of ADR-011 §1 and
ADR-012 §1, and the lowering-placement consequence of ADR-013)

### Context

ADR-011 §1 created a `hird-effects` crate for effect inference and handler
lowering; ADR-012 §1 moved inference into `hird-check`, leaving `hird-effects`
"handler lowering and helpers only". The one piece of that scope that exists in
v0.1 — DI-style `handle` blocks — needs a single pure helper: the handled-row
computation `(body − handled) ∪ handler`. It operates only on `EffectRow` and
`Effect`, whose representation and the rest of the row algebra (`unify_row`,
`resolve_row`) already live in `hird-types`. A crate holding one such function,
justified only by an Erlang backend that does not yet exist (source emission is
staged as later work by ADR-002), is a speculative seam rather than a
load-bearing boundary, and it splits the row algebra across two crates.

### Decision

The handled-row computation lives in `hird-types` as the free function
`handle_row`, beside `EffectRow` and the row unification it complements. The
`hird-effects` crate is removed, along with its (unused) entries in the
workspace and in `hird-cli` and `hird-actors`. When the backend is built,
handler lowering (parameter threading, per ADR-013) belongs with code generation
in `hird-codegen`; whether it earns its own crate is decided then, against real
code rather than a placeholder.

### Consequences

- One fewer crate and one fewer dependency edge; all effect-row algebra lives in
  one place.
- No crate boundary stands around code that does not exist yet; the backend's
  handler lowering finds its home when it is written.
- ADR-011 §1's and ADR-012 §1's "lives in `hird-effects`" clauses, and ADR-013's
  "computed in `hird-effects`" consequence, now read: `hird-types`.

---

## ADR-015: Tool declarations — desugaring, invocation records, and the standard-library boundary

**Date**: 2026-07-01
**Status**: Accepted (resolves OD2; the named-record / type-alias question
clause 2 deferred is decided by ADR-029)

### Context

`tool` declarations are the surface for the tool-effect primitive: an auditable,
structured invocation of an external (often LLM-mediated) operation. A
declaration such as

```
tool ReadRepo : { path: Path } → RepoState
tool LLMCall<t> : { prompt: Prompt, schema: Schema<t> } → t ! {Exn ParseError}
```

must give rise to three things: an effect usable in a row (`Tool<ReadRepo>`), a
callable function (`read_repo`), and a structured invocation record describing
each call (tool name, arguments, result, plus a timestamp and caller identity).
Implementing this surfaced four questions earlier decisions had not settled.

First, `Tool<ReadRepo>` is a parametric effect whose argument is a *type*
(effects carry `Type` arguments — ADR-011). But `ReadRepo` is introduced by a
`tool` declaration, not a `type` declaration, so nothing binds `ReadRepo` in the
type namespace for the effect argument to resolve against.

Second, the invocation record is written as a *named record type*
(`ReadRepoInvocation = { tool, args, result, timestamp, caller }`). The type
system has only structural records (anonymous, keyed by label) and nominal ADTs
(named, but built from positional constructors — ADR-010). It has no named-record
type and no type alias: no existing form is simultaneously named and
record-shaped.

Third, `Exn ParseError` shows a tool declaration may carry its own trailing
effect row beyond the implicit `Tool<…>`, and `LLMCall<t>` shows a tool may be
generic. Neither the parser nor the checker handled these.

Fourth, the standard tools (`llm_call`, `http_get`, `http_post`, `read_file`,
`write_file`, `shell`) and their supporting types must exist, but standard-library
resolution is deferred (ADR-010): there is no prelude and no library search path,
only modules handed to the checker.

### Decision

1. **A `tool` declaration desugars to a marker type, a function, and an effect
   use — over a single built-in `Tool` effect.** Declaring `tool ReadRepo`
   registers a nullary nominal type `ReadRepo` (a marker with no constructors), so
   `Tool<ReadRepo>` resolves through ordinary effect-argument elaboration against
   the one built-in parametric effect `Tool` at arity 1 — not a distinct effect
   per tool. It registers a function (`read_repo`) whose type is
   `(args) → result ! ({Tool<ReadRepo>} ∪ declared_row)`, generalised and bound in
   the value environment exactly as an ADT constructor is. A generic tool binds
   its type parameters in a closed elaboration scope and generalises — the path
   ADT constructors already take — and a tool's optional trailing row is unioned
   into the function's row.

2. **The invocation record is a compiler-derived, named *structural* record held
   in a checker side-table — not a nominal type in the surface namespace.** For
   each tool the checker derives a record type
   `{ tool: String, args: <input>, result: <output>, timestamp: Timestamp,
   caller: CallerId }` and stores it under a generated name (`ReadRepoInvocation`)
   in a side-table on the checked file, beside the effect rows and handled effects
   already kept there. `args` and `result` are projected from the tool signature;
   `tool`, `timestamp`, and `caller` are fixed schema fields the signature cannot
   supply (`timestamp` and `caller` are runtime-injected). The record is
   snapshot-testable by name — satisfying "compiler-generated invocation record
   with correct fields" — without minting a constructor or a new type form.

   *Rejected — a single-constructor ADT wrapping the record*
   (`type ReadRepoInvocation = ReadRepoInvocation({ … })`). It reuses existing ADT
   machinery, but the name is skin-deep: reading a field means unwrapping a
   constructor, the constructor tag leaks a nesting layer into any future
   serialisation, and a generic tool forces a *generic* ADT threading the tool's
   type parameters — machinery, not free reuse.

   *Rejected — adding named record types / type aliases to the language.*
   Genuinely useful, but a language feature in its own right (parser, elaboration,
   unification, IR), too large to seed as a side effect of this work and prone to
   being half-designed under its pressure.

   Because the record is derived and not user-referenced, its representation is
   not load-bearing: when an audit sink defines how records are consumed and the
   JSON wire schema is fixed, the derived record can be promoted to whatever form
   that consumer needs — additively, with no migration of user code. Field order
   is deterministic (records are keyed by label), which audit reproducibility
   needs.

3. **LLM calls are schema-typed (resolves OD2).** The standard LLM tool is
   `llm_call<t> : { prompt: Prompt, schema: Schema<t> } → t ! {Exn ParseError}`:
   the caller supplies a `Schema<t>`, the result type `t` is tied to it through
   ordinary unification, and a result that does not conform raises
   `Exn ParseError`. Raw-text, opaque-response, and distribution-typed (`Dist<t>`)
   alternatives are rejected for v0.1 — the first two discard the typing story,
   the third is deferred as materially more complex.

   **Amendment — structural schema arguments.** Ordinary unification ties the
   types together. An extern also needs the shape at runtime, and replay needs
   that evidence even when a call fails. The compiler therefore owns the
   constructor-free built-in `Schema<t>` and the pure expression `schema(T)`.
   It derives a structural constant for concrete records, lists, strings,
   integers and predeclared booleans. Tools accept it only in explicitly
   declared top-level argument fields. Provider protocols stay in adapters.

4. **The tool-declaration mechanism ships now; the specific standard tools live in
   test fixtures until stdlib resolution is unlocked.** The general machinery
   (clauses 1–3) is part of the compiler. The concrete standard tools and their
   supporting types (`Prompt`, `Path`, `Url`, `Headers`,
   `HttpResponse`, `Timestamp`, `CallerId`, `TicketId`, `RepoState`, and the
   `Tool`/`Exn` effects) are declared in `.hird` fixtures fed to the checker by the
   test suite, which asserts they parse and type-check. They are *not* hard-coded
   into the checker as built-ins (that ossifies a prelude the checker can never
   unlearn and smuggles stdlib content past ADR-010) and *not* loaded from an
   implicit prelude module (that reopens the resolution ADR-010 defers). When
   ADR-010 is superseded and a library search path exists, the fixtures graduate
   to a real prelude module unchanged.

### Consequences

- One built-in `Tool` effect, parameterised by a per-tool marker type, keeps the
  effect row's head-keyed index meaningful (`Tool<ReadRepo>` and
  `Tool<CreateTicket>` share the `Tool` bucket — ADR-011) and needs no per-tool
  effect registration.
  As a built-in, `Tool` is pre-declared by the checker like `Install` — and so
  are the other checker-known parametric heads (`Send`, `Await`, `Spawn`,
  `Schedule`, `Exn`); a user `effect` declaration of any of them is redundant
  and warns.
- The invocation-record representation is deliberately not frozen. The audit-log
  work that consumes records inherits an unconstrained choice of wire schema and
  pins field-ordering and singleton-tag concerns then; this decision fixes only
  the field *shape*.
- `tool` is typed `String` in the record because v0.1 has no singleton/literal
  types; its value is compiler-fixed. A later literal-type feature can narrow it
  without changing the record's other fields.
- Handler arms over tool effects can now, in principle, be checked against a
  tool's operation signature (the gap ADR-013 left open). That validation is not
  taken on here; it remains deferred so this work stays declarations-plus-record.
- Standard tools proven by fixtures are exercised end to end by the checker but
  are not importable by user programs until stdlib resolution lands — an accepted,
  documented limitation for v0.1, consistent with ADR-010.

---

## ADR-016: Audit-log wire format and strict-sequential replay

**Date**: 2026-07-02
**Status**: Accepted (resolves OD3 and OD4; §3's single global match order
superseded by ADR-030, which also extends §2's caller id)

### Context

Tool effects exist to make external invocations auditable (ADR-015 gives
each tool a derived invocation record) and replaceable (ADR-004/013 give
DI-style handlers). Two open decisions remained: what guarantees the audit
log provides (OD3), and whether replay re-executes tools or returns logged
values (OD4). Both had to be resolved without a backend — `hird-codegen`
is a stub and ADR-002 stages Erlang emission as later work — so "implement
the audit log" cannot mean runtime integration. It can, however, mean a
locked wire format with a reference implementation, because the format is
pure data and the future runtime is only one of its producers.

### Decision

1. **Shape and placement.** The audit log is specified as a wire format
   with a Rust reference implementation: a `wire` module in `hird-check`,
   beside the derived invocation records — no new crate (the ADR-014
   lesson; extraction waits for the Erlang emitter as a second consumer)
   and no interpreter (which would contradict ADR-002's staging). The
   implementation's outputs are snapshotted as language-agnostic golden
   files in a versioned `conformance/` directory; the Erlang runtime must
   later reproduce them byte-exactly. The Rust implementation is the
   conformance oracle, not a rival source of truth. The normative format
   specification lives in `docs/tool-effects.md`.

2. **Wire format (resolves OD3).** JSON lines, one record per invocation,
   with envelope fields in fixed order: `schema_version` (required, `1`),
   `tool`, `args`, `result`, `timestamp`, `caller`, and an optional
   observer-populated `meta` object. The writer is canonical and
   deterministic — hand-rolled, `no_std`-compatible, no `serde_json`; no
   whitespace; records in sorted label order; integers exact within `i64`;
   floats shortest-round-trip in plain notation with NaN/infinities not
   wire-representable; ADT values as `{"ctor":…,"args":…}` (`Bool`
   uniformly included); unit as `null`; lists and tuples as arrays.
   Encoding is injective per type, and decoding is type-directed against
   the tool's signature, validating shape, labels, constructors, and
   arities (round-trip property tested).

   Three consequences of the format are locked with it:

   - **`result` is tagged** `{"ok":…}`/`{"err":…}` — failed invocations
     are first-class and replayable.
   - **`duration_ms` is not a record field.** The compiler-derived record
     keeps ADR-015's five fields (`tool`, `args`, `result`, `timestamp`,
     `caller`); transport metadata lives in the optional `meta` envelope
     field, populated by the observer.
   - **Wire-representability is checker-enforced**: function types and
     opaque capability types are rejected in tool signatures (walking
     through nested ADT constructor fields), so every declarable tool's
     records are encodable and a decoded log can never mint a capability.

     *Amended 2026-09-28*: process references (`Pid`, `ReplyTo`) are
     rejected too, a tool's `Exn<E>` error types are checked like its
     args and result, and each use of a generic tool must fix its types
     to known, representable ones (ADR-022 §2, as amended), since its
     records are encoded at them.

   Timestamps are RFC 3339 UTC at millisecond precision; timestamps and
   caller ids are injected, never read from an ambient clock. The caller
   id is `"Module.function"` in v0.1; an actor form
   (`"Planner.handle_msg/PlanRepo"`) is a documented provisional extension
   absorbed via a `schema_version` bump when Phase 7 needs it. No
   tamper-proofing in v0.1 — content addressing, chaining, and signatures
   are the upgrade path `schema_version` exists to admit.

   *Amended 2026-07-27*: the actor caller form is emitted by generated
   actor callbacks (ADR-022 §2, as amended). `caller` is an opaque string
   to decoders, so this needed no `schema_version` bump after all.

   The audit sink is itself a capability: `AuditSink` is passed in, not
   ambient, and audit emission is a handler wrapping the tool effect,
   visible in the effect row. A fixture omitting the sink parameter fails
   to type-check. The default sink writes canonical JSON lines.

3. **Replay (resolves OD4).** Replay returns logged values; re-execution
   is the same program under a live handler. The choice is a handler
   decision, not a language mode. The core is a pure function
   `(log, position, tool, args) → Result<result, Divergence>` with
   **strict sequential** matching: the record at the position must match
   tool and args exactly, and any mismatch — exhausted log, tool
   mismatch, args mismatch — is a hard error carrying a structured
   `Divergence` value. Keyed matching and live fall-through are rejected:
   both reintroduce the nondeterminism replay exists to remove. The log's
   full args and tagged results make failures replay as faithfully as
   successes. Only divergence-reporting ergonomics remain provisional
   pending real runs.

   *Amended 2026-11-03*: live fall-through was still reachable at
   runtime. The dispatcher routed calls to the cursor only while one was
   registered, so a cursor that died mid-run, killed or crashing, handed
   every later call to its live handler: a replayed run started calling
   real tools, its audit stream gained live records, and nothing said
   so. Replaying is now a state of the node, not of a running process.
   The cursor marks the node as replaying once its log loads and clears
   the mark only when it stops cleanly, so a cursor that exits any other
   way leaves every later call failing, never running live. The run also
   halts at once with status 1 and the cursor's exit reason: the boot
   module applies `hird_replay:halt_on_exit/1` to the cursor it starts,
   the same policy as the audit sink's (ADR-022 §2, amended 2026-11-03).
   Restarting the cursor is rejected as restarting the sink is: the old
   cursor's place in each stream dies with it.

### Consequences

- The wire format is locked and conformance-tested before any runtime
  exists; the Erlang backend inherits a byte-exact contract instead of
  defining one ad hoc.
- Determinism everywhere: canonical bytes make logs diffable, golden
  files stable, and replay divergence detectable by equality.
- The checker gains a new error (wire-representability), closing the gap
  between "declarable tool" and "auditable tool" at compile time.
- Cross-language float formatting is the riskiest byte-exactness
  obligation; the conformance files pin the expected bytes so any
  divergence surfaces as a failing golden test, not a silent drift.
- `meta` is unvalidated, self-describing JSON by design; nothing
  compiler-derived may ever move into it without a schema bump.

---

## ADR-017: Signature-directed handler checking for tool effects

**Date**: 2026-07-06
**Status**: Accepted (closes the handler-signature gap ADR-013 §1 deferred,
using the operation signatures ADR-015 introduced; an extern arm's `Exn` is
checked against the tool's row per ADR-031; a tool arm's handler row is
bounded, and no longer joins the block's row, and an arm may not name a
checker-known head, per ADR-032)

### Context

ADR-013 made v0.1 handle-arm checking structural because effects were bare
labels with no operation signature to check a handler against, and noted the
gap would close when tool declarations introduced those signatures. ADR-015
landed tool declarations, so a `Tool<Marker>` arm now has a signature —
`{args} → result`, optionally generic, optionally with a trailing row — and
the deferral's premise is gone for tool effects. Two sub-questions had to be
settled: how to check a handler against a *generic* tool without polymorphic
subsumption machinery, and whether the handler must reproduce the tool's
declared trailing row.

### Decision

A handle arm over `Tool<Marker>` is checked against the tool's operation
signature; non-tool effects keep ADR-013's structural checking unchanged.

- **Lookup is a checker side-table keyed by marker name**, populated at tool
  declaration beside the derived invocation records — not a value-environment
  lookup of the generated function, which user code could shadow.
- **Generic tools check by instantiate-and-unify**: the tool's generalised
  signature is instantiated with fresh type variables and unified with the
  handler's type. This accepts a *monomorphic* handler for a generic tool
  (an `LLMCall` handler fixed at `Schema<Int>`) — an accepted v0.1 gap;
  requiring a handler at least as polymorphic as the tool needs
  skolemisation/polymorphic subsumption the checker does not have.
- **Rows are not part of the match**: the handler unifies against
  `(args) → result` with a fresh open effect row, so a mock may be pure and
  need not carry the tool's declared trailing row (e.g. `Exn<ParseError>`);
  handler effects join the block's row as before.
- **`Tool<X>` where `X` is not a declared tool is an error** ("not a declared
  tool"), not a silent fall-through to the structural check.
- **The structural checks are retained and precede the signature check**:
  unknown effect, wrong effect arity, and a non-function handler (C0031)
  report as before; a signature mismatch has its own code (C0034), so a
  shape error never surfaces as a confusing unification error.

### Consequences

- The mock-doesn't-match-the-tool bug class ADR-013 accepted is now a compile
  error; the v0.1 demo's DI-style mocks are checked against the real tool
  signatures.
- A generic tool can be handled monomorphically without complaint — two arms
  fixing the same tool at different instantiations are each checked
  independently against fresh instantiations. Documented, revisited only if
  polymorphic subsumption ever lands.
- Handling a user-declared `Tool`-headed effect whose argument is not a tool
  marker is no longer expressible; `Tool` is effectively reserved for the
  tool-declaration mechanism in handle arms.

---

## ADR-018: Sum-type mailboxes; actors as a namespace, not values

**Date**: 2026-07-07
**Status**: Accepted (resolves OD5)

### Context

Phase 7 makes actors first-class declarations, and OD5 asked how rich the
actor type system should be in v0.1: plain sum-type mailboxes, session types
(typed state machines over legal message sequences), protocol typing between
actors, or behavioral request/response typing. Implementing actor
declarations also had to settle what an actor's members are to the rest of
the program: whether the message type, state type, and actor name enter the
ordinary namespaces, and what "state encapsulation" means mechanically.

### Decision

1. **Sum-type mailboxes only (resolves OD5).** An actor's mailbox is typed by
   a sum type of message constructors; the compiler checks handler coverage
   and send/request types against it. Session types, protocol typing, and
   behavioral types are future work. The declaration syntax leaves room for
   protocol annotations (the member list is extensible and the trailing
   effect summary already annotates the whole actor), so adding them later is
   an additive change that supersedes this decision.

2. **The message type is an ordinary ADT; the actor is its own namespace.**
   `message: Msg = A | B` registers `Msg` in the type namespace and its
   constructors in the value namespace — senders must be able to construct
   messages. The actor's *name* lives in a third, actor namespace: it is not
   a value (no first-class actors, consistent with ADR-010's
   no-first-class-modules stance), and `spawn(Actor, args…)` is a keyword
   form resolving its first argument there. `Pid<t>` and `ReplyTo<t>` are
   built-in type constructors (the `List`/`Option` precedent); `ReplyTo<t>`
   is distinct from `Pid<t>`, its runtime representation a codegen decision.

3. **State encapsulation is structural.** The state *type* is an ordinary
   type; the state *value* is unreachable from outside because no expression
   form produces it: `spawn` returns `Pid<Msg>`, and the only binders of the
   state value are the handlers' trailing state patterns and the init body's
   result. Referencing the actor name as a value (including `Actor.member`)
   is a dedicated compile error rather than an unbound-name fallback.

4. **The effect summary is checked for equality, per member and in total.**
   Each handler's and init's body row must equal its declared row (the
   function-body rule), and the actor's trailing summary must equal the union
   of the init and handler rows. `spawn` types as
   `Pid<Msg> ! {Spawn<Msg>}`; init's effects are not the spawner's — they run
   in the spawned process (ADR-005's per-process locality).

### Consequences

- The planner demo's actor needs are covered without any protocol machinery;
  the 80% case ships first.
- Message types compose with everything that works on ADTs today:
  exhaustive `match`, constructor schemes, IR lowering, pretty-printing.
- Ordering constraints between messages (e.g. `Init` before `Work`) are not
  expressible in v0.1; encoding them means encoding legal states in the
  state type by hand.
- Actors are module-local in v0.1: the module system does not export actors,
  so cross-module `spawn` is not yet expressible. Lifted when the module
  interface learns actor entries.
  *Amended 2026-09-15*: lifted. `pub actor` exports the actor name and its
  message type (transparently), `pub tool` the marker and generated function,
  `pub supervisor` the supervisor name; each is imported selectively by its
  own name. Qualified type paths stay out (ADR-010), so `Tool<Worker.Run>` is
  still spelled through a selective import.
- A future session-type layer slots in as new actor members or annotations
  without disturbing the sum-type mailbox core.

---

## ADR-019: Messaging primitives — send, request, and a distinct reply

**Date**: 2026-07-07
**Status**: Accepted (resolves OD8)

### Context

Phase 7's messaging ticket had three open questions. OD8 asked how send and
reply effects appear in effect rows. The request/reply pattern needed a way
for a handler to answer on a `ReplyTo<T>`: the phrasebook's `GetStatus`
handler carries `{Send<PlannerStatus>}`, but `send` is typed over `Pid<Msg>`
and ADR-018 locked `ReplyTo<t>` as a distinct type, not a `Pid` alias — so
replying was not expressible. And `request` blocks for a reply, which raised
timeout semantics.

### Decision

1. **Send and Await are separate simple effects (resolves OD8).**
   `send(pid, msg)` has effect `{Send<Msg>}`; `request(pid, ctor)` has
   `{Send<Msg>, Await<T>}`. Effects are not parameterized by the recipient —
   Pids are runtime values the type system cannot meaningfully track. There
   is no combined `Request<Msg, T>` effect head: keeping the send and the
   blocking wait distinct preserves their different concurrency implications.
   Per ADR-005, all of these are local, per-process effects; transitive
   closure ("what does the recipient do?") stays a tooling query.

2. **`reply` is a fourth keyword primitive, not an overload of `send`.**
   `reply(reply_to: ReplyTo<T>, value: T) -> () ! {Send<T>}`. A reply channel
   is semantically linear (used exactly once, or the requester hangs or gets
   two answers); a dedicated primitive keeps that upgrade path local — a
   future session-type layer enforces exactly-once as a rule about one
   keyword form, instead of first reconstructing which `send`s are replies.
   It also maps 1:1 onto the runtime, where reply (`gen_server:reply/2`) and
   send (cast) are different operations, so codegen needs no type-directed
   dispatch. `reply` carries plain `Send<T>` — no new effect head.

3. **`ReplyTo<T>` is consumable only by `reply`.** It has no other
   operations. The capability stays narrow, and the future linearity check
   stays purely local.

4. **`request` has a fixed 5000ms timeout in v0.1; timeout is a crash.**
   No surface syntax for configuring it. A timed-out `request` exits the
   caller (OTP `gen_server:call/2` semantics) rather than raising a typed
   error, so the effect row stays `{Send<Msg>, Await<T>}` with no `Exn` —
   crash handling is supervision's job (Phase 8, OD1). If configurability is
   ever needed, the extension point is an optional trailing argument to
   `request`; adding it is additive.

### Consequences

- Four keyword primitives: `spawn`, `send`, `request`, `reply`. Each name
  states intent at the call site; none requires first-class actors or
  first-class channels.
- The phrasebook's handler effect rows remain valid as written — replying
  contributes `Send<T>` exactly as the `GetStatus` example already shows.
- Nothing stops a v0.1 program from dropping a `ReplyTo` or replying twice;
  the failure surfaces at runtime as a request timeout. Exactly-once is
  deferred to the session-type layer reserved by ADR-018.
- Timeouts are not tunable per call site in v0.1; a slow-but-legitimate
  request longer than 5000ms cannot be expressed yet.

---

## ADR-020: Actor-to-Erlang mapping — ReplyTo as From, per-constructor dispatch

**Date**: 2026-07-07
**Status**: Accepted

### Context

Actors compile to gen_server modules (ADR-003), but gen_server emission
needs the expression emitter and erlc validation, both Phase 9 work — so
the mapping is locked now and implemented later. ADR-018 deferred
`ReplyTo<t>`'s runtime representation to codegen. The obstacle is that
gen_server's two delivery mechanisms carry a reply address in different
places: `gen_server:call` attaches a `From` term outside the message
(bound by `handle_call`'s second argument), while `gen_server:cast` has
no envelope at all. A message type whose constructor carries a
`ReplyTo<T>` field must decide where that field lives on the wire — and
whether the same constructor may travel both ways, which happens exactly
when a handler forwards a received reply channel to another actor via
`send`.

### Decision

1. **`ReplyTo<T>` is the gen_server `From` term, erased from the wire.**
   A constructor's `ReplyTo` field does not travel in the payload; the
   handler's `reply_to` binding is `handle_call`'s `From` argument.
   `reply` lowers to `gen_server:reply(From, Value)`.

2. **Dispatch is per constructor.** A constructor with a `ReplyTo` field
   is a call constructor: sent by `request`, lowered to
   `gen_server:call` (fixed 5000ms timeout per ADR-019), received by a
   `handle_call` clause. A constructor without one is a cast
   constructor: sent by `send`, lowered to `gen_server:cast`, received
   by `handle_cast`. Each constructor has exactly one wire shape: a bare
   atom when nullary, a tagged tuple otherwise (the ADT mapping), minus
   any `ReplyTo` field.

3. **`ReplyTo` cannot re-enter a message.** `ReplyTo<t>` may appear only
   as a direct field of a message constructor, at most once per
   constructor. A constructor carrying `ReplyTo` is applicable only as
   the message-builder argument of `request`, and that argument must be
   a bare constructor, not an arbitrary `ReplyTo<t> → Msg` function.
   Together these make forwarding a received reply channel inside
   another message inexpressible, so the two-wire-shapes case never
   arises. Storing a received `reply_to` in actor state stays legal:
   replying later from another handler works because `gen_server:reply`
   is envelope-free.

   *Amended 2026-07-07*: a `ReplyTo` field must also be the
   constructor's **only** field. With the builder restricted to a bare
   constructor reference, a constructor carrying payload alongside
   `ReplyTo` could never be applied anywhere — bare, it does not unify
   with `ReplyTo<t> → Msg`, and ordinary application is forbidden — so
   it is rejected at declaration instead of dying as a unification
   failure at the `request` site. Payload-carrying requests are
   inexpressible in v0.1; admitting them later (partial application,
   or a record payload) is additive.

   *Rejected*: always embedding `From` in the payload (call clauses
   rewrap their envelope `From` into the message before dispatch). It
   admits forwarding, but bakes a wire format that is breaking to walk
   back and generates rewrap shims instead of idiomatic Erlang
   (ADR-002's readability goal). Forbid-then-relax is additive in the
   other direction.

4. **Replies are always explicit; `handle_call` never uses the reply
   tuple.** Every generated `handle_call` clause returns
   `{noreply, State}` and every `reply` emits `gen_server:reply`
   directly. Codegen never proves where — or whether — a handler body
   replies, and state-deferred replies need no special case. A dropped
   or double reply remains a runtime timeout per ADR-019.

5. **One Erlang module per actor, uniformly prefixed.** Actor `Planner`
   emits module `hird_planner` (PascalCase → snake_case under a fixed
   `hird_` prefix). The blanket prefix sidesteps collisions with
   OTP/stdlib module names and Erlang reserved words instead of
   detecting them case by case. Constructor atoms are the snake_cased
   constructor names. Function-level naming inside the module is
   emitter detail, not locked here.

6. **Out of scope: handler threading across `spawn`.** How a spawner's
   DI-style handler bindings (ADR-013's parameter threading) reach the
   spawned process is a Phase 9 decision, made alongside the runtime
   support library.

   *Amended 2026-07-10*: resolved — **handler maps never cross the
   spawn boundary.** Generated gen_server callbacks invoke the actor's
   init and handler bodies with the empty map `#{}`; a tool call inside
   an actor therefore resolves through ADR-022 §3's registry fallback.
   Three reasons. First, the flagship scenario cannot use a snapshot: a
   supervised actor is started — and restarted — by its supervisor from
   a static child spec, with no spawner `handle` block in sight, so
   mocks must go through the registry regardless; snapshotting would be
   a second mechanism the primary use case cannot benefit from. Second,
   a `handle` block discharges effects from its own scope's row, and a
   `spawn` site contributes only `Spawn` — the checker never claims the
   spawner's handlers cover the actor's effect summary, so a snapshot
   would be hidden action-at-a-distance the types do not record. Third,
   forbid-then-relax is additive (as with decision 3): adding a
   snapshot later only changes what `start_link` receives and breaks no
   program, while retracting one would.

   *Rejected*: snapshotting the spawner's in-scope map into the
   gen_server state via an extra `start_link` argument. It makes a
   `handle` block visually wrapping a `spawn` affect the spawned actor
   — which reads intuitively but exceeds what the effect rows state.
   The residual surprise (such a block does nothing for the actor) is a
   documentation and future-lint concern, not a semantics one.

### Consequences

- `request(pid, GetStatus)` lowers to `gen_server:call(Pid, get_status)`;
  the phrasebook's actor block maps onto a gen_server with no surface
  changes.
- Proxy and fan-out patterns — a middleman handing its reply channel to
  a worker that answers the requester directly — are not expressible in
  v0.1. The middleman must `request` the worker itself and relay the
  answer, serializing on its own timeout. Lifting this later means
  admitting an embedded-`From` wire shape for forwarded messages; the
  change is confined to the checker and the emitter.
- With `ReplyTo` as a call constructor's only field, every
  `gen_server:call` payload is a bare constructor atom in v0.1; tagged
  tuples occur only on the cast path.
- The direct-field, at-most-once `ReplyTo` restriction keeps the future
  linearity and session-type checks (reserved by ADR-018/019) local to
  constructor declarations.
- Generated actor modules never collide with existing Erlang code, at
  the cost of a `hird_` prefix on every module name a debugger sees.

---

## ADR-021: Crash-vs-error boundary — domain errors are effect values, crashes diverge (OD1)

**Date**: 2026-07-09
**Status**: Accepted (an `Exn` arm is rejected until the runtime catches a
raised error, per ADR-032)

### Context

OTP's "let it crash" and effect rows' "errors are values" pull in opposite
directions, and Hirð uses both. A function that can fail needs one
compiler-enforced answer to *which* kind of failure it is: a recoverable
outcome the caller handles, or a process death the supervisor (ADR-003)
handles. The boundary must be visible in types, and the two must not blur.

A crash primitive raises a second question. `crash!("msg")` never returns, yet
it appears where a value of some ordinary type is expected — a `match` arm
beside arms that yield `Config`, the body of a function returning `Int`. The
checker must give it *some* type at each site, and that type differs site to
site.

### Decision

1. **Domain errors are effect-row values.** A recoverable failure is an
   `Exn<E>` entry in the function's effect row (`Exn<ParseError>`,
   `Exn<HttpError>`), handled by pattern matching or an effect handler. It does
   not kill the process. The row is the exhaustive, checked list of a function's
   domain errors.

2. **Crashes are divergent exits, outside the effect row.** `crash!(msg)` (alias
   `panic!`) terminates the process; it propagates as an Erlang exit and is
   caught only by a supervisor, never by ordinary Hirð code. Resource failures
   (OOM, a dropped connection, a `request` timeout) crash the same way. The
   possibility of crashing is **not** represented in the effect row.

3. **`crash!` is typed with a fresh result variable, not a bottom type.** Its
   scheme is `∀a. (String) → a`: each use instantiates `a` to a fresh
   unification variable that unifies with whatever type the context demands.
   This reuses the existing Hindley–Milner instantiation and unification with no
   new `Type` variant and no changes to `unify`, `subst`, or generalisation —
   the same mechanism that types `identity : ∀a. a → a`. Because `crash!` never
   returns, no runtime value can contradict the claimed type, so the encoding is
   sound. `crash!` carries the empty effect row.

### Alternatives considered

- **Crash as an effect (`Crash` in the row).** Rejected: it would appear on
  nearly every function that does I/O or calls a crashing helper, carrying no
  discriminating information — the opposite of the row's purpose.
- **A dedicated bottom type `⊥` / `Never`.** Rejected for v0.1. It is more
  precise — the checker would *know* an expression diverges, enabling
  dead-code-after-`crash!` diagnostics and exhaustiveness refinements — but it
  adds a `Type` variant that unifies with everything, touching unification and
  generalisation, and none of the analyses it enables are in v0.1 scope.
  Adopting it later is additive: the fresh-variable encoding accepts exactly the
  same programs, so the migration changes no source's type-checking outcome.
- **Crash as a result type (`Result<T, Crash>`).** Rejected: crashes are not
  values; forcing them into the value space defeats "let it crash" and makes
  callers handle what they cannot meaningfully recover from.

### Consequences

- A function whose row is `Exn`-free produces no domain error; barring bugs,
  OOM, and explicit `crash!`, it runs to completion. The row is a real
  guarantee.
- `crash!` composes anywhere — any match arm, any function body — regardless of
  the expected type, with no annotation.
- Erlang emission is trivial and staged: `crash!(msg)` lowers to an
  `IrExpr::Crash` node emitted as an Erlang exit (`erlang:error/1`) by the
  source emitter. The typing choice does not affect codegen; a future switch to
  `⊥` would emit identically.
- The checker cannot warn that a function catching all `Exn` errors might still
  crash — divergence is not tracked. That diagnostic is deferred with the
  bottom-type option.

---

## ADR-022: Erlang emission mechanics — handler-map threading, tool dispatch, declaration spans

**Date**: 2026-07-10
**Status**: Accepted (mechanises ADR-013's parameter threading; fixes the
call-site contract the runtime library implements; the recorded caller id
gains a process identity per ADR-030)

### Context

ADR-013 locked DI-style handlers to parameter threading, but at one sentence
of resolution: "a handler lowers by threading its implementation as an
explicit parameter through the handled scope." Building the source emitter
forces the mechanics: what parameter shape effectful functions grow, how a
tool call site finds its handler, what happens when no handler is in scope
(tools are pure declarations per ADR-015 — there is no "real" implementation
to fall back on), and where the per-call invocation record ADR-016 requires
is captured. The last two are a contract shared with the hand-written runtime
library, not private emitter detail, so they must be pinned before either
side is written.

Separately, the Phase 9 epic promises source locations preserved as comments
in generated Erlang, but no IR node carries a span — lowering discards them —
so that promise is currently unimplementable as stated.

### Decision

1. **Effectful functions thread one trailing handler-map parameter.** The
   emitted calling convention is decided by the function *type*: a function
   whose effect row is non-empty or open (contains a row variable) takes one
   extra trailing parameter, an Erlang map from effect keys to handler
   implementations; a function whose row is closed and empty keeps its
   surface arity. The rule is uniform across named functions and lambdas, so
   every call site can be emitted from the callee's type alone. Where a pure
   function value meets an effectful function type, the emitter eta-expands
   it to absorb the ignored map. Map keys are derived from the effect
   instance: a bare effect keys by its snake_cased head atom (`log`), a
   parametric effect by a tuple of head and argument atoms
   (`{tool, read_repo}`).

   A `handle` block emits map extension: the arm implementations are merged
   over the in-scope map (or over `#{}` when the enclosing function is pure)
   and the body is emitted against the extended map. Each entry is
   normalised to a binary fun `fun(Args, Handlers)` so the dispatcher can
   invoke any entry uniformly, whatever the handler's own arity and
   effectfulness. Because the map travels with calls rather than being
   captured at fun creation, handlers resolve at the *call* — a fun escaping
   a `handle` block runs against its eventual caller's handlers, which is
   what the escaping fun's (unhandled) effect row already says.

   *Rejected — one parameter per handled effect.* More dialyzer-legible, but
   a function's arity would churn with its inferred row, and higher-order
   code has no stable convention: a `(a → b ! e)` parameter's arity would
   depend on the instantiation of `e`, which a once-emitted caller cannot
   branch on. The map keeps arity stable at +1 and composes through
   higher-order calls.

2. **Every tool call site routes through the runtime dispatcher.** A call to
   a tool function emits as
   `hird_tool_dispatch:call(read_repo, Caller, Handlers, ArgsMap)`, never as
   a direct handler invocation. The dispatcher looks up `{tool, read_repo}`
   in the map, invokes the entry, and wraps the invocation with the ADR-016
   record (tool, args, result, timestamp, caller) sent to the audit sink.
   Auditing is therefore unconditional — a mocked tool call in a test
   harness produces the same invocation record a real one does, which is
   exactly what the dry-run harness asserts against.

   *Amended 2026-07-27 — the caller id is a call-site literal.* ADR-016
   makes `caller` injected, never ambient, and the emitter statically knows
   the enclosing form at every dispatch site, so the dispatcher signature
   carries a codegen-supplied binary literal: `"Module.function"` in module
   functions, and ADR-016's actor form (`"Planner.init"`,
   `"Planner.handle_msg/PlanRepo"`) inside generated actor callbacks —
   actors exist now, so the provisional extension is emitted (`caller` is an
   opaque string to decoders, so no schema bump is needed). *Rejected*:
   stacktrace inspection (fragile, slow) and process-dictionary context
   (hidden state, contra ADR-005).

   *Amended 2026-07-27 — audit encoding is type-directed via an emitted
   signature table.* ADR-016's wire encoding is injective per *type*, so the
   runtime cannot reproduce the conformance bytes by inspecting raw terms
   (a ctor tuple and a plain tuple are indistinguishable, and atoms lose
   their PascalCase wire names). Codegen therefore emits a `hird_tools@/0`
   function into the base module — tool atom → wire name, args/result/error
   value shapes, plus the declared ADTs' constructor shapes — which startup
   wiring registers with the audit sink (`hird_audit:register_tools/1`); the
   sink's encoder walks values against these shapes. A generic tool's type
   parameters render as `dynamic` (their instantiation is a call-site fact
   the per-tool table cannot carry) and fail encoding explicitly rather than
   guessing. *Rejected*: term-directed heuristics (cannot be byte-exact) and
   a sidecar metadata file (a second artifact for `hird build` to plumb).

   *Amended 2026-08-12 — a handler signals a domain failure by throwing
   `{hird_exn, Error}`.* ADR-016 tags results `{"ok":…}`/`{"err":…}`, so
   the dispatcher must observe failures as well as successes. A domain
   error (an `Exn<E>` value per ADR-021) leaves a handler as an Erlang
   `throw` of `{hird_exn, Error}`; the dispatcher records the invocation
   with an `{err, Error}` result and rethrows with the original
   stacktrace, so audit capture stays observational. Any other exception
   class is a crash in ADR-021's sense, propagated untouched and
   unrecorded. *Rejected*: an in-band tagged return (`{error, V}` is
   indistinguishable from a two-field ADT constructor value) and the
   `error` class (reserved for crashes — `crash!` lowers to
   `erlang:error`). The throw tag joins the frozen contract of this
   section: a future surface form for raising domain errors must lower
   to exactly this throw.

   *Amended 2026-09-28 — a call site carries a generic tool's
   instantiation, and each module describes its own types.* Rendering a
   generic tool's type parameters as `dynamic` made its records
   unencodable, and so did any ADT a tool reached that the tool's own
   module did not declare: an imported type, or the predeclared `Option`
   and `Next`. The sink crashed on the first such record, and every
   later record was lost. The instantiation is a call-site fact, so the
   call site now carries it. The dispatcher signature becomes
   `hird_tool_dispatch:call(read_repo, TypeArgs, Caller, Handlers,
   ArgsMap)`, where `TypeArgs` holds the wire shape of each type
   parameter in declaration order (`[]` for a tool with none), and the
   table gives each tool its parameter count, with `{param, N}` in a
   generic tool's shapes. The checker keeps this static: every use of a
   generic tool must fix its args, result, and error types to known
   (C0062) and wire-representable (C0032) types, and a tool's scheme
   quantifies every declared parameter in declaration order, so the table
   and the call site agree on positions. Types resolve by name through
   the merged tables: every module declaring a tool or an ADT emits
   `hird_tools@/0` with its own constructor shapes, startup registers all
   of them, and the runtime knows the predeclared `Option` and `Next`,
   which a declaration shadows, as in the checker. Replay decodes a
   generic tool's record when its call is offered, at the offered type
   arguments; every other record still decodes at load. Types are keyed
   by bare name, as the checker identifies them, so two modules declaring
   different ADTs of one name collide in the merged table. *Rejected*:
   carrying the instantiation in the log (an envelope field a decoder must
   understand needs a `schema_version` bump); passing shapes through
   generic functions (a calling-convention change for every polymorphic
   function, where a use at a signature variable is now a compile error);
   and copying imported types into the importer's table (a private type
   reached through a public one is invisible to the importer).

   *Amended 2026-11-03 — a run does not outlive its audit sink.*
   Unconditional recording holds only while the sink is up. The boot
   process started the sink linked to itself and traps exits, so a sink
   that died left an unread message: the program ran on, every later
   record went to a missing name and was dropped — and, unencoded, left
   foreign results unchecked (ADR-031 §4) — and the run could exit 0
   with an incomplete stream. ADR-025 left a dying sink to the sink's
   own failure policy; this is that policy, and it fails closed. The boot
   module passes the sink it starts to `hird_audit:halt_on_exit/1`, whose
   watcher — a process of its own, linked to nothing — prints the exit
   reason to standard error and halts the node with status 1 once the
   sink exits, for any reason: nothing in a program stops its sink before
   the halt, so even a normal exit is a failure. The lines queued at the
   sink, its unwritten batch unless it got to flush on the way out, and
   any record logged before the halt lands are lost, and the failed run
   says so. A standing program halts the same way, without the ordered
   tree shutdown of a stop trigger, since stopping the trees first would
   let them go on making unrecorded calls. A sink started without the
   watcher, as test harnesses start one, is unchanged: with no sink
   running, dispatch is unaudited and `log/1` drops the record.
   *Rejected*: running the sink under a supervisor that restarts it — the
   new sink cannot know which lines went down with the old one, so a
   restart leaves a gap nothing marks, and a lossless restart needs a
   per-record acknowledgement, giving up the cast-and-batch throughput; a
   supervisor that does not restart it adds nothing a monitor does not,
   and one linked to the boot process would be among the trees
   `hird_stand` stops before the final sync. Also rejected: failing the
   next `log/1` instead of the node — a program that makes no further
   tool call, or whose next caller is an actor its supervisor restarts,
   would still finish with records missing.

3. **Unhandled tool calls fall back to the runtime registry, then crash.**
   On a map miss the dispatcher consults the process-independent default
   registry (the runtime library's handler-installation machinery); if that
   also misses, it raises `erlang:error({unhandled_tool, read_repo})` — a
   crash in ADR-021's sense, caught by the supervisor, never by Hirð code.
   No compile-time obligation forces a root `handle`: tools are deployment
   points by design, and the registry is where deployments and test
   harnesses install process-wide defaults.

4. **Declarations carry spans; emission comments are per-declaration.**
   Every IR declaration struct gains a span field (serde-skipped, so the
   IR's JSON stays a semantic artifact), populated by lowering, and the
   emitter renders one `%% <file>:<line>` comment above each generated form.
   Expression-level source mapping is not attempted in v0.1 — it belongs to
   the v0.2 abstract-forms backend that ADR-002 already designates for
   span preservation, and per-expression comments would work against the
   readability the source backend exists for.

### Consequences

- The dispatcher's signature, the map key scheme, and the binary-fun entry
  shape are the frozen contract between generated code and the runtime
  library; either side can be rewritten against it.
- Threading is visible in every emitted signature — an effectful function's
  extra parameter is the explicit record that its behaviour is
  handler-dependent, per ADR-005/ADR-013's explicitness rationale.
- Non-tool effects have no compiler-known operation in v0.1 (ADR-015), so no
  emitted call site consults their map entries; a `Log` handler arm
  type-checks and threads but is never invoked. The v0.1 demo's log capture
  must declare logging as a tool (`Tool<Log>`) for interception and audit to
  apply; bare-effect operations await operation signatures.
- The registry fallback gives cross-process handling a natural resting
  place: a spawned actor's processes see registry defaults without any map
  crossing the spawn boundary. ADR-020 §6 (as amended) locks this as the
  only mechanism: `spawn` never snapshots the spawner's in-scope map, and
  generated gen_server callbacks invoke actor init and handler bodies with
  the empty map.
- Pure functions pay nothing; effectful calls pay one map argument and tool
  calls one dispatcher hop — accepted for v0.1 in exchange for uniform
  audit capture.

---

## ADR-023: `install` blocks — registry-backed default handlers from Hirð

**Date**: 2026-07-27
**Status**: Accepted (gives ADR-022 §3's registry a Hirð-level surface;
complements ADR-020 §6's no-snapshot rule; §1 admits an extern's `Exn` per
ADR-031; §1's purity rule replaced, and §3 confined to `main`'s process, by
ADR-032)

### Context

Handler maps never cross the spawn boundary (ADR-020 §6 as amended): a
spawned actor's tool calls resolve exclusively through the runtime registry,
and ADR-022 §3 designates that registry as "where deployments and test
harnesses install process-wide defaults" — without saying how. The only
installation API is Erlang (`hird_handlers:install_handler/2`), so a program
whose actors use tools is unrunnable from `hird run` alone: the first
dispatch misses the registry and crashes with `{unhandled_tool, …}`, and the
supervisor restart-loops. The v0.1 demo is exactly such a program, and
requiring an Erlang sidecar module to run the flagship Hirð demo would
undercut the pitch the demo exists to make.

Every handler v0.1 actually needs — mocks, canned demo data, a unit log
handler — is a pure Hirð function; tool implementations that genuinely
require Erlang await FFI, which v0.1 does not have. And the machinery to
check and emit handler bindings already exists for `handle` blocks: ADR-017's
signature-directed arm checking and ADR-022 §1's normalisation of every arm
to a binary `fun(Args, Handlers)`.

### Decision

A new expression form, syntactically symmetric with `handle`:

```
install {
  Tool<ReadRepo> → demo_read_repo,
  Tool<CreateTicket> → demo_create_ticket,
} in run_demo(config)
```

1. **Arms are checked exactly like `handle` arms** — ADR-013 §1's structural
   checks, ADR-017's signature-directed checking for `Tool<…>` arms, the
   same error codes — with one addition: an installed handler's effect row
   must be **closed and empty**. A registry entry is invoked later, in
   arbitrary processes, against whatever handler map the eventual call site
   carries; the install expression's row cannot promise anything about those
   sites, so v0.1 admits only pure handlers. Relaxing this later is
   additive. Non-tool arms remain legal as in `handle` blocks and carry the
   same caveat: no emitted call site consults them in v0.1 (ADR-022).

2. **`install` contributes the checker-known bare effect `Install`.** Like
   `Spawn`/`Send`/`Await`, it is a keyword form whose effect head the
   checker supplies; no user declaration exists or is needed. Registry
   mutation is process-global state, and the row entry is what keeps that
   visible, per the explicit-over-implicit tenet. The expression's row is
   the body's row ∪ `{Install}`. `hird run`'s entry check is unchanged — it
   forbids residual `Tool<…>` only — so a `main` that installs and then
   spawns is accepted.

3. **Dynamic-extent semantics via `with_handlers`.** The form lowers to
   `hird_handlers:with_handlers(Entries, fun() -> Body end)`: entries are
   installed (replacing previous entries for the same keys), visible to
   *all* processes for the dynamic extent of the body, and restored
   afterwards, crash included. Keys and entry normalisation reuse ADR-022
   §1's scheme verbatim (`{tool, read_repo}`-style keys, binary funs). The
   value of the whole expression is the body's value.

   *Rejected — permanent unscoped installation.* Simpler, but it leaks
   state across test cases and gives harnesses no hygiene, while the
   runtime's restore machinery already exists. The restore is best-effort
   under concurrency (the registry is global; a process racing the restore
   window sees old entries) — accepted for v0.1, where installation happens
   at startup and test setup.

   *Rejected — a CLI flag (`hird run --handlers <mod>`) naming an
   Erlang-authored install module.* It optimises for handlers that cannot
   be written in Hirð — FFI-backed real tool implementations — which v0.1
   cannot express anyway, at the cost of making the only deployment story
   an Erlang artifact and splitting handler authoring across two languages.
   `hird_handlers:install_handler/2` stays documented as the Erlang interop
   path; if FFI lands, Hirð functions calling FFI install through this same
   form.

   *Rejected — implicit snapshot of the spawner's map at spawn.* Already
   rejected by ADR-020 §6 and unchanged here: `install` is explicit,
   deliberately global, and marked in the row — everything the snapshot
   was not.

### Consequences

- The v0.1 demo and its dry-run harness are expressible entirely in Hirð:
  the same program, the same unconditional audit stream (ADR-022 §2),
  differing only in the installed handler set.
- The lexer gains an `install` keyword; parser, checker, IR, lowering, and
  emitter each gain a small form that reuses the corresponding `handle`
  machinery rather than duplicating it.
- The pure-handler restriction makes a capturing handler (accumulating
  state in Hirð) inexpressible; harnesses assert on the audit log instead,
  which unconditional dispatch recording makes sufficient.
- An `Install` entry in a row is honest but coarse — it says "mutates the
  global handler registry somewhere below" with no per-key granularity.
  Acceptable at v0.1's resolution; a parametric refinement is additive.

---

## ADR-024: Supervisor runtime surface — `supervise` and typed `child` lookup

**Date**: 2026-07-28
**Status**: Accepted (builds on ADR-018/020; complements ADR-021's crash
boundary)

### Context

The v0.1 demo (hir-bxdd) exposed a hole between the type-level and
runtime supervision stories. A supervisor declaration is checked, emitted
as a real OTP module, and projected into the effect graph — but no Hirð
expression starts one: `spawn` resolves actor names only (ADR-018), and
implicit start-all-supervisors at boot was rejected on hir-y9jo. Even a
started tree would be unreachable: children stay unregistered (ADR-020),
`send`/`request` need a `Pid<Msg>`, and nothing produces one for a
supervised child. `hird_sup_util:child_pid/2` shipped (hir-7oph) for
exactly this lookup and has no consumer. The demo therefore drives a
directly spawned planner while `PlannerSup` is runtime-dead — a gap in
the headline claim the demo exists to make.

### Decision

1. **`supervise(SupName)` is a keyword form that starts a declared
   supervisor.** The name resolves in the supervisor namespace (the
   `spawn` precedent; a dedicated error otherwise). The expression types
   as `()` and lowers to the emitted module's `start_link/0` under an
   `{ok, _}` match. Because emitted supervisors register
   `{local, Module}`, each declaration names at most one running
   instance; a second `supervise` of the same declaration crashes with
   `{already_started, …}` — a bug surfacing as a crash (ADR-021), not a
   silent no-op.

2. **`supervise` carries the checker-known bare effect `Supervise`.**
   The Install precedent (ADR-023): a keyword form whose effect head the
   checker supplies, no user declaration needed. Starting a process tree
   is global, so the row records it. `hird run`'s entry check is
   unchanged — it forbids residual `Tool<…>` only, so a `main` that
   installs, supervises, and drives is accepted.

3. **`child(SupName, child_id)` is a keyword form for typed child
   lookup.** The supervisor name resolves in its namespace; the child id
   is checked against that supervisor's declared children; the result
   type is `Pid<Msg>`, where `Msg` is the child actor's message type —
   all read off the declaration, no new type machinery. It lowers
   through `hird_sup_util:child_pid/2` on the registered name; a missing
   or restarting child crashes (`{no_child, Id}`): the tree's health is
   supervision's concern, never a caller-recoverable domain error
   (ADR-021).

   *Rejected — `Option<Pid<Msg>>`.* It forces every caller to handle a
   state it cannot meaningfully recover from; the `None` arm could only
   crash by hand.

4. **`child` carries the empty effect row.** The lookup creates nothing
   and communicates nothing a handler could intercept, mock, or audit —
   rows exist for handler routing (ADR-004) and explicit side effects,
   and a lookup has neither. Its nondeterminism (which pid you observe
   across restarts) is the concession ADR-019 already makes: pids are
   runtime values the type system does not track.

5. **No first-class supervisor values.** No `SupRef` type; the
   registered name is the handle, consistent with ADR-018's
   namespaces-not-values stance. Adding a value-level handle later is
   additive.

### Alternatives considered

- **Overloading `spawn` for supervisor names.** Rejected: `spawn`'s
  result type is `Pid<Msg>` and a supervisor has no mailbox, so the
  result would be a lie or a special case; two namespaces in one
  keyword's first argument also muddies resolution.
- **Implicit boot-time start of declared supervisors.** Already rejected
  on hir-y9jo; hidden scheduling, contra the explicit-over-implicit
  tenet.
- **Await/retry semantics on `child`.** A retrying lookup cannot
  distinguish the pre-crash pid from the restarted one, so it buys no
  determinism and hides a poll loop.

### Consequences

- The demo's planner runs under `PlannerSup` from `hird run` alone;
  `spawn` remains the unsupervised path.
- Two new keywords claim identifier space; existing code using `child`
  as a value name breaks — acceptable pre-publish.
- `Supervise` in a row is coarse, like `Install`: "starts a supervision
  tree somewhere below," with no per-tree granularity. A parametric
  refinement is additive.
- A restart is real but not deterministically observable from inside the
  program: a probe request enqueued behind a poison message exits the
  caller, and a fresh lookup can race the crash. Observing restarts
  needs monitor/await surface or dispatcher-audited crash records —
  future design, explicitly not blocked on here.
- The runtime contract grows a consumer for `child_pid/2`; whether the
  crash-on-`error` case is inlined by the emitter or a runtime helper is
  emitter detail, not locked here.

---

## ADR-025: Standing programs — `stand` keeps the tree up until shutdown

**Date**: 2026-08-27 (amended 2026-09-30)
**Status**: Accepted (builds on ADR-023/024; §4 superseded by ADR-027)

### Context

The boot module runs `main`, syncs the audit sink, and halts the VM. A
supervision tree started by `supervise` (ADR-024) is linked to `main`'s
process and dies with the halt, so no Hirð program can outlive its entry
function — the headline long-running claim has no runtime footing.
Whatever keeps a program up must be explicit (the tenet that already
rejected implicit boot-time supervisor starts), and its end must be as
clean as its start: trees shut down, audit stream synced, then halt.

### Decision

1. **`stand()` is a keyword form that keeps the program up.** It blocks
   the calling process until the node receives SIGTERM, then shuts down
   every supervisor the caller started and returns unit. `main` therefore
   finishes normally and the boot module's existing sync-then-halt path
   runs unchanged, after the trees are gone. The program's source, not
   its invocation, says that it stands.

2. **`stand` carries the checker-known bare effect `Stand`.** The
   `Install`/`Supervise` precedent: no user declaration, and the row
   records that the function parks its process for the life of the node.
   `hird run`'s entry check is unchanged.

3. **Shutdown follows the OTP parent protocol.** The supervisors a
   process started are its linked children whose initial call is
   `supervisor` — exactly what `supervise` produces, since it calls
   `start_link/0` in the caller. `hird_stand:await/0` stops them in
   reverse start order with a `shutdown` exit signal from their parent,
   so each supervisor terminates its children within their shutdown
   timeouts before exiting. No registry of started trees, no coupling
   between the `supervise` and `stand` lowerings.

   *Amended 2026-09-30 — a tree that gives up ends the stand.* A
   supervisor that exhausts its restart budget exits with `shutdown`,
   and the boot process traps exits, so the signal used to sit unread
   in its mailbox: the node stayed up with no tree, and a process
   manager saw a live service it would never restart. `await` now
   monitors the supervisors it stands on. If one goes down before a
   stop trigger fires, `await` stops the remaining trees by the same
   protocol and raises `{supervisor_down, Sup, Reason}`. `main` then
   crashes, and the boot module flushes the audit sink and halts with
   1, printing the reason. Escalation reaches the process manager, as
   supervision intends. The sink is linked to the same process, but
   what happens when it dies is the sink's own failure policy, not
   this one: `await` watches only supervisors.

4. **SIGTERM is the runtime's shutdown signal; `hird run` relays Ctrl-C.**
   The BEAM does not expose SIGINT to Erlang code (its break handler owns
   it), so `hird run` starts the emulator with `+Bi` and translates
   SIGINT/SIGTERM/SIGHUP to itself into SIGTERM for the emulator. A build
   run on plain `erl` stands and shuts down on SIGTERM alike; Ctrl-C there
   is the ordinary Erlang break menu. `hird_stand` replaces OTP's default
   signal handler for the node's lifetime, keeping its halting behaviour
   for the signals it does not repurpose.

### Alternatives considered

- **A `hird run --standing` flag.** Rejected: the same `main` would
  behave differently by invocation, and the source would not say the
  program is a daemon — implicit where the row can be explicit.
- **`init:stop()` on SIGTERM (OTP's default).** Rejected: it takes the
  node down as a whole with no hook after the trees stop, so the audit
  sink is killed alongside them and the tail of the stream can be lost.
- **Registering started supervisors from the `supervise` lowering.**
  Rejected: hidden global state duplicating what process links and
  `proc_lib:initial_call/1` already record.

### Consequences

- A program stands only if `main` says so; forgetting `stand()` halts
  as before. The row shows it: `fn main() ! {…, Stand}`.
- Directly `spawn`ed actors are not in a tree and still die with the
  halt; a stop path for them is a separate decision.
- `stand` is rejected inside actor `init` and handler bodies (C0054):
  there it would park the actor's process, which started no trees. It is
  otherwise unrestricted — a helper carrying `Stand` called from `main`
  stands `main`'s process, and its row says so.
- `hird-cli` depends on `ctrlc` and `nix` for the relay; core crates are
  untouched.
- `stand` claims identifier space — acceptable pre-publish.

---

## ADR-026: Time as a capability — `clock`, `schedule`, `self`, and request timeouts

**Date**: 2026-08-28
**Status**: Accepted (applies ADR-006 to time; builds on ADR-019/020/024;
a clock gains a handler-only read, `now`, per ADR-032)

### Context

No timer existed anywhere in the language or runtime, and `request`
lowered to a hardcoded 5000 ms `gen_server:call`. A periodic, self-driving
actor — the heartbeat of any standing system (ADR-025) — was
inexpressible, and any request slower than five seconds killed its
caller. ADR-006 already names `Clock` among the resources that must be
capabilities rather than ambient effects; this decision is the first
built-in capability and fixes how such a capability enters a program
whose supervisors are declared statically.

### Decision

1. **`Clock` is a built-in opaque type; `clock()` is the one way to
   obtain it, with the checker-known bare effect `Clock`.** There is no
   `Clock` constructor and no other producer, so a function that has a
   clock was either handed one or acquired it — and acquiring it is in the
   row. A function that is handed a clock carries no `Clock` effect. The
   type is opaque for the wire (C0032): a clock never crosses a tool
   signature. `clock` is a *contextual* keyword (the `as` precedent): only
   `clock()` is the form, so `clock: Clock` remains the natural parameter
   name the discipline wants.

2. **`schedule(clock, pid, msg, delay_ms)` is a keyword form carrying
   `Schedule<Msg>`.** It delivers `msg` to `pid` after `delay_ms`
   milliseconds, lowering to `hird_clock:schedule/4` — `erlang:send_after`
   into the destination's cast path, so a scheduled message is received by
   the same `handle_cast` clause a `send` would reach. The effect is a head
   of its own rather than `Send<Msg>`: the row, and the effect graph, can
   then tell a self-driving actor from one that merely sends, which is
   what the standing-system story needs to read off the org chart. The
   timer reference is not returned and there is no cancel form; a message
   aimed at an exited pid is dropped by the runtime, so a restarted actor
   schedules its first tick again from `init`.

3. **`self()` is the enclosing actor's own `Pid<Msg>`, effect-free, and
   rejected outside actor bodies (C0055).** Reading one's own address
   creates and communicates nothing (the ADR-024 §4 argument for `child`),
   and it is the only way an actor can address itself, since supervised
   children are unregistered and their pids are never in scope at
   declaration time. The check uses the same current-actor tracking as
   C0054.

4. **A supervisor child's `start_args` may acquire the clock — the one
   effect allowed — and the supervisor's derived row records it.**
   Supervisors are static declarations (ADR-024), so a child's
   capabilities have nowhere else to come from; the child spec is the
   grant. `Clock` needs no handler map, so the reason start arguments must
   otherwise be pure (they run in the supervisor's `init`, against no
   handlers) does not apply to it.

5. **`request(pid, Ctor, timeout_ms)` overrides the default 5000 ms
   timeout with an `Int` of milliseconds; the row is unchanged.** Rows say
   what a process does, not how long it waits (ADR-005), and a timeout
   still exits the caller (ADR-019/021). There is no `infinity`: a
   standing system's health depends on every wait ending.

6. **Milliseconds are bare `Int`s.** No duration type or literal; the unit
   is documented at each form and in the phrasebook. A `Duration` type
   later is additive.

### Alternatives considered

- **An ambient `Schedule<Msg>` effect with no capability.** Rejected: it
  is honest about *what* is scheduled but says nothing about who is
  allowed to reach for time, and a clock value is what a later fake or
  virtual clock has to hang off (the value carries its implementation in
  the runtime already).
- **Effect argument as the capability type (`Schedule<Clock>`).** The
  ADR-006 shape, but `Clock` is monomorphic so the argument would carry
  no information; `Schedule<Msg>` parallels `Send<Msg>` and is what the
  graph wants.
- **`clock()` pure, forbidden inside actor bodies.** Simpler than an
  effect, but a pure helper returning `Clock` would smuggle it past the
  check silently; with `Clock` an effect the helper's row shows it and
  the actor's summary must too.
- **`fn main(clock: Clock)` as the root.** Principled, but a statically
  declared supervisor child could never be handed one.
- **`request(pid, Ctor) within 60000` and other suffix spellings.**
  Rejected for a trailing argument, consistent across both time-annotated
  forms.
- **Cancellation (`TimerRef`, `cancel`).** Deferred: no periodic actor
  needs it, cancel races delivery so a late tick must be handled anyway,
  and it costs a new builtin type. Tracked separately.

### Consequences

- The row is the whole story: `! {Clock, …}` acquires time, `!
  {Schedule<Msg>, …}` drives an actor, an init parameter of type `Clock`
  is handed time. The effect graph renders `Schedule` edges like `Send`.
- A `Clock` may travel in a message: capability passing between actors is
  ordinary and useful, and the runtime term is plain data.
- `schedule` and `self` claim identifier space; `clock` does not.
  Acceptable pre-publish.
- Two same-typed clocks are one row element (ADR-012 §2); no v0.1 program
  has two clocks.
- The runtime grows `hird_clock`; generated code calls `real/0` and
  `schedule/4` and nothing else, so a virtual clock later is a runtime
  change, not a language one.

---

## ADR-027: Stopping a standing program is platform-neutral

**Date**: 2026-08-28
**Status**: Accepted (supersedes ADR-025 §4)

### Context

ADR-025 keyed a standing program's shutdown to SIGTERM: `hird_stand`
waited on `erl_signal_server`, and `hird run` relayed Ctrl-C to the
emulator as SIGTERM through `nix`. Windows has no SIGTERM and OTP exposes
no signal emulation there, so on Windows a standing program could only be
killed — trees torn down unordered, the tail of the audit stream lost —
and the launcher grew a `cfg(unix)` split with nothing behind it on the
other side. The headline claim is standing systems; they have to stop as
cleanly on every platform the CLI ships for.

### Decision

1. **The launcher owns the stop channel, and it is a pipe.** `hird run`
   keeps the emulator's stdin as a pipe, tells the runtime so with the
   plain init argument `-hird_stop stdin`, and closes the pipe on Ctrl-C or
   a termination request (SIGTERM/SIGHUP on Unix, console close on
   Windows; the `ctrlc` crate handles all of them). `hird_stand` reads
   stdin to end of file and shuts down on it. The pipe also closes if the
   launcher dies, so an orphaned emulator stops rather than lingers. The
   emulator is told to ignore its own console Ctrl-C (`+Bi`) everywhere,
   so the pipe is the only stop path under `hird run`.

2. **SIGTERM stays a trigger where the platform has it.** A node started by
   plain `erl` under an init system is stopped by SIGTERM, and that path is
   unchanged off Windows. `hird_stand:await/0` arms every trigger that
   applies — `triggers/0` decides from `os:type()` and the init argument
   — and any one of them ends the wait.

3. **Stdin is a trigger only when the launcher asks.** A node started
   without `-hird_stop stdin` never reads its standard input, so a
   redirected, absent, or interactive stdin cannot stop it by accident.
   Input before end of file is not a protocol: it is discarded.

### Alternatives considered

- **Forwarding `hird run`'s own stdin and stopping on its end of file.**
  Rejected: `hird run x < /dev/null` (any cron job) would stop at once.
- **Emulating SIGTERM on Windows with console control events.** Rejected:
  it needs `windows-sys`, targets a process group rather than a process,
  and reintroduces the platform split the decision exists to remove.
- **A control socket.** Rejected as far heavier than a pipe the launcher
  already has.

### Consequences

- `hird-cli` drops `nix`; `ctrlc` is a plain dependency; `hird run` has no
  platform branches. The one platform test in the runtime is `os:type()`
  in `triggers/0`.
- The BEAM CI job runs on Windows, macOS, and Linux; the runtime suite
  covers both triggers (the SIGTERM case off Windows), and the launcher's
  interrupt test stays Unix-only, since there is no portable way for a
  test to press Ctrl-C.
- A Hirð program cannot tell which trigger stopped it, by design.

---

## ADR-028: Actor stop path — handlers return a `Next<State>` outcome

**Date**: 2026-09-01
**Status**: Accepted

### Context

A v0.1 handler could only return the next state, so an actor had no way
to stop deliberately: the planner demo carried a `Shutdown` sentinel whose
handler returned the state unchanged, and the process lived until the tree
was torn down. A standing system needs deliberate child stop, and its
interplay with restart dispositions must respect ADR-021's boundary: a
deliberate stop is not a crash.

### Decision

1. **Handlers return a typed outcome.** The checker seeds a built-in sum,
   as if `type Next<a> = Continue(a) | Stop` had been declared: `Continue`
   carries the next state, `Stop` stops the actor. A handler's declared
   return type and body now check against `Next<State>` instead of the bare
   state; `init` still returns the state — an actor that cannot start is a
   start failure, not a stop. `Continue` and `Stop` are ordinary
   constructors (registered like `Bool`'s), so helpers can build and return
   outcomes and `match` over `Next` is exhaustiveness-checked with no
   special cases.

2. **`Stop` maps to `{stop, normal, State}`.** A generated callback clause
   hands the body's outcome and the incoming state (aliased in the clause
   head) to the runtime's `hird_actor:outcome/2`: `Continue(Next)` becomes
   `{noreply, Next}`, `Stop` becomes `{stop, normal, State}`. Exit reason
   `normal` is OTP's encoding of a deliberate stop, so the restart
   interplay needs no runtime of its own: a `transient` child stays
   stopped, a `permanent` one is restarted, a `temporary` one never
   restarts.

3. **`Stop` carries no reason.** A reasoned stop would grow into an error
   channel and blur ADR-021's crash-vs-outcome boundary; failure detail
   belongs on the audit stream or in a message, and abnormal ends are
   crashes.

### Alternatives considered

- **A `stop!` primitive (the `crash!` shape), keeping bare-state
  handlers.** Rejected: it hides a control-flow change inside an
  expression, while the outcome type puts the stop path in every handler's
  signature — and stopping is a return, not a divergence.
- **Emitting the outcome `case` inline in the callback clause.** Rejected:
  erlc's cannot-match analysis sees through `begin` blocks and nested
  cases, so any handler whose body visibly always continues — the common
  case — would warn on the unreachable `stop` clause. The runtime call is
  opaque to that analysis and keeps generated clauses one line.
- **A magic `Stop` sentinel value with handlers still typed as `State`.**
  Rejected: unification would have to special-case it everywhere, and the
  type would no longer say what a handler can do.

### Consequences

- Every existing handler changes: `= e` becomes `= Continue(e)`, and the
  declared return type becomes `Next<State>`. Accepted per the north star —
  break callers to get the right core shape.
- `Next`, `Continue`, and `Stop` are predeclared names; a user declaration
  may shadow them, exactly as `Bool`'s constructors behave.
- A call handler may stop too: replies are explicit `gen_server:reply`
  calls (ADR-020), so the outcome is uniform across call and cast clauses.
  Stopping without replying leaves the caller to its `request` timeout —
  the ADR-019 dropped-`ReplyTo` caveat, unchanged.
- The planner demo's `Shutdown` handler is `= Stop` and the child is
  `transient`; the stop is real and the tree leaves it stopped.

---

## ADR-029: Naming record shapes — structural type aliases, not nominal records

**Date**: 2026-09-02
**Status**: Accepted (decides the question ADR-015 clause 2 deferred)

### Context

A record shape cannot be named. A tool's argument record is spelled once in
the `tool` declaration and again in the signature of every function that
implements it:

```
tool Log : { level: String, message: String } → ()

fn demo_log(args: { level: String, message: String }) → () = ()
fn quiet_log(args: { level: String, message: String }) → () = ()
```

Actor state is positional for the same reason — `HeartState(Clock, Int, Int)`
— so every handler destructures three anonymous fields to reach one, and a
reader has to remember which `Int` is the period. ADR-015 met the gap when it
needed a *named structural record* for the derived invocation record, found
no form that was both named and record-shaped, and rejected adding one as a
side effect of tool work while calling it "a language feature in its own
right". This decision takes that feature on.

The type system today has exactly two kinds of type: structural records
(anonymous, keyed by label, closed) and nominal ADTs built from positional
constructors, with `opaque` on an ADT as the capability discipline (ADR-006,
ADR-010). Tool arguments and results must be wire-representable and serialise
as JSON objects (ADR-015, ADR-016). Any way of naming a record shape has to
say where it sits between those two kinds and what it does to the wire.

### Decision

1. **A `type alias` names a type; it is not a new type.**
   `type alias Name<params> = T` binds `Name` in the type namespace to the
   type expression `T`, and every use of `Name<args>` elaborates to `T` with
   the parameters substituted. An alias has no identity: two aliases of the
   same shape, or an alias and the shape written out, are the same type. Any
   type expression may be aliased — a record is the motivating case, tuples
   and function types come for free.

   ```
   type alias LogArgs = { level: String, message: String }
   type alias HeartState = { clock: Clock, period: Int, beats: Int }
   type alias Handler<a> = a → () ! {Tool<Log>}

   tool Log : LogArgs → ()
   fn demo_log(args: LogArgs) → () = ()
   ```

   The keyword pair `type alias` is chosen over reusing `type Name = T`
   because the latter is ambiguous with a nullary constructor list
   (`type Flag = Active`): the reader, and the parser, would have to decide
   from the shape of the right-hand side whether a nominal type or a name
   for a shape was meant. `alias` is a contextual keyword, like `opaque`.

2. **Nominal identity stays with ADTs.** There is no nominal record form.
   Where a type's identity matters — a capability that must not be forged, a
   message type, a wire type that must not unify with a look-alike — it is an
   ADT, opaque when its constructor must stay module-private. Records, named
   or not, are for shape. An alias therefore cannot be `opaque` (there is
   nothing to hide: the shape is the type), and `pub opaque type alias` is a
   compile error.

3. **Aliases are transparent to everything downstream.** Elaboration expands
   them, so unification, effect rows, exhaustiveness, the wire-representability
   check, the audit wire format, the IR, and codegen see the expanded type and
   change in no way. A `tool` whose arguments are an alias of a record
   serialises exactly as one written out. The IR carries expanded types and
   the pretty-printer prints them; alias-preserving display in diagnostics and
   tooling is a later refinement and is additive.

4. **Aliases are non-recursive and arity-checked.** An alias that mentions
   itself, directly or through other aliases, is a compile error — recursion
   is what ADTs are for. A parametric alias is applied at its declared arity,
   under the existing arity diagnostics. A module exports an alias with
   `pub type alias`; an importer sees the expansion, so the module interface
   needs no alias-specific entry beyond the name and its expansion.

5. **Record update is the alias's companion.** Naming the state shape only
   pays off if a handler can rebuild it without respelling every field:

   ```
   handle Beat, st ! {Tool<Log>, Schedule<HeartMsg>} =
     log({ message: "beat" });
     schedule(st.clock, self(), Beat, st.period);
     Continue({ beats: st.beats + 1, ..st }),
   ```

   A record literal may end in `..base`: the listed fields are taken from
   the literal and every other field from `base`, so a literal and an update
   are one construct, not two. The result has the type of `base`, which must
   resolve to a record type carrying every listed field (an unresolved base
   needs an annotation, as field access already requires — C0009; a field
   the base lacks is C0010). It cannot add or remove fields: records are
   closed. Exactly one base, in the last position; `{ ..base }` with no
   fields is an error, not a copy. It lowers to an Erlang map update, the
   encoding records already have. The `..` token is new to the lexer and is
   reserved for "the rest" — a later record pattern `{ clock, .. }` reuses
   it. This form is chosen over `{ base with f: v }` because it adds no
   contextual keyword, keeps one record construct, and pairs with the
   `label: value` literal the way Rust's does, where `with` pairs with the
   `label = value` records of OCaml and Elm.

### Alternatives considered

- **Nominal record types** (`type HeartState = { clock: Clock, … }` as a
  distinct type with field access and update). Rejected: it would be a second
  nominal mechanism beside ADTs and would need its own answers to opacity,
  module export, exhaustiveness over sums that contain records, and — the
  decisive point — its representation on the wire, the very question that
  made ADR-015 reject a constructor-wrapped invocation record. Everything a
  nominal record offers over an alias is identity, and ADTs already provide
  identity.
- **Record-bodied constructors**
  (`type HeartState = HeartState { clock: Clock, … }`). Reuses the
  constructor machinery and keeps identity, but names the fields of a nominal
  type without giving tools a name for a *structural* shape, so it leaves the
  argument-record duplication in place; and field access on a
  multi-constructor sum has no natural meaning. It remains an additive option
  on top of this decision if nominal records with named fields are ever
  wanted.
- **No new form.** Lambdas in `install` and `handle` arms are inferred from
  the tool signature, so the duplication can be avoided by convention.
  Rejected: named top-level handler functions are the readable form the demos
  use, actor state stays positional, and ADR-015's invocation record still
  has no surface form.

### Consequences

- The language keeps one structural and one nominal kind of type. An alias
  is a name, an ADT is an identity, and the rule for choosing is a sentence.
- Tool signatures and their handlers name a shape once. Actor state can be a
  record with field access and update; state encapsulation is unaffected,
  since the state value was already unreachable structurally (ADR-018).
- The wire format, the IR, codegen, and the effect graph do not change.
- A structurally identical record from elsewhere is accepted where an alias
  is expected. That is the trade-off of shape over identity; where it is not
  acceptable, the answer is an ADT.
- The derived invocation record of ADR-015 can become an ordinary exported
  alias when the standard library exists, with no migration of user code.
- Diagnostics may print the expanded shape where the source wrote an alias
  name; preserving the name is additive and deferred.
- ADR-009 is untouched: an alias declaration is a declaration, and a record
  literal with a `..base` is an expression form, not a block.

---

## ADR-030: Replay matches per process, by a run-stable process identity

**Date**: 2026-10-28
**Status**: Accepted (supersedes ADR-016 §3's single global match order;
extends ADR-016 §2's caller id and ADR-022 §2's call-site caller literal)

### Context

ADR-016 §3 matches a replay strict-sequentially against the log as one
sequence. That sequence is the order records reach the audit sink — the
order calls *complete*, across every process — while a replayed call is
matched when it *starts*, and returns at once. With two processes calling
tools concurrently the two orders differ: actor A starts a slow call,
actor B a fast one after it, the log reads B then A, and the replay offers
A first and diverges on a faithful recording. Two supervised instances of
one actor, one with a slow handler and one with a fast one, diverge this
way on nearly every replay.

Three routes were on the table: strict-sequential streams per caller, a
recorded start-order sequence number to match on, or replay restricted to
single-process programs. A start-order number moves the dependence from
latency to scheduling — which of two ready processes reaches the
dispatcher first is still the scheduler's choice — so it would pass most
runs and fail under load. Restricting replay gives up the flagship
programs, whose supervised actors call tools concurrently. That leaves
per-caller streams, and the question of what a caller is. The recorded
caller id names a code location (`Worker.handle_msg/Go`), shared by every
instance of an actor and by every process that runs a helper function, so
it cannot tell the two workers above apart. The process can, but a pid
differs from run to run.

### Decision

1. **Strict-sequential matching per process.** A log is split into one
   stream per process, each in log order. A call is matched against the
   next record of its own process's stream by ADR-016 §3's rule, otherwise
   unchanged: same tool and byte-identical args, the logged result —
   `ok` or `err` — returned, any mismatch a hard error carrying a
   structured divergence, and a log not read to the end a failed run. How
   the streams interleave is not matched. The pure core
   `(log, position, tool, args)` is unchanged; `position` is the log
   position of the stream's next record (the log's length once the stream
   is exhausted), and a divergence names the process. Keyed matching and
   live fall-through stay rejected: the process selects a stream, never a
   record.

2. **A process identity names how the program started the process**, so
   it is the same in every run:
   - `main` — the process running `main`;
   - `Sup/child` — the child `child` of supervisor `Sup`. A supervisor is a
     registered singleton (ADR-024) and its child ids are distinct. A
     restarted child keeps the identity, so its incarnations' calls form
     one stream, in order;
   - `Spawner/Actor#N` — the N-th `spawn` of `Actor` by the process named
     `Spawner`, counted from 1 per actor.

   Supervisor processes make no tool calls (`start_args` is pure), so they
   need no identity. Generated code names every process before its first
   tool call: the boot module names `main`; an actor's `start_link` takes
   the identity as its first argument and its `init` sets it before the
   init body runs; a child spec passes `"Sup/child"` as a literal; `spawn`
   takes the next `Spawner/Actor#N` from the runtime. A process no
   generated code started — a test harness — has no identity, and neither
   do the processes it spawns.

3. **The identity rides in `caller`, after `@`.** A recorded caller id is
   the call site's, `@`, and the calling process's identity:
   `"Worker.handle_msg/Go@WorkSup/slow"`. Wire decoders keep treating
   `caller` as an opaque string — the wire-format stability policy's
   sanctioned path for a new caller form — so `schema_version` stays `1`;
   replay is the one reader of the identity. A caller without `@` belongs
   to one anonymous stream, which is ADR-016's single sequence for logs
   written without identities, such as harness logs and the conformance
   goldens. A log recorded by a generated program before this decision
   carries no identities and no longer matches one; it is re-recorded.

4. **The identity is per-process state, set once.** ADR-022 §2 rejected
   process-dictionary context for the caller id because the call site is
   statically known at every dispatch site, so a literal is strictly
   better. An identity is not static: one function runs in many
   processes. Threading it explicitly would put it in every actor's state
   and every handler map, and thread spawn counts back out of every
   expression that spawns. It is therefore stored in the process
   dictionary — set once at process start from an explicit `start_link`
   argument, never changed — beside the per-actor spawn counters that
   `spawn` advances.

### Determinism argument

ADR-016 rejects keyed matching because replay must not guess. Per-process
streams guess nothing. Under ADR-005 semantics a process's tool calls are
a function of its start arguments, the tool results it receives, and the
messages it receives, in order. Replay supplies the recorded results. A
process that receives the same messages in the same order therefore makes
the recorded calls in the recorded order and matches its stream exactly;
the interleaving the sink happened to see across processes was never
something the program's behavior depended on.

Replay does not fix the order in which messages from independent senders
arrive. A process whose calls depend on that order can diverge from a
faithful recording — honestly, since it did make different calls. Messages
from one sender, or from senders on one causal chain, keep their order, so
those programs replay exactly. Recording message order would close the
remaining gap; it is a separate stream and not part of this decision.

### Alternatives considered

- **A new envelope field for the process.** Explicit, but a field a
  decoder must understand needs a `schema_version` bump, breaking every
  version-1 log and decoder for information ADR-015 already assigns to the
  caller ("caller identity"). A later envelope version may split them.
- **The existing caller id as the stream key.** Two instances of one actor
  share every call site, so the motivating race still diverges; it would
  also stop checking the order of one process's calls across call sites.
- **Parking an offer until its record heads the global log.** That
  replays the recorded completion order as a schedule, but a parked offer
  cannot tell a call that is yet to come from one that never will without
  detecting quiescence, which the BEAM does not offer.

### Consequences

- Concurrent supervised and spawned actors replay green whatever order
  their calls completed in when recorded.
- Every caller a generated program records gains its identity, and the
  planner golden log is re-recorded; its calls and their order are
  unchanged. Single-process programs replay exactly as before, and their
  divergence positions are unchanged.
- The replay essay's single axis of positions holds per process: a
  divergence at position K says the process it names made its own
  recorded calls before K, not how far the others had got.
- `hird_replay:offer` takes the offering process; actor `start_link`
  takes an identity first; a new runtime module, `hird_process`, holds the
  identity.
- The arrival order of messages from independent senders is the
  documented limit of replay's determinism.

---

## ADR-031: Erlang-bound externs, usable only as tool handlers

**Date**: 2026-11-02
**Status**: Accepted (gives ADR-023's "if FFI lands" its form; amends
ADR-023 §1's pure-handler rule and ADR-017's row-free match for extern
arms; an extern may also be the inner handler of a wrapper arm, whose
`next` applies §4's check, per ADR-032)

### Context

No Hirð program can reach a real service. An `extern fn` names no foreign
function and compiles to a stub that raises `{unbound_extern, Name}`.
Installed handlers must be pure Hirð functions (ADR-023 §1), and ADR-023
rejected a `--handlers <erlang-module>` flag, so the only way to bind a
tool to Erlang is `hird_handlers:install_handler/2`, called from Erlang.
Every tool in every demo is a mock, and the standard tools ADR-015 §4
lists (`llm_call`, `http_get`, `read_file`, …) cannot have real
implementations.

Whatever reaches Erlang must keep three promises the language makes. The
effect row is the checked list of what a function can do (ADR-021). Every
tool call is recorded, because every call site goes through the
dispatcher (ADR-022 §2). And a replay serves every tool result from the
log (ADR-016, ADR-030). A foreign function callable from Hirð code breaks
all three: it does I/O behind an empty row, the dispatcher never sees it,
and a replay runs it for real.

### Decision

1. **An extern names an Erlang function and is used only as a tool's
   handler.**

   ```
   extern module "files.erl"

   type FileError = Missing(String) | Unreadable(String)
   tool ReadFile : { path: String } → String ! {Exn<FileError>}

   extern fn erl_read_file(args: { path: String }) → String ! {Exn<FileError>}
     = "files":"read"

   fn main() → () ! {Install, …} =
     install { Tool<ReadFile> → erl_read_file } in run()
   ```

   The binding `= "module":"function"` is required (C0064); both names
   are plain Erlang atoms (a lowercase letter, then letters, digits, and
   `_`). An extern's name may appear only as the whole handler of a
   `Tool<…>` arm, in `install` or in `handle` (C0066). A call, a `let`,
   an argument, or a lambda body that mentions it is an error. The arm
   checks the extern's type against the tool's operation signature as it
   checks any handler (ADR-017, C0034), so a generic tool takes a generic
   extern. An extern cannot share a name with the function its tool
   declares (`read_file` above; C0017). The phrasebook convention is the
   tool function's name with an `erl_` prefix, which marks the foreign
   handler at the install site.

2. **The program declares its Erlang sources.** `extern module "path"`
   names a hand-written Erlang file, relative to the declaring `.hird`
   file's directory, with `/` separators and a `.erl` extension. The file
   name without the extension is the Erlang module. It must be a plain
   atom that does not start with `hird_`, which generated and runtime
   modules use, and a file declares each module once (C0065). A binding
   names only a module its own file declares (C0065), so every piece of
   foreign code a program runs is listed in its source. `hird build` reads
   each declared file and compiles it with the generated modules, through
   the same build cache and build driver. A missing or unreadable file and
   one module declared at two paths are build errors; the reserved prefix
   keeps a declared module from colliding with a generated one. The
   checker has no file system, so `hird check`, the LSP, and the MCP
   tools validate the declaration but not the file. Erlang libraries
   outside OTP are out of scope; OTP's applications are on the emulator's
   code path.

3. **An extern's row is at most one `Exn<E>`, and its tool must declare
   it.** Externs take an effect annotation. The row must be closed and
   contain nothing but a single `Exn<…>` entry (C0067): an Erlang
   function performs no Hirð effects, and its I/O is the tool effect it
   implements. An extern arm for `Tool<X>` requires `X`'s declared row to
   contain the extern's `Exn<E>` (C0068). The Erlang side raises the
   error as every handler does (ADR-022 §2, amended 2026-08-12):
   `throw({hird_exn, Error})` with `Error` a value of `E`. The dispatcher
   records it as an `err` result and rethrows it, and a replay rethrows
   the logged error. One error type matches the single `err` shape a
   tool's record has.

   This amends ADR-023 §1: an installed handler's row is closed and
   empty, or, for an extern, the one `Exn` its tool declares. Purity's
   argument survives. The error reaches the caller of the tool, whose row
   already holds that `Exn` through the tool's declared row (ADR-015 §1),
   so the install promises nothing about an eventual call site that the
   call site's row does not already say. It also amends ADR-017: rows are
   still not part of a handler's match, except that an extern arm's `Exn`
   is checked against the tool's row.

4. **The trust boundary is the audit record.** The checker cannot read
   Erlang, so an extern's declared type is a promise. The dispatcher
   already walks every live result against the tool's shapes, in the
   calling process, to encode its record (ADR-022 §2). A value that does
   not fit is a value that cannot be recorded. In that case the dispatcher
   raises `{handler_result, Tool, Mismatch}` before returning, or
   `{handler_error, Tool, Mismatch}` for a thrown error outside the
   tool's error type. That second case includes any `hird_exn` thrown
   under a tool that declares no `Exn`. An ill-typed value therefore
   never reaches Hirð code. The foreign call itself has happened; its
   record is not written, and the caller crashes (ADR-021). A live
   record's arguments come from checked Hirð code, so a record that fails
   to encode is attributed to the handler. The check covers every handler,
   including ones installed from Erlang with
   `hird_handlers:install_handler/2`. The encoder reports every
   shape/value mismatch as `unencodable`, as its contract states. Without
   an audit sink nothing is encoded, so nothing is checked: dispatch
   without a sink is unaudited (ADR-022) and now also unchecked. Every
   program `hird` builds starts its sink before `main`, and a replay calls
   no handler.

5. **Emission.** An extern compiles to a function at its type's emitted
   arity: the declared parameters, plus the trailing handler map when its
   row is non-empty (ADR-022 §1). It calls the bound function with the
   declared parameters, so `erl_read_file(Args, _Handlers) ->
   files:read(Args).` Arm normalisation is unchanged. The IR's extern
   carries its module and function, and the IR module lists its declared
   Erlang sources.

### Audit and replay argument

An extern runs only as a handler, and a handler runs only when the
dispatcher invokes it, inside `hird_tool_dispatch:call`. On a live run the
dispatcher records each foreign call (tool, args, and the `ok` or `err`
result) exactly as it records a mocked one, and no other path reaches the
Erlang function. On a replay the dispatcher consults only the replay
cursor and never resolves a handler (ADR-030), so the Erlang function is
not called and its result comes from the log, decoded against the tool's
shapes. A recorded run's foreign effects are therefore exactly the tool
calls in its log, and a replay contacts no service. ADR-030's determinism
argument needs nothing new: a foreign result is a tool result. The
Erlang code may keep state, spawn processes, or read the clock; the
program sees none of that except through results, which are recorded.
Erlang code that reaches back into the program, by sending messages to
its processes or calling generated functions, is outside this guarantee:
those effects are not tool calls and are not in the log.

### Relation to effectful installed handlers

A wrapper written in Hirð around an extern, such as a retry, a meter, or a
cache, is not expressible: the extern cannot be called, and an installed
handler cannot perform effects. That belongs to the open question of
effectful and stateful installed handlers. A decision there can let such a
handler call an extern without revisiting this one, because the extern
would still run only inside a dispatched tool call.

*Amended 2026-12-03*: ADR-032 decides that question. Hirð code still
cannot call an extern (C0066). Running only inside a dispatched call
preserves the audit and replay argument above, but not §4. The dispatcher
checks a result after the handler returns, so a Hirð wrapper that called
an extern would use the foreign value before the check.

ADR-032 adds a wrapper arm, `wrap(extern, wrapper)`. It gives the Hirð
wrapper a `next` that calls the extern and checks its result as §4 checks
a record, before the wrapper sees it. A meter, gate or fault injector over
a foreign handler is therefore written in Hirð, with state in the
runtime's resources, and §4 still holds.

### Alternatives considered

- **Externs callable anywhere, as with Gleam's `@external`.** The
  simplest binding, but the row of every caller lies, the call is never
  recorded, and a replay performs the I/O.
- **An Erlang install module named on the command line.** Rejected again
  for ADR-023's reasons: the wiring is outside the program and unchecked,
  and running a program needs two artifacts in two languages.
- **Sources found next to the program by module name.** No new
  declaration, but which files belong to the program would depend on
  what sits in its directory.
- **A command-line flag listing Erlang sources.** Explicit, but every
  invocation needs it, including the language servers.
- **Trusting the declared type.** Free at run time, but a bad value
  surfaces far from its cause: in a pattern match, or as an encoding
  failure that names neither the tool nor the handler.
- **A separate check in the emitted extern.** It names the extern, but it
  needs the merged type table outside the sink and walks every result a
  second time.
- **Errors as returned `{error, E}` values.** Indistinguishable from a
  two-field constructor (ADR-022 §2, amended 2026-08-12).

### Consequences

- A Hirð program can call real services, and every call is recorded and
  replays offline.
- Externs written before this decision gain a required binding, and a
  direct call to one is an error. They compiled to a stub that always
  crashed, so no working program changes behaviour.
- The checker gains C0064–C0068.
- The IR's extern `module` becomes a string beside a new `function`, and
  a module lists its `extern_modules`.
- Foreign code runs unsandboxed in the program's emulator. Rows bound what
  Hirð code does, not what the Erlang code does.

---

## ADR-032: Effectful tool handlers — declared errors and handler-only state

**Date**: 2026-12-03
**Status**: Accepted (replaces ADR-023 §1's purity rule and confines its
§3 to `main`'s process; bounds the handler rows ADR-017 leaves out of the
match, and the heads its arms may name; defers ADR-021 §1's handler form
for `Exn`; gives ADR-026's clock a handler-only read; answers ADR-031's
relation to effectful installed handlers, and lets a wrapper arm reach an
extern through a checked `next`)

### Context

ADR-023 §1 admits only pure installed handlers (C0051). A registry entry
runs later, in arbitrary processes, against whatever handler map the call
site carries, so the install's row can promise nothing about those sites.
ADR-031 §3 made one exception: the `Exn` an extern's tool declares. The
interceptors worth installing all keep state or perform effects: a meter,
a rate limiter, an approval gate and a fault injector. None of them can be
written in Hirð today. Checked against the current compiler:

- **No state.** `Clock` is the only built-in capability, and `hird_clock`
  exports `real/0` and `schedule/4`. There is no counter or table, and
  nothing reads the time.
- **No domain error from Hirð.** Only Erlang raises an `Exn`, by throwing
  `{hird_exn, E}`. In Hirð, `raise(Denied(s))` is an unbound name (C0003).
  The dispatcher already records a thrown error as an `err` result, so
  the path exists, but Hirð code cannot reach it.
- **No effects.** C0051 rejects every effect in an installed handler: a
  nested `Tool<Log>`, a `Send` to an approval actor, and a `schedule`
  through a captured clock.
- **No reach.** A wrapper cannot call the extern it wraps (C0066). A
  wrapper that calls the tool it handles resolves back to itself. In
  production a tool's handler is an extern, so no interceptor over a real
  tool can be written in Hirð: a meter would wrap only a mock.
- **What already works.** An install arm may be a lambda that captures a
  value, a `Clock` included. The emitted registry fun closes over the
  value, and a spawned actor's call resolves through it.

`handle` blocks already admit effectful tool handlers. They show two things
an effectful handler must not do, and two ways a row can lose an effect
that still happens:

- **Nested dispatch breaks replay.** Take a `handle` arm for `Tool<Fetch>`
  whose handler logs through `Tool<Log>`. It records `Log` and then
  `Fetch`, because a record is written when its call completes. A replay
  of that faithful recording offers `Fetch`, finds `Log`, and fails with
  `tool_mismatch` at position 0. The replay serves the outer call and never
  runs its handler, so nothing can ever match the inner record.
- **A handler's own effects are checked at one site and resolved at
  another.** The checker charges a `handle` arm's own effects to its
  block: they join the block's row and must be discharged outside it.
  Koka types handlers the same way: in its handler judgment, "ε represents
  the effects to be handled by outer handlers" (Xie, Cong and Leijen,
  *First-class Names for Effect Handlers*, MSR-TR-2021-10, §3.2). Hirð's
  dispatcher instead passes the handler the call site's map (ADR-022 §1).
  Consider `handle { Tool<Fetch> → real } in handle { Tool<Fetch> → metered }
  in …`, where `metered` calls `fetch`. It type-checks, with the inner call
  charged to `real`. At run time the call site's map sends that call back to
  `metered`, so the program never terminates and records nothing.
- **A `handle` inside a handler hides a dispatch from the handler's row.**
  Take an installed `Tool<Llm>` handler whose body wraps a `log` call in
  `handle { Tool<Log> → quiet }`. Its row is empty, so C0051 accepts it.
  Called from a spawned actor, it records `Log` and then `Llm`, and the
  replay fails with `replay_divergence` at position 0. A wrapper that
  handles its own tool the same way records two `Llm` calls. Its replay
  serves the inner record to the outer call and ends `replay_incomplete`.
- **An arm can discharge a head that nothing handles.** A `handle` arm may
  name any effect head, built-in ones included, and the checker subtracts
  it from the body's row. Only tool arms are ever invoked. So a `main`
  declared pure can `install` under `handle { Install → … }`, and the same
  holds for `Clock`, `Spawn`, `Send` and `Exn<E>`. An `Exn` arm is emitted
  into the handler map, but no code reads it, so a raised error still ends
  the process.

Koka keeps the two sites together by scope. A named handler's name is tied
to a rank-2 scope variable, so it cannot escape its handler. The unscoped
variant instead raises an exception at run time when no handler is found.
A registry entry is unscoped by design, because supervisors start and
restart actors from static specs (ADR-020 §6). So no handler in scope at an
install covers that entry's uses. Only the runtime outlives every use.

**Cost.** `install` lowers to `hird_handlers:with_handlers/2`. That is a
persistent_term put per key and, on restore, an erase or a put back. An
`install` in an actor's handler runs on every message: the actor compiles
to `with_handlers` inside its `handle_cast` clause. OTP 28's persistent_term
documentation says: "When a (complex) term is deleted (using `erase/1`) or
replaced by another (using `put/2`), a global garbage collection is
initiated", and "All processes in the system will be scheduled to run a
scan of their heaps for the term that has been deleted". It also says that
updating or deleting a term "will trigger a global GC if the term does not
fit in one machine word". A handler fun never fits in one word.

`erase/1` returns as soon as the scan is initiated. The literal-area
collector then visits every process, for one released term at a time. So
the cost that grows with the process count is the drain after the caller
returns, not the caller's own time. The figures below are per install of
one fresh key. They were taken on OTP 28 with 32 schedulers on a shared,
loaded host, as the median of 5 interleaved rounds of 100, over two passes:

```text
idle processes   caller          until drained    scheduler-busy
            10   0.68–0.69 ms    1.5 ms           1.6 ms
         1 000   0.71–0.73 ms    2.4 ms           4.1 ms
        10 000   0.42–1.30 ms    4.9–10.8 ms      13–26 ms
       100 000   0.58–0.92 ms    43–78 ms         144–218 ms
```

The same cycle costs 0.6–1.4 µs on an ETS table with `read_concurrency`
and under 0.6 µs as a threaded-map merge, at every size. The following
command reproduces the caller and drain columns from a clean checkout. It
uses only the committed runtime; `<dir>` is any scratch directory:

```sh
erlc -o <dir> runtime/hird_handlers.erl && erl -noshell -pa <dir> -eval '
  [C] = [P || P <- processes(), process_info(P, initial_call) =:=
         {initial_call, {erts_literal_area_collector, start, 0}}],
  Drain = fun D() -> R = make_ref(), C ! {get_status, R, self()},
            receive {R, idle} -> ok; {R, working} -> D() end end,
  [begin
     Ps = [spawn(fun() -> S = lists:seq(1, 100), receive _ -> S end end)
           || _ <- lists:seq(1, N)],
     Drain(), K = make_ref(), T0 = erlang:monotonic_time(microsecond),
     [hird_handlers:with_handlers([{{tool, {K, I}}, fun(A, _) -> {K, A} end}],
                                  fun() -> ok end) || I <- lists:seq(1, 100)],
     T1 = erlang:monotonic_time(microsecond), Drain(),
     T2 = erlang:monotonic_time(microsecond),
     [exit(P, kill) || P <- Ps],
     io:format("~7b processes: ~8.1f us caller, ~8.1f us drained per install~n",
               [N, (T1 - T0) / 100, (T2 - T0) / 100])
   end || N <- [10, 1000, 10000, 100000]],
  halt().'
```

Two runs of that command drained 0.74–1.5 ms per install at 10 processes
and 56–66 ms at 100 000. `runtime/bench/bench.sh install` times only the
caller's side of a replace. It cannot show the drain.

Every dispatch that resolves through the registry reads it once. The
figures below are per read of an installed handler that captures a ref and
a 64-byte binary, as the median of 5 interleaved rounds, over two passes:

```text
store                                  1 reader     32 readers
persistent_term (lookup_handler/1)     30–65 ns     82–83 ns
ETS, read_concurrency                  89–183 ns    216–232 ns
threaded map (maps:find/2)             21–50 ns     62–65 ns
```

These figures need compiled loops. They come from a scenario on the runtime
bench kit that is not committed.

The restore also races. In five runs, eight processes each ran 2 000
`with_handlers` scopes on one key. In each run's 16 000 lookups, a lookup
saw another process's handler 1–5 times and found no handler 0–1 times.
In four of the five runs an entry was still installed after every scope had
ended. A restore had put back a handler it saved while another scope was
open. Two Hirð actors installing around 3 000 calls each did not hit the
race in three runs. ADR-023 §3 accepted the race "where installation
happens at startup and test setup", but nothing enforces that.

A guard against dispatch inside a handler costs a dictionary read, a write
and an erase on each live dispatch. Timed alone around a fun call, those
took 43–44 ns. A copy of the dispatcher with the guard was timed against
the committed one on a registry-resolved dispatch with no audit sink, the
cheapest kind. Over two runs of 15 paired, interleaved rounds of 200 000
calls, the dispatch took 1.90–1.92 µs, and the guard added a median of
84–93 ns (quartiles 64–96 ns). That is about 4%. Most of a dispatch here
is the timestamp's clock read. A dispatch with a sink also encodes and
sends its record, so the guard's share is smaller. `lookup_handler/1` is
untouched, so lookup is no slower. These figures, like the lookup table,
come from uncommitted code.

A Hirð wrapper around an extern can only be safe if the extern's result
is checked before the wrapper uses it. That is one more check per call,
on top of the record's. An Erlang prototype checked the result by encoding
a whole `Llm` record, which took about 6.1 µs per call (7 rounds of
200 000). That bounds the extra cost. Checking the result alone does
less. A generic tool's result can only be checked at the call site's type
arguments, which a handler never receives today. Passing them to a wrapped
entry needs the dispatcher to tell that entry apart from a plain one, by
arity. Timed the same way as the guard, the arity test changed a dispatch
by a median of 1–3 ns, with quartiles on both sides of zero.

### Decision

1. **A tool handler's row holds the tool's declared error and handler-only
   effects, nothing else.** This applies to every `Tool<X>` arm, in
   `install` and in `handle`. The handler's row must be closed. Each entry
   must be an `Exn<E>` that `X` declares, or a handler-only effect
   (rule 3). C0051 covers every tool arm and says so.

   C0051 still rejects `Tool<…>`, `Send`, `Await`, `Spawn`, `Schedule`,
   `Install`, `Supervise`, `Stand`, `Clock` and user-declared heads. An
   extern's row stays as ADR-031 §3 bounds it.

   A tool arm's handler-only effects do not join its block's row. Its
   `Exn` already reaches every caller through the tool's declared row
   (ADR-015 §1). So a tool arm adds nothing to its block's row beyond the
   effects of evaluating the handler expression itself.

   Non-tool arms are unchanged apart from rule 6, since no emitted code
   invokes them. This rule replaces ADR-023 §1's purity rule and ADR-031
   §3's statement of it. For tool arms, it also replaces ADR-017's "handler
   effects join the block's row".

2. **`raise(e)` raises a domain error.** `raise` is a contextual keyword
   form, typed `∀a. (E) → a` with row `{Exn<E>}`. This reuses the
   fresh-result encoding of `crash!` (ADR-021 §3). It lowers to
   `erlang:throw({hird_exn, E})`, the form ADR-022 §2 froze for it. When a
   tool handler raises, the dispatcher records an `err` result and rethrows
   it. There is no handling form yet (rule 6). A raised error that nothing
   catches ends the process, just as an error thrown by an Erlang handler
   does today.

3. **Handler-only effects, and the first resources behind them.** A
   handler-only effect is a checker-known head whose operations are
   runtime calls that read no handler map. It may be performed only inside
   a dispatched tool call. A handler-only head is an error (a new code) in
   the row of `main`, of an actor's `init` or handler, or of a supervisor
   child's `start_args`. Every Hirð evaluation starts at one of these, or
   inside a handler the dispatcher invoked. Rows propagate from callee to
   caller, and rule 6 keeps an arm from discharging a handler-only head.
   So a handler-only effect is reached only through a tool arm.

   The resources are ADR-006 opaque capabilities, built in like `Clock`
   and kept off the wire by C0032:

   - **`Counter`.** `counter()` creates a counter at zero and carries the
     ordinary bare effect `Counter`, following the `clock()` precedent.
     `tally(c, n)` adds `n` and returns the new value, so `tally(c, 0)`
     reads it. `compare_and_set(c, old, new)` stores `new` if the counter
     holds `old`, and returns whether it did. Both carry the handler-only
     head `Tally`. The runtime holds a counter in one signed 64-bit
     `atomics` slot.
   - **`now(clock)`.** It reads wall-clock milliseconds through a `Clock`
     and carries the handler-only head `Now`. Program code still cannot
     read the time. A process that needs the time gets it from a tool,
     which records it.
   - **An approval gate.** The gate is a rendezvous. One operation parks
     the calling handler until another answers its ticket. A second parks
     until a request is pending, and a third answers. Its operations are
     handler-only. Its surface is fixed when it is built.

   A handler obtains its resources by capture at the install site, for
   example `Tool<Fetch> → \a -> flaky(calls, mock_fetch, a)`. Capture
   compiles today. Resources need no new arm form and no extra handler
   parameter, and ADR-017's signature match is unchanged. Rule 5's wrapper
   arm exists to reach the wrapped handler, not a resource.

4. **`install` runs only in `main`'s process.** `Install` in the row of an
   actor's `init` or handler is an error (a new code). The check is on the
   row, so it also catches a helper that installs, which a lexical check
   like C0054's would miss. Rule 1 already keeps `Install` out of tool
   handlers, and `start_args` are pure except for `Clock`. So every
   `with_handlers` runs in the process that runs `main`. Scopes in one
   process nest, so each restore puts back what its own scope replaced, and
   the race above cannot occur. The registry stays in persistent_term, and
   dispatch reads it as before.

5. **A wrapper arm reaches a foreign handler through a checked `next`.**
   `wrap(inner, wrapper)` is a contextual keyword form. It is legal only as
   the whole handler of a `Tool<X>` arm, in `install` or in `handle`.

   - `inner` is any handler the arm could hold alone: an extern
     (ADR-031) or a Hirð function.
   - `wrapper` takes `next` and the arguments. It has type
     `(A → R ! ρ) → A → R ! ρ′`, where `A → R` is X's operation and ρ is
     `inner`'s row.
   - Rule 1 bounds ρ′ once ρ is instantiated, and C0034 covers the
     wrapper's type.

   At run time the dispatcher calls `wrapper(next, args)`, and `next`
   calls `inner`. The arm compiles to a handler entry that also takes the
   call site's type arguments, which a plain entry never receives. The
   dispatcher tells the two kinds of entry apart by arity and passes the
   type arguments to a wrapped one. So `next` checks a generic tool's
   result at the call's own types. The registry accepts both kinds of
   entry.

   - **The check.** Before `next` returns an extern's result, it checks
     the result against X's result shape, as ADR-031 §4 checks a record,
     and under the same condition: an audit sink is running. A
     result that does not fit raises `{handler_result, X, Mismatch}`, so
     the wrapper never sees a foreign value unchecked. The dispatcher
     checks a result only after its handler returns. A Hirð wrapper that
     called an extern itself would use the foreign value first, so C0066
     still rejects every other use of an extern.
   - **Errors.** An error raised by `inner` passes through `next`
     untouched. The outer dispatch then checks and records it.
   - **Not a dispatch.** `next` writes no record, and rule 7 does not
     refuse it. The record shows the call as the program made it and the
     result as the program received it.
   - **No escape.** `next` cannot outlive the call. The wrapper's result
     has a wire type, which C0032 keeps free of functions, and nothing a
     handler may perform can store a function.

   So Hirð code reaches foreign code only through a dispatch, or through
   `next` inside one.

6. **Arms name only tools and user-declared effects.** A `handle` or
   `install` arm whose head is checker-known is an error (a new code).
   That covers `Clock`, `Install`, `Supervise`, `Stand`, `Spawn`, `Send`,
   `Await`, `Schedule`, `Exn` and the handler-only heads. No emitted code
   invokes such an arm, so it would only subtract from the row an effect
   that still happens. A user-declared head names no operation, so its arm
   stays legal. ADR-021 §1 names an effect handler as one way to handle a
   domain error. An `Exn` arm can return once the runtime catches a raised
   error, and that handling form is a decision of its own. Rule 5 relies
   on a wrapper being unable to catch an error raised through `next`. So
   such a form must check a foreign error against the tool's error shape
   before a wrapper can see it.

7. **The dispatcher refuses a dispatch inside a handler.** While a handler
   runs, the dispatcher keeps the tool's name in the calling process's
   dictionary. A dispatch that finds a name there fails with
   `{nested_dispatch, Outer, Inner}` before it resolves a handler or writes
   a record. Rule 1 rejects the nesting a handler's row shows. This rule
   catches two cases the checker cannot see: nesting that a `handle`
   inside the handler hides from its row, and nesting in a handler
   installed from Erlang. It sees one process only. An Erlang handler that
   messages another process, which then dispatches, stays outside the
   guarantee, as ADR-031 says. The guard adds about 45–90 ns to a dispatch
   and leaves lookup unchanged (Context).

### Soundness, audit and replay argument

The argument rests on two properties of one process P. The first is the
invariant:

> For every expression `e` that P evaluates, each effect P performs while
> evaluating `e` is either in row(`e`), or is handler-only and performed by
> the handler of a tool call that `e` dispatches, between the dispatcher
> resolving that handler and recording its result.

The record a dispatch writes belongs to the runtime and is in no row, as
before.

The second is non-interference:

> No Hirð code, in any process, observes a handler-only effect except
> through a tool result that the dispatcher recorded.

*The invariant.* By rule 1, a tool handler's own row holds only two kinds
of entry. One is a declared `Exn`, which row(`e`) already holds, because a
call to the tool adds the tool's declared row. An arm subtracts only
`Tool<X>`. The other is a handler-only effect. By rule 3,
handler-only effects are never in a root's row. Every callee's row reaches
a root, so a handler-only effect can only be performed inside a dispatched
handler.

An effect leaves a row only through an arm. By rule 6, an arm names a tool
or a user-declared head. A user-declared head has no operation to perform.
A tool arm's effect is a dispatch, which rule 7 refuses inside a handler.
So an arm hides no effect that its handler's row should show.

A wrapper arm adds nothing to this. Rule 1 bounds the wrapper's row.
`next`'s row is `inner`'s, which rule 1 or ADR-031 §3 bounds. What an
extern does in Erlang is the tool's own work, as it is for an unwrapped
extern. It happens only inside the dispatched call, because `next` cannot
outlive that call.

No admitted handler effect reads a handler map: a raise is a throw, and a
resource operation is a runtime call. So a handler means the same at every
call site, and the install's row has nothing left to promise about those
sites. That is the obligation ADR-023 §1 could not discharge for arbitrary
rows. A registry entry outlives every lexical scope and crosses processes.
The only party whose extent covers all of its uses is the runtime, and
under these rules the runtime discharges every effect a handler performs.

*Non-interference.* A resource is opaque, and its only operations are
handler-only. C0032 keeps it out of every tool signature, so it is never
part of a recorded value. Some processes hold a resource without being
inside a handler, such as an actor sent a counter in a message. Such a
process cannot operate the resource. So the state a handler keeps, and the
time it reads, reach Hirð code only as values that handlers return, and
the dispatcher records each of those values.

Timing is outside this property. A handler that parks, or is slow, delays
its caller in a live run, while a replay serves the result at once. A
program that races such a call against a `request` timeout or a scheduled
message can therefore take a different path on replay. Every slow handler
already has this property.

*ADR-031's three promises.*

- **Rows are honest.** This is the invariant.
- **Every tool call is recorded.** A tool call happens only at a
  `Tool<…>` call site, and every such site emits a dispatch (ADR-022 §2).
  Rule 1 keeps `Tool<…>` out of handler rows, and rule 7 refuses the
  dispatches that a `handle` inside a handler hides. So no dispatch inside
  a handler writes a record. Each other dispatch writes one record: `ok`,
  or `err` for a raise. A wrapper arm's `next` is part of its tool call,
  not another call. A handler that crashes is not recorded; see
  Consequences.
- **A replay serves every tool result from the log and runs no handler.**
  The replayed dispatch never resolves a handler (ADR-030). By
  non-interference, skipping a handler removes only effects that no Hirð
  code observes except through results, and the log supplies the results.
  Each process therefore receives its recorded results and, by ADR-030's
  argument, makes its recorded calls. Nested records, which a skipped
  handler could never reproduce, no longer arise. Skipping a wrapper also
  skips its `next` and the extern behind it.

*ADR-031 §4.* A foreign value reaches Hirð code only after the tool's
shapes accept it. That happens through the dispatcher's check on a
handler's result, or through `next`'s check on a wrapped extern's result.
Both checks run while an audit sink runs, and every program `hird` builds
starts one.

*Counterexamples.* Each case below was written as a Hirð program and run.
Where today's checker already rejects the program, the Erlang handler it
would compile to was installed into the registry and run instead.

- A handler that logs through `Tool<Log>`, a nested dispatch, is rejected
  by rule 1. Under today's `handle`, its replay fails with `tool_mismatch`.
- A handler that messages an approval actor, which then logs, is rejected
  by rule 1. When run, the approver's record is never produced on replay,
  and the replay fails with `replay_incomplete`.
- A handler that schedules a message through a captured clock is rejected
  by rule 1, because `Schedule` is not handler-only.
- A wrapper that calls the tool it handles is rejected by rule 1. Under
  today's `handle`, it loops.
- A wrapper that calls its extern directly is still rejected (C0066).
  Written as a wrapper arm, the same wrapper gets a checked `next`. In the
  prototype, an extern that returned a binary for an `Int` field crashed
  inside `next` with `handler_result`. The meter that wrapped it still
  read zero.
- A handler that hides a nested `log` or `llm` call behind its own
  `handle` checks today, and its replay fails, as Context shows. Rule 7
  refuses it. A copy of the dispatcher with the guard crashed both cases
  live with `nested_dispatch`, and wrote no record.
- A `handle` arm for `Install`, `Clock`, `Spawn`, `Send` or `Exn<E>`
  checks today and removes the head from a pure `main`'s row. Rule 6
  rejects it.
- Program code that reads a counter which handlers tally is rejected by
  rule 3. When run, the counter held 10 tokens after the live run and 0
  after the replay, while the recorded `Usage` result was 10 in both.
- An install in a helper that an actor calls is rejected by rule 4, which
  checks rows.
- A fault injected as a crash is not recorded; see Consequences.
- A fault, a denial or a rate limit that raises the tool's declared `Exn`
  becomes an `err` record. Its replay is identical: the same records, the
  same crash reasons, and no divergence.

A prototype installed handlers into the registry from Erlang, under
generated actors. The handlers did only what these rules admit, except
that the throttle slept:

- a meter that tallied tokens from a spawned actor's calls;
- a gate that parked an agent until an approver actor answered. The
  approver learned of the request only through its own tool calls;
- a rate limiter that read the time and a counter, and claimed the slot
  with a compare-and-set. It raised `TooSoon`, carrying the measured gap,
  for a call that came 2 ms after the last. The replay served that gap
  from the log;
- a throttle that slept to space calls 50 ms apart. These rules add no
  sleep; see Alternatives;
- a fault raised on the second call of a supervised worker;
- a wrapper arm: the meter wrapped around an Erlang stand-in for an
  extern, through a `next` that checked each result. The program's three
  `llm` calls reached the extern and tallied 10 tokens, under a dispatcher
  carrying rule 7's guard, which `next` did not trip;
- a wrapper arm over the generic `Echo<t>`, called at `String` and then
  at `Int`. An extern that always answered a binary passed `next`'s check
  at `String` and failed it at `Int`, with `handler_result`. The wrapper
  had counted only the first call.

Each recorded run replayed without divergence and ran no handler and no
extern. The meter stayed at zero and the gate was never touched. The
recorded usage, approval, gap, timing and fault were all served from the
log.

### Alternatives considered

- **Route (a) as posed: closed, non-empty rows discharged by
  runtime-provided base handlers.** Rule 3 keeps one part of it: the
  runtime discharges a handler's effects. Two parts are rejected.
  Discharging through a base handler map is the call-site resolution that
  made the wrapper loop. Admitting `Tool<…>` or `Send` breaks replay, as
  the counterexamples show.
- **Route (b) as posed: capability resources passed into handlers at
  install time.** Resources and capture are kept. Two parts are rejected.
  A parameter or arm form to pass resources is unnecessary, because
  capture already passes them. Operations that program code may use are
  unsafe, because a read outside a dispatched call returns a different
  value on replay.
- **Route (c): Erlang-level middleware in `hird_handlers`.** Rejected as a
  mechanism. Middleware has no rows and no checker, so nothing rejects one
  that dispatches a nested call or messages a program process. Both run
  today from Erlang, and both fail to replay. An Erlang interceptor already
  has a recorded home: an extern used as the tool's handler (ADR-031). A
  second, unchecked path would add risk and no reach.
- **Recording nested calls and consuming them with the outer call on
  replay.** Nesting would have to ride in the record, which is a
  `schema_version` change. A replay would also have to emit records it
  never offered.
- **Recording handler crashes.** A third result tag would also change the
  wire format. That is a separate decision.
- **An ETS registry.** It makes the install cost flat. But every
  registry-resolved dispatch would read about three times slower and copy
  the handler out of the table. Rule 7 adds a similar amount to each
  dispatch, but it buys a guarantee that nothing else provides at that
  price. ETS would only buy relief from a cost that rule 4 already
  confines.
- **Scoped installs as threaded maps.** This is the cheapest store. But a
  map never crosses `spawn` (ADR-020 §6), and reaching spawned actors is
  the reason `install` exists.
- **A lexical confinement check, as C0054 does for `stand`.** It misses a
  helper that installs.
- **Keeping externs handlers only, with foreign wrappers written in
  Erlang.** Every interceptor over a real tool would then sit outside the
  checker. The same meter would also be written twice: once in Hirð for
  mocks, and once in Erlang for production.
- **Calling externs from any Hirð code in a handler, checked at the
  call.** The extern's own shapes would have to join the signature table,
  and foreign calls could appear anywhere in a handler's code. The wrapper
  arm confines them to one `next`, which is checked against the tool's
  shapes, which are already in the table.
- **A row head on every `handle` with a tool arm, instead of rule 7.** It
  would catch a hidden nested dispatch at compile time, the way `Install`
  marks an install. But every program that mocks a tool would carry the
  head in its rows, for a shape that matters only inside a handler. It
  would also miss handlers installed from Erlang. Rule 7 covers both, for
  about 45–90 ns per dispatch. This head is the option with no run-time
  cost.
- **A handler-only wait.** The prototype's throttle slept and replayed
  cleanly, so a wait would be sound. But a limiter that rejects meets the
  need, and a wait can be added later. The gate parks because it waits on
  another process's recorded tool call. A wait on the clock alone would
  only delay.

### Consequences

- The four interceptors can be written in Hirð, over mocks and over real
  tools alike. Each takes the handler it wraps as `next`. The row tail `r`
  lets one wrapper take a pure mock or an extern that raises:

  ```
  fn metered(spent: Counter, next: LlmArgs → LlmReply ! {r}, a: LlmArgs)
    → LlmReply ! {Tally, r} =
    let out = next(a) in
    let _ = tally(spent, out.tokens) in
    out

  fn spaced(clock: Clock, last: Counter, next: DeployArgs → String ! {r},
    a: DeployArgs) → String ! {Tally, Now, Exn<DeployError>, r} =
    let t = now(clock) in
    let prev = tally(last, 0) in
    if t - prev >= 1000 && compare_and_set(last, prev, t) then next(a)
    else raise(TooSoon(a.service))

  fn flaky(calls: Counter, next: FetchArgs → Int ! {r}, a: FetchArgs)
    → Int ! {Tally, Exn<FetchError>, r} =
    if tally(calls, 1) == 2 then raise(Fault("injected on call 2"))
    else next(a)
  ```

  `main` creates the resources and installs the wrappers. Staging and
  production differ only in the inner handler:

  ```
  let spent = counter() in
  install { Tool<Llm> → wrap(mock_llm, \next a -> metered(spent, next, a)) }
  in run_agents()

  install { Tool<Llm> → wrap(erl_llm, \next a -> metered(spent, next, a)) }
  in run_agents()
  ```

  An approval gate parks its handler on the gate and raises `Denied` on a
  refusal. The approver is an ordinary actor, which takes requests and
  answers them through two tools whose handlers operate the gate.
- A wrapper may call `next` zero, one or more times. A cache or a denial
  skips the extern, and a retry calls it again. The record counts the
  program's calls, not the extern's. Retrying after a raised error awaits
  a handling form (rule 6).
- A wrapper over a generic tool cannot read the fields of its result,
  whose type is a parameter. A meter over `LLMCall<t>` counts calls or
  tallies its arguments. Metering tokens needs a tool whose reply type
  carries them.
- Some existing code breaks. Tool arms in `handle` whose handlers perform
  any effect other than a declared `Exn` are now rejected. That covers the
  checker's `audit_sink.hird` fixture, whose wrapper calls the tool it
  handles and would loop if run. It also covers one inference test and two
  emitter tests whose `Tool<Repo>` handler carries a user effect. No demo
  and no program that the test suite runs is affected. With rule 7's guard
  and wrapped-entry dispatch in place, the runtime's eunit suite passed
  124 of 124, and `demo/real_tool` wrote the same records. `install` in an
  actor becomes an error, and so does an arm that names a checker-known
  head, which no code in the repository has.
- `spaced` admits a call only if it claims the slot. A rejected call leaves
  the slot alone, so a caller that keeps trying early is admitted once the
  window has passed.
- The checker gains three codes. C0051 widens, and C0034 and C0066 learn
  the wrapper arm. The parser gains the contextual forms `raise`,
  `counter`, `tally`, `compare_and_set`, `now` and `wrap`. The runtime
  gains:
  - a counter module;
  - `hird_clock`'s read;
  - the dispatcher's guard;
  - a check-only walk of a result against a tool's shapes, which `next`
    uses.
- A raised error ends the process that does not catch it. In a gen_server
  callback the throw surfaces as `bad_return_value`. Under supervision this
  is how fault injection works. A recoverable denial awaits a handling form.
- A tool that declares several `Exn`s has no `err` wire shape yet. A
  handler that raises therefore needs a tool that declares exactly one.
- Handler crashes are not recorded, so a replay does not reproduce them. A
  supervised actor absorbs the resulting divergence by restarting. In the
  prototype, a fault injected as a crash replayed as a
  `replay_divergence`, the supervisor restarted the worker, and the run
  still exited 0. Faults are therefore injected by raising.
- A program that checks can now fail in a live run with
  `nested_dispatch`. Like any handler crash, that failure is not recorded.
- The install cost is confined, not removed. `main`'s installs still start
  one global scan per key on each replace and each restore. A `main` that
  re-installs while its trees are up pays that scan every time.
- Counters are signed 64-bit integers and wrap on overflow.

---

## Open Decision Slots

The following decisions are tracked as open tickets and will be documented here
when resolved:

_None currently open. OD1 (crash-vs-error boundary) resolved in ADR-021._
