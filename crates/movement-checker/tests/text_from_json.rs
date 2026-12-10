//! The retired `Text.from(x)` of a JSON value draws one diagnostic, the
//! opaque value rule's (MOV_JSON_OPAQUE), as every function given JSON does:
//! no retirement is said of it and no fix is offered. Here: every place the
//! call can be written, and the shapes of a JSON value.

#[path = "support/places.rs"]
mod places;
use places::*;

fn codes(source: &str) -> Vec<String> {
    told(source).into_iter().map(|d| d.code).collect()
}

fn offered_no_fix(source: &str) {
    assert!(told(source).iter().all(|d| d.fix.is_none()), "{source}\n{:#?}", told(source));
}

#[test]
fn text_from_of_json_is_one_opaque_diagnostic_in_every_place() {
    for body in [
        "  s = Text.from(j)",
        "  s = Text.upper(Text.from(j))",
        "  s = map(ys, (y) => Text.from(j))",
        "  s = \"${Text.from(j)}\"",
        "  co-[o:Orders]-> {\n    s = Text.from(o.Data)\n  }",
        "  x = co-[o:Orders WHERE Text.from(o.Data) == \"a\"]->",
        "  s = Text.from(j ?? \"x\")",
    ] {
        let source = slot(body);
        assert_eq!(codes(&source), ["MOV_JSON_OPAQUE"], "{body}");
        offered_no_fix(&source);
    }
}

#[test]
fn text_from_of_json_in_a_listen_head_and_a_wait_head_is_one_opaque_diagnostic() {
    for (place, source) in places("co-[o:Orders WHERE Text.from(o.Data) == \"a\"]->") {
        // The opaque value rule does not read a write target's WHERE (nor
        // does it for any other function), so the retirement is what is said
        // there: a retired call never passes unsaid.
        let expected = if place == "write target" { "MOV_V5_SPELLING" } else { "MOV_JSON_OPAQUE" };
        assert_eq!(codes(&source), [expected], "{place}:\n{source}");
        offered_no_fix(&source);
    }
}

/// A member read off a JSON value has no type the checker knows, so no
/// function is refused it (`Text.upper(j.a)` says nothing): the retirement
/// is said, with no conversion to print.
#[test]
fn text_from_of_a_member_read_off_json_is_the_retirement_alone() {
    let source = slot("  s = Text.from(j.a)");
    assert_eq!(codes(&slot("  s = Text.upper(j.a)")), Vec::<String>::new());
    assert_eq!(codes(&source), ["MOV_V5_SPELLING"]);
    offered_no_fix(&source);
}

/// The opaque value message names the call as written, never a retired id.
#[test]
fn the_opaque_message_names_the_call_as_written() {
    for (body, named) in [("  s = Text.from(j)", "Text.from"), ("  s = Number.toText(j)", "Number.toText"), ("  s = Text.upper(j)", "Text.upper")] {
        let found = told(&slot(body));
        assert_eq!(found.len(), 1, "{body}: {found:#?}");
        assert!(found[0].message.contains(&format!("can't be handed to {named} — ")), "{body}: {}", found[0].message);
        assert!(!found[0].message.contains("TOSTRING"), "{body}");
    }
}
