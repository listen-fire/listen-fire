//! A `link` (and an `unlink`) joins two records the run wrote or matched,
//! along an edge the from side's type declares, to a record of the type the
//! edge lands on. The engine stops every run that breaks one of these, so
//! the checker refuses the program first: a record the run only read
//! (MOV_LINK_READ_RECORD), and an edge judged by the rule a write through
//! it is judged by (MOV_LINKED_UNKNOWN_EDGE, MOV_WRITE_READ_ONLY_EDGE), its
//! to side by the type the edge lands on (MOV_LINKED_TYPE_MISMATCH).

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

/// A `Deal` joins other deals along `Peers` (written and linked), `Rivals`
/// (declared not writable), `Owners` (written only: not linkable) and
/// `Sealed` (neither); its notes along `Notes`; and either along `Parties`,
/// which lands on the union `party`.
const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Deal":{"properties":{"Name":"text","Stage":"text"},"edges":{
      "Peers":{"target":"Deal","writable":true},
      "Rivals":{"target":"Deal","writable":false},
      "Owners":{"target":"Deal","writable":true,"linkable":false},
      "Sealed":{"target":"Deal","linkable":false},
      "Notes":{"target":"Note","writable":true},
      "Parties":{"target":"party","writable":true}}},
    "Note":{"properties":{"Text":"text"},"edges":{}}},
  "unions":{"party":["Deal","Note"]},
  "collections":{"Deals":{"target":"Deal","listenable":true,"delivery":"connection"},"Notes":{"target":"Note"}},
  "supportsInPlaceUpdate":true,
  "writableRoots":{
    "Deal":{"fields":{"Name":"text","Stage":"text"},"requiredFields":[],"resultShape":{"Name":"text"}},
    "Note":{"fields":{"Text":"text"},"requiredFields":[],"resultShape":{"Text":"text"}}}}}}},
  "credentials":{},"plugins":{}}"#;

const PRELUDE: &str = "import { crm as m } from adapters\ncrm = connect m\n";

fn errors_in(program: &str) -> Vec<Diagnostic> {
    let source = format!("{PRELUDE}{program}");
    check_source(&source, &CatalogSnapshot::load(CRM).unwrap(), options())
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity.is_none())
        .collect()
}

/// `body` in a function with two deals and a note the run wrote: `a`, `b`, `n`.
fn errors_of(body: &str) -> Vec<Diagnostic> {
    errors_in(&format!(
        "function f() {{\n  a = write crm-[:Deals]-> {{ Name: \"a\" }}\n  b = write crm-[:Deals]-> {{ Name: \"b\" }}\n  n = write crm-[:Notes]-> {{ Text: \"t\" }}\n{body}\n}}\n"
    ))
}

/// `body` in the function a listen fires with each deal that arrives
/// (`deal`), beside a deal the run wrote (`other`).
fn errors_listened(body: &str) -> Vec<Diagnostic> {
    errors_in(&format!(
        "function f(deal: <crm-[:Deals]->>) {{\n  other = write crm-[:Deals]-> {{ Name: \"o\" }}\n{body}\n}}\nlisten to crm-[:Deals]-> fire f\n"
    ))
}

fn codes(found: &[Diagnostic]) -> Vec<&str> {
    found.iter().map(|d| d.code.as_str()).collect()
}

fn only(found: &[Diagnostic], code: &str) -> String {
    assert_eq!(codes(found), [code], "{found:#?}");
    found[0].message.clone()
}

// 1. A record the run read, not wrote.

#[test]
fn a_link_from_the_record_a_listen_hands_is_refused_with_the_write_that_does_the_job() {
    let message = only(&errors_listened("  link deal -[:Peers]-> other"), "MOV_LINK_READ_RECORD");
    assert!(message.contains("'deal'"), "{message}");
    assert!(message.contains("write deal-[:Peers]-> {"), "{message}");
}

#[test]
fn a_link_to_the_record_a_listen_hands_is_refused() {
    let message = only(&errors_listened("  link other -[:Peers]-> deal"), "MOV_LINK_READ_RECORD");
    assert!(message.contains("'deal'"), "{message}");
}

