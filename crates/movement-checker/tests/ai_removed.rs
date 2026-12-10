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

const REMOVED: &str = "`ai(…)` is removed: its model saw only the prompt's text. Where data is fed in, declare a node whose described field is what is wanted and read it with `extractOne([…], Node)?.Field`; where none is, write the text itself.";

/// A system `crm` whose `Company` takes a field of each kind.
const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{"Company":{"properties":{"Name":"text","Note":"text","Stage":{"kind":"enum","options":["Lead","Won"]},"Size":"number","Close":"date"},"edges":{}}},"collections":{"Companies":{"target":"Company"}},"writableRoots":{"Company":{"fields":{"Name":"text","Note":"text","Stage":{"kind":"enum","options":["Lead","Won"]},"Size":"number","Close":"date"},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}}},"credentials":{},"plugins":{}}"#;

/// `body` in a function over the `crm` system, after `declared`.
fn crm(declared: &str, body: &str) -> Vec<Diagnostic> {
    let source = format!("import {{ crm }} from adapters\nc = connect crm\n{declared}function m(t: <text>, n: <number>) {{\n{body}\n  return 1\n}}\n");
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
    // Where no data is fed in, the text itself.
    assert_eq!(crm("", "  write c-[:Companies]-> { Name: \"a\", Note: \"Thanks for writing to us.\" }"), vec![]);
}


