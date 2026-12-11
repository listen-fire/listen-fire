//! 0.17: the functions this release narrowed to one type refuse a value the
//! checker cannot type (DESIGN-stdlib-pass3.md, "What the checker does"):
//! `Number.toText`, `Boolean.toText`, `DateTime.toDate`, `DateTime.format`,
//! every argument of `Text.concat`, `File.from`'s text, `fail`'s message,
//! `Date.addDays`, `Date.daysBetween`, `Date.format`, `DateTime.at`'s date and
//! `DateTime.toIso`. One diagnostic at the argument, no fix, and a message
//! whose printed call reads the value first and checks clean. The three
//! parse functions take such a value: they are where it is read into a type.

#[path = "support/places.rs"]
mod places;
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::stmt::parse_program;
use places::*;

/// The type the check gave `name`, bound on the last line of `body`, as a
/// program writes it; `None` where the checker cannot type it.
fn type_of(body: &str, name: &str) -> Option<String> {
    let source = slot(body);
    let program = parse_program(&source, false).unwrap();
    let analysis = movement_checker::query::analyze(&program, &CatalogSnapshot::load(CATALOG).unwrap(), options());
    let last = body.lines().count() + 2;
    let id = analysis.resolve(Loc { line: last, col: 3 }, name).unwrap_or_else(|| panic!("{name} is not bound in {body}"));
    analysis.type_text(id)
}

fn codes(source: &str) -> Vec<String> {
    told(source).into_iter().map(|d| d.code).collect()
}

