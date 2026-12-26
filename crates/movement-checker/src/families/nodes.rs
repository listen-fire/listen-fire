//! The nodes family: node declarations (`node Entry { … }`, `extends`,
//! borrowed field types), node and graph literals, links onto a node this
//! run built, and a declared node as a parameter's type. Codes (PORT.md has
//! where the TypeScript raises each):
//!
//! - MOV_BORROW_MALFORMED, MOV_BORROW_UNKNOWN_FIELD, MOV_BORROW_UNKNOWN_GRAPH,
//!   MOV_BORROW_UNKNOWN_ROOT, MOV_TYPE_NAME_AMBIGUOUS, MOV_UNKNOWN_TYPE_NAME
//!   (`resolveNamedType`)
//! - MOV_EXTENDS_CYCLE, MOV_EXTENDS_NOT_A_NODE, MOV_EXTENDS_REDEFINES
//! - MOV_NODE_ENTRY_DUPLICATE, MOV_NODE_ENTRY_NODE_VALUE, MOV_NODE_ENTRY_TYPE,
//!   MOV_NODE_LANDING_MISMATCH
//! - MOV_NODE_LINK_SHAPE, MOV_NODE_EDGE_UNDECLARED,
//!   MOV_NODE_EDGE_DEFERRED
//! - MOV_NODE_ARG_SHAPE
//! - MOV_GRAPH_* (graph literals), MOV_MEMBERS_NOT_CLOSED

use std::collections::{HashMap, HashSet};

use movement_parser::ast::{BorrowedField, ShapeDeclaration, ShapeNode, Span};
use movement_parser::catalog::types::{InstanceSchema, SchemaFieldType};

use crate::checker::Checker;
use crate::codes;
use crate::families::walks::WalkUse;
use crate::scope::{Resolution, ScopeId, SymbolId, SymbolKind};
use crate::types::declared::{DeclaredSchema, declared_instance, inherit_declaration, inherit_held_from, inherit_schema, schema_maybe_absent, schema_type_of, shape_to_schema};
use crate::types::position::InstanceRef;

/// A node declaration as its uses read it: the instance its schema stands
/// for (the root is the position keyed by its name), and the declaration
/// with any base folded in.
#[derive(Clone)]
pub struct Declared {
    pub instance: InstanceRef,
    pub declaration: ShapeDeclaration,
}

/// What the nodes family remembers across the file.
#[derive(Default)]
pub struct NodeState {
    /// Each node declaration's symbol, by what it declares (`ScopeSymbol.schema`
    /// and `.declaration`). An imported one carries the library's.
    declared: HashMap<SymbolId, Declared>,
    /// The declarations this file wrote, with the scope each was declared in
    /// (`localShapes`).
    local: HashMap<SymbolId, (ShapeDeclaration, ScopeId)>,
    /// Declarations settled at their statement, by the file and the place in
    /// it where they are written (a place is a fact inside one file).
    settled: Vec<(Option<String>, Span)>,
    /// Record types the checker built for this file from what a catalog
    /// describes (a refused write's kinds), whose records the run holds as
    /// data, as it holds a local declaration's.
    built: HashSet<SymbolId>,
}

impl NodeState {
    /// An imported symbol stands for the library's declaration.
    pub fn adopt(&mut self, local: SymbolId, library: SymbolId) {
        if let Some(declared) = self.declared.get(&library).cloned() {
            self.declared.insert(local, declared);
        }
    }

    pub fn declared(&self, symbol: SymbolId) -> Option<&Declared> {
        self.declared.get(&symbol)
    }

    /// Where a walk rooted at a node declaration starts, as at an instance
    /// (`positionTypeOf` of a graph symbol): its own meta position, whose one
    /// collection is the declaration itself.
    pub fn walk_root(&self, symbol: SymbolId) -> Option<crate::types::Position> {
        self.declared(symbol).map(|d| crate::types::Position::Meta { instance: d.instance.clone() })
    }

    /// `declaredShapeTokens`: a declaration this file wrote (not an imported
    /// one), or a record type the checker built for it.
    pub fn is_local(&self, symbol: SymbolId) -> bool {
        self.local.contains_key(&symbol) || self.built.contains(&symbol)
    }

    /// Every declaration this file wrote, for a check that outlives a borrow.
    pub fn local_symbols(&self) -> HashSet<SymbolId> {
        self.local.keys().chain(&self.built).copied().collect()
    }

    /// A record type the checker built for this file, by its symbol.
    pub fn build(&mut self, symbol: SymbolId) {
        self.built.insert(symbol);
    }
}

/// What reading a node's field types finds: each field's resolved type by
/// where the field is written (none: the check types it as nothing), which
/// the run reads as it is, and each field whose type names nothing.
#[derive(Default)]
struct FieldReadings {
    typed: Vec<(Span, Option<SchemaFieldType>, crate::answer::HeldRecords)>,
    refusals: Vec<(TypeNameRefusal, Span, String)>,
}

/// Why an annotation names no type: a report, or a name that did not resolve.
pub enum TypeNameRefusal {
    Report(&'static str, String),
    Resolution(Resolution),
}

/// The type an annotation names: as a schema writes it, and as a value has
/// it, a record field typed as the record's type where the borrowed type
/// was declared, as a walked record's is.
pub struct NamedType {
    pub schema: SchemaFieldType,
    ty: Ty,
    /// The instance the records `schema` names are read in, where it names
    /// any: a node's field typed by it holds them as read there (`HeldFrom`).
    pub held_in: Option<InstanceRef>,
}

impl NamedType {
    /// A primitive or a declared set of choices, which names no record.
    fn plain(schema: SchemaFieldType) -> NamedType {
        NamedType { ty: Ty::from_schema(&schema), schema, held_in: None }
    }

