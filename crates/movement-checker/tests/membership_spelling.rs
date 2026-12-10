//! List membership and text containment are the calls inside a walk's
//! brackets as outside them (0.17): `List.includes(xs, v)`,
//! `Text.includes(t, v)`. The retired `CONTAINS` takes the call its left
//! side's type decides; a value `IN` a field of the hop's record takes
//! `List.includes`. A fix is safe only where the rewritten walk lowers to
//! the tree the old one did, which each test compares; every printed fix
//! checks clean in place of what it replaces.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"mail":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
  "Message":{"properties":{"Subject":"text","Labels":{"kind":"list","of":"text"},"Data":"json"},"edges":{"Team":{"target":"Member"}}},
  "Member":{"properties":{"Tags":{"kind":"list","of":"text"}},"edges":{}}},
  "collections":{"Messages":{"target":"Message"}},"writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

fn source(where_: &str) -> String {
    format!("import {{ mail as mail_module }} from adapters\nmail = connect mail_module\nfunction go(s: <text>, ls: <text[]>) {{\n  xs = mail-[m:Messages WHERE {where_}]->\n  return count(xs)\n}}\n")
}

fn diagnostics(where_: &str) -> Vec<Diagnostic> {
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source(where_), &catalog, options).unwrap().into_iter().filter(|d| d.is_error()).collect()
}

/// The walk's lowered tree, as every reader of a WHERE sees it.
fn lowered(where_: &str) -> serde_json::Value {
    let walk = format!("mail-[m:Messages WHERE {where_}]->");
    let tree = movement_parser::expr::parse_expression(&walk).unwrap();
    serde_json::to_value(movement_parser::lowering::lower_expression(&tree, &walk).unwrap()).unwrap()
}

