//! 0.17: the date functions take a date (`Date.addDays`, `Date.daysBetween`,
//! `Date.format`, `DateTime.at`) and `DateTime.toIso` takes a date and time.
//! Text, and the other of a date and a date and time, is refused once at the
//! argument with the call that reads it first; the answers of each rewrite
//! are held to the old call's in movement-engine's embed::date_params. Here:
//! each row, in every place a call is written, over every type an argument
//! may be, with each fix made and checked again and each printed call
//! substituted and checked.

#[path = "support/places.rs"]
mod places;
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::stmt::parse_program;
use movement_parser::ast::Loc;
use places::*;

fn once(what: &str, source: &str) -> Diagnostic {
    let found = told(source);
    assert_eq!(found.len(), 1, "{what}: {source}\n{found:#?}");
    found.into_iter().next().unwrap()
}

fn errors(source: &str) -> Vec<Diagnostic> {
    told(source).into_iter().filter(|d| d.severity.is_none()).collect()
}

/// The type the check gave `name`, bound in `body`, as a program writes it.
fn type_of(body: &str, name: &str) -> String {
    let source = slot(body);
    let program = parse_program(&source, false).unwrap();
    let analysis = movement_checker::query::analyze(&program, &CatalogSnapshot::load(CATALOG).unwrap(), options());
    let last = body.lines().count() + 2;
    let id = analysis.resolve(Loc { line: last, col: 3 }, name).unwrap_or_else(|| panic!("{name} is not bound"));
    analysis.type_text(id).unwrap_or_else(|| panic!("{name} is untyped"))
}

/// Every fix of `found` made together, as one pass of `listen-fire upgrade`
/// makes the edits that do not overlap.
fn applied_all(source: &str, found: &[Diagnostic]) -> String {
    let units: Vec<u16> = source.encode_utf16().collect();
    let mut starts = vec![0usize];
    starts.extend(units.iter().enumerate().filter(|(_, u)| **u == u16::from(b'\n')).map(|(i, _)| i + 1));
    let offset = |at: &serde_json::Value| starts[at["line"].as_u64().unwrap() as usize - 1] + at["col"].as_u64().unwrap() as usize - 1;
    let mut edits: Vec<(usize, usize, String)> = found
        .iter()
        .flat_map(|d| d.fix.as_ref().unwrap_or_else(|| panic!("no fix: {d:?}"))["edits"].as_array().unwrap().iter().map(|e| (offset(&e["span"]["start"]), offset(&e["span"]["end"]), e["text"].as_str().unwrap().to_string())).collect::<Vec<_>>())
        .collect();
    edits.sort_by_key(|(from, _, _)| std::cmp::Reverse(*from));
    for pair in edits.windows(2) {
        assert!(pair[1].1 <= pair[0].0, "overlapping edits: {pair:?}");
    }
    let mut result = units;
    for (from, to, text) in edits {
        result.splice(from..to, text.encode_utf16());
    }
    String::from_utf16(&result).unwrap()
}

const AT: &str = "the old call read the date written at its start, where `DateTime.toDate` takes the date in UTC, so `listen-fire upgrade --all` applies it";
const UNREAD: &str = "the old call failed the run for text that reads as no date, where `Date.parse` makes the answer absent, so `listen-fire upgrade --all` applies it";

/// Each row, one diagnostic, its message exact, its fix exact, applied
/// unasked or not as the row says, the program it leaves clean, and each
/// call the message prints substituted and clean.
fn rows(rows: &[(&str, &str, bool, String)]) {
    for (before, after, safe, message) in rows {
        let source = slot(before);
        let d = once(before, &source);
        assert_eq!((d.code.as_str(), d.message.as_str()), ("MOV_BUILTIN_ARG_TYPE", message.as_str()), "{before}");
        assert_eq!(is_safe(&d), *safe, "{before}: {}", d.message);
        let fixed = applied(&source, &d);
        assert_eq!(fixed, slot(after), "{before}");
        assert_eq!(errors(&fixed), vec![], "{fixed}");
        let bound = before.rsplit_once('\n').map_or("", |(lines, _)| lines);
        printed_calls_check_clean(message, &format!("{bound}\n"), "t");
    }
}

