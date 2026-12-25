//! A written type's list of text choices breaks across lines wherever
//! TypeScript's union may: after `<`, after `|`, before `|`, before `>`, with a
//! leading `|` on the first choice, and with a comment line between choices.
//! Every break parses to the tree of the one line form, in every place a
//! written type is read.

use serde_json::Value;

fn without_spans(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter(|(key, _)| !key.to_ascii_lowercase().ends_with("span"))
                .map(|(key, inner)| (key, without_spans(inner)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(without_spans).collect()),
        other => other,
    }
}

fn tree(source: &str) -> Result<Value, String> {
    match movement_parser::stmt::parse_program(source, false) {
        Ok(program) => Ok(without_spans(serde_json::to_value(&program.statements).unwrap())),
        Err(refusal) => Err(format!("line {} column {}: {}", refusal.loc.line, refusal.loc.col, refusal.message)),
    }
}

/// How the choices are laid out: what follows the opening bracket, the
/// choices themselves, and what precedes the closing bracket.
struct Form {
    name: &'static str,
    after_open: &'static str,
    choices: &'static str,
    before_close: &'static str,
}

const FORMS: &[Form] = &[
    Form { name: "one line", after_open: "", choices: "\"A\" | \"B\" | \"C\"", before_close: "" },
    Form { name: "break after the bar", after_open: "", choices: "\"A\" |\n    \"B\" |\n    \"C\"", before_close: "" },
    Form { name: "break after the open bracket", after_open: "\n    ", choices: "\"A\" | \"B\" | \"C\"", before_close: "" },
    Form { name: "break before the close bracket", after_open: "", choices: "\"A\" | \"B\" | \"C\"", before_close: "\n" },
    Form { name: "break before each bar", after_open: "", choices: "\"A\"\n    | \"B\"\n    | \"C\"", before_close: "" },
    Form { name: "leading bar on every choice", after_open: "\n    ", choices: "| \"A\"\n    | \"B\"\n    | \"C\"", before_close: "\n" },
    Form { name: "comment line between choices", after_open: "", choices: "\"A\"\n    # the first\n    | \"B\" # the second\n    | \"C\"", before_close: "" },
];

/// `{TYPE}` is where the whole written type sits, brackets included.
struct Place {
    name: &'static str,
    source: &'static str,
    open: &'static str,
    close: &'static str,
}

const PLACES: &[Place] = &[
    Place { name: "a type declaration", source: "type K = {TYPE}\n", open: "<", close: ">" },
    Place { name: "a parameter", source: "function f(a: {TYPE}) {\n  return a\n}\n", open: "<", close: ">" },
    Place { name: "a return type", source: "function f(): {TYPE} {\n  return \"A\"\n}\n", open: "<", close: ">" },
    Place { name: "a typed variable", source: "s: {TYPE} = \"A\"\n", open: "<", close: ">" },
    Place { name: "an optional parameter", source: "function f(a: <text>, o?: {TYPE}) {\n  return a\n}\n", open: "<", close: ">" },
    Place { name: "the element of a list", source: "type K = {TYPE}\n", open: "<(", close: ")[]>" },
    Place { name: "a function type's parameter", source: "function f(g: <(t: {TYPE}) => <text>>) {\n  return g\n}\n", open: "<", close: ">" },
    Place { name: "a function type's return", source: "function f(g: <(t: <text>) => {TYPE}>) {\n  return g\n}\n", open: "<", close: ">" },
];

fn written(place: &Place, form: &Form) -> String {
    let type_ = format!("{}{}{}{}{}", place.open, form.after_open, form.choices, form.before_close, place.close);
    place.source.replace("{TYPE}", &type_)
}

#[test]
fn every_break_parses_to_the_one_line_form_in_every_place() {
    let mut failures = Vec::new();
    for place in PLACES {
        let one_line = written(place, &FORMS[0]);
        let expected = tree(&one_line).unwrap_or_else(|why| panic!("the one line form of {} does not parse: {why}\n{one_line}", place.name));
        for form in &FORMS[1..] {
            let source = written(place, form);
            match tree(&source) {
                Ok(found) if found == expected => {}
                Ok(found) => failures.push(format!("{} / {}: a different tree\n{source}\n{found}", place.name, form.name)),
                Err(why) => failures.push(format!("{} / {}: {why}\n{source}", place.name, form.name)),
            }
        }
    }
    assert!(failures.is_empty(), "{} cells fail:\n{}", failures.len(), failures.join("\n---\n"));
}

#[test]
fn a_break_before_the_null_choice_parses_to_the_one_line_form() {
    let one_line = tree("type K = <\"A\" | \"B\" | null>\n").unwrap();
    let broken = tree("type K = <\n  | \"A\"\n  | \"B\"\n  | null\n>\n").unwrap();
    assert_eq!(broken, one_line);
}

#[test]
fn a_wrong_choice_on_the_third_line_reports_the_third_line() {
    let refusal = tree("type K = <\n  \"A\"\n  | 1\n>\n").unwrap_err();
    assert!(refusal.starts_with("line 3 "), "{refusal}");
}
