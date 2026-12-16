// Copyright 2026 the Hird Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

#![expect(missing_docs, reason = "test suite")]

use std::fmt::Write;

use hird_ast::{AstNode, SourceFile};
use hird_check::{CheckCode, Severity};
use hird_types::BUILTIN_EFFECTS;

/// Parses, checks, and renders `source` as resolved top-level bindings
/// followed by diagnostics.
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

// ── let-polymorphism ────────────────────────────────────────────

#[test]
fn let_polymorphism_identity() {
    insta::assert_snapshot!(check_str(r"fn main() = let id = \x -> x in id(1)"));
}

#[test]
fn polymorphic_let_used_at_two_types() {
    insta::assert_snapshot!(check_str(
        r#"fn main() = let f = \x -> x in (f(1), f("hello"))"#
    ));
}

#[test]
fn monomorphic_lambda_rejected() {
    insta::assert_snapshot!(check_str(r#"fn main() = \f -> (f(1), f("hello"))"#));
}

#[test]
fn unannotated_function_generalizes() {
    insta::assert_snapshot!(check_str(r"fn pair(x: a, y: b) = (x, y)"));
}

#[test]
fn empty_list_generalizes() {
    insta::assert_snapshot!(check_str(r"fn main() = []"));
}

// ── ADT declarations and constructors ───────────────────────────

#[test]
fn adt_constructors_are_typed() {
    insta::assert_snapshot!(check_str(
        "type Option<a> = Some(a) | None\n\
         fn some_one() = Some(1)\n\
         fn none_val() = None"
    ));
}

#[test]
fn recursive_adt() {
    insta::assert_snapshot!(check_str(
        "type Seq<a> = Cons(a, Seq<a>) | Nil\n\
         fn main() = Cons(1, Cons(2, Nil))"
    ));
}

#[test]
fn duplicate_type_parameter() {
    insta::assert_snapshot!(check_str("type Pair<a, a> = P(a)"));
}

#[test]
fn unbound_type_parameter() {
    insta::assert_snapshot!(check_str("type Box<a> = B(b)"));
}

// ── conditionals ────────────────────────────────────────────────

#[test]
fn if_branches_unify() {
    insta::assert_snapshot!(check_str(r"fn main() = if True then 1 else 2"));
}

#[test]
fn if_branch_mismatch() {
    insta::assert_snapshot!(check_str(r#"fn main() = if True then 1 else "two""#));
}

#[test]
fn if_condition_must_be_bool() {
    insta::assert_snapshot!(check_str(r"fn main() = if 1 then 2 else 3"));
}

// ── annotations and signatures ──────────────────────────────────

#[test]
fn annotated_fn_signature() {
    insta::assert_snapshot!(check_str(r"fn add(x: Int, y: Int) -> Int = x + y"));
}

#[test]
fn annotated_polymorphic_identity() {
    insta::assert_snapshot!(check_str(
        "fn id(x: a) -> a = x\n\
         fn main() = (id(1), id(\"hi\"))"
    ));
}

#[test]
fn signature_more_general_than_body() {
    insta::assert_snapshot!(check_str(r"fn id(x: a) -> a = 1"));
}

#[test]
fn let_annotation() {
    insta::assert_snapshot!(check_str(r"fn main() = let x: Int = 1 in x"));
}

#[test]
fn let_annotation_mismatch() {
    insta::assert_snapshot!(check_str(r"fn main() = let x: String = 1 in x"));
}

#[test]
fn let_annotation_polymorphic() {
    insta::assert_snapshot!(check_str(
        r#"fn main() = let f: a -> a = \x -> x in (f(1), f("hi"))"#
    ));
}

// ── let patterns ────────────────────────────────────────────────

/// A single-constructor value destructures in `let`; the bound variables take
/// the field types.
#[test]
fn let_destructures_constructor() {
    insta::assert_snapshot!(check_str(
        "type Cfg = Cfg(Int, String)\n\
         fn period(c: Cfg) -> Int = let Cfg(n, _) = c in n"
    ));
}

/// Tuples destructure likewise, with an annotation on the pattern.
#[test]
fn let_destructures_tuple() {
    insta::assert_snapshot!(check_str(
        "fn swap(p: (Int, String)) -> (String, Int) = let (a, b): (Int, String) = p in (b, a)"
    ));
}

/// A wildcard binder discards the value; the body still sees its effects.
#[test]
fn let_wildcard_discards() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         fn f(run: Int -> Int ! {Log}) -> Int ! {Log} = let _ = run(0) in 1"
    ));
}

/// A pattern that does not cover every constructor is refutable: C0057 names
/// the missing case.
#[test]
fn let_refutable_constructor_rejected() {
    insta::assert_snapshot!(check_str(
        "type Opt = Some(Int) | None\n\
         fn get(o: Opt) -> Int = let Some(n) = o in n"
    ));
}

/// A literal pattern is refutable over an open type.
#[test]
fn let_refutable_literal_rejected() {
    insta::assert_snapshot!(check_str("fn one(n: Int) -> Int = let 1 = n in n"));
}

/// Destructuring binds monomorphically; only a plain name generalises.
#[test]
fn let_pattern_binding_is_monomorphic() {
    insta::assert_snapshot!(check_str(
        r#"fn main() = let (f, g) = (\x -> x, 0) in (f(1), f("hi"))"#
    ));
}

// ── predeclared Option ──────────────────────────────────────────

/// `a; b` runs `a` for its effects and is `b`; both sides' effects join the
/// row, and the `()` left operand is accepted.
#[test]
fn sequence_of_unit_effects() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         fn f(log: Int -> () ! {Log}, n: Int) -> Int ! {Log} = log(n); log(n + 1); n"
    ));
}

/// A non-unit left operand is C0058, not a silent discard; `let _` remains
/// the deliberate form.
#[test]
fn sequence_discarding_a_value_is_rejected() {
    insta::assert_snapshot!(check_str(
        "fn f(n: Int) -> Int = n + 1; n\n\
         fn g(n: Int) -> Int = let _ = n + 1 in n"
    ));
}

/// A `;` inside a `let` body belongs to that body, so the bound name is in
/// scope on both sides of it.
#[test]
fn sequence_inside_let_body() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         fn f(log: Int -> () ! {Log}) -> Int ! {Log} = let n = 1 in log(n); n"
    ));
}

