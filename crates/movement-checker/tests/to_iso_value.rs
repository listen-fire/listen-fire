//! `DateTime.toIso(x)` where a date and time is wanted: the message offers
//! `listen-fire upgrade --all` exactly where a fix is attached; a call
//! written twice in one slot is fixed at each; a walk's WHERE in a block
//! head is fixed as a slot is; and a value that may be absent where
//! the place refuses absence is to be filled first, with no fix.

#[path = "support/places.rs"]
mod places;
use movement_parser::catalog::types::CatalogSnapshot;
use places::{CheckOptions, Diagnostic, applied, check_source, is_safe};

const CATALOG: &str = r#"{"adapters":{"shop":{"canFire":true,"constructionArgs":[],"schemas":{"":{"positions":{
  "Order":{"properties":{"Note":"text","Close":"date","At":"datetime"},"edges":{}}},
  "collections":{"Orders":{"target":"Order","listenable":true}},
  "writableRoots":{"Order":{"fields":{"Note":"text","Close":"date","At":"datetime","Seen":{"kind":"maybeAbsent","of":"datetime"}},"resultShape":{"externalId":"text","At":"datetime"}}},"supportsInPlaceUpdate":true}}}
},"credentials":{},"plugins":{}}"#;

const APPLIES: &str = "so `listen-fire upgrade --all` applies it";

fn program(body: &str) -> String {
    format!("import {{ shop }} from adapters\nco = connect shop\nfunction g(d: <datetime>) {{\n  return d\n}}\nfunction go(o: <co-[:Orders]->>, a: <datetime>, xs: <datetime[]>, stamp: <datetime>, s1: <datetime>, s2: <datetime>) {{\n{body}\n  return 1\n}}\n")
}

fn told(source: &str) -> Vec<Diagnostic> {
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(source, &CatalogSnapshot::load(CATALOG).unwrap(), options).unwrap().into_iter().filter(|d| d.code != "MOV_LAZY_RETIRED" && d.code != "MOV_HOP_FILTER_ENGINE").collect()
}

/// The sentence is there if and only if a fix is.
fn sentence_follows_the_fix(d: &Diagnostic, what: &str) {
    assert_eq!(d.message.ends_with(APPLIES), d.fix.is_some(), "{what}: {}", d.message);
    assert_eq!(d.message.contains("`listen-fire upgrade --all`"), d.fix.is_some(), "{what}: {}", d.message);
}

/// Every fix of `found` applied, last first, as one `--all` pass does.
fn all_applied(source: &str, found: &[Diagnostic]) -> String {
    let mut fixes: Vec<&Diagnostic> = found.iter().filter(|d| d.fix.is_some()).collect();
    fixes.sort_by_key(|d| std::cmp::Reverse(d.fix.as_ref().unwrap()["edits"][0]["span"]["start"]["col"].as_u64()));
    fixes.sort_by_key(|d| std::cmp::Reverse(d.fix.as_ref().unwrap()["edits"][0]["span"]["start"]["line"].as_u64()));
    fixes.into_iter().fold(source.to_string(), |text, d| applied(&text, d))
}

#[test]
fn a_call_written_twice_in_one_slot_is_fixed_at_each() {
    let iff = |c: &str| format!("  if ({c}) {{\n    return 2\n  }}");
    let source = program(&iff("DateTime.toIso(a) > s1 || DateTime.toIso(a) > s2"));
    let found = told(&source);
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_COMPARE_TYPE_MISMATCH"; 2], "{found:#?}");
    for d in &found {
        assert!(d.fix.is_some() && !is_safe(d), "{d:?}");
        sentence_follows_the_fix(d, "twice");
    }
    let fixed = all_applied(&source, &found);
    assert_eq!(fixed, program(&iff("a > s1 || a > s2")));
    assert_eq!(told(&fixed), vec![]);
}

/// Where one of two identical calls was refused and the other was not, the
/// diagnostic cannot say which, so no fix is offered, and no sentence.
#[test]
fn a_call_refused_at_one_of_two_places_is_not_placed_by_guess() {
    let source = program("  if (DateTime.toIso(a) == \"x\" || DateTime.toIso(a) > s1) {\n    return 2\n  }");
    let found = told(&source);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].fix.is_none());
    sentence_follows_the_fix(&found[0], "ambiguous");
    assert!(found[0].message.contains("write `a`"), "{}", found[0].message);
}

/// A walk's WHERE in each block head over a listenable edge: the one
/// diagnostic, its fix, and the fixed program clean.
#[test]
fn a_comparison_in_a_walk_s_where_is_fixed_in_every_head() {
    let walk = "co-[r:Orders WHERE DateTime.toIso(a) > r.At]->";
    let fixed_walk = "co-[r:Orders WHERE a > r.At]->";
    for (place, wrap) in [
        ("slot", (|w: &str| format!("  x = {w}")) as fn(&str) -> String),
        ("await", |w| format!("  x = await {w}")),
        ("block statement", |w| format!("  {w} {{\n    x = 1\n  }}")),
        ("block value", |w| format!("  b = {w} {{\n    return 1\n  }}")),
        ("lazy", |w| format!("  l = lazy {w}\n  c = count(l)")),
        ("graph walk", |w| format!("  gr = graph {{ os: {w} }}")),
    ] {
        let source = program(&wrap(walk));
        let found = told(&source);
        assert_eq!(found.len(), 1, "{place}: {found:#?}");
        let d = &found[0];
        assert_eq!(d.code, "MOV_COMPARE_TYPE_MISMATCH", "{place}");
        assert!(!is_safe(d), "{place}");
        sentence_follows_the_fix(d, place);
        assert!(d.fix.is_some(), "{place}: {}", d.message);
        let fixed = applied(&source, d);
        assert_eq!(fixed, program(&wrap(fixed_walk)), "{place}");
        assert_eq!(told(&fixed), vec![], "{place}:\n{fixed}");
    }
}

