//! `type` names any declared type (0.17.1). An alias that names itself,
//! directly or through others, is refused by name (MOV_TYPE_ALIAS_CYCLE).
//! A declared node's field takes an alias where it takes the type written
//! in place.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

fn errors(source: &str) -> Vec<String> {
    let catalog = CatalogSnapshot::load(r#"{"adapters":{},"credentials":{},"plugins":{}}"#).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.severity.is_none()).map(|d| format!("{} {}", d.code, d.message)).collect()
}

#[test]
fn an_alias_that_names_itself_is_refused_by_name() {
    let found = errors("type A = <B[]>\ntype B = <A | null>\ntype C = <C>\ntype D = <A>\n");
    assert!(found.iter().any(|e| e.starts_with("MOV_TYPE_ALIAS_CYCLE The type 'A' names itself (A → B → A)")), "{found:?}");
    assert!(found.iter().any(|e| e.starts_with("MOV_TYPE_ALIAS_CYCLE The type 'B'")), "{found:?}");
    assert!(found.iter().any(|e| e.starts_with("MOV_TYPE_ALIAS_CYCLE The type 'C' names itself (C → C)")), "{found:?}");
    assert!(!found.iter().any(|e| e.contains("'D'")), "D names a cycle but is not in one: {found:?}");
}

#[test]
fn an_alias_may_be_used_before_it_is_declared() {
    assert_eq!(errors("function f(xs: <Scores>) {\n  ys: <Local> = xs\n  return ys\n}\ntype Local = <Score[]>\ntype Scores = <Score[]>\ntype Score = <number | null>\nfunction g() {\n  return f([1, null])\n}\n"), Vec::<String>::new());
}

#[test]
fn a_node_s_field_takes_an_alias_where_it_takes_the_type_in_place() {
    assert_eq!(errors("type Score = <number | null>\ntype Thesis = <\"Seed\" | \"Series A\">\ntype T = <Thesis>\nnode Deal {\n  s: <Score>\n  t: <T>\n}\n"), Vec::<String>::new());
    let found = errors("type Scores = <number[]>\nnode Deal {\n  s: <Scores>\n}\n");
    assert!(found.len() == 1 && found[0].contains("'Scores' names a type a field cannot have here"), "{found:?}");
}

/// `Company`: a name and a stage; `Person`: a name.
const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"supportsInPlaceUpdate":true,"positions":{"Company":{"properties":{"Name":"text","Stage":"text"},"edges":{}},"Person":{"properties":{"Name":"text"},"edges":{}}},"collections":{"Companies":{"target":"Company"},"People":{"target":"Person"}},"writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

fn crm_errors(body: &str) -> Vec<String> {
    let source = format!("import {{ crm }} from adapters\nc = connect crm\ntype Co = <c-[:Company]->>\ntype Co2 = <Co>\ntype Dl = <Deal>\nnode Deal {{\n  Name: <text>\n}}\n{body}");
    let catalog = CatalogSnapshot::load(CRM).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.severity.is_none() && d.code != "MOV_LISTEN_MISSING").map(|d| format!("{} {}", d.code, d.message)).collect()
}

/// An `is` test reads an alias as its type written in place: an alias of a
/// record type narrows as that type does, and an alias of a type IS takes
/// no such of in place is refused once, by what it names.
#[test]
fn an_is_test_reads_an_alias_as_its_type_written_in_place() {
    let narrows = |tested: &str| crm_errors(&format!("function f(x: <c-[:Companies]-> | c-[:People]->>) {{\n  if (x is <{tested}>) {{\n    return x.Stage\n  }}\n  return \"none\"\n}}\n"));
    assert_eq!(narrows("c-[:Company]->"), Vec::<String>::new());
    for alias in ["Co", "Co2"] {
        assert_eq!(narrows(alias), narrows("c-[:Company]->"), "{alias}");
    }
    let node = |tested: &str| crm_errors(&format!("function f(x: <Deal>) {{\n  if (x is <{tested}>) {{\n    return 1\n  }}\n  return 2\n}}\n"));
    assert_eq!(node("Dl"), node("Deal"));
    for (alias, named) in [("<number[]>", "number[]"), ("<number | null>", "number | null"), ("<\"A\" | \"B\">", "\"A\" | \"B\""), ("<number>", "number"), ("<c-[:Companies]-> | null>", "")] {
        let found = crm_errors(&format!("type T = {alias}\nfunction f(x: <json>) {{\n  if (x is <T>) {{\n    return 1\n  }}\n  return 2\n}}\n"));
        assert!(found.len() == 1 && found[0].starts_with(&format!("MOV_UNKNOWN_TYPE_NAME 'T' names {named}")) && found[0].contains("IS tests what record a value is"), "{alias}: {found:?}");
    }
}

