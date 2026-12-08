//! A small checker that holds a JSON value to the subset of OpenAPI schemas vendors use,
//! with one rule JSON Schema lacks: a field the schema does not name fails.

use std::collections::BTreeSet;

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

pub struct Schemas<'d> {
    pub document: &'d Value,
}

const MAX_DEPTH: usize = 64;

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
}

impl<'d> Schemas<'d> {
    /// `value` against `schema` (a schema object inside `document`), at `at` ("answer", "request body").
    pub fn check(&self, schema: &Value, value: &Value, at: &str) -> Checked {
        let mut out = Checked::default();
        let node = Node { schema, pointer: self.pointer_of(schema) };
        self.visit(&node, &Spot { value, path: at.to_string(), strict: true, depth: 0 }, &mut out);
        out
    }

    fn pointer_of(&self, schema: &Value) -> String {
        fn find(at: &Value, target: &Value, pointer: &mut String) -> bool {
            if std::ptr::eq(at, target) {
                return true;
            }
            let members: Vec<(String, &Value)> = match at {
                Value::Object(map) => map.iter().map(|(key, v)| (key.replace('~', "~0").replace('/', "~1"), v)).collect(),
                Value::Array(items) => items.iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
                Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => return false,
            };
            let before = pointer.len();
            for (key, member) in members {
                pointer.push('/');
                pointer.push_str(&key);
                if find(member, target, pointer) {
                    return true;
                }
                pointer.truncate(before);
            }
            false
        }
        let mut pointer = "#".to_string();
        if find(self.document, schema, &mut pointer) { pointer } else { "#".to_string() }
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

    fn visit(&self, node: &Node, spot: &Spot, out: &mut Checked) {
        if spot.depth > MAX_DEPTH {
            out.could_not("depth", &node.pointer);
            return;
        }
        let schema = match node.schema {
            Value::Object(map) => map,
            Value::Bool(true) => return,
            Value::Null | Value::Bool(false) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
                out.could_not("schema", &node.pointer);
                return;
            }
        };
        for key in schema.keys() {
            if !HANDLED.contains(&key.as_str()) && !ANNOTATIONS.contains(&key.as_str()) && !key.starts_with("x-") && key != "format" {
                out.could_not(key, &node.pointer);
            }
        }

        let types = self.types_of(schema, node, out);
        if spot.value.is_null() && (schema.get("nullable") == Some(&Value::Bool(true)) || types.as_ref().is_some_and(|t| t.contains(&"null"))) {
            return;
        }
        if let Some(types) = &types {
            if !types.iter().any(|word| matches_type(word, spot.value)) {
                let says: Vec<&str> = types.iter().map(|word| type_phrase(word)).collect();
                out.failures.push(format!("{} is {}, the vendor says {}", spot.path, value_phrase(spot.value), says.join(" or ")));
                return;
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
                        self.visit(&item_node, &Spot { value: item, path: format!("{}.{i}", spot.path), strict: true, depth: spot.depth + 1 }, out);
                    }
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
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
        let mut rejected = false;
        if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
            match self.resolve(reference) {
                Some(target) => self.visit(&Node { schema: target, pointer: reference.to_string() }, &Spot { value: spot.value, path: spot.path.clone(), strict: false, depth: spot.depth + 1 }, out),
                None => out.could_not("$ref", &node.pointer),
            }
        }
        if let Some(Value::Array(all)) = schema.get("allOf") {
            for (i, part) in all.iter().enumerate() {
                let part_node = Node { schema: part, pointer: node.child(&["allOf", &i.to_string()]) };
                self.visit(&part_node, &Spot { value: spot.value, path: spot.path.clone(), strict: false, depth: spot.depth + 1 }, out);
            }
        }
        for keyword in ["oneOf", "anyOf"] {
            let Some(Value::Array(branches)) = schema.get(keyword) else { continue };
            if branches.is_empty() {
                continue;
            }
            let mut any_passed = false;
            for (i, branch) in branches.iter().enumerate() {
                let branch_node = Node { schema: branch, pointer: node.child(&[keyword, &i.to_string()]) };
                let mut trial = Checked::default();
                self.visit(&branch_node, &Spot { value: spot.value, path: spot.path.clone(), strict: true, depth: spot.depth + 1 }, &mut trial);
                any_passed |= trial.failures.is_empty();
                out.could_not_check.extend(trial.could_not_check);
            }
            if !any_passed {
                out.failures.push(format!("{} matches none of the forms the vendor allows", spot.path));
                rejected = true;
            }
        }
        rejected
    }

