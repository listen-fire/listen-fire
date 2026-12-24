//! A program names a record type by the name the type shows; the catalog
//! files each type under its module's own id. One function turns the name
//! into the id wherever program text names a type: the name one type shows
//! stands for that type, a name two types show is refused by the records
//! that hold each, and a name none shows is the unknown type it always was.
//!
//! Two bases of one connection, each with a table `Deals`, are the example:
//! each table is its own type (`tblA`, `tblB`), shown as `Deals`.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const PRELUDE: &str = "import { pipeline as pipeline_module } from adapters\npipeline = connect pipeline_module\n\n";

fn catalog(positions: &str) -> CatalogSnapshot {
    catalog_with(positions, r#""writableRoots":{}"#)
}

/// `rest`: the schema's members after its collections (unions, writable roots).
fn catalog_with(positions: &str, rest: &str) -> CatalogSnapshot {
    CatalogSnapshot::load(&format!(
        r#"{{"adapters":{{"pipeline":{{"canFire":false,"constructionArgs":[],"schemas":{{"":{{"positions":{{
          "Base":{{"properties":{{"Name":"text"}},"edges":{{}}}},
          {positions}}},
          "collections":{{"Bases":{{"target":"Base"}}}},{rest}}}}}}}}},"credentials":{{}},"plugins":{{}}}}"#
    ))
    .unwrap()
}

/// One base's `Deals`, filed under its table id.
const ONE_BASE: &str = r#"
  "Base \"Pipeline Tracker\"":{"properties":{"Name":"text"},"edges":{"Deals":{"target":"tblA"}}},
  "tblA":{"properties":{"Stage":"text"},"edges":{},"displayName":"Deals"}"#;

/// Both bases' `Deals`: two types that show one name.
const TWO_BASES: &str = r#"
  "Base \"Pipeline Tracker\"":{"properties":{"Name":"text"},"edges":{"Deals":{"target":"tblA"}}},
  "Base \"Ops\"":{"properties":{"Name":"text"},"edges":{"Deals":{"target":"tblB"}}},
  "tblA":{"properties":{"Stage":"text"},"edges":{},"displayName":"Deals"},
  "tblB":{"properties":{"Amount":"text"},"edges":{},"displayName":"Deals"}"#;

fn checked(positions: &str, body: &str) -> Vec<Diagnostic> {
    checked_against(&catalog(positions), body)
}

fn checked_against(catalog: &CatalogSnapshot, body: &str) -> Vec<Diagnostic> {
    everything_against(catalog, body).into_iter().filter(|d| d.severity.is_none()).collect()
}

