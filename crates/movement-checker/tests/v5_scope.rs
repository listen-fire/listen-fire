//! The current language's semantics the spelling rewrite alone cannot carry
//! (plans/naming-rethink-2026-10-14/5_design.md): old spellings in imported
//! libraries reported at the import; a name that hides a built-in; plugins
//! by their exact-case names and package tags.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

fn check_with(source: &str, catalog: &str) -> Vec<Diagnostic> {
    let catalog = CatalogSnapshot::load(catalog).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(source, &catalog, options).unwrap()
}

fn with_files(files: &str) -> String {
    format!(r#"{{"adapters":{{}},"credentials":{{}},"plugins":{{}},"files":{files}}}"#)
}

#[test]
fn a_library_s_old_spellings_are_reported_at_its_import() {
    let files = with_files(r#"{"lib/a":{"source":"export function helper(t: <text>) {\n  return UPPER(t)\n}"}}"#);
    let root = "import { helper } from \"lib/a\"\nfunction go(t: <text>) {\n  x = helper(t)\n}";
    let found = check_with(root, &files);
    let spelling: Vec<_> = found.iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
    assert_eq!(spelling.len(), 1, "{found:#?}");
    assert_eq!(spelling[0].message, "\"lib/a\" line 2: the retired spelling `UPPER` is written `Text.upper`");
    assert_eq!((spelling[0].span.start.line, spelling[0].span.start.col), (1, 1));
    // The library's fix edits its own file, so none is carried to the import.
    assert!(spelling[0].fix.is_none());

    // A library's library: reported at the root import, both paths named.
    let files = with_files(
        r#"{"lib/a":{"source":"import { inner } from \"lib/b\"\nexport function helper(t: <text>) {\n  return inner(t)\n}"},"lib/b":{"source":"export function inner(t: <text>) {\n  return LOWER(t)\n}"}}"#,
    );
    let found = check_with(root, &files);
    let spelling: Vec<_> = found.iter().filter(|d| d.code == "MOV_V5_SPELLING").map(|d| d.message.as_str()).collect();
    assert_eq!(spelling, vec!["\"lib/a\" line 1: \"lib/b\" line 2: the retired spelling `LOWER` is written `Text.lower`"]);
}

const PLUGINS: &str = r#"{"adapters":{},"credentials":{},"plugins":{"fetch_url":{"args":["url"],"requiredArgs":["url"]}}}"#;

fn codes_of(found: &[Diagnostic]) -> Vec<&str> {
    found.iter().map(|d| d.code.as_str()).collect()
}

#[test]
fn a_plugin_is_imported_by_its_exact_camel_case_name_under_5() {
    let new = "import { fetchUrl } from plugins\nfunction go(u: <text>) {\n  fetchUrl(u)\n}";
    // A plugin that declares no row is an ordinary call (22c3e889), run as
    // a statement, since it declares no output.
    let expected = Vec::<&str>::new();
    assert_eq!(codes_of(&check_with(new, PLUGINS)), expected);
    // Under its own name as an alias, too.
    let aliased = "import { fetchUrl as get } from plugins\nfunction go(u: <text>) {\n  get(u)\n}";
    assert_eq!(codes_of(&check_with(aliased, PLUGINS)), expected);
}

#[test]
fn the_catalog_s_key_is_the_old_spelling_under_5() {
    let old = "import { fetch_url } from plugins\nfunction go(u: <text>) {\n  p = fetch_url(u)\n}";
    let found = check_with(old, PLUGINS);
    let spelling: Vec<_> = found.iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
    assert_eq!(spelling.len(), 1, "{found:#?}");
    assert_eq!(spelling[0].message, "the plugin `fetch_url` is imported as `fetchUrl`");
    // The local name is kept, so every call still reads.
    assert_eq!(spelling[0].fix.as_ref().unwrap()["edits"][0]["text"], "fetchUrl as fetch_url");
    let aliased = check_with("import { fetch_url as get } from plugins\n", PLUGINS);
    assert_eq!(aliased.iter().find(|d| d.code == "MOV_V5_SPELLING").unwrap().fix.as_ref().unwrap()["edits"][0]["text"], "fetchUrl");
}

#[test]
fn a_plugin_name_in_another_letter_case_is_unknown_under_5_named_as_written() {
    let found = check_with("import { fetchURL } from plugins\n", PLUGINS);
    let unknown: Vec<_> = found.iter().filter(|d| d.code == "MOV_IMPORT_UNKNOWN").map(|d| d.message.as_str()).collect();
    assert_eq!(unknown, vec!["Unknown plugin 'fetchURL' in 'plugins'"]);
}

const NONE: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;

fn of_code<'d>(found: &'d [Diagnostic], code: &str) -> Vec<&'d str> {
    found.iter().filter(|d| d.code == code).map(|d| d.message.as_str()).collect()
}

