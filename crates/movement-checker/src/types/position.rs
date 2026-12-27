//! Positions (`PositionTypeRef` in checker/typing.ts): where a record handle
//! stands — a system's own meta position, one record type of an instance, a
//! union of them, a write handle, an extracted node, a closure, a node a
//! construct mints, or one of those that may be empty. The arrow plane.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use indexmap::IndexMap;
use movement_parser::catalog::types::{EdgeSchema, InstanceSchema, JsMap, PositionSchema, SchemaFieldType, WritableRootSchema};
use movement_parser::catalog::written_type::string_literal;

use super::field::{Ty, field_type_equals, maybe_absent, strip_absent, is_maybe_absent};
use crate::families::names::spell_name;

/// `InstanceRef`: one constructed instance. Two refs are the same instance
/// when they are the same `Rc`, or when both are constructions of one system
/// address (the TypeScript's `token`).
#[derive(Debug)]
pub struct Instance {
    pub name: String,
    /// Shared between instances built from one catalog schema.
    pub schema: Rc<InstanceSchema>,
    /// A node declaration's own (`node X { … }`), belonging to no system:
    /// its records are compared by structure (`isDeclaredNode`). The
    /// declaration's symbol is its identity: settling the declaration at its
    /// statement rebuilds the instance, and the TypeScript patches its schema
    /// in place, so both builds are one declaration (an imported one carries
    /// the library's symbol).
    pub declared: Option<crate::scope::SymbolId>,
    /// The adapter the system was constructed from (none for a node
    /// declaration's own): with a position's name, the type of a record in
    /// every file that connects one.
    pub adapter: Option<String>,
    /// `None` when an argument is not a literal: the construction is then a
    /// system of its own.
    pub address: Option<SystemAddress>,
    /// Empty but for a node declaration's own whose field borrows a record
    /// field's type.
    pub held_from: HeldFrom,
}

/// Where a node declaration's field that borrows a record field's type
/// (`V: <c-[:Deal]->.Value>`) reads the record it holds, by the key of the
/// node's type and the field's name: the instance the borrowed type was
/// declared in, as TypeScript reads a type reference where it was written.
/// A held record is that instance with its position, so it is never copied
/// into the node, where two systems' types of one key would clash.
pub type HeldFrom = BTreeMap<(String, String), InstanceRef>;

/// `SystemAddress`: a constructed system's identity — its adapter, its
/// credential and the values of its literal arguments (by name, sorted; each
/// value as `JSON.stringify` spells it).
#[derive(Debug, Clone)]
pub struct SystemAddress {
    pub adapter: String,
    pub credential: Option<String>,
    pub args: Vec<(String, String)>,
    /// The arguments written in single quotes, which the engine compares as
    /// written (movement-engine `write.rs`, `unquote_construction_arg`
    /// takes off double quotes only). No part of the identity: only the
    /// fire comparison reads it (`families::arg_fit::as_the_engine_addresses`).
    pub single_quoted: Vec<String>,
}

impl PartialEq for SystemAddress {
    fn eq(&self, other: &Self) -> bool {
        (&self.adapter, &self.credential, &self.args) == (&other.adapter, &other.credential, &other.args)
    }
}

impl Eq for SystemAddress {}

pub type InstanceRef = Rc<Instance>;

pub fn same_instance(a: &InstanceRef, b: &InstanceRef) -> bool {
    Rc::ptr_eq(a, b)
        || matches!((&a.address, &b.address), (Some(x), Some(y)) if x == y)
        || matches!((a.declared, b.declared), (Some(x), Some(y)) if x == y)
}

/// `systemDifference`: ` — these are two different systems: …`, naming what
/// differs, when a record of one system is handed where another's is
/// expected; empty when the two are one system or not both instances.
pub fn system_difference(arg: &Position, param: &Position) -> String {
    let (Some(a), Some(b)) = (instance_of_position(arg), instance_of_position(param)) else { return String::new() };
    if same_instance(a, b) {
        return String::new();
    }
    match (&a.address, &b.address) {
        (Some(x), Some(y)) => {
            if x.adapter != y.adapter {
                return format!(" — these are two different systems: one is {}, the other {}", y.adapter, x.adapter);
            }
            if x.credential != y.credential {
                return format!(
                    " — these are two different systems: one is reached with the credential '{}', the other with '{}'",
                    y.credential.as_deref().unwrap_or("(none)"),
                    x.credential.as_deref().unwrap_or("(none)")
                );
            }
            let value_of = |address: &SystemAddress, name: &str| {
                address.args.iter().find(|(n, _)| n == name).map_or("(not given)".to_string(), |(_, v)| v.clone())
            };
            let mut names: Vec<&str> = Vec::new();
            for (name, _) in x.args.iter().chain(&y.args) {
                if !names.contains(&name.as_str()) {
                    names.push(name);
                }
            }
            match names.into_iter().find(|name| value_of(x, name) != value_of(y, name)) {
                Some(differing) => format!(
                    " — these are two different systems: one is constructed with '{differing}: {}', the other with '{differing}: {}'",
                    value_of(y, differing),
                    value_of(x, differing)
                ),
                None => " — these are two different systems".to_string(),
            }
        }
        _ => {
            let unaddressed = [b, a].into_iter().find(|i| i.address.is_none()).expect("one is unaddressed");
            format!(
                " — these are two different systems as far as the checker can tell: '{}' is constructed with an argument that is not a literal, so its address is not known until it runs — write its construction arguments as literals to make it the same system",
                unaddressed.name
            )
        }
    }
}

/// The instance a position names (`'instance' in position`).
pub(crate) fn instance_of_position(position: &Position) -> Option<&InstanceRef> {
    match position {
        Position::Meta { instance } => Some(instance),
        Position::Position(p) => Some(&p.instance),
        Position::Union(u) => Some(&u.instance),
        Position::Handle(h) => Some(&h.instance),
        Position::Extract { .. } | Position::Closure(_) | Position::MaybeEmpty(_) | Position::Local(_) | Position::OneOf(_) => None,
    }
}

/// A type on whichever plane it lives; both absent is untyped.
#[derive(Debug, Clone, Default)]
pub struct PlaneType {
    pub pos: Option<Box<Position>>,
    pub field: Option<Ty>,
}

impl PlaneType {
    /// The same type, absent too: `T | null`, a record's maybe-empty form.
    /// Never nested, so a type that says so already is unchanged.
    pub fn or_absent(self) -> PlaneType {
        PlaneType {
            field: self.field.map(|field| if matches!(field, Ty::Absent) { field } else { maybe_absent(field) }),
            pos: self.pos.map(|pos| match *pos {
                Position::MaybeEmpty(of) => Box::new(Position::MaybeEmpty(of)),
                pos => Box::new(Position::MaybeEmpty(Box::new(pos))),
            }),
        }
    }

    /// The type with its absence taken off: what a value handed in its place is.
    pub fn present(&self) -> PlaneType {
        PlaneType {
            field: self.field.as_ref().map(|field| strip_absent(field).clone()),
            pos: self.pos.as_deref().map(|pos| match pos {
                Position::MaybeEmpty(of) => of.clone(),
                pos => Box::new(pos.clone()),
            }),
        }
    }
}

/// `ReturnShape`: whether a body hands anything back, and what.
#[derive(Debug, Clone, Default)]
pub struct ReturnShape {
    pub returns: bool,
    pub plane: PlaneType,
    /// What the value may hold where its type cannot say (a walk input).
    pub may_hold: Option<Ty>,
}

#[derive(Debug, Clone)]
pub struct ClosureParam {
    pub name: String,
    pub plane: PlaneType,
    /// The type as its declaration writes it, where one does: a refusal
    /// names its remedies in the author's own spelling.
    pub written: Option<movement_parser::ast::ParamTypeRef>,
    /// A call may leave it out (`o?: <T>`, the last parameter alone).
    pub optional: bool,
}

impl ClosureParam {
    /// `param` as its declaration writes it, typed `plane`. One a call may
    /// leave out may be absent, as `o: <T | null>` may: TypeScript's `o?: T`.
    pub fn of(param: &movement_parser::ast::MovementParam, plane: PlaneType) -> Self {
        ClosureParam::declared(&param.name, plane, param.type_.clone(), param.optional)
    }

    /// A parameter no program text writes (a plugin's, read off what its
    /// module declares), by the same rule: one a call may leave out may be absent.
    pub fn declared(name: &str, plane: PlaneType, written: Option<movement_parser::ast::ParamTypeRef>, optional: bool) -> Self {
        let plane = if optional { plane.or_absent() } else { plane };
        ClosureParam { name: name.to_string(), plane, written, optional }
    }
}

/// How many arguments a call of these parameters may hand: every one but an
/// optional last.
pub fn arity_of(optional: impl IntoIterator<Item = bool>) -> std::ops::RangeInclusive<usize> {
    let (mut required, mut total) = (0, 0);
    for optional in optional {
        total += 1;
        required += usize::from(!optional);
    }
    required..=total
}

/// The parameters of a written function, closure or function type, counted.
pub fn written_arity(params: &[movement_parser::ast::MovementParam]) -> std::ops::RangeInclusive<usize> {
    arity_of(params.iter().map(|p| p.optional))
}

/// Where a closure is written: a span is a place only within its file, and
/// a library's text has spans of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct WrittenAt {
    /// The library it is written in; none for the program checked.
    pub file: Option<Rc<str>>,
    pub span: movement_parser::ast::Span,
}

/// Where a closure's body is: what makes two reads of it one closure.
#[derive(Debug, Clone)]
pub enum ClosureOrigin {
    /// Written at a place (a closure, or a function declared with a name):
    /// one closure however often it is read.
    Written(WrittenAt),
    /// Typed by an annotation, or a function whose library text is not known.
    Typed,
    /// A plugin: a function whose body a module provides, known by its
    /// catalog name, doing what it declares. Its arguments cross to the
    /// module as values (`Checker::settle_at_the_wire`).
    Plugin { name: Rc<str>, effects: Option<movement_parser::catalog::types::DeclaredEffectRow> },
}

impl ClosureOrigin {
    pub fn written_at(&self) -> Option<&WrittenAt> {
        match self {
            ClosureOrigin::Written(at) => Some(at),
            ClosureOrigin::Typed | ClosureOrigin::Plugin { .. } => None,
        }
    }

    /// Whether a call hands its arguments to a module.
    pub fn crosses_to_a_module(&self) -> bool {
        matches!(self, ClosureOrigin::Plugin { .. })
    }

    fn same(&self, other: &ClosureOrigin) -> bool {
        match (self, other) {
            (ClosureOrigin::Written(a), ClosureOrigin::Written(b)) => a == b,
            (ClosureOrigin::Plugin { name: a, .. }, ClosureOrigin::Plugin { name: b, .. }) => a == b,
            _ => false,
        }
    }
}

/// A closure's signature. Its effect row (`effects`) is the calls family's to add.
#[derive(Debug, Clone)]
pub struct ClosureType {
    pub label: String,
    pub params: Vec<ClosureParam>,
    pub returns: ReturnShape,
    pub origin: ClosureOrigin,
    /// The closures one of several closures stands for (`closureCandidates`);
    /// empty for a single closure.
    pub candidates: Vec<ClosureType>,
}

impl ClosureType {
    pub fn new(label: impl Into<String>, params: Vec<ClosureParam>, returns: ReturnShape, origin: ClosureOrigin) -> Self {
        ClosureType { label: label.into(), params, returns, origin, candidates: Vec::new() }
    }

    /// How many of its parameters a call must hand.
    pub fn required(&self) -> usize {
        *self.arity().start()
    }

    /// How many arguments a call may hand.
    pub fn arity(&self) -> std::ops::RangeInclusive<usize> {
        arity_of(self.params.iter().map(|p| p.optional))
    }

