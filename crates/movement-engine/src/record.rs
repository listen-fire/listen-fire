//! Records held as values: the binding objects the TypeScript engine puts on
//! the value plane (a walk's landings read bare, `[a, b]` of two records, a
//! collection op's answer) and reads back with `bindingOf`, mirrored.
//!
//! To JavaScript a held record is a plain object (`String` prints
//! `[object Object]`, `Number` is NaN, `===` is identity). Every consumer
//! that asks `bindingOf` first reads it as the record it is instead: a field
//! read, a walk, `==` (identity, else a stored record's address), a spread or
//! `TEXT.PAIRS` (its fields), a block head (its landings).
//!
//! A record is a `Js::Record` and nothing else: a dict is data whatever
//! keys it carries, a `kind` naming a binding's included (Henry's ruling,
//! 2026-10-10: the content of data never changes how it is treated).

use std::rc::Rc;

use movement_parser::lowering::expression::{Expression, FilterOperator};

use crate::bindings::Binding;
use crate::eval::{ErrorClass, EvalError};
use crate::js::{self, Js, JsObject};

/// The binding's `kind`, as the TypeScript's object carries it.
pub fn kind_of(binding: &Binding) -> String {
    let kind = match binding {
        Binding::Value(_) => "value",
        Binding::Event => "event",
        Binding::Instance(_) => "instance",
        Binding::Opaque { .. } => "opaque",
        Binding::Movement(_) => "movement",
        Binding::Shape(_) => "shape",
        Binding::Plugin(_) => "plugin",
        Binding::Handle(_) => "handle",
        Binding::Node(_) => "nodePosition",
        Binding::Landed(_) => "sourcePosition",
        Binding::Positions(_) => "positions",
        Binding::Tuple(_) => "tuple",
        Binding::Closure(_) => "closure",
        Binding::Extracted { root: true, .. } => "extractRoot",
        Binding::Extracted { root: false, .. } => "extractPosition",
        Binding::ShapePosition(_) => "shapePosition",
        Binding::Resource(_) => "resource",
    };
    kind.to_string()
}

/// `describeBinding[binding.kind]`.
pub fn describe(binding: &Binding) -> String {
    crate::write::describe_binding(binding)
}

pub fn describe_kind(kind: &str) -> String {
    let described = match kind {
        "event" => "the movement parameter (the event position)",
        "instance" => "a constructed adapter instance",
        "handle" => "a write handle",
        "extractRoot" => "an extract result",
        "extractPosition" => "an extracted entity",
        "sourcePosition" => "a traversed source record",
        "resource" => "a resource",
        "blockMeta" => "a block meta-node",
        "positions" => "a block's returned records",
        "tuple" => "a combinator receipt",
        "closure" => "a closure",
        "value" => "a value binding",
        "shape" => "a shape declaration",
        "movement" => "a movement declaration",
        "shapePosition" => "an in-memory shape position",
        "nodePosition" => "a synthesised node",
        "plugin" => "a plugin",
        "opaque" => "an import",
        other => return other.to_string(),
    };
    described.to_string()
}

/// `bindingOf`: the record a value IS, where it is one. Only an engine
/// object is: a dict is data.
pub fn binding_of(value: &Js) -> Option<Binding> {
    match value {
        Js::Record(record) => Some((**record).clone()),
        _ => None,
    }
}

/// A record as the value a list, a map or a collection op holds it as: the
/// binding object itself.
pub fn held(binding: Binding) -> Js {
    Js::Record(Rc::new(binding))
}

/// The binding object a record IS to the TypeScript engine, for the kinds
/// whose object holds data only (the event, a shape position, a resource):
/// what a JSON writer prints, and, for the event, the descriptor a host is handed (`["x", id, descriptor]` on the
/// segment's wire). None for a kind whose
/// object holds what only an engine has (a read seam, a schema, code).
pub fn data_object(binding: &Binding) -> Option<Js> {
    let kind = ("kind", Js::str(kind_of(binding)));
    Some(crate::env::object_of(match binding {
        Binding::Event => vec![kind],
        Binding::ShapePosition(position) => vec![
            kind,
            ("shape", position.shape.clone()),
            ("node", position.node.clone()),
            ("fields", position.fields.clone()),
            ("fieldProvenance", position.field_provenance.clone()),
        ],
        Binding::Resource(resource) => vec![kind, ("resource", (**resource).clone())],
        _ => return None,
    }))
}

/// `bindValue`: a record binds as the record it is, anything else on the
/// value plane.
pub fn bind_value(value: Js, trail: Option<crate::env::Trail>, many: bool) -> Binding {
    match binding_of(&value) {
        Some(record) => record,
        None => Binding::Value(crate::env::ValueBinding { value, trail, many }),
    }
}

