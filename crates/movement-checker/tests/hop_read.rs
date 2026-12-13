//! A walk from a system's root whose WHERE listen-fire runs itself reads the
//! whole collection, one call to the module per field the WHERE reads, so the
//! check says how much that is and where the run's limit on calls stops it
//! (`MOV_HOP_FILTER_ENGINE`). One system, `ops`:
//!
//! - `Vendors`, `Small` (about 40 records), `Busy` (about 1,500), `Huge`
//!   (about 8,400) and `Empty` (none) declare nothing they filter by.
//! - `Declared` says it leaves the WHERE to listen-fire (`bounded`).
//! - `Ranked` does too, and hands its records over in `Rank` order.
//! - `Answered` filters by `Status` itself (`native`).
//! - A vendor's `Notes` declare nothing either, but hang off one record.

use movement_checker::{CheckOptions, Diagnostic, Severity};
use movement_parser::catalog::types::CatalogSnapshot;

const CODE: &str = "MOV_HOP_FILTER_ENGINE";

/// The catalog, with `run_limits` written in as its `runLimits` member (or
/// left out when empty).
fn catalog(run_limits: &str) -> CatalogSnapshot {
    let snapshot = format!(
        r#"{{"adapters":{{
  "ops":{{"canFire":false,"constructionArgs":[],"schemas":{{"":{{"positions":{{
    "Vendor":{{"properties":{{"Id":"text","Vendor":"text","Spend":{{"kind":"maybeAbsent","of":"number"}},"Rank":"number"}},
      "edges":{{"Notes":{{"target":"Note"}}}}}},
    "Note":{{"properties":{{"Text":"text"}},"edges":{{}}}},
    "Ticket":{{"properties":{{"Status":"text"}},"edges":{{}},
      "propertyCapabilities":{{"Status":{{"filterOperators":["eq"],"orderable":true}}}}}}}},
    "collections":{{
      "Vendors":{{"target":"Vendor","listenable":true,"identity":"Id","delivery":"polled","pollEverySeconds":60}},
      "Small":{{"target":"Vendor","expectedRecords":40}},
      "Busy":{{"target":"Vendor","expectedRecords":1500}},
      "Huge":{{"target":"Vendor","expectedRecords":8400}},
      "Empty":{{"target":"Vendor","expectedRecords":0}},
      "Declared":{{"target":"Vendor","capability":{{"filter":"bounded","supportsLimit":true}}}},
      "Ranked":{{"target":"Vendor","capability":{{"filter":"bounded","supportsLimit":true,"naturalOrder":{{"field":"Rank","direction":"asc"}}}}}},
      "Answered":{{"target":"Ticket","capability":{{"filter":"native","order":"native","supportsLimit":true}}}}}},
    "writableRoots":{{}}}}}}}}
}},"credentials":{{}},"plugins":{{}}{run_limits}}}"#
    );
    CatalogSnapshot::load(&snapshot).unwrap_or_else(|e| panic!("{snapshot}: {e:?}"))
}

const LIMIT_2000: &str = r#","runLimits":{"moduleCalls":2000}"#;
const NO_LIMIT: &str = "";
const NOT_WARNED: Vec<(&str, String)> = Vec::new();

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

