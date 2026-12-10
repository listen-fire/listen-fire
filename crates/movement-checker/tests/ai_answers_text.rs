//! 0.17: `ai("…")` answers free text, or nothing (the engine makes every
//! reply text or absent: embed/end_to_end.rs
//! `an_ai_answer_is_text_or_absent_whatever_the_model_replies`). The checker
//! types the call as text that may be absent, everywhere. Where a value with
//! a shape is wanted (an option, a number, a date, a boolean; arithmetic), the
//! refusal of the call itself says to declare the shape and read it with
//! `extractOne`; through a name bound to the call, the value is only text.

#[path = "support/places.rs"]
mod places;
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::stmt::parse_program;
use places::*;

const SHAPED: &str = "ai() answers free text: for a value with a shape, declare the shape and read it with `extractOne` (`extract` for a list).";

/// A system `crm` whose `Company` takes a field of each kind.
const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{"Company":{"properties":{"Name":"text","Note":"text","Stage":{"kind":"enum","options":["Lead","Won"]},"Tags":{"kind":"list","of":{"kind":"enum","options":["Hot","Warm"]}},"Size":"number","Close":"date","At":"datetime","Done":"boolean"},"edges":{}}},"collections":{"Companies":{"target":"Company"}},"writableRoots":{"Company":{"fields":{"Name":"text","Note":"text","Stage":{"kind":"enum","options":["Lead","Won"]},"Tags":{"kind":"list","of":{"kind":"enum","options":["Hot","Warm"]}},"Size":"number","Close":"date","At":"datetime","Done":"boolean"},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}}},"credentials":{},"plugins":{}}"#;

fn crm(body: &str) -> Vec<Diagnostic> {
    crm_after("", body)
}

