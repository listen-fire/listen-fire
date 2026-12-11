//! 0.17.1: a write may end with `else (why) { … }`, run when the system
//! refused the write with a kind the record type declares. The checker
//! refuses a handler that can never run (no refusal declared, a graph the
//! run built), one on a write passed straight into a call, and one whose
//! record may be one of several types; it types `why` as one record of the
//! declared kinds; and a bound write whose handler may finish may be absent.
//! Each refusal is said once, and its remedy checks clean.

#[path = "support/places.rs"]
mod places;
use movement_parser::catalog::types::CatalogSnapshot;
use places::*;

const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Deal":{"properties":{"Name":"text","Stage":"text"},"edges":{"Notes":{"target":"Note","writable":true},"Memo":{"target":"Note","writable":true}}},
    "Lead":{"properties":{"Name":"text","Stage":"text"},"edges":{"Notes":{"target":"Note","writable":true},"Memo":{"target":"Remark","writable":true}}},
    "Note":{"properties":{"Text":"text"},"edges":{}},
    "Remark":{"properties":{"Text":"text"},"edges":{}},
    "Company":{"properties":{"Name":"text"},"edges":{}}},
  "collections":{"Deals":{"target":"Deal"},"Leads":{"target":"Lead"},"Notes":{"target":"Note"},"Companies":{"target":"Company"}},
  "supportsInPlaceUpdate":true,
  "writableRoots":{
    "Deal":{"fields":{"Name":"text","Stage":"text"},"requiredFields":[],"resultShape":{"Name":"text"}},
    "Lead":{"fields":{"Name":"text","Stage":"text"},"requiredFields":[],"resultShape":{"Name":"text"}},
    "Note":{"fields":{"Text":"text"},"requiredFields":[],"resultShape":{"Text":"text"}},
    "Remark":{"fields":{"Text":"text"},"requiredFields":[],"resultShape":{"Text":"text"}},
    "Company":{"fields":{"Name":"text"},"requiredFields":[],"resultShape":{"Name":"text"}}},
  "refusals":{
    "Deal":[
      {"kind":"LegalHold","description":"A legal rule blocks this change.","fields":{"Rule":"text","Until":"date","Shared":"text","Holds":{"kind":"list","of":"text"}}},
      {"kind":"InvalidTransition","fields":{"From":"text","To":"text","Shared":"text"}}],
    "Lead":[{"kind":"Duplicate","fields":{}}],
    "Note":[{"kind":"TooLong","fields":{"Limit":"number"}}]}}}}},
  "credentials":{},"plugins":{}}"#;

const PRELUDE: &str = "import { crm as m } from adapters\ncrm = connect m\n";

fn errors_in(functions: &str) -> Vec<Diagnostic> {
    let source = format!("{PRELUDE}{functions}");
    check_source(&source, &CatalogSnapshot::load(CRM).unwrap(), options())
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity.is_none())
        .collect()
}

/// `body` in a function holding a deal `d` and a text `t`.
fn errors_of(body: &str) -> Vec<Diagnostic> {
    errors_in(&format!("function f(deal: <crm-[:Deal]->>, t: <text>) {{\n{body}\n  return 1\n}}\n"))
}

fn said(found: &[Diagnostic]) -> Vec<(&str, &str)> {
    found.iter().map(|d| (d.code.as_str(), d.message.as_str())).collect()
}

fn clean(body: &str) {
    let found = errors_of(body);
    assert!(found.is_empty(), "{body}\n{found:#?}");
}

fn one(body: &str, code: &str) -> Diagnostic {
    let found = errors_of(body);
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), [code], "{body}\n{found:#?}");
    found.into_iter().next().unwrap()
}

#[test]
fn a_handler_on_a_type_with_refusals_checks_clean() {
    clean("  write deal { Stage: \"Closed\" } else (why) {\n    fail(why.Message)\n  }");
    clean("  d = write deal { Stage: \"Closed\" } else (why) { fail(why.Message) }\n  n = d.Name");
    clean("  write crm-[:Deals]-> { Name: t } else (why) { fail(why.Message) }");
}

#[test]
fn why_has_kind_message_and_the_declared_fields() {
    clean(
        "  write deal { Stage: \"Closed\" } else (why) {\n    if (why.Kind == \"LegalHold\") {\n      write crm-[:Notes]-> { Text: why.Rule ?? \"not stated\" }\n    } else {\n      fail(\"deal not closed: ${why.Message}\")\n    }\n  }",
    );
    clean("  write deal { Stage: \"Closed\" } else (why) {\n    from: <text | null> = why.From\n    due: <date | null> = why.Until\n    k: <text> = why.Kind\n  }");
}