#[test]
fn the_date_functions_take_a_date() {
    for body in [
        "  a = Date.addDays(@current_date, 7)",
        "  a = Date.addDays(Date.parse(t), 7)",
        "  a = Date.addDays(DateTime.toDate(@current_timestamp), 7)",
        "  a = Date.daysBetween(@current_date, Date.addDays(@current_date, 3))",
        "  a = Date.format(@current_date, \"MMMM D, YYYY\")",
        "  a = DateTime.format(@current_timestamp, \"MMMM D, YYYY\")",
        "  a = DateTime.at(@current_date, \"07:00\", \"Europe/Berlin\")",
        "  a = DateTime.toIso(@current_timestamp)",
        "  a = DateTime.toIso(DateTime.at(@current_date, \"00:00\", \"UTC\"))",
        // A value that may be absent is taken, as before: the answer may be absent.
        "  m = Date.parse(t)\n  a = Date.addDays(m, 7) ?? @current_date",
        "  m = DateTime.parse(t)\n  a = DateTime.toIso(m) ?? \"none\"",
        "  a = Date.addDays(null, 7)",
    ] {
        assert_eq!(told(&slot(body)), vec![], "{body}");
    }
}

#[test]
fn each_row_of_the_design_s_table() {
    rows(&[
        // Text is read first: `Date.parse` where the old call read the date written at its start.
        ("  a = Date.addDays(t, 7)", "  a = Date.addDays(Date.parse(t), 7)", true, "Date.addDays takes a date, and this is text: read it first — `Date.addDays(Date.parse(t), 7)`".into()),
        ("  a = Date.daysBetween(@current_date, t)", "  a = Date.daysBetween(@current_date, Date.parse(t))", true, "Date.daysBetween takes a date in every argument, and argument 2 is text: read it first — `Date.daysBetween(@current_date, Date.parse(t))`".into()),
        // An option and text that may be absent are text.
        ("  o = only(co-[o:Orders]->)\n  a = Date.addDays(o?.Status, 7)", "  o = only(co-[o:Orders]->)\n  a = Date.addDays(Date.parse(o?.Status), 7)", true, "Date.addDays takes a date, and this is text: read it first — `Date.addDays(Date.parse(o?.Status), 7)`".into()),
        ("  a = Date.addDays(Text.regexExtract(t, \"x\"), 7)", "  a = Date.addDays(Date.parse(Text.regexExtract(t, \"x\")), 7)", true, "Date.addDays takes a date, and this is text: read it first — `Date.addDays(Date.parse(Text.regexExtract(t, \"x\")), 7)`".into()),
        // A date and time: its UTC date, which is not the date written at its start.
        ("  a = Date.addDays(@current_timestamp, 7)", "  a = Date.addDays(DateTime.toDate(@current_timestamp), 7)", false, format!("Date.addDays takes a date, and this is a date and time: write it as a date first — `Date.addDays(DateTime.toDate(@current_timestamp), 7)`; {AT}")),
        ("  a = Date.daysBetween(@current_timestamp, @current_date)", "  a = Date.daysBetween(DateTime.toDate(@current_timestamp), @current_date)", false, format!("Date.daysBetween takes a date in every argument, and argument 1 is a date and time: write it as a date first — `Date.daysBetween(DateTime.toDate(@current_timestamp), @current_date)`; {AT}")),
        ("  a = DateTime.at(@current_timestamp, \"07:00\", \"Europe/Berlin\")", "  a = DateTime.at(DateTime.toDate(@current_timestamp), \"07:00\", \"Europe/Berlin\")", false, format!("DateTime.at takes a date, and this is a date and time: write it as a date first — `DateTime.at(DateTime.toDate(@current_timestamp), \"07:00\", \"Europe/Berlin\")`; {AT}")),
        // Text that reads as no date failed the run: now absent.
        ("  a = DateTime.at(t, \"07:00\", \"Europe/Berlin\")", "  a = DateTime.at(Date.parse(t), \"07:00\", \"Europe/Berlin\")", false, format!("DateTime.at takes a date, and this is text: read it first — `DateTime.at(Date.parse(t), \"07:00\", \"Europe/Berlin\")`; {UNREAD}")),
        // `Date.format` of a date and time is `DateTime.format`: the callee alone.
        ("  a = Date.format(@current_timestamp, \"MMMM D, YYYY\")", "  a = DateTime.format(@current_timestamp, \"MMMM D, YYYY\")", true, "Date.format takes a date, and this is a date and time: write `DateTime.format(@current_timestamp, \"MMMM D, YYYY\")`".into()),
        ("  a = Date.format(t, \"MMMM D, YYYY\")", "  a = DateTime.format(DateTime.parse(t), \"MMMM D, YYYY\")", true, "Date.format takes a date, and this is text: read it first — `DateTime.format(DateTime.parse(t), \"MMMM D, YYYY\")`".into()),
        // `DateTime.toIso`'s parameter.
        ("  a = DateTime.toIso(@current_date)", "  a = DateTime.toIso(DateTime.at(@current_date, \"00:00\", \"UTC\"))", false, format!("DateTime.toIso takes a date and time, and this is a date: write it as a date and time first — `DateTime.toIso(DateTime.at(@current_date, \"00:00\", \"UTC\"))`; the old call answered absent for a date field that holds no readable date (an empty text, say), where `DateTime.at` fails the run, so `listen-fire upgrade --all` applies it")),
        ("  a = DateTime.toIso(t)", "  a = DateTime.toIso(DateTime.parse(t))", true, "DateTime.toIso takes a date and time, and this is text: read it first — `DateTime.toIso(DateTime.parse(t))`".into()),
    ]);
}