/// `holdsRecords` (serialize.ts): whether a record — one held as a value,
/// or a dict `bindingOf` takes for one — is anywhere inside the value,
/// through its lists and maps; a park writes a value holding one as the
/// recursive `recordValue` descriptor, and everything else as data.
pub fn holds_records(value: &Js) -> bool {
    if js::holds_itself(value) {
        return records_within(&js::acyclic(value));
    }
    records_within(value)
}

/// The walk, which asks about a circle once at the top: a value that holds no
/// circle holds none below it either.
fn records_within(value: &Js) -> bool {
    binding_of(value).is_some()
        || match value {
            Js::Array(list) => crate::deep::walking(|| list.items().iter().any(records_within)),
            Js::Object(dict) if js::is_dict(value) => crate::deep::walking(|| dict.entries().iter().any(|(_, item)| records_within(item))),
            _ => false,
        }
}

/// `heldRecords`: the record(s) a value binding holds, as the binding a walk
/// starts from. A read that walks (a hop, or an `EXISTS` that hops or
/// filters) always starts from what `walk_starts` finds, none included. A
/// field read off a list of records (`row = a-[:E]->` then `row.F`) reads
/// each record's field, as the walk the list was bound from reads it in
/// place (`a-[:E]->.F`). Any other read takes one record as itself and a
/// list as the value it is.
pub fn held_records(value: &Js, expr: &Expression) -> Option<Binding> {
    let Expression::Traverse { steps, expression, .. } = expr else { return None };
    let walks = !steps.is_empty() || matches!(expression.as_ref(), Expression::Exists { steps, where_ } if !steps.is_empty() || where_.is_some());
    if walks {
        let mut starts = walk_starts(value);
        return Some(if starts.len() == 1 && !matches!(value, Js::Array(_)) { starts.remove(0) } else { Binding::Positions(starts) });
    }
    match value {
        Js::Array(list)
            if (crate::eval::field_terminal(expression).is_some() || crate::filter::held_members(expression).is_some())
                && holds_only_records(value) =>
        {
            Some(Binding::Positions(walk_starts(value)))
        }
        Js::Array(_) => None,
        _ => binding_of(value),
    }
}

/// Where a walk off a value starts: the record it holds, or each record
/// member of a list it holds, at any depth of nested lists. Anything else
/// (nothing, a map, a text, a list's other members) holds no record, so
/// contributes nothing to walk from: a walk from it reaches nothing, as a
/// walk from the event that finds no edge does.
pub fn walk_starts(value: &Js) -> Vec<Binding> {
    match value {
        Js::Array(list) => crate::deep::walking(|| list.items().iter().flat_map(walk_starts).collect()),
        other => binding_of(other).into_iter().collect(),
    }
}

/// Whether a list holds nothing but records, nested lists of them and absent
/// members (none at all included): the lists a field read reaches every
/// record of, as the checker types it, so an empty list reads as an empty
/// list of fields. A list that mixes in anything else is the value it is.
fn holds_only_records(value: &Js) -> bool {
    match value {
        Js::Array(list) => crate::deep::walking(|| list.items().iter().all(holds_only_records)),
        Js::Null | Js::Undefined => true,
        other => binding_of(other).is_some(),
    }
}

/// `readBindingField`'s value case: an object's field (its prototype's
/// names included), `?? null`; anything else null.
pub fn project(value: &Js, field: &str) -> Js {
    match value {
        Js::Object(object) => nullish_to_null(js::object_property(object, field)),
        Js::File(file) => nullish_to_null(js::object_property(&file.display, field)),
        _ => Js::Null,
    }
}

fn nullish_to_null(value: Js) -> Js {
    if value.is_nullish() { Js::Null } else { value }
}

/// `BINDING_IS_POSITION`: a record, the kinds a list literal holds as
/// themselves. A kind the table does not own reads `Object.prototype`'s
/// member, which is truthy.
pub fn is_position(binding: &Binding) -> bool {
    match binding {
        Binding::Event
        | Binding::Handle(_)
        | Binding::Extracted { .. }
        | Binding::Landed(_)
        | Binding::Positions(_)
        | Binding::Node(_)
        | Binding::ShapePosition(_)
        | Binding::Resource(_) => true,
        Binding::Instance(_) | Binding::Value(_) | Binding::Shape(_) | Binding::Movement(_) | Binding::Plugin(_) | Binding::Opaque { .. } | Binding::Tuple(_) | Binding::Closure(_) => false,
    }
}

/// `isOneRecord`: what a name bound to a record reads as bare. A kind the
/// switch does not list reaches its default arm, `neverAsAny(binding)`,
/// which hands the (truthy) binding back.
pub fn is_one_record(binding: &Binding) -> bool {
    match binding {
        Binding::Handle(_) | Binding::Extracted { .. } | Binding::Landed(_) | Binding::Node(_) | Binding::ShapePosition(_) | Binding::Resource(_) => true,
        Binding::Event | Binding::Instance(_) | Binding::Positions(_) | Binding::Value(_) | Binding::Shape(_) | Binding::Movement(_)
        | Binding::Plugin(_) | Binding::Opaque { .. } | Binding::Tuple(_) | Binding::Closure(_) => false,
    }
}