#[test]
fn a_link_from_the_record_a_listen_block_hands_is_refused() {
    let found = errors_in("listen to crm-[deal:Deals]-> fire g {\n  other = write crm-[:Deals]-> { Name: \"o\" }\n  link deal -[:Peers]-> other\n}\n");
    only(&found, "MOV_LINK_READ_RECORD");
}

#[test]
fn a_link_to_a_walks_alias_is_refused() {
    let found = errors_of("  crm-[p:Deals]-> {\n    link a -[:Peers]-> p\n  }");
    let message = only(&found, "MOV_LINK_READ_RECORD");
    assert!(message.contains("'p'"), "{message}");
}

#[test]
fn an_unlink_from_the_record_a_listen_hands_is_refused() {
    only(&errors_listened("  unlink deal -[:Peers]-> other"), "MOV_LINK_READ_RECORD");
}

#[test]
fn a_link_between_two_records_the_run_wrote_checks_clean() {
    assert_eq!(codes(&errors_of("  link a -[:Peers]-> b\n  unlink a -[:Peers]-> b")), Vec::<&str>::new());
}

#[test]
fn a_helper_no_listen_fires_may_link_the_record_it_is_given() {
    // Called with a record the run wrote, the link runs.
    let found = errors_in(
        "function joined(d: <crm-[:Deals]->>) {\n  n = write crm-[:Notes]-> { Text: \"t\" }\n  link d -[:Notes]-> n\n}\nfunction f() {\n  d = write crm-[:Deals]-> { Name: \"a\" }\n  joined(d)\n}\n",
    );
    assert_eq!(codes(&found), Vec::<&str>::new());
}

#[test]
fn the_write_the_refusal_names_checks_clean() {
    assert_eq!(codes(&errors_listened("  n = write deal-[:Peers]-> { Name: \"p\" }")), Vec::<&str>::new());
}

// 2. An edge judged as a write through it is judged.

#[test]
fn a_link_over_an_edge_the_type_does_not_declare_is_refused_as_a_write_is() {
    let written = errors_of("  write a-[:Nope]-> { Name: \"x\" }");
    assert_eq!(codes(&written), ["MOV_LINKED_UNKNOWN_EDGE"], "{written:#?}");
    let message = only(&errors_of("  link a -[:Nope]-> b"), "MOV_LINKED_UNKNOWN_EDGE");
    assert!(message.contains("Peers"), "{message}");
    only(&errors_of("  unlink a -[:Nope]-> b"), "MOV_LINKED_UNKNOWN_EDGE");
}

#[test]
fn a_link_to_a_record_of_another_type_than_the_edge_lands_on_is_refused() {
    let message = only(&errors_of("  link a -[:Notes]-> b"), "MOV_LINKED_TYPE_MISMATCH");
    assert!(message.contains("'b'"), "{message}");
    only(&errors_of("  unlink a -[:Notes]-> b"), "MOV_LINKED_TYPE_MISMATCH");
}

#[test]
fn a_link_to_a_member_of_the_union_the_edge_lands_on_checks_clean() {
    assert_eq!(codes(&errors_of("  link a -[:Parties]-> b\n  link a -[:Parties]-> n")), Vec::<&str>::new());
}

#[test]
fn a_link_over_an_edge_declared_not_writable_is_refused_as_a_write_is() {
    let written = errors_of("  write a-[:Rivals]-> { Name: \"x\" }");
    assert_eq!(codes(&written), ["MOV_WRITE_READ_ONLY_EDGE"], "{written:#?}");
    only(&errors_of("  link a -[:Rivals]-> b"), "MOV_WRITE_READ_ONLY_EDGE");
    only(&errors_of("  unlink a -[:Rivals]-> b"), "MOV_WRITE_READ_ONLY_EDGE");
}

#[test]
fn an_edge_written_only_is_refused_with_the_advice_to_write_through_it() {
    let message = only(&errors_of("  link a -[:Owners]-> b"), "MOV_LINK_UNSUPPORTED_EDGE");
    assert!(message.contains("write a-[:Owners]-> {"), "{message}");
}

#[test]
fn an_edge_neither_written_nor_linked_is_refused_without_that_advice() {
    let message = only(&errors_of("  link a -[:Sealed]-> b"), "MOV_LINK_UNSUPPORTED_EDGE");
    assert!(!message.contains("write a-[:Sealed]->"), "{message}");
    assert!(message.contains("cannot be changed from a program"), "{message}");
}