/// A result's type is the type the old call gave, where the rewrite is
/// unasked; where it is not, what changes is said.
#[test]
fn a_rewrite_has_the_type_the_old_call_had() {
    for (body, name, type_) in [
        ("  a = Date.addDays(Date.parse(t), 7)", "a", "date | null"),
        ("  o = only(co-[o:Orders]->)\n  a = Date.addDays(Date.parse(o?.Note), 7)", "a", "date | null"),
        ("  a = Date.addDays(DateTime.toDate(@current_timestamp), 7)", "a", "date"),
        ("  a = Date.addDays(@current_date, 7)", "a", "date"),
        ("  a = Date.daysBetween(Date.parse(t), @current_date)", "a", "number | null"),
        ("  a = Date.daysBetween(DateTime.toDate(@current_timestamp), @current_date)", "a", "number"),
        ("  a = DateTime.format(DateTime.parse(t), \"D\")", "a", "text | null"),
        ("  a = DateTime.format(@current_timestamp, \"D\")", "a", "text"),
        ("  a = Date.format(@current_date, \"D\")", "a", "text"),
        ("  a = DateTime.toIso(DateTime.parse(t))", "a", "text | null"),
        ("  a = DateTime.toIso(@current_timestamp)", "a", "text"),
        ("  a = DateTime.toIso(DateTime.at(@current_date, \"00:00\", \"UTC\"))", "a", "text"),
        ("  a = DateTime.at(@current_date, \"07:00\", \"UTC\")", "a", "datetime"),
        // The one rewrite whose answer may be absent where the old call's was not: asked.
        ("  a = DateTime.at(Date.parse(t), \"07:00\", \"UTC\")", "a", "datetime | null"),
        ("  m = Date.parse(t)\n  a = DateTime.at(m, \"07:00\", \"UTC\")", "a", "datetime | null"),
    ] {
        assert_eq!(type_of(body, name), type_, "{body}");
        assert_eq!(errors(&slot(body)), vec![], "{body}");
    }
}

/// A rewrite that makes the answer newly absent can make a clean program
/// fail its check: `DateTime.at` of text failed the run for text that read
/// as no date, and its rewrite answers absent for it, so an ordering on the
/// answer is refused until the answer is tested or given a fallback. That
/// is why the rewrite is asked for (`--all`).
#[test]
fn a_wall_clock_read_from_text_may_be_absent() {
    let found = errors(&slot("  a = DateTime.at(Date.parse(t), \"07:00\", \"UTC\")\n  b = a < @current_timestamp"));
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_ABSENT_REQUIRED"]);
    assert_eq!(errors(&slot("  a = DateTime.at(Date.parse(t), \"07:00\", \"UTC\") ?? @current_timestamp\n  b = a < @current_timestamp")), vec![]);
}

/// The rewrite of a clean program's fallback goes on checking clean.
#[test]
fn a_rewritten_call_goes_on_into_a_fallback_and_into_arithmetic() {
    for body in [
        "  a = Date.addDays(Date.parse(t), 7) ?? @current_date",
        "  a = Date.daysBetween(Date.parse(t), @current_date) ?? 0\n  b = a + 1",
        "  a = DateTime.format(DateTime.parse(t), \"D\") ?? \"none\"",
        "  a = DateTime.toIso(DateTime.parse(t)) ?? \"none\"",
        "  a = Date.addDays(Date.parse(t), 7) == Date.parse(\"2026-03-19\")",
    ] {
        assert_eq!(errors(&slot(body)), vec![], "{body}");
    }
}

