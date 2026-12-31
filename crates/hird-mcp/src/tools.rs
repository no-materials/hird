// Copyright 2026 the Hird Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The introspection tools the server exposes, and their dispatch.
//!
//! Every tool takes a `file` argument, compiles its directory through
//! [`Cache`], and answers from the compiled artifacts: the checker's side
//! tables, the lowered IR, and the actor/effect graph. Symbol arguments
//! resolve as the file's own source would — a local definition, a
//! selectively imported member, or `Qualifier.member` — so the answer may
//! come from, and name, a sibling module's file. Failures are
//! [`ToolError`]s — a stable machine code, a message, and optional
//! structured data — which the server renders as `isError` tool results,
//! never as protocol errors.

use std::collections::BTreeSet;

use hird_ast::Decl;
use hird_check::NodeKey;
use hird_ir::{ActorNode, EFFECT_GRAPH_SCHEMA_VERSION, EffectRowRef, IrDecl, IrExpr, MessageNode};
use hird_types::{EffectRow, Name, Type};
use serde_json::{Value, json};

use crate::analysis::{Cache, Definition, Module, Program, Query, offset_of, tool_fn_name};

/// A failed tool call: a stable code, a message, and optional details.
#[derive(Debug)]
pub(crate) struct ToolError {
    /// The machine-readable error code (`file_not_found`, `parse_error`,
    /// `check_error`, `not_found`, `invalid_params`, …).
    pub(crate) code: &'static str,
    /// The human-readable message.
    pub(crate) message: String,
    /// Structured details (diagnostics, available names), when useful.
    pub(crate) data: Option<Value>,
}

impl ToolError {
    /// A tool error with no extra data.
    pub(crate) fn new(code: &'static str, message: String) -> Self {
        Self {
            code,
            message,
            data: None,
        }
    }

    /// A tool error carrying structured details.
    pub(crate) fn with_data(code: &'static str, message: String, data: Value) -> Self {
        Self {
            code,
            message,
            data: Some(data),
        }
    }

    /// The error as the structured payload of an `isError` tool result.
    pub(crate) fn to_value(&self) -> Value {
        let mut error = json!({ "code": self.code, "message": self.message });
        if let Some(data) = &self.data {
            error["data"] = data.clone();
        }
        json!({ "error": error })
    }
}

/// The default `get_context_for_symbol` token budget.
const DEFAULT_BUDGET: usize = 400;

/// Behaviour every tool shares, appended to each description so a client
/// reading one tool in isolation still learns it.
const COMMON_BEHAVIOUR: &str = "Read-only: compiles the file's directory in memory (cached \
    until a sibling changes) and writes or executes nothing. Failures are `isError` results \
    with a stable `error.code`: `file_not_found`, `read_error`, `invalid_params`, and, for \
    every tool but `check_file`, `parse_error` or `check_error` carrying coded diagnostics in \
    `error.data.diagnostics` (the shape `check_file` returns).";

/// The MCP annotations every tool shares: a titled, read-only, idempotent,
/// closed-world query.
fn annotations(title: &str) -> Value {
    json!({
        "title": title,
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false,
    })
}

/// One tool descriptor: `description` plus the shared behaviour, an input
/// schema over `properties` (required unless the property declares a
/// `default`), and an output schema over `output` (all required unless
/// nullable).
fn descriptor(
    name: &str,
    title: &str,
    description: &str,
    properties: Value,
    output: Value,
    nullable: &[&str],
) -> Value {
    let keys = |schema: &Value| -> Vec<String> {
        schema
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    };
    let required_inputs: Vec<&String> = properties
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(_, schema)| schema.get("default").is_none())
                .map(|(k, _)| k)
                .collect()
        })
        .unwrap_or_default();
    let required: Vec<String> = keys(&output)
        .into_iter()
        .filter(|k| !nullable.contains(&k.as_str()))
        .collect();
    json!({
        "name": name,
        "title": title,
        "description": format!("{description} {COMMON_BEHAVIOUR}"),
        "annotations": annotations(title),
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required_inputs,
        },
        "outputSchema": {
            "type": "object",
            "properties": output,
            "required": required,
        },
    })
}

