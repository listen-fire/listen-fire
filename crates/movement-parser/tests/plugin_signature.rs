//! A plugin's declaration read as a function signature: its required inputs
//! by position, every other input as the keys of one optional last record.
//!
//!   cargo test -p listen-fire-parser --test plugin_signature -- --nocapture
//!
//! `fixtures/plugin_declarations.json` holds what `@lf/web`, `@lf/pdf` and
//! `@lf/jev` publish today (their declarations run through the module kit's
//! `pluginSpecsOf`), so the reading is proved against declarations nothing
//! here wrote.

use movement_parser::catalog::plugin_args::{ArityMisfit, NamedInputs};
use movement_parser::catalog::types::PluginSpec;
use serde_json::{Value, json};

fn spec(declaration: Value) -> PluginSpec {
    serde_json::from_value(declaration).unwrap_or_else(|e| panic!("not a plugin declaration: {e}"))
}

fn members_of(value: &Value) -> Option<Vec<(String, Value)>> {
    value.as_object().map(|members| members.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}

fn named(spec: &PluginSpec, values: Vec<Value>) -> Result<NamedInputs<Value>, ArityMisfit> {
    spec.signature().named(values, members_of)
}

fn pairs(inputs: &NamedInputs<Value>) -> Value {
    Value::Object(inputs.named.iter().cloned().collect())
}

fn research() -> PluginSpec {
    spec(json!({
        "args": ["name", "context", "questions"], "priced": true,
        "argTypes": { "name": "text", "context": "text", "questions": "text" },
        "requiredArgs": ["name"], "effects": {}
    }))
}

#[test]
fn research_is_one_required_input_then_an_options_record() {
    let signature = research().signature();
    assert_eq!(signature.describe("research"), "research(name, options?: { context?, questions? })");
    assert_eq!(signature.params.len(), 1);
    assert!(signature.params[0].type_.is_some(), "the declared type travels with the name");
    assert!(!signature.extracted_record);
}

#[test]
fn named_reads_a_call_with_and_without_options() {
    let research = research();
    assert_eq!(pairs(&named(&research, vec![json!("Acme")]).unwrap()), json!({ "name": "Acme" }));
    assert_eq!(pairs(&named(&research, vec![json!("Acme"), json!(null)]).unwrap()), json!({ "name": "Acme" }));
    assert_eq!(pairs(&named(&research, vec![json!("Acme"), json!({})]).unwrap()), json!({ "name": "Acme" }));
    assert_eq!(pairs(&named(&research, vec![json!("Acme"), json!({ "context": "c" })]).unwrap()), json!({ "name": "Acme", "context": "c" }));
}

#[test]
fn named_drops_an_undeclared_key_and_keeps_a_null_member() {
    let inputs = named(&research(), vec![json!("Acme"), json!({ "context": "c", "extra": 1, "questions": null })]).unwrap();
    assert_eq!(pairs(&inputs), json!({ "name": "Acme", "context": "c", "questions": null }));
}

#[test]
fn named_reports_how_many_were_required_and_allowed() {
    let research = research();
    assert_eq!(named(&research, vec![]).unwrap_err(), ArityMisfit { required: 1, total: 2, got: 0 });
    assert_eq!(named(&research, vec![json!("a"), json!({}), json!(1)]).unwrap_err(), ArityMisfit { required: 1, total: 2, got: 3 });
}

#[test]
fn a_fed_input_is_a_positional_parameter_before_the_authors_and_the_rest_are_options() {
    let fed = spec(json!({
        "args": ["email"], "priced": true,
        "argTypes": { "email": "text", "text": "text" },
        "effects": {},
        "fedArgs": [{ "name": "text", "required": true }]
    }));
    assert_eq!(fed.signature().describe("vc_url_retrieval"), "vc_url_retrieval(text, options?: { email? })");
    assert_eq!(pairs(&named(&fed, vec![json!("t"), json!({ "email": "e" })]).unwrap()), json!({ "text": "t", "email": "e" }));
}

#[test]
fn an_input_fed_by_extraction_is_one_required_record_set_apart() {
    let fed = spec(json!({ "args": [], "priced": true, "effects": {}, "fedByExtraction": true }));
    let signature = fed.signature();
    assert_eq!(signature.describe("enrich"), "enrich(record)");
    assert!(signature.extracted_record);
    let inputs = named(&fed, vec![json!({ "a": 1 })]).unwrap();
    assert_eq!(inputs.extracted_record, Some(json!({ "a": 1 })));
    assert!(inputs.named.is_empty());
    assert_eq!(named(&fed, vec![]).unwrap_err(), ArityMisfit { required: 1, total: 1, got: 0 });
}

#[test]
fn only_required_inputs_means_no_options_parameter() {
    let classify = spec(json!({
        "args": ["subject", "labels", "question"], "priced": true,
        "argTypes": { "subject": "text", "labels": "text", "question": "text" },
        "requiredArgs": ["subject", "labels", "question"], "effects": {}
    }));
    assert_eq!(classify.signature().describe("classify"), "classify(subject, labels, question)");
    assert!(classify.signature().options.is_none());
    assert_eq!(named(&classify, vec![json!(1), json!(2), json!({ "question": "q" })]).unwrap().named.len(), 3);
    assert_eq!(named(&classify, vec![json!(1), json!(2), json!(3), json!({})]).unwrap_err(), ArityMisfit { required: 3, total: 3, got: 4 });
}

#[test]
fn an_input_that_is_not_required_and_named_options_is_a_key_of_the_record() {
    let spec = spec(json!({ "args": ["a", "options"], "priced": false, "effects": {}, "requiredArgs": ["a"] }));
    assert_eq!(spec.signature().describe("f"), "f(a, options?: { options? })");
}

#[test]
fn a_required_input_named_options_renames_the_record_settings() {
    let spec = spec(json!({ "args": ["options", "size"], "priced": false, "effects": {}, "requiredArgs": ["options"] }));
    assert_eq!(spec.signature().describe("f"), "f(options, settings?: { size? })");
}

#[test]
fn no_inputs_at_all_is_no_parameters() {
    let none = spec(json!({ "args": [], "priced": false, "effects": {} }));
    assert_eq!(none.signature().describe("now"), "now()");
    assert_eq!(pairs(&named(&none, vec![]).unwrap()), json!({}));
    assert_eq!(named(&none, vec![json!(1)]).unwrap_err(), ArityMisfit { required: 0, total: 0, got: 1 });
}

/// Every plugin declaration the repository holds: what the bundled modules
/// publish, and each catalog the checker's, the language's and the engine's
/// tests are written against.
fn every_declaration() -> Vec<(String, PluginSpec)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |relative: &str| -> Value {
        let path = root.join(relative);
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{relative}: {e}"))).unwrap_or_else(|e| panic!("{relative}: {e}"))
    };
    let mut found = Vec::new();
    for (package, plugins) in read("tests/fixtures/plugin_declarations.json").as_object().unwrap() {
        for (name, declaration) in plugins.as_object().unwrap() {
            found.push((format!("{package}/{name}"), spec(declaration.clone())));
        }
    }
    for catalog in [
        "../movement-checker/tests/fixtures/story/catalog.json",
        "../movement-checker/tests/rules.fixtures.json",
        "../movement-language/tests/handbook/catalog.json",
        "../movement-language/tests/fixtures/service/catalog.json",
        "../movement-engine/tests/oracle/priced.json",
    ] {
        collect_plugin_maps(&read(catalog), catalog, &mut found);
    }
    found
}