    /// `candidatesOf`: the closures a call of this one may run.
    pub fn candidates(&self) -> Vec<&ClosureType> {
        if self.candidates.is_empty() { vec![self] } else { self.candidates.iter().collect() }
    }

    fn same_closure(&self, other: &ClosureType) -> bool {
        self.origin.same(&other.origin)
    }
}

/// `oneOfClosures`: several closures any one of which a value may be — a
/// list's members, a body whose returns hand back different closures.
/// Calling it is calling any of them, as TypeScript calls a union of function
/// types: its value is the union of what they return, and a call is held to
/// every candidate's parameters (the ones it carries are the first's, as a
/// placeholder).
pub fn one_of_closures(closures: &[ClosureType]) -> ClosureType {
    let mut flat: Vec<ClosureType> = Vec::new();
    for closure in closures {
        for candidate in closure.candidates() {
            if !flat.iter().any(|seen| seen.same_closure(candidate)) {
                flat.push(candidate.clone());
            }
        }
    }
    if flat.len() == 1 {
        return flat.pop().expect("one closure");
    }
    let first = &flat[0];
    let returns: Vec<ReturnShape> = flat.iter().map(|c| c.returns.clone()).collect();
    let mut merged = ClosureType::new("one of several closures", first.params.clone(), union_returns(&returns), ClosureOrigin::Typed);
    merged.candidates = flat;
    merged
}

/// `unionReturns`: what calling one of several closures hands back —
/// TypeScript's union of their return types. A type all of them agree on is
/// the call's type; records alone are their union; anything else has no one
/// type, and what it may hold travels as `may_hold`.
pub fn union_returns(shapes: &[ReturnShape]) -> ReturnShape {
    let returning: Vec<&ReturnShape> = shapes.iter().filter(|shape| shape.returns).collect();
    let Some(first) = returning.first() else { return ReturnShape::default() };
    let only_position = |shape: &ReturnShape| shape.plane.field.is_none() && shape.may_hold.is_none() && shape.plane.pos.is_some();
    if returning.iter().all(|shape| {
        only_position(shape)
            && field_type_equals(&Ty::record(shape.plane.pos.as_deref().cloned()), &Ty::record(first.plane.pos.as_deref().cloned()))
    }) {
        return ReturnShape { returns: true, plane: PlaneType { pos: first.plane.pos.clone(), field: None }, may_hold: None };
    }
    let mut arms: Vec<Ty> = Vec::new();
    fn add(arm: &Ty, arms: &mut Vec<Ty>) {
        if let Ty::Union(members) = arm {
            members.iter().for_each(|m| add(m, arms));
            return;
        }
        if !arms.iter().any(|seen| field_type_equals(seen, arm)) {
            arms.push(arm.clone());
        }
    }
    let mut unknown = false;
    for shape in &returning {
        let arm = shape.may_hold.clone().or_else(|| shape.plane.field.clone()).or_else(|| super::field::record_value_of(shape.plane.pos.as_deref()));
        match arm {
            Some(arm) => add(&arm, &mut arms),
            None => unknown = true,
        }
    }
    let one_arm = arms.len() == 1;
    // Records are what the union rule makes of them, as an IF of them is.
    let records = if arms.len() > 1 { super::unions::one_record_of(&arms) } else { None };
    let union = match arms.len() {
        0 => None,
        1 => arms.pop(),
        _ => Some(Ty::Union(Rc::new(arms))),
    };
    let typed = match &union {
        Some(_) if !unknown && records.is_some() => records,
        Some(union) if !unknown => {
            if one_arm || super::field::records_alone(Some(union)).is_some() {
                Some(union.clone())
            } else if returning.iter().all(|shape| shape.plane.field.as_ref().zip(first.plane.field.as_ref()).is_some_and(|(a, b)| field_type_equals(a, b))) {
                first.plane.field.clone()
            } else {
                None
            }
        }
        _ => None,
    };
    let may_hold = union.filter(|union| super::field::shows_more_handles(union, typed.as_ref()));
    ReturnShape { returns: true, plane: PlaneType { field: typed, pos: None }, may_hold }
}

/// One field of an extracted node (`ExtractFieldInfo`, the part typing reads).
#[derive(Debug, Clone)]
pub struct ExtractField {
    pub explicit: Option<Ty>,
    /// `readsAsPresentText`: an unannotated field reads as present text.
    pub reads_as_present_text: bool,
    /// An annotation was written (`annotationRaw`), resolved or not.
    pub annotated: bool,
    /// The annotation borrows another system's field type
    /// (`<crm-[:companies]->.`stage`>`), which the catalog defines.
    pub borrowed: bool,
    /// Where the field is declared: an annotation's nudges point here.
    pub span: movement_parser::ast::Span,
    /// The targets an annotation was already suggested for (`suggested`), so
    /// repeated writes say it once.
    pub suggested: std::cell::RefCell<std::collections::HashSet<String>>,
}

/// `ExtractNodeType`: a node of an extract result graph.
#[derive(Debug, Clone)]
pub struct ExtractNode {
    pub name: String,
    pub properties: IndexMap<String, ExtractField>,
    pub children: IndexMap<String, Rc<ExtractNode>>,
    /// A node taking a declaration as its shape (`node entry: <Entry>`) whose
    /// declaration is not fully known here (it extends a name only the file
    /// it was imported from binds): everything off it is untyped.
    pub declared: bool,
}

/// `LocalEdge`: an edge of a checker-local node, with its landing.
#[derive(Debug, Clone)]
pub struct LocalEdge {
    pub schema: EdgeSchema,
    /// `None` when the landing could not be typed: the edge is declared, and
    /// walking it is untyped rather than unknown.
    pub target: Option<Position>,
    /// The landing type is a declared node, so landings are compared by
    /// what they offer rather than by system.
    pub structural: bool,
    /// The landings are recomputed at every read (a `lazy` entry's walk):
    /// there is nothing a `link` could append to.
    pub deferred: bool,
    /// A graph literal's edge holding references to real records.
    pub references: bool,
}

#[derive(Debug, Clone)]
pub struct LocalNode {
    pub label: String,
    /// A name present with `None` is a read the construct declared and could not type.
    pub reads: IndexMap<String, Option<Ty>>,
    pub edges: Option<IndexMap<String, LocalEdge>>,
    pub run_built: Option<Box<Position>>,
    pub extracted: Option<IndexMap<String, Ty>>,
}

#[derive(Debug, Clone)]
pub struct RecordPosition {
    pub instance: InstanceRef,
    pub position: String,
    /// The un-narrowed position this one narrows, which a parameter of
    /// that type accepts it as: an event address's event, the type a
    /// hop's WHERE selected a member of, or what the un-narrowed edge
    /// lands on where an edge off a narrowed record lands elsewhere.
    pub narrows: Option<String>,
    pub display: Option<String>,
    /// Fields a guard in scope has proven present.
    pub present: BTreeSet<String>,
    /// The records fields of this one hold, by field, where a guard in scope
    /// narrowed them (`c.Previous.Stage != null` narrows `Previous`'s
    /// `Stage`): what a read past the field reads.
    pub held: BTreeMap<String, Position>,
    pub run_built: bool,
    /// The record is a function's parameter: what its body needs of it is
    /// filed here (`FieldsNeed`).
    pub parameter: Option<NeedRef>,
    /// Fields of this record, or of records past its edges, that a write
    /// types: by the literals it offered (`literalsFrom`), or by the node it
    /// named (`answerShapeFrom`). It is what landed on an edge off that
    /// write's record, or is reached from such a landing.
    pub write_typed: Option<WriteTypedFields>,
    /// The record is one of the landings of an edge walked off a union
    /// whose members' edges land on different record types (`union_walk`).
    pub past_union: Option<Rc<super::union_walk::PastUnion>>,
}

/// Paths from a record to a field (edge names, then the field's), each with
/// the type the write gives the field.
pub type WriteTypedFields = Rc<Vec<(Vec<String>, Ty)>>;

/// A write handle's `WriteTypedFields`, per edge off it that declares some.
pub type AnswerFields = Rc<IndexMap<String, Vec<(Vec<String>, Ty)>>>;

#[derive(Debug, Clone)]
pub struct UnionPosition {
    pub instance: InstanceRef,
    pub union: String,
    pub variants: Vec<String>,
    pub narrows: Option<String>,
    pub display: Option<String>,
    /// The pins an `IS` test narrowed it by, which a further test extends.
    pub address: Option<super::event_address::EventAddress>,
    pub parameter: Option<NeedRef>,
}

#[derive(Debug, Clone)]
pub struct HandlePosition {
    pub instance: InstanceRef,
    /// The type written, when the program can read it back.
    pub position: Option<String>,
    /// The type written, whether or not the program can read it back: a
    /// type it can only write is still a record type, for the waits off it.
    pub written_type: String,
    pub result_shape: IndexMap<String, Ty>,
    pub edges: Option<JsMap<EdgeSchema>>,
    pub generic_landings: Option<IndexMap<String, String>>,
    /// What lands on an edge off the written record takes, field by field,
    /// from the write (`literalsFrom`, `answerShapeFrom`): keyed by edge.
    pub answer_fields: Option<AnswerFields>,
    pub written: bool,
    pub set_fields: Option<BTreeSet<String>>,
    /// The TypeScript's object identity: a handle is a fresh object where a
    /// write or match makes one, and the same object wherever it is passed
    /// on. A clone keeps it; a copy that changes the handle takes a new one.
    pub identity: HandleIdentity,
}

/// What `HandlePosition::of_shape` builds a handle from.
pub struct WriteLanding<'a> {
    pub written_type: &'a str,
    /// The type's write shape, where it has one (`write_shape_of`).
    pub root: Option<&'a WritableRootSchema>,
    /// A write made it; a match or a description only stands there.
    pub written: bool,
}

impl HandlePosition {
    /// Where a write of a type lands: what it can read back and walk on from
    /// is what its write shape says, else what its position declares.
    pub fn of_shape(instance: &InstanceRef, landing: WriteLanding<'_>) -> HandlePosition {
        let WriteLanding { written_type, root, written } = landing;
        let result_shape = match root {
            Some(root) => fields_typed_in(instance, written_type, &root.result_shape),
            None => named_position(&instance.schema, written_type).map(|p| fields_typed_in(instance, written_type, &p.properties)).unwrap_or_default(),
        };
        HandlePosition {
            instance: instance.clone(),
            position: named_position(&instance.schema, written_type).is_some().then(|| written_type.to_string()),
            written_type: written_type.to_string(),
            result_shape,
            edges: root.and_then(|r| r.edges.clone()),
            generic_landings: None,
            answer_fields: None,
            written,
            set_fields: None,
            identity: Default::default(),
        }
    }
}

/// The write shape of a type: a root of the instance's, else one reached along an edge.
pub fn write_shape_of<'s>(schema: &'s InstanceSchema, written_type: &str) -> Option<&'s WritableRootSchema> {
    schema.writable_roots.get(written_type).or_else(|| schema.create_shapes.as_ref().and_then(|shapes| shapes.get(written_type)))
}

/// The fields a record of the type takes when written in place: its create
/// shape, else the shape of a type that may only be updated. Never a
/// question of whether the type may be created; `write_shape_of` answers that.
pub fn update_shape_of<'s>(schema: &'s InstanceSchema, record_type: &str) -> Option<&'s WritableRootSchema> {
    write_shape_of(schema, record_type).or_else(|| schema.update_shapes.as_ref().and_then(|shapes| shapes.get(record_type)))
}

/// See `HandlePosition::identity`.
#[derive(Debug, Clone, Default)]
pub struct HandleIdentity(Rc<()>);

