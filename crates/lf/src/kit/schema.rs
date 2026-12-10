//! A small checker that holds a JSON value to the subset of OpenAPI schemas vendors use,
//! with one rule JSON Schema lacks: a field the schema does not name fails.

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::OnceLock;

use serde_json::{Map, Value};

#[derive(Debug, Default)]
pub struct Checked {
    pub failures: Vec<String>,
    /// (keyword, schema pointer) of what the checker does not handle; named, never a failure.
    pub could_not_check: BTreeSet<(String, String)>,
}

impl Checked {
    fn could_not(&mut self, keyword: &str, pointer: &str) {
        self.could_not_check.insert((keyword.to_string(), pointer.to_string()));
    }
}

/// Which way the checked message goes: a request body or parameter, or a vendor's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Request,
    Answer,
}

/// Where each object of a document sits (`#/components/schemas/X`), found by one walk of the document on first use.
#[derive(Default)]
pub struct Pointers(OnceLock<HashMap<usize, String>>);

impl Pointers {
    fn of(&self, document: &Value, schema: &Value) -> String {
        fn index(at: &Value, pointer: &mut String, into: &mut HashMap<usize, String>) {
            let members: Vec<(String, &Value)> = match at {
                Value::Object(map) => {
                    into.insert(std::ptr::from_ref(at) as usize, pointer.clone());
                    map.iter().map(|(key, v)| (key.replace('~', "~0").replace('/', "~1"), v)).collect()
                }
                Value::Array(items) => items.iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
                Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => return,
            };
            let before = pointer.len();
            for (key, member) in members {
                pointer.push('/');
                pointer.push_str(&key);
                index(member, pointer, into);
                pointer.truncate(before);
            }
        }
        let found = self.0.get_or_init(|| {
            let mut into = HashMap::new();
            index(document, &mut "#".to_string(), &mut into);
            into
        });
        found.get(&(std::ptr::from_ref(schema) as usize)).cloned().unwrap_or_else(|| "#".to_string())
    }
}

pub struct Schemas<'d> {
    document: &'d Value,
    direction: Direction,
    pointers: &'d Pointers,
    spent: Cell<usize>,
}

const MAX_DEPTH: usize = 64;
/// Schema visits one `check` may make. A branching reference cycle would otherwise fan out to 2^64 visits before the depth limit;
/// one message of a few thousand objects, even nested a dozen levels deep, stays under a hundred thousand; the cap keeps a cycle under a second.
const MAX_VISITS: usize = 500_000;

const HANDLED: [&str; 11] = ["type", "nullable", "properties", "required", "items", "enum", "allOf", "oneOf", "anyOf", "$ref", "additionalProperties"];
const ANNOTATIONS: [&str; 10] = ["description", "title", "example", "examples", "default", "deprecated", "readOnly", "writeOnly", "externalDocs", "xml"];

struct Node<'n> {
    schema: &'n Value,
    pointer: String,
}

impl Node<'_> {
    fn child(&self, segments: &[&str]) -> String {
        segments.iter().fold(self.pointer.clone(), |pointer, segment| format!("{pointer}/{}", segment.replace('~', "~0").replace('/', "~1")))
    }
}

struct Spot<'v> {
    value: &'v Value,
    path: String,
    /// Whether a field no property names fails here; off for the parts of an `allOf`, whose merged set decides.
    strict: bool,
    depth: usize,
    /// What the enclosing object already names, for the forms of a `oneOf` / `anyOf` it holds.
    inherited: Option<Rc<Known>>,
}

/// Names the enclosing object knows, and the required ones that may be missing because of the direction.
#[derive(Default, Clone)]
struct Known {
    names: BTreeSet<String>,
    optional: BTreeSet<String>,
    /// The enclosing object takes fields it does not name (`additionalProperties` true or a schema, which it checks itself).
    takes_others: bool,
}

struct ObjectCheck<'v> {
    fields: &'v Map<String, Value>,
    spot: &'v Spot<'v>,
    name_unknown_fields: bool,
}

/// What the properties of a schema and of everything it merges say about unnamed fields.
#[derive(Default)]
struct Merged<'a> {
    names: BTreeSet<&'a str>,
    declared: bool,
    closed: bool,
    open: bool,
    extra: Vec<Node<'a>>,
    /// Required properties that need not be present: read only ones in a request, write only ones in an answer.
    optional: BTreeSet<&'a str>,
    out_of_budget: bool,
}

impl<'d> Schemas<'d> {
    pub fn new(document: &'d Value, direction: Direction, pointers: &'d Pointers) -> Self {
        Schemas { document, direction, pointers, spent: Cell::new(0) }
    }

    /// `value` against `schema` (a schema object inside `document`), at `at` ("answer", "request body").
    pub fn check(&self, schema: &Value, value: &Value, at: &str) -> Checked {
        self.spent.set(0);
        let mut out = Checked::default();
        let node = Node { schema, pointer: self.pointers.of(self.document, schema) };
        self.visit(&node, &Spot { value, path: at.to_string(), strict: true, depth: 0, inherited: None }, &mut out);
        out
    }

    fn spend(&self) -> bool {
        self.spent.set(self.spent.get() + 1);
        self.spent.get() <= MAX_VISITS
    }