/// `Object.hasOwn(binding, key) ? binding[key] : null`: `AT` over a record,
/// which `isDictValue` takes for a dict. Its `kind`, and the scalars the
/// binding object owns; an internal object it owns is the TypeScript
/// engine's own currency, which this engine does not hand out.
pub fn own_property(binding: &Binding, key: &str) -> Result<Js, EvalError> {
    if key == "kind" {
        return Ok(Js::str(kind_of(binding)));
    }
    let internal = |what: &str| {
        Err(EvalError::engine(
            "MOVENG_UNSUPPORTED",
            format!("reading the '{what}' a record holds as a map's key is not supported by the movement engine yet"),
        ))
    };
    match (binding, key) {
        (Binding::ShapePosition(position), "shape") => Ok(position.shape.clone()),
        (Binding::ShapePosition(position), "node") => Ok(position.node.clone()),
        (Binding::ShapePosition(position), "fields") => Ok(position.fields.clone()),
        (Binding::ShapePosition(position), "fieldProvenance") => Ok(position.field_provenance.clone()),
        (Binding::Resource(resource), "resource") => Ok((**resource).clone()),
        (Binding::Value(value), "value") => Ok(value.value.clone()),
        (Binding::Value(_), "provenance") => internal("provenance"),
        (Binding::Handle(handle), "targetType") => Ok(Js::str(handle.target_type.clone())),
        (Binding::Handle(handle), "handle") => Ok(handle.record().object.clone()),
        (Binding::Handle(_), "graph") => internal("graph"),
        (Binding::Landed(landed), "position") => Ok(landed.position().clone()),
        (Binding::Landed(landed), "edgeProperties") if landed.edge_properties.is_some() => Ok(landed.edge_properties.clone().unwrap_or(Js::Null)),
        (Binding::Landed(_), "read") => internal("read"),
        (Binding::Node(node), "landedOn") => Ok(node.borrow().landed_on.clone().map_or(Js::Null, Js::str)),
        (Binding::Node(node), "fieldOrder") => Ok(Js::array(node.borrow().field_order.iter().cloned().map(Js::str).collect())),
        (Binding::Node(_), what @ ("fields" | "fieldProvenance" | "edges")) => internal(what),
        (Binding::Extracted { .. }, "emission") => internal("emission"),
        (Binding::Positions(landings), "landings") => Ok(Js::array(landings.iter().cloned().map(held).collect())),
        (Binding::Instance(instance), "name") => Ok(Js::str(instance.name.clone())),
        (Binding::Instance(instance), "adapterSlug") => Ok(Js::str(instance.adapter_slug.clone())),
        // Never its credential's name: a credential is never a value, so an
        // instance held as one does not hand it out.
        (Binding::Instance(_), what @ ("constructionConfig" | "schema")) => internal(what),
        (Binding::Plugin(name), "plugin") => Ok(Js::str(name.clone())),
        (Binding::Movement(_), what @ ("declaration" | "fileEnv")) => internal(what),
        (Binding::Shape(_), "declaration") => internal("declaration"),
        _ => Ok(Js::Null),
    }
}

/// `compareRecords`: `==` / `!=` of two values either of which is a
/// record, by identity (`sameRecord`); `None` where neither is one, or for
/// any other operator, which the shared comparator answers.
pub fn compare_records(left: &Js, op: FilterOperator, right: &Js) -> Result<Option<bool>, EvalError> {
    let (a, b) = (binding_of(left), binding_of(right));
    if a.is_none() && b.is_none() {
        return Ok(None);
    }
    if !matches!(op, FilterOperator::Eq | FilterOperator::Neq) {
        return Ok(None);
    }
    let same = match (&a, &b) {
        (Some(a), Some(b)) => same_record(a, b),
        _ => false,
    };
    Ok(Some(if op == FilterOperator::Eq { same } else { !same }))
}

/// `sameRecord`: one binding object, or two reads of one stored record (its
/// address).
fn same_record(a: &Binding, b: &Binding) -> bool {
    if a.is(b) {
        return true;
    }
    let Some(first) = address(a) else { return false };
    address(b).is_some_and(|other| other == first)
}

/// `recordAddress`: a stable record's `adapterType:recordType:recordId`, a
/// handle's `adapterType:externalId`; none for a record the run built.
pub(crate) fn address(binding: &Binding) -> Option<String> {
    let text = |value: Js| value.to_js_string();
    match binding {
        Binding::Landed(landed) => {
            let position = &landed.position();
            let identity = crate::unique::get(position, "identity");
            if !matches!(crate::unique::get(&identity, "kind"), Js::String(kind) if kind == "stable") {
                return None;
            }
            Some(format!(
                "{}:{}:{}",
                text(crate::unique::get(position, "adapterType")),
                text(crate::unique::get(position, "recordType")),
                text(crate::unique::get(&identity, "recordId"))
            ))
        }
        // A snapshot (`-[:@old]->`) is a record as it once stood, not a
        // live position: equal only to itself.
        Binding::Handle(handle) => {
            let record = handle.record();
            if matches!(record.get("snapshot"), Js::Bool(true)) {
                return None;
            }
            Some(format!("{}:{}", text(record.get("adapterType")), text(record.get("externalId"))))
        }
        _ => None,
    }
}

