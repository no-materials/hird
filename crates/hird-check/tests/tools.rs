// Copyright 2026 the Hird Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

#![expect(missing_docs, reason = "test suite")]

use std::fmt::Write;

use hird_ast::{AstNode, SourceFile};
use hird_check::Severity;

/// Parses, checks, and renders `source` as resolved top-level bindings,
/// derived invocation records, and diagnostics.
fn check_str(source: &str) -> String {
    let parsed = hird_parse::parse(source, 0);
    assert!(
        parsed.is_ok(),
        "test source has parse errors: {:?}",
        parsed.diagnostics()
    );
    let file = SourceFile::cast(parsed.syntax().clone()).expect("root is a source file");
    let checked = hird_check::check(&file, 0);
    let mut out = String::new();
    for (name, ty) in &checked.bindings {
        writeln!(out, "{name} : {}", ty.normalized()).unwrap();
    }
    for (name, ty) in &checked.invocation_records {
        writeln!(out, "record {name} : {}", ty.normalized()).unwrap();
    }
    for diag in &checked.diagnostics {
        let severity = match diag.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        writeln!(
            out,
            "{severity}[{:?}] {}..{}: {}",
            diag.code, diag.span.start, diag.span.end, diag.message
        )
        .unwrap();
    }
    out
}

// ── declarations ────────────────────────────────────────────────

/// The checker-known heads are built in: a row names `Tool<…>` with no
/// `effect` declaration in the module.
#[test]
fn builtin_effect_heads_need_no_declaration() {
    insta::assert_snapshot!(check_str(
        "tool Say : { message: String } -> ()\n\
         fn main() -> () ! {Tool<Say>} = say({ message: \"hi\" })"
    ));
}

/// Declaring a built-in head is redundant: it warns and is otherwise ignored,
/// so the program still checks and the built-in arity stands.
#[test]
fn redeclaring_builtin_effect_warns() {
    insta::assert_snapshot!(check_str(
        "effect Tool<t>\n\
         effect Send<a, b>\n\
         tool Say : { message: String } -> ()\n\
         fn main() -> () ! {Tool<Say>} = say({ message: \"hi\" })"
    ));
}

/// A tool declaration binds a `snake_case` function whose row carries
/// `Tool<Name>` and derives a `{ tool, args, result, timestamp, caller }`
/// invocation record under the generated `NameInvocation` name.
#[test]
fn tool_declares_function_and_record() {
    insta::assert_snapshot!(check_str(
        "type Path = Path(String)\n\
         type RepoState = RepoState(String)\n\
         tool ReadRepo : { path: Path } -> RepoState"
    ));
}

/// A generic tool binds its type parameters in a closed scope and
/// generalises; the trailing row unions with the tool's own effect.
#[test]
fn generic_tool_generalises_with_trailing_row() {
    insta::assert_snapshot!(check_str(
        "type Prompt = Prompt(String)\n\
         type ParseError = ParseError(String)\n\
         tool LLMCall<t> : { prompt: Prompt, schema: Schema<t> } -> t ! {Exn<ParseError>}"
    ));
}

/// The invocation-record accessor resolves the generated name.
#[test]
fn invocation_record_accessor() {
    let parsed = hird_parse::parse(
        "type Path = Path(String)\n\
         type RepoState = RepoState(String)\n\
         tool ReadRepo : { path: Path } -> RepoState",
        0,
    );
    let file = SourceFile::cast(parsed.syntax().clone()).expect("root is a source file");
    let checked = hird_check::check(&file, 0);
    let record = checked
        .invocation_record("ReadRepoInvocation")
        .expect("derived record is registered");
    assert_eq!(
        record.to_string(),
        "{ args: { path: Path }, caller: CallerId, result: RepoState, \
         timestamp: Timestamp, tool: String }"
    );
    assert!(checked.invocation_record("ReadRepo").is_none());
}

// ── calls and effect rows ───────────────────────────────────────