impl HandleIdentity {
    pub fn is(&self, other: &HandleIdentity) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// The TypeScript's `===` on a field type, as far as it differs from
/// `fieldTypeEquals`: one handle passed on, never re-made, is itself.
pub fn same_handle_object(a: &Ty, b: &Ty) -> bool {
    match (a, b) {
        (Ty::Record(Some(a)), Ty::Record(Some(b))) => match (&**a, &**b) {
            (Position::Handle(a), Position::Handle(b)) => a.identity.is(&b.identity),
            _ => false,
        },
        _ => false,
    }
}

#[derive(Debug, Clone)]
pub enum Position {
    Meta { instance: InstanceRef },
    Position(RecordPosition),
    Union(UnionPosition),
    Handle(HandlePosition),
    Extract { node: Rc<ExtractNode>, present: BTreeSet<String> },
    Closure(ClosureType),
    /// A landing that may be empty: a dot read yields `T | absent`.
    MaybeEmpty(Box<Position>),
    Local(LocalNode),
    /// ONE OF several records of different types — TypeScript's `Person |
    /// Company`: an `IF` or a `COALESCE` of them, a function returning
    /// either, a list holding both. It reads, walks and writes only what
    /// EVERY member offers. Built only by `unions::join_positions`, which
    /// keeps it canonical: at least two members, none itself one of these,
    /// none maybe-empty (absence wraps the whole), no two members one type.
    OneOf(Vec<Position>),
}

impl Position {
    pub fn record(instance: InstanceRef, position: impl Into<String>) -> Position {
        Position::Position(RecordPosition {
            instance,
            position: position.into(),
            narrows: None,
            display: None,
            present: BTreeSet::new(),
            held: BTreeMap::new(),
            run_built: false,
            parameter: None,
            write_typed: None,
            past_union: None,
        })
    }

    pub fn is_closure(&self) -> bool {
        matches!(self, Position::Closure(_))
    }
}

/// `positionRefIn`: a name in an instance — a union, or a position.
pub fn position_ref_in(instance: &InstanceRef, name: &str) -> Option<Position> {
    if let Some(variants) = instance.schema.unions.as_ref().and_then(|u| u.get(name)) {
        return Some(Position::Union(UnionPosition {
            instance: instance.clone(),
            union: name.to_string(),
            variants: variants.clone(),
            narrows: None,
            display: None,
            address: None,
            parameter: None,
        }));
    }
    instance.schema.positions.contains_key(name).then(|| Position::record(instance.clone(), name))
}

/// `instanceOfRef`: the graph a position belongs to.
pub fn instance_of_ref(position: Option<&Position>) -> Option<&InstanceRef> {
    match position? {
        Position::Meta { instance } => Some(instance),
        Position::Position(p) => Some(&p.instance),
        Position::Union(u) => Some(&u.instance),
        Position::Handle(h) => Some(&h.instance),
        Position::MaybeEmpty(of) => instance_of_ref(Some(of)),
        // The graph every record it may be is in, where they share one.
        Position::OneOf(members) => {
            let first = instance_of_ref(members.first())?;
            members[1..].iter().all(|m| instance_of_ref(Some(m)).is_some_and(|i| same_instance(i, first))).then_some(first)
        }
        Position::Extract { .. } | Position::Closure(_) | Position::Local(_) => None,
    }
}

/// What a record type's name, as a program writes it, stands for in one
/// connection. A module files each type under its own id; a program writes
/// the name the type shows, as TypeScript reads a bare imported name: one
/// type shows it, and it is that type; two do, and the bare name is an error.
#[derive(Debug, Clone, PartialEq)]
pub enum TypeName {
    /// The key of the one type the name stands for.
    Stands(String),
    Unknown,
    Ambiguous(Ambiguity),
}

/// A name more than one type of a connection shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Ambiguity {
    pub name: String,
    /// The key of each type that shows it.
    pub keys: Vec<String>,
}

impl TypeName {
    pub fn key(self) -> Option<String> {
        match self {
            TypeName::Stands(key) => Some(key),
            TypeName::Unknown | TypeName::Ambiguous(_) => None,
        }
    }
}

/// The one place a written type name becomes a key, given each type's key
/// beside the name it shows. A program spells a type one way, by the name it
/// shows: a key is a module's id, and written out it names nothing.
pub fn type_name_among(name: &str, types: &[(&str, &str)]) -> TypeName {
    let mut showing: Vec<String> = Vec::new();
    for (key, _) in types.iter().filter(|(_, shown)| *shown == name) {
        if !showing.iter().any(|k| k == key) {
            showing.push((*key).to_string());
        }
    }
    match showing.len() {
        0 => TypeName::Unknown,
        1 => TypeName::Stands(showing.remove(0)),
        _ => TypeName::Ambiguous(Ambiguity { name: name.to_string(), keys: showing }),
    }
}

/// The name a type shows, which a program writes for it; a type that shows
/// none is shown by its key. A type only written to has no position, so its
/// write shape says the name.
pub fn shown_name<'s>(schema: &'s InstanceSchema, key: &'s str) -> &'s str {
    let on_position = schema.positions.get(key).and_then(|p| p.display_name.as_deref());
    on_position.or_else(|| update_shape_of(schema, key).and_then(|shape| shape.display_name.as_deref())).unwrap_or(key)
}

/// `type_name_among` over everything a connection's schema holds: its
/// positions, each by the name it shows, and its unions, each by its key
/// (a union is the tool's grouping of an edge's targets, not a module's type).
pub fn type_name_in(schema: &InstanceSchema, name: &str) -> TypeName {
    type_name_among(name, &read_types(schema).collect::<Vec<_>>())
}

/// The type keyed `key`, where a program may name it: never one described
/// only for a record field that holds it (`named_by_programs`).
pub fn named_position<'s>(schema: &'s InstanceSchema, key: &str) -> Option<&'s PositionSchema> {
    schema.positions.get(key).filter(|position| position.named_by_programs())
}

/// Each type a record is read as, by its key beside the name it shows.
fn read_types(schema: &InstanceSchema) -> impl Iterator<Item = (&str, &str)> {
    let unions = schema.unions.iter().flat_map(|u| u.keys()).map(|key| (key.as_str(), key.as_str()));
    let named = schema.positions.iter().filter(|(_, position)| position.named_by_programs());
    unions.chain(named.map(|(key, _)| (key.as_str(), shown_name(schema, key))))
}

/// `type_name_among` over each type only written to (a writable root or an
/// update shape with no position), by the name its write shape carries, else
/// its key.
fn type_name_written_only(schema: &InstanceSchema, name: &str) -> TypeName {
    let shapes = schema.writable_roots.keys().chain(schema.update_shapes.iter().flat_map(|u| u.keys()));
    let written_only: Vec<(&str, &str)> = shapes.filter(|key| named_position(schema, key).is_none()).map(|key| (key.as_str(), shown_name(schema, key))).collect();
    type_name_among(name, &written_only)
}

/// The key of the type a borrowed type's one plain hop named `name` names:
/// what a record type's hop of that name names (`type_landed_by`: the type
/// the name stands for, else what the root collection of that name holds),
/// and only where that names nothing, a type only written to. So a name a
/// read type and a type only written to both show is the read type's, as the
/// record type's. The check and the run read a borrowed type's hop by this
/// one rule.
pub fn type_borrowed_by(schema: &InstanceSchema, name: &str) -> TypeName {
    match type_landed_by(schema, name) {
        TypeName::Unknown => type_name_written_only(schema, name),
        named => named,
    }
}

/// The write shape whose fields a borrowed type reads beside the type's
/// own: its writable root, else its update shape.
pub fn borrowed_write_shape<'s>(schema: &'s InstanceSchema, key: &str) -> Option<&'s WritableRootSchema> {
    schema.writable_roots.get(key).or_else(|| schema.update_shapes.as_ref().and_then(|shapes| shapes.get(key)))
}

/// The type a borrowed type reads off the field `field` of the record type
/// keyed `key`: the write shape's field where it has one, else the read
/// type's. The check and the run read a borrowed field by this one rule.
pub fn borrowed_field_in<'s>(schema: &'s InstanceSchema, key: &str, field: &str) -> Option<&'s SchemaFieldType> {
    let written = borrowed_write_shape(schema, key).and_then(|shape| shape.fields.get(field));
    written.or_else(|| schema.positions.get(key).and_then(|position| position.properties.get(field)))
}

/// The record a borrowed type's one plain hop named `name` names
/// (`type_borrowed_by`): the record `position_named` names, or, where no
/// read type or root collection has the name, a type only written to, by its
/// key, which no walk lands on and which lends its write shape's fields. A
/// name two types show names none; where it is written, the checker says so.
pub fn borrowed_landing(instance: &InstanceRef, name: &str) -> Option<Position> {
    let schema = &instance.schema;
    if type_landed_by(schema, name) != TypeName::Unknown {
        return position_named(instance, name);
    }
    let key = type_name_written_only(schema, name).key()?;
    if schema.positions.contains_key(&key) {
        return None;
    }
    position_ref_in(instance, &key).or_else(|| borrowed_write_shape(schema, &key).is_some().then(|| Position::record(instance.clone(), key)))
}

/// Why a borrowed type's one plain hop names no record: what it has instead,
/// each type a program may name, read or only written to.
pub fn borrow_absence(schema: &InstanceSchema, graph: &str, name: &str) -> String {
    let mut available: Vec<&str> = Vec::new();
    let named = schema.positions.iter().filter(|(_, p)| p.named_by_programs()).map(|(key, _)| key);
    for key in schema.writable_roots.keys().chain(named) {
        let shown = shown_name(schema, key);
        if !available.contains(&shown) {
            available.push(shown);
        }
    }
    let listed = if available.is_empty() { String::new() } else { format!(" — it has: {}", available.join(", ")) };
    format!("'{graph}' has no '{name}' to borrow from (a borrowed type names the record){listed}")
}

/// What a message lists as the types a connection has: each name a program
/// may write, once, in the order `type_name_in` reads them.
pub fn written_type_names(schema: &InstanceSchema) -> Vec<&str> {
    let mut names: Vec<&str> = Vec::new();
    for (_, name) in read_types(schema) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// The name a program writes for the type keyed `key`, where that name
/// stands for it alone: what a fix may offer to write.
pub fn name_written_for<'s>(schema: &'s InstanceSchema, key: &'s str) -> Option<&'s str> {
    let shown = shown_name(schema, key);
    (type_name_in(schema, shown) == TypeName::Stands(key.to_string())).then_some(shown)
}

/// Is a record of the type keyed `record` one of what `written` names? A
/// union is every type it lists, a union's union through the closure, since
/// no record's type is a union's key. The one answer the checker and the
/// engine both give to "is this record of this type".
pub fn is_of(schema: &InstanceSchema, written: &str, record: &str) -> bool {
    let mut pending = vec![written];
    let mut seen = std::collections::HashSet::new();
    while let Some(key) = pending.pop() {
        if key == record {
            return true;
        }
        if seen.insert(key) {
            pending.extend(schema.unions.as_ref().and_then(|unions| unions.get(key)).into_iter().flatten().map(String::as_str));
        }
    }
    false
}

/// `type_name_among` over the types an edge lands on: its target and, where
/// the target is a union, each of its variants. The edge already says which
/// types it can land on, so a name is read there before the whole connection.
pub fn type_name_on_edge(schema: &InstanceSchema, target: &str, name: &str) -> TypeName {
    let variants = schema.unions.as_ref().and_then(|u| u.get(target)).into_iter().flatten().map(String::as_str);
    let types: Vec<(&str, &str)> = std::iter::once(target)
        .chain(variants)
        .map(|key| (key, shown_name(schema, key)))
        .collect();
    type_name_among(name, &types)
}

/// A write's explicit type, as a program writes it along `edge`: read among
/// the types the edge lands on (`type_name_on_edge`); a polymorphic edge
/// that names no union of them leaves the whole connection. The check and
/// the run read it by this one rule.
pub fn written_type_along(schema: &InstanceSchema, edge: &EdgeSchema, name: &str) -> TypeName {
    let enumerates_targets = edge.polymorphic != Some(true) || schema.unions.as_ref().is_some_and(|u| u.contains_key(&edge.target));
    if enumerates_targets { type_name_on_edge(schema, &edge.target, name) } else { type_name_in(schema, name) }
}

/// The record a type name names in `instance`: the type it stands for, else
/// what the root collection of that name holds. A name two types show
/// names none; where it is written, the checker says so.
pub fn position_named(instance: &InstanceRef, name: &str) -> Option<Position> {
    let key = type_landed_by(&instance.schema, name).key()?;
    let held_only = instance.schema.positions.get(&key).is_some_and(|position| !position.named_by_programs());
    if held_only { None } else { position_ref_in(instance, &key) }
}

/// The key of the type one hop off the system named `name` lands on, by the
/// rule `position_named` reads it: the type the name stands for, else what
/// the root collection of that name holds. The check and the run read a
/// type test's hop by this one rule.
pub fn type_landed_by(schema: &InstanceSchema, name: &str) -> TypeName {
    match type_name_in(schema, name) {
        TypeName::Unknown => schema.collections.get(name).map_or(TypeName::Unknown, |collection| TypeName::Stands(collection.target.clone())),
        named => named,
    }
}

/// How many walks the refusal of a name many types show prints: enough to
/// show the pattern every walk follows, few enough to read in an editor's
/// hover. The rest are counted.
const WALKS_LISTED: usize = 5;

/// A type a name could mean, by the member that holds it.
struct Held<'s> {
    label: &'s str,
    /// The member's type as it shows, which the author connects at.
    of: &'s str,
    walk: String,
}

