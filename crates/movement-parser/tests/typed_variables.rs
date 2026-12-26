//! `s: <Thesis> = …`: a variable's type, written as a parameter's is, or a
//! field's type borrowed by path. A binding with no type keeps its tree.

use serde_json::{Value, json};

fn first(source: &str) -> Value {
    let program = movement_parser::stmt::parse_program(source, false).expect("parses");
    serde_json::to_value(&program.statements[0]).unwrap()
}

#[test]
fn a_binding_with_no_type_has_no_type_member() {
    let assign = first("x = 1");
    assert_eq!(assign["kind"], "assign");
    assert!(assign.get("type").is_none(), "{assign}");
}

#[test]
fn a_typed_variable_carries_its_type_as_a_parameter_does() {
    let named = first("s: <Thesis> = \"Hot\"");
    assert_eq!(named["kind"], "assign");
    assert_eq!(named["name"], "s");
    assert_eq!(named["type"]["graph"], "Thesis");
    let list = first("s: <Thesis[]> = [\"Hot\"]");
    assert_eq!(list["type"], json!({ "kind": "list", "of": { "kind": "name", "name": "Thesis", "span": list["type"]["of"]["span"] }, "span": list["type"]["span"] }));
    let record = first("r: <crm-[:Companies]->> = x");
    assert_eq!((record["type"]["graph"].as_str(), record["type"]["hopsRaw"].as_str()), (Some("crm"), Some("-[:Companies]->")));
    assert!(record["type"].get("field").is_none());
}

#[test]
fn a_field_s_type_is_borrowed_by_path() {
    let borrowed = first("s: <crm-[:Companies]->.Stage> = flag ? \"Seed\" : \"Series A\"");
    let type_ = &borrowed["type"];
    assert_eq!((type_["graph"].as_str(), type_["hopsRaw"].as_str(), type_["position"].as_str(), type_["field"].as_str()), (Some("crm"), Some("-[:Companies]->"), Some("Companies"), Some("Stage")));
    assert_eq!(borrowed["value"]["expr"]["raw"], "flag ? \"Seed\" : \"Series A\"");
}

/// The record a field's type is borrowed from may be written by its full
/// walk, read as a record type's walk is: the tree keeps the walk and the
/// field apart, so nothing splits a spelling to find them.
#[test]
fn a_borrowed_field_type_takes_a_walk() {
    let walk = "-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->";
    let variable = first(&format!("s: <pipeline{walk}.Amount> = \"1\""));
    let alias = first(&format!("type Amount = <pipeline{walk}.Amount | null>"));
    for type_ in [&variable["type"], &alias["type"]] {
        assert_eq!((type_["graph"].as_str(), type_["hopsRaw"].as_str(), type_["field"].as_str()), (Some("pipeline"), Some(walk), Some("Amount")), "{type_}");
        assert!(type_.get("position").is_none(), "a walk names no one position: {type_}");
    }
    assert_eq!(alias["type"]["nullable"], json!(true), "{alias}");
    let pinned = first("s: <pipeline-[d:Deals WHERE d.Stage == \"Won\"]->.Amount> = \"1\"");
    assert_eq!((pinned["type"]["hopsRaw"].as_str(), pinned["type"]["field"].as_str()), (Some("-[d:Deals WHERE d.Stage == \"Won\"]->"), Some("Amount")), "{pinned}");
}

/// A field of a record type a name is, with no hop (`<Ops.Name>`): the tree
/// keeps the name and the field, and the checker decides from what the name
/// is. A node's field keeps it as its text, as it keeps a hop's.
#[test]
fn a_borrowed_field_type_may_be_read_off_a_name_with_no_hop() {
    let variable = first("s: <Ops.Name> = \"x\"");
    let alias = first("type Name = <Ops.Name | null>");
    for type_ in [&variable["type"], &alias["type"]] {
        assert_eq!((type_["graph"].as_str(), type_["field"].as_str()), (Some("Ops"), Some("Name")), "{type_}");
        assert!(type_.get("hopsRaw").is_none() && type_.get("position").is_none(), "{type_}");
    }
    let node = first("node F {\n  Got: <Ops.Name>\n}");
    assert_eq!(node["root"]["fields"][0]["type"], "Ops.Name", "{node}");
    let refused = movement_parser::stmt::parse_program("s: <N.M.Name> = \"x\"", false).expect_err("a field of a field");
    assert!(refused.message.contains("<N-[:M]->.`Name`>"), "{}", refused.message);
}

