//! `<crm-[:Company]->[]>`: a record type as a member of a value type, written
//! in place or in a grouping that may hold a union of records or `| null`.

use movement_parser::ast::{ParamTypeRef, RecordTypeRef, Statement, TypeRef, ValueType};

fn param_type(written: &str) -> ParamTypeRef {
    let source = format!("function f(x: {written}) {{\n}}\n");
    let program = movement_parser::stmt::parse_program(&source, false).unwrap_or_else(|e| panic!("{source}: {}", e.message));
    let Statement::Movement(function) = &program.statements[0] else { panic!("{source}: no function") };
    function.params[0].type_.clone().unwrap_or_else(|| panic!("{source}: no type"))
}

fn parse_error(written: &str) -> String {
    let source = format!("function f(x: {written}) {{\n}}\n");
    match movement_parser::stmt::parse_program(&source, false) {
        Ok(_) => panic!("{source} parsed"),
        Err(refusal) => refusal.message,
    }
}

/// The tree as JSON with every `span` removed: two spellings that read alike compare equal.
fn shape(type_: &ParamTypeRef) -> serde_json::Value {
    fn strip(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(map) => {
                map.remove("span");
                map.values_mut().for_each(strip);
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut value = serde_json::to_value(type_).unwrap();
    strip(&mut value);
    value
}

#[test]
fn a_record_type_followed_by_brackets_is_a_list_of_it() {
    let ParamTypeRef::Value(ValueType::List { of, .. }) = param_type("<crm-[:Company]->[]>") else { panic!() };
    assert!(matches!(*of, ValueType::RecordOf { of: RecordTypeRef::One(TypeRef { ref graph, ref hops_raw, .. }), .. } if graph == "crm" && hops_raw.as_deref() == Some("-[:Company]->")));
    assert!(matches!(param_type("<crm-[:Company]->[][]>"), ParamTypeRef::Value(ValueType::List { of, .. }) if matches!(*of, ValueType::List { .. })));
    assert!(matches!(param_type("<{ cs: crm-[:Company]->[] }>"), ParamTypeRef::Value(ValueType::Record { .. })));
}

#[test]
fn a_grouping_holds_a_record_type_a_union_of_them_and_null() {
    assert_eq!(shape(&param_type("<(crm-[:Company]->)[]>")), shape(&param_type("<crm-[:Company]->[]>")));
    assert!(matches!(param_type("<(crm-[:Company]-> | null)[]>"), ParamTypeRef::Value(ValueType::List { of, .. }) if matches!(*of, ValueType::Nullable { ref of, .. } if matches!(**of, ValueType::RecordOf { .. }))));
    assert!(matches!(param_type("<(Co | Note)[]>"), ParamTypeRef::Value(ValueType::List { of, .. }) if matches!(*of, ValueType::RecordOf { of: RecordTypeRef::Union(_), .. })));
    let ParamTypeRef::Value(ValueType::List { of, .. }) = param_type("<(billing-[:Invoice]-> | billing-[:Document]-> | null)[]>") else { panic!() };
    let ValueType::Nullable { of, .. } = *of else { panic!("{of:?}") };
    let ValueType::RecordOf { of: RecordTypeRef::Union(union), .. } = *of else { panic!("{of:?}") };
    assert_eq!(union.members.iter().map(|m| m.hops_raw.as_deref()).collect::<Vec<_>>(), [Some("-[:Invoice]->"), Some("-[:Document]->")]);
    assert_eq!(union.nullable, None);
}

/// Written before the parser change, from the parser as it was on main: each
/// form that parsed then, with its tree's `shape`. The change leaves every
/// row equal.
const BEFORE: &[(&str, &str)] = &[
    ("<crm-[:Company]->>", r#"{"graph":"crm","hopsRaw":"-[:Company]->","position":"Company"}"#),
    ("<crm-[:A]-> | crm-[:B]->>", r#"{"kind":"union","members":[{"graph":"crm","hopsRaw":"-[:A]->","position":"A"},{"graph":"crm","hopsRaw":"-[:B]->","position":"B"}]}"#),
    ("<crm-[:A]-> | null>", r#"{"graph":"crm","hopsRaw":"-[:A]->","nullable":true,"position":"A"}"#),
    ("<Co[]>", r#"{"kind":"list","of":{"kind":"name","name":"Co"}}"#),
    ("<(number | null)[]>", r#"{"kind":"list","of":{"kind":"nullable","of":{"kind":"name","name":"number"}}}"#),
    ("<(\"a\" | \"b\")[]>", r#"{"kind":"list","of":{"kind":"choices","options":["a","b"]}}"#),
    ("<{ a: text }>", r#"{"keys":[{"name":"a","type":{"kind":"name","name":"text"}}],"kind":"record"}"#),
    ("<(number)[]>", r#"{"kind":"list","of":{"kind":"name","name":"number"}}"#),
    ("<Co | No>", r#"{"kind":"union","members":[{"graph":"Co"},{"graph":"No"}]}"#),
];

#[test]
fn what_parsed_before_parses_to_the_same_tree() {
    for (written, before) in BEFORE {
        assert_eq!(shape(&param_type(written)), serde_json::from_str::<serde_json::Value>(before).unwrap(), "{written}");
    }
}

#[test]
fn near_misses_are_refused_with_the_grouping_named() {
    let union = parse_error("<Co | Co[]>");
    assert!(union.contains("<(Co | Co)[]>"), "{union}");
    let addresses = parse_error("<crm-[:A]-> | crm-[:B]->[]>");
    assert!(addresses.contains("<(crm-[:A]-> | crm-[:B]->)[]>"), "{addresses}");
    let absent = parse_error("<crm-[:Company]->[] | null>");
    assert!(absent.contains("<(crm-[:Company]-> | null)[]>"), "{absent}");
}

#[test]
fn a_node_field_still_takes_no_list() {
    for written in ["<text[]>", "<Co[]>", "<crm-[:Company]->[]>"] {
        assert!(movement_parser::stmt::parse_program(&format!("node N {{\n  f: {written}\n}}\n"), false).is_err(), "{written}");
    }
}