/// The tool descriptors served by `tools/list`.
pub(crate) fn descriptors() -> Value {
    let file = json!({
        "type": "string",
        "description": "Path to a .hird source file, absolute or relative to the server's \
                        working directory. Every .hird file in its directory is compiled \
                        with it as one program, so imported names resolve; answers may name \
                        a sibling file.",
    });
    let symbol = |what: &str| {
        json!({
            "type": "string",
            "description": format!(
                "{what}, as the file's source would write it: a local definition, a member \
                 imported with `use Mod.{{name}}`, or `Qualifier.name` through `use Mod`."
            ),
        })
    };
    let actor_name = |what: &str| {
        json!({
            "type": "string",
            "description": format!(
                "{what}: a local actor, or a sibling module's as `Qualifier.name` through \
                 `use Mod` (or `Module.name` for any module of the program). An unknown \
                 name fails with `not_found` and `error.data.available_actors`."
            ),
        })
    };
    let string = json!({ "type": "string" });
    let nullable_string = json!({ "type": ["string", "null"] });
    let integer = json!({ "type": "integer" });
    let effect_row = json!({
        "type": "object",
        "description": "An effect row: `effects` (each with `head`, `args`, `display`), \
                        an optional `tail` row variable, and its `display` string.",
    });
    let display_type = json!({
        "type": "object",
        "description": "A type, with its `display` string as Hirð prints it.",
    });
    let diagnostic = json!({
        "type": "object",
        "properties": {
            "file": string,
            "code": string,
            "severity": { "type": "string", "enum": ["Error", "Warning"] },
            "message": string,
            "help": nullable_string,
            "line": integer,
            "column": integer,
            "end_line": integer,
            "end_column": integer,
            "related": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "message": string,
                        "line": integer,
                        "column": integer,
                        "end_line": integer,
                        "end_column": integer,
                    },
                    "required": ["message", "line", "column", "end_line", "end_column"],
                },
            },
        },
        "required": [
            "file", "code", "severity", "message", "help", "line", "column", "end_line",
            "end_column", "related",
        ],
    });
    json!([
        descriptor(
            "check_file",
            "Check program",
            "Check a .hird file's whole program and return every diagnostic, warnings \
             included. Use it as the first and last step of an edit: nothing else reports \
             a warning, and the other tools fail on the first error instead of listing \
             them all. Returns `ok` (no diagnostic of severity `Error` anywhere in the \
             program) and `diagnostics` across every file of the directory, each with \
             `file`, a stable `code` (`P…` parse, `C…` check, both documented in \
             docs/writing-hird-llm.md), `severity`, `message`, nullable `help`, a 1-based \
             character position (`line`/`column` to an exclusive `end_line`/`end_column`), \
             and `related` locations in the same file. Parse and type errors are results \
             here, never `isError`.",
            json!({ "file": file }),
            json!({
                "file": string,
                "ok": { "type": "boolean" },
                "diagnostics": { "type": "array", "items": diagnostic },
            }),
            &[],
        ),
        descriptor(
            "list_definitions",
            "Outline module",
            "Outline a .hird module: every name its top-level declarations bind, in source \
             order, plus its imports. Use it to orient in a module before choosing which \
             symbols to pull in with `get_context_for_symbol`; it is cheap (no bodies, no \
             effect graph) and the only tool that names a module's symbols without a failed \
             lookup. Returns `module`, `imports` (each with the imported `module` as \
             written, its defining `file`, the `qualifier` a whole-module import binds or \
             null, and the `members` a selective import binds unqualified), and \
             `definitions`, each with `name`, `kind` (the \
             kinds `lookup_definition` reports: a `type` also lists each `constructor`, a \
             `tool` its generated `tool_function`, an `actor` its `message_type` and each \
             `message_constructor`), `line`, a one-line `signature`, nullable `doc`, and \
             `approx_tokens` (the signature's estimated cost at ~4 characters per token, so \
             a `get_context_for_symbol` budget of at least that keeps the signature whole).",
            json!({ "file": file }),
            json!({
                "file": string,
                "module": string,
                "imports": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "module": string,
                            "file": nullable_string,
                            "qualifier": nullable_string,
                            "members": { "type": "array", "items": string },
                        },
                        "required": ["module", "file", "qualifier", "members"],
                    },
                },
                "definitions": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": string,
                            "kind": string,
                            "line": integer,
                            "signature": string,
                            "doc": nullable_string,
                            "approx_tokens": integer,
                        },
                        "required": [
                            "name", "kind", "line", "signature", "doc", "approx_tokens",
                        ],
                    },
                },
            }),
            &[],
        ),
        descriptor(
            "infer_type",
            "Infer expression type",
            "Infer the type and effect row of the expression at a source location \
             (1-based line and character column) in a .hird file. Use it for 'what is the \
             type here', including local bindings, sub-expressions, and names inside \
             `use` lists; for a named top-level definition prefer `lookup_definition`, \
             and for a function's effects with explanations prefer `explain_effect_row`. \
             Returns `token` (the source token found at the location), `type` (the \
             normalized type as Hirð prints it), and `effect_row` (the row of a \
             function-typed expression, `{}` otherwise). A location outside the file is \
             `invalid_params`; one with no typed expression is `not_found`.",
            json!({
                "file": file,
                "line": {
                    "type": "integer",
                    "description": "1-based source line of the expression.",
                },
                "column": {
                    "type": "integer",
                    "description": "1-based character (not byte) column. Any position \
                                    inside the expression's token works; when several \
                                    tokens touch it an identifier is preferred.",
                },
            }),
            json!({
                "file": string,
                "line": integer,
                "column": integer,
                "token": string,
                "type": string,
                "effect_row": string,
            }),
            &[],
        ),
        descriptor(
            "lookup_definition",
            "Look up definition",
            "Look up a top-level definition by name: defining file and line, kind, type, \
             and doc comment. Use it first to locate or identify a symbol; use \
             `get_context_for_symbol` when you also want effects, callers, and callees, \
             `explain_effect_row` to interpret a function's effects, and \
             `render_ir_fragment` for its body. Returns `kind` (`function`, `type`, \
             `type alias`, `constructor`, `effect`, `tool`, `tool_function`, `actor`, \
             `message_type`, `message_constructor`, `supervisor`, or `extern`), `line`, \
             and nullable `type` (for a `type alias`, the type it expands to) and `doc`; \
             `file` is the sibling module when the name is imported. An \
             unknown name is `not_found`, with every name in the file's scope in \
             `error.data.available`.",
            json!({ "file": file, "name": symbol("The definition's name") }),
            json!({
                "file": string,
                "name": string,
                "kind": string,
                "line": integer,
                "type": nullable_string,
                "doc": nullable_string,
            }),
            &["type", "doc"],
        ),
        descriptor(
            "explain_effect_row",
            "Explain effect row",
            "Explain a function's effect row: the canonical row plus a one-sentence \
             explanation of each effect. Use it for 'what may this function do' or to \
             interpret an unfamiliar effect. It covers one named function (a tool name \
             explains the tool's generated function, `Tool<Name>` included); use \
             `infer_type` for an arbitrary expression's row and `emit_actor_effect_graph` \
             for what an actor transitively does. Returns `name` (the function explained), \
             `type`, `effect_row`, `open` (the row ends in a row variable, so it may carry \
             more effects than listed), `pure` (closed and empty), and `effects`, each \
             with `effect` and `explanation`. A name that is not a function (a type, an \
             actor, …) is `not_a_function`; an unknown name is `not_found` with the \
             available names in `error.data.available`.",
            json!({ "file": file, "fn_name": symbol("The function's name") }),
            json!({
                "file": string,
                "name": string,
                "type": string,
                "effect_row": string,
                "open": { "type": "boolean" },
                "pure": { "type": "boolean" },
                "effects": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "effect": string,
                            "explanation": string,
                        },
                        "required": ["effect", "explanation"],
                    },
                },
            }),
            &[],
        ),
        descriptor(
            "render_ir_fragment",
            "Render IR fragment",
            "Render the typed intermediate representation (IR) of one top-level definition \
             as JSON. Use it when the exact lowered structure matters: desugared bodies, \
             the resolved type on every node, a tool's generated function. The IR is \
             verbose and follows the compiler's declaration serialization, so for a \
             human-oriented view prefer `get_context_for_symbol` or `lookup_definition`. \
             Returns `module`, `name`, and `ir` (the serialized declaration). An unknown \
             name is `not_found` with the available names in `error.data.available`; a \
             type alias is `no_ir` (aliases are expanded before lowering) with its \
             expansion in `error.data.expansion`.",
            json!({ "file": file, "name": symbol("The definition's name") }),
            json!({
                "file": string,
                "module": string,
                "name": string,
                "ir": {
                    "type": "object",
                    "description": "The declaration, as the compiler serializes its IR.",
                },
            }),
            &[],
        ),
        descriptor(
            "explain_actor_protocol",
            "Explain actor protocol",
            "Describe one actor's protocol: its message type and constructors, state type, \
             init parameters and effects, per-handler effect rows, and the declared effect \
             summary. Use it to learn how to talk to an actor or what each handler may \
             do; use `emit_actor_effect_graph` for the actors, supervisors, and tools it \
             reaches transitively, and `lookup_definition` if you only need its location. \
             Returns `actor` with `name`, `line`, `state`, `message` (`name`, \
             `constructors`), `init` (`params`, `effects`), `handlers` (`message`, \
             `effects`), and `effects`; types and rows carry a `display` string. \
             `actor_name` resolves like any symbol: a local actor, a selectively \
             imported one, or `Qualifier.name` through a `use`; `module` and `file` name \
             the defining module.",
            json!({ "file": file, "actor_name": actor_name("The actor's name, as the file would write it (`Planner`, `Fleet.Planner`)") }),
            json!({
                "module": string,
                "file": string,
                "actor": {
                    "type": "object",
                    "properties": {
                        "name": string,
                        "line": integer,
                        "state": display_type,
                        "message": { "type": "object" },
                        "init": { "type": "object" },
                        "handlers": { "type": "array" },
                        "effects": effect_row,
                    },
                    "required": [
                        "name", "line", "state", "message", "init", "handlers", "effects",
                    ],
                },
            }),
            &[],
        ),
        descriptor(
            "emit_actor_effect_graph",
            "Emit actor effect graph",
            "Emit the actor/effect graph rooted at one actor: every actor reachable through \
             `Send`, `Await`, `Spawn`, and `Schedule` effects (matched by message type), \
             every supervisor of an included actor together with its whole child set, and \
             every tool an included actor's effect summary names. Use it for 'what does \
             this actor transitively do or depend on'; effect rows are per-process, so no \
             single signature shows this. Use `explain_actor_protocol` for one actor's own \
             interface and `get_context_budget` to gauge the size before requesting it. \
             The reach spans the whole program: a row's type names resolve through \
             the naming module's imports, so a sibling module's actors, supervisors, \
             and tools are included and same-named declarations in two modules stay \
             distinct. Returns `schema_version` (1), `module` (the root's), `root`, and \
             the included `actors`, `supervisors`, and `tools`, whose nodes share the \
             shape of `hird emit-effect-graph --json` plus a `module` tag; declarations \
             the root does not reach are omitted.",
            json!({ "file": file, "actor_name": actor_name("The root actor's name, as the file would write it (`Planner`, `Fleet.Planner`)") }),
            json!({
                "schema_version": integer,
                "module": string,
                "root": string,
                "actors": { "type": "array", "items": { "type": "object" } },
                "supervisors": { "type": "array", "items": { "type": "object" } },
                "tools": { "type": "array", "items": { "type": "object" } },
            }),
            &[],
        ),
        descriptor(
            "get_context_for_symbol",
            "Summarize symbol for context",
            "Summarize one symbol for an LLM prompt within an approximate token budget: \
             signature, effect row, doc comment, callers, and callees, added in that order \
             while they fit. Use it as the default way to bring a symbol into context; use \
             `lookup_definition` for just the location, `explain_effect_row` for effect \
             explanations, and `render_ir_fragment` for the full body. Returns `kind`, \
             the `budget` applied, `summary` (prompt-ready text), `approx_tokens` (its \
             estimated cost at ~4 characters per token), and `omitted` (the sections that \
             did not fit). The signature is always present, truncated when the budget is \
             smaller than it. An unknown name is `not_found` with the available names in \
             `error.data.available`.",
            json!({
                "file": file,
                "name": symbol("The symbol's name"),
                "budget": {
                    "type": "integer",
                    "default": DEFAULT_BUDGET,
                    "description": format!(
                        "Approximate token budget for the summary, at ~4 characters per \
                         token; optional, {DEFAULT_BUDGET} when omitted. A section that \
                         does not fit is dropped whole and named in `omitted`; only the \
                         signature is truncated."
                    ),
                },
            }),
            json!({
                "file": string,
                "symbol": string,
                "kind": string,
                "budget": integer,
                "approx_tokens": integer,
                "summary": string,
                "omitted": { "type": "array", "items": string },
            }),
            &[],
        ),
        descriptor(
            "get_context_budget",
            "Estimate context budget",
            "Estimate the token cost of loading a file's declarations into an LLM context \
             window, per category: types, effects, actors, supervisors, tools, and \
             function signatures. Use it before pulling a module in wholesale, to choose \
             between `get_context_for_symbol` calls and a full read, or to pick a \
             `budget`; it names no individual symbols. Returns `approx_tokens` with \
             `types`, `effects`, `actors`, `supervisors`, `tools`, `functions`, and \
             `total`, estimated at ~4 characters per token from one-line signatures, and \
             a `note` restating that. Fails only when the file is unreadable or has parse \
             or type errors.",
            json!({ "file": file }),
            json!({
                "file": string,
                "module": string,
                "approx_tokens": {
                    "type": "object",
                    "properties": {
                        "types": integer,
                        "effects": integer,
                        "actors": integer,
                        "supervisors": integer,
                        "tools": integer,
                        "functions": integer,
                        "total": integer,
                    },
                    "required": [
                        "types", "effects", "actors", "supervisors", "tools", "functions",
                        "total",
                    ],
                },
                "note": string,
            }),
            &[],
        ),
    ])
}

