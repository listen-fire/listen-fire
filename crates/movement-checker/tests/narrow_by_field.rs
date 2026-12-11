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

/// Members of declared nodes, as `node` declarations to put before a function.
fn declared(nodes: &[(&str, &str)]) -> String {
    nodes.iter().map(|(name, fields)| format!("node {name} {{\n{}}}\n", fields.split(", ").map(|f| format!("  {f}\n")).collect::<String>())).collect()
}

/// `is <Node>` narrows nothing for a value that is one of several declared
/// nodes, as on release 0.17.0: a record may hold more fields than the type
/// names, so a `Wide` fits `Oth` by shape and passes `is <NeedRule>` by its
/// field names, whichever member the type says it is. Every expectation
/// below is what the 0.17.0 tool drew for the same program.
fn is_over_declared_nodes(body: &str) -> Vec<(String, String)> {
    let nodes = declared(&[("Opt", "Rule: <text>, A: <text>"), ("Oth", "B: <text>"), ("Wide", "Rule: <text>, B: <text>"), ("NeedRule", "Rule: <text>")]);
    errors(&format!("{nodes}function g(x: <Opt | Oth>) {{\n{body}  return 1\n}}\n"))
}

fn refused(field: &str, member: &str, has: &str, other: &str) -> (String, String) {
    (
        MEMBER_ONLY.to_string(),
        format!(
            "'{field}' can't be read here: this may be Opt | Oth, and it reads only what every one of them has — {member} refuses it ({member} has no field '{field}' — it has: {has} — did you mean '{other}'?). Read it where you know which record you hold"
        ),
    )
}

fn refused_without_a_near_name(field: &str, member: &str, has: &str) -> (String, String) {
    (
        MEMBER_ONLY.to_string(),
        format!(
            "'{field}' can't be read here: this may be Opt | Oth, and it reads only what every one of them has — {member} refuses it ({member} has no field '{field}' — it has: {has}). Read it where you know which record you hold"
        ),
    )
}

#[test]
fn is_a_declared_node_narrows_nothing_in_the_arm_and_a_wide_record_is_passed_in() {
    // The program that showed the fault: the arm reads `A`, which a `Wide`
    // passed in as an `Oth` does not have. It is refused, and `g(w)` is fit.
    let nodes = declared(&[("Opt", "Rule: <text>, A: <text>"), ("Oth", "B: <text>"), ("Wide", "Rule: <text>, B: <text>"), ("NeedRule", "Rule: <text>")]);
    let found = errors(&format!(
        "{nodes}function g(x: <Opt | Oth>) {{\n  if (x is <NeedRule>) {{\n    a: <text> = x.A\n  }}\n  return 1\n}}\nfunction h(w: <Wide>) {{\n  g(w)\n  return 1\n}}\n"
    ));
    assert_eq!(found, [refused("A", "Oth", "B", "B")]);
}

#[test]
fn is_a_declared_node_narrows_nothing_in_the_else() {
    let found = is_over_declared_nodes("  if (x is <NeedRule>) {\n    return 0\n  } else {\n    b: <text> = x.B\n  }\n");
    assert_eq!(found, [refused("B", "Opt", "Rule, A", "A")]);
}

#[test]
fn is_a_declared_node_narrows_nothing_after_an_arm_that_leaves() {
    let found = is_over_declared_nodes("  if (x is <NeedRule>) {\n    return 0\n  }\n  b: <text> = x.B\n");
    assert_eq!(found, [refused("B", "Opt", "Rule, A", "A")]);
}

#[test]
fn is_under_a_not_is_refused_as_it_was_and_narrows_nothing() {
    let found = is_over_declared_nodes("  if (!(x is <NeedRule>)) {\n    b: <text> = x.B\n  } else {\n    a: <text> = x.A\n  }\n");
    assert_eq!(
        found,
        [
            ("MOV_EXPR_PARSE".to_string(), "IS type tests under OR/NOT (or nested in parentheses) are not yet supported — use IS only as a top-level AND conjunct".to_string()),
            refused("B", "Opt", "Rule, A", "A"),
            refused("A", "Oth", "B", "B"),
        ]
    );
}