/// A union's member may be an alias of a record type, as the record type
/// written in place may be; an alias of anything else is refused naming
/// what it names.
#[test]
fn a_union_takes_an_alias_of_a_record_where_it_takes_the_record_in_place() {
    let union = |member: &str| crm_errors(&format!("function f(x: <{member} | c-[:People]->>) {{\n  return 1\n}}\nfunction g(y: <c-[:Company]->>) {{\n  return f(y)\n}}\n"));
    assert_eq!(union("c-[:Company]->"), Vec::<String>::new());
    for alias in ["Co", "Co2", "Dl"] {
        assert_eq!(union(alias), union(if alias == "Dl" { "Deal" } else { "c-[:Company]->" }), "{alias}");
    }
    for (alias, said) in [("<number>", "'T' names number"), ("<{ a: number }>", "'T' names { a: number }"), ("<c-[:Company]-> | null>", "'T' names a record that may be absent"), ("<\"A\" | \"B\">", "a closed set of values is declared as its own type")] {
        let found = crm_errors(&format!("type T = {alias}\nfunction f(x: <T | c-[:People]->>) {{\n  return 1\n}}\n"));
        assert!(found.len() == 1 && found[0].starts_with("MOV_UNKNOWN_TYPE_NAME") && found[0].contains(said), "{alias}: {found:?}");
        assert_eq!(found[0].contains("type Stage"), alias.starts_with("<\""), "{alias}: {found:?}");
    }
}

/// `| null` after a name that is a list or a closure is refused as it is
/// after the type written in place; after one that may be absent already, too.
#[test]
fn a_null_after_an_alias_is_refused_as_after_its_type_in_place() {
    let parse_refused = |in_place: &str| {
        let source = format!("function f(x: <{in_place}>) {{\n  return 1\n}}\n");
        let catalog = CatalogSnapshot::load(r#"{"adapters":{},"credentials":{},"plugins":{}}"#).unwrap();
        movement_checker::check_source(&source, &catalog, CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }).is_err()
    };
    for (alias, in_place) in [("<number[]>", "number[] | null"), ("<(number | null)[]>", "(number | null)[] | null"), ("<(c: <number>) => <number>>", "(c: <number>) => <number> | null"), ("<number | null>", "number | null | null")] {
        assert!(parse_refused(in_place), "{in_place}");
        for use_ in ["function f(x: <T | null>) {\n  return 1\n}\n", "function f() : <T | null> {\n  return null\n}\n", "function f() {\n  y: <T | null> = null\n  return 1\n}\n", "type U = <T | null>\n"] {
            let found = errors(&format!("type T = {alias}\n{use_}"));
            assert!(found.len() == 1 && found[0].contains("'T' names"), "{alias} {use_}: {found:?}");
        }
        // Alone and under a second alias it is as it was.
        assert_eq!(errors(&format!("type T = {alias}\ntype U = <T>\nfunction f(x: <U>) {{\n  return 1\n}}\n")), Vec::<String>::new(), "{alias}");
    }
    let found = errors("type Ns = <number[]>\ntype M = <Ns>\nfunction f(x: <M | null>) {\n  return 1\n}\n");
    assert!(found.len() == 1 && found[0].starts_with("MOV_LIST_NEVER_ABSENT 'M' names number[]"), "{found:?}");
    // What may be absent through an alias of a record, and `| null` over a text choice, are unchanged.
    assert_eq!(errors("type Thesis = <\"A\" | \"B\">\ntype R = <{ b: number }>\nfunction f(x: <Thesis | null>, y: <R | null>, z: <(Thesis | null)[]>) {\n  return 1\n}\n"), Vec::<String>::new());
}

/// A record's key typed by a name that may be absent is refused as
/// `a: number | null` is, optional or not.
#[test]
fn a_record_s_key_typed_by_an_alias_that_may_be_absent_is_refused_as_in_place() {
    for alias in ["<number | null>", "<{ b: number } | null>"] {
        for key in ["a: T", "a?: T"] {
            let found = errors(&format!("type T = {alias}\nfunction f(x: <{{ {key} }}>) {{\n  return 1\n}}\n"));
            assert!(found.len() == 1 && found[0].contains("'T' names") && found[0].contains("a?: …"), "{alias} {key}: {found:?}");
        }
        let found = errors(&format!("type T = {alias}\ntype R = <{{ a: T }}>\ntype U = <T>\nfunction f(x: <{{ a: U }}>) {{\n  return 1\n}}\n"));
        assert!(found.len() == 2, "{alias}: {found:?}");
    }
    assert_eq!(errors("type T = <number>\ntype L = <(number | null)[]>\nfunction f(x: <{ a: T, b?: T, c: L, d?: number }>) {\n  return 1\n}\n"), Vec::<String>::new());
}