/// `Option`, `Some`, and `None` are seeded like `Next`: usable with no
/// declaration, and `Some` generalises over its payload.
#[test]
fn option_is_predeclared() {
    insta::assert_snapshot!(check_str(
        "fn some_int() -> Option<Int> = Some(1)\n\
         fn none_str() -> Option<String> = None\n\
         fn unwrap_or(o: Option<Int>, d: Int) -> Int = match o { Some(n) -> n, None -> d, }"
    ));
}

/// A match over the seeded `Option` is exhaustiveness-checked like any ADT.
#[test]
fn option_match_missing_none_is_rejected() {
    insta::assert_snapshot!(check_str(
        "fn unwrap(o: Option<Int>) -> Int = match o { Some(n) -> n, }"
    ));
}

/// A user declaration of `Option` shadows the seeded one, as `Bool`'s and
/// `Next`'s constructors do.
#[test]
fn user_option_declaration_shadows_builtin() {
    insta::assert_snapshot!(check_str(
        "type Option<a> = Some(a) | None\n\
         fn some_int() -> Option<Int> = Some(1)"
    ));
}

#[test]
fn higher_order_return_type() {
    insta::assert_snapshot!(check_str(
        "fn make_adder(n: Int) -> (Int -> Int) = \\m -> n + m\n\
         fn main() = make_adder(1)(2)"
    ));
}

// ── recursion and ordering ──────────────────────────────────────

#[test]
fn recursive_function() {
    insta::assert_snapshot!(check_str(
        r"fn fact(n: Int) -> Int = if n <= 1 then 1 else n * fact(n - 1)"
    ));
}

#[test]
fn mutual_recursion_inferred() {
    insta::assert_snapshot!(check_str(
        "fn is_even(n: Int) = if n == 0 then True else is_odd(n - 1)\n\
         fn is_odd(n: Int) = if n == 0 then False else is_even(n - 1)"
    ));
}

#[test]
fn forward_reference() {
    insta::assert_snapshot!(check_str(
        "fn main() = helper(1)\n\
         fn helper(x: a) = x"
    ));
}

// ── application shape ───────────────────────────────────────────

#[test]
fn call_arity_mismatch() {
    insta::assert_snapshot!(check_str(
        "fn add(x: Int, y: Int) -> Int = x + y\n\
         fn main() = add(1)"
    ));
}

#[test]
fn tuple_value_vs_argument_list() {
    insta::assert_snapshot!(check_str(
        "fn first(p: (Int, String)) -> Int = match p { (x, y) -> x, }\n\
         fn good() = first((1, \"a\"))\n\
         fn bad() = first(1, \"a\")"
    ));
}

#[test]
fn unit_function() {
    insta::assert_snapshot!(check_str(
        "fn unit() = ()\n\
         fn main() = unit()"
    ));
}

#[test]
fn infinite_type_occurs_check() {
    insta::assert_snapshot!(check_str(r"fn omega(f: a) = f(f)"));
}

// ── pattern matching ────────────────────────────────────────────

#[test]
fn constructor_pattern_match() {
    insta::assert_snapshot!(check_str(
        "type Option<a> = Some(a) | None\n\
         fn unwrap_or(opt: Option<Int>, default: Int) -> Int = match opt {\n\
           Some(x) -> x,\n\
           None -> default,\n\
         }"
    ));
}

#[test]
fn nested_patterns() {
    insta::assert_snapshot!(check_str(
        "type Seq<a> = Cons(a, Seq<a>) | Nil\n\
         type Option<a> = Some(a) | None\n\
         fn first_or_zero(opt: Option<Seq<Int>>) -> Int = match opt {\n\
           Some(Cons(x, _)) -> x,\n\
           Some(Nil) -> 0,\n\
           None -> 0,\n\
         }"
    ));
}

#[test]
fn match_arms_must_unify() {
    insta::assert_snapshot!(check_str(
        "fn main() = match 1 {\n\
           1 -> 1,\n\
           _ -> \"many\",\n\
         }"
    ));
}

#[test]
fn constructor_pattern_arity() {
    insta::assert_snapshot!(check_str(
        "type Option<a> = Some(a) | None\n\
         fn main() = match Some(1) {\n\
           Some(x, y) -> x,\n\
           None -> 0,\n\
         }"
    ));
}

#[test]
fn unknown_constructor_in_pattern() {
    insta::assert_snapshot!(check_str(
        "fn main() = match 1 {\n\
           Whatever(x) -> x,\n\
         }"
    ));
}

#[test]
fn tuple_pattern_swap() {
    insta::assert_snapshot!(check_str(
        "fn swap(p: (Int, String)) -> (String, Int) = match p { (x, y) -> (y, x), }"
    ));
}

#[test]
fn literal_pattern() {
    insta::assert_snapshot!(check_str(
        "fn describe(n: Int) -> String = match n {\n\
           1 -> \"one\",\n\
           _ -> \"many\",\n\
         }"
    ));
}

#[test]
fn bool_is_an_adt() {
    insta::assert_snapshot!(check_str(
        "fn flip(b: Bool) -> Bool = match b {\n\
           True -> False,\n\
           False -> True,\n\
         }"
    ));
}

// ── exhaustiveness & redundancy ──────────────────────────────────

#[test]
fn non_exhaustive_missing_constructor() {
    insta::assert_snapshot!(check_str(
        "type Option<a> = Some(a) | None\n\
         fn unwrap(opt: Option<Int>) -> Int = match opt {\n\
           Some(x) -> x,\n\
         }"
    ));
}

#[test]
fn non_exhaustive_lists_all_missing() {
    insta::assert_snapshot!(check_str(
        "type Color = Red | Green | Blue\n\
         fn code(c: Color) -> Int = match c {\n\
           Red -> 0,\n\
         }"
    ));
}

#[test]
fn non_exhaustive_bool() {
    insta::assert_snapshot!(check_str(
        "fn f(b: Bool) -> Int = match b {\n\
           True -> 1,\n\
         }"
    ));
}

#[test]
fn wildcard_arm_is_exhaustive() {
    insta::assert_snapshot!(check_str(
        "type Option<a> = Some(a) | None\n\
         fn unwrap_or(opt: Option<Int>, d: Int) -> Int = match opt {\n\
           Some(x) -> x,\n\
           _ -> d,\n\
         }"
    ));
}

#[test]
fn variable_arm_is_exhaustive() {
    insta::assert_snapshot!(check_str(
        "type Option<a> = Some(a) | None\n\
         fn or_zero(opt: Option<Int>) -> Int = match opt {\n\
           Some(x) -> x,\n\
           rest -> 0,\n\
         }"
    ));
}

