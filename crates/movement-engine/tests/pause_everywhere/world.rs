//! What the scripted host knows of a catalog: the answers it gives depend on
//! the request and on the catalog the request's run was handed, never on what
//! was asked before. A collection answers a small fixed number of records, each
//! field filled by a rule from its declared type; so two runs and two builds
//! get the same bytes.

use serde_json::{Value as Json, json};

/// Records one collection or edge answers, in a catalog that is not the fake `crm`'s.
pub const RECORDS: usize = 3;

pub struct World<'a> {
    catalog: &'a Json,
    /// The segment is a wake: what a wait waited for has arrived.
    pub woken: bool,
}

impl<'a> World<'a> {
    pub fn of(input: &'a Json) -> World<'a> {
        World { catalog: &input["catalog"], woken: input.get("resume").is_some_and(|resume| !resume.is_null()) }
    }

    pub fn over(catalog: &'a Json) -> World<'a> {
        World { catalog, woken: false }
    }

    /// How many records an edge answers off one record: one where the module
    /// declares the edge holds one, else a small fixed number.
    pub fn count(&self, schema: &'a Json, from: Option<&str>, edge: &str) -> usize {
        let declared = from.and_then(|from| schema["positions"][from]["edges"][edge]["holds"].as_str()).or_else(|| schema["positions"].as_object().and_then(|p| p.values().find_map(|position| position["edges"][edge]["holds"].as_str())));
        if declared.is_some() { 1 } else { RECORDS }
    }

    /// The schema a connection of `adapter` using `credential` is described by:
    /// the catalog keys schemas by credential; a credential it does not name
    /// gets the adapter's first schema.
    pub fn schema(&self, adapter: &str, credential: &str) -> Option<&'a Json> {
        let schemas = self.catalog["adapters"][adapter]["schemas"].as_object()?;
        schemas.get(credential).or_else(|| schemas.values().next())
    }

    /// The record type an edge lands on, from a record of type `from` (none: from the root).
    pub fn edge_target(&self, schema: &'a Json, from: Option<&str>, edge: &str) -> Option<&'a str> {
        let from_here = from.and_then(|from| schema["positions"][from]["edges"][edge]["target"].as_str());
        from_here
            .or_else(|| schema["collections"][edge]["target"].as_str())
            .or_else(|| schema["positions"].as_object()?.values().find_map(|position| position["edges"][edge]["target"].as_str()))
            // A listen on a system's own record (`manual-[:Invocation]->`) names the type itself.
            .or_else(|| schema["positions"].as_object()?.get_key_value(edge).map(|(name, _)| name.as_str()))
    }

    pub fn has_adapter(&self, adapter: &str) -> bool {
        self.catalog["adapters"].get(adapter).is_some()
    }

    /// A record type's fields, with their declared types, in the catalog's order.
    pub fn properties(&self, schema: &'a Json, record_type: &str) -> Vec<(&'a str, &'a Json)> {
        match schema["positions"][record_type]["properties"].as_object() {
            Some(properties) => properties.iter().map(|(name, ty)| (name.as_str(), ty)).collect(),
            None => Vec::new(),
        }
    }

    /// A record's data: every declared field filled by rule from its type.
    pub fn data(&self, schema: Option<&'a Json>, record_type: &str, i: usize) -> Json {
        let Some(schema) = schema else {
            return json!({ "Name": format!("{record_type} {i}") });
        };
        let mut data = serde_json::Map::new();
        for (name, ty) in self.properties(schema, record_type) {
            data.insert(name.to_string(), fill(ty, name, i));
        }
        Json::Object(data)
    }

    /// The fields a write to a root of this record type may carry, with their types.
    pub fn writable(&self, schema: &'a Json, record_type: &str) -> Vec<(&'a str, &'a Json)> {
        match schema["writableRoots"][record_type]["fields"].as_object() {
            Some(fields) => fields.iter().map(|(name, ty)| (name.as_str(), ty)).collect(),
            None => self.properties(schema, record_type),
        }
    }

    pub fn plugin(&self, registered: &str) -> Option<&'a Json> {
        self.catalog["plugins"].get(registered)
    }

    pub fn credential_adapter(&self, credential: &str) -> Option<&'a str> {
        self.catalog["credentials"][credential]["adapters"][0].as_str()
    }
}

/// The kind a module's `describe` names a field of this declared type by.
pub fn kind_of(ty: &Json) -> &'static str {
    match ty.as_str() {
        Some("number") => "number",
        Some("boolean") => "boolean",
        Some("date" | "datetime") => "date",
        _ => "string",
    }
}

/// A value of a declared field type, fixed by the field's name and `i`.
pub fn fill(ty: &Json, name: &str, i: usize) -> Json {
    match ty {
        Json::String(scalar) => match scalar.as_str() {
            "number" => json!((i as f64 + 1.0) * 10.0),
            "boolean" => json!(i % 2 == 0),
            "date" | "datetime" => json!(format!("2026-12-{:02}T12:00:00.000Z", 10 + i % 15)),
            "json" => json!({}),
            "file" => Json::Null,
            "absent" | "never" => Json::Null,
            _ => json!(format!("{name} {i}")),
        },
        Json::Object(object) => match object.get("kind").and_then(Json::as_str) {
            Some("enum") => {
                let options = object.get("options").and_then(Json::as_array).cloned().unwrap_or_default();
                if options.is_empty() { json!(format!("{name} {i}")) } else { options[i % options.len()].clone() }
            }
            Some("list") => {
                let of = object.get("of").cloned().unwrap_or(json!("text"));
                json!([fill(&of, name, i), fill(&of, name, i + 1)])
            }
            Some("maybeAbsent" | "branded") => fill(object.get("of").unwrap_or(&Json::Null), name, i),
            Some("union") => fill(object.get("of").and_then(|of| of.get(0)).unwrap_or(&Json::Null), name, i),
            Some("tuple") => Json::Array(object.get("of").and_then(Json::as_array).into_iter().flatten().map(|slot| fill(slot, name, i)).collect()),
            Some("dict") => match object.get("shape").and_then(Json::as_object) {
                Some(shape) => Json::Object(shape.iter().map(|(key, ty)| (key.clone(), fill(ty, key, i))).collect()),
                None => json!({}),
            },
            Some("record") => {
                let keys = object.get("keys").or_else(|| object.get("shape")).and_then(Json::as_object);
                match keys {
                    Some(keys) => Json::Object(keys.iter().map(|(key, ty)| (key.clone(), fill(ty, key, i))).collect()),
                    None => json!({}),
                }
            }
            _ => Json::Null,
        },
        _ => Json::Null,
    }
}
