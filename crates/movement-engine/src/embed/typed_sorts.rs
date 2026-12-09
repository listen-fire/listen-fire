//! `Number.sort` by a function key, and a typed sort inside a walk's
//! brackets, checked and run: the members come back ranked by what the
//! function answers, and the bracket's sort is evaluated per record.

use super::number_folds::{Shop, catalog};
use super::test_time::block_on;
use super::*;

/// The fields `m` writes, from a checked and run `source`.
fn written(source: &str) -> Data {
    let catalog = catalog();
    let problems: Vec<Problem> = check(source, &catalog, LANGUAGE_VERSION).into_iter().filter(|p| p.severity == Severity::Error).collect();
    assert_eq!(problems, vec![], "{source}");
    let event = Event::new("shop", Data::map([("Name", Data::text("Ada"))])).of_type("customer").about("Customer", "c1");
    let input = RunInput::new(source, event, "2026-12-09T12:00:00.000Z").function("m").catalog(catalog);
    let mut shop = Shop::default();
    match block_on(run(&mut Hosts::new().adapters(&mut shop), &input)).unwrap() {
        Outcome::Finished(_) => {}
        other => panic!("not finished: {other:?}\n{:?}", shop.calls),
    }
    let (_, args) = shop.calls.iter().find(|(method, _)| method == "createRecord").unwrap_or_else(|| panic!("nothing written: {:?}", shop.calls));
    args.get("fields").cloned().unwrap_or(Data::Null)
}

#[test]
fn a_keyed_typed_sort_runs() {
    let source = "import { shop } from adapters\nstore = connect shop\nfunction m(c: <store-[:Customer]->>) {\n  orders = c-[o:Orders]-> { return o }\n  ranked = Number.sort(orders, (o) => o.Amount, { order: \"desc\" })\n  write store-[:Totals]-> { Note: Text.join(map(ranked, (o) => \"${o.Amount}\"), \",\") }\n}\nlisten to store-[:Customer]-> fire m\n";
    assert_eq!(written(source).get("Note").cloned(), Some(Data::text("3,2,1")));
}

/// Inside a hop's brackets a typed sort is read as outside them
/// (`Number.sort(xs, { order: "desc" })` is `NUMBER.SORT(xs, "desc")`) and
/// evaluated for each record the hop lands on.
#[test]
fn a_typed_sort_in_walk_brackets_is_evaluated() {
    let source = "import { shop } from adapters\nstore = connect shop\nfunction m(c: <store-[:Customer]->>) {\n  write store-[:Totals]-> { Sum: count(c-[o:Orders WHERE (first(Number.sort([0, o.Amount], { order: \"desc\" })) ?? 0) > 1]->) }\n}\nlisten to store-[:Customer]-> fire m\n";
    assert_eq!(written(source).get("Sum").cloned(), Some(Data::Number(2.0)));
}