#[test]
fn a_field_every_kind_declares_is_never_absent() {
    clean("  write deal { Stage: \"Closed\" } else (why) {\n    s: <text> = why.Shared\n    write crm-[:Notes]-> { Text: why.Shared }\n  }");
}

#[test]
fn a_list_field_is_never_absent() {
    clean("  write deal { Stage: \"Closed\" } else (why) {\n    holds: <text[]> = why.Holds\n  }");
}

#[test]
fn a_field_some_kind_declares_may_be_absent() {
    let refused = one("  write deal { Stage: \"Closed\" } else (why) {\n    r: <text> = why.Rule\n  }", "MOV_BINDING_TYPE");
    assert!(refused.message.contains("may be absent"), "{refused:#?}");
    clean("  write deal { Stage: \"Closed\" } else (why) {\n    r: <text> = why.Rule ?? \"x\"\n  }");
}

#[test]
fn comparing_kind_with_an_undeclared_kind_is_refused_as_an_option_is() {
    let refused = one("  write deal { Stage: \"Closed\" } else (why) {\n    if (why.Kind == \"Frozen\") { fail(\"frozen\") }\n  }", "MOV_ENUM_UNKNOWN_VALUE");
    assert!(refused.message.contains("Frozen"), "{refused:#?}");
    clean("  write deal { Stage: \"Closed\" } else (why) {\n    if (why.Kind == \"InvalidTransition\") { fail(\"no\") }\n  }");
}

#[test]
fn a_handler_on_a_type_without_refusals_is_refused() {
    let body = "  write crm-[:Companies]-> { Name: t } else (why) { fail(why.Message) }";
    let found = errors_of(body);
    assert_eq!(
        said(&found),
        [("MOV_WRITE_REFUSAL_UNDECLARED", "`Company` declares no refusal, so this handler can never run; remove `else (why) { … }`")],
        "{found:#?}"
    );
    clean("  write crm-[:Companies]-> { Name: t }");
    // Bound, its handler always leaving: the refusal alone.
    one("  c = write crm-[:Companies]-> { Name: t } else (why) { fail(why.Message) }\n  n = c.Name", "MOV_WRITE_REFUSAL_UNDECLARED");
}