/// The walk to the type keyed `key`: from the root collection that lands
/// on the type a member is one of, selected by the label the host filed on
/// the member, along the member's edge to the type. Built from what the
/// catalog says only; None where it does not say enough.
fn held_by_a_member<'s>(schema: &'s InstanceSchema, graph: &str, key: &str) -> Option<Held<'s>> {
    schema.positions.values().filter(|holder| holder.named_by_programs()).find_map(|holder| {
        let member = holder.member.as_ref()?;
        // The WHERE reads the label off the type the member is one of.
        schema.positions.get(&member.of).filter(|of| of.properties.contains_key(&member.field))?;
        let (edge, _) = holder.edges.iter().find(|(_, e)| e.target == key)?;
        let (collection, _) = schema.collections.iter().find(|(_, c)| c.target == member.of)?;
        let of = shown_name(schema, &member.of);
        // The type's own initial reads as the walk in a body would; a letter
        // that is the connection's own name would hide it in the WHERE.
        let initial = of.chars().next().filter(char::is_ascii_alphabetic).map(|c| c.to_ascii_lowercase());
        let alias = initial.into_iter().chain(['m', 'n', 'x']).find(|c| graph != c.to_string()).unwrap_or('m');
        let walk = format!(
            "<{}-[{alias}:{} WHERE {alias}.{} == {}]->-[:{}]->>",
            spell_name(graph),
            spell_name(collection),
            spell_name(&member.field),
            string_literal(&member.value),
            spell_name(edge)
        );
        Some(Held { label: &member.value, of, walk })
    })
}

/// `a, b and c`, with `last` before the last.
fn listed(items: &[String], last: &str) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [init @ .., tail] => format!("{} {last} {tail}", init.join(", ")),
    }
}

impl Ambiguity {
    /// The refusal: each type by the walk that names it, where the host
    /// filed the label of each member that holds one; else each by the
    /// edges that reach it and the fields it has. It speaks only in names:
    /// a key is a module's id, which no program writes.
    pub fn message(&self, schema: &InstanceSchema, graph: &str) -> String {
        match self.keys.iter().map(|key| held_by_a_member(schema, graph, key)).collect::<Option<Vec<_>>>() {
            Some(held) => self.walks_message(&held, graph),
            None => self.reached_message(schema, graph),
        }
    }

    /// Each type by its walk. Two members of one label are selected alike
    /// by any walk by names, so those are told to connect at one instead.
    fn walks_message(&self, held: &[Held<'_>], graph: &str) -> String {
        let ins: Vec<String> = held.iter().take(WALKS_LISTED).map(|h| format!("one in '{}'", h.label)).collect();
        let ins = match held.len().saturating_sub(WALKS_LISTED) {
            0 => listed(&ins, "and"),
            more => format!("{} and {more} more", ins.join(", ")),
        };
        let mut by_walk: IndexMap<&str, Vec<&Held<'_>>> = IndexMap::new();
        for h in held {
            by_walk.entry(h.walk.as_str()).or_default().push(h);
        }
        let apart: Vec<String> = by_walk.iter().filter(|(_, alike)| alike.len() == 1).map(|(walk, _)| format!("`{walk}`")).collect();
        let mut sentences = Vec::new();
        if !apart.is_empty() {
            let shown = apart.len().min(WALKS_LISTED);
            let mut walks = format!("Name the one you mean by its walk: {}", listed(&apart[..shown], "or"));
            if apart.len() > shown {
                walks.push_str(&format!(" (the other {} are walked to the same way)", apart.len() - shown));
            }
            sentences.push(walks);
        }
        sentences.extend(by_walk.values().filter(|alike| alike.len() > 1).map(|alike| {
            let called = match alike.len() {
                2 => "Two of them are both called".to_string(),
                n => format!("{n} of them are all called"),
            };
            format!("{called} '{}': connect at the {} you mean", alike[0].label, alike[0].of.to_lowercase())
        }));
        format!("'{}' is the name of {} types '{graph}' holds, {ins}. {}", self.name, held.len(), sentences.join(". "))
    }

    fn reached_message(&self, schema: &InstanceSchema, graph: &str) -> String {
        let each: Vec<String> = self
            .keys
            .iter()
            .map(|key| {
                // An edge reaches the type when it targets it, or a union of which it is one.
                let lands_on = |target: &str| target == key || schema.unions.as_ref().and_then(|u| u.get(target)).is_some_and(|variants| variants.contains(key));
                let from_root = schema.collections.iter().filter(|(_, c)| lands_on(&c.target)).map(|(edge, _)| format!("{}-[:{}]->", spell_name(graph), spell_name(edge)));
                let held = schema.positions.iter().filter(|(_, holder)| holder.named_by_programs()).flat_map(|(_, holder)| {
                    let of = holder.display_name.as_ref().map_or_else(|| "another record type".to_string(), |shown| format!("'{shown}'"));
                    holder.edges.iter().filter(|(_, e)| lands_on(&e.target)).map(move |(edge, _)| format!("the edge '{edge}' of {of}"))
                });
                let walks: Vec<String> = from_root.chain(held).collect();
                let reached = match walks.as_slice() {
                    [] => "no edge reaches".to_string(),
                    _ => format!("reached by {}", walks.join(" or ")),
                };
                let fields: Vec<&str> = schema.positions.get(key).map(|p| p.properties.keys().map(String::as_str).collect()).unwrap_or_default();
                match fields.as_slice() {
                    [] => format!("{reached} (no fields)"),
                    _ => format!("{reached} (fields: {})", fields.join(", ")),
                }
            })
            .collect();
        format!(
            "'{}' is the name of {} types '{graph}' holds: the one {}. The name alone cannot say which: walk to the one you mean and use the record the walk lands on, or connect where only one of them is held",
            self.name,
            self.keys.len(),
            each.join(", and the one ")
        )
    }
}

/// `displayNameOf`.
pub fn display_name_of(instance: &Instance, position: &str) -> String {
    shown_name(&instance.schema, position).to_string()
}

pub const EXTRACT_ROOT_NAME: &str = "extract result";

/// A position in a message: its type as a program writes it
/// (`written_position`), save where the program's own words say more. A
/// write's handle stays told apart from a record of its type: a check held
/// to each member of a union says what only one refuses by these words.
pub fn describe_position(position: &Position) -> String {
    let names_a_type = |position: &Position| matches!(position, Position::Position(_) | Position::Union(_));
    match position {
        Position::Union(u) if u.variants.is_empty() => "a record kind the branches above already cover".to_string(),
        Position::Closure(closure) if closure.label != "a closure" => closure.label.clone(),
        Position::Handle(h) => {
            let shown = display_name_of(&h.instance, h.position.as_deref().unwrap_or(&h.written_type));
            let article = crate::families::values::article_for(&shown);
            let type_name = spell_name(&shown);
            if h.position.is_some() { format!("{article} {type_name} handle") } else { format!("{article} {type_name} write handle") }
        }
        Position::MaybeEmpty(of) if !names_a_type(of) => format!("{} (which may be empty)", describe_position(of)),
        Position::OneOf(members) if !members.iter().all(names_a_type) => members.iter().map(describe_position).collect::<Vec<_>>().join(" or "),
        _ => super::field::written_position(position).spell(),
    }
}

/// `describeReturnShape`.
pub fn describe_return_shape(shape: &PlaneType) -> String {
    if let Some(pos) = &shape.pos {
        return describe_position(pos);
    }
    shape.field.as_ref().map_or("nothing".to_string(), super::field::spell_type)
}

fn accepts_any_narrowing(param_name: &str, param_narrows: &Option<String>, arg_narrows: &Option<String>) -> bool {
    param_narrows.is_none() && arg_narrows.as_deref() == Some(param_name)
}

/// `positionsMatch`: whether a record at `arg` may stand where `param` is
/// asked for. `None` is "cannot say" (a handle of no position, a local node).
pub fn positions_match(arg: &Position, param: &Position) -> Option<bool> {
    // One of several records fits where every one of them does.
    if let Position::OneOf(members) = arg {
        let fits: Vec<Option<bool>> = members.iter().map(|member| positions_match(member, param)).collect();
        if fits.contains(&Some(false)) {
            return Some(false);
        }
        return fits.iter().all(|fit| *fit == Some(true)).then_some(true);
    }
    match param {
        Position::Position(param) => match arg {
            Position::Position(arg) => {
                if !same_instance(&arg.instance, &param.instance) {
                    return Some(false);
                }
                Some(arg.position == param.position || accepts_any_narrowing(&param.position, &param.narrows, &arg.narrows))
            }
            Position::Union(arg) => {
                if !same_instance(&arg.instance, &param.instance) {
                    return Some(false);
                }
                Some(accepts_any_narrowing(&param.position, &param.narrows, &arg.narrows))
            }
            Position::Handle(arg) => {
                if !same_instance(&arg.instance, &param.instance) {
                    return Some(false);
                }
                arg.position.as_ref().map(|p| *p == param.position)
            }
            _ => Some(false),
        },
        Position::Union(param) => match arg {
            Position::Union(arg) => {
                if !same_instance(&arg.instance, &param.instance) {
                    return Some(false);
                }
                Some(arg.union == param.union || accepts_any_narrowing(&param.union, &param.narrows, &arg.narrows))
            }
            Position::Position(arg) => {
                if !same_instance(&arg.instance, &param.instance) {
                    return Some(false);
                }
                Some(param.variants.contains(&arg.position) || accepts_any_narrowing(&param.union, &param.narrows, &arg.narrows))
            }
            Position::Handle(arg) => {
                if !same_instance(&arg.instance, &param.instance) {
                    return Some(false);
                }
                arg.position.as_ref().map(|p| param.variants.contains(p))
            }
            _ => Some(false),
        },
        Position::Meta { instance } => Some(matches!(arg, Position::Meta { instance: a } if same_instance(a, instance))),
        // One of several records is asked for (`<A | B>`): a record fits
        // where it fits one of them, as TypeScript's `A` fits `A | B`.
        Position::OneOf(members) => {
            let fits: Vec<Option<bool>> = members.iter().map(|member| positions_match(arg, member)).collect();
            if fits.contains(&Some(true)) {
                return Some(true);
            }
            fits.iter().all(|fit| *fit == Some(false)).then_some(false)
        }
        // `<crm-[:Companies]-> | null>`: a record of the type, or one that
        // may be absent, fits, as TypeScript's `A | null` takes `A` and itself.
        Position::MaybeEmpty(of) => match arg {
            Position::MaybeEmpty(arg) => positions_match(arg, of),
            arg => positions_match(arg, of),
        },
        Position::Handle(_) | Position::Extract { .. } | Position::Closure(_) | Position::Local(_) => None,
    }
}

/// `sameStartingPoint`: each position fits the other.
pub fn same_starting_point(a: &Position, b: &Position) -> bool {
    if std::ptr::eq(a, b) {
        return true;
    }
    positions_match(a, b) == Some(true) && positions_match(b, a) == Some(true)
}

/// `positionSchemaOfRef`: the schema a position reads (a meta position's
/// edges are its collections). Owned, since the meta's is built.
pub fn position_schema_of_ref(position: &Position) -> Option<std::borrow::Cow<'_, PositionSchema>> {
    use std::borrow::Cow;
    match position {
        Position::Position(p) => p.instance.schema.positions.get(&p.position).map(Cow::Borrowed).or_else(|| {
            // A type only written to has no position to read: it declares no field a program can read, so a read of one is refused as a read of any record lacking it.
            borrowed_write_shape(&p.instance.schema, &p.position).map(|_| Cow::Owned(empty_position_schema()))
        }),
        Position::Handle(HandlePosition { instance, position: Some(name), .. }) => instance.schema.positions.get(name).map(Cow::Borrowed),
        Position::Meta { instance } => {
            let schema = &instance.schema;
            let edges: JsMap<EdgeSchema> = schema
                .collections
                .iter()
                .map(|(collection, c)| {
                    let edge = EdgeSchema {
                        target: c.target.clone(),
                        capability: c.capability.clone(),
                        writable: schema.writable_roots.contains_key(&c.target).then_some(true),
                        ..edge_schema_to(&c.target)
                    };
                    (collection.clone(), edge)
                })
                .collect();
            Some(Cow::Owned(PositionSchema { edges, ..empty_position_schema() }))
        }
        _ => None,
    }
}

