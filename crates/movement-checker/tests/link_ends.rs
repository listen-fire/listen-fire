//! A `link` (and an `unlink`) joins one record to one record of one
//! connection, however the run came to hold each: one it wrote, one a listen
//! hands its function, a walk's alias, a variable that holds one record, as
//! `write x { … }` and `delete x` take theirs. An end that is a list or a
//! value is refused (MOV_LINK_END_NOT_RECORD), an end that may be absent is
//! refused until tested (MOV_ABSENT_REQUIRED), and a record of another
//! connection is the wrong type (MOV_LINKED_TYPE_MISMATCH). The edge is
//! judged by the rule a write through it is judged by
//! (MOV_LINKED_UNKNOWN_EDGE, MOV_WRITE_READ_ONLY_EDGE), its to side by the
//! type the edge lands on (MOV_LINKED_TYPE_MISMATCH).

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

/// A `Deal` joins other deals along `Peers` (written and linked), `Rivals`
/// (declared not writable), `Owners` (written only: not linkable) and
/// `Sealed` (neither); its notes along `Notes`, which announces each new
/// note; either along `Parties`, which lands on the union `party`; and
/// people along `Owner` (many), `Lead` (exactly one) and `Home` (one or
/// none). A `Person` joins people along `Peers`.
const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Deal":{"properties":{"Name":"text","Stage":"text","OwnerEmail":"text"},"edges":{
      "Peers":{"target":"Deal","writable":true},
      "Rivals":{"target":"Deal","writable":false},
      "Owners":{"target":"Deal","writable":true,"linkable":false},
      "Sealed":{"target":"Deal","linkable":false},
      "Notes":{"target":"Note","writable":true,"listenable":true},
      "Parties":{"target":"party","writable":true},
      "Owner":{"target":"Person","writable":true},
      "Lead":{"target":"Person","writable":true,"holds":"one"},
      "Home":{"target":"Person","writable":true,"holds":"oneOrZero"}}},
    "Note":{"properties":{"Text":"text"},"edges":{}},
    "Person":{"properties":{"Name":"text","Email":"text"},"edges":{
      "Peers":{"target":"Person","writable":true}}}},
  "unions":{"party":["Deal","Note"]},
  "collections":{"Deals":{"target":"Deal","listenable":true,"delivery":"connection"},"Notes":{"target":"Note"},"People":{"target":"Person"}},
  "supportsInPlaceUpdate":true,
  "writableRoots":{
    "Deal":{"fields":{"Name":"text","Stage":"text"},"requiredFields":[],"resultShape":{"Name":"text"}},
    "Note":{"fields":{"Text":"text"},"requiredFields":[],"resultShape":{"Text":"text"}},
    "Person":{"fields":{"Name":"text","Email":"text"},"requiredFields":[],"resultShape":{"Name":"text"}}}}}}},
  "credentials":{},"plugins":{}}"#;

const PRELUDE: &str = "import { crm as m } from adapters\ncrm = connect m\nother_crm = connect m\n";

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
/// (`deal`), beside a deal (`other`) and a person (`person`) the run wrote.
fn errors_listened(body: &str) -> Vec<Diagnostic> {
    errors_in(&format!(
        "function f(deal: <crm-[:Deals]->>) {{\n  other = write crm-[:Deals]-> {{ Name: \"o\" }}\n  person = write crm-[:People]-> {{ Name: \"p\" }}\n{body}\n}}\nlisten to crm-[:Deals]-> fire f\n"
    ))
}

/// `body` (holding `VERB` where the statement goes) as a link and as an
/// unlink, each in the listened function.
fn both_verbs(body: &str) -> [Vec<Diagnostic>; 2] {
    ["link", "unlink"].map(|verb| errors_listened(&body.replace("VERB", verb)))
}

fn codes(found: &[Diagnostic]) -> Vec<&str> {
    found.iter().map(|d| d.code.as_str()).collect()
}

fn only(found: &[Diagnostic], code: &str) -> String {
    assert_eq!(codes(found), [code], "{found:#?}");
    found[0].message.clone()
}