#[test]
fn a_call_goes_to_the_name_the_program_binds_under_5() {
    // `upper` is no built-in's name under 5 (`Text.upper` is): binding it
    // hides nothing, and a call to it is the program's own.
    let closure = "function go(t: <text>) {\n  upper = (s: <text>) => s\n  a = upper(t)\n  n = Text.length(upper(t))\n}";
    let found = check_with(closure, NONE);
    assert!(of_code(&found, "MOV_V5_SPELLING").is_empty(), "{found:#?}");
    assert!(of_code(&found, "MOV_FUNCTION_NAME_COLLISION").is_empty(), "{found:#?}");
    let function = "function upper(s: <text>) {\n  return s\n}\nfunction go(t: <text>) {\n  a = upper(t)\n  upper(t)\n}";
    let found = check_with(function, NONE);
    assert!(of_code(&found, "MOV_V5_SPELLING").is_empty() && of_code(&found, "MOV_FUNCTION_NAME_COLLISION").is_empty(), "{found:#?}");
}

#[test]
fn an_unbound_old_name_is_still_refused_under_5() {
    let found = check_with("function go(t: <text>) {\n  a = upper(t)\n}", NONE);
    assert_eq!(of_code(&found, "MOV_V5_SPELLING"), vec!["the retired spelling `upper` is written `Text.upper`"]);
    // Bound in an inner block only: not where the call is written.
    let inner = "function go(t: <text>) {\n  if (t == \"a\") {\n    upper = (s: <text>) => s\n  }\n  n = upper(t)\n}";
    assert_eq!(of_code(&check_with(inner, NONE), "MOV_V5_SPELLING").len(), 1);
}

/// Every word a binding cannot take, as both refusals list it.
const WORDS: &str = "Words that can't be names: ai, all, and, await, Boolean, callback, coalesce, contains, count, Currency, Date, DateTime, delete, Dict, edge, else, end, exists, export, extract, extractOne, fail, false, File, filter, fire, first, function, if, import, in, Json, link, List, listen, map, members, movement, not, null, Number, only, or, race, reduce, refresh, return, run, shape, sleep, sort, Text, then, true, unlink, until, Url, write";

#[test]
fn a_name_that_hides_a_core_word_or_a_namespace_is_refused_under_5_for_now() {
    let found = check_with("function go(count: <number>) {\n  Text = 3\n  Map = 3\n  upper = 3\n}", NONE);
    assert_eq!(
        of_code(&found, "MOV_V5_HIDES_BUILTIN"),
        vec![
            format!("'count' is the core word `count`, so it can't be a name: call the value something else, such as `theCount`, here and where it is read. {WORDS}"),
            format!("'Text' is the namespace `Text`, so it can't be a name: call the value something else, such as `theText`, here and where it is read. {WORDS}"),
        ]
    );
    // `all` (the join) is one of them, and the list a reader is given says so.
    let found = check_with("function go(t: <text>) {\n  all = [t]\n}", NONE);
    assert_eq!(of_code(&found, "MOV_V5_HIDES_BUILTIN"), vec![format!("'all' is the core word `all`, so it can't be a name: call the value something else, such as `theAll`, here and where it is read. {WORDS}")]);
    // A word the expression grammar reads as itself, in any letter case, is
    // never read back as the name: `true = 5` left every later `true` the
    // literal, and `in = 5` a name no expression could read.
    let found = check_with("function go(t: <text>) {\n  true = 5\n  in = 1\n}", NONE);
    assert_eq!(
        of_code(&found, "MOV_V5_HIDES_BUILTIN"),
        vec![
            format!("'true' is the literal `true`, so it can't be a name: call the value something else, such as `theTrue`, here and where it is read. {WORDS}"),
            format!("'in' is the expression word `in`, so it can't be a name: call the value something else, such as `theIn`, here and where it is read. {WORDS}"),
        ]
    );
    for word in ["false", "null", "Null", "end", "not", "then", "and", "or", "contains", "AND", "Then"] {
        let found = check_with(&format!("function go(t: <text>) {{\n  {word} = 5\n}}"), NONE);
        assert_eq!(of_code(&found, "MOV_V5_HIDES_BUILTIN").len(), 1, "{word}: {found:#?}");
        let found = check_with(&format!("function go({word}: <text>) {{\n  return 1\n}}"), NONE);
        assert_eq!(of_code(&found, "MOV_V5_HIDES_BUILTIN").len(), 1, "a parameter {word}: {found:#?}");
    }
    // A function by a core word's name: reported once, as hiding it.
    let found = check_with("function first(s: <text>) {\n  return 1\n}", NONE);
    assert_eq!(codes_of(&found).iter().filter(|c| c.starts_with("MOV_V5_HIDES") || c.starts_with("MOV_FUNCTION_NAME")).count(), 1, "{found:#?}");
}