fn collect_plugin_maps(value: &Value, at: &str, found: &mut Vec<(String, PluginSpec)>) {
    match value {
        Value::Object(members) => {
            for (key, inner) in members {
                if key == "plugins" && inner.as_object().is_some_and(|plugins| plugins.values().all(|p| p.get("args").is_some())) {
                    for (name, declaration) in inner.as_object().unwrap() {
                        found.push((format!("{at} {name}"), spec(declaration.clone())));
                    }
                } else {
                    collect_plugin_maps(inner, &format!("{at}/{key}"), found);
                }
            }
        }
        Value::Array(items) => items.iter().enumerate().for_each(|(i, item)| collect_plugin_maps(item, &format!("{at}[{i}]"), found)),
        _ => {}
    }
}

#[test]
fn what_the_bundled_modules_publish_reads_as_these_signatures() {
    let all = every_declaration();
    let mut modules: Vec<String> = all
        .iter()
        .filter(|(at, _)| at.starts_with("@lf/") && at.matches('/').count() == 2 && !at.contains(".json"))
        .map(|(at, spec)| spec.signature().describe(at))
        .collect();
    // The fixture's keys come back sorted, not in the module's order.
    modules.sort();
    assert_eq!(
        modules,
        [
            "@lf/jev/classify(subject, labels, question)",
            "@lf/jev/score(subject, question)",
            "@lf/pdf/render(text, options?: { pageSize?, margin?, name? })",
            "@lf/web/fetch_url(url, options?: { email?, password? })",
            "@lf/web/linkedin_enrichment(record)",
            "@lf/web/linkedin_research(url, options?: { context? })",
            "@lf/web/render(text, options?: { pageSize?, margin?, name? })",
            "@lf/web/research(name, options?: { context?, questions?, website?, linkedin?, url? })",
            "@lf/web/vc_url_retrieval(text, options?: { email? })",
            "@lf/web/web_research(name, options?: { context?, website?, linkedin? })",
        ]
    );
}