/// What the checker types as nothing (untyped), and what it types as JSON,
/// which keeps its own rule (MOV_JSON_OPAQUE). An untyped value is one whose
/// type is unknown, never one known to be anything at all: anything read
/// from it, or chosen between it and another value, is untyped too.
#[test]
fn which_values_the_checker_cannot_type() {
    for (what, body) in [
        ("a field read off a JSON value", "  w = j.a"),
        ("a field read off a JSON field bound to a name", "  d = only(co-[o:Orders]->.Data)\n  w = d.a"),
        ("the first of an untyped value", "  v = j.a\n  w = first(v)"),
        ("a member of an untyped value", "  v = j.a\n  w = v[0]"),
        ("an untyped value or a number", "  v = j.a\n  w = v ?? 1"),
        ("an untyped value or text", "  v = j.a\n  w = n > 1 ? v : t"),
        ("a member mapped from an untyped list", "  v = j.a\n  m = map(v, (q) => q)\n  w = first(m)"),
        ("a dict's member that is untyped", "  d = { a: j.a }\n  w = d.a"),
    ] {
        assert_eq!(type_of(body, "w"), None, "{what}: {body}");
    }
    // A name bound to null is typed as `null` is: always absent (0.17).
    assert_eq!(type_of("  w = null", "w").as_deref(), Some("null"));
    // The removed `ai(…)` has no type: it is refused by its own rule
    // (tests/ai_removed.rs).
    assert_eq!(type_of("  w = ai(\"x\")", "w"), None);
    for (what, body) in [
        ("a JSON parameter", "  w = j"),
        ("a member of a JSON value", "  w = j[0]"),
        ("the first of a JSON value", "  w = first(j)"),
        ("a JSON field read through a walk", "  w = co-[o:Orders]->.Data"),
    ] {
        assert!(type_of(body, "w").is_some_and(|ty| ty.starts_with("json")), "{what}: {body}");
    }
    // A program function whose answer is untyped answers untyped.
    let source = format!("{PRELUDE}function h(j: <json>) {{\n  return j.a\n}}\nfunction go(n: <number>, j: <json>) {{\n  w = h(j)\n  return 1\n}}\n");
    let program = parse_program(&source, false).unwrap();
    let analysis = movement_checker::query::analyze(&program, &CatalogSnapshot::load(CATALOG).unwrap(), options());
    let id = analysis.resolve(Loc { line: 7, col: 3 }, "w").unwrap();
    assert_eq!(analysis.type_text(id), None);
    // Two sources of an untyped value are refused where they are written,
    // before any function is handed one: a function's parameter with no
    // type, and a plugin that declares no answer.
    let untyped_param = format!("{PRELUDE}function go(u) {{\n  s = Text.lower(u)\n  return 1\n}}\n");
    // (The parameter is not bound at all, so its use is unresolved too.)
    assert_eq!(codes(&untyped_param), ["MOV_PARAM_NEEDS_TYPE", "MOV_NAME_UNRESOLVED"]);
    let catalog = CATALOG.replace(r#""plugins":{}"#, r#""plugins":{"enrich":{"args":["text"],"priced":false,"requiredArgs":["text"],"argTypes":{"text":"text"},"effects":{}}}"#);
    let source = format!("import {{ enrich }} from plugins\n{PRELUDE}function go(t: <text>) {{\n  w = enrich(t)\n  return 1\n}}\n");
    let found = check_source(&source, &CatalogSnapshot::load(&catalog).unwrap(), options()).unwrap();
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_PLUGIN_OUTPUT_UNDECLARED"]);
}

fn errors(source: &str) -> Vec<Diagnostic> {
    told(source).into_iter().filter(|d| d.severity.is_none()).collect()
}

const UNTYPED: &str = "  w = j.a\n";
const ABSENT: &str = "which writes an absent value as empty text";

/// Each function of the scope given a value the checker cannot type: one
/// diagnostic, the code a wrong typed argument of it draws, its message
/// exact, no fix, and the call it prints substituted and clean.
#[test]
fn each_narrowed_function_refuses_a_value_the_checker_cannot_type() {
    for (call, message) in [
        ("Number.toText(w)", "Number.toText takes a number, and the checker cannot tell what this is: read it first — `Number.toText(Number.parse(w))`".to_string()),
        ("DateTime.toDate(w)", "DateTime.toDate takes a date and time, and the checker cannot tell what this is: read it first — `DateTime.toDate(DateTime.parse(w))`".to_string()),
        ("DateTime.format(w, \"YYYY\")", "DateTime.format takes a date and time, and the checker cannot tell what this is: read it first — `DateTime.format(DateTime.parse(w), \"YYYY\")`".to_string()),
        ("Text.concat(\"Total: \", w)", format!("Text.concat takes text in every argument, and the checker cannot tell what argument 2 is: write it as text first — `Text.concat(\"Total: \", \"${{w}}\")`, {ABSENT}")),
        ("File.from(w, \"text\")", format!("File.from takes text, and the checker cannot tell what this is: write it as text first — `File.from(\"${{w}}\", \"text\")`, {ABSENT}")),
        ("Number.smallest(xs) ?? fail(w)", format!("fail takes text, and the checker cannot tell what this is: write it as text first — `fail(\"${{w}}\")`, {ABSENT}")),
        ("Date.addDays(w, 1)", "Date.addDays takes a date, and the checker cannot tell what this is: read it first — `Date.addDays(Date.parse(w), 1)`".to_string()),
        ("Date.daysBetween(w, @current_date)", "Date.daysBetween takes a date in every argument, and the checker cannot tell what argument 1 is: read it first — `Date.daysBetween(Date.parse(w), @current_date)`".to_string()),
        ("Date.daysBetween(@current_date, w)", "Date.daysBetween takes a date in every argument, and the checker cannot tell what argument 2 is: read it first — `Date.daysBetween(@current_date, Date.parse(w))`".to_string()),
        ("Date.format(w, \"D\")", "Date.format takes a date, and the checker cannot tell what this is: read it first — `Date.format(Date.parse(w), \"D\")`".to_string()),
        ("DateTime.at(w, \"07:00\", \"UTC\")", "DateTime.at takes a date, and the checker cannot tell what this is: read it first — `DateTime.at(Date.parse(w), \"07:00\", \"UTC\")`".to_string()),
        ("DateTime.toIso(w)", "DateTime.toIso takes a date and time, and the checker cannot tell what this is: read it first — `DateTime.toIso(DateTime.parse(w))`".to_string()),
    ] {
        let found = errors(&slot(&format!("{UNTYPED}  s = {call}")));
        assert_eq!(found.iter().map(|d| (d.code.as_str(), d.message.as_str())).collect::<Vec<_>>(), [("MOV_BUILTIN_ARG_TYPE", message.as_str())], "{call}");
        assert!(found[0].fix.is_none(), "{call}");
        assert_eq!(printed_calls_check_clean(&message, UNTYPED, "w"), 1, "{call}");
    }
    // No function reads a value as a boolean: the text is written in place
    // of the call, and that text, substituted for the call, checks clean.
    let found = errors(&slot(&format!("{UNTYPED}  s = Boolean.toText(w)")));
    let message = format!("Boolean.toText takes a boolean, and the checker cannot tell what this is: no function reads a value as a boolean, so write its text with interpolation in place of the call — `\"${{w}}\"`, {ABSENT}");
    assert_eq!(found.iter().map(|d| (d.code.as_str(), d.message.as_str())).collect::<Vec<_>>(), [("MOV_BUILTIN_ARG_TYPE", message.as_str())]);
    assert!(found[0].fix.is_none());
    let printed = message.split('`').nth(1).unwrap();
    assert_eq!(errors(&slot(&format!("{UNTYPED}  s = {printed}"))), vec![], "{printed}");
    // The fail statement too.
    let found = errors(&slot(&format!("{UNTYPED}  if (n > 1) {{\n    fail(w)\n  }}")));
    assert_eq!(found.iter().map(|d| d.message.as_str()).collect::<Vec<_>>(), [format!("fail takes text, and the checker cannot tell what this is: write it as text first — `fail(\"${{w}}\")`, {ABSENT}").as_str()]);
    assert!(found[0].fix.is_none());
    assert_eq!(errors(&slot(&format!("{UNTYPED}  if (n > 1) {{\n    fail(\"${{w}}\")\n  }}"))), vec![]);
    // `Text.join`'s list is the member rule's, as before: refused, once, no fix.
    let found = errors(&slot(&format!("{UNTYPED}  s = Text.join(w, \", \")")));
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].message, "Text.join takes a list of text, and the checker does not know what this list's members are: convert them first; this writes text, numbers, booleans and dates as their text, and an absent member as empty text; it is not for records or lists — `Text.join(map(w, (x) => \"${x}\"), \", \")`");
    assert!(found[0].fix.is_none());
    assert_eq!(printed_calls_check_clean(&found[0].message, UNTYPED, "w"), 1);
}

