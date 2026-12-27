//! The walk (the `Checker` class in check.ts): one pass in source order over
//! every statement list, each list hoisted, prescanned, then checked
//! statement by statement. Each construct's rules live in its family's
//! module (`crate::families`); this file decides what is walked, in which
//! scope, and in which order.

use movement_parser::ast::{
    AwaitExpression, AwaitSource, ClosureExpression, ExprSlot, ExtractExpression,
    LinkTarget, MatchExpression, MovementDeclaration, ParamTypeRef, PathHead, PathRoot, RValue, Span,
    Statement, TraversalBlock, UntilCondition, ValueType, WriteExpression, WriteTarget,
};
use movement_parser::catalog::types::CatalogSnapshot;

use crate::diagnostic::Diagnostic;
use crate::families::returns::Body;
use crate::families::walks::{WalkUse, WrittenType};
use crate::types::field::{HeldHandle, Ty, mixed_tuple_message};
use crate::types::{TypeEnv, Typing};

use crate::types::narrowing::{condition_proofs, negative_condition_proofs};
use crate::types::position::Position;
use crate::families::names::spell_name;
use crate::scope::{Resolution, ScopeId, Scopes, Symbol, SymbolKind};
use movement_parser::lowering::condition::MovementCondition;

use crate::slots::{collect_expression_names, condition_of_slot, expression_of_slot, expression_of_text, extract_hop_aliases, is_bare_ident, is_literal_word};

/// `EXPRESSION_ROOT_PROBE`: what an expression root is spelled as in a probe.
pub(crate) const EXPRESSION_ROOT_PROBE: &str = "__movement_expression_root__";

/// The scalar names a value type may be written as (`<number>`).
pub(crate) const SCALAR_TYPE_NAMES: &[&str] = &["text", "number", "boolean", "date", "datetime", "file", "json"];

pub struct Checker<'c> {
    pub catalog: &'c CatalogSnapshot,
    /// Whether file imports resolve (the snapshot carries files).
    pub resolves_files: bool,
    pub scopes: Scopes,
    pub diagnostics: Vec<Diagnostic>,
    /// Depth of type-only walks, which report nothing.
    pub type_only: usize,
    /// Each catalog schema an instance was built from, read once.
    pub schemas: std::collections::HashMap<usize, std::rc::Rc<movement_parser::catalog::types::InstanceSchema>>,
    /// What the listens family remembers across the file.
    pub listens: crate::families::listens::ListenState,
    /// The resolved file imports, and each library once checked.
    pub imports: crate::families::imports::ImportState,
    /// Where a call is written with a bare name the program binds there
    ///, by file (none for the root) and line and column:
    /// a spelling finding about that name does not stand there
    /// (crate::families::names, `spelling_stands`).
    pub bound_callees: std::cell::RefCell<std::collections::HashSet<(Option<String>, usize, usize)>>,
    /// Where an old `SORT(xs, name)` is written with a variable in scope that
    /// its rewrite would read differently (`SpellingFinding::unsafe_if_bound`),
    /// keyed as `bound_callees`: its fix is not marked safe there.
    pub bound_sort_keys: std::cell::RefCell<std::collections::HashSet<(Option<String>, usize, usize)>>,
    /// Checking for a move up from this version (`upgradingFrom`).
    pub upgrading_from: Option<&'c str>,
    /// The plugin a host limits a listen's senders with (crate::CheckOptions).
    pub limiting_function: Option<&'c str>,
    /// Where the checked file's last import ends: a fix that imports a
    /// plugin adds its import after it (MOV_LISTEN_NOW_OPEN).
    pub last_import: Option<movement_parser::ast::Span>,
    /// The host's zone database.
    pub zones: &'c dyn crate::host::ZoneLookup,
    /// Each movement's parameter names, by its symbol (`ScopeSymbol.movement`).
    /// The bodies being walked, innermost last, each collecting its `return`s.
    pub return_stack: Vec<crate::families::returns::ReturnCollector>,
    /// The file-level value being checked, while its right-hand
    /// side is: a call the engine would run inside it is refused where it is
    /// written (`hoist_nested_calls`, crate::families::file_values).
    pub file_value: Option<String>,
    /// Whether each function a call can vouch for hands a value back, by its
    /// symbol: a movement's body, or a closure bound to a name.
    pub function_returns: std::collections::HashMap<crate::scope::SymbolId, bool>,
    /// Of those that hand a value back, each that can also end without one,
    /// and where: its call's value is refused as a call to one that returns
    /// nothing is, since the run has no value to bind on that path.
    pub function_ends_without_value: std::collections::HashMap<crate::scope::SymbolId, crate::families::closures::EndsWithoutValue>,
    /// `type Score = <number | null>`: what each alias names and the scope
    /// it is read in, typed where it is used (an alias may name a record of
    /// a connection bound after it).
    pub aliases: std::collections::HashMap<crate::scope::SymbolId, (ParamTypeRef, ScopeId)>,
    /// Each written type's address, typed once, the first time it is needed,
    /// by where it is written (crate::families::walks, `kept_address`).
    pub(crate) addresses: std::cell::RefCell<std::collections::HashMap<crate::families::walks::WrittenAt, crate::families::walks::KeptAddress>>,
    /// Each function's record parameters' need cells (`FieldsNeed`).
    pub param_needs: std::cell::RefCell<std::collections::HashMap<crate::binding_types::NeedOwner, std::collections::HashMap<String, crate::types::position::NeedRef>>>,
    /// Functions declared with a name, typed as the closures they are when
    /// read as values.
    pub function_values: std::collections::HashMap<crate::scope::SymbolId, crate::types::position::ClosureType>,
    /// The calls of functions a walk's WHERE or ORDER BY makes, judged when
    /// the check ends.
    pub per_record: crate::families::calls::PerRecordCalls,
    /// Closures that call themselves by name without declaring what they return.
    pub selves: crate::families::closures::Selves,
    /// Whether each open body may wait, and what each named function does.
    pub effects: crate::families::flow::Effects,
    /// The races around the walk, for awaits no `sleep` races.
    pub races: crate::families::flow::Races,
    /// Movement bodies walked to learn what a call to them returns and does.
    pub inference: crate::families::calls::Inference,
    /// Node declarations, as their uses read them.
    pub nodes: crate::families::nodes::NodeState,
    /// What the check settles on nodes for the engine (crate::answer).
    pub stamps: crate::answer::Stamps,
    /// Where records enter the run and which edges are awaited, for the
    /// stamps settled after the walk (families::wait_entries).
    pub wait_entries: crate::families::wait_entries::WaitEntries,
    /// The parser's MOV_V5_SPELLING findings whose fix depends on a type, by
    /// span: the message and fix the checker, which knows the type, gives
    /// them instead (families::typed_spelling).
    pub respelled: indexmap::IndexMap<(usize, usize, usize, usize), crate::families::typed_spelling::Respelled>,
    /// The calls a typed refusal says more of than the arity check can
    /// (`Number.round(x, places)`): the refusal replaces the arity
    /// diagnostic of each (`TreeAt::call_key`).
    pub arity_replaced: std::collections::HashSet<crate::families::calls::CallKey>,
    /// A call with named arguments to a function or a plugin whose parameters
    /// are known: its parameters in order, by where its first
    /// argument's value starts — what the parser's finding for it needs for
    /// its fix.
    pub named_orders: std::collections::HashMap<(usize, usize), crate::families::typed_spelling::ArgOrder>,
    /// A slot with its nested calls hoisted (`hoist_nested_calls`), by its
    /// span and rewritten text: the text as written, which a message or a fix
    /// quotes (the TypeScript's rewritten slot keeps its text; only its tree
    /// reads the hoisted names). Offsets agree, the rewrite being padded.
    pub hoisted_texts: std::collections::HashMap<HoistedKey, String>,
    /// The name each call hoisted out of an expression is bound to, by where
    /// the call starts in the file (`nested_call_name`).
    pub nested_call_names: std::cell::RefCell<std::collections::HashMap<(usize, usize), String>>,
    /// Each hoisted call's name, and the call as the author wrote it.
    pub nested_call_texts: std::cell::RefCell<std::collections::HashMap<String, String>>,
    /// Each index read hoisted out of an expression, by the name it is bound
    /// to: its structure, and its text as written.
    pub entry_reads: std::collections::HashMap<String, (crate::types::narrowing::EntryRead, String)>,
    /// What a condition or a guard proved about an entry (`l[1] != null`),
    /// for the scope it holds in: a later hoisted read of the entry there is
    /// narrowed as it is declared.
    pub proven_entries: Vec<(ScopeId, crate::types::narrowing::EntryRead, crate::types::narrowing::PresenceProof)>,
    /// The file's statements' spans, and every name it declares or binds at
    /// its top (with the shapes the extraction keyword's rewrites generate):
    /// where a rewrite hoists a declaration, and the names it may not take.
    pub file_statement_spans: Vec<Span>,
    pub file_names: std::collections::HashSet<String>,
    /// Each plugin package imported, by its local name: the
    /// members it binds as `web.fetchUrl` (crate::families::names).
    pub packages: std::collections::HashMap<String, Vec<movement_parser::catalog::packages::PackageMember>>,
    /// Each scope a body of the program checked opens, with the text it
    /// covers (crate::query): what a position in the file can see.
    pub extents: Vec<(Span, ScopeId)>,
    /// What the walk resolved, noted for the story analysis (crate::story);
    /// `None`, and nothing noted, unless a story was asked for.
    pub story: Option<Box<crate::story::Recording>>,
    /// Each walk from a connection typed in the program's own text, by the
    /// span of the slot or head it is in (crate::walk_list); `None`, and
    /// nothing noted, unless they were asked for.
    pub(crate) walks: Option<Vec<(Span, crate::walk_list::NotedWalk)>>,
    /// Each name the program's text declared, for the answer's `bindings`
    /// (crate::written_type); `None`, and nothing noted, unless asked for.
    pub(crate) declared: Option<crate::written_type::Declared>,
    /// What a resumed run knows (crate::resume_view); `None` for any other
    /// check, which then marks nothing and types every binding as written.
    pub(crate) resume: Option<Box<crate::resume_view::Resume>>,
    /// The fires asked about and what each was found to hand its function
    /// (crate::fires_fit); `None`, and nothing noted, unless asked for.
    pub(crate) fires: Option<Box<crate::fires_fit::FireNotes>>,
}

/// What a closure's caller supplies (`checkClosure`'s `suppliedParams`): the
/// first `count` parameters, `types` saying what it hands each where the
/// closure leaves the type out (contextual typing); and, for a filter's
/// function, the parameter whose presence its answer may prove (`keeps`).
/// What an untyped parameter no caller hands is: absent, where a call may
/// leave it out; otherwise nothing is known of it.
pub fn never_handed(param: &movement_parser::ast::MovementParam) -> crate::types::position::PlaneType {
    let field = param.optional.then_some(crate::types::field::Ty::Absent);
    crate::types::position::PlaneType { field, pos: None }
}

pub struct Supplied<'a> {
    pub count: usize,
    pub types: &'a [crate::types::position::PlaneType],
    pub keeps: Option<&'a str>,
}

/// A write's scopes, one per record its root may be (`scopesByMember`).
struct ByMember {
    /// The name written to.
    name: String,
    members: Vec<Position>,
    scopes: Vec<ScopeId>,
}