/// An edge to `target` promising nothing else.
pub fn edge_schema_to(target: &str) -> EdgeSchema {
    serde_json::from_value(serde_json::json!({ "target": target })).unwrap_or_else(|_| unreachable!("an edge schema needs only its target"))
}

/// A record type declaring nothing.
pub(crate) fn empty_position_schema() -> PositionSchema {
    serde_json::from_value(serde_json::json!({ "properties": {}, "edges": {} })).unwrap_or_else(|_| unreachable!("a position schema needs only properties and edges"))
}

/// `lookupPropertyType`: what a dot read of `property` off `position` is.
pub fn lookup_property_type(position: Option<&Position>, property: &str) -> Option<Ty> {
    match position? {
        Position::Position(p) => {
            let holder = p.instance.schema.positions.get(&p.position)?;
            let declared = holder
                .properties
                .get(property)
                .map(|declared| field_in(&p.instance, FieldOf { key: Some(&p.position), holder: Some(holder), name: property, declared }));
            let typed = match (declared, write_typed_field(p.write_typed.as_ref(), property)) {
                (Some(declared), Some(written)) if is_maybe_absent(Some(&declared)) => maybe_absent(written.clone()),
                (_, Some(written)) => written.clone(),
                (Some(declared), None) => declared,
                (None, None) => return None,
            };
            let typed = match (p.held.get(property), strip_absent(&typed)) {
                (Some(narrowed), Ty::HeldRecord(held)) => {
                    let narrowed = Ty::HeldRecord(Rc::new(super::field::HeldRecord { position: narrowed.clone(), live_edge: held.live_edge.clone() }));
                    if is_maybe_absent(Some(&typed)) { maybe_absent(narrowed) } else { narrowed }
                }
                _ => typed,
            };
            Some(if p.present.contains(property) { strip_absent(&typed).clone() } else { typed })
        }
        handle @ Position::Handle(h) => {
            if let Some(from_shape) = h.result_shape.get(property) {
                return Some(from_shape.clone());
            }
            let holder = position_schema_of_ref(handle)?;
            holder
                .properties
                .get(property)
                .map(|declared| field_in(&h.instance, FieldOf { key: h.position.as_deref(), holder: Some(&holder), name: property, declared }))
        }
        Position::Union(u) => {
            let types: Vec<Ty> = u
                .variants
                .iter()
                .filter_map(|v| {
                    let declared = u.instance.schema.positions.get(v)?.properties.get(property)?;
                    Some(field_in(&u.instance, FieldOf { key: Some(v), holder: None, name: property, declared }))
                })
                .collect();
            if types.len() != u.variants.len() || types.is_empty() {
                return None;
            }
            types.iter().all(|t| field_type_equals(t, &types[0])).then(|| types[0].clone())
        }
        Position::MaybeEmpty(of) => lookup_property_type(Some(of), property).map(maybe_absent),
        // A field every record it may be has, as the union of their types.
        Position::OneOf(members) => {
            let types: Option<Vec<Ty>> = members.iter().map(|member| lookup_property_type(Some(member), property)).collect();
            super::unions::join_field_types(&types?)
        }
        Position::Local(local) => local.reads.get(property).cloned().flatten(),
        Position::Closure(_) | Position::Meta { .. } | Position::Extract { .. } => None,
    }
}

/// A field `field_in` types: its name and declared type, the key of the type
/// that declares it, and that type's schema where a read off it has one.
#[derive(Clone, Copy)]
pub(crate) struct FieldOf<'a> {
    pub key: Option<&'a str>,
    pub holder: Option<&'a PositionSchema>,
    pub name: &'a str,
    pub declared: &'a movement_parser::catalog::types::FieldType,
}

/// A field's declared type, a record it holds typed by its position in the
/// instance it was declared in (`held_origin`); the live record is the one
/// edge of `holder` landing on that position.
pub(crate) fn field_in(instance: &InstanceRef, field: FieldOf<'_>) -> Ty {
    let origin = held_origin(instance, field.key, field.name);
    let holder = field.holder.filter(|_| Rc::ptr_eq(origin, instance));
    Ty::from_schema_in(field.declared, &|name| {
        let position = position_ref_in(origin, name)?;
        let mut landing = holder.into_iter().flat_map(|h| h.edges.iter()).filter(|(_, edge)| edge.target == name).map(|(edge, _)| edge.clone());
        let live_edge = match (landing.next(), landing.next()) {
            (Some(one), None) => Some(one),
            _ => None,
        };
        Some(super::field::HeldRecord { position, live_edge })
    })
}

/// The instance the records a field of the type keyed `key` holds are read
/// in: where its borrowed type was declared (`HeldFrom`), else its own.
pub(crate) fn held_origin<'i>(instance: &'i InstanceRef, key: Option<&str>, field: &str) -> &'i InstanceRef {
    key.and_then(|key| instance.held_from.get(&(key.to_string(), field.to_string()))).unwrap_or(instance)
}

/// `fields`, each typed in `instance` as a field of the type keyed `holder`
/// is (`field_in`): a record field as the record's type, read back off a
/// written record as off a walked one.
pub(crate) fn fields_typed_in(instance: &InstanceRef, holder: &str, fields: &JsMap<movement_parser::catalog::types::FieldType>) -> IndexMap<String, Ty> {
    let key = Some(holder);
    let holder = instance.schema.positions.get(holder);
    fields.iter().map(|(name, declared)| (name.clone(), field_in(instance, FieldOf { key, holder, name, declared }))).collect()
}

/// The name a position's schema knows it by, when it has one.
pub fn position_name(position: &Position) -> Option<&str> {
    match position {
        Position::Position(p) => Some(&p.position),
        Position::Union(u) => Some(&u.union),
        Position::Handle(h) => h.position.as_deref(),
        Position::MaybeEmpty(of) => position_name(of),
        _ => None,
    }
}

/// The type a write gives `property` itself, of the fields a record carries.
fn write_typed_field<'l>(typed: Option<&'l WriteTypedFields>, property: &str) -> Option<&'l Ty> {
    typed?.iter().find(|(at, _)| matches!(at.as_slice(), [field] if field == property)).map(|(_, ty)| ty)
}

/// The fields a write types that a record carries, its own first: what a
/// read may name beyond what its type declares (`answerShapeFrom`).
pub fn write_typed_names(position: &Position) -> Vec<String> {
    match position {
        Position::Position(p) => p.write_typed.iter().flat_map(|typed| typed.iter()).filter_map(|(at, _)| match at.as_slice() {
            [field] => Some(field.clone()),
            _ => None,
        }).collect(),
        Position::MaybeEmpty(of) => write_typed_names(of),
        _ => Vec::new(),
    }
}

/// What a record landing on `edge` off `from` takes from a write: off the
/// write's handle, what the write typed for `edge`; off a record carrying
/// some, the paths that go on through `edge`, that step taken.
pub fn write_typed_past(from: &Position, edge: &str) -> Option<WriteTypedFields> {
    let entries: Vec<(Vec<String>, Ty)> = match from {
        Position::MaybeEmpty(of) => return write_typed_past(of, edge),
        Position::Handle(h) => h.answer_fields.as_ref()?.get(edge)?.clone(),
        Position::Position(p) => p
            .write_typed
            .as_ref()?
            .iter()
            .filter_map(|(at, ty)| match at.split_first() {
                Some((first, rest)) if first == edge && !rest.is_empty() => Some((rest.to_vec(), ty.clone())),
                _ => None,
            })
            .collect(),
        _ => return None,
    };
    (!entries.is_empty()).then(|| Rc::new(entries))
}

/// `landing` carrying `typed` (`write_typed_past`).
pub fn with_write_typed(landing: Position, typed: Option<WriteTypedFields>) -> Position {
    let Some(typed) = typed else { return landing };
    match landing {
        Position::Position(p) => Position::Position(RecordPosition { write_typed: Some(typed), ..p }),
        Position::MaybeEmpty(of) => Position::MaybeEmpty(Box::new(with_write_typed(*of, Some(typed)))),
        other => other,
    }
}

/// What one of two records takes from writes: a field both type is either
/// type (two sets of literals, the values of either, as TypeScript's
/// `"a" | "b"` joined with `"c"`); a field only one types is whatever it
/// was declared, or none.
pub fn join_write_typed(a: Option<&WriteTypedFields>, b: Option<&WriteTypedFields>) -> Option<WriteTypedFields> {
    let joined = join_write_typed_entries(a?, b?);
    (!joined.is_empty()).then(|| Rc::new(joined))
}

/// `join_write_typed`, edge by edge, for two write handles.
pub fn join_answer_fields(a: Option<&AnswerFields>, b: Option<&AnswerFields>) -> Option<AnswerFields> {
    let (a, b) = (a?, b?);
    let joined: IndexMap<String, Vec<(Vec<String>, Ty)>> = a
        .iter()
        .filter_map(|(edge, entries)| {
            let joined = join_write_typed_entries(entries, b.get(edge)?);
            (!joined.is_empty()).then(|| (edge.clone(), joined))
        })
        .collect();
    (!joined.is_empty()).then(|| Rc::new(joined))
}

fn join_write_typed_entries(a: &[(Vec<String>, Ty)], b: &[(Vec<String>, Ty)]) -> Vec<(Vec<String>, Ty)> {
    a.iter()
        .filter_map(|(at, x)| {
            let (_, y) = b.iter().find(|(other, _)| other == at)?;
            let (Ty::Enum { options: x, .. }, Ty::Enum { options: y, .. }) = (x, y) else {
                return super::unions::join_field_types(&[x.clone(), y.clone()]).map(|joined| (at.clone(), joined));
            };
            let mut options = x.clone();
            options.extend(y.iter().filter(|o| !x.contains(o)).cloned());
            Some((at.clone(), Ty::Enum { options, open: None }))
        })
        .collect()
}