    pub fn ty(&self) -> Ty {
        self.ty.clone()
    }
}

/// The one instance every record `ty` holds is read in, when it holds any
/// and they agree.
fn held_in(ty: &Ty) -> Option<InstanceRef> {
    fn each(ty: &Ty, found: &mut Vec<InstanceRef>) {
        match ty {
            Ty::HeldRecord(held) => found.extend(crate::types::position::instance_of_ref(Some(&held.position)).cloned()),
            Ty::MaybeAbsent(of) | Ty::List { of, .. } | Ty::Branded { of, .. } => each(of, found),
            Ty::Union(members) => members.iter().for_each(|m| each(m, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    each(ty, &mut found);
    let first = found.first()?;
    found.iter().all(|other| crate::types::position::same_instance(first, other)).then(|| first.clone())
}

/// An annotation that is a path (`graph.root.field`) borrows the type of a
/// field of another graph, which a system's catalog may define; a bare name
/// is a primitive or a type the program declares.
pub fn is_borrowed_type(written: &str) -> bool {
    written.contains('.')
}

/// A field's type borrowed in the program's text, through one plain hop or
/// none (`Ops.Name`): where it starts, the name the hop gives its type, and
/// the field.
#[derive(Clone, Copy)]
struct BorrowedInText<'a> {
    graph: &'a str,
    root: Option<&'a str>,
    field: &'a str,
}

/// Where a borrowed type starts: a connection, a node the program declares
/// (a record type in its own right, whose nested nodes are its edges), or a
/// `type` that names a record type.
enum BorrowStart {
    Connection(InstanceRef),
    Declared(SymbolId),
    Alias(Position),
}

/// What a borrow is written with, for where it starts to be judged: its
/// first hop's name, if it hops, and the field.
#[derive(Clone, Copy)]
struct BorrowHead<'a> {
    graph: &'a str,
    first_hop: Option<&'a str>,
    field: &'a str,
    /// The borrowed type as a message shows it.
    written: &'a str,
}

/// The record type a borrowed type's field is read off: its address alone,
/// written where the borrowed type's address is.
pub(crate) fn borrowed_record(reference: &TypeRef, field: &BorrowedField) -> TypeRef {
    TypeRef { field: None, nullable: None, span: field.record, ..reference.clone() }
}

/// A borrowed type's address as written, for a message.
fn written_walk(reference: &TypeRef) -> String {
    format!("{}{}", reference.graph, reference.hops_raw.as_deref().unwrap_or_default())
}

/// A borrowed type's field, read off the one record type its address names
/// by one rule however the address is written (`borrowed_field_in`): the
/// write shape's field wins where both have it, so a type only written to
/// lends its write shape's alone. An address that lands on several types is
/// refused, as one that lands on none is.
fn borrowed_field_of(landed: &Position, address: &str, field: &str) -> Result<NamedType, TypeNameRefusal> {
    let record = match landed {
        Position::Position(record) => record,
        Position::MaybeEmpty(of) => return borrowed_field_of(of, address, field),
        Position::Union(_) | Position::OneOf(_) => {
            return Err(TypeNameRefusal::Report(
                codes::BORROW_UNKNOWN_ROOT,
                format!("'{address}' names several types ({}) — a borrowed type reads a field of one record type: borrow from one of them, naming it", record_types_of(landed).join(", ")),
            ));
        }
        Position::Meta { .. } | Position::Handle(_) | Position::Extract { .. } | Position::Closure(_) | Position::Local(_) => {
            return Err(TypeNameRefusal::Report(
                codes::BORROW_UNKNOWN_ROOT,
                format!("'{address}' lands on {} — a borrowed type reads a field of one record type", crate::types::position::describe_position(landed)),
            ));
        }
    };
    let schema = &record.instance.schema;
    let key = record.position.as_str();
    let holder = schema.positions.get(key);
    let read = holder.into_iter().flat_map(|position| position.properties.iter());
    let written = crate::types::position::borrowed_write_shape(schema, key).map(|shape| &shape.fields);
    let Some(declared) = crate::types::position::borrowed_field_in(schema, key, field) else {
        let mut has: Vec<String> = read.map(|(name, _)| name.clone()).collect();
        for name in written.into_iter().flat_map(|fields| fields.keys()) {
            if !has.contains(name) {
                has.push(name.clone());
            }
        }
        return Err(unknown_borrowed_field(address, field, &has));
    };
    let read_only = written.is_none_or(|fields| !fields.contains_key(field));
    let as_read = read_only.then(|| crate::types::position::lookup_property_type(Some(landed), field)).flatten();
    let ty = as_read.unwrap_or_else(|| crate::types::position::field_in(&record.instance, crate::types::position::FieldOf { key: Some(key), holder, name: field, declared }));
    Ok(NamedType { schema: declared.clone(), held_in: held_in(&ty), ty })
}

/// The shown name of each record type a landing holds, for a message.
fn record_types_of(landed: &Position) -> Vec<String> {
    match landed {
        Position::Position(record) => vec![crate::types::position::shown_name(&record.instance.schema, &record.position).to_string()],
        Position::Union(union) => union.variants.iter().map(|key| crate::types::position::shown_name(&union.instance.schema, key).to_string()).collect(),
        Position::OneOf(members) => members.iter().flat_map(record_types_of).collect(),
        Position::MaybeEmpty(of) => record_types_of(of),
        Position::Meta { .. } | Position::Handle(_) | Position::Extract { .. } | Position::Closure(_) | Position::Local(_) => {
            vec![crate::types::position::describe_position(landed)]
        }
    }
}

/// A borrowed type's field that its record lacks.
fn unknown_borrowed_field(address: &str, field: &str, has: &[String]) -> TypeNameRefusal {
    let listed = if has.is_empty() { String::new() } else { format!(" — it has: {}", has.join(", ")) };
    TypeNameRefusal::Report(codes::BORROW_UNKNOWN_FIELD, format!("'{address}' has no field '{field}'{listed}"))
}

pub const PRIMITIVE_TYPE_NAMES: &[&str] = &["text", "number", "boolean", "date", "datetime", "file", "json"];

impl Checker<'_> {
    /// The node declaration `symbol` is, when it is one.
    pub fn declared_node(&self, symbol: SymbolId) -> Option<&Declared> {
        (self.scopes.symbol(symbol).kind == SymbolKind::Shape).then(|| self.nodes.declared(symbol)).flatten()
    }

    /// `declaredTypeIn`, as a schema spells it.
    fn declared_schema_type_in(&self, name: &str, scope: ScopeId) -> Option<SchemaFieldType> {
        self.declared_type_in(name, scope).as_ref().and_then(schema_type_of)
    }

    fn schema_of_shape(&self, shape: &ShapeDeclaration, scope: ScopeId) -> InstanceSchema {
        shape_to_schema(shape, &|name| self.declared_schema_type_in(name, scope))
    }

    /// The hoist half of a node declaration: its schema as written, so a use
    /// checked before its statement already reads it. `fresh` when this
    /// statement bound the name (not a duplicate).
    pub fn declare_shape(&mut self, scope: ScopeId, shape: &ShapeDeclaration, fresh: bool) {
        let Some(id) = self.scopes.scope(scope).symbols.get(&shape.name).copied() else { return };
        if self.scopes.symbol(id).kind != SymbolKind::Shape {
            return;
        }
        let schema = self.schema_of_shape(shape, scope);
        self.nodes.declared.insert(id, Declared { instance: declared_instance(&shape.name, schema.into(), id), declaration: shape.clone() });
        if fresh {
            self.nodes.local.insert(id, (shape.clone(), scope));
        }
    }

    /// The node declaration `shape` extends, when its base names one in
    /// scope — with its statement when this file declared it (`extendsTarget`).
    fn extends_target(&self, shape: &ShapeDeclaration, scope: ScopeId) -> Option<(SymbolId, Option<(ShapeDeclaration, ScopeId)>)> {
        let base = shape.extends.as_ref()?;
        let Resolution::Found(id) = self.scopes.resolve(scope, &base.name) else { return None };
        if self.scopes.symbol(id).kind != SymbolKind::Shape {
            return None;
        }
        Some((id, self.nodes.local.get(&id).cloned()))
    }

    /// `extendsCycle`: the names around an `extends` cycle `shape` sits on.
    fn extends_cycle(&self, shape: &ShapeDeclaration, scope: ScopeId) -> Option<Vec<String>> {
        let mut path = vec![shape.name.clone()];
        let mut seen = vec![shape.span];
        let mut current = (shape.clone(), scope);
        loop {
            let (_, local) = self.extends_target(&current.0, current.1)?;
            let next = local?;
            path.push(next.0.name.clone());
            if next.0.span == shape.span && next.0.name == shape.name {
                return Some(path);
            }
            if seen.contains(&next.0.span) {
                return None;
            }
            seen.push(next.0.span);
            current = next;
        }
    }

    /// `hoistDeclarations`' last pass: each `extends` folded in as early as it
    /// can be known (`inheritAtHoist`), reporting nothing.
    pub fn inherit_at_hoist(&mut self, shape: &ShapeDeclaration, scope: ScopeId, visited: &mut Vec<Span>) {
        if shape.extends.is_none() || visited.contains(&shape.span) {
            return;
        }
        visited.push(shape.span);
        if self.extends_cycle(shape, scope).is_some() {
            return;
        }
        let Some((base, local)) = self.extends_target(shape, scope) else { return };
        let Some((base_shape, base_scope)) = local else { return };
        self.inherit_at_hoist(&base_shape, base_scope, visited);
        let Some(id) = self.scopes.scope(scope).symbols.get(&shape.name).copied() else { return };
        if self.nodes.local.get(&id).is_none_or(|(s, _)| s.span != shape.span) {
            return;
        }
        let own = self.schema_of_shape(shape, scope);
        self.adopt_inheritance(id, shape, base, own.into());
    }

    /// X takes the whole tree: its own schema with the base's folded in.
    fn adopt_inheritance(&mut self, symbol: SymbolId, shape: &ShapeDeclaration, base: SymbolId, own: DeclaredSchema) {
        let Some(base) = self.nodes.declared.get(&base).cloned() else { return };
        let schema = inherit_schema(&own.schema, &shape.name, &base.declaration.name, &base.instance.schema);
        let held_from = inherit_held_from(&own.held_from, &shape.name, &base.declaration.name, &base.instance.held_from);
        let declaration = inherit_declaration(shape, &base.declaration);
        self.nodes.declared.insert(symbol, Declared { instance: declared_instance(&shape.name, DeclaredSchema { schema, held_from }, symbol), declaration });
    }

    /// `settleShape`: a node declaration settled once, at its own statement —
    /// its field types resolved (a borrowed one's graph is bound by now), its
    /// words checked, and an `extends` resolved and refused where it is wrong.
    pub fn settle_shape(&mut self, shape: &ShapeDeclaration, scope: ScopeId) {
        let settled_at = (self.current_file(), shape.span);
        if self.nodes.settled.contains(&settled_at) {
            return;
        }
        self.nodes.settled.push(settled_at);
        let symbol = self
            .scopes
            .scope(scope)
            .symbols
            .get(&shape.name)
            .copied()
            .filter(|id| self.scopes.symbol(*id).kind == SymbolKind::Shape && self.nodes.local.get(id).is_some_and(|(s, _)| s.span == shape.span));
        if shape.extends.is_none() {
            if let Some(id) = symbol
                && let Some(declared) = self.nodes.declared.get(&id).cloned()
            {
                let mut settled = DeclaredSchema { schema: (*declared.instance.schema).clone(), held_from: declared.instance.held_from.clone() };
                self.resolve_shape_field_types(&shape.root, &shape.name, &mut settled, scope);
                self.nodes.declared.insert(id, Declared { instance: declared_instance(&shape.name, settled, id), declaration: declared.declaration });
            }
            self.check_shape_descriptions(&shape.root, scope);
            return;
        }
        let mut own: DeclaredSchema = self.schema_of_shape(shape, scope).into();
        self.resolve_shape_field_types(&shape.root, &shape.name, &mut own, scope);
        self.check_shape_descriptions(&shape.root, scope);
        let Some(base) = self.settled_base(shape, scope) else {
            if let Some(id) = symbol {
                self.nodes.declared.insert(id, Declared { instance: declared_instance(&shape.name, own, id), declaration: shape.clone() });
            }
            return;
        };
        let Some(base_declaration) = self.nodes.declared.get(&base).map(|d| d.declaration.clone()) else {
            if let Some(id) = symbol {
                self.nodes.declared.insert(id, Declared { instance: declared_instance(&shape.name, own, id), declaration: shape.clone() });
            }
            return;
        };
        self.refuse_redefinitions(shape, &base_declaration);
        if let Some(id) = symbol {
            self.adopt_inheritance(id, shape, base, own);
        }
    }

    /// `settledBase`: the base `shape` extends, settled — or `None`, reported.
    fn settled_base(&mut self, shape: &ShapeDeclaration, scope: ScopeId) -> Option<SymbolId> {
        let base = shape.extends.as_ref()?;
        let id = match self.scopes.resolve(scope, &base.name) {
            Resolution::Found(id) => id,
            failure => {
                self.report_resolution_failure(&base.name, base.span, failure);
                return None;
            }
        };
        let kind = self.scopes.symbol(id).kind;
        if kind != SymbolKind::Shape {
            self.report(
                codes::EXTENDS_NOT_A_NODE,
                format!(
                    "'{}' is {}, not a node declaration — '{}' extends a node declared with 'node {} {{ … }}', in this file or imported",
                    base.name,
                    kind.describe(),
                    shape.name,
                    base.name
                ),
                base.span,
            );
            return None;
        }
        if let Some(cycle) = self.extends_cycle(shape, scope) {
            let message = if cycle.len() == 2 {
                format!("'{}' extends itself — a node declaration extends a different one", shape.name)
            } else {
                let through: Vec<String> = cycle[1..cycle.len() - 1].iter().map(|n| format!("'{n}'")).collect();
                format!(
                    "'{}' extends itself through {} ({}) — one of them has to stand on its own",
                    shape.name,
                    through.join(", "),
                    cycle.join(" extends ")
                )
            };
            self.report(codes::EXTENDS_CYCLE, message, base.span);
            return None;
        }
        if let Some((local, local_scope)) = self.nodes.local.get(&id).cloned() {
            self.settle_shape(&local, local_scope);
        }
        Some(id)
    }

    /// `refuseRedefinitions`: X inherits its base's members whole.
    fn refuse_redefinitions(&mut self, shape: &ShapeDeclaration, base: &ShapeDeclaration) {
        let base_name = shape.extends.as_ref().map_or(base.name.as_str(), |e| e.name.as_str()).to_string();
        for field in &shape.root.fields {
            if !base.root.fields.iter().any(|f| f.name == field.name) {
                continue;
            }
            self.report(
                codes::EXTENDS_REDEFINES,
                format!(
                    "'{}' is already a field of '{base_name}' — '{}' inherits it, with its type and its words, and cannot redefine it; a field of its own needs a name '{base_name}' does not use",
                    field.name, shape.name
                ),
                field.span,
            );
        }
        for child in &shape.root.children {
            if !base.root.children.iter().any(|c| c.name == child.name) {
                continue;
            }
            self.report(
                codes::EXTENDS_REDEFINES,
                format!(
                    "'{}' is already a nested node of '{base_name}' — '{}' inherits it whole, with its fields, its words and its order, and cannot restate it; a nested node of its own needs a name '{base_name}' does not use",
                    child.name, shape.name
                ),
                child.span,
            );
        }
    }

    /// `resolveShapeFieldTypes`: each field's annotation resolved where the
    /// declaration is written, patching the schema.
    fn resolve_shape_field_types(&mut self, node: &ShapeNode, key: &str, settled: &mut DeclaredSchema, scope: ScopeId) {
        let mut readings = FieldReadings::default();
        self.apply_shape_field_types(node, key, settled, scope, &mut readings);
        for (span, resolved, held) in readings.typed {
            self.stamp(span, crate::answer::StampKind::ResolvedType(resolved, held));
        }
        for (refusal, span, written) in readings.refusals {
            match refusal {
                TypeNameRefusal::Report(code, message) => self.report(code, message, span),
                TypeNameRefusal::Resolution(failure) => {
                    let graph = written.split('.').next().unwrap_or(&written).to_string();
                    self.report_resolution_failure(&graph, span, failure);
                }
            }
        }
    }

    /// `resolveShapeFieldTypes`' reading: each field's annotation resolved
    /// into the schema, where each record it holds is read beside it, and
    /// what each field resolved to, or why it names no type, collected in order.
    fn apply_shape_field_types(&self, node: &ShapeNode, key: &str, settled: &mut DeclaredSchema, scope: ScopeId, readings: &mut FieldReadings) {
        for field in &node.fields {
            let NamedType { schema: resolved, held_in, .. } = match self.named_type(&field.type_, scope) {
                Ok(Some(resolved)) => resolved,
                Ok(None) => {
                    readings.typed.push((field.span, None, crate::answer::HeldRecords::default()));
                    continue;
                }
                Err(refusal) => {
                    readings.refusals.push((refusal, field.span, field.type_.clone()));
                    continue;
                }
            };
            let held = held_in.as_ref().map(|origin| crate::answer::HeldRecords::of(&resolved, &origin.schema)).unwrap_or_default();
            let at = (key.to_string(), field.name.clone());
            match held_in {
                Some(origin) => settled.held_from.insert(at, origin),
                None => settled.held_from.remove(&at),
            };
            let resolved = if field.nullable == Some(true) { schema_maybe_absent(resolved) } else { resolved };
            readings.typed.push((field.span, Some(resolved.clone()), held));
            let schema = &mut settled.schema;
            if let Some(position) = schema.positions.get_mut(key) {
                position.properties.insert(field.name.clone(), resolved.clone());
                if let Some(root) = schema.writable_roots.get_mut(key) {
                    root.fields.insert(field.name.clone(), resolved.clone());
                    root.result_shape.insert(field.name.clone(), resolved);
                }
            }
        }
        for child in &node.children {
            self.apply_shape_field_types(child, &format!("{key}.{}", child.name), settled, scope, readings);
        }
    }

    /// A declaration written in place (`extract(content, node X { … })`), as
    /// its statement would settle it, for typing alone.
    pub fn settled_schema_of(&self, shape: &ShapeDeclaration, scope: ScopeId) -> DeclaredSchema {
        let mut settled = self.schema_of_shape(shape, scope).into();
        self.apply_shape_field_types(&shape.root, &shape.name, &mut settled, scope, &mut FieldReadings::default());
        settled
    }

    /// The schema a graph symbol carries: an instance's, or a node declaration's.
    pub fn graph_schema(&self, symbol: SymbolId) -> Option<std::rc::Rc<InstanceSchema>> {
        self.symbol_instance(symbol).map(|instance| instance.schema.clone())
    }

    /// The instance a graph symbol stands for: an instance, or a node declaration's.
    fn symbol_instance(&self, symbol: SymbolId) -> Option<InstanceRef> {
        let s = self.scopes.symbol(symbol);
        match s.kind {
            SymbolKind::Shape => self.nodes.declared(symbol).map(|d| d.instance.clone()),
            SymbolKind::Instance => match &s.types.pos {
                Some(crate::types::Position::Meta { instance }) => Some(instance.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    /// `resolveNamedType`: an annotation — a primitive, a refinement the
    /// program declares, or a borrowed `<instance>.<root>.<field>` path —
    /// reporting what it names that is none of them.
    pub fn resolve_named_type(&mut self, written: &str, span: Span, scope: ScopeId) -> Option<NamedType> {
        match self.named_type(written, scope) {
            Ok(found) => found,
            Err(TypeNameRefusal::Resolution(failure)) => {
                let graph = written.split('.').next().unwrap_or(written).to_string();
                self.report_resolution_failure(&graph, span, failure);
                None
            }
            Err(TypeNameRefusal::Report(code, message)) => {
                self.report(code, message, span);
                None
            }
        }
    }

    /// `resolveNamedType`'s reading, reporting nothing: `Ok(None)` for a graph
    /// in scope whose schema is not known (it stays silent).
    pub fn named_type(&self, written: &str, scope: ScopeId) -> Result<Option<NamedType>, TypeNameRefusal> {
        if !is_borrowed_type(written) {
            if let Some(primitive) = movement_parser::catalog::helpers::parse_field_type_name(Some(written)) {
                return Ok(Some(NamedType::plain(primitive)));
            }
            if let Some(declared) = self.declared_type_in(written, scope) {
                if let Some(schema) = schema_type_of(&declared) {
                    return Ok(Some(NamedType::plain(schema)));
                }
                // An alias of a record field's type is the record's type,
                // read where the alias's borrowed type was written.
                if let Some(origin) = held_in(&declared) {
                    return Ok(Some(NamedType { schema: declared.to_schema(), ty: declared, held_in: Some(origin) }));
                }
            }
            if matches!(self.scopes.resolve(scope, written), crate::scope::Resolution::Found(id) if self.scopes.symbol(id).kind == crate::scope::SymbolKind::Type) {
                return Err(TypeNameRefusal::Report(
                    codes::UNKNOWN_TYPE_NAME,
                    format!("'{written}' names a type a field cannot have here — a field's type is a primitive ({}), a set of text choices, or a field's type by path, each may be '| null'", PRIMITIVE_TYPE_NAMES.join(", ")),
                ));
            }
            let names = self.type_names_in_scope(scope);
            return Err(TypeNameRefusal::Report(
                codes::UNKNOWN_TYPE_NAME,
                format!(
                    "'{written}' is not a type — annotate with a primitive ({}), a type you declare (`type {written} = <\"A\" | \"B\">`), or another field's type by path (<crm-[:companies]->.`funding_stage`>){}",
                    PRIMITIVE_TYPE_NAMES.join(", "),
                    crate::meta::did_you_mean(written, &names)
                ),
            ));
        }
        // A node's field, an extraction field and a type argument keep a
        // borrowed type as the program's text, so it is read back here,
        // until those places keep the tree's address as a typed variable does.
        let segments: Vec<&str> = written.split('.').collect();
        let (graph, root, field) = match segments[..] {
            [graph, field] => (graph, None, field),
            [graph, root, field] => (graph, Some(root), field),
            _ => {
                return Err(TypeNameRefusal::Report(
                    codes::BORROW_MALFORMED,
                    format!(
                        "'{written}' is not a borrowable path — a borrowed type names another graph's field: an edge, then the field (e.g. <crm-[:companies]->.`funding_stage`>)"
                    ),
                ));
            }
        };
        self.borrowed_in_text(&BorrowedInText { graph, root, field }, scope)
    }

    /// Where a borrowed type starts: a constructed connection, a node the
    /// program declares, or a `type` naming a record type. `Ok(None)` for a
    /// connection whose schema is not known (it stays silent).
    fn borrow_source(&self, head: &BorrowHead<'_>, scope: ScopeId) -> Result<Option<BorrowStart>, TypeNameRefusal> {
        let BorrowHead { graph, first_hop, field, written } = *head;
        let id = match self.scopes.resolve(scope, graph) {
            Resolution::Found(id) => id,
            Resolution::Unknown => {
                return Err(TypeNameRefusal::Report(
                    codes::BORROW_UNKNOWN_GRAPH,
                    format!("Unknown name '{graph}' in the borrowed type '{written}' — a borrowed type starts at a constructed instance, a node you declare, or kg"),
                ));
            }
            failure => return Err(TypeNameRefusal::Resolution(failure)),
        };
        match self.scopes.symbol(id).kind {
            SymbolKind::Instance => Ok(self.symbol_instance(id).map(BorrowStart::Connection)),
            SymbolKind::Shape => match first_hop {
                Some(hop) if hop == graph => Err(TypeNameRefusal::Report(codes::SHAPE_HOP_RETIRED, self.own_name_hop(id, field))),
                _ => Ok(Some(BorrowStart::Declared(id))),
            },
            SymbolKind::Type => match (self.record_named(graph, scope), first_hop) {
                (Some(record), None) => Ok(Some(BorrowStart::Alias(record))),
                (Some(_), Some(_)) => Err(TypeNameRefusal::Report(
                    codes::BORROW_UNKNOWN_GRAPH,
                    format!("'{graph}' names a record type, whose fields are read off it with no hop: write '<{graph}.{field}>'"),
                )),
                (None, _) => Err(TypeNameRefusal::Report(
                    codes::BORROW_UNKNOWN_GRAPH,
                    format!("'{graph}' names a type that is no record type, so it has no field to borrow — a borrowed type starts at a record type: a connection's, a node you declare, or a `type` naming one"),
                )),
            },
            kind => Err(TypeNameRefusal::Report(
                codes::BORROW_UNKNOWN_GRAPH,
                format!(
                    "'{graph}' is {} — a type starts at a record type, not a value: borrow the field off the record type it has{}",
                    kind.describe(),
                    self.value_record_type(id).map(|record| format!(" ('<{record}.{field}>')")).unwrap_or_default()
                ),
            )),
        }
    }

    /// The record type a value's name holds, as a type is written, where it
    /// holds one record type of a connection.
    fn value_record_type(&self, symbol: SymbolId) -> Option<String> {
        let Some(Position::Position(record)) = &self.scopes.symbol(symbol).types.pos else { return None };
        if record.instance.declared.is_some() {
            return Some(record.instance.name.clone());
        }
        let shown = crate::types::position::shown_name(&record.instance.schema, &record.position);
        Some(format!("{}-[:{}]->", record.instance.name, crate::families::names::spell_name(shown)))
    }

    /// The refusal of a hop off a declared node by its own name, which is the
    /// record itself. Where a nested node has the same name the hop could
    /// mean either, and 0.18.1 read it as the node itself, so it stays
    /// refused, naming both.
    pub(crate) fn own_name_hop(&self, symbol: SymbolId, field: &str) -> String {
        let Some(declared) = self.declared_node(symbol) else { return String::new() };
        let name = &declared.declaration.name;
        let tail = if field.is_empty() { String::new() } else { format!(".{field}") };
        if declared.declaration.root.children.iter().any(|child| &child.name == name) {
            return format!(
                "'{name}-[:{name}]->' reads two ways: '{name}' itself, which 0.18.1 read it as, or its nested node '{name}' — rename the nested node, then write '<{name}{tail}>' for '{name}' itself and '<{name}-[:<new name>]->{tail}>' for the nested node"
            );
        }
        format!("'{name}' is a declared node — it IS the record it describes, so there is nothing to hop to: write '<{name}{tail}>'")
    }

    /// The record a nested node of a declared node holds, one edge off its
    /// root: a nested node is an edge of the node it is written in.
    fn nested_record(&self, symbol: SymbolId, edge: &str) -> Result<Position, TypeNameRefusal> {
        let declared = self.declared_node(symbol).map(|d| &d.instance);
        let root = declared.and_then(|instance| instance.schema.positions.get(&instance.name));
        let target = root.and_then(|root| root.edges.get(edge)).map(|edge| edge.target.clone());
        match (declared, target) {
            (Some(instance), Some(target)) => crate::types::position::position_ref_in(instance, &target).ok_or_else(|| self.no_nested_node(symbol, edge)),
            _ => Err(self.no_nested_node(symbol, edge)),
        }
    }

    fn no_nested_node(&self, symbol: SymbolId, edge: &str) -> TypeNameRefusal {
        let declaration = self.declared_node(symbol).map(|d| &d.declaration);
        let name = declaration.map_or("", |d| d.name.as_str());
        let nested: Vec<&str> = declaration.into_iter().flat_map(|d| d.root.children.iter().map(|child| child.name.as_str())).collect();
        let listed = if nested.is_empty() { " — it has no nested node".to_string() } else { format!(" — it has: {}", nested.join(", ")) };
        TypeNameRefusal::Report(codes::BORROW_UNKNOWN_ROOT, format!("'{name}' has no nested node '{edge}'{listed}"))
    }

    /// A borrow off a declared node's own record: `field` read off it, or,
    /// where it names a nested node, the refusal that says how that node's
    /// record and fields are written.
    fn declared_field(&self, symbol: SymbolId, field: &str) -> Result<NamedType, TypeNameRefusal> {
        let Some(declared) = self.declared_node(symbol) else { return Err(unknown_borrowed_field("", field, &[])) };
        let name = declared.declaration.name.clone();
        if let Some(child) = declared.declaration.root.children.iter().find(|child| child.name == field) {
            let of = child.fields.first().map_or("field", |f| f.name.as_str());
            return Err(TypeNameRefusal::Report(
                codes::BORROW_UNKNOWN_FIELD,
                format!("'{field}' is a nested node of '{name}', an edge, not a field: write '<{name}-[:{field}]->>' for its record type, '<{name}-[:{field}]->.{of}>' for a field's type"),
            ));
        }
        let root = self.declared_root(symbol).ok_or_else(|| unknown_borrowed_field(&name, field, &[]))?;
        borrowed_field_of(&root, &name, field)
    }

    /// A connection followed by `.`: it has edges, not fields.
    fn connection_field(graph: &str, field: &str) -> TypeNameRefusal {
        TypeNameRefusal::Report(
            codes::BORROW_MALFORMED,
            format!("'{graph}' is a connection, which has edges, not fields: write '<{graph}-[:{field}]->>' for the record type behind its edge '{field}', or '<{graph}-[:{field}]->.<field>>' for a field's type"),
        )
    }

    /// A field's type borrowed in the program's text, through one plain hop
    /// or none: the record the hop names and the field off it, by the rules
    /// a borrowed type's record is typed by where it is written
    /// (`WalkUse::Borrow`); a plain hop has no walk to keep.
    fn borrowed_in_text(&self, borrowed: &BorrowedInText<'_>, scope: ScopeId) -> Result<Option<NamedType>, TypeNameRefusal> {
        let BorrowedInText { graph, root, field } = *borrowed;
        let address = match root {
            Some(root) => format!("{graph}-[:{}]->", crate::families::names::spell_name(root)),
            None => graph.to_string(),
        };
        let written = format!("{address}.{field}");
        let start = self.borrow_source(&BorrowHead { graph, first_hop: root, field, written: &written }, scope)?;
        match (start, root) {
            (None, _) => Ok(None),
            (Some(BorrowStart::Connection(_)), None) => Err(Self::connection_field(graph, field)),
            (Some(BorrowStart::Connection(instance)), Some(root)) => {
                let schema = &instance.schema;
                if let crate::types::position::TypeName::Ambiguous(ambiguity) = crate::types::position::type_borrowed_by(schema, root) {
                    return Err(TypeNameRefusal::Report(codes::TYPE_NAME_AMBIGUOUS, ambiguity.message(schema, graph)));
                }
                let Some(landed) = crate::types::position::borrowed_landing(&instance, root) else {
                    return Err(TypeNameRefusal::Report(codes::BORROW_UNKNOWN_ROOT, crate::types::position::borrow_absence(schema, graph, root)));
                };
                borrowed_field_of(&landed, &address, field).map(Some)
            }
            (Some(BorrowStart::Declared(id)), None) => self.declared_field(id, field).map(Some),
            (Some(BorrowStart::Declared(id)), Some(root)) => borrowed_field_of(&self.nested_record(id, root)?, &address, field).map(Some),
            (Some(BorrowStart::Alias(record)), _) => borrowed_field_of(&record, graph, field).map(Some),
        }
    }

    /// Where `reference`'s borrow starts, judged by its graph and its first hop.
    fn borrow_source_of(&self, reference: &TypeRef, field: &BorrowedField, scope: ScopeId) -> Result<Option<BorrowStart>, TypeNameRefusal> {
        let written = format!("{}.{}", written_walk(reference), field.name);
        let walk = crate::binding_types::WrittenWalk::of(reference);
        let first_hop = walk.steps().unwrap_or_default().into_iter().find_map(|step| match step {
            movement_parser::lowering::expression::TraversalStep::Edge(edge) => Some(edge.edge_type_id),
            _ => None,
        });
        self.borrow_source(&BorrowHead { graph: &reference.graph, first_hop: first_hop.as_deref(), field: &field.name, written: &written }, scope)
    }

    /// The type of the field `reference` borrows, read off the record its
    /// address names, a record type in its own right, typed once where it is
    /// written (`kept_borrowed_record`), however the address is spelled.
    /// `Ok(None)` where the address names nothing: it says why, where the
    /// type is written.
    pub(crate) fn borrowed_field_type(&self, reference: &TypeRef, field: &BorrowedField, scope: ScopeId) -> Result<Option<Ty>, TypeNameRefusal> {
        let address = written_walk(reference);
        let landed = match (self.borrow_source_of(reference, field, scope)?, &reference.hops_raw) {
            (None, _) => return Ok(None),
            (Some(BorrowStart::Connection(_)), None) => return Err(Self::connection_field(&reference.graph, &field.name)),
            (Some(BorrowStart::Declared(id)), None) => return self.declared_field(id, &field.name).map(|named| Some(named.ty())),
            (Some(BorrowStart::Alias(record)), _) => record,
            (Some(BorrowStart::Connection(_) | BorrowStart::Declared(_)), Some(_)) => {
                let Some(landed) = self.kept_borrowed_record(&borrowed_record(reference, field), scope).landed else { return Ok(None) };
                landed
            }
        };
        borrowed_field_of(&landed, &address, &field.name).map(|named| Some(named.ty()))
    }

    /// A borrowed type's refusals, where it is written: its record's own,
    /// once, then the borrow's.
    pub(crate) fn report_borrowed_type(&mut self, reference: &TypeRef, field: &BorrowedField, scope: ScopeId) {
        if reference.hops_raw.is_some() && self.borrow_source_of(reference, field, scope).is_ok_and(|source| source.is_some()) {
            self.report_param_reference(&borrowed_record(reference, field), scope, false, &WalkUse::Borrow);
        }
        match self.borrowed_field_type(reference, field, scope) {
            Ok(_) => {}
            Err(TypeNameRefusal::Resolution(failure)) => self.report_resolution_failure(&reference.graph, reference.span, failure),
            Err(TypeNameRefusal::Report(code, message)) => self.report(code, message, reference.span),
        }
    }

    /// An annotation's type, for typing alone (nothing reported).
    pub fn annotation_type(&self, written: &str, scope: ScopeId) -> Option<Ty> {
        self.named_type(written, scope).ok().flatten().map(|named| named.ty())
    }

    /// `checkMembers`: `MEMBERS(<T>)` lists a closed set's values, in the
    /// order declared.
    pub fn check_members(&mut self, expr: &movement_parser::ast::MembersExpression, scope: ScopeId) -> Option<crate::types::Ty> {
        let resolved = self.resolve_named_type(&expr.type_, expr.type_span, scope)?;
        let named = crate::types::field::strip_absent(&resolved.ty()).clone();
        let crate::types::Ty::Enum { open, .. } = &named else {
            self.report(
                codes::MEMBERS_NOT_CLOSED,
                format!(
                    "'MEMBERS' lists the values of a closed set, and '{t}' is {} — there is nothing to list. Declare the set ('type {t} = <\"A\" | \"B\">'), or name a field whose options the system holds.",
                    crate::types::field::spell_type(&named),
                    t = expr.type_
                ),
                expr.type_span,
            );
            return None;
        };
        if open.is_some() {
            self.report(
                codes::MEMBERS_NOT_CLOSED,
                format!(
                    "'{}' is a known-values field: those options are the ones we could read, and other values are legal there too — so there is no complete list of them to walk. Declare the set you mean ('type Thesis = <\"A\" | \"B\">') and iterate that.",
                    expr.type_
                ),
                expr.type_span,
            );
            return None;
        }
        self.stamp(expr.type_span, crate::answer::StampKind::ResolvedType(Some(resolved.schema), crate::answer::HeldRecords::default()));
        Some(crate::types::Ty::list(named))
    }

    /// `valueMemberType`'s reports: a name that is no value type, and a
    /// closure where data belongs (a list's element, a record's key). Each
    /// member's type is read as the type core reads it, so a closure type
    /// stops at its first parameter nobody could type, as the TypeScript does.
    pub fn report_value_type(&mut self, value: &movement_parser::ast::ValueType, scope: ScopeId) {
        use movement_parser::ast::{ParamTypeRef, RecordTypeRef, ValueType};
        match value {
            ValueType::Name { name, span } => {
                if crate::types::Ty::from_scalar_name(name).is_none() && self.declared_type_in(name, scope).is_none() && self.record_named(name, scope).is_none() {
                    let names: Vec<String> = self.type_names_in_scope(scope).into_iter().filter(|candidate| candidate != name).collect();
                    self.report(
                        codes::UNKNOWN_TYPE_NAME,
                        format!(
                            "'{name}' is no type in scope — a list or record type holds a primitive ({}), a type you declare (`type {name} = <…>`), a record type (`<crm-[:Company]->[]>`) or a declared node, or a list or record of them{}",
                            PRIMITIVE_TYPE_NAMES.join(", "),
                            crate::meta::did_you_mean(name, &names)
                        ),
                        *span,
                    );
                }
            }
            ValueType::Branded { of, .. } | ValueType::Nullable { of, .. } => self.report_value_type(of, scope),
            ValueType::Choices { .. } => {}
            ValueType::RecordOf { of: RecordTypeRef::One(reference), .. } => {
                self.report_written_type(&ParamTypeRef::Name(reference.clone()), scope, &WalkUse::Type);
            }
            // A union held in a list: a value among its members is refused in
            // the list's words, the rest as a union parameter's members are.
            ValueType::RecordOf { of: RecordTypeRef::Union(union), .. } => {
                let mut records = union.clone();
                records.members.retain(|member| match self.value_member_name(member, scope) {
                    Some(value) => {
                        self.report(codes::UNKNOWN_TYPE_NAME, format!("a list holds one kind of thing: records, or values — '{value}' is a value"), member.span);
                        false
                    }
                    None => true,
                });
                self.report_written_type(&ParamTypeRef::Union(records), scope, &WalkUse::Type);
            }
            ValueType::List { of, span } => {
                if matches!(**of, ValueType::Closure { .. }) {
                    self.report(codes::CLOSURE_NOT_DATA, crate::types::field::closure_not_data_message("a list's element is typed as"), *span);
                }
                self.report_value_type(of, scope);
            }
            ValueType::Record { keys, .. } => {
                for key in keys {
                    if matches!(key.type_, ValueType::Closure { .. }) {
                        self.report(
                            codes::CLOSURE_NOT_DATA,
                            crate::types::field::closure_not_data_message(&format!("the key '{}' is typed as", key.name)),
                            key.span,
                        );
                    }
                    self.report_value_type(&key.type_, scope);
                }
            }
            ValueType::Closure { params, returns, .. } => {
                // Each member is a written type in its own right, checked
                // whatever an earlier one could be typed as.
                for type_ in params.iter().filter_map(|param| param.type_.as_ref()) {
                    self.report_written_type(type_, scope, &WalkUse::Type);
                }
                self.report_written_type(returns, scope, &WalkUse::Type);
            }
        }
    }

    /// The name a union member is written as, where it names a value: a
    /// primitive, or a `type` that names no record.
    fn value_member_name(&self, member: &movement_parser::ast::TypeRef, scope: ScopeId) -> Option<String> {
        if member.hops_raw.is_some() || member.position.is_some() {
            return None;
        }
        let names_value = crate::types::Ty::from_scalar_name(&member.graph).is_some()
            || self.declared_plane_in(&member.graph, scope).is_some_and(|plane| plane.pos.is_none() && plane.field.is_some());
        names_value.then(|| member.graph.clone())
    }

    /// `typeNamesInScope`: the primitives, then every `type` and declared node in scope.
    fn type_names_in_scope(&self, scope: ScopeId) -> Vec<String> {
        let mut names: Vec<String> = PRIMITIVE_TYPE_NAMES.iter().map(|s| s.to_string()).collect();
        for id in self.scopes.chain(scope) {
            for symbol in self.scopes.scope(id).symbols.values() {
                let symbol = self.scopes.symbol(*symbol);
                if matches!(symbol.kind, SymbolKind::Type | SymbolKind::Shape) && !names.contains(&symbol.name) {
                    names.push(symbol.name.clone());
                }
            }
        }
        names
    }

    /// `checkShapeDescriptions`: a declaration's names kept apart, and its
    /// words checked against the scope it is declared in.
    pub fn check_shape_descriptions(&mut self, node: &ShapeNode, scope: ScopeId) {
        self.check_field_child_names_apart(node.fields.iter().map(|f| f.name.as_str()), node.children.iter().map(|c| (c.name.as_str(), c.span)));
        if let Some(description) = &node.description {
            self.check_expr_slot(description, scope);
        }
        for field in &node.fields {
            if let Some(description) = &field.description {
                self.check_expr_slot(description, scope);
            }
        }
        for child in &node.children {
            self.check_shape_descriptions(child, scope);
        }
    }

    /// `checkFieldChildNamesApart`: a record's fields and child nodes share one namespace.
    pub fn check_field_child_names_apart<'n>(&mut self, fields: impl Iterator<Item = &'n str>, children: impl Iterator<Item = (&'n str, Span)>) {
        let fields: Vec<&str> = fields.collect();
        for (name, span) in children {
            if fields.contains(&name) {
                self.report(
                    codes::EXTRACT_FIELD_DUPLICATE,
                    format!("'{name}' is both a field and a child node here — a record's fields and its child nodes share one namespace, so give one of them another name"),
                    span,
                );
            }
        }
    }

    /// `conformsToDeclaredNode`: does `position` of `instance` structurally
    /// satisfy the declared node at `declared` (a declaration's root, or a
    /// node nested in it)? `None` when nobody could compare (an undescribed
    /// position, a declaration whose schema did not resolve).
    pub fn conforms_to_declared_node(&self, instance: &InstanceRef, position: &str, declared: &crate::types::position::RecordPosition) -> Option<bool> {
        if crate::types::declared::surface_not_enumerated(declared.instance.schema.positions.get(&declared.position)) {
            return None;
        }
        let surface = crate::types::declared::schema_surface(instance, position)?;
        let options = crate::types::declared::MisfitOptions { absent_may_be_missing: false };
        Some(crate::types::declared::surface_misfit(Some(&surface), &declared.instance, &declared.position, options).is_none())
    }

    /// The record position of the declared node a declaration's root is.
    pub fn declared_root_record(&self, symbol: SymbolId) -> Option<crate::types::position::RecordPosition> {
        match self.declared_root(symbol)? {
            crate::types::Position::Position(root) => Some(root),
            _ => None,
        }
    }

    /// `declaredRootPosition` of the declaration `symbol` names.
    pub fn declared_root(&self, symbol: SymbolId) -> Option<crate::types::Position> {
        self.declared_node(symbol).and_then(|d| crate::types::declared::declared_root_position(&d.instance))
    }
}

// ── Node literals ──

use indexmap::IndexMap;
use movement_parser::ast::{NodeEntry, NodeLiteral, TypeRef};
use movement_parser::lowering::expression::Expression;

use crate::types::Position;
use crate::types::declared::{MisfitOptions, describe_shape_node, run_built_landing, supplied_surface, surface_misfit};
use crate::types::field::{Ty, spell_type, field_type_equals};
use crate::types::position::{LocalEdge, LocalNode, describe_position, position_ref_in, positions_match};

/// A field a built node is given: its name, the type of what it holds,
/// where, the spread that supplies it (`...source`), and the value as
/// written where it is written inline.
struct GraphField<'a> {
    name: &'a str,
    have: Option<&'a Ty>,
    span: Span,
    via: Option<&'a str>,
    written: Option<(&'a movement_parser::ast::ExprSlot, ScopeId)>,
}

/// A run-local edge's promise: readable, and nothing else; sequenced when its
/// author said in what order.
pub fn local_edge_schema(name: &str, sequenced: Option<movement_parser::catalog::types::EdgeSequencing>) -> movement_parser::catalog::types::EdgeSchema {
    let mut schema = crate::types::position::edge_schema_to(name);
    schema.readable = Some(true);
    schema.sequenced = sequenced;
    schema
}

fn written_sequencing(of: Option<&movement_parser::ast::EdgeSequencing>) -> Option<movement_parser::catalog::types::EdgeSequencing> {
    use movement_parser::ast::EdgeSequencing as Written;
    use movement_parser::catalog::types::EdgeSequencing as Schema;
    of.map(|s| match s {
        Written::Arrival => Schema::Arrival,
        Written::Document => Schema::Document,
        Written::Chronological => Schema::Chronological,
    })
}

pub fn local_edge(name: &str, target: Option<Position>) -> LocalEdge {
    LocalEdge { schema: local_edge_schema(name, None), target, structural: false, deferred: false, references: false }
}

/// `scalarLiteralType`: the type a literal entry value is written as.
fn scalar_literal_type(raw: &str) -> Option<Ty> {
    let t = raw.trim();
    match t.to_uppercase().as_str() {
        "TRUE" | "FALSE" => return Some(Ty::Boolean),
        "NULL" => return None,
        _ => {}
    }
    let digits = t.strip_prefix('-').unwrap_or(t);
    let (whole, fraction) = digits.split_once('.').map_or((digits, None), |(w, f)| (w, Some(f)));
    let is_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if is_digits(whole) && fraction.is_none_or(is_digits) {
        return Some(Ty::Number);
    }
    let quoted = |q: char| t.len() >= 2 && t.starts_with(q) && t.ends_with(q) && {
        let inner = &t[1..t.len() - 1];
        let mut escaped = false;
        inner.chars().all(|c| {
            let ok = escaped || c != q;
            escaped = !escaped && c == '\\';
            ok
        }) && !escaped
    };
    (quoted('"') || quoted('\'')).then_some(Ty::Text)
}

/// `aggregatedBarePath`: ONLY/FIRST/LAST over a bare walk, which picks a record.
fn aggregated_bare_path(expr: &Expression) -> bool {
    use movement_parser::lowering::expression::AggregationFunction as F;
    let Expression::Aggregate { fn_: F::First | F::Last | F::Only, expression, .. } = expr else { return false };
    let Expression::Traverse { steps, expression: terminal, .. } = &**expression else { return false };
    !steps.is_empty() && crate::types::narrowing::is_position_terminal(terminal)
}

impl Checker<'_> {
    /// `checkNodeLiteral`: `node { … }` — the type IS the literal, a
    /// checker-local node whose dot plane is its value entries and whose arrow
    /// plane is the rest. A `graph` literal is checked as one.
    pub fn check_node_literal(&mut self, literal: &NodeLiteral, scope: ScopeId) -> Option<Position> {
        if literal.graph.is_some() {
            return Some(Position::Local(self.check_graph_literal(literal, scope)));
        }
        let mut reads = IndexMap::new();
        let mut edges = IndexMap::new();
        let mut seen = Vec::new();
        for entry in &literal.entries {
            self.note_entry_name(entry, &mut seen);
            match entry {
                NodeEntry::Value { name, value, span } => {
                    let typed = self.check_expr_slot_as(value, scope, false);
                    let ty = self.node_value_entry_type(name, value, *span, typed.expr.as_ref(), typed.ty, scope);
                    reads.insert(name.clone(), ty);
                }
                NodeEntry::Nodes { name, nodes, span } => {
                    let landings: Vec<Position> = nodes.iter().map(|nested| self.check_node_literal(nested, scope).unwrap_or_else(|| empty_local("a node"))).collect();
                    let target = self.merge_landings(&landings, name, *span);
                    edges.insert(name.clone(), local_edge(name, Some(target)));
                }
                NodeEntry::Declared { name, type_, sequenced, .. } => {
                    let (target, structural) = self.declared_edge_landing(name, type_, scope);
                    let edge = LocalEdge { schema: local_edge_schema(name, written_sequencing(sequenced.as_ref())), target, structural, deferred: false, references: false };
                    edges.insert(name.clone(), edge);
                }
                NodeEntry::Traversal { name, head, mapping, lazy, .. } => {
                    let landed = self.check_lazy_traversal(head, mapping.as_ref(), scope);
                    let target = match landed {
                        Some(Position::Local(local)) if mapping.is_some() => Some(Position::Local(LocalNode { label: format!("a '{name}' landing"), ..local })),
                        other => other,
                    };
                    let mut edge = local_edge(name, target);
                    edge.deferred = *lazy;
                    edges.insert(name.clone(), edge);
                }
            }
        }
        for spread in literal.spreads.iter().flatten() {
            let root = spread.path.as_ref().map_or(spread.source.as_str(), |p| p.root.as_str());
            self.resolve_name(root, spread.span, scope);
        }
        Some(Position::Local(LocalNode { label: "a node".to_string(), reads, edges: Some(edges), run_built: None, extracted: None }))
    }

    /// `checkLazyTraversal`: a walk entry's landing — the walk's own, or the
    /// per-item mapping's structure.
    pub fn check_lazy_traversal(&mut self, head: &movement_parser::ast::PathHead, mapping: Option<&NodeLiteral>, scope: ScopeId) -> Option<Position> {
        let aliases = self.check_path_head(head, scope);
        let walk = self.walk_head(head, scope, false);
        match mapping {
            Some(mapping) => {
                let landing = self.open_landing(scope, &aliases, head.span);
                self.type_hop_aliases(landing, &aliases, walk.as_ref());
                self.check_node_literal(mapping, landing)
            }
            None => walk.and_then(|w| w.landed),
        }
    }

    /// `noteEntryName`: one entry name, once per literal.
    fn note_entry_name(&mut self, entry: &NodeEntry, seen: &mut Vec<String>) {
        let (name, span) = entry_name(entry);
        if seen.iter().any(|s| s == name) {
            self.report(codes::NODE_ENTRY_DUPLICATE, format!("'{name}' is written twice in this node — each entry names one thing"), span);
        }
        seen.push(name.to_string());
    }

    /// `nodeValueEntryType`: a field entry's type; a record written as one is refused.
    fn node_value_entry_type(&mut self, name: &str, value: &movement_parser::ast::ExprSlot, span: Span, parsed: Option<&Expression>, ty: Option<Ty>, scope: ScopeId) -> Option<Ty> {
        if let Some(node) = self.bare_node_symbol(&value.raw, parsed, scope) {
            self.report(
                codes::NODE_ENTRY_NODE_VALUE,
                format!(
                    "'{name}: {node}' puts a node in a field — an entry value is a scalar. A node becomes a child by synthesis ('{name}: node {{ … }}') or by a walk ('{name}: {node}-[:Edge]->')"
                ),
                span,
            );
        } else if parsed.is_some_and(aggregated_bare_path) {
            self.report(
                codes::NODE_ENTRY_NODE_VALUE,
                format!(
                    "'{name}' is given a record — ONLY/FIRST/LAST over a bare walk pick a NODE, and an entry value is a scalar. Walk the edge instead ('{name}: <source>-[:Edge]->') or aggregate a field ('ONLY(….`Field`)')"
                ),
                span,
            );
        }
        ty.or_else(|| scalar_literal_type(&value.raw))
    }

    /// `bareNodeSymbol`: the name a slot is, when it is bound on the node plane.
    fn bare_node_symbol(&self, raw: &str, parsed: Option<&Expression>, scope: ScopeId) -> Option<String> {
        let trimmed = raw.trim();
        let name = if crate::slots::is_bare_ident(trimmed) && !crate::slots::is_literal_word(trimmed) {
            Some(trimmed)
        } else {
            parsed.and_then(crate::types::narrowing::bare_name)
        }?;
        let Resolution::Found(id) = self.scopes.resolve(scope, name) else { return None };
        let symbol = self.scopes.symbol(id);
        // An instance's position is read off its construction, not bound on
        // the node plane (the TypeScript's instance symbol carries no `posType`).
        let node_plane = symbol.kind != SymbolKind::Instance
            && (symbol.types.pos.is_some() || symbol.is_closure || matches!(symbol.types.field, Some(Ty::Record(_))));
        node_plane.then(|| symbol.name.clone())
    }

    /// `declaredEdgeLanding`: what a declared edge's landings are — a node
    /// declaration's records (compared by structure), or an address's.
    fn declared_edge_landing(&mut self, name: &str, type_: &TypeRef, scope: ScopeId) -> (Option<Position>, bool) {
        if type_.hops_raw.is_none() {
            if let Resolution::Found(id) = self.scopes.resolve(scope, &type_.graph)
                && self.scopes.symbol(id).kind == SymbolKind::Shape
            {
                return match self.declared_root(id) {
                    Some(target) => (Some(run_built_landing(target)), true),
                    None => (None, false),
                };
            }
            self.report(
                codes::NODE_ENTRY_TYPE,
                format!(
                    "'{name}: <{graph}>' has to say what LANDS on the edge, and '{graph}' is neither a node this file declares nor an address — declare the structure its landings have ('node {graph} {{ … }}'), or give it the address they come from ('{name}: <{graph}-[:Edge]->>')",
                    graph = type_.graph
                ),
                type_.span,
            );
            return (None, false);
        }
        (self.declared_edge_address(type_, scope), false)
    }

    /// `declaredEdgeAddress`: what a declared edge's address lands on. The
    /// address is a written type, typed once by the one method.
    fn declared_edge_address(&mut self, type_: &TypeRef, scope: ScopeId) -> Option<Position> {
        self.report_written_type(&movement_parser::ast::ParamTypeRef::Name(type_.clone()), scope, &WalkUse::Type).landed
    }

    /// `mergeLandings`: the one landing type a plural synthesised edge exposes
    /// — what every landing carries. Landings that disagree about a read's
    /// type are refused.
    pub fn merge_landings(&mut self, landings: &[Position], name: &str, span: Span) -> Position {
        let label = format!("a '{name}' landing");
        let Some(Position::Local(first)) = landings.first() else { return empty_local(&label) };
        if landings.len() == 1 {
            return Position::Local(LocalNode { label, ..first.clone() });
        }
        let rest = &landings[1..];
        let local_of = |p: &Position| match p {
            Position::Local(l) => Some(l.clone()),
            _ => None,
        };
        let rest: Vec<Option<LocalNode>> = rest.iter().map(local_of).collect();
        let mut reads = IndexMap::new();
        for (read, ty) in &first.reads {
            if !rest.iter().all(|l| l.as_ref().is_some_and(|l| l.reads.contains_key(read))) {
                continue;
            }
            let types: Vec<Option<Ty>> = std::iter::once(ty.clone()).chain(rest.iter().map(|l| l.as_ref().and_then(|l| l.reads.get(read).cloned().flatten()))).collect();
            let known: Vec<&Ty> = types.iter().flatten().collect();
            if let Some(clash) = known.iter().find(|t| !field_type_equals(t, known[0])) {
                self.report(
                    codes::NODE_LANDING_MISMATCH,
                    format!(
                        "the landings of '{name}' disagree about `{read}` ({} and {}) — a traversal lands on one type, so they must agree",
                        spell_type(known[0]),
                        spell_type(clash)
                    ),
                    span,
                );
            }
            reads.insert(read.clone(), if known.len() == types.len() { Some(known[0].clone()) } else { None });
        }
        let mut edges = IndexMap::new();
        for (edge, local_edge) in first.edges.iter().flatten() {
            if rest.iter().all(|l| l.as_ref().is_some_and(|l| l.edges.as_ref().is_some_and(|e| e.contains_key(edge)))) {
                edges.insert(edge.clone(), local_edge.clone());
            }
        }
        Position::Local(LocalNode { label, reads, edges: Some(edges), run_built: None, extracted: None })
    }
}

fn entry_name(entry: &NodeEntry) -> (&str, Span) {
    match entry {
        NodeEntry::Value { name, span, .. } | NodeEntry::Nodes { name, span, .. } | NodeEntry::Declared { name, span, .. } | NodeEntry::Traversal { name, span, .. } => (name, *span),
    }
}

fn empty_local(label: &str) -> Position {
    Position::Local(LocalNode { label: label.to_string(), reads: IndexMap::new(), edges: None, run_built: None, extracted: None })
}

/// `structuralMisfit`: what a supplied record lacks that the required
/// position (or every variant of a required union) declares.
pub fn structural_misfit(supplied: &Position, required: &Position) -> Option<String> {
    match required {
        Position::Position(p) => node_misfit_against(supplied, &p.instance, &p.position),
        Position::Union(u) => {
            let mut misfits = Vec::new();
            for variant in &u.variants {
                let misfit = node_misfit_against(supplied, &u.instance, variant)?;
                misfits.push(format!("{} ({misfit})", crate::types::position::shown_name(&u.instance.schema, variant)));
            }
            (!misfits.is_empty()).then(|| format!("it fits none of {}", or_list(&misfits)))
        }
        // A declared union of records: the record fits where it fits a member, as in TypeScript.
        Position::OneOf(members) => {
            let mut misfits = Vec::new();
            for member in members {
                let misfit = structural_misfit(supplied, member)?;
                misfits.push(format!("{} ({misfit})", describe_position(member)));
            }
            (!misfits.is_empty()).then(|| format!("it fits none of {}", or_list(&misfits)))
        }
        Position::Meta { .. } => Some("a synthesised node is a position, not a whole graph".to_string()),
        _ => None,
    }
}

fn node_misfit_against(supplied: &Position, instance: &InstanceRef, position: &str) -> Option<String> {
    surface_misfit(supplied_surface(supplied).as_ref(), instance, position, MisfitOptions { absent_may_be_missing: false })
}

/// `orList`: `a`, `a or b`, `a, b, or c`.
pub fn or_list(items: &[String]) -> String {
    match items.len() {
        0 => String::new(),
        1 => items[0].clone(),
        2 => format!("{} or {}", items[0], items[1]),
        n => format!("{}, or {}", items[..n - 1].join(", "), items[n - 1]),
    }
}

// ── Graph literals ──

use crate::types::field::{HeldHandle, HeldStep, HeldWalk, field_assignable, handle_within, holds_records, is_maybe_absent, record_in, strip_absent};

/// `RequiredPosition`: the declared node a graph body has to satisfy.
#[derive(Clone)]
pub struct Required {
    pub instance: InstanceRef,
    pub position: String,
}

impl Required {
    fn declared(&self) -> Option<&movement_parser::catalog::types::PositionSchema> {
        self.instance.schema.positions.get(&self.position)
    }

    /// The same declaration's node at `position`.
    fn at(&self, position: &str) -> Required {
        Required { instance: self.instance.clone(), position: position.to_string() }
    }

    /// The type the node declares `name` as, a record it holds typed as a
    /// walked record's is (`field_in`).
    fn field(&self, name: &str) -> Option<Ty> {
        declared_field(&self.instance, &self.position, name)
    }
}

/// A declared node's field `name` at `position`, typed by `field_in`.
fn declared_field(instance: &InstanceRef, position: &str, name: &str) -> Option<Ty> {
    let holder = instance.schema.positions.get(position)?;
    let declared = holder.properties.get(name)?;
    Some(crate::types::position::field_in(instance, crate::types::position::FieldOf { key: Some(position), holder: Some(holder), name, declared }))
}

/// `copyPlanOf`: what a spread copies into the declared node at `position`
/// — its fields, and each edge's plan, an edge back to a node on the way
/// followed no further.
fn copy_plan_of(schema: &InstanceSchema, position: &str, seen: &[&str]) -> serde_json::Value {
    let declared = schema.positions.get(position);
    let mut edges = serde_json::Map::new();
    let mut deeper: Vec<&str> = seen.to_vec();
    deeper.push(position);
    for (name, edge) in declared.map(|d| d.edges.iter()).into_iter().flatten() {
        if seen.contains(&edge.target.as_str()) {
            continue;
        }
        edges.insert(name.clone(), copy_plan_of(schema, &edge.target, &deeper));
    }
    let fields: Vec<&String> = declared.map(|d| d.properties.keys().collect()).unwrap_or_default();
    serde_json::json!({ "fields": fields, "edges": edges })
}

/// `declaredLocalGraph`: the type of `graph<Shape> { … }`, a run-local node
/// whose planes are the declaration's; each child edge lands on the nested
/// node, compared by structure.
fn declared_local_graph(instance: &InstanceRef, position: &str) -> LocalNode {
    let declared = instance.schema.positions.get(position);
    let mut edges = IndexMap::new();
    for (name, edge) in declared.map(|d| d.edges.iter()).into_iter().flatten() {
        let target = position_ref_in(instance, &edge.target);
        let structural = target.is_some();
        edges.insert(
            name.clone(),
            LocalEdge { schema: local_edge_schema(name, edge.sequenced), target: target.map(run_built_landing), structural, deferred: false, references: false },
        );
    }
    let reads = declared.map(|d| d.properties.keys().map(|name| (name.clone(), declared_field(instance, position, name))).collect()).unwrap_or_default();
    LocalNode { label: format!("a {} graph", describe_shape_node(position)), reads, edges: Some(edges), run_built: None, extracted: None }
}

/// `shapedWithReferences`: a shaped graph is of the shape, except where an
/// entry holds references, at any depth — that edge is typed as its records.
fn shaped_with_references(declared: LocalNode, body: &LocalNode) -> LocalNode {
    let mut edges = declared.edges.clone().unwrap_or_default();
    for (name, edge) in body.edges.iter().flatten() {
        let Some(shaped) = edges.get(name).cloned() else { continue };
        // References this checker could not type: the records are unknown,
        // not the shape's nested node (the TypeScript types them).
        if edge.references && edge.target.is_none() {
            edges.insert(name.clone(), LocalEdge { target: None, references: true, structural: false, ..shaped });
            continue;
        }
        let Some(target) = &edge.target else { continue };
        if edge.references {
            let mut schema = shaped.schema.clone();
            if edge.schema.sequenced.is_some() {
                schema.sequenced = edge.schema.sequenced;
            }
            edges.insert(name.clone(), LocalEdge { schema, target: Some(target.clone()), references: true, ..shaped });
            continue;
        }
        let (Position::Local(child), Some(Position::Position(shaped_child))) = (target, &shaped.target) else { continue };
        if !holds_references(child) {
            continue;
        }
        let retyped = shaped_with_references(declared_local_graph(&shaped_child.instance, &shaped_child.position), child);
        edges.insert(name.clone(), LocalEdge { target: Some(Position::Local(retyped)), ..shaped });
    }
    LocalNode { edges: Some(edges), ..declared }
}

fn holds_references(body: &LocalNode) -> bool {
    body.edges.iter().flatten().any(|(_, e)| e.references || matches!(&e.target, Some(Position::Local(l)) if holds_references(l)))
}

/// `referenceEdge`: a graph literal's edge holding references to records.
fn reference_edge(name: &str, records: Option<Position>, sequenced: Option<movement_parser::catalog::types::EdgeSequencing>) -> LocalEdge {
    LocalEdge { schema: local_edge_schema(name, sequenced), target: records, structural: false, deferred: false, references: true }
}

/// `recordSurface`: what a record a reference entry holds offers.
fn record_surface(position: &Position) -> Option<crate::types::declared::Surface<'_>> {
    match position {
        Position::Handle(h) => match &h.position {
            Some(p) => crate::types::declared::schema_surface(&h.instance, p),
            None => Some(crate::types::declared::Surface { properties: h.result_shape.iter().map(|(k, v)| (k.clone(), Some(v.clone()))).collect(), edges: Vec::new() }),
        },
        Position::Extract { node, .. } => crate::types::declared::extract_surface(node),
        Position::MaybeEmpty(of) => record_surface(of),
        other => supplied_surface(other),
    }
}

/// What a graph entry written as a value holds when it is a record: the
/// records (unknown when `None`) and the order the edge keeps.
struct Reference {
    position: Option<Position>,
    sequenced: Option<movement_parser::catalog::types::EdgeSequencing>,
}

impl Checker<'_> {
    /// `checkGraphLiteral`: `graph<Shape> { … }` / `graph { … }`.
    fn check_graph_literal(&mut self, literal: &NodeLiteral, scope: ScopeId) -> LocalNode {
        let Some(shape) = literal.graph.as_ref().and_then(|g| g.shape.as_ref()) else {
            return self.check_graph_body(literal, scope, None);
        };
        let symbol = self.resolve_name(&shape.name, shape.span, scope);
        if let Some(id) = symbol {
            let kind = self.scopes.symbol(id).kind;
            if kind != SymbolKind::Shape {
                self.report(
                    codes::GRAPH_SHAPE,
                    format!(
                        "'graph<{name}>' takes a node declaration, and '{name}' is {} — declare the structure ('node {name} {{ … }}'), or drop '<{name}>' to infer it from the literal",
                        kind.describe(),
                        name = shape.name
                    ),
                    shape.span,
                );
            }
        }
        let root = symbol.and_then(|id| self.declared_root(id));
        let Some(Position::Position(root)) = root else {
            return self.check_graph_body(literal, scope, None);
        };
        let required = Required { instance: root.instance.clone(), position: root.position.clone() };
        let body = self.check_graph_body(literal, scope, Some(&required));
        shaped_with_references(declared_local_graph(&root.instance, &root.position), &body)
    }

    /// `checkGraphBody`: one body, checked against the shape node it has to
    /// satisfy. What a spread supplies is not typed here: a body with one is
    /// checked for missing fields when the graph is built.
    fn check_graph_body(&mut self, literal: &NodeLiteral, scope: ScopeId, required: Option<&Required>) -> LocalNode {
        let mut reads: IndexMap<String, Option<Ty>> = IndexMap::new();
        let mut edges: IndexMap<String, LocalEdge> = IndexMap::new();
        let spreads = literal.spreads.as_deref().unwrap_or(&[]);
        let mut opaque_spread = false;
        let mut seen = Vec::new();
        for (index, entry) in literal.entries.iter().enumerate() {
            self.apply_graph_spreads(literal, spreads, index, scope, required, &mut reads, &mut edges, &mut opaque_spread);
            self.note_entry_name(entry, &mut seen);
            match entry {
                NodeEntry::Value { name, value, span } => {
                    let typed = self.check_expr_slot_as(value, scope, false);
                    // A value this checker cannot type where the shape declares
                    // a child node is taken for the records it would hold
                    // (unknown): the TypeScript types more values (a `MAP` of
                    // writes) and reads those as references.
                    let untyped_child = typed.ty.is_none()
                        && typed.may_hold.is_none()
                        && scalar_literal_type(&value.raw).is_none()
                        && required.and_then(Required::declared).is_some_and(|d| d.edges.contains_key(name));
                    let reference = if untyped_child {
                        Some(Reference { position: None, sequenced: Some(movement_parser::catalog::types::EdgeSequencing::Arrival) })
                    } else {
                        self.graph_reference(value, typed.expr.as_ref(), typed.ty.as_ref(), typed.may_hold.as_ref(), scope)
                    };
                    if let Some(reference) = reference {
                        self.stamp(*span, crate::answer::StampKind::Reference);
                        if let Some(child) = self.graph_child(name, required, *span)
                            && let Some(records) = &reference.position
                        {
                            self.check_graph_reference_fits(name, records, &child, *span);
                        }
                        reads.shift_remove(name);
                        edges.insert(name.clone(), reference_edge(name, reference.position, reference.sequenced));
                        continue;
                    }
                    self.refuse_record_in_graph_entry(name, &value.raw, *span, typed.ty.as_ref(), typed.may_hold.as_ref());
                    // A value holding a record somewhere inside is refused
                    // above; its field is not judged again.
                    let holds = holds_records(typed.ty.as_ref()) || holds_records(typed.may_hold.as_ref());
                    let mut ty = self.node_value_entry_type(name, value, *span, typed.expr.as_ref(), typed.ty, scope);
                    if let Some(required) = required
                        && !holds
                    {
                        let given = GraphField { name, have: ty.as_ref(), span: *span, via: None, written: Some((value, scope)) };
                        if let Some(met) = self.check_graph_field(required, given) {
                            ty = Some(met);
                        }
                    }
                    edges.shift_remove(name);
                    reads.insert(name.clone(), ty);
                }
                NodeEntry::Nodes { name, nodes, span } => {
                    let child = self.graph_child(name, required, *span);
                    let landings: Vec<Position> = nodes.iter().map(|n| Position::Local(self.check_graph_body(n, scope, child.as_ref()))).collect();
                    let target = self.merge_landings(&landings, name, *span);
                    reads.shift_remove(name);
                    edges.insert(name.clone(), local_edge(name, Some(target)));
                }
                NodeEntry::Traversal { name, head, mapping, span, .. } => {
                    let child = self.graph_child(name, required, *span);
                    reads.shift_remove(name);
                    let edge = self.check_graph_walk(name, head, mapping.as_ref(), *span, scope, child.as_ref());
                    edges.insert(name.clone(), edge);
                }
                // The parser refuses a declared edge in a graph body.
                NodeEntry::Declared { .. } => {}
            }
        }
        self.apply_graph_spreads(literal, spreads, literal.entries.len(), scope, required, &mut reads, &mut edges, &mut opaque_spread);
        if let Some(required) = required
            && !opaque_spread
        {
            self.report_missing_graph_fields(required, &reads, literal.span);
        }
        LocalNode { label: "a graph".to_string(), reads, edges: Some(edges), run_built: None, extracted: None }
    }

    /// `reportMissingGraphFields`.
    fn report_missing_graph_fields(&mut self, required: &Required, reads: &IndexMap<String, Option<Ty>>, span: Span) {
        let Some(declared) = required.declared() else { return };
        let missing: Vec<(String, Ty)> = declared
            .properties
            .keys()
            .filter(|name| !reads.contains_key(*name))
            .filter_map(|name| Some((name.clone(), required.field(name)?)))
            .filter(|(_, want)| !is_maybe_absent(Some(want)))
            .collect();
        for (name, want) in missing {
            self.report(
                codes::GRAPH_FIELD_MISSING,
                format!(
                    "{} needs `{name}` ({}) and this graph doesn't write it — only a field declared '<T | null>' may be left out",
                    describe_shape_node(&required.position),
                    spell_type(&want)
                ),
                span,
            );
        }
    }

    /// `checkGraphField`: a field written in a body that has to satisfy `required`.
    /// A field a built node is given, against the field the node declares.
    /// The type the node holds it as where the declared type took what was
    /// written in a way its kind alone does not say (a choice's own value).
    fn check_graph_field(&mut self, required: &Required, given: GraphField<'_>) -> Option<Ty> {
        let GraphField { name, have, span, via, written } = given;
        required.declared()?;
        let Some(want) = required.field(name) else {
            self.report_graph_unknown(name, required, span, false);
            return None;
        };
        let shape = describe_shape_node(&required.position);
        let have = have?;
        // A value written inline meets the field as it meets a write's field.
        if !field_assignable(have, &want)
            && let Some(written) = written
        {
            use crate::families::plain_text::{Meeting, Met, Place, Taker};
            let taker = Taker { takes: format!("{shape} declares `{name}` as"), after: String::new(), written: None, place: Place::Field { fill: false }, remedy: crate::binding_types::absence_remedy(None) };
            match self.meet_declared(Meeting { written: Some(written.into()), found: Some(have), span }, &want, &taker) {
                Some(Met::Fits) => return Some(want),
                Some(Met::Typed { refused, typed }) if refused.is_empty() && field_assignable(&typed, &want) => return Some(typed),
                Some(Met::Refused(_) | Met::Said | Met::Typed { .. }) | None => {}
            }
        }
        if !field_assignable(have, &want) {
            self.report(
                codes::GRAPH_FIELD_TYPE,
                format!(
                    "{shape} declares `{name}` as {}, and this is {}{}",
                    spell_type(&want),
                    spell_type(have),
                    crate::types::declared::text_repair(have, &want)
                ),
                span,
            );
            return None;
        }
        if is_maybe_absent(Some(have)) && !is_maybe_absent(Some(&want)) {
            let supplier = via.map_or_else(|| "this value".to_string(), |v| format!("'...{v}' supplies one that"));
            self.report(
                codes::ABSENT_REQUIRED,
                format!(
                    "{shape} needs `{name}` ({}), and {supplier} may be absent ({}) — fall back to a value that is always there ('{name}: … ?? \"…\"'), or declare the field '<{} | null>' if it may be left empty",
                    spell_type(&want),
                    spell_type(have),
                    spell_type(strip_absent(&want))
                ),
                span,
            );
        }
        None
    }

    /// `graphChild`: the nested node a child entry has to satisfy.
    fn graph_child(&mut self, name: &str, required: Option<&Required>, span: Span) -> Option<Required> {
        let required = required?;
        let declared = required.declared()?;
        let Some(edge) = declared.edges.get(name) else {
            self.report_graph_unknown(name, required, span, true);
            return None;
        };
        Some(required.at(&edge.target))
    }

    /// `reportGraphUnknown`: an entry the shape doesn't declare as what it was written as.
    fn report_graph_unknown(&mut self, name: &str, required: &Required, span: Span, as_child: bool) {
        let declared = required.declared();
        let shape = describe_shape_node(&required.position);
        if !as_child && declared.is_some_and(|d| d.edges.contains_key(name)) {
            self.report(
                codes::GRAPH_ENTRY_KIND,
                format!("`{name}` is a child node of {shape}, not a field — build it with a body ('{name}: {{ … }}') or from a walk ('{name}: m-[x:Edge]-> {{ … }}')"),
                span,
            );
            return;
        }
        if as_child && declared.is_some_and(|d| d.properties.contains_key(name)) {
            self.report(codes::GRAPH_ENTRY_KIND, format!("`{name}` is a field of {shape}, not a child node — give it a value ('{name}: …')"), span);
            return;
        }
        let known: Vec<String> = declared.map(|d| d.properties.keys().chain(d.edges.keys()).cloned().collect()).unwrap_or_default();
        let listed = if known.is_empty() { "(nothing)".to_string() } else { known.join(", ") };
        self.report(codes::GRAPH_FIELD_UNKNOWN, format!("{shape} has no `{name}`{} — it declares: {listed}", crate::meta::did_you_mean(name, &known)), span);
    }

    /// `checkGraphWalk`: a walk in a graph body — with a body, each record
    /// builds a child from it; bare, the edge holds references to the records.
    fn check_graph_walk(
        &mut self,
        name: &str,
        head: &movement_parser::ast::PathHead,
        mapping: Option<&NodeLiteral>,
        span: Span,
        scope: ScopeId,
        required: Option<&Required>,
    ) -> LocalEdge {
        let aliases = self.check_path_head(head, scope);
        let walk = self.walk_head(head, scope, false);
        if let Some(mapping) = mapping {
            let landing = self.open_landing(scope, &aliases, head.span);
            self.type_hop_aliases(landing, &aliases, walk.as_ref());
            let body = self.check_graph_body(mapping, landing, required);
            return local_edge(name, Some(Position::Local(LocalNode { label: format!("a '{name}' landing"), ..body })));
        }
        let landed = walk.as_ref().and_then(|w| w.landed.clone());
        if let Some(required) = required
            && let Some(records) = &landed
        {
            self.check_graph_reference_fits(name, records, required, span);
        }
        let sequenced = walk.as_ref().and_then(|w| w.last_edge_schema.as_ref().and_then(|e| e.sequenced)).or_else(|| last_hop_ordered(head).then_some(movement_parser::catalog::types::EdgeSequencing::Arrival));
        reference_edge(name, landed, sequenced)
    }

    /// `graphReference`: a value entry that is a record, and so an edge
    /// holding a reference to it.
    fn graph_reference(&mut self, value: &movement_parser::ast::ExprSlot, parsed: Option<&Expression>, ty: Option<&Ty>, may_hold: Option<&Ty>, scope: ScopeId) -> Option<Reference> {
        use movement_parser::catalog::types::EdgeSequencing::Arrival;
        let trimmed = value.raw.trim();
        let name = if crate::slots::is_bare_ident(trimmed) && !crate::slots::is_literal_word(trimmed) { Some(trimmed) } else { parsed.and_then(crate::types::narrowing::bare_name) };
        if let Some(name) = name
            && let Resolution::Found(id) = self.scopes.resolve(scope, name)
        {
            let symbol = self.scopes.symbol(id);
            let node_plane = symbol.types.pos.is_some() || symbol.is_closure || matches!(symbol.types.field, Some(Ty::Record(_)));
            if node_plane {
                if matches!(symbol.kind, SymbolKind::Shape | SymbolKind::Instance | SymbolKind::Movement) {
                    return None;
                }
                let position = symbol.types.pos.clone().or_else(|| match &symbol.types.field {
                    Some(Ty::Record(Some(p))) => Some((**p).clone()),
                    _ => None,
                });
                if matches!(position, Some(Position::Closure(_) | Position::Meta { .. })) {
                    return None;
                }
                let plural = symbol.types.plural.is_some();
                return Some(Reference { position, sequenced: (!plural).then_some(Arrival) });
            }
        }
        if parsed.is_some_and(aggregated_bare_path) {
            let selected = record_in(ty).flatten();
            let position = match selected {
                Some(Position::MaybeEmpty(of)) => Some(*of),
                other => other,
            };
            return Some(Reference { position, sequenced: Some(Arrival) });
        }
        let Some(held) = record_in(ty) else {
            // A union whose every member is a record (`COALESCE(a, b)`, a call
            // that returns one of two) is ONE record: an edge to whichever it
            // is, at the members' position when they agree. A receipt's tuple
            // types a record slot as untyped, so its type shows no record
            // while what it may hold is records alone.
            let records = if ty.is_none_or(|ty| matches!(strip_absent(ty), Ty::Tuple { .. })) { crate::types::field::records_alone(may_hold) } else { None };
            let positions: Vec<Option<&Position>> = records
                .as_ref()?
                .iter()
                .map(|record| match record {
                    Ty::Record(position) => position.as_deref(),
                    _ => None,
                })
                .collect();
            // A connection is no record to point at (as a bare one is not).
            if positions.iter().any(|p| matches!(p, Some(Position::Meta { .. } | Position::Closure(_)))) {
                return None;
            }
            let first = positions[0];
            let agree = first.is_some_and(|first| positions.iter().all(|p| p.is_some_and(|p| crate::types::position::same_starting_point(p, first))));
            return Some(Reference { position: if agree { first.cloned() } else { None }, sequenced: Some(Arrival) });
        };
        let unordered = matches!(ty.map(strip_absent), Some(Ty::List { unordered: true, .. }));
        Some(Reference { position: held, sequenced: (!unordered).then_some(Arrival) })
    }

    /// `checkGraphReferenceFits`: do the records a reference entry holds carry
    /// what the shape's child node needs?
    fn check_graph_reference_fits(&mut self, name: &str, records: &Position, required: &Required, span: Span) {
        let Some(misfit) = surface_misfit(record_surface(records).as_ref(), &required.instance, &required.position, MisfitOptions { absent_may_be_missing: true }) else { return };
        self.report(
            codes::GRAPH_REFERENCE_SHAPE,
            format!(
                "'{name}' holds the records themselves, and {} doesn't fit them: {misfit} — copy the fields it needs with a body ('{name}: … -> {{ field: x.Field }}')",
                describe_shape_node(&required.position)
            ),
            span,
        );
    }
}

impl Checker<'_> {
    /// `reportUndeclaredLocalEdge`: a local node's edges are exactly what declared it.
    pub fn report_undeclared_local_edge(&mut self, from: &LocalNode, edge: &str, span: Span, subject: Option<&str>) {
        let declared: Vec<&str> = from.edges.iter().flat_map(|e| e.keys()).map(String::as_str).collect();
        let subject = subject.map_or_else(|| from.label.clone(), |s| format!("'{s}'"));
        let has = if declared.is_empty() {
            format!(" — declare it where the node is built ('{edge}: <SomeNode>' or '{edge}: <source-[:Edge]->>')")
        } else {
            format!(" — it has: {}", declared.join(", "))
        };
        self.report(codes::NODE_EDGE_UNDECLARED, format!("{subject} declares no edge '{edge}'{has}"), span);
    }

    /// `checkLocalLink`: `link sent -[:messages]-> one` onto a node this run
    /// built — appended to an edge the literal declared, and judged by
    /// structure where the edge's landings are a declared node's (or the
    /// record linked is itself a node a construct built).
    pub fn check_local_link(&mut self, link: &movement_parser::ast::LinkExpression, to: &str, from: &LocalNode, scope: ScopeId) {
        let Some(edge) = from.edges.as_ref().and_then(|e| e.get(&link.edge)) else {
            self.report_undeclared_local_edge(from, &link.edge, link.span, Some(&link.from));
            return;
        };
        if edge.deferred {
            self.report(
                codes::NODE_EDGE_DEFERRED,
                format!(
                    "'{e}' is a lazy entry — its landings come from a walk that runs again at every read, so an appended one would be gone by the next. Declare a separate edge for what this run writes ('{e}Written: <source-[:Edge]->>')",
                    e = link.edge
                ),
                link.span,
            );
            return;
        }
        let to_type = match self.scopes.resolve(scope, to) {
            Resolution::Found(id) => {
                let types = &self.scopes.symbol(id).types;
                types.pos.clone().or_else(|| match &types.field {
                    Some(Ty::Record(Some(p))) => Some((**p).clone()),
                    _ => None,
                })
            }
            _ => None,
        };
        let (Some(to_type), Some(target)) = (to_type, edge.target.as_ref()) else { return };
        let local_to = matches!(to_type, Position::Local(_));
        if (edge.structural || local_to)
            && let Some(misfit) = structural_misfit(&to_type, target)
        {
            self.report(codes::NODE_LINK_SHAPE, format!("'{}' lands on {}, and {misfit}", link.edge, describe_position(target)), link.span);
            return;
        }
        if !edge.structural && !local_to && positions_match(&to_type, target) == Some(false) {
            self.report(
                codes::NODE_LINK_SHAPE,
                format!("'{}' lands on {}, but '{to}' is {}", link.edge, describe_position(target), describe_position(&to_type)),
                link.span,
            );
        }
    }
}

/// `declaredParamMisfit`: what a record lacks that a declared-node parameter needs.
pub(crate) fn declared_param_misfit(arg: &Position, param: &crate::types::position::RecordPosition) -> Option<String> {
    let options = MisfitOptions { absent_may_be_missing: false };
    let required = &param.instance;
    match arg {
        Position::Union(u) => {
            for variant in &u.variants {
                let surface = crate::types::declared::schema_surface(&u.instance, variant);
                if let Some(misfit) = surface_misfit(surface.as_ref(), required, &param.position, options) {
                    let shown = crate::types::position::display_name_of(&u.instance, variant);
                    return Some(format!("{shown}, one of what this argument may be, does not fit: {misfit}"));
                }
            }
            None
        }
        Position::OneOf(members) => members.iter().find_map(|member| {
            declared_param_misfit(member, param).map(|misfit| format!("{}, one of what this argument may be, does not fit: {misfit}", describe_position(member)))
        }),
        Position::Meta { .. } | Position::Closure(_) => Some(format!("this argument is {}, not a record", describe_position(arg))),
        _ => surface_misfit(record_surface(arg).as_ref(), required, &param.position, options),
    }
}

/// What a graph literal's spread supplies: its keys on the two planes.
struct SpreadKeys {
    reads: IndexMap<String, Option<Ty>>,
    edges: IndexMap<String, LocalEdge>,
    may_be_absent: bool,
}

/// `nestedMapKeys`: the keys a nested map (or a list of them) holds.
fn nested_map_keys(ty: &Ty) -> Option<IndexMap<String, Option<Ty>>> {
    match strip_absent(ty) {
        Ty::Dict { shape, .. } => shape.as_ref().map(|s| s.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
        Ty::List { of, .. } => nested_map_keys(of),
        Ty::Tuple { of, rest } => {
            let members: Vec<Option<&Ty>> = of.iter().map(Option::as_ref).chain(rest.as_ref().map(|r| r.of.as_deref())).collect();
            let keyed: Vec<Option<IndexMap<String, Option<Ty>>>> = members.iter().map(|m| m.and_then(nested_map_keys)).collect();
            let (first, others) = keyed.split_first()?;
            let first = first.as_ref()?;
            if others.iter().any(Option::is_none) {
                return None;
            }
            let mut common = IndexMap::new();
            for (key, key_type) in first {
                let found: Vec<Option<&Option<Ty>>> = others.iter().map(|o| o.as_ref().and_then(|o| o.get(key))).collect();
                if found.iter().any(Option::is_none) {
                    continue;
                }
                let agreed = found.iter().all(|o| matches!((o, key_type), (Some(Some(other)), Some(mine)) if field_type_equals(other, mine)));
                common.insert(key.clone(), if agreed { key_type.clone() } else { None });
            }
            Some(common)
        }
        _ => None,
    }
}

/// `mayHoldMap`.
fn may_hold_map(ty: &Ty) -> bool {
    match strip_absent(ty) {
        Ty::Json | Ty::Dict { .. } => true,
        Ty::List { of, .. } => may_hold_map(of),
        Ty::Tuple { of, rest } => of.iter().flatten().chain(rest.as_ref().and_then(|r| r.of.as_deref())).any(may_hold_map),
        _ => false,
    }
}

impl Checker<'_> {
    /// The spreads written before entry `index` of a graph body, applied in
    /// order: a later member wins, and a key written before a spread that
    /// always supplies it is overwritten (MAP_KEY_OVERWRITTEN).
    #[allow(clippy::too_many_arguments)]
    fn apply_graph_spreads(
        &mut self,
        literal: &NodeLiteral,
        spreads: &[movement_parser::ast::MapSpread],
        index: usize,
        scope: ScopeId,
        required: Option<&Required>,
        reads: &mut IndexMap<String, Option<Ty>>,
        edges: &mut IndexMap<String, LocalEdge>,
        opaque: &mut bool,
    ) {
        for spread in spreads.iter().filter(|s| s.after == index) {
            let earlier: Vec<&str> = literal.entries[..index].iter().map(|e| entry_name(e).0).collect();
            let written: Vec<&str> = literal.entries[index..].iter().map(|e| entry_name(e).0).collect();
            let Some(keys) = self.check_graph_spread(spread, scope, required, &written, &earlier) else {
                *opaque = true;
                continue;
            };
            let names: Vec<String> = keys.reads.keys().chain(keys.edges.keys()).cloned().collect();
            for name in names {
                if !keys.may_be_absent && earlier.contains(&name.as_str()) {
                    self.report(
                        codes::MAP_KEY_OVERWRITTEN,
                        format!(
                            "'{name}' is written before '...{}', which always has '{name}', so the spread overwrites it — move '{name}: …' after the spread to override it, or drop it",
                            spread.source
                        ),
                        spread.span,
                    );
                }
                let held = reads.contains_key(&name) || edges.contains_key(&name);
                if keys.may_be_absent && held {
                    if let (Some(Some(before)), Some(Some(ty))) = (reads.get(&name), keys.reads.get(&name)) {
                        let merged = crate::types::field::value_union(&[before.clone(), strip_absent(ty).clone()]);
                        reads.insert(name.clone(), merged);
                    }
                    continue;
                }
                reads.shift_remove(&name);
                edges.shift_remove(&name);
                if let Some(ty) = keys.reads.get(&name) {
                    reads.insert(name.clone(), ty.clone());
                } else if let Some(edge) = keys.edges.get(&name) {
                    edges.insert(name.clone(), edge.clone());
                }
            }
        }
    }

    /// `checkGraphSpread`: what `...v` supplies, key by key — `None` when its
    /// keys can't be named here. A value this checker cannot type is taken
    /// as such a spread rather than refused.
    fn check_graph_spread(&mut self, spread: &movement_parser::ast::MapSpread, scope: ScopeId, required: Option<&Required>, written: &[&str], earlier: &[&str]) -> Option<SpreadKeys> {
        let root = spread.path.as_ref().map_or(spread.source.as_str(), |p| p.root.as_str());
        let id = self.resolve_name(root, spread.span, scope)?;
        // `...held.k`: the value the path reads, as a binding of it would hold
        // it (`spreadSourceSymbol`).
        let symbol = match &spread.path {
            None => self.scopes.symbol(id).clone(),
            Some(_) => {
                let slot = movement_parser::ast::ExprSlot::plain(spread.source.clone(), spread.span);
                let field = self.type_of_slot(&slot, scope).and_then(|(_, ty, _)| ty);
                crate::scope::Symbol { kind: crate::scope::SymbolKind::Binding, types: crate::types::scope_env::SymbolTypes { field, ..Default::default() }, ..self.scopes.symbol(id).clone() }
            }
        };
        let record = match &symbol.types.pos {
            Some(Position::Meta { .. } | Position::Closure(_)) => None,
            Some(Position::MaybeEmpty(of)) => Some((Some((**of).clone()), true)),
            Some(other) if symbol.types.plural.is_none() => Some((Some(other.clone()), false)),
            Some(_) => return None,
            None => match symbol.types.field.as_ref() {
                Some(held) => match strip_absent(held) {
                    Ty::Record(position) => Some((position.as_deref().cloned(), is_maybe_absent(Some(held)))),
                    _ => None,
                },
                None => None,
            },
        };
        if let Some((position, may_be_absent)) = record {
            let mut keys = self.check_graph_record_spread(spread, position.as_ref(), may_be_absent, required, written, earlier)?;
            keys.may_be_absent = may_be_absent;
            return Some(keys);
        }
        let value = if symbol.types.pos.is_none() { symbol.types.field.clone() } else { None };
        let value = value?;
        let map = strip_absent(&value).clone();
        if !matches!(map, Ty::Json | Ty::Dict { .. }) {
            self.report(
                codes::GRAPH_SPREAD_NOT_MAP,
                format!(
                    "'...{}' copies a map's keys or a record's fields into the graph, and '{}' is {} — spread a map (plugin output, JSON, '{{ … }}') or one record, or write the fields one by one",
                    spread.source,
                    spread.source,
                    spell_type(&map)
                ),
                spread.span,
            );
            return None;
        }
        let may_be_absent = is_maybe_absent(Some(&value));
        let keys: Option<IndexMap<String, Option<Ty>>> = match &map {
            Ty::Dict { shape: Some(shape), .. } => Some(
                shape
                    .iter()
                    .map(|(k, v)| (k.clone(), if may_be_absent { v.clone().map(crate::types::field::maybe_absent) } else { v.clone() }))
                    .collect(),
            ),
            _ => None,
        };
        if keys.is_none() && required.is_none() {
            self.report(
                codes::GRAPH_SPREAD_UNTYPED,
                format!(
                    "nothing says which keys '{s}' holds, so nothing could say what this graph holds — give the graph a shape ('graph<Shape> {{ ...{s} }}'), and it is checked against the shape when it is built",
                    s = spread.source
                ),
                spread.span,
            );
            return None;
        }
        self.refuse_record_in_graph_spread(spread, symbol.types.may_hold.as_ref(), &value);
        let keys = keys?;
        let (reads, edges) = self.check_spread_keys(&keys, required, spread, written, earlier);
        Some(SpreadKeys { reads, edges, may_be_absent })
    }

    /// `refuseRecordInGraphSpread`: a map spread into a graph copies values
    /// and maps; a record under any key, at any depth or in any arm, is
    /// neither (the engine refuses it when the graph is built). A file is a
    /// value a graph field holds.
    fn refuse_record_in_graph_spread(&mut self, spread: &movement_parser::ast::MapSpread, may_hold: Option<&Ty>, value: &Ty) {
        let walk = HeldWalk::files_only();
        let Some(held) = handle_within(Some(value), &walk).or_else(|| handle_within(may_hold, &walk)) else { return };
        let written = if spread.path.is_some() { spread.source.clone() } else { crate::families::names::spell_name(&spread.source) };
        let place = place_in_input(&written, &held, &spell_type(&held.handle));
        // The entry the record would be written as: the key it sits under —
        // in a list, the list's key, holding the records as a list.
        let last_key = held.steps.iter().rposition(|step| matches!(step, HeldStep::Key(_)));
        let entry_name = match last_key.map(|i| &held.steps[i]) {
            Some(HeldStep::Key(key)) => key.as_str(),
            _ => "name",
        };
        let in_list = last_key.map_or(!held.steps.is_empty(), |i| i + 1 < held.steps.len());
        let as_entry = |value: &str| format!("'{entry_name}: {}'", if in_list { format!("[{value}, …]") } else { value.to_string() });
        let field_off = if last_key.is_some() { as_entry("r.`Name`") } else { "'r.`Name`'".to_string() };
        self.report(
            codes::GRAPH_SPREAD_RECORD,
            format!(
                "'...{written}' copies a map's values and maps into the graph, and {place} — a record, not a value. Write a field off it ({field_off}), or write the record into the graph as an entry of its own ({})",
                as_entry("r")
            ),
            spread.span,
        );
    }

    /// `refuseRecordInGraphEntry`: a graph entry that is not a reference but
    /// may hold a record — in an operator's arm or inside a value — is a field
    /// holding the record, which the graph cannot hold. A file passes.
    fn refuse_record_in_graph_entry(&mut self, name: &str, raw: &str, span: Span, ty: Option<&Ty>, may_hold: Option<&Ty>) {
        let walk = HeldWalk::files_only();
        let Some(held) = handle_within(ty, &walk).or_else(|| handle_within(may_hold, &walk)) else { return };
        let written = raw.trim();
        let position = match strip_absent(&held.handle) {
            Ty::Record(position) => position.as_deref(),
            _ => None,
        };
        if let Some(position @ Position::Meta { .. }) = position {
            // A connection stands for a whole system: no field holds one.
            self.report(
                codes::GRAPH_ENTRY_RECORD,
                format!(
                    "'{name}' is a field, and {} — a connection, not a value a field holds. Write a record read through it, or the fields you want ('{name}: r.`Name`')",
                    place_in_input(written, &held, &describe_position(position))
                ),
                span,
            );
            return;
        }
        let place = place_in_input(written, &held, &spell_type(&held.handle));
        // The entry made the record alone holds it as a reference: the value
        // itself when it is the record, or a slot of it.
        let only = match held.steps.as_slice() {
            [HeldStep::Slot(index)] if crate::slots::is_bare_ident(written) => Some(self.code(&format!("AT({written}, {index})"))),
            [] => Some("r".to_string()),
            _ => None,
        };
        let alone = match only {
            Some(only) if only != written => format!(", or make the entry the record alone ('{name}: {only}'), which holds it as a reference"),
            _ => String::new(),
        };
        self.report(
            codes::GRAPH_ENTRY_RECORD,
            format!("'{name}' is a field, and {place} — a record, not a value a field holds. Write a field off the record ('{name}: r.`Name`'){alone}"),
            span,
        );
    }

    /// `checkGraphRecordSpread`: `...r` of one record — its fields copied.
    fn check_graph_record_spread(
        &mut self,
        spread: &movement_parser::ast::MapSpread,
        position: Option<&Position>,
        may_be_absent: bool,
        required: Option<&Required>,
        written: &[&str],
        earlier: &[&str],
    ) -> Option<SpreadKeys> {
        let absent = |ty: Option<Ty>| if may_be_absent { ty.map(crate::types::field::maybe_absent) } else { ty };
        let supplied = position.and_then(record_surface);
        let Some(supplied) = supplied else {
            if let Some(required) = required {
                self.stamp(spread.span, crate::answer::StampKind::Copy(copy_plan_of(&required.instance.schema, &required.position, &[])));
            } else {
                self.report(
                    codes::GRAPH_SPREAD_UNTYPED,
                    format!(
                        "nothing says which fields '{s}' has, so nothing could say what this graph holds — give the graph a shape ('graph<Shape> {{ ...{s} }}'), and it is checked against the shape when it is built",
                        s = spread.source
                    ),
                    spread.span,
                );
            }
            return None;
        };
        let Some(required) = required else {
            let fields: Vec<&String> = supplied.properties.iter().map(|(k, _)| k).collect();
            self.stamp(spread.span, crate::answer::StampKind::Copy(serde_json::json!({ "fields": fields, "edges": {} })));
            let reads = supplied.properties.iter().map(|(k, v)| (k.clone(), absent(v.clone()))).collect();
            return Some(SpreadKeys { reads, edges: IndexMap::new(), may_be_absent });
        };
        let declared = required.declared().cloned();
        let mut reads = IndexMap::new();
        let mut edges = IndexMap::new();
        let mut plan_fields: Vec<String> = Vec::new();
        let mut plan_edges = serde_json::Map::new();
        for name in declared.iter().flat_map(|d| d.properties.keys()) {
            let Some((_, ty)) = supplied.properties.iter().find(|(k, _)| k == name) else { continue };
            let ty = absent(ty.clone());
            if !written.contains(&name.as_str()) {
                let held = if earlier.contains(&name.as_str()) { ty.as_ref().map(|t| strip_absent(t).clone()) } else { ty.clone() };
                self.check_graph_field(required, GraphField { name, have: held.as_ref(), span: spread.span, via: Some(&spread.source), written: None });
            }
            reads.insert(name.clone(), ty);
            plan_fields.push(name.clone());
        }
        let follows_edges = !matches!(position, Some(Position::Handle(_)));
        for (name, edge) in declared.iter().flat_map(|d| d.edges.iter()) {
            if !follows_edges || written.contains(&name.as_str()) {
                continue;
            }
            let Some((_, landing)) = supplied.edges.iter().find(|(k, _)| k == name) else { continue };
            let landed = landing.as_ref().and_then(|thunk| thunk());
            if let Some(misfit) = surface_misfit(landed.as_ref(), &required.instance, &edge.target, MisfitOptions { absent_may_be_missing: true }) {
                self.report(
                    codes::GRAPH_COPY_SHAPE,
                    format!(
                        "'...{s}' copies its '{name}' records, and {} doesn't fit them: {misfit} — write '{name}' after the spread with a body ('{name}: {s}-[x:{name}]-> {{ field: x.Field }}')",
                        describe_shape_node(&edge.target),
                        s = spread.source
                    ),
                    spread.span,
                );
            }
            plan_edges.insert(name.clone(), copy_plan_of(&required.instance.schema, &edge.target, &[]));
            edges.insert(name.clone(), local_edge(name, None));
        }
        self.stamp(spread.span, crate::answer::StampKind::Copy(serde_json::json!({ "fields": plan_fields, "edges": plan_edges })));
        Some(SpreadKeys { reads, edges, may_be_absent })
    }

    /// `checkSpreadKeys`: a known map's keys, read as a graph body.
    fn check_spread_keys(
        &mut self,
        keys: &IndexMap<String, Option<Ty>>,
        required: Option<&Required>,
        spread: &movement_parser::ast::MapSpread,
        written: &[&str],
        earlier: &[&str],
    ) -> (IndexMap<String, Option<Ty>>, IndexMap<String, LocalEdge>) {
        let declared = required.and_then(Required::declared).cloned();
        let mut reads = IndexMap::new();
        let mut edges = IndexMap::new();
        for (key, value_type) in keys {
            let nested = value_type.as_ref().and_then(nested_map_keys);
            let as_child = match &declared {
                Some(d) => d.edges.contains_key(key),
                None => nested.is_some(),
            };
            if !as_child {
                if declared.is_none() && value_type.as_ref().is_some_and(may_hold_map) {
                    self.report(
                        codes::GRAPH_SPREAD_UNTYPED,
                        format!(
                            "'{s}.{key}' may hold a nested map, and without a shape nothing says whether that is a child node or a value — give the graph a shape ('graph<Shape> {{ ...{s} }}')",
                            s = spread.source
                        ),
                        spread.span,
                    );
                }
                if let (Some(required), Some(d), Some(ty)) = (required, &declared, value_type)
                    && d.properties.contains_key(key)
                    && !written.contains(&key.as_str())
                {
                    let held = if earlier.contains(&key.as_str()) { strip_absent(ty).clone() } else { ty.clone() };
                    self.check_graph_field(required, GraphField { name: key, have: Some(&held), span: spread.span, via: Some(&spread.source), written: None });
                }
                reads.insert(key.clone(), value_type.clone());
                continue;
            }
            let child = match (required, &declared) {
                (Some(required), Some(d)) => d.edges.get(key).map(|e| required.at(&e.target)),
                _ => None,
            };
            let Some(nested) = nested else {
                if let Some(ty) = value_type
                    && !may_hold_map(ty)
                {
                    let shape = describe_shape_node(required.map_or("", |r| r.position.as_str()));
                    self.report(
                        codes::GRAPH_ENTRY_KIND,
                        format!("'{}.{key}' is {}, and `{key}` is a child node of {shape} — it needs a map, or a list of maps", spread.source, spell_type(ty)),
                        spread.span,
                    );
                }
                edges.insert(key.clone(), local_edge(key, None));
                continue;
            };
            let (landing_reads, landing_edges) = self.check_spread_keys(&nested, child.as_ref(), spread, &[], &[]);
            if let Some(child) = &child {
                self.report_missing_graph_fields(child, &landing_reads, spread.span);
            }
            let landing = LocalNode { label: format!("a '{key}' landing"), reads: landing_reads, edges: Some(landing_edges), run_built: None, extracted: None };
            edges.insert(key.clone(), local_edge(key, Some(Position::Local(landing))));
        }
        (reads, edges)
    }
}

/// Whether a head's last hop sorts its landings (`ORDER BY` on the edge).
fn last_hop_ordered(head: &movement_parser::ast::PathHead) -> bool {
    use movement_parser::lowering::expression::TraversalStep;
    let probe = format!("x{}.`__movement_head_probe__`", head.hops_raw);
    let Ok(Expression::Traverse { steps, .. }) = crate::slots::expression_of_text(&probe) else { return false };
    matches!(steps.last(), Some(TraversalStep::Edge(edge)) if edge.cardinality.as_ref().is_some_and(|c| c.order_by.is_some()))
}

/// `placeInInput`: where a held object sits in an input as written — the
/// input itself, a path under a name, or a path inside a written value.
pub(crate) fn place_in_input(written: &str, held: &HeldHandle, kind: &str) -> String {
    let steps = crate::types::field::spell_held_steps(&held.steps);
    let verb = if held.may { "may be" } else { "is" };
    if steps.is_empty() {
        return format!("'{written}' {verb} {kind}");
    }
    if crate::slots::is_bare_ident(written) {
        format!("'{written}{steps}' {verb} {kind}")
    } else {
        format!("'{written}' {} {kind} at '{steps}'", if held.may { "may hold" } else { "holds" })
    }
}
