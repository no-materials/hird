// Copyright 2026 the Hird Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The checking pass over one source file: declaration registration,
//! dependency-ordered function checking, and result assembly.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::mem;

use hird_ast::{
    AstNode, Decl, EffectAnn, EffectDecl, FnDecl, Param, SourceFile, SyntaxNode, ToolDecl,
    TypeAliasDecl, TypeDecl,
};
use hird_lex::Span;
use hird_parse::SyntaxKind;
use hird_types::{
    Effect, EffectRow, Label, Name, RowVar, Subst, Type, TypeError, builtin_effect_arity, unify,
    unify_row,
};

use crate::diag::{CheckCode, CheckDiagnostic, Severity};
use crate::elaborate::{Scope, is_var_name};
use crate::env::Env;
use crate::program::{ExportedType, ModuleInterface};
use crate::registry::{CtorInfo, Registry, builtin_type_arity};
use crate::{
    CheckStats, CheckedFile, ImportedTool, ModuleName, NodeKey, expr_span, name_token_span,
    node_span,
};

/// Marker: the current declaration's check stopped after an error. The
/// triggering diagnostic has already been recorded.
#[derive(Debug)]
pub(crate) struct Aborted;

/// Result of a checking step within one declaration.
pub(crate) type Checked<T> = Result<T, Aborted>;

/// One effect introduced while inferring a function body, paired with the span
/// of the application that introduced it.
///
/// Recorded during the body walk and consulted when a body's inferred effect
/// row fails to match the declared one, so the diagnostic can point at the call
/// that brought in the offending effect rather than the whole signature. The
/// effect's type arguments carry the capability the effect is linked to, so the
/// pair records the capability-to-call provenance.
pub(crate) struct EffectIntro {
    /// The effect introduced (resolved when matched against an offending one).
    effect: Effect,
    /// Span of the introducing application.
    span: Span,
}

/// The row variables a fully annotated function's signature names, held until
/// its dependency component is checked, when each must still be abstract.
struct SignatureRows {
    /// Surface name and check-time variable, in name order.
    vars: Vec<(String, RowVar)>,
    /// The function body, where a violation is reported.
    span: Span,
}

/// One use of a generic tool's function, held until inference is done, when
/// its instantiated wire types must be known and representable.
struct ToolUse {
    /// The tool's marker name.
    tool: Name,
    /// Only explicitly declared schema fields may carry a descriptor.
    schema_fields: BTreeSet<Label>,
    /// The use's instantiated function type (resolved when checked).
    ty: Type,
    /// The name at the use site.
    span: Span,
}

/// A type alias's registration state.
enum AliasState {
    /// Declared, not yet elaborated: expanded on first use or in the alias
    /// pass, whichever comes first.
    Pending(TypeAliasDecl),
    /// Elaboration in progress: a use of the name now closes a cycle.
    Expanding,
    /// Elaborated body over its parameter variables.
    Expanded(AliasExpansion),
    /// Elaboration failed; the error is already reported.
    Failed,
}

/// A type alias's elaborated body, over the variables standing for its
/// parameters. A use substitutes the arguments for `params` in `body`.
#[derive(Debug, Clone)]
pub(crate) struct AliasExpansion {
    /// The parameter variables, in declaration order.
    pub(crate) params: Vec<u32>,
    /// The aliased type, mentioning no variable outside `params`.
    pub(crate) body: Type,
}

/// Mutable state of one checking run.
pub(crate) struct Checker {
    /// Unification state.
    pub(crate) subst: Subst,
    /// Value environment.
    pub(crate) env: Env,
    /// Declared types and constructors.
    pub(crate) registry: Registry,
    /// Diagnostics accumulated across the whole file.
    pub(crate) diags: Vec<CheckDiagnostic>,
    /// Per-node types, recorded raw and resolved in
    /// [`Checker::finish_with_interface`].
    pub(crate) types: Vec<(NodeKey, Type)>,
    /// Each function node's elaborated effect row and each `handle` block's
    /// computed row, recorded raw and resolved in
    /// [`Checker::finish_with_interface`]. Shares the body check's variable
    /// identities, so a row variable in a parameter type and the function's row
    /// resolve to one variable.
    pub(crate) effect_rows: Vec<(NodeKey, EffectRow)>,
    /// Each `handle` arm's handled effect, keyed by the arm node, recorded raw
    /// and resolved in [`Checker::finish_with_interface`] for the IR.
    pub(crate) handled_effects: Vec<(NodeKey, Effect)>,
    /// Each tool declaration's derived invocation record, keyed by generated
    /// name, recorded raw and resolved in [`Checker::finish_with_interface`].
    invocation_records: Vec<(Name, Type)>,
    /// Each declared tool's generalised function scheme, keyed by marker name.
    /// Consulted by `handle`-arm checking; a side-table rather than a value-env
    /// lookup of the generated function, which user code could shadow.
    pub(crate) tool_signatures: BTreeMap<Name, Type>,
    /// Schemes of tools brought into scope by a selective `use`, keyed by
    /// marker name; `handle`-arm checking consults these after the declared
    /// ones.
    imported_tool_signatures: BTreeMap<Name, Type>,
    /// Tools other modules declare that this module can call, keyed by the
    /// qualified spelling lowering gives each call.
    pub(crate) imported_tools: BTreeMap<String, ImportedTool>,
    /// Unqualified tool function name (`read_repo`) → tool marker, for
    /// declared and selectively imported tools.
    pub(crate) tool_fns: BTreeMap<String, Name>,
    /// Declared extern names. An extern is not a value: it resolves only as
    /// a tool arm's handler.
    pub(crate) externs: BTreeSet<String>,
    /// Erlang modules this file's `extern module` declarations name, with
    /// the declaring path's span.
    pub(crate) extern_modules: BTreeMap<String, Span>,
    /// Uses of generic tools, checked for known wire types once inference
    /// is done.
    tool_uses: Vec<ToolUse>,
    /// Declared actors by name — the actor namespace. `spawn` resolves its
    /// actor argument here; actor names are not values.
    pub(crate) actors: BTreeMap<String, crate::actors::ActorInfo>,
    /// Declared supervisors by name — the supervisor namespace. `supervise`
    /// and `child` resolve their supervisor argument here; supervisor names
    /// are not values.
    pub(crate) supervisors: BTreeMap<String, crate::supervisors::SupervisorInfo>,
    /// The actor whose `init` or handler body is being inferred, if any.
    /// `stand` is rejected there: it would park the actor's process.
    pub(crate) current_actor: Option<String>,
    /// The effect row accumulated while inferring the current function or lambda
    /// body — the union of every effect its applications perform. Reset at each
    /// function body and saved/restored across lambda boundaries (a lambda's
    /// effects belong to its function type, not the enclosing row).
    pub(crate) current_row: EffectRow,
    /// Provenance for [`Checker::current_row`]: which call introduced each
    /// effect. Cleared alongside the accumulator and consulted to place the
    /// declared-vs-inferred mismatch diagnostic at the offending call.
    pub(crate) current_prov: Vec<EffectIntro>,
    /// Top-level bindings in registration order, resolved in
    /// [`Checker::finish_with_interface`].
    pub(crate) bindings: Vec<(String, Type)>,
    /// Source file id used for spans.
    pub(crate) source_id: u32,
    /// The module being checked; set by the whole-program driver and `None`
    /// for single-file checking. Locally declared constructors record it, and
    /// the opaque gate compares a foreign constructor's module against it.
    pub(crate) current_module: Option<ModuleName>,
    /// First-seen name-token span of each value-namespace definition, for
    /// duplicate detection (functions, externs, constructors, imported
    /// values).
    value_spans: BTreeMap<String, Span>,
    /// First-seen name-token span of each type-namespace definition.
    type_spans: BTreeMap<String, Span>,
    /// First-seen name-token span of each actor definition. Actors are their
    /// own namespace, separate from types and values.
    actor_spans: BTreeMap<String, Span>,
    /// First-seen name-token span of each supervisor definition. Supervisors
    /// are their own namespace, referenced by nothing in v0.1 but detected for
    /// duplicates.
    supervisor_spans: BTreeMap<String, Span>,
    /// Imported qualifiers mapped to defining modules and exported schemes for
    /// `Mod.member` qualified access.
    pub(crate) modules: BTreeMap<String, (ModuleName, BTreeMap<String, Type>)>,
    /// Functions brought into scope unqualified by a selective `use`, mapped
    /// to their defining module.
    pub(crate) imported_fns: BTreeMap<String, ModuleName>,
    /// Defining modules of imported functions, keyed by the name or qualified
    /// field expression that references them.
    pub(crate) import_origins: BTreeMap<NodeKey, ModuleName>,
    /// Names of this module's exported (`pub`) functions.
    exported_fns: Vec<String>,
    /// This module's exported (`pub`) types paired with their opacity.
    pub(crate) exported_types: Vec<(Name, bool)>,
    /// Marker names of this module's exported (`pub`) tools.
    exported_tools: Vec<Name>,
    /// Names of this module's exported (`pub`) actors.
    pub(crate) exported_actors: Vec<String>,
    /// Names of this module's exported (`pub`) supervisors.
    pub(crate) exported_supervisors: Vec<String>,
    /// Declared and imported type aliases by name, expanded on demand.
    aliases: BTreeMap<String, AliasState>,
    /// Aliases whose expansion is in progress, outermost first, for cycle
    /// reporting.
    alias_stack: Vec<String>,
    /// Names of this module's exported (`pub`) aliases.
    exported_aliases: Vec<String>,
    /// Every alias this module declares, in declaration order, for the
    /// result table of expansions.
    declared_aliases: Vec<String>,
    /// Work counters kept during the walk; the substitution's and the type
    /// table's are read at [`Checker::finish_with_interface`].
    pub(crate) stats: CheckStats,
}