/// Calling a tool function performs `Tool<Name>`, which the caller must
/// declare.
#[test]
fn tool_call_in_effect_row() {
    insta::assert_snapshot!(check_str(
        "type Path = Path(String)\n\
         type RepoState = RepoState(String)\n\
         tool ReadRepo : { path: Path } -> RepoState\n\
         fn plan(p: Path) -> RepoState ! {Tool<ReadRepo>} = read_repo({ path: p })"
    ));
}

/// A caller that omits the tool effect from its declared row is rejected.
#[test]
fn undeclared_tool_effect_is_rejected() {
    insta::assert_snapshot!(check_str(
        "type Path = Path(String)\n\
         type RepoState = RepoState(String)\n\
         tool ReadRepo : { path: Path } -> RepoState\n\
         fn plan(p: Path) -> RepoState = read_repo({ path: p })"
    ));
}

/// Calling a generic tool instantiates its result from the schema argument;
/// the caller declares the tool effect and the trailing row's effects.
#[test]
fn generic_tool_call_instantiates_result() {
    insta::assert_snapshot!(check_str(
        "type Prompt = Prompt(String)\n\
         type ParseError = ParseError(String)\n\
         tool LLMCall<t> : { prompt: Prompt, schema: Schema<t> } -> t ! {Exn<ParseError>}\n\
         fn ask(p: Prompt, s: Schema<Int>) -> Int ! {Exn<ParseError>, Tool<LLMCall>} =\n\
           llm_call({ prompt: p, schema: s })"
    ));
}

/// A handle arm substitutes a tool implementation, removing the tool effect
/// from the block's row: the enclosing function is pure.
#[test]
fn handle_substitutes_tool_effect() {
    insta::assert_snapshot!(check_str(
        "type Path = Path(String)\n\
         type RepoState = RepoState(String)\n\
         tool ReadRepo : { path: Path } -> RepoState\n\
         fn mock(args: { path: Path }) -> RepoState = RepoState(\"clean\")\n\
         fn dry_run(p: Path) -> RepoState = handle { Tool<ReadRepo> -> mock } in read_repo({ path: p })"
    ));
}

// ── signature-directed handler checking ─────────────────────────

/// A handler whose type does not match the handled tool's operation signature
/// is rejected.
#[test]
fn handle_mismatched_tool_handler_rejected() {
    insta::assert_snapshot!(check_str(
        "type Path = Path(String)\n\
         type RepoState = RepoState(String)\n\
         tool ReadRepo : { path: Path } -> RepoState\n\
         fn wrong(x: Int) -> Int = x\n\
         fn dry_run(p: Path) -> RepoState = handle { Tool<ReadRepo> -> wrong } in read_repo({ path: p })"
    ));
}

/// A monomorphic handler for a generic tool is accepted: the tool's signature
/// is instantiated with fresh variables and unified, so a handler fixed at
/// `Schema<Int>` handles `Tool<LLMCall>`. The pure mock also drops the tool's
/// declared trailing row — rows are not part of the signature match.
#[test]
fn generic_tool_monomorphic_handler_accepted() {
    insta::assert_snapshot!(check_str(
        "type Prompt = Prompt(String)\n\
         type ParseError = ParseError(String)\n\
         tool LLMCall<t> : { prompt: Prompt, schema: Schema<t> } -> t ! {Exn<ParseError>}\n\
         fn mock(args: { prompt: Prompt, schema: Schema<Int> }) -> Int = 42\n\
         fn ask(p: Prompt, s: Schema<Int>) -> Int ! {Exn<ParseError>} =\n\
           handle { Tool<LLMCall> -> mock } in llm_call({ prompt: p, schema: s })"
    ));
}

/// Handling `Tool<X>` where `X` is a type but not a declared tool is an
/// error, not a fall-through to the structural check.
#[test]
fn handle_non_tool_marker_rejected() {
    insta::assert_snapshot!(check_str(
        "type Repo = MkRepo\n\
         fn bad(f: Int -> Int ! {Tool<Repo>}, h: Int -> Int) -> Int =\n\
           handle { Tool<Repo> -> h } in f(0)"
    ));
}