/// Every untyped shape of the facts above is refused alike; a JSON value
/// keeps its one diagnostic, the opaque value rule's.
#[test]
fn every_untyped_shape_is_refused_and_json_keeps_its_rule() {
    for body in [
        "  w = j.a",
        "  w = j.a",
        "  v = j.a\n  w = first(v)",
        "  v = j.a\n  w = v ?? 1",
        "  v = j.a\n  w = n > 1 ? v : t",
        "  d = { a: j.a }\n  w = d.a",
    ] {
        let found = errors(&slot(&format!("{body}\n  s = Date.addDays(w, 1)")));
        assert_eq!(found.iter().map(|d| d.message.as_str()).collect::<Vec<_>>(), ["Date.addDays takes a date, and the checker cannot tell what this is: read it first — `Date.addDays(Date.parse(w), 1)`"], "{body}");
    }
    for body in ["  w = j", "  w = j[0]", "  w = first(j)"] {
        for call in ["Number.toText(w)", "Boolean.toText(w)", "Text.concat(\"a\", w)", "File.from(w, \"text\")", "Date.addDays(w, 1)", "DateTime.toIso(w)"] {
            assert_eq!(codes(&slot(&format!("{body}\n  s = {call}"))), ["MOV_JSON_OPAQUE"], "{body} {call}");
        }
    }
    // The literal `null`, and a name bound to it, are never present: absent in,
    // absent out, as before.
    assert_eq!(errors(&slot("  s = Number.toText(null)")), vec![]);
    assert_eq!(errors(&slot("  s = Text.concat(\"a\", null)")), vec![]);
}

/// What is not refused: the parse functions, a function outside the scope,
/// interpolation (Text.concat lowers to its tree, and only the written call
/// is refused), a value of a known type that may be absent, and a closure's
/// parameter the checker typed from its list's members.
#[test]
fn what_takes_a_value_the_checker_cannot_type() {
    for call in [
        "Number.parse(w)",
        "Date.parse(w)",
        "DateTime.parse(w)",
        "Text.lower(w)",
        "Text.slug(w)",
        "\"Total: ${w}\"",
        "\"${w}\"",
        "Text.concat(\"a\", \"${w}\")",
        "Number.sum(map(w, (x) => coalesce(Number.parse(x), 0)))",
        "Text.join(map(w, (x) => \"${x}\"), \", \")",
        "Date.addDays(Date.parse(w), 1) ?? @current_date",
        // The argument that is not the narrowed parameter.
        "Date.addDays(@current_date, w)",
        "DateTime.format(DateTime.parse(w), \"YYYY\") ?? \"\"",
        "Date.format(@current_date, \"D\")",
    ] {
        assert_eq!(errors(&slot(&format!("{UNTYPED}  s = {call}"))), vec![], "{call}");
    }
    for body in [
        "  s = Number.toText(Number.smallest(xs)) ?? \"\"",
        "  s = Number.toText(first(xs)) ?? \"\"",
        "  s = map(xs, (x) => Number.toText(x))",
        "  s = Text.join(map(xs, (x) => Number.toText(x)), \", \")",
        "  s = map(ys, (y) => Text.concat(y, \"!\"))",
        "  s = Date.addDays(Date.parse(t), 1)",
    ] {
        assert_eq!(errors(&slot(body)), vec![], "{body}");
    }
}