#[test]
fn is_a_declared_node_leaves_a_field_the_other_member_lacks_unread_in_the_arm() {
    let found = is_over_declared_nodes("  if (x is <NeedRule>) {\n    r: <text> = x.Rule\n  }\n");
    assert_eq!(found, [refused_without_a_near_name("Rule", "Oth", "B")]);
}

/// The field comparison narrows beside an `is` that narrows nothing.
#[test]
fn a_field_comparison_narrows_beside_an_is_over_declared_nodes() {
    clean(
        Kinds::Two,
        "if (x is <InvalidTransition>) {\n  return 0\n}\nif (x.Kind == \"LegalHold\") {\n  t: <text> = x.Rule\n}",
    );
}

/// A record of a system is still decided by its record type.
#[test]
fn a_walks_union_of_a_module_is_narrowed_by_is_as_before() {
    let walk = "node Aged {\n  Age: <number>\n}\nfunction go() {\n  crm-[s:Subjects]-> {\n    if (s is <Aged>) {\n      a: <number> = s.Age\n    } else {\n      z: <number> = s.Size\n    }\n  }\n  return 1\n}\n";
    assert_eq!(errors(walk), []);
}

/// The field's test keeps a member in each arm where its field may hold
/// what the arm says: plain text, several choices including the text, or
/// a choice that may be absent.
#[test]
fn a_member_whose_field_may_be_the_text_or_another_survives_where_it_may() {
    let program = |kind: &str, test: &str, arm: &str, otherwise: &str| {
        let nodes = declared(&[("Aa", &format!("Kind: <{kind}>, X: <text>")), ("Bb", "Kind: <TB>, Y: <text>")]);
        errors(&format!(
            "type TB = <\"B\">\ntype AB = <\"A\" | \"B\">\ntype TA = <\"A\" | null>\n{nodes}function g(x: <Aa | Bb>) {{\n  if ({test}) {{\n    {arm}\n  }} else {{\n    {otherwise}\n  }}\n  return 1\n}}\n"
        ))
    };
    // Several choices including "B": in both arms.
    let found = program("AB", "x.Kind == \"B\"", "y = x.Y", "u: <text> = x.X");
    assert_eq!(codes(&found), [MEMBER_ONLY], "{found:#?}");
    assert!(found[0].1.contains("Aa refuses it"), "{found:#?}");
    // Plain text: in both arms, and the field tells no member apart.
    let found = program("text", "x.Kind == \"B\"", "y = x.Y", "u = x.X");
    assert_eq!(codes(&found), [MEMBER_ONLY, MEMBER_ONLY], "{found:#?}");
    assert!(found[0].1.contains("Aa refuses it") && found[1].1.contains("Bb refuses it"), "{found:#?}");
    // A choice that may be absent: in the false arm too.
    let found = program("TA", "x.Kind == \"A\"", "t: <text> = x.X", "u = x.X");
    assert_eq!(codes(&found), [MEMBER_ONLY], "{found:#?}");
    assert!(found[0].1.contains("Bb refuses it"), "{found:#?}");
}

/// A conditional expression reads what an `if` reads, in both its arms,
/// and so does the operand after `&&` or `||`.
#[test]
fn a_conditional_and_a_logical_operand_narrow_by_a_field_as_an_if_does() {
    clean(Kinds::Two, "rule: <text> = x.Kind == \"LegalHold\" ? x.Rule : \"\"");
    clean(Kinds::Two, "f: <text> = x.Kind == \"LegalHold\" ? \"\" : x.From");
    clean(Kinds::Two, "f: <text> = x.Kind != \"LegalHold\" ? x.From : x.Rule");
    clean(Kinds::Two, "held = x.Kind == \"LegalHold\" && x.Rule == \"R-1\"");
    clean(Kinds::Two, "moved = x.Kind == \"LegalHold\" || x.From == \"Open\"");
    clean(Kinds::Two, "if (x.Kind == \"LegalHold\" && x.Rule == \"R-1\") {\n  fail(\"held\")\n}");
    // The arm still reads only what it may be.
    assert_eq!(codes(&on_both(Kinds::Two, "rule = x.Kind == \"LegalHold\" ? x.From : \"\"")), [MEMBER_ONLY]);
}