/// `value[key]` as JavaScript reads it: the TypeError it throws off
/// nothing.
pub fn get(value: &Js, key: &str) -> Result<Js, EvalError> {
    match value {
        Js::Undefined | Js::Null => Err(type_error(&format!("Cannot read properties of {} (reading '{key}')", value.to_js_string()))),
        Js::Object(object) => Ok(js::object_property(object, key)),
        // A file's members, as a property of the TypeScript's file object.
        Js::File(file) => Ok(js::object_property(&file.display, key)),
        Js::Record(record) => match own_property(record, key)? {
            Js::Null if !matches!(key, "kind") => Ok(Js::Undefined),
            found => Ok(found),
        },
        Js::Array(list) if key == "length" => Ok(Js::Number(list.items().len() as f64)),
        Js::Array(list) => Ok(key.parse::<usize>().ok().and_then(|i| list.items().get(i).cloned()).unwrap_or(Js::Undefined)),
        // What a person sees as one character, as `Text.length` counts.
        Js::String(text) if key == "length" => Ok(Js::Number(crate::text_builtins::length(text.as_str()) as f64)),
        _ => Ok(Js::Undefined),
    }
}

pub fn type_error(message: &str) -> EvalError {
    EvalError::Thrown { class: ErrorClass::TypeError, message: message.to_string() }
}

fn unsupported(construct: &str, detail: Option<&str>) -> EvalError {
    EvalError::engine(
        "MOVENG_UNSUPPORTED",
        match detail {
            Some(detail) => format!("{construct} is not supported by the movement engine yet ({detail})"),
            None => format!("{construct} is not supported by the movement engine yet"),
        },
    )
}

/// `describeHeldValue`.
fn describe_held_value(value: &Js) -> String {
    match value {
        Js::Undefined | Js::Null => "nothing".into(),
        Js::Array(_) => "a list that is not all records".into(),
        other => format!("a {}", other.type_of()),
    }
}

/// `isDictValue`: a plain keyed object (a binding object is one too).
pub fn is_dict(value: &Js) -> bool {
    matches!(value, Js::Object(_) | Js::Record(_))
}

/// `recordFields`: a record's whole dot plane as a plain map, in the order
/// its kind declares its fields; a system's record has no field list in
/// hand.
pub fn fields_of(binding: &Binding) -> Result<JsObject, EvalError> {
    let mut fields = JsObject::new();
    match binding {
        Binding::Node(node) => {
            let node = node.borrow();
            for field in &node.field_order {
                fields.set(field.clone(), nullish_to_null(object_field(&node.fields, field)));
            }
        }
        Binding::Extracted { emission, .. } => {
            for (key, value) in emission.fields.entries() {
                fields.set(key.clone(), value.clone());
            }
        }
        Binding::Handle(handle) => {
            let record = handle.record();
            let written = record.get("writtenValues");
            if let Js::Object(written) = &written {
                for (key, value) in written.entries() {
                    fields.set(key.clone(), value.clone());
                }
            }
            // `omitKeys({...foundData, ...resultData}, writtenValues)`: a key
            // `in` the written values (their prototype's names too) is the
            // written one.
            let mut data = JsObject::new();
            for bag in ["foundData", "resultData"] {
                spread(&mut data, &record.get(bag));
            }
            for (key, value) in data.entries() {
                let written_key = matches!(&written, Js::Object(w) if w.get(key).is_some());
                if !written_key {
                    fields.set(key.clone(), value.clone());
                }
            }
        }
        Binding::Value(value) => match &value.value {
            Js::Object(dict) => {
                for (key, item) in dict.entries() {
                    fields.set(key.clone(), item.clone());
                }
            }
            other => return Err(unsupported(&format!("reading every field of {}", describe_held_value(other)), None)),
        },
        Binding::Landed(_) | Binding::Event => {
            return Err(unsupported(
                &format!("reading every field of {}", describe(binding)),
                Some("a system record has no field list in hand — build a dict of the fields you want, `{ name: r.name, … }`"),
            ));
        }
        Binding::Positions(_)
        | Binding::Instance(_)
        | Binding::Shape(_)
        | Binding::Movement(_)
        | Binding::Plugin(_)
        | Binding::Opaque { .. }
        | Binding::Tuple(_)
        | Binding::Closure(_) => {
            return Err(unsupported(&format!("reading every field of {}", describe(binding)), None));
        }
        Binding::ShapePosition(position) => spread(&mut fields, &position.fields),
        Binding::Resource(resource) => spread(&mut fields, &get(resource, "data").unwrap_or(Js::Undefined)),
    }
    Ok(fields)
}