/// Two records' write-typed fields say the same.
pub fn same_write_typed(a: Option<&WriteTypedFields>, b: Option<&WriteTypedFields>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.len() == b.len() && a.iter().zip(b.iter()).all(|((x, s), (y, t))| x == y && field_type_equals(s, t))
        }
        _ => false,
    }
}

/// What a value written where a record is held must be: TypeScript's object
/// type of the record's members, where a member that may be absent may be
/// left out; one of several record types is the union of theirs. Through
/// lists and absence; a member that holds a record stays one, so a type
/// that holds itself is opened one level at a time.
pub fn held_as_object(ty: &Ty) -> Ty {
    let object = |position: &Position| {
        let members = record_field_types(position)?;
        let of = super::field::unify_value_types(&members.values().map(|t| t.as_ref().map(|t| strip_absent(t).clone())).collect::<Vec<_>>()).unwrap_or(Ty::Json);
        Some(Ty::Dict { of: Rc::new(of), shape: Some(Rc::new(JsMap(members))) })
    };
    match ty {
        Ty::HeldRecord(held) => match &held.position {
            Position::Union(union) => {
                let members: Option<Vec<Ty>> = union.variants.iter().map(|variant| object(&position_ref_in(&union.instance, variant)?)).collect();
                match members {
                    Some(mut members) if members.len() == 1 => members.remove(0),
                    Some(members) if !members.is_empty() => Ty::Union(Rc::new(members)),
                    _ => ty.clone(),
                }
            }
            position => object(position).unwrap_or_else(|| ty.clone()),
        },
        Ty::List { of, unordered } => Ty::List { of: Rc::new(held_as_object(of)), unordered: *unordered },
        Ty::MaybeAbsent(of) => maybe_absent(held_as_object(of)),
        _ => ty.clone(),
    }
}

/// `recordFieldTypes`: every field a record of `position` holds, typed.
pub fn record_field_types(position: &Position) -> Option<IndexMap<String, Option<Ty>>> {
    let typed = |names: Vec<String>| names.into_iter().map(|name| (name.clone(), lookup_property_type(Some(position), &name))).collect();
    match position {
        Position::Local(local) => Some(typed(local.reads.keys().cloned().collect())),
        Position::Position(_) | Position::Handle(_) => {
            let schema = position_schema_of_ref(position);
            if matches!(position, Position::Position(_)) && schema.is_none() {
                return None;
            }
            let mut names: Vec<String> = schema.map(|s| s.properties.keys().cloned().collect()).unwrap_or_default();
            let more = match position {
                Position::Handle(h) => h.result_shape.keys().cloned().collect(),
                _ => write_typed_names(position),
            };
            for name in more {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            Some(typed(names))
        }
        Position::Extract { node, .. } if node.declared => None,
        Position::Extract { node, present } => Some(
            node.properties
                .iter()
                .map(|(name, field)| {
                    let ty = if field.reads_as_present_text || present.contains(name) {
                        Some(field.explicit.as_ref().map_or(Ty::Text, |t| strip_absent(t).clone()))
                    } else {
                        field.explicit.clone().map(maybe_absent)
                    };
                    (name.clone(), ty)
                })
                .collect(),
        ),
        Position::MaybeEmpty(of) => {
            Some(record_field_types(of)?.into_iter().map(|(name, ty)| (name, ty.map(maybe_absent))).collect())
        }
        // The fields every record it may be has, each the union of their types.
        Position::OneOf(members) => {
            let each: Vec<IndexMap<String, Option<Ty>>> = members.iter().map(record_field_types).collect::<Option<_>>()?;
            let (head, rest) = each.split_first()?;
            Some(
                head.keys()
                    .filter(|name| rest.iter().all(|fields| fields.contains_key(*name)))
                    .map(|name| {
                        let types: Option<Vec<Ty>> = each.iter().map(|fields| fields.get(name).cloned().flatten()).collect();
                        (name.clone(), types.and_then(|types| super::unions::join_field_types(&types)))
                    })
                    .collect(),
            )
        }
        Position::Union(_) | Position::Meta { .. } | Position::Closure(_) => None,
    }
}

/// `narrowPresent`: `position` with `property` proven present, or `None`
/// when there is nothing to narrow.
pub fn narrow_present(position: &Position, property: &str) -> Option<Position> {
    match position {
        // `x?.F != null` proves both: the record, and the field on it.
        Position::MaybeEmpty(of) => is_maybe_absent(lookup_property_type(Some(position), property).as_ref())
            .then(|| narrow_present(of, property).unwrap_or_else(|| (**of).clone())),
        // The proof discharges the field in each record it may be.
        Position::OneOf(members) => {
            let narrowed: Vec<Option<Position>> = members.iter().map(|member| narrow_present(member, property)).collect();
            if narrowed.iter().all(Option::is_none) {
                return None;
            }
            let each: Vec<&Position> = narrowed.iter().zip(members).map(|(n, m)| n.as_ref().unwrap_or(m)).collect();
            super::unions::join_positions(&each).map(|joined| joined.position)
        }
        Position::Extract { node, present } => {
            let field = node.properties.get(property)?;
            if field.reads_as_present_text || present.contains(property) {
                return None;
            }
            let mut present = present.clone();
            present.insert(property.to_string());
            Some(Position::Extract { node: node.clone(), present })
        }
        Position::Local(local) => {
            let read = local.reads.get(property)?.as_ref()?;
            if !is_maybe_absent(Some(read)) {
                return None;
            }
            let mut narrowed = local.clone();
            narrowed.reads.insert(property.to_string(), Some(strip_absent(read).clone()));
            Some(Position::Local(narrowed))
        }
        Position::Position(p) => {
            if p.present.contains(property) || !is_maybe_absent(lookup_property_type(Some(position), property).as_ref()) {
                return None;
            }
            let mut narrowed = p.clone();
            narrowed.present.insert(property.to_string());
            Some(Position::Position(narrowed))
        }
        Position::Meta { .. } | Position::Union(_) | Position::Handle(_) | Position::Closure(_) => None,
    }
}

/// `position` with the field at the end of `path` proven present, and each
/// field before it, as TypeScript narrows `a.b.c` and so `a.b`: past the
/// first field, the record that field holds is narrowed. `None` when there
/// is nothing to narrow, or a field before the last holds no record.
pub fn narrow_present_path(position: &Position, path: &[String]) -> Option<Position> {
    let (first, rest) = path.split_first()?;
    if rest.is_empty() {
        return narrow_present(position, first);
    }
    match position {
        Position::MaybeEmpty(of) => is_maybe_absent(lookup_property_type(Some(position), first).as_ref())
            .then(|| narrow_present_path(of, path).unwrap_or_else(|| (**of).clone())),
        Position::OneOf(members) => {
            let narrowed: Vec<Option<Position>> = members.iter().map(|member| narrow_present_path(member, path)).collect();
            if narrowed.iter().all(Option::is_none) {
                return None;
            }
            let each: Vec<&Position> = narrowed.iter().zip(members).map(|(n, m)| n.as_ref().unwrap_or(m)).collect();
            super::unions::join_positions(&each).map(|joined| joined.position)
        }
        Position::Position(p) => {
            let field = lookup_property_type(Some(position), first)?;
            let Ty::HeldRecord(held) = strip_absent(&field) else { return None };
            let inner = narrow_present_path(&held.position, rest);
            let outer = narrow_present(position, first);
            if inner.is_none() && outer.is_none() {
                return None;
            }
            let mut narrowed = match outer {
                Some(Position::Position(outer)) => outer,
                _ => p.clone(),
            };
            if let Some(inner) = inner {
                narrowed.held.insert(first.clone(), inner);
            }
            Some(Position::Position(narrowed))
        }
        Position::Extract { .. } | Position::Local(_) | Position::Meta { .. } | Position::Union(_) | Position::Handle(_) | Position::Closure(_) => None,
    }
}

/// `narrowPresentNode`: a maybe-empty landing proven to be there.
pub fn narrow_present_node(position: &Position) -> Option<Position> {
    match position {
        Position::MaybeEmpty(of) => Some((**of).clone()),
        _ => None,
    }
}

/// Where one edge step off a position lands, without reporting: the walks
/// family turns each refusal into its diagnostic (`stepEdge`).
#[derive(Debug, Clone)]
// A reading handed straight back to its caller and matched at once, never
// stored in bulk: boxing the large variant would only add an allocation.
#[allow(clippy::large_enum_variant)]
pub enum EdgeLanding {
    Landed { landing: Position, edge: Option<EdgeSchema> },
    /// The edge leads somewhere nobody can type (an open schema, a variant
    /// set with different targets, an unreadable edge, a `#` edge).
    Untyped { edge: Option<EdgeSchema> },
    /// No such edge: the edges there are.
    Unknown { available: Vec<String> },
    /// A union where only some variants carry the edge.
    SomeVariants { carrying: Vec<String> },
    /// A union every variant of which an earlier branch already covered.
    Unreachable,
    /// A closure has no arrow plane.
    NotTraversable,
}

/// `refineSelected`: the refinement the host registered for a hop's WHERE,
/// if it registered one.
pub fn refine_selected(target: &Position, filter: &movement_parser::lowering::expression::Expression) -> Option<Position> {
    let Position::Position(p) = target else { return None };
    let refinements = p.instance.schema.refinements.as_ref()?;
    let filter = serde_json::to_value(filter).ok()?;
    let key = movement_parser::catalog::helpers::refinement_key(&p.position, &filter);
    refinements.get(&key).and_then(|refined| position_ref_in(&p.instance, refined))
}

/// The members a hop's WHERE selected none of, when the host evaluated it
/// over them and found it selects nothing: the type, by the name it shows,
/// and its members.
pub fn unselected_members<'p>(target: &'p Position, filter: &movement_parser::lowering::expression::Expression) -> Option<(&'p str, &'p [String])> {
    let Position::Position(p) = target else { return None };
    let unselected = p.instance.schema.unselected.as_ref()?;
    let filter = serde_json::to_value(filter).ok()?;
    let key = movement_parser::catalog::helpers::refinement_key(&p.position, &filter);
    unselected.get(&key).map(|members| (shown_name(&p.instance.schema, &p.position), members.as_slice()))
}

/// The `@`-prefixed edges a write handle carries (`-[:@old]->`).
pub fn is_artificial_edge(edge: &str) -> bool {
    edge.starts_with('@')
}

/// A write-only edge: nothing is read along it. One its module announces
/// arrivals on still lands, off one record type or off a union of them (the
/// walks family says whether it must be awaited).
pub fn reads_nothing(edge: &EdgeSchema) -> bool {
    edge.readable == Some(false) && edge.listenable != Some(true)
}

/// Off a union, the members' edges (`carried`) read nothing where none of
/// them can be listed and one of them reads nothing: the one said. An edge
/// every member announces arrivals on lands, as it does off one record type.
pub fn union_reads_nothing<'e>(carried: &[&'e EdgeSchema]) -> Option<&'e EdgeSchema> {
    carried.iter().all(|edge| edge.readable == Some(false)).then(|| carried.iter().find(|edge| reads_nothing(edge)).copied()).flatten()
}

/// `stepEdge`, the typing half: the landing of `edge` off `from`.
/// `_version` stays for the callers in other crates until they drop it.
pub fn edge_landing(from: &Position, edge: &str) -> EdgeLanding {
    landing_of(from, edge)
}

