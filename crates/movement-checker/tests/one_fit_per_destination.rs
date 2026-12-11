//! One fit per destination (0.17): a value handed to a declared type gets
//! one verdict, whether it lands in a typed variable (`v: <T> = …`), an
//! argument to a parameter of that type, or a `return` under that declared
//! return. Each row is a value, held in a name or written inline, and a
//! declared type; the three programs must agree, and agree with the row.

use movement_checker::{CheckOptions, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

/// `Company`: a name and a `Stage`; `Person`: a name.
const CRM: &str = r#"{"adapters":{"crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"supportsInPlaceUpdate":true,"positions":{"Company":{"properties":{"Name":"text","Stage":{"kind":"enum","options":["Seed","Series A"]}},"edges":{}},"Person":{"properties":{"Name":"text"},"edges":{}}},"collections":{"Companies":{"target":"Company"},"People":{"target":"Person"}},"writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

const HEAD: &str = "import { crm } from adapters\nc = connect crm\ntype S = <\"Seed\" | \"Series A\">\ntype S2 = <S>\ntype Score = <number | null>\ntype NL = <(number | null)[]>\ntype Ns = <number[]>\ntype Co = <c-[:Companies]->>\ntype Either = <c-[:Companies]-> | c-[:People]-> | null>\ntype St = <{ stage: S } | null>\nnode Deal {\n  Name: <text>\n}\nfunction h(flag: <boolean>, co: <c-[:Companies]->>) {\n  return flag ? co : \"x\"\n}\n";

const PARAMS: &str = "flag: <boolean>, co: <c-[:Companies]->>, t: <text>, o: <S | null>";

/// Names a row's value may be held in, bound before it is handed over.
const SETUP: &str = "  n = null\n  x = h(flag, co)\n  ok = node { Name: t }\n  bad = node { Other: t }\n  m = only(c-[:Companies]->)\n  cs = c-[:Companies]->\n  ln = [1, null, 3]\n  ll = [1, 2]\n";

/// The errors a program draws, by code.
fn errors(body: &str) -> Vec<String> {
    let source = format!("{HEAD}{body}");
    let catalog = CatalogSnapshot::load(CRM).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    match check_source(&source, &catalog, options) {
        Ok(found) => found.into_iter().filter(|d| d.severity.is_none() && d.code != "MOV_LISTEN_MISSING").map(|d| format!("{} {}", d.code, d.message)).collect(),
        Err(refused) => panic!("{source}\ndid not parse: {refused:?}"),
    }
}

/// The value held in a typed variable, handed as an argument, and returned.
fn verdicts(value: &str, ty: &str) -> [Vec<String>; 3] {
    [
        errors(&format!("function g({PARAMS}) {{\n{SETUP}  v: <{ty}> = {value}\n  return 1\n}}\n")),
        errors(&format!("function take(v: <{ty}>) {{\n  return 1\n}}\nfunction g({PARAMS}) {{\n{SETUP}  r = take({value})\n  return 1\n}}\n")),
        errors(&format!("function g({PARAMS}): <{ty}> {{\n{SETUP}  return {value}\n}}\n")),
    ]
}

/// (value, declared type, refused)
const ROWS: &[(&str, &str, bool)] = &[
    // A record type.
    ("co", "c-[:Companies]->", false),
    ("co", "c-[:People]->", true),
    ("m", "c-[:Companies]->", true),
    ("m", "c-[:Companies]-> | null", false),
    ("only(c-[:Companies]->)", "c-[:Companies]->", true),
    ("only(c-[:Companies]->)", "c-[:Companies]-> | null", false),
    ("n", "c-[:Companies]->", true),
    ("null", "c-[:Companies]->", true),
    ("flag ? null : null", "c-[:Companies]->", true),
    ("n", "c-[:Companies]-> | null", false),
    ("null", "c-[:Companies]-> | null", false),
    ("flag ? null : null", "c-[:Companies]-> | null", false),
    ("t", "c-[:Companies]->", true),
    // A declared node type.
    ("ok", "Deal", false),
    ("node { Name: t }", "Deal", false),
    ("bad", "Deal", true),
    ("node { Other: t }", "Deal", true),
    ("null", "Deal", true),
    ("null", "Deal | null", false),
    // A record literal type.
    ("{ stage: \"Seed\" }", "{ stage: S }", false),
    ("{ stage: \"Seed\", extra: 1 }", "{ stage: S }", true),
    ("({ stage: \"Seed\", extra: 1 })", "{ stage: S }", true),
    ("{ stage: t }", "{ stage: S }", true),
    ("{ stage: o }", "{ stage: S }", true),
    ("{ stage: o }", "{ stage?: S }", false),
    ("null", "{ stage: S }", true),
    ("null", "{ stage: S } | null", false),
    ("n", "{ stage: S } | null", false),
    ("{ stage: \"Seed\" }", "{ stage: S } | null", false),
    ("{ stage: t }", "{ stage: S } | null", true),
    // A union of records.
    ("null", "c-[:Companies]-> | c-[:People]->", true),
    ("null", "c-[:Companies]-> | c-[:People]-> | null", false),
    ("m", "c-[:Companies]-> | c-[:People]-> | null", false),
    ("co", "c-[:Companies]-> | c-[:People]-> | null", false),
    // Text.
    ("t", "text", false),
    ("h(flag, co)", "text", true),
    ("x", "text", true),
    ("flag ? co : \"x\"", "text", true),
    ("n", "text", true),
    ("null", "text", true),
    ("flag ? null : null", "text", true),
    ("n", "text | null", false),
    ("flag ? null : null", "text | null", false),
    ("3", "text", true),
    // A list is no text, a `null` member or not (a typed variable once let
    // the one with a `null` through).
    ("[1, 2, 3]", "text", true),
    ("[1, null]", "text", true),
    // A number.
    ("3", "number", false),
    ("t", "number", true),
    ("n", "number", true),
    ("null", "number", true),
    ("flag ? null : null", "number", true),
    ("null", "number | null", false),
    ("flag ? 1 : null", "number", true),
    ("flag ? 1 : null", "number | null", false),
    // A list whose members may be absent fits a list that says so, and
    // `json`; a list whose members never are fits both lists.
    ("[1, null, 3]", "number[]", true),
    ("ln", "number[]", true),
    ("map(ll, (e) => e > 1 ? e : null)", "number[]", true),
    ("[1, null, 3]", "(number | null)[]", false),
    ("ln", "(number | null)[]", false),
    ("map(ll, (e) => e > 1 ? e : null)", "(number | null)[]", false),
    ("[1, null, 3]", "json", false),
    ("ln", "json", false),
    ("map(ll, (e) => e > 1 ? e : null)", "json", false),
    ("[1, 2]", "number[]", false),
    ("ll", "number[]", false),
    ("[1, 2]", "(number | null)[]", false),
    ("ll", "(number | null)[]", false),
    ("map(ll, (e) => e ?? 0)", "number[]", false),
    ("filter(ln, (e) => e != null)", "number[]", false),
    ("[\"a\", null]", "number[]", true),
    ("[\"a\", null]", "(number | null)[]", true),
    // A list whose members share no type fits no type that one of them
    // does not (a typed variable once let it through).
    ("[1, \"a\"]", "number[]", true),
    ("[1, \"a\"]", "text", true),
    ("[[1, null], [2]]", "number[]", true),
    ("[[1, null], [2]]", "text", true),
    ("[1, \"a\"]", "json", false),
    // A list whose every member is absent fits any list whose members may be.
    ("[null]", "(number | null)[]", false),
    ("[null, null]", "(number | null)[]", false),
    ("[null]", "NL", false),
    ("[null]", "Score[]", false),
    ("[]", "(number | null)[]", false),
    ("[null]", "number[]", true),
    // The same, through an alias: a name and its type written in place
    // never differ.
    ("[1, null, 3]", "Ns", true),
    ("ln", "Ns", true),
    ("map(ll, (e) => e > 1 ? e : null)", "Ns", true),
    ("[1, null, 3]", "NL", false),
    ("ln", "NL", false),
    ("map(ll, (e) => e > 1 ? e : null)", "NL", false),
    ("[1, null, 3]", "Score[]", false),
    ("ll", "NL", false),
    ("ll", "Ns", false),
    ("null", "Score", false),
    // `| null` over a name that may be absent already is refused, as `number | null | null` is.
    ("null", "Score | null", true),
    ("3", "Score", false),
    ("t", "Score", true),
    ("co", "Co", false),
    ("m", "Co", true),
    ("m", "Co | null", false),
    ("null", "Either", false),
    ("co", "Either", false),
    ("null", "St", false),
    ("{ stage: t }", "St", true),
    ("\"Seed\"", "S2", false),
    ("\"Bogus\"", "S2", true),
    ("o", "S2 | null", false),
    // An option written in place: the same as its alias.
    ("\"Seed\"", "\"Seed\" | \"Series A\"", false),
    ("\"Bogus\"", "\"Seed\" | \"Series A\"", true),
    ("t", "\"Seed\" | \"Series A\"", true),
    ("o", "\"Seed\" | \"Series A\"", true),
    ("o", "\"Seed\" | \"Series A\" | null", false),
    ("[\"Seed\"]", "(\"Seed\" | \"Series A\")[]", false),
    // A list of text choices holding `null` is refused as a list of text is.
    ("[\"a\", null]", "text[]", true),
    ("[\"Seed\", null]", "S[]", true),
    ("[\"Seed\", null]", "S2[]", true),
    ("[\"Seed\", null]", "(\"Seed\" | \"Series A\")[]", true),
    ("[\"Seed\", null]", "(S | null)[]", false),
    ("[\"Seed\", null]", "(S2 | null)[]", false),
    ("[\"Seed\", null]", "(\"Seed\" | \"Series A\" | null)[]", false),
    ("[\"Seed\", \"Series A\"]", "S[]", false),
    // An option.
    ("\"Seed\"", "S", false),
    ("\"Bogus\"", "S", true),
    ("flag ? \"Seed\" : \"Series A\"", "S", false),
    ("t", "S", true),
    ("o", "S", true),
    ("o", "S | null", false),
    ("o ?? \"Seed\"", "S", false),
    ("n", "S", true),
    ("flag ? null : null", "S", true),
    ("flag ? null : null", "S | null", false),
    ("null", "S | null", false),
];

#[test]
fn a_value_gets_one_verdict_wherever_it_lands() {
    let mut disagreements = Vec::new();
    for (value, ty, refused) in ROWS {
        let [variable, argument, returned] = verdicts(value, ty);
        let said = [!variable.is_empty(), !argument.is_empty(), !returned.is_empty()];
        if said != [*refused; 3] {
            disagreements.push(format!("`{value}` into <{ty}>: expected refused={refused}, got variable={variable:?} argument={argument:?} return={returned:?}"));
        }
    }
    assert!(disagreements.is_empty(), "{}", disagreements.join("\n"));
}

/// A list whose members may be absent, refused where its members may not
/// be, names both remedies: the declared type with the author's member,
/// and the members kept present.
#[test]
fn a_list_whose_members_may_be_absent_names_both_remedies() {
    for said in verdicts("ln", "number[]").iter().flatten() {
        assert!(said.contains("a member of") && said.contains("may be absent") && said.contains("declare <(number | null)[]>") && said.contains("filter(xs, (x) => x != null)"), "{said}");
    }
    assert!(verdicts("filter(ln, (e) => e != null)", "number[]").iter().all(Vec::is_empty));
}

/// The one row where the places differ, kept as before 0.17 until the owner
/// rules (the brief of the one fit, finding 7): a list of records where one
/// record is asked for is let through by an argument and refused by a typed
/// variable and a return.
#[test]
fn a_list_of_records_differs_by_place_pending_a_ruling() {
    for value in ["cs", "c-[:Companies]->"] {
        let [variable, argument, returned] = verdicts(value, "c-[:Companies]->");
        assert_eq!([!variable.is_empty(), !argument.is_empty(), !returned.is_empty()], [true, false, true], "`{value}`: {variable:?} {argument:?} {returned:?}");
    }
}