/// `{...value}` of an object, into `fields`.
fn spread(fields: &mut JsObject, value: &Js) {
    if let Js::Object(source) = value {
        for (key, item) in source.entries() {
            fields.set(key.clone(), item.clone());
        }
    }
}

fn object_field(object: &JsObject, field: &str) -> Js {
    js::object_property(object, field)
}

/// `object[field] ?? null` on a map the engine holds as an object.
pub fn project_object(object: &JsObject, field: &str) -> Js {
    nullish_to_null(js::object_property(object, field))
}

/// `plainValueOf`: a value with every record inside it read down to plain
/// data — its fields, and one key per edge it carries holding what landed
/// there as a list.
pub fn plain_value_of(value: &Js) -> Result<Js, EvalError> {
    // `plainValueOf` recurses through a list that holds itself until V8's
    // stack runs out.
    if js::holds_itself(value) {
        let thrown = js::stack_overflow();
        return Err(EvalError::Thrown { class: ErrorClass::RangeError, message: thrown.message });
    }
    plain_value(value, &mut Reading::within(Within { levels: usize::MAX, bytes: usize::MAX }), 0).map_err(|unread| match unread {
        Unread::Failed(error) => error,
        Unread::TooDeep => unreachable!("no value nests usize::MAX levels deep"),
        Unread::TooLarge => unreachable!("no value is usize::MAX bytes"),
    })
}

/// How far a reading of a value for its host may go.
#[derive(Clone, Copy)]
pub struct Within {
    /// How deep its plain data may nest (where anything in it sits more than
    /// that many levels under it, as `env::nests_too_deep` counts).
    pub levels: usize,
    /// How many bytes its JSON may take, counted as the reading goes: a
    /// lower bound of what writing it takes, never more.
    pub bytes: usize,
}

/// A value as read for its host, or where the reading stopped.
pub enum Plain {
    Value(Js),
    /// Its plain data nests past `Within::levels`.
    TooDeep,
    /// Its JSON would take more than `Within::bytes`.
    TooLarge,
}

/// `plain_value_of`, held to `within`. The reading counts as it goes and
/// stops at the first bound it passes, so what it costs follows the bounds,
/// never the value: a value that holds itself is as deep as it is read, and
/// one that holds the same list many times over is as large as it is read.
pub fn plain_value_within(value: &Js, within: Within) -> Result<Plain, EvalError> {
    match plain_value(value, &mut Reading::within(within), 0) {
        Ok(plain) => Ok(Plain::Value(plain)),
        Err(Unread::TooDeep) => Ok(Plain::TooDeep),
        Err(Unread::TooLarge) => Ok(Plain::TooLarge),
        Err(Unread::Failed(error)) => Err(error),
    }
}

/// A reading down a value: the records it is inside, how deep it may go,
/// and how many bytes of JSON it has counted.
struct Reading {
    path: Vec<Binding>,
    levels: usize,
    bytes: usize,
    counted: usize,
}

impl Reading {
    fn within(within: Within) -> Reading {
        Reading { path: Vec::new(), levels: within.levels, bytes: within.bytes, counted: 0 }
    }

    /// Counts `bytes` more of the JSON being read; past the bound, stops.
    fn count(&mut self, bytes: usize) -> Result<(), Unread> {
        self.counted = self.counted.saturating_add(bytes);
        if self.counted > self.bytes {
            return Err(Unread::TooLarge);
        }
        Ok(())
    }
}

/// Why a reading stopped.
enum Unread {
    Failed(EvalError),
    /// It went past its levels.
    TooDeep,
    /// It counted past its bytes.
    TooLarge,
}

impl From<EvalError> for Unread {
    fn from(error: EvalError) -> Self {
        Unread::Failed(error)
    }
}

/// `depth`: how many lists and maps of the plain data `value` sits in.
fn plain_value(value: &Js, reading: &mut Reading, depth: usize) -> Result<Js, Unread> {
    if depth > reading.levels {
        return Err(Unread::TooDeep);
    }
    crate::deep::walking(|| plain_value_step(value, reading, depth))
}

