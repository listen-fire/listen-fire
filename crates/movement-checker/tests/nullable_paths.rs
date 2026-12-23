//! A field that may be absent is narrowed where TypeScript narrows it, and
//! only there. A test proves what it tests: `t?.F != null` proves `t` and
//! `t.F`; a call written to the right of a test is checked under what the
//! test proved, since the engine reaches it only when the test held
//! (`AND`, `OR` and a conditional do not reach an operand they do not need).
//!
//! Only a use that needs the value present shows a narrowing: an ordered
//! comparison, a call's argument, a write's required field. A `return` or
//! an `==` accepts a missing value, so a case built on one proves nothing.
//!
//! The catalog: a `Message` with a required `Name`, a maybe-absent `Topic`
//! and `Score`, and two maybe-absent fields that hold records, `Current` (a
//! Message) and `Row` (a Row). A `Row` has a maybe-absent `Stage`, `Score`
//! and `Owner` (another Row). `m` is a parameter, always present; `a` is a
//! record a walk may not find.

#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::CheckOptions;
use movement_parser::catalog::types::CatalogSnapshot;
use serde_json::{Value, json};

fn maybe(of: Value) -> Value {
    json!({ "kind": "maybeAbsent", "of": of })
}

fn held(position: &str) -> Value {
    maybe(json!({ "kind": "record", "position": { "kind": "position", "position": position } }))
}

fn catalog() -> CatalogSnapshot {
    let schema = json!({
        "positions": {
            "Message": {
                "properties": { "Name": "text", "Topic": maybe(json!("text")), "Score": maybe(json!("number")), "Current": held("Message"), "Row": held("Row") },
                "edges": { "Thread": { "target": "Message" } }
            },
            "Row": { "properties": { "Stage": maybe(json!("text")), "Score": maybe(json!("number")), "Owner": held("Row") }, "edges": {} }
        },
        "collections": { "Messages": { "target": "Message" } },
        "writableRoots": { "Message": { "fields": { "Name": "text" }, "resultShape": { "externalId": "text" } } }
    });
    let catalog = json!({ "adapters": { "s": { "canFire": true, "constructionArgs": [], "schemas": { "": schema } } }, "credentials": {}, "plugins": {} });
    CatalogSnapshot::load(&catalog.to_string()).unwrap()
}

/// Each error `body` draws, as code and message: `body` is the inside of
/// `go(m)`, after `a`, the first message a walk finds, is bound.
fn errors(body: &str) -> Vec<String> {
    let source = format!(
        "import {{ s as sm }} from adapters\ns = connect sm\nfunction low(t: <text>) {{ return Text.lower(t) }}\nfunction go(m: <s-[:Message]->>) {{\n  a = first(s-[h:Messages ORDER BY h.Name]->)\n{body}\n}}\n"
    );
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog(), options)
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity.is_none())
        .map(|d| format!("{} {}", d.code, d.message))
        .collect()
}

fn assert_clean(cases: &[&str]) {
    for body in cases {
        assert_eq!(errors(body), Vec::<String>::new(), "{body}");
    }
}

/// Each case is refused for a value that may be absent, and for nothing else.
fn assert_refused(cases: &[&str]) {
    for body in cases {
        let found = errors(body);
        assert!(!found.is_empty() && found.iter().all(|d| d.starts_with("MOV_ABSENT_REQUIRED") || d.starts_with("MOV_CALL_ARG_TYPE")), "{body}: {found:?}");
    }
}

/// The game's shape: `if (t?.Hp != null) { if (t.Hp > 0) … }`.
#[test]
fn a_test_through_optional_chaining_proves_the_field() {
    assert_clean(&[
        "  if (a?.Score != null) {\n    if (a.Score > 0) { return 1 }\n  }\n  return 0",
        "  if (a?.Score != null && a.Score > 0) { return 1 }\n  return 0",
        "  if (exists(a?.Current)) { return low(a.Current.Name) }\n  return \"\"",
        "  if (a?.Topic != null) { write s-[:Messages]-> { Name: a.Topic } }\n  return 0",
    ]);
    assert_refused(&[
        // Another field of the same record.
        "  if (a?.Topic != null) {\n    if (a.Score > 0) { return 1 }\n  }\n  return 0",
        // Under `||` the right side runs when the test failed.
        "  return a?.Score != null || a.Score > 0",
    ]);
}

/// The game's shapes: `exists(c.Previous) && f(c.Previous.Stage)` and
/// `a != null && f(a.Name)`. The engine reaches the call only when the
/// test on its left held (or, under `||`, failed; or the conditional's
/// condition chose its arm).
#[test]
fn a_call_right_of_a_test_is_checked_under_its_proof() {
    assert_clean(&[
        "  if (a != null && low(a.Name) == \"x\") { return 1 }\n  return 0",
        "  return a != null && low(a.Name) == \"x\"",
        "  return a != null ? low(a.Name) : \"\"",
        "  return a == null ? \"\" : low(a.Name)",
        "  return a == null || low(a.Name) == \"x\"",
        "  if (exists(m.Current) && low(m.Current.Name) == \"x\") { return 1 }\n  return 0",
        "  return exists(m.Current) && low(m.Current.Name) == \"x\"",
        "  if (m.Topic != null && low(m.Topic) == \"x\") { return 1 }\n  return 0",
        "  return m.Topic == null || low(m.Topic) == \"x\"",
        "  if (m.Name == \"a\") { return 0 } else if (a != null && low(a.Name) == \"x\") { return 1 }\n  return 2",
        // A collection operation runs as a call too.
        "  return a != null && count(map([a.Name], (x) => x)) > 0",
        // Further right, past another call: the proof still holds there.
        "  return a != null && low(a.Name) == \"x\" && low(a.Name) != \"y\"",
    ]);
    assert_refused(&[
        // The call runs before the test.
        "  if (low(a.Name) == \"x\" && a != null) { return 1 }\n  return 0",
        // Under `||` the right side runs when the test failed.
        "  return a != null || low(a.Name) == \"x\"",
        "  return m.Topic != null || low(m.Topic) == \"x\"",
        // The other arm of a conditional.
        "  return a != null ? \"\" : low(a.Name)",
        // A test of one field proves no other.
        "  return m.Topic != null && low(a.Name) == \"x\"",
        // No test at all.
        "  return low(a.Name)",
    ]);
}