    fn resolve(&self, reference: &str) -> Option<&'d Value> {
        let rest = reference.strip_prefix("#/")?;
        rest.split('/').try_fold(self.document, |at, segment| {
            let key = segment.replace("~1", "/").replace("~0", "~");
            match at {
                Value::Object(map) => map.get(&key),
                Value::Array(items) => key.parse::<usize>().ok().and_then(|i| items.get(i)),
                Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => None,
            }
        })
    }

    /// True when a list of forms (`oneOf` / `anyOf`) rejected the value.
    fn visit(&self, node: &Node, spot: &Spot, out: &mut Checked) -> bool {
        if spot.depth > MAX_DEPTH {
            out.could_not("depth", &node.pointer);
            return false;
        }
        if !self.spend() {
            out.could_not("budget", &node.pointer);
            return false;
        }
        let schema = match node.schema {
            Value::Object(map) => map,
            Value::Bool(true) => return false,
            Value::Null | Value::Bool(false) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
                out.could_not("schema", &node.pointer);
                return false;
            }
        };
        for key in schema.keys() {
            if !HANDLED.contains(&key.as_str()) && !ANNOTATIONS.contains(&key.as_str()) && !key.starts_with("x-") && key != "format" {
                out.could_not(key, &node.pointer);
            }
        }

        let types = self.types_of(schema, node, out);
        if spot.value.is_null() && (schema.get("nullable") == Some(&Value::Bool(true)) || types.as_ref().is_some_and(|t| t.contains(&"null"))) {
            return false;
        }
        if let Some(types) = &types {
            if !types.iter().any(|word| matches_type(word, spot.value)) {
                let says: Vec<&str> = types.iter().map(|word| type_phrase(word)).collect();
                out.failures.push(format!("{} is {}, the vendor says {}", spot.path, value_phrase(spot.value), says.join(" or ")));
                return false;
            }
        }
        if let Some(Value::Array(allowed)) = schema.get("enum") {
            if !allowed.iter().any(|candidate| same_value(candidate, spot.value)) {
                let listed: Vec<String> = allowed.iter().map(|v| v.to_string()).collect();
                out.failures.push(format!("{} is {}, the vendor allows only {}", spot.path, spot.value, listed.join(", ")));
            }
        }

        let branches_rejected = self.parts(schema, node, spot, out);
        match spot.value {
            Value::Object(fields) => self.object(schema, node, &ObjectCheck { fields, spot, name_unknown_fields: !branches_rejected }, out),
            Value::Array(items) => {
                if let Some(item_schema) = schema.get("items") {
                    let item_node = Node { schema: item_schema, pointer: node.child(&["items"]) };
                    for (i, item) in items.iter().enumerate() {
                        self.visit(&item_node, &Spot { value: item, path: format!("{}.{i}", spot.path), strict: true, depth: spot.depth + 1, inherited: None }, out);
                    }
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
        branches_rejected
    }

    /// The type words the schema asks for; a schema with `properties` and no `type` is an object schema.
    fn types_of<'s>(&self, schema: &'s Map<String, Value>, node: &Node, out: &mut Checked) -> Option<Vec<&'s str>> {
        let words: Vec<&str> = match schema.get("type") {
            Some(Value::String(word)) => vec![word],
            Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).collect(),
            Some(Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_)) => {
                out.could_not("type", &node.pointer);
                return None;
            }
            None if schema.contains_key("properties") => vec!["object"],
            None => return None,
        };
        if words.iter().any(|word| !KNOWN_TYPES.contains(word)) {
            out.could_not("type", &node.pointer);
            return None;
        }
        Some(words)
    }

    /// `$ref`, `allOf`, `anyOf` and `oneOf`: the pieces a value must also satisfy. True when a list of forms rejected the value.
    fn parts(&self, schema: &Map<String, Value>, node: &Node, spot: &Spot, out: &mut Checked) -> bool {
        let known = self.known_below(schema, node, spot);
        let part_spot = |strict: bool| Spot { value: spot.value, path: spot.path.clone(), strict, depth: spot.depth + 1, inherited: known.clone() };
        let mut rejected = false;
        if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
            match self.resolve(reference) {
                Some(target) => rejected |= self.visit(&Node { schema: target, pointer: reference.to_string() }, &part_spot(false), out),
                None => out.could_not("$ref", &node.pointer),
            }
        }
        if let Some(Value::Array(all)) = schema.get("allOf") {
            for (i, part) in all.iter().enumerate() {
                let part_node = Node { schema: part, pointer: node.child(&["allOf", &i.to_string()]) };
                rejected |= self.visit(&part_node, &part_spot(false), out);
            }
        }
        for keyword in ["oneOf", "anyOf"] {
            let Some(Value::Array(branches)) = schema.get(keyword) else { continue };
            if branches.is_empty() {
                continue;
            }
            let mut any_passed = false;
            let mut nearest: Option<Vec<String>> = None;
            for (i, branch) in branches.iter().enumerate() {
                let branch_node = Node { schema: branch, pointer: node.child(&[keyword, &i.to_string()]) };
                let mut trial = Checked::default();
                self.visit(&branch_node, &part_spot(true), &mut trial);
                any_passed |= trial.failures.is_empty();
                if nearest.as_ref().is_none_or(|best| trial.failures.len() < best.len()) {
                    nearest = Some(trial.failures);
                }
                out.could_not_check.extend(trial.could_not_check);
            }
            if !any_passed {
                out.failures.push(format!("{} matches none of the forms the vendor allows", spot.path));
                out.failures.extend(nearest.iter().flatten().take(3).map(|failure| format!("  nearest form: {failure}")));
                rejected = true;
            }
        }
        rejected
    }

    /// What the pieces below `node` inherit: the names this object and its `allOf` parts give, with those already inherited.
    fn known_below(&self, schema: &Map<String, Value>, node: &Node, spot: &Spot) -> Option<Rc<Known>> {
        let has_pieces = ["$ref", "allOf", "oneOf", "anyOf"].iter().any(|keyword| schema.contains_key(*keyword));
        if !has_pieces || !spot.value.is_object() {
            return spot.inherited.clone();
        }
        let mut merged = Merged::default();
        self.merge(node, spot.depth, false, &mut merged);
        let mut known = spot.inherited.as_deref().cloned().unwrap_or_default();
        known.names.extend(merged.names.iter().map(|name| name.to_string()));
        known.optional.extend(merged.optional.iter().map(|name| name.to_string()));
        known.takes_others |= merged.open || !merged.extra.is_empty();
        Some(Rc::new(known))
    }

    fn object(&self, schema: &Map<String, Value>, node: &Node, at: &ObjectCheck, out: &mut Checked) {
        let ObjectCheck { fields, spot, name_unknown_fields } = at;
        let mut merged = Merged::default();
        self.merge(node, spot.depth, true, &mut merged);
        if let Some(Value::Array(required)) = schema.get("required") {
            for name in required.iter().filter_map(Value::as_str) {
                let optional = merged.optional.contains(name) || spot.inherited.as_ref().is_some_and(|known| known.optional.contains(name));
                if !fields.contains_key(name) && !optional {
                    out.failures.push(format!("{}.{name} is missing, the vendor requires it", spot.path));
                }
            }
        }
        if let Some(Value::Object(properties)) = schema.get("properties") {
            for (name, property) in properties {
                if let Some(value) = fields.get(name) {
                    let property_node = Node { schema: property, pointer: node.child(&["properties", name]) };
                    self.visit(&property_node, &Spot { value, path: format!("{}.{name}", spot.path), strict: true, depth: spot.depth + 1, inherited: None }, out);
                }
            }
        }
        // Once no form accepts the object, naming its fields too would only say the same thing twice.
        if !spot.strict || !name_unknown_fields {
            return;
        }
        if merged.out_of_budget {
            out.could_not("budget", &node.pointer);
            return;
        }
        if merged.open || !(merged.declared || merged.closed || !merged.extra.is_empty()) {
            return;
        }
        let inherited = spot.inherited.as_deref();
        if inherited.is_some_and(|known| known.takes_others) {
            return;
        }
        let known = |name: &str| merged.names.contains(name) || inherited.is_some_and(|known| known.names.contains(name));
        for (name, value) in fields.iter().filter(|(name, _)| !known(name)) {
            let path = format!("{}.{name}", spot.path);
            if merged.extra.is_empty() {
                out.failures.push(format!("{path} is not in the vendor's description"));
            }
            for extra in &merged.extra {
                self.visit(extra, &Spot { value, path: path.clone(), strict: true, depth: spot.depth + 1, inherited: None }, out);
            }
        }
    }

    /// Whether a property is left out of `required` by the direction of the message: read only in a request, write only in an answer.
    fn is_optional_here(&self, property: &Value) -> bool {
        let keyword = match self.direction {
            Direction::Request => "readOnly",
            Direction::Answer => "writeOnly",
        };
        let mut at = property;
        for _ in 0..MAX_DEPTH {
            let Value::Object(map) = at else { return false };
            if map.get(keyword) == Some(&Value::Bool(true)) {
                return true;
            }
            match map.get("$ref").and_then(Value::as_str).and_then(|reference| self.resolve(reference)) {
                Some(target) => at = target,
                None => return false,
            }
        }
        false
    }

    /// `with_branches` also merges the forms of `oneOf` / `anyOf`.
    fn merge<'a>(&self, node: &Node<'a>, depth: usize, with_branches: bool, into: &mut Merged<'a>)
    where
        'd: 'a,
    {
        let Value::Object(schema) = node.schema else { return };
        if depth > MAX_DEPTH {
            return;
        }
        if !self.spend() {
            into.out_of_budget = true;
            return;
        }
        if let Some(Value::Object(properties)) = schema.get("properties") {
            into.declared = true;
            into.names.extend(properties.keys().map(String::as_str));
            into.optional.extend(properties.iter().filter(|(_, property)| self.is_optional_here(property)).map(|(name, _)| name.as_str()));
        }
        match schema.get("additionalProperties") {
            Some(Value::Bool(true)) => into.open = true,
            Some(Value::Bool(false)) => into.closed = true,
            Some(extra @ Value::Object(_)) => into.extra.push(Node { schema: extra, pointer: node.child(&["additionalProperties"]) }),
            Some(Value::Null | Value::Number(_) | Value::String(_) | Value::Array(_)) | None => {}
        }
        if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
            if let Some(target) = self.resolve(reference) {
                self.merge(&Node { schema: target, pointer: reference.to_string() }, depth + 1, with_branches, into);
            }
        }
        let keywords: &[&str] = if with_branches { &["allOf", "oneOf", "anyOf"] } else { &["allOf"] };
        for keyword in keywords {
            if let Some(Value::Array(parts)) = schema.get(*keyword) {
                for (i, part) in parts.iter().enumerate() {
                    self.merge(&Node { schema: part, pointer: node.child(&[keyword, &i.to_string()]) }, depth + 1, with_branches, into);
                }
            }
        }
    }
}