fn plain_value_step(value: &Js, reading: &mut Reading, depth: usize) -> Result<Js, Unread> {
    if let Some(record) = binding_of(value) {
        return plain_record(&record, reading, depth);
    }
    // At most what JSON writes of it, so the count never refuses a value
    // that fits: `[]` or `{}` and a comma between members, `"key":` for a
    // member of a map, a text and its quotes, one byte for any other value.
    // A record is counted the same way (`plain_record_within`).
    match value {
        Js::Array(list) => {
            reading.count(2 + list.items().len().saturating_sub(1))?;
            Ok(Js::array(list.items().iter().map(|item| plain_value(item, reading, depth + 1)).collect::<Result<_, _>>()?))
        }
        // `isDictValue`: an object a prototype was assigned to is handed on
        // as it is.
        Js::Object(dict) if js::is_dict(value) => {
            // A member holding `undefined` is not written (crate::env).
            let written = dict.entries().iter().filter(|(_, item)| !matches!(item, Js::Undefined)).count();
            reading.count(2 + written.saturating_sub(1))?;
            let mut out = JsObject::new();
            for (key, item) in dict.entries() {
                if !matches!(item, Js::Undefined) {
                    reading.count(key.len() + 3)?;
                }
                out.set(key.clone(), plain_value(item, reading, depth + 1)?);
            }
            Ok(Js::object(out))
        }
        Js::String(text) => {
            reading.count(text.as_str().len() + 2)?;
            Ok(value.clone())
        }
        Js::Undefined => Ok(Js::Undefined),
        other => {
            reading.count(1)?;
            Ok(other.clone())
        }
    }
}

fn plain_record(binding: &Binding, reading: &mut Reading, depth: usize) -> Result<Js, Unread> {
    if depth > reading.levels {
        return Err(Unread::TooDeep);
    }
    if reading.path.iter().any(|seen| seen.is(binding)) {
        return Err(unsupported("writing out a record that contains itself through its edges", None).into());
    }
    reading.path.push(binding.clone());
    let plain = plain_record_within(binding, reading, depth);
    reading.path.pop();
    plain
}

