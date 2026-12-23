#[path = "support/sides.rs"]
mod sides;
use sides::check_source;
use movement_checker::{CheckOptions, Diagnostic};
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

// ── What a list parameter's body needs of each member ──

const NEEDS_EVERY_FIELD: &str = "  write game-[:notes]-> { Title: Json.stringify(es) }";

#[test]
fn a_list_parameter_s_body_need_holds_its_callers() {
    // A system's records, whose fields are read one at a time, for a body that serialises them.
    assert_eq!(codes(&called("es: <Entry[]>", NEEDS_EVERY_FIELD, "f(monster-[:Lair]->)")), ["MOV_CALL_ARG_OPAQUE_RECORD"]);
    assert_eq!(codes(&called("es: <Entry[]>", NEEDS_EVERY_FIELD, "f([only(monster-[:Den]->)])")), ["MOV_CALL_ARG_OPAQUE_RECORD"]);
    // Records the program holds pass.
    clean(&format!("{}function g(e: <Entry>) {{\n  return f([e])\n}}\n", called("es: <Entry[]>", NEEDS_EVERY_FIELD, "n = 1")));
    // The same body through a member, through a closure, and through a list that may hold none.
    assert_eq!(codes(&called("es: <Entry[]>", "  t = map(es, (e) => Json.stringify(e))", "f(monster-[:Lair]->)")), ["MOV_CALL_ARG_OPAQUE_RECORD"]);
    assert_eq!(codes(&called("es: <(Entry | null)[]>", NEEDS_EVERY_FIELD, "f(monster-[:Lair]->)")), ["MOV_CALL_ARG_OPAQUE_RECORD"]);
    assert_eq!(
        codes(&called("box: <{ es: Entry[] }>", "  write game-[:notes]-> { Title: Json.stringify(box.es) }", "f({ es: monster-[:Lair]-> })")),
        ["MOV_CALL_ARG_OPAQUE_RECORD"]
    );
    // A list of lists, and one of several declared nodes.
    assert_eq!(codes(&called("ess: <Entry[][]>", "  t = Json.stringify(ess)", "f([monster-[:Lair]->])")), ["MOV_CALL_ARG_OPAQUE_RECORD"]);
    let both = "node Other {\n  Title: <text>\n}\n";
    assert_eq!(codes(&format!("{both}{}", called("es: <(Entry | Other)[]>", "  t = Json.stringify(es)", "f(monster-[:Lair]->)"))), ["MOV_CALL_ARG_OPAQUE_RECORD"]);
    clean(&format!("{both}{}", called("es: <(Entry | Other)[]>", "  t = count(es.Title)", "f(monster-[:Lair]->)")));
}

#[test]
fn a_list_parameter_s_caller_lacking_a_field_is_refused_as_one_record_s_is() {
    let one = codes(&called("e: <Entry>", "  t = e.Title", "f(monster)"));
    assert_eq!(one, ["MOV_CALL_ARG_TYPE"]);
    assert_eq!(codes(&called("es: <Entry[]>", "  t = es.Title", "f([monster])")), one);
    clean(&called("es: <Entry[]>", "  t = es.Title", "f(monster-[:Lair]->)\n  kept: <Entry[]> = monster-[:Lair]->"));
}

#[test]
fn a_list_parameter_s_member_reached_any_way_carries_the_need() {
    for body in [
        "  t = Json.stringify(es[0])",
        "  t = Json.stringify(first(es))",
        "  t = Json.stringify(List.last(es))",
        "  t = filter(es, (e) => Json.stringify(e) == \"a\")",
        "  t = Number.sort(es, (e) => Text.length(Json.stringify(e)))",
        "  t = reduce(es, (n, e) => n + Text.length(Json.stringify(e)), 0)",
        "  t = map(es, (e) => g(e))",
        "  t = filter(es, (e) => Text.length(g(e)) > 1)",
        "  x = first(es)\n  if (x != null) {\n    t = g(x)\n  }",
        "  x = es[0]\n  if (x != null) {\n    t = g(x)\n  }",
        "  x = first(es)\n  if (x != null) {\n    write game-[:notes]-> { ...x }\n  }",
    ] {
        let source = format!("{}function g(e: <Entry>) {{\n  return Json.stringify(e)\n}}\n", called("es: <Entry[]>", body, "f(monster-[:Lair]->)"));
        assert_eq!(codes(&source), ["MOV_CALL_ARG_OPAQUE_RECORD"], "{body}");
    }
    // A member that may be absent, proved present.
    let body = "  x = first(es)\n  if (x != null) {\n    t = g(x)\n  }";
    let source = format!("{}function g(e: <Entry>) {{\n  return Json.stringify(e)\n}}\n", called("es: <(Entry | null)[]>", body, "f(monster-[:Lair]->)"));
    assert_eq!(codes(&source), ["MOV_CALL_ARG_OPAQUE_RECORD"]);
}

#[test]
fn a_list_parameter_that_needs_nothing_in_hand_takes_a_system_s_records() {
    clean(&called("es: <Entry[]>", "  n = count(es.Title)", "f(monster-[:Lair]->)"));
    clean(&called("es: <Entry[]>", "  t = map(es, (e) => e.Title)", "f(monster-[:Lair]->)"));
}

