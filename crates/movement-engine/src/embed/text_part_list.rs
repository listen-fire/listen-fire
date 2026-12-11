//! 0.17 refuses a list written into an interpolated text (`"Tags: ${tags}"`):
//! the author writes `Text.join`. What a run writes for such a part today is
//! held here against `Text.join(tags, ",")`, value by value, so the fix
//! `listen-fire upgrade` makes is unasked exactly where the two write the
//! same text. The old program is evaluated as the engine evaluates any
//! expression: the checker, which now refuses it, never sees it.

use super::test_time::block_on;
use super::text_joined::{Shop, evaluated};
use super::*;
use serde_json::{Value as Json, json};

fn written(text: &str, xs: &Json) -> Json {
    evaluated(text, json!({ "xs": xs }))
}

/// For each list, what the part writes and what the join writes.
#[test]
fn a_list_written_into_text_is_its_members_joined_by_a_comma() {
    let same = |xs: Json| {
        assert_eq!(written("\"${xs}\"", &xs), written("Text.join(xs, \",\")", &xs), "{xs}");
        assert_eq!(written("\"Tags: ${xs}!\"", &xs), written("\"Tags: ${Text.join(xs, \",\")}!\"", &xs), "{xs}");
        written("\"${xs}\"", &xs)
    };
    assert_eq!(same(json!(["a", "b"])), json!("a,b"));
    assert_eq!(same(json!(["a"])), json!("a"));
    assert_eq!(same(json!([])), json!(""));
    assert_eq!(same(json!(["a,b", "c"])), json!("a,b,c"));
    assert_eq!(same(json!(["a", "", "c"])), json!("a,,c"));
    // An absent list: the part writes nothing, and the join of nothing is
    // empty text.
    assert_eq!(written("\"Tags: ${xs}!\"", &Json::Null), json!("Tags: !"));
    assert_eq!(same(Json::Null), json!(""));
    // Where they differ: an absent member is empty text in the part and
    // skipped by the join.
    let gap = json!(["a", null, "c"]);
    assert_eq!((written("\"${xs}\"", &gap), written("Text.join(xs, \",\")", &gap)), (json!("a,,c"), json!("a,c")));
    // A list of lists is flattened by the part; the join writes each member
    // list as the part would.
    let nested = json!([["a", "b"], ["c"]]);
    assert_eq!((written("\"${xs}\"", &nested), written("Text.join(xs, \",\")", &nested)), (json!("a,b,c"), json!("a,b,c")));
    // Numbers: each written by the one number formatter both ways.
    let numbers = json!([1, 2.5, 1e21]);
    assert_eq!((written("\"${xs}\"", &numbers), written("Text.join(xs, \",\")", &numbers)), (json!("1,2.5,1e+21"), json!("1,2.5,1e+21")));
    let numbers = json!([1, null, 2.5]);
    assert_eq!((written("\"${xs}\"", &numbers), written("Text.join(xs, \",\")", &numbers)), (json!("1,,2.5"), json!("1,2.5")));
    // An absent member (`0 / 0` answers absent), which a list of numbers may
    // hold: written as empty text by the part, skipped by the join. So a
    // list of numbers gets no fix.
    let nan = evaluated("\"${[1, 0 / 0, 2]}\"", json!({}));
    assert_eq!((nan, evaluated("Text.join([1, 0 / 0, 2], \",\")", json!({}))), (json!("1,,2"), json!("1,2")));
    let booleans = json!([true, false]);
    assert_eq!((written("\"${xs}\"", &booleans), written("Text.join(xs, \",\")", &booleans)), (json!("true,false"), json!("true,false")));
    // A list literal whose member may be absent, through a name bound to it
    // as in place: the part wrote the absent member as empty text, the join
    // skips it. So it gets no fix.
    assert_eq!(evaluated("Text.regexExtract(t, \"a\")", json!({ "t": "b" })), Json::Null);
    let bound = json!({ "zs": ["b", null] });
    assert_eq!(evaluated("\"${[t, Text.regexExtract(t, \"a\")]}\"", json!({ "t": "b" })), json!("b,"));
    assert_eq!((evaluated("\"${zs}\"", bound.clone()), evaluated("Text.join(zs, \",\")", bound)), (json!("b,"), json!("b")));
    // Dates and dates and times: no fix is offered (the checker refuses
    // `Text.join` of them); the two write the same text, a date and time in
    // UTC.
    let days = "[Date.parse(\"2026-03-12\"), Date.parse(\"2026-03-13\")]";
    assert_eq!((evaluated(&format!("\"${{{days}}}\""), json!({})), evaluated(&format!("Text.join({days}, \",\")"), json!({}))), (json!("2026-03-12,2026-03-13"), json!("2026-03-12,2026-03-13")));
    let stamps = "[DateTime.parse(\"2026-03-12T10:00:00Z\"), DateTime.parse(\"2026-03-13T23:30:00-05:00\")]";
    let utc = json!("2026-03-12T10:00:00.000Z,2026-03-14T04:30:00.000Z");
    assert_eq!((evaluated(&format!("\"${{{stamps}}}\""), json!({})), evaluated(&format!("Text.join({stamps}, \",\")"), json!({}))), (utc.clone(), utc));
    // `Text.concat` given the list writes what the part writes.
    assert_eq!(written("Text.concat(\"Tags: \", xs)", &gap), json!("Tags: a,,c"));
    // And for a list of text, what its join by a comma writes: the members
    // joined by a comma and no space, as 0.16 wrote a list into text
    // (v0.16.0 js.rs `to_text`, `parts.join(",")`). So `upgrade` makes that
    // rewrite unasked for a list of text, and for no other.
    for xs in [json!(["a", "b"]), json!(["a"]), json!([]), json!(["a b", "c"])] {
        assert_eq!(written("Text.concat(\"a\", xs)", &xs), written("Text.concat(\"a\", Text.join(xs, \",\"))", &xs), "{xs}");
    }
    assert_eq!(written("Text.concat(\"a\", xs)", &json!(["b", "c"])), json!("ab,c"));
}

