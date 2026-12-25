//! The catalog's behaviour, ported from the TypeScript's tests
//! (service/__test__/snapshot_positions, checker/__test__/json_type and
//! value_unions), plus the JavaScript semantics it reproduces. The
//! corpus-wide proof is checker/__test__/catalog_differential.

use serde_json::{Value, json};

use super::helpers::*;
use super::written_type::spell_field_type;
use super::query::query_json;
use super::snapshot::{Args, instance_schema_key};
use super::types::{CatalogSnapshot, EdgeHolds, FieldType, InstanceSchema, PluginSpec, read_catalog};

fn ty(v: Value) -> FieldType {
    serde_json::from_value(v).unwrap()
}

fn args(pairs: &[(&str, &str)]) -> Args {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn schema_with(collection: &str) -> Value {
    json!({ "positions": { "Row": { "properties": {}, "edges": {} } }, "collections": { collection: { "target": "Row" } }, "writableRoots": {} })
}

fn spec() -> Value {
    json!([
        { "name": "credentials", "kind": "credential", "required": true },
        { "name": "spreadsheet", "kind": "position", "required": false, "optionsFromType": "Spreadsheet" },
    ])
}

fn sheets(schemas: Value) -> CatalogSnapshot {
    let snapshot = json!({
        "adapters": { "google_drive": { "constructionArgs": spec(), "schemas": schemas } },
        "credentials": { "Sheets Probe": { "adapters": ["google_drive"] } },
        "plugins": {},
    });
    CatalogSnapshot::load(&snapshot.to_string()).unwrap()
}

fn position_key(pairs: &[(&str, &str)]) -> String {
    super::helpers::position_key(&serde_json::from_value::<Vec<_>>(spec()).unwrap(), Some(&args(pairs)))
}

fn collections(schema: Option<&InstanceSchema>) -> Vec<&str> {
    schema.map(|s| s.collections.keys().map(String::as_str).collect()).unwrap_or_default()
}

// ── service/__test__/snapshot_positions ──

#[test]
fn a_construction_pinning_no_position_has_the_empty_key() {
    assert_eq!(position_key(&[("credentials", "Sheets Probe")]), "");
}

#[test]
fn the_key_ignores_the_credential_and_undeclared_args() {
    assert_eq!(
        position_key(&[("credentials", "A"), ("spreadsheet", "\"S\"")]),
        position_key(&[("credentials", "B"), ("spreadsheet", "\"S\""), ("unknown", "x")]),
    );
}

#[test]
fn the_key_is_the_unquoted_value() {
    assert_eq!(position_key(&[("spreadsheet", "\"LP Commitments\"")]), position_key(&[("spreadsheet", "LP Commitments")]));
    assert_eq!(position_key(&[("spreadsheet", "\"LP Commitments\"")]), r#"[["spreadsheet","LP Commitments"]]"#);
}

#[test]
fn the_key_is_order_independent_and_sorted_as_locale_compare_sorts() {
    let spec = serde_json::from_value::<Vec<_>>(json!([
        { "name": "table", "kind": "position", "required": false },
        { "name": "Base", "kind": "position", "required": false },
        { "name": "base", "kind": "position", "required": false },
    ]))
    .unwrap();
    let key = |pairs: &[(&str, &str)]| super::helpers::position_key(&spec, Some(&args(pairs)));
    // The TypeScript's answer for the same call (2026-10-07); a blank value
    // pins nothing, and the escapes come out of the unquoted value.
    assert_eq!(
        key(&[("table", r#" "t \"q\" \\ " "#), ("Base", "B"), ("base", "  ")]),
        r#"[["Base","B"],["table","t \"q\" \\ "]]"#
    );
    assert_eq!(key(&[("table", "\"b\""), ("base", "\"a\"")]), key(&[("base", "\"a\""), ("table", "\"b\"")]));
}

#[test]
fn the_schema_key_is_the_bare_credential_until_a_position_is_pinned() {
    assert_eq!(instance_schema_key(Some("Sheets Probe"), Some("")), "Sheets Probe");
    assert_eq!(instance_schema_key(None, Some("")), "");
    assert_eq!(instance_schema_key(None, Some("[]")), "::[]");
    let a = instance_schema_key(Some("Sheets Probe"), Some(&position_key(&[("spreadsheet", "\"LP Commitments\"")])));
    let b = instance_schema_key(Some("Sheets Probe"), Some(&position_key(&[("spreadsheet", "\"Board Pack\"")])));
    assert_ne!(a, b);
}

/// Review Focus 2: both the positioned key and its unpositioned fallback
/// exist; the positioned one is the answer.
#[test]
fn a_pinned_position_resolves_its_own_schema_over_the_fallback() {
    let positioned = instance_schema_key(Some("Sheets Probe"), Some(&position_key(&[("spreadsheet", "\"LP Commitments\"")])));
    let snapshot = sheets(json!({ "Sheets Probe": schema_with("Spreadsheet"), positioned: schema_with("LPs (table)") }));
    let pinned = args(&[("credentials", "Sheets Probe"), ("spreadsheet", "\"LP Commitments\"")]);
    assert_eq!(collections(snapshot.instantiate("google_drive", &pinned)), ["LPs (table)"]);
    assert_eq!(collections(snapshot.instantiate("google_drive", &args(&[("credentials", "Sheets Probe")]))), ["Spreadsheet"]);
}

#[test]
fn an_undescribed_position_falls_back_to_the_meta_position() {
    let snapshot = sheets(json!({ "Sheets Probe": schema_with("Spreadsheet") }));
    let pinned = args(&[("credentials", "Sheets Probe"), ("spreadsheet", "\"Never Described\"")]);
    assert_eq!(collections(snapshot.instantiate("google_drive", &pinned)), ["Spreadsheet"]);
}

#[test]
fn an_unresolvable_credential_is_untyped_position_or_not() {
    let snapshot = sheets(json!({ "Sheets Probe": schema_with("Spreadsheet") }));
    let other = args(&[("credentials", "Other Probe"), ("spreadsheet", "\"LP Commitments\"")]);
    assert!(snapshot.instantiate("google_drive", &other).is_none());
    assert!(snapshot.instantiate("google_drive", &args(&[])).is_none());
    assert!(snapshot.instantiate("nope", &args(&[])).is_none());
    // A backtick-quoted credential name is the name.
    let quoted = args(&[("credentials", " `Sheets Probe` ")]);
    assert_eq!(collections(snapshot.instantiate("google_drive", &quoted)), ["Spreadsheet"]);
}

#[test]
fn an_adapter_without_a_credential_reads_its_credential_free_schema() {
    let snapshot = json!({
        "adapters": { "email": { "constructionArgs": [], "canFire": true, "schemas": { "": schema_with("messages") } } },
        "credentials": {}, "plugins": {},
    });
    let snapshot = CatalogSnapshot::load(&snapshot.to_string()).unwrap();
    assert_eq!(collections(snapshot.instantiate("email", &args(&[]))), ["messages"]);
    // `adapter(name)` is the entry minus the snapshot's own members.
    assert_eq!(serde_json::to_value(snapshot.adapter("email")).unwrap(), json!({ "constructionArgs": [], "canFire": true }));
}

#[test]
fn an_optional_credential_not_given_reads_the_credential_free_schema() {
    let snapshot = json!({
        "adapters": { "email": {
            "constructionArgs": [{ "name": "credentials", "kind": "credential", "required": false }],
            "schemas": { "": schema_with("messages"), "mail_keys": schema_with("sent") },
        } },
        "credentials": { "mail_keys": { "adapters": ["email"] } }, "plugins": {},
    });
    let snapshot = CatalogSnapshot::load(&snapshot.to_string()).unwrap();
    assert_eq!(collections(snapshot.instantiate("email", &args(&[]))), ["messages"]);
    assert_eq!(collections(snapshot.instantiate("email", &args(&[("credentials", "mail_keys")]))), ["sent"]);
    // Named but unknown is still untyped, never the credential-free schema.
    assert!(snapshot.instantiate("email", &args(&[("credentials", "other")])).is_none());
}

#[test]
fn position_arg_options_are_published_and_absent_ones_unchecked() {
    let snapshot = json!({
        "adapters": { "google_drive": {
            "constructionArgs": spec(), "schemas": {},
            "constructionArgOptions": { "Sheets Probe": { "spreadsheet": ["LP Commitments", "Board Pack"] } },
        } },
        "credentials": { "Sheets Probe": { "adapter": "google_drive" } }, "plugins": {},
    });
    let snapshot = CatalogSnapshot::load(&snapshot.to_string()).unwrap();
    let options = snapshot.construction_arg_options("google_drive", Some("Sheets Probe"), "spreadsheet");
    assert_eq!(options, Some(&["LP Commitments".to_string(), "Board Pack".to_string()][..]));
    assert_eq!(snapshot.construction_arg_options("google_drive", None, "spreadsheet"), None);
    // The legacy single-adapter credential reads as the multi-adapter form.
    assert_eq!(snapshot.credential("Sheets Probe").unwrap().adapters, ["google_drive"]);
}

// ── Loading ──

#[test]
fn a_member_the_typescript_does_not_declare_is_refused() {
    let snapshot = json!({ "adapters": {}, "credentials": {}, "plugins": {}, "extra": 1 });
    assert!(CatalogSnapshot::load(&snapshot.to_string()).unwrap_err().contains("extra"));
    let schema = json!({ "positions": { "Row": { "properties": {}, "edges": {}, "colour": "red" } }, "collections": {}, "writableRoots": {} });
    assert!(sheets_result(json!({ "": schema })).unwrap_err().contains("colour"));
}

/// A member a host filed says which type it is a member of and the field
/// and value it is labelled by; a position filed without it still loads.
#[test]
fn a_filed_member_carries_the_type_it_is_one_of_and_its_label() {
    let schema = json!({
        "positions": {
            "Base": { "properties": { "Name": "text" }, "edges": {} },
            "Base \"b2\"": { "properties": { "Name": "text" }, "edges": {}, "member": { "of": "Base", "field": "Name", "value": "Ops" } }
        },
        "collections": { "Bases": { "target": "Base" } },
        "writableRoots": {}
    });
    let catalog = sheets_result(json!({ "": schema })).unwrap();
    let positions = &catalog.adapters["a"].schemas[""].positions;
    let member = positions["Base \"b2\""].member.as_ref().unwrap();
    assert_eq!((member.of.as_str(), member.field.as_str(), member.value.as_str()), ("Base", "Name", "Ops"));
    assert_eq!(positions["Base"].member, None);
}

#[test]
fn the_adapter_s_own_words_are_read_wherever_it_may_write_them() {
    let schema = json!({
        "positions": { "Row": {
            "properties": { "Name": "text" },
            "edges": { "Cells": { "target": "Row", "description": "The row's cells." } },
            "description": "One row.",
            "fieldDocs": { "Name": "What the row is called." }
        } },
        "collections": {},
        "writableRoots": {}
    });
    let snapshot = json!({
        "adapters": { "sheets": { "constructionArgs": [], "description": "Spreadsheets.", "schemas": { "": schema } } },
        "credentials": {},
        "plugins": { "shout": { "args": [], "priced": false, "description": "Says it louder." } }
    });
    let catalog = CatalogSnapshot::load(&snapshot.to_string()).unwrap();
    let adapter = &catalog.adapters["sheets"];
    assert_eq!(adapter.spec.description.as_deref(), Some("Spreadsheets."));
    let row = &adapter.schemas[""].positions["Row"];
    assert_eq!(row.description.as_deref(), Some("One row."));
    assert_eq!(row.field_docs.as_ref().and_then(|d| d.get("Name")).map(String::as_str), Some("What the row is called."));
    assert_eq!(row.edges["Cells"].description.as_deref(), Some("The row's cells."));
    assert_eq!(catalog.plugins["shout"].description.as_deref(), Some("Says it louder."));
}

fn catalog_with_edge(edge: Value) -> Result<CatalogSnapshot, String> {
    let schema = json!({ "positions": { "Row": { "properties": {}, "edges": { "Owner": edge } } }, "collections": {}, "writableRoots": {} });
    sheets_result(json!({ "": schema }))
}

fn owner_holds(catalog: &CatalogSnapshot) -> Option<EdgeHolds> {
    catalog.adapters["a"].schemas[""].positions["Row"].edges["Owner"].holds
}

#[test]
fn an_edge_says_how_many_records_it_holds_and_saying_nothing_means_many() {
    let read = |edge: Value| owner_holds(&catalog_with_edge(edge).unwrap());
    assert_eq!(read(json!({ "target": "Row", "holds": "one" })), Some(EdgeHolds::One));
    assert_eq!(read(json!({ "target": "Row", "holds": "oneOrZero" })), Some(EdgeHolds::OneOrZero));
    assert_eq!(read(json!({ "target": "Row" })), None);
}

#[test]
fn an_edge_count_that_is_neither_one_nor_one_or_zero_is_refused() {
    let refused = catalog_with_edge(json!({ "target": "Row", "holds": "many" })).unwrap_err();
    assert!(refused.contains("unknown variant `many`, expected `one` or `oneOrZero`"), "refused as a value the count does not take: {refused}");
}

#[test]
fn a_snapshot_carries_its_contract_version_and_an_unsupported_one_is_refused() {
    let at = |version: Value| json!({ "contractVersion": version, "adapters": {}, "credentials": {}, "plugins": {} }).to_string();
    assert_eq!(CatalogSnapshot::load(&at(json!(3))).unwrap().contract_version, Some(3));
    let refused = CatalogSnapshot::load(&at(json!(4))).unwrap_err();
    assert!(refused.contains("catalog snapshot") && refused.contains("version 4") && refused.contains("supported: 3"), "{refused}");
}

#[test]
fn a_snapshot_of_version_2_is_refused_naming_3() {
    let at = |version: Value| json!({ "contractVersion": version, "adapters": {}, "credentials": {}, "plugins": {} }).to_string();
    for version in [1, 2] {
        assert_eq!(
            CatalogSnapshot::load(&at(json!(version))).unwrap_err(),
            format!("the catalog snapshot carries contract version {version}, written before 0.13 retired the settings listen; this release reads version 3: rebuild the catalog with it")
        );
    }
}

#[test]
fn an_adapter_still_carrying_the_settings_listen_keys_is_refused() {
    let snapshot = json!({ "contractVersion": 3, "adapters": { "gh": { "constructionArgs": [], "schemas": {}, "triggerConfig": ["events"] } }, "credentials": {}, "plugins": {} });
    assert!(CatalogSnapshot::load(&snapshot.to_string()).unwrap_err().contains("triggerConfig"));
}

#[test]
fn a_snapshot_still_carrying_awaitable_is_refused() {
    let schema = json!({ "positions": { "Ticket": { "properties": {}, "edges": { "Reply": { "target": "Ticket", "awaitable": true } } } }, "collections": {}, "writableRoots": {} });
    assert!(sheets_result(json!({ "": schema })).unwrap_err().contains("awaitable"));
}

/// The supported list is the one the contracts index states, which the
/// TypeScript side's own test holds equal to `SUPPORTED_CATALOG_SNAPSHOT_VERSIONS`.
#[test]
fn the_supported_snapshot_versions_are_the_contracts_index() {
    let index = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/contracts/README.md")).unwrap();
    let row = index.lines().find(|line| line.starts_with("| catalog-snapshot |")).expect("the index has a catalog-snapshot row");
    let cells: Vec<&str> = row.split('|').map(str::trim).collect();
    let supported: Vec<u32> = cells[4].split(", ").map(|v| v.parse().unwrap()).collect();
    assert_eq!(supported, super::snapshot::SUPPORTED_CATALOG_SNAPSHOT_VERSIONS);
}

#[test]
fn a_schema_field_typed_as_only_the_checker_types_is_refused() {
    let schema = json!({ "positions": { "Row": { "properties": { "r": { "kind": "record" } }, "edges": {} } }, "collections": {}, "writableRoots": {} });
    assert!(sheets_result(json!({ "": schema })).unwrap_err().contains("Row.r"));
}

#[test]
fn an_update_shape_is_read_and_its_field_types_are_held_to_the_schema_s() {
    let shape = |field: Value| json!({ "positions": { "Theme": { "properties": {}, "edges": {} } }, "collections": {}, "writableRoots": {}, "updateShapes": { "Theme": { "fields": { "Accent": field }, "resultShape": {} } } });
    let loaded = sheets_result(json!({ "": shape(json!("text")) })).unwrap();
    let schema = &loaded.adapters["a"].schemas[""];
    assert!(schema.update_shapes.as_ref().is_some_and(|u| u.contains_key("Theme")));
    assert!(schema.writable_roots.is_empty() && schema.create_shapes.is_none());
    assert_eq!(resolve_borrowed_field(schema, "Theme", "Accent"), Some(&ty(json!("text"))));
    assert!(sheets_result(json!({ "": shape(json!({ "kind": "record" })) })).unwrap_err().contains("Theme.Accent"));
}

#[test]
fn a_schema_without_writable_roots_reads_as_having_none() {
    let schema = json!({ "positions": { "Row": { "properties": {}, "edges": {} } }, "collections": {} });
    let loaded = sheets_result(json!({ "": schema })).unwrap();
    assert!(loaded.adapters["a"].schemas[""].writable_roots.is_empty());
}

fn sheets_result(schemas: Value) -> Result<CatalogSnapshot, String> {
    let snapshot = json!({ "adapters": { "a": { "constructionArgs": [], "schemas": schemas } }, "credentials": {}, "plugins": {} });
    CatalogSnapshot::load(&snapshot.to_string())
}

/// Schema field order is observable, and is a JavaScript object's: array
/// index keys first, ascending, then the rest as written.
#[test]
fn data_keys_keep_javascript_s_order() {
    let text = r#"{"positions":{"Row":{"properties":{"z":"text","10":"number","a":"date","2":"file"},"edges":{}}},"collections":{},"writableRoots":{}}"#;
    let schema: InstanceSchema = serde_json::from_str(text).unwrap();
    let keys: Vec<&str> = schema.positions["Row"].properties.keys().map(String::as_str).collect();
    assert_eq!(keys, ["2", "10", "z", "a"]);
    let written = serde_json::to_string(&schema.positions["Row"].properties).unwrap();
    assert_eq!(written, r#"{"2":"file","10":"number","z":"text","a":"date"}"#);
}

// ── checker/__test__/json_type, value_unions ──

#[test]
fn json_is_a_surface_type_name_that_describes_as_itself() {
    assert_eq!(parse_field_type_name(Some("json")), Some(ty(json!("json"))));
    assert_eq!(parse_field_type_name(Some("absent")), None);
    assert_eq!(parse_field_type_name(None), None);
    assert_eq!(spell_field_type(&ty(json!("json"))), "json");
    assert_eq!(spell_field_type(&ty(json!({ "kind": "list", "of": "json" }))), "json[]");
}

#[test]
fn a_union_inside_another_type_is_parenthesised() {
    let text_or_number = json!({ "kind": "union", "of": ["number", "text"] });
    assert_eq!(spell_field_type(&ty(text_or_number.clone())), "number | text");
    assert_eq!(spell_field_type(&ty(json!({ "kind": "list", "of": text_or_number }))), "(number | text)[]");
    assert_eq!(spell_field_type(&ty(json!({ "kind": "maybeAbsent", "of": text_or_number }))), "number | text | null");
}

#[test]
fn a_tuples_run_starts_where_splice_would_put_it() {
    let cases = [
        (json!({ "kind": "tuple", "of": ["text", null, { "kind": "list", "of": "number" }], "rest": { "at": 1, "of": { "kind": "union", "of": ["text", "number"] } } }), "[text, ...(text | number)[], ?, number[]]"),
        (json!({ "kind": "tuple", "of": ["text"], "rest": { "at": -5, "of": null } }), "[...?[], text]"),
        (json!({ "kind": "tuple", "of": ["text", "number"], "rest": { "at": -1, "of": "date" } }), "[text, ...date[], number]"),
    ];
    for (type_, spelled) in cases {
        assert_eq!(spell_field_type(&ty(type_.clone())), spelled, "{type_}");
    }
    // Written as text: `json!` would sort the shape's keys.
    let shaped = r#"{"kind":"dict","of":"json","shape":{"b":"text","2":null,"a":{"kind":"enum","options":["x","y"],"open":{}}}}"#;
    let shaped: FieldType = serde_json::from_str(shaped).unwrap();
    assert_eq!(spell_field_type(&shaped), r#"{ `2`: ?, b: text, a: "x" | "y" | … }"#);
}

#[test]
fn a_variant_gives_a_bare_name_its_kind() {
    let variant = |t: Value| serde_json::to_value(variant_of(&ty(t))).unwrap();
    assert_eq!(variant(json!("text")), json!({ "kind": "text" }));
    let list = json!({ "kind": "list", "of": "text", "unordered": true });
    assert_eq!(variant(list.clone()), list);
}

// ── The other helpers ──

#[test]
fn a_refinement_key_sorts_the_filter_s_keys_by_utf16_units() {
    let filter: Value = serde_json::from_str("{\"b\":1,\"a\":[true,null,\"x\\n\\u0001\"],\"n\":1e21,\"🌍\":2,\"\u{ff61}\":3,\"m\":0.1}").unwrap();
    // The TypeScript's answer (2026-10-07): `🌍` (U+D83C…) before `｡` (U+FF61).
    assert_eq!(
        refinement_key("T", &filter),
        r#"["T","{\"a\":[true,null,\"x\\n\\u0001\"],\"b\":1,\"m\":0.1,\"n\":1e+21,\"🌍\":2,\"｡\":3}"]"#
    );
}

/// Review Focus 4: `unionVariants` sorts as `<` does, by UTF-16 units — an
/// astral member before one in U+E000–U+FFFF, where code-point order puts it
/// after.
#[test]
fn union_variants_sort_by_utf16_units() {
    let members: Vec<String> = ["b", "🌍", "\u{ff61}", "a", "b", "Z"].map(String::from).to_vec();
    assert_eq!(union_variants(&members), ["Z", "a", "b", "🌍", "\u{ff61}"]);
    assert_eq!(union_key(&["b".into(), "a".into()]), r#"["union",["a","b"]]"#);
    assert_eq!(union_display(&members), "Z | a | b | 🌍 | \u{ff61}");
}

#[test]
fn a_borrowed_type_is_a_dotted_path() {
    assert_eq!(borrowed_type_segments(Some("crm.companies.stage")), Some(vec!["crm".into(), "companies".into(), "stage".into()]));
    assert_eq!(borrowed_type_segments(Some("text")), None);
    assert_eq!(borrowed_type_segments(None), None);
}

#[test]
fn a_borrowed_field_prefers_the_write_surface() {
    let schema: InstanceSchema = serde_json::from_value(json!({
        "positions": { "companies": { "properties": { "stage": "text", "name": "text" }, "edges": {} } },
        "collections": {},
        "writableRoots": { "companies": { "fields": { "stage": { "kind": "enum", "options": ["Seed"] } }, "resultShape": {} } },
    }))
    .unwrap();
    assert_eq!(resolve_borrowed_field(&schema, "companies", "stage"), Some(&ty(json!({ "kind": "enum", "options": ["Seed"] }))));
    assert_eq!(resolve_borrowed_field(&schema, "companies", "name"), Some(&ty(json!("text"))));
    assert_eq!(resolve_borrowed_field(&schema, "companies", "nope"), None);
    assert_eq!(resolve_borrowed_field(&schema, "people", "name"), None);
}

#[test]
fn declared_types_keep_a_map_s_order() {
    let program = json!({ "statements": [
        { "kind": "type", "name": "B", "options": ["x"] },
        { "kind": "assign" },
        { "kind": "type", "name": "A", "options": ["y"] },
        { "kind": "type", "name": "B", "options": ["z"] },
    ] });
    let declared = declared_types_in(&program).unwrap();
    assert_eq!(serde_json::to_string(&declared).unwrap(), r#"{"B":{"kind":"enum","options":["z"]},"A":{"kind":"enum","options":["y"]}}"#);
}

#[test]
fn a_credential_argument_names_one_name() {
    assert_eq!(unwrap_credential_arg(" at_cred "), Some("at_cred".into()));
    assert_eq!(unwrap_credential_arg("`My Cred`"), Some("My Cred".into()));
    assert_eq!(unwrap_credential_arg("`My Cred` x"), None);
    assert_eq!(unwrap_credential_arg("Sheets Probe"), None);
    assert_eq!(unwrap_credential_arg(""), None);
}

// ── The query ──

fn query(snapshot: &Value, q: Value) -> Result<Value, Value> {
    let parse = |b: Vec<u8>| serde_json::from_slice::<Value>(&b).unwrap();
    query_json(&snapshot.to_string(), &q.to_string()).map(parse).map_err(parse)
}

#[test]
fn a_plugin_reads_with_its_argument_types() {
    // `argTypes` (main v0.10.6): optional, each argument's declared input type.
    let plugin = json!({ "args": ["data", "url"], "priced": true, "argTypes": { "data": "json", "url": "text" } });
    let snapshot = json!({ "adapters": {}, "credentials": {}, "plugins": { "p": plugin.clone() } });
    assert_eq!(query(&snapshot, json!({ "op": "plugin", "name": "p" })), Ok(json!({ "value": plugin })));
}

#[test]
fn a_plugin_without_priced_reads_as_unpriced_and_is_handed_back_as_written() {
    // Specs written before plugins declared `priced`: the TypeScript reads the absence as unpriced.
    let plugin = json!({ "args": ["data"] });
    let snapshot = json!({ "adapters": {}, "credentials": {}, "plugins": { "p": plugin.clone() } });
    let loaded = CatalogSnapshot::load(&snapshot.to_string()).unwrap();
    assert!(!loaded.plugins["p"].priced());
    assert_eq!(query(&snapshot, json!({ "op": "plugin", "name": "p" })), Ok(json!({ "value": plugin })));
}

#[test]
fn a_query_answers_a_value_or_nothing() {
    let snapshot = json!({
        "adapters": { "email": { "constructionArgs": [], "schemas": { "": schema_with("messages") } } },
        "credentials": { "c": { "adapters": ["email"] } }, "plugins": { "p": { "args": ["x"], "priced": false } },
    });
    let schema = query(&snapshot, json!({ "op": "instantiate", "adapter": "email", "args": {} })).unwrap();
    assert_eq!(schema["value"]["collections"], json!({ "messages": { "target": "Row" } }));
    assert_eq!(query(&snapshot, json!({ "op": "instantiate", "adapter": "x", "args": {} })), Ok(json!({})));
    assert_eq!(query(&snapshot, json!({ "op": "credentialNames" })), Ok(json!({ "value": ["c"] })));
    assert_eq!(query(&snapshot, json!({ "op": "plugin", "name": "p" })), Ok(json!({ "value": { "args": ["x"], "priced": false } })));
    assert_eq!(query(&snapshot, json!({ "op": "models" })), Ok(json!({})));
    let helper = json!({ "op": "helper", "name": "unionVariants", "args": [["b", "a"]] });
    assert_eq!(query(&json!(null), helper), Ok(json!({ "value": ["a", "b"] })));
    let undefined_arg = json!({ "op": "helper", "name": "parseFieldTypeName", "args": [null] });
    assert_eq!(query(&json!(null), undefined_arg), Ok(json!({})));
    let refused = query(&json!({ "adapters": {} }), json!({ "op": "adapter", "name": "x" })).unwrap_err();
    assert!(refused["error"]["message"].as_str().unwrap().starts_with("the snapshot does not read"));
}

// ── Depth ──

/// A field type `n` levels of `list of` deep, as text.
fn nested_list(n: usize) -> String {
    format!("{}\"text\"{}", r#"{"kind":"list","of":"#.repeat(n), "}".repeat(n))
}

/// A snapshot whose one property is typed `nested_list(n)`; its JSON nests
/// eight levels above the type.
fn deep_snapshot(n: usize) -> String {
    format!(
        r#"{{"adapters":{{"a":{{"constructionArgs":[],"schemas":{{"":{{"positions":{{"p":{{"properties":{{"f":{}}},"edges":{{}}}}}},"collections":{{}},"writableRoots":{{}}}}}}}}}},"credentials":{{}},"plugins":{{}}}}"#,
        nested_list(n)
    )
}

#[test]
fn catalog_json_is_bounded_well_inside_the_stack() {
    use super::types::MAX_CATALOG_DEPTH;
    let limit = MAX_CATALOG_DEPTH - 8;
    assert!(CatalogSnapshot::load(&deep_snapshot(limit)).is_ok());
    assert_eq!(
        CatalogSnapshot::load(&deep_snapshot(limit + 1)).unwrap_err(),
        format!("it nests deeper than {MAX_CATALOG_DEPTH} levels")
    );
    let describe = |n: usize| {
        let q = format!(r#"{{"op":"helper","name":"describeFieldType","args":[{}]}}"#, nested_list(n));
        query_json("", &q).map(|b| String::from_utf8(b).unwrap()).map_err(|b| String::from_utf8(b).unwrap())
    };
    assert!(describe(MAX_CATALOG_DEPTH).is_ok());
    assert_eq!(
        describe(MAX_CATALOG_DEPTH + 1).unwrap_err(),
        format!(r#"{{"error":{{"message":"the type does not read: it nests deeper than {MAX_CATALOG_DEPTH} levels"}}}}"#)
    );
    // A refinement's filter is a lowered expression, held to the deeper bound.
    let filter = format!("{}1{}", "[".repeat(1_000), "]".repeat(1_000));
    let q = format!(r#"{{"op":"helper","name":"refinementKey","args":[{{"type":"T","filter":{filter}}}]}}"#);
    assert!(query_json("", &q).is_ok());
}

#[test]
fn either_credential_form_refuses_a_member_it_does_not_declare() {
    for credential in [json!({ "adapters": ["a"], "extra": 1 }), json!({ "adapter": "a", "extra": 1 })] {
        let snapshot = json!({ "adapters": {}, "credentials": { "c": credential }, "plugins": {} });
        assert!(CatalogSnapshot::load(&snapshot.to_string()).is_err(), "{credential}");
    }
}

// ── the current language's members (docs/contracts/catalog-snapshot.md) ──

/// A snapshot carrying a type's `deletable` and an edge's `resources` loads
/// (the reader refuses an undeclared member), and neither is stripped on the
/// way back out.
#[test]
fn a_snapshot_carries_deletable_and_resources() {
    let schema = json!({
        "positions": {
            "Company": { "properties": { "name": "text" }, "edges": { "Resources": { "target": "Attached Resource", "resources": true } }, "deletable": true },
            "Attached Resource": { "properties": { "Name": "text", "URL": "text", "Type": "text" }, "edges": {} },
        },
        "collections": {},
        "writableRoots": {},
    });
    let snapshot = json!({
        "adapters": { "kg": { "constructionArgs": [], "schemas": { "": schema.clone() } } },
        "credentials": {},
        "plugins": {},
    });
    let loaded = CatalogSnapshot::load(&snapshot.to_string()).unwrap();
    let read = &loaded.adapters["kg"].schemas[""];
    assert_eq!(read.positions["Company"].deletable, Some(true));
    assert_eq!(read.positions["Company"].edges["Resources"].resources, Some(true));
    assert_eq!(read.positions["Attached Resource"].deletable, None);
    assert_eq!(serde_json::to_value(read).unwrap(), schema);
}

/// A branded field type (`text & Brand<"claim:email/address">`) loads and
/// goes back out as it came; it is a schema type, as its base is; and a
/// member the reader does not declare is still refused on it.
#[test]
fn a_branded_field_type_round_trips_and_an_unknown_member_on_it_is_refused() {
    let branded = json!({ "kind": "branded", "of": "text", "brands": ["claim:email/address"] });
    let schema = json!({
        "positions": { "Message": { "properties": { "Email": branded.clone() }, "edges": {} } },
        "collections": { "Messages": { "target": "Message" } },
        "writableRoots": {},
    });
    let snapshot = |schema: Value| json!({ "adapters": { "chat": { "constructionArgs": [], "schemas": { "": schema } } }, "credentials": {}, "plugins": {} });
    let loaded = CatalogSnapshot::load(&snapshot(schema.clone()).to_string()).unwrap();
    let read = &loaded.adapters["chat"].schemas[""];
    assert_eq!(serde_json::to_value(read).unwrap(), schema);
    assert!(ty(branded).is_schema());
    assert_eq!(spell_field_type(&ty(json!({ "kind": "branded", "of": "text", "brands": ["b", "a"] }))), r#"text & Brand<"a"> & Brand<"b">"#);
    let stray = json!({
        "positions": { "Message": { "properties": { "Email": { "kind": "branded", "of": "text", "brands": ["claim:email/address"], "proven": true } }, "edges": {} } },
        "collections": {},
        "writableRoots": {},
    });
    assert!(CatalogSnapshot::load(&snapshot(stray).to_string()).is_err());
}

/// A plugin declares itself pure, with the age a host may keep its answer; a
/// plugin that says nothing is not pure; and an age without purity is refused.
#[test]
fn a_plugin_declares_itself_pure_with_a_maximum_age() {
    let spec = |extra: &str| -> Result<PluginSpec, String> { read_catalog(&format!(r#"{{"args":["email"],"priced":false{extra}}}"#)) };
    let pure = spec(r#","pure":true,"maxAgeSeconds":60"#).unwrap();
    assert!(pure.pure());
    assert_eq!(pure.max_age_seconds, Some(60));
    assert_eq!(serde_json::to_value(&pure).unwrap()["maxAgeSeconds"], json!(60));
    let silent = spec("").unwrap();
    assert!(!silent.pure());
    assert_eq!(silent.max_age_seconds, None);
    assert!(spec(r#","pure":true"#).unwrap().pure());
    let refused = spec(r#","maxAgeSeconds":60"#).unwrap_err();
    assert!(refused.contains("maxAgeSeconds"), "{refused}");
    assert!(spec(r#","pure":false,"maxAgeSeconds":60"#).is_err());
    assert!(spec(r#","pure":true,"maxAgeSeconds":0"#).is_err());
}

/// A plugin's argument may ask for a branded type, as a function's does.
#[test]
fn a_plugin_argument_type_may_be_branded() {
    let spec: PluginSpec = read_catalog(r#"{"args":["email"],"priced":false,"argTypes":{"email":{"kind":"branded","of":"text","brands":["claim:email/address"]}}}"#).unwrap();
    assert_eq!(serde_json::to_value(&spec).unwrap()["argTypes"]["email"]["brands"], json!(["claim:email/address"]));
}

fn catalog_with_refusals(refusals: Option<Value>) -> CatalogSnapshot {
    let mut schema = json!({ "positions": { "Row": { "properties": {}, "edges": {} } }, "collections": {}, "writableRoots": {} });
    if let Some(refusals) = refusals {
        schema["refusals"] = refusals;
    }
    sheets_result(json!({ "": schema })).unwrap()
}

#[test]
fn an_instance_schema_with_refusals_round_trips() {
    let refusals = json!({ "Row": [
        { "kind": "LegalHold", "description": "A hold forbids the change.", "fields": { "Rule text": "text", "Until": "date" } },
        { "kind": "Locked", "fields": {} },
    ] });
    let catalog = catalog_with_refusals(Some(refusals.clone()));
    let schema = &catalog.adapters["a"].schemas[""];
    let held = &schema.refusals.as_ref().unwrap()["Row"];
    assert_eq!(held.len(), 2);
    assert_eq!(held[0].kind, "LegalHold");
    assert_eq!(held[0].description.as_deref(), Some("A hold forbids the change."));
    assert_eq!(held[0].fields.keys().map(String::as_str).collect::<Vec<_>>(), ["Rule text", "Until"]);
    assert_eq!(held[1].description, None);
    assert_eq!(serde_json::to_value(schema).unwrap()["refusals"], refusals);
    let reread: InstanceSchema = serde_json::from_value(serde_json::to_value(schema).unwrap()).unwrap();
    assert_eq!(&reread, schema);
}

#[test]
fn an_instance_schema_without_refusals_serialises_as_before() {
    let catalog = catalog_with_refusals(None);
    let schema = &catalog.adapters["a"].schemas[""];
    assert!(schema.refusals.is_none());
    assert!(serde_json::to_value(schema).unwrap().get("refusals").is_none());
}

fn catalog_with_collection(collection: Value) -> Result<CatalogSnapshot, String> {
    let schema = json!({ "positions": { "Row": { "properties": {}, "edges": {} } }, "collections": { "Rows": collection }, "writableRoots": {} });
    let snapshot = json!({ "adapters": { "a": { "constructionArgs": [], "schemas": { "": schema } } }, "credentials": {}, "plugins": {} });
    CatalogSnapshot::load(&snapshot.to_string())
}

#[test]
fn a_collection_carries_its_expected_count_or_none() {
    let counted = catalog_with_collection(json!({ "target": "Row", "expectedRecords": 40 })).unwrap();
    assert_eq!(counted.adapters["a"].schemas[""].collections["Rows"].expected_records, Some(40));
    let uncounted = catalog_with_collection(json!({ "target": "Row" })).unwrap();
    assert_eq!(uncounted.adapters["a"].schemas[""].collections["Rows"].expected_records, None);
}

#[test]
fn a_negative_or_fractional_count_is_refused_at_load() {
    assert!(catalog_with_collection(json!({ "target": "Row", "expectedRecords": -1 })).is_err());
    assert!(catalog_with_collection(json!({ "target": "Row", "expectedRecords": 1.5 })).is_err());
}
