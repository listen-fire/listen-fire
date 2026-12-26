//! An optional last parameter (`o?: <T>`), as TypeScript's: a call may leave
//! it out, inside the body it is a value that may be absent, and a function
//! with one fits a place that expects its required parameters alone. Each
//! requirement is proven for a declared function, a closure value and a
//! parameter of a function type.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

/// `chat`: Channels → Messages, each arrival announced.
const CHAT: &str = r#"{"adapters":{"chat":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Channel":{"properties":{"Name":"text"},"edges":{"Messages":{"target":"Message","listenable":true,"identity":"Id","delivery":"connection"}}},
    "Message":{"properties":{"Id":"text","Text":"text"},"edges":{}}},
    "collections":{"Channels":{"target":"Channel"}},"writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

const F: &str = "function f(a: <text>, o?: <{ k?: text }>) {\n  return a\n}\n";

fn found(source: &str) -> Vec<(String, String)> {
    let catalog = CatalogSnapshot::load(CHAT).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    match check_source(source, &catalog, options) {
        Ok(found) => found.into_iter().filter(|d| d.code != "MOV_LISTEN_MISSING" && d.severity.is_none()).map(|d| (d.code, d.message)).collect(),
        Err(refused) => panic!("{source}\ndid not parse: {refused:?}"),
    }
}

/// `lines` inside a function with a text `t` and a list of text `xs`, after `head`.
fn inside(head: &str, lines: &str) -> Vec<(String, String)> {
    found(&format!("{head}function m(t: <text>, xs: <text[]>) {{\n{lines}\n}}\n"))
}

fn codes(found: &[(String, String)]) -> Vec<&str> {
    found.iter().map(|(code, _)| code.as_str()).collect()
}

fn message<'f>(found: &'f [(String, String)], code: &str) -> &'f str {
    found.iter().find(|(c, _)| c == code).map(|(_, m)| m.as_str()).unwrap_or_else(|| panic!("no {code} in {found:#?}"))
}

const CLEAN: [(String, String); 0] = [];

/// Too few and too many, against a callee named `name` of `(a, o?)`.
fn counted(head: &str, name: &str, one: &str) {
    assert_eq!(inside(head, &format!("  x = {name}(t)")), CLEAN);
    assert_eq!(inside(head, &format!("  x = {name}(t, {one})")), CLEAN);
    let none = inside(head, &format!("  x = {name}()"));
    assert_eq!(codes(&none), ["MOV_CALL_ARITY", "MOV_CALL_ARG_MISSING"], "{none:#?}");
    assert_eq!(message(&none, "MOV_CALL_ARITY"), format!("'{name}' takes 1 or 2 arguments (the last, 'o', may be left out), got 0"));
    let missing = message(&none, "MOV_CALL_ARG_MISSING");
    assert!(missing.contains("'a'") && !missing.contains("'o'") && !missing.contains("o?"), "{missing}");
    let three = inside(head, &format!("  x = {name}(t, {one}, 1)"));
    assert_eq!(codes(&three), ["MOV_CALL_ARITY"], "{three:#?}");
    assert_eq!(message(&three, "MOV_CALL_ARITY"), format!("'{name}' takes 1 or 2 arguments (the last, 'o', may be left out), got 3"));
}

// ---- A call may leave the optional argument out ----

#[test]
fn a_declared_function_is_called_with_or_without_its_optional_argument() {
    counted(F, "f", "{}");
}

#[test]
fn a_closure_value_is_called_with_or_without_its_optional_argument() {
    counted("g = (a: <text>, o?: <number>) => a\n", "g", "2");
}

#[test]
fn a_parameter_of_a_function_type_is_called_with_or_without_its_optional_argument() {
    let head = "function h(t: <text>, g: <(a: <text>, o?: <number>) => <text>>) {\n";
    let call = |args: &str| found(&format!("{head}  x = g({args})\n  return x\n}}\n"));
    assert_eq!(call("t"), CLEAN);
    assert_eq!(call("t, 2"), CLEAN);
    let none = call("");
    assert_eq!(codes(&none), ["MOV_CALL_ARITY", "MOV_CALL_ARG_MISSING"], "{none:#?}");
    assert_eq!(message(&none, "MOV_CALL_ARITY"), "'g' takes 1 or 2 arguments (the last, 'o', may be left out), got 0");
    assert!(!message(&none, "MOV_CALL_ARG_MISSING").contains("'o'"), "{none:#?}");
    let three = call("t, 2, 3");
    assert_eq!(codes(&three), ["MOV_CALL_ARITY"], "{three:#?}");
}

#[test]
fn an_exact_function_keeps_today_s_words() {
    let found = inside("function e(a: <text>) {\n  return a\n}\n", "  x = e(t, t)");
    assert_eq!(found, [("MOV_CALL_ARITY".to_string(), "'e' takes 1 argument, got 2".to_string())]);
}