/// Another type is the ordinary refusal of a parameter, with no fix; a JSON
/// value is the opaque value rule's alone, once; a value the checker cannot
/// type is refused once an argument, with no fix, and its message reads it
/// with the parse function first (tests/untyped_refused.rs).
#[test]
fn every_type_an_argument_may_be() {
    for (arg, said) in [
        ("n", "number"),
        ("true", "boolean"),
        ("xs", "number[]"),
        ("ys", "text[]"),
        ("(n > 1 ? n : t)", "number | text"),
    ] {
        for (call, takes, signature) in [
            (format!("Date.addDays({arg}, 1)"), "a date", "Date.addDays(date, days)"),
            (format!("Date.format({arg}, \"YYYY\")"), "a date", "Date.format(value, pattern)"),
            (format!("DateTime.at({arg}, \"07:00\", \"UTC\")"), "a date", "DateTime.at(date, time, zone)"),
            (format!("DateTime.toIso({arg})"), "a date and time", "DateTime.toIso(value)"),
        ] {
            let param = signature.split_once('(').unwrap().1.split([',', ')']).next().unwrap();
            let name = signature.split('(').next().unwrap();
            let d = errors(&slot(&format!("  s = {call}")));
            let want = format!("{name}'s '{param}' takes {takes}, and this is {said} — {signature}");
            let found: Vec<(&str, &str)> = d.iter().map(|d| (d.code.as_str(), d.message.as_str())).collect();
            assert_eq!(found, [("MOV_BUILTIN_ARG_TYPE", want.as_str())], "{call}");
            assert!(d[0].fix.is_none(), "{call}");
        }
    }
    // A record is the same rule's: it is a value nothing describes.
    for call in ["Date.addDays(j, 1)", "Date.daysBetween(j, @current_date)", "Date.format(j, \"YYYY\")", "DateTime.at(j, \"07:00\", \"UTC\")", "DateTime.toIso(j)", "Date.addDays(only(rs), 1)"] {
        let found = told(&slot(&format!("  s = {call}")));
        assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_JSON_OPAQUE"], "{call}");
        assert!(found[0].fix.is_none() && !found[0].message.contains(".parse") && !found[0].message.contains("toDate"), "{}", found[0].message);
    }
    for (call, refused) in [
        ("Date.addDays(w, 1)", 1),
        ("Date.daysBetween(w, w)", 2),
        ("Date.format(w, \"YYYY\")", 1),
        ("DateTime.at(w, \"07:00\", \"UTC\")", 1),
        ("DateTime.toIso(w)", 1),
    ] {
        let found = errors(&slot(&format!("  w = ai(\"x\")\n  s = {call}")));
        assert_eq!(found.len(), refused, "{call}: {found:#?}");
        for d in &found {
            assert_eq!(d.code, "MOV_BUILTIN_ARG_TYPE", "{call}");
            assert!(d.message.contains("the checker cannot tell what") && d.fix.is_none(), "{call}: {}", d.message);
        }
    }
}

/// Each call a refusal prints, over a value the checker cannot type:
/// substituted, it checks clean.
#[test]
fn a_printed_call_over_a_value_the_checker_cannot_type_checks_clean() {
    for call in ["Date.addDays(Date.parse(w), 1)", "DateTime.format(DateTime.parse(w), \"D\")", "DateTime.toIso(DateTime.parse(w))", "DateTime.at(Date.parse(w), \"07:00\", \"UTC\")"] {
        assert_eq!(errors(&slot(&format!("  w = ai(\"x\")\n  s = {call}"))), vec![], "{call}");
    }
}