impl Checker {
    /// A fresh checker for the file identified by `source_id`.
    pub(crate) fn new(source_id: u32) -> Self {
        let mut subst = Subst::new();
        let mut registry = Registry::new();
        let mut env = Env::new();
        // The seeded Bool constructors are values too.
        env.insert_root("True", Type::bool());
        env.insert_root("False", Type::bool());
        seed_unary_sum(
            &mut subst,
            &mut registry,
            &mut env,
            "Next",
            "Continue",
            "Stop",
        );
        seed_unary_sum(
            &mut subst,
            &mut registry,
            &mut env,
            "Option",
            "Some",
            "None",
        );
        Self {
            subst,
            env,
            registry,
            diags: Vec::new(),
            types: Vec::new(),
            effect_rows: Vec::new(),
            handled_effects: Vec::new(),
            invocation_records: Vec::new(),
            tool_signatures: BTreeMap::new(),
            imported_tool_signatures: BTreeMap::new(),
            imported_tools: BTreeMap::new(),
            tool_fns: BTreeMap::new(),
            externs: BTreeSet::new(),
            extern_modules: BTreeMap::new(),
            tool_uses: Vec::new(),
            actors: BTreeMap::new(),
            supervisors: BTreeMap::new(),
            current_actor: None,
            current_row: EffectRow::empty(),
            current_prov: Vec::new(),
            bindings: Vec::new(),
            source_id,
            current_module: None,
            value_spans: BTreeMap::new(),
            type_spans: BTreeMap::new(),
            actor_spans: BTreeMap::new(),
            supervisor_spans: BTreeMap::new(),
            modules: BTreeMap::new(),
            imported_fns: BTreeMap::new(),
            import_origins: BTreeMap::new(),
            exported_fns: Vec::new(),
            exported_types: Vec::new(),
            exported_tools: Vec::new(),
            exported_actors: Vec::new(),
            exported_supervisors: Vec::new(),
            aliases: BTreeMap::new(),
            alias_stack: Vec::new(),
            exported_aliases: Vec::new(),
            declared_aliases: Vec::new(),
            stats: CheckStats::default(),
        }
    }

    /// Checks `file` and assembles the result, discarding the export interface.
    pub(crate) fn run(self, file: &SourceFile) -> CheckedFile {
        self.run_with_interface(file).0
    }

    /// Checks `file`, returning its result and the export interface the
    /// whole-program driver seeds into dependent modules.
    pub(crate) fn run_with_interface(
        mut self,
        file: &SourceFile,
    ) -> (CheckedFile, ModuleInterface) {
        // Duplicate detection runs first, over source order, against the tables
        // any seeded imports have already populated (catching import-vs-local).
        self.detect_duplicates(file);

        let mut type_decls = Vec::new();
        let mut alias_decls = Vec::new();
        let mut fn_decls = Vec::new();
        let mut extern_decls = Vec::new();
        let mut extern_module_decls = Vec::new();
        let mut effect_decls = Vec::new();
        let mut tool_decls = Vec::new();
        let mut actor_decls = Vec::new();
        let mut supervisor_decls = Vec::new();
        for decl in file.declarations() {
            match decl {
                Decl::Type(d) => type_decls.push(d),
                Decl::TypeAlias(d) => alias_decls.push(d),
                Decl::Fn(d) => fn_decls.push(d),
                Decl::Extern(d) => extern_decls.push(d),
                Decl::ExternModule(d) => extern_module_decls.push(d),
                Decl::Effect(d) => effect_decls.push(d),
                Decl::Tool(d) => tool_decls.push(d),
                Decl::Actor(d) => actor_decls.push(d),
                Decl::Supervisor(d) => supervisor_decls.push(d),
                // Modules and imports are the module system's pass.
                _ => {}
            }
        }

        // Effects are registered before anything elaborates a signature, so an
        // effect annotation can reference any declared effect regardless of
        // declaration order.
        for decl in &effect_decls {
            self.register_effect(decl);
        }

        for decl in &fn_decls {
            if decl.is_pub()
                && let Some(name) = decl.name()
            {
                self.exported_fns.push(String::from(name));
            }
        }

        // Headers first so constructor fields can reference any declared
        // type, including mutually recursive ones.
        for decl in &type_decls {
            self.register_adt_header(decl);
        }
        // Aliases are named alongside the headers and expanded lazily, so a
        // constructor field, a signature, or another alias may use one in any
        // declaration order.
        for decl in &alias_decls {
            self.register_alias_header(decl);
        }
        // Tool markers are nullary types, registered with the headers so any
        // signature can name them (`Tool<ReadRepo>` in a row, a constructor
        // field, another tool's input).
        for decl in &tool_decls {
            self.register_tool_marker(decl);
        }
        // Actor message types are ADT headers too, registered before any
        // constructor field elaborates so messages can reference each other
        // (`Pid<OtherMsg>` in a payload).
        for decl in &actor_decls {
            self.register_actor_message_header(decl);
        }
        // Every alias expands once here so a cycle or a bad body is reported
        // even when nothing uses the alias.
        for decl in &alias_decls {
            if let Some(name) = decl.name() {
                let span = name_token_span(decl.syntax(), self.source_id);
                let _ = self.alias_expansion(name, span);
            }
        }
        for decl in &type_decls {
            // Per-declaration error isolation: a bad constructor field stops
            // this declaration only.
            let _ = self.register_constructors(decl);
        }
        // Actor interfaces (message constructors, state, init signature) come
        // before function checking so any body may `spawn` and construct
        // messages; actor bodies are checked after the functions they call.
        for decl in &actor_decls {
            let _ = self.register_actor(decl);
        }
        self.registry.collect_schema_containers();
        // Supervisor interfaces (name and child-id/actor pairs) are skimmed
        // before function checking so any body may `supervise` a declared
        // tree and look up its children; the declarations' full checking
        // still runs last.
        for decl in &supervisor_decls {
            self.register_supervisor(decl);
        }
        // Erlang sources first, so every binding resolves against all of them.
        self.register_extern_modules(&extern_module_decls);
        for decl in &extern_decls {
            let _ = self.declare_extern(decl);
        }
        for decl in &tool_decls {
            let _ = self.declare_tool(decl);
        }
        self.check_functions(&fn_decls);
        for decl in &actor_decls {
            let _ = self.check_actor(decl);
        }
        // Supervisors come last: child `start_args` are checked against final
        // function schemes, and children resolve against registered actors.
        for decl in &supervisor_decls {
            self.check_supervisor(decl);
        }
        self.check_tool_uses();
        self.finish_with_interface()
    }

    // ── module-system seeding (whole-program driver) ─────────────

    /// Records the module under check.
    pub(crate) fn set_module(&mut self, name: ModuleName) {
        self.current_module = Some(name);
    }

    /// Injects a driver-discovered diagnostic (module-name mismatch, unresolved
    /// import, cycle) so it sorts in with the per-module diagnostics.
    pub(crate) fn push_diag(&mut self, diag: CheckDiagnostic) {
        self.diags.push(diag);
    }

    /// Binds a qualifier to a module's exported values for `Mod.member` access,
    /// recording the module's exported tools under their qualified spelling so
    /// lowering and codegen can tell a tool call from a remote function call.
    pub(crate) fn seed_module_qualifier(
        &mut self,
        qualifier: &str,
        interface: &ModuleInterface,
        from: &ModuleName,
    ) {
        self.modules.insert(
            String::from(qualifier),
            (from.clone(), interface.exported_values()),
        );
        for (marker, scheme) in &interface.tools {
            self.imported_tools.insert(
                format!("{qualifier}.{}", tool_fn_name(marker.as_str())),
                ImportedTool {
                    module: from.clone(),
                    name: marker.clone(),
                    scheme: scheme.clone(),
                },
            );
        }
    }

    /// Brings an imported tool into scope unqualified: its marker type (so
    /// `Tool<Name>` rows and `handle` arms resolve), its generated function,
    /// and its signature for handler checking.
    pub(crate) fn seed_import_tool(
        &mut self,
        marker: &Name,
        scheme: Type,
        from: ModuleName,
        span: Span,
    ) {
        self.note_type_name(marker.as_str(), span);
        self.registry.declare_adt(marker.clone(), 0, Vec::new());
        self.imported_tool_signatures
            .insert(marker.clone(), scheme.clone());
        let fn_name = tool_fn_name(marker.as_str());
        self.tool_fns.insert(fn_name.clone(), marker.clone());
        self.imported_tools.insert(
            format!("{from}.{fn_name}"),
            ImportedTool {
                module: from.clone(),
                name: marker.clone(),
                scheme: scheme.clone(),
            },
        );
        self.seed_import_function(&fn_name, scheme, from, span);
    }

    /// Brings an imported actor into the actor namespace, so `spawn` and
    /// child specs may name it. Its message type and constructors are
    /// ordinary exports, imported by their own names.
    pub(crate) fn seed_import_actor(
        &mut self,
        name: &str,
        info: crate::actors::ActorInfo,
        span: Span,
    ) {
        self.note_actor_name(name, span);
        self.actors.insert(String::from(name), info);
    }

    /// Brings an imported supervisor into the supervisor namespace, so
    /// `supervise` and `child` may name it.
    pub(crate) fn seed_import_supervisor(
        &mut self,
        name: &str,
        info: crate::supervisors::SupervisorInfo,
        span: Span,
    ) {
        self.note_supervisor_name(name, span);
        self.supervisors.insert(String::from(name), info);
    }