/// Where `edge` off `from` lands for a description, which follows any edge:
/// one a program may not read along lands as if it could, and a type known
/// only by what is written to it lands where a write of it lands. A type
/// nothing describes at all still lands nowhere.
pub fn edge_landing_describing(from: &Position, edge: &str) -> EdgeLanding {
    match from {
        Position::MaybeEmpty(of) => return edge_landing_describing(of, edge),
        Position::OneOf(members) => return landing_of_every_member(members, edge, edge_landing_describing),
        _ => {}
    }
    let schema = match landing_of(from, edge) {
        EdgeLanding::Untyped { edge: schema } => schema,
        landed => return landed,
    };
    let unlanded = |schema| EdgeLanding::Untyped { edge: schema };
    let target = match (from, &schema) {
        (Position::Meta { instance }, _) => instance.schema.collections.get(edge).map(|collection| collection.target.clone()),
        (Position::Handle(handle), Some(declared)) => Some(handle.generic_landings.as_ref().and_then(|g| g.get(edge)).unwrap_or(&declared.target).clone()),
        (_, Some(declared)) => Some(declared.target.clone()),
        (_, None) => None,
    };
    let (Some(target), Some(instance)) = (target, instance_of_ref(Some(from))) else { return unlanded(schema) };
    if let Position::Union(union) = from
        && let Some(landing) = union_landing_apart(union, edge)
    {
        return EdgeLanding::Landed { landing, edge: schema };
    }
    let landing = position_ref_in(instance, &target).map(|landing| narrowing_landing(from, edge, landing)).or_else(|| {
        let root = write_shape_of(&instance.schema, &target)?;
        let handle = HandlePosition::of_shape(instance, WriteLanding { written_type: &target, root: Some(root), written: false });
        // Nothing is unknown about this type's edges: none listed means there are none.
        Some(Position::Handle(HandlePosition { edges: Some(handle.edges.clone().unwrap_or_default()), ..handle }))
    });
    match landing {
        Some(landing) => EdgeLanding::Landed { landing, edge: schema },
        None => unlanded(schema),
    }
}

/// `edge` off a union whose members' edges land on different record types.
fn union_landing_apart(union: &UnionPosition, edge: &str) -> Option<Position> {
    let targets: Vec<(&str, &str)> = union.variants.iter().filter_map(|v| Some((v.as_str(), union.instance.schema.positions.get(v)?.edges.get(edge)?.target.as_str()))).collect();
    let (_, first) = targets.first()?;
    if targets.iter().all(|(_, target)| target == first) {
        return None;
    }
    super::union_walk::joined_landing(union, edge, &targets)
}

/// Every record `members` may be lands, each by `step`; the landings joined.
fn landing_of_every_member(members: &[Position], edge: &str, step: fn(&Position, &str) -> EdgeLanding) -> EdgeLanding {
    let landings: Option<Vec<Position>> = members
        .iter()
        .map(|member| match step(member, edge) {
            EdgeLanding::Landed { landing, .. } => Some(landing),
            _ => None,
        })
        .collect();
    match landings.as_deref().map(|l| l.iter().collect::<Vec<_>>()).and_then(|l| super::unions::join_positions(&l)) {
        Some(joined) => EdgeLanding::Landed { landing: joined.position, edge: None },
        None => EdgeLanding::Untyped { edge: None },
    }
}

fn landing_of(from: &Position, edge: &str) -> EdgeLanding {
    if edge.starts_with('#') {
        return EdgeLanding::Untyped { edge: None };
    }
    // `stepArtificialEdge`: `@old` off a write's handle is the same kind of
    // record, and the engine that makes the edge declares it holds one record
    // or none (none where the write created the record); any other `@` edge
    // lands nowhere (the walks family says why).
    if is_artificial_edge(edge) && !matches!(from, Position::MaybeEmpty(_)) {
        return match from {
            Position::Handle(h) if h.written && edge == "@old" => {
                let declared = EdgeSchema { holds: Some(movement_parser::catalog::types::EdgeHolds::OneOrZero), ..edge_schema_to(&h.written_type) };
                EdgeLanding::Landed { landing: from.clone(), edge: Some(declared) }
            }
            _ => EdgeLanding::Untyped { edge: None },
        };
    }
    match from {
        Position::Meta { instance } => match instance.schema.collections.get(edge) {
            Some(collection) => match position_ref_in(instance, &collection.target) {
                Some(landing) => EdgeLanding::Landed { landing, edge: None },
                None => EdgeLanding::Untyped { edge: None },
            },
            None => EdgeLanding::Unknown { available: instance.schema.collections.keys().cloned().collect() },
        },
        Position::Position(_) | Position::Handle(_) => {
            let (instance, edges, open, generic) = match from {
                Position::Position(p) => {
                    let Some(schema) = p.instance.schema.positions.get(&p.position) else { return EdgeLanding::Untyped { edge: None } };
                    (&p.instance, schema.edges.clone(), schema.open_properties == Some(true), None)
                }
                Position::Handle(h) => {
                    let schema = position_schema_of_ref(from);
                    let (edges, open) = match (schema, &h.edges) {
                        (Some(schema), _) => (schema.edges.clone(), schema.open_properties == Some(true)),
                        (None, Some(edges)) => (edges.clone(), false),
                        (None, None) => return EdgeLanding::Untyped { edge: None },
                    };
                    (&h.instance, edges, open, h.generic_landings.as_ref().and_then(|g| g.get(edge)).cloned())
                }
                _ => unreachable!("matched above"),
            };
            let Some(edge_schema) = edges.get(edge) else {
                if open {
                    return EdgeLanding::Untyped { edge: None };
                }
                return EdgeLanding::Unknown { available: edges.keys().cloned().collect() };
            };
            if reads_nothing(edge_schema) {
                return EdgeLanding::Untyped { edge: Some(edge_schema.clone()) };
            }
            let target = generic.unwrap_or_else(|| edge_schema.target.clone());
            match position_ref_in(instance, &target) {
                Some(landing) => EdgeLanding::Landed { landing: narrowing_landing(from, edge, landing), edge: Some(edge_schema.clone()) },
                None => EdgeLanding::Untyped { edge: Some(edge_schema.clone()) },
            }
        }
        Position::Union(u) => {
            if u.variants.is_empty() {
                return EdgeLanding::Unreachable;
            }
            let carrying: Vec<String> =
                u.variants.iter().filter(|v| u.instance.schema.positions.get(*v).is_some_and(|p| p.edges.contains_key(edge))).cloned().collect();
            if carrying.is_empty() {
                let mut available: Vec<String> = Vec::new();
                for v in &u.variants {
                    for name in u.instance.schema.positions.get(v).map(|p| p.edges.keys().cloned().collect::<Vec<_>>()).unwrap_or_default() {
                        if !available.contains(&name) {
                            available.push(name);
                        }
                    }
                }
                return EdgeLanding::Unknown { available };
            }
            let carried: Vec<&EdgeSchema> = carrying.iter().filter_map(|v| u.instance.schema.positions.get(v)?.edges.get(edge)).collect();
            if let Some(write_only) = union_reads_nothing(&carried) {
                return EdgeLanding::Untyped { edge: Some(write_only.clone()) };
            }
            if carrying.len() != u.variants.len() {
                return EdgeLanding::SomeVariants { carrying };
            }
            let schemas: Vec<&EdgeSchema> = carrying.iter().filter_map(|v| u.instance.schema.positions.get(v)?.edges.get(edge)).collect();
            let first = schemas[0];
            if schemas.iter().all(|s| s.target == first.target) {
                return match position_ref_in(&u.instance, &first.target) {
                    Some(landing) => EdgeLanding::Landed { landing, edge: Some(first.clone()) },
                    None => EdgeLanding::Untyped { edge: Some(first.clone()) },
                };
            }
            let targets: Vec<(&str, &str)> = carrying.iter().zip(&schemas).map(|(variant, s)| (variant.as_str(), s.target.as_str())).collect();
            match super::union_walk::joined_landing(u, edge, &targets) {
                Some(landing) => EdgeLanding::Landed { landing, edge: Some(first.clone()) },
                None => EdgeLanding::Untyped { edge: Some(first.clone()) },
            }
        }
        Position::Extract { node, .. } if node.declared => EdgeLanding::Untyped { edge: None },
        Position::Extract { node, .. } => match node.children.get(edge) {
            Some(child) => EdgeLanding::Landed { landing: Position::Extract { node: child.clone(), present: BTreeSet::new() }, edge: None },
            None => EdgeLanding::Unknown { available: node.children.keys().cloned().collect() },
        },
        Position::Closure(_) => EdgeLanding::NotTraversable,
        Position::Local(local) => match local.edges.as_ref().and_then(|e| e.get(edge)) {
            Some(local_edge) => match &local_edge.target {
                Some(landing) => EdgeLanding::Landed { landing: landing.clone(), edge: Some(local_edge.schema.clone()) },
                None => EdgeLanding::Untyped { edge: Some(local_edge.schema.clone()) },
            },
            None => EdgeLanding::Unknown { available: local.edges.as_ref().map(|e| e.keys().cloned().collect()).unwrap_or_default() },
        },
        Position::MaybeEmpty(of) => landing_of(of, edge),
        // Every record it may be lands; the typing walks each (`stepEveryMember`).
        Position::OneOf(members) => landing_of_every_member(members, edge, landing_of),
    }
}

/// An edge off a narrowed record lands on what narrows the landing of the
/// same edge off the type it narrows, where the two differ: the changes of
/// one table narrow every table's changes, so a parameter typed by the
/// un-narrowed landing accepts them.
fn narrowing_landing(from: &Position, edge: &str, landing: Position) -> Position {
    let Position::Position(narrowed) = from else { return landing };
    let Some(unnarrowed) = narrowed.narrows.as_ref().and_then(|of| narrowed.instance.schema.positions.get(of)) else { return landing };
    let Some(target) = unnarrowed.edges.get(edge).map(|e| e.target.clone()) else { return landing };
    match landing {
        Position::Position(mut p) if p.narrows.is_none() && p.position != target => {
            p.narrows = Some(target);
            Position::Position(p)
        }
        Position::Union(mut u) if u.narrows.is_none() && u.union != target => {
            u.narrows = Some(target);
            Position::Union(u)
        }
        other => other,
    }
}

// ── What a function's body needs of a record parameter ──

/// A parameter's need cell, shared by every walk of the body that declares it.
pub type NeedRef = Rc<std::cell::RefCell<FieldsNeed>>;

/// `FieldsNeed`: what a function's body needs of a record parameter — its
/// fields in hand (a consumer that reads every field, as TEXT.SERIALISE or a
/// spread does). One cell per parameter, carried on the parameter's position
/// type, so a name bound to the parameter, a list holding it or a closure over
/// it records here too. A parameter passed on to another function's
/// parameter takes on that one's requirement (`passed_to`), read when a call
/// site asks — so a cycle of calls needs no fixpoint.
#[derive(Default)]
pub struct FieldsNeed {
    pub function: String,
    pub param: String,
    /// The first consumer in the body that needs the fields in hand.
    pub consumer: Option<String>,
    pub passed_to: Vec<(NeedRef, String)>,
    /// The cell for the records reached THROUGH the parameter's edges, at
    /// any depth.
    pub reached: Option<NeedRef>,
    /// This cell is a parameter's `reached` cell.
    pub through_edges: bool,
}

impl std::fmt::Debug for FieldsNeed {
    // Cells refer to one another in cycles: name the parameter only.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FieldsNeed({}.{})", self.function, self.param)
    }
}

/// `FieldsReach`: what a requirement is asked of — the record handed over
/// itself, or the records reached through its edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldsReach {
    Record,
    Reached,
}

/// `fieldsNeededBy`: why `need`'s parameter needs the fields of its record
/// (or of what is reached through it) in hand, if it does — directly, or
/// through the parameters it is passed on to.
pub fn fields_needed_by(need: &NeedRef, reach: FieldsReach, seen: &mut Vec<(NeedRef, FieldsReach)>) -> Option<String> {
    let cell = need.borrow();
    // A reached cell stands for every depth below the parameter.
    let asked = if cell.through_edges { FieldsReach::Record } else { reach };
    if seen.iter().any(|(n, r)| Rc::ptr_eq(n, need) && *r == asked) {
        return None;
    }
    seen.push((need.clone(), asked));
    if asked == FieldsReach::Record
        && let Some(consumer) = &cell.consumer
    {
        return Some(if cell.through_edges { format!("reaches a record through '{}' and {consumer}", cell.param) } else { consumer.clone() });
    }
    if asked == FieldsReach::Reached
        && let Some(reached) = &cell.reached
        && let Some(why) = fields_needed_by(reached, FieldsReach::Record, seen)
    {
        return Some(why);
    }
    let onward_reaches: &[FieldsReach] = if cell.through_edges { &[FieldsReach::Record, FieldsReach::Reached] } else { std::slice::from_ref(&asked) };
    for (onward, at) in &cell.passed_to {
        for onward_reach in onward_reaches {
            if let Some(why) = fields_needed_by(onward, *onward_reach, seen) {
                return Some(format!("{at}, and '{}' {why}", onward.borrow().function));
            }
        }
    }
    None
}