/// A borrowed type names one field, written right after its address: no
/// name after the dot, a space on either side of the dot and a field of a
/// field are each refused.
#[test]
fn a_borrowed_field_type_names_one_field_right_after_its_address() {
    let refused = |written: &str| movement_parser::stmt::parse_program(&format!("s: <{written}> = \"1\"\n"), false).map(|_| ()).unwrap_err().message;
    let name_expected = |found: &str| format!("Expected the borrowed field name for the variable 's' (e.g. <text>, or a field's type by path, <crm-[:Company]->.Stage>), found '{found}'");
    assert_eq!(refused("pipeline-[:Deals]->."), name_expected(">"));
    assert_eq!(refused("pipeline-[:Deals]-> .Amount"), "Expected '>' to close the type '<pipeline', found '.'");
    assert_eq!(refused("pipeline-[:Deals]->. Amount"), name_expected(" "));
    assert_eq!(refused("pipeline-[:Deals]->.Amount.Sub"), "Expected '>' to close the type '<pipeline-[:Deals]->.Amount', found '.'");
}

#[test]
fn a_typed_variable_inside_a_body_and_a_type_with_no_value() {
    let program = movement_parser::stmt::parse_program("function f() {\n  s: <text> = \"a\"\n  return s\n}", false).expect("parses");
    let body = serde_json::to_value(&program.statements[0]).unwrap();
    assert_eq!(body["body"][0]["type"]["graph"], "text");
    let missing = movement_parser::stmt::parse_program("s: <text>\n", false).unwrap_err();
    assert!(missing.message.contains("a typed variable is written `s: <type> = value`"), "{}", missing.message);
}

/// A closure written inside an expression declares its return type as a
/// function does: `map(xs, (x): <Thesis> => …)`.
#[test]
fn a_closure_inside_an_expression_declares_its_return_type() {
    let tree = serde_json::to_value(movement_parser::expr::parse_expression("map(xs, (x): <Thesis> => x > 1 ? \"Hot\" : \"Warm\")").expect("parses")).unwrap();
    let closure = &tree["args"][1]["value"];
    assert_eq!(closure["kind"], "closure", "{tree}");
    assert_eq!(closure["returns"]["name"]["text"], "Thesis", "{closure}");
    let plain = serde_json::to_value(movement_parser::expr::parse_expression("map(xs, (x) => x)").expect("parses")).unwrap();
    assert!(plain["args"][1]["value"].get("returns").is_none());
}

fn refused(source: &str) -> String {
    match movement_parser::stmt::parse_program(source, false) {
        Ok(_) => panic!("{source} parsed"),
        Err(refusal) => refusal.message,
    }
}

/// A typed variable named with a statement word is refused for its name, as
/// `link = …` is, not as a malformed `link` statement.
#[test]
fn a_typed_variable_named_with_a_statement_word_is_refused_for_its_name() {
    assert_eq!(refused("link: <text> = \"x\""), refused("link = \"x\""));
}

/// `| null` after a union of records on a variable's type: the value is
/// one of the records, or absent (0.17.1).
#[test]
fn a_union_of_records_may_be_absent() {
    let program = movement_parser::stmt::parse_program("s: <crm-[:A]-> | crm-[:B]-> | null> = x", false).expect("parses");
    let tree = serde_json::to_value(&program.statements).unwrap();
    assert_eq!(tree[0]["type"]["nullable"], serde_json::json!(true), "{tree}");
}
