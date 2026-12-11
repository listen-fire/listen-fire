//! A write's `else (why) { … }`: the handler a program gives a write its
//! system refused (plans/write-refusals-2026-12-10/DESIGN.md, "In the
//! language"). The engine sends a refusal to the handler only when the kind
//! is one the written record type declares, so the checker holds the handler
//! to that one type: a handler that can never run, or whose record may be one
//! of several types, is refused. `why` is one of several records, one per
//! declared kind, as a parameter typed by a union of declared nodes is: each
//! holds `Kind` (the one text naming it), `Message`, and the fields its kind
//! declares.
//!
//! Codes: MOV_WRITE_REFUSAL_UNDECLARED, MOV_WRITE_REFUSAL_IN_CALL,
//! MOV_WRITE_REFUSAL_TYPE_UNKNOWN.

use std::rc::Rc;

use movement_parser::ast::{PathRoot, RefusalHandler, WriteExpression, WriteTarget};
use movement_parser::catalog::types::{Composite, FieldType, JsMap, RefusalSchema, Scalar, SchemaFieldType};

use crate::checker::Checker;
use crate::codes;
use crate::scope::{ScopeId, Symbol, SymbolKind};
use crate::types::declared::record_instance;
use crate::types::position::{InstanceRef, Position, display_name_of};
use crate::types::scope_env::SymbolTypes;

/// Where a write landed, as its rules found it.
pub(crate) struct WriteLanded {
    /// The record the write hands back.
    pub handle: Option<Position>,
    /// It goes into a graph the run built, which no system refuses.
    pub into_run_graph: bool,
}

/// A write's target, and whether judging it or its fields drew an error.
pub(crate) struct Judged<'w> {
    pub target: &'w WriteTarget,
    pub refused: bool,
}

/// A write with what its handler, if any, makes of it.
pub(crate) struct HandledWrite {
    /// The record the write hands back.
    pub written: Option<Position>,
    /// What the write answers: the record, or absent after a handler that
    /// finished without leaving.
    pub answer: Option<Position>,
}

