//! The URL built ins modelled on Gleam's `uri`: each checks clean on the
//! values it takes, its answer is typed `| null` where Gleam answers an
//! error, a text that may be absent is passed on by the ones that read a
//! text and answer absent, and a spelling of another language is answered
//! with the built in's name.

use movement_checker::query::analyze;
use movement_checker::{CheckOptions, Diagnostic, Severity, check_source};
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;

const HEAD: &str = "function go(t: <text>, n: <number>, ys: <text[]>, maybe: <text | null>) {\n";

fn source(body: &str) -> String {
    format!("{HEAD}{body}\n  return 1\n}}\n")
}

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

fn told(body: &str) -> Vec<Diagnostic> {
    let source = source(body);
    check_source(&source, &CatalogSnapshot::load(CATALOG).unwrap(), options())
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity != Some(Severity::Info))
        .collect()
}

fn codes(body: &str) -> Vec<String> {
    told(body).into_iter().map(|d| d.code).collect()
}

fn messages(body: &str) -> Vec<String> {
    told(body).into_iter().map(|d| d.message).collect()
}

fn type_of(body: &str, name: &str) -> String {
    let source = source(body);
    let program = movement_parser::stmt::parse_program(&source, false).unwrap();
    let analysis = analyze(&program, &CatalogSnapshot::load(CATALOG).unwrap(), options());
    let last = source.lines().count() - 1;
    let id = analysis.resolve(Loc { line: last, col: 3 }, name).unwrap_or_else(|| panic!("{name} is not bound"));
    analysis.type_text(id).unwrap_or_else(|| panic!("{name} is untyped"))
}

const PARTS: &str = "{ scheme?: text, userinfo?: text, host?: text, port?: number, path: text, query?: text, fragment?: text }";

#[test]
fn each_url_built_in_checks_clean_and_is_typed_as_gleam_answers() {
    let typed: [(&str, String); 9] = [
        ("Url.parse(t)", format!("{PARTS} | null")),
        ("Url.toText({ scheme: \"http\", host: \"example.com\", path: \"/\" })", "text".into()),
        ("Url.origin(t)", "text | null".into()),
        ("Url.merge(t, \"../x\")", "text | null".into()),
        ("Url.pathSegments(t)", "text[]".into()),
        ("Url.parseQuery(t)", "[text, text][] | null".into()),
        ("Url.queryToText([[\"a\", \"b\"]])", "text".into()),
        ("Url.percentEncode(t)", "text".into()),
        ("Url.percentDecode(t)", "text | null".into()),
    ];
    for (call, ty) in typed {
        let body = format!("  v = {call}");
        assert_eq!(codes(&body), Vec::<String>::new(), "{call}");
        assert_eq!(type_of(&body, "v"), ty, "{call}");
    }
}

#[test]
fn an_answer_that_may_be_absent_must_be_handled_before_it_is_read() {
    assert_eq!(codes("  v = Text.startsWith(Url.percentDecode(t), \"x\")"), vec!["MOV_ABSENT_REQUIRED"]);
    assert_eq!(codes("  v = Text.startsWith(Url.percentDecode(t) ?? \"\", \"x\")"), Vec::<String>::new());
    assert_eq!(codes("  p = Url.parse(t)\n  v = p.host"), vec!["MOV_ABSENT_REQUIRED"]);
}

#[test]
fn the_parts_a_parse_answers_are_read_by_name_once_it_is_handled() {
    let body = "  p = Url.parse(t) ?? { scheme: null, userinfo: null, host: null, port: null, path: \"\", query: null, fragment: null }\n  v = p.path";
    assert_eq!(codes(body), Vec::<String>::new());
    assert_eq!(type_of(body, "v"), "text");
}

#[test]
fn a_text_that_may_be_absent_is_passed_on_by_the_built_ins_that_answer_absent_and_by_percent_encode() {
    assert_eq!(codes("  v = Url.parse(maybe)"), Vec::<String>::new());
    assert_eq!(codes("  v = Url.origin(maybe)"), Vec::<String>::new());
    assert_eq!(codes("  v = Url.merge(maybe, maybe)"), Vec::<String>::new());
    assert_eq!(codes("  v = Url.parseQuery(maybe)"), Vec::<String>::new());
    assert_eq!(codes("  v = Url.percentDecode(maybe)"), Vec::<String>::new());
    assert_eq!(codes("  v = Url.percentEncode(maybe)"), Vec::<String>::new());
    assert_eq!(type_of("  v = Url.percentEncode(maybe)", "v"), "text | null");
    assert_eq!(type_of("  v = Url.percentEncode(t)", "v"), "text");
}

#[test]
fn a_list_of_segments_of_an_absent_text_is_the_empty_list_not_an_absence() {
    assert_eq!(codes("  v = Url.pathSegments(maybe)"), Vec::<String>::new());
    assert_eq!(type_of("  v = Url.pathSegments(maybe)", "v"), "text[]");
}

#[test]
fn a_value_of_another_type_is_refused() {
    assert_eq!(codes("  v = Url.percentEncode(n)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(codes("  v = Url.toText(t)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(codes("  v = Url.merge(t, n)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
}

/// A list of pairs or of lists is a parameter type like any other: one value,
/// or a list whose members are not lists, is refused where it is asked,
/// naming both. The rule is the parameter's, so every function that takes one
/// holds to it.
#[test]
fn a_value_that_is_no_list_of_pairs_is_refused_where_one_is_asked() {
    let refused = |body: &str, given: &str| {
        let said = told(body);
        assert_eq!(said.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_BUILTIN_ARG_TYPE"], "{body}: {said:?}");
        assert!(said[0].message.contains(&format!("takes a list of lists or of pairs, and this is {given}")), "{body}: {said:?}");
    };
    refused("  v = Url.queryToText(t)", "text");
    refused("  v = Url.queryToText(n)", "number");
    refused("  v = Url.queryToText(ys)", "text[]");
    refused("  v = Url.queryToText([\"a\", \"1\"])", "text[]");
    refused("  v = List.unzip(t)", "text");
    refused("  v = List.transpose(ys)", "text[]");
    refused("  v = List.keyFind(n, \"a\")", "number");
    refused("  v = List.flat(ys)", "text[]");
    for taken in [
        "  v = Url.queryToText([[\"a\", \"1\"]])",
        "  v = Url.queryToText([])",
        "  v = Url.queryToText(Url.parseQuery(t) ?? [])",
        "  v = List.unzip([[1, \"a\"], [2, \"b\"]])",
        "  v = List.keyFind([[\"a\", 1]], \"a\")",
        "  v = List.transpose([ys, ys])",
    ] {
        assert_eq!(codes(taken), Vec::<String>::new(), "{taken}");
    }
}

#[test]
fn a_word_of_another_language_names_the_built_in() {
    let said = messages("  v = encodeURIComponent(t)");
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("Unknown function 'encodeURIComponent' — percent encode a text with `Url.percentEncode(text)` — "), "{said:?}");
    let said = messages("  v = Url.percent_decode(t)");
    assert!(said[0].contains("`Url` has no member `percent_decode` — did you mean `Url.percentDecode`?"), "{said:?}");
    let said = messages("  v = Url.toString({ path: \"/\" })");
    assert!(said[0].contains("`Url` has no member `toString` — did you mean `Url.toText`?"), "{said:?}");
}