/// How `checkExprSlot` reads a slot (`SlotOptions`).
#[derive(Default, Clone, Copy)]
pub struct SlotOptions<'f> {
    /// The value is kept as written (`holdsValue`): typed exactly, not read.
    pub holds_value: bool,
    /// A `through` stage's argument: the fields it may (and may not yet) read.
    pub fields: Option<&'f crate::families::extraction::ThroughFields>,
    /// The engine objects (records, files) the slot's target takes
    /// (`heldTakes`): the first one held inside the value that the walk does
    /// not accept is found (`SlotTyped::held`). `None`: nobody asks.
    pub held_takes: Option<crate::types::field::HandleKinds>,
    /// Asked of every object of a kind `held_takes` names, wherever the walk
    /// meets it, with the type of the whole value (`inspectHeld`).
    pub inspect_held: Option<&'f SlotInspect>,
    /// A write's field value: the functions its destination field offers
    /// (`WritableRootSchema::field_functions`), which a plain call may name.
    pub offered: &'f [String],
}

/// `SlotOptions::inspect_held`: an accepted object and the whole value's type.
pub type SlotInspect = std::rc::Rc<dyn Fn(HeldHandle, Option<&Ty>) -> Option<HeldHandle>>;

/// `slotHeldWalk`: the walk a slot's options ask for, its inspection told the
/// whole value's type.
fn slot_held_walk(takes: Option<crate::types::field::HandleKinds>, inspect: Option<&SlotInspect>, shape: Option<&Ty>) -> Option<crate::types::field::HeldWalk> {
    let mut walk = takes?.walk();
    if let Some(inspect) = inspect {
        let (inspect, shape) = (std::rc::Rc::clone(inspect), shape.cloned());
        walk.inspect = Some(std::rc::Rc::new(move |held| inspect(held, shape.as_ref())));
    }
    Some(walk)
}

/// What `checkExprSlot` answers: the slot parsed (not for a bare name), its
/// value type, and what it may hold where its type cannot say.
#[derive(Default)]
#[allow(dead_code)] // what the families read off a slot; none reads it yet
pub struct SlotTyped {
    pub expr: Option<movement_parser::lowering::expression::Expression>,
    pub ty: Option<Ty>,
    pub may_hold: Option<Ty>,
    /// The record or file the value holds that the slot's target does not
    /// take, where `SlotOptions::held_takes` asked.
    pub held: Option<crate::types::field::HeldHandle>,
}

/// What a right-hand side carries onto the name it is bound to.
#[derive(Default)]
pub struct Bound {
    pub is_closure: bool,
    /// A construction bound to a name is an instance, not a plain binding.
    pub is_instance: bool,
    /// For an instance: the adapter that constructed it.
    pub adapter: Option<String>,
    /// For an instance: what its construction built.
    pub instance: Option<std::rc::Rc<crate::families::systems::Instance>>,
    /// The record the value is, when checking it typed one (a node literal, a lazy walk).
    pub pos: Option<Position>,
    /// For a closure: whether calling it may wait.
    pub closure_row: crate::families::flow::EffectRow,
    /// For a function's call: what it hands back.
    pub returned: Option<crate::types::position::ReturnShape>,
    /// For a closure: what its body was found to hand back.
    pub closure_returns: Option<crate::types::position::ReturnShape>,
    /// For a traversal-headed block: what each walk of its body hands back,
    /// collected in the order its head walks.
    pub collected: Option<(crate::types::position::ReturnShape, crate::types::field::CollectionOrder)>,
    /// Bound on the node plane with a record nobody could type
    /// (`bindingPlane: 'node'` and no `posType`).
    pub record: bool,
    /// For a combinator: its answer, one slot per arm.
    pub receipt: Option<crate::families::closures::Receipt>,
    /// For a `MAP` whose function hands back functions: what each returns.
    pub arms_each_return: Option<crate::types::position::ReturnShape>,
}

impl Bound {
    /// A record bound on the node plane: its type, or a record nobody could
    /// type (`bindingPlane: 'node'` with or without a `posType`).
    fn on_node_plane(pos: Option<crate::types::Position>) -> Bound {
        let record = pos.is_none();
        Bound { pos, record, ..Bound::default() }
    }
}

/// Whether checking `statement`, written at a file's top, checks a
/// function's body: a function's own, or a listen's, which checks the
/// function it fires.
fn checks_a_body(statement: &Statement) -> bool {
    match statement {
        Statement::Movement(movement) => !movement.listen_handler,
        Statement::Listen(_) => true,
        Statement::Import(_)
        | Statement::Assign(_)
        | Statement::Shape(_)
        | Statement::Type(_)
        | Statement::Write(_)
        | Statement::Match(_)
        | Statement::Call(_)
        | Statement::Fire(_)
        | Statement::Block(_)
        | Statement::Link(_)
        | Statement::Unlink(_)
        | Statement::Delete(_)
        | Statement::Refresh(_)
        | Statement::If(_)
        | Statement::Await(_)
        | Statement::Combinator(_)
        | Statement::Collection(_)
        | Statement::Return(_)
        | Statement::Error(_) => false,
    }
}

/// A slot by its span and its text (`Span` is not hashable).
type HoistedKey = ((usize, usize, usize, usize), String);

fn hoisted_key(slot: &ExprSlot) -> HoistedKey {
    let Span { start, end } = slot.span;
    ((start.line, start.col, end.line, end.col), slot.raw.clone())
}

impl<'c> Checker<'c> {
    /// A slot's text as the author wrote it, through any hoisting of its
    /// nested calls — what a message or a fix quotes of it.
    pub fn written_text<'s>(&'s self, slot: &'s ExprSlot) -> &'s str {
        self.hoisted_texts.get(&hoisted_key(slot)).map_or(slot.raw.as_str(), String::as_str)
    }

    /// Remembers that `rewritten` is `written` with its nested calls hoisted.
    pub fn note_hoisted(&mut self, rewritten: &ExprSlot, written: String) {
        self.hoisted_texts.insert(hoisted_key(rewritten), written);
    }

    /// Program text a message suggests, in this program's spelling.
    pub fn code(&self, text: &str) -> String {
        movement_parser::surface::phrase::spell_code(text)
    }

    pub fn new(catalog: &'c CatalogSnapshot, options: &crate::CheckOptions<'c>, resolves_files: bool) -> Self {
        Checker {
            catalog,
            zones: options.zones,
            resolves_files,
            scopes: Scopes::default(),
            diagnostics: Vec::new(),
            type_only: 0,
            listens: Default::default(),
            imports: Default::default(),
            bound_callees: Default::default(),
            bound_sort_keys: Default::default(),
            schemas: Default::default(),
            upgrading_from: options.upgrading_from,
            limiting_function: options.limiting_function,
            last_import: None,
            return_stack: Vec::new(),
            file_value: None,
            function_returns: Default::default(),
            function_ends_without_value: Default::default(),
            function_values: Default::default(),
            per_record: Default::default(),
            aliases: Default::default(),
            addresses: Default::default(),
            param_needs: Default::default(),
            selves: Default::default(),
            effects: Default::default(),
            races: Default::default(),
            inference: Default::default(),
            nodes: Default::default(),
            stamps: Default::default(),
            wait_entries: Default::default(),
            respelled: Default::default(),
            arity_replaced: Default::default(),
            named_orders: Default::default(),
            hoisted_texts: Default::default(),
            nested_call_names: Default::default(),
            nested_call_texts: Default::default(),
            entry_reads: Default::default(),
            proven_entries: Vec::new(),
            file_statement_spans: Vec::new(),
            file_names: Default::default(),
            packages: Default::default(),
            extents: Vec::new(),
            story: None,
            walks: None,
            declared: None,
            resume: None,
            fires: None,
        }
    }

    pub fn push(&mut self, mut diagnostic: Diagnostic) {
        if self.type_only == 0 {
            // A list a slot did not print as written keeps its words.
            diagnostic.never_absent = None;
            let diagnostic = self.marked(diagnostic);
            self.diagnostics.push(diagnostic);
        }
    }

    /// What a typing reported, surfaced.
    pub fn push_typed(&mut self, diagnostics: Vec<Diagnostic>) {
        for diagnostic in diagnostics {
            self.push(diagnostic);
        }
    }

    /// `scope` is the one the text at `span` of the program checked sees
    /// (not a library's, not a walk made only to learn types).
    pub(crate) fn note_extent(&mut self, span: Span, scope: ScopeId) {
        if self.type_only == 0 && self.imports.current_path().is_none() {
            self.extents.push((span, scope));
        }
    }

    pub fn report(&mut self, code: &str, message: impl Into<String>, span: Span) {
        self.push(Diagnostic::error(code, message, span));
    }

    pub fn run(&mut self, statements: &[Statement]) -> ScopeId {
        let file = self.scopes.open(None);
        self.declare_units(file);
        self.enter_file_facts(statements);
        self.check_statement_list(statements, file);
        self.report_lost_types(None);
        self.report_lazy_retired(statements);
        self.report_missing_listens();
        self.report_waits_that_may_hang();
        self.report_carried_waits_counted_from_the_walk();
        file
    }

    /// The file's statements' spans and the names it holds at its top
    /// (`fileStatementSpans`, `fileNames`), for the file now checked; what
    /// they were, to restore when a library's check ends.
    pub(crate) fn enter_file_facts(&mut self, statements: &[Statement]) -> (Vec<Span>, std::collections::HashSet<String>) {
        let spans = statements.iter().map(Statement::span).collect();
        let mut names = std::collections::HashSet::new();
        for statement in statements {
            match statement {
                Statement::Import(import) => names.extend(import.names.iter().map(|n| n.alias.clone().unwrap_or_else(|| n.name.clone()))),
                Statement::Assign(s) => _ = names.insert(s.name.clone()),
                Statement::Shape(s) => _ = names.insert(s.name.clone()),
                Statement::Type(s) => _ = names.insert(s.name.clone()),
                Statement::Movement(s) => _ = names.insert(s.name.clone()),
                _ => {}
            }
        }
        (std::mem::replace(&mut self.file_statement_spans, spans), std::mem::replace(&mut self.file_names, names))
    }

    pub fn check_statement_list(&mut self, statements: &[Statement], scope: ScopeId) {
        self.hoist_declarations(statements, scope);
        self.prescan_pending(statements, scope);
        if self.scopes.scope(scope).parent.is_some() {
            for statement in statements {
                self.check_statement_framed(statement, scope);
            }
            return;
        }
        // A function's body sees the file's declarations wherever it is
        // written, as TypeScript's does: the file's own statements are
        // checked in written order, each binding and node settled at its own
        // statement, and every body after them. A statement that needs a
        // body's result infers it from the body there (`infer_movement`).
        self.listens.note_fired(statements);
        let (bodies, own): (Vec<&Statement>, Vec<&Statement>) = statements.iter().partition(|statement| checks_a_body(statement));
        for statement in own.into_iter().chain(bodies) {
            self.report_file_statement_never_runs(statement);
            self.check_statement_framed(statement, scope);
        }
    }