    /// The generalised scheme of the declared or imported tool `marker`, for
    /// `handle`-arm checking.
    pub(crate) fn tool_signature(&self, marker: &Name) -> Option<&Type> {
        self.tool_signatures
            .get(marker)
            .or_else(|| self.imported_tool_signatures.get(marker))
    }

    /// Brings an imported function into scope unqualified, recording its
    /// defining module so lowering can qualify each use.
    pub(crate) fn seed_import_function(
        &mut self,
        name: &str,
        scheme: Type,
        from: ModuleName,
        span: Span,
    ) {
        self.note_value_name(name, span);
        self.imported_fns.insert(String::from(name), from);
        self.env.insert_root(name, scheme);
    }

    /// Brings an imported transparent constructor into scope unqualified.
    pub(crate) fn seed_import_ctor(
        &mut self,
        name: &str,
        owner: Name,
        scheme: Type,
        from: ModuleName,
        span: Span,
    ) {
        self.note_value_name(name, span);
        self.registry.declare_ctor(
            Name::new(name),
            CtorInfo {
                scheme: scheme.clone(),
                owner,
                module: Some(from),
                opaque: false,
            },
        );
        self.env.insert_root(name, scheme);
    }

    /// Brings an imported type's name (and arity) into scope. A transparent
    /// type's constructors are imported separately, by name; an opaque type's
    /// constructors are registered solely so an out-of-module destructure or
    /// construction names the type instead of reporting an unknown constructor.
    pub(crate) fn seed_import_type(
        &mut self,
        name: &Name,
        exported: &ExportedType,
        from: ModuleName,
        span: Span,
    ) {
        self.note_type_name(name.as_str(), span);
        let ctor_names = exported.ctors.iter().map(|(n, _)| n.clone()).collect();
        self.registry
            .declare_adt(name.clone(), exported.arity, ctor_names);
        if exported.opaque {
            for (ctor, scheme) in &exported.ctors {
                self.registry.declare_ctor(
                    ctor.clone(),
                    CtorInfo {
                        scheme: scheme.clone(),
                        owner: name.clone(),
                        module: Some(from.clone()),
                        opaque: true,
                    },
                );
            }
        }
    }

    /// Records a value-namespace definition at `span`, reporting a duplicate
    /// (C0017) against the first occurrence.
    pub(crate) fn note_value_name(&mut self, name: &str, span: Span) {
        note_duplicate(
            &mut self.diags,
            &mut self.value_spans,
            CheckCode::C0017,
            name,
            span,
            || format!("duplicate definition of `{name}`"),
        );
    }

    /// Records a type-namespace definition at `span`, reporting a built-in
    /// type's name (C0063) and a duplicate (C0018) against the first
    /// occurrence.
    pub(crate) fn note_type_name(&mut self, name: &str, span: Span) {
        if builtin_type_arity(name).is_some() {
            self.diags.push(CheckDiagnostic::error(
                CheckCode::C0063,
                span,
                format!("type `{name}` is built in; a declaration cannot take its name"),
            ));
        }
        note_duplicate(
            &mut self.diags,
            &mut self.type_spans,
            CheckCode::C0018,
            name,
            span,
            || format!("duplicate type `{name}`"),
        );
    }

    /// Records an actor-namespace definition at `span`, reporting a duplicate
    /// (C0035) against the first occurrence.
    fn note_actor_name(&mut self, name: &str, span: Span) {
        note_duplicate(
            &mut self.diags,
            &mut self.actor_spans,
            CheckCode::C0035,
            name,
            span,
            || format!("duplicate actor `{name}`"),
        );
    }

    /// Records a supervisor-namespace definition at `span`, reporting a
    /// duplicate (C0046) against the first occurrence.
    fn note_supervisor_name(&mut self, name: &str, span: Span) {
        note_duplicate(
            &mut self.diags,
            &mut self.supervisor_spans,
            CheckCode::C0046,
            name,
            span,
            || format!("duplicate supervisor `{name}`"),
        );
    }

    /// Walks declarations in source order, recording each name in its namespace
    /// and reporting collisions. Types and values are separate namespaces, so a
    /// type and a value may share a name (`type Email = Email(String)`).
    fn detect_duplicates(&mut self, file: &SourceFile) {
        for decl in file.declarations() {
            match decl {
                Decl::Fn(d) => {
                    if let Some(name) = d.name() {
                        let span = name_token_span(d.syntax(), self.source_id);
                        self.note_value_name(name, span);
                    }
                }
                Decl::Extern(d) => {
                    if let Some(name) = d.name() {
                        let span = name_token_span(d.syntax(), self.source_id);
                        self.note_value_name(name, span);
                    }
                }
                Decl::Type(d) => {
                    if let Some(name) = d.name() {
                        let span = name_token_span(d.syntax(), self.source_id);
                        self.note_type_name(name, span);
                    }
                    for ctor in d.constructors() {
                        if let Some(name) = ctor.name() {
                            let span = name_token_span(ctor.syntax(), self.source_id);
                            self.note_value_name(name, span);
                        }
                    }
                }
                Decl::TypeAlias(d) => {
                    if let Some(name) = d.name() {
                        let span = name_token_span(d.syntax(), self.source_id);
                        self.note_type_name(name, span);
                    }
                }
                Decl::Tool(d) => {
                    // A tool occupies both namespaces: its marker type and its
                    // generated function.
                    if let Some(name) = d.name() {
                        let span = name_token_span(d.syntax(), self.source_id);
                        self.note_type_name(name, span);
                        self.note_value_name(&tool_fn_name(name), span);
                    }
                }
                Decl::Actor(d) => {
                    // The actor itself is its own namespace; its message type
                    // and message constructors land in the type and value
                    // namespaces, where any code can name them.
                    if let Some(name) = d.name() {
                        let span = name_token_span(d.syntax(), self.source_id);
                        self.note_actor_name(name, span);
                    }
                    self.detect_actor_message_duplicates(&d);
                }
                Decl::Supervisor(d) => {
                    if let Some(name) = d.name() {
                        let span = name_token_span(d.syntax(), self.source_id);
                        self.note_supervisor_name(name, span);
                    }
                }
                _ => {}
            }
        }
    }

    // ── effect declarations ─────────────────────────────────────

    /// Registers an effect declaration's name and type-parameter count, so
    /// effect annotations can resolve and arity-check it. A declaration of a
    /// built-in head is redundant: it is reported and otherwise ignored, so
    /// the built-in arity stands.
    fn register_effect(&mut self, decl: &EffectDecl) {
        let Some(name) = decl.name() else { return };
        if builtin_effect_arity(name).is_some() {
            self.diags.push(CheckDiagnostic::warning(
                CheckCode::C0056,
                name_token_span(decl.syntax(), self.source_id),
                format!(
                    "effect `{name}` is built in; this declaration is redundant and can be removed"
                ),
            ));
            return;
        }
        let arity = decl.type_params().count();
        self.registry.declare_effect(Name::new(name), arity);
    }

    // ── type declarations ───────────────────────────────────────

    /// Registers a type declaration's name, arity, and constructor list.
    fn register_adt_header(&mut self, decl: &TypeDecl) {
        let Some(name) = decl.name() else { return };
        if decl.is_pub() {
            self.exported_types
                .push((Name::new(name), decl.is_opaque()));
        }
        let params: Vec<&str> = decl.type_params().collect();
        for (i, param) in params.iter().enumerate() {
            if params[..i].contains(param) {
                let span = name_token_span(decl.syntax(), self.source_id);
                self.diags.push(CheckDiagnostic::error(
                    CheckCode::C0013,
                    span,
                    format!("type parameter `{param}` is declared twice"),
                ));
            }
        }
        let ctors = decl
            .constructors()
            .filter_map(|c| c.name().map(Name::new))
            .collect();
        // Arity counts distinct parameters so a (already reported) duplicate
        // stays consistent with the constructor result type built below.
        let arity = distinct_params(decl.type_params()).len();
        self.registry.declare_adt(Name::new(name), arity, ctors);
    }

    /// Elaborates a type declaration's constructors into value schemes and
    /// registers them.
    fn register_constructors(&mut self, decl: &TypeDecl) -> Checked<()> {
        let Some(type_name) = decl.name() else {
            return Ok(());
        };
        let owner = Name::new(type_name);
        let opaque = decl.is_opaque();
        let mut scope = Scope::new();
        self.subst.enter_level();
        let mut param_args = Vec::new();
        for param in distinct_params(decl.type_params()) {
            let ty = self.subst.fresh_type();
            scope.insert_type(param, ty.clone());
            param_args.push(ty);
        }
        let result_ty = Type::con(type_name, param_args);

        // Collect before generalising so `exit_level` runs on both paths.
        let mut collected = Vec::new();
        let mut failed = false;
        for ctor in decl.constructors() {
            let Some(ctor_name) = ctor.name() else {
                continue;
            };
            let mut fields = Vec::new();
            for field in ctor.fields() {
                match self.elaborate_closed(&field, &mut scope) {
                    Ok(ty) => fields.push(ty),
                    Err(Aborted) => {
                        failed = true;
                        break;
                    }
                }
            }
            if failed {
                break;
            }
            let ctor_ty = if fields.is_empty() {
                result_ty.clone()
            } else {
                Type::func(fields, result_ty.clone())
            };
            collected.push((String::from(ctor_name), ctor_ty, ctor.syntax().clone()));
        }
        self.subst.exit_level();
        for (ctor_name, ctor_ty, node) in collected {
            let scheme = self.subst.generalize(&ctor_ty);
            self.registry.declare_ctor(
                Name::new(ctor_name.as_str()),
                CtorInfo {
                    scheme: scheme.clone(),
                    owner: owner.clone(),
                    module: self.current_module.clone(),
                    opaque,
                },
            );
            self.env.insert_root(&ctor_name, scheme.clone());
            self.types.push((NodeKey::of_node(&node), scheme.clone()));
            self.bindings.push((ctor_name, scheme));
        }
        if failed { Err(Aborted) } else { Ok(()) }
    }

