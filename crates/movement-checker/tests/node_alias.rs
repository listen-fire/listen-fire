//! An alias of a declared node is accepted where the node's own name is
//! (0.17.1): `graph<Dl>`, `extract([t], Dl)`, `node X extends Dl` and a
//! listen's landing `<Dl>`, each with the verdict the name gets. An alias of
//! anything else stays refused there.

use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{
  "hooks":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Request":{"properties":{},"edges":{},"undescribed":true}},
    "collections":{"Requests":{"target":"Request","readable":false,"listenable":true,"delivery":"connection"}},
    "writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;

const NODES: &str = "import { hooks as hooks_module } from adapters\nhooks = connect hooks_module\nnode Deal {\n  Name: <text>\n}\ntype Dl = <Deal>\ntype Dl2 = <Dl>\ntype Score = <number | null>\nfunction take(d: <Deal>) { return d.Name }\n";

/// What the checker says of `body` after the nodes, with `name` standing for
/// the type under test, as the codes and messages (the name spelled `T`).
fn verdict(body: &str, name: &str) -> Vec<String> {
    let source = format!("{NODES}{}", body.replace("T", name));
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    movement_checker::check_source(&source, &catalog, options)
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity.is_none())
        .map(|d| format!("{} {}", d.code, d.message.replace(name, "T")))
        .collect()
}

fn same_verdict(body: &str) {
    let named = verdict(body, "Deal");
    assert_eq!(named, Vec::<String>::new(), "the node's own name is clean: {body}");
    for alias in ["Dl", "Dl2"] {
        assert_eq!(verdict(body, alias), named, "{alias}: {body}");
    }
}

#[test]
fn graph_takes_an_alias_of_a_node() {
    same_verdict("function build() {\n  return graph<T> { Name: \"a\" }\n}\n");
}

#[test]
fn extract_takes_an_alias_of_a_node() {
    same_verdict("function pull() {\n  return extract([\"a deal\"], T)\n}\n");
}

#[test]
fn extends_takes_an_alias_of_a_node() {
    same_verdict("node Big extends T {\n  Size: <number>\n}\nfunction big(b: <Big>) { return b.Name }\n");
}

#[test]
fn a_listen_landing_takes_an_alias_of_a_node() {
    same_verdict("listen to hooks-[:Requests]-><T> fire take\n");
}

#[test]
fn an_alias_of_what_is_no_node_stays_refused_at_those_places() {
    for body in [
        "function build() {\n  return graph<T> { Name: \"a\" }\n}\n",
        "function pull() {\n  return extract([\"a deal\"], T)\n}\n",
        "node Big extends T {\n  Size: <number>\n}\n",
        "listen to hooks-[:Requests]-><T> fire take\n",
    ] {
        let direct = verdict(body, "Score");
        assert!(!direct.is_empty(), "{body}");
        // An alias of Score is refused as Score is, naming the alias's own name.
        let aliased = verdict(&format!("type Sc = <Score>\n{body}"), "Sc");
        assert_eq!(aliased.len(), direct.len(), "{body}: {aliased:?} vs {direct:?}");
    }
}

/// What the checker says of `source`, as the codes and messages.
fn errors_of(source: &str) -> Vec<String> {
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    movement_checker::check_source(source, &catalog, options)
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity.is_none())
        .map(|d| format!("{} {}", d.code, d.message))
        .collect()
}

/// The engine refuses a `type` written inside a function (MOVENG_UNSUPPORTED,
/// the statement itself, since 0.17.0), so the checker refuses it once,
/// saying where it goes: an alias of a node, of text choices, of any type.
#[test]
fn a_type_inside_a_function_is_refused_with_where_to_put_it() {
    let node = "import { hooks as hooks_module } from adapters\nhooks = connect hooks_module\nnode Deal {\n  Name: <text>\n}\nfunction build() {\n  type Dl = <Deal>\n  return graph<Dl> { Name: \"a\" }\n}\n";
    let choices = "function pick() {\n  type Stage = <\"A\" | \"B\">\n  s: <Stage> = \"A\"\n  return s\n}\n";
    let nullable = "function total(xs: <(number | null)[]>) {\n  type Score = <number | null>\n  s: <Score> = 1\n  return s\n}\n";
    let nested = "function f(go: <boolean>) {\n  if (go) {\n    type Score = <number | null>\n  }\n  return 1\n}\n";
    for (source, name) in [(node, "Dl"), (choices, "Stage"), (nullable, "Score"), (nested, "Score")] {
        let found = errors_of(source);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with("MOV_TYPE_NOT_AT_FILE_LEVEL "), "{found:?}");
        assert!(found[0].contains(&format!("type {name}")) && found[0].contains("top of the file"), "{found:?}");
    }
}
