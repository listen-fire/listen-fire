//! 0.17.1: an `if` comparing a field with a written text narrows a value
//! that is one of several records, as TypeScript narrows a discriminated
//! union by `x.kind === "a"`: where `x.F == "text"` holds, `x` is the members
//! whose `F` may be that text; where it fails, the members whose `F` may be
//! something else. `F` is a field every member has, typed as written text
//! choices in each. It narrows every such value with the machinery `is`
//! narrows with: a write's refused `why`, a parameter over declared nodes, a
//! value past a walk over a module's records.
//!
//! Each case on `why` runs again on a parameter typed by a union of
//! declared nodes of the same shapes, and draws the same.

#[path = "support/places.rs"]
mod places;
use movement_parser::catalog::types::CatalogSnapshot;
use places::*;

/// `Deal` declares two refusals, `Lead` three; `Memo` and `Remark` are told
/// apart by `Kind`, `Person` and `Company` (the union `Subject`) by `Type`.
const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Deal":{"properties":{"Name":"text","Stage":"text"},"edges":{}},
    "Lead":{"properties":{"Name":"text","Stage":"text"},"edges":{}},
    "Person":{"properties":{"Name":"text","Type":{"kind":"enum","options":["Person"]},"Age":"number"},"edges":{"Notes":{"target":"Memo"}}},
    "Company":{"properties":{"Name":"text","Type":{"kind":"enum","options":["Company"]},"Size":"number"},"edges":{"Notes":{"target":"Remark"}}},
    "Memo":{"properties":{"Text":"text","Kind":{"kind":"enum","options":["Memo"]},"Mood":"text"},"edges":{}},
    "Remark":{"properties":{"Text":"text","Kind":{"kind":"enum","options":["Remark"]},"Tone":"text"},"edges":{}}},
  "unions":{"Subject":["Person","Company"]},
  "collections":{"Deals":{"target":"Deal"},"Leads":{"target":"Lead"},"Subjects":{"target":"Subject"}},
  "supportsInPlaceUpdate":true,
  "writableRoots":{
    "Deal":{"fields":{"Name":"text","Stage":"text"},"requiredFields":[],"resultShape":{"Name":"text"}},
    "Lead":{"fields":{"Name":"text","Stage":"text"},"requiredFields":[],"resultShape":{"Name":"text"}}},
  "refusals":{
    "Deal":[
      {"kind":"LegalHold","fields":{"Rule":"text","Until":"date"}},
      {"kind":"InvalidTransition","fields":{"From":"text","To":"text"}}],
    "Lead":[
      {"kind":"LegalHold","fields":{"Rule":"text","Until":"date"}},
      {"kind":"InvalidTransition","fields":{"From":"text","To":"text"}},
      {"kind":"Frozen","fields":{"Since":"date"}}]}}}}},
  "credentials":{},"plugins":{}}"#;

/// The same shapes as declared nodes.
const NODES: &str = "type LH = <\"LegalHold\">\ntype IT = <\"InvalidTransition\">\ntype FZ = <\"Frozen\">\nnode LegalHold {\n  Kind: <LH>\n  Message: <text>\n  Rule: <text>\n  Until: <date>\n}\nnode InvalidTransition {\n  Kind: <IT>\n  Message: <text>\n  From: <text>\n  To: <text>\n}\nnode Frozen {\n  Kind: <FZ>\n  Message: <text>\n  Since: <date>\n}\n";