/// A test proves a path, as TypeScript narrows `a.b.c`: past a record held
/// in a field (`m.Row.Score`), through any number of them, and through a
/// name the held record is bound to (`r = m.Row`). A path's proof proves
/// each field before it too.
#[test]
fn a_test_proves_a_path_through_records_held_in_fields() {
    assert_clean(&[
        "  if (m.Row != null && m.Row.Score != null && m.Row.Score > 3) { return 1 }\n  return 0",
        "  return exists(m.Row) && m.Row.Score != null && m.Row.Score > 3",
        "  if (exists(m.Row)) {\n    if (m.Row.Score != null) {\n      if (m.Row.Score > 3) { return 1 }\n    }\n  }\n  return 0",
        "  if (m.Row == null) { return 0 }\n  if (m.Row.Score == null) { return 0 }\n  return m.Row.Score > 3",
        "  if (m.Row?.Score != null) { return m.Row.Score > 3 }\n  return false",
        "  if (m.Row?.Owner?.Score != null) { return m.Row.Owner.Score > 3 }\n  return false",
        "  return exists(m.Row) && exists(m.Row.Owner) && m.Row.Owner.Score != null && m.Row.Owner.Score > 3",
        "  if (exists(m.Row) && m.Row.Stage != null) { write s-[:Messages]-> { Name: m.Row.Stage } }\n  return 0",
        // A record a walk found, then a record it holds.
        "  return a != null && a.Row != null && a.Row.Score != null && a.Row.Score > 3",
        "  return a != null && a.Current != null && a.Current.Current != null && low(a.Current.Current.Name) == \"x\"",
        // With a call on the right: the game's `exists(c.Previous) && f(c.Previous.Stage)`.
        "  if (exists(m.Row) && m.Row.Stage != null && low(m.Row.Stage) == \"applied\") { return 1 }\n  return 0",
        "  if (exists(m.Row)) {\n    if (m.Row.Stage != null) { return low(m.Row.Stage) }\n  }\n  return \"\"",
        // A name bound to a held record: `a = c.Previous`, then `a != null && a.X != null && a.X.Y`.
        "  p = m.Current\n  return p != null && p.Current != null && low(p.Current.Name) == \"x\"",
        "  r = m.Row\n  if (r != null && r.Score != null && r.Score > 3) { return 1 }\n  return 0",
        "  r = m.Row\n  if (r?.Score != null) { return r.Score > 3 }\n  return false",
        "  r = m.Row\n  if (r == null) { return 0 }\n  if (r.Score == null) { return 0 }\n  return r.Score > 3",
        "  r = m.Row\n  if (r != null && r.Owner != null && r.Owner.Score != null) { return r.Owner.Score > 3 }\n  return false",
    ]);
    assert_refused(&[
        // A field read off `a.X` with no test of `a.X`: TypeScript refuses it too.
        "  return exists(m.Row) && m.Row.Score > 3",
        "  return m.Row != null && m.Row.Owner.Stage == \"x\"",
        "  p = m.Current\n  return p != null && p.Current.Name == \"x\"",
        // The wrong connective.
        "  return m.Row.Score != null || m.Row.Score > 3",
        // Another field, another held record, another path.
        "  return m.Row?.Stage != null && m.Row.Score > 3",
        "  return exists(m.Row) && m.Row.Score != null && m.Current.Score > 3",
        "  return m.Row?.Owner?.Score != null && m.Row.Score > 3",
        // A name's proof is not the field's it was copied from.
        "  r = m.Row\n  if (r?.Score != null) { return m.Row.Score > 3 }\n  return false",
        // A call's result is never narrowed: each call answers anew.
        "  return first(s-[h:Messages ORDER BY h.Name]->)?.Row != null && first(s-[h:Messages ORDER BY h.Name]->).Row.Score > 3",
    ]);
}

/// A read through a record held past another names the whole path, so its
/// suggested test is one that checks.
#[test]
fn a_refused_deep_read_names_the_path_it_reads_through() {
    assert_eq!(
        errors("  return m.Row != null && m.Row.Owner.Stage == \"x\""),
        ["MOV_ABSENT_REQUIRED 'm.Row.Owner' may be absent, and 'm.Row.Owner.Stage' reads through it. Read it with `m.Row.Owner?.Stage` (absent when 'm.Row.Owner' is), or test it first: `exists(m.Row.Owner) && m.Row.Owner.Stage …`, or read it inside `if (exists(m.Row.Owner)) { … }`. (see handbook: front#maybe-absent)"]
    );
    assert_clean(&["  return m.Row != null && exists(m.Row.Owner) && m.Row.Owner.Stage == \"x\""]);
}