/// A non-function handler on a tool arm reports the structural error alone,
/// never a signature mismatch on top of it.
#[test]
fn handle_non_function_tool_handler_rejected() {
    insta::assert_snapshot!(check_str(
        "type Path = Path(String)\n\
         type RepoState = RepoState(String)\n\
         tool ReadRepo : { path: Path } -> RepoState\n\
         fn bad(p: Path) -> RepoState = handle { Tool<ReadRepo> -> 42 } in read_repo({ path: p })"
    ));
}

/// An install arm over a tool is signature-checked exactly like a handle
/// arm: a matching handler is accepted (and the tool effect stays in the
/// row — installation handles nothing lexically).
#[test]
fn install_tool_handler_signature_accepted() {
    insta::assert_snapshot!(check_str(
        "type Path = Path(String)\n\
         type RepoState = RepoState(String)\n\
         tool ReadRepo : { path: Path } -> RepoState\n\
         fn mock(args: { path: Path }) -> RepoState = RepoState(\"clean\")\n\
         fn demo(p: Path) -> RepoState ! {Tool<ReadRepo>, Install} =\n\
           install { Tool<ReadRepo> -> mock } in read_repo({ path: p })"
    ));
}

/// A mismatched handler on an install tool arm is rejected with the same
/// signature diagnostic as a handle arm.
#[test]
fn install_mismatched_tool_handler_rejected() {
    insta::assert_snapshot!(check_str(
        "type Path = Path(String)\n\
         type RepoState = RepoState(String)\n\
         tool ReadRepo : { path: Path } -> RepoState\n\
         fn wrong(x: Int) -> Int = x\n\
         fn demo(p: Path) -> RepoState ! {Tool<ReadRepo>, Install} =\n\
           install { Tool<ReadRepo> -> wrong } in read_repo({ path: p })"
    ));
}

/// Installing `Tool<X>` where `X` is a type but not a declared tool is an
/// error, exactly as in a handle arm.
#[test]
fn install_non_tool_marker_rejected() {
    insta::assert_snapshot!(check_str(
        "type Repo = MkRepo\n\
         fn bad(f: Int -> Int ! {Tool<Repo>}, h: Int -> Int) -> Int ! {Tool<Repo>, Install} =\n\
           install { Tool<Repo> -> h } in f(0)"
    ));
}

// ── standard library ────────────────────────────────────────────

/// The standard tools (`llm_call`, `http_get`, `http_post`, `read_file`,
/// `write_file`, `shell`) and their supporting types, declared in a fixture
/// until stdlib resolution lands.
#[test]
fn standard_library_tools() {
    insta::assert_snapshot!(check_str(include_str!("fixtures/std_tools.hird")));
}

// ── errors ──────────────────────────────────────────────────────

/// A trailing row naming an undeclared effect is rejected.
#[test]
fn unknown_effect_in_tool_row_is_rejected() {
    insta::assert_snapshot!(check_str(
        "tool Risky : { input: String } -> String ! {Nope}"
    ));
}

/// `Tool` is a single arity-1 effect; applying it to two arguments in an
/// annotation is rejected.
#[test]
fn tool_effect_wrong_arity_is_rejected() {
    insta::assert_snapshot!(check_str(
        "type Path = Path(String)\n\
         type RepoState = RepoState(String)\n\
         tool ReadRepo : { path: Path } -> RepoState\n\
         fn plan(p: Path) -> RepoState ! {Tool<ReadRepo, Path>} = read_repo({ path: p })"
    ));
}

/// A tool occupies both namespaces: its marker collides with a like-named
/// type, its generated function with a like-named `fn`.
#[test]
fn tool_name_collisions_are_rejected() {
    insta::assert_snapshot!(check_str(
        "type Fetch = MkFetch(Int)\n\
         tool Fetch : { x: Int } -> Int\n\
         fn fetch(x: Int) -> Int = x"
    ));
}

/// Duplicate type parameters on a generic tool are rejected, consistent with
/// ADT headers.
#[test]
fn generic_tool_duplicate_param_is_rejected() {
    insta::assert_snapshot!(check_str("tool Wrap<t, t> : { value: t } -> t"));
}

