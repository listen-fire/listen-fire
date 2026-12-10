//! What a write sends for a field, by the catalog's declared type of the
//! field, by the module's `describe` entry for it, and by the value: the
//! checker types the write by the catalog, so a list written to a field the
//! catalog declares a list is sent as a list, whatever `describe` says. Every
//! other cell is as `describe` decides it (a list into a field that holds
//! one value joined into one text, a value into a field `describe` says
//! holds many wrapped as one).

use super::test_time::block_on;
use super::*;
use serde_json::json;

/// What the catalog declares the written field `F`.
#[derive(Clone, Copy, Debug)]
enum Declared {
    List,
    Text,
    Json,
    /// The catalog does not describe the module's records at all (no
    /// schema).
    Undescribed,
}

/// What the module's `describe` says of `F`.
#[derive(Clone, Copy, Debug)]
enum Described {
    Many,
    One,
    Json,
    Unlisted,
}

fn catalog(declared: Declared) -> Catalog {
    let field = match declared {
        Declared::List => json!({ "kind": "list", "of": "text" }),
        Declared::Text | Declared::Undescribed => json!("text"),
        Declared::Json => json!({ "kind": "maybeAbsent", "of": "json" }),
    };
    let schema = json!({
        "positions": {
            "Item": { "properties": { "F": field }, "edges": {} }
        },
        "collections": { "Items": { "target": "Item" } },
        "writableRoots": { "Item": { "fields": { "F": field }, "resultShape": { "externalId": "text" } } }
    });
    let schemas = match declared {
        Declared::Undescribed => json!({}),
        _ => json!({ "": schema }),
    };
    // The write is fired by an arrival on another module, `bell`.
    let bell = json!({ "": {
        "positions": { "Owner": { "properties": { "Name": "text" }, "edges": {} } },
        "collections": { "Owner": { "target": "Owner", "readable": false, "listenable": true, "delivery": "connection" } },
        "writableRoots": {}
    } });
    let json = json!({
        "adapters": {
            "bell": { "constructionArgs": [], "canFire": true, "schemas": bell },
            "shelf": { "constructionArgs": [], "schemas": schemas }
        },
        "credentials": {},
        "plugins": {}
    });
    Catalog::from_json(&json.to_string()).unwrap()
}

struct Shelf {
    described: Described,
    calls: Vec<(String, Data)>,
}