/// `crm`, with `declared` written at file scope before the function.
fn crm_after(declared: &str, body: &str) -> Vec<Diagnostic> {
    let source = format!("import {{ crm }} from adapters\nc = connect crm\n{declared}function m(t: <text>, n: <number>) {{\n{body}\n  return 1\n}}\n");
    check_source(&source, &CatalogSnapshot::load(CRM).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

fn said(found: &[Diagnostic]) -> Vec<(&str, &str)> {
    found.iter().map(|d| (d.code.as_str(), d.message.as_str())).collect()
}

fn errors(source: &str) -> Vec<Diagnostic> {
    told(source).into_iter().filter(|d| d.severity.is_none()).collect()
}

fn type_of(body: &str, name: &str) -> Option<String> {
    let source = slot(body);
    let program = parse_program(&source, false).unwrap();
    let analysis = movement_checker::query::analyze(&program, &CatalogSnapshot::load(CATALOG).unwrap(), options());
    let last = body.lines().count() + 2;
    let id = analysis.resolve(Loc { line: last, col: 3 }, name).unwrap_or_else(|| panic!("{name} is not bound in {body}"));
    analysis.type_text(id)
}

#[test]
fn a_model_s_answer_is_text_that_may_be_absent() {
    assert_eq!(type_of("  w = ai(\"x\")", "w").as_deref(), Some("text | null"));
    assert_eq!(type_of("  w = ai(\"x\", { tier: \"careful\" })", "w").as_deref(), Some("text | null"));
    assert_eq!(type_of("  w = Text.lower(ai(\"x\"))", "w").as_deref(), Some("text | null"));
    assert_eq!(type_of("  w = ai(\"x\") ?? \"none\"", "w").as_deref(), Some("text"));
    // Handed on as text, compared with text, written into text: clean.
    for body in [
        "  s = Text.lower(ai(\"x\"))",
        "  s = Text.length(ai(\"x\"))",
        "  s = ai(\"x\") == \"yes\"",
        "  s = \"a ${ai(\"x\")}\"",
        "  s = Text.concat(\"a\", ai(\"x\"))",
        "  s = File.from(ai(\"x\"), \"text\")",
        "  s = Number.parse(ai(\"x\"))",
        "  s = Date.parse(ai(\"x\"))",
        "  s = DateTime.parse(ai(\"x\"))",
        "  s = Text.join([ai(\"x\")], \", \")",
        "  if (n > 1) {\n    fail(ai(\"x\"))\n  }",
    ] {
        assert_eq!(errors(&slot(body)), vec![], "{body}");
    }
}

/// Into a text field the absence rule decides, as for any text that may be
/// absent: its existing message and fallback.
#[test]
fn written_into_a_text_field_the_absence_rule_decides() {
    let found = crm("  write c-[:Companies]-> { Name: ai(\"x\") }");
    assert_eq!(
        said(&found),
        [("MOV_ABSENT_REQUIRED", "'Name' on Company needs a value, but 'ai(\"x\")' may be absent (text | null) — write 'Name: ai(\"x\") ?? \"unknown\"' to fall back to a value that is always there, or 'Name ?: ai(\"x\")' to leave it unset when absent (see handbook: front#maybe-absent)")]
    );
    for body in ["  write c-[:Companies]-> { Name: ai(\"x\") ?? \"unknown\" }", "  write c-[:Companies]-> { Name: \"a\", Note ?: ai(\"x\") }"] {
        assert_eq!(crm(body), vec![], "{body}");
    }
}

/// Into a field that takes no text: one refusal of the type, no fix, and no
/// absence refusal beside it (a fallback would not give it a shape).
#[test]
fn written_into_a_field_that_takes_no_text_it_is_refused_with_the_extraction_to_write() {
    for (field, ty) in [("Stage", "\"Lead\" | \"Won\""), ("Size", "number"), ("Close", "date"), ("At", "datetime"), ("Done", "boolean")] {
        for written in [format!("{field}: ai(\"x\")"), format!("{field} ?: ai(\"x\")")] {
            let found = crm(&format!("  write c-[:Companies]-> {{ Name: \"a\", {written} }}"));
            let message = format!("'{field}' on Company is {ty}, and this is text | null. {SHAPED}");
            assert_eq!(said(&found), [("MOV_WRITE_FIELD_TYPE", message.as_str())], "{written}");
            assert!(found[0].fix.is_none(), "{written}");
        }
    }
    // A match's fields too.
    let found = crm("  x = match c-[:Companies]-> {\n    unique by (Name)\n    Name: \"a\"\n    Size: ai(\"x\")\n  }\n  if (x == null) { fail(\"none\") }");
    assert_eq!(said(&found), [("MOV_WRITE_FIELD_TYPE", format!("'Size' on Company is number, and this is text | null. {SHAPED}").as_str())]);
    // Through a name, the value is only text: the existing refusals, no sentence.
    let found = crm("  k = ai(\"x\")\n  write c-[:Companies]-> { Name: \"a\", Size: k }");
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_ABSENT_REQUIRED", "MOV_WRITE_FIELD_TYPE"]);
    assert!(found.iter().all(|d| !d.message.contains("extractOne")), "{found:#?}");
}

/// What the sentence tells an author to write checks clean: a declared
/// shape read with `extractOne`, for an option and for a number.
#[test]
fn the_extraction_the_message_names_checks_clean() {
    let shape = "type Stage = <\"Lead\" | \"Won\">\nnode Pick: \"the company in this text\" {\n  stage: <Stage> \"where it stands\"\n  size: <number> \"how many people work there\"\n}\n";
    let body = "  pick = extractOne([t], Pick)\n  if (pick != null) {\n    write c-[:Companies]-> { Name: \"a\", Stage ?: pick.stage, Size ?: pick.size }\n  }";
    assert_eq!(crm_after(shape, body), vec![], "{body}");
    let body = "  picks = extract([t], Pick)\n  map(picks, (p) => { write c-[:Companies]-> { Name: \"a\", Stage ?: p.stage, Size ?: p.size } })";
    assert_eq!(crm_after(shape, body), vec![], "{body}");
}

/// Arithmetic and a comparison with a number: the existing refusal, and the sentence.
#[test]
fn used_as_a_number_it_is_refused_with_the_extraction_to_write() {
    let found = errors(&slot("  s = ai(\"x\") + 1"));
    assert_eq!(
        said(&found),
        [("MOV_ARITH_NON_NUMERIC", format!("An arithmetic operation requires numeric operands — the left side of '+' is text. Build the string with \"${{…}}\" interpolation instead. {SHAPED}").as_str())]
    );
    let found = errors(&slot("  s = ai(\"x\") == 1"));
    assert_eq!(said(&found), [("MOV_COMPARE_TYPE_MISMATCH", format!("Can't compare a text to a number — read the text as a number first: `Number.parse(…)`. {SHAPED}").as_str())]);
    assert_eq!(printed_calls_check_clean(&found[0].message, "", "ai(\"x\")"), 1);
    // Through a name: no sentence.
    let found = errors(&slot("  k = ai(\"x\")\n  s = k + 1"));
    assert_eq!(said(&found), [("MOV_ARITH_NON_NUMERIC", "An arithmetic operation requires numeric operands — the left side of '+' is text. Build the string with \"${…}\" interpolation instead: \"${k}1\".")]);
}

/// Each narrowed parameter given an `ai()` call: text is taken (absence
/// passed on), every other type refused with its existing message and the sentence.
#[test]
fn handed_to_each_narrowed_function() {
    let refused = [
        ("Number.toText(ai(\"x\"))", None, "Number.toText's 'number' takes a number, and this is text — Number.toText(number)"),
        ("Boolean.toText(ai(\"x\"))", None, "Boolean.toText's 'boolean' takes a boolean, and this is text — Boolean.toText(boolean)"),
        ("DateTime.toDate(ai(\"x\"))", None, "DateTime.toDate takes a date and time, and this is text: write `DateTime.toDate(DateTime.parse(ai(\"x\")))`"),
        ("DateTime.format(ai(\"x\"), \"YYYY\")", None, "DateTime.format's 'datetime' takes a date and time, and this is text — DateTime.format(datetime, pattern)"),
        ("Date.addDays(ai(\"x\"), 1)", Some("Date.addDays(Date.parse(ai(\"x\")), 1)"), "Date.addDays takes a date, and this is text: read it first — `Date.addDays(Date.parse(ai(\"x\")), 1)`"),
        ("Date.daysBetween(ai(\"x\"), @current_date)", Some("Date.daysBetween(Date.parse(ai(\"x\")), @current_date)"), "Date.daysBetween takes a date in every argument, and argument 1 is text: read it first — `Date.daysBetween(Date.parse(ai(\"x\")), @current_date)`"),
        ("Date.daysBetween(@current_date, ai(\"x\"))", Some("Date.daysBetween(@current_date, Date.parse(ai(\"x\")))"), "Date.daysBetween takes a date in every argument, and argument 2 is text: read it first — `Date.daysBetween(@current_date, Date.parse(ai(\"x\")))`"),
        ("Date.format(ai(\"x\"), \"D\")", Some("DateTime.format(DateTime.parse(ai(\"x\")), \"D\")"), "Date.format takes a date, and this is text: read it first — `DateTime.format(DateTime.parse(ai(\"x\")), \"D\")`"),
        ("DateTime.at(ai(\"x\"), \"07:00\", \"UTC\")", Some("DateTime.at(Date.parse(ai(\"x\")), \"07:00\", \"UTC\")"), "DateTime.at takes a date, and this is text: read it first — `DateTime.at(Date.parse(ai(\"x\")), \"07:00\", \"UTC\")`; the old call failed the run for text that reads as no date, where `Date.parse` makes the answer absent, so `listen-fire upgrade --all` applies it"),
        ("DateTime.toIso(ai(\"x\"))", Some("DateTime.toIso(DateTime.parse(ai(\"x\")))"), "DateTime.toIso takes a date and time, and this is text: read it first — `DateTime.toIso(DateTime.parse(ai(\"x\")))`"),
    ];
    for (call, fixed, message) in refused {
        let source = slot(&format!("  s = {call}"));
        let found = errors(&source);
        let message = format!("{message}. {SHAPED}");
        assert_eq!(said(&found), [("MOV_BUILTIN_ARG_TYPE", message.as_str())], "{call}");
        match fixed {
            Some(fixed) => assert_eq!(applied(&source, &found[0]), slot(&format!("  s = {fixed}")), "{call}"),
            None => assert!(found[0].fix.is_none(), "{call}"),
        }
        printed_calls_check_clean(&message, "", "ai(\"x\")");
    }
    // Text is taken: `Text.concat`'s parts, `File.from`'s text, `fail`'s message.
    for call in ["Text.concat(ai(\"x\"), \"a\")", "File.from(ai(\"x\"), \"text\")", "Number.smallest(xs) ?? fail(ai(\"x\"))"] {
        assert_eq!(errors(&slot(&format!("  s = {call}"))), vec![], "{call}");
    }
}

/// Wherever the call is written: one refusal, with the sentence.
#[test]
fn one_refusal_wherever_the_call_is_written() {
    let found = errors(&slot("  s = map(ys, (y) => Number.toText(ai(\"x ${y}\")))"));
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_BUILTIN_ARG_TYPE"]);
    assert!(found[0].message.ends_with(SHAPED), "{}", found[0].message);
    for (place, source) in places("co-[o:Orders WHERE o.Close == Date.addDays(ai(\"x\"), 1)]->") {
        // `ai` is judged in the app, which a listen's or a wait's WHERE is
        // not: those say so themselves.
        let found: Vec<Diagnostic> = errors(&source)
            .into_iter()
            .filter(|d| !["MOV_LISTEN_IMPURE_WHERE", "MOV_AWAIT_FILTER_NEEDS_APP", "MOV_HOP_FILTER_UNSUPPORTED"].contains(&d.code.as_str()))
            .collect();
        assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_BUILTIN_ARG_TYPE"], "{place}: {found:#?}");
        assert!(found[0].message.ends_with(SHAPED), "{place}: {}", found[0].message);
    }
}