    /// `hoistDeclarations`: types first, then movements and node declarations.
    fn hoist_declarations(&mut self, statements: &[Statement], scope: ScopeId) {
        let mut aliases = Vec::new();
        for statement in statements {
            if let Statement::Type(declaration) = statement {
                if self.scopes.scope(scope).parent.is_some() {
                    self.report_type_not_at_file_level(declaration);
                }
                let symbol = Symbol::new(&declaration.name, SymbolKind::Type, declaration.span);
                if let Some(existing) = self.declare_authored(scope, symbol, declaration.span) {
                    self.report_duplicate_declaration(&declaration.name, existing, declaration.span);
                }
                match &declaration.type_ {
                    Some(_) => aliases.push(declaration),
                    None => self.type_declared(scope, &declaration.name, &declaration.options),
                }
            }
        }
        let (cycles, too_long) = self.type_aliases(&aliases, scope);
        for alias in too_long {
            self.report(crate::codes::TYPE_ALIAS_CHAIN_TOO_LONG, movement_parser::ast::AliasChainTooLong::message(&alias.name), alias.span);
        }
        for (alias, path) in cycles {
            let message = format!(
                "The type '{}' names itself ({}) — an alias names a type that comes, in the end, to one written out, such as <number | null>",
                alias.name,
                path.join(" → ")
            );
            self.report(crate::codes::TYPE_ALIAS_CYCLE, message, alias.span);
        }
        for statement in statements {
            let (name, kind, span) = match statement {
                Statement::Movement(m) => (&m.name, SymbolKind::Movement, m.span),
                Statement::Shape(s) => (&s.name, SymbolKind::Shape, s.span),
                _ => continue,
            };
            let handler = matches!(statement, Statement::Movement(m) if m.listen_handler);
            if kind == SymbolKind::Movement {
                self.check_function_name(name, span, scope);
            }
            let mut symbol = Symbol::new(name, kind, span);
            symbol.listen_handler = handler;
            let existing = self.declare_authored(scope, symbol, span);
            if let Some(existing) = existing {
                self.report_duplicate_declaration(name, existing, span);
            }
            match statement {
                Statement::Movement(movement) => {
                    if handler {
                        self.listens.note_handler(movement);
                    }
                    if existing.is_none() {
                        self.note_movement(scope, movement);
                        self.note_movement_params(movement, scope);
                    }
                }
                Statement::Shape(shape) => {
                    self.declare_shape(scope, shape, existing.is_none());
                }
                _ => {}
            }
        }
        self.bind_node_aliases(&aliases, scope);
        let mut visited = Vec::new();
        for statement in statements {
            if let Statement::Shape(shape) = statement {
                self.inherit_at_hoist(shape, scope, &mut visited);
            }
        }
    }

    /// The engine refuses a `type` statement inside a function (the statement
    /// itself is unsupported there, as of 0.17.0), so no program that has one
    /// runs: the checker says where it goes, instead of passing it.
    fn report_type_not_at_file_level(&mut self, declaration: &movement_parser::ast::TypeDeclaration) {
        let message = format!("The type '{0}' is written inside a function, and a `type` is written at the top of the file: move the line `type {0} = …` to the top of the file", declaration.name);
        self.report(crate::codes::TYPE_NOT_AT_FILE_LEVEL, message, declaration.span);
    }

    /// `prescanPending`: names a later `=` or `import` in this list binds.
    fn prescan_pending(&mut self, statements: &[Statement], scope: ScopeId) {
        for statement in statements {
            let names: Vec<String> = match statement {
                Statement::Assign(a) => vec![a.name.clone()],
                Statement::Import(i) => i.names.iter().map(|n| n.alias.clone().unwrap_or_else(|| n.name.clone())).collect(),
                _ => continue,
            };
            for name in names {
                if !self.scopes.has_own(scope, &name) {
                    self.scopes.scope_mut(scope).pending.insert(name);
                }
            }
        }
    }

