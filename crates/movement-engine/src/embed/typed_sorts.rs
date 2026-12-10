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

/// The text `note` answers in `m`, after `lines`, checked and run.
fn noted(lines: &str, note: &str) -> Data {
    let source = format!("import {{ shop }} from adapters\nstore = connect shop\nfunction m(c: <store-[:Customer]->>) {{\n{lines}\n  write store-[:Totals]-> {{ Note: {note} }}\n}}\nlisten to store-[:Customer]-> fire m\n");
    written(&source).get("Note").cloned().unwrap_or(Data::Null)
}

/// The names of `ranked`'s members, in order.
const NAMES: &str = "Text.join(map(ranked, (r) => r.n), \",\")";

#[test]
fn equal_keys_keep_their_order() {
    let rows = "  rows = [{ k: 1, n: \"a\" }, { k: 0, n: \"b\" }, { k: 1, n: \"c\" }, { k: 0, n: \"d\" }]";
    assert_eq!(noted(&format!("{rows}\n  ranked = Number.sort(rows, (r) => r.k)"), NAMES), Data::text("b,d,a,c"));
    assert_eq!(noted(&format!("{rows}\n  ranked = Number.sort(rows, (r) => r.k, {{ order: \"desc\" }})"), NAMES), Data::text("a,c,b,d"));
    assert_eq!(noted(&format!("{rows}\n  ranked = Text.sort(rows, (r) => \"${{r.k}}\")"), NAMES), Data::text("b,d,a,c"));
}

/// Descending ranks the present keys largest first; an absent key goes
/// last, in the order its members came.
#[test]
fn absent_keys_go_last_in_either_order() {
    let rows = "  rows = [{ k: \"1\", n: \"a\" }, { k: \"\", n: \"b\" }, { k: \"3\", n: \"c\" }, { k: \"x\", n: \"d\" }, { k: \"2\", n: \"e\" }]";
    assert_eq!(noted(&format!("{rows}\n  ranked = Number.sort(rows, (r) => Number.parse(r.k), {{ order: \"desc\" }})"), NAMES), Data::text("c,e,a,b,d"));
    assert_eq!(noted(&format!("{rows}\n  ranked = Number.sort(rows, (r) => Number.parse(r.k))"), NAMES), Data::text("a,e,c,b,d"));
    let dated = "  rows = [{ k: \"2026-01-02\", n: \"a\" }, { k: \"no\", n: \"b\" }, { k: \"2026-01-03\", n: \"c\" }]";
    assert_eq!(noted(&format!("{dated}\n  ranked = Date.sort(rows, (r) => Date.parse(r.k), {{ order: \"desc\" }})"), NAMES), Data::text("c,a,b"));
}

/// A keyed sort inside `map`, and one sort of another's answer.
#[test]
fn keyed_sorts_nest() {
    let groups = "  groups = [[{ k: 2, n: \"a\" }, { k: 1, n: \"b\" }], [{ k: 3, n: \"c\" }, { k: 0, n: \"d\" }, { k: 1, n: \"e\" }]]";
    let note = "Text.join(map(map(groups, (g) => Number.sort(g, (r) => r.k)), (g) => Text.join(map(g, (r) => r.n), \"\")), \"|\")";
    assert_eq!(noted(groups, note), Data::text("ba|dec"));
    let rows = "  rows = [{ k: 1, n: \"b\" }, { k: 0, n: \"c\" }, { k: 1, n: \"a\" }]";
    assert_eq!(noted(&format!("{rows}\n  ranked = Number.sort(Text.sort(rows, (r) => r.n), (r) => r.k)"), NAMES), Data::text("c,a,b"));
    assert_eq!(noted("  xs = [3, 1, 2]", "Text.join(map(Number.sort(Number.sort(xs, { order: \"desc\" })), (x) => \"${x}\"), \",\")"), Data::text("1,2,3"));
}

/// Each sort of no members is no members, and of one member is that member.
#[test]
fn an_empty_or_one_member_list_sorts_to_itself() {
    let joined = |sorted: &str| format!("Text.join(map({sorted}, (x) => \"${{x}}\"), \",\")");
    for (sort, one, written) in [("Number.sort", "[5]", "5"), ("Text.sort", "[\"a\"]", "a"), ("Date.sort", "[Date.parse(\"2026-01-02\")]", "2026-01-02"), ("DateTime.sort", "[DateTime.parse(\"2026-01-02T03:04:05.000Z\")]", "2026-01-02T03:04:05.000Z")] {
        assert_eq!(noted("", &joined(&format!("{sort}([])"))), Data::text(""), "{sort}");
        assert_eq!(noted("", &joined(&format!("{sort}({one})"))), Data::text(written), "{sort}");
        assert_eq!(noted("", &joined(&format!("{sort}({one}, {{ order: \"desc\" }})"))), Data::text(written), "{sort}");
        let keyed = format!("Text.join(map({sort}([{{ v: {one} }}], (r) => first(r.v)), (r) => \"${{first(r.v)}}\"), \",\")");
        assert_eq!(noted("", &keyed), Data::text(written), "{sort}");
        let none = format!("Text.join(map({sort}(filter([{{ v: {one} }}], (r) => false), (r) => first(r.v)), (r) => \"${{first(r.v)}}\"), \",\")");
        assert_eq!(noted("", &none), Data::text(""), "{sort}");
    }
}

/// The retired `sort`, plain and by a function key, is refused before the
/// run starts, by name and with the typed sort of its members (the engine
/// arms it lowered to refuse it too, should an unchecked program reach
/// them: `eval`'s and `collection`'s).
#[test]
fn the_retired_sort_does_not_run() {
    for (line, written) in [
        ("  ranked = sort([3, 1, 2])", "the retired spelling `sort` of a list of numbers is written `Number.sort`"),
        ("  orders = c-[o:Orders]-> { return o }\n  ranked = sort(orders, (o) => o.Amount)", "the retired spelling `sort` by a function that answers numbers is written `Number.sort`"),
    ] {
        let source = format!("import {{ shop }} from adapters\nstore = connect shop\nfunction m(c: <store-[:Customer]->>) {{\n{line}\n  write store-[:Totals]-> {{ Sum: count(ranked) }}\n}}\nlisten to store-[:Customer]-> fire m\n");
        let event = Event::new("shop", Data::map([("Name", Data::text("Ada"))])).of_type("customer").about("Customer", "c1");
        let input = RunInput::new(&source, event, "2026-12-09T12:00:00.000Z").function("m").catalog(catalog());
        let mut shop = Shop::default();
        match block_on(run(&mut Hosts::new().adapters(&mut shop), &input)).unwrap() {
            Outcome::Failed(failure) if failure.code.as_deref() == Some("MOVENG_CHECK") => assert!(failure.message.contains(written), "{}", failure.message),
            other => panic!("{line}: {other:?}"),
        }
        assert!(shop.calls.iter().all(|(method, _)| method != "createRecord"), "{line}");
    }
}