/// One diagnostic an argument, wherever the call is written; each argument
/// refused on its own, and the call each prints reads every one of them.
#[test]
fn one_diagnostic_an_argument_wherever_a_call_is_written() {
    for body in [
        "  s = Text.lower(Number.toText(w))",
        "  s = map(xs, (x) => Number.toText(w))",
        "  s = n > 1 ? Number.toText(w) : \"\"",
        "  s = Number.toText(w) ?? \"\"",
        "  s = [Number.toText(w), \"a\"]",
        "  s = Number.toText(\n    w\n  )",
        "  if (Number.toText(w) == \"1\") {\n    x = 1\n  }",
    ] {
        let found = errors(&slot(&format!("{UNTYPED}{body}")));
        assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_BUILTIN_ARG_TYPE"], "{body}");
        let call = if body.contains("\n    w\n") { "Number.toText(\n    Number.parse(w)\n  )" } else { "Number.toText(Number.parse(w))" };
        assert_eq!(found[0].message, format!("Number.toText takes a number, and the checker cannot tell what this is: read it first — `{call}`"), "{body}");
        assert!(found[0].fix.is_none());
    }
    // A closure's parameter over an untyped list is untyped itself.
    let found = errors(&slot(&format!("{UNTYPED}  s = map(w, (x) => Number.toText(x))")));
    assert_eq!(found.iter().map(|d| d.message.as_str()).collect::<Vec<_>>(), ["Number.toText takes a number, and the checker cannot tell what this is: read it first — `Number.toText(Number.parse(x))`"]);
    // Two untyped arguments: two diagnostics, each printing the call with
    // both read, which checks clean.
    for (call, read) in [
        ("Text.concat(w, w)", "`Text.concat(\"${w}\", \"${w}\")`"),
        ("Date.daysBetween(w, w)", "`Date.daysBetween(Date.parse(w), Date.parse(w))`"),
    ] {
        let found = errors(&slot(&format!("{UNTYPED}  s = {call}")));
        assert_eq!(found.len(), 2, "{call}: {found:#?}");
        for d in &found {
            assert!(d.message.contains(read) && d.fix.is_none(), "{call}: {}", d.message);
            assert_eq!(printed_calls_check_clean(&d.message, UNTYPED, "w"), 1);
        }
    }
    // A call the check hoists out of the slot is printed as no call.
    let source = format!("{PRELUDE}function h(j: <json>) {{\n  return j.a\n}}\nfunction go(j: <json>) {{\n  s = Number.toText(h(j))\n  f = File.from(h(j), \"text\")\n  b = Boolean.toText(h(j))\n  return 1\n}}\n");
    let found: Vec<String> = errors(&source).into_iter().map(|d| d.message).collect();
    assert_eq!(
        found,
        [
            "Number.toText takes a number, and the checker cannot tell what this is: read it first, with `Number.parse`".to_string(),
            format!("File.from takes text, and the checker cannot tell what this is: write it as text first, with interpolation (`\"${{…}}\"`), {ABSENT}"),
            format!("Boolean.toText takes a boolean, and the checker cannot tell what this is: no function reads a value as a boolean, so write its text with interpolation in place of the call (`\"${{…}}\"`), {ABSENT}"),
        ]
    );
}

/// Inside walk brackets, in every place a walk is written: one diagnostic.
#[test]
fn one_diagnostic_inside_walk_brackets_in_every_place() {
    for walk in [
        "co-[o:Orders WHERE o.Close == Date.addDays(h(o.Data), 1)]->",
        "co-[o:Orders WHERE o.Note == Text.concat(\"a\", h(o.Data))]->",
        "co-[o:Orders WHERE o.Note == Number.toText(h(o.Data))]->",
    ] {
        for (place, source) in places(walk) {
            // `h` answers a field read off a JSON value, which the checker
            // cannot type; its call in a WHERE says so itself (MOV_CALL_NESTED,
            // and in a listen's WHERE, which reads only its hops,
            // MOV_LISTEN_IMPURE_WHERE).
            let source = source.replacen(PRELUDE, &format!("{PRELUDE}function h(j: <json>) {{\n  return j.a\n}}\n"), 1);
            let found: Vec<Diagnostic> = errors(&source).into_iter().filter(|d| !["MOV_CALL_NESTED", "MOV_LISTEN_IMPURE_WHERE"].contains(&d.code.as_str())).collect();
            assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_BUILTIN_ARG_TYPE"], "{place}: {walk}");
            assert!(found[0].message.contains("the checker cannot tell what") && found[0].fix.is_none(), "{place}: {}", found[0].message);
        }
    }
}