fn catalog() -> Catalog {
    let json = json!({
        "adapters": { "shop": { "constructionArgs": [], "canFire": true, "schemas": { "": {
            "positions": {
                "Customer": { "properties": { "Name": "text", "Tags": { "kind": "list", "of": "text" }, "Maybe": { "kind": "maybeAbsent", "of": { "kind": "list", "of": "text" } } }, "edges": {} },
                "Total": { "properties": { "Note": "text" }, "edges": {} }
            },
            "collections": { "Customer": { "target": "Customer", "readable": false, "listenable": true, "delivery": "connection" }, "Totals": { "target": "Total" } },
            "writableRoots": { "Total": { "fields": { "Note": "text" }, "resultShape": { "externalId": "text" } } }
        } } } },
        "credentials": {},
        "plugins": {}
    });
    Catalog::from_json(&json.to_string()).unwrap()
}

/// What `Note: note` writes, the customer holding `fields`: the program
/// checked clean and run.
fn noted(note: &str, fields: Vec<(&str, Data)>) -> String {
    let source = format!("import {{ shop }} from adapters\nstore = connect shop\nfunction m(c: <store-[:Customer]->>) {{\n  write store-[:Totals]-> {{ Note: {note} }}\n}}\nlisten to store-[:Customer]-> fire m\n");
    let catalog = catalog();
    let problems: Vec<Problem> = check(&source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
    assert_eq!(problems, vec![], "{source}");
    let mut held = vec![("Name", Data::text("Ada"))];
    held.extend(fields);
    let event = Event::new("shop", Data::map(held)).of_type("customer").about("Customer", "c1");
    let input = RunInput::new(&source, event, "2026-12-10T12:00:00.000Z").function("m").catalog(catalog);
    let mut shop = Shop::default();
    match block_on(run(&mut Hosts::new().adapters(&mut shop), &input)).unwrap() {
        Outcome::Finished(_) => {}
        other => panic!("not finished: {other:?}\n{source}\n{:?}", shop.calls),
    }
    let (_, args) = shop.calls.iter().find(|(method, _)| method == "createRecord").unwrap_or_else(|| panic!("nothing written: {:?}", shop.calls));
    let note = args.get("fields").and_then(|f| f.get("Note")).cloned().unwrap_or(Data::Null);
    note.as_text().unwrap_or_else(|| panic!("{note:?}")).to_string()
}

/// The rewrite, a text literal nested in a part of one, parses, checks
/// clean and runs over a list a module hands back: present, empty, holding
/// a member it should not (absent, in a list declared as text), and a list
/// that may itself be absent.
#[test]
fn the_join_written_in_the_part_runs_as_the_part_did() {
    let tags = |members: &[Option<&str>]| Data::List(members.iter().map(|m| m.map_or(Data::Null, Data::text)).collect());
    let rewrite = "\"Tags: ${Text.join(c.Tags, \",\")}!\"";
    for (members, answer) in [(vec![Some("a"), Some("b")], "Tags: a,b!"), (vec![], "Tags: !"), (vec![Some("a,b"), Some("")], "Tags: a,b,!")] {
        let held = Json::Array(members.iter().map(|m| m.map_or(Json::Null, |t| json!(t))).collect());
        assert_eq!(evaluated("\"Tags: ${xs}!\"", json!({ "xs": held })), json!(answer));
        assert_eq!(noted(rewrite, vec![("Tags", tags(&members))]), answer);
    }
    // A member a module should not hand back: the old part wrote it as
    // empty text, the join skips it.
    assert_eq!(evaluated("\"Tags: ${xs}!\"", json!({ "xs": ["a", null, "c"] })), json!("Tags: a,,c!"));
    assert_eq!(noted(rewrite, vec![("Tags", tags(&[Some("a"), None, Some("c")]))]), "Tags: a,c!");
    // A list that may be absent: absent, the part wrote nothing and the join
    // writes empty text.
    let maybe = "\"Tags: ${Text.join(c.Maybe, \",\")}!\"";
    assert_eq!(noted(maybe, vec![]), "Tags: !");
    assert_eq!(noted(maybe, vec![("Maybe", tags(&[Some("a"), Some("b")]))]), "Tags: a,b!");
}