#[test]
fn an_optional_argument_handed_is_held_to_its_type() {
    let wrong = inside(F, "  x = f(t, 1)");
    assert_eq!(codes(&wrong), ["MOV_CALL_ARG_TYPE"], "{wrong:#?}");
    assert_eq!(inside(F, "  x = f(t, null)"), CLEAN);
}

// ---- Inside the body it is a value that may be absent ----

/// The same body under `o?: <T>` and under `o: <T | null>`: the same findings.
fn as_nullable(params: (&str, &str), body: &str) -> Vec<(String, String)> {
    let optional = found(&format!("{}{body}", params.0));
    let nullable = found(&format!("{}{body}", params.1));
    assert_eq!(optional, nullable, "the optional parameter is typed as the one that says '| null'");
    optional
}

#[test]
fn a_declared_function_s_optional_parameter_may_be_absent_inside() {
    let params = ("function h(o?: <{ k?: text }>) {\n", "function h(o: <{ k?: text } | null>) {\n");
    assert_ne!(as_nullable(params, "  x = o.k\n  return x\n}\n"), CLEAN);
    assert_eq!(as_nullable(params, "  x = o?.k\n  return x\n}\n"), CLEAN);
    assert_eq!(as_nullable(params, "  if (o != null) {\n    return o.k\n  }\n  return null\n}\n"), CLEAN);
}

#[test]
fn a_closure_s_optional_parameter_may_be_absent_inside() {
    let head = "import { chat } from adapters\nc = connect chat\n";
    let record = (&*format!("{head}g = (ch?: <c-[:Channels]->>) => "), &*format!("{head}g = (ch: <c-[:Channels]-> | null>) => "));
    assert_ne!(as_nullable(record, "ch.Name\n"), CLEAN);
    assert_eq!(as_nullable(record, "ch?.Name\n"), CLEAN);
    let number = ("g = (n?: <number>) => ", "g = (n: <number | null>) => ");
    assert_ne!(as_nullable(number, "n + 1\n"), CLEAN);
    assert_eq!(as_nullable(number, "(n ?? 0) + 1\n"), CLEAN);
}

#[test]
fn a_function_type_s_optional_parameter_may_be_absent_where_it_is_called() {
    let head = "function h(g: <(a: <text>, o?: <number>) => <text>>) {\n";
    assert_eq!(found(&format!("{head}  x = g(\"a\", null)\n  return x\n}}\n")), CLEAN);
}

/// Review focus: a type that already says `| null`, or a record of a system,
/// is absent in one form, not nested, and a walk off it demands a test.
#[test]
fn an_optional_parameter_already_nullable_or_a_record_is_absent_once() {
    let text = ("function h(o?: <text | null>) {\n", "function h(o: <text | null>) {\n");
    assert_eq!(as_nullable(text, "  return o ?? \"none\"\n}\n"), CLEAN);
    let head = "import { chat } from adapters\nc = connect chat\n";
    let record = (&*format!("{head}function h(ch?: <c-[:Channels]->>) {{\n"), &*format!("{head}function h(ch: <c-[:Channels]-> | null>) {{\n"));
    assert_ne!(as_nullable(record, "  return ch.Name\n}\n"), CLEAN);
    assert_eq!(as_nullable(record, "  return ch?.Name\n}\n"), CLEAN);
    let both = (&*format!("{head}function h(ch?: <c-[:Channels]-> | null>) {{\n"), &*format!("{head}function h(ch: <c-[:Channels]-> | null>) {{\n"));
    assert_ne!(as_nullable(both, "  return ch.Name\n}\n"), CLEAN);
    assert_eq!(as_nullable(both, "  return ch?.Name\n}\n"), CLEAN);
}

// ---- Fitting function values, as TypeScript ----

#[test]
fn a_function_with_an_optional_parameter_fits_where_its_required_ones_are_expected() {
    let takes_one = "function use(g: <(a: <text>) => <text>>) {\n  return g(\"x\")\n}\n";
    assert_eq!(inside(takes_one, "  x = use((a: <text>, b?: <number>) => a)"), CLEAN);
    let takes_optional = "function use(g: <(a: <text>, b?: <number>) => <text>>) {\n  return g(\"x\")\n}\n";
    assert_eq!(inside(takes_optional, "  x = use((a: <text>, b?: <number>) => a)"), CLEAN);
    assert_eq!(inside(takes_optional, "  x = use((a: <text>) => a)"), CLEAN);
    let refused = inside(takes_optional, "  x = use((a: <text>, b: <number>) => a)");
    assert_eq!(codes(&refused), ["MOV_CALL_ARG_TYPE"], "{refused:#?}");
    assert_eq!(inside(takes_optional, "  x = use((a: <text>, b: <number | null>) => a)"), CLEAN);
    let two_required = inside(takes_one, "  x = use((a: <text>, b: <number>) => a)");
    assert_eq!(codes(&two_required), ["MOV_CALL_ARG_TYPE"], "{two_required:#?}");
}