/// One diagnostic a wrong argument, wherever a call is written.
#[test]
fn a_wrong_argument_is_refused_wherever_a_value_is_written() {
    for (before, after) in [
        ("  s = Date.format(Date.addDays(t, 1), \"D\")", "  s = Date.format(Date.addDays(Date.parse(t), 1), \"D\")"),
        ("  s = map(ys, (y) => Date.addDays(y, 1))", "  s = map(ys, (y) => Date.addDays(Date.parse(y), 1))"),
        ("  s = n > 1 ? Date.addDays(t, 1) : null", "  s = n > 1 ? Date.addDays(Date.parse(t), 1) : null"),
        ("  s = Date.addDays(t, 1) ?? Date.addDays(t, 2)", "  s = Date.addDays(Date.parse(t), 1) ?? Date.addDays(Date.parse(t), 2)"),
        ("  s = Date.format(Text.slug(t), \"D\")", "  s = DateTime.format(DateTime.parse(Text.slug(t)), \"D\")"),
        // A call the check hoists out of the slot (a function of the program's own) is left as written.
        ("  s = Date.addDays(h(t), 1)", "  s = Date.addDays(Date.parse(h(t)), 1)"),
        ("  s = Date.format(h(t), \"D\")", "  s = DateTime.format(DateTime.parse(h(t)), \"D\")"),
    ] {
        let source = format!("{PRELUDE}function h(t: <text>) {{\n  return t\n}}\nfunction go({PARAMS}) {{\n{before}\n  return 1\n}}\n");
        let found = errors(&source);
        let expected = if before.matches("addDays(t, 1) ?? ").count() > 0 { 2 } else { 1 };
        assert_eq!(found.len(), expected, "{before}: {found:#?}");
        let fixed = applied_all(&source, &found);
        assert_eq!(fixed, source.replacen(before, after, 1), "{before}");
        assert_eq!(errors(&fixed), vec![], "{fixed}");
    }
}

/// Inside walk brackets, in every place a walk is written (a slot, a listen
/// and an await head over a listenable edge, a block, a lazy read, a graph,
/// a write target): one diagnostic, the fix exact and the program clean.
/// Calls are never handed to the module, so no row here is asked for it.
#[test]
fn a_wrong_argument_inside_walk_brackets_is_refused_in_every_place() {
    for (call, rewrite, safe) in [
        ("Date.addDays(o.Note, 7) == Date.parse(\"2026-03-19\")", "Date.addDays(Date.parse(o.Note), 7) == Date.parse(\"2026-03-19\")", true),
        ("Date.addDays(o.At, 7) == Date.parse(\"2026-03-19\")", "Date.addDays(DateTime.toDate(o.At), 7) == Date.parse(\"2026-03-19\")", false),
        ("Date.daysBetween(o.Note, o.Close) == 2", "Date.daysBetween(Date.parse(o.Note), o.Close) == 2", true),
        ("DateTime.at(o.Note, \"07:00\", \"UTC\") == DateTime.parse(\"2026-03-12T07:00:00Z\")", "DateTime.at(Date.parse(o.Note), \"07:00\", \"UTC\") == DateTime.parse(\"2026-03-12T07:00:00Z\")", false),
        ("Date.format(o.At, \"D\") == \"12\"", "DateTime.format(o.At, \"D\") == \"12\"", true),
        ("Date.format(o.Note, \"D\") == \"12\"", "DateTime.format(DateTime.parse(o.Note), \"D\") == \"12\"", true),
        ("DateTime.toIso(o.Close) == \"2026-03-12T00:00:00.000Z\"", "DateTime.toIso(DateTime.at(o.Close, \"00:00\", \"UTC\")) == \"2026-03-12T00:00:00.000Z\"", false),
        ("DateTime.toIso(o.Note) == \"2026-03-12T00:00:00.000Z\"", "DateTime.toIso(DateTime.parse(o.Note)) == \"2026-03-12T00:00:00.000Z\"", true),
    ] {
        for (place, source) in places(&format!("co-[o:Orders WHERE {call}]->")) {
            let d = once(&format!("{call} in a {place}"), &source);
            assert_eq!(d.code, "MOV_BUILTIN_ARG_TYPE", "{call} in a {place}");
            assert_eq!(is_safe(&d), safe, "{call} in a {place}: {}", d.message);
            let fixed = applied(&source, &d);
            assert_eq!(fixed, source.replacen(call, rewrite, 1), "{call} in a {place}");
            assert_eq!(told(&fixed), vec![], "{place}:\n{fixed}");
        }
    }
}