/// Whether `tool` is one of the tools this server serves.
pub(crate) fn is_known(tool: &str) -> bool {
    matches!(
        tool,
        "check_file"
            | "list_definitions"
            | "infer_type"
            | "lookup_definition"
            | "explain_effect_row"
            | "render_ir_fragment"
            | "explain_actor_protocol"
            | "emit_actor_effect_graph"
            | "get_context_for_symbol"
            | "get_context_budget"
    )
}

/// Dispatches one tool call.
pub(crate) fn call(cache: &mut Cache, tool: &str, args: &Value) -> Result<Value, ToolError> {
    let file = str_arg(args, "file")?;
    if tool == "check_file" {
        return check_file(cache.program(file)?, file);
    }
    let query = cache.query(file)?;
    match tool {
        "list_definitions" => list_definitions(query),
        "infer_type" => infer_type(query, args),
        "lookup_definition" => lookup_definition(query, args),
        "explain_effect_row" => explain_effect_row(query, args),
        "render_ir_fragment" => render_ir_fragment(query, args),
        "explain_actor_protocol" => explain_actor_protocol(query, args),
        "emit_actor_effect_graph" => emit_actor_effect_graph(query, args),
        "get_context_for_symbol" => get_context_for_symbol(query, args),
        "get_context_budget" => get_context_budget(query),
        _ => Err(ToolError::new(
            "invalid_params",
            format!("unknown tool `{tool}`"),
        )),
    }
}

// ── the tools ────────────────────────────────────────────────────

/// `check_file(file)` — every diagnostic of the file's program, and whether
/// it is free of errors.
fn check_file(program: &Program, file: &str) -> Result<Value, ToolError> {
    Ok(json!({
        "file": file,
        "ok": !program.has_errors(),
        "diagnostics": program.diagnostics(),
    }))
}

/// `list_definitions(file)` — the module outline: every bound name in
/// source order with kind, line, one-line signature, doc, and the
/// signature's token cost, plus the module's imports.
fn list_definitions(query: Query<'_>) -> Result<Value, ToolError> {
    let module = query.module;
    let imports: Vec<Value> = module
        .imports
        .iter()
        .map(|import| {
            let file = import
                .target
                .and_then(|i| query.program.modules.get(i))
                .map(|m| m.file.as_str());
            json!({
                "module": import.module,
                "file": file,
                "qualifier": import.qualifier,
                "members": import.selected,
            })
        })
        .collect();
    let definitions: Vec<Value> = module
        .definitions
        .iter()
        .map(|definition| {
            let signature = definition_signature(module, definition);
            json!({
                "name": definition.name,
                "kind": definition.kind,
                "line": definition.line,
                "signature": signature,
                "doc": definition.doc,
                "approx_tokens": estimate_tokens(&signature),
            })
        })
        .collect();
    Ok(json!({
        "file": module.file,
        "module": module.name,
        "imports": imports,
        "definitions": definitions,
    }))
}

