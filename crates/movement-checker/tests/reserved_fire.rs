//! `fire` is reserved from 0.17 (plans/0.17-2026-11-24/DECISIONS.md, "`fire`
//! becomes a reserved word"): a name called `fire` is refused wherever a
//! program names something, with the rename to `fired` that `listen-fire
//! upgrade` applies. The other words that start a statement are refused the
//! same way, a parameter or a function included.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const NONE: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;
const CODE: &str = "MOV_V5_HIDES_BUILTIN";

fn check_with(source: &str, catalog: &str) -> Vec<Diagnostic> {
    let catalog = CatalogSnapshot::load(catalog).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(source, &catalog, options).unwrap_or_else(|e| panic!("{source:?}: {}", e.message))
}

fn refusals(found: &[Diagnostic]) -> Vec<&Diagnostic> {
    found.iter().filter(|d| d.code == CODE).collect()
}

/// `source` with `fix`'s edits applied (ASCII text: a column is a byte).
fn applied(source: &str, fix: &serde_json::Value) -> String {
    let lines: Vec<&str> = source.split('\n').collect();
    let offset = |at: &serde_json::Value| {
        let (line, col) = (at["line"].as_u64().unwrap() as usize, at["col"].as_u64().unwrap() as usize);
        lines[..line - 1].iter().map(|l| l.len() + 1).sum::<usize>() + col - 1
    };
    let mut edits: Vec<(usize, usize, String)> = fix["edits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (offset(&e["span"]["start"]), offset(&e["span"]["end"]), e["text"].as_str().unwrap().to_string()))
        .collect();
    edits.sort_by_key(|e| std::cmp::Reverse(e.0));
    let mut out = source.to_string();
    for (from, to, text) in edits {
        out.replace_range(from..to, &text);
    }
    out
}

fn safe(fix: &serde_json::Value) -> bool {
    fix["safe"].as_bool().unwrap_or(false)
}

/// The one refusal of `source`, its message's opening, and the source its
/// fix rewrites it to with whether the fix is safe.
fn renamed(source: &str) -> (String, bool) {
    let found = check_with(source, NONE);
    let refused = refusals(&found);
    assert_eq!(refused.len(), 1, "{source:?}: {found:#?}");
    assert!(refused[0].message.starts_with("'fire' starts a new run, so it can't be a name: call the value something else, such as `fired`"), "{}", refused[0].message);
    let fix = refused[0].fix.as_ref().unwrap_or_else(|| panic!("{source:?}: no fix: {:#?}", refused[0]));
    (applied(source, fix), safe(fix))
}

#[test]
fn a_binding_called_fire_is_renamed_with_every_read_of_it_unasked() {
    let source = "function go(t: <text>) {\n  fire = t\n  a = fire\n  b = { fire: fire, n: Text.length(fire) }\n  return \"${fire} fire\"\n}";
    let (rewritten, safe) = renamed(source);
    assert_eq!(rewritten, "function go(t: <text>) {\n  fired = t\n  a = fired\n  b = { fire: fired, n: Text.length(fired) }\n  return \"${fired} fire\"\n}");
    assert!(safe);
    assert!(refusals(&check_with(&rewritten, NONE)).is_empty(), "{rewritten}");
}

#[test]
fn a_parameter_a_closure_s_parameter_and_an_alias_called_fire_are_renamed_unasked() {
    let (rewritten, safe) = renamed("function go(fire: <text>) {\n  return Text.upper(fire)\n}");
    assert_eq!(rewritten, "function go(fired: <text>) {\n  return Text.upper(fired)\n}");
    assert!(safe);
    let (rewritten, safe) = renamed("function go(t: <text>) {\n  f = (fire: <text>) => Text.upper(fire)\n  return f(t)\n}");
    assert_eq!(rewritten, "function go(t: <text>) {\n  f = (fired: <text>) => Text.upper(fired)\n  return f(t)\n}");
    assert!(safe);
    let (rewritten, safe) = renamed("function go(ts: <text[]>) {\n  return map(ts, (fire) => Text.upper(fire))\n}");
    assert_eq!(rewritten, "function go(ts: <text[]>) {\n  return map(ts, (fired) => Text.upper(fired))\n}");
    assert!(safe);
}

const CRM: &str = r#"{"adapters":{
  "crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Person":{"properties":{"Email":"text","fire":"text"},"edges":{}}},
    "collections":{"People":{"target":"Person"}},"writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;