#[test]
fn a_handler_on_a_write_into_the_runs_own_graph_is_refused() {
    let program = |write: &str| format!("node Pick {{\n  name: <text>\n}}\nfunction f() {{\n  g = node {{ picks: <Pick> order by arrival }}\n  {write}\n}}\n");
    let found = errors_in(&program("write g-[:picks]-> { name: \"Acme\" } else (why) { fail(why.Message) }"));
    assert_eq!(said(&found), [("MOV_WRITE_REFUSAL_UNDECLARED", "a graph this run built declares no refusal, so this handler can never run; remove `else (why) { … }`")], "{found:#?}");
    let found = errors_in(&program("write g-[:picks]-> { name: \"Acme\" }"));
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn a_handler_on_a_write_passed_into_a_call_is_refused() {
    let call = |arg: &str| format!("function keep(n: <crm-[:Note]->>) {{\n  return 1\n}}\nfunction f(t: <text>) {{\n  {arg}\n  return 1\n}}\n");
    let found = errors_in(&call("keep(write crm-[:Notes]-> { Text: t } else (why) { fail(why.Message) })"));
    assert_eq!(said(&found), [("MOV_WRITE_REFUSAL_IN_CALL", "bind the write first: `d = write … else (why) { … }`, then pass `d`")], "{found:#?}");
    let found = errors_in(&call("d = write crm-[:Notes]-> { Text: t } else (why) { fail(why.Message) }\n  keep(d)"));
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn a_handler_on_a_record_of_several_types_is_refused() {
    let either = |body: &str| {
        errors_in(&format!(
            "function f(k: <number>) {{\n  r = k > 1 ? only(crm-[:Deals]->) : only(crm-[:Leads]->)\n  if (r == null) {{ return 0 }}\n{body}\n  return 1\n}}\n"
        ))
    };
    let found = either("  write r { Stage: \"Closed\" } else (why) { fail(why.Message) }");
    assert_eq!(said(&found), [("MOV_WRITE_REFUSAL_TYPE_UNKNOWN", "the record may be `Deal` or `Lead`; narrow it with `is` before writing")], "{found:#?}");
    let found = either("  if (r is <crm-[:Deal]->>) {\n    write r { Stage: \"Closed\" } else (why) { fail(why.Message) }\n  }");
    assert!(found.is_empty(), "{found:#?}");
    let found = either("  write r { Stage: \"Closed\" }");
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn why_is_not_seen_after_the_handler() {
    one("  write deal { Stage: \"Closed\" } else (why) { fail(why.Message) }\n  said = why.Message", "MOV_NAME_UNRESOLVED");
}

#[test]
fn why_may_not_hide_a_name() {
    one("  write deal { Stage: \"Closed\" } else (t) { fail(t.Message) }", "MOV_SHADOWED_NAME");
}

#[test]
fn a_bound_write_whose_handler_always_leaves_is_the_record() {
    clean("  d = write deal { Stage: \"Closed\" } else (why) { fail(\"x\") }\n  n: <text> = d.Name");
    clean("  d = write deal { Stage: \"Closed\" } else (why) {\n    if (why.Kind == \"LegalHold\") { return 0 } else { fail(\"x\") }\n  }\n  n: <text> = d.Name");
}

#[test]
fn a_bound_write_whose_handler_falls_through_may_be_absent() {
    let body = |read: &str| format!("  d = write deal {{ Stage: \"Closed\" }} else (why) {{\n    write crm-[:Notes]-> {{ Text: why.Message }}\n  }}\n  {read}");
    let found = errors_of(&body("n = d.Name"));
    assert_eq!(found.len(), 1, "{found:#?}");
    let found_code = found[0].code.clone();
    // The code a record that may be absent draws today, the answer of `only(…)`.
    let only = errors_of("  d = only(crm-[:Deals]->)\n  n = d.Name");
    assert_eq!(only.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), [found_code.as_str()], "{only:#?}");
    clean(&body("n = d?.Name ?? \"\""));
}

#[test]
fn a_handler_may_write_and_wait() {
    clean("  write deal { Stage: \"Closed\" } else (why) {\n    write crm-[:Notes]-> { Text: why.Message }\n    await sleep(1h)\n    write deal { Stage: \"Lost\" }\n  }");
}

#[test]
fn a_handler_inside_a_map_closure_checks_clean() {
    clean("  ds = List.from(crm-[:Deals]->)\n  xs = map(ds, (x) => {\n    write x { Stage: \"Closed\" } else (why) { }\n    return 1\n  })");
}

#[test]
fn a_handler_on_an_update_in_place_and_on_a_write_with_two_parents_checks_clean() {
    clean("  write deal { Stage: \"Closed\" } else (why) { fail(why.Message) }");
    let found = errors_in(
        "function f(deal: <crm-[:Deal]->>, lead: <crm-[:Lead]->>) {\n  write (deal-[:Notes]->, lead-[:Notes]->) { Text: \"x\" } else (why) {\n    n: <number | null> = why.Limit\n  }\n  return 1\n}\n",
    );
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn a_return_inside_a_handler_is_the_function_returning() {
    let found = errors_in("function f(deal: <crm-[:Deal]->>) {\n  write deal { Stage: \"Closed\" } else (why) { return why.Message }\n  return \"done\"\n}\n");
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn one_fault_in_the_target_is_said_once_with_or_without_a_handler() {
    let found = errors_of("  n = deal-[:Nothing]->\n  write n { Text: \"x\" }");
    let without: Vec<&str> = found.iter().map(|d| d.code.as_str()).collect();
    let found = errors_of("  n = deal-[:Nothing]->\n  write n { Text: \"x\" } else (why) { fail(\"x\") }");
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), without, "{found:#?}");
    assert_eq!(without.len(), 1, "{without:?}");
    // A value the checker cannot type is accepted by a write rule, so by its handler.
    clean("  x = [deal]\n  write x { Stage: \"c\" }");
    clean("  x = [deal]\n  write x { Stage: \"c\" } else (why) { fail(\"x\") }");
}

#[test]
fn a_create_whose_record_may_be_one_of_several_types_names_a_remedy_that_fits_a_create() {
    let either = |body: &str| {
        errors_in(&format!(
            "function f(k: <number>) {{\n  r = k > 1 ? only(crm-[:Deals]->) : only(crm-[:Leads]->)\n  if (r == null) {{ return 0 }}\n{body}\n  return 1\n}}\n"
        ))
    };
    let found = either("  write r-[:Memo]-> { Text: \"x\" } else (why) { fail(why.Message) }");
    assert_eq!(said(&found).len(), 1, "{found:#?}");
    assert_eq!(found[0].code, "MOV_WRITE_REFUSAL_TYPE_UNKNOWN");
    assert_eq!(
        found[0].message,
        "the record this write creates may be `Note` or `Remark`, because the record it is written under may be of several types; narrow that record with `is` before writing"
    );
    let found = either("  if (r is <crm-[:Deal]->>) {\n    write r-[:Memo]-> { Text: \"x\" } else (why) { fail(why.Message) }\n  }");
    assert!(found.is_empty(), "{found:#?}");
}