fn clean(found: &[Diagnostic]) {
    assert_eq!(codes(found), Vec::<&str>::new(), "{found:#?}");
}

// 1. A record the run read is linked as one it wrote.

#[test]
fn a_link_from_the_record_a_listen_hands_checks_clean() {
    clean(&errors_listened("  link deal -[:Peers]-> other"));
    clean(&errors_listened("  link deal -[:Owner]-> person"));
}

#[test]
fn a_link_to_the_record_a_listen_hands_checks_clean() {
    clean(&errors_listened("  link other -[:Peers]-> deal"));
}

#[test]
fn a_link_from_the_record_a_listen_block_hands_checks_clean() {
    clean(&errors_in("listen to crm-[deal:Deals]-> fire g {\n  other = write crm-[:Deals]-> { Name: \"o\" }\n  link deal -[:Peers]-> other\n}\n"));
}

#[test]
fn a_link_to_a_walks_alias_checks_clean() {
    clean(&errors_of("  crm-[p:Deals]-> {\n    link a -[:Peers]-> p\n  }"));
}

#[test]
fn an_unlink_from_the_record_a_listen_hands_checks_clean() {
    clean(&errors_listened("  unlink deal -[:Peers]-> other"));
}

#[test]
fn a_link_between_two_records_the_run_wrote_checks_clean() {
    clean(&errors_of("  link a -[:Peers]-> b\n  unlink a -[:Peers]-> b"));
}

#[test]
fn a_helper_no_listen_fires_may_link_the_record_it_is_given() {
    let found = errors_in(
        "function joined(d: <crm-[:Deals]->>) {\n  n = write crm-[:Notes]-> { Text: \"t\" }\n  link d -[:Notes]-> n\n}\nfunction f() {\n  d = write crm-[:Deals]-> { Name: \"a\" }\n  joined(d)\n}\n",
    );
    clean(&found);
}

// 2. The plan's table, each row for `link` and `unlink`.

#[test]
fn the_listens_record_linked_to_a_walks_alias_checks_clean() {
    for found in both_verbs("  crm-[p:People WHERE p.Email == deal.OwnerEmail]-> {\n    VERB deal -[:Owner]-> p\n  }") {
        clean(&found);
    }
}

#[test]
fn a_tested_only_of_a_walk_checks_clean() {
    for found in both_verbs("  p = only(crm-[x:People WHERE x.Email == deal.OwnerEmail]->)\n  if (p != null) {\n    VERB deal -[:Owner]-> p\n  }") {
        clean(&found);
    }
}

#[test]
fn an_untested_only_of_a_walk_is_refused_until_tested() {
    for found in both_verbs("  p = only(crm-[x:People WHERE x.Email == deal.OwnerEmail]->)\n  VERB deal -[:Owner]-> p") {
        only(&found, "MOV_ABSENT_REQUIRED");
    }
}

#[test]
fn a_walk_over_an_edge_that_holds_exactly_one_checks_clean() {
    for found in both_verbs("  o = deal-[:Lead]->\n  VERB o -[:Peers]-> person") {
        clean(&found);
    }
}

#[test]
fn a_walk_over_an_edge_that_holds_one_or_none_is_refused_until_tested() {
    for found in both_verbs("  h = deal-[:Home]->\n  VERB deal -[:Owner]-> h") {
        only(&found, "MOV_ABSENT_REQUIRED");
    }
}

#[test]
fn a_walk_over_many_is_refused_with_the_block_that_links_each() {
    for found in both_verbs("  ps = crm-[:People]->\n  VERB deal -[:Owner]-> ps") {
        let message = only(&found, "MOV_LINK_END_NOT_RECORD");
        assert!(message.contains("'ps' is a list of"), "{message}");
        assert!(message.contains("joins one record to one record"), "{message}");
        assert!(message.contains("crm-[p:People]-> {"), "{message}");
    }
    let message = only(&errors_listened("  ps = crm-[:People]->\n  link ps -[:Peers]-> person"), "MOV_LINK_END_NOT_RECORD");
    assert!(message.contains("'ps' is a list of"), "{message}");
}