#[test]
fn a_list_parameter_passed_on_takes_on_the_onward_need() {
    let source = format!(
        "function inner(es: <Entry[]>) {{\n{NEEDS_EVERY_FIELD}\n  return 1\n}}\nfunction outer(es: <Entry[]>) {{\n  inner(es)\n  return 1\n}}\nfunction m(monster: <game-[:Monster]->>) {{\n  outer(monster-[:Lair]->)\n  return 1\n}}\n"
    );
    let said = told(&source);
    assert_eq!(said.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_CALL_ARG_OPAQUE_RECORD"]);
    assert!(said[0].message.contains("'inner'"), "{}", said[0].message);
    // A list parameter's member passed on to a record parameter.
    let source = "function inner(e: <Entry>) {\n  return Json.stringify(e)\n}\nfunction outer(es: <Entry[]>) {\n  x = first(es)\n  if (x == null) {\n    fail(\"none\")\n  }\n  return inner(x)\n}\nfunction m(monster: <game-[:Monster]->>) {\n  outer(monster-[:Lair]->)\n  return 1\n}\n";
    assert_eq!(codes(source), ["MOV_CALL_ARG_OPAQUE_RECORD"]);
    // A record parameter passed on inside a list.
    let source = "function inner(es: <Entry[]>) {\n  return Json.stringify(es)\n}\nfunction outer(e: <Entry>) {\n  return inner([e])\n}\nfunction m(monster: <game-[:Monster]->>) {\n  outer(only(monster-[:Den]->))\n  return 1\n}\n";
    assert_eq!(codes(source), ["MOV_CALL_ARG_OPAQUE_RECORD"]);
}

#[test]
fn a_returned_list_parameter_carries_no_need_to_its_callers() {
    let source = "function keep(es: <Entry[]>): <Entry[]> {\n  return es\n}\nfunction g(e: <Entry>) {\n  kept = keep([e])\n  write game-[:notes]-> { Title: Json.stringify(kept) }\n  return 1\n}\nfunction n(monster: <game-[:Monster]->>) {\n  k = keep(monster-[:Lair]->)\n  return 1\n}\n";
    clean(source);
    // The same with the return left to inference, and through an op over the list.
    for returned in ["es", "map(es, (e) => e)", "first(es)", "{ all: es }"] {
        let source = format!("function keep(es: <Entry[]>) {{\n  return {returned}\n}}\nfunction g(e: <Entry>) {{\n  kept = keep([e])\n  write game-[:notes]-> {{ Title: Json.stringify(kept) }}\n  return 1\n}}\nfunction n(monster: <game-[:Monster]->>) {{\n  k = keep(monster-[:Lair]->)\n  return 1\n}}\n");
        clean(&source);
    }
}

#[test]
fn a_closure_s_list_parameter_carries_its_need() {
    let source = "function m(monster: <game-[:Monster]->>) {\n  go = (es: <Entry[]>) => Text.length(Json.stringify(es))\n  x = go(monster-[:Lair]->)\n  return 1\n}\n";
    assert_eq!(codes(source), ["MOV_CALL_ARG_OPAQUE_RECORD"]);
    // An op's function whose typed parameter takes each member, itself a list.
    let source = "function m(monster: <game-[:Monster]->>) {\n  x = map([monster-[:Lair]->], (es: <Entry[]>) => Json.stringify(es))\n  return 1\n}\n";
    assert_eq!(codes(source), ["MOV_CALL_ARG_OPAQUE_RECORD"]);
    clean("function m(monster: <game-[:Monster]->>) {\n  x = map([monster-[:Lair]->], (es: <Entry[]>) => count(es.Title))\n  return 1\n}\n");
}

#[test]
fn a_list_parameter_s_member_read_with_a_wrong_name_draws_the_ordinary_error() {
    // What one record draws, a list's member draws: the same code, through every place a member is read.
    let one = codes(&called("e: <Entry>", "  t = e.Titel", "n = 1"));
    assert_eq!(one.len(), 1);
    for body in [
        "  t = es.Titel",
        "  t = map(es, (e) => e.Titel)",
        "  t = filter(es, (e) => e.Titel == \"a\")",
        "  x = first(es)\n  if (x != null) {\n    t = x.Titel\n  }",
        "  x = List.last(es)\n  if (x != null) {\n    t = x.Titel\n  }",
        "  x = es[0]\n  if (x != null) {\n    t = x.Titel\n  }",
        "  t = reduce(es, (n, e) => n + Text.length(e.Titel), 0)",
        "  t = Number.sort(es, (e) => Text.length(e.Titel))",
        "  x = first(es)\n  t = x != null ? x.Titel : \"\"",
    ] {
        assert_eq!(codes(&called("es: <Entry[]>", body, "f([])")), one, "{body}");
    }
    for body in ["  t = ns.Titel", "  t = map(ns, (n) => n.Titel)", "  x = ns[0]\n  if (x != null) {\n    t = x.Titel\n  }"] {
        assert_eq!(codes(&called("ns: <game-[:Note]->[]>", body, "f([])")), ["MOV_UNKNOWN_PROPERTY"], "{body}");
    }
    for body in ["  x = first(es)\n  t = x != null ? x.Titel : \"\"", "  t = map(es, (e) => e != null ? e.Titel : \"\")"] {
        assert_eq!(codes(&called("es: <(Entry | null)[]>", body, "f([])")), one, "{body}");
    }
    // A member passed on to a function that reads it.
    let source = format!("{}function g(e: <Entry>) {{\n  return e.Titel\n}}\n", called("es: <Entry[]>", "  t = map(es, (e) => g(e))", "f([])"));
    assert_eq!(codes(&source), one, "{source}");
}