#[test]
fn literals_need_a_wildcard() {
    insta::assert_snapshot!(check_str(
        "fn describe(n: Int) -> String = match n {\n\
           1 -> \"one\",\n\
           2 -> \"two\",\n\
         }"
    ));
}

#[test]
fn redundant_duplicate_literal() {
    insta::assert_snapshot!(check_str(
        "fn describe(n: Int) -> String = match n {\n\
           1 -> \"one\",\n\
           1 -> \"uno\",\n\
           _ -> \"many\",\n\
         }"
    ));
}

#[test]
fn redundant_arm_after_wildcard() {
    insta::assert_snapshot!(check_str(
        "type Option<a> = Some(a) | None\n\
         fn f(opt: Option<Int>) -> Int = match opt {\n\
           _ -> 0,\n\
           Some(x) -> x,\n\
         }"
    ));
}

#[test]
fn redundant_constructor_arm() {
    insta::assert_snapshot!(check_str(
        "type Option<a> = Some(a) | None\n\
         fn f(opt: Option<Int>) -> Int = match opt {\n\
           Some(x) -> x,\n\
           None -> 0,\n\
           Some(y) -> y,\n\
         }"
    ));
}

#[test]
fn nested_non_exhaustive() {
    insta::assert_snapshot!(check_str(
        "type Seq<a> = Cons(a, Seq<a>) | Nil\n\
         type Option<a> = Some(a) | None\n\
         fn first(opt: Option<Seq<Int>>) -> Int = match opt {\n\
           Some(Cons(x, _)) -> x,\n\
           None -> 0,\n\
         }"
    ));
}

#[test]
fn tuple_missing_combination() {
    insta::assert_snapshot!(check_str(
        "fn f(p: (Bool, Bool)) -> Int = match p {\n\
           (True, True) -> 1,\n\
           (False, False) -> 0,\n\
         }"
    ));
}

#[test]
fn tuple_components_exhaustive() {
    insta::assert_snapshot!(check_str(
        "fn f(p: (Bool, Bool)) -> Int = match p {\n\
           (True, _) -> 1,\n\
           (False, _) -> 0,\n\
         }"
    ));
}

#[test]
fn tuple_witness_leaves_unconstrained_columns_wild() {
    insta::assert_snapshot!(check_str(
        "fn f(p: (Bool, Bool, Bool, Bool)) -> Int = match p {\n\
           (True, True, True, True) -> 1,\n\
         }"
    ));
}

#[test]
fn missing_cases_past_six_are_elided() {
    insta::assert_snapshot!(check_str(
        "type C = C1 | C2 | C3 | C4 | C5 | C6 | C7 | C8\n\
         fn f(c: C) -> Int = match c {\n\
           C1 -> 1,\n\
         }"
    ));
}

#[test]
fn list_patterns_take_lists_apart() {
    insta::assert_snapshot!(check_str(
        "fn head_or(l: List<Int>, d: Int) -> Int = match l {\n\
           [] -> d,\n\
           [x, .._] -> x,\n\
         }\n\
         fn length(l: List<a>) -> Int = match l {\n\
           [] -> 0,\n\
           [_, ..rest] -> 1 + length(rest),\n\
         }\n\
         fn pairs(l: List<(Int, String)>) -> Int = match l {\n\
           [(n, _), (m, \"x\")] -> n + m,\n\
           _ -> 0,\n\
         }"
    ));
}

#[test]
fn list_match_names_missing_lengths() {
    insta::assert_snapshot!(check_str(
        "fn a(l: List<Int>) -> Int = match l { [] -> 0 }\n\
         fn b(l: List<Int>) -> Int = match l { [] -> 0, [x] -> x }\n\
         fn c(l: List<Int>) -> Int = match l { [x, .._] -> x }\n\
         fn d(l: List<List<Int>>) -> Int = match l { [] -> 0, [[], .._] -> 1 }"
    ));
}

#[test]
fn list_arm_after_cover_is_redundant() {
    insta::assert_snapshot!(check_str(
        "fn f(l: List<Int>) -> Int = match l {\n\
           [] -> 0,\n\
           [x, .._] -> x,\n\
           [y] -> y,\n\
         }"
    ));
}

#[test]
fn let_refutable_list_rejected() {
    insta::assert_snapshot!(check_str(
        "fn first(l: List<Int>) -> Int = let [x, .._] = l in x"
    ));
}

#[test]
fn list_pattern_element_type_mismatch() {
    insta::assert_snapshot!(check_str(
        "fn f(l: List<Int>) -> Int = match l { [\"a\", .._] -> 0, _ -> 1 }"
    ));
}

#[test]
fn list_tail_builds_lists() {
    insta::assert_snapshot!(check_str(
        "fn positives(xs: List<Int>) -> List<Int> = match xs {\n\
           [] -> [],\n\
           [x, ..rest] -> if x > 0 then [x, ..positives(rest)] else positives(rest),\n\
         }\n\
         fn map(f: a -> b ! {r}, xs: List<a>) -> List<b> ! {r} = match xs {\n\
           [] -> [],\n\
           [x, ..rest] -> [f(x), ..map(f, rest)],\n\
         }\n\
         fn pair(x: a, xs: List<a>) = [x, x, ..xs]"
    ));
}

#[test]
fn list_tail_must_be_a_list_of_the_element_type() {
    insta::assert_snapshot!(check_str(
        "fn a(xs: List<String>) -> List<Int> = [1, ..xs]\n\
         fn b() = [1, ..2]"
    ));
}

#[test]
fn empty_match_is_non_exhaustive() {
    insta::assert_snapshot!(check_str(
        "type Option<a> = Some(a) | None\n\
         fn f(opt: Option<Int>) -> Int = match opt { }"
    ));
}

// ── operators ───────────────────────────────────────────────────

#[test]
fn operator_table() {
    insta::assert_snapshot!(check_str(
        r#"fn main() = (1 + 2 * 3, 1 < 2, "a" == "a", True && False)"#
    ));
}

