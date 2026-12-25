//! A written type's list of members breaks across lines wherever TypeScript's
//! union may: after `<`, after `|`, before `|`, before `>`, with a leading `|`
//! on the first member, and with a comment line between members. The members
//! may be quoted text, a type's name, a walk or `null`. Every break parses to
//! the tree of the one line form, in every place a written type is read.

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

/// What the members are. `null` is a member like any other, always last.
struct Kind {
    name: &'static str,
    members: &'static [&'static str],
}

const KINDS: &[Kind] = &[
    Kind { name: "text only", members: &["\"A\"", "\"#1\"", "\"C\""] },
    Kind { name: "names only", members: &["Deal", "Company"] },
    Kind { name: "a name and null", members: &["number", "null"] },
    Kind { name: "text and null", members: &["\"A\"", "\"B\"", "null"] },
    Kind { name: "a walk and a name", members: &["crm-[:Deal]->", "Company"] },
];

/// How the members are laid out: what follows the opening bracket, what
/// stands between members, what precedes the closing bracket.
struct Form {
    name: &'static str,
    after_open: &'static str,
    leading_bar: bool,
    separator: &'static str,
    /// The separator before the last member, where it differs.
    last_separator: Option<&'static str>,
    before_close: &'static str,
}

const ONE_LINE: Form = Form { name: "one line", after_open: "", leading_bar: false, separator: " | ", last_separator: None, before_close: "" };

const FORMS: &[Form] = &[
    ONE_LINE,
    Form { name: "break after each bar", separator: " |\n    ", ..ONE_LINE },
    Form { name: "break after the last bar only", last_separator: Some(" |\n    "), ..ONE_LINE },
    Form { name: "break after the open bracket", after_open: "\n    ", ..ONE_LINE },
    Form { name: "break before the close bracket", before_close: "\n", ..ONE_LINE },
    Form { name: "break before each bar", separator: "\n    | ", ..ONE_LINE },
    Form { name: "leading bar on every member", after_open: "\n    ", leading_bar: true, separator: "\n    | ", before_close: "\n", ..ONE_LINE },
    Form { name: "comment line between members", separator: "\n    # between\n    | ", ..ONE_LINE },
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
    Place { name: "a record type's field", source: "type K = {TYPE}\n", open: "<{ a: ", close: " }>" },
];

/// Cells whose one line form is itself refused: the language has no such
/// type there, so there is no tree to compare a broken layout with.
const NOT_WRITTEN: &[(&str, &str)] = &[
    ("names only", "a record type's field"),
    ("a name and null", "a record type's field"),
    ("text and null", "a record type's field"),
    ("a walk and a name", "a record type's field"),
];

fn members_laid_out(kind: &Kind, form: &Form) -> String {
    let mut text = String::new();
    if form.leading_bar {
        text.push_str("| ");
    }
    for (index, member) in kind.members.iter().enumerate() {
        if index > 0 {
            let last = index == kind.members.len() - 1;
            text.push_str(if last { form.last_separator.unwrap_or(form.separator) } else { form.separator });
        }
        text.push_str(member);
    }
    text
}

fn written(place: &Place, kind: &Kind, form: &Form) -> String {
    let type_ = format!("{}{}{}{}{}", place.open, form.after_open, members_laid_out(kind, form), form.before_close, place.close);
    place.source.replace("{TYPE}", &type_)
}

#[test]
fn every_break_parses_to_the_one_line_form_for_every_kind_of_member_in_every_place() {
    let mut failures = Vec::new();
    let mut not_written = Vec::new();
    for kind in KINDS {
        for place in PLACES {
            let one_line = written(place, kind, &FORMS[0]);
            let Ok(expected) = tree(&one_line) else {
                not_written.push((kind.name, place.name));
                continue;
            };
            for form in &FORMS[1..] {
                let source = written(place, kind, form);
                match tree(&source) {
                    Ok(found) if found == expected => {}
                    Ok(found) => failures.push(format!("{} / {} / {}: a different tree\n{source}\n{found}", kind.name, place.name, form.name)),
                    Err(why) => failures.push(format!("{} / {} / {}: {why}\n{source}", kind.name, place.name, form.name)),
                }
            }
        }
    }
    assert_eq!(not_written, NOT_WRITTEN, "the cells whose one line form does not parse");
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

#[test]
fn the_statement_after_a_type_broken_across_lines_reports_its_own_line_and_column() {
    let one_line = tree("type K = <number | null>\ntype M = 1\n").unwrap_err();
    let broken = tree("type K = <\n  number\n  | null\n>\ntype M = 1\n").unwrap_err();
    let column = one_line.split_once(": ").unwrap().0.strip_prefix("line 2 ").unwrap();
    assert!(broken.starts_with(&format!("line 5 {column}")), "{broken} against {one_line}");
}

#[test]
fn a_hash_inside_a_quoted_choice_is_text_not_a_comment() {
    let broken = tree("type K = <\n  \"#1\"\n  | \"B\" # the second\n>\n").unwrap();
    let one_line = tree("type K = <\"#1\" | \"B\">\n").unwrap();
    assert_eq!(broken, one_line);
    assert!(broken.to_string().contains("\"#1\""), "{broken}");
}

#[test]
fn a_type_that_closes_never_takes_the_next_line_for_a_member() {
    let source = "x: <number | null> = 1\n| \"A\"\n";
    let refusal = tree(source).unwrap_err();
    assert!(refusal.starts_with("line 2 "), "{refusal}");
    assert!(tree("x: <Deal>\ny = 1\n").unwrap_err().starts_with("line 1 "));
}