/// The retired calls keep their own rules: `Date.from` and `DateTime.from`
/// of an untyped value their rewrite under `--all`, which then checks clean
/// (the parse function takes the value); `Text.from` its message, which
/// prints no call over the value now that each function named for a type
/// refuses it.
#[test]
fn the_retired_calls_keep_their_rules() {
    for (call, after) in [("Date.from(w)", "DateTime.toDate(DateTime.parse(w))"), ("DateTime.from(w)", "DateTime.parse(w)")] {
        let source = slot(&format!("{UNTYPED}  s = {call}"));
        let found = told(&source);
        assert_eq!(found.len(), 1, "{call}: {found:#?}");
        assert_eq!(found[0].code, "MOV_V5_SPELLING");
        assert!(!is_safe(&found[0]), "{call}");
        let fixed = applied(&source, &found[0]);
        assert_eq!(fixed, slot(&format!("{UNTYPED}  s = {after}")));
        assert_eq!(errors(&fixed), vec![], "{fixed}");
    }
    let found = told(&slot(&format!("{UNTYPED}  s = Text.from(w)")));
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(
        found[0].message,
        format!("the retired spelling `Text.from` is replaced by the value itself for text, `Number.toText` for a number, `Boolean.toText` for a boolean, `Date.format(…, \"YYYY-MM-DD\")` for a date or `DateTime.toIso` for a date and time, and the checker does not know what this value is: read it into its type first, or write `\"${{w}}\"`, {ABSENT}")
    );
    assert!(found[0].fix.is_none());
    assert_eq!(errors(&slot(&format!("{UNTYPED}  s = \"${{w}}\""))), vec![]);
}

fn error_codes(source: &str) -> Vec<String> {
    errors(source).into_iter().map(|d| d.code).collect()
}