#[test]
fn every_declaration_in_the_repository_reads_with_each_input_once() {
    let all = every_declaration();
    assert!(all.len() > 40, "only {} declarations found", all.len());
    for (at, spec) in &all {
        let signature = spec.signature();
        println!("{}", signature.describe(at));
        let mut names: Vec<&str> = signature.params.iter().map(|p| p.name.as_str()).collect();
        names.extend(signature.options.iter().flat_map(|o| o.members.iter().map(|(name, _)| name.as_str())));
        let mut declared: Vec<&str> = spec.args.iter().map(String::as_str).collect();
        if let Some(fed) = &spec.fed_args {
            declared.extend(fed.iter().map(|f| f.name.as_str()));
        }
        if signature.extracted_record {
            declared.push("record");
        }
        declared.sort_unstable();
        declared.dedup();
        names.sort_unstable();
        assert_eq!(names, declared, "{at}: every declared input is a parameter or an options key, once");
    }
}

/// The reading as a function agrees with the one a plain call was bound by
/// before it: the same parameters in the same order, and the options record
/// holds exactly the inputs that call took in its settings.
#[test]
fn the_signature_agrees_with_the_positional_reading_for_every_declaration() {
    use movement_parser::catalog::plugin_args::PluginCallSite;
    for (at, spec) in &every_declaration() {
        let signature = spec.signature();
        let called = spec.as_called();
        let positional = called.positional_params(PluginCallSite::Plain);
        let params: Vec<&str> = signature.params.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(params, positional, "{at}: the same parameters, in the same order");
        assert_eq!(signature.options.is_some(), called.takes_settings(PluginCallSite::Plain), "{at}: an options record exactly where the call took settings");
        let mut keys: Vec<&str> = signature.options.iter().flat_map(|o| o.members.iter().map(|(name, _)| name.as_str())).collect();
        let fed = called.fed_args.as_deref().unwrap_or_default();
        let mut taken_in_settings: Vec<&str> =
            called.args.iter().map(String::as_str).chain(fed.iter().map(|f| f.name.as_str())).filter(|name| !positional.contains(name)).collect();
        keys.sort_unstable();
        taken_in_settings.sort_unstable();
        taken_in_settings.dedup();
        assert_eq!(keys, taken_in_settings, "{at}: the options keys are the inputs the call wrote in its settings");
    }
}