    fn object(&self, schema: &Map<String, Value>, node: &Node, at: &ObjectCheck, out: &mut Checked) {
        let ObjectCheck { fields, spot, name_unknown_fields } = at;
        if let Some(Value::Array(required)) = schema.get("required") {
            for name in required.iter().filter_map(Value::as_str) {
                if !fields.contains_key(name) {
                    out.failures.push(format!("{}.{name} is missing, the vendor requires it", spot.path));
                }
            }
        }
        if let Some(Value::Object(properties)) = schema.get("properties") {
            for (name, property) in properties {
                if let Some(value) = fields.get(name) {
                    let property_node = Node { schema: property, pointer: node.child(&["properties", name]) };
                    self.visit(&property_node, &Spot { value, path: format!("{}.{name}", spot.path), strict: true, depth: spot.depth + 1 }, out);
                }
            }
        }
        // Once no form accepts the object, naming its fields too would only say the same thing twice.
        if !spot.strict || !name_unknown_fields {
            return;
        }
        let mut merged = Merged::default();
        self.merge(node, spot.depth, &mut merged);
        if merged.open || !(merged.declared || merged.closed || !merged.extra.is_empty()) {
            return;
        }
        for (name, value) in fields.iter().filter(|(name, _)| !merged.names.contains(name.as_str())) {
            let path = format!("{}.{name}", spot.path);
            if merged.extra.is_empty() {
                out.failures.push(format!("{path} is not in the vendor's description"));
            }
            for extra in &merged.extra {
                self.visit(extra, &Spot { value, path: path.clone(), strict: true, depth: spot.depth + 1 }, out);
            }
        }
    }

    fn merge<'a>(&self, node: &Node<'a>, depth: usize, into: &mut Merged<'a>)
    where
        'd: 'a,
    {
        let Value::Object(schema) = node.schema else { return };
        if depth > MAX_DEPTH {
            return;
        }
        if let Some(Value::Object(properties)) = schema.get("properties") {
            into.declared = true;
            into.names.extend(properties.keys().map(String::as_str));
        }
        match schema.get("additionalProperties") {
            Some(Value::Bool(true)) => into.open = true,
            Some(Value::Bool(false)) => into.closed = true,
            Some(extra @ Value::Object(_)) => into.extra.push(Node { schema: extra, pointer: node.child(&["additionalProperties"]) }),
            Some(Value::Null | Value::Number(_) | Value::String(_) | Value::Array(_)) | None => {}
        }
        if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
            if let Some(target) = self.resolve(reference) {
                self.merge(&Node { schema: target, pointer: reference.to_string() }, depth + 1, into);
            }
        }
        for keyword in ["allOf", "oneOf", "anyOf"] {
            if let Some(Value::Array(parts)) = schema.get(keyword) {
                for (i, part) in parts.iter().enumerate() {
                    self.merge(&Node { schema: part, pointer: node.child(&[keyword, &i.to_string()]) }, depth + 1, into);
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
        Schemas { document }.check(&document["components"]["schemas"][name], &value, "answer")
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
        assert_eq!(failures(&document, "X", json!({ "c": 1 })), vec!["answer matches none of the forms the vendor allows"]);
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
        assert_eq!(failures(&document, "X", json!(true)), vec!["answer matches none of the forms the vendor allows"]);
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
