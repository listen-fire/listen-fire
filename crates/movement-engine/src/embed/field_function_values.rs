//! A function a write's destination field offers (Slack's message
//! formatter, `SHOUT` here) is called by its bare name inside that field's
//! value, anywhere in it: inside a closure's body (`map`), a condition's
//! arm, an argument. The checker takes it there and nowhere else, and the
//! run calls the module's `invokeFieldFunction` wherever the checker took it.

use super::test_time::block_on;
use super::*;
use serde_json::json;

fn catalog() -> Catalog {
    let json = json!({
        "adapters": { "post": { "constructionArgs": [], "canFire": true, "schemas": { "": {
            "positions": {
                "Board": { "properties": { "Name": "text" }, "edges": {} },
                "Note": { "properties": { "Title": "text", "Body": { "kind": "maybeAbsent", "of": "text" } }, "edges": {} }
            },
            "collections": {
                "Board": { "target": "Board", "readable": false, "listenable": true, "delivery": "connection" },
                "Notes": { "target": "Note" }
            },
            "writableRoots": { "Note": { "fields": { "Title": "text", "Body": { "kind": "maybeAbsent", "of": "text" } }, "fieldFunctions": { "Title": ["SHOUT"] }, "resultShape": { "externalId": "text" } } }
        } } } },
        "credentials": {},
        "plugins": {}
    });
    Catalog::from_json(&json.to_string()).unwrap()
}

#[derive(Default)]
struct Post {
    calls: Vec<(String, Data)>,
}

impl Adapters for Post {
    fn resolve(&mut self, _request: AdapterRequest) -> HostFuture<AdapterInstance> {
        ready(Ok(AdapterInstance { id: "post".into(), methods: ["createRecord", "resolveEntity", "describe", "getFieldValue", "invokeFieldFunction"].map(String::from).to_vec() }))
    }

    fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
        self.calls.push((call.method.clone(), call.args.clone()));
        ready(Ok(match call.method.as_str() {
            "describe" => AdapterReply::ok(Data::map([(
                "fields",
                Data::List(vec![
                    Data::map([("displayName", Data::text("Title")), ("kind", Data::text("text")), ("functions", Data::List(vec![Data::map([("name", Data::text("SHOUT"))])]))]),
                    Data::map([("displayName", Data::text("Body")), ("kind", Data::text("text"))]),
                ]),
            )])),
            "invokeFieldFunction" => {
                let said = call.args.get("args").and_then(|a| a.get("instructions")).and_then(Data::as_text).unwrap_or_default().to_uppercase();
                AdapterReply::ok(Data::text(format!("{said}!")))
            }
            "getFieldValue" => {
                let field = call.args.get("fieldId").and_then(Data::as_text).unwrap_or_default().to_string();
                let data = call.args.get("position").and_then(|p| p.get("identity")).and_then(|i| i.get("data")).cloned();
                AdapterReply::ok(data.and_then(|d| d.get(&field).cloned()).unwrap_or(Data::Null))
            }
            "resolveEntity" => AdapterReply::ok(Data::map([("candidates", Data::List(Vec::new()))])),
            "createRecord" => {
                let fields = call.args.get("fields").cloned().unwrap_or(Data::Null);
                AdapterReply::ok(Data::map([("adapterType", Data::text("post")), ("externalId", Data::text("n1")), ("recordType", Data::text("Note")), ("data", fields)]))
            }
            other => AdapterReply::error("adapter_error", format!("post does not answer {other}")),
        }))
    }
}

/// The fields `fields` writes, or the check's errors by code, or the run's
/// failure.
fn written(fields: &str) -> Result<Json, String> {
    let source = format!("import {{ post }} from adapters\nwall = connect post\nfunction m(b: <wall-[:Board]->>) {{\n  write wall-[:Notes]-> {{ {fields} }}\n}}\nlisten to wall-[:Board]-> fire m\n");
    let catalog = catalog();
    let refused: Vec<String> = check(&source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).map(|p| format!("{} {}", p.code, p.message)).collect();
    if !refused.is_empty() {
        return Err(format!("refused {}", refused.join(", ")));
    }
    let event = Event::new("post", Data::map([("Name", Data::text("news"))])).of_type("board").about("Board", "b1");
    let input = RunInput::new(&source, event, "2026-12-10T12:00:00.000Z").function("m").catalog(catalog);
    let mut post = Post::default();
    match block_on(run(&mut Hosts::new().adapters(&mut post), &input)).unwrap() {
        Outcome::Finished(_) => {}
        Outcome::Failed(failure) => return Err(failure.message),
        other => panic!("not finished: {other:?}"),
    }
    let (_, args) = post.calls.iter().find(|(method, _)| method == "createRecord").unwrap_or_else(|| panic!("nothing written: {:?}", post.calls));
    Ok(args.get("fields").map_or(Json::Null, Data::to_json))
}

/// The calls the run made of the module's `invokeFieldFunction`.
fn invoked(fields: &str) -> usize {
    let source = format!("import {{ post }} from adapters\nwall = connect post\nfunction m(b: <wall-[:Board]->>) {{\n  write wall-[:Notes]-> {{ {fields} }}\n}}\nlisten to wall-[:Board]-> fire m\n");
    let event = Event::new("post", Data::map([("Name", Data::text("news"))])).of_type("board").about("Board", "b1");
    let input = RunInput::new(&source, event, "2026-12-10T12:00:00.000Z").function("m").catalog(catalog());
    let mut post = Post::default();
    assert!(matches!(block_on(run(&mut Hosts::new().adapters(&mut post), &input)).unwrap(), Outcome::Finished(_)));
    post.calls.iter().filter(|(method, _)| method == "invokeFieldFunction").count()
}

/// In a condition's arm the function runs when that arm is taken, and only
/// then; the check takes it there.
#[test]
fn a_field_function_in_a_conditions_arm_runs_when_the_arm_is_taken() {
    assert_eq!(written("Title: SHOUT(\"hi\")"), Ok(json!({ "Title": "HI!" })));
    assert_eq!(written("Title: b.Name == \"news\" ? SHOUT(\"a\") : \"b\""), Ok(json!({ "Title": "A!" })));
    assert_eq!(written("Title: b.Name == \"old\" ? SHOUT(\"a\") : \"b\""), Ok(json!({ "Title": "b" })));
    assert_eq!(invoked("Title: b.Name == \"old\" ? SHOUT(\"a\") : \"b\""), 0);
    assert_eq!(written("Title: Text.lower(SHOUT(b.Name))"), Ok(json!({ "Title": "news!" })));
}

/// Inside a closure's body (`map(xs, (x) => SHOUT(x))`) the field's
/// functions are not in scope: a closure's body runs as statements of its
/// own, its expressions evaluated with no write field (combinator.rs
/// `invoke_closure_bound`, eval.rs's `field_function` check), so the run
/// would fail the call. The check refuses it first, by the same rule, in
/// the value of the field that offers it as anywhere else.
#[test]
fn a_field_function_inside_a_closures_body_is_refused_by_the_check_as_the_run_refuses_it() {
    for fields in [
        "Title: Text.join(map([\"a\", \"b\"], (x) => SHOUT(x)), \",\")",
        "Title: Text.join(map([\"a\"], (x) => x == \"a\" ? SHOUT(x) : x), \",\")",
    ] {
        let refused = written(fields).unwrap_err();
        assert!(refused.starts_with("refused MOV_FUNCTION_UNKNOWN 'SHOUT' is no function of the language: it is offered by 'Title' of Note"), "{fields}: {refused}");
    }
}