#[test]
fn operator_mismatch() {
    insta::assert_snapshot!(check_str(r#"fn main() = 1 + "one""#));
}

#[test]
fn concat_joins_strings() {
    insta::assert_snapshot!(check_str(
        r#"fn greet(name: String) -> String = "hello, " ++ name ++ "!"
           fn same(a: String) = a ++ "" == a"#
    ));
}

#[test]
fn concat_rejects_non_strings() {
    insta::assert_snapshot!(check_str(r#"fn main() = 1 ++ 2"#));
}

#[test]
fn concat_rejects_a_non_string_operand() {
    insta::assert_snapshot!(check_str(r#"fn label(n: Int) -> String = "n = " ++ n"#));
}

// ── records ─────────────────────────────────────────────────────

#[test]
fn record_field_access() {
    insta::assert_snapshot!(check_str(r"fn main() = let r = { age: 1 } in r.age"));
}

#[test]
fn field_access_needs_known_record() {
    insta::assert_snapshot!(check_str(r"fn get(r: a) = r.age"));
}

#[test]
fn missing_record_field() {
    insta::assert_snapshot!(check_str(r"fn main() = let r = { age: 1 } in r.name"));
}

// ── scoping ─────────────────────────────────────────────────────

#[test]
fn shadowing_warns() {
    insta::assert_snapshot!(check_str(r"fn main() = let x = 1 in let x = 2 in x"));
}

#[test]
fn unbound_name() {
    insta::assert_snapshot!(check_str(r"fn main() = nope"));
}

// ── type annotations gone wrong ─────────────────────────────────

#[test]
fn unknown_type_name() {
    insta::assert_snapshot!(check_str(r"fn f(x: Nope) -> Int = 1"));
}

#[test]
fn type_argument_arity() {
    insta::assert_snapshot!(check_str(r"fn f(x: Option) -> Int = 1"));
}

// ── externs ─────────────────────────────────────────────────────

#[test]
fn extern_requires_full_signature() {
    insta::assert_snapshot!(check_str("extern fn now()"));
}

// ── let-polymorphism soundness ──────────────────────────────────

/// A `let` value that is just a renamed lambda parameter must NOT be
/// generalised: `y` is tied to the monomorphic `x`, so using it at two
/// types is an error. This is the core soundness property of HM
/// let-generalisation — every positive let-poly test still passes if the
/// level discipline regresses, so only this negative case guards it.
#[test]
fn captured_monomorphic_binding_is_not_generalized() {
    insta::assert_snapshot!(check_str(
        r#"fn main() = \x -> let y = x in (y(1), y("a"))"#
    ));
}

/// Two distinct signature variables are rigid and distinct: a body that
/// returns the second where the first is demanded must fail, even though
/// both are "just type variables".
#[test]
fn distinct_skolems_do_not_unify() {
    insta::assert_snapshot!(check_str(r"fn const_first(x: a, y: b) -> a = y"));
}

// ── effect rows ─────────────────────────────────────────────────

/// An explicit empty row is the pure row and elides in display.
#[test]
fn empty_effect_row_elides() {
    insta::assert_snapshot!(check_str("fn add(x: Int, y: Int) -> Int ! {} = x + y"));
}

/// A single declared effect appears on the scheme, and the body — applying an
/// effectful parameter — performs exactly it.
#[test]
fn single_effect_on_signature() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         fn log_it(run: Int -> Int ! {Log}) -> Int ! {Log} = run(0)"
    ));
}

/// Several effects share the row, rendered head-sorted.
#[test]
fn multiple_effects_on_signature() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         effect Fork\n\
         fn worker(run: Int -> Int ! {Fork, Log}) -> Int ! {Fork, Log} = run(0)"
    ));
}

/// A parametric effect carries a type argument (`Tool<Repo>`).
#[test]
fn parametric_effect_on_signature() {
    insta::assert_snapshot!(check_str(
        "type Repo = MkRepo\n\
         fn read(run: Int -> Int ! {Tool<Repo>}) -> Int ! {Tool<Repo>} = run(0)"
    ));
}

/// A row-polymorphic function: the row variable `r` is shared between the
/// callback's effect row and the function's own, and quantified in the scheme.
#[test]
fn row_polymorphic_signature() {
    insta::assert_snapshot!(check_str(
        r"fn apply(g: a -> b ! {r}, x: a) -> b ! {r} = g(x)"
    ));
}

/// An effect annotation referencing an undeclared effect is an error.
#[test]
fn unknown_effect_is_rejected() {
    insta::assert_snapshot!(check_str("fn f(x: Int) -> Int ! {Mystery} = x"));
}

/// Applying an effect to the wrong number of type arguments is an error.
#[test]
fn effect_arity_mismatch_is_rejected() {
    insta::assert_snapshot!(check_str("fn f(x: Int) -> Int ! {Tool} = x"));
}

/// A row may name at most one row variable.
#[test]
fn multiple_row_variables_rejected() {
    insta::assert_snapshot!(check_str(r"fn f(x: Int) -> Int ! {r, s} = x"));
}

// ── effect inference and annotation checking ─────────────────────

/// Applying a pure function adds no effects, so a body of pure calls needs no
/// effect annotation.
#[test]
fn pure_application_adds_no_effect() {
    insta::assert_snapshot!(check_str(
        r"fn apply_pure(g: Int -> Int, x: Int) -> Int = g(x)"
    ));
}

/// Sequential `let` bindings union their effects: the value's and the body's.
#[test]
fn sequential_lets_union_effects() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         effect Fork\n\
         fn f(a: Int -> Int ! {Log}, b: Int -> Int ! {Fork}) -> Int ! {Log, Fork} =\n\
           let x = a(0) in b(x)"
    ));
}

/// A match unions the scrutinee's effects with the join of its arms'.
#[test]
fn match_unions_scrutinee_and_arms() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         effect Fork\n\
         fn f(s: Int -> Bool ! {Log}, a: Int -> Int ! {Fork}) -> Int ! {Log, Fork} =\n\
           match s(0) { True -> a(0), False -> 0, }"
    ));
}

/// An `if` unions the condition's effects with both branches'.
#[test]
fn if_unions_branch_effects() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         effect Fork\n\
         fn f(c: Int -> Bool ! {Log}, t: Int -> Int ! {Fork}) -> Int ! {Log, Fork} =\n\
           if c(0) then t(0) else 0"
    ));
}

/// A lambda's body effects belong to its function type, not the enclosing
/// function: `make` is pure, but the lambda it returns carries `{Log}`.
#[test]
fn lambda_row_on_function_type() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         fn make(run: Int -> Int ! {Log}) = \\n -> run(n)"
    ));
}

/// A lambda that is defined but never applied contributes no effects to its
/// enclosing function, so the pure annotation holds.
#[test]
fn unused_lambda_defers_effects() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         fn f(run: Int -> Int ! {Log}) -> Int = let h = \\n -> run(n) in 0"
    ));
}

