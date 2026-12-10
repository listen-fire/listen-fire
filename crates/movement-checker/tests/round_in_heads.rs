//! A block head's hops are judged as a walk's in a slot: `Number.round` with
//! places and a retired fold in a head's WHERE are refused there with their
//! typed remedy, once each, in every kind of head. Before, the head's calls
//! were never read by the typed rewrites and the arity check let a round with
//! places through, so a head checked clean and the run ignored the places.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"shop":{"canFire":true,"constructionArgs":[],"schemas":{"":{"positions":{
  "Order":{"properties":{"Amount":"number","Note":"text","Opt":{"kind":"maybeAbsent","of":"number"},"Scores":{"kind":"list","of":"number"}},"edges":{}}},
  "collections":{"Orders":{"target":"Order"}},"writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;

const PRELUDE: &str = "import { shop } from adapters\nco = connect shop\n";

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

fn check(source: &str) -> Vec<Diagnostic> {
    check_source(source, &CatalogSnapshot::load(CATALOG).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

/// Every kind of block head (each caller of the checker's head check), its
/// one hop's WHERE `predicate`.
fn heads(predicate: &str) -> Vec<(&'static str, String)> {
    let w = format!("co-[o:Orders WHERE {predicate}]->");
    let f = |body: String| format!("{PRELUDE}function go(n: <number>) {{\n{body}\n  return 1\n}}\n");
    vec![
        ("listen", format!("{PRELUDE}listen to {w} fire Took {{\n  return 1\n}}\n")),
        ("await", f(format!("  r = await {w}"))),
        ("block statement", f(format!("  {w} {{\n    x = 1\n  }}"))),
        ("block value", f(format!("  b = {w} {{\n    return 1\n  }}"))),
        ("lazy", f(format!("  l = lazy {w}\n  c = count(l)"))),
        ("graph walk", f(format!("  g = graph {{ os: {w} }}"))),
        ("write target", f(format!("  v = write {w} {{ Note: \"x\" }}"))),
    ]
}

/// What `source` says of the call: its refusals and arity errors.
fn of_the_call(source: &str) -> Vec<Diagnostic> {
    check(source).into_iter().filter(|d| d.code == "MOV_V5_SPELLING" || d.code == "MOV_BUILTIN_ARGS").collect()
}

/// `source` with the one fix's edits made (lines and columns from 1, in
/// UTF-16 units; every head here is ASCII).
fn applied(source: &str, d: &Diagnostic) -> String {
    let fix = d.fix.as_ref().unwrap_or_else(|| panic!("no fix: {d:?}"));
    let mut lines: Vec<String> = source.lines().map(str::to_string).collect();
    let edits = fix["edits"].as_array().unwrap();
    assert_eq!(edits.len(), 1, "{fix}");
    let (start, end) = (&edits[0]["span"]["start"], &edits[0]["span"]["end"]);
    assert_eq!(start["line"], end["line"], "{fix}");
    let line = &mut lines[start["line"].as_u64().unwrap() as usize - 1];
    let (from, to) = (start["col"].as_u64().unwrap() as usize - 1, end["col"].as_u64().unwrap() as usize - 1);
    line.replace_range(from..to, edits[0]["text"].as_str().unwrap());
    lines.join("\n") + "\n"
}

const ROUND_REFUSED: &str = "Number.round takes one number and answers a whole number, and the places it was given were never used";

#[test]
fn a_round_with_places_in_any_head_is_refused_once_with_its_fix() {
    for call in ["Number.round(o.Amount, 2)", "ROUND(o.Amount, 2)"] {
        for (kind, source) in heads(&format!("{call} > 1")) {
            let found = of_the_call(&source);
            assert_eq!(found.len(), 1, "{call} in a {kind} head: {found:#?}");
            let d = &found[0];
            assert_eq!(d.code, "MOV_V5_SPELLING", "{call} in a {kind} head: {d:?}");
            assert_eq!(d.message, format!("{ROUND_REFUSED}: to keep 2 decimal places write `Number.toPrecision(o.Amount, 2)`"), "{kind}");
            assert!(d.fix.as_ref().is_some_and(|f| f.get("safe").is_none()), "the fix is the author's to take: {d:?}");
            let fixed = applied(&source, d);
            assert!(fixed.contains("WHERE Number.toPrecision(o.Amount, 2) > 1]->"), "{kind}: {fixed}");
            assert!(of_the_call(&fixed).is_empty(), "{kind}: {fixed}");
        }
    }
}

#[test]
fn a_round_whose_places_may_be_absent_prints_no_call_in_a_head() {
    for (kind, source) in heads("Number.round(o.Amount, o.Opt) > 1") {
        let found = of_the_call(&source);
        assert_eq!(found.len(), 1, "{kind}: {found:#?}");
        assert!(found[0].message.starts_with(ROUND_REFUSED) && !found[0].message.contains("`Number.toPrecision("), "{kind}: {:?}", found[0]);
        assert!(found[0].fix.is_none(), "{kind}: {:?}", found[0]);
    }
}

/// A retired fold in a head was once never refused at all; it takes its
/// typed rewrite now, once.
#[test]
fn a_retired_fold_in_a_head_takes_its_typed_rewrite_once() {
    for (kind, source) in heads("List.sum(o.Scores) > 1") {
        let found: Vec<Diagnostic> = check(&source).into_iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
        assert_eq!(found.len(), 1, "{kind}: {found:#?}");
        assert!(found[0].message.starts_with("the retired spelling `List.sum` of a list of numbers is written `Number.sum`; the old call added a member that is no number as 0"), "{kind}: {}", found[0].message);
        assert!(found[0].fix.as_ref().is_some_and(|f| f.get("safe").is_none_or(|s| s == false)), "{kind}: {:?}", found[0]);
        let fixed = applied(&source, &found[0]);
        assert!(fixed.contains("WHERE Number.sum(o.Scores) > 1]->"), "{kind}: {fixed}");
    }
}

#[test]
fn a_round_of_one_number_in_a_head_is_clean() {
    for (kind, source) in heads("Number.round(o.Amount) > 1") {
        assert_eq!(of_the_call(&source), vec![], "{kind}");
    }
}

/// A program's own function called `round` is its own: no round rule.
#[test]
fn a_programs_own_round_is_not_the_built_in() {
    let own = "function round(a: <number>, b: <number>) {\n  return a + b\n}\n";
    for call in ["x = round(1, 2)", "x = round(1, 2) + 1"] {
        let source = format!("{own}function go() {{\n  {call}\n  return x\n}}\n");
        assert_eq!(of_the_call(&source), vec![], "{call}");
    }
}