/// `parameterNeedOf`: the parameter cell a position carries, through a gate.
/// One of several records is a parameter's only where every member carries
/// that parameter's one cell (a list parameter's union member does); records
/// of different parameters joined are no one parameter.
pub fn parameter_need_of(position: Option<&Position>) -> Option<NeedRef> {
    match position? {
        Position::MaybeEmpty(of) => parameter_need_of(Some(of)),
        Position::Position(record) => record.parameter.clone(),
        Position::Union(union) => union.parameter.clone(),
        Position::OneOf(members) => {
            let mut cells = members.iter().map(|member| parameter_need_of(Some(member)));
            let first = cells.next()??;
            cells.all(|cell| cell.is_some_and(|cell| Rc::ptr_eq(&cell, &first))).then_some(first)
        }
        Position::Meta { .. } | Position::Handle(_) | Position::Extract { .. } | Position::Closure(_) | Position::Local(_) => None,
    }
}

/// `noteFieldsNeeded`: files that `position`'s record — when it is a
/// function's parameter — has its fields read by `consumer`.
pub fn note_fields_needed(position: Option<&Position>, consumer: impl FnOnce() -> String) {
    if let Some(need) = parameter_need_of(position) {
        let mut cell = need.borrow_mut();
        if cell.consumer.is_none() {
            cell.consumer = Some(consumer());
        }
    }
}

/// `reachedThrough`: the cell for what is reached through `need`'s
/// parameter — made on first ask; a reached cell is its own.
fn reached_through(need: &NeedRef) -> NeedRef {
    if need.borrow().through_edges {
        return need.clone();
    }
    let mut cell = need.borrow_mut();
    let (function, param) = (cell.function.clone(), cell.param.clone());
    cell.reached
        .get_or_insert_with(|| Rc::new(std::cell::RefCell::new(FieldsNeed { function, param, through_edges: true, ..FieldsNeed::default() })))
        .clone()
}

/// `withParameterOf`: `landing`, walked from `from`, carrying the cell for
/// what is reached through `from`'s parameter.
pub fn with_parameter_of(from: Option<&Position>, landing: Option<Position>) -> Option<Position> {
    let Some(need) = parameter_need_of(from) else { return landing };
    Some(match landing? {
        Position::MaybeEmpty(of) => Position::MaybeEmpty(Box::new(with_parameter_of(from, Some(*of.clone())).unwrap_or(*of))),
        Position::Position(record) => Position::Position(RecordPosition { parameter: Some(reached_through(&need)), ..record }),
        Position::Union(union) => Position::Union(UnionPosition { parameter: Some(reached_through(&need)), ..union }),
        other => other,
    })
}

/// `asParameter`: `position` as the type of parameter `param` of `function`,
/// carrying the parameter's cell (made on first ask, kept in `cells`). Only a
/// position or a union names a record a caller hands over.
pub fn as_parameter(position: Position, cells: &mut std::collections::HashMap<String, NeedRef>, function: &str, param: &str) -> Position {
    if !matches!(position, Position::Position(_) | Position::Union(_)) {
        return position;
    }
    let need = cells
        .entry(param.to_string())
        .or_insert_with(|| Rc::new(std::cell::RefCell::new(FieldsNeed { function: function.to_string(), param: param.to_string(), ..FieldsNeed::default() })))
        .clone();
    match position {
        Position::Position(record) => Position::Position(RecordPosition { parameter: Some(need), ..record }),
        Position::Union(union) => Position::Union(UnionPosition { parameter: Some(need), ..union }),
        other => other,
    }
}

/// `withoutParameter`: the record once it has left the body.
pub fn without_parameter(position: Position) -> Position {
    match position {
        Position::MaybeEmpty(of) => Position::MaybeEmpty(Box::new(without_parameter(*of))),
        Position::Position(record) => Position::Position(RecordPosition { parameter: None, ..record }),
        Position::Union(union) => Position::Union(UnionPosition { parameter: None, ..union }),
        Position::OneOf(members) => Position::OneOf(members.into_iter().map(without_parameter).collect()),
        other => other,
    }
}

/// Where in a parameter's value a record stands, as its cell is keyed and a
/// diagnostic names it: the parameter itself (`es`, every member of a list
/// alike) or one of its written record's keys (`box.es`).
pub struct ParamPlace<'a> {
    pub function: &'a str,
    pub param: String,
}

/// `asParameter` through a parameter's value type: every record the value
/// holds — a list's members at any depth, members that may be absent, a
/// written record's keys, one of several records' members — carries the
/// cell for its place, so a caller is held to what the body needs of each
/// as it is for a record parameter.
pub fn with_parameter_cells(ty: Ty, cells: &mut std::collections::HashMap<String, NeedRef>, place: &ParamPlace) -> Ty {
    let inner = |of: &Ty, cells: &mut std::collections::HashMap<String, NeedRef>| Rc::new(with_parameter_cells(of.clone(), cells, place));
    match ty {
        Ty::List { of, unordered } => Ty::List { of: inner(&of, cells), unordered },
        Ty::MaybeAbsent(of) => Ty::MaybeAbsent(inner(&of, cells)),
        Ty::Branded { of, brands } => Ty::Branded { of: inner(&of, cells), brands },
        Ty::Union(members) => Ty::Union(Rc::new(members.iter().map(|member| with_parameter_cells(member.clone(), cells, place)).collect())),
        Ty::Tuple { of, rest } => Ty::Tuple {
            of: Rc::new(of.iter().map(|slot| slot.clone().map(|slot| with_parameter_cells(slot, cells, place))).collect()),
            rest: rest.map(|rest| super::field::TupleRest { of: rest.of.map(|of| Rc::new(with_parameter_cells((*of).clone(), cells, place))), ..rest }),
        },
        Ty::Dict { of, shape } => Ty::Dict {
            of: inner(&of, cells),
            shape: shape.map(|shape| {
                Rc::new(
                    shape
                        .0
                        .iter()
                        .map(|(key, member)| {
                            let at = ParamPlace { function: place.function, param: format!("{}.{key}", place.param) };
                            (key.clone(), member.clone().map(|member| with_parameter_cells(member, cells, &at)))
                        })
                        .collect(),
                )
            }),
        },
        Ty::Record(Some(position)) => Ty::Record(Some(Rc::new(match (*position).clone() {
            Position::OneOf(members) => Position::OneOf(members.into_iter().map(|member| as_parameter(member, cells, place.function, &place.param)).collect()),
            position => as_parameter(position, cells, place.function, &place.param),
        }))),
        Ty::Record(None)
        | Ty::Text
        | Ty::Number
        | Ty::Boolean
        | Ty::Date
        | Ty::Datetime
        | Ty::File
        | Ty::Json
        | Ty::Absent
        | Ty::Never
        | Ty::Enum { .. }
        | Ty::Owned(_)
        | Ty::HeldRecord(_) => ty,
    }
}

/// `withoutParameter` through a value: the records a value holds once it
/// has left the body that took them, so a caller's use of what a function
/// hands back is never filed against that function's callers. A part with
/// no cell inside is kept, not copied: an inferred type shares its parts
/// (a closure's return nests the last one's), and each is met once.
pub fn without_parameter_cells(ty: Ty) -> Ty {
    let mut kept = std::collections::HashMap::new();
    stripped(&ty, &mut kept).unwrap_or(ty)
}

/// `ty` without its cells, or `None` where it holds none; every part is
/// met once, by where it is held (`kept`).
fn stripped(ty: &Ty, kept: &mut std::collections::HashMap<*const Ty, Option<Ty>>) -> Option<Ty> {
    if let Some(done) = kept.get(&std::ptr::from_ref(ty)) {
        return done.clone();
    }
    let done = stripped_once(ty, kept);
    kept.insert(std::ptr::from_ref(ty), done.clone());
    done
}

fn stripped_once(ty: &Ty, kept: &mut std::collections::HashMap<*const Ty, Option<Ty>>) -> Option<Ty> {
    let part = |of: &Rc<Ty>, kept: &mut std::collections::HashMap<*const Ty, Option<Ty>>| stripped(of, kept).map(Rc::new);
    match ty {
        Ty::List { of, unordered } => part(of, kept).map(|of| Ty::List { of, unordered: *unordered }),
        Ty::MaybeAbsent(of) => part(of, kept).map(Ty::MaybeAbsent),
        Ty::Branded { of, brands } => part(of, kept).map(|of| Ty::Branded { of, brands: brands.clone() }),
        Ty::Union(members) => {
            let changed: Vec<Option<Ty>> = members.iter().map(|member| stripped(member, kept)).collect();
            changed.iter().any(Option::is_some).then(|| Ty::Union(Rc::new(changed.into_iter().zip(members.iter()).map(|(new, old)| new.unwrap_or_else(|| old.clone())).collect())))
        }
        Ty::Tuple { of, rest } => {
            let slots: Vec<Option<Ty>> = of.iter().map(|slot| slot.as_ref().and_then(|slot| stripped(slot, kept))).collect();
            let rest_of = rest.as_ref().and_then(|rest| rest.of.as_ref()).and_then(|of| part(of, kept));
            (slots.iter().any(Option::is_some) || rest_of.is_some()).then(|| Ty::Tuple {
                of: Rc::new(slots.into_iter().zip(of.iter()).map(|(new, old)| new.or_else(|| old.clone())).collect()),
                rest: rest.clone().map(|rest| super::field::TupleRest { of: rest_of.or(rest.of), ..rest }),
            })
        }
        Ty::Dict { of, shape } => {
            let new_of = part(of, kept);
            let keys: Vec<Option<Ty>> = shape.iter().flat_map(|shape| shape.0.values()).map(|member| member.as_ref().and_then(|member| stripped(member, kept))).collect();
            let keys_changed = keys.iter().any(Option::is_some);
            (new_of.is_some() || keys_changed).then(|| Ty::Dict {
                of: new_of.unwrap_or_else(|| of.clone()),
                shape: match shape {
                    Some(shape) if keys_changed => Some(Rc::new(keys.into_iter().zip(shape.0.iter()).map(|(new, (key, old))| (key.clone(), new.or_else(|| old.clone()))).collect())),
                    _ => shape.clone(),
                },
            })
        }
        Ty::Record(Some(position)) => has_parameter_cell(position).then(|| Ty::Record(Some(Rc::new(without_parameter((**position).clone()))))),
        Ty::Record(None)
        | Ty::Text
        | Ty::Number
        | Ty::Boolean
        | Ty::Date
        | Ty::Datetime
        | Ty::File
        | Ty::Json
        | Ty::Absent
        | Ty::Never
        | Ty::Enum { .. }
        | Ty::Owned(_)
        | Ty::HeldRecord(_) => None,
    }
}

fn has_parameter_cell(position: &Position) -> bool {
    match position {
        Position::MaybeEmpty(of) => has_parameter_cell(of),
        Position::Position(record) => record.parameter.is_some(),
        Position::Union(union) => union.parameter.is_some(),
        Position::OneOf(members) => members.iter().any(has_parameter_cell),
        Position::Meta { .. } | Position::Handle(_) | Position::Extract { .. } | Position::Closure(_) | Position::Local(_) => false,
    }
}