/// The one retirement `where_` draws: its message, its fix's text, and
/// whether `upgrade` applies it unasked.
fn retired(where_: &str) -> (String, Option<String>, bool) {
    let found = diagnostics(where_);
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_V5_SPELLING"], "{where_}: {found:#?}");
    let fix = found[0].fix.as_ref();
    let text = fix.map(|f| f["edits"][0]["text"].as_str().unwrap().to_string());
    let safe = fix.is_some_and(|f| f.get("safe") == Some(&serde_json::json!(true)));
    (found[0].message.clone(), text, safe)
}

#[test]
fn contains_on_a_list_field_is_list_includes_and_lowers_to_the_same_tree() {
    let old = "m.Labels CONTAINS \"u\"";
    let (message, fix, safe) = retired(old);
    assert_eq!(message, "the retired spelling `CONTAINS` is written `List.includes(xs, v)` for a list");
    assert_eq!(fix.as_deref(), Some("List.includes(m.Labels, \"u\")"));
    assert!(safe);
    assert_eq!(lowered("List.includes(m.Labels, \"u\")"), lowered(old));
    assert_eq!(diagnostics("List.includes(m.Labels, \"u\")"), vec![]);
}

#[test]
fn contains_on_a_text_field_is_text_includes_and_lowers_to_the_same_tree() {
    let old = "m.Subject CONTAINS \"s\"";
    let (message, fix, safe) = retired(old);
    assert_eq!(message, "the retired spelling `CONTAINS` is written `Text.includes(t, v)` for text");
    assert_eq!(fix.as_deref(), Some("Text.includes(m.Subject, \"s\")"));
    assert!(safe);
    assert_eq!(lowered("Text.includes(m.Subject, \"s\")"), lowered(old));
    assert_eq!(diagnostics("Text.includes(m.Subject, \"s\")"), vec![]);
}

/// Every `IN` inside brackets but a field of the record against a list is
/// retired. Typed a list, its call is `List.includes(xs, v)`: one node with
/// the old spelling, so the fix is safe.
#[test]
fn a_value_in_a_list_is_list_includes_and_lowers_to_the_same_tree() {
    for (old, new) in [
        ("\"u\" IN m.Labels", "List.includes(m.Labels, \"u\")"),
        ("s IN m.Labels", "List.includes(m.Labels, s)"),
        ("Text.lower(s) IN m.Labels", "List.includes(m.Labels, Text.lower(s))"),
        ("\"u\" IN ls", "List.includes(ls, \"u\")"),
        ("Text.lower(s) IN [\"a\", \"b\"]", "List.includes([\"a\", \"b\"], Text.lower(s))"),
        ("m.Subject IN m.Labels", "List.includes(m.Labels, m.Subject)"),
    ] {
        let found = diagnostics(old);
        assert_eq!(found.len(), 1, "{old}: {found:#?}");
        assert_eq!(found[0].message, "the retired spelling `IN` is written `List.includes(xs, v)` for a list");
        let fix = found[0].fix.as_ref().unwrap();
        assert_eq!(fix["edits"][0]["text"], new, "{old}");
        assert_eq!(fix["safe"], serde_json::json!(true), "{old}");
        assert_eq!(lowered(new), lowered(old), "{old}");
        assert_eq!(diagnostics(new), vec![], "{new}");
    }
    // The fix is the test's own text, wherever it stands.
    let found = diagnostics("NOT (\"u\" IN m.Labels) AND m.Subject == \"x\"");
    assert_eq!(found[0].fix.as_ref().unwrap()["edits"][0]["text"], "List.includes(m.Labels, \"u\")");
    let (old, new) = ("NOT (\"u\" IN m.Labels) AND m.Subject == \"x\"", "NOT (List.includes(m.Labels, \"u\")) AND m.Subject == \"x\"");
    assert_eq!(lowered(new), lowered(old));
    assert_eq!(diagnostics(new), vec![]);
    // A field against written values, or a list from scope, keeps `IN`.
    assert_eq!(diagnostics("m.Subject IN [\"a\", \"b\"]"), vec![]);
    assert_eq!(diagnostics("m.Subject IN ls"), vec![]);
}

/// `IN` over text never matched (the engine's `in` is false unless its
/// right side is a list), where `Text.includes` tests for a part of the
/// text: the fix changes what the test answers, so it waits for `--all`.
#[test]
fn a_value_in_text_is_text_includes_and_waits_for_all() {
    for (old, new) in [("\"u\" IN m.Subject", "Text.includes(m.Subject, \"u\")"), ("\"u\" IN s", "Text.includes(s, \"u\")")] {
        let (message, fix, safe) = retired(old);
        assert_eq!(message, "the retired spelling `IN` is written `Text.includes(t, v)` for text; the old test never matched text, where `Text.includes` tests for a part of it, so `listen-fire upgrade --all` applies it");
        assert_eq!(fix.as_deref(), Some(new));
        assert!(!safe, "{old}");
        assert_eq!(diagnostics(new), vec![], "{new}");
    }
}

/// A right side of no known kind (a JSON value) gets no call chosen for
/// it: one diagnostic, naming both, with no fix.
#[test]
fn in_over_a_value_of_no_known_kind_names_both_calls() {
    let found = diagnostics("\"u\" IN m.Data");
    let retired: Vec<_> = found.iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
    assert_eq!(retired.len(), 1, "{found:#?}");
    assert_eq!(retired[0].message, "the retired spelling `IN` is written `List.includes(xs, v)` for a list and `Text.includes(t, v)` for text");
    assert!(retired[0].fix.is_none());
}

/// The operands are copied as written: their spaces, their parentheses, a
/// nested call.
#[test]
fn a_fix_copies_its_operands_verbatim() {
    let old = "( m.Labels ) CONTAINS Text.lower( s )";
    let (_, fix, safe) = retired(old);
    let new = "List.includes(( m.Labels ), Text.lower( s ))";
    assert_eq!(fix.as_deref(), Some(new));
    assert!(safe);
    assert_eq!(lowered(new), lowered(old));
    assert_eq!(diagnostics(new), vec![]);
    let old = "Text.lower( s )  IN  m.Labels";
    let found = diagnostics(old);
    assert_eq!(found[0].fix.as_ref().unwrap()["edits"][0]["text"], "List.includes(m.Labels, Text.lower( s ))");
}

/// A value that reads the hop's record too is left `in` by the lowering, so
/// `List.includes` there is not the tree `CONTAINS` built: the fix waits
/// for `--all`.
#[test]
fn a_value_read_off_the_record_waits_for_all() {
    let old = "m.Labels CONTAINS m.Subject";
    let (_, fix, safe) = retired(old);
    let new = "List.includes(m.Labels, m.Subject)";
    assert_eq!(fix.as_deref(), Some(new));
    assert!(!safe);
    assert_ne!(lowered(new), lowered(old));
    assert_eq!(diagnostics(new), vec![]);
    // `IN` with such a value reads into the same node as its call: safe.
    let found = diagnostics("m.Subject IN m.Labels");
    assert_eq!(found[0].fix.as_ref().unwrap()["safe"], serde_json::json!(true));
    assert_eq!(lowered(new), lowered("m.Subject IN m.Labels"));
}

/// Where the left side's type is not known to be text or a list (a JSON
/// value), no call is chosen for the author: the message names both.
#[test]
fn contains_on_a_value_of_no_known_kind_names_both_calls() {
    let found = diagnostics("m.Data CONTAINS \"u\"");
    let retired: Vec<_> = found.iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
    assert_eq!(retired.len(), 1, "{found:#?}");
    assert_eq!(retired[0].message, "the retired spelling `CONTAINS` is written `Text.includes(t, v)` for text and `List.includes(xs, v)` for a list");
    assert!(retired[0].fix.is_none());
}

/// Either call given the other kind is a misuse, inside the brackets as
/// outside them.
#[test]
fn either_call_on_the_other_kind_is_a_misuse_inside_the_brackets() {
    let found = diagnostics("Text.includes(m.Labels, \"u\")");
    assert_eq!(found.iter().map(|d| (d.code.as_str(), d.message.as_str())).collect::<Vec<_>>(), [("MOV_BUILTIN_ARG_TYPE", "`Text.includes` takes text; a list holds a value by `List.includes(xs, v)`")]);
    let found = diagnostics("List.includes(m.Subject, \"u\")");
    assert_eq!(found.iter().map(|d| (d.code.as_str(), d.message.as_str())).collect::<Vec<_>>(), [("MOV_BUILTIN_ARG_TYPE", "`List.includes` takes a list; text holds text by `Text.includes(t, v)`")]);
}

/// In a hop with an alias a name written bare is a variable, a value like
/// any other: a list the movement holds tested for it is one tree however
/// it is spelled, so the fix is safe. In a hop with no alias the bare name
/// may be the record's field, which the lowering keeps on the left of
/// `in`: there the call is not the tree `CONTAINS` built, and the fix
/// waits for `--all`.
#[test]
fn a_bare_name_in_a_hop_with_an_alias_is_a_value() {
    let old = "ls CONTAINS s";
    let (_, fix, safe) = retired(old);
    let new = "List.includes(ls, s)";
    assert_eq!(fix.as_deref(), Some(new));
    assert!(safe, "{old}");
    assert_eq!(lowered(new), lowered(old));
    assert_eq!(lowered("s IN ls"), lowered(old));
    assert_eq!(diagnostics(new), vec![]);
    let unaliased = |where_: &str| source(where_).replace("[m:Messages", "[:Messages");
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let found: Vec<Diagnostic> = check_source(&unaliased(old), &catalog, options).unwrap().into_iter().filter(|d| d.is_error()).collect();
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].fix.as_ref().unwrap()["edits"][0]["text"], new);
    assert_eq!(found[0].fix.as_ref().unwrap().get("safe"), None, "{found:#?}");
}