/// Tool signatures elaborate in a closed scope: an undeclared row variable in
/// the trailing row is rejected.
#[test]
fn open_row_in_tool_decl_is_rejected() {
    insta::assert_snapshot!(check_str("tool Leaky : { x: Int } -> Int ! {r}"));
}

// ── wire-representability ───────────────────────────────────────

/// A function type in a tool's args cannot cross the wire boundary.
#[test]
fn tool_function_arg_is_rejected() {
    insta::assert_snapshot!(check_str("tool Apply : { f: Int -> Int } -> Int"));
}

/// A function type in a tool's result is rejected too.
#[test]
fn tool_function_result_is_rejected() {
    insta::assert_snapshot!(check_str("tool Make : { seed: Int } -> (Int -> Int)"));
}

/// An opaque capability in a tool signature is rejected: a capability minted
/// from a log would be forged.
#[test]
fn tool_capability_arg_is_rejected() {
    insta::assert_snapshot!(check_str(
        "pub opaque type Sink = Sink(String)\n\
         tool Emit : { sink: Sink, line: String } -> ()"
    ));
}

/// The check walks constructor fields: an ADT wrapping a function type
/// cannot smuggle it into a tool signature.
#[test]
fn tool_nested_function_is_rejected() {
    insta::assert_snapshot!(check_str(
        "type Callback = MkCallback(Int -> Int)\n\
         tool Sneaky : { cb: Callback } -> Int"
    ));
}

/// Recursive ADTs in a tool signature are representable and terminate the
/// check.
#[test]
fn tool_recursive_adt_is_accepted() {
    insta::assert_snapshot!(check_str(
        "type Tree = Leaf(Int) | Node(Tree, Tree)\n\
         tool Sum : { tree: Tree } -> Int"
    ));
}

/// A process reference has no wire form: `Pid` and `ReplyTo` are rejected
/// like capabilities.
#[test]
fn tool_process_reference_is_rejected() {
    insta::assert_snapshot!(check_str(
        "type Msg = Ping\n\
         tool Notify : { to: Pid<Msg> } -> ()"
    ));
}

/// A tool's error types cross the wire in `err` records, so they are
/// checked like its args and result.
#[test]
fn tool_error_type_is_checked() {
    insta::assert_snapshot!(check_str(
        "type Msg = Ping\n\
         tool Fail : { n: Int } -> () ! {Exn<ReplyTo<Msg>>}"
    ));
}

/// An audit record has only one error shape. Repeating the same effect
/// still denotes one error type, and other heads do not count.
#[test]
fn tool_declares_at_most_one_error_type() {
    insta::assert_snapshot!(check_str(
        "type Missing = Missing(String)\n\
         type Denied = Denied(String)\n\
         tool Read : { path: String } -> String ! {Exn<Missing>, Exn<Denied>}\n\
         tool Stat : { path: String } -> Int ! {Exn<Missing>, Clock, Exn<Missing>}"
    ));
}

// ── generic tool uses ───────────────────────────────────────────

/// Every declared parameter is quantified in declaration order, one the
/// signature never mentions included, so a use's type arguments are
/// positional in the declaration.
#[test]
fn generic_tool_quantifies_every_parameter_in_order() {
    insta::assert_snapshot!(check_str(
        "tool Pair<a, b> : { x: b, y: a } -> (a, b)\n\
         tool Tag<a, b> : { v: b } -> b"
    ));
}

/// Uses at concrete, representable types check: each is recorded at them.
#[test]
fn generic_tool_uses_at_known_types_are_accepted() {
    insta::assert_snapshot!(check_str(
        "tool Echo<t> : { v: t } -> t\n\
         fn nums() -> Int ! {Tool<Echo>} = echo({ v: 1 })\n\
         fn maybe() -> Option<String> ! {Tool<Echo>} = echo({ v: Some(\"x\") })\n\
         fn as_value() -> ({ v: List<Int> }) -> List<Int> ! {Tool<Echo>} = echo"
    ));
}

/// A use at a signature's type variable has no wire shape at compile
/// time (C0062): its records could not be encoded.
#[test]
fn generic_tool_use_at_a_signature_variable_is_rejected() {
    insta::assert_snapshot!(check_str(
        "tool Echo<t> : { v: t } -> t\n\
         fn wrap(x: a) -> a ! {Tool<Echo>} = echo({ v: x })"
    ));
}

