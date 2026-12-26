//! A file's top level declares and binds; it runs nothing. Code runs only when
//! an export is run, when a `fire` in another function starts it, or when a
//! listen receives an event, so a statement written at the top of a file that
//! is neither a declaration nor a binding never runs, and is refused.
//!
//! `crm`: Companies, each a Company a program may write, announced as they
//! arrive.

#[path = "support/sides.rs"]
mod sides;
use movement_checker::{CheckOptions, Diagnostic};
use movement_parser::catalog::types::CatalogSnapshot;
use sides::check_source;

const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{"Company":{"properties":{"Id":"text","Name":"text"},"edges":{}}},"collections":{"Companies":{"target":"Company","listenable":true,"identity":"Id","delivery":"connection"}},"writableRoots":{"Company":{"fields":{"Name":"text"},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}}},"credentials":{},"plugins":{}}"#;

const ROOT: &str = "import { crm } from adapters\nc = connect crm\nfunction h() { }\n";

const NEVER_RUNS: &str = "MOV_FILE_STATEMENT_NEVER_RUNS";

fn check(source: &str) -> Vec<Diagnostic> {
    let catalog = CatalogSnapshot::load(CRM).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&format!("{ROOT}{source}"), &catalog, options).unwrap().into_iter().filter(|d| d.severity.is_none()).collect()
}

fn codes(source: &str) -> Vec<String> {
    check(source).into_iter().map(|d| d.code).collect()
}

fn never_runs(source: &str) -> Vec<Diagnostic> {
    check(source).into_iter().filter(|d| d.code == NEVER_RUNS).collect()
}

const NONE: [&str; 0] = [];

/// Each statement a file's top level took clean through 0.18.1, though
/// nothing ran it.
const CLEAN_AND_NEVER_RUN: [&str; 9] = [
    "h()\n",
    "f = () => { }\nf()\n",
    "write c-[:Companies]-> { Name: \"x\" }\n",
    "if (true) { h() }\n",
    "c-[co:Companies]-> { }\n",
    "fail(\"x\")\n",
    "await sleep(1d)\n",
    "map([1], (x: <number>) => { return x })\n",
    "all(h, h)\n",
];

#[test]
fn a_statement_at_the_top_of_a_file_that_never_runs_is_refused() {
    for source in CLEAN_AND_NEVER_RUN {
        assert_eq!(codes(source), [NEVER_RUNS], "{source:?}");
    }
}

#[test]
fn the_refusal_says_how_code_runs_and_where_to_put_the_statement() {
    let [said] = never_runs("h()\n").try_into().unwrap();
    for words in [
        "never runs",
        "an export is explicitly run",
        "a fire statement is executed in another function",
        "a listen receives an event",
        "put it inside a function and run that function's export",
        "fire that function from another function",
        "put it in a listen",
    ] {
        assert!(said.message.contains(words), "{words:?} in {}", said.message);
    }
    assert!(said.message.starts_with("The call 'h(…)'"), "{}", said.message);
    assert_eq!((said.span.start.line, said.span.start.col), (4, 1));
}

/// Every other statement of the file's top level: one already refused under
/// its own code is told once, by that code.
#[test]
fn every_statement_that_is_not_a_declaration_or_a_binding_is_refused() {
    for source in [
        "match c-[:Companies]-> { unique by (Name), Name: \"x\" }\n",
        "unlink c -[:Companies]-> c\n",
        "co = 1\nlink co -[:Companies]-> co\n",
        "co = 1\ndelete co\n",
        "co = 1\nrefresh co\n",
    ] {
        assert_eq!(never_runs(source).len(), 1, "{source:?}: {:?}", codes(source));
    }
    assert_eq!(codes("fire h()\n"), ["MOV_FIRE_OUTSIDE_FUNCTION"]);
    assert_eq!(codes("return 1\n"), ["MOV_RETURN_OUTSIDE_BODY"]);
}

#[test]
fn a_declaration_or_a_binding_at_the_top_of_a_file_stands() {
    for source in [
        "",
        "export function go() { h() }\n",
        "node N { Name: <text> }\n",
        "type T = <text>\n",
        "x = 1\n",
        "f = () => { h() }\n",
        "listen to c-[co:Companies]-> fire Seen {\n  h()\n}\n",
    ] {
        assert_eq!(codes(source), NONE, "{source:?}");
    }
}

/// Wherever a body runs, the statement stands: a function's, a closure's, a
/// listen's, and a walk's block inside one.
#[test]
fn a_statement_in_a_body_stands() {
    for body in CLEAN_AND_NEVER_RUN {
        assert_eq!(codes(&format!("function go() {{\n{body}}}\n")), NONE, "{body:?}");
        assert_eq!(codes(&format!("g = () => {{\n{body}}}\n")), NONE, "{body:?}");
        assert_eq!(codes(&format!("listen to c-[arrived:Companies]-> fire Seen {{\n{body}}}\n")), NONE, "{body:?}");
        assert_eq!(codes(&format!("function go() {{\n  c-[outer:Companies]-> {{\n{body}}}\n}}\n")), NONE, "{body:?}");
    }
}

/// A walk's block at the top of a file is the statement that never runs: it
/// is refused once, and what it holds is not refused again.
#[test]
fn a_walk_at_the_top_of_a_file_is_refused_once() {
    let held = never_runs("c-[co:Companies]-> {\n  h()\n  write c-[:Companies]-> { Name: co.Name }\n}\n");
    let [said] = held.try_into().unwrap();
    assert_eq!(said.span.start.line, 4);
}
