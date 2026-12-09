//! 0.17's `DateTime.toIso(x)` answers text, and where a date and time is
//! wanted the checker's remedy is `x` itself. Each place is held here to the
//! old call: the old answer (evaluated as the engine evaluates it; the
//! checker now refuses the old program) against the value itself, over a
//! date and time held as a module hands one back. They differ in each place,
//! so `listen-fire upgrade` applies the fix only with `--all`.
use super::test_time::block_on;
use super::text_joined::{Shop, evaluated, held_answer};
use super::*;
use serde_json::{Value as Json, json};

fn catalog() -> Catalog {
    let json = json!({
        "adapters": { "shop": { "constructionArgs": [], "canFire": true, "schemas": { "": {
            "positions": {
                "Customer": { "properties": { "A": "datetime", "Stamp": "datetime", "Xs": { "kind": "list", "of": "datetime" } }, "edges": {} },
                "Total": { "properties": { "Note": "text", "At": "datetime", "Day": "date" }, "edges": {} }
            },
            "collections": { "Customer": { "target": "Customer", "readable": false, "listenable": true, "delivery": "connection" }, "Totals": { "target": "Total" } },
            "writableRoots": { "Total": { "fields": { "Note": "text", "At": "datetime", "Day": "date" }, "resultShape": { "externalId": "text" } } }
        } } } },
        "credentials": {}, "plugins": {}
    });
    Catalog::from_json(&json.to_string()).unwrap()
}