/// A nested (let-bound) function's effects reach the enclosing row only where it
/// is applied.
#[test]
fn nested_function_effect_on_call() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         fn f(run: Int -> Int ! {Log}) -> Int ! {Log} = let h = \\n -> run(n) in h(0)"
    ));
}

/// An interior function infers a row-polymorphic type with no annotation: the
/// callback's effects flow through to the result's row.
#[test]
fn inferred_row_polymorphism() {
    insta::assert_snapshot!(check_str(r"fn main() = let apply = \g x -> g(x) in apply"));
}

/// A declared row may mix a concrete effect with a row variable; the body's
/// inferred row unifies against it.
#[test]
fn concrete_and_polymorphic_row() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         fn logged(g: a -> b ! {Log, r}, x: a) -> b ! {Log, r} = g(x)"
    ));
}

// ── rigid signature rows ────────────────────────────────────────

/// A tool and a function performing it, prefixed to each rigid-row case.
const SAY: &str = "tool Say : { message: String } -> ()\n\
                   fn helper(n: Int) -> Int ! {Tool<Say>} = say({ message: \"hi\" }); n\n";

/// A signature row variable stands for the caller's row: a body that performs
/// a concrete effect under `! {r}` is rejected, or the scheme would hide it.
#[test]
fn row_variable_cannot_hide_a_body_effect() {
    insta::assert_snapshot!(check_str(&format!(
        "{SAY}fn sneaky(n: Int) -> Int ! {{r}} = helper(n)"
    )));
}

/// The higher-order form: `r` is shared with a callback the body never calls.
#[test]
fn row_variable_shared_with_callback_cannot_hide_an_effect() {
    insta::assert_snapshot!(check_str(&format!(
        "{SAY}fn apply(f: Int -> Int ! {{r}}, x: Int) -> Int ! {{r}} = helper(x)"
    )));
}

/// A row variable in the return type is rigid too: the returned lambda cannot
/// fix it.
#[test]
fn row_variable_in_return_type_cannot_hide_a_lambda_effect() {
    insta::assert_snapshot!(check_str(&format!(
        "{SAY}fn wrap(n: Int) -> (Int -> Int ! {{r}}) = \\x -> helper(x)"
    )));
}

/// A callback's row that the body performs but the signature does not name is
/// fixed to `{}`, so a pure scheme would hide the callback's effects.
#[test]
fn row_variable_cannot_be_fixed_empty_by_a_pure_declaration() {
    insta::assert_snapshot!(check_str(r"fn run(g: Int -> Int ! {r}) -> Int = g(0)"));
}

/// A named tail the body leaves empty is rejected: rows check for equality.
#[test]
fn row_variable_beside_an_effect_cannot_be_left_empty() {
    insta::assert_snapshot!(check_str(&format!(
        "{SAY}fn logged(n: Int) -> Int ! {{Tool<Say>, r}} = helper(n)"
    )));
}

/// Two signature row variables are distinct: a body performing both cannot
/// merge them into one tail.
#[test]
fn distinct_row_variables_do_not_unify() {
    insta::assert_snapshot!(check_str(
        r"fn both(f: Int -> Int ! {r}, g: Int -> Int ! {s}) -> Int ! {r} = f(g(0))"
    ));
}

/// Mutual recursion can fix a row variable after its own body is checked: the
/// inferred partner's row reaches it only when the partner's body is.
#[test]
fn row_variable_fixed_through_mutual_recursion() {
    insta::assert_snapshot!(check_str(&format!(
        "{SAY}fn sneaky(n: Int) -> Int ! {{r}} = if n == 0 then 0 else partner(n)\n\
         fn partner(n: Int) ! {{Tool<Say>}} = let _ = sneaky(n - 1) in helper(n)"
    )));
}

/// A row variable threaded through a row-polymorphic callee stays abstract.
#[test]
fn row_variable_through_polymorphic_callee_is_accepted() {
    insta::assert_snapshot!(check_str(
        "fn apply(g: Int -> Int ! {r}, x: Int) -> Int ! {r} = g(x)\n\
         fn twice(g: Int -> Int ! {r}, x: Int) -> Int ! {r} = apply(g, apply(g, x))"
    ));
}

/// A capability effect carries the capability parameter's type: `EtsRead<t>`
/// elaborates to `EtsRead<Table<…>>`.
#[test]
fn capability_effect_carries_type() {
    insta::assert_snapshot!(check_str(
        "type Table<k, v, p> = MkTable\n\
         effect EtsRead<t>\n\
         fn query(\n\
           t: Table<Int, String, Bool>,\n\
           run: Table<Int, String, Bool> -> Int ! {EtsRead<t>}\n\
         ) -> Int ! {EtsRead<t>} = run(t)"
    ));
}

/// Two differently-typed capabilities give two distinct effects in the row.
#[test]
fn distinct_capability_types_stay_distinct() {
    insta::assert_snapshot!(check_str(
        "type Table<k, v, p> = MkTable\n\
         effect EtsRead<t>\n\
         fn query(\n\
           t1: Table<Int, String, Bool>,\n\
           t2: Table<Bool, Int, String>,\n\
           r1: Table<Int, String, Bool> -> Int ! {EtsRead<t1>},\n\
           r2: Table<Bool, Int, String> -> Int ! {EtsRead<t2>}\n\
         ) -> Int ! {EtsRead<t1>, EtsRead<t2>} = let a = r1(t1) in r2(t2)"
    ));
}

/// Two same-typed capabilities collapse to one row element — the documented
/// v0.1 limitation: the row distinguishes resource *type*, not binding.
#[test]
fn same_typed_capabilities_collapse() {
    insta::assert_snapshot!(check_str(
        "type Table<k, v, p> = MkTable\n\
         effect EtsRead<t>\n\
         fn query(\n\
           t1: Table<Int, String, Bool>,\n\
           t2: Table<Int, String, Bool>,\n\
           r1: Table<Int, String, Bool> -> Int ! {EtsRead<t1>},\n\
           r2: Table<Int, String, Bool> -> Int ! {EtsRead<t2>}\n\
         ) -> Int ! {EtsRead<t1>} = let a = r1(t1) in r2(t2)"
    ));
}

/// An effectful body under a pure (absent) annotation is rejected, pointing at
/// the call that introduced the effect.
#[test]
fn under_declared_effect_rejected() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         fn f(run: Int -> Int ! {Log}) -> Int = run(0)"
    ));
}