    // ── type aliases ────────────────────────────────────────────

    /// Registers a type alias for on-demand expansion, reporting duplicate
    /// parameters and noting it for export when `pub`.
    fn register_alias_header(&mut self, decl: &TypeAliasDecl) {
        let Some(name) = decl.name() else { return };
        if decl.is_pub() {
            self.exported_aliases.push(String::from(name));
        }
        self.declared_aliases.push(String::from(name));
        let params: Vec<&str> = decl.type_params().collect();
        for (i, param) in params.iter().enumerate() {
            if params[..i].contains(param) {
                let span = name_token_span(decl.syntax(), self.source_id);
                self.diags.push(CheckDiagnostic::error(
                    CheckCode::C0013,
                    span,
                    format!("type parameter `{param}` is declared twice"),
                ));
            }
        }
        self.aliases
            .insert(String::from(name), AliasState::Pending(decl.clone()));
    }

    /// Whether `name` is a declared (or imported) type alias.
    pub(crate) fn is_alias(&self, name: &str) -> bool {
        self.aliases.contains_key(name)
    }

    /// Expands the alias application `Name<args>` mentioned at `span` into the
    /// aliased type with the parameters substituted, checking arity.
    pub(crate) fn expand_alias(
        &mut self,
        name: &str,
        args: Vec<Type>,
        span: Span,
    ) -> Checked<Type> {
        let expansion = self.alias_expansion(name, span)?;
        if expansion.params.len() != args.len() {
            return Err(self.error(
                CheckCode::C0005,
                span,
                format!(
                    "`{name}` expects {} type argument(s), but {} were given",
                    expansion.params.len(),
                    args.len()
                ),
            ));
        }
        let map: BTreeMap<u32, Type> = expansion.params.iter().copied().zip(args).collect();
        Ok(expansion.body.substitute(&map, &BTreeMap::new()))
    }

    /// The expansion of alias `name`, elaborating its declaration on first
    /// use. A use that arrives while the alias is being elaborated closes a
    /// cycle and is reported at `span`; a failed alias stays failed, so later
    /// uses abort silently.
    fn alias_expansion(&mut self, name: &str, span: Span) -> Checked<AliasExpansion> {
        let decl = match self.aliases.get_mut(name) {
            Some(AliasState::Expanded(expansion)) => return Ok(expansion.clone()),
            Some(AliasState::Failed) | None => return Err(Aborted),
            Some(AliasState::Expanding) => {
                let start = self.alias_stack.iter().position(|n| n == name).unwrap_or(0);
                let mut chain = String::new();
                for step in &self.alias_stack[start..] {
                    chain.push_str(&format!("`{step}` \u{2192} "));
                }
                chain.push_str(&format!("`{name}`"));
                return Err(self.error(
                    CheckCode::C0059,
                    span,
                    format!(
                        "type alias `{name}` refers to itself ({chain}); an alias cannot be \
                         recursive, declare a `type` instead"
                    ),
                ));
            }
            Some(state @ AliasState::Pending(_)) => {
                let AliasState::Pending(decl) = mem::replace(state, AliasState::Expanding) else {
                    unreachable!("matched Pending above");
                };
                decl
            }
        };
        self.alias_stack.push(String::from(name));
        let result = self.elaborate_alias(&decl);
        self.alias_stack.pop();
        let state = match &result {
            Ok(expansion) => AliasState::Expanded(expansion.clone()),
            Err(Aborted) => AliasState::Failed,
        };
        self.aliases.insert(String::from(name), state);
        result
    }

    /// Elaborates an alias body in a closed scope over its parameters, each
    /// bound to a fresh variable that a use later substitutes.
    fn elaborate_alias(&mut self, decl: &TypeAliasDecl) -> Checked<AliasExpansion> {
        let Some(body) = decl.aliased() else {
            return Err(Aborted);
        };
        let mut scope = Scope::new();
        let mut params = Vec::new();
        for param in distinct_params(decl.type_params()) {
            let id = self.subst.fresh();
            scope.insert_type(param, Type::TyVar(id));
            params.push(id);
        }
        let body = self.elaborate_closed(&body, &mut scope)?;
        Ok(AliasExpansion { params, body })
    }

    /// Brings an imported alias into scope as its expansion.
    pub(crate) fn seed_import_alias(&mut self, name: &Name, expansion: AliasExpansion, span: Span) {
        self.note_type_name(name.as_str(), span);
        self.aliases
            .insert(String::from(name.as_str()), AliasState::Expanded(expansion));
    }

    // ── tool declarations ───────────────────────────────────────

    /// Registers a tool declaration's marker type: a nullary nominal type with
    /// no constructors, so `Tool<Name>` resolves through ordinary
    /// effect-argument elaboration. One shared `Tool` effect parameterised by
    /// the marker — not an effect per tool.
    fn register_tool_marker(&mut self, decl: &ToolDecl) {
        let Some(name) = decl.name() else { return };
        if decl.is_pub() {
            self.exported_tools.push(Name::new(name));
        }
        self.registry.declare_adt(Name::new(name), 0, Vec::new());
    }

    /// Desugars a tool declaration into its function binding and derived
    /// invocation record.
    ///
    /// The function's type is `(input) → output ! ({Tool<Name>} ∪
    /// declared_row)`, elaborated in a closed scope over the tool's type
    /// parameters and generalised like an ADT constructor. The record
    /// `{ tool, args, result, timestamp, caller }` projects `args`/`result`
    /// from the signature (`tool`, `timestamp`, and `caller` are fixed,
    /// runtime-injected fields) and files under the generated name
    /// `NameInvocation`.
    fn declare_tool(&mut self, decl: &ToolDecl) -> Checked<()> {
        let Some(name) = decl.name() else {
            return Ok(());
        };
        let (Some(input), Some(output)) = (decl.input(), decl.output()) else {
            return Ok(());
        };
        let params: Vec<&str> = decl.type_params().collect();
        for (i, param) in params.iter().enumerate() {
            if params[..i].contains(param) {
                let span = name_token_span(decl.syntax(), self.source_id);
                self.diags.push(CheckDiagnostic::error(
                    CheckCode::C0013,
                    span,
                    format!("type parameter `{param}` is declared twice"),
                ));
            }
        }

        let mut scope = Scope::new();
        self.subst.enter_level();
        let mut seen: Vec<&str> = Vec::new();
        let mut param_vars = Vec::new();
        for param in &params {
            // First occurrence wins, consistent with ADT headers.
            if seen.contains(param) {
                continue;
            }
            seen.push(param);
            let var = self.subst.fresh();
            param_vars.push(var);
            scope.insert_type(String::from(*param), Type::var(var));
        }
        // Collect without `?` so `exit_level` runs on the error paths too.
        let input_ty = self.elaborate_closed(&input, &mut scope);
        let output_ty = match &input_ty {
            Ok(_) => self.elaborate_closed(&output, &mut scope),
            Err(_) => Err(Aborted),
        };
        let row = match (&output_ty, decl.effect_ann()) {
            (Ok(_), Some(ann)) => self.elaborate_row_closed(&ann, &mut scope),
            (Ok(_), None) => Ok(EffectRow::empty()),
            (Err(_), _) => Err(Aborted),
        };
        self.subst.exit_level();
        let input_ty = input_ty?;
        let output_ty = output_ty?;
        let mut row = row?;

        // Tool args, results, and errors cross the audit-log wire boundary,
        // so every side must be wire-representable.
        if row.effects().filter(|e| e.head().as_str() == "Exn").count() > 1 {
            return Err(self.error(
                CheckCode::C0032,
                name_token_span(decl.syntax(), self.source_id),
                format!(
                    "tool `{name}` may declare at most one `Exn<…>` because an audit record \
                     has a single `err` shape. Use one sum type for multiple failures"
                ),
            ));
        }
        for (side, ty) in wire_sides(&input_ty, &output_ty, &row) {
            if let Some(violation) = wire_boundary(&self.registry, side, ty, None) {
                let span = name_token_span(decl.syntax(), self.source_id);
                return Err(self.error(
                    CheckCode::C0032,
                    span,
                    format!(
                        "tool `{name}` {side} are not wire-representable: {}",
                        violation.detail()
                    ),
                ));
            }
        }

        row.insert(Effect::parametric(
            "Tool",
            Vec::from([Type::con(name, Vec::new())]),
        ));
        let fn_ty = self.subst.resolve(&Type::func_eff(
            Vec::from([input_ty.clone()]),
            output_ty.clone(),
            row,
        ));
        // Every declared parameter is quantified, in declaration order, used
        // or not: a use's type arguments are then positional in the
        // declaration, which the signature table and call sites rely on.
        let scheme = if param_vars.is_empty() {
            fn_ty
        } else {
            Type::TyForall(param_vars, Vec::new(), Box::new(fn_ty))
        };
        let fn_name = tool_fn_name(name);
        self.tool_fns.insert(fn_name.clone(), Name::new(name));
        self.tool_signatures.insert(Name::new(name), scheme.clone());
        self.env.insert_root(&fn_name, scheme.clone());
        self.types
            .push((NodeKey::of_node(decl.syntax()), scheme.clone()));
        self.bindings.push((fn_name, scheme));

        let record = Type::record([
            (Label::new("tool"), Type::string()),
            (Label::new("args"), input_ty),
            (Label::new("result"), output_ty),
            (Label::new("timestamp"), Type::con("Timestamp", Vec::new())),
            (Label::new("caller"), Type::con("CallerId", Vec::new())),
        ]);
        self.invocation_records
            .push((Name::new(format!("{name}Invocation")), record));
        Ok(())
    }

