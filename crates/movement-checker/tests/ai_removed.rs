//! 0.17: `ai("…")` is removed. Its model saw only the prompt's text, so a
//! prompt about an email could not see the email. Each call is refused by
//! one diagnostic, wherever it is written, and nothing beside it is said
//! because of it: the call has no type, and its own typing reported the
//! fault (`members::one_value_handed_on`). The remedies the message gives
//! check clean: a declared node read with `extractOne` where data is fed in,
//! the text itself where none is.

#[path = "support/places.rs"]
mod places;
use movement_parser::catalog::types::CatalogSnapshot;
use places::*;

const REMOVED: &str = "`ai(…)` is removed: its model saw only the prompt's text. Where data is fed in, declare a node whose described field is what is wanted and read it with `extractOne([…], Node)?.Field`; where none is, write the text itself. A required field takes the read with a fallback: `?? \"…\"`.";

/// A system `crm` whose `Company` takes a field of each kind.
const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{"Company":{"properties":{"Name":"text","Note":"text","Stage":{"kind":"enum","options":["Lead","Won"]},"Size":"number","Close":"date"},"edges":{}}},"collections":{"Companies":{"target":"Company"}},"writableRoots":{"Company":{"fields":{"Name":"text","Note":"text","Stage":{"kind":"enum","options":["Lead","Won"]},"Size":"number","Close":"date"},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}}},"credentials":{},"plugins":{}}"#;

