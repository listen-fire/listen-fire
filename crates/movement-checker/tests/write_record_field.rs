//! A value written to a field that holds a record (the catalog's `record`)
//! is held to the record's type, as TypeScript holds an object literal to
//! an object type: each member of its type, every member the catalog does
//! not mark possibly absent, and no member the type lacks
//! (MOV_WRITE_FIELD_TYPE). A write is judged by the one fit a typed
//! variable, a return and an argument are judged by, in every write form.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

/// `Deal` holds a `money` (`Value`), a list of them (`Values`), one that may
/// be absent (`MaybeValue`), a record of the union `priced` (`Either`) and a
/// relationship to an `other` (`Owner`, an edge). `CURRENCY` is how `money`
/// declares its `currency`; `WRITES` is where the write shape sits.
const CATALOG: &str = r#"{"adapters":{"crm":{"canFire":true,"constructionArgs":[],"schemas":{"":{
  "positions":{
    "Deal":{"properties":{"Name":"text","Flag":"boolean","Value":MONEY,"Values":{"kind":"list","of":MONEY},
      "MaybeValue":{"kind":"maybeAbsent","of":MONEY},"Either":{"kind":"record","position":{"kind":"union","union":"priced"}},
      "Owner":{"kind":"record","position":{"kind":"position","position":"other"}}},"edges":{"Owner":{"target":"other"}}},
    "money":{"properties":{"amount":"number","currency":CURRENCY},"edges":{}},
    "other":{"properties":{"title":"text"},"edges":{}}},
  "unions":{"priced":["money","other"]},
  "collections":{"Deal":{"target":"Deal"},"Deals":{"target":"Deal"}},
  WRITES,
  "supportsInPlaceUpdate":true}}}},"credentials":{},"plugins":{}}"#;

const MONEY: &str = r#"{"kind":"record","position":{"kind":"position","position":"money"}}"#;

const FIELDS: &str = r#"{"Name":"text","Flag":"boolean","Value":MONEY,"Values":{"kind":"list","of":MONEY},
  "MaybeValue":{"kind":"maybeAbsent","of":MONEY},"Either":{"kind":"record","position":{"kind":"union","union":"priced"}},
  "Owner":{"kind":"record","position":{"kind":"position","position":"other"}}}"#;

/// Where the catalog lets a deal be written.
#[derive(Clone, Copy)]
enum Writes {
    /// Updated in place only (`updateShapes`), as the embedder's catalog has it.
    InPlace,
    /// Created and updated (`writableRoots`).
    Root,
}