#[test]
fn a_record_held_in_a_variable_is_taken_wherever_a_write_takes_it() {
    for found in both_verbs("  crm-[p:People]-> {\n    o = p\n    VERB deal -[:Owner]-> o\n  }") {
        clean(&found);
    }
    clean(&errors_listened("  crm-[p:People]-> {\n    o = p\n    write o { Name: \"x\" }\n  }"));
}

#[test]
fn a_record_carried_across_a_wait_checks_clean() {
    for found in both_verbs(
        "  p = only(crm-[x:People WHERE x.Email == deal.OwnerEmail]->)\n  w = await new deal-[:Notes]->\n  if (p != null) {\n    VERB deal -[:Owner]-> p\n  }",
    ) {
        clean(&found);
    }
}

#[test]
fn a_record_handed_to_a_fired_function_checks_clean() {
    for verb in ["link", "unlink"] {
        let found = errors_in(&format!(
            "function g(d: <crm-[:Deals]->>) {{\n  person = write crm-[:People]-> {{ Name: \"p\" }}\n  {verb} d -[:Owner]-> person\n}}\nfunction f(deal: <crm-[:Deals]->>) {{\n  fire g(deal)\n}}\nlisten to crm-[:Deals]-> fire f\n"
        ));
        clean(&found);
    }
}

#[test]
fn a_value_at_an_end_is_refused() {
    for found in both_verbs("  n = deal.Name\n  VERB deal -[:Owner]-> n") {
        let message = only(&found, "MOV_LINK_END_NOT_RECORD");
        assert!(message.contains("'n' is text; a link joins two records"), "{message}");
    }
    let message = only(&errors_listened("  n = deal.Name\n  link n -[:Owner]-> person"), "MOV_LINK_END_NOT_RECORD");
    assert!(message.contains("'n' is text"), "{message}");
}

#[test]
fn a_record_of_another_connection_is_refused_as_the_wrong_type() {
    for found in both_verbs("  q = only(other_crm-[x:People WHERE x.Email == deal.OwnerEmail]->)\n  if (q != null) {\n    VERB deal -[:Owner]-> q\n  }") {
        let message = only(&found, "MOV_LINKED_TYPE_MISMATCH");
        assert!(message.contains("'-[:Owner]->' off 'deal' lands on"), "{message}");
        assert!(message.contains("'q' is"), "{message}");
        assert!(message.contains("other_crm"), "{message}");
    }
}

// 3. An edge judged as a write through it is judged.

#[test]
fn a_link_over_an_edge_the_type_does_not_declare_is_refused_as_a_write_is() {
    let written = errors_of("  write a-[:Nope]-> { Name: \"x\" }");
    assert_eq!(codes(&written), ["MOV_LINKED_UNKNOWN_EDGE"], "{written:#?}");
    let message = only(&errors_of("  link a -[:Nope]-> b"), "MOV_LINKED_UNKNOWN_EDGE");
    assert!(message.contains("Peers"), "{message}");
    only(&errors_of("  unlink a -[:Nope]-> b"), "MOV_LINKED_UNKNOWN_EDGE");
    only(&errors_listened("  link deal -[:Nope]-> other"), "MOV_LINKED_UNKNOWN_EDGE");
}

#[test]
fn a_link_to_a_record_of_another_type_than_the_edge_lands_on_is_refused() {
    let message = only(&errors_of("  link a -[:Notes]-> b"), "MOV_LINKED_TYPE_MISMATCH");
    assert!(message.contains("'b'"), "{message}");
    only(&errors_of("  unlink a -[:Notes]-> b"), "MOV_LINKED_TYPE_MISMATCH");
    only(&errors_listened("  crm-[p:People]-> {\n    link deal -[:Peers]-> p\n  }"), "MOV_LINKED_TYPE_MISMATCH");
}

#[test]
fn a_link_to_a_member_of_the_union_the_edge_lands_on_checks_clean() {
    clean(&errors_of("  link a -[:Parties]-> b\n  link a -[:Parties]-> n"));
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