/// `body` in a function over the `crm` system, after `declared`.
fn crm(declared: &str, body: &str) -> Vec<Diagnostic> {
    let source = format!("import {{ crm }} from adapters\nc = connect crm\n{declared}function m(t: <text>, n: <number>, j: <json>) {{\n{body}\n  return 1\n}}\n");
    let found = check_source(&source, &CatalogSnapshot::load(CRM).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    found.into_iter().filter(|d| d.severity.is_none()).collect()
}

fn errors(source: &str) -> Vec<Diagnostic> {
    told(source).into_iter().filter(|d| d.severity.is_none()).collect()
}

fn said(found: &[Diagnostic]) -> Vec<(&str, &str)> {
    found.iter().map(|d| (d.code.as_str(), d.message.as_str())).collect()
}

fn removed_once(found: &[Diagnostic], what: &str) {
    assert_eq!(said(found), [("MOV_V5_SPELLING", REMOVED)], "{what}: {found:#?}");
    assert!(found[0].fix.is_none(), "{what}");
}

#[test]
fn a_call_is_refused_once_wherever_it_is_written() {
    for body in [
        "  write c-[:Companies]-> { Name: ai(\"x\") }",
        "  write c-[:Companies]-> { Name: \"a\", Note ?: ai(\"x\") }",
        "  write c-[:Companies]-> { Name: \"a\", Stage: ai(\"x\") }",
        "  write c-[:Companies]-> { Name: \"a\", Size: ai(\"x\") }",
        "  write c-[:Companies]-> { Name: \"a\", Close: ai(\"x\") }",
        "  s = ai(\"x\") + 1",
        "  s = ai(\"x\") == \"yes\"",
        "  s = ai(\"x\") == 1",
        "  s = ai(\"x\") > 1",
        "  s = \"a ${ai(\"x\")}\"",
        "  s = Number.toText(ai(\"x\"))",
        "  s = Text.concat(\"a\", ai(\"x\"))",
        "  s = Date.addDays(ai(\"x\"), 1)",
        "  s = File.from(ai(\"x\"), \"text\")",
        "  if (n > 1) {\n    fail(ai(\"x\"))\n  }",
        "  s = map([t], (y) => Number.toText(ai(\"x ${y}\")))",
        "  return ai(\"x\")",
        "  s = ai(\"x\", { tier: \"careful\" })",
        "  s = ai(\"x\", { tier: \"nope\" })",
        "  s = ai(\"x\", { model: \"m\" })",
        "  s = ai(\"x\", { tier: t })",
        "  s = ai(\"x\", \"quick\", \"more\")",
        "  s = ai(n)",
        // A name bound to the call, used later.
        "  k = ai(\"x\")\n  write c-[:Companies]-> { Name: k, Size: k, Stage: k }",
        "  k = ai(\"x\")\n  s = [Number.toText(k), Text.concat(\"a\", k), \"${k}\", k + 1]",
    ] {
        removed_once(&crm("", body), body);
    }
}

/// In a walk's brackets, and so in a listen's and a wait's head.
#[test]
fn a_call_in_a_walk_head_is_refused_once() {
    for walk in ["co-[o:Orders WHERE o.Note == ai(\"x\")]->", "co-[o:Orders WHERE o.Close == Date.addDays(ai(\"x\"), 1)]->", "co-[o:Orders ORDER BY ai(o.Note)]->"] {
        // The harness's write target is a read only edge: the write is
        // refused and its walk is not typed, so no fault in its brackets is
        // said there (an unknown name neither). A writable one is below.
        for (place, source) in places(walk).into_iter().filter(|(place, _)| *place != "write target") {
            removed_once(&errors(&source), &format!("{place}: {walk}"));
        }
    }
    removed_once(&crm("", "  v = write c-[o:Companies WHERE o.Name == ai(\"x\")]-> { Note: \"x\" }"), "a write target");
}

#[test]
fn two_calls_are_two_refusals() {
    let found = crm("", "  write c-[:Companies]-> { Name: ai(\"x\"), Note ?: ai(\"y\") }");
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_V5_SPELLING", "MOV_V5_SPELLING"], "{found:#?}");
}

/// The word stays one a program cannot bind.
#[test]
fn the_word_stays_reserved() {
    let found = crm("", "  ai = t");
    assert!(!found.is_empty(), "a name `ai` is refused");
    assert!(found.iter().all(|d| d.code != "MOV_V5_SPELLING"), "{found:#?}");
}

/// The first remedy, as the message prints it, with `Node`, `Field` and the
/// content written: one line of prose drafted from the data, and an option
/// read off a declared shape. Each checks clean.
#[test]
fn the_remedies_the_message_gives_check_clean() {
    let printed = REMOVED.split('`').nth(3).unwrap();
    assert_eq!(printed, "extractOne([…], Node)?.Field");
    let line = printed.replace("[…]", "[t]").replace("Node", "Reply").replace("Field", "Line");
    let reply = "node Reply: \"a reply to this message\" {\n  Line: <text> \"one friendly line that thanks the sender for what they wrote\"\n}\n";
    assert_eq!(crm(reply, &format!("  line = {line}\n  write c-[:Companies]-> {{ Name: \"a\", Note ?: line }}")), vec![]);
    let stage = printed.replace("[…]", "[t]").replace("Node", "Pick").replace("Field", "stage");
    let pick = "type Stage = <\"Lead\" | \"Won\">\nnode Pick: \"the company in this text\" {\n  stage: <Stage> \"where it stands\"\n}\n";
    assert_eq!(crm(pick, &format!("  write c-[:Companies]-> {{ Name: \"a\", Stage ?: {stage} }}")), vec![]);
    // A required field takes the read with a fallback, as the message ends by saying.
    let required = printed.replace("[…]", "[t]").replace("Node", "Reply").replace("Field", "Line");
    assert_eq!(crm(reply, &format!("  write c-[:Companies]-> {{ Name: {required} ?? \"none\" }}")), vec![]);
    // Where no data is fed in, the text itself.
    assert_eq!(crm("", "  write c-[:Companies]-> { Name: \"a\", Note: \"Thanks for writing to us.\" }"), vec![]);
}



const CANNOT_TELL: &str = "Number.toText takes a number, and the checker cannot tell what this is: read it first — `Number.toText(Number.parse(y))`";

/// A fault said once where it is stays once through a second name for the
/// value: a name bound to exactly a refused name is refused with it.
#[test]
fn a_second_name_for_a_refused_value_is_refused_with_it() {
    removed_once(&crm("", "  k = ai(\"p\")\n  y = k\n  s = Number.toText(y)"), "a second name for the call's name");
    removed_once(&crm("", "  k = ai(\"p\")\n  y = k\n  z = y\n  s = Number.toText(z)"), "a third name");
    for body in ["  x = typo\n  s = Number.toText(x)", "  x = typo\n  y = x\n  s = Number.toText(y)"] {
        let found = crm("", body);
        assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_NAME_UNRESOLVED"], "{body}: {found:#?}");
    }
}

/// An expression that merely contains a refused name is typed as written:
/// what it draws today is pinned, so a widening is a decision.
#[test]
fn an_expression_holding_a_refused_name_is_typed_as_written() {
    let found = crm("", "  k = ai(\"p\")\n  y = k ?? \"z\"\n  s = Number.toText(y)");
    assert_eq!(said(&found), [("MOV_V5_SPELLING", REMOVED), ("MOV_BUILTIN_ARG_TYPE", CANNOT_TELL)], "{found:#?}");
}

/// The rule that must not weaken: a value of unknown type with no error
/// anywhere is still refused, through any number of names.
#[test]
fn an_untyped_value_with_no_error_is_still_refused() {
    for body in ["  x = j.a\n  s = Number.toText(x)", "  x = j.a\n  y = x\n  s = Number.toText(y)"] {
        let found = crm("", body);
        let want = if body.contains("y = x") { CANNOT_TELL.to_string() } else { CANNOT_TELL.replace("(y)", "(x)") };
        assert_eq!(said(&found), [("MOV_BUILTIN_ARG_TYPE", want.as_str())], "{body}: {found:#?}");
    }
}

/// A call with nothing between its parentheses, bound to a name, reads as a
/// construction of a name nothing binds, and says the removal all the same:
/// one diagnostic, bound or not, with or without a space or a line break.
#[test]
fn a_call_with_no_argument_draws_the_removal_once() {
    for body in ["  s = ai()", "  s = AI()", "  s = ai(\n  )", "  s = ai() + 1", "  s = [ai()]", "  s = Text.length(ai())"] {
        removed_once(&crm("", body), body);
    }
}

/// `LLM_AGG`'s message prints a form: a node whose described text field is
/// what is wanted, read off `extractOne` over the members. It checks clean as
/// printed, with a real node substituted.
#[test]
fn the_form_the_llm_agg_message_prints_checks_clean() {
    let printed = "extractOne(xs, Summary)?.Text";
    let refused = crm("", "  s = LLM_AGG([t], \"say\")");
    assert_eq!(refused.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_BUILTIN_NOT_RUN"], "{refused:#?}");
    assert!(refused[0].message.contains(&format!("`{printed}`")), "{refused:#?}");
    let node = "node Summary: \"a summary of these\" {\n  Text: <text> \"two sentences on what they have in common\"\n}\n";
    let source = format!("{node}function m(xs: <text[]>) {{\n  s = {printed}\n  return 1\n}}\n");
    let found = check_source(&source, &CatalogSnapshot::load(CRM).unwrap(), options()).unwrap();
    assert_eq!(found.iter().map(|d| (d.code.as_str(), d.message.as_str())).collect::<Vec<_>>(), vec![]);
}

/// A whole statement that is the call says the removal, not that a value is
/// lost; the removal stands at the call, not the slot around it.
#[test]
fn a_statement_call_says_the_removal_and_the_removal_stands_at_the_call() {
    for body in ["  ai(\"x\")", "  ai()"] {
        removed_once(&crm("", body), body);
    }
    for (body, (start, end)) in [
        ("  s = ai(\"x\") + 1", ((4, 7), (4, 14))),
        ("  s = Text.concat(\"a\",\n    ai(\"x\"))", ((5, 5), (5, 12))),
        ("  ai(\"x\")", ((4, 3), (4, 10))),
    ] {
        let found = crm("", body);
        removed_once(&found, body);
        let span = found[0].span;
        assert_eq!(((span.start.line, span.start.col), (span.end.line, span.end.col)), (start, end), "{body}");
    }
}

/// A call hoisted out of an expression (`map(…)` inside a fold) whose own
/// check refused it is refused where it is: the fold it is handed to says
/// nothing more.
#[test]
fn a_hoisted_call_that_was_refused_is_not_refused_again_by_what_takes_it() {
    for body in ["  s = Number.sum(map([t], (x) => ai(\"x\")))"] {
        removed_once(&crm("", body), body);
    }
    let found = crm("", "  s = Number.sum(map(nope, (x) => x))");
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_NAME_UNRESOLVED"], "{found:#?}");
    // Two different faults are two diagnostics.
    let found = crm("", "  s = Number.sum(map(nope, (x) => ai(\"x\")))");
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_NAME_UNRESOLVED", "MOV_V5_SPELLING"], "{found:#?}");
}

/// `ai()` with no argument reads as a construction nothing binds; handed back
/// (a return, a closure's body) it is still the removal alone, not also an
/// instance returned.
#[test]
fn a_call_with_no_argument_handed_back_is_refused_once() {
    for body in [
        "  return ai()",
        "  s = map([t], (x) => ai())",
        "  s = map([t], (x) => { return ai() })",
        "  s = filter([t], (x) => ai())",
        "  s = n > 1 ? ai() : \"a\"",
        "  s = map([t], (x) => n > 1 ? ai() : \"a\")",
    ] {
        removed_once(&crm("", body), body);
    }
}
