//! The list built ins modelled on Gleam's `list` that never look inside their
//! members: each is typed from the list it is given, never per member type;
//! one that reads members by position refuses a list in no order, naming the
//! two forms that work; and one that may answer a long list needs no order.

use movement_checker::query::analyze;
use movement_checker::{CheckOptions, Diagnostic, Severity, check_source};
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;

const HEAD: &str = "function go(t: <text>, n: <number>, xs: <number[]>, ys: <text[]>, xss: <number[][]>, maybe: <(number | null)[]>) {\n  by = List.groupBy([\"a\", \"b\"], (s) => s)\n  pairs = List.zip(ys, xs)\n";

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

/// Each call, and the type of its answer: the list's own member type, in a
/// list, a pair or a tuple, as TypeScript types `take<T>(xs: T[], n: number): T[]`.
const TYPED: [(&str, &str); 23] = [
    ("List.take(xs, 2)", "number[]"),
    ("List.drop(ys, 2)", "text[]"),
    ("List.rest(xs)", "number[] | null"),
    ("List.reverse(ys)", "text[]"),
    ("List.split(xs, 1)", "[number[], number[]]"),
    ("List.zip(xs, ys)", "[number, text][]"),
    ("List.strictZip(xs, ys)", "[number, text][] | null"),
    ("List.unzip(pairs)", "[text[], number[]]"),
    ("List.transpose(xss)", "number[][]"),
    ("List.interleave(xss)", "number[]"),
    ("List.intersperse(xs, 0)", "number[]"),
    ("List.window(ys, 2)", "text[][]"),
    ("List.windowBy2(xs)", "[number, number][]"),
    ("List.sizedChunk(xs, 2)", "number[][]"),
    ("List.repeat(t, 2)", "text[]"),
    ("List.combinations(ys, 2)", "text[][]"),
    ("List.combinationPairs(xs)", "[number, number][]"),
    ("List.permutations(xs)", "number[][]"),
    ("List.flat(xss)", "number[]"),
    ("List.keyFind(pairs, \"a\")", "number | null"),
    ("List.keyFilter(pairs, \"a\")", "number[]"),
    ("List.keyPop(pairs, \"a\")", "[number, [text, number][]] | null"),
    ("List.keySet(pairs, \"a\", 1)", "[text, number][]"),
];

#[test]
fn each_list_built_in_checks_clean_and_is_typed_from_the_list_it_is_given() {
    for (call, ty) in TYPED {
        let body = format!("  v = {call}");
        assert_eq!(codes(&body), Vec::<String>::new(), "{call}: {:?}", messages(&body));
        assert_eq!(type_of(&body, "v"), ty, "{call}");
    }
}

#[test]
fn a_list_of_members_that_may_be_absent_keeps_them_and_the_answer_that_may_be_absent_must_be_handled() {
    assert_eq!(codes("  v = List.take(maybe, 2)"), Vec::<String>::new());
    assert_eq!(type_of("  v = List.take(maybe, 2)", "v"), "(number | null)[]");
    assert_eq!(codes("  v = List.rest(xs) + 1"), vec!["MOV_ABSENT_REQUIRED"]);
    assert_eq!(codes("  v = List.rest(xs) ?? []"), Vec::<String>::new());
}