    /// Records a use of tool `tool` at `span` for
    /// [`Checker::check_tool_uses`] when its `scheme` is generic; `instance`
    /// is the use's instantiation of it.
    pub(crate) fn note_tool_use(
        &mut self,
        tool: &Name,
        scheme: &Type,
        instance: &Type,
        span: Span,
    ) {
        if let Type::TyForall(tvars, _, body) = scheme
            && !tvars.is_empty()
            && let Type::TyFn(args, _, _) = body.as_ref()
        {
            let mut schema_fields = BTreeSet::new();
            if let [Type::TyRecord(fields)] = args.as_slice() {
                for (label, ty) in fields {
                    if schema_inner(ty).is_some() {
                        schema_fields.insert(label.clone());
                    }
                }
            }
            self.tool_uses.push(ToolUse {
                schema_fields,
                tool: tool.clone(),
                ty: instance.clone(),
                span,
            });
        }
    }

    /// Reports each generic tool use whose instantiated wire types are not
    /// wire-representable (C0032) or not known at compile time (C0062): its
    /// invocation records are encoded at exactly those types. Skipped once
    /// the module has errors, since an aborted body leaves its uses unsolved.
    fn check_tool_uses(&mut self) {
        if self.diags.iter().any(|d| d.severity == Severity::Error) {
            return;
        }
        for tool_use in mem::take(&mut self.tool_uses) {
            let Type::TyFn(params, ret, row) = self.subst.resolve(&tool_use.ty) else {
                continue;
            };
            let Some(args) = params.first() else {
                continue;
            };
            let tool = &tool_use.tool;
            let problem = wire_sides(args, &ret, &row).find_map(|(side, ty)| {
                let at = format!("this use of tool `{tool}` instantiates its {side} at `{ty}`");
                if let Some(violation) =
                    wire_boundary(&self.registry, side, ty, Some(&tool_use.schema_fields))
                {
                    Some((
                        CheckCode::C0032,
                        format!(
                            "{at}, which is not wire-representable: {}",
                            violation.detail()
                        ),
                    ))
                } else if !is_ground(ty) {
                    Some((
                        CheckCode::C0062,
                        format!(
                            "{at}, which is not known at compile time; a generic tool's \
                             invocations are recorded at the concrete types each use fixes"
                        ),
                    ))
                } else {
                    None
                }
            });
            if let Some((code, message)) = problem {
                self.diags
                    .push(CheckDiagnostic::error(code, tool_use.span, message));
            }
        }
    }

    /// Elaborates a full signature — every parameter type, the return type, and
    /// the optional effect annotation — into a generalised scheme. Surface type
    /// and row variables are implicitly quantified; they share one scope, so a
    /// row variable named in both a parameter type and the effect row is the
    /// same variable. Each parameter's name is recorded as a capability so the
    /// effect row may reference it (`EtsRead<t>`); callers pass fully annotated
    /// parameters, so every `ty()` is present.
    pub(crate) fn signature_scheme(
        &mut self,
        params: &[Param],
        ret: &hird_ast::TypeExpr,
        effect_ann: Option<&EffectAnn>,
    ) -> Checked<Type> {
        let mut scope = Scope::new();
        self.subst.enter_level();
        let mut tys = Vec::new();
        let mut result = Ok(());
        for param in params {
            let Some(ty_expr) = param.ty() else {
                result = Err(Aborted);
                break;
            };
            match self.elaborate_fresh(&ty_expr, &mut scope) {
                Ok(ty) => {
                    if let Some(name) = param.name() {
                        scope.insert_cap(name, ty.clone());
                    }
                    tys.push(ty);
                }
                Err(a) => {
                    result = Err(a);
                    break;
                }
            }
        }
        let ret_ty = match result {
            Ok(()) => self.elaborate_fresh(ret, &mut scope),
            Err(a) => Err(a),
        };
        // The row is elaborated in the same scope and level as the types, so its
        // row variables generalise alongside them.
        let row = match (&ret_ty, effect_ann) {
            (Ok(_), Some(ann)) => self.elaborate_row_fresh(ann, &mut scope),
            _ => Ok(EffectRow::empty()),
        };
        self.subst.exit_level();
        let ret_ty = ret_ty?;
        let row = row?;
        Ok(self.subst.generalize(&Type::func_eff(tys, ret_ty, row)))
    }

    // ── functions ───────────────────────────────────────────────

    /// Checks every function declaration in dependency order.
    ///
    /// Fully annotated functions contribute their schemes up front (so they
    /// may be used polymorphically anywhere, including their own strongly
    /// connected component). The rest are checked one component at a time:
    /// each member gets a monomorphic placeholder, bodies are inferred, and
    /// the placeholders generalise once the whole component is done.
    fn check_functions(&mut self, fns: &[FnDecl]) {
        let annotated: Vec<bool> = fns.iter().map(is_fully_annotated).collect();
        let mut sig_ok: Vec<bool> = annotated.clone();

        for (i, decl) in fns.iter().enumerate() {
            if !annotated[i] {
                continue;
            }
            let Some(name) = decl.name() else {
                sig_ok[i] = false;
                continue;
            };
            let params: Vec<_> = decl.params().collect();
            let ret = decl.return_type().expect("fully annotated");
            match self.signature_scheme(&params, &ret, decl.effect_ann().as_ref()) {
                Ok(scheme) => {
                    self.env.insert_root(name, scheme.clone());
                    self.types
                        .push((NodeKey::of_node(decl.syntax()), scheme.clone()));
                    self.bindings.push((String::from(name), scheme));
                }
                Err(Aborted) => sig_ok[i] = false,
            }
        }

        let graph = reference_graph(fns);
        for component in tarjan(&graph) {
            self.subst.enter_level();
            let mut placeholders: BTreeMap<usize, Type> = BTreeMap::new();
            for &i in &component {
                if annotated[i] {
                    continue;
                }
                if let Some(name) = fns[i].name() {
                    let placeholder = self.subst.fresh_type();
                    self.env.insert_root(name, placeholder.clone());
                    placeholders.insert(i, placeholder);
                }
            }
            let mut signature_rows = Vec::new();
            for &i in &component {
                if annotated[i] {
                    // A failed signature already produced its diagnostics;
                    // re-elaborating the body against it would duplicate them.
                    if sig_ok[i]
                        && let Ok(Some(rows)) = self.check_annotated_fn(&fns[i])
                    {
                        signature_rows.push(rows);
                    }
                } else if let Some(placeholder) = placeholders.get(&i) {
                    let placeholder = placeholder.clone();
                    let _ = self.check_inferred_fn(&fns[i], &placeholder);
                }
            }
            // A later body in the component can still fix a signature row
            // variable through a shared placeholder, so the check waits for all.
            for rows in &signature_rows {
                self.check_signature_rows(rows);
            }
            self.subst.exit_level();
            for (&i, placeholder) in &placeholders {
                let Some(name) = fns[i].name() else { continue };
                let scheme = self.subst.generalize(placeholder);
                self.env.insert_root(name, scheme.clone());
                self.types
                    .push((NodeKey::of_node(fns[i].syntax()), scheme.clone()));
                self.bindings.push((String::from(name), scheme));
            }
        }
    }

    /// Checks a fully annotated function's body against its signature.
    ///
    /// Signature type variables become rigid skolem constants (lowercase
    /// constructor names, which user code cannot declare), so a body that
    /// needs them concrete fails with a mismatch naming the variable.
    /// Signature row variables stay flexible and are returned for
    /// [`Checker::check_signature_rows`]; `None` when there is no body.
    fn check_annotated_fn(&mut self, decl: &FnDecl) -> Checked<Option<SignatureRows>> {
        let Some(body) = decl.body() else {
            return Ok(None);
        };
        let mut scope = Scope::new();
        let params: Vec<_> = decl.params().collect();
        let mut param_tys = Vec::new();
        for param in &params {
            let ty_expr = param.ty().expect("fully annotated");
            let ty = self.elaborate_skolem(&ty_expr, &mut scope)?;
            if let Some(name) = param.name() {
                scope.insert_cap(name, ty.clone());
            }
            param_tys.push(ty);
        }
        let ret = decl.return_type().expect("fully annotated");
        let ret_ty = self.elaborate_skolem(&ret, &mut scope)?;
        // The declared row shares the parameters' scope, so a row variable named
        // in both, or a capability the row links to, keeps one identity. The
        // annotation is already known valid (its scheme elaborated cleanly), so
        // this cannot add a diagnostic.
        let declared = self.declared_row(decl, &mut scope);
        let vars = scope
            .row_vars()
            .map(|(name, var)| (String::from(name), var))
            .collect();

        self.env.push_scope();
        for (param, ty) in params.iter().zip(&param_tys) {
            self.bind_param(param, ty.clone());
        }
        self.begin_effect_scope();
        let body_ty = self.infer_expr(&body);
        let inferred = self.take_effect_row();
        self.env.pop_scope();
        let body_ty = body_ty?;
        let span = expr_span(&body, self.source_id);
        self.unify_at(&ret_ty, &body_ty, span)?;
        // The body's inferred effects must equal the declared row.
        if let Ok(declared) = declared {
            self.check_effect_row(&declared, &inferred, span);
            if decl.name() == Some("main") {
                let _ = self.check_root_effects(&inferred, span, false);
            }
        }
        Ok(Some(SignatureRows { vars, span }))
    }