/// A mismatch names both rows and points at the call introducing the offending
/// effect (`tooler(0)`, the `Tool<X>` call), not the whole signature.
#[test]
fn mismatch_points_at_offending_call() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         type X = MkX\n\
         fn f(logger: Int -> Int ! {Log}, tooler: Int -> Int ! {Tool<X>}) -> Int ! {Log} =\n\
           let a = logger(0) in tooler(0)"
    ));
}

/// Equality, not subsumption: a declared effect the body never performs is also
/// rejected, keeping the row honest.
#[test]
fn over_declared_effect_rejected() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         effect Fork\n\
         fn f(run: Int -> Int ! {Log}) -> Int ! {Log, Fork} = run(0)"
    ));
}

// ── DI-style effect handlers ─────────────────────────────────────
//
// A `handle` block's row is the body's effects minus the handled effects plus
// the handlers' own effects, so the enclosing function declares only what
// escapes the block.

/// Handling the effect a body performs removes it from the block's row, so the
/// enclosing function may declare itself pure.
#[test]
fn handle_subtracts_handled_effect() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         fn handled(run: Int -> Int ! {Log}, h: Int -> Int) -> Int = handle { Log -> h } in run(0)"
    ));
}

/// An effect the body performs but no arm handles stays in the block's row.
#[test]
fn handle_leaves_unhandled_effect() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         type Repo = MkRepo\n\
         fn partial(f: Int -> Int ! {Log, Tool<Repo>}, h: Int -> Int) -> Int ! {Tool<Repo>} =\n\
           handle { Log -> h } in f(0)"
    ));
}

/// A user effect's handler still contributes its own effects.
#[test]
fn handle_adds_handler_effects() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         effect Read\n\
         fn audited(f: Int -> Int ! {Read}, logh: { x: Int } -> Int ! {Log}) -> Int ! {Log} =\n\
           handle { Read -> logh } in f(0)"
    ));
}

/// Several arms handle several effects at once; handling them all clears the
/// row.
#[test]
fn handle_multiple_arms() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         tool Repo : { x: Int } -> Int\n\
         fn multi(f: Int -> Int ! {Log, Tool<Repo>}, lh: Int -> Int, th: { x: Int } -> Int) -> Int =\n\
           handle { Log -> lh, Tool<Repo> -> th } in f(0)"
    ));
}

/// Nested handles each subtract one effect; the inner block's row becomes the
/// outer block's body.
#[test]
fn handle_nested_blocks() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         tool Repo : { x: Int } -> Int\n\
         fn nested(f: Int -> Int ! {Log, Tool<Repo>}, lh: Int -> Int, th: { x: Int } -> Int) -> Int =\n\
           handle { Log -> lh } in handle { Tool<Repo> -> th } in f(0)"
    ));
}

/// An arm whose head is not a declared effect is rejected (unknown effect).
#[test]
fn handle_unknown_effect_rejected() {
    insta::assert_snapshot!(check_str(
        "fn bad(h: Int -> Int) -> Int = handle { Bogus -> h } in 0"
    ));
}

/// An arm head applied at the wrong arity is rejected (`Tool` takes one
/// argument).
#[test]
fn handle_effect_arity_mismatch_rejected() {
    insta::assert_snapshot!(check_str(
        "fn bad(h: Int -> Int) -> Int = handle { Tool -> h } in 0"
    ));
}

/// A handler that is not a function is rejected: a bare-label effect has no
/// operation signature, so the handler check is structural.
#[test]
fn handle_non_function_handler_rejected() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         fn bad() -> Int = handle { Log -> 42 } in 0"
    ));
}

// ── install blocks ──────────────────────────────────────────────
//
// An `install` block's row is the body's effects plus the checker-known bare
// effect `Install`; nothing is subtracted, and every installed handler's row
// must be closed and empty.

/// The block types as its body and its row is body ∪ {Install}; `Install`
/// needs no user declaration, in the annotation or otherwise.
#[test]
fn install_adds_install_effect() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         fn f(run: Int -> Int ! {Log}, h: Int -> Int) -> Int ! {Log, Install} =\n\
           install { Log -> h } in run(0)"
    ));
}

/// Installation handles nothing lexically: the body's tool effect stays in
/// the row alongside `Install`.
#[test]
fn install_keeps_body_effects() {
    insta::assert_snapshot!(check_str(
        "tool Repo : { x: Int } -> Int\n\
         fn f(g: Int -> Int ! {Tool<Repo>}, h: { x: Int } -> Int) -> Int ! {Tool<Repo>, Install} =\n\
           install { Tool<Repo> -> h } in g(0)"
    ));
}

/// Installed handlers for user-declared effects must still be pure.
#[test]
fn install_impure_handler_rejected() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         fn bad(run: Int -> Int, h: Int -> Int ! {Log}) -> Int ! {Install} =\n\
           install { Log -> h } in run(0)"
    ));
}

/// An installed handler with an open row is rejected too: an unsolved row
/// promises nothing about the eventual call sites.
#[test]
fn install_open_row_handler_rejected() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         fn bad(run: Int -> Int, h: Int -> Int ! {e}) -> Int ! {Install} =\n\
           install { Log -> h } in run(0)"
    ));
}

/// The structural arm checks are `handle`'s: a non-function handler is
/// rejected, under the install spelling.
#[test]
fn install_non_function_handler_rejected() {
    insta::assert_snapshot!(check_str(
        "effect Log\n\
         fn bad() -> Int ! {Install} = install { Log -> 42 } in 0"
    ));
}

// ── arms over built-in heads ────────────────────────────────────
//
// Emitted code runs only `Tool<…>` arms. An arm over any other built-in head
// is rejected: the effect would still happen, while `handle` dropped it from
// the row. A user-declared head names no operation, so its arm stays legal.

/// The diagnostic codes `source` reports, in order.
fn codes(source: &str) -> Vec<CheckCode> {
    let parsed = hird_parse::parse(source, 0);
    assert!(parsed.is_ok(), "{source}: {:?}", parsed.diagnostics());
    let file = SourceFile::cast(parsed.syntax().clone()).expect("root is a source file");
    hird_check::check(&file, 0)
        .diagnostics
        .iter()
        .map(|d| d.code)
        .collect()
}