/// `infer_type(file, line, column)` — the inferred type (and effect row, for
/// function-typed expressions) at a source location.
fn infer_type(query: Query<'_>, args: &Value) -> Result<Value, ToolError> {
    let module = query.module;
    let line = usize_arg(args, "line")?;
    let column = usize_arg(args, "column")?;
    let offset = offset_of(&module.source, line, column).ok_or_else(|| {
        ToolError::new(
            "invalid_params",
            format!("{line}:{column} is outside `{}`", module.file),
        )
    })?;
    let token = module
        .token_at(offset)
        .ok_or_else(|| ToolError::new("not_found", format!("no token at {line}:{column}")))?;
    let ty = module
        .checked
        .type_at(NodeKey::of_token(&token))
        .or_else(|| {
            token
                .ancestors()
                .find_map(|node| module.checked.type_at(NodeKey::of_node(node)))
        })
        .or_else(|| {
            // A name outside any expression (a declaration or `use` member):
            // its binding, wherever it is defined.
            (token.kind() == hird_parse::SyntaxKind::IDENT)
                .then(|| query.resolve(token.text()))
                .flatten()
                .and_then(|(defining, name)| defining.checked.bindings.get(name))
        })
        .ok_or_else(|| {
            ToolError::new(
                "not_found",
                format!("no typed expression at {line}:{column}"),
            )
        })?
        .normalized();
    let effect_row = fn_row(&ty).map_or_else(|| String::from("{}"), |row| format!("{row}"));
    Ok(json!({
        "file": module.file,
        "line": line,
        "column": column,
        "token": token.text(),
        "type": format!("{ty}"),
        "effect_row": effect_row,
    }))
}

/// `lookup_definition(file, name)` — location, type, doc, and kind of a
/// top-level definition.
fn lookup_definition(query: Query<'_>, args: &Value) -> Result<Value, ToolError> {
    let requested = str_arg(args, "name")?;
    let (module, name) = query
        .resolve(requested)
        .ok_or_else(|| not_found(query, requested))?;
    let definition = module
        .definitions
        .iter()
        .find(|d| d.name == name)
        .ok_or_else(|| not_found(query, name))?;
    let ty = module
        .checked
        .bindings
        .get(name)
        .or_else(|| match definition.kind {
            "tool" => module.checked.bindings.get(&tool_fn_name(name)),
            "type alias" => module.checked.aliases.get(&Name::new(name)),
            _ => None,
        })
        .map(|ty| format!("{}", ty.normalized()));
    Ok(json!({
        "file": module.file,
        "name": definition.name,
        "kind": definition.kind,
        "line": definition.line,
        "type": ty,
        "doc": definition.doc,
    }))
}

/// `explain_effect_row(file, fn_name)` — a function's effect row with each
/// effect explained.
fn explain_effect_row(query: Query<'_>, args: &Value) -> Result<Value, ToolError> {
    let requested = str_arg(args, "fn_name")?;
    let (module, name) = query
        .resolve(requested)
        .ok_or_else(|| not_found(query, requested))?;
    let definition = module
        .definitions
        .iter()
        .find(|d| d.name == name)
        .ok_or_else(|| not_found(query, requested))?;
    // A tool declaration is explained through the function it generates.
    let name = match definition.kind {
        "tool" => tool_fn_name(name),
        _ => String::from(name),
    };
    let ty = module
        .checked
        .bindings
        .get(&name)
        .ok_or_else(|| {
            ToolError::new(
                "not_a_function",
                format!("`{requested}` is a {}, not a function", definition.kind),
            )
        })?
        .normalized();
    let row = fn_row(&ty).ok_or_else(|| {
        ToolError::new(
            "not_a_function",
            format!("`{name}` has type `{ty}`, which is not a function type"),
        )
    })?;
    let effects: Vec<Value> = row
        .effects()
        .map(|effect| {
            json!({
                "effect": format!("{effect}"),
                "explanation": explain_effect(
                    &format!("{}", effect.head()),
                    effect.args().first().map(|arg| format!("{arg}")),
                ),
            })
        })
        .collect();
    let open = row.tail().is_some();
    Ok(json!({
        "file": module.file,
        "name": name,
        "type": format!("{ty}"),
        "effect_row": format!("{row}"),
        "open": open,
        "pure": effects.is_empty() && !open,
        "effects": effects,
    }))
}

/// `render_ir_fragment(file, name)` — the typed IR of one definition.
fn render_ir_fragment(query: Query<'_>, args: &Value) -> Result<Value, ToolError> {
    let name = str_arg(args, "name")?;
    if let Some((module, alias)) = find_alias(query, name) {
        return Err(ToolError::with_data(
            "no_ir",
            format!(
                "`{name}` is a type alias; aliases are expanded before lowering and have no IR"
            ),
            json!({ "file": module.file, "expansion": format!("{alias}") }),
        ));
    }
    let (module, decl) = find_decl(query, name)?;
    let ir = serde_json::to_value(decl)
        .map_err(|e| ToolError::new("internal", format!("cannot serialize IR: {e}")))?;
    Ok(json!({
        "file": module.file,
        "module": module.name,
        "name": decl_name(decl),
        "ir": ir,
    }))
}

/// `explain_actor_protocol(file, actor_name)` — an actor's mailbox, state,
/// init, handlers, and effect summary. The actor resolves like any symbol:
/// local, selectively imported, or `Qualifier.name`.
fn explain_actor_protocol(query: Query<'_>, args: &Value) -> Result<Value, ToolError> {
    let (module, actor) = resolve_actor(query, str_arg(args, "actor_name")?)?;
    let actor = serde_json::to_value(actor)
        .map_err(|e| ToolError::new("internal", format!("cannot serialize actor: {e}")))?;
    Ok(json!({
        "module": module.name,
        "file": module.file,
        "actor": actor,
    }))
}

/// A graph node located in its module: `(module index, declaration name)`.
type Located<'a> = (usize, &'a str);