    /// Reports each signature row variable the body fixed to a row or merged
    /// with another (C0061). The published scheme quantifies them, so a
    /// caller's instantiation would stand in for effects the body performs.
    fn check_signature_rows(&mut self, rows: &SignatureRows) {
        let mut roots: BTreeMap<RowVar, &str> = BTreeMap::new();
        for (name, var) in &rows.vars {
            let resolved = self.subst.resolve_row(&EffectRow::of_var(*var));
            let message = match resolved.tail() {
                Some(root) if resolved.effect_count() == 0 => match roots.insert(root, name) {
                    None => continue,
                    Some(first) => format!(
                        "row variables `{first}` and `{name}` are distinct in the signature, \
                         but the body merges them"
                    ),
                },
                _ => format!(
                    "row variable `{name}` is polymorphic in the signature, \
                     but the body fixes it to `{resolved}`"
                ),
            };
            self.diags
                .push(CheckDiagnostic::error(CheckCode::C0061, rows.span, message));
        }
    }

    /// Elaborates a function's declared effect row — the `! {…}` annotation, or
    /// the empty row when `!` is absent — recording an annotated row for the IR
    /// in the same `scope` as the parameters, so a shared row variable or a
    /// linked capability keeps one identity, and returning it for the
    /// declared-vs-inferred check. An elaboration error is already reported, so
    /// the row is omitted from the IR and the equality check is skipped.
    fn declared_row(&mut self, decl: &FnDecl, scope: &mut Scope) -> Checked<EffectRow> {
        let Some(ann) = decl.effect_ann() else {
            return Ok(EffectRow::empty());
        };
        let row = self.elaborate_row_fresh(&ann, scope)?;
        self.effect_rows
            .push((NodeKey::of_node(decl.syntax()), row.clone()));
        Ok(row)
    }

    /// Infers a function body, threading partial annotations as hints, and
    /// unifies the result with the component placeholder. The inferred effect
    /// row is carried on the scheme and checked against the declared row.
    fn check_inferred_fn(&mut self, decl: &FnDecl, placeholder: &Type) -> Checked<()> {
        let Some(body) = decl.body() else {
            return Ok(());
        };
        let mut scope = Scope::new();
        let params: Vec<_> = decl.params().collect();
        let mut param_tys = Vec::new();
        for param in &params {
            let ty = match param.ty() {
                Some(ty_expr) => self.elaborate_fresh(&ty_expr, &mut scope)?,
                None => self.subst.fresh_type(),
            };
            if let Some(name) = param.name() {
                scope.insert_cap(name, ty.clone());
            }
            param_tys.push(ty);
        }
        let declared = self.declared_row(decl, &mut scope);
        self.env.push_scope();
        for (param, ty) in params.iter().zip(&param_tys) {
            self.bind_param(param, ty.clone());
        }
        self.begin_effect_scope();
        let body_ty = self.infer_expr(&body);
        let inferred = self.take_effect_row();
        self.env.pop_scope();
        let mut body_ty = body_ty?;
        if let Some(ret) = decl.return_type() {
            let ret_ty = self.elaborate_fresh(&ret, &mut scope)?;
            let span = expr_span(&body, self.source_id);
            self.unify_at(&ret_ty, &body_ty, span)?;
            body_ty = ret_ty;
        }
        let span = expr_span(&body, self.source_id);
        // Empty when `!` is absent, so an effectful top-level function that
        // omits its effects fails the equality check.
        if let Ok(declared) = declared {
            self.check_effect_row(&declared, &inferred, span);
            if decl.name() == Some("main") {
                let _ = self.check_root_effects(&inferred, span, false);
            }
        }
        // The scheme carries the inferred row, generalised alongside the type.
        let fn_ty = Type::func_eff(param_tys, body_ty, inferred);
        let span = node_span(decl.syntax(), self.source_id);
        self.unify_at(placeholder, &fn_ty, span)
    }

    /// Binds a parameter, warning on shadowing and recording its type.
    pub(crate) fn bind_param(&mut self, param: &Param, ty: Type) {
        let Some(name) = param.name() else { return };
        self.types
            .push((NodeKey::of_node(param.syntax()), ty.clone()));
        let span = name_token_span(param.syntax(), self.source_id);
        self.bind_value(name, ty, span);
    }

    // ── shared helpers ──────────────────────────────────────────

    /// Binds `name` in the innermost scope, warning when it shadows.
    pub(crate) fn bind_value(&mut self, name: &str, ty: Type, span: Span) {
        if self.env.insert(name, ty) {
            self.diags.push(CheckDiagnostic::warning(
                CheckCode::C0011,
                span,
                format!("binding `{name}` shadows an outer binding"),
            ));
        }
    }

    /// Records an error diagnostic and returns the abort marker.
    pub(crate) fn error(&mut self, code: CheckCode, span: Span, message: String) -> Aborted {
        self.diags.push(CheckDiagnostic::error(code, span, message));
        Aborted
    }

    /// Unifies two types, converting failure into a diagnostic plus abort.
    pub(crate) fn unify_at(&mut self, expected: &Type, got: &Type, span: Span) -> Checked<()> {
        unify(&mut self.subst, expected, got, span).map_err(|err| {
            self.diags.push(CheckDiagnostic::from_type_error(&err));
            Aborted
        })
    }

    // ── effect inference ────────────────────────────────────────

    /// Starts a fresh effect accumulator for a function or lambda body.
    pub(crate) fn begin_effect_scope(&mut self) {
        self.current_row = EffectRow::empty();
        self.current_prov.clear();
    }

    /// Takes the accumulated body row, leaving an empty accumulator. Provenance
    /// is left in place for the mismatch check that immediately follows.
    pub(crate) fn take_effect_row(&mut self) -> EffectRow {
        mem::take(&mut self.current_row)
    }

    /// Unions `row`'s effects into the current accumulator, recording each as
    /// introduced by the call at `span`. Row tails merge so a row-polymorphic
    /// callee's tail flows into the enclosing row; both inputs are resolved
    /// first, so the merged tails are unbound representatives, never solved rows.
    pub(crate) fn add_effects(&mut self, row: &EffectRow, span: Span) {
        let added = self.subst.resolve_row(row);
        if added.is_empty() {
            return;
        }
        let mut acc = self.subst.resolve_row(&self.current_row);
        self.stats.effect_row_merges += (added.effect_count() + acc.effect_count()) as u64;
        for effect in added.effects() {
            self.current_prov.push(EffectIntro {
                effect: effect.clone(),
                span,
            });
            acc.insert(effect.clone());
        }
        let tail = match (acc.tail(), added.tail()) {
            (None, other) => other,
            (Some(a), None) => Some(a),
            (Some(a), Some(b)) => {
                if a != b {
                    // Two row-polymorphic callees: collapse their tails. Bare
                    // row variables always unify, so this cannot fail.
                    let _ = unify_row(
                        &mut self.subst,
                        &EffectRow::of_var(a),
                        &EffectRow::of_var(b),
                        span,
                    );
                }
                Some(a)
            }
        };
        self.current_row = acc.with_tail(tail);
    }

    /// Checks the body's inferred effect row against the declared row by row
    /// unification (equality). A surplus or missing effect is reported against
    /// the call that introduced the offending effect, falling back to `span`; an
    /// argument-type clash between same-headed effects keeps the generic
    /// rendering.
    pub(crate) fn check_effect_row(
        &mut self,
        declared: &EffectRow,
        inferred: &EffectRow,
        span: Span,
    ) {
        let Err(err) = unify_row(&mut self.subst, declared, inferred, span) else {
            return;
        };
        match err {
            TypeError::EffectMismatch { offending, .. } => {
                let at = offending
                    .as_ref()
                    .and_then(|effect| self.intro_span(effect))
                    .unwrap_or(span);
                let declared = self.subst.resolve_row(declared);
                let inferred = self.subst.resolve_row(inferred);
                self.diags.push(CheckDiagnostic::error(
                    CheckCode::C0030,
                    at,
                    format!("declared {declared} but body performs {inferred}"),
                ));
            }
            other => self.diags.push(CheckDiagnostic::from_type_error(&other)),
        }
    }

    /// The span of the application that introduced an effect equal (by resolved
    /// form) to `effect`, from the current body's provenance.
    pub(crate) fn intro_span(&self, effect: &Effect) -> Option<Span> {
        let target = self.resolve_effect(effect);
        self.current_prov
            .iter()
            .find(|intro| self.resolve_effect(&intro.effect) == target)
            .map(|intro| intro.span)
    }

    /// Resolves an effect's type arguments, so two effects compare equal when
    /// their arguments resolve equal despite differing unsolved variables.
    fn resolve_effect(&self, effect: &Effect) -> Effect {
        effect.map_args(|arg| self.subst.resolve(arg))
    }