/// 0.17.1 refuses a written text compared (`==`, `!=`, an ordering) with a
/// value that is one of several closed sets of choices, none of which
/// admits it, as one set of choices always was. Each shape it reaches:

#[test]
fn a_text_compared_with_a_field_of_one_of_several_records_no_member_holds_is_refused() {
    for test in ["x.Kind == \"Nope\"", "x.Kind != \"Nope\"", "\"Nope\" == x.Kind", "x.Kind < \"Nope\""] {
        let found = on_both(Kinds::Two, &format!("if ({test}) {{\n  fail(\"x\")\n}}"));
        assert_eq!(codes(&found), ["MOV_ENUM_UNKNOWN_VALUE"], "{test}: {found:#?}");
    }
}

#[test]
fn a_text_compared_with_a_copy_of_that_field_is_refused() {
    let found = on_both(Kinds::Two, "k = x.Kind\nif (k == \"Nope\") {\n  fail(\"x\")\n}");
    assert_eq!(codes(&found), ["MOV_ENUM_UNKNOWN_VALUE"], "{found:#?}");
}

#[test]
fn a_text_compared_with_a_conditional_over_two_choice_sets_is_refused() {
    let found = errors("type TA = <\"A\" | \"B\">\ntype TC = <\"C\">\nfunction g(c: <boolean>, a: <TA>, b: <TC>) {\n  if ((c ? a : b) == \"Z\") {\n    fail(\"x\")\n  }\n  if ((c ? a : b) == \"C\") {\n    fail(\"x\")\n  }\n  return 1\n}\n");
    assert_eq!(codes(&found), ["MOV_ENUM_UNKNOWN_VALUE"], "{found:#?}");
}

/// The comparison cannot be true where an earlier test narrowed the value,
/// and the message says that test is why.
#[test]
fn a_text_compared_with_a_field_an_earlier_test_narrowed_is_refused_naming_the_test() {
    let found = on_both(Kinds::Two, "if (x.Kind != \"LegalHold\") {\n  return 0\n}\nif (x.Kind == \"InvalidTransition\") {\n  return 1\n}");
    assert_eq!(codes(&found), ["MOV_ENUM_UNKNOWN_VALUE"], "{found:#?}");
    assert_eq!(
        found[0].1,
        "\"InvalidTransition\" can't be x.Kind here — an earlier test narrowed 'x' to LegalHold, whose Kind is \"LegalHold\", so this comparison is always false. Remove it, or make it before that test"
    );
    // Inside the arm of the test, and in a later arm, alike.
    for body in ["if (x.Kind == \"LegalHold\") {\n  if (x.Kind == \"InvalidTransition\") {\n    return 1\n  }\n}", "if (x.Kind == \"LegalHold\") {\n  return 1\n} else if (x.Kind == \"LegalHold\") {\n  return 2\n}"] {
        let found = on_both(Kinds::Two, body);
        assert_eq!(codes(&found), ["MOV_ENUM_UNKNOWN_VALUE"], "{body}: {found:#?}");
        assert!(found[0].1.contains("an earlier test narrowed 'x' to"), "{body}: {found:#?}");
    }
    // A text the value as declared cannot hold either is said as before.
    let found = on_both(Kinds::Two, "if (x.Kind == \"LegalHold\") {\n  if (x.Kind == \"Nope\") {\n    return 1\n  }\n}");
    assert!(found[0].1.starts_with("\"Nope\" isn't a value of"), "{found:#?}");
}