/// `emit_actor_effect_graph(file, actor_name)` — the subgraph reachable from
/// one actor across the whole program: actors (following
/// `Send`/`Await`/`Spawn`/`Schedule` message types), supervisors of included
/// actors (and their whole child sets), and every tool named by an included
/// actor's effect summary. Every type name in a row resolves through the
/// naming module's own scope, so two modules' same-named declarations stay
/// distinct; every emitted node is tagged with its `module`.
fn emit_actor_effect_graph(query: Query<'_>, args: &Value) -> Result<Value, ToolError> {
    let (root_module, root) = resolve_actor(query, str_arg(args, "actor_name")?)?;
    let program = query.program;
    let index_of = |module: &Module| {
        program
            .modules
            .iter()
            .position(|m| std::ptr::eq(m, module))
            .expect("a program module")
    };
    // A graph for every module; a module with type errors has none and
    // contributes nothing.
    let graphs: Vec<Option<&hird_ir::EffectGraph>> =
        program.modules.iter().map(|m| m.graph().ok()).collect();
    // The module `name` refers to from `module`'s scope, with its bare
    // member name.
    let resolve = |module: usize, name: &str| -> Option<Located<'_>> {
        let scope = Query {
            program,
            module: &program.modules[module],
        };
        let (target, member) = scope.resolve(name)?;
        Some((index_of(target), member))
    };

    let mut actors: BTreeSet<Located<'_>> = BTreeSet::from([(index_of(root_module), &*root.name)]);
    let mut supervisors: BTreeSet<Located<'_>> = BTreeSet::new();
    let mut tools: BTreeSet<Located<'_>> = BTreeSet::new();
    loop {
        let before = (actors.len(), supervisors.len(), tools.len());
        let current: Vec<(usize, &ActorNode)> = actors
            .iter()
            .filter_map(|&(m, name)| {
                let actor = graphs[m]?.actors.iter().find(|a| a.name == name)?;
                Some((m, actor))
            })
            .collect();
        for (m, actor) in current {
            for effect in &actor.effects.effects {
                let Some(arg) = effect.args.first() else {
                    continue;
                };
                let Some((target, member)) = resolve(m, &arg.display) else {
                    continue;
                };
                let Some(graph) = graphs[target] else {
                    continue;
                };
                match effect.head.as_str() {
                    "Tool" => {
                        if let Some(tool) = graph.tools.iter().find(|t| t.name == member) {
                            tools.insert((target, &tool.name));
                        }
                    }
                    "Send" | "Await" | "Spawn" | "Schedule" => {
                        if let Some(actor) = graph.actors.iter().find(|a| a.message.name == member)
                        {
                            actors.insert((target, &actor.name));
                        }
                    }
                    _ => {}
                }
            }
        }
        // Child specs name actors of their own module.
        for (m, graph) in graphs.iter().enumerate() {
            let Some(graph) = graph else {
                continue;
            };
            for sup in &graph.supervisors {
                if sup
                    .children
                    .iter()
                    .any(|c| actors.contains(&(m, c.actor.as_str())))
                {
                    supervisors.insert((m, &sup.name));
                    for child in &sup.children {
                        if let Some(actor) = graph.actors.iter().find(|a| a.name == child.actor) {
                            actors.insert((m, &actor.name));
                        }
                    }
                }
            }
        }
        if before == (actors.len(), supervisors.len(), tools.len()) {
            break;
        }
    }

    // Program order, then source order, each node tagged with its module.
    let mut included_actors = Vec::new();
    let mut included_supervisors = Vec::new();
    let mut included_tools = Vec::new();
    for (m, graph) in graphs.iter().enumerate() {
        let Some(graph) = graph else {
            continue;
        };
        let module = graph.module.as_str();
        for actor in graph
            .actors
            .iter()
            .filter(|a| actors.contains(&(m, &*a.name)))
        {
            included_actors.push(tagged(actor, module)?);
        }
        for sup in graph
            .supervisors
            .iter()
            .filter(|s| supervisors.contains(&(m, &*s.name)))
        {
            included_supervisors.push(tagged(sup, module)?);
        }
        for tool in graph
            .tools
            .iter()
            .filter(|t| tools.contains(&(m, &*t.name)))
        {
            included_tools.push(tagged(tool, module)?);
        }
    }
    Ok(json!({
        "schema_version": EFFECT_GRAPH_SCHEMA_VERSION,
        "module": root_module.name,
        "root": root.name,
        "actors": included_actors,
        "supervisors": included_supervisors,
        "tools": included_tools,
    }))
}

/// `node` as JSON with a `module` tag added.
fn tagged(node: &impl serde::Serialize, module: &str) -> Result<Value, ToolError> {
    let mut value = serde_json::to_value(node)
        .map_err(|e| ToolError::new("internal", format!("cannot serialize graph node: {e}")))?;
    if let Some(object) = value.as_object_mut() {
        object.insert("module".into(), Value::from(module));
    }
    Ok(value)
}

/// `get_context_for_symbol(file, name, budget)` — a prompt-ready summary of
/// a symbol, assembled section by section (signature, effects, doc, callers,
/// callees) while it fits the token budget.
fn get_context_for_symbol(query: Query<'_>, args: &Value) -> Result<Value, ToolError> {
    let budget = match args.get("budget") {
        Some(_) => usize_arg(args, "budget")?,
        None => DEFAULT_BUDGET,
    };
    let name = str_arg(args, "name")?;
    let doc = |module: &Module, name: &str| {
        module
            .definitions
            .iter()
            .find(|d| d.name == name && d.doc.is_some())
            .and_then(|d| d.doc.clone())
            .map(|doc| ("doc", format!("doc: {doc}")))
    };
    // An alias has a signature and a doc, nothing else: no row, no body to
    // call from, and its uses are expanded away before lowering.
    let (module, decl_name, kind, sections): (&Module, &str, &str, Vec<(&str, String)>) =
        match find_alias(query, name) {
            Some((module, alias)) => {
                let name = alias_name(query, name);
                let mut sections = vec![("signature", format!("type alias {name} = {alias}"))];
                sections.extend(doc(module, name));
                (module, name, "type alias", sections)
            }
            None => {
                let (module, decl) = find_decl(query, name)?;
                let decl_name = decl_name(decl);
                let mut sections = vec![("signature", header_line(module, decl))];
                if let Some(row) = effects_line(module, decl) {
                    sections.push(("effects", row));
                }
                sections.extend(doc(module, decl_name));
                let (callers, callees) = call_graph(query, module, decl);
                if !callers.is_empty() {
                    sections.push(("callers", format!("callers: {}", callers.join(", "))));
                }
                if !callees.is_empty() {
                    sections.push(("callees", format!("callees: {}", callees.join(", "))));
                }
                (module, decl_name, decl_kind(decl), sections)
            }
        };

    let mut summary = String::new();
    let mut omitted: Vec<&str> = Vec::new();
    for (section, text) in &sections {
        let text = if summary.is_empty() && estimate_tokens(text) > budget {
            // The signature is the one section always worth truncating into
            // the budget rather than dropping.
            truncate_to(text, budget)
        } else {
            text.clone()
        };
        let joined = if summary.is_empty() {
            text
        } else {
            format!("{summary}\n{text}")
        };
        if !summary.is_empty() && estimate_tokens(&joined) > budget {
            omitted.push(section);
            continue;
        }
        summary = joined;
    }

    Ok(json!({
        "file": module.file,
        "symbol": decl_name,
        "kind": kind,
        "budget": budget,
        "approx_tokens": estimate_tokens(&summary),
        "summary": summary,
        "omitted": omitted,
    }))
}