    pub(crate) fn check_statement(&mut self, statement: &Statement, scope: ScopeId) {
        match statement {
            Statement::Import(import) => self.check_import(import, scope),
            Statement::Assign(assign) => {
                self.check_reserved_name(&assign.name, assign.span);
                let at_file = self.return_stack.is_empty();
                if at_file {
                    self.report_file_value_kind(&assign.name, &assign.value, assign.span, scope);
                }
                let outer = std::mem::replace(&mut self.file_value, at_file.then(|| assign.name.clone()));
                let reported_before = self.diagnostics.len();
                let bound = self.check_rvalue(&assign.value, scope, Some(&assign.name), assign.span);
                self.file_value = outer;
                // Whatever kind of value it is, a name whose value drew an error
                // and has no type is marked, so what is done with the name says
                // nothing more; a value with a type is judged by it everywhere.
                let value_refused = self.diagnostics[reported_before..].iter().any(|d| d.severity.is_none());
                self.declare_binding(&assign.name, assign.span, &bound, scope);
                if bound.is_closure
                    && let Some(id) = self.scopes.scope(scope).symbols.get(&assign.name).copied()
                {
                    self.effects.closures.insert(id, bound.closure_row);
                    if let RValue::Closure { closure } = &assign.value {
                        self.bind_closure_holder(id, closure.span);
                    }
                }
                let mut types = self.bound_types(Some(&assign.name), &assign.value, &bound, scope);
                if let Some(written) = &assign.type_ {
                    types = self.check_typed_variable(assign, written, types.as_ref(), scope).or(types);
                }
                if value_refused && !types.as_ref().is_some_and(crate::types::scope_env::SymbolTypes::has_type) {
                    types.get_or_insert_with(crate::types::scope_env::SymbolTypes::default).refused = true;
                }
                if let Some(mut types) = types {
                    self.within_type_limit(&assign.name, &mut types.field, &mut types.may_hold, Some(assign.span));
                    self.note_bound_entry(&assign.value, assign.span, &types);
                    self.set_types(scope, &assign.name, types);
                }
                if self.recording() {
                    self.record_assigned(&assign.name, &assign.value, scope);
                }
                self.note_shape_alias(&assign.name, &assign.value, scope);
                self.note_undescribed_alias(&assign.name, &assign.value, scope);
                self.note_closure_returns(&assign.name, &assign.value, scope);
                self.narrow_after_value(&assign.value, scope);
            }
            Statement::Type(declaration) => {
                // An alias is its target written where it is used, so a target
                // that would be refused written in place is refused once, here,
                // as it is there (`type R = <Nope>` as `r: <Nope>`). Uses then
                // say nothing more.
                if let Some(written) = &declaration.type_ {
                    self.report_written_type(written, scope, &WalkUse::Type);
                }
            }
            Statement::Shape(shape) => {
                if !self.scopes.has_own(scope, &shape.name) {
                    self.declare_authored(scope, Symbol::new(&shape.name, SymbolKind::Shape, shape.span), shape.span);
                    self.declare_shape(scope, shape, true);
                }
                self.settle_shape(shape, scope);
            }
            // Its listen checks it, typed by what lands there.
            Statement::Movement(movement) if movement.listen_handler => {}
            Statement::Movement(movement) => self.check_movement(movement, scope),
            Statement::Listen(listen) => self.check_listen(listen, scope),
            Statement::Write(write) => {
                self.check_handled_write(&write.write, scope, false);
            }
            Statement::Match(statement) => {
                self.check_match(&statement.r#match, scope);
                self.check_match_rules(&statement.r#match, scope, false);
                self.report_unnamed_match(statement.span);
            }
            Statement::Call(call) => self.check_call_statement(call, scope),
            Statement::Fire(fire) => self.check_fire(fire, scope),
            Statement::Block(block) => {
                self.check_traversal_block(&block.block, scope, None);
            }
            Statement::Link(link) => {
                self.check_link(&link.link, scope);
            }
            Statement::Unlink(unlink) => {
                if self.recording() {
                    let touches = self.instance_named(&unlink.from, scope);
                    let what = crate::story::What::Unlink { from: unlink.from.clone(), edge: unlink.edge.clone(), to: unlink.to.clone(), touches };
                    self.record_node(unlink.span, scope, what);
                }
                self.resolve_name(&unlink.from, unlink.span, scope);
                self.resolve_name(&unlink.to, unlink.span, scope);
                self.report_absent_edge_end("unlink", &unlink.from, &unlink.edge, Some(&unlink.to), unlink.span, scope);
                let ends = crate::families::writes::LinkEnds { verb: crate::families::writes::LinkVerb::Unlink, from: &unlink.from, edge: &unlink.edge, to: Some(&unlink.to), span: unlink.span };
                self.check_link_ends(ends, scope);
            }
            Statement::Delete(delete) => {
                if self.recording() {
                    let touches = self.instance_named(&delete.name, scope);
                    self.record_node(delete.span, scope, crate::story::What::Delete { subject: delete.name.clone(), touches });
                }
                self.resolve_name(&delete.name, delete.span, scope);
                self.check_delete_rules(&delete.name, delete.span, scope);
            }
            Statement::Refresh(refresh) => {
                if self.recording() {
                    let touches = self.instance_named(&refresh.name, scope);
                    self.record_node(refresh.span, scope, crate::story::What::Refresh { subject: refresh.name.clone(), touches });
                }
                match self.scopes.resolve(scope, &refresh.name) {
                    failure @ (Resolution::Pending | Resolution::Escaped { .. } | Resolution::Unknown) => {
                        self.report_resolution_failure(&refresh.name, refresh.name_span, failure)
                    }
                    _ => self.check_refresh_rules(&refresh.name, refresh.name_span, scope),
                }
            }
            Statement::If(statement) => self.check_if(statement, scope),
            Statement::Await(statement) => {
                self.check_await(&statement.r#await, scope, None);
            }
            Statement::Return(statement) => self.check_return(statement, scope),
            Statement::Combinator(statement) => {
                self.report_combinator_form(&statement.combinator, None);
                self.check_combinator(&statement.combinator, scope);
            }
            Statement::Collection(statement) => {
                self.check_collection_op(&statement.collection, scope, None);
            }
            Statement::Error(statement) => self.check_fail_statement(statement, scope),
        }
    }

    /// The statement `fail(message)`: its message is held to text as the
    /// expression `fail`'s is (`stdlib::FAIL`'s parameter): a value of
    /// another type is refused once, with the call that writes it as text
    /// (`typed_spelling::not_taken`), and a JSON value by the opaque value
    /// rule. The statement's slot is the message alone, so the fix's edits
    /// go either side of it.
    fn check_fail_statement(&mut self, statement: &movement_parser::ast::ErrorStatement, scope: ScopeId) {
        let message = &statement.message;
        let typed = self.check_expr_slot_as(message, scope, false);
        // A bare name's slot is typed without its expression.
        let Some(expr) = typed.expr.clone().or_else(|| expression_of_slot(message).ok()) else { return };
        let env = self.typing_env(scope);
        let refused = {
            let mut typing = Typing::new(&env, message.span);
            typing.infer(&expr);
            // Asks only whether it refuses: the message's slot was checked above (`check_expr_slot_as`).
            typing.drop_plugin_calls();
            typing.diagnostics.iter().any(|d| d.severity.is_none())
        };
        let Some(one) = crate::families::members::one_value_handed_on(&env, &expr, typed.ty.as_ref(), refused) else { return };
        if one == crate::families::members::OneValue::Json {
            if let Some(json) = crate::families::values::json_opaque_message(typed.ty.as_ref(), "handed to ERROR") {
                self.push(Diagnostic::error(crate::codes::JSON_OPAQUE, json, message.span));
            }
            return;
        }
        let refused_untyped = one == crate::families::members::OneValue::Untyped && crate::types::stdlib::FAIL.params[0].untyped == crate::types::stdlib::Untyped::Refused;
        if !refused_untyped && !crate::families::members::is_written_as_text(&one) {
            return;
        }
        let crate::types::stdlib::Respelled::NotText { joined_by } = crate::types::stdlib::FAIL.params[0].respelled else { return };
        let callee = movement_parser::surface::table::spell(crate::types::stdlib::FAIL.name);
        let raw = message.raw.trim();
        // The slot is the message as written; a retired call in it is never
        // printed (it has its own refusal).
        let quoted = movement_parser::expr::parse_expression(raw).is_ok_and(|tree| !crate::families::typed_spelling::calls_retired(&tree));
        // A text literal is never written inside an interpolated part: an
        // untyped message that is not a name or a field read has no call.
        let nested = one == crate::families::members::OneValue::Untyped && !crate::families::typed_spelling::is_plain_read(raw);
        let whole = |before: &str, after: &str| (quoted && !nested).then(|| format!("{callee}({before}{raw}{after})"));
        let param = crate::families::members::free_param(raw, &|name| self.binds(scope, name));
        let taken = crate::families::typed_spelling::Taken { callee: &callee, of: movement_parser::surface::table::MemberType::Text, argument: None, joined_by, param, row: None, value: (quoted && !nested).then_some(raw) };
        let (said, fix) = crate::families::typed_spelling::not_taken(&taken, &one, &whole);
        let at = |loc: movement_parser::ast::Loc| Span { start: loc, end: loc };
        let fix = fix.map(|(before, after, safe)| {
            let edits = serde_json::json!([{ "span": at(message.span.start), "text": before }, { "span": at(message.span.end), "text": after }]);
            if safe { serde_json::json!({ "edits": edits, "safe": true }) } else { serde_json::json!({ "edits": edits }) }
        });
        self.push(Diagnostic { fix, ..Diagnostic::error(crate::codes::BUILTIN_ARG_TYPE, said, statement.span) });
    }

    /// `checkRValue`: the right-hand side of a binding or a `return`.
    pub fn check_rvalue(&mut self, value: &RValue, scope: ScopeId, name: Option<&str>, span: Span) -> Bound {
        match value {
            RValue::Construct { construct } => {
                if let Some(call) = self.call_in_construct_position(construct, scope) {
                    return self.check_call_rvalue(&call, scope, span);
                }
                let constructed = self.check_construction(construct, scope);
                let adapter = constructed.adapter.clone();
                if let Some(name) = name {
                    self.record_node(span, scope, crate::story::What::Instance { name: name.to_string(), adapter_type: adapter.clone() });
                }
                let instance = name.map(|_| std::rc::Rc::new(self.instance_of(construct, constructed)));
                // A construction that was refused (an unknown name, the removed
                // `ai()`) has said so; it is not also an instance handed back.
                if name.is_none() && adapter.is_some() {
                    self.report_construction_returned(construct, span);
                }
                return Bound { is_instance: name.is_some(), adapter, instance, ..Bound::default() };
            }
            RValue::Call { call } => {
                return self.check_call_rvalue(call, scope, span);
            }
            RValue::Write { write } => {
                let handled = self.check_handled_write(write, scope, name.is_some());
                if name.is_some() && !matches!(write.target, WriteTarget::Position { .. }) {
                    self.note_written_entry(write.span, handled.written.as_ref());
                }
                return Bound::on_node_plane(handled.answer);
            }
            RValue::Match { r#match } => {
                self.check_match(r#match, scope);
                let handle = self.check_match_rules(r#match, scope, false);
                let handle = handle.map(|h| crate::types::Position::MaybeEmpty(Box::new(h)));
                return Bound::on_node_plane(handle);
            }
            RValue::Link { link } => {
                self.check_link(link, scope);
                return Bound::on_node_plane(None);
            }
            RValue::Extract { extract } => self.check_extract(extract, scope, name, span),
            RValue::ExtractCall { extract_call } => self.check_extract_call(extract_call, scope),
            RValue::Block { block } => {
                let (returned, ordering) = self.check_traversal_block(block, scope, name);
                if !returned.returns {
                    self.report_block_returns_nothing(block, name);
                    return Bound::default();
                }
                return Bound { collected: Some((returned, ordering)), ..Bound::default() };
            }
            RValue::Await { r#await } => return self.check_await(r#await, scope, name),
            RValue::Combinator { combinator } => {
                self.report_combinator_form(combinator, None);
                let receipt = self.check_combinator(combinator, scope);
                return Bound { receipt: Some(receipt), ..Bound::default() };
            }
            RValue::Collection { collection } => {
                let (returned, arms_each_return) = self.check_collection_op_arms(collection, scope, None);
                return Bound { returned: Some(returned), arms_each_return, ..Bound::default() };
            }
            RValue::Members { members } => {
                self.check_members(members, scope);
            }
            RValue::InlineBlock { inline_block } => {
                let block_scope = self.scopes.open(Some(scope));
                self.note_extent(inline_block.span, block_scope);
                self.check_statement_list(&inline_block.body, block_scope);
                self.report_inline_block_retired(inline_block);
            }
            RValue::Callback { callback } => {
                let params = self.retire_callback(callback, scope);
                return Bound { pos: Some(crate::families::listens::callback_type(params)), ..Bound::default() };
            }
            RValue::Closure { closure } => {
                let label = name.map_or_else(|| "this closure".to_string(), |n| format!("the closure '{n}'"));
                // A closure bound to a name runs where it is called, not where it is written.
                let (body, row) = match name {
                    Some(name) => self.in_holder(crate::families::flow::Holder::closure(closure.span), |this| {
                        this.check_closure_walked(closure, scope, Some(name), &label, 0)
                    }),
                    None => self.check_closure_walked(closure, scope, name, &label, 0),
                };
                let mut returns = self.closure_returns(closure, body.value, scope);
                // An unbound closure's value is caught where it is bound.
                if let Some(name) = name {
                    self.within_type_limit(name, &mut returns.plane.field, &mut returns.may_hold, Some(closure.span));
                }
                return Bound { is_closure: true, closure_row: row, closure_returns: Some(returns), ..Bound::default() };
            }
            RValue::Node { node } => {
                let pos = self.check_node_literal(node, scope);
                return Bound { pos, ..Bound::default() };
            }
            RValue::Lazy { lazy } => {
                let aliases = self.check_path_head(&lazy.head, scope);
                let walk = self.walk_head(&lazy.head, scope, false);
                let pos = match &lazy.mapping {
                    Some(mapping) => {
                        let landing = self.open_landing(scope, &aliases, lazy.head.span);
                        self.type_hop_aliases(landing, &aliases, walk.as_ref());
                        self.check_node_literal(mapping, landing)
                    }
                    None => walk.and_then(|w| w.landed),
                };
                return Bound::on_node_plane(pos);
            }
            RValue::Expr { expr } => {
                self.check_expr_slot_as(expr, scope, name.is_some());
            }
        }
        Bound::default()
    }

    /// `checkExprSlot`: a bare name resolves as written; any other slot is
    /// parsed, every name it reads resolves, and it is typed, what the typing
    /// reports surfacing here.
    pub fn check_expr_slot(&mut self, slot: &ExprSlot, scope: ScopeId) {
        self.check_expr_slot_with(slot, scope, SlotOptions::default());
    }

    /// `checkExprSlot` with `holdsValue`: the slot's value is kept as it is
    /// written (a tuple stays one), so it is typed exactly and not read.
    pub fn check_expr_slot_as(&mut self, slot: &ExprSlot, scope: ScopeId, holds_value: bool) -> SlotTyped {
        self.check_expr_slot_with(slot, scope, SlotOptions { holds_value, ..SlotOptions::default() })
    }

    /// `checkExprSlot`: a bare name resolves as written; any other slot has
    /// its nested calls hoisted out, is parsed, every name it reads resolves,
    /// and it is typed, what the typing reports surfacing here.
    pub fn check_expr_slot_with(&mut self, slot: &ExprSlot, scope: ScopeId, options: SlotOptions) -> SlotTyped {
        let SlotOptions { holds_value, fields, held_takes, inspect_held, offered } = options;
        let trimmed = slot.raw.trim();
        if is_bare_ident(trimmed) {
            if is_literal_word(trimmed) {
                let ty = if trimmed.eq_ignore_ascii_case("null") { Ty::Absent } else { Ty::Boolean };
                return SlotTyped { expr: None, ty: Some(ty), may_hold: None, held: None };
            }
            self.resolve_name_with_fields(trimmed, slot.span, scope, fields);
            self.type_function_values([trimmed], slot.span, scope);
            let bound = {
                let env = self.typing_env(scope);
                Typing::new(&env, slot.span).bare_name_type(trimmed)
            };
            let may_hold = self.typing_env(scope).resolve_may_hold(trimmed);
            // A name on the record plane with no value type (an instance) is
            // still the engine object it names.
            let held = held_takes.and_then(|_| {
                let named = if bound.is_none() { self.bare_slot_position_type(slot, scope).map(|p| Ty::record(Some(p))) } else { None };
                let may_hold = may_hold.clone().or(named);
                let walk = slot_held_walk(held_takes, inspect_held, bound.as_ref().or(may_hold.as_ref()))?;
                crate::types::field::handle_within(bound.as_ref(), &walk).or_else(|| crate::types::field::handle_within(may_hold.as_ref(), &walk))
            });
            let ty = if holds_value { bound } else { self.read_held_value(bound, slot.span) };
            return SlotTyped { expr: None, ty, may_hold, held };
        }
        if let Some(hoisted) = self.hoist_nested_calls(slot, scope) {
            return self.check_expr_slot_with(&hoisted, scope, options);
        }
        let parsed = match self.scoped_expression(slot, scope) {
            Ok(parsed) => parsed,
            Err(error) => {
                // The lowering's refusal of `exists(…)` of a value that is
                // no walk nor read, said once where that value is a list.
                let of_exists = error.code.is_none() && error.message.contains("expects a traversal path like");
                if !(of_exists && self.refuse_exists_of_list(slot, scope)) {
                    self.report_slot_error(&error, slot);
                }
                return SlotTyped::default();
            }
        };
        let names = collect_expression_names(&parsed);
        for name in names.distinct_refs() {
            if !names.aliases.contains(name) {
                self.resolve_name_with_fields(name, slot.span, scope, fields);
            }
        }
        self.check_slot_expression(slot, scope, offered);
        self.report_block_read_back(&names, scope, slot.span);
        self.type_function_values(names.distinct_refs(), slot.span, scope);
        let (ty, may_hold, held, diagnostics, watchable, observed, hop_calls) = {
            let env = self.typing_env(scope);
            let mut typing = Typing::new(&env, slot.span);
            typing.observed = self.observing();
            typing.written = Some(self.written_text(slot).to_string());
            typing.hoisted = self.nested_call_texts.borrow().clone();
            let ty = if holds_value { typing.infer_exact(&parsed) } else { typing.infer(&parsed) };
            let may_hold = typing.may_hold_type(&parsed);
            let held = slot_held_walk(held_takes, inspect_held, ty.as_ref().or(may_hold.as_ref()))
                .and_then(|walk| typing.handle_held_by(&parsed, &walk).or_else(|| crate::types::field::handle_within(ty.as_ref(), &walk)));
            // A plugin call nested in this slot is refused (`MOV_CALL_NESTED`, `check_slot_expression`), but for one a walk's WHERE or ORDER BY makes; bound first, it is judged as a call.
            let hop_calls = typing.take_hop_calls();
            (ty, may_hold, held, typing.diagnostics, typing.watchable_reads, typing.observed, hop_calls)
        };
        self.judge_plugin_calls(hop_calls, scope, slot.span);
        self.record_observed(slot.span, scope, observed);
        self.effects.note_watchable_reads(&watchable);
        let mut diagnostics = diagnostics;
        self.absent_read_fixes_checked(slot, scope, holds_value, &mut diagnostics);
        crate::families::value_itself::place_fixes(slot, &mut diagnostics);
        crate::families::list_for_one::drop_rootless_followers(&mut diagnostics, &self.diagnostics, slot);
        crate::families::list_for_one::place_fixes(slot, &mut diagnostics);
        crate::families::values::place_never_absent(slot, &mut diagnostics);
        crate::families::values::place_ai_removed(slot, &mut diagnostics);
        self.push_typed(diagnostics);
        SlotTyped { expr: Some(parsed), ty, may_hold, held }
    }

    /// `walks::absent_read_fixes_checked`, a text typed in `slot`'s place
    /// as the slot itself was.
    fn absent_read_fixes_checked(&self, slot: &ExprSlot, scope: ScopeId, holds_value: bool, diagnostics: &mut [Diagnostic]) {
        if !diagnostics.iter().any(|d| d.read_through.is_some()) {
            return;
        }
        let env = self.typing_env(scope);
        let hoisted = self.nested_call_texts.borrow().clone();
        let retype = |raw: &str| -> (Option<Ty>, Vec<Diagnostic>) {
            let Ok(parsed) = crate::slots::expression_of_text(raw) else { return (None, Vec::new()) };
            let mut typing = Typing::new(&env, slot.span);
            typing.written = Some(raw.to_string());
            typing.hoisted = hoisted.clone();
            let ty = if holds_value { typing.infer_exact(&parsed) } else { typing.infer(&parsed) };
            (ty, typing.diagnostics)
        };
        crate::families::walks::absent_read_fixes_checked(slot, diagnostics, &retype);
    }

    /// `readHeldValue`: a bare name's value read — a tuple as the list it
    /// widens to, refused where it holds records and values both.
    fn read_held_value(&mut self, ty: Option<Ty>, span: Span) -> Option<Ty> {
        if let Some(mixed) = mixed_tuple_message(ty.as_ref()) {
            self.report(crate::codes::LIST_MIXED, mixed, span);
        }
        crate::types::field::widen_tuples_joining(ty)
    }

    /// `checkIf`: each arm's condition is checked in the arm's own scope and
    /// narrows it, conjunct by conjunct; an arm that always leaves proves its
    /// condition false below the `if` (while every arm before it leaves too);
    /// the `else` sees every arm's condition false; and when the `else` and
    /// every arm but one leave, that arm's condition holds below.
    /// A failed bare `IS` test rules its variant out of the arms below it,
    /// and out of the statements after the `if` when its arm, and every arm
    /// before it, always leaves (TypeScript's narrowing past an early return).
    fn check_if(&mut self, statement: &movement_parser::ast::IfStatement, scope: ScopeId) {
        // A failed bare `IS` rules its variant out of every later arm and the `else`.
        let mut ruled_out = crate::families::walks::RuledOut::default();
        // … and out of what follows the `if`, where its arm always leaves.
        let mut ruled_out_below = crate::families::walks::RuledOut::default();
        let mut all_prior_terminate = true;
        let mut arm_terminates = Vec::new();
        let branch = self.record_node(statement.span, scope, crate::story::What::Branch { arms: Vec::new(), otherwise: None });
        for arm in &statement.arms {
            let arm_scope = self.scopes.open(Some(scope));
            self.note_extent(arm.span, arm_scope);
            if let Some(crate::story::What::Branch { arms, .. }) = branch.and_then(|at| self.recorded_node_mut(at)) {
                arms.push(crate::story::BranchArm { span: arm.span, scope: arm_scope, condition_span: arm.condition.span });
            }
            self.declare_eliminated(&ruled_out, scope, arm_scope);
            self.check_condition_slot(&arm.condition, arm_scope, Some(arm_scope));
            self.check_statement_list(&arm.body, arm_scope);
            let terminating = terminates(&arm.body);
            self.record_body(arm.span, "arm", terminating);
            arm_terminates.push(terminating);
            let left = all_prior_terminate && terminating;
            if left {
                self.narrow_condition_negation(&arm.condition, scope, scope);
            }
            all_prior_terminate = left;
            if let Ok(condition) = condition_of_slot(&arm.condition) {
                self.collect_is_elimination(&condition, scope, &mut ruled_out);
                if left {
                    self.collect_is_elimination(&condition, scope, &mut ruled_out_below);
                }
            }
        }
        self.declare_eliminated(&ruled_out_below, scope, scope);
        let Some(else_arm) = &statement.else_arm else { return };
        let else_scope = self.scopes.open(Some(scope));
        self.note_extent(else_arm.span, else_scope);
        if let Some(crate::story::What::Branch { otherwise, .. }) = branch.and_then(|at| self.recorded_node_mut(at)) {
            *otherwise = Some((else_arm.span, else_scope));
        }
        self.record_body(else_arm.span, "else", terminates(&else_arm.body));
        self.declare_eliminated(&ruled_out, scope, else_scope);
        for arm in &statement.arms {
            self.narrow_condition_negation(&arm.condition, else_scope, else_scope);
        }
        self.check_statement_list(&else_arm.body, else_scope);
        let falls_through: Vec<usize> = arm_terminates.iter().enumerate().filter(|(_, leaves)| !**leaves).map(|(i, _)| i).collect();
        if falls_through.len() == 1 && terminates(&else_arm.body) {
            self.narrow_condition_holds(&statement.arms[falls_through[0]].condition, scope);
        }
    }

    /// `narrowAfterValue`: what a bound value proves present below it, its
    /// arms that only fail never arriving (`proofs_after`).
    fn narrow_after_value(&mut self, value: &RValue, scope: ScopeId) {
        let slot = match value {
            RValue::Expr { expr } => expr,
            RValue::Call { call } => match &call.expression {
                Some(expr) => expr,
                None => return,
            },
            _ => return,
        };
        let Ok(expr) = crate::slots::expression_of_slot(slot) else { return };
        let proofs = {
            let env = self.typing_env(scope);
            let mut typing = Typing::new(&env, slot.span);
            crate::types::narrowing::proofs_after(&expr, &mut |o| typing.infer(o))
        };
        self.declare_presence(&proofs, scope, scope);
    }

    /// `narrowConditionNegation`: what a condition's falsity proves present.
    /// A conjunction's falsity proves none of its conjuncts false.
    fn narrow_condition_negation(&mut self, slot: &ExprSlot, scope: ScopeId, narrow_into: ScopeId) {
        let Ok(MovementCondition::Expr { expr }) = condition_of_slot(slot) else { return };
        let proofs = {
            let env = self.typing_env(scope);
            let mut typing = Typing::new(&env, slot.span);
            negative_condition_proofs(&expr, &mut |o| typing.infer(o))
        };
        self.declare_presence(&proofs, scope, narrow_into);
    }

    /// `narrowConditionHolds`: each conjunct of the one arm that falls through.
    fn narrow_condition_holds(&mut self, slot: &ExprSlot, scope: ScopeId) {
        let Ok(condition) = condition_of_slot(slot) else { return };
        let conjuncts = match condition {
            MovementCondition::And { conjuncts } => conjuncts,
            other => vec![other],
        };
        for conjunct in conjuncts {
            match conjunct {
                MovementCondition::Expr { expr } => self.narrow_presence(&expr, scope, scope, slot.span),
                MovementCondition::IsTest { subject_raw, type_ } if crate::slots::is_bare_ident(subject_raw.trim()) => {
                    if let Ok(Some(tested)) = self.is_type_in_place(&type_, scope) {
                        self.narrow_is_true(subject_raw.trim(), &tested, scope, scope);
                    }
                }
                MovementCondition::IsTest { .. } | MovementCondition::And { .. } => {}
            }
        }
    }

    /// `narrowPresence`: what a condition's truth proves present, declared into `narrow_into`.
    pub(crate) fn narrow_presence(&mut self, expr: &movement_parser::lowering::expression::Expression, scope: ScopeId, narrow_into: ScopeId, span: Span) {
        let proofs = {
            let env = self.typing_env(scope);
            let mut typing = Typing::new(&env, span);
            condition_proofs(expr, &mut |o| typing.infer(o))
        };
        self.declare_presence(&proofs, scope, narrow_into);
    }

    /// `checkConditionSlot`: an `if` condition, whose `IS` tests name a
    /// subject and a type, and whose conjuncts narrow `narrow_into` in order.
    fn check_condition_slot(&mut self, slot: &ExprSlot, scope: ScopeId, narrow_into: Option<ScopeId>) {
        if let Some(hoisted) = self.hoist_nested_calls(slot, scope) {
            return self.check_condition_slot(&hoisted, scope, narrow_into);
        }
        let condition = match condition_of_slot(slot) {
            Ok(condition) => condition,
            Err(error) => return self.report_slot_error(&error, slot),
        };
        self.check_slot_expression(slot, scope, &[]);
        self.check_condition(&condition, slot, scope, narrow_into);
    }

    fn check_condition(&mut self, condition: &MovementCondition, slot: &ExprSlot, scope: ScopeId, narrow_into: Option<ScopeId>) {
        match condition {
            MovementCondition::And { conjuncts } => conjuncts.iter().for_each(|c| self.check_condition(c, slot, scope, narrow_into)),
            MovementCondition::IsTest { subject_raw, type_ } => {
                let subject = subject_raw.trim();
                if is_bare_ident(subject) {
                    self.resolve_name(subject, slot.span, scope);
                } else {
                    self.check_expr_slot(&ExprSlot::plain(subject_raw.clone(), slot.span), scope);
                }
                self.resolve_name(&type_.graph, slot.span, scope);
                // Refused where it is written, the alias names no type to test.
                if self.names_refused_alias(&type_.graph, scope) {
                    return;
                }
                match self.is_type_written_in_place(type_, scope) {
                    Ok(tested) => self.check_is_test(subject_raw, &tested, slot.span, scope, narrow_into),
                    Err(refusal) => self.report(crate::codes::UNKNOWN_TYPE_NAME, refusal, slot.span),
                }
            }
            MovementCondition::Expr { expr } => {
                let names = collect_expression_names(expr);
                for name in names.distinct_refs() {
                    if !names.aliases.contains(name) {
                        self.resolve_name(name, slot.span, scope);
                    }
                }
                self.type_function_values(names.distinct_refs(), slot.span, scope);
                let (ty, diagnostics, watchable, observed, hop_calls) = {
                    let env = self.typing_env(scope);
                    let mut typing = Typing::new(&env, slot.span);
                    typing.observed = self.observing();
                    typing.written = Some(self.written_text(slot).to_string());
                    typing.hoisted = self.nested_call_texts.borrow().clone();
            typing.hoisted = self.nested_call_texts.borrow().clone();
                    let ty = typing.infer(expr);
                    // A plugin call nested in this slot is refused (`MOV_CALL_NESTED`, `check_slot_expression`), but for one a walk's WHERE or ORDER BY makes; bound first, it is judged as a call.
                    let hop_calls = typing.take_hop_calls();
                    (ty, typing.diagnostics, typing.watchable_reads, typing.observed, hop_calls)
                };
                self.judge_plugin_calls(hop_calls, scope, slot.span);
                self.record_observed(slot.span, scope, observed);
                self.effects.note_watchable_reads(&watchable);
                let mut diagnostics = diagnostics;
                self.absent_read_fixes_checked(slot, scope, false, &mut diagnostics);
                crate::families::value_itself::place_fixes(slot, &mut diagnostics);
                crate::families::list_for_one::drop_rootless_followers(&mut diagnostics, &self.diagnostics, slot);
                crate::families::list_for_one::place_fixes(slot, &mut diagnostics);
                diagnostics.extend(crate::families::values::list_condition_refusal(expr, ty.as_ref(), slot.span));
                crate::families::values::place_never_absent(slot, &mut diagnostics);
                crate::families::values::place_ai_removed(slot, &mut diagnostics);
                self.push_typed(diagnostics);
                // Gating on a structured value is always true, never a decision.
                if let Some(message) = crate::families::values::json_opaque_message(ty.as_ref(), "used as a condition") {
                    self.report(crate::codes::JSON_OPAQUE, message, slot.span);
                }
                if crate::types::field::may_be_closure(ty.as_ref()) {
                    self.report(
                        crate::codes::CLOSURE_NOT_DATA,
                        crate::types::field::closure_not_data_message("a value used as a condition is"),
                        slot.span,
                    );
                }
                if let Some(narrow_into) = narrow_into {
                    self.narrow_presence(expr, scope, narrow_into, slot.span);
                }
            }
        }
    }

    /// A function's body; a listen's block in its own frame, as only the
    /// block can be past (crate::resume_view).
    fn check_movement_body(&mut self, movement: &MovementDeclaration, body: ScopeId, what: String) -> Body {
        if movement.listen_handler {
            return self.in_listen_block(movement, |this| this.check_body(&movement.body, body, what));
        }
        self.check_body(&movement.body, body, what)
    }

    fn check_movement(&mut self, movement: &MovementDeclaration, scope: ScopeId) {
        self.check_movement_landed(movement, scope, None);
    }

    /// The parameter `name` of `movement`, declared in `body`, holds what
    /// arrived when a listen fires the function.
    fn note_holds_arrival(&mut self, movement: &MovementDeclaration, name: &str, body: ScopeId) {
        if !(movement.listen_handler || self.listens.fires(&movement.name)) {
            return;
        }
        if let Some(id) = self.scopes.scope(body).symbols.get(name).copied() {
            self.scopes.symbol_mut(id).holds_arrival = true;
        }
    }

    /// `check_movement`, for a listen's block given what lands on its path
    /// (`landed`, where the listen states no type for it): its parameter is
    /// typed by that, as a callback's is by where it is passed, and its
    /// written type is the path, whose problems the listen reports.
    pub(crate) fn check_movement_landed(&mut self, movement: &MovementDeclaration, scope: ScopeId, landed: Option<&crate::types::position::Position>) {
        if !self.scopes.has_own(scope, &movement.name) {
            self.check_function_name(&movement.name, movement.span, scope);
            self.declare_authored(scope, Symbol::new(&movement.name, SymbolKind::Movement, movement.span), movement.span);
            self.note_movement(scope, movement);
            self.note_movement_params(movement, scope);
        }
        let body = self.scopes.open(Some(scope));
        self.note_extent(movement.span, body);
        for param in &movement.params {
            let Some(type_) = &param.type_ else {
                self.report_param_needs_type(&param.name, param.span, &format!("'{}'", movement.name));
                continue;
            };
            if movement.listen_handler {
                self.declare_param(body, &param.name, param.span, false);
                self.note_holds_arrival(movement, &param.name, body);
                match landed {
                    Some(landed) => self.set_types(body, &param.name, crate::types::scope_env::SymbolTypes { pos: Some(landed.clone()), ..Default::default() }),
                    None => {
                        let of = self.movement_param_of(&movement.name, scope);
                        self.type_param(body, param, scope, &of);
                    }
                }
                self.note_parameter_entry(&param.name, param.span, body);
                continue;
            }
            let graph = self.report_written_type(type_, scope, &WalkUse::Type).graph;
            if let ParamTypeRef::Name(reference) = type_ {
                self.note_dispatchable(movement, reference, graph, scope);
            }
            self.declare_param(body, &param.name, param.span, is_closure_type(type_));
            self.note_holds_arrival(movement, &param.name, body);
            let of = self.movement_param_of(&movement.name, scope);
            self.type_param(body, param, scope, &of);
            self.note_parameter_entry(&param.name, param.span, body);
            match type_ {
                ParamTypeRef::Union(_) => self.note_closure_undescribed_event(body, &param.name, type_, scope),
                _ => self.note_undescribed_event(body, &param.name, type_, graph),
            }
        }
        // A `return` straight in the body is a step on its spine, not a lane
        // it caps: only what caps every lane ends the story's movement.
        self.record_body(movement.span, "movement", movement.body.iter().any(|s| !matches!(s, Statement::Return(_)) && leaves(s, true)));
        self.open_effect_frame();
        let what = format!("'{}'", movement.name);
        let declared = self.scopes.scope(scope).symbols.get(&movement.name).copied().filter(|id| self.scopes.symbol(*id).kind == SymbolKind::Movement);
        let mut returns = match declared {
            Some(id) => {
                let holder = crate::families::flow::Holder::Function(self.declared_id(id));
                self.in_holder(holder, |this| this.check_movement_body(movement, body, what.clone()))
            }
            None => self.check_movement_body(movement, body, what.clone()),
        };
        let row = self.close_effect_frame();
        self.within_type_limit(&movement.name, &mut returns.value.plane.field, &mut returns.value.may_hold, Some(movement.span));
        if let Some(written) = &movement.return_type {
            self.report_written_type(written, scope, &WalkUse::Type);
            self.check_declared_return(written, &what, &returns.returns, scope, movement.span);
        }
        if let Some(id) = self.scopes.scope(scope).symbols.get(&movement.name).copied()
            && self.scopes.symbol(id).kind == SymbolKind::Movement
        {
            self.record_movement_row(id, row);
            self.record_returned(id, &returns.value);
            self.report_movement_cycle(id, movement, !returns.returns.is_empty());
        }
    }

    /// A written type's own refusals, where it is written: the one sequence
    /// every place a type is written calls, so a type refused in one place
    /// is refused in every other, never read as untyped there, and a step
    /// added here cannot miss a place. `used` says whether the type is the
    /// type of a test, the one difference a place makes (`WalkUse`).
    pub(crate) fn report_written_type(&mut self, written: &ParamTypeRef, scope: ScopeId, used: &WalkUse<'_>) -> WrittenType {
        let borrowed = match written {
            ParamTypeRef::Name(reference @ movement_parser::ast::TypeRef { field: Some(field), .. }) => Some((reference, field)),
            ParamTypeRef::Value(value) => {
                self.report_value_type(value, scope);
                None
            }
            ParamTypeRef::Name(_) | ParamTypeRef::Union(_) => None,
        };
        self.report_absent_over_aliases(written, scope);
        // A borrowed type names a record's field, not a record: its record is
        // read as a borrowed type's, which says why it has no such field.
        if let Some((reference, field)) = borrowed {
            self.report_borrowed_type(reference, field, scope);
            return WrittenType::default();
        }
        let graph = match (used, written) {
            // The condition resolved the name the test is written with, an
            // alias's included, where it read it.
            (WalkUse::Test { .. }, ParamTypeRef::Name(reference)) => match self.scopes.resolve(scope, &reference.graph) {
                Resolution::Found(id) => Some(id),
                _ => None,
            },
            _ => self.check_param_type(written, scope),
        };
        let adapter = match (written, crate::families::systems::is_value_param_type(self, written, scope)) {
            (ParamTypeRef::Name(reference), false) => self.check_param_source(reference, graph),
            _ => false,
        };
        let found = self.report_param_position(written, scope, used);
        WrittenType { graph, refused: found.refused || adapter, ..found }
    }

    /// A parameter's type: a graph's name resolves; a value type names nothing.
    /// What the graph's name resolved to.
    pub(crate) fn check_param_type(&mut self, type_: &ParamTypeRef, scope: ScopeId) -> Option<crate::scope::SymbolId> {
        let reference = match type_ {
            ParamTypeRef::Name(reference) => reference,
            ParamTypeRef::Union(union) => {
                self.check_union_type(union, scope);
                return None;
            }
            ParamTypeRef::Value(_) => return None,
        };
        if reference.position.is_none() && reference.hops_raw.is_none() {
            if SCALAR_TYPE_NAMES.contains(&reference.graph.as_str()) {
                return None;
            }
            if let Resolution::Found(id) = self.scopes.resolve(scope, &reference.graph)
                && self.scopes.symbol(id).kind == SymbolKind::Type
            {
                return None;
            }
        }
        self.resolve_name(&reference.graph, reference.span, scope)
    }

    /// `<crm-[:Memo]-> | crm-[:Remark]->>`: each member a record type, its
    /// name resolved as a parameter type's is. A value type is never a
    /// member: the union is of records (a closed set of values is a `type`).
    fn check_union_type(&mut self, union: &movement_parser::ast::UnionTypeRef, scope: ScopeId) {
        for member in &union.members {
            if member.position.is_none() && member.hops_raw.is_none() {
                // An alias of a record type is that type written in place.
                if let Some(refusal) = self.declared_plane_in(&member.graph, scope).and_then(|plane| crate::binding_types::alias_member_refusal(&member.graph, &plane)) {
                    self.report(crate::codes::UNKNOWN_TYPE_NAME, refusal, member.span);
                    continue;
                }
                if SCALAR_TYPE_NAMES.contains(&member.graph.as_str()) {
                    let message = format!(
                        "'{}' is a value type, and a union type's members are records ('<crm-[:Memo]-> | crm-[:Remark]->>') — a closed set of values is declared as its own type (`type Stage = <\"A\" | \"B\">`)",
                        member.graph
                    );
                    self.report(crate::codes::UNKNOWN_TYPE_NAME, message, member.span);
                    continue;
                }
            }
            let graph = self.resolve_name(&member.graph, member.span, scope);
            self.check_param_source(member, graph);
        }
    }

    /// A closure whose caller supplies its parameters' types (a call's
    /// argument): none of them needs one written.
    pub fn check_closure(&mut self, closure: &ClosureExpression, scope: ScopeId, self_name: Option<&str>) -> Body {
        self.check_closure_as(closure, scope, self_name, "", usize::MAX)
    }

    /// `checkClosure`: `label` says what the closure is, and the caller
    /// supplies the types of its first `supplied` parameters. What its
    /// body returns, where.
    pub fn check_closure_as(&mut self, closure: &ClosureExpression, scope: ScopeId, self_name: Option<&str>, label: &str, supplied: usize) -> Body {
        self.check_closure_walked(closure, scope, self_name, label, supplied).0
    }

    /// `checkClosure`, with whether calling the closure may wait: its body
    /// is its own function, so what it does is not the writer's.
    pub fn check_closure_walked(&mut self, closure: &ClosureExpression, scope: ScopeId, self_name: Option<&str>, label: &str, supplied: usize) -> (Body, crate::families::flow::EffectRow) {
        self.check_closure_supplied(closure, scope, self_name, label, Supplied { count: supplied, types: &[], keeps: None })
    }

    /// `checkClosure` with `suppliedParams` (`Supplied`).
    pub fn check_closure_supplied(&mut self, closure: &ClosureExpression, scope: ScopeId, self_name: Option<&str>, label: &str, given: Supplied) -> (Body, crate::families::flow::EffectRow) {
        self.in_closure(closure.span, |this| this.check_closure_unframed(closure, scope, self_name, label, given))
    }

    fn check_closure_unframed(&mut self, closure: &ClosureExpression, scope: ScopeId, self_name: Option<&str>, label: &str, given: Supplied) -> (Body, crate::families::flow::EffectRow) {
        let Supplied { count: supplied, types, keeps } = given;
        let body = self.scopes.open(Some(scope));
        self.note_extent(closure.span, body);
        for (index, param) in closure.params.iter().enumerate() {
            // An optional one past what the caller hands is never handed a value.
            let left_out = param.optional && supplied > 0 && index >= supplied;
            if param.type_.is_none() && index >= supplied && !left_out {
                self.report_param_needs_type(&param.name, param.span, label);
            }
            if let Some(type_) = &param.type_ {
                self.report_written_type(type_, scope, &WalkUse::Type);
            }
            let is_closure = param.type_.as_ref().is_some_and(is_closure_type);
            self.declare_param(body, &param.name, param.span, is_closure);
            if let Some(type_) = &param.type_ {
                self.type_param(body, param, scope, &crate::binding_types::ParamOf::closure(closure, self_name));
                self.note_closure_undescribed_event(body, &param.name, type_, scope);
            } else if let Some(given) = types.get(index).cloned().or_else(|| left_out.then(|| never_handed(param))) {
                let types = crate::types::scope_env::SymbolTypes { pos: given.pos.as_deref().cloned(), field: given.field.clone(), ..Default::default() };
                self.set_types(body, &param.name, types);
            }
            self.note_parameter_entry(&param.name, param.span, body);
        }
        let own = self_name.and_then(|name| self.declare_closure_self(name, closure, body));
        self.open_effect_frame();
        let returns = self.check_body_keeping(&closure.body, body, label.to_string(), keeps);
        let row = self.close_effect_frame();
        // Reported once, where it is written: a type-only walk sees the same body.
        if let Some(written) = &closure.return_type {
            self.report_written_type(written, scope, &WalkUse::Type);
            self.check_declared_return(written, label, &returns.returns, scope, closure.span);
        }
        if let Some(own) = own {
            self.close_closure_self(own, returns.returns.is_empty());
        }
        (returns, row)
    }

    fn check_target(&mut self, target: &WriteTarget, scope: ScopeId) {
        match target {
            WriteTarget::Linked { path, .. } => {
                self.check_path_head(path, scope);
            }
            WriteTarget::Tuple { paths, .. } => {
                for path in paths {
                    self.check_path_head(path, scope);
                }
            }
            WriteTarget::Position { root, span } => match root {
                PathRoot::Name { name } => {
                    self.resolve_name(name, *span, scope);
                }
                PathRoot::Expression { expr } => self.check_expr_slot(expr, scope),
            },
        }
    }

    pub(crate) fn check_write(&mut self, write: &WriteExpression, scope: ScopeId, is_bound: bool) -> crate::families::writes::WriteLanded {
        if let Some(by_member) = self.scopes_by_member(&write.target, scope) {
            let landed = self.every_member(&by_member, |checker, own| checker.check_write_once(write, own, is_bound));
            let into_run_graph = landed.iter().any(|one| one.into_run_graph);
            let handles: Option<Vec<Position>> = landed.into_iter().map(|one| one.handle).collect();
            let handle = handles.and_then(|handles| crate::types::unions::join_positions(&handles.iter().collect::<Vec<_>>()).map(|joined| joined.position));
            return crate::families::writes::WriteLanded { handle, into_run_graph };
        }
        self.check_write_once(write, scope, is_bound)
    }

    /// `scopesByMember`: a write starting at a record that may be one of
    /// several (`write who { … }`, `write who-[:edge]-> { … }`, `who` an IF
    /// or a COALESCE of People and Companies), as one scope per member with
    /// the name bound to that member: the union rule writes only what every
    /// member takes, so every write rule holds against each.
    fn scopes_by_member(&mut self, target: &WriteTarget, scope: ScopeId) -> Option<ByMember> {
        let roots: Vec<&PathRoot> = match target {
            WriteTarget::Position { root, .. } => vec![root],
            WriteTarget::Linked { path, .. } => path.root.iter().collect(),
            WriteTarget::Tuple { paths, .. } => paths.iter().filter_map(|path| path.root.as_ref()).collect(),
        };
        let (name, id, members, may_be_empty) = roots.into_iter().find_map(|root| {
            let PathRoot::Name { name } = root else { return None };
            let Resolution::Found(id) = self.scopes.resolve(scope, name) else { return None };
            let types = &self.scopes.symbol(id).types;
            let typed = types.pos.clone().or_else(|| match &types.field {
                Some(Ty::Record(Some(position))) => Some((**position).clone()),
                _ => None,
            });
            // A held tuple of records (`both = [lead, co]`) is walked as the
            // list it widens to, so a write off it is held to every member too.
            let held = || match types.field.as_ref().map(crate::types::field::strip_absent) {
                Some(Ty::Tuple { .. }) => crate::types::field::record_head_position(
                    crate::types::field::widen_tuples_joining(types.field.clone()).as_ref(),
                ),
                _ => None,
            };
            let position = typed
                .clone()
                .or_else(|| match types.may_hold.as_ref().map(crate::families::writes::record_of_may_hold) {
                    Some(crate::families::writes::RecordOf::Record(position)) => Some(position),
                    _ => None,
                })
                .or_else(held)?;
            let may_be_empty = matches!(position, Position::MaybeEmpty(_)) || (typed.is_some() && crate::types::field::is_maybe_absent(types.field.as_ref()));
            let union = match position {
                Position::MaybeEmpty(of) => *of,
                other => other,
            };
            let Position::OneOf(members) = union else { return None };
            Some((name.clone(), id, members, may_be_empty))
        })?;
        let span = self.scopes.symbol(id).span;
        let scopes = members
            .iter()
            .map(|member| {
                let own = self.scopes.open(Some(scope));
                let mut symbol = crate::scope::Symbol::new(name.clone(), crate::scope::SymbolKind::Binding, span);
                symbol.types.pos = Some(if may_be_empty { Position::MaybeEmpty(Box::new(member.clone())) } else { member.clone() });
                let symbol = self.scopes.add_symbol(symbol);
                self.scopes.declare(own, symbol);
                own
            })
            .collect();
        Some(ByMember { name: crate::families::names::spell_name(&name), members, scopes })
    }

    /// `everyMember`: a check run once per member of a union. What every
    /// member refuses alike is said once; what only some refuse is said of
    /// each, with the union named, so the author sees which record would not
    /// take it.
    fn every_member<T>(&mut self, by_member: &ByMember, mut check: impl FnMut(&mut Self, ScopeId) -> T) -> Vec<T> {
        let key = |d: &crate::Diagnostic| (d.code.clone(), d.message.clone(), format!("{:?}", d.span));
        let mut answers = Vec::new();
        let mut each: Vec<Vec<crate::Diagnostic>> = Vec::new();
        for own in &by_member.scopes {
            let before = self.diagnostics.len();
            answers.push(check(self, *own));
            each.push(self.diagnostics.split_off(before));
        }
        let union = crate::types::position::describe_position(&Position::OneOf(by_member.members.clone()));
        let mut said = std::collections::HashSet::new();
        for diagnostics in &each {
            for d in diagnostics {
                if !said.insert(key(d)) {
                    continue;
                }
                let everywhere = each.iter().all(|others| others.iter().any(|other| key(other) == key(d)));
                let mut d = d.clone();
                if !everywhere {
                    let offering = |member: &Position| {
                        by_member.members.iter().zip(&each).any(|(m, said)| std::ptr::eq(m, member) && !said.iter().any(|other| key(other) == key(&d)))
                    };
                    let said = d.message.strip_suffix('.').unwrap_or(&d.message).to_string();
                    let subject = crate::types::union_walk::Subject { name: by_member.name.clone(), step: format!("write {} {{ … }}", by_member.name) };
                    d.message = match crate::types::union_walk::member_only(&by_member.members, offering, Some(&subject)) {
                        Some(crate::types::union_walk::MemberOnly { since, narrowing }) => {
                            d.code = crate::codes::UNION_MEMBER_ONLY.to_string();
                            format!("{said} ({since}, and a write to it is held to every one of them. {narrowing})")
                        }
                        None => format!("{said} (this may be {union}, and a write to it is held to every one of them)"),
                    };
                }
                self.diagnostics.push(d);
            }
        }
        answers
    }

    fn check_write_once(&mut self, write: &WriteExpression, scope: ScopeId, is_bound: bool) -> crate::families::writes::WriteLanded {
        self.check_target(&write.target, scope);
        // A `bind` is refused whole (MOV_WRITE_BIND_RETIRED, the writes family's).
        // Each field's value is checked where the rules reach its line
        // (`check_write_rules`), as `checkWrite` does.
        for spread in write.spreads.iter().flatten() {
            let root = spread.path.as_ref().map_or(spread.source.as_str(), |p| p.root.as_str());
            self.resolve_name(root, spread.span, scope);
        }
        self.check_write_rules(write, scope, is_bound)
    }

    fn check_match(&mut self, matched: &MatchExpression, scope: ScopeId) {
        self.check_target(&matched.target, scope);
        for field in &matched.fields {
            self.check_expr_slot(&field.value, scope);
        }
    }

    fn check_link(&mut self, link: &movement_parser::ast::LinkExpression, scope: ScopeId) {
        if self.recording() {
            let to = match &link.to {
                LinkTarget::Handle { name } => crate::story::LinkTo::Handle(name.clone()),
                LinkTarget::Match { r#match, .. } => crate::story::LinkTo::Match(r#match.span),
            };
            let touches = self.instance_named(&link.from, scope);
            self.record_node(link.span, scope, crate::story::What::Link { from: link.from.clone(), edge: link.edge.clone(), to, touches });
        }
        self.resolve_name(&link.from, link.span, scope);
        let to = match &link.to {
            LinkTarget::Handle { name } => Some(name.as_str()),
            LinkTarget::Match { .. } => None,
        };
        self.report_absent_edge_end("link", &link.from, &link.edge, to, link.span, scope);
        match &link.to {
            LinkTarget::Handle { name } => {
                self.resolve_name(name, link.span, scope);
            }
            LinkTarget::Match { r#match, .. } => self.check_match(r#match, scope),
        }
        self.check_link_rules(link, scope);
    }

    fn check_extract(&mut self, extract: &ExtractExpression, scope: ScopeId, binding: Option<&str>, statement: Span) {
        self.record_node(extract.span, scope, crate::story::What::Extract { binding: None, node: None });
        self.report_extract_keyword_retired(extract, scope, binding, statement);
        self.check_ai_tier(extract.tier.as_deref(), extract.span);
        for input in &extract.from {
            self.check_extract_input(input, scope);
        }
        self.check_extract_stages(&extract.stages, scope, &Default::default(), None);
        self.resolve_extract_annotations(&extract.stages, scope);
    }

    /// `landingScope`: the scope a walk's tail is read in, holding its hop aliases.
    pub(crate) fn open_landing(&mut self, scope: ScopeId, aliases: &[String], span: Span) -> ScopeId {
        let landing = self.scopes.open(Some(scope));
        for alias in aliases {
            self.declare_authored(landing, Symbol::new(alias, SymbolKind::Alias, span), span);
        }
        landing
    }

    /// `checkPathHead`, the name half: its root and every name its hops read.
    pub fn check_path_head(&mut self, head: &PathHead, scope: ScopeId) -> Vec<String> {
        self.check_path_head_judged(head, crate::families::calls::JudgedHops::None, scope)
    }

    /// `check_path_head` of a listen's or a wait's head, whose `judged` hops'
    /// WHEREs the host judges on each arrival: a pure call there needs no
    /// binding first.
    pub fn check_path_head_judged(&mut self, head: &PathHead, judged: crate::families::calls::JudgedHops, scope: ScopeId) -> Vec<String> {
        let aliases = extract_hop_aliases(&head.hops_raw);
        if head.root.is_none() {
            self.report(crate::codes::WALK_ROOTLESS, crate::families::walks::rootless_head_message(&head.hops_raw), head.span);
        }
        if let Some(PathRoot::Name { name }) = &head.root {
            self.report_walk_off_json(name, &head.hops_raw, head.span, scope);
        }
        let root_name = match &head.root {
            Some(PathRoot::Name { name }) => Some(name.clone()),
            _ => None,
        };
        let root_symbol = match &root_name {
            Some(name) => self.resolve_name(name, head.span, scope),
            None => None,
        };
        if let Some(PathRoot::Expression { expr }) = &head.root {
            self.check_expr_slot(expr, scope);
        }
        // Walking a held tuple reads it as the list of records it widens to.
        if let Some(id) = root_symbol
            && self.scopes.symbol(id).types.pos.is_none()
        {
            let held = self.scopes.symbol(id).types.field.clone();
            self.read_held_value(held, head.span);
        }
        let root = match &head.root {
            None => String::new(),
            Some(PathRoot::Name { name }) => spell_name(name),
            Some(PathRoot::Expression { .. }) => EXPRESSION_ROOT_PROBE.to_string(),
        };
        let probe = format!("{root}{}.`__movement_head_probe__`", head.hops_raw);
        let parsed = expression_of_text(&probe);
        if self.recording() {
            let from = self.head_root_type(head, scope).as_ref().and_then(crate::story::traversal_from);
            let steps = match &parsed {
                Ok(movement_parser::lowering::expression::Expression::Traverse { steps, .. }) => steps.clone(),
                _ => Vec::new(),
            };
            let walked = crate::story::Walked { root: root_name.clone(), from, steps, landings: Vec::new(), reads: Vec::new() };
            self.record_node(head.span, scope, crate::story::What::Traversal(walked));
        }
        let walks_off_root = matches!(&parsed, Ok(movement_parser::lowering::expression::Expression::Traverse { steps, .. }) if !steps.is_empty());
        if let Err(error) = &parsed {
            self.report_head_parse_error(error, head.span);
        }
        if let Ok(parsed) = parsed {
            let names = collect_expression_names(&parsed);
            for name in names.distinct_refs() {
                let local = aliases.iter().any(|a| a == name)
                    || names.aliases.contains(name)
                    || root_name.as_deref() == Some(name)
                    || name == EXPRESSION_ROOT_PROBE;
                if !local {
                    self.resolve_name(name, head.span, scope);
                }
            }
            self.report_block_read_back(&names, scope, head.span);
            self.check_head_expression(&probe, head, judged, scope);
        }
        self.check_head_resources(head, &probe, root_name.as_deref(), scope);
        if let Some(name) = &root_name {
            self.check_path_root_constructed(name, root_symbol, &head.hops_raw, head.span);
        }
        if let (Some(name), Some(id), true) = (&root_name, root_symbol, walks_off_root) {
            self.report_undescribed_event_head(id, name, head.span);
        }
        self.report_head_not_a_position(head, scope);
        aliases
    }

    /// `checkTraversalBlock`: the body runs in its own scope holding the hop
    /// aliases, and what it binds is remembered as escaped once it closes.
    /// What the block's body hands back, and the order its head walks in.
    fn check_traversal_block(&mut self, block: &TraversalBlock, scope: ScopeId, assigned: Option<&str>) -> (crate::types::position::ReturnShape, crate::types::field::CollectionOrder) {
        let aliases = self.check_path_head(&block.head, scope);
        self.report_head_off_maybe_absent(&block.head, scope, crate::families::walks::HeadUse::Block);
        let walk = self.walk_head(&block.head, scope, false);
        self.note_block_entry(&block.head, walk.as_ref());
        let body = self.open_landing(scope, &aliases, block.head.span);
        self.note_extent(block.span, body);
        self.type_hop_aliases(body, &aliases, walk.as_ref());
        let what = assigned.map_or_else(|| "this block".to_string(), |name| format!("the block bound to '{name}'"));
        let returned = self.check_block_body(&block.body, body, what).value;
        let bound: Vec<String> = self
            .scopes
            .scope(body)
            .symbols
            .iter()
            .filter(|(_, id)| self.scopes.symbol(**id).kind != SymbolKind::Alias)
            .map(|(name, _)| name.clone())
            .collect();
        for name in bound {
            self.scopes.scope_mut(scope).escaped.insert(name, assigned.map(str::to_string));
        }
        let inner: Vec<(String, Option<String>)> =
            self.scopes.scope(body).escaped.iter().map(|(n, b)| (n.clone(), b.clone())).collect();
        for (name, block_name) in inner {
            self.scopes.scope_mut(scope).escaped.entry(name).or_insert(block_name);
        }
        (returned, walk.map_or(crate::types::field::CollectionOrder::Unknown, |w| w.ordering))
    }

    /// `checkAwait`: what the awaited value binds — the landing of the walk
    /// it parks on, `true` once a sleep wakes.
    fn check_await(&mut self, awaited: &AwaitExpression, scope: ScopeId, _name: Option<&str>) -> Bound {
        self.flag_suspend();
        match &awaited.source {
            AwaitSource::Traversal { head, arrivals_only, .. } => {
                self.check_awaited_head(head);
                self.report_await_on_list(head, scope);
                self.check_path_head_judged(head, crate::families::calls::JudgedHops::Last, scope);
                self.report_head_off_maybe_absent(head, scope, crate::families::walks::HeadUse::Wait);
                let walk = self.walk_head(head, scope, true);
                self.check_awaitable(head, walk.as_ref(), *arrivals_only);
                self.note_await(&awaited.source, walk.as_ref());
                self.report_captured_values(head, scope);
                let new = if *arrivals_only { format!("{} ", movement_parser::stmt::AWAIT_ARRIVALS_WORD) } else { String::new() };
                self.report_await_may_hang(awaited.span, format!("await {new}{}", crate::families::flow::spell_path_head(head)));
                self.record_awaited_walk(awaited.span, head, walk.as_ref(), scope);
                awaited_walk(walk)
            }
            AwaitSource::Combinator { combinator, .. } => {
                self.report_combinator_form(combinator, Some(awaited.span));
                let receipt = self.check_combinator(combinator, scope);
                Bound { receipt: Some(receipt), ..Bound::default() }
            }
            AwaitSource::Sleep { duration, .. } => {
                self.flag_sleep();
                let source = crate::story::AwaitedSource::Sleep { duration: duration.raw.clone() };
                self.record_node(awaited.span, scope, crate::story::What::Await { binding: None, source });
                self.check_sleep_duration(duration);
                // A woken sleep binds `true`.
                let plane = crate::types::position::PlaneType { field: Some(crate::types::Ty::Boolean), pos: None };
                Bound { returned: Some(crate::types::position::ReturnShape { returns: true, plane, may_hold: None }), ..Bound::default() }
            }
            AwaitSource::Until { condition, every, .. } => {
                let source = crate::story::AwaitedSource::Until { every: every.as_ref().map(|e| e.raw.clone()) };
                self.record_node(awaited.span, scope, crate::story::What::Await { binding: None, source });
                if let Some(every) = every {
                    self.check_until_cadence(every);
                }
                let condition_span = match condition {
                    UntilCondition::Closure { closure } => closure.span,
                    UntilCondition::Expr { expr } => expr.span,
                };
                self.check_until_watching(condition_span, |this| match condition {
                    UntilCondition::Closure { closure } => {
                        this.check_until_params(closure);
                        let impure = this.check_until_purity(&closure.body);
                        let (body, row) = this.check_closure_walked(closure, scope, None, "this 'until' condition", 0);
                        this.absorb(row);
                        if row.suspends && !impure {
                            this.refuse_unresumable_wait("this 'until' condition", closure.span);
                        }
                        until_bound(&this.closure_returns(closure, body.value, scope))
                    }
                    UntilCondition::Expr { expr } => {
                        let typed = this.check_expr_slot_with(expr, scope, SlotOptions::default());
                        if let Resolution::Found(id) = this.scopes.resolve(scope, expr.raw.trim()) {
                            let row = this.closure_row(id);
                            this.absorb(row);
                            // A named closure is the condition: what it returns is what the tick tests.
                            if let Some(Position::Closure(closure)) = &this.scopes.symbol(id).types.pos {
                                return until_bound(&closure.returns);
                            }
                        }
                        let plane = crate::types::position::PlaneType { field: typed.ty, pos: None };
                        until_bound(&crate::types::position::ReturnShape { returns: true, plane, may_hold: None })
                    }
                })
            }
        }
    }
}

/// An awaited walk binds its landing on the node plane, present: a wait whose
/// record is deleted never answers, so the name is never absent where it is
/// read. A walk nobody can type binds a record nobody can type.
fn awaited_walk(walk: Option<crate::families::walks::HeadWalk>) -> Bound {
    let Some(landed) = walk.and_then(|w| w.landed) else { return Bound { record: true, ..Bound::default() } };
    Bound { pos: Some(landed), ..Bound::default() }
}

/// An `until` binds what its condition returns; a condition nobody can type
/// binds on the node plane, as an untyped await does.
fn until_bound(returns: &crate::types::position::ReturnShape) -> Bound {
    if returns.plane.field.is_none() && returns.plane.pos.is_none() {
        return Bound { record: true, ..Bound::default() };
    }
    Bound { returned: Some(returns.clone()), ..Bound::default() }
}

/// `terminates` (checker/flow.ts): every path through the list leaves it —
/// an `ERROR`, a `return`, or an `if` whose every arm and `else` leave.
pub(crate) fn terminates(statements: &[Statement]) -> bool {
    terminates_with(statements, true)
}

/// `terminates` with `returns` saying whether a `return` leaves the list
/// (`Exits`): in a closure the combinator or callback runs, it is the
/// closure's value, and only an `ERROR` leaves.
pub(crate) fn terminates_with(statements: &[Statement], returns: bool) -> bool {
    statements.iter().any(|statement| leaves(statement, returns))
}

/// Whether every path through `statement` leaves the list it is in.
pub(crate) fn leaves(statement: &Statement, returns: bool) -> bool {
    match statement {
        Statement::Error(_) => true,
        Statement::Return(_) => returns,
        Statement::If(statement) => {
            statement.else_arm.as_ref().is_some_and(|e| terminates_with(&e.body, returns)) && statement.arms.iter().all(|arm| terminates_with(&arm.body, returns))
        }
        _ => false,
    }
}

fn is_closure_type(type_: &ParamTypeRef) -> bool {
    matches!(type_, ParamTypeRef::Value(ValueType::Closure { .. }))
}