#[test]
fn a_value_that_is_not_a_list_is_refused() {
    assert_eq!(codes("  v = List.take(t, 2)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(codes("  v = List.reverse(n)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(codes("  v = List.take(xs, t)"), vec!["MOV_BUILTIN_ARG_TYPE"]);
}

#[test]
fn pairs_written_in_place_keep_each_place_s_own_type() {
    for (call, ty) in [
        ("List.keyFind([[\"Seed\", 0.1], [\"Won\", 0.15]], t)", "number | null"),
        ("List.keyFind([[\"Seed\", 0.1], [\"Won\", 0.15]], t) ?? 0.15", "number"),
        ("List.keyFilter([[\"Seed\", 1], [\"Won\", 2]], t)", "number[]"),
        ("List.keyPop([[\"Seed\", 1], [\"Won\", 2]], t)", "[number, [text, number][]] | null"),
        ("List.keySet([[\"Seed\", 1], [\"Won\", 2]], t, 3)", "[text, number][]"),
    ] {
        let body = format!("  v = {call}");
        assert_eq!(codes(&body), Vec::<String>::new(), "{call}: {:?}", messages(&body));
        assert_eq!(type_of(&body, "v"), ty, "{call}");
    }
    assert_eq!(codes("  v = n * (List.keyFind([[\"Seed\", 0.1], [\"Won\", 0.15]], t) ?? 0.15)"), Vec::<String>::new());
}

#[test]
fn a_function_that_reads_by_position_refuses_a_list_in_no_order() {
    for call in [
        "List.take(Dict.keys(by), 1)",
        "List.drop(Dict.keys(by), 1)",
        "List.rest(Dict.keys(by))",
        "List.reverse(Dict.keys(by))",
        "List.split(Dict.keys(by), 1)",
        "List.zip(Dict.keys(by), ys)",
        "List.zip(ys, Dict.keys(by))",
        "List.strictZip(Dict.keys(by), ys)",
        "List.intersperse(Dict.keys(by), \",\")",
        "List.window(Dict.keys(by), 2)",
        "List.windowBy2(Dict.keys(by))",
        "List.sizedChunk(Dict.keys(by), 2)",
        "List.keyFind(Dict.values(by), \"a\")",
        "List.keyPop(Dict.values(by), \"a\")",
        "List.keySet(Dict.values(by), \"a\", \"b\")",
        "List.unzip(Dict.values(by))",
        "List.transpose(Dict.values(by))",
        "List.interleave(Dict.values(by))",
    ] {
        assert_eq!(codes(&format!("  v = {call}")), vec!["MOV_FOLD_NEEDS_ORDER"], "{call}");
    }
}

#[test]
fn the_refusal_names_the_two_forms_that_work() {
    let said = messages("  v = List.take(Dict.keys(by), 1)");
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("List.take reads a list by the place of its members, and"), "{said:?}");
    assert!(said[0].contains("no particular order"), "{said:?}");
    assert!(said[0].contains("Order the traversal it came from"), "{said:?}");
    assert!(said[0].contains("sort the list"), "{said:?}");
}

#[test]
fn a_function_that_takes_any_list_does_not_read_its_order() {
    for call in [
        "List.flat([Dict.keys(by)])",
        "List.combinations(Dict.keys(by), 2)",
        "List.combinationPairs(Dict.keys(by))",
        "List.permutations(Dict.keys(by))",
        "List.keyFilter(Dict.values(by), \"a\")",
        "List.repeat(Dict.keys(by), 2)",
    ] {
        let said = codes(&format!("  v = {call}"));
        assert!(!said.iter().any(|c| c == "MOV_FOLD_NEEDS_ORDER"), "{call}: {said:?}");
    }
}

#[test]
fn a_list_ordered_by_a_sort_is_cut_by_its_order() {
    assert_eq!(codes("  v = List.take(Text.sort(Dict.keys(by)), 1)"), Vec::<String>::new());
}

/// A CRM whose deals have a `Name` and an `Amount`, each joined to people
/// along `Owner`, which a run may link and write.
const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Deal":{"properties":{"Name":"text","Amount":"number"},"edges":{"Owner":{"target":"Person","writable":true}}},
    "Person":{"properties":{"Name":"text"},"edges":{}}},
  "collections":{"Deals":{"target":"Deal"},"People":{"target":"Person"}},
  "supportsInPlaceUpdate":true,
  "writableRoots":{
    "Deal":{"fields":{"Name":"text","Amount":"number"},"requiredFields":[],"resultShape":{"Name":"text"}},
    "Person":{"fields":{"Name":"text"},"requiredFields":[],"resultShape":{"Name":"text"}}}}}}},
  "credentials":{},"plugins":{}}"#;

/// `body` in a function that holds `ds`, the deals largest first, `ps`, the
/// people by name, and `rows`, the plain records a walk's block answers.
fn crm_source(body: &str) -> String {
    format!(
        "import {{ crm as m }} from adapters\ncrm = connect m\nfunction go() {{\n  ds = crm-[d:Deals ORDER BY d.Amount DESC]->\n  ps = crm-[p:People ORDER BY p.Name]->\n  rows = crm-[d:Deals ORDER BY d.Amount DESC]-> {{\n    return {{ name: d.Name, amount: d.Amount }}\n  }}\n{body}\n  return 1\n}}\n"
    )
}

fn crm_told(body: &str) -> Vec<Diagnostic> {
    let source = crm_source(body);
    check_source(&source, &CatalogSnapshot::load(CRM).unwrap(), options())
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity != Some(Severity::Info))
        .collect()
}

fn crm_codes(body: &str) -> Vec<String> {
    crm_told(body).into_iter().map(|d| d.code).collect()
}

fn crm_type_of(body: &str, name: &str) -> String {
    let source = crm_source(body);
    let program = movement_parser::stmt::parse_program(&source, false).unwrap();
    let analysis = analyze(&program, &CatalogSnapshot::load(CRM).unwrap(), options());
    let last = source.lines().count() - 1;
    let id = analysis.resolve(Loc { line: last, col: 3 }, name).unwrap_or_else(|| panic!("{name} is not bound"));
    analysis.type_text(id).unwrap_or_else(|| panic!("{name} is untyped"))
}