fn diagnostics(functions: &str) -> Vec<Diagnostic> {
    let source = format!("import {{ crm as m }} from adapters\ncrm = connect m\n{NODES}{functions}");
    check_source(&source, &CatalogSnapshot::load(CRM).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

fn errors(functions: &str) -> Vec<(String, String)> {
    diagnostics(functions).into_iter().filter(|d| d.severity.is_none()).map(|d| (d.code, d.message)).collect()
}

/// How many kinds `x` may be: `Deal`'s two, or `Lead`'s three.
#[derive(Clone, Copy)]
enum Kinds {
    Two,
    Three,
}

/// `body`, reading `x` (and `note`, a text that may be absent), run with `x`
/// the `why` of a refused write and with `x` a parameter over declared
/// nodes: the two must draw the same; what they draw.
fn on_both(kinds: Kinds, body: &str) -> Vec<(String, String)> {
    let (record, union) = match kinds {
        Kinds::Two => ("Deal", "LegalHold | InvalidTransition"),
        Kinds::Three => ("Lead", "LegalHold | InvalidTransition | Frozen"),
    };
    let indent = |pad: &str| body.lines().map(|line| format!("{pad}{line}\n")).collect::<String>();
    let on_why = errors(&format!(
        "function g(r: <crm-[:{record}]->>, note: <text | null>) {{\n  write r {{ Stage: \"Closed\" }} else (x) {{\n{}  }}\n  return 1\n}}\n",
        indent("    ")
    ));
    // A blank line where the write stands, so both say the same lines.
    let on_param = errors(&format!("function g(x: <{union}>, note: <text | null>) {{\n\n{}  return 1\n}}\n", indent("  ")));
    assert_eq!(on_why, on_param, "{body}");
    on_why
}

fn codes(found: &[(String, String)]) -> Vec<&str> {
    found.iter().map(|(code, _)| code.as_str()).collect()
}

fn clean(kinds: Kinds, body: &str) {
    let found = on_both(kinds, body);
    assert!(found.is_empty(), "{body}\n{found:#?}");
}

const MEMBER_ONLY: &str = "MOV_UNKNOWN_PROPERTY";

#[test]
fn inside_the_test_of_a_kind_its_own_field_reads_as_its_plain_type() {
    clean(Kinds::Two, "if (x.Kind == \"LegalHold\") {\n  t: <text> = x.Rule\n  d: <date> = x.Until\n}");
    clean(Kinds::Two, "if (\"LegalHold\" == x.Kind) {\n  t: <text> = x.Rule\n}");
    clean(Kinds::Three, "if (x.Kind != \"Frozen\") {\n} else {\n  s: <date> = x.Since\n}");
    // Outside the test, the field is still one only some members have.
    assert_eq!(codes(&on_both(Kinds::Two, "if (x.Kind == \"LegalHold\") {\n  t: <text> = x.Rule\n}\nu = x.Rule")), [MEMBER_ONLY]);
}

#[test]
fn the_else_holds_the_members_left() {
    clean(Kinds::Two, "if (x.Kind == \"LegalHold\") {\n  t: <text> = x.Rule\n} else {\n  f: <text> = x.From\n}");
    // Three kinds: the else is still two, and refuses a field only one of them has.
    let found = on_both(Kinds::Three, "if (x.Kind == \"LegalHold\") {\n} else {\n  f = x.From\n}");
    assert_eq!(codes(&found), [MEMBER_ONLY], "{found:#?}");
    assert!(found[0].1.contains("this may be InvalidTransition | Frozen") && found[0].1.contains("Frozen refuses it"), "{found:#?}");
    clean(Kinds::Three, "if (x.Kind == \"LegalHold\") {\n} else {\n  msg: <text> = x.Message\n  if (x.Kind == \"Frozen\") {\n    s: <date> = x.Since\n  } else {\n    f: <text> = x.From\n  }\n}");
}

#[test]
fn after_a_test_that_leaves_the_code_below_is_narrowed() {
    clean(Kinds::Two, "if (x.Kind != \"LegalHold\") {\n  return 0\n}\nt: <text> = x.Rule");
    clean(Kinds::Two, "if (x.Kind == \"InvalidTransition\") {\n  fail(\"no\")\n}\nt: <text> = x.Rule");
    clean(Kinds::Three, "if (x.Kind == \"LegalHold\") {\n  return 0\n}\nif (x.Kind == \"Frozen\") {\n  return 0\n}\nt: <text> = x.From");
}

#[test]
fn and_or_and_not_compose_as_presence_does() {
    // `&&` with a presence test: both hold in the arm.
    clean(Kinds::Two, "if (x.Kind == \"LegalHold\" && note != null) {\n  t: <text> = x.Rule\n  n: <text> = note\n}");
    // `||` of two kinds: in the arm, either; past it, neither.
    assert_eq!(codes(&on_both(Kinds::Two, "if (x.Kind == \"LegalHold\" || x.Kind == \"InvalidTransition\") {\n  t = x.Rule\n}")), [MEMBER_ONLY]);
    clean(Kinds::Three, "if (x.Kind == \"LegalHold\" || x.Kind == \"InvalidTransition\") {\n  msg: <text> = x.Message\n} else {\n  s: <date> = x.Since\n}");
    // `!`: its arm is the test's else.
    clean(Kinds::Two, "if (!(x.Kind == \"LegalHold\")) {\n  f: <text> = x.From\n} else {\n  t: <text> = x.Rule\n}");
}

#[test]
fn a_text_no_kind_holds_is_refused_once_and_narrows_nothing() {
    for body in ["if (x.Kind == \"Nope\") {\n  fail(\"x\")\n}", "if (x.Kind != \"Nope\") {\n  msg = x.Message\n} else {\n  msg = x.Message\n}"] {
        let found = on_both(Kinds::Two, body);
        assert_eq!(codes(&found), ["MOV_ENUM_UNKNOWN_VALUE"], "{body}\n{found:#?}");
    }
}

#[test]
fn a_field_that_does_not_tell_the_members_apart_narrows_nothing() {
    // A field only some members have: refused where it is read, as before.
    let found = on_both(Kinds::Two, "if (x.Rule == \"R-1\") {\n  t = x.Rule\n}");
    assert_eq!(codes(&found), [MEMBER_ONLY, MEMBER_ONLY], "{found:#?}");
    // A field every member has, of plain text: no member is told apart.
    assert_eq!(codes(&on_both(Kinds::Two, "if (x.Message == \"held\") {\n  t = x.Rule\n}")), [MEMBER_ONLY]);
}

#[test]
fn a_walks_alias_over_a_modules_union_narrows_by_a_field_every_member_has() {
    let walk = |inner: &str| errors(&format!("function go() {{\n  crm-[s:Subjects]-> {{\n{inner}\n  }}\n  return 1\n}}\n"));
    let narrowed = walk("    if (s.Type == \"Person\") {\n      a: <number> = s.Age\n    } else {\n      z: <number> = s.Size\n    }");
    assert!(narrowed.is_empty(), "{narrowed:#?}");
    let unnarrowed = walk("    a = s.Age");
    assert_eq!(unnarrowed.len(), 1, "{unnarrowed:#?}");
    // A record past a walk that may land on either of two record types.
    let landed = errors("function go() {\n  crm-[:Subjects]->-[n:Notes]-> {\n    if (n.Kind == \"Memo\") {\n      mood: <text> = n.Mood\n    } else {\n      tone: <text> = n.Tone\n    }\n  }\n  return 1\n}\n");
    assert!(landed.is_empty(), "{landed:#?}");
}

/// Narrowing only removes a diagnostic, save one: inside an `is` test that
/// the field's test has already ruled out, the value is still the member the
/// field's test left, so a field of the member `is` names is refused there.
/// Before, the `is` test narrowed the value to that member.
#[test]
fn inside_an_is_test_the_fields_test_ruled_out_the_value_is_what_the_field_left() {
    let program = |test: &str| format!("function go(n: <crm-[:Memo]-> | crm-[:Remark]->>) {{\n  {test}\n  return 1\n}}\n");
    assert_eq!(errors(&program("if (n is <crm-[:Remark]->>) {\n    t = n.Tone\n  }")), []);
    let found = errors(&program("if (n.Kind == \"Memo\") {\n    if (n is <crm-[:Remark]->>) {\n      t = n.Tone\n    }\n  }"));
    assert_eq!(codes(&found), [MEMBER_ONLY], "{found:#?}");
}

/// `is` with a declared node narrows a value that is one of several
/// records too, as it narrows a module's union: inside, the members that
/// conform; in the `else`, the rest.
#[test]
fn is_a_declared_node_narrows_one_of_several_records() {
    clean(Kinds::Two, "if (x is <LegalHold>) {\n  t: <text> = x.Rule\n} else {\n  f: <text> = x.From\n}");
    clean(Kinds::Three, "if (x is <Frozen>) {\n  return 0\n}\nif (x is <LegalHold>) {\n  t: <text> = x.Rule\n} else {\n  f: <text> = x.From\n}");
    assert_eq!(codes(&on_both(Kinds::Three, "if (x is <LegalHold>) {\n} else {\n  f = x.From\n}")), [MEMBER_ONLY]);
}
