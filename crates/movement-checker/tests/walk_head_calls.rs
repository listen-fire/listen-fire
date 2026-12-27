//! A walk's WHERE and ORDER BY take a call of the program's own function, or
//! of a plugin, whose effects say it neither waits, writes, links nor fires,
//! and are complete: the walk reads them once per record. Every other call
//! there is refused as one error saying what is true of that function, and
//! naming the form that works for any function.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Deal":{"properties":{"Name":"text","Stage":"text","Amount":"number","Value":"number"},"edges":{
      "Peers":{"target":"Deal","writable":true}}}},
  "collections":{"Deals":{"target":"Deal"}},
  "writableRoots":{"Deal":{"fields":{"Name":"text","Stage":"text"},"requiredFields":[],"resultShape":{"Name":"text"}}}}}}},
  "credentials":{},"plugins":{
    "rank":{"args":["n"],"priced":false,"requiredArgs":["n"],"argTypes":{"n":"number"},"effects":{},"output":{"kind":"value","type":"number"}},
    "guess":{"args":["n"],"priced":false,"requiredArgs":["n"],"argTypes":{"n":"number"},"output":{"kind":"value","type":"number"}}}}"#;

const PRELUDE: &str = "import { crm as m } from adapters\nimport { rank, guess } from plugins\ncrm = connect m\n\nfunction score(d: <crm-[:Deals]->>) {\n  return d.Amount * d.Value\n}\n\n";

fn found_in(program: &str) -> Vec<Diagnostic> {
    let source = format!("{PRELUDE}{program}");
    check_source(&source, &CatalogSnapshot::load(CRM).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

fn errors_in(program: &str) -> Vec<Diagnostic> {
    found_in(program).into_iter().filter(|d| d.severity.is_none()).collect()
}

/// `function go()` walking deals with `head` as its hop's bracket.
fn walking(head: &str) -> String {
    format!("function go() {{\n  xs = crm-[d:Deals {head}]-> {{\n    return d.Name\n  }}\n  return xs\n}}\n")
}

fn codes(found: &[Diagnostic]) -> Vec<&str> {
    found.iter().map(|d| d.code.as_str()).collect()
}

/// The one error, a `MOV_CALL_NESTED`, and its message.
fn refused(program: &str) -> String {
    let found = errors_in(program);
    assert_eq!(codes(&found), ["MOV_CALL_NESTED"], "{program}: {found:#?}");
    let message = found[0].message.clone();
    assert!(message.contains(". Call it in the walk's block instead, returning each record with its answer") && message.ends_with("and sort or filter that list after the walk: `Number.sort(list, (x) => x.s)`, `filter(list, (x) => …)`"), "{message}");
    message
}

#[test]
fn a_function_that_changes_nothing_is_taken_in_a_walks_order_by_and_where() {
    for head in ["ORDER BY score(d) DESC", "WHERE score(d) > 110", "WHERE score(d) > 110 ORDER BY score(d) LIMIT 3"] {
        let found = found_in(&walking(head));
        assert_eq!(codes(&found.iter().filter(|d| d.severity.is_none()).cloned().collect::<Vec<_>>()), Vec::<&str>::new(), "{head}: {found:#?}");
    }
    // The engine applies such a WHERE, as it does arithmetic there.
    let found = found_in(&walking("WHERE score(d) > 110"));
    assert!(found.iter().any(|d| d.code == "MOV_HOP_FILTER_ENGINE"), "{found:#?}");
}

#[test]
fn the_function_may_read_call_another_function_draw_at_random_and_read_the_clock() {
    let program = "function bonus(d: <crm-[:Deals]->>) {\n  peers = d-[p:Peers]-> {\n    return p.Amount\n  }\n  return Number.sum(peers) + Number.random(10)\n}\n\nfunction owed(d: <crm-[:Deals]->>) {\n  return score(d) + bonus(d)\n}\n\n";
    let found = errors_in(&format!("{program}{}", walking("ORDER BY owed(d) DESC")));
    assert_eq!(codes(&found), Vec::<&str>::new(), "{found:#?}");
}

#[test]
fn a_plugin_whose_declared_effects_change_nothing_is_taken() {
    assert_eq!(codes(&errors_in(&walking("ORDER BY rank(d.Amount)"))), Vec::<&str>::new());
}

#[test]
fn the_call_is_typed_as_a_call_is_anywhere() {
    let found = errors_in(&walking("ORDER BY score(d, 2)"));
    assert!(codes(&found).iter().all(|code| *code != "MOV_CALL_NESTED") && !found.is_empty(), "{found:#?}");
    let found = errors_in(&format!("function named(n: <number>) {{\n  return n\n}}\n\n{}", walking("WHERE named(d.Name) > 1")));
    assert!(!found.is_empty() && codes(&found).iter().all(|code| *code != "MOV_CALL_NESTED"), "a text handed to a number: {found:#?}");
    // Judged once, in a walk bound to a name as in a walk with a block.
    for walk in ["xs = crm-[d:Deals WHERE rank(d.Name) > 1]->", "xs = crm-[d:Deals WHERE rank(d.Name) > 1]-> {\n    return d.Name\n  }"] {
        let found = errors_in(&format!("function go() {{\n  {walk}\n  return xs\n}}\n"));
        assert_eq!(codes(&found), ["MOV_CALL_ARG_TYPE"], "{walk}: {found:#?}");
    }
}

#[test]
fn an_order_by_key_with_no_order_is_refused_naming_its_type() {
    let found = errors_in(&format!("function both(d: <crm-[:Deals]->>) {{\n  return [d.Amount, d.Value]\n}}\n\n{}", walking("ORDER BY both(d)")));
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].message.starts_with("ORDER BY on 'Deals' needs one value per record to rank it by"), "{}", found[0].message);
}