/// A listen's head sees no variable of a function (`a` is an unknown name
/// there), and a field read through the hop's alias is not typed in a WHERE
/// by the comparison's remedy, so no head of a listen holds this rule.
#[test]
fn a_listen_head_has_no_value_to_unwrap() {
    let source = "import { shop } from adapters\nco = connect shop\nlisten to co-[r:Orders WHERE DateTime.toIso(r.At) > r.At]-> fire Took {\n  return 1\n}\n";
    let found = told(source);
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_COMPARE_TYPE_MISMATCH"]);
    sentence_follows_the_fix(&found[0], "listen");
    assert!(found[0].fix.is_none());
}

/// A date and time that may be absent: where the place refuses absence the
/// fixed program would too, so the value is to be filled first, with no
/// fix. Equality takes an absent side, and keeps its fix.
#[test]
fn a_value_that_may_be_absent_is_to_be_filled_first_where_the_place_refuses_it() {
    let with_absent = |body: &str| program(&format!("  m = only(xs)\n{body}"));
    // Ordering: the call's answer may be absent and so would the value.
    let source = with_absent("  if (stamp < DateTime.toIso(m)) {\n    return 2\n  }");
    let found = told(&source);
    let mismatch = found.iter().find(|d| d.code == "MOV_COMPARE_TYPE_MISMATCH").expect("the mismatch");
    assert_eq!(
        mismatch.message,
        "Can't compare a datetime to a text | null: `DateTime.toIso` answers the text of a datetime, and the value itself is a datetime, and it may be absent: fill it first (`m ?? …`); the call wrote it in UTC (and as absent where it read none), where the value itself is kept as it is held"
    );
    assert!(mismatch.fix.is_none());
    sentence_follows_the_fix(mismatch, "ordering");
    // What removing the call would have left: the absence refusal.
    let unwrapped = with_absent("  if (stamp < m) {\n    return 2\n  }");
    assert_eq!(told(&unwrapped).iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_ABSENT_REQUIRED"]);
    // Equality accepts an absent side, so the fix stays and checks clean.
    let source = with_absent("  if (stamp == DateTime.toIso(m)) {\n    return 2\n  }");
    let found = told(&source);
    let d = found.iter().find(|d| d.code == "MOV_COMPARE_TYPE_MISMATCH").expect("the mismatch");
    sentence_follows_the_fix(d, "equality");
    assert!(d.fix.is_some());
    assert_eq!(told(&applied(&source, d)), vec![]);
    // A function's parameter says its own absence refusal and a field this one's: no fix.
    for d in told(&with_absent("  x = g(DateTime.toIso(m))")) {
        assert!(d.fix.is_none() && !d.message.contains("`listen-fire upgrade --all`"), "{}", d.message);
    }
    for body in ["  write co-[:Orders]-> { At: DateTime.toIso(m) }"] {
        let found = told(&with_absent(body));
        let refused: Vec<&Diagnostic> = found.iter().filter(|d| d.message.contains("answers the text of a datetime")).collect();
        assert_eq!(refused.len(), 1, "{body}: {found:#?}");
        assert!(refused[0].message.contains("and it may be absent: fill it first (`m ?? …`)"), "{body}: {}", refused[0].message);
        assert!(refused[0].fix.is_none(), "{body}");
        sentence_follows_the_fix(refused[0], body);
    }
}

/// A place that takes a value that may be absent (a module's field typed so;
/// a parameter cannot be) does not refuse the value itself for its absence: the remedy is
/// to remove the call, with its `--all` fix, never "fill it first".
#[test]
fn a_place_that_takes_absence_is_offered_the_value_itself() {
    let with_absent = |body: &str| program(&format!("  m = only(xs)\n{body}"));
    for body in ["  write co-[:Orders]-> { Seen: DateTime.toIso(m) }"] {
        let source = with_absent(body);
        let found = told(&source);
        let refused: Vec<&Diagnostic> = found.iter().filter(|d| d.message.contains("answers the text of a datetime")).collect();
        assert_eq!(refused.len(), 1, "{body}: {found:#?}");
        let d = refused[0];
        assert!(!d.message.contains("fill it first") && d.message.contains("write `m`"), "{body}: {}", d.message);
        assert!(d.fix.is_some() && !is_safe(d), "{body}: {d:?}");
        sentence_follows_the_fix(d, body);
        assert_eq!(told(&applied(&source, d)), vec![], "{body}");
    }
}
