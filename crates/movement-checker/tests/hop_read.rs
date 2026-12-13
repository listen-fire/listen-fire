//! A walk from a system's root whose WHERE listen-fire runs itself reads the
//! whole collection on every run, so the check warns where the module says
//! the collection is large, or says nothing of its size
//! (`MOV_HOP_FILTER_ENGINE`). One system, `ops`:
//!
//! - `Vendors` (no size stated), `Under` (about 9,999 records), `Large`
//!   (about 10,000), `Huge` (about 100,000) and `Empty` (none) declare
//!   nothing they filter by.
//! - `Declared` says it leaves the WHERE to listen-fire (`bounded`).
//! - `Ranked` does too, and hands its records over in `Rank` order.
//! - `Answered` filters by `Status` itself (`native`).
//! - A vendor's `Notes` declare nothing either, but hang off one record.

use movement_checker::{CheckOptions, Diagnostic, Severity};
use movement_parser::catalog::types::CatalogSnapshot;

const CODE: &str = "MOV_HOP_FILTER_ENGINE";

fn catalog() -> CatalogSnapshot {
    let snapshot = r#"{"adapters":{
  "ops":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Vendor":{"properties":{"Id":"text","Vendor":"text","Spend":{"kind":"maybeAbsent","of":"number"},"Rank":"number"},
      "edges":{"Notes":{"target":"Note"}}},
    "Note":{"properties":{"Text":"text"},"edges":{}},
    "Ticket":{"properties":{"Status":"text"},"edges":{},
      "propertyCapabilities":{"Status":{"filterOperators":["eq"],"orderable":true}}}},
    "collections":{
      "Vendors":{"target":"Vendor","listenable":true,"identity":"Id","delivery":"polled","pollEverySeconds":60},
      "Under":{"target":"Vendor","expectedRecords":9999},
      "Large":{"target":"Vendor","expectedRecords":10000},
      "Huge":{"target":"Vendor","expectedRecords":100000},
      "Empty":{"target":"Vendor","expectedRecords":0},
      "Declared":{"target":"Vendor","capability":{"filter":"bounded","supportsLimit":true}},
      "Ranked":{"target":"Vendor","capability":{"filter":"bounded","supportsLimit":true,"naturalOrder":{"field":"Rank","direction":"asc"}}},
      "Answered":{"target":"Ticket","capability":{"filter":"native","order":"native","supportsLimit":true}}},
    "writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;
    CatalogSnapshot::load(snapshot).unwrap_or_else(|e| panic!("{snapshot}: {e:?}"))
}

const NOT_WARNED: Vec<(&str, String)> = Vec::new();

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