#[test]
fn a_function_that_may_wait_is_refused_as_one_that_may_wait() {
    let message = refused(&format!("function later(d: <crm-[:Deals]->>) {{\n  await sleep(1d)\n  return d.Amount\n}}\n\n{}", walking("ORDER BY later(d)")));
    assert!(message.starts_with("'later(…)' may wait ('await'), and a walk's WHERE and ORDER BY are read once per record"), "{message}");
}

#[test]
fn a_function_that_writes_is_refused_naming_the_connection() {
    let message = refused(&format!("function noted(d: <crm-[:Deals]->>) {{\n  write crm-[:Deals]-> {{ Name: d.Name }}\n  return d.Amount\n}}\n\n{}", walking("ORDER BY noted(d)")));
    assert!(message.starts_with("'noted(…)' writes to crm, and a walk's WHERE and ORDER BY are read once per record, so only a function that changes nothing is taken there."), "{message}");
}

#[test]
fn a_function_that_links_is_refused_naming_the_connection() {
    let message = refused(&format!("function paired(d: <crm-[:Deals]->>) {{\n  link d -[:Peers]-> d\n  return d.Amount\n}}\n\n{}", walking("WHERE paired(d) > 1")));
    assert!(message.starts_with("'paired(…)' links records on crm, and a walk's WHERE and ORDER BY are read once per record"), "{message}");
}

#[test]
fn a_function_that_fires_is_refused_naming_what_it_starts() {
    let message = refused(&format!("function later(n: <number>) {{\n  return n\n}}\n\nfunction started(d: <crm-[:Deals]->>) {{\n  fire later(d.Amount)\n  return d.Amount\n}}\n\n{}", walking("ORDER BY started(d)")));
    assert!(message.starts_with("'started(…)' starts 'later' as a run of its own, and a walk's WHERE and ORDER BY are read once per record"), "{message}");
}

#[test]
fn a_function_whose_effects_are_not_known_is_refused_naming_the_call_it_cannot_follow() {
    let message = refused(&format!("function guessed(d: <crm-[:Deals]->>) {{\n  g = guess(d.Amount)\n  return g\n}}\n\n{}", walking("ORDER BY guessed(d)")));
    assert!(message.starts_with("'guessed(…)' calls 'guess(…)', and the check cannot follow that call to see what it does"), "{message}");
}

#[test]
fn a_plugin_that_declares_no_effects_is_refused_as_one_not_known() {
    let found = errors_in(&walking("ORDER BY guess(d.Amount)"));
    assert_eq!(codes(&found), ["MOV_CALL_NESTED"], "{found:#?}");
    assert!(found[0].message.starts_with("'guess(…)' may do more than the check can see"), "{}", found[0].message);
}

/// The check judges such a call once its one walk is over: every finding of
/// the program is said once, in the walk's order, with the call's after them.
#[test]
fn each_finding_of_a_program_with_such_a_call_is_said_once() {
    let program = format!(
        "function noted(d: <crm-[:Deals]->>) {{\n  write crm-[:Deals]-> {{ Name: d.Name }}\n  return d.Amount\n}}\n\nfunction early() {{\n  return missing_one\n}}\n\n{}\nfunction late() {{\n  return missing_two\n}}\n",
        walking("WHERE score(d) > 1 ORDER BY noted(d)")
    );
    let found = errors_in(&program);
    let said: Vec<(&str, usize)> = found.iter().map(|d| (d.code.as_str(), d.span.start.line)).collect();
    assert_eq!(said, [("MOV_NAME_UNRESOLVED", 15), ("MOV_NAME_UNRESOLVED", 26), ("MOV_CALL_NESTED", 19)], "{found:#?}");
}
