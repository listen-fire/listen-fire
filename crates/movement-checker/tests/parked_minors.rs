//! Small messages the 0.17 reviews parked, each pinned where it was found.

use movement_checker::{CheckOptions, Diagnostic, Severity, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"shop":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
  "Order":{"properties":{"Amount":"number","Note":"text"},"edges":{}}},
  "collections":{"Orders":{"target":"Order"}},"writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;

const HEAD: &str = "import { shop } from adapters\nco = connect shop\nfunction go(t: <text>, n: <number>, xs: <number[]>, ts: <text[]>) {\n";

fn told(body: &str) -> Vec<(String, String)> {
    let source = format!("{HEAD}{body}\n  return 1\n}}\n");
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &CatalogSnapshot::load(CATALOG).unwrap(), options)
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d: &Diagnostic| d.severity != Some(Severity::Info))
        .map(|d| (d.code, d.message))
        .collect()
}

fn codes(body: &str) -> Vec<String> {
    told(body).into_iter().map(|(code, _)| code).collect()
}

/// A name nothing binds is one fault, said once where it is: the member rule
/// of a function that takes a list does not add a second refusal about what
/// the unknown list holds.
#[test]
fn an_unknown_list_name_is_one_diagnostic() {
    for call in ["Number.sum(nope)", "Number.sort(nope)", "Number.sort(nope, (r) => r.x)", "Text.join(nope, \",\")", "Date.sort(nope)"] {
        assert_eq!(codes(&format!("  w = {call}")), ["MOV_NAME_UNRESOLVED"], "{call}");
    }
}

/// A list that is itself refused (`ai(…)`, removed) is refused once: no second
/// message prints a remedy that holds the removed call.
#[test]
fn a_removed_call_as_a_list_is_one_diagnostic() {
    for call in ["Number.sum(ai(\"x\"))", "Number.sort(ai(\"x\"))", "Text.join(ai(\"x\"), \",\")"] {
        assert_eq!(codes(&format!("  w = {call}")), ["MOV_V5_SPELLING"], "{call}");
    }
}

/// A field read off a call's answer names no name, so the message names none
/// rather than printing `''`.
#[test]
fn a_field_read_off_a_call_does_not_quote_an_empty_name() {
    for call in ["Text.upper(t).Foo", "first(ts).Foo", "[1][0].Foo"] {
        let found = told(&format!("  x = {call}"));
        assert_eq!(found.len(), 1, "{call}: {found:?}");
        assert!(!found[0].1.contains("''"), "{call}: {}", found[0].1);
        assert!(found[0].1.starts_with("this is "), "{call}: {}", found[0].1);
    }
}

/// `List.sum()` with no argument still names its successor.
#[test]
fn a_retired_fold_with_no_argument_names_its_successor() {
    let found = told("  x = List.sum()");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.contains("`Number.sum`"), "{}", found[0].1);
}