/// Every function of the batch that never compares members, over a list of
/// deals: the same calls a list of numbers takes.
const OVER_DEALS: [(&str, &str); 19] = [
    ("List.take(ds, 3)", "Deal[]"),
    ("List.drop(ds, 1)", "Deal[]"),
    ("List.rest(ds)", "Deal[] | null"),
    ("List.reverse(ds)", "Deal[]"),
    ("List.split(ds, 1)", "[Deal[], Deal[]]"),
    ("List.zip(ds, ps)", "[Deal, Person][]"),
    ("List.strictZip(ds, ps)", "[Deal, Person][] | null"),
    ("List.unzip(List.zip(ds, ps))", "[Deal[], Person[]]"),
    ("List.transpose([ds, ds])", "Deal[][]"),
    ("List.interleave([ds, ds])", "Deal[]"),
    ("List.intersperse([ds, ds], ds)", "Deal[][]"),
    ("List.window(ds, 2)", "Deal[][]"),
    ("List.windowBy2(ds)", "[Deal, Deal][]"),
    ("List.sizedChunk(ds, 2)", "Deal[][]"),
    ("List.repeat(ds, 2)", "Deal[][]"),
    ("List.combinations(ds, 2)", "Deal[][]"),
    ("List.combinationPairs(ds)", "[Deal, Deal][]"),
    ("List.permutations(ds)", "Deal[][]"),
    ("List.flat([ds, ds])", "Deal[]"),
];

#[test]
fn each_function_that_never_compares_members_takes_a_list_of_deals_and_answers_deals() {
    for (call, ty) in OVER_DEALS {
        let body = format!("  v = {call}");
        assert_eq!(crm_codes(&body), Vec::<String>::new(), "{call}: {:?}", crm_told(&body));
        assert_eq!(crm_type_of(&body, "v"), ty, "{call}");
    }
}

#[test]
fn a_list_of_the_plain_records_a_block_answers_is_cut_and_keeps_their_fields() {
    let body = "  top = List.take(rows, 1)\n  best = first(top)\n  n = best?.amount";
    assert_eq!(crm_codes(body), Vec::<String>::new(), "{:?}", crm_told(body));
    assert_eq!(crm_type_of(body, "n"), "number | null");
    assert_eq!(crm_codes("  v = List.reverse(List.take(rows, 1))"), Vec::<String>::new());
}

#[test]
fn a_deal_out_of_list_take_is_read_mapped_linked_and_written_as_before() {
    let body = "  top = List.take(ds, 3)\n  best = first(top)\n  n = best?.Amount";
    assert_eq!(crm_codes(body), Vec::<String>::new(), "{:?}", crm_told(body));
    assert_eq!(crm_type_of(body, "n"), "number | null");
    // A wrong field draws the error it draws off a deal the walk answers.
    assert_eq!(crm_codes("  top = List.take(ds, 3)\n  v = map(top, (d) => d.Amont)"), crm_codes("  v = map(ds, (d) => d.Amont)"));
    assert_eq!(crm_codes("  v = map(List.take(ds, 3), (d) => d.Amont)"), vec!["MOV_UNKNOWN_PROPERTY"]);
    for statement in ["link best -[:Owner]-> owner", "write best { Name: \"Biggest\" }"] {
        let body = format!("  best = first(List.take(ds, 3))\n  owner = first(List.take(ps, 1))\n  if (best != null && owner != null) {{\n    {statement}\n  }}");
        assert_eq!(crm_codes(&body), Vec::<String>::new(), "{statement}: {:?}", crm_told(&body));
    }
}

#[test]
fn a_walk_of_deals_in_no_order_is_still_refused_by_a_function_that_cuts_it() {
    assert_eq!(crm_codes("  some = crm-[x:Deals]->\n  v = List.take(some, 2)"), vec!["MOV_FOLD_NEEDS_ORDER"]);
    assert_eq!(crm_codes("  some = crm-[x:Deals]->\n  v = List.combinations(some, 2)"), Vec::<String>::new());
}

#[test]
fn a_function_that_compares_keys_refuses_a_record_as_its_key() {
    let said = crm_told("  best = first(ds)\n  v = List.keyFind([[\"a\", 1]], best)");
    assert_eq!(said.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_RECORD_NOT_A_VALUE"], "{said:?}");
    assert!(said[0].message.contains("the key List.keyFind compares with `==`, which compares plain values"), "{said:?}");
    let said = crm_told("  v = List.keyFilter(List.zip(ds, ps), \"a\")");
    assert_eq!(said.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_RECORD_NOT_A_VALUE"], "{said:?}");
    assert!(said[0].message.contains("the key of a pair List.keyFilter compares"), "{said:?}");
    // A pair's value is never compared: a deal looked up by its name.
    assert_eq!(crm_codes("  v = List.keyFind(List.zip(map(ds, (d) => d.Name), ds), \"Osprey\")"), Vec::<String>::new());
}

#[test]
fn a_function_that_keeps_the_order_of_what_it_is_given_stays_in_no_order() {
    assert_eq!(codes("  v = first(List.flat(Dict.values(by)))"), vec!["MOV_FOLD_NEEDS_ORDER"]);
    assert_eq!(codes("  v = first(List.keyFilter(Dict.values(by), \"a\"))"), vec!["MOV_FOLD_NEEDS_ORDER"]);
    assert_eq!(codes("  v = first(List.permutations(Dict.keys(by)))"), vec!["MOV_FOLD_NEEDS_ORDER"]);
}