fn plain_record_within(binding: &Binding, reading: &mut Reading, depth: usize) -> Result<Js, Unread> {
    match binding {
        Binding::Positions(landings) => {
            reading.count(2 + landings.len().saturating_sub(1))?;
            return Ok(Js::array(landings.iter().map(|l| plain_record(l, reading, depth + 1)).collect::<Result<_, _>>()?));
        }
        Binding::Value(value) => return plain_value(&value.value, reading, depth),
        _ => {}
    }
    // `plain[field] = …`: assigned, as `plainRecordOf` does.
    reading.count(2)?;
    let mut plain = JsObject::new();
    for (field, member) in fields_of(binding)?.entries() {
        if !matches!(member, Js::Undefined) {
            reading.count(field.len() + 3)?;
        }
        plain.set(field.clone(), plain_value(member, reading, depth + 1)?);
    }
    // What landed on an edge is a list under the record's key for it.
    let landed_depth = depth + 2;
    let mut edges: Vec<(String, Js)> = Vec::new();
    match binding {
        Binding::Node(node) => {
            let held: Vec<(String, crate::bindings::Edge)> = node.borrow().edges.clone();
            for (name, edge) in held {
                reading.count(name.len() + 5 + edge.landings.len().saturating_sub(1))?;
                let landed = edge.landings.iter().map(|l| plain_record(l, reading, landed_depth)).collect::<Result<Vec<_>, _>>()?;
                edges.push((name, Js::array(landed)));
            }
        }
        Binding::Extracted { emission, .. } => {
            for (name, children) in &emission.children {
                reading.count(name.len() + 5 + children.len().saturating_sub(1))?;
                let landed = children
                    .iter()
                    .map(|child| plain_record(&Binding::Extracted { emission: child.clone(), root: false, id: crate::bindings::Identity::new() }, reading, landed_depth))
                    .collect::<Result<Vec<_>, _>>()?;
                edges.push((name.clone(), Js::array(landed)));
            }
        }
        _ => {}
    }
    // An edge's list is a level of its own, empty or not.
    if !edges.is_empty() && depth + 1 > reading.levels {
        return Err(Unread::TooDeep);
    }
    for (name, landed) in edges {
        if plain.get(&name).is_some() {
            return Err(unsupported(&format!("writing out a record whose field and edge are both called '{name}'"), None).into());
        }
        plain.set(name, landed);
    }
    Ok(Js::object(plain))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn a_deep_value_is_searched_for_records_without_ending_the_process() {
        use crate::deep::testing::{nested_lists, nested_maps, on_a_small_stack};
        let (without, with_in_lists, with_in_maps) = on_a_small_stack(|| {
            let record = held(Binding::Event);
            (holds_records(&nested_lists(Js::Number(1.0))), holds_records(&nested_lists(record.clone())), holds_records(&nested_maps(record)))
        });
        assert!(!without);
        assert!(with_in_lists);
        assert!(with_in_maps);
    }

    /// A value read within some levels is read whole up to them and stops
    /// past them, counting each list and map of its plain data: a record's
    /// fields map, a list of records, and a list or map the value holds.
    #[test]
    fn a_value_read_within_levels_stops_past_them() {
        use crate::env::{ValueBinding, object_of};
        let leaf = Js::array(vec![]);
        // A list of one record whose fields are `{ v: inside }`: two levels.
        let in_records = |levels: usize| {
            (0..levels / 2).fold(leaf.clone(), |inside, _| {
                held(Binding::Positions(vec![Binding::Value(ValueBinding { value: object_of(vec![("v", inside)]), trail: None, many: false })]))
            })
        };
        // A record holding a list of a map: two levels, as a record held as
        // a value is its value.
        let mixed = |levels: usize| {
            (0..levels / 2).fold(leaf.clone(), |inside, _| {
                held(Binding::Value(ValueBinding { value: Js::array(vec![object_of(vec![("v", inside)])]), trail: None, many: false }))
            })
        };
        fn levels_under(value: &Js) -> usize {
            let deepest = |members: Vec<Js>| members.iter().map(|member| 1 + levels_under(member)).max().unwrap_or(0);
            match value {
                Js::Array(list) => deepest(list.items().clone()),
                Js::Object(map) => deepest(map.entries().iter().map(|(_, member)| member.clone()).collect()),
                _ => 0,
            }
        }
        let lists = |levels: usize| (0..levels).fold(leaf.clone(), |inside, _| Js::array(vec![inside]));
        for (shape, build, per) in [("records", &in_records as &dyn Fn(usize) -> Js, 2), ("mixed", &mixed, 2), ("lists", &lists, 1)] {
            let levels = 60;
            let within = Within { levels, bytes: usize::MAX };
            let Plain::Value(whole) = plain_value_within(&build(levels), within).unwrap() else { panic!("{shape}: at the limit") };
            assert_eq!(levels_under(&whole), levels, "{shape}");
            assert!(matches!(plain_value_within(&build(levels + per), within).unwrap(), Plain::TooDeep), "{shape}: past the limit");
        }
        // A list that holds itself is as deep as it is read.
        let circle = Js::array(vec![]);
        if let Js::Array(list) = &circle {
            list.push(circle.clone());
        }
        assert!(matches!(plain_value_within(&circle, Within { levels: 100, bytes: usize::MAX }).unwrap(), Plain::TooDeep));
    }

    /// The count is never more than what JSON writes, so a value exactly as
    /// large as the bound is read whole and one byte less refuses it.
    #[test]
    fn a_reading_counts_no_more_than_the_json_of_what_it_read() {
        use crate::env::object_of;
        let value = Js::array(vec![object_of(vec![("a", Js::str("xy")), ("bc", Js::Number(1.0)), ("gone", Js::Undefined)]), Js::Null, Js::array(vec![])]);
        // `[{"a":"xy","bc":1},null,[]]`, counting a number and null as one byte each.
        let at_least = r#"[{"a":"xy","bc":1},n,[]]"#.len();
        assert!(matches!(plain_value_within(&value, Within { levels: 10, bytes: at_least }).unwrap(), Plain::Value(_)));
        assert!(matches!(plain_value_within(&value, Within { levels: 10, bytes: at_least - 1 }).unwrap(), Plain::TooLarge));
    }

    /// A value holding the same list twice at each of 60 levels is 2^60
    /// members written out, and a handful in memory: the reading stops at
    /// its bound, having read about that many bytes' worth.
    #[test]
    fn a_value_that_shares_its_members_is_read_no_further_than_its_bound() {
        let shared = (0..60).fold(Js::array(vec![Js::Number(1.0)]), |inside, _| Js::array(vec![inside.clone(), inside]));
        let started = std::time::Instant::now();
        assert!(matches!(plain_value_within(&shared, Within { levels: 100, bytes: 100_000 }).unwrap(), Plain::TooLarge));
        assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
    }

    /// An instance held as a value hands out its name and its adapter, never
    /// the name of the credential it was set up with.
    #[test]
    fn an_instance_never_hands_out_its_credential_name() {
        let instance = crate::bindings::InstanceBinding {
            name: "crm".into(),
            adapter_slug: "attio".into(),
            credential_name: Some("acme".into()),
            construction_config: Vec::new(),
            schema: None,
        };
        let record = Binding::Instance(std::rc::Rc::new(instance));
        assert!(matches!(own_property(&record, "name").unwrap(), Js::String(name) if name.as_str() == "crm"));
        assert!(matches!(own_property(&record, "adapterSlug").unwrap(), Js::String(slug) if slug.as_str() == "attio"));
        assert!(matches!(own_property(&record, "credentialName").unwrap(), Js::Null));
        assert!(matches!(get(&held(record), "credentialName").unwrap(), Js::Undefined));
    }

    /// A walk off a value starts from the records it holds: one record is
    /// itself, a list its record members; nothing, a map or a text holds none.
    #[test]
    fn a_walk_off_a_value_starts_from_the_records_it_holds() {
        let record = held(Binding::Event);
        let walk = Expression::Traverse {
            alias_root: Some("v".into()),
            steps: Vec::new(),
            expression: Box::new(Expression::Exists { steps: Vec::new(), where_: Some(Box::new(Expression::stat(movement_parser::lowering::expression::StaticValue::Bool(true)))) }),
            optional: false,
        };
        let starts = |value: Js| match held_records(&value, &walk) {
            Some(Binding::Positions(landings)) => landings.len(),
            Some(_) => 1,
            None => panic!("a walk always has a start"),
        };
        assert!(matches!(held_records(&record, &walk), Some(Binding::Event)));
        assert_eq!(starts(Js::array(vec![record.clone(), Js::str("x"), Js::Null, record.clone()])), 2);
        assert_eq!(starts(Js::array(vec![])), 0);
        assert_eq!(starts(Js::Null), 0);
        assert_eq!(starts(Js::Undefined), 0);
        assert_eq!(starts(Js::object(JsObject::new())), 0);
        // A read that does not walk takes a list as the value it is.
        let bare = Expression::Traverse { alias_root: Some("v".into()), steps: Vec::new(), expression: Box::new(Expression::Exists { steps: Vec::new(), where_: None }), optional: false };
        assert!(held_records(&Js::array(vec![record.clone()]), &bare).is_none());
        assert!(matches!(held_records(&record, &bare), Some(Binding::Event)));
        // A field read off a list of records reads each record's; off a list
        // holding anything else, the list's own (none).
        let field = Expression::Traverse { alias_root: Some("v".into()), steps: Vec::new(), expression: Box::new(Expression::Property { property_type_id: "Name".into(), field_only: false }), optional: false };
        assert!(matches!(held_records(&Js::array(vec![record.clone(), record.clone()]), &field), Some(Binding::Positions(landings)) if landings.len() == 2));
        assert!(held_records(&Js::array(vec![record.clone(), Js::str("x")]), &field).is_none());
    }

    fn name_read() -> Expression {
        Expression::Traverse { alias_root: Some("v".into()), steps: Vec::new(), expression: Box::new(Expression::Property { property_type_id: "Name".into(), field_only: false }), optional: false }
    }

    #[test]
    fn a_walk_starts_from_every_record_at_any_depth() {
        let record = held(Binding::Event);
        let nested = Js::array(vec![Js::array(vec![record.clone()]), Js::array(vec![record.clone(), Js::Null, Js::str("x")])]);
        assert_eq!(walk_starts(&nested).len(), 2);
    }

    #[test]
    fn a_field_read_off_a_list_skips_absent_members() {
        let list = Js::array(vec![held(Binding::Event), Js::Null]);
        let read = held_records(&list, &name_read());
        assert!(matches!(read, Some(Binding::Positions(landings)) if landings.len() == 1));
    }

    #[test]
    fn a_field_read_off_a_list_of_lists_reads_each_record() {
        let record = held(Binding::Event);
        let list = Js::array(vec![Js::array(vec![record.clone()]), Js::array(vec![record.clone()])]);
        assert!(matches!(held_records(&list, &name_read()), Some(Binding::Positions(landings)) if landings.len() == 2));
        assert!(matches!(held_records(&Js::array(vec![Js::Null]), &name_read()), Some(Binding::Positions(landings)) if landings.is_empty()));
        assert!(held_records(&Js::array(vec![held(Binding::Event), Js::str("x")]), &name_read()).is_none());
    }

    /// A dict is data whatever its `kind` says: a binding kind, an
    /// `Object.prototype` name, anything.
    #[test]
    fn a_dict_is_never_a_record_whatever_its_kind() {
        let with_kind = |kind: &str| {
            let mut o = JsObject::new();
            o.set("kind".into(), Js::str(kind));
            Js::object(o)
        };
        for kind in ["event", "handle", "lazyWalk", "callback", "closure", "positions", "toString", "constructor", "__proto__", "nope"] {
            assert!(binding_of(&with_kind(kind)).is_none(), "{kind}");
        }
        assert!(binding_of(&held(Binding::Event)).is_some());
    }


    /// `===` of two binding objects is identity: a clone is the same object.
    #[test]
    fn records_compare_by_identity_or_address() {
        let node = Binding::Node(Rc::new(std::cell::RefCell::new(crate::bindings::Node::default())));
        let other = Binding::Node(Rc::new(std::cell::RefCell::new(crate::bindings::Node::default())));
        let held = |b: &Binding| held(b.clone());
        assert_eq!(compare_records(&held(&node), FilterOperator::Eq, &held(&node)).unwrap(), Some(true));
        assert_eq!(compare_records(&held(&node), FilterOperator::Eq, &held(&other)).unwrap(), Some(false));
        assert_eq!(compare_records(&held(&node), FilterOperator::Neq, &Js::Number(1.0)).unwrap(), Some(true));
        assert_eq!(compare_records(&held(&node), FilterOperator::Gt, &held(&node)).unwrap(), None);
        assert_eq!(compare_records(&Js::Number(1.0), FilterOperator::Eq, &Js::Number(1.0)).unwrap(), None);
    }
}