/// A name passes through at most 16 aliases, in the checker and the engine
/// alike; one past it is refused where the chain starts, naming it.
#[test]
fn a_chain_of_aliases_past_the_bound_is_refused_at_its_first_alias() {
    let chain = |aliases: usize, ending: &str| -> String {
        let mut source = String::from("node Deal {\n  Name: <text>\n}\n");
        for i in 1..=aliases {
            let next = if i == aliases { ending.to_string() } else { format!("A{}", i + 1) };
            source.push_str(&format!("type A{i} = <{next}>\n"));
        }
        source
    };
    for ending in ["Deal", "number"] {
        assert_eq!(errors(&format!("{}function f(x: <A1>) {{\n  return x\n}}\n", chain(16, ending))), Vec::<String>::new(), "{ending}");
        let found = errors(&format!("{}function f(x: <A1>) {{\n  return x\n}}\n", chain(17, ending)));
        assert!(found.len() == 1 && found[0].starts_with("MOV_TYPE_ALIAS_CHAIN_TOO_LONG The chain of aliases from 'A1' is too long"), "{ending}: {found:?}");
    }
    let found = errors(&format!("{}function f() {{\n  return graph<A1> {{ Name: \"a\" }}\n}}\n", chain(17, "Deal")));
    assert!(found.iter().any(|e| e.starts_with("MOV_TYPE_ALIAS_CHAIN_TOO_LONG") && e.contains("'A1'")), "{found:?}");
}

/// An alias is its target written where it is used: the diagnostics of a
/// parameter typed by the alias equal those of one typed by the target in
/// place, apart from where they point and the alias's name; and `a: <number> = r`
/// is refused for both or neither.
#[test]
fn an_alias_behaves_as_its_target_written_in_place() {
    // The prelude gives every row the names it may use: two nodes, two aliases of inline records.
    const PRELUDE: &str = "node Deal {\n  Name: <text>\n}\nnode Memo {\n  Body: <text>\n}\ntype Hold = <{ Kind: \"LegalHold\", Rule: text }>\ntype Trans = <{ Kind: \"Transient\", Wait: number }>\n";
    let found = |source: &str| -> Vec<String> { errors(source) };
    // (alias target, in place spelling, whether the two are known to differ)
    let rows: &[(&str, &str, bool)] = &[
        ("<Nope>", "<Nope>", false),
        ("<Nope | Nada>", "<Nope | Nada>", false),
        ("<Hold | Nope>", "<Hold | Nope>", false),
        ("<Hold | Trans>", "<Hold | Trans>", false),
        ("<Deal | Memo>", "<Deal | Memo>", false),
        ("<Deal>", "<Deal>", false),
        ("<{ Kind: \"A\", X: text }>", "<{ Kind: \"A\", X: text }>", false),
        ("<\"A\" | \"B\">", "<\"A\" | \"B\">", false),
        ("<number | null>", "<number | null>", false),
        ("<(number | null)[]>", "<(number | null)[]>", false),
        ("<Nope[]>", "<Nope[]>", false),
        ("<Nope | null>", "<Nope | null>", false),
    ];
    for (target, in_place, _) in rows {
        let alias_use = found(&format!("{PRELUDE}type R = {target}\nfunction f(r: <R>) {{\n  a: <number> = r\n  b = r.Whatever\n  return 1\n}}\n"));
        let place_use = found(&format!("{PRELUDE}function f(r: {in_place}) {{\n  a: <number> = r\n  b = r.Whatever\n  return 1\n}}\n"));
        let strip = |found: &[String]| -> Vec<String> { found.iter().map(|e| e.replace("'R'", "'_'")).collect() };
        assert_eq!(strip(&alias_use), strip(&place_use), "{target}");
    }
    // An alias of an alias of an unknown name says it once, at the first.
    let found = found("type A = <Nope>\ntype B = <A>\nfunction f(r: <B>) {\n  a: <number> = r\n  return 1\n}\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("MOV_NAME_UNRESOLVED"), "{found:?}");
}