#[test]
fn an_alias_called_fire_is_renamed_and_a_field_called_fire_is_left() {
    let source = "import { crm } from adapters\nc = connect crm\nfunction go(t: <text>) {\n  return count(c-[fire:People WHERE fire.Email == t AND fire.fire == t]->)\n}";
    let found = check_with(source, CRM);
    let refused = refusals(&found);
    assert_eq!(refused.len(), 1, "{found:#?}");
    let fix = refused[0].fix.as_ref().expect("a fix");
    assert!(safe(fix));
    assert_eq!(
        applied(source, fix),
        "import { crm } from adapters\nc = connect crm\nfunction go(t: <text>) {\n  return count(c-[fired:People WHERE fired.Email == t AND fired.fire == t]->)\n}"
    );
}

#[test]
fn a_function_called_fire_is_renamed_only_when_asked() {
    let source = "function fire(t: <text>) {\n  return 1\n}\nfunction go(t: <text>) {\n  n = fire(t)\n  fire fire(t)\n}\nlisten to manual-[:Invocations]-> fire go";
    let (rewritten, safe) = renamed(source);
    assert_eq!(rewritten, "function fired(t: <text>) {\n  return 1\n}\nfunction go(t: <text>) {\n  n = fired(t)\n  fire fired(t)\n}\nlisten to manual-[:Invocations]-> fire go");
    assert!(!safe, "something outside the file may name a function");
}

#[test]
fn a_fire_statement_beside_a_binding_called_fire_keeps_its_word() {
    let source = "function go(t: <text>) {\n  fire = t\n  fire Log(fire)\n}\nfunction Log(t: <text>) {\n  return 1\n}";
    let (rewritten, safe) = renamed(source);
    assert_eq!(rewritten, "function go(t: <text>) {\n  fired = t\n  fire Log(fired)\n}\nfunction Log(t: <text>) {\n  return 1\n}");
    assert!(safe);
}

#[test]
fn two_names_called_fire_in_two_functions_are_each_renamed() {
    let source = "function a(fire: <text>) {\n  return fire\n}\nfunction b(t: <text>) {\n  fire = t\n  return fire\n}";
    let found = check_with(source, NONE);
    let refused = refusals(&found);
    assert_eq!(refused.len(), 2, "{found:#?}");
    assert_eq!(applied(source, refused[0].fix.as_ref().unwrap()), "function a(fired: <text>) {\n  return fired\n}\nfunction b(t: <text>) {\n  fire = t\n  return fire\n}");
    assert_eq!(applied(source, refused[1].fix.as_ref().unwrap()), "function a(fire: <text>) {\n  return fire\n}\nfunction b(t: <text>) {\n  fired = t\n  return fired\n}");
}

#[test]
fn a_file_with_a_name_called_fired_is_renamed_by_hand() {
    let source = "function go(fire: <text>) {\n  fired = 1\n  return fire\n}";
    let found = check_with(source, NONE);
    let refused = refusals(&found);
    assert_eq!(refused.len(), 1, "{found:#?}");
    assert!(refused[0].fix.is_none(), "{:#?}", refused[0]);
    assert!(refused[0].message.ends_with("Something in this file is already called `fired`, so rename this one by hand."), "{}", refused[0].message);
}