/// Every diagnostic, the hints included.
fn everything_against(catalog: &CatalogSnapshot, body: &str) -> Vec<Diagnostic> {
    let source = format!("{PRELUDE}{body}");
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

fn codes(found: &[Diagnostic]) -> Vec<&str> {
    found.iter().map(|d| d.code.as_str()).collect()
}

const CLEAN: [&str; 0] = [];

#[test]
fn a_written_type_name_one_position_shows_stands_for_its_key() {
    // A parameter's type, and the record it types is the key's.
    let reads_its_own = checked(ONE_BASE, "function score(d: <pipeline-[:Deals]->>) {\n  return d.Stage\n}\n");
    assert_eq!(codes(&reads_its_own), CLEAN, "{reads_its_own:#?}");
    let reads_another = checked(ONE_BASE, "function score(d: <pipeline-[:Deals]->>) {\n  return d.Amount\n}\n");
    assert_eq!(codes(&reads_another), ["MOV_UNKNOWN_PROPERTY"], "{reads_another:#?}");
    assert!(reads_another[0].message.starts_with("Deals has no field 'Amount'"), "the message shows the name: {}", reads_another[0].message);

    // An `IS` test.
    let tested = checked(ONE_BASE, "function score(d: <pipeline-[:Deals]->>) {\n  if (d is <pipeline-[:Deals]->>) {\n    return d.Stage\n  }\n  return \"\"\n}\n");
    assert_eq!(codes(&tested), CLEAN, "{tested:#?}");

    // A field's type borrowed by path.
    let borrowed = checked(ONE_BASE, "function score() {\n  s: <pipeline-[:Deals]->.Stage> = \"Seed\"\n  return s\n}\n");
    assert_eq!(codes(&borrowed), CLEAN, "{borrowed:#?}");
}

#[test]
fn a_written_type_name_two_positions_show_is_refused_by_their_members() {
    let refused = |body: &str| {
        let found = checked(TWO_BASES, body);
        assert_eq!(codes(&found), ["MOV_TYPE_NAME_AMBIGUOUS"], "{body}: {found:#?}");
        let message = found[0].message.clone();
        // The holders show no name, and their keys become ids: the fields tell the two apart.
        for each in ["the edge 'Deals' of another record type (fields: Stage)", "the edge 'Deals' of another record type (fields: Amount)"] {
            assert!(message.contains(each), "the message tells each `Deals` by the edge that reaches it and its fields ({each}): {message}");
        }
        message
    };
    let message = refused("function score(d: <pipeline-[:Deals]->>) {\n  return d.Stage\n}\n");
    assert!(message.starts_with("'Deals' is the name of 2 types 'pipeline' holds"), "{message}");
    refused("function score(r: <pipeline-[:Base]->>) {\n  if (r is <pipeline-[:Deals]->>) {\n    return 1\n  }\n  return 0\n}\n");
    refused("function score() {\n  s: <pipeline-[:Deals]->.Stage> = \"Seed\"\n  return s\n}\n");

    // A name no type shows is the unknown type it was.
    let unknown = checked(TWO_BASES, "function score(d: <pipeline-[:Deal]->>) {\n  return d.Stage\n}\n");
    assert_eq!(codes(&unknown), ["MOV_UNKNOWN_POSITION"], "{unknown:#?}");
}

/// The review's I1, at the level the checker answers it: the verdict on a
/// name written alone comes from the catalog the check is handed, whatever
/// else the project's files walk. Two files, `a.mvt` naming `Deals` alone
/// and `b.mvt` walking the other base, against one catalog that holds both
/// bases' `Deals`: `a.mvt` has one verdict, refused by the name's members.
/// That the tool hands the same catalog to the project's check and to the
/// check of `a.mvt` alone is the tool's to show (stage 4).
#[test]
fn a_name_written_alone_has_the_verdict_of_the_catalog_whatever_the_project_walks() {
    let a = "function score(d: <pipeline-[:Deals]->>) {\n  return d.Stage\n}\n";
    let b = "function ops() {\n  names = pipeline-[x:Bases WHERE x.Name == \"Ops\"]-> { return x.Name }\n  return names\n}\n";
    let alone = codes(&checked(TWO_BASES, a)).iter().map(|c| c.to_string()).collect::<Vec<_>>();
    let with_b = codes(&checked(TWO_BASES, &format!("{a}\n{b}"))).iter().map(|c| c.to_string()).collect::<Vec<_>>();
    assert_eq!(alone, ["MOV_TYPE_NAME_AMBIGUOUS"]);
    assert_eq!(with_b, alone, "the other file's walk does not change what the name stands for");
}

/// One base's `Deals`, whose fields are enums, filed under its table id.
const ONE_BASE_OF_ENUMS: &str = r#"
  "Base \"Pipeline Tracker\"":{"properties":{"Name":"text"},"edges":{"Deals":{"target":"tblA"}}},
  "tblA":{"properties":{"Stage":{"kind":"enum","options":["Lead","Won"]},"action":{"kind":"enum","options":["created","deleted"]}},"edges":{},"displayName":"Deals"}"#;

/// The values a written address pins are held against the enums of the
/// type its name stands for, not of a type keyed by the name.
#[test]
fn the_values_a_written_address_pins_are_checked_against_the_type_the_name_stands_for() {
    for pin in ["action == \"bogus\"", "Stage == \"Bogus\""] {
        let found = checked(ONE_BASE_OF_ENUMS, &format!("function score(d: <pipeline-[:Deals WHERE {pin}]->>) {{\n  return d.Stage\n}}\n"));
        assert_eq!(codes(&found), ["MOV_ENUM_UNKNOWN_VALUE"], "{pin}: {found:#?}");
    }
}

/// An `IS` whose address has a WHERE names its type as any other written
/// name does: a name two types show is refused, never left to narrow nothing.
#[test]
fn an_is_test_with_a_where_on_a_name_two_types_show_is_refused() {
    let found = checked(TWO_BASES, "function score(r: <pipeline-[:Base]->>) {\n  if (r is <pipeline-[:Deals WHERE Stage == \"Won\"]->>) {\n    return 1\n  }\n  return 0\n}\n");
    assert_eq!(codes(&found), ["MOV_TYPE_NAME_AMBIGUOUS"], "{found:#?}");
}

/// The name an `IS` test writes is read once: the key it stands for is not
/// read again as a name. `Old Deals` is keyed `Deals`, a name two other
/// types show.
#[test]
fn an_is_test_reads_its_written_name_once() {
    let positions = r#"
      "Deals":{"properties":{"Stage":"text"},"edges":{},"displayName":"Old Deals"},
      "tblB":{"properties":{"Amount":"text"},"edges":{},"displayName":"Deals"},
      "tblC":{"properties":{"Amount":"text"},"edges":{},"displayName":"Deals"}"#;
    let found = checked(positions, "function score(r: <pipeline-[:Base]->>) {\n  if (r is <pipeline-[:`Old Deals`]->>) {\n    return 1\n  }\n  return 0\n}\n");
    assert_eq!(codes(&found), CLEAN, "{found:#?}");
}

/// `Ops`' `Tables` edge lands on its own `Deals` or its `Contacts`; its
/// `Mixed` edge on either base's `Deals`. `Pipeline Tracker` holds a
/// second `Deals`.
fn ops_tables() -> CatalogSnapshot {
    let positions = r#"
      "appP":{"properties":{"Name":"text"},"edges":{"Deals":{"target":"tblA"}},"displayName":"Pipeline Tracker"},
      "appO":{"properties":{"Name":"text"},"edges":{
        "Tables":{"target":"opsTables","polymorphic":true,"writable":true},
        "Mixed":{"target":"mixed","polymorphic":true,"writable":true}},"displayName":"Ops"},
      "tblA":{"properties":{"Stage":"text"},"edges":{},"displayName":"Deals"},
      "tblB":{"properties":{"Amount":"text"},"edges":{},"displayName":"Deals"},
      "tblC":{"properties":{"Email":"text"},"edges":{},"displayName":"Contacts"}"#;
    let root = |field: &str| format!(r#"{{"fields":{{"{field}":"text"}},"requiredFields":[],"resultShape":{{"externalId":"text"}}}}"#);
    let rest = format!(
        r#""unions":{{"opsTables":["tblB","tblC"],"mixed":["tblA","tblB"]}},"writableRoots":{{"tblA":{},"tblB":{},"tblC":{}}}"#,
        root("Stage"),
        root("Amount"),
        root("Email")
    );
    catalog_with(positions, &rest)
}

/// A write's explicit type names one of the edge's own targets: it is read
/// among them, not among everything the connection holds.
#[test]
fn a_written_type_on_an_edge_is_read_among_the_edges_targets() {
    let wrote = |body: &str| checked_against(&ops_tables(), &format!("function add(ops: <pipeline-[:Ops]->>) {{\n  {body}\n  return 1\n}}\n"));
    let deals = wrote("write ops-[:Tables]-><Deals> { Amount: \"1\" }");
    assert_eq!(codes(&deals), CLEAN, "the one Deals the edge lands on: {deals:#?}");
    let another = wrote("write ops-[:Tables]-><Deals> { Stage: \"Won\" }");
    assert_eq!(codes(&another), ["MOV_WRITE_UNKNOWN_FIELD"], "the write is handed Ops' Deals, which has no Stage: {another:#?}");
    let contacts = wrote("write ops-[:Tables]-><Contacts> { Email: \"a@b.c\" }");
    assert_eq!(codes(&contacts), CLEAN, "{contacts:#?}");
    let both = wrote("write ops-[:Mixed]-><Deals> { Amount: \"1\" }");
    assert_eq!(codes(&both), ["MOV_TYPE_NAME_AMBIGUOUS"], "two of the edge's targets show the name: {both:#?}");
    let none = wrote("write ops-[:Tables]-><Leads> { Amount: \"1\" }");
    assert_eq!(codes(&none), ["MOV_LINKED_TYPE_MISMATCH"], "{none:#?}");
    let elsewhere = wrote("write ops-[:Mixed]-><Contacts> { Email: \"a@b.c\" }");
    assert_eq!(codes(&elsewhere), ["MOV_LINKED_TYPE_MISMATCH"], "a type of the connection the edge does not land on: {elsewhere:#?}");
}

/// The refusal speaks in names: each type and each record that holds one by
/// the name it shows, never by a key, which is a module's id. A type reached
/// only through a union, and a holder that shows no name, are said without
/// their keys too.
#[test]
fn the_refusal_names_types_and_their_holders_by_the_names_they_show() {
    let message = |positions: &str, rest: &str| {
        let found = checked_against(&catalog_with(positions, rest), "function score(d: <pipeline-[:Deals]->>) {\n  return 1\n}\n");
        assert_eq!(codes(&found), ["MOV_TYPE_NAME_AMBIGUOUS"], "{found:#?}");
        found[0].message.clone()
    };
    let through_a_union = message(
        r#"
      "appP":{"properties":{"Name":"text"},"edges":{"Deals":{"target":"tblA"}},"displayName":"Pipeline Tracker"},
      "appO":{"properties":{"Name":"text"},"edges":{"Tables":{"target":"opsTables","polymorphic":true}},"displayName":"Ops"},
      "tblA":{"properties":{"Stage":"text"},"edges":{},"displayName":"Deals"},
      "tblB":{"properties":{"Amount":"text"},"edges":{},"displayName":"Deals"},
      "tblC":{"properties":{"Email":"text"},"edges":{},"displayName":"Contacts"}"#,
        r#""unions":{"opsTables":["tblB","tblC"]},"writableRoots":{}"#,
    );
    for name in ["Pipeline Tracker", "Ops"] {
        assert!(through_a_union.contains(name), "{name}: {through_a_union}");
    }
    for key in ["appP", "appO", "tblA", "tblB", "opsTables"] {
        assert!(!through_a_union.contains(key), "{key}: {through_a_union}");
    }
    let unshown_holder = message(
        r#"
      "appX":{"properties":{"Name":"text"},"edges":{"Deals":{"target":"tblA"}}},
      "appO":{"properties":{"Name":"text"},"edges":{"Deals":{"target":"tblB"}},"displayName":"Ops"},
      "tblA":{"properties":{"Stage":"text"},"edges":{},"displayName":"Deals"},
      "tblB":{"properties":{"Amount":"text"},"edges":{},"displayName":"Deals"}"#,
        r#""writableRoots":{}"#,
    );
    assert!(unshown_holder.contains("Ops"), "{unshown_holder}");
    for key in ["appX", "appO", "tblA", "tblB"] {
        assert!(!unshown_holder.contains(key), "{key}: {unshown_holder}");
    }
}

/// One way to spell a type: by the name it shows. Its key is a module's id
/// and no program writes it, wherever program text names a type.
#[test]
fn a_type_is_written_by_the_name_it_shows_never_by_its_key() {
    let refused = |body: &str, code: &str| {
        let found = checked(ONE_BASE, body);
        assert_eq!(codes(&found), [code], "{body}: {found:#?}");
    };
    refused("function score(d: <pipeline-[:tblA]->>) {\n  return 1\n}\n", "MOV_UNKNOWN_POSITION");
    refused("function score(d: <pipeline-[:tblA WHERE Stage == \"Won\"]->>) {\n  return 1\n}\n", "MOV_UNKNOWN_POSITION");
    refused("function score(r: <pipeline-[:Base]->>) {\n  if (r is <pipeline-[:tblA]->>) {\n    return 1\n  }\n  return 0\n}\n", "MOV_UNKNOWN_POSITION");
    refused("function score() {\n  s: <pipeline-[:tblA]->.Stage> = \"Seed\"\n  return s\n}\n", "MOV_BORROW_UNKNOWN_ROOT");
    let written = checked_against(&ops_tables(), "function add(ops: <pipeline-[:Ops]->>) {\n  write ops-[:Tables]-><tblB> { Amount: \"1\" }\n  return 1\n}\n");
    assert_eq!(codes(&written), ["MOV_LINKED_TYPE_MISMATCH"], "{written:#?}");
}

/// A base whose `Deals` edge announces changes to its table, filed under the table's id.
fn listenable_deals() -> CatalogSnapshot {
    CatalogSnapshot::load(
        r#"{"adapters":{"pipeline":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
          "Base":{"properties":{"Name":"text"},"edges":{"Deals":{"target":"tblA","listenable":true}}},
          "tblA":{"properties":{"Stage":"text"},"edges":{},"displayName":"Deals"}},
          "collections":{"Bases":{"target":"Base"}},"writableRoots":{}}}}},"credentials":{},"plugins":{}}"#,
    )
    .unwrap()
}