fn catalog(writes: Writes, currency: &str) -> CatalogSnapshot {
    let shape = match writes {
        Writes::InPlace => format!(r#""writableRoots":{{}},"updateShapes":{{"Deal":{{"fields":{FIELDS},"resultShape":{{"externalId":"text"}}}}}}"#),
        Writes::Root => format!(r#""writableRoots":{{"Deal":{{"fields":{FIELDS},"requiredFields":["Name"],"resultShape":{{"externalId":"text"}}}}}}"#),
    };
    let json = CATALOG.replace("WRITES", &shape).replace("MONEY", MONEY).replace("CURRENCY", currency);
    CatalogSnapshot::load(&json).unwrap_or_else(|e| panic!("{e:?}\n{json}"))
}

fn src(body: &str) -> String {
    format!("import {{ crm }} from adapters\nc = connect crm\nfunction m(deal: <c-[:Deal]->>) {{\n{body}\n}}\n")
}

fn errors_in(writes: Writes, currency: &str, body: &str) -> Vec<Diagnostic> {
    let source = src(body);
    check_source(&source, &catalog(writes, currency), options())
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity.is_none())
        .collect()
}

fn errors(writes: Writes, body: &str) -> Vec<Diagnostic> {
    errors_in(writes, "\"text\"", body)
}

fn codes(writes: Writes, body: &str) -> Vec<String> {
    errors(writes, body).into_iter().map(|d| d.code).collect()
}

/// The text a diagnostic sits on, in `body` (lines and columns count from 1).
fn sits_on(body: &str, d: &Diagnostic) -> String {
    let source = src(body);
    let lines: Vec<&str> = source.lines().collect();
    assert_eq!(d.span.start.line, d.span.end.line, "{d:?}");
    let line: Vec<char> = lines[d.span.start.line as usize - 1].chars().collect();
    line[d.span.start.col as usize - 1..d.span.end.col as usize - 1].iter().collect()
}

/// The one refusal `body` gets: MOV_WRITE_FIELD_TYPE on `on`, its message.
fn refused_on(writes: Writes, body: &str, on: &str) -> String {
    let found = errors(writes, body);
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_WRITE_FIELD_TYPE"], "{body}: {found:#?}");
    assert_eq!(sits_on(body, &found[0]), on, "{body}");
    found[0].message.clone()
}

fn clean(writes: Writes, body: &str) {
    let found = errors(writes, body);
    assert!(found.is_empty(), "{body}: {found:#?}");
}

/// The embedder's six rows, in its own catalog (an update in place).
#[test]
fn the_six_rows_of_the_report() {
    clean(Writes::InPlace, "  write deal { Value: { amount: 7, currency: \"USD\" } }");
    let number = refused_on(Writes::InPlace, "  write deal { Value: 7 }", "7");
    assert!(number.contains("'Value' on Deal is") && number.contains("this is number"), "{number}");
    let member = refused_on(Writes::InPlace, "  write deal { Value: { amount: \"oops\", currency: \"USD\" } }", "{ amount: \"oops\", currency: \"USD\" }");
    assert!(member.contains("'amount' takes number, but the value given for it is text"), "{member}");
    let missing = refused_on(Writes::InPlace, "  write deal { Value: { amount: 7 } }", "{ amount: 7 }");
    assert!(missing.contains("missing the key 'currency'"), "{missing}");
    let flag = refused_on(Writes::InPlace, "  write deal { Flag: 7 }", "7");
    assert!(flag.contains("'Flag' on Deal is boolean"), "{flag}");
    assert_eq!(codes(Writes::InPlace, "  write deal { Missing: 7 }"), ["MOV_WRITE_UNKNOWN_FIELD"]);
}

#[test]
fn an_extra_member_of_a_literal_is_refused() {
    let extra = refused_on(Writes::InPlace, "  write deal { Value: { amount: 7, currency: \"USD\", extra: 1 } }", "{ amount: 7, currency: \"USD\", extra: 1 }");
    assert!(extra.contains("'extra'"), "{extra}");
}

/// Every write form reaches the one fit.
#[test]
fn an_update_through_a_writable_root_holds_the_field() {
    refused_on(Writes::Root, "  write deal { Value: 7 }", "7");
    clean(Writes::Root, "  write deal { Value: { amount: 7, currency: \"USD\" } }");
}

#[test]
fn a_create_holds_the_field() {
    refused_on(Writes::Root, "  write c-[:Deals]-> { Name: \"a\", Value: 7 }", "7");
    let member = refused_on(Writes::Root, "  write c-[:Deals]-> { Name: \"a\", Value: { amount: \"oops\", currency: \"USD\" } }", "{ amount: \"oops\", currency: \"USD\" }");
    assert!(member.contains("'amount'"), "{member}");
    clean(Writes::Root, "  write c-[:Deals]-> { Name: \"a\", Value: { amount: 7, currency: \"USD\" } }");
}

#[test]
fn a_create_with_unique_by_and_a_match_hold_the_field() {
    refused_on(Writes::Root, "  write c-[:Deals]-> { unique by (`Name`), Name: \"a\", Value: 7 }", "7");
    refused_on(Writes::Root, "  x = match c-[:Deals]-> { unique by (`Name`), Name: \"a\", Value: 7 }", "7");
    clean(Writes::Root, "  x = match c-[:Deals]-> { unique by (`Name`), Name: \"a\", Value: { amount: 7, currency: \"USD\" } }");
}

#[test]
fn a_value_held_in_a_name_is_held_to_the_type() {
    let other = refused_on(Writes::InPlace, "  v = { title: \"x\" }\n  write deal { Value: v }", "v");
    assert!(other.contains("'Value' on Deal is"), "{other}");
    clean(Writes::InPlace, "  v: <{ amount: number, currency: text }> = { amount: 7, currency: \"USD\" }\n  write deal { Value: v }");
    clean(Writes::InPlace, "  v = { amount: 7, currency: \"USD\" }\n  write deal { Value: v }");
}

#[test]
fn the_field_read_off_a_record_writes_back_clean() {
    clean(Writes::InPlace, "  write deal { Value: deal.Value }");
    refused_on(Writes::InPlace, "  write deal { Value: deal.Flag }", "deal.Flag");
}

#[test]
fn each_record_of_a_list_is_held_to_the_type() {
    refused_on(Writes::InPlace, "  write deal { Values: 7 }", "7");
    refused_on(Writes::InPlace, "  write deal { Values: [{ amount: \"oops\", currency: \"USD\" }] }", "[{ amount: \"oops\", currency: \"USD\" }]");
    refused_on(Writes::InPlace, "  write deal { Values: [{ amount: 7 }] }", "[{ amount: 7 }]");
    clean(Writes::InPlace, "  write deal { Values: [] }");
    clean(Writes::InPlace, "  write deal { Values: [{ amount: 7, currency: \"USD\" }] }");
    clean(Writes::InPlace, "  write deal { Values: deal.Values }");
}

#[test]
fn a_record_that_may_be_absent_takes_null_and_the_type() {
    refused_on(Writes::InPlace, "  write deal { MaybeValue: 7 }", "7");
    refused_on(Writes::InPlace, "  write deal { MaybeValue: { amount: 7 } }", "{ amount: 7 }");
    clean(Writes::InPlace, "  write deal { MaybeValue: null }");
    clean(Writes::InPlace, "  write deal { MaybeValue: { amount: 7, currency: \"USD\" } }");
}

#[test]
fn a_record_of_a_union_takes_either_member() {
    refused_on(Writes::InPlace, "  write deal { Either: 7 }", "7");
    clean(Writes::InPlace, "  write deal { Either: { title: \"x\" } }");
    clean(Writes::InPlace, "  write deal { Either: { amount: 7, currency: \"USD\" } }");
}

/// A system that takes part of a record says so: a member its catalog marks
/// possibly absent may be left out, and is still held to its type.
#[test]
fn a_member_that_may_be_absent_may_be_left_out() {
    let optional = r#"{"kind":"maybeAbsent","of":"text"}"#;
    assert!(errors_in(Writes::InPlace, optional, "  write deal { Value: { amount: 7 } }").is_empty());
    let found = errors_in(Writes::InPlace, optional, "  write deal { Value: { amount: 7, currency: 7 } }");
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_WRITE_FIELD_TYPE"], "{found:#?}");
    assert!(found[0].message.contains("'currency'"), "{}", found[0].message);
}

/// A record handle is not a value: refused by its own rule, alone or in a list.
#[test]
fn a_record_handle_is_refused_by_its_own_rule() {
    let one = refused_on(Writes::InPlace, "  write deal { Value: deal }", "deal");
    assert!(one.contains("a record, not a value"), "{one}");
    let listed = refused_on(Writes::InPlace, "  write deal { Values: [deal] }", "[deal]");
    assert!(listed.contains("record"), "{listed}");
}

/// A field that is also a relationship (an edge of the record) is a link,
/// not a value: the fit leaves it to the link rules, which take these today.
#[test]
fn a_link_field_is_not_held_to_the_record_s_type() {
    for value in ["deal", "7", "{ amount: 7 }"] {
        assert_eq!(codes(Writes::Root, &format!("  write c-[:Deals]-> {{ Name: \"a\", Owner: {value} }}")), Vec::<String>::new(), "{value}");
    }
}

/// A node the run builds whose edge lands on a deal: a value written to
/// the landing's `Value` is held to `money` as a write to the module's deal
/// is (before, the landing's fields were typed with no graph, and
/// `Value: 7` checked clean).
#[test]
fn a_record_field_of_a_landing_a_node_this_run_built_holds_is_held_to_the_record_s_type() {
    let body = |fields: &str| format!("  n = node {{ deals: <c-[:Deal]->> }}\n  write n-[:deals]-> {{ Name: \"a\", {fields} }}");
    clean(Writes::Root, &body("Value: { amount: 7, currency: \"USD\" }"));
    let number = refused_on(Writes::Root, &body("Value: 7"), "7");
    assert!(number.contains("'Value' on 'deals' on a node this run built is"), "{number}");
    let missing = refused_on(Writes::Root, &body("Value: { amount: 7 }"), "{ amount: 7 }");
    assert!(missing.contains("missing the key 'currency'"), "{missing}");
}

/// A record a write gave back reads its record field as the record's type,
/// as a walked record reads it: `d.Value.nonexistent` and `v: <number> = d.Value`
/// are refused as they are off the walked `deal`, and `d.Value.amount` is a
/// number. Each way a write gives a record back that reads the field: along
/// a landing of a node this run built, and, where the write's result shape
/// names the field, created at the root too (a result shape without it is
/// read through, `MOV_READ_THROUGH_FIELD`).
#[test]
fn a_record_a_write_gave_back_reads_its_record_field_as_the_record_s_type() {
    let landed = "  built = node { deals: <c-[:Deal]->> }\n  d = write built-[:deals]-> { Name: \"a\", Value: { amount: 7, currency: \"USD\" } }";
    let created = "  d = write c-[:Deals]-> { Name: \"a\", Value: { amount: 7, currency: \"USD\" } }";
    let named_result = |body: &str| {
        let shape = format!(r#""writableRoots":{{"Deal":{{"fields":{FIELDS},"requiredFields":["Name"],"resultShape":{FIELDS}}}}}"#);
        let json = CATALOG.replace("WRITES", &shape).replace("MONEY", MONEY).replace("CURRENCY", "\"text\"");
        let source = src(body);
        check_source(&source, &CatalogSnapshot::load(&json).unwrap(), options()).unwrap().into_iter().filter(|d| d.severity.is_none()).map(|d| d.code).collect::<Vec<_>>()
    };
    for read in ["x = {}.Value.nonexistent", "v: <number> = {}.Value"] {
        let walked = codes(Writes::Root, &format!("  {}", read.replace("{}", "deal")));
        assert!(!walked.is_empty(), "{read} off the walked deal is refused");
        let read = read.replace("{}", "d");
        assert_eq!(codes(Writes::Root, &format!("{landed}\n  {read}")), walked, "{landed}\n  {read}");
        for write in [landed, created] {
            assert_eq!(named_result(&format!("{write}\n  {read}")), walked, "{write}\n  {read}, its result shape naming Value");
        }
    }
    clean(Writes::Root, &format!("{landed}\n  v: <number> = d.Value.amount"));
    for write in [landed, created] {
        assert_eq!(named_result(&format!("{write}\n  v: <number> = d.Value.amount")), Vec::<String>::new(), "{write}");
    }
}

/// The codes `source` gets, a whole program, against the deal written in place.
fn program_codes(source: &str) -> Vec<String> {
    program_errors(source).into_iter().map(|d| d.code).collect()
}

fn program_errors(source: &str) -> Vec<Diagnostic> {
    check_source(source, &catalog(Writes::Root, "\"text\""), options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.severity.is_none()).collect()
}

/// A record field's type borrowed by path (`<c-[:Deal]->.Value>`), written
/// inline or named by a `type`, is the record's type, as the field read off
/// a walked deal is: a number is refused where a `money` is asked, a member
/// it lacks is refused, and the deal's own value and its amount fit.
#[test]
fn a_record_field_s_borrowed_type_is_the_record_s_type() {
    for (head, spelled) in [("", "<c-[:Deal]->.Value>"), ("type V = <c-[:Deal]->.Value>\n", "<V>")] {
        let program = |body: &str| format!("import {{ crm }} from adapters\nc = connect crm\n{head}function m(deal: <c-[:Deal]->>) {{\n{body}\n}}\n");
        let walked = program_codes(&program("  v: <number> = deal.Value"));
        assert!(!walked.is_empty(), "a money where a number is asked is refused");
        assert!(!program_codes(&program(&format!("  v: {spelled} = 7"))).is_empty(), "{head}{spelled} given 7");
        let lacks = program_codes(&program(&format!("  v: {spelled} = deal.Value\n  x = v.nonexistent")));
        assert_eq!(lacks, program_codes(&program("  x = deal.Value.nonexistent")), "{head}{spelled}: a member it lacks");
        assert!(!lacks.is_empty(), "{head}{spelled}: a member it lacks");
        assert_eq!(program_codes(&program(&format!("  v: {spelled} = deal.Value\n  n: <number> = v.amount"))), Vec::<String>::new(), "{head}{spelled}");
    }
}

/// A node this run built, given where a parameter asks for a deal, is held
/// to the deal's record field by its structure: a number where its `Value`
/// holds a `money` is refused, a `money` fits.
#[test]
fn a_node_given_for_a_deal_parameter_is_held_to_its_record_field() {
    let program = |value: &str| {
        let money = "{ amount: 7, currency: \"USD\" }";
        let rest = format!("Values: [{money}], MaybeValue: null, Either: {money}, Owner: {{ title: \"t\" }}");
        format!("import {{ crm }} from adapters\nc = connect crm\nfunction m(deal: <c-[:Deal]->>) {{\n  return deal\n}}\nfunction n() {{\n  m(node {{ Name: \"a\", Flag: true, Value: {value}, {rest} }})\n}}\n")
    };
    let fits = program_errors(&program("{ amount: 7, currency: \"USD\" }"));
    assert!(fits.is_empty(), "{fits:#?}");
    for wrong in ["7", "{ amount: \"oops\", currency: \"USD\" }"] {
        let found = program_errors(&program(wrong));
        assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_NODE_ARG_SHAPE"], "{wrong}: {found:#?}");
        assert!(found[0].message.contains("`Value`"), "{wrong}: {}", found[0].message);
    }
}

/// A deal filed under the key `tblDeal`, showing `Deal`, whose `Value`
/// holds `VALUE`; `MORE`, the catalog's other types; `UNIONS`, its unions;
/// `WRITTEN`, the fields a deal is written with.
const HOLDER: &str = r#"{"adapters":{"crm":{"canFire":true,"constructionArgs":[],"schemas":{"":{
  "positions":{"tblDeal":{"displayName":"Deal","properties":{"Name":"text","Value":VALUE},"edges":{}}MORE},
  "unions":UNIONS,
  "collections":{"Deals":{"target":"tblDeal"}},
  "writableRoots":{"tblDeal":{"fields":WRITTEN,"resultShape":{"externalId":"text"}}}}}}},"credentials":{},"plugins":{}}"#;