fn with_files(files: &str) -> String {
    format!(r#"{{"adapters":{{}},"credentials":{{}},"plugins":{{}},"files":{files}}}"#)
}

#[test]
fn an_importer_of_a_function_called_fire_renames_its_import_only_when_asked() {
    let files = with_files(r#"{"lib/a":{"source":"export function fire(t: <text>) {\n  return 1\n}"}}"#);
    let source = "import { fire } from \"lib/a\"\nfunction go(t: <text>) {\n  return fire(t)\n}";
    let found = check_with(source, &files);
    let own: Vec<&Diagnostic> = refusals(&found).into_iter().filter(|d| d.file.is_none()).collect();
    assert_eq!(own.len(), 1, "{found:#?}");
    let fix = own[0].fix.as_ref().expect("a fix");
    assert!(!safe(fix));
    assert_eq!(applied(source, fix), "import { fired } from \"lib/a\"\nfunction go(t: <text>) {\n  return fired(t)\n}");
    // The library's own refusal is reported at the import, its fix its own file's.
    let library: Vec<&Diagnostic> = refusals(&found).into_iter().filter(|d| d.file.is_some()).collect();
    assert_eq!(library.len(), 1, "{found:#?}");
    assert!(library[0].fix.is_none());

    let aliased = "import { fire as f } from \"lib/a\"\nfunction go(t: <text>) {\n  return f(t)\n}";
    let found = check_with(aliased, &files);
    let own: Vec<&Diagnostic> = refusals(&found).into_iter().filter(|d| d.file.is_none()).collect();
    assert_eq!(own.len(), 1, "{found:#?}");
    let fix = own[0].fix.as_ref().expect("a fix");
    assert!(!safe(fix));
    assert_eq!(applied(aliased, fix), "import { fired as f } from \"lib/a\"\nfunction go(t: <text>) {\n  return f(t)\n}");
}

#[test]
fn a_program_with_no_name_called_fire_is_told_nothing_new() {
    let source = "function go(t: <text>) {\n  x = { fire: t }\n  fire Log(x.fire)\n}\nfunction Log(t: <text>) {\n  return \"fire\"\n}\nlisten to manual-[:Invocations]-> fire go";
    assert!(refusals(&check_with(source, NONE)).is_empty());
}

/// The parser refuses `listen = 1`; any other name a statement word is
/// refused by the checker, as a core word is.
#[test]
fn a_statement_word_is_never_a_name() {
    for (source, word) in [
        ("function listen() {\n  return 1\n}", "listen"),
        ("function go(listen: <text>) {\n  return listen\n}", "listen"),
        ("function go(t: <text>) {\n  f = (link: <text>) => link\n  return f(t)\n}", "link"),
        ("function go(ts: <text[]>) {\n  return map(ts, (write) => write)\n}", "write"),
        ("function go(t: <text>) {\n  `delete` = t\n  return 1\n}", "delete"),
    ] {
        let found = check_with(source, NONE);
        let refused = refusals(&found);
        assert_eq!(refused.len(), 1, "{source:?}: {found:#?}");
        assert!(refused[0].message.starts_with(&format!("'{word}' starts a statement, so it can't be a name")), "{}", refused[0].message);
        assert!(refused[0].fix.is_none());
    }
    let found = check_with("import { crm } from adapters\nc = connect crm\nfunction go(t: <text>) {\n  return count(c-[edge:People WHERE edge.Email == t]->)\n}", CRM);
    assert_eq!(refusals(&found).len(), 1, "{found:#?}");
}


#[test]
fn a_walk_block_s_alias_called_fire_is_renamed_with_its_reads() {
    let source = "import { crm } from adapters\nc = connect crm\nfunction go(t: <text>) {\n  c-[fire:People WHERE fire.Email == t]-> {\n    x = fire.Email\n  }\n}";
    let found = check_with(source, CRM);
    let refused = refusals(&found);
    assert_eq!(refused.len(), 1, "{found:#?}");
    let fix = refused[0].fix.as_ref().expect("a fix");
    assert!(safe(fix));
    assert_eq!(applied(source, fix), "import { crm } from adapters\nc = connect crm\nfunction go(t: <text>) {\n  c-[fired:People WHERE fired.Email == t]-> {\n    x = fired.Email\n  }\n}");
}
