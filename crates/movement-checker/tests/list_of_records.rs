use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const WORLD: &str = include_str!("fixtures/list_world.json");
const HEAD: &str = "import { world } from adapters\ngame = connect world\ntype Mo = <game-[:Monster]->>\ntype No = <game-[:Note]->>\nnode Entry {\n  Title: <text>\n}\n";

fn told(rest: &str) -> Vec<Diagnostic> {
    let source = format!("{HEAD}{rest}");
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &CatalogSnapshot::load(WORLD).unwrap(), options)
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.code != "MOV_LISTEN_MISSING")
        .collect()
}
fn codes(rest: &str) -> Vec<String> {
    told(rest).into_iter().map(|d| d.code).collect()
}
fn clean(rest: &str) {
    assert_eq!(told(rest).iter().map(|d| format!("{} {}", d.code, d.message)).collect::<Vec<_>>(), Vec::<String>::new(), "{rest}");
}
/// The one function `f` whose body is `body`, and `m` that calls it with `call`.
fn called(params: &str, body: &str, call: &str) -> String {
    format!("function f({params}) {{\n{body}\n  return 1\n}}\nfunction m(monster: <game-[:Monster]->>) {{\n  {call}\n  return 1\n}}\n")
}

#[test]
fn a_list_of_records_by_a_type_name_is_a_parameter_type() {
    clean(&called("ms: <Mo[]>", "  n = count(ms)", "f([monster, monster])"));
    clean(&called("ns: <No[]>", "  n = count(ns.Title)", "f(monster-[:Lair]->)"));
    // A node literal inside a list is a run-local node, not an `Entry`; a declared node held by a parameter is.
    clean(&format!("{}function g(e: <Entry>) {{\n  return f([e])\n}}\n", called("es: <Entry[]>", "  n = count(es)", "n = 1")));
}

#[test]
fn an_empty_list_fits_a_list_of_records() {
    clean(&called("ms: <Mo[]>", "  n = count(ms)", "f([])"));
}

#[test]
fn a_list_of_records_takes_only_its_own_records() {
    assert_eq!(codes(&called("ns: <No[]>", "  n = count(ns)", "f([monster])")), ["MOV_CALL_ARG_TYPE"]);
}

#[test]
fn a_member_read_off_a_list_of_records_is_typed_by_the_record() {
    assert_eq!(codes(&called("ns: <No[]>", "  t = ns.Titel", "f([])")), ["MOV_UNKNOWN_PROPERTY"]);
    assert_eq!(codes(&called("ms: <Mo[]>", "  t = count(ms-[:Lare]->)", "f([])")), ["MOV_TRAVERSE_UNKNOWN_EDGE"]);
    assert_eq!(codes(&called("ns: <No[]>", "  write game-[:notes]-> { Title: \"${ns.Title}\" }", "f([])")), ["MOV_TEXT_PART_LIST"]);
}

#[test]
fn a_typed_variable_a_return_and_a_record_key_take_a_list_of_records() {
    clean("function g(monster: <game-[:Monster]->>): <No[]> {\n  ns: <No[]> = monster-[:Lair]->\n  return ns\n}\n");
    clean(&called("pair: <{ lead: Mo, team: Mo[] }>", "  n = count(pair.team)", "f({ lead: monster, team: [monster] })"));
    clean("type Ms = <Mo[]>\nfunction g(ms: <Ms>) {\n  return count(ms)\n}\n");
    clean(&called("pick: <(ms: <Mo[]>) => <number>>", "  n = pick([])", "f((ms) => count(ms))"));
}

#[test]
fn a_list_whose_members_may_be_absent_takes_null() {
    clean("type Maybe = <game-[:Monster]-> | null>\nfunction g(ms: <Maybe[]>) {\n  return count(ms)\n}\n");
    clean(&called("ms: <(Mo | null)[]>", "  n = count(ms)", "f([monster, null])"));
}

#[test]
fn a_list_of_records_written_in_place_checks_as_by_name() {
    clean(&called("ms: <game-[:Monster]->[]>", "  n = count(ms.Name)", "f([monster])"));
    clean(&called("ns: <(game-[:Note]-> | null)[]>", "  n = count(ns)", "f([null])"));
    clean(&called("rs: <(game-[:Monster]-> | game-[:Note]->)[]>", "  n = count(rs)", "f([monster])"));
    clean(&called("rs: <(Mo | No)[]>", "  n = count(rs)", "f(monster-[:Lair]->)"));
}

#[test]
fn a_list_mixing_records_and_values_is_refused() {
    let said = told(&called("rs: <(Mo | text)[]>", "  n = 1", "f([])"));
    assert_eq!(said.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_UNKNOWN_TYPE_NAME"]);
    assert!(said[0].message.contains("a list holds one kind of thing: records, or values — 'text' is a value"), "{}", said[0].message);
}

#[test]
fn an_unknown_name_in_a_list_suggests_a_name_in_scope_never_itself() {
    let said = told(&called("ms: <Moo[]>", "  n = 1", "f([])"));
    assert_eq!(said.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_UNKNOWN_TYPE_NAME"]);
    assert!(said[0].message.ends_with("did you mean 'Mo'?"), "{}", said[0].message);
    clean(&called("ms: <Mo[]>", "  n = 1", "f([])"));
}

// A closure type named in a list checks today; refusing it would refuse text that checks, so it is
// Part B's, and this pins that A1 leaves it alone.
#[test]
fn a_closure_type_name_in_a_list_is_left_as_it_was() {
    clean("type F = <() => <text>>\nfunction g(fs: <F[]>) {\n  return 1\n}\n");
}
#[test]
fn a_list_of_one_of_several_records_takes_a_list_of_any_of_them_and_no_other() {
    clean(&format!("type U = <Mo | No>\n{}", called("rs: <U[]>", "  n = count(rs)", "f([monster])")));
    clean(&called("rs: <(No | Entry)[]>", "  n = count(rs)", "f(monster-[:Lair]->)"));
    assert_eq!(codes(&called("rs: <(No | Entry)[]>", "  n = count(rs)", "f([monster])")), ["MOV_CALL_ARG_TYPE"]);
}