/// A file with no listen is shown one to paste for a function whose
/// parameter names a record type: the walk to the edge that announces that
/// type, found by the name the parameter writes.
#[test]
fn the_missing_listen_hint_walks_to_the_type_a_parameter_names() {
    let found = everything_against(&listenable_deals(), "function f(d: <pipeline-[:Deals]->>) {\n  return 1\n}\n");
    let hints: Vec<&str> = found.iter().filter(|d| d.code == "MOV_LISTEN_MISSING").map(|d| d.message.as_str()).collect();
    assert_eq!(hints.len(), 1, "{found:#?}");
    assert!(hints[0].ends_with("listen to pipeline-[:Bases]->-[:Deals]-> fire f"), "{}", hints[0]);
}

/// A connection that holds one type, `Deals`, filed under its table id.
fn only_deals() -> CatalogSnapshot {
    CatalogSnapshot::load(
        r#"{"adapters":{"pipeline":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
          "tblA":{"properties":{"Stage":"text"},"edges":{},"displayName":"Deals"}},
          "collections":{},"writableRoots":{}}}}},"credentials":{},"plugins":{}}"#,
    )
    .unwrap()
}

fn apply(source: &str, fix: &serde_json::Value) -> String {
    let mut lines: Vec<String> = source.split('\n').map(String::from).collect();
    let mut edits: Vec<&serde_json::Value> = fix["edits"].as_array().unwrap().iter().collect();
    edits.sort_by_key(|e| std::cmp::Reverse((e["span"]["start"]["line"].as_u64().unwrap(), e["span"]["start"]["col"].as_u64().unwrap())));
    for edit in edits {
        let at = |side: &str| (edit["span"][side]["line"].as_u64().unwrap() as usize - 1, edit["span"][side]["col"].as_u64().unwrap() as usize - 1);
        let ((sl, sc), (el, ec)) = (at("start"), at("end"));
        let tail = lines[el][ec..].to_string();
        let head = lines[sl][..sc].to_string();
        let joined = format!("{head}{}{tail}", edit["text"].as_str().unwrap());
        lines.splice(sl..=el, joined.split('\n').map(String::from));
    }
    lines.join("\n")
}