/// Every diagnostic of `rest`, written after `ops` is connected.
fn diagnostics_of(rest: &str) -> Vec<Diagnostic> {
    let source = format!("import {{ ops as ops_module }} from adapters; ops = connect ops_module; {rest}");
    movement_checker::check_source(&source, &catalog(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

/// `body` as the body of a function taking a text `q`, its first line line 2.
fn diagnostics(body: &str) -> Vec<Diagnostic> {
    diagnostics_of(&format!("function reads(q: <text>) {{\n{body}  return 1\n}}\n"))
}

fn level(d: &Diagnostic) -> &'static str {
    match d.severity {
        None => "error",
        Some(Severity::Warning) => "warning",
        Some(Severity::Info) => "info",
    }
}

/// The filtered walk warning `body` draws, as its level and its message.
fn filter_here(body: &str) -> Vec<(&'static str, String)> {
    filtered_here(diagnostics(body))
}

fn filtered_here(found: Vec<Diagnostic>) -> Vec<(&'static str, String)> {
    found.iter().filter(|d| d.code == CODE).map(|d| (level(d), d.message.clone())).collect()
}

fn warned(message: &str) -> Vec<(&'static str, String)> {
    vec![("warning", message.to_string())]
}

#[test]
fn a_collection_that_states_no_size_is_warned() {
    assert_eq!(
        filter_here("  xs = ops-[v:Vendors WHERE v.Vendor == \"x\"]->\n"),
        warned("Every run reads all of 'Vendors' to apply this WHERE.")
    );
}

#[test]
fn a_collection_under_ten_thousand_records_is_not_warned() {
    assert_eq!(filter_here("  xs = ops-[v:Under WHERE v.Vendor == \"x\"]->\n"), NOT_WARNED);
}

#[test]
fn a_collection_of_ten_thousand_records_is_warned_with_its_size() {
    assert_eq!(
        filter_here("  xs = ops-[v:Large WHERE v.Vendor == \"x\"]->\n"),
        warned("Every run reads all of 'Large' (about 10,000 records) to apply this WHERE.")
    );
    assert_eq!(
        filter_here("  xs = ops-[v:Huge WHERE v.Vendor == \"x\"]->\n"),
        warned("Every run reads all of 'Huge' (about 100,000 records) to apply this WHERE.")
    );
}

#[test]
fn an_empty_collection_is_not_warned() {
    assert_eq!(filter_here("  xs = ops-[v:Empty WHERE v.Vendor == \"x\"]->\n"), NOT_WARNED);
}

#[test]
fn a_where_that_reads_no_field_is_warned_alike() {
    assert_eq!(
        filter_here("  xs = ops-[v:Vendors WHERE q == \"x\"]->\n"),
        warned("Every run reads all of 'Vendors' to apply this WHERE.")
    );
}

#[test]
fn a_collection_that_declares_the_where_bounded_reads_alike() {
    let found = diagnostics("  xs = ops-[v:Declared WHERE v.Vendor == \"x\"]->\n");
    assert!(found.iter().all(|d| !d.message.contains("runs here, not at the source")), "{found:?}");
    assert_eq!(
        filtered_here(found),
        warned("Every run reads all of 'Declared' to apply this WHERE.")
    );
}

#[test]
fn a_where_the_system_answers_is_not_warned() {
    assert_eq!(filter_here("  xs = ops-[a:Answered WHERE a.Status == \"open\"]->\n"), NOT_WARNED);
    assert_eq!(filter_here("  xs = ops-[a:Answered WHERE a.Status == \"open\" ORDER BY a.Status LIMIT 5]->\n"), NOT_WARNED);
}

#[test]
fn a_walk_off_a_record_is_not_warned() {
    assert_eq!(filter_here("  ns = ops-[v:Vendors]->-[n:Notes WHERE n.Text == \"x\"]->\n"), NOT_WARNED);
}

#[test]
fn a_listen_s_hop_is_fetched_by_nothing_and_not_warned() {
    let found = diagnostics_of("listen to ops-[v:Vendors WHERE v.Vendor == \"x\"]-> fire Seen {\n  return v.Vendor\n}\n");
    assert_eq!(filtered_here(found), NOT_WARNED);
}

#[test]
fn a_wait_reads_nothing_and_is_not_warned() {
    assert_eq!(filter_here("  x = await new ops-[v:Vendors WHERE v.Vendor == \"x\"]->\n"), NOT_WARNED);
    assert_eq!(filter_here("  x = await ops-[v:Vendors WHERE v.Vendor == \"x\"]->\n"), NOT_WARNED);
}

/// An ORDER BY a field `Vendors` does not hand its records over in: a LIMIT
/// with no ORDER BY over an unordered collection is refused on its own
/// account (`MOV_LIMIT_NEEDS_ORDER`).
#[test]
fn a_limit_after_an_order_the_engine_sorts_does_not_shorten_the_read() {
    assert_eq!(
        filter_here("  xs = ops-[v:Vendors WHERE v.Vendor == \"x\" ORDER BY v.Vendor LIMIT 5]->\n"),
        warned("Every run reads all of 'Vendors' to apply this WHERE. The LIMIT applies afterwards.")
    );
    assert_eq!(
        filter_here("  xs = ops-[v:Huge WHERE v.Vendor == \"x\" ORDER BY v.Vendor LIMIT 5]->\n"),
        warned("Every run reads all of 'Huge' (about 100,000 records) to apply this WHERE. The LIMIT applies afterwards.")
    );
}

#[test]
fn a_limit_in_the_order_the_module_hands_over_may_shorten_the_read() {
    assert_eq!(
        filter_here("  xs = ops-[r:Ranked WHERE r.Vendor == \"x\" ORDER BY r.Rank LIMIT 5]->\n"),
        warned("Every run reads all of 'Ranked' to apply this WHERE. Reading stops at 5 matches if the module reads in pages.")
    );
}

#[test]
fn a_walk_tested_for_any_record_is_warned_once() {
    let found = filter_here("  b = exists(ops-[v:Vendors WHERE v.Vendor == \"x\"]->)\n");
    assert_eq!(found.len(), 1, "{found:?}");
}