    /// Assembles the result and the export interface: resolves recorded types,
    /// sorts diagnostics into source order, snapshots the ADT table, and
    /// gathers the `pub` surface from the accumulated export markers.
    fn finish_with_interface(mut self) -> (CheckedFile, ModuleInterface) {
        let types: BTreeMap<NodeKey, Type> = self
            .types
            .iter()
            .map(|(key, ty)| (*key, self.subst.resolve(ty)))
            .collect();
        let subst = self.subst.stats();
        let stats = CheckStats {
            typed_nodes: types.len() as u64,
            unify_calls: subst.unify_calls,
            subst_slots: subst.type_vars + subst.row_vars,
            ..self.stats
        };
        let effect_rows = self
            .effect_rows
            .iter()
            .map(|(key, row)| (*key, self.subst.resolve_row(row)))
            .collect();
        let handled_effects = self
            .handled_effects
            .iter()
            .map(|(key, effect)| (*key, effect.map_args(|arg| self.subst.resolve(arg))))
            .collect();
        let tools = self
            .tool_signatures
            .iter()
            .map(|(name, ty)| (name.clone(), self.subst.resolve(ty)))
            .collect();
        let invocation_records = self
            .invocation_records
            .iter()
            .map(|(name, ty)| (name.clone(), self.subst.resolve(ty)))
            .collect();
        let bindings: BTreeMap<String, Type> = self
            .bindings
            .iter()
            .map(|(name, ty)| (name.clone(), self.subst.resolve(ty)))
            .collect();
        let adts = self
            .registry
            .adt_summaries()
            .map(|(name, ctors)| (name.clone(), ctors.clone()))
            .collect();

        let functions = self
            .exported_fns
            .iter()
            .filter_map(|name| bindings.get(name).map(|ty| (name.clone(), ty.clone())))
            .collect();
        let mut exported = BTreeMap::new();
        for (type_name, opaque) in &self.exported_types {
            let arity = self.registry.type_arity(type_name.as_str()).unwrap_or(0);
            let ctors = self
                .registry
                .adt_constructors(type_name.as_str())
                .map(|cs| {
                    cs.iter()
                        .filter_map(|c| {
                            self.registry
                                .ctor(c.as_str())
                                .map(|info| (c.clone(), info.scheme.clone()))
                        })
                        .collect()
                })
                .unwrap_or_default();
            exported.insert(
                type_name.clone(),
                ExportedType {
                    arity,
                    opaque: *opaque,
                    ctors,
                },
            );
        }
        let aliases = self
            .exported_aliases
            .iter()
            .filter_map(|name| match self.aliases.get(name) {
                Some(AliasState::Expanded(expansion)) => {
                    Some((Name::new(name.as_str()), expansion.clone()))
                }
                _ => None,
            })
            .collect();
        let exported_tools = self
            .exported_tools
            .iter()
            .filter_map(|name| {
                self.tool_signatures
                    .get(name)
                    .map(|ty| (name.clone(), self.subst.resolve(ty)))
            })
            .collect();
        let exported_actors = self
            .exported_actors
            .iter()
            .filter_map(|name| {
                self.actors
                    .get(name)
                    .map(|info| (name.clone(), info.resolved(&self.subst)))
            })
            .collect();
        let exported_supervisors = self
            .exported_supervisors
            .iter()
            .filter_map(|name| {
                self.supervisors
                    .get(name)
                    .map(|info| (name.clone(), info.clone()))
            })
            .collect();
        let interface = ModuleInterface {
            functions,
            schemas: self.registry.schemas.clone(),
            types: exported,
            aliases,
            tools: exported_tools,
            actors: exported_actors,
            supervisors: exported_supervisors,
        };

        let aliases = self
            .declared_aliases
            .iter()
            .filter_map(|name| {
                let AliasState::Expanded(expansion) = self.aliases.get(name)? else {
                    return None;
                };
                let ty = if expansion.params.is_empty() {
                    expansion.body.clone()
                } else {
                    Type::TyForall(
                        expansion.params.clone(),
                        Vec::new(),
                        Box::new(expansion.body.clone()),
                    )
                };
                Some((Name::new(name.as_str()), ty))
            })
            .collect();

        self.diags
            .sort_by_key(|d| (d.span.start, d.span.end, d.severity, d.code));
        let checked = CheckedFile {
            types,
            bindings,
            adts,
            effect_rows,
            handled_effects,
            tools,
            invocation_records,
            import_origins: self.import_origins,
            imported_tools: self.imported_tools,
            aliases,
            diagnostics: self.diags,
            stats,
        };
        (checked, interface)
    }
}

/// Records `name` in `spans`, or — when already present — pushes a duplicate
/// diagnostic (`code`, with `message` rendered lazily) related to the first
/// occurrence.
fn note_duplicate(
    diags: &mut Vec<CheckDiagnostic>,
    spans: &mut BTreeMap<String, Span>,
    code: CheckCode,
    name: &str,
    span: Span,
    message: impl FnOnce() -> String,
) {
    if let Some(first) = spans.get(name).copied() {
        diags.push(
            CheckDiagnostic::error(code, span, message())
                .with_related(first, String::from("first defined here")),
        );
    } else {
        spans.insert(String::from(name), span);
    }
}

/// Whether every parameter and the return type carry annotations.
fn is_fully_annotated(decl: &FnDecl) -> bool {
    decl.return_type().is_some() && decl.params().all(|p| p.ty().is_some())
}

/// The generated function name of a tool: the `PascalCase` tool name in
/// `snake_case`, with acronym runs kept whole (`ReadRepo` → `read_repo`,
/// `LLMCall` → `llm_call`).
pub(crate) fn tool_fn_name(name: &str) -> String {
    let bytes = name.as_bytes();
    let mut out = String::with_capacity(bytes.len() + 4);
    for (i, &b) in bytes.iter().enumerate() {
        if b.is_ascii_uppercase() {
            let after_lower = i > 0 && !bytes[i - 1].is_ascii_uppercase();
            let acronym_end = i > 0
                && bytes[i - 1].is_ascii_uppercase()
                && bytes.get(i + 1).is_some_and(u8::is_ascii_lowercase);
            if after_lower || acronym_end {
                out.push('_');
            }
        }
        out.push(b.to_ascii_lowercase() as char);
    }
    out
}

/// A type that cannot cross the tool wire boundary.
enum WireViolation {
    /// Schemas cross the boundary only in explicit argument fields.
    Schema(Type),
    /// A function type: not serialisable.
    Function(Type),
    /// An opaque capability type: minting one from a log would forge it.
    Capability(Name),
    /// A `Pid` or `ReplyTo`: a process reference has no wire form.
    Process(Type),
}

impl WireViolation {
    /// The reason clause of the C0032 message.
    fn detail(&self) -> String {
        match self {
            Self::Schema(ty) => {
                format!("`{ty}` requires a supported schema in a declared top-level argument field")
            }
            Self::Function(ty) => format!("function type `{ty}` cannot be serialised"),
            Self::Capability(name) => format!("`{name}` is an opaque capability"),
            Self::Process(ty) => format!("`{ty}` is a process reference"),
        }
    }
}

/// A tool function type's wire sides: `args`, `result`, and each `Exn<E>`
/// error type in `row`.
fn wire_sides<'a>(
    args: &'a Type,
    result: &'a Type,
    row: &'a EffectRow,
) -> impl Iterator<Item = (&'static str, &'a Type)> {
    let errors = row
        .effects()
        .filter(|e| e.head().as_str() == "Exn")
        .flat_map(|e| e.args().iter().map(|ty| ("errors", ty)));
    [("args", args), ("result", result)]
        .into_iter()
        .chain(errors)
}

/// Seeds a built-in sum of the shape `type T<a> = Wrap(a) | Empty`, as if it
/// had been written: `Next<a> = Continue(a) | Stop` (the handler outcome:
/// `Continue` carries the next state, `Stop` stops the actor deliberately)
/// and `Option<a> = Some(a) | None`. Registered as an ordinary ADT — the
/// constructors are values, exhaustiveness needs no special-casing, a user
/// declaration shadows it — with the schemes generalised through `subst`
/// exactly as a declared ADT's would be.
fn seed_unary_sum(
    subst: &mut Subst,
    registry: &mut Registry,
    env: &mut Env,
    type_name: &str,
    wrap: &str,
    empty: &str,
) {
    subst.enter_level();
    let param = subst.fresh_type();
    let sum = Type::con(type_name, Vec::from([param.clone()]));
    let wrap_ty = Type::func(Vec::from([param]), sum.clone());
    subst.exit_level();
    let schemes = [
        (wrap, subst.generalize(&wrap_ty)),
        (empty, subst.generalize(&sum)),
    ];
    registry.declare_adt(
        Name::new(type_name),
        1,
        Vec::from([Name::new(wrap), Name::new(empty)]),
    );
    for (name, scheme) in schemes {
        registry.declare_ctor(
            Name::new(name),
            CtorInfo {
                scheme: scheme.clone(),
                owner: Name::new(type_name),
                module: None,
                opaque: false,
            },
        );
        env.insert_root(name, scheme);
    }
}

/// The type described by an explicit schema field, after alias expansion.
fn schema_inner(ty: &Type) -> Option<&Type> {
    match ty {
        Type::TyCon(name, args) if name.as_str() == "Schema" => args.first(),
        _ => None,
    }
}

/// Check the declared input positions again after generic substitution.
/// An ordinary field of type t must not silently become a schema field.
fn wire_boundary(
    registry: &Registry,
    side: &str,
    ty: &Type,
    declared: Option<&BTreeSet<Label>>,
) -> Option<WireViolation> {
    let mut visited = BTreeSet::new();
    if side == "args"
        && let Type::TyRecord(fields) = ty
    {
        return fields.iter().find_map(|(label, field)| {
            if let Some(inner) = schema_inner(field)
                && declared.is_none_or(|labels| labels.contains(label))
                // Let the concrete-use check diagnose a rigid parameter.
                && (registry.supports_schema(inner) || (declared.is_some() && !is_ground(inner)))
            {
                return None;
            }
            wire_violation(registry, field, &mut visited)
        });
    }
    wire_violation(registry, ty, &mut visited)
}