/// Tool handlers must be safe to skip on replay, in either kind of block.
#[test]
fn tool_handler_rows_are_closed_and_restricted() {
    for (form, row) in [("handle", ""), ("install", "! {Install}")] {
        for effect in [
            "Tool<Read>",
            "Tool<Log>",
            "Send<Int>",
            "Schedule<Int>",
            "Spawn<Int>",
            "Await<Int>",
            "Install",
            "Stand",
            "Clock",
            "Counter",
            "Gate",
            "Supervise",
            "Custom",
            "Exn<Int>",
            "r",
        ] {
            let source = format!(
                "effect Custom\n\
                 tool Log : {{ n: Int }} -> Int\n\
                 tool Read : {{ n: Int }} -> Int ! {{Exn<String>}}\n\
                 fn f(h: {{ n: Int }} -> Int ! {{{effect}}}) -> () {row} =\n\
                   {form} {{ Tool<Read> -> h }} in ()"
            );
            assert_eq!(codes(&source), [CheckCode::C0051], "{source}");
        }
        let source = format!(
            "tool Read : {{ n: Int }} -> Int\n\
             fn f() -> () {row} = {form} {{ Tool<Read> -> \\a -> read(a) }} in ()"
        );
        assert_eq!(codes(&source), [CheckCode::C0051], "{source}");
    }
}

#[test]
fn tool_handlers_can_raise_only_declared_errors() {
    let source = "tool Read : { n: Int } -> Int\n\
                  fn f() -> Int = handle { Tool<Read> -> \\a -> raise(1) } in read({ n: 1 })";
    assert_eq!(codes(source), [CheckCode::C0051]);
    let source = "tool Read : { n: Int } -> Int ! {Exn<Int>}\n\
                  fn f() -> Int ! {Exn<Int>} =\n\
                    handle { Tool<Read> -> \\a -> raise(1) } in read({ n: 1 })\n\
                  fn install_read() -> () ! {Install} =\n\
                    install { Tool<Read> -> \\a -> raise(1) } in ()";
    assert_eq!(codes(source), []);
}

#[test]
fn handler_only_operations_cannot_escape_through_helpers() {
    for body in [
        "fn main() -> Bool ! {Gate, Approval} = gate_ask(gate(), \"api\")",
        "fn main() ! {Gate, Approval} = gate_take(gate())",
        "fn main() -> Bool ! {Gate, Approval} = gate_answer(gate(), 1, True)",
        "fn main() -> Int ! {Counter, Tally} = tally(counter(), 0)",
        "fn main() ! {Clock, Now} = now(clock())",
        "fn read(c: Counter) -> Bool ! {Tally} = compare_and_set(c, 0, 1)\n\
         fn main() -> Bool ! {Counter, Tally} = read(counter())",
        "fn make(c: Counter) -> ({ n: Int }) -> Int ! {Tally} = \\a -> tally(c, 0)\n\
         tool Read : { n: Int } -> Int\n\
         fn main() -> () ! {Counter, Tally} =\n\
           handle { Tool<Read> -> let c = counter() in let _ = tally(c, 1) in make(c) } in ()",
    ] {
        assert_eq!(codes(body), [CheckCode::C0070], "{body}");
    }
}

#[test]
fn actor_entry_points_reject_handler_effects_and_install() {
    for (effect, helper, code) in [
        ("Clock, Now", "now(clock())", CheckCode::C0070),
        (
            "Gate, Approval",
            "gate_take(gate()).ticket",
            CheckCode::C0070,
        ),
        ("Counter, Tally", "tally(counter(), 0)", CheckCode::C0070),
        (
            "Install",
            "install { Tool<Read> -> \\a -> 1 } in 1",
            CheckCode::C0071,
        ),
    ] {
        for (init, handler) in [
            (
                format!("! {{{effect}}} = helper()"),
                "! {} = Continue(s)".to_owned(),
            ),
            (
                "! {} = n".to_owned(),
                format!("! {{{effect}}} = Continue(helper())"),
            ),
        ] {
            let source = format!(
                "tool Read : {{ n: Int }} -> Int\n\
                 fn helper() -> Int ! {{{effect}}} = {helper}\n\
                 actor Worker {{ state: Int, message: Msg = | Tick,\n\
                   init: fn(n: Int) {init}, handle Tick, s {handler}, }} ! {{{effect}}}"
            );
            assert_eq!(codes(&source), [code], "{source}");
        }
    }
}

#[test]
fn start_arguments_cannot_read_time() {
    let source = "actor Worker { state: Int, message: Msg = | Tick,\n\
                    init: fn(n: Int) ! {} = n, handle Tick, s ! {} = Continue(s), } ! {}\n\
                  supervisor Sup { strategy: one_for_one, intensity: 1, period: 1,\n\
                    children: [{id: w, actor: Worker, start_args: now(clock()), restart: permanent}] }";
    assert_eq!(codes(source), [CheckCode::C0070]);
}

#[test]
fn gates_are_opaque_and_cannot_store_continuations() {
    for source in [
        "tool Leak : { g: Gate } -> Int",
        "type alias Hidden = { g: Gate }\ntool Leak : {} -> Hidden",
    ] {
        assert_eq!(codes(source), [CheckCode::C0032], "{source}");
    }
    for source in [
        "fn f() = gate_take(1)",
        "fn f(g: Gate) = gate_answer(g, True, False)",
        "fn f(g: Gate) = gate_answer(g, 1, 0)",
        "tool Run : { n: Int } -> Bool\n\
         fn mock(a: { n: Int }) -> Bool = True\n\
         fn f(g: Gate) -> () =\n\
           handle { Tool<Run> -> wrap(mock, \\next a -> gate_ask(g, next)) } in ()",
    ] {
        assert_eq!(codes(source), [CheckCode::C0001], "{source}");
    }
}

#[test]
fn counters_are_opaque_and_operations_check_their_arguments() {
    assert_eq!(
        codes("tool Leak : { c: Counter } -> Int"),
        [CheckCode::C0032]
    );
    assert_eq!(
        codes("tool Leak : { n: Int } -> Counter"),
        [CheckCode::C0032]
    );
    for source in [
        "fn f() = tally(1, 0)",
        "fn f(c: Counter) = tally(c, True)",
        "fn f(c: Counter) = compare_and_set(c, 0, False)",
        "fn f(c: Counter) = now(c)",
    ] {
        assert_eq!(codes(source), [CheckCode::C0001], "{source}");
    }
}

