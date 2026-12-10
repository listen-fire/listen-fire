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
        ("a model's answer with no shape", "  w = ai(\"x\")"),
        ("a field read off a JSON value", "  w = j.a"),
        ("a field read off a JSON field bound to a name", "  d = only(co-[o:Orders]->.Data)\n  w = d.a"),
        ("the first of an untyped value", "  v = ai(\"x\")\n  w = first(v)"),
        ("a member of an untyped value", "  v = ai(\"x\")\n  w = v[0]"),
        ("an untyped value or a number", "  v = ai(\"x\")\n  w = v ?? 1"),
        ("an untyped value or text", "  v = ai(\"x\")\n  w = n > 1 ? v : t"),
        ("a member mapped from an untyped list", "  v = ai(\"x\")\n  m = map(v, (q) => q)\n  w = first(m)"),
        ("a dict's member that is untyped", "  d = { a: ai(\"x\") }\n  w = d.a"),
        ("a name bound to null", "  w = null"),
    ] {
        assert_eq!(type_of(body, "w"), None, "{what}: {body}");
    }
    for (what, body) in [
        ("a JSON parameter", "  w = j"),
        ("a member of a JSON value", "  w = j[0]"),
        ("the first of a JSON value", "  w = first(j)"),
        ("a JSON field read through a walk", "  w = co-[o:Orders]->.Data"),
    ] {
        assert!(type_of(body, "w").is_some_and(|ty| ty.starts_with("json")), "{what}: {body}");
    }
    // A program function whose answer is untyped answers untyped.
    let source = format!("{PRELUDE}function h() {{\n  return ai(\"y\")\n}}\nfunction go(n: <number>) {{\n  w = h()\n  return 1\n}}\n");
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

const UNTYPED: &str = "  w = ai(\"x\")\n";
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
        "  w = ai(\"x\")",
        "  w = j.a",
        "  v = ai(\"x\")\n  w = first(v)",
        "  v = ai(\"x\")\n  w = v ?? 1",
        "  v = ai(\"x\")\n  w = n > 1 ? v : t",
        "  d = { a: ai(\"x\") }\n  w = d.a",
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
        assert_eq!(found.len(), 1, "{body}: {found:#?}");
        assert!(found[0].message.starts_with("Number.toText takes a number, and the checker cannot tell what this is"), "{body}");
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
    let source = format!("{PRELUDE}function h(t: <text>) {{\n  return ai(t)\n}}\nfunction go(t: <text>) {{\n  s = Number.toText(h(t))\n  f = File.from(h(t), \"text\")\n  b = Boolean.toText(h(t))\n  return 1\n}}\n");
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
        "co-[o:Orders WHERE o.Close == Date.addDays(ai(\"x\"), 1)]->",
        "co-[o:Orders WHERE o.Note == Text.concat(\"a\", ai(\"x\"))]->",
        "co-[o:Orders WHERE o.Note == Number.toText(ai(\"x\"))]->",
    ] {
        for (place, source) in places(walk) {
            // A listen's WHERE reads only its hops: `ai` is refused there too.
            let found: Vec<Diagnostic> = errors(&source).into_iter().filter(|d| d.code != "MOV_LISTEN_IMPURE_WHERE").collect();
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
        ("an untyped value beside an unrelated fault", slot("  x = Number.toText(ai(\"x\"))\n  y = typo"), vec!["MOV_BUILTIN_ARG_TYPE", "MOV_NAME_UNRESOLVED"]),
        ("a function's untyped answer, declared later", program("function go(n: <number>) {\n  x = Number.toText(later(n))\n  return 1\n}\nfunction later(n: <number>) {\n  return ai(\"x\")\n}\n"), vec!["MOV_BUILTIN_ARG_TYPE"]),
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
    // hands on is untyped, and the remedy for it is true.
    let catalog = CATALOG.replace(r#""plugins":{}"#, r#""plugins":{"enrich":{"args":["text"],"priced":false,"requiredArgs":["text"],"argTypes":{"text":"text"},"effects":{}}}"#);
    let source = format!("import {{ enrich }} from plugins\n{PRELUDE}function go(t: <text>) {{\n  w = enrich(t)\n  s = Number.toText(w)\n  return 1\n}}\n");
    let found = check_source(&source, &CatalogSnapshot::load(&catalog).unwrap(), options()).unwrap();
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_PLUGIN_OUTPUT_UNDECLARED", "MOV_BUILTIN_ARG_TYPE"]);
}