/// Every diagnostic of `rest`, written after `ops` is connected.
fn diagnostics_of(rest: &str, run_limits: &str) -> Vec<Diagnostic> {
    let source = format!("import {{ ops as ops_module }} from adapters; ops = connect ops_module; {rest}");
    movement_checker::check_source(&source, &catalog(run_limits), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

/// `body` as the body of a function taking a text `q`, its first line line 2.
fn diagnostics(body: &str, run_limits: &str) -> Vec<Diagnostic> {
    diagnostics_of(&format!("function reads(q: <text>) {{\n{body}  return 1\n}}\n"), run_limits)
}

fn level(d: &Diagnostic) -> &'static str {
    match d.severity {
        None => "error",
        Some(Severity::Warning) => "warning",
        Some(Severity::Info) => "info",
    }
}

/// The filtered walk warning `body` draws, as its level and its message.
fn filter_here(body: &str, run_limits: &str) -> Vec<(&'static str, String)> {
    filtered_here(diagnostics(body, run_limits))
}

fn filtered_here(found: Vec<Diagnostic>) -> Vec<(&'static str, String)> {
    found.iter().filter(|d| d.code == CODE).map(|d| (level(d), d.message.clone())).collect()
}

fn warned(message: &str) -> Vec<(&'static str, String)> {
    vec![("warning", message.to_string())]
}

fn told(message: &str) -> Vec<(&'static str, String)> {
    vec![("info", message.to_string())]
}

#[test]
fn a_collection_that_states_no_count_is_told_where_the_run_stops() {
    assert_eq!(
        filter_here("  xs = ops-[v:Vendors WHERE v.Vendor == \"x\"]->\n", LIMIT_2000),
        warned("The system behind `ops` does not answer this WHERE, so every run reads all of 'Vendors' and tests each record here. The run stops once 'Vendors' holds about 2,000 records.")
    );
}

#[test]
fn a_catalog_with_no_limit_is_told_only_what_is_read() {
    assert_eq!(
        filter_here("  xs = ops-[v:Vendors WHERE v.Vendor == \"x\"]->\n", NO_LIMIT),
        warned("The system behind `ops` does not answer this WHERE, so every run reads all of 'Vendors' and tests each record here.")
    );
}

#[test]
fn a_collection_well_under_the_stop_size_is_an_info_line() {
    assert_eq!(
        filter_here("  xs = ops-[v:Small WHERE v.Vendor == \"x\"]->\n", LIMIT_2000),
        told("The system behind `ops` does not answer this WHERE, so every run reads all of 'Small' (about 40 records) and tests each record here.")
    );
}

#[test]
fn a_collection_over_half_the_stop_size_is_close() {
    assert_eq!(
        filter_here("  xs = ops-[v:Busy WHERE v.Vendor == \"x\"]->\n", LIMIT_2000),
        warned("The system behind `ops` does not answer this WHERE, so every run reads all of 'Busy' (about 1,500 records) and tests each record here. That is close to the 2,000 records at which the run stops.")
    );
}

#[test]
fn a_collection_past_the_stop_size_fails_the_run() {
    assert_eq!(
        filter_here("  xs = ops-[v:Huge WHERE v.Vendor == \"x\"]->\n", LIMIT_2000),
        warned("The system behind `ops` does not answer this WHERE, so every run reads all of 'Huge' (about 8,400 records) and tests each record here. The run stops at about 2,000 records, so this run will fail.")
    );
}

#[test]
fn a_known_count_with_no_limit_is_an_info_line() {
    assert_eq!(
        filter_here("  xs = ops-[v:Huge WHERE v.Vendor == \"x\"]->\n", NO_LIMIT),
        told("The system behind `ops` does not answer this WHERE, so every run reads all of 'Huge' (about 8,400 records) and tests each record here.")
    );
}

#[test]
fn a_field_read_twice_is_one_call_per_record() {
    assert_eq!(
        filter_here("  xs = ops-[v:Vendors WHERE v.Spend != null && v.Spend > 0]->\n", LIMIT_2000),
        warned("The system behind `ops` does not answer this WHERE, so every run reads all of 'Vendors' and tests each record here. The run stops once 'Vendors' holds about 2,000 records.")
    );
}

#[test]
fn two_fields_halve_the_stop_size() {
    assert_eq!(
        filter_here("  xs = ops-[v:Vendors WHERE v.Vendor == \"x\" && v.Spend > 0]->\n", LIMIT_2000),
        warned("The system behind `ops` does not answer this WHERE, so every run reads all of 'Vendors' and tests each record here. The run stops once 'Vendors' holds about 1,000 records.")
    );
}

#[test]
fn a_field_read_inside_a_call_counts() {
    assert_eq!(
        filter_here("  xs = ops-[v:Vendors WHERE Text.lower(v.Vendor) == \"x\"]->\n", LIMIT_2000),
        warned("The system behind `ops` does not answer this WHERE, so every run reads all of 'Vendors' and tests each record here. The run stops once 'Vendors' holds about 2,000 records.")
    );
}

#[test]
fn a_filter_that_reads_no_field_has_no_stop_size() {
    assert_eq!(
        filter_here("  xs = ops-[v:Vendors WHERE q == \"x\"]->\n", LIMIT_2000),
        warned("The system behind `ops` does not answer this WHERE, so every run reads all of 'Vendors' and tests each record here.")
    );
}

#[test]
fn a_limit_of_one_call_over_an_empty_collection_does_not_panic() {
    let found = filtered_here(diagnostics("  xs = ops-[v:Empty WHERE v.Vendor == \"x\"]->\n", r#","runLimits":{"moduleCalls":1}"#));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "info");
    assert!(found[0].1.starts_with("The system behind `ops` does not answer this WHERE, so every run reads all of 'Empty'"), "{found:?}");
}

#[test]
fn a_collection_that_declares_the_where_bounded_reads_alike() {
    let found = diagnostics("  xs = ops-[v:Declared WHERE v.Vendor == \"x\"]->\n", LIMIT_2000);
    assert!(found.iter().all(|d| !d.message.contains("runs here, not at the source")), "{found:?}");
    assert_eq!(
        filtered_here(found),
        warned("The system behind `ops` does not answer this WHERE, so every run reads all of 'Declared' and tests each record here. The run stops once 'Declared' holds about 2,000 records.")
    );
}

#[test]
fn a_where_the_system_answers_is_not_warned() {
    assert_eq!(filter_here("  xs = ops-[a:Answered WHERE a.Status == \"open\"]->\n", LIMIT_2000), NOT_WARNED);
    assert_eq!(filter_here("  xs = ops-[a:Answered WHERE a.Status == \"open\" ORDER BY a.Status LIMIT 5]->\n", LIMIT_2000), NOT_WARNED);
}

#[test]
fn a_walk_off_a_record_is_not_warned() {
    assert_eq!(filter_here("  ns = ops-[v:Vendors]->-[n:Notes WHERE n.Text == \"x\"]->\n", LIMIT_2000), NOT_WARNED);
}

#[test]
fn a_listen_s_hop_is_fetched_by_nothing_and_not_warned() {
    let found = diagnostics_of("listen to ops-[v:Vendors WHERE v.Vendor == \"x\"]-> fire Seen {\n  return v.Vendor\n}\n", LIMIT_2000);
    assert_eq!(filtered_here(found), NOT_WARNED);
}

/// An ORDER BY a field `Vendors` does not hand its records over in: a LIMIT
/// with no ORDER BY over an unordered collection is refused on its own
/// account (`MOV_LIMIT_NEEDS_ORDER`).
#[test]
fn a_limit_after_an_order_the_engine_sorts_does_not_shorten_the_read() {
    assert_eq!(
        filter_here("  xs = ops-[v:Vendors WHERE v.Vendor == \"x\" ORDER BY v.Vendor LIMIT 5]->\n", LIMIT_2000),
        warned("The system behind `ops` does not answer this WHERE, so every run reads all of 'Vendors' and tests each record here. The run stops once 'Vendors' holds about 2,000 records. The LIMIT does not shorten the read.")
    );
}

#[test]
fn a_limit_in_the_order_the_module_hands_over_may_shorten_the_read() {
    assert_eq!(
        filter_here("  xs = ops-[r:Ranked WHERE r.Vendor == \"x\" ORDER BY r.Rank LIMIT 5]->\n", LIMIT_2000),
        warned("The system behind `ops` does not answer this WHERE, so every run reads all of 'Ranked' and tests each record here. The run stops once 'Ranked' holds about 2,000 records. The LIMIT shortens the read only if the module hands over its records a page at a time and 5 matches turn up early.")
    );
}

#[test]
fn a_walk_tested_for_any_record_is_warned_once() {
    let found = filter_here("  b = exists(ops-[v:Vendors WHERE v.Vendor == \"x\"]->)\n", LIMIT_2000);
    assert_eq!(found.len(), 1, "{found:?}");
}