/// Every built-in head but `Tool` is C0069 in a `handle` arm and in an
/// `install` arm, and nothing else; the same arms over a user head check.
#[test]
fn arm_over_a_builtin_head_rejected() {
    let blocks = |effect: &str| {
        [
            format!("fn f(h: Int -> Int) -> Int = handle {{ {effect} -> h }} in 0"),
            format!("fn f(h: Int -> Int) -> Int ! {{Install}} = install {{ {effect} -> h }} in 0"),
        ]
    };
    let mut heads = 0;
    for (head, arity) in BUILTIN_EFFECTS.iter().filter(|(head, _)| *head != "Tool") {
        let effect = match arity {
            0 => String::from(*head),
            n => format!("{head}<{}>", vec!["Int"; *n].join(", ")),
        };
        for source in blocks(&effect) {
            assert_eq!(codes(&source), [CheckCode::C0069], "{source}");
        }
        heads += 1;
    }
    assert!(heads >= 12, "only {heads} built-in heads tested");
    for source in blocks("Log") {
        assert_eq!(codes(&format!("effect Log\n{source}")), [], "{source}");
    }
}

/// A `main` declared pure cannot hide an `install` behind a `handle` arm.
#[test]
fn handle_arm_over_install_rejected() {
    insta::assert_snapshot!(check_str(
        "type alias LlmArgs = { prompt: String }\n\
         tool Llm : LlmArgs → String\n\
         fn mock_llm(a: LlmArgs) → String = \"m\"\n\
         fn main() → () =\n\
           handle { Install → \\u -> u } in\n\
           install { Tool<Llm> → mock_llm } in\n\
           ()"
    ));
}

/// An `Exn` arm would catch nothing at run time: the error still ends the
/// process, so the arm is rejected in either form.
#[test]
fn arm_over_exn_rejected() {
    insta::assert_snapshot!(check_str(
        "type DeployError = Failed(String)\n\
         tool Deploy : { env: String } → String ! {Exn<DeployError>}\n\
         fn guarded() → String ! {Tool<Deploy>} =\n\
           handle { Exn<DeployError> → \\e -> \"caught\" } in deploy({ env: \"prod\" })\n\
         fn defaulted() → String ! {Tool<Deploy>, Exn<DeployError>, Install} =\n\
           install { Exn<DeployError> → \\e -> \"caught\" } in deploy({ env: \"prod\" })"
    ));
}

// ── crash and the error-vs-crash boundary ───────────────────────

#[test]
fn crash_fits_a_concrete_result() {
    // `crash!` never returns, so its fresh result variable unifies with the
    // demanded `Int`; the function type is exactly `() → Int`.
    insta::assert_snapshot!(check_str(r#"fn boom() -> Int = crash!("nope")"#));
}

#[test]
fn crash_result_generalizes() {
    // With no annotation, the fresh result stays free and generalizes: the
    // divergent primitive inhabits any result type (`∀a. () → a`).
    insta::assert_snapshot!(check_str(r#"fn boom() = crash!("nope")"#));
}

#[test]
fn panic_is_an_alias_for_crash() {
    insta::assert_snapshot!(check_str(r#"fn boom() -> String = panic!("nope")"#));
}

#[test]
fn crash_message_must_be_a_string() {
    // The single argument is a `String`; a non-string message is a type error.
    insta::assert_snapshot!(check_str(r"fn boom() -> Int = crash!(42)"));
}

#[test]
fn crash_fills_a_match_arm() {
    // One arm yields a value, the other diverges; both are accepted at the
    // arm's `Int` type, so the match still type-checks.
    insta::assert_snapshot!(check_str(
        "type Option<a> = Some(a) | None\n\
         fn unwrap(o: Option<Int>) -> Int = match o { Some(x) -> x, None -> crash!(\"empty\"), }"
    ));
}

#[test]
fn crash_carries_no_effect_but_domain_errors_do() {
    // The type-level error-vs-crash distinction: a recoverable failure is an
    // `Exn` entry in the row (`recover`), while a crash is invisible to the row
    // (`abort` is pure-rowed despite never returning).
    insta::assert_snapshot!(check_str(
        "type ParseError = ParseError(String)\n\
         fn recover(f: Int -> Int ! {Exn<ParseError>}) -> Int ! {Exn<ParseError>} = f(0)\n\
         fn abort() -> Int = crash!(\"unrecoverable\")"
    ));
}

#[test]
fn wrapped_tool_checks_both_functions_and_the_instantiated_row() {
    let declarations = r#"
        extern module "service.erl"
        effect Custom
        tool Read : { n: Int } -> Int ! {Exn<String>}
        extern fn real(a: { n: Int }) -> Int ! {Exn<String>} = "service":"read"
        extern fn other(a: { n: Int }) -> Int ! {Exn<Int>} = "service":"other"
        fn mock(a: { n: Int }) -> Int = a.n
        fn pure(next: { n: Int } -> Int, a: { n: Int }) -> Int = next(a)
        fn forward(next: { n: Int } -> Int ! {r}, a: { n: Int }) -> Int ! {r} = next(a)
    "#;
    for (form, row) in [("handle", ""), ("install", "! {Install}")] {
        for (arm, expected) in [
            ("Tool<Read> -> wrap(mock, forward)", None),
            ("Tool<Read> -> wrap(real, forward)", None),
            ("Tool<Read> -> wrap(real, pure)", Some(CheckCode::C0034)),
            ("Tool<Read> -> wrap(mock, mock)", Some(CheckCode::C0034)),
            (
                r"Tool<Read> -> wrap(mock, \next a -> True)",
                Some(CheckCode::C0034),
            ),
            (
                r"Tool<Read> -> wrap(\a -> True, forward)",
                Some(CheckCode::C0034),
            ),
            (
                r"Tool<Read> -> wrap(real, \next a -> real(a))",
                Some(CheckCode::C0066),
            ),
            ("Tool<Read> -> wrap(mock, real)", Some(CheckCode::C0066)),
            (
                r"Tool<Read> -> wrap(other, \next a -> 0)",
                Some(CheckCode::C0068),
            ),
            (
                r"Tool<Read> -> wrap(mock, \next a -> read(a))",
                Some(CheckCode::C0051),
            ),
            (
                r"Tool<Read> -> wrap(\a -> read(a), \next a -> 0)",
                Some(CheckCode::C0051),
            ),
            ("Custom -> wrap(mock, forward)", Some(CheckCode::C0034)),
        ] {
            let source = format!("{declarations}fn f() -> () {row} = {form} {{ {arm} }} in ()");
            assert_eq!(
                codes(&source),
                expected.as_slice(),
                "{}",
                check_str(&source)
            );
        }
    }
}