const KNOWN_TYPES: [&str; 7] = ["string", "integer", "number", "boolean", "array", "object", "null"];

fn is_whole(number: &serde_json::Number) -> bool {
    number.is_i64() || number.is_u64() || number.as_f64().is_some_and(|f| f.fract() == 0.0)
}

fn matches_type(word: &str, value: &Value) -> bool {
    match (word, value) {
        ("string", Value::String(_)) | ("boolean", Value::Bool(_)) | ("array", Value::Array(_)) | ("object", Value::Object(_)) | ("null", Value::Null) | ("number", Value::Number(_)) => true,
        ("integer", Value::Number(number)) => is_whole(number),
        _ => false,
    }
}

fn type_phrase(word: &str) -> &str {
    match word {
        "string" => "text",
        "integer" => "a whole number",
        "number" => "a number",
        "boolean" => "true or false",
        "array" => "a list",
        "object" => "an object",
        _ => word,
    }
}

fn value_phrase(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "true or false",
        Value::Number(number) if is_whole(number) => "a whole number",
        Value::Number(_) => "a number",
        Value::String(_) => "text",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

/// `3` and `3.0` are the same number in a vendor's enum.
fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schemas(named: Value) -> Value {
        json!({ "components": { "schemas": named } })
    }

    fn check(document: &Value, name: &str, value: Value) -> Checked {
        checked_going(document, Direction::Answer, name, value)
    }

    fn checked_going(document: &Value, direction: Direction, name: &str, value: Value) -> Checked {
        let pointers = Pointers::default();
        Schemas::new(document, direction, &pointers).check(&document["components"]["schemas"][name], &value, "answer")
    }

    fn failures(document: &Value, name: &str, value: Value) -> Vec<String> {
        check(document, name, value).failures
    }

    #[test]
    fn a_null_where_text_is_said_fails() {
        let document = schemas(json!({ "X": { "type": "object", "properties": { "name": { "type": "string" } } } }));
        assert_eq!(failures(&document, "X", json!({ "name": null })), vec!["answer.name is null, the vendor says text"]);
        assert_eq!(failures(&document, "X", json!({ "name": 3 })), vec!["answer.name is a whole number, the vendor says text"]);

        let nullable = schemas(json!({ "X": { "type": "object", "properties": { "name": { "type": "string", "nullable": true } } } }));
        assert!(failures(&nullable, "X", json!({ "name": null })).is_empty());

        let listed = schemas(json!({ "X": { "type": "object", "properties": { "name": { "type": ["string", "null"] } } } }));
        assert!(failures(&listed, "X", json!({ "name": null })).is_empty());
        assert!(failures(&listed, "X", json!({ "name": "a" })).is_empty());
        assert_eq!(failures(&listed, "X", json!({ "name": 1 })), vec!["answer.name is a whole number, the vendor says text or null"]);
    }

    #[test]
    fn a_field_the_schema_does_not_know_fails() {
        let document = schemas(json!({ "X": { "type": "object", "properties": { "name": { "type": "string" } } } }));
        assert_eq!(failures(&document, "X", json!({ "name": "a", "colour": "red" })), vec!["answer.colour is not in the vendor's description"]);
    }

    #[test]
    fn additional_properties_true_lets_any_field_in() {
        let document = schemas(json!({ "X": { "type": "object", "properties": { "name": { "type": "string" } }, "additionalProperties": true } }));
        assert!(failures(&document, "X", json!({ "name": "a", "colour": "red", "n": 1 })).is_empty());
    }

    #[test]
    fn additional_properties_schema_checks_extra_fields() {
        let document = schemas(json!({ "X": { "type": "object", "properties": { "name": { "type": "string" } }, "additionalProperties": { "type": "integer" } } }));
        assert!(failures(&document, "X", json!({ "name": "a", "count": 2 })).is_empty());
        assert_eq!(failures(&document, "X", json!({ "name": "a", "count": "two" })), vec!["answer.count is text, the vendor says a whole number"]);
    }

    #[test]
    fn a_map_with_only_an_additional_properties_schema_checks_every_field() {
        let document = schemas(json!({ "X": { "type": "object", "additionalProperties": { "type": "string" } } }));
        assert!(failures(&document, "X", json!({ "a": "x", "b": "y" })).is_empty());
        assert_eq!(failures(&document, "X", json!({ "a": 1 })), vec!["answer.a is a whole number, the vendor says text"]);
    }

    #[test]
    fn an_object_that_names_no_properties_lets_any_field_in() {
        let document = schemas(json!({ "X": { "type": "object" } }));
        assert!(failures(&document, "X", json!({ "anything": 1 })).is_empty());
    }

    #[test]
    fn a_missing_required_field_fails() {
        let document = schemas(json!({ "X": { "type": "object", "required": ["id", "name"], "properties": { "id": { "type": "string" }, "name": { "type": "string" } } } }));
        assert_eq!(failures(&document, "X", json!({ "id": "1" })), vec!["answer.name is missing, the vendor requires it"]);
    }

    #[test]
    fn an_enum_outside_its_list_fails() {
        let document = schemas(json!({ "X": { "type": "object", "properties": { "status": { "type": "string", "enum": ["a", "b"] } } } }));
        assert!(failures(&document, "X", json!({ "status": "a" })).is_empty());
        assert_eq!(failures(&document, "X", json!({ "status": "x" })), vec![r#"answer.status is "x", the vendor allows only "a", "b""#]);
    }

    #[test]
    fn a_nullable_enum_lets_null_in_without_listing_it() {
        let document = schemas(json!({ "X": { "type": "object", "properties": { "status": { "type": "string", "nullable": true, "enum": ["a", "b"] } } } }));
        assert!(failures(&document, "X", json!({ "status": null })).is_empty());
        assert_eq!(failures(&document, "X", json!({ "status": "z" })), vec![r#"answer.status is "z", the vendor allows only "a", "b""#]);
    }

    #[test]
    fn all_of_merges_properties_for_the_unknown_field_rule() {
        let document = schemas(json!({
            "A": { "type": "object", "properties": { "a": { "type": "string" } } },
            "X": { "allOf": [ { "$ref": "#/components/schemas/A" }, { "type": "object", "properties": { "b": { "type": "integer" } } } ] }
        }));
        assert!(failures(&document, "X", json!({ "a": "x", "b": 1 })).is_empty());
        assert_eq!(failures(&document, "X", json!({ "a": "x", "b": 1, "c": 2 })), vec!["answer.c is not in the vendor's description"]);
        assert_eq!(failures(&document, "X", json!({ "a": 1 })), vec!["answer.a is a whole number, the vendor says text"]);
    }

    #[test]
    fn all_of_parts_that_each_close_their_properties_still_merge() {
        let document = schemas(json!({
            "X": { "allOf": [
                { "type": "object", "properties": { "a": { "type": "string" } }, "additionalProperties": false },
                { "type": "object", "properties": { "b": { "type": "string" } }, "additionalProperties": false }
            ] }
        }));
        assert!(failures(&document, "X", json!({ "a": "x", "b": "y" })).is_empty());
        assert_eq!(failures(&document, "X", json!({ "a": "x", "z": "y" })), vec!["answer.z is not in the vendor's description"]);
    }

    #[test]
    fn one_of_passes_when_any_branch_passes() {
        let document = schemas(json!({
            "X": { "oneOf": [
                { "type": "object", "required": ["a"], "properties": { "a": { "type": "string" } } },
                { "type": "object", "required": ["b"], "properties": { "b": { "type": "integer" } } }
            ] }
        }));
        assert!(failures(&document, "X", json!({ "a": "x" })).is_empty());
        assert!(failures(&document, "X", json!({ "b": 1 })).is_empty());
        assert_eq!(
            failures(&document, "X", json!({ "c": 1 })),
            vec!["answer matches none of the forms the vendor allows", "  nearest form: answer.a is missing, the vendor requires it", "  nearest form: answer.c is not in the vendor's description"]
        );
    }

    #[test]
    fn a_value_that_fits_no_form_is_told_what_the_nearest_form_lacks() {
        let document = schemas(json!({
            "X": { "oneOf": [
                { "type": "object", "required": ["a", "b"], "properties": { "a": { "type": "string" }, "b": { "type": "string" } } },
                { "type": "object", "required": ["c"], "properties": { "c": { "type": "string" }, "a": { "type": "string" } } }
            ] }
        }));
        assert_eq!(
            failures(&document, "X", json!({})),
            vec!["answer matches none of the forms the vendor allows", "  nearest form: answer.c is missing, the vendor requires it"]
        );
    }

    #[test]
    fn a_tie_between_forms_takes_the_first() {
        let document = schemas(json!({
            "X": { "anyOf": [
                { "type": "object", "required": ["first"] },
                { "type": "object", "required": ["second"] }
            ] }
        }));
        let said = failures(&document, "X", json!({}));
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[1].contains("first") && !said[1].contains("second"), "{said:?}");
    }

    #[test]
    fn no_more_than_three_failures_of_the_nearest_form_are_shown() {
        let document = schemas(json!({
            "X": { "oneOf": [ { "type": "object", "required": ["a", "b", "c", "d", "e"] }, { "type": "object", "required": ["w", "x", "y", "z"] } ] }
        }));
        let said = failures(&document, "X", json!({}));
        assert_eq!(said.len(), 4, "{said:?}");
        assert!(said[1..].iter().all(|line| line.starts_with("  nearest form: ") && ["w", "x", "y"].iter().any(|n| line.contains(&format!("answer.{n} ")))), "{said:?}");
    }

    #[test]
    fn a_passing_form_adds_no_lines() {
        let document = schemas(json!({ "X": { "oneOf": [ { "type": "string" }, { "type": "integer" } ] } }));
        assert!(failures(&document, "X", json!(3)).is_empty());
    }

    #[test]
    fn one_of_branches_that_both_match_still_pass() {
        let document = schemas(json!({ "X": { "oneOf": [ { "type": "string" }, { "type": "string", "enum": ["a"] } ] } }));
        assert!(failures(&document, "X", json!("a")).is_empty());
    }

    #[test]
    fn any_of_fails_when_no_branch_passes() {
        let document = schemas(json!({ "X": { "anyOf": [ { "type": "string" }, { "type": "integer" } ] } }));
        assert!(failures(&document, "X", json!(3)).is_empty());
        assert_eq!(failures(&document, "X", json!(true)), vec!["answer matches none of the forms the vendor allows", "  nearest form: answer is true or false, the vendor says text"]);
    }

    #[test]
    fn a_ref_is_followed_within_the_document() {
        let document = schemas(json!({
            "Name": { "type": "string" },
            "X": { "type": "object", "properties": { "name": { "$ref": "#/components/schemas/Name" } } }
        }));
        assert!(failures(&document, "X", json!({ "name": "a" })).is_empty());
        assert_eq!(failures(&document, "X", json!({ "name": 2 })), vec!["answer.name is a whole number, the vendor says text"]);
    }

    #[test]
    fn a_ref_outside_the_document_is_named_never_a_failure() {
        let document = schemas(json!({ "X": { "type": "object", "properties": { "name": { "$ref": "https://example.invalid/name.json" } } } }));
        let checked = check(&document, "X", json!({ "name": 2 }));
        assert!(checked.failures.is_empty());
        assert!(checked.could_not_check.contains(&("$ref".to_string(), "#/components/schemas/X/properties/name".to_string())));
    }

    #[test]
    fn a_ref_next_to_sibling_keywords_applies_both() {
        let document = schemas(json!({
            "Thing": { "type": "object", "required": ["id"], "properties": { "id": { "type": "string" } } },
            "X": { "$ref": "#/components/schemas/Thing", "description": "a thing", "properties": { "extra": { "type": "integer" } } }
        }));
        assert!(failures(&document, "X", json!({ "id": "1", "extra": 2 })).is_empty());
        assert_eq!(failures(&document, "X", json!({ "id": "1", "extra": "no" })), vec!["answer.extra is text, the vendor says a whole number"]);
        assert_eq!(failures(&document, "X", json!({ "extra": 2 })), vec!["answer.id is missing, the vendor requires it"]);
        assert_eq!(failures(&document, "X", json!({ "id": "1", "other": 2 })), vec!["answer.other is not in the vendor's description"]);
    }

    #[test]
    fn a_schema_that_refers_to_itself_checks_nested_values_and_ends() {
        let document = schemas(json!({
            "Comment": { "type": "object", "properties": {
                "text": { "type": "string" },
                "replies": { "type": "array", "items": { "$ref": "#/components/schemas/Comment" } }
            } }
        }));
        let good = json!({ "text": "a", "replies": [ { "text": "b", "replies": [ { "text": "c", "replies": [] } ] } ] });
        assert!(failures(&document, "Comment", good).is_empty());
        let bad = json!({ "text": "a", "replies": [ { "text": "b", "replies": [ { "text": "c", "bad": 1 } ] } ] });
        assert_eq!(failures(&document, "Comment", bad), vec!["answer.replies.0.replies.0.bad is not in the vendor's description"]);
    }

    #[test]
    fn a_reference_that_only_refers_to_itself_ends_and_is_named() {
        let document = schemas(json!({ "Loop": { "$ref": "#/components/schemas/Loop" } }));
        let checked = check(&document, "Loop", json!({ "a": 1 }));
        assert!(checked.failures.is_empty());
        assert!(checked.could_not_check.contains(&("depth".to_string(), "#/components/schemas/Loop".to_string())));
    }

    #[test]
    fn a_keyword_the_checker_does_not_handle_is_named_never_skipped() {
        let document = schemas(json!({ "X": { "type": "object", "properties": { "code": { "type": "string", "pattern": "^[A-Z]+$" } } } }));
        let checked = check(&document, "X", json!({ "code": "abc" }));
        assert!(checked.failures.is_empty());
        assert_eq!(checked.could_not_check, BTreeSet::from([("pattern".to_string(), "#/components/schemas/X/properties/code".to_string())]));
    }

    #[test]
    fn annotations_are_not_reported() {
        let document = schemas(json!({ "X": {
            "type": "object", "title": "t", "description": "d", "example": {}, "examples": [], "default": {}, "deprecated": true,
            "readOnly": true, "writeOnly": false, "externalDocs": { "url": "u" }, "xml": { "name": "x" }, "x-vendor-thing": 1,
            "properties": { "a": { "type": "string" } }
        } }));
        let checked = check(&document, "X", json!({ "a": "x" }));
        assert!(checked.failures.is_empty());
        assert!(checked.could_not_check.is_empty());
    }

    #[test]
    fn format_is_ignored() {
        let document = schemas(json!({ "X": { "type": "string", "format": "date-time" } }));
        let checked = check(&document, "X", json!("not a date"));
        assert!(checked.failures.is_empty());
        assert!(checked.could_not_check.is_empty());
    }

    #[test]
    fn properties_without_a_type_make_an_object_schema() {
        let document = schemas(json!({ "X": { "properties": { "a": { "type": "string" } } } }));
        assert!(failures(&document, "X", json!({ "a": "x" })).is_empty());
        assert_eq!(failures(&document, "X", json!({ "a": "x", "b": 1 })), vec!["answer.b is not in the vendor's description"]);
        assert_eq!(failures(&document, "X", json!([1])), vec!["answer is a list, the vendor says an object"]);
    }

    #[test]
    fn a_whole_number_written_with_a_point_is_an_integer() {
        let document = schemas(json!({ "X": { "type": "integer" } }));
        assert!(failures(&document, "X", json!(3.0)).is_empty());
        assert_eq!(failures(&document, "X", json!(3.5)), vec!["answer is a number, the vendor says a whole number"]);
        let number = schemas(json!({ "X": { "type": "number" } }));
        assert!(failures(&number, "X", json!(3)).is_empty());
        assert_eq!(failures(&number, "X", json!("3")), vec!["answer is text, the vendor says a number"]);
    }

    #[test]
    fn an_empty_schema_lets_anything_in_with_no_unknown_field_rule() {
        let document = schemas(json!({ "X": {}, "Y": { "type": "object", "properties": { "any": {} } } }));
        assert!(failures(&document, "X", json!({ "a": [1, { "b": null }] })).is_empty());
        assert!(failures(&document, "X", json!(null)).is_empty());
        assert!(failures(&document, "Y", json!({ "any": { "deep": [1, "x"] } })).is_empty());
    }

    #[test]
    fn the_other_types_have_their_plain_words() {
        let document = schemas(json!({ "B": { "type": "boolean" }, "A": { "type": "array", "items": { "type": "string" } }, "O": { "type": "object" } }));
        assert_eq!(failures(&document, "B", json!("x")), vec!["answer is text, the vendor says true or false"]);
        assert_eq!(failures(&document, "A", json!({})), vec!["answer is an object, the vendor says a list"]);
        assert_eq!(failures(&document, "A", json!([1])), vec!["answer.0 is a whole number, the vendor says text"]);
        assert_eq!(failures(&document, "O", json!(true)), vec!["answer is true or false, the vendor says an object"]);
    }

    #[test]
    fn a_branch_knows_the_fields_its_enclosing_object_names() {
        let document = schemas(json!({
            "X": { "properties": { "a": { "type": "string" } }, "oneOf": [ { "properties": { "b": { "type": "string" } } }, { "properties": { "c": { "type": "string" } } } ] },
            "Y": { "properties": { "a": { "type": "string" } }, "anyOf": [ { "properties": { "b": { "type": "string" } } }, { "properties": { "c": { "type": "string" } } } ] }
        }));
        for name in ["X", "Y"] {
            assert_eq!(failures(&document, name, json!({ "a": "x", "b": "y" })), Vec::<String>::new());
            assert_eq!(failures(&document, name, json!({ "a": "x", "c": "y" })), Vec::<String>::new());
            assert_eq!(failures(&document, name, json!({ "a": "x", "zzz": "y" })), vec!["answer matches none of the forms the vendor allows", "  nearest form: answer.zzz is not in the vendor's description"]);
        }
        assert_eq!(failures(&document, "X", json!({ "a": "x", "b": "y", "zzz": 1 })), vec!["answer matches none of the forms the vendor allows", "  nearest form: answer.zzz is not in the vendor's description"]);
    }

    #[test]
    fn a_branch_under_all_of_knows_the_base_fields() {
        let document = schemas(json!({
            "Base": { "type": "object", "properties": { "id": { "type": "string" } } },
            "X": { "allOf": [
                { "$ref": "#/components/schemas/Base" },
                { "oneOf": [ { "properties": { "b": { "type": "string" } } }, { "properties": { "c": { "type": "string" } } } ] }
            ] }
        }));
        assert_eq!(failures(&document, "X", json!({ "id": "1", "b": "y" })), Vec::<String>::new());
        assert_eq!(failures(&document, "X", json!({ "id": "1", "c": "y" })), Vec::<String>::new());
        assert_eq!(failures(&document, "X", json!({ "id": "1", "zzz": "y" })), vec!["answer matches none of the forms the vendor allows", "  nearest form: answer.zzz is not in the vendor's description"]);
    }

    #[test]
    fn a_branch_under_an_open_object_lets_extra_fields_in() {
        let document = schemas(json!({
            "Open": { "properties": { "a": { "type": "string" } }, "additionalProperties": true, "oneOf": [ { "properties": { "b": { "type": "string" } } }, { "properties": { "c": { "type": "string" } } } ] },
            "Typed": { "properties": { "a": { "type": "string" } }, "additionalProperties": { "type": "integer" }, "oneOf": [ { "properties": { "b": { "type": "string" } } }, { "properties": { "c": { "type": "string" } } } ] }
        }));
        assert_eq!(failures(&document, "Open", json!({ "a": "1", "b": "y", "zzz": 1 })), Vec::<String>::new());
        assert_eq!(failures(&document, "Typed", json!({ "a": "1", "b": "y", "zzz": 1 })), Vec::<String>::new());
        assert_eq!(failures(&document, "Typed", json!({ "a": "1", "b": "y", "zzz": "no" })), vec!["answer.zzz is text, the vendor says a whole number"]);
    }

    #[test]
    fn no_branch_matching_still_fails() {
        let document = schemas(json!({
            "X": { "properties": { "a": { "type": "string" } }, "oneOf": [ { "properties": { "b": { "type": "string" } } }, { "properties": { "c": { "type": "string" } } } ] }
        }));
        assert_eq!(failures(&document, "X", json!({ "a": "x", "b": 1 })), vec!["answer matches none of the forms the vendor allows", "  nearest form: answer.b is a whole number, the vendor says text"]);
    }

    #[test]
    fn one_open_part_of_an_all_of_opens_the_merged_object() {
        let document = schemas(json!({
            "X": { "allOf": [
                { "type": "object", "properties": { "a": { "type": "string" } }, "additionalProperties": false },
                { "type": "object", "additionalProperties": true }
            ] }
        }));
        assert!(failures(&document, "X", json!({ "a": "x", "anything": 1 })).is_empty());
    }

    #[test]
    fn all_of_inside_all_of_merges() {
        let document = schemas(json!({
            "X": { "allOf": [
                { "allOf": [ { "properties": { "a": { "type": "string" } } } ] },
                { "allOf": [ { "properties": { "b": { "type": "string" } } } ] }
            ] }
        }));
        assert!(failures(&document, "X", json!({ "a": "x", "b": "y" })).is_empty());
        assert_eq!(failures(&document, "X", json!({ "a": "x", "z": "y" })), vec!["answer.z is not in the vendor's description"]);
    }

    #[test]
    fn a_required_field_inside_a_one_of_branch_under_all_of_is_enforced() {
        let document = schemas(json!({
            "X": { "allOf": [
                { "properties": { "id": { "type": "string" } } },
                { "oneOf": [
                    { "required": ["b"], "properties": { "b": { "type": "string" } } },
                    { "required": ["c"], "properties": { "c": { "type": "string" } } }
                ] }
            ] }
        }));
        assert!(failures(&document, "X", json!({ "id": "1", "b": "y" })).is_empty());
        assert_eq!(failures(&document, "X", json!({ "id": "1" })), vec!["answer matches none of the forms the vendor allows", "  nearest form: answer.b is missing, the vendor requires it"]);
    }

    #[test]
    fn a_branching_cycle_ends_and_is_named() {
        let document = schemas(json!({
            "A": { "allOf": [ { "$ref": "#/components/schemas/A" }, { "$ref": "#/components/schemas/A" } ] },
            "B": { "oneOf": [ { "$ref": "#/components/schemas/B" }, { "$ref": "#/components/schemas/B" } ] }
        }));
        for name in ["A", "B"] {
            let started = std::time::Instant::now();
            let checked = check(&document, name, json!({ "a": 1 }));
            // The whole budget takes most of a second in a debug build, more while other tests run beside it;
            // a cycle the budget did not end would take minutes.
            assert!(started.elapsed() < std::time::Duration::from_secs(5), "{name} took {:?}", started.elapsed());
            assert!(checked.could_not_check.iter().any(|(keyword, _)| keyword == "budget"), "{name}: {:?}", checked.could_not_check);
        }
    }

    fn read_write_only() -> Value {
        schemas(json!({ "X": { "type": "object", "required": ["id", "secret", "name"], "properties": {
            "id": { "type": "string", "readOnly": true },
            "secret": { "type": "string", "writeOnly": true },
            "name": { "type": "string" }
        } } }))
    }

    #[test]
    fn a_required_read_only_field_may_be_missing_from_a_request() {
        let document = read_write_only();
        let request = |value| checked_going(&document, Direction::Request, "X", value).failures;
        assert_eq!(request(json!({ "secret": "s", "name": "n" })), Vec::<String>::new());
        assert_eq!(request(json!({ "name": "n" })), vec!["answer.secret is missing, the vendor requires it"]);
        let answer = |value| checked_going(&document, Direction::Answer, "X", value).failures;
        assert_eq!(answer(json!({ "secret": "s", "name": "n" })), vec!["answer.id is missing, the vendor requires it"]);
    }

    #[test]
    fn a_required_write_only_field_may_be_missing_from_an_answer() {
        let document = read_write_only();
        let answer = |value| checked_going(&document, Direction::Answer, "X", value).failures;
        assert_eq!(answer(json!({ "id": "1", "name": "n" })), Vec::<String>::new());
        assert_eq!(answer(json!({ "name": "n" })), vec!["answer.id is missing, the vendor requires it"]);
        let request = |value| checked_going(&document, Direction::Request, "X", value).failures;
        assert_eq!(request(json!({ "id": "1", "name": "n" })), vec!["answer.secret is missing, the vendor requires it"]);
    }

    #[test]
    fn a_read_only_property_behind_a_ref_or_a_sibling_part_is_also_optional_in_a_request() {
        let document = schemas(json!({
            "Id": { "type": "string", "readOnly": true },
            "X": { "allOf": [ { "properties": { "id": { "$ref": "#/components/schemas/Id" } } }, { "required": ["id"] } ] }
        }));
        assert_eq!(checked_going(&document, Direction::Request, "X", json!({})).failures, Vec::<String>::new());
        assert_eq!(checked_going(&document, Direction::Answer, "X", json!({})).failures, vec!["answer.id is missing, the vendor requires it"]);
    }

    #[test]
    fn the_fixture_vendor_description_checks_a_thing_list() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../test-modules/kit-fixture/openapi.yaml")).unwrap();
        let document: Value = serde_json::to_value(serde_yaml::from_str::<serde_yaml::Value>(&text).unwrap()).unwrap();
        let correct = json!({ "next_cursor": null, "data": [ { "id": "1", "name": "a", "size": 3, "status": "active", "owner_id": null } ] });
        assert_eq!(failures(&document, "ThingList", correct), Vec::<String>::new());
        let extra = json!({ "next_cursor": "c", "data": [ { "id": "1", "name": "a", "colour": "red" } ] });
        assert_eq!(failures(&document, "ThingList", extra), vec!["answer.data.0.colour is not in the vendor's description"]);
        let outside = json!({ "data": [], "surprise": 1 });
        assert_eq!(failures(&document, "ThingList", outside), vec!["answer.surprise is not in the vendor's description"]);
        let bad_status = json!({ "data": [ { "id": "1", "name": "a", "status": "gone" } ] });
        assert_eq!(failures(&document, "ThingList", bad_status), vec![r#"answer.data.0.status is "gone", the vendor allows only "active", "archived""#]);
    }
}