/// Nor has a use inside a let-generalised lambda, whose instantiation is
/// a fresh variable per call of the lambda (C0062).
#[test]
fn generic_tool_use_in_a_generalised_lambda_is_rejected() {
    insta::assert_snapshot!(check_str(
        "tool Echo<t> : { v: t } -> t\n\
         fn twice() -> Int ! {Tool<Echo>} =\n\
           let f = \\x -> echo({ v: x }) in f(1) + f(2)"
    ));
}

/// An element type nothing fixes is unknown too: annotate the value.
#[test]
fn generic_tool_use_at_an_unconstrained_type_is_rejected() {
    insta::assert_snapshot!(check_str(
        "tool Echo<t> : { v: t } -> t\n\
         fn empty() -> () ! {Tool<Echo>} = let xs = echo({ v: [] }) in ()"
    ));
}

/// A use instantiating a parameter at a function or capability type is
/// not wire-representable (C0032), like a declaration spelling it out.
#[test]
fn generic_tool_use_at_an_unrepresentable_type_is_rejected() {
    insta::assert_snapshot!(check_str(
        "tool Echo<t> : { v: t } -> t\n\
         fn fun() -> () ! {Tool<Echo>} = let g = echo({ v: \\n -> n + 1 }) in ()\n\
         fn cap() -> () ! {Tool<Echo>, Clock} = let c = echo({ v: clock() }) in ()"
    ));
}

#[test]
fn schema_derivation_is_structural_and_pure() {
    let checked = check_str(
        "type alias Item = { text: String, valid: Bool }
         type alias Batch = { count: Int, items: List<Item> }
         fn forward(s: Schema<t>) → Schema<t> = s
         fn batch() → Schema<Batch> =
           forward(schema({ items: List<{ valid: Bool, text: String }>, count: Int }))",
    );
    assert!(!checked.contains("error["), "{checked}");
}

#[test]
fn schemas_require_concrete_supported_types() {
    for (source, code) in [
        ("type Schema<t> = Custom(String)", "C0063"),
        (
            "tool Read<t> : { schema: Schema<t> } → t
             fn ask(s: Schema<t>) → t ! {Tool<Read>} = read({ schema: s })",
            "C0062",
        ),
        ("fn f() = schema(t)", "C0012"),
        ("fn f() → Schema<Int> = schema(String)", "C0001"),
        ("fn f() = schema({ entry: List<Float> })", "C0072"),
        ("fn f() = schema(Schema<Int>)", "C0072"),
        ("fn f() = schema(Int → String)", "C0072"),
        ("fn f() = schema(Clock)", "C0072"),
        ("fn f() = schema(Pid<Int>)", "C0072"),
        ("type Bool = Yes | No\nfn f() = schema(Bool)", "C0072"),
        (
            "pub opaque type Key = Secret(String)\nfn f() = schema(Key)",
            "C0072",
        ),
    ] {
        let checked = check_str(source);
        assert!(checked.contains(code), "{source}: {checked}");
    }
}

#[test]
fn schemas_cross_only_declared_argument_fields() {
    for source in [
        "tool Read : {} → Schema<Int>",
        "tool Read : {} → () ! {Exn<Schema<Int>>}",
        "tool Read : { x: { y: Schema<Int> } } → ()",
        "tool Read : { x: Schema<Float> } → ()",
        "type Box<a> = Box(Schema<a>)\ntool Read : { x: Box<Int> } → ()",
        "tool Read<t> : { x: t } → ()\nfn f() → () ! {Tool<Read>} = read({ x: schema(Int) })",
        "tool Read<t> : {} → t\nfn f() → Schema<Int> ! {Tool<Read>} = read({})",
        "tool Read<t> : { x: Schema<t> } → t\nfn f(s: Schema<Float>) → Float ! {Tool<Read>} = read({ x: s })",
    ] {
        let checked = check_str(source);
        assert!(checked.contains("C0032"), "{source}: {checked}");
    }
}