/// A fix is the edits around the argument and the callee: never the
/// argument's own text. Over lines, with CRLF, a multi byte character
/// before the call, two calls on one line, and two wrong arguments of one
/// call (one diagnostic and one edit each, which do not overlap).
#[test]
fn a_fix_leaves_the_argument_as_written() {
    for (body, after) in [
        ("  s = Date.addDays(\n    t,\n    7\n  )", "  s = Date.addDays(\n    Date.parse(t),\n    7\n  )"),
        ("  s = Date.addDays(t # the day\n    , 7)", "  s = Date.addDays(Date.parse(t) # the day\n    , 7)"),
        ("  s = Date.format(\r\n    @current_timestamp,\r\n    \"D\"\r\n  )", "  s = DateTime.format(\r\n    @current_timestamp,\r\n    \"D\"\r\n  )"),
        ("  s = Date.addDays(\r\n    t,\r\n    7\r\n  )", "  s = Date.addDays(\r\n    Date.parse(t),\r\n    7\r\n  )"),
        ("  s = \"é日本😀\" ?? Date.format(t, \"D\")", "  s = \"é日本😀\" ?? DateTime.format(DateTime.parse(t), \"D\")"),
        ("  s = [Date.addDays(t, 1), Date.addDays(t, 2)]", "  s = [Date.addDays(Date.parse(t), 1), Date.addDays(Date.parse(t), 2)]"),
        ("  s = Date.daysBetween(t, t)", "  s = Date.daysBetween(Date.parse(t), Date.parse(t))"),
        ("  s = Date.daysBetween(t, @current_timestamp)", "  s = Date.daysBetween(Date.parse(t), DateTime.toDate(@current_timestamp))"),
    ] {
        let source = slot(body);
        let found = errors(&source);
        assert!(!found.is_empty(), "{body}");
        let expected = body.matches("Date.addDays(t").count() + body.matches("Date.format(t").count() + body.matches("(@current_timestamp").count() + usize::from(body.contains("daysBetween(t, t)")) * 2 + usize::from(body.contains("daysBetween(t, @")) * 2;
        assert_eq!(found.len(), expected.max(1), "{body}: {found:#?}");
        let fixed = applied_all(&source, &found);
        assert_eq!(fixed, slot(after), "{body}");
        assert_eq!(errors(&fixed), vec![], "{fixed}");
    }
}

/// A call the check hoists out of the slot is not quoted: the message names
/// what to write with, not a call over text that is not the author's.
#[test]
fn a_hoisted_argument_prints_no_call() {
    let with = |body: &str| format!("{PRELUDE}function h(t: <text>) {{\n  return t\n}}\nfunction k(at: <datetime>) {{\n  return at\n}}\nfunction go({PARAMS}) {{\n{body}\n  return 1\n}}\n");
    for (body, message) in [
        // Only the callee changes: the call is named, not printed.
        ("  s = Date.format(k(@current_timestamp), \"D\")", "Date.format takes a date, and this is a date and time: write it with `DateTime.format`".to_string()),
        ("  s = Date.addDays(h(t), 1)", "Date.addDays takes a date, and this is text: read it first, with `Date.parse`".to_string()),
        ("  s = Date.format(h(t), \"D\")", "Date.format takes a date, and this is text: read it first, with `DateTime.parse`, and call `DateTime.format`".to_string()),
        ("  s = DateTime.toIso(h(t))", "DateTime.toIso takes a date and time, and this is text: read it first, with `DateTime.parse`".to_string()),
        ("  s = DateTime.at(h(t), \"07:00\", \"UTC\")", format!("DateTime.at takes a date, and this is text: read it first, with `Date.parse`; {UNREAD}")),
    ] {
        let d = once(body, &with(body));
        assert_eq!(d.message, message, "{body}");
        assert!(d.fix.is_some(), "{body}");
    }
}

/// A type address has no value to type, so a date function's argument is
/// not refused there (nothing is retired by name; the call is left to the
/// run, which answers as it did), as `Number.parse` of a number is not.
#[test]
fn a_date_function_in_a_type_address_is_not_typed() {
    for call in ["Date.addDays(o.Note, 7) == Date.parse(\"2026-03-19\")", "DateTime.toIso(o.Close) == \"x\"", "Date.format(o.At, \"D\") == \"12\""] {
        let source = format!("{PRELUDE}function go(o: <co-[o:Orders WHERE {call}]->>) {{\n  return 1\n}}\n");
        assert_eq!(told(&source).iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_LISTEN_MISSING"], "{call}");
    }
}