impl Adapters for Shelf {
    fn resolve(&mut self, _request: AdapterRequest) -> HostFuture<AdapterInstance> {
        ready(Ok(AdapterInstance { id: "shelf".into(), methods: ["createRecord", "resolveEntity", "describe"].map(String::from).to_vec() }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        self.calls.push((call.method.clone(), call.args.clone()));
        ready(Ok(match call.method.as_str() {
            "describe" => {
                let entry = |more: Vec<(&str, Data)>| {
                    let mut entry = vec![("displayName", Data::text("F")), ("fieldId", Data::text("F"))];
                    entry.extend(more);
                    vec![Data::map(entry)]
                };
                let fields = match self.described {
                    Described::Many => entry(vec![("kind", Data::text("string")), ("cardinality", Data::text("many"))]),
                    Described::One => entry(vec![("kind", Data::text("string"))]),
                    Described::Json => entry(vec![("kind", Data::text("json"))]),
                    Described::Unlisted => Vec::new(),
                };
                AdapterReply::ok(Data::map([("fields", Data::List(fields))]))
            }
            "resolveEntity" => AdapterReply::ok(Data::map([("candidates", Data::List(Vec::new()))])),
            "createRecord" => AdapterReply::ok(Data::map([("adapterType", Data::text("shelf")), ("externalId", Data::text("w1")), ("recordType", Data::text("Item")), ("data", Data::map(Vec::<(&str, Data)>::new()))])),
            other => AdapterReply::error("adapter_error", format!("the shelf does not answer {other}")),
        }))
    }
}

/// What the checker says of `write store-[:Items]-> { F: value }` (its first
/// error's code, else "clean"), and what the write sends for `F` (a run
/// checks its program first: a refused one sends nothing, "not run").
fn written(declared: Declared, described: Described, value: &str) -> (String, Json) {
    let source = format!("import {{ bell, shelf }} from adapters\nb = connect bell\nstore = connect shelf\nfunction m(o: <b-[:Owner]->>) {{\n  write store-[:Items]-> {{ F: {value} }}\n}}\nlisten to b-[:Owner]-> fire m\n");
    let catalog = catalog(declared);
    let checked = check(&source, &catalog, LANGUAGE_VERSION).into_iter().find(|p| p.severity == Severity::Error).map_or("clean".to_string(), |p| p.code);
    let event = Event::new("bell", Data::map([("Name", Data::text("Ada"))])).of_type("owner").about("Owner", "o1");
    let input = RunInput::new(&source, event, "2026-12-10T12:00:00.000Z").function("m").catalog(catalog);
    let mut shelf = Shelf { described, calls: Vec::new() };
    match block_on(run(&mut Hosts::new().adapters(&mut shelf), &input)).unwrap() {
        Outcome::Finished(_) => {}
        Outcome::Failed(failure) if failure.code.as_deref() == Some("MOVENG_CHECK") => return (checked, json!("not run")),
        other => panic!("{declared:?} {described:?} {value}: not finished: {other:?}"),
    }
    let (_, args) = shelf.calls.iter().find(|(method, _)| method == "createRecord").unwrap_or_else(|| panic!("nothing written: {:?}", shelf.calls));
    (checked, args.get("fields").and_then(|f| f.get("F")).map_or(Json::Null, Data::to_json))
}

const LIST: &str = "[\"x\", \"n\"]";
const SCALAR: &str = "\"x\"";

/// The whole table: (catalog, describe, value) → (the checker, what is sent).
#[test]
fn a_write_sends_a_list_into_a_field_the_catalog_declares_a_list() {
    use Declared as C;
    use Described as D;
    let list = || json!(["x", "n"]);
    let joined = || json!("x, n");
    let one = || json!("x");
    let refused = || json!("not run");
    let wrapped = || json!(["x"]);
    #[rustfmt::skip]
    let rows: Vec<(Declared, Described, &str, &str, Json)> = vec![
        // The catalog declares a list: a list is sent as one, whatever `describe` says.
        (C::List, D::Many, LIST, "clean", list()),
        (C::List, D::One, LIST, "clean", list()),
        (C::List, D::Json, LIST, "clean", list()),
        (C::List, D::Unlisted, LIST, "clean", list()),
        (C::List, D::Many, SCALAR, "clean", wrapped()),
        (C::List, D::One, SCALAR, "clean", one()),
        (C::List, D::Json, SCALAR, "clean", one()),
        (C::List, D::Unlisted, SCALAR, "clean", one()),
        // The catalog declares text: the checker refuses a list, and so does a run, which sends nothing.
        (C::Text, D::Many, LIST, "MOV_WRITE_FIELD_TYPE", refused()),
        (C::Text, D::One, LIST, "MOV_WRITE_FIELD_TYPE", refused()),
        (C::Text, D::Json, LIST, "MOV_WRITE_FIELD_TYPE", refused()),
        (C::Text, D::Unlisted, LIST, "MOV_WRITE_FIELD_TYPE", refused()),
        (C::Text, D::Many, SCALAR, "clean", wrapped()),
        (C::Text, D::One, SCALAR, "clean", one()),
        (C::Text, D::Json, SCALAR, "clean", one()),
        (C::Text, D::Unlisted, SCALAR, "clean", one()),
        // The catalog declares JSON: the checker takes a list; a run sends what `describe` decides.
        (C::Json, D::Many, LIST, "clean", list()),
        (C::Json, D::One, LIST, "clean", joined()),
        (C::Json, D::Json, LIST, "clean", list()),
        (C::Json, D::Unlisted, LIST, "clean", joined()),
        (C::Json, D::Many, SCALAR, "clean", wrapped()),
        (C::Json, D::One, SCALAR, "clean", one()),
        (C::Json, D::Json, SCALAR, "clean", one()),
        (C::Json, D::Unlisted, SCALAR, "clean", one()),
        // The catalog does not describe the field.
        (C::Undescribed, D::Many, LIST, "clean", list()),
        (C::Undescribed, D::One, LIST, "clean", joined()),
        (C::Undescribed, D::Json, LIST, "clean", list()),
        (C::Undescribed, D::Unlisted, LIST, "clean", joined()),
        (C::Undescribed, D::Many, SCALAR, "clean", wrapped()),
        (C::Undescribed, D::One, SCALAR, "clean", one()),
        (C::Undescribed, D::Json, SCALAR, "clean", one()),
        (C::Undescribed, D::Unlisted, SCALAR, "clean", one()),
    ];
    let mut wrong = Vec::new();
    for (declared, described, value, checked, sent) in rows {
        let got = written(declared, described, value);
        if got != (checked.to_string(), sent.clone()) {
            wrong.push(format!("{declared:?} {described:?} {value}: got {got:?}, want ({checked}, {sent})"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