#[test]
fn a_named_function_with_an_optional_parameter_fits_where_its_required_ones_are_expected() {
    let head = "function pick(a: <text>, b?: <number>): <text> {\n  return a\n}\nfunction use(g: <(a: <text>) => <text>>) {\n  return g(\"x\")\n}\n";
    assert_eq!(inside(head, "  x = use(pick)"), CLEAN);
}

/// Review focus: the count a list operation hands binds the optional
/// parameter absent; it never shifts a member into it.
#[test]
fn a_list_operation_hands_its_count_and_leaves_the_optional_parameter_absent() {
    // `map` hands no position, so a second parameter, optional or not, is
    // refused, naming `List.indexMap`.
    for refused in [inside("", "  ys = map(xs, (x: <text>, y?: <number>) => x)"), inside("", "  ys: <text[]> = map(xs, (x: <text>, y?: <number>) => y)")] {
        assert_eq!(codes(&refused).first(), Some(&"MOV_COLLECTION_OP_ARITY"), "{refused:#?}");
        assert!(message(&refused, "MOV_COLLECTION_OP_ARITY").contains("List.indexMap"), "{refused:#?}");
    }
    assert_eq!(inside("", "  n = reduce(xs, (acc, x, extra?) => acc, 0)"), CLEAN);
    assert_eq!(inside("", "  n: <number> = reduce(xs, (acc, x, extra?) => extra ?? acc, 0)"), CLEAN);
    assert_eq!(inside("", "  ys = Number.sort(xs, (x, extra?) => Text.length(x))"), CLEAN);
    let named = "function pick(x: <text>, y?: <number>): <text> {\n  return x\n}\n";
    assert_eq!(codes(&inside(named, "  ys = map(xs, pick)")), ["MOV_COLLECTION_OP_ARITY"]);
    let typed = "function each(xs: <text[]>, g: <(t: <text>, o?: <number>) => <text>>) {\n  return map(xs, g)\n}\n";
    // A parameter typed as a function may hold a plugin, whose optional last
    // parameter is its options: `map` leaving it absent is how it is called.
    assert_eq!(found(typed), CLEAN);
    let too_few = inside("", "  ys = map(xs, () => 1)");
    assert_eq!(codes(&too_few), ["MOV_COLLECTION_OP_ARITY"], "{too_few:#?}");
    let too_many = inside("", "  ys = filter(xs, (x, y, z?) => true)");
    assert_eq!(codes(&too_many), codes(&inside("", "  ys = filter(xs, (x, y) => true)")), "{too_many:#?}");
    assert!(message(&too_many, "MOV_COLLECTION_OP_ARITY").contains("this one takes 2 or 3"), "{too_many:#?}");
}

// ---- Fire and listen ----

#[test]
fn a_function_with_an_optional_parameter_is_fired_with_its_required_ones() {
    assert_eq!(inside(F, "  fire f(t)"), CLEAN);
}

#[test]
fn a_listen_fires_a_function_whose_one_required_parameter_is_what_lands() {
    let head = "import { chat } from adapters\nc = connect chat\n";
    let handler = "function h(m: <c-[:Message]->>, o?: <text>) {\n  return m.Text\n}\n";
    assert_eq!(found(&format!("{head}{handler}listen to c-[:Channels]->-[:Messages]-> fire h\n")), CLEAN);
    let two = "function h(m: <c-[:Message]->>, o: <text>) {\n  return m.Text\n}\n";
    assert_eq!(codes(&found(&format!("{head}{two}listen to c-[:Channels]->-[:Messages]-> fire h\n"))), ["MOV_LISTEN_PARAM_MISMATCH"]);
}

// ---- Spelling ----

#[test]
fn a_function_with_an_optional_parameter_is_spelled_with_its_question_mark() {
    let refused = inside(F, "  n: <number> = f");
    assert_eq!(codes(&refused).len(), 1, "{refused:#?}");
    assert!(refused[0].1.contains("(a: <text>, o?: <{ k?: text }>)"), "{}", refused[0].1);
}


/// One of several closures is called as TypeScript calls a union of function
/// types: a count every one of them takes.
#[test]
fn one_of_several_closures_takes_a_count_every_one_takes() {
    let choose = "function choose(flag: <boolean>) {\n  if (flag) {\n    return (a: <text>) => a\n  }\n  return (a: <text>, o?: <number>) => a\n}\n";
    let head = &*format!("{choose}function pick(flag: <boolean>, t: <text>) {{\n  g = choose(flag)\n");
    let call = |args: &str| found(&format!("{head}  x = g({args})\n  return x\n}}\n"));
    assert_eq!(call("t"), CLEAN);
    let two = call("t, 1");
    assert_eq!(message(&two, "MOV_CALL_ARITY"), "'g' may be any of several closures, taking 1 or 1 to 2 arguments, got 2");
}
