//! A field read off a value that has no fields is refused, whatever holds the
//! value: a date, a date and time or a file, as text, a number and a
//! true/false value are, under the one code `MOV_TEXT_HAS_NO_FIELDS`, and a
//! list whose members are such values, at any depth. Until 0.17 a date's read
//! checked clean and was silently untyped. A field read across a list of
//! records, and a field read off a JSON value or a value the checker cannot
//! type, stay as they were.

use movement_checker::{CheckOptions, Severity, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"w":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
  "Monster":{"properties":{"Name":"text","Born":"date","At":"datetime","Doc":"file","Meta":"json","MaybeMeta":{"kind":"maybeAbsent","of":"json"},
    "Tags":{"kind":"list","of":"text"},"Dates":{"kind":"list","of":"date"},
    "Infos":{"kind":"list","of":{"kind":"record","position":{"kind":"position","position":"Info"}}},
    "Lookup":{"kind":"dict","of":"number"}},
   "edges":{"Lair":{"target":"Note"}}},
  "Info":{"properties":{"Owner":"text"},"edges":{}},
  "Note":{"properties":{"Title":"text"},"edges":{}}},
  "collections":{"Monsters":{"target":"Monster"}},"writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;

/// The errors and warnings `body` draws inside `go(params)`, as code and message.
fn told(params: &str, body: &str) -> Vec<(String, String)> {
    let source = format!("import {{ w }} from adapters\nco = connect w\nfunction go({params}) {{\n{body}\n  return 1\n}}\n");
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options)
        .unwrap_or_else(|e| panic!("{source}: {e:?}"))
        .into_iter()
        .filter(|d| d.severity != Some(Severity::Info) && d.code != "MOV_HOP_FILTER_ENGINE")
        .map(|d| (d.code, d.message))
        .collect()
}

fn codes(params: &str, body: &str) -> Vec<String> {
    told(params, body).into_iter().map(|(code, _)| code).collect()
}

const X: &str = "x: <co-[:Monster]->>";

#[test]
fn a_field_read_off_a_date_a_date_and_time_or_a_file_is_refused() {
    for (params, body) in [
        ("d: <date>", "  y = d.foo"),
        ("d: <date>", "  y = d?.foo"),
        ("d: <date>", "  y = d.foo == null"),
        ("d: <date>", "  y = d.foo.bar"),
        ("d: <datetime>", "  y = d.foo"),
        ("d: <file>", "  y = d.foo"),
        (X, "  b = x.Born\n  y = b.foo"),
        (X, "  y = x.Born.foo"),
        (X, "  y = x.Born?.foo"),
        (X, "  y = co-[:Monsters]->.Born.foo"),
        (X, "  y = co-[z:Monsters WHERE z.Born.foo == 1]->"),
        (X, "  y = map(x.Dates, (d) => d.foo)"),
        (X, "  y = x.Dates[0].foo"),
        ("d: <{ a: date }>", "  y = d.a.foo"),
        ("d: <{ a: date }>", "  y = d.a?.foo"),
        ("", "  by = List.keyBy([@current_date], (n) => \"k\")\n  y = by.key?.foo"),
        // One fault, one diagnostic: the member may be absent too, and `?.`
        // would not make the read one.
        ("", "  by = List.keyBy([@current_date], (n) => \"k\")\n  y = by.key.foo"),
    ] {
        assert_eq!(codes(params, body), ["MOV_TEXT_HAS_NO_FIELDS"], "({params}) {body}");
    }
}