/// What the checker shows an author, or offers to write, names a type by
/// the name it shows: an offered fix, applied, checks clean, and no text
/// holds a key.
#[test]
fn what_the_checker_offers_to_write_names_a_type_by_the_name_it_shows() {
    let body = "function score(d: <pipeline-[:Nope]->>) {\n  return d.Stage\n}\n";
    let found = checked_against(&only_deals(), body);
    assert_eq!(codes(&found), ["MOV_UNKNOWN_POSITION"], "{found:#?}");
    assert!(!found[0].message.contains("tblA"), "{}", found[0].message);
    let fixed = apply(&format!("{PRELUDE}{body}"), found[0].fix.as_ref().expect("a fix"));
    let again = checked_against(&only_deals(), fixed.strip_prefix(PRELUDE).unwrap());
    assert_eq!(codes(&again), CLEAN, "{fixed}: {again:#?}");

    // The lists of what a connection has.
    for body in [
        "function score(d: <pipeline-[:Deals]->>) {\n  if (d is <pipeline-[:Nope]->>) {\n    return 1\n  }\n  return 0\n}\n",
        "function score() {\n  s: <pipeline-[:Nope]->.Stage> = \"Seed\"\n  return s\n}\n",
    ] {
        let found = checked_against(&only_deals(), body);
        assert!(!found.is_empty(), "{body}");
        for d in &found {
            assert!(d.message.contains("Deals") && !d.message.contains("tblA"), "{body}: {}", d.message);
        }
    }

    // A union's types, where a write names none of them.
    let none = checked_against(&ops_tables(), "function add(ops: <pipeline-[:Ops]->>) {\n  write ops-[:Tables]-><Leads> { Amount: \"1\" }\n  return 1\n}\n");
    assert_eq!(codes(&none), ["MOV_LINKED_TYPE_MISMATCH"], "{none:#?}");
    assert!(none[0].message.contains("(Deals | Contacts)"), "{}", none[0].message);
}