/// Walks the type structurally and through the constructor fields of every
/// declared ADT it applies, so a nested declaration cannot smuggle a
/// function or capability past the check. `visited` breaks recursive types
/// (by ADT name, an approximation that is sound because arguments are walked
/// at every application site). Type variables pass: a generic tool's
/// instantiations are checked at each use ([`Checker::check_tool_uses`]).
fn wire_violation(
    registry: &Registry,
    ty: &Type,
    visited: &mut BTreeSet<Name>,
) -> Option<WireViolation> {
    match ty {
        Type::TyVar(_) => None,
        Type::TyFn(..) => Some(WireViolation::Function(ty.clone())),
        Type::TyTuple(elems) => elems
            .iter()
            .find_map(|e| wire_violation(registry, e, visited)),
        Type::TyRecord(fields) => fields
            .values()
            .find_map(|f| wire_violation(registry, f, visited)),
        Type::TyForall(_, _, body) => wire_violation(registry, body, visited),
        Type::TyCon(name, args) => {
            if registry.schemas.contains(name) {
                return Some(WireViolation::Schema(ty.clone()));
            }
            if registry.adt_is_opaque(name.as_str()) {
                return Some(WireViolation::Capability(name.clone()));
            }
            if matches!(name.as_str(), "Pid" | "ReplyTo")
                && registry.adt_constructors(name.as_str()).is_none()
            {
                return Some(WireViolation::Process(ty.clone()));
            }
            if let Some(v) = args
                .iter()
                .find_map(|a| wire_violation(registry, a, visited))
            {
                return Some(v);
            }
            if !visited.insert(name.clone()) {
                return None;
            }
            let ctors = registry.adt_constructors(name.as_str()).unwrap_or(&[]);
            for ctor in ctors {
                let Some(info) = registry.ctor(ctor.as_str()) else {
                    continue;
                };
                for field in ctor_fields(&info.scheme, args) {
                    if let Some(v) = wire_violation(registry, &field, visited) {
                        return Some(v);
                    }
                }
            }
            None
        }
    }
}

/// Whether resolved `ty` is fully known: no unsolved variable, and no rigid
/// signature variable (a lowercase constructor).
fn is_ground(ty: &Type) -> bool {
    match ty {
        Type::TyVar(_) | Type::TyForall(..) => false,
        Type::TyCon(name, args) => !is_var_name(name.as_str()) && args.iter().all(is_ground),
        Type::TyTuple(elems) => elems.iter().all(is_ground),
        Type::TyRecord(fields) => fields.values().all(is_ground),
        Type::TyFn(params, ret, row) => {
            params.iter().all(is_ground)
                && is_ground(ret)
                && row.effects().all(|e| e.args().iter().all(is_ground))
        }
    }
}

/// A constructor's field types, instantiated at the owning ADT's type
/// arguments `args`.
///
/// The scheme is `∀params. fields → Adt<params>` (or the bare instance type
/// when nullary); the return type's variables are matched positionally
/// against `args` to build the instantiation.
fn ctor_fields(scheme: &Type, args: &[Type]) -> Vec<Type> {
    let body = match scheme {
        Type::TyForall(_, _, body) => body,
        other => other,
    };
    let Type::TyFn(fields, ret, _) = body else {
        return Vec::new();
    };
    let mut map = BTreeMap::new();
    if let Type::TyCon(_, ret_args) = ret.as_ref() {
        for (ret_arg, actual) in ret_args.iter().zip(args) {
            if let Type::TyVar(v) = ret_arg {
                map.insert(*v, actual.clone());
            }
        }
    }
    let rows = BTreeMap::new();
    fields.iter().map(|f| f.substitute(&map, &rows)).collect()
}

/// The declaration's type parameters with duplicates removed, first
/// occurrence winning.
fn distinct_params<'a>(declared: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut params: Vec<String> = Vec::new();
    for param in declared {
        if !params.iter().any(|p| p == param) {
            params.push(String::from(param));
        }
    }
    params
}

/// Builds the top-level reference graph: an edge `i → j` whenever the body
/// of function `i` mentions the name of function `j`.
///
/// References are collected purely lexically (any identifier token), so a
/// shadowed use over-approximates into a spurious edge; that can only merge
/// components, which is sound but may reduce polymorphism in pathological
/// shadowing. Precise resolution is not worth the second walk.
fn reference_graph(fns: &[FnDecl]) -> Vec<Vec<usize>> {
    let mut index: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, decl) in fns.iter().enumerate() {
        if let Some(name) = decl.name() {
            index.entry(name).or_insert(i);
        }
    }
    fns.iter()
        .map(|decl| {
            let mut idents = Vec::new();
            if let Some(body) = decl.body() {
                match body.syntax() {
                    Some(node) => collect_idents(node, &mut idents),
                    None => {
                        if let hird_ast::Expr::Name(name) = &body {
                            idents.push(String::from(name.text()));
                        }
                    }
                }
            }
            let mut edges: Vec<usize> = idents
                .iter()
                .filter_map(|name| index.get(name.as_str()).copied())
                .collect();
            edges.sort_unstable();
            edges.dedup();
            edges
        })
        .collect()
}

/// Pushes the text of every identifier token under `node` into `out`.
fn collect_idents(node: &SyntaxNode, out: &mut Vec<String>) {
    for element in node.children_with_tokens() {
        if let Some(token) = element.into_token() {
            if token.kind() == SyntaxKind::IDENT {
                out.push(String::from(token.text()));
            }
        } else if let Some(child) = element.into_node() {
            collect_idents(child, out);
        }
    }
}

/// Tarjan's strongly-connected-components algorithm.
///
/// Components are emitted callees-first (reverse topological order of the
/// condensation), which is exactly the order generalisation needs — and, reused
/// by the whole-program driver, the order modules must be checked in.
pub(crate) fn tarjan(graph: &[Vec<usize>]) -> Vec<Vec<usize>> {
    /// Mutable traversal state shared by the recursive walk.
    struct State<'g> {
        /// Adjacency lists.
        graph: &'g [Vec<usize>],
        /// Discovery index per node; `u32::MAX` marks unvisited.
        index: Vec<u32>,
        /// Smallest index reachable from each node.
        lowlink: Vec<u32>,
        /// Whether each node is currently on the component stack.
        on_stack: Vec<bool>,
        /// The component stack.
        stack: Vec<usize>,
        /// Next discovery index.
        next: u32,
        /// Completed components.
        out: Vec<Vec<usize>>,
    }

    /// Visits `v`, emitting its component once the root is closed.
    fn connect(state: &mut State<'_>, v: usize) {
        state.index[v] = state.next;
        state.lowlink[v] = state.next;
        state.next += 1;
        state.stack.push(v);
        state.on_stack[v] = true;
        for &w in &state.graph[v] {
            if state.index[w] == u32::MAX {
                connect(state, w);
                state.lowlink[v] = state.lowlink[v].min(state.lowlink[w]);
            } else if state.on_stack[w] {
                state.lowlink[v] = state.lowlink[v].min(state.index[w]);
            }
        }
        if state.lowlink[v] == state.index[v] {
            let mut component = Vec::new();
            loop {
                let w = state.stack.pop().expect("component stack underflow");
                state.on_stack[w] = false;
                component.push(w);
                if w == v {
                    break;
                }
            }
            component.sort_unstable();
            state.out.push(component);
        }
    }

    let n = graph.len();
    let mut state = State {
        graph,
        index: alloc::vec![u32::MAX; n],
        lowlink: alloc::vec![0; n],
        on_stack: alloc::vec![false; n],
        stack: Vec::new(),
        next: 0,
        out: Vec::new(),
    };
    for v in 0..n {
        if state.index[v] == u32::MAX {
            connect(&mut state, v);
        }
    }
    state.out
}

#[cfg(test)]
mod tests {
    use alloc::vec;
    use alloc::vec::Vec;

    use super::tarjan;

    /// A self-loop is its own one-node component, not an error.
    #[test]
    fn self_loop_is_one_component() {
        let graph: Vec<Vec<usize>> = vec![vec![0]];
        let expected: Vec<Vec<usize>> = vec![vec![0]];
        assert_eq!(tarjan(&graph), expected);
    }

    /// Edgeless nodes are each their own component.
    #[test]
    fn isolated_nodes_are_singletons() {
        let graph: Vec<Vec<usize>> = vec![vec![], vec![], vec![]];
        let expected: Vec<Vec<usize>> = vec![vec![0], vec![1], vec![2]];
        assert_eq!(tarjan(&graph), expected);
    }

    /// A 2-cycle (`0 → 1 → 0`) collapses to a single component, held
    /// ascending.
    #[test]
    fn mutual_recursion_is_one_component() {
        let graph: Vec<Vec<usize>> = vec![vec![1], vec![0]];
        let expected: Vec<Vec<usize>> = vec![vec![0, 1]];
        assert_eq!(tarjan(&graph), expected);
    }

    /// `0 → 1` with `1` a leaf emits the callee first: generalisation must
    /// close over `1`'s scheme before `0` is checked.
    #[test]
    fn callee_is_emitted_before_caller() {
        let graph: Vec<Vec<usize>> = vec![vec![1], vec![]];
        let expected: Vec<Vec<usize>> = vec![vec![1], vec![0]];
        assert_eq!(tarjan(&graph), expected);
    }

    /// A diamond (`0 → {1, 2} → 3`) emits the shared sink `3` first and the
    /// root `0` last — reverse-topological over the four singletons.
    #[test]
    fn diamond_orders_sink_first_root_last() {
        let graph: Vec<Vec<usize>> = vec![vec![1, 2], vec![3], vec![3], vec![]];
        let result = tarjan(&graph);
        assert_eq!(result.first(), Some(&vec![3]), "sink first");
        assert_eq!(result.last(), Some(&vec![0]), "root last");
        assert_eq!(result.len(), 4, "four singleton components");
    }

    /// A cycle with an external dependant (`0 ↔ 1`, `2 → 0`) emits the
    /// cycle as one component before its caller `2`.
    #[test]
    fn cycle_precedes_its_dependant() {
        let graph: Vec<Vec<usize>> = vec![vec![1], vec![0], vec![0]];
        let expected: Vec<Vec<usize>> = vec![vec![0, 1], vec![2]];
        assert_eq!(tarjan(&graph), expected);
    }
}