/// The fields `fields` writes, the customer holding `held`, checked clean
/// and run.
fn written(fields: &str, held: Data) -> Data {
    let source = format!("import {{ shop }} from adapters\nstore = connect shop\nfunction m(c: <store-[:Customer]->>) {{\n  write store-[:Totals]-> {{ {fields} }}\n}}\nlisten to store-[:Customer]-> fire m\n");
    let catalog = catalog();
    let problems: Vec<Problem> = check(&source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
    assert_eq!(problems, vec![], "{source}");
    let event = Event::new("shop", held).of_type("customer").about("Customer", "c1");
    let input = RunInput::new(&source, event, "2026-12-09T12:00:00.000Z").function("m").catalog(catalog);
    let mut shop = Shop::default();
    match block_on(run(&mut Hosts::new().adapters(&mut shop), &input)).unwrap() {
        Outcome::Finished(_) => {}
        other => panic!("not finished: {other:?}\n{source}\n{:?}", shop.calls),
    }
    let (_, args) = shop.calls.iter().find(|(method, _)| method == "createRecord").unwrap_or_else(|| panic!("nothing written: {:?}", shop.calls));
    args.get("fields").cloned().unwrap_or(Data::Null)
}

/// How a date and time may be held: with an offset, with a space, as a
/// date, written out, a day its month lacks, a number of milliseconds, text
/// that reads as none, and absent.
fn held_forms() -> Vec<Json> {
    vec![
        json!("2026-03-12T23:30:00-05:00"),
        json!("2026-03-12 23:30:00"),
        json!("2026-03-12"),
        json!("12 March 2026"),
        json!("2026-02-30T09:30"),
        json!(1.7e12),
        json!("soon"),
        Json::Null,
    ]
}

/// An ordering answers alike wherever the value reads as a date and time;
/// text that reads as none was absent to the old call (never ordered) and
/// is ordered as text now. Equality compared the UTC text, and now the text
/// as held.
#[test]
fn a_comparison_of_the_value_itself_differs_from_the_old_call() {
    let stamp = "2026-03-13T00:00:00Z";
    for a in held_forms() {
        let at = json!({ "a": a, "stamp": stamp });
        let (old, new) = (evaluated("DateTime.toIso(a) > stamp", at.clone()), evaluated("a > stamp", at.clone()));
        if a == json!("soon") {
            assert_eq!((old, new), (json!(false), json!(true)), "{a}");
        } else {
            assert_eq!(old, new, "{a}");
        }
    }
    let at = json!({ "a": "2026-03-12T23:30:00-05:00", "stamp": "2026-03-13T04:30:00.000Z" });
    assert_eq!((evaluated("DateTime.toIso(a) == stamp", at.clone()), evaluated("a == stamp", at)), (json!(true), json!(false)));
    let at = json!({ "a": "2026-03-12T23:30:00-05:00", "stamp": "2026-03-12T23:30:00-05:00" });
    assert_eq!((evaluated("DateTime.toIso(a) == stamp", at.clone()), evaluated("a == stamp", at)), (json!(false), json!(true)));
}

/// A function given the value writes it as held, where it wrote the UTC text.
#[test]
fn a_function_given_the_value_itself_writes_it_as_held() {
    for (a, old, new) in [
        (json!("2026-03-12T23:30:00-05:00"), "2026-03-13T04:30:00.000Z", "2026-03-12T23:30:00-05:00"),
        (json!("2026-03-12 23:30:00"), "2026-03-12T23:30:00.000Z", "2026-03-12 23:30:00"),
        (json!("soon"), "", "soon"),
        (Json::Null, "", ""),
    ] {
        let at = json!({ "a": a });
        assert_eq!((evaluated("\"${DateTime.toIso(a)}\"", at.clone()), evaluated("\"${a}\"", at)), (json!(old), json!(new)), "{a}");
    }
}

/// A sort keyed by the value ranks each key as a keyed sort does
/// (`order_limit::sort_by_order_key_as`): a member written out
/// (`12 March 2026`) was read by the old call and is ranked last now.
#[test]
fn a_sort_keyed_by_the_value_itself_ranks_otherwise() {
    use movement_parser::lowering::expression::{OrderDirection, SortCompare};
    let members = held_forms();
    let old: Vec<_> = members.iter().map(|m| held_answer("DateTime.toIso(x)", json!({ "x": m }))).collect();
    let new: Vec<_> = members.iter().map(|m| held_answer("x", json!({ "x": m }))).collect();
    let ranked = |keys: &[crate::js::Js], direction| crate::order_limit::sort_by_order_key_as(SortCompare::Datetime, keys, direction);
    assert_eq!(ranked(&old, None), [5, 2, 3, 1, 0, 4, 6, 7]);
    assert_eq!(ranked(&new, None), [5, 2, 1, 0, 3, 4, 6, 7]);
    assert_eq!(ranked(&old, Some(OrderDirection::Desc)), [0, 1, 2, 3, 5, 4, 6, 7]);
    assert_eq!(ranked(&new, Some(OrderDirection::Desc)), [0, 1, 2, 5, 3, 4, 6, 7]);
    // Two members at one instant, held otherwise, tie both ways.
    let ties = [json!("2026-03-12T23:30:00-05:00"), json!("2026-03-13T04:30:00Z")];
    let old: Vec<_> = ties.iter().map(|m| held_answer("DateTime.toIso(x)", json!({ "x": m }))).collect();
    let new: Vec<_> = ties.iter().map(|m| held_answer("x", json!({ "x": m }))).collect();
    assert_eq!((ranked(&old, None), ranked(&new, None)), (vec![0, 1], vec![0, 1]));
}

/// A write sends a date and time field as it is held: the module received
/// the UTC text the old call wrote, and now the value as held.
#[test]
fn a_field_written_the_value_itself_receives_it_as_held() {
    for (a, utc) in [("2026-03-12T23:30:00-05:00", "2026-03-13T04:30:00.000Z"), ("2026-03-12 23:30:00", "2026-03-12T23:30:00.000Z")] {
        let held = || Data::map([("A", Data::text(a))]);
        assert_eq!(written("Note: DateTime.toIso(c.A)", held()).get("Note").cloned(), Some(Data::text(utc)));
        assert_eq!(written("At: c.A", held()).get("At").cloned(), Some(Data::text(a)));
        // A date field takes the text the call writes, before and after.
        assert_eq!(written("Day: DateTime.toIso(c.A)", held()).get("Day").cloned(), Some(Data::text(utc)));
    }
}