/// `get_context_budget(file)` — approximate per-category token costs of the
/// file's declarations, at ~4 characters per token.
fn get_context_budget(query: Query<'_>) -> Result<Value, ToolError> {
    let module = query.module;
    let graph = module.graph()?;
    let mut types = 0;
    let mut functions = 0;
    let mut effects: BTreeSet<String> = BTreeSet::new();
    for decl in &module.ir()?.declarations {
        match decl {
            IrDecl::Type(_) => types += estimate_tokens(&header_line(module, decl)),
            IrDecl::Fn(_) | IrDecl::Extern(_) => {
                functions += estimate_tokens(&header_line(module, decl));
            }
            IrDecl::Tool(_) | IrDecl::Actor(_) | IrDecl::Supervisor(_) => {}
        }
        if let Some(ty) = module.checked.bindings.get(decl_name(decl)) {
            let ty = ty.normalized();
            if let Some(row) = fn_row(&ty) {
                effects.extend(row.effects().map(|e| format!("{e}")));
            }
        }
    }
    // Aliases are erased before IR; they cost what their declarations say.
    for (name, alias) in &module.checked.aliases {
        types += estimate_tokens(&format!("type alias {name} = {}", alias.normalized()));
    }
    let actors: usize = graph
        .actors
        .iter()
        .map(|actor| {
            effects.extend(actor.effects.effects.iter().map(|e| e.display.clone()));
            estimate_tokens(&actor_header(actor))
                + estimate_row(&actor.effects)
                + actor
                    .handlers
                    .iter()
                    .map(|h| estimate_tokens(&h.message) + estimate_row(&h.effects))
                    .sum::<usize>()
        })
        .sum();
    let supervisors: usize = graph
        .supervisors
        .iter()
        .map(|sup| {
            estimate_tokens(&format!(
                "supervisor {} — {}, intensity {}/{}s, children: {}",
                sup.name,
                sup.strategy,
                sup.intensity,
                sup.period,
                sup.children
                    .iter()
                    .map(|c| format!("{}: {} ({})", c.id, c.actor, c.restart))
                    .collect::<Vec<_>>()
                    .join(", "),
            ))
        })
        .sum();
    let tools: usize = graph
        .tools
        .iter()
        .map(|tool| {
            effects.insert(format!("Tool<{}>", tool.name));
            effects.extend(tool.effects.effects.iter().map(|e| e.display.clone()));
            estimate_tokens(&format!(
                "tool {} : {} → {}",
                tool.name, tool.input.display, tool.output.display
            ))
        })
        .sum();
    let effects: usize = effects.iter().map(|e| estimate_tokens(e)).sum();
    let total = types + effects + actors + supervisors + tools + functions;
    Ok(json!({
        "file": module.file,
        "module": module.name,
        "approx_tokens": {
            "types": types,
            "effects": effects,
            "actors": actors,
            "supervisors": supervisors,
            "tools": tools,
            "functions": functions,
            "total": total,
        },
        "note": "approximate, at ~4 characters per token",
    }))
}

// ── shared helpers ───────────────────────────────────────────────

/// The required string argument `name` of `args`.
fn str_arg<'a>(args: &'a Value, name: &str) -> Result<&'a str, ToolError> {
    args.get(name).and_then(Value::as_str).ok_or_else(|| {
        ToolError::new(
            "invalid_params",
            format!("missing or non-string argument `{name}`"),
        )
    })
}

/// The required non-negative integer argument `name` of `args`.
fn usize_arg(args: &Value, name: &str) -> Result<usize, ToolError> {
    args.get(name)
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
        .ok_or_else(|| {
            ToolError::new(
                "invalid_params",
                format!("missing or non-integer argument `{name}`"),
            )
        })
}

/// A `not_found` error for `name`, listing the names in the file's scope.
fn not_found(query: Query<'_>, name: &str) -> ToolError {
    let available: BTreeSet<&str> = query.names_in_scope().collect();
    ToolError::with_data(
        "not_found",
        format!("`{name}` is not defined in `{}`", query.module.file),
        json!({ "available": available }),
    )
}

/// The effect row of a (possibly quantified) function type.
fn fn_row(ty: &Type) -> Option<&EffectRow> {
    match ty {
        Type::TyFn(_, _, row) => Some(row),
        Type::TyForall(_, _, body) => fn_row(body),
        _ => None,
    }
}

/// The type alias `name` resolves to, with its defining module, as the
/// normalized type it expands to; `None` when `name` is not an alias.
fn find_alias<'a>(query: Query<'a>, name: &str) -> Option<(&'a Module, Type)> {
    let (module, member) = query.resolve(name)?;
    module
        .checked
        .aliases
        .get(&Name::new(member))
        .map(|ty| (module, ty.normalized()))
}

/// The bare name of the alias `name` resolves to (`Util.Path` ⇒ `Path`).
fn alias_name<'a>(query: Query<'a>, name: &'a str) -> &'a str {
    query.resolve(name).map_or(name, |(_, member)| member)
}

/// The top-level IR declaration `name` resolves to, with its defining
/// module; a tool also resolves through its generated function name.
fn find_decl<'a>(query: Query<'a>, name: &str) -> Result<(&'a Module, &'a IrDecl), ToolError> {
    let (module, member) = query.resolve(name).ok_or_else(|| not_found(query, name))?;
    module
        .ir()?
        .declarations
        .iter()
        .find(|decl| {
            decl_name(decl) == member
                || matches!(decl, IrDecl::Tool(tool) if tool_fn_name(&tool.name) == member)
        })
        .map(|decl| (module, decl))
        .ok_or_else(|| not_found(query, name))
}

/// The actor node named `name`, or a `not_found` error listing the actors.
/// The actor `name` names from the queried module's scope — a local actor,
/// a selectively imported one, or `Qualifier.name` through a whole-module
/// import — with its defining module. Falls back to `Module.name` for any
/// program module, so an unimported sibling's actor is still reachable.
/// Otherwise `not_found`, listing every actor of the program by the name
/// the queried module would use.
fn resolve_actor<'a>(
    query: Query<'a>,
    name: &str,
) -> Result<(&'a Module, &'a ActorNode), ToolError> {
    let program = query.program;
    let (module, member) = query
        .resolve(name)
        .or_else(|| {
            let (qualifier, member) = name.rsplit_once('.')?;
            let module = program.modules.iter().find(|m| m.name == qualifier)?;
            Some((module, member))
        })
        .unwrap_or((query.module, name));
    if let Some(actor) = module.graph()?.actors.iter().find(|a| a.name == member) {
        return Ok((module, actor));
    }
    let mut available = Vec::new();
    for m in &program.modules {
        let Ok(graph) = m.graph() else {
            continue;
        };
        for actor in &graph.actors {
            if std::ptr::eq(m, query.module) {
                available.push(actor.name.clone());
            } else {
                let mut names = query.names_for(query.module, m, &actor.name);
                if names.is_empty() {
                    names.push(format!("{}.{}", m.name, actor.name));
                }
                available.extend(names);
            }
        }
    }
    Err(ToolError::with_data(
        "not_found",
        format!("`{name}` is not an actor in `{}`", query.module.file),
        json!({ "available_actors": available }),
    ))
}

/// The name a declaration binds.
fn decl_name(decl: &IrDecl) -> &str {
    match decl {
        IrDecl::Fn(d) => &d.name,
        IrDecl::Type(d) => &d.name,
        IrDecl::Extern(d) => &d.name,
        IrDecl::Tool(d) => &d.name,
        IrDecl::Actor(d) => &d.name,
        IrDecl::Supervisor(d) => &d.name,
    }
}

/// The kind label of a declaration.
fn decl_kind(decl: &IrDecl) -> &'static str {
    match decl {
        IrDecl::Fn(_) => "function",
        IrDecl::Type(_) => "type",
        IrDecl::Extern(_) => "extern",
        IrDecl::Tool(_) => "tool",
        IrDecl::Actor(_) => "actor",
        IrDecl::Supervisor(_) => "supervisor",
    }
}