const MONEY_TYPE: &str = r#","tblMoney":{"displayName":"money","properties":{"amount":"number"},"edges":{}}"#;

fn holder(value: &str, more: &str, unions: &str, written: &str) -> Result<CatalogSnapshot, String> {
    CatalogSnapshot::load(&HOLDER.replace("VALUE", value).replace("MORE", more).replace("UNIONS", unions).replace("WRITTEN", written))
}

/// A field that holds a record of a type the catalog does not describe
/// could be given anything (`Value: 7` checked clean): the catalog is
/// refused where it is loaded, as TypeScript refuses a reference to a type
/// nobody declared. The holder is named by the name it shows.
#[test]
fn a_record_field_of_a_type_the_catalog_does_not_describe_is_refused_at_load() {
    let money = r#"{"kind":"record","position":{"kind":"position","position":"tblMoney"}}"#;
    let refused = holder(money, "", "{}", r#"{"Name":"text"}"#).expect_err("a field holding an undescribed type");
    assert_eq!(refused, format!(r#"adapters.crm.schemas[""]: the module crm describes type Deal, whose field Value holds a record of type tblMoney, which the catalog does not describe: {LIST_IT}"#));
    let written = holder("\"text\"", "", "{}", &format!(r#"{{"Name":"text","Value":{money}}}"#)).expect_err("a written field holding an undescribed type");
    assert_eq!(written, format!(r#"adapters.crm.schemas[""]: the module crm describes the write of type Deal, whose field Value holds a record of type tblMoney, which the catalog does not describe: {LIST_IT}"#));
    let listed = holder(&format!(r#"{{"kind":"maybeAbsent","of":{{"kind":"list","of":{money}}}}}"#), "", "{}", r#"{"Name":"text"}"#).expect_err("a list of them");
    assert!(listed.contains("whose field Value holds a record of type tblMoney"), "{listed}");
    let described = holder(money, MONEY_TYPE, "{}", &format!(r#"{{"Name":"text","Value":{money}}}"#));
    assert!(described.is_ok(), "{described:?}");
}

/// What the module's author is told to do about a type it holds and never
/// describes: describe it, or where the system does not define what the
/// record holds, declare the field as any value.
const LIST_IT: &str = "its author lists the type among the module's entry points (marked not readable where no program reads it), so it is described; a catalog built by hand describes it among its types; where the system itself does not define what the record holds, the field is declared as any value instead (`json`), and a program reads it untyped";

/// A record of a union is refused likewise when the union, or one of its
/// members, is not described. The union is shown by the name the catalog
/// gives it, where it gives one.
#[test]
fn a_record_field_of_a_union_with_a_member_the_catalog_does_not_describe_is_refused_at_load() {
    let either = r#"{"kind":"record","position":{"kind":"union","union":"priced"}}"#;
    let member = holder(either, MONEY_TYPE, r#"{"priced":["tblMoney","gone"]},"unionDisplayNames":{"priced":"money | gone"}"#, r#"{"Name":"text"}"#).expect_err("a missing member");
    assert_eq!(member, format!(r#"adapters.crm.schemas[""]: the module crm describes type Deal, whose field Value holds a record of the union money | gone, whose member gone the catalog does not describe: {LIST_IT}"#));
    let union = holder(either, MONEY_TYPE, "{}", r#"{"Name":"text"}"#).expect_err("a missing union");
    assert_eq!(union, r#"adapters.crm.schemas[""]: the module crm describes type Deal, whose field Value holds a record of the union priced, which the catalog does not describe: describe the union; where the system itself does not define what the record holds, the field is declared as any value instead (`json`), and a program reads it untyped"#);
    let described = holder(either, MONEY_TYPE, r#"{"priced":["tblMoney"]}"#, r#"{"Name":"text"}"#);
    assert!(described.is_ok(), "{described:?}");
}

/// A `type` alias of a record field's type, used as the type of a node's own
/// field: right, as it was before the borrowed type was held to the record,
/// and the field is held to the record's type, as one borrowed inline is.
#[test]
fn a_type_alias_of_a_record_field_types_a_node_s_field() {
    let program = |body: &str| format!("import {{ crm }} from adapters\nc = connect crm\ntype V = <c-[:Deal]->.Value>\nnode N {{\n  v: <V>\n}}\nfunction m(deal: <c-[:Deal]->>) {{\n{body}\n}}\n");
    let found = program_errors(&program("  x = 1"));
    assert!(found.is_empty(), "{found:#?}");
    assert_eq!(program_codes(&program("  g = graph<N> { v: 7 }")), ["MOV_GRAPH_FIELD_TYPE"]);
    assert_eq!(program_codes(&program("  g = graph<N> { v: deal.Value }\n  n: <number> = g.v.amount")), Vec::<String>::new());
}

/// The list fit rule (a list of records fits a list of held records member
/// by member) refuses a list one of whose members is not a record of the type:
/// the second member, and a null.
#[test]
fn a_list_written_in_place_is_held_to_the_record_s_type_at_every_member() {
    let second = refused_on(Writes::InPlace, "  write deal { Values: [{ amount: 1, currency: \"x\" }, 7] }", "[{ amount: 1, currency: \"x\" }, 7]");
    assert!(second.contains("'Values' on Deal"), "{second}");
    refused_on(Writes::InPlace, "  write deal { Values: [{ amount: 1, currency: \"x\" }, { amount: \"oops\", currency: \"x\" }] }", "[{ amount: 1, currency: \"x\" }, { amount: \"oops\", currency: \"x\" }]");
}

#[test]
fn a_list_of_a_record_and_a_null_is_refused_for_a_list_of_records() {
    refused_on(Writes::InPlace, "  write deal { Values: [{ amount: 1, currency: \"x\" }, null] }", "[{ amount: 1, currency: \"x\" }, null]");
}

/// A list of records held in a name is held to the type as a list written in
/// place is: the right one fits, a list with a wrong member is refused.
#[test]
fn a_list_of_records_held_in_a_name_is_held_to_the_record_s_type() {
    clean(Writes::InPlace, "  ms = [{ amount: 1, currency: \"x\" }]\n  write deal { Values: ms }");
    let wrong = errors(Writes::InPlace, "  ms = [{ amount: 1, currency: \"x\" }, 7]\n  write deal { Values: ms }");
    assert_eq!(wrong.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_WRITE_FIELD_TYPE"], "{wrong:#?}");
    let wrong = errors(Writes::InPlace, "  ms = [{ amount: \"oops\", currency: \"x\" }]\n  write deal { Values: ms }");
    assert_eq!(wrong.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_WRITE_FIELD_TYPE"], "{wrong:#?}");
}

/// The codes `body` gets inside a function `m(deal)`, beside a node the
/// program declares whose field `V` borrows a record field of a module's type
/// (`<c-[:Deals]->.Value>`), in a catalog whose keys differ from the names
/// they show (`tblDeal`, `tblMoney`).
fn codes_beside_a_local_node(body: &str) -> Vec<String> {
    let money = r#"{"kind":"record","position":{"kind":"position","position":"tblMoney"}}"#;
    let catalog = holder(money, MONEY_TYPE, "{}", r#"{"Name":"text"}"#).unwrap();
    let source = format!("import {{ crm }} from adapters\nc = connect crm\nnode N {{\n  V: <c-[:Deal]->.Value>\n}}\nfunction m(deal: <c-[:Deals]->>) {{\n{body}\n}}\n");
    check_source(&source, &catalog, options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.severity.is_none()).map(|d| d.code).collect()
}

/// A graph built from such a node is held to the `money` the field holds, as
/// the field read off a walked deal is: a number is refused.
#[test]
fn a_local_node_s_borrowed_record_field_refuses_a_number() {
    let none: Vec<String> = Vec::new();
    assert_eq!(codes_beside_a_local_node("  v: <number> = deal.Value.amount"), none, "the walked deal's money reads as a money");
    assert!(!codes_beside_a_local_node("  v: <number> = deal.Value").is_empty(), "the walked deal's money is not a number");
    assert_eq!(codes_beside_a_local_node("  g = graph<N> { V: 7 }"), ["MOV_GRAPH_FIELD_TYPE"], "a number where a money is asked");
}

/// The node's statement written after the function that uses it: the
/// function reads the borrowed field as the record, as one written below the
/// node does, since every node settles before a function's body is checked,
/// as TypeScript reads a type wherever in the file it is declared.
#[test]
fn a_function_written_above_the_node_reads_its_borrowed_record_field_as_the_record() {
    let money = r#"{"kind":"record","position":{"kind":"position","position":"tblMoney"}}"#;
    let catalog = holder(money, MONEY_TYPE, "{}", r#"{"Name":"text"}"#).unwrap();
    let codes = |body: &str| -> Vec<String> {
        let source = format!("import {{ crm }} from adapters\nc = connect crm\nfunction m(deal: <c-[:Deals]->>) {{\n{body}\n}}\nnode N {{\n  V: <c-[:Deal]->.Value>\n}}\n");
        check_source(&source, &catalog, options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.severity.is_none()).map(|d| d.code).collect()
    };
    let right = "  g = graph<N> { V: deal.Value }\n  n: <number> = g.V.amount";
    assert_eq!(codes_beside_a_local_node(right), Vec::<String>::new());
    assert_eq!(codes(right), Vec::<String>::new());
}

/// The codes `rest` gets, written below `c = connect crm`, where `crm`'s
/// deal (`tblDeal`, showing `Deal`, collected as `Deals`) holds a `money`
/// (`tblMoney`) in its `Value` and is written with its `Name` and `Value`.
fn codes_below_the_connection(rest: &str) -> Vec<String> {
    codes_below_the_import(&format!("c = connect crm\n{rest}"), "{}")
}

/// `codes_below_the_connection`, with `rest` written below the import alone
/// (it connects where it likes), beside the library `files`.
fn codes_below_the_import(rest: &str, files: &str) -> Vec<String> {
    let money = r#"{"kind":"record","position":{"kind":"position","position":"tblMoney"}}"#;
    let json = HOLDER.replace("VALUE", money).replace("MORE", MONEY_TYPE).replace("UNIONS", "{}").replace("WRITTEN", &format!(r#"{{"Name":"text","Value":{money}}}"#));
    let json = json.replace(r#""plugins":{}"#, &format!(r#""plugins":{{}},"files":{files}"#));
    let catalog = CatalogSnapshot::load(&json).unwrap_or_else(|e| panic!("{e:?}\n{json}"));
    let source = format!("import {{ crm }} from adapters\n{rest}");
    check_source(&source, &catalog, options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.severity.is_none()).map(|d| d.code).collect()
}

/// The fourth round's I2: a function written above the node hands a text
/// to a function written below it, which writes the node's borrowed record
/// field into a deal's `Value`, or reads its `amount` as a number. Where a
/// function is written does not change what the node's field is inside it,
/// so the text is refused where it is given, and the record is not.
#[test]
fn a_function_written_above_a_node_holds_its_borrowed_record_field_to_the_record() {
    let program = |given: &str, used: &str| {
        format!(
            "function m(deal: <c-[:Deals]->>) {{\n  g(deal, graph<N> {{ V: {given} }})\n}}\nnode N {{\n  V: <c-[:Deal]->.Value>\n}}\nfunction g(deal: <c-[:Deals]->>, n: <N>) {{\n  {used}\n}}\n"
        )
    };
    for used in ["write c-[:Deals]-> { Name: deal.Name, Value: n.V }", "x: <number> = n.V.amount"] {
        assert_eq!(codes_below_the_connection(&program("\"oops\"", used)), ["MOV_GRAPH_FIELD_TYPE"], "{used}");
        assert_eq!(codes_below_the_connection(&program("deal.Value", used)), Vec::<String>::new(), "{used}");
    }
}

/// A function written above the `type` it names, and above a node typed by
/// that `type`, reads both as the record, as a function written below them
/// does.
#[test]
fn a_function_written_above_an_alias_of_a_record_field_reads_it_as_the_record() {
    let below = "type S = <c-[:Deal]->.Value>\nnode N {\n  V: <S>\n}\n";
    for (body, refused) in [
        ("  v: <S> = 7", vec!["MOV_BINDING_TYPE"]),
        ("  v: <S> = deal.Value\n  x: <number> = v.amount", vec![]),
        ("  g = graph<N> { V: 7 }", vec!["MOV_GRAPH_FIELD_TYPE"]),
        ("  g = graph<N> { V: deal.Value }\n  x: <number> = g.V.amount", vec![]),
    ] {
        let function = format!("function m(deal: <c-[:Deals]->>) {{\n{body}\n}}\n");
        assert_eq!(codes_below_the_connection(&format!("{function}{below}")), refused, "above: {body}");
        assert_eq!(codes_below_the_connection(&format!("{below}{function}")), refused, "below: {body}");
    }
}

/// A node that extends another, the two written in either order with a
/// function between them: the function reads the base's borrowed record
/// field as the record through either.
#[test]
fn two_nodes_one_extending_the_other_with_a_function_between_them_read_the_record_in_either_order() {
    let base = "node A {\n  V: <c-[:Deal]->.Value>\n}\n";
    let extended = "node B extends A {\n  W: <text>\n}\n";
    let function = |given: &str| format!("function m(deal: <c-[:Deals]->>) {{\n  b = graph<B> {{ V: {given}, W: \"w\" }}\n  x: <number> = b.V.amount\n}}\n");
    for (first, second) in [(base, extended), (extended, base)] {
        assert_eq!(codes_below_the_connection(&format!("{first}{}{second}", function("7"))), ["MOV_GRAPH_FIELD_TYPE"], "{first}");
        assert_eq!(codes_below_the_connection(&format!("{first}{}{second}", function("deal.Value"))), Vec::<String>::new(), "{first}");
    }
}

/// A node's descriptions read a name the file binds between a function and
/// the node, as 0.18.1 accepts: the name is bound when the node's own
/// statement is checked. Written above the function, the same.
#[test]
fn a_node_s_description_reads_a_name_bound_between_a_function_and_the_node() {
    let function = "function f() {\n  x = 1\n}\n";
    let tone = "tone = \"brisk\"\n";
    let node = "node N: \"each deal, ${tone}\" {\n  V: <number> \"its value, ${tone}\"\n}\n";
    assert_eq!(codes_below_the_connection(&format!("{function}{tone}{node}")), Vec::<String>::new(), "bound between");
    assert_eq!(codes_below_the_connection(&format!("{tone}{function}{node}")), Vec::<String>::new(), "bound above");
}

/// A node extends a base the file imports between a function and the node,
/// as 0.18.1 accepts.
#[test]
fn a_node_extends_a_base_imported_between_a_function_and_the_node() {
    let files = r#"{"lib/base":{"source":"export node Base {\n  V: <number>\n}\n"}}"#;
    let rest = "c = connect crm\nfunction f() {\n  x = 1\n}\nimport { Base } from \"lib/base\"\nnode B extends Base {\n  W: <text>\n}\n";
    assert_eq!(codes_below_the_import(rest, files), Vec::<String>::new());
}

/// The fifth round's I2: the connection written between a function and the
/// node whose field borrows off it. The function hands a text where the
/// node's field holds the record; it is refused where it is given, as it is
/// with the connection written first.
#[test]
fn a_function_written_above_the_connection_holds_a_node_s_borrowed_record_field_to_the_record() {
    let program = |given: &str, used: &str| {
        format!(
            "function m() {{\n  g(graph<N> {{ V: {given} }})\n}}\nc = connect crm\nnode N {{\n  V: <c-[:Deal]->.Value>\n}}\nfunction g(n: <N>) {{\n  {used}\n}}\n"
        )
    };
    for used in ["write c-[:Deals]-> { Name: \"n\", Value: n.V }", "x: <number> = n.V.amount"] {
        assert_eq!(codes_below_the_import(&program("\"oops\"", used), "{}"), ["MOV_GRAPH_FIELD_TYPE"], "{used}");
    }
}

/// A function's body reads a connection and a file value written below it,
/// as TypeScript's does: a file value is worked out before any run, so the
/// body never runs ahead of it. 0.18.1 refused each read (MOV_USE_BEFORE_BIND).
#[test]
fn a_function_reads_a_connection_and_a_file_value_written_below_it() {
    let rest = "function f() {\n  t = Text.upper(tone)\n  xs = c-[:Deals]->\n}\nc = connect crm\ntone = \"brisk\"\n";
    assert_eq!(codes_below_the_import(rest, "{}"), Vec::<String>::new());
}

/// A `money` fits it and reads back as a `money`.
#[test]
fn a_local_node_s_borrowed_record_field_takes_a_money_and_reads_it_as_one() {
    let none: Vec<String> = Vec::new();
    assert_eq!(codes_beside_a_local_node("  g = graph<N> { V: deal.Value }\n  n: <number> = g.V.amount"), none);
    assert_eq!(codes_beside_a_local_node("  b = node { V: deal.Value }\n  n: <number> = b.V.amount"), none, "a node built with the record holds it as the graph does");
    assert!(!codes_beside_a_local_node("  g = graph<N> { V: deal.Value }\n  x = g.V.nonexistent").is_empty());
}

/// A field the graph leaves out is named with the record's type, not as data.
#[test]
fn a_local_node_s_missing_record_field_is_named_by_its_type() {
    let catalog = holder(r#"{"kind":"record","position":{"kind":"position","position":"tblMoney"}}"#, MONEY_TYPE, "{}", r#"{"Name":"text"}"#).unwrap();
    let source = "import { crm } from adapters\nc = connect crm\nnode N {\n  V: <c-[:Deal]->.Value>\n}\nfunction m() {\n  g = graph<N> {}\n}\n";
    let found: Vec<Diagnostic> = check_source(source, &catalog, options()).unwrap().into_iter().filter(|d| d.severity.is_none()).collect();
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_GRAPH_FIELD_MISSING"], "{found:#?}");
    assert!(found[0].message.contains("`V` (money)"), "{}", found[0].message);
}

/// Two systems that each hold a type keyed `tblMoney`, one whose `amount`
/// is a number and one whose is text: a node whose fields borrow each one's
/// `Value` holds each field to its own system's type.
#[test]
fn a_local_node_holds_each_borrowed_record_to_its_own_system_s_type() {
    let adapter = |amount: &str| {
        format!(
            r#"{{"canFire":true,"constructionArgs":[],"schemas":{{"":{{"positions":{{"tblDeal":{{"displayName":"Deal","properties":{{"Value":{{"kind":"record","position":{{"kind":"position","position":"tblMoney"}}}}}},"edges":{{}}}},"tblMoney":{{"displayName":"money","properties":{{"amount":"{amount}"}},"edges":{{}}}}}},"collections":{{"Deals":{{"target":"tblDeal"}}}},"writableRoots":{{}}}}}}}}"#
        )
    };
    let json = format!(r#"{{"adapters":{{"crm":{},"ledger":{}}},"credentials":{{}},"plugins":{{}}}}"#, adapter("number"), adapter("text"));
    let catalog = CatalogSnapshot::load(&json).unwrap_or_else(|e| panic!("{e:?}\n{json}"));
    let codes = |body: &str| -> Vec<String> {
        let source = format!(
            "import {{ crm, ledger }} from adapters\nc = connect crm\ne = connect ledger\nnode N {{\n  V: <c-[:Deal]->.Value>\n  W: <e-[:Deal]->.Value>\n}}\nfunction m(deal: <c-[:Deals]->>, other: <e-[:Deals]->>) {{\n{body}\n}}\n"
        );
        check_source(&source, &catalog, options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.severity.is_none()).map(|d| d.code).collect()
    };
    let none: Vec<String> = Vec::new();
    assert_eq!(codes("  g = graph<N> { V: deal.Value, W: other.Value }\n  n: <number> = g.V.amount\n  t: <text> = g.W.amount"), none);
    assert_eq!(codes("  g = graph<N> { V: other.Value, W: deal.Value }"), ["MOV_GRAPH_FIELD_TYPE", "MOV_GRAPH_FIELD_TYPE"]);
    assert_eq!(codes("  g = graph<N> { V: deal.Value, W: deal.Value }"), ["MOV_GRAPH_FIELD_TYPE"]);
}

/// A record field's record fits a field that asks for one of its shape
/// wherever the asking type was written, as TypeScript relates two object
/// types: a `money` of one system fits a node field borrowed from another
/// system's `money` of the same members, and still not one whose `amount`
/// is text.
#[test]
fn a_held_record_fits_a_field_asking_for_its_shape_whichever_system_the_type_was_written_on() {
    let adapter = |amount: &str| {
        format!(
            r#"{{"canFire":true,"constructionArgs":[],"schemas":{{"":{{"positions":{{"tblDeal":{{"displayName":"Deal","properties":{{"Value":{{"kind":"record","position":{{"kind":"position","position":"tblMoney"}}}}}},"edges":{{}}}},"tblMoney":{{"displayName":"money","properties":{{"amount":"{amount}"}},"edges":{{}}}}}},"collections":{{"Deals":{{"target":"tblDeal"}}}},"writableRoots":{{}}}}}}}}"#
        )
    };
    let json = format!(r#"{{"adapters":{{"crm":{},"ledger":{},"books":{}}},"credentials":{{}},"plugins":{{}}}}"#, adapter("number"), adapter("number"), adapter("text"));
    let catalog = CatalogSnapshot::load(&json).unwrap_or_else(|e| panic!("{e:?}\n{json}"));
    let codes = |body: &str| -> Vec<String> {
        let source = format!(
            "import {{ crm, ledger, books }} from adapters\nc = connect crm\ne = connect ledger\nb = connect books\nnode N {{\n  V: <c-[:Deal]->.Value>\n}}\nfunction m(other: <e-[:Deals]->>, worded: <b-[:Deals]->>) {{\n{body}\n}}\n"
        );
        check_source(&source, &catalog, options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.severity.is_none()).map(|d| d.code).collect()
    };
    assert_eq!(codes("  g = graph<N> { V: other.Value }\n  n: <number> = g.V.amount"), Vec::<String>::new());
    assert_eq!(codes("  g = graph<N> { V: worded.Value }"), ["MOV_GRAPH_FIELD_TYPE"]);
}

/// A held record whose member is a choice fits one asking for a choice that
/// takes every value it can be, in any order, as TypeScript relates two
/// unions of literals: the same choices in another order fit, fewer fit,
/// and one value outside them is refused.
#[test]
fn a_held_record_s_choice_fits_one_that_takes_its_every_value_in_any_order() {
    let adapter = |currencies: &str| {
        format!(
            r#"{{"canFire":true,"constructionArgs":[],"schemas":{{"":{{"positions":{{"tblDeal":{{"displayName":"Deal","properties":{{"Value":{{"kind":"record","position":{{"kind":"position","position":"tblMoney"}}}}}},"edges":{{}}}},"tblMoney":{{"displayName":"money","properties":{{"currency":{{"kind":"enum","options":{currencies}}}}},"edges":{{}}}}}},"collections":{{"Deals":{{"target":"tblDeal"}}}},"writableRoots":{{}}}}}}}}"#
        )
    };
    let json = format!(
        r#"{{"adapters":{{"crm":{},"ordered":{},"fewer":{},"wider":{}}},"credentials":{{}},"plugins":{{}}}}"#,
        adapter(r#"["EUR","USD"]"#),
        adapter(r#"["USD","EUR"]"#),
        adapter(r#"["EUR"]"#),
        adapter(r#"["EUR","GBP"]"#)
    );
    let catalog = CatalogSnapshot::load(&json).unwrap_or_else(|e| panic!("{e:?}\n{json}"));
    let codes = |from: &str| -> Vec<String> {
        let source = format!(
            "import {{ crm, {from} }} from adapters\nc = connect crm\no = connect {from}\nnode N {{\n  V: <c-[:Deal]->.Value>\n}}\nfunction m(deal: <o-[:Deals]->>) {{\n  g = graph<N> {{ V: deal.Value }}\n}}\n"
        );
        check_source(&source, &catalog, options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.severity.is_none()).map(|d| d.code).collect()
    };
    assert_eq!(codes("ordered"), Vec::<String>::new(), "the same choices in another order");
    assert_eq!(codes("fewer"), Vec::<String>::new(), "fewer choices");
    assert_eq!(codes("wider"), ["MOV_GRAPH_FIELD_TYPE"], "a value outside the choices");
}

/// The codes of a listen whose stated payload `P` has the field `V` of type
/// `payload_v`, firing a function over `N`, whose `V` borrows a deal's
/// `Value`; `hooks` lands a body its module never describes.
fn listen_codes(payload_v: &str) -> Vec<String> {
    let hooks = r#""hooks":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{"Request":{"properties":{},"edges":{},"undescribed":true}},"collections":{"Requests":{"target":"Request","readable":false,"listenable":true,"delivery":"connection"}},"writableRoots":{}}}},"#;
    let shape = format!(r#""writableRoots":{{"Deal":{{"fields":{FIELDS},"requiredFields":["Name"],"resultShape":{{"externalId":"text"}}}}}}"#);
    let json = CATALOG.replacen(r#"{"adapters":{"#, &format!(r#"{{"adapters":{{{hooks}"#), 1).replace("WRITES", &shape).replace("MONEY", MONEY).replace("CURRENCY", "\"text\"");
    let catalog = CatalogSnapshot::load(&json).unwrap_or_else(|e| panic!("{e:?}\n{json}"));
    let source = format!(
        "import {{ crm, hooks as hooks_module }} from adapters\nc = connect crm\nhooks = connect hooks_module\nnode P {{\n  V: {payload_v}\n}}\nnode N {{\n  V: <c-[:Deal]->.Value>\n}}\nfunction f(n: <N>) {{\n  x: <number> = n.V.amount\n}}\nlisten to hooks-[:Requests]-><P> fire f\n"
    );
    check_source(&source, &catalog, options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.severity.is_none()).map(|d| d.code).collect()
}

/// A listen's stated payload is held to the fired function's node field by
/// field, a borrowed record field as the record (I1 of the fourth round): a
/// text where a `money` is asked is refused, as it is in a graph of `N`; a
/// payload whose `V` borrows the same `Value` fits.
#[test]
fn a_listen_s_payload_is_held_to_a_node_field_that_borrows_a_record_field() {
    assert_eq!(listen_codes("<text>"), ["MOV_LISTEN_SHAPE_MISMATCH"]);
    assert_eq!(listen_codes("<c-[:Deal]->.Value>"), Vec::<String>::new());
}

/// The codes `source` gets against the deal's catalog (written as a root)
/// with `adapters`, more adapters, and `top`, more of the catalog's top
/// level (each ending in a comma).
fn codes_beside(adapters: &str, top: &str, source: &str) -> Vec<String> {
    let shape = format!(r#""writableRoots":{{"Deal":{{"fields":{FIELDS},"requiredFields":["Name"],"resultShape":{{"externalId":"text"}}}}}}"#);
    let json = CATALOG.replacen(r#"{"adapters":{"#, &format!(r#"{{{top}"adapters":{{{adapters}"#), 1).replace("WRITES", &shape).replace("MONEY", MONEY).replace("CURRENCY", "\"text\"");
    let catalog = CatalogSnapshot::load(&json).unwrap_or_else(|e| panic!("{e:?}\n{json}"));
    check_source(source, &catalog, options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().filter(|d| d.severity.is_none()).map(|d| d.code).collect()
}

/// A node an extraction is shaped by, whose field borrows a deal's `Value`:
/// the extracted record's field is the record, so it reads as one and writes
/// back into a deal's `Value`, as the deal's own `Value` does; a number is
/// still not one. The field is bound to a name before it is read on, as any
/// record's field is (MOV_READ_THROUGH_FIELD is that rule's, not this one's).
#[test]
fn an_extraction_s_node_field_that_borrows_a_record_field_is_the_record() {
    let program = |body: &str| {
        format!("import {{ crm }} from adapters\nc = connect crm\nnode N: \"a deal's value\" {{\n  Value: <c-[:Deal]->.Value> \"its value\"\n}}\nfunction m(deal: <c-[:Deal]->>) {{\n  r = only(extract([deal.Name], N))\n  v = r?.Value\n{body}\n}}\n")
    };
    let models = r#""models":["claude-opus-5"],"#;
    assert_eq!(codes_beside("", models, &program("  n: <number | null> = v?.amount\n  write deal { Value: v ?? deal.Value }")), Vec::<String>::new());
    assert_eq!(codes_beside("", models, &program("  n: <text | null> = v?.amount")), ["MOV_BINDING_TYPE"]);
}

/// A write's answer typed by a node whose field borrows a deal's `Value`:
/// the answer's field is the record, read and written back as the deal's
/// own `Value` is.
#[test]
fn an_answer_s_node_field_that_borrows_a_record_field_is_the_record() {
    let forms = r#""forms":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{"Submission":{"properties":{"Id":"text"},"edges":{}}},"collections":{"Forms":{"target":"Form"}},"writableRoots":{"Form":{"fields":{"Title":"text","Fields":"json"},"requiredFields":["Title","Fields"],"resultShape":{"externalId":"text","Url":"text"},"edges":{"Submissions":{"target":"Submission","readable":false,"listenable":true,"identity":"Id","answerShapeFrom":"Fields"}}}}}}},"#;
    let program = |body: &str| {
        format!("import {{ crm, forms as forms_module }} from adapters\nc = connect crm\nforms = connect forms_module\nnode Answer {{\n  Value: <c-[:Deal]->.Value>\n}}\nfunction m(deal: <c-[:Deal]->>) {{\n  f = write forms-[:Forms]-> {{ Title: \"How much?\", Fields: Answer }}\n  s = await f-[:Submissions]->\n{body}\n}}\n")
    };
    assert_eq!(codes_beside(forms, "", &program("  v = s.Value\n  n: <number> = v.amount\n  write deal { Value: s.Value }")), Vec::<String>::new());
    assert_eq!(codes_beside(forms, "", &program("  v = s.Value\n  n: <text> = v.amount")), ["MOV_BINDING_TYPE"]);
}

/// A record of values written in place types no node's field, written there
/// or named by a `type`, so no extraction promises members the run was not
/// handed (the fourth round's review supposed it might).
#[test]
fn a_record_written_in_place_types_no_node_field() {
    for (top, field) in [("", "<{ amount: number }>"), ("type R = <{ amount: number }>\n", "<R>")] {
        let source = format!("import {{ crm }} from adapters\nc = connect crm\n{top}node N {{\n  V: {field}\n}}\n");
        let refused = match check_source(&source, &catalog(Writes::Root, "\"text\""), options()) {
            Ok(found) => found.into_iter().filter(|d| d.severity.is_none()).map(|d| d.code).collect::<Vec<_>>(),
            Err(parsed) => vec![format!("{parsed:?}")],
        };
        assert!(!refused.is_empty(), "{source}");
    }
}