#[test]
fn a_field_read_off_a_list_whose_members_have_no_fields_is_refused() {
    for (params, body, code) in [
        ("d: <date[]>", "  y = d.foo", "MOV_TEXT_HAS_NO_FIELDS"),
        ("d: <datetime[]>", "  y = d.foo", "MOV_TEXT_HAS_NO_FIELDS"),
        ("d: <file[]>", "  y = d.foo", "MOV_TEXT_HAS_NO_FIELDS"),
        (X, "  b = x.Dates\n  y = b.foo", "MOV_TEXT_HAS_NO_FIELDS"),
        (X, "  y = x.Dates.foo", "MOV_TEXT_HAS_NO_FIELDS"),
        ("", "  ds = map([1], (n) => @current_date)\n  y = ds.foo", "MOV_TEXT_HAS_NO_FIELDS"),
        ("d: <{ a: date[] }>", "  y = d.a.foo", "MOV_TEXT_HAS_NO_FIELDS"),
        // A list of lists: its members' members have no fields either.
        ("d: <number[][]>", "  y = d.foo", "MOV_TEXT_HAS_NO_FIELDS"),
        (X, "  b = co-[:Monsters]->.Tags\n  y = b.foo", "MOV_TEXT_HAS_NO_FIELDS"),
        (X, "  b = co-[:Monsters]->.Born\n  y = b.foo", "MOV_TEXT_HAS_NO_FIELDS"),
        // Text and numbers behind a record's member, and a list field read on.
        ("d: <{ a: text }>", "  y = d.a.foo", "MOV_TEXT_HAS_NO_FIELDS"),
        ("d: <{ a: number[] }>", "  y = d.a.foo", "MOV_TEXT_HAS_NO_FIELDS"),
        ("", "  by = List.keyBy([\"a\"], (n) => \"k\")\n  y = by.key?.foo", "MOV_TEXT_HAS_NO_FIELDS"),
        (X, "  y = x.Tags.foo", "MOV_TEXT_HAS_NO_FIELDS"),
    ] {
        assert_eq!(codes(params, body), [code], "({params}) {body}");
    }
}

#[test]
fn the_refusal_says_what_the_value_is_and_where_the_field_is() {
    assert_eq!(
        told("d: <date>", "  y = d.foo"),
        [(
            "MOV_TEXT_HAS_NO_FIELDS".to_string(),
            "'d' is a date, and a date has no fields — 'foo' is not something it holds. Use the date itself ('d'), or read 'foo' off the record the date came from".to_string()
        )]
    );
    assert_eq!(
        told("d: <datetime[]>", "  y = d.foo"),
        [(
            "MOV_TEXT_HAS_NO_FIELDS".to_string(),
            "'d' is a list of date and times, and a date and time has no fields — 'foo' is not something its members hold. Use the members themselves ('d'), or read 'foo' off the records the date and times came from".to_string()
        )]
    );
    assert_eq!(
        told("d: <number[][]>", "  y = d.foo"),
        [(
            "MOV_TEXT_HAS_NO_FIELDS".to_string(),
            "'d' is a list of lists of numbers, and a number has no fields — 'foo' is not something its members hold. Use the members themselves ('d'), or read 'foo' off the records the numbers came from".to_string()
        )]
    );
    assert_eq!(
        told(X, "  y = x.Born.foo"),
        [(
            "MOV_TEXT_HAS_NO_FIELDS".to_string(),
            "'x.Born' is a date, and a date has no fields — 'foo' is not something it holds. Use the date itself ('x.Born'), or read 'foo' off the record the date came from".to_string()
        )]
    );
}

#[test]
fn a_field_read_across_records_or_off_json_stays() {
    for (params, body) in [
        (X, "  y = x-[:Lair]->.Title"),
        (X, "  y = co-[:Monsters]->.Name"),
        (X, "  y = map(x-[:Lair]->, (n) => n.Title)"),
        (X, "  b = x.Infos\n  y = b.Owner"),
        ("d: <{ a: number }[]>", "  y = d.a"),
        ("d: <{ a: number }[][]>", "  y = d.a"),
        ("j: <json>", "  y = j.foo"),
        ("j: <json[]>", "  y = j.foo"),
        (X, "  j = x.MaybeMeta\n  y = j.foo"),
        (X, "  j = x.Meta\n  y = j.foo"),
        ("d: <{ a: json }>", "  y = d.a.foo"),
        (X, "  b = x.Lookup\n  y = b.foo"),
        ("", "  z = first([])\n  y = z.foo"),
        // The value itself, not a field of it.
        ("d: <date>", "  y = d"),
        (X, "  y = x.Born"),
        (X, "  y = co-[:Monsters]->.Born"),
    ] {
        assert_eq!(told(params, body), [], "({params}) {body}");
    }
}

#[test]
fn a_sort_keyed_off_a_date_member_is_said_once() {
    let said = codes(X, "  y = Date.sort(x.Dates, (d) => d.foo)");
    assert_eq!(said.len(), 1, "{said:?}");
}
