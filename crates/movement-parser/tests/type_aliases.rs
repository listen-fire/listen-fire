//! `type` names any declared type (0.17.1): TypeScript's alias. The written
//! text choices keep their shape (`options`); any other type is held as a
//! typed variable's is (`type`).

use serde_json::{Value, json};

fn declared(source: &str) -> Value {
    let program = movement_parser::stmt::parse_program(source, false).unwrap_or_else(|e| panic!("{source}: {}", e.message));
    serde_json::to_value(&program.statements[0]).unwrap()
}

fn refused(source: &str) -> String {
    match movement_parser::stmt::parse_program(source, false) {
        Ok(_) => panic!("{source} parsed"),
        Err(refusal) => refusal.message,
    }
}

#[test]
fn text_choices_keep_their_shape() {
    let thesis = declared("type Thesis = <\"Seed\" | \"Series A\">\n");
    assert_eq!(thesis["options"], json!(["Seed", "Series A"]));
    assert!(thesis.get("type").is_none(), "{thesis}");
}

#[test]
fn an_alias_names_any_declared_type() {
    let cases: &[(&str, &str, &str)] = &[
        ("<number>", "/graph", "number"),
        ("<number | null>", "/nullable", "true"),
        ("<number[]>", "/kind", "list"),
        ("<(number | null)[]>", "/of/kind", "nullable"),
        ("<{ a: number, b?: text }>", "/kind", "record"),
        ("<{ a: number } | null>", "/kind", "nullable"),
        ("<crm-[:Companies]->>", "/hopsRaw", "-[:Companies]->"),
        ("<crm-[:Companies]-> | null>", "/nullable", "true"),
        ("<crm-[:Company]->.Stage>", "/field", "Stage"),
        ("<crm-[:Memo]-> | crm-[:Remark]->>", "/kind", "union"),
        ("<crm-[:Memo]-> | crm-[:Remark]-> | null>", "/nullable", "true"),
        ("<Score>", "/graph", "Score"),
        ("<Score[]>", "/of/name", "Score"),
        ("<text & Brand<\"email\">>", "/kind", "branded"),
    ];
    for (written, at, expected) in cases {
        let alias = declared(&format!("type T = {written}\n"));
        assert_eq!(alias["options"], json!([]), "{written}: {alias}");
        let found = &alias["type"].pointer(at).unwrap_or_else(|| panic!("{written}: no {at} in {alias}"));
        let found = found.as_str().map_or_else(|| found.to_string(), str::to_string);
        assert_eq!(found, *expected, "{written}: {alias}");
    }
}

#[test]
fn an_alias_takes_what_a_typed_variable_refuses() {
    assert!(refused("type T = <number[] | null>\n").contains("A list is never absent"));
    assert!(refused("type T = <number | null | null>\n").contains("one '| null'"));
    assert!(refused("type T = number\n").contains("angle brackets"));
    assert!(refused("type T = <\"A\" | 1>\n").contains("written as text"));
}

/// `<"Seed" | "Series A">` written in place, as a `type` names it: on a
/// parameter, a return and a typed variable, with `| null`, and in a list
/// through a grouping.
#[test]
fn text_choices_are_written_in_place() {
    let program = movement_parser::stmt::parse_program("function f(s: <\"Seed\" | \"Series A\">, m: <\"A\" | null>, xs: <(\"A\" | \"B\")[]>): <\"Seed\" | null> {\n  t: <\"Seed\" | \"Series A\"> = s\n  return null\n}\ntype M = <\"A\" | \"B\" | null>\n", false).unwrap_or_else(|e| panic!("{}", e.message));
    let tree = serde_json::to_value(&program.statements).unwrap();
    let f = &tree[0];
    assert_eq!(f["params"][0]["type"], json!({ "kind": "choices", "options": ["Seed", "Series A"], "span": f["params"][0]["type"]["span"] }), "{f}");
    assert_eq!((f["params"][1]["type"]["kind"].as_str(), f["params"][1]["type"]["of"]["kind"].as_str()), (Some("nullable"), Some("choices")), "{f}");
    assert_eq!(f["params"][2]["type"]["of"]["options"], json!(["A", "B"]), "{f}");
    assert_eq!(f["returnType"]["of"]["options"], json!(["Seed"]), "{f}");
    assert_eq!(f["body"][0]["type"]["options"], json!(["Seed", "Series A"]), "{f}");
    assert_eq!((tree[1]["options"].clone(), tree[1]["type"]["kind"].clone()), (json!([]), json!("nullable")), "{tree}");
    assert!(refused("function f(s: <\"A\" | \"B\"[]>) {\n}\n").contains("with a grouping"));
    assert!(refused("function f(s: <\"A\" | number>) {\n}\n").contains("written as text"));
}

#[test]
fn a_text_choice_is_read_through_the_string_literal_escape_rule() {
    let declared = declared("type Nails = <\"6\\\" nails\" | \"say \\\"hi\\\"\" | \"back\\\\slash\" | \"line\\nbreak\">\n");
    assert_eq!(declared["options"], json!(["6\" nails", "say \"hi\"", "back\\slash", "line\nbreak"]));
}

#[test]
fn a_text_choice_can_hold_an_interpolation_opener() {
    let escaped = declared("type Cost = <\"cost \\${x}\" | \"B\">\n");
    assert_eq!(escaped["options"], json!(["cost ${x}", "B"]));
    // Written raw it is an interpolation's opener, which must close.
    assert_eq!(declared("type Cost = <\"cost ${x}\">\n")["options"], json!(["cost ${x}"]));
    assert!(refused("type Cost = <\"a ${ b\">\n").contains("Unterminated"));
    assert_eq!(declared("type Cost = <\"a \\${ b\">\n")["options"], json!(["a ${ b"]));
}