/// A type only written to has no position, and its catalog entry carries no
/// name it shows, so its key is what it shows. A borrowed type names it as
/// it names any other: through the one function, among every type of the
/// connection, so a name it and another type both show is refused.
#[test]
fn a_type_only_written_to_is_named_by_what_it_shows_among_every_type() {
    let root = |field: &str| format!(r#"{{"fields":{{"{field}":"text"}},"requiredFields":[],"resultShape":{{"externalId":"text"}}}}"#);
    let borrowed = |positions: &str, roots: &str, written: &str| {
        let catalog = catalog_with(positions, &format!(r#""writableRoots":{{{roots}}}"#));
        checked_against(&catalog, &format!("function score() {{\n  s: <pipeline-[:{written}]->.Amount> = \"1\"\n  return s\n}}\n"))
    };
    let alone = format!(r#""tblW":{}"#, root("Amount"));
    let by_what_it_shows = borrowed(ONE_BASE, &alone, "tblW");
    assert_eq!(codes(&by_what_it_shows), CLEAN, "{by_what_it_shows:#?}");
    let by_another_name = borrowed(ONE_BASE, &alone, "Wins");
    assert_eq!(codes(&by_another_name), ["MOV_BORROW_UNKNOWN_ROOT"], "{by_another_name:#?}");

    // `Wins` is what the root only written to shows, and what `tblA` shows.
    let shown_twice = r#"
      "tblA":{"properties":{"Amount":"text"},"edges":{},"displayName":"Wins"}"#;
    let both = borrowed(shown_twice, &format!(r#""Wins":{}"#, root("Amount")), "Wins");
    assert_eq!(codes(&both), ["MOV_TYPE_NAME_AMBIGUOUS"], "{both:#?}");
}

/// An `IS` on a name no type shows is refused once: the text names nothing
/// after, so a key written out is never read as the type it keys.
#[test]
fn an_is_test_on_a_name_no_type_shows_names_nothing_after_its_refusal() {
    let found = checked_against(
        &ops_tables(),
        "function score(r: <pipeline-[:Contacts]->>) {\n  if (r is <pipeline-[:tblA]->>) {\n    return 1\n  }\n  return 0\n}\n",
    );
    assert_eq!(codes(&found), ["MOV_UNKNOWN_POSITION"], "{found:#?}");
    // A union subject is not narrowed to the type the key keys: its arm reads only what every member offers.
    let narrowed = checked_against(
        &ops_tables(),
        "function score(r: <pipeline-[:opsTables]->>) {\n  if (r is <pipeline-[:tblB]->>) {\n    return r.Amount\n  }\n  return \"\"\n}\n",
    );
    assert_eq!(codes(&narrowed)[0], "MOV_UNKNOWN_POSITION", "{narrowed:#?}");
    assert!(narrowed.iter().any(|d| d.message.contains("Amount")), "the arm still holds a Deals or a Contacts: {narrowed:#?}");
}

/// The type a write lands on is said, and offered to borrow from, by the
/// name it shows: the borrow the refusal offers checks.
#[test]
fn the_type_a_write_lands_on_is_offered_to_borrow_by_the_name_it_shows() {
    let catalog = CatalogSnapshot::load(
        r#"{"adapters":{"pipeline":{"canFire":false,"constructionArgs":[],"schemas":{"":{"supportsInPlaceUpdate":true,"positions":{
          "tblA":{"properties":{"Name":"text","Stage":{"kind":"enum","options":["Seed","Growth"]}},"edges":{},"displayName":"Deals"}},
          "collections":{"Deals":{"target":"tblA"}},
          "writableRoots":{"tblA":{"fields":{"Name":"text","Stage":{"kind":"enum","options":["Seed","Growth"]}},"resultShape":{}}}}}}},"credentials":{},"plugins":{}}"#,
    )
    .unwrap();
    let extracted = |annotation: &str| {
        let body = format!("function main(e: <pipeline-[:Deals]->>) {{\n  found = extract from [e.`Name`] {{\n    got: {annotation} \"the value\"\n  }}\n  write e {{ Stage ?: found.got }}\n}}\n");
        // The keyword's retirement is said of every such extraction, beside the point here.
        checked_against(&catalog, &body).into_iter().filter(|d| d.code != "MOV_EXTRACT_KEYWORD_RETIRED").collect::<Vec<_>>()
    };
    let conflict = extracted("<text>");
    assert_eq!(codes(&conflict), ["MOV_EXTRACT_TYPE_CONFLICT"], "{conflict:#?}");
    assert!(conflict[0].message.contains("`got: <pipeline-[:Deals]->.Stage> \"…\"`"), "{}", conflict[0].message);
    assert!(!conflict[0].message.contains("tblA"), "{}", conflict[0].message);
    let borrowed = extracted("<pipeline-[:Deals]->.Stage>");
    assert_eq!(codes(&borrowed), CLEAN, "{borrowed:#?}");
}