/// On a source whose edges carry properties of their own, one read bare in
/// a hop with an alias is not taken for the edge's: it draws the walk
/// field finding, as any bare name no variable binds does. The edge's
/// property is read `edge.Role`, a value that reads nothing off the record,
/// so its membership is `contains`, the list on the left (the engine's to
/// test, which reads `edge.Role` off the edge first).
#[test]
fn an_edge_property_is_read_through_edge_not_bare() {
    let catalog = CatalogSnapshot::load(&CATALOG.replace(r#""writableRoots":{}"#, r#""writableRoots":{},"edgesCarryProperties":true"#)).unwrap();
    let options = || CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let errors = |where_: &str| -> Vec<Diagnostic> { check_source(&source(where_), &catalog, options()).unwrap().into_iter().filter(|d| d.is_error()).collect() };
    let bare = errors("Role IN [\"a\", \"b\"]");
    assert_eq!(bare.len(), 1, "{bare:#?}");
    assert!(bare[0].message.starts_with("a walk's field is read through the hop's alias: `m.Role`"), "{bare:#?}");
    assert_eq!(errors("List.includes([\"a\", \"b\"], edge.Role)"), vec![]);
    let tree = lowered("edge.Role IN [\"a\", \"b\"]");
    let where_ = &tree["steps"][0]["expressionFilter"];
    assert_eq!((&where_["op"], &where_["left"]["type"], &where_["right"]["type"]), (&serde_json::json!("contains"), &serde_json::json!("list"), &serde_json::json!("edge_property")), "{tree}");
}

/// A field written bare on the left of `IN`, in a hop with no alias: the
/// walk field finding is the one diagnostic (its fix the alias read, after
/// which the test is the shape `IN` keeps). The retired `IN` finding is
/// not drawn beside it, whose fix would overlap. So with an alias, and
/// with the field written bare on either side of a `CONTAINS`.
#[test]
fn a_field_written_bare_in_a_membership_draws_only_the_walk_field_finding() {
    let unaliased = |where_: &str| source(where_).replace("[m:Messages", "[:Messages");
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let errors = |text: &str| -> Vec<Diagnostic> {
        let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
        check_source(text, &catalog, options).unwrap().into_iter().filter(|d| d.is_error()).collect()
    };
    for text in [unaliased("Subject IN [\"Won\", \"Lost\"]"), source("Subject IN [\"Won\", \"Lost\"]"), unaliased("Labels CONTAINS \"u\""), unaliased("ls CONTAINS Subject")] {
        let found = errors(&text);
        assert_eq!(found.len(), 1, "{text}: {found:#?}");
        assert!(found[0].message.starts_with("a walk's field is read through the hop's alias"), "{text}: {found:#?}");
    }
    // A name the scope binds is a variable: the retirement stands.
    assert_eq!(errors(&unaliased("s IN [\"Won\", \"Lost\"]")).iter().map(|d| d.message.as_str()).collect::<Vec<_>>(), ["the retired spelling `IN` is written `List.includes(xs, v)` for a list"]);
}

/// A walk nested in the WHERE is read by its own hops: a value `IN` its
/// hop's list field takes `List.includes`, safe, the same tree, the fix
/// clean in place.
#[test]
fn a_walk_nested_in_the_where_gets_the_call_by_its_own_hops() {
    let old = "exists(m-[t:Team WHERE \"u\" IN t.Tags]->)";
    let (message, fix, safe) = retired(old);
    assert_eq!(message, "the retired spelling `IN` is written `List.includes(xs, v)` for a list");
    assert_eq!(fix.as_deref(), Some("List.includes(t.Tags, \"u\")"));
    assert!(safe);
    let new = "exists(m-[t:Team WHERE List.includes(t.Tags, \"u\")]->)";
    assert_eq!(lowered(new), lowered(old));
    assert_eq!(diagnostics(new), vec![]);
}

/// The walk field fix on a source whose edges carry properties of their
/// own: `Stage` written bare becomes `m.Stage`, and both lower to the one
/// read of the walked edge (`edge_property`), told apart only by `fieldOnly`,
/// which skips a variable of that name (the finding is drawn only where no
/// variable binds it). The engine reads that node off the edge's inline
/// properties first, then the record's field, whichever is written
/// (traverse.rs `scoped_field`; embed/membership.rs pins the run), so the
/// fix keeps the meaning and is safe.
#[test]
fn the_walk_field_fix_reads_the_edge_first_as_the_bare_name_did() {
    let catalog = CatalogSnapshot::load(&CATALOG.replace(r#""writableRoots":{}"#, r#""writableRoots":{},"edgesCarryProperties":true"#)).unwrap();
    let options = || CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let errors = |where_: &str| -> Vec<Diagnostic> { check_source(&source(where_), &catalog, options()).unwrap().into_iter().filter(|d| d.is_error()).collect() };
    let bare = errors("Subject == \"Won\"");
    assert_eq!(bare.len(), 1, "{bare:#?}");
    let fix = bare[0].fix.as_ref().unwrap();
    assert_eq!((&fix["edits"][0]["text"], fix.get("safe")), (&serde_json::json!("m.Subject"), Some(&serde_json::json!(true))), "{bare:#?}");
    assert_eq!(errors("m.Subject == \"Won\""), vec![]);
    let read = |where_: &str| lowered(where_)["steps"][0]["expressionFilter"]["left"].clone();
    assert_eq!(read("Subject == \"Won\""), serde_json::json!({ "type": "edge_property", "propertyTypeId": "Subject" }));
    assert_eq!(read("m.Subject == \"Won\""), serde_json::json!({ "type": "edge_property", "propertyTypeId": "Subject", "fieldOnly": true }));
    assert_eq!(read("edge.Subject == \"Won\""), read("Subject == \"Won\""));
}