/// A value with no type because its own source is already refused (a name
/// nothing binds, a field the record lacks) is said once, there. A function
/// whose answer the checker knows is typed wherever it is declared. A name
/// bound to `null` is the literal `null`: never present, never refused.
#[test]
fn a_value_with_no_type_for_another_reason_is_refused_once() {
    let program = |functions: &str| format!("{PRELUDE}{functions}");
    let mut wrong = Vec::new();
    for (what, source, expected) in [
        ("a mistyped name", slot("  x = Number.toText(typo)"), vec!["MOV_NAME_UNRESOLVED"]),
        ("a mistyped name over lines", slot("  x = Number.toText(\n    typo\n  )"), vec!["MOV_NAME_UNRESOLVED"]),
        ("a mistyped name in Text.concat", slot("  x = Text.concat(\"a\", typo)"), vec!["MOV_NAME_UNRESOLVED"]),
        ("a mistyped name in a date call", slot("  x = Date.addDays(typo, 1)"), vec!["MOV_NAME_UNRESOLVED"]),
        ("a mistyped name in fail", slot("  if (n > 1) {\n    fail(typo)\n  }"), vec!["MOV_NAME_UNRESOLVED"]),
        ("a mistyped name in a hop's WHERE", slot("  x = co-[o:Orders WHERE o.Note == Number.toText(Nope)]->"), vec!["MOV_NAME_UNRESOLVED"]),
        ("a key a dict lacks", slot("  r = first(rs) ?? { a: 1 }\n  x = Number.toText(r.nope)"), vec!["MOV_DICT_UNKNOWN_KEY"]),
        ("a field a record lacks", slot("  o = only(co-[o:Orders]->)\n  x = Number.toText(o?.Nope)"), vec!["MOV_UNKNOWN_PROPERTY"]),
        ("a field a walk lacks", slot("  x = Number.toText(co-[o:Orders]->.Nope)"), vec!["MOV_UNKNOWN_PROPERTY"]),
        ("a field a closure's record lacks", slot("  x = map(co-[o:Orders]->, (r) => Number.toText(r.Nope))"), vec!["MOV_UNKNOWN_PROPERTY"]),
        ("a field a hop's WHERE lacks", slot("  x = co-[o:Orders WHERE o.Note == Number.toText(o.Nope)]->"), vec!["MOV_UNKNOWN_PROPERTY"]),
        // A function declared further down answers what its body returns.
        (
            "a function declared later",
            program("function go(n: <number>) {\n  x = Number.toText(later(n))\n  return 1\n}\nfunction later(n: <number>) {\n  return n\n}\n"),
            vec![],
        ),
        (
            "a recursive call that declares its answer",
            program("function rec(n: <number>): <number> {\n  x = Number.toText(rec(n - 1))\n  return n\n}\n"),
            vec![],
        ),
        // Its answer is what the recursion rule refuses to work out, said once.
        (
            "a recursive call that declares nothing",
            program("function rec(n: <number>) {\n  x = Number.toText(rec(n - 1))\n  return n\n}\n"),
            vec!["MOV_RECURSIVE_RETURN_TYPE"],
        ),
        // Typed, and may be absent: the absence is the author's to fill, never untyped.
        ("a value that is a number or absent", slot("  m = Number.smallest(xs)\n  x = n > 1 ? m : null\n  s = Number.toText(x)"), vec![]),
        ("a number or absent, or absent", slot("  m = Number.smallest(xs)\n  x = m ?? null\n  s = Number.toText(x)"), vec![]),
        // A name bound to `null` is the literal's value, as the literal is.
        ("a name bound to null", slot("  v = null\n  s = Number.toText(v)"), vec![]),
        ("a name bound to null, in Text.concat", slot("  v = null\n  s = Text.concat(\"a\", v)"), vec![]),
        ("a name bound to null, in a date call", slot("  v = null\n  s = Date.addDays(v, 1)"), vec![]),
        ("the literal null", slot("  s = Number.toText(null)"), vec![]),
        // The value is untyped, and no other fault explains it: refused, once.
        ("an untyped value beside an unrelated fault", slot("  x = Number.toText(j.a)\n  y = typo"), vec!["MOV_BUILTIN_ARG_TYPE", "MOV_NAME_UNRESOLVED"]),
        ("a function's untyped answer, declared later", program("function go(n: <number>, j: <json>) {\n  x = Number.toText(later(j))\n  return 1\n}\nfunction later(j: <json>) {\n  return j.a\n}\n"), vec!["MOV_BUILTIN_ARG_TYPE"]),
        // An untyped parameter is read as a name nothing binds: its two
        // refusals stand, and the value's own is not a third.
        ("a parameter with no type", program("function go(u) {\n  s = Number.toText(u)\n  return 1\n}\n"), vec!["MOV_PARAM_NEEDS_TYPE", "MOV_NAME_UNRESOLVED"]),
    ] {
        let found = error_codes(&source);
        if found != expected {
            wrong.push(format!("{what}: {found:?}, not {expected:?}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    // A plugin that declares no answer is refused where it is called; what it
    // hands on is untyped, and the fault is said there once, not again where the value is used.
    let catalog = CATALOG.replace(r#""plugins":{}"#, r#""plugins":{"enrich":{"args":["text"],"priced":false,"requiredArgs":["text"],"argTypes":{"text":"text"},"effects":{}}}"#);
    let source = format!("import {{ enrich }} from plugins\n{PRELUDE}function go(t: <text>) {{\n  w = enrich(t)\n  s = Number.toText(w)\n  return 1\n}}\n");
    let found = check_source(&source, &CatalogSnapshot::load(&catalog).unwrap(), options()).unwrap();
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_PLUGIN_OUTPUT_UNDECLARED"]);
}

/// The text remedy writes `"${…}"` around a name or a field read, and prints
/// the call so: the call, substituted, checks clean. Where the argument is a
/// call, an index or lies over lines, a text literal would sit inside the
/// part of another: the message names the form and prints no call.
#[test]
fn the_text_remedy_never_nests_a_text_literal() {
    type Written = Box<dyn Fn(&str) -> String>;
    type Said = Box<dyn Fn(Option<&str>) -> String>;
    let functions: [(&str, Written, Said); 4] = [
        (
            "Text.concat",
            Box::new(|x| format!("  s = Text.concat(\"a\", {x})")),
            Box::new(|x| match x {
                Some(x) => format!("Text.concat takes text in every argument, and the checker cannot tell what argument 2 is: write it as text first — `Text.concat(\"a\", \"${{{x}}}\")`, {ABSENT}"),
                None => format!("Text.concat takes text in every argument, and the checker cannot tell what argument 2 is: write it as text first, with interpolation (`\"${{…}}\"`), {ABSENT}"),
            }),
        ),
        (
            "File.from",
            Box::new(|x| format!("  s = File.from({x}, \"text\")")),
            Box::new(|x| match x {
                Some(x) => format!("File.from takes text, and the checker cannot tell what this is: write it as text first — `File.from(\"${{{x}}}\", \"text\")`, {ABSENT}"),
                None => format!("File.from takes text, and the checker cannot tell what this is: write it as text first, with interpolation (`\"${{…}}\"`), {ABSENT}"),
            }),
        ),
        (
            "fail",
            Box::new(|x| format!("  if (n > 1) {{\n    fail({x})\n  }}")),
            Box::new(|x| match x {
                Some(x) => format!("fail takes text, and the checker cannot tell what this is: write it as text first — `fail(\"${{{x}}}\")`, {ABSENT}"),
                None => format!("fail takes text, and the checker cannot tell what this is: write it as text first, with interpolation (`\"${{…}}\"`), {ABSENT}"),
            }),
        ),
        (
            "Boolean.toText",
            Box::new(|x| format!("  s = Boolean.toText({x})")),
            Box::new(|x| match x {
                Some(x) => format!("Boolean.toText takes a boolean, and the checker cannot tell what this is: no function reads a value as a boolean, so write its text with interpolation in place of the call — `\"${{{x}}}\"`, {ABSENT}"),
                None => format!("Boolean.toText takes a boolean, and the checker cannot tell what this is: no function reads a value as a boolean, so write its text with interpolation in place of the call (`\"${{…}}\"`), {ABSENT}"),
            }),
        ),
    ];
    // (the argument as written, whether a call can be printed over it)
    let arguments = [("w", true), ("j.a", true), ("first(j.a)", false), ("j.a[\"k\"]", false), ("first(\n      j.a\n    )", false), ("j\n      .a", false)];
    for (name, written, said) in &functions {
        for (argument, plain) in &arguments {
            let found = errors(&slot(&format!("{UNTYPED}{}", written(argument))));
            let message = said(plain.then_some(*argument));
            assert_eq!(found.iter().map(|d| d.message.as_str()).collect::<Vec<_>>(), [message.as_str()], "{name} of {argument}");
            assert!(found[0].fix.is_none(), "{name} of {argument}");
            let printed = message.split('`').skip(1).step_by(2).filter(|c| c.contains('(') && !c.contains('…')).count();
            // The printed text, with the argument's own text where `…` stood, written in place of the call.
            if *plain && *name == "Boolean.toText" {
                let text = format!("\"${{{argument}}}\"");
                assert_eq!(errors(&slot(&format!("{UNTYPED}  s = {text}"))), vec![], "{text}");
            } else if *plain {
                assert_eq!(printed_calls_check_clean(&message, UNTYPED, "w"), 1, "{name} of {argument}");
            } else {
                assert_eq!(printed, 0, "{message}");
            }
        }
    }
}

/// A call with more than one wrong argument prints no whole call unless
/// every one of them is a value the checker cannot type (each such message
/// reads all of them): a call printed with one remedy would still be refused
/// for another. Each message names its own conversion, and its fix, where it
/// has one, stays its argument's alone.
#[test]
fn a_call_with_two_wrong_arguments_prints_a_call_only_where_it_reads_both() {
    const TEXT: &str = "write it as text first, with `Number.toText`";
    const READ: &str = "read it first, with `Date.parse`";
    let untyped_text = |n: usize| format!("Text.concat takes text in every argument, and the checker cannot tell what argument {n} is: write it as text first, with interpolation (`\"${{…}}\"`), {ABSENT}");
    let number = |n: usize| format!("Text.concat takes text in every argument, and argument {n} is a number: {TEXT}; the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it");
    let untyped_date = |n: usize| format!("Date.daysBetween takes a date in every argument, and the checker cannot tell what argument {n} is: {READ}");
    let text = |n: usize| format!("Date.daysBetween takes a date in every argument, and argument {n} is text: {READ}");
    // (the call, each message in order, and whether each has a fix)
    for (call, messages) in [
        ("Text.concat(n, n)", vec![(number(1), true), (number(2), true)]),
        ("Date.daysBetween(t, t)", vec![(text(1), true), (text(2), true)]),
        ("Text.concat(w, n)", vec![(untyped_text(1), false), (number(2), true)]),
        ("Text.concat(n, w)", vec![(untyped_text(2), false), (number(1), true)]),
        ("Date.daysBetween(w, t)", vec![(untyped_date(1), false), (text(2), true)]),
        ("Date.daysBetween(t, w)", vec![(untyped_date(2), false), (text(1), true)]),
    ] {
        let found = errors(&slot(&format!("{UNTYPED}  s = {call}")));
        assert_eq!(found.iter().map(|d| (d.message.clone(), d.fix.is_some())).collect::<Vec<_>>(), messages, "{call}");
    }
    // Every argument the checker cannot type: each message reads them all,
    // so the call it prints checks clean.
    for (call, read, each) in [
        ("Text.concat(w, w)", "`Text.concat(\"${w}\", \"${w}\")`", [1, 2]),
        ("Date.daysBetween(w, w)", "`Date.daysBetween(Date.parse(w), Date.parse(w))`", [1, 2]),
    ] {
        let found = errors(&slot(&format!("{UNTYPED}  s = {call}")));
        assert_eq!(found.len(), each.len(), "{call}");
        for d in &found {
            assert!(d.message.contains(read) && d.fix.is_none(), "{call}: {}", d.message);
            assert_eq!(printed_calls_check_clean(&d.message, UNTYPED, "w"), 1, "{call}");
        }
    }
}

/// Which parameters of the library refuse a value the checker cannot type:
/// these thirteen, each taking one type, and no other. A row added without
/// its refusal tested here fails this table.
#[test]
fn the_parameters_that_refuse_a_value_the_checker_cannot_type() {
    use movement_checker::types::stdlib::{FAIL, STANDARD_LIBRARY, Untyped};
    use movement_parser::surface::table::{MemberType, spell};
    let mut refusing = Vec::new();
    for function in STANDARD_LIBRARY.iter().chain([&FAIL]) {
        for (index, param) in function.params.iter().enumerate() {
            if param.untyped == Untyped::Refused {
                refusing.push((spell(function.name), index, param.name, param.ty.one()));
            }
        }
    }
    assert_eq!(
        refusing,
        [
            ("Text.concat".to_string(), 0, "parts", Some(MemberType::Text)),
            ("File.from".to_string(), 0, "content", Some(MemberType::Text)),
            ("Date.addDays".to_string(), 0, "date", Some(MemberType::Date)),
            ("Date.daysBetween".to_string(), 0, "from", Some(MemberType::Date)),
            ("Date.daysBetween".to_string(), 1, "to", Some(MemberType::Date)),
            ("Date.format".to_string(), 0, "value", Some(MemberType::Date)),
            ("DateTime.toIso".to_string(), 0, "value", Some(MemberType::Datetime)),
            ("DateTime.at".to_string(), 0, "date", Some(MemberType::Date)),
            ("Number.toText".to_string(), 0, "number", Some(MemberType::Number)),
            ("Boolean.toText".to_string(), 0, "boolean", Some(MemberType::Boolean)),
            ("DateTime.toDate".to_string(), 0, "datetime", Some(MemberType::Datetime)),
            ("DateTime.format".to_string(), 0, "datetime", Some(MemberType::Datetime)),
            ("fail".to_string(), 0, "message", Some(MemberType::Text)),
        ]
    );
}

/// The pattern, zone, count and separator arguments of the scoped functions
/// are not what they refuse. A count takes a value the checker cannot type;
/// a pattern, a time, a zone and a separator must be written in place, which
/// is their own rule's one diagnostic, never this one.
#[test]
fn the_other_arguments_of_the_scoped_functions_are_not_refused_as_untyped() {
    for (call, expected) in [
        ("Date.addDays(@current_date, w)", vec![]),
        ("Date.format(@current_date, w)", vec!["MOV_STDLIB_ARG_NOT_LITERAL"]),
        ("DateTime.format(DateTime.parse(t), w)", vec!["MOV_STDLIB_ARG_NOT_LITERAL"]),
        ("DateTime.at(@current_date, w, \"UTC\")", vec!["MOV_STDLIB_ARG_NOT_LITERAL"]),
        ("DateTime.at(@current_date, \"07:00\", w)", vec!["MOV_STDLIB_ARG_NOT_LITERAL"]),
        ("DateTime.at(@current_date, w, w)", vec!["MOV_STDLIB_ARG_NOT_LITERAL", "MOV_STDLIB_ARG_NOT_LITERAL"]),
        ("Text.join(ys, w)", vec!["MOV_BUILTIN_ARGS"]),
    ] {
        assert_eq!(error_codes(&slot(&format!("{UNTYPED}  s = {call}"))), expected, "{call}");
    }
}

/// A value whose check drew an error but which still has a type is judged as
/// that type wherever its name is used: only a value left with no type is
/// said once, where it is written.
#[test]
fn a_value_that_drew_an_error_and_has_a_type_is_judged_by_it() {
    let found = errors(&slot("  x = Text.upper(5)\n  k: <number> = x"));
    assert_eq!(found.len(), 2, "{found:#?}");
    assert_eq!(found[1].message, "'k' is declared number, but this is text");
    let found = errors(&slot("  x = Text.upper(5)\n  y = x\n  s = Number.toText(y)"));
    assert_eq!(found.len(), 2, "{found:#?}");
    assert_eq!(found[0].code, found[1].code, "{found:#?}");
    assert!(found[1].message.contains("text"), "{found:#?}");
}