impl Checker<'_> {
    /// A write statement's, or a bound write's: the write, then its handler.
    pub(crate) fn check_handled_write(&mut self, write: &WriteExpression, scope: ScopeId, is_bound: bool) -> HandledWrite {
        let Some(handler) = &write.refused else {
            let landed = self.check_write(write, scope, is_bound);
            return HandledWrite { answer: landed.handle.clone(), written: landed.handle };
        };
        let reported_before = self.diagnostics.len();
        let landed = self.check_write(write, scope, is_bound);
        // A fault in the target or its fields is said once, with or without a handler.
        let target_refused = self.diagnostics[reported_before..].iter().any(|d| d.severity.is_none()) || self.root_is_refused(&write.target, scope);
        let why = self.refusal_record(&landed, Judged { target: &write.target, refused: target_refused }, handler);
        self.check_refusal_handler(handler, why, scope);
        let answer = match &landed.handle {
            Some(handle) if !crate::checker::terminates(&handler.body) && !matches!(handle, Position::MaybeEmpty(_)) => Some(Position::MaybeEmpty(Box::new(handle.clone()))),
            other => other.clone(),
        };
        HandledWrite { written: landed.handle, answer }
    }

    /// A write passed straight into a call takes no handler: the call would
    /// have no record to pass when the handler finishes.
    pub(crate) fn refuse_handler_in_call(&mut self, write: &WriteExpression) {
        if let Some(handler) = &write.refused {
            self.report(codes::WRITE_REFUSAL_IN_CALL, "bind the write first: `d = write … else (why) { … }`, then pass `d`", handler.span);
        }
    }

    /// The type of `why`, or `None` where the handler is refused, or where
    /// the write has no type and `why` reads as a name already refused. A
    /// write nothing describes refuses its handler, whatever its target,
    /// unless the target already drew an error.
    fn refusal_record(&mut self, landed: &WriteLanded, judged: Judged, handler: &RefusalHandler) -> Option<Position> {
        let target = judged.target;
        if landed.into_run_graph {
            self.report(codes::WRITE_REFUSAL_UNDECLARED, "a graph this run built declares no refusal, so this handler can never run; remove `else (why) { … }`", handler.span);
            return None;
        }
        let Some(handle) = landed.handle.as_ref() else {
            if !judged.refused {
                self.report(
                    codes::WRITE_REFUSAL_UNDECLARED,
                    "nothing describes what this write writes, so the handler's `why` cannot be checked; write to a value whose type is known, or remove `else (why) { … }`",
                    handler.span,
                );
            }
            return None;
        };
        let mut types = Vec::new();
        written_types(handle, &mut types);
        match types.as_slice() {
            [] => {
                self.report(
                    codes::WRITE_REFUSAL_UNDECLARED,
                    "nothing describes what this write writes, so this handler can never run; remove `else (why) { … }`",
                    handler.span,
                );
                None
            }
            [(instance, type_name)] => {
                let declared = instance.schema.refusals.as_ref().and_then(|refusals| refusals.get(type_name)).filter(|kinds| !kinds.is_empty());
                let Some(kinds) = declared else {
                    let shown = display_name_of(instance, type_name);
                    self.report(codes::WRITE_REFUSAL_UNDECLARED, format!("`{shown}` declares no refusal, so this handler can never run; remove `else (why) {{ … }}`"), handler.span);
                    return None;
                };
                let kinds = kinds.clone();
                self.why_position(&kinds, handler)
            }
            several => {
                let shown: Vec<String> = several.iter().map(|(instance, type_name)| format!("`{}`", display_name_of(instance, type_name))).collect();
                let (last, rest) = shown.split_last().unwrap_or_else(|| unreachable!("several types"));
                let message = match target {
                    // A create has no record yet to narrow: its type follows from the record it is written under.
                    WriteTarget::Linked { .. } | WriteTarget::Tuple { .. } => format!(
                        "the record this write creates may be {} or {last}, because the record it is written under may be of several types; narrow that record with `is` before writing",
                        rest.join(", ")
                    ),
                    WriteTarget::Position { .. } => format!("the record may be {} or {last}; narrow it with `is` before writing", rest.join(", ")),
                };
                self.report(codes::WRITE_REFUSAL_TYPE_UNKNOWN, message, handler.span);
                None
            }
        }
    }

    /// The name the target starts at (`deal`, the `m` of `m.k`, the `a` of
    /// `a-[:E]->`) holds a value whose error was said where it was bound, or
    /// nothing binds it, which drew its own.
    fn root_is_refused(&self, target: &WriteTarget, scope: ScopeId) -> bool {
        let roots: Vec<&PathRoot> = match target {
            WriteTarget::Position { root, .. } => vec![root],
            WriteTarget::Linked { path, .. } => path.root.iter().collect(),
            WriteTarget::Tuple { paths, .. } => paths.iter().filter_map(|path| path.root.as_ref()).collect(),
        };
        roots.into_iter().any(|root| {
            let name = match root {
                PathRoot::Name { name } => name.as_str(),
                PathRoot::Expression { expr } => expr.raw.trim().split(['.', '?', '[', '-', ' ']).next().unwrap_or_default(),
            };
            match self.scopes.resolve(scope, name) {
                crate::scope::Resolution::Found(id) => self.scopes.symbol(id).types.refused,
                _ => true,
            }
        })
    }

    /// `why`: one record per declared kind, each a record type built as a
    /// declared node's is (its own symbol its identity, its records held as
    /// data), joined as a union of declared nodes is.
    fn why_position(&mut self, kinds: &[RefusalSchema], handler: &RefusalHandler) -> Option<Position> {
        let members: Vec<Position> = kinds
            .iter()
            .map(|kind| {
                let properties: JsMap<SchemaFieldType> = [
                    ("Kind".to_string(), FieldType::Composite(Composite::Enum { options: vec![kind.kind.clone()], open: None })),
                    ("Message".to_string(), FieldType::Scalar(Scalar::Text)),
                ]
                .into_iter()
                .chain(kind.fields.iter().map(|(name, ty)| (name.clone(), ty.clone())))
                .collect();
                let symbol = self.scopes.add_symbol(Symbol::new(kind.kind.clone(), SymbolKind::Shape, handler.name_span));
                self.nodes.build(symbol);
                // The record type's one position, keyed by the kind, is its root.
                Position::record(record_instance(&kind.kind, properties, symbol), kind.kind.clone())
            })
            .collect();
        crate::types::unions::join_positions(&members.iter().collect::<Vec<_>>()).map(|joined| joined.position)
    }

    /// The handler's body, in its own scope, with `why` bound as a closure's
    /// parameter is: seen only inside, and hiding no name outside.
    fn check_refusal_handler(&mut self, handler: &RefusalHandler, why: Option<Position>, scope: ScopeId) {
        let own = self.scopes.open(Some(scope));
        self.note_extent(handler.span, own);
        // Recorded as an `if` with one arm and no `else` is, so a reader of the
        // story sees the handler's steps run only when the write is refused.
        self.record_node(
            handler.span,
            scope,
            crate::story::What::Branch { arms: vec![crate::story::BranchArm { span: handler.span, scope: own, condition_span: handler.name_span }], otherwise: None },
        );
        self.declare_param(own, &handler.name, handler.name_span, false);
        let types = match why {
            Some(position) => SymbolTypes { pos: Some(position), ..SymbolTypes::default() },
            None => SymbolTypes { refused: true, ..SymbolTypes::default() },
        };
        self.set_types(own, &handler.name, types);
        self.check_statement_list(&handler.body, own);
        self.record_body(handler.span, "arm", crate::checker::terminates(&handler.body));
    }
}

/// Each record type a write's handle may be, once each.
fn written_types(handle: &Position, out: &mut Vec<(InstanceRef, String)>) {
    let mut add = |instance: &InstanceRef, type_name: &str| {
        if !out.iter().any(|(i, t)| Rc::ptr_eq(i, instance) && t == type_name) {
            out.push((instance.clone(), type_name.to_string()));
        }
    };
    match handle {
        Position::Handle(h) => add(&h.instance, &h.written_type),
        Position::Position(p) => add(&p.instance, &p.position),
        Position::Union(u) => match &u.narrows {
            Some(narrowed) => add(&u.instance, narrowed),
            None => u.variants.iter().for_each(|variant| add(&u.instance, variant)),
        },
        Position::MaybeEmpty(of) => written_types(of, out),
        Position::OneOf(members) => members.iter().for_each(|member| written_types(member, out)),
        Position::Meta { .. } | Position::Extract { .. } | Position::Closure(_) | Position::Local(_) => {}
    }
}