/// The one-line signature of a declaration, for summaries and budgets.
fn header_line(module: &Module, decl: &IrDecl) -> String {
    let graph = module.graph().ok();
    match decl {
        IrDecl::Fn(d) => format!("fn {} : {}", d.name, binding_type(module, &d.name)),
        IrDecl::Extern(d) => format!("extern {} : {}", d.name, d.ty.normalized()),
        IrDecl::Type(d) => {
            let params = if d.params.is_empty() {
                String::new()
            } else {
                format!("<{}>", d.params.join(", "))
            };
            let constructors = d
                .constructors
                .iter()
                .map(|c| {
                    if c.fields.is_empty() {
                        c.name.clone()
                    } else {
                        format!(
                            "{}({})",
                            c.name,
                            c.fields
                                .iter()
                                .map(|f| format!("{f}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    }
                })
                .collect::<Vec<_>>()
                .join(" | ");
            format!("type {}{params} = {constructors}", d.name)
        }
        IrDecl::Tool(d) => graph
            .and_then(|g| g.tools.iter().find(|t| t.name == d.name))
            .map_or_else(
                || format!("tool {}", d.name),
                |t| {
                    format!(
                        "tool {} : {} → {}",
                        t.name, t.input.display, t.output.display
                    )
                },
            ),
        IrDecl::Actor(d) => graph
            .and_then(|g| g.actors.iter().find(|a| a.name == d.name))
            .map_or_else(|| format!("actor {}", d.name), actor_header),
        IrDecl::Supervisor(d) => format!(
            "supervisor {} — {}, intensity {}/{}s, children: {}",
            d.name,
            d.strategy,
            d.intensity,
            d.period,
            d.children
                .iter()
                .map(|c| format!("{}: {} ({})", c.id, c.actor, c.restart))
                .collect::<Vec<_>>()
                .join(", "),
        ),
    }
}

/// The one-line signature of an outline entry, by kind: the declaration's
/// header for the kinds with an IR declaration, and for the names a
/// declaration binds alongside itself (constructors, a tool's function, an
/// actor's message type) their bound type or constructor list.
fn definition_signature(module: &Module, definition: &Definition) -> String {
    let name = definition.name.as_str();
    match definition.kind {
        "type alias" => {
            let expansion = module
                .checked
                .aliases
                .get(&Name::new(name))
                .map_or_else(|| String::from("?"), |ty| format!("{}", ty.normalized()));
            format!("type alias {name} = {expansion}")
        }
        "tool_function" => format!("fn {name} : {}", binding_type(module, name)),
        "constructor" | "message_constructor" => {
            format!("{name} : {}", binding_type(module, name))
        }
        "message_type" => module
            .graph()
            .ok()
            .and_then(|g| g.actors.iter().find(|a| a.message.name == name))
            .map_or_else(
                || format!("type {name}"),
                |a| format!("type {name} = {}", message_constructors(&a.message)),
            ),
        "effect" => {
            let params: Vec<String> = module
                .parsed
                .declarations()
                .find_map(|decl| match decl {
                    Decl::Effect(d) if d.name() == Some(name) => {
                        Some(d.type_params().map(String::from).collect())
                    }
                    _ => None,
                })
                .unwrap_or_default();
            if params.is_empty() {
                format!("effect {name}")
            } else {
                format!("effect {name}<{}>", params.join(", "))
            }
        }
        kind => module
            .ir()
            .ok()
            .and_then(|ir| {
                ir.declarations
                    .iter()
                    .find(|d| decl_name(d) == name && decl_kind(d) == kind)
            })
            .map_or_else(
                || format!("{kind} {name}"),
                |decl| header_line(module, decl),
            ),
    }
}

/// The one-line header of an actor node: state, mailbox, constructors.
fn actor_header(actor: &ActorNode) -> String {
    format!(
        "actor {} — state {}, message {} = {}",
        actor.name,
        actor.state.display,
        actor.message.name,
        message_constructors(&actor.message)
    )
}

/// A mailbox's constructors as `A(T, U) | B | …`.
fn message_constructors(message: &MessageNode) -> String {
    message
        .constructors
        .iter()
        .map(|c| {
            if c.fields.is_empty() {
                c.name.clone()
            } else {
                format!(
                    "{}({})",
                    c.name,
                    c.fields
                        .iter()
                        .map(|f| f.display.clone())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// The `effects: {…}` summary line of a declaration, when it has a row.
fn effects_line(module: &Module, decl: &IrDecl) -> Option<String> {
    let row = match decl {
        IrDecl::Fn(d) => Some(format!("{}", d.effect_row)),
        IrDecl::Extern(d) => fn_row(&d.ty).map(|row| format!("{row}")),
        IrDecl::Tool(d) => {
            // The generated function's full row, including the implicit
            // `Tool<name>` effect.
            let ty = module
                .checked
                .bindings
                .get(&tool_fn_name(&d.name))?
                .normalized();
            fn_row(&ty).map(|row| format!("{row}"))
        }
        IrDecl::Actor(d) => Some(format!("{}", d.effect_row)),
        IrDecl::Supervisor(d) => Some(format!("{}", d.effect_row)),
        IrDecl::Type(_) => None,
    }?;
    Some(format!("effects: {row}"))
}

/// The normalized bound type of `name`, or `?` when the checker has none.
fn binding_type(module: &Module, name: &str) -> String {
    module
        .checked
        .bindings
        .get(name)
        .map_or_else(|| String::from("?"), |ty| format!("{}", ty.normalized()))
}

/// The callers and callees of `module`'s declaration `decl`, as sorted
/// top-level names. Callers are searched program-wide, through each
/// module's imports (`Util.double` in a sibling counts as a call of
/// `double`); callees are the names the body references, as written, that
/// resolve in `module` — its own declarations, selectively imported members,
/// and qualified members of whole-module imports.
fn call_graph(query: Query<'_>, module: &Module, decl: &IrDecl) -> (Vec<String>, Vec<String>) {
    let name = decl_name(decl);
    let mut aliases: BTreeSet<String> = BTreeSet::from([String::from(name)]);
    if let IrDecl::Tool(tool) = decl {
        aliases.insert(tool_fn_name(&tool.name));
    }
    let bound_names = |decls: &[IrDecl]| -> Vec<String> {
        decls
            .iter()
            .flat_map(|d| match d {
                IrDecl::Tool(tool) => vec![tool.name.clone(), tool_fn_name(&tool.name)],
                _ => vec![String::from(decl_name(d))],
            })
            .collect()
    };

    let mut callers: Vec<String> = Vec::new();
    let mut known: BTreeSet<String> = BTreeSet::new();
    for other_module in &query.program.modules {
        let Ok(ir) = other_module.ir() else {
            continue;
        };
        // How `other_module` spells `decl`, and how `module` spells
        // `other_module`'s declarations.
        let spellings: BTreeSet<String> = aliases
            .iter()
            .flat_map(|alias| query.names_for(other_module, module, alias))
            .collect();
        for bound in bound_names(&ir.declarations) {
            known.extend(query.names_for(module, other_module, &bound));
        }
        for other in &ir.declarations {
            if std::ptr::eq(other, decl) {
                continue;
            }
            if !decl_refs(other).is_disjoint(&spellings) {
                callers.push(String::from(decl_name(other)));
            }
        }
    }
    let callees: Vec<String> = decl_refs(decl)
        .intersection(&known)
        .filter(|r| !aliases.contains(*r))
        .cloned()
        .collect();
    (callers, callees)
}

/// Every top-level name a declaration's bodies reference.
fn decl_refs(decl: &IrDecl) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    match decl {
        IrDecl::Fn(d) => expr_refs(&d.body, &mut out),
        IrDecl::Actor(d) => {
            expr_refs(&d.init.body, &mut out);
            for handler in &d.handlers {
                expr_refs(&handler.body, &mut out);
            }
        }
        IrDecl::Supervisor(d) => {
            for child in &d.children {
                out.insert(child.actor.clone());
                expr_refs(&child.start_args, &mut out);
            }
        }
        IrDecl::Type(_) | IrDecl::Extern(_) | IrDecl::Tool(_) => {}
    }
    out
}

/// Collects the names `expr` references into `out`.
fn expr_refs(expr: &IrExpr, out: &mut BTreeSet<String>) {
    match expr {
        IrExpr::Let(e) => {
            expr_refs(&e.value, out);
            expr_refs(&e.body, out);
        }
        IrExpr::Lambda(e) => expr_refs(&e.body, out),
        IrExpr::App(e) => {
            expr_refs(&e.func, out);
            for arg in &e.args {
                expr_refs(arg, out);
            }
        }
        IrExpr::Match(e) => {
            expr_refs(&e.scrutinee, out);
            for arm in &e.arms {
                expr_refs(&arm.body, out);
            }
        }
        IrExpr::Handle(e) => {
            for arm in &e.arms {
                expr_refs(&arm.handler, out);
                if let Some(wrapper) = &arm.wrapper {
                    expr_refs(wrapper, out);
                }
            }
            expr_refs(&e.body, out);
        }
        IrExpr::Install(e) => {
            for arm in &e.arms {
                expr_refs(&arm.handler, out);
                if let Some(wrapper) = &arm.wrapper {
                    expr_refs(wrapper, out);
                }
            }
            expr_refs(&e.body, out);
        }
        IrExpr::Spawn(e) => {
            out.insert(e.actor.clone());
            for arg in &e.args {
                expr_refs(arg, out);
            }
        }
        IrExpr::Supervise(e) => {
            out.insert(e.supervisor.clone());
        }
        IrExpr::Stand(_) | IrExpr::Clock(_) | IrExpr::SelfRef(_) => {}
        IrExpr::Schema { .. } | IrExpr::Counter(_) | IrExpr::Gate(_) => {}
        IrExpr::Tally(e) => {
            expr_refs(&e.counter, out);
            expr_refs(&e.delta, out);
        }
        IrExpr::CompareAndSet(e) => {
            expr_refs(&e.counter, out);
            expr_refs(&e.old, out);
            expr_refs(&e.new, out);
        }
        IrExpr::GateAsk(e) => {
            expr_refs(&e.gate, out);
            expr_refs(&e.payload, out);
        }
        IrExpr::GateTake(e) => {
            expr_refs(&e.gate, out);
        }
        IrExpr::GateAnswer(e) => {
            expr_refs(&e.gate, out);
            expr_refs(&e.ticket, out);
            expr_refs(&e.allow, out);
        }
        IrExpr::Now(e) => {
            expr_refs(&e.clock, out);
        }
        IrExpr::Raise(e) => {
            expr_refs(&e.error, out);
        }
        IrExpr::Schedule(e) => {
            expr_refs(&e.clock, out);
            expr_refs(&e.pid, out);
            expr_refs(&e.message, out);
            expr_refs(&e.delay, out);
        }
        IrExpr::Child(e) => {
            out.insert(e.supervisor.clone());
        }
        IrExpr::Send(e) => {
            expr_refs(&e.pid, out);
            expr_refs(&e.message, out);
        }
        IrExpr::Request(e) => {
            expr_refs(&e.pid, out);
            expr_refs(&e.message_fn, out);
            if let Some(timeout) = &e.timeout {
                expr_refs(timeout, out);
            }
        }
        IrExpr::Reply(e) => {
            expr_refs(&e.reply_to, out);
            expr_refs(&e.value, out);
        }
        IrExpr::Crash(e) => expr_refs(&e.message, out),
        IrExpr::Constructor(e) => {
            for arg in &e.args {
                expr_refs(arg, out);
            }
        }
        IrExpr::Literal(_) => {}
        IrExpr::Var(e) => {
            out.insert(e.name.clone());
        }
        IrExpr::Tuple(e) => {
            for elem in &e.elems {
                expr_refs(elem, out);
            }
        }
        IrExpr::List(e) => {
            for elem in &e.elems {
                expr_refs(elem, out);
            }
            if let Some(tail) = &e.tail {
                expr_refs(tail, out);
            }
        }
        IrExpr::Record(e) => {
            for field in &e.fields {
                expr_refs(&field.value, out);
            }
            if let Some(base) = &e.base {
                expr_refs(base, out);
            }
        }
        IrExpr::Field(e) => expr_refs(&e.receiver, out),
    }
}

/// A human-readable explanation of one effect, by head and first argument.
fn explain_effect(head: &str, arg: Option<String>) -> String {
    let arg = arg.unwrap_or_default();
    match head {
        "Tool" => format!(
            "invokes the external tool `{arg}`; each call is checked against the tool's \
             declared signature and recorded on the audit stream"
        ),
        "Send" => format!("sends messages of type `{arg}` to another process (fire-and-forget)"),
        "Await" => format!("blocks awaiting a reply of type `{arg}` to a `request`"),
        "Spawn" => format!("spawns an actor whose mailbox accepts `{arg}`"),
        "Schedule" => format!(
            "schedules messages of type `{arg}` for later delivery through a clock capability"
        ),
        "Clock" => String::from("acquires the runtime clock capability (real time)"),
        "Install" => {
            String::from("installs registry-backed default tool handlers for the extent of a block")
        }
        "Supervise" => String::from("starts a declared supervisor's tree"),
        "Stand" => String::from(
            "keeps the program up until a shutdown signal, then takes its supervision trees down",
        ),
        "Exn" => format!("may raise domain errors of type `{arg}`"),
        other => format!("performs the declared effect `{other}`"),
    }
}

/// Approximate token count of `text`, at ~4 characters per token.
fn estimate_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

/// Approximate token count of a rendered effect row.
fn estimate_row(row: &EffectRowRef) -> usize {
    estimate_tokens(&row.display)
}

/// `text` truncated to roughly `budget` tokens, ending in an ellipsis.
fn truncate_to(text: &str, budget: usize) -> String {
    let max_chars = budget.saturating_mul(4).saturating_sub(1).max(1);
    let mut out: String = text.chars().take(max_chars).collect();
    if out.chars().count() < text.chars().count() {
        out.push('…');
    }
    out
}
